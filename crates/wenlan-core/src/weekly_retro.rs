// SPDX-License-Identifier: Apache-2.0
//! The weekly pass that turns repeats into rules (UX-SKILL-54). This is the
//! pure part: from what the nights kept and where each item happened again,
//! it names the lines Wenlan may apply by itself. It reads and writes
//! nothing; `rule_auto::decide` still removes what the person undid or
//! already said, and the server applies and tells the person after.
//!
//! The bar is the one a page's rule meets (`rule_evidence`): two or more
//! separate conversations, counted as `tool:external id`, so one chat
//! imported twice is one. A preference goes to the person's shared rules; a
//! tool problem or lesson goes to one rule the AI reads only when needed. A
//! preference the person already confirmed is a rule already.

use std::collections::BTreeSet;

use crate::rule_auto::AutoLine;
use crate::rule_evidence::Evidence;
use crate::skill_grow::normalized;

/// The read-when-needed rule that holds lessons and tool problems.
pub const LESSONS_RULE: &str = "lessons-from-past-work";

/// When the AI reads it: one plain line, never a count.
pub const LESSONS_WHEN: &str =
    "When you start work, or a tool or a step fails in a way that may have gone wrong before.";

/// When to read the rule `name`, for a rule the pass has to create. `None`
/// for any rule the pass does not own.
pub fn when_to_read(name: &str) -> Option<&'static str> {
    (name == LESSONS_RULE).then_some(LESSONS_WHEN)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetroKind {
    /// What the person asked their tools for.
    Preference,
    /// A tool problem or a lesson a night found.
    Lesson,
}

/// A kept item with where it happened, as the database holds it.
#[derive(Debug, Clone)]
pub struct RetroMemory {
    /// The memory's `source_id`.
    pub id: String,
    pub kind: RetroKind,
    pub text: String,
    /// The conversation it was first kept from, as `(tool, external id)`.
    /// `None` when none is known: it then counts for nothing by itself.
    pub first: Option<(String, String)>,
    /// Each other conversation it happened again in.
    pub again: Vec<(String, String)>,
    /// The person confirmed it: it is a rule already.
    pub confirmed: bool,
    /// Forgotten or replaced: it is not kept any more.
    pub forgotten: bool,
}

/// What the pass may apply, each part as lines for one target.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RetroLines {
    /// For the person's shared rules.
    pub preferences: Vec<AutoLine>,
    /// For the lessons rule.
    pub lessons: Vec<AutoLine>,
}

fn session_key(tool: &str, external_id: &str) -> Option<String> {
    let (tool, external_id) = (tool.trim(), external_id.trim());
    (!tool.is_empty() && !external_id.is_empty()).then(|| format!("{tool}:{external_id}"))
}

/// The separate conversations behind an item. An unknown one counts for
/// nothing.
pub fn evidence_of(memory: &RetroMemory) -> Evidence {
    let sessions: BTreeSet<String> = memory
        .first
        .iter()
        .chain(memory.again.iter())
        .filter_map(|(tool, id)| session_key(tool, id))
        .collect();
    Evidence {
        sessions,
        ..Evidence::default()
    }
}

/// One line of words: a rule is a single bullet.
fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.strip_prefix("- ").unwrap_or(&line).trim().to_owned()
}

fn line_of(memory: &RetroMemory, text: String, evidence: &Evidence) -> AutoLine {
    let preference = memory.kind == RetroKind::Preference;
    AutoLine {
        text,
        wenlan_worded: false,
        person_made: false,
        page_id: None,
        line: 0,
        source_text: String::new(),
        rule_id: preference.then(|| format!("preference:{}", memory.id)),
        // Both are remembered by their memory when undone, so a night that
        // rewords the item into a new memory does not bring it back.
        memory_ids: vec![format!(
            "{}:{}",
            if preference { "preference" } else { "lesson" },
            memory.id
        )],
        session_ids: evidence.sessions.iter().cloned().collect(),
    }
}

