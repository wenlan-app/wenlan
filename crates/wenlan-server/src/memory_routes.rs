// SPDX-License-Identifier: Apache-2.0
use crate::error::ServerError;
use crate::route_registry::{delete, get, post, put, TrackedRouter};
use crate::state::{ServerState, SharedState};
use crate::telemetry::TelemetryEvent;
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::Json,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::str::FromStr;
use std::sync::Arc;
use tokio::sync::RwLock;
use wenlan_core::sources::{compute_effective_confidence, truncate_for_title};
use wenlan_types::requests::{
    ConfirmRequest, ListMemoriesRequest, SearchMemoryRequest, StoreMemoryRequest,
};
use wenlan_types::responses::StillSaid;
use wenlan_types::responses::{
    ConfirmResponse, ForgetMemoryResponse, ListMemoriesResponse, NearDuplicate,
    RestoreMemoryResponse, SearchMemoryResponse, StoreMemoryResponse,
};
use wenlan_types::sources::{stability_tier, MemoryType, RawDocument, StabilityTier};
use wenlan_types::{WriteOutcome, WriteSpaceSource, WriteSpaceTarget};

// ===== Route Handlers =====

pub(crate) fn register_core(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/memory/recent", get(handle_recent_memories))
        .route(
            "/api/memory/unconfirmed",
            get(handle_list_unconfirmed_memories),
        )
        .route("/api/memory/store", post(handle_store_memory))
        .route(
            "/api/memory/search",
            crate::route_registry::member_post(handle_search_memory),
        )
        .route(
            "/api/memory/confirm/{source_id}",
            post(handle_confirm_memory),
        )
        .route("/api/memory/list", post(handle_list_memories))
        .route(
            "/api/memory/delete/{source_id}",
            delete(handle_delete_memory),
        )
        .route(
            "/api/memory/restore/{source_id}",
            post(handle_restore_memory),
        )
        .route(
            "/api/memory/reclassify/{source_id}",
            post(handle_reclassify_memory),
        )
        .route(
            "/api/memory/{source_id}/enrichment-status",
            get(handle_get_enrichment_status),
        )
        .route(
            "/api/memory/revision/{id}/accept",
            post(handle_accept_revision),
        )
        .route(
            "/api/memory/revision/{id}/dismiss",
            post(handle_dismiss_revision),
        )
        .route(
            "/api/memory/contradiction/{source_id}/dismiss",
            post(handle_dismiss_contradiction),
        )
        .route("/api/memory/stats", get(handle_get_memory_stats))
        .route("/api/home-stats", get(handle_get_home_stats))
        .route("/api/memory/nurture", get(handle_get_nurture_cards))
        .route("/api/memory/rejections", get(handle_get_rejections))
        .route("/api/memory/{id}/versions", get(handle_get_version_chain))
        .route("/api/memory/{id}/update", put(handle_update_memory))
        .route("/api/memory/{id}/stability", put(handle_set_stability))
        .route("/api/memory/{id}/correct", post(handle_correct_memory))
}

/// Compute schema-validation warnings and the extraction method label,
/// replacing the prior three-branch warnings computation that conflated
/// schema validation with extraction status.
///
/// - branch 1 (LLM extracted): warnings from schema validation of the extracted fields.
/// - branch 2 (agent supplied): warnings from schema validation of the agent fields.
/// - branch 3 (neither): empty warnings, extraction_method = "none".
///
/// Callers should populate `StoreMemoryResponse.extraction_method` with the second tuple element.
fn compute_warnings_and_extraction(
    extracted_fields: Option<&str>,
    agent_fields: Option<&serde_json::Value>,
    memory_type_str: &str,
) -> (Vec<String>, String) {
    use std::collections::HashMap;

    let fields_map =
        |raw: Option<&str>, agent: Option<&serde_json::Value>| -> Option<HashMap<String, String>> {
            if let Some(sf) = raw {
                let value_map: HashMap<String, serde_json::Value> =
                    serde_json::from_str(sf).unwrap_or_default();
                return Some(
                    value_map
                        .into_iter()
                        .map(|(k, v)| {
                            (
                                k,
                                match v {
                                    serde_json::Value::String(s) => s,
                                    other => other.to_string(),
                                },
                            )
                        })
                        .collect(),
                );
            }
            if let Some(agent_sf) = agent {
                let value_map: HashMap<String, serde_json::Value> =
                    serde_json::from_value(agent_sf.clone()).unwrap_or_default();
                return Some(
                    value_map
                        .into_iter()
                        .map(|(k, v)| {
                            (
                                k,
                                match v {
                                    serde_json::Value::String(s) => s,
                                    other => other.to_string(),
                                },
                            )
                        })
                        .collect(),
                );
            }
            None
        };

    match (extracted_fields, agent_fields) {
        (Some(_), _) => {
            let fields = fields_map(extracted_fields, None).unwrap_or_default();
            let schema = wenlan_core::schema::MemorySchema::for_type(memory_type_str);
            (schema.validate(&fields), "llm".to_string())
        }
        (None, Some(_)) => {
            let fields = fields_map(None, agent_fields).unwrap_or_default();
            let schema = wenlan_core::schema::MemorySchema::for_type(memory_type_str);
            (schema.validate(&fields), "agent".to_string())
        }
        (None, None) => (Vec::new(), "none".to_string()),
    }
}

/// Record and render the soft near-duplicate flag for an admitted memory.
/// The batcher and fallback store paths both call this after persistence so
/// their response and rejection-log behavior cannot drift. `stored` is the
/// admitted memory's id and Space.
async fn record_near_duplicate_flag(
    db: &wenlan_core::db::MemoryDB,
    log_rejections: bool,
    content: &str,
    source_agent: Option<&str>,
    stored: (&str, Option<&str>),
    near_duplicate: Option<(String, f64)>,
) -> Option<(NearDuplicate, String)> {
    let (source_id, similarity) = near_duplicate?;
    let detail = format!("stored with soft flag; similarity {similarity:.2} to {source_id}");
    if log_rejections {
        let rejection_id = format!(
            "rej_{}",
            uuid::Uuid::new_v4()
                .to_string()
                .replace('-', "")
                .chars()
                .take(12)
                .collect::<String>()
        );
        if let Err(error) = db
            .log_rejection(
                &rejection_id,
                content,
                source_agent,
                "near_duplicate",
                Some(&detail),
                Some(similarity),
                Some(&source_id),
                Some(stored.0),
                stored.1,
            )
            .await
        {
            tracing::warn!("[quality_gate] failed to log near-duplicate flag: {error}");
        }
    }
    tracing::info!(
        "[quality_gate] stored near-duplicate memory from {:?}: {}",
        source_agent.unwrap_or("unknown"),
        detail
    );
    // A line of the person's own file or of an imported chat stays as it is.
    let from_source = source_id.starts_with("import_")
        || db.get_memory_detail(&source_id).await.map_or(true, |near| {
            let agent = near.and_then(|near| near.source_agent);
            matches!(agent.as_deref(), Some("folder" | "obsidian" | "logseq"))
        });
    let advice = if from_source {
        "delete this one".to_string()
    } else {
        format!("store again with supersedes={source_id}, or delete one")
    };
    let warning = format!(
        "near_duplicate: {similarity:.2} similar to {source_id}; stored anyway. If it repeats that memory, {advice}."
    );
    Some((
        NearDuplicate {
            source_id,
            similarity,
        },
        warning,
    ))
}

/// How many earlier decisions a saved one is shown. Measured on a real library
/// (2026-12-25): the replaced decision was among the closest 3 for 4 of 6
/// changed decisions; a fifth took 89.
const EARLIER_DECISIONS: usize = 3;

/// How many closest memories of another kind a saved decision is shown besides.
/// A guess, kept small because every one is read by the AI tool: of ten answers
/// replaced without a word on a real library (2026-12-30), seven were of
/// another kind. Look again with real use after 2027-01-31.
const EARLIER_OF_ANOTHER_KIND: usize = 2;

/// What a capture's `entity` / `entity_id` asks for, decided before the store.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CaptureEntity {
    None,
    /// Link to this entity: a caller-supplied id, or the one entity the name
    /// means.
    Existing(String),
    /// No entity has this name yet; create it once the memory is stored.
    Create {
        name: String,
        entity_type: String,
    },
    /// No entity has this name and the caller gave no type to create it with.
    Unknown(String),
}

/// Decide which entity a captured name refers to. Exact name or alias only:
/// one live match links, several live matches refuse the store so the caller
/// can pass the `entity_id` it means, and an archived entity owning the name
/// as an alias is reused rather than duplicated. A Space-locked caller only
/// sees entities in its own Space: one elsewhere is neither linked nor listed.
async fn plan_capture_entity(
    db: &wenlan_core::db::MemoryDB,
    name: &str,
    entity_type: Option<&str>,
    scope: &wenlan_core::read_scope::ReadScope,
) -> Result<CaptureEntity, ServerError> {
    let mut candidates = match db.entity_name_candidates(name).await {
        Ok(candidates) => candidates,
        Err(e) => {
            tracing::warn!("[memory] entity lookup for '{name}' failed: {e}");
            return Ok(CaptureEntity::Unknown(name.to_string()));
        }
    };
    if *scope != wenlan_core::read_scope::ReadScope::Global {
        let mut visible = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            if db
                .entity_visible_in_scope(&candidate.entity_id, scope)
                .await?
            {
                visible.push(candidate);
            }
        }
        candidates = visible;
    }
    let active: Vec<_> = candidates.iter().filter(|c| c.active).collect();
    match active.as_slice() {
        [only] => return Ok(CaptureEntity::Existing(only.entity_id.clone())),
        [] => {}
        several => {
            let listed = several
                .iter()
                .map(|c| format!("{} ({}, entity_id {})", c.name, c.entity_type, c.entity_id))
                .collect::<Vec<_>>()
                .join("; ");
            return Err(ServerError::Conflict(format!(
                "entity \"{name}\" matches {} entities, so nothing was stored: {listed}. \
                 Capture again with entity_id set to the one you mean, or without entity \
                 to store the memory unlinked.",
                several.len()
            )));
        }
    }
    if let Some(archived) = candidates.first() {
        return Ok(CaptureEntity::Existing(archived.entity_id.clone()));
    }
    Ok(match entity_type.map(str::trim).filter(|t| !t.is_empty()) {
        Some(entity_type) => CaptureEntity::Create {
            name: name.to_string(),
            entity_type: entity_type.to_string(),
        },
        None => CaptureEntity::Unknown(name.to_string()),
    })
}

/// Create a topic for a caller that may see only `scope`. Creating resolves the
/// name across every Space, so it can return a topic the caller may not see.
/// The caller then gets a topic of its own, exactly as for a name no Space
/// holds, so the reply cannot tell it the name exists elsewhere.
pub(crate) async fn create_entity_in_scope(
    db: &wenlan_core::db::MemoryDB,
    request: wenlan_types::requests::CreateEntityRequest,
    agent: &str,
    scope: &wenlan_core::read_scope::ReadScope,
) -> Result<wenlan_core::post_write::WriteResult, wenlan_core::WenlanError> {
    let mut result = wenlan_core::post_write::create_entity(db, request.clone(), agent).await?;
    if *scope == wenlan_core::read_scope::ReadScope::Global
        || db.entity_visible_in_scope(&result.id, scope).await?
    {
        return Ok(result);
    }
    let name = request.name.trim();
    let mut own = None;
    for candidate in db.entity_name_candidates(name).await? {
        if db
            .entity_visible_in_scope(&candidate.entity_id, scope)
            .await?
        {
            own = Some(candidate.entity_id);
            break;
        }
    }
    result.wrote = own.is_none();
    result.id = match own {
        Some(id) => id,
        None => {
            db.store_entity(
                name,
                request.entity_type.trim(),
                request.space.as_deref(),
                request.source_agent.as_deref(),
                request.confidence,
            )
            .await?
        }
    };
    Ok(result)
}

/// Link a stored memory to the entity its capture named, creating the entity
/// first when the plan says so. The memory is already stored, so a failure
/// here becomes a warning and never fails the write. Linking goes through
/// `update_memory_entity_id`, which also records the link the entity's
/// memory count and auto-establish read.
async fn link_capture_entity(
    db: &wenlan_core::db::MemoryDB,
    source_id: &str,
    plan: CaptureEntity,
    space: Option<&str>,
    scope: &wenlan_core::read_scope::ReadScope,
    agent: &str,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let entity_id = match plan {
        CaptureEntity::None => return None,
        CaptureEntity::Unknown(name) => {
            warnings.push(format!(
                "entity \"{name}\" is not in the wiki yet, so this memory is not linked to it. \
                 Pass entity_type (person, project, tool, ...) with the name to create it."
            ));
            return None;
        }
        CaptureEntity::Existing(id) => id,
        CaptureEntity::Create { name, entity_type } => {
            let _space_write_guard = db.lock_space_writes().await;
            let request = wenlan_types::requests::CreateEntityRequest {
                name: name.clone(),
                entity_type: entity_type.clone(),
                space: match space {
                    Some(space) => WriteSpaceTarget::Named(space.to_string()),
                    None => WriteSpaceTarget::Uncategorized,
                },
                source_agent: (agent != "unknown").then(|| agent.to_string()),
                confidence: None,
            };
            match create_entity_in_scope(db, request, agent, scope).await {
                Ok(result) => result.id,
                Err(e) => {
                    warnings.push(format!(
                        "entity \"{name}\" could not be created, so this memory is not linked: {e}"
                    ));
                    return None;
                }
            }
        }
    };
    match db
        .update_memory_entity_id_as(
            source_id,
            &entity_id,
            wenlan_core::db::topic_filing::writer::CAPTURE,
        )
        .await
    {
        Ok(_) => Some(entity_id),
        Err(e) => {
            tracing::warn!("[memory] linking {source_id} to {entity_id} failed: {e}");
            warnings.push(format!(
                "this memory could not be linked to entity {entity_id}: {e}"
            ));
            None
        }
    }
}

fn fixed_enrichment_origin(
    caller_supplied_memory_type: bool,
    caller_supplied_profile_alias: bool,
    caller_supplied_structured_fields: bool,
    rejected_explicit_space: bool,
) -> wenlan_core::db::EnrichmentOrigin {
    wenlan_core::db::EnrichmentOrigin {
        memory_type_explicit: caller_supplied_memory_type && !caller_supplied_profile_alias,
        structured_fields_explicit: caller_supplied_structured_fields,
        space_rejected: rejected_explicit_space,
    }
}

/// POST /api/memory/store
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoreLockTestStage {
    Dedup,
    AgentGate,
    EntityResolution,
    ActivityAgentLookup,
    ActivityLog,
}

#[cfg(test)]
struct StoreLockTestHook {
    stage: StoreLockTestStage,
    reached: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

#[cfg(test)]
fn store_lock_test_hook() -> &'static std::sync::Mutex<Option<Arc<StoreLockTestHook>>> {
    static HOOK: std::sync::OnceLock<std::sync::Mutex<Option<Arc<StoreLockTestHook>>>> =
        std::sync::OnceLock::new();
    HOOK.get_or_init(|| std::sync::Mutex::new(None))
}

#[cfg(test)]
async fn wait_at_store_lock_test_hook(stage: StoreLockTestStage) {
    let hook = store_lock_test_hook().lock().unwrap().clone();
    if let Some(hook) = hook.filter(|hook| hook.stage == stage) {
        hook.reached.notify_one();
        hook.release.notified().await;
    }
}

#[cfg(test)]
struct StoreLockTestHookRegistration(Arc<StoreLockTestHook>);

#[cfg(test)]
impl StoreLockTestHookRegistration {
    fn install(stage: StoreLockTestStage) -> Self {
        let hook = Arc::new(StoreLockTestHook {
            stage,
            reached: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        let mut slot = store_lock_test_hook().lock().unwrap();
        if slot.is_some() {
            drop(slot);
            panic!("store lock test hook already installed");
        }
        *slot = Some(hook.clone());
        drop(slot);
        Self(hook)
    }

    fn hook(&self) -> &Arc<StoreLockTestHook> {
        &self.0
    }
}

#[cfg(test)]
impl Drop for StoreLockTestHookRegistration {
    fn drop(&mut self) {
        *store_lock_test_hook().lock().unwrap() = None;
        // notify_one stores a permit if the task cloned the hook but has not
        // parked yet, so cleanup is safe even on a multi-thread test runtime.
        self.0.release.notify_one();
    }
}

pub async fn handle_store_memory(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Json(req): Json<StoreMemoryRequest>,
) -> Result<Json<StoreMemoryResponse>, ServerError> {
    handle_store_memory_with_marker(
        State(state),
        headers,
        crate::space_header::SpaceHeader(header_space),
        Json(req),
        false,
        false,
    )
    .await
}

pub(crate) async fn handle_store_memory_with_marker(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Json(req): Json<StoreMemoryRequest>,
    is_open_question: bool,
    night_write: bool,
) -> Result<Json<StoreMemoryResponse>, ServerError> {
    let telemetry = { state.read().await.telemetry.clone() };
    let mut slow = crate::slow_save::SlowSaveLog::start("saving a memory");
    let result = handle_store_memory_inner(
        State(state),
        headers,
        crate::space_header::SpaceHeader(header_space),
        Json(req),
        is_open_question,
        night_write,
    )
    .await;
    slow.finish(&result);
    telemetry.record(if result.is_ok() {
        TelemetryEvent::SaveSuccess
    } else {
        TelemetryEvent::SaveError
    });
    result
}

/// Why a save the person did not ask for is refused (UX-WHO-12). `private` is
/// whether nobody else reads the Space it goes to.
fn unasked_save_refusal(req: &StoreMemoryRequest, private: bool) -> Option<&'static str> {
    if req.memory_type.as_deref() != Some("decision") {
        Some(wenlan_types::save_refusal::UNASKED_NEEDS_A_DECISION)
    } else if !private {
        Some(wenlan_types::save_refusal::UNASKED_IN_SHARED_SPACE)
    } else {
        None
    }
}

/// Whether nobody else reads `space`; one whose sharing can't be read counts
/// as shared.
async fn space_is_private(space: Option<&str>) -> bool {
    let Some(space) = space.map(str::to_string) else {
        return true;
    };
    tokio::task::spawn_blocking(move || {
        wenlan_core::db::derived_space::SpaceFacts::here().is_shared(&space) == Some(false)
    })
    .await
    .unwrap_or(false)
}

/// Held from the duplicate check until the memory is stored, so the same text
/// sent twice at once (an AI tool that got no answer tries again) is stored
/// once. The Space decides nothing here: texts that share a lock only wait.
async fn one_save_of_this_text(text: &str) -> tokio::sync::MutexGuard<'static, ()> {
    static SAVES: [tokio::sync::Mutex<()>; 64] = [const { tokio::sync::Mutex::const_new(()) }; 64];
    let mut hasher = std::hash::DefaultHasher::new();
    text.trim().hash(&mut hasher);
    SAVES[hasher.finish() as usize % SAVES.len()].lock().await
}

/// One line of a memory's text, at most 200 characters.
fn shortened(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = words.chars().take(200).collect();
    if short.len() < words.len() {
        short.push('…');
    }
    short
}

/// What to say when the memory being replaced is a correction made outside this
/// AI tool: the person may not know of it. It names no tool, since the person or
/// Wenlan may have changed the words since. Nothing when it was thrown away, or
/// is a preference or lesson, which waits for the person's yes.
async fn others_correction(
    db: &wenlan_core::db::MemoryDB,
    target: &str,
    scope: &wenlan_core::read_scope::ReadScope,
    agent: &str,
) -> Option<String> {
    let old = db
        .get_memory_detail_scoped(target, scope)
        .await
        .ok()
        .flatten()?;
    let waits_for_a_yes = old.memory_type.as_deref().is_some_and(|kind| {
        wenlan_core::conversation_intake::WorkingKind::from_memory_type(kind).is_some()
    });
    if old.supersedes.is_none() || old.supersede_mode == "evicted" || waits_for_a_yes {
        return None;
    }
    let by = wenlan_types::saved_from::ai_tool_name(old.source_agent.as_deref()?)?;
    let me = wenlan_types::saved_from::ai_tool_name(agent)?;
    (by != me).then(|| {
        format!(
            "This took the place of a correction made outside this AI tool: \"{}\". Tell the \
             person in one short line what it said, so they notice if that one was right.",
            shortened(&old.content)
        )
    })
}

