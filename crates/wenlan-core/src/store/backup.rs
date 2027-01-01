// SPDX-License-Identifier: Apache-2.0
//! Dated copies of the library, the rules and the skills, kept apart from
//! them, and the way back to one.
//!
//! The file copy in [`super::mirror`] follows every change, so it rebuilds a
//! database that is gone but not one that is damaged or wrongly changed. A
//! backup is a day the person can go back to.
//!
//! One folder per backup, named by its time, under [`backups_dir`]. It holds
//! each of [`PARTS`] that existed, and [`RECORD_FILE`], written last: a
//! folder without it is unfinished and never offered. Saved keys, sign-ins
//! and settings are not in a backup, and a restore leaves them alone.
//!
//! A restore swaps whole parts while the daemon is stopped. What was there
//! moves to a folder of the same shape ([`BEFORE_RESTORE`]), so going back
//! can itself be undone. A stop part way leaves [`UNFINISHED_FILE`] in the
//! data folder: the daemon refuses to start on it, and running the restore
//! again completes it.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::db::{MemoryDB, SCHEMA_VERSION};
use crate::error::WenlanError;

pub const RECORD_FILE: &str = "backup.json";
/// Prefix of the folder that keeps what a restore replaced.
pub const BEFORE_RESTORE: &str = "before-restore-";
/// In the data folder while a restore swaps parts.
pub const UNFINISHED_FILE: &str = "restore-unfinished.json";
/// Prefix of a folder a backup is being written in.
const PARTIAL: &str = ".partial-";
/// Suffix of a part staged next to the one it replaces.
const STAGED: &str = ".wenlan-restoring";
/// Why the last try made no backup. Gone after one that worked.
const FAILURE_FILE: &str = "last-failure.txt";
const FORMAT: u32 = 1;

/// Daily copies kept. A week covers damage noticed after a few days away,
/// and bounds how long something deleted for good stays in a backup.
pub const KEEP: usize = 7;
/// Least pages or memories a backup must hold before a much smaller, newer
/// one keeps it from being removed.
const COLLAPSE_FLOOR: usize = 20;

const DATABASE: &str = "memorydb/origin_memory.db";
const ADDED_FILES: &str = "sources";

/// Where a part lives.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    Data,
    Home,
    Pages,
}

struct Part {
    root: Root,
    /// Under the root, with `/`. Empty for the pages folder itself.
    path: &'static str,
    /// Part of a restore, never of a daily copy: what an older database must
    /// not find next to it.
    only_moved_aside: bool,
    /// Kept in every copy and never put back: an older one would show
    /// teammates a page that was taken back since.
    never_back: bool,
}

const fn part(root: Root, path: &'static str) -> Part {
    Part {
        root,
        path,
        only_moved_aside: false,
        never_back: false,
    }
}

/// What a team on this computer shares.
const TEAM: Part = Part {
    root: Root::Data,
    path: crate::team_library::TEAMS_DIR,
    only_moved_aside: false,
    never_back: true,
};

const fn aside(path: &'static str) -> Part {
    Part {
        root: Root::Data,
        path,
        only_moved_aside: true,
        never_back: false,
    }
}

/// Pages come before the database, so a page written in between is in the
/// database and its file is written again at start, never the other way round.
///
/// The switch for rules sync, the prompts, the themes and `intelligence.toml`
/// are settings, so they are not here: going back must not turn on again what
/// the person turned off. A backup that still holds them keeps them unused.
///
/// A team's member list is not here either: it says who may read, and an older
/// one would let in someone who was removed. The folders of Spaces a team shares
/// the older way name everyone in them, so they are left out too; the person's
/// own pages in those Spaces are in the library.
const PARTS: &[Part] = &[
    part(Root::Pages, ""),
    part(Root::Data, "rulesync"),
    part(Root::Data, "tool-rules-files.json"),
    part(Root::Home, "rules"),
    part(Root::Home, "skills"),
    part(Root::Home, "spaces"),
    part(Root::Home, "spaces.toml"),
    // The person's own page and what changed on it, so Undo still works.
    part(Root::Home, "USER.md"),
    part(Root::Home, "about-you.json"),
    part(Root::Data, DATABASE),
    // After the database, so none it names is missing.
    part(Root::Data, "originals"),
    TEAM,
    // The files a person added in the app: Wenlan's copy may be the only one.
    part(Root::Home, ADDED_FILES),
    aside("memorydb/origin_memory.db-wal"),
    aside("memorydb/origin_memory.db-shm"),
    // Its log would put the later writes back into the older database.
    aside("files-mirror"),
];

