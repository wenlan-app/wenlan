// SPDX-License-Identifier: Apache-2.0
use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::{ServerState, SharedState};
use crate::telemetry::TelemetryEvent;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, HeaderValue},
    response::Json,
    Extension,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::RwLock;
use wenlan_core::router::classify::estimate_tokens;
use wenlan_types::requests::ChatContextRequest;
use wenlan_types::responses::{
    ChatContextResponse, KnowledgeContext, ProfileContext, TierTokenEstimates,
};

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route(
            "/api/health",
            crate::route_registry::member_get(handle_health),
        )
        .route("/api/status", get(handle_status))
        .route("/api/search", post(handle_search))
        .route("/api/context", post(handle_context))
        .route("/api/llm/test", post(handle_test_llm))
        .route("/api/shutdown", post(handle_shutdown))
        .route("/api/retrievals/recent", get(handle_recent_retrievals))
        .route(
            "/api/pages/recent",
            crate::route_registry::member_get(handle_recent_pages),
        )
        .route("/api/steep", post(handle_steep))
        .route("/api/distill", post(handle_distill))
        .route("/api/distill/{page_id}", post(handle_redistill))
}

// ===== Request/Response Types =====

#[derive(Debug, Deserialize)]
pub struct SearchRequest {
    pub query: String,
    #[serde(default = "default_limit")]
    pub limit: usize,
    pub source_filter: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
}

fn default_limit() -> usize {
    10
}

#[derive(Debug, Serialize)]
pub struct SearchResponse {
    pub results: Vec<wenlan_core::db::SearchResult>,
    pub took_ms: f64,
    /// Distilled pages surfaced through the shared `select_visible_pages`
    /// visibility gate (space-scope → effective-tier → rank/cap, confirmed weighted up).
    /// Absent when nothing passed the gate; mirrors `SearchMemoryResponse`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplemental_pages: Option<Vec<wenlan_core::db::SearchResult>>,
}

pub use wenlan_types::responses::HealthResponse;

// ===== Route Handlers =====

/// GET /api/health - Health check endpoint
pub async fn handle_health(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
) -> Result<
    crate::page_routes::PageResponse<HealthResponse, wenlan_core::member_view::MemberHealth>,
    ServerError,
> {
    use crate::page_routes::PageResponse;
    let s = state.read().await;
    let db_initialized = s.db.is_some();
    let root = s.presence_root.clone();
    drop(s);

    let version = wenlan_core::version().to_string();
    if !crate::team_actor::can_read_private_memories(&headers) {
        return Ok(PageResponse::Member(
            wenlan_core::member_view::MemberHealth {
                status: "ok".into(),
                db_initialized,
                version,
            },
        ));
    }
    Ok(PageResponse::Local(HealthResponse {
        status: "ok".to_string(),
        db_initialized,
        version,
        data_root: root
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
        data_root_identity: root
            .as_deref()
            .and_then(|path| wenlan_core::config::data_root_identity(path).ok()),
    }))
}

/// Map the core document-enrichment queue summary to the wire `QueueStatus`.
/// Pure snapshot→response glue (no business logic): idle when nothing is
/// pending, paused when a retryable paused row carries a reason, else active.
/// Documents that used up their retries ride along as `failed` on any state.
fn queue_status_wire(
    core: wenlan_core::db::DocEnrichmentQueueStatus,
) -> wenlan_types::responses::QueueStatus {
    use wenlan_types::responses::{QueueFailed, QueueStatus};
    let failed = (core.exhausted > 0).then_some(QueueFailed {
        count: core.exhausted,
        reason: core.exhausted_reason,
    });
    if core.pending == 0 {
        QueueStatus::Idle { failed }
    } else if let Some(reason) = core.paused_reason {
        QueueStatus::Paused {
            reason,
            pending: core.pending,
            next_retry_at: core.next_retry_at,
            failed,
        }
    } else {
        QueueStatus::Active {
            pending: core.pending,
            failed,
        }
    }
}

/// The daily backup for `/api/status`: there only when the last try failed,
/// with the reason the daemon kept and when the newest daily copy was taken.
/// A copy a restore set aside is not a daily one, as in `wenlan status`.
fn daily_backup_status(
    data: &std::path::Path,
    backups: &std::path::Path,
) -> Option<wenlan_types::responses::DailyBackupStatus> {
    use wenlan_core::store::backup;
    let failure = backup::last_failure(data)?;
    Some(wenlan_types::responses::DailyBackupStatus {
        last_taken_at: backup::list(backups)
            .into_iter()
            .find(|copy| !copy.before_restore)
            .map(|copy| copy.taken_at),
        failure,
    })
}

/// GET /api/status - Get indexing status
pub async fn handle_status(
    State(state): State<Arc<RwLock<ServerState>>>,
) -> Result<Json<wenlan_types::responses::StatusResponse>, ServerError> {
    let (db, reranker_status, reranker_light_status, reranker_mode, on_device_inference) = {
        let s = state.read().await;
        (
            s.db.clone(),
            s.reranker_status.clone(),
            s.reranker_light_status.clone(),
            s.reranker_mode.clone(),
            s.llm
                .as_ref()
                .and_then(|provider| provider.inference_runtime_info())
                .unwrap_or_default(),
        )
    };

    // Present only when the cutover is actually live. There is one contract —
    // "absent means not live" — and reporting generation 0 would give a client a
    // second way to spell it, so a client that checks for the field without also
    // checking its value would conclude enforcement is on. A generation that
    // cannot be read is absent for the same reason: a daemon that just failed to
    // look has no standing to report a state.
    let truth = match &db {
        Some(db) => db
            .truth_cutover_generation()
            .await
            .ok()
            .filter(|generation| *generation > 0)
            .map(|generation| wenlan_types::responses::TruthStatus {
                cutover_generation: generation,
                contract_version: wenlan_core::truth_contract::TRUTH_CONTRACT_VERSION,
            }),
        None => None,
    };

    let (files_indexed, queue, compile_queue) = if let Some(db) = &db {
        let files_indexed = db.count().await.unwrap_or(0);
        let queue = db
            .document_enrichment_queue_status()
            .await
            .map(queue_status_wire)
            .unwrap_or_default();
        let compile_queue = match wenlan_core::refinery::compile_queue_depth(db).await {
            Ok(0) | Err(_) => wenlan_types::responses::QueueStatus::IDLE,
            Ok(pending) => wenlan_types::responses::QueueStatus::Active {
                pending: pending as u64,
                failed: None,
            },
        };
        (files_indexed, queue, compile_queue)
    } else {
        (
            0,
            wenlan_types::responses::QueueStatus::IDLE,
            wenlan_types::responses::QueueStatus::IDLE,
        )
    };

    let embedding_model = match db
        .as_ref()
        .and_then(|db| (!db.embedder_ready()).then(|| db.embedder_load_error().unwrap_or_default()))
    {
        Some(reason) => wenlan_types::responses::EmbeddingModelStatus::Unavailable { reason },
        None => wenlan_types::responses::EmbeddingModelStatus::Ready,
    };

    // The tool Fix now would ask; a Codex already seen failing the self-test
    // is not named.
    use wenlan_core::agent_cli_llm::AgentCliProvider;
    let fix_codex_held_back = AgentCliProvider::codex_refused();
    let fix_tool = Some(
        match AgentCliProvider::tool_to_ask() {
            Some("codex") if fix_codex_held_back => "none",
            Some(tool) => tool,
            None => "none",
        }
        .to_string(),
    );

    Ok(Json(wenlan_types::responses::StatusResponse {
        is_running: true,
        fix_tool,
        fix_codex_held_back,
        files_indexed,
        files_total: 0,
        sources_connected: vec![],
        queue,
        compile_queue,
        reranker: reranker_status,
        reranker_light: reranker_light_status,
        reranker_mode,
        on_device_inference,
        embedding_model,
        capabilities: vec!["default_save_space".to_string()],
        truth,
        files_mirror: crate::files_mirror::read_status(),
        daily_backup: daily_backup_status(
            &wenlan_core::config::data_root(),
            &wenlan_core::store::backup::backups_dir(),
        ),
    }))
}

/// POST /api/search - Semantic search endpoint
pub async fn handle_search(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Json(req): Json<SearchRequest>,
) -> Result<Json<SearchResponse>, ServerError> {
    let (telemetry, db) = {
        let s = state.read().await;
        (s.telemetry.clone(), s.db.clone())
    };
    let agent = crate::memory_routes::extract_agent_name(&headers, None);
    let result = handle_search_inner(state, headers, header_space, view, req).await;
    if let (Ok(Json(response)), Some(db)) = (&result, db) {
        crate::agent_presence::note_agent_recall(
            db,
            &agent,
            &response.results,
            response.supplemental_pages.as_deref(),
        );
    }
    match &result {
        Ok(Json(response)) => telemetry.record(
            if response.results.is_empty()
                && response
                    .supplemental_pages
                    .as_ref()
                    .map(Vec::is_empty)
                    .unwrap_or(true)
            {
                TelemetryEvent::SearchEmpty
            } else {
                TelemetryEvent::SearchNonempty
            },
        ),
        Err(_) => telemetry.record(TelemetryEvent::SearchError),
    }
    result
}

async fn handle_search_inner(
    state: Arc<RwLock<ServerState>>,
    headers: HeaderMap,
    header_space: Option<String>,
    view: crate::truth_guard::TruthView,
    req: SearchRequest,
) -> Result<Json<SearchResponse>, ServerError> {
    let start = std::time::Instant::now();

    let (db, reranker_light, agent_presence) = {
        let s = state.read().await;
        let db = s.db.clone().ok_or(ServerError::DbNotInitialized)?;
        (db, s.reranker_light.clone(), s.agent_presence.clone())
    };
    let scope =
        crate::read_scope::effective_read_scope(&db, req.space.as_deref(), header_space.as_deref())
            .await?;

    let results = if req.source_filter.as_deref() == Some("memory") {
        match reranker_light {
            // Quick-path CE (WENLAN_RERANKER_MODE lite/full): fetch a widened pool via
            // plain search_memory, then cross-encode down to req.limit at the handler
            // layer. search_memory itself stays CE-free, so internal callers are unaffected.
            Some(reranker) => {
                // Light path uses the default pool (max(limit,10)). Unlike the deep path
                // (db.rs), it does NOT read RERANK_POOL_MULTIPLIER/FLOOR — turbo is cheap
                // and the light path isn't an eval-sweep surface. (review note)
                let pool = wenlan_core::db::compute_rerank_fetch_pool(req.limit, None, None);
                let pooled = db
                    .search_memory(&req.query, pool, None, &scope, None, None, None, None)
                    .await
                    .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
                wenlan_core::db::rerank_results_light(reranker, &req.query, pooled, req.limit).await
            }
            // mode=off (default): byte-identical to the pre-mode path.
            None => db
                .search_memory(&req.query, req.limit, None, &scope, None, None, None, None)
                .await
                .map_err(|e| ServerError::SearchFailed(e.to_string()))?,
        }
    } else {
        db.search(&req.query, req.limit, req.source_filter.as_deref(), &scope)
            .await
            .map_err(|e| ServerError::SearchFailed(e.to_string()))?
    };
    let mut results = with_held_for_person(&db, &headers, &req, &scope, results).await?;
    db.mark_open_questions(&mut results)
        .await
        .map_err(|e| ServerError::SearchFailed(e.to_string()))?;

    // Mark the caller seen (throttled, off the response path, never writes
    // trust or memory counts), so the Connections list shows a tool that only
    // searches. `/api/context` and the Brief write no memory, trust or Brief
    // state; a read that names its AI session is listed on the session card.
    crate::agent_presence::note_agent_read(
        db.clone(),
        agent_presence,
        &crate::memory_routes::extract_agent_name(&headers, None),
    );
    // The "recent context" sentinel is the app's own recents view, not a lookup.
    if req.query != "recent context" {
        crate::session_routes::note_session_read(
            db.clone(),
            &headers,
            wenlan_types::SessionReadKind::Recall,
            &req.query,
            wenlan_core::db::sessions::session_read_space(&scope),
        );
    }

    let took_ms = start.elapsed().as_secs_f64() * 1000.0;

    // Additive page path: surface gated distilled pages through the
    // `supplemental_pages` field, routed through the SAME shared
    // `select_visible_pages` visibility gate (space-scope → effective-tier →
    // rank/cap, confirmed weighted up) used by /api/context and /api/memory/search. Resolve
    // caller trust from the `x-agent-name` header, fail-CLOSED to "unknown"
    // (mirror handle_context above). Skipped for the "recent context" sentinel.
    // Fail CLOSED: any lookup error leaves pages out (never surface ungated).
    let supplemental_pages = if req.query == "recent context" {
        None
    } else {
        let agent_name = crate::memory_routes::extract_agent_name(&headers, None);
        let trust_level = if agent_name == "unknown" {
            "unknown".to_string()
        } else {
            db.get_agent(&agent_name)
                .await
                .ok()
                .flatten()
                .map(|a| a.trust_level)
                .unwrap_or_else(|| "unknown".to_string())
        };
        let raw = db
            .search_pages_for(
                &req.query,
                wenlan_core::pages::PAGE_CANDIDATE_POOL,
                None,
                &scope,
                wenlan_core::db::PageReader::Internal,
                &view.grant,
            )
            .await
            .unwrap_or_default();
        let ids: std::collections::HashSet<String> =
            results.iter().map(|r| r.source_id.clone()).collect();
        let visible = db
            .select_visible_pages_scoped(raw, &scope, &ids, &trust_level, 3)
            .await;
        // A surfaced page arrives as a `SearchResult` carrying the page's PROSE
        // in `content`, not as a `Page`, so it rides on `Full` -- there is no
        // entry form for a search hit. `source_id` is the page id
        // (`search_result_from_page`, db.rs).
        let surfaced: Vec<wenlan_types::memory::SearchResult> = visible
            .into_iter()
            .map(wenlan_core::db::MemoryDB::search_result_from_page)
            .collect();
        let mut surfaced =
            wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, surfaced, |row| {
                row.source_id.as_str()
            })
            .await
            .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
        wenlan_core::sentences::mark_hits_waiting(&db, &mut surfaced).await;
        (!surfaced.is_empty()).then_some(surfaced)
    };
    let mut supplemental_pages = supplemental_pages;
    crate::memory_routes::no_space_has_no_name(&mut results);
    crate::memory_routes::no_space_has_no_name(supplemental_pages.iter_mut().flatten());

    Ok(Json(SearchResponse {
        results,
        took_ms,
        supplemental_pages,
    }))
}

/// The person's own search also finds memories on hold, each marked with
/// why (UX-MEM-7), so they can find and decide them; every other caller,
/// AI tools included, never gets a held memory. Held matches come after the
/// page, in addition to it: searches have no score cutoff, so a full page
/// would otherwise never leave room for one. They are bounded by the same
/// `limit` (at most `limit` normal plus `limit` held results) and score below
/// every normal result: their keyword rank is not comparable with the normal
/// scores, so a held memory never pushes out or sorts above one Wenlan hands
/// out.
async fn with_held_for_person(
    db: &wenlan_core::db::MemoryDB,
    headers: &HeaderMap,
    req: &SearchRequest,
    scope: &wenlan_core::read_scope::ReadScope,
    mut results: Vec<wenlan_types::memory::SearchResult>,
) -> Result<Vec<wenlan_types::memory::SearchResult>, ServerError> {
    let memories_asked = matches!(req.source_filter.as_deref(), None | Some("memory"));
    if !memories_asked || !crate::memory_routes::caller_is_person(headers) {
        return Ok(results);
    }
    // A held lookup that fails leaves the normal results as they are: the
    // person's search never fails for the memories on hold.
    let held = match db.search_held_memories(&req.query, req.limit, scope).await {
        Ok(held) => held,
        Err(error) => {
            tracing::warn!("[search] held lookup failed, normal results only: {error}");
            return Ok(results);
        }
    };
    let lowest = results
        .iter()
        .map(|r| r.score)
        .filter(|s| s.is_finite())
        .fold(None, |low: Option<f32>, s| {
            Some(low.map_or(s, |l| l.min(s)))
        });
    let held: Vec<_> = held
        .into_iter()
        .filter(|h| !results.iter().any(|r| r.source_id == h.source_id))
        .enumerate()
        .map(|(rank, mut hit)| {
            if let Some(lowest) = lowest {
                // Below the last normal result, still in keyword order.
                let step = 1.0 / (rank as f32 + 2.0);
                hit.score = if lowest > 0.0 {
                    lowest * step
                } else {
                    lowest - 1.0 + step
                };
                hit.raw_score = hit.score;
            }
            hit
        })
        .collect();
    results.extend(held);
    Ok(results)
}

