// SPDX-License-Identifier: Apache-2.0
//! The library's memories: what a person or their AI tool saved, shared
//! between the person's own computers through the library folder. Only
//! [`Scope::Library`](super::Scope::Library) does this; a Space or a page
//! share, and a team server, never carry a memory.
//!
//! ```text
//! <engine>/members/<member>/memories/<memory_id>/<sha256>.wlv
//! ```
//!
//! A version is the memory file (`store::format::memory`: the same text and
//! frontmatter the backstage export writes) with one more frontmatter key,
//! `shared`: `parent`, `merged`, `author` (`member`, `kind` person or ai,
//! `agent`), `ts`, and `deleted: true` on a tombstone (the person forgot the
//! memory here; the version keeps its last text, so a restore brings it
//! back. One the person deleted for good holds no text, and the versions it
//! replaces are removed from the folder on the next pass). Versions are written once, named by the sha256 of their bytes, and
//! the head is picked the way a page's is (`version::head_of`): later `ts`
//! wins, the larger sha when they tie. `ts` is when the memory was edited
//! (older Wenlans wrote the time of the sync). Text that lost is kept by the
//! computer that wrote it as an earlier version of the memory: a memory of
//! its own that the winner `supersedes`, which the others get too.
//!
//! What is compared is what someone stated ([`state_digest`]): the text and
//! the facts about it (kind when stated, Space, who saved it, pinned,
//! confirmed, …). What enrichment works out (title, importance, retrieval
//! cue, entity links, guessed kind and fields) travels as a seed in a new
//! file but never counts as a change, so two computers enriching the same
//! memory never trade versions. Only memory files are shared, by the same
//! rule the backstage export uses (`is_memory_file`): documents, saved
//! pages and imported chats are source material and stay where they are.
//!
//! A memory made or changed here from the folder is stored the way a capture
//! is (`MemoryDB::apply_shared_memory`): no vector yet, no enrichment
//! receipt, so the embedding catch-up and the ambient lanes take it. What
//! this Wenlan remembers per memory (`MHeld`) is in `app_metadata` under the
//! library's key; a rebuilt database remembers nothing and takes the
//! folder's memories by content, writing no version.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use wenlan_types::shared_space::SharedSyncCounts;

use super::version::{
    self, head_of, invalid, is_safe_id, sha256_hex, sub_dirs, version_file_name, version_sha,
    Author, AuthorKind, Head, Versioned, MEMBERS_DIR, MEMORIES_DIR,
};
use super::{named_space, now_ts, ShareSettings, LIBRARY_KEY};
use crate::db::{MemoryDB, EARLIER_MEMORY_PREFIX};
use crate::error::WenlanError;
use crate::store::export::memories::{is_memory_file, memory_file, one_row};
use crate::store::export::Manifest;
use crate::store::format::memory::{self, MemoryFile};

/// The frontmatter key of a version's sharing facts.
const SHARED_KEY: &str = "shared";

/// A pass that would forget more than this many memories here, and more
/// than half of them, forgets none.
const MASS_FORGET_MIN: usize = 20;

/// The `edited_by` this Wenlan writes in the activity log when it forgets or
/// restores a memory for another computer's version.
const SYNC_AGENT: &str = "library_sync";

// ===== One version =====

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MemMeta {
    pub parent: Option<String>,
    pub merged: Vec<String>,
    pub author: Author,
    pub ts: String,
    /// The version forgets the memory.
    pub deleted: bool,
}

/// A memory version read from the folder.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct MemVersion {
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
    fn is_delete_marker(&self) -> bool {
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
pub(super) fn render(file: &MemoryFile, meta: &MemMeta) -> String {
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
pub(super) fn parse(name: &str, bytes: &[u8]) -> Result<MemVersion, WenlanError> {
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
pub(super) fn state_digest(file: &MemoryFile) -> String {
    let mut file = file.clone();
    file.title = None;
    file.importance = None;
    file.created = None;
    file.other.shift_remove("cue");
    sha256_hex(memory::render(&file).as_bytes())
}

// ===== Reading the folder =====

/// Every whole memory version in the folder, by memory id.
#[derive(Default)]
pub(super) struct FolderRead {
    pub memories: HashMap<String, Vec<Arc<MemVersion>>>,
    /// Files that are not whole versions yet.
    pub skipped: u32,
}

/// Versions already read, by folder and then sha: a version's name is the
/// sha256 of its bytes, so a file seen before is never read or parsed
/// again. Each pass keeps only what it saw.
type Seen = HashMap<PathBuf, HashMap<String, Arc<MemVersion>>>;
static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Default::default);

pub(super) fn read_folder(folder: &Path) -> FolderRead {
    let known = SEEN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(folder)
        .unwrap_or_default();
    let mut now_known: HashMap<String, Arc<MemVersion>> = HashMap::new();
    let mut read = FolderRead::default();
    for (member, member_dir) in sub_dirs(&folder.join(MEMBERS_DIR)) {
        for (id, dir) in sub_dirs(&member_dir.join(MEMORIES_DIR)) {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                read.skipped += 1;
                continue;
            };
            for entry in entries.flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name.ends_with(".icloud") {
                    read.skipped += 1;
                    continue;
                }
                let Some(sha) = version_sha(&name) else {
                    continue;
                };
                if now_known.contains_key(sha) {
                    continue;
                }
                let version = match known.get(sha) {
                    Some(version) => Ok(version.clone()),
                    None => std::fs::read(entry.path())
                        .map_err(WenlanError::from)
                        .and_then(|bytes| parse(&name, &bytes))
                        .map(Arc::new),
                };
                match version {
                    Ok(version)
                        if version.file.id == id && version.meta.author.member == member =>
                    {
                        now_known.insert(version.sha.clone(), version.clone());
                        read.memories.entry(id.clone()).or_default().push(version);
                    }
                    Ok(_) => {
                        log::warn!("[shared_space] {name} is filed under another memory or member");
                        read.skipped += 1;
                    }
                    Err(error) => {
                        log::debug!("[shared_space] skipping {name}: {error}");
                        read.skipped += 1;
                    }
                }
            }
        }
    }
    SEEN.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(folder.to_path_buf(), now_known);
    read
}

