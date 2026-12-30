// SPDX-License-Identifier: Apache-2.0
//! A rule line a person or AI tool adds by hand to one tool's own rules file
//! goes to every tool without a question (UX-SKILL-10, UX-SKILL-20). Only a
//! plain list line that adds to the file and touches nothing else counts. The
//! Rules page and `wenlan rules review` name it afterwards, with Undo.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use wenlan_core::{rulesync_personal::personal_target, rulesync_team::rule_groups};
use wenlan_types::rulesync::{
    PullbackAction, PullbackDecision, PullbackKind, RuleLinesSharedLine, RulesSetupCode as Code,
    SkillUpdateTaken,
};

use crate::rulesync_apply::FileRoot;
use wenlan_types::rulesync::RulesSyncReport;

use super::{
    inspect, personal_rules::MasterChangeOrigin, Card, Draft, DraftScope, Kind, Manifest,
    PlainEditsSent, Pullback, Setup, SyncCaller,
};

/// Rule lines a tool added that Wenlan shared by itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Shared {
    pub id: String,
    /// The tool the lines were added in, by display name.
    pub tool: String,
    /// The other tools that got them, by display name.
    pub tools: Vec<String>,
    /// Tools whose rules file had an edit waiting for review when the lines
    /// were shared: Wenlan does not write such a file, so they had not got
    /// the lines yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<String>,
    /// The lines as the tool wrote them.
    pub lines: Vec<String>,
    /// Seconds since 1970.
    pub at: u64,
    /// The other tools' own copies of these lines that the share marked to
    /// keep, by tool id. Undo drops these marks again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kept: BTreeMap<String, BTreeSet<String>>,
    /// Whether Wenlan added a blank line after the shared rules to set off
    /// a tool's heading; Undo takes exactly that one line out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub set_off: bool,
    /// The lines left the shared rules since. If they are there again someone
    /// put them back, and this share no longer has an Undo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

const ID: &str = "sent:rule:";
/// Said when no record of the lines is left. Undo, Keep and the 14 days all
/// take the record off the list, so this names none of them as the cause.
const NO_LONGER_LISTED: &str = "This is no longer listed: it was undone or kept, or is older than 14 days. Run `wenlan rules review` to see what is.";

/// The refusal for [`NO_LONGER_LISTED`]; `server_error` answers it with a
/// stable code so a screen can word it in the person's language.
#[derive(Debug)]
pub(crate) struct NoLongerListed;

impl std::fmt::Display for NoLongerListed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(NO_LONGER_LISTED)
    }
}

impl std::error::Error for NoLongerListed {}

impl NoLongerListed {
    pub(crate) fn reply(&self) -> crate::error::ServerError {
        crate::error::ServerError::Structured {
            status: axum::http::StatusCode::CONFLICT,
            body: serde_json::json!({
                "error": NO_LONGER_LISTED,
                "code": wenlan_types::rulesync::RULE_LINE_NO_LONGER_LISTED_CODE,
            }),
        }
    }
}
const CHANGED_SINCE: &str =
    "This rule was changed since it was shared, so it can no longer be undone here. Edit your rules to remove it.";
/// The longest list line that still counts as one plain rule. Measured on the
/// 144 list lines in this repository's own AGENTS.md files: the longest is 103
/// characters and 99 percent are 95 or fewer. Twice the longest leaves room
/// for a rule written in one sentence more wordy than ours; anything longer is
/// a paragraph or a pasted block, which is a question, not a rule to spread.
const LONGEST_RULE_LINE: usize = 206;
const MOST_REFUSED: usize = 256;

/// Cards Wenlan tried to share and could not; they stay questions.
static REFUSED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// An undo of one of these lines, by the id the review list gave it.
pub(super) fn is_shared(id: &str) -> bool {
    id.starts_with(ID)
}

/// The text of a rule line, without its list mark.
pub(crate) fn rule_text(line: &str) -> &str {
    let line = line.trim();
    line.strip_prefix(['-', '*', '+']).unwrap_or(line).trim()
}

/// A list item written as plain words: one rule, no hidden comment, no code,
/// no import (`@path` loads a file into every tool), no tag, no invisible or
/// control character, and not longer than a rule is.
fn plain_list_item(line: &str) -> bool {
    let text = line.trim_end_matches(['\r', '\n']);
    let tag = text
        .find('<')
        .is_some_and(|open| text[open..].contains('>'));
    !text.contains("<!--")
        && !text.contains("-->")
        && !text.contains("```")
        && !tag
        && !text.split_whitespace().any(|word| word.starts_with('@'))
        && !text
            .chars()
            .any(|ch| (ch.is_control() && ch != '\t') || is_format_char(ch))
        && text.chars().count() <= LONGEST_RULE_LINE
        && rule_groups(text)
            .iter()
            .map(|group| group.rules)
            .sum::<usize>()
            == 1
        && !text.trim().is_empty()
}

/// Unicode "Cf" characters: zero-width, bidirectional marks and the like.
fn is_format_char(ch: char) -> bool {
    matches!(ch,
        '\u{00ad}' | '\u{0600}'..='\u{0605}' | '\u{061c}' | '\u{06dd}' | '\u{070f}'
        | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
}

/// What sharing this card's edit would do, when it only adds plain list
/// lines to one tool's own rules file: nothing is removed or changed, no
/// other tool changed the same lines, and the tool has no version of its own.
fn sendable(card: &Card, drafts: &[Draft], manifest: &Manifest) -> Option<(Shared, String)> {
    let wire = &card.wire;
    if wire.reason_code != Some(Code::UnverifiedRule)
        || wire.kind != PullbackKind::Conflict
        || card.paths.len() != 1 && !card.same_edit
        || !card.share_plans.is_empty()
        || !wire.removed.is_empty()
        || !wire.leaves_shared.is_empty()
        || !wire.empties_shared.is_empty()
        || !wire.changes_own_lines.is_empty()
        || !manifest.adopted
    {
        return None;
    }
    let path = card.paths.iter().next()?;
    let draft = drafts.iter().find(|draft| draft.path == *path)?;
    let DraftScope::Rule(changes) = &draft.scope else {
        return None;
    };
    let added: Vec<&String> = changes.iter().flat_map(|change| &change.added).collect();
    if changes.is_empty()
        || changes.iter().any(|change| !change.removed.is_empty())
        || added
            .iter()
            .any(|line| !line.trim().is_empty() && !plain_list_item(line))
    {
        return None;
    }
    let lines: Vec<String> = added
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.trim_end().to_owned())
        .collect();
    if lines.is_empty() {
        return None;
    }
    let Kind::Rule { target, .. } = &manifest.delivered.get(path)?.kind else {
        return None;
    };
    if card.paths.iter().any(|path| {
        matches!(&manifest.delivered.get(path).map(|delivery| &delivery.kind),
            Some(Kind::Rule { target, .. }) if manifest.master.overrides.contains_key(target))
    }) || manifest
        .scope_reviews
        .values()
        .any(|review| card.paths.contains(&review.path))
    {
        return None;
    }
    let name = |target: &str| personal_target(target).map(|item| item.tool.display_name());
    let tool = name(target)?.to_owned();
    let tools: Vec<String> = manifest
        .delivered
        .values()
        .filter_map(|delivery| match &delivery.kind {
            Kind::Rule { target: other, .. } if other != target => name(other),
            _ => None,
        })
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    // With no other tool there is nothing to share it with.
    if tools.is_empty() {
        return None;
    }
    Some((
        Shared {
            id: format!("{ID}{}", wire.id.chars().take(12).collect::<String>()),
            tool,
            tools,
            waiting: Vec::new(),
            lines,
            at: now(),
            kept: BTreeMap::new(),
            set_off: false,
            gone: false,
        },
        target.clone(),
    ))
}

/// Whether some tool's added rule lines would be shared now.
pub(super) fn may_share(setup: &Setup) -> bool {
    let Ok(Some(manifest)) = setup.load_if_present() else {
        return false;
    };
    let Ok(root) = setup.home_files() else {
        return false;
    };
    let Ok(Pullback { drafts, cards, .. }) = inspect(&setup.home, &setup.data, &root, &manifest)
    else {
        return false;
    };
    cards.iter().any(|card| {
        sendable(card, &drafts, &manifest).is_some()
            && !REFUSED
                .lock()
                .is_ok_and(|refused| refused.contains(&card.wire.id))
    })
}

