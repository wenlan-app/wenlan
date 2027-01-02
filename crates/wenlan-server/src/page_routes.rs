// SPDX-License-Identifier: Apache-2.0
use crate::error::ServerError;
use crate::memory_routes::extract_agent_name;
use crate::route_registry::{get, member_get, member_post, member_put, post, put, TrackedRouter};
use crate::state::{ServerState, SharedState};
use crate::telemetry::TelemetryEvent;
use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::Json,
};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use wenlan_core::member_view::{
    self, MemberCreate, MemberDraft, MemberManualWrite, MemberMove, MemberPage, MemberPageDetail,
    MemberPageEntry, MemberPages, MemberRemoval, MemberRestore, MemberRevisions, MemberWrite,
};
use wenlan_types::requests::{
    CreatePageDraftRequest, ExportFormat, ExportPagesRequest, MovePageRequest,
    PageDraftVersionRequest, SearchPagesRequest, UpdatePageDraftRequest,
};
use wenlan_types::responses::{
    CreatePageResponse, MovePageResponse, OkfConceptRef, PageDraftResponse, PageInventoryEntry,
    PageInventoryResponse, PageProjectionStatus, PageReadResponse, PageRemovalResponse,
    PageRemovalStatus,
};
use wenlan_types::{WriteOutcome, WriteSpaceSource, WriteSpaceTarget};

pub use crate::member_view::PageResponse;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route(
            "/api/pages",
            member_get(handle_list_pages).member_post(handle_create_page),
        )
        .route("/api/pages/search", member_post(handle_search_pages))
        .route("/api/pages/drafts", member_post(handle_create_page_draft))
        .route(
            "/api/pages/drafts/{id}",
            member_put(handle_update_page_draft).delete(handle_discard_page_draft),
        )
        .route(
            "/api/pages/drafts/{id}/publish",
            member_post(handle_publish_page_draft),
        )
        .route("/api/pages/export", post(handle_export_pages))
        .route(
            "/api/pages/recent-changes",
            member_get(crate::routes::handle_recent_page_changes),
        )
        .route("/api/pages/orphan-links", get(handle_list_orphan_links))
        .route("/api/pages/{id}/export", post(handle_export_page))
        .route(
            "/api/pages/{id}",
            member_get(handle_get_page)
                .member_put(handle_refresh_page)
                .member_delete(handle_delete_page),
        )
        .route(
            "/api/pages/{id}/sources",
            member_get(handle_get_page_sources),
        )
        .route("/api/pages/{id}/links", get(handle_get_page_links))
        .route("/api/pages/{id}/move", member_post(handle_move_page))
        .route("/api/pages/{id}/archive", member_post(handle_archive_page))
        .route("/api/pages/{id}/restore", member_post(handle_restore_page))
        .route("/api/pages/{id}/rename", member_post(handle_rename_page))
        .route("/api/pages/{id}/space", post(handle_set_page_space))
        .route(
            "/api/pages/{id}/revisions",
            member_get(handle_get_page_revisions),
        )
        .route(
            "/api/pages/{id}/restore-version",
            post(handle_restore_page_version),
        )
        .route("/api/pages/{id}/fix", post(fix::handle_fix_page_range))
        .route(
            "/api/pages/{id}/fix/source",
            post(fix::source::handle_fix_page_source),
        )
        .route("/api/pages/{id}/review", post(handle_review_page))
        .route(
            "/api/pages/{id}/review-required",
            put(handle_set_page_review_required),
        )
}

pub(crate) fn register_manual_edit(
    router: TrackedRouter<SharedState>,
) -> TrackedRouter<SharedState> {
    router.route(
        "/api/memory/{id}/update-page",
        member_post(handle_update_page),
    )
}

/// One `GET /api/pages` window, with `limit` and `offset` counted in pages this
/// caller may see.
///
/// The truth adapter can hide a page, and it can only run after SQL has
/// picked the rows. Applying `limit` and `offset` to raw rows made any window
/// holding a hidden page come back short, and every pager of this route (the
/// app's `listAllPages`, MCP `list_pages`) reads a short window as the end of
/// the list, so every page after it silently disappeared. Here the scan
/// starts at the first row, skips `offset` visible pages, and keeps reading
/// until it has `limit` of them or the rows run out. Rescanning from the top
/// costs O(offset) rows per call, which is cheap at library sizes and keeps
/// the wire unchanged for every client.
#[allow(clippy::too_many_arguments)]
async fn list_visible_browse_pages(
    db: &wenlan_core::db::MemoryDB,
    grant: &wenlan_core::truth_contract::TruthGrant,
    status: &str,
    limit: usize,
    offset: usize,
    scope: &wenlan_core::read_scope::ReadScope,
    private: bool,
    knowledge_only: bool,
) -> Result<Vec<wenlan_core::pages::Page>, wenlan_core::WenlanError> {
    const MIN_SCAN_BATCH: usize = 100;
    let batch = limit.max(MIN_SCAN_BATCH);
    let mut skipped = 0;
    let mut row_offset = 0;
    let mut window = Vec::with_capacity(limit.min(batch));
    while window.len() < limit {
        // Q1 browse surface: `kind='entity'` dual-write shadow pages appear
        // here, so read the unfenced `_browse` twin (export + internal callers
        // keep the fenced `list_pages_scoped`).
        let rows = if private {
            db.list_pages_scoped_browse(status, batch as i64, row_offset as i64, scope)
                .await?
        } else {
            db.list_shared_pages_scoped(status, batch as i64, row_offset as i64, scope)
                .await?
        };
        let read = rows.len();
        row_offset += read;
        for page in wenlan_core::truth_adapter::filter_pages(db, grant, rows).await? {
            // The Library's rule: entity shadow pages are not notes.
            if knowledge_only && page.creation_kind == "entity" {
                continue;
            }
            if skipped < offset {
                skipped += 1;
            } else if window.len() < limit {
                window.push(page);
            }
        }
        if read < batch {
            break;
        }
    }
    Ok(window)
}

