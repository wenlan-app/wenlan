// SPDX-License-Identifier: Apache-2.0
//! The library's rules: what the person tells every AI tool, the same on
//! each of their own computers through the library folder. Only
//! [`Scope::Library`](super::Scope::Library) does this; a Space or a page
//! share, and a team server, never carry a personal rule.
//!
//! ```text
//! <engine>/members/<member>/rules/<part>/<sha256>.wlv
//! ```
//!
//! A part is one text the person can edit by itself ([`Part`]): the shared
//! rules, one tool's own lines, or one rule read when needed. A version is
//! JSON (`parents`, `text`, `at`), written once and named by the sha256 of
//! its bytes; no text means the part was removed.
//!
//! This module works out what each side has to do and writes the folder. The
//! rules themselves are written by the daemon, the way every other change to
//! them is, so a tool's file that waits for the person's review waits here
//! too. Nothing is remembered as taken until the rules here say the same:
//! a change that could not be written is offered again on the next pass.
//!
//! Edits made on two computers are put together ([`joined`]). Where both
//! changed the same line, both lines stay: a rule is never dropped by a sync.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use wenlan_types::personal_rules::PersonalRuleLayer;

use super::version::{
    head_of, invalid, sha256_hex, sub_dirs, version_sha, write_version_under, Versioned,
    MEMBERS_DIR, RULES_DIR,
};
use super::{now_ts, share_settings_at, Scope, ShareSettings, LIBRARY_KEY};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::rulesync_personal::{
    check_read_when_needed_name, credentials::credential_line_numbers, merge_rule_text,
    personal_target,
};

/// A version larger than this is not read or written.
const MAX_BYTES: usize = 512 * 1024;
/// More parts than this in the folder are not a person's rules.
const MAX_PARTS: usize = 500;
/// A person may take out this many lines and have none left.
const FEW_LINES: usize = 5;

/// One text of the person's rules that travels.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    /// The person's rules for one layer.
    Layer(PersonalRuleLayer),
    /// What the person undid, one entry a line, so no computer puts it back.
    /// Entries are only ever added.
    Undone,
}

impl Part {
    /// The part's folder name.
    fn id(&self) -> String {
        match self {
            Self::Layer(PersonalRuleLayer::Shared) => "shared".into(),
            Self::Layer(PersonalRuleLayer::Tool { tool }) => format!("tool-{tool}"),
            Self::Layer(PersonalRuleLayer::ReadWhenNeeded { name }) => format!("when-{name}"),
            Self::Undone => "undone".into(),
        }
    }

    /// `None` for a name no Wenlan of this version writes.
    fn from_id(id: &str) -> Option<Self> {
        if id == "undone" {
            return Some(Self::Undone);
        }
        Some(Self::Layer(if id == "shared" {
            PersonalRuleLayer::Shared
        } else if let Some(tool) = id.strip_prefix("tool-") {
            personal_target(tool)?;
            PersonalRuleLayer::Tool { tool: tool.into() }
        } else {
            let name = id.strip_prefix("when-")?;
            check_read_when_needed_name(name).ok()?;
            PersonalRuleLayer::ReadWhenNeeded { name: name.into() }
        }))
    }

    /// Starts with lines that say when it applies, not with rules.
    fn has_header(&self) -> bool {
        matches!(self, Self::Layer(PersonalRuleLayer::ReadWhenNeeded { .. }))
    }
}

/// The parts and their texts. A part that is not there is empty.
pub type Texts = BTreeMap<Part, String>;

// ===== One version =====

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Written {
    /// The versions this one replaces, in order.
    parents: Vec<String>,
    /// The whole text; empty when the part was removed.
    text: String,
    /// When it was written, RFC 3339.
    at: String,
}

#[derive(Debug, Clone)]
struct RuleVersion {
    sha: String,
    file: Written,
}

impl Versioned for RuleVersion {
    fn sha(&self) -> &str {
        &self.sha
    }
    fn parents(&self) -> Vec<&str> {
        self.file.parents.iter().map(String::as_str).collect()
    }
    fn ts(&self) -> &str {
        &self.file.at
    }
    fn by_person(&self) -> bool {
        true
    }
}

fn parse(name: &str, bytes: &[u8]) -> Result<RuleVersion, WenlanError> {
    let sha = sha256_hex(bytes);
    if version_sha(name) != Some(sha.as_str()) {
        return Err(invalid(format!("{name} is not whole")));
    }
    Ok(RuleVersion {
        sha,
        file: serde_json::from_slice(bytes)?,
    })
}

/// Why a text from the folder or for it stays where it is: a line that looks
/// like a key, or characters the person cannot see.
fn stays_put(text: &str) -> bool {
    text.len() > MAX_BYTES
        || !credential_line_numbers(text).is_empty()
        || text.chars().any(crate::skill_registry::is_invisible)
}