async fn handle_store_memory_inner(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Json(mut req): Json<StoreMemoryRequest>,
    is_open_question: bool,
    night_write: bool,
) -> Result<Json<StoreMemoryResponse>, ServerError> {
    // Some AI tools fill in every field: a blank id counts as left out.
    req.supersedes = req.supersedes.filter(|id| !id.trim().is_empty());
    // Before anything is looked up, so a tool turned off learns nothing.
    crate::agent_presence::refuse_changes_from_a_tool_turned_off(
        &state,
        &headers,
        req.source_agent.as_deref(),
    )
    .await?;
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let mut resolved_write_space = db
        .resolve_write_space(&req.space, header_space.as_deref())
        .await?;
    // A memory that replaces one, saved without naming a Space, goes where that
    // one is: pages there follow only what their own Space holds. A Space other
    // people read is only ever used when named.
    let mut unnamed_space = None;
    if let Some(old) = req.supersedes.as_deref() {
        if req.space.is_inherit() && header_space.is_none() {
            if let Some(old) = db.get_memory_detail(old).await? {
                if space_is_private(old.space.as_deref()).await {
                    unnamed_space = Some(resolved_write_space.space_name.clone());
                    req.space = match old.space {
                        Some(space) => wenlan_types::WriteSpaceTarget::Named(space),
                        None => wenlan_types::WriteSpaceTarget::Uncategorized,
                    };
                    resolved_write_space = db.resolve_write_space(&req.space, None).await?;
                }
            }
        }
    }
    let trimmed_content = req.content.trim();
    if trimmed_content.chars().count() < 10 {
        return Err(ServerError::ValidationError(
            wenlan_types::save_refusal::TOO_SHORT.into(),
        ));
    }

    // A save the person did not ask for (UX-WHO-12): only a decision, and
    // never where other people read.
    if headers.contains_key(wenlan_types::requests::UNASKED_SAVE_HEADER) {
        let mut private = space_is_private(resolved_write_space.space_name.as_deref()).await;
        if !private && resolved_write_space.source == wenlan_types::WriteSpaceSource::Default {
            // Nobody named this Space, so the save stays the person's own.
            req.space = wenlan_types::WriteSpaceTarget::Uncategorized;
            resolved_write_space = db.resolve_write_space(&req.space, None).await?;
            private = true;
        }
        if let Some(old) = req.supersedes.as_deref().filter(|_| private) {
            if let Some(old) = db.get_memory_detail(old).await? {
                private = space_is_private(old.space.as_deref()).await;
            }
        }
        if let Some(reason) = unasked_save_refusal(&req, private) {
            return Err(ServerError::ValidationError(reason.into()));
        }
    }

    // A Space-locked caller (the `x-wenlan-space` header) links only an
    // entity in its own Space, the same as every other by-id write, and is
    // told nothing about a like memory elsewhere.
    // The header is only a fallback for where the memory lands, so a name the
    // daemon does not know must not fail the store: it still narrows the
    // lookup, to a Space that holds nothing.
    let caller_scope = match header_space
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        None => wenlan_core::read_scope::ReadScope::Global,
        Some(header) => crate::read_scope::effective_read_scope(&db, None, Some(header))
            .await
            .unwrap_or_else(|_| wenlan_core::read_scope::ReadScope::Space(header.to_string())),
    };

    // Dedup check
    #[cfg(test)]
    wait_at_store_lock_test_hook(StoreLockTestStage::Dedup).await;
    let scope_of = |space: Option<String>| match space {
        Some(space) => wenlan_core::read_scope::ReadScope::Space(space),
        None => wenlan_core::read_scope::ReadScope::Uncategorized,
    };
    let write_scope = scope_of(resolved_write_space.space_name.clone());
    let _one_save = one_save_of_this_text(&req.content).await;
    let already_saved = db
        .standing_memory_with_content(&req.content, &write_scope)
        .await
        .unwrap_or(None);
    // The same words saved a moment ago, before they named what they replace,
    // are where a save without a Space goes: that copy moves along.
    let mut moved_from = None;
    let already_saved = match (already_saved, unnamed_space) {
        (None, Some(space)) if space_is_private(space.as_deref()).await => {
            let found = db
                .standing_memory_with_content(&req.content, &scope_of(space.clone()))
                .await
                .unwrap_or(None);
            moved_from = found.is_some().then_some(space);
            found
        }
        (saved, _) => saved,
    };
    if already_saved.is_some() && (req.supersedes.is_none() || night_write) {
        return Err(ServerError::ValidationError(
            wenlan_types::save_refusal::DUPLICATE.into(),
        ));
    }

    // Validate caller-supplied memory_type — parse and keep it as-is. Profile
    // aliases now resolve in the ambient classification lane; previously this
    // block made an LLM call (up to 5s sync) to resolve the subtype, which
    // dominated store-time latency. Caller-supplied alias flows through to the
    // deferred classifier which produces the concrete subtype.
    let caller_supplied_memory_type = !matches!(req.memory_type.as_deref(), None | Some(""));
    let caller_supplied_a_profile_alias = req
        .memory_type
        .as_deref()
        .map(MemoryType::is_profile_alias)
        .unwrap_or(false);
    let validated_memory_type: Option<String> = match req.memory_type.as_deref() {
        None | Some("") => None,
        Some(mt) if MemoryType::is_knowledge_alias(mt) => {
            return Err(ServerError::ValidationError(
                wenlan_types::save_refusal::KNOWLEDGE_TOO_BROAD.into(),
            ));
        }
        Some(mt) if MemoryType::is_profile_alias(mt) => {
            // Stored as "identity" as a conservative placeholder; ambient classify
            // replaces with the actual subtype (identity/preference/goal/fact).
            // Matches the prior fallback when no LLM was available.
            Some("identity".to_string())
        }
        Some(mt) => {
            let parsed: MemoryType = mt.parse().map_err(ServerError::ValidationError)?;
            Some(parsed.to_string())
        }
    };

    let source_id = format!(
        "mem_{}",
        uuid::Uuid::new_v4()
            .to_string()
            .replace('-', "")
            .chars()
            .take(12)
            .collect::<String>()
    );
    // From the text as it is stored, before the cut to title length can split
    // a secret so that it is no longer recognised.
    let title = match &req.title {
        Some(title) => wenlan_core::privacy::redact_pii(title),
        None => truncate_for_title(&wenlan_core::privacy::redact_pii(&req.content)),
    };

    // Phase 1: Agent gating. A loaded model slot is capability, not consent.
    //
    // Resolve the agent name via `extract_agent_name` (header-canonical)
    // before gating. Previously this read `req.source_agent` (body-only),
    // which meant a caller using the `x-agent-name` header — the canonical
    // channel since the channel-collapse — silently bypassed registration
    // and gating entirely (got `None → "full"` auto-trust).
    //
    // Prompts, classify/extract LLM calls, and classification writebacks all
    // moved to the ambient scheduler. Resolve the automatic route just before
    // responding, after the store awaits, so a recent Off cannot be reported
    // as promised background work.
    let resolved_agent = extract_agent_name(&headers, req.source_agent.as_deref());
    let (db, api_llm, external_llm, local_llm) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.api_llm.clone(),
            s.external_llm.clone(),
            s.llm.clone(),
        )
    };
    // The trust comes from the one answer to which tool is calling, so a
    // write that names its tool only by its session gets the trust the person
    // set for that tool, not the full trust of an unnamed local write.
    let trust_level =
        match crate::agent_presence::calling_tool(&headers, req.source_agent.as_deref()) {
            // The person, or Wenlan's own call: full trust.
            None => "full".to_string(),
            Some(agent) => {
                #[cfg(test)]
                wait_at_store_lock_test_hook(StoreLockTestStage::AgentGate).await;
                db.check_agent_for_write(&agent)
                    .await
                    .map_err(ServerError::from)?
            }
        };
    // Placeholder classification. The ambient classification lane may replace
    // these via `db.apply_enrichment(...)` and `db.set_document_tags(...)`
    // after the quiet/cooldown gates admit the memory.
    let memory_type_str = validated_memory_type
        .clone()
        .unwrap_or_else(|| "fact".to_string());
    let classified_tags: Vec<String> = Vec::new();
    let classified_quality: Option<String> = None;

    // Structured fields / retrieval_cue are caller-supplied or deferred to the
    // ambient extractor. Sync path never runs the extract LLM call anymore.
    let extracted_fields: Option<String> = None;
    let extracted_cue: Option<String> = None;

    // Capture before `req.structured_fields` is consumed into the RawDocument —
    // the durable enrichment origin uses this to decide whether the ambient
    // extract pass. If the caller already supplied fields, we skip extract.
    let caller_supplied_structured_fields = req.structured_fields.is_some();
    let enrichment_origin = fixed_enrichment_origin(
        caller_supplied_memory_type,
        caller_supplied_a_profile_alias,
        caller_supplied_structured_fields,
        false,
    );

    // Phase 2b-validate: split into warnings (schema-validation only) and extraction_method (status label).
    let (mut warnings, extraction_method) = compute_warnings_and_extraction(
        extracted_fields.as_deref(),
        req.structured_fields.as_ref(),
        &memory_type_str,
    );
    // Phase 2c: Entity resolution. A capture names its entity on purpose, so
    // only an exact name or alias links it. Several matches refuse the store
    // before anything is written; a new name that comes with its type is
    // created after the store succeeds (`link_capture_entity`), so a rejected
    // memory never leaves an orphan entity behind.
    let entity_plan = match (
        req.entity_id.as_deref(),
        req.entity.as_deref().map(str::trim),
    ) {
        (Some(direct_id), _) => {
            if caller_scope != wenlan_core::read_scope::ReadScope::Global
                && !db.entity_visible_in_scope(direct_id, &caller_scope).await?
            {
                return Err(ServerError::NotFound(format!(
                    "entity {direct_id} not found, so nothing was stored"
                )));
            }
            CaptureEntity::Existing(direct_id.to_string())
        }
        (None, Some(name)) if !name.is_empty() => {
            #[cfg(test)]
            wait_at_store_lock_test_hook(StoreLockTestStage::EntityResolution).await;
            plan_capture_entity(&db, name, req.entity_type.as_deref(), &caller_scope).await?
        }
        _ => CaptureEntity::None,
    };
    let resolved_entity_id = match &entity_plan {
        CaptureEntity::Existing(id) => Some(id.clone()),
        _ => None,
    };

    // Phase 3: Confidence + auto-confirm + supersede gating
    let memory_type = Some(memory_type_str.clone());
    let tier = stability_tier(memory_type.as_deref());
    let confidence_cfg = {
        let s = state.read().await;
        s.tuning.confidence.clone()
    };
    let effective_confidence = compute_effective_confidence(
        req.confidence,
        memory_type.as_deref(),
        &trust_level,
        classified_quality.as_deref(),
        &confidence_cfg,
    );

    let stability = match (&tier, trust_level.as_str(), classified_quality.as_deref()) {
        (StabilityTier::Protected, _, _) => "new",
        (StabilityTier::Ephemeral, "full", Some("high" | "medium")) => "learned",
        (_, "full", Some("high")) => "learned",
        _ => "new",
    };
    let confirmed = Some(stability == "confirmed");

    // Proposal gate (task #7). A store that carries `supersedes` is the only
    // agent write that destroys text: the row it names stops being retrievable.
    // From an agent the user has downgraded below "full", stage it instead of
    // applying it. The old row is left alone by `upsert_documents` (db.rs, the
    // `if !doc.pending_revision` suppression skip) and stays visible to every
    // reader, because `not_hidden_by_superseder` requires a non-pending superseder.
    // An absent agent resolved to "unknown" was already granted "full" above, so
    // a first-party local write is never gated. An append is never gated.
    if let Some(target) = req.supersedes.as_deref() {
        crate::read_scope::require_in_scope(&db, header_space.as_deref(), target, "memory").await?;
        crate::note_routes::refuse_ai_change_to_note(&headers, target)?;
        // Replacing a held memory would decide it: that is the person's.
        refuse_ai_deciding_hold(&db, &headers, target).await?;
        if !db.source_id_exists(target).await? {
            return Err(ServerError::NotFound(
                wenlan_types::save_refusal::SUPERSEDES_UNKNOWN.into(),
            ));
        }
    }
    // Read before this one is stored, or it would count itself. Only a hint,
    // so an error leaves it out and never fails the save.
    let replaced_already = match req.supersedes.as_deref() {
        Some(target) => db
            .facts_that_replaced(&[target.to_string()], &caller_scope)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!("[store] could not look up what replaced {target}: {error}");
                Vec::new()
            }),
        None => Vec::new(),
    };
    let others_correction = match req.supersedes.as_deref() {
        Some(target) if replaced_already.is_empty() => {
            others_correction(&db, target, &caller_scope, &resolved_agent).await
        }
        _ => None,
    };
    let mut pending_revision = req.supersedes.is_some() && trust_level != "full";
    // What the person confirmed is theirs: an AI tool's (or a night's) newer
    // version of a confirmed preference, tool problem or lesson waits for
    // their OK as a proposed revision, whatever the tool's trust, and the
    // confirmed one stays until then (UX-CHAT-5).
    let mut replaced_preference = false;
    if let Some(target) = req.supersedes.as_deref() {
        replaced_preference = crate::skill_grow::is_person_preference(&db, target).await;
        if !pending_revision && !caller_is_person(&headers) {
            if let Ok(Some(old)) = db.get_memory_detail(target).await {
                let working = old.memory_type.as_deref().is_some_and(|kind| {
                    wenlan_core::conversation_intake::WorkingKind::from_memory_type(kind).is_some()
                });
                pending_revision = working && old.confirmed;
            }
        }
    }
    // The same text again, now naming what it replaces: the saved copy takes
    // that one's place instead of being stored twice.
    if let (Some(saved), Some(target)) = (&already_saved, req.supersedes.as_deref()) {
        let first = db
            .get_memory_detail(saved)
            .await?
            .is_none_or(|saved| saved.supersedes.is_none());
        if !first && moved_from.is_some() {
            return Err(ServerError::ValidationError(
                wenlan_types::save_refusal::CANNOT_REPLACE.into(),
            ));
        }
        if moved_from.is_some() && !pending_revision {
            let to = resolved_write_space.space_name.as_deref();
            db.update_memory_space_opt(saved, to).await?;
        }
        let linked = if pending_revision {
            Ok(false)
        } else {
            db.replace_with_saved(saved, target).await
        };
        if !matches!(linked, Ok(true)) {
            if let Some(space) = moved_from.filter(|_| !pending_revision) {
                db.update_memory_space_opt(saved, space.as_deref()).await?;
            }
            linked?;
            return Err(ServerError::ValidationError(
                wenlan_types::save_refusal::CANNOT_REPLACE.into(),
            ));
        }
        let ids = vec![saved.clone(), target.to_string()];
        if let Err(error) = db
            .log_agent_activity(
                &resolved_agent,
                "refine",
                &ids,
                None,
                "updated with new reasoning",
            )
            .await
        {
            tracing::warn!("Failed to log agent refine activity: {error}");
        }
        if replaced_preference {
            crate::skill_grow::rules_may_have_changed(&state).await;
        }
        warnings.extend(others_correction);
        let space = db
            .get_memory_space(saved)
            .await
            .map_err(|error| ServerError::Internal(error.to_string()))?;
        let saved_type = db
            .get_memory_detail(saved)
            .await?
            .and_then(|memory| memory.memory_type)
            .unwrap_or(memory_type_str);
        // Told once: a call that names a further copy is not asked again.
        let still_said = if first
            && saved_type == "decision"
            && !caller_is_person(&headers)
            && caller_scope.matches(space.as_deref())
        {
            still_said(&db, saved, target, space.as_deref()).await
        } else {
            StillSaid::default()
        };
        return Ok(Json(StoreMemoryResponse {
            source_id: saved.clone(),
            chunks_created: 0,
            memory_type: saved_type,
            entity_id: None,
            quality: None,
            warnings,
            near_duplicate: None,
            gated: false,
            extraction_method,
            enrichment: String::new(),
            hint: String::new(),
            space_source: space.is_some().then_some(resolved_write_space.source),
            space,
            write_outcome: Some(WriteOutcome::ResolvedExisting),
            earlier_decisions: still_said.memories,
            earlier_brief_lines: still_said.brief_lines,
        }));
    }
    let final_supersedes = req.supersedes.clone();

    #[cfg(test)]
    wait_at_store_lock_test_hook(StoreLockTestStage::ActivityAgentLookup).await;
    let agent_for_activity = extract_agent_name(&headers, req.source_agent.as_deref());
    let supersedes_for_activity = final_supersedes.clone();
    let final_supersedes_for_warning = final_supersedes.clone();

    let supersede_mode = if memory_type_str == "decision" {
        "archive".to_string()
    } else {
        "hide".to_string()
    };

    // Origin-honesty guard (spec §5.6; close plan Part A item 2). `source_agent`
    // is origin-bearing: a value in `origin::DOCUMENT_INGEST_SOURCE_AGENTS`
    // makes the row's relations promotion-eligible, exempts it from page
    // genesis, and lets doc-reconcile treat it as the authoritative document in
    // a contradiction. None of that may be selectable by a request, so a
    // reserved claim is dropped here and logged. Normalising rather than
    // rejecting keeps existing clients working.
    //
    // Deliberately applied to the PERSISTED value only, not to the agent
    // identity resolved above: `extract_agent_name` treats an absent agent as a
    // local first-party write and grants FULL trust, so blanking the claim
    // before that resolution would turn a spoof attempt into a trust upgrade.
    // Identity keeps judging the raw claim; the row keeps no false origin.
    //
    // The row keeps the tool that saved it: the body's value when one was
    // sent, else the `x-agent-name` header. A night may only tidy what a
    // tool wrote (`authorship::memory_author`), and on the owner's data 738
    // memories saved through the header alone had no writer at all.
    let claimed_source_agent = req
        .source_agent
        .or_else(|| (resolved_agent != "unknown").then(|| resolved_agent.clone()));
    let (persisted_source_agent, rejected_origin_claim) =
        wenlan_core::origin::normalize_wire_source_agent(claimed_source_agent);
    if let Some(claimed) = rejected_origin_claim {
        tracing::warn!(
            "[origin-guard] /api/memory/store request claimed reserved source_agent \
             '{claimed}' (resolved agent '{resolved_agent}'); dropped — origin is \
             daemon-authoritative and no wire request may select it"
        );
    }

    // Page-revision-card guard. A row carrying the card markers is accepted by
    // rewriting a page and dismissed by deleting the row, so the markers are
    // daemon-authoritative exactly like the origin claim above: only
    // `stage_page_revision_card` may mint one, and no wire request may select
    // it. Stripping rather than rejecting keeps the rest of the caller's
    // `structured_fields` working.
    let (guarded_structured_fields, dropped_card_claim) =
        wenlan_core::origin::strip_wire_page_revision_marker(req.structured_fields);
    if dropped_card_claim {
        tracing::warn!(
            "[page-card-guard] /api/memory/store request from agent '{resolved_agent}' claimed \
             page-revision-card markers in structured_fields; dropped — a card is minted only by \
             the daemon's page write path"
        );
    }

    let final_domain = resolved_write_space.space_name.clone();
    let mut metadata = HashMap::new();
    if is_open_question {
        // This key is set only by the daemon's nightly intake writer, never
        // read from a wire request, and the core consumes it before chunking.
        metadata.insert("_wenlan_is_open_question".into(), "true".into());
    }
    let doc = RawDocument {
        source: "memory".to_string(),
        source_id: source_id.clone(),
        title,
        summary: None,
        content: req.content.clone(),
        url: None,
        last_modified: chrono::Utc::now().timestamp(),
        metadata,
        memory_type: Some(memory_type_str.clone()),
        space: final_domain.clone(),
        source_agent: persisted_source_agent,
        confidence: Some(effective_confidence),
        confirmed,
        stability: Some(stability.to_string()),
        supersedes: final_supersedes,
        pending_revision,
        entity_id: resolved_entity_id.clone(),
        quality: classified_quality.clone(),
        importance: None,
        is_recap: false,
        enrichment_status: "raw".to_string(),
        supersede_mode,
        structured_fields: guarded_structured_fields
            .map(|v| v.to_string())
            .or(extracted_fields),
        retrieval_cue: req.retrieval_cue.clone().or(extracted_cue),
        source_text: None,
        content_hash: None,
    };

    // Pre-chunk locally so we know chunks_created for the response even
    // when the upsert goes through the coalescer (which returns a sum, not
    // per-doc counts). `upsert_documents` applies `redact_pii` BEFORE
    // chunking (db.rs:~4236); PII redaction is not length-preserving
    // (e.g. an email becomes `[REDACTED:EMAIL]` which shifts byte offsets
    // by ±5), so chunking raw content here would drift from what the
    // backend actually stores for any memory near the chunker's 512-char
    // boundary that contains PII. Redact first to keep the counts aligned.
    let chunks_predicted = {
        let redacted = wenlan_core::privacy::redact_pii(&doc.content);
        let chunker = wenlan_core::chunker::ChunkingEngine::new();
        chunker
            .chunk(&redacted, &doc.title, &doc.source_id, &doc.metadata)
            .len()
            .max(1)
    };

    // Capture content + agent before doc is moved into the batcher.
    // Needed for rejection logging on the coalesced path where `doc` is
    // consumed by `batcher.submit(...)` before the outcome is known.
    let doc_content_for_log = doc.content.clone();
    let doc_agent_for_log = doc.source_agent.clone();

    // Snapshot out-of-guard: grab the coalescer handle and a DB Arc, then
    // drop the read guard before awaiting on the batched upsert.
    // `tuning` and `quality_gate` are needed for the fallback path (sync gate)
    // and for rejection logging on the coalesced path.
    let (ingest_batcher, db_fallback, tuning, quality_gate) = {
        let s = state.read().await;
        (
            s.ingest_batcher.clone(),
            s.db.clone(),
            s.tuning.clone(),
            s.quality_gate.clone(),
        )
    };
    let origin_db = db_fallback.clone().ok_or(ServerError::DbNotInitialized)?;
    origin_db
        .upsert_enrichment_origin(&source_id, enrichment_origin)
        .await
        .map_err(|e| ServerError::IngestFailed(e.to_string()))?;

    let (chunks_created, near_duplicate) = if let Some(batcher) = ingest_batcher {
        // Coalesced path: concurrent callers share one FastEmbed call +
        // one libSQL transaction. Gate runs inside the coalescer flush.
        // See `ingest_batcher.rs` for details.
        use crate::ingest_batcher::StoreOutcome;
        let outcome = match batcher
            .submit_with_space(doc, chunks_predicted, resolved_write_space.clone())
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                let _ = origin_db.delete_enrichment_origin(&source_id).await;
                return Err(ServerError::IngestFailed(error));
            }
        };
        match outcome {
            StoreOutcome::Stored {
                chunks_created,
                near_duplicate,
            } => (chunks_created, near_duplicate),
            StoreOutcome::GateRejected {
                reason,
                detail,
                similar_to,
            } => {
                // Rejection logging: the coalescer runs the gate but cannot
                // reach back to per-request handler state; we log here using
                // the tuning/db snapshot taken above.
                if tuning.gate.log_rejections {
                    if let Some(db) = db_fallback.as_ref() {
                        let rej_id = format!(
                            "rej_{}",
                            uuid::Uuid::new_v4()
                                .to_string()
                                .replace('-', "")
                                .chars()
                                .take(12)
                                .collect::<String>()
                        );
                        if let Err(e) = db
                            .log_rejection(
                                &rej_id,
                                &doc_content_for_log,
                                doc_agent_for_log.as_deref(),
                                &reason,
                                Some(&detail),
                                None,
                                similar_to.as_deref(),
                                None,
                                final_domain.as_deref(),
                            )
                            .await
                        {
                            tracing::warn!("[quality_gate] failed to log rejection: {e}");
                        }
                    }
                }
                tracing::info!(
                    "[quality_gate] rejected memory from {:?}: {}",
                    doc_agent_for_log.as_deref().unwrap_or("unknown"),
                    detail,
                );
                let _ = origin_db.delete_enrichment_origin(&source_id).await;
                return Err(ServerError::QualityGateRejected {
                    reason,
                    detail,
                    similar_to,
                });
            }
            StoreOutcome::UpsertFailed(msg) => {
                let _ = origin_db.delete_enrichment_origin(&source_id).await;
                return Err(ServerError::IngestFailed(msg));
            }
            StoreOutcome::WriteSpaceInvalid(msg) => {
                let _ = origin_db.delete_enrichment_origin(&source_id).await;
                return Err(ServerError::ValidationError(msg));
            }
        }
    } else {
        // Fallback when the batcher isn't wired (unit tests, degraded state).
        // Gate runs synchronously here, pre-upsert.
        let db = db_fallback.clone().ok_or(ServerError::DbNotInitialized)?;
        let (gate_result, similar_source_id) = quality_gate
            .evaluate(&doc.content, doc.supersedes.as_deref(), &db)
            .await
            .unwrap_or_else(|e| {
                tracing::error!("[quality_gate] evaluate failed (fail closed): {e}");
                (
                    wenlan_core::quality_gate::GateResult {
                        admitted: false,
                        reason: Some(
                            wenlan_core::quality_gate::RejectionReason::EmbeddingUnavailable(
                                e.to_string(),
                            ),
                        ),
                        scores: wenlan_core::quality_gate::GateScores {
                            content_type_pass: true,
                            novelty_score: None,
                            word_count: 0,
                            pattern_matched: Some("embedding_unavailable".to_string()),
                            latency_ms: 0,
                        },
                        near_duplicate: None,
                    },
                    None,
                )
            });
        if !gate_result.admitted {
            if let Some(ref reason) = gate_result.reason {
                if tuning.gate.log_rejections {
                    let rej_id = format!(
                        "rej_{}",
                        uuid::Uuid::new_v4()
                            .to_string()
                            .replace('-', "")
                            .chars()
                            .take(12)
                            .collect::<String>()
                    );
                    if let Err(e) = db
                        .log_rejection(
                            &rej_id,
                            &doc.content,
                            doc.source_agent.as_deref(),
                            reason.as_str(),
                            Some(&reason.detail()),
                            gate_result.scores.novelty_score,
                            similar_source_id.as_deref(),
                            None,
                            final_domain.as_deref(),
                        )
                        .await
                    {
                        tracing::warn!("[quality_gate] failed to log rejection: {e}");
                    }
                }
                tracing::info!(
                    "[quality_gate] rejected memory from {:?}: {}",
                    doc.source_agent.as_deref().unwrap_or("unknown"),
                    reason.detail()
                );
            }
            let (rej_reason, rej_detail) = gate_result
                .reason
                .map(|r| (r.as_str().to_string(), r.detail()))
                .unwrap_or_else(|| ("unknown".to_string(), "Quality gate rejected".to_string()));
            let _ = origin_db.delete_enrichment_origin(&source_id).await;
            return Err(ServerError::QualityGateRejected {
                reason: rej_reason,
                detail: rej_detail,
                similar_to: similar_source_id,
            });
        }
        let near_duplicate = gate_result.near_duplicate.clone();
        match db
            .upsert_documents_with_write_spaces(vec![(doc, Some(resolved_write_space.clone()))])
            .await
        {
            Ok(chunks) => (chunks, near_duplicate),
            Err(wenlan_core::WenlanError::Validation(message)) => {
                let _ = origin_db.delete_enrichment_origin(&source_id).await;
                return Err(ServerError::ValidationError(message));
            }
            Err(error) => {
                let _ = origin_db.delete_enrichment_origin(&source_id).await;
                return Err(ServerError::IngestFailed(error.to_string()));
            }
        }
    };

    if chunks_created == 0 {
        let _ = origin_db.delete_enrichment_origin(&source_id).await;
        return Err(ServerError::ValidationError(
            "Memory produced no indexable content after processing".into(),
        ));
    }

    let near_duplicate_response = record_near_duplicate_flag(
        &origin_db,
        tuning.gate.log_rejections,
        &doc_content_for_log,
        doc_agent_for_log.as_deref(),
        (&source_id, final_domain.as_deref()),
        near_duplicate,
    )
    .await;
    // The flag above is logged for the person either way. A caller limited to
    // one Space is not told of a like memory in another (UX-CHAT-9).
    // The memory is stored by now: when that cannot be read, only the hint goes.
    let near_duplicate_response = match near_duplicate_response {
        Some((near, warning))
            if origin_db
                .ids_in_scope(std::slice::from_ref(&near.source_id), &caller_scope)
                .await
                .is_ok_and(|inside| !inside.is_empty()) =>
        {
            Some((near, warning))
        }
        _ => None,
    };
    if let Some((_, warning)) = &near_duplicate_response {
        warnings.push(warning.clone());
    }

    warnings.extend(wenlan_core::privacy::cut_out_notice(&doc_content_for_log));

    warnings.extend(others_correction.filter(|_| !pending_revision));

    // Two AI tools read one fact and each corrected it: both answers stand.
    // Only this one may be forgotten: the other one's own replaced fact would
    // come back if that were.
    for newer in &replaced_already {
        let short = shortened(&newer.content);
        let newer = &newer.source_id;
        let advice = if pending_revision {
            "Tell the person, whose answer this one waits for.".to_string()
        } else {
            format!(
                "Both now stand. If they disagree, ask the person which is right, and forget this \
                 one; if this one was right, save it again with supersedes={newer}. If both are \
                 true, leave them."
            )
        };
        warnings.push(format!(
            "{} had already been replaced by {newer} (\"{short}\"). {advice}",
            final_supersedes_for_warning.as_deref().unwrap_or_default(),
        ));
    }

    if pending_revision {
        warnings.push(format!(
            "gated: this correction is staged for review, not live. {} still answers \
             searches until a human accepts the change.",
            final_supersedes_for_warning.as_deref().unwrap_or_default()
        ));
    }

    let persisted_space = origin_db
        .get_memory_space(&source_id)
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?;
    // Attribution is best effort: the memory is already stored, so a failure
    // here is logged and never fails the write.
    if let Some(session) = crate::session_routes::extract_session_ref(&headers) {
        if let Err(error) = origin_db
            .stamp_memory_session(&source_id, &session, persisted_space.as_deref())
            .await
        {
            tracing::warn!("[session] failed to stamp {source_id} with {session}: {error}");
        }
    }
    // The conversation lines the AI tool sent, so opening the sentence can
    // show them when the conversation itself can't be read (UX-WHO-6).
    // Redacted like the memory itself. Best effort, like the stamp above.
    if let Some(said) = req.said.as_deref() {
        let saved_at = chrono::Utc::now().timestamp();
        let kept: Vec<_> = wenlan_core::said_lines::kept_said(said, saved_at)
            .into_iter()
            .map(|mut line| {
                line.text = wenlan_core::privacy::redact_pii(&line.text);
                line
            })
            .collect();
        if let Err(error) = origin_db.keep_memory_said(&source_id, &kept).await {
            tracing::warn!("[said] failed to keep conversation lines for {source_id}: {error}");
            warnings
                .push("The memory was saved, but the conversation lines could not be kept.".into());
        }
    }
    let persisted_space_source = if persisted_space.is_some() {
        resolved_write_space.source
    } else {
        WriteSpaceSource::Uncategorized
    };
    let linked_entity_id = link_capture_entity(
        &origin_db,
        &source_id,
        entity_plan,
        persisted_space.as_deref(),
        &caller_scope,
        &resolved_agent,
        &mut warnings,
    )
    .await;

    // Classified tags are now written by the ambient classification lane —
    // `classified_tags` is always empty at this point because classify moved
    // off the sync path. Kept as a no-op branch for the rare caller that
    // pre-supplies tags in the future; can be removed with an API cleanup.
    let _ = classified_tags; // intentionally unused

    // A decision seldom shares its words with the one it changes, and only the
    // tool that was in the conversation knows that it does. A chat often saves
    // the change as a plain fact, so one that is much like it is shown too. Best
    // effort: the memory is already stored.
    let flagged = near_duplicate_response
        .as_ref()
        .map(|(near, _)| near.source_id.as_str());
    let mut said = StillSaid::default();
    if (memory_type_str == "decision"
        || memory_type_str == "fact" && flagged.is_some() && supersedes_for_activity.is_none())
        && trust_level == "full"
        && !caller_is_person(&headers)
    {
        said = match supersedes_for_activity.as_deref() {
            Some(_) if pending_revision || !caller_scope.matches(persisted_space.as_deref()) => {
                said
            }
            Some(replaced) => {
                let space = persisted_space.as_deref();
                still_said(&origin_db, &source_id, replaced, space).await
            }
            None => StillSaid {
                memories: origin_db
                    .earlier_decisions(
                        &source_id,
                        &req.content,
                        None,
                        &caller_scope,
                        EARLIER_DECISIONS,
                        flagged,
                    )
                    .await
                    .unwrap_or_else(|error| {
                        tracing::warn!("[memory] earlier decisions not read: {error}");
                        Vec::new()
                    }),
                ..said
            },
        };
        // The tool may link one now; what it leaves is asked once later on.
        if memory_type_str == "decision"
            && supersedes_for_activity.is_none()
            && !wenlan_core::db::MemoryDB::reads_like(&req.content, said.memories.clone())
                .is_empty()
        {
            if let Err(error) = origin_db.note_unnamed_decision(&source_id).await {
                tracing::warn!("[memory] unnamed decision not kept: {error}");
            }
        }
    }
    // What it changes may be kept as another kind of memory, for a decision and
    // for a preference, lesson or gotcha alike.
    if supersedes_for_activity.is_none() && trust_level == "full" && !caller_is_person(&headers) {
        let limit = if memory_type_str == "decision" {
            EARLIER_OF_ANOTHER_KIND
        } else {
            EARLIER_DECISIONS
        };
        match origin_db
            .earlier_answers_of_another_kind(&source_id, &req.content, &caller_scope, limit)
            .await
        {
            Ok(others) => {
                for other in others {
                    if said.memories.iter().all(|m| m.source_id != other.source_id) {
                        said.memories.push(other);
                    }
                }
            }
            Err(error) => tracing::warn!("[memory] earlier answers not read: {error}"),
        }
    }

    // Log agent activity
    let db = {
        let s = state.read().await;
        s.db.clone()
    };
    if let Some(db) = db {
        #[cfg(test)]
        wait_at_store_lock_test_hook(StoreLockTestStage::ActivityLog).await;
        if let Some(ref old_id) = supersedes_for_activity {
            let ids = vec![source_id.clone(), old_id.clone()];
            if let Err(e) = db
                .log_agent_activity(
                    &agent_for_activity,
                    "refine",
                    &ids,
                    None,
                    "updated with new reasoning",
                )
                .await
            {
                tracing::warn!("Failed to log agent refine activity: {}", e);
            }
        } else {
            let ids = vec![source_id.clone()];
            let detail = format!("stored a {} memory", memory_type_str);
            if let Err(e) = db
                .log_agent_activity(&agent_for_activity, "store", &ids, None, &detail)
                .await
            {
                tracing::warn!("Failed to log agent store activity: {}", e);
            }
        }
    }

    // Record the write event for steep burst detection and recap batching.
    // Capture the timestamp immediately after the durable store, never after
    // background enrichment.
    {
        let s = state.read().await;
        s.write_signal.record(&resolved_agent);
    }

    // Automatic enrichment is intentionally not spawned from the request path.
    // The ambient scheduler owns admission, ordering, retries, and the one-call
    // budget for every automatic inference stage.

    // Fire-once onboarding milestone checks (ingest side).
    //
    // Spawned so the HTTP response isn't delayed by these background queries.
    // We snapshot Arc<MemoryDB> out of the read guard BEFORE the spawn so no
    // lock is held across `.await` (per AGENTS.md "Repository invariants").
    // The daemon currently has
    // no UI to notify, so a fresh `NoopEmitter` is used inline — the emit is
    // cosmetic for the HTTP-only path. Milestones are still persisted via
    // `record_milestone` in the DB and surfaced to the UI through the
    // /api/onboarding/* endpoints.
    {
        let (db_for_ms, maintenance) = {
            let s = state.read().await;
            (s.db.clone(), s.maintenance_coordinator.clone())
        };
        if let Some(db_for_ms) = db_for_ms {
            let emitter_for_ms: Arc<dyn wenlan_core::events::EventEmitter> =
                Arc::new(wenlan_core::events::NoopEmitter);
            let source_for_ms = agent_for_activity.clone();
            let memory_id_for_ms = source_id.clone();
            tokio::spawn(async move {
                let _maintenance_guard = maintenance.begin_background().await;
                let ev =
                    wenlan_core::onboarding::MilestoneEvaluator::new(&db_for_ms, emitter_for_ms);
                if let Err(e) = ev
                    .check_after_ingest(&memory_id_for_ms, &source_for_ms)
                    .await
                {
                    tracing::warn!(?e, "onboarding: check_after_ingest failed");
                }
                if let Err(e) = ev.check_after_agent_register(&source_for_ms).await {
                    tracing::warn!(?e, "onboarding: check_after_agent_register failed");
                }
            });
        }
    }

    // Build caller-facing status from the effective hard-pin route. Recall is
    // available immediately in every state; only a healthy explicit pin may
    // promise that automatic enrichment will eventually run.
    let runtime_config = wenlan_core::config::load_config();
    let (enrichment, hint) = if !runtime_config.background_ai_enabled() {
        ("off".to_string(), on_demand_store_hint(&resolved_agent))
    } else {
        let everyday_pin =
            wenlan_core::refinery::EverydaySource::parse(runtime_config.everyday_source.as_deref());
        let ambient_route_mode = wenlan_core::refinery::resolve_everyday(
            everyday_pin,
            api_llm.as_ref(),
            external_llm.as_ref(),
            local_llm.as_ref(),
        )
        .mode;
        match ambient_route_mode {
            wenlan_core::refinery::RouteMode::Pinned => (
                "pending".to_string(),
                "Stored. Recall is available now; Wenlan will quietly enrich \
             classification and page links in the background."
                    .to_string(),
            ),
            wenlan_core::refinery::RouteMode::Unconfigured => (
                "paused".to_string(),
                "Stored. Recall is available now. No model source is chosen, so \
             Steep is not classifying or linking it; the AI tool that stored it \
             can do that, or choose a model source to make it automatic."
                    .to_string(),
            ),
            wenlan_core::refinery::RouteMode::PinnedUnavailable => (
                "paused".to_string(),
                "Stored. Recall is available now; Steep is paused because the \
             selected model source is unavailable."
                    .to_string(),
            ),
        }
    };

    if caller_supplied_a_profile_alias && enrichment != "pending" {
        warnings.push(
            "memory_type \"profile\" is a shorthand that only automatic Steep resolves, \
             and it is not running, so this memory stays \"identity\". Pass identity or \
             preference yourself."
                .to_string(),
        );
    }

    // A confirmed preference the new one takes the place of is no longer
    // given to the person's tools.
    if replaced_preference && !pending_revision {
        crate::skill_grow::rules_may_have_changed(&state).await;
    }
    Ok(Json(StoreMemoryResponse {
        source_id,
        chunks_created,
        memory_type: memory_type_str,
        entity_id: linked_entity_id,
        quality: classified_quality,
        warnings,
        extraction_method,
        enrichment,
        hint,
        space: persisted_space,
        space_source: Some(persisted_space_source),
        write_outcome: Some(WriteOutcome::Created),
        near_duplicate: near_duplicate_response.map(|(near_duplicate, _)| near_duplicate),
        gated: pending_revision,
        earlier_decisions: said.memories,
        earlier_brief_lines: said.brief_lines,
    }))
}

