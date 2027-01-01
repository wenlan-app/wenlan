// SPDX-License-Identifier: Apache-2.0
//! Why a notes folder is not being kept the same as its GitHub repository.

use serde::{Deserialize, Serialize};

/// Something only the person can settle. Wenlan changed nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum FolderSyncProblem {
    /// Git is not on this computer.
    NoGit,
    /// The folder is not itself a Git repository.
    NotARepository,
    /// The repository has nothing in it yet, on this computer.
    NothingSavedYet,
    /// The folder no longer points at the repository it was connected to.
    PointsElsewhere,
    /// Others can read the repository.
    NotPrivate,
    /// Not there, or Wenlan is not allowed on it.
    NotAllowed,
    /// The repository has another name or owner now.
    Moved,
    /// The repository for the library holds something else.
    HoldsOtherFiles,
    /// The repository for the notes folder holds a Wenlan library.
    HoldsLibrary,
    /// The person must sign in to GitHub again.
    SignInAgain,
    /// A merge, a rebase or the like is open in the folder.
    MergeOpen,
    /// The folder is not on a branch.
    NoBranch,
    /// Changes are staged for a commit the person has not made.
    StagedChanges,
    /// The Obsidian Git plugin already syncs this folder.
    ObsidianGit,
    /// The branch here belongs to one with another name on GitHub.
    OtherBranch,
    /// Commits were taken away on GitHub, or the branch was: sending would
    /// bring them back.
    TakenBackOnGithub,
    /// The folder uses a part of Git that Wenlan does not handle, such as
    /// Git LFS or a repository inside it.
    NotSupported,
    /// Many files went at once.
    ManyGone { count: usize, on_github: bool },
    /// Both sides changed these files.
    BothChanged { files: Vec<String> },
    /// Names that this computer cannot keep apart, such as `Note` and `note`.
    SameName { files: Vec<String> },
    /// Larger than GitHub takes.
    TooLarge { file: String },
    /// GitHub did not take the change, and this is what it said.
    SendRefused { said: String },
    /// This file changes all the time, so there is never a safe moment.
    KeepsChanging { file: String },
    /// Git fails each time, and this is what it said.
    KeepsFailing { said: String },
    /// The repository holds a library that never met the one here, and both
    /// have pages. Nothing was sent. They come together once the person says
    /// so.
    TwoLibraries(crate::shared_space::TwoLibraries),
}

/// Where a connected folder stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderSyncState {
    /// Not looked at yet since Wenlan started.
    NotYet,
    /// Both sides were the same at `synced_at`.
    Synced,
    /// Nothing is wrong; Wenlan tries again by itself.
    Later,
    /// Waits for the person: see `problem`.
    Stopped,
}

/// A linked folder's connection to its GitHub repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderSyncStatus {
    /// `owner/name` on GitHub.
    pub repository: String,
    pub state: FolderSyncState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<FolderSyncProblem>,
    /// The second versions of files both sides had changed, as paths in the
    /// folder, while they are there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_both: Vec<String>,
    /// When both sides were last the same, in seconds since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced_at: Option<i64>,
}

/// A linked folder that belongs to a repository on GitHub, connected or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderOnGithub {
    /// The linked vault's folder, as `GET /api/linked-vaults` lists it.
    pub path: String,
    /// `owner/name` on GitHub.
    pub repository: String,
}

/// The answer of `GET /api/linked-vaults/github`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldersOnGithubResponse {
    pub folders: Vec<FolderOnGithub>,
}

/// `POST /api/linked-vaults/github`: connect a linked folder to the GitHub
/// repository it already belongs to, or stop.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectFolderRequest {
    /// The linked vault's folder, as `GET /api/linked-vaults` lists it.
    pub path: String,
    pub on: bool,
}

/// `POST /api/linked-vaults/github/sync`: look at a connected folder now.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncFolderRequest {
    pub path: String,
    /// Counts for this one time.
    #[serde(default)]
    pub may_delete: MayDelete,
}

/// How many files the person said may go on each side, because that many went
/// on the other. More than they were shown is asked about again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MayDelete {
    pub in_folder: usize,
    pub on_github: usize,
}

/// The answer of every `/api/library/github` route: the person's library in a
/// private repository of their own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryOnGithub {
    /// The name Wenlan suggests, `owner/wenlan`, once signed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested: Option<String>,
    /// GitHub's page that makes that repository, filled in.
    pub create: String,
    /// GitHub's page where the person lets Wenlan use the repository.
    pub allow: String,
    /// Where the library stands, once it is kept on GitHub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<FolderSyncStatus>,
    /// Bringing both sides together the first time, which can take minutes.
    /// With a `problem`, GitHub did not answer and it is tried again by itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub starting: bool,
    /// The folder the library syncs through instead, such as one in Google
    /// Drive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_folder: Option<String>,
    /// Why the repository just asked for could not be used, or why the last
    /// first time ended without a library there. Nothing changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<FolderSyncProblem>,
}

/// `POST /api/library/github`: keep the library in this repository.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectLibraryRequest {
    /// `owner/name` on GitHub; the suggested one when left out.
    pub repository: Option<String>,
    /// The library of [`FolderSyncProblem::TwoLibraries`] the person has said
    /// yes to.
    pub bring_together: Option<String>,
}

/// `POST /api/library/github/sync`: bring both sides together now.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncLibraryRequest {
    /// Counts for this one time.
    pub may_delete: MayDelete,
}
