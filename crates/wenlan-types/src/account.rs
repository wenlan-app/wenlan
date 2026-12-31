// SPDX-License-Identifier: Apache-2.0
//! The person's Wenlan account, as the daemon shows it. It never holds the
//! session.

use serde::{Deserialize, Serialize};

/// Where the account stands on this computer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountState {
    /// This Wenlan has no account service to ask. Signing in to GitHub and
    /// syncing work without one.
    Off,
    #[default]
    SignedOut,
    SignedIn,
    /// The person removed this computer from another one.
    RemovedElsewhere,
    /// Signed in to GitHub, and syncing, but the account's session here is
    /// over. Only the person signing in once more opens a new one.
    SignInAgain,
}

/// One way the person signs in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSignIn {
    /// `github`.
    pub provider: String,
    /// The name they have there.
    pub login: String,
}

/// One computer signed in to the account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountComputer {
    /// The id the library's folder knows it by too.
    pub id: String,
    pub name: String,
    /// The one that is asked.
    pub here: bool,
    /// Milliseconds since the epoch, to within a day.
    pub seen_at: i64,
}

/// The answer of every `/api/account` route: what the service said last.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountStatus {
    pub state: AccountState,
    #[serde(default)]
    pub sign_ins: Vec<AccountSignIn>,
    /// Where the library is, as `github:alex/wenlan`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    #[serde(default)]
    pub computers: Vec<AccountComputer>,
}