/// The rules store's copies of the tools' own files, named by their content.
const BLOBS: &str = "personal-blobs";
/// What the rules store signs its receipts with.
const RULES_KEY: &str = "settings-hmac.key";

/// Left in the rules store by a restore, until the first sync after it: a
/// skill copy gone from a tool since the backup goes back there, and does not
/// count as one the person deleted.
pub const SKILLS_GO_BACK: &str = "skills-go-back";

/// Entries right inside a part that are never copied out and that a restore
/// keeps as they are: this computer's key and lock; the exact files the tools
/// had and the skills removed from one, which can hold sign-ins; and a git
/// history the person keeps in the pages folder.
fn stays_in_place(name: &str) -> bool {
    name.ends_with(".key")
        || name.ends_with(".lock")
        || matches!(
            name,
            ".git" | "personal-displaced" | "skills-removed" | "skills-removed.json"
        )
}

/// Also left out: plans that wait for an answer, which age out, and the
/// stored files, which are copied one by one ([`copy_blobs`]).
fn left_out(name: &str) -> bool {
    stays_in_place(name) || matches!(name, "personal-plans.json" | BLOBS)
}

/// Whether a stored file holds something that looks like a key. It has lost
/// its name, so what reads as settings is checked as settings.
fn holds_a_key(bytes: &[u8]) -> bool {
    use crate::rulesync_settings::personal::contains_key;
    let text = String::from_utf8_lossy(bytes);
    let start = text.trim_start_matches('\u{feff}').trim_start();
    let json = ["{", "//", "/*"].iter().any(|open| start.starts_with(open));
    crate::rulesync_personal::credentials::contains_credential_bytes(bytes)
        || (json && contains_key(Path::new("a.json"), bytes))
        || (toml::from_str::<toml::Table>(&text).is_ok()
            && contains_key(Path::new("a.toml"), bytes))
}

/// The stored files the saved rules' record names, and whether each is a
/// skill's file, now or before a change. Those were checked for keys before
/// they were stored, and the wider check here would take a commit id for one.
fn named_blobs(value: &serde_json::Value, skill: bool, into: &mut HashMap<String, bool>) {
    match value {
        serde_json::Value::String(text)
            if text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            *into.entry(text.clone()).or_default() |= skill;
        }
        serde_json::Value::Array(items) => {
            items.iter().for_each(|item| named_blobs(item, skill, into));
        }
        serde_json::Value::Object(fields) => {
            // Windows writes some of these paths with backslashes.
            let in_a_skill = |path: &str| path.replace('\\', "/").contains("/skills/");
            // A change that did not finish names its file beside its versions.
            let skill = skill
                || fields
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(in_a_skill);
            for (key, item) in fields {
                let skill =
                    skill || key == "skills" || key == "flowed_skill_updates" || in_a_skill(key);
                named_blobs(item, skill, into);
            }
        }
        _ => {}
    }
}

impl Part {
    fn name(&self) -> String {
        match (self.root, self.path) {
            (Root::Pages, _) => "pages".into(),
            (Root::Home, path) => format!("home/{path}"),
            (Root::Data, path) => format!("data/{path}"),
        }
    }

    fn place(&self, places: &Places) -> PathBuf {
        match self.root {
            Root::Data => places.data.join(self.path),
            Root::Home => places.home.join(self.path),
            Root::Pages => places.pages.clone(),
        }
    }

    fn is_link(&self, places: &Places) -> bool {
        std::fs::read_link(self.place(places)).is_ok()
    }

    /// Where the part is, behind a link the person put in its place.
    fn live(&self, places: &Places) -> PathBuf {
        let mut path = self.place(places);
        // Followed by hand: mid-restore the link points at nothing.
        for _ in 0..8 {
            let Ok(to) = std::fs::read_link(&path) else {
                break;
            };
            path = path.parent().unwrap_or(Path::new("")).join(to);
        }
        path
    }

    fn is_rulesync(&self) -> bool {
        self.root == Root::Data && self.path == "rulesync"
    }

