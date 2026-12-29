// SPDX-License-Identifier: Apache-2.0
//! The words of the question box for a rule change an AI tool proposed: what
//! it does and to which rules, who asked, each rule on its own, and what a
//! yes and a no do.
//!
//! A yes must mean exactly one result, so every edit is either named by its
//! own text (a line the rules hold once) or by the kept line it follows. A
//! change these words cannot pin down falls back to the plain line list of
//! [`ShownRuleLine::asked`]; one that list cannot show is never asked here.

use wenlan_types::personal_rules::{
    names_a_path, only_tools, AiToolWaitingPlan, PersonalRuleLayer, PersonalRulePlanChange,
    ShownRuleLine,
};

use super::{join_names, push_also_does, shows_whole, OTHERS_GET_IT};
use crate::updated::{known_tool_name, rule_tool_name};

/// What the host's question box shows, in the order the person reads it.
#[derive(Debug)]
pub(crate) struct ChangeQuestion {
    /// "Remove 2 rules from Gemini CLI?", then who asked.
    pub(crate) ask: String,
    /// Every rule taken out, put in or reworded.
    pub(crate) review: String,
    /// What a yes and a no do.
    pub(crate) answers: String,
    /// The same in a few lines, when the change is one rule and nothing else.
    short: Option<String>,
    /// A rule holds a quote mark like those put around it.
    quotes: bool,
}

impl ChangeQuestion {
    pub(crate) fn whole(&self) -> String {
        format!("{}\n\n{}\n\n{}", self.ask, self.review, self.answers)
    }

    /// The words to ask with, after `opens`, or `None` when the box would cut
    /// them.
    pub(crate) fn for_the_box(&self, opens: &str) -> Option<String> {
        // The box cuts a long line, but wraps a question of one line. In one
        // line, a rule's own quote marks could blur where it ends.
        let one_line = self.short.as_ref().filter(|_| !self.quotes);
        let one_line = one_line.map(|short| short.replace('\n', " "));
        // The whole form is for a box that shows more: none is known today.
        [self.short.clone(), one_line, Some(self.whole())]
            .into_iter()
            .flatten()
            .map(|question| format!("{opens}{question}"))
            .find(|question| shows_whole(question))
    }
}

/// A hand edit of one rule, said in one line: "It adds “…”, after “…”." The
/// box wraps one line instead of cutting it. `None` when there is more than
/// one edit, or when a line, its spot or a quote mark in it can't be said
/// that way without a doubt. `whole` is false when `before` and `after` hold
/// only the changed lines.
pub(crate) fn one_hand_edit(before: &str, after: &str, whole: bool) -> Option<String> {
    let change = PersonalRulePlanChange {
        layer: PersonalRuleLayer::Shared,
        before: before.into(),
        after: after.into(),
        diff: String::new(),
        affected_tools: Vec::new(),
    };
    let lines = change.shown_lines()?;
    let edits = edits(&change, &lines)?;
    let [placed] = edits.as_slice() else {
        return None;
    };
    // Said without its bullet, it must still be the only line that reads so.
    if let Edit::Remove(was) | Edit::Reword { was, .. } = &placed.edit {
        let reads_so = |line: &&str| line.trim_end().ends_with(was.trim());
        if before.lines().filter(reads_so).count() != 1 {
            return None;
        }
    }
    let place = match placed.place {
        "" => String::new(),
        place => format!(", under {place}"),
    };
    let said = match &placed.edit {
        Edit::Remove(text) => format!("It removes{place}: “{text}”"),
        // The line above it can be long: straight after all the rest, it is
        // named by that alone.
        Edit::Add { text, .. }
            if after.trim_end() == format!("{}\n{}", before.trim_end(), text.trim_end()) =>
        {
            format!("It adds at the end{place}: “{text}”")
        }
        Edit::Add { text, spot } => format!("It adds{place}, {spot}: “{text}”"),
        // The new line can be a rule of its own, somewhere else.
        Edit::Reword { was, now } if !whole => format!("It removes “{was}” and adds “{now}”"),
        Edit::Reword { was, now } => format!("It changes{place}: “{was}” to “{now}”"),
    };
    (!placed.holds_quotes() && !names_a_path(&said)).then_some(said)
}

