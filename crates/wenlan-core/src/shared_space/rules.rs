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
//! JSON (`parents`, `text`, `at`, `from`), written once and named by the
//! sha256 of its bytes; no text means the part was removed.
//!
//! This module works out what each side has to do and writes the folder. The
//! rules themselves are written by the daemon, the way every other change to
//! them is, so a tool's file that waits for the person's review waits here
//! too. Nothing is remembered as taken until the rules here say the same:
//! a change that could not be written is offered again on the next pass.
//!
//! Edits made on two computers are put together ([`joined`]). Where both
//! changed the same line, both lines stay: a rule is never dropped by a sync.
//! Which AI tools a rule is for is put together too ([`joined_tools`]); with
//! no tool left, each computer keeps its own until the person makes them the
//! same.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use wenlan_types::personal_rules::PersonalRuleLayer;
use wenlan_types::shared_space::{NotSynced, NotSyncedKind, NotSyncedWhy};

use super::version::{
    head_of, invalid, is_lost, sha256_hex, sub_dirs, version_sha, write_version_under, Versioned,
    MEMBERS_DIR, RULES_DIR,
};
use super::{now_ts, share_settings_at, Scope, ShareSettings, LIBRARY_KEY};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::rulesync_personal::{
    check_read_when_needed_name, credentials::credential_line_numbers, merge_rule_text,
    personal_target, ReadWhenNeeded,
};

/// A version larger than this is not read or written.
pub(super) const MAX_BYTES: usize = 512 * 1024;
/// More parts than this in the folder are not a person's rules.
const MAX_PARTS: usize = 500;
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
pub(super) struct Written {
    /// The versions this one replaces, in order.
    pub(super) parents: Vec<String>,
    /// The whole text; empty when the part was removed.
    pub(super) text: String,
    /// When it was written, RFC 3339.
    pub(super) at: String,
    /// The computer whose person changed the rules; empty when the version
    /// only puts others together.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) from: String,
    /// Texts of a skill's files that are not in use, until the person says
    /// which one stays. In order; a rule has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) kept: Vec<Kept>,
    /// The ones that were kept once and no longer are, so that no version
    /// made meanwhile on another computer brings them back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) settled: Vec<Kept>,
}

/// One text of a skill: what `file` holds in the version that brought it in.
/// Versions are never deleted, so its name is enough.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) struct Kept {
    pub(super) file: String,
    pub(super) version: String,
}

