// SPDX-License-Identifier: Apache-2.0
//! Files as bytes, for the web app: a browser has a file, never its path.
//! The same steps by path are in `knowledge_routes` and `import_routes`; the
//! desktop app stages files by path itself (`sources::uploads`).

use crate::error::ServerError;
use crate::knowledge_routes::{find_embed, handle_attach_file, ResolveEmbedQuery};
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::SharedState;
use axum::{
    body::Body,
    extract::{Query, Request, State},
    http::{header, HeaderValue},
    response::{IntoResponse, Json, Response},
};
use futures::StreamExt;
use tokio::io::AsyncWriteExt;
use wenlan_core::sources::uploads;
use wenlan_types::import::{ImportChatExportRequest, ImportChatExportResponse};
use wenlan_types::requests::AttachFileRequest;
use wenlan_types::responses::AttachFileResponse;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/attachments/upload", post(handle_upload_attachment))
        .route("/api/attachments/file", get(handle_attachment_file))
        .route(
            "/api/import/chat-export/upload",
            post(handle_upload_chat_export),
        )
        .route(
            "/api/uploads",
            post(handle_upload_document).delete(handle_delete_upload),
        )
}

#[derive(Debug, serde::Deserialize)]
pub struct UploadQuery {
    /// The file's own name, such as `cat.png`.
    pub name: String,
}

/// The request's bytes as a file named `name` in a folder of its own, which
/// goes away with the returned guard. Never holds the whole file in memory.
async fn receive(
    body: Body,
    name: &str,
    max: u64,
) -> Result<(tempfile::TempDir, String), ServerError> {
    let name = name
        // `:` too: on Windows `C:x` names a drive.
        .rsplit(['/', '\\', ':'])
        .next()
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != "." && *name != "..")
        .ok_or_else(|| ServerError::ValidationError("file_name_missing".into()))?;
    let folder = tempfile::tempdir().map_err(|e| ServerError::Internal(e.to_string()))?;
    let path = folder.path().join(name);
    let mut file = tokio::fs::File::create(&path)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    let mut size = 0u64;
    let mut chunks = body.into_data_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|e| ServerError::ValidationError(e.to_string()))?;
        size += chunk.len() as u64;
        if size > max {
            return Err(ServerError::ValidationError(format!(
                "This file is too big. The most Wenlan takes here is {} MB.",
                max / (1024 * 1024)
            )));
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| ServerError::Internal(e.to_string()))?;
    }
    file.flush()
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    let path = path.to_string_lossy().into_owned();
    Ok((folder, path))
}

/// POST /api/attachments/upload?name=
///
/// `POST /api/attachments` for bytes: checks that they are a real image or
/// video and keeps them in the pages folder's `_attachments/`.
pub async fn handle_upload_attachment(
    State(state): State<SharedState>,
    Query(query): Query<UploadQuery>,
    body: Body,
) -> Result<Json<AttachFileResponse>, ServerError> {
    let max = wenlan_core::attachments::max_bytes_for_name(&query.name)
        .ok_or_else(|| ServerError::ValidationError("attachment_type_unsupported".into()))?;
    let (_folder, source_path) = receive(body, &query.name, max).await?;
    handle_attach_file(
        State(state),
        Json(AttachFileRequest {
            source_path,
            alt: None,
        }),
    )
    .await
}

/// POST /api/import/chat-export/upload?name=
///
/// `POST /api/import/chat-export` for a ZIP a browser sends.
pub async fn handle_upload_chat_export(
    State(state): State<SharedState>,
    space: crate::space_header::SpaceHeader,
    Query(query): Query<UploadQuery>,
    body: Body,
) -> Result<Json<ImportChatExportResponse>, ServerError> {
    let max = crate::import_routes::MAX_IMPORT_ZIP_SIZE;
    let (_folder, path) = receive(body, &query.name, max).await?;
    crate::import_routes::handle_chat_export_import(
        State(state),
        space,
        Json(ImportChatExportRequest { path }),
    )
    .await
}