    /// Which of its entries are never copied. Of the added files none: a zip
    /// may be called `x.lock`, and so is the folder with what was in it.
    fn stays_in_place(&self) -> fn(&str) -> bool {
        if self.path == ADDED_FILES {
            |_| false
        } else {
            stays_in_place
        }
    }
}

/// The folders a backup reads and a restore writes.
#[derive(Debug, Clone)]
pub struct Places {
    pub data: PathBuf,
    pub home: PathBuf,
    pub pages: PathBuf,
    pub backups: PathBuf,
}

impl Places {
    pub fn current() -> Self {
        Self {
            data: crate::config::data_root(),
            home: crate::config::wenlan_home(),
            pages: crate::config::load_config().knowledge_path_or_default(),
            backups: backups_dir(),
        }
    }
}

/// Beside the data folder, so deleting or damaging that one leaves it. A run
/// on its own data folder keeps to itself.
pub fn backups_dir() -> PathBuf {
    let data = crate::config::data_root();
    if crate::config::isolated_data_root().is_some() {
        return data.join("backups");
    }
    match (data.parent(), data.file_name()) {
        (Some(parent), Some(name)) => {
            let mut name = name.to_os_string();
            name.push("-backups");
            parent.join(name)
        }
        _ => data.join("backups"),
    }
}

/// What [`RECORD_FILE`] says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    format: u32,
    /// Unix seconds.
    taken_at: i64,
    schema: i64,
    pages: usize,
    memories: usize,
    bytes: u64,
    /// The parts this backup looked for, present or not. A part a later
    /// version added is not in it, and is left alone by a restore.
    parts: Vec<String>,
    /// Files the saved rules' record names that hold something like a key.
    #[serde(default)]
    left_out: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Backup {
    /// The folder's name, and what `wenlan backup restore` takes.
    pub name: String,
    pub dir: PathBuf,
    pub taken_at: i64,
    pub pages: usize,
    pub memories: usize,
    pub bytes: u64,
    /// Kept by a restore, not taken on its day.
    pub before_restore: bool,
}

fn invalid(message: impl Into<String>) -> WenlanError {
    WenlanError::Validation(message.into())
}

fn stamp(at: i64) -> String {
    use chrono::TimeZone as _;
    chrono::Local
        .timestamp_opt(at, 0)
        .earliest()
        .map(|time| time.format("%Y-%m-%d-%H%M%S").to_string())
        .unwrap_or_else(|| at.to_string())
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Copies a file or a folder and returns its size. A file that goes away
/// while its folder is read is left out, as if the copy began later. A link
/// is copied as a link. `skip` names entries right inside `from` to leave out.
///
/// On Windows making a link can need a right the person doesn't have. A copy
/// of something that stays goes on without that link; a move
/// ([`copy_all`]) must not.
fn copy(from: &Path, to: &Path, skip: Option<fn(&str) -> bool>) -> std::io::Result<u64> {
    copy_tree(from, to, skip, false)
}

/// Copies all of it or fails, before the original is removed.
fn copy_all(from: &Path, to: &Path) -> std::io::Result<u64> {
    copy_tree(from, to, None, true)
}

#[cfg_attr(not(windows), allow(clippy::only_used_in_recursion))]
fn copy_tree(
    from: &Path,
    to: &Path,
    skip: Option<fn(&str) -> bool>,
    every_link: bool,
) -> std::io::Result<u64> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(from)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, to)?;
        #[cfg(windows)]
        if let Err(error) = if from.is_dir() {
            std::os::windows::fs::symlink_dir(target, to)
        } else {
            std::os::windows::fs::symlink_file(target, to)
        } {
            if every_link {
                return Err(error);
            }
            log::warn!("[backup] left out the link {}: {error}", from.display());
        }
        return Ok(0);
    }
    if !meta.is_dir() {
        return if meta.is_file() {
            std::fs::copy(from, to)
        } else {
            Ok(0)
        };
    }
    std::fs::create_dir(to)?;
    let mut size = 0;
    for entry in std::fs::read_dir(from)? {
        let name = entry?.file_name();
        if skip.is_some_and(|skip| skip(&name.to_string_lossy())) {
            continue;
        }
        match copy_tree(&from.join(&name), &to.join(&name), None, every_link) {
            Ok(bytes) => size += bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    #[cfg(unix)]
    std::fs::set_permissions(to, meta.permissions())?;
    Ok(size)
}

fn size_of(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return if meta.is_file() { meta.len() } else { 0 };
    }
    std::fs::read_dir(path)
        .map(|entries| entries.flatten().map(|entry| size_of(&entry.path())).sum())
        .unwrap_or(0)
}