/// GET /api/pages
pub async fn handle_list_pages(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> Result<PageResponse<PageInventoryResponse, MemberPages<MemberPageEntry>>, ServerError> {
    let status = params.get("status").map(|s| s.as_str()).unwrap_or("active");
    let space = params
        .get("space")
        .or_else(|| params.get("domain"))
        .cloned();
    let limit: usize = params
        .get("limit")
        .and_then(|l| l.parse().ok())
        .unwrap_or(50);
    let offset: usize = params
        .get("offset")
        .and_then(|o| o.parse().ok())
        .unwrap_or(0);
    // `knowledge_only=true` leaves out entity shadow pages; the web Atlas
    // still reads them, so the default keeps them.
    let knowledge_only = params.get("knowledge_only").is_some_and(|v| v == "true");

    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    let scope =
        crate::read_scope::effective_read_scope(&db, space.as_deref(), header_space.as_deref())
            .await?;
    let private = crate::team_actor::can_read_private_memories(&headers);
    let pages = list_visible_browse_pages(
        &db,
        &view.grant,
        status,
        limit,
        offset,
        &scope,
        private,
        knowledge_only,
    )
    .await
    .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
    // Enrich only the final scoped, truth-filtered browse result. Entity shadow
    // pages and drafts are browse records, not Markdown projection claims.
    let page_ids: Vec<String> = pages
        .iter()
        .filter(|page| page.kind != "entity" && page.status != "draft")
        .map(|page| page.id.clone())
        .collect();
    // A note whose basis needs a look carries those rows; the quiet majority
    // carry none, so the list stays small.
    let mut basis_by_page = crate::page_basis_routes::non_ok_basis_by_citer(
        &db,
        &view.grant,
        &scope,
        &page_ids,
        private,
    )
    .await?;
    if !private {
        let mut locations = member_page_locations(
            &db,
            page_root.as_deref(),
            &headers,
            header_space.as_deref(),
            &page_ids,
        )
        .await;
        return Ok(PageResponse::Member(MemberPages {
            pages: pages
                .into_iter()
                .map(|page| {
                    let basis = basis_by_page.remove(&page.id).unwrap_or_default();
                    let location = locations.remove(&page.id);
                    let mut entry = member_view::inventory(member_view::page(page), basis);
                    entry.space_path = location;
                    entry
                })
                .collect(),
        }));
    }
    // The states shown are checked against the files as they read now, so a
    // list read without a Brief first does not call a changed note current.
    if !page_ids.is_empty() {
        crate::code_basis_routes::recheck_for_list(&db, &scope).await;
    }
    let mut code_basis_by_page =
        crate::code_basis_routes::non_ok_code_basis_by_page(&db, &page_ids).await?;
    let mut folders = HashMap::new();
    for page in pages.iter().filter(|page| page.status == "draft") {
        folders.insert(
            page.id.clone(),
            db.page_initial_folder_path(&page.id).await?,
        );
    }
    let filenames = if let Some(root) = page_root {
        tokio::task::spawn_blocking(move || {
            let ids: Vec<&str> = page_ids.iter().map(String::as_str).collect();
            wenlan_core::export::knowledge::KnowledgeWriter::new(root, &db)
                .live_page_filenames(&ids)
        })
        .await
        .unwrap_or_default()
    } else {
        HashMap::new()
    };
    Ok(PageResponse::Local(PageInventoryResponse {
        pages: pages
            .into_iter()
            .map(|page| PageInventoryEntry {
                detached_memory_ids: Vec::new(),
                basis: basis_by_page.remove(&page.id).unwrap_or_default(),
                code_basis: code_basis_by_page.remove(&page.id).unwrap_or_default(),
                storage_path: filenames.get(&page.id).cloned(),
                folder_path: folders.get(&page.id).cloned(),
                tags: wenlan_core::page_markdown::page_tags(&page.content),
                page,
            })
            .collect(),
    }))
}

/// `read=true` marks an AI tool reading the item itself. Wenlan also fetches
/// the same routes for a title or while connecting, and those are not reads.
#[derive(Debug, Default, serde::Deserialize)]
pub struct ToolReadQuery {
    #[serde(default)]
    pub read: bool,
}

/// GET /api/pages/:id
pub async fn handle_get_page(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: axum::http::HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Path(id): Path<String>,
    Query(query): Query<ToolReadQuery>,
) -> Result<PageResponse<PageReadResponse, MemberPageDetail>, ServerError> {
    let private = crate::team_actor::can_read_private_memories(&headers);
    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    // A page saved in Obsidian or another editor is read back first, so an
    // open page shows the edit within seconds. Best effort: the scheduler's
    // pass catches up on anything this misses.
    if private {
        let edit_root = page_root
            .clone()
            .unwrap_or_else(|| wenlan_core::config::load_config().knowledge_path_or_default());
        match wenlan_core::sources::page_watcher::sync_page_file_if_changed(&db, &edit_root, &id)
            .await
        {
            // An edit just taken in from the file may be a rule the person wrote.
            Ok(true) => drop(crate::skill_grow::RulesPageWrite::begin(&state, Some(&id)).await),
            Ok(false) => {}
            Err(error) => {
                tracing::debug!("[pages] reading back {id} from its file failed: {error}")
            }
        }
    }
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    // Q1 browse surface: a shadow id resolves 200 here, so read the unfenced
    // `_browse` twin (mutation/export by-id reads keep fenced `get_page_scoped`).
    let impact_fence = if private {
        db.try_get_page_fence(&id).await?
    } else {
        None
    };
    let page = if private {
        db.get_page_scoped_browse(&id, &scope).await
    } else {
        db.get_shared_page_scoped(&id, &scope).await
    }
    .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
    let routing_member = if page.is_none()
        && header_space.is_none()
        && headers.contains_key(crate::team_actor::DRAFT_SPACE_LOOKUP_HEADER)
    {
        crate::team_actor::from_headers(&headers)
    } else {
        None
    };
    if let Some(member) = routing_member {
        // The gate probes the Space before forwarding a mutation of the member's own draft.
        if let Some(draft) = db.get_member_page_draft(&id, &member.id).await? {
            return Ok(PageResponse::Member(MemberPageDetail::draft_space(draft)));
        }
    }
    match wenlan_core::truth_adapter::filter_page(&db, &view.grant, page)
        .await
        .map_err(|e| ServerError::SearchFailed(e.to_string()))?
    {
        Some(page) => {
            if !private
                && header_space.is_none()
                && crate::team_actor::from_headers(&headers).is_some()
            {
                return Ok(PageResponse::Member(MemberPageDetail::draft_space(page)));
            }
            let (basis, linked_changed) =
                page_related_notes(&db, &view.grant, &scope, &id, private).await?;
            if !private {
                let mut locations = member_page_locations(
                    &db,
                    page_root.as_deref(),
                    &headers,
                    header_space.as_deref(),
                    std::slice::from_ref(&id),
                )
                .await;
                let mut detail = member_view::read(member_view::page(page), basis, linked_changed);
                detail.page.space_path = locations.remove(&id);
                return Ok(PageResponse::Member(MemberPageDetail::Page(Box::new(
                    detail,
                ))));
            }
            // A note read in full is listed on the session card when the caller
            // names its AI session. Only after scope and truth authorization,
            // so a hidden note is never recorded.
            crate::session_routes::note_session_read(
                db.clone(),
                &headers,
                wenlan_types::SessionReadKind::ReadPage,
                &id,
                Some(wenlan_core::db::sessions::session_read_space_of(
                    page.space.as_deref(),
                )),
            );
            // An imported OKF concept carries its bundle frontmatter beside the
            // page, for display only. The key is omitted for every other page,
            // so a reader that does not know about OKF sees today's shape.
            // kind is intentionally skipped on the public Page wire; inspect the
            // authorized internal record before serialization.
            let is_draft = page.status == "draft";
            let has_live_file = wenlan_core::pages::is_active_file_page(&page);
            let mut folder_path = None;
            let mut storage_path = None;
            if is_draft {
                folder_path = Some(db.page_initial_folder_path(&id).await?);
            } else if has_live_file {
                // Resolve only after scope and truth authorization. A path is verified
                // physical metadata, never a guess from title or initial folder intent.
                if let Some(root) = page_root {
                    let db = db.clone();
                    let page_id = id.clone();
                    storage_path = tokio::task::spawn_blocking(move || {
                        wenlan_core::export::knowledge::KnowledgeWriter::new(root, &db)
                            .live_page_filenames(&[page_id.as_str()])
                            .remove(&page_id)
                    })
                    .await
                    .unwrap_or_default();
                }
            }
            let okf = match db.get_okf_concept(&id).await {
                Ok(Some(record)) => Some(OkfConceptRef {
                    source_id: record.source_id,
                    concept_id: record.concept_id,
                    frontmatter: record.frontmatter,
                    updated_at: record.updated_at,
                }),
                _ => None,
            };
            let mut selection_impacts = Vec::new();
            // Only a Full page may disclose its source information.
            let full = !wenlan_core::truth_adapter::filter_page_refs(
                &db,
                &view.grant,
                vec![id.clone()],
                |id| id.as_str(),
            )
            .await?
            .is_empty();
            if private && full && impact_fence.is_some() {
                if let Some(space) = page.space.as_deref() {
                    let source_scope = wenlan_core::read_scope::ReadScope::Space(space.to_owned());
                    let pending = db.pending_zotero_scope_impacts(&id, space).await?;
                    for (reason, locators) in &pending {
                        let mut titles = Vec::new();
                        let mut unavailable = reason == "selection_removed";
                        // Selection removal events are created for one source. Disconnect
                        // and unknown legacy events can contain a collection-wide batch.
                        if reason == "selection_removed" {
                            let mut canonical = std::collections::BTreeSet::new();
                            let mut display = std::collections::BTreeSet::new();
                            for locator in locators {
                                if let Ok(sources) = db
                                    .citation_sources(std::slice::from_ref(locator), &source_scope)
                                    .await
                                {
                                    if let Some(Some(source)) = sources.first() {
                                        canonical.insert(source.snapshot.source_id.clone());
                                        if let Ok(metadata) = db
                                            .citation_source_metadata(
                                                std::slice::from_ref(locator),
                                                &source_scope,
                                            )
                                            .await
                                        {
                                            for entry in metadata {
                                                let title = entry.title.trim();
                                                if !title.is_empty()
                                                    && !locators.iter().any(|id| id == title)
                                                    && title != source.snapshot.source_id
                                                {
                                                    display.insert(title.to_owned());
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if canonical.len() == 1 && display.len() == 1 {
                                titles = display.into_iter().collect();
                                unavailable = false;
                            }
                        }
                        selection_impacts.push(wenlan_types::responses::PageSelectionImpact {
                            reason: reason.clone(),
                            titles,
                            unavailable,
                        });
                    }
                    // Refuse to attach details from another generation or moved/recreated Space.
                    if db.try_get_page_fence(&id).await? != impact_fence
                        || db.pending_zotero_scope_impacts(&id, space).await? != pending
                    {
                        selection_impacts.clear();
                    }
                }
            }
            let body = Some(wenlan_core::page_body::body_parts(&page.content));
            let page_title = page.title.clone();
            let response = PageReadResponse {
                selection_impacts,
                code_basis: db.list_page_code_basis(&id).await?,
                basis,
                linked_changed,
                sentences_waiting: wenlan_core::sentences::sentences_waiting_if_read(&db, &id)
                    .await,
                update_waiting: wenlan_core::sentences::update_waiting_if_read(&db, &id).await,
                turned_down: wenlan_core::sentences::turned_down_if_read(&db, &id).await,
                undone: if full {
                    wenlan_core::contradiction_fix::undone_changes(&db, &page)
                        .await
                        .unwrap_or_default()
                } else {
                    Vec::new()
                },
                body,
                // The full list is the top-level `basis`; the entry's own
                // non-ok list is for inventories.
                page: PageInventoryEntry {
                    detached_memory_ids: if full {
                        db.detached_memory_ids(&page, &scope).await?
                    } else {
                        Vec::new()
                    },
                    basis: Vec::new(),
                    code_basis: Vec::new(),
                    tags: wenlan_core::page_markdown::page_tags(&page.content),
                    page,
                    storage_path,
                    folder_path,
                },
                okf,
            };
            if query.read && !crate::memory_routes::caller_is_person(&headers) {
                let tool = extract_agent_name(&headers, None);
                let detail = serde_json::json!({"page_title": page_title}).to_string();
                if let Err(error) = db
                    .record_tool_read(&tool, "page_read", std::slice::from_ref(&id), &detail)
                    .await
                {
                    tracing::warn!(%error, "could not record page read");
                }
            }
            Ok(PageResponse::Local(response))
        }
        // A hidden page 404s rather than 200-ing empty: for this caller it is
        // not there, and the existing not-found answer is the honest one.
        None => Err(ServerError::NotFound("page not found".to_string())),
    }
}

async fn member_page_locations(
    db: &Arc<wenlan_core::db::MemoryDB>,
    root: Option<&std::path::Path>,
    headers: &HeaderMap,
    space: Option<&str>,
    ids: &[String],
) -> HashMap<String, String> {
    let Some(root) = root else {
        return HashMap::new();
    };
    let Some(view) = crate::member_folders::view(
        db,
        root,
        !crate::team_actor::can_read_private_memories(headers),
        space,
    )
    .await
    else {
        return HashMap::new();
    };
    let db = db.clone();
    let root = root.to_owned();
    let ids = ids.to_vec();
    tokio::task::spawn_blocking(move || {
        let ids: Vec<_> = ids.iter().map(String::as_str).collect();
        wenlan_core::export::knowledge::KnowledgeWriter::new(root, &db)
            .live_page_filenames(&ids)
            .into_iter()
            .filter_map(|(id, path)| {
                let location = view.page_location(&id, &path)?;
                Some((id, location))
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

async fn page_related_notes(
    db: &wenlan_core::db::MemoryDB,
    grant: &wenlan_core::truth_contract::TruthGrant,
    scope: &wenlan_core::read_scope::ReadScope,
    id: &str,
    private: bool,
) -> Result<
    (
        Vec<wenlan_types::BasisRef>,
        Vec<wenlan_types::LinkedChanged>,
    ),
    ServerError,
> {
    let basis = crate::page_basis_routes::basis_refs(
        db,
        grant,
        scope,
        db.list_page_basis(id).await?,
        private,
    )
    .await?;
    let linked = db.linked_changed(id).await?;
    let linked_ids: Vec<_> = linked
        .iter()
        .map(|(page_id, _, _)| page_id.clone())
        .collect();
    let visible =
        crate::page_basis_routes::visible_ids_for(db, grant, scope, &linked_ids, private).await?;
    let linked_changed = linked
        .into_iter()
        .filter(|(page_id, _, _)| visible.contains(page_id))
        .map(|(page_id, title, version)| wenlan_types::LinkedChanged {
            page_id,
            title,
            version,
        })
        .collect();
    Ok((basis, linked_changed))
}

/// GET /api/pages/{id}/sources
///
/// Returns all source memories linked to a concept via the concept_sources join table,
/// enriched with memory metadata for display.
pub async fn handle_get_page_sources(
    State(state): State<Arc<RwLock<ServerState>>>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Path(id): Path<String>,
) -> Result<
    PageResponse<Vec<wenlan_types::PageSourceWithMemory>, crate::member_view::MemberSources>,
    ServerError,
> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };

    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    if !crate::team_actor::can_read_private_memories(&headers) {
        let page = db.get_shared_page_scoped(&id, &scope).await?;
        return match wenlan_core::truth_adapter::filter_page(&db, &view.grant, page).await? {
            Some(_) => Ok(PageResponse::Member([])),
            None => Err(ServerError::NotFound("page not found".into())),
        };
    }
    let page = db.page_source_set(&id, &scope).await?;
    // The provenance trail hangs off the page rather than being it, so it has
    // no entry form: `reduce_to_entry` strips `source_memory_ids` precisely
    // because handing them out turns a listing into a retrieval plan, and this
    // route hands out the memories themselves on top. Full or nothing.
    let full = || {
        wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, vec![id.as_str()], |id| *id)
    };
    if page.sources.is_empty() || full().await?.is_empty() {
        return Ok(PageResponse::Local(Vec::new()));
    }
    // The optional link view is for local, whole-library readers. A request
    // cannot widen a Space pin or a team grant, or change the evidence scope.
    let links = params.get("links").is_some_and(|v| v == "true")
        && !params.contains_key("space")
        && matches!(scope, wenlan_core::read_scope::ReadScope::Global)
        && matches!(
            crate::security::bind_scope_from_env(),
            crate::security::BindScope::Loopback | crate::security::BindScope::Unset
        );
    let result = db.enrich_page_sources(&page, links).await?;
    if links && (db.page_source_set(&id, &scope).await? != page || full().await?.is_empty()) {
        return Err(ServerError::NotFound("page not found".into()));
    }
    let (source_ids, citations) = db
        .get_page_scoped(&id, &scope)
        .await?
        .map(|page| (page.source_memory_ids, page.citations))
        .unwrap_or_default();
    Ok(PageResponse::Local(
        wenlan_core::citations::sources_in_marker_order(result, &source_ids, &citations),
    ))
}

/// Refuse a page mutation that targets an entity's page, naming the entity and
/// carrying its id as a field (#708).
///
/// The core guard produces the same sentence, but its only channel is an error
/// string; the desktop app needs the id to offer "open in Entities", so the
/// HTTP surface sends it separately. Returns `Ok(())` for every page that is
/// not an entity's, including ids that do not exist -- archive and delete keep
/// their no-op-on-missing behavior.
async fn reject_entity_page_mutation(
    db: &std::sync::Arc<wenlan_core::db::MemoryDB>,
    page_id: &str,
) -> Result<(), ServerError> {
    let Some(owner) = db.entity_shadow_page_owner(page_id).await? else {
        return Ok(());
    };
    let mut body = serde_json::json!({
        "error": wenlan_core::db::entity_shadow_page_guard_message(&owner.entity_name),
        "entity_name": owner.entity_name,
    });
    if let Some(entity_id) = owner.entity_id {
        body["entity_id"] = serde_json::Value::String(entity_id);
    }
    Err(ServerError::Structured {
        status: axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        body,
    })
}

/// PUT /api/pages/{id}/review-required
///
/// Set or clear a page's review lock. While it is set, every machine write
/// (an agent refresh with or without `expected_version`, and every pipeline
/// stage) stages a revision card instead of landing; human edits are never
/// gated by it. The flag is metadata: it does not bump the page version.
///
/// Anyone may lock a page. Only the person may unlock one: an AI tool that
/// could would let its own changes in.
pub async fn handle_set_page_review_required(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Path(id): Path<String>,
    Json(req): Json<wenlan_types::requests::SetPageReviewRequiredRequest>,
) -> Result<Json<wenlan_types::responses::PageReviewRequiredResponse>, ServerError> {
    let _rules = crate::skill_grow::RulesPageWrite::begin(&state, Some(&id)).await;
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    crate::read_scope::require_in_scope(&db, header_space.as_deref(), &id, &format!("page {id}"))
        .await?;
    reject_entity_page_mutation(&db, &id).await?;
    if !req.required && !crate::memory_routes::caller_is_person(&headers) {
        return Err(ServerError::ValidationError(
            "page_unlock_needs_the_person: only the person can unlock a page. Ask them to do it \
             with the page's Lock switch in Wenlan, or with `wenlan pages unlock` in their own \
             terminal. Nothing was changed."
                .into(),
        ));
    }
    if !db.set_page_review_required(&id, req.required).await? {
        return Err(ServerError::NotFound(format!("page {id} not found")));
    }
    let ai_edits = if req.required {
        wenlan_types::authorship::AiEditMode::Locked
    } else {
        wenlan_types::authorship::AiEditMode::Propose
    };
    Ok(Json(wenlan_types::responses::PageReviewRequiredResponse {
        page_id: id,
        review_required: req.required,
        ai_edits,
    }))
}

/// Serializes page archive, restore and Space move. Each holds it from its
/// database transition through its projection, so none moves or writes a file
/// against a state another has already changed. All are rare, deliberate
/// actions, so one lock for all pages costs nothing.
static PAGE_LIFECYCLE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// POST /api/pages/{id}/archive
///
/// Archives the database row, then moves the page's projected Markdown file
/// out of the pages folder into `archive/`, bytes untouched, so no file there
/// keeps posing as an active page. A failed move does not undo the archive:
/// the response reports `projection_status: pending` and the next daemon start
/// retries the move.
///
/// An AI tool (any request that is not the person's, see
/// `memory_routes::caller_is_person`) may not archive a page holding the
/// person's work (UX-WHO-2). Every archive is recorded in `agent_activity`.
///
/// A team member the team gate forwards archives in person, recorded as
/// that member, and only a page filed in the Space the gate checked.
pub async fn handle_archive_page(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    crate::team_actor::TeamActor(member): crate::team_actor::TeamActor,
    peer: crate::rulesync_routes::personal_rules::ai_tool::Peer,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<PageResponse<PageRemovalResponse, MemberRemoval>, ServerError> {
    let _rules = crate::skill_grow::RulesPageWrite::begin(&state, Some(&id)).await;
    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    let agent = extract_agent_name(&headers, None);
    // The person's yes in their AI tool's question box (UX-CHAT-35) is their
    // own archive, of the page the box named and no later version of it.
    let yes = boxed_yes(&body)?;
    let said_yes_to = yes.as_ref().map(|yes| yes.shown_version);
    if let Some(yes) = yes {
        crate::ai_memory_import::require_memory_answer(&headers, peer, yes.source)?;
        let as_shown = match db.get_page(&id).await? {
            Some(page) => {
                page.title == yes.shown_title
                    && page.space == yes.shown_space
                    && page.version == yes.shown_version
            }
            None => false,
        };
        if member.is_some() || !as_shown {
            return Err(ServerError::Conflict(
                "This page changed. Ask again to see it as it is now.".into(),
            ));
        }
    }
    let (remover, actor) = match (&member, said_yes_to) {
        (None, Some(version)) => {
            let remover = wenlan_core::post_write::PageRemover::PersonAt(version);
            let actor = remover_actor(&remover);
            (Some(remover), actor)
        }
        (Some(member), _) => {
            member_page_in_pinned_space(&db, &id, header_space.as_deref()).await?;
            (None, member.edited_by())
        }
        (None, None) => {
            let remover = page_remover(&headers, &agent);
            let actor = remover_actor(&remover);
            (Some(remover), actor)
        }
    };
    // A member's archive is recorded under their name in the activity log
    // as well as in the page's history.
    let remover = remover.unwrap_or(wenlan_core::post_write::PageRemover::Member(&actor));
    let session = crate::session_routes::extract_session_ref(&headers);
    archive_page_for(
        &db,
        page_root,
        &id,
        remover,
        &actor,
        header_space.as_deref(),
        session.as_ref(),
    )
    .await
    .map(|Json(response)| {
        PageResponse::for_caller(
            response,
            crate::team_actor::can_read_private_memories(&headers),
        )
    })
}

/// The yes in the request, when it carries one. This route took no body before,
/// so a caller that sends an empty one archives as it always did.
fn boxed_yes(body: &[u8]) -> Result<Option<wenlan_types::requests::ArchivePageYes>, ServerError> {
    if body.trim_ascii().is_empty() || body.trim_ascii() == b"{}" {
        return Ok(None);
    }
    serde_json::from_slice(body).map(Some).map_err(|_| {
        ServerError::ValidationError("This is not an answer to archive a page.".into())
    })
}

/// Who an archive or restore is recorded as (`page_history.actor`).
fn remover_actor(remover: &wenlan_core::post_write::PageRemover<'_>) -> String {
    match remover {
        wenlan_core::post_write::PageRemover::Person
        | wenlan_core::post_write::PageRemover::PersonAt(_) => {
            wenlan_core::db::page_history_actor::PERSON_ACTOR.to_string()
        }
        wenlan_core::post_write::PageRemover::Member(actor) => (*actor).to_string(),
        wenlan_core::post_write::PageRemover::Ai(agent)
        | wenlan_core::post_write::PageRemover::AiTakesBack { agent, .. }
        | wenlan_core::post_write::PageRemover::MemberAi(agent) => {
            wenlan_core::db::page_history_actor::ai_actor(agent)
        }
    }
}

/// Who asks to archive or delete a page: the person only when the request
/// carries the app's person marker and no agent name.
fn page_remover<'a>(
    headers: &HeaderMap,
    agent: &'a str,
) -> wenlan_core::post_write::PageRemover<'a> {
    if !crate::team_actor::can_read_private_memories(headers) {
        wenlan_core::post_write::PageRemover::MemberAi(agent)
    } else if crate::memory_routes::caller_is_person(headers) {
        wenlan_core::post_write::PageRemover::Person
    } else {
        wenlan_core::post_write::PageRemover::Ai(agent)
    }
}

fn page_removal_error(error: wenlan_core::post_write::PageRemovalError, id: &str) -> ServerError {
    use wenlan_core::post_write::PageRemovalError;
    match error {
        PageRemovalError::NotFound => page_outside_scope(id),
        PageRemovalError::Refused(code) => ServerError::Structured {
            status: axum::http::StatusCode::FORBIDDEN,
            body: serde_json::json!({
                "code": code,
                "error": wenlan_core::post_write::page_removal_refusal_message(code),
            }),
        },
        PageRemovalError::Failed(error) => ServerError::from(error),
    }
}

/// Why deleting its folder must leave a page where it is.
pub(crate) enum FolderPageKept {
    /// It cannot be archived by anyone.
    Stays,
    /// Only the person may: it holds their writing (UX-WHO-2).
    Persons,
}

/// Whether this caller may archive the page with its folder, asked for every
/// page before the first is archived. A page already archived whose file is
/// still there may go: its move is finished.
pub(crate) async fn folder_page_kept(
    db: &Arc<wenlan_core::db::MemoryDB>,
    headers: &HeaderMap,
    id: &str,
) -> Result<Option<FolderPageKept>, ServerError> {
    let Some(page) = db.get_page(id).await? else {
        return Ok(Some(FolderPageKept::Stays));
    };
    if page.status == "archived" {
        return Ok(None);
    }
    // A page still being written is not archived: it only leaves the folder.
    if page.status != "draft"
        && (!wenlan_core::pages::is_active_file_page(&page)
            || reject_entity_page_mutation(db, id).await.is_err())
    {
        return Ok(Some(FolderPageKept::Stays));
    }
    let agent = extract_agent_name(headers, None);
    let person = page_remover(headers, &agent) == wenlan_core::post_write::PageRemover::Person;
    Ok(
        (!person && wenlan_core::post_write::page_holds_persons_work(db, &page).await?)
            .then_some(FolderPageKept::Persons),
    )
}

/// Archives one page of a folder being deleted, as `POST /archive` would for
/// the same caller, or finishes an archive whose file is still in the folder.
/// `false`: its file could not be moved out yet. With the version, when this
/// call archived it.
pub(crate) async fn archive_folder_page(
    state: &SharedState,
    db: &Arc<wenlan_core::db::MemoryDB>,
    root: &std::path::Path,
    headers: &HeaderMap,
    id: &str,
    said_yes: bool,
) -> Result<(bool, Option<i64>), ServerError> {
    let _rules = crate::skill_grow::RulesPageWrite::begin(state, Some(id)).await;
    let agent = extract_agent_name(headers, None);
    let remover = if said_yes {
        wenlan_core::post_write::PageRemover::Person
    } else {
        page_remover(headers, &agent)
    };
    let actor = remover_actor(&remover);
    let session = crate::session_routes::extract_session_ref(headers);
    let root = root.to_path_buf();
    let Json(archived) = archive_page_for(
        db,
        Some(root.clone()),
        id,
        remover,
        &actor,
        None,
        session.as_ref(),
    )
    .await?;
    if archived.version.is_some() {
        let settled = archived.projection_status == Some(PageProjectionStatus::Synced);
        return Ok((settled, archived.version));
    }
    let _lifecycle = PAGE_LIFECYCLE.lock().await;
    let Some(page) = db.get_page(id).await? else {
        return Ok((false, None));
    };
    wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root, db)
        .archive_page_if_still_archived(db, id, page.version)
        .await?;
    Ok((page.status == "archived", None))
}

/// The archive both `POST /archive` and `DELETE` run.
async fn archive_page_for(
    db: &Arc<wenlan_core::db::MemoryDB>,
    page_root: Option<std::path::PathBuf>,
    id: &str,
    remover: wenlan_core::post_write::PageRemover<'_>,
    actor: &str,
    header_space: Option<&str>,
    session: Option<&wenlan_types::SessionRef>,
) -> Result<Json<PageRemovalResponse>, ServerError> {
    // Checked here, not left to the core fence, so the refusal can carry the
    // entity id as a field. The core fence still stands behind it for every
    // caller that does not come through this route.
    reject_entity_page_mutation(db, id).await?;
    let scope = crate::read_scope::effective_read_scope(db, None, header_space).await?;
    let _lifecycle = PAGE_LIFECYCLE.lock().await;
    let archived_version = wenlan_core::post_write::archive_page_as(db, id, remover, &scope)
        .await
        .map_err(|error| page_removal_error(error, id))?;
    // Who archived it, on that version's history row. Best effort: the
    // archive already happened, and a missing name is shown as none.
    if let Some(version) = archived_version {
        if let Err(error) = db.stamp_page_history_actor(id, version, actor).await {
            tracing::warn!("[page] archived {id} but could not record who: {error}");
        }
    }
    // The archive's history row names the session that asked for it, as a
    // create or refresh does: that one version, so no other row written in
    // the same second is stamped. Best effort: the archive already happened.
    if let (Some(session), Some(version)) = (session, archived_version) {
        let space = db
            .get_page(id)
            .await
            .ok()
            .flatten()
            .and_then(|page| page.space);
        if let Err(error) = db
            .stamp_page_history_version_session(id, version, session, space.as_deref())
            .await
        {
            tracing::warn!(
                "[session] failed to stamp archive of page {id} with {session}: {error}"
            );
        }
    }
    let mut body = PageRemovalResponse {
        status: PageRemovalStatus::Archived,
        restorable: archived_version.is_some(),
        version: archived_version,
        projection_status: None,
        projection_error: None,
    };
    // Only the call that archived the page moves its file, only while the
    // page is still archived at the version this archive produced, and only
    // files no newer than it. The lifecycle lock keeps a restore out until
    // the move is done. A page that was already archived keeps whatever the
    // startup sweep does.
    if let Some((root, version)) = page_root.zip(archived_version) {
        let projection = wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root, db);
        match projection
            .archive_page_if_still_archived(db, id, version)
            .await
        {
            Ok(_) => body.projection_status = Some(PageProjectionStatus::Synced),
            Err(error) => {
                tracing::warn!(
                    "[page] archived {id} but its file stays in the pages folder: {error}"
                );
                body.projection_status = Some(PageProjectionStatus::Pending);
                body.projection_error = Some(error.to_string());
            }
        }
    }
    // A page that was already archived can still be restored.
    if archived_version.is_none() {
        body.restorable = db
            .get_page(id)
            .await?
            .is_some_and(|page| page.status == "archived");
    }
    Ok(Json(body))
}

/// POST /api/pages/{id}/restore
///
/// Put an archived page back. The database row is restored first (and,
/// under a new title, other pages' `[[links]]` to the old title are updated
/// as a rename updates them); the projected Markdown file is then rewritten
/// from that durable row, and a projection failure is reported as
/// `projection_status: pending` rather than undoing the restore. Refusals carry a typed `code`
/// ([`wenlan_types::responses::RestorePageErrorCode`]).
pub async fn handle_restore_page(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    crate::team_actor::TeamActor(member): crate::team_actor::TeamActor,
    view: crate::truth_guard::TruthView,
    Path(id): Path<String>,
    Json(req): Json<wenlan_types::requests::RestorePageRequest>,
) -> Result<PageResponse<wenlan_types::responses::RestorePageResponse, MemberRestore>, ServerError>
{
    let _rules = crate::skill_grow::RulesPageWrite::begin(&state, Some(&id)).await;
    let (db, page_root) = {
        let state = state.read().await;
        (
            state.db.clone().ok_or(ServerError::DbNotInitialized)?,
            state
                .lint_config
                .page_root()
                .map(std::path::Path::to_path_buf),
        )
    };
    // A team member restores only a page filed in the Space the gate checked,
    // and is recorded as that member.
    let actor = match &member {
        Some(member) => {
            member_page_in_pinned_space(&db, &id, header_space.as_deref()).await?;
            member.edited_by()
        }
        None => {
            let agent = extract_agent_name(&headers, None);
            remover_actor(&page_remover(&headers, &agent))
        }
    };
    // Held through the projection below; see `PAGE_LIFECYCLE`.
    let _lifecycle = PAGE_LIFECYCLE.lock().await;
    if view.grant.is_tool() {
        let ids = db.rename_link_source_ids(&id).await?;
        view.require_pages(&db, &ids).await?;
    }
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    // Restore names one page, so it passes the same named-page truth filter
    // as `GET /api/pages/{id}`: a page this caller may not see is not there.
    if wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, vec![id.clone()], |id| {
        id.as_str()
    })
    .await?
    .is_empty()
    {
        return Err(ServerError::NotFound("page not found".into()));
    }
    // Under a new title this also updates other pages' links to the old one,
    // as a rename does; the counts ride the response.
    let mut response = wenlan_core::post_write::restore_page_for(
        &db,
        &id,
        req.title.as_deref(),
        req.expected_version,
        &scope,
        page_root.as_deref(),
        member.is_some(),
    )
    .await
    .map_err(restore_error)?;
    // A replay of a restore that already landed writes nothing and answers
    // the version it was asked at; naming anyone then would put a name on
    // an earlier row.
    if response.version != req.expected_version {
        if let Err(error) = db
            .stamp_page_history_actor(&id, response.version, &actor)
            .await
        {
            tracing::warn!("[page] restored {id} but could not record who: {error}");
        }
    }
    if let Some(root) = page_root {
        // Use the current durable row rather than request/saved editor text.
        let projection = wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root, &db);
        match db.get_page_scoped(&id, &scope).await {
            Ok(Some(page)) if page.status == "active" && page.version == response.version => {
                match projection.write_page_gated(&db, &page).await {
                    Ok(Some(_)) => response.projection_status = PageProjectionStatus::Synced,
                    Ok(None) => response.projection_status = PageProjectionStatus::Hidden,
                    Err(error) => {
                        response.projection_status = PageProjectionStatus::Pending;
                        response.projection_error = Some(error.to_string());
                    }
                }
            }
            _ => {
                response.projection_status = PageProjectionStatus::Pending;
                response.projection_error = Some(
                    "restored page changed before projection; reload its current version".into(),
                );
            }
        }
    }
    Ok(PageResponse::for_caller(
        response,
        crate::team_actor::can_read_private_memories(&headers),
    ))
}

fn restore_error(error: wenlan_core::db::RestorePageError) -> ServerError {
    use wenlan_types::responses::RestorePageErrorCode as Code;
    match error {
        wenlan_core::db::RestorePageError::Refused {
            code,
            current_version,
        } => ServerError::Structured {
            status: match code {
                Code::PageVersionConflict | Code::PageTitleTaken | Code::PageNotArchived => {
                    axum::http::StatusCode::CONFLICT
                }
                Code::PageTitleFixed | Code::PageNotRestorable => {
                    axum::http::StatusCode::UNPROCESSABLE_ENTITY
                }
            },
            body: serde_json::json!({
                "code": code,
                "error": wenlan_core::db::restore_refusal_message(code),
                "current_version": current_version,
            }),
        },
        wenlan_core::db::RestorePageError::Failed(error) => ServerError::from(error),
    }
}

/// POST /api/pages/{id}/space
///
/// Move one active ordinary note into another registered Space, or into no
/// Space (`space` omitted or empty). Only a caller not locked to a Space may
/// do this. The database row moves first, in one transaction with its history
/// entry and basis refresh; the projected Markdown file is then rewritten from
/// that durable row so its `space:` line follows, and a projection failure is
/// reported as `projection_status: pending` rather than undoing the move.
/// `unreadable_source_positions` names, by position only, the page's sources
/// its new Space cannot read. Refusals carry a typed `code`
/// ([`wenlan_types::responses::SetPageSpaceErrorCode`]).
pub async fn handle_set_page_space(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Path(id): Path<String>,
    Json(req): Json<wenlan_types::requests::SetPageSpaceRequest>,
) -> Result<Json<wenlan_types::responses::SetPageSpaceResponse>, ServerError> {
    let _rules = crate::skill_grow::RulesPageWrite::begin(&state, Some(&id)).await;
    let (db, page_root) = {
        let state = state.read().await;
        (
            state.db.clone().ok_or(ServerError::DbNotInitialized)?,
            state
                .lint_config
                .page_root()
                .map(std::path::Path::to_path_buf),
        )
    };
    // Held through the projection below; see `PAGE_LIFECYCLE`.
    let _lifecycle = PAGE_LIFECYCLE.lock().await;
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    // The move names one page, so it passes the same named-page truth filter
    // as `GET /api/pages/{id}`: a page this caller may not see is not there.
    if wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, vec![id.clone()], |id| {
        id.as_str()
    })
    .await?
    .is_empty()
    {
        return Err(ServerError::NotFound("page not found".into()));
    }
    let mut response = db
        .set_page_space(&id, req.space.as_deref(), req.expected_version, &scope)
        .await
        .map_err(set_page_space_error)?;
    if let Some(root) = page_root {
        // Use the current durable row rather than request text.
        let projection = wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root, &db);
        match db.get_page_scoped(&id, &scope).await {
            Ok(Some(page)) if page.status == "active" && page.version == response.version => {
                match projection.write_page_gated(&db, &page).await {
                    Ok(Some(_)) => response.projection_status = PageProjectionStatus::Synced,
                    Ok(None) => response.projection_status = PageProjectionStatus::Hidden,
                    Err(error) => {
                        response.projection_status = PageProjectionStatus::Pending;
                        response.projection_error = Some(error.to_string());
                    }
                }
            }
            _ => {
                response.projection_status = PageProjectionStatus::Pending;
                response.projection_error =
                    Some("moved page changed before projection; reload its current version".into());
            }
        }
    }
    Ok(Json(response))
}

fn set_page_space_error(error: wenlan_core::db::SetPageSpaceError) -> ServerError {
    use wenlan_types::responses::SetPageSpaceErrorCode as Code;
    match error {
        wenlan_core::db::SetPageSpaceError::Refused {
            code,
            current_version,
        } => ServerError::Structured {
            status: match code {
                Code::PageSpaceVersionConflict | Code::PageSpaceTitleTaken => {
                    axum::http::StatusCode::CONFLICT
                }
                Code::PageSpaceNotMovable | Code::PageSpaceUnknown => {
                    axum::http::StatusCode::UNPROCESSABLE_ENTITY
                }
                Code::PageSpaceNeedsGlobalScope => axum::http::StatusCode::FORBIDDEN,
            },
            // `error` leads with the code so a client that keeps only the
            // part before `:` (the MCP server) still switches on it.
            body: serde_json::json!({
                "code": code,
                "error": format!(
                    "{}: {}",
                    code.as_str(),
                    wenlan_core::db::set_page_space_refusal_message(code)
                ),
                "current_version": current_version,
            }),
        },
        wenlan_core::db::SetPageSpaceError::Failed(error) => ServerError::from(error),
    }
}

/// `?permanent=true` or `?added_version=N` on `DELETE /api/pages/{id}`.
#[derive(Debug, Default, serde::Deserialize)]
pub struct DeletePageQuery {
    #[serde(default)]
    pub permanent: bool,
    /// An AI tool takes back a page it added, still at this version: allowed
    /// also for a page without sources, as long as AI tools wrote all of it.
    #[serde(default)]
    pub added_version: Option<i64>,
}

/// DELETE /api/pages/{id}
///
/// Archives the page, as `POST /api/pages/{id}/archive` does: its history
/// stays and `POST /api/pages/{id}/restore` brings it back. The response says
/// `status: archived, restorable: true`. A page id that does not exist gets
/// 404, with or without `?permanent=true`.
///
/// `?permanent=true` removes the DB row, its history, and the projected
/// `<pages dir>/<slug>.md` file for good. Only the person, in the app, may
/// ask for it (the app's person marker and no agent name); anything else gets
/// 403 `permanent_delete_needs_person`. DB-first so a transient md removal
/// failure leaves a stale file (cheap to clean up) rather than a stranded DB
/// row (invisible to the user). Both are recorded in `agent_activity`.
pub async fn handle_delete_page(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Path(id): Path<String>,
    axum::extract::Query(query): axum::extract::Query<DeletePageQuery>,
) -> Result<PageResponse<PageRemovalResponse, MemberRemoval>, ServerError> {
    let private = crate::team_actor::can_read_private_memories(&headers);
    let _rules = crate::skill_grow::RulesPageWrite::begin(&state, Some(&id)).await;
    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    // An entity's page is not a row in the pages table: its refusal, which
    // names the entity, comes before the not-found check.
    reject_entity_page_mutation(&db, &id).await?;
    if db.get_page(&id).await?.is_none() {
        return Err(ServerError::NotFound(format!("page {id} not found")));
    }
    let agent = extract_agent_name(&headers, None);
    let remover = match (page_remover(&headers, &agent), query.added_version) {
        (wenlan_core::post_write::PageRemover::Ai(agent), Some(version)) => {
            wenlan_core::post_write::PageRemover::AiTakesBack { agent, version }
        }
        (remover, _) => remover,
    };
    if !query.permanent {
        let session = crate::session_routes::extract_session_ref(&headers);
        let actor = remover_actor(&remover);
        return archive_page_for(
            &db,
            page_root,
            &id,
            remover,
            &actor,
            header_space.as_deref(),
            session.as_ref(),
        )
        .await
        .map(|Json(response)| PageResponse::for_caller(response, private));
    }

    let knowledge_path = wenlan_core::config::load_config().knowledge_path_or_default();
    let projection =
        wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(knowledge_path, &db);
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    wenlan_core::post_write::delete_page_permanently(&db, &id, remover, &scope)
        .await
        .map_err(|error| page_removal_error(error, &id))?;

    if let Err(e) = projection.remove_page(&id) {
        tracing::warn!(
            "[page] DB row deleted but md projection cleanup failed for {}: {}",
            id,
            e
        );
    }
    // What fails here is tried again at the next start.
    clear_kept_copies(&db, &projection, &std::iter::once(id).collect()).await;

    Ok(PageResponse::for_caller(
        PageRemovalResponse {
            status: PageRemovalStatus::Deleted,
            restorable: false,
            version: None,
            projection_status: None,
            projection_error: None,
        },
        private,
    ))
}

/// Remove what Wenlan keeps outside the database of pages the person deleted
/// for good: the page's own file, set-aside and archived page files, and the
/// original a page was made from. Each page is tried on its own.
pub async fn clear_kept_copies(
    db: &wenlan_core::db::MemoryDB,
    projection: &wenlan_core::export::knowledge::KnowledgeProjectionWrite,
    page_ids: &std::collections::HashSet<String>,
) {
    let files = projection.page_files();
    for id in page_ids.iter().filter(|id| files.contains_key(*id)) {
        if let Err(e) = projection.remove_page(id) {
            tracing::warn!("[page] file of deleted page {id} not removed: {e}");
        }
    }
    if let Err(e) = projection.remove_kept_copies(page_ids) {
        tracing::warn!("[page] kept copies of deleted pages not removed: {e}");
    }
    let data_root = wenlan_core::config::data_root();
    for id in page_ids {
        if let Err(e) =
            wenlan_core::chat_import::originals::remove_original_of_deleted_page(db, &data_root, id)
                .await
        {
            tracing::warn!("[page] original of deleted page {id} not removed: {e}");
        }
    }
}

/// POST /api/pages/search
pub async fn handle_search_pages(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Json(req): Json<SearchPagesRequest>,
) -> Result<
    PageResponse<wenlan_types::responses::SearchPagesResponse, MemberPages<MemberPage>>,
    ServerError,
> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope =
        crate::read_scope::effective_read_scope(&db, req.space.as_deref(), header_space.as_deref())
            .await?;
    // A word inside a run of Chinese or Japanese characters is found only by
    // its literal text, and search by meaning then returns unrelated pages:
    // when some pages contain the words, the results are those (UX-FIND-1).
    // A search narrowed to one kind of page keeps the usual path.
    let limit = req.limit.unwrap_or(20);
    let fetch = limit.saturating_add(db.stopped_page_count(&view.grant).await?);
    if !crate::team_actor::can_read_private_memories(&headers) {
        let pages = hosted_page_candidates(
            &db,
            &req.query,
            limit,
            req.page_type.as_deref(),
            &scope,
            &view.grant,
        )
        .await?;
        let pages = wenlan_core::truth_adapter::filter_pages(&db, &view.grant, pages).await?;
        return Ok(PageResponse::Member(MemberPages {
            pages: pages.into_iter().map(member_view::page).collect(),
        }));
    }
    let literal = if req.page_type.is_none() && req.query.chars().any(is_cjk_char) {
        db.pages_containing_text(&req.query, fetch, &scope)
            .await
            .map_err(|e| ServerError::SearchFailed(e.to_string()))?
    } else {
        Vec::new()
    };
    let literal = wenlan_core::truth_adapter::filter_pages(&db, &view.grant, literal).await?;
    let mut results = if literal.is_empty() {
        db.search_pages_for(
            &req.query,
            limit,
            req.page_type.as_deref(),
            &scope,
            wenlan_core::db::PageReader::Browse,
            &view.grant,
        )
        .await
        .map_err(|e| ServerError::SearchFailed(e.to_string()))?
    } else {
        literal
    };
    // The page a person names comes first. Search by meaning can miss a title
    // it has no sense for (a name, a code) and ranks a page that only mentions
    // the words above the page itself.
    if req.page_type.is_none() {
        let mut titled = db
            .pages_titled(&req.query, fetch, &scope)
            .await
            .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
        for page in &mut titled {
            page.relevance_score = match results.iter().position(|hit| hit.id == page.id) {
                Some(at) => results.remove(at).relevance_score,
                None => wenlan_core::pages::PAGE_RELEVANCE_FLOOR,
            };
        }
        titled.append(&mut results);
        results = titled;
    }
    let mut results = wenlan_core::truth_adapter::filter_pages(&db, &view.grant, results)
        .await
        .map_err(|e| ServerError::SearchFailed(e.to_string()))?;
    results.truncate(limit);
    Ok(PageResponse::Local(
        wenlan_types::responses::SearchPagesResponse { pages: results },
    ))
}

async fn hosted_page_candidates(
    db: &wenlan_core::db::MemoryDB,
    query: &str,
    limit: usize,
    page_type: Option<&str>,
    scope: &wenlan_core::read_scope::ReadScope,
    grant: &wenlan_core::truth_contract::TruthGrant,
) -> Result<Vec<wenlan_types::Page>, ServerError> {
    if page_type.is_none() && (query.chars().any(is_cjk_char) || !db.embedder_ready()) {
        let fetch = limit.saturating_add(db.stopped_page_count(grant).await?);
        let mut pages = db.shared_pages_containing_text(query, fetch, scope).await?;
        pages.retain(|p| grant.allows(p));
        pages.truncate(limit);
        if !pages.is_empty() || !db.embedder_ready() {
            return Ok(pages);
        }
    }
    Ok(db
        .search_pages_for(
            query,
            limit,
            page_type,
            scope,
            wenlan_core::db::PageReader::Shared,
            grant,
        )
        .await?)
}

pub(crate) async fn search_hosted_page_hits(
    db: &wenlan_core::db::MemoryDB,
    query: &str,
    limit: usize,
    scope: &wenlan_core::read_scope::ReadScope,
    grant: &wenlan_core::truth_contract::TruthGrant,
) -> Result<Vec<wenlan_types::SearchResult>, ServerError> {
    let pages = hosted_page_candidates(db, query, limit, None, scope, grant).await?;
    let pages =
        wenlan_core::truth_adapter::filter_page_refs(db, grant, pages, |p| p.id.as_str()).await?;
    Ok(pages
        .into_iter()
        .map(wenlan_core::member_view::search_hit)
        .collect())
}

fn is_cjk_char(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xAC00..=0xD7AF)
}

