// SPDX-License-Identifier: Apache-2.0
//! `/api/library/github…`: the person's library in a private GitHub
//! repository of their own. The folder in between is Wenlan's own copy of the
//! repository (`wenlan_core::github_folder::library`); two loops that already
//! run keep it: the scheduler's, between the library and the folder, and
//! [`crate::github_folder_routes`], between the folder and GitHub.
//!
//! Only the person may see, connect or sync it. No answer holds page text or
//! a token.

use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use wenlan_core::github_folder::{self, library, Folder, Holds, Pass};
use wenlan_core::shared_space::{leave_at, settings_path, share_settings_at, Scope};
use wenlan_types::github_folder::{
    ConnectLibraryRequest, FolderSyncProblem, LibraryOnGithub, MayDelete, SyncLibraryRequest,
};
use wenlan_types::shared_space::SharedSyncRequest;

use crate::error::ServerError;
use crate::github_folder_routes::{look, only_the_person, status_at, TURN};
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::SharedState;

/// Where the person makes the repository, with the name and Private filled in.
const CREATE: &str = "https://github.com/new?name=wenlan&visibility=private&owner=@me";
/// Where the person lets Wenlan use it.
const ALLOW: &str = "https://github.com/apps/wenlan-app/installations/new";
/// The refusal while the library already syncs some other way.
pub(crate) const LIBRARY_SYNCS_ELSEWHERE: &str =
    "Your library already syncs another way. Stop that first.";

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/library/github", get(status).post(connect))
        .route("/api/library/github/sync", post(sync_now))
}

/// The folder the library syncs through, if any.
fn library_folder() -> Option<PathBuf> {
    let share = share_settings_at(&settings_path(), &Scope::Library).ok()??;
    Some(share.folder.into())
}

/// The library's copy of its repository, and the repository.
pub(crate) fn connected() -> Option<(PathBuf, String)> {
    let folder = library_folder()?;
    let repository = library::repository_of(&folder)?;
    Some((folder, repository))
}

/// Stop keeping the library on GitHub: the person signed out. The pages, the
/// copy and the repository stay as they are.
pub(crate) fn stop() -> Result<(), ServerError> {
    if connected().is_some() {
        leave_at(&settings_path(), &Scope::Library)?;
    }
    Ok(())
}

async fn answer(
    state: &SharedState,
    problem: Option<FolderSyncProblem>,
) -> Result<Json<LibraryOnGithub>, ServerError> {
    let sign_in = state.read().await.github_sign_in.clone();
    tokio::task::spawn_blocking(move || {
        let login = sign_in.and_then(|sign_in| sign_in.status().login);
        let library = connected().map(|(folder, repository)| status_at(&folder, repository));
        let other_folder = library_folder().filter(|_| library.is_none());
        Json(LibraryOnGithub {
            suggested: login.map(|login| format!("{login}/{}", library::REPOSITORY)),
            create: CREATE.into(),
            allow: ALLOW.into(),
            library,
            other_folder: other_folder.map(|folder| folder.to_string_lossy().into_owned()),
            problem,
        })
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))
}

/// GET /api/library/github: where it stands, without asking GitHub.
pub async fn status(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<LibraryOnGithub>, ServerError> {
    only_the_person(&headers)?;
    answer(&state, None).await
}

/// POST /api/library/github: keep the library in this repository from now on,
/// and bring both sides together once. A repository that cannot be used is
/// answered with why, and nothing changed.
pub async fn connect(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<ConnectLibraryRequest>,
) -> Result<Json<LibraryOnGithub>, ServerError> {
    only_the_person(&headers)?;
    let suggested = answer(&state, None).await?.0.suggested;
    let named = request.repository.map(|name| name.trim().to_owned());
    let Some(repository) = named.filter(|name| !name.is_empty()).or(suggested) else {
        return answer(&state, Some(FolderSyncProblem::SignInAgain)).await;
    };
    if let Some(folder) = library_folder() {
        let same = library::repository_of(&folder)
            .is_some_and(|there| there.eq_ignore_ascii_case(&repository));
        if !same {
            return Err(ServerError::ValidationError(LIBRARY_SYNCS_ELSEWHERE.into()));
        }
    }
    // On its own, so that a page closed meanwhile does not end it halfway.
    let shared = state.clone();
    let problem = tokio::spawn(async move { first(&shared, repository).await })
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))??;
    answer(&state, problem).await
}

/// The first time on this computer. What another computer has put on GitHub
/// must be here before the library looks at the folder, or the library would
/// start a second one.
async fn first(
    state: &SharedState,
    repository: String,
) -> Result<Option<FolderSyncProblem>, ServerError> {
    let Some(sign_in) = state.read().await.github_sign_in.clone() else {
        return Ok(Some(FolderSyncProblem::SignInAgain));
    };
    let turn = TURN.lock().await;
    let root = wenlan_core::config::data_root();
    let path = match library::prepare(&root, &repository, &sign_in).await {
        Ok(path) => path,
        Err(pass) => return not_ready(pass),
    };
    let folder = Folder {
        path,
        holds: Holds::Library,
        repository,
        may_delete: MayDelete::default(),
    };
    match github_folder::sync_folder(&folder, &sign_in).await {
        Pass::Same { .. } => drop(turn),
        other => return not_ready(other),
    }
    library_with(state, &folder.path).await?;
    look(state, &folder.path, MayDelete::default()).await;
    Ok(None)
}

/// What a repository that is not ready means for the person.
fn not_ready(pass: Pass) -> Result<Option<FolderSyncProblem>, ServerError> {
    match pass {
        Pass::Stopped(problem) => Ok(Some(problem)),
        Pass::Later(why) | Pass::Failed(why) | Pass::Busy(why) => Err(ServerError::Upstream(why)),
        Pass::Same { .. } => Ok(None),
    }
}

/// One pass between the library and its folder.
async fn library_with(state: &SharedState, folder: &Path) -> Result<(), ServerError> {
    let request = SharedSyncRequest {
        folder: folder.to_string_lossy().into_owned(),
        host: None,
        member_id: None,
        member_name: None,
    };
    let _counts = crate::spaces_routes::shared_sync(state, Scope::Library, request).await?;
    Ok(())
}

/// POST /api/library/github/sync: bring both sides together now.
pub async fn sync_now(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<SyncLibraryRequest>,
) -> Result<Json<LibraryOnGithub>, ServerError> {
    only_the_person(&headers)?;
    let (folder, _) =
        connected().ok_or_else(|| ServerError::NotFound("the library is not on GitHub".into()))?;
    let shared = state.clone();
    tokio::spawn(async move {
        look(&shared, &folder, request.may_delete).await;
        library_with(&shared, &folder).await?;
        look(&shared, &folder, MayDelete::default()).await;
        Ok::<_, ServerError>(())
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    answer(&state, None).await
}

#[cfg(test)]
#[path = "github_library_routes_test.rs"]
mod github_library_routes_test;