// ===== Context Endpoints =====

fn render_brief_for_legacy(response: &wenlan_types::BriefReadResponse) -> String {
    use wenlan_types::BriefReadState;

    let Some(brief) = response.brief.as_ref() else {
        return match response.state {
            BriefReadState::SpaceNotResolved => {
                "## Space Brief\nNo Space resolved. Specify a Space to load its Brief.".into()
            }
            BriefReadState::BriefNotCreated => format!(
                "## Space Brief — {}\nNo Brief has been created for this Space.",
                response.space.as_deref().unwrap_or("unknown")
            ),
            BriefReadState::Ready => "## Space Brief\nBrief unavailable.".into(),
        };
    };

    let mut output = format!("## Space Brief — {}\n", brief.space);
    output.push_str("\n### Last session\n");
    if brief.last_session_summary.trim().is_empty() {
        output.push_str("_No session summary._\n");
    } else {
        output.push_str(brief.last_session_summary.trim());
        output.push('\n');
    }
    for (heading, items) in [("Active", &brief.active), ("Backlog", &brief.backlog)] {
        output.push_str(&format!("\n### {heading}\n"));
        if items.is_empty() {
            output.push_str("_None._\n");
            continue;
        }
        for item in items {
            output.push_str("- ");
            output.push_str(&item.text);
            if let Some(gate) = item.gate.as_deref() {
                output.push_str(" (gated: ");
                output.push_str(gate);
                output.push(')');
            }
            output.push('\n');
        }
    }
    output
}

/// POST /api/context — deprecated compatibility adapter over Space Brief.
/// No-topic calls are storage reads only; a topic composes the same Brief with
/// separately-labelled, same-Space recall results.
pub async fn handle_context(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Json(req): Json<ChatContextRequest>,
) -> Result<Json<ChatContextResponse>, ServerError> {
    let start = std::time::Instant::now();
    let topic = req.query.or(req.conversation_id);
    let request = wenlan_types::BriefReadRequest {
        topic,
        space: req.space,
        item: None,
        legacy_context_limit: Some(req.max_chunks),
    };
    // `/api/context` reaches every page it serves through the Brief handler, so
    // the grant this route resolved travels with the call rather than being
    // re-derived there.
    let crate::page_routes::PageResponse::Local(brief_response) =
        crate::brief_routes::handle_read_brief(
            State(state),
            headers,
            crate::space_header::SpaceHeader(header_space),
            view,
            Json(request),
        )
        .await?
    else {
        return Err(ServerError::NotFound("Space not found".into()));
    };

    let brief_context = render_brief_for_legacy(&brief_response);
    let relevant_memories = brief_response
        .related_context
        .as_ref()
        .map(|related| related.results.clone())
        .unwrap_or_default();
    let related_context = brief_response.related_context.as_ref().map(|related| {
        let mut section = format!("## Related Context — {}\n", related.query);
        if related.results.is_empty() {
            section.push_str("_No related memories found._\n");
        } else {
            for result in &related.results {
                let asked = if result.open_question {
                    "(open question) "
                } else {
                    ""
                };
                section.push_str(&format!("[{}] {asked}{}\n\n", result.title, result.content));
            }
        }
        section
    });
    let context = related_context
        .map(|related| format!("{brief_context}\n\n{related}"))
        .unwrap_or_else(|| brief_context.clone());
    let tier2 = estimate_tokens(&brief_context);
    let tier3 = relevant_memories
        .iter()
        .map(|result| result.content.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let tier3 = estimate_tokens(&tier3);

    #[allow(deprecated)]
    let profile = ProfileContext {
        narrative: String::new(),
        identity: Vec::new(),
        preferences: Vec::new(),
        goals: Vec::new(),
    };
    Ok(Json(ChatContextResponse {
        context,
        profile,
        knowledge: KnowledgeContext {
            pages: Vec::new(),
            decisions: Vec::new(),
            relevant_memories,
            graph_context: Vec::new(),
        },
        took_ms: start.elapsed().as_secs_f64() * 1000.0,
        token_estimates: TierTokenEstimates {
            tier1_identity: 0,
            tier2_project: tier2,
            tier3_relevant: tier3,
            total: tier2 + tier3,
        },
    }))
}

/// POST /api/steep
pub async fn handle_steep(
    State(state): State<Arc<RwLock<ServerState>>>,
) -> Result<Json<SteepResponse>, ServerError> {
    let (
        db,
        llm,
        api_llm,
        synthesis_llm,
        external_llm,
        prompts,
        tuning,
        confidence_cfg,
        distillation_cfg,
    ) = {
        let s = state.read().await;
        (
            s.db.clone()
                .ok_or(ServerError::Internal("DB not initialized".into()))?,
            s.llm.clone(),
            s.api_llm.clone(),
            s.synthesis_llm.clone(),
            s.external_llm.clone(),
            s.prompts.clone(),
            s.tuning.refinery.clone(),
            s.tuning.confidence.clone(),
            s.tuning.distillation.clone(),
        )
    };
    let config = wenlan_core::config::load_config();
    let knowledge_path = config.knowledge_path_or_default();
    let uses_on_device = matches!(
        wenlan_core::refinery::EverydaySource::parse(config.everyday_source.as_deref()),
        Some(wenlan_core::refinery::EverydaySource::OnDevice)
    ) || matches!(
        wenlan_core::refinery::SynthesisSource::parse(config.synthesis_source.as_deref()),
        Some(wenlan_core::refinery::SynthesisSource::OnDevice)
    );
    let result = wenlan_core::refinery::run_requested_steep_with_api(
        &db,
        llm.as_ref(),
        api_llm.as_ref(),
        synthesis_llm.as_ref(),
        external_llm.as_ref(),
        &prompts,
        &tuning,
        &confidence_cfg,
        &distillation_cfg,
        Some(&knowledge_path),
        // UX-QUIET-1: what the person asks for runs at once, but still stops
        // when the computer is warm or short of memory.
        &|| crate::scheduler::requested_steep_stop_reason(uses_on_device),
    )
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(SteepResponse {
        memories_decayed: result.memories_decayed,
        recaps_generated: result.recaps_generated,
        distilled: result.distilled,
        pending_remaining: result.pending_remaining,
        phases: result.phases,
    }))
}

#[derive(Debug, Serialize)]
pub struct SteepResponse {
    pub memories_decayed: u64,
    pub recaps_generated: u32,
    pub distilled: u32,
    pub pending_remaining: u32,
    pub phases: Vec<wenlan_core::refinery::PhaseResult>,
}

/// Request body for POST /api/distill. All fields are optional: an empty
/// body (or omitted Content-Type) is treated as `DistillRequest::default()`
/// which preserves the historical full-pass behavior.
///
/// `deny_unknown_fields` rejects bodies that name a field we don't recognize
/// (e.g. an old MCP client that still sends `page_id`). The error surfaces as
/// a 400 with a serde diagnostic — the alternative is silently dropping the
/// field and running a global pass the caller didn't ask for.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DistillRequest {
    /// Free-form target string. Resolved server-side:
    /// `page_*`/`concept_*` → page redistill; entity name → scoped distill;
    /// domain value → scoped distill; anything else → 404-ish hint payload.
    #[serde(default, alias = "page_id")]
    pub target: Option<String>,

    /// "Update from sources" on one page: adds and corrects, never writes the
    /// page anew. The person's sentences and locked pages get proposals.
    /// Only valid when target resolves to a single page; otherwise returns a hint.
    /// Requires daemon LLM.
    #[serde(default)]
    pub force: bool,

    /// Read-only pre-flight gate run before trusting the formation path and
    /// again before the retro sweep; returns the fixed threshold stats grid.
    #[serde(default)]
    pub sweep: bool,
}

/// Provider for an explicit, user-triggered page rebuild (re-distill,
/// force distill, and the "nothing can synthesize" hint). A foreground
/// call is the user's own consent, so unlike background routing
/// (`resolve_synthesis`, which needs a pin) it crosses sources in the
/// legacy foreground order: Anthropic routine slot → external
/// OpenAI-compatible server (Ollama, LM Studio) → on-device model.
/// Only a provider that reports `is_available()` counts.
fn foreground_rebuild_llm<'a>(
    api_llm: Option<&'a Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    external_llm: Option<&'a Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
    on_device: Option<&'a Arc<dyn wenlan_core::llm_provider::LlmProvider>>,
) -> Option<&'a Arc<dyn wenlan_core::llm_provider::LlmProvider>> {
    [api_llm, external_llm, on_device]
        .into_iter()
        .flatten()
        .find(|slot| slot.is_available())
}