/// POST /api/pages
///
/// Atomic md-first + DB-index. The `<pages dir>/<slug>.md` file (default
/// `~/.wenlan/pages/`, slug made unique on collision) is the
/// human-readable canonical form; the DB row is the hybrid index over it.
/// If the DB insert fails after the md write succeeds, the md file is
/// removed so the two stores stay consistent.
pub async fn handle_create_page(
    view: crate::truth_guard::TruthView,
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Json(wire): Json<wenlan_types::requests::CreatePageWithBasisRequest>,
) -> Result<PageResponse<CreatePageResponse, MemberCreate>, ServerError> {
    let private = crate::team_actor::can_read_private_memories(&headers);
    if !private
        && (!wire.create.source_memory_ids.is_empty()
            || wire.create.entity_id.is_some()
            || !wire.code_basis.is_empty()
            || !wire.citation_targets.is_empty()
            || wire.organize_run_id.is_some())
    {
        return Err(hosted_page_source_refusal());
    }
    let req = &wire.create;
    // An omitted creation_kind is resolved by the core writer from the
    // distinct source count against the distillation floor. Classify
    // telemetry with the same resolver so MCP's compact write_page payload is
    // counted as a wiki generation exactly when it lands as distilled.
    let (telemetry, page_min_cluster_size) = {
        let s = state.read().await;
        (
            s.telemetry.clone(),
            s.tuning.distillation.page_min_cluster_size,
        )
    };
    let is_distilled = wenlan_core::post_write::resolve_page_creation_kind(
        req.creation_kind.as_deref(),
        &req.source_memory_ids,
        page_min_cluster_size,
    ) == "distilled";
    let mut rules = crate::skill_grow::RulesPageWrite::begin(&state, None).await;
    let mut slow = crate::slow_save::SlowSaveLog::start("saving a page");
    let result = handle_create_page_inner(
        view,
        State(state),
        headers,
        crate::space_header::SpaceHeader(header_space),
        Json(wire),
    )
    .await;
    slow.finish(&result);
    if let Ok(Json(response)) = &result {
        rules.page(&response.id);
    }
    if is_distilled {
        match &result {
            Ok(Json(response)) if response.write_outcome == Some(WriteOutcome::Created) => {
                telemetry.record(TelemetryEvent::WikiGenerated)
            }
            Ok(_) => {}
            Err(_) => telemetry.record(TelemetryEvent::WikiError),
        }
    }
    result.map(|Json(response)| PageResponse::for_caller(response, private))
}

/// A wait for the shared write lock longer than this is logged.
const SLOW_SPACE_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

async fn handle_create_page_inner(
    view: crate::truth_guard::TruthView,
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Json(wire): Json<wenlan_types::requests::CreatePageWithBasisRequest>,
) -> Result<Json<CreatePageResponse>, ServerError> {
    let wenlan_types::requests::CreatePageWithBasisRequest {
        create: mut req,
        basis,
        code_basis,
        citation_targets,
        organize_run_id,
    } = wire;
    let agent = extract_agent_name(&headers, None);
    let private = crate::team_actor::can_read_private_memories(&headers);
    let (db, page_root, page_min_cluster_size, page_match_threshold) = {
        let s = state.read().await;
        (
            s.db.as_ref()
                .cloned()
                .ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
            s.tuning.distillation.page_min_cluster_size,
            s.tuning.distillation.page_match_threshold,
        )
    };

    // The tool writing is registered like a memory writer, so its recall
    // sees the page it is about to write.
    crate::agent_presence::note_page_writer(
        &db,
        crate::agent_presence::calling_tool(&headers, None).as_deref(),
    )
    .await?;

    let write_started_at = chrono::Utc::now().timestamp();
    let asked = std::time::Instant::now();
    let _space_write_guard = db.lock_space_writes().await;
    if asked.elapsed() >= SLOW_SPACE_LOCK_WAIT {
        tracing::warn!(
            "[pages] a page save waited {:.1}s for another write to finish",
            asked.elapsed().as_secs_f64()
        );
    }
    let target = normalize_page_write_target(&req.space, req.workspace.as_deref())?;
    let resolved = db
        .resolve_write_space(&target, header_space.as_deref())
        .await?;
    req.space = match resolved.space_name.as_ref() {
        Some(name) => WriteSpaceTarget::Named(name.clone()),
        None => WriteSpaceTarget::Uncategorized,
    };
    req.workspace = resolved.space_name.clone();
    // Refuse a bad basis before anything is created, so the agent is told
    // instead of getting a note without the basis it said it relied on.
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    view.require_pages(&db, &req.source_memory_ids).await?;
    crate::page_basis_routes::refuse_note_ids_in_sources(&db, &scope, &req.source_memory_ids)
        .await?;
    let marks: Vec<(String, i64)> = basis
        .iter()
        .map(|b| (b.page_id.clone(), b.version))
        .collect();
    view.require_pages(
        &db,
        &marks.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
    )
    .await?;
    crate::page_basis_routes::require_basis_visible(&db, &scope, &marks, private).await?;
    db.check_basis_candidates(&marks)
        .await
        .map_err(crate::page_basis_routes::basis_error)?;
    // Lines of code the note relies on are read and fingerprinted before
    // anything is created, so a path out of the repository or a file that cannot
    // be read refuses the whole request instead of landing as a row that was
    // never true.
    let prepared_code_basis = wenlan_core::code_basis::prepare_code_basis(&code_basis)
        .await
        .map_err(crate::code_basis_routes::code_basis_error)?;
    // `[n]` citations are checked against the named sources now, before
    // anything is created: a page whose cited sentences do not match their
    // sources is refused with the reason, and nothing lands.
    let citation_scope = resolved
        .space_name
        .clone()
        .map(wenlan_core::read_scope::ReadScope::Space)
        .unwrap_or(wenlan_core::read_scope::ReadScope::Uncategorized);
    let (checked, citation_snapshots) = check_write_citations(
        &db,
        &req.content,
        &req.source_memory_ids,
        &citation_scope,
        &citation_targets,
        None,
        false,
    )
    .await?;
    let (citations_json, citations_summary) = match checked {
        Some((body, json, summary)) => {
            req.content = body;
            (Some(json), Some(summary))
        }
        None => (None, None),
    };
    let research_write = match organize_run_id.as_deref() {
        Some(run) => Some(
            db.prepare_research_write(run, &citation_scope, None, &req.source_memory_ids)
                .await?,
        ),
        None => None,
    };
    let diagram_content = req.content.clone();
    // The marks are recorded in the create transaction itself, so a mark
    // refused at write time (its note archived or moved since the check above)
    // creates nothing: no page row, no page file.
    let result = wenlan_core::post_write::page_write_for(
        &db,
        wenlan_core::post_write::PageWrite::Create {
            page_id: None,
            req,
            agent: &agent,
            knowledge_path: page_root.as_deref(),
            page_min_cluster_size,
            page_match_threshold,
            citations_json,
            basis_marks: marks.clone(),
            basis_space_guard: (scope != wenlan_core::read_scope::ReadScope::Global)
                .then(|| scope.clone()),
            skip_protected_title_match: false,
            member_write: !private,
            research_write,
        },
        &citation_snapshots,
        &view.grant,
    )
    .await?;
    let persisted_page_id = result.attached_to.as_deref().unwrap_or(&result.id);
    let persisted_page = if private {
        db.get_page(persisted_page_id)
            .await?
            .ok_or_else(|| ServerError::Internal("Page disappeared after create".into()))?
    } else {
        db.get_shared_page_scoped(persisted_page_id, &scope)
            .await?
            .ok_or_else(|| {
                ServerError::Conflict("This title is unavailable in the Space.".into())
            })?
    };
    let persisted_space = persisted_page.space.clone();
    // Attribution is best effort: the page is already written, so a failure
    // here is logged and never fails the write.
    if let Some(session) = crate::session_routes::extract_session_ref(&headers) {
        if let Err(error) = db
            .stamp_page_history_session(
                persisted_page_id,
                write_started_at,
                &session,
                persisted_space.as_deref(),
            )
            .await
        {
            tracing::warn!(
                "[session] failed to stamp page {persisted_page_id} with {session}: {error}"
            );
        }
    }
    let attached_existing = result.attached_to.is_some();
    let resolved_existing = matches!(
        result.outcome,
        wenlan_core::post_write::WriteOutcome::Unchanged
    );
    let reused_existing = attached_existing || resolved_existing;
    // Marks went on the note this call created, inside its create
    // transaction. A create that attached to an existing note wrote nothing of
    // its own, so it marked nothing.
    let mut written_basis = Vec::new();
    let mut written_code_basis = Vec::new();
    let mut warnings = result.warnings;
    if !reused_existing {
        warnings.extend(wenlan_core::diagrams::diagram_warnings(&diagram_content));
        // A caller held to another Space is not told what this one holds.
        if private && scope.matches(persisted_space.as_deref()) {
            let (content, sources) = (&persisted_page.content, &persisted_page.source_memory_ids);
            warnings
                .extend(uncited_links_note(&db, content, sources, &citation_scope, false).await);
        }
        written_basis =
            crate::page_basis_routes::written_basis(&db, &view.grant, &scope, &result.id, private)
                .await?;
        if !prepared_code_basis.is_empty() {
            if let Err(error) = db
                .upsert_page_code_basis(&result.id, &prepared_code_basis, &agent)
                .await
            {
                tracing::warn!(
                    "[create_page] {} created; code basis not recorded: {error}",
                    result.id
                );
                warnings.push(format!("code_basis was not recorded: {error}"));
            }
        }
        if private {
            written_code_basis = db.list_page_code_basis(&result.id).await?;
        }
    } else if !prepared_code_basis.is_empty() {
        warnings.push(
            "code_basis was not recorded: this call resolved to an existing note and wrote \
             nothing of its own"
                .to_string(),
        );
    }
    let link_targets = if private {
        link_targets_from_sources(&view.grant, &db, &scope, &persisted_page).await?
    } else {
        Vec::new()
    };
    let next_step = if reused_existing {
        format!(
            "Read page {} before deciding whether its prose needs an update.",
            persisted_page.id
        )
    } else if link_targets.is_empty() {
        "Review the saved page.".to_string()
    } else {
        "If any link_targets fit, add them as [[links]] with write_page and this page's id."
            .to_string()
    };
    Ok(Json(CreatePageResponse {
        // A create that attached to an existing note wrote no prose of its own.
        citations: citations_summary.filter(|_| !reused_existing),
        code_basis: written_code_basis,
        basis: written_basis,
        id: result.id,
        attached_to: result.attached_to,
        warnings,
        space: persisted_space.clone(),
        space_source: Some(if reused_existing {
            WriteSpaceSource::Existing
        } else if persisted_space.is_some() {
            resolved.source
        } else {
            WriteSpaceSource::Uncategorized
        }),
        write_outcome: Some(if attached_existing {
            WriteOutcome::AttachedExisting
        } else if resolved_existing {
            WriteOutcome::ResolvedExisting
        } else {
            WriteOutcome::Created
        }),
        link_targets,
        next_step,
    }))
}

/// Map core draft errors onto the editor's wire contract.
///
/// The desktop editor (`app/ui/lib/tauri.ts` `parsePageDraftError`) parses a JSON
/// object with a `code` field out of the error text; the codes and messages
/// here mirror `app/e2e/tauriMock/runtime.ts`, the executable spec the UI is
/// tested against. Anything uncoded (validation, internal) falls through to
/// the plain `ServerError` mapping.
fn page_draft_error(err: wenlan_core::WenlanError) -> ServerError {
    match err {
        wenlan_core::WenlanError::PageDraftIdConflict(_) => ServerError::Structured {
            status: axum::http::StatusCode::CONFLICT,
            body: serde_json::json!({
                "code": "page_draft_id_conflict",
                "error": "Page draft id already belongs to another Page",
            }),
        },
        wenlan_core::WenlanError::NotFound(_) => draft_not_found(),
        other => ServerError::from(other),
    }
}

pub(crate) fn draft_not_found() -> ServerError {
    ServerError::Structured {
        status: axum::http::StatusCode::NOT_FOUND,
        body: serde_json::json!({
            "code": "page_draft_not_found",
            "error": "Page draft not found",
        }),
    }
}

/// Pass a draft-chain page echo through the caller's truth grant, the same
/// contract as `handle_get_page`: a page this caller may not see is not there,
/// and the structured draft 404 is the honest wire answer. Fresh drafts and
/// publishes are `Unevaluated` and pass in full; this bites only when a
/// publish replay echoes a page since classified unsupported.
async fn filter_draft_echo(
    db: &wenlan_core::db::MemoryDB,
    view: &crate::truth_guard::TruthView,
    page: wenlan_core::pages::Page,
) -> Result<wenlan_core::pages::Page, ServerError> {
    wenlan_core::truth_adapter::filter_page(db, &view.grant, Some(page))
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(draft_not_found)
}

/// Decide whether a publish title-conflict 409 may disclose the conflicting
/// page's identity, and if so, which identity. Page ids are reusable, so the
/// pair captured inside the publish transaction can be stale by the time the
/// handler runs. `MemoryDB::conflict_identity_snapshot` makes the row reload,
/// the truth verdict, and the title-fold recheck under one connection guard,
/// so no concurrent rename, delete, or id reuse can split the visibility
/// decision from the disclosed identity. Any failure degrades to omission —
/// the 409 itself is already established and never turns into a 500 here.
async fn visible_conflict_identity(
    db: &wenlan_core::db::MemoryDB,
    view: &crate::truth_guard::TruthView,
    existing_page_id: &str,
    wanted_key: &str,
    expected_scope: &str,
    shared_only: bool,
) -> Option<(String, String)> {
    match db
        .conflict_identity_snapshot(
            &view.grant,
            existing_page_id,
            wanted_key,
            expected_scope,
            shared_only,
        )
        .await
    {
        Ok(identity) => identity,
        Err(e) => {
            tracing::warn!(
                "[page] conflict identity check failed for {existing_page_id}; omitting: {e}"
            );
            None
        }
    }
}

fn draft_version_conflict(current_version: i64) -> ServerError {
    ServerError::Structured {
        status: axum::http::StatusCode::CONFLICT,
        body: serde_json::json!({
            "code": "draft_version_conflict",
            "error": "Page draft changed since it was loaded",
            "current_version": current_version,
        }),
    }
}

async fn draft_db(
    state: &Arc<RwLock<ServerState>>,
) -> Result<Arc<wenlan_core::db::MemoryDB>, ServerError> {
    let s = state.read().await;
    s.db.clone().ok_or(ServerError::DbNotInitialized)
}

async fn draft_response(
    db: &wenlan_core::db::MemoryDB,
    page: wenlan_core::pages::Page,
) -> Result<PageDraftResponse, ServerError> {
    Ok(PageDraftResponse {
        folder_path: db.page_initial_folder_path(&page.id).await?,
        page,
        projection_status: None,
        storage_path: None,
        projection_error: None,
    })
}

