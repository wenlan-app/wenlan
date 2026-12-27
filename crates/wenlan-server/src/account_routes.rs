// SPDX-License-Identifier: Apache-2.0
//! `/api/account…`: the person's Wenlan account. The work lives in
//! `wenlan_core::account`; [`keep_signed_in`] is what makes signing in to
//! GitHub sign in here too, and what notices that this computer was removed
//! from another one.
//!
//! Only the person may see or change it. No answer holds the session.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use tokio::sync::Notify;
use wenlan_core::account::{Account, AccountError};
use wenlan_types::account::{AccountState, AccountStatus};
use wenlan_types::github_sign_in::GithubSignInState;

use crate::error::ServerError;
use crate::route_registry::{delete, get, TrackedRouter};
use crate::state::SharedState;

/// The refusal for anyone but the person.
pub(crate) const ACCOUNT_NEEDS_THE_PERSON: &str =
    "Only you can see or change your Wenlan account. An AI tool cannot do it for you.";
/// How often the account is looked at with nothing asking for it.
const EVERY: Duration = Duration::from_secs(15 * 60);
/// How soon after a look another is worth it, when one failed or the person
/// opened the screen.
const AGAIN: Duration = Duration::from_secs(60);

/// What comes before `owner/name` where the account names the library.
const GITHUB: &str = "github:";

/// Asks for a look now.
static LOOK: Notify = Notify::const_new();

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/account", get(status).delete(delete_account))
        .route("/api/account/computers/{id}", delete(remove_computer))
}

/// GET /api/account: how it stood at the last look, and look again soon.
pub async fn status(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<AccountStatus>, ServerError> {
    let account = for_the_person(&state, &headers).await?;
    look_soon();
    Ok(Json(account.status()))
}

/// DELETE /api/account/computers/{id}: sign another computer out.
pub async fn remove_computer(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<AccountStatus>, ServerError> {
    let account = for_the_person(&state, &headers).await?;
    account.remove_computer(&id).await.map_err(refusal)?;
    Ok(Json(account.status()))
}

/// DELETE /api/account: delete what the service knows about the person, and
/// sign out here. Pages and repositories stay as they are.
pub async fn delete_account(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<AccountStatus>, ServerError> {
    let account = for_the_person(&state, &headers).await?;
    // Before the account goes, or the next look would make it again.
    let _looking = LOOKING.lock().await;
    account.delete().await.map_err(refusal)?;
    sign_out_of_github(&state).await?;
    Ok(Json(account.status()))
}

/// Look at the account at the next moment there is.
pub(crate) fn look_soon() {
    LOOK.notify_one();
}

/// One look, or one change that must not meet it, at a time.
static LOOKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Sign out of the account because the person signs out of GitHub: until
/// there is another way to sign in, that is the same thing.
pub(crate) async fn sign_out(state: &SharedState) -> Result<(), ServerError> {
    let account = state.read().await.account.clone();
    match account {
        Some(account) => account.sign_out().await.map_err(refusal),
        None => Ok(()),
    }
}

/// Keep the account and this computer's GitHub sign-in together.
pub fn keep_signed_in(shared: SharedState, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    tokio::spawn(async move {
        let mut last: Option<Instant> = None;
        loop {
            let mut every = EVERY;
            tokio::select! {
                _ = LOOK.notified() => every = AGAIN,
                _ = tokio::time::sleep(AGAIN) => {}
                _ = shutdown.changed() => {}
            }
            if *shutdown.borrow() {
                return;
            }
            let Some(account) = shared.read().await.account.clone() else {
                return;
            };
            let _looking = LOOKING.lock().await;
            if let Err(error) = look(&shared, &account, &mut last, every).await {
                tracing::debug!("the Wenlan account: {error}");
            }
        }
    });
}

async fn look(
    shared: &SharedState,
    account: &Arc<Account>,
    last: &mut Option<Instant>,
    every: Duration,
) -> Result<(), AccountError> {
    let Some(github) = shared.read().await.github_sign_in.clone() else {
        return Ok(());
    };
    let here = github.status();
    match (account.status().state, here.state) {
        (AccountState::Off, _) => return Ok(()),
        (AccountState::SignedIn, GithubSignInState::SignedOut) => return account.sign_out().await,
        (AccountState::SignedIn, state) => {
            if state == GithubSignInState::SignedIn && account.signed_in_as() != here.login {
                account.sign_in(&github).await?;
            } else if last.is_some_and(|at| at.elapsed() < every) {
                return Ok(());
            } else if account.refresh().await == Err(AccountError::RemovedElsewhere) {
                // This computer stops syncing. Its pages stay.
                return sign_out_of_github(shared)
                    .await
                    .map_err(|error| AccountError::NotSaved(error.to_string()));
            }
        }
        (_, GithubSignInState::SignedIn) => account.sign_in(&github).await?,
        _ => return Ok(()),
    }
    *last = Some(Instant::now());
    // One kept on GitHub since before there was an account.
    match crate::github_library_routes::connected() {
        Some((_, repository)) if account.status().library.is_none() => {
            account.set_library(&place(&repository)).await
        }
        _ => Ok(()),
    }
}

/// Tell the account that the person now keeps the library here. Without an
/// answer it stays as it was, and syncing goes on all the same.
pub(crate) async fn library_is(state: &SharedState, repository: &str) {
    let Some(account) = state.read().await.account.clone() else {
        return;
    };
    if account.status().state == AccountState::SignedIn {
        if let Err(error) = account.set_library(&place(repository)).await {
            tracing::debug!("the Wenlan account: {error}");
        }
    }
}

/// How the account names a repository.
fn place(repository: &str) -> String {
    format!("{GITHUB}{repository}")
}

/// The repository the account names, for a computer that has none yet.
pub(crate) async fn repository_of_the_account(state: &SharedState) -> Option<String> {
    let account = state.read().await.account.clone()?;
    let library = account.status().library?;
    library.strip_prefix(GITHUB).map(str::to_owned)
}

async fn sign_out_of_github(state: &SharedState) -> Result<(), ServerError> {
    let github = state.read().await.github_sign_in.clone();
    if let Some(github) = github {
        crate::github_sign_in_routes::forget(&github).await?;
    }
    Ok(())
}

async fn for_the_person(
    state: &SharedState,
    headers: &HeaderMap,
) -> Result<Arc<Account>, ServerError> {
    if !crate::memory_routes::caller_is_person(headers) {
        return Err(ServerError::ValidationError(
            ACCOUNT_NEEDS_THE_PERSON.into(),
        ));
    }
    state
        .read()
        .await
        .account
        .clone()
        .ok_or_else(|| ServerError::Internal("the Wenlan account is not available".into()))
}

fn refusal(error: AccountError) -> ServerError {
    let text = error.to_string();
    match error {
        AccountError::NoSuchComputer => ServerError::NotFound(text),
        AccountError::TryLater(_) => ServerError::Upstream(text),
        AccountError::NotSaved(_) => ServerError::Internal(text),
        AccountError::SignedOut | AccountError::RemovedElsewhere | AccountError::Github(_) => {
            ServerError::ValidationError(text)
        }
    }
}

#[cfg(test)]
#[path = "account_routes_test.rs"]
mod account_routes_test;
