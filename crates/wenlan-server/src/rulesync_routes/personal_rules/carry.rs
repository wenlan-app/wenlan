// SPDX-License-Identifier: Apache-2.0
//! A waiting rule change whose rules changed since it was shown, most often
//! because the person just approved another one (UX-SKILL-36). It is put onto
//! today's rules when it still does exactly what the person was shown: the
//! same lines out, in and reworded, in the same places, for the same tools.
//! Anything less certain is left alone, and the answer is refused as before.

use super::*;
use wenlan_types::personal_rules::{keeps_places, line_diff, rule_places, PersonalRulePlanChange};

impl Setup {
    /// `held` put onto today's rules, or as it was when it already fits them
    /// or can't be carried over safely (its commit then says so).
    pub(super) fn carried_over(
        &self,
        held: HeldPlan,
        generated: &crate::skill_grow::ToolFileLines,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<HeldPlan> {
        if held.pages.is_some()
            || held.restore.is_some()
            || held.auto.is_some()
            || held.response.base_conflict
        {
            return Ok(held);
        }
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        let master = materialize_confirmed_tool_overrides(&manifest, &self.home);
        let mut edits = held.edits.clone();
        for edit in edits.iter_mut().filter(|edit| !edit.remove) {
            let today = match &edit.layer {
                PersonalRuleLayer::Shared => master.shared.as_str(),
                PersonalRuleLayer::Tool { tool } => {
                    master.overlays.get(tool).map_or("", String::as_str)
                }
                PersonalRuleLayer::ReadWhenNeeded { .. } => continue,
            };
            let shown = held.response.changes.iter();
            if let Some(shown) = shown
                .filter(|change| change.before != today)
                .find(|change| change.layer == edit.layer)
            {
                edit.text = wenlan_core::shared_space::merge::merge3_or_theirs(
                    &shown.before,
                    today,
                    &shown.after,
                );
            }
        }
        let Ok(prepared) = self.prepare_plan(
            &manifest,
            PlanEdits {
                edits: &edits,
                pages: None,
                restore: None,
                skip_also: false,
                by_wenlan: false,
            },
            generated,
            held.response.proposer.clone(),
            render,
        ) else {
            return Ok(held);
        };
        if same_signature(&prepared.signature, &held.signature) {
            return Ok(held);
        }
        let (shown, now) = (&held.response, &prepared.plan);
        let same = shown.changes.len() == now.changes.len()
            && shown
                .changes
                .iter()
                .zip(&now.changes)
                .all(|(shown, now)| does_the_same(shown, now))
            && shown.blocked_tools == now.blocked_tools
            && shown.skipped_tools == now.skipped_tools
            && shown.unmanaged_tools == now.unmanaged_tools
            && shown.kept_tools == now.kept_tools
            && shown.also_does == now.also_does;
        let own_rules_stay = now
            .changes
            .iter()
            .filter(|change| change.layer == PersonalRuleLayer::Shared)
            .all(|change| {
                let mut own = master.overlays.values();
                own.all(|own| leaves_own_rules(change, own))
            });
        if !same || !own_rules_stay {
            return Ok(held);
        }
        Ok(HeldPlan {
            response: PersonalRulePlan {
                changes: prepared.plan.changes,
                ..held.response
            },
            edits,
            signature: prepared.signature,
            ..held
        })
    }
}

/// Whether `now` changes the same lines in the same places as `shown` did.
fn does_the_same(shown: &PersonalRulePlanChange, now: &PersonalRulePlanChange) -> bool {
    if shown.layer != now.layer || shown.affected_tools != now.affected_tools {
        return false;
    }
    // A tool's own rules follow the shared ones in its file. Unless they open
    // their own section, a shared change can put them under another heading.
    if matches!(shown.layer, PersonalRuleLayer::Tool { .. })
        && !(shown.after.trim_start().starts_with("# ") && now.after.trim_start().starts_with("# "))
    {
        return false;
    }
    if shown.before == now.before {
        return shown.after == now.after;
    }
    let diff = line_diff(&shown.before, &shown.after);
    if diff != line_diff(&now.before, &now.after) {
        return false;
    }
    let gone: Vec<&str> = diff
        .removed
        .iter()
        .chain(diff.replaced.iter().map(|(old, _)| old))
        .map(String::as_str)
        .collect();
    let put_in: Vec<&str> = diff
        .added
        .iter()
        .chain(diff.replaced.iter().map(|(_, new)| new))
        .map(String::as_str)
        .collect();
    !(gone.is_empty() && put_in.is_empty())
        && gone.iter().chain(&put_in).all(|line| stands_alone(line))
        && keeps_order(shown, &gone, &put_in)
        && keeps_order(now, &gone, &put_in)
        && put_in
            .iter()
            .all(|line| same_place(line, &shown.after, &now.after))
        && keeps_places(&now.before, &now.after)
        && under_the_same(&gone, &shown.before, &now.before)
        && under_the_same(&put_in, &shown.after, &now.after)
        && context(&shown.before) == context(&now.before)
        && context(&shown.after) == context(&now.after)
}

/// Every line that is not a plain list item: headings, labels ("Staging:",
/// "- Staging:", "**Staging**") and what can limit the rule above it (text or
/// an indented item, "Only after review."), which comes with that line. The same in both texts,
/// no rule can have got another meaning from the words around it.
fn context(text: &str) -> Vec<(&str, Option<&str>)> {
    let mut above = None;
    let mut context = Vec::new();
    for line in text.lines() {
        let is_item = is_list_item(line) && !line.starts_with(char::is_whitespace);
        let limits = !is_item && !line.starts_with('#');
        if !line.trim().is_empty() && !is_plain_item(line) {
            context.push((line, above.filter(|_| limits)));
        }
        above = Some(line);
    }
    context
}

/// A top-level list item that says one rule by itself.
fn is_plain_item(line: &str) -> bool {
    is_list_item(line) && !line.starts_with(char::is_whitespace) && stands_alone(line)
}

/// Whether a tool's `own` rules, which follow the shared ones in its file,
/// still mean the same after this change of the shared ones.
fn leaves_own_rules(change: &PersonalRulePlanChange, own: &str) -> bool {
    let Some(first) = lines(own).first().copied() else {
        return true;
    };
    let last = |text| lines(text).last().copied();
    first.starts_with("# ")
        || context(&change.before) == context(&change.after)
            && (is_plain_item(first) || last(&change.before) == last(&change.after))
}

fn is_list_item(line: &str) -> bool {
    let line = line.trim_start();
    let after_number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    ["- ", "* ", "+ "]
        .iter()
        .any(|bullet| line.starts_with(bullet))
        || after_number.len() < line.len()
            && (after_number.starts_with(". ") || after_number.starts_with(") "))
}

/// Every one of `changed` sits under the same headings, list opening and
/// parent items in both texts: a rule shown under "Staging" never goes on
/// under "Production". Each is in its text once (`keeps_order`).
fn under_the_same(changed: &[&str], shown: &str, now: &str) -> bool {
    let (Some(shown), Some(now)) = (rule_places(shown), rule_places(now)) else {
        return false;
    };
    let place = |places: &[(&str, String)], line: &str| {
        places
            .iter()
            .find(|(other, _)| *other == line)
            .map(|(_, place)| place.clone())
    };
    changed.iter().all(|line| {
        let shown = place(&shown, line);
        shown.is_some() && shown == place(&now, line)
    })
}

fn lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .collect()
}