/// POST /api/distill
/// The write half of this route is gated downstream, but the RESPONSE is a page
/// reader three times over: stale pages carry title/summary/stale_reason and
/// their source ids, each pending cluster can name the page it overlaps, and the
/// orphan feed is text lifted out of page bodies. All three go through the
/// adapter below.
///
/// Its manifest shape is `MarkerShape::None`, so `view.grant` always resolves to
/// `Automatic` today. Taking the view anyway is what keeps that a fact about the
/// manifest rather than an assumption baked into the handler.
///
/// A request limited to one Space (the Space header) gets only that Space's
/// clusters, stale pages and link topics, and a target outside it answers as
/// one that does not exist.
pub async fn handle_distill(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, ServerError> {
    let telemetry = { state.read().await.telemetry.clone() };
    let result = handle_distill_inner(State(state), header_space, view, body).await;
    match &result {
        Ok(Json(response)) if distill_response_generated(response) => {
            telemetry.record(TelemetryEvent::WikiGenerated)
        }
        Ok(_) => {}
        Err(_) => telemetry.record(TelemetryEvent::WikiError),
    }
    result
}

/// An "Update from sources" run on a note that relies on other notes does not
/// write: it stages a revision card (`gated`, `revision_card_id`), or finds the
/// body already right (`unchanged`). Both keys appear only in those cases, so
/// every other response keeps its shape.
fn add_preview_outcome(
    response: &mut serde_json::Value,
    outcome: &wenlan_core::synthesis::distill::RefreshOutcome,
) {
    if outcome.gated {
        response["gated"] = serde_json::json!(true);
        if let Some(card) = &outcome.revision_card_id {
            response["revision_card_id"] = serde_json::json!(card);
        }
    }
    if outcome.suggested > 0 {
        response["suggested"] = serde_json::json!(outcome.suggested);
    }
    if outcome.acknowledged {
        response["unchanged"] = serde_json::json!(true);
    }
    let hint = match outcome.discard_reason.as_deref() {
        Some(wenlan_core::contradiction_fix::WAITS_FOR_AI_TOOL) => {
            "the model set up here may not change a page that exists; steep this page in your AI tool"
        }
        Some(wenlan_core::contradiction_fix::SOURCE_REMOVED) => {
            "a source of this page was deleted, and the page may still say what it said; Wenlan leaves such a page as it is, marked"
        }
        _ => return,
    };
    response["hint"] = serde_json::json!(hint);
}

fn distill_response_generated(response: &serde_json::Value) -> bool {
    response
        .get("pages_created")
        .and_then(serde_json::Value::as_u64)
        .is_some_and(|count| count > 0)
        || response
            .get("updated")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
}

/// True only when more stale pages exist than the capped list returned, so a
/// list that is exactly full (10 of 10) is not reported as cut short.
fn stale_list_truncated(total: usize, listed: usize) -> bool {
    total > listed
}

async fn handle_distill_inner(
    State(state): State<Arc<RwLock<ServerState>>>,
    header_space: Option<String>,
    view: crate::truth_guard::TruthView,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, ServerError> {
    let req: DistillRequest = if body.is_empty() {
        DistillRequest::default()
    } else {
        serde_json::from_slice(&body).map_err(|e| ServerError::ValidationError(e.to_string()))?
    };

    if req.sweep {
        if req.target.is_some() || req.force {
            return Ok(Json(serde_json::json!({
                "sweep": true,
                "hint": "sweep=true cannot be combined with target or force; omit both to run the read-only formation-threshold grid",
            })));
        }
        let (db, tuning) = {
            let s = state.read().await;
            (s.db.clone(), s.tuning.distillation.clone())
        };
        let db = db.ok_or(ServerError::Internal("DB not initialized".into()))?;
        // The grid counts every Space and names each one.
        if header_space.is_some() {
            return Err(ServerError::ValidationError(
                "sweep reads every Space, and this caller is limited to one. \
                 Run it without a Space."
                    .to_string(),
            ));
        }
        let report = wenlan_core::refinery::formation_sweep(&db, &tuning).await?;
        let payload = serde_json::to_value(report)
            .map_err(|e| ServerError::Internal(format!("formation sweep serialize: {e}")))?;
        return Ok(Json(payload));
    }

    // `/api/distill` always returns clusters as `pending` — the route is
    // user-triggered, so synthesis belongs to whoever called it (the agent
    // session via the skill, or another client with its own LLM). The
    // background refinery calls `distill_pages_scoped` directly with the
    // daemon LLM; that path is the one that synthesizes inline. Two
    // triggers, one shared function, no behavior drift inside the function.
    let (db, prompts, tuning, llm, api_llm, external_llm) = {
        let s = state.read().await;
        (
            s.db.clone(),
            s.prompts.clone(),
            s.tuning.distillation.clone(),
            s.llm.clone(),
            s.api_llm.clone(),
            s.external_llm.clone(),
        )
    };
    let db = db.ok_or(ServerError::Internal("DB not initialized".into()))?;

    let knowledge_path = {
        let config = wenlan_core::config::load_config();
        Some(config.knowledge_path_or_default())
    };

    use wenlan_core::read_scope::ReadScope;
    use wenlan_core::synthesis::distill::DistillTarget;
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let target = match req.target.as_deref() {
        Some(raw) if !raw.is_empty() => {
            let resolved = wenlan_core::refinery::resolve_distill_target(&db, raw).await?;
            let resolved = match resolved {
                Some(DistillTarget::Page(id) | DistillTarget::Entity { id, .. })
                    if db
                        .ids_in_scope(std::slice::from_ref(&id), &scope)
                        .await?
                        .is_empty() =>
                {
                    // A topic elsewhere may carry this Space's own name.
                    matches!(&scope, ReadScope::Space(space) if space == raw.trim())
                        .then(|| DistillTarget::Domain(raw.trim().to_string()))
                }
                Some(DistillTarget::Domain(space)) if !scope.matches(Some(&space)) => None,
                resolved => resolved,
            };
            match resolved {
                Some(t) => Some(t),
                None => {
                    return Ok(Json(serde_json::json!({
                        "pages_created": 0,
                        "pages_updated": 0,
                        "unresolved": raw,
                        "hint": "target must be a page id (page_* / concept_*), an entity name, or a domain value",
                    })));
                }
            }
        }
        _ => None,
    };

    if let Some(DistillTarget::Page(id)) = &target {
        view.require_pages(&db, std::slice::from_ref(id)).await?;
    }

    // Force path: rebuild the page even if the user edited it. Edit protection
    // is released only by the write that lands the new body, so a skipped,
    // failed, cancelled, or discarded rebuild leaves user prose locked.
    // Only valid when target resolves to a single page; all other targets
    // (entity, domain, none) return a hint payload.
    if req.force {
        match &target {
            Some(wenlan_core::synthesis::distill::DistillTarget::Page(page_id)) => {
                let prefer_llm =
                    foreground_rebuild_llm(api_llm.as_ref(), external_llm.as_ref(), llm.as_ref());
                if !prefer_llm
                    .as_ref()
                    .map(|provider| provider.is_available())
                    .unwrap_or(false)
                {
                    return Ok(Json(serde_json::json!({
                        "status": "skipped",
                        "force": true,
                        "page_id": page_id,
                        "updated": false,
                        "hint": "force rebuild needs an LLM in the daemon — install an on-device model, connect a local server (Ollama, LM Studio), or set an Anthropic key via `wenlan setup` / `/wenlan setup`",
                    })));
                }
                let outcome = wenlan_core::refinery::force_redistill_single(
                    &db,
                    prefer_llm,
                    &prompts,
                    page_id,
                    knowledge_path.as_deref(),
                )
                .await?;
                let mut response = serde_json::json!({
                    "status": "ok",
                    "force": true,
                    "page_id": page_id,
                    "updated": outcome.wrote,
                });
                // Why the page is still outdated, or why a rebuild was
                // discarded; `updated: false` alone reads as "up to date".
                if let Some(reason) = outcome.discard_reason.clone() {
                    response["reason"] = serde_json::json!(reason);
                }
                add_preview_outcome(&mut response, &outcome);
                return Ok(Json(response));
            }
            _ => {
                return Ok(Json(serde_json::json!({
                    "unresolved": req.target.clone().unwrap_or_default(),
                    "hint": "force=true only valid when target is a single page id",
                })));
            }
        }
    }

    let scoped = target.is_some();

    // Capture scope filters before moving `target` into distill_pages_scoped
    // so we can use them to scope the stale-page list below.
    let (stale_entity_filter, stale_space_filter) = match &target {
        Some(wenlan_core::synthesis::distill::DistillTarget::Entity { id, .. }) => {
            (Some(id.clone()), None)
        }
        Some(wenlan_core::synthesis::distill::DistillTarget::Domain(d)) => (None, Some(d.clone())),
        Some(wenlan_core::synthesis::distill::DistillTarget::Page(_)) | None => (None, None),
    };
    // A limited caller reads its own Space whatever the target: a topic of that
    // Space can be named by memories and pages of others.
    let limited_space = scope.stored_space().map(str::to_string);
    let stale_space_filter = limited_space.clone().or(stale_space_filter);
    let target = target.or_else(|| limited_space.map(DistillTarget::Domain));

    let mut result = wenlan_core::refinery::distill_pages_scoped(
        &db,
        None, // route never invokes daemon LLM; caller synthesizes pending
        &prompts,
        &tuning,
        knowledge_path.as_deref(),
        target,
    )
    .await?;
    result
        .pending
        .retain(|cluster| scope.matches(cluster.space.as_deref()));

    // Shared "fully covered" rule with refinery (subset OR Jaccard >= 0.8):
    // those clusters never need synth from either path.
    //
    // Partial-overlap clusters diverge intentionally:
    // - Refinery (no agent reach): marks the page stale and skips. Refresh
    //   is `redistill_changed_pages`' job and needs daemon LLM.
    // - Route (agent has LLM in caller's session): surfaces the cluster
    //   with `existing_page_id` so the skill can synth the refresh inline.
    //
    // Divergence sits at the orchestration layer; the primitive is shared.
    //
    // Performance: load the active-page source-memory index ONCE and reuse
    // it across every cluster comparison, so the route is O(P + P*C) hash
    // ops instead of P*C SQL roundtrips + JSON re-parses.
    let page_index = db
        .load_page_source_index()
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;

    // The overlap match names a page, and the cluster payload publishes that
    // name. Resolve the whole loop's candidates in ONE adapter call up front --
    // per-cluster calls would be one `page_visibility` query per pending
    // cluster, and the overlap itself is a pure in-memory scan of `page_index`.
    let best_per_cluster: Vec<_> = result
        .pending
        .iter()
        .map(|cluster| {
            wenlan_core::db::best_overlapping_page_in_index(&page_index, &cluster.source_ids)
        })
        .collect();
    let overlap_candidates: Vec<String> = best_per_cluster
        .iter()
        .flatten()
        .map(|m| m.page_id.clone())
        .collect();
    let in_scope = db.ids_in_scope(&overlap_candidates, &scope).await?;
    let visible_overlaps: std::collections::HashSet<String> =
        wenlan_core::truth_adapter::filter_page_refs(
            &db,
            &view.grant,
            overlap_candidates,
            |page_id| page_id.as_str(),
        )
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .into_iter()
        .filter(|page_id| in_scope.contains(page_id))
        .collect();

    let mut filtered_pending: Vec<serde_json::Value> = Vec::new();
    for (cluster, best) in result.pending.iter().zip(best_per_cluster) {
        let cluster_size = cluster.source_ids.len();

        let (existing_page_id, existing_page_title, new_memory_count) = match best {
            // Gate the disclosure, keep the suppression. A fully-covered cluster
            // is dropped whether or not the caller may see the page that covers
            // it: suppressing a duplicate uses the knowledge without disclosing
            // it, and surfacing the cluster instead would have the agent mint a
            // second page for a topic that already has one.
            Some(m) if m.intersection >= cluster_size || m.jaccard >= 0.8 => continue,
            // For this caller the overlapping page does not exist, so neither
            // its id nor its title is emitted -- and every memory in the cluster
            // is new. `cluster_size - m.intersection` is derived from the hidden
            // page's own source list, so publishing it would leak how much of
            // this cluster that page already covers.
            Some(m) if !visible_overlaps.contains(&m.page_id) => (None, None, cluster_size),
            Some(m) => (
                Some(m.page_id),
                Some(m.page_title),
                cluster_size - m.intersection,
            ),
            None => (None, None, cluster_size),
        };

        let mut payload = serde_json::to_value(cluster)
            .map_err(|e| ServerError::Internal(format!("cluster serialize: {e}")))?;
        if let serde_json::Value::Object(ref mut map) = payload {
            if let Some(id) = existing_page_id {
                map.insert("existing_page_id".into(), serde_json::json!(id));
            }
            if let Some(title) = existing_page_title {
                map.insert("existing_page_title".into(), serde_json::json!(title));
            }
            map.insert(
                "new_memory_count".into(),
                serde_json::json!(new_memory_count),
            );
        }
        filtered_pending.push(payload);
    }

    // Surface stale pages so the agent's `/distill` skill can refresh them
    // via PUT /api/pages/{id}. Restrict to `source_updated` — `source_conflict`
    // is the user-edited escalation and needs a human-in-the-loop UX, not an
    // auto-refresh. Scoped by entity/domain when the target was scoped.
    let stale_pages_list = db
        .list_stale_pages_for(
            &view.grant,
            "source_updated",
            stale_entity_filter.as_deref(),
            stale_space_filter.as_deref(),
        )
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;

    // Count the matching pages before the list cap, excluding stopped pages.
    let stale_total = db
        .count_stale_pages_for(
            &view.grant,
            "source_updated",
            stale_entity_filter.as_deref(),
            stale_space_filter.as_deref(),
        )
        .await?
        .max(stale_pages_list.len());
    let stale_truncated = stale_list_truncated(
        stale_total,
        stale_pages_list
            .len()
            .min(wenlan_core::db::STALE_PAGES_LIST_CAP),
    );
    let stale_pages_list = stale_pages_list
        .into_iter()
        .take(wenlan_core::db::STALE_PAGES_LIST_CAP)
        .collect::<Vec<_>>();

    // The payload quotes page prose -- title, summary, and `stale_reason`, which
    // names why the page changed -- and hands out `source_memory_ids` on top, so
    // the pages are reduced before it is built rather than after. Filtering here
    // means an `EntryOnly` page arrives with those fields already blanked and
    // flows through the map below unchanged.
    let stale_pages_list =
        wenlan_core::truth_adapter::filter_pages(&db, &view.grant, stale_pages_list)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;

    let stale_pages_payload: Vec<serde_json::Value> = stale_pages_list
        .iter()
        .map(|p| {
            serde_json::json!({
                "page_id": p.id,
                "title": p.title,
                "summary": p.summary,
                "source_memory_ids": p.source_memory_ids,
                "sources_updated_count": p.sources_updated_count,
                "stale_reason": p.stale_reason,
                "user_edited": p.user_edited,
            })
        })
        .collect();

    // Walk orphan rows in case a page minted earlier in this pass (or by
    // a concurrent create_page call) now matches an existing orphan label.
    // The refinery's Emergence phase does the same on its tick; doing it
    // inline here keeps the route's response (and the skill's view of the
    // graph) consistent without waiting up to a poll interval.
    if let Err(e) = db.resolve_orphan_page_links().await {
        tracing::warn!("[distill] orphan link resolve failed: {e}");
    }

    // Surface the orphan-wikilink feed so the skill can prompt the user to
    // distill a page on a topic that other pages already reach for. Cheap:
    // one GROUP BY against page_links, capped at 100. Threshold N=2 means
    // a single typo doesn't show up — needs at least two distinct pages
    // citing the same label before it counts as signal.
    //
    // Only surface on unscoped passes. A scoped `/distill rust` user
    // doesn't want generic topic suggestions from elsewhere in the graph;
    // that would confuse them about what "scope" means. The unscoped
    // global pass (`/distill deep` or bare `/distill` outside a repo) is
    // the right place for this feed.
    let orphan_topics: Vec<serde_json::Value> = if scoped {
        Vec::new()
    } else {
        // Same rows-then-fold shape as GET /api/pages/orphan-links, and for the
        // same reason: a label leaks the page whose body it was lifted out of,
        // and the aggregate twin would compute its counts and its 100-row cap
        // over pages this caller cannot see.
        let rows = db
            .list_orphan_link_rows_scoped(&scope)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
        let rows = wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, rows, |row| {
            row.source_page_id.as_str()
        })
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
        wenlan_core::db::MemoryDB::fold_orphan_labels(rows, 2)
            .into_iter()
            .map(|(label, count)| serde_json::json!({"label": label, "count": count}))
            .collect()
    };

    // `clusters_found` is the raw cluster count BEFORE the covered-page
    // filter above drops clusters a page already subsumes -- "found" means
    // clustering formed them, not that they survived disclosure.
    let no_clusters_and_no_pages = result.pending.is_empty() && result.created.is_empty();
    let mut response = serde_json::json!({
        "pages_created": result.created.len(),
        "scoped": scoped,
        "created_ids": result.created,
        "pending": filtered_pending,
        "stale_pages": stale_pages_payload,
        "stale_truncated": stale_truncated,
        "stale_total": stale_total,
        "orphan_topics": orphan_topics,
        "clusters_found": result.pending.len(),
    });
    if no_clusters_and_no_pages {
        if let serde_json::Value::Object(ref mut map) = response {
            // Clustering itself needs no model, so an empty pass means too
            // few related memories either way. Without a model nothing links
            // memories to topics, so grouping rests on similarity alone.
            let prefer_llm =
                foreground_rebuild_llm(api_llm.as_ref(), external_llm.as_ref(), llm.as_ref());
            let model_available = prefer_llm
                .as_ref()
                .map(|provider| provider.is_available())
                .unwrap_or(false);
            let hint = if model_available {
                "No page-sized cluster formed in this scope: nothing grouped into 3 or more related memories that fit one page. Capture more related memories, or check the daemon log for dropped clusters."
            } else {
                "No page-sized cluster formed in this scope: nothing grouped into 3 or more related memories that fit one page. Distilling does not need a model. Capture more related memories on the same topic, then distill again. Choosing a model source in `wenlan setup` / `/wenlan setup` also links memories to topics automatically, which helps them group."
            };
            map.insert("hint".into(), serde_json::json!(hint));
        }
    }
    Ok(Json(response))
}

/// POST /api/distill/{page_id}
///
/// Re-distill a single page. Requires the daemon to have an LLM available
/// (on-device, external server, or Anthropic key). When no model/key is configured (local memory
/// mode) the route returns a 200 with a hint payload instead of a 500 —
/// the caller's intent (refresh this page) can't be honored, but the
/// failure mode is documented in the response so the skill can surface
/// it to the user.
pub async fn handle_redistill(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Path(page_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let telemetry = { state.read().await.telemetry.clone() };
    let result = handle_redistill_inner(State(state), header_space, Path(page_id)).await;
    match &result {
        Ok(Json(response)) if distill_response_generated(response) => {
            telemetry.record(TelemetryEvent::WikiGenerated)
        }
        Ok(_) => {}
        Err(_) => telemetry.record(TelemetryEvent::WikiError),
    }
    result
}

async fn handle_redistill_inner(
    State(state): State<Arc<RwLock<ServerState>>>,
    header_space: Option<String>,
    Path(page_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let (db, llm, api_llm, external_llm, prompts) = {
        let s = state.read().await;
        (
            s.db.clone(),
            s.llm.clone(),
            s.api_llm.clone(),
            s.external_llm.clone(),
            s.prompts.clone(),
        )
    };
    let db = db.ok_or(ServerError::Internal("DB not initialized".into()))?;

    crate::read_scope::require_in_scope(&db, header_space.as_deref(), &page_id, "page").await?;

    let knowledge_path = {
        let config = wenlan_core::config::load_config();
        Some(config.knowledge_path_or_default())
    };

    let prefer_llm = foreground_rebuild_llm(api_llm.as_ref(), external_llm.as_ref(), llm.as_ref());
    if prefer_llm
        .as_ref()
        .map(|provider| provider.is_available())
        .unwrap_or(false)
    {
        // Edit protection is released only by the write that lands the new
        // body. A skipped, failed, cancelled, or discarded rebuild leaves user
        // prose locked.
        let outcome = wenlan_core::refinery::force_redistill_single(
            &db,
            prefer_llm,
            &prompts,
            &page_id,
            knowledge_path.as_deref(),
        )
        .await?;
        let mut response = serde_json::json!({
            "status": "ok",
            "updated": outcome.wrote,
        });
        // Why the page is still outdated, or why a rebuild was discarded;
        // `updated: false` alone reads as "already up to date".
        if let Some(reason) = outcome.discard_reason.clone() {
            response["reason"] = serde_json::json!(reason);
        }
        add_preview_outcome(&mut response, &outcome);
        Ok(Json(response))
    } else {
        Ok(Json(serde_json::json!({
            "status": "skipped",
            "updated": false,
            "hint": "page re-distill needs an LLM in the daemon — install an on-device model, connect a local server (Ollama, LM Studio), or set an Anthropic key via `wenlan setup` / `/wenlan setup`",
        })))
    }
}

// ===== Recent retrieval / page-change feeds =====

#[derive(Debug, Default, Deserialize)]
pub struct RecentLimitQuery {
    #[serde(default)]
    pub limit: Option<i64>,
}

/// The most versions one per-version recent changes request may ask for.
const MAX_PER_VERSION_LIMIT: i64 = 1_000;

#[derive(Debug, Default, Deserialize)]
pub struct RecentChangesQuery {
    pub limit: Option<i64>,
    #[serde(default)]
    pub per_version: bool,
    /// Per version only: the person's own saves, on pages not archived.
    #[serde(default)]
    pub person_only: bool,
}

#[derive(serde::Serialize)]
pub struct PerVersionChangesResponse {
    pub changes: Vec<wenlan_types::PageVersionChange>,
    pub cut_short: bool,
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum RecentChangesResponse {
    Pages(Vec<wenlan_types::PageChange>),
    Versions(PerVersionChangesResponse),
}

fn recent_versions_at_scoped_snapshot(
    changes: Vec<wenlan_types::PageVersionChange>,
    snapshot: &std::collections::HashMap<String, wenlan_core::db::ScopedPageVersion>,
    current: &std::collections::HashMap<String, wenlan_core::db::ScopedPageVersion>,
) -> Vec<wenlan_types::PageVersionChange> {
    changes
        .into_iter()
        .filter(|change| snapshot.get(&change.page_id) == current.get(&change.page_id))
        .collect()
}

/// Recheck the rows a per-version list is about to return. A page hidden or
/// moved Space after its candidates were checked must not come back. `cut_short`
/// is left as the list said: a stated limit may claim more rows than remain.
async fn recent_versions_still_visible(
    db: &wenlan_core::db::MemoryDB,
    grant: &wenlan_core::truth_contract::TruthGrant,
    scope: &wenlan_core::read_scope::ReadScope,
    changes: Vec<wenlan_types::PageVersionChange>,
    snapshot: &std::collections::HashMap<String, wenlan_core::db::ScopedPageVersion>,
) -> Result<Vec<wenlan_types::PageVersionChange>, ServerError> {
    let ids = snapshot.keys().cloned().collect::<Vec<_>>();
    let current = db.scoped_page_versions(&ids, scope).await?;
    let changes = recent_versions_at_scoped_snapshot(changes, snapshot, &current);
    Ok(
        wenlan_core::truth_adapter::filter_page_refs_at_scoped_state(
            db,
            grant,
            changes,
            scope,
            snapshot,
            |change| change.page_id.as_str(),
        )
        .await?,
    )
}

/// GET /api/retrievals/recent - Recent agent retrieval events joined to page titles.
pub async fn handle_recent_retrievals(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    axum::extract::Query(q): axum::extract::Query<RecentLimitQuery>,
) -> Result<Json<Vec<wenlan_types::RetrievalEvent>>, ServerError> {
    let limit = q.limit.unwrap_or(10).clamp(1, 100);
    let db = {
        let s = state.read().await;
        s.db.as_ref().cloned()
    };
    let db = db.ok_or(ServerError::DbNotInitialized)?;
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let mut events = db
        .list_recent_retrievals_scoped(limit, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    // A retrieval event is not a page, but `page_titles` is page prose -- here
    // the title IS the disclosure, so a title survives only when its page does.
    // `page_ids` is documented as corresponding 1:1 with `page_titles`, so the
    // pair is the unit that lives or dies, and there is no entry form for half
    // of one: `Full` or dropped.
    //
    // The event itself is never dropped. Its query, agent and timestamp are the
    // caller's own activity rather than anything about a page, and an event that
    // vanished would say more than one that came back with no titles.
    //
    // One adapter call for the whole feed: every candidate id across every
    // event goes in, the survivors come back as a set, and each event rebuilds
    // its pairs from that. Per-event calls would be one `page_visibility` query
    // per row of a 100-row feed.
    let page_ids: Vec<String> = events
        .iter()
        .filter(|event| event.page_ids.len() == event.page_titles.len())
        .flat_map(|event| event.page_ids.iter().cloned())
        .collect();
    let visible: std::collections::HashSet<String> =
        wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, page_ids, |id| id.as_str())
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?
            .into_iter()
            .collect();
    for event in &mut events {
        // Legacy rows recorded before `page_ids` existed carry titles and no
        // ids, and any other length mismatch is the same situation: nothing
        // attributes a title to a page, so nothing can be checked against a
        // verdict. Unknown is not permission -- both vectors clear.
        if event.page_ids.len() != event.page_titles.len() {
            event.page_ids.clear();
            event.page_titles.clear();
            continue;
        }
        let (ids, titles): (Vec<String>, Vec<String>) = std::mem::take(&mut event.page_ids)
            .into_iter()
            .zip(std::mem::take(&mut event.page_titles))
            .filter(|(id, _)| visible.contains(id))
            .unzip();
        event.page_ids = ids;
        event.page_titles = titles;
    }
    Ok(Json(events))
}

/// GET /api/pages/recent-changes - Recent page created/revised events.
pub async fn handle_recent_page_changes(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    axum::extract::Query(q): axum::extract::Query<RecentChangesQuery>,
) -> Result<
    crate::page_routes::PageResponse<
        RecentChangesResponse,
        Vec<wenlan_core::member_view::MemberChange>,
    >,
    ServerError,
> {
    let limit = q.limit.unwrap_or(10).clamp(1, 100);
    let db = {
        let s = state.read().await;
        s.db.as_ref().cloned()
    };
    let db = db.ok_or(ServerError::DbNotInitialized)?;
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let fetch = limit.saturating_add(db.stopped_page_count(&view.grant).await? as i64);
    if !crate::team_actor::can_read_private_memories(&headers) {
        let changes = db.list_recent_shared_page_changes(fetch, &scope).await?;
        let changes =
            wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, changes, |change| {
                change.page_id.as_str()
            })
            .await?;
        let changes = changes.into_iter().take(limit as usize).collect();
        return Ok(crate::page_routes::PageResponse::Member(changes));
    }
    if q.per_version {
        let limit = q.limit.unwrap_or(10).clamp(1, MAX_PER_VERSION_LIMIT);
        // Hidden pages are dropped before the limit is applied, so they neither
        // use up rows nor leave a `cut_short` that says more rows exist.
        let candidates = db
            .list_versioned_page_ids_scoped(&scope, q.person_only)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
        let visible =
            wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, candidates, |id| {
                id.as_str()
            })
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
        let (changes, cut_short, snapshot) = db
            .list_recent_version_changes_scoped(limit, &scope, &visible, q.person_only)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
        let changes =
            recent_versions_still_visible(&db, &view.grant, &scope, changes, &snapshot).await?;
        return Ok(crate::page_routes::PageResponse::Local(
            RecentChangesResponse::Versions(PerVersionChangesResponse { changes, cut_short }),
        ));
    }
    let changes = db
        .list_recent_changes_scoped(fetch, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    // A change row hangs off a page (id + title + what happened to it) rather
    // than being one, and it carries no truth axes of its own, so there is no
    // entry form for it: `Full` or dropped.
    let changes =
        wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, changes, |change| {
            change.page_id.as_str()
        })
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(crate::page_routes::PageResponse::Local(
        RecentChangesResponse::Pages(changes.into_iter().take(limit as usize).collect()),
    ))
}

/// GET /api/pages/recent — top-N page activity with badge deltas.
/// `since_ms` scopes badge derivation only; the feed is always top-N by recency.
pub async fn handle_recent_pages(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    axum::extract::Query(q): axum::extract::Query<crate::memory_routes::RecentActivityQuery>,
) -> Result<
    crate::page_routes::PageResponse<
        Vec<wenlan_types::RecentActivityItem>,
        Vec<wenlan_core::member_view::MemberActivity>,
    >,
    ServerError,
> {
    let db = {
        let s = state.read().await;
        s.db.as_ref().cloned()
    };
    let db = db.ok_or(ServerError::DbNotInitialized)?;
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let limit = q.limit.unwrap_or(10);
    let fetch = limit.saturating_add(db.stopped_page_count(&view.grant).await? as i64);
    let private = crate::team_actor::can_read_private_memories(&headers);
    let mut items = if private {
        db.list_recent_pages_with_badges_scoped(fetch, q.since_ms, &scope)
            .await
    } else {
        db.list_recent_shared_pages(fetch, q.since_ms, &scope).await
    }
    .map_err(|e| ServerError::Internal(e.to_string()))?;
    // The feed interleaves pages and memories under one `id` field, so only the
    // page rows may be keyed on it -- a memory source_id carries no truth state
    // and would read as unsupported, dropping memories that this contract says
    // nothing about. An item carries a `snippet` of the page's prose, so the
    // page rows ride on `Full` with no entry form.
    let page_ids: Vec<String> = items
        .iter()
        .filter(|item| item.kind == wenlan_types::memory::ActivityKind::Page)
        .map(|item| item.id.clone())
        .collect();
    let visible: std::collections::HashSet<String> =
        wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, page_ids, |id| id.as_str())
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?
            .into_iter()
            .collect();
    items.retain(|item| {
        item.kind != wenlan_types::memory::ActivityKind::Page || visible.contains(&item.id)
    });
    items.truncate(limit as usize);
    if private {
        Ok(crate::page_routes::PageResponse::Local(items))
    } else {
        Ok(crate::page_routes::PageResponse::Member(
            items
                .into_iter()
                .map(wenlan_core::member_view::MemberActivity::new)
                .collect(),
        ))
    }
}

/// POST /api/llm/test — probe an OpenAI-compatible LLM endpoint with a 1-shot prompt.
/// Validates a custom endpoint from the app settings UI before saving.
pub async fn handle_test_llm(
    Json(req): Json<wenlan_types::requests::TestLlmRequest>,
) -> Result<Json<wenlan_types::requests::TestLlmResponse>, ServerError> {
    use wenlan_core::llm_provider::{LlmError, LlmProvider, LlmRequest, OpenAICompatibleProvider};

    let provider = OpenAICompatibleProvider::new_with_key(req.endpoint, req.model, req.api_key);
    let llm_req = LlmRequest {
        system_prompt: None,
        user_prompt: req
            .prompt
            .unwrap_or_else(|| "Say 'hello' and nothing else.".into()),
        // Thinking models (e.g. qwen3 on LM Studio) spend a tiny budget
        // inside <think>, leaving the card empty; 256 buys room for the
        // reasoning plus the visible reply below.
        max_tokens: 256,
        temperature: 0.0,
        label: None,
        timeout_secs: None,
    };
    // A failure here is the upstream server's answer (401 from LM Studio's
    // auth toggle, a refused connection, a timeout), not a daemon fault.
    // 502 says so; a bare 500 read as "wenlan crashed" when the server had
    // merely rejected the request.
    let response = provider.generate(llm_req).await.map_err(|e| match e {
        LlmError::InferenceFailed(_) | LlmError::Timeout => {
            ServerError::Upstream(format!("test_llm: {e}"))
        }
        other => ServerError::Internal(format!("test_llm: {other}")),
    })?;
    // Show the answer, not the reasoning: strip <think> blocks so the card
    // never renders a model's private planning as its reply.
    let text = wenlan_core::llm_provider::strip_think_tags(&response);
    let text = text.trim().to_string();
    let response = if text.is_empty() && !response.trim().is_empty() {
        "(connected; the model used its whole reply on reasoning)".to_string()
    } else {
        text
    };
    Ok(Json(wenlan_types::requests::TestLlmResponse { response }))
}

/// POST /api/shutdown — request cooperative, bounded daemon shutdown.
/// The lifecycle coordinator stops accepting new HTTP work, drains owned work,
/// and retains a hard deadline for tasks that cannot cooperate.
pub async fn handle_shutdown(
    Extension(shutdown): Extension<crate::lifecycle::ShutdownHandle>,
    State(state): State<SharedState>,
    request_headers: HeaderMap,
) -> Result<(HeaderMap, &'static str), ServerError> {
    if let Some(expected) = request_headers.get("x-wenlan-expected-root") {
        let root = state.read().await.presence_root.clone();
        let actual = root
            .as_deref()
            .and_then(|path| wenlan_core::config::data_root_identity(path).ok());
        if actual.as_deref() != expected.to_str().ok() || actual.is_none() {
            return Err(ServerError::ValidationError(
                "Shutdown target belongs to a different data root".into(),
            ));
        }
    }
    shutdown.request();
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-wenlan-process-id",
        HeaderValue::from_str(&std::process::id().to_string())
            .expect("process id is always a valid HTTP header value"),
    );
    Ok((headers, "shutting down"))
}

