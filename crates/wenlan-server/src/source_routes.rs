// SPDX-License-Identifier: Apache-2.0
//! REST API endpoints for source management.

use crate::error::ServerError;
use crate::route_registry::{delete, get, post, TrackedRouter};
use crate::space_header::SpaceHeader;
use crate::state::{ServerState, SharedState};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::Json,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;
use wenlan_core::sources::directory::{is_reserved_ingest_root, scan_folder};
use wenlan_core::sources::obsidian::has_any_markdown;
use wenlan_core::sources::{okf, Source};
use wenlan_types::sources::{SourceType, SyncStatus};

pub(crate) mod obsidian_sync;
#[cfg(test)]
#[path = "source_routes/okf_registration_tests.rs"]
mod okf_registration_tests;
mod okf_sync;
pub(crate) mod zotero_sync;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route(
            "/api/sources",
            get(handle_list_sources).post(handle_add_source),
        )
        .route(
            "/api/sources/{id}",
            delete(handle_remove_source_checked).patch(handle_update_source),
        )
        .route("/api/sources/{id}/sync", post(handle_sync_source_checked))
        .route(
            "/api/sources/{id}/unreadable-files",
            get(handle_unreadable_files),
        )
        .route(
            "/api/zotero/collections",
            get(zotero_sync::handle_list_collections),
        )
        .route("/api/zotero/items", get(zotero_sync::handle_list_items))
        .route("/api/zotero/sources", post(zotero_sync::handle_add_source))
        .route(
            "/api/zotero/sources/{id}/disconnect-preview",
            get(zotero_sync::handle_disconnect_preview),
        )
        .route(
            "/api/zotero/documents",
            get(zotero_sync::handle_get_document),
        )
        .route(
            "/api/zotero/pdf-page",
            get(zotero_sync::handle_get_pdf_page),
        )
        .route("/api/zotero/pdf", get(zotero_sync::handle_get_pdf))
}

// ===== Request/Response Types =====

#[derive(Debug, Deserialize)]
pub struct AddSourceRequest {
    pub source_type: String,
    pub path: String,
    /// `Some(false)` registers an import-once source (see
    /// `wenlan_types::requests::AddSourceRequest`). Omitted means follow changes.
    #[serde(default)]
    pub follow_changes: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSourceRequest {
    pub follow_changes: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStatsResponse {
    pub files_found: usize,
    pub ingested: usize,
    pub skipped: usize,
    pub errors: usize,
    /// Categorized detail when errors > 0. Known values:
    /// "google_drive_offline", "file_read_errors".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_detail: Option<String>,
    /// Set when background document enrichment is paused (LLM failure, awaiting
    /// a backoff retry): the pause reason. Additive + optional so older clients
    /// deserialize cleanly and a `None` is omitted from the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<String>,
    /// Files handed to the document queue and not yet prepared after this
    /// sync. For a folder, set only when the sync ran out of time to read
    /// them all; they are not counted in `ingested`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_files: Option<u64>,
    /// OKF sources only: files not yet handed to the queue because a batch
    /// is still being prepared or this sync's batch was full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_files: Option<u64>,
    /// Files this sync stored nothing from, each with why, so "1 skipped" is
    /// never left unexplained. Files skipped because they did not change are
    /// not listed. Capped at `SKIPPED_FILES_LIMIT`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_files: Vec<SkippedFile>,
    /// Folder sources only: how many files of the folder were left out for
    /// their kind or size. `skipped_files` names them, up to its cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<u64>,
}

/// A file a sync read but stored nothing from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkippedFile {
    pub path: String,
    /// `unsupported` (a kind of file Wenlan does not read), `too_large` (over
    /// the size limit, never read), `unreadable` (a folder that could not be opened; what came from it
    /// before is kept), `too_large_kept` (the file grew past the size limit;
    /// its last text is kept), `link_index` (a list of links to other notes; those notes are read
    /// instead), `wenlan_page` (one of Wenlan's own pages), `empty`, or
    /// `too_short` (the text left is too short or only boilerplate). For a
    /// file the reader refused, the reader's own words.
    pub reason: String,
}

pub(crate) const SKIPPED_FILES_LIMIT: usize = 50;
pub(crate) const SKIP_REASON_UNREADABLE: &str = "unreadable";
const SKIP_REASON_TOO_LARGE_KEPT: &str = "too_large_kept";
const SKIP_REASON_TOO_LARGE: &str = "too_large";
const SKIP_REASON_UNSUPPORTED: &str = "unsupported";

/// Detect Google Drive File Provider paths on macOS. Files at these paths are
/// often "online-only" placeholders — `std::fs::read_to_string()` blocks and
/// eventually times out while the OS tries to download them on demand.
fn is_google_drive_path(path: &std::path::Path) -> bool {
    path.to_string_lossy()
        .contains("/Library/CloudStorage/GoogleDrive-")
}

/// The Space this request is limited to, or `None` without a limit.
async fn space_limit(
    state: &SharedState,
    header_space: Option<&str>,
) -> Result<Option<wenlan_core::read_scope::ReadScope>, ServerError> {
    if header_space.is_none_or(|space| space.trim().is_empty()) {
        return Ok(None);
    }
    let db = { state.read().await.db.clone() }.ok_or(ServerError::DbNotInitialized)?;
    crate::read_scope::effective_read_scope(&db, None, header_space)
        .await
        .map(Some)
}

/// Refuses a source that does not file into the Space this request is limited
/// to, as if there were no such source.
pub(crate) async fn refuse_source_outside_space(
    state: &SharedState,
    header_space: Option<&str>,
    id: &str,
) -> Result<(), ServerError> {
    let Some(limit) = space_limit(state, header_space).await? else {
        return Ok(());
    };
    let inside = wenlan_core::config::load_config()
        .sources
        .iter()
        .any(|source| source.id == id && limit.matches(source.space.as_deref()));
    if inside {
        Ok(())
    } else {
        Err(ServerError::NotFound(format!("Source not found: {id}")))
    }
}

// ===== Handlers =====

/// GET /api/sources
///
/// A caller limited to one Space sees only the sources that file into it.
pub async fn handle_list_sources(
    State(state): State<SharedState>,
    SpaceHeader(header_space): SpaceHeader,
) -> Result<Json<Vec<Source>>, ServerError> {
    let db = { state.read().await.db.clone() };
    let limit = space_limit(&state, header_space.as_deref()).await?;
    let pending = match &db {
        Some(db) => db.pending_zotero_disconnects().await?,
        None => Vec::new(),
    };
    // Read-only snapshots must not wait behind a remote Zotero sync. Actions
    // obtain fresh previews and recheck identity under the mutation lane.
    let mut sources = if pending.is_empty() {
        wenlan_core::config::load_config().sources
    } else {
        // A corrupt/unreadable config is not evidence of registration absence.
        match std::fs::read(wenlan_core::config::data_root().join("config.json")) {
            Ok(bytes) => {
                serde_json::from_slice::<wenlan_core::config::Config>(&bytes)
                    .map_err(|_| {
                        ServerError::Internal(
                            "Cannot read Sources config while recovering pending Zotero disconnect"
                                .into(),
                        )
                    })?
                    .sources
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => {
                return Err(ServerError::Internal(
                    "Cannot read Sources config while recovering pending Zotero disconnect".into(),
                ))
            }
        }
    };
    if let Some(db) = &db {
        if !pending.is_empty() {
            let spaces = db.list_spaces().await?;
            for identity in pending {
                let space = spaces
                    .iter()
                    .find(|space| space.id == identity.space_id)
                    .ok_or_else(|| {
                        ServerError::Conflict(
                            "Pending Zotero disconnect Space is unavailable".into(),
                        )
                    })?;
                let matches = sources
                    .iter()
                    .filter(|source| source.id == identity.registration_id)
                    .count();
                if matches > 1 {
                    return Err(ServerError::Conflict(
                        "Pending Zotero disconnect registration ID is ambiguous".into(),
                    ));
                }
                if let Some(source) = sources
                    .iter_mut()
                    .find(|source| source.id == identity.registration_id)
                {
                    if source.source_type != SourceType::Zotero
                        || source.path.to_string_lossy() != identity.locator
                        || source.space.as_deref() != Some(space.name.as_str())
                    {
                        return Err(ServerError::Conflict(
                            "Pending Zotero disconnect registration identity changed".into(),
                        ));
                    }
                    source.status = SyncStatus::Paused;
                    source.last_sync_error_detail = Some("zotero_disconnect_pending".into());
                } else {
                    sources.push(Source {
                        display_name: None,
                        id: identity.registration_id,
                        source_type: SourceType::Zotero,
                        path: identity.locator.into(),
                        status: SyncStatus::Paused,
                        last_sync: None,
                        file_count: 0,
                        memory_count: 0,
                        last_sync_errors: 0,
                        last_sync_error_detail: Some("zotero_disconnect_pending".into()),
                        space: Some(space.name.clone()),
                        queued_files: 0,
                        waiting_files: 0,
                        is_file: false,
                    });
                }
            }
        }
    }
    if let Some(limit) = limit {
        sources.retain(|source| limit.matches(source.space.as_deref()));
    }
    for source in &mut sources {
        // Sources added before the flag existed: the path says what they are.
        if source.source_type == SourceType::Directory && !source.is_file {
            source.is_file = source.path.is_file();
        }
        // Files are read after the sync that found them, so count now.
        if let (Some(db), false) = (&db, source.source_type == SourceType::Zotero) {
            if let Some(stored) = stored_count(db, &source.id).await {
                source.memory_count = stored;
            }
        }
    }
    Ok(Json(sources))
}

/// POST /api/sources
///
/// An `okf` source also resolves its Space once, from the Space header or
/// the default Space, and stores it: every concept of the bundle lands there.
pub async fn handle_add_source(
    State(state): State<Arc<RwLock<ServerState>>>,
    SpaceHeader(header_space): SpaceHeader,
    Json(body): Json<AddSourceRequest>,
) -> Result<Json<Source>, ServerError> {
    // The terminal sends a full path the way Windows spells it, `\\?\C:\…`.
    let path = PathBuf::from(wenlan_core::folder_check::plain_path(body.path.clone()));
    if !path.exists() {
        return Err(ServerError::ValidationError(format!(
            "Path does not exist: {}",
            path.display()
        )));
    }

    // A snapshot for the checks below; the add itself re-reads the file under
    // the config lock, so a sync finishing meanwhile cannot drop it.
    let config = wenlan_core::config::load_config();
    let st = match body.source_type.as_str() {
        "obsidian" => {
            if !path.is_dir() {
                return Err(ServerError::ValidationError(
                    "Path is not a directory".to_string(),
                ));
            }
            // Accept any folder of markdown files, Obsidian vault or not.
            // Frontend detects .obsidian/ for cosmetic badge purposes.
            // `has_any_markdown` short-circuits on the first match instead
            // of walking the entire vault, so registration is fast even on
            // very large knowledge bases.
            if !has_any_markdown(&path) {
                return Err(ServerError::ValidationError(format!(
                    "No markdown files found in: {}",
                    path.display()
                )));
            }
            SourceType::Obsidian
        }
        "logseq" => {
            if !path.is_dir() {
                return Err(ServerError::ValidationError(
                    "Path is not a directory".to_string(),
                ));
            }
            let probe = path.clone();
            let has_page = tokio::task::spawn_blocking(move || {
                wenlan_core::sources::logseq::has_any_page(&probe)
            })
            .await
            .map_err(|e| ServerError::Internal(format!("Logseq graph check failed: {e}")))?;
            if !has_page {
                return Err(ServerError::ValidationError(format!(
                    "No Logseq pages found in: {} (expected markdown files under pages/ or journals/)",
                    path.display()
                )));
            }
            SourceType::Logseq
        }
        "directory" => {
            if !path.is_dir() && !path.is_file() {
                return Err(ServerError::ValidationError(
                    "Path is not a file or directory".to_string(),
                ));
            }
            if path.is_file() {
                if let Some(refusal) = wenlan_core::sources::directory::refusal_for_file(&path) {
                    return Err(ServerError::ValidationError(refusal));
                }
            }
            let knowledge_path = config.knowledge_path_or_default();
            if is_reserved_ingest_root(&path, &knowledge_path) {
                return Err(ServerError::ValidationError(format!(
                    "Path is a reserved ingest root and cannot be registered: {}",
                    path.display()
                )));
            }
            SourceType::Directory
        }
        "okf" => {
            if !path.is_dir() {
                return Err(ServerError::ValidationError(
                    "Path is not a directory".to_string(),
                ));
            }
            if okf::is_wenlan_export(&path) {
                return Err(ServerError::ValidationError(format!(
                    "Folder is a Wenlan OKF export, which Wenlan does not import back: {}",
                    path.display()
                )));
            }
            let probe = path.clone();
            let has_signal = tokio::task::spawn_blocking(move || okf::has_okf_signal(&probe))
                .await
                .map_err(|e| ServerError::Internal(format!("OKF bundle check failed: {e}")))?;
            if !has_signal {
                return Err(ServerError::ValidationError(format!(
                    "No OKF bundle found in: {} (expected an index.md with okf_version, or a markdown file with a type field)",
                    path.display()
                )));
            }
            SourceType::Okf
        }
        other => {
            return Err(ServerError::ValidationError(format!(
                "Unknown source type: {}",
                other
            )));
        }
    };

    let dirname = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "dir".to_string());
    let slug = wenlan_core::export::obsidian::slugify(&dirname);
    let base_id = format!("{}-{}", st.as_str(), slug);

    if let Some(message) = add_source_conflict(&path, &st, &config) {
        return Err(ServerError::ValidationError(message));
    }

    // An OKF bundle always lands in one Space (the header's, else the
    // default). A folder lands in one only when the caller names it
    // (`wenlan sources add <path> --space X`); without a name its pages stay
    // unfiled, as before.
    let mut space = None;
    if st == SourceType::Okf || (st == SourceType::Directory && header_space.is_some()) {
        let db = {
            let s = state.read().await;
            s.db.clone().ok_or(ServerError::DbNotInitialized)?
        };
        let resolved = db
            .resolve_write_space(
                &wenlan_types::WriteSpaceTarget::Inherit,
                header_space.as_deref(),
            )
            .await?;
        space = resolved.space_name;
    }

    let mut source = Source {
        display_name: None,
        id: base_id.clone(),
        source_type: st.clone(),
        path: path.clone(),
        status: if body.follow_changes == Some(false) {
            SyncStatus::Paused
        } else {
            SyncStatus::Active
        },
        last_sync: None,
        file_count: 0,
        memory_count: 0,
        last_sync_errors: 0,
        last_sync_error_detail: None,
        space,
        queued_files: 0,
        waiting_files: 0,
        is_file: st == SourceType::Directory && path.is_file(),
    };

    // Checked again against the file as it is now: another add may have
    // landed while the OKF Space was resolved.
    let source = wenlan_core::config::update_config(|config| {
        if let Some(message) = add_source_conflict(&path, &st, config) {
            return Err(wenlan_core::error::WenlanError::Validation(message));
        }
        // Rows are keyed by source id, so two folders with the same name
        // must not share one.
        let mut suffix = 2;
        while config.sources.iter().any(|s| s.id == source.id) {
            source.id = format!("{base_id}-{suffix}");
            suffix += 1;
        }
        config.sources.push(source.clone());
        Ok(source)
    })?;

    Ok(Json(source))
}

/// Why `path` cannot be added next to the sources already registered.
fn add_source_conflict(
    path: &std::path::Path,
    source_type: &SourceType,
    config: &wenlan_core::config::Config,
) -> Option<String> {
    if config.sources.iter().any(|s| {
        let known = s.path.to_string_lossy().into_owned();
        std::path::Path::new(&wenlan_core::folder_check::plain_path(known)) == path
    }) {
        return Some(format!(
            "Source already registered for path: {}",
            path.display()
        ));
    }
    okf_overlap_error(path, source_type, config)
}

/// Refuse an `okf` bundle that shares files with the pages folder or with
/// another source, in either direction: the same file must never import
/// twice or feed Wenlan's own pages back in. A plain folder overlapping a
/// plain folder keeps today's behavior.
fn okf_overlap_error(
    path: &std::path::Path,
    source_type: &SourceType,
    config: &wenlan_core::config::Config,
) -> Option<String> {
    let canonical = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let overlaps = |a: &std::path::Path, b: &std::path::Path| a.starts_with(b) || b.starts_with(a);
    let candidate = canonical(path);
    if *source_type == SourceType::Okf
        && overlaps(&candidate, &canonical(&config.knowledge_path_or_default()))
    {
        return Some(format!(
            "OKF bundle overlaps the Wenlan pages folder: {}",
            path.display()
        ));
    }
    config
        .sources
        .iter()
        .filter(|existing| {
            (*source_type == SourceType::Okf || existing.source_type == SourceType::Okf)
                && overlaps(&candidate, &canonical(&existing.path))
        })
        .map(|existing| {
            format!(
                "Path overlaps the registered source {} ({}); an OKF bundle cannot share files with another source",
                existing.id,
                existing.path.display()
            )
        })
        .next()
}

/// PATCH /api/sources/{id}
///
/// Switches a source between following changes and import-once. Import-once
/// is stored as `Paused`, which background polling skips; a manual sync still
/// reads it. Turning follow back on sets `Active` (an `Unavailable` source also
/// restarts as `Active`; the next sync re-checks its root).
pub async fn handle_update_source(
    State(state): State<SharedState>,
    SpaceHeader(header_space): SpaceHeader,
    Path(id): Path<String>,
    Json(body): Json<UpdateSourceRequest>,
) -> Result<Json<Source>, ServerError> {
    refuse_source_outside_space(&state, header_space.as_deref(), &id).await?;
    if body.follow_changes
        && wenlan_core::config::load_config()
            .sources
            .iter()
            .any(|src| src.id == id && src.source_type == SourceType::Zotero)
    {
        return Err(ServerError::ValidationError(
            "Zotero sources support manual sync only".to_string(),
        ));
    }
    let updated = wenlan_core::config::update_config(|config| {
        require_unambiguous_source(config, &id)?;
        let Some(src) = config.sources.iter_mut().find(|s| s.id == id) else {
            return Ok(None);
        };
        src.status = if body.follow_changes {
            SyncStatus::Active
        } else {
            SyncStatus::Paused
        };
        Ok(Some(src.clone()))
    })?
    .ok_or_else(|| ServerError::NotFound(format!("Source not found: {}", id)))?;
    Ok(Json(updated))
}

// Zotero sync/disconnect changes repair-observed pages as well as config.
// Hold the coordinator guard across the complete operation, including bounded
// explicit remote sync, so a repair cannot observe a half-applied selection.
async fn begin_zotero_source_write(
    state: &SharedState,
) -> Result<crate::maintenance_coordinator::BackgroundMaintenanceGuard, ServerError> {
    let coordinator = { state.read().await.maintenance_coordinator.clone() };
    coordinator
        .try_begin_save()
        .ok_or_else(|| ServerError::Conflict("repair_write_fence_conflict".into()))
}

#[derive(Deserialize)]
struct RemoveSourceQuery {
    expected_revision: Option<u64>,
    expected_identity: Option<String>,
}
async fn handle_remove_source_checked(
    State(state): State<SharedState>,
    SpaceHeader(header_space): SpaceHeader,
    Path(id): Path<String>,
    axum::extract::Query(query): axum::extract::Query<RemoveSourceQuery>,
) -> Result<StatusCode, ServerError> {
    refuse_source_outside_space(&state, header_space.as_deref(), &id).await?;
    match (query.expected_revision,query.expected_identity) {
        (Some(revision),Some(identity))=>{
            let db={state.read().await.db.clone().ok_or(ServerError::DbNotInitialized)?};
            let _maintenance = begin_zotero_source_write(&state).await?;
            zotero_sync::disconnect_source(db,&id,Some((revision,&identity))).await?;
            Ok(StatusCode::NO_CONTENT)
        }
        (None,None)=>handle_remove_source(State(state),Path(id)).await,
        _=>Err(ServerError::BadRequest("Both expected_revision and expected_identity are required for a fenced Zotero disconnect".into()))
    }
}

/// DELETE /api/sources/{id}
pub async fn handle_remove_source(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(id): Path<String>,
) -> Result<StatusCode, ServerError> {
    let snapshot = wenlan_core::config::load_config();
    require_unambiguous_source(&snapshot, &id)?;
    let db = { state.read().await.db.clone() };
    let zotero = snapshot
        .sources
        .iter()
        .any(|s| s.id == id && s.source_type == SourceType::Zotero);
    if !zotero && snapshot.sources.iter().any(|s| s.id == id) {
        if let Some(db) = &db {
            if db.zotero_known_registration(&id).await?.is_some() {
                return Err(ServerError::ValidationError("Source ID has retained Zotero provenance but its type changed; reload Sources before disconnecting".into()));
            }
        }
    }
    let retained = if snapshot.sources.iter().all(|s| s.id != id) {
        if let Some(db) = &db {
            db.zotero_retained_registration(&id).await?.is_some()
        } else {
            false
        }
    } else {
        false
    };
    if zotero || retained {
        let db = db.ok_or(ServerError::DbNotInitialized)?;
        let _maintenance = begin_zotero_source_write(&state).await?;
        zotero_sync::disconnect_source(db, &id, None).await?;
        return Ok(StatusCode::NO_CONTENT);
    }
    let removed = wenlan_core::config::update_config(|config| {
        require_unambiguous_source(config, &id)?;
        let removed = config.sources.iter().find(|s| s.id == id).cloned();
        config.sources.retain(|s| s.id != id);
        Ok(removed)
    })?
    .ok_or_else(|| ServerError::NotFound(format!("Source not found: {}", id)))?;

    // Snapshot the DB Arc before the await so the read guard is not held across
    // it (AGENTS.md: never hold a tokio RwLock guard across .await).
    let db = {
        let s = state.read().await;
        s.db.clone()
    };
    if let Some(db) = db {
        let _ = db.delete_all_sync_state(&id).await;
        if removed.source_type == SourceType::Okf {
            // Queued concepts of a removed bundle would otherwise be read as
            // plain folder files, since no OKF profile is left to find.
            let _ = db.dequeue_by_source(&id).await;
            let _ = db.delete_okf_concepts_for_source(&id).await;
        }
    }

    Ok(StatusCode::NO_CONTENT)
}

// ===== Helpers =====

/// Old versions allowed distinct roots to share an ID. Never diff or remove an
/// ambiguous source: its existing memories must survive until it is reconnected
/// with separate IDs. Guessing which root owns the shared rows can delete data.
fn require_unambiguous_source(
    config: &wenlan_core::config::Config,
    id: &str,
) -> Result<(), wenlan_core::error::WenlanError> {
    if config
        .sources
        .iter()
        .filter(|source| source.id == id)
        .count()
        > 1
    {
        return Err(wenlan_core::error::WenlanError::Validation(format!(
            "Source ID {id} belongs to multiple folders; reconnect them with separate IDs before syncing or removing this source"
        )));
    }
    Ok(())
}

fn content_hash(content: &str) -> String {
    content_hash_bytes(content.as_bytes())
}

/// A Directory source root is "live" when it exists and is reachable: a
/// directory we can actually enumerate, or a present single file. An
/// unreadable directory (`read_dir` errors) is deliberately NOT live —
/// otherwise `scan_directory` would return an empty set and the deletion diff
/// would reap every tracked file, i.e. a gone-root masquerading as gone-files
/// (§4/§5). Symlinks resolve through `metadata`.
fn directory_root_is_live(path: &std::path::Path) -> bool {
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => std::fs::read_dir(path).is_ok(),
        Ok(m) => m.is_file(),
        Err(_) => false,
    }
}