/// Move only an authorized, visible active note. Scope/truth checks precede disk lookup.
pub async fn handle_move_page(
    State(state): State<SharedState>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    headers: HeaderMap,
    view: crate::truth_guard::TruthView,
    Path(id): Path<String>,
    Json(mut req): Json<MovePageRequest>,
) -> Result<PageResponse<MovePageResponse, MemberMove>, ServerError> {
    let private = crate::team_actor::can_read_private_memories(&headers);
    let _rules =
        crate::skill_grow::RulesPageWrite::begin(&state, private.then_some(id.as_str())).await;
    let (db, root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    let member_write = if private {
        None
    } else {
        Some(db.lock_space_writes_owned().await)
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let page = if private {
        db.get_page_scoped(&id, &scope).await?
    } else {
        db.get_shared_page_scoped(&id, &scope).await?
    };
    let page = wenlan_core::truth_adapter::filter_page(&db, &view.grant, page)
        .await?
        .filter(wenlan_core::pages::is_active_file_page)
        .ok_or_else(|| ServerError::NotFound("page not found".into()))?;
    let root = root
        .ok_or_else(|| ServerError::ValidationError("Wiki projection is not configured".into()))?;
    // A team member names paths as they see them, inside their Space's own
    // folder only.
    let member_view = if private {
        None
    } else {
        Some(crate::member_folders::required_view(&db, &root, header_space.as_deref()).await?)
    };
    if let Some(member_view) = &member_view {
        let current = {
            let db = db.clone();
            let root = root.clone();
            let id = id.clone();
            tokio::task::spawn_blocking(move || {
                wenlan_core::export::knowledge::KnowledgeWriter::new(root, &db)
                    .live_page_filenames(&[&id])
                    .remove(&id)
            })
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?
        }
        .ok_or_else(|| ServerError::NotFound("page file not found".into()))?;
        req.expected_storage_path =
            member_view.file_path(&id, &req.expected_storage_path, &current)?;
        req.folder_path = member_view.folder_path(&req.folder_path)?;
    }
    wenlan_core::export::knowledge::remember_rules_folder_pages(&db, &root).await?;
    let projection_write = db.begin_page_projection_write();
    if !private {
        member_page_in_pinned_space(&db, &id, header_space.as_deref()).await?;
    }
    let storage_path = tokio::task::spawn_blocking(move || {
        // The blocking mutation may outlive cancellation of the request future.
        let _projection_write = projection_write;
        let _member_write = member_write;
        wenlan_core::export::knowledge::move_projected_page(
            &root,
            &page.id,
            &req.expected_storage_path,
            &req.folder_path,
            &req.operation_id,
        )
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    if let Some(view) = member_view {
        let space_path = view
            .page_location(&id, &storage_path)
            .ok_or_else(|| ServerError::Internal("page moved outside the Space".into()))?;
        return Ok(PageResponse::Member(MemberMove { space_path }));
    }
    Ok(PageResponse::Local(MovePageResponse { storage_path }))
}

/// 404 unless page or draft `id` is filed in `pinned`, the Space the team
/// gate checked for the member acting.
async fn member_page_in_pinned_space(
    db: &wenlan_core::db::MemoryDB,
    id: &str,
    pinned: Option<&str>,
) -> Result<(), ServerError> {
    let scope = wenlan_core::read_scope::ReadScope::Space(
        crate::team_actor::required_space(pinned)?.into(),
    );
    if db
        .member_can_access_page(id, &scope, wenlan_core::db::MemberPageTarget::Published)
        .await?
    {
        Ok(())
    } else {
        Err(ServerError::NotFound("page not found".into()))
    }
}

/// The Space a team member's write must still find its page in.
pub(crate) fn member_space_guard(
    member: bool,
    pinned: Option<&str>,
) -> Option<wenlan_core::read_scope::ReadScope> {
    member.then(|| match pinned {
        Some(space) => wenlan_core::read_scope::ReadScope::Space(space.to_string()),
        None => wenlan_core::read_scope::ReadScope::Uncategorized,
    })
}

/// POST /api/pages/drafts
///
/// First durable snapshot of a human-authored Page draft. An omitted `space`
/// key inherits the `X-Wenlan-Space` header; an explicit `null` clears it.
pub async fn handle_create_page_draft(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    crate::team_actor::TeamActor(actor): crate::team_actor::TeamActor,
    view: crate::truth_guard::TruthView,
    Json(req): Json<CreatePageDraftRequest>,
) -> Result<PageResponse<PageDraftResponse, MemberDraft>, ServerError> {
    let db = draft_db(&state).await?;
    view.require_pages(&db, std::slice::from_ref(&req.draft_id))
        .await?;
    // A team member's draft goes only in the Space the team gate checked.
    let space = if actor.is_some() {
        if header_space.is_none() || (req.space_was_provided() && req.space != header_space) {
            return Err(ServerError::NotFound("no such Space".to_string()));
        }
        header_space
    } else if req.space_was_provided() {
        req.space.clone()
    } else {
        header_space
    };
    let mut folder = req.folder_path.unwrap_or_default();
    if actor.is_some() && !folder.is_empty() {
        let root = {
            state
                .read()
                .await
                .lint_config
                .page_root()
                .map(std::path::Path::to_path_buf)
        };
        let root = root.ok_or_else(crate::member_folders::unavailable)?;
        folder = crate::member_folders::required_view(&db, &root, space.as_deref())
            .await?
            .folder_path(&folder)?;
    }
    let page = db
        .create_registered_page_draft(
            &req.draft_id,
            &req.title,
            &req.content,
            space.as_deref(),
            &folder,
            actor.as_ref().map(|member| member.id.as_str()),
        )
        .await
        .map_err(page_draft_error)?;
    // A repeated create answers with the draft as it is now, which the owner
    // may since have moved: a member sees it only while it is still in the
    // Space the team gate checked.
    if let Some(member) = &actor {
        let scope = wenlan_core::read_scope::ReadScope::Space(space.ok_or_else(draft_not_found)?);
        if !db
            .member_can_access_page(
                &page.id,
                &scope,
                wenlan_core::db::MemberPageTarget::OwnedDraft(&member.id),
            )
            .await?
        {
            return Err(draft_not_found());
        }
    }
    let page = filter_draft_echo(&db, &view, page).await?;
    if actor.is_some() {
        return Ok(PageResponse::Member(member_view::draft(page)));
    }
    Ok(PageResponse::Local(draft_response(&db, page).await?))
}

/// PUT /api/pages/drafts/{id}
pub async fn handle_update_page_draft(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    crate::team_actor::TeamActor(actor): crate::team_actor::TeamActor,
    view: crate::truth_guard::TruthView,
    Path(id): Path<String>,
    Json(req): Json<UpdatePageDraftRequest>,
) -> Result<PageResponse<PageDraftResponse, MemberDraft>, ServerError> {
    let db = draft_db(&state).await?;
    if actor.is_some() && (header_space.is_none() || req.space != header_space) {
        return Err(draft_not_found());
    }
    match db
        .update_registered_page_draft(
            &id,
            req.expected_version,
            &req.title,
            &req.content,
            req.space.as_deref(),
            actor.as_ref().map(|member| member.id.as_str()),
        )
        .await
        .map_err(page_draft_error)?
    {
        wenlan_core::pages::PageDraftUpdateOutcome::Updated(page) => {
            let page = filter_draft_echo(&db, &view, page).await?;
            if actor.is_some() {
                return Ok(PageResponse::Member(member_view::draft(page)));
            }
            Ok(PageResponse::Local(draft_response(&db, page).await?))
        }
        wenlan_core::pages::PageDraftUpdateOutcome::VersionConflict { current_version } => {
            Err(draft_version_conflict(current_version))
        }
    }
}

/// POST /api/pages/drafts/{id}/publish
pub async fn handle_publish_page_draft(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    crate::team_actor::TeamActor(actor): crate::team_actor::TeamActor,
    view: crate::truth_guard::TruthView,
    Path(id): Path<String>,
    Json(req): Json<PageDraftVersionRequest>,
) -> Result<PageResponse<PageDraftResponse, MemberDraft>, ServerError> {
    let private = crate::team_actor::can_read_private_memories(&headers);
    let mut rules =
        crate::skill_grow::RulesPageWrite::begin(&state, private.then_some(id.as_str())).await;
    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    // Resolve response intent before the DB commit; projection failures below remain pending.
    // A team member publishes only in the Space the team gate checked, and
    // the page is recorded as theirs (shared as theirs, like a desktop
    // member's).
    let (edited_by, member_id) = if private {
        ("publish".to_string(), None)
    } else {
        let member = actor.as_ref().ok_or_else(draft_not_found)?;
        header_space.as_deref().ok_or_else(draft_not_found)?;
        (member.edited_by(), Some(member.id.as_str()))
    };
    let _member_space_write = if private {
        None
    } else {
        Some(db.lock_space_writes().await)
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    if !private && !matches!(scope, wenlan_core::read_scope::ReadScope::Space(_)) {
        return Err(draft_not_found());
    }
    let folder_path = db.page_initial_folder_path(&id).await?;
    let member_folder = match (private, page_root.as_deref()) {
        (false, Some(root)) => {
            let view =
                crate::member_folders::required_view(&db, root, header_space.as_deref()).await?;
            let folder = if folder_path.is_empty() {
                view.folder_path(&view.space)?
            } else {
                view.check_stored_folder(&folder_path)?;
                folder_path.clone()
            };
            Some((folder, view.folder))
        }
        (false, None) if !folder_path.is_empty() => {
            return Err(crate::member_folders::unavailable());
        }
        _ => None,
    };
    let page = match db
        .publish_page_draft_scoped(&id, req.expected_version, &edited_by, &scope, member_id)
        .await
        .map_err(page_draft_error)?
    {
        wenlan_core::pages::PageDraftPublishOutcome::Published(page) => page,
        wenlan_core::pages::PageDraftPublishOutcome::VersionConflict { current_version } => {
            return Err(draft_version_conflict(current_version))
        }
        wenlan_core::pages::PageDraftPublishOutcome::TitleConflict {
            existing_page_id,
            existing_page_title,
            scope,
        } => {
            let disclosed = visible_conflict_identity(
                &db,
                &view,
                &existing_page_id,
                &wenlan_core::db::MemoryDB::page_title_key(&existing_page_title),
                &scope,
                !private,
            )
            .await;
            if !private {
                return Err(ServerError::MemberProblem {
                    status: axum::http::StatusCode::CONFLICT,
                    body: crate::member_view::MemberProblem::title_conflict(disclosed),
                });
            }
            let mut body = serde_json::json!({
                "code": "page_title_conflict",
                "error": "A Page with this title already exists",
            });
            if let Some((current_id, current_title)) = disclosed {
                body["existing_page_id"] = current_id.into();
                body["existing_page_title"] = current_title.into();
            }
            return Err(ServerError::Structured {
                status: axum::http::StatusCode::CONFLICT,
                body,
            });
        }
    };
    let page = filter_draft_echo(&db, &view, page).await?;
    rules.page(&page.id);
    let mut response = PageDraftResponse {
        page,
        folder_path,
        projection_status: None,
        storage_path: None,
        projection_error: None,
    };
    response.projection_status = Some(PageProjectionStatus::NotConfigured);
    if let Some(page_root) = page_root.as_ref() {
        let projection =
            wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(page_root.clone(), &db);
        let written = match &member_folder {
            Some((folder, space_root)) => {
                projection
                    .write_page_gated_in_folder(&db, &response.page, folder, space_root)
                    .await
            }
            None => projection.write_page_gated(&db, &response.page).await,
        };
        match written {
            Ok(Some(path)) => {
                response.projection_status = Some(PageProjectionStatus::Synced);
                response.storage_path = std::path::Path::new(&path)
                    .strip_prefix(page_root)
                    .ok()
                    .map(|relative| {
                        relative
                            .components()
                            .map(|c| c.as_os_str().to_string_lossy())
                            .collect::<Vec<_>>()
                            .join("/")
                    });
            }
            Ok(None) => response.projection_status = Some(PageProjectionStatus::Hidden),
            Err(error) => {
                tracing::warn!(
                    "draft {} published with pending projection: {error}",
                    response.page.id
                );
                response.projection_status = Some(PageProjectionStatus::Pending);
                response.projection_error = Some(error.to_string());
            }
        }
    }
    if !private {
        let mut draft = member_view::draft(response.page);
        draft.projection_status = response.projection_status;
        if let (Some(root), Some(path)) = (page_root.as_deref(), response.storage_path.as_deref()) {
            if let Some(view) =
                crate::member_folders::view(&db, root, true, header_space.as_deref()).await
            {
                draft.space_path = view.page_location(&id, path);
            }
        }
        return Ok(PageResponse::Member(draft));
    }
    Ok(PageResponse::Local(response))
}

/// DELETE /api/pages/drafts/{id}
///
/// Drafts are never projected to md, so unlike `handle_delete_page` there is
/// no projection cleanup here.
pub async fn handle_discard_page_draft(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(id): Path<String>,
    Json(req): Json<PageDraftVersionRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let db = draft_db(&state).await?;
    match db
        .delete_page_draft(&id, req.expected_version)
        .await
        .map_err(page_draft_error)?
    {
        wenlan_core::pages::PageDraftDeleteOutcome::Deleted => {
            Ok(Json(serde_json::json!({"status": "deleted"})))
        }
        wenlan_core::pages::PageDraftDeleteOutcome::VersionConflict { current_version } => {
            Err(draft_version_conflict(current_version))
        }
    }
}

fn normalize_page_write_target(
    space: &WriteSpaceTarget,
    workspace: Option<&str>,
) -> Result<WriteSpaceTarget, ServerError> {
    let workspace = workspace.map(str::trim).filter(|value| !value.is_empty());
    match (space, workspace) {
        (WriteSpaceTarget::Inherit, Some(workspace)) => {
            Ok(WriteSpaceTarget::Named(workspace.to_string()))
        }
        (WriteSpaceTarget::Named(space), Some(workspace)) if space == workspace => {
            Ok(WriteSpaceTarget::Named(space.clone()))
        }
        (WriteSpaceTarget::Named(space), Some(workspace)) => Err(ServerError::ValidationError(
            format!("page space aliases conflict: space='{space}' and workspace='{workspace}'"),
        )),
        (WriteSpaceTarget::Uncategorized, Some(workspace)) => {
            Err(ServerError::ValidationError(format!(
                "page space aliases conflict: explicit Uncategorized and workspace='{workspace}'"
            )))
        }
        (target, None) => Ok(target.clone()),
    }
}

/// POST /api/pages/export
pub async fn handle_export_pages(
    view: crate::truth_guard::TruthView,
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Json(req): Json<ExportPagesRequest>,
) -> Result<Json<wenlan_types::ExportStats>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    // Export must stay stub-free: `kind='entity'` dual-write shadow pages carry
    // no content and are not meant to leave the daemon. The fenced
    // `list_pages_scoped` excludes them in SQL *before* LIMIT, so a burst of
    // fresh stubs can never crowd real pages out of a bounded window (the
    // browse surfaces read the `_browse` twin instead).
    //
    // Windows differ by format: the Obsidian export keeps the historical
    // 1000-row window, while the OKF bundle reads every active page in one
    // query. The OKF writer deletes marker-listed files it does not plan
    // this run, so a windowed read would delete older pages' files on
    // re-export; and OFFSET paging over `last_modified DESC` could skip a
    // page modified mid-export, with the same destructive result.
    const OBSIDIAN_EXPORT_WINDOW: i64 = 1000;
    let is_okf = matches!(req.format, Some(ExportFormat::Okf));
    let read_window = if is_okf {
        i64::MAX
    } else {
        OBSIDIAN_EXPORT_WINDOW.saturating_add(db.stopped_page_count(&view.grant).await? as i64)
    };
    // While a truth cutover is `preparing`, `page_write_permit` declines every
    // page. The OKF writer would then plan nothing and delete every page file
    // of a previous bundle as stale, so the OKF branch refuses instead. The
    // fence is read before the page read and again after the permit loop, and
    // any change of epoch in between also refuses.
    let okf_fence_before = if is_okf {
        Some(db.cutover_fence().await?)
    } else {
        None
    };
    let pages = db
        .list_pages_scoped("active", read_window, 0, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    // A write, not a read: this puts page prose into a vault the caller names,
    // and whoever opens that vault later declared no contract and made no
    // gesture -- so the write has to satisfy the automatic reader, which is
    // what `page_write_permit` asks. The projection writer takes its permit
    // through `write_page_gated`; this exporter has no such twin, so the permit
    // is taken here. A declined page is skipped rather than failing the export:
    // refusing to export an unsupported page is the contract working.
    let pages =
        wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, pages, |p| &p.id).await?;
    let mut exportable = Vec::with_capacity(pages.len());
    let mut declined = 0usize;
    for page in pages.into_iter().take(if is_okf {
        usize::MAX
    } else {
        OBSIDIAN_EXPORT_WINDOW as usize
    }) {
        if wenlan_core::truth_adapter::page_write_permit(&db, &page.id)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?
            .is_some()
        {
            exportable.push(page);
        } else {
            declined += 1;
        }
    }
    if declined > 0 {
        tracing::info!("[export] skipped {declined} page(s) the automatic reader may not see");
    }
    // Pure-OKF bundle twin of the Obsidian export below: same pages, same
    // permit filter, different writer. The obsidian branch underneath is
    // untouched so absent/`obsidian` keeps today's behavior byte for byte.
    if let Some(fence_before) = okf_fence_before {
        let fence_after = db.cutover_fence().await?;
        if fence_before.phase == wenlan_core::db::CutoverPhase::Preparing
            || fence_after != fence_before
        {
            return Err(wenlan_core::WenlanError::Conflict(
                "a truth cutover is in progress; retry the okf export after it finishes"
                    .to_string(),
            )
            .into());
        }
        let raw = match req.vault_path {
            Some(path) if !path.trim().is_empty() => path,
            _ => {
                return Err(wenlan_core::WenlanError::Validation(
                    "okf export requires an absolute vault_path (got none)".to_string(),
                )
                .into());
            }
        };
        let expanded = if let Some(rest) = raw.strip_prefix("~/") {
            match dirs::home_dir() {
                Some(home) if !home.as_os_str().is_empty() => {
                    format!("{}/{rest}", home.display())
                }
                _ => {
                    return Err(wenlan_core::WenlanError::Validation(
                        "okf export cannot expand ~/ without a home directory; pass an absolute vault_path"
                            .to_string(),
                    )
                    .into());
                }
            }
        } else {
            raw
        };
        if !std::path::Path::new(&expanded).is_absolute() {
            return Err(wenlan_core::WenlanError::Validation(format!(
                "okf export requires an absolute vault_path (got relative path {expanded:?})"
            ))
            .into());
        }
        // An imported concept's body still links in its ORIGINAL bundle's
        // terms (`/concepts/b.md`). The exporter resolves those to wherever
        // the bundle puts that concept's page now; without this map the link
        // would be written out pointing at a path the bundle does not carry.
        let concept_paths = wenlan_core::export::okf::concept_path_map(
            &db.okf_concept_paths()
                .await
                .map_err(|e| ServerError::Internal(e.to_string()))?,
        );
        // Each page's code bases ride along as `repo://` sources.
        let code_bases = db
            .code_basis_locators_by_page()
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
        let mut stats = wenlan_core::export::okf::export_okf_with_concept_paths(
            &exportable,
            std::path::Path::new(&expanded),
            &concept_paths,
            &code_bases,
        )?;
        // `export_okf` never sets `skipped`: pages the automatic reader may
        // not see are reported here, OKF-branch only. The Obsidian response
        // below is unchanged.
        stats.skipped = declined;
        return Ok(Json(stats));
    }
    let vault_path = req
        .vault_path
        .unwrap_or_else(|| "~/obsidian-vault/Wenlan/pages".to_string());
    let expanded = if let Some(rest) = vault_path.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{}/{}", home, rest)
    } else {
        vault_path
    };
    let exporter =
        wenlan_core::export::obsidian::ObsidianExporter::new(std::path::PathBuf::from(expanded));
    let stats = exporter
        .export_all(&exportable)
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(stats))
}

/// POST /api/pages/{id}/export
pub async fn handle_export_page(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Path(page_id): Path<String>,
    Json(req): Json<wenlan_types::requests::ExportPageRequest>,
) -> Result<Json<wenlan_types::responses::ExportPageResponse>, ServerError> {
    // Clone Arc out of the guard so we don't hold the RwLock read guard
    // across the DB await. (AGENTS.md "Repository invariants": never hold
    // tokio::sync::RwLock guards across .await.)
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };

    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    // Export must stay stub-free (see handle_export_pages). The fenced
    // `get_page_scoped` resolves a `kind='entity'` shadow id as absent, so a
    // stub 404s here just as it did before the Q1 lift.
    let page = db
        .get_page_scoped(&page_id, &scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(|| ServerError::NotFound("page not found".to_string()))?;

    // Same permit as the bulk export, and for the same reason: the vault this
    // writes into is read later by someone who declared no contract. A page the
    // automatic reader may not see is not there for that reader, so the route's
    // existing not-found answer is the honest one.
    if wenlan_core::truth_adapter::page_write_permit(&db, &page.id)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .is_none()
    {
        return Err(ServerError::NotFound("page not found".to_string()));
    }

    let expanded = if let Some(rest) = req.vault_path.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{}/{}", home, rest)
    } else {
        req.vault_path
    };

    let exporter =
        wenlan_core::export::obsidian::ObsidianExporter::new(std::path::PathBuf::from(expanded));
    let result = exporter.export(&page)?;

    Ok(Json(wenlan_types::responses::ExportPageResponse {
        path: result.path,
    }))
}

/// Explicit title edit shared by the desktop app and local agent clients.
/// Scope is rechecked by the core capability, and the page's file is written
/// only with the automatic-reader permit; no content-refresh or delete/recreate path is involved.
pub async fn handle_rename_page(
    view: crate::truth_guard::TruthView,
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Path(id): Path<String>,
    Json(req): Json<wenlan_types::requests::RenamePageRequest>,
) -> Result<
    PageResponse<
        wenlan_types::responses::RenamePageResponse,
        wenlan_types::responses::MemberRenamePageResponse,
    >,
    ServerError,
> {
    let private = crate::team_actor::can_read_private_memories(&headers);
    let _rules =
        crate::skill_grow::RulesPageWrite::begin(&state, private.then_some(id.as_str())).await;
    let (db, page_root) = {
        let state = state.read().await;
        (
            state.db.clone().ok_or(ServerError::DbNotInitialized)?,
            state
                .lint_config
                .page_root()
                .map(std::path::Path::to_path_buf),
        )
    };
    if view.grant.is_tool() {
        let ids = db.rename_link_source_ids(&id).await?;
        view.require_pages(&db, &ids).await?;
    }
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    Ok(PageResponse::for_caller(
        wenlan_core::post_write::rename_page_for(
            &db,
            &id,
            &req.title,
            req.expected_version,
            &scope,
            page_root.as_deref(),
            !private,
        )
        .await?,
        private,
    ))
}

/// POST /api/memory/{id}/update-page
/// GET /api/pages/{id}/links
///
/// Returns the wikilink graph centered on a page: outbound (labels parsed
/// out of this page's body, with resolved target_page_id when matched) and
/// inbound (every active page whose body links to this title). Used by
/// `/pages` to surface "3 inbound, 2 broken" without the caller having to
/// fetch + parse the full body.
pub async fn handle_get_page_links(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Path(id): Path<String>,
) -> Result<Json<wenlan_types::responses::PageLinksResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    // The whole graph hangs off page `id`: outbound labels are text lifted out
    // of ITS body, and inbound rows exist only because they point at it. A
    // caller who may not see the page in full gets neither -- which is what
    // this route's `NamedPage` marker shape is for. Empty rather than 404,
    // matching the answer an absent page already gets here.
    let named_visible = !wenlan_core::truth_adapter::filter_page_refs(
        &db,
        &view.grant,
        vec![id.clone()],
        |page_id| page_id.as_str(),
    )
    .await?
    .is_empty();
    if !named_visible {
        return Ok(Json(wenlan_types::responses::PageLinksResponse {
            outbound: Vec::new(),
            inbound: Vec::new(),
        }));
    }
    let outbound_raw = db.get_page_outbound_links_scoped(&id, &scope).await?;
    let inbound_raw = db.get_page_inbound_links_scoped(&id, &scope).await?;
    // An inbound row names ANOTHER page and carries the label it links with; a
    // grant for `id` does not cover page B's title in A's links.
    let inbound_raw =
        wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, inbound_raw, |row| {
            row.0.as_str()
        })
        .await?;
    // Outbound rows are this page's own link text, so they stay -- but a
    // resolved target names another page. A target the caller may not see reads
    // as unresolved, the same answer a dangling link already gets, rather than
    // disclosing that the page exists.
    let resolved_targets: Vec<String> = outbound_raw
        .iter()
        .filter_map(|l| l.target_page_id.clone())
        .collect();
    let visible_targets: std::collections::HashSet<String> =
        wenlan_core::truth_adapter::filter_page_refs(
            &db,
            &view.grant,
            resolved_targets,
            |target| target.as_str(),
        )
        .await?
        .into_iter()
        .collect();
    let outbound = outbound_raw
        .into_iter()
        .map(|l| {
            let target_page_id = l
                .target_page_id
                .filter(|target_id| visible_targets.contains(target_id));
            wenlan_types::responses::PageLinkOutbound {
                label: l.label,
                target_title: if target_page_id.is_some() {
                    l.target_title
                } else {
                    None
                },
                target_page_id,
            }
        })
        .collect();
    let source_ids: Vec<String> = inbound_raw.iter().map(|(src, _)| src.clone()).collect();
    let source_titles = db.page_titles_by_id(&source_ids, &scope).await?;
    let inbound = inbound_raw
        .into_iter()
        .map(|(src, label)| wenlan_types::responses::PageLinkInbound {
            source_title: source_titles.get(&src).cloned(),
            source_page_id: src,
            label,
        })
        .collect();
    Ok(Json(wenlan_types::responses::PageLinksResponse {
        outbound,
        inbound,
    }))
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct OrphanLinksQuery {
    /// Minimum number of distinct source pages reaching for the same label.
    /// Default 2 — single-source orphans are usually typos, not emergence
    /// signal.
    #[serde(default)]
    pub min_count: Option<i64>,
}

/// GET /api/pages/orphan-links
///
/// Group every unresolved wikilink label across the graph by hit count. A
/// label reached for by N independent pages is a topic-discovery signal:
/// emergence can prioritize building a page on it. Capped at 100 rows;
/// callers needing more should raise min_count and re-issue.
pub async fn handle_list_orphan_links(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    axum::extract::Query(q): axum::extract::Query<OrphanLinksQuery>,
) -> Result<Json<wenlan_types::responses::OrphanLinksResponse>, ServerError> {
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let min_count = q.min_count.unwrap_or(2).max(1);
    // The page an orphan label leaks is the SOURCE, not the target it fails to
    // resolve to: the label is `[[wikilink]]` text lifted out of some page's
    // body, so a caller who may not read that body may not read the text either.
    // Label prose has no entry form, hence `filter_page_refs` -- `Full` or gone.
    //
    // Filtering has to happen on ROWS, which is why this reads the row query
    // rather than the aggregate it replaced: `list_orphan_link_labels_scoped`
    // does the grouping, the `HAVING n >= ?` threshold and the `LIMIT 100`
    // inside SQL, so post-filtering its output would report counts and a
    // truncation point computed over pages this caller cannot see.
    // `fold_orphan_labels` is that same aggregate, applied to what survives.
    let rows = db
        .list_orphan_link_rows_scoped(&scope)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    let rows = wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, rows, |row| {
        row.source_page_id.as_str()
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))?;
    let orphan_labels = wenlan_core::db::MemoryDB::fold_orphan_labels(rows, min_count)
        .into_iter()
        .map(|(label, count)| wenlan_types::responses::OrphanLink { label, count })
        .collect();
    Ok(Json(wenlan_types::responses::OrphanLinksResponse {
        min_count: min_count as usize,
        orphan_labels,
    }))
}

/// POST /api/memory/{id}/update-page
///
/// Manual edit from the app. Goes through the one page-write gate, so a hand
/// edit is treated like every other write: version CAS, changelog entry, and
/// history row. Successful saves also repair Markdown from the latest DB row;
/// projection failures never turn a committed save into a failed write.
///
/// `expected_version` is optional. Sending it makes the edit a precondition
/// (refused outright if the page moved); omitting it guards on the version the
/// server itself loaded, so the write still cannot clobber an interleaved one.
pub async fn handle_update_page(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    crate::team_actor::TeamActor(actor): crate::team_actor::TeamActor,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(wire): Json<wenlan_types::requests::ManualPageEditRequest>,
) -> Result<
    PageResponse<wenlan_types::responses::ManualPageWriteResponse, MemberManualWrite>,
    ServerError,
> {
    tokio::spawn(Box::pin(update_page(
        state,
        header_space,
        actor,
        id,
        headers,
        wire,
    )))
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
}

async fn update_page(
    state: Arc<RwLock<ServerState>>,
    header_space: Option<String>,
    actor: Option<crate::team_actor::ActingMember>,
    id: String,
    headers: HeaderMap,
    wire: wenlan_types::requests::ManualPageEditRequest,
) -> Result<
    PageResponse<wenlan_types::responses::ManualPageWriteResponse, MemberManualWrite>,
    ServerError,