/// The lines that pass the bar: two or more separate conversations. No cap
/// and no quota: everything that passes goes.
pub fn retro_lines(memories: &[RetroMemory]) -> RetroLines {
    let mut out = RetroLines::default();
    let mut seen = BTreeSet::new();
    for memory in memories {
        if memory.forgotten || (memory.kind == RetroKind::Preference && memory.confirmed) {
            continue;
        }
        let text = one_line(&memory.text);
        // A heading or an empty line is not a rule.
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        // A line that may hold a secret is never written into a rules file.
        if !crate::rulesync_personal::credentials::credential_line_numbers(&text).is_empty() {
            continue;
        }
        let evidence = evidence_of(memory);
        if !evidence.passes() {
            continue;
        }
        // The same words twice in one pass are one line.
        if !seen.insert((memory.kind == RetroKind::Preference, normalized(&text))) {
            continue;
        }
        let line = line_of(memory, text, &evidence);
        match memory.kind {
            RetroKind::Preference => out.preferences.push(line),
            RetroKind::Lesson => out.lessons.push(line),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory(
        id: &str,
        kind: RetroKind,
        first: Option<(&str, &str)>,
        again: &[(&str, &str)],
    ) -> RetroMemory {
        RetroMemory {
            id: id.into(),
            kind,
            text: format!("Text of {id}."),
            first: first.map(|(t, e)| (t.into(), e.into())),
            again: again
                .iter()
                .map(|(t, e)| ((*t).into(), (*e).into()))
                .collect(),
            confirmed: false,
            forgotten: false,
        }
    }

    #[test]
    fn two_separate_conversations_pass_and_go_to_their_own_target() {
        let out = retro_lines(&[
            memory(
                "p",
                RetroKind::Preference,
                Some(("claude-code", "a")),
                &[("codex", "b")],
            ),
            memory(
                "l",
                RetroKind::Lesson,
                Some(("claude-code", "a")),
                &[("claude-code", "c")],
            ),
        ]);
        assert_eq!(out.preferences.len(), 1);
        assert_eq!(out.preferences[0].memory_ids, ["preference:p"]);
        assert_eq!(out.preferences[0].rule_id.as_deref(), Some("preference:p"));
        assert_eq!(out.preferences[0].session_ids, ["claude-code:a", "codex:b"]);
        assert_eq!(out.lessons.len(), 1);
        // A lesson is remembered by its memory too, as `lesson:<id>`.
        assert_eq!(out.lessons[0].memory_ids, ["lesson:l"]);
        assert_eq!(out.lessons[0].rule_id, None);
    }

    #[test]
    fn one_conversation_is_not_enough_and_a_chat_imported_twice_is_one() {
        let out = retro_lines(&[
            memory(
                "one",
                RetroKind::Preference,
                Some(("claude-code", "a")),
                &[],
            ),
            // The same chat recorded again under another session row.
            memory(
                "twice",
                RetroKind::Preference,
                Some(("claude-code", "a")),
                &[("claude-code", "a")],
            ),
        ]);
        assert_eq!(out, RetroLines::default());
    }

    #[test]
    fn a_lesson_with_no_known_session_counts_only_what_it_was_seen_in() {
        // Seen again in one conversation, first conversation unknown: one.
        let one = memory("l1", RetroKind::Lesson, None, &[("claude-code", "x")]);
        assert_eq!(retro_lines(&[one]), RetroLines::default());
        // Blank ids count for nothing, whatever their number.
        let blank = memory(
            "l2",
            RetroKind::Lesson,
            Some(("", "a")),
            &[("claude-code", ""), (" ", " ")],
        );
        assert_eq!(retro_lines(&[blank]), RetroLines::default());
        // Two conversations seen again, none known first: two.
        let two = memory(
            "l3",
            RetroKind::Lesson,
            None,
            &[("claude-code", "x"), ("codex", "y")],
        );
        assert_eq!(retro_lines(&[two]).lessons.len(), 1);
    }

    #[test]
    fn a_confirmed_preference_is_a_rule_already_and_a_forgotten_item_is_gone() {
        let mut confirmed = memory("c", RetroKind::Preference, Some(("a", "1")), &[("a", "2")]);
        confirmed.confirmed = true;
        let mut forgotten = memory("f", RetroKind::Lesson, Some(("a", "1")), &[("a", "2")]);
        forgotten.forgotten = true;
        assert_eq!(retro_lines(&[confirmed, forgotten]), RetroLines::default());
    }

    #[test]
    fn a_lesson_the_person_confirmed_still_goes_and_the_same_words_go_once() {
        let mut lesson = memory("l", RetroKind::Lesson, Some(("a", "1")), &[("a", "2")]);
        lesson.confirmed = true;
        let mut copy = memory("l2", RetroKind::Lesson, Some(("b", "1")), &[("b", "2")]);
        copy.text = "text   of l.".into();
        let out = retro_lines(&[lesson, copy]);
        assert_eq!(out.lessons.len(), 1);
    }

    #[test]
    fn a_line_with_a_secret_in_it_is_never_a_rule() {
        let mut m = memory("p", RetroKind::Preference, Some(("a", "1")), &[("a", "2")]);
        m.text = "Use the token ghp_abcdefghijklmnopqrstuvwxyz0123456789 for pushes.".into();
        assert_eq!(retro_lines(&[m]), RetroLines::default());
    }

    #[test]
    fn a_rule_is_one_plain_bullet() {
        let mut m = memory("p", RetroKind::Preference, Some(("a", "1")), &[("a", "2")]);
        m.text = "- Keep   replies\nshort.".into();
        assert_eq!(
            retro_lines(&[m.clone()]).preferences[0].text,
            "Keep replies short."
        );
        m.text = "# A heading".into();
        assert_eq!(retro_lines(&[m]), RetroLines::default());
    }
}