/// Mark a source `Unavailable` in config because its root is missing/unreadable.
/// Deletes nothing (root-gone != file-gone) and stamps `last_sync` so the UI
/// shows the check happened. Auto-recovers: the next sync against a live root
/// flips it back to `Active` in `finalize_sync`. An import-once (`Paused`)
/// source stays `Paused`, so a manual refresh of a moved folder never turns
/// background polling back on, and keeps the day it was last read.
fn mark_source_unavailable(id: &str, reason: &str) {
    let _ = wenlan_core::config::update_config(|config| {
        if let Some(src) = config.sources.iter_mut().find(|s| s.id == id) {
            if !matches!(src.status, SyncStatus::Paused) {
                src.status = SyncStatus::Unavailable(reason.to_string());
                src.last_sync = Some(chrono::Utc::now().timestamp());
            }
        }
        Ok(())
    });
}

fn content_hash_bytes(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    format!("{:x}", hasher.finalize())
}

/// How many documents a folder source holds in Wenlan now.
async fn stored_count(db: &wenlan_core::db::MemoryDB, source_id: &str) -> Option<u64> {
    match db
        .list_source_ids_with_prefix("memory", &format!("{source_id}::"))
        .await
    {
        Ok(ids) => Some(ids.len() as u64),
        Err(error) => {
            tracing::warn!("[sync] stored count failed for {source_id}: {error}");
            None
        }
    }
}

/// Finalize a sync by categorizing errors, updating source metadata in config,
/// fetching paused status, and building the response.
/// Shared by the Directory, OKF, and Obsidian syncs.
#[allow(clippy::too_many_arguments)]
async fn finalize_sync(
    db: Arc<wenlan_core::db::MemoryDB>,
    config_id: &str,
    files_found: usize,
    ingested: usize,
    skipped: usize,
    errors: usize,
    file_errors: usize,
    gdrive_errors: usize,
    batch_counts: Option<BatchCounts>,
) -> Result<SyncStatsResponse, ServerError> {
    // Categorize errors for user-facing display. If most of the per-file
    // errors came from Google Drive online-only files, surface that
    // specifically so the user knows the fix is "make files available
    // offline in Finder". We compare per-file counts (not the mixed
    // files+chunks `errors` total) so a single upsert failure on a
    // multi-chunk file doesn't skew the threshold.
    // A row the worker gave up on is an error too, but it was read fine, so it
    // must not colour the Google Drive threshold or claim a read failure.
    let exhausted = batch_counts.map_or(0, |counts| counts.exhausted_files) as usize;
    let errors = errors + exhausted;
    let error_detail: Option<String> = if errors == 0 {
        None
    } else if file_errors > 0 && gdrive_errors * 2 >= file_errors {
        Some("google_drive_offline".to_string())
    } else if file_errors == 0 && exhausted > 0 {
        Some("document_enrichment_failed".to_string())
    } else {
        Some("file_read_errors".to_string())
    };

    tracing::info!(
        "[sync] {} complete: {} files, {} ingested, {} skipped, {} errors ({:?})",
        config_id,
        files_found,
        ingested,
        skipped,
        errors,
        error_detail
    );

    let stored = stored_count(&db, config_id).await;

    // Update source metadata in config. This is the canonical write path —
    // the Tauri-side `sync_registered_source` command used to also write here
    // which double-counted `memory_count`; it now skips the write.
    let _ = wenlan_core::config::update_config(|config| {
        if let Some(src) = config.sources.iter_mut().find(|s| s.id == config_id) {
            src.last_sync = Some(chrono::Utc::now().timestamp());
            src.file_count = files_found as u64;
            src.memory_count = stored.unwrap_or(src.memory_count);
            src.last_sync_errors = errors as u64;
            src.last_sync_error_detail = error_detail.clone();
            // Recovery: a source that had gone Unavailable (missing/unreadable root)
            // flips back to Active once a sync completes against a live root. Only
            // touch Unavailable — never clobber a user's explicit Paused state.
            if matches!(src.status, SyncStatus::Unavailable(_)) {
                src.status = SyncStatus::Active;
            }
            if let Some(counts) = batch_counts {
                src.queued_files = counts.queued_files;
                src.waiting_files = counts.waiting_files;
            }
        }
        Ok(())
    });

    // Surface any paused background document-enrichment so a sync caller sees
    // the queue is stalled on an LLM failure (waiting for a backoff retry).
    let paused = db
        .document_enrichment_queue_status()
        .await
        .ok()
        .and_then(|q| q.paused_reason);

    Ok(SyncStatsResponse {
        files_found,
        ingested,
        skipped,
        errors,
        error_detail,
        paused,
        queued_files: batch_counts.map(|counts| counts.queued_files),
        waiting_files: batch_counts.map(|counts| counts.waiting_files),
        skipped_files: Vec::new(),
        left_out: None,
    })
}

