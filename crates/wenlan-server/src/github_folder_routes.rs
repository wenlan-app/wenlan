// SPDX-License-Identifier: Apache-2.0
//! Keeping connected notes folders the same as their GitHub repositories: the
//! background loop, and the person's own steps. The work on one folder lives
//! in `wenlan_core::github_folder`.
//!
//! The loop is apart from the scheduler's, which copies notes between a
//! linked folder and the pages: a slow network must not hold that up.
//! Connecting, stopping and looking now are the person's own.
//!
//! The library on GitHub ([`crate::github_library_routes`]) is one more
//! folder of the same loop.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use wenlan_core::error::WenlanError;
use wenlan_core::github_folder::{self, library, Folder, Holds, Pass};
use wenlan_core::linked_vault::LinkedVault;
use wenlan_types::github_folder::{
    ConnectFolderRequest, FolderOnGithub, FolderSyncProblem, FolderSyncState, FolderSyncStatus,
    FoldersOnGithubResponse, MayDelete, SyncFolderRequest,
};
use wenlan_types::responses::LinkedVaultsResponse;

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::SharedState;

/// How often the connected folders are looked at.
const TICK: Duration = Duration::from_secs(60);
/// After Git failed this many times in a row the person is told why.
const TELL_AFTER: u32 = 3;
/// After a file changed just before each look this many times in a row, too.
const TELL_BUSY_AFTER: u32 = 30;
/// A transfer that fails each time can be a large one, so the looks grow
/// apart: twice as far each time, up to this.
const LONGEST_WAIT: Duration = Duration::from_secs(30 * 60);

/// The refusal for anyone but the person.
pub(crate) const SYNC_NEEDS_THE_PERSON: &str =
    "Only you can connect a folder to GitHub or stop it. An AI tool cannot do it for you.";

/// What the last look at each folder found. Not kept across a restart: the
/// first look comes within a minute.
static LAST: Mutex<BTreeMap<PathBuf, Last>> = Mutex::new(BTreeMap::new());
/// One folder at a time, and never the same one twice at once.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The turn, for work that takes more than one look.
pub(crate) async fn turn() -> tokio::sync::MutexGuard<'static, ()> {
    TURN.lock().await
}

#[derive(Debug, Clone)]
struct Last {
    repository: String,
    state: FolderSyncState,
    problem: Option<FolderSyncProblem>,
    synced_at: Option<i64>,
    /// When something last came from GitHub, in milliseconds.
    received_at: Option<i64>,
    kept_both: Vec<String>,
    /// How often in a row Git failed, here or at GitHub, and how often a file
    /// was being written.
    failed: u32,
    busy: u32,
    /// Not looked at by itself before this.
    next: Option<Instant>,
}

impl Last {
    fn new(repository: String) -> Self {
        Self {
            repository,
            state: FolderSyncState::NotYet,
            problem: None,
            synced_at: None,
            received_at: None,
            kept_both: Vec::new(),
            failed: 0,
            busy: 0,
            next: None,
        }
    }

    fn after(&mut self, pass: Pass, folder: &str) {
        self.problem = None;
        self.next = None;
        match &pass {
            Pass::Failed(_) | Pass::Stopped(FolderSyncProblem::SendRefused { .. }) => {
                self.failed = self.failed.saturating_add(1);
                let wait = TICK * 2u32.saturating_pow(self.failed.min(10));
                self.next = Some(Instant::now() + wait.min(LONGEST_WAIT));
            }
            Pass::Busy(_) => self.busy = self.busy.saturating_add(1),
            // Offline says nothing about either.
            Pass::Later(_) => {}
            Pass::Same { .. } | Pass::Stopped(_) => (self.failed, self.busy) = (0, 0),
        }
        let problem = match pass {
            Pass::Same {
                sent,
                received,
                kept,
            } => {
                self.kept_both = kept;
                if sent + received > 0 {
                    tracing::info!("[github-folder] {folder}: sent {sent}, received {received}");
                }
                self.state = FolderSyncState::Synced;
                self.synced_at = Some(chrono::Utc::now().timestamp());
                if received > 0 {
                    self.received_at = Some(chrono::Utc::now().timestamp_millis());
                }
                return;
            }
            Pass::Stopped(problem) => problem,
            Pass::Failed(said) if self.failed >= TELL_AFTER => {
                FolderSyncProblem::KeepsFailing { said }
            }
            Pass::Busy(file) if self.busy >= TELL_BUSY_AFTER => {
                FolderSyncProblem::KeepsChanging { file }
            }
            Pass::Later(why) | Pass::Failed(why) | Pass::Busy(why) => {
                tracing::debug!("[github-folder] {folder}: later: {why}");
                self.state = FolderSyncState::Later;
                return;
            }
        };
        if self.state != FolderSyncState::Stopped {
            tracing::info!("[github-folder] {folder} waits for the person");
        }
        self.state = FolderSyncState::Stopped;
        self.problem = Some(problem);
    }
}

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/linked-vaults/github", get(on_github).post(connect))
        .route("/api/linked-vaults/github/sync", post(sync_now))
}