> {
    let private = actor.is_none();
    let wenlan_types::requests::ManualPageEditRequest {
        edit: req,
        minor,
        confirm_basis,
        restored_from,
    } = wire;
    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    // Preserve the route's 404 shape, but do not copy sources from this
    // advisory read. PageWrite derives them again from the exact generation
    // its CAS updates, so a source attached in between cannot be deleted.
    let before = db
        .get_page(&id)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .ok_or_else(|| ServerError::NotFound(format!("page {id} not found")))?;
    // A team member through the team server: only a page of the Space the
    // team gate checked, recorded as that member's hand edit (the writer a
    // desktop member's edit has when it syncs). Everything else is the same.
    let edited_by = match &actor {
        Some(member) => {
            member_page_in_pinned_space(&db, &id, header_space.as_deref()).await?;
            member.edited_by()
        }
        None => "manual_edit".to_string(),
    };
    if let Some(version) = restored_from {
        // A member puts back the text their page history shows them: only this
        // Space's versions, without the private source markers.
        let texts = match member_space_guard(!private, header_space.as_deref()) {
            Some(scope) => {
                let shown = wenlan_core::page_history::HISTORY_SCAN;
                db.list_shared_page_history(&id, &scope, shown).await?
            }
            None => db.list_page_history(&id, before.version.max(1)).await?,
        };
        if !texts
            .iter()
            .any(|row| row.version == version && row.content == req.content)
        {
            return Err(ServerError::ValidationError(format!(
                "this is not the text of version {version}"
            )));
        }
    }
    // The body this edit was made on, when the write is fenced on it: only
    // then can a heading whose words changed be read as renamed.
    let edited_from = (req.expected_version == Some(before.version)).then_some(before.content);
    let edited_to = req.content.clone();

    // Use captured server state, never global config (which would point an
    // isolated handler at the user's vault). Core commits DB + receipt first.
    // `minor` rides on the version's history row. `confirm_basis` (R11) is
    // confirmed in this save's own transaction and only if the basis is still
    // at that version, so a save made any other way never confirms. A person's
    // save marks nothing: marks are an agent's statement of what it read.
    // Boxed: unboxed, this nests deep enough to overflow a 2 MB worker stack.
    let write = Box::pin(wenlan_core::post_write::page_write(
        &db,
        wenlan_core::post_write::PageWrite::UpdatePreservingSources {
            page_id: &id,
            req: wenlan_types::requests::UpdatePageRequest {
                content: req.content,
                source_memory_ids: vec![],
                expected_version: req.expected_version,
                caller_id: req.caller_id,
                operation_id: req.operation_id,
            },
            edited_by: &edited_by,
            knowledge_path: page_root.as_deref(),
            basis: wenlan_core::db::BasisWrite {
                preserve_source_links: false,
                research_write: None,
                citation_snapshots: Vec::new(),
                steep_sources: None,
                left_out: Vec::new(),
                minor: minor.unwrap_or(false),
                actor: "human".to_string(),
                marks: Vec::new(),
                confirm: confirm_basis.map(|c| (c.basis_page_id, c.version)),
                confirm_snapshot: Vec::new(),
                card_marks: Vec::new(),
                code_basis: Vec::new(),
                // A member's save lands only while the page is still in the
                // Space the team gate checked, checked again in the write's
                // own transaction: a move in between is not seen above. A
                // caller held to one Space restores only a page in it, and
                // (as in restore-version) without the links it had elsewhere.
                space_guard: match member_space_guard(!private, header_space.as_deref()) {
                    None if restored_from.is_some() && header_space.is_some() => Some(
                        crate::read_scope::effective_read_scope(&db, None, header_space.as_deref())
                            .await?,
                    ),
                    guard => guard,
                },
                member_write: !private,
                member_projected_body: !private,
                person_asked: None,
                restored_from,
                decision: None,
                follows: false,
                person_fix: false,
                summary: None,
            },
        },
    ));
    let ((result, rule_edit), sources_put_back) = fix::source::restore(
        &db,
        &id,
        restored_from,
        &headers,
        private && header_space.is_none(),
        page_root.as_deref(),
        async {
            let _rules = crate::skill_grow::RulesPageWrite::begin(&state, Some(&id)).await;
            let rule_edit = if private {
                crate::skill_grow::page_rules::PageEdit::begin(
                    &db,
                    page_root.as_deref(),
                    &id,
                    &headers,
                )
                .await?
            } else {
                None
            };

            let result = write.await?;
            Ok((result.outcome, (result, rule_edit)))
        },
    )
    .await?;

    // A refused write is a conflict, not a success — reporting ok:true would
    // tell the editor its text was saved when the page still holds somebody
    // else's. But "nothing changed" is not a conflict, and this route sends the
    // page's own sources back, so saving a page without editing it lands on the
    // no-change path. Branching on `wrote` alone answered that routine save with
    // "somebody else edited this," which is both wrong and unactionable.
    use wenlan_core::post_write::WriteOutcome;
    let mut skipped_tools = Vec::new();
    if result.outcome == WriteOutcome::Wrote {
        if let Some(rule_edit) = rule_edit {
            skipped_tools = rule_edit
                .finish(&db, page_root.as_deref(), &id, &headers)
                .await?;
        }
        if let Some(before) = edited_from.as_deref() {
            // Links to a renamed heading follow it, so `[[Page#heading]]`
            // still opens that section, here and in Obsidian.
            let scope =
                crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
            wenlan_core::post_write::update_links_to_renamed_headings_for(
                &db,
                &id,
                before,
                &edited_to,
                &scope,
                page_root.as_deref(),
                !private,
            )
            .await;
        }
    }
    match result.outcome {
        WriteOutcome::Wrote | WriteOutcome::Unchanged => {
            use wenlan_types::responses::{ManualPageWriteResponse, PageProjectionStatus};
            let (projection_status, projection_error) = match page_root {
                Some(root) => {
                    let projected =
                        wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root, &db);
                    match db.get_page(&id).await {
                        Ok(Some(page)) => {
                            match projected.write_page_gated(&db, &page).await {
                                Ok(Some(_)) => (PageProjectionStatus::Synced, None),
                                Ok(None) => (PageProjectionStatus::Hidden, None),
                                Err(error) => {
                                    tracing::warn!("[update_page] DB saved; projection pending for {id}: {error}");
                                    (PageProjectionStatus::Pending, Some(error.to_string()))
                                }
                            }
                        }
                        _ => (
                            PageProjectionStatus::Pending,
                            Some("saved page could not be loaded for projection".into()),
                        ),
                    }
                }
                None => (PageProjectionStatus::NotConfigured, None),
            };
            Ok(PageResponse::for_caller(
                ManualPageWriteResponse {
                    sources_put_back,
                    basis_confirm: result.basis_confirm,
                    ok: true,
                    projection_status,
                    projection_error,
                    skipped_tools,
                },
                private,
            ))
        }
        // The gate's warning says which version the page moved to.
        WriteOutcome::Refused => Err(ServerError::Conflict(match result.warnings.first() {
            Some(moved) => {
                format!("page {id} changed while this edit was open ({moved}); reload and reapply")
            }
            None => format!("page {id} changed while this edit was open; reload and reapply"),
        })),
        WriteOutcome::Contended => Err(ServerError::Conflict(format!(
            "page {id} is being written too fast to edit safely; try again"
        ))),
        // Unreachable: gating is for machine writers, and this route is
        // `manual_edit`. Answered honestly rather than folded into a catch-all.
        WriteOutcome::Gated => Err(ServerError::Conflict(format!(
            "edit to page {id} was staged for review instead of applied"
        ))),
    }
}

/// PUT /api/pages/{id}
///
/// Agent-side refresh of a page from its current sources. Replaces content,
/// source list, optional summary; clears the `stale_reason` it saw so the refinery's
/// re-distill skips on its next tick (CAS pattern — see refinery
/// `re_distill_stale_pages`). Distinct from POST `/api/memory/{id}/update-page`
/// (manual edit, flips `user_edited`, preserves sources).
///
/// Commit through the canonical CAS gate before projecting. A rejected
/// candidate never reaches the vault, so a failed gate needs no filesystem
/// rollback that could overwrite an interleaved external edit.
pub async fn handle_refresh_page(
    view: crate::truth_guard::TruthView,
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(id): Path<String>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    headers: HeaderMap,
    Json(req): Json<wenlan_types::requests::RefreshPageRequest>,
) -> Result<PageResponse<wenlan_types::responses::PageWriteResponse, MemberWrite>, ServerError> {
    let private = crate::team_actor::can_read_private_memories(&headers);
    if !private
        && (!req.source_memory_ids.is_empty()
            || !req.code_basis.is_empty()
            || !req.citation_targets.is_empty()
            || req.organize_run_id.is_some())
    {
        return Err(hosted_page_source_refusal());
    }
    let _rules = crate::skill_grow::RulesPageWrite::begin(&state, Some(&id)).await;
    let telemetry = { state.read().await.telemetry.clone() };
    // The agent named on a staged revision card. Only the header counts: an
    // unattributed write leaves the card unattributed.
    let proposer = crate::agent_presence::agent_name_header(&headers)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let session = crate::session_routes::extract_session_ref(&headers);
    let write_started_at = chrono::Utc::now().timestamp();
    let db = state.read().await.db.clone();
    if let Some(db) = &db {
        crate::agent_presence::note_page_writer(
            db,
            crate::agent_presence::calling_tool(&headers, None).as_deref(),
        )
        .await?;
    }
    let page_id = id.clone();
    let result = handle_refresh_page_inner(
        view,
        State(state),
        Path(id),
        header_space.as_deref(),
        proposer.as_deref(),
        Json(req),
        None,
        private,
        None,
        false,
    )
    .await;
    if let (Some(session), Some(db), Ok((wenlan_core::post_write::WriteOutcome::Wrote, _))) =
        (&session, &db, &result)
    {
        // Attribution is best effort: the page is already written, so a
        // failure here is logged and never fails the write.
        let space = db
            .get_page(&page_id)
            .await
            .ok()
            .flatten()
            .and_then(|p| p.space);
        if let Err(error) = db
            .stamp_page_history_session(&page_id, write_started_at, session, space.as_deref())
            .await
        {
            tracing::warn!("[session] failed to stamp page {page_id} with {session}: {error}");
        }
    }
    match &result {
        Ok((wenlan_core::post_write::WriteOutcome::Wrote, _)) => {
            telemetry.record(TelemetryEvent::WikiGenerated)
        }
        Ok(_) => {}
        Err(_) => telemetry.record(TelemetryEvent::WikiError),
    }
    result.map(|(_, response)| PageResponse::for_caller(response, private))
}

fn hosted_page_source_refusal() -> ServerError {
    ServerError::ValidationError("Use shared pages as bases for team page writes.".into())
}

async fn link_targets_from_sources(
    grant: &wenlan_core::truth_contract::TruthGrant,
    db: &wenlan_core::db::MemoryDB,
    scope: &wenlan_core::read_scope::ReadScope,
    page: &wenlan_types::Page,
) -> Result<Vec<String>, ServerError> {
    let sources = db
        .get_memory_contents_by_ids(&page.source_memory_ids)
        .await?;
    Ok(wenlan_core::steep_new::unused_link_targets_for(
        grant,
        db,
        scope,
        page.workspace.as_deref().or(page.space.as_deref()),
        &sources,
        &page.id,
        &page.content,
    )
    .await)
}

/// An agent write's `[n]` citations, checked against the sources it names:
/// `Some((body, citations_json, summary))` when it cited any, `None` when it
/// cited nothing, and a 422 `citations_unsupported: <counts>` when too few
/// cited sentences match their source. The counts are all the detail an MCP
/// client passes on to the agent.
async fn check_write_citations(
    db: &wenlan_core::db::MemoryDB,
    content: &str,
    source_ids: &[String],
    scope: &wenlan_core::read_scope::ReadScope,
    targets: &[wenlan_types::pages::PdfCitationInput],
    current: Option<wenlan_core::citations::PageAsItStands<'_>>,
    restoring: bool,
) -> Result<
    (
        Option<(String, String, String)>,
        Vec<wenlan_core::db::CitationSourceSnapshot>,
    ),
    ServerError,
> {
    use wenlan_core::citations::WriteCitations;
    match wenlan_core::citations::check_write_citations_keeping(
        db, content, source_ids, scope, current, restoring,
    )
    .await?
    {
        Ok(WriteCitations::Uncited { snapshots }) if targets.is_empty() => Ok((None, snapshots)),
        Ok(WriteCitations::Uncited { .. }) => Err(ServerError::ValidationError(
            "PDF targets require citation markers".into(),
        )),
        Ok(WriteCitations::Checked {
            body,
            mut citations_json,
            summary,
            snapshots,
        }) => {
            crate::source_routes::zotero_sync::attach_pdf_targets(
                &mut citations_json,
                targets,
                source_ids,
                scope,
            )
            .await?;
            Ok((Some((body, citations_json, summary)), snapshots))
        }
        Err(counts) => Err(ServerError::ValidationError(format!(
            "citations_unsupported: {counts}"
        ))),
    }
}

/// 409 for an agent refresh whose `expected_version` no longer matches. The
/// text is what the MCP `write_page` tool shows the agent, so it says exactly
/// how to recover.
fn page_read_required_conflict(id: &str, current_version: i64) -> ServerError {
    ServerError::Conflict(format!(
        "page {id} can hold writing that must not be lost, so a refresh must say which version it read; \
         read it with read_page and retry write_page with expected_version {current_version}"
    ))
}

fn page_moved_conflict(id: &str, current_version: i64) -> ServerError {
    ServerError::Conflict(format!(
        "page {id} moved to v{current_version}; re-read it with read_page and retry \
         write_page with expected_version {current_version}"
    ))
}

/// What a Space-locked agent hears about a note outside its Space: the same
/// not found as a note that does not exist.
fn page_outside_scope(id: &str) -> ServerError {
    ServerError::ValidationError(format!("page {} not found", id))
}

/// A Space-locked write refused by its own Space check (the note left the
/// agent's Space after the route's check) answers like that check did. Any
/// other not found, such as a basis note that is gone, keeps its own answer.
async fn space_locked_write_error(
    db: &wenlan_core::db::MemoryDB,
    scope: &wenlan_core::read_scope::ReadScope,
    id: &str,
    error: wenlan_core::WenlanError,
) -> ServerError {
    if matches!(error, wenlan_core::WenlanError::NotFound(_))
        && *scope != wenlan_core::read_scope::ReadScope::Global
    {
        let moved_out = match db.get_page(id).await {
            Ok(Some(page)) => !scope.matches(page.space.as_deref()),
            Ok(None) => true,
            Err(_) => false,
        };
        if moved_out {
            return page_outside_scope(id);
        }
    }
    ServerError::from(error)
}

#[allow(clippy::too_many_arguments)]
async fn handle_refresh_page_inner(
    view: crate::truth_guard::TruthView,
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(id): Path<String>,
    header_space: Option<&str>,
    proposer: Option<&str>,
    Json(req): Json<wenlan_types::requests::RefreshPageRequest>,
    restored_from: Option<i64>,
    private: bool,
    // A Fix now write: how many bytes at the start and at the end of the
    // page must come through unchanged (everything outside the selection).
    person_fix: Option<(usize, usize)>,
    person_restore: bool,
) -> Result<
    (
        wenlan_core::post_write::WriteOutcome,
        wenlan_types::responses::PageWriteResponse,
    ),
    ServerError,
> {
    // UX-WHO-2: the person's words ride only a version-checked write.
    let person_asked = match req.person_asked.as_deref() {
        Some(quote) => Some(
            wenlan_core::post_write::validate_person_asked(quote, req.expected_version)
                .map_err(ServerError::ValidationError)?,
        ),
        None => None,
    };
    // Validate the body before touching the filesystem. Empty content would
    // produce an empty md.
    if req.content.trim().is_empty() {
        return Err(ServerError::ValidationError(
            "content must not be empty".into(),
        ));
    }
    wenlan_core::export::provenance::validate_canonical_page_content(&req.content)
        .map_err(ServerError::from)?;
    let diagram_content = req.content.clone();

    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    // A Space-locked caller writes only inside its Space. The app sends no
    // Space header, so its scope is global and it reaches every note.
    if req.organize_run_id.is_some()
        && req
            .organize_space
            .as_deref()
            .zip(header_space)
            .is_some_and(|(body, header)| body != header)
    {
        return Err(ServerError::BadRequest(
            "organizing Space conflicts with connection lock".into(),
        ));
    }
    let explicit_organize_space = req
        .organize_run_id
        .as_ref()
        .and(req.organize_space.as_deref());
    let scope =
        crate::read_scope::effective_read_scope(&db, explicit_organize_space, header_space).await?;
    // A note id in the source list is a mistake the agent can fix right now:
    // say which field takes notes.
    view.require_pages(&db, &req.source_memory_ids).await?;
    crate::page_basis_routes::refuse_note_ids_in_sources(&db, &scope, &req.source_memory_ids)
        .await?;
    let basis_marks: Vec<(String, i64)> = req
        .basis
        .iter()
        .map(|b| (b.page_id.clone(), b.version))
        .collect();
    view.require_pages(
        &db,
        &basis_marks
            .iter()
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>(),
    )
    .await?;
    crate::page_basis_routes::require_basis_visible(&db, &scope, &basis_marks, private).await?;
    // Read the staleness fence before the fields it protects (same
    // fence-first discipline as the refresh/growth path): a source attached
    // between this read and the page read below is then either fully
    // reflected in `existing` or fully caught by the card's CAS on accept.
    // This is an acceptance-time staging token, not a compile fence — the
    // request carries no counter of its own, so this only proves nothing
    // attached a new source between here and the write/staging below; it
    // cannot detect that the agent's own compile was already stale before
    // the request reached this route.
    let source_revision = db
        .try_get_page_source_revision(&id)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;

    let existing = if private {
        db.get_page(&id).await
    } else {
        db.get_shared_page_scoped(&id, &scope).await
    }
    .map_err(|e| ServerError::Internal(e.to_string()))?
    .ok_or_else(|| ServerError::ValidationError(format!("page {} not found", id)))?;
    // A note outside the caller's Space answers exactly as a missing one, so
    // a locked agent learns nothing about it, not even that it exists.
    if !scope.matches(existing.space.as_deref()) {
        return Err(page_outside_scope(&id));
    }
    // Moving a note to another Space leaves its version alone, so the write
    // below repeats this check in its own transaction. Without it, a note
    // moved out after this check would still take the write or the card.
    // `existing` just proved the page row exists, so the counter read a
    // moment earlier must also have found one; `None` here means the page
    // was deleted in the gap between the two reads — an internal race, not
    // the ordinary "page not found" the check above already handles.
    let source_revision = source_revision.ok_or_else(|| {
        ServerError::Internal(format!(
            "page {id} vanished between the source_revision read and the page read"
        ))
    })?;

    // A caller-supplied `expected_version` is a precondition checked before
    // any card is staged: a card built from content computed against an old
    // version would revert whatever landed since once accepted.
    if let Some(expected) = req.expected_version {
        if expected != existing.version {
            return Err(page_moved_conflict(&id, existing.version));
        }
    }
    // A refresh that does not say which version it read cannot prove it saw
    // the user's own writing, so it is refused the same way a stale read is:
    // the agent re-reads and retries, and its next write lands directly. This
    // used to stage a revision card, which turned an agent's omission into
    // review work for the human. A locked page still stages a card below,
    // because the lock asks for review of every agent change.
    if req.expected_version.is_none()
        && !existing.review_required
        && wenlan_core::post_write::page_is_human_owned(&existing)
    {
        return Err(page_read_required_conflict(&id, existing.version));
    }
    let mut req = req;
    let whole_library = matches!(scope, wenlan_core::read_scope::ReadScope::Global);
    // An earlier version comes back with the source links it had. A caller
    // held to one Space takes the ordinary checked path instead: what came
    // back would tell it which sources are saved in other Spaces.
    let restored = match restored_from {
        Some(version) if private && whole_library => {
            db.restored_page_links(&id, version, &existing.source_memory_ids)
                .await?
        }
        _ => None,
    };
    let links_restored = restored.is_some();
    if let Some(links) = &restored {
        req.source_memory_ids = links.source_ids.clone();
    }
    if private && req.source_memory_ids.is_empty() && !existing.source_memory_ids.is_empty() {
        return Err(ServerError::ValidationError(
            "source_memory_ids must not be empty for a page that has sources; \
             refresh keeps the page linked to its sources"
                .into(),
        ));
    }

    // Ownership gate (spec §5.1/§5.2): agent refresh is a machine write. A
    // review-locked page always stages a card. A human-owned page
    // (user_edited=1 OR creation_kind='authored') reaches here only with a
    // checked `expected_version` (refused above otherwise), so it lands
    // directly. The page prose stays byte-unchanged until the human accepts a
    // card. The core gate re-runs the same rule inside its CAS loop, which
    // still stages a card if the page turns human-owned mid-write.
    let research_write = match req.organize_run_id.as_deref() {
        Some(run) => Some(
            db.prepare_research_write(run, &scope, Some(&id), &req.source_memory_ids)
                .await?,
        ),
        None => None,
    };
    let requires_review = wenlan_core::post_write::machine_write_requires_review(
        wenlan_core::post_write::Writer::classify("agent_refresh"),
        &existing,
        req.expected_version.is_some(),
        false,
    );
    // Lines of code the write relies on: read and fingerprinted only now that
    // the cheap refusals (404, 409, ownership) are behind us, so those never
    // touch the disk. A bad path, span or unreadable file still refuses the
    // request before anything is staged or written.
    let prepared_code_basis = wenlan_core::code_basis::prepare_code_basis(&req.code_basis)
        .await
        .map_err(crate::code_basis_routes::code_basis_error)?;
    // `[n]` citations are checked against the sources this write names, so a
    // refused check stages and writes nothing.
    // A Fix now write keeps the page's sources as this read has them, so a
    // source attached while Claude Code was answering is not dropped.
    let fix_sent = person_fix.map(|_| {
        req.source_memory_ids = existing.source_memory_ids.clone();
        req.content.clone()
    });
    let citation_scope = existing
        .space
        .as_deref()
        .filter(|space| !wenlan_core::read_scope::ReadScope::Uncategorized.matches(Some(space)))
        .map(|space| wenlan_core::read_scope::ReadScope::Space(space.to_string()))
        .unwrap_or(wenlan_core::read_scope::ReadScope::Uncategorized);
    let space_guard = Some(citation_scope.clone());
    // A Fix now keeps the page's citation records instead of checking every
    // number again: nothing outside the stretch moved, so their sources and
    // checks still hold, and only the sentences it touched are not checked.
    // A page with no source records at all (any "[3]" on it is plain text)
    // keeps that: the fix writes no records and runs no check, as long as
    // the numbers stay as they were.
    let no_records = person_fix.is_some() && existing.citations.is_empty();
    if no_records && !wenlan_core::citations::same_marker_numbers(&existing.content, &req.content) {
        return Err(fix::markers_changed(Some(existing.version)));
    }
    let carried = match person_fix {
        _ if no_records => None,
        Some(_) => match wenlan_core::citations::carry_citations_over_one_change(
            &existing.content,
            &existing.citations,
            &req.content,
        ) {
            Some(records) if !records.is_empty() => Some(records),
            Some(_) => None,
            None => return Err(fix::markers_changed(Some(existing.version))),
        },
        None => None,
    };
    let missing: Vec<String> = req
        .source_memory_ids
        .iter()
        .filter(|id| !existing.source_memory_ids.contains(id))
        .cloned()
        .collect();
    let earlier = if whole_library && private {
        db.earlier_page_sources(&id, &missing).await?
    } else {
        Vec::new()
    };
    let (checked_citations, citation_snapshots) = match carried {
        _ if no_records => (None, Vec::new()),
        _ if restored.is_some() => {
            let records = restored.and_then(|links| links.citations);
            let checked = records
                .map(|records| {
                    let summary = wenlan_core::citations::restored_citation_summary(&records);
                    serde_json::to_string(&records).map(|json| (req.content.clone(), json, summary))
                })
                .transpose()
                .map_err(wenlan_core::WenlanError::from)?;
            (checked, Vec::new())
        }
        Some(records) => {
            let summary = wenlan_core::citations::carried_citation_summary(&records);
            let json = serde_json::to_string(&records).map_err(wenlan_core::WenlanError::from)?;
            (Some((req.content.clone(), json, summary)), Vec::new())
        }
        None => {
            check_write_citations(
                &db,
                &req.content,
                &req.source_memory_ids,
                &citation_scope,
                &req.citation_targets,
                // A write that says which version it read may leave
                // sentences citing sources this Space can no longer read, as
                // long as it does not change them.
                req.expected_version
                    .is_some()
                    .then(|| wenlan_core::citations::PageAsItStands {
                        body: &existing.content,
                        citations: &existing.citations,
                        source_ids: &existing.source_memory_ids,
                        earlier: &earlier,
                        other_spaces: (whole_library && private).then(|| {
                            wenlan_core::citations::OtherSpaces {
                                page: &existing.id,
                                space: existing.space.as_deref(),
                            }
                        }),
                    }),
                restored_from.is_some(),
            )
            .await?
        }
    };
    // A source the page's Space holds nothing for stays on the page when the
    // write leaves it out: the writer could not read it, so it cannot have
    // judged it. Added after the numbers were checked, so no `[n]` can point
    // to it. A write the person asked for does take them off, and says so.
    let mut left_out_note = None;
    if private && research_write.is_none() {
        let left_out: Vec<String> = existing
            .source_memory_ids
            .iter()
            .filter(|id| !req.source_memory_ids.contains(id))
            .cloned()
            .collect();
        if restored_from.is_some() {
            // Putting a version back takes no link off the page.
            req.source_memory_ids.extend(left_out);
        } else if !left_out.is_empty() {
            let unread = db.sources_outside_space(&left_out, &citation_scope).await?;
            left_out_note = left_out_links_note(unread.len(), person_asked.is_some());
            if person_asked.is_none() {
                req.source_memory_ids.extend(unread);
            }
        }
    }
    let citations_summary = checked_citations.as_ref().map(|(_, _, s)| s.clone());
    let citations = checked_citations.map(|(body, json, summary)| {
        req.content = body;
        (json, summary)
    });
    // A Fix now write lands whole or not at all: never as a card or a
    // sentence proposal, and never changing a byte outside the selection,
    // citation clean-up included.
    if let (Some((head, tail)), Some(sent)) = (person_fix, fix_sent.as_deref()) {
        let kept = |new: &str| {
            let old = existing.content.as_str();
            head + tail <= old.len()
                && head + tail <= new.len()
                && old.as_bytes()[..head] == new.as_bytes()[..head]
                && old.as_bytes()[old.len() - tail..] == new.as_bytes()[new.len() - tail..]
        };
        if existing.review_required || requires_review || sent != req.content || !kept(&req.content)
        {
            return Err(fix::not_saved(Some(existing.version)));
        }
    }
    // A locked page whose write only changes sentences it already has goes
    // to the core gate, which turns each change into a sentence proposal.
    // A write the person asked for waits as one card instead: the Lock
    // holds, and the card is theirs to accept as a whole.
    // An earlier version is put back whole or not at all.
    let lock_proposes = citation_snapshots.is_empty()
        && !links_restored
        && person_asked.is_none()
        && research_write.is_none()
        && existing.review_required
        && wenlan_core::sentences::locked_write_only_changes_sentences(
            &db,
            &existing,
            &req.content,
        )
        .await?;
    if private && requires_review && !lock_proposes {
        let uncited_note = if restored_from.is_none() {
            uncited_links_note(
                &db,
                &req.content,
                &req.source_memory_ids,
                &citation_scope,
                true,
            )
            .await
        } else {
            None
        };
        // The notes the write relies on ride the card and are recorded when
        // the human accepts it. Checked now, so a refused mark refuses this
        // request exactly as it would a direct write.
        let staged_marks = db
            .prepare_staged_basis_marks(&id, &basis_marks)
            .await
            .map_err(crate::page_basis_routes::basis_error)?;
        let result = wenlan_core::post_write::stage_page_revision_card_with_citations(
            &db,
            &existing,
            &req.content,
            private.then_some(req.source_memory_ids.as_slice()),
            source_revision,
            "agent_refresh",
            proposer,
            None,
            &staged_marks,
            space_guard.as_ref(),
            &citation_snapshots,
            citations.as_ref().map(|(json, _)| json.as_str()),
            research_write.as_ref(),
            // Keep the version even when this caller could not restore links.
            restored_from
                .map(|version| (version, links_restored || !citation_snapshots.is_empty())),
        )
        .await;
        let result = match result {
            Ok(result) => result,
            Err(error) => return Err(space_locked_write_error(&db, &scope, &id, error).await),
        };
        return Ok((
            wenlan_core::post_write::WriteOutcome::Gated,
            wenlan_types::responses::PageWriteResponse {
                version: None,
                write_outcome: Some(page_refresh_outcome(result.outcome)),
                code_basis: db.list_page_code_basis(&id).await?,
                basis: crate::page_basis_routes::written_basis(
                    &db,
                    &view.grant,
                    &scope,
                    &id,
                    private,
                )
                .await?,
                ok: true,
                revision_card_id: result.revision_card_id,
                gated: true,
                warnings: gated_code_basis_warning(&prepared_code_basis)
                    .into_iter()
                    .chain(left_out_note.map(|note| format!("Once the person accepts: {note}")))
                    .chain(uncited_note)
                    .collect(),
                citations: citations_summary.clone(),
                link_targets: Vec::new(),
                next_step:
                    "Wait for the revision card to be reviewed before writing this page again."
                        .to_string(),
                sentence_proposals: Vec::new(),
                edits_not_applied: Vec::new(),
            },
        ));
    }

    // Summary omitted keeps the current value; an empty string clears it.
    let summary_update: Option<Option<String>> = match &req.summary {
        Some(s) if s.is_empty() => Some(None),
        Some(s) => Some(Some(s.clone())),
        None => None,
    };
    use wenlan_core::post_write::WriteOutcome;
    let result = wenlan_core::post_write::page_write_with_citation_snapshot(
        &db,
        wenlan_core::post_write::PageWrite::AgentUpdate {
            basis: wenlan_core::db::BasisWrite {
                preserve_source_links: !private,
                member_write: !private,
                member_projected_body: !private,
                research_write: research_write.clone(),
                citation_snapshots: Vec::new(),
                steep_sources: None,
                left_out: Vec::new(),
                minor: req.minor.unwrap_or(false),
                actor: proposer.unwrap_or("unknown").to_string(),
                marks: req
                    .basis
                    .iter()
                    .map(|b| (b.page_id.clone(), b.version))
                    .collect(),
                confirm: None,
                confirm_snapshot: Vec::new(),
                card_marks: Vec::new(),
                code_basis: prepared_code_basis.clone(),
                space_guard: space_guard.clone(),
                person_asked: person_asked.clone(),
                restored_from,
                decision: None,
                follows: false,
                person_fix: person_fix.is_some() || (person_restore && person_asked.is_none()),
                // A member's summary lands with the body, under its check.
                summary: if private {
                    None
                } else {
                    summary_update.clone()
                },
            },
            page_id: &id,
            req: wenlan_types::requests::UpdatePageRequest {
                content: req.content.clone(),
                source_memory_ids: req.source_memory_ids.clone(),
                expected_version: req.expected_version,
                caller_id: None,
                operation_id: None,
            },
            agent: proposer,
            expected_source_revision: source_revision,
            knowledge_path: page_root.as_deref(),
            citations,
        },
        &citation_snapshots,
    )
    .await;
    let result = match result {
        Ok(result) => result,
        Err(error) => return Err(space_locked_write_error(&db, &scope, &id, error).await),
    };
    // The core gate refused because the page moved past `expected_version`
    // between the pre-check above and the write. Nothing landed.
    if result.outcome == WriteOutcome::Refused {
        let current_version = db
            .get_page(&id)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?
            .map(|page| page.version)
            .unwrap_or(existing.version);
        return Err(page_moved_conflict(&id, current_version));
    }
    #[cfg(test)]
    refresh_seam::reached(&id).await;
    // An AI tool's change to an existing page is listed in Activity, as the
    // pages it creates are.
    if result.outcome == WriteOutcome::Wrote {
        let detail = format!(
            "title={}, sources={}",
            existing.title,
            req.source_memory_ids.len()
        );
        if let Err(error) = db
            .log_agent_activity(
                proposer.unwrap_or("unknown"),
                "page_update",
                std::slice::from_ref(&id),
                None,
                &detail,
            )
            .await
        {
            tracing::warn!("[refresh_page] activity log failed: {error}");
        }
    }
    if result.outcome == WriteOutcome::Unchanged {
        if let Some(fence) = &research_write {
            db.bind_research_unchanged(fence, &id, &req.source_memory_ids, existing.version)
                .await?;
        }
    }
    // Metadata follows the canonical result, never a rejected/staged candidate.
    if matches!(
        result.outcome,
        WriteOutcome::Wrote | WriteOutcome::Unchanged
    ) {
        match &summary_update {
            Some(opt) if private => db.update_page_summary(&id, opt.as_deref()).await?,
            // A member's written body already carried it.
            Some(_) if result.outcome == WriteOutcome::Wrote => {}
            Some(opt) => {
                let landed = match space_guard.as_ref() {
                    Some(scope) => {
                        db.update_shared_page_summary(&id, opt.as_deref(), scope, existing.version)
                            .await?
                    }
                    None => false,
                };
                if !landed {
                    return Err(ServerError::NotFound("page not found".into()));
                }
            }
            None => {}
        }
        // A hosted refresh edits the prose without consuming local source updates.
        // Nor does a Fix now: Claude Code saw one stretch, not the sources.
        if private && person_fix.is_none() {
            let settled_revision = if result.outcome == WriteOutcome::Wrote {
                source_revision + 1
            } else {
                source_revision
            };
            db.clear_page_staleness_at_revision(&id, settled_revision)
                .await?;
        }
        if let Some(root) = page_root {
            // Re-read so a concurrent human edit cannot be replaced by the
            // original refresh snapshot. Projection failure is post-commit.
            if let Some(page) = db.get_page(&id).await? {
                let projection =
                    wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root, &db);
                if let Err(error) = projection.write_page_gated(&db, &page).await {
                    tracing::warn!("[page] refresh saved; projection pending for {id}: {error}");
                }
            }
        }
    }

    let saved = db
        .get_page(&id)
        .await?
        .ok_or_else(|| ServerError::Internal(format!("page {id} disappeared after refresh")))?;
    let link_targets = if !private || result.gated {
        Vec::new()
    } else {
        link_targets_from_sources(&view.grant, &db, &scope, &saved).await?
    };
    // A restore and a Fix now have no source list of their own to complete.
    let uncited_note =
        if private && restored_from.is_none() && person_fix.is_none() && !result.gated {
            uncited_links_note(
                &db,
                &saved.content,
                &saved.source_memory_ids,
                &citation_scope,
                false,
            )
            .await
        } else {
            None
        };
    let not_applied = edits_not_applied_warning(&result.edits_not_applied);
    let next_step = if result.gated {
        "Wait for the revision card to be reviewed before writing this page again."
    } else if !result.edits_not_applied.is_empty() {
        "Not every change landed: the person's text was preserved. The changes listed in \
         edits_not_applied touch the person's sentences, which stay as they were. Tell the \
         person; changes with a proposal_id wait for them to accept in the Wenlan app. Read \
         the page before proposing another change, and do not rewrite those sentences again."
    } else if !result.sentence_proposals.is_empty() {
        "Some sentences are the person's: your changes to them wait as sentence proposals \
         for the person to accept. Do not rewrite them again."
    } else if result.outcome == WriteOutcome::Unchanged {
        if req.content != saved.content {
            "The page was left unchanged because the person's text was preserved. Read the page before proposing another change; no revision card was created."
        } else if saved.summary != existing.summary {
            wenlan_types::responses::ONLY_SUMMARY_SAVED
        } else {
            "The page already matches this content; no change was written."
        }
    } else if link_targets.is_empty() {
        NOTHING_ELSE_NEEDED
    } else {
        "If any link_targets fit, add them as [[links]] in this page's next write."
    };
    Ok((
        result.outcome,
        wenlan_types::responses::PageWriteResponse {
            version: result.version,
            write_outcome: Some(page_refresh_outcome(result.outcome)),
            code_basis: if private {
                db.list_page_code_basis(&id).await?
            } else {
                Vec::new()
            },
            basis: crate::page_basis_routes::written_basis(&db, &view.grant, &scope, &id, private)
                .await?,
            ok: true,
            revision_card_id: result.revision_card_id,
            gated: result.gated,
            warnings: if result.gated {
                gated_code_basis_warning(&prepared_code_basis)
            } else if lock_proposes {
                result.warnings.clone()
            } else {
                Vec::new()
            }
            .into_iter()
            .chain(left_out_note)
            .chain(uncited_note)
            .chain(not_applied)
            .chain(wenlan_core::diagrams::diagram_warnings(&diagram_content))
            .collect(),
            citations: citations_summary,
            link_targets,
            next_step: next_step.to_string(),
            sentence_proposals: result.sentence_proposals,
            edits_not_applied: result.edits_not_applied,
        },
    ))
}