/// What a backup of `places` would take, for the free-space check.
pub fn size_now(places: &Places) -> u64 {
    PARTS
        .iter()
        .filter(|part| !part.only_moved_aside)
        .map(|part| size_of(&part.live(places)))
        .sum()
}

/// The saved rules' record, or `None` when there is none. A change to the
/// tools' files that is still being made would run again after a restore, so
/// it is not backed up. One that already failed is: it waits for the person.
fn settled_rules(places: &Places) -> Result<Option<Vec<u8>>, WenlanError> {
    let bytes = match std::fs::read(places.data.join("rulesync/personal.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let record: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| invalid(format!("the saved rules can't be read: {error}")))?;
    let state = &record["state"];
    let running = state["pending"].as_array().is_some_and(|pending| {
        pending.iter().any(|change| {
            let path = change["path"].as_str().unwrap_or_default();
            state["recovery_issues"].get(path).is_none()
        })
    });
    if running || !state["rule_share"].is_null() || !state["personal_rule_journal"].is_null() {
        return Err(invalid("a change to your rules or skills is still running"));
    }
    Ok(Some(bytes))
}

/// Refuses a pages folder that holds Wenlan's other folders: it can't be
/// copied or swapped on its own.
fn separate(places: &Places) -> Result<(), WenlanError> {
    let pages = &places.pages;
    if [&places.data, &places.home, &places.backups]
        .iter()
        .any(|folder| folder.starts_with(pages))
    {
        return Err(invalid(
            "your pages folder holds Wenlan's own folders. Give your pages a folder of their own.",
        ));
    }
    // Overlapping another part, or the folders of Spaces a team shares the
    // older way, would bring here what those leave out.
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let all: Vec<(&Part, PathBuf)> = PARTS
        .iter()
        .map(|part| (part, real(&part.live(places))))
        .collect();
    let team_spaces = real(&places.data.join(crate::team::SPACES_DIR));
    for (part, folder) in &all {
        let meets = |other: &PathBuf| folder.starts_with(other) || other.starts_with(folder);
        let others = all.iter().filter(|(other, _)| !std::ptr::eq(*other, *part));
        if !others.map(|(_, at)| at).chain([&team_spaces]).any(meets) {
            continue;
        }
        if part.root == Root::Pages {
            return Err(invalid(
                "your pages folder is, holds or lies in another of Wenlan's own folders. Give \
                 your pages a folder of their own.",
            ));
        }
        if part.is_link(places) {
            return Err(invalid(format!(
                "{} is a link to another of Wenlan's own folders. Make it a folder of its own.",
                part.path
            )));
        }
    }
    Ok(())
}

/// Has the computer write out what was copied, so losing power right after
/// can't leave a finished-looking folder with cut-off files.
fn write_out() {
    #[cfg(unix)]
    // SAFETY: takes no arguments and touches no memory of this process.
    unsafe {
        libc::sync();
    }
}

/// Takes a backup of `places`, the database through `db`.
pub async fn take(db: &MemoryDB, places: &Places, now: i64) -> Result<Backup, WenlanError> {
    separate(places)?;
    std::fs::create_dir_all(&places.backups)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&places.backups, std::fs::Permissions::from_mode(0o700))?;
    }
    // Left by a run that stopped part way.
    for entry in std::fs::read_dir(&places.backups)?.flatten() {
        if entry.file_name().to_string_lossy().starts_with(PARTIAL) {
            remove(&entry.path())?;
        }
    }
    let name = stamp(now);
    let partial = places.backups.join(format!("{PARTIAL}{name}"));
    let result = fill(db, places, &partial, now).await;
    let record = match result {
        Ok(record) => record,
        Err(error) => {
            let _ = remove(&partial);
            return Err(error);
        }
    };
    let dir = places.backups.join(&name);
    std::fs::rename(&partial, &dir)?;
    Ok(backup_of(name, dir, record))
}