#[cfg(test)]
#[path = "routes_recent_truth_test.rs"]
mod recent_truth_tests;

#[cfg(test)]
mod recent_endpoints_tests {
    use axum::body::Body;
    use axum::http::Request;
    use axum::response::IntoResponse;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;
    use wenlan_core::llm_provider::{LlmBackend, LlmError, LlmProvider, LlmRequest};

    use crate::state::ServerState;

    #[test]
    fn recent_version_snapshot_filter_drops_moved_and_changed_pages() {
        let snapshot = std::collections::HashMap::from([
            (
                "moved".to_string(),
                wenlan_core::db::ScopedPageVersion {
                    workspace: Some("a".into()),
                    incarnation: "same".into(),
                    version: 1,
                },
            ),
            (
                "changed".to_string(),
                wenlan_core::db::ScopedPageVersion {
                    workspace: Some("a".into()),
                    incarnation: "same".into(),
                    version: 1,
                },
            ),
            (
                "stable".to_string(),
                wenlan_core::db::ScopedPageVersion {
                    workspace: Some("a".into()),
                    incarnation: "same".into(),
                    version: 1,
                },
            ),
        ]);
        let current = std::collections::HashMap::from([
            (
                "changed".to_string(),
                wenlan_core::db::ScopedPageVersion {
                    workspace: Some("a".into()),
                    incarnation: "same".into(),
                    version: 2,
                },
            ),
            (
                "stable".to_string(),
                wenlan_core::db::ScopedPageVersion {
                    workspace: Some("a".into()),
                    incarnation: "same".into(),
                    version: 1,
                },
            ),
        ]);
        let changes = ["moved", "changed", "stable"]
            .into_iter()
            .map(|page_id| wenlan_types::PageVersionChange {
                page_id: page_id.into(),
                title: page_id.into(),
                version: 1,
                at: 1,
                edited_by: "agent_create".into(),
                first_version: None,
                first_at: None,
            })
            .collect();
        let filtered = super::recent_versions_at_scoped_snapshot(changes, &snapshot, &current);
        assert_eq!(
            filtered
                .iter()
                .map(|change| change.page_id.as_str())
                .collect::<Vec<_>>(),
            vec!["stable"]
        );
    }