#[derive(Debug, Default)]
struct FolderRead {
    parts: BTreeMap<Part, Vec<RuleVersion>>,
    /// Parts with a file that is not whole yet: nothing is done with them.
    unread: BTreeSet<Part>,
}

fn read_folder(folder: &Path) -> FolderRead {
    let mut read = FolderRead::default();
    let mut seen = BTreeSet::new();
    for (_, member) in sub_dirs(&folder.join(MEMBERS_DIR)) {
        for (id, dir) in sub_dirs(&member.join(RULES_DIR)) {
            let Some(part) = Part::from_id(&id) else {
                continue;
            };
            if read.parts.len() >= MAX_PARTS && !read.parts.contains_key(&part) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                read.unread.insert(part);
                continue;
            };
            for entry in entries.flatten() {
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name.ends_with(".icloud") {
                    read.unread.insert(part.clone());
                    continue;
                }
                if version_sha(&name).is_none() {
                    continue;
                }
                let whole = entry
                    .metadata()
                    .map_err(WenlanError::from)
                    .and_then(|file| {
                        if file.len() > (MAX_BYTES * 2) as u64 {
                            return Err(invalid(format!("{name} is too large")));
                        }
                        parse(&name, &std::fs::read(entry.path())?)
                    });
                match whole {
                    Ok(version) => {
                        if seen.insert((part.clone(), version.sha.clone())) {
                            read.parts.entry(part.clone()).or_default().push(version);
                        }
                    }
                    Err(error) => {
                        log::debug!("[shared_space] skipping {name}: {error}");
                        read.unread.insert(part.clone());
                    }
                }
            }
        }
    }
    read
}

// ===== Putting two texts together =====

/// The text in blocks that stand by themselves: a list item with the lines
/// that belong to it, a paragraph, a fenced block, or a heading.
fn blocks(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut start, mut at, mut fence) = (None, 0, None::<&str>);
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end();
        let words = bare.trim_start();
        let here = at;
        at += line.len();
        if let Some(mark) = fence {
            if words.starts_with(mark) {
                fence = None;
            }
            continue;
        }
        let item = ["- ", "* ", "+ "].iter().any(|mark| bare.starts_with(mark))
            || bare
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .starts_with(". ");
        if words.is_empty() || item || is_heading(bare) {
            if let Some(from) = start.take() {
                found.push(&text[from..here]);
            }
        }
        if is_heading(bare) {
            found.push(&text[here..at]);
        } else if !words.is_empty() {
            start.get_or_insert(here);
            fence = ["```", "~~~"]
                .into_iter()
                .find(|mark| words.starts_with(mark));
        }
    }
    if let Some(from) = start {
        found.push(&text[from..]);
    }
    found
}

fn is_heading(line: &str) -> bool {
    let rest = line.trim_start_matches('#');
    rest.len() < line.len() && rest.starts_with(' ')
}

/// `theirs` with what `mine` changed since `base`, when both changed. Line by
/// line where that is possible; otherwise a block taken out of `mine` leaves
/// `theirs`, and a new one goes under the heading it has in `mine`.
fn joined(part: &Part, base: &str, theirs: &str, mine: &str) -> String {
    if *part == Part::Undone {
        let all: BTreeSet<&str> = theirs.lines().chain(mine.lines()).collect();
        return all.into_iter().map(|line| format!("{line}\n")).collect();
    }
    // A part one side removed and the other changed stays, as changed.
    if theirs.is_empty() || mine.is_empty() {
        return format!("{theirs}{mine}");
    }
    if !base.is_empty() {
        if let Ok(text) = merge_rule_text(base, theirs, mine) {
            return text;
        }
    }
    let key = |block: &str| block.split_whitespace().collect::<Vec<_>>().join(" ");
    let keys = |text: &str| blocks(text).into_iter().map(key).collect::<HashSet<_>>();
    let (in_base, in_mine) = (keys(base), keys(mine));
    let (mut text, mut at) = (String::new(), 0);
    for block in blocks(theirs) {
        let key = key(block);
        if !is_heading(block) && in_base.contains(&key) && !in_mine.contains(&key) {
            let from = block.as_ptr() as usize - theirs.as_ptr() as usize;
            text.push_str(&theirs[at..from]);
            at = from + block.len();
        }
    }
    text.push_str(&theirs[at..]);
    let in_theirs = keys(&text);
    let mut under: Option<&str> = None;
    for block in blocks(mine) {
        if is_heading(block) {
            under = Some(block);
            continue;
        }
        let key = key(block);
        let header = part.has_header() && mine.find(block) == Some(0) && block.starts_with("When:");
        if header || in_base.contains(&key) || in_theirs.contains(&key) {
            continue;
        }
        text = put_under(&text, under, block);
    }
    text
}

