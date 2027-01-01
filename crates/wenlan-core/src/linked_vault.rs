// SPDX-License-Identifier: Apache-2.0
//! An Obsidian vault linked into the Wiki: every note in the vault is also a
//! page, kept in a folder of the pages folder, and the two stay the same.
//!
//! The vault is the person's. Wenlan adds nothing to it: no id line, no
//! state file, no index. The only changes it makes are the person's own
//! (an edit, a new page, a rename or a delete made in Wenlan), and a delete
//! moves the note to the vault's `.trash/`, where Obsidian puts it too.
//!
//! How it works: the folder `<pages folder>/<name>/` holds one file per
//! note at the same relative path (the mirror). The page watcher already
//! turns the files of the pages folder into pages and reads their edits
//! back, so this module only copies changes between the vault and the
//! mirror. Which side changed is told from the digests recorded after the
//! last copy, kept in Wenlan's data folder.
//!
//! ```text
//! vault/a.md  <-- copy -->  pages/<name>/a.md  <-- page watcher -->  page
//! ```
//!
//! - A note changed in the vault is copied to the mirror. The mirror keeps
//!   the `origin_id` line the page watcher wrote into it.
//! - A mirror file changed by Wenlan is copied to the vault without that line.
//! - Both changed since the last copy: the vault wins. The Wenlan edit stays
//!   in the page's history.
//! - A note renamed or moved on one side is renamed on the other, so the
//!   page keeps its history. It is found by its text, which a pure rename
//!   leaves unchanged.
//! - A note deleted in the vault deletes its mirror file, which archives the
//!   page (restorable). A page deleted in Wenlan moves the note to `.trash/`.
//! - Changes that differ only in blank lines between the frontmatter and the
//!   text, or at the end, are not copied to the vault.
//! - A note that is there but cannot be read, such as one iCloud keeps only
//!   online, is left alone on both sides until it can be read again. So is one
//!   Git left its conflict marks in: its page stays as it is until the person
//!   has settled the conflict in the vault.
//! - Many notes gone at once, or every note of a small vault (a disconnected
//!   drive, a sync app halfway through), deletes none of them. Each stays held
//!   until it is back on both sides or is edited or deleted on the other one.
//! - A note gone while a new note cannot be read yet may be that note renamed:
//!   nothing is deleted for it until the new one can be read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use wenlan_types::responses::KeptNotes;

use crate::error::WenlanError;

/// A vault note is copied only once it has not changed for this long, so a
/// note is never read halfway through an editor's save.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(2);

/// More notes than this gone from one side in one pass, and at least
/// [`MASS_GONE_SHARE`] of the recorded ones, deletes nothing that pass.
const MASS_GONE_FLOOR: usize = 20;
const MASS_GONE_SHARE: f64 = 0.25;

/// Notes gone this soon after others were held count as part of the same
/// loss. Later ones are judged on their own, so a big delete the person meant
/// does not hold every delete after it.
const MASS_GONE_WINDOW: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// The most Markdown files a vault may hold. Past it the pass stops.
const FILE_LIMIT: usize = 50_000;

/// How deep folders are followed.
const DEPTH_LIMIT: usize = 32;

/// Obsidian's own trash folder, at the vault root.
const TRASH: &str = ".trash";

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// A vault linked into the Wiki, as `config.json` keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedVault {
    /// The vault's folder.
    pub path: PathBuf,
    /// The folder of the pages folder its notes are kept in, one name.
    pub folder: String,
    /// The person's answer to "may the AI change these notes directly?":
    /// `None` until they answer, and no answer counts as no. Until it is
    /// `Some(true)`, every note's page is locked, so an AI change waits for
    /// the person instead of landing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_edits: Option<bool>,
    /// When it was linked, in seconds since the epoch: the app asks about AI
    /// changes from the next day on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_at: Option<i64>,
    /// The GitHub repository (`owner/name`) this folder is kept the same as,
    /// once the person connected it (`crate::github_folder`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<String>,
}

impl LinkedVault {
    /// Whether the person said the AI may change these notes directly.
    pub fn ai_may_edit(&self) -> bool {
        self.ai_edits == Some(true)
    }
}

/// What one pass copied.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BridgeStats {
    pub to_wiki: usize,
    pub to_vault: usize,
    pub renamed: usize,
    pub removed_from_wiki: usize,
    pub moved_to_trash: usize,
    /// Notes both sides changed; the vault's version was kept.
    pub vault_won: usize,
    /// How many notes are gone from one side and were not deleted, because
    /// too many went at once.
    pub held_gone: Option<usize>,
    pub errors: usize,
    /// Pages this pass learned belong to a note, for the caller to lock
    /// while the person has not let the AI change the vault.
    pub new_pages: Vec<String>,
}

/// What the last copy left on both sides of one note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Recorded {
    /// SHA-256 of the vault file's bytes.
    vault: String,
    /// SHA-256 of the mirror file's bytes without its `origin_id` line.
    wiki: String,
    /// The page id the mirror file carried, which a rename in Wenlan keeps
    /// even when it also changes the file's `title:` line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    /// When it was gone from one side together with too many others, in
    /// seconds since the epoch: the copy on the other side stays, also once
    /// fewer are gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held: Option<u64>,
    /// Gone from one side in the last pass.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    gone: bool,
    /// The names that could not be read yet and were new when it went: one of
    /// them may be this note renamed.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    maybe_now: BTreeSet<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct BridgeState {
    #[serde(default)]
    notes: BTreeMap<String, Recorded>,
    /// The names never copied that could not be read in the last pass.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    unread: BTreeSet<String>,
    /// The notes Git left a conflict in, and when each was first seen so, in
    /// seconds since the epoch.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    conflicts: BTreeMap<String, u64>,
}