async fn fill(
    db: &MemoryDB,
    places: &Places,
    into: &Path,
    now: i64,
) -> Result<Record, WenlanError> {
    std::fs::create_dir(into)?;
    let rules = settled_rules(places)?;
    let mut bytes = 0;
    let mut left_out_files = Vec::new();
    for part in PARTS.iter().filter(|part| !part.only_moved_aside) {
        let (from, to) = (part.live(places), into.join(part.name()));
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if part.path == DATABASE {
            let receipt = db.online_backup(&to).await?;
            if !receipt.integrity_ok {
                return Err(invalid("the database copy did not pass its check"));
            }
            bytes += std::fs::metadata(&to)?.len();
        } else if exists(&from) {
            let skip = if part.is_rulesync() {
                left_out
            } else {
                part.stays_in_place()
            };
            bytes += copy(&from, &to, Some(skip))?;
            if part.is_rulesync() {
                let mut named = HashMap::new();
                if let Some(record) = &rules {
                    let record: serde_json::Value =
                        serde_json::from_slice(record).unwrap_or_default();
                    named_blobs(&record["state"], false, &mut named);
                }
                bytes += copy_blobs(&from, &to, |name, bytes| {
                    let named = named.get(name);
                    if named == Some(&true) || !holds_a_key(bytes) {
                        return true;
                    }
                    if named.is_some() {
                        left_out_files.push(name.to_string());
                    }
                    false
                })?;
            }
        }
    }
    // The files the record names never change, so an unchanged record means
    // the copy holds one moment of the rules.
    if settled_rules(places)? != rules {
        return Err(invalid("your rules or skills changed during the copy"));
    }
    let (pages, heads) = db.export_content_heads().await?;
    let record = Record {
        format: FORMAT,
        taken_at: now,
        schema: i64::from(SCHEMA_VERSION),
        pages,
        memories: heads.len(),
        bytes,
        parts: PARTS.iter().map(Part::name).collect(),
        left_out: left_out_files,
    };
    write_out();
    write_record(into, &record)?;
    Ok(record)
}

fn write_record(dir: &Path, record: &Record) -> Result<(), WenlanError> {
    let text = serde_json::to_vec_pretty(record).map_err(|error| invalid(error.to_string()))?;
    std::fs::write(dir.join(RECORD_FILE), text)?;
    Ok(())
}

fn read_record(dir: &Path) -> Option<Record> {
    serde_json::from_slice(&std::fs::read(dir.join(RECORD_FILE)).ok()?).ok()
}

fn backup_of(name: String, dir: PathBuf, record: Record) -> Backup {
    Backup {
        before_restore: name.starts_with(BEFORE_RESTORE),
        name,
        dir,
        taken_at: record.taken_at,
        pages: record.pages,
        memories: record.memories,
        bytes: record.bytes,
    }
}

/// Every finished backup, newest first.
pub fn list(backups: &Path) -> Vec<Backup> {
    let Ok(entries) = std::fs::read_dir(backups) else {
        return Vec::new();
    };
    let mut found: Vec<Backup> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let dir = entry.path();
            if name.starts_with(PARTIAL) {
                return None;
            }
            let record = read_record(&dir)?;
            Some(backup_of(name, dir, record))
        })
        .collect();
    found.sort_by(|a, b| (b.taken_at, &b.name).cmp(&(a.taken_at, &a.name)));
    found
}

/// Every file and folder of what a team has here, at any depth, also when the
/// person put it on another disk behind a link. A folder counts too: its time
/// is when something in it was taken out.
pub fn team_files(places: &Places) -> Vec<PathBuf> {
    let mut found = vec![TEAM.live(places)];
    let mut at = 0;
    while at < found.len() {
        if !found[at].is_symlink() {
            let inside = std::fs::read_dir(&found[at]).into_iter().flatten();
            found.extend(inside.flatten().map(|entry| entry.path()));
        }
        at += 1;
    }
    found
}

/// Whether there is a file at `path` or anywhere under it.
fn holds_files(path: &Path) -> bool {
    path.is_file()
        || std::fs::read_dir(path).is_ok_and(|mut entries| {
            entries.any(|entry| entry.is_ok_and(|e| holds_files(&e.path())))
        })
}

/// Records why the last try made no backup, for `wenlan backup`, or clears it.
pub fn note_failure(backups: &Path, reason: Option<String>) {
    let file = backups.join(FAILURE_FILE);
    let _ = match reason {
        Some(reason) => {
            std::fs::create_dir_all(backups).and_then(|()| std::fs::write(file, reason))
        }
        None => remove(&file),
    };
}

pub fn last_failure(backups: &Path) -> Option<String> {
    std::fs::read_to_string(backups.join(FAILURE_FILE)).ok()
}