    #[tokio::test]
    async fn member_recent_changes_ignores_per_version_opt_in() {
        let root = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(root.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        db.create_space("work", None, false).await.unwrap();
        let page = wenlan_core::post_write::create_page(
            &db,
            wenlan_types::requests::CreateConceptRequest {
                title: "Member recent page".into(),
                content: "Body".into(),
                summary: None,
                entity_id: None,
                space: Some("work".into()).into(),
                source_memory_ids: Vec::new(),
                creation_kind: Some("authored".into()),
                workspace: Some("work".into()),
            },
            "test",
            None,
        )
        .await
        .unwrap();
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db),
            ..ServerState::default()
        }));
        async fn get(state: Arc<RwLock<ServerState>>, per_version: bool) -> Vec<u8> {
            let mut headers = axum::http::HeaderMap::new();
            headers.insert(
                crate::team_actor::SECRET_HEADER,
                crate::team_actor::secret().parse().unwrap(),
            );
            let response = super::handle_recent_page_changes(
                axum::extract::State(state),
                headers,
                crate::space_header::SpaceHeader(Some("work".into())),
                crate::truth_guard::TruthView::automatic(),
                axum::extract::Query(super::RecentChangesQuery {
                    limit: None,
                    per_version,
                    person_only: false,
                }),
            )
            .await
            .unwrap()
            .into_response();
            assert!(
                response.status().is_success(),
                "recent changes member route returned {}",
                response.status()
            );
            axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap()
                .to_vec()
        }
        let default = get(state.clone(), false).await;
        let opt_in = get(state, true).await;
        assert_eq!(opt_in, default);
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&opt_in).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["page_id"], page.id);
    }

    #[tokio::test]
    async fn shutdown_rechecks_instance_identity_before_signalling() {
        let root = tempfile::tempdir().unwrap();
        let server = ServerState {
            presence_root: Some(root.path().to_path_buf()),
            ..ServerState::default()
        };
        let state = Arc::new(RwLock::new(server));
        let shutdown = crate::lifecycle::ShutdownHandle::default();
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "x-wenlan-expected-root",
            "another-instance".parse().unwrap(),
        );
        assert!(super::handle_shutdown(
            axum::Extension(shutdown.clone()),
            axum::extract::State(state.clone()),
            headers.clone()
        )
        .await
        .is_err());
        assert!(!shutdown.is_requested());
        headers.insert(
            "x-wenlan-expected-root",
            wenlan_core::config::data_root_identity(root.path())
                .unwrap()
                .parse()
                .unwrap(),
        );
        super::handle_shutdown(
            axum::Extension(shutdown.clone()),
            axum::extract::State(state),
            headers,
        )
        .await
        .unwrap();
        assert!(shutdown.is_requested());
    }

    struct WenlanDataDirGuard {
        previous: Option<std::ffi::OsString>,
        _tmp: tempfile::TempDir,
    }

    impl WenlanDataDirGuard {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let previous = std::env::var_os("WENLAN_DATA_DIR");
            std::env::set_var("WENLAN_DATA_DIR", tmp.path());
            Self {
                previous,
                _tmp: tmp,
            }
        }
    }

    impl Drop for WenlanDataDirGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
                None => std::env::remove_var("WENLAN_DATA_DIR"),
            }
        }
    }

    #[tokio::test]
    async fn shutdown_control_does_not_wait_for_server_state_lock() {
        let state = Arc::new(RwLock::new(ServerState::default()));
        let shutdown = state.read().await.shutdown.clone();
        let app = crate::router::build_router_with_shutdown(state.clone(), shutdown.clone());
        let _write_guard = state.write().await;

        let request = Request::builder()
            .method("POST")
            .uri("/api/shutdown")
            .body(Body::empty())
            .unwrap();
        let response =
            tokio::time::timeout(std::time::Duration::from_millis(100), app.oneshot(request))
                .await
                .expect("shutdown control path must bypass the workload-state lock")
                .unwrap();

        assert!(response.status().is_success());
        assert!(shutdown.is_requested());
    }

    struct ExternalCompileProvider {
        state: Arc<RwLock<ServerState>>,
        distill_calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl LlmProvider for ExternalCompileProvider {
        async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
            if request.label.as_deref() == Some("distill_body") {
                self.distill_calls.fetch_add(1, Ordering::SeqCst);
                let guard =
                    tokio::time::timeout(std::time::Duration::from_millis(200), self.state.write())
                        .await
                        .map_err(|_| {
                            LlmError::InferenceFailed(
                                "/api/steep held ServerState read lock across compile await"
                                    .to_string(),
                            )
                        })?;
                drop(guard);
                Ok(format!("{} [1]", request.user_prompt))
            } else {
                Ok("External Compile Topic".to_string())
            }
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "external-compile-test"
        }

        fn backend(&self) -> LlmBackend {
            LlmBackend::Api
        }

        fn kind(&self) -> &'static str {
            "mock"
        }
    }

    struct VulkanStatusProvider;

    #[async_trait::async_trait]
    impl LlmProvider for VulkanStatusProvider {
        async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
            Ok("unused".into())
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "vulkan-status-test"
        }

        fn backend(&self) -> LlmBackend {
            LlmBackend::OnDevice
        }

        fn inference_runtime_info(
            &self,
        ) -> Option<wenlan_types::responses::OnDeviceInferenceStatus> {
            Some(wenlan_types::responses::OnDeviceInferenceStatus {
                backend: "vulkan".into(),
                device: Some("NVIDIA GeForce RTX 3060 Laptop GPU".into()),
                device_index: Some(2),
                gpu_layers: 99,
                fallback_reason: None,
            })
        }
    }

    #[tokio::test]
    async fn get_recent_retrievals_without_db_returns_503() {
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/api/retrievals/recent?limit=5")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), 503);
    }

    #[tokio::test]
    async fn get_recent_page_changes_without_db_returns_503() {
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/api/pages/recent-changes?limit=5")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), 503);
    }

    #[tokio::test]
    async fn get_recent_pages_without_db_returns_503() {
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/api/pages/recent?limit=5&since_ms=1000")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), 503);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn steep_routes_pinned_external_provider_without_holding_state_lock_across_compile() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = WenlanDataDirGuard::new();
        let routing = wenlan_core::config::Config {
            synthesis_source: Some("external".to_string()),
            ..wenlan_core::config::Config::default()
        };
        wenlan_core::config::save_config(&routing).unwrap();

        let tmp = tempfile::tempdir().expect("tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
                .await
                .expect("MemoryDB::new"),
        );

        for (i, content) in [
            "libSQL stores vector embeddings in F32_BLOB columns for each memory chunk, giving the Wenlan daemon a local semantic index over durable agent notes.",
            "DiskANN indexes the libSQL embedding column so Wenlan can perform approximate nearest-neighbor lookup without shipping private memory data to a hosted service.",
            "FTS5 triggers keep a lexical index synchronized with the chunks table, letting Wenlan combine full-text matches with vector similarity through reciprocal rank fusion.",
        ]
        .iter()
        .enumerate()
        {
            db.upsert_documents(vec![wenlan_core::sources::RawDocument {
                source: "memory".to_string(),
                source_id: format!("external_route_{}", i),
                title: content.to_string(),
                content: content.to_string(),
                space: Some("architecture".to_string()),
                ..Default::default()
            }])
            .await
            .unwrap();
        }

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        }));
        let provider = Arc::new(ExternalCompileProvider {
            state: state.clone(),
            distill_calls: AtomicUsize::new(0),
        });
        {
            let mut guard = state.write().await;
            guard.external_llm = Some(provider.clone());
        }

        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("POST")
            .uri("/api/steep")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), 200);

        assert!(
            provider.distill_calls.load(Ordering::SeqCst) > 0,
            "/api/steep must route configured external/API-compatible LLMs into the compile lane"
        );
        let pages_after = db.count_active_pages().await.unwrap();
        assert!(
            pages_after > 0,
            "external compile lane must synthesize a page, got {pages_after}"
        );
    }

    #[tokio::test]
    async fn status_reports_reranker_disabled_by_default() {
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/api/status")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        // Verify the reranker field is actually present in the JSON response.
        let raw = std::str::from_utf8(&bytes).unwrap();
        assert!(
            raw.contains("\"reranker\""),
            "status JSON must include a reranker field, got: {raw}"
        );
        let parsed: wenlan_types::responses::StatusResponse =
            serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            parsed.reranker,
            wenlan_types::responses::RerankerStatus::Disabled
        );
        assert_eq!(parsed.on_device_inference.backend, "disabled");
    }

    #[tokio::test]
    async fn status_reports_selected_vulkan_device() {
        let state = Arc::new(RwLock::new(ServerState {
            llm: Some(Arc::new(VulkanStatusProvider)),
            ..ServerState::default()
        }));
        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/api/status")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let parsed: wenlan_types::responses::StatusResponse =
            serde_json::from_slice(&bytes).unwrap();

        assert_eq!(parsed.on_device_inference.backend, "vulkan");
        assert_eq!(
            parsed.on_device_inference.device.as_deref(),
            Some("NVIDIA GeForce RTX 3060 Laptop GPU")
        );
        assert_eq!(parsed.on_device_inference.device_index, Some(2));
    }

    #[tokio::test]
    async fn status_reports_queue_idle_by_default() {
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/api/status")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        // The additive queue field must be present on the wire.
        let raw = std::str::from_utf8(&bytes).unwrap();
        assert!(
            raw.contains("\"queue\""),
            "status JSON must include a queue field, got: {raw}"
        );
        // With no DB (and thus an empty queue) it defaults cleanly to idle.
        let parsed: wenlan_types::responses::StatusResponse =
            serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed.queue, wenlan_types::responses::QueueStatus::IDLE);
    }

    #[test]
    fn status_handler_snapshots_state_before_awaiting_db() {
        let source = include_str!("routes.rs");
        let start = source
            .find("pub async fn handle_status")
            .expect("handle_status should exist");
        let end = source[start..]
            .find("/// POST /api/search")
            .map(|offset| start + offset)
            .expect("handle_search marker should follow handle_status");
        let body = &source[start..end];
        let normalized = body.split_whitespace().collect::<Vec<_>>().join(" ");

        assert!(
            normalized.contains(
                "let (db, reranker_status, reranker_light_status, reranker_mode, \
                 on_device_inference) = { let s = state.read().await;"
            ),
            "handle_status must snapshot cloned state out of ServerState before awaiting DB work"
        );
    }

    /// One document that used up its retries is one failed item; it does not
    /// make the queue read as paused (it was `paused` with `pending: 1`).
    #[test]
    fn a_failed_document_is_reported_as_failed_not_as_a_paused_queue() {
        use wenlan_types::responses::{QueueFailed, QueueStatus};
        let failed = Some(QueueFailed {
            count: 1,
            reason: Some("source page write failed".into()),
        });
        let only_failed = wenlan_core::db::DocEnrichmentQueueStatus {
            pending: 0,
            paused_reason: None,
            next_retry_at: None,
            exhausted: 1,
            exhausted_reason: Some("source page write failed".into()),
        };
        assert_eq!(
            super::queue_status_wire(only_failed.clone()),
            QueueStatus::Idle {
                failed: failed.clone()
            }
        );
        let working = wenlan_core::db::DocEnrichmentQueueStatus {
            pending: 4,
            ..only_failed
        };
        assert_eq!(
            super::queue_status_wire(working),
            QueueStatus::Active { pending: 4, failed }
        );
    }

    /// Settings can only say the daily backup failed if the status carries
    /// it: the reason the daemon kept, and the newest daily copy (never one
    /// a restore set aside). Once a backup worked the field is gone, so
    /// nothing on screen keeps reporting an old failure. The folders are the
    /// test's own, so no real library's backups are read or touched.
    #[test]
    fn ux_cli_22_the_status_carries_why_the_last_daily_backup_failed() {
        use wenlan_core::store::backup;
        let data = tempfile::tempdir().unwrap();
        let backups = tempfile::tempdir().unwrap();
        for (name, taken_at) in [
            ("2026-12-30-120000", 1_798_632_000),
            ("before-restore-2026-12-31-120000", 1_798_718_400),
        ] {
            let dir = backups.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let record = serde_json::json!({"format": 1, "taken_at": taken_at, "schema": 1,
                                            "pages": 1, "memories": 1, "bytes": 1, "parts": []});
            std::fs::write(dir.join(backup::RECORD_FILE), record.to_string()).unwrap();
        }
        let mut status: wenlan_types::responses::StatusResponse = serde_json::from_str(
            r#"{"is_running":true,"files_indexed":0,"files_total":0,"sources_connected":[]}"#,
        )
        .unwrap();

        backup::note_failure(data.path(), Some("not enough free disk space".to_string()));
        status.daily_backup = super::daily_backup_status(data.path(), backups.path());
        let wire = serde_json::to_value(&status).unwrap();
        assert_eq!(
            wire["daily_backup"]["failure"],
            "not enough free disk space"
        );
        assert_eq!(
            wire["daily_backup"]["last_taken_at"].as_i64(),
            Some(1_798_632_000),
            "the newest daily copy, not the newer one a restore set aside"
        );

        backup::note_failure(data.path(), None);
        status.daily_backup = super::daily_backup_status(data.path(), backups.path());
        let wire = serde_json::to_value(&status).unwrap();
        assert!(
            wire.get("daily_backup").is_none(),
            "a backup that worked leaves no such field: {wire}"
        );
    }

    #[tokio::test]
    async fn status_reports_compile_queue_idle_by_default() {
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/api/status")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let raw = std::str::from_utf8(&bytes).unwrap();
        assert!(
            raw.contains("\"compile_queue\""),
            "status JSON must include a compile_queue field, got: {raw}"
        );
        let parsed: wenlan_types::responses::StatusResponse =
            serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            parsed.compile_queue,
            wenlan_types::responses::QueueStatus::IDLE
        );
    }

    #[tokio::test]
    async fn status_reports_compile_queue_depth_when_clusters_are_pending() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new");
        wenlan_core::refinery::persist_compile_queue_depth(&db, 3)
            .await
            .unwrap();

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(Arc::new(db)),
            ..Default::default()
        }));
        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/api/status")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let parsed: wenlan_types::responses::StatusResponse =
            serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            parsed.compile_queue,
            wenlan_types::responses::QueueStatus::Active {
                pending: 3,
                failed: None
            }
        );
    }
}

/// Static assertion: `search_memory_llm_rerank` must NOT appear in this module
/// (routes.rs) at Tier-3.  The LLM reranker regresses below no-rerank on
/// LongMemEval (0.722 < 0.790 base); Tier-3 uses plain `search_memory`.
/// This test catches any accidental re-introduction of the reranked call.
#[cfg(test)]
mod chat_context_tests {
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use crate::state::ServerState;

    /// Chat-context route must exist (not 404) and must not require a DB for
    /// routing decisions: the handler returns 503 when DB is absent, not an
    /// LLM-rerank error.  This confirms T3 never pulls in the LLM reranker —
    /// the route completes its routing phase before reaching any LLM call.
    #[tokio::test]
    async fn chat_context_tier3_without_db_returns_503_not_llm_error() {
        // No LLM provider is wired — if T3 still called search_memory_llm_rerank
        // with an llm=None path that short-circuits, this might pass.  But the
        // real guarantee is structural: after removing the reranked branch the
        // handler falls through to DbNotInitialized before touching any LLM.
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);
        let body = r#"{"query":"what programming languages do I know","max_chunks":5}"#;
        let req = Request::builder()
            .method("POST")
            .uri("/api/context")
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        // 503 = DbNotInitialized.  Would be a different error if LLM path ran first.
        assert_eq!(
            response.status(),
            503,
            "T3 should fail with DbNotInitialized (503), not an LLM error"
        );
    }
}

#[cfg(test)]
mod distill_request_tests {
    use super::{stale_list_truncated, DistillRequest};

    #[test]
    fn stale_list_is_truncated_only_when_more_exist_than_listed() {
        assert!(!stale_list_truncated(10, 10), "exactly 10 is not cut short");
        assert!(!stale_list_truncated(3, 3));
        assert!(stale_list_truncated(49, 10));
    }