// ===== This Wenlan's memories =====

/// A memory here that the library shares.
#[derive(Debug, Clone)]
pub(super) struct Local {
    /// As a version carries it.
    pub file: MemoryFile,
    pub digest: String,
    /// Forgotten here (retired, restorable): the library's tombstone.
    pub forgotten: bool,
    /// When the memory was last changed here, in seconds.
    pub modified: Option<i64>,
}

fn forgotten(head: &crate::db::export_reads::ExportMemoryRow) -> bool {
    head.supersede_mode.as_deref() == Some("evicted")
}

/// The memory file for `chunks`, shaped for sharing: what is stated, plus
/// seeds enrichment would otherwise have to work out again.
fn shaped(
    id: &str,
    chunks: &[&crate::db::export_reads::ExportMemoryRow],
) -> Result<Local, WenlanError> {
    let head = chunks[0];
    let mut file = memory_file(
        id,
        head,
        chunks,
        &mut HashMap::new(),
        &HashMap::new(),
        &mut Manifest::default(),
    );
    one_row(&mut file);
    let gone = forgotten(head);
    file.entity = None;
    file.about.clear();
    for key in [
        "guessed_kind",
        "guessed_fields",
        "summaries",
        "rows",
        "modified",
        "pending",
        "space_rejected",
    ] {
        file.other.shift_remove(key);
    }
    file.space = named_space(file.space.as_deref()).map(str::to_string);
    // Hidden (the default) and forgotten are not stated modes.
    if matches!(file.supersede_mode.as_deref(), Some("hide" | "evicted")) {
        file.supersede_mode = None;
    }
    let digest = state_digest(&file);
    Ok(Local {
        file,
        digest,
        forgotten: gone,
        modified: head.last_modified,
    })
}

fn group(
    rows: &[crate::db::export_reads::ExportMemoryRow],
    own_spaces: &HashSet<String>,
    left_out: &mut HashSet<String>,
) -> Result<BTreeMap<String, Local>, WenlanError> {
    let mut by_id: BTreeMap<&str, Vec<&crate::db::export_reads::ExportMemoryRow>> = BTreeMap::new();
    for row in rows {
        by_id.entry(row.source_id.as_str()).or_default().push(row);
    }
    let mut out = BTreeMap::new();
    for (id, chunks) in by_id {
        let head = chunks[0];
        if !is_memory_file(head) || !is_safe_id(id) {
            continue;
        }
        // Kept out of the library: a Space with its own share carries it.
        if named_space(head.space.as_deref()).is_some_and(|space| own_spaces.contains(space)) {
            left_out.insert(id.to_string());
            continue;
        }
        out.insert(id.to_string(), shaped(id, &chunks)?);
    }
    Ok(out)
}

/// The memories here that the library shares, by id, and the ids it leaves
/// to a Space share.
async fn local_memories(
    db: &MemoryDB,
    own_spaces: &HashSet<String>,
) -> Result<(BTreeMap<String, Local>, HashSet<String>), WenlanError> {
    let rows = db.export_shareable_memory_rows().await?;
    let mut left_out = HashSet::new();
    let local = group(&rows, own_spaces, &mut left_out)?;
    Ok((local, left_out))
}

/// How many memories the library would take from here.
pub(super) async fn how_many_here(
    db: &MemoryDB,
    own_spaces: &HashSet<String>,
) -> Result<usize, WenlanError> {
    let (local, _) = local_memories(db, own_spaces).await?;
    Ok(local.values().filter(|memory| !memory.forgotten).count())
}

/// How many memories the library in this folder holds.
pub(super) fn how_many_in(folder: &Path) -> usize {
    let read = read_folder(folder);
    let newest = read.memories.values().map(|versions| {
        let versions: Vec<MemVersion> = versions.iter().map(|one| (**one).clone()).collect();
        head_of(&versions).is_some_and(|head| !head.winner.meta.deleted)
    });
    newest.filter(|kept| *kept).count()
}

