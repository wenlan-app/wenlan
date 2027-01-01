// SPDX-License-Identifier: Apache-2.0
//! `/api/library/github…`: the person's library in a private GitHub
//! repository of their own. The folder in between is Wenlan's own copy of the
//! repository (`wenlan_core::github_folder::library`); two loops that already
//! run keep it: the scheduler's, between the library and the folder, and
//! [`crate::github_folder_routes`], between the folder and GitHub.
//!
//! Only the person may connect or sync it, or use these routes; an AI tool
//! sees how it stands in `GET /api/shared` ([`stands`]). No answer holds page
//! text or a token.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use tokio::task::JoinHandle;
use wenlan_core::github_folder::library::{self, Which};
use wenlan_core::github_folder::Pass;
use wenlan_core::shared_space::{
    agree_to_library, leave_at, library_before_at, set_library_before_at, settings_path,
    share_settings_at, LibraryBefore, Scope,
};
use wenlan_types::github_folder::{
    ConnectLibraryRequest, FolderSyncProblem, FolderSyncState, FolderSyncStatus, LibraryOnGithub,
    MayDelete, SyncLibraryRequest,
};
use wenlan_types::github_sign_in::GithubSignInState;
use wenlan_types::shared_space::SharedSyncRequest;

use crate::error::ServerError;
use crate::github_folder_routes::{look_in_turn, only_the_person, status_at, turn};
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::SharedState;

/// Where the person makes `repository`, with its name and Private filled in.
fn create_at(repository: Option<&str>, login: Option<&str>) -> String {
    let (owner, name) = repository
        .and_then(|repository| repository.split_once('/'))
        .unwrap_or(("@me", library::REPOSITORY));
    let me = login.is_some_and(|login| login.eq_ignore_ascii_case(owner));
    let owner = if me { "@me" } else { owner };
    format!("https://github.com/new?name={name}&visibility=private&owner={owner}")
}
/// Where the person lets Wenlan use it.
const ALLOW: &str = "https://github.com/apps/wenlan-app/installations/new";
/// The refusal while the library already syncs some other way.
pub(crate) const LIBRARY_SYNCS_ELSEWHERE: &str =
    "Your library already syncs another way. Stop that first.";

/// How often the person stopped it. Bringing both sides together takes
/// minutes, and must not turn on again what was stopped meanwhile.
static STOPS: AtomicU64 = AtomicU64::new(0);
/// The first time under way, or the last one, if it ended without the library
/// on GitHub. It can end long after the box that started it was closed, and
/// Settings says it then. Nothing after a [`stop`].
static FIRST_TIME: Mutex<Option<FirstTime>> = Mutex::new(None);
/// The person stopped this or chose another repository. Do not bring the old
/// one back by itself until they sign in again.
static NOT_BY_ITSELF: AtomicBool = AtomicBool::new(false);

fn not_by_itself() -> bool {
    NOT_BY_ITSELF.load(Ordering::SeqCst)
        || library_before_at(&settings_path()).is_ok_and(|before| before.is_some_and(|b| b.away))
}

struct FirstTime {
    repository: String,
    /// Tells it apart from one that began later.
    number: u64,
    /// `None` while it is under way: sharing is not on yet, and can still be
    /// stopped.
    ended_with: Option<FolderSyncProblem>,
    /// When [`come_back`] tries it again by itself: only the one that was kept
    /// here before, when GitHub did not answer.
    again: Option<Again>,
}

/// The tries grow apart: a large library that fails each time is not fetched
/// anew every minute.
#[derive(Debug, Clone, Copy)]
struct Again {
    tries: u32,
    at: Instant,
}

impl Again {
    fn after(tries: u32) -> Self {
        let wait = Duration::from_secs(60) * 2u32.saturating_pow(tries.min(3));
        Self {
            tries: tries + 1,
            at: Instant::now() + wait,
        }
    }
}

fn first_time() -> MutexGuard<'static, Option<FirstTime>> {
    FIRST_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a first time is under way that nobody stopped.
fn starting() -> bool {
    first_time()
        .as_ref()
        .is_some_and(|first| first.ended_with.is_none())
}