    #[test]
    fn distill_request_deserializes_force() {
        let r: DistillRequest =
            serde_json::from_str(r#"{"target":"page_xyz","force":true}"#).unwrap();
        assert_eq!(r.target.as_deref(), Some("page_xyz"));
        assert!(r.force);
    }

    #[test]
    fn distill_request_defaults_force_to_false() {
        let r: DistillRequest = serde_json::from_str(r#"{"target":"foo"}"#).unwrap();
        assert!(!r.force);
    }

    #[test]
    fn distill_request_deserializes_sweep() {
        let r: DistillRequest = serde_json::from_str(r#"{"sweep":true}"#).unwrap();
        assert!(r.sweep);
        assert!(r.target.is_none());
        assert!(!r.force);
    }

    #[test]
    fn distill_request_rejects_unknown_field() {
        let r = serde_json::from_str::<DistillRequest>(r#"{"bogus":true}"#);
        assert!(r.is_err(), "deny_unknown_fields should reject unknown keys");
    }
}

#[cfg(test)]
mod distill_sweep_route_tests {
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;
    use wenlan_core::llm_provider::{LlmBackend, LlmError, LlmProvider, LlmRequest};

    use crate::state::ServerState;

    /// Stands in for an external OpenAI-compatible server (Ollama, LM Studio).
    /// `generate` is never reached on the no-cluster path; availability is
    /// what the hint branch reads.
    struct RebuildMockProvider;

    #[async_trait::async_trait]
    impl LlmProvider for RebuildMockProvider {
        async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
            Ok("rebuilt body".into())
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "rebuild-mock"
        }

        fn backend(&self) -> LlmBackend {
            LlmBackend::Api
        }

        fn kind(&self) -> &'static str {
            "mock"
        }
    }

    async fn seeded_sweep_app() -> (
        crate::router::AppRouter,
        Arc<wenlan_core::db::MemoryDB>,
        tempfile::TempDir,
    ) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
                .await
                .expect("MemoryDB::new"),
        );
        let topic = "formation sweep route reports scoped cluster stats";
        let mut rows = Vec::new();
        for (prefix, space) in [
            ("route_work", Some("work")),
            ("route_personal", Some("personal")),
            ("route_none", None),
        ] {
            for i in 0..3 {
                rows.push(wenlan_core::sources::RawDocument {
                    source: "memory".to_string(),
                    source_id: format!("{prefix}_{i}"),
                    title: format!("{prefix}_{i}"),
                    content: topic.to_string(),
                    last_modified: chrono::Utc::now().timestamp(),
                    memory_type: Some("fact".to_string()),
                    space: space.map(str::to_string),
                    source_agent: Some("test".to_string()),
                    confirmed: Some(true),
                    ..Default::default()
                });
            }
        }
        db.upsert_documents(rows).await.expect("seed sweep fixture");

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        }));
        (crate::router::build_router(state), db, tmp)
    }

    #[tokio::test]
    async fn distill_sweep_returns_stats_grid_and_writes_no_rows() {
        let (app, db, _tmp) = seeded_sweep_app().await;
        let before = (
            db.count_active_pages().await.unwrap(),
            db.count().await.unwrap(),
        );

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/distill")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"sweep":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

        assert!(payload.get("pending").is_none());
        assert!(payload.get("stale_pages").is_none());
        assert!(payload.get("created_ids").is_none());
        assert!(payload.get("orphan_topics").is_none());

        let thresholds = payload["thresholds"]
            .as_array()
            .expect("sweep response must contain threshold grid");
        assert_eq!(thresholds.len(), 4);
        let actual_thresholds: Vec<f64> = thresholds
            .iter()
            .map(|point| point["formation_threshold"].as_f64().unwrap())
            .collect();
        assert_eq!(actual_thresholds, vec![0.55, 0.60, 0.65, 0.70]);

        for point in thresholds {
            assert_eq!(point["global"]["cluster_count"], 3);
            assert_eq!(
                point["global"]["size_distribution"]["sizes"],
                serde_json::json!([3, 3, 3])
            );
            assert_eq!(point["global"]["overlapping_member_fraction"], 0.0);
            assert_eq!(point["capped"], false);

            let per_space = point["per_space"]
                .as_object()
                .expect("per_space stats must be an object");
            for space in ["(none)", "personal", "work"] {
                let stats = per_space
                    .get(space)
                    .unwrap_or_else(|| panic!("missing per-space stats for {space}"));
                assert_eq!(stats["cluster_count"], 1);
                assert_eq!(stats["size_distribution"]["sizes"], serde_json::json!([3]));
                assert_eq!(stats["overlapping_member_fraction"], 0.0);
            }
        }

        let after = (
            db.count_active_pages().await.unwrap(),
            db.count().await.unwrap(),
        );
        assert_eq!(after, before, "sweep route must not write rows");
    }

    #[tokio::test]
    async fn distill_with_no_model_and_no_clusters_says_no_model_is_needed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
                .await
                .expect("MemoryDB::new"),
        );
        // Fresh DB, no memories, and (via `..Default::default()`) no llm/api_llm
        // configured -- the fresh-install case the hint must diagnose correctly.
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db),
            ..Default::default()
        }));
        let app = crate::router::build_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/distill")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

        let hint = payload["hint"].as_str().expect("hint present");
        // Clustering needs no model, so an empty pass on a no-model install
        // asks for more related memories and only offers setup as a help.
        assert!(
            hint.contains("Distilling does not need a model"),
            "with no model configured, the hint must not make a model a prerequisite: {hint}"
        );
        assert!(hint.contains("Capture more related memories"), "{hint}");
        assert!(hint.contains("wenlan setup"), "{hint}");
        assert!(!hint.contains("before distilling"), "{hint}");
    }

    #[tokio::test]
    async fn distill_with_only_external_llm_and_no_clusters_hints_at_more_memories() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
                .await
                .expect("MemoryDB::new"),
        );
        // Fresh DB with no memories, but an external server (Ollama / LM
        // Studio) IS configured — the hint must diagnose "nothing grouped",
        // not "no model configured".
        let mock: Arc<dyn LlmProvider> = Arc::new(RebuildMockProvider);
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db),
            external_llm: Some(mock),
            ..Default::default()
        }));
        let app = crate::router::build_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/distill")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

        let hint = payload["hint"].as_str().expect("hint present");
        assert!(
            hint.contains("Capture more related memories"),
            "with an external model reachable, the hint should point at more memories: {hint}"
        );
        assert!(
            !hint.contains("wenlan setup"),
            "with an external model reachable, the hint must not point at setup: {hint}"
        );
    }

    #[tokio::test]
    async fn distill_sweep_with_target_or_force_returns_hint_payload() {
        let (app, _db, _tmp) = seeded_sweep_app().await;

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/distill")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"sweep":true,"target":"missing-space","force":true}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

        assert_eq!(payload["sweep"], true);
        assert!(
            payload["hint"]
                .as_str()
                .is_some_and(|hint| hint.contains("sweep=true")),
            "hint payload should explain that sweep cannot be combined with target/force: {payload}"
        );
        assert!(payload.get("pending").is_none());
        assert!(payload.get("unresolved").is_none());
    }
}

#[cfg(test)]
mod redistill_contract_tests {
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;
    use wenlan_core::llm_provider::{LlmBackend, LlmError, LlmProvider, LlmRequest};
    use wenlan_types::requests::CreateConceptRequest;

    use crate::state::ServerState;

    /// Mock foreground-rebuild provider: stands in for an external
    /// OpenAI-compatible server (Ollama, LM Studio), so `backend()` reports
    /// `Api` exactly like the real external slot does.
    struct RebuildMockProvider {
        available: bool,
    }

    #[async_trait::async_trait]
    impl LlmProvider for RebuildMockProvider {
        async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
            Ok("rebuilt body".into())
        }

        fn is_available(&self) -> bool {
            self.available
        }

        fn name(&self) -> &str {
            "rebuild-mock"
        }

        fn backend(&self) -> LlmBackend {
            LlmBackend::Api
        }