/// One memory here, after something was written.
async fn local_memory(db: &MemoryDB, id: &str) -> Result<Option<Local>, WenlanError> {
    if !is_safe_id(id) {
        return Ok(None);
    }
    let rows = db.export_shareable_memory_rows_of(id).await?;
    Ok(group(&rows, &HashSet::new(), &mut HashSet::new())?.remove(id))
}

// ===== What this Wenlan remembers =====

/// For one memory, the folder version this Wenlan was last in step with and
/// the memory's own state here at that point. It tells an edit or a delete
/// made here from a version the memory still holds, and a memory the person
/// deleted from one this Wenlan never had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct MHeld {
    pub sha: String,
    /// [`Local::digest`] then.
    pub digest: String,
    /// The memory was forgotten (or gone) here then.
    #[serde(default)]
    pub deleted: bool,
    /// Versions that lost to `sha` and whose edits are in the memory here:
    /// the next version written here replaces them too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merged: Vec<String>,
    /// When the version was made: kept if its file is lost and written again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ts: Option<String>,
}

fn held_key() -> String {
    format!("shared_space.held_memories:{LIBRARY_KEY}")
}

async fn read_held(db: &MemoryDB) -> Result<BTreeMap<String, MHeld>, WenlanError> {
    let Some(raw) = db.get_app_metadata(&held_key()).await? else {
        return Ok(BTreeMap::new());
    };
    Ok(serde_json::from_str(&raw).unwrap_or_else(|error| {
        log::warn!("[shared_space] what the library last held of memories cannot be read ({error}); starting over");
        BTreeMap::new()
    }))
}

async fn save_held(db: &MemoryDB, held: &BTreeMap<String, MHeld>) -> Result<(), WenlanError> {
    db.set_app_metadata(&held_key(), &serde_json::to_string(held)?)
        .await
}

// ===== The pass =====

struct MemPass<'a> {
    db: &'a MemoryDB,
    settings: &'a ShareSettings,
    folder: &'a Path,
    own_spaces: &'a HashSet<String>,
    /// The memories the person deleted for good here.
    deleted_for_good: HashSet<String>,
    /// Version files this pass could not read yet.
    unread: u32,
}

/// The library's memories, once per pass, after its pages: what this
/// Wenlan changed is written as new versions, and what the folder's head
/// says is made, changed or forgotten here.
pub(super) async fn sync(
    db: &MemoryDB,
    settings: &ShareSettings,
    settings_path: &Path,
    folder: &Path,
    own_spaces: &HashSet<String>,
    counts: &mut SharedSyncCounts,
) -> Result<(), WenlanError> {
    let (local, left_out) = local_memories(db, own_spaces).await?;
    let mut read = {
        let folder = folder.to_path_buf();
        tokio::task::spawn_blocking(move || read_folder(&folder))
            .await
            .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))?
    };
    super::meeting::still_no_strangers(settings_path, folder).await?;
    read.memories.retain(|id, _| !left_out.contains(id));
    counts.skipped += read.skipped;
    let pass = MemPass {
        db,
        settings,
        folder,
        own_spaces,
        deleted_for_good: db.permanently_deleted_memories().await?,
        unread: read.skipped,
    };
    super::forget_held_of_other_folder(db, &held_key(), folder).await?;
    let mut held = read_held(db).await?;
    let empty = Vec::new();

    // Applying the folder must not forget most of the memories at once (a
    // damaged database or an emptied folder on the other computer).
    let forgetting: HashSet<&str> = local
        .iter()
        .filter(|(_, here)| !here.forgotten)
        .filter(|(id, here)| {
            let versions = read.memories.get(id.as_str()).unwrap_or(&empty);
            let Some(head) = head_of(versions) else {
                return false;
            };
            head.winner.meta.deleted
                && held.get(id.as_str()).is_none_or(|before| {
                    before.sha != head.winner.sha && before.digest == here.digest && !before.deleted
                })
        })
        .map(|(id, _)| id.as_str())
        .collect();
    let hold = if forgetting.len() > MASS_FORGET_MIN && forgetting.len() * 2 > local.len() {
        log::warn!(
            "[shared_space] the folder would forget {} of {} memories here; none is forgotten this pass",
            forgetting.len(),
            local.len()
        );
        forgetting
    } else {
        HashSet::new()
    };

    let ids: std::collections::BTreeSet<&str> = local
        .keys()
        .map(String::as_str)
        .chain(read.memories.keys().map(String::as_str))
        .collect();
    let mut unsaved = false;
    for id in ids {
        if hold.contains(id) {
            counts.memories_held_back += 1;
            continue;
        }
        let versions = read.memories.get(id).unwrap_or(&empty);
        let before = held.get(id).cloned();
        let exported = counts.memories_exported;
        let now = pass
            .one(id, local.get(id), versions, before.as_ref(), counts)
            .await?;
        if let Some(now) = now.filter(|now| before.as_ref() != Some(now)) {
            held.insert(id.to_string(), now);
            unsaved = true;
        }
        // A version written but not remembered would be written again next
        // pass, so it is kept at once.
        if unsaved && counts.memories_exported != exported {
            save_held(db, &held).await?;
            unsaved = false;
        }
    }
    if unsaved {
        save_held(db, &held).await?;
    }
    Ok(())
}

