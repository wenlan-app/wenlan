// SPDX-License-Identifier: Apache-2.0
//! `/api/github/sign-in…`: the person's own GitHub sign-in, for keeping a
//! notes folder the same as its repository. The work lives in
//! `wenlan_core::github_sign_in`.
//!
//! Only the person may see it, start it or end it, and only while the daemon
//! listens on this computer alone: an AI tool must not be able to connect a
//! GitHub account or read a waiting code. The team gate never forwards these.
//! No answer holds a token.

use std::sync::Arc;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use wenlan_core::github_sign_in::{GithubError, GithubSignIn};
use wenlan_types::github_sign_in::{GithubSignInState, GithubSignInStatus};

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::security::BindScope;
use crate::state::SharedState;

/// The refusal for anyone but the person.
pub(crate) const SIGN_IN_NEEDS_THE_PERSON: &str =
    "Only you can sign Wenlan in to GitHub or out. An AI tool cannot do it for you.";
/// The refusal while the daemon listens beyond this computer.
pub(crate) const SIGN_IN_NEEDS_THIS_COMPUTER: &str =
    "This Wenlan listens beyond this computer (WENLAN_BIND_ADDR), so it does not take a GitHub sign-in.";

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/github/sign-in", get(status))
        .route("/api/github/sign-in/start", post(start))
        .route("/api/github/sign-in/check", post(check))
        .route("/api/github/sign-out", post(sign_out))
}

/// GET /api/github/sign-in: where it stands, without asking GitHub.
pub async fn status(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<GithubSignInStatus>, ServerError> {
    let sign_in = for_the_person(&state, &headers).await?;
    only_on_this_computer()?;
    Ok(Json(sign_in.status()))
}

/// POST /api/github/sign-in/start: a new short code to type on GitHub.
pub async fn start(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<GithubSignInStatus>, ServerError> {
    let sign_in = for_the_person(&state, &headers).await?;
    only_on_this_computer()?;
    sign_in.start().await.map(Json).map_err(refusal)
}

/// POST /api/github/sign-in/check: whether the code was used yet.
pub async fn check(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<GithubSignInStatus>, ServerError> {
    let sign_in = for_the_person(&state, &headers).await?;
    only_on_this_computer()?;
    let answer = sign_in.check().await.map_err(refusal)?;
    // With a problem, it is an older sign-in: this code brought none.
    if answer.state == GithubSignInState::SignedIn && answer.problem.is_none() {
        crate::account_routes::signed_in(&state).await;
        crate::github_library_routes::signed_in(&state).await;
    }
    Ok(Json(answer))
}

/// POST /api/github/sign-out: forget the sign-in, or the waiting code, sign
/// out of the Wenlan account, and stop keeping the library on GitHub from
/// here until the same person signs in again. Also while the daemon listens beyond this computer: it only takes
/// away.
pub async fn sign_out(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<Json<GithubSignInStatus>, ServerError> {
    let sign_in = for_the_person(&state, &headers).await?;
    let login = sign_in.status().login;
    let before =
        blocking(move || Ok(crate::github_library_routes::before_signing_out(login))).await?;
    // GitHub first: a look at the account in between then signs out of it
    // too, and never in again.
    let answer = forget(&sign_in).await?;
    blocking(move || {
        crate::github_library_routes::remember(before);
        Ok(())
    })
    .await?;
    crate::account_routes::sign_out(&state).await?;
    Ok(Json(answer))
}

/// Forget the sign-in here, and stop what runs on it.
pub(crate) async fn forget(sign_in: &GithubSignIn) -> Result<GithubSignInStatus, ServerError> {
    let answer = sign_in.sign_out().map_err(refusal)?;
    blocking(crate::github_library_routes::stop).await?;
    Ok(answer)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ServerError> + Send + 'static,
) -> Result<T, ServerError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| ServerError::Internal(e.to_string()))?
}

fn only_on_this_computer() -> Result<(), ServerError> {
    match crate::security::bind_scope_from_env() {
        BindScope::Unset | BindScope::Loopback => Ok(()),
        _ => Err(ServerError::ValidationError(
            SIGN_IN_NEEDS_THIS_COMPUTER.into(),
        )),
    }
}

async fn for_the_person(
    state: &SharedState,
    headers: &HeaderMap,
) -> Result<Arc<GithubSignIn>, ServerError> {
    if !crate::memory_routes::caller_is_person(headers) {
        return Err(ServerError::ValidationError(
            SIGN_IN_NEEDS_THE_PERSON.into(),
        ));
    }
    state
        .read()
        .await
        .github_sign_in
        .clone()
        .ok_or_else(|| ServerError::Internal("GitHub sign-in is not available".into()))
}

fn refusal(error: GithubError) -> ServerError {
    let text = error.to_string();
    match error {
        GithubError::SignedOut | GithubError::SignInAgain => ServerError::ValidationError(text),
        GithubError::TryLater(_) => ServerError::Upstream(text),
        GithubError::NotSaved(_) | GithubError::NotDeleted(_) => ServerError::Internal(text),
    }
}

#[cfg(test)]
#[path = "github_sign_in_routes_test.rs"]
pub(crate) mod github_sign_in_routes_test;