/// One rule as the person decides on it.
enum Edit<'a> {
    Remove(&'a str),
    Add { text: &'a str, spot: String },
    Reword { was: &'a str, now: &'a str },
}

struct Placed<'a> {
    /// The headings and parent items it sits under; empty at the top level.
    place: &'a str,
    edit: Edit<'a>,
}

/// `None` when any part of the change cannot be shown whole.
pub(crate) fn change_question(plan: &AiToolWaitingPlan) -> Option<ChangeQuestion> {
    if plan.changes.is_empty() {
        return None;
    }
    if let Some(question) = only_other_tools(plan) {
        return Some(question);
    }
    let mut shown = Vec::new();
    for change in &plan.changes {
        let lines = change.shown_lines()?;
        if !lines.iter().any(ShownRuleLine::is_change) {
            return None;
        }
        shown.push((change, lines));
    }
    let named: Option<Vec<_>> = shown
        .iter()
        .map(|(change, lines)| Some((&change.layer, edits(change, lines)?)))
        .collect();
    let several = shown.len() > 1;
    let (mut removed, mut added, mut reworded) = (0, 0, 0);
    let mut review = Vec::new();
    if let Some(layers) = &named {
        let every = || layers.iter().flat_map(|(_, edits)| edits);
        let total = every().count();
        let mut nth = 0;
        for (layer, edits) in layers {
            if several {
                review.push(format!("In {}:", rules_named(layer)));
            }
            for placed in edits {
                nth += 1;
                match placed.edit {
                    Edit::Remove(_) => removed += 1,
                    Edit::Add { .. } => added += 1,
                    Edit::Reword { .. } => reworded += 1,
                }
                review.push(placed.said(nth, total));
            }
        }
    } else {
        for (change, lines) in &shown {
            let mut listed = Vec::new();
            if several {
                listed.push(format!("In {}:", rules_named(&change.layer)));
            }
            for line in lines {
                match line {
                    ShownRuleLine::Removed(_) => removed += 1,
                    ShownRuleLine::Added(_) => added += 1,
                    _ => {}
                }
                listed.push(line.asked());
            }
            review.push(listed.join("\n"));
        }
    }
    // With another edit in it, who gets the rule is said after its lines.
    let more: Vec<_> = plan.changes.iter().filter_map(reaches_more).collect();
    review.extend(more.iter().map(ReachesMore::said));
    if let Some(skipped) = left_alone(plan) {
        review.push(skipped);
    }
    let mut also = Vec::new();
    push_also_does(&mut also, plan);
    if !also.is_empty() {
        review.push(also.join("\n").trim_start().to_string());
    }

    let total = removed + added + reworded;
    let only = (!several).then(|| &plan.changes[0].layer);
    let title = match (removed, added, reworded) {
        // Who gets the rule matters more than which of its lines changes.
        _ if !several && !more.is_empty() => more[0].title(),
        (n, 0, 0) => title("Remove", n, "from", only),
        (0, n, 0) => title("Add", n, "to", only),
        (0, 0, n) => title("Change", n, "in", only),
        _ => format!(
            "Make {total} changes to {}?",
            only.map_or("your rules".to_string(), rules_named)
        ),
    };
    let quotes = named.as_deref().is_some_and(|layers| {
        layers
            .iter()
            .flat_map(|(_, edits)| edits)
            .any(Placed::holds_quotes)
    });
    let short = match named.as_deref() {
        Some([(_, edits)]) if edits.len() == 1 && review.len() == 1 => {
            let asked_by = asked_by(plan).map_or(String::new(), |by| format!(" {by}"));
            Some(format!("{title}{asked_by}\n{}", edits[0].said_short()))
        }
        _ => None,
    };
    let ask = match about(plan, only) {
        about if about.is_empty() => title,
        about => format!("{title}\n{about}"),
    };
    Some(ChangeQuestion {
        ask,
        review: review.join("\n\n"),
        answers: if !several && !more.is_empty() {
            MAKES_IT.into()
        } else {
            answers(removed, added, reworded)
        },
        short,
        quotes,
    })
}

