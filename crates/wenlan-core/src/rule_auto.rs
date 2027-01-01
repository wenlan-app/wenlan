// SPDX-License-Identifier: Apache-2.0
//! Rules Wenlan applies by itself and tells the person after, with Undo
//! (UX-SKILL-51). This module is the pure part: the record of each change and
//! the decision on which lines may go. It never reads or writes anything.
//!
//! Two promises are kept here and nowhere else:
//!
//! - a line the person wrote, confirmed or edited is never removed or
//!   reworded by Wenlan, and a line the person's own line already covers adds
//!   nothing;
//! - what the person undid stays undone: its text and its memory are
//!   remembered, so a later pass does not put it back or propose it again.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use wenlan_types::personal_rules::PersonalRuleOrigin;

use crate::skill_grow::normalized;

/// The confirmer and proposer written on a line Wenlan applied. Never
/// `person`.
pub const WENLAN: &str = "wenlan";

/// The confirmer of a line the person confirmed.
pub const PERSON: &str = "person";

/// Prefix of the memory id that names an AI tool's whole change (a hash of
/// its new texts), so a change the person undid is not applied again.
pub const AI_RULES_MEMORY: &str = "ai-rules:";

/// How many changes are kept for the result line and for Undo.
pub const KEEP_CHANGES: usize = 50;

/// How many held changes are kept for Undo.
pub const MOST_HELD_CHANGES: usize = 1_000;

/// How long a change shows as a result line, in seconds (7 days).
pub const SHOWN_FOR_SECS: i64 = 7 * 24 * 60 * 60;

/// Where an applied line goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoTarget {
    /// The person's shared rules.
    Shared,
    /// A read-when-needed rule.
    ReadWhenNeeded { name: String },
    /// A line kept for one Space.
    SpaceLine { space_id: String },
    /// Lines of Spaces' rules pages Wenlan keeps out of the tools because
    /// nothing shows they are the person's (UX-SKILL-51): one record for
    /// every Space, so there is one line and one Undo.
    SpaceLines,
    /// A change an AI tool proposed to the person's rules, applied as one
    /// whole new text in every layer it names (UX-SKILL-36, UX-CHAT-19).
    /// `layers` keep each layer's text before and after, so Undo puts back
    /// only those layers, and only while each still reads as the change left it.
    AiRules {
        /// The app or tool's own name; empty when it gave none.
        app: String,
        /// The id of the plan the change was held under (a web suggestion's
        /// card), so Undo can settle that suggestion's record.
        card: String,
        layers: Vec<AiLayerChange>,
    },
}

/// One layer of the person's rules an AI tool's change rewrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiLayerChange {
    pub layer: wenlan_types::personal_rules::PersonalRuleLayer,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoOp {
    Add,
    Remove,
}

impl AutoOp {
    pub fn inverse(self) -> Self {
        match self {
            Self::Add => Self::Remove,
            Self::Remove => Self::Add,
        }
    }
}

