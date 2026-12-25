// SPDX-License-Identifier: Apache-2.0
//! Keep edits to shared instructions separate from the local rule master.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::rulesync_apply::{FileRoot, Snapshot};
use crate::rulesync_shared_answers::{self, Answer, Answers, Waiting};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wenlan_core::rulesync_personal::{fingerprint, line_changes, write_named_root_rule};
use wenlan_core::rulesync_team::{self, TeamRuleLayer};
use wenlan_core::skill_grow::tool_file_text;

const START: &str = "<!-- WENLAN SHARED RULES ";
const END: &str = "<!-- END WENLAN SHARED RULES -->";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Block<'a> {
    pub(crate) revision: &'a str,
    pub(crate) body: &'a str,
    header: &'a str,
    footer: &'a str,
    range: std::ops::Range<usize>,
}

impl Block<'_> {
    /// Where the block is in the text it was read from, markers included.
    pub(crate) fn range(&self) -> std::ops::Range<usize> {
        self.range.clone()
    }
}

pub(crate) fn key(layer: &TeamRuleLayer) -> Result<String> {
    fingerprint(&layer.id)
}

/// The key of a team layer's block of locked rules in a checkout
/// (UX-RULE-SHARE-9): another block than the layer's own.
pub(crate) fn locked_key(layer: &TeamRuleLayer) -> Result<String> {
    fingerprint(&format!("{}#locked", layer.id))
}

/// What a checkout gets of one team layer: its open rules (the layer with
/// only those; `None` when the team locked every rule on it), then its
/// locked ones (`None` when it locked none).
pub(crate) fn checkout_parts(layer: &TeamRuleLayer) -> (Option<TeamRuleLayer>, Option<String>) {
    let (open, locked) = rulesync_team::split_locked(&layer.markdown, &layer.locked);
    if locked.trim().is_empty() {
        return (Some(layer.clone()), None);
    }
    let open = (!rulesync_team::rule_groups(&open).is_empty()).then(|| TeamRuleLayer {
        markdown: open,
        ..layer.clone()
    });
    (open, Some(locked))
}

/// Every block a checkout gets of `layers`, by key, with the layer it
/// comes from: each layer's open block, then its locked one. The locked
/// keys are in the second set: their edits are never offered to the team,
/// the approved text is put back.
pub(crate) fn checkout_keys(
    layers: &[TeamRuleLayer],
) -> Result<(BTreeMap<String, &TeamRuleLayer>, BTreeSet<String>)> {
    let mut keys = BTreeMap::new();
    let mut locked = BTreeSet::new();
    for layer in layers {
        let (open, held) = checkout_parts(layer);
        if open.is_some() {
            keys.insert(key(layer)?, layer);
        }
        if held.is_some() {
            let locked_key = locked_key(layer)?;
            keys.insert(locked_key.clone(), layer);
            locked.insert(locked_key);
        }
    }
    Ok((keys, locked))
}

/// The keys of the locked blocks any of `layers` may have in a checkout,
/// locked now or before.
pub(crate) fn locked_keys(layers: &[TeamRuleLayer]) -> Result<BTreeSet<String>> {
    layers.iter().map(locked_key).collect()
}

/// A checkout's team sections for `layers`: each layer's open rules in
/// order, then every layer's locked rules, last, so they are read last and
/// say they win (UX-SKILL-9, UX-RULE-SHARE-9).
pub(crate) fn checkout_text(prefix: &str, layers: &[TeamRuleLayer]) -> Result<String> {
    let mut open = String::new();
    let mut locked = String::new();
    for layer in layers {
        let (open_layer, held) = checkout_parts(layer);
        if let Some(open_layer) = open_layer {
            open.push_str(&format_layer(prefix, &open_layer)?);
        }
        if let Some(held) = held {
            locked.push_str(&format_locked_layer(prefix, layer, &held)?);
        }
    }
    Ok(open + &locked)
}

/// Stages each layer's open rules under `input` and its locked rules under
/// `locked_input`, a root the renderer reads after it.
pub(crate) fn stage(
    input: &Path,
    locked_input: &Path,
    prefix: &str,
    layers: &[TeamRuleLayer],
) -> Result<bool> {
    let name = prefix.to_ascii_lowercase();
    let mut any_locked = false;
    for layer in layers {
        let (open, held) = checkout_parts(layer);
        if let Some(open) = open {
            write_named_root_rule(
                input,
                &format!("{name}-{}", key(layer)?),
                &format_layer(prefix, &open)?,
            )?;
        }
        if let Some(held) = held {
            any_locked = true;
            write_named_root_rule(
                locked_input,
                &format!("{name}-locked-{}", locked_key(layer)?),
                &format_locked_layer(prefix, layer, &held)?,
            )?;
        }
    }
    Ok(any_locked)
}

/// A layer's locked rules (`locked`, whole groups of its page) as their
/// own block of a checkout's rules, written after every other block and
/// saying they win (UX-SKILL-9, UX-RULE-SHARE-9).
pub(crate) fn format_locked_layer(
    prefix: &str,
    layer: &TeamRuleLayer,
    locked: &str,
) -> Result<String> {
    let key = locked_key(layer)?;
    let (name, date, _) = layer_text(layer, &layer.synced_at);
    Ok(format!(
        "{START}{key} {} -->\n## {prefix} rules for {name}{end}\n\nLast synced {date}. {name} locked these for safety or permissions. {wins}\n\n{body}\n{END}\n",
        layer.revision,
        end = wenlan_core::rulesync_team_part::LOCKED_HEADING_END,
        wins = wenlan_core::rulesync_team_part::TEAM_RULES_LOCKED_WIN_HERE,
        body = display_body(locked),
    ))
}

/// `after` with the blocks under `keys` put back as `before` has them: an
/// edited one is replaced, a removed one comes back where it stood (before
/// the next block of `before` that `after` still has, else after the last
/// block), one `before` lacks is taken out. Other text is left as it is.
/// Errors when either text's markers cannot be read, or a removed block has
/// no block of `after` to stand by.
pub(crate) fn restore_blocks(before: &str, after: &str, keys: &BTreeSet<String>) -> Result<String> {
    let old = blocks(before)?;
    let new = blocks(after)?;
    let mut ranges: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for (key, block) in &new {
        if !keys.contains(*key) {
            continue;
        }
        let replacement = old
            .get(key)
            .map(|old| before[old.range.clone()].to_owned())
            .unwrap_or_default();
        if after[block.range.clone()] != replacement {
            ranges.push((block.range.clone(), replacement));
        }
    }
    let mut in_order: Vec<_> = old.iter().collect();
    in_order.sort_by_key(|(_, block)| block.range.start);
    for (index, (key, block)) in in_order.iter().enumerate() {
        if !keys.contains(**key) || new.contains_key(**key) {
            continue;
        }
        let at = match in_order[index + 1..]
            .iter()
            .find_map(|(next, _)| new.get(**next))
        {
            Some(next) => next.range.start,
            None => new
                .values()
                .map(|block| block.range.end)
                .max()
                .context("no team rules section is left to put the locked rules by")?,
        };
        ranges.push((at..at, before[block.range.clone()].to_owned()));
    }
    // From the end. At one place a replaced block goes first, then the
    // blocks put back before it, last first, so they keep their order.
    let mut ranges: Vec<_> = ranges.into_iter().enumerate().collect();
    ranges.sort_by_key(|(index, (range, _))| {
        (
            std::cmp::Reverse(range.start),
            range.is_empty(),
            std::cmp::Reverse(*index),
        )
    });
    let mut out = after.to_owned();
    for (_, (range, text)) in ranges {
        out.replace_range(range, &text);
    }
    Ok(out)
}

/// One team layer as its section of a checkout's rules, written after the
/// person's own rules and saying that those win (UX-SKILL-9).
pub(crate) fn format_layer(prefix: &str, layer: &TeamRuleLayer) -> Result<String> {
    let key = key(layer)?;
    let (name, date, body) = layer_text(layer, &layer.synced_at);
    Ok(format!(
        "{START}{key} {} -->\n## {prefix} rules for {name}\n\nLast synced {date}. {wins}\n\n{body}\n{END}\n",
        layer.revision,
        wins = wenlan_core::rulesync_team_part::TEAM_RULES_LOSE_TO_OWN,
    ))
}

/// A layer's name, the day of `date`, and its rules as plain text for a
/// tool file.
fn layer_text(layer: &TeamRuleLayer, date: &str) -> (String, String, String) {
    (
        tool_file_text(&layer.name),
        tool_file_text(date.get(..10).unwrap_or(date)),
        display_body(&layer.markdown),
    )
}

