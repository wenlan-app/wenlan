// SPDX-License-Identifier: Apache-2.0
//! One page version in the shared folder, and how the folder is read.
//!
//! A version file is today's page file (`store::format::page`) with one more
//! frontmatter key, `shared`:
//!
//! ```text
//! ---
//! id: page_…
//! title: Seating plan
//! type: page
//! tags: []
//! created: …
//! modified: …
//! shared:
//!   parent: <sha256 of the version this one was written over>
//!   merged: [<sha256 of other latest versions this one replaces>]
//!   body_digest: <sha256 of the body>
//!   author:
//!     member: <member id>
//!     kind: person | ai
//!     agent: <AI tool, when kind is ai and it is known>
//!   ts: <when it was written; for display, and to pick between two
//!        versions written at the same time>
//!   device: <the library: the computer that wrote it>
//!   archived: true   (only on a version that archives the page)
//! ---
//! ```
//!
//! A version of the whole library (`Scope::Library`) also carries the page's
//! Space in a `space` key beside `shared`, left out for an Unfiled page.
//!
//! A version's content is its title (the page's own `title` key), its body
//! and whether it archives the page ([`State`]): a rename is a new version
//! even when the body is the same, and so is an archive (a tombstone that
//! keeps the last title and body, so a restore brings them back). Only the
//! version written for a page the person deleted for good holds no text
//! ([`delete_marker`]); each member who has the page still has its text.
//!
//! `parent` is left out on a page's first version, `merged` when it is
//! empty and `archived` when it is false. The file is named by the sha256 of its bytes, so a file that is
//! still arriving, or was changed, does not match its name and is skipped
//! until it is whole.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::FormatError;
use crate::format::page::{self, PageFile};

/// The frontmatter key that holds a version's sharing facts.
const SHARED_KEY: &str = "shared";

/// The frontmatter key of a library version's Space (see `Scope::Library`).
pub const SPACE_KEY: &str = "space";

/// The frontmatter key of a [`delete_marker`].
const DELETED_KEY: &str = "deleted";

/// `members/<member_id>/pages/<page_id>/<sha256>.md`.
pub const MEMBERS_DIR: &str = "members";
pub const PAGES_DIR: &str = "pages";
/// `members/<member_id>/memories/<memory_id>/<sha256>.wlv` (the library only).
pub const MEMORIES_DIR: &str = "memories";
/// `members/<member_id>/rules/<part>/<sha256>.wlv` (the library only).
pub const RULES_DIR: &str = "rules";
/// `members/<member_id>/skills/<name>/<sha256>.wlv` (the library only).
pub const SKILLS_DIR: &str = "skills";
/// `members/<member_id>/order/sidebar/<sha256>.wlv` (the library only).
pub const ORDER_DIR: &str = "order";
/// `members/<member_id>/proposals/<page_id>/<sha256>.wlv`: an AI tool's change
/// to a locked page, waiting for a member to take it. A version file with
/// `proposal: true`; it never takes part in picking a page's head.
pub const PROPOSALS_DIR: &str = "proposals";
/// `members/<member_id>/decisions/<page_id>/<sha256>.wlv`: that member took
/// or turned down a proposal. A version file with `decides` and `decision`
/// and an empty body.
pub const DECISIONS_DIR: &str = "decisions";
/// Every folder a member writes files in, as `members/<id>/<kind>/<page>/`.
pub const KIND_DIRS: [&str; 3] = [PAGES_DIR, PROPOSALS_DIR, DECISIONS_DIR];

/// A member's answer to a proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decides {
    /// The proposal's sha.
    pub proposal: String,
    /// Taken (`accepted`) or turned down (`rejected`).
    pub accepted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorKind {
    Person,
    Ai,
    Unknown,
}

impl AuthorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AuthorKind::Person => "person",
            AuthorKind::Ai => "ai",
            AuthorKind::Unknown => "unknown",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "person" => Some(AuthorKind::Person),
            "ai" => Some(AuthorKind::Ai),
            "unknown" => Some(AuthorKind::Unknown),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
    pub member: String,
    pub kind: AuthorKind,
    pub agent: Option<String>,
}

