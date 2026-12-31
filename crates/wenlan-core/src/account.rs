// SPDX-License-Identifier: Apache-2.0
//! The person's Wenlan account. The service behind it (`relay/src/account`)
//! knows how they sign in, where they keep their library and which computers
//! they use, and nothing they write.
//!
//! Signing in to GitHub signs in here too: the service gets the GitHub token
//! for one question, whose it is, and keeps none of it. Its answer is a
//! session for this computer, and this computer then has GitHub replace the
//! token. Nothing but the person signing in sends one, whatever the service
//! answers. The session is kept in [`FILE_NAME`] in the data folder like
//! the GitHub sign-in, with what the service said last, so that the account
//! shows offline. Syncing never waits for any of this.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use wenlan_types::account::{AccountComputer, AccountSignIn, AccountState, AccountStatus};

use crate::github_sign_in::{GithubError, GithubSignIn, JustNow, Secret};

/// The service, once the person who runs Wenlan has put it live.
const SERVICE: Option<&str> = None;
/// Another service to ask, for trying one out. On this computer only: it gets
/// a GitHub token.
const TRY_ENV: &str = "WENLAN_ACCOUNT_URL";
/// The file in the data folder.
pub const FILE_NAME: &str = "account.json";
/// How long the service may take to answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(15);

/// Why the account could not be used. The text never holds a session.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccountError {
    #[error("You are not signed in to Wenlan.")]
    SignedOut,
    /// The person signed this computer out from another one, or deleted the
    /// account there. The caller stops what runs on the sign-in, and then
    /// calls [`Account::removed`]; until then every call answers this.
    #[error("This computer was signed out of your Wenlan account.")]
    RemovedElsewhere,
    /// The session is too old, or the service does not know it. Signing in
    /// again is all it takes, and nothing else ends with it.
    #[error("Your Wenlan account needs this computer to sign in again.")]
    Ended,
    #[error("That is not one of your computers.")]
    NoSuchComputer,
    /// Nothing is known to be wrong: try later.
    #[error("Your Wenlan account did not answer as expected ({0}). Try again later.")]
    TryLater(String),
    #[error("The Wenlan sign-in could not be saved: {0}")]
    NotSaved(String),
    #[error(transparent)]
    Github(#[from] GithubError),
}

/// What the service says about the account.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Known {
    sign_ins: Vec<AccountSignIn>,
    library: Option<String>,
    computers: Vec<AccountComputer>,
}

/// What the file holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    session: Secret,
    /// The GitHub name the session was opened with.
    signed_in_as: Option<String>,
    known: Known,
}

#[derive(Debug, Default)]
struct Inner {
    saved: Option<Saved>,
    removed_elsewhere: bool,
    /// When the person signed in, until that brought a session: it counts for
    /// more than what the service last heard of this computer. The service can
    /// be away at first.
    anew: Option<JustNow>,
    /// Goes up with every sign-out, so an answer that comes late knows it is
    /// no longer wanted.
    sign_outs: u64,
}

/// The one place that holds the account of this daemon.
#[derive(Debug)]
pub struct Account {
    root: PathBuf,
    service: Option<String>,
    client: reqwest::Client,
    /// Never held across an `.await`.
    inner: Mutex<Inner>,
}

impl Account {
    /// The account saved in the data folder `root`, or none.
    pub fn open(root: &Path) -> Result<Arc<Self>, AccountError> {
        let tried = std::env::var(TRY_ENV).ok().filter(|url| is_here(url));
        Self::at(root, tried.or_else(|| SERVICE.map(str::to_owned)))
    }

