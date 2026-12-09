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
const NOT_UNDOABLE: &str =
    "This rule was changed since, so it can no longer be undone here. Edit your rules to remove it";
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

/// A list item written as plain words: one rule, no hidden comment, no code.
fn plain_list_item(line: &str) -> bool {
    let text = line.trim_end_matches(['\r', '\n']);
    !text.contains("<!--")
        && !text.contains("-->")
        && !text.contains("```")
        && rule_groups(text)
            .iter()
            .map(|group| group.rules)
            .sum::<usize>()
            == 1
        && !text.trim().is_empty()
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
        .join(", ");
    format!(
        "{} added {lines}, and Wenlan shared it with {}. To undo: `wenlan rules review {}`.",
        shared.tool,
        shared.tools.join(", "),
        shared.id
    )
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
    ) -> Result<(Vec<String>, String)> {
        let id = shared.id.clone();
        let note = said(&shared);
        self.change_shared(|manifest| {
            let now = now();
            manifest
                .shared_rule_lines
                .retain(|old| now.saturating_sub(old.at) < super::tool_change::LISTED_FOR);
            manifest.shared_rule_lines.push(shared);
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
                let _ = self.change_shared(|manifest| {
                    manifest.shared_rule_lines.retain(|old| old.id != id);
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
            .context(NOT_UNDOABLE)?;
        let shared = manifest.shared_rule_lines[at].clone();
        let before = manifest.clone();
        let next = without_lines(&manifest.master.shared, &shared.lines).context(NOT_UNDOABLE)?;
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