const MAKES_IT: &str = "Yes makes this change. Decline changes nothing for now.";

/// The question for a plan that only gives one rule to more tools. Every word
/// of the rule stays, so nothing in it can keep the change out of the box.
fn only_other_tools(plan: &AiToolWaitingPlan) -> Option<ChangeQuestion> {
    let [change] = plan.changes.as_slice() else {
        return None;
    };
    if !change.only_reaches_more_tools() {
        return None;
    }
    let more = reaches_more(change)?;
    let mut review = vec![more.was()];
    review.extend(left_alone(plan));
    let mut also = Vec::new();
    push_also_does(&mut also, plan);
    if !also.is_empty() {
        review.push(also.join("\n").trim_start().to_string());
    }
    let title = more.title();
    let asked_by = asked_by(plan).map_or(String::new(), |by| format!(" {by}"));
    let ask = match about(plan, Some(&change.layer)) {
        about if about.is_empty() => title.clone(),
        about => format!("{title}\n{about}"),
    };
    Some(ChangeQuestion {
        ask,
        short: (review.len() == 1).then(|| format!("{title}{asked_by}\n{}", more.was())),
        review: review.join("\n\n"),
        answers: MAKES_IT.into(),
        quotes: false,
    })
}

/// A read-when-needed rule kept to some tools that a change gives to more.
struct ReachesMore<'a> {
    name: &'a str,
    was: Vec<String>,
    /// Empty for every tool.
    now: Vec<String>,
    /// Tools that had it and no longer get it.
    lost: Vec<String>,
}

fn reaches_more(change: &PersonalRulePlanChange) -> Option<ReachesMore<'_>> {
    let PersonalRuleLayer::ReadWhenNeeded { name } = &change.layer else {
        return None;
    };
    let (was, now) = (only_tools(&change.before), only_tools(&change.after));
    let more = !was.is_empty()
        && !change.after.is_empty()
        && (now.is_empty() || now.iter().any(|tool| !was.contains(tool)));
    let lost = was
        .iter()
        .copied()
        .filter(|tool| !now.is_empty() && !now.contains(tool));
    let lost = lost.collect();
    let names = |ids: Vec<&str>| ids.into_iter().map(rule_tool_name).collect();
    more.then(|| ReachesMore {
        name,
        was: names(was),
        now: names(now),
        lost: names(lost),
    })
}

impl ReachesMore<'_> {
    fn who(&self) -> String {
        if self.now.is_empty() {
            "all your AI tools".into()
        } else if self.lost.is_empty() {
            join_names(&self.now)
        } else {
            let (now, lost) = (join_names(&self.now), join_names(&self.lost));
            format!("{now}, and no longer to {lost}")
        }
    }

    fn title(&self) -> String {
        format!("Give “{}” to {}?", self.name, self.who())
    }

    fn was(&self) -> String {
        format!("Until now it was only for {}.", join_names(&self.was))
    }

    fn said(&self) -> String {
        format!(
            "“{}” was only for {}. This gives it to {}.",
            self.name,
            join_names(&self.was),
            self.who()
        )
    }
}

fn rules(n: usize) -> String {
    format!("{n} rule{}", if n == 1 { "" } else { "s" })
}

fn title(verb: &str, n: usize, to: &str, only: Option<&PersonalRuleLayer>) -> String {
    match only {
        None => format!("{verb} {}?", rules(n)),
        Some(PersonalRuleLayer::Shared) => {
            format!("{verb} {n} shared rule{}?", if n == 1 { "" } else { "s" })
        }
        Some(PersonalRuleLayer::Tool { tool }) => {
            format!("{verb} {} {to} {}?", rules(n), rule_tool_name(tool))
        }
        Some(PersonalRuleLayer::ReadWhenNeeded { name }) => {
            format!("{verb} {} {to} “{name}”?", rules(n))
        }
    }
}

fn rules_named(layer: &PersonalRuleLayer) -> String {
    match layer {
        PersonalRuleLayer::Shared => "your shared rules".to_string(),
        PersonalRuleLayer::Tool { tool } => format!("your {} rules", rule_tool_name(tool)),
        PersonalRuleLayer::ReadWhenNeeded { name } => format!("“{name}”"),
    }
}

