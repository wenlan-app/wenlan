// SPDX-License-Identifier: Apache-2.0
//! A rule line a person or AI tool adds by hand to one tool's own rules file
//! goes to every tool without a question (UX-SKILL-10, UX-SKILL-20). Only a
//! plain list line that adds to the file and touches nothing else counts. The
//! Rules page and `wenlan rules review` name it afterwards, with Undo.

use std::collections::BTreeSet;

use anyhow::{Context, Result};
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
    /// The lines as the tool wrote them.
    pub lines: Vec<String>,
    /// Seconds since 1970.
    pub at: u64,
}

const ID: &str = "sent:rule:";
const ALREADY_UNDONE: &str = "This was already undone.";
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
        || card.paths.len() != 1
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
    if manifest.master.overrides.contains_key(target)
        || manifest
            .scope_reviews
            .values()
            .any(|review| review.path == *path)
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
            lines,
            at: now(),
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
/// first.
pub(super) fn shared_lines(manifest: &Manifest) -> Vec<RuleLinesSharedLine> {
    let now = now();
    manifest
        .shared_rule_lines
        .iter()
        .rev()
        .filter(|shared| now.saturating_sub(shared.at) < super::tool_change::LISTED_FOR)
        .filter(|shared| without_lines(&manifest.master.shared, &shared.lines).is_some())
        .map(|shared| RuleLinesSharedLine {
            id: shared.id.clone(),
            tool: shared.tool.clone(),
            tools: shared.tools.clone(),
            lines: shared.lines.clone(),
            at: shared.at,
        })
        .collect()
}

/// `text` without one occurrence of each line, or None when one is gone.
fn without_lines(text: &str, lines: &[String]) -> Option<String> {
    let mut kept: Vec<&str> = text.split_inclusive('\n').collect();
    for line in lines {
        let at = kept
            .iter()
            .rposition(|kept| kept.trim_end() == line.trim_end())?;
        kept.remove(at);
    }
    Some(kept.concat())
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
    format!(
        "{} added {noun}: {lines} Wenlan shared {it} with {}.",
        shared.tool,
        shared.tools.join(", ")
    )
}

/// How a person undoes it from the terminal.
fn undo_hint(shared: &Shared) -> String {
    format!("To undo: `wenlan rules review {}`.", shared.id)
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
            match self.share_one(&card, &target, shared, &sync) {
                Ok(report) => {
                    result.answered = true;
                    result.written.extend(report.0);
                    result.notes.push(report.1);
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

    /// Answer `card` for all tools, with the rule history naming the tool.
    /// The record for Undo is saved first; one without its share is never
    /// listed, a share without its record could not be undone.
    fn share_one(
        &self,
        card: &str,
        target: &str,
        shared: Shared,
        sync: impl Fn(&FileRoot, &mut Manifest) -> Result<RulesSyncReport>,
    ) -> Result<(Vec<String>, (String, String))> {
        let id = shared.id.clone();
        let note = (said(&shared), undo_hint(&shared));
        self.change_shared(|manifest| {
            let now = now();
            manifest
                .shared_rule_lines
                .retain(|old| now.saturating_sub(old.at) < super::tool_change::LISTED_FOR);
            // The same card shared twice by two callers keeps one record.
            if manifest
                .shared_rule_lines
                .iter()
                .all(|old| old.id != shared.id)
            {
                manifest.shared_rule_lines.push(shared);
            }
        })?;
        let reviewed = self.review_as(
            &PullbackDecision {
                id: card.to_owned(),
                action: PullbackAction::AllTools,
                file: None,
            },
            MasterChangeOrigin::ToolEdit(target),
            sync,
        );
        match reviewed {
            Ok(report) => Ok((report.written, note)),
            Err(error) => {
                // A record stays while its lines are in the shared rules: another
                // caller's share of the same card may be the one that wrote them.
                let _ = self.change_shared(|manifest| {
                    let master = manifest.master.shared.clone();
                    manifest
                        .shared_rule_lines
                        .retain(|old| old.id != id || without_lines(&master, &old.lines).is_some());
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
            .context(ALREADY_UNDONE)?;
        let shared = manifest.shared_rule_lines[at].clone();
        let before = manifest.clone();
        let next = without_lines(&manifest.master.shared, &shared.lines).context(CHANGED_SINCE)?;
        manifest.master.shared = next;
        manifest.shared_rule_lines.remove(at);
        super::personal_rules::checkpoint_master_change(self, &mut manifest, before, true)?;
        sync(&root, &mut manifest)?;
        Ok(SkillUpdateTaken {
            name: shared
                .lines
                .iter()
                .map(|line| rule_text(line))
                .collect::<Vec<_>>()
                .join("; "),
            to: shared.tool,
            tools: shared.tools,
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

    #[test]
    fn ux_skill_10_undo_says_already_undone_or_changed_since() {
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
        assert_eq!(
            undo(&f, &id).unwrap_err().to_string(),
            "This was already undone."
        );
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