/// POST /api/pages/{id}/restore-version
///
/// Put an earlier version's text and sources back as a new version. It is an
/// AI tool's write and takes the same path as a refresh (version check,
/// damage guard, an original's read-only body, citation marks, the Space
/// guard, the lock), and its history entry says "restored version N".
/// An AI tool's restore that changes the person's sentences needs
/// `person_asked`, the person's own words (UX-WHO-2). The person on this
/// computer can put those sentences back directly on an unlocked page; on a
/// locked page the restore waits as a card. Refusals carry a typed `code`
/// ([`wenlan_types::responses::RestorePageVersionErrorCode`]).
pub async fn handle_restore_page_version(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(id): Path<String>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    headers: HeaderMap,
    Json(req): Json<wenlan_types::requests::RestorePageVersionRequest>,
) -> Result<Json<wenlan_types::responses::RestorePageVersionResponse>, ServerError> {
    tokio::spawn(
        async move { restore_page_version(state, id, header_space, view, headers, req).await },
    )
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
}

async fn restore_page_version(
    state: Arc<RwLock<ServerState>>,
    id: String,
    header_space: Option<String>,
    view: crate::truth_guard::TruthView,
    headers: HeaderMap,
    req: wenlan_types::requests::RestorePageVersionRequest,
) -> Result<Json<wenlan_types::responses::RestorePageVersionResponse>, ServerError> {
    use wenlan_types::responses::RestorePageVersionErrorCode as Code;
    let proposer = crate::agent_presence::agent_name_header(&headers)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let db = state
        .read()
        .await
        .db
        .clone()
        .ok_or(ServerError::DbNotInitialized)?;
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    // The restore reads one page's history, so it passes the same named-page
    // truth filter as `GET /api/pages/{id}/revisions`, and a page outside the
    // caller's Space is not there at all.
    if wenlan_core::truth_adapter::filter_page_refs(&db, &view.grant, vec![id.clone()], |id| {
        id.as_str()
    })
    .await?
    .is_empty()
    {
        return Err(ServerError::NotFound("page not found".into()));
    }
    let page = db
        .get_page(&id)
        .await?
        .filter(|page| scope.matches(page.space.as_deref()))
        .ok_or_else(|| ServerError::NotFound("page not found".into()))?;
    if page.status == "archived" {
        return Err(restore_version_error(
            Code::RestorePageArchived,
            page.version,
        ));
    }
    if req.expected_version != page.version {
        return Err(restore_version_error(
            Code::RestoreVersionConflict,
            page.version,
        ));
    }
    if req.version == page.version {
        return Err(restore_version_error(
            Code::RestoreVersionCurrent,
            page.version,
        ));
    }
    let person_asked = match req.person_asked.as_deref() {
        Some(quote) => Some(
            wenlan_core::post_write::validate_person_asked(quote, Some(req.expected_version))
                .map_err(|_| restore_version_error(Code::PersonAskedInvalid, page.version))?,
        ),
        None => None,
    };
    // Only this page's own history rows are read, so another page's version
    // number is simply not found.
    let earlier = db
        .list_page_history(&id, page.version.max(1))
        .await?
        .into_iter()
        .find(|row| row.version == req.version)
        .ok_or_else(|| restore_version_error(Code::RestoreVersionUnknown, page.version))?;
    let local_person = header_space.is_none() && fix::is_local_person(&headers);
    let person_restore = local_person && !page.review_required;
    if person_asked.is_none()
        && !local_person
        && wenlan_core::sentences::write_touches_person_sentences(&db, &page, &earlier.content)
            .await?
    {
        return Err(restore_version_error(
            Code::RestoreNeedsPersonAsked,
            page.version,
        ));
    }
    let session = crate::session_routes::extract_session_ref(&headers);
    let write_started_at = chrono::Utc::now().timestamp();
    crate::agent_presence::note_page_writer(
        &db,
        crate::agent_presence::calling_tool(&headers, None).as_deref(),
    )
    .await?;
    let newer_facts = facts_newer_than(&db, &earlier.source_memory_ids, &scope).await;
    let refresh = wenlan_types::requests::RefreshPageRequest {
        organize_space: None,
        organize_run_id: None,
        citation_targets: Vec::new(),
        content: earlier.content,
        source_memory_ids: earlier.source_memory_ids,
        summary: None,
        expected_version: Some(req.expected_version),
        basis: Vec::new(),
        code_basis: Vec::new(),
        minor: None,
        person_asked,
    };
    let root = state
        .read()
        .await
        .lint_config
        .page_root()
        .map(std::path::Path::to_path_buf);
    let ((outcome, mut write), sources) = fix::source::restore(
        &db,
        &id,
        Some(req.version),
        &headers,
        header_space.is_none(),
        root.as_deref(),
        async {
            let _rules = crate::skill_grow::RulesPageWrite::begin(&state, Some(&id)).await;
            let result = handle_refresh_page_inner(
                view,
                State(state),
                Path(id.clone()),
                header_space.as_deref(),
                proposer.as_deref(),
                Json(refresh),
                Some(req.version),
                true,
                None,
                person_restore,
            )
            .await;
            let result = match result {
                Err(ServerError::Conflict(message)) => {
                    let current = db
                        .get_page(&id)
                        .await?
                        .map(|page| page.version)
                        .unwrap_or(page.version);
                    if current != req.expected_version {
                        return Err(restore_version_error(Code::RestoreVersionConflict, current));
                    }
                    return Err(ServerError::Conflict(message));
                }
                other => other?,
            };
            Ok((result.0, result))
        },
    )
    .await?;
    if let Some(warning) = sources.as_ref().and_then(fix::source::restore_warning) {
        write.warnings.push(warning);
    }
    if let (Some(session), wenlan_core::post_write::WriteOutcome::Wrote) = (&session, outcome) {
        // Best effort, as for a refresh: the page is already written.
        if let Err(error) = db
            .stamp_page_history_session(&id, write_started_at, session, page.space.as_deref())
            .await
        {
            tracing::warn!("[session] failed to stamp page {id} with {session}: {error}");
        }
    }
    // A version keeps the text and sources, not the summary, so the one from
    // the undone rewrite stays and may say what the text no longer does.
    let summary = page.summary.as_deref().unwrap_or_default();
    let summary = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    if outcome == wenlan_core::post_write::WriteOutcome::Wrote && !summary.is_empty() {
        write.warnings.push(format!(
            "The page's summary did not go back with the text; it still says \"{summary}\". If \
             that no longer fits, write the page again with this text and a summary that does."
        ));
    }
    if outcome == wenlan_core::post_write::WriteOutcome::Wrote && !newer_facts.is_empty() {
        write.warnings.push(format!(
            "Newer saved facts replaced some that this version was written from, so it may state \
             what is no longer true. What is saved now: {}.",
            newer_facts.join("; ")
        ));
        let compare = "Compare the page with the newer facts in the warning. If a sentence says \
                       otherwise, tell the person and ask which is right.";
        write.next_step = if write.next_step == NOTHING_ELSE_NEEDED {
            compare.into()
        } else {
            format!("{compare} {}", write.next_step)
        };
    }
    Ok(Json(wenlan_types::responses::RestorePageVersionResponse {
        restored_from: req.version,
        write,
    }))
}

/// The next step of a page write that leaves nothing to do.
const NOTHING_ELSE_NEEDED: &str = "Nothing else is needed for this page.";

/// The saved facts that replaced one the earlier version stood on, each as its
/// id and its first words: putting that version back brings the replaced words
/// back with it, and nothing marks the page as outdated. Only advice, so an
/// error leaves it out instead of refusing the restore.
async fn facts_newer_than(
    db: &wenlan_core::db::MemoryDB,
    earlier_sources: &[String],
    scope: &wenlan_core::read_scope::ReadScope,
) -> Vec<String> {
    let newer = db
        .facts_that_replaced(earlier_sources, scope)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!("[pages] could not look up newer facts for a restore: {error}");
            Vec::new()
        });
    newer
        .into_iter()
        .map(|fact| {
            let words = fact
                .content
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let mut short: String = words.chars().take(200).collect();
            if short.len() < words.len() {
                short.push('…');
            }
            format!("{} (\"{short}\")", fact.source_id)
        })
        .collect()
}

fn restore_version_error(
    code: wenlan_types::responses::RestorePageVersionErrorCode,
    current_version: i64,
) -> ServerError {
    use wenlan_types::responses::RestorePageVersionErrorCode as Code;
    let (status, text) = match code {
        Code::RestoreVersionConflict => (
            axum::http::StatusCode::CONFLICT,
            "the page moved past expected_version; read it again first",
        ),
        Code::RestoreVersionUnknown => (
            axum::http::StatusCode::NOT_FOUND,
            "this page has no such version in its history",
        ),
        Code::RestoreVersionCurrent => (
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "that version is already the page's current one",
        ),
        Code::RestorePageArchived => (
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "the page is archived; restore the page first",
        ),
        Code::RestoreNeedsPersonAsked => (
            axum::http::StatusCode::CONFLICT,
            "putting that version back would change the person's own sentences; \
             only do it when the person explicitly asked, with person_asked set to their words",
        ),
        Code::PersonAskedInvalid => (
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "person_asked must quote the person's own words: not blank, at most 500 characters",
        ),
    };
    ServerError::Structured {
        status,
        // `error` leads with the code so a client that keeps only the part
        // before `:` (the MCP server) still switches on it.
        body: serde_json::json!({
            "code": code,
            "error": format!("{}: {text}", code.as_str()),
            "current_version": current_version,
        }),
    }
}

/// The longest piece of a sentence a warning quotes.
const NOT_APPLIED_QUOTE_CHARS: usize = 120;
/// How many sentences a warning quotes; the rest are counted.
const NOT_APPLIED_QUOTED: usize = 5;

/// One plain line saying which changes of a write did not land because they
/// touch the person's sentences: how many, and which sentences. `None` when
/// every change landed. The full list is `edits_not_applied`.
pub(crate) fn edits_not_applied_warning(
    edits: &[wenlan_types::responses::EditNotApplied],
) -> Option<String> {
    if edits.is_empty() {
        return None;
    }
    let quote = |text: &str| -> String {
        let clipped: String = text.chars().take(NOT_APPLIED_QUOTE_CHARS).collect();
        if clipped.len() < text.len() {
            format!("\"{clipped}…\"")
        } else {
            format!("\"{clipped}\"")
        }
    };
    let mut parts: Vec<String> = edits
        .iter()
        .take(NOT_APPLIED_QUOTED)
        .map(|edit| {
            let what = match (&edit.proposal_id, edit.after.is_empty()) {
                (Some(id), _) => format!("waits as proposal {id}"),
                (None, true) => "a deletion, dropped".to_string(),
                (None, false) => {
                    "dropped, a rewording or a line that is there more than once".to_string()
                }
            };
            format!("{} ({what})", quote(&edit.before))
        })
        .collect();
    if edits.len() > NOT_APPLIED_QUOTED {
        parts.push(format!("and {} more", edits.len() - NOT_APPLIED_QUOTED));
    }
    Some(format!(
        "{} change(s) were not applied because they touch the person's sentences, which \
         were kept as written: {}",
        edits.len(),
        parts.join("; ")
    ))
}

fn page_refresh_outcome(
    outcome: wenlan_core::post_write::WriteOutcome,
) -> wenlan_types::responses::PageWriteOutcome {
    use wenlan_core::post_write::WriteOutcome as Core;
    use wenlan_types::responses::PageWriteOutcome as Wire;
    match outcome {
        Core::Wrote => Wire::Wrote,
        Core::Unchanged => Wire::Unchanged,
        Core::Refused => Wire::Refused,
        Core::Contended => Wire::Contended,
        Core::Gated => Wire::Gated,
    }
}

/// Says what became of the sources the write left out and the page's Space
/// cannot read. Only a count: which they are and what they say is not the
/// writer's to know.
fn left_out_links_note(count: usize, taken_off: bool) -> Option<String> {
    (count > 0).then(|| {
        if taken_off {
            format!(
                "{count} source(s) this page's Space cannot read came off the page, because this \
                 write left them out. If the person did not ask for that, write the page again \
                 with those ids back in the list."
            )
        } else {
            format!(
                "{count} source(s) this write left out stay on the page, because its Space \
                 cannot read them. To take them off, the person has to ask for it (person_asked)."
            )
        }
    })
}

/// Names the saved sources the page links to in its text but does not list as
/// sources: without them the page is not flagged when they change. `staged`:
/// the text still waits on a card. The write is already done, so a failed
/// lookup is logged and never fails it.
async fn uncited_links_note(
    db: &wenlan_core::db::MemoryDB,
    content: &str,
    source_ids: &[String],
    scope: &wenlan_core::read_scope::ReadScope,
    staged: bool,
) -> Option<String> {
    let left_out = match db.linked_sources_left_out(content, source_ids, scope).await {
        Ok(left_out) => left_out,
        Err(error) => {
            tracing::warn!("[page] could not look for uncited links: {error}");
            return None;
        }
    };
    if left_out.is_empty() {
        return None;
    }
    // A title is a web page's own words; on one line it stays inside the note.
    let named: Vec<String> = left_out
        .iter()
        .map(|(id, title)| {
            let title: Vec<&str> = title.split_whitespace().collect();
            format!("\"{}\" ({id})", title.join(" "))
        })
        .collect();
    let when = if staged {
        "wait until the person accepts this text, then write it again"
    } else {
        "write it again"
    };
    let how = if source_ids.is_empty() {
        "with those ids in source_memory_ids. A [n] in the text then means the n-th id."
    } else {
        "with those ids added at the end of source_memory_ids, so [n] numbers keep their meaning."
    };
    Some(format!(
        "this page links to {} saved source(s) that are not listed as its sources: {}. \
         If the page relies on them, {when} {how}",
        left_out.len(),
        named.join(", ")
    ))
}

/// A refresh staged as a revision card records no code bases: the prose the
/// lines were read for has not landed yet. Say so when the write carried any,
/// so the agent re-sends them after the card is accepted.
fn gated_code_basis_warning(
    prepared: &[wenlan_core::code_basis::PreparedCodeBasis],
) -> Vec<String> {
    if prepared.is_empty() {
        return Vec::new();
    }
    vec![
        "code_basis was not recorded: this write was staged as a revision card, so the card \
         must be accepted first and the write re-sent with code_basis"
            .to_string(),
    ]
}

// ===== Revision history endpoints =====

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum LocalRevisions {
    List(wenlan_types::responses::ListPageRevisionsResponse),
    Version { version: i64, text: String },
}