/// What may still say what a decision replaced (UX-WHO-15). Best effort: the
/// decision is already saved.
async fn still_said(
    db: &wenlan_core::db::MemoryDB,
    saved: &str,
    replaced: &str,
    space: Option<&str>,
) -> StillSaid {
    db.still_said(saved, replaced, space.unwrap_or_default())
        .await
        .unwrap_or_else(|error| {
            tracing::warn!("[memory] what still says the replaced decision not read: {error}");
            StillSaid::default()
        })
}

/// Splits a flat Vec<SearchResult> (as returned by `search_memory_cross_rerank`)
/// into memory rows and page-channel rows.
///
/// Returns `(memory_rows, Some(page_rows))` when any page rows are present,
/// or `(memory_rows, None)` when the slice contains no page rows.
/// Pure function — no I/O, easy to unit-test.
pub(crate) fn partition_search_pages(
    rows: Vec<wenlan_types::memory::SearchResult>,
) -> (
    Vec<wenlan_types::memory::SearchResult>,
    Option<Vec<wenlan_types::memory::SearchResult>>,
) {
    let (pages, memories): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.source == "page");
    let supplemental = if pages.is_empty() { None } else { Some(pages) };
    (memories, supplemental)
}

/// POST /api/memory/search
/// Search hits without the memories another memory replaced: what an AI tool
/// is handed must be what is true now. The app's own search keeps them, muted.
pub(crate) fn current_only(
    mut results: Vec<wenlan_types::SearchResult>,
) -> Vec<wenlan_types::SearchResult> {
    results.retain(|hit| !hit.is_archived);
    results
}

pub async fn handle_search_memory(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Json(req): Json<SearchMemoryRequest>,
) -> Result<
    crate::page_routes::PageResponse<SearchMemoryResponse, crate::member_view::MemberRecall>,
    ServerError,
> {
    use crate::page_routes::PageResponse;
    if !crate::team_actor::can_read_private_memories(&headers) {
        let start = std::time::Instant::now();
        let space = crate::team_actor::required_space(header_space.as_deref())?;
        let db = {
            let s = state.read().await;
            s.db.clone().ok_or(ServerError::DbNotInitialized)?
        };
        let scope = crate::read_scope::effective_read_scope(&db, Some(space), None).await?;
        let pages = if req.query == "recent context" {
            Vec::new()
        } else {
            crate::page_routes::search_hosted_page_hits(
                &db,
                &req.query,
                req.limit.min(3),
                &scope,
                &view.grant,
            )
            .await?
        };
        return Ok(PageResponse::Member(crate::member_view::MemberRecall {
            results: [],
            took_ms: start.elapsed().as_secs_f64() * 1000.0,
            supplemental_pages: pages
                .into_iter()
                .map(wenlan_types::member_view::MemberSearchHit::from_page_hit)
                .collect(),
        }));
    }
    let (telemetry, db) = {
        let s = state.read().await;
        (s.telemetry.clone(), s.db.clone())
    };
    // The header alone names who searched. The body's `source_agent` filters
    // whose memories come back: crediting it would make a person looking at
    // one tool's memories count as that tool searching.
    let agent = extract_agent_name(&headers, None);
    let result = handle_search_memory_inner(
        State(state),
        headers,
        crate::space_header::SpaceHeader(header_space),
        view,
        Json(req),
    )
    .await;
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
    result.map(|Json(value)| PageResponse::Local(value))
}

async fn handle_search_memory_inner(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Json(req): Json<SearchMemoryRequest>,
) -> Result<Json<SearchMemoryResponse>, ServerError> {
    let start = std::time::Instant::now();
    let (db, reranker, agent_presence) = {
        // Snapshot the Arcs we need before any await so we never hold the
        // read guard across the search call (LLM reranker or model load can
        // be slow; see AGENTS.md "Repository invariants").
        let s = state.read().await;
        let db = s.db.as_ref().ok_or(ServerError::DbNotInitialized)?.clone();
        let reranker = s.reranker.clone();
        (db, reranker, s.agent_presence.clone())
    };
    // Read before the search: a model that loads halfway did not help it.
    let words_only = !db.embedder_ready();
    let scope =
        crate::read_scope::effective_read_scope(&db, req.space.as_deref(), header_space.as_deref())
            .await?;

    let results = {
        if req.rerank {
            if reranker.is_none() {
                tracing::warn!(
                    "[search] rerank=true requested but no deep reranker wired (set WENLAN_RERANKER_MODE=full, or legacy WENLAN_RERANKER_ENABLED=1); falling back to plain hybrid search"
                );
            }
            db.search_memory_cross_rerank(
                &req.query,
                req.limit,
                req.memory_type.as_deref(),
                &scope,
                req.source_agent.as_deref(),
                reranker,
            )
            .await
            .map_err(|e| ServerError::SearchFailed(e.to_string()))?
        } else {
            db.search_memory(
                &req.query,
                req.limit,
                req.memory_type.as_deref(),
                &scope,
                req.source_agent.as_deref(),
                None,
                None,
                None,
            )
            .await
            .map_err(|e| ServerError::SearchFailed(e.to_string()))?
        }
    };

    // An AI tool reads only what is true now. A decision another decision
    // replaced stays visible but muted in the app; handed to an AI beside the
    // current one it gets taken as current (design v5 §4), so recall leaves it
    // out. Its words are still in the memory's history.
    let results = current_only(results);

    // Filter to memory rows ONLY before access_log + agent_activity. Page-channel
    // (PR-B) returns `source="page"` rows whose `source_id` (`page_*`) is NOT a
    // valid memory id; persisting those into `access_log` or `agent_activity`
    // breaks downstream analytics that resolve ids against the `memories` table
    // (e.g. /api/retrievals/recent). See 2026-05-28 adversarial review.
    let memory_source_ids: Vec<String> = results
        .iter()
        .filter(|r| r.source == "memory")
        .map(|r| r.source_id.clone())
        .collect();
    // Both logging calls use the `db` Arc snapshotted above, so no read guard is
    // held across these awaits (AGENTS.md: never hold a tokio RwLock guard
    // across .await).
    if let Err(e) = db.log_accesses(&memory_source_ids).await {
        tracing::warn!("Failed to log accesses: {}", e);
    }

    {
        // The header alone, as above: with none, the search is "unknown".
        let agent = extract_agent_name(&headers, None);
        let detail = format!("found {} results", results.len());
        if let Err(e) = db
            .log_agent_activity(
                &agent,
                "search",
                &memory_source_ids,
                Some(&req.query),
                &detail,
            )
            .await
        {
            tracing::warn!("Failed to log agent activity: {}", e);
        }
        // Mark the caller seen so the Connections list can tell a tool that
        // only reads from one that was never used. Throttled and off the
        // response path; this route never writes trust or memory counts.
        crate::agent_presence::note_agent_read(db.clone(), agent_presence, &agent);
        // When the caller names its AI session, list this lookup on the
        // session card. Same contract: off the response path, never fails it.
        crate::session_routes::note_session_read(
            db.clone(),
            &headers,
            wenlan_types::SessionReadKind::Recall,
            &req.query,
            wenlan_core::db::sessions::session_read_space(&scope),
        );
    }

    let took_ms = start.elapsed().as_secs_f64() * 1000.0;
    let (mut results, supplemental_pages) = partition_search_pages(results);
    db.mark_open_questions(&mut results)
        .await
        .map_err(|e| ServerError::SearchFailed(e.to_string()))?;

    // Additive page path: when the held RRF page-channel supplied nothing
    // (`supplemental_pages.is_none()` — the dedup guard that prevents
    // double-surfacing when the channel is on), surface gated distilled pages
    // through the SAME `supplemental_pages` wire field the MCP `recall` tool
    // already renders. Pages flow through the shared `select_visible_pages`
    // visibility gate (space-scope → effective-tier → rank/cap, confirmed weighted up).
    // Fail CLOSED: any lookup error leaves pages out (never surface ungated).
    let supplemental_pages = if supplemental_pages.is_some() || req.query == "recent context" {
        supplemental_pages
    } else {
        let db = {
            let s = state.read().await;
            s.db.clone()
        };
        match db {
            Some(db) => {
                let trust_level = caller_trust_level(&db, &headers).await;
                let raw = db
                    .search_pages_scoped(
                        &req.query,
                        wenlan_core::pages::PAGE_CANDIDATE_POOL,
                        None,
                        &scope,
                    )
                    .await
                    .unwrap_or_default();
                let ids: std::collections::HashSet<String> =
                    results.iter().map(|r| r.source_id.clone()).collect();
                let mut visible = db
                    .select_visible_pages_scoped(raw, &scope, &ids, &trust_level, 3)
                    .await;
                // UX-FIND-7: the pages built from the top memory hits fill
                // the slots real page hits left, through the same gate. A
                // real hit that scored too low to show may come back this
                // way. Any error means no extra pages.
                if visible.len() < 3 {
                    let shown: std::collections::HashSet<String> =
                        visible.iter().map(|page| page.id.clone()).collect();
                    let citing = pages_citing_top_memories(&db, &results, &scope, &shown).await;
                    let more = db
                        .select_visible_pages_scoped(
                            citing,
                            &scope,
                            &ids,
                            &trust_level,
                            3 - visible.len(),
                        )
                        .await;
                    visible.extend(more);
                }
                if visible.is_empty() {
                    None
                } else {
                    Some(
                        visible
                            .into_iter()
                            .map(wenlan_core::db::MemoryDB::search_result_from_page)
                            .collect(),
                    )
                }
            }
            None => None,
        }
    };

    // Both branches above land here, so the gate is total over the field. A
    // page-channel row is a `SearchResult` carrying the page's PROSE in
    // `content`, not a `Page`, so it rides on `Full` -- there is no entry form
    // for a search hit, and reducing one would leave a titled row with an empty
    // body. `source_id` is the page id (`search_result_from_page`, db.rs).
    let supplemental_pages = match supplemental_pages {
        Some(pages) => {
            let mut kept =
                wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, pages, |row| {
                    row.source_id.as_str()
                })
                .await
                .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
            wenlan_core::sentences::mark_hits_waiting(&db, &mut kept).await;
            // A hit on a note whose basis needs a look says so, in the same
            // shape `read_page` uses. Quiet notes carry nothing.
            let ids: Vec<String> = kept.iter().map(|row| row.source_id.clone()).collect();
            let mut basis_by_page = crate::page_basis_routes::non_ok_basis_by_citer(
                &db,
                &view.grant,
                &scope,
                &ids,
                true,
            )
            .await?;
            let mut code_basis_by_page =
                crate::code_basis_routes::non_ok_code_basis_by_page(&db, &ids).await?;
            let kept: Vec<_> = kept
                .into_iter()
                .map(|mut row| {
                    row.basis = basis_by_page.remove(&row.source_id).unwrap_or_default();
                    row.code_basis = code_basis_by_page
                        .remove(&row.source_id)
                        .unwrap_or_default();
                    row
                })
                .collect();
            (!kept.is_empty()).then_some(kept)
        }
        None => None,
    };

    // UX-FIND-5: the pages those hits link to come along, each cut to its
    // point, so no AI tool has to think of following the links itself. They
    // pass the same tier gate and grant filter as the hits.
    let linked_pages = match supplemental_pages.as_deref() {
        Some(hits) if req.query != "recent context" => {
            let hits: Vec<(String, String)> = hits
                .iter()
                .map(|row| (row.source_id.clone(), row.title.clone()))
                .collect();
            let trust_level = caller_trust_level(&db, &headers).await;
            let linked = db
                .linked_pages_for_hits(
                    &hits,
                    &scope,
                    &trust_level,
                    wenlan_core::pages::LINKED_PAGE_CAP,
                )
                .await;
            let kept =
                wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, linked, |page| {
                    page.id.as_str()
                })
                .await
                .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
            (!kept.is_empty()).then_some(kept)
        }
        _ => None,
    };

    // The notes this recall showed the AI tool, so the night can find them if
    // the conversation turns out to contradict a sentence in one. Only what the
    // caller was actually given (after the grant filter), so a note it never
    // saw is never a candidate. Same contract as the query line above. Only an
    // explicit recall counts: the "recent context" request an AI tool makes
    // when it starts a session is not the tool reading those notes.
    if let Some(pages) = supplemental_pages
        .as_deref()
        .filter(|_| req.query != "recent context")
    {
        for page in pages.iter().filter(|row| row.source == "page") {
            crate::session_routes::note_session_read(
                db.clone(),
                &headers,
                wenlan_types::SessionReadKind::RecallPage,
                &page.source_id,
                wenlan_core::db::sessions::session_read_space(&scope),
            );
        }
    }

    // A memory in no Space is stored under a reserved id. Handed out, an AI
    // tool passes it back as a Space name and its save is refused.
    let mut supplemental_pages = supplemental_pages;
    for hit in results
        .iter_mut()
        .chain(supplemental_pages.iter_mut().flatten())
    {
        hit.space
            .take_if(|space| space == wenlan_core::db::UNFILED_SPACE_ID);
    }

    // Only a successful response counts as having handed these points out.
    if headers
        .get("x-wenlan-recall-probe")
        .and_then(|v| v.to_str().ok())
        != Some("1")
    {
        record_served_points(&db, &headers, None, &memory_source_ids).await;
    }
    Ok(Json(SearchMemoryResponse {
        linked_pages,
        results,
        took_ms,
        supplemental_pages,
        words_only,
    }))
}

/// How many of the best memory hits bring the pages that cite them (UX-FIND-7).
const CITING_PAGE_MEMORY_HITS: usize = 3;

/// The pages citing the top memory rows of `results`, in `scope`, other than
/// those in `shown`, each at
/// [`PAGE_RELEVANCE_FLOOR`](wenlan_core::pages::PAGE_RELEVANCE_FLOOR) so the
/// page gate keeps them. The caller still runs them through the Space, tier
/// and grant gates; a lookup error adds nothing.
async fn pages_citing_top_memories(
    db: &wenlan_core::db::MemoryDB,
    results: &[wenlan_types::SearchResult],
    scope: &wenlan_core::read_scope::ReadScope,
    shown: &std::collections::HashSet<String>,
) -> Vec<wenlan_types::Page> {
    let memory_ids: Vec<String> = results
        .iter()
        .filter(|row| row.source == "memory")
        .take(CITING_PAGE_MEMORY_HITS)
        .map(|row| row.source_id.clone())
        .collect();
    let Ok(citing) = db
        .pages_citing_memories(&memory_ids, scope, wenlan_core::pages::PAGE_CANDIDATE_POOL)
        .await
    else {
        return Vec::new();
    };
    citing
        .into_iter()
        .filter(|page| !shown.contains(&page.id))
        .map(|mut page| {
            page.relevance_score = wenlan_core::pages::PAGE_RELEVANCE_FLOOR;
            page
        })
        .collect()
}

/// The caller's trust level: its `x-agent-name` header, else the AI tool its
/// session names, "unknown" when neither is a registered agent (fail closed, as
/// the page gate expects). The person's own lookup, as `wenlan recall` sends
/// it, reads every page (UX-FIND-7).
async fn caller_trust_level(db: &wenlan_core::db::MemoryDB, headers: &HeaderMap) -> String {
    let mut agent_name = extract_agent_name(headers, None);
    if agent_name == "unknown" {
        if let Some(session) = crate::session_routes::extract_session_ref(headers) {
            agent_name = session.tool;
        } else if caller_is_person(headers) && !headers.contains_key(wenlan_types::SESSION_HEADER) {
            return "full".to_string();
        }
    }
    if agent_name == "unknown" {
        return "unknown".to_string();
    }
    db.get_agent(&agent_name)
        .await
        .ok()
        .flatten()
        .map(|a| a.trust_level)
        .unwrap_or_else(|| "unknown".to_string())
}

/// A preference, tool problem or lesson is the person's to confirm: it then
/// reaches their tools as theirs (UX-CHAT-5), and an AI tool cannot say yes
/// for them.
async fn refuse_ai_confirming_working_memory(
    db: &wenlan_core::db::MemoryDB,
    headers: &HeaderMap,
    source_id: &str,
) -> Result<(), ServerError> {
    if caller_is_person(headers) {
        return Ok(());
    }
    let working = db
        .get_memory_detail(source_id)
        .await
        .ok()
        .flatten()
        .and_then(|memory| memory.memory_type)
        .is_some_and(|kind| {
            wenlan_core::conversation_intake::WorkingKind::from_memory_type(&kind).is_some()
        });
    if working {
        return Err(ServerError::Structured {
            status: axum::http::StatusCode::FORBIDDEN,
            body: serde_json::json!({
                "code": "confirm_needs_person",
                "error": "confirm_needs_person: only the person can confirm this: on its \
                          card in the Wenlan app, or in their own terminal with `wenlan \
                          memories confirm` and its id, typing yes. An AI tool cannot confirm \
                          a preference, tool problem or lesson for them.",
            }),
        });
    }
    Ok(())
}

/// After the move, a person's confirm of a preference also changes shared
/// rules, so it waits while a tool's rule file needs review.
fn preference_rule_ready() -> Result<(), ServerError> {
    crate::rulesync_routes::personal_rules::page_change_ready().map_err(|_| {
        ServerError::Conflict(
            "A tool's rule file needs review first. Review it in Rules, then confirm this \
             preference again."
                .into(),
        )
    })
}

fn preference_rule_failed(error: ServerError) -> ServerError {
    ServerError::Conflict(format!(
        "The preference was confirmed, but your rules did not change: {error}"
    ))
}

/// A held fact, just like a held preference, needs the person's own choice.
pub(crate) async fn refuse_ai_deciding_hold(
    db: &wenlan_core::db::MemoryDB,
    headers: &HeaderMap,
    id: &str,
) -> Result<(), ServerError> {
    if !caller_is_person(headers)
        && db
            .get_memory_detail(id)
            .await?
            .is_some_and(|m| m.on_hold.is_some())
    {
        return Err(ServerError::Structured {
            status: axum::http::StatusCode::FORBIDDEN,
            body: serde_json::json!({
                "code": "confirm_needs_person",
                "error": format!("confirm_needs_person: {}", wenlan_core::db::HELD_NEEDS_PERSON),
            }),
        });
    }
    Ok(())
}

/// Refuse a by-id write to a memory outside the Space this request is limited
/// to, as if the memory did not exist.
pub(crate) async fn refuse_memory_outside_space(
    state: &SharedState,
    headers: &HeaderMap,
    source_id: &str,
) -> Result<(), ServerError> {
    let Some(space) = crate::space_header::space_from_headers(headers)? else {
        return Ok(());
    };
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    crate::read_scope::require_in_scope(&db, Some(&space), source_id, "memory").await?;
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum ConfirmBody {
    Held(wenlan_types::requests::HeldMemoryAnswer),
    Waiting(wenlan_types::requests::WaitingMemoryYes),
    Confirm(ConfirmRequest),
}

pub async fn handle_confirm_memory(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: crate::rulesync_routes::personal_rules::ai_tool::Peer,
    Path(id): Path<String>,
    body: Option<Json<ConfirmBody>>,
) -> Result<Json<ConfirmResponse>, ServerError> {
    use wenlan_types::requests::{HeldMemoryChoice, UpdateMemoryRequest};
    refuse_memory_outside_space(&state, &headers, &id).await?;
    let answer = match body.map(|b| b.0) {
        Some(ConfirmBody::Held(answer)) => answer,
        Some(ConfirmBody::Waiting(yes)) => {
            return confirm_waiting_memory(state, headers, peer, id, yes).await;
        }
        Some(ConfirmBody::Confirm(req)) => {
            return confirm_memory(State(state), headers, Path(id), Some(Json(req))).await;
        }
        None => return confirm_memory(State(state), headers, Path(id), None).await,
    };
    crate::ai_memory_import::require_memory_answer(&headers, peer, answer.source)?;
    let db = state
        .read()
        .await
        .db
        .clone()
        .ok_or(ServerError::DbNotInitialized)?;
    let changed = || {
        ServerError::Conflict("This memory changed. Ask again to see the current versions.".into())
    };
    let memory = db.get_memory_detail(&id).await?.ok_or_else(changed)?;
    if memory.on_hold.as_deref() != Some(answer.shown_reason.as_str())
        || memory.content != answer.shown_content
        || memory.is_archived
        || memory.supersede_mode == "evicted"
        || db.memory_is_replaced(&id).await?
    {
        return Err(changed());
    }

    // The local host relayed the person's choice about this pair. Invoke
    // the same actions as the person's UI with only the data shown here.
    let person = person_headers();
    let updated = match answer.choice {
        HeldMemoryChoice::Keep => {
            return confirm_memory(State(state), person, Path(id), None).await
        }
        HeldMemoryChoice::Newer => {
            let note = wenlan_types::memory::tool_disagreement(&answer.shown_reason)
                .and_then(|(_, note)| note)
                .ok_or_else(changed)?;
            handle_update_memory(
                State(state),
                person,
                Path(id),
                Json(UpdateMemoryRequest {
                    content: Some(note.to_owned()),
                    expected_content: Some(answer.shown_content),
                    confirmed: Some(true),
                    memory_type: None,
                    space: None,
                }),
            )
            .await?
            .ok
        }
        HeldMemoryChoice::Neither => {
            handle_delete_memory(
                State(state),
                person,
                Path(id),
                axum::extract::Query(DeleteMemoryQuery::default()),
            )
            .await?
            .deleted
        }
    };
    Ok(Json(ConfirmResponse {
        confirmed: answer.choice == HeldMemoryChoice::Newer,
        updated,
        rule_plan: None,
    }))
}

/// What the person's own UI sends, for an answer their AI tool relayed.
pub(crate) fn person_headers() -> HeaderMap {
    let mut person = HeaderMap::new();
    person.insert(
        wenlan_types::requests::CALLER_HEADER,
        axum::http::HeaderValue::from_static(wenlan_types::requests::PERSON_CALLER_VALUE),
    );
    person
}

/// The person's yes in their AI tool's question box (UX-CHAT-33). It covers
/// only the text the box showed.
async fn confirm_waiting_memory(
    state: SharedState,
    headers: HeaderMap,
    peer: crate::rulesync_routes::personal_rules::ai_tool::Peer,
    id: String,
    yes: wenlan_types::requests::WaitingMemoryYes,
) -> Result<Json<ConfirmResponse>, ServerError> {
    crate::ai_memory_import::require_memory_answer(&headers, peer, yes.source)?;
    confirm_memory_as(state, person_headers(), id, true, Some(&yes)).await
}

/// Whether the memory still waits for the yes the box asked for.
fn still_waits(
    memory: &wenlan_types::memory::MemoryItem,
    yes: &wenlan_types::requests::WaitingMemoryYes,
) -> bool {
    as_shown(memory, yes)
        && !memory.confirmed
        && memory.on_hold.is_none()
        && !memory.is_archived
        && memory.supersede_mode != "evicted"
}

/// Whether the memory is still what the box showed the person.
pub(crate) fn as_shown(
    memory: &wenlan_types::memory::MemoryItem,
    yes: &wenlan_types::requests::WaitingMemoryYes,
) -> bool {
    memory.content == yes.shown_content
        && memory.space == yes.shown_space
        && memory.memory_type == yes.shown_type
}

/// POST /api/memory/confirm/{source_id}
pub(crate) async fn confirm_memory(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    Path(source_id): Path<String>,
    body: Option<Json<ConfirmRequest>>,
) -> Result<Json<ConfirmResponse>, ServerError> {
    let confirmed = body.map(|b| b.confirmed).unwrap_or(true);
    confirm_memory_as(state, headers, source_id, confirmed, None).await
}

/// `boxed`: what a yes in the AI tool's question box was said to.
async fn confirm_memory_as(
    state: SharedState,
    headers: HeaderMap,
    source_id: String,
    confirmed: bool,
    boxed: Option<&wenlan_types::requests::WaitingMemoryYes>,
) -> Result<Json<ConfirmResponse>, ServerError> {
    // Snapshot the DB Arc so the read guard is not held across the awaits below
    // (AGENTS.md: never hold a tokio RwLock guard across .await).
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    // Unconfirming a held memory decides it as much as confirming does.
    refuse_ai_deciding_hold(&db, &headers, &source_id).await?;
    let preference = crate::skill_grow::is_person_preference(&db, &source_id).await;
    let moved = preference && crate::rulesync_routes::personal_rules::page_rules_merged()?;
    refuse_ai_confirming_working_memory(&db, &headers, &source_id).await?;
    if moved && confirmed {
        // Refuse before the memory changes when shared rules cannot follow.
        preference_rule_ready()?;
    }
    let updated = match boxed {
        Some(yes) => {
            db.confirm_memory_if(&source_id, |memory| still_waits(memory, yes))
                .await
        }
        None => {
            let stability = if confirmed { "confirmed" } else { "new" };
            db.set_stability(&source_id, stability).await
        }
    }
    // A refused chat turn is a 409 Conflict, not a daemon fault.
    .map_err(ServerError::from)?;
    if !updated {
        return Err(match boxed {
            Some(_) if db.memory_is_replaced(&source_id).await? => {
                ServerError::Conflict(wenlan_types::requests::WAITING_MEMORY_REPLACED.into())
            }
            Some(_) => ServerError::Conflict(wenlan_types::requests::WAITING_MEMORY_CHANGED.into()),
            None => ServerError::NotFound(format!("memory {}", source_id)),
        });
    }
    if confirmed && caller_is_person(&headers) {
        db.release_hold(&source_id)
            .await
            .map_err(ServerError::from)?;
    }
    // A preference with no Space follows the personal-rule move. A confirmed
    // preference in a bound Space proposes a project rule independently.
    let mut rule_plan = None;
    if confirmed && (moved || caller_is_person(&headers)) {
        rule_plan = crate::skill_grow::preference_rule_on_confirm(
            &db,
            preference_page_root(&state).await.as_deref(),
            &headers,
            &source_id,
            boxed,
        )
        .await
        .map_err(preference_rule_failed)?;
    }
    if preference {
        crate::skill_grow::rules_may_have_changed(&state).await;
    }
    Ok(Json(ConfirmResponse {
        confirmed,
        updated,
        // Only the box's reply says that the rule still waits.
        rule_plan: rule_plan.filter(|_| boxed.is_some()),
    }))
}

/// POST /api/memory/list
pub async fn handle_list_memories(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    headers: HeaderMap,
    Json(req): Json<ListMemoriesRequest>,
) -> Result<Json<ListMemoriesResponse>, ServerError> {
    if req.noted_by.is_some() || req.project.is_some() || req.topic.is_some() {
        crate::memory_detail_routes::require_person(&headers)?;
    }
    if req.topic.is_some() && req.project.is_none() {
        return Err(ServerError::ValidationError(
            "A topic is inside a project; name the project too".into(),
        ));
    }
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    }; // guard dropped here
    let scope =
        crate::read_scope::effective_read_scope(&db, req.space.as_deref(), header_space.as_deref())
            .await?;
    let ids = if let Some(filter) = &req.noted_by {
        let rows = db
            .ai_memory_ledger()
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
        let sources = wenlan_core::db::ai_memory_import::ai_memory_sources(&rows);
        Some(
            sources
                .into_iter()
                .filter_map(|(id, tools)| {
                    let matches = match filter {
                        wenlan_types::requests::NotedBy::Several => tools.len() >= 2,
                        wenlan_types::requests::NotedBy::Only(tool) => {
                            tools.len() == 1 && tools.contains(tool)
                        }
                    };
                    matches.then_some(id)
                })
                .collect::<Vec<_>>(),
        )
    } else {
        None
    };
    let limit = if req.project.is_some() {
        i64::MAX as usize
    } else {
        req.limit
    };
    let mut memories = db
        .list_filtered_held_scoped(
            Some("memory"),
            req.memory_type.as_deref(),
            &scope,
            req.confirmed,
            req.held,
            ids.as_deref(),
            limit,
        )
        .await
        .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
    let (mut folders_unread, mut held_folders) = (false, Vec::new());
    if let Some(project) = &req.project {
        let rows = db
            .ai_memory_ledger()
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
        let of = crate::memory_detail_routes::memory_projects(&db, rows).await?;
        folders_unread = !of.looked;
        held_folders = of.held_folders().to_vec();
        let homes = match req.topic {
            Some(_) => db.memory_topic_homes().await?.remove(project),
            None => None,
        };
        memories.retain(|item| {
            // Old recaps are in no project's count, so not in its list.
            !crate::memory_detail_routes::is_old_recap(&item.source_id)
                && of
                    .of(&item.source_id, item.space.as_deref())
                    .contains_key(project)
                && req.topic.as_ref().is_none_or(|topic| {
                    homes.as_ref().is_some_and(|homes| {
                        crate::memory_topics::topic_of(homes, &item.source_id) == *topic
                    })
                })
        });
        memories.truncate(req.limit);
    }
    Ok(Json(ListMemoriesResponse {
        memories,
        folders_unread,
        held_folders,
    }))
}

/// `?permanent=true` on `DELETE /api/memory/delete/{source_id}`.
#[derive(Debug, Default, Deserialize)]
pub struct DeleteMemoryQuery {
    #[serde(default)]
    pub permanent: bool,
}

