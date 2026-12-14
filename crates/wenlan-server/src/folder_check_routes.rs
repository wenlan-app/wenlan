// SPDX-License-Identifier: Apache-2.0
//! `GET /api/fs/folder-check?path=…`: what is at a folder path the person
//! typed. The owner's web build has no folder dialog, so a folder is chosen
//! by typing its path; this says whether it is there and is a folder. The
//! path logic lives in `wenlan_core::folder_check`.
//!
//! Only the person may ask (an AI tool or a team member must not probe this
//! computer's disk), and only while the daemon listens on this computer
//! alone, like the browser pass. The team gate never forwards it.

use axum::extract::Query;
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use wenlan_types::responses::FolderCheckResponse;

use crate::error::ServerError;
use crate::route_registry::{get, TrackedRouter};
use crate::state::SharedState;

/// The refusal for anyone but the person.
pub(crate) const CHECK_NEEDS_THE_PERSON: &str =
    "Only you can look at folders on this computer. Open Wenlan with `wenlan open` in your own terminal.";
/// The refusal while the daemon listens beyond this computer.
pub(crate) const CHECK_NEEDS_THIS_COMPUTER: &str =
    "This Wenlan listens beyond this computer (WENLAN_BIND_ADDR), so it does not look at folders for a browser.";
/// A folder on a cloud drive can leave a look blocked with no end.
const CHECK_DEADLINE: Duration = Duration::from_secs(5);
/// Looks still running, including ones stuck on a drive that stopped
/// answering after their deadline passed. A stuck look keeps its thread, so
/// past this many the next path is refused instead of starting another.
const MAX_LOOKS: usize = 4;
static LOOKS: AtomicUsize = AtomicUsize::new(0);

/// Counts one running look until its thread really ends.
struct Look(&'static AtomicUsize);
impl Look {
    fn start() -> Option<Self> {
        Self::start_on(&LOOKS)
    }
    fn start_on(looks: &'static AtomicUsize) -> Option<Self> {
        looks
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_LOOKS).then_some(n + 1)
            })
            .ok()
            .map(|_| Look(looks))
    }
}
impl Drop for Look {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
const CHECK_TIMED_OUT: &str =
    "That folder did not answer. Check that its drive is connected, then try again.";

#[derive(Debug, Deserialize)]
pub struct FolderCheckQuery {
    #[serde(default)]
    pub path: String,
}

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router.route("/api/fs/folder-check", get(handle_folder_check))
}

/// GET /api/fs/folder-check — whether a typed path is a folder.
pub async fn handle_folder_check(
    headers: HeaderMap,
    Query(query): Query<FolderCheckQuery>,
) -> Result<Json<FolderCheckResponse>, ServerError> {
    if !matches!(
        crate::security::bind_scope_from_env(),
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    ) {
        return Err(ServerError::ValidationError(
            CHECK_NEEDS_THIS_COMPUTER.into(),
        ));
    }
    if !crate::memory_routes::caller_is_person(&headers) {
        return Err(ServerError::ValidationError(CHECK_NEEDS_THE_PERSON.into()));
    }
    let home = dirs::home_dir();
    check(query.path, home).await
}

async fn check(
    path: String,
    home: Option<std::path::PathBuf>,
) -> Result<Json<FolderCheckResponse>, ServerError> {
    let Some(running) = Look::start() else {
        return Err(ServerError::ValidationError(CHECK_TIMED_OUT.into()));
    };
    let look = tokio::task::spawn_blocking(move || {
        let _running = running;
        wenlan_core::folder_check::check_folder(&path, home.as_deref())
    });
    match tokio::time::timeout(CHECK_DEADLINE, look).await {
        Ok(Ok(Ok(answer))) => Ok(Json(answer)),
        Ok(Ok(Err(refusal))) => Err(ServerError::ValidationError(refusal.message().into())),
        Ok(Err(_)) | Err(_) => Err(ServerError::ValidationError(CHECK_TIMED_OUT.into())),
    }
}

#[cfg(test)]
#[path = "folder_check_routes_test.rs"]
mod folder_check_routes_test;