/// The file the copy state of the vault at `vault` is kept in, under
/// `state_dir` (Wenlan's data folder, never the vault).
pub fn state_file(state_dir: &Path, vault: &Path) -> PathBuf {
    let digest = hex(&Sha256::digest(vault.to_string_lossy().as_bytes()));
    state_dir.join(format!("{}.json", &digest[..16]))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Checks that `vault` can be linked as the Wiki folder `folder` of the
/// pages folder `pages`. `own` holds the folders Wenlan keeps for itself:
/// the page about the person and their keys are there, so nothing in them
/// becomes a note. Errors are `Validation` codes the app turns into
/// words.
pub fn check_link(
    vault: &Path,
    pages: &Path,
    own: &[PathBuf],
    folder: &str,
    linked: &[LinkedVault],
) -> Result<(), WenlanError> {
    let invalid = |code: &str| WenlanError::Validation(code.to_string());
    if !vault.is_absolute() {
        return Err(invalid("linked_vault_not_absolute"));
    }
    match std::fs::symlink_metadata(vault) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
        _ => return Err(invalid("linked_vault_not_a_folder")),
    }
    let real_vault = std::fs::canonicalize(vault)?;
    // In a whole library nothing in it can be connected, rules and Spaces included.
    let library = crate::export::knowledge::library_folder(pages)?;
    let ours = library.as_deref().unwrap_or(pages);
    let real_pages = std::fs::canonicalize(ours).unwrap_or_else(|_| ours.to_path_buf());
    if real_vault.starts_with(&real_pages)
        || real_pages.starts_with(&real_vault)
        || own.iter().any(|folder| {
            real_vault.starts_with(std::fs::canonicalize(folder).unwrap_or_else(|_| folder.clone()))
        })
    {
        return Err(invalid("linked_vault_overlaps_pages_folder"));
    }
    for other in linked {
        let other_real = std::fs::canonicalize(&other.path).unwrap_or_else(|_| other.path.clone());
        if other_real.starts_with(&real_vault) || real_vault.starts_with(&other_real) {
            return Err(invalid("linked_vault_already_linked"));
        }
        if other.folder.eq_ignore_ascii_case(folder) {
            return Err(invalid("linked_vault_folder_taken"));
        }
    }
    if !valid_folder_name(folder) {
        return Err(invalid("linked_vault_folder_invalid"));
    }
    // As a name from the pages folder, which a Space's folder may have too.
    let place = crate::export::knowledge::on_disk(pages, folder);
    if place != pages.join(folder) {
        return Err(invalid("linked_vault_folder_taken"));
    }
    match std::fs::symlink_metadata(&place) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            if std::fs::read_dir(&place)?.next().is_none() {
                Ok(())
            } else {
                Err(invalid("linked_vault_folder_taken"))
            }
        }
        Ok(_) => Err(invalid("linked_vault_folder_taken")),
        Err(error) => Err(error.into()),
    }
}

/// A Wiki folder name for the vault at `vault`: its own folder name, with
/// a number added when the pages folder already has one of that name.
pub fn folder_name_for(vault: &Path, pages: &Path, linked: &[LinkedVault]) -> String {
    let base: String = vault
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '\0') {
                '-'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .trim_start_matches('.')
        .to_string();
    let base = if base.is_empty() {
        "Obsidian".to_string()
    } else {
        base
    };
    let free = |name: &str| {
        !linked.iter().any(|l| l.folder.eq_ignore_ascii_case(name))
            && crate::export::knowledge::on_disk(pages, name) == pages.join(name)
            && match std::fs::read_dir(pages.join(name)) {
                Ok(mut entries) => entries.next().is_none(),
                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            }
    };
    if free(&base) {
        return base;
    }
    (2..1000)
        .map(|n| format!("{base} {n}"))
        .find(|name| free(name))
        .unwrap_or_else(|| format!("{base} {}", std::process::id()))
}

fn valid_folder_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':', '\0'])
        && name.trim() == name
}

/// One copy pass between `link.path` and `<pages>/<link.folder>`, with its
/// state in `state_dir`. Does nothing when either side cannot be read.
pub fn bridge_pass(
    link: &LinkedVault,
    pages: &Path,
    state_dir: &Path,
) -> Result<BridgeStats, WenlanError> {
    bridge_pass_at(link, pages, state_dir, std::time::SystemTime::now())
}