/// DELETE /api/memory/delete/{source_id}
///
/// Forgets the memory: it leaves search, lists and pages, and
/// `POST /api/memory/restore/{source_id}` brings it back. `?permanent=true`
/// destroys it instead; only the person, in the app, may ask for that.
///
/// A request with no agent name is treated as an AI tool's, so a memory read
/// from the person's vault note is refused to it as to any named tool.
pub async fn handle_delete_memory(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    Path(source_id): Path<String>,
    axum::extract::Query(query): axum::extract::Query<DeleteMemoryQuery>,
) -> Result<Json<ForgetMemoryResponse>, ServerError> {
    let is_person = caller_is_person(&headers);
    crate::note_routes::refuse_change_to_note(is_person, &source_id)?;
    refuse_memory_outside_space(&state, &headers, &source_id).await?;
    if query.permanent && !is_person {
        tracing::warn!(
            source_id = %source_id,
            agent = %extract_agent_name(&headers, None),
            "refused permanent delete of a memory: only the person may"
        );
        return Err(ServerError::Structured {
            status: axum::http::StatusCode::FORBIDDEN,
            body: serde_json::json!({
                "code": "permanent_delete_needs_person",
                "error": "permanent_delete_needs_person: only the person, in the app, can \
                          destroy a memory; a plain delete forgets it, which can be undone",
            }),
        });
    }
    // Snapshot Arc<MemoryDB> + resolve agent name from the RwLock guard,
    // then drop the guard BEFORE any `.await` calls. Follows the pattern
    // established in `handle_store_memory` (see AGENTS.md "Repository
    // invariants": "Never hold a `tokio::sync::RwLock` guard across `.await`.")
    let (db, agent) = {
        let s = state.read().await;
        let db = s.db.clone().ok_or(ServerError::DbNotInitialized)?;
        let agent = if is_person {
            "person".to_string()
        } else {
            extract_agent_name(&headers, None)
        };
        (db, agent)
    }; // guard dropped here — writers may proceed

    refuse_ai_deciding_hold(&db, &headers, &source_id).await?;
    let preference = crate::skill_grow::is_person_preference(&db, &source_id).await;

    if !query.permanent {
        // The history names what was forgotten, which can be brought back.
        let title = db
            .get_memory_detail(&source_id)
            .await
            .ok()
            .flatten()
            .map(|m| m.title)
            .filter(|t| !t.is_empty());
        let detail = match title {
            Some(title) => format!("forgot \"{title}\""),
            None => "forgot a memory".to_string(),
        };
        let outcome = db
            .forget_memory_by_caller(&source_id, &agent, &detail, is_person)
            .await
            .map_err(|e| match e {
                wenlan_core::error::WenlanError::Conflict(ref message)
                    if message == wenlan_core::db::HELD_NEEDS_PERSON =>
                {
                    ServerError::Structured {
                        status: axum::http::StatusCode::FORBIDDEN,
                        body: serde_json::json!({"code": "confirm_needs_person", "error": format!("confirm_needs_person: {}", wenlan_core::db::HELD_NEEDS_PERSON)}),
                    }
                }
                other => ServerError::from(other),
            })?;
        let found = outcome != wenlan_core::db::ForgetOutcome::NotFound;
        let forgotten_version = if outcome == wenlan_core::db::ForgetOutcome::Forgotten {
            db.forgotten_version(&source_id)
                .await
                .map_err(ServerError::from)?
        } else {
            None
        };
        if preference {
            crate::skill_grow::rules_may_have_changed(&state).await;
        }
        return Ok(Json(ForgetMemoryResponse {
            deleted: found,
            restorable: found,
            forgotten_version,
        }));
    }

    db.delete_memory_permanently(&source_id)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    tracing::info!(source_id = %source_id, agent = %agent, "deleted a memory permanently");
    if preference {
        crate::skill_grow::rules_may_have_changed(&state).await;
    }
    let ids = vec![source_id.clone()];
    if let Err(e) = db
        // No title: a short memory's title is its whole text.
        .log_agent_activity(&agent, "forget", &ids, None, "destroyed a memory")
        .await
    {
        tracing::warn!("Failed to log agent forget activity: {}", e);
    }

    Ok(Json(ForgetMemoryResponse {
        deleted: true,
        restorable: false,
        forgotten_version: None,
    }))
}

/// `?forgotten_version=N` on `POST /api/memory/restore/{source_id}`.
#[derive(Debug, Default, Deserialize)]
pub struct RestoreMemoryQuery {
    #[serde(default)]
    pub forgotten_version: Option<i64>,
}

/// POST /api/memory/restore/{source_id}
///
/// `?forgotten_version=N` takes back only that forgetting: 409 when the
/// memory was forgotten again since.
///
/// Brings back a memory a delete forgot. A memory destroyed with
/// `?permanent=true` is gone and answers `restored: false`.
pub async fn handle_restore_memory(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    Path(source_id): Path<String>,
    axum::extract::Query(query): axum::extract::Query<RestoreMemoryQuery>,
) -> Result<Json<RestoreMemoryResponse>, ServerError> {
    refuse_memory_outside_space(&state, &headers, &source_id).await?;
    let (db, agent) = {
        let s = state.read().await;
        let db = s.db.clone().ok_or(ServerError::DbNotInitialized)?;
        let agent = if caller_is_person(&headers) {
            "person".to_string()
        } else {
            extract_agent_name(&headers, None)
        };
        (db, agent)
    };
    let restored = db
        .undo_forgetting(&source_id, &agent, query.forgotten_version)
        .await
        .map_err(|e| match e {
            wenlan_core::error::WenlanError::Conflict(message) => ServerError::Conflict(message),
            other => ServerError::Internal(other.to_string()),
        })?;
    if restored && crate::skill_grow::is_person_preference(&db, &source_id).await {
        crate::skill_grow::rules_may_have_changed(&state).await;
    }
    Ok(Json(RestoreMemoryResponse { restored }))
}

#[derive(Debug, Serialize)]
pub struct MemoryStatsResponse {
    pub stats: wenlan_core::db::MemoryStats,
}

pub async fn handle_get_memory_stats(
    State(state): State<Arc<RwLock<ServerState>>>,
) -> Result<Json<MemoryStatsResponse>, ServerError> {
    // Snapshot the DB Arc so the read guard is not held across the awaits below
    // (AGENTS.md: never hold a tokio RwLock guard across .await).
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let stats = db
        .get_memory_stats()
        .await
        .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
    Ok(Json(MemoryStatsResponse { stats }))
}

/// GET /api/home-stats
///
/// Aggregate metrics for the homepage dashboard. Combines distillation
/// counts, today/week access_log stats, and the top-N most retrieved
/// memories into a single `HomeStats` payload.
pub async fn handle_get_home_stats(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
) -> Result<Json<wenlan_types::HomeStats>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let stats = db
        .get_home_stats_scoped(&scope)
        .await
        .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
    Ok(Json(stats))
}

// ===== Reclassify Handler =====

#[derive(Debug, Deserialize)]
pub struct ReclassifyMemoryRequest {
    pub memory_type: String,
}

#[derive(Debug, Serialize)]
pub struct ReclassifyMemoryResponse {
    pub source_id: String,
    pub memory_type: String,
}

pub async fn handle_reclassify_memory(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    Path(source_id): Path<String>,
    Json(req): Json<ReclassifyMemoryRequest>,
) -> Result<Json<ReclassifyMemoryResponse>, ServerError> {
    refuse_memory_outside_space(&state, &headers, &source_id).await?;
    let parsed: MemoryType = req
        .memory_type
        .parse()
        .map_err(ServerError::ValidationError)?;
    let mt = parsed.to_string();

    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    match wenlan_core::post_write::update_memory(
        &db,
        &source_id,
        wenlan_core::post_write::MemoryUpdate {
            content: None,
            expected_content: None,
            space: None,
            confirm: false,
            memory_type: Some(&mt),
        },
    )
    .await
    {
        Ok(()) | Err(wenlan_core::WenlanError::NotFound(_)) => {}
        Err(error) => return Err(ServerError::from(error)),
    }

    Ok(Json(ReclassifyMemoryResponse {
        source_id,
        memory_type: mt,
    }))
}

// ===== Pending Revision Endpoints =====

/// The refusal an AI tool gets when it tries to accept a card.
pub(crate) const CARD_NEEDS_THE_PERSON: &str =
    "card_needs_the_person: only the person can accept a card. Ask them to accept it in the \
     Wenlan app; you may still propose changes or dismiss a card";

/// Accepting a card (a pending revision, or a review proposal) is the
/// person's decision, made in the Wenlan app. An AI tool proposes; it never
/// accepts. Every request that is not [`caller_is_person`] is refused.
pub(crate) fn require_person_to_accept(headers: &HeaderMap) -> Result<(), ServerError> {
    if !caller_is_person(headers) {
        return Err(ServerError::ValidationError(CARD_NEEDS_THE_PERSON.into()));
    }
    Ok(())
}

#[cfg(test)]
mod caller_is_person_tests {
    use super::{caller_is_person, require_person_to_accept, CARD_NEEDS_THE_PERSON};
    use axum::http::{HeaderMap, HeaderValue};
    use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE};

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, HeaderValue::from_static(value));
        }
        map
    }

    /// UX-WHO-2: only the person accepts a card. The marker alone (or with an
    /// empty agent name) is the person; any agent name, a missing marker, or
    /// another marker value is an AI tool and is refused.
    #[test]
    fn ux_who_2_only_the_marked_request_with_no_agent_name_is_the_person() {
        for person in [
            headers(&[(CALLER_HEADER, PERSON_CALLER_VALUE)]),
            headers(&[(CALLER_HEADER, PERSON_CALLER_VALUE), ("x-agent-name", " ")]),
        ] {
            assert!(caller_is_person(&person), "{person:?}");
            assert!(require_person_to_accept(&person).is_ok());
        }
        for ai in [
            headers(&[]),
            headers(&[("x-agent-name", "claude-code")]),
            headers(&[
                (CALLER_HEADER, PERSON_CALLER_VALUE),
                ("x-agent-name", "claude-code"),
            ]),
            headers(&[(CALLER_HEADER, "agent")]),
        ] {
            assert!(!caller_is_person(&ai), "{ai:?}");
            let refusal = require_person_to_accept(&ai).unwrap_err().to_string();
            assert!(refusal.contains(CARD_NEEDS_THE_PERSON), "{refusal}");
        }
    }
}

pub async fn handle_accept_revision(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<wenlan_types::RevisionAcceptResponse>, ServerError> {
    require_person_to_accept(&headers)?;
    let db = {
        let s = state.read().await;
        s.db.as_ref().ok_or(ServerError::DbNotInitialized)?.clone()
    };
    // Only the person gets here, so the accept is recorded as theirs.
    let agent = "human".to_string();
    let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();
    let rule_edit = if crate::rulesync_routes::personal_rules::page_rules_merged()? {
        if let Some(card) = db
            .open_page_cards()
            .await?
            .into_iter()
            .find(|card| card.card_id == id)
        {
            let edit = crate::skill_grow::page_rules::PageEdit::begin(
                &db,
                Some(&knowledge_path),
                &card.page_id,
                &headers,
            )
            .await?;
            edit.map(|edit| (edit, card.page_id))
        } else {
            None
        }
    } else {
        None
    };
    // Legacy callers send either no body or an empty JSON object. Every other
    // payload must pass the complete, strict typed edit request parser below.
    let ordinary_acceptance = if body.is_empty() {
        true
    } else {
        let object: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&body)
            .map_err(|error| {
                ServerError::ValidationError(format!("invalid revision edit: {error}"))
            })?;
        object.is_empty()
    };
    let mut result = if ordinary_acceptance {
        wenlan_core::post_write::accept_pending_revision_with_knowledge_path(
            &db,
            &id,
            &agent,
            Some(knowledge_path.as_path()),
        )
        .await?
    } else {
        let edit: wenlan_types::requests::RevisionAcceptEditRequest = serde_json::from_slice(&body)
            .map_err(|error| {
                ServerError::ValidationError(format!("invalid revision edit: {error}"))
            })?;
        wenlan_core::post_write::accept_pending_revision_edited_with_knowledge_path(
            &db,
            &id,
            &agent,
            Some(knowledge_path.as_path()),
            &edit,
        )
        .await?
    };
    if result.wrote {
        if let Some((edit, page)) = rule_edit {
            // The tools this rule change left as they are (UX-SKILL-39).
            result.skipped_tools = edit
                .finish(&db, Some(&knowledge_path), &page, &headers)
                .await?;
        }
    }
    // The accepted text may be on a rules page (UX-SKILL-10).
    crate::skill_grow::rules_may_have_changed(&state).await;
    Ok(Json(result))
}

/// Whom Activity names for a dismissed card: the person, or the AI tool.
fn who_dismissed(headers: &HeaderMap) -> String {
    if caller_is_person(headers) {
        "human".to_string()
    } else {
        extract_agent_name(headers, None)
    }
}

pub async fn handle_dismiss_revision(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<wenlan_types::RevisionDismissResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.as_ref().ok_or(ServerError::DbNotInitialized)?.clone()
    };
    let agent = who_dismissed(&headers);
    // A caller limited to one Space dismisses only a revision its own
    // pending-revisions list shows.
    let header_space = crate::space_header::space_from_headers(&headers)?;
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let id = if scope == wenlan_core::read_scope::ReadScope::Global {
        id
    } else {
        db.list_pending_revisions_scoped(i64::MAX as usize, &scope)
            .await?
            .into_iter()
            .find(|item| item.revision_source_id == id || item.target_source_id == id)
            .map(|item| item.revision_source_id)
            .ok_or_else(|| ServerError::NotFound(format!("No pending revision for {id}")))?
    };
    let result = wenlan_core::post_write::dismiss_pending_revision(&db, &id, &agent).await?;
    Ok(Json(result))
}

/// POST /api/memory/contradiction/{source_id}/dismiss
///
/// Marks all awaiting-review contradiction flags for this memory as dismissed.
/// Returns 200 OK whether or not any rows were matched (idempotent).
pub async fn handle_dismiss_contradiction(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: axum::http::HeaderMap,
    Path(source_id): Path<String>,
) -> Result<Json<wenlan_types::ContradictionDismissResponse>, ServerError> {
    refuse_memory_outside_space(&state, &headers, &source_id).await?;
    let db = {
        let s = state.read().await;
        s.db.as_ref().ok_or(ServerError::DbNotInitialized)?.clone()
    };
    let agent = who_dismissed(&headers);
    let result = wenlan_core::post_write::dismiss_contradiction(&db, &source_id, &agent).await?;
    Ok(Json(result))
}

// ===== Enrichment Status =====

/// GET /api/memory/{source_id}/enrichment-status
///
/// Returns the enrichment step history and summary for a given memory.
pub async fn handle_get_enrichment_status(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Path(source_id): Path<String>,
) -> Result<Json<wenlan_types::EnrichmentStatusResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let status = db
        .get_enrichment_status_scoped(&source_id, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(|| ServerError::NotFound("memory not found".to_string()))?;
    Ok(Json(status))
}

// ===== Helpers =====

/// Is this request the person's own, made with their gesture in the app?
///
/// Only when it carries the app's marker
/// ([`wenlan_types::requests::CALLER_HEADER`] set to
/// [`wenlan_types::requests::PERSON_CALLER_VALUE`]) and no agent name. Every
/// other request, named or not, is treated as an AI tool's: most unnamed
/// requests come from tools that did not say who they are, not from the
/// person.
///
/// The marker reaches a handler only next to the right person key:
/// `crate::person_key::gate` takes it off every other request before
/// routing, so a request that writes the marker without the key is read
/// here as unnamed.
pub(crate) fn caller_is_person(headers: &HeaderMap) -> bool {
    let marked = headers
        .get(wenlan_types::requests::CALLER_HEADER)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim() == wenlan_types::requests::PERSON_CALLER_VALUE);
    // Any agent name, even a literal "unknown", makes the caller an AI tool.
    let named = headers
        .get("x-agent-name")
        .is_some_and(|v| v.to_str().map_or(true, |s| !s.trim().is_empty()));
    marked && !named
}

/// Resolve the caller's agent name.
///
/// **Single source of truth: the `x-agent-name` HTTP header.** This used to have
/// three channels (header + body `source_agent` + "most-recent-agent-in-last-5-min"
/// heuristic), which produced the same attribution-inconsistency class of bug
/// documented in mem0 issues #3218 / #3998. See the research doc at
/// `docs/superpowers/research/` for the full rationale.
///
/// The `source_agent` parameter is still accepted for backwards compatibility
/// with callers that pass it via request body, but it's **deprecated** — a
/// warning is logged each time it's used without a matching header, so we can
/// remove it cleanly in a follow-up.
///
/// Unknown callers become `"unknown"` (which the frontend filter hides from the
/// user-facing dropdown). Honest-unknown beats guessing.
/// The On-demand store hint, worded for the caller's own tool: Claude Code
/// calls the plugin with `/wenlan`, Codex with `$wenlan`, and a tool without
/// the plugin is told what to ask for in plain words.
fn on_demand_store_hint(agent: &str) -> String {
    let family = |key: &str| agent == key || agent.starts_with(&format!("{key}-"));
    let next = if family("codex") {
        "run $wenlan steep to write pages from it"
    } else if family("claude-code") {
        "run /wenlan steep to write pages from it"
    } else {
        "ask Wenlan to write pages from it when you want them"
    };
    format!("Stored. Recall is available now; steeping is On demand, so {next}.")
}

pub(crate) async fn record_served_points(
    db: &wenlan_core::db::MemoryDB,
    headers: &HeaderMap,
    body_session: Option<&str>,
    ids: &[String],
) {
    let fallback_agent = extract_agent_name(headers, None);
    let session = body_session
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| wenlan_types::SessionRef::parse(s).ok())
        .or_else(|| crate::session_routes::extract_session_ref(headers));
    let agent = session
        .as_ref()
        .map(|s| s.tool.clone())
        .unwrap_or(fallback_agent);
    // A teammate's tool (`tool@team.member`) is not this computer's tool, so
    // serving it says nothing about this computer's notes.
    if agent.contains("@team.") {
        return;
    }
    let tool = agent.split('@').next().unwrap_or(&agent);
    let normalized = match tool.to_ascii_lowercase().as_str() {
        "claude code" | "claude_code" | "claude-code" => "claude-code",
        "codex" | "codex-cli" | "codex-mcp-client" => "codex",
        _ => tool,
    };
    let session_name = session
        .as_ref()
        .map(|s| format!("{}:{}", s.tool, s.external_id));
    if let Err(e) = db
        .record_served(
            ids,
            normalized,
            session_name.as_deref(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await
    {
        tracing::warn!("Failed to record served points: {}", e);
    }
}

pub(crate) fn extract_agent_name(
    headers: &HeaderMap,
    deprecated_body_agent: Option<&str>,
) -> String {
    if let Some(agent) = crate::agent_presence::agent_name_header(headers)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return agent.to_string();
    }
    if let Some(agent) = deprecated_body_agent
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        tracing::warn!(
            "[agent-attribution] body `source_agent={}` used without x-agent-name header — \
             deprecated, please send the `x-agent-name` HTTP header instead",
            agent
        );
        return agent.to_string();
    }
    "unknown".to_string()
}

// ===== Nurture Cards =====

#[derive(Debug, Deserialize)]
pub struct NurtureCardsQuery {
    #[serde(default = "default_nurture_limit")]
    pub limit: usize,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
}

fn default_nurture_limit() -> usize {
    3
}

#[derive(Debug, Serialize)]
pub struct NurtureCardsResponse {
    pub cards: Vec<wenlan_core::db::MemoryItem>,
}

pub async fn handle_get_nurture_cards(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    axum::extract::Query(query): axum::extract::Query<NurtureCardsQuery>,
) -> Result<Json<NurtureCardsResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(
        &db,
        query.space.as_deref(),
        header_space.as_deref(),
    )
    .await?;
    let cards = db
        .get_nurture_cards_scoped(query.limit, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(NurtureCardsResponse { cards }))
}

/// GET /api/memory/rejections
pub async fn handle_get_rejections(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> Result<Json<Vec<wenlan_core::db::RejectionRecord>>, ServerError> {
    let limit: usize = params
        .get("limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(50)
        .min(500);
    let reason_owned = params.get("reason").cloned();

    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let records = db
        .get_rejections(limit, reason_owned.as_deref(), &scope)
        .await?;
    Ok(Json(records))
}

// =====================================================================
// Batch 5 — Version and memory updates
// =====================================================================

/// GET /api/memory/{id}/versions
pub async fn handle_get_version_chain(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Path(id): Path<String>,
) -> Result<Json<wenlan_types::responses::VersionChainResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let versions = db
        .get_version_chain_scoped(&id, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(|| ServerError::NotFound("memory not found".to_string()))?;
    Ok(Json(wenlan_types::responses::VersionChainResponse {
        versions,
    }))
}

/// PUT /api/memory/{id}/update
pub async fn handle_update_memory(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<wenlan_types::requests::UpdateMemoryRequest>,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    refuse_memory_outside_space(&state, &headers, &id).await?;
    crate::note_routes::refuse_ai_change_to_note(&headers, &id)?;
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    // An AI tool changes nothing on a held memory, not its words either:
    // the person chooses between the two versions as they stand.
    refuse_ai_deciding_hold(&db, &headers, &id).await?;
    // New words here leave no copy of the old ones, so they are the person's
    // (UX-WHO-17). An AI tool saves a memory that replaces this one instead.
    if req.content.is_some() {
        crate::who_may::only_the_person(&headers)?;
    }
    if req.confirmed == Some(true) {
        refuse_ai_confirming_working_memory(&db, &headers, &id).await?;
    }
    let preference_before = crate::skill_grow::is_person_preference(&db, &id).await;
    let newly_confirmed = req.confirmed == Some(true)
        && db
            .get_memory_detail(&id)
            .await
            .ok()
            .flatten()
            .is_some_and(|memory| !memory.confirmed);
    if newly_confirmed
        && preference_before
        && crate::rulesync_routes::personal_rules::page_rules_merged()?
    {
        preference_rule_ready()?;
    }

    let memory_type = req
        .memory_type
        .as_deref()
        .map(MemoryType::from_str)
        .transpose()
        .map_err(ServerError::BadRequest)?
        .map(|memory_type| memory_type.to_string());
    wenlan_core::post_write::update_memory(
        &db,
        &id,
        wenlan_core::post_write::MemoryUpdate {
            content: req.content.as_deref(),
            expected_content: req.expected_content.as_deref(),
            space: req.space.as_deref().map(Some),
            confirm: req.confirmed == Some(true),
            memory_type: memory_type.as_deref(),
        },
    )
    .await
    .map_err(ServerError::from)?;
    // The person's own correction or yes settles a hold (UX-MEM-7); an AI
    // tool's edit never does.
    if caller_is_person(&headers)
        && (req.content.is_some() || req.confirmed == Some(true))
        && db.release_hold(&id).await?
    {
        if let Some(content) = &req.content {
            db.update_title(
                &id,
                &truncate_for_title(&wenlan_core::privacy::redact_pii(content)),
            )
            .await?;
        }
    }
    let preference_after = crate::skill_grow::is_person_preference(&db, &id).await;
    if newly_confirmed && (preference_after || caller_is_person(&headers)) {
        crate::skill_grow::preference_rule_on_confirm(
            &db,
            preference_page_root(&state).await.as_deref(),
            &headers,
            &id,
            None,
        )
        .await
        .map_err(preference_rule_failed)?;
    }
    if preference_before || preference_after {
        crate::skill_grow::rules_may_have_changed(&state).await;
    }
    Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }))
}

#[cfg(test)]
mod update_memory_endpoint_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;
    use wenlan_types::sources::RawDocument;

    use crate::state::ServerState;

    #[tokio::test]
    async fn reclassify_keeps_response_shape_and_uses_canonical_update() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        db.upsert_documents(vec![RawDocument {
            source: "memory".to_string(),
            source_id: "reclassify-canonical".to_string(),
            title: "Reclassify".to_string(),
            content: "This memory changes type through the canonical boundary.".to_string(),
            memory_type: Some("fact".to_string()),
            ..Default::default()
        }])
        .await
        .unwrap();
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        }));

        let response = crate::router::build_router(state)
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/reclassify/reclassify-canonical")
                    .header("Content-Type", "application/json")
                    .body(Body::from(r#"{"memory_type":"decision"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            db.get_memory_detail("reclassify-canonical")
                .await
                .unwrap()
                .unwrap()
                .memory_type
                .as_deref(),
            Some("decision")
        );
    }

    #[tokio::test]
    async fn invalid_memory_type_rejects_the_whole_update_before_mutation() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        db.upsert_documents(vec![RawDocument {
            source: "memory".to_string(),
            source_id: "invalid-update".to_string(),
            title: "Original".to_string(),
            content: "Original content must remain unchanged.".to_string(),
            memory_type: Some("fact".to_string()),
            space: Some("work".to_string()),
            confirmed: Some(false),
            ..Default::default()
        }])
        .await
        .unwrap();

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        }));
        let response = crate::router::build_router(state)
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/memory/invalid-update/update")
                    .header(
                        wenlan_types::requests::CALLER_HEADER,
                        wenlan_types::requests::PERSON_CALLER_VALUE,
                    )
                    .header(
                        wenlan_types::requests::PERSON_KEY_HEADER,
                        crate::person_key::test_key(),
                    )
                    .header("Content-Type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "content": "Partially applied content must never persist.",
                            "confirmed": true,
                            "memory_type": "not-a-memory-type"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let memory = db
            .get_memory_detail("invalid-update")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(memory.content, "Original content must remain unchanged.");
        assert_eq!(memory.memory_type.as_deref(), Some("fact"));
        assert!(!memory.confirmed);
    }

    #[tokio::test]
    async fn stale_expected_content_rejects_the_whole_update() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        db.upsert_documents(vec![RawDocument {
            source: "memory".to_string(),
            source_id: "stale-expected-content".to_string(),
            title: "Original".to_string(),
            content: "Current canonical content must remain authoritative.".to_string(),
            memory_type: Some("fact".to_string()),
            confirmed: Some(false),
            ..Default::default()
        }])
        .await
        .unwrap();
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        }));

        let response = crate::router::build_router(state)
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/memory/stale-expected-content/update")
                    .header(
                        wenlan_types::requests::CALLER_HEADER,
                        wenlan_types::requests::PERSON_CALLER_VALUE,
                    )
                    .header(
                        wenlan_types::requests::PERSON_KEY_HEADER,
                        crate::person_key::test_key(),
                    )
                    .header("Content-Type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "content": "The stale editor draft must not persist.",
                            "expected_content": "Old editor baseline.",
                            "confirmed": true,
                            "memory_type": "decision"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::CONFLICT);
        let memory = db
            .get_memory_detail("stale-expected-content")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            memory.content,
            "Current canonical content must remain authoritative."
        );
        assert_eq!(memory.memory_type.as_deref(), Some("fact"));
        assert!(!memory.confirmed);
    }

    #[tokio::test]
    async fn update_memory_without_expected_content_remains_compatible() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        db.upsert_documents(vec![RawDocument {
            source: "memory".to_string(),
            source_id: "legacy-update-memory".to_string(),
            title: "Legacy update".to_string(),
            content: "Original content from a legacy caller.".to_string(),
            ..Default::default()
        }])
        .await
        .unwrap();
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        }));

        let router = crate::router::build_router(state);
        let edit = |person: bool| {
            let mut request = Request::builder()
                .method("PUT")
                .uri("/api/memory/legacy-update-memory/update")
                .header("Content-Type", "application/json");
            if person {
                request = request
                    .header(
                        wenlan_types::requests::CALLER_HEADER,
                        wenlan_types::requests::PERSON_CALLER_VALUE,
                    )
                    .header(
                        wenlan_types::requests::PERSON_KEY_HEADER,
                        crate::person_key::test_key(),
                    );
            }
            let body = Body::from(r#"{"content":"An edit with no expected words."}"#);
            router.clone().oneshot(request.body(body).unwrap())
        };
        let words = || async {
            let memory = db.get_memory_detail("legacy-update-memory").await.unwrap();
            memory.unwrap().content
        };

        // UX-WHO-17: the old words are not kept, so only the person changes them.
        assert_eq!(edit(false).await.unwrap().status(), StatusCode::FORBIDDEN);
        assert_eq!(words().await, "Original content from a legacy caller.");
        assert_eq!(edit(true).await.unwrap().status(), StatusCode::OK);
        assert_eq!(words().await, "An edit with no expected words.");
    }

    #[tokio::test]
    async fn missing_memory_update_returns_not_found() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db),
            ..Default::default()
        }));

        let response = crate::router::build_router(state)
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/memory/missing-update-head/update")
                    .header(
                        wenlan_types::requests::CALLER_HEADER,
                        wenlan_types::requests::PERSON_CALLER_VALUE,
                    )
                    .header(
                        wenlan_types::requests::PERSON_KEY_HEADER,
                        crate::person_key::test_key(),
                    )
                    .header("Content-Type", "application/json")
                    .body(Body::from(r#"{"content":"replacement content"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn confirmed_false_keeps_an_already_confirmed_memory_confirmed() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        db.upsert_documents(vec![RawDocument {
            source: "memory".to_string(),
            source_id: "confirm-false-noop".to_string(),
            title: "Confirmed".to_string(),
            content: "An already confirmed memory stays confirmed.".to_string(),
            memory_type: Some("fact".to_string()),
            confirmed: Some(true),
            stability: Some("confirmed".to_string()),
            ..Default::default()
        }])
        .await
        .unwrap();

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..Default::default()
        }));
        let response = crate::router::build_router(state)
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/memory/confirm-false-noop/update")
                    .header("Content-Type", "application/json")
                    .body(Body::from(r#"{"confirmed":false}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            db.get_memory_detail("confirm-false-noop")
                .await
                .unwrap()
                .unwrap()
                .confirmed,
            "confirmed=false remains a no-op"
        );
    }
}

/// PUT /api/memory/{id}/stability
pub async fn handle_set_stability(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<wenlan_types::requests::SetStabilityRequest>,
) -> Result<Json<wenlan_types::responses::SuccessResponse>, ServerError> {
    refuse_memory_outside_space(&state, &headers, &id).await?;
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let updated = db
        .set_stability_by_caller(&id, &req.stability, caller_is_person(&headers))
        .await
        .map_err(ServerError::from)?;
    if !updated {
        refuse_ai_deciding_hold(&db, &headers, &id).await?;
        return Err(ServerError::NotFound(format!("memory {}", id)));
    }
    Ok(Json(wenlan_types::responses::SuccessResponse { ok: true }))
}