/// Who asked for the change. Never the person: what the person asks for is
/// confirmed, not applied by Wenlan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoCaller {
    /// The one-time pass over lines that pages made before this rule.
    Cleanup,
    /// The night pass over a Space's pages.
    SpaceNight,
    /// The weekly pass over what the person told their tools.
    WeeklyRetro,
    /// An AI tool the person uses proposed it.
    AiTool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoState {
    /// Written to the person's rules.
    Applied,
    /// Held back: a tool's file needs review first. Retried until it clears.
    Waiting,
    /// The person took it back.
    Undone,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoLine {
    pub text: String,
    /// Wenlan chose these words. Only such a line may be reworded by Wenlan.
    #[serde(default)]
    pub wenlan_worded: bool,
    /// The person wrote, saved or edited this line on its page, so it is
    /// theirs wherever it appears.
    #[serde(default)]
    pub person_made: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    /// The line's position on its page, counted from 1.
    #[serde(default)]
    pub line: usize,
    /// The line as its page words it, when that differs from `text`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<String>,
    /// The preference or lesson it came from, as `preference:<id>` or
    /// `lesson:<id>`. Plain memories behind other lines are not kept here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memory_ids: Vec<String>,
    /// The separate conversations behind it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub session_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoChange {
    pub id: String,
    /// Unix seconds.
    pub at: i64,
    pub caller: AutoCaller,
    pub op: AutoOp,
    pub target: AutoTarget,
    pub lines: Vec<AutoLine>,
    pub state: AutoState,
    /// The person said yes to it, so it is no news to them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub said_yes: bool,
    /// Tools whose file needed review, so the line reaches them once it is
    /// answered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_tools: Vec<String>,
}

impl AutoChange {
    /// Whether the person still sees this change as a result line.
    pub fn shown(&self, now: i64) -> bool {
        self.state == AutoState::Applied && now - self.at < SHOWN_FOR_SECS
    }

    /// The texts and memories this change's undo must remember.
    pub fn remembered(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        let texts = self
            .lines
            .iter()
            .map(|line| normalized(&line.text))
            .filter(|text| !text.is_empty())
            .collect();
        let memories = self
            .lines
            .iter()
            .flat_map(|line| line.memory_ids.iter().cloned())
            // Only a preference or a lesson the weekly pass wrote is
            // remembered by its memory: a plain memory also backs other
            // lines, which must not be blocked.
            .filter(|memory| {
                memory.starts_with("preference:")
                    || memory.starts_with("lesson:")
                    || memory.starts_with(AI_RULES_MEMORY)
            })
            .collect();
        (texts, memories)
    }
}

/// Why a line was left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// The person undid this line before.
    Undone,
    /// A line of the person's own already says it.
    Covered,
    /// The person's line: Wenlan never removes it.
    PersonsLine,
    /// A line of Wenlan's own already says it: nothing to write.
    AlreadyThere,
    /// An earlier line of this change says the same.
    Repeat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub line: AutoLine,
    /// `None` when the line goes.
    pub skip: Option<Skip>,
}

/// Whether a shared line's record makes it the person's: they wrote it, saved
/// it, edited it or confirmed it. A line Wenlan applied names `wenlan` and is
/// not.
pub fn origin_is_the_persons(origin: Option<&PersonalRuleOrigin>) -> bool {
    origin.is_some_and(|origin| {
        origin.confirmer.as_deref() == Some(PERSON) || origin.author.is_some()
    })
}

/// Whether a shared line's record says Wenlan applied it.
pub fn is_wenlans(origin: Option<&PersonalRuleOrigin>) -> bool {
    origin.is_some_and(|origin| {
        origin.confirmer.as_deref() == Some(WENLAN) && origin.author.is_none()
    })
}

/// The normalized words of one shared-rules line, without its bullet.
pub fn text_of(line: &str) -> String {
    let line = line.trim();
    normalized(line.strip_prefix("- ").unwrap_or(line))
}

/// Which of `lines` may go. `current` is the shared rules as they are now,
/// each line with its record.
pub fn decide(
    lines: &[AutoLine],
    current: &[(String, Option<PersonalRuleOrigin>)],
    undone: &BTreeSet<String>,
    op: AutoOp,
) -> Vec<Decision> {
    let mut seen = BTreeSet::new();
    lines
        .iter()
        .map(|line| {
            let key = normalized(&line.text);
            let matching = |persons: bool| {
                current.iter().any(|(text, origin)| {
                    text_of(text) == key && origin_is_the_persons(origin.as_ref()) == persons
                })
            };
            let skip = match op {
                AutoOp::Add => {
                    if undone.contains(&key)
                        || line.memory_ids.iter().any(|memory| undone.contains(memory))
                    {
                        Some(Skip::Undone)
                    } else if matching(true) {
                        // Said by a line of theirs already: nothing to add.
                        Some(Skip::Covered)
                    } else if matching(false) {
                        Some(Skip::AlreadyThere)
                    } else if !seen.insert(key) {
                        Some(Skip::Repeat)
                    } else {
                        None
                    }
                }
                AutoOp::Remove => {
                    // A shared line Wenlan did not apply itself (the person's,
                    // or one whose record says nothing) is never taken out.
                    let not_wenlans = current
                        .iter()
                        .any(|(text, origin)| text_of(text) == key && !is_wenlans(origin.as_ref()));
                    if line.person_made || not_wenlans {
                        Some(Skip::PersonsLine)
                    } else if !seen.insert(key) {
                        Some(Skip::Repeat)
                    } else {
                        None
                    }
                }
            };
            Decision {
                line: line.clone(),
                skip,
            }
        })
        .collect()
}

