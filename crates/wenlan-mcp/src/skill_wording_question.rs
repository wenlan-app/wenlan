// SPDX-License-Identifier: Apache-2.0
//! The question box about a skill two of the person's tools changed
//! differently: both wordings, and a pick between them (UX-SKILL-53).

use wenlan_types::rulesync_skill::{AiToolWaitingSkill, SkillPick, SkillWording};
use wenlan_types::text_change::{TextChange, TextChanges};

use super::{join_names, shows_whole};

const KEEP_OWN: &str = "Keep each tool's own";

fn tools_of(wording: &SkillWording) -> String {
    let names: Vec<String> = wording
        .tools
        .iter()
        .map(|tool| tool.display_name().to_owned())
        .collect();
    join_names(&names)
}

fn quoted(sentences: &[String]) -> String {
    let quoted: Vec<String> = sentences.iter().map(|one| format!("“{one}”")).collect();
    quoted.join(" ")
}

/// The words to ask with, or `None` when the box would cut them.
pub(crate) fn question(skill: &AiToolWaitingSkill, opens: &str) -> Option<String> {
    if skill.wordings.len() < 2 || skill.tools.is_empty() {
        return None;
    }
    let mut lines = vec![format!(
        "{opens}{} reads differently in your tools. Which wording for all?",
        skill.name
    )];
    for (at, wording) in skill.wordings.iter().enumerate() {
        // Anything it would leave out is answered in Wenlan.
        if wording.more > 0 || !wording.other_files.is_empty() {
            return None;
        }
        let newer = if at == 0 { " (newer)" } else { "" };
        let says = match (wording.says.as_slice(), wording.lacks.as_slice()) {
            ([], []) => return None,
            ([], lacks) => format!("without {}", quoted(lacks)),
            (says, _) => quoted(says),
        };
        lines.push(format!("{}{newer}: {says}", tools_of(wording)));
    }
    let every = format!("all {} tools that have it", skill.tools.len());
    // The names of many tools leave no room for the wordings.
    [join_names(&skill.tools), every]
        .into_iter()
        .flat_map(|reached| {
            let reaches = format!("Your pick becomes the text in {reached}.");
            ["\n", " "].map(|between| format!("{}{between}{reaches}", lines.join(between)))
        })
        .find(|asked| shows_whole(asked))
}

/// The answers the box offers, in the order of the wordings.
pub(crate) fn choices(skill: &AiToolWaitingSkill) -> Vec<(String, SkillPick)> {
    let uses = skill.wordings.iter().filter_map(|wording| {
        let tool = *wording.tools.first()?;
        let label = format!("Use the one in {}", tools_of(wording));
        Some((label, SkillPick::Use { tool }))
    });
    uses.chain([(KEEP_OWN.to_owned(), SkillPick::KeepOwn)])
        .collect()
}

/// What a pick changed, for the card: the other wording's words, then the
/// picked one's.
pub(crate) fn changed(skill: &AiToolWaitingSkill, pick: SkillPick) -> Option<TextChanges> {
    let SkillPick::Use { tool } = pick else {
        return None;
    };
    let is_picked = |wording: &&SkillWording| wording.tools.contains(&tool);
    let picked = skill.wordings.iter().find(is_picked)?;
    let other = skill.wordings.iter().find(|one| !is_picked(one))?;
    let words = |one: &SkillWording| (!one.says.is_empty()).then(|| one.says.join(" "));
    Some(TextChanges {
        count: 1,
        shown: vec![TextChange {
            old: words(other),
            new: words(picked),
        }],
        ..TextChanges::default()
    })
}