/// The `shared` frontmatter of a version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionMeta {
    pub parent: Option<String>,
    pub merged: Vec<String>,
    pub body_digest: String,
    pub author: Author,
    pub ts: String,
    /// The version archives the page.
    pub archived: bool,
    /// The page is locked for review: an AI tool's change to it waits for a
    /// member to take it. Old versions without the key read as unlocked.
    pub locked: bool,
    /// The file is a proposal, not a version (see [`PROPOSALS_DIR`]).
    pub proposal: bool,
    /// The file is a decision on a proposal (see [`DECISIONS_DIR`]).
    pub decides: Option<Decides>,
    /// The library: the computer that wrote the version (its id in
    /// `space.json`). Older versions have none.
    pub device: Option<String>,
    /// Host-issued witness for the page's current continuous stay in a
    /// shared Space. Member edits inherit it from their parent version.
    pub stay: Option<String>,
}

/// What two versions, or a version and the page here, are compared by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub title: String,
    pub body_digest: String,
    pub archived: bool,
    /// The page's Space, for the library only: [`PageVersion::state`] and a
    /// Space or page share leave it `None`.
    pub space: Option<String>,
    pub locked: bool,
}

/// A version read from the folder.
#[derive(Debug, Clone, PartialEq)]
pub struct PageVersion {
    /// The file's name without `.md`: the sha256 of its bytes.
    pub sha: String,
    pub meta: VersionMeta,
    /// The page as written, without the `shared` key.
    pub page: PageFile,
}

impl PageVersion {
    pub fn state(&self) -> State {
        State {
            title: self.page.title.clone(),
            body_digest: self.meta.body_digest.clone(),
            archived: self.meta.archived,
            locked: self.meta.locked,
            space: None,
        }
    }

    /// The Space a library version names (its frontmatter `space`; none for
    /// a page that was Unfiled).
    pub fn space(&self) -> Option<&str> {
        match self.page.other.get(SPACE_KEY) {
            Some(serde_yaml::Value::String(space)) => Some(space.as_str()),
            _ => None,
        }
    }

    /// Whether this is a [`delete_marker`]: it archives the page and holds
    /// none of its text.
    pub fn is_delete_marker(&self) -> bool {
        self.meta.archived
            && matches!(
                self.page.other.get(DELETED_KEY),
                Some(serde_yaml::Value::Bool(true))
            )
    }
}

/// The page file of a version that tells the others the person deleted
/// `page` for good: none of its words, only its id and (the library) its
/// Space. The title is a fixed one, and the text is empty, so a Wenlan from
/// before these markers can take it like any archived version.
pub fn delete_marker(page: &PageFile) -> PageFile {
    let mut marker = PageFile::new("Deleted page", "");
    marker.id = page.id.clone();
    marker.kind = page.kind;
    marker
        .other
        .insert(key(DELETED_KEY), serde_yaml::Value::Bool(true));
    if let Some(space) = page.other.get(SPACE_KEY) {
        marker.other.insert(key(SPACE_KEY), space.clone());
    }
    marker
}