/// [`bridge_pass`] as if it ran at `now`.
pub(crate) fn bridge_pass_at(
    link: &LinkedVault,
    pages: &Path,
    state_dir: &Path,
    now: std::time::SystemTime,
) -> Result<BridgeStats, WenlanError> {
    let mut stats = BridgeStats::default();
    let vault = link.path.as_path();
    if !valid_folder_name(&link.folder) {
        return Err(WenlanError::Validation(
            "linked_vault_folder_invalid".into(),
        ));
    }
    // A vault on a drive that is not there: nothing to copy, and nothing
    // may be read as deleted.
    match std::fs::symlink_metadata(vault) {
        Ok(meta) if meta.is_dir() => {}
        _ => return Err(WenlanError::Validation("linked_vault_unavailable".into())),
    }
    if !pages.is_dir() {
        return Err(WenlanError::Validation(
            "linked_vault_pages_unavailable".into(),
        ));
    }
    let wiki = pages.join(&link.folder);
    // The whole pages folder went, not the notes: nothing was deleted by name.
    let wiki_lost = !wiki.exists();
    std::fs::create_dir_all(&wiki)?;

    let state_path = state_file(state_dir, vault);
    let mut state = read_state(&state_path)?;
    let now_secs = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    if wiki_lost {
        // Said for each note, since one that cannot be read now is looked at
        // in a later pass, when the folder is there again.
        for note in state.notes.values_mut() {
            note.held.get_or_insert(now_secs);
        }
    }

    // There, but not readable now: neither copied nor taken as deleted.
    let mut unreadable: BTreeSet<String> = BTreeSet::new();
    let vault_files = markdown_files(vault, &mut unreadable)?;
    let wiki_files = markdown_files(&wiki, &mut unreadable)?;

    // Read both sides once.
    let mut conflicts: BTreeMap<String, u64> = BTreeMap::new();
    let mut vault_seen: HashMap<String, Seen> = HashMap::new();
    for rel in &vault_files {
        match read_seen(&vault.join(rel)) {
            Ok(Some(seen)) if has_git_conflict(&seen.bytes) => {
                let since = state.conflicts.get(rel).copied().unwrap_or(now_secs);
                conflicts.insert(rel.clone(), since);
                unreadable.insert(rel.clone());
            }
            Ok(Some(seen)) => {
                vault_seen.insert(rel.clone(), seen);
            }
            // Listed a moment ago: the next pass tells whether it is gone.
            Ok(None) => {
                unreadable.insert(rel.clone());
            }
            Err(error) => {
                stats.errors += 1;
                log::warn!("[linked-vault] could not read {rel}: {error}");
                unreadable.insert(rel.clone());
            }
        }
    }
    let mut wiki_seen: HashMap<String, Seen> = HashMap::new();
    for rel in &wiki_files {
        match read_seen(&wiki.join(rel)) {
            Ok(Some(seen)) => {
                wiki_seen.insert(rel.clone(), seen);
            }
            Ok(None) => {
                unreadable.insert(rel.clone());
            }
            Err(error) => {
                stats.errors += 1;
                log::warn!("[linked-vault] could not read wiki copy {rel}: {error}");
                unreadable.insert(rel.clone());
            }
        }
    }
    let settled = |seen: &Seen| {
        now.duration_since(seen.modified)
            .is_ok_and(|age| age >= SETTLE)
    };

    // Renames first, so a renamed note is not read as one deleted and one new.
    follow_renames(
        vault,
        &wiki,
        &mut state,
        &mut vault_seen,
        &mut wiki_seen,
        &unreadable,
        &mut stats,
    );

    // Deletions are held when too many notes went from one side at about the
    // same time, or when a side has none of its notes or no folder left.
    let recorded = state.notes.len();
    let too_many_gone = |seen: &HashMap<String, Seen>| {
        let gone: Vec<&Recorded> = state
            .notes
            .iter()
            .filter(|(rel, _)| !unreadable.contains(*rel) && !seen.contains_key(*rel))
            .map(|(_, rec)| rec)
            .collect();
        let together = gone
            .iter()
            .filter(|rec| {
                rec.held
                    .is_none_or(|at| now_secs.saturating_sub(at) < MASS_GONE_WINDOW.as_secs())
            })
            .count();
        (together > MASS_GONE_FLOOR && (together as f64) >= (recorded as f64) * MASS_GONE_SHARE)
            || (gone.len() == recorded && recorded > 1)
    };
    let hold_deletes =
        (wiki_lost || too_many_gone(&vault_seen) || too_many_gone(&wiki_seen)).then_some(now_secs);

    // Names never copied that cannot be read. One that is new may be a note
    // that went at the same time, renamed.
    let unread: BTreeSet<String> = unreadable
        .iter()
        .filter(|rel| !state.notes.contains_key(*rel))
        .cloned()
        .collect();
    let new_unread: BTreeSet<String> = unread.difference(&state.unread).cloned().collect();
    let mut waiting = 0;

    let ids_before: BTreeSet<String> = state.notes.values().filter_map(|n| n.id.clone()).collect();
    let all: BTreeSet<String> = vault_seen
        .keys()
        .chain(wiki_seen.keys())
        .chain(state.notes.keys())
        .cloned()
        .collect();
    for rel in all {
        if unreadable.contains(&rel) {
            continue;
        }
        let v = vault_seen.get(&rel);
        let w = wiki_seen.get(&rel);
        if v.is_some() != w.is_some() {
            if let Some(entry) = state.notes.get_mut(&rel) {
                if !entry.gone {
                    entry.gone = true;
                    entry.maybe_now.clone_from(&new_unread);
                    // Or its new name is one whose other copy is not readable.
                    entry.maybe_now.extend(
                        unread
                            .iter()
                            .filter(|name| match v {
                                Some(_) => wiki_seen.get(*name).is_some_and(|w| {
                                    w.page_id()
                                        .filter(|id| Some(id) == entry.id.as_ref())
                                        .is_some()
                                        || w.wiki_digest() == entry.wiki
                                }),
                                None => vault_seen
                                    .get(*name)
                                    .is_some_and(|v| v.vault_digest() == entry.vault),
                            })
                            .cloned(),
                    );
                }
                entry.maybe_now.retain(|name| unread.contains(name));
                if !entry.maybe_now.is_empty() {
                    waiting += 1;
                    if let Some(at) = hold_deletes {
                        hold(&mut state, &rel, at, &mut stats);
                    }
                    continue;
                }
            }
        }
        let result = sync_note(
            vault,
            &wiki,
            &rel,
            v,
            w,
            &mut state,
            hold_deletes,
            &settled,
            &mut stats,
        );
        if let Err(error) = result {
            stats.errors += 1;
            log::warn!("[linked-vault] {rel}: {error}");
        }
    }
    if let Some(held) = stats.held_gone {
        log::warn!(
            "[linked-vault] {held} notes of {} are gone from one side after many went at once; deleting none of them",
            vault.display()
        );
    }
    if waiting > 0 {
        log::info!(
            "[linked-vault] {waiting} notes of {} are gone, but a new note that cannot be read yet may be one of them; deleting none of these",
            vault.display()
        );
    }
    state.unread = unread;
    state.conflicts = conflicts;
    write_state(&state_path, &state)?;
    stats.new_pages = state
        .notes
        .values()
        .filter_map(|n| n.id.clone())
        .filter(|id| !ids_before.contains(id))
        .collect();
    Ok(stats)
}