/// Not a heading, a list's opening line or markup, which give the lines after
/// them their meaning.
fn stands_alone(line: &str) -> bool {
    let line = line.trim();
    !(line.starts_with(['#', '<', '`', '~', '='])
        || line.starts_with("---")
        || line.ends_with([':', '：', '*', '_', '>', '`']))
}

/// Nothing moved: the lines the change keeps read in the same order.
fn keeps_order(change: &PersonalRulePlanChange, gone: &[&str], put_in: &[&str]) -> bool {
    let without = |text: &str, out: &[&str]| -> Option<Vec<String>> {
        // A line there twice could be either one: not certain enough.
        let all = lines(text);
        out.iter()
            .all(|line| all.iter().filter(|other| *other == line).count() == 1)
            .then(|| {
                all.iter()
                    .filter(|line| !out.contains(line))
                    .map(|line| line.to_string())
                    .collect()
            })
    };
    let (before, after) = (
        without(&change.before, gone),
        without(&change.after, put_in),
    );
    before.is_some() && before == after
}

/// `line` comes right after the same line in both texts, so it sits in the
/// place the person was shown.
fn same_place(line: &str, shown: &str, now: &str) -> bool {
    let above = |text| {
        lines(text)
            .into_iter()
            .take_while(|other| *other != line)
            .last()
    };
    above(shown) == above(now)
}