/// One upload is staged at a time, so two files with one name both stay.
static STAGING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Uploads are the person's own and are filed in no Space.
fn refuse_other_than_person(
    headers: &axum::http::HeaderMap,
    space: &crate::space_header::SpaceHeader,
) -> Result<(), ServerError> {
    if space.0.is_none() && crate::memory_routes::caller_is_person(headers) {
        return Ok(());
    }
    Err(ServerError::ValidationError(
        "Only you can add or delete files here. Open Wenlan with `wenlan open` in your own terminal.".into(),
    ))
}

/// POST /api/uploads?name=
///
/// Keep one dropped document (or a zip of them) in Wenlan's uploads folder,
/// which the scheduler reads like any connected folder. Says what came in,
/// what was there already, and what was left out and why.
pub async fn handle_upload_document(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
    space: crate::space_header::SpaceHeader,
    Query(query): Query<UploadQuery>,
    body: Body,
) -> Result<Json<uploads::UploadOutcome>, ServerError> {
    refuse_other_than_person(&headers, &space)?;
    let max = crate::import_routes::MAX_IMPORT_ZIP_SIZE;
    let (folder, path) = receive(body, &query.name, max).await?;
    let _one = STAGING.lock().await;
    let dir = uploads::uploads_dir();
    let staging = dir.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let _folder = folder;
        uploads::stage_uploads(&staging, &[path.into()])
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))?
    .map_err(|e| ServerError::Internal(e.to_string()))?;
    if !outcome.added.is_empty() || !outcome.already.is_empty() {
        crate::source_routes::ensure_uploads_source(state, &dir).await?;
    }
    Ok(Json(outcome))
}

#[derive(Debug, serde::Deserialize)]
pub struct DeleteUploadQuery {
    /// The file, as `UploadOutcome::paths` names it.
    pub path: String,
}

/// DELETE /api/uploads?path=
///
/// Delete one uploaded file and its text. Only a file inside the uploads
/// folder can go; the person's own folders are never touched.
pub async fn handle_delete_upload(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
    space: crate::space_header::SpaceHeader,
    Query(query): Query<DeleteUploadQuery>,
) -> Result<Json<wenlan_types::responses::DeleteResponse>, ServerError> {
    refuse_other_than_person(&headers, &space)?;
    let _one = STAGING.lock().await;
    let dir = uploads::uploads_dir();
    let file = dir.join(&query.path);
    uploads::remove_upload(&dir, &file).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => ServerError::NotFound("This file is already gone.".into()),
        std::io::ErrorKind::PermissionDenied => ServerError::ValidationError(e.to_string()),
        _ => ServerError::Internal(e.to_string()),
    })?;
    let source = crate::source_routes::ensure_uploads_source(state.clone(), &dir).await?;
    // Its text leaves with it: the sync drops what the folder no longer holds.
    let _ = crate::source_routes::handle_sync_source(State(state), axum::extract::Path(source.id))
        .await?;
    Ok(Json(wenlan_types::responses::DeleteResponse {
        deleted: true,
    }))
}

/// GET /api/attachments/file?name=[&page_id=]
///
/// The bytes of the image or video `GET /api/attachments/resolve` finds, with
/// ranges so a video can be scrubbed. An SVG is a document too: opened by its
/// address it may run nothing and load nothing.
///
/// Only for the person's own pages in a browser, which names no Space. Pictures
/// are kept without a Space, so a caller limited to one gets none.
pub async fn handle_attachment_file(
    State(state): State<SharedState>,
    space: crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Query(query): Query<ResolveEmbedQuery>,
    request: Request,
) -> Result<Response, ServerError> {
    if space.0.is_some() {
        return Err(ServerError::NotFound("embed not found".into()));
    }
    let found = find_embed(&state, space, view, query).await?;
    let mime = content_type(&found.absolute)
        .ok_or_else(|| ServerError::NotFound("embed not found".into()))?;
    serve_media(&found.absolute, mime, request).await
}

/// One media file with ranges, as something that can only be shown.
pub(crate) async fn serve_media(
    path: &std::path::Path,
    mime: &'static str,
    request: Request,
) -> Result<Response, ServerError> {
    let mut response = tower_http::services::ServeFile::new(path)
        .try_call(request)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
        .into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    Ok(response)
}

fn content_type(path: &std::path::Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => return None,
    })
}

#[cfg(test)]
#[path = "file_bytes_uploads_test.rs"]
mod uploads_test;