/// An OKF sync's batch position, stored on the source and returned to the
/// caller.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BatchCounts {
    pub(crate) queued_files: u64,
    pub(crate) waiting_files: u64,
    /// Rows this source handed over that the worker has given up on. They are
    /// counted as sync errors so a bundle that imported nothing does not report
    /// `errors: 0`, and they set the error detail on their own because nothing
    /// was wrong with reading the file.
    pub(crate) exhausted_files: u64,
}

/// A Directory sync's wire stats plus how many files it newly put on the
/// document queue. `stats.ingested` also counts a re-hashed file whose queue
/// row already holds the same generation; `newly_queued` does not, so callers
/// can tell new work from a repeat poll of files still waiting for prep.
pub(crate) struct DirectorySyncOutcome {
    pub(crate) stats: SyncStatsResponse,
    pub(crate) newly_queued: usize,
    /// Every file this sync left queued at its current content, newly or
    /// from an earlier sync that was not prepared yet.
    pub(crate) queued_paths: Vec<String>,
}

/// Core Directory-source sync: root-guard + cheap mtime/hash diff + deletion
/// propagation + rename optimization, enqueueing changed files for background
/// document enrichment. This is the ONE shared routine so the HTTP handler
/// (`handle_sync_source`) and the background scheduler (§4) never re-implement
/// the diff. The caller guarantees `source.source_type` is `Directory` or
/// `Okf`; an OKF source runs the same diff with its bundle rules
/// (`okf_sync`).
///
/// Unlike the Obsidian branch, this path needs no `ServerState` (no quality
/// gate): it depends only on the DB, the source, and the resolved
/// `knowledge_path` from config, so it stays framework-light and testable.
pub(crate) async fn sync_directory_source(
    db: Arc<wenlan_core::db::MemoryDB>,
    source: &Source,
    config: &wenlan_core::config::Config,
) -> Result<DirectorySyncOutcome, ServerError> {
    require_unambiguous_source(config, &source.id)?;
    if source.source_type == SourceType::Okf {
        return okf_sync::sync_okf_source(db, source, config).await;
    }
    let id = source.id.clone();

    // Root-guard (§4/§5): a missing/unreadable root means "source
    // unavailable", NOT "every file deleted". Mark it unavailable, diff
    // nothing, delete zero rows, and return early — a later sync that finds
    // the root live auto-recovers it. For a single-file source the root IS
    // the file, so a deleted file lands here too: never auto-deleted, the
    // user removes the source explicitly.
    let root = source.path.clone();
    let root_display = root.display().to_string();
    let pages = config.knowledge_path_or_default();
    let scan = tokio::task::spawn_blocking(move || {
        directory_root_is_live(&root).then(|| {
            let mut scan = scan_folder(&root);
            for files in [&mut scan.files, &mut scan.too_large, &mut scan.unsupported] {
                *files = wenlan_core::pages_folder::without_pages_folder(
                    &root,
                    &pages,
                    std::mem::take(files),
                );
            }
            scan
        })
    })
    .await
    .map_err(|error| {
        ServerError::Internal(format!(
            "directory filesystem task failed for source {id} at {root_display}: {error}"
        ))
    })?;
    let Some(scan) = scan else {
        mark_source_unavailable(&id, "source path is missing or unreadable");
        return Ok(DirectorySyncOutcome {
            stats: SyncStatsResponse {
                files_found: 0,
                ingested: 0,
                skipped: 0,
                errors: 0,
                error_detail: None,
                paused: None,
                queued_files: None,
                waiting_files: None,
                skipped_files: Vec::new(),
                left_out: None,
            },
            newly_queued: 0,
            queued_paths: Vec::new(),
        });
    };

    let files = &scan.files;
    let too_large: std::collections::HashSet<String> = scan
        .too_large
        .iter()
        .map(|path| path.to_string_lossy().to_string())
        .collect();
    let mut too_large_kept: Vec<String> = Vec::new();

    let knowledge_path = config.knowledge_path_or_default();
    let legacy_paths = db.legacy_directory_copy_paths().await.map_err(|error| {
        ServerError::Internal(format!("failed to list legacy directory copies: {error}"))
    })?;
    let files_for_alias_lookup = files.clone();
    let legacy_aliases_by_file = tokio::task::spawn_blocking(move || {
        let mut aliases_by_physical_path: std::collections::HashMap<
            std::path::PathBuf,
            Vec<String>,
        > = std::collections::HashMap::new();
        for legacy_path in legacy_paths {
            if let Ok(physical_path) = std::fs::canonicalize(&legacy_path) {
                aliases_by_physical_path
                    .entry(physical_path)
                    .or_default()
                    .push(legacy_path);
            }
        }

        let mut aliases_by_registered_path = std::collections::HashMap::new();
        for file_path in files_for_alias_lookup {
            if let Ok(physical_path) = std::fs::canonicalize(&file_path) {
                if let Some(aliases) = aliases_by_physical_path.get(&physical_path) {
                    aliases_by_registered_path
                        .insert(file_path.to_string_lossy().to_string(), aliases.clone());
                }
            }
        }
        aliases_by_registered_path
    })
    .await
    .map_err(|error| {
        ServerError::Internal(format!("legacy directory alias scan failed: {error}"))
    })?;
    let scanned: std::collections::HashSet<String> = files
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();

    // Deletion propagation & rename optimization setup (§4/§5):
    // - The root is live, so any tracked file NOT in the current scan vanished,
    //   unless the scan saw it as too large to read or could not look into its
    //   folder. Those keep their last text.
    // - Capture content_hash of vanished files for rename optimization.
    // - If a new file's hash matches a vanished file's, rebind chunks instead of
    //   delete+enqueue (pure-DB op: UPDATE memories.source_id old→new).
    // - For non-matching files, delete normally and enqueue for re-enrichment.
    //
    // Build a hash->vanished_file map first, before enqueuing new files.
    let mut vanished_by_hash: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::new(); // hash -> (old_doc_source_id, old_path)
    let mut files_to_delete: Vec<(String, String)> = Vec::new(); // (path, doc_source_id)

    if let Ok(tracked) = db.list_sync_state_paths(&id).await {
        for tracked_path in tracked {
            if scanned.contains(&tracked_path)
                || scan.may_still_exist(std::path::Path::new(&tracked_path))
            {
                continue;
            }
            if too_large.contains(&tracked_path) {
                too_large_kept.push(tracked_path);
                continue;
            }
            // Fetch the vanished file's sync state to get its content_hash.
            if let Ok(Some(sync_state)) = db.get_sync_state(&id, &tracked_path).await {
                let doc_source_id = wenlan_core::sources::directory::document_source_id(
                    &id,
                    std::path::Path::new(&tracked_path),
                    Some(&knowledge_path),
                );
                // Record this vanished file's hash for the optimization.
                vanished_by_hash.insert(
                    sync_state.content_hash.clone(),
                    (doc_source_id.clone(), tracked_path.clone()),
                );
                files_to_delete.push((tracked_path.clone(), doc_source_id));
            }
        }
    }

    let mut ingested: usize = 0;
    let mut newly_queued: usize = 0;
    let mut skipped: usize = 0;
    let mut errors: usize = scan.unreadable.len();
    let mut file_errors: usize = scan.unreadable.len();
    let mut gdrive_errors: usize = scan
        .unreadable
        .iter()
        .filter(|path| is_google_drive_path(path))
        .count();
    let mut renamed_files: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut queued_paths: Vec<String> = Vec::new();

    for file_path in files {
        let file_key = file_path.to_string_lossy().to_string();
        let legacy_aliases = legacy_aliases_by_file
            .get(&file_key)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let is_gdrive = is_google_drive_path(file_path);

        let metadata_path = file_path.clone();
        let metadata =
            match tokio::task::spawn_blocking(move || std::fs::metadata(metadata_path)).await {
                Ok(Ok(metadata)) => metadata,
                Ok(Err(e)) => {
                    tracing::warn!("[sync] stat failed for {}: {}", file_path.display(), e);
                    errors += 1;
                    file_errors += 1;
                    if is_gdrive {
                        gdrive_errors += 1;
                    }
                    continue;
                }
                Err(e) => {
                    tracing::warn!("[sync] stat task failed for {}: {}", file_path.display(), e);
                    errors += 1;
                    file_errors += 1;
                    if is_gdrive {
                        gdrive_errors += 1;
                    }
                    continue;
                }
            };
        let mtime_ns = metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);

        let existing = db.get_sync_state(&id, &file_key).await.ok().flatten();
        if let Some(ref ss) = existing {
            if ss.mtime_ns == mtime_ns && legacy_aliases.is_empty() {
                skipped += 1;
                continue;
            }
            // The stored sync hash may be stale when a same-mtime edit
            // occurred. A legacy duplicate at this physical path forces a
            // fresh file hash below before any retirement decision.
        }

        // The mtime fast path above keeps unchanged files out of the read/hash phase.
        let read_path = file_path.clone();
        let hash = match tokio::task::spawn_blocking(move || {
            wenlan_core::sources::directory::read_file_bytes(&read_path)
                .map(|bytes| content_hash_bytes(&bytes))
        })
        .await
        {
            Ok(Ok(hash)) => hash,
            Ok(Err(e)) => {
                tracing::warn!("[sync] read failed for {}: {}", file_path.display(), e);
                errors += 1;
                file_errors += 1;
                if is_gdrive {
                    gdrive_errors += 1;
                }
                continue;
            }
            Err(e) => {
                tracing::warn!("[sync] read task failed for {}: {}", file_path.display(), e);
                errors += 1;
                file_errors += 1;
                if is_gdrive {
                    gdrive_errors += 1;
                }
                continue;
            }
        };
        if let Some(ref ss) = existing {
            if ss.content_hash == hash {
                if let Err(error) = db.upsert_sync_state(&id, &file_key, mtime_ns, &hash).await {
                    tracing::error!(
                        "[sync] failed to refresh sync state for {}: {error}",
                        file_path.display()
                    );
                    errors += 1;
                    file_errors += 1;
                    continue;
                }
                let mut retired_chunks = 0usize;
                let mut retirement_failed = false;
                for legacy_path in legacy_aliases {
                    match db
                        .retire_legacy_directory_copies(
                            legacy_path,
                            &id,
                            file_path,
                            Some(&knowledge_path),
                            &hash,
                            None,
                        )
                        .await
                    {
                        Ok(retired) => retired_chunks += retired,
                        Err(error) => {
                            tracing::error!(
                                "[sync] failed to reconcile legacy duplicate {} for {}: {error}",
                                legacy_path,
                                file_path.display()
                            );
                            errors += 1;
                            file_errors += 1;
                            retirement_failed = true;
                        }
                    }
                }
                if retired_chunks > 0 {
                    tracing::info!(
                        "[sync] retired {retired_chunks} retained legacy duplicate chunk(s) for {}",
                        file_path.display()
                    );
                }
                if retirement_failed {
                    continue;
                }
                skipped += 1;
                continue;
            }
        }

        // Rename optimization: check if this file's hash matches a vanished file's.
        if let Some((old_doc_source_id, old_path)) = vanished_by_hash.remove(&hash) {
            // This file has the same content as a vanished file — rebind instead of re-enqueue.
            let new_doc_source_id = wenlan_core::sources::directory::document_source_id(
                &id,
                file_path,
                Some(&knowledge_path),
            );
            let old_source_page_id =
                wenlan_core::document_enrichment::source_page_id(&id, &old_path);
            let new_source_page_id =
                wenlan_core::document_enrichment::source_page_id(&id, &file_key);

            // UPDATE memories: rebind chunks from old_doc_source_id to new_doc_source_id.
            match db
                .rebind_source_id_with_source_page(
                    "memory",
                    old_doc_source_id.as_str(),
                    &new_doc_source_id,
                    &old_source_page_id,
                    &new_source_page_id,
                )
                .await
            {
                Ok(()) => {
                    // Sync/queue bookkeeping is path-keyed rather than
                    // document-id-keyed, so it stays outside rebind_source_id.
                    for outcome in [
                        db.delete_sync_state(&id, &old_path).await,
                        db.dequeue_document(&id, &old_path).await,
                    ] {
                        if let Err(error) = outcome {
                            tracing::warn!(
                                "[sync] rename cleanup failed for {}: {}",
                                old_path,
                                error
                            );
                            errors += 1;
                            file_errors += 1;
                        }
                    }
                    if let Err(error) = db.upsert_sync_state(&id, &file_key, mtime_ns, &hash).await
                    {
                        tracing::warn!(
                            "[sync] renamed sync_state failed for {}: {}",
                            file_path.display(),
                            error
                        );
                        errors += 1;
                        file_errors += 1;
                    }

                    // Mark this file as renamed (don't delete it later).
                    renamed_files.insert(old_path);
                    // Skipped instead of ingested: chunks reused, not re-enriched.
                    skipped += 1;
                    continue;
                }
                Err(error) => {
                    tracing::warn!(
                        "[sync] rebind yielded for {} (candidate {}): {}; falling back to enqueue",
                        file_path.display(),
                        old_path,
                        error
                    );
                }
            }
        }

        // Normal enqueue (no rename match). `enqueue_document` is a no-op
        // when the row already holds this hash, so only a missing row or a
        // different hash is new work.
        let already_queued = db
            .get_queue_entry(&id, &file_key)
            .await
            .ok()
            .flatten()
            .is_some_and(|entry| entry.content_hash.as_deref() == Some(hash.as_str()));
        match db.enqueue_document(&id, &file_key, Some(&hash)).await {
            Ok(_) => {
                ingested += 1;
                if !already_queued {
                    newly_queued += 1;
                }
                queued_paths.push(file_key);
            }
            Err(e) => {
                tracing::error!("[sync] enqueue failed for {}: {}", file_path.display(), e);
                errors += 1;
            }
        }
    }

    // Clean up vanished files that were not renamed (sources matched earlier).
    for (path, doc_source_id) in files_to_delete {
        if !renamed_files.contains(&path) {
            let _ = db.source_went_away(&doc_source_id).await;
            let _ = db.delete_sync_state(&id, &path).await;
            let _ = db.dequeue_document(&id, &path).await;
        }
    }

    if let Err(error) = db
        .mark_documents_too_large(&id, &too_large_kept, SKIP_REASON_TOO_LARGE_KEPT)
        .await
    {
        tracing::warn!("[sync] {id}: could not record files over the size limit: {error}");
    }
    let unreadable = scan
        .unreadable
        .iter()
        .map(|path| (path.to_string_lossy().to_string(), SKIP_REASON_UNREADABLE));
    let left_out = scan.unsupported.len() + scan.too_large.len() - too_large_kept.len();
    let too_large_new = scan
        .too_large
        .iter()
        .map(|path| path.to_string_lossy().to_string())
        .filter(|path| !too_large_kept.contains(path))
        .map(|path| (path, SKIP_REASON_TOO_LARGE));
    let unsupported = scan
        .unsupported
        .iter()
        .map(|path| (path.to_string_lossy().to_string(), SKIP_REASON_UNSUPPORTED));
    let kept = too_large_kept
        .iter()
        .map(|path| (path.clone(), SKIP_REASON_TOO_LARGE_KEPT));
    let skipped_files = unreadable
        .chain(kept)
        .chain(too_large_new)
        .chain(unsupported)
        .take(SKIPPED_FILES_LIMIT)
        .map(|(path, reason)| SkippedFile {
            path,
            reason: reason.to_string(),
        })
        .collect();

    let stats = SyncStatsResponse {
        skipped_files,
        left_out: (left_out > 0).then_some(left_out as u64),
        ..finalize_sync(
            db,
            &id,
            files.len(),
            ingested,
            skipped,
            errors,
            file_errors,
            gdrive_errors,
            None,
        )
        .await?
    };
    Ok(DirectorySyncOutcome {
        stats,
        newly_queued,
        queued_paths,
    })
}

