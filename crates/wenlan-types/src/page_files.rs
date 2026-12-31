// SPDX-License-Identifier: Apache-2.0
//! Wire types for the original files a page names.
//!
//! A material card is a `> [!material] Title` callout. Every full path it holds
//! in backticks is one original file or folder, which stays where it is. So is a
//! picture, video or sound the rest of the page names that way.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// A full path on this computer: `/…`, `~/…` or `C:\…`. A network share
/// (`\\server`, `//server`, and Windows also takes `/\server`) is not one: only
/// looking at it would sign in there.
pub fn is_full_path(text: &str) -> bool {
    let bytes = text.as_bytes();
    let drive = bytes.len() > 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    // What follows the one slash of `/…` and `~/…` may not be another.
    let below = |start: &str| {
        text.strip_prefix(start)
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with(['/', '\\']))
    };
    below("/") || below("~/") || drive
}

/// The MIME type of an original a browser can show, by its extension.
pub fn media_type(path: &str) -> Option<&'static str> {
    let extension = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "aac" => "audio/aac",
        _ => return None,
    })
}

/// Whether an original counts wherever a page names it, not only on a card: a
/// picture, video or sound by its full path.
pub fn is_followed_anywhere(path: &str) -> bool {
    is_full_path(path) && !path.ends_with(['/', '\\']) && media_type(path).is_some()
}

/// Whether a page may name an original: it has a material card, or a path that
/// is followed anywhere, in backticks. Cheap; misses only a path that itself
/// holds a backtick.
pub fn names_originals(content: &str) -> bool {
    content.to_ascii_lowercase().contains("[!material]")
        || content
            .split('`')
            .any(|piece| is_followed_anywhere(piece.trim()))
}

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

/// Where another page names the same original, the folder it is in, or
/// a file inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageFileUse {
    pub page_id: String,
    pub title: String,
    /// The title of its card, or the file's name when only the text names it.
    pub card: String,
    /// What that page says came of it, in its own words: `Picked: calmer`,
    /// `Dropped for Hall: too dark`. A pick for one film says nothing of another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
}

/// A card's `Dropped: reason` line, or `Dropped for <other card>: reason`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageFileDropped {
    /// Empty when the line gives none.
    pub reason: String,
    /// The card picked instead, on the page that holds the line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked: Option<String>,
    /// The card that holds the line; absent when it is this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<PageFileUse>,
}

/// One original a page names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageFile {
    /// The card's title, or the file's name when only the text names it.
    pub card: String,
    /// The path exactly as the page writes it.
    pub path: String,
    pub kind: PageFileKind,
    pub state: PageFileState,
    /// Files of a changed folder that changed or are gone, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_files: Vec<String>,
    /// Files that came into a folder since it was first seen or last said to be
    /// fine and that the page does not name, by name. Not a change to the page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub new_files: Vec<String>,
    /// Other pages that name it. Filled in when a page's files are listed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_in: Vec<PageFileUse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped: Option<PageFileDropped>,
    /// What this page says came of it, as in [`PageFileUse::said`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// How many files of a very big folder are not followed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub not_checked: usize,
}

impl PageFile {
    /// Why the material was dropped, and on which page when it is not this one.
    pub fn dropped_text(&self) -> Option<String> {
        let dropped = self.dropped.as_ref()?;
        let mut text = "dropped".to_owned();
        if let Some(on) = &dropped.on {
            text.push_str(&format!(" on \"{}\"", on.title));
        }
        if let Some(picked) = &dropped.picked {
            text.push_str(&format!(" for \"{picked}\""));
        }
        if !dropped.reason.is_empty() {
            text.push_str(&format!(": {}", dropped.reason));
        }
        Some(text)
    }

    /// The same, only when another page dropped it: this page still uses it.
    pub fn dropped_elsewhere(&self) -> Option<String> {
        self.dropped.as_ref()?.on.as_ref()?;
        self.dropped_text()
    }
}

/// Names in a long list that are worth reading.
const FEW: usize = 100;

/// The first names, then how many more there are.
pub fn few_names(names: &[String]) -> Vec<String> {
    let mut few: Vec<String> = names.iter().take(FEW).cloned().collect();
    if names.len() > FEW {
        few.push(format!("and {} more", names.len() - FEW));
    }
    few
}

fn is_zero(count: &usize) -> bool {
    *count == 0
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

impl FindPageFileResponse {
    /// The one place found is where the page says. `home` stands for a leading `~`.
    pub fn only_where_named(&self, path: &str, home: Option<&std::path::Path>) -> bool {
        let named = match (path.strip_prefix("~/"), home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => path.into(),
        };
        matches!(self.found.as_slice(), [at] if std::path::Path::new(at) == named)
    }
}