#[derive(Debug, Clone)]
pub(super) struct RuleVersion {
    pub(super) sha: String,
    pub(super) file: Written,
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
fn stays_put(text: &str) -> Option<NotSyncedWhy> {
    if text.len() > MAX_BYTES {
        Some(NotSyncedWhy::TooLarge)
    } else if !credential_line_numbers(text).is_empty() {
        Some(NotSyncedWhy::LooksLikeKey)
    } else {
        has_hidden_character(text).then_some(NotSyncedWhy::HiddenCharacters)
    }
}

/// Whether the person would not see everything in `text`. The two characters
/// that only shape an emoji, right after one, are fine.
pub(super) fn has_hidden_character(text: &str) -> bool {
    let emoji = |c: char| {
        matches!(c, '\u{203C}'..='\u{2049}' | '\u{2122}'..='\u{2BFF}' | '\u{3030}'..='\u{3299}'
            | '\u{1F000}'..='\u{1FAFF}' | '#' | '*' | '0'..='9' | '\u{A9}' | '\u{AE}')
    };
    let mut before = ' ';
    text.chars().any(|c| {
        let shapes = match c {
            '\u{FE0F}' => emoji(before),
            '\u{200D}' => before == '\u{FE0F}' || (emoji(before) && !before.is_ascii()),
            _ => false,
        };
        before = c;
        let control = c.is_control() && !matches!(c, '\n' | '\r' | '\t');
        control || (crate::skill_registry::is_invisible(c) && !shapes)
    })
}

/// What the folder holds of one kind.
#[derive(Debug)]
pub(super) struct FolderRead<K> {
    pub(super) parts: BTreeMap<K, Vec<RuleVersion>>,
    /// Parts with a file that is not whole or not there yet: nothing is done
    /// with them.
    pub(super) unread: BTreeSet<K>,
}

fn read_folder(folder: &Path) -> Result<FolderRead<Part>, WenlanError> {
    read_versions(folder, RULES_DIR, Part::from_id)
}

/// Every member's versions under `kind`. `from_id` is `None` for a name no
/// Wenlan of this version writes.
pub(super) fn read_versions<K: Ord + Clone>(
    folder: &Path,
    kind: &str,
    from_id: impl Fn(&str) -> Option<K>,
) -> Result<FolderRead<K>, WenlanError> {
    let mut read = FolderRead {
        parts: BTreeMap::new(),
        unread: BTreeSet::new(),
    };
    let mut seen = BTreeSet::new();
    for (_, member) in sub_dirs(&folder.join(MEMBERS_DIR)) {
        // Google Drive may keep two of a folder both computers made at once.
        let kinds = sub_dirs(&member).into_iter();
        let kinds = kinds.filter(|(name, _)| name == kind);
        for (id, dir) in kinds.flat_map(|(_, dir)| sub_dirs(&dir)) {
            let Some(part) = from_id(&id) else {
                continue;
            };
            if read.parts.len() >= MAX_PARTS && !read.parts.contains_key(&part) {
                return Err(invalid(format!(
                    "more than {MAX_PARTS} {kind} in the library"
                )));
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
    // No version is ever deleted, so one that another replaced is on its way.
    // Without it, what was taken out since would look new.
    for (part, versions) in &read.parts {
        let there = |sha: &String| versions.iter().any(|version| version.sha == *sha);
        if !versions
            .iter()
            .all(|one| one.file.parents.iter().all(there))
        {
            read.unread.insert(part.clone());
        }
    }
    Ok(read)
}

/// The most versions remembered as replaced: more than anyone writes before
/// one of them is sent.
const MAX_BEFORE: usize = 200;

/// `shas` and every version they replaced, the newest first.
pub(super) fn and_replaced(versions: &[RuleVersion], shas: &[String]) -> Vec<String> {
    let mut found = shas.to_vec();
    let mut at = 0;
    while let Some(sha) = found.get(at).filter(|_| found.len() < MAX_BEFORE) {
        let one = versions.iter().find(|version| version.sha == *sha);
        for parent in one.map(|one| one.file.parents.clone()).unwrap_or_default() {
            if !found.contains(&parent) {
                found.push(parent);
            }
        }
        at += 1;
    }
    found
}

/// The versions among `shas` that are in the folder.
pub(super) fn still_there(versions: &[RuleVersion], shas: &[String]) -> Vec<RuleVersion> {
    let named = |version: &&RuleVersion| shas.contains(&version.sha);
    versions.iter().filter(named).cloned().collect()
}

/// Write one text of `kind` that the person changed on this computer. `None`
/// when it is too long to travel.
pub(super) fn write_text(
    settings: &ShareSettings,
    folder: &Path,
    kind: &str,
    id: &str,
    parents: Vec<String>,
    text: String,
    [kept, settled]: [Vec<Kept>; 2],
) -> Result<Option<String>, WenlanError> {
    if text.len() > MAX_BYTES {
        log::warn!("[shared_space] {id} of {kind} is too long for the library");
        return Ok(None);
    }
    let file = serde_json::to_string(&Written {
        parents,
        text,
        at: now_ts(),
        from: settings.device_id.clone(),
        kept,
        settled,
    })?;
    write_version_under(folder, kind, &settings.member_id, id, &file).map(|(sha, _)| Some(sha))
}

/// A version that only puts `leaves` together. Two computers that do this at
/// once write the same file.
pub(super) fn that_joins(leaves: &[&RuleVersion], text: String) -> Written {
    Written {
        parents: leaves.iter().map(|leaf| leaf.sha.clone()).collect(),
        text,
        at: leaves
            .iter()
            .map(|leaf| leaf.file.at.clone())
            .max()
            .unwrap_or_else(now_ts),
        from: String::new(),
        kept: Vec::new(),
        settled: Vec::new(),
    }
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
        // A label heads the list under it. In the middle of a paragraph, or
        // with plain text right under it, it is part of that text.
        let next = text[at..].lines().next().unwrap_or_default();
        let heading = is_heading(bare)
            && (bare.starts_with('#')
                || start.is_none_or(|from| is_item(&text[from..]))
                    && (next.trim().is_empty() || is_item(next)));
        if words.is_empty() || is_item(bare) || heading {
            if let Some(from) = start.take() {
                found.push(&text[from..here]);
            }
        }
        if heading {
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

/// [`blocks`], each with the headings it stands under, the nearest last (a
/// heading's own is the last of its). `untitled` leaves out the title.
fn placed(text: &str, untitled: bool) -> Vec<(Vec<&str>, &str)> {
    let title = title(text).filter(|_| untitled);
    let mut above: Vec<&str> = Vec::new();
    blocks(text)
        .into_iter()
        .map(|block| {
            if is_heading(block) {
                above.retain(|heading| level(heading) < level(block));
                above.push(block.trim());
            } else if !is_item(block) {
                above.retain(|heading| heading.starts_with('#'));
            }
            let under = above.iter().filter(|heading| Some(**heading) != title);
            (under.copied().collect(), block)
        })
        .collect()
}

/// The text's only heading of the first level, when it starts with it.
fn title(text: &str) -> Option<&str> {
    let all = blocks(text);
    let mut first_level = all.iter().filter(|block| block.starts_with("# "));
    let title = first_level.next()?;
    (first_level.next().is_none() && all.first() == Some(title)).then_some(title.trim())
}

/// Whether what stands under the title of one is about the same as what
/// stands under the other's, or under none.
fn titles_agree(one: &str, other: &str) -> bool {
    let without = |text: &str, title: &str| !blocks(text).iter().any(|at| at.trim() == title);
    match (title(one), title(other)) {
        (Some(one), Some(other)) => one == other,
        (Some(title), None) => without(other, title),
        (None, Some(title)) => without(one, title),
        (None, None) => true,
    }
}

/// A label stands under every heading.
fn level(heading: &str) -> usize {
    match heading.len() - heading.trim_start_matches('#').len() {
        0 => usize::MAX,
        level => level,
    }
}

/// `## Mail`, or a label such as `Staging:` by itself.
fn is_heading(block: &str) -> bool {
    let line = block.trim_end();
    let rest = line.trim_start_matches('#');
    let label = line.ends_with(':') && !line.contains('\n') && !is_item(line);
    (rest.len() < line.len() && rest.starts_with(' '))
        || label && !line.starts_with(char::is_whitespace)
}

fn is_item(line: &str) -> bool {
    let after_number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    ["- ", "* ", "+ "].iter().any(|mark| line.starts_with(mark))
        || after_number.len() < line.len()
            && [". ", ") "]
                .iter()
                .any(|mark| after_number.starts_with(mark))
}

/// `theirs` with what `mine` changed since `base`, when both changed. Line by
/// line where that is possible; otherwise a block taken out of `mine` leaves
/// `theirs`, and a new one goes under the heading it has in `mine`. `None`
/// when only the person can say what it should be: the two sides leave no AI
/// tool that may have it, or the two together are no rule Wenlan can keep.
fn joined(part: &Part, base: &str, theirs: &str, mine: &str) -> Option<String> {
    if *part == Part::Undone {
        let all: BTreeSet<&str> = theirs.lines().chain(mine.lines()).collect();
        return Some(all.into_iter().map(|line| format!("{line}\n")).collect());
    }
    let one_is_empty = theirs.is_empty() || mine.is_empty();
    // Taking out the last rule takes out that rule, not what was added beside
    // it meanwhile.
    if !(part.has_header() || one_is_empty && base.is_empty()) {
        return Some(joined_texts(base, theirs, mine));
    }
    // A rule read when needed that one side removed and the other changed
    // stays, as changed.
    if one_is_empty {
        return Some(format!("{theirs}{mine}"));
    }
    let parted = |text| {
        let (header, text) = str::split_once(text, "\n\n").unwrap_or((text, ""));
        let (when, only) = header.split_once('\n').unwrap_or((header, ""));
        (when, only, text)
    };
    let (base_when, base_only, base) = parted(base);
    let (when, only, theirs) = parted(theirs);
    let (my_when, my_only, mine) = parted(mine);
    let when = joined_when(base_when, when, my_when);
    let only = joined_tools(base_only, only, my_only)?;
    let text = joined_texts(base, theirs, mine);
    if text.trim().is_empty() {
        return Some(String::new());
    }
    // As the rules here keep it, or the two sides never say the same.
    ReadWhenNeeded::parse_document(&format!("{when}\n{only}\n\n{text}"))
        .ok()
        .map(|rule| rule.document())
}

/// The `When:` line. When both sides changed it, the rule applies in what each
/// of them says now, in the same words on every computer.
fn joined_when(base: &str, one: &str, other: &str) -> String {
    if one == base || one == other {
        return other.to_owned();
    }
    if other == base {
        return one.to_owned();
    }
    let times = |line: &str| -> BTreeSet<String> {
        let line = line.strip_prefix("When:").unwrap_or(line);
        let times = line.split("; ").map(|time| time.trim().to_owned());
        times.filter(|time| !time.is_empty()).collect()
    };
    let (base, one, other) = (times(base), times(one), times(other));
    let both = &(&one & &other) | &(&(&one | &other) - &base);
    // Each took out what the other kept: a rule needs one, so both stay.
    let both = if both.is_empty() { &one | &other } else { both };
    let both: Vec<String> = both.into_iter().collect();
    format!("When: {}", both.join("; "))
}

/// The `Only:` line for the AI tools a rule is for, where an empty line is
/// every tool: the ones both sides have, and the ones either added to `base`.
/// Which tools get a rule is the person's to say, so no other tool gets it.
/// `None` when no tool is left.
fn joined_tools(base: &str, one: &str, other: &str) -> Option<String> {
    let tools = |line: &str| -> Option<BTreeSet<String>> {
        let names = line.strip_prefix("Only:")?.split(',');
        Some(names.map(|name| name.trim().to_owned()).collect())
    };
    let both = match (tools(base), tools(one), tools(other)) {
        (_, None, None) => return Some(String::new()),
        // One side is for every tool; the other says which, unless it only
        // added some itself.
        (base, None, Some(some)) | (base, Some(some), None) => {
            if base.is_some_and(|base| base.is_subset(&some)) {
                return Some(String::new());
            }
            some
        }
        (None, Some(one), Some(other)) => &one & &other,
        (Some(base), Some(one), Some(other)) => &(&one & &other) | &(&(&one | &other) - &base),
    };
    let both: Vec<String> = both.into_iter().collect();
    (!both.is_empty()).then(|| format!("Only: {}", both.join(", ")))
}

fn joined_texts(base: &str, theirs: &str, mine: &str) -> String {
    if theirs.is_empty() || mine.is_empty() {
        return only_new(base, &format!("{theirs}{mine}"));
    }
    match merge_rule_text(base, theirs, mine) {
        Ok(text) if !base.is_empty() => text,
        _ => joined_by_blocks(base, theirs, mine),
    }
}

fn joined_by_blocks(base: &str, theirs: &str, mine: &str) -> String {
    let untitled = titles_agree(theirs, mine);
    // The same words under other headings are another rule.
    let key = |under: &[&str], block: &str| {
        let words = block.split_whitespace().collect::<Vec<_>>().join(" ");
        (under.join("\n"), words)
    };
    let keys = |text: &str| -> HashSet<(String, String)> {
        let placed = placed(text, untitled).into_iter();
        placed.map(|(under, block)| key(&under, block)).collect()
    };
    let (in_base, in_mine) = (keys(base), keys(mine));
    let (mut text, mut at) = (String::new(), 0);
    for (under, block) in placed(theirs, untitled) {
        let key = key(&under, block);
        if !is_heading(block) && in_base.contains(&key) && !in_mine.contains(&key) {
            let from = block.as_ptr() as usize - theirs.as_ptr() as usize;
            text.push_str(&theirs[at..from]);
            at = from + block.len();
        }
    }
    text.push_str(&theirs[at..]);
    let in_theirs = keys(&text);
    for (under, block) in placed(mine, untitled) {
        let key = key(&under, block);
        if is_heading(block) || in_base.contains(&key) || in_theirs.contains(&key) {
            continue;
        }
        text = put_under(&text, &under, block, untitled);
    }
    text
}

/// `text` without the rules of `base`, whatever heading they stand under now:
/// the other computer took all of those out. A heading stays with what is new
/// under it.
fn only_new(base: &str, text: &str) -> String {
    let words = |block: &str| block.split_whitespace().collect::<Vec<_>>().join(" ");
    let gone: HashSet<String> = blocks(base).into_iter().map(words).collect();
    let all = placed(text, false);
    let is_new = |block: &str| !is_heading(block) && !gone.contains(&words(block));
    let new: Vec<_> = all.iter().filter(|(_, block)| is_new(block)).collect();
    let (mut kept, mut at) = (String::new(), 0);
    for (under, block) in &all {
        let stays = if is_heading(block) {
            new.iter().any(|(above, _)| above.starts_with(under))
        } else {
            is_new(block)
        };
        if !stays {
            let from = block.as_ptr() as usize - text.as_ptr() as usize;
            kept.push_str(&text[at..from]);
            at = from + block.len();
        }
    }
    kept.push_str(&text[at..]);
    kept.trim_start().to_owned()
}

/// `block` after the last block that stands right under the headings `under`
/// in `text`. Headings that are not there are added at the end of the section
/// they belong in. With none, it goes under the title, or else before the
/// first heading.
fn put_under(text: &str, under: &[&str], block: &str, untitled: bool) -> String {
    let all = placed(text, untitled);
    let offset = |inner: &str| inner.as_ptr() as usize - text.as_ptr() as usize;
    let place = |path: &[&str]| {
        let found = |(at, block): &(Vec<&str>, &str)| is_heading(block) && at == path;
        all.iter().position(found).map(|at| at + 1)
    };
    let (depth, from) = (0..=under.len())
        .rev()
        .find_map(|depth| Some((depth, place(&under[..depth])?)))
        .unwrap_or_default();
    if depth < under.len() {
        let ends = |(_, block): &&(Vec<&str>, &str)| {
            is_heading(block) && depth > 0 && level(block) <= level(under[depth - 1])
        };
        let at = match all[from..].iter().find(ends) {
            Some((_, next)) => offset(next),
            None => text.len(),
        };
        let (before, after) = (ended(&text[..at]), &text[at..]);
        let gap = if before.is_empty() || before.ends_with("\n\n") {
            ""
        } else {
            "\n"
        };
        let headings = under[depth..].join("\n\n");
        let end = if after.is_empty() { "" } else { "\n" };
        return format!("{before}{gap}{headings}\n\n{}{end}{after}", ended(block));
    }
    let last = all[from..]
        .iter()
        .take_while(|(_, one)| !is_heading(one))
        .last();
    let (at, gap_before, gap_after) = match last.or(from.checked_sub(1).map(|at| &all[at])) {
        Some((_, one)) => {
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
    /// The versions `sha` replaced, the newest first. Were `sha` lost before
    /// it was sent, as in a power cut, these say what the person has changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    before: Vec<String>,
    /// The library emptied this part, and it was handed on to be emptied here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    emptying: bool,
    /// It went here at once with every other rule, and was kept elsewhere.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    lost: bool,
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
    /// Each side keeps its own until the person makes them the same.
    differs: bool,
}

/// The newest versions, and their text put together the same way on every
/// computer.
fn tip_of<'a>(part: &Part, versions: &'a [RuleVersion]) -> (Vec<&'a RuleVersion>, Option<String>) {
    let head = head_of(versions);
    let leaves: Vec<&RuleVersion> = head.map(|head| head.leaves).unwrap_or_default();
    let mut tip = leaves
        .first()
        .map(|version| version.file.text.clone())
        .unwrap_or_default();
    for other in leaves.iter().skip(1) {
        if other.file.text != tip {
            let base = super::common_base(versions, leaves[0], other)
                .map(|base| base.file.text.as_str())
                .unwrap_or_default();
            let Some(text) = joined(part, base, &tip, &other.file.text) else {
                return (leaves, None);
            };
            tip = text;
        }
    }
    (leaves, Some(tip))
}

fn step(part: &Part, mine: &str, versions: &[RuleVersion], held: Option<&RHeld>) -> Step {
    let (leaves, tip) = tip_of(part, versions);
    let Some(tip) = tip else {
        return apart(mine, &leaves, held);
    };
    let one = leaves.iter().all(|leaf| leaf.file.text == tip);
    // What both sides said last. A version that is gone from the folder says
    // nothing about that; the ones it replaced do.
    let base = held.and_then(|held| {
        if !is_lost(versions, &held.sha) {
            return Some(held.text.clone());
        }
        let earlier = still_there(versions, &held.before);
        (!earlier.is_empty())
            .then(|| tip_of(part, &earlier).1)
            .flatten()
    });
    let want = match base {
        _ if leaves.is_empty() => mine.to_owned(),
        Some(base) if base == mine => tip.clone(),
        Some(base) if base == tip => mine.to_owned(),
        None if mine.is_empty() => tip.clone(),
        base => match joined(part, base.as_deref().unwrap_or(""), &tip, mine) {
            Some(text) => text,
            None => return apart(mine, &[], None),
        },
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

/// What to do while the folder's newest versions cannot be put together: each
/// computer keeps its own, and only what the person changes here since is
/// written, so that the versions can agree again.
fn apart(mine: &str, leaves: &[&RuleVersion], held: Option<&RHeld>) -> Step {
    match held {
        Some(held) if held.text != mine && leaves.iter().any(|leaf| leaf.sha == held.sha) => Step {
            write: Some(Write {
                parents: vec![held.sha.clone()],
                text: mine.to_owned(),
                only_joins: false,
            }),
            in_step: Some(None),
            take: None,
            differs: true,
        },
        _ => Step {
            differs: true,
            ..Step::default()
        },
    }
}

/// Put `mine`, the person's rules on this computer, and the library folder
/// in step. Answers with the parts the rules here should change to; `None`
/// when this computer shares no library, or its folder is not there.
///
/// `mine` is `None` when Wenlan keeps no rules here yet, or its record of
/// them is lost: then the library's are taken, and nothing counts as removed.
/// When more than one rule is gone at once and none is left, nothing moves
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
    let (held, take, stay) = tokio::task::spawn_blocking(move || {
        let mut stay = Vec::new();
        let mine = mine.as_ref();
        let take = pass(&settings, &folder, mine, &kept, &mut held, &mut stay);
        (held, take, stay)
    })
    .await
    .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))?;
    super::say_not_synced(settings_path, "rules", stay);
    if held != before {
        db.set_app_metadata(&held_key(), &serde_json::to_string(&held)?)
            .await?;
    }
    take.map(Some)
}

/// How many rules a part holds. A heading is none.
fn rules_in(id: &str, text: &str) -> usize {
    if id == Part::Undone.id() || text.trim().is_empty() {
        0
    } else if id.starts_with("when-") {
        1
    } else {
        let blocks = blocks(text).into_iter();
        blocks.filter(|block| !is_heading(block)).count()
    }
}

/// Whether nothing is left here of more than one rule that the library still
/// has. The person takes out the last one alone; all of them at once can be a
/// loss.
fn emptied(mine: &Texts, held: &AllHeld, read: &FolderRead<Part>) -> bool {
    let left = |(part, text): (&Part, &String)| rules_in(&part.id(), text) > 0;
    let there = |(part, versions): (&Part, &Vec<RuleVersion>)| {
        let tip = tip_of(part, versions).1;
        tip.is_none_or(|text| rules_in(&part.id(), &text) > 0)
    };
    let had = held.iter().filter(|(_, held)| !held.emptying);
    let had: usize = had.map(|(id, held)| rules_in(id, &held.text)).sum();
    had > 1 && !mine.iter().any(left) && read.parts.iter().any(there)
}

fn pass(
    settings: &ShareSettings,
    folder: &Path,
    mine: Option<&Texts>,
    kept: &BTreeSet<Part>,
    held: &mut AllHeld,
    stay: &mut Vec<NotSynced>,
) -> Result<Texts, WenlanError> {
    let read = read_folder(folder)?;
    let none = Texts::new();
    if mine.is_none() {
        held.clear();
    }
    let mine = mine.unwrap_or(&none);
    if emptied(mine, held, &read) {
        for held in held.values_mut() {
            held.lost = true;
        }
        log::warn!("[shared_space] every rule here is gone at once; none is removed elsewhere");
        stay.push(NotSynced {
            kind: NotSyncedKind::Rules,
            name: String::new(),
            why: NotSyncedWhy::AllGone,
        });
        return Ok(Texts::new());
    }
    // There are rules here again: the ones that were lost come back beside
    // them, and are not taken out elsewhere.
    held.retain(|_, held| !held.lost);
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
        if next.differs {
            stay.push(NotSynced {
                kind: NotSyncedKind::Rules,
                name: id.clone(),
                why: NotSyncedWhy::Differs,
            });
        }
        let result = next
            .write
            .as_ref()
            .map(|write| &write.text)
            .or(next.take.as_ref());
        if let Some(why) = result.and_then(|text| stays_put(text)) {
            // What was undone is nothing the person wrote.
            if *part != Part::Undone {
                stay.push(NotSynced {
                    kind: NotSyncedKind::Rules,
                    name: id,
                    why,
                });
            }
            continue;
        }
        let mut written = None;
        let mut before = Vec::new();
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
            let from = if only_joins {
                String::new()
            } else {
                settings.device_id.clone()
            };
            before = and_replaced(versions, &parents);
            let file = serde_json::to_string(&Written {
                parents,
                text,
                at,
                from,
                kept: Vec::new(),
                settled: Vec::new(),
            })?;
            written =
                Some(write_version_under(folder, RULES_DIR, &settings.member_id, &id, &file)?.0);
        }
        if let Some(sha) = next.in_step.and_then(|sha| sha.or(written)) {
            if let Some(there) = versions.iter().find(|version| version.sha == sha) {
                before = and_replaced(versions, &there.file.parents);
            }
            held.insert(
                id,
                RHeld {
                    sha,
                    text: text.to_owned(),
                    before,
                    emptying: false,
                    lost: false,
                },
            );
        }
        if let Some(text) = next.take {
            if let Some(held) = held.get_mut(&part.id()) {
                held.emptying = text.trim().is_empty();
            }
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
    let Ok(Some(file)) = super::read_space_file(&folder) else {
        return false;
    };
    read_folder(&folder).is_ok_and(|read| {
        read.parts
            .values()
            .flatten()
            .any(|version| version.file.from == file.main_device)
    })
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod tests;