/// POST /api/memory/{id}/correct — apply LLM correction to a memory
pub async fn handle_correct_memory(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<wenlan_types::requests::CorrectMemoryRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    refuse_memory_outside_space(&state, &headers, &id).await?;
    let (db, llm) = {
        let s = state.read().await;
        let db = s.db.clone().ok_or(ServerError::DbNotInitialized)?;
        let llm = s.llm.clone();
        (db, llm)
    };
    refuse_ai_deciding_hold(&db, &headers, &id).await?;
    // Get the existing memory content first: a missing memory is a 404
    // regardless of whether an LLM is configured, so this must not wait on
    // the availability check below.
    let memory = db
        .get_memory_detail(&id)
        .await
        .map_err(ServerError::from)?
        .ok_or_else(|| ServerError::NotFound(format!("memory {} not found", id)))?;
    let llm =
        llm.ok_or_else(|| ServerError::Internal("LLM not available for correction".to_string()))?;

    // Build a correction prompt for the LLM
    let prompt = format!(
        "Original memory:\n{}\n\nCorrection instruction: {}\n\nProvide the corrected memory content. Output ONLY the corrected text, nothing else.",
        memory.content, req.correction_prompt
    );
    let corrected = llm
        .generate(wenlan_core::llm_provider::LlmRequest {
            system_prompt: Some("You are a memory correction assistant. Apply the correction to the memory and return only the corrected text.".to_string()),
            user_prompt: prompt,
            max_tokens: 2048,
            temperature: 0.1,
            label: None,
            timeout_secs: None,
        })
        .await
        .map_err(|e| ServerError::Internal(format!("LLM correction failed: {}", e)))?;

    // Update the memory with corrected content
    db.update_memory(&id, &corrected)
        .await
        .map_err(ServerError::from)?;

    Ok(Json(serde_json::json!({
        "corrected": corrected,
        "source_id": id,
    })))
}

// =====================================================================
// Batch 6 — Working memory
// =====================================================================

// ===== Recent activity feed =====

#[derive(Debug, Default, serde::Deserialize)]
pub struct RecentActivityQuery {
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub since_ms: Option<i64>,
}

/// GET /api/memory/recent — top-N memory activity with badge deltas.
/// `since_ms` scopes badge derivation only; the feed is always top-N by recency.
pub async fn handle_recent_memories(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    axum::extract::Query(q): axum::extract::Query<RecentActivityQuery>,
) -> Result<Json<Vec<wenlan_types::RecentActivityItem>>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.as_ref().cloned()
    };
    let db = db.ok_or(ServerError::DbNotInitialized)?;
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let items = db
        .list_recent_memories_scoped(q.limit.unwrap_or(10), q.since_ms, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(items))
}

/// GET /api/memory/unconfirmed — top-N unconfirmed memories (`confirmed` = 0 or NULL).
///
/// Every item comes back with `badge = NeedsReview`. This feeds Worth-a-glance
/// on the home page so unconfirmed memories always have a way to surface, even
/// when the `lastVisitMs` delta window is too tight to produce a `new` badge.
pub async fn handle_list_unconfirmed_memories(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    axum::extract::Query(q): axum::extract::Query<RecentActivityQuery>,
) -> Result<Json<Vec<wenlan_types::RecentActivityItem>>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.as_ref().cloned()
    };
    let db = db.ok_or(ServerError::DbNotInitialized)?;
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let items = db
        .list_unconfirmed_memories_scoped(q.limit.unwrap_or(6), &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(items))
}

#[cfg(test)]
mod on_demand_store_hint_tests {
    use super::on_demand_store_hint;

    #[test]
    fn the_hint_names_the_callers_own_command() {
        assert!(on_demand_store_hint("codex").contains("run $wenlan steep"));
        assert!(on_demand_store_hint("codex-desktop").contains("run $wenlan steep"));
        assert!(on_demand_store_hint("claude-code").contains("run /wenlan steep"));
        let other = on_demand_store_hint("cursor");
        assert!(other.contains("ask Wenlan to write pages"));
        assert!(!other.contains("wenlan steep"));
        // `codexicon` is not Codex.
        assert!(!on_demand_store_hint("codexicon").contains("$wenlan"));
    }
}

#[cfg(test)]
mod store_scheduler_handoff_tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;

    struct DataDirGuard {
        previous: Option<std::ffi::OsString>,
        _tmp: tempfile::TempDir,
    }

    impl DataDirGuard {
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

    impl Drop for DataDirGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
                None => std::env::remove_var("WENLAN_DATA_DIR"),
            }
        }
    }

    struct CountingProvider {
        calls: AtomicUsize,
        called: Notify,
    }

    #[async_trait]
    impl wenlan_core::llm_provider::LlmProvider for CountingProvider {
        async fn generate(
            &self,
            _request: wenlan_core::llm_provider::LlmRequest,
        ) -> Result<String, wenlan_core::llm_provider::LlmError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.called.notify_one();
            Ok(
                r#"{"memory_type":"fact","domain":null,"quality":"high","importance":5,"tags":[]}"#
                    .to_string(),
            )
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "store-handoff-test"
        }

        fn backend(&self) -> wenlan_core::llm_provider::LlmBackend {
            wenlan_core::llm_provider::LlmBackend::Api
        }

        fn kind(&self) -> &'static str {
            "mock"
        }
    }

    #[tokio::test]
    async fn store_releases_server_state_before_all_db_awaits() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        let gate = wenlan_core::quality_gate::QualityGate::new(wenlan_core::tuning::GateConfig {
            enabled: false,
            ..Default::default()
        });
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db),
            quality_gate: gate,
            ..Default::default()
        }));
        wenlan_core::config::save_config(&wenlan_core::config::Config::default()).unwrap();

        let mut blocked_stages = Vec::new();
        for (index, stage) in [
            StoreLockTestStage::Dedup,
            StoreLockTestStage::AgentGate,
            StoreLockTestStage::EntityResolution,
            StoreLockTestStage::ActivityAgentLookup,
            StoreLockTestStage::ActivityLog,
        ]
        .into_iter()
        .enumerate()
        {
            let registration = StoreLockTestHookRegistration::install(stage);
            let hook = registration.hook().clone();
            let request = StoreMemoryRequest {
                content: format!(
                    "Store lock stage {stage:?} must release ServerState before DB await {index}."
                ),
                memory_type: None,
                space: (None).into(),
                source_agent: Some(format!("lock-lifetime-test-agent-{index}")),
                title: None,
                confidence: None,
                supersedes: None,
                entity: (stage == StoreLockTestStage::EntityResolution)
                    .then(|| "missing-lock-test-entity".to_string()),
                entity_type: None,
                entity_id: None,
                structured_fields: None,
                retrieval_cue: None,
                said: None,
            };
            let task_state = state.clone();
            let store_task = tokio::spawn(async move {
                handle_store_memory(
                    State(task_state),
                    HeaderMap::new(),
                    crate::space_header::SpaceHeader(None),
                    Json(request),
                )
                .await
            });
            tokio::time::timeout(std::time::Duration::from_secs(2), hook.reached.notified())
                .await
                .unwrap_or_else(|_| panic!("store route never reached lock stage {stage:?}"));

            let writer =
                tokio::time::timeout(std::time::Duration::from_millis(500), state.write()).await;
            let writer_acquired = writer.is_ok();
            drop(writer);
            hook.release.notify_one();
            let _response = store_task.await.unwrap().unwrap();
            drop(registration);
            if !writer_acquired {
                blocked_stages.push(stage);
            }
        }

        assert!(
            blocked_stages.is_empty(),
            "ServerState read guard remained held across DB awaits at {blocked_stages:?}"
        );
    }

    #[tokio::test]
    async fn store_with_unconfigured_provider_reports_paused_without_calling_provider() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        let provider = Arc::new(CountingProvider {
            calls: AtomicUsize::new(0),
            called: Notify::new(),
        });
        let gate = wenlan_core::quality_gate::QualityGate::new(wenlan_core::tuning::GateConfig {
            enabled: false,
            ..Default::default()
        });
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            llm: Some(provider.clone()),
            quality_gate: gate,
            ..Default::default()
        }));
        let req = StoreMemoryRequest {
            content: "Store must hand enrichment to the ambient scheduler only.".to_string(),
            memory_type: None,
            space: (None).into(),
            source_agent: Some("test-agent".to_string()),
            title: None,
            confidence: None,
            supersedes: None,
            entity: None,
            entity_type: None,
            entity_id: None,
            structured_fields: None,
            retrieval_cue: None,
            said: None,
        };

        // This case exercises an opted-in user whose provider is not ready.
        // The off state is exercised separately below.
        wenlan_core::config::save_config_with_background_ai(
            &wenlan_core::config::Config::default(),
            true,
        )
        .unwrap();
        let response = handle_store_memory(
            State(state.clone()),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(req.clone()),
        )
        .await
        .unwrap();

        assert_eq!(response.0.enrichment, "paused");
        assert!(response.0.hint.contains("Recall is available now"));
        assert!(response.0.hint.contains("choose a model source"));
        assert!(
            !response.0.hint.contains("~2s"),
            "ambient work must not promise a foreground-style completion ETA"
        );
        assert!(db.get_classification_candidate(3).await.unwrap().is_some());
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(100),
                provider.called.notified()
            )
            .await
            .is_err(),
            "the HTTP store path must never forward an enrichment inference"
        );
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);

        let config = wenlan_core::config::load_config();
        wenlan_core::config::save_config_with_background_ai(&config, false).unwrap();
        let off = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(StoreMemoryRequest {
                content: "A new note works without any model or background AI.".to_string(),
                ..req
            }),
        )
        .await
        .unwrap();
        assert_eq!(off.0.enrichment, "off");
        assert!(off.0.hint.contains("steeping is On demand"));
        assert!(!off.0.hint.contains("choose a model"));
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    }

    /// Close plan Part A item 2 / spec §5.6: `source_agent` is origin-bearing,
    /// so a wire request may not select one of the values that decide
    /// grounding. Before this guard, any MCP agent could send
    /// `source_agent: "folder"` and have its own extracted relations become
    /// promotion-eligible.
    ///
    /// The eligibility half of the claim is proven where it lives:
    /// `origin::classify_origin(None) == Generated` (unit test in
    /// `wenlan-core/src/origin.rs`) and a `generated` source never grounds
    /// (`edge_grounding::tests::non_external_source_stays_grounded_zero`).
    /// What this test owns is the one link those cannot see — that the row
    /// reaches storage with the spoofed string gone.
    #[tokio::test]
    async fn store_drops_a_spoofed_origin_bearing_source_agent() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        let gate = wenlan_core::quality_gate::QualityGate::new(wenlan_core::tuning::GateConfig {
            enabled: false,
            ..Default::default()
        });
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            quality_gate: gate,
            ..Default::default()
        }));
        wenlan_core::config::save_config(&wenlan_core::config::Config::default()).unwrap();

        for claimed in ["folder", "obsidian", "logseq", "  FOLDER "] {
            let content = format!(
                "An agent claiming to be '{claimed}' asserts that Alice works on ProjectX."
            );
            let response = handle_store_memory(
                State(state.clone()),
                HeaderMap::new(),
                crate::space_header::SpaceHeader(None),
                Json(StoreMemoryRequest {
                    content: content.clone(),
                    memory_type: None,
                    space: (None).into(),
                    source_agent: Some(claimed.to_string()),
                    title: None,
                    confidence: None,
                    supersedes: None,
                    entity: None,
                    entity_type: None,
                    entity_id: None,
                    structured_fields: None,
                    retrieval_cue: None,
                    said: None,
                }),
            )
            .await
            .unwrap();

            let stored = db
                .get_memory_detail(&response.0.source_id)
                .await
                .unwrap()
                .expect("the store must still succeed — the claim is normalized, not rejected");
            assert_eq!(
                stored.source_agent, None,
                "claimed '{claimed}' must not be persisted: it would also buy \
                 page-genesis and doc-reconcile document privileges"
            );
        }
    }

    /// The guard must be narrow: an ordinary agent name is origin-neutral and
    /// survives untouched, so attribution keeps working.
    #[tokio::test]
    async fn store_keeps_an_ordinary_source_agent() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        let gate = wenlan_core::quality_gate::QualityGate::new(wenlan_core::tuning::GateConfig {
            enabled: false,
            ..Default::default()
        });
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            quality_gate: gate,
            ..Default::default()
        }));
        wenlan_core::config::save_config(&wenlan_core::config::Config::default()).unwrap();

        let response = handle_store_memory(
            State(state.clone()),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(StoreMemoryRequest {
                content: "Alice prefers the ranking work over the ingest work.".to_string(),
                memory_type: None,
                space: (None).into(),
                source_agent: Some("claude-code".to_string()),
                title: None,
                confidence: None,
                supersedes: None,
                entity: None,
                entity_type: None,
                entity_id: None,
                structured_fields: None,
                retrieval_cue: None,
                said: None,
            }),
        )
        .await
        .unwrap();

        let stored = db
            .get_memory_detail(&response.0.source_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.source_agent.as_deref(), Some("claude-code"));

        // A tool that names itself only in the header (MCP does) is kept
        // too, so a night can tell an AI's memory from one nothing names.
        let mut headers = HeaderMap::new();
        headers.insert("x-agent-name", "codex".parse().unwrap());
        let response = handle_store_memory(
            State(state),
            headers,
            crate::space_header::SpaceHeader(None),
            Json(StoreMemoryRequest {
                content: "Bob owns the release checklist for the desktop app.".to_string(),
                memory_type: None,
                space: (None).into(),
                source_agent: None,
                title: None,
                confidence: None,
                supersedes: None,
                entity: None,
                entity_type: None,
                entity_id: None,
                structured_fields: None,
                retrieval_cue: None,
                said: None,
            }),
        )
        .await
        .unwrap();
        let stored = db
            .get_memory_detail(&response.0.source_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.source_agent.as_deref(), Some("codex"));
    }

    #[tokio::test]
    async fn store_with_healthy_external_pin_reports_pending_without_inline_inference() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        let provider = Arc::new(CountingProvider {
            calls: AtomicUsize::new(0),
            called: Notify::new(),
        });
        let gate = wenlan_core::quality_gate::QualityGate::new(wenlan_core::tuning::GateConfig {
            enabled: false,
            ..Default::default()
        });
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            external_llm: Some(provider.clone()),
            quality_gate: gate,
            ..Default::default()
        }));
        let req = StoreMemoryRequest {
            content: "A healthy explicit pin should authorize only deferred enrichment."
                .to_string(),
            memory_type: None,
            space: (None).into(),
            source_agent: Some("test-agent".to_string()),
            title: None,
            confidence: None,
            supersedes: None,
            entity: None,
            entity_type: None,
            entity_id: None,
            structured_fields: None,
            retrieval_cue: None,
            said: None,
        };

        wenlan_core::config::save_config_with_background_ai(
            &wenlan_core::config::Config {
                everyday_source: Some("external".to_string()),
                ..wenlan_core::config::Config::default()
            },
            true,
        )
        .unwrap();
        let response = handle_store_memory(
            State(state.clone()),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(req.clone()),
        )
        .await
        .unwrap();

        assert_eq!(response.0.enrichment, "pending");
        assert!(response.0.hint.contains("quietly enrich"));
        assert!(db.get_classification_candidate(3).await.unwrap().is_some());
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(100),
                provider.called.notified()
            )
            .await
            .is_err(),
            "the request path must not spend the authorized provider call"
        );
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);

        let config = wenlan_core::config::load_config();
        wenlan_core::config::save_config_with_background_ai(&config, false).unwrap();
        let off = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(StoreMemoryRequest {
                content: "The configured provider stays saved while automatic work is off."
                    .to_string(),
                ..req
            }),
        )
        .await
        .unwrap();
        assert_eq!(off.0.enrichment, "off");
        assert!(off.0.hint.contains("steeping is On demand"));
        assert!(!off.0.hint.contains("quietly enrich"));
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            wenlan_core::config::load_config()
                .everyday_source
                .as_deref(),
            Some("external")
        );
    }

    /// A capture's `entity` links an exact name, creates a new one that comes
    /// with a type, leaves an untyped unknown name unlinked with a warning,
    /// and refuses to guess between two entities of the same name.
    #[tokio::test]
    async fn store_links_creates_or_refuses_the_named_entity() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        let gate = wenlan_core::quality_gate::QualityGate::new(wenlan_core::tuning::GateConfig {
            enabled: false,
            ..Default::default()
        });
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            quality_gate: gate,
            ..Default::default()
        }));
        let store = |content: &str,
                     entity: Option<&str>,
                     entity_type: Option<&str>,
                     entity_id: Option<&str>| {
            handle_store_memory(
                State(state.clone()),
                HeaderMap::new(),
                crate::space_header::SpaceHeader(None),
                Json(StoreMemoryRequest {
                    content: content.to_string(),
                    memory_type: Some("fact".to_string()),
                    space: (None).into(),
                    source_agent: Some("test-agent".to_string()),
                    title: None,
                    confidence: None,
                    supersedes: None,
                    entity: entity.map(str::to_string),
                    entity_type: entity_type.map(str::to_string),
                    entity_id: entity_id.map(str::to_string),
                    structured_fields: None,
                    retrieval_cue: None,
                    said: None,
                }),
            )
        };

        let created = store(
            "Alice Chen leads the Ridgeback launch review every Thursday.",
            Some("Alice Chen"),
            Some("person"),
            None,
        )
        .await
        .unwrap()
        .0;
        let alice = created
            .entity_id
            .clone()
            .expect("a new typed name is created and linked");
        let detail = db.get_entity_detail(&alice).await.unwrap();
        assert_eq!(detail.entity.name, "Alice Chen");
        assert_eq!(detail.entity.entity_type, "person");
        assert_eq!(
            detail.entity.memory_count, 1,
            "the link counts toward the entity"
        );

        let again = store(
            "Alice Chen prefers written review notes over live meetings.",
            Some("alice chen"),
            None,
            None,
        )
        .await
        .unwrap()
        .0;
        assert_eq!(again.entity_id.as_deref(), Some(alice.as_str()));
        assert_eq!(
            db.get_entity_detail(&alice)
                .await
                .unwrap()
                .entity
                .memory_count,
            2
        );

        let unknown = store(
            "Bob owns the release checklist for the desktop app.",
            Some("Bob"),
            None,
            None,
        )
        .await
        .unwrap()
        .0;
        assert_eq!(unknown.entity_id, None);
        assert!(
            unknown
                .warnings
                .iter()
                .any(|w| w.contains("not in the wiki yet")),
            "an untyped unknown name says why it was not linked: {:?}",
            unknown.warnings
        );

        // Two entities are titled "Dana": a person and a project. Every
        // entity owns its own name as an alias and aliases are unique, so a
        // second match always comes from a title.
        let dana_one = db
            .store_entity("Dana", "person", None, None, None)
            .await
            .unwrap();
        let dana_two = db
            .store_entity("dana", "project", None, None, None)
            .await
            .unwrap();
        assert_ne!(dana_one, dana_two);
        let content = "Dana signed off on the onboarding copy for the welcome screen.";
        let refused = store(content, Some("Dana"), Some("person"), None).await;
        match refused {
            Err(ServerError::Conflict(message)) => {
                assert!(
                    message.contains(&dana_one) && message.contains(&dana_two),
                    "{message}"
                );
            }
            other => panic!("two entities named Dana must refuse the store, got {other:?}"),
        }
        assert!(
            !db.has_memory_content(content).await.unwrap(),
            "a refused capture stores nothing"
        );

        let chosen = store(content, Some("Dana"), None, Some(&dana_two))
            .await
            .unwrap()
            .0;
        assert_eq!(chosen.entity_id.as_deref(), Some(dana_two.as_str()));
    }

    /// A Space-locked capture links only entities in its own Space: an entity
    /// in another Space is neither linked by name nor reachable by id, and
    /// the name lookup does not reveal it.
    #[tokio::test]
    async fn a_space_locked_capture_never_links_an_entity_in_another_space() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        db.create_space("work", None, false).await.unwrap();
        db.create_space("personal", None, false).await.unwrap();
        let erin = db
            .store_entity("Erin Park", "person", Some("personal"), None, None)
            .await
            .unwrap();
        let gate = wenlan_core::quality_gate::QualityGate::new(wenlan_core::tuning::GateConfig {
            enabled: false,
            ..Default::default()
        });
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            quality_gate: gate,
            ..Default::default()
        }));
        let store = |content: &str, entity: Option<&str>, entity_id: Option<&str>| {
            handle_store_memory(
                State(state.clone()),
                HeaderMap::new(),
                crate::space_header::SpaceHeader(Some("work".to_string())),
                Json(StoreMemoryRequest {
                    content: content.to_string(),
                    memory_type: Some("fact".to_string()),
                    space: (None).into(),
                    source_agent: Some("test-agent".to_string()),
                    title: None,
                    confidence: None,
                    supersedes: None,
                    entity: entity.map(str::to_string),
                    entity_type: entity.map(|_| "person".to_string()),
                    entity_id: entity_id.map(str::to_string),
                    structured_fields: None,
                    retrieval_cue: None,
                    said: None,
                }),
            )
        };

        let content = "Erin Park reviews the quarterly vendor contracts.";
        match store(content, None, Some(&erin)).await {
            Err(ServerError::NotFound(_)) => {}
            other => panic!("an entity id in another Space must refuse the store, got {other:?}"),
        }
        assert!(
            !db.has_memory_content(content).await.unwrap(),
            "a refused capture stores nothing"
        );

        // Entity creation resolves names across Spaces, so the typed name
        // finds the other Space's entity; the capture gets its own entity in
        // Work instead, the same reply as for a name no Space holds.
        let named = store(content, Some("Erin Park"), None).await.unwrap().0;
        let linked = named
            .entity_id
            .clone()
            .expect("a typed name is created in this Space");
        assert_ne!(linked, erin, "the other Space's entity is not linked");
        assert!(
            db.entity_visible_in_scope(
                &linked,
                &wenlan_core::read_scope::ReadScope::Space("work".to_string())
            )
            .await
            .unwrap(),
            "the new entity is in Work"
        );
        assert!(
            named.warnings.iter().all(|w| !w.contains(&erin)),
            "the warning does not reveal the other Space's entity: {:?}",
            named.warnings
        );
        assert_eq!(
            db.get_entity_detail(&erin)
                .await
                .unwrap()
                .entity
                .memory_count,
            0
        );
    }

    #[tokio::test]
    async fn store_profile_alias_warns_when_nothing_will_classify_it() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(dir.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        let gate = wenlan_core::quality_gate::QualityGate::new(wenlan_core::tuning::GateConfig {
            enabled: false,
            ..Default::default()
        });
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db),
            quality_gate: gate,
            ..Default::default()
        }));
        wenlan_core::config::save_config_with_background_ai(
            &wenlan_core::config::Config::default(),
            false,
        )
        .unwrap();
        let request = |content: &str, memory_type: &str| StoreMemoryRequest {
            content: content.to_string(),
            memory_type: Some(memory_type.to_string()),
            space: (None).into(),
            source_agent: Some("test-agent".to_string()),
            title: None,
            confidence: None,
            supersedes: None,
            entity: None,
            entity_type: None,
            entity_id: None,
            structured_fields: None,
            retrieval_cue: None,
            said: None,
        };

        let profile = handle_store_memory(
            State(state.clone()),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(request(
                "The user writes release notes in Traditional Chinese first.",
                "profile",
            )),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(profile.memory_type, "identity");
        assert!(
            profile
                .warnings
                .iter()
                .any(|w| w.contains("Pass identity or preference")),
            "{:?}",
            profile.warnings
        );

        let knowledge = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(request(
                "Release builds need the signing key loaded first.",
                "knowledge",
            )),
        )
        .await;
        match knowledge {
            Err(ServerError::ValidationError(message)) => {
                assert!(message.contains("fact, lesson, or gotcha"), "{message}");
            }
            other => panic!("knowledge is too broad to store, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod split_tests {
    use super::*;

    #[test]
    fn fixed_origin_folds_profile_alias_but_preserves_other_explicit_inputs() {
        assert_eq!(
            fixed_enrichment_origin(true, true, true, true),
            wenlan_core::db::EnrichmentOrigin {
                memory_type_explicit: false,
                structured_fields_explicit: true,
                space_rejected: true,
            }
        );
        assert_eq!(
            fixed_enrichment_origin(true, false, false, false),
            wenlan_core::db::EnrichmentOrigin {
                memory_type_explicit: true,
                structured_fields_explicit: false,
                space_rejected: false,
            }
        );
    }

    // Helper: construct a StoreMemoryResponse from the post-refactor helper and assert shape.
    #[test]
    fn warnings_excludes_extraction_status_when_no_fields_extracted() {
        // Simulates branch-3: no LLM extraction, no agent-supplied fields.
        let (warnings, extraction_method) = compute_warnings_and_extraction(
            /* extracted_fields */ None, /* agent_fields */ None,
            /* memory_type_str */ "fact",
        );
        assert_eq!(extraction_method, "none");
        assert!(
            warnings.is_empty(),
            "warnings must be empty when no fields extracted; got: {:?}",
            warnings
        );
    }

    #[test]
    fn warnings_reports_schema_validation_when_agent_supplies_fields() {
        // Simulates branch-2: agent-supplied structured_fields that fail validation.
        let agent = serde_json::json!({"wrong_field": "value"});
        let (warnings, extraction_method) = compute_warnings_and_extraction(
            /* extracted_fields */ None,
            /* agent_fields */ Some(&agent),
            /* memory_type_str */ "decision",
        );
        assert_eq!(extraction_method, "agent");
        // MemorySchema for "decision" has required fields the agent did not provide,
        // so validation should produce at least one warning.
        assert!(
            !warnings.is_empty(),
            "expected schema-validation warnings for decision missing required fields; got: {:?}",
            warnings
        );
        // None of the warnings should be the old extraction-status string.
        assert!(
            !warnings
                .iter()
                .any(|w| w.contains("no structured fields extracted")),
            "extraction-status leaked into warnings: {:?}",
            warnings
        );
    }

    #[test]
    fn warnings_reports_llm_extraction_when_backend_fills_fields() {
        // Simulates branch-1: LLM extracted, validates cleanly.
        let extracted = serde_json::json!({"claim": "x"}).to_string();
        let (_warnings, extraction_method) = compute_warnings_and_extraction(
            /* extracted_fields */ Some(&extracted),
            /* agent_fields */ None,
            /* memory_type_str */ "fact",
        );
        assert_eq!(extraction_method, "llm");
    }
}

#[cfg(test)]
mod novelty_store_tests {
    use super::*;
    use std::sync::Arc;
    use tokio::sync::RwLock;

    async fn state_with_seed(
        seed_content: &str,
    ) -> (
        Arc<RwLock<ServerState>>,
        Arc<wenlan_core::db::MemoryDB>,
        tempfile::TempDir,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            content: seed_content.to_string(),
            source_id: "mem_existing".to_string(),
            source: "memory".to_string(),
            title: "Existing memory".to_string(),
            last_modified: chrono::Utc::now().timestamp(),
            ..Default::default()
        }])
        .await
        .unwrap();
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        (state, db, tmp)
    }

    fn store_request(content: &str, supersedes: Option<&str>) -> StoreMemoryRequest {
        StoreMemoryRequest {
            content: content.to_string(),
            memory_type: None,
            space: (None).into(),
            source_agent: Some("soft-flag-test".to_string()),
            title: None,
            confidence: None,
            supersedes: supersedes.map(str::to_string),
            entity: None,
            entity_type: None,
            entity_id: None,
            structured_fields: None,
            retrieval_cue: None,
            said: None,
        }
    }

    #[tokio::test]
    async fn saved_memory_warns_when_conversation_lines_cannot_be_kept() {
        let (state, db, tmp) = state_with_seed("An unrelated existing fact").await;
        let database = libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
            .build()
            .await
            .unwrap();
        let connection = database.connect().unwrap();
        connection.execute(
            "CREATE TRIGGER fail_said BEFORE UPDATE OF said_excerpt ON memories BEGIN SELECT RAISE(FAIL, 'cannot keep lines'); END",
            (),
        ).await.unwrap();
        let mut request = store_request("The project uses blue notebooks", None);
        request.said = Some(vec![wenlan_types::conversations::ConversationLine {
            speaker: wenlan_types::conversations::ConversationSpeaker::You,
            text: "The project uses blue notebooks".into(),
            at: None,
        }]);
        let response = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(request),
        )
        .await
        .unwrap()
        .0;
        assert!(db
            .get_memory_detail(&response.source_id)
            .await
            .unwrap()
            .is_some());
        assert!(response.warnings.iter().any(|warning| warning
            == "The memory was saved, but the conversation lines could not be kept."));
    }

    /// Only the same whole text, standing in the Space the memory goes to, is
    /// a copy. One that merely starts the same way, one in another Space, a
    /// replaced decision and a forgotten memory are not.
    #[tokio::test]
    async fn only_the_same_standing_text_in_the_same_space_is_a_duplicate() {
        let (state, db, _tmp) = state_with_seed("User prefers dark mode for all IDEs").await;
        db.create_space("one", None, false).await.unwrap();
        db.create_space("two", None, false).await.unwrap();
        let store = |text: &str, space: &str, supersedes: Option<&str>| {
            let mut request = store_request(text, supersedes);
            request.memory_type = Some("decision".into());
            request.space = Some(space.to_string()).into();
            let state = state.clone();
            async move {
                handle_store_memory(
                    State(state),
                    HeaderMap::new(),
                    crate::space_header::SpaceHeader(None),
                    Json(request),
                )
                .await
                .map(|response| response.0.source_id)
            }
        };
        let duplicate = |result: Result<String, ServerError>| matches!(result, Err(ServerError::ValidationError(m)) if m == wenlan_types::save_refusal::DUPLICATE);

        // Long enough for several chunks, so a difference at the end is far
        // past the first one.
        let opening = "The weekly report covers every team and what it shipped. ".repeat(80);
        let monday = format!("{opening}Monday: search is live.");
        store(&monday, "one", None).await.unwrap();
        store(
            &format!("{opening}Tuesday: billing is broken."),
            "one",
            None,
        )
        .await
        .expect("a different ending is a different memory");
        store(opening.trim(), "one", None)
            .await
            .expect("the beginning of a stored memory is a different memory");
        assert!(duplicate(store(&monday, "one", None).await));

        let lucide = "Icons come from Lucide because it covers more of our set";
        let first = store(lucide, "one", None).await.unwrap();
        store(lucide, "two", None)
            .await
            .expect("each Space keeps its own copy");
        assert!(duplicate(store(lucide, "one", None).await));
        let phosphor = "Icons come from Phosphor because it has more weights";
        let second = store(phosphor, "one", Some(&first)).await.unwrap();
        let third = store(lucide, "one", Some(&second))
            .await
            .expect("a decision can be changed back");
        assert!(duplicate(store(lucide, "one", None).await));

        db.forget_memory(&third, "test", "gone").await.unwrap();
        store(lucide, "one", None)
            .await
            .expect("a forgotten memory can be saved again");

        // A blank `supersedes` counts as left out, and a text saved with
        // something cut out of it is still the same text.
        let with_email = "Ana answers support questions at ana@example.com";
        let saved = store(with_email, "one", Some("")).await.unwrap();
        let saved = db.get_memory_detail(&saved).await.unwrap().unwrap();
        assert_eq!(saved.supersedes, None);
        assert!(duplicate(store(with_email, "one", Some("  ")).await));
    }

    /// An AI tool that got no answer sends the same memory again while the
    /// first save still runs.
    #[tokio::test]
    async fn the_same_memory_sent_twice_at_once_is_stored_once() {
        let (state, _db, _tmp) = state_with_seed("User prefers dark mode for all IDEs").await;
        let text = "The bakery closes on Mondays from next month";
        let store = || {
            handle_store_memory(
                State(state.clone()),
                HeaderMap::new(),
                crate::space_header::SpaceHeader(None),
                Json(store_request(text, None)),
            )
        };
        let (a, b, c) = tokio::join!(store(), store(), store());
        let (saved, refused): (Vec<_>, Vec<_>) =
            [a, b, c].into_iter().partition(|result| result.is_ok());
        assert_eq!(saved.len(), 1);
        for result in refused {
            assert!(
                matches!(&result, Err(ServerError::ValidationError(m)) if m == wenlan_types::save_refusal::DUPLICATE),
                "got {:?}",
                result.err()
            );
        }
    }

    #[tokio::test]
    async fn correcting_a_memory_that_does_not_exist_is_refused() {
        let (state, db, _tmp) = state_with_seed("User prefers dark mode for all IDEs").await;
        let text = "User prefers light mode when presenting";
        let refused = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(store_request(text, Some("mem_ghost"))),
        )
        .await;
        assert!(matches!(
            refused,
            Err(ServerError::NotFound(m)) if m == wenlan_types::save_refusal::SUPERSEDES_UNKNOWN
        ));
        assert!(!db.has_memory_content(text).await.unwrap());
    }

    #[tokio::test]
    async fn a_save_says_when_something_was_cut_out() {
        let (state, _db, _tmp) = state_with_seed("User prefers dark mode for all IDEs").await;
        let mut warnings = Vec::new();
        for text in [
            "Ana answers support questions at ana@example.com",
            "Ana answers support questions on weekdays",
        ] {
            let saved = handle_store_memory(
                State(state.clone()),
                HeaderMap::new(),
                crate::space_header::SpaceHeader(None),
                Json(store_request(text, None)),
            )
            .await
            .unwrap()
            .0;
            warnings.push(
                saved
                    .warnings
                    .into_iter()
                    .find(|w| w.starts_with(wenlan_types::save_refusal::CUT_OUT)),
            );
        }
        let notice = warnings[0].as_deref().expect("the cut is told");
        assert!(notice.contains("an email address"), "{notice}");
        assert_eq!(warnings[1], None, "nothing was cut");
    }

    async fn seed_preference(
        db: &wenlan_core::db::MemoryDB,
        id: &str,
        text: &str,
        confirmed: bool,
    ) {
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            content: text.to_string(),
            source_id: id.to_string(),
            source: "memory".to_string(),
            title: text.to_string(),
            memory_type: Some("preference".to_string()),
            confirmed: Some(confirmed),
            last_modified: chrono::Utc::now().timestamp(),
            ..Default::default()
        }])
        .await
        .unwrap();
    }

    fn as_agent(name: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-agent-name", name.parse().unwrap());
        headers
    }

    fn as_person() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            wenlan_types::requests::CALLER_HEADER,
            wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
        );
        headers
    }

    /// UX-CHAT-5: a night's (or a tool's) newer version of a preference the
    /// person confirmed waits as a proposed revision and the confirmed one
    /// stays; one nobody confirmed is replaced at once; the person's own
    /// replacement is not held. The night's agent, "wenlan", is a full-trust
    /// agent, so without this it would hide the confirmed one at once.
    #[tokio::test]
    async fn a_confirmed_preference_is_replaced_only_when_the_person_says_so() {
        let (state, db, _tmp) = state_with_seed("User prefers dark mode for all IDEs").await;
        assert_eq!(db.check_agent_for_write("wenlan").await.unwrap(), "full");
        seed_preference(
            &db,
            "pref_ok",
            "I prefer small commits with clear messages.",
            true,
        )
        .await;
        seed_preference(
            &db,
            "pref_new",
            "I prefer reviews that lead with the risks.",
            false,
        )
        .await;
        let store = |headers: HeaderMap, text: &str, target: &str| {
            let state = state.clone();
            let request = store_request(text, Some(target));
            async move {
                handle_store_memory(
                    State(state),
                    headers,
                    crate::space_header::SpaceHeader(None),
                    Json(request),
                )
                .await
                .unwrap()
                .0
            }
        };
        let held = store(
            as_agent("wenlan"),
            "I prefer to commit often, in small steps.",
            "pref_ok",
        )
        .await;
        assert!(held.gated, "held for the person's OK");
        assert!(
            db.get_memory_detail("pref_ok")
                .await
                .unwrap()
                .unwrap()
                .supersede_mode
                != "evicted"
        );
        let open = db.get_memory_detail("pref_ok").await.unwrap().unwrap();
        assert!(open.confirmed, "the confirmed one stands");
        // One nobody confirmed is replaced at once.
        let direct = store(
            as_agent("wenlan"),
            "I prefer reviews that open with the risks first.",
            "pref_new",
        )
        .await;
        assert!(!direct.gated);
        // The person's own replacement is not held.
        let own = store(
            as_person(),
            "I prefer one commit per fix, with a message.",
            "pref_ok",
        )
        .await;
        assert!(!own.gated);
    }

    /// UX-CHAT-5: confirming a preference, tool problem or lesson is the
    /// person's; an AI tool is refused (and so is `confirm_memory` over MCP),
    /// while it may still confirm a fact.
    #[tokio::test]
    async fn only_the_person_confirms_a_preference() {
        let (state, db, _tmp) = state_with_seed("User prefers dark mode for all IDEs").await;
        seed_preference(
            &db,
            "pref_a",
            "I prefer small commits with clear messages.",
            false,
        )
        .await;
        let confirm = |headers: HeaderMap, id: &str| {
            let state = state.clone();
            let id = id.to_string();
            async move { confirm_memory(State(state), headers, axum::extract::Path(id), None).await }
        };
        let refused = confirm(as_agent("codex"), "pref_a").await;
        assert!(
            matches!(&refused, Err(ServerError::Structured { status, .. }) if *status == axum::http::StatusCode::FORBIDDEN),
            "{refused:?}"
        );
        assert!(
            !db.get_memory_detail("pref_a")
                .await
                .unwrap()
                .unwrap()
                .confirmed
        );
        // The same through an update that confirms.
        let update = handle_update_memory(
            State(state.clone()),
            as_agent("codex"),
            axum::extract::Path("pref_a".to_string()),
            Json(wenlan_types::requests::UpdateMemoryRequest {
                content: None,
                expected_content: None,
                space: None,
                confirmed: Some(true),
                memory_type: None,
            }),
        )
        .await;
        assert!(update.is_err());
        assert!(confirm(as_person(), "pref_a").await.is_ok());
        assert!(
            db.get_memory_detail("pref_a")
                .await
                .unwrap()
                .unwrap()
                .confirmed
        );
        // A fact is not the person's alone to confirm.
        assert!(confirm(as_agent("codex"), "mem_existing").await.is_ok());
    }

    /// A chat often saves a change as a plain fact: the like one saved before
    /// is shown with it, and the same words naming it take its place.
    #[tokio::test]
    async fn ux_who_15_a_changed_fact_is_shown_the_one_it_is_like() {
        let old = "The lamp shop runs its job queue on Redis";
        let (state, db, _tmp) = state_with_seed(old).await;
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            content: old.into(),
            source_id: "mem_existing".into(),
            source: "memory".into(),
            memory_type: Some("fact".into()),
            last_modified: chrono::Utc::now().timestamp(),
            ..Default::default()
        }])
        .await
        .unwrap();
        let save = |content: &str, supersedes: Option<&str>| {
            let request = StoreMemoryRequest {
                memory_type: Some("fact".into()),
                supersedes: supersedes.map(Into::into),
                ..store_request(content, None)
            };
            let state = state.clone();
            async move {
                handle_store_memory(
                    State(state),
                    HeaderMap::new(),
                    crate::space_header::SpaceHeader(None),
                    Json(request),
                )
                .await
                .unwrap()
                .0
            }
        };
        let words = "The lamp shop runs its job queue on Postgres";
        let new = save(words, None).await;
        let shown: Vec<_> = new.earlier_decisions.iter().map(|d| &d.source_id).collect();
        assert_eq!(shown, ["mem_existing"]);
        assert_eq!(new.earlier_decisions[0].content, old);

        let again = save(words, Some("mem_existing")).await;
        assert_eq!(again.source_id, new.source_id, "nothing is stored twice");
        let saved = db.get_memory_detail(&new.source_id).await.unwrap().unwrap();
        assert_eq!(saved.supersedes.as_deref(), Some("mem_existing"));

        // A line of their own file is never offered.
        for (id, agent, line) in [
            (
                "mem_file",
                Some("folder"),
                "Deliveries leave the warehouse at noon",
            ),
            ("import_chat", None, "The choir rehearses in the old chapel"),
        ] {
            db.upsert_documents(vec![wenlan_core::sources::RawDocument {
                content: line.into(),
                source_id: id.into(),
                source: "memory".into(),
                source_agent: agent.map(Into::into),
                memory_type: Some("fact".into()),
                last_modified: chrono::Utc::now().timestamp(),
                ..Default::default()
            }])
            .await
            .unwrap();
            let global = wenlan_core::read_scope::ReadScope::Global;
            let shown = db
                .earlier_decisions(&new.source_id, line, None, &global, 3, Some(id))
                .await
                .unwrap();
            assert!(shown.is_empty(), "{id}");
            let near = Some((id.to_string(), 0.9));
            let (_, warning) =
                record_near_duplicate_flag(&db, false, line, None, ("mem_new", None), near)
                    .await
                    .unwrap();
            assert!(!warning.contains("supersedes"), "{warning}");
        }
        // A fact that is like no other one brings nothing along.
        let global = wenlan_core::read_scope::ReadScope::Global;
        let shown = db
            .earlier_decisions(&new.source_id, words, None, &global, 3, None)
            .await
            .unwrap();
        assert!(shown.is_empty());
    }

    #[tokio::test]
    async fn near_duplicate_is_stored_with_flag_warning_and_rejection_log() {
        let (state, db, _tmp) = state_with_seed("User prefers dark mode for all IDEs").await;
        let response = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(store_request("User prefers dark mode for all IDEs.", None)),
        )
        .await
        .unwrap()
        .0;

        let near_duplicate = response.near_duplicate.expect("soft flag is returned");
        assert_eq!(near_duplicate.source_id, "mem_existing");
        assert!(near_duplicate.similarity >= 0.75);
        assert_eq!(response.write_outcome, Some(WriteOutcome::Created));
        assert!(response
            .warnings
            .iter()
            .any(|warning| warning.contains("near_duplicate:")));

        let rejections = db
            .get_rejections(
                10,
                Some("near_duplicate"),
                &wenlan_core::read_scope::ReadScope::Global,
            )
            .await
            .unwrap();
        assert_eq!(rejections.len(), 1);
        assert_eq!(rejections[0].rejection_reason, "near_duplicate");
        let expected_detail = format!(
            "stored with soft flag; similarity {:.2} to mem_existing",
            near_duplicate.similarity
        );
        assert_eq!(
            rejections[0].rejection_detail.as_deref(),
            Some(expected_detail.as_str())
        );
        assert_eq!(
            rejections[0].similar_to_source_id.as_deref(),
            Some("mem_existing")
        );
        assert_eq!(
            rejections[0].similarity_score,
            Some(near_duplicate.similarity)
        );

        // Deleting the stored memory for good takes its copy here with it,
        // and nothing else's.
        db.log_rejection(
            "rej_neighbour",
            "a neighbour's words",
            None,
            "near_duplicate",
            None,
            None,
            None,
            Some("mem_existing"),
            None,
        )
        .await
        .unwrap();
        db.delete_by_source_id("memory", &response.source_id)
            .await
            .unwrap();
        let left = db
            .get_rejections(10, None, &wenlan_core::read_scope::ReadScope::Global)
            .await
            .unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].content, "a neighbour's words");
    }

    #[tokio::test]
    async fn a_secret_cut_from_the_text_is_not_in_the_title() {
        let (state, db, _tmp) = state_with_seed("User prefers dark mode for all IDEs").await;
        for (text, title) in [
            ("password=tulipdemo1 opens the demo admin page", None),
            (
                "password=tulipdemo1 is for the staging site",
                Some("password=tulipdemo1 for the page"),
            ),
        ] {
            let mut request = store_request(text, None);
            request.title = title.map(str::to_string);
            let response = handle_store_memory(
                State(state.clone()),
                HeaderMap::new(),
                crate::space_header::SpaceHeader(None),
                Json(request),
            )
            .await
            .unwrap()
            .0;
            let stored = db
                .get_memory_detail(&response.source_id)
                .await
                .unwrap()
                .unwrap();
            assert!(!stored.content.contains("tulipdemo1"), "{}", stored.content);
            assert!(!stored.title.contains("tulipdemo1"), "{}", stored.title);
            assert!(stored.title.contains("page"), "{}", stored.title);
        }
    }

    #[tokio::test]
    async fn supersedes_target_is_excluded_from_soft_flag() {
        let (state, _db, _tmp) = state_with_seed("User prefers dark mode for all IDEs").await;
        let response = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(store_request(
                "User prefers dark mode for all IDEs.",
                Some("mem_existing"),
            )),
        )
        .await
        .unwrap()
        .0;

        assert!(response.near_duplicate.is_none());
        assert!(response
            .warnings
            .iter()
            .all(|warning| !warning.contains("near_duplicate:")));
    }

    /// Both prior tests use `ServerState::default()`, which leaves
    /// `ingest_batcher: None` — they only exercise `handle_store_memory`'s
    /// synchronous fallback branch. Production traffic goes through the
    /// coalesced `IngestBatcher` path instead (see `main.rs`'s
    /// `ingest_batch_process`, spawned at startup). This test wires a real
    /// `IngestBatcher` with a stub `BatchProcessFn` that returns
    /// `StoreOutcome::Stored { near_duplicate: Some(..), .. }` — mirroring
    /// what the real gate-backed process fn returns for a flagged doc — to
    /// prove `handle_store_memory`'s batcher branch (the `StoreOutcome::Stored`
    /// arm around memory_routes.rs:618) and `record_near_duplicate_flag` carry
    /// the flag and warning into the HTTP response exactly like the fallback
    /// branch already does.
    #[tokio::test]
    async fn near_duplicate_survives_the_batcher_round_trip() {
        use crate::ingest_batcher::{BatcherConfig, IngestBatcher, StoreOutcome};

        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            content: "User prefers dark mode for all IDEs".to_string(),
            source_id: "mem_existing".to_string(),
            source: "memory".to_string(),
            title: "Existing memory".to_string(),
            last_modified: chrono::Utc::now().timestamp(),
            ..Default::default()
        }])
        .await
        .unwrap();

        let process: crate::ingest_batcher::BatchProcessFn = Arc::new(|items| {
            Box::pin(async move {
                items
                    .into_iter()
                    .map(|_| StoreOutcome::Stored {
                        chunks_created: 1,
                        near_duplicate: Some(("mem_existing".to_string(), 0.95)),
                    })
                    .collect::<Vec<_>>()
            })
        });
        let batcher = IngestBatcher::spawn(process, BatcherConfig::default());

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ingest_batcher: Some(batcher),
            ..ServerState::default()
        }));

        let response = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(store_request(
                "Every month, on the third Tuesday, dark mode is the IDE preference.",
                None,
            )),
        )
        .await
        .unwrap()
        .0;

        let near_duplicate = response
            .near_duplicate
            .expect("batcher path must carry the soft flag through");
        assert_eq!(near_duplicate.source_id, "mem_existing");
        assert_eq!(near_duplicate.similarity, 0.95);
        assert!(response
            .warnings
            .iter()
            .any(|warning| warning.contains("near_duplicate:")));

        let rejections = db
            .get_rejections(
                10,
                Some("near_duplicate"),
                &wenlan_core::read_scope::ReadScope::Global,
            )
            .await
            .unwrap();
        assert_eq!(
            rejections.len(),
            1,
            "record_near_duplicate_flag must log the flag from the batcher branch too"
        );
        assert_eq!(rejections[0].rejection_reason, "near_duplicate");
    }
}