/// How long a sync request spends preparing the files it queued before it
/// leaves the rest to the background lane.
/// Sized for a few changed files, so adding a large folder still returns
/// quickly.
const SYNC_PREP_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);

/// Parse, embed and write the source page of each file in `paths` that waits
/// for its first preparation, without a model, the same step the import lane
/// runs (`run_import_document_prep_slice`). Model enrichment stays with the
/// ambient lap. Holds the ambient run lock like `wenlan sweep`, so it never
/// runs beside the scheduler's own slice. Stops at [`SYNC_PREP_BUDGET`] and
/// returns how many files it left for the background.
async fn prepare_queued_documents(
    state: &Arc<RwLock<ServerState>>,
    db: &Arc<wenlan_core::db::MemoryDB>,
    source_id: &str,
    paths: &[String],
) -> usize {
    if paths.is_empty() {
        return 0;
    }
    let deadline = tokio::time::Instant::now() + SYNC_PREP_BUDGET;
    let (prompts, ambient_run_lock) = {
        let s = state.read().await;
        (s.prompts.clone(), s.ambient_run_lock.clone())
    };
    let Ok(_ambient_run_guard) = tokio::time::timeout_at(deadline, ambient_run_lock.lock()).await
    else {
        return paths.len();
    };
    let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();
    for (done, path) in paths.iter().enumerate() {
        if tokio::time::Instant::now() >= deadline {
            return paths.len() - done;
        }
        let entry = match db.claim_fresh_document(source_id, path).await {
            Ok(Some(entry)) => entry,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!("[sync] could not claim {path} to prepare it now: {error}");
                continue;
            }
        };
        let slice = std::panic::AssertUnwindSafe(
            wenlan_core::document_enrichment::run_document_enrichment_slice(
                db,
                &entry,
                Some(&knowledge_path),
                None,
                &prompts,
            ),
        );
        if futures::FutureExt::catch_unwind(slice).await.is_err() {
            tracing::error!("[sync] preparing {path} PANICKED; it waits for the background lane");
            wenlan_core::document_enrichment::pause_document_enrichment_after_panic(db, &entry)
                .await;
        }
    }
    0
}

/// POST /api/sources/{id}/sync — Trigger a sync for a source.
///
/// Directory and OKF sources queue changed files for document enrichment;
/// an Obsidian vault or Logseq graph upserts changed notes through the quality gate
/// (`obsidian_sync`). The background scheduler runs the same routines.
/// The source's files Wenlan will never read or has no page for yet, with why, so the app can say
/// "couldn't read this file" instead of showing it as still being indexed.
pub async fn handle_unreadable_files(
    State(state): State<Arc<RwLock<ServerState>>>,
    SpaceHeader(header_space): SpaceHeader,
    Path(id): Path<String>,
) -> Result<Json<Vec<wenlan_types::sources::UnreadableFile>>, ServerError> {
    refuse_source_outside_space(&state, header_space.as_deref(), &id).await?;
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let files = db
        .list_unreadable_documents_for_source(&id)
        .await?
        .into_iter()
        .map(|(path, reason)| wenlan_types::sources::UnreadableFile { path, reason })
        .collect();
    Ok(Json(files))
}

async fn handle_sync_source_checked(
    State(state): State<SharedState>,
    SpaceHeader(header_space): SpaceHeader,
    Path(id): Path<String>,
) -> Result<Json<SyncStatsResponse>, ServerError> {
    refuse_source_outside_space(&state, header_space.as_deref(), &id).await?;
    handle_sync_source(State(state), Path(id)).await
}

pub async fn handle_sync_source(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(id): Path<String>,
) -> Result<Json<SyncStatsResponse>, ServerError> {
    // Look up the source in config.
    let config = wenlan_core::config::load_config();
    require_unambiguous_source(&config, &id)?;
    let source = config
        .sources
        .iter()
        .find(|s| s.id == id)
        .cloned()
        .ok_or_else(|| ServerError::NotFound(format!("Source not found: {}", id)))?;

    // Clone the DB Arc out of the state guard, then drop the guard.
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };

    if source.source_type == SourceType::Zotero {
        let _maintenance = begin_zotero_source_write(&state).await?;
        return zotero_sync::sync_source(db, &source).await.map(Json);
    }

    if matches!(source.source_type, SourceType::Directory | SourceType::Okf) {
        // A task of its own: a caller that hangs up (Ctrl-C, a timeout) drops
        // this handler, and that must not leave a file half read.
        return tokio::spawn(sync_and_prepare_folder(state, db, source, config))
            .await
            .map_err(|error| {
                ServerError::Internal(format!("Reading the folder stopped early: {error}"))
            })?
            .map(Json);
    }

    let quality_gate = {
        let s = state.read().await;
        s.quality_gate.clone()
    };
    obsidian_sync::sync_obsidian_source(db, &quality_gate, &source)
        .await
        .map(Json)
}