/// Removes `member`'s versions `shas` of `id` from `kind`, also from the
/// second folder Google Drive makes ([`sub_dirs`]). One that is already gone
/// is fine.
pub fn remove_versions(
    folder: &Path,
    member: &str,
    kind: &str,
    id: &str,
    shas: &[String],
) -> std::io::Result<()> {
    if !is_safe_id(member)
        || !is_safe_id(id)
        || matches!(kind, "" | "." | "..")
        || kind.contains(['/', '\\'])
        || shas
            .iter()
            .any(|sha| sha.is_empty() || !sha.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Ok(());
    }
    let named = |dir: &Path, name: &str| -> Vec<PathBuf> {
        sub_dirs(dir)
            .into_iter()
            .filter(|(found, _)| found == name)
            .map(|(_, path)| path)
            .collect()
    };
    for member_dir in named(&folder.join(MEMBERS_DIR), member) {
        for dir in named(&member_dir.join(kind), id) {
            for sha in shas {
                for ext in [VERSION_EXT, OLD_VERSION_EXT] {
                    match std::fs::remove_file(dir.join(format!("{sha}.{ext}"))) {
                        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                            return Err(error)
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Stable for one page incarnation's continuous membership in one Space.
pub fn stay_token(incarnation: &str, space_id: &str, stay_start_version: i64) -> String {
    sha256_hex(
        format!("wenlan-space-stay-v1\0{incarnation}\0{space_id}\0{stay_start_version}").as_bytes(),
    )
}

/// The digest two versions are compared by: the page's text.
pub fn body_digest(body: &str) -> String {
    sha256_hex(body.as_bytes())
}

/// The extension version files are written with. Not `.md`, so an AI tool
/// browsing a shared folder (a Drive connector) does not take the history
/// of a page for notes and answer from an old version.
pub const VERSION_EXT: &str = "wlv";
/// The extension older Wenlans wrote; still read.
const OLD_VERSION_EXT: &str = "md";

/// A version file's name, `<sha256>.wlv` (or `<sha256>.md` as older
/// Wenlans wrote), when `name` is one.
pub fn version_sha(name: &str) -> Option<&str> {
    let (sha, ext) = name.rsplit_once('.')?;
    if ext != VERSION_EXT && ext != OLD_VERSION_EXT {
        return None;
    }
    (sha.len() == 64
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    .then_some(sha)
}

/// The file name a version with `sha` is written under.
pub fn version_file_name(sha: &str) -> String {
    format!("{sha}.{VERSION_EXT}")
}

/// Whether the version file at `path`, under either extension, is there.
pub fn version_file_exists(path: &Path) -> bool {
    path.exists()
        || [VERSION_EXT, OLD_VERSION_EXT]
            .iter()
            .any(|ext| path.with_extension(ext).exists())
}

/// A version file's path with no extension, so the same version under the
/// old and new name compares equal.
pub fn version_key(path: &str) -> &str {
    path.strip_suffix(&format!(".{VERSION_EXT}"))
        .or_else(|| path.strip_suffix(&format!(".{OLD_VERSION_EXT}")))
        .unwrap_or(path)
}

/// A name that is safe as one folder name on every platform: a page or
/// member id.
pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn text(value: &str) -> serde_yaml::Value {
    serde_yaml::Value::String(value.to_string())
}

fn key(name: &str) -> serde_yaml::Value {
    text(name)
}

/// Writes a version file.
pub fn render(page: &PageFile, meta: &VersionMeta) -> String {
    let mut author = serde_yaml::Mapping::new();
    author.insert(key("member"), text(&meta.author.member));
    author.insert(key("kind"), text(meta.author.kind.as_str()));
    if let Some(agent) = &meta.author.agent {
        author.insert(key("agent"), text(agent));
    }
    let mut shared = serde_yaml::Mapping::new();
    if let Some(parent) = &meta.parent {
        shared.insert(key("parent"), text(parent));
    }
    if !meta.merged.is_empty() {
        shared.insert(
            key("merged"),
            serde_yaml::Value::Sequence(meta.merged.iter().map(|sha| text(sha)).collect()),
        );
    }
    shared.insert(key("body_digest"), text(&meta.body_digest));
    shared.insert(key("author"), serde_yaml::Value::Mapping(author));
    shared.insert(key("ts"), text(&meta.ts));
    if let Some(device) = &meta.device {
        shared.insert(key("device"), text(device));
    }
    if let Some(stay) = &meta.stay {
        shared.insert(key("stay"), text(stay));
    }
    if meta.archived {
        shared.insert(key("archived"), serde_yaml::Value::Bool(true));
    }
    if meta.locked {
        shared.insert(key("locked"), serde_yaml::Value::Bool(true));
    }
    if meta.proposal {
        shared.insert(key("proposal"), serde_yaml::Value::Bool(true));
    }
    if let Some(decides) = &meta.decides {
        shared.insert(key("decides"), text(&decides.proposal));
        shared.insert(
            key("decision"),
            text(if decides.accepted {
                "accepted"
            } else {
                "rejected"
            }),
        );
    }

    let mut page = page.clone();
    page.other.shift_remove(SHARED_KEY);
    page.other
        .insert(key(SHARED_KEY), serde_yaml::Value::Mapping(shared));
    page::render(&page)
}

pub fn invalid(why: impl Into<String>) -> FormatError {
    FormatError::Validation(why.into())
}

fn scalar(map: &serde_yaml::Mapping, name: &str) -> Option<String> {
    match map.get(name)? {
        serde_yaml::Value::String(value) => Some(value.clone()),
        _ => None,
    }
}

/// Reads the version file `name` (`<sha256>.md`) from its bytes. A file
/// whose bytes do not match its name, or whose body does not match its
/// `body_digest`, is not a whole version.
pub fn parse(name: &str, bytes: &[u8]) -> Result<PageVersion, FormatError> {
    let sha = version_sha(name).ok_or_else(|| invalid(format!("{name} is not a version")))?;
    if sha256_hex(bytes) != sha {
        return Err(invalid(format!("{name} does not match its name")));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid(format!("{name} is not text")))?;
    let mut page = page::parse(text, "")?;
    if page.id.as_deref().is_none_or(|id| id.is_empty()) {
        return Err(invalid(format!("{name} names no page")));
    }
    let Some(serde_yaml::Value::Mapping(shared)) = page.other.shift_remove(SHARED_KEY) else {
        return Err(invalid(format!("{name} has no shared key")));
    };
    let Some(serde_yaml::Value::Mapping(author)) = shared.get("author") else {
        return Err(invalid(format!("{name} names no author")));
    };
    let author = Author {
        member: scalar(author, "member").ok_or_else(|| invalid(format!("{name}: no member")))?,
        kind: scalar(author, "kind")
            .as_deref()
            .and_then(AuthorKind::parse)
            .ok_or_else(|| {
                invalid(format!(
                    "{name}: author kind must be person, ai, or unknown"
                ))
            })?,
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
    let meta = VersionMeta {
        parent: scalar(&shared, "parent"),
        merged,
        body_digest: scalar(&shared, "body_digest")
            .ok_or_else(|| invalid(format!("{name}: no body_digest")))?,
        author,
        ts: scalar(&shared, "ts").unwrap_or_default(),
        device: scalar(&shared, "device"),
        stay: scalar(&shared, "stay"),
        archived: match shared.get("archived") {
            None => false,
            Some(serde_yaml::Value::Bool(archived)) => *archived,
            Some(_) => return Err(invalid(format!("{name}: archived is not true or false"))),
        },
        locked: match shared.get("locked") {
            None => false,
            Some(serde_yaml::Value::Bool(locked)) => *locked,
            Some(_) => return Err(invalid(format!("{name}: locked is not true or false"))),
        },
        proposal: match shared.get("proposal") {
            None => false,
            Some(serde_yaml::Value::Bool(proposal)) => *proposal,
            Some(_) => return Err(invalid(format!("{name}: proposal is not true or false"))),
        },
        decides: match scalar(&shared, "decides") {
            None => None,
            Some(proposal) => Some(Decides {
                proposal,
                accepted: match scalar(&shared, "decision").as_deref() {
                    Some("accepted") => true,
                    Some("rejected") => false,
                    _ => {
                        return Err(invalid(format!(
                            "{name}: decision is not accepted or rejected"
                        )))
                    }
                },
            }),
        },
    };
    if meta.body_digest != body_digest(&page.body) {
        return Err(invalid(format!("{name}: body does not match body_digest")));
    }
    Ok(PageVersion {
        sha: sha.to_string(),
        meta,
        page,
    })
}

/// The latest version of a page: the leaves of the parent graph (versions no
/// other version was written over), and the one every member picks among
/// them.
#[derive(Debug)]
pub struct Head<'a, T = PageVersion> {
    pub winner: &'a T,
    pub leaves: Vec<&'a T>,
}

/// What [`head_of`] needs of a version: a page version, or a memory
/// version (`memories`), which share the parent graph and the pick.
pub trait Versioned {
    fn sha(&self) -> &str;
    fn parents(&self) -> Vec<&str>;
    fn ts(&self) -> &str;
    /// A person made this version (not an AI tool). Between edits made at
    /// the same time, a person's wins over an AI's.
    fn by_person(&self) -> bool;
}

impl<T: Versioned> Versioned for std::sync::Arc<T> {
    fn sha(&self) -> &str {
        self.as_ref().sha()
    }
    fn parents(&self) -> Vec<&str> {
        self.as_ref().parents()
    }
    fn ts(&self) -> &str {
        self.as_ref().ts()
    }
    fn by_person(&self) -> bool {
        self.as_ref().by_person()
    }
}

/// Whether the version `sha`, which this computer wrote, is neither here nor
/// what another version comes from: it was lost before anyone took it.
pub fn is_lost<T: Versioned>(versions: &[T], sha: &str) -> bool {
    !versions
        .iter()
        .any(|version| version.sha() == sha || version.parents().contains(&sha))
}

/// Whether a person edited it on another computer after it was deleted for
/// good here (`deleted_at`): that edit wins, as [`head`] picks.
pub fn is_edited_after<T: Versioned>(winner: &T, deleted_at: Option<i64>) -> bool {
    let edited_at = ts_key(winner.ts()).map(|at| at.timestamp());
    winner.by_person() && edited_at.is_some_and(|at| deleted_at.is_some_and(|gone| at > gone))
}

impl Versioned for PageVersion {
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

pub fn ts_key(ts: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|at| at.with_timezone(&chrono::Utc))
}

/// The head of `versions` (one page's versions from every member). Two or
/// more leaves are edits made at the same time: a person's wins over an AI
/// tool's, then the later `ts`, then the larger sha, so every member picks
/// the same one.
pub fn head(versions: &[PageVersion]) -> Option<Head<'_>> {
    head_of(versions)
}

/// [`head`] for any kind of version.
pub fn head_of<T: Versioned>(versions: &[T]) -> Option<Head<'_, T>> {
    let replaced: HashSet<&str> = versions
        .iter()
        .flat_map(|version| version.parents())
        .collect();
    let mut leaves: Vec<&T> = versions
        .iter()
        .filter(|version| !replaced.contains(version.sha()))
        .collect();
    if leaves.is_empty() {
        // Only a forged cycle has no leaf; still pick one the same way.
        leaves = versions.iter().collect();
    }
    leaves.sort_by(|a, b| {
        (a.by_person(), ts_key(a.ts()), a.sha())
            .cmp(&(b.by_person(), ts_key(b.ts()), b.sha()))
            .reverse()
    });
    Some(Head {
        winner: leaves.first().copied()?,
        leaves,
    })
}

/// Every whole version in the folder, by page id.
#[derive(Debug, Default)]
pub struct FolderRead {
    pub pages: HashMap<String, Vec<PageVersion>>,
    /// Proposals by page (see [`PROPOSALS_DIR`]).
    pub proposals: HashMap<String, Vec<PageVersion>>,
    /// Decisions by page (see [`DECISIONS_DIR`]).
    pub decisions: HashMap<String, Vec<PageVersion>>,
    /// Files that are not whole versions yet: a cloud placeholder
    /// (`.<name>.icloud`), a file still arriving, or a damaged one.
    pub skipped: u32,
}

/// `<name>` when `name` is `<name> (N)`: the second folder Google Drive
/// keeps when two computers made the same new folder before seeing each
/// other's. Its versions are read as the folder's own (their names are
/// their sha, so the two never hold different files under one name).
fn drive_copy_of(name: &str) -> Option<&str> {
    let (base, rest) = name.rsplit_once(" (")?;
    let number = rest.strip_suffix(')')?;
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(base)
}

pub fn sub_dirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .map(|(name, path)| (drive_copy_of(&name).unwrap_or(&name).to_string(), path))
        .filter(|(name, _)| is_safe_id(name))
        .collect();
    out.sort();
    out
}

/// [`sub_dirs`] for who must know that there are none: a folder or an entry
/// that is there and can't be read is an error, where [`sub_dirs`] leaves
/// out that one and keeps the others.
pub fn listed_sub_dirs(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let name = drive_copy_of(&name).unwrap_or(&name);
        if is_safe_id(name) {
            out.push((name.to_string(), entry.path()));
        }
    }
    out.sort();
    Ok(out)
}

/// Reads every member's versions. A file that cannot be read is skipped and
/// counted; reading goes on.
/// Proposals and decisions that cannot be read yet are not counted: only
/// a version not read yet holds back writing over a page.
pub fn read_folder(folder: &Path) -> FolderRead {
    read_folder_pages(folder, None)
}

/// The versions, proposals and decisions of a single page in the folder.
pub fn read_page(folder: &Path, page_id: &str) -> FolderRead {
    read_folder_pages(folder, Some(page_id))
}

fn read_folder_pages(folder: &Path, page_id: Option<&str>) -> FolderRead {
    let mut read = FolderRead::default();
    let mut seen = HashSet::new();
    for (member, member_dir) in sub_dirs(&folder.join(MEMBERS_DIR)) {
        for kind in KIND_DIRS {
            read_kind(&mut read, &mut seen, &member, &member_dir, kind, page_id);
        }
    }
    read
}

/// A file read from `kind` is taken only when it is that kind of file: a
/// proposal or decision filed under `pages/` must never become a page's head.
fn read_kind(
    read: &mut FolderRead,
    seen: &mut HashSet<String>,
    member: &str,
    member_dir: &Path,
    kind: &str,
    target: Option<&str>,
) {
    let counts = kind == PAGES_DIR;
    {
        for (page_id, page_dir) in sub_dirs(&member_dir.join(kind)) {
            if target.is_some_and(|target| target != page_id) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&page_dir) else {
                read.skipped += u32::from(counts);
                continue;
            };
            for entry in entries.flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name.ends_with(".icloud") {
                    read.skipped += u32::from(counts);
                    continue;
                }
                if version_sha(&name).is_none() {
                    // A temp file being written, or something not ours.
                    continue;
                }
                let version = std::fs::read(entry.path())
                    .map_err(FormatError::from)
                    .and_then(|bytes| parse(&name, &bytes));
                match version {
                    Ok(version)
                        if version.page.id.as_deref() == Some(page_id.as_str())
                            && version.meta.author.member == member
                            && file_kind(&version.meta) == kind =>
                    {
                        if seen.insert(version.sha.clone()) {
                            let into = match kind {
                                PROPOSALS_DIR => &mut read.proposals,
                                DECISIONS_DIR => &mut read.decisions,
                                _ => &mut read.pages,
                            };
                            into.entry(page_id.clone()).or_default().push(version);
                        }
                    }
                    Ok(_) => {
                        log::warn!(
                            "[shared_space] {name} is filed under another page, member or kind"
                        );
                        read.skipped += u32::from(counts);
                    }
                    Err(error) => {
                        log::debug!("[shared_space] skipping {name}: {error}");
                        read.skipped += u32::from(counts);
                    }
                }
            }
        }
    }
}

/// The folder a file with `meta` belongs in.
pub fn file_kind(meta: &VersionMeta) -> &'static str {
    if meta.decides.is_some() {
        DECISIONS_DIR
    } else if meta.proposal {
        PROPOSALS_DIR
    } else {
        PAGES_DIR
    }
}