/// One team's Everywhere rules as its section of the team part of the
/// person's own tool rule files (UX-RULE-SHARE-3): the same text as
/// [`format_layer`], without the checkout's markers (the home files'
/// cleanup takes any such block out as an old team block), and with its
/// own sentence that says the person's own rules above win.
pub(crate) fn format_everywhere_layer(layer: &TeamRuleLayer) -> String {
    let approved = layer.approved_at.as_deref().unwrap_or(&layer.synced_at);
    let (name, date, body) = layer_text(layer, approved);
    wenlan_core::rulesync_team_part::team_section(&name, &date, &body)
}

/// The team part of the person's tool rule files: each team's Everywhere
/// rules this computer received and keeps on, by team name. `None` when
/// there are none, or they cannot be read (logged; the part is then left
/// out until they can).
///
/// The groups a team locked are not in its section: they come after every
/// team's section, one section of locked rules per team that says they win
/// (UX-RULE-SHARE-9), also for a team switched off here.
pub(crate) fn team_part_at(settings: &Path) -> Option<String> {
    let read = wenlan_core::shared_space::everywhere_layers(settings).and_then(|open| {
        wenlan_core::shared_space::locked_everywhere_layers(settings).map(|locked| (open, locked))
    });
    let (layers, locked) = match read {
        Ok(read) => read,
        Err(error) => {
            tracing::warn!(%error, "[team rules] received team rules could not be read");
            return None;
        }
    };
    let mut part: String = layers
        .iter()
        .filter_map(|layer| {
            let (open, _) = rulesync_team::split_locked(&layer.markdown, &layer.locked);
            if rulesync_team::rule_groups(&open).is_empty() {
                return None;
            }
            let layer = TeamRuleLayer {
                markdown: open,
                ..layer.clone()
            };
            Some(format_everywhere_layer(&layer))
        })
        .collect();
    for layer in &locked {
        if !part.is_empty() {
            part.push('\n');
        }
        part.push_str(&format_locked_everywhere_layer(layer));
    }
    (!part.is_empty()).then_some(part)
}

/// One team's locked Everywhere rules (the layer holds only those) as their
/// section of the team part, after every team's open section.
pub(crate) fn format_locked_everywhere_layer(layer: &TeamRuleLayer) -> String {
    let approved = layer.approved_at.as_deref().unwrap_or(&layer.synced_at);
    let (name, date, body) = layer_text(layer, approved);
    wenlan_core::rulesync_team_part::locked_section(&name, &date, &body)
}

/// [`team_part_at`] for this computer, off the async workers.
pub(crate) async fn team_part_now() -> Option<String> {
    tokio::task::spawn_blocking(|| team_part_at(&wenlan_core::shared_space::settings_path()))
        .await
        .ok()
        .flatten()
}