/// `block` after the last block under `heading` in `text`, or under a new
/// heading of that name at the end. With no heading it goes before the first.
fn put_under(text: &str, heading: Option<&str>, block: &str) -> String {
    let offset = |inner: &str| inner.as_ptr() as usize - text.as_ptr() as usize;
    let all = blocks(text);
    let from = match heading {
        None => 0,
        Some(heading) => match all.iter().position(|one| one.trim() == heading.trim()) {
            Some(at) => at + 1,
            None => {
                let gap = if text.is_empty() { "" } else { "\n" };
                return format!(
                    "{}{gap}{}\n\n{}",
                    ended(text),
                    heading.trim_end(),
                    ended(block)
                );
            }
        },
    };
    let last = all[from..].iter().take_while(|one| !is_heading(one)).last();
    let (at, gap_before, gap_after) = match last.or(from.checked_sub(1).map(|at| &all[at])) {
        Some(one) => {
            let list = |text: &str| text.starts_with(['-', '*', '+']);
            let apart = !(list(one) && list(block));
            (offset(one) + one.len(), apart, false)
        }
        None => (0, false, !text.is_empty()),
    };
    format!(
        "{}{}{}{}{}",
        ended(&text[..at]),
        if gap_before { "\n" } else { "" },
        ended(block),
        if gap_after { "\n" } else { "" },
        &text[at..]
    )
}

fn ended(text: &str) -> String {
    if text.is_empty() || text.ends_with('\n') {
        text.to_owned()
    } else {
        format!("{text}\n")
    }
}

// ===== The pass =====

/// The version of a part this Wenlan was last in step with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RHeld {
    sha: String,
    text: String,
}

type AllHeld = BTreeMap<String, RHeld>;

fn held_key() -> String {
    format!("shared_space.held_rules:{LIBRARY_KEY}")
}

/// A version to write.
#[derive(Debug, PartialEq, Eq)]
struct Write {
    parents: Vec<String>,
    text: String,
    /// Only puts together what the folder has. Two computers that do this at
    /// once write the same file.
    only_joins: bool,
}

/// What one part needs.
#[derive(Debug, Default, PartialEq, Eq)]
struct Step {
    write: Option<Write>,
    /// The two sides say the same as this version of the folder (`None`: as
    /// the one written now).
    in_step: Option<Option<String>>,
    /// The text the rules here should have.
    take: Option<String>,
}

fn step(part: &Part, mine: &str, versions: &[RuleVersion], held: Option<&RHeld>) -> Step {
    let head = head_of(versions);
    let leaves: Vec<&RuleVersion> = head.map(|head| head.leaves).unwrap_or_default();
    // Versions written at the same time, put together the same way on every
    // computer.
    let mut tip = leaves
        .first()
        .map(|version| version.file.text.clone())
        .unwrap_or_default();
    for other in leaves.iter().skip(1) {
        if other.file.text != tip {
            let base = super::common_base(versions, leaves[0], other)
                .map(|base| base.file.text.as_str())
                .unwrap_or_default();
            tip = joined(part, base, &tip, &other.file.text);
        }
    }
    let one = leaves.iter().all(|leaf| leaf.file.text == tip);
    // A version that is gone from the folder says nothing about what changed.
    let held = held.filter(|held| {
        versions
            .iter()
            .any(|version| version.sha == held.sha || version.file.parents.contains(&held.sha))
    });
    let want = match held {
        _ if leaves.is_empty() => mine.to_owned(),
        Some(held) if held.text == mine => tip.clone(),
        Some(held) if held.text == tip => mine.to_owned(),
        Some(held) => joined(part, &held.text, &tip, mine),
        None if mine.is_empty() => tip.clone(),
        None => joined(part, "", &tip, mine),
    };
    let mut step = Step::default();
    if want != tip || !one {
        step.write = Some(Write {
            parents: leaves.iter().map(|leaf| leaf.sha.clone()).collect(),
            text: want.clone(),
            only_joins: want == tip,
        });
    }
    if want == mine {
        if !(leaves.is_empty() && step.write.is_none()) {
            step.in_step = Some(match &step.write {
                Some(_) => None,
                None => Some(leaves[0].sha.clone()),
            });
        }
    } else {
        step.take = Some(want);
    }
    step
}

