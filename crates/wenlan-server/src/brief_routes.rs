// SPDX-License-Identifier: Apache-2.0

use crate::route_registry::{get, post, TrackedRouter};
use crate::{
    brief_files::project_brief_receipt, error::ServerError, space_header::SpaceHeader,
    state::SharedState, telemetry::TelemetryEvent,
};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue},
    response::{IntoResponse, Json, Response},
};
use std::{future::Future, sync::Arc};
use wenlan_core::{
    db::{BriefUpdateOutcome, MemoryDB},
    read_scope::ReadScope,
};
use wenlan_types::{
    BriefHistoryResponse, BriefReadRequest, BriefReadResponse, BriefReadState, BriefRelatedContext,
    BriefUpdateRequest, BriefVersionResponse, SearchResult,
};

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route(
            "/api/brief",
            crate::route_registry::member_post(handle_read_brief).patch(handle_update_brief),
        )
        .route("/api/brief/history", get(handle_brief_history))
        .route("/api/brief/plain", get(handle_brief_plain))
        .route("/api/brief/history/{version}", get(handle_brief_version))
        .route("/api/handoff", post(handle_handoff))
}

const HISTORY_DEFAULT_LIMIT: usize = 20;
const HISTORY_MAX_LIMIT: usize = 200;
pub(crate) const OPERATION_OUTCOME_HEADER: &str = "x-wenlan-operation-outcome";

#[derive(Debug, serde::Deserialize)]
pub struct BriefHistoryQuery {
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

const RELATED_CONTEXT_LIMIT: usize = 20;

async fn resolve_space(
    db: &MemoryDB,
    explicit: Option<&str>,
    header: Option<&str>,
) -> Result<Option<String>, ServerError> {
    let selected = explicit
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| header.map(str::trim).filter(|value| !value.is_empty()));

    if let Some(name) = selected {
        return db
            .brief_space_name(name)
            .await?
            .map(Some)
            .ok_or_else(|| ServerError::ValidationError(format!("unknown Space: {name}")));
    }

    Ok(db.get_default_space().await?.map(|space| space.name))
}

async fn related_context_if_requested<F, Fut>(
    topic: Option<&str>,
    load: F,
) -> Result<Option<BriefRelatedContext>, ServerError>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<Vec<SearchResult>, ServerError>>,
{
    let Some(query) = topic
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let results = load(query.clone()).await?;
    Ok(Some(BriefRelatedContext {
        query,
        results,
        words_only: false,
    }))
}

/// POST /api/brief — read the complete Space Brief, optionally composed with
/// separately-labelled recall results for the same Space.
///
/// Page-bearing through `related_context`: `search_memory` merges the page
/// channel inline, so a page's prose can arrive as a `SearchResult` with
/// `source == "page"` and `source_id` the page id (`search_result_from_page`,
/// db.rs). The channel is default-OFF behind `WENLAN_ENABLE_PAGE_CHANNEL`, but
/// an exposure contract that only holds while a flag is off is not a contract,
/// so the gate is unconditional. `/api/context` reaches its pages through this
/// same handler, which is why the view is a parameter rather than an extractor
/// read here.
pub async fn handle_read_brief(
    State(state): State<SharedState>,
    headers: HeaderMap,
    SpaceHeader(header_space): SpaceHeader,
    view: crate::truth_guard::TruthView,
    Json(request): Json<BriefReadRequest>,
) -> Result<
    crate::member_view::PageResponse<BriefReadResponse, crate::member_view::MemberBrief>,
    ServerError,