fn display_body(markdown: &str) -> String {
    markdown
        .lines()
        .map(tool_file_text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Apply a change to the exact approved revision. Keep source wording and
/// formatting on every line that only changed during renderer escaping.
///
/// A layer with locked rules shows only its open rules in the edited block:
/// the change is made to those lines of the page, and the locked groups
/// stay where they are on it, unchanged (UX-RULE-SHARE-9).
pub(crate) fn proposed_markdown(layer: &TeamRuleLayer, change: &Block<'_>) -> Result<String> {
    ensure!(
        layer.revision == change.revision,
        "this shared rule edit needs the current approved revision"
    );
    let spans = rulesync_team::locked_spans(&layer.markdown, &layer.locked);
    let mut at = 0;
    let mut source = Vec::new();
    let mut shown = Vec::new();
    for line in layer.markdown.split_inclusive('\n') {
        let locked = spans.iter().any(|span| span.contains(&at));
        at += line.len();
        if !locked {
            shown.push(source.len());
        }
        source.push(format!(
            "{}\n",
            line.strip_suffix('\n')
                .unwrap_or(line)
                .trim_end_matches('\r')
        ));
    }
    if source.is_empty() {
        source.push("\n".into());
        shown.push(0);
    }
    let open: String = shown.iter().map(|index| source[*index].as_str()).collect();
    let displayed = format!("{}\n", display_body(&open));
    for edit in line_changes(&displayed, change.body)?.into_iter().rev() {
        // Where the edit starts on the page: the shown line it starts at, or
        // just after the last shown line.
        let place = |index: usize| {
            shown
                .get(index)
                .copied()
                .unwrap_or_else(|| shown.last().map_or(source.len(), |last| last + 1))
        };
        let removed: Vec<usize> = (edit.start..edit.start + edit.removed.len())
            .filter_map(|index| shown.get(index).copied())
            .collect();
        // Lines only added go right after the shown line before them (at the
        // top, before everything), never into a locked group that follows,
        // so they stay with the open rules.
        let insert_at = match (removed.is_empty(), edit.start) {
            (true, 0) => 0,
            (true, start) => shown
                .get(start - 1)
                .map_or_else(|| place(start), |before| before + 1),
            (false, start) => place(start),
        };
        for index in removed.iter().rev() {
            source.remove(*index);
        }
        source.splice(insert_at..insert_at, edit.added);
    }
    let proposed = source.concat();
    // The team's locked rules stay as they are: an edit that would change,
    // move into or repeat one is not offered (UX-RULE-SHARE-9).
    if !layer.locked.is_empty() {
        let before = rulesync_team::locks_in_force(&layer.markdown, &layer.locked);
        let after = rulesync_team::locks_in_force(&proposed, &layer.locked);
        ensure!(
            before.len() == after.len()
                && rulesync_team::split_locked(&proposed, &layer.locked).1
                    == rulesync_team::split_locked(&layer.markdown, &layer.locked).1,
            LOCKED_EDIT_REFUSED
        );
    }
    Ok(proposed)
}

/// Why an edit to a checkout's team rules was not offered: it would change
/// the team's locked rules.
pub(crate) const LOCKED_EDIT_REFUSED: &str = "This edit would change rules the team locked, so it was not sent. Put the file back as Wenlan wrote it; to change a locked rule, offer the change with `wenlan team rules offer`.";

/// Why a waiting edit could not be carried onto the team's new rules: the
/// team locked rules it changes after it was made.
pub(crate) const LOCKED_AFTER_EDIT: &str = "The team locked rules after you made this edit, and the edit would change them, so it can't be sent. Discard it with `wenlan rules shared-edits`, then make your change to the team's other rules again.";

/// Why an edit to a checkout's team rules was not offered: the team changed
/// which of them are locked after Wenlan wrote the file.
pub(crate) const LOCKS_CHANGED_SINCE_WRITTEN: &str = "The team changed which of these rules are locked after Wenlan wrote this file, so this edit was not sent. Copy your change, put the file back as Wenlan wrote it so the next sync can write the current rules, then make the change again.";

/// The headings and line count of a block's body: what changes when the
/// team locks or unlocks a group, and not when the renderer escapes a line.
fn layout(body: &str) -> (usize, Vec<&str>) {
    (
        body.lines().count(),
        body.lines()
            .filter(|line| line.trim_start().starts_with('#'))
            .map(str::trim)
            .collect(),
    )
}

/// Refuses edits to a layer's open block made on the file as Wenlan wrote
/// it before the team changed which of the layer's rules are locked: the
/// edit cannot be told apart from the moved groups (UX-RULE-SHARE-9). An
/// edit on an older revision is left to the rebase, which merges it onto
/// the current text.
pub(crate) fn ensure_locks_unchanged(
    before: &str,
    edits: &[(&str, Block<'_>)],
    layers: &BTreeMap<String, &TeamRuleLayer>,
) -> Result<()> {
    let old = blocks(before)?;
    for (changed, _) in edits {
        let Some(layer) = layers.get(*changed) else {
            continue;
        };
        if *changed != key(layer)? {
            continue;
        }
        let Some(delivered) = old.get(changed) else {
            continue;
        };
        if delivered.revision != layer.revision {
            continue;
        }
        let shown = checkout_parts(layer)
            .0
            .map(|open| format!("{}\n", display_body(&open.markdown)))
            .unwrap_or_default();
        ensure!(
            layout(delivered.body) == layout(&shown),
            LOCKS_CHANGED_SINCE_WRITTEN
        );
    }
    Ok(())
}

/// Every key a checkout may hold for `layers`, open or locked, whether or
/// not the layer has locked rules now: a block under one of them is not
/// revoked, only laid out again by the next write.
pub(crate) fn accessible_keys<'a>(
    layers: impl IntoIterator<Item = &'a TeamRuleLayer>,
) -> Result<BTreeSet<String>> {
    let mut keys = BTreeSet::new();
    for layer in layers {
        keys.insert(key(layer)?);
        keys.insert(locked_key(layer)?);
    }
    Ok(keys)
}

fn hex(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn blocks(text: &str) -> Result<BTreeMap<&str, Block<'_>>> {
    let mut result = BTreeMap::new();
    let mut lines = text.split_inclusive('\n').scan(0, |position, line| {
        let start = *position;
        *position += line.len();
        Some((start, line, *position))
    });
    while let Some((begin, line, _)) = lines.next() {
        let line = line.trim_end_matches(['\n', '\r']);
        ensure!(line != END, "unmatched shared rules end marker");
        let Some(start) = line.strip_prefix(START) else {
            continue;
        };
        let (key, revision) = start
            .strip_suffix(" -->")
            .and_then(|line| line.split_once(' '))
            .filter(|(key, revision)| hex(key) && hex(revision))
            .context("invalid shared rules marker")?;
        let mut metadata = lines.by_ref().take(4);
        for expected in ["## ", "\n", "Last synced ", "\n"] {
            ensure!(
                metadata
                    .next()
                    .is_some_and(|(_, line, _)| line.starts_with(expected)
                        || (expected == "\n" && line == "\r\n")),
                "invalid shared rules heading"
            );
        }
        let mut body_start = None;
        let mut end = None;
        for (position, body_line, next) in lines.by_ref() {
            let body_line = body_line.trim_end_matches(['\n', '\r']);
            ensure!(!body_line.starts_with(START), "nested shared rules markers");
            if body_line == END {
                end = Some((position, next));
                break;
            }
            body_start.get_or_insert(position);
        }
        let (body_end, end) = end.context("missing shared rules end marker")?;
        let body_start = body_start.unwrap_or(body_end);
        let body = &text[body_start..body_end];
        ensure!(
            result
                .insert(
                    key,
                    Block {
                        revision,
                        body,
                        header: &text[begin..body_start],
                        footer: &text[body_end..end],
                        range: begin..end
                    }
                )
                .is_none(),
            "duplicate shared rules markers"
        );
    }
    Ok(result)
}

/// Collect only new lines whose origin inside a revoked section is unambiguous.
pub(crate) fn revoked_additions(
    before: &str,
    delivered: &str,
    after: &str,
    accessible: &BTreeSet<String>,
) -> Result<String> {
    let old = blocks(before)?;
    let delivered = blocks(delivered)?;
    let current = blocks(after)?;
    let mut additions = String::new();
    for (key, new) in current
        .iter()
        .filter(|(key, _)| !accessible.contains(**key))
    {
        if delivered.get(key).is_some_and(|block| {
            block.header == new.header && block.body == new.body && block.footer == new.footer
        }) {
            continue;
        }
        let old = old
            .get(key)
            .or_else(|| delivered.get(key))
            .context("revoked shared section has no matching delivery")?;
        ensure!(
            old.header == new.header && old.footer == new.footer,
            "revoked shared section markers or heading changed"
        );
        for change in line_changes(old.body, new.body)? {
            ensure!(
                change.removed.is_empty(),
                "revoked shared section has changes that cannot be separated safely"
            );
            for line in change.added {
                additions.push_str(&line);
            }
        }
    }
    Ok(additions)
}

pub(crate) fn only_personal(text: &str) -> Result<String> {
    let markers = blocks(text)?;
    Ok(without(text, markers.into_values()))
}

/// Remove personal lines that repeat a shared rule, without changing bytes in
/// Wenlan-managed blocks. Rule identity ignores whitespace and a leading
/// Markdown bullet so imported tool files do not repeat the same instruction
/// with different formatting.
pub(crate) fn remove_repeated_shared_lines(
    text: &str,
    shared: &str,
    owner: &RepeatOwner,
    kept: &BTreeSet<String>,
) -> Result<String> {
    let mut output = String::with_capacity(text.len());
    for (line, repeat) in shared_repeats(text, shared, owner)? {
        if repeat.is_none_or(|key| kept.contains(&key)) {
            output.push_str(line);
        }
    }
    Ok(output)
}

/// Each line of `text`, with its occurrence key when it repeats a shared
/// rule under the same heading path and could be removed on its own. This is
/// the one rule both the cleanup and the record of kept duplicates use, so a
/// line is protected exactly when the cleanup would otherwise remove it.
/// Whose rules a text is, for a word-for-word copy of a shared rule: such a
/// copy is a repeat at the top level, under the tool's own heading ("# Codex"),
/// or when the tool shared that very line itself. Under another heading the
/// heading may change what the line means ("# Git push / - Ask first."), so
/// there only the heading-aware rule applies.
#[derive(Debug, Clone, Default)]
pub(crate) struct RepeatOwner {
    /// The tool's own heading names, lowercased.
    headings: BTreeSet<String>,
    /// The lines the tool shared itself, trailing spaces aside.
    own_shared: BTreeSet<String>,
}

impl RepeatOwner {
    /// The tool `target` (Wenlan's tool id): its id, its display name and the
    /// name people shorten it to ("# Gemini" for Gemini CLI) are its own
    /// headings.
    pub(crate) fn tool(target: &str) -> Self {
        let mut headings = BTreeSet::from([target.to_lowercase()]);
        if let Some(personal) = wenlan_core::rulesync_personal::personal_target(target) {
            let name = personal.tool.display_name().to_lowercase();
            if let Some((short, "cli" | "code" | "ide")) = name.rsplit_once(' ') {
                headings.insert(short.to_owned());
                headings.insert(short.trim_start_matches("github ").to_owned());
            }
            headings.insert(name);
        }
        Self {
            headings,
            own_shared: BTreeSet::new(),
        }
    }

    /// With the lines this tool shared itself.
    pub(crate) fn with_own_shared<'a>(mut self, lines: impl IntoIterator<Item = &'a str>) -> Self {
        self.own_shared
            .extend(lines.into_iter().map(|line| line.trim_end().to_owned()));
        self
    }

    fn any_heading(&self, section: &[(usize, String)], line: &str) -> bool {
        section.is_empty()
            || section
                .last()
                .is_some_and(|(_, heading)| self.headings.contains(heading))
            || self.own_shared.contains(line)
    }
}

fn shared_repeats<'a>(
    text: &'a str,
    shared: &str,
    owner: &RepeatOwner,
) -> Result<Vec<(&'a str, Option<String>)>> {
    let scoped_shared = scoped_shared_rule_lines(shared);
    let top_level = top_level_shared_rule_lines(shared);
    let exact = exact_shared_rule_lines(shared);
    if top_level.is_empty() && scoped_shared.is_empty() && exact.is_empty() {
        return Ok(text
            .split_inclusive('\n')
            .map(|line| (line, None))
            .collect());
    }
    let blocks = blocks(text)?;
    let ranges: Vec<_> = blocks.values().map(|block| block.range.clone()).collect();
    let eligible = standalone_rule_lines(text);
    let mut occurrences = BTreeMap::<String, usize>::new();
    let mut section = Vec::new();
    let mut start = 0;
    let mut lines = Vec::new();
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let end = start + line.len();
        let managed = ranges
            .iter()
            .any(|range| range.start < end && start < range.end);
        if !managed && eligible[index] {
            if let Some(heading) = rule_heading(line) {
                update_rule_heading(&mut section, heading);
            }
        }
        let (key, bullet) = rule_line(line);
        let raw = line.trim_end_matches(['\r', '\n']).to_owned();
        let ordinal = occurrences.entry(raw.clone()).or_default();
        *ordinal += 1;
        let shared_bullet = if section.is_empty() {
            top_level.get(&key)
        } else {
            scoped_shared.get(&(section.clone(), key.clone()))
        };
        // The same words written another way (a bullet, spacing) repeat a
        // shared rule only under the same headings. The very same line also
        // repeats it at the top level, under the tool's own heading, or when
        // the tool shared it itself: the tool already reads that line in its
        // shared rules. Under another heading it may mean something else.
        let matches = shared_bullet.is_some_and(|shared_bullet| bullet || *shared_bullet)
            || rule_heading(&raw).is_none()
                && exact.contains(raw.trim_end())
                && owner.any_heading(&section, raw.trim_end());
        let repeat =
            (!managed && eligible[index] && matches).then(|| rule_line_digest(&raw, *ordinal));
        lines.push((line, repeat));
        start = end;
    }
    Ok(lines)
}