/// Put `mine`, the person's rules on this computer, and the library folder
/// in step. Answers with the parts the rules here should change to; `None`
/// when this computer shares no library, or its folder is not there.
///
/// `mine` is `None` when Wenlan keeps no rules here yet, or its record of
/// them is lost: then the library's are taken, and nothing counts as removed.
/// When more than [`FEW_LINES`] rules are all gone at once, nothing moves
/// either way until there is a rule here again. The parts in `kept` are left
/// as they are on both sides.
pub async fn exchange(
    db: &MemoryDB,
    settings_path: &Path,
    mine: Option<&Texts>,
    kept: &BTreeSet<Part>,
) -> Result<Option<Texts>, WenlanError> {
    let Some(settings) = share_settings_at(settings_path, &Scope::Library)? else {
        return Ok(None);
    };
    let folder = super::library::engine_folder(Path::new(&settings.folder));
    if settings.read_only || !matches!(super::read_space_file(&folder), Ok(Some(_))) {
        return Ok(None);
    }
    super::forget_held_of_other_folder(db, &held_key(), &folder).await?;
    let mut held: AllHeld = match db.get_app_metadata(&held_key()).await? {
        Some(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        None => AllHeld::default(),
    };
    let before = held.clone();
    let (mine, kept) = (mine.cloned(), kept.clone());
    let (held, take) = tokio::task::spawn_blocking(move || {
        let take = pass(&settings, &folder, mine.as_ref(), &kept, &mut held);
        (held, take)
    })
    .await
    .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))?;
    if held != before {
        db.set_app_metadata(&held_key(), &serde_json::to_string(&held)?)
            .await?;
    }
    take.map(Some)
}

/// Whether nothing is left here of more than [`FEW_LINES`] rules.
fn emptied(mine: &Texts, held: &AllHeld) -> bool {
    let left = mine
        .iter()
        .any(|(part, text)| *part != Part::Undone && !text.trim().is_empty());
    let undone = Part::Undone.id();
    let had = held
        .iter()
        .filter(|(id, _)| **id != undone)
        .flat_map(|(_, held)| held.text.lines())
        .filter(|line| !line.trim().is_empty())
        .count();
    !left && had > FEW_LINES
}

fn pass(
    settings: &ShareSettings,
    folder: &Path,
    mine: Option<&Texts>,
    kept: &BTreeSet<Part>,
    held: &mut AllHeld,
) -> Result<Texts, WenlanError> {
    let read = read_folder(folder);
    let none = Texts::new();
    if mine.is_none() {
        held.clear();
    }
    let mine = mine.unwrap_or(&none);
    if emptied(mine, held) {
        log::warn!("[shared_space] every rule here is gone at once; none is removed elsewhere");
        return Ok(Texts::new());
    }
    let parts: BTreeSet<&Part> = mine.keys().chain(read.parts.keys()).collect();
    let mut take = Texts::new();
    for part in parts {
        if read.unread.contains(part) || kept.contains(part) {
            continue;
        }
        let versions = read.parts.get(part).map(Vec::as_slice).unwrap_or_default();
        let text = mine.get(part).map(String::as_str).unwrap_or_default();
        let id = part.id();
        let next = step(part, text, versions, held.get(&id));
        let result = next
            .write
            .as_ref()
            .map(|write| &write.text)
            .or(next.take.as_ref());
        if result.is_some_and(|text| stays_put(text)) {
            log::debug!("[shared_space] the rules part {id} stays where it is: it may hold a key or hidden characters");
            continue;
        }
        let mut written = None;
        if let Some(Write {
            parents,
            text,
            only_joins,
        }) = next.write
        {
            let newest = versions
                .iter()
                .filter(|version| only_joins && parents.contains(&version.sha))
                .map(|version| version.file.at.clone())
                .max();
            let at = newest.unwrap_or_else(now_ts);
            let file = serde_json::to_string(&Written { parents, text, at })?;
            written =
                Some(write_version_under(folder, RULES_DIR, &settings.member_id, &id, &file)?.0);
        }
        if let Some(sha) = next.in_step.and_then(|sha| sha.or(written)) {
            held.insert(
                id,
                RHeld {
                    sha,
                    text: text.to_owned(),
                },
            );
        }
        if let Some(text) = next.take {
            take.insert(part.clone(), text);
        }
    }
    Ok(take)
}

/// Whether another computer of the library keeps the rules from pages: it is
/// the main one and has put its rules in the folder. Then this computer gets
/// those lines from it, and does not add or take out any by itself.
pub fn left_to_main_at(settings_path: &Path) -> bool {
    if super::library::page_writing_allowed_at(settings_path) {
        return false;
    }
    let Ok(Some(settings)) = share_settings_at(settings_path, &Scope::Library) else {
        return false;
    };
    let folder = super::library::engine_folder(Path::new(&settings.folder));
    sub_dirs(&folder.join(MEMBERS_DIR))
        .into_iter()
        .any(|(member, dir)| {
            member != settings.member_id && !sub_dirs(&dir.join(RULES_DIR)).is_empty()
        })
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod tests;