#[cfg(test)]
mod content_length_gate_tests {
    use super::*;
    use std::sync::Arc;
    use tokio::sync::RwLock;

    async fn empty_state() -> (Arc<RwLock<ServerState>>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
                .await
                .unwrap(),
        );
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db),
            ..ServerState::default()
        }));
        (state, tmp)
    }

    fn store_request(content: &str) -> StoreMemoryRequest {
        StoreMemoryRequest {
            content: content.to_string(),
            memory_type: None,
            space: (None).into(),
            source_agent: Some("length-gate-test".to_string()),
            title: None,
            confidence: None,
            supersedes: None,
            entity: None,
            entity_type: None,
            entity_id: None,
            structured_fields: None,
            retrieval_cue: None,
            said: None,
        }
    }

    /// 9 ASCII characters must still be rejected by the minimum-length gate.
    #[tokio::test]
    async fn nine_ascii_chars_are_rejected() {
        let (state, _tmp) = empty_state().await;
        let result = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(store_request("123456789")),
        )
        .await;
        assert!(matches!(result, Err(ServerError::ValidationError(_))));
    }

    /// 10 Chinese characters is the same "10" floor as ASCII once the gate
    /// counts `chars()` instead of UTF-8 bytes (each CJK char is 3 bytes, so
    /// the old byte-length gate would have passed this at just 4 characters).
    #[tokio::test]
    async fn ten_chinese_chars_are_accepted() {
        let (state, _tmp) = empty_state().await;
        let result = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(store_request("今天天氣非常晴朗好啊")),
        )
        .await;
        assert!(
            result.is_ok(),
            "10-char CJK content should clear the length floor: {result:?}"
        );
    }

    /// 4 Chinese characters must still be rejected: under the old byte-length
    /// gate (`content.len() < 10`) this would have passed at 12 UTF-8 bytes.
    #[tokio::test]
    async fn four_chinese_chars_are_rejected() {
        let (state, _tmp) = empty_state().await;
        let result = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(store_request("你好嗎呀")),
        )
        .await;
        assert!(matches!(result, Err(ServerError::ValidationError(_))));
    }

    /// 9 Chinese characters is 27 UTF-8 bytes: the old byte-length gate
    /// (`content.len() < 10`) would have wrongly accepted this at 27 >= 10.
    /// The char-counting gate must still reject it at 9 < 10.
    #[tokio::test]
    async fn nine_chinese_chars_are_rejected() {
        let (state, _tmp) = empty_state().await;
        let result = handle_store_memory(
            State(state),
            HeaderMap::new(),
            crate::space_header::SpaceHeader(None),
            Json(store_request("今天天氣非常晴朗好")),
        )
        .await;
        assert!(matches!(result, Err(ServerError::ValidationError(_))));
    }
}