fn rule_heading(line: &str) -> Option<(usize, String)> {
    let line = line.trim();
    let body = line.trim_start_matches('#');
    (body.len() < line.len() && body.starts_with(char::is_whitespace))
        .then(|| (line.len() - body.len(), body.trim().to_lowercase()))
}

fn update_rule_heading(section: &mut Vec<(usize, String)>, heading: (usize, String)) {
    while section.last().is_some_and(|(level, _)| *level >= heading.0) {
        section.pop();
    }
    section.push(heading);
}

/// Whether `line` is, byte for byte, one of the shared rule lines: a copy
/// a tool's own rules never need.
pub(crate) fn is_exact_shared_rule_line(shared: &str, line: &str) -> bool {
    exact_shared_rule_lines(shared).contains(line.trim_end())
}

/// The shared rule lines, byte for byte (trailing spaces aside): each
/// standalone list item.
fn exact_shared_rule_lines(text: &str) -> BTreeSet<String> {
    let eligible = standalone_rule_lines(text);
    text.lines()
        .enumerate()
        .filter(|(index, line)| {
            // A list item with words, as a rule is matched elsewhere: not
            // prose, a rule of dashes or a setext underline.
            eligible[*index]
                && rule_heading(line).is_none()
                && rule_line(line).1
                && line.chars().any(char::is_alphanumeric)
        })
        .map(|(_, line)| line.trim_end().to_owned())
        .collect()
}

fn scoped_shared_rule_lines(text: &str) -> BTreeMap<(Vec<(usize, String)>, String), bool> {
    let eligible = standalone_rule_lines(text);
    let mut section = Vec::new();
    let mut rules = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        if !eligible[index] {
            continue;
        }
        if let Some(heading) = rule_heading(line) {
            update_rule_heading(&mut section, heading);
            continue;
        }
        if !section.is_empty() {
            let (key, bullet) = rule_line(line);
            if !key.is_empty() && !key.starts_with('#') {
                rules
                    .entry((section.clone(), key))
                    .and_modify(|seen: &mut bool| *seen |= bullet)
                    .or_insert(bullet);
            }
        }
    }
    rules
}

/// The occurrence keys of the lines `remove_repeated_shared_lines` would
/// remove from `text`: the same heading-aware rule, so keeping these keys
/// keeps exactly those lines. A text Wenlan cannot read as rules has none.
pub(crate) fn repeated_shared_rule_keys(
    text: &str,
    shared: &str,
    owner: &RepeatOwner,
) -> BTreeSet<String> {
    shared_repeats(text, shared, owner)
        .map(|lines| lines.into_iter().filter_map(|(_, key)| key).collect())
        .unwrap_or_default()
}

/// The key of the `ordinal`-th occurrence of `line` in a text, as
/// `repeated_shared_rule_keys` and the kept set name it.
pub(crate) fn shared_line_key(line: &str, ordinal: usize) -> String {
    rule_line_digest(line.trim_end_matches(['\r', '\n']), ordinal)
}

fn rule_line_digest(raw: &str, ordinal: usize) -> String {
    hex::encode(Sha256::digest(format!("{raw}\0{ordinal}").as_bytes()))
}

/// A restored duplicate remains protected until that exact occurrence leaves
/// the person's own text. Editing another line does not revoke their Undo.
pub(crate) fn retain_kept_shared_duplicate_keys(kept: &mut BTreeSet<String>, text: &str) {
    let mut occurrences = BTreeMap::<String, usize>::new();
    let present: BTreeSet<_> = text
        .split_inclusive('\n')
        .map(|line| {
            let raw = line.trim_end_matches(['\r', '\n']).to_owned();
            let ordinal = occurrences.entry(raw.clone()).or_default();
            *ordinal += 1;
            rule_line_digest(&raw, *ordinal)
        })
        .collect();
    kept.retain(|key| present.contains(key));
}

// Only single, top-level lines can be removed without changing a larger
// Markdown item or code block. Keep the original bytes for every other line.
pub(crate) fn standalone_rule_lines(text: &str) -> Vec<bool> {
    let lines: Vec<_> = text.lines().collect();
    let mut fence: Option<(char, usize)> = None;
    let mut eligible = Vec::with_capacity(lines.len());
    for (index, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        let marker = line.chars().next().filter(|c| matches!(c, '`' | '~'));
        let count = marker.map_or(0, |c| line.chars().take_while(|ch| *ch == c).count());
        if let Some((open, length)) = fence {
            if marker == Some(open) && count >= length && line[count..].trim().is_empty() {
                fence = None;
            }
            eligible.push(false);
            continue;
        }
        if count >= 3 {
            fence = marker.map(|c| (c, count));
            eligible.push(false);
            continue;
        }
        let indented = raw.starts_with(char::is_whitespace);
        let continuation = lines.get(index + 1).is_some_and(|next| {
            let next = next.trim_end();
            if next.is_empty() {
                return false;
            }
            let underline = next.trim();
            if (underline.len() >= 3 && underline.chars().all(|c| c == '-'))
                || (!underline.is_empty() && underline.chars().all(|c| c == '='))
            {
                return true;
            }
            if next.starts_with(char::is_whitespace) {
                return true;
            }
            // Markdown permits a bullet's paragraph to continue without indentation.
            let (next_key, next_bullet) = rule_line(next);
            rule_line(raw).1
                && !next_bullet
                && !next_key
                    .chars()
                    .next()
                    .is_some_and(|c| matches!(c, '#' | '>' | '|' | '`' | '~'))
        });
        let later_indented = lines[index + 1..]
            .iter()
            .find(|next| !next.trim().is_empty())
            .is_some_and(|next| next.starts_with(char::is_whitespace));
        eligible.push(!indented && !continuation && !later_indented);
    }
    eligible
}

/// The standalone rule lines of `text`, each with its line index.
fn markdown_rule_lines_at(text: &str) -> Vec<(usize, String, bool)> {
    let eligible = standalone_rule_lines(text);
    text.lines()
        .enumerate()
        .filter_map(|(index, raw)| {
            let line = raw.trim();
            if !eligible[index]
                || line.is_empty()
                || line.starts_with('#')
                || line.starts_with('>')
                || line.starts_with('|')
                || line == "---"
                || line == "***"
                || line == "___"
            {
                return None;
            }
            let (key, bullet) = rule_line(raw);
            (!key.is_empty() && !key.starts_with('#')).then_some((index, key, bullet))
        })
        .collect()
}

/// Shared rule lines that sit under no heading. A local line with no heading
/// repeats only these: the same words under a heading are another rule.
fn top_level_shared_rule_lines(text: &str) -> BTreeMap<String, bool> {
    let eligible = standalone_rule_lines(text);
    let first_heading = text
        .lines()
        .enumerate()
        .position(|(index, line)| eligible[index] && rule_heading(line).is_some())
        .unwrap_or(usize::MAX);
    let mut rules = BTreeMap::new();
    for (_, key, bullet) in markdown_rule_lines_at(text)
        .into_iter()
        .filter(|(index, _, _)| *index < first_heading)
    {
        rules
            .entry(key)
            .and_modify(|seen_bullet: &mut bool| *seen_bullet |= bullet)
            .or_insert(bullet);
    }
    rules
}

fn rule_line(line: &str) -> (String, bool) {
    let line = line.trim();
    let (line, bullet) = line
        .char_indices()
        .next()
        .filter(|(_, bullet)| matches!(*bullet, '-' | '*' | '+' | '•'))
        .and_then(|(index, bullet)| {
            let rest = &line[index + bullet.len_utf8()..];
            rest.chars()
                .next()
                .filter(|character| character.is_whitespace())
                .map(|_| (rest.trim_start(), true))
        })
        .unwrap_or((line, false));
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let numbered = digits > 0
        && line
            .as_bytes()
            .get(digits)
            .is_some_and(|byte| matches!(byte, b'.' | b')'))
        && line[digits + 1..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace);
    let line = if numbered {
        line[digits + 1..].trim_start()
    } else {
        line
    };
    (
        line.split_whitespace().collect::<Vec<_>>().join(" "),
        bullet || numbered,
    )
}

pub(crate) fn remove_inaccessible(text: &str, authorized: &BTreeSet<String>) -> Result<String> {
    let markers = blocks(text)?;
    Ok(without(
        text,
        markers
            .into_iter()
            .filter_map(|(key, block)| (!authorized.contains(key)).then_some(block)),
    ))
}

fn without<'a>(text: &str, blocks: impl Iterator<Item = Block<'a>>) -> String {
    let mut ranges = blocks.map(|block| block.range).collect::<Vec<_>>();
    ranges.sort_by_key(|range| range.start);
    let mut output = String::new();
    let mut start = 0;
    for range in ranges {
        output.push_str(&text[start..range.start]);
        start = range.end;
    }
    output.push_str(&text[start..]);
    output
}