/// Whether it is under way, or is tried again by itself.
fn on_its_way() -> bool {
    // A cloud folder ends a planned retry. A try that is running still counts,
    // so its Stop works as before.
    if library_folder().is_some() {
        if let Some(first) = first_time().as_mut() {
            first.again = None;
        }
    }
    first_time()
        .as_ref()
        .is_some_and(|first| first.ended_with.is_none() || first.again.is_some())
}

/// What is worth saying later. While the person connects it themselves, the
/// two others are steps they are still taking.
fn worth_saying(
    ended: &Result<Option<FolderSyncProblem>, ServerError>,
    by: By,
) -> Option<FolderSyncProblem> {
    match ended {
        Ok(Some(FolderSyncProblem::NotAllowed | FolderSyncProblem::SignInAgain))
            if by == By::ThePerson =>
        {
            None
        }
        Ok(problem) => problem.clone(),
        // The screen shows that other way by itself.
        Err(ServerError::ValidationError(said)) if said == LIBRARY_SYNCS_ELSEWHERE => None,
        Err(ServerError::Upstream(said)) => {
            Some(FolderSyncProblem::KeepsFailing { said: said.clone() })
        }
        Err(error) => Some(FolderSyncProblem::KeepsFailing {
            said: error.to_string(),
        }),
    }
}

/// Who starts a first time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    /// The person connects it.
    ThePerson,
    /// The person signed in again, and it was kept there before.
    SigningIn,
}

/// One first time, while it runs.
struct Starting {
    number: u64,
    /// How often this one was tried before.
    tries: u32,
}

impl Starting {
    fn now(repository: &str) -> Self {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let number = NUMBER.fetch_add(1, Ordering::SeqCst);
        let mut first = first_time();
        let before = first
            .take()
            .filter(|before| before.repository.eq_ignore_ascii_case(repository));
        let again = before.as_ref().and_then(|before| before.again);
        *first = Some(FirstTime {
            repository: repository.to_owned(),
            number,
            ended_with: None,
            again: None,
        });
        let tries = again.map_or(0, |again| again.tries);
        Self { number, tries }
    }

    /// Unless it was stopped, or another one began since.
    fn ended(&self, problem: Option<FolderSyncProblem>) {
        let mut first = first_time();
        if let Some(mine) = first.take_if(|first| first.number == self.number) {
            *first = problem.map(|problem| FirstTime {
                ended_with: Some(problem),
                ..mine
            });
        }
    }

    /// After [`Self::ended`]: [`come_back`] tries it once more later, if it
    /// is the one that was kept here before. If the read fails, the person
    /// connects by hand then.
    fn try_again(&self, login: &str) {
        if not_by_itself() {
            return;
        }
        let before = library_before_at(&settings_path());
        let mut first = first_time();
        let mine = first.as_mut().filter(|first| first.number == self.number);
        if let Some(mine) = mine.filter(|mine| match &before {
            Err(_) => false,
            Ok(None) => false,
            Ok(Some(before)) => {
                before.login.eq_ignore_ascii_case(login)
                    && before.repository.eq_ignore_ascii_case(&mine.repository)
            }
        }) {
            mine.again = Some(Again::after(self.tries));
        }
    }
}

impl Drop for Starting {
    /// Also when it broke off.
    fn drop(&mut self) {
        first_time().take_if(|first| first.number == self.number && first.ended_with.is_none());
    }
}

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

/// The repository whose copy this folder is. One of that shape anywhere but
/// in the data folder is not Wenlan's.
fn own(folder: &Path) -> Option<String> {
    let repository = library::repository_of(folder)?;
    let there = library::folder_for(&wenlan_core::config::data_root(), &repository)?;
    (there == folder).then_some(repository)
}

/// The library's copy of its repository, and the repository.
pub(crate) fn connected() -> Option<(PathBuf, String)> {
    let folder = library_folder()?;
    let repository = own(&folder)?;
    Some((folder, repository))
}

/// How the library stands with its repository, for anyone on this computer:
/// an AI tool can tell the person what is wrong. It cannot change it.
pub(crate) fn stands() -> Option<FolderSyncStatus> {
    connected().map(|(folder, repository)| status_at(&folder, repository))
}

