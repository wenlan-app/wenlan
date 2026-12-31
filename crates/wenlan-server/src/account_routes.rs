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
        .route(
            "/api/account",
            get(status).post(sign_in).delete(delete_account),
        )
        .route("/api/account/computers/{id}", delete(remove_computer))
}

/// GET /api/account: how it stood at the last look, and look again soon.
pub async fn status(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<AccountStatus>, ServerError> {
    let account = for_the_person(&state, &headers).await?;
    look_soon();
    Ok(Json(stands(&state, &account).await))
}

/// POST /api/account: sign in again with the GitHub sign-in there is, once the
/// account's own ran out.
pub async fn sign_in(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<AccountStatus>, ServerError> {
    let account = for_the_person(&state, &headers).await?;
    crate::github_sign_in_routes::only_on_this_computer()?;
    if stands(&state, &account).await.state == AccountState::SignInAgain {
        account.sign_in_anew();
        let (shared, me) = (state.clone(), account.clone());
        // On its own task: a caller that hangs up does not stop it halfway.
        tokio::spawn(async move {
            let _looking = LOOKING.lock().await;
            let answer = look(&shared, &me, &mut None, Duration::ZERO).await;
            // What comes after signing in is tried again without the person.
            if me.status().state == AccountState::SignedIn {
                return Ok(());
            }
            me.no_longer_anew();
            answer
        })
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))??;
    }
    Ok(Json(stands(&state, &account).await))
}