/// Where a linked folder stands with GitHub; `None` when it is not connected.
pub(crate) fn status_of(link: &LinkedVault) -> Option<FolderSyncStatus> {
    Some(status_at(&link.path, link.github.clone()?))
}

/// What the last look at the folder at `path` found.
pub(crate) fn status_at(path: &Path, repository: String) -> FolderSyncStatus {
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let last = last.get(path).filter(|last| last.repository == repository);
    FolderSyncStatus {
        state: last.map_or(FolderSyncState::NotYet, |last| last.state),
        problem: last.and_then(|last| last.problem.clone()),
        synced_at: last.and_then(|last| last.synced_at),
        kept_both: last.map_or_else(Vec::new, |last| {
            // Gone once the person has settled it.
            let there = |file: &&String| path.join(file).exists();
            last.kept_both.iter().filter(there).cloned().collect()
        }),
        repository,
    }
}

/// When something last came from GitHub into the folder at `path`, in
/// milliseconds since the epoch.
pub(crate) fn received_at(path: &Path) -> Option<i64> {
    let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    last.get(path)?.received_at
}

/// Start looking at the connected folders every minute.
pub fn keep_folders_the_same(
    shared: SharedState,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = shutdown.changed() => {}
            }
            if *shutdown.borrow() {
                return;
            }
            for folder in connected().await {
                if !waits(&folder) {
                    look(&shared, &folder.path, MayDelete::default()).await;
                }
            }
        }
    });
}

/// Whether the last look failed so recently that the next one can wait.
fn waits(folder: &Folder) -> bool {
    let all = LAST.lock().unwrap_or_else(|e| e.into_inner());
    all.get(&folder.path)
        .filter(|last| last.repository == folder.repository)
        .and_then(|last| last.next)
        .is_some_and(|next| Instant::now() < next)
}

/// Every folder kept the same as a repository: the linked ones, and the
/// library's.
async fn connected() -> Vec<Folder> {
    tokio::task::spawn_blocking(|| {
        let links = wenlan_core::config::load_config().linked_vaults;
        let folder = |path, holds, repository| Folder {
            path,
            holds,
            repository,
            may_delete: MayDelete::default(),
        };
        let notes = links
            .into_iter()
            .filter_map(|link| Some(folder(link.path, Holds::Notes, link.github?)));
        let library = crate::github_library_routes::connected()
            .map(|(path, repository)| folder(path, Holds::Library, repository));
        notes.chain(library).collect()
    })
    .await
    .unwrap_or_default()
}

/// One pass over a folder, and what it found.
async fn look(shared: &SharedState, path: &Path, may_delete: MayDelete) {
    let _turn = turn().await;
    look_in_turn(shared, path, may_delete, library::Which::Here).await;
}