/// One side's file as it was read.
#[derive(Debug, Clone)]
struct Seen {
    bytes: Vec<u8>,
    modified: std::time::SystemTime,
}

impl Seen {
    fn vault_digest(&self) -> String {
        digest(&self.bytes)
    }

    /// The mirror's text without Wenlan's `origin_id` line.
    fn note_text(&self) -> Option<String> {
        String::from_utf8(self.bytes.clone())
            .ok()
            .map(|raw| without_id_line(&raw))
    }

    fn page_id(&self) -> Option<String> {
        std::str::from_utf8(&self.bytes)
            .ok()
            .and_then(crate::export::knowledge::origin_id_line)
    }

    fn wiki_digest(&self) -> String {
        match self.note_text() {
            Some(text) => digest(text.as_bytes()),
            None => digest(&self.bytes),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_note(
    vault: &Path,
    wiki: &Path,
    rel: &str,
    v: Option<&Seen>,
    w: Option<&Seen>,
    state: &mut BridgeState,
    hold_deletes: Option<u64>,
    settled: &dyn Fn(&Seen) -> bool,
    stats: &mut BridgeStats,
) -> Result<(), WenlanError> {
    let recorded = state.notes.get(rel).cloned();
    match (v, w, recorded) {
        (None, None, Some(_)) => {
            state.notes.remove(rel);
        }
        (None, None, None) => {}
        // New in the vault.
        (Some(v), None, None) => {
            if !settled(v) {
                return Ok(());
            }
            write_wiki_copy(wiki, rel, &v.bytes, None)?;
            record(state, rel, v, &v.bytes);
            stats.to_wiki += 1;
        }
        // New in Wenlan (a page made in the folder).
        (None, Some(w), None) => {
            let Some(text) = w.note_text() else {
                return Ok(());
            };
            write_atomic(&vault.join(rel), text.as_bytes(), None)?;
            record_bytes(state, rel, text.as_bytes(), &w.bytes);
            stats.to_vault += 1;
        }
        // On both sides, never copied (a link made again after its state
        // was lost): the vault's text is the one kept.
        (Some(v), Some(w), None) => {
            if !settled(v) {
                return Ok(());
            }
            if !same_text(w.note_text().as_deref(), &v.bytes) {
                write_wiki_copy(wiki, rel, &v.bytes, Some(w))?;
                stats.to_wiki += 1;
            }
            let wiki_bytes = std::fs::read(wiki.join(rel))?;
            record_bytes(state, rel, &v.bytes, &wiki_bytes);
        }
        (Some(v), Some(w), Some(rec)) => {
            if let Some(entry) = state.notes.get_mut(rel) {
                entry.held = None;
                entry.gone = false;
                entry.maybe_now.clear();
            }
            let vault_changed = v.vault_digest() != rec.vault;
            let wiki_changed = w.wiki_digest() != rec.wiki;
            match (vault_changed, wiki_changed) {
                (false, false) => {
                    // The page watcher has since made the copy a page.
                    if rec.id.is_none() {
                        if let (Some(id), Some(entry)) = (w.page_id(), state.notes.get_mut(rel)) {
                            entry.id = Some(id);
                        }
                    }
                }
                (true, _) => {
                    if !settled(v) {
                        return Ok(());
                    }
                    if wiki_changed && !same_text(w.note_text().as_deref(), &v.bytes) {
                        stats.vault_won += 1;
                        log::info!(
                            "[linked-vault] {rel} changed in the vault and in Wenlan; kept the vault's"
                        );
                    }
                    if !same_text(w.note_text().as_deref(), &v.bytes) {
                        write_wiki_copy(wiki, rel, &v.bytes, Some(w))?;
                        stats.to_wiki += 1;
                    }
                    let wiki_bytes = std::fs::read(wiki.join(rel))?;
                    record_bytes(state, rel, &v.bytes, &wiki_bytes);
                }
                (false, true) => {
                    let Some(text) = w.note_text() else {
                        return Ok(());
                    };
                    if same_text(Some(&text), &v.bytes) {
                        // Only blank lines moved: the vault stays as it is.
                        record_bytes(state, rel, &v.bytes, &w.bytes);
                        return Ok(());
                    }
                    let other_page = matches!((&rec.id, w.page_id()),
                        (Some(before), Some(now)) if *before != now);
                    if other_page {
                        // The note's page was deleted and another page took
                        // its name: the note goes to the trash like any other.
                        move_to_trash(vault, rel, &v.bytes)?;
                        write_atomic(&vault.join(rel), text.as_bytes(), None)?;
                    } else {
                        write_atomic(&vault.join(rel), text.as_bytes(), Some(&v.bytes))?;
                    }
                    record_bytes(state, rel, text.as_bytes(), &w.bytes);
                    stats.to_vault += 1;
                }
            }
        }
        // Gone from the vault.
        (None, Some(w), Some(rec)) => {
            if w.wiki_digest() != rec.wiki {
                // Edited in Wenlan since: the edit is kept, the note comes back.
                let Some(text) = w.note_text() else {
                    return Ok(());
                };
                write_atomic(&vault.join(rel), text.as_bytes(), None)?;
                record_bytes(state, rel, text.as_bytes(), &w.bytes);
                stats.to_vault += 1;
                return Ok(());
            }
            if let Some(at) = rec.held.or(hold_deletes) {
                hold(state, rel, at, stats);
                return Ok(());
            }
            remove_if_unchanged(&wiki.join(rel), &w.bytes)?;
            state.notes.remove(rel);
            stats.removed_from_wiki += 1;
        }
        // Gone from Wenlan (the page was deleted or archived).
        (Some(v), None, Some(rec)) => {
            if v.vault_digest() != rec.vault {
                // Changed in the vault since: it comes back as a page.
                if !settled(v) {
                    return Ok(());
                }
                write_wiki_copy(wiki, rel, &v.bytes, None)?;
                record(state, rel, v, &v.bytes);
                stats.to_wiki += 1;
                return Ok(());
            }
            if let Some(at) = rec.held.or(hold_deletes) {
                hold(state, rel, at, stats);
                return Ok(());
            }
            move_to_trash(vault, rel, &v.bytes)?;
            state.notes.remove(rel);
            stats.moved_to_trash += 1;
        }
    }
    Ok(())
}

/// Keeps the remaining copy of a note that is gone from the other side.
fn hold(state: &mut BridgeState, rel: &str, at: u64, stats: &mut BridgeStats) {
    if let Some(entry) = state.notes.get_mut(rel) {
        entry.held.get_or_insert(at);
    }
    stats.held_gone = Some(stats.held_gone.unwrap_or(0) + 1);
}

/// Renames on one side carried to the other: a recorded note gone from one
/// side while the other side still holds it unchanged, and a new file on
/// that side with exactly its text.
fn follow_renames(
    vault: &Path,
    wiki: &Path,
    state: &mut BridgeState,
    vault_seen: &mut HashMap<String, Seen>,
    wiki_seen: &mut HashMap<String, Seen>,
    unreadable: &BTreeSet<String>,
    stats: &mut BridgeStats,
) {
    // Renamed in the vault: rename the Wiki copy, so the page follows it.
    let gone: Vec<(String, Recorded)> = state
        .notes
        .iter()
        .filter(|(rel, rec)| {
            !vault_seen.contains_key(*rel)
                && !unreadable.contains(*rel)
                && wiki_seen
                    .get(*rel)
                    .is_some_and(|w| w.wiki_digest() == rec.wiki)
        })
        .map(|(rel, rec)| (rel.clone(), rec.clone()))
        .collect();
    for (old, rec) in gone {
        let found: Vec<&String> = vault_seen
            .iter()
            .filter(|(rel, seen)| {
                !state.notes.contains_key(*rel)
                    && !unreadable.contains(*rel)
                    && !wiki_seen.contains_key(*rel)
                    && seen.vault_digest() == rec.vault
            })
            .map(|(rel, _)| rel)
            .collect();
        let [new] = found.as_slice() else {
            continue;
        };
        let new = (*new).clone();
        match rename_within(wiki, &old, &new) {
            Ok(()) => {
                if let Some(seen) = wiki_seen.remove(&old) {
                    wiki_seen.insert(new.clone(), seen);
                }
                state.notes.remove(&old);
                state.notes.insert(new.clone(), rec);
                stats.renamed += 1;
                log::info!("[linked-vault] {old} was renamed in the vault to {new}");
            }
            Err(error) => {
                stats.errors += 1;
                log::warn!("[linked-vault] could not follow {old} -> {new}: {error}");
            }
        }
    }
    // Renamed in Wenlan: rename the note in the vault.
    let gone: Vec<(String, Recorded)> = state
        .notes
        .iter()
        .filter(|(rel, rec)| {
            !wiki_seen.contains_key(*rel)
                && !unreadable.contains(*rel)
                && vault_seen
                    .get(*rel)
                    .is_some_and(|v| v.vault_digest() == rec.vault)
        })
        .map(|(rel, rec)| (rel.clone(), rec.clone()))
        .collect();
    for (old, rec) in gone {
        let found: Vec<&String> = wiki_seen
            .iter()
            .filter(|(rel, seen)| {
                !state.notes.contains_key(*rel)
                    && !unreadable.contains(*rel)
                    && !vault_seen.contains_key(*rel)
                    && match (&rec.id, seen.page_id()) {
                        (Some(old), Some(new)) => *old == new,
                        _ => seen.wiki_digest() == rec.wiki,
                    }
            })
            .map(|(rel, _)| rel)
            .collect();
        let [new] = found.as_slice() else {
            continue;
        };
        let new = (*new).clone();
        match rename_within(vault, &old, &new) {
            Ok(()) => {
                if let Some(seen) = vault_seen.remove(&old) {
                    vault_seen.insert(new.clone(), seen);
                }
                state.notes.remove(&old);
                state.notes.insert(new.clone(), rec);
                stats.renamed += 1;
                log::info!("[linked-vault] {old} was renamed in Wenlan to {new}");
            }
            Err(error) => {
                stats.errors += 1;
                log::warn!("[linked-vault] could not rename {old} -> {new} in the vault: {error}");
            }
        }
    }
}

fn record(state: &mut BridgeState, rel: &str, v: &Seen, wiki_bytes: &[u8]) {
    record_bytes(state, rel, &v.bytes, wiki_bytes);
}

fn record_bytes(state: &mut BridgeState, rel: &str, vault_bytes: &[u8], wiki_bytes: &[u8]) {
    let (wiki, id) = match std::str::from_utf8(wiki_bytes) {
        Ok(raw) => (
            digest(without_id_line(raw).as_bytes()),
            crate::export::knowledge::origin_id_line(raw),
        ),
        Err(_) => (digest(wiki_bytes), None),
    };
    state.notes.insert(
        rel.to_string(),
        Recorded {
            vault: digest(vault_bytes),
            wiki,
            id,
            held: None,
            gone: false,
            maybe_now: BTreeSet::new(),
        },
    );
}

/// Whether the mirror's text `wiki` (without its id line) says the same as
/// the vault's bytes, ignoring blank lines between the frontmatter and the
/// text, line endings and trailing whitespace.
fn same_text(wiki: Option<&str>, vault: &[u8]) -> bool {
    let (Some(wiki), Ok(vault)) = (wiki, std::str::from_utf8(vault)) else {
        return false;
    };
    normalized(wiki) == normalized(vault)
}

fn normalized(text: &str) -> String {
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n");
    let (front, body) = match crate::sources::obsidian::split_frontmatter_untrimmed(&text) {
        Some((yaml, body)) => (Some(yaml.trim_matches('\n').to_string()), body),
        None => (None, text.as_str()),
    };
    let body = body
        .trim_start_matches('\n')
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    let body = body.trim_end();
    match front {
        Some(front) if !front.trim().is_empty() => format!("---\n{front}\n---\n{body}"),
        _ => body.to_string(),
    }
}

/// `raw` without the `origin_id` line the page watcher writes into a note it
/// makes a page; the frontmatter goes too when that line was all it held.
pub fn without_id_line(raw: &str) -> String {
    let had_bom = raw.starts_with('\u{feff}');
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let crlf = text.starts_with("---\r\n");
    let open = if crlf { "---\r\n" } else { "---\n" };
    let eol = if crlf { "\r\n" } else { "\n" };
    let Some(after_open) = text.strip_prefix(open) else {
        return raw.to_string();
    };
    // The closing line: `---` alone on a line.
    let close = format!("{eol}---");
    let (yaml, rest) = if let Some(rest) = after_open.strip_prefix("---") {
        ("", rest)
    } else {
        match after_open.find(&close) {
            Some(pos) => (&after_open[..pos], &after_open[pos + close.len()..]),
            None => return raw.to_string(),
        }
    };
    let lines: Vec<&str> = yaml.split(eol).collect();
    let kept: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| !line.starts_with("origin_id:"))
        .collect();
    if kept.len() == lines.len() {
        return raw.to_string();
    }
    let prefix = if had_bom { "\u{feff}" } else { "" };
    if kept.iter().all(|line| line.trim().is_empty()) {
        // Only the id was there: the note had no frontmatter of its own.
        let body = rest.strip_prefix(eol).unwrap_or(rest);
        let body = body.strip_prefix(eol).unwrap_or(body);
        return format!("{prefix}{body}");
    }
    format!("{prefix}{open}{}{close}{rest}", kept.join(eol))
}

/// `vault_text` with the id line of the copy it replaces, so the page keeps
/// its identity.
fn with_id_line_of(vault_text: &str, existing: Option<&Seen>) -> String {
    let id = existing
        .and_then(|seen| std::str::from_utf8(&seen.bytes).ok())
        .and_then(crate::export::knowledge::origin_id_line);
    let Some(id) = id else {
        return vault_text.to_string();
    };
    let text = vault_text.strip_prefix('\u{feff}').unwrap_or(vault_text);
    for open in ["---\r\n", "---\n"] {
        if text.starts_with(open)
            && crate::sources::obsidian::split_frontmatter_untrimmed(text).is_some()
        {
            let end = &open[3..];
            return format!("{open}origin_id: {id}{end}{}", &text[open.len()..]);
        }
    }
    format!("---\norigin_id: {id}\n---\n\n{text}")
}

fn write_wiki_copy(
    wiki: &Path,
    rel: &str,
    vault_bytes: &[u8],
    existing: Option<&Seen>,
) -> Result<(), WenlanError> {
    let bytes = match std::str::from_utf8(vault_bytes) {
        Ok(text) => with_id_line_of(text, existing).into_bytes(),
        Err(_) => vault_bytes.to_vec(),
    };
    write_atomic(
        &wiki.join(rel),
        &bytes,
        existing.map(|seen| seen.bytes.as_slice()),
    )
}

/// Writes `bytes` at `path` through a temporary file in the same folder and
/// a rename, so no reader sees half a file. With `expected`, the file must
/// still hold exactly those bytes right before, so a save that landed after
/// the pass read it is never overwritten.
fn write_atomic(path: &Path, bytes: &[u8], expected: Option<&[u8]>) -> Result<(), WenlanError> {
    let parent = path
        .parent()
        .ok_or_else(|| WenlanError::Validation("linked_vault_path_invalid".into()))?;
    std::fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .ok_or_else(|| WenlanError::Validation("linked_vault_path_invalid".into()))?
        .to_string_lossy()
        .into_owned();
    let tmp = parent.join(format!(
        ".{name}.wenlan-{}-{}.tmp",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&tmp, bytes)?;
    let current = match std::fs::read(path) {
        Ok(current) => Some(current),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(error.into());
        }
    };
    let unchanged = match (expected, &current) {
        (Some(expected), Some(current)) => expected == current.as_slice(),
        (None, None) => true,
        // Expected none but one appeared, or expected one and it is gone.
        _ => false,
    };
    if !unchanged {
        let _ = std::fs::remove_file(&tmp);
        return Err(WenlanError::Conflict(
            "linked_vault_changed_meanwhile".into(),
        ));
    }
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error.into());
    }
    Ok(())
}

