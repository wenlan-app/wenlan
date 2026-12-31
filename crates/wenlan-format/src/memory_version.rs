// SPDX-License-Identifier: Apache-2.0
//! A library memory and its version history, shared by sync and the online reader.

use crate::error::FormatError;
use crate::format::memory::{self, MemoryFile};
use crate::version::{invalid, sha256_hex, version_sha, Author, AuthorKind, Versioned};

/// The frontmatter key of a version's sharing facts.
const SHARED_KEY: &str = "shared";

// ===== One version =====

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemMeta {
    pub parent: Option<String>,
    pub merged: Vec<String>,
    pub author: Author,
    pub ts: String,
    /// The version forgets the memory.
    pub deleted: bool,
}

/// A memory version read from the folder.
#[derive(Debug, Clone, PartialEq)]
pub struct MemVersion {
    /// The file's name without its extension: the sha256 of its bytes.
    pub sha: String,
    pub meta: MemMeta,
    /// The memory as written, without the `shared` key.
    pub file: MemoryFile,
    /// [`state_digest`] of `file`.
    pub digest: String,
}

impl MemVersion {
    /// Written for a memory the person deleted for good: it holds no text.
    pub fn is_delete_marker(&self) -> bool {
        self.meta.deleted && self.file.text.is_empty()
    }
}

impl Versioned for MemVersion {
    fn sha(&self) -> &str {
        &self.sha
    }
    fn parents(&self) -> Vec<&str> {
        self.meta
            .parent
            .iter()
            .chain(self.meta.merged.iter())
            .map(String::as_str)
            .collect()
    }
    fn ts(&self) -> &str {
        &self.meta.ts
    }
    fn by_person(&self) -> bool {
        self.meta.author.kind == AuthorKind::Person
    }
}

fn text(value: &str) -> serde_yaml::Value {
    serde_yaml::Value::String(value.to_string())
}

/// Writes a version file.
pub fn render(file: &MemoryFile, meta: &MemMeta) -> String {
    let mut author = serde_yaml::Mapping::new();
    author.insert(text("member"), text(&meta.author.member));
    author.insert(text("kind"), text(meta.author.kind.as_str()));
    if let Some(agent) = &meta.author.agent {
        author.insert(text("agent"), text(agent));
    }
    let mut shared = serde_yaml::Mapping::new();
    if let Some(parent) = &meta.parent {
        shared.insert(text("parent"), text(parent));
    }
    if !meta.merged.is_empty() {
        shared.insert(
            text("merged"),
            serde_yaml::Value::Sequence(meta.merged.iter().map(|sha| text(sha)).collect()),
        );
    }
    shared.insert(text("author"), serde_yaml::Value::Mapping(author));
    shared.insert(text("ts"), text(&meta.ts));
    if meta.deleted {
        shared.insert(text("deleted"), serde_yaml::Value::Bool(true));
    }
    let mut file = file.clone();
    file.other.shift_remove(SHARED_KEY);
    file.other
        .insert(text(SHARED_KEY), serde_yaml::Value::Mapping(shared));
    memory::render(&file)
}

fn scalar(map: &serde_yaml::Mapping, name: &str) -> Option<String> {
    match map.get(name)? {
        serde_yaml::Value::String(value) => Some(value.clone()),
        _ => None,
    }
}

/// Reads the version file `name` from its bytes. A file whose bytes do not
/// match its name is not a whole version.
pub fn parse(name: &str, bytes: &[u8]) -> Result<MemVersion, FormatError> {
    let sha = version_sha(name).ok_or_else(|| invalid(format!("{name} is not a version")))?;
    if sha256_hex(bytes) != sha {
        return Err(invalid(format!("{name} does not match its name")));
    }
    let body = std::str::from_utf8(bytes).map_err(|_| invalid(format!("{name} is not text")))?;
    let mut file = memory::parse(body)?;
    let Some(serde_yaml::Value::Mapping(shared)) = file.other.shift_remove(SHARED_KEY) else {
        return Err(invalid(format!("{name} has no shared key")));
    };
    let Some(serde_yaml::Value::Mapping(author)) = shared.get("author") else {
        return Err(invalid(format!("{name} names no author")));
    };
    let author = Author {
        member: scalar(author, "member").ok_or_else(|| invalid(format!("{name}: no member")))?,
        kind: match scalar(author, "kind").as_deref() {
            Some("person") => AuthorKind::Person,
            Some("ai") => AuthorKind::Ai,
            Some("unknown") => AuthorKind::Unknown,
            _ => {
                return Err(invalid(format!(
                    "{name}: author kind is not person, ai, or unknown"
                )))
            }
        },
        agent: scalar(author, "agent"),
    };
    let merged = match shared.get("merged") {
        None => Vec::new(),
        Some(serde_yaml::Value::Sequence(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| invalid(format!("{name}: merged is not a list of versions")))?,
        Some(_) => return Err(invalid(format!("{name}: merged is not a list"))),
    };
    let deleted = match shared.get("deleted") {
        None => false,
        Some(serde_yaml::Value::Bool(deleted)) => *deleted,
        Some(_) => return Err(invalid(format!("{name}: deleted is not true or false"))),
    };
    let digest = state_digest(&file);
    Ok(MemVersion {
        sha: sha.to_string(),
        meta: MemMeta {
            parent: scalar(&shared, "parent"),
            merged,
            author,
            ts: scalar(&shared, "ts").unwrap_or_default(),
            deleted,
        },
        file,
        digest,
    })
}

/// What two versions, or a version and the memory here, are compared by:
/// the memory file without what enrichment works out (title, importance,
/// retrieval cue), so enrichment on either computer is never a change, and
/// without its creation time, which no one edits.
pub fn state_digest(file: &MemoryFile) -> String {
    let mut file = file.clone();
    file.title = None;
    file.importance = None;
    file.created = None;
    file.other.shift_remove("cue");
    sha256_hex(memory::render(&file).as_bytes())
}
