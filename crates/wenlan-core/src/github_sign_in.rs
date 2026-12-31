// SPDX-License-Identifier: Apache-2.0
//! The person's own GitHub sign-in, for keeping a notes folder the same as
//! its repository. (Signing in to a team server is `team_auth`, elsewhere.)
//!
//! It is GitHub's device flow with the "Wenlan App" GitHub App: the person
//! types a short code on github.com, and picks there which repositories
//! Wenlan may use. The app has no secret, so nothing here needs one.
//!
//! What is kept, and where: the two tokens and the GitHub name, in
//! [`FILE_NAME`] in the data folder, readable by this account only, like the
//! person key beside it. A folder that cannot keep a file private gets no
//! sign-in. The tokens are never put in the settings, a log, a command line
//! or an answer of the daemon.
//!
//! The access token lasts eight hours. Its refresh token works once, and
//! using it ends the old access token at once. So all use goes through
//! [`GithubSignIn::lease`]: one caller at a time, renewed only before the
//! token is handed out, and the new pair is saved before it is used.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use wenlan_types::github_sign_in::{GithubSignInProblem, GithubSignInState, GithubSignInStatus};

/// The "Wenlan App" GitHub App. Public: it names the app and proves nothing.
const CLIENT_ID: &str = "Iv23lilRN6qFB93QJ29m";
/// The page where the person types the short code. Fixed here, so an answer
/// can never send the person to another address.
const CODE_PAGE: &str = "https://github.com/login/device";
/// Where the person picks the repositories Wenlan may use.
pub const ALLOW_PAGE: &str = "https://github.com/apps/wenlan-app/installations/new";
/// The file in the data folder.
pub const FILE_NAME: &str = "github-sign-in.json";
/// A token with less time left than this is renewed before it is handed out,
/// so it does not end while a Git command uses it.
const RENEW_BEFORE_SECS: i64 = 15 * 60;
/// How long GitHub may take to answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(30);
/// How long GitHub may take to give the picture. Signing in waits for it.
const PICTURE_WAIT: Duration = Duration::from_secs(5);
/// The largest picture kept. GitHub is asked for a small one.
const LARGEST_PICTURE: usize = 100 * 1024;
/// Seconds between two checks when GitHub names none.
const CHECK_EVERY: u64 = 5;

/// The GitHub addresses. Always [`GithubUrls::default`] outside tests, which
/// point them at a local stand-in.
#[derive(Debug, Clone)]
pub struct GithubUrls {
    pub device_code: String,
    pub token: String,
    /// The API, without a slash at the end.
    pub api: String,
    /// What the address of a person's picture must start with.
    pub pictures: String,
}

impl Default for GithubUrls {
    fn default() -> Self {
        Self {
            device_code: "https://github.com/login/device/code".into(),
            token: "https://github.com/login/oauth/access_token".into(),
            api: "https://api.github.com".into(),
            pictures: "https://avatars.githubusercontent.com/".into(),
        }
    }
}

/// Why the sign-in could not be used. The text never holds a token.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GithubError {
    #[error("You are not signed in to GitHub.")]
    SignedOut,
    #[error("GitHub no longer accepts this sign-in. Sign in again.")]
    SignInAgain,
    /// Nothing is known to be wrong with the sign-in: try later.
    #[error("GitHub did not answer as expected ({0}). Try again later.")]
    TryLater(String),
    #[error("The GitHub sign-in could not be saved: {0}")]
    NotSaved(String),
    #[error("The GitHub sign-in could not be deleted: {0}")]
    NotDeleted(String),
}

/// What GitHub says about a repository, asked signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryAccess {
    /// Only people it is shared with can read it, and Wenlan may use it.
    Private,
    /// Others can read it: everyone, or a whole company.
    NotPrivate,
    /// Not there, or the person did not allow Wenlan on it. GitHub does not
    /// say which.
    NotAllowed,
    /// It has another name or owner now.
    Moved,
}

/// A token, hidden from debug output.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Secret(String);

impl Secret {
    /// For a header or a request's body. Never log it.
    pub(crate) fn show(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<hidden>")
    }
}