async fn sync_and_prepare_folder(
    state: Arc<RwLock<ServerState>>,
    db: Arc<wenlan_core::db::MemoryDB>,
    source: Source,
    config: wenlan_core::config::Config,
) -> Result<SyncStatsResponse, ServerError> {
    let outcome = sync_directory_source(db.clone(), &source, &config).await?;
    // Prepare what this sync queued now, so a changed file's text and its
    // source page are current when the request returns instead of after
    // the background lane gets to it (`wenlan sources add` again). An
    // OKF bundle keeps its own batched import.
    let left = if source.source_type == SourceType::Directory {
        prepare_queued_documents(&state, &db, &source.id, &outcome.queued_paths).await
    } else {
        0
    };
    if outcome.newly_queued > 0 || left > 0 {
        // Give newly queued files the bounded import lane so they are
        // prepared and searchable without waiting for the idle gate.
        crate::import_routes::request_import_priority(&state, &db, None).await;
    }
    let mut stats = outcome.stats;
    if source.source_type == SourceType::Directory {
        // The sync counted every changed file; now that they were read,
        // count only the ones that gave text and say why the others did not.
        let queued: std::collections::HashSet<&String> = outcome.queued_paths.iter().collect();
        let not_read: Vec<SkippedFile> = db
            .list_unreadable_documents_for_source(&source.id)
            .await?
            .into_iter()
            .filter(|(path, _)| queued.contains(path))
            .map(|(path, reason)| SkippedFile { path, reason })
            .collect();
        stats.ingested = stats.ingested.saturating_sub(not_read.len() + left);
        stats.skipped += not_read.len();
        // Before the left-out files, so the cap never hides them.
        stats.skipped_files.splice(0..0, not_read);
        stats.skipped_files.truncate(SKIPPED_FILES_LIMIT);
        stats.queued_files = (left > 0).then_some(left as u64);
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn same_named_roots_have_distinct_ids_and_aliases_are_rejected() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let env = DataDirGuard::new();
        let pages = env._tmp.path().join("pages");
        wenlan_core::config::save_config(&Config {
            knowledge_path: Some(pages.clone()),
            ..Config::default()
        })
        .unwrap();
        let (db, _db_dir) = new_test_db().await;
        let server = ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        };
        let state = Arc::new(RwLock::new(server));
        let mut seeded = Vec::new();
        let mut ids = Vec::new();
        for parent in ["a", "b"] {
            let path = env._tmp.path().join(parent).join("Notes");
            std::fs::create_dir_all(&path).unwrap();
            let Json(source) = handle_add_source(
                State(state.clone()),
                crate::space_header::SpaceHeader(None),
                Json(AddSourceRequest {
                    source_type: "directory".into(),
                    follow_changes: None,
                    path: path.to_string_lossy().into_owned(),
                }),
            )
            .await
            .unwrap();
            let file = path.join("note.txt");
            std::fs::write(&file, "A stable document for a uniquely registered folder.").unwrap();
            let document = seed_document(
                &db,
                &source.id,
                &file,
                &pages,
                "A stable document for a uniquely registered folder.",
            )
            .await;
            seeded.push((source.id.clone(), file, document));
            ids.push(source.id);
            let alias = path.join(".");
            assert!(handle_add_source(
                State(state.clone()),
                crate::space_header::SpaceHeader(None),
                Json(AddSourceRequest {
                    source_type: "directory".into(),
                    follow_changes: None,
                    path: alias.to_string_lossy().into_owned()
                })
            )
            .await
            .is_err());
        }
        assert_ne!(ids[0], ids[1]);
        let config = wenlan_core::config::load_config();
        for source in config.sources.iter().rev() {
            sync_directory_source(db.clone(), source, &config)
                .await
                .unwrap();
        }
        for (id, file, document) in &seeded {
            assert!(!db
                .get_memories_by_source_id("memory", document)
                .await
                .unwrap()
                .is_empty());
            assert!(db
                .get_sync_state(id, &file.to_string_lossy())
                .await
                .unwrap()
                .is_some());
        }
        handle_remove_source(State(state), Path(ids[0].clone()))
            .await
            .unwrap();
        let config = wenlan_core::config::load_config();
        assert_eq!(config.sources.len(), 1);
        assert_eq!(config.sources[0].id, ids[1]);
        assert!(db
            .get_sync_state(&seeded[1].0, &seeded[1].1.to_string_lossy())
            .await
            .unwrap()
            .is_some());
    }

    #[test]
    fn legacy_colliding_source_ids_refuse_mutation() {
        let mut config = Config::default();
        for parent in ["a", "b"] {
            config.sources.push(Source {
                display_name: None,
                id: "directory-notes".into(),
                source_type: SourceType::Directory,
                path: PathBuf::from(parent).join("Notes"),
                status: SyncStatus::Active,
                last_sync: None,
                file_count: 0,
                memory_count: 0,
                last_sync_errors: 0,
                last_sync_error_detail: None,
                space: None,
                queued_files: 0,
                waiting_files: 0,
                is_file: false,
            });
        }
        assert!(require_unambiguous_source(&config, "directory-notes").is_err());
        assert!(require_unambiguous_source(&config, "other").is_ok());
    }

    #[tokio::test]
    async fn colliding_roots_cannot_delete_each_others_rows_or_registration() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let env = DataDirGuard::new();
        let (db, _db_dir) = new_test_db().await;
        let mut config = Config {
            knowledge_path: Some(env._tmp.path().join("pages")),
            ..Config::default()
        };
        let mut documents = Vec::new();
        for parent in ["a", "b"] {
            let root = env._tmp.path().join(parent).join("Notes");
            std::fs::create_dir_all(&root).unwrap();
            let file = root.join("kept.txt");
            std::fs::write(
                &file,
                "A persistent document belonging to this source root.",
            )
            .unwrap();
            let source = Source {
                display_name: None,
                id: "directory-notes".into(),
                source_type: SourceType::Directory,
                path: root,
                status: SyncStatus::Active,
                last_sync: None,
                file_count: 0,
                memory_count: 0,
                last_sync_errors: 0,
                last_sync_error_detail: None,
                space: None,
                queued_files: 0,
                waiting_files: 0,
                is_file: false,
            };
            let document = seed_document(
                &db,
                &source.id,
                &file,
                config.knowledge_path.as_deref().unwrap(),
                "A persistent document belonging to this source root.",
            )
            .await;
            db.enqueue_document(&source.id, &file.to_string_lossy(), Some("pending"))
                .await
                .unwrap();
            documents.push((file, document));
            config.sources.push(source);
        }
        wenlan_core::config::save_config(&config).unwrap();
        for source in &config.sources {
            assert!(sync_directory_source(db.clone(), source, &config)
                .await
                .is_err());
        }
        let server = ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        };
        assert!(handle_remove_source(
            State(Arc::new(RwLock::new(server))),
            Path("directory-notes".into())
        )
        .await
        .is_err());
        assert_eq!(wenlan_core::config::load_config().sources.len(), 2);
        for (file, document) in documents {
            assert!(!db
                .get_memories_by_source_id("memory", &document)
                .await
                .unwrap()
                .is_empty());
            assert!(db
                .get_sync_state("directory-notes", &file.to_string_lossy())
                .await
                .unwrap()
                .is_some());
            assert!(db
                .get_queue_entry("directory-notes", &file.to_string_lossy())
                .await
                .unwrap()
                .is_some());
        }
    }
    use wenlan_core::config::Config;
    use wenlan_core::events::NoopEmitter;
    use wenlan_core::sources::SyncStatus;

    pub(super) struct DataDirGuard {
        previous: Option<std::ffi::OsString>,
        _tmp: tempfile::TempDir,
    }

    impl DataDirGuard {
        pub(super) fn new() -> Self {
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

    pub(super) fn mtime_ns(path: &std::path::Path) -> i64 {
        std::fs::metadata(path)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos() as i64
    }

    #[test]
    fn content_hash_is_deterministic() {
        assert_eq!(content_hash("hello"), content_hash("hello"));
        assert_ne!(content_hash("hello"), content_hash("world"));
    }

    #[test]
    fn sync_stats_response_defaults_and_skips_paused_when_absent() {
        // Older responses omit `paused` entirely → deserializes to None.
        let json = r#"{"files_found":1,"ingested":1,"skipped":0,"errors":0}"#;
        let parsed: SyncStatsResponse = serde_json::from_str(json).unwrap();
        assert!(parsed.paused.is_none());
        // A None paused detail is omitted from the wire.
        let out = serde_json::to_string(&parsed).unwrap();
        assert!(
            !out.contains("paused"),
            "None paused must be omitted: {out}"
        );

        // A paused detail round-trips.
        let with = SyncStatsResponse {
            files_found: 0,
            ingested: 0,
            skipped: 0,
            errors: 0,
            error_detail: None,
            paused: Some("analysis LLM failed".to_string()),
            queued_files: None,
            waiting_files: None,
            skipped_files: Vec::new(),
            left_out: None,
        };
        let s = serde_json::to_string(&with).unwrap();
        assert!(
            s.contains("\"paused\":\"analysis LLM failed\""),
            "paused detail must serialize: {s}"
        );
        let back: SyncStatsResponse = serde_json::from_str(&s).unwrap();
        assert_eq!(back.paused.as_deref(), Some("analysis LLM failed"));
    }

    #[tokio::test]
    async fn handle_sync_source_returns_not_found_for_missing_id() {
        use crate::state::ServerState;
        let state = Arc::new(RwLock::new(ServerState::default()));

        let result =
            handle_sync_source(State(state), Path("nonexistent-source-id".to_string())).await;

        match result {
            Err(ServerError::NotFound(msg)) => {
                assert!(msg.contains("nonexistent-source-id"));
            }
            _ => panic!("Expected NotFound error"),
        }
    }

    #[tokio::test]
    async fn handle_add_source_accepts_single_file_directory_source() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let source_root = tempfile::tempdir().unwrap();
        let file_path = source_root.path().join("paper.txt");
        std::fs::write(
            &file_path,
            "folder source registration can point at one file",
        )
        .unwrap();
        let state = Arc::new(RwLock::new(ServerState::default()));

        let Json(source) = handle_add_source(
            State(state.clone()),
            crate::space_header::SpaceHeader(None),
            Json(AddSourceRequest {
                source_type: "directory".to_string(),
                path: file_path.to_string_lossy().to_string(),
                follow_changes: None,
            }),
        )
        .await
        .expect("single-file directory source should register");

        assert_eq!(source.source_type, SourceType::Directory);
        assert_eq!(source.path, file_path);
    }

    /// Run only the folder diff of a sync, without preparing what it queued.
    async fn sync_only(state: &Arc<RwLock<ServerState>>, source_id: &str) -> SyncStatsResponse {
        let db = state.read().await.db.clone().expect("test db");
        let config = wenlan_core::config::load_config();
        let source = config
            .sources
            .iter()
            .find(|source| source.id == source_id)
            .cloned()
            .expect("registered source");
        sync_directory_source(db, &source, &config)
            .await
            .expect("directory sync should succeed")
            .stats
    }

    #[tokio::test]
    async fn a_folder_added_with_a_space_keeps_it_and_one_without_stays_unfiled() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (db, _db_dir) = new_test_db().await;
        db.create_space("work", None, false).await.unwrap();
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let roots = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let mut spaces = Vec::new();
        for (root, header) in roots.iter().zip([Some("work"), None]) {
            std::fs::write(root.path().join("note.md"), "# Deploy notes").unwrap();
            let Json(source) = handle_add_source(
                State(state.clone()),
                crate::space_header::SpaceHeader(header.map(str::to_string)),
                Json(AddSourceRequest {
                    source_type: "directory".to_string(),
                    path: root.path().to_string_lossy().to_string(),
                    follow_changes: None,
                }),
            )
            .await
            .expect("folder source should register");
            spaces.push(source.space);
        }
        assert_eq!(spaces, [Some("work".to_string()), None]);

        let missing = tempfile::tempdir().unwrap();
        std::fs::write(missing.path().join("note.md"), "# Deploy notes").unwrap();
        assert!(
            handle_add_source(
                State(state),
                crate::space_header::SpaceHeader(Some("nowhere".to_string())),
                Json(AddSourceRequest {
                    source_type: "directory".to_string(),
                    path: missing.path().to_string_lossy().to_string(),
                    follow_changes: None,
                }),
            )
            .await
            .is_err(),
            "a Space that does not exist is refused, not silently unfiled"
        );
    }

    #[tokio::test]
    async fn re_syncing_a_changed_file_updates_its_text_before_returning() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let source_root = tempfile::tempdir().unwrap();
        let knowledge_root = tempfile::tempdir().unwrap();
        let source_id = "directory-notes".to_string();
        wenlan_core::config::save_config(&Config {
            sources: vec![Source {
                display_name: None,
                id: source_id.clone(),
                source_type: SourceType::Directory,
                path: source_root.path().to_path_buf(),
                status: SyncStatus::Active,
                last_sync: None,
                file_count: 0,
                memory_count: 0,
                last_sync_errors: 0,
                last_sync_error_detail: None,
                space: None,
                queued_files: 0,
                waiting_files: 0,
                is_file: false,
            }],
            knowledge_path: Some(knowledge_root.path().to_path_buf()),
            ..Config::default()
        })
        .unwrap();
        let (db, _db_dir) = new_test_db().await;
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let file = source_root.path().join("deploy.md");
        let file_key = file.to_string_lossy().to_string();
        let doc_source_id = wenlan_core::sources::directory::document_source_id(
            &source_id,
            &file,
            Some(knowledge_root.path()),
        );
        let page_id = wenlan_core::document_enrichment::source_page_id(&source_id, &file_key);

        for version in [
            "one: we deploy on Fridays",
            "two: we deploy on Tuesdays now",
        ] {
            std::fs::write(
                &file,
                format!("# Deploy notes\n\nVersion {version}, after the checklist passes.\n"),
            )
            .unwrap();
            let Json(stats) = handle_sync_source(State(state.clone()), Path(source_id.clone()))
                .await
                .expect("directory sync should succeed");
            assert_eq!(stats.ingested, 1);

            // No background lane runs in this test: the sync itself must
            // have prepared the file.
            let chunks = db
                .get_memories_by_source_id("memory", &doc_source_id)
                .await
                .unwrap();
            assert!(
                chunks.iter().any(|chunk| chunk.content.contains(version)),
                "the stored text is the file's current version ({version})"
            );
            let page = db.get_page(&page_id).await.unwrap().expect("source page");
            assert!(
                page.content.contains(version),
                "the source page shows the current version ({version}): {}",
                page.content
            );
            let entry = db
                .get_queue_entry(&source_id, &file_key)
                .await
                .unwrap()
                .expect("queue row");
            assert_ne!(entry.status, "pending", "nothing is left waiting");
        }
    }

    #[tokio::test]
    async fn a_source_outside_the_callers_space_is_not_there() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let env = DataDirGuard::new();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(
                &env._tmp.path().join("db"),
                Arc::new(wenlan_core::events::NoopEmitter),
            )
            .await
            .unwrap(),
        );
        let folder = |name: &str| {
            let path = env._tmp.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("photo.xyz"), "x").unwrap();
            path.to_string_lossy().into_owned()
        };
        let state: SharedState = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let add = |name: &'static str, space: Option<&'static str>| {
            handle_add_source(
                State(state.clone()),
                SpaceHeader(space.map(str::to_string)),
                Json(AddSourceRequest {
                    source_type: "directory".into(),
                    path: folder(name),
                    follow_changes: None,
                }),
            )
        };
        for space in ["work", "clinic"] {
            db.create_space(space, None, false).await.unwrap();
        }
        let Json(work) = add("reports", Some("work")).await.unwrap();
        let Json(clinic) = add("patients", Some("clinic")).await.unwrap();
        let Json(unfiled) = add("scans", None).await.unwrap();

        let work_only = || SpaceHeader(Some("work".into()));
        let Json(seen) = handle_list_sources(State(state.clone()), work_only())
            .await
            .unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].id, work.id);
        let Json(all) = handle_list_sources(State(state.clone()), SpaceHeader(None))
            .await
            .unwrap();
        assert_eq!(all.len(), 3);

        for id in [&clinic.id, &unfiled.id, &"no-such-source".to_string()] {
            let missing = |result: Result<(), ServerError>| match result {
                Err(ServerError::NotFound(text)) => {
                    assert_eq!(text, format!("Source not found: {id}"))
                }
                other => panic!("{id}: {other:?}"),
            };
            let at = || (State(state.clone()), work_only(), Path(id.clone()));
            let (s, h, i) = at();
            missing(handle_sync_source_checked(s, h, i).await.map(drop));
            let (s, h, i) = at();
            missing(handle_unreadable_files(s, h, i).await.map(drop));
            let (s, h, i) = at();
            let stop = UpdateSourceRequest {
                follow_changes: false,
            };
            missing(handle_update_source(s, h, i, Json(stop)).await.map(drop));
            let (s, h, i) = at();
            let query = axum::extract::Query(RemoveSourceQuery {
                expected_revision: None,
                expected_identity: None,
            });
            missing(handle_remove_source_checked(s, h, i, query).await.map(drop));
        }
        assert_eq!(wenlan_core::config::load_config().sources.len(), 3);

        // Its own source works, and so does any source without a limit.
        for (space, id) in [(work_only(), &work.id), (SpaceHeader(None), &clinic.id)] {
            let _ = handle_sync_source_checked(State(state.clone()), space, Path(id.clone()))
                .await
                .unwrap();
        }

        // A renamed Space keeps its sources, and a new one with the old name
        // does not get them.
        crate::team_routes::rename_space(&state, "clinic", "hospital", None)
            .await
            .unwrap();
        db.create_space("clinic", None, false).await.unwrap();
        for (space, expected) in [("hospital", vec![clinic.id.clone()]), ("clinic", vec![])] {
            let limit = SpaceHeader(Some(space.into()));
            let Json(seen) = handle_list_sources(State(state.clone()), limit)
                .await
                .unwrap();
            let seen: Vec<_> = seen.into_iter().map(|source| source.id).collect();
            assert_eq!(seen, expected, "{space}");
        }

        // A Zotero collection goes only into the Space the caller is limited to.
        let refused = zotero_sync::handle_add_source(
            State(state.clone()),
            work_only(),
            Json(
                serde_json::from_value(
                    serde_json::json!({"collection_key": "ABCD2345", "space": "hospital"}),
                )
                .unwrap(),
            ),
        )
        .await;
        assert!(
            matches!(&refused, Err(ServerError::ValidationError(text)) if text.contains("limited to one Space")),
            "{refused:?}"
        );
    }

    #[tokio::test]
    async fn import_once_source_registers_paused_and_patch_switches_it() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let source_root = tempfile::tempdir().unwrap();
        std::fs::write(source_root.path().join("trip.md"), "# Lisbon trip notes").unwrap();
        let state = Arc::new(RwLock::new(ServerState::default()));

        let Json(source) = handle_add_source(
            State(state),
            crate::space_header::SpaceHeader(None),
            Json(AddSourceRequest {
                source_type: "obsidian".to_string(),
                path: source_root.path().to_string_lossy().to_string(),
                follow_changes: Some(false),
            }),
        )
        .await
        .expect("import-once vault should register");
        assert!(matches!(source.status, SyncStatus::Paused));
        assert!(matches!(
            loaded_source_status(&source.id),
            SyncStatus::Paused
        ));

        let Json(updated) = handle_update_source(
            State(SharedState::default()),
            SpaceHeader(None),
            Path(source.id.clone()),
            Json(UpdateSourceRequest {
                follow_changes: true,
            }),
        )
        .await
        .expect("turning follow on should succeed");
        assert!(matches!(updated.status, SyncStatus::Active));
        assert!(matches!(
            loaded_source_status(&source.id),
            SyncStatus::Active
        ));

        let Json(updated) = handle_update_source(
            State(SharedState::default()),
            SpaceHeader(None),
            Path(source.id.clone()),
            Json(UpdateSourceRequest {
                follow_changes: false,
            }),
        )
        .await
        .expect("turning follow off should succeed");
        assert!(matches!(updated.status, SyncStatus::Paused));
        assert!(matches!(
            loaded_source_status(&source.id),
            SyncStatus::Paused
        ));

        let missing = handle_update_source(
            State(SharedState::default()),
            SpaceHeader(None),
            Path("directory-missing".to_string()),
            Json(UpdateSourceRequest {
                follow_changes: true,
            }),
        )
        .await;
        assert!(matches!(missing, Err(ServerError::NotFound(_))));
    }

    #[tokio::test]
    async fn handle_add_source_accepts_a_logseq_graph_with_pages_only() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let graph = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(graph.path().join("logseq/bak")).unwrap();
        std::fs::create_dir_all(graph.path().join("pages")).unwrap();
        std::fs::write(graph.path().join("logseq/bak/old.md"), "- old").unwrap();
        let state = Arc::new(RwLock::new(ServerState::default()));
        let add = || {
            handle_add_source(
                State(state.clone()),
                crate::space_header::SpaceHeader(None),
                Json(AddSourceRequest {
                    source_type: "logseq".to_string(),
                    path: graph.path().to_string_lossy().to_string(),
                    follow_changes: None,
                }),
            )
        };

        // A backup copy is not a page.
        match add().await {
            Err(ServerError::ValidationError(msg)) => {
                assert!(msg.contains("No Logseq pages"), "{msg}")
            }
            other => panic!("expected a validation error, got {other:?}"),
        }

        std::fs::write(graph.path().join("pages/atlas.md"), "- Atlas").unwrap();
        let Json(source) = add().await.expect("a graph with a page registers");
        assert_eq!(source.source_type, SourceType::Logseq);
        assert!(source.id.starts_with("logseq-"), "{}", source.id);
    }

    #[tokio::test]
    async fn handle_add_source_rejects_reserved_pages_directory() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let env = DataDirGuard::new();
        let pages_path = env._tmp.path().join("pages");
        std::fs::create_dir(&pages_path).unwrap();
        let config = Config {
            knowledge_path: Some(pages_path.clone()),
            ..Config::default()
        };
        wenlan_core::config::save_config(&config).unwrap();
        let state = Arc::new(RwLock::new(ServerState::default()));

        let result = handle_add_source(
            State(state),
            crate::space_header::SpaceHeader(None),
            Json(AddSourceRequest {
                source_type: "directory".to_string(),
                path: pages_path.to_string_lossy().to_string(),
                follow_changes: None,
            }),
        )
        .await;

        match result {
            Err(ServerError::ValidationError(msg)) => {
                assert!(
                    msg.contains("reserved"),
                    "reserved-root rejection should explain the guard: {msg}"
                );
            }
            other => panic!("expected reserved-root ValidationError, got {other:?}"),
        }
    }

    /// Seed a fully-enriched folder document: its chunks under the canonical
    /// `document_source_id` plus a matching `source_sync_state` row (mtime +
    /// content hash), exactly as the write path leaves them. Returns the
    /// `doc_source_id` so callers can assert chunk presence/absence.
    async fn seed_document(
        db: &wenlan_core::db::MemoryDB,
        source_id: &str,
        file_path: &std::path::Path,
        knowledge_path: &std::path::Path,
        content: &str,
    ) -> String {
        let doc_source_id = wenlan_core::sources::directory::document_source_id(
            source_id,
            file_path,
            Some(knowledge_path),
        );
        let doc = wenlan_core::sources::RawDocument {
            source: "memory".to_string(),
            source_id: doc_source_id.clone(),
            title: file_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("doc")
                .to_string(),
            content: content.to_string(),
            last_modified: chrono::Utc::now().timestamp(),
            source_agent: Some("folder".to_string()),
            ..Default::default()
        };
        db.upsert_documents(vec![doc]).await.unwrap();
        let file_key = file_path.to_string_lossy().to_string();
        db.upsert_sync_state(
            source_id,
            &file_key,
            mtime_ns(file_path),
            &content_hash(content),
        )
        .await
        .unwrap();
        doc_source_id
    }

    fn register_directory_source(id: &str, path: &std::path::Path) {
        let source = Source {
            display_name: None,
            id: id.to_string(),
            source_type: SourceType::Directory,
            path: path.to_path_buf(),
            status: SyncStatus::Active,
            last_sync: None,
            file_count: 0,
            memory_count: 0,
            last_sync_errors: 0,
            last_sync_error_detail: None,
            space: None,
            queued_files: 0,
            waiting_files: 0,
            is_file: false,
        };
        wenlan_core::config::save_config(&Config {
            sources: vec![source],
            ..Config::default()
        })
        .unwrap();
    }

    pub(super) async fn new_test_db() -> (Arc<wenlan_core::db::MemoryDB>, tempfile::TempDir) {
        let db_dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(db_dir.path(), Arc::new(NoopEmitter))
                .await
                .unwrap(),
        );
        (db, db_dir)
    }

    pub(super) fn loaded_source_status(id: &str) -> SyncStatus {
        wenlan_core::config::load_config()
            .sources
            .into_iter()
            .find(|s| s.id == id)
            .expect("source in config")
            .status
    }

    #[tokio::test]
    async fn handle_sync_source_deletes_vanished_file_under_live_root() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();

        let source_root = tempfile::tempdir().unwrap();
        let kept_path = source_root.path().join("kept.txt");
        let gone_path = source_root.path().join("gone.txt");
        std::fs::write(&kept_path, "This file stays put on the live root.").unwrap();
        std::fs::write(&gone_path, "This file will vanish from the live root.").unwrap();

        let source_id = "directory-notes".to_string();
        register_directory_source(&source_id, source_root.path());
        let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();

        let (db, _db_dir) = new_test_db().await;
        let kept_doc = seed_document(
            &db,
            &source_id,
            &kept_path,
            &knowledge_path,
            "This file stays put on the live root.",
        )
        .await;
        let gone_doc = seed_document(
            &db,
            &source_id,
            &gone_path,
            &knowledge_path,
            "This file will vanish from the live root.",
        )
        .await;
        // A still-pending enrichment for the vanished file must be dequeued so
        // the worker can never re-materialize its chunks after deletion.
        db.enqueue_document(&source_id, &gone_path.to_string_lossy(), Some("hash-gone"))
            .await
            .unwrap();

        // The file disappears from a LIVE root -> its chunks must be reaped.
        std::fs::remove_file(&gone_path).unwrap();

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let _ = handle_sync_source(State(state), Path(source_id.clone()))
            .await
            .expect("directory sync should succeed on a live root");

        assert!(
            db.get_memories_by_source_id("memory", &gone_doc)
                .await
                .unwrap()
                .is_empty(),
            "vanished file's chunks must be deleted"
        );
        assert!(
            !db.get_memories_by_source_id("memory", &kept_doc)
                .await
                .unwrap()
                .is_empty(),
            "surviving file's chunks must be retained"
        );
        assert!(
            db.get_sync_state(&source_id, &gone_path.to_string_lossy())
                .await
                .unwrap()
                .is_none(),
            "vanished file's sync_state must be cleared"
        );
        assert!(
            db.get_sync_state(&source_id, &kept_path.to_string_lossy())
                .await
                .unwrap()
                .is_some(),
            "surviving file's sync_state must remain"
        );
        assert!(
            db.get_queue_entry(&source_id, &gone_path.to_string_lossy())
                .await
                .unwrap()
                .is_none(),
            "vanished file's pending enrichment must be dequeued"
        );
        assert!(
            matches!(loaded_source_status(&source_id), SyncStatus::Active),
            "a live-root sync leaves the source Active"
        );
    }

    /// A folder that cannot be opened, and a file that grew past the size
    /// limit, are both still there: neither may lose the text read before.
    #[cfg(unix)]
    #[tokio::test]
    async fn sync_keeps_the_text_of_files_it_cannot_read_right_now() {
        use std::os::unix::fs::PermissionsExt;
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();

        let source_root = tempfile::tempdir().unwrap();
        let locked_dir = source_root.path().join("locked");
        std::fs::create_dir(&locked_dir).unwrap();
        let locked_path = locked_dir.join("notes.txt");
        let grown_path = source_root.path().join("journal.txt");
        let locked_text = "Notes inside a folder that closes later.";
        let grown_text = "The journal before it grew very long.";
        std::fs::write(&locked_path, locked_text).unwrap();
        std::fs::write(&grown_path, grown_text).unwrap();

        let source_id = "directory-notes".to_string();
        register_directory_source(&source_id, source_root.path());
        let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();
        let (db, _db_dir) = new_test_db().await;
        let locked_doc =
            seed_document(&db, &source_id, &locked_path, &knowledge_path, locked_text).await;
        let grown_doc =
            seed_document(&db, &source_id, &grown_path, &knowledge_path, grown_text).await;
        db.enqueue_document(&source_id, &grown_path.to_string_lossy(), Some("hash"))
            .await
            .unwrap();
        db.mark_done(&source_id, &grown_path.to_string_lossy())
            .await
            .unwrap();

        std::fs::write(&grown_path, "long line\n".repeat(120_000)).unwrap();
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        // The superuser opens every folder, so nothing is locked for it.
        let locked = std::fs::read_dir(&locked_dir).is_err();
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let synced = handle_sync_source(State(state.clone()), Path(source_id.clone())).await;
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let Json(stats) = synced.expect("sync should succeed");

        for doc in [&locked_doc, &grown_doc] {
            assert!(
                !db.get_memories_by_source_id("memory", doc)
                    .await
                    .unwrap()
                    .is_empty(),
                "{doc} lost its text"
            );
        }
        let reported = |path: &std::path::Path, reason: &str| {
            stats
                .skipped_files
                .iter()
                .any(|file| std::path::Path::new(&file.path) == path && file.reason == reason)
        };
        assert!(reported(&grown_path, SKIP_REASON_TOO_LARGE_KEPT));
        if locked {
            assert!(reported(&locked_dir, SKIP_REASON_UNREADABLE));
            assert_eq!(stats.errors, 1);
        }
        let Json(unreadable) =
            handle_unreadable_files(State(state), SpaceHeader(None), Path(source_id))
                .await
                .unwrap();
        assert_eq!(unreadable.len(), 1);
        assert_eq!(std::path::Path::new(&unreadable[0].path), grown_path);
    }

    #[tokio::test]
    async fn handle_sync_source_missing_root_marks_unavailable_and_deletes_nothing() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();

        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("live_root");
        std::fs::create_dir(&root).unwrap();
        let file_path = root.join("note.txt");
        std::fs::write(&file_path, "Chunks that must survive a missing root.").unwrap();

        let source_id = "directory-notes".to_string();
        register_directory_source(&source_id, &root);
        let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();

        let (db, _db_dir) = new_test_db().await;
        let doc = seed_document(
            &db,
            &source_id,
            &file_path,
            &knowledge_path,
            "Chunks that must survive a missing root.",
        )
        .await;

        // Root vanishes (renamed/removed). root-gone != file-gone.
        std::fs::remove_dir_all(&root).unwrap();

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let Json(stats) = handle_sync_source(State(state), Path(source_id.clone()))
            .await
            .expect("sync against a missing root should not error");

        assert_eq!(
            stats.files_found, 0,
            "no files scanned under a missing root"
        );
        assert_eq!(stats.ingested, 0);
        assert!(
            !db.get_memories_by_source_id("memory", &doc)
                .await
                .unwrap()
                .is_empty(),
            "a missing root must delete ZERO chunks"
        );
        assert!(
            db.get_sync_state(&source_id, &file_path.to_string_lossy())
                .await
                .unwrap()
                .is_some(),
            "a missing root must leave sync_state intact"
        );
        assert!(
            matches!(loaded_source_status(&source_id), SyncStatus::Unavailable(_)),
            "a missing root marks the source Unavailable"
        );
    }

    #[tokio::test]
    async fn handle_sync_source_single_file_root_missing_marks_unavailable_no_delete() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();

        let parent = tempfile::tempdir().unwrap();
        let file_path = parent.path().join("paper.txt");
        std::fs::write(&file_path, "A single-file source's only document.").unwrap();

        let source_id = "directory-paper".to_string();
        register_directory_source(&source_id, &file_path);
        let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();

        let (db, _db_dir) = new_test_db().await;
        let doc = seed_document(
            &db,
            &source_id,
            &file_path,
            &knowledge_path,
            "A single-file source's only document.",
        )
        .await;

        // For a single-file source the root IS the file: a deleted file is a
        // missing root, which must be treated as "unavailable", never auto-deleted.
        std::fs::remove_file(&file_path).unwrap();

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let _ = handle_sync_source(State(state), Path(source_id.clone()))
            .await
            .expect("single-file sync against a missing file should not error");

        assert!(
            !db.get_memories_by_source_id("memory", &doc)
                .await
                .unwrap()
                .is_empty(),
            "single-file source must never auto-delete on a missing root"
        );
        assert!(
            matches!(loaded_source_status(&source_id), SyncStatus::Unavailable(_)),
            "single-file missing root marks the source Unavailable"
        );
    }

    #[tokio::test]
    async fn handle_sync_source_reads_import_once_source_and_keeps_it_paused() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("reading");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(
            root.join("chapter.txt"),
            "An import-once folder is still read by a manual refresh.",
        )
        .unwrap();
        let source_id = "directory-reading".to_string();
        register_directory_source(&source_id, &root);
        let mut config = wenlan_core::config::load_config();
        config.sources[0].status = SyncStatus::Paused;
        wenlan_core::config::save_config(&config).unwrap();

        let (db, _db_dir) = new_test_db().await;
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db),
            ..ServerState::default()
        }));
        let Json(stats) = handle_sync_source(State(state.clone()), Path(source_id.clone()))
            .await
            .expect("a manual sync reads an import-once source");
        assert_eq!(stats.files_found, 1);
        assert_eq!(stats.ingested, 1);
        assert!(matches!(
            loaded_source_status(&source_id),
            SyncStatus::Paused
        ));

        // The folder moves away: a manual refresh must not turn it into an
        // Unavailable source, which background polling would pick up again.
        std::fs::remove_dir_all(&root).unwrap();
        wenlan_core::config::update_config(|config| {
            config.sources[0].last_sync = Some(1);
            Ok(())
        })
        .unwrap();
        let _ = handle_sync_source(State(state), Path(source_id.clone()))
            .await
            .expect("sync against a missing root should not error");
        assert!(matches!(
            loaded_source_status(&source_id),
            SyncStatus::Paused
        ));
        // It was not read, so it does not say it was.
        let config = wenlan_core::config::load_config();
        assert_eq!(config.sources[0].last_sync, Some(1));
    }

    #[tokio::test]
    async fn handle_sync_source_recovers_when_root_reappears() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();

        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("live_root");
        std::fs::create_dir(&root).unwrap();
        let orig_path = root.join("orig.txt");
        std::fs::write(&orig_path, "Original document before the root vanished.").unwrap();

        let source_id = "directory-notes".to_string();
        register_directory_source(&source_id, &root);
        let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();

        let (db, _db_dir) = new_test_db().await;
        seed_document(
            &db,
            &source_id,
            &orig_path,
            &knowledge_path,
            "Original document before the root vanished.",
        )
        .await;

        // Root vanishes -> unavailable, deletes nothing.
        std::fs::remove_dir_all(&root).unwrap();
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let _ = handle_sync_source(State(state.clone()), Path(source_id.clone()))
            .await
            .expect("sync against a missing root should not error");
        assert!(
            matches!(loaded_source_status(&source_id), SyncStatus::Unavailable(_)),
            "root removal marks the source Unavailable"
        );

        // Root reappears with a fresh file -> next sync resyncs and recovers.
        std::fs::create_dir(&root).unwrap();
        let fresh_path = root.join("fresh.txt");
        std::fs::write(&fresh_path, "A fresh file after the root came back online.").unwrap();

        let Json(stats) = handle_sync_source(State(state), Path(source_id.clone()))
            .await
            .expect("sync after the root reappears should succeed");

        assert!(
            matches!(loaded_source_status(&source_id), SyncStatus::Active),
            "a completed sync on a live root flips Unavailable back to Active"
        );
        assert_eq!(
            stats.ingested, 1,
            "the fresh file is enqueued on the recovering sync"
        );
        assert!(
            db.get_queue_entry(&source_id, &fresh_path.to_string_lossy())
                .await
                .unwrap()
                .is_some(),
            "the fresh file is queued for enrichment"
        );
    }

    #[tokio::test]
    async fn handle_sync_source_enqueues_changed_directory_files_and_skips_unchanged() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let source_root = tempfile::tempdir().unwrap();
        let changed_path = source_root.path().join("changed.txt");
        let unchanged_path = source_root.path().join("unchanged.txt");
        std::fs::write(
            &changed_path,
            "This changed file has enough text for folder sync queueing.",
        )
        .unwrap();
        let unchanged_content = "This unchanged file already has matching sync state.";
        std::fs::write(&unchanged_path, unchanged_content).unwrap();

        let source_id = "directory-notes".to_string();
        let source = Source {
            display_name: None,
            id: source_id.clone(),
            source_type: SourceType::Directory,
            path: source_root.path().to_path_buf(),
            status: SyncStatus::Active,
            last_sync: None,
            file_count: 0,
            memory_count: 0,
            last_sync_errors: 0,
            last_sync_error_detail: None,
            space: None,
            queued_files: 0,
            waiting_files: 0,
            is_file: false,
        };
        wenlan_core::config::save_config(&Config {
            sources: vec![source],
            ..Config::default()
        })
        .unwrap();

        let db_dir = tempfile::tempdir().unwrap();
        let db = Arc::new(
            wenlan_core::db::MemoryDB::new(db_dir.path(), Arc::new(NoopEmitter))
                .await
                .unwrap(),
        );
        let unchanged_key = unchanged_path.to_string_lossy().to_string();
        db.upsert_sync_state(
            &source_id,
            &unchanged_key,
            mtime_ns(&unchanged_path),
            &content_hash(unchanged_content),
        )
        .await
        .unwrap();
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));

        // The folder diff alone: the request also prepares what it
        // queued, covered by `re_syncing_a_changed_file_updates_its_text_before_returning`.
        let stats = sync_only(&state, &source_id).await;

        assert_eq!(stats.files_found, 2);
        assert_eq!(stats.ingested, 1);
        assert_eq!(stats.skipped, 1);
        assert_eq!(stats.errors, 0);

        let changed_key = changed_path.to_string_lossy().to_string();
        let queued = db
            .get_queue_entry(&source_id, &changed_key)
            .await
            .unwrap()
            .expect("changed file should be enqueued");
        assert_eq!(queued.status, "pending");
        assert_eq!(queued.source_id, source_id);
        assert_eq!(queued.file_path, changed_key);
        assert!(queued.content_hash.is_some());
        assert!(
            db.get_queue_entry("directory-notes", &unchanged_key)
                .await
                .unwrap()
                .is_none(),
            "unchanged file should not be enqueued"
        );
        assert!(
            db.get_sync_state("directory-notes", &queued.file_path)
                .await
                .unwrap()
                .is_none(),
            "sync_state must not be written at enqueue time"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn directory_sync_hashes_same_mtime_edit_before_retiring_legacy_copy() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let source_root = tempfile::tempdir().unwrap();
        let legacy_root = tempfile::tempdir().unwrap();
        let file_path = source_root.path().join("notes.md");
        let legacy_path = legacy_root.path().join("notes.md");
        let old_content = "Previously indexed project notes about a specific planning decision.";
        let new_content =
            "Updated project notes with a changed decision and a preserved filesystem timestamp.";
        std::fs::write(&file_path, old_content).unwrap();
        std::os::unix::fs::symlink(&file_path, &legacy_path).unwrap();
        let original_mtime = std::fs::metadata(&file_path).unwrap().modified().unwrap();
        let original_mtime_ns = mtime_ns(&file_path);

        let source_id = "directory-same-mtime";
        register_directory_source(source_id, source_root.path());
        let config = wenlan_core::config::load_config();
        let knowledge_path = config.knowledge_path_or_default();
        let (db, _db_dir) = new_test_db().await;
        seed_document(&db, source_id, &file_path, &knowledge_path, old_content).await;
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            source: "local_files".to_string(),
            source_id: legacy_path.to_string_lossy().to_string(),
            title: "notes.md".to_string(),
            content: old_content.to_string(),
            url: Some(format!("file://{}", legacy_path.display())),
            last_modified: 1,
            metadata: std::collections::HashMap::new(),
            ..Default::default()
        }])
        .await
        .unwrap();

        std::fs::write(&file_path, new_content).unwrap();
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&file_path)
            .unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(original_mtime))
            .unwrap();
        assert_eq!(mtime_ns(&file_path), original_mtime_ns);

        let source = config
            .sources
            .iter()
            .find(|source| source.id == source_id)
            .unwrap();
        let outcome = sync_directory_source(db.clone(), source, &config)
            .await
            .expect("same-mtime edited file should be synced");

        let file_key = file_path.to_string_lossy().to_string();
        let queued = db
            .get_queue_entry(source_id, &file_key)
            .await
            .unwrap()
            .expect("changed bytes must enqueue canonical enrichment");
        let expected_hash = content_hash(new_content);
        assert_eq!(queued.content_hash.as_deref(), Some(expected_hash.as_str()));
        assert_eq!(outcome.stats.ingested, 1);
        assert_eq!(
            db.get_memories_by_source_id("local_files", &legacy_path.to_string_lossy())
                .await
                .unwrap()
                .len(),
            1,
            "the legacy copy must remain until the new canonical generation commits"
        );

        let canonical_id = wenlan_core::sources::directory::document_source_id(
            source_id,
            &file_path,
            Some(&knowledge_path),
        );
        db.upsert_documents(vec![wenlan_core::sources::RawDocument {
            source: "memory".to_string(),
            source_id: canonical_id,
            title: "notes".to_string(),
            content: new_content.to_string(),
            last_modified: 2,
            metadata: std::collections::HashMap::new(),
            source_agent: Some("folder".to_string()),
            content_hash: Some(expected_hash.clone()),
            ..Default::default()
        }])
        .await
        .unwrap();
        db.upsert_sync_state(source_id, &file_key, original_mtime_ns, &expected_hash)
            .await
            .unwrap();

        sync_directory_source(db.clone(), source, &config)
            .await
            .expect("unchanged refresh should reconcile an aliased legacy copy");
        assert!(
            !db.has_legacy_directory_copy(&legacy_path.to_string_lossy())
                .await
                .unwrap(),
            "a committed matching canonical generation should retire the physical alias"
        );
        assert_eq!(
            db.count_by_source().await.unwrap().get("local_files"),
            Some(&1),
            "retirement preserves the original row"
        );
    }

    #[tokio::test]
    async fn handle_sync_source_directory_arms_import_priority_only_when_files_queued() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let source_root = tempfile::tempdir().unwrap();
        let knowledge_root = tempfile::tempdir().unwrap();
        let source_id = "directory-notes".to_string();
        wenlan_core::config::save_config(&Config {
            sources: vec![Source {
                display_name: None,
                id: source_id.clone(),
                source_type: SourceType::Directory,
                path: source_root.path().to_path_buf(),
                status: SyncStatus::Active,
                last_sync: None,
                file_count: 0,
                memory_count: 0,
                last_sync_errors: 0,
                last_sync_error_detail: None,
                space: None,
                queued_files: 0,
                waiting_files: 0,
                is_file: false,
            }],
            knowledge_path: Some(knowledge_root.path().to_path_buf()),
            ..Config::default()
        })
        .unwrap();
        let (db, _db_dir) = new_test_db().await;
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        async fn priority_deadline(db: &wenlan_core::db::MemoryDB) -> i64 {
            db.get_app_metadata("import_priority_until_v1")
                .await
                .unwrap()
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(0)
        }

        let Json(empty) = handle_sync_source(State(state.clone()), Path(source_id.clone()))
            .await
            .expect("empty directory sync should succeed");
        assert_eq!(empty.ingested, 0);
        assert_eq!(
            priority_deadline(&db).await,
            0,
            "a sync that queues nothing must not arm the import lane"
        );

        std::fs::write(
            source_root.path().join("fresh.txt"),
            "This fresh folder note has enough text to be queued for preparation.",
        )
        .unwrap();
        let Json(queued) = handle_sync_source(State(state.clone()), Path(source_id.clone()))
            .await
            .expect("directory sync should succeed");
        assert_eq!(queued.ingested, 1);
        assert!(
            priority_deadline(&db).await > chrono::Utc::now().timestamp(),
            "a sync that queues a file must arm the import lane"
        );

        // Simulate the lane finishing, then sync the same still-pending file
        // again. Re-hashing an already-queued file is not new work and must
        // not restart the lane.
        db.set_app_metadata("import_priority_until_v1", "0")
            .await
            .unwrap();
        let Json(repeated) = handle_sync_source(State(state), Path(source_id))
            .await
            .expect("repeated directory sync should succeed");
        assert_eq!(repeated.files_found, 1);
        assert_eq!(
            priority_deadline(&db).await,
            0,
            "a repeated sync of an already-queued file must not restart the import lane"
        );
    }

    #[tokio::test]
    async fn handle_sync_source_rename_optimization_rebinds_chunks_on_content_match() {
        // Rename optimization: if a new file's content_hash equals a just-deleted
        // doc's, reuse enrichment (rebind chunks to the new path) instead of
        // re-running. This test verifies the OPTIMIZED behavior: a renamed file
        // with identical content should NOT be re-enqueued, and chunks should be
        // re-pointed to the new path by updating memories.source_id.
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();

        let source_root = tempfile::tempdir().unwrap();
        let orig_path = source_root.path().join("document.txt");
        let renamed_path = source_root.path().join("document_renamed.txt");
        let content =
            "This is the original document content that will be preserved despite the rename.";
        std::fs::write(&orig_path, content).unwrap();

        let source_id = "directory-notes".to_string();
        register_directory_source(&source_id, source_root.path());
        let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();

        let (db, _db_dir) = new_test_db().await;
        let orig_doc_source_id = wenlan_core::sources::directory::document_source_id(
            &source_id,
            &orig_path,
            Some(&knowledge_path),
        );
        let orig_doc = seed_document(&db, &source_id, &orig_path, &knowledge_path, content).await;

        // BEFORE rename: original file exists with its enriched chunks.
        let orig_chunks = db
            .get_memories_by_source_id("memory", &orig_doc)
            .await
            .unwrap();
        assert!(
            !orig_chunks.is_empty(),
            "original file should have enriched chunks"
        );
        let orig_chunk_count = orig_chunks.len();
        let orig_chunk_ids: Vec<String> =
            orig_chunks.iter().map(|chunk| chunk.id.clone()).collect();
        let original_key = orig_path.to_string_lossy().to_string();
        let old_source_page_id =
            wenlan_core::document_enrichment::source_page_id(&source_id, &original_key);
        wenlan_core::post_write::page_write(
            &db,
            wenlan_core::post_write::PageWrite::Create {
                page_id: Some(&old_source_page_id),
                req: wenlan_types::requests::CreateConceptRequest {
                    title: "document".to_string(),
                    content: "Source Page body survives an identical-content rename.".to_string(),
                    summary: None,
                    entity_id: None,
                    space: None.into(),
                    source_memory_ids: orig_chunk_ids,
                    creation_kind: Some("source".to_string()),
                    workspace: None,
                },
                agent: "test",
                knowledge_path: None,
                page_min_cluster_size: 1,
                page_match_threshold: 0.0,
                citations_json: None,
                basis_marks: Vec::new(),
                basis_space_guard: None,
                skip_protected_title_match: false,
                member_write: false,
                research_write: None,
            },
        )
        .await
        .unwrap();

        // Rename the file: old vanishes, new appears with identical content.
        std::fs::remove_file(&orig_path).unwrap();
        std::fs::write(&renamed_path, content).unwrap();

        let renamed_key = renamed_path.to_string_lossy().to_string();
        let new_doc_source_id = wenlan_core::sources::directory::document_source_id(
            &source_id,
            &renamed_path,
            Some(&knowledge_path),
        );
        let new_source_page_id =
            wenlan_core::document_enrichment::source_page_id(&source_id, &renamed_key);

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let Json(stats) = handle_sync_source(State(state), Path(source_id.clone()))
            .await
            .expect("directory sync should succeed");

        // OPTIMIZED BEHAVIOR:
        // - Renamed file is NOT enqueued (chunks are reused, not re-enriched).
        // - Original doc's chunks are deleted (old path cleaned up).
        // - New doc_source_id has the chunks (re-pointed via UPDATE memories.source_id).
        // - sync_state is updated to the new path.

        assert_eq!(
            stats.ingested, 0,
            "renamed file should NOT be enqueued (optimization: chunks reused)"
        );

        // Original doc_source_id has no chunks (they were transferred/re-pointed).
        assert!(
            db.get_memories_by_source_id("memory", &orig_doc_source_id)
                .await
                .unwrap()
                .is_empty(),
            "original doc_source_id should have no chunks (re-pointed to new path)"
        );

        // New doc_source_id has the chunks (re-pointed from the old path).
        let new_chunks = db
            .get_memories_by_source_id("memory", &new_doc_source_id)
            .await
            .unwrap();
        assert_eq!(
            new_chunks.len(),
            orig_chunk_count,
            "renamed file should have same chunks re-pointed to the new path"
        );
        assert!(
            db.get_page(&old_source_page_id).await.unwrap().is_none(),
            "the path-derived SOURCE Page id must not remain orphaned"
        );
        let renamed_page = db
            .get_page(&new_source_page_id)
            .await
            .unwrap()
            .expect("SOURCE Page identity should move with the file");
        assert_eq!(renamed_page.version, 1);
        assert_eq!(renamed_page.title, "document_renamed");
        assert_eq!(new_chunks[0].title, "document_renamed");

        // New sync_state exists with the new path.
        assert!(
            db.get_sync_state(&source_id, &renamed_key)
                .await
                .unwrap()
                .is_some(),
            "renamed file's sync_state should be created"
        );

        // Renamed file should NOT be in the queue (optimization: not re-enqueued).
        assert!(
            db.get_queue_entry(&source_id, &renamed_key)
                .await
                .unwrap()
                .is_none(),
            "renamed file should NOT be queued (chunks reused, not re-enriched)"
        );
    }

    #[tokio::test]
    async fn a_file_that_gave_no_text_is_not_counted_as_ingested() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let source_root = tempfile::tempdir().unwrap();
        let root = source_root.path();
        std::fs::write(
            root.join("good.txt"),
            "Good notes with enough words to be kept and found again later.",
        )
        .unwrap();
        std::fs::write(root.join("fake.docx"), "not a Word document").unwrap();
        std::fs::write(root.join("pic.png"), "png").unwrap();
        std::fs::write(root.join("log.txt"), "long line\n".repeat(120_000)).unwrap();
        let (db, _db_dir) = new_test_db().await;
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let refused = handle_add_source(
            State(state.clone()),
            crate::space_header::SpaceHeader(None),
            Json(AddSourceRequest {
                source_type: "directory".into(),
                follow_changes: None,
                path: root.join("pic.png").to_string_lossy().into_owned(),
            }),
        )
        .await
        .expect_err("a picture on its own is refused");
        assert!(refused.to_string().contains("Save it as one of those"));

        let source_id = "directory-notes".to_string();
        register_directory_source(&source_id, root);
        let Json(stats) = handle_sync_source(State(state.clone()), Path(source_id.clone()))
            .await
            .unwrap();
        assert_eq!((stats.ingested, stats.skipped), (1, 1));
        std::fs::write(
            root.join("good.txt"),
            "Good notes, edited, with enough words to be kept and found again.",
        )
        .unwrap();
        let _ = handle_sync_source(State(state.clone()), Path(source_id.clone()))
            .await
            .unwrap();
        let Json(sources) = handle_list_sources(State(state.clone()), SpaceHeader(None))
            .await
            .unwrap();
        assert_eq!(
            sources[0].memory_count, 1,
            "one file is kept, edited or not"
        );
        assert!(stats
            .skipped_files
            .iter()
            .any(|file| file.path.ends_with("fake.docx") && !file.reason.is_empty()));
        assert_eq!(stats.left_out, Some(2));
        for (name, reason) in [("pic.png", "unsupported"), ("log.txt", "too_large")] {
            assert!(stats
                .skipped_files
                .iter()
                .any(|file| file.path.ends_with(name) && file.reason == reason));
        }
    }

    #[tokio::test]
    async fn a_sync_whose_caller_hangs_up_still_reads_the_file() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let source_root = tempfile::tempdir().unwrap();
        let path = source_root.path().join("long.txt");
        std::fs::write(
            &path,
            "A long file whose reader was stopped with Ctrl-C half way through.",
        )
        .unwrap();
        let source_id = "directory-notes".to_string();
        register_directory_source(&source_id, source_root.path());
        let (db, _db_dir) = new_test_db().await;
        let server = ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        };
        let reading = server.ambient_run_lock.clone();
        let state = Arc::new(RwLock::new(server));
        let file_key = path.to_string_lossy().to_string();

        let busy = reading.lock().await;
        let sync = tokio::spawn(handle_sync_source(State(state), Path(source_id.clone())));
        while db
            .get_queue_entry(&source_id, &file_key)
            .await
            .unwrap()
            .is_none()
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        sync.abort();
        let _ = sync.await;
        drop(busy);

        let read = async {
            while db
                .get_sync_state(&source_id, &file_key)
                .await
                .unwrap()
                .is_none()
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(30), read)
            .await
            .expect("the file is read although nobody waits for the answer");
    }

    #[tokio::test]
    async fn an_emptied_file_no_longer_answers_with_its_old_text() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let source_root = tempfile::tempdir().unwrap();
        let path = source_root.path().join("plan.txt");
        let text = "The harbour plan that was wiped from this file afterwards.";
        let source_id = "directory-notes".to_string();
        register_directory_source(&source_id, source_root.path());
        let (db, _db_dir) = new_test_db().await;
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let doc = format!("{source_id}::{}", path.display());
        let page_id =
            wenlan_core::document_enrichment::source_page_id(&source_id, &path.to_string_lossy());

        for (content, kept) in [(text, true), ("", false)] {
            std::fs::write(&path, content).unwrap();
            let _ = handle_sync_source(State(state.clone()), Path(source_id.clone()))
                .await
                .unwrap();
            let passages = db.get_memories_by_source_id("memory", &doc).await.unwrap();
            assert_eq!(!passages.is_empty(), kept);
            let page = db.get_page(&page_id).await.unwrap().unwrap();
            assert_eq!(page.content.contains(text), kept);
        }
    }

    #[tokio::test]
    async fn ux_add_7_a_forgotten_note_stays_forgotten_when_its_file_returns_folder() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("note.txt");
        let text = "The harbour plan describes a ferry leaving every morning.";
        let source = "directory-notes".to_string();
        register_directory_source(&source, root.path());
        let (db, _db_dir) = new_test_db().await;
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let doc = format!("{source}::{}", path.display());
        let page_id =
            wenlan_core::document_enrichment::source_page_id(&source, &path.to_string_lossy());
        std::fs::write(&path, text).unwrap();
        handle_sync_source(State(state.clone()), Path(source.clone()))
            .await
            .unwrap();
        db.forget_memory(&doc, "person", "test").await.unwrap();
        std::fs::remove_file(&path).unwrap();
        handle_sync_source(State(state.clone()), Path(source.clone()))
            .await
            .unwrap();
        let page_before = db
            .get_page(&page_id)
            .await
            .unwrap()
            .map(|page| page.version);
        std::fs::write(&path, text).unwrap();
        handle_sync_source(State(state), Path(source))
            .await
            .unwrap();
        assert!(db
            .get_memories_by_source_id("memory", &doc)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            db.get_page(&page_id)
                .await
                .unwrap()
                .map(|page| page.version),
            page_before
        );
        assert!(db.restore_forgotten_memory(&doc, "person").await.unwrap());
        assert!(db
            .get_memories_by_source_id("memory", &doc)
            .await
            .unwrap()
            .iter()
            .any(|row| row.content.contains(text)));
    }

    #[tokio::test]
    async fn ux_add_7_a_file_nobody_forgot_still_goes_and_comes_back() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("note.txt");
        let text = "The harbour plan describes a ferry leaving every morning.";
        let source = "directory-notes".to_string();
        register_directory_source(&source, root.path());
        let (db, _db_dir) = new_test_db().await;
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let doc = format!("{source}::{}", path.display());
        std::fs::write(&path, text).unwrap();
        handle_sync_source(State(state.clone()), Path(source.clone()))
            .await
            .unwrap();
        assert!(!db
            .get_memories_by_source_id("memory", &doc)
            .await
            .unwrap()
            .is_empty());
        std::fs::remove_file(&path).unwrap();
        handle_sync_source(State(state.clone()), Path(source.clone()))
            .await
            .unwrap();
        assert!(db
            .get_memories_by_source_id("memory", &doc)
            .await
            .unwrap()
            .is_empty());
        std::fs::write(&path, text).unwrap();
        handle_sync_source(State(state), Path(source))
            .await
            .unwrap();
        assert!(db
            .get_memories_by_source_id("memory", &doc)
            .await
            .unwrap()
            .iter()
            .any(|row| row.content.contains(text)));
    }

    #[tokio::test]
    async fn ux_add_7_an_emptied_file_keeps_its_forgotten_note_forgotten() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("note.txt");
        let text = "The harbour plan describes a ferry leaving every morning.";
        let source = "directory-notes".to_string();
        register_directory_source(&source, root.path());
        let (db, _db_dir) = new_test_db().await;
        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        let doc = format!("{source}::{}", path.display());
        std::fs::write(&path, text).unwrap();
        handle_sync_source(State(state.clone()), Path(source.clone()))
            .await
            .unwrap();
        db.forget_memory(&doc, "person", "test").await.unwrap();
        std::fs::write(&path, "").unwrap();
        handle_sync_source(State(state.clone()), Path(source.clone()))
            .await
            .unwrap();
        std::fs::write(&path, text).unwrap();
        handle_sync_source(State(state), Path(source))
            .await
            .unwrap();
        assert!(db
            .get_memories_by_source_id("memory", &doc)
            .await
            .unwrap()
            .is_empty());
        assert!(db.restore_forgotten_memory(&doc, "person").await.unwrap());
        assert!(db
            .get_memories_by_source_id("memory", &doc)
            .await
            .unwrap()
            .iter()
            .any(|row| row.content.contains(text)));
    }

    #[tokio::test]
    async fn rename_optimization_consumes_each_vanished_hash_only_once() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();

        let source_root = tempfile::tempdir().unwrap();
        let original_path = source_root.path().join("original.txt");
        let first_new_path = source_root.path().join("copy_a.txt");
        let second_new_path = source_root.path().join("copy_b.txt");
        let content = "One vanished document cannot be rebound into two new files.";
        std::fs::write(&original_path, content).unwrap();

        let source_id = "directory-duplicate-hash".to_string();
        register_directory_source(&source_id, source_root.path());
        let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();
        let (db, _db_dir) = new_test_db().await;
        seed_document(&db, &source_id, &original_path, &knowledge_path, content).await;

        std::fs::remove_file(&original_path).unwrap();
        std::fs::write(&first_new_path, content).unwrap();
        std::fs::write(&second_new_path, content).unwrap();

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        // The folder diff alone: the request also prepares what it
        // queued, covered by `re_syncing_a_changed_file_updates_its_text_before_returning`.
        let stats = sync_only(&state, &source_id).await;

        assert_eq!(
            stats.errors, 0,
            "duplicate content is valid, not a sync error"
        );
        assert_eq!(
            stats.ingested, 1,
            "one copy reuses chunks and the other must enter normal enrichment"
        );
        let mut rebound_files = 0usize;
        let mut queued_files = 0usize;
        for path in [&first_new_path, &second_new_path] {
            let doc_source_id = wenlan_core::sources::directory::document_source_id(
                &source_id,
                path,
                Some(&knowledge_path),
            );
            if !db
                .get_memories_by_source_id("memory", &doc_source_id)
                .await
                .unwrap()
                .is_empty()
            {
                rebound_files += 1;
            }
            if db
                .get_queue_entry(&source_id, &path.to_string_lossy())
                .await
                .unwrap()
                .is_some()
            {
                queued_files += 1;
            }
        }
        assert_eq!(rebound_files, 1);
        assert_eq!(queued_files, 1);
    }

    #[tokio::test]
    async fn occupied_rename_target_falls_back_to_normal_enrichment() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();

        let source_root = tempfile::tempdir().unwrap();
        let vanished_path = source_root.path().join("vanished.txt");
        let target_path = source_root.path().join("target.txt");
        let moved_content = "Content moving onto an already tracked target path.";
        let old_target_content = "The target previously held different content.";
        std::fs::write(&vanished_path, moved_content).unwrap();
        std::fs::write(&target_path, old_target_content).unwrap();

        let source_id = "directory-occupied-target".to_string();
        register_directory_source(&source_id, source_root.path());
        let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();
        let (db, _db_dir) = new_test_db().await;
        let vanished_doc = seed_document(
            &db,
            &source_id,
            &vanished_path,
            &knowledge_path,
            moved_content,
        )
        .await;
        let target_doc = seed_document(
            &db,
            &source_id,
            &target_path,
            &knowledge_path,
            old_target_content,
        )
        .await;

        std::fs::remove_file(&vanished_path).unwrap();
        std::fs::write(&target_path, moved_content).unwrap();
        let target_key = target_path.to_string_lossy().to_string();
        db.upsert_sync_state(
            &source_id,
            &target_key,
            -1,
            &content_hash(old_target_content),
        )
        .await
        .unwrap();

        let state = Arc::new(RwLock::new(ServerState {
            db: Some(db.clone()),
            ..ServerState::default()
        }));
        // The folder diff alone: the request also prepares what it
        // queued, covered by `re_syncing_a_changed_file_updates_its_text_before_returning`.
        let stats = sync_only(&state, &source_id).await;

        assert_eq!(stats.errors, 0);
        assert_eq!(stats.ingested, 1, "the occupied target must be enqueued");
        assert!(
            db.get_memories_by_source_id("memory", &vanished_doc)
                .await
                .unwrap()
                .is_empty(),
            "the vanished source is cleaned through canonical forget"
        );
        let target_chunks = db
            .get_memories_by_source_id("memory", &target_doc)
            .await
            .unwrap();
        assert_eq!(target_chunks.len(), 1, "target chunks must not be merged");
        assert_eq!(target_chunks[0].content, old_target_content);
        let queued = db
            .get_queue_entry(&source_id, &target_key)
            .await
            .unwrap()
            .expect("target should wait for bounded enrichment");
        assert_eq!(queued.content_hash, Some(content_hash(moved_content)));
    }
}