> {
    use crate::member_view::{MemberBrief, MemberBriefContext, PageResponse};
    // A topic turns the Brief read into one authoritative related-context
    // search. The legacy `/api/context` adapter delegates here, so recording
    // at this shared boundary covers both APIs exactly once.
    let has_topic = request
        .topic
        .as_deref()
        .map(str::trim)
        .is_some_and(|topic| !topic.is_empty());
    let telemetry = { state.read().await.telemetry.clone() };
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    if !crate::team_actor::can_read_private_memories(&headers) {
        // The host's handoff and backlog live in its local Brief. Only the
        // optional topic search has a published page source for members.
        let pinned = crate::team_actor::required_space(header_space.as_deref())?;
        let space = resolve_space(&db, Some(pinned), Some(pinned)).await?;
        let related_context = match space.as_ref() {
            Some(space) => {
                let scope = ReadScope::Space(space.clone());
                related_context_if_requested(request.topic.as_deref(), |query| async move {
                    crate::page_routes::search_hosted_page_hits(
                        &db,
                        &query,
                        RELATED_CONTEXT_LIMIT,
                        &scope,
                        &view.grant,
                    )
                    .await
                })
                .await?
                .map(|context| MemberBriefContext {
                    query: context.query,
                    results: context
                        .results
                        .into_iter()
                        .map(wenlan_types::member_view::MemberSearchHit::from_page_hit)
                        .collect(),
                })
            }
            None => None,
        };
        return Ok(PageResponse::Member(MemberBrief {
            state: if space.is_some() {
                BriefReadState::BriefNotCreated
            } else {
                BriefReadState::SpaceNotResolved
            },
            space,
            related_context,
        }));
    }
    // It counts the whole library, so a caller limited to one Space gets none.
    let getting_started = if header_space.is_some() {
        None
    } else {
        wenlan_core::steep_new::getting_started(&db, &view.grant)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!("[brief] getting started: {error}");
                None
            })
    };
    let selected = request.space.as_deref();
    let Some(space) = resolve_space(&db, selected, header_space.as_deref()).await? else {
        return Ok(PageResponse::Local(BriefReadResponse {
            state: BriefReadState::SpaceNotResolved,
            space: None,
            brief: None,
            related_context: None,
            code_basis_pending: None,
            code_basis_pending_explained: false,
            getting_started,
        }));
    };
    let Some(mut brief) = db.get_brief_by_space_name(&space).await? else {
        let (code_basis_pending, code_basis_pending_explained) =
            code_basis_pending_for(&db, &space, &view.grant).await;
        return Ok(PageResponse::Local(BriefReadResponse {
            state: BriefReadState::BriefNotCreated,
            space: Some(space),
            brief: None,
            related_context: None,
            code_basis_pending,
            code_basis_pending_explained,
            getting_started,
        }));
    };

    let requested_item = request
        .item
        .as_deref()
        .map(str::trim)
        .filter(|item| !item.is_empty());
    for item in brief.active.iter_mut().chain(brief.backlog.iter_mut()) {
        if requested_item != Some(item.id.as_str()) {
            item.details = None;
        }
    }

    let legacy_context_limit = request
        .legacy_context_limit
        .unwrap_or(RELATED_CONTEXT_LIMIT);
    let words_only = !db.embedder_ready();
    let recall_db = Arc::clone(&db);
    let recall_grant = view.grant.clone();
    let recall_space = space.clone();
    let related_context = related_context_if_requested(request.topic.as_deref(), move |query| {
        let scope = ReadScope::Space(recall_space);
        async move {
            let results = recall_db
                .search_memory(
                    &query,
                    legacy_context_limit,
                    None,
                    &scope,
                    None,
                    None,
                    None,
                    None,
                )
                .await
                .map_err(|error| ServerError::SearchFailed(error.to_string()))?;
            let mut results = crate::memory_routes::current_only(results);
            recall_db
                .mark_open_questions(&mut results)
                .await
                .map_err(|error| ServerError::SearchFailed(error.to_string()))?;
            // Only the page-channel rows are page-bearing. Handing the whole
            // batch to the adapter would key memory rows by a memory id, which
            // no page grant covers, and drop legitimate results.
            let page_ids: Vec<String> = results
                .iter()
                .filter(|row| row.source == "page")
                .map(|row| row.source_id.clone())
                .collect();
            if page_ids.is_empty() {
                return Ok(results);
            }
            let visible: std::collections::HashSet<String> =
                wenlan_core::truth_adapter::filter_page_refs(
                    &recall_db,
                    &recall_grant,
                    page_ids,
                    |id| id.as_str(),
                )
                .await
                .map_err(|error| ServerError::SearchFailed(error.to_string()))?
                .into_iter()
                .collect();
            // Retain rather than partition-and-append: `search_memory` has
            // already merged the page rows into RRF order, and a surviving page
            // belongs where that merge put it.
            results.retain(|row| row.source != "page" || visible.contains(&row.source_id));
            wenlan_core::sentences::mark_hits_waiting(&recall_db, &mut results).await;
            Ok(results)
        }
    })
    .await;
    let related_context = match related_context {
        Ok(mut related_context) => {
            if let Some(related) = related_context.as_mut() {
                related.words_only = words_only;
            }
            if has_topic {
                telemetry.record(
                    if related_context
                        .as_ref()
                        .is_some_and(|related| !related.results.is_empty())
                    {
                        TelemetryEvent::SearchNonempty
                    } else {
                        TelemetryEvent::SearchEmpty
                    },
                );
            }
            related_context
        }
        Err(error) => {
            if has_topic {
                telemetry.record(TelemetryEvent::SearchError);
            }
            return Err(error);
        }
    };

    let (code_basis_pending, code_basis_pending_explained) =
        code_basis_pending_for(&db, &space, &view.grant).await;

    // A Brief that was actually read is listed on the session card when the
    // caller names its session. This is bookkeeping beside the read: it never
    // creates or changes a Brief or a Space, and nothing is recorded for the
    // unresolved and not-created answers above.
    crate::session_routes::note_session_read(
        db.clone(),
        &headers,
        wenlan_types::SessionReadKind::Brief,
        &space,
        wenlan_core::db::sessions::session_read_space_of(Some(&space)).into(),
    );

    if let Some(related) = &related_context {
        let ids = related
            .results
            .iter()
            .filter(|r| r.source == "memory")
            .map(|r| r.source_id.clone())
            .collect::<Vec<_>>();
        crate::memory_routes::record_served_points(&db, &headers, None, &ids).await;
    }

    Ok(PageResponse::Local(BriefReadResponse {
        state: BriefReadState::Ready,
        space: Some(space),
        brief: Some(brief),
        related_context,
        code_basis_pending,
        code_basis_pending_explained,
        getting_started,
    }))
}