/// Only the person starts it, and only here, where the repository is looked
/// at first. Nor does another folder take its place before they stop it.
pub(crate) fn not_a_way_in(folder: &str) -> Result<(), ServerError> {
    let folder = Path::new(folder);
    match connected() {
        Some((now, _)) if now == folder => Ok(()),
        Some(_) => Err(ServerError::ValidationError(LIBRARY_SYNCS_ELSEWHERE.into())),
        None if own(folder).is_some() => Err(ServerError::ValidationError(
            "Run `wenlan github library` to keep your library on GitHub.".into(),
        )),
        None => Ok(()),
    }
}

/// Whether the library is kept on GitHub, or is on its way there.
pub(crate) fn on_or_starting() -> bool {
    on_its_way() || connected().is_some()
}

/// Stop keeping the library on GitHub: the person stopped it, or this
/// computer was signed out. The pages, the copy and the repository stay as
/// they are. It does not come back by itself, unless the person signed out
/// here ([`SigningOut`]).
pub(crate) fn stop() -> Result<(), ServerError> {
    NOT_BY_ITSELF.store(true, Ordering::SeqCst);
    STOPS.fetch_add(1, Ordering::SeqCst);
    *first_time() = None;
    leave()?;
    remember(None);
    Ok(())
}

/// Taken before the person signs out here: what to remember of the library.
pub(crate) struct SigningOut {
    before: Option<LibraryBefore>,
    stops: u64,
}

impl SigningOut {
    /// Without a library on GitHub now, what was remembered before stays.
    pub(crate) fn of(login: Option<String>) -> Self {
        let stops = STOPS.load(Ordering::SeqCst);
        let before = match (login, connected()) {
            (Some(login), Some((_, repository))) => Some(LibraryBefore {
                login,
                repository,
                away: false,
            }),
            _ => library_before_at(&settings_path()).ok().flatten(),
        };
        Self { before, stops }
    }

    /// Once signed out, which is one [`stop`]. Another one meanwhile was the
    /// person's, and counts.
    pub(crate) fn done(self) {
        if STOPS.load(Ordering::SeqCst) == self.stops + 1 {
            remember(self.before);
        }
    }
}

/// Forget where the library was, and whether there was anything to forget:
/// the person stopped it while it was not on GitHub.
pub(crate) fn forget_before() -> bool {
    let known = library_before_at(&settings_path()).is_ok_and(|before| before.is_some());
    remember(None);
    *first_time() = None;
    known
}

/// Signing out or stopping does not fail over this: without it, the person
/// connects the library by hand.
fn remember(before: Option<LibraryBefore>) {
    if let Err(error) = set_library_before_at(&settings_path(), before) {
        tracing::warn!("[github] where the library was is not remembered: {error}");
    }
}

/// Where the library was kept when `login` signed out here.
fn repository_before(login: &str) -> Option<String> {
    let before = library_before_at(&settings_path()).ok()??;
    before
        .login
        .eq_ignore_ascii_case(login)
        .then_some(before.repository)
}

/// The person signed in just now: keep the library where it was kept when
/// they signed out here. The answer does not wait for it, but says it starts.
pub(crate) async fn signed_in(state: &SharedState) {
    NOT_BY_ITSELF.store(false, Ordering::SeqCst);
    if let Ok(Some(mut before)) = library_before_at(&settings_path()) {
        if before.away {
            before.away = false;
            remember(Some(before));
        }
    }
    bring_back(state).await;
}

async fn bring_back(state: &SharedState) {
    let since = STOPS.load(Ordering::SeqCst);
    if not_by_itself() {
        return;
    }
    let sign_in = state.read().await.github_sign_in.clone();
    let login = sign_in.and_then(|sign_in| sign_in.status().login);
    let before = login.and_then(|login| repository_before(&login));
    let Some(repository) = before else {
        return;
    };
    if library_folder().is_none() && !starting() {
        start(state, repository, By::SigningIn, since, None);
    }
}