/// Removes daily copies past the newest [`KEEP`]. One that holds more than
/// twice the pages or memories of the newest stays: a library that came back
/// damaged or empty must not push out the copies it could be restored from.
/// Nor does the last copy go of rules, skills or added files that are gone.
pub fn prune(backups: &Path) -> Result<usize, WenlanError> {
    let daily: Vec<Backup> = list(backups)
        .into_iter()
        .filter(|backup| !backup.before_restore)
        .collect();
    let Some(newest) = daily.first() else {
        return Ok(0);
    };
    let collapsed = |then: usize, now: usize| then >= COLLAPSE_FLOOR && now * 2 < then;
    // What the newest lacks and no copy before this one in the list has.
    let mut gone: Vec<String> = PARTS
        .iter()
        .filter(|part| part.root != Root::Pages && part.path != DATABASE)
        .map(Part::name)
        .filter(|name| !holds_files(&newest.dir.join(name)))
        .collect();
    let mut removed = 0;
    for (at, old) in daily.iter().enumerate() {
        let before = gone.len();
        gone.retain(|name| !holds_files(&old.dir.join(name)));
        if at < KEEP
            || gone.len() < before
            || collapsed(old.pages, newest.pages)
            || collapsed(old.memories, newest.memories)
        {
            continue;
        }
        remove(&old.dir)?;
        removed += 1;
    }
    Ok(removed)
}

/// A restore that stopped part way, as [`UNFINISHED_FILE`] records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unfinished {
    pub backup: String,
    before_restore: String,
    /// Parts that were not there before the first try, so what is there now
    /// came from a backup.
    #[serde(default)]
    absent: Vec<String>,
}

/// The restore to finish before the library may be opened. An unreadable
/// marker still counts.
pub fn unfinished(data: &Path) -> Option<Unfinished> {
    let bytes = std::fs::read(data.join(UNFINISHED_FILE)).ok()?;
    Some(serde_json::from_slice(&bytes).unwrap_or(Unfinished {
        backup: String::new(),
        before_restore: String::new(),
        absent: Vec::new(),
    }))
}

/// The backup's record, or why it can't be restored.
fn restorable(backup: &Backup) -> Result<Record, WenlanError> {
    let record = read_record(&backup.dir)
        .ok_or_else(|| invalid(format!("the backup {} can't be read", backup.name)))?;
    if record.format > FORMAT || record.schema > i64::from(SCHEMA_VERSION) {
        return Err(invalid(format!(
            "the backup {} was made by a newer Wenlan. Update Wenlan, then try again.",
            backup.name
        )));
    }
    Ok(record)
}

/// What a restore did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    /// Holds what was replaced; its name can be restored like any backup.
    pub before_restore: PathBuf,
    /// The saved rules name a file that held something like a key, so it is
    /// in no backup, and it is gone from this computer too.
    pub rules_need_a_new_start: bool,
    /// Which tools are on, and the team whose rules a project gets, are as
    /// they were before. False when they went back too: undoing a restore, or
    /// a library that could not be read.
    pub settings_kept: bool,
    /// Where the backup has a team's pages, rules and skills. None go back.
    pub team_copy: Option<PathBuf>,
}

