// SPDX-License-Identifier: Apache-2.0
//! Rule changes nobody asked the person about and no card showed yet, for the
//! one card of a chat (UX-ASK-5, UX-ASK-9).

use wenlan_core::rule_auto::{AutoChange, AutoOp, AutoState, AutoTarget};
use wenlan_core::skill_registry::printable;
use wenlan_types::personal_rules::line_diff;
use wenlan_types::rulesync::RuleLinesSharedLine;
use wenlan_types::text_change::{signed_line_changes, TextChanges};
use wenlan_types::undo::undo_code;
use wenlan_types::untold::{Told, UntoldRule, UntoldRuleKind};

use super::applied::{from_of, layer_text, NEW_ORDER};
use super::pages::data_only_setup;
use super::*;

/// The code `wenlan undo` and a card name a rule change by.
pub(super) fn code_of(id: &str) -> String {
    undo_code("rules", id, 0)
}

/// Lines held off the tools can join a change after a card showed it, so its
/// code counts them: the older card then neither covers the new line nor
/// takes it back.
pub(super) fn made_code(change: &AutoChange) -> String {
    match change.target {
        AutoTarget::SpaceLines => {
            let lines = i64::try_from(change.lines.len()).unwrap_or(i64::MAX);
            undo_code("rules", &change.id, lines)
        }
        _ => code_of(&change.id),
    }
}

pub(crate) fn untold_rules(told: &Told) -> Result<Vec<UntoldRule>> {
    let manifest = data_only_setup().load_if_present()?;
    Ok(manifest.map_or_else(Vec::new, |manifest| untold_in(&manifest, told)))
}

pub(in crate::rulesync_routes) fn untold_in(manifest: &Manifest, told: &Told) -> Vec<UntoldRule> {
    let now = chrono::Utc::now().timestamp();
    let made = manifest
        .auto_changes
        .iter()
        .filter(|change| change.shown(now) && !change.said_yes)
        .filter(|change| !told.covers(change.at, &made_code(change)))
        .filter_map(|change| made_by_itself(manifest, change));
    let shared = super::super::rule_line_share::shared_lines_waiting(manifest, None);
    let mut rules: Vec<_> = made
        .chain(shared.into_iter().filter_map(|line| {
            let moved_on = taken_out_since(manifest, line.at, &line.lines);
            shared_by_itself(line, moved_on)
        }))
        .filter(|rule| !told.covers(rule.at, &rule.code))
        .collect();
    rules.sort_by_key(|rule| std::cmp::Reverse(rule.at));
    rules
}

fn signed<'a>(sign: char, lines: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    lines
        .into_iter()
        .map(|line| format!("{sign}{}", printable(line)))
        .collect()
}

fn made_by_itself(manifest: &Manifest, change: &AutoChange) -> Option<UntoldRule> {
    let mut rule = UntoldRule {
        code: made_code(change),
        kind: UntoldRuleKind::Added,
        from: from_of(change),
        by: None,
        layers: Vec::new(),
        tools: Vec::new(),
        waiting: Vec::new(),
        text: TextChanges::default(),
        moved_on: false,
        at: change.at,
    };
    let AutoTarget::AiRules { app, layers, .. } = &change.target else {
        let sign = match change.op {
            AutoOp::Add => '+',
            AutoOp::Remove => {
                rule.kind = UntoldRuleKind::TakenOut;
                '-'
            }
        };
        let lines = change.lines.iter().map(|line| line.text.as_str());
        rule.text = signed_line_changes(&signed(sign, lines))?;
        return Some(rule);
    };
    rule.kind = UntoldRuleKind::Changed;
    rule.by = Some(app.clone()).filter(|app| !app.is_empty());
    let diffs = layers.iter().map(|l| line_diff(&l.before, &l.after));
    // A reworded line stands beside its old words, so all of those come first:
    // a line only taken out must not pair with one only put in.
    let (mut lines, mut added, mut removed) = (Vec::new(), Vec::new(), Vec::new());
    for diff in diffs {
        for (old, new) in &diff.replaced {
            lines.extend(signed('-', [old.as_str()]));
            lines.extend(signed('+', [new.as_str()]));
        }
        added.extend(signed('+', diff.added.iter().map(String::as_str)));
        removed.extend(signed('-', diff.removed.iter().map(String::as_str)));
    }
    lines.append(&mut added);
    lines.append(&mut removed);
    rule.text = signed_line_changes(&lines).unwrap_or_else(|| TextChanges {
        count: 1,
        counts: Some(NEW_ORDER.into()),
        ..TextChanges::default()
    });
    rule.layers = layers.iter().map(|layer| layer.layer.clone()).collect();
    rule.moved_on = moved_on(manifest, change);
    Some(rule)
}

/// Whether the rules an AI tool's change left were changed since. A later
/// change may have put the same text back, which the person can have said yes
/// to, so the text alone does not tell.
pub(super) fn moved_on(manifest: &Manifest, change: &AutoChange) -> bool {
    let AutoTarget::AiRules { layers, .. } = &change.target else {
        return false;
    };
    layers.iter().any(|layer| {
        // A tool's own lines can also stand in its file only.
        let in_file = matches!(layer.layer, PersonalRuleLayer::Tool { .. });
        changed_after(manifest, change, &layer.layer)
            || (!in_file && layer_text(&manifest.master, &layer.layer) != layer.after)
    })
}

fn changed_after(manifest: &Manifest, change: &AutoChange, layer: &PersonalRuleLayer) -> bool {
    let made = manifest.auto_changes.iter();
    made.skip_while(|other| other.id != change.id)
        .skip(1)
        .filter(|other| other.state == AutoState::Applied)
        .any(|other| {
            matches!(&other.target, AutoTarget::AiRules { layers, .. }
                if layers.iter().any(|changed| changed.layer == *layer))
        })
}

/// Whether a change on record took one of the shared `lines` out after `at`.
/// Where it stands again, someone put it back, and it is no longer the share's.
pub(super) fn taken_out_since(manifest: &Manifest, at: u64, lines: &[String]) -> bool {
    let has = |text: &str, line: &String| text.lines().any(|of| of.trim() == line.trim());
    manifest
        .auto_changes
        .iter()
        .filter(|change| change.state == AutoState::Applied)
        .filter(|change| u64::try_from(change.at).is_ok_and(|then| then >= at))
        .filter_map(|change| match &change.target {
            AutoTarget::AiRules { layers, .. } => Some(layers),
            _ => None,
        })
        .flatten()
        .filter(|layer| layer.layer == PersonalRuleLayer::Shared)
        .any(|layer| {
            lines
                .iter()
                .any(|line| has(&layer.before, line) && !has(&layer.after, line))
        })
}

fn shared_by_itself(line: RuleLinesSharedLine, moved_on: bool) -> Option<UntoldRule> {
    let lines = line.lines.iter().map(String::as_str);
    Some(UntoldRule {
        code: code_of(&line.id),
        kind: UntoldRuleKind::Shared,
        from: Default::default(),
        by: Some(line.tool).filter(|tool| !tool.is_empty()),
        layers: Vec::new(),
        tools: line.tools,
        waiting: line.waiting,
        text: signed_line_changes(&signed('+', lines))?,
        moved_on,
        at: i64::try_from(line.at).unwrap_or(i64::MAX),
    })
}