/// Once a minute: what [`signed_in`] started and GitHub did not answer, or
/// what a restart cut off, is tried again until the library is back. One that
/// ended with something for the person to settle waits for them.
pub(crate) async fn come_back(state: &SharedState) {
    let waits = first_time()
        .as_ref()
        .is_some_and(|first| first.again.is_none_or(|again| Instant::now() < again.at));
    let signed_in_here = match state.read().await.github_sign_in.clone() {
        Some(sign_in) => sign_in.status().state == GithubSignInState::SignedIn,
        None => false,
    };
    if !waits && signed_in_here && !not_by_itself() {
        bring_back(state).await;
    }
}

fn leave() -> Result<(), ServerError> {
    if connected().is_some() {
        leave_at(&settings_path(), &Scope::Library)?;
    }
    Ok(())
}

/// `asked` is the repository the person named just now, and why it cannot be
/// used.
async fn answer(
    state: &SharedState,
    asked: Option<(Option<String>, FolderSyncProblem)>,
) -> Result<Json<LibraryOnGithub>, ServerError> {
    let sign_in = state.read().await.github_sign_in.clone();
    let of_the_account = crate::account_routes::repository_of_the_account(state).await;
    tokio::task::spawn_blocking(move || {
        let login = sign_in.and_then(|sign_in| sign_in.status().login);
        let before = login.as_deref().and_then(repository_before);
        let library = connected().map(|(folder, repository)| status_at(&folder, repository));
        let other_folder = library_folder().filter(|_| library.is_none());
        let nowhere = library.is_none() && other_folder.is_none();
        // The one the person's other computers have, then the one it was in
        // here.
        let usual = login.as_ref().map(|login| {
            of_the_account
                .or(before)
                .unwrap_or_else(|| format!("{login}/{}", library::REPOSITORY))
        });
        let waits = asked.is_none() && on_its_way();
        let (tried, problem) = match asked {
            Some((repository, problem)) => (repository, Some(problem)),
            None => first_time()
                .as_ref()
                .filter(|_| nowhere)
                .map(|first| (first.repository.clone(), first.ended_with.clone()))
                // One the person named that holds other files is no
                // suggestion.
                .filter(|(repository, problem)| {
                    *problem != Some(FolderSyncProblem::HoldsOtherFiles)
                        || usual.as_ref() == Some(repository)
                })
                .map_or((None, None), |(repository, problem)| {
                    (Some(repository), problem)
                }),
        };
        let starting = tried.is_some() && waits;
        let suggested = usual.map(|usual| tried.unwrap_or(usual));
        Json(LibraryOnGithub {
            create: create_at(suggested.as_deref(), login.as_deref()),
            suggested,
            allow: ALLOW.into(),
            starting,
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
    let together = request.bring_together;
    let named = request.repository.map(|name| name.trim().to_owned());
    let Some(repository) = named.filter(|name| !name.is_empty()).or(suggested) else {
        return answer(&state, Some((None, FolderSyncProblem::SignInAgain))).await;
    };
    if library_folder().is_some() {
        let same = connected().is_some_and(|(_, there)| there.eq_ignore_ascii_case(&repository));
        if !same {
            return Err(ServerError::ValidationError(LIBRARY_SYNCS_ELSEWHERE.into()));
        }
    } else {
        not_beside_another(&repository)?;
    }
    let another = match library_before_at(&settings_path()) {
        Err(_) => true,
        Ok(None) => false,
        Ok(Some(mut before)) => {
            let another = !before.repository.eq_ignore_ascii_case(&repository);
            if before.away != another {
                before.away = another;
                remember(Some(before));
            }
            another
        }
    };
    NOT_BY_ITSELF.store(another, Ordering::SeqCst);
    let since = STOPS.load(Ordering::SeqCst);
    let problem = start(&state, repository.clone(), By::ThePerson, since, together)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))??;
    answer(&state, problem.map(|problem| (Some(repository), problem))).await
}

/// One that is on its way, or waits for GitHub, is stopped first. Then a
/// repository that cannot be used leaves everything as it was.
fn not_beside_another(repository: &str) -> Result<(), ServerError> {
    let there = first_time()
        .as_ref()
        .filter(|first| first.ended_with.is_none() || first.again.is_some())
        .map(|first| first.repository.clone())
        .filter(|there| !there.eq_ignore_ascii_case(repository));
    there.map_or(Ok(()), |there| {
        Err(ServerError::ValidationError(format!(
            "Your library is on its way to github.com/{there}. Stop that first."
        )))
    })
}

/// A first time, on its own, so that a page closed meanwhile does not end it
/// halfway. It is under way, and can be stopped, once this returns.
fn start(
    state: &SharedState,
    repository: String,
    by: By,
    since: u64,
    together: Option<String>,
) -> JoinHandle<Result<Option<FolderSyncProblem>, ServerError>> {
    let starting = Starting::now(&repository);
    let state = state.clone();
    tokio::spawn(async move {
        let ended = first(&state, &repository, by, since, together).await;
        // Signing in again tells the account nothing new: it may know by now
        // that the other computers have it elsewhere.
        if by == By::ThePerson && matches!(ended, Ok(None)) && connected().is_some() {
            crate::account_routes::library_is(&state, &repository).await;
        }
        starting.ended(worth_saying(&ended, by));
        if matches!(ended, Err(ServerError::Upstream(_))) {
            let sign_in = state.read().await.github_sign_in.clone();
            if let Some(login) = sign_in.and_then(|sign_in| sign_in.status().login) {
                starting.try_again(&login);
            }
        }
        ended
    })
}

/// The first time on this computer. What another computer has put on GitHub
/// must be here before the library looks at the folder, or the library would
/// start a second one. Two libraries that never met wait for the person's yes
/// to the one that is there (`together`): nothing was sent by then.
async fn first(
    state: &SharedState,
    repository: &str,
    by: By,
    since: u64,
    together: Option<String>,
) -> Result<Option<FolderSyncProblem>, ServerError> {
    let Some(sign_in) = state.read().await.github_sign_in.clone() else {
        return Ok(Some(FolderSyncProblem::SignInAgain));
    };
    let Some(login) = sign_in.status().login else {
        return Ok(Some(FolderSyncProblem::SignInAgain));
    };
    let _turn = turn().await;
    let current = state.read().await.github_sign_in.clone();
    // A linked folder can hold the turn for long, and nothing may leave this
    // computer after a stop.
    let wanted = || STOPS.load(Ordering::SeqCst) == since;
    if !wanted() {
        return Ok(None);
    }
    let current_login = current.as_ref().and_then(|sign_in| {
        let status = sign_in.status();
        (status.state == GithubSignInState::SignedIn)
            .then_some(status.login)
            .flatten()
    });
    if !current_login.is_some_and(|current| login.eq_ignore_ascii_case(&current)) {
        return Ok(None);
    }
    if by == By::SigningIn {
        let before = current
            .as_ref()
            .and_then(|sign_in| sign_in.status().login)
            .and_then(|login| repository_before(&login));
        if !before.is_some_and(|before| before.eq_ignore_ascii_case(repository)) {
            return Ok(None);
        }
    }
    let Some(sign_in) = current else {
        return Ok(None);
    };
    let root = wenlan_core::config::data_root();
    let folder = library::folder_for(&root, repository)
        .ok_or_else(|| ServerError::Internal("the repository has no folder".into()))?;
    let settings = settings_path();
    if let Some(library) = together {
        agree_to_library(&settings, &folder, &library).await?;
    }
    let which = library::which_at_first(&settings, &folder).await;
    let sync = |which| {
        library::sync(
            &root,
            repository,
            MayDelete::default(),
            which,
            &sign_in,
            &wanted,
        )
    };
    let mut pass = sync(which).await;
    if starts_anew(&pass, by) {
        pass = sync(Which::New).await;
    }
    loop {
        if let Some(ended) = not_the_same(pass) {
            return ended;
        }
        if let Some(two) = crate::spaces_routes::meet(state, &folder).await? {
            return Ok(Some(FolderSyncProblem::TwoLibraries(two)));
        }
        let db = state.read().await.db.clone();
        let name = crate::spaces_routes::shared_member_name(
            &db.ok_or(ServerError::DbNotInitialized)?,
            None,
        )
        .await?;
        let begun = library::begin(&root, repository, &settings, &name, &sign_in, &wanted).await;
        if !wanted() {
            leave()?;
            return Ok(None);
        }
        // Another computer began its library there at the same moment. The
        // person is asked about that one.
        if begun != Pass::Stopped(FolderSyncProblem::TakenBackOnGithub) {
            if let Some(ended) = not_the_same(begun) {
                return ended;
            }
            break;
        }
        pass = sync(Which::New).await;
    }
    library_with(state, &folder, since).await?;
    look_in_turn(state, &folder, MayDelete::default(), Which::Here).await;
    Ok(None)
}

/// What a first time ends with, unless both sides are the same now.
fn not_the_same(pass: Pass) -> Option<Result<Option<FolderSyncProblem>, ServerError>> {
    match pass {
        Pass::Same { .. } => None,
        Pass::Stopped(problem) => Some(Ok(Some(problem))),
        Pass::Later(why) | Pass::Failed(why) | Pass::Busy(why) => {
            Some(Err(ServerError::Upstream(why)))
        }
    }
}

/// A copy left from before says nothing about what the person wants when they
/// connect it. Signing in is no such yes: what they took back on GitHub, such
/// as a password, is not sent again before they say so.
fn starts_anew(pass: &Pass, by: By) -> bool {
    let asks = matches!(
        pass,
        Pass::Stopped(FolderSyncProblem::ManyGone { .. } | FolderSyncProblem::TakenBackOnGithub)
    );
    asks && by == By::ThePerson
}

/// One pass between the library and its folder, unless the person stopped it
/// since then: the pass itself would start it again.
async fn library_with(state: &SharedState, folder: &Path, since: u64) -> Result<(), ServerError> {
    let stopped = || STOPS.load(Ordering::SeqCst) != since;
    if stopped() {
        return Ok(());
    }
    // The person may have chosen another folder meanwhile.
    if library_folder().is_some_and(|now| now != folder) {
        return Err(ServerError::ValidationError(LIBRARY_SYNCS_ELSEWHERE.into()));
    }
    let request = SharedSyncRequest {
        folder: folder.to_string_lossy().into_owned(),
        host: None,
        member_id: None,
        member_name: None,
        bring_together: None,
    };
    let done = crate::spaces_routes::shared_sync(state, Scope::Library, request).await;
    if stopped() {
        return leave();
    }
    done.map(|_counts| ())
}

/// POST /api/library/github/sync: bring both sides together now.
pub async fn sync_now(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<SyncLibraryRequest>,
) -> Result<Json<LibraryOnGithub>, ServerError> {
    only_the_person(&headers)?;
    let since = STOPS.load(Ordering::SeqCst);
    let (folder, repository) =
        connected().ok_or_else(|| ServerError::NotFound("the library is not on GitHub".into()))?;
    let shared = state.clone();
    // Starting again from what GitHub has sends the library there again, with
    // what was taken back. Only a person who was told of it says yes to that.
    let taken_back =
        |status: &FolderSyncStatus| status.problem == Some(FolderSyncProblem::TakenBackOnGithub);
    let was_told = taken_back(&status_at(&folder, repository.clone()));
    tokio::spawn(async move {
        let _turn = turn().await;
        look_in_turn(&shared, &folder, request.may_delete, Which::Here).await;
        let mut now = status_at(&folder, repository.clone());
        if was_told && taken_back(&now) {
            look_in_turn(&shared, &folder, MayDelete::default(), Which::New).await;
            now = status_at(&folder, repository);
        }
        // Not after a stop: the library must not write over what the person
        // is being asked about.
        if now.state == FolderSyncState::Synced {
            library_with(&shared, &folder, since).await?;
            look_in_turn(&shared, &folder, MayDelete::default(), Which::Here).await;
        }
        Ok::<_, ServerError>(())
    })
    .await
    .map_err(|e| ServerError::Internal(e.to_string()))??;
    answer(&state, None).await
}

#[cfg(test)]
#[path = "github_library_routes_test.rs"]
mod github_library_routes_test;
