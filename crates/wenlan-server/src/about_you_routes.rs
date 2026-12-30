// SPDX-License-Identifier: Apache-2.0
//! "About you" (UX-YOU-1): the person's page of facts about themself. Only
//! this computer's person and their own AI tools can reach it; a team member
//! and a daemon that listens beyond this computer are refused.

use axum::extract::Query;
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use wenlan_core::about_you::Store;
use wenlan_core::error::WenlanError;
use wenlan_types::about_you::refusal::ONLY_HERE;
use wenlan_types::about_you::{
    AboutYou, AboutYouChangeRequest, AboutYouChanged, AboutYouSaveRequest, AboutYouUndoRequest,
};

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::SharedState;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/about-you", get(handle_read).put(handle_save))
        .route("/api/about-you/change", post(handle_change))
        .route("/api/about-you/undo", post(handle_undo))
}

fn require_owner(headers: &HeaderMap) -> Result<(), ServerError> {
    let here = matches!(
        crate::security::bind_scope_from_env(),
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    );
    if here && crate::team_actor::can_read_private_memories(headers) {
        Ok(())
    } else {
        Err(ServerError::ValidationError(ONLY_HERE.into()))
    }
}

fn is_person(headers: &HeaderMap) -> bool {
    crate::memory_routes::caller_is_person(headers)
        && !headers.contains_key(wenlan_types::SESSION_HEADER)
}

/// The file is on this computer's disk, so the work leaves the async threads.
async fn with_page<T: Send + 'static>(
    work: impl FnOnce(&mut Store) -> Result<T, WenlanError> + Send + 'static,
) -> Result<Json<T>, ServerError> {
    let result = tokio::task::spawn_blocking(move || work(&mut Store::open()?))
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?;
    Ok(Json(result?))
}

#[derive(Debug, Default, Deserialize)]
pub struct ReadQuery {
    /// An AI tool starts a chat with this read and is asked to pass on what
    /// is in `untold`.
    #[serde(default)]
    pub start: bool,
    /// The same from Wenlan's start hook. An older Wenlan does not know the
    /// word and tells nothing, where `start` would count it all as told.
    #[serde(default)]
    pub chat: bool,
    /// The ids of the changes the AI tool has passed on, with commas between.
    #[serde(default)]
    pub told: String,
}

/// GET /api/about-you
pub async fn handle_read(
    headers: HeaderMap,
    Query(query): Query<ReadQuery>,
) -> Result<Json<AboutYou>, ServerError> {
    require_owner(&headers)?;
    let tool = !is_person(&headers);
    with_page(move |store| {
        if tool && !query.told.is_empty() {
            store.mark_told(&query.told.split(',').collect::<Vec<_>>())
        } else if tool && (query.start || query.chat) {
            store.ask_to_tell()
        } else {
            Ok(store.page())
        }
    })
    .await
}

/// PUT /api/about-you: the person's own edit of the whole page.
pub async fn handle_save(
    headers: HeaderMap,
    Json(request): Json<AboutYouSaveRequest>,
) -> Result<Json<AboutYouChanged>, ServerError> {
    require_owner(&headers)?;
    if !is_person(&headers) {
        return Err(ServerError::ValidationError(
            "Only the person writes the whole page. Change single facts instead.".into(),
        ));
    }
    with_page(move |store| store.save_once(&request.id, &request.text, &request.base)).await
}

/// POST /api/about-you/change
pub async fn handle_change(
    headers: HeaderMap,
    Json(request): Json<AboutYouChangeRequest>,
) -> Result<Json<AboutYouChanged>, ServerError> {
    require_owner(&headers)?;
    let by = crate::memory_routes::extract_agent_name(&headers, None);
    with_page(move |store| {
        if request.without_words {
            store.change_without_words(&request.add, &request.remove, &by)
        } else {
            store.change(&request.add, &request.remove, &by)
        }
    })
    .await
}

/// POST /api/about-you/undo
pub async fn handle_undo(
    headers: HeaderMap,
    Json(request): Json<AboutYouUndoRequest>,
) -> Result<Json<AboutYouChanged>, ServerError> {
    require_owner(&headers)?;
    // In a terminal no tool is named: there, the last change is anyone's.
    let named = crate::agent_presence::agent_name_header(&headers).is_some();
    let by = (named && !is_person(&headers))
        .then(|| crate::memory_routes::extract_agent_name(&headers, None));
    with_page(move |store| store.undo(request.id.as_deref(), by.as_deref())).await
}

#[cfg(test)]
#[path = "about_you_routes_test.rs"]
mod tests;