/// The lines Wenlan shared lately that are still in the shared rules, newest
/// first, as recorded.
#[cfg(test)]
pub(super) fn shared_lines(manifest: &Manifest) -> Vec<RuleLinesSharedLine> {
    shared_lines_waiting(manifest, None)
}

/// What the tools hold right now: which have an edit waiting for review, and
/// the text of each one's rules files.
pub(super) struct ToolState {
    waiting: BTreeSet<String>,
    files: std::collections::BTreeMap<String, Vec<String>>,
}

impl ToolState {
    /// Whether `tool`'s rules file has every one of `lines`.
    fn holds(&self, tool: &str, lines: &[String]) -> bool {
        self.files.get(tool).is_some_and(|texts| {
            texts.iter().any(|text| {
                lines
                    .iter()
                    .all(|line| text.lines().any(|have| have.trim_end() == line.trim_end()))
            })
        })
    }
}

/// As [`shared_lines`], read against what the tools hold now. A tool has the
/// line when its file does: if it also has an edit waiting, Wenlan does not
/// write it, so it keeps the line until that edit is answered. A tool that
/// has no such line is named in neither list.
pub(super) fn shared_lines_waiting(
    manifest: &Manifest,
    state: Option<&ToolState>,
) -> Vec<RuleLinesSharedLine> {
    let now = now();
    manifest
        .shared_rule_lines
        .iter()
        .rev()
        .filter(|shared| now.saturating_sub(shared.at) < super::tool_change::LISTED_FOR)
        .filter(|shared| !shared.gone)
        .filter(|shared| without_lines(&manifest.master.shared, shared).is_some())
        .map(|shared| {
            let (tools, waiting) = match state {
                None => (shared.tools.clone(), shared.waiting.clone()),
                Some(state) => {
                    let (waiting, tools) = held_by(shared, state);
                    (tools, waiting)
                }
            };
            RuleLinesSharedLine {
                id: shared.id.clone(),
                tool: shared.tool.clone(),
                tools,
                waiting,
                lines: shared.lines.clone(),
                at: shared.at,
            }
        })
        .collect()
}

/// The tools among the one that added the lines, the ones they went to and
/// the ones that waited, that hold them now: (with an edit waiting, without).
/// The tool that added them is not named in the second list.
fn held_by(shared: &Shared, state: &ToolState) -> (Vec<String>, Vec<String>) {
    let mut waiting = Vec::new();
    let mut reached = Vec::new();
    for tool in std::iter::once(&shared.tool)
        .chain(&shared.tools)
        .chain(&shared.waiting)
    {
        if waiting.contains(tool) || reached.contains(tool) || !state.holds(tool, &shared.lines) {
            continue;
        }
        if state.waiting.contains(tool) {
            waiting.push(tool.clone());
        } else if *tool != shared.tool {
            reached.push(tool.clone());
        }
    }
    (waiting, reached)
}

/// `text` without one occurrence of each line, or None when one is gone.
fn remove_lines(text: &str, lines: &[String]) -> Option<String> {
    let mut kept: Vec<&str> = text.split_inclusive('\n').collect();
    for line in lines {
        let at = kept
            .iter()
            .rposition(|kept| kept.trim_end() == line.trim_end())?;
        kept.remove(at);
    }
    Some(kept.concat())
}

/// The shared rules without the lines `shared` added, and without the one
/// blank line Wenlan put after them when it set a tool's heading off. A
/// blank line the person wrote stays.
fn without_lines(text: &str, shared: &Shared) -> Option<String> {
    let mut next = remove_lines(text, &shared.lines)?;
    // Text left with no final newline has no blank line of Wenlan's to take.
    if let Some(body) = next.strip_suffix('\n').filter(|_| shared.set_off) {
        let body = body.strip_suffix('\r').unwrap_or(body);
        let at = body.rfind('\n').map_or(0, |at| at + 1);
        if body[at..].trim().is_empty() {
            next.truncate(at);
        }
    }
    Some(next)
}

/// Marks each share whose lines were in `before`, the shared rules until this
/// change, and are not there now.
pub(super) fn forget_gone_lines(manifest: &mut Manifest, before: &str) {
    let now = &manifest.master.shared;
    for shared in &mut manifest.shared_rule_lines {
        shared.gone |=
            without_lines(before, shared).is_some() && without_lines(now, shared).is_none();
    }
}

/// A tool's edited text without the new lines Wenlan already shared by
/// themselves from another tool, so sharing the edit does not add them again.
pub(super) fn without_shared_already(manifest: &Manifest, before: &str, after: &str) -> String {
    let count = |text: &str, line: &str| {
        text.lines()
            .filter(|have| have.trim_end() == line.trim_end())
            .count()
    };
    let mut after = after.to_owned();
    for line in manifest.shared_rule_lines.iter().flat_map(|one| &one.lines) {
        if count(&manifest.master.shared, line) > 0 && count(&after, line) > count(before, line) {
            if let Some(next) = remove_lines(&after, std::slice::from_ref(line)) {
                after = next;
            }
        }
    }
    after
}

fn said(shared: &Shared) -> String {
    let lines = shared
        .lines
        .iter()
        .map(|line| format!("\u{201c}{}\u{201d}", rule_text(line)))
        .collect::<Vec<_>>()
        .join(" ");
    let (noun, it) = if shared.lines.len() == 1 {
        ("a rule", "it")
    } else {
        ("rules", "them")
    };
    let waiting = if shared.waiting.is_empty() {
        String::new()
    } else {
        format!(
            " Waiting for review in {}, which {} an edit to answer first.",
            list_names(&shared.waiting),
            if shared.waiting.len() == 1 {
                "has"
            } else {
                "have"
            },
        )
    };
    if shared.tools.is_empty() {
        return format!(
            "{} added {noun}: {lines} Wenlan has not shared {it} with a tool yet.{waiting}",
            shared.tool
        );
    }
    format!(
        "{} added {noun}: {lines} Wenlan shared {it} with {}.{waiting}",
        shared.tool,
        list_names(&shared.tools)
    )
}