/// GET /api/pages/{id}/revisions
///
/// Return the changelog entries for a page, plus envelope metadata.
pub async fn handle_get_page_revisions(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Path(id): Path<String>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> Result<PageResponse<LocalRevisions, crate::member_view::MemberRevisionsResponse>, ServerError>
{
    // `?include=text` (comma list) includes the bodies this reader can see.
    let private = crate::team_actor::can_read_private_memories(&headers);
    let include_text = params
        .get("include")
        .is_some_and(|include| include.split(',').any(|part| part.trim() == "text"));
    let db = {
        let s = state.read().await;
        s.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let candidate_states = if include_text && params.contains_key("version") {
        Some(
            db.scoped_page_versions(std::slice::from_ref(&id), &scope)
                .await?,
        )
    } else {
        None
    };
    // Q1 sub-resource: revisions is a read-only browse surface, so a shadow id
    // resolves 200 (empty changelog) via the unfenced `_browse` twin.
    let page = if private {
        db.get_page_scoped_browse(&id, &scope).await?
    } else {
        db.get_shared_page_scoped(&id, &scope).await?
    };
    // A hidden page 404s here for the same reason it does at `GET /api/pages/
    // {id}`: for this caller it is not there. An `EntryOnly` verdict arrives
    // already reduced, which is what clears the envelope's own `stale_reason`.
    let page = wenlan_core::truth_adapter::filter_page(&db, &view.grant, page)
        .await?
        .ok_or_else(|| ServerError::NotFound("page not found".to_string()))?;
    // A changelog entry is prose about the page -- a delta summary, a citation
    // verdict -- so it rides on `Full`, never on the `EntryOnly` carve-out that
    // lets a listing keep a title. `filter_page_refs` over the named id alone
    // answers "is this page Full for this caller", since the entries have no id
    // of their own to key on; short of Full the changelog is not even read.
    let full = !wenlan_core::truth_adapter::filter_page_refs(
        &db,
        &view.grant,
        vec![id.clone()],
        |page_id| page_id.as_str(),
    )
    .await?
    .is_empty();
    let exact_version = include_text && params.contains_key("version");
    let not_found = || {
        ServerError::NotFound(
            if exact_version {
                "page version not found"
            } else {
                "page not found"
            }
            .to_string(),
        )
    };
    let version = if exact_version {
        if !full {
            return Err(not_found());
        }
        Some(
            params["version"]
                .parse::<i64>()
                .map_err(|_| ServerError::BadRequest("version must be an integer".to_string()))?,
        )
    } else {
        None
    };
    let candidate_states = if version.is_some() {
        let states = candidate_states.expect("version captured scoped state");
        if !states
            .get(&id)
            .is_some_and(|state| state.workspace == page.workspace && state.version == page.version)
        {
            return Err(not_found());
        }
        Some(states)
    } else {
        None
    };
    if let Some(version) = version.filter(|_| private) {
        let snapshot = db
            .get_page_history_at_scoped(&id, version, &scope)
            .await?
            .ok_or_else(not_found)?;
        let visible = wenlan_core::truth_adapter::filter_page_refs_at_scoped_state(
            &db,
            &view.grant,
            vec![id.clone()],
            &scope,
            candidate_states
                .as_ref()
                .expect("version captured scoped state"),
            |page_id| page_id.as_str(),
        )
        .await?;
        if visible.is_empty() {
            return Err(not_found());
        }
        return Ok(PageResponse::Local(LocalRevisions::Version {
            version: snapshot.version,
            text: snapshot.content,
        }));
    }
    let mut entries: Vec<wenlan_types::responses::PageChangelogEntry> = if full {
        let changelog_str = db.get_page_changelog_scoped(&id, &scope).await?;
        wenlan_types::responses::PageChangelogEntry::parse_changelog(&changelog_str)
            .map_err(|e| ServerError::Internal(format!("parse changelog: {e}")))?
    } else {
        Vec::new()
    };
    // UX-HIST-1: the one history merges the person's edits, AI edits and the
    // new versions of the pages this one relies on. A relied-on page this
    // caller may not read in full, or outside its Space, is left out.
    let history = if full {
        let bases = wenlan_core::page_history::basis_page_ids(&db, &id).await?;
        let visible =
            crate::page_basis_routes::visible_ids_for(&db, &view.grant, &scope, &bases, private)
                .await?;
        if !private {
            let history = wenlan_core::page_history::build_member_page_history(
                &db,
                &page,
                entries,
                &visible,
                include_text,
                &scope,
                version.is_some(),
            )
            .await?;
            if let Some(version) = version {
                let text = history.history_text(version).ok_or_else(not_found)?;
                let visible = wenlan_core::truth_adapter::filter_page_refs_at_scoped_state(
                    &db,
                    &view.grant,
                    vec![id.clone()],
                    &scope,
                    candidate_states
                        .as_ref()
                        .expect("version captured scoped state"),
                    |page_id| page_id.as_str(),
                )
                .await?;
                if visible.is_empty() {
                    return Err(not_found());
                }
                return Ok(PageResponse::Member(
                    crate::member_view::MemberRevisionsResponse::Version {
                        version,
                        text: text.to_string(),
                    },
                ));
            }
            return Ok(PageResponse::Member(
                crate::member_view::MemberRevisionsResponse::List(history),
            ));
        }
        wenlan_core::page_history::build_page_history(
            &db,
            &page,
            &mut entries,
            &visible,
            include_text,
            None,
        )
        .await?
    } else {
        Vec::new()
    };
    if !private {
        return Ok(PageResponse::Member(
            crate::member_view::MemberRevisionsResponse::List(MemberRevisions::new(
                &page,
                entries,
                history,
                &Default::default(),
                Default::default(),
            )),
        ));
    }
    Ok(PageResponse::Local(LocalRevisions::List(
        wenlan_types::responses::ListPageRevisionsResponse {
            page_id: id,
            current_version: page.version,
            user_edited: page.user_edited,
            stale_reason: page.stale_reason,
            entries,
            history,
        },
    )))
}
/// POST /api/pages/{id}/review
///
/// Mark a page human-reviewed, on the strength of a capability the app's Tauri
/// backend minted for one gesture. Binding spec:
/// `docs/plans/2026-07-27-m5-presence-threat-model.md`.
///
/// This handler deliberately holds no protocol logic. It resolves the secret,
/// hands the whole request to `review_page_with_presence`, and turns the answer
/// into a status code — because the order the checks run in is the part that is
/// easy to get backwards, and it belongs in one place rather than in every
/// handler that ever carries presence.
///
/// Nothing here logs the request. The capability's `Debug` redacts its material
/// anyway, but the surest way not to leak it is to never format it (§7).
pub async fn handle_review_page(
    State(state): State<Arc<RwLock<ServerState>>>,
    Path(id): Path<String>,
    Json(request): Json<wenlan_types::requests::ReviewPageRequest>,
) -> Result<axum::response::Response, ServerError> {
    use axum::response::IntoResponse;

    let (db, presence_root) = {
        let s = state.read().await;
        (
            s.db.as_ref()
                .cloned()
                .ok_or(ServerError::DbNotInitialized)?,
            s.presence_root.clone(),
        )
    };

    // The root is handed over unresolved. Reading the secret here and refusing
    // early would put `presence_unavailable` in front of the replay lookup, so a
    // client retrying a dropped response after the secret was rotated would be
    // told its write failed when it had already succeeded — the exact T7 case
    // the ordering exists to prevent. No configured root is the same answer as
    // no secret in it, and both are reached at the one place that answers them.
    let now = chrono::Utc::now().timestamp();
    let outcome = db
        .review_page_with_presence(&request.presence, &id, presence_root.as_deref(), now)
        .await
        .map_err(ServerError::from)?;

    Ok(match outcome {
        // A replay returns the stored response verbatim and the same 200 the
        // first execution returned. A retry that succeeded looks like a success.
        wenlan_core::db::ReviewOutcome::Applied(receipt)
        | wenlan_core::db::ReviewOutcome::Replayed(receipt) => Json(receipt).into_response(),
        wenlan_core::db::ReviewOutcome::Refused(refusal) => refusal_response(refusal),
    })
}

/// The coarse wire answer. Carries the code and nothing else — no reason, no
/// path, and no part of the submitted capability (§7).
fn refusal_response(refusal: wenlan_core::presence::PresenceRefusal) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use wenlan_core::presence::PresenceRefusal;

    let status = match refusal {
        PresenceRefusal::Invalid | PresenceRefusal::Expired => StatusCode::FORBIDDEN,
        PresenceRefusal::Replayed | PresenceRefusal::Conflict => StatusCode::CONFLICT,
        PresenceRefusal::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, Json(serde_json::json!({ "error": refusal.code() }))).into_response()
}

/// Test seam: a refresh pauses here, after its body write returned and before
/// anything else it writes, while a test changes the page underneath it.
#[cfg(test)]
pub(crate) mod refresh_seam {
    use tokio::sync::oneshot;

    type Seam = (String, oneshot::Sender<()>, oneshot::Receiver<()>);
    static SEAMS: std::sync::Mutex<Vec<Seam>> = std::sync::Mutex::new(Vec::new());

    /// Pauses the next refresh of `id`: `reached` resolves when it gets
    /// here, and it goes on once `resume` is sent.
    pub(crate) fn pause(id: &str) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (reached, at_seam) = oneshot::channel();
        let (resume, resumed) = oneshot::channel();
        SEAMS.lock().unwrap().push((id.into(), reached, resumed));
        (at_seam, resume)
    }

    pub(super) async fn reached(id: &str) {
        let seam = {
            let mut seams = SEAMS.lock().unwrap();
            let at = seams.iter().position(|seam| seam.0 == id);
            at.map(|at| seams.remove(at))
        };
        if let Some((_, reached, resumed)) = seam {
            let _ = reached.send(());
            let _ = resumed.await;
        }
    }
}

#[path = "page_routes/fix.rs"]
pub mod fix;

#[cfg(test)]
#[path = "page_routes/page_routes_test.rs"]
mod page_inventory_tests;

#[cfg(test)]
#[path = "page_routes/revisions_history_test.rs"]
mod revisions_history_tests;