/// Both tokens, and when the first ends, in seconds since the epoch. When the
/// refresh token ends is GitHub's to say: this computer's clock can be wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Tokens {
    access: Secret,
    access_ends: i64,
    refresh: Secret,
    /// The access token was shown to someone else, and is to be replaced.
    #[serde(default)]
    shown: bool,
}

/// When the person signed in. It counts for a while and not for days, also
/// when the computer slept or its clock was set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JustNow {
    pub(crate) at: Instant,
    wall: i64,
}

impl JustNow {
    const LASTS: Duration = Duration::from_secs(10 * 60);

    pub(crate) fn new() -> Self {
        Self {
            at: Instant::now(),
            wall: chrono::Utc::now().timestamp(),
        }
    }

    pub(crate) fn counts(&self) -> bool {
        let wall = chrono::Utc::now().timestamp() - self.wall;
        self.at.elapsed() < Self::LASTS && wall.unsigned_abs() < Self::LASTS.as_secs()
    }

    #[cfg(test)]
    pub(crate) fn before_a_sleep() -> Self {
        let mut then = Self::new();
        then.wall -= Self::LASTS.as_secs() as i64;
        then
    }
}

/// Who signed in, as GitHub shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Person {
    login: String,
    /// The name they gave there, if any.
    name: Option<String>,
    /// Their picture as a `data:` address, so showing it asks nobody.
    picture: Option<String>,
}

/// What the file holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    person: Person,
    /// `None` once GitHub refused them: the person must sign in again.
    tokens: Option<Tokens>,
}

/// A short code the person has not used yet.
#[derive(Debug)]
struct Pending {
    /// Tells this code from a later one, or from none after a sign-out.
    id: u64,
    device_code: Secret,
    user_code: String,
    ends: Instant,
    every: Duration,
    next_check: Instant,
    /// A check is on its way to GitHub.
    asking: bool,
    /// GitHub gave the tokens, but not yet whose they are.
    granted: Option<Tokens>,
}

#[derive(Debug, Default)]
struct Inner {
    saved: Option<Saved>,
    /// The file does not hold `saved` yet: writing it failed.
    unsaved: bool,
    pending: Option<Pending>,
    /// A code became a sign-in, and nobody took note of it yet.
    new: Option<JustNow>,
    problem: Option<GithubSignInProblem>,
    /// Goes up with every new code asked for and every sign-out, so an answer
    /// that comes late knows it is no longer wanted.
    last_id: u64,
}

/// The one place that holds the GitHub sign-in of this daemon.
#[derive(Debug)]
pub struct GithubSignIn {
    root: PathBuf,
    urls: GithubUrls,
    client: reqwest::Client,
    /// Never held across an `.await`.
    inner: Mutex<Inner>,
    /// Whoever holds it uses the token. A renewal needs it too.
    turn: Arc<tokio::sync::Mutex<()>>,
}

/// The token, for as long as this is held: nothing renews it meanwhile.
#[derive(Debug)]
pub struct Lease {
    token: Secret,
    _turn: tokio::sync::OwnedMutexGuard<()>,
}

impl Lease {
    /// For the `Authorization` header or a Git credential. Never log it or
    /// put it in a command line.
    pub fn token(&self) -> &str {
        &self.token.0
    }
}