/// Notes that rely on lines of code are checked against the files as they read
/// now (no model, one read per file; nothing at all for a Space without code
/// bases), and the notes whose code changed are counted. This holds whether or
/// not the Space has a Brief yet. A failed check leaves the Brief readable
/// without the count. The flag says the everyday model has already looked at
/// every one of those code bases.
async fn code_basis_pending_for(
    db: &MemoryDB,
    space: &str,
    grant: &wenlan_core::truth_contract::TruthGrant,
) -> (Option<u32>, bool) {
    if grant.is_tool() {
        let scope = ReadScope::Space(space.to_owned());
        let Ok(Some(entries)) =
            wenlan_core::code_basis::recheck_code_basis_for_reader(db, &scope, grant).await
        else {
            return (None, false);
        };
        let explained = !entries.is_empty()
            && entries
                .iter()
                .flat_map(|entry| &entry.pending)
                .all(|row| row.ai_verdict.is_some());
        return (Some(entries.len() as u32), explained);
    }
    let count = match wenlan_core::code_basis::brief_code_basis_pending(db, space).await {
        Ok(count) => count,
        Err(error) => {
            tracing::warn!("[brief] code basis check failed for Space {space}: {error}");
            None
        }
    };
    if count.is_none_or(|count| count == 0) {
        return (count, false);
    }
    let explained = db
        .space_code_basis_all_explained(space)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(
                "[brief] code basis explanation check failed for Space {space}: {error}"
            );
            false
        });
    (count, explained)
}

/// PATCH /api/brief — apply item-level handoff deltas, then best-effort
/// project the committed Brief as a human-readable Markdown receipt.
pub async fn handle_update_brief(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<BriefUpdateRequest>,
) -> Result<Response, ServerError> {
    let (db, status_root, projection_lock) = {
        let state = state.read().await;
        (
            state.db.clone().ok_or(ServerError::DbNotInitialized)?,
            state.brief_status_root.clone(),
            Arc::clone(&state.brief_projection_lock),
        )
    };
    let session = crate::session_routes::extract_session_ref(&headers);
    let outcome = db
        .apply_brief_update_in_session_outcome(&request, session.as_ref())
        .await?;
    let mut receipt = match outcome {
        BriefUpdateOutcome::Applied(receipt) => receipt,
        BriefUpdateOutcome::Duplicate(receipt) => {
            let mut response = Json(receipt).into_response();
            response.headers_mut().insert(
                OPERATION_OUTCOME_HEADER,
                HeaderValue::from_static("duplicate"),
            );
            return Ok(response);
        }
    };
    let _projection_guard = projection_lock.lock().await;

    match (
        status_root,
        db.get_brief_by_space_name(&receipt.space).await?,
    ) {
        (Some(root), Some(brief)) => {
            match project_brief_receipt(&root, &brief, chrono::Utc::now().timestamp()) {
                Ok(path) => receipt.projection_path = Some(path.display().to_string()),
                Err(error) => receipt
                    .warnings
                    .push(format!("Brief receipt projection failed: {error}")),
            }
        }
        (None, _) => receipt
            .warnings
            .push("Brief receipt projection is not configured".to_string()),
        (Some(_), None) => receipt.warnings.push(
            "Brief receipt projection skipped because the committed Brief was not found".into(),
        ),
    }

    Ok(Json(receipt).into_response())
}