fn asked_by(plan: &AiToolWaitingPlan) -> Option<String> {
    // The tool names itself, and free words in that name could read as part
    // of the question: only a name Wenlan knows is said.
    let name = known_tool_name(plan.proposed_by.as_deref()?).unwrap_or("An AI tool");
    Some(format!("{name} asked for this."))
}

/// "Claude Code asked for this. Your other tools keep theirs."
fn about(plan: &AiToolWaitingPlan, only: Option<&PersonalRuleLayer>) -> String {
    let mut said: Vec<String> = asked_by(plan).into_iter().collect();
    match only {
        Some(PersonalRuleLayer::Tool { .. }) => {
            said.push("Your other tools keep theirs.".to_string());
        }
        Some(PersonalRuleLayer::Shared) if plan.skipped_tools.is_empty() => {
            said.push("Every tool that uses your shared rules gets it.".to_string());
        }
        _ => {}
    }
    said.join(" ")
}

/// The tools with something to review, which this change leaves as they are.
fn left_alone(plan: &AiToolWaitingPlan) -> Option<String> {
    let mut skipped: Vec<String> = Vec::new();
    for tool in &plan.skipped_tools {
        let name = rule_tool_name(tool);
        if !skipped.contains(&name) {
            skipped.push(name);
        }
    }
    match skipped.as_slice() {
        [] => None,
        [one] => Some(format!(
            "{one} is not changed by this: it has something to review. {OTHERS_GET_IT}"
        )),
        _ => Some(format!(
            "{} are not changed by this: they have something to review. {OTHERS_GET_IT}",
            join_names(&skipped)
        )),
    }
}

/// Hosts name their own buttons ("Submit", "Accept"), so the yes is said as
/// a yes. A no leaves the change waiting in Wenlan: "for now".
fn answers(removed: usize, added: usize, reworded: usize) -> String {
    let them = match removed + added + reworded {
        1 => "it".to_string(),
        2 => "both".to_string(),
        n => format!("all {n}"),
    };
    match (removed, added, reworded) {
        (_, 0, 0) => format!("Yes removes {them}. Decline keeps {them} for now."),
        (0, _, 0) => format!("Yes adds {them}. Decline adds nothing for now."),
        _ => format!("Yes changes {them}. Decline changes nothing for now."),
    }
}

impl Placed<'_> {
    /// Whether its words hold a quote mark like those put around them.
    fn holds_quotes(&self) -> bool {
        let marks = |text: &str| text.matches(['“', '”']).count();
        let held = match &self.edit {
            Edit::Remove(text) => marks(text),
            // `spot` quotes the line it follows, with one pair of its own.
            Edit::Add { text, spot } => marks(text) + marks(spot).saturating_sub(2),
            Edit::Reword { was, now } => marks(was) + marks(now),
        };
        held + marks(self.place) > 0
    }

    /// For a change of one rule, whose title already says what happens.
    fn said_short(&self) -> String {
        let place = match self.place {
            "" => String::new(),
            place => format!("Under {place}: "),
        };
        match &self.edit {
            Edit::Remove(text) => format!("{place}“{text}”"),
            Edit::Add { text, spot } => format!("{place}“{text}”, {spot}"),
            Edit::Reword { was, now } => format!("{place}Was: “{was}”\nNow: “{now}”"),
        }
    }

    fn said(&self, nth: usize, total: usize) -> String {
        let nth = if total == 1 {
            String::new()
        } else {
            format!(" {nth} of {total}")
        };
        let place = if self.place.is_empty() {
            String::new()
        } else {
            format!(", under {}", self.place)
        };
        match &self.edit {
            Edit::Remove(text) => format!("Remove{nth}{place}:\n“{text}”"),
            Edit::Add { text, spot } => format!("Add{nth}{place}, {spot}:\n“{text}”"),
            Edit::Reword { was, now } => {
                format!("Change{nth}{place}:\nWas: “{was}”\nNow: “{now}”")
            }
        }
    }
}