#[cfg(test)]
pub(crate) mod create_page_endpoint_tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::json;
    use std::sync::Arc;
    use tokio::sync::RwLock;
    use tower::ServiceExt;

    use crate::state::ServerState;
    use wenlan_types::requests::CreateConceptRequest;

    /// Point the data root at a scratch folder so page writes never reach
    /// the person's own pages.
    pub(crate) struct DataDirGuard {
        previous: Option<std::ffi::OsString>,
        _tmp: tempfile::TempDir,
    }

    impl DataDirGuard {
        pub(crate) fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let pages = tmp.path().join("pages");
            std::fs::create_dir_all(&pages).unwrap();
            std::fs::write(
                tmp.path().join("config.json"),
                serde_json::json!({ "knowledge_path": pages.to_string_lossy() }).to_string(),
            )
            .unwrap();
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

    async fn build_state_with_db(
        page_min_cluster_size: usize,
    ) -> (Arc<RwLock<ServerState>>, tempfile::TempDir) {
        build_state_with_db_and_page_match_threshold(
            page_min_cluster_size,
            wenlan_core::tuning::DistillationConfig::default().page_match_threshold,
        )
        .await
    }

    async fn build_state_with_db_and_page_match_threshold(
        page_min_cluster_size: usize,
        page_match_threshold: f64,
    ) -> (Arc<RwLock<ServerState>>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().expect("failed to create tempdir");
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new should succeed");
        db.upsert_documents(vec![
            wenlan_core::sources::RawDocument {
                source: "memory".to_string(),
                source_id: "mem-page-floor-a".to_string(),
                title: "mem-page-floor-a".to_string(),
                content: "Rust ownership prevents memory safety bugs".to_string(),
                last_modified: chrono::Utc::now().timestamp(),
                memory_type: Some("fact".to_string()),
                source_agent: Some("test".to_string()),
                confidence: Some(0.9),
                ..Default::default()
            },
            wenlan_core::sources::RawDocument {
                source: "memory".to_string(),
                source_id: "mem-page-floor-b".to_string(),
                title: "mem-page-floor-b".to_string(),
                content: "Rust borrowing validates references at compile time".to_string(),
                last_modified: chrono::Utc::now().timestamp(),
                memory_type: Some("fact".to_string()),
                source_agent: Some("test".to_string()),
                confidence: Some(0.9),
                ..Default::default()
            },
            wenlan_core::sources::RawDocument {
                source: "memory".to_string(),
                source_id: "mem-page-floor-c".to_string(),
                title: "mem-page-floor-c".to_string(),
                content: "Rust lifetimes describe how long references remain valid".to_string(),
                last_modified: chrono::Utc::now().timestamp(),
                memory_type: Some("fact".to_string()),
                source_agent: Some("test".to_string()),
                confidence: Some(0.9),
                ..Default::default()
            },
        ])
        .await
        .unwrap();
        let mut tuning = wenlan_core::tuning::TuningConfig::default();
        tuning.distillation.page_min_cluster_size = page_min_cluster_size;
        tuning.distillation.page_match_threshold = page_match_threshold;
        let server_state = ServerState {
            db: Some(Arc::new(db)),
            tuning,
            ..Default::default()
        };
        (Arc::new(RwLock::new(server_state)), tmp)
    }

    async fn seed_distilled_page(
        db: &wenlan_core::db::MemoryDB,
        title: &str,
        summary: Option<&str>,
        content: &str,
        space: Option<&str>,
        source_ids: &[&str],
    ) -> String {
        db.upsert_documents(
            source_ids
                .iter()
                .map(|source_id| wenlan_core::sources::RawDocument {
                    source: "memory".to_string(),
                    source_id: (*source_id).to_string(),
                    title: (*source_id).to_string(),
                    content: content.to_string(),
                    last_modified: chrono::Utc::now().timestamp(),
                    memory_type: Some("fact".to_string()),
                    source_agent: Some("test".to_string()),
                    confidence: Some(0.9),
                    confirmed: Some(true),
                    space: space.map(str::to_string),
                    ..Default::default()
                })
                .collect(),
        )
        .await
        .unwrap();
        let result = wenlan_core::post_write::create_page_with_floor(
            db,
            CreateConceptRequest {
                title: title.to_string(),
                content: content.to_string(),
                summary: summary.map(str::to_string),
                entity_id: None,
                space: (space.map(str::to_string)).into(),
                source_memory_ids: source_ids.iter().map(|id| (*id).to_string()).collect(),
                creation_kind: Some("distilled".to_string()),
                workspace: space.map(str::to_string),
            },
            "test",
            None,
            source_ids.len(),
        )
        .await
        .unwrap();
        db.set_page_review_status(&result.id, "confirmed")
            .await
            .unwrap();
        result.id
    }

    #[tokio::test]
    async fn create_distilled_page_with_two_sources_returns_422() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (state, _tmp) = build_state_with_db(3).await;
        let app = crate::router::build_router(state);
        let body = json!({
            "title": "Rust Safety",
            "content": "Rust ownership and borrowing prevent memory safety bugs by validating references",
            "summary": "Rust safety",
            "source_memory_ids": ["mem-page-floor-a", "mem-page-floor-b"],
            "creation_kind": "distilled"
        });

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/pages")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body["error"], "distilled page requires at least 3 distinct source memories (got 2)",
            "error should explain the exact source floor: {body}"
        );
    }

    fn agent_page_write(agent: &str, title: &str) -> Request<Body> {
        let body = json!({
            "title": title,
            "content": "Rust ownership borrowing and lifetimes keep references memory safe by validating references",
            "summary": "Rust safety",
            "source_memory_ids": [
                "mem-page-floor-a",
                "mem-page-floor-b",
                "mem-page-floor-c"
            ]
        });
        Request::builder()
            .method("POST")
            .uri("/api/pages")
            .header("content-type", "application/json")
            .header("x-agent-name", agent)
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    /// The hero run: an AI connected outside the app had only searched (a
    /// read-created "unknown" row), then wrote pages. The write must promote
    /// it, or the page gate hides those pages from its own recall.
    #[tokio::test]
    async fn a_page_write_promotes_the_writing_tool_so_its_recall_sees_pages() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (state, _tmp) = build_state_with_db(3).await;
        let db = {
            let s = state.read().await;
            s.db.as_ref().cloned().unwrap()
        };
        db.record_agent_presence("claude-code").await.unwrap();
        assert_eq!(
            db.get_agent("claude-code")
                .await
                .unwrap()
                .unwrap()
                .trust_level,
            "unknown"
        );
        let app = crate::router::build_router(state);

        let response = app
            .oneshot(agent_page_write("claude-code", "Rust Safety From An Agent"))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let agent = db.get_agent("claude-code").await.unwrap().unwrap();
        assert_eq!(agent.trust_level, "full");
        assert!(agent.last_seen_at.is_some());
        assert_eq!(agent.memory_count, 0, "a page is not a memory");
    }

    #[tokio::test]
    async fn a_page_write_from_a_disabled_tool_is_refused() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (state, _tmp) = build_state_with_db(3).await;
        let db = {
            let s = state.read().await;
            s.db.as_ref().cloned().unwrap()
        };
        db.register_trusted_agent("off-bot").await.unwrap();
        db.update_agent("off-bot", None, None, Some(false), None, None)
            .await
            .unwrap();
        let app = crate::router::build_router(state);

        let response = app
            .oneshot(agent_page_write(
                "off-bot",
                "Rust Safety From A Disabled Tool",
            ))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn telemetry_counts_wiki_creation_without_explicit_creation_kind() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (state, _tmp) = build_state_with_db(3).await;
        let telemetry_tmp = tempfile::tempdir().unwrap();
        let telemetry = Arc::new(crate::telemetry::Telemetry::for_test(
            telemetry_tmp.path(),
            "http://127.0.0.1:1/events",
            std::time::Duration::from_secs(3600),
        ));
        telemetry.set_enabled(true).unwrap();
        {
            state.write().await.telemetry = telemetry.clone();
        }
        let app = crate::router::build_router(state);
        let body = json!({
            "title": "Rust Safety Without An Explicit Kind",
            "content": "Rust ownership borrowing and lifetimes keep references memory safe by validating references",
            "summary": "Rust safety",
            "source_memory_ids": [
                "mem-page-floor-a",
                "mem-page-floor-b",
                "mem-page-floor-c"
            ]
        });

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/pages")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(telemetry.status().pending_operations, 1);
        drop(response);
        drop(telemetry_tmp);
    }

    #[tokio::test]
    async fn telemetry_refresh_page_wrote_counts_one_wiki_generation() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (state, _tmp) = build_state_with_db(3).await;
        let db = {
            let s = state.read().await;
            s.db.as_ref().cloned().unwrap()
        };
        let page_id = seed_distilled_page(
            &db,
            "Rust Refresh Target",
            Some("Rust refresh target"),
            "Rust ownership and borrowing prevent memory safety bugs by validating references",
            None,
            &["mem-page-floor-a", "mem-page-floor-b", "mem-page-floor-c"],
        )
        .await;
        let telemetry_tmp = tempfile::tempdir().unwrap();
        let telemetry = Arc::new(crate::telemetry::Telemetry::for_test(
            telemetry_tmp.path(),
            "http://127.0.0.1:1/events",
            std::time::Duration::from_secs(3600),
        ));
        telemetry.set_enabled(true).unwrap();
        {
            state.write().await.telemetry = telemetry.clone();
        }
        let app = crate::router::build_router(state);
        let body = json!({
            "content": "Rust ownership and lifetimes keep references safe by validating borrowing rules at compile time",
            "source_memory_ids": [
                "mem-page-floor-a",
                "mem-page-floor-b",
                "mem-page-floor-c"
            ]
        });

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/pages/{page_id}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(telemetry.status().pending_operations, 1);

        // Repeating the same refresh is an authoritative Unchanged outcome,
        // not another generated page operation.
        let response = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/pages/{page_id}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(telemetry.status().pending_operations, 1);
        drop(response);
        drop(telemetry_tmp);
    }

    #[tokio::test]
    async fn create_distilled_page_uses_configured_source_floor() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (state, _tmp) = build_state_with_db(4).await;
        let app = crate::router::build_router(state);
        let body = json!({
            "title": "Rust References",
            "content": "Rust ownership, borrowing, and lifetimes keep references memory safe by validating references",
            "summary": "Rust references",
            "source_memory_ids": [
                "mem-page-floor-a",
                "mem-page-floor-b",
                "mem-page-floor-c"
            ],
            "creation_kind": "distilled"
        });

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/pages")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body["error"], "distilled page requires at least 4 distinct source memories (got 3)",
            "error should reflect ServerState tuning: {body}"
        );
    }

    #[tokio::test]
    async fn create_distilled_near_duplicate_returns_attached_to() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (state, _tmp) = build_state_with_db(3).await;
        let db = {
            let s = state.read().await;
            s.db.as_ref().cloned().unwrap()
        };
        db.create_space("work", None, false).await.unwrap();
        // For now only decisions join a page that exists (UX-ASK-10).
        let more = wenlan_core::page_waits::MORE_PAGES_KEY;
        db.set_app_metadata(more, "on").await.unwrap();
        let existing_id = seed_distilled_page(
            &db,
            "Rust Workspace Operations",
            Some("Rust workspace operations"),
            "Rust workspaces share Cargo lockfiles, inherited metadata, and all-crate checks",
            Some("work"),
            &["mem-page-floor-a", "mem-page-floor-b", "mem-page-floor-c"],
        )
        .await;
        let app = crate::router::build_router(state);
        let body = json!({
            "title": "rust workspace operations",
            "content": "Rust workspaces share Cargo lockfiles, inherited metadata, and all-crate checks",
            "summary": "Rust workspace operations",
            "space": "work",
            "source_memory_ids": [
                "mem-page-floor-a",
                "mem-page-floor-b",
                "mem-page-floor-c"
            ],
            "creation_kind": "distilled"
        });

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/pages")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["id"].as_str(), Some(existing_id.as_str()));
        assert_eq!(
            body["attached_to"].as_str(),
            Some(existing_id.as_str()),
            "create_page response must expose the attach target: {body}"
        );
        let pages = db.list_pages("active", 10, 0).await.unwrap();
        assert_eq!(pages.len(), 1, "HTTP near-duplicate attach must not mint");
    }

    #[tokio::test]
    async fn create_distilled_near_duplicate_uses_configured_page_match_threshold() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (state, _tmp) = build_state_with_db_and_page_match_threshold(3, 1.1).await;
        let db = {
            let s = state.read().await;
            s.db.as_ref().cloned().unwrap()
        };
        db.create_space("work", None, false).await.unwrap();
        let existing_id = seed_distilled_page(
            &db,
            "Rust Workspace Operations",
            Some("Rust workspace operations"),
            "Rust workspaces share Cargo lockfiles, inherited metadata, and all-crate checks",
            Some("work"),
            &["mem-page-floor-a", "mem-page-floor-b", "mem-page-floor-c"],
        )
        .await;
        let app = crate::router::build_router(state);
        let body = json!({
            "title": "Rust Workspace Field Guide",
            "content": "Rust workspaces share Cargo lockfiles, inherited metadata, and all-crate checks",
            "summary": "Rust workspace operations",
            "space": "work",
            "source_memory_ids": [
                "mem-page-floor-a",
                "mem-page-floor-b",
                "mem-page-floor-c"
            ],
            "creation_kind": "distilled"
        });

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/pages")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_ne!(
            body["id"].as_str(),
            Some(existing_id.as_str()),
            "configured threshold above possible cosine must force a new page: {body}"
        );
        assert!(
            body.get("attached_to").is_none(),
            "new page response must omit attached_to: {body}"
        );
        let pages = db.list_pages("active", 10, 0).await.unwrap();
        assert_eq!(
            pages.len(),
            2,
            "below configured threshold should mint a new page"
        );
    }

    // ── PR A: refresh ownership, expected_version, review lock ──

    const REFRESH_SOURCES: [&str; 3] = ["mem-page-floor-a", "mem-page-floor-b", "mem-page-floor-c"];
    const REFRESH_BODY: &str =
        "Rust ownership and borrowing prevent memory safety bugs by validating references";

    async fn send_json(
        app: &crate::router::AppRouter,
        method: &str,
        uri: String,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    /// A sourced distilled page, then a human `fs_edit` so it is human-owned.
    async fn seed_user_edited_page(db: &wenlan_core::db::MemoryDB) -> wenlan_core::pages::Page {
        let page_id = seed_distilled_page(
            db,
            "Rust Owned Refresh",
            None,
            REFRESH_BODY,
            None,
            &REFRESH_SOURCES,
        )
        .await;
        wenlan_core::post_write::update_page(
            db,
            &page_id,
            wenlan_types::requests::UpdatePageRequest {
                content: format!("{REFRESH_BODY}, with human notes"),
                source_memory_ids: REFRESH_SOURCES.iter().map(|s| s.to_string()).collect(),
                expected_version: None,
                caller_id: None,
                operation_id: None,
            },
            "fs_edit",
            false,
            None,
            None,
        )
        .await
        .unwrap();
        let page = db.get_page(&page_id).await.unwrap().unwrap();
        assert!(
            page.user_edited,
            "precondition: fs_edit marks human ownership"
        );
        page
    }

    async fn state_db_app() -> (
        Arc<wenlan_core::db::MemoryDB>,
        crate::router::AppRouter,
        tempfile::TempDir,
    ) {
        let (state, tmp) = build_state_with_db(3).await;
        let db = { state.read().await.db.as_ref().cloned().unwrap() };
        (db, crate::router::build_router(state), tmp)
    }

    #[tokio::test]
    async fn linked_sources_follow_the_readers_scope_and_preserve_replaced_locators() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (db, app, _tmp) = state_db_app().await;
        db.create_space("Project", None, false).await.unwrap();
        let id = seed_distilled_page(
            &db,
            "Existing sources",
            None,
            REFRESH_BODY,
            Some("Project"),
            &["current", "original", "forgotten"],
        )
        .await;
        // An existing cross-Space link, as left by a move or a global refresh.
        db.link_page_source(&id, "mem-page-floor-a", "steep_attach")
            .await
            .unwrap();
        db.upsert_documents_without_embeddings(vec![wenlan_types::RawDocument {
            source: "memory".into(),
            source_id: "newer".into(),
            space: Some("Project".into()),
            title: "Correction".into(),
            content: "This is a later correction, not the original evidence.".into(),
            supersedes: Some("original".into()),
            ..Default::default()
        }])
        .await
        .unwrap();
        // New supersessions normally rebind a page. Older backfilled links
        // can still point at the original after its correction was stored.
        db.link_page_source(&id, "original", "backfill")
            .await
            .unwrap();
        db.forget_memory("forgotten", "test", "withdrawn")
            .await
            .unwrap();
        let before = db.get_page(&id).await.unwrap().unwrap();
        let uri = format!("/api/pages/{id}/sources");
        for (global, links) in [(true, false), (true, true), (false, true)] {
            let mut req = Request::builder().uri(if links {
                format!("{uri}?links=true")
            } else {
                uri.clone()
            });
            if !global {
                req = req.header("X-Origin-Space", "Project");
            }
            let response = app
                .clone()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
                .await
                .unwrap();
            let rows: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
            let row = |name: &str| {
                rows.iter()
                    .find(|r| r["source"]["memory_source_id"] == name)
                    .unwrap_or_else(|| panic!("expected original link {name}"))
            };
            assert_eq!(row("current")["memory"]["source_id"], "current");
            let linked = row("mem-page-floor-a");
            assert!(linked["memory"].is_null());
            if global && links {
                assert!(linked["reference"]["title"].is_string());
                assert_eq!(linked["reference"].as_object().unwrap().len(), 1);
            } else {
                assert!(linked.get("reference").is_none());
            }
            assert!(row("current").get("reference").is_none());
            assert!(row("forgotten").get("reference").is_none());
            assert!(row("original").get("reference").is_none());
            assert!(row("original")["memory"].is_null());
            assert_eq!(
                row("original")["replacement"],
                json!({"source_id":"newer","title":"Correction"})
            );
            assert!(row("forgotten")["memory"].is_null());
            assert!(row("forgotten")["replacement"].is_null());
        }
        let after = db.get_page(&id).await.unwrap().unwrap();
        assert_eq!(before.version, after.version);
        assert_eq!(before.source_memory_ids, after.source_memory_ids);

        // Historical references have no active edge. Only a currently
        // readable ordinary memory is a valid navigation target.
        db.upsert_documents_without_embeddings(vec![wenlan_types::RawDocument {
            source: "memory".into(),
            source_id: "detached".into(),
            space: Some("Project".into()),
            content: "Former source text.".into(),
            ..Default::default()
        }])
        .await
        .unwrap();
        let citations: Vec<_> = ["detached", "mem-page-floor-b", "original", "forgotten"]
            .iter()
            .enumerate()
            .map(|(n, locator)| {
                json!({
                    "occurrence": n + 1, "marker": n + 1, "source_kind": "memory",
                    "locator": locator, "historical": true, "status": "unevaluated", "score": 0.0
                })
            })
            .collect();
        db.set_page_citations(&id, Some(&json!(citations).to_string()))
            .await
            .unwrap();
        for global in [true, false] {
            let mut req = Request::builder().uri(format!("/api/pages/{id}"));
            if !global {
                req = req.header("X-Origin-Space", "Project");
            }
            let response = app
                .clone()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
                .await
                .unwrap();
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let expected = if global {
                json!(["detached", "mem-page-floor-b"])
            } else {
                json!(["detached"])
            };
            assert_eq!(value["page"]["detached_memory_ids"], expected);
            assert!(!value.to_string().contains("Former source text."));
        }
    }

    #[tokio::test]
    async fn scoped_document_citations_read_late_body_and_reject_cross_space_without_header() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (db, app, _tmp) = state_db_app().await;
        db.create_space("Research", None, false).await.unwrap();
        db.create_space("Other", None, false).await.unwrap();
        let claim = "Neural retrieval calibration improves citation precision through structured contextual evidence";
        for (source, id) in [("file", "zotero::late-paper"), ("webpage", "saved-paper")] {
            db.upsert_documents_without_embeddings(vec![wenlan_types::RawDocument {
                source: source.into(),
                source_id: id.into(),
                title: format!("{source} paper"),
                content: format!(
                    "{}\n\n{}",
                    "Unrelated methods background ".repeat(100),
                    claim.repeat(12)
                ),
                space: Some("Research".into()),
                ..Default::default()
            }])
            .await
            .unwrap();
            let body = format!("{claim} [1].");
            let (status,result)=send_json(&app,"POST","/api/pages".into(),json!({
                "title":format!("{source} late body"),"content":body,"space":"Research","source_memory_ids":[id]
            })).await;
            assert_eq!(status, StatusCode::OK, "{result}");
            let page_id = result["id"].as_str().unwrap();
            let page = db.get_page(page_id).await.unwrap().unwrap();
            assert!(page.citations[0].shares_words());
            assert_eq!(page.citations[0].locator, id);
            assert_eq!(page.citations[0].source_kind, "memory");
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/pages/{page_id}/sources"))
                        .header("X-Origin-Space", "Research")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
                .await
                .unwrap();
            let sources: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(sources[0]["memory"]["source_id"], id);
            for content in [&body, claim] {
                let (status,result)=send_json(&app,"POST","/api/pages".into(),json!({
                    "title":format!("{source} forbidden"),"content":content,"space":"Other","source_memory_ids":[id]
                })).await;
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{result}");
            }
            db.set_page_review_required(page_id, true).await.unwrap();
            let (status,result)=send_json(&app,"PUT",format!("/api/pages/{page_id}"),json!({
                "content":format!("{claim} with structured evidence [1]."),"source_memory_ids":[id],"expected_version":page.version
            })).await;
            assert_eq!(status, StatusCode::OK, "{result}");
            assert!(result["revision_card_id"].is_string(), "{result}");
            assert!(result["sentence_proposals"]
                .as_array()
                .is_none_or(|items| items.is_empty()));
            assert_eq!(
                db.get_page(page_id).await.unwrap().unwrap().content,
                page.content
            );
        }
    }

    #[tokio::test]
    async fn an_agent_write_whose_citations_its_sources_do_not_back_writes_nothing() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (db, app, _tmp) = state_db_app().await;
        let page_id = seed_distilled_page(
            &db,
            "Rust Cited Refresh",
            None,
            REFRESH_BODY,
            None,
            &REFRESH_SOURCES,
        )
        .await;
        let page = db.get_page(&page_id).await.unwrap().unwrap();

        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{page_id}"),
            json!({
                "content": "Quarterly revenue tripled after the marketing launch [1].",
                "source_memory_ids": REFRESH_SOURCES,
                "expected_version": page.version,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let text = body["error"].as_str().unwrap_or_default();
        assert!(
            text.starts_with("citations_unsupported: 0 verified"),
            "{body}"
        );
        assert_eq!(
            db.get_page(&page_id).await.unwrap().unwrap().content,
            page.content,
            "a refused write leaves the note as it was"
        );

        let cited = format!("{REFRESH_BODY} [2].");
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{page_id}"),
            json!({
                "content": cited,
                "source_memory_ids": REFRESH_SOURCES,
                "expected_version": page.version,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            body["citations"]
                .as_str()
                .is_some_and(|c| c.starts_with("1 share words")),
            "{body}"
        );
        let after = db.get_page(&page_id).await.unwrap().unwrap();
        assert_eq!(after.content, cited);
        assert_eq!(after.citations.len(), 1);
    }

    #[tokio::test]
    async fn an_agent_write_with_a_broken_diagram_lands_and_says_which_one() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (db, app, _tmp) = state_db_app().await;
        let broken = format!("{REFRESH_BODY}\n\n```mermaid\nflowchart LR\n  a[\"CLI\"] -->\n```\n");
        // Other checks (self-retrieval when search is up) may warn as well.
        let diagram_warnings = |body: &serde_json::Value| -> Vec<String> {
            body["warnings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|w| w.as_str())
                .filter(|w| w.starts_with("diagram "))
                .map(str::to_string)
                .collect()
        };

        let (status, body) = send_json(
            &app,
            "POST",
            "/api/pages".to_string(),
            json!({
                "title": "Rust Diagram Page",
                "content": broken,
                "source_memory_ids": ["mem-page-floor-a"]
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let id = body["id"]
            .as_str()
            .expect("create returns an id")
            .to_string();
        assert_eq!(
            diagram_warnings(&body),
            vec![
                "diagram 1 line 2: an arrow is missing the box at one end. Fix it and write the \
                 page again, or remove the diagram."
                    .to_string()
            ],
            "{body}"
        );

        let page = db.get_page(&id).await.unwrap().unwrap();
        let fixed = format!(
            "{REFRESH_BODY}\n\n```mermaid\nflowchart LR\n  a[\"CLI\"] --> b[\"daemon\"]\n```\n"
        );
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{id}"),
            json!({
                "content": fixed,
                "source_memory_ids": ["mem-page-floor-a"],
                "expected_version": page.version,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(diagram_warnings(&body).is_empty(), "{body}");

        let page = db.get_page(&id).await.unwrap().unwrap();
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{id}"),
            json!({
                "content": broken,
                "source_memory_ids": ["mem-page-floor-a"],
                "expected_version": page.version,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            diagram_warnings(&body)
                .first()
                .is_some_and(|w| w.starts_with("diagram 1 line 2:")),
            "{body}"
        );
    }

    #[tokio::test]
    async fn refresh_with_stale_expected_version_returns_409_with_recovery_text() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (db, app, _tmp) = state_db_app().await;
        let page = seed_user_edited_page(&db).await;
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{}", page.id),
            json!({
                "content": format!("{REFRESH_BODY}, agent rewrite"),
                "source_memory_ids": REFRESH_SOURCES,
                "expected_version": page.version - 1,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        let text = body["error"].as_str().unwrap_or_default();
        assert!(
            text.contains(&format!("moved to v{}", page.version)) && text.contains("read_page"),
            "409 must name the current version and how to recover: {body}"
        );
        assert!(db.list_pending_revisions(10).await.unwrap().is_empty());
        let after = db.get_page(&page.id).await.unwrap().unwrap();
        assert_eq!(after.content, page.content);
    }

    #[tokio::test]
    async fn refresh_with_matching_expected_version_keeps_the_persons_sentence() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (db, app, _tmp) = state_db_app().await;
        let page = seed_user_edited_page(&db).await;
        let content = format!(
            "{REFRESH_BODY}, agent rewrite after reading v{}",
            page.version
        );
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{}", page.id),
            json!({
                "content": content,
                "source_memory_ids": REFRESH_SOURCES,
                "expected_version": page.version,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_ne!(body["gated"], json!(true), "{body}");
        assert_eq!(body["write_outcome"], "unchanged");
        assert!(body["next_step"]
            .as_str()
            .unwrap()
            .contains("person's text was preserved"));
        assert!(body["next_step"]
            .as_str()
            .unwrap()
            .contains("Read the page"));
        // The page's one sentence is the person's (their fs_edit wrote it):
        // a version-checked agent write lands only on the AI's sentences, and
        // a rewording of the person's sentence, with no change in its facts,
        // is not even a proposal. The page is unchanged.
        assert!(
            body["sentence_proposals"]
                .as_array()
                .is_none_or(Vec::is_empty),
            "{body}"
        );
        let after = db.get_page(&page.id).await.unwrap().unwrap();
        assert_eq!(after.content, page.content);
        assert!(db.list_pending_revisions(10).await.unwrap().is_empty());
        let view = wenlan_core::sentences::page_sentences(&db, &page.id)
            .await
            .unwrap();
        assert!(view.proposals.is_empty());

        let (status, identical) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{}", page.id),
            json!({
                "content": page.content, "source_memory_ids": REFRESH_SOURCES,
                "expected_version": page.version,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(identical["write_outcome"], "unchanged");
        assert_eq!(
            identical["next_step"],
            "The page already matches this content; no change was written."
        );

        // Without expected_version the same page is refused: nothing is
        // written and no card is staged, and the agent is told to re-read.
        let current = db.get_page(&page.id).await.unwrap().unwrap().version;
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{}", page.id),
            json!({
                "content": format!("{REFRESH_BODY}, unversioned agent rewrite"),
                "source_memory_ids": REFRESH_SOURCES,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        let text = body["error"].as_str().unwrap_or_default();
        assert!(
            text.contains(&format!("expected_version {current}")) && text.contains("read_page"),
            "409 must say how to recover: {body}"
        );
        assert!(db.list_pending_revisions(10).await.unwrap().is_empty());
        assert_eq!(
            db.get_page(&page.id).await.unwrap().unwrap().content,
            page.content
        );
    }

    #[tokio::test]
    async fn review_lock_route_sets_clears_and_gates_refresh() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (db, app, _tmp) = state_db_app().await;
        let page_id = seed_distilled_page(
            &db,
            "Rust Locked Refresh",
            None,
            REFRESH_BODY,
            None,
            &REFRESH_SOURCES,
        )
        .await;
        let version = db.get_page(&page_id).await.unwrap().unwrap().version;

        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{page_id}/review-required"),
            json!({ "required": true }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body,
            json!({
                "page_id": page_id,
                "review_required": true,
                "ai_edits": "locked",
            })
        );
        assert!(
            db.get_page(&page_id)
                .await
                .unwrap()
                .unwrap()
                .review_required
        );

        // A source-snapshot-bearing rewrite under the review lock waits as a
        // whole-page card; it cannot mutate the protected page or leak a
        // separate sentence proposal.
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{page_id}"),
            json!({
                "content": format!("{REFRESH_BODY}, agent rewrite under lock"),
                "source_memory_ids": REFRESH_SOURCES,
                "expected_version": version,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["gated"], json!(true), "{body}");
        assert!(
            body["sentence_proposals"]
                .as_array()
                .is_none_or(Vec::is_empty),
            "{body}"
        );
        let pending = db.list_pending_revisions(10).await.unwrap();
        assert_eq!(pending.len(), 1, "{pending:?}");
        assert_eq!(pending[0].target_source_id, page_id);
        assert_eq!(body["revision_card_id"], pending[0].revision_source_id);
        assert_eq!(
            pending[0].revision_content,
            format!("{REFRESH_BODY}, agent rewrite under lock")
        );
        let protected = db.get_page(&page_id).await.unwrap().unwrap();
        assert_eq!(protected.content, REFRESH_BODY);
        assert_eq!(protected.version, version);
        assert!(wenlan_core::sentences::page_sentences(&db, &page_id)
            .await
            .unwrap()
            .proposals
            .is_empty());

        // A write that adds a sentence still waits as a whole-page card.
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{page_id}"),
            json!({
                "content": format!("{REFRESH_BODY}. Borrowing is checked at compile time."),
                "source_memory_ids": REFRESH_SOURCES,
                "expected_version": version,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["gated"],
            json!(true),
            "the lock stages a versioned refresh that adds a sentence: {body}"
        );
        assert_eq!(
            db.get_page(&page_id).await.unwrap().unwrap().content,
            REFRESH_BODY
        );
        assert_eq!(
            db.get_page(&page_id).await.unwrap().unwrap().version,
            version
        );

        // Nobody but the person unlocks it.
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{page_id}/review-required"),
            json!({ "required": false }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(
            db.get_page(&page_id)
                .await
                .unwrap()
                .unwrap()
                .review_required
        );

        let (status, body) = send_json(
            &app,
            "PUT",
            "/api/pages/page_does_not_exist/review-required".to_string(),
            json!({ "required": true }),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

        let (status, _) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{page_id}/review-required"),
            json!({ "required": true, "extra": 1 }),
        )
        .await;
        assert!(
            status.is_client_error(),
            "unknown fields are rejected, got {status}"
        );
    }

    /// "Lock pages I've written" is gone: per-sentence protection replaced
    /// it. A config that still carries `lock_my_pages: true` neither locks a
    /// page on the editor's first save nor locks a new app draft, and the
    /// backfill route no longer exists.
    #[tokio::test]
    async fn a_human_save_and_a_new_draft_no_longer_lock_the_page() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let path = std::path::PathBuf::from(std::env::var_os("WENLAN_DATA_DIR").unwrap())
            .join("config.json");
        let mut legacy: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        legacy["lock_my_pages"] = json!(true);
        std::fs::write(&path, legacy.to_string()).unwrap();
        let (db, app, _tmp) = state_db_app().await;
        let ai_page = seed_distilled_page(
            &db,
            "Rust AI Only",
            None,
            REFRESH_BODY,
            None,
            &REFRESH_SOURCES,
        )
        .await;

        let (status, body) = send_json(
            &app,
            "POST",
            format!("/api/memory/{ai_page}/update-page"),
            json!({ "content": format!("{REFRESH_BODY}, with my own notes") }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let after = db.get_page(&ai_page).await.unwrap().unwrap();
        assert!(after.user_edited && !after.review_required);

        let draft_id = "page_00000000-0000-4000-8000-0000000000ab";
        let (status, body) = send_json(
            &app,
            "POST",
            "/api/pages/drafts".to_string(),
            json!({ "draft_id": draft_id, "title": "My page", "content": "Mine" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_ne!(body["page"]["review_required"], json!(true), "{body}");
        assert!(
            !db.get_page(draft_id)
                .await
                .unwrap()
                .unwrap()
                .review_required
        );

        let (status, _) = send_json(
            &app,
            "POST",
            "/api/pages/lock-edited".to_string(),
            json!({}),
        )
        .await;
        assert!(status.is_client_error(), "{status}");
    }

    #[tokio::test]
    async fn refresh_with_empty_sources_depends_on_whether_the_page_has_sources() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (db, app, _tmp) = state_db_app().await;

        let sourced = seed_distilled_page(
            &db,
            "Rust Sourced Refresh",
            None,
            REFRESH_BODY,
            None,
            &REFRESH_SOURCES,
        )
        .await;
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{sourced}"),
            json!({ "content": format!("{REFRESH_BODY}, sources dropped"), "source_memory_ids": [] }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

        let sourceless = wenlan_core::post_write::create_page(
            &db,
            CreateConceptRequest {
                title: "Rust Sourceless Notes".to_string(),
                content: REFRESH_BODY.to_string(),
                summary: None,
                entity_id: None,
                space: (None).into(),
                source_memory_ids: vec![],
                creation_kind: Some("research".to_string()),
                workspace: None,
            },
            "test",
            None,
        )
        .await
        .unwrap()
        .id;
        let content = format!("{REFRESH_BODY}, refreshed from the conversation");
        // `source_memory_ids` omitted entirely: serde default is an empty list.
        let (status, body) = send_json(
            &app,
            "PUT",
            format!("/api/pages/{sourceless}"),
            json!({ "content": content }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            db.get_page(&sourceless).await.unwrap().unwrap().content,
            content
        );
    }

    #[tokio::test]
    async fn create_without_kind_and_one_source_is_authored_and_not_counted_as_wiki() {
        let _lock = crate::TEST_DATA_DIR_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let _env = DataDirGuard::new();
        let (state, _tmp) = build_state_with_db(3).await;
        let db = { state.read().await.db.as_ref().cloned().unwrap() };
        let telemetry_tmp = tempfile::tempdir().unwrap();
        let telemetry = Arc::new(crate::telemetry::Telemetry::for_test(
            telemetry_tmp.path(),
            "http://127.0.0.1:1/events",
            std::time::Duration::from_secs(3600),
        ));
        telemetry.set_enabled(true).unwrap();
        {
            state.write().await.telemetry = telemetry.clone();
        }
        let app = crate::router::build_router(state);
        let (status, body) = send_json(
            &app,
            "POST",
            "/api/pages".to_string(),
            json!({
                "title": "Rust Note From A Conversation",
                "content": "Rust ownership prevents memory safety bugs",
                "source_memory_ids": ["mem-page-floor-a"]
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let id = body["id"]
            .as_str()
            .expect("create returns an id")
            .to_string();
        let page = db.get_page(&id).await.unwrap().unwrap();
        assert_eq!(page.creation_kind, "authored");
        assert_eq!(
            telemetry.status().pending_operations,
            0,
            "an authored page is not a wiki generation"
        );
        drop(telemetry_tmp);
    }
}

#[cfg(test)]
mod conflict_identity_tests {
    use super::visible_conflict_identity;
    use crate::truth_guard::TruthView;
    use std::sync::Arc;
    use wenlan_core::db::MemoryDB;

    const PAGE: &str = "page_00000000-0000-4000-8000-0000000000c1";
    /// Stored scope of an unfiled publish: the M1 sentinel space id.
    const SCOPE: &str = "00000000-0000-4000-8000-000000000001";

    async fn test_db() -> (Arc<MemoryDB>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
            Arc::new(wenlan_core::events::NoopEmitter);
        let db = Arc::new(MemoryDB::new(tmp.path(), emitter).await.unwrap());
        (db, tmp)
    }

    async fn publish(db: &MemoryDB, id: &str, title: &str) -> wenlan_core::pages::Page {
        let draft = db
            .create_page_draft_with_id(id, title, "Body", None, None)
            .await
            .unwrap();
        match db.publish_page_draft(id, draft.version).await.unwrap() {
            wenlan_core::pages::PageDraftPublishOutcome::Published(page) => page,
            _ => panic!("expected a clean publish"),
        }
    }

    #[tokio::test]
    async fn a_visible_conflicting_page_discloses_its_current_identity() {
        let (db, _tmp) = test_db().await;
        let page = publish(&db, PAGE, "Secret Plan").await;
        let wanted = MemoryDB::page_title_key("  secret PLAN ");
        let got =
            visible_conflict_identity(&db, &TruthView::automatic(), PAGE, &wanted, SCOPE, false)
                .await;
        assert_eq!(got, Some((page.id, page.title)));
    }

    #[tokio::test]
    async fn a_concurrently_deleted_page_degrades_to_omission() {
        let (db, _tmp) = test_db().await;
        publish(&db, PAGE, "Secret Plan").await;
        db.delete_page(PAGE).await.unwrap();
        let wanted = MemoryDB::page_title_key("Secret Plan");
        assert_eq!(
            visible_conflict_identity(&db, &TruthView::automatic(), PAGE, &wanted, SCOPE, false)
                .await,
            None
        );
    }

    /// Replace the row's title out from under the open `MemoryDB`, the way a
    /// concurrent writer would between the publish transaction and the
    /// handler's reload. Same direct-file seam as the routes tests.
    async fn overwrite_title(tmp: &tempfile::TempDir, id: &str, title: &str) {
        let raw = libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
            .build()
            .await
            .unwrap();
        let conn = raw.connect().unwrap();
        conn.execute(
            "UPDATE pages SET title = ?1 WHERE id = ?2",
            libsql::params![title, id],
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn a_replaced_row_with_an_unrelated_title_stays_omitted() {
        // Page ids are reusable and rows are mutable: between the publish
        // transaction and this reload the id can hold a different title. The
        // reloaded row no longer folds to the conflicting title, so neither
        // the stale captured title nor the new row's title may be disclosed.
        let (db, tmp) = test_db().await;
        publish(&db, PAGE, "Secret Plan").await;
        overwrite_title(&tmp, PAGE, "Innocuous Note").await;
        let wanted = MemoryDB::page_title_key("Secret Plan");
        assert_eq!(
            visible_conflict_identity(&db, &TruthView::automatic(), PAGE, &wanted, SCOPE, false)
                .await,
            None
        );
    }

    #[tokio::test]
    async fn a_replaced_row_still_folding_to_the_conflict_discloses_the_reloaded_row() {
        let (db, tmp) = test_db().await;
        let page = publish(&db, PAGE, "Secret Plan").await;
        overwrite_title(&tmp, PAGE, "SECRET plan").await;
        let wanted = MemoryDB::page_title_key("Secret Plan");
        let got =
            visible_conflict_identity(&db, &TruthView::automatic(), PAGE, &wanted, SCOPE, false)
                .await;
        // The identity comes from the reloaded row, never the stale capture.
        assert_eq!(got, Some((page.id, "SECRET plan".to_string())));
    }

    /// Same direct-file seam as `overwrite_title`, for an arbitrary column.
    async fn overwrite_column(tmp: &tempfile::TempDir, id: &str, column: &str, value: &str) {
        let raw = libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
            .build()
            .await
            .unwrap();
        let conn = raw.connect().unwrap();
        conn.execute(
            &format!("UPDATE pages SET {column} = ?1 WHERE id = ?2"),
            libsql::params![value, id],
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn a_page_moved_to_another_space_degrades_to_omission() {
        // The publish found the conflict in one scope; if the page moves to a
        // different space before the handler reloads it, it is no longer that
        // conflict and its identity must not be disclosed.
        let (db, tmp) = test_db().await;
        publish(&db, PAGE, "Secret Plan").await;
        overwrite_column(&tmp, PAGE, "space", "another-space").await;
        let wanted = MemoryDB::page_title_key("Secret Plan");
        assert_eq!(
            visible_conflict_identity(&db, &TruthView::automatic(), PAGE, &wanted, SCOPE, false)
                .await,
            None
        );
    }

    #[tokio::test]
    async fn an_entity_shadow_conflict_stays_omitted() {
        // Publish treats entity shadow pages as conflicts, but conflict
        // responses have never disclosed their identity; the snapshot must
        // keep that fence.
        let (db, tmp) = test_db().await;
        publish(&db, PAGE, "Secret Plan").await;
        overwrite_column(&tmp, PAGE, "kind", "entity").await;
        let wanted = MemoryDB::page_title_key("Secret Plan");
        assert_eq!(
            visible_conflict_identity(&db, &TruthView::automatic(), PAGE, &wanted, SCOPE, false)
                .await,
            None
        );
    }
}

#[cfg(test)]
#[path = "page_routes/entity_page_guard_tests.rs"]
mod entity_page_guard_tests;

#[cfg(test)]
#[path = "page_routes/real_folder_page_routes_test.rs"]
mod real_folder_page_route_tests;

#[cfg(test)]
#[path = "page_routes/team_member_archive_test.rs"]
mod team_member_archive_tests;
#[cfg(test)]
#[path = "page_routes/team_member_edit_test.rs"]
mod team_member_edit_tests;

#[cfg(test)]
mod gated_code_basis_warning_tests {
    use super::*;
    use wenlan_core::code_anchor::{anchor, LineSpan};
    use wenlan_core::code_basis::PreparedCodeBasis;

    #[test]
    fn a_staged_write_warns_only_when_it_carried_code_basis() {
        assert!(gated_code_basis_warning(&[]).is_empty());
        let input = wenlan_types::CodeBasisInput {
            repo_root: "/repo".into(),
            path: "a.rs".into(),
            line_start: 1,
            line_end: 1,
        };
        let prepared = PreparedCodeBasis {
            anchor: anchor("one\n", LineSpan { start: 1, end: 1 }).unwrap(),
            input,
            stamp: None,
            cited_blob: None,
        };
        let warnings = gated_code_basis_warning(&[prepared]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("code_basis was not recorded"));
        assert!(warnings[0].contains("accepted first"));
        assert!(warnings[0].contains("re-sent with code_basis"));
    }
}