impl GithubSignIn {
    /// The sign-in saved in the data folder `root`, or none.
    pub fn open(root: &Path, urls: GithubUrls) -> Result<Arc<Self>, GithubError> {
        let client = reqwest::Client::builder()
            .user_agent("wenlan")
            .timeout(ANSWER_LIMIT)
            // A redirect could take the token to another address.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| GithubError::TryLater(plain(&error)))?;
        // Left by a daemon that was stopped while it saved.
        crate::person_key::remove_unfinished(root, FILE_NAME);
        Ok(Arc::new(Self {
            root: root.to_path_buf(),
            urls,
            client,
            inner: Mutex::new(Inner {
                saved: read(root),
                ..Inner::default()
            }),
            turn: Arc::default(),
        }))
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Where the sign-in stands, without asking GitHub.
    pub fn status(&self) -> GithubSignInStatus {
        let mut inner = self.inner();
        let ended = |pending: &Pending| {
            pending.granted.is_none() && !pending.asking && Instant::now() >= pending.ends
        };
        if inner.pending.as_ref().is_some_and(ended) {
            inner.pending = None;
            inner.problem = Some(GithubSignInProblem::CodeExpired);
        }
        let mut status = GithubSignInStatus {
            state: match &inner.saved {
                None => GithubSignInState::SignedOut,
                Some(saved) if saved.tokens.is_none() => GithubSignInState::SignInAgain,
                Some(_) => GithubSignInState::SignedIn,
            },
            login: None,
            name: None,
            picture: None,
            code: None,
            open: None,
            expires_in: None,
            check_every: None,
            problem: inner.problem,
        };
        if let Some(saved) = &inner.saved {
            let person = saved.person.clone();
            status.login = Some(person.login);
            status.name = person.name;
            status.picture = person.picture;
        }
        if let Some(pending) = &inner.pending {
            status.state = GithubSignInState::Waiting;
            status.code = Some(pending.user_code.clone());
            status.open = Some(CODE_PAGE.into());
            status.expires_in = Some(
                pending
                    .ends
                    .saturating_duration_since(Instant::now())
                    .as_secs(),
            );
            status.check_every = Some(pending.every.as_secs());
        }
        status
    }

    /// Ask GitHub for a short code. One asked for earlier stops counting; a
    /// sign-in that is already there stays until the new one works.
    pub async fn start(&self) -> Result<GithubSignInStatus, GithubError> {
        // Said now, not after the person has typed the code.
        crate::person_key::keeps_files_private(&self.root)
            .map_err(|error| GithubError::NotSaved(error.to_string()))?;
        #[derive(Deserialize)]
        struct Code {
            device_code: String,
            user_code: String,
            expires_in: u64,
            interval: Option<u64>,
        }
        let id = {
            let mut inner = self.inner();
            inner.last_id += 1;
            inner.last_id
        };
        let answer = self
            .post(&self.urls.device_code, &[("client_id", CLIENT_ID)])
            .await?;
        let code: Code = match answer {
            Answer::Good(value) => serde_json::from_value(value)
                .map_err(|_| GithubError::TryLater("no code in the answer".into()))?,
            Answer::Refused { error, .. } => return Err(GithubError::TryLater(error)),
        };
        let now = Instant::now();
        let every = Duration::from_secs(code.interval.unwrap_or(CHECK_EVERY).min(60));
        {
            let mut inner = self.inner();
            if inner.last_id != id {
                // Signed out, or asked for another code, meanwhile.
                drop(inner);
                return Ok(self.status());
            }
            inner.problem = None;
            inner.pending = Some(Pending {
                id,
                device_code: Secret(code.device_code),
                user_code: code.user_code,
                // A code that lasts longer than a day is a wrong answer.
                ends: now + Duration::from_secs(code.expires_in.min(86_400)),
                every,
                next_check: now + every,
                asking: false,
                granted: None,
            });
        }
        Ok(self.status())
    }

    /// Ask GitHub whether the person has used the short code. Asked too
    /// early, or with no code waiting, it only says where things stand.
    pub async fn check(self: &Arc<Self>) -> Result<GithubSignInStatus, GithubError> {
        let me = self.clone();
        // On its own task: GitHub gives the tokens once, and a caller that
        // hangs up must not lose them.
        finish(tokio::spawn(async move { me.check_now().await })).await?;
        Ok(self.status())
    }

    /// Whether the person signed in since this was asked last. Another look at
    /// a sign-in that is there already is not signing in.
    pub fn take_new(&self) -> bool {
        self.inner().new.take().is_some_and(|new| new.counts())
    }

    async fn check_now(self: &Arc<Self>) -> Result<(), GithubError> {
        let (id, device_code, granted) = {
            let mut inner = self.inner();
            let Some(pending) = &mut inner.pending else {
                return Ok(());
            };
            let now = Instant::now();
            let expired = now >= pending.ends && pending.granted.is_none();
            if pending.asking || (now < pending.next_check && !expired) {
                return Ok(());
            }
            if expired {
                inner.pending = None;
                inner.problem = Some(GithubSignInProblem::CodeExpired);
                return Ok(());
            }
            pending.asking = true;
            (
                pending.id,
                pending.device_code.clone(),
                pending.granted.clone(),
            )
        };
        let result = self.ask_for_tokens(&device_code, granted).await;
        let mut inner = self.inner();
        let still_wanted = matches!(&inner.pending, Some(pending) if pending.id == id);
        if !still_wanted {
            // Signed out, or a new code was asked for, meanwhile.
            return Ok(());
        }
        match result {
            Asked::SignedIn { person, tokens } => {
                inner.pending = None;
                let unsaved = inner.unsaved;
                let before = inner.saved.replace(Saved {
                    person,
                    tokens: Some(tokens),
                });
                let saved = self.save(&mut inner);
                if saved.is_err() {
                    // Not signed in after all: the person sees why, and what
                    // was there before still counts.
                    inner.saved = before;
                    inner.unsaved = unsaved;
                } else {
                    inner.new = Some(JustNow::new());
                    self.end_if_shown(before);
                }
                saved
            }
            Asked::Ended(problem) => {
                inner.pending = None;
                inner.problem = Some(problem);
                Ok(())
            }
            Asked::NotYet { slower_by, granted } => {
                if let Some(pending) = &mut inner.pending {
                    pending.asking = false;
                    pending.every += slower_by;
                    pending.next_check = Instant::now() + pending.every;
                    pending.granted = granted;
                }
                Ok(())
            }
        }
    }

    async fn ask_for_tokens(&self, device_code: &Secret, granted: Option<Tokens>) -> Asked {
        let not_yet = |slower_by, granted| Asked::NotYet { slower_by, granted };
        let tokens = match granted {
            Some(tokens) => tokens,
            None => {
                let form = [
                    ("client_id", CLIENT_ID),
                    ("device_code", device_code.0.as_str()),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ];
                match self.post(&self.urls.token, &form).await {
                    // Offline for a moment: the code still works.
                    Err(_) => return not_yet(Duration::ZERO, None),
                    Ok(Answer::Refused { error, .. }) => {
                        return match error.as_str() {
                            "authorization_pending" => not_yet(Duration::ZERO, None),
                            // GitHub asks for five more seconds each time.
                            "slow_down" => not_yet(Duration::from_secs(5), None),
                            "expired_token" | "token_expired" => {
                                Asked::Ended(GithubSignInProblem::CodeExpired)
                            }
                            "access_denied" => Asked::Ended(GithubSignInProblem::Declined),
                            _ => Asked::Ended(GithubSignInProblem::Refused),
                        };
                    }
                    Ok(Answer::Good(value)) => match tokens_from(value) {
                        Some(tokens) => tokens,
                        None => return Asked::Ended(GithubSignInProblem::Refused),
                    },
                }
            }
        };
        match self.person_of(&tokens).await {
            Ok(Some(person)) => Asked::SignedIn { person, tokens },
            // The person removed Wenlan on GitHub right after saying yes.
            Ok(None) => Asked::Ended(GithubSignInProblem::Refused),
            Err(_) => not_yet(Duration::ZERO, Some(tokens)),
        }
    }

    /// Whose tokens these are, or `None` when GitHub does not take them.
    async fn person_of(&self, tokens: &Tokens) -> Result<Option<Person>, GithubError> {
        #[derive(Deserialize)]
        struct User {
            login: String,
            name: Option<String>,
            avatar_url: Option<String>,
        }
        let answer = self
            .get(&format!("{}/user", self.urls.api), &tokens.access)
            .await?;
        let user: User = match answer.status().as_u16() {
            200 => answer
                .json()
                .await
                .map_err(|_| GithubError::TryLater("the GitHub name".into()))?,
            401 => return Ok(None),
            code => return Err(GithubError::TryLater(code.to_string())),
        };
        let picture = match &user.avatar_url {
            Some(address) => self.picture_at(address).await,
            None => None,
        };
        let name = user
            .name
            .map(|name| name.trim().chars().take(100).collect());
        Ok(Some(Person {
            login: user.login,
            name: name.filter(|name: &String| !name.is_empty()),
            picture,
        }))
    }

    /// The person's picture, asked for without the token. None when anything
    /// about it is unusual: signing in works without one.
    async fn picture_at(&self, address: &str) -> Option<String> {
        use base64::Engine as _;
        if !address.starts_with(&self.urls.pictures) {
            return None;
        }
        let join = if address.contains('?') { '&' } else { '?' };
        let asked = self.client.get(format!("{address}{join}s=96"));
        let mut answer = asked.timeout(PICTURE_WAIT).send().await.ok()?;
        let kind = answer.headers().get("content-type")?.to_str().ok()?;
        // No kind that can hold a script, such as SVG.
        let kind = ["image/png", "image/jpeg", "image/gif", "image/webp"]
            .into_iter()
            .find(|known| *known == kind)?;
        if answer.status() != reqwest::StatusCode::OK {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = answer.chunk().await.ok()? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > LARGEST_PICTURE {
                return None;
            }
        }
        let text = base64::engine::general_purpose::STANDARD.encode(bytes);
        Some(format!("data:{kind};base64,{text}"))
    }

    /// Forget the sign-in and any waiting code on this computer. GitHub only
    /// ends a token early for an app with a secret, so what is forgotten
    /// here ends by itself; the person can remove the app on GitHub at once.
    pub fn sign_out(self: &Arc<Self>) -> Result<GithubSignInStatus, GithubError> {
        {
            let mut inner = self.inner();
            inner.last_id += 1;
            inner.pending = None;
            inner.new = None;
            inner.problem = None;
            crate::person_key::remove_unfinished(&self.root, FILE_NAME);
            match std::fs::remove_file(self.root.join(FILE_NAME)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(GithubError::NotDeleted(error.to_string()));
                }
                _ => {}
            }
            let before = inner.saved.take();
            self.end_if_shown(before);
            inner.unsaved = false;
        }
        Ok(self.status())
    }