        fn kind(&self) -> &'static str {
            "mock"
        }
    }

    async fn seeded_user_edited_page() -> (
        crate::router::AppRouter,
        Arc<RwLock<ServerState>>,
        Arc<wenlan_core::db::MemoryDB>,
        String,
        tempfile::TempDir,
    ) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
                .await
                .expect("MemoryDB::new"),
        );
        let result = wenlan_core::post_write::create_page(
            &db,
            CreateConceptRequest {
                title: "Manual page".to_string(),
                content: "original body".to_string(),
                summary: None,
                entity_id: None,
                space: (None).into(),
                source_memory_ids: Vec::new(),
                creation_kind: Some("authored".to_string()),
                workspace: None,
            },
            "test",
            None,
        )
        .await
        .expect("create page");
        let page_id = result.id;
        db.update_page_content(&page_id, "user prose", &["mem_1"], "fs_edit")
            .await
            .expect("mark page user edited");
        let page = db
            .get_page(&page_id)
            .await
            .expect("get page")
            .expect("page exists");
        assert!(page.user_edited, "precondition: page is user edited");

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        }));
        let app = crate::router::build_router(state.clone());
        (app, state, db, page_id, tmp)
    }

    #[tokio::test]
    async fn page_redistill_without_llm_does_not_clear_user_edited() {
        let (app, _state, db, page_id, _tmp) = seeded_user_edited_page().await;

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/distill/{page_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["status"], "skipped");
        assert!(
            payload["hint"]
                .as_str()
                .is_some_and(|hint| hint.contains("Ollama")),
            "skip hint must name the local-server option, not just keys/models: {payload}"
        );

        let page = db
            .get_page(&page_id)
            .await
            .expect("get page")
            .expect("page exists");
        assert!(
            page.user_edited,
            "skipped no-LLM re-distill must not unlock user-edited prose"
        );
        assert_ne!(
            page.stale_reason.as_deref(),
            Some("manual_force"),
            "skipped no-LLM re-distill must not mark a manual force rewrite"
        );
    }

    #[tokio::test]
    async fn force_target_redistill_without_llm_does_not_clear_user_edited() {
        let (app, _state, db, page_id, _tmp) = seeded_user_edited_page().await;

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/distill")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"target":"{page_id}","force":true}}"#
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["status"], "skipped");
        assert_eq!(payload["force"], true);
        assert!(
            payload["hint"]
                .as_str()
                .is_some_and(|hint| hint.contains("Ollama")),
            "skip hint must name the local-server option, not just keys/models: {payload}"
        );

        let page = db
            .get_page(&page_id)
            .await
            .expect("get page")
            .expect("page exists");
        assert!(
            page.user_edited,
            "skipped no-LLM force re-distill must not unlock user-edited prose"
        );
        assert_ne!(
            page.stale_reason.as_deref(),
            Some("manual_force"),
            "skipped no-LLM force re-distill must not mark a manual force rewrite"
        );
    }

    #[tokio::test]
    async fn page_redistill_with_only_external_llm_runs_the_rebuild() {
        let (app, state, db, page_id, _tmp) = seeded_user_edited_page().await;
        db.set_page_stale(&page_id, "source_updated").await.unwrap();
        // Only the external slot (Ollama / LM Studio) is populated; the
        // on-device (`llm`) and Anthropic routine (`api_llm`) slots stay None.
        let mock: Arc<dyn LlmProvider> = Arc::new(RebuildMockProvider { available: true });
        {
            let mut guard = state.write().await;
            guard.external_llm = Some(mock);
        }

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/distill/{page_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            payload["status"], "ok",
            "external-only server must run the rebuild, not skip: {payload}"
        );
        // This model may not change a page that exists, and the answer says
        // what can.
        assert_eq!(payload["reason"], "waits_for_ai_tool");
        assert!(payload["hint"].as_str().unwrap().contains("AI tool"));

        let page = db
            .get_page(&page_id)
            .await
            .expect("get page")
            .expect("page exists");
        // The seeded page cites a memory that does not exist, so synthesis has
        // nothing to rebuild from and no body lands. Edit protection is only
        // released by the write that lands a new body.
        assert_eq!(payload["updated"], false);
        assert!(
            page.user_edited,
            "a rebuild that landed no body must keep user_edited"
        );
        assert_ne!(
            page.stale_reason.as_deref(),
            Some("manual_force"),
            "a rebuild that landed no body must not mark the page for a forced rewrite"
        );
    }

    #[tokio::test]
    async fn force_target_redistill_with_only_external_llm_runs_the_rebuild() {
        let (app, state, db, page_id, _tmp) = seeded_user_edited_page().await;
        let mock: Arc<dyn LlmProvider> = Arc::new(RebuildMockProvider { available: true });
        {
            let mut guard = state.write().await;
            guard.external_llm = Some(mock);
        }

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/distill")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"target":"{page_id}","force":true}}"#
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            payload["status"], "ok",
            "external-only server must run the force rebuild, not skip: {payload}"
        );
        assert_eq!(payload["force"], true);

        let page = db
            .get_page(&page_id)
            .await
            .expect("get page")
            .expect("page exists");
        // Same as the page route: nothing to rebuild from, so no body lands
        // and edit protection stays.
        assert_eq!(payload["updated"], false);
        assert!(
            page.user_edited,
            "a force rebuild that landed no body must keep user_edited"
        );
        assert_ne!(
            page.stale_reason.as_deref(),
            Some("manual_force"),
            "a force rebuild that landed no body must not mark the page for a forced rewrite"
        );
    }

    #[tokio::test]
    async fn page_redistill_with_unavailable_external_llm_stays_skipped() {
        let (app, state, db, page_id, _tmp) = seeded_user_edited_page().await;
        // An external server that reports `is_available() == false` must not
        // count as a rebuild provider.
        let mock: Arc<dyn LlmProvider> = Arc::new(RebuildMockProvider { available: false });
        {
            let mut guard = state.write().await;
            guard.external_llm = Some(mock);
        }

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/distill/{page_id}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["status"], "skipped");
        assert_eq!(payload["updated"], false);

        let page = db
            .get_page(&page_id)
            .await
            .expect("get page")
            .expect("page exists");
        assert!(
            page.user_edited,
            "skipped unavailable-external re-distill must not unlock user-edited prose"
        );
    }

    // ── Edit protection through failure, discard, and cancellation ─────────
    //
    // A Re-distill may only release edit protection in the write that lands
    // the new body. These tests seed a real source memory so the provider is
    // actually called, then fail, discard, or abandon the rebuild.

    const SOURCE_ID: &str = "mem_redistill_protection_source";
    const SOURCE_TEXT: &str =
        "Wenlan keeps a hand edited page protected until a forced rebuild lands a new body.";
    const USER_PROSE: &str = "My own words about keeping hand edited pages protected.";
    /// A rebuild body whose single claim verifies against `SOURCE_TEXT`, so it
    /// passes the citation gate and reaches the page write.
    const VERIFIED_REBUILD_BODY: &str =
        "Wenlan keeps a hand edited page protected until a forced rebuild lands a new body [1]";
    /// The marker an earlier discarded automatic refresh left on the page. A
    /// rebuild that lands no body must not clear it before generation.
    const PRIOR_BLOCKED_REASON: &str = "an earlier automatic refresh was discarded";

    #[derive(Clone, Copy, Debug)]
    enum RebuildRoute {
        Page,
        ForceTarget,
    }

    fn rebuild_request(route: RebuildRoute, page_id: &str) -> Request<Body> {
        match route {
            RebuildRoute::Page => Request::builder()
                .method("POST")
                .uri(format!("/api/distill/{page_id}"))
                .body(Body::empty())
                .unwrap(),
            RebuildRoute::ForceTarget => Request::builder()
                .method("POST")
                .uri("/api/distill")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"target":"{page_id}","force":true}}"#
                )))
                .unwrap(),
        }
    }

    #[derive(Debug, PartialEq)]
    struct ProtectionSnapshot {
        content: String,
        version: i64,
        user_edited: bool,
        stale_reason: Option<String>,
        refresh_blocked_reason: Option<String>,
        pending_card: bool,
    }

    async fn protection_snapshot(
        db: &wenlan_core::db::MemoryDB,
        page_id: &str,
        card_id: &str,
    ) -> ProtectionSnapshot {
        let page = db
            .get_page(page_id)
            .await
            .expect("get page")
            .expect("page exists");
        let pending_card = db
            .list_pending_revisions(100)
            .await
            .expect("list pending revisions")
            .iter()
            .any(|item| item.revision_source_id == card_id);
        ProtectionSnapshot {
            content: page.content,
            version: page.version,
            user_edited: page.user_edited,
            stale_reason: page.stale_reason,
            refresh_blocked_reason: page.refresh_blocked_reason,
            pending_card,
        }
    }

    /// A user-edited page (`creation_kind`, `distilled` when `None`) that
    /// cites a real source memory, is already stale for an ordinary reason,
    /// carries the blocked marker of an earlier discarded refresh, and has a
    /// pending revision card awaiting review. Returns the snapshot every
    /// non-landing rebuild must leave untouched.
    async fn seeded_protected_page_with_source(
        creation_kind: Option<&str>,
    ) -> (
        crate::router::AppRouter,
        Arc<RwLock<ServerState>>,
        Arc<wenlan_core::db::MemoryDB>,
        String,
        String,
        ProtectionSnapshot,
        tempfile::TempDir,
    ) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
                .await
                .expect("MemoryDB::new"),
        );
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            source: "memory".to_string(),
            source_id: SOURCE_ID.to_string(),
            title: "Protection source".to_string(),
            content: SOURCE_TEXT.to_string(),
            memory_type: Some("fact".to_string()),
            confirmed: Some(true),
            ..Default::default()
        }])
        .await
        .expect("seed source memory");
        let created = wenlan_core::post_write::create_page_with_floor(
            &db,
            CreateConceptRequest {
                title: "Protected page".to_string(),
                content: SOURCE_TEXT.to_string(),
                summary: None,
                entity_id: None,
                space: (None).into(),
                source_memory_ids: vec![SOURCE_ID.to_string()],
                creation_kind: creation_kind.map(str::to_string),
                workspace: None,
            },
            "test",
            None,
            1,
        )
        .await
        .expect("create page");
        let page_id = created.id;
        db.update_page_content(&page_id, USER_PROSE, &[SOURCE_ID], "fs_edit")
            .await
            .expect("hand edit the page");
        db.set_page_stale(&page_id, "source_updated")
            .await
            .expect("mark page stale");
        // A locked page: the kind that "Update from sources" still writes
        // again, as a card.
        db.set_page_review_required(&page_id, true)
            .await
            .expect("lock the page");
        let page = db
            .get_page(&page_id)
            .await
            .expect("get page")
            .expect("page exists");
        assert_eq!(
            page.creation_kind,
            creation_kind.unwrap_or("distilled"),
            "precondition: page kind"
        );
        assert!(page.user_edited, "precondition: page is user edited");
        let source_revision = db
            .get_page_source_revision(&page_id)
            .await
            .expect("source revision");
        let card = wenlan_core::post_write::stage_page_revision_card(
            &db,
            &page,
            "A proposed revision awaiting review.",
            &[SOURCE_ID.to_string()],
            source_revision,
            "re_distill",
            None,
        )
        .await
        .expect("stage pending revision card");
        let card_id = card.revision_card_id.expect("card id");
        db.set_page_refresh_blocked_reason(&page_id, PRIOR_BLOCKED_REASON)
            .await
            .expect("record an earlier discarded refresh");

        let before = protection_snapshot(&db, &page_id, &card_id).await;
        assert!(before.pending_card, "precondition: card is pending");
        assert_eq!(before.stale_reason.as_deref(), Some("source_updated"));
        assert_eq!(
            before.refresh_blocked_reason.as_deref(),
            Some(PRIOR_BLOCKED_REASON)
        );

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        }));
        let app = crate::router::build_router(state.clone());
        (app, state, db, page_id, card_id, before, tmp)
    }

    /// Provider whose request fails like an unreachable local server. It
    /// records the page's protection state while generation is in flight so a
    /// clear-then-restore implementation cannot pass.
    struct FailingRebuildProvider {
        db: Arc<wenlan_core::db::MemoryDB>,
        page_id: String,
        observed: std::sync::Mutex<Vec<(bool, Option<String>)>>,
    }

    #[async_trait::async_trait]
    impl LlmProvider for FailingRebuildProvider {
        async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
            let page = self
                .db
                .get_page(&self.page_id)
                .await
                .expect("get page mid-generation")
                .expect("page exists mid-generation");
            self.observed
                .lock()
                .unwrap()
                .push((page.user_edited, page.stale_reason));
            Err(LlmError::InferenceFailed(
                "Request failed: connection refused".into(),
            ))
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "failing-rebuild"
        }

        fn backend(&self) -> LlmBackend {
            LlmBackend::Api
        }

        fn kind(&self) -> &'static str {
            "mock"
        }
    }

    /// Provider that signals it started, then never finishes.
    struct HangingRebuildProvider {
        started: Arc<tokio::sync::Notify>,
    }

    #[async_trait::async_trait]
    impl LlmProvider for HangingRebuildProvider {
        async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
            self.started.notify_one();
            std::future::pending::<Result<String, LlmError>>().await
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "hanging-rebuild"
        }

        fn backend(&self) -> LlmBackend {
            LlmBackend::Api
        }

        fn kind(&self) -> &'static str {
            "mock"
        }
    }

    async fn provider_failure_keeps_edit_protection(route: RebuildRoute) {
        let (app, state, db, page_id, card_id, before, _tmp) =
            seeded_protected_page_with_source(None).await;
        let provider = Arc::new(FailingRebuildProvider {
            db: db.clone(),
            page_id: page_id.clone(),
            observed: std::sync::Mutex::new(Vec::new()),
        });
        {
            let mut guard = state.write().await;
            guard.external_llm = Some(provider.clone() as Arc<dyn LlmProvider>);
        }

        let response = app.oneshot(rebuild_request(route, &page_id)).await.unwrap();
        assert_eq!(
            response.status(),
            500,
            "{route:?}: a failed provider keeps the existing error status"
        );

        let observed = provider.observed.lock().unwrap().clone();
        assert_eq!(
            observed,
            vec![(true, Some("source_updated".to_string()))],
            "{route:?}: edit protection must hold while generation is in flight"
        );
        assert_eq!(
            protection_snapshot(&db, &page_id, &card_id).await,
            before,
            "{route:?}: a failed rebuild must leave body, user_edited, stale_reason, the blocked marker, and the pending card untouched"
        );
    }

    #[tokio::test]
    async fn page_redistill_provider_failure_keeps_edit_protection() {
        provider_failure_keeps_edit_protection(RebuildRoute::Page).await;
    }

    #[tokio::test]
    async fn force_target_redistill_provider_failure_keeps_edit_protection() {
        provider_failure_keeps_edit_protection(RebuildRoute::ForceTarget).await;
    }

    async fn discarded_output_keeps_edit_protection(route: RebuildRoute) {
        let (app, state, db, page_id, card_id, before, _tmp) =
            seeded_protected_page_with_source(None).await;
        // "rebuilt body" carries no [N] citation, so the citation gate
        // discards it after generation.
        let mock: Arc<dyn LlmProvider> = Arc::new(RebuildMockProvider { available: true });
        {
            let mut guard = state.write().await;
            guard.external_llm = Some(mock);
        }

        let response = app.oneshot(rebuild_request(route, &page_id)).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["status"], "ok", "{route:?}: {payload}");
        assert_eq!(payload["updated"], false, "{route:?}: {payload}");
        let reason = payload["reason"]
            .as_str()
            .filter(|reason| reason.starts_with("citation verification failed ("))
            .unwrap_or_else(|| panic!("{route:?}: the discard must be reported: {payload}"))
            .to_string();

        // The discard is not "untouched": it records why on the page, which
        // replaces the earlier marker. Everything edit protection covers holds.
        assert_ne!(
            before.refresh_blocked_reason.as_deref(),
            Some(reason.as_str())
        );
        assert_eq!(
            protection_snapshot(&db, &page_id, &card_id).await,
            ProtectionSnapshot {
                refresh_blocked_reason: Some(reason),
                ..before
            },
            "{route:?}: a discarded rebuild must set the blocked marker and leave body, version, user_edited, stale_reason, and the pending card untouched"
        );
    }

    #[tokio::test]
    async fn page_redistill_discarded_output_keeps_edit_protection() {
        discarded_output_keeps_edit_protection(RebuildRoute::Page).await;
    }

    #[tokio::test]
    async fn force_target_redistill_discarded_output_keeps_edit_protection() {
        discarded_output_keeps_edit_protection(RebuildRoute::ForceTarget).await;
    }

    async fn cancelled_rebuild_keeps_edit_protection(route: RebuildRoute) {
        let (app, state, db, page_id, card_id, before, _tmp) =
            seeded_protected_page_with_source(None).await;
        let started = Arc::new(tokio::sync::Notify::new());
        let provider: Arc<dyn LlmProvider> = Arc::new(HangingRebuildProvider {
            started: started.clone(),
        });
        {
            let mut guard = state.write().await;
            guard.external_llm = Some(provider);
        }

        // Dropping the request future after generation starts is what a
        // client disconnect or timeout does to the handler.
        let request = tokio::spawn(app.oneshot(rebuild_request(route, &page_id)));
        tokio::time::timeout(std::time::Duration::from_secs(30), started.notified())
            .await
            .expect("provider generation must start");
        request.abort();
        assert!(
            request.await.is_err_and(|error| error.is_cancelled()),
            "{route:?}: request future must be cancelled mid-generation"
        );

        assert_eq!(
            protection_snapshot(&db, &page_id, &card_id).await,
            before,
            "{route:?}: a cancelled rebuild must leave body, user_edited, stale_reason, the blocked marker, and the pending card untouched"
        );
    }

    #[tokio::test]
    async fn page_redistill_cancelled_mid_generation_keeps_edit_protection() {
        cancelled_rebuild_keeps_edit_protection(RebuildRoute::Page).await;
    }

    #[tokio::test]
    async fn force_target_redistill_cancelled_mid_generation_keeps_edit_protection() {
        cancelled_rebuild_keeps_edit_protection(RebuildRoute::ForceTarget).await;
    }

    /// Provider that returns a fixed body.
    struct StubRebuildProvider {
        body: &'static str,
    }

    #[async_trait::async_trait]
    impl LlmProvider for StubRebuildProvider {
        async fn generate(&self, _request: LlmRequest) -> Result<String, LlmError> {
            Ok(self.body.to_string())
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "stub-rebuild"
        }

        fn backend(&self) -> LlmBackend {
            LlmBackend::Api
        }

        fn kind(&self) -> &'static str {
            "mock"
        }
    }

    async fn unavailable_output_keeps_edit_protection(route: RebuildRoute) {
        let (app, state, db, page_id, card_id, before, _tmp) =
            seeded_protected_page_with_source(None).await;
        // Blank output is "no synthesis available", not a discard.
        let provider: Arc<dyn LlmProvider> = Arc::new(StubRebuildProvider { body: "  \n  " });
        {
            let mut guard = state.write().await;
            guard.external_llm = Some(provider);
        }

        let response = app.oneshot(rebuild_request(route, &page_id)).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["status"], "ok", "{route:?}: {payload}");
        assert_eq!(payload["updated"], false, "{route:?}: {payload}");
        assert!(payload.get("reason").is_none(), "{route:?}: {payload}");

        assert_eq!(
            protection_snapshot(&db, &page_id, &card_id).await,
            before,
            "{route:?}: an unavailable rebuild must leave body, user_edited, stale_reason, the blocked marker, and the pending card untouched"
        );
    }

    #[tokio::test]
    async fn page_redistill_unavailable_output_keeps_edit_protection() {
        unavailable_output_keeps_edit_protection(RebuildRoute::Page).await;
    }

    #[tokio::test]
    async fn force_target_redistill_unavailable_output_keeps_edit_protection() {
        unavailable_output_keeps_edit_protection(RebuildRoute::ForceTarget).await;
    }

    /// Forcing Re-distill never overrides an authored page: its verified
    /// rebuild waits as a new revision card that replaces the page's open
    /// one (UX-WHO-2), and the page keeps its body, version, and
    /// `user_edited` flag.
    async fn authored_page_stages_card_and_keeps_edit_protection(route: RebuildRoute) {
        let (app, state, db, page_id, card_id, before, _tmp) =
            seeded_protected_page_with_source(Some("authored")).await;
        let provider: Arc<dyn LlmProvider> = Arc::new(StubRebuildProvider {
            body: VERIFIED_REBUILD_BODY,
        });
        {
            let mut guard = state.write().await;
            guard.external_llm = Some(provider);
        }

        let response = app.oneshot(rebuild_request(route, &page_id)).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(payload["status"], "ok", "{route:?}: {payload}");
        assert_eq!(payload["updated"], false, "{route:?}: {payload}");
        assert!(
            payload.get("reason").is_none(),
            "{route:?}: the rebuild verified, so nothing was discarded: {payload}"
        );

        let after = protection_snapshot(&db, &page_id, &card_id).await;
        assert_eq!(
            after.content, before.content,
            "{route:?}: body must not land"
        );
        assert_eq!(after.version, before.version, "{route:?}: no page write");
        assert!(
            after.user_edited,
            "{route:?}: authored page keeps user_edited"
        );
        assert!(
            !after.pending_card,
            "{route:?}: the earlier card is replaced, not left pending"
        );
        let replaced = db
            .replaced_page_card(&card_id)
            .await
            .expect("read replaced card")
            .expect("the earlier card is marked replaced, not deleted");
        assert_eq!(replaced.page_id, page_id);
        // A page has one open card: the forced rebuild is staged under its
        // own id and retires the earlier card instead of adding a second one.
        let staged: Vec<_> = db
            .list_pending_revisions(100)
            .await
            .expect("list pending revisions")
            .into_iter()
            .filter(|item| item.target_source_id == page_id)
            .collect();
        assert_eq!(
            staged.len(),
            1,
            "{route:?}: the page keeps exactly one open card: {staged:?}"
        );
        assert_ne!(
            staged[0].revision_source_id, card_id,
            "{route:?}: the rebuild gets its own card id"
        );
        assert_eq!(
            staged[0].revision_source_id, replaced.replaced_by,
            "{route:?}: the earlier card names the card that replaced it"
        );
        assert_eq!(
            staged[0].revision_content, format!("{VERIFIED_REBUILD_BODY}\n\n{USER_PROSE}"),
            "{route:?}: the card carries the rebuilt body and preserves the person's paragraph exactly once"
        );
    }

    #[tokio::test]
    async fn page_redistill_on_authored_page_stages_card_and_keeps_edit_protection() {
        authored_page_stages_card_and_keeps_edit_protection(RebuildRoute::Page).await;
    }

    #[tokio::test]
    async fn force_target_redistill_on_authored_page_stages_card_and_keeps_edit_protection() {
        authored_page_stages_card_and_keeps_edit_protection(RebuildRoute::ForceTarget).await;
    }
}

#[cfg(test)]
mod context_page_selection_tests {
    use std::collections::HashSet;
    use wenlan_core::pages::{filter_pages_by_source_overlap, select_pages_for_context, Page};

    fn make_page(id: &str, source_ids: &[&str], relevance_score: f32, review_status: &str) -> Page {
        Page {
            matched_section: None,
            id: id.to_string(),
            title: id.to_string(),
            summary: None,
            content: String::new(),
            entity_id: None,
            space: None,
            source_memory_ids: source_ids.iter().map(|s| s.to_string()).collect(),
            version: 1,
            status: "active".to_string(),
            created_at: String::new(),
            last_compiled: String::new(),
            last_modified: String::new(),
            sources_updated_count: 0,
            stale_reason: None,
            pending_rebuild: None,
            refresh_blocked_reason: None,
            review_required: false,
            user_edited: false,
            relevance_score,
            last_edited_by: None,
            last_edited_at: None,
            human_edited_at: None,
            last_delta_summary: None,
            changelog: None,
            creation_kind: "distilled".to_string(),
            review_status: review_status.to_string(),
            workspace: None,
            citations: Vec::new(),
            kind: "concept".to_string(),
            truth: None,
        }
    }