/// The lines of `decisions` that go.
pub fn going(decisions: &[Decision]) -> Vec<AutoLine> {
    decisions
        .iter()
        .filter(|decision| decision.skip.is_none())
        .map(|decision| decision.line.clone())
        .collect()
}

/// Whether Wenlan may change the words of a line: only one it worded itself
/// and the person has not made theirs.
pub fn may_reword(line: &AutoLine, origin: Option<&PersonalRuleOrigin>) -> bool {
    line.wenlan_worded && !line.person_made && !origin_is_the_persons(origin)
}

/// Keep the newest held and other changes within their separate limits.
pub fn trimmed(mut changes: Vec<AutoChange>, shared: &BTreeSet<String>) -> Vec<AutoChange> {
    let held = |change: &AutoChange| {
        change.state == AutoState::Applied
            && (change.target == AutoTarget::SpaceLines
                || (change.op == AutoOp::Remove
                    && !matches!(change.target, AutoTarget::AiRules { .. })
                    && change
                        .lines
                        .iter()
                        .any(|line| !shared.contains(&normalized(&line.text)))))
    };
    let held_count = changes.iter().filter(|change| held(change)).count();
    let mut drop_held = held_count.saturating_sub(MOST_HELD_CHANGES);
    let mut drop_other = (changes.len() - held_count).saturating_sub(KEEP_CHANGES);
    changes.retain(|change| {
        let drop = if held(change) {
            &mut drop_held
        } else {
            &mut drop_other
        };
        if *drop > 0 {
            *drop -= 1;
            false
        } else {
            true
        }
    });
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use wenlan_types::personal_rules::PersonalRuleLayer;

    #[test]
    fn trimmed_keeps_active_holds_and_evicts_oldest_other_change() {
        let hold = AutoChange {
            id: "hold".into(),
            at: 0,
            caller: AutoCaller::Cleanup,
            op: AutoOp::Add,
            target: AutoTarget::SpaceLines,
            lines: Vec::new(),
            state: AutoState::Applied,
            said_yes: false,
            skipped_tools: Vec::new(),
        };
        let mut changes = vec![hold.clone()];
        changes.extend((0..=KEEP_CHANGES).map(|i| AutoChange {
            id: i.to_string(),
            target: AutoTarget::Shared,
            ..hold.clone()
        }));
        let kept = trimmed(changes, &BTreeSet::new());
        assert_eq!(kept.len(), KEEP_CHANGES + 1);
        assert_eq!(kept[0], hold);
        assert_eq!(kept[1].id, "1");
        let holds = (0..=MOST_HELD_CHANGES)
            .map(|i| AutoChange {
                id: i.to_string(),
                ..hold.clone()
            })
            .collect();
        let kept = trimmed(holds, &BTreeSet::new());
        assert_eq!(kept.len(), MOST_HELD_CHANGES);
        assert_eq!(kept[0].id, "1");
        assert_eq!(kept.last().unwrap().id, MOST_HELD_CHANGES.to_string());
    }

    fn line(text: &str) -> AutoLine {
        AutoLine {
            text: text.into(),
            wenlan_worded: false,
            person_made: false,
            page_id: None,
            line: 0,
            source_text: String::new(),
            rule_id: None,
            memory_ids: Vec::new(),
            session_ids: Vec::new(),
        }
    }

    fn origin(author: Option<&str>, confirmer: Option<&str>) -> Option<PersonalRuleOrigin> {
        Some(PersonalRuleOrigin {
            author: author.map(Into::into),
            proposer: Some("Wenlan pages".into()),
            confirmer: confirmer.map(Into::into),
            layer: PersonalRuleLayer::Shared,
            time: None,
            pages: Vec::new(),
            kept_shared: false,
        })
    }

    #[test]
    fn a_line_the_person_undid_or_whose_memory_they_undid_is_not_added_again() {
        let undone = BTreeSet::from([normalized("Keep commits small."), "preference:m1".into()]);
        let mut by_memory = line("Another wording.");
        by_memory.memory_ids = vec!["preference:m1".into()];
        let out = decide(
            &[line("keep commits small"), by_memory, line("Use pnpm.")],
            &[],
            &undone,
            AutoOp::Add,
        );
        assert_eq!(out[0].skip, Some(Skip::Undone));
        assert_eq!(out[1].skip, Some(Skip::Undone));
        assert_eq!(out[2].skip, None);
    }

    #[test]
    fn only_a_preference_memory_is_remembered_by_an_undo() {
        let mut backed = line("Backed by a plain memory.");
        backed.memory_ids = vec!["mem_plain".into(), "preference:m1".into()];
        let change = AutoChange {
            id: "a".into(),
            at: 1,
            caller: AutoCaller::Cleanup,
            op: AutoOp::Add,
            target: AutoTarget::Shared,
            lines: vec![backed],
            state: AutoState::Applied,
            said_yes: false,
            skipped_tools: Vec::new(),
        };
        let (_, memories) = change.remembered();
        assert_eq!(memories, BTreeSet::from(["preference:m1".to_owned()]));
    }

    #[test]
    fn a_line_the_persons_own_line_already_covers_adds_nothing() {
        let current = vec![
            (
                "- Keep commits small.\n".to_owned(),
                origin(None, Some("person")),
            ),
            ("- Use pnpm.\n".to_owned(), origin(None, Some("wenlan"))),
        ];
        let out = decide(
            &[
                line("Keep commits small"),
                line("Use pnpm."),
                line("Use pnpm."),
            ],
            &current,
            &BTreeSet::new(),
            AutoOp::Add,
        );
        assert_eq!(out[0].skip, Some(Skip::Covered));
        // A line Wenlan applied is not the person's, so it does not "cover",
        // but there is nothing to write either.
        assert_eq!(out[1].skip, Some(Skip::AlreadyThere));
        assert_eq!(out[2].skip, Some(Skip::AlreadyThere));
    }

    #[test]
    fn a_line_the_person_wrote_confirmed_or_edited_is_never_removed() {
        let current = vec![
            ("- Wrote it.\n".to_owned(), origin(Some("person"), None)),
            ("- Confirmed it.\n".to_owned(), origin(None, Some("person"))),
            ("- Page made it.\n".to_owned(), origin(None, Some("wenlan"))),
        ];
        let mut edited = line("Edited on its page.");
        edited.person_made = true;
        let out = decide(
            &[
                line("Wrote it."),
                line("Confirmed it."),
                edited,
                line("Page made it."),
            ],
            &current,
            &BTreeSet::new(),
            AutoOp::Remove,
        );
        let skips: Vec<_> = out.iter().map(|d| d.skip).collect();
        assert_eq!(
            skips,
            [
                Some(Skip::PersonsLine),
                Some(Skip::PersonsLine),
                Some(Skip::PersonsLine),
                None
            ]
        );
        assert_eq!(going(&out).len(), 1);
    }

    #[test]
    fn only_a_line_wenlan_worded_may_be_reworded() {
        let mut ours = line("Wenlan's words.");
        ours.wenlan_worded = true;
        assert!(may_reword(&ours, origin(None, Some("wenlan")).as_ref()));
        assert!(!may_reword(&ours, origin(None, Some("person")).as_ref()));
        assert!(!may_reword(&line("Page words."), None));
        ours.person_made = true;
        assert!(!may_reword(&ours, None));
    }

    #[test]
    fn a_change_shows_for_seven_days_and_not_after_undo() {
        let mut change = AutoChange {
            id: "a".into(),
            at: 1_000,
            caller: AutoCaller::Cleanup,
            op: AutoOp::Add,
            target: AutoTarget::Shared,
            lines: vec![line("One.")],
            state: AutoState::Applied,
            said_yes: false,
            skipped_tools: Vec::new(),
        };
        assert!(change.shown(1_000 + SHOWN_FOR_SECS - 1));
        assert!(!change.shown(1_000 + SHOWN_FOR_SECS));
        change.state = AutoState::Undone;
        assert!(!change.shown(1_001));
        assert_eq!(AutoOp::Add.inverse(), AutoOp::Remove);
    }
}