    /// The token, renewed first when it is about to end. Waits for whoever
    /// uses it now. Hold it for a whole Git command, and no longer.
    pub async fn lease(self: &Arc<Self>) -> Result<Lease, GithubError> {
        let turn = self.turn.clone().lock_owned().await;
        let me = self.clone();
        // On its own task: a renewal works once, and a caller that hangs up
        // must not lose the new tokens.
        finish(tokio::spawn(async move {
            let token = me.live_token().await?;
            Ok(Lease { token, _turn: turn })
        }))
        .await
    }

    async fn live_token(&self) -> Result<Secret, GithubError> {
        let tokens = {
            let mut inner = self.inner();
            if inner.unsaved {
                self.save(&mut inner)?;
            }
            match &inner.saved {
                None => return Err(GithubError::SignedOut),
                Some(saved) => saved.tokens.clone().ok_or(GithubError::SignInAgain)?,
            }
        };
        let now = chrono::Utc::now().timestamp();
        if tokens.access_ends - now > RENEW_BEFORE_SECS {
            return Ok(tokens.access);
        }
        let renewed = self.renew(&tokens.refresh).await?;
        let mut inner = self.inner();
        let Some(saved) = &mut inner.saved else {
            return Err(GithubError::SignedOut);
        };
        match &saved.tokens {
            Some(current) if current.refresh == tokens.refresh => {}
            // The person signed in anew while GitHub answered: use that.
            Some(current) => return Ok(current.access.clone()),
            None => return Err(GithubError::SignInAgain),
        }
        saved.tokens = renewed.clone();
        self.save(&mut inner)?;
        renewed
            .map(|tokens| tokens.access)
            .ok_or(GithubError::SignInAgain)
    }