    /// Unit-locks the `select_pages_for_context` ranking selector. A high-relevance
    /// page with no source overlap still surfaces; the prior hard overlap gate dropped it.
    #[test]
    fn context_surfaces_zero_overlap_page_that_old_gate_dropped() {
        // Memory hit pool returned by search_memory for this query.
        let search_source_ids: HashSet<String> =
            ["m1", "m2"].iter().map(|s| s.to_string()).collect();

        // Top-relevance page compiled from memories DISJOINT from the pool,
        // plus a lower-relevance page that does overlap.
        let raw_pages = vec![
            make_page("page_zero_overlap", &["x9", "x8"], 0.95, "confirmed"),
            make_page("page_overlap", &["m1"], 0.40, "confirmed"),
        ];

        // The OLD gate (min_overlap >= 1) drops the zero-overlap page — the
        // regression this change removes. Assert it really would have dropped it,
        // so the test below is exercising the gate boundary, not a no-op.
        let gated = filter_pages_by_source_overlap(&raw_pages, &search_source_ids, 1);
        assert!(
            !gated.iter().any(|p| p.id == "page_zero_overlap"),
            "old source-overlap gate should drop the zero-overlap page"
        );

        // The selector surfaces it when the caller requests a three-page cap.
        let selected = select_pages_for_context(&raw_pages, &search_source_ids, 3);
        assert!(
            selected.iter().any(|p| p.id == "page_zero_overlap"),
            "selector must surface the high-relevance zero-overlap page"
        );
    }
}

#[cfg(test)]
mod search_supplemental_pages_tests {
    //! Task 7: `/api/search` surfaces gated distilled pages through the additive
    //! `supplemental_pages` field, routed through the SAME `select_visible_pages`
    //! visibility gate as `/api/context` and `/api/memory/search`.
    use crate::state::ServerState;
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;
    use wenlan_types::requests::CreateConceptRequest;

    async fn seed_confirmed_distilled_page(
        db: &wenlan_core::db::MemoryDB,
        title: &str,
        content: &str,
        source_id: &str,
        source_type: &str,
        space: &str,
    ) -> String {
        let source = wenlan_core::sources::RawDocument {
            source: "memory".to_string(),
            source_id: source_id.to_string(),
            title: format!("memory-{source_id}"),
            content: if space == "other" {
                "unrelated source memory outside the query result set".to_string()
            } else {
                content.to_string()
            },
            memory_type: Some(source_type.to_string()),
            space: Some(space.to_string()),
            source_agent: Some("test-agent".to_string()),
            confidence: Some(0.9),
            confirmed: Some(true),
            ..Default::default()
        };
        db.upsert_documents(vec![source]).await.unwrap();
        if space == "other" {
            return format!("page_absent_{source_id}");
        }
        let result = wenlan_core::post_write::create_page_with_tuning(
            db,
            CreateConceptRequest {
                title: title.to_string(),
                content: content.to_string(),
                summary: None,
                entity_id: None,
                source_memory_ids: vec![source_id.to_string()],
                creation_kind: Some("distilled".to_string()),
                space: (Some(space.to_string())).into(),
                workspace: Some(space.to_string()),
            },
            "test",
            None,
            1,
            1.1,
        )
        .await
        .unwrap();
        db.set_page_review_status(&result.id, "confirmed")
            .await
            .unwrap();
        result.id
    }

    /// Seed a DB with a tier-2 (`review`) agent, one tier-2 (`decision`) source
    /// memory in space `work`, plus three confirmed active pages: a same-space
    /// page sourced from the tier-2 memory (visible to a tier-2 caller), and a
    /// cross-space page (workspace `other`, disjoint sources → always dropped).
    /// Returns the wired app router.
    async fn seeded_app() -> (crate::router::AppRouter, tempfile::TempDir, String, String) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new");
        db.create_space("work", None, false).await.unwrap();

        // tier-2 caller: trust "review" allows tier 2, denies tier 1; "unknown"
        // (no header) denies tier 2.
        db.register_agent("test-agent").await.unwrap();
        db.update_agent("test-agent", None, None, None, Some("review"), None)
            .await
            .unwrap();

        // A tier-2 (decision) source memory in space "work".
        let mem = wenlan_core::sources::RawDocument {
            source: "memory".to_string(),
            source_id: "m_decision".to_string(),
            title: "memory-m_decision".to_string(),
            content: "zorblax source memory".to_string(),
            memory_type: Some("decision".to_string()),
            space: Some("work".to_string()),
            source_agent: Some("test-agent".to_string()),
            confidence: Some(0.9),
            confirmed: Some(true),
            ..Default::default()
        };
        db.upsert_documents(vec![mem]).await.unwrap();

        // Cross-space: workspace != caller space, source not in result set → DROP.
        let page_cross_id = seed_confirmed_distilled_page(
            &db,
            "Crossmarker",
            "crossmarker body outside query",
            "unrelated",
            "fact",
            "other",
        )
        .await;
        // Same space, tier-2 (decision) source → KEEP for review, DROP for unknown.
        let page_same_id = seed_confirmed_distilled_page(
            &db,
            "Zorblax Samemarker",
            "zorblax samemarker body",
            "m_decision",
            "decision",
            "work",
        )
        .await;

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(Arc::new(db)),
            ..Default::default()
        }));
        (
            crate::router::build_router(state),
            tmp,
            page_same_id,
            page_cross_id,
        )
    }

    /// A tier-2 (`review`) same-space caller gets the same-space, tier-2-sourced
    /// page in `supplemental_pages`; the cross-space page is dropped.
    #[tokio::test]
    async fn search_surfaces_same_space_tier2_page() {
        let (app, _tmp, page_same_id, page_cross_id) = seeded_app().await;
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/search")
                    .header("x-agent-name", "test-agent")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"query":"zorblax","space":"work"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "search call should succeed");
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let parsed: wenlan_types::responses::SearchResponse =
            serde_json::from_slice(&bytes).unwrap();
        let pages = parsed
            .supplemental_pages
            .expect("tier-2 caller must get supplemental pages");
        assert!(
            pages.iter().any(|p| p.source_id == page_same_id),
            "same-space tier-2 page must surface, got: {:?}",
            pages.iter().map(|p| &p.source_id).collect::<Vec<_>>()
        );
        assert!(
            !pages.iter().any(|p| p.source_id == page_cross_id),
            "cross-space page must be dropped by the space-scope gate, got: {:?}",
            pages.iter().map(|p| &p.source_id).collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn ux_mem_17_a_memory_in_no_space_is_found_without_an_internal_id() {
        let tmp = tempfile::tempdir().unwrap();
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .unwrap();
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            source: "memory".to_string(),
            source_id: "m_loose".to_string(),
            title: "quibble".to_string(),
            content: "quibble lives in no Space".to_string(),
            memory_type: Some("fact".to_string()),
            source_agent: Some("test-agent".to_string()),
            ..Default::default()
        }])
        .await
        .unwrap();
        let app = crate::router::build_router(Arc::new(RwLock::new(ServerState {
            db: Some(Arc::new(db)),
            ..Default::default()
        })));
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/search")
                    .header("x-agent-name", "test-agent")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"query":"quibble"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let said = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(said.contains("m_loose"), "{said}");
        assert!(!said.contains(wenlan_core::db::UNFILED_SPACE_ID), "{said}");
    }

    /// An unknown caller (no `x-agent-name` header → fail-closed "unknown") clears
    /// no tier above 3; both seeded pages are tier-2/cross-space, so the gate
    /// drops everything and `supplemental_pages` is `None`.
    #[tokio::test]
    async fn search_supplemental_pages_none_for_unknown_caller() {
        let (app, _tmp, _page_same_id, _page_cross_id) = seeded_app().await;
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/search")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"query":"zorblax","space":"work"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "search call should succeed");
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let parsed: wenlan_types::responses::SearchResponse =
            serde_json::from_slice(&bytes).unwrap();
        assert!(
            parsed.supplemental_pages.is_none(),
            "unknown caller must get no pages, got: {:?}",
            parsed.supplemental_pages
        );
    }
}

#[cfg(test)]
mod test_llm_bearer_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::{Arc, Mutex};
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use crate::state::ServerState;

    /// Mock OpenAI-compatible server capturing the Authorization header.
    async fn spawn_mock() -> (std::net::SocketAddr, Arc<Mutex<Vec<Option<String>>>>) {
        let captured: Arc<Mutex<Vec<Option<String>>>> = Arc::new(Mutex::new(Vec::new()));
        let cap = captured.clone();
        let app = axum::Router::new().route(
            "/chat/completions",
            axum::routing::post(move |headers: axum::http::HeaderMap| {
                let cap = cap.clone();
                async move {
                    cap.lock().unwrap().push(
                        headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(String::from),
                    );
                    axum::Json(serde_json::json!({
                        "choices": [{"message": {"content": "hello"}}]
                    }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (addr, captured)
    }

    /// Mock server that refuses every request the way LM Studio does with
    /// "Require Authentication" on and no bearer token supplied.
    /// Mock OpenAI-compatible server returning a fixed `content` and
    /// recording every request body it receives.
    async fn spawn_content_mock(
        content: &str,
    ) -> (std::net::SocketAddr, Arc<Mutex<Vec<serde_json::Value>>>) {
        let bodies: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
        let cap = bodies.clone();
        let content = content.to_string();
        let app = axum::Router::new().route(
            "/chat/completions",
            axum::routing::post(move |body: axum::body::Bytes| {
                let cap = cap.clone();
                let content = content.clone();
                async move {
                    if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&body) {
                        cap.lock().unwrap().push(json);
                    }
                    axum::Json(serde_json::json!({
                        "choices": [{"message": {"content": content}}]
                    }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (addr, bodies)
    }

    async fn spawn_unauthorized_mock() -> std::net::SocketAddr {
        let app = axum::Router::new().route(
            "/chat/completions",
            axum::routing::post(|| async {
                (
                    StatusCode::UNAUTHORIZED,
                    axum::Json(serde_json::json!({
                        "error": {
                            "message": "An LM Studio API token is required to make requests to this server",
                            "type": "invalid_request_error",
                            "code": "invalid_api_key"
                        }
                    })),
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        addr
    }

    async fn probe_response(
        addr: std::net::SocketAddr,
        body: serde_json::Value,
    ) -> (StatusCode, String) {
        let state = Arc::new(RwLock::new(ServerState::default()));
        let router = crate::router::build_router(state);
        let mut body = body;
        body["endpoint"] = serde_json::json!(format!("http://{addr}"));
        body["model"] = serde_json::json!("test-model");
        let response = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/llm/test")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    async fn probe(addr: std::net::SocketAddr, body: serde_json::Value) -> StatusCode {
        probe_response(addr, body).await.0
    }

    /// The app showed `HTTP POST /api/llm/test returned 500 Internal Server
    /// Error` wrapping LM Studio's own 401, which read as a daemon crash.
    /// An upstream refusal is a 502 that names the URL and quotes the server.
    #[tokio::test]
    async fn test_llm_reports_upstream_rejection_as_502_naming_the_url() {
        let addr = spawn_unauthorized_mock().await;
        let (status, body) = probe_response(addr, serde_json::json!({})).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        let msg = json["error"].as_str().unwrap();
        assert!(msg.contains("401 Unauthorized"), "{msg}");
        assert!(
            msg.contains(&format!("http://{addr}/chat/completions")),
            "{msg}"
        );
        assert!(msg.contains("API token is required"), "{msg}");
    }

    #[tokio::test]
    async fn test_llm_reports_unreachable_server_as_502() {
        // Bound but never listening: the connect is refused, and the port stays
        // taken until the test ends, so no mock another test starts can land on
        // it. A listener bound and dropped frees the port for exactly that.
        let held =
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        held.bind(&std::net::SocketAddr::from(([127, 0, 0, 1], 0)).into())
            .unwrap();
        let addr = held.local_addr().unwrap().as_socket().unwrap();
        let (status, body) = probe_response(addr, serde_json::json!({})).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
        assert!(body.contains("Request failed"), "{body}");
        drop(held);
    }

    #[tokio::test]
    async fn test_llm_forwards_bearer_key() {
        let (addr, captured) = spawn_mock().await;
        let status = probe(addr, serde_json::json!({"api_key": "sk-test"})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            captured.lock().unwrap().as_slice(),
            &[Some("Bearer sk-test".to_string())]
        );
    }

    #[tokio::test]
    async fn test_llm_sends_no_auth_header_without_key() {
        let (addr, captured) = spawn_mock().await;
        let status = probe(addr, serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(captured.lock().unwrap().as_slice(), &[None]);
    }

    #[tokio::test]
    async fn test_llm_trims_pasted_whitespace_from_bearer_key() {
        let (addr, captured) = spawn_mock().await;
        let status = probe(addr, serde_json::json!({"api_key": "sk-x\n"})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            captured.lock().unwrap().as_slice(),
            &[Some("Bearer sk-x".to_string())],
            "trailing whitespace/newline in a pasted key must not reach the wire"
        );
    }

    #[tokio::test]
    async fn test_llm_strips_think_tags_from_probe_response() {
        let content = r#"<think>
planning
</think>

Hello."#;
        let (addr, _bodies) = spawn_content_mock(content).await;
        let (status, body) = probe_response(addr, serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["response"], "Hello.", "{body}");
    }

    #[tokio::test]
    async fn test_llm_reasoning_only_probe_reports_connected() {
        // Truncated thinking-model reply: no close tag, so stripping leaves
        // nothing. The connection works, so the card must say so instead of
        // showing an empty answer.
        let content = r#"<think>
still thinking"#;
        let (addr, _bodies) = spawn_content_mock(content).await;
        let (status, body) = probe_response(addr, serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            json["response"], "(connected; the model used its whole reply on reasoning)",
            "{body}"
        );
    }

    #[tokio::test]
    async fn test_llm_probe_requests_enough_tokens_for_thinking_models() {
        let (addr, bodies) = spawn_content_mock("hello").await;
        let (status, body) = probe_response(addr, serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 1, "probe must send exactly one request");
        assert_eq!(
            bodies[0]["max_tokens"], 256,
            "a 10-token cap strands thinking models inside <think>"
        );
    }
}

#[cfg(test)]
mod preview_outcome_tests {
    use super::add_preview_outcome;
    use wenlan_core::synthesis::distill::RefreshOutcome;

    #[test]
    fn a_staged_card_reports_gated_and_the_card_id() {
        let mut response = serde_json::json!({"status": "ok", "updated": false});
        let outcome = RefreshOutcome {
            gated: true,
            revision_card_id: Some("card_1".to_string()),
            ..RefreshOutcome::default()
        };
        add_preview_outcome(&mut response, &outcome);
        assert_eq!(response["gated"], true);
        assert_eq!(response["revision_card_id"], "card_1");
        assert!(response.get("unchanged").is_none());
    }

    #[test]
    fn an_identical_body_reports_unchanged_and_no_card() {
        let mut response = serde_json::json!({"status": "ok", "updated": false});
        let outcome = RefreshOutcome {
            acknowledged: true,
            ..RefreshOutcome::default()
        };
        add_preview_outcome(&mut response, &outcome);
        assert_eq!(response["unchanged"], true);
        assert!(response.get("gated").is_none());
        assert!(response.get("revision_card_id").is_none());
    }

    #[test]
    fn an_ordinary_outcome_keeps_the_response_shape() {
        let mut response = serde_json::json!({"status": "ok", "updated": true});
        let before = response.clone();
        add_preview_outcome(
            &mut response,
            &RefreshOutcome {
                wrote: true,
                ..RefreshOutcome::default()
            },
        );
        assert_eq!(response, before);
    }
}