/// DELETE /api/account/computers/{id}: sign another computer out.
pub async fn remove_computer(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<AccountStatus>, ServerError> {
    let account = for_the_person(&state, &headers).await?;
    let answer = account.remove_computer(&id).await;
    settle(&state, &account, answer).await?;
    Ok(Json(stands(&state, &account).await))
}

/// DELETE /api/account: delete what the service knows about the person, and
/// sign out here. Pages and repositories stay as they are, and the person's
/// other computers sign out at their next look.
pub async fn delete_account(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<AccountStatus>, ServerError> {
    let account = for_the_person(&state, &headers).await?;
    // Before the account goes, or the next look would make it again.
    let _looking = LOOKING.lock().await;
    let answer = account.delete().await;
    settle(&state, &account, answer).await?;
    sign_out_of_github(&state).await?;
    // The session goes last: with it, a look finishes what stopped halfway.
    account.sign_out().await.map_err(refusal)?;
    Ok(Json(stands(&state, &account).await))
}

/// How the account stands, for the person.
async fn stands(state: &SharedState, account: &Account) -> AccountStatus {
    let mut status = account.status();
    let github = state.read().await.github_sign_in.clone();
    let on_github = github.is_some_and(|it| it.status().state == GithubSignInState::SignedIn);
    // A computer that was removed was signed out of GitHub too, so here the
    // person signed in again since.
    let out = matches!(
        status.state,
        AccountState::SignedOut | AccountState::RemovedElsewhere
    );
    if out && on_github && account.due_anew().is_none() {
        status.state = AccountState::SignInAgain;
    }
    status
}

/// Look at the account at the next moment there is.
pub(crate) fn look_soon() {
    LOOK.notify_one();
}

/// One look, or one change that must not meet it, at a time.
static LOOKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The person signed in to GitHub just now, which is signing in to Wenlan.
pub(crate) async fn signed_in(state: &SharedState) {
    if let Err(error) = name_from_the_sign_in(state).await {
        tracing::warn!("[account] the profile got no name: {error}");
    }
    if let Some(account) = state.read().await.account.clone() {
        account.sign_in_anew();
        look_soon();
    }
}

/// Nobody types a name the sign-in already gave: it becomes the name others
/// see, unless there is one.
async fn name_from_the_sign_in(state: &SharedState) -> Result<(), wenlan_core::error::WenlanError> {
    let (sign_in, db) = {
        let state = state.read().await;
        (state.github_sign_in.clone(), state.db.clone())
    };
    let (Some(sign_in), Some(db)) = (sign_in, db) else {
        return Ok(());
    };
    let who = sign_in.status();
    let Some(name) = who.name.or(who.login) else {
        return Ok(());
    };
    if wenlan_core::shared_space::person_name(&db).await?.is_some() {
        return Ok(());
    }
    if let Some(profile) = db.get_profile().await? {
        db.update_profile(&profile.id, None, Some(&name), None, None, None)
            .await?;
    }
    Ok(())
}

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
        let mut failed = false;
        loop {
            let mut every = if failed { AGAIN } else { EVERY };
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
            let before = last;
            let answer = look(&shared, &account, &mut last, every).await;
            // One that found nothing due says nothing about the last one.
            if last != before || answer.is_err() {
                failed = answer.is_err();
            }
            if let Err(error) = answer {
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
) -> Result<(), ServerError> {
    let Some(github) = shared.read().await.github_sign_in.clone() else {
        return Ok(());
    };
    let here = github.status();
    let state = account.status().state;
    match (state, here.state) {
        (AccountState::Off, _) => return Ok(()),
        (AccountState::SignedIn, GithubSignInState::SignedOut) => {
            return account.sign_out().await.map_err(refusal);
        }
        (AccountState::SignedIn, _) | (_, GithubSignInState::SignedIn) => {}
        _ => return Ok(()),
    }
    let on_github = here.state == GithubSignInState::SignedIn;
    let anew = account.due_anew().filter(|_| on_github);
    let signed_in = state == AccountState::SignedIn;
    if !signed_in && anew.is_none() {
        // Only the person opens a session. Until then there is none to ask with.
        return Ok(());
    }
    // One that is due is worth trying again soon.
    let every = if signed_in { every } else { every.min(AGAIN) };
    // Also after one that failed: a service that hangs is not asked on and on.
    if last.is_some_and(|at| at.elapsed() < every && anew.is_none_or(|since| since < at)) {
        return Ok(());
    }
    *last = Some(Instant::now());
    let answer = if anew.is_some() {
        account.sign_in(&github).await
    } else if on_github && account.signed_in_as() != here.login {
        // Someone else signed in to GitHub, and that never came to the end
        // here. This session is not theirs.
        return account.sign_out().await.map_err(refusal);
    } else {
        account.refresh().await
    };
    settle(shared, account, answer).await?;
    // One kept on GitHub since before there was an account.
    match crate::github_library_routes::connected() {
        Some((_, repository)) if account.status().library.is_none() => {
            let answer = account.set_library(&place(&repository)).await;
            settle(shared, account, answer).await
        }
        _ => Ok(()),
    }
}

/// What every answer of the service goes through: a computer the person
/// removed from another one stops syncing, and its pages stay. The session
/// goes last, so that a daemon stopped halfway is told once more.
async fn settle(
    state: &SharedState,
    account: &Account,
    answer: Result<(), AccountError>,
) -> Result<(), ServerError> {
    // One who signed in since is not signed out by an older answer.
    if answer == Err(AccountError::RemovedElsewhere) && account.due_anew().is_none() {
        sign_out_of_github(state).await?;
        account.removed().map_err(refusal)?;
    }
    answer.map_err(refusal)
}

/// Tell the account that the person now keeps the library here. Without an
/// answer it stays as it was, and syncing goes on all the same.
pub(crate) async fn library_is(state: &SharedState, repository: &str) {
    let Some(account) = state.read().await.account.clone() else {
        return;
    };
    if account.status().state == AccountState::SignedIn {
        let answer = account.set_library(&place(repository)).await;
        if let Err(error) = settle(state, &account, answer).await {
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
        AccountError::SignedOut
        | AccountError::RemovedElsewhere
        | AccountError::Ended
        | AccountError::Github(_) => ServerError::ValidationError(text),
    }
}

#[cfg(test)]
#[path = "account_routes_test.rs"]
mod account_routes_test;