    fn at(root: &Path, service: Option<String>) -> Result<Arc<Self>, AccountError> {
        let mut client = reqwest::Client::builder();
        if service.as_deref().is_some_and(is_here) {
            // A proxy is another computer, and this call has no lock on it.
            client = client.no_proxy();
        }
        let client = client
            .user_agent("wenlan")
            .timeout(ANSWER_LIMIT)
            // A redirect could take the token to another address.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| AccountError::TryLater("no connection".into()))?;
        // Left by a daemon that was stopped while it saved.
        crate::person_key::remove_unfinished(root, FILE_NAME);
        let saved = service.as_ref().and_then(|_| read(root));
        Ok(Arc::new(Self {
            root: root.to_path_buf(),
            service,
            client,
            inner: Mutex::new(Inner {
                saved,
                ..Inner::default()
            }),
        }))
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What the service said last, without asking it.
    pub fn status(&self) -> AccountStatus {
        let inner = self.inner();
        let Some(saved) = &inner.saved else {
            return AccountStatus {
                state: match self.service {
                    None => AccountState::Off,
                    Some(_) if inner.removed_elsewhere => AccountState::RemovedElsewhere,
                    Some(_) => AccountState::SignedOut,
                },
                ..AccountStatus::default()
            };
        };
        let known = saved.known.clone();
        AccountStatus {
            state: AccountState::SignedIn,
            sign_ins: known.sign_ins,
            library: known.library,
            computers: known.computers,
        }
    }

    /// The GitHub name this computer signed in with. The account can know a
    /// newer one.
    pub fn signed_in_as(&self) -> Option<String> {
        let inner = self.inner();
        inner.saved.as_ref()?.signed_in_as.clone()
    }

    /// The person signed in just now: sign in here too, whatever session there
    /// is.
    pub fn sign_in_anew(&self) {
        self.inner().anew = Some(JustNow::new());
    }

    /// The person was told that it did not work, and can ask again.
    pub fn no_longer_anew(&self) {
        self.inner().anew = None;
    }

    /// When [`Self::sign_in_anew`] was called, while its sign-in is due.
    pub fn due_anew(&self) -> Option<Instant> {
        let anew = self.inner().anew;
        anew.filter(JustNow::counts).map(|anew| anew.at)
    }

    /// Sign this computer in with the GitHub sign-in it has. Only for a person
    /// who signed in just now: see [`Self::due_anew`].
    pub async fn sign_in(&self, github: &Arc<GithubSignIn>) -> Result<(), AccountError> {
        #[derive(Deserialize)]
        struct Opened {
            session: Secret,
            account: Known,
        }
        let (since, asked) = {
            let inner = self.inner();
            (inner.sign_outs, inner.anew)
        };
        let signed_in_as = github.status().login;
        let device = crate::shared_space::this_computer_id(&self.root.join(FILE_NAME));
        // The turn at GitHub is over before the service is asked: syncing
        // waits for that turn, and the service may take its time. A token
        // renewed meanwhile is refused, and the next look brings the new one.
        let token = match tokio::time::timeout(ANSWER_LIMIT, github.lease()).await {
            Ok(lease) => github.will_show(&lease?)?,
            Err(_) => return Err(AccountError::TryLater("GitHub is busy".into())),
        };
        let body = json!({
            "provider": "github",
            "token": token.show(),
            "device_id": device,
            "device_name": crate::shared_space::library::computer_name(),
        });
        let answer = self.ask(Method::POST, "sign-in", None, Some(body)).await;
        github.replace_soon(&token);
        let opened: Opened = read_answer(answer?).await?;
        let before = {
            let mut inner = self.inner();
            if inner.sign_outs == since {
                let saved = Saved {
                    session: opened.session.clone(),
                    signed_in_as,
                    known: opened.account,
                };
                self.write(&saved)?;
                inner.removed_elsewhere = false;
                if inner.anew == asked {
                    inner.anew = None;
                }
                inner.saved.replace(saved).map(|saved| saved.session)
            } else {
                // Signed out meanwhile: this session is not wanted.
                Some(opened.session)
            }
        };
        if let Some(session) = before {
            // Of no use to anyone now, and it ends by itself if this fails.
            let _ended = self.end(&session).await;
        }
        Ok(())
    }

    /// Ask the service how the account stands now.
    pub async fn refresh(&self) -> Result<(), AccountError> {
        self.change(Method::GET, "account", None).await
    }

    /// Tell the account where the library is, so the person's next computer
    /// finds it.
    pub async fn set_library(&self, library: &str) -> Result<(), AccountError> {
        let body = json!({ "library": library });
        self.change(Method::PUT, "library", Some(body)).await
    }

    /// Sign another computer out.
    pub async fn remove_computer(&self, id: &str) -> Result<(), AccountError> {
        let known = self.status().computers;
        if !known
            .iter()
            .any(|computer| computer.id == id && !computer.here)
        {
            return Err(AccountError::NoSuchComputer);
        }
        match self
            .change(Method::DELETE, &format!("devices/{id}"), None)
            .await
        {
            // Another computer was quicker.
            Err(AccountError::NoSuchComputer) => self.refresh().await,
            answer => answer,
        }
    }

    /// Forget the session here. The service is told on the side, because it
    /// may be away: a session nobody has ends by itself.
    pub async fn sign_out(self: &Arc<Self>) -> Result<(), AccountError> {
        if let Some(session) = self.forget(false)? {
            let me = self.clone();
            tokio::spawn(async move { me.end(&session).await });
        }
        Ok(())
    }

    /// Forget the session the service answered [`AccountError::RemovedElsewhere`]
    /// to, once all that ran on the sign-in is stopped.
    pub fn removed(&self) -> Result<(), AccountError> {
        self.forget(true).map(|_| ())
    }

    /// Delete all the service knows about the person. This computer is still
    /// to be signed out: every session of the account answers
    /// [`AccountError::RemovedElsewhere`] from now on, this one too.
    pub async fn delete(&self) -> Result<(), AccountError> {
        let session = self.session()?;
        self.ask(Method::DELETE, "account", Some(&session), None)
            .await
            .map(|_| ())
    }

    fn session(&self) -> Result<Secret, AccountError> {
        let inner = self.inner();
        let saved = inner.saved.as_ref().ok_or(AccountError::SignedOut)?;
        Ok(saved.session.clone())
    }

    async fn end(&self, session: &Secret) -> Result<(), AccountError> {
        self.ask(Method::POST, "sign-out", Some(session), None)
            .await
            .map(|_| ())
    }

    /// A call that is answered with how the account stands after it.
    async fn change(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(), AccountError> {
        let session = self.session()?;
        let known = match self.ask(method, path, Some(&session), body).await {
            Ok(answer) => read_answer(answer).await?,
            Err(error @ (AccountError::RemovedElsewhere | AccountError::Ended)) => {
                if self.session().is_ok_and(|now| now != session) {
                    return Err(AccountError::TryLater("signed in again meanwhile".into()));
                }
                if error == AccountError::Ended {
                    // Who signed in just now still gets a new session.
                    let anew = self.inner().anew;
                    self.forget(false)?;
                    self.inner().anew = anew;
                }
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        let mut inner = self.inner();
        let Some(before) = inner.saved.as_ref().filter(|now| now.session == session) else {
            // Signed out, or in again, meanwhile.
            return Ok(());
        };
        let saved = Saved {
            known,
            ..before.clone()
        };
        if *before != saved {
            self.write(&saved)?;
            inner.saved = Some(saved);
        }
        Ok(())
    }

    /// Forget the session on this computer, and give it back.
    fn forget(&self, removed_elsewhere: bool) -> Result<Option<Secret>, AccountError> {
        let mut inner = self.inner();
        match std::fs::remove_file(self.root.join(FILE_NAME)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(AccountError::NotSaved(error.to_string()));
            }
            _ => {}
        }
        inner.sign_outs += 1;
        inner.removed_elsewhere = removed_elsewhere;
        inner.anew = None;
        Ok(inner.saved.take().map(|saved| saved.session))
    }

    fn write(&self, saved: &Saved) -> Result<(), AccountError> {
        let not_saved = |error: String| AccountError::NotSaved(error);
        let text = serde_json::to_string(saved).map_err(|e| not_saved(e.to_string()))?;
        crate::person_key::replace_owner_only(&self.root, FILE_NAME, &text)
            .map_err(|e| not_saved(e.to_string()))
    }

    /// One call. Anything but a good answer is an error.
    async fn ask(
        &self,
        method: Method,
        path: &str,
        session: Option<&Secret>,
        body: Option<serde_json::Value>,
    ) -> Result<reqwest::Response, AccountError> {
        let service = self.service.as_ref().ok_or(AccountError::SignedOut)?;
        let mut request = self.client.request(method, format!("{service}/v1/{path}"));
        if let Some(session) = session {
            request = request.bearer_auth(session.show());
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let deletes_one = path.starts_with("devices/");
        let answer = request
            .send()
            .await
            .map_err(|_| AccountError::TryLater("no connection".into()))?;
        let status = answer.status();
        if status.is_success() {
            return Ok(answer);
        }
        #[derive(Deserialize)]
        struct Refused {
            error: String,
        }
        let why = answer.json::<Refused>().await.map(|refused| refused.error);
        Err(match (status, why.as_deref()) {
            // Only a computer with a session can lose it, and only the
            // service's own word for it counts.
            (StatusCode::UNAUTHORIZED, Ok("removed")) if session.is_some() => {
                AccountError::RemovedElsewhere
            }
            (StatusCode::UNAUTHORIZED, Ok("signed_out")) if session.is_some() => {
                AccountError::Ended
            }
            (StatusCode::NOT_FOUND, Ok("not_found")) if deletes_one => AccountError::NoSuchComputer,
            _ => AccountError::TryLater(status.as_u16().to_string()),
        })
    }
}

async fn read_answer<T: DeserializeOwned>(answer: reqwest::Response) -> Result<T, AccountError> {
    answer
        .json()
        .await
        .map_err(|_| AccountError::TryLater("an answer Wenlan does not know".into()))
}

/// Whether `url` is a program on this computer.
fn is_here(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| {
        url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
    })
}

/// The account in the file. One that is not ours to understand counts as
/// none, and so does one others could read, which is deleted.
fn read(root: &Path) -> Option<Saved> {
    let path = root.join(FILE_NAME);
    let text = std::fs::read_to_string(&path).ok()?;
    if !crate::person_key::is_private(root, &path).unwrap_or(false) {
        log::warn!("the Wenlan sign-in is deleted: other accounts could read its file");
        let _ = std::fs::remove_file(&path);
        return None;
    }
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
#[path = "account_test.rs"]
mod account_test;