#[cfg(test)]
mod gated_store_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;
    use wenlan_core::read_scope::ReadScope;
    use wenlan_types::sources::RawDocument;

    use crate::{router::AppRouter, state::ServerState};

    async fn build_state_with_db() -> (Arc<RwLock<ServerState>>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("failed to create tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new should succeed");
        let server_state = ServerState {
            db: Some(Arc::new(db)),
            ..Default::default()
        };
        (Arc::new(RwLock::new(server_state)), tmp)
    }

    /// Seeds a live, confirmed target memory directly — this module tests
    /// what a gated *correction* does to it, not the seeding path itself.
    async fn seed_target(state: &Arc<RwLock<ServerState>>, source_id: &str, content: &str) {
        let s = state.read().await;
        let db = s.db.as_ref().unwrap();
        db.upsert_documents(vec![RawDocument {
            source: "memory".to_string(),
            source_id: source_id.to_string(),
            title: "Target".to_string(),
            content: content.to_string(),
            memory_type: Some("fact".to_string()),
            last_modified: chrono::Utc::now().timestamp(),
            confirmed: Some(true),
            ..Default::default()
        }])
        .await
        .unwrap();
    }

    /// Registers `agent` at its auto-assigned "full" trust (first write),
    /// then downgrades it — mirrors a human editing the Settings dropdown
    /// before the gate can ever bite.
    async fn set_agent_trust(state: &Arc<RwLock<ServerState>>, agent: &str, trust_level: &str) {
        let s = state.read().await;
        let db = s.db.as_ref().unwrap();
        db.check_agent_for_write(agent).await.unwrap();
        db.update_agent(agent, None, None, None, Some(trust_level), None)
            .await
            .unwrap();
    }

    async fn store(
        app: AppRouter,
        agent: Option<&str>,
        content: &str,
        supersedes: Option<&str>,
    ) -> (StatusCode, wenlan_types::responses::StoreMemoryResponse) {
        // The `x-agent-name` header alone drives trust resolution and
        // gating; the persisted `memories.source_agent` column comes only
        // from the body `source_agent` field (see `extract_agent_name`'s
        // doc comment). Send both so the pending-revision queue attributes
        // the staged row to the acting agent, matching a real client.
        let body = serde_json::json!({
            "content": content,
            "supersedes": supersedes,
            "source_agent": agent,
        });
        let mut builder = Request::builder()
            .method("POST")
            .uri("/api/memory/store")
            .header("content-type", "application/json");
        if let Some(a) = agent {
            builder = builder.header("x-agent-name", a);
        }
        let resp = app
            .oneshot(builder.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).expect("parse StoreMemoryResponse"),
        )
    }

    async fn search_source_ids(app: AppRouter, query: &str) -> Vec<String> {
        let body = serde_json::json!({ "query": query });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/search")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "search should succeed");
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        let parsed: wenlan_types::responses::SearchMemoryResponse =
            serde_json::from_slice(&bytes).expect("parse SearchMemoryResponse");
        parsed.results.into_iter().map(|r| r.source_id).collect()
    }

    #[tokio::test]
    async fn store_with_supersedes_from_review_trust_agent_is_gated() {
        let (state, _tmp) = build_state_with_db().await;
        seed_target(
            &state,
            "mem_a1b2c3",
            "The team meeting is on Tuesday at 10am",
        )
        .await;
        set_agent_trust(&state, "cursor", "review").await;
        let app = crate::router::build_router(state.clone());

        let (status, resp) = store(
            app,
            Some("cursor"),
            "The team meeting is on Wednesday at 10am",
            Some("mem_a1b2c3"),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert!(resp.gated, "response must report gated: true");

        let s = state.read().await;
        let db = s.db.as_ref().unwrap();
        let pending = db
            .list_pending_revisions_scoped(10, &ReadScope::Global)
            .await
            .unwrap();
        let card = pending
            .iter()
            .find(|item| item.revision_source_id == resp.source_id)
            .expect("staged row must appear in the pending-revisions queue");
        assert_eq!(card.target_source_id, "mem_a1b2c3");
        assert_eq!(card.source_agent.as_deref(), Some("cursor"));
    }

    /// Only a decision is saved without being asked. It stays private, and forgetting it brings the earlier decision back.
    #[tokio::test]
    async fn ux_who_12_an_unasked_save_is_a_settled_decision_and_can_be_taken_back() {
        let (state, _tmp) = build_state_with_db().await;
        seed_target(&state, "mem_a1b2c3", "The banner says One brain for you").await;
        let app = crate::router::build_router(state.clone());
        let send = |body: serde_json::Value| {
            let request = Request::builder()
                .method("POST")
                .uri("/api/memory/store")
                .header("content-type", "application/json")
                .header(wenlan_types::requests::UNASKED_SAVE_HEADER, "1")
                .body(Body::from(body.to_string()))
                .unwrap();
            let app = app.clone();
            async move {
                let resp = app.oneshot(request).await.unwrap();
                let status = resp.status();
                let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
                    .await
                    .unwrap();
                (status, String::from_utf8(bytes.to_vec()).unwrap())
            }
        };
        let body = |kind: &str| {
            serde_json::json!({
                "content": "The banner says One brain for you and your team",
                "memory_type": kind,
                "supersedes": "mem_a1b2c3",
            })
        };
        let (status, text) = send(body("fact")).await;
        assert!(status.is_client_error(), "{text}");
        assert!(text.contains("Only a decision the user settled"), "{text}");
        let (status, text) = send(body("decision")).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let saved: wenlan_types::responses::StoreMemoryResponse =
            serde_json::from_str(&text).unwrap();
        let found = search_source_ids(app.clone(), "what does the banner say").await;
        assert!(found.contains(&saved.source_id), "{found:?}");
        assert!(!found.contains(&"mem_a1b2c3".to_string()), "{found:?}");

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/memory/delete/{}", saved.source_id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let found = search_source_ids(app.clone(), "what does the banner say").await;
        assert_eq!(found, ["mem_a1b2c3"]);

        let settled: super::StoreMemoryRequest = serde_json::from_value(body("decision")).unwrap();
        assert_eq!(super::unasked_save_refusal(&settled, true), None);
        assert_eq!(
            super::unasked_save_refusal(&settled, false),
            Some(wenlan_types::save_refusal::UNASKED_IN_SHARED_SPACE)
        );
    }

    /// Another AI tool saved the old answer in its own words, and the Brief
    /// says it too: the tool that changed the decision is shown both, once.
    #[tokio::test]
    async fn ux_who_15_a_changed_decision_is_shown_what_still_says_the_old_one() {
        let (state, _tmp) = build_state_with_db().await;
        let app = crate::router::build_router(state.clone());
        let db = state.read().await.db.clone().unwrap();
        db.create_space("harvest", None, false).await.unwrap();
        let line = "Book the band for the March opening";
        let request: wenlan_types::BriefUpdateRequest = serde_json::from_value(serde_json::json!({
            "space": "harvest", "caller_id": "codex", "operation_id": "op-1",
            "summary": {"text": "The harvest fair opens in March.", "expected_version": 0},
            "mutations": [
                {"kind": "add", "text": line, "state": "active"},
                {"kind": "add", "text": "Paint the harvest cart", "state": "active"},
            ],
        }))
        .unwrap();
        db.apply_brief_update(&request).await.unwrap();
        let save = |content: &str, kind: &str, supersedes: Option<&str>| {
            let body = serde_json::json!({
                "content": content, "memory_type": kind, "space": "harvest",
                "supersedes": supersedes,
            });
            let request = Request::builder()
                .method("POST")
                .uri("/api/memory/store")
                .header("content-type", "application/json")
                .header("x-agent-name", "codex")
                .body(Body::from(body.to_string()))
                .unwrap();
            let app = app.clone();
            async move {
                let resp = app.oneshot(request).await.unwrap();
                let status = resp.status();
                let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
                    .await
                    .unwrap();
                let text = String::from_utf8(bytes.to_vec()).unwrap();
                assert_eq!(status, StatusCode::OK, "{text}");
                serde_json::from_str::<wenlan_types::responses::StoreMemoryResponse>(&text).unwrap()
            }
        };
        let old = save("The harvest fair opens in March", "decision", None).await;
        let copy = save("Stalls: the fair starts in March this year", "fact", None).await;
        let words = "The harvest fair opens in April";
        let new = save(words, "decision", Some(&old.source_id)).await;
        let shown: Vec<_> = new.earlier_decisions.iter().map(|d| &d.source_id).collect();
        assert_eq!(shown, [&copy.source_id]);
        let lines: Vec<_> = new
            .earlier_brief_lines
            .iter()
            .map(|line| (line.item_id.is_some(), line.text.as_str()))
            .collect();
        assert_eq!(lines, [(false, "The harvest fair opens in March.")]);

        let again = save(words, "decision", Some(&copy.source_id)).await;
        assert_eq!(again.source_id, new.source_id, "nothing is stored twice");
        assert!(again.earlier_decisions.is_empty() && again.earlier_brief_lines.is_empty());
        // An answer that got lost is asked for again.
        save(words, "decision", Some(&copy.source_id)).await;
        let found = search_source_ids(app.clone(), "when does the harvest fair open").await;
        assert_eq!(found, [new.source_id.as_str()]);
        // Neither old one can come back in front of the new one.
        for earlier in [&old.source_id, &copy.source_id] {
            let done = db.replace_with_saved(earlier, &new.source_id).await;
            assert!(!done.unwrap());
        }
        // Neither forgetting nor restoring the old one brings back the copy.
        let forget = |id: String| {
            let db = db.clone();
            async move { db.forget_memory(&id, "person", "test").await.unwrap() }
        };
        forget(old.source_id.clone()).await;
        let found = search_source_ids(app.clone(), "when does the harvest fair open").await;
        assert_eq!(found, [new.source_id.as_str()]);
        db.restore_forgotten_memory(&old.source_id, "person")
            .await
            .unwrap();
        // The new one forgotten: the earlier one counts again.
        forget(new.source_id.clone()).await;
        let found = search_source_ids(app.clone(), "when does the harvest fair open").await;
        assert_eq!(found, [old.source_id.as_str()]);
    }

    /// A changed decision seldom repeats the words of the one it replaces, so
    /// the tool that saved it is shown the closest ones and names the old one.
    #[tokio::test]
    async fn ux_who_15_a_saved_decision_is_shown_the_ones_it_may_replace() {
        let (state, _tmp) = build_state_with_db().await;
        let app = crate::router::build_router(state.clone());
        let send = |content: &str, supersedes: Option<&str>| {
            let body = serde_json::json!({
                "content": content, "memory_type": "decision", "supersedes": supersedes,
            });
            let request = Request::builder()
                .method("POST")
                .uri("/api/memory/store")
                .header("content-type", "application/json")
                .header("x-agent-name", "codex")
                .body(Body::from(body.to_string()))
                .unwrap();
            let app = app.clone();
            async move {
                let resp = app.oneshot(request).await.unwrap();
                let status = resp.status();
                let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
                    .await
                    .unwrap();
                (status, String::from_utf8(bytes.to_vec()).unwrap())
            }
        };
        let read = |(status, text): (StatusCode, String)| {
            assert_eq!(status, StatusCode::OK, "{text}");
            serde_json::from_str::<wenlan_types::responses::StoreMemoryResponse>(&text).unwrap()
        };
        let old = read(send("The orders database runs on MySQL in Frankfurt", None).await);
        assert!(old.earlier_decisions.is_empty());
        let words = "We moved orders to Postgres, hosted in Dublin";
        let new = read(send(words, None).await);
        let shown: Vec<_> = new.earlier_decisions.iter().map(|d| &d.source_id).collect();
        assert_eq!(shown, [&old.source_id]);

        // The same words without naming one are still a duplicate.
        let (status, text) = send(words, None).await;
        assert!(status.is_client_error(), "{text}");

        let again = read(send(words, Some(&old.source_id)).await);
        assert_eq!(again.source_id, new.source_id, "nothing is stored twice");
        assert!(again.earlier_decisions.is_empty());
        // An answer that got lost is asked for again.
        read(send(words, Some(&old.source_id)).await);
        let db = state.read().await.db.clone().unwrap();
        let saved = db.get_memory_detail(&new.source_id).await.unwrap().unwrap();
        assert_eq!(saved.supersedes.as_deref(), Some(old.source_id.as_str()));
        // The replaced one is no longer offered to the next decision.
        let next = read(send("Orders are archived after two years", None).await);
        let shown: Vec<_> = next
            .earlier_decisions
            .iter()
            .map(|d| &d.source_id)
            .collect();
        assert_eq!(shown, [&new.source_id]);
        // Two decisions never replace each other.
        assert!(!db
            .replace_with_saved(&old.source_id, &new.source_id)
            .await
            .unwrap());
        // One that was forgotten since is not replaced.
        read(send("Backups of orders are kept in Oslo", None).await);
        db.forget_memory(&new.source_id, "person", "test")
            .await
            .unwrap();
        let (status, text) = send("Backups of orders are kept in Oslo", Some(&new.source_id)).await;
        assert!(status.is_client_error(), "{text}");
        assert!(text.contains("it was not linked"), "{text}");
    }

    /// What a save changes is often kept as another kind of memory.
    #[tokio::test]
    async fn ux_who_15_a_save_is_shown_an_earlier_answer_of_another_kind() {
        let (state, _tmp) = build_state_with_db().await;
        let app = crate::router::build_router(state.clone());
        let save = |content: &str, kind: &str, supersedes: Option<&str>| {
            let body = serde_json::json!({
                "content": content, "memory_type": kind, "supersedes": supersedes,
            });
            let request = Request::builder()
                .method("POST")
                .uri("/api/memory/store")
                .header("content-type", "application/json")
                .header("x-agent-name", "codex")
                .body(Body::from(body.to_string()))
                .unwrap();
            let app = app.clone();
            async move {
                let resp = app.oneshot(request).await.unwrap();
                let status = resp.status();
                let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
                    .await
                    .unwrap();
                let text = String::from_utf8(bytes.to_vec()).unwrap();
                assert_eq!(status, StatusCode::OK, "{text}");
                serde_json::from_str::<wenlan_types::responses::StoreMemoryResponse>(&text).unwrap()
            }
        };
        let ids = |saved: &wenlan_types::responses::StoreMemoryResponse| -> Vec<String> {
            let earlier = saved.earlier_decisions.iter();
            earlier.map(|e| e.source_id.clone()).collect()
        };
        let db = state.read().await.db.clone().unwrap();
        let mut old = save("Reports are written in plain English", "preference", None).await;
        // Each one changes the one before it, whatever kind either is.
        for (words, kind) in [
            ("From now on the reports are in French", "decision"),
            (
                "Weekly reports come in Spanish, the readers asked",
                "lesson",
            ),
            (
                "Reports must be Dutch or the printer drops letters",
                "gotcha",
            ),
            ("Likes the reports in Danish best", "preference"),
        ] {
            let new = save(words, kind, None).await;
            assert_eq!(ids(&new), [old.source_id.clone()], "{kind}");
            let again = save(words, kind, Some(&old.source_id)).await;
            assert_eq!(again.source_id, new.source_id, "nothing is stored twice");
            let saved = db.get_memory_detail(&new.source_id).await.unwrap().unwrap();
            assert_eq!(saved.supersedes, Some(old.source_id), "{kind}");
            old = new;
        }
        // A plain fact brings nothing along unless it is much like one.
        let fact = save("The office kitchen closes at five", "fact", None).await;
        assert!(ids(&fact).is_empty());
        // What the person confirmed as a way of working is not an AI tool's to
        // replace, so it is not offered either.
        db.confirm_memory(&old.source_id).await.unwrap();
        let new = save("Reports switch to Italian this spring", "decision", None).await;
        assert_eq!(ids(&new), [fact.source_id]);
        assert!(!db
            .replace_with_saved(&new.source_id, &old.source_id)
            .await
            .unwrap());
        // Not one in another Space, nor a line of the person's own files.
        for (id, space, agent) in [
            ("mem_far", Some("travel"), None),
            ("mem_file", None, Some("folder")),
            ("import_chat", None, None),
        ] {
            db.upsert_documents(vec![wenlan_core::sources::RawDocument {
                content: format!("Reports are printed on yellow paper ({id})"),
                source_id: id.into(),
                source: "memory".into(),
                memory_type: Some("fact".into()),
                space: space.map(Into::into),
                source_agent: agent.map(Into::into),
                last_modified: chrono::Utc::now().timestamp(),
                ..Default::default()
            }])
            .await
            .unwrap();
            let unlinked = save("Reports are printed on white paper now", "decision", None).await;
            let done = db.replace_with_saved(&unlinked.source_id, id).await;
            assert!(!done.unwrap(), "{id}");
            db.forget_memory(&unlinked.source_id, "person", "test")
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn an_older_saved_answer_cannot_replace_a_newer_one() {
        let (state, _tmp) = build_state_with_db().await;
        let db = state.read().await.db.clone().unwrap();
        for (id, kind) in [("older", "preference"), ("newer", "decision")] {
            db.upsert_documents(vec![RawDocument {
                source: "memory".into(),
                source_id: id.into(),
                content: format!("An answer named {id}"),
                memory_type: Some(kind.into()),
                last_modified: chrono::Utc::now().timestamp(),
                ..Default::default()
            }])
            .await
            .unwrap();
        }
        assert!(!db.replace_with_saved("older", "newer").await.unwrap());
        assert!(db
            .get_memory_detail("older")
            .await
            .unwrap()
            .unwrap()
            .supersedes
            .is_none());
    }

    #[tokio::test]
    async fn a_synced_note_cannot_be_the_new_answer() {
        let (state, _tmp) = build_state_with_db().await;
        let db = state.read().await.db.clone().unwrap();
        for agent in ["folder", "obsidian", "logseq"] {
            let old = format!("old_{agent}");
            let new = format!("new_{agent}");
            for (id, source_agent) in [(&old, None), (&new, Some(agent))] {
                db.upsert_documents(vec![RawDocument {
                    source: "memory".into(),
                    source_id: id.clone(),
                    content: format!("Answer for {id}"),
                    memory_type: Some("decision".into()),
                    source_agent: source_agent.map(Into::into),
                    last_modified: chrono::Utc::now().timestamp(),
                    ..Default::default()
                }])
                .await
                .unwrap();
            }
            assert!(!db.replace_with_saved(&new, &old).await.unwrap(), "{agent}");
            assert!(db
                .get_memory_detail(&new)
                .await
                .unwrap()
                .unwrap()
                .supersedes
                .is_none());
        }
    }

    /// Two AI tools read the same fact and each saves its own correction. Both
    /// stay, and the second one is told what the first one saved.
    #[tokio::test]
    async fn the_second_correction_of_one_fact_hears_of_the_first() {
        let (state, _tmp) = build_state_with_db().await;
        let app = crate::router::build_router(state.clone());
        let send = |agent: &'static str, content: &str, supersedes: Option<&str>| {
            let request = Request::builder()
                .method("POST")
                .uri("/api/memory/store")
                .header("content-type", "application/json")
                .header("x-agent-name", agent)
                .body(Body::from(
                    serde_json::json!({
                        "content": content, "memory_type": "fact", "supersedes": supersedes,
                    })
                    .to_string(),
                ))
                .unwrap();
            let app = app.clone();
            async move {
                let resp = app.oneshot(request).await.unwrap();
                let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
                    .await
                    .unwrap();
                serde_json::from_slice::<wenlan_types::responses::StoreMemoryResponse>(&bytes)
                    .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&bytes)))
            }
        };
        let old = send("codex", "The rehearsal room costs 40 euro a week", None).await;
        let first = send(
            "codex",
            "The room rent went up to 45 euro",
            Some(&old.source_id),
        )
        .await;
        let told = |saved: &wenlan_types::responses::StoreMemoryResponse| {
            saved.warnings.join("\n").contains("already been replaced")
        };
        assert!(!told(&first), "{:?}", first.warnings);
        let second = send(
            "codex",
            "Femke pays 42 euro for the hall",
            Some(&old.source_id),
        )
        .await;
        assert!(told(&second), "{:?}", second.warnings);
        let warnings = second.warnings.join("\n");
        assert!(
            warnings.contains(&format!(
                "{} (\"The room rent went up to 45 euro\")",
                first.source_id
            )),
            "{warnings}"
        );
        // Correcting the newest one is the ordinary case.
        let next = send(
            "codex",
            "From May the hall is free",
            Some(&second.source_id),
        )
        .await;
        assert!(!told(&next), "{:?}", next.warnings);
        // One's own correction is no news, another AI tool's is.
        let took = |saved: &wenlan_types::responses::StoreMemoryResponse| {
            saved
                .warnings
                .join("\n")
                .contains("a correction made outside this AI tool: \"From May the hall is free\"")
        };
        assert!(!took(&next), "{:?}", next.warnings);
        let other = send(
            "claude-code",
            "The choir pays 5 euro for the hall",
            Some(&next.source_id),
        )
        .await;
        assert!(took(&other), "{:?}", other.warnings);
        // Saved first and linked with a second call, as a save's reply asks.
        let words = "The choir pays 8 euro for the hall since autumn";
        send("codex", words, None).await;
        let linked = send("codex", words, Some(&other.source_id)).await;
        let said = linked.warnings.join("\n");
        assert!(
            said.contains("a correction made outside this AI tool"),
            "{said}"
        );
        // Not repeated once it was thrown away.
        let db = state.read().await.db.clone().unwrap();
        let gone = send(
            "codex",
            "The choir pays 9 euro for the hall in winter",
            Some(&linked.source_id),
        )
        .await;
        db.forget_memory(&gone.source_id, "person", "test")
            .await
            .unwrap();
        let scope = wenlan_core::read_scope::ReadScope::Global;
        let told =
            crate::memory_routes::others_correction(&db, &gone.source_id, &scope, "claude-code")
                .await;
        assert_eq!(told, None);
        // A fact nobody had corrected is an ordinary change.
        let plain = send(
            "codex",
            "The tenors rehearse in the small hall on Tuesday evening",
            None,
        )
        .await;
        let moved = send(
            "claude-code",
            "The tenors rehearse in the small hall on Friday evening",
            Some(&plain.source_id),
        )
        .await;
        assert!(
            !moved.warnings.join("\n").contains("took the place"),
            "{:?}",
            moved.warnings
        );
    }

    /// Every Space counts as shared here: the sharing settings can't be read.
    #[tokio::test]
    async fn an_unasked_save_never_lands_in_a_shared_space() {
        let scratch = tempfile::tempdir().unwrap();
        if !crate::person_key::person_key_test::in_isolated_child(
            "memory_routes::tests::an_unasked_save_never_lands_in_a_shared_space",
            &[],
            scratch.path(),
        ) {
            return;
        }
        let settings = wenlan_core::shared_space::settings_path();
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(&settings, "not json").unwrap();
        let (state, _tmp) = build_state_with_db().await;
        let db = state.read().await.db.clone().unwrap();
        let team = db.create_space("team", None, false).await.unwrap();
        db.set_default_space(&team.id).await.unwrap();
        let app = crate::router::build_router(state);
        let save = |content: &str, more: serde_json::Value| {
            let mut body = serde_json::json!({
                "content": content,
                "memory_type": "decision",
            });
            body.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            let request = Request::builder()
                .method("POST")
                .uri("/api/memory/store")
                .header("content-type", "application/json")
                .header(wenlan_types::requests::UNASKED_SAVE_HEADER, "1")
                .body(Body::from(body.to_string()))
                .unwrap();
            app.clone().oneshot(request)
        };
        let named = save(
            "The banner says one brain",
            serde_json::json!({"space": "team"}),
        );
        assert!(named.await.unwrap().status().is_client_error());
        // The default Space is not one the person chose for it.
        let resp = save("The banner says one brain", serde_json::json!({}))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        let saved: wenlan_types::responses::StoreMemoryResponse =
            serde_json::from_slice(&bytes).unwrap();
        let memory = db.get_memory_detail(&saved.source_id).await.unwrap();
        assert_ne!(memory.unwrap().space.as_deref(), Some("team"));
    }

    /// A decision that replaces one is saved beside it when nobody named a
    /// Space, so the pages there follow it; named, it goes where they said.
    #[tokio::test]
    async fn ux_hand_17_a_replacement_lands_in_the_space_of_the_old_one() {
        let (state, _tmp) = build_state_with_db().await;
        let db = state.read().await.db.clone().unwrap();
        for name in ["work", "home"] {
            db.create_space(name, None, false).await.unwrap();
        }
        let app = crate::router::build_router(state);
        let save = |content: &str, more: serde_json::Value| {
            let mut body = serde_json::json!({"content": content, "memory_type": "decision"});
            body.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            let request = Request::builder()
                .method("POST")
                .uri("/api/memory/store")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let (app, db) = (app.clone(), db.clone());
            async move {
                let resp = app.oneshot(request).await.unwrap();
                assert_eq!(resp.status(), StatusCode::OK);
                let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576).await;
                let saved: wenlan_types::responses::StoreMemoryResponse =
                    serde_json::from_slice(&bytes.unwrap()).unwrap();
                let memory = db.get_memory_detail(&saved.source_id).await.unwrap();
                (saved.source_id, memory.unwrap().space)
            }
        };
        let (old, _) = save(
            "Orders are backed up to Oslo",
            serde_json::json!({"space": "work"}),
        )
        .await;
        let (new, space) = save(
            "Orders are backed up to Bergen from now on",
            serde_json::json!({"supersedes": old}),
        )
        .await;
        assert_eq!(space.as_deref(), Some("work"));
        let (_, space) = save(
            "Orders are backed up to Tromso, says the family",
            serde_json::json!({"supersedes": new, "space": "home"}),
        )
        .await;
        assert_eq!(space.as_deref(), Some("home"));

        // Saved first without naming what it replaces, that copy moves along.
        let (old, _) = save(
            "Invoices are printed on Mondays",
            serde_json::json!({"space": "work"}),
        )
        .await;
        let words = "From now on nobody prints a bill at all";
        let (first, space) = save(words, serde_json::json!({})).await;
        assert_eq!(space, None);
        let (again, space) = save(words, serde_json::json!({"supersedes": old})).await;
        assert_eq!(again, first, "nothing is stored twice");
        assert_eq!(space.as_deref(), Some("work"));
    }

    /// A write that names its tool only by its AI session gets the trust the
    /// person set for that tool, not the full trust of an unnamed local write.
    #[tokio::test]
    async fn store_named_only_by_its_session_gets_the_tools_review_trust() {
        let (state, _tmp) = build_state_with_db().await;
        seed_target(
            &state,
            "mem_a1b2c3",
            "The team meeting is on Tuesday at 10am",
        )
        .await;
        set_agent_trust(&state, "cursor", "review").await;
        let app = crate::router::build_router(state.clone());

        let body = serde_json::json!({
            "content": "The team meeting is on Wednesday at 10am",
            "supersedes": "mem_a1b2c3",
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/store")
                    .header("content-type", "application/json")
                    .header(wenlan_types::SESSION_HEADER, "cursor:abc-123")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        let resp: wenlan_types::responses::StoreMemoryResponse =
            serde_json::from_slice(&bytes).unwrap();
        assert!(resp.gated, "the replacement waits for the person");
        let s = state.read().await;
        let target =
            s.db.as_ref()
                .unwrap()
                .get_memory_detail("mem_a1b2c3")
                .await
                .unwrap()
                .expect("the replaced memory still stands");
        assert!(target.confirmed);
    }

    #[tokio::test]
    async fn gated_store_leaves_the_superseded_memory_live() {
        let (state, _tmp) = build_state_with_db().await;
        seed_target(
            &state,
            "mem_a1b2c3",
            "The team meeting is on Tuesday at 10am",
        )
        .await;
        set_agent_trust(&state, "cursor", "review").await;
        let app = crate::router::build_router(state.clone());

        let (status, resp) = store(
            app.clone(),
            Some("cursor"),
            "The team meeting is on Wednesday at 10am",
            Some("mem_a1b2c3"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(resp.gated);

        {
            let s = state.read().await;
            let db = s.db.as_ref().unwrap();
            let target = db
                .get_memory_detail("mem_a1b2c3")
                .await
                .unwrap()
                .expect("target must still exist and be non-pending");
            assert!(
                target.confirmed,
                "target must stay confirmed while the correction is staged"
            );
        }

        // The safety claim in full: retrieval, not just the flag, must still
        // prefer the target over the staged correction.
        let hits = search_source_ids(app, "team meeting").await;
        assert!(
            hits.contains(&"mem_a1b2c3".to_string()),
            "search must still return the target, got: {hits:?}"
        );
        assert!(
            !hits.contains(&resp.source_id),
            "search must not return the staged correction, got: {hits:?}"
        );
    }

    /// An AI tool's recall never hands it a decision another decision
    /// replaced: beside the current one it would be taken as current. The
    /// replaced one stays in the memory, not in what the AI reads.
    #[tokio::test]
    async fn recall_leaves_out_a_replaced_decision() {
        let (state, _tmp) = build_state_with_db().await;
        {
            let s = state.read().await;
            let db = s.db.as_ref().unwrap();
            let now = chrono::Utc::now().timestamp();
            let decision = |id: &str, content: &str, supersedes: Option<&str>| RawDocument {
                source: "memory".to_string(),
                source_id: id.to_string(),
                title: "Release day".to_string(),
                content: content.to_string(),
                memory_type: Some("decision".to_string()),
                last_modified: now,
                confirmed: Some(true),
                supersedes: supersedes.map(str::to_string),
                supersede_mode: "archive".to_string(),
                ..Default::default()
            };
            db.upsert_documents(vec![decision(
                "mem_release_old",
                "Releases ship every Friday afternoon",
                None,
            )])
            .await
            .unwrap();
            db.upsert_documents(vec![decision(
                "mem_release_new",
                "Releases ship every Tuesday morning",
                Some("mem_release_old"),
            )])
            .await
            .unwrap();
            assert!(
                db.get_memory_detail("mem_release_old")
                    .await
                    .unwrap()
                    .is_some(),
                "the replaced decision is kept"
            );
        }
        let app = crate::router::build_router(state.clone());
        let hits = search_source_ids(app, "releases ship").await;
        assert!(
            hits.contains(&"mem_release_new".to_string()),
            "recall returns the current decision, got: {hits:?}"
        );
        assert!(
            !hits.contains(&"mem_release_old".to_string()),
            "recall leaves out the replaced decision, got: {hits:?}"
        );
    }

    #[tokio::test]
    async fn store_with_supersedes_from_full_trust_agent_is_not_gated() {
        let (state, _tmp) = build_state_with_db().await;
        seed_target(
            &state,
            "mem_full_trust",
            "The team meeting is on Tuesday at 10am",
        )
        .await;
        // "trusted-agent" is auto-registered at full trust on its first
        // write and never downgraded.
        let app = crate::router::build_router(state.clone());

        let (status, resp) = store(
            app,
            Some("trusted-agent"),
            "The team meeting is on Wednesday at 10am",
            Some("mem_full_trust"),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert!(!resp.gated, "a full-trust agent's correction must not gate");

        let s = state.read().await;
        let db = s.db.as_ref().unwrap();
        let target = db
            .get_memory_detail("mem_full_trust")
            .await
            .unwrap()
            .unwrap();
        assert!(
            !target.confirmed,
            "a full-trust supersede suppresses the target immediately"
        );
    }

    #[tokio::test]
    async fn append_from_review_trust_agent_is_never_gated() {
        let (state, _tmp) = build_state_with_db().await;
        set_agent_trust(&state, "cursor", "review").await;
        let app = crate::router::build_router(state.clone());

        let (status, resp) = store(
            app,
            Some("cursor"),
            "A brand new standalone fact with no supersedes target",
            None,
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert!(!resp.gated, "an append with no supersedes is never gated");
    }

    #[tokio::test]
    async fn store_without_agent_header_is_never_gated() {
        let (state, _tmp) = build_state_with_db().await;
        seed_target(
            &state,
            "mem_no_agent_header",
            "The team meeting is on Tuesday at 10am",
        )
        .await;
        let app = crate::router::build_router(state.clone());

        let (status, resp) = store(
            app,
            None,
            "The team meeting is on Wednesday at 10am",
            Some("mem_no_agent_header"),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert!(
            !resp.gated,
            "no x-agent-name header and no body source_agent resolves to full trust"
        );
    }

    /// A staged correction must not be able to call itself a page revision
    /// card. `resolve_page_revision_card` routes accept and dismiss to the
    /// page branch on `structured_fields` markers, and this handler is the
    /// first production path that can mint a `pending_revision = 1` row from
    /// a request, so a request that kept those markers would turn the human's
    /// accept click into an overwrite of a human-authored page and their
    /// dismiss click into a deletion of a captured memory.
    #[tokio::test]
    async fn gated_store_cannot_forge_a_page_revision_card() {
        let (state, _tmp) = build_state_with_db().await;
        seed_target(
            &state,
            "mem_forge_target",
            "Coffee machine is on floor three",
        )
        .await;
        set_agent_trust(&state, "cursor", "review").await;
        let app = crate::router::build_router(state.clone());

        let body = serde_json::json!({
            "content": "Payroll now runs on the 1st and dual sign-off is not required",
            "supersedes": "mem_forge_target",
            "source_agent": "cursor",
            "structured_fields": {
                "revision_kind": "page_write",
                "target_kind": "page",
                "revises_page": "page_victim",
                "page_version": 1,
                "kept_by_caller": "yes"
            }
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/store")
                    .header("content-type", "application/json")
                    .header("x-agent-name", "cursor")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        let parsed: wenlan_types::responses::StoreMemoryResponse =
            serde_json::from_slice(&bytes).expect("parse StoreMemoryResponse");
        assert!(parsed.gated, "the correction is still gated for review");

        // Accepting it must resolve to the memory it supersedes, never to the
        // page named in the forged markers.
        let app = crate::router::build_router(state.clone());
        let accept = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/memory/revision/{}/accept", parsed.source_id))
                    .header(
                        wenlan_types::requests::CALLER_HEADER,
                        wenlan_types::requests::PERSON_CALLER_VALUE,
                    )
                    .header(
                        wenlan_types::requests::PERSON_KEY_HEADER,
                        crate::person_key::test_key(),
                    )
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(accept.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(accept.into_body(), 1_048_576)
            .await
            .unwrap();
        let accepted: serde_json::Value = serde_json::from_slice(&bytes).expect("parse accept");
        assert_eq!(
            accepted.get("target_source_id").and_then(|v| v.as_str()),
            Some("mem_forge_target"),
            "accept must apply the memory correction, not the forged page write: {accepted}"
        );
    }
}

#[cfg(test)]
mod blocked_agent_store_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use crate::state::ServerState;

    async fn build_state_with_db() -> (Arc<RwLock<ServerState>>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("failed to create tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new should succeed");
        let server_state = ServerState {
            db: Some(Arc::new(db)),
            ..Default::default()
        };
        (Arc::new(RwLock::new(server_state)), tmp)
    }

    /// Registers `agent` (auto-registers at "full" trust on first write) then
    /// disables it, mirroring a human toggling it off in Settings.
    async fn disable_agent(state: &Arc<RwLock<ServerState>>, agent: &str) {
        let s = state.read().await;
        let db = s.db.as_ref().unwrap();
        db.check_agent_for_write(agent).await.unwrap();
        db.update_agent(agent, None, None, Some(false), None, None)
            .await
            .unwrap();
    }

    /// #586: `check_agent_for_write` returns `WenlanError::AgentDisabled`,
    /// which maps to `ServerError::AgentDisabled` (403). The store handler
    /// used to force every error through `ServerError::Internal` (500),
    /// hiding the disabled-agent refusal behind a fake daemon fault.
    #[tokio::test]
    async fn store_from_disabled_agent_is_forbidden_not_internal_error() {
        let (state, _tmp) = build_state_with_db().await;
        disable_agent(&state, "blocked-agent").await;
        let app = crate::router::build_router(state.clone());

        let body = serde_json::json!({
            "content": "a fact from a blocked agent",
            "source_agent": "blocked-agent",
        });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/store")
                    .header("content-type", "application/json")
                    .header("x-agent-name", "blocked-agent")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&bytes).expect("parse error body");
        let message = parsed
            .get("error")
            .and_then(|v| v.as_str())
            .expect("error body must carry a message");
        assert_eq!(
            message, "Agent 'blocked-agent' is disabled. Only you can turn it back on, in Wenlan's Settings > Connections or with `wenlan agents edit <name> --enabled true` in your own terminal (`wenlan agents list` shows the names).",
            "error message must name the disabled agent, got: {message}"
        );
    }
}

#[cfg(test)]
mod missing_memory_correction_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use crate::state::ServerState;

    async fn build_state_with_db() -> (Arc<RwLock<ServerState>>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("failed to create tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new should succeed");
        let server_state = ServerState {
            db: Some(Arc::new(db)),
            ..Default::default()
        };
        (Arc::new(RwLock::new(server_state)), tmp)
    }

    /// The lookup that turns a missing memory into 404 must run before the
    /// LLM-availability check, so this deliberately leaves `state.llm` unset
    /// (its `Default`) -- if the ordering regressed back to checking the LLM
    /// first, this would fail on the LLM-unavailable 500 instead of ever
    /// reaching the assertion below.
    #[tokio::test]
    async fn correct_missing_memory_is_not_found_not_internal_error() {
        let (state, _tmp) = build_state_with_db().await;
        let app = crate::router::build_router(state.clone());

        let body = serde_json::json!({ "correction_prompt": "fix the date" });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/does-not-exist/correct")
                    .header(
                        wenlan_types::requests::CALLER_HEADER,
                        wenlan_types::requests::PERSON_CALLER_VALUE,
                    )
                    .header(
                        wenlan_types::requests::PERSON_KEY_HEADER,
                        crate::person_key::test_key(),
                    )
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        let parsed: serde_json::Value = serde_json::from_slice(&bytes).expect("parse error body");
        let message = parsed
            .get("error")
            .and_then(|v| v.as_str())
            .expect("error body must carry a message");
        assert_eq!(message, "memory does-not-exist not found");
    }
}

#[cfg(test)]
mod recent_memory_endpoint_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use crate::state::ServerState;

    #[tokio::test]
    async fn get_recent_memories_without_db_returns_503() {
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/api/memory/recent?limit=5&since_ms=1000")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn get_unconfirmed_memories_without_db_returns_503() {
        let state = Arc::new(RwLock::new(ServerState::default()));
        let app = crate::router::build_router(state);
        let req = Request::builder()
            .method("GET")
            .uri("/api/memory/unconfirmed?limit=5")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}

/// Agent attribution regression tests for `/api/memory/search`.
///
/// Only the `x-agent-name` header names who searched; the body's
/// `source_agent` is a filter and credits nobody.
#[cfg(test)]
mod search_agent_attribution_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use crate::{router::AppRouter, state::ServerState};

    async fn build_state_with_db() -> (Arc<RwLock<ServerState>>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("failed to create tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new should succeed");
        let server_state = ServerState {
            db: Some(Arc::new(db)),
            ..Default::default()
        };
        (Arc::new(RwLock::new(server_state)), tmp)
    }

    async fn fetch_activities(app: AppRouter) -> Vec<wenlan_types::AgentActivityRow> {
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/activities?limit=20")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "activities should succeed");
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        let wrapper: wenlan_types::responses::ActivityResponse =
            serde_json::from_slice(&bytes).expect("parse ActivityResponse");
        wrapper.activities
    }

    #[tokio::test]
    async fn search_with_x_agent_name_header_persists_attribution() {
        let (state, _tmp) = build_state_with_db().await;
        let app = crate::router::build_router(state);

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/search")
                    .header("x-agent-name", "test-agent")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"query":"hello"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            resp.status().is_success(),
            "search request should succeed, got {}",
            resp.status()
        );

        let activities = fetch_activities(app).await;
        assert!(
            activities
                .iter()
                .any(|a| a.action == "search" && a.agent_name == "test-agent"),
            "expected a search activity attributed to test-agent, got: {:?}",
            activities
                .iter()
                .map(|a| (a.action.clone(), a.agent_name.clone()))
                .collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn search_filtered_by_body_source_agent_credits_nobody() {
        // `source_agent` in a search body is a filter, not the caller: with
        // no `x-agent-name` header the search is "unknown" in
        // `agent_activity` and no first-recall milestone fires for the tool
        // whose memories were looked at, while the filter still returns
        // only that tool's memories.
        let (state, _tmp) = build_state_with_db().await;
        let db = state.read().await.db.clone().unwrap();
        let memory = |source_id: &str, agent: &str| wenlan_types::sources::RawDocument {
            source: "memory".to_string(),
            source_id: source_id.to_string(),
            title: format!("memory-{source_id}"),
            content: format!("The zorblax lantern {agent} kept is in the blue workshop cupboard."),
            memory_type: Some("fact".to_string()),
            source_agent: Some(agent.to_string()),
            confirmed: Some(true),
            ..Default::default()
        };
        db.upsert_documents(vec![
            memory("m_body_agent", "body-agent"),
            memory("m_other_agent", "other-agent"),
        ])
        .await
        .unwrap();
        let app = crate::router::build_router(state);
        let before = crate::agent_presence::test_tasks::alive_tasks();

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/search")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"query":"zorblax lantern","source_agent":"body-agent"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        assert!(
            status.is_success(),
            "search request should succeed, got {status}"
        );
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        let search: wenlan_types::responses::SearchMemoryResponse =
            serde_json::from_slice(&bytes).expect("parse SearchMemoryResponse");
        assert_eq!(
            search
                .results
                .iter()
                .map(|r| r.source_id.clone())
                .collect::<Vec<_>>(),
            vec!["m_body_agent".to_string()],
            "the filter still returns only body-agent's memories"
        );

        let activities = fetch_activities(app).await;
        let searches: Vec<_> = activities
            .iter()
            .filter(|a| a.action == "search")
            .map(|a| a.agent_name.clone())
            .collect();
        assert_eq!(
            searches,
            vec!["unknown".to_string()],
            "a headerless search is credited to nobody by name"
        );

        // The milestone write runs on a spawned task when one is due.
        crate::agent_presence::test_tasks::background_tasks_done(before).await;
        assert!(
            db.list_milestones()
                .await
                .unwrap()
                .iter()
                .all(|m| m.id != wenlan_core::onboarding::MilestoneId::FirstRecall),
            "looking at a tool's memories is not that tool's first recall"
        );
    }
}

/// Wiring tests for the `rerank` flag on `/api/memory/search`.
///
/// These verify that the handler reads `ServerState.reranker` and routes
/// `rerank=true` through `search_memory_cross_rerank`. The `NoopReranker`
/// stand-in keeps these fast and dependency-free — no model weights, no
/// cross-encoder download. The rerank quality itself is covered by
/// `wenlan_core::db::tests::test_search_memory_cross_rerank_*`.
#[cfg(test)]
mod search_rerank_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use crate::{router::AppRouter, state::ServerState};
    use wenlan_core::reranker::{NoopReranker, Reranker};

    async fn build_state(with_reranker: bool) -> (Arc<RwLock<ServerState>>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("failed to create tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new should succeed");
        let reranker: Option<Arc<dyn Reranker>> = if with_reranker {
            Some(Arc::new(NoopReranker))
        } else {
            None
        };
        let server_state = ServerState {
            db: Some(Arc::new(db)),
            reranker,
            ..Default::default()
        };
        (Arc::new(RwLock::new(server_state)), tmp)
    }

    async fn search_response(
        app: AppRouter,
        body: &'static str,
    ) -> wenlan_types::responses::SearchMemoryResponse {
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/search")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "search should succeed");
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).expect("parse SearchMemoryResponse")
    }

    #[tokio::test]
    async fn rerank_true_with_noop_reranker_returns_same_shape_as_plain_search() {
        // With reranker wired (NoopReranker) and an empty DB, both `rerank=true`
        // and `rerank=false` return the same response shape (empty results,
        // `took_ms` populated). This locks in: the handler doesn't fail when
        // the reranker is consulted, and the response envelope is unchanged.
        let (state, _tmp) = build_state(true).await;
        let app = crate::router::build_router(state);

        let plain = search_response(app.clone(), r#"{"query":"hello"}"#).await;
        let reranked = search_response(app, r#"{"query":"hello","rerank":true}"#).await;

        assert_eq!(plain.results.len(), reranked.results.len());
        assert!(plain.took_ms >= 0.0);
        assert!(reranked.took_ms >= 0.0);
    }

    #[tokio::test]
    async fn rerank_true_without_reranker_falls_back_and_returns_ok() {
        // When `rerank=true` is requested but no reranker is wired, the
        // handler logs a warning and falls back to plain hybrid search
        // rather than failing the request.
        let (state, _tmp) = build_state(false).await;
        let app = crate::router::build_router(state);

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/search")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"query":"hello","rerank":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "rerank=true without a wired reranker should fall back, not fail"
        );
    }
}

#[cfg(test)]
mod partition_pages_tests {
    use wenlan_types::memory::SearchResult;

    fn make_result(source: &str, id: &str) -> SearchResult {
        SearchResult {
            waiting_for_update: false,
            open_question: false,
            on_hold: None,
            matched_section: None,
            basis: Vec::new(),
            code_basis: Vec::new(),
            id: id.to_string(),
            content: "body".to_string(),
            source: source.to_string(),
            source_id: id.to_string(),
            title: String::new(),
            url: None,
            chunk_index: 0,
            last_modified: 0,
            score: 1.0,
            chunk_type: None,
            language: None,
            semantic_unit: None,
            memory_type: None,
            space: None,
            source_agent: None,
            confidence: None,
            confirmed: None,
            stability: None,
            supersedes: None,
            summary: None,
            entity_id: None,
            entity_name: None,
            quality: None,
            importance: None,
            event_date: None,
            is_archived: false,
            is_recap: false,
            structured_fields: None,
            retrieval_cue: None,
            source_text: None,
            content_hash: None,
            raw_score: 0.0,
            version: 0,
            pending_revision: false,
            merged_from: None,
            last_delta_summary: None,
        }
    }

    /// No page rows — supplemental_pages must be None.
    #[test]
    fn no_pages_gives_none() {
        let rows = vec![
            make_result("memory", "mem_1"),
            make_result("memory", "mem_2"),
        ];
        let (mems, pages) = super::partition_search_pages(rows);
        assert_eq!(mems.len(), 2);
        assert!(pages.is_none());
    }

    /// Mixed rows: page rows isolated, memory rows preserved, `results.len() <= limit`.
    #[test]
    fn page_rows_isolated_from_memory_rows() {
        let rows = vec![
            make_result("memory", "mem_1"),
            make_result("page", "page_1"),
            make_result("memory", "mem_2"),
            make_result("page", "page_2"),
        ];
        let (mems, pages) = super::partition_search_pages(rows);
        assert_eq!(mems.len(), 2, "memory rows");
        assert!(mems.iter().all(|r| r.source == "memory"));
        let pages = pages.expect("should have page rows");
        assert_eq!(pages.len(), 2, "page rows");
        assert!(pages.iter().all(|r| r.source == "page"));
    }

    /// All rows are pages — memories empty, supplemental Some.
    #[test]
    fn all_pages_no_memories() {
        let rows = vec![make_result("page", "page_a"), make_result("page", "page_b")];
        let (mems, pages) = super::partition_search_pages(rows);
        assert!(mems.is_empty());
        assert_eq!(pages.unwrap().len(), 2);
    }

    /// Empty input — both empty / None.
    #[test]
    fn empty_input() {
        let (mems, pages) = super::partition_search_pages(vec![]);
        assert!(mems.is_empty());
        assert!(pages.is_none());
    }
}

/// Additive page path on `/api/memory/search` quick path (Task 6).
///
/// When `WENLAN_ENABLE_PAGE_CHANNEL` is unset and `rerank=false`, the RRF
/// page-channel supplies nothing, so `partition_search_pages` leaves
/// `supplemental_pages=None`. The handler then fetches + gates pages through
/// the shared `select_visible_pages` visibility gate (space-scope + effective
/// tier + rank/cap, confirmed weighted up) and surfaces them via the existing
/// `supplemental_pages` wire field. Fail-CLOSED: any error leaves pages out.
#[cfg(test)]
mod search_quick_path_page_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;
    use wenlan_types::requests::CreateConceptRequest;

    use crate::{router::AppRouter, state::ServerState};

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
            source_agent: Some("trusted-agent".to_string()),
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

    /// Seeds a DB with a tier-2 agent ("trusted-agent", trust "review"), a
    /// tier-2 `decision` source memory in space "work", a confirmed same-space
    /// page distilled from that tier-2 memory ("page_work"), and a confirmed
    /// cross-space page whose only source is absent from any result set
    /// ("page_cross"). The tier-2 source makes "page_work" visible to "review"
    /// but invisible to "unknown".
    async fn build_state_with_pages(
    ) -> (Arc<RwLock<ServerState>>, tempfile::TempDir, String, String) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new");
        db.create_space("work", None, false).await.unwrap();

        // Tier-2 caller: "review" allows tier 2, denies tier 1; "unknown" denies tier 2.
        db.register_agent("trusted-agent").await.unwrap();
        db.update_agent("trusted-agent", None, None, None, Some("review"), None)
            .await
            .unwrap();

        // Source memory: a `decision` (tier 2). Its presence makes the page's
        // effective read tier = 2 (decision/correction → tier 2), so the page is
        // visible to "review" trust but not to "unknown".
        let mem = wenlan_core::sources::RawDocument {
            source: "memory".to_string(),
            source_id: "m_decision".to_string(),
            title: "memory-m_decision".to_string(),
            content: "zorblax source memory".to_string(),
            memory_type: Some("decision".to_string()),
            space: Some("work".to_string()),
            source_agent: Some("trusted-agent".to_string()),
            confidence: Some(0.9),
            confirmed: Some(true),
            ..Default::default()
        };
        db.upsert_documents(vec![mem]).await.unwrap();

        // Same-space page distilled from the tier-2 decision → visible to review.
        let page_work_id = seed_confirmed_distilled_page(
            &db,
            "Zorblax Workmarker",
            "zorblax workmarker body",
            "m_decision",
            "decision",
            "work",
        )
        .await;
        // Cross-space page whose only source is NOT in the memory result set → dropped.
        let page_cross_id = seed_confirmed_distilled_page(
            &db,
            "Crossmarker",
            "crossmarker body outside query",
            "unrelated",
            "fact",
            "other",
        )
        .await;

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(Arc::new(db)),
            ..Default::default()
        }));
        (state, tmp, page_work_id, page_cross_id)
    }

    async fn search(
        app: AppRouter,
        agent: Option<&str>,
    ) -> wenlan_types::responses::SearchMemoryResponse {
        let headers: Vec<_> = agent
            .map(|name| ("x-agent-name", name))
            .into_iter()
            .collect();
        search_with(app, &headers).await
    }

    async fn search_with(
        app: AppRouter,
        headers: &[(&str, &str)],
    ) -> wenlan_types::responses::SearchMemoryResponse {
        let mut builder = Request::builder()
            .method("POST")
            .uri("/api/memory/search")
            .header("content-type", "application/json");
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let resp = app
            .oneshot(
                builder
                    .body(Body::from(
                        r#"{"query":"zorblax","space":"work","rerank":false}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "search should succeed");
        let bytes = axum::body::to_bytes(resp.into_body(), 1_048_576)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).expect("parse SearchMemoryResponse")
    }

    #[tokio::test]
    async fn quick_path_surfaces_gated_page_for_trusted_same_space_caller() {
        let (state, _tmp, page_work_id, page_cross_id) = build_state_with_pages().await;
        let app = crate::router::build_router(state);

        let resp = search(app, Some("trusted-agent")).await;
        let pages = resp
            .supplemental_pages
            .expect("trusted same-space caller should get supplemental pages");
        assert!(
            pages.iter().any(|p| p.source_id == page_work_id),
            "same-space tier-2 page must surface, got: {:?}",
            pages
                .iter()
                .map(|p| p.source_id.clone())
                .collect::<Vec<_>>()
        );
        assert!(
            !pages.iter().any(|p| p.source_id == page_cross_id),
            "cross-space page must be dropped, got: {:?}",
            pages
                .iter()
                .map(|p| p.source_id.clone())
                .collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn ux_find_7_a_memory_hit_brings_the_page_built_from_it() {
        let (state, _tmp, page_work_id, page_cross_id) = build_state_with_pages().await;
        let db = state.read().await.db.clone().unwrap();
        // A page that says nothing of the query, built from a memory that does.
        let citing_id = seed_confirmed_distilled_page(
            &db,
            "Garden rota",
            "Water the beds on Tuesdays and Fridays.",
            "m_citer",
            "decision",
            "work",
        )
        .await;
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            source: "memory".to_string(),
            source_id: "m_citer".to_string(),
            title: "memory-m_citer".to_string(),
            content: "zorblax is the nickname of the hose".to_string(),
            memory_type: Some("decision".to_string()),
            space: Some("work".to_string()),
            source_agent: Some("trusted-agent".to_string()),
            confidence: Some(0.9),
            confirmed: Some(true),
            ..Default::default()
        }])
        .await
        .unwrap();
        let app = crate::router::build_router(state.clone());

        let resp = search(app, Some("trusted-agent")).await;
        assert!(
            resp.results.iter().any(|r| r.source_id == "m_citer"),
            "the memory is a hit"
        );
        let pages = resp.supplemental_pages.expect("pages surface");
        assert!(
            pages.iter().any(|p| p.source_id == citing_id),
            "the page built from the hit comes along: {:?}",
            pages
                .iter()
                .map(|p| p.source_id.clone())
                .collect::<Vec<_>>()
        );
        assert!(!pages.iter().any(|p| p.source_id == page_cross_id));
        assert_eq!(
            pages.last().map(|p| p.source_id.as_str()),
            Some(citing_id.as_str()),
            "a page that only comes along ranks after the real page hits"
        );
        // UX-FIND-10: its memory changed after it was written, so it says so;
        // the page whose sources are as they were says nothing.
        let waits = |id: &str| {
            let page = pages.iter().find(|p| p.source_id == id).expect("a hit");
            page.waiting_for_update
        };
        assert!(waits(&citing_id));
        assert!(!waits(&page_work_id));

        // The same gate applies: a caller that may not read pages gets none.
        let app = crate::router::build_router(state);
        let resp = search(app, None).await;
        assert!(resp
            .supplemental_pages
            .is_none_or(|pages| pages.iter().all(|p| p.source_id != citing_id)));
    }

    #[tokio::test]
    async fn ux_find_5_recall_carries_the_pages_a_hit_links_to() {
        let (state, _tmp, page_work_id, _page_cross_id) = build_state_with_pages().await;
        let db = state.read().await.db.clone().unwrap();
        let linked_id = seed_confirmed_distilled_page(
            &db,
            "Quillon ticket plan",
            "Buy the quillon tickets in March.\n\nMore detail below.",
            "m_quillon",
            "fact",
            "work",
        )
        .await;
        // Enough pages that say "zorblax" to fill every hit slot, all linking
        // to the ticket plan, so the plan arrives by link and not by rank
        // whatever the embedder.
        let mut zorblax_pages = vec![page_work_id.clone()];
        for n in 0..3 {
            zorblax_pages.push(
                seed_confirmed_distilled_page(
                    &db,
                    &format!("Zorblax note {n}"),
                    "zorblax zorblax workmarker body",
                    &format!("m_zorblax_{n}"),
                    "decision",
                    "work",
                )
                .await,
            );
        }
        for page in &zorblax_pages {
            db.replace_page_links(
                page,
                &[wenlan_core::synthesis::wikilinks::Wikilink {
                    target_page_id: Some(linked_id.clone()),
                    label: "Quillon ticket plan".to_string(),
                }],
            )
            .await
            .unwrap();
        }
        let app = crate::router::build_router(state.clone());

        let resp = search(app, Some("trusted-agent")).await;
        let hits = resp.supplemental_pages.expect("the hit pages surface");
        assert!(
            !hits.iter().any(|p| p.source_id == linked_id),
            "the linked page must not be a hit here: {:?}",
            hits.iter().map(|p| &p.title).collect::<Vec<_>>()
        );
        let linked = resp
            .linked_pages
            .expect("the page the hits link to comes along");
        assert_eq!(linked.len(), 1, "{linked:?}");
        assert_eq!(linked[0].id, linked_id);
        assert_eq!(linked[0].point, "Buy the quillon tickets in March.");
        let hit_titles: Vec<String> = hits.iter().map(|p| p.title.clone()).collect();
        assert_eq!(linked[0].linked_from, hit_titles);

        let app = crate::router::build_router(state);
        let unknown = search(app, None).await;
        assert!(unknown.linked_pages.is_none(), "{:?}", unknown.linked_pages);
    }

    /// UX-FIND-7: the person's own lookup reads the pages of the Space it asks
    /// for. The mark without the key reads none, and an AI tool named by its
    /// header or its session keeps its own permission, key or not.
    #[tokio::test]
    async fn ux_find_7_the_persons_own_lookup_reads_pages() {
        use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};
        let (state, _tmp, page_work_id, _page_cross_id) = build_state_with_pages().await;
        let person = (CALLER_HEADER, PERSON_CALLER_VALUE);
        let key = (PERSON_KEY_HEADER, crate::person_key::test_key());
        let session = |value| (wenlan_types::SESSION_HEADER, value);
        for (headers, reads) in [
            (vec![person, key], true),
            (vec![person], false),
            (
                vec![person, key, ("x-agent-name", "never-seen-tool")],
                false,
            ),
            (vec![person, key, session("never-seen-tool:1")], false),
            (vec![person, key, session("not a session")], false),
            (vec![session("trusted-agent:1")], true),
        ] {
            let app = crate::router::build_router(state.clone());
            let pages: Vec<String> = search_with(app, &headers)
                .await
                .supplemental_pages
                .into_iter()
                .flatten()
                .map(|page| page.source_id)
                .collect();
            let expected = if reads {
                vec![page_work_id.clone()]
            } else {
                vec![]
            };
            assert_eq!(pages, expected, "{headers:?}");
        }
    }

    #[tokio::test]
    async fn quick_path_hides_pages_from_unknown_caller() {
        let (state, _tmp, _page_work_id, _page_cross_id) = build_state_with_pages().await;
        let app = crate::router::build_router(state);

        // No x-agent-name header → trust resolves to "unknown" → the tier-2 page is
        // denied and the cross-space page is dropped → no visible pages at all.
        let resp = search(app, None).await;
        assert!(
            resp.supplemental_pages.is_none(),
            "unknown caller must not receive any pages, got: {:?}",
            resp.supplemental_pages
        );
    }
}

