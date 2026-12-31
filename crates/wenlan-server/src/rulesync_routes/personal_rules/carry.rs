// SPDX-License-Identifier: Apache-2.0
//! A waiting rule change whose rules changed since it was shown, most often
//! because the person just approved another one (UX-SKILL-36). It is put onto
//! today's rules when it still does exactly what the person was shown: the
//! same lines out, in and reworded, in the same places, for the same tools.
//! Anything less certain is left alone, and the answer is refused as before.

use super::*;
use wenlan_types::personal_rules::{
    keeps_places, line_diff,
    refusal::{ALREADY_SAID, LINES_CHANGED},
    rule_places, PersonalRulePlanChange,
};

/// Said when a yes did not take effect because the rules changed since the
/// change was shown. The web app tells it apart by [`STILL_WAITING`].
const STILL_WAITING_CHANGED: &str = "Your rules changed after this was shown, so nothing was changed. This change is still waiting. Look at it again, then answer.";
const STILL_WAITING: &str = "Nothing was changed. This change is still waiting.";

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
            && reaches_no_more(shown, now);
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
                skipped_tools: prepared.plan.skipped_tools,
                also_does: prepared.plan.also_does,
                needs_steps: prepared.plan.needs_steps,
                unmanaged_tools: prepared.plan.unmanaged_tools,
                kept_tools: prepared.plan.kept_tools,
                ..held.response
            },
            edits,
            signature: prepared.signature,
            ..held
        })
    }

    /// The person answered `held`, but it no longer does what they were shown,
    /// so nothing was changed. It stays on their list, put onto today's rules
    /// so the next answer counts, and the refusal returned here says so. An
    /// edit of lines that changed since shows that it replaces them.
    pub(super) fn keep_waiting(
        &self,
        held: HeldPlan,
        generated: &crate::skill_grow::ToolFileLines,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> anyhow::Error {
        let id = held.response.id.clone();
        let said = match self.onto_today(held, generated, render) {
            Ok(Some(held)) => match replace_plan(self, held) {
                Ok(()) => STILL_WAITING_CHANGED.to_owned(),
                Err(error) => return error,
            },
            Ok(None) => match find_plan(self, &id, true) {
                Ok(_) => ALREADY_SAID.to_owned(),
                Err(error) => return error,
            },
            // It can't be made now (a tool needs an answer first, say): it
            // waits as it was shown, with the reason.
            Err(error) if error.to_string() == LINES_CHANGED => LINES_CHANGED.to_owned(),
            Err(error) => format!("{error:#} {STILL_WAITING}"),
        };
        tracing::warn!(plan = %id, "[rules] a yes changed nothing: {said}");
        anyhow::anyhow!(said)
    }

    /// Whether all of it is in today's rules already, or a part it takes out is
    /// gone.
    pub(super) fn does_nothing_now(&self, held: &HeldPlan) -> Result<bool> {
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        let today = materialize_confirmed_tool_overrides(&manifest, &self.home);
        Ok(personal_rule_edit_diffs(&today, &held.edits).map_or(true, |diffs| diffs.is_empty()))
    }

    /// `held` made anew on today's rules, or `None` when they already say it.
    fn onto_today(
        &self,
        held: HeldPlan,
        generated: &crate::skill_grow::ToolFileLines,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<Option<HeldPlan>> {
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        let master = materialize_confirmed_tool_overrides(&manifest, &self.home);
        let mut edits = Vec::new();
        let mut conflict = held.response.base_conflict;
        for mut edit in held.edits {
            let today = match &edit.layer {
                PersonalRuleLayer::Shared => master.shared.clone(),
                PersonalRuleLayer::Tool { tool } => {
                    master.overlays.get(tool).cloned().unwrap_or_default()
                }
                PersonalRuleLayer::ReadWhenNeeded { name } => master
                    .read_when_needed
                    .get(name)
                    .map(|rule| rule.document())
                    .unwrap_or_default(),
            };
            let mut shown = held.response.changes.iter();
            // An edit that changed nothing when it was shown would now undo
            // what changed since.
            let Some(shown) = shown.find(|change| change.layer == edit.layer) else {
                continue;
            };
            if shown.before != today {
                if edit.remove {
                    // What was added to it since would go with it.
                    ensure!(today.is_empty(), LINES_CHANGED);
                    continue;
                } else {
                    let mut one = vec![PersonalRuleEdit {
                        layer: PersonalRuleLayer::Shared,
                        text: shown.after.clone(),
                        remove: false,
                    }];
                    let Ok(onto) = onto_todays_rules(&today, &shown.before, &mut one) else {
                        // Today's rules hold all of it, unless a line it takes
                        // out only moved, or what it puts in stands elsewhere.
                        ensure!(
                            today == shown.after
                                || takes_its_lines_out(shown, &today, &today)
                                    && puts_its_lines_there(shown, &today),
                            LINES_CHANGED
                        );
                        continue;
                    };
                    conflict |= onto.conflict;
                    edit.text = if !onto.conflict {
                        one.swap_remove(0).text
                    } else if today.is_empty() {
                        shown.after.clone()
                    } else {
                        only_its_lines(shown, &today).context(LINES_CHANGED)?
                    };
                    ensure!(
                        today.is_empty() || takes_its_lines_out(shown, &today, &edit.text),
                        LINES_CHANGED
                    );
                }
            }
            edits.push(edit);
        }
        if edits.is_empty() || personal_rule_edit_diffs(&master, &edits)?.is_empty() {
            return Ok(None);
        }
        let mut prepared = self.prepare_plan(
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
        )?;
        prepared.plan.id = held.response.id;
        prepared.plan.expires_at = held.response.expires_at;
        prepared.plan.told = held.response.told;
        prepared.plan.base_changed = true;
        prepared.plan.base_conflict = conflict;
        Ok(Some(HeldPlan {
            home: held.home,
            data: held.data,
            response: prepared.plan,
            edits,
            signature: prepared.signature,
            restore: None,
            pages: None,
            auto: None,
        }))
    }
}

/// `shown` on `today`'s rules where both changed the same lines: those lines
/// become what the suggestion says, and one it takes out goes also when it was
/// reworded since. `None` when anything else changed since would go with them.
fn only_its_lines(shown: &PersonalRulePlanChange, today: &str) -> Option<String> {
    let merged =
        wenlan_core::shared_space::merge::merge3_or_theirs(&shown.before, today, &shown.after);
    let (asked, since) = (
        line_diff(&shown.before, &shown.after),
        line_diff(&shown.before, today),
    );
    let reworded: Vec<&str> = since
        .replaced
        .iter()
        .filter(|(old, _)| asked.removed.contains(old))
        .map(|(_, new)| new.as_str())
        .collect();
    let once = |line: &&str| today.lines().filter(|other| other == line).count() == 1;
    if !reworded.iter().all(once) {
        return None;
    }
    let text: String = merged
        .split_inclusive('\n')
        .filter(|line| !reworded.contains(&line.trim_end_matches(['\n', '\r'])))
        .collect();
    if text == today {
        return None;
    }
    let touched = |old: &String| {
        asked.removed.contains(old) || asked.replaced.iter().any(|(line, _)| line == old)
    };
    let newer = since.replaced.iter().filter(|(old, _)| !touched(old));
    let mut stay = since.added.iter().chain(newer.map(|(_, new)| new));
    let times = |text: &str, line: &str| text.lines().filter(|other| *other == line).count();
    stay.all(|line| times(&text, line) >= times(today, line))
        .then_some(text)
}

/// Whether every line `shown` takes out or rewords is out of `text` too, made
/// from `today`'s rules: one that was moved since is still there, and one
/// reworded since is there in other words.
fn takes_its_lines_out(shown: &PersonalRulePlanChange, today: &str, text: &str) -> bool {
    let asked = line_diff(&shown.before, &shown.after);
    let since = line_diff(&shown.before, today);
    let times = |text: &str, line: &str| text.lines().filter(|other| *other == line).count();
    let more = |line: &str| times(text, line) > times(&shown.after, line);
    let mut out = asked
        .removed
        .iter()
        .chain(asked.replaced.iter().map(|(old, _)| old));
    out.all(|old| {
        let reworded = since.replaced.iter().find(|(was, _)| was == old);
        // Gone with new lines around it: they could be its new words.
        let unsure = since.removed.contains(old) && since.added.iter().any(|line| more(line));
        !more(old) && !unsure && reworded.is_none_or(|(_, new)| !more(new))
    })
}

/// Whether each line `shown` puts in stands in `today`'s rules in the place it
/// was shown for.
fn puts_its_lines_there(shown: &PersonalRulePlanChange, today: &str) -> bool {
    let asked = line_diff(&shown.before, &shown.after);
    let new = asked.replaced.iter().map(|(_, new)| new);
    let put_in: Vec<&str> = asked.added.iter().chain(new).map(String::as_str).collect();
    under_the_same(&put_in, &shown.after, today)
}

impl HeldPlan {
    /// A change to the person's rules that waits for their answer: not one of
    /// Wenlan's own offers, which are made again when the list is read, nor a
    /// restore or a change that goes on by itself.
    pub(super) fn waits_for_an_answer(&self) -> bool {
        self.pages.is_none() && self.restore.is_none() && self.auto.is_none()
    }
}

/// Whether `now` gives the change to no AI tool the person was not shown: one
/// may have been taken out or have kept its own version since, but none was
/// added, and each step ("Also does") left out went with its tool.
fn reaches_no_more(shown: &PersonalRulePlan, now: &PersonalRulePlan) -> bool {
    let reached = |plan: &PersonalRulePlan| {
        let tools = plan
            .changes
            .iter()
            .flat_map(|change| &change.affected_tools);
        tools.cloned().collect::<BTreeSet<_>>()
    };
    let (was, reached) = (reached(shown), reached(now));
    let named = |tool: &String| {
        was.contains(tool)
            || shown
                .skipped_tools
                .iter()
                .any(|skipped| skipped.tool == *tool)
            || shown.unmanaged_tools.contains(tool)
            || shown.kept_tools.contains(tool)
    };
    let step = |step: &AlsoStep| (step.tool.clone(), step.line.clone());
    let steps: BTreeSet<_> = now.also_does.iter().map(step).collect();
    // One whose rules file is gone by now has a card of its own that says so.
    let gone = |tool: &SkippedTool| {
        tool.reason_code == Some(RulesSetupCode::RuleFileRemoved) && was.contains(&tool.tool)
    };
    // One that was skipped and isn't any more would be written after all.
    let still_left_out = |was: &SkippedTool| {
        now.skipped_tools.iter().any(|now| now.tool == was.tool)
            || now.unmanaged_tools.contains(&was.tool)
            || now.kept_tools.contains(&was.tool)
    };
    now.skipped_tools
        .iter()
        .all(|tool| shown.skipped_tools.contains(tool) || gone(tool))
        && shown.skipped_tools.iter().all(still_left_out)
        && now.unmanaged_tools.iter().all(named)
        && now.kept_tools.iter().all(named)
        && now
            .also_does
            .iter()
            .all(|now| shown.also_does.iter().any(|shown| step(shown) == step(now)))
        && shown
            .also_does
            .iter()
            .all(|was| steps.contains(&step(was)) || !reached.contains(&was.tool))
}

/// Whether `now` changes the same lines in the same places as `shown` did,
/// for the same tools or fewer (`reaches_no_more`), but at least one.
fn does_the_same(shown: &PersonalRulePlanChange, now: &PersonalRulePlanChange) -> bool {
    let reached = |tool| shown.affected_tools.contains(tool);
    if shown.layer != now.layer
        || !now.affected_tools.iter().all(reached)
        || now.affected_tools.is_empty() && !shown.affected_tools.is_empty()
    {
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

/// Every one of `changed` sits under the same headings, list opening, label
/// and parent items in both texts: a rule shown under "Staging" never goes on
/// under "Production". Each is in its text once (`keeps_order`).
fn under_the_same(changed: &[&str], shown: &str, now: &str) -> bool {
    let Some(places) = rule_places(shown).zip(rule_places(now)) else {
        return false;
    };
    let place = |places: &[(&str, String)], line: &str| {
        places
            .iter()
            .find(|(other, _)| *other == line)
            .map(|(_, place)| place.clone())
    };
    changed.iter().all(|line| {
        let place = place(&places.0, line).zip(place(&places.1, line));
        place.is_some_and(|(shown, now)| shown == now)
            && last_label(shown, line) == last_label(now, line)
    })
}

/// The nearest line above `line` that gives a meaning to those after it, also
/// one that sits beside them ("- Staging:" above "- Test.").
fn last_label<'a>(text: &'a str, line: &str) -> Option<&'a str> {
    text.lines()
        .take_while(|other| *other != line)
        .filter(|other| !other.trim().is_empty() && !stands_alone(other))
        .last()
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