    /// New tokens for a refresh token, or `None` when GitHub refuses it for
    /// good (already used, ended, or the person removed Wenlan there).
    async fn renew(&self, refresh: &Secret) -> Result<Option<Tokens>, GithubError> {
        let form = [
            ("client_id", CLIENT_ID),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.0.as_str()),
        ];
        match self.post(&self.urls.token, &form).await? {
            Answer::Good(value) => Ok(tokens_from(value)),
            Answer::Refused { error, status } => {
                let passing = status.is_server_error()
                    || status == reqwest::StatusCode::TOO_MANY_REQUESTS
                    || matches!(
                        error.as_str(),
                        "slow_down" | "temporarily_unavailable" | "server_error"
                    );
                if passing {
                    return Err(GithubError::TryLater(error));
                }
                Ok(None)
            }
        }
    }

    fn still_has(&self, token: &Secret) -> bool {
        let inner = self.inner();
        let tokens = inner.saved.as_ref().and_then(|saved| saved.tokens.as_ref());
        tokens.is_some_and(|tokens| tokens.access == *token)
    }

    /// Ask GitHub, signed in, about `owner/name`. Anything but a clear yes
    /// is not [`RepositoryAccess::Private`]. Refused once the person signed
    /// out, also while a lease is still held.
    pub async fn repository(
        &self,
        lease: &Lease,
        slug: &str,
    ) -> Result<RepositoryAccess, GithubError> {
        #[derive(Deserialize)]
        struct Repository {
            full_name: String,
            private: bool,
            visibility: String,
        }
        if !is_slug(slug) {
            return Ok(RepositoryAccess::NotAllowed);
        }
        if !self.still_has(&lease.token) {
            return Err(GithubError::SignedOut);
        }
        let answer = self
            .get(&format!("{}/repos/{slug}", self.urls.api), &lease.token)
            .await?;
        let status = answer.status();
        let limited = status == reqwest::StatusCode::TOO_MANY_REQUESTS
            || answer
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|left| left == "0")
            || answer.headers().contains_key("retry-after");
        match status.as_u16() {
            200 => {
                let repository: Repository = answer
                    .json()
                    .await
                    .map_err(|_| GithubError::TryLater("the repository's details".into()))?;
                Ok(if !repository.full_name.eq_ignore_ascii_case(slug) {
                    RepositoryAccess::Moved
                } else if repository.private && repository.visibility == "private" {
                    RepositoryAccess::Private
                } else {
                    RepositoryAccess::NotPrivate
                })
            }
            301 | 307 | 308 => Ok(RepositoryAccess::Moved),
            401 => {
                self.renew_next_time(&lease.token);
                Err(GithubError::TryLater("401".into()))
            }
            403 | 404 if !limited => Ok(RepositoryAccess::NotAllowed),
            code => Err(GithubError::TryLater(code.to_string())),
        }
    }

    /// The next lease renews this token. One that GitHub refused though it
    /// should still work, as after the person removed Wenlan there, is told
    /// for sure that way.
    fn renew_next_time(&self, token: &Secret) {
        let mut inner = self.inner();
        if let Some(tokens) = inner.saved.as_mut().and_then(|saved| saved.tokens.as_mut()) {
            if tokens.access == *token {
                tokens.access_ends = 0;
            }
        }
    }

    /// This lease's token is about to be shown to someone else. Saved first, so
    /// that a daemon stopped in between still replaces it. Until
    /// [`Self::replace_soon`] it goes on working: they are asking GitHub about it.
    pub(crate) fn will_show(&self, lease: &Lease) -> Result<Secret, GithubError> {
        let mut inner = self.inner();
        let tokens = inner.saved.as_mut().and_then(|saved| saved.tokens.as_mut());
        let Some(tokens) = tokens.filter(|tokens| tokens.access == lease.token) else {
            return Err(GithubError::TryLater("another sign-in".into()));
        };
        tokens.shown = true;
        self.save(&mut inner)?;
        Ok(lease.token.clone())
    }

    /// A sign-in that goes away takes its shown token along: using the refresh
    /// token ends it, and nobody keeps the new pair.
    fn end_if_shown(self: &Arc<Self>, gone: Option<Saved>) {
        if let Some(tokens) = gone.and_then(|saved| saved.tokens).filter(|it| it.shown) {
            let me = self.clone();
            tokio::spawn(async move { me.renew(&tokens.refresh).await.map(drop) });
        }
    }

    /// Have GitHub replace a token that was shown, which ends it. Whoever uses
    /// the sign-in now finishes first. When GitHub is away, the next lease does
    /// it.
    pub(crate) fn replace_soon(self: &Arc<Self>, token: &Secret) {
        self.renew_next_time(token);
        let me = self.clone();
        tokio::spawn(async move { me.lease().await.map(drop) });
    }

    async fn get(&self, url: &str, token: &Secret) -> Result<reqwest::Response, GithubError> {
        self.client
            .get(url)
            .header("accept", "application/vnd.github+json")
            .bearer_auth(&token.0)
            .send()
            .await
            .map_err(|error| GithubError::TryLater(plain(&error)))
    }

    /// GitHub answers these with 200 also when it refuses, so the body
    /// decides.
    async fn post(&self, url: &str, form: &[(&str, &str)]) -> Result<Answer, GithubError> {
        let answer = self
            .client
            .post(url)
            .header("accept", "application/json")
            .form(form)
            .send()
            .await
            .map_err(|error| GithubError::TryLater(plain(&error)))?;
        let status = answer.status();
        let value: serde_json::Value = answer
            .json()
            .await
            .map_err(|_| GithubError::TryLater(status.as_u16().to_string()))?;
        match value.get("error").and_then(|error| error.as_str()) {
            Some(error) => Ok(Answer::Refused {
                error: error.chars().take(80).collect(),
                status,
            }),
            None if status.is_success() => Ok(Answer::Good(value)),
            None => Err(GithubError::TryLater(status.as_u16().to_string())),
        }
    }

    fn save(&self, inner: &mut Inner) -> Result<(), GithubError> {
        let Some(saved) = &inner.saved else {
            return Ok(());
        };
        inner.unsaved = true;
        let text =
            serde_json::to_string(saved).map_err(|e| GithubError::NotSaved(e.to_string()))?;
        crate::person_key::replace_owner_only(&self.root, FILE_NAME, &text)
            .map_err(|error| GithubError::NotSaved(error.to_string()))?;
        inner.unsaved = false;
        Ok(())
    }
}