/// Puts `backup` in place of what is there. The caller holds the data
/// folder's lock, so no daemon runs. Everything is copied and the database
/// checked before the first part moves; an error puts every part back.
pub async fn restore(places: &Places, backup: &Backup, now: i64) -> Result<Restored, WenlanError> {
    let record = restorable(backup)?;
    separate(places)?;
    // Both are finished by the daemon at start, on the library they belong to.
    let repairs = crate::repair::RepairArtifactStore::new(places.data.join("repairs"));
    if !repairs.interrupted_apply_manifest_ids()?.is_empty() {
        return Err(invalid(
            "a repair of this library has not finished. Run `wenlan start`, then `wenlan lint`, \
             and go back after that.",
        ));
    }
    if crate::config::load_config()
        .pending_knowledge_path
        .is_some()
    {
        return Err(invalid(
            "your pages folder is about to move. Run `wenlan start` so it does, and go back \
             after that.",
        ));
    }
    let earlier = unfinished(&places.data).filter(|earlier| !earlier.before_restore.is_empty());
    let resumed = earlier.is_some();
    let parts: Vec<&Part> = PARTS
        .iter()
        .filter(|part| !part.never_back)
        .filter(|part| part.only_moved_aside || record.parts.contains(&part.name()))
        .collect();
    let started = earlier.unwrap_or_else(|| Unfinished {
        backup: backup.name.clone(),
        before_restore: format!("{BEFORE_RESTORE}{}", stamp(now)),
        absent: parts
            .iter()
            .filter(|part| !exists(&part.live(places)))
            .map(|part| part.name())
            .collect(),
    });
    let before = places.backups.join(&started.before_restore);
    if !resumed && exists(&before) {
        // Two in one second, as when the clocks go back. Whatever is in that
        // folder, and also when its record can't be read, it is an earlier
        // one's: only the restore that began it goes on with it.
        return Err(invalid(
            "another restore set its copy aside in this same second, so nothing was changed. \
             Run the command again.",
        ));
    }

    // A part's staged copy sits next to the place it goes, so putting it
    // there is one rename.
    let staged = |part: &Part| {
        let live = part.live(places);
        let mut name = live.file_name().unwrap_or_default().to_os_string();
        name.push(STAGED);
        live.with_file_name(name)
    };
    let clear_staged = || parts.iter().for_each(|part| drop(remove(&staged(part))));
    let mut rules_need_a_new_start = false;
    let mut settings_kept = false;
    let stage = async {
        for part in &parts {
            let (from, to) = (backup.dir.join(part.name()), staged(part));
            remove(&to)?;
            if !exists(&from) {
                continue;
            }
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            copy(&from, &to, Some(part.stays_in_place()))?;
            if to.is_dir() {
                // A try that stopped may have moved today's folder already.
                let kept = before.join(part.name());
                let today = if exists(&kept) {
                    kept
                } else {
                    part.live(places)
                };
                carry_over(&today, &to, part.stays_in_place())?;
                if backup.before_restore {
                    // Set aside with the rest when no folder took its place.
                    carry_over(&from, &to, part.stays_in_place())?;
                }
                if part.is_rulesync() {
                    // What a backup leaves out for holding a key is still here.
                    copy_blobs(&today, &to, |_, _| true)?;
                    let key = from.join(RULES_KEY);
                    if backup.before_restore && exists(&key) {
                        // Its record was signed with this one, not today's.
                        std::fs::copy(key, to.join(RULES_KEY))?;
                    }
                    if !backup.before_restore {
                        std::fs::write(to.join(SKILLS_GO_BACK), "")?;
                    }
                    rules_need_a_new_start = record
                        .left_out
                        .iter()
                        .any(|name| !exists(&to.join(BLOBS).join(name)));
                }
            }
        }
        // What a restore set aside goes back as it was, damaged or not.
        if backup.before_restore {
            return Ok(());
        }
        let database = parts.iter().find(|part| part.path == DATABASE);
        let database = database.map(|part| staged(part)).unwrap_or_default();
        if !database.is_file() || !crate::db::database_file_is_sound(&database).await {
            return Err(invalid(format!(
                "the backup {} is damaged, so nothing was changed. Pick another one from \
                 `wenlan backup`.",
                backup.name
            )));
        }
        // Which tools are on is a setting that lives in the database. A try
        // that stopped may have moved it without its log; opening it then
        // would start a new log in the place of its own.
        let (kept, today) = (
            before.join(format!("data/{DATABASE}")),
            places.data.join(DATABASE),
        );
        if !exists(&kept) && today.is_file() {
            settings_kept = crate::db::keep_settings(&today, &database).await?;
        }
        Ok(())
    };
    if let Err(error) = stage.await {
        clear_staged();
        return Err(error);
    }

    let marker = places.data.join(UNFINISHED_FILE);
    std::fs::create_dir_all(&before)?;
    // A shared page can leave the team when its library goes back, so what the
    // team has today is kept with the rest.
    let (team, team_kept) = (TEAM.live(places), before.join(TEAM.name()));
    if exists(&team) && !exists(&team_kept) {
        let kept = std::fs::create_dir_all(before.join("data"))
            .and_then(|()| copy(&team, &team_kept, Some(stays_in_place)));
        if let Err(error) = kept {
            clear_staged();
            remove(if resumed { &team_kept } else { &before })?;
            return Err(error.into());
        }
    }
    let started = Unfinished {
        backup: backup.name.clone(),
        ..started
    };
    let text = serde_json::to_vec(&started).map_err(|error| invalid(error.to_string()))?;
    let next = places.data.join(format!("{UNFINISHED_FILE}{STAGED}"));
    std::fs::write(&next, &text)?;
    write_out();
    std::fs::rename(&next, &marker)?;

    let mut done: Vec<&Part> = Vec::new();
    let swap = |done: &mut Vec<&Part>| -> std::io::Result<()> {
        for part in &parts {
            let (live, kept) = (part.live(places), before.join(part.name()));
            if exists(&kept) || (resumed && started.absent.contains(&part.name())) {
                // An earlier try moved the person's own part already, or
                // there was none: what is here now came from a backup.
                remove(&live)?;
            } else if exists(&live) {
                move_to(&live, &kept)?;
            }
            done.push(part);
            if exists(&staged(part)) {
                std::fs::rename(staged(part), &live)?;
            }
        }
        Ok(())
    };
    if let Err(error) = swap(&mut done) {
        clear_staged();
        // Only a first try can be taken back whole: a second one replaced
        // parts the first had already put in place.
        let undone = !resumed
            && PARTS.iter().filter(|part| !part.never_back).all(|part| {
                let (live, kept) = (part.live(places), before.join(part.name()));
                let touched = done.iter().any(|done| std::ptr::eq(*done, part));
                (!touched || remove(&live).is_ok())
                    && (!exists(&kept) || move_to(&kept, &live).is_ok())
            });
        if undone {
            remove(&marker)?;
            remove(&before)?;
            return Err(invalid(format!(
                "could not go back ({error}). Your library is as it was."
            )));
        }
        return Err(invalid(format!(
            "stopped part way ({error}). Run `wenlan backup restore {}` again; what was there \
             before is in {}.",
            backup.name,
            before.display()
        )));
    }
    write_out();
    write_record(
        &before,
        &Record {
            taken_at: now,
            schema: i64::from(SCHEMA_VERSION),
            pages: 0,
            memories: 0,
            bytes: size_of(&before),
            parts: parts.iter().map(|part| part.name()).collect(),
            left_out: Vec::new(),
            format: FORMAT,
        },
    )?;
    remove(&marker)?;
    Ok(Restored {
        before_restore: before,
        rules_need_a_new_start,
        settings_kept,
        team_copy: Some(backup.dir.join(TEAM.name())).filter(|copy| holds_files(copy)),
    })
}