pub(crate) fn replace_block_body(text: &str, key: &str, body: &str) -> Result<String> {
    let blocks = blocks(text)?;
    let block = blocks.get(key).context("shared rule section is missing")?;
    let start = block.range.start + block.header.len();
    let end = block.range.end - block.footer.len();
    Ok(format!("{}{}{}", &text[..start], body, &text[end..]))
}

pub(crate) fn edits<'a>(before: &'a str, after: &'a str) -> Result<Vec<(&'a str, Block<'a>)>> {
    let before = blocks(before)?;
    let after = blocks(after)?;
    ensure!(
        before.keys().eq(after.keys()),
        "shared rule markers changed"
    );
    let mut edits = Vec::new();
    for (key, new) in after {
        let old = &before[key];
        if old.revision != new.revision {
            bail!("a shared rules revision marker changed");
        }
        ensure!(
            old.header == new.header && old.footer == new.footer,
            "a shared rules heading or marker changed"
        );
        if old.body != new.body {
            edits.push((key, new));
        }
    }
    Ok(edits)
}

/// The local file's exact edits and their IDs in the Space's proposal history.
/// The approved delivery stays the baseline until the proposal is decided.
pub(crate) type ProposalReceipts = BTreeMap<String, ProposalReceipt>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProposalReceipt {
    edit: String,
    pub(crate) proposal: String,
}

pub(crate) enum SharedReview {
    NeedsConfirm,
    Pending,
    Decided { rejected: bool },
}

fn recorded_path(
    data: &Path,
    home: &Path,
    file: &str,
) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let relative = Path::new(file);
    if relative
        .components()
        .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return None;
    }
    if relative.starts_with("checkouts")
        && relative
            .components()
            .nth(2)
            .is_some_and(|part| part.as_os_str() == "local")
    {
        return crate::rulesync_checkout::local_recorded_path(data, relative);
    }
    let root = if relative.starts_with("checkouts") {
        data
    } else {
        home
    };
    Some((root.to_path_buf(), relative.to_path_buf()))
}

pub(crate) fn waiting_in_file(
    waiting: &Waiting,
    file: &str,
    _settings: &Path,
    data: &Path,
    home: &Path,
) -> bool {
    let Some((root_path, relative)) = recorded_path(data, home, file) else {
        return false;
    };
    let Ok(root) = FileRoot::open(&root_path) else {
        return false;
    };
    let Ok(Snapshot::File { bytes, .. }) = root.read(&relative, false) else {
        return false;
    };
    let Ok(source) = std::str::from_utf8(&bytes) else {
        return false;
    };
    let codex_rules;
    let source = if relative == Path::new(".codex/config.toml")
        && Path::new(file).ends_with(Path::new("local").join(".codex/config.toml"))
    {
        let Ok(parsed) = toml::from_str::<toml::Value>(source) else {
            return false;
        };
        let Some(value) = parsed
            .get("developer_instructions")
            .and_then(toml::Value::as_str)
        else {
            return false;
        };
        codex_rules = value.to_owned();
        codex_rules.as_str()
    } else {
        source
    };
    let source = source.replace("\r\n", "\n");
    let Ok(blocks) = blocks(&source) else {
        return false;
    };
    let Ok(key) = fingerprint(&waiting.layer_id) else {
        return false;
    };
    let Some(block) = blocks.get(key.as_str()) else {
        return false;
    };
    block.revision == waiting.revision
        && match &waiting.shown {
            Some(shown) => block.body == shown,
            None => block.body == format!("{}\n", display_body(&waiting.markdown)),
        }
}