/// The change as single rules, or `None` when naming each one alone would
/// not say exactly where it goes.
fn edits<'a>(
    change: &'a PersonalRulePlanChange,
    lines: &'a [ShownRuleLine<'a>],
) -> Option<Vec<Placed<'a>>> {
    let mut edits = Vec::new();
    let mut place = "";
    let mut kept: Option<&str> = None;
    // Unchanged blank lines since `kept`, and whether a line was already
    // added or reworded there: the next spot is then not "after `kept`".
    let mut blanks = 0;
    let mut spot_used = false;
    let mut at = 0;
    while let Some(line) = lines.get(at) {
        match line {
            ShownRuleLine::Under(under) => place = under,
            ShownRuleLine::After(line) => (kept, blanks, spot_used) = (Some(*line), 0, false),
            ShownRuleLine::AtStart => (kept, blanks, spot_used) = (None, 0, false),
            ShownRuleLine::KeptBlank => blanks += 1,
            ShownRuleLine::Removed(was) => {
                // Named by its text alone, so the rules must hold it once.
                let same = |line: &&str| line.trim() == was.trim();
                if change.before.lines().filter(same).count() != 1 {
                    return None;
                }
                let alone = at == 0 || !lines[at - 1].is_change();
                match lines.get(at + 1) {
                    Some(ShownRuleLine::Added(now))
                        if alone && !lines.get(at + 2).is_some_and(ShownRuleLine::is_change) =>
                    {
                        let (was, now) = without_the_same_bullet(was, now, change);
                        edits.push(Placed {
                            place,
                            edit: Edit::Reword { was, now },
                        });
                        spot_used = true;
                        at += 1;
                    }
                    _ => edits.push(Placed {
                        place,
                        edit: Edit::Remove(without_its_bullet(was, change)),
                    }),
                }
            }
            ShownRuleLine::Added(text) => {
                let after_an_add = at > 0 && matches!(lines[at - 1], ShownRuleLine::Added(_));
                let (text, spot) = if after_an_add {
                    (*text, "right after that".to_string())
                } else if spot_used {
                    return None;
                } else {
                    match kept {
                        None if blanks == 0 => (*text, "at the very top".to_string()),
                        None => return None,
                        Some(kept) => {
                            let gap = match blanks {
                                0 => "",
                                1 => " and a blank line",
                                _ => return None,
                            };
                            (*text, format!("after “{kept}”{gap}"))
                        }
                    }
                };
                spot_used = true;
                edits.push(Placed {
                    place,
                    edit: Edit::Add { text, spot },
                });
            }
        }
        at += 1;
    }
    Some(edits)
}

/// Whether no other line before or after the change reads the same as `line`
/// once their "- " is left out.
fn only_one_reads_so(line: &str, change: &PersonalRulePlanChange) -> bool {
    let bare = |line: &str| -> String { line.trim().trim_start_matches("- ").to_string() };
    let line = bare(line);
    change
        .before
        .lines()
        .chain(change.after.lines())
        .filter(|other| bare(other) == line)
        .count()
        == 1
}

/// A removed rule without its "- ", unless another line reads the same then.
fn without_its_bullet<'a>(line: &'a str, change: &PersonalRulePlanChange) -> &'a str {
    let line = line.trim();
    match line.strip_prefix("- ") {
        Some(rest) if only_one_reads_so(line, change) => rest,
        _ => line,
    }
}

/// Both lines without the indentation and "- " they share. When that differs
/// it is part of the change, and when another line would read the same
/// without it, it says which one is meant: both are then shown as they are.
fn without_the_same_bullet<'a>(
    was: &'a str,
    now: &'a str,
    change: &PersonalRulePlanChange,
) -> (&'a str, &'a str) {
    let lead = |line: &'a str| {
        let text = line.trim_start();
        line.split_at(line.len() - text.strip_prefix("- ").unwrap_or(text).len())
    };
    let ((was_lead, was_text), (now_lead, now_text)) = (lead(was), lead(now));
    if was_lead == now_lead && only_one_reads_so(was, change) && only_one_reads_so(now, change) {
        (was_text, now_text)
    } else {
        (was, now)
    }
}