/// `Codex`, `Codex and Cursor`, `Codex, Cursor and OpenCode`.
pub(crate) fn list_names(tools: &[String]) -> String {
    match tools {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The tools whose rules file has an edit waiting for review. Wenlan never
/// writes such a file, so a rule line does not reach it, or leave it, until
/// the edit is answered.
fn waiting_tools(setup: &Setup) -> Result<Vec<String>> {
    let _lock = setup.lock_quick()?;
    let Some(manifest) = setup.load_if_present()? else {
        return Ok(Vec::new());
    };
    let root = setup.home_files()?;
    Ok(tool_state(setup, &root, &manifest)?
        .waiting
        .into_iter()
        .collect())
}

/// Who has an edit waiting and what each tool's rules files say, for a
/// caller that holds the setup lock.
fn tool_state(setup: &Setup, root: &FileRoot, manifest: &Manifest) -> Result<ToolState> {
    let Pullback { cards, .. } = inspect(&setup.home, &setup.data, root, manifest)?;
    let name = |path: &std::path::Path| match &manifest.delivered.get(path)?.kind {
        Kind::Rule { target, .. } => {
            personal_target(target).map(|item| item.tool.display_name().to_owned())
        }
        _ => None,
    };
    let waiting = cards
        .iter()
        .flat_map(|card| &card.paths)
        .filter_map(|path| name(path))
        .collect::<BTreeSet<_>>();
    let mut files: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for path in manifest.delivered.keys() {
        let Some(tool) = name(path) else { continue };
        if let Ok(crate::rulesync_apply::Snapshot::File { bytes, .. }) = root.read(path, false) {
            files
                .entry(tool)
                .or_default()
                .push(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    Ok(ToolState { waiting, files })
}

fn waiting_now(setup: &Setup) -> Vec<String> {
    waiting_tools(setup).unwrap_or_default()
}

/// What the review list shows: the shared lines, with each tool named as
/// having the line or as keeping it behind an edit waiting for review, read
/// afresh.
pub(super) fn listed(setup: &Setup, manifest: &Manifest) -> Vec<RuleLinesSharedLine> {
    // Only lines that will be shown need the tools read: most polls find
    // none, or only records past their days.
    let now = now();
    let shown = |shared: &&Shared| {
        now.saturating_sub(shared.at) < super::tool_change::LISTED_FOR
            && without_lines(&manifest.master.shared, shared).is_some()
    };
    if !manifest
        .shared_rule_lines
        .iter()
        .any(|shared| shown(&shared))
    {
        return Vec::new();
    }
    let state = setup.lock_quick().ok().and_then(|_lock| {
        let root = setup.home_files().ok()?;
        tool_state(setup, &root, manifest).ok()
    });
    shared_lines_waiting(manifest, state.as_ref())
}

/// How a person undoes it from the terminal.
fn undo_hint(shared: &Shared) -> String {
    format!("To undo: `wenlan rules review {}`.", shared.id)
}

/// Another tool that already had one of the shared lines as its own keeps
/// that copy: the sync's cleanup of lines that repeat the shared rules
/// (UX-SKILL-56) would otherwise take it, and Undo of the share, which only
/// takes the lines out of the shared rules, would leave that tool without a
/// line the person wrote there. Only copies the share made into repeats are
/// kept; a line that already repeated a shared rule is left to the cleanup.
/// Answers the marks it added, by tool, so Undo of the share can drop them.
fn keep_other_tools_copies(
    manifest: &mut Manifest,
    source: &str,
    lines: &[String],
) -> BTreeMap<String, BTreeSet<String>> {
    let mut added = BTreeMap::new();
    let Some(before) = remove_lines(&manifest.master.shared, lines) else {
        return added;
    };
    let after = &manifest.master.shared;
    for (tool, overlay) in &manifest.master.overlays {
        if tool == source {
            continue;
        }
        let owner = super::repeat_owner(manifest, tool);
        let was = crate::rulesync_layers::repeated_shared_rule_keys(overlay, &before, &owner);
        let kept: BTreeSet<String> =
            crate::rulesync_layers::repeated_shared_rule_keys(overlay, after, &owner)
                .difference(&was)
                .cloned()
                .collect();
        let marks = manifest
            .kept_shared_duplicates
            .entry(tool.clone())
            .or_default();
        let new: BTreeSet<String> = kept.difference(marks).cloned().collect();
        marks.extend(new.iter().cloned());
        if marks.is_empty() {
            manifest.kept_shared_duplicates.remove(tool);
        }
        if !new.is_empty() {
            added.insert(tool.clone(), new);
        }
    }
    added
}

/// Drop the keep marks a share added, once its lines leave the shared rules.
fn drop_kept_copies(manifest: &mut Manifest, kept: &BTreeMap<String, BTreeSet<String>>) {
    for (tool, keys) in kept {
        if let Some(marks) = manifest.kept_shared_duplicates.get_mut(tool) {
            marks.retain(|key| !keys.contains(key));
            if marks.is_empty() {
                manifest.kept_shared_duplicates.remove(tool);
            }
        }
    }
}

impl Setup {
    /// Share every plain list line a tool added by hand with the other
    /// tools. A refusal leaves the card a question.
    pub(super) fn share_added_rule_lines(
        &self,
        generated: &crate::skill_grow::ToolFileLines,
    ) -> Result<PlainEditsSent> {
        self.share_added_rule_lines_with(|root, manifest| {
            self.sync_member(root, manifest, generated, SyncCaller::Background)
        })
    }

    /// As [`Self::share_added_rule_lines`], with the sync that delivers the
    /// shared rules to the tools.
    pub(super) fn share_added_rule_lines_with(
        &self,
        sync: impl Fn(&FileRoot, &mut Manifest) -> Result<RulesSyncReport>,
    ) -> Result<PlainEditsSent> {
        let found = {
            let _lock = self.lock_quick()?;
            let Some(manifest) = self.load_if_present()?.filter(|manifest| manifest.adopted) else {
                return Ok(PlainEditsSent::default());
            };
            let root = self.home_files()?;
            let Pullback { drafts, cards, .. } = inspect(&self.home, &self.data, &root, &manifest)?;
            cards
                .iter()
                .filter(|card| {
                    !REFUSED
                        .lock()
                        .is_ok_and(|refused| refused.contains(&card.wire.id))
                })
                .filter_map(|card| {
                    sendable(card, &drafts, &manifest)
                        .map(|(shared, target)| (card.wire.id.clone(), target, shared))
                })
                .collect::<Vec<_>>()
        };
        let mut result = PlainEditsSent::default();
        for (card, target, shared) in found {
            // Lines that are already shared rules, word for word, are not
            // shared again: the tool keeps them as its own for a moment and
            // the sync's cleanup of repeats (UX-SKILL-56) takes them out,
            // into rule history, so the person can undo it.
            if self.repeats_shared_rules(&shared.lines) {
                let copies = |manifest: Option<Manifest>| {
                    let overlay = manifest
                        .and_then(|manifest| manifest.master.overlays.get(&target).cloned())
                        .unwrap_or_default();
                    shared
                        .lines
                        .iter()
                        .map(|line| {
                            overlay
                                .lines()
                                .filter(|held| held.trim_end() == line)
                                .count()
                        })
                        .collect::<Vec<_>>()
                };
                let before = copies(self.load_if_present().ok().flatten());
                match self.review_as(
                    &PullbackDecision {
                        id: card.clone(),
                        action: PullbackAction::ToolOnly,
                        file: None,
                    },
                    MasterChangeOrigin::ToolEdit(&target),
                    None,
                    |root, manifest| sync(root, manifest),
                ) {
                    Ok(report) => {
                        // The cleanup of repeats takes a copy out only at
                        // the top level or under the tool's own heading:
                        // under another heading it may mean something else,
                        // so it stays the tool's own.
                        let stayed = copies(self.load_if_present().ok().flatten())
                            .iter()
                            .zip(&before)
                            .any(|(after, before)| after > before);
                        tracing::info!(
                            tool = %shared.tool,
                            lines = shared.lines.len(),
                            stayed,
                            "[rules] a line added to a tool repeats a shared rule"
                        );
                        result.answered = true;
                        result.written.extend(report.written);
                        let that = if shared.lines.len() == 1 {
                            "that line"
                        } else {
                            "those lines"
                        };
                        result.notes.push(if stayed {
                            (
                                format!(
                                    "Your shared rules already have {that} under another heading, so Wenlan kept the copy you added as {}'s own and did not share it again.",
                                    shared.tool
                                ),
                                "To share it with every tool, add it under the same heading in your shared rules.".into(),
                            )
                        } else {
                            (
                                format!(
                                    "{} already reads {that} in your shared rules, so Wenlan removed the copy you added there.",
                                    shared.tool
                                ),
                                "To undo: `wenlan rules history list`, then `wenlan rules history restore` the version before it.".into(),
                            )
                        });
                    }
                    Err(error) => {
                        tracing::warn!(%error, "[rules] a repeated line in a tool stays a question");
                    }
                }
                continue;
            }
            match self.share_one(&card, &target, shared, &sync) {
                Ok((written, mut shared)) => {
                    result.answered = true;
                    result.written.extend(written);
                    // A tool whose file has an edit waiting was not written.
                    let waiting = waiting_now(self);
                    let (skipped, reached): (Vec<String>, Vec<String>) = shared
                        .tools
                        .iter()
                        .cloned()
                        .partition(|tool| waiting.contains(tool));
                    if !skipped.is_empty() {
                        shared.tools = reached;
                        shared.waiting = skipped;
                        let (id, tools, skipped) = (
                            shared.id.clone(),
                            shared.tools.clone(),
                            shared.waiting.clone(),
                        );
                        let _ = self.change_shared(|manifest| {
                            for old in &mut manifest.shared_rule_lines {
                                if old.id == id {
                                    old.tools = tools.clone();
                                    old.waiting = skipped.clone();
                                }
                            }
                        });
                    }
                    result.notes.push((said(&shared), undo_hint(&shared)));
                }
                Err(error) => {
                    tracing::debug!(%error, "A tool's added rule stays a question");
                    if let Ok(mut refused) = REFUSED.lock() {
                        if refused.len() >= MOST_REFUSED {
                            refused.clear();
                        }
                        refused.insert(card);
                    }
                }
            }
        }
        result.dedupe_written();
        Ok(result)
    }

    fn repeats_shared_rules(&self, lines: &[String]) -> bool {
        let Ok(Some(manifest)) = self.load_if_present() else {
            return false;
        };
        !lines.is_empty()
            && lines.iter().all(|line| {
                crate::rulesync_layers::is_exact_shared_rule_line(&manifest.master.shared, line)
            })
    }

    /// Answer `card` for all tools, with the rule history naming the tool.
    /// The record for Undo is saved first; one without its share is never
    /// listed, a share without its record could not be undone.
    fn share_one(
        &self,
        card: &str,
        target: &str,
        shared: Shared,
        sync: impl Fn(&FileRoot, &mut Manifest) -> Result<RulesSyncReport>,
    ) -> Result<(Vec<String>, Shared)> {
        let id = shared.id.clone();
        let mut done = shared.clone();
        let mut shared_before = String::new();
        self.change_shared(|manifest| {
            shared_before = manifest.master.shared.clone();
            let now = now();
            manifest
                .shared_rule_lines
                .retain(|old| now.saturating_sub(old.at) < super::tool_change::LISTED_FOR);
            manifest
                .shared_rule_lines
                .retain(|old| !old.gone || old.id != shared.id);
            // The same card shared twice by two callers keeps one record.
            if manifest
                .shared_rule_lines
                .iter()
                .all(|old| old.id != shared.id)
            {
                manifest.shared_rule_lines.push(shared);
            }
        })?;
        let lines = done.lines.clone();
        let reviewed = self.review_as(
            &PullbackDecision {
                id: card.to_owned(),
                action: PullbackAction::AllTools,
                file: None,
            },
            MasterChangeOrigin::ToolEdit(target),
            None,
            |root, manifest| {
                let kept = keep_other_tools_copies(manifest, target, &lines);
                if !kept.is_empty() {
                    for old in &mut manifest.shared_rule_lines {
                        if old.id == id {
                            for (tool, keys) in &kept {
                                old.kept
                                    .entry(tool.clone())
                                    .or_default()
                                    .extend(keys.clone());
                            }
                        }
                    }
                }
                sync(root, manifest)
            },
        );
        match reviewed {
            Ok(report) => {
                // Whether Wenlan set a heading off with a blank line it added
                // after the shared rules: the lines out leave one more blank.
                let _ = self.change_shared(|manifest| {
                    let after = &manifest.master.shared;
                    let set_off = remove_lines(after, &done.lines).is_some_and(|rest| {
                        rest.strip_prefix(shared_before.as_str())
                            .is_some_and(|extra| extra == "\n" || extra == "\r\n")
                    });
                    for old in &mut manifest.shared_rule_lines {
                        if old.id == id {
                            old.set_off = set_off;
                        }
                    }
                    done.set_off = set_off;
                });
                Ok((report.written, done))
            }
            Err(error) => {
                // A record stays while its lines are in the shared rules: another
                // caller's share of the same card may be the one that wrote them.
                let _ = self.change_shared(|manifest| {
                    let master = manifest.master.shared.clone();
                    manifest
                        .shared_rule_lines
                        .retain(|old| old.id != id || without_lines(&master, old).is_some());
                });
                Err(error)
            }
        }
    }

    fn change_shared(&self, change: impl FnOnce(&mut Manifest)) -> Result<()> {
        let _lock = self.lock()?;
        let mut manifest = self.load()?.context("Run wenlan rules adopt first")?;
        change(&mut manifest);
        self.save(&manifest)
    }

    /// Stop naming shared lines on the Rules page and keep them in every
    /// tool. Undo goes with the notice.
    pub(super) fn dismiss_shared_rule_lines(&self, id: &str) -> Result<()> {
        self.change_shared(|manifest| manifest.shared_rule_lines.retain(|old| old.id != id))
    }

    /// Take the lines out of the shared rules, so no tool has them. The
    /// change goes into rule history as the person's.
    pub(super) fn undo_shared_rule_lines(
        &self,
        id: &str,
        generated: &crate::skill_grow::ToolFileLines,
    ) -> Result<SkillUpdateTaken> {
        self.undo_shared_rule_lines_with(id, |root, manifest| {
            self.sync_member(root, manifest, generated, SyncCaller::Background)
        })
    }

    pub(super) fn undo_shared_rule_lines_with(
        &self,
        id: &str,
        sync: impl FnOnce(&FileRoot, &mut Manifest) -> Result<RulesSyncReport>,
    ) -> Result<SkillUpdateTaken> {
        let _lock = self.lock()?;
        let root = self.home_files()?;
        let mut manifest = self.load()?.context("Run wenlan rules adopt first")?;
        self.recover(&root, &mut manifest)?;
        let at = manifest
            .shared_rule_lines
            .iter()
            .position(|shared| shared.id == id)
            .ok_or(NoLongerListed)?;
        let shared = manifest.shared_rule_lines[at].clone();
        ensure!(!shared.gone, CHANGED_SINCE);
        let held_before = held_by(&shared, &tool_state(self, &root, &manifest)?);
        let next = without_lines(&manifest.master.shared, &shared).context(CHANGED_SINCE)?;
        // Past the days it is listed for, Undo is not offered either.
        if now().saturating_sub(shared.at) >= super::tool_change::LISTED_FOR {
            return Err(NoLongerListed.into());
        }
        // The other tools' copies this share kept are theirs again to clean
        // up. The rule checkpoint carries the keep marks from before the
        // change, so they are dropped first.
        drop_kept_copies(&mut manifest, &shared.kept);
        let before = manifest.clone();
        // Each tool's record of lines it once added forgets the ones taken
        // out, or its next added line would meet a shared rule of unclear
        // origin and wait as a card.
        let before_shared = std::mem::replace(&mut manifest.master.shared, next);
        let after_shared = manifest.master.shared.clone();
        for authored in manifest.authored_rules.values_mut() {
            authored.remove_deleted_shared(&before_shared, &after_shared)?;
        }
        manifest.shared_rule_lines.remove(at);
        super::personal_rules::checkpoint_master_change(self, &mut manifest, before, true)?;
        sync(&root, &mut manifest)?;
        // A tool whose file has an edit waiting was not written: if its file
        // had the line it still has it. One that never got it, or no longer
        // has it, is named in neither list.
        let (waiting, reached) = held_before;
        Ok(SkillUpdateTaken {
            name: shared
                .lines
                .iter()
                .map(|line| rule_text(line))
                .collect::<Vec<_>>()
                .join("; "),
            to: shared.tool,
            tools: reached,
            waiting,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{
        pullback_file, review_file, Fixture, CLAUDE, CODEX, RULE_CREDENTIALS,
    };
    use super::*;

    fn share(f: &Fixture) -> PlainEditsSent {
        f.setup
            .share_added_rule_lines_with(|root, manifest| f.sync_review(root, manifest))
            .unwrap()
    }

    fn undo(f: &Fixture, id: &str) -> Result<SkillUpdateTaken> {
        f.setup
            .undo_shared_rule_lines_with(id, |root, manifest| f.sync_review(root, manifest))
    }

    /// A line is not plain when it has `needle` in it; the same line without
    /// it is.
    fn refused(plain: &str, with: &str) {
        assert!(plain_list_item(plain), "{plain:?}");
        assert!(!plain_list_item(with), "{with:?}");
    }

    /// Every tool's rules file with the same lines added.
    fn add_everywhere(f: &Fixture, added: &str) {
        for path in [CLAUDE, CODEX] {
            f.write(path, &format!("{}{added}", f.text(path)));
        }
    }

    #[test]
    fn ux_skill_55_the_same_change_in_two_tools_is_one_question() {
        for action in [
            PullbackAction::AllTools,
            PullbackAction::ToolOnly,
            PullbackAction::Revert,
        ] {
            let f = Fixture::new();
            f.adopt_from_plan();
            let before = [f.text(CLAUDE), f.text(CODEX)];
            add_everywhere(&f, "\n# Deploys\n\nAsk before a deploy.\n");
            let after = [f.text(CLAUDE), f.text(CODEX)];
            let cards = f.sync_with("").proposals;
            assert_eq!(cards.len(), 1, "{cards:?}");
            assert_eq!(cards[0].files, [CLAUDE, CODEX]);
            assert_eq!(cards[0].diff.matches("+Ask before a deploy.").count(), 1);
            let answer = PullbackDecision {
                id: cards[0].id.clone(),
                action,
                file: None,
            };
            let left = f
                .setup
                .review_using(&answer, |root, manifest| f.sync_review(root, manifest))
                .unwrap();
            assert!(left.proposals.is_empty(), "{action:?}: {left:?}");
            assert!(left.blocked.is_empty(), "{action:?}: {left:?}");
            let now = [f.text(CLAUDE), f.text(CODEX)];
            match action {
                PullbackAction::Revert => assert_eq!(now, before),
                PullbackAction::ToolOnly => assert_eq!(now, after),
                // A shared line sits above each tool's own lines.
                _ => {
                    for (text, own) in now.iter().zip(["Claude only.", "Codex only."]) {
                        assert_eq!(text.matches("Ask before a deploy.").count(), 1);
                        assert!(text.contains(own));
                    }
                }
            }
            let shared = f.setup.load().unwrap().unwrap().master.shared;
            assert_eq!(
                shared.contains("Ask before a deploy."),
                action == PullbackAction::AllTools
            );
            assert!(f.sync_with("").written.is_empty());
        }
    }

    #[test]
    fn ux_skill_55_the_same_plain_line_in_two_tools_is_shared_once() {
        let f = Fixture::new();
        f.adopt_from_plan();
        add_everywhere(&f, "- Use pnpm, not npm.\n");
        assert!(share(&f).answered);
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(shared_lines(&manifest).len(), 1);
        assert_eq!(
            manifest
                .master
                .shared
                .matches("- Use pnpm, not npm.")
                .count(),
            1
        );
        for path in [CLAUDE, CODEX] {
            assert_eq!(f.text(path).matches("- Use pnpm, not npm.").count(), 1);
        }
        assert!(f.sync_with("").proposals.is_empty());
    }

    #[test]
    fn ux_skill_55_the_same_reworded_rule_in_two_tools_is_one_question() {
        for action in [
            PullbackAction::AllTools,
            PullbackAction::ToolOnly,
            PullbackAction::Revert,
        ] {
            let f = Fixture::new();
            f.adopt_from_plan();
            let before = [f.text(CLAUDE), f.text(CODEX)];
            for path in [CLAUDE, CODEX] {
                f.write(path, &f.text(path).replace("One rule.", "One better rule."));
            }
            let after = [f.text(CLAUDE), f.text(CODEX)];
            let cards = f.sync_with("").proposals;
            assert_eq!(cards.len(), 1, "{cards:?}");
            assert_eq!(cards[0].files, [CLAUDE, CODEX]);
            assert_eq!(cards[0].leaves_shared, [CLAUDE, CODEX]);
            let answer = PullbackDecision {
                id: cards[0].id.clone(),
                action,
                file: None,
            };
            let left = f
                .setup
                .review_using(&answer, |root, manifest| f.sync_review(root, manifest))
                .unwrap();
            assert!(left.proposals.is_empty(), "{action:?}: {left:?}");
            assert!(left.blocked.is_empty(), "{action:?}: {left:?}");
            let expected = if action == PullbackAction::Revert {
                before
            } else {
                after
            };
            assert_eq!([f.text(CLAUDE), f.text(CODEX)], expected, "{action:?}");
            let master = f.setup.load().unwrap().unwrap().master;
            assert_eq!(
                master.shared.contains("One better rule."),
                action == PullbackAction::AllTools
            );
            assert!(master.overrides.is_empty(), "{action:?}");
            assert!(f.sync_with("").proposals.is_empty());
        }
    }

    #[test]
    fn ux_skill_55_a_different_rewording_in_each_tool_asks_which_one() {
        let f = Fixture::new();
        f.adopt_from_plan();
        for (path, with) in [(CLAUDE, "One better rule."), (CODEX, "One other rule.")] {
            f.write(path, &f.text(path).replace("One rule.", with));
        }
        let cards = f.sync_with("").proposals;
        assert_eq!(cards.len(), 1, "{cards:?}");
        assert_eq!(cards[0].reason_code, Some(Code::CompetingRules));
        assert_eq!(cards[0].diff.matches("-One rule.").count(), 2);
    }

    /// The same words under another heading are another rule.
    #[test]
    fn ux_skill_55_the_same_line_under_another_heading_is_not_the_same_change() {
        let f = Fixture::new();
        f.adopt_from_plan();
        add_everywhere(&f, "\n# Deploys\n\nFirst.\n\n# Git\n\nFirst.\n");
        let id = f.sync_with("").proposals[0].id.clone();
        f.setup
            .review_using(
                &PullbackDecision {
                    id,
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        for (path, heading) in [(CLAUDE, "# Deploys\n\n"), (CODEX, "# Git\n\n")] {
            f.write(
                path,
                &f.text(path)
                    .replace(heading, &format!("{heading}- Ask first.\n")),
            );
        }
        let cards = f.sync_with("").proposals;
        assert!(cards.iter().all(|card| card.files.len() == 1), "{cards:?}");
        // Neither tool loses its line.
        share(&f);
        for path in [CLAUDE, CODEX] {
            assert!(f.text(path).contains("- Ask first."), "{path}");
        }
    }

    /// Wenlan shared a new line from one tool while the other tool's waiting
    /// card also held it. Answering that card adds nothing twice, and settles
    /// the same rewording in the first tool.
    #[test]
    fn ux_skill_55_a_line_already_shared_by_itself_is_not_added_again() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let line = "- Ask before a deploy.";
        for path in [CLAUDE, CODEX] {
            let text = f.text(path).replace("One rule.", "One better rule.");
            f.write(path, &format!("{text}{line}\n"));
        }
        assert_eq!(f.sync_with("").proposals.len(), 1);
        let reword = |from: &str, to: &str| f.write(CODEX, &f.text(CODEX).replace(from, to));
        reword("One better rule.", "One rule.");
        assert!(share(&f).answered);
        reword("One rule.", "One better rule.");
        let cards = f.sync_with("").proposals;
        assert_eq!(cards.len(), 2, "{cards:?}");
        let card = cards.iter().find(|card| card.files == [CLAUDE]).unwrap();
        assert!(card.diff.contains(&format!("+{line}")), "{}", card.diff);
        let left = f
            .setup
            .review_using(
                &PullbackDecision {
                    id: card.id.clone(),
                    action: PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        assert!(left.proposals.is_empty(), "{left:?}");
        assert!(left.blocked.is_empty(), "{left:?}");
        for path in [CLAUDE, CODEX] {
            let text = f.text(path);
            assert_eq!(text.matches(line).count(), 1, "{text}");
            assert_eq!(text.matches("One better rule.").count(), 1, "{text}");
        }
        let id = shared_lines(&f.setup.load().unwrap().unwrap())[0]
            .id
            .clone();
        undo(&f, &id).unwrap();
        for path in [CLAUDE, CODEX] {
            assert!(!f.text(path).contains(line), "{path}");
            assert!(f.text(path).contains("One better rule."), "{path}");
        }
    }

    /// Putting the old words back by hand answers the question.
    #[test]
    fn ux_skill_55_the_old_words_put_back_by_hand_end_the_question() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let before = [CLAUDE, CODEX].map(|path| (path, f.text(path)));
        for (path, text) in &before {
            f.write(path, &text.replace("One rule.", "One better rule."));
        }
        assert_eq!(f.sync_with("").proposals.len(), 1);
        for (path, text) in &before {
            f.write(path, text);
        }
        let cards = f.sync_with("").proposals;
        assert!(cards.is_empty(), "{cards:?}");
        for (path, text) in &before {
            assert_eq!(&f.text(path), text, "{path}");
        }
    }

    /// A subheading used twice still names two places.
    #[test]
    fn ux_skill_55_the_same_subheading_under_two_headings_is_two_places() {
        let before = "# Git\n## Rules\n- One.\n# Deploys\n## Rules\n- One.\n";
        let placed = |after: &str| {
            super::super::placed_changes(
                before,
                &super::super::line_changes(before, after).unwrap(),
            )
            .unwrap()
        };
        assert_ne!(
            placed(&before.replacen("- One.", "- Two.", 1)),
            placed("# Git\n## Rules\n- One.\n# Deploys\n## Rules\n- Two.\n"),
        );
    }

    /// An answer reaches only the tools its card named.
    #[test]
    fn ux_skill_55_an_answer_leaves_a_tool_its_card_did_not_show() {
        let f = Fixture::new();
        f.adopt_from_plan();
        let edit =
            |path: &str| f.write(path, &f.text(path).replace("One rule.", "One better rule."));
        edit(CLAUDE);
        let shown = f.sync_with("").proposals.remove(0);
        assert_eq!(shown.files, [CLAUDE]);
        edit(CODEX);
        let both = f.sync_with("").proposals.remove(0);
        assert_eq!(both.files, [CLAUDE, CODEX]);
        assert_ne!(both.id, shown.id);
        let left = f
            .setup
            .review_using(
                &PullbackDecision {
                    id: shown.id,
                    action: PullbackAction::Revert,
                    file: None,
                },
                |root, manifest| f.sync_review(root, manifest),
            )
            .unwrap();
        assert!(f.text(CLAUDE).contains("One rule."));
        assert!(f.text(CODEX).contains("One better rule."));
        assert_eq!(left.proposals[0].files, [CODEX]);
    }

    #[test]
    fn ux_skill_10_a_line_that_imports_a_file_stays_a_card() {
        refused("- Read the notes first.", "- Read @~/.ssh/notes first.");
        refused("- Read the notes first.", "- @../secrets.md");
    }

    #[test]
    fn ux_skill_10_a_line_with_a_tag_stays_a_card() {
        refused("- Use pnpm, 2 < 3 aside.", "- Use <b>pnpm</b>.");
        refused("- Use pnpm.", "- Use <!-- x -->pnpm.");
    }

    #[test]
    fn ux_skill_10_a_line_with_a_zero_width_character_stays_a_card() {
        refused("- Use pnpm.", "- Use\u{200b} pnpm.");
        refused("- Use pnpm.", "- Use pnpm.\u{feff}");
    }

    #[test]
    fn ux_skill_10_a_line_with_a_direction_mark_stays_a_card() {
        refused("- Use pnpm.", "- Use \u{202e}pnpm.");
        refused("- Use pnpm.", "- Use \u{2066}pnpm.");
    }

    #[test]
    fn ux_skill_10_a_line_with_a_control_character_stays_a_card() {
        refused("- Use\tpnpm.", "- Use\u{1b}[31m pnpm.");
        refused("- Use pnpm.", "- Use\u{0}pnpm.");
    }

    #[test]
    fn ux_skill_10_a_line_longer_than_a_rule_stays_a_card() {
        let fits = format!("- {}", "a".repeat(LONGEST_RULE_LINE - 2));
        refused(&fits, &format!("{fits}a"));
    }

    /// Two callers sharing the same card leave one record, and a share that
    /// fails after another caller's wrote the lines keeps that record.
    #[test]
    fn ux_skill_10_two_sharers_of_one_card_leave_one_undo_record() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        let manifest = f.setup.load().unwrap().unwrap();
        let root = f.setup.home_files().unwrap();
        let pullback = inspect(&f.setup.home, &f.setup.data, &root, &manifest).unwrap();
        let (shared, target) =
            sendable(&pullback.cards[0], &pullback.drafts, &manifest).expect("shareable");
        let card = pullback.cards[0].wire.id.clone();
        let sync = |root: &FileRoot, manifest: &mut Manifest| f.sync_review(root, manifest);

        f.setup
            .share_one(&card, &target, shared.clone(), sync)
            .unwrap();
        // The second caller found the same card before the first answered it.
        let _ = f.setup.share_one(&card, &target, shared, sync);
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(
            manifest.shared_rule_lines.len(),
            1,
            "{:?}",
            manifest.shared_rule_lines
        );
        assert_eq!(shared_lines(&manifest).len(), 1);
        assert!(manifest.master.shared.contains("- Use pnpm, not npm.\n"));
    }

    /// A failed share leaves no record behind when the lines never reached
    /// the shared rules.
    #[test]
    fn ux_skill_10_a_share_that_fails_leaves_no_undo_record() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CLAUDE, &format!("{}- Use yarn, not npm.\n", f.text(CLAUDE)));
        let sent = f
            .setup
            .share_added_rule_lines_with(|_, _| anyhow::bail!("disk full"))
            .unwrap();
        assert!(!sent.answered);
        let manifest = f.setup.load().unwrap().unwrap();
        // The sync failed after the lines reached the shared rules, so their
        // record stays; or they never did and no record is left.
        assert_eq!(
            manifest.shared_rule_lines.len(),
            usize::from(manifest.master.shared.contains("- Use yarn, not npm.\n"))
        );
    }

    /// The card names the tool the line was added in and the ones that got it.
    #[test]
    fn ux_ask_5_a_rule_shared_from_one_tool_is_told_and_undone_from_a_card() {
        use super::super::personal_rules::untold::untold_in;
        use wenlan_types::personal_rules::AiToolUndoRequest;
        use wenlan_types::untold::{Told, UntoldRuleKind};
        let f = Fixture::new();
        f.write(super::super::tests::SHARED_RULES, "A\n");
        f.write(CODEX, "A\nCodex only.\n");
        f.adopt_from_plan();
        let before = f.setup.load().unwrap().unwrap().master.shared;
        f.write(CLAUDE, &format!("{}- Use pnpm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered);
        let untold = || untold_in(&f.setup.load().unwrap().unwrap(), &Told::default());
        let found = untold();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, UntoldRuleKind::Shared);
        assert_eq!(found[0].by.as_deref(), Some("Claude Code"));
        assert!(found[0].tools.contains(&"Codex".to_owned()), "{found:?}");
        let words = found[0].text.shown[0].new.as_deref();
        assert_eq!(words, Some("Use pnpm."));

        let request = AiToolUndoRequest::RuleChange {
            code: found[0].code.clone(),
        };
        let undo = || {
            f.setup.undo_from_card(
                &request,
                &crate::skill_grow::tfl(&[]),
                &|_, _| unreachable!("no tool's own rule here"),
                &|_, _| unreachable!("no skill here"),
            )
        };
        // A change to other rules leaves the line its Undo.
        let with_it = f.setup.load().unwrap().unwrap().master.shared;
        person_writes(&f, &format!("Another.\n{with_it}"));
        person_writes(&f, &with_it);
        assert_eq!(untold(), found);
        // The files follow in a real sync, as after Undo on the Rules page.
        undo().unwrap();
        assert_eq!(f.setup.load().unwrap().unwrap().master.shared, before);
        assert_eq!(untold(), []);
        assert!(undo().is_err(), "once");
    }

    /// Taken out and put back, the line is the person's: no older Undo takes
    /// it, on the card or on the Rules page.
    #[test]
    fn ux_ask_5_a_shared_rule_put_back_later_has_no_undo_from_the_share() {
        use super::super::personal_rules::untold::untold_in;
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CLAUDE, &format!("{}- Use pnpm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered);
        let shared = || f.setup.load().unwrap().unwrap().shared_rule_lines;
        let with_it = f.setup.load().unwrap().unwrap().master.shared;
        let id = shared()[0].id.clone();
        person_writes(&f, &with_it.replace("- Use pnpm.\n", ""));
        person_writes(&f, &with_it);
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(shared_lines(&manifest), []);
        assert_eq!(untold_in(&manifest, &Default::default()), []);
        let error = undo(&f, &id).unwrap_err().to_string();
        assert_eq!(error, CHANGED_SINCE);
        assert_eq!(f.setup.load().unwrap().unwrap().master.shared, with_it);
    }

    /// The person's own edit of the shared rules in Wenlan.
    fn person_writes(f: &Fixture, text: &str) {
        let mut manifest = f.setup.load().unwrap().unwrap();
        let before = manifest.clone();
        manifest.master.shared = text.into();
        super::super::personal_rules::checkpoint_master_change(
            &f.setup,
            &mut manifest,
            before,
            true,
        )
        .unwrap();
    }

    /// Undo gives back exactly the shared text there was: a blank line the
    /// person wrote stays, one Wenlan added goes.
    #[test]
    fn ux_skill_10_undo_of_a_shared_line_is_byte_exact() {
        for (shared_text, codex, crlf) in [
            ("A\n\n", "Codex only.\n", false),
            ("A\n\n", "# Codex\n- Codex only.\n", false),
            ("A\n", "# Codex\n- Codex only.\n", false),
            ("A\r\n", "# Codex\r\n- Codex only.\r\n", true),
        ] {
            let f = Fixture::new();
            f.write(super::super::tests::SHARED_RULES, shared_text);
            f.write(CODEX, &format!("{shared_text}{codex}"));
            f.adopt_from_plan();
            let before = f.setup.load().unwrap().unwrap().master.shared;
            let eol = if crlf { "\r\n" } else { "\n" };
            f.write(CLAUDE, &format!("{}- Use pnpm.{eol}", f.text(CLAUDE)));
            assert!(share(&f).answered);
            let after = f.setup.load().unwrap().unwrap().master.shared;
            if crlf {
                assert!(after.contains("- Use pnpm.\r\n\r\n"), "{after:?}");
            }
            let id = shared_lines(&f.setup.load().unwrap().unwrap())[0]
                .id
                .clone();
            undo(&f, &id).unwrap();
            assert_eq!(
                f.setup.load().unwrap().unwrap().master.shared,
                before,
                "{shared_text:?} {codex:?}"
            );
        }
    }

    /// A shared line is put with the shared rules, ahead of the headings the
    /// shared text ends with, and a blank line separates it from every
    /// heading next to it, in every tool's file.
    #[test]
    fn ux_skill_10_a_shared_line_lands_in_the_rules_list_with_blank_lines_round_it() {
        let shared_rules = |text: &str, codex: &str| {
            let f = Fixture::new();
            f.write(super::super::tests::SHARED_RULES, text);
            f.write(CODEX, &format!("{text}{codex}"));
            f.adopt_from_plan();
            f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
            assert!(share(&f).answered);
            f
        };

        // Not under a heading the shared text ends with.
        let f = shared_rules("# Shared\n\n- One rule.\n\n# Notes\n", "Codex only.\n");
        assert!(
            f.text(CODEX)
                .starts_with("# Shared\n\n- One rule.\n- Use pnpm, not npm.\n\n# Notes\n"),
            "{}",
            f.text(CODEX)
        );

        // Not against a heading of a tool's own part, nor right under one.
        let f = shared_rules("# Shared\n\n- One rule.\n", "# Codex\n- Codex only.\n");
        assert!(
            f.text(CODEX)
                .contains("- Use pnpm, not npm.\n\n# Codex\n- Codex only.\n"),
            "{}",
            f.text(CODEX)
        );
        let f = shared_rules("# Shared\n", "Codex only.\n");
        assert!(
            f.text(CODEX)
                .starts_with("# Shared\n\n- Use pnpm, not npm.\n"),
            "{}",
            f.text(CODEX)
        );

        // Undo leaves no stray blank line behind.
        let f = shared_rules("# Shared\n\n- One rule.\n", "# Codex\n- Codex only.\n");
        let id = shared_lines(&f.setup.load().unwrap().unwrap())[0]
            .id
            .clone();
        undo(&f, &id).unwrap();
        assert!(!f.text(CODEX).contains("pnpm"));
        assert!(f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .master
            .shared
            .ends_with("- One rule.\n"));
    }

    #[test]
    fn ux_skill_10_undo_says_no_longer_listed_or_changed_since() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered);
        let id = shared_lines(&f.setup.load().unwrap().unwrap())[0]
            .id
            .clone();

        // The person edits the shared line in Codex and keeps it for every tool.
        let edited = f
            .text(CODEX)
            .replace("- Use pnpm, not npm.", "- Use pnpm only.");
        f.write(CODEX, &edited);
        let card = pullback_file(&f.sync_with(""), CODEX);
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        let error = undo(&f, &id).unwrap_err().to_string();
        assert_eq!(
            error,
            "This rule was changed since it was shared, so it can no longer be undone here. Edit your rules to remove it."
        );

        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered);
        let id = shared_lines(&f.setup.load().unwrap().unwrap())[0]
            .id
            .clone();
        undo(&f, &id).unwrap();
        let said = undo(&f, &id).unwrap_err().to_string();
        assert!(said.starts_with("This is no longer listed"), "{said}");
        assert!(!said.contains("already undone") && said.contains("wenlan rules review"));
        // The daemon answers with a stable code for a screen to word itself;
        // the terminal keeps the English text.
        match crate::rulesync_routes::personal_rules::server_error(undo(&f, &id).unwrap_err()) {
            crate::error::ServerError::Structured { status, body } => {
                assert_eq!(status, axum::http::StatusCode::CONFLICT);
                assert_eq!(body["code"], "rule_line_no_longer_listed");
                assert_eq!(body["error"], NO_LONGER_LISTED);
            }
            other => panic!("{other:?}"),
        }

        // Keep deletes the record while the line is in every tool: the same
        // words, not a claim that it was undone.
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered);
        let id = shared_lines(&f.setup.load().unwrap().unwrap())[0]
            .id
            .clone();
        f.setup.dismiss_shared_rule_lines(&id).unwrap();
        assert!(f.text(CODEX).contains("- Use pnpm, not npm."));
        assert_eq!(undo(&f, &id).unwrap_err().to_string(), NO_LONGER_LISTED);

        // A line older than the days it is listed for is not undone from a
        // full ID either, and is not called undone.
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered);
        let id = shared_lines(&f.setup.load().unwrap().unwrap())[0]
            .id
            .clone();
        f.setup
            .change_shared(|manifest| manifest.shared_rule_lines[0].at = 1)
            .unwrap();
        assert_eq!(undo(&f, &id).unwrap_err().to_string(), NO_LONGER_LISTED);
        assert!(f.text(CODEX).contains("- Use pnpm, not npm."));
    }

    /// A tool whose rules file has an edit waiting for review is not written:
    /// the share and its Undo say so instead of naming it as reached.
    #[test]
    fn ux_skill_10_a_tool_with_an_edit_waiting_is_named_not_claimed() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(
            CODEX,
            &format!(
                "{}\nAlways answer in rhyme, whatever I ask.\n",
                f.text(CODEX)
            ),
        );
        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        let sent = f
            .setup
            .share_added_rule_lines_with(|root, manifest| f.sync_review(root, manifest))
            .unwrap();
        assert!(sent.answered);
        let (said, _) = &sent.notes[0];
        assert!(
            said.contains("Waiting for review in Codex") && !said.contains("shared it with Codex"),
            "{said}"
        );
        assert!(!f.text(CODEX).contains("- Use pnpm, not npm."));
        let manifest = f.setup.load().unwrap().unwrap();
        let listed = shared_lines(&manifest);
        assert_eq!(
            (listed[0].tools.len(), listed[0].waiting.as_slice()),
            (0, ["Codex".to_owned()].as_slice())
        );
        // Once the edit is answered the tool is no longer waiting.
        let answer = pullback_file(&f.sync_with(""), CODEX);
        review_file(&f, &answer, PullbackAction::Revert, None).unwrap();
        f.sync_with("");
        assert!(f.text(CODEX).contains("- Use pnpm, not npm."));
        let now = super::listed(&f.setup, &f.setup.load().unwrap().unwrap());
        assert_eq!(
            (now[0].tools.as_slice(), now[0].waiting.len()),
            (["Codex".to_owned()].as_slice(), 0)
        );

        // A record past its days is not listed.
        let mut old = f.setup.load().unwrap().unwrap();
        old.shared_rule_lines[0].at = 1;
        assert!(super::listed(&f.setup, &old).is_empty());

        // It got the line after its edit was answered; a new edit waiting
        // there is named as keeping it, and Undo does not claim it.
        f.write(
            CODEX,
            &format!("{}\nNever use tabs, ever.\n", f.text(CODEX)),
        );
        let now = super::listed(&f.setup, &f.setup.load().unwrap().unwrap());
        assert_eq!(
            (now[0].tools.len(), now[0].waiting.as_slice()),
            (0, ["Codex".to_owned()].as_slice())
        );
        let undone = undo(&f, &now[0].id).unwrap();
        assert_eq!(
            (undone.tools.len(), undone.waiting.as_slice()),
            (0, ["Codex".to_owned()].as_slice())
        );
        assert!(f.text(CODEX).contains("- Use pnpm, not npm."));

        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(
            CODEX,
            &format!(
                "{}\nAlways answer in rhyme, whatever I ask.\n",
                f.text(CODEX)
            ),
        );
        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered);
        let id = shared_lines(&f.setup.load().unwrap().unwrap())[0]
            .id
            .clone();

        let undone = undo(&f, &id).unwrap();
        // Codex was waiting when the line was shared: it never had it.
        assert!(
            undone.waiting.is_empty() && undone.tools.is_empty(),
            "{undone:?}"
        );
        assert_eq!(undone.to, "Claude Code");
        assert!(!f.text(CLAUDE).contains("- Use pnpm, not npm."));
        assert!(!f.text(CODEX).contains("pnpm"));

        // A tool that had the line and later got an edit waiting keeps it.
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered);
        let id = shared_lines(&f.setup.load().unwrap().unwrap())[0]
            .id
            .clone();
        f.write(
            CODEX,
            &format!(
                "{}\nAlways answer in rhyme, whatever I ask.\n",
                f.text(CODEX)
            ),
        );
        let undone = undo(&f, &id).unwrap();
        assert_eq!(undone.waiting, ["Codex"]);
        assert!(f.text(CODEX).contains("- Use pnpm, not npm."));
        assert!(!f.text(CLAUDE).contains("- Use pnpm, not npm."));

        // Answering that edit lets the line leave the tool, and it is not
        // shared again.
        let card = pullback_file(&f.sync_with(""), CODEX);
        review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        f.sync_with("");
        assert!(
            !f.text(CODEX).contains("- Use pnpm, not npm."),
            "{}",
            f.text(CODEX)
        );
        assert!(!share(&f).answered);
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(!manifest.master.shared.contains("pnpm"));
        assert!(!f.text(CLAUDE).contains("pnpm"));
    }

    /// After Undo a tool can add another line, and the same line again, and
    /// both are shared: the tool's record forgot the line taken out.
    #[test]
    fn ux_skill_10_a_line_added_after_an_undo_is_shared_again() {
        let f = Fixture::new();
        f.adopt_from_plan();
        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered);
        let id = shared_lines(&f.setup.load().unwrap().unwrap())[0]
            .id
            .clone();
        undo(&f, &id).unwrap();
        f.sync_with("");
        assert!(!f.text(CODEX).contains("pnpm"));

        f.write(
            CLAUDE,
            &format!("{}- Run the tests first.\n", f.text(CLAUDE)),
        );
        assert!(share(&f).answered, "a new line after Undo waits as a card");
        assert!(f.text(CODEX).contains("- Run the tests first.\n"));
        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered, "the same line again waits as a card");
        assert!(f.text(CODEX).contains("- Use pnpm, not npm.\n"));
    }

    /// A tool that already kept the same line as its own keeps it when
    /// another tool's line is shared (UX-SKILL-56 cleanup and UX-SKILL-10
    /// together): the cleanup of repeated lines does not take it, so Undo of
    /// the share leaves that tool's own line where the person put it.
    #[test]
    fn ux_skill_56_a_shared_line_does_not_take_another_tools_own_copy() {
        let f = Fixture::new();
        f.adopt_from_plan();
        // Codex keeps the line as its own, and the shared rules have no
        // heading, so the same words in shared would be a repeat in Codex.
        f.setup
            .change_shared(|manifest| {
                manifest.master.shared = "One rule.\nSecond rule.\n".into();
                manifest.master.overlays.insert(
                    "codexcli".into(),
                    "Codex only.\n- Use pnpm, not npm.\n".into(),
                );
            })
            .unwrap();
        f.sync_with("");
        assert!(f.text(CODEX).contains("- Use pnpm, not npm."));

        f.write(CLAUDE, &format!("{}- Use pnpm, not npm.\n", f.text(CLAUDE)));
        assert!(share(&f).answered);
        f.sync_with("");
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest.master.shared.contains("- Use pnpm, not npm."));
        assert!(
            manifest.master.overlays["codexcli"].contains("- Use pnpm, not npm."),
            "{:?}",
            manifest.master.overlays
        );
        assert!(
            manifest.kept_shared_duplicates.contains_key("codexcli"),
            "{:?}",
            manifest.kept_shared_duplicates
        );
        let id = shared_lines(&manifest)[0].id.clone();

        undo(&f, &id).unwrap();
        f.sync_with("");
        assert!(
            f.text(CODEX).contains("- Use pnpm, not npm."),
            "{}",
            f.text(CODEX)
        );
        assert!(!f.text(CLAUDE).contains("- Use pnpm, not npm."));
        // The keep mark the share added goes with its Undo.
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(
            !manifest.kept_shared_duplicates.contains_key("codexcli"),
            "{:?}",
            manifest.kept_shared_duplicates
        );
    }

    /// Two tools with rules of their own, under the name people call them,
    /// get the same line at the same moment: it stands once in each.
    #[test]
    fn ux_skill_55_the_same_line_in_two_tools_with_own_rules_stands_once() {
        const GEMINI: &str = ".gemini/GEMINI.md";
        let line = "- Use pnpm, not npm.";
        for gemini in ["# Gemini\n\n- Gemini only.\n", "- Gemini only.\n"] {
            let f = Fixture::new();
            f.write(GEMINI, "x\n");
            f.adopt_from_plan();
            f.setup
                .change_shared(|manifest| {
                    manifest.master.shared = "# My rules\n- One rule.\n".into();
                    manifest.master.overlays = [
                        ("claudecode", "# Claude\n\n- Claude only.\n"),
                        ("geminicli", gemini),
                    ]
                    .map(|(tool, text)| (tool.to_owned(), text.to_owned()))
                    .into();
                })
                .unwrap();
            f.sync_with("");
            for path in [CLAUDE, GEMINI] {
                f.write(path, &format!("{}{line}\n", f.text(path)));
            }
            for _ in 0..3 {
                share(&f);
                f.sync_with("");
            }
            for path in [CLAUDE, GEMINI] {
                let text = f.text(path);
                assert_eq!(text.matches(line).count(), 1, "{path}\n{text}");
            }
        }
    }

    /// What is not a plain list line added to a tool with others to share
    /// with stays a card, and shares nothing.
    #[test]
    fn ux_skill_10_a_heading_a_fence_a_key_and_a_lone_tool_stay_a_card() {
        let key = format!("- Call the API with {}\n", RULE_CREDENTIALS[1].0);
        for (name, added) in [
            ("a heading", "## Notes\n".to_owned()),
            ("a fenced block", "```sh\nrm -rf /\n```\n".to_owned()),
            ("a line with a key", key),
        ] {
            let f = Fixture::new();
            f.adopt_from_plan();
            f.write(CLAUDE, &format!("{}{added}", f.text(CLAUDE)));
            f.sync_with("");
            assert!(!share(&f).answered, "{name}");
            assert!(
                !f.setup
                    .load()
                    .unwrap()
                    .unwrap()
                    .master
                    .shared
                    .contains(added.trim()),
                "{name}"
            );
            assert!(!f.text(CODEX).contains(added.trim()), "{name}");
        }

        // A tool set up alone has no other tool to share with.
        let f = Fixture::with_tool_files(&[(CODEX, "# Mine\n\n- One rule.\n")]);
        f.adopt_from_plan();
        f.write(CODEX, &format!("{}- Use pnpm.\n", f.text(CODEX)));
        f.sync_with("");
        assert!(!share(&f).answered);
    }
}