/// Copies the stored files that `to` does not have. A file's name is the hash
/// of its content, so one that is there is the same. `wanted` is asked with a
/// file's name and content.
fn copy_blobs(
    from: &Path,
    to: &Path,
    mut wanted: impl FnMut(&str, &[u8]) -> bool,
) -> std::io::Result<u64> {
    let entries = match std::fs::read_dir(from.join(BLOBS)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let to = to.join(BLOBS);
    std::fs::create_dir_all(&to)?;
    let mut size = 0;
    for entry in entries {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if exists(&target) || !entry.file_type()?.is_file() {
            continue;
        }
        match std::fs::read(entry.path()) {
            Ok(bytes) if wanted(&entry.file_name().to_string_lossy(), &bytes) => {
                size += std::fs::copy(entry.path(), target)?;
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    #[cfg(unix)]
    std::fs::set_permissions(&to, std::fs::metadata(from.join(BLOBS))?.permissions())?;
    Ok(size)
}

/// What `stays` in `live` goes into the staged folder, unless one of that name
/// is there.
fn carry_over(live: &Path, staged: &Path, stays: fn(&str) -> bool) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(live) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let to = staged.join(entry.file_name());
        if stays(&entry.file_name().to_string_lossy()) && !exists(&to) {
            copy(&entry.path(), &to, None)?;
        }
    }
    Ok(())
}

/// Moves a part, by copy when the pages folder is on another disk. `to`
/// appears whole or not at all.
fn move_to(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::rename(from, to) {
        Err(error) if error.kind() == ErrorKind::CrossesDevices => {
            let mut name = to.file_name().unwrap_or_default().to_os_string();
            name.push(STAGED);
            let half = to.with_file_name(name);
            remove(&half)?;
            copy_all(from, &half)?;
            std::fs::rename(&half, to)?;
            remove(from)
        }
        other => other,
    }
}

#[cfg(test)]
#[path = "backup_test.rs"]
mod tests;