/// POST /api/handoff — the canonical Brief write verb. `PATCH /api/brief`
/// remains a compatibility route and calls the same implementation.
pub async fn handle_handoff(
    state: State<SharedState>,
    headers: HeaderMap,
    request: Json<wenlan_types::HandoffRequest>,
) -> Result<Response, ServerError> {
    handle_update_brief(state, headers, request).await
}

/// GET /api/brief/history — successful Brief updates for the resolved Space,
/// newest first. Brief text only; no page prose is returned.
pub async fn handle_brief_history(
    State(state): State<SharedState>,
    SpaceHeader(header_space): SpaceHeader,
    Query(query): Query<BriefHistoryQuery>,
) -> Result<Json<BriefHistoryResponse>, ServerError> {
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let Some(space) = resolve_space(&db, query.space.as_deref(), header_space.as_deref()).await?
    else {
        return Ok(Json(BriefHistoryResponse {
            space: None,
            entries: Vec::new(),
        }));
    };
    let limit = query
        .limit
        .unwrap_or(HISTORY_DEFAULT_LIMIT)
        .clamp(1, HISTORY_MAX_LIMIT);
    let entries = db.list_brief_history(&space, limit).await?;
    Ok(Json(BriefHistoryResponse {
        space: Some(space),
        entries,
    }))
}

/// GET /api/brief/history/{version} — the full Brief as it stood right after
/// that update. 404 when the Space has no such recorded version.
pub async fn handle_brief_version(
    State(state): State<SharedState>,
    SpaceHeader(header_space): SpaceHeader,
    Path(version): Path<i64>,
    Query(query): Query<BriefHistoryQuery>,
) -> Result<Json<BriefVersionResponse>, ServerError> {
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let space = resolve_space(&db, query.space.as_deref(), header_space.as_deref())
        .await?
        .ok_or_else(|| ServerError::NotFound("no Space resolved".into()))?;
    db.get_brief_version(&space, version)
        .await?
        .map(Json)
        .ok_or_else(|| {
            ServerError::NotFound(format!("no Brief version {version} in Space '{space}'"))
        })
}

/// The plain lines that still describe the Brief as it is now. A line is kept
/// while its item has not changed since the night wrote it (the Brief version
/// moving on for other items does not matter); an item changed or added after
/// that is left out, so the page shows the Brief's own words for it. The
/// summary is kept unless a handoff has been written since.
fn fresh_plain(
    plain: wenlan_core::brief_plain::BriefPlain,
    brief: &wenlan_types::Brief,
) -> (Option<String>, std::collections::BTreeMap<String, String>) {
    let written_at = plain.written_at;
    let lines = plain
        .lines
        .into_iter()
        .filter(|(id, _)| {
            brief
                .active
                .iter()
                .chain(brief.backlog.iter())
                .find(|item| &item.id == id)
                .is_some_and(|item| item.updated_at.max(item.added_at) <= written_at)
        })
        .collect();
    let summary_current = plain.brief_version == brief.version
        || brief.last_handoff_at.is_none_or(|at| at <= written_at);
    (plain.summary.filter(|_| summary_current), lines)
}

/// The person-facing words for active items that have no plain line.
fn fallback_lines(
    brief: &wenlan_types::Brief,
    lines: &std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    brief
        .active
        .iter()
        .filter(|item| !lines.contains_key(&item.id))
        .map(|item| {
            (
                item.id.clone(),
                wenlan_core::brief_text::plain_fallback(&item.text, 80),
            )
        })
        .filter(|(_, line)| !line.is_empty())
        .collect()
}