fn remove_if_unchanged(path: &Path, expected: &[u8]) -> Result<(), WenlanError> {
    match std::fs::read(path) {
        Ok(current) if current == expected => Ok(std::fs::remove_file(path)?),
        Ok(_) => Err(WenlanError::Conflict(
            "linked_vault_changed_meanwhile".into(),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Moves the vault note at `rel` to the vault's `.trash/`, as Obsidian does
/// with a deleted note. A name already in the trash gets a number.
fn move_to_trash(vault: &Path, rel: &str, expected: &[u8]) -> Result<(), WenlanError> {
    let from = vault.join(rel);
    match std::fs::read(&from) {
        Ok(current) if current == expected => {}
        Ok(_) => {
            return Err(WenlanError::Conflict(
                "linked_vault_changed_meanwhile".into(),
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    let trash = vault.join(TRASH);
    std::fs::create_dir_all(&trash)?;
    let name = Path::new(rel)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "note.md".into());
    let stem = name.strip_suffix(".md").unwrap_or(&name).to_string();
    let mut to = trash.join(&name);
    let mut n = 1;
    while taken(&to) {
        to = trash.join(format!("{stem} {n}.md"));
        n += 1;
    }
    std::fs::rename(&from, &to)?;
    Ok(())
}

/// Whether a file has this name, here or kept only online by iCloud.
fn taken(path: &Path) -> bool {
    let online = path
        .file_name()
        .map(|name| path.with_file_name(format!(".{}.icloud", name.to_string_lossy())));
    path.exists() || online.is_some_and(|online| online.exists())
}

fn rename_within(root: &Path, old: &str, new: &str) -> Result<(), WenlanError> {
    let to = root.join(new);
    if taken(&to) {
        return Err(WenlanError::Conflict(
            "linked_vault_rename_target_exists".into(),
        ));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(root.join(old), to)?;
    Ok(())
}

/// Whether Git left a conflict in the note: its three marks, in order, each at
/// the start of a line. All three inside one code block are read as the note's
/// own example.
fn has_git_conflict(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    // The fence of the code block the line is in, and how many blocks so far.
    let mut open: Option<(char, usize)> = None;
    let mut blocks = 0;
    // The block each mark of the conflict read so far is in.
    let mut marks: Vec<Option<usize>> = Vec::new();
    for line in text.lines().map(str::trim_end) {
        let here = open.map(|_| blocks);
        if line.starts_with("<<<<<<< ") {
            marks = vec![here];
        } else if line == "=======" && marks.len() == 1 {
            marks.push(here);
        } else if line.starts_with(">>>>>>> ") && marks.len() == 2 {
            if here.is_none() || marks.iter().any(|mark| *mark != here) {
                return true;
            }
            marks.clear();
        }
        let start = line.trim_start();
        let Some(mark) = start.chars().next().filter(|c| matches!(c, '`' | '~')) else {
            continue;
        };
        let after = start.trim_start_matches(mark);
        let length = start.len() - after.len();
        match open {
            Some((fence, at_least)) if mark == fence && length >= at_least && after.is_empty() => {
                open = None;
            }
            None if length >= 3 && !(mark == '`' && after.contains('`')) => {
                open = Some((mark, length));
                blocks += 1;
            }
            _ => {}
        }
    }
    false
}

fn read_seen(path: &Path) -> Result<Option<Seen>, WenlanError> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !meta.is_file() {
        return Ok(None);
    }
    #[cfg(test)]
    if tests::UNREADABLE.with(|name| name.borrow().as_deref() == Some(path)) {
        return Err(std::io::Error::other("cannot be read").into());
    }
    let bytes = std::fs::read(path)?;
    Ok(Some(Seen {
        bytes,
        modified: meta.modified()?,
    }))
}

/// Every `.md` file under `root`, relative with `/`, leaving out folders
/// whose name starts with a dot (`.obsidian/`, `.trash/`, `.git/`), temporary
/// files and symbolic links. A note iCloud keeps only online is there as
/// `.note.md.icloud`; its own name goes to `online_only`.
fn markdown_files(
    root: &Path,
    online_only: &mut BTreeSet<String>,
) -> Result<Vec<String>, WenlanError> {
    fn walk(
        dir: &Path,
        prefix: &str,
        depth: usize,
        out: &mut Vec<String>,
        online_only: &mut BTreeSet<String>,
    ) -> Result<(), WenlanError> {
        if depth > DEPTH_LIMIT {
            return Ok(());
        }
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let at = |name: &str| {
                if prefix.is_empty() {
                    name.to_string()
                } else {
                    format!("{prefix}/{name}")
                }
            };
            if let Some(hidden) = name.strip_prefix('.') {
                let online = hidden.strip_suffix(".icloud");
                if let Some(note) = online.filter(|note| note.to_lowercase().ends_with(".md")) {
                    online_only.insert(at(note));
                }
                continue;
            }
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                continue;
            }
            let rel = at(&name);
            if file_type.is_dir() {
                walk(&entry.path(), &rel, depth + 1, out, online_only)?;
            } else if file_type.is_file() && name.to_lowercase().ends_with(".md") {
                out.push(rel);
                if out.len() > FILE_LIMIT {
                    return Err(WenlanError::Conflict("linked_vault_too_many_files".into()));
                }
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, "", 0, &mut out, online_only)?;
    Ok(out)
}

fn read_state(path: &Path) -> Result<BridgeState, WenlanError> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| WenlanError::Validation(format!("linked_vault_state_invalid: {e}"))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BridgeState::default()),
        Err(error) => Err(error.into()),
    }
}

fn write_state(path: &Path, state: &BridgeState) -> Result<(), WenlanError> {
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|e| WenlanError::Validation(format!("linked_vault_state_invalid: {e}")))?;
    let parent = path
        .parent()
        .ok_or_else(|| WenlanError::Validation("linked_vault_path_invalid".into()))?;
    std::fs::create_dir_all(parent)?;
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Whether the page file at `relative` (in the pages folder) is a note of a
/// linked vault whose person has not let the AI change it.
pub fn note_needs_lock(vaults: &[LinkedVault], relative: &str) -> bool {
    let relative = relative.replace('\\', "/");
    let Some((folder, _)) = relative.split_once('/') else {
        return false;
    };
    vaults
        .iter()
        .any(|link| link.folder == folder && !link.ai_may_edit())
}

/// [`note_needs_lock`] against the saved config, for a page file just made a
/// page in `pages`. Only the configured pages folder holds linked vaults, so
/// any other folder (an isolated test's) never locks.
pub fn new_page_needs_lock(pages: &Path, relative: &str) -> bool {
    let config = crate::config::load_config();
    if config.linked_vaults.is_empty() {
        return false;
    }
    let configured = config.knowledge_path_or_default();
    let same = match (
        std::fs::canonicalize(&configured),
        std::fs::canonicalize(pages),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => configured == pages,
    };
    same && note_needs_lock(&config.linked_vaults, relative)
}

/// The pages of a linked vault's notes, as the last pass recorded them.
pub fn page_ids(link: &LinkedVault, state_dir: &Path) -> Result<Vec<String>, WenlanError> {
    let state = read_state(&state_file(state_dir, &link.path))?;
    Ok(state.notes.into_values().filter_map(|n| n.id).collect())
}

/// What waits for the person in one linked vault.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct HeldNotes {
    /// Notes gone from the vault whose pages were kept, because many went at
    /// once.
    pub kept_pages: Option<KeptNotes>,
    /// Notes whose pages are gone, kept in the vault for the same reason.
    pub kept_notes: Option<KeptNotes>,
    /// Notes Git left a conflict in, which are not copied until it is settled.
    pub conflicts: Option<KeptNotes>,
}

/// What waits for the person in the vault `link`. Nothing while the vault
/// itself cannot be reached, nor for a note back on both sides or settled.
pub fn held_notes(
    link: &LinkedVault,
    pages: &Path,
    state_dir: &Path,
) -> Result<HeldNotes, WenlanError> {
    let mut held = HeldNotes::default();
    if !link.path.is_dir() {
        return Ok(held);
    }
    let wiki = pages.join(&link.folder);
    let state = read_state(&state_file(state_dir, &link.path))?;
    for (rel, rec) in state.notes {
        let Some(at) = rec.held else { continue };
        let kept = match (taken(&link.path.join(&rel)), taken(&wiki.join(&rel))) {
            (false, true) => &mut held.kept_pages,
            (true, false) => &mut held.kept_notes,
            _ => continue,
        };
        add_held(kept, rel, at);
    }
    for (rel, since) in state.conflicts {
        if std::fs::read(link.path.join(&rel)).is_ok_and(|bytes| has_git_conflict(&bytes)) {
            add_held(&mut held.conflicts, rel, since);
        }
    }
    Ok(held)
}

fn add_held(held: &mut Option<KeptNotes>, rel: String, at: u64) {
    let held = held.get_or_insert(KeptNotes {
        notes: Vec::new(),
        since: at,
    });
    held.notes.push(rel);
    held.since = held.since.max(at);
}

/// Where the copy state of linked vaults is kept: beside `config.json`.
pub fn state_dir() -> PathBuf {
    crate::config::config_root().join("linked-vaults")
}

/// One copy pass for every vault `config` links, into its pages folder.
/// Each result is that vault's; one vault that cannot be read does not stop
/// the others.
pub fn bridge_all(
    config: &crate::config::Config,
) -> Vec<(LinkedVault, Result<BridgeStats, WenlanError>)> {
    if config.linked_vaults.is_empty() {
        return Vec::new();
    }
    let pages = config.knowledge_path_or_default();
    let state = state_dir();
    config
        .linked_vaults
        .iter()
        .map(|link| (link.clone(), bridge_pass(link, &pages, &state)))
        .collect()
}

#[cfg(test)]
#[path = "linked_vault_test.rs"]
mod tests;
