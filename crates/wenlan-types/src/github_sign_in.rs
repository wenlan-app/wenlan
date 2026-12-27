// SPDX-License-Identifier: Apache-2.0
//! What the daemon says about the person's GitHub sign-in. It never holds a
//! token or the code only the daemon keeps; the short code here is the one
//! the person types on GitHub.

use serde::{Deserialize, Serialize};

/// Where the sign-in stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubSignInState {
    SignedOut,
    /// The person has a short code to type on GitHub.
    Waiting,
    SignedIn,
    /// GitHub no longer takes the saved sign-in.
    SignInAgain,
}

/// Why the last short code did not become a sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubSignInProblem {
    /// Nobody typed it in time.
    CodeExpired,
    /// The person pressed Cancel on GitHub.
    Declined,
    /// GitHub gave another reason.
    Refused,
}

/// The answer of every `/api/github/sign-in` route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubSignInStatus {
    pub state: GithubSignInState,
    /// The GitHub name signed in with, also while it must sign in again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    /// The name the person gave on GitHub, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Their picture there, as a `data:` address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// While waiting: the short code to type on GitHub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// While waiting: the GitHub page to type it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// While waiting: seconds until the code stops working.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in: Option<u64>,
    /// While waiting: seconds to leave between two checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_every: Option<u64>,
    /// Why the last code did not work, until the next one is asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<GithubSignInProblem>,
}