/// GET /api/brief/plain — the plain lines the night wrote for the resolved
/// Space's Brief (UX-SPACE-2), for the Space's page. Each line is served while
/// its item is unchanged since the night wrote it, even when the Brief's
/// version has moved on; changed or new items fall back to the Brief's words.
pub async fn handle_brief_plain(
    State(state): State<SharedState>,
    SpaceHeader(header_space): SpaceHeader,
    Query(query): Query<BriefHistoryQuery>,
) -> Result<Json<wenlan_types::BriefPlainView>, ServerError> {
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let Some(space) = resolve_space(&db, query.space.as_deref(), header_space.as_deref()).await?
    else {
        return Ok(Json(wenlan_types::BriefPlainView::default()));
    };
    let Some(record) = db.get_space(&space).await? else {
        return Ok(Json(wenlan_types::BriefPlainView::default()));
    };
    let brief = db.get_brief_by_space_name(&space).await?;
    let plain = crate::brief_plain_night::load(&db, &record.id).await;
    Ok(Json(match (plain, brief) {
        (Some(plain), Some(brief)) => {
            let brief_version = plain.brief_version;
            let (summary, lines) = fresh_plain(plain, &brief);
            // One cleaning, here: every shown line reads the same on the
            // page and in the CLI, and no one cleans it a second time.
            let summary = summary
                .map(|s| wenlan_core::brief_text::clean(&s))
                .filter(|s| !s.is_empty());
            // A line cleaned to nothing is left out, so the fallback covers it.
            let lines = lines
                .into_iter()
                .map(|(id, line)| (id, wenlan_core::brief_text::clean(&line)))
                .filter(|(_, l)| !l.is_empty())
                .collect();
            let fallback = fallback_lines(&brief, &lines);
            wenlan_types::BriefPlainView {
                space: Some(space),
                brief_version: Some(brief_version),
                summary,
                lines,
                fallback,
            }
        }
        (None, Some(brief)) => wenlan_types::BriefPlainView {
            space: Some(space),
            fallback: fallback_lines(&brief, &Default::default()),
            ..Default::default()
        },
        _ => wenlan_types::BriefPlainView {
            space: Some(space),
            ..Default::default()
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, added_at: i64, updated_at: i64) -> wenlan_types::BriefItem {
        wenlan_types::BriefItem {
            id: id.into(),
            text: "raw".into(),
            details: None,
            state: wenlan_types::BriefItemState::Active,
            added_at,
            updated_at,
            gate: None,
            version: 1,
            confirmed: true,
            filled_by_wenlan: false,
        }
    }

    #[test]
    fn plain_lines_survive_a_version_bump_unless_their_item_changed() {
        let brief = wenlan_types::Brief {
            space_id: "s".into(),
            space: "work".into(),
            last_session_summary: String::new(),
            last_handoff_at: Some(500),
            version: 433,
            active: vec![
                item("same", 10, 0),
                item("edited", 10, 200),
                item("new", 150, 0),
            ],
            backlog: vec![],
        };
        let plain = wenlan_core::brief_plain::BriefPlain {
            brief_version: 363,
            language: "English".into(),
            summary: Some("old summary".into()),
            lines: ["same", "edited", "new", "gone"]
                .into_iter()
                .map(|id| (id.to_string(), format!("plain {id}")))
                .collect(),
            written_at: 100,
        };
        let (summary, lines) = fresh_plain(plain.clone(), &brief);
        assert_eq!(lines.keys().collect::<Vec<_>>(), vec!["same"]);
        assert_eq!(summary, None, "a handoff came after the summary");
        let mut quiet = brief;
        quiet.last_handoff_at = Some(50);
        assert_eq!(fresh_plain(plain, &quiet).0.as_deref(), Some("old summary"));
    }
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn no_topic_never_invokes_related_context_loader() {
        let calls = AtomicUsize::new(0);
        let result = related_context_if_requested(None, |_| async {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(Vec::new())
        })
        .await
        .unwrap();

        assert!(result.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn topic_invokes_related_context_loader_once_without_rewriting_it() {
        let calls = AtomicUsize::new(0);
        let result = related_context_if_requested(Some("  release gate  "), |query| {
            calls.fetch_add(1, Ordering::SeqCst);
            async move {
                assert_eq!(query, "release gate");
                Ok(Vec::new())
            }
        })
        .await
        .unwrap()
        .unwrap();

        assert_eq!(result.query, "release gate");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
