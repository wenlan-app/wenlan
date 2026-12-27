// SPDX-License-Identifier: Apache-2.0
//! Wire types for the original files a page's material cards name.
//!
//! A material card is a `> [!material] Title` callout. Every full path it holds
//! in backticks is one original file or folder, which stays where it is.

use serde::{Deserialize, Serialize};

/// What the daemon found when it last looked at an original.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageFileState {
    /// The same as when it was first seen or last said to be fine.
    Ok,
    /// Its content differs, or files that were in the folder changed or left.
    Changed,
    /// It was here and is not any more.
    Missing,
    /// It has never been seen on this computer.
    NotHere,
    /// It could not be looked at (no permission, or a disk that does not answer).
    Unreadable,
    /// The person asked not to follow it.
    Stopped,
}

impl PageFileState {
    /// Whether the person or their AI should look at it.
    pub fn needs_a_look(self) -> bool {
        matches!(self, Self::Changed | Self::Missing)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageFileKind {
    Image,
    Video,
    Audio,
    Folder,
    Other,
}

/// One original named by a material card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageFile {
    /// The card's title.
    pub card: String,
    /// The path exactly as the page writes it.
    pub path: String,
    pub kind: PageFileKind,
    pub state: PageFileState,
    /// Files of a changed folder that changed or are gone, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_files: Vec<String>,
}

/// Reply of `GET /api/pages/{id}/files`: every original, in page order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageFilesResponse {
    pub files: Vec<PageFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageFileAction {
    /// The card still holds for the file as it is now; follow it from here.
    /// Also starts following a stopped one again.
    Fine,
    /// Do not follow this file any more.
    Stop,
}

/// Body of `POST /api/pages/{id}/files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlePageFileRequest {
    pub path: String,
    pub action: PageFileAction,
}

/// Body of `POST /api/pages/{id}/files/find`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindPageFileRequest {
    pub path: String,
    /// Only check whether a file is at this full path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// Reply of `POST /api/pages/{id}/files/find`: where the same file is now,
/// best match first. Empty when it was not found nearby.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindPageFileResponse {
    pub found: Vec<String>,
}