pub(crate) fn refresh_answers(settings: &Path, data: &Path, home: &Path) -> Result<Answers> {
    let mut answers = rulesync_shared_answers::read(data)?;
    if !answers.sent_edits.is_empty() {
        let layers: Vec<_> = rulesync_team::load_layers(settings)?
            .into_iter()
            .chain(rulesync_team::load_project_layers(settings)?)
            .collect();
        let sent: Vec<_> = answers.sent_edits.keys().cloned().collect();
        for id in sent {
            let record = &answers.sent_edits[&id];
            let layer = layers.iter().find(|layer| layer.id == record.edit.layer_id);
            let decided =
                layer.is_some_and(|layer| layer.proposal_decisions.contains_key(&record.proposal));
            let queued = record.proposal_path.try_exists()?;
            if decided || layer.is_none() || !queued {
                if !decided && queued {
                    rulesync_team::retire_queued_proposal_at(
                        &record.proposal_path,
                        &record.edit.revision,
                        &record.proposal,
                    )?;
                }
                answers.sent_edits.remove(&id);
            }
        }
    }
    answers.waiting.retain(|_, waiting| {
        (waiting.files.len() == 1 && waiting.files[0].starts_with("preference:"))
            || waiting
                .files
                .iter()
                .any(|file| waiting_in_file(waiting, file, settings, data, home))
    });
    let settled: Vec<_> = answers
        .answered_edits
        .iter()
        .filter(|(id, record)| {
            let live: Vec<_> = record
                .edit
                .files
                .iter()
                .filter(|file| waiting_in_file(&record.edit, file, settings, data, home))
                .collect();
            live.is_empty()
                || (matches!(answers.answers.get(*id), Some(Answer::Send { .. }))
                    && live.iter().all(|file| record.received.contains(file)))
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in settled {
        answers.answered_edits.remove(&id);
        answers.answers.remove(&id);
    }
    if data.exists() {
        rulesync_shared_answers::save(data, &answers)?;
    }
    Ok(answers)
}

pub(crate) fn review_edits(
    _settings: &Path,
    accessible: &BTreeMap<String, &TeamRuleLayer>,
    edits: Vec<(&str, Block<'_>)>,
    receipts: &mut ProposalReceipts,
    file: &Path,
    data: &Path,
    home: &Path,
) -> Result<SharedReview> {
    let mut answers = refresh_answers(_settings, data, home)?;
    receipts.retain(|key, receipt| {
        edits.iter().any(|(changed, _)| *changed == key)
            && (answers
                .sent_edits
                .values()
                .any(|sent| sent.proposal == receipt.proposal)
                || accessible
                    .get(key)
                    .is_some_and(|layer| layer.proposal_decisions.contains_key(&receipt.proposal)))
    });
    let mut pending = false;
    let mut rejected = false;
    let mut needs_confirm = false;
    for (key, change) in edits {
        let layer = accessible
            .get(key)
            .context("This shared layer is no longer accessible.")?;
        let id = fingerprint(&(&layer.id, change.revision, change.body))?;
        let edit = fingerprint(&(change.revision, change.body))?;
        if let Some(receipt) = receipts.get(key) {
            let decision = layer.proposal_decisions.get(&receipt.proposal);
            if receipt.edit == edit {
                pending |= decision.is_none();
                rejected |= decision == Some(&false);
                continue;
            }
            ensure!(decision.is_some(), "This section changed again while its proposal is open. Your latest edit is still in the file.");
        }
        let proposal = match answers.answers.get(&id) {
            Some(Answer::Send { proposal }) => proposal.clone(),
            Some(Answer::Decline) => {
                rejected = true;
                continue;
            }
            None => {
                if change.revision != layer.revision {
                    ensure!(
                        answers.waiting.contains_key(&id),
                        "this shared rule edit needs the current approved revision"
                    );
                    needs_confirm = true;
                    continue;
                }
                let markdown = proposed_markdown(layer, &change)?;
                let path = file.display().to_string();
                let shown = shown_in_file(layer, change.body);
                let waiting = answers.waiting.entry(id).or_insert_with(|| Waiting {
                    layer_id: layer.id.clone(),
                    layer_name: layer.name.clone(),
                    revision: change.revision.to_owned(),
                    markdown,
                    shown,
                    files: Vec::new(),
                    first_seen: chrono::Utc::now().to_rfc3339(),
                });
                if !waiting.files.contains(&path) {
                    waiting.files.push(path);
                }
                needs_confirm = true;
                continue;
            }
        };
        let decision = layer.proposal_decisions.get(&proposal);
        pending |= decision.is_none();
        rejected |= decision == Some(&false);
        receipts.insert(key.to_owned(), ProposalReceipt { edit, proposal });
        if let Some(record) = answers.answered_edits.get_mut(&id) {
            let path = file.display().to_string();
            if !record.received.contains(&path) {
                record.received.push(path);
            }
        }
    }
    let settled: Vec<_> = answers
        .answered_edits
        .iter()
        .filter(|(id, record)| {
            matches!(answers.answers.get(*id), Some(Answer::Send { .. }))
                && record
                    .edit
                    .files
                    .iter()
                    .filter(|file| waiting_in_file(&record.edit, file, _settings, data, home))
                    .all(|file| record.received.contains(file))
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in settled {
        answers.answered_edits.remove(&id);
        answers.answers.remove(&id);
    }
    rulesync_shared_answers::save(data, &answers)?;
    Ok(if needs_confirm {
        SharedReview::NeedsConfirm
    } else if pending {
        SharedReview::Pending
    } else {
        SharedReview::Decided { rejected }
    })
}

/// What a waiting edit to `layer` looks like in the file: `body`, kept
/// only when the file shows part of the page (the team locked some of its
/// rules), since the whole page then no longer matches the file.
pub(crate) fn shown_in_file(layer: &TeamRuleLayer, body: &str) -> Option<String> {
    (!rulesync_team::locked_spans(&layer.markdown, &layer.locked).is_empty())
        .then(|| body.to_owned())
}

/// Says that Wenlan put the team's locked rules in a checkout file back.
/// Nothing is left to do, so it is a note, not a blocked item.
pub(crate) fn report_locked_put_back(
    result: &mut wenlan_types::rulesync::RulesSyncReport,
    note: &str,
) {
    if !result.message.contains(note) {
        result.message.push('\n');
        result.message.push_str(note);
    }
}

pub(crate) fn report_rejection(result: &mut wenlan_types::rulesync::RulesSyncReport) {
    use wenlan_types::rulesync::RulesSetupCode;
    let notice = RulesSetupCode::SharedRuleRejected.into();
    if !result.notice_codes.contains(&notice) {
        result
            .message
            .push_str("\nA shared rule edit was rejected. Wenlan restored the approved rules.");
        result.notice_codes.push(notice);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use wenlan_core::{rulesync_team, shared_space, team};
    use wenlan_types::team::{TeamAccess, TeamSpaceAccess};

    pub(crate) const PROJECT: &str = "B1 test project";
    pub(crate) const REMOTE: &str = "https://github.com/fixture/rules-test.git";
    pub(crate) const APPROVED: &str = "Use the approved checklist.\n";

    #[test]
    fn ux_skill_56_repeated_shared_rule_key_strips_any_bullet_spacing() {
        assert_eq!(rule_line("*   One   rule.  \n"), ("One rule.".into(), true));
        assert_eq!(
            remove_repeated_shared_lines(
                "*   One   rule.  \n\nKeep this local.\n",
                "One rule.\n# Shared\n\nAnother rule.\n",
                &RepeatOwner::default(),
                &BTreeSet::new(),
            )
            .unwrap(),
            "\nKeep this local.\n"
        );
    }

    #[test]
    fn ux_skill_56_cleanup_preserves_nested_bullets() {
        let personal = "- Parent\n  - One rule.\n";
        assert_eq!(
            remove_repeated_shared_lines(
                personal,
                "- One rule.\n",
                &RepeatOwner::default(),
                &BTreeSet::new()
            )
            .unwrap(),
            personal
        );
    }

    #[test]
    fn ux_skill_56_cleanup_preserves_wrapped_bullets() {
        for personal in [
            "- One rule.\n  with an important continuation.\n",
            "- One rule.\nwith an important continuation.\n",
            "- One rule.\n\n  with an important continuation.\n",
        ] {
            assert_eq!(
                remove_repeated_shared_lines(
                    personal,
                    "- One rule.\n",
                    &RepeatOwner::default(),
                    &BTreeSet::new()
                )
                .unwrap(),
                personal
            );
        }
    }

    #[test]
    fn ux_skill_56_cleanup_preserves_fenced_lines() {
        let personal = "```text\n- One rule.\n```\n";
        assert_eq!(
            remove_repeated_shared_lines(
                personal,
                "- One rule.\n",
                &RepeatOwner::default(),
                &BTreeSet::new()
            )
            .unwrap(),
            personal
        );
    }

    #[test]
    fn ux_skill_56_cleanup_preserves_setext_headings() {
        for underline in ["---", "==="] {
            let personal = format!("One rule.\n{underline}\n");
            assert_eq!(
                remove_repeated_shared_lines(
                    &personal,
                    "- One rule.\n",
                    &RepeatOwner::default(),
                    &BTreeSet::new()
                )
                .unwrap(),
                personal
            );
        }
    }

    /// The very same line repeats a shared rule at the top level, under the
    /// tool's own heading, or when the tool shared it itself. Under another
    /// heading the heading may change what it means, so it stays; the same
    /// words written another way repeat it only under the same headings.
    #[test]
    fn ux_skill_56_the_same_line_under_another_heading_stays_unless_it_is_the_tools_own() {
        let none = RepeatOwner::default();
        let codex = RepeatOwner::tool("codexcli");
        let shared = "# Deploy\n- Ask first.\n";
        let git_push = "# Git push\n- Ask first.\n";
        for owner in [&none, &codex] {
            assert_eq!(
                remove_repeated_shared_lines(git_push, shared, owner, &BTreeSet::new()).unwrap(),
                git_push
            );
        }
        let planted = "# Codex\n- Codex only.\n- Ask first.\n";
        assert_eq!(
            remove_repeated_shared_lines(planted, shared, &codex, &BTreeSet::new()).unwrap(),
            "# Codex\n- Codex only.\n"
        );
        assert_eq!(
            remove_repeated_shared_lines(planted, shared, &none, &BTreeSet::new()).unwrap(),
            planted
        );
        // A line this tool shared itself is its copy under any heading.
        let own = RepeatOwner::tool("codexcli").with_own_shared(["- Ask first."]);
        assert_eq!(
            remove_repeated_shared_lines(git_push, shared, &own, &BTreeSet::new()).unwrap(),
            "# Git push\n"
        );
        let reworded = "# Codex\n*   Ask first.\n";
        assert_eq!(
            remove_repeated_shared_lines(reworded, shared, &codex, &BTreeSet::new()).unwrap(),
            reworded
        );
        let same = "# Deploy\n*   Ask first.\n";
        assert_eq!(
            remove_repeated_shared_lines(same, shared, &none, &BTreeSet::new()).unwrap(),
            "# Deploy\n"
        );
    }

    #[test]
    fn ux_skill_56_a_reworded_line_with_no_heading_is_not_a_repeat_of_one_under_a_heading() {
        let shared = "# Deploy\n- Run the checklist.\n";
        let local = "* Run the checklist.\n";
        assert_eq!(
            remove_repeated_shared_lines(local, shared, &RepeatOwner::default(), &BTreeSet::new())
                .unwrap(),
            local
        );
        assert_eq!(
            remove_repeated_shared_lines(
                "- Run the checklist.\n",
                shared,
                &RepeatOwner::default(),
                &BTreeSet::new()
            )
            .unwrap(),
            ""
        );
        let top = "- Run the checklist.\n# Deploy\n- Ship it.\n";
        assert_eq!(
            remove_repeated_shared_lines(local, top, &RepeatOwner::default(), &BTreeSet::new())
                .unwrap(),
            ""
        );
        let under_heading = "# Review\n* Run the checklist.\n";
        assert_eq!(
            remove_repeated_shared_lines(
                under_heading,
                "- Run the checklist.\n",
                &RepeatOwner::default(),
                &BTreeSet::new()
            )
            .unwrap(),
            under_heading
        );
    }

    #[test]
    fn ux_skill_56_a_reworded_line_under_the_same_child_heading_of_another_parent_stays_local() {
        let shared = "# Deploy\n## Production\n- Run the checklist.\n";
        let local = "# Review\n## Production\n* Run the checklist.\n";
        assert_eq!(
            remove_repeated_shared_lines(local, shared, &RepeatOwner::default(), &BTreeSet::new())
                .unwrap(),
            local
        );
    }

    #[test]
    fn ux_skill_56_cleanup_preserves_a_setext_underline_even_when_shared_repeats_it() {
        for underline in ["----", "===="] {
            let personal = format!("One rule.\n{underline}\n");
            assert_eq!(
                remove_repeated_shared_lines(
                    &personal,
                    &personal,
                    &RepeatOwner::default(),
                    &BTreeSet::new()
                )
                .unwrap(),
                personal
            );
        }
    }

    #[test]
    fn ux_skill_56_cleanup_does_not_match_partial_shared_items() {
        let personal = "- One rule.\n";
        for shared in [
            "- Parent\n  - One rule.\n",
            "- One rule.\n  with a continuation.\n",
            "```\n- One rule.\n```\n",
        ] {
            assert_eq!(
                remove_repeated_shared_lines(
                    personal,
                    shared,
                    &RepeatOwner::default(),
                    &BTreeSet::new()
                )
                .unwrap(),
                personal
            );
        }
    }

    /// The kept set and the cleanup read lines the same way: every recorded
    /// key keeps a line the cleanup would otherwise remove, and a line the
    /// cleanup leaves (reworded under another heading, or fenced) is not
    /// recorded.
    #[test]
    fn ux_skill_56_kept_keys_follow_the_same_rule_as_cleanup() {
        let shared = "# Build\n\n- Run the checks.\n";
        let overlay = "# Build\n\n- Run the checks.\n\n# Deploy\n\n* Run the checks.\n\n- Run the checks.\n\n# Codex\n\n- Run the checks.\n\n```\n- Run the checks.\n```\n";
        let codex = RepeatOwner::tool("codexcli");
        let kept = repeated_shared_rule_keys(overlay, shared, &codex);
        assert_eq!(kept.len(), 2, "{kept:?}");
        let cleaned =
            remove_repeated_shared_lines(overlay, shared, &codex, &BTreeSet::new()).unwrap();
        assert_eq!(
            cleaned,
            "# Build\n\n\n# Deploy\n\n* Run the checks.\n\n- Run the checks.\n\n# Codex\n\n\n```\n- Run the checks.\n```\n"
        );
        assert_eq!(
            remove_repeated_shared_lines(overlay, shared, &codex, &kept).unwrap(),
            overlay
        );
        // A reworded top-level line does not repeat a shared rule under a heading.
        assert!(
            repeated_shared_rule_keys("* Run the checks.\n", shared, &RepeatOwner::default())
                .is_empty()
        );
    }

    #[test]
    fn ux_skill_56_cleanup_protects_only_the_imported_occurrence() {
        let shared = "- One rule.\n";
        let imported = "* One rule.\n";
        let protected = repeated_shared_rule_keys(imported, shared, &RepeatOwner::default());
        let overlay = "* One rule.\n- One rule.\n";
        assert_eq!(
            remove_repeated_shared_lines(overlay, shared, &RepeatOwner::default(), &protected)
                .unwrap(),
            imported
        );
    }

    pub(crate) fn hosted_fixture(data: &Path) -> (std::path::PathBuf, team::Member, team::Member) {
        let settings = data.join("shared-spaces.json");
        let team_path = data.join(team::TEAM_FILE);
        let (owner, _) = team::owner_key(&team_path, "Owner").unwrap();
        std::fs::write(data.join("repo-wiki.json"), serde_json::to_vec(&serde_json::json!({
            "bindings": [{"space": PROJECT, "repo_root": data.join("repo"), "folder": "wiki", "remote_url": REMOTE}]
        })).unwrap()).unwrap();
        team::set_everyone(&team_path, rulesync_team::SPACE, Some(TeamAccess::Read)).unwrap();
        for name in [rulesync_team::SPACE, PROJECT] {
            let scope = shared_space::Scope::Space(name.into());
            let folder = team::new_hosted_folder(&settings);
            shared_space::join_at(&settings, &scope, &folder, "Owner").unwrap();
            shared_space::update_share(&settings, &scope, |share| share.hosted = true).unwrap();
            shared_space::ensure_space_file(
                &folder,
                &scope,
                name,
                &shared_space::SpaceMember {
                    id: owner.id.clone(),
                    name: owner.name.clone(),
                },
            )
            .unwrap();
            let proposal = rulesync_team::update_hosted_rules(&settings, name, APPROVED).unwrap();
            rulesync_team::decide_local_space_proposal(&settings, name, &proposal, true).unwrap();
        }
        let (writer, _) = team::add_member(
            &team_path,
            "Writer",
            &[rulesync_team::SPACE, PROJECT].map(|space| TeamSpaceAccess {
                space: space.into(),
                access: TeamAccess::Write,
                id: None,
            }),
        )
        .unwrap();
        // Members offer; the owner or an admin decides. This writer decides
        // in the checkout tests, so the owner made them an admin.
        let writer = team::set_admin(&team_path, &writer.id, true).unwrap();
        (settings, owner, writer)
    }

    pub(crate) fn render_fixture_section(layer: &TeamRuleLayer) -> String {
        let stage_dir = tempfile::tempdir().unwrap();
        let label = if layer.project.is_some() {
            "Project"
        } else {
            "Team"
        };
        stage(
            stage_dir.path(),
            &stage_dir.path().join("locked"),
            label,
            std::slice::from_ref(layer),
        )
        .unwrap();
        let path = stage_dir.path().join("rules").join(format!(
            "{}-{}.md",
            label.to_ascii_lowercase(),
            key(layer).unwrap()
        ));
        let section = std::fs::read_to_string(path)
            .unwrap()
            .strip_prefix("---\nroot: true\n---\n")
            .unwrap()
            .to_owned();
        if layer.project.is_some() {
            return section;
        }
        // Only an older release wrote a team-wide block like this: with the
        // sentence it wrote then.
        section.replace(
            wenlan_core::rulesync_team_part::TEAM_RULES_LOSE_TO_OWN,
            wenlan_core::rulesync_personal::RULE_PRECEDENCE,
        )
    }

    /// A member's own rule wins over a team's section in a checkout, as it
    /// does over the team-wide part of their own tool files.
    #[test]
    fn rulesync_shared_section_says_the_members_own_rules_win() {
        let scratch = tempfile::tempdir().unwrap();
        let (settings, _, _) = hosted_fixture(scratch.path());
        let project = rulesync_team::load_project_layers(&settings).unwrap();
        assert!(!project.is_empty());
        for layer in project {
            let section = render_fixture_section(&layer);
            let heading = section.lines().nth(3).unwrap();
            assert!(
                heading.starts_with("Last synced ")
                    && heading.ends_with(
                        ". My own rules win when they disagree with these. When two of my \
                         team's rules disagree, follow the later one."
                    ),
                "{section}"
            );
            for older in [
                wenlan_core::rulesync_personal::RULE_PRECEDENCE,
                wenlan_core::rulesync_personal::LEGACY_RULE_PRECEDENCE,
            ] {
                assert!(!section.contains(older), "{section}");
            }
        }
    }

    fn locked_layer(markdown: &str, headings: &[&str]) -> TeamRuleLayer {
        TeamRuleLayer {
            id: "layer".into(),
            name: "Fixture team".into(),
            markdown: markdown.into(),
            revision: "b".repeat(64),
            synced_at: "2026-12-11T00:00:00Z".into(),
            project: None,
            skills: Vec::new(),
            proposal_decisions: BTreeMap::new(),
            approved_at: None,
            locked: headings
                .iter()
                .map(|heading| wenlan_types::team::TeamRuleLock {
                    heading: (*heading).into(),
                    reason: wenlan_types::team::TeamLockReason::Safety,
                    by: None,
                    at: "2026-12-11T00:00:00Z".into(),
                })
                .collect(),
        }
    }

    /// UX-RULE-SHARE-9: an edit to the open rules lands on the open side of
    /// the page; one that would change, or was made before, a lock is not
    /// offered.
    #[test]
    fn ux_rule_share_9_open_edits_never_reach_the_locked_rules() {
        let page = "## A\n- one\n## L\n- locked\n## B\n- two\n";
        let layer = locked_layer(page, &["L"]);
        let shown = |text: &str| checkout_text("Team", &[locked_layer(text, &["L"])]).unwrap();
        let text = shown(page);
        let open_key = key(&layer).unwrap();
        // A line added at the end of group A stays in A.
        let after = text.replacen("- one\n", "- one\n- extra\n", 1);
        let found = blocks(&after).unwrap();
        assert_eq!(
            proposed_markdown(&layer, &found[open_key.as_str()]).unwrap(),
            "## A\n- one\n- extra\n## L\n- locked\n## B\n- two\n"
        );
        // A line added at the top of a page that starts with a locked group
        // goes before it.
        let first = locked_layer("## L\n- locked\n## A\n- one\n", &["L"]);
        let top = checkout_text("Team", std::slice::from_ref(&first)).unwrap();
        let after = top.replacen("## A\n", "Read these first.\n## A\n", 1);
        let found = blocks(&after).unwrap();
        assert_eq!(
            proposed_markdown(&first, &found[open_key.as_str()]).unwrap(),
            "Read these first.\n## L\n- locked\n## A\n- one\n"
        );
        // Taking group B's heading out would put "- two" under the locked
        // heading: refused.
        let after = text.replacen("## B\n", "", 1);
        let found = blocks(&after).unwrap();
        let refused = proposed_markdown(&layer, &found[open_key.as_str()]).unwrap_err();
        assert_eq!(refused.to_string(), LOCKED_EDIT_REFUSED);
        // Repeating the locked heading in the open rules: refused.
        let after = text.replacen("- two\n", "- two\n## L\n- mine\n", 1);
        let found = blocks(&after).unwrap();
        assert!(proposed_markdown(&layer, &found[open_key.as_str()]).is_err());

        // Written before L was locked, edited after: refused as such, and
        // the other way round too.
        let unlocked = locked_layer(page, &[]);
        let before = checkout_text("Team", std::slice::from_ref(&unlocked)).unwrap();
        let after = before.replacen("- two", "- three", 1);
        let edits = edits(&before, &after).unwrap();
        let layers = BTreeMap::from([(open_key.clone(), &layer)]);
        assert_eq!(
            ensure_locks_unchanged(&before, &edits, &layers)
                .unwrap_err()
                .to_string(),
            LOCKS_CHANGED_SINCE_WRITTEN
        );
        let before = text.clone();
        let after = before.replacen("- two", "- three", 1);
        let changed = super::edits(&before, &after).unwrap();
        let layers = BTreeMap::from([(open_key.clone(), &unlocked)]);
        assert!(ensure_locks_unchanged(&before, &changed, &layers).is_err());
        // The same layout: no refusal.
        let layers = BTreeMap::from([(open_key.clone(), &layer)]);
        ensure_locks_unchanged(&before, &changed, &layers).unwrap();
        // Both keys of a received layer stay accessible, locked or not.
        assert_eq!(
            accessible_keys([&unlocked]).unwrap(),
            BTreeSet::from([open_key, locked_key(&layer).unwrap()])
        );
    }

    /// UX-RULE-SHARE-9: a removed locked block comes back where it stood,
    /// and is not put back where no team section is left to stand by.
    #[test]
    fn ux_rule_share_9_locked_blocks_go_back_in_place() {
        let one = locked_layer("## A\n- one\n## L\n- locked\n", &["L"]);
        let mut two = locked_layer("## B\n- two\n## M\n- held\n", &["M"]);
        two.id = "other".into();
        let before = checkout_text("Team", &[one.clone(), two.clone()]).unwrap();
        let keys = locked_keys(&[one.clone(), two]).unwrap();
        let found = blocks(&before).unwrap();
        let first = found[locked_key(&one).unwrap().as_str()].range.clone();
        let mut after = before.clone();
        after.replace_range(first, "");
        assert_eq!(restore_blocks(&before, &after, &keys).unwrap(), before);
        let edited = before.replacen("- held", "- loose", 1);
        assert_eq!(restore_blocks(&before, &edited, &keys).unwrap(), before);
        // One removed, the next edited: both go back as they were.
        let first = blocks(&edited).unwrap()[locked_key(&one).unwrap().as_str()]
            .range
            .clone();
        let mut both = edited.clone();
        both.replace_range(first, "");
        assert_eq!(restore_blocks(&before, &both, &keys).unwrap(), before);
        assert!(restore_blocks(&before, "", &keys).is_err());
    }

    #[test]
    fn isolates_edits_and_can_remove_inaccessible_layers() {
        let key = "a".repeat(64);
        let rev = "b".repeat(64);
        let before = format!("{START}{key} {rev} -->\n## Team rules\n\nLast synced date.\n\nUse A.\n{END}\nPersonal.\n");
        let after = before.replace("Use A.", "Use B.");
        let edits = edits(&before, &after).unwrap();
        assert_eq!((edits[0].0, edits[0].1.body), (key.as_str(), "Use B.\n"));
        assert_eq!(only_personal(&after).unwrap(), "Personal.\n");
        assert_eq!(
            remove_inaccessible(&before, &BTreeSet::new()).unwrap(),
            "Personal.\n"
        );
        assert!(blocks(&after.replace(END, "")).is_err());
    }

    #[test]
    fn rulesync_declined_shared_edit_restores_approved_lines() {
        let scratch = tempfile::tempdir().unwrap();
        let (settings, _, _) = hosted_fixture(scratch.path());
        let layer = rulesync_team::load_layers(&settings).unwrap().remove(0);
        let before = render_fixture_section(&layer);
        let after = before.replace(APPROVED, "Use the revised checklist.\n");
        let accessible = BTreeMap::from([(key(&layer).unwrap(), &layer)]);
        let mut receipts = ProposalReceipts::new();
        let file = Path::new("AGENTS.md");
        std::fs::write(scratch.path().join(file), &after).unwrap();
        let changed = edits(&before, &after).unwrap();
        assert!(matches!(
            review_edits(
                &settings,
                &accessible,
                changed,
                &mut receipts,
                file,
                scratch.path(),
                scratch.path()
            )
            .unwrap(),
            SharedReview::NeedsConfirm
        ));
        let mut answers = rulesync_shared_answers::read(scratch.path()).unwrap();
        assert_eq!(answers.waiting.len(), 1);
        let id = answers.waiting.keys().next().unwrap().clone();
        answers.waiting.remove(&id);
        answers.answers.insert(id, Answer::Decline);
        rulesync_shared_answers::save(scratch.path(), &answers).unwrap();
        let changed = edits(&before, &after).unwrap();
        assert!(matches!(
            review_edits(
                &settings,
                &accessible,
                changed,
                &mut receipts,
                file,
                scratch.path(),
                scratch.path()
            )
            .unwrap(),
            SharedReview::Decided { rejected: true }
        ));
        assert!(receipts.is_empty());
        assert!(rulesync_team::local_proposals(&settings)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn rulesync_waiting_edit_survives_a_new_team_revision() {
        let scratch = tempfile::tempdir().unwrap();
        let (settings, _, _) = hosted_fixture(scratch.path());
        let layer = rulesync_team::load_layers(&settings).unwrap().remove(0);
        let before = render_fixture_section(&layer);
        let after = before.replace(APPROVED, "Use the revised checklist.\n");
        let file = Path::new("AGENTS.md");
        std::fs::write(scratch.path().join(file), &after).unwrap();
        let mut receipts = ProposalReceipts::new();
        let accessible = BTreeMap::from([(key(&layer).unwrap(), &layer)]);
        review_edits(
            &settings,
            &accessible,
            edits(&before, &after).unwrap(),
            &mut receipts,
            file,
            scratch.path(),
            scratch.path(),
        )
        .unwrap();
        assert_eq!(
            rulesync_shared_answers::read(scratch.path())
                .unwrap()
                .waiting
                .len(),
            1
        );
        let mut newer = layer.clone();
        newer.revision = "a".repeat(64);
        let accessible = BTreeMap::from([(key(&newer).unwrap(), &newer)]);
        assert!(matches!(
            review_edits(
                &settings,
                &accessible,
                edits(&before, &after).unwrap(),
                &mut receipts,
                file,
                scratch.path(),
                scratch.path()
            )
            .unwrap(),
            SharedReview::NeedsConfirm
        ));
        let answers = rulesync_shared_answers::read(scratch.path()).unwrap();
        assert_eq!(answers.waiting.len(), 1);
        assert_eq!(
            answers.waiting.values().next().unwrap().revision,
            layer.revision
        );
    }

    #[test]
    fn rulesync_shared_edit_list_prunes_a_reverted_file() {
        let scratch = tempfile::tempdir().unwrap();
        let (settings, _, _) = hosted_fixture(scratch.path());
        let layer = rulesync_team::load_layers(&settings).unwrap().remove(0);
        let before = render_fixture_section(&layer);
        let after = before.replace(APPROVED, "Use the revised checklist.\n");
        let file = Path::new("AGENTS.md");
        std::fs::write(scratch.path().join(file), &after).unwrap();
        let accessible = BTreeMap::from([(key(&layer).unwrap(), &layer)]);
        review_edits(
            &settings,
            &accessible,
            edits(&before, &after).unwrap(),
            &mut ProposalReceipts::new(),
            file,
            scratch.path(),
            scratch.path(),
        )
        .unwrap();
        assert_eq!(
            refresh_answers(&settings, scratch.path(), scratch.path())
                .unwrap()
                .waiting
                .len(),
            1
        );
        std::fs::write(scratch.path().join(file), &before).unwrap();
        assert!(refresh_answers(&settings, scratch.path(), scratch.path())
            .unwrap()
            .waiting
            .is_empty());
    }
}