/// What the library's pages do with a version, for a memory.
type Versions = [Arc<MemVersion>];

impl MemPass<'_> {
    fn leaves_to_own_share(&self, version: &MemVersion) -> bool {
        named_space(version.file.space.as_deref())
            .is_some_and(|space| self.own_spaces.contains(space))
    }

    fn newest_with<'v>(&self, versions: &'v Versions, here: &Local) -> Option<&'v Arc<MemVersion>> {
        versions
            .iter()
            .filter(|v| v.digest == here.digest && v.meta.deleted == here.forgotten)
            .max_by(|a, b| (&a.meta.ts, &a.sha).cmp(&(&b.meta.ts, &b.sha)))
    }

    async fn one(
        &self,
        id: &str,
        here: Option<&Local>,
        versions: &Versions,
        held: Option<&MHeld>,
        counts: &mut SharedSyncCounts,
    ) -> Result<Option<MHeld>, WenlanError> {
        let head = head_of(versions);
        match here {
            Some(here) => self.sync_here(id, here, versions, head, held, counts).await,
            None => self.sync_missing(id, versions, head, held, counts).await,
        }
    }

    /// A memory that is here (live or forgotten).
    async fn sync_here(
        &self,
        id: &str,
        here: &Local,
        versions: &Versions,
        head: Option<Head<'_, Arc<MemVersion>>>,
        held: Option<&MHeld>,
        counts: &mut SharedSyncCounts,
    ) -> Result<Option<MHeld>, WenlanError> {
        // Forgotten before it was ever shared: it stays here only. One the
        // folder still has alive (forgotten here while the library was shared
        // through another folder) is forgotten for the others too.
        if here.forgotten
            && held.is_none()
            && head.as_ref().is_none_or(|head| head.winner.meta.deleted)
        {
            return Ok(None);
        }
        let recorded = held.and_then(|held| versions.iter().find(|v| v.sha == held.sha));
        let unchanged_since =
            held.is_some_and(|held| held.digest == here.digest && held.deleted == here.forgotten);
        // The version this memory was last in step with, and whether it was
        // changed here since.
        let mut gone = None;
        let mut lost_ts = None;
        let (base, changed) = match (held, recorded) {
            (Some(_), Some(version)) => (Some(version), !unchanged_since),
            // The version is not in the folder this pass, but the memory did
            // not change here since. Only a head that comes after that version
            // is taken. When nothing is still to be read the file is lost,
            // and the memory here is written again.
            (Some(held), None) if unchanged_since => {
                let behind = head.as_ref().is_none_or(|head| {
                    (head.winner.digest != here.digest
                        || head.winner.meta.deleted != here.forgotten)
                        && !(self.unread == 0
                            && head.winner.is_delete_marker()
                            && super::deleted_since(held.ts.as_deref(), &head.winner.meta.ts))
                        && !super::comes_after(versions, head.winner, &held.sha)
                });
                if behind && self.unread == 0 && !self.settings.read_only {
                    gone = Some(held.sha.clone());
                    lost_ts = held.ts.clone();
                    (None, true)
                } else if behind && head.is_some() {
                    counts.skipped += 1;
                    return Ok(None);
                } else {
                    (self.newest_with(versions, here), false)
                }
            }
            // Changed here over a version that cannot be read: wait for the
            // folder to be whole.
            (Some(_), None) if self.unread > 0 => {
                counts.skipped += 1;
                return Ok(None);
            }
            _ => match self.newest_with(versions, here) {
                Some(version) => (Some(version), false),
                // Nothing is remembered, and the versions this memory came
                // from were removed by a delete: take it, never share the
                // memory again.
                None if held.is_none()
                    && head
                        .as_ref()
                        .is_some_and(|head| head.winner.is_delete_marker()) =>
                {
                    (None, false)
                }
                None => {
                    gone = held.map(|held| held.sha.clone());
                    // Forgotten or restored here: made over the version with
                    // the same text.
                    let same = versions
                        .iter()
                        .filter(|v| v.digest == here.digest)
                        .max_by(|a, b| (&a.meta.ts, &a.sha).cmp(&(&b.meta.ts, &b.sha)));
                    (same, true)
                }
            },
        };
        let mine = |sha: &str, ts: &str| MHeld {
            sha: sha.to_string(),
            digest: here.digest.clone(),
            deleted: here.forgotten,
            merged: Vec::new(),
            ts: Some(ts.to_string()),
        };
        if let Some(head) = head.as_ref().filter(|head| {
            head.winner.digest == here.digest && head.winner.meta.deleted == here.forgotten
        }) {
            // Already the head.
            return Ok(Some(mine(&head.winner.sha, &head.winner.meta.ts)));
        }
        if here.forgotten {
            if let Some(head) = head.as_ref().filter(|head| head.winner.is_delete_marker()) {
                // Deleted for good on another computer: whatever changed on the
                // forgotten copy here (its Space's name), its text stays here.
                return Ok(Some(mine(&head.winner.sha, &head.winner.meta.ts)));
            }
        }
        if changed && !self.settings.read_only {
            let parent = base.map(|base| base.sha.clone()).or(gone);
            let merged = held.map(|held| held.merged.clone()).unwrap_or_default();
            let ts = match lost_ts {
                Some(ts) => ts,
                None => self.edited_at(id, here, base).await?,
            };
            // A restore comes after the delete it undoes, and counts like it:
            // not less because an AI tool saved the memory first.
            let restored = held.filter(|held| held.deleted && !here.forgotten);
            let mut author = self.author_of(here);
            if restored.is_some() {
                author.kind = AuthorKind::Person;
                author.agent = None;
            }
            let ts = restored
                .and_then(|held| version::ts_key(held.ts.as_deref()?))
                .map(|at| at + chrono::Duration::milliseconds(1))
                .filter(|after| version::ts_key(&ts) < Some(*after))
                .map_or(ts.clone(), |after| {
                    after.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                });
            return match self.export(id, here, author, &ts, parent, merged).await? {
                Some(sha) => {
                    counts.memories_exported += 1;
                    Ok(Some(mine(&sha, &ts)))
                }
                None => {
                    counts.skipped += 1;
                    Ok(None)
                }
            };
        }
        let Some(head) = head else {
            return Ok(None);
        };
        // Already taken once; whatever differs since is not a change here.
        if unchanged_since && held.is_some_and(|held| held.sha == head.winner.sha) {
            return Ok(held.cloned());
        }
        if self.leaves_to_own_share(head.winner) {
            return Ok(None);
        }
        // An edit made at the same time as the head, which lost to it: what
        // it changed and the head did not goes in with the head, and text
        // that lost stays as an earlier version of the memory.
        let lost = head.leaves.iter().copied().find(|leaf| {
            leaf.sha != head.winner.sha
                && leaf.digest == here.digest
                && !leaf.meta.deleted
                && !head.winner.meta.deleted
        });
        let mut taken = head.winner.clone();
        if let Some(mine) = lost {
            let (mut file, text_lost) = with_edit_here(versions, mine, head.winner);
            let base = super::common_base(versions, mine, head.winner)
                .and_then(|base| base.file.supersedes.as_ref());
            let changed =
                |file: &'_ MemoryFile| file.supersedes.clone().filter(|id| Some(id) != base);
            if let (Some(ours), Some(theirs)) = (changed(&mine.file), changed(&head.winner.file)) {
                if self.chain_earlier(&ours, &theirs).await? {
                    file.supersedes = Some(ours);
                }
            }
            if text_lost {
                let mut earlier = mine.file.clone();
                earlier.id = earlier_id(id, &mine.sha);
                earlier.space = file.space.clone();
                earlier.confirmed = false;
                earlier.pinned = false;
                if file.supersedes.is_some() {
                    earlier.supersedes = file.supersedes.take();
                }
                file.supersedes = Some(earlier.id.clone());
                if local_memory(self.db, &earlier.id).await?.is_none() {
                    let earlier = MemVersion {
                        digest: state_digest(&earlier),
                        file: earlier,
                        ..MemVersion::clone(mine)
                    };
                    if self
                        .apply(&earlier.file.id, None, &earlier)
                        .await?
                        .is_none()
                    {
                        counts.skipped += 1;
                        return Ok(None);
                    }
                }
                counts.conflicts += 1;
            }
            taken = Arc::new(MemVersion {
                digest: state_digest(&file),
                file,
                ..MemVersion::clone(head.winner)
            });
        }
        match self.apply(id, Some(here), &taken).await? {
            Some(now) => {
                counts.memories_applied += 1;
                Ok(Some(MHeld {
                    sha: head.winner.sha.clone(),
                    // With more than the head has, the memory is shared as
                    // changed here next pass.
                    digest: if taken.digest == head.winner.digest {
                        now.digest
                    } else {
                        head.winner.digest.clone()
                    },
                    deleted: now.forgotten,
                    merged: lost.iter().map(|mine| mine.sha.clone()).collect(),
                    ts: Some(head.winner.meta.ts.clone()),
                }))
            }
            None => {
                counts.skipped += 1;
                Ok(None)
            }
        }
    }

    /// Two edits that lost to the same head, each kept by the computer that
    /// made it: puts the earlier versions `theirs` behind `ours`, so both
    /// texts stay in the memory's history. `false` when they are already in
    /// one line, or are not versions sync made.
    async fn chain_earlier(&self, ours: &str, theirs: &str) -> Result<bool, WenlanError> {
        let kept = |id: &&str| id.starts_with(EARLIER_MEMORY_PREFIX);
        if ours == theirs || !kept(&ours) || !kept(&theirs) {
            return Ok(false);
        }
        let mut behind_theirs = HashSet::new();
        let mut next = Some(theirs.to_string());
        while let Some(id) = next.filter(|id| behind_theirs.insert(id.clone())) {
            next = local_memory(self.db, &id)
                .await?
                .and_then(|memory| memory.file.supersedes);
        }
        if behind_theirs.contains(ours) {
            return Ok(false);
        }
        // The oldest of ours that theirs do not have.
        let mut seen = HashSet::new();
        let mut at = ours.to_string();
        while let Some(mut last) = local_memory(self.db, &at).await? {
            match last.file.supersedes.take().filter(|id| kept(&id.as_str())) {
                Some(id) if id == theirs => return Ok(true),
                Some(id) if !behind_theirs.contains(&id) && seen.insert(id.clone()) => at = id,
                _ => {
                    last.file.supersedes = Some(theirs.to_string());
                    self.db.apply_shared_memory(&last.file).await?;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// A memory in the folder that is not here at all.
    async fn sync_missing(
        &self,
        id: &str,
        versions: &Versions,
        head: Option<Head<'_, Arc<MemVersion>>>,
        held: Option<&MHeld>,
        counts: &mut SharedSyncCounts,
    ) -> Result<Option<MHeld>, WenlanError> {
        let Some(head) = head else {
            return Ok(None);
        };
        let winner = head.winner;
        if winner.is_delete_marker() && self.deleted_for_good.contains(id) {
            // The pass after the marker was written, so the marker reaches
            // the other computer first.
            self.remove_replaced(id, winner, versions).await;
            // Text written after the marker, by another of the person's
            // computers that had not seen it: a new marker names it too.
            let named = winner.parents();
            if !self.settings.read_only
                && versions.iter().any(|version| {
                    version.meta.author.member == self.settings.member_id
                        && !version.is_delete_marker()
                        && !named.contains(&version.sha.as_str())
                })
            {
                if let Some(sha) = self.export_tombstone(id, &head, versions).await? {
                    counts.memories_exported += 1;
                    return Ok(Some(MHeld {
                        sha,
                        digest: held.map_or_else(String::new, |held| held.digest.clone()),
                        deleted: true,
                        merged: Vec::new(),
                        ts: None,
                    }));
                }
            }
        }
        // A memory of a Space that has its own share is taken through that
        // share, which carries no memories: it stays in the folder only.
        if self.leaves_to_own_share(winner) {
            return Ok(None);
        }
        let deleted = |sha: &str, digest: &str| MHeld {
            sha: sha.to_string(),
            digest: digest.to_string(),
            deleted: true,
            merged: Vec::new(),
            ts: None,
        };
        // Its text was edited elsewhere since, never seen here: that edit is
        // not forgotten by a delete made over an older copy.
        let edited_since = |before: &MHeld| {
            !winner.meta.deleted
                && versions
                    .iter()
                    .any(|v| v.sha == before.sha && v.file.text != winner.file.text)
        };
        // Forgotten first and then deleted for good: that version still holds
        // the text, so the marker takes its place too.
        let holds_deleted_text =
            winner.meta.deleted && self.deleted_for_good.contains(id) && !winner.is_delete_marker();
        // It went missing with the library's copy of the repository before it
        // was sent: it is written again, or the memory came back.
        let mut marker_lost = self.deleted_for_good.contains(id)
            && !winner.is_delete_marker()
            && held.is_some_and(|held| held.deleted && version::is_lost(versions, &held.sha));
        if marker_lost && self.unread > 0 {
            // It may be the file that cannot be read: wait until the folder
            // is whole.
            counts.skipped += 1;
            return Ok(None);
        }
        if marker_lost {
            let deleted_at = self.db.permanently_deleted_at("memory", id).await?;
            marker_lost = !version::is_edited_after(winner, deleted_at);
        }
        match held {
            // The person deleted it here for good. It is not made again: the
            // others get a version that forgets it.
            Some(before)
                if holds_deleted_text
                    || marker_lost
                    || (!before.deleted && !edited_since(before)) =>
            {
                if (winner.meta.deleted && !holds_deleted_text) || self.settings.read_only {
                    return Ok(Some(deleted(&winner.sha, &before.digest)));
                }
                match self.export_tombstone(id, &head, versions).await? {
                    Some(sha) => {
                        counts.memories_exported += 1;
                        Ok(Some(deleted(&sha, &before.digest)))
                    }
                    None => {
                        counts.skipped += 1;
                        Ok(None)
                    }
                }
            }
            // Deleted here earlier: only a restore elsewhere since brings it
            // back.
            Some(before) if before.sha == winner.sha || winner.meta.deleted => {
                Ok(Some(deleted(&winner.sha, &before.digest)))
            }
            // Never here, or restored elsewhere since. A memory that was
            // forgotten before it ever reached here is not made.
            _ if winner.meta.deleted => Ok(None),
            _ => match self.apply(id, None, winner).await? {
                Some(now) => {
                    counts.memories_applied += 1;
                    Ok(Some(MHeld {
                        sha: winner.sha.clone(),
                        digest: now.digest,
                        deleted: now.forgotten,
                        merged: Vec::new(),
                        ts: Some(winner.meta.ts.clone()),
                    }))
                }
                None => {
                    counts.skipped += 1;
                    Ok(None)
                }
            },
        }
    }

    /// Makes the head here: forgets, restores or stores the memory as a
    /// capture. Returns the memory as it is here after, `None` when it could
    /// not be written this pass.
    async fn apply(
        &self,
        id: &str,
        here: Option<&Local>,
        head: &MemVersion,
    ) -> Result<Option<Local>, WenlanError> {
        let db = self.db;
        if head.meta.deleted {
            if here.is_some_and(|here| !here.forgotten) {
                db.forget_memory(id, SYNC_AGENT, "forgotten on another computer")
                    .await?;
            }
            return local_memory(db, id).await;
        }
        if let Some(name) = named_space(head.file.space.as_deref()) {
            if !super::ensure_space(db, name).await? {
                return Ok(None);
            }
        }
        if here.is_some_and(|here| here.forgotten) {
            db.restore_forgotten_memory(id, SYNC_AGENT).await?;
        }
        let current = match here {
            Some(here) if here.forgotten => local_memory(db, id).await?,
            Some(here) => Some(here.clone()),
            None => None,
        };
        if current.as_ref().is_none_or(|now| now.digest != head.digest) {
            match db.apply_shared_memory(&head.file).await {
                Ok(()) => {}
                Err(error) => {
                    super::skipped_write(id, error)?;
                    return Ok(None);
                }
            }
        }
        local_memory(db, id).await
    }

    fn author_of(&self, here: &Local) -> Author {
        let typed = matches!(
            here.file.other.get("typed"),
            Some(serde_yaml::Value::Bool(true))
        );
        let kind = crate::authorship::memory_author(crate::authorship::MemoryWriter {
            source_id: &here.file.id,
            source_agent: here.file.agent.as_deref(),
            origin_class: here.file.origin.as_deref(),
            authored: typed,
        });
        let ai = matches!(kind, wenlan_types::authorship::SentenceAuthor::Ai);
        Author {
            member: self.settings.member_id.clone(),
            kind: if ai {
                AuthorKind::Ai
            } else {
                AuthorKind::Person
            },
            agent: if ai { here.file.agent.clone() } else { None },
        }
    }

    /// When the memory here was changed since `base`, for a version's `ts`:
    /// of two edits made apart the later one wins, whenever each computer
    /// synced. A change that leaves the text alone (a pin, a restore, a move)
    /// comes right after `base`, so it never wins over an edit of the text.
    async fn edited_at(
        &self,
        id: &str,
        here: &Local,
        base: Option<&Arc<MemVersion>>,
    ) -> Result<String, WenlanError> {
        let next = base
            .and_then(|base| version::ts_key(&base.meta.ts))
            .map(|at| at + chrono::Duration::milliseconds(1));
        let rfc = |at: chrono::DateTime<chrono::Utc>| {
            at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        let at = if here.forgotten {
            self.db.forgotten_at(id).await?
        } else if let (Some(base), Some(next)) = (base, next) {
            if base.file.text == here.file.text {
                return Ok(rfc(next));
            }
            here.modified
        } else {
            here.modified
        };
        let at = at
            .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
            .map(rfc)
            .unwrap_or_default();
        let at = super::edit_ts(&at);
        Ok(match next {
            Some(next) if version::ts_key(&at) < Some(next) => rfc(next),
            _ => at,
        })
    }

    /// Writes the memory here as a new version over `parent` (the one it was
    /// last in step with). With none it is a version of its own, made at the
    /// same time as whatever the folder has. `None` when it could not be
    /// written as a whole version.
    async fn export(
        &self,
        id: &str,
        here: &Local,
        author: Author,
        ts: &str,
        parent: Option<String>,
        merged: Vec<String>,
    ) -> Result<Option<String>, WenlanError> {
        let meta = MemMeta {
            parent,
            merged,
            author,
            ts: ts.to_string(),
            deleted: here.forgotten,
        };
        self.write(id, &here.file, &here.digest, meta).await
    }

    /// Writes a version that forgets the head, for a memory the person
    /// deleted here for good. It keeps the head's text only when this
    /// database does not know the person asked for the delete.
    async fn export_tombstone(
        &self,
        id: &str,
        head: &Head<'_, Arc<MemVersion>>,
        versions: &Versions,
    ) -> Result<Option<String>, WenlanError> {
        let winner = head.winner;
        let mut marker = None;
        let mut merged: Vec<String> = head
            .leaves
            .iter()
            .filter(|leaf| leaf.sha != winner.sha)
            .map(|leaf| leaf.sha.clone())
            .collect();
        if self.deleted_for_good.contains(id) {
            let mut file = MemoryFile::new(id, "");
            file.space = winner.file.space.clone();
            marker = Some((state_digest(&file), file));
            merged = versions
                .iter()
                .filter(|version| version.sha != winner.sha)
                .map(|version| version.sha.clone())
                .collect();
            if winner.is_delete_marker() {
                // What it named may still be on a computer that was away.
                merged.extend(winner.parents().into_iter().map(String::from));
                merged.sort();
                merged.dedup();
            }
        }
        let meta = MemMeta {
            parent: Some(winner.sha.clone()),
            merged,
            author: Author {
                member: self.settings.member_id.clone(),
                kind: AuthorKind::Person,
                agent: None,
            },
            // A marker made again is no later delete: a restore since wins.
            ts: if winner.is_delete_marker() {
                winner.meta.ts.clone()
            } else {
                now_ts()
            },
            deleted: true,
        };
        match &marker {
            Some((digest, file)) => self.write(id, file, digest, meta).await,
            None => self.write(id, &winner.file, &winner.digest, meta).await,
        }
    }

    /// Removes the versions of memory `id` that `marker` replaces. The
    /// library is one person's, so every version in it is theirs.
    async fn remove_replaced(&self, id: &str, marker: &Arc<MemVersion>, versions: &Versions) {
        let replaced: HashSet<&str> = marker.parents().into_iter().collect();
        let shas: Vec<String> = versions
            .iter()
            .filter(|version| version.meta.author.member == self.settings.member_id)
            .filter(|version| replaced.contains(version.sha.as_str()))
            .map(|version| version.sha.clone())
            .collect();
        if shas.is_empty() {
            return;
        }
        let folder = self.folder.to_path_buf();
        let member = self.settings.member_id.clone();
        let memory = id.to_string();
        let removed = tokio::task::spawn_blocking(move || {
            version::remove_versions(&folder, &member, MEMORIES_DIR, &memory, &shas)
        })
        .await
        .map_err(std::io::Error::other)
        .and_then(|removed| removed);
        if let Err(error) = removed {
            log::warn!(
                "[shared_space] versions of deleted memory {id} stay in the folder: {error}"
            );
        }
    }

    async fn write(
        &self,
        id: &str,
        file: &MemoryFile,
        digest: &str,
        meta: MemMeta,
    ) -> Result<Option<String>, WenlanError> {
        if !is_safe_id(id) {
            return Ok(None);
        }
        let text = render(file, &meta);
        let name = version_file_name(&sha256_hex(text.as_bytes()));
        match parse(&name, text.as_bytes()) {
            Ok(read) if read.digest == digest && read.file.text == file.text => {}
            _ => {
                log::warn!("[shared_space] memory {id} does not read back as written; not shared");
                return Ok(None);
            }
        }
        let folder = self.folder.to_path_buf();
        let member = self.settings.member_id.clone();
        let id = id.to_string();
        let (sha, _) = tokio::task::spawn_blocking(move || {
            version::write_version_under(&folder, MEMORIES_DIR, &member, &id, &text)
        })
        .await
        .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))??;
        Ok(Some(sha))
    }
}

/// The id of the memory that keeps the text of `sha`, a version of memory
/// `id` that lost: the same on every pass and every computer.
fn earlier_id(id: &str, sha: &str) -> String {
    format!(
        "{EARLIER_MEMORY_PREFIX}{}",
        &sha256_hex(format!("{id}\n{sha}").as_bytes())[..24]
    )
}

/// `winner` with what `mine`, made at the same time, changed and it did not,
/// and whether the text of `mine` is not in it.
fn with_edit_here(
    versions: &Versions,
    mine: &Arc<MemVersion>,
    winner: &Arc<MemVersion>,
) -> (MemoryFile, bool) {
    fn take<T: PartialEq + Clone>(base: &T, into: &mut T, from: &T) {
        if into == base {
            into.clone_from(from);
        }
    }
    let (mine_file, winner_file) = (&mine.file, &winner.file);
    let Some(base) = super::common_base(versions, mine, winner) else {
        return (winner_file.clone(), mine_file.text != winner_file.text);
    };
    let base = &base.file;
    let only_mine = winner_file.text == base.text && mine_file.text != base.text;
    let (mut file, other) = if only_mine {
        (mine_file.clone(), winner_file)
    } else {
        (winner_file.clone(), mine_file)
    };
    take(&base.kind, &mut file.kind, &other.kind);
    take(&base.space, &mut file.space, &other.space);
    take(&base.pinned, &mut file.pinned, &other.pinned);
    take(&base.confirmed, &mut file.confirmed, &other.confirmed);
    take(&base.supersedes, &mut file.supersedes, &other.supersedes);
    let text_lost = mine_file.text != base.text && mine_file.text != file.text;
    (file, text_lost)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared_space::version::head_of;

    fn version(sha: &str, kind: AuthorKind, ts: &str) -> Arc<MemVersion> {
        Arc::new(MemVersion {
            sha: sha.to_string(),
            meta: MemMeta {
                parent: Some("base".to_string()),
                merged: Vec::new(),
                author: Author {
                    member: "me".to_string(),
                    kind,
                    agent: None,
                },
                ts: ts.to_string(),
                deleted: false,
            },
            file: MemoryFile::new("m-1".to_string(), sha.to_string()),
            digest: sha.to_string(),
        })
    }

    #[test]
    fn a_persons_memory_edit_wins_over_a_later_ai_edit_made_at_the_same_time() {
        let person = version("p", AuthorKind::Person, "2026-11-12T10:00:00Z");
        let ai = version("a", AuthorKind::Ai, "2026-11-12T11:00:00Z");
        let versions = vec![ai, person];
        assert_eq!(head_of(&versions).unwrap().winner.sha, "p");
    }
}