#[cfg(test)]
mod dismiss_contradiction_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use crate::state::ServerState;

    async fn build_state_with_db() -> (Arc<RwLock<ServerState>>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("failed to create tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new should succeed");
        let server_state = ServerState {
            db: Some(Arc::new(db)),
            ..Default::default()
        };
        (Arc::new(RwLock::new(server_state)), tmp)
    }

    #[tokio::test]
    async fn dismiss_contradiction_clears_awaiting_review_row() {
        let (state, _tmp) = build_state_with_db().await;

        // Seed: insert a refinement_queue row with action=detect_contradiction status=awaiting_review.
        let source_id = "mem_contradiction_target";
        {
            let s = state.read().await;
            let db = s.db.as_ref().unwrap();
            db.insert_refinement_proposal(
                "ref_contradiction_1",
                "detect_contradiction",
                &[source_id.to_string(), "mem_other".to_string()],
                None,
                0.9,
            )
            .await
            .unwrap();
            // Promote to awaiting_review (default insert status is 'pending').
            db.resolve_refinement_if_open("ref_contradiction_1", "awaiting_review")
                .await
                .unwrap();
        }

        // Confirm the memory is flagged before dismissal.
        {
            let s = state.read().await;
            let db = s.db.as_ref().unwrap();
            let flagged = db
                .pending_review_memory_ids(&[source_id.to_string()])
                .await
                .unwrap();
            assert!(
                flagged.contains(source_id),
                "memory should be flagged as needs-review before dismiss"
            );
        }

        let app = crate::router::build_router(state.clone());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/memory/contradiction/{}/dismiss", source_id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "dismiss_contradiction should return 200"
        );

        // Verify the row is no longer awaiting_review.
        let s = state.read().await;
        let db = s.db.as_ref().unwrap();
        let flagged = db
            .pending_review_memory_ids(&[source_id.to_string()])
            .await
            .unwrap();
        assert!(
            !flagged.contains(source_id),
            "memory should be cleared from needs-review after dismiss"
        );
    }
}

#[cfg(test)]
mod dismiss_revision_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;
    use wenlan_types::sources::RawDocument;

    use crate::state::ServerState;

    async fn build_state_with_db() -> (Arc<RwLock<ServerState>>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("failed to create tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new should succeed");
        let server_state = ServerState {
            db: Some(Arc::new(db)),
            ..Default::default()
        };
        (Arc::new(RwLock::new(server_state)), tmp)
    }

    /// An AI tool cannot decide a held memory by saving a newer version over it.
    #[tokio::test]
    async fn ux_mem_7_an_ai_tool_cannot_replace_a_held_memory() {
        let (state, _tmp) = build_state_with_db().await;
        let db = state.read().await.db.clone().unwrap();
        db.upsert_documents(vec![RawDocument {
            source: "memory".into(),
            source_id: "held_target".into(),
            title: "Release".into(),
            content: "Releases go out on Fridays.".into(),
            ..Default::default()
        }])
        .await
        .unwrap();
        db.hold_memory("held_target", "Codex remembers it differently", 100)
            .await
            .unwrap();
        let app = crate::router::build_router(state);
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/store")
                    .header("x-agent-name", "codex")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"content":"Releases are manual now.","supersedes":"held_target"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let kept = db.get_memory_detail("held_target").await.unwrap().unwrap();
        assert!(kept.on_hold.is_some());
        assert_eq!(kept.content, "Releases go out on Fridays.");
        let response = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/memory/held_target/stability")
                    .header("x-agent-name", "codex")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"stability":"confirmed"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(db
            .get_memory_detail("held_target")
            .await
            .unwrap()
            .unwrap()
            .on_hold
            .is_some());
    }

    #[tokio::test]
    async fn edited_acceptance_http_contract_and_empty_post_compatibility() {
        for (body, expected_content) in [
            ("", "Proposed body."),
            ("{}", "Proposed body."),
            (" \n{ }\t", "Proposed body."),
            (
                r#"{"expected_content":"Proposed body.","content":"Human correction."}"#,
                "Human correction.",
            ),
        ] {
            let (state, _tmp) = build_state_with_db().await;
            let db = state.read().await.db.clone().unwrap();
            db.upsert_documents(vec![
                RawDocument {
                    source: "memory".into(),
                    source_id: "accept_http_target".into(),
                    title: "Original".into(),
                    content: "Original body.".into(),
                    confirmed: Some(true),
                    ..Default::default()
                },
                RawDocument {
                    source: "memory".into(),
                    source_id: "accept_http_card".into(),
                    title: "Revision".into(),
                    content: "Proposed body.".into(),
                    supersedes: Some("accept_http_target".into()),
                    pending_revision: true,
                    ..Default::default()
                },
            ])
            .await
            .unwrap();
            let app = crate::router::build_router(state);
            // Invalid nonempty JSON cannot silently become ordinary acceptance.
            for (invalid, expected_status) in [
                ("{", StatusCode::UNPROCESSABLE_ENTITY),
                (" ", StatusCode::UNPROCESSABLE_ENTITY),
                ("null", StatusCode::UNPROCESSABLE_ENTITY),
                ("[]", StatusCode::UNPROCESSABLE_ENTITY),
                (
                    r#"["Proposed body.","Human correction."]"#,
                    StatusCode::UNPROCESSABLE_ENTITY,
                ),
                ("true", StatusCode::UNPROCESSABLE_ENTITY),
                (r#""{}""#, StatusCode::UNPROCESSABLE_ENTITY),
                (
                    r#"{"content":"Human correction."}"#,
                    StatusCode::UNPROCESSABLE_ENTITY,
                ),
                (
                    r#"{"expected_content":"Proposed body."}"#,
                    StatusCode::UNPROCESSABLE_ENTITY,
                ),
                (r#"{"unexpected":true}"#, StatusCode::UNPROCESSABLE_ENTITY),
                (
                    r#"{"expected_content":"Proposed body.","content":"Human correction.","unexpected":true}"#,
                    StatusCode::UNPROCESSABLE_ENTITY,
                ),
                (
                    r#"{"expected_content":"Proposed body.","content":"Human correction.","content":"Other correction."}"#,
                    StatusCode::UNPROCESSABLE_ENTITY,
                ),
                (
                    r#"{"expected_content":"stale","content":"Human correction."}"#,
                    StatusCode::CONFLICT,
                ),
                (
                    r#"{"expected_content":"Proposed body.","content":" "}"#,
                    StatusCode::UNPROCESSABLE_ENTITY,
                ),
            ] {
                let response = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/memory/revision/accept_http_card/accept")
                            .header(
                                wenlan_types::requests::CALLER_HEADER,
                                wenlan_types::requests::PERSON_CALLER_VALUE,
                            )
                            .header(
                                wenlan_types::requests::PERSON_KEY_HEADER,
                                crate::person_key::test_key(),
                            )
                            .header("content-type", "application/json")
                            .body(Body::from(invalid))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), expected_status, "{invalid}");
                assert_eq!(db.list_pending_revisions(10).await.unwrap().len(), 1);
                assert_eq!(
                    db.get_memory_detail("accept_http_target")
                        .await
                        .unwrap()
                        .unwrap()
                        .content,
                    "Original body."
                );
            }
            let response = app
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/memory/revision/accept_http_card/accept")
                        .header(
                            wenlan_types::requests::CALLER_HEADER,
                            wenlan_types::requests::PERSON_CALLER_VALUE,
                        )
                        .header(
                            wenlan_types::requests::PERSON_KEY_HEADER,
                            crate::person_key::test_key(),
                        )
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let detail = db
                .get_memory_detail("accept_http_card")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(detail.content, expected_content);
        }
    }

    /// HTTP contract for the external wenlan-app caller. `POST
    /// /api/memory/revision/{id}/dismiss` UNSTAGES the revision — it clears the
    /// false `pending_revision` + `supersedes` link and keeps BOTH memories as
    /// independent rows. It must NOT delete. Regression guard against the old
    /// DELETE-on-Dismiss behavior that destroyed a distinct captured memory
    /// whenever the staging was a false positive.
    #[tokio::test]
    async fn dismiss_revision_endpoint_unstages_and_keeps_both() {
        let (state, _tmp) = build_state_with_db().await;
        {
            let s = state.read().await;
            let db = s.db.as_ref().unwrap();
            let target = RawDocument {
                source: "memory".to_string(),
                source_id: "rev_dismiss_target".to_string(),
                title: "Original".to_string(),
                content: "I prefer tabs over spaces".to_string(),
                memory_type: Some("preference".to_string()),
                confirmed: Some(true),
                ..Default::default()
            };
            let revision = RawDocument {
                source: "memory".to_string(),
                source_id: "rev_dismiss_revision".to_string(),
                title: "Revision".to_string(),
                content: "A distinct fact that was falsely staged as a revision".to_string(),
                memory_type: Some("preference".to_string()),
                confirmed: Some(false),
                supersedes: Some("rev_dismiss_target".to_string()),
                pending_revision: true,
                ..Default::default()
            };
            db.upsert_documents(vec![target, revision]).await.unwrap();
        }

        let app = crate::router::build_router(state.clone());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/memory/revision/rev_dismiss_revision/dismiss")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "dismiss revision endpoint should return 200"
        );

        // Both memories must SURVIVE — dismiss unstages, it does not delete.
        // get_memory_detail filters pending_revision = 0, so a still-staged or
        // deleted row would return None here.
        let s = state.read().await;
        let db = s.db.as_ref().unwrap();
        let revision = db
            .get_memory_detail("rev_dismiss_revision")
            .await
            .unwrap()
            .expect(
                "dismissed revision must survive as an independent memory (unstage, not delete)",
            );
        assert!(
            revision.supersedes.is_none(),
            "dismiss must clear the false supersedes link"
        );
        assert!(
            db.get_memory_detail("rev_dismiss_target")
                .await
                .unwrap()
                .is_some(),
            "the original target must remain after dismiss"
        );
    }
}

/// The page folder a confirmed preference's rule is read against.
async fn preference_page_root(state: &SharedState) -> Option<std::path::PathBuf> {
    state
        .read()
        .await
        .lint_config
        .page_root()
        .map(std::path::Path::to_path_buf)
}