/// Writes one version under `members/<member>/pages/<page_id>/`. Written to
/// a temp file in the same folder, then renamed, and never over a file that
/// is already there (a file with this name has these bytes). Returns the
/// version's sha and whether a file was written.
pub fn write_version(
    folder: &Path,
    member: &str,
    page_id: &str,
    text: &str,
) -> Result<(String, bool), FormatError> {
    write_file(folder, member, PAGES_DIR, page_id, text)
}

/// [`write_version`] for the versions of `kind` (`pages`, `memories`).
pub fn write_version_under(
    folder: &Path,
    kind: &str,
    member: &str,
    id: &str,
    text: &str,
) -> Result<(String, bool), FormatError> {
    write_file(folder, member, kind, id, text)
}

/// `dir`, which exists, spelled so that a temp file in it can be renamed.
/// A team's version files pass the 260 characters Windows allows in a plain
/// path; std's own calls lift that limit, and `tempfile`'s rename does not.
pub fn long_path_folder(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
    } else {
        dir.to_path_buf()
    }
}

/// [`write_version`] into `kind` (one of [`KIND_DIRS`], or the library's
/// [`MEMORIES_DIR`], [`RULES_DIR`], [`SKILLS_DIR`] and [`ORDER_DIR`]).
pub fn write_file(
    folder: &Path,
    member: &str,
    kind: &str,
    id: &str,
    text: &str,
) -> Result<(String, bool), FormatError> {
    use std::io::Write;
    if !KIND_DIRS.contains(&kind)
        && ![MEMORIES_DIR, RULES_DIR, SKILLS_DIR, ORDER_DIR].contains(&kind)
    {
        return Err(invalid(format!("{kind} is not a shared folder kind")));
    }
    if !is_safe_id(member) || !is_safe_id(id) {
        return Err(invalid(format!(
            "{member}/{id} is not a folder name a version can go in"
        )));
    }
    let sha = sha256_hex(text.as_bytes());
    let dir = folder.join(MEMBERS_DIR).join(member).join(kind).join(id);
    std::fs::create_dir_all(&dir)?;
    let dir = long_path_folder(&dir);
    let path = dir.join(version_file_name(&sha));
    if version_file_exists(&path) {
        return Ok((sha, false));
    }
    let mut tmp = tempfile::Builder::new()
        .prefix(".writing-")
        .tempfile_in(&dir)?;
    tmp.write_all(text.as_bytes())?;
    tmp.flush()?;
    match tmp.persist_noclobber(&path) {
        Ok(_) => Ok((sha, true)),
        Err(_) if path.exists() => Ok((sha, false)),
        Err(error) => Err(FormatError::Io(error.error)),
    }
}

#[cfg(test)]
#[path = "version_test.rs"]
mod tests;