/// [`look`] by whoever has the [`turn`]. `which` is for the library's folder.
pub(crate) async fn look_in_turn(
    shared: &SharedState,
    path: &Path,
    may_delete: MayDelete,
    which: library::Which,
) {
    // Read only now: the person may have stopped it while this waited.
    let Some(folder) = connected().await.into_iter().find(|f| f.path == path) else {
        return;
    };
    let folder = Folder {
        may_delete,
        ..folder
    };
    let holds_the_library = folder.holds == Holds::Notes
        && crate::github_library_routes::connected()
            .is_some_and(|(_, library)| library.eq_ignore_ascii_case(&folder.repository));
    let sign_in = shared.read().await.github_sign_in.clone();
    let pass = match sign_in {
        // Also before GitHub shows that it does, and whatever the branch.
        _ if holds_the_library => Pass::Stopped(FolderSyncProblem::HoldsLibrary),
        Some(sign_in) if folder.holds == Holds::Library => {
            let root = wenlan_core::config::data_root();
            library::sync(&root, &folder.repository, may_delete, which, &sign_in).await
        }
        Some(sign_in) => github_folder::sync_folder(&folder, &sign_in).await,
        None => Pass::Stopped(FolderSyncProblem::SignInAgain),
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut all = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let last = all
        .entry(folder.path)
        .or_insert_with(|| Last::new(folder.repository.clone()));
    if last.repository != folder.repository {
        *last = Last::new(folder.repository);
    }
    last.after(pass, &name);
}

pub(crate) fn only_the_person(headers: &HeaderMap) -> Result<(), ServerError> {
    if crate::memory_routes::caller_is_person(headers) {
        return Ok(());
    }
    Err(ServerError::ValidationError(SYNC_NEEDS_THE_PERSON.into()))
}

/// POST /api/linked-vaults/github: connect a linked folder to the repository
/// it already belongs to, or stop. Stopping leaves both sides as they are; a
/// transfer already under way still finishes.
pub async fn connect(
    headers: HeaderMap,
    Json(request): Json<ConnectFolderRequest>,
) -> Result<Json<LinkedVaultsResponse>, ServerError> {
    only_the_person(&headers)?;
    let path = PathBuf::from(request.path.trim());
    changed(
        move |link| {
            link.github = if request.on {
                Some(repository_of(&link.path)?)
            } else {
                None
            };
            Ok(())
        },
        path,
    )
    .await
}

/// GET /api/linked-vaults/github: the linked folders that could be connected
/// or are, read from the folders themselves.
pub async fn on_github() -> Result<Json<FoldersOnGithubResponse>, ServerError> {
    let folders = tokio::task::spawn_blocking(|| {
        let links = wenlan_core::config::load_config().linked_vaults;
        let found = links.into_iter().filter_map(|link| {
            Some(FolderOnGithub {
                repository: repository_of(&link.path).ok()?,
                path: link.path.to_string_lossy().into_owned(),
            })
        });
        found.collect()
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))?;
    Ok(Json(FoldersOnGithubResponse { folders }))
}

/// The repository on GitHub a folder already belongs to.
fn repository_of(folder: &Path) -> Result<String, WenlanError> {
    wenlan_core::repo_wiki::origin_url(folder)
        .and_then(|url| wenlan_core::repo_wiki::github_slug(&url))
        .ok_or_else(|| WenlanError::Validation("folder_is_not_on_github".into()))
}

/// Change one linked folder in the settings, and answer with all of them.
async fn changed(
    change: impl FnOnce(&mut LinkedVault) -> Result<(), WenlanError> + Send + 'static,
    path: PathBuf,
) -> Result<Json<LinkedVaultsResponse>, ServerError> {
    let response = tokio::task::spawn_blocking(move || {
        wenlan_core::config::update_config(|cfg| {
            let link = cfg
                .linked_vaults
                .iter_mut()
                .find(|link| link.path == path)
                .ok_or_else(|| WenlanError::NotFound("linked_vault_not_found".into()))?;
            change(link)?;
            Ok(crate::knowledge_routes::linked_vaults_response(cfg, None))
        })
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    Ok(Json(response))
}

/// POST /api/linked-vaults/github/sync: look at a connected folder now, and
/// answer with where it stands.
pub async fn sync_now(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<SyncFolderRequest>,
) -> Result<Json<LinkedVaultsResponse>, ServerError> {
    only_the_person(&headers)?;
    let path = PathBuf::from(request.path.trim());
    let folder = connected()
        .await
        .into_iter()
        .find(|folder| folder.path == path && folder.holds == Holds::Notes)
        .ok_or_else(|| ServerError::NotFound("linked_vault_not_connected".into()))?;
    // On its own, so that a page closed meanwhile does not end the turn while
    // Git is still at work on the folder.
    tokio::spawn(async move { look(&state, &folder.path, request.may_delete).await })
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?;
    changed(|_| Ok(()), path).await
}

#[cfg(test)]
#[path = "github_folder_routes_test.rs"]
pub(crate) mod github_folder_routes_test;
