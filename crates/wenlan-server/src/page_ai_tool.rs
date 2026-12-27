// SPDX-License-Identifier: Apache-2.0
//! The person's yes to a waiting page change, given in their AI tool
//! (UX-CHAT-24), beside the rule and skill ones
//! (`rulesync_routes::personal_rules::ai_tool`, `rulesync_skill_ai_tool`) and
//! behind the same door ([`require_ai_tool`]), whose module says what that
//! door does and does not stop.
//!
//! - `GET /api/pages/{id}/ai-tool/waiting` lists the changes to one page the
//!   AI tool's own question box can show whole ([`wenlan_core::page_ask`]).
//! - `POST /api/pages/{id}/ai-tool/answer` lands one of them, named by id and
//!   the token of what was shown, exactly as accepting it in Wenlan does.
//!
//! A page AI tools read rules from is answered in Wenlan only: a yes to its
//! text would also change what every AI tool is told. A no, a closed box or no
//! answer leaves the change waiting.

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use wenlan_core::db::MemoryDB;
use wenlan_types::page_ask::{AiToolPageAnswerReply, AiToolPageAnswerRequest, AiToolPageChange};
use wenlan_types::personal_rules::AiToolAnswerSource;

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::rulesync_routes::personal_rules::ai_tool::{
    peer_address, require_ai_tool, Peer, ANSWER_IN_WENLAN,
};
use crate::sentence_routes::require_visible_page;
use crate::space_header::SpaceHeader;
use crate::state::SharedState;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route(
            "/api/pages/{id}/ai-tool/waiting",
            get(handle_page_changes_waiting),
        )
        .route(
            "/api/pages/{id}/ai-tool/answer",
            post(handle_page_change_answer),
        )
}

/// The library and page folder, once the caller may ask about page `id`.
/// `None` when its changes are answered in Wenlan only.
async fn askable_page(
    state: &SharedState,
    peer: Peer,
    headers: &HeaderMap,
    space: Option<&str>,
    id: &str,
) -> Result<Option<(Arc<MemoryDB>, Option<PathBuf>)>, ServerError> {
    require_ai_tool(
        headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    let grant = &crate::page_basis_routes::MUTATION_GRANT;
    require_visible_page(&db, grant, space, id).await?;
    if crate::skill_grow::may_hold_own_rules(&db, page_root.as_deref(), id).await {
        return Ok(None);
    }
    Ok(Some((db, page_root)))
}

pub(crate) async fn handle_page_changes_waiting(
    State(state): State<SharedState>,
    peer: Peer,
    SpaceHeader(space): SpaceHeader,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Vec<AiToolPageChange>>, ServerError> {
    let Some((db, _)) = askable_page(&state, peer, &headers, space.as_deref(), &id).await? else {
        return Ok(Json(Vec::new()));
    };
    Ok(Json(wenlan_core::page_ask::waiting(&db, &id).await?))
}

pub(crate) async fn handle_page_change_answer(
    State(state): State<SharedState>,
    peer: Peer,
    SpaceHeader(space): SpaceHeader,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(request): Json<AiToolPageAnswerRequest>,
) -> Result<Json<AiToolPageAnswerReply>, ServerError> {
    let page = askable_page(&state, peer, &headers, space.as_deref(), &id).await?;
    // Only the AI tool's own question box answers a page change.
    let (Some((db, page_root)), AiToolAnswerSource::HostPrompt) = (page, request.source) else {
        return Err(ServerError::ValidationError(ANSWER_IN_WENLAN.into()));
    };
    let changed =
        wenlan_core::page_ask::accept(&db, &id, &request.id, &request.token, page_root.as_deref())
            .await?;
    tracing::info!(page = %id, changed, "A page change was answered in the AI tool");
    Ok(Json(AiToolPageAnswerReply { changed }))
}
