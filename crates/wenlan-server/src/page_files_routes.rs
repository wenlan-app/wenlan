// SPDX-License-Identifier: Apache-2.0
//! Routes for the original files a page names. The rules live
//! in `wenlan_core::page_files`; only what the page itself names is looked at
//! or shown, and only for the person's own library. Beyond that, `find` with `at`
//! says whether a file is at the place the person typed.

use std::sync::Arc;

use axum::extract::{Path, Query, Request, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::Json;
use wenlan_core::db::MemoryDB;
use wenlan_core::page_files;
use wenlan_types::page_files::{
    FindPageFileRequest, FindPageFileResponse, PageFile, PageFilesResponse, SettlePageFileRequest,
};

use crate::error::ServerError;
use crate::page_basis_routes::{visible_ids, MUTATION_GRANT};
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::SharedState;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route(
            "/api/pages/{id}/files",
            get(handle_page_files).post(handle_settle_page_file),
        )
        .route("/api/pages/{id}/files/find", post(handle_find_page_file))
        .route("/api/pages/{id}/files/show", get(handle_show_page_file))
}

/// The page's text, when the caller may read it in this library. A team
/// member's page is on someone else's computer, where its files are not theirs.
async fn page_text(
    state: &SharedState,
    space: crate::space_header::SpaceHeader,
    headers: &HeaderMap,
    id: &str,
) -> Result<(Arc<MemoryDB>, String), ServerError> {
    let not_found = || ServerError::NotFound(format!("page {id} not found"));
    if !crate::team_actor::can_read_private_memories(headers) {
        return Err(not_found());
    }
    let db = state
        .read()
        .await
        .db
        .clone()
        .ok_or(ServerError::DbNotInitialized)?;
    let scope = crate::read_scope::effective_read_scope(&db, None, space.0.as_deref()).await?;
    let grant = if crate::memory_routes::caller_is_person(headers) {
        MUTATION_GRANT
    } else {
        MUTATION_GRANT.for_tool()
    };
    let visible = visible_ids(&db, &grant, &scope, &[id.to_owned()]).await?;
    match db.get_page(id).await? {
        Some(page) if visible.contains(id) => Ok((db, page.content)),
        _ => Err(not_found()),
    }
}

/// GET /api/pages/{id}/files
///
/// Every original the page names, looked at now, with the other
/// pages the caller may read that name it too.
pub async fn handle_page_files(
    State(state): State<SharedState>,
    space: crate::space_header::SpaceHeader,
    headers: HeaderMap,
    view: crate::truth_guard::TruthView,
    Path(id): Path<String>,
) -> Result<Json<PageFilesResponse>, ServerError> {
    let held_to = space.0.clone();
    let (db, content) = page_text(&state, space, &headers, &id).await?;
    let mut files = page_files::look_at_page_files(&db, &id, &content).await?;
    if !files.is_empty() {
        let mut others = db.other_card_pages(&id, &files).await?;
        let ids: Vec<String> = others.iter().map(|page| page.id.clone()).collect();
        let scope = crate::read_scope::effective_read_scope(&db, None, held_to.as_deref()).await?;
        let grant = if view.grant.is_tool() {
            &view.grant
        } else {
            &MUTATION_GRANT
        };
        let visible = visible_ids(&db, grant, &scope, &ids).await?;
        others.retain(|page| visible.contains(&page.id));
        page_files::compare_with_pages(&mut files, &others);
    }
    Ok(Json(PageFilesResponse { files }))
}

/// POST /api/pages/{id}/files
///
/// The page still holds for the file as it is now, or it is not followed any
/// more. 404 when the page does not name the path; 409 when there is no file to follow.
pub async fn handle_settle_page_file(
    State(state): State<SharedState>,
    space: crate::space_header::SpaceHeader,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(request): Json<SettlePageFileRequest>,
) -> Result<Json<PageFile>, ServerError> {
    let (db, content) = page_text(&state, space, &headers, &id).await?;
    let file =
        page_files::settle_page_file(&db, &id, &content, &request.path, request.action).await?;
    Ok(Json(file))
}

/// POST /api/pages/{id}/files/find
///
/// Look for a missing original in the folders around where it was.
pub async fn handle_find_page_file(
    State(state): State<SharedState>,
    space: crate::space_header::SpaceHeader,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(request): Json<FindPageFileRequest>,
) -> Result<Json<FindPageFileResponse>, ServerError> {
    let (db, content) = page_text(&state, space, &headers, &id).await?;
    let found =
        page_files::find_page_file(&db, &id, &content, &request.path, request.at.as_deref())
            .await?;
    Ok(Json(FindPageFileResponse { found }))
}

#[derive(Debug, serde::Deserialize)]
pub struct ShowPageFileQuery {
    /// The path as the page writes it.
    pub path: String,
    /// One file of a folder.
    #[serde(default)]
    pub name: Option<String>,
}

/// GET /api/pages/{id}/files/show?path=[&name=]
///
/// The picture, video or sound itself, for the person's own browser: like
/// `/api/attachments/file`, a caller held to one Space gets none.
pub async fn handle_show_page_file(
    State(state): State<SharedState>,
    space: crate::space_header::SpaceHeader,
    Path(id): Path<String>,
    Query(query): Query<ShowPageFileQuery>,
    request: Request,
) -> Result<Response, ServerError> {
    let not_found = || ServerError::NotFound("file not found".into());
    if space.0.is_some() {
        return Err(not_found());
    }
    let headers = request.headers().clone();
    let (_, content) = page_text(&state, space, &headers, &id).await?;
    let (disk, mime) =
        page_files::showable(&content, &query.path, query.name.as_deref()).ok_or_else(not_found)?;
    if !page_files::is_plain_file(&disk).await {
        return Err(not_found());
    }
    crate::file_bytes::serve_media(&disk, mime, request).await
}