/// What GitHub said to a form.
enum Answer {
    Good(serde_json::Value),
    Refused {
        error: String,
        status: reqwest::StatusCode,
    },
}

/// What one check of the short code found.
enum Asked {
    SignedIn {
        person: Person,
        tokens: Tokens,
    },
    NotYet {
        slower_by: Duration,
        granted: Option<Tokens>,
    },
    Ended(GithubSignInProblem),
}

/// Both tokens in an answer. One without an end or without a refresh token
/// is not what the app is set to give, and is not used.
fn tokens_from(value: serde_json::Value) -> Option<Tokens> {
    #[derive(Deserialize)]
    struct Granted {
        access_token: String,
        expires_in: i64,
        refresh_token: String,
    }
    let granted: Granted = serde_json::from_value(value).ok()?;
    let now = chrono::Utc::now().timestamp();
    Some(Tokens {
        access: Secret(granted.access_token),
        access_ends: now.saturating_add(granted.expires_in),
        refresh: Secret(granted.refresh_token),
        shown: false,
    })
}

/// The sign-in in the file. One that is not ours to understand counts as
/// none. So does one others could read, which is deleted: a sign-in that is
/// not used must not lie open.
fn read(root: &Path) -> Option<Saved> {
    let path = root.join(FILE_NAME);
    let text = std::fs::read_to_string(&path).ok()?;
    if !crate::person_key::is_private(root, &path).unwrap_or(false) {
        log::warn!("the GitHub sign-in is deleted: other accounts could read its file");
        let _ = std::fs::remove_file(&path);
        return None;
    }
    let mut saved: Option<Saved> = serde_json::from_str(&text).ok();
    if saved.is_none() {
        log::warn!("the GitHub sign-in is not used: its file could not be understood");
    }
    let tokens = saved.as_mut().and_then(|saved| saved.tokens.as_mut());
    if let Some(tokens) = tokens.filter(|tokens| tokens.shown) {
        tokens.access_ends = 0;
    }
    saved
}

/// Whether this is `owner/name` as GitHub writes it, and nothing else that
/// would change the address asked.
pub(crate) fn is_slug(slug: &str) -> bool {
    let part = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    slug.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

/// What went wrong on the way, without the address.
fn plain(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "no answer in time".into()
    } else if error.is_connect() {
        "no connection".into()
    } else {
        "the connection broke".into()
    }
}

async fn finish<T>(
    task: tokio::task::JoinHandle<Result<T, GithubError>>,
) -> Result<T, GithubError> {
    task.await
        .unwrap_or_else(|_| Err(GithubError::TryLater("stopped".into())))
}

#[cfg(test)]
#[path = "github_sign_in_test.rs"]
pub(crate) mod github_sign_in_test;
