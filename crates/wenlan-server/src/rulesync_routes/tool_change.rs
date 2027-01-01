// SPDX-License-Identifier: Apache-2.0
//! A plain edit of a command or subagent made in one tool is sent to the
//! other tools that hold it, without a question (UX-SKILL-44). The
//! review list names it under what Wenlan did, with Undo: the other tools get
//! their earlier copy back and the edit stays in the tool it was made in.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use wenlan_core::{rulesync_personal_files::location_of, skill_registry};
use wenlan_types::rulesync::{
    PullbackAction, PullbackDecision, RulesReviewContent, RulesReviewItem, RulesSetupCode as Code,
    SkillUpdateTaken, ToolChangeSentLine,
};

use super::{
    inspect, personal_files, snapshot_has_credentials, BatchMode, Card, Draft, Kind, Manifest,
    Pending, Pullback, Setup, Snapshot,
};
use crate::rulesync_apply::ApplyOutcome;

/// A tool's edit Wenlan sent on by itself, with the copies it replaced.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
pub(super) struct Sent<Content = Vec<u8>> {
    pub id: String,
    /// The command or subagent, by its name.
    pub name: String,
    /// The tool the edit was made in.
    pub tool: String,
    /// The tools whose copy was replaced.
    pub tools: Vec<String>,
    /// Each replaced copy: its path, what Wenlan wrote and what was there.
    pub copies: Vec<(PathBuf, Snapshot<Content>, Snapshot<Content>)>,
    /// Seconds since 1970.
    pub at: u64,
}

const ID: &str = "sent:";
/// How long a sent edit stays listed.
pub(super) const LISTED_FOR: u64 = wenlan_types::rulesync::UNDO_KEPT_SECS;
const NOT_UNDOABLE: &str = "This change can no longer be undone";
const MOST_REFUSED: usize = 256;

/// Cards Wenlan tried to send and could not; they stay questions.
static REFUSED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// An undo of one of these lines, by the id the review list gave it.
pub(super) fn is_sent(id: &str) -> bool {
    id.starts_with(ID)
}

/// A review item that might be sent without a question: one tool changed one
/// command or subagent and did not delete it.
pub(super) fn may_send(item: &RulesReviewItem) -> bool {
    let RulesReviewContent::ToolEdit { card } = &item.content else {
        return false;
    };
    card.reason_code == Some(Code::PersonalFileEdit)
        && !super::personal_settings::is_proposal(&card.id)
        && card.files.len() == 1
        && card.removed.is_empty()
        && !REFUSED
            .lock()
            .is_ok_and(|refused| refused.contains(&card.id))
}

/// The edits Wenlan sent on lately and can still undo, newest first.
pub(super) fn sent_lines(manifest: &Manifest) -> Vec<ToolChangeSentLine> {
    let now = now();
    manifest
        .sent_tool_changes
        .iter()
        .rev()
        .filter(|sent| now.saturating_sub(sent.at) < LISTED_FOR)
        // Every tool still holds the copy Wenlan wrote.
        .filter(|sent| {
            sent.copies.iter().all(|(path, wrote, _)| {
                manifest
                    .delivered
                    .get(path)
                    .is_some_and(|delivery| delivery.delivered == *wrote)
            })
        })
        .map(|sent| ToolChangeSentLine {
            id: sent.id.clone(),
            undo_code: None,
            name: sent.name.clone(),
            tool: sent.tool.clone(),
            tools: sent.tools.clone(),
            from_ai_tool: false,
            from_library: false,
            added: false,
            answer: None,
            changes: None,
            all_changes: Vec::new(),
            other_files: Vec::new(),
            left_out: None,
            earlier: false,
            at: sent.at,
        })
        .collect()
}

/// `standup` for `.claude/commands/standup.md`.
fn item_name(path: &Path) -> String {
    path.file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
}

fn bytes(snapshot: &Snapshot) -> &[u8] {
    personal_files::file_bytes(snapshot).unwrap_or_default()
}

/// Whether the copy `after` adds or changes something a tool or the computer
/// would run, against the copy `before` at the same path.
fn runs_something_new(path: &Path, before: &Snapshot, after: &Snapshot) -> bool {
    let files = |snapshot| BTreeMap::from([(path.to_owned(), bytes(snapshot).to_vec())]);
    after.file_mode().is_some_and(|mode| mode.can_run())
        || skill_registry::is_runnable(&path.to_string_lossy(), bytes(after))
        || super::skill_update::adds_a_command(&files(before), &files(after))
}

/// What sending this card on would do, when it is a plain change: every
/// tool that holds the file gets the new text, at least one does, nothing
/// is created or removed, no tool that held the same text is left behind
/// or has its own version, and nothing new can run.
fn sendable(card: &Card, drafts: &[Draft], manifest: &Manifest) -> Option<Sent> {
    if card.wire.reason_code != Some(Code::PersonalFileEdit) || !card.wire.removed.is_empty() {
        return None;
    }
    let (path, plan) = card.share_plans.iter().next()?;
    if card.share_plans.len() != 1 || card.paths.len() != 1 {
        return None;
    }
    let draft = drafts.iter().find(|draft| draft.path == *path)?;
    let copies = plan.only_replaces()?;
    let delivered = &manifest.delivered.get(path)?.delivered;
    if snapshot_has_credentials(&draft.current)
        || runs_something_new(path, delivered, &draft.current)
        || copies
            .iter()
            .any(|op| runs_something_new(&op.path, &op.seen, &op.desired))
    {
        return None;
    }
    let replaced = || copies.iter().filter(|op| op.seen != op.desired);
    replaced().next()?;
    // A tool whose copy matched until this edit must get it too. One that
    // is passed over because the new text does not suit it would be left
    // behind without a word; a tool that never held this text is not.
    let item =
        |path: &Path| location_of(path).and_then(|spec| Some((spec.feature, spec.name_at(path)?)));
    let this = item(path)?;
    let left_behind = manifest.delivered.iter().any(|(peer, record)| {
        peer != path
            && matches!(record.kind, Kind::PersonalFile)
            && item(peer).as_ref() == Some(&this)
            && personal_files::file_bytes(&record.delivered)
                == personal_files::file_bytes(delivered)
            && !replaced().any(|op| op.path == *peer)
    });
    if left_behind {
        return None;
    }
    Some(Sent {
        id: format!("{ID}{}", card.wire.id),
        name: item_name(path),
        tool: personal_files::tool_at(path).to_owned(),
        tools: replaced()
            .map(|op| personal_files::tool_at(&op.path).to_owned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
        copies: replaced()
            .map(|op| (op.path.clone(), op.desired.clone(), op.seen.clone()))
            .collect(),
        at: now(),
    })
}

impl Setup {
    /// Send every plain tool edit on. The result says whether a card was
    /// answered and names the files that were written.
    pub(super) fn send_tool_changes(&self) -> Result<super::PlainEditsSent> {
        self.send_tool_changes_left_for(Duration::ZERO)
    }

    /// As [`Self::send_tool_changes`], for files nobody wrote to in the last
    /// `quiet`: the rest may still be being edited.
    pub(super) fn send_tool_changes_left_for(
        &self,
        quiet: Duration,
    ) -> Result<super::PlainEditsSent> {
        let found = {
            let _lock = self.lock_quick()?;
            let Some(manifest) = self.load_if_present()?.filter(|manifest| manifest.adopted) else {
                return Ok(super::PlainEditsSent::default());
            };
            let root = self.home_files()?;
            let Pullback { drafts, cards, .. } = inspect(&self.home, &self.data, &root, &manifest)?;
            cards
                .iter()
                .filter(|card| {
                    // A sync the person runs tries a refused one again; the
                    // background check does not repeat it every round.
                    quiet.is_zero()
                        || !REFUSED
                            .lock()
                            .is_ok_and(|refused| refused.contains(&card.wire.id))
                            && root.left_alone_for(&card.paths, quiet)
                })
                .map(|card| (card.wire.id.clone(), sendable(card, &drafts, &manifest)))
                .collect::<Vec<_>>()
        };
        let mut result = super::PlainEditsSent::default();
        for (card, proposal) in found {
            let taken = proposal
                .context("not a plain change")
                .and_then(|proposal| self.send(&card, proposal));
            match taken {
                Ok(written) => {
                    result.answered = true;
                    result.written.extend(written);
                }
                Err(error) => {
                    tracing::debug!(%error, "A tool's edit stays a question");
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

    /// Answer `card` for all tools. The record for Undo is saved first: one
    /// without its send is never listed, a send without its record could
    /// not be undone.
    fn send(&self, card: &str, sent: Sent) -> Result<Vec<String>> {
        let (id, paths) = (
            sent.id.clone(),
            sent.copies
                .iter()
                .map(|(path, ..)| path.clone())
                .collect::<BTreeSet<_>>(),
        );
        self.change_sent(|manifest| {
            let now = now();
            manifest
                .sent_tool_changes
                .retain(|old| now.saturating_sub(old.at) < LISTED_FOR);
            manifest.sent_tool_changes.push(sent);
        })?;
        let reviewed = self.review_using(
            &PullbackDecision {
                id: card.to_owned(),
                action: PullbackAction::AllTools,
                file: None,
            },
            |_, _| bail!("a command or subagent is written without a sync"),
        );
        let landed = reviewed.is_ok();
        let updated = self.change_sent(|manifest| {
            let holds = |record: &Sent| {
                record.copies.iter().all(|(path, wrote, _)| {
                    manifest
                        .delivered
                        .get(path)
                        .is_some_and(|delivery| delivery.delivered == *wrote)
                })
            };
            let keep = manifest
                .sent_tool_changes
                .iter()
                .map(|record| {
                    if record.id == id {
                        // Another read may have sent it while this one failed.
                        landed || holds(record)
                    } else {
                        // An older send of the same file is no longer what
                        // its tools hold once this one landed.
                        !landed || !record.copies.iter().any(|(path, ..)| paths.contains(path))
                    }
                })
                .collect::<Vec<_>>();
            let mut keep = keep.into_iter();
            manifest
                .sent_tool_changes
                .retain(|_| keep.next().unwrap_or(true));
        });
        match reviewed {
            Ok(report) => {
                if let Err(error) = updated {
                    tracing::warn!(%error, "could not update sent changes");
                }
                Ok(report.written)
            }
            Err(error) => {
                if let Err(error) = updated {
                    tracing::warn!(%error, "could not update sent changes");
                }
                Err(error)
            }
        }
    }

    fn change_sent(&self, change: impl FnOnce(&mut Manifest)) -> Result<()> {
        let _lock = self.lock()?;
        let mut manifest = self.load()?.context("Run wenlan rules adopt first")?;
        change(&mut manifest);
        self.save(&manifest)
    }

    /// Give the other tools back the copy they had. The edit stays in the
    /// tool it was made in.
    pub(super) fn undo_sent_change(&self, id: &str) -> Result<SkillUpdateTaken> {
        let _lock = self.lock()?;
        let root = self.home_files()?;
        let mut manifest = self.load()?.context("Run wenlan rules adopt first")?;
        self.recover(&root, &mut manifest)?;
        let at = manifest
            .sent_tool_changes
            .iter()
            .position(|sent| sent.id == id)
            .context(NOT_UNDOABLE)?;
        let sent = manifest.sent_tool_changes[at].clone();
        for (path, wrote, _) in &sent.copies {
            ensure!(
                root.read_personal_file(path, false)? == *wrote
                    && manifest
                        .delivered
                        .get(path)
                        .is_some_and(|delivery| delivery.delivered == *wrote),
                "{} changed its copy since, so {NOT_UNDOABLE}",
                personal_files::tool_at(path)
            );
        }
        let back = sent
            .copies
            .iter()
            .map(|(path, wrote, before)| {
                personal_files::operation(path, wrote.clone(), before.clone())
            })
            .collect::<Vec<Pending>>();
        for (path, status) in self.apply_batch(&root, &mut manifest, back, BatchMode::Review)? {
            ensure!(
                status == ApplyOutcome::Applied,
                "{} changed while it was put back. Run wenlan rules status --sync",
                path.display()
            );
        }
        manifest.sent_tool_changes.remove(at);
        self.save(&manifest)?;
        Ok(SkillUpdateTaken {
            name: sent.name,
            to: sent.tool,
            tools: sent.tools,
            waiting: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::rulesync_routes::tests::{
        fixture_rule_renderer, fixture_skill_renderer, pullback_file, review_file, Fixture,
    };

    const CLAUDE: &str = ".claude/commands/check.md";
    const CODEX: &str = ".codex/prompts/check.md";
    const CURSOR: &str = ".cursor/commands/check.md";

    fn lines(f: &Fixture) -> Vec<ToolChangeSentLine> {
        sent_lines(&f.setup.load().unwrap().unwrap())
    }

    /// Whether `path` is among the files a report says it wrote.
    fn wrote(written: &[String], path: &str) -> bool {
        written
            .iter()
            .any(|file| Path::new(file) == Path::new(path))
    }

    #[test]
    fn ux_skill_45_a_plain_skill_edit_in_one_tool_reaches_the_others_and_can_be_undone() {
        use crate::rulesync_registry as skills;

        let f = Fixture::new();
        let skill = |tool: &str| format!("{tool}/skills/example/SKILL.md");
        let first = "---\nname: example\ndescription: Fixture\n---\nReview the changes.\n";
        for tool in [".claude", ".codex", ".cursor"] {
            fs::create_dir_all(f.setup.home.join(tool).join("skills/example")).unwrap();
            f.write(&skill(tool), first);
        }
        f.adopt_from_plan();
        let send = || {
            skills::send_tool_edits(&f.setup, fixture_skill_renderer)
                .unwrap()
                .answered
        };
        let lines = || skills::sent_edit_lines(&f.setup.data).unwrap();
        let pending = || {
            let enrolled = f.setup.enrolled_target_ids().unwrap();
            skills::pending_skill_reviews(&f.setup, &enrolled).unwrap()
        };

        // An edit that adds a command the tool runs is still a question.
        f.write(&skill(".claude"), &format!("{first}Now: !`date`\n"));
        f.sync_with("");
        assert!(!send());
        assert_eq!(f.text(&skill(".codex")), first);
        assert_eq!(pending().len(), 1);
        // So is one that adds a file.
        f.write(&skill(".claude"), first);
        f.write(".claude/skills/example/notes.md", "More.\n");
        f.sync_with("");
        assert!(!send());
        assert_eq!(pending().len(), 1);
        assert!(!f.setup.home.join(".codex/skills/example/notes.md").exists());
        fs::remove_file(f.setup.home.join(".claude/skills/example/notes.md")).unwrap();

        // A plain edit goes to every tool that has the skill.
        let second = first.replace("Review ", "Compare ");
        f.write(&skill(".claude"), &second);
        f.sync_with("");
        assert!(skills::may_send_edit(&pending()[0]));
        assert!(send());
        assert_eq!(f.text(&skill(".codex")), second);
        assert_eq!(f.text(&skill(".cursor")), second);
        let synced = f.sync_with("");
        assert!(synced.blocked.is_empty(), "{synced:?}");
        assert!(pending().is_empty());
        let listed = lines();
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(
            (listed[0].name.as_str(), listed[0].tool.as_str()),
            ("example", "Claude Code")
        );
        assert_eq!(listed[0].tools, ["Codex", "Cursor"]);
        assert!(skills::is_sent_edit(&listed[0].id));

        // A tool that changed its copy since keeps it: undo is refused.
        f.write(&skill(".cursor"), "Mine now.\n");
        let undo = || skills::undo_sent_edit(&f.setup, &listed[0].id, fixture_skill_renderer);
        let refused = undo().unwrap_err();
        assert!(format!("{refused:#}").contains(NOT_UNDOABLE), "{refused:#}");
        assert_eq!(f.text(&skill(".codex")), second);
        f.write(&skill(".cursor"), &second);

        // Undo gives the other tools the earlier skill back; the edit stays
        // where it was made, and nothing asks about it afterwards.
        let undone = undo().unwrap();
        assert_eq!(undone.tools, ["Codex", "Cursor"]);
        assert_eq!(f.text(&skill(".claude")), second);
        assert_eq!(f.text(&skill(".codex")), first);
        assert_eq!(f.text(&skill(".cursor")), first);
        assert!(lines().is_empty());
        let synced = f.sync_with("");
        assert!(synced.blocked.is_empty(), "{synced:?}");
        assert!(pending().is_empty());
        assert_eq!(f.text(&skill(".codex")), first);
        assert!(undo().unwrap_err().to_string().contains(NOT_UNDOABLE));

        // The tool now has its own version: its next edit is a question.
        f.write(&skill(".claude"), &second.replace("Compare ", "Sort "));
        f.sync_with("");
        assert!(!send());
        assert_eq!(f.text(&skill(".codex")), first);
        assert_eq!(pending().len(), 1);
    }

    #[test]
    fn ux_ask_5_a_sent_skill_edit_is_told_until_a_card_showed_it_with_its_undo() {
        use crate::rulesync_registry as skills;
        use wenlan_types::untold::{Told, ToldRequest};

        let f = Fixture::new();
        let skill = |tool: &str| format!("{tool}/skills/example/SKILL.md");
        let first = "---\nname: example\ndescription: Fixture\n---\nReview the changes.\n";
        for tool in [".claude", ".codex"] {
            fs::create_dir_all(f.setup.home.join(tool).join("skills/example")).unwrap();
            f.write(&skill(tool), first);
        }
        f.adopt_from_plan();
        let second = first.replace("Review ", "Compare ");
        f.write(&skill(".claude"), &second);
        f.sync_with("");
        skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();

        let mut told = Told::default();
        let untold = |told: &Told| skills::untold_skills(&f.setup.data, told).unwrap();
        let found = untold(&told);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].line.name, "example");
        assert!(found[0].line.changes.is_some());
        let code = found[0].undo.code.clone();
        assert_eq!((&found[0].codes, found[0].not_shown), (&vec![code], 0));

        // Changed again before a card showed it: the words are the newest
        // ones, and the card can say that there was one more.
        let third = second.replace("Compare ", "Sort ");
        f.write(&skill(".claude"), &third);
        f.sync_with("");
        skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
        assert_eq!(f.text(&skill(".codex")), third);
        let found = untold(&told);
        assert_eq!((found.len(), found[0].not_shown), (1, 1), "{found:?}");
        let code = found[0].undo.code.clone();
        let shown = ToldRequest {
            until: None,
            codes: found[0].codes.clone(),
        };
        told.tell(shown, i64::try_from(found[0].line.at).unwrap());
        assert!(untold(&told).is_empty());

        let undo =
            |code: &str| skills::undo_saved_skill(&f.setup, code, fixture_skill_renderer).unwrap();
        assert_eq!(undo("nosuch"), None);
        assert_eq!(undo(&code), Some(()));
        assert_eq!(f.text(&skill(".codex")), second);
        assert_eq!(undo(&code), None);
        assert!(untold(&Told::default()).is_empty());
    }

    /// Each tool keeps its own blank lines after the front matter, so an
    /// edit of only those lines changes no other copy: it is taken without a
    /// question, and a plain edit names the files it wrote.
    #[test]
    fn ux_skill_45_an_edit_of_only_the_blank_line_after_the_front_matter_asks_nothing() {
        use crate::rulesync_registry as skills;

        let f = Fixture::new();
        let skill = |tool: &str| format!("{tool}/skills/example/SKILL.md");
        let first = "---\nname: example\ndescription: Fixture\n---\n\nReview the changes.\n";
        for tool in [".claude", ".codex", ".cursor"] {
            fs::create_dir_all(f.setup.home.join(tool).join("skills/example")).unwrap();
            f.write(&skill(tool), first);
        }
        f.adopt_from_plan();
        let pending = || {
            let enrolled = f.setup.enrolled_target_ids().unwrap();
            skills::pending_skill_reviews(&f.setup, &enrolled).unwrap()
        };

        let tight = first.replace("---\n\n", "---\n");
        f.write(&skill(".claude"), &tight);
        f.sync_with("");
        let sent = skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
        assert!(sent.answered);
        assert!(sent.written.is_empty(), "{:?}", sent.written);
        assert_eq!(f.text(&skill(".claude")), tight);
        assert_eq!(f.text(&skill(".codex")), first);
        assert_eq!(f.text(&skill(".cursor")), first);
        assert!(pending().is_empty());
        assert!(skills::sent_edit_lines(&f.setup.data).unwrap().is_empty());
        let synced = f.sync_with("");
        assert!(synced.blocked.is_empty(), "{synced:?}");
        assert!(synced.written.is_empty(), "{synced:?}");

        // A real edit still reaches the others, each keeping its blank line,
        // and the send names what it wrote.
        f.write(&skill(".claude"), &tight.replace("Review ", "Compare "));
        f.sync_with("");
        let sent = skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
        assert!(sent.answered);
        let second = first.replace("Review ", "Compare ");
        assert_eq!(f.text(&skill(".codex")), second);
        assert_eq!(f.text(&skill(".cursor")), second);
        for tool in [".codex", ".cursor"] {
            assert!(wrote(&sent.written, &skill(tool)), "{:?}", sent.written);
        }

        // A sync that sends the edit names those files too.
        f.write(&skill(".claude"), &tight.replace("Review ", "Check "));
        let blocked = f.sync_with("");
        assert!(!blocked.blocked.is_empty(), "{blocked:?}");
        let synced = super::super::sync_then_send(
            false,
            blocked,
            false,
            || skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap(),
            || Ok(f.sync_with("")),
        );
        assert!(synced.blocked.is_empty(), "{synced:?}");
        for tool in [".codex", ".cursor"] {
            assert!(wrote(&synced.written, &skill(tool)), "{synced:?}");
        }
    }

    /// A blank-line edit in a tool the edit was sent to is taken as the
    /// shared copy; the sent edit stays listed and can still be undone.
    #[test]
    fn ux_skill_45_a_sent_edit_can_be_undone_after_a_blank_line_edit_in_a_receiving_tool() {
        use crate::rulesync_registry as skills;

        let f = Fixture::new();
        let skill = |tool: &str| format!("{tool}/skills/example/SKILL.md");
        let first = "---\nname: example\ndescription: Fixture\n---\nReview the changes.\n";
        for tool in [".claude", ".codex", ".cursor"] {
            fs::create_dir_all(f.setup.home.join(tool).join("skills/example")).unwrap();
            f.write(&skill(tool), first);
        }
        f.adopt_from_plan();
        let send = || skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
        let lines = || skills::sent_edit_lines(&f.setup.data).unwrap();

        let second = first.replace("Review ", "Compare ");
        f.write(&skill(".claude"), &second);
        f.sync_with("");
        assert!(send().answered);
        assert_eq!(f.text(&skill(".codex")), second);
        assert_eq!(lines().len(), 1);

        // Codex gets a blank line after its front matter: nothing is asked.
        let loose = second.replace("---\nCompare", "---\n\nCompare");
        f.write(&skill(".codex"), &loose);
        f.sync_with("");
        let taken = send();
        assert!(taken.answered);
        assert!(taken.written.is_empty(), "{:?}", taken.written);
        let listed = lines();
        assert_eq!(listed.len(), 1, "{listed:?}");

        // Undo gives the earlier text back; Codex keeps its blank line.
        let undone =
            skills::undo_sent_edit(&f.setup, &listed[0].id, fixture_skill_renderer).unwrap();
        assert_eq!(undone.tools, ["Codex", "Cursor"]);
        assert_eq!(f.text(&skill(".claude")), second);
        assert_eq!(
            f.text(&skill(".codex")),
            first.replace("---\nReview", "---\n\nReview")
        );
        assert_eq!(f.text(&skill(".cursor")), first);
        assert!(lines().is_empty());
        let synced = f.sync_with("");
        assert!(synced.blocked.is_empty(), "{synced:?}");
        assert!(synced.written.is_empty(), "{synced:?}");
        let enrolled = f.setup.enrolled_target_ids().unwrap();
        assert!(skills::pending_skill_reviews(&f.setup, &enrolled)
            .unwrap()
            .is_empty());
    }

    fn folding_skill_renderer(
        renderer: &str,
        skills: &crate::rulesync_routes::SkillPackages,
    ) -> Result<wenlan_core::rulesync_skill::SkillFiles> {
        let mut out = fixture_skill_renderer(renderer, skills)?;
        for (path, bytes) in out.iter_mut() {
            if path.ends_with("SKILL.md") {
                let text = String::from_utf8(bytes.clone()).unwrap();
                let plain = text.replace("description: >-\n  Fixture\n", "description: Fixture\n");
                let text = if renderer == "cursor" {
                    plain.replace("description: Fixture\n", "description: >-\n  Fixture\n")
                } else {
                    plain
                };
                *bytes = text.into_bytes();
            }
        }
        Ok(out)
    }

    fn sync_folding(f: &Fixture) -> wenlan_types::rulesync::RulesSyncReport {
        let root = f.setup.home_files().unwrap();
        let _lock = f.setup.lock().unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        f.setup
            .sync_locked(
                &root,
                &mut manifest,
                &crate::skill_grow::tfl(&[]),
                fixture_rule_renderer,
                folding_skill_renderer,
            )
            .unwrap()
    }

    #[test]
    fn ux_skill_45_a_blank_line_edit_in_a_tool_with_its_own_front_matter_layout_asks_nothing() {
        use crate::rulesync_registry as skills;

        let f = Fixture::new();
        let skill = |tool: &str| format!("{tool}/skills/example/SKILL.md");
        let first = "---\nname: example\ndescription: Fixture\n---\n\nReview the changes.\n";
        for tool in [".claude", ".codex", ".cursor"] {
            fs::create_dir_all(f.setup.home.join(tool).join("skills/example")).unwrap();
            f.write(&skill(tool), first);
        }
        f.adopt_from_plan();
        // Cursor's copy gets its own front matter layout.
        let laid_out = sync_folding(&f);
        assert!(wrote(&laid_out.written, &skill(".cursor")), "{laid_out:?}");
        let cursor = f.text(&skill(".cursor"));
        assert_eq!(
            cursor,
            "---\nname: example\ndescription: >-\n  Fixture\n---\n\nReview the changes.\n"
        );

        // Only the blank line after the front matter is edited in Cursor.
        let tight = cursor.replace("---\n\n", "---\n");
        f.write(&skill(".cursor"), &tight);
        sync_folding(&f);
        let sent = skills::send_tool_edits(&f.setup, folding_skill_renderer).unwrap();
        assert!(sent.answered, "a blank-line edit must not stay a question");
        assert!(sent.written.is_empty(), "{:?}", sent.written);
        assert_eq!(f.text(&skill(".cursor")), tight);
        assert_eq!(f.text(&skill(".claude")), first);
        assert_eq!(f.text(&skill(".codex")), first);
        let enrolled = f.setup.enrolled_target_ids().unwrap();
        assert!(skills::pending_skill_reviews(&f.setup, &enrolled)
            .unwrap()
            .is_empty());
        assert!(skills::sent_edit_lines(&f.setup.data).unwrap().is_empty());

        // Later syncs are quiet.
        for _ in 0..2 {
            let synced = sync_folding(&f);
            assert!(synced.blocked.is_empty(), "{synced:?}");
            assert!(synced.written.is_empty(), "{synced:?}");
        }
        assert_eq!(f.text(&skill(".cursor")), tight);
    }

    #[test]
    fn ux_skill_45_a_trailing_body_edit_stays_a_question() {
        use crate::rulesync_registry as skills;
        let f = Fixture::new();
        let skill = |tool: &str| format!("{tool}/skills/example/SKILL.md");
        let first = "---\nname: example\ndescription: Fixture\n---\nBody.\n";
        for tool in [".claude", ".codex", ".cursor"] {
            fs::create_dir_all(f.setup.home.join(tool).join("skills/example")).unwrap();
            f.write(&skill(tool), first);
        }
        f.adopt_from_plan();
        f.write(&skill(".claude"), &format!("{first}\n"));
        f.sync_with("");
        let sent = skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
        assert!(!sent.answered, "edit must remain a question");
        assert!(sent.written.is_empty());
        assert!(
            !skills::pending_skill_reviews(&f.setup, &f.setup.enrolled_target_ids().unwrap())
                .unwrap()
                .is_empty()
        );
    }

    /// The real shape: most held skills came in at setup from one tool's
    /// folder. "Use in all tools" on such a skill copies it to the other
    /// tools as the same skill: the original is left byte for byte, nothing
    /// is held twice, and a later edit of the original reaches the others.
    #[test]
    fn ux_skill_42_use_in_all_tools_on_a_held_one_tool_skill_keeps_it_one_skill() {
        use crate::rulesync_registry as skills;

        let f = Fixture::new();
        let skill = |tool: &str| format!("{tool}/skills/solo/SKILL.md");
        let first = "---\nname: solo\ndescription: Fixture\n---\nReview the changes.\n";
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
        f.write(&skill(".claude"), first);
        f.adopt_from_plan();
        let held = |f: &Fixture| {
            let manifest = f.setup.load().unwrap().unwrap();
            let found: Vec<_> = manifest
                .master
                .skills
                .iter()
                .filter(|skill| skill.name == "solo")
                .cloned()
                .collect();
            assert_eq!(found.len(), 1, "one skill of the name: {found:?}");
            found[0].targets.clone()
        };
        assert_eq!(held(&f).len(), 1);

        // A name the setup does not hold is not this path's.
        assert!(!f
            .setup
            .share_one_skill("absent", &fixture_skill_renderer)
            .unwrap());
        assert!(f
            .setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap());
        assert_eq!(
            f.text(&skill(".claude")),
            first,
            "the original is only read"
        );
        assert!(f.setup.home.join(".agents/skills/solo/SKILL.md").is_file());
        assert!(f.setup.home.join(".cursor/skills/solo/SKILL.md").is_file());
        let targets = held(&f);
        assert!(
            targets.contains("codexcli") && targets.contains("cursor"),
            "{targets:?}"
        );
        assert!(skills::kept_skill_names(&f.setup.data).unwrap().is_empty());
        let synced = f.sync_with("");
        assert!(synced.blocked.is_empty(), "{synced:?}");
        // A second press has nothing left to do and says so by succeeding.
        assert!(f
            .setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap());

        // A plain edit of the original now reaches the other tools.
        let second = first.replace("Review ", "Compare ");
        f.write(&skill(".claude"), &second);
        f.sync_with("");
        assert!(
            skills::send_tool_edits(&f.setup, fixture_skill_renderer)
                .unwrap()
                .answered
        );
        assert!(f
            .text(".agents/skills/solo/SKILL.md")
            .contains("Compare the changes."));
        assert!(f
            .text(".cursor/skills/solo/SKILL.md")
            .contains("Compare the changes."));
        let synced = f.sync_with("");
        assert!(synced.blocked.is_empty(), "{synced:?}");
    }

    #[test]
    fn ux_skill_42_share_records_the_tool_with_a_real_source_folder() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.adopt_from_plan();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let skill = manifest
            .master
            .skills
            .iter_mut()
            .find(|skill| skill.name == "solo")
            .unwrap();
        skill.locations.insert("aaa-empty".into(), BTreeSet::new());
        f.setup.save(&manifest).unwrap();
        f.setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap();
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(manifest.skill_share_undo["solo"].source_tool, "claudecode");
    }

    #[test]
    fn ux_skill_42_undoing_auto_share_restores_one_tool_and_remembers_keep_only() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
        let source = "---\nname: solo\ndescription: Fixture\n---\nReview.\n";
        f.write(".claude/skills/solo/SKILL.md", source);
        f.adopt_from_plan();

        assert!(f
            .setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap());
        assert!(f.setup.home.join(".agents/skills/solo/SKILL.md").is_file());
        let manifest = f.setup.load().unwrap().unwrap();
        assert_eq!(
            crate::rulesync_routes::pending_skill_share_names_from_manifest(&manifest),
            ["solo"]
        );
        // A held-list refetch can rebuild the same Undo receipt from the
        // durable manifest record until the person answers it.
        assert_eq!(
            crate::rulesync_routes::pending_skill_share_names_from_manifest(&manifest),
            ["solo"]
        );
        let receipts =
            crate::rulesync_routes::held_skills::auto_share_receipts(&f.setup, &manifest);
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].name, "solo");
        assert_eq!(receipts[0].only_tool_id, "claudecode");
        assert!(receipts[0].complete, "{receipts:?}");
        assert_eq!(
            receipts[0].tools.len(),
            f.setup.enrolled_target_ids().unwrap().len(),
            "{receipts:?}"
        );
        assert!(
            f.setup
                .undo_one_skill_share("solo", &fixture_skill_renderer)
                .unwrap()
                == "claudecode"
        );
        assert_eq!(f.text(".claude/skills/solo/SKILL.md"), source);
        assert!(!f.setup.home.join(".agents/skills/solo").exists());
        assert!(!f.setup.home.join(".cursor/skills/solo").exists());

        let manifest = f.setup.load().unwrap().unwrap();
        assert!(
            crate::rulesync_routes::pending_skill_share_names_from_manifest(&manifest).is_empty()
        );
        assert!(manifest.skill_keep_only.contains("solo"));
        let skill = manifest
            .master
            .skills
            .iter()
            .find(|skill| skill.name == "solo")
            .unwrap();
        assert_eq!(skill.targets, BTreeSet::from(["claudecode".into()]));
        assert!(skill.locations.contains_key("claudecode"));
        assert!(!skill.locations.contains_key("codexcli"));
        assert!(!skill.locations.contains_key("cursor"));

        // Undo leaves the skill shareable: the person's own Use in all tools
        // copies it again, with nothing left over from the first share.
        assert!(
            manifest
                .backup
                .keys()
                .chain(manifest.delivered.keys())
                .all(|path| !path.starts_with(".agents/skills/solo")
                    && !path.starts_with(".cursor/skills/solo")),
            "{:?}",
            manifest.backup.keys().collect::<Vec<_>>()
        );
        assert!(f
            .setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap());
        assert!(f.setup.home.join(".agents/skills/solo/SKILL.md").is_file());
        assert!(f.setup.home.join(".cursor/skills/solo/SKILL.md").is_file());
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(!manifest.skill_keep_only.contains("solo"));
        // And that share can be undone again.
        f.setup
            .undo_one_skill_share("solo", &fixture_skill_renderer)
            .unwrap();
        assert!(!f.setup.home.join(".agents/skills/solo").exists());
    }

    /// A real setup's shared skill with folders inside (a license, scripts,
    /// tests, references) reached every tool, Undo left empty folders in
    /// each, and the share could never be made again.
    #[test]
    fn ux_skill_42_undo_of_a_skill_with_folders_removes_every_copy_and_can_share_again() {
        let f = Fixture::new();
        for tool in [
            ".gemini/config",
            ".copilot",
            ".cursor",
            ".config/opencode",
            ".config/muse",
        ] {
            fs::create_dir_all(f.setup.home.join(tool)).unwrap();
        }
        let source = "---\nname: hatch\ndescription: Hatch a pet.\n---\nRun the scripts.\n";
        let files = [
            ("SKILL.md", source),
            ("LICENSE.txt", "Licence.\n"),
            ("agents/openai.yaml", "name: hatch\n"),
            ("references/one.md", "One.\n"),
            ("references/two.md", "Two.\n"),
            ("scripts/hatch.py", "print('hatch')\n"),
            ("scripts/lib/util.py", "x = 1\n"),
            ("tests/test_hatch.py", "assert True\n"),
        ];
        for (path, text) in files {
            let path = f.setup.home.join(".codex/skills/hatch").join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        f.adopt_from_plan();
        assert!(f
            .setup
            .share_one_skill("hatch", &fixture_skill_renderer)
            .unwrap());
        let copies = [
            ".claude/skills/hatch",
            ".gemini/config/skills/hatch",
            ".copilot/skills/hatch",
            ".config/opencode/skills/hatch",
            ".config/muse/skills/hatch",
        ];
        for copy in copies {
            assert!(
                f.setup
                    .home
                    .join(copy)
                    .join("scripts/lib/util.py")
                    .is_file(),
                "{copy}"
            );
        }

        assert_eq!(
            f.setup
                .undo_one_skill_share("hatch", &fixture_skill_renderer)
                .unwrap(),
            "codexcli"
        );
        for copy in copies {
            assert!(!f.setup.home.join(copy).exists(), "{copy} is left behind");
        }
        for (path, text) in files {
            assert_eq!(f.text(&format!(".codex/skills/hatch/{path}")), text);
        }
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest.pending.is_empty());
        assert!(manifest.extension_paths.is_empty());
        let sync = f.sync_generated(&[]);
        assert!(sync.blocked.is_empty(), "{sync:?}");

        // The person's own Use in all tools brings it back to every tool.
        assert!(f
            .setup
            .share_one_skill("hatch", &fixture_skill_renderer)
            .unwrap());
        for copy in copies {
            assert!(
                f.setup
                    .home
                    .join(copy)
                    .join("tests/test_hatch.py")
                    .is_file(),
                "{copy}"
            );
        }
    }

    #[test]
    fn ux_skill_42_keep_only_on_unshared_single_tool_skill_is_persisted() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.adopt_from_plan();

        let target = f
            .setup
            .undo_one_skill_share("solo", &fixture_skill_renderer)
            .unwrap();
        assert_eq!(target, "claudecode");

        let manifest = f.setup.load().unwrap().unwrap();
        assert!(manifest.skill_keep_only.contains("solo"));
        assert!(!manifest.skill_share_undo.contains_key("solo"));
        assert!(!manifest.skill_share_reasons.contains_key("solo"));
        let skill = manifest
            .master
            .skills
            .iter()
            .find(|skill| skill.name == "solo")
            .unwrap();
        assert!(!skill.shared);
        assert_eq!(skill.targets, BTreeSet::from(["claudecode".into()]));
        assert!(f.setup.home.join(".claude/skills/solo/SKILL.md").is_file());
        assert!(!f.setup.home.join(".agents/skills/solo").exists());
    }

    #[test]
    fn ux_skill_42_keep_only_refuses_a_skill_in_multiple_tools() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".cursor/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(".cursor/AGENTS.md", "# Cursor rules\n");
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.write(
            ".cursor/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.adopt_from_plan();

        let error = f
            .setup
            .undo_one_skill_share("solo", &fixture_skill_renderer)
            .unwrap_err();
        assert!(
            error.to_string().contains("exactly one enabled tool"),
            "{error:#}"
        );
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(!manifest.skill_keep_only.contains("solo"));
        assert!(manifest.skill_share_undo.is_empty());
    }

    #[test]
    fn ux_skill_42_undo_expires_when_the_shared_skill_changes() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.adopt_from_plan();
        f.setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        let skill = manifest
            .master
            .skills
            .iter_mut()
            .find(|skill| skill.name == "solo")
            .unwrap();
        skill
            .files
            .insert("SKILL.md".into(), b"Updated skill".to_vec());
        f.setup.save(&manifest).unwrap();
        let error = f
            .setup
            .undo_one_skill_share("solo", &fixture_skill_renderer)
            .unwrap_err();
        assert!(
            error.to_string().contains("no longer be undone"),
            "{error:#}"
        );
        assert!(!f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .skill_share_undo
            .contains_key("solo"));
    }

    /// A tool connected later gets its copy in a second share. Undo takes back
    /// both shares, to the tool the skill came from.
    #[test]
    fn ux_skill_42_undo_covers_a_later_share_to_a_new_tool() {
        let f = Fixture::new();
        let skill = "---\nname: solo\ndescription: Fixture\n---\nReview.\n";
        fs::create_dir_all(f.setup.home.join(".codex/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".claude")).unwrap();
        f.write(".codex/skills/solo/SKILL.md", skill);
        f.adopt_from_plan();
        let share = || {
            f.setup
                .share_one_skill("solo", &fixture_skill_renderer)
                .unwrap()
        };
        share();
        assert!(f.setup.home.join(".claude/skills/solo/SKILL.md").exists());

        fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest
            .master
            .overlays
            .insert("cursor".into(), String::new());
        f.setup.save(&manifest).unwrap();
        f.sync_with("");
        share();
        assert!(f.setup.home.join(".cursor/skills/solo/SKILL.md").exists());

        f.setup
            .prune_stale_skill_share_undo(&fixture_skill_renderer)
            .unwrap();
        let kept = f
            .setup
            .undo_one_skill_share("solo", &fixture_skill_renderer)
            .unwrap();
        assert_eq!(kept, "codexcli");
        assert_eq!(f.text(".codex/skills/solo/SKILL.md"), skill);
        for tool in [".claude", ".cursor"] {
            assert!(!f.setup.home.join(tool).join("skills/solo").exists());
        }
        f.sync_with("");
        assert!(!f.setup.home.join(".cursor/skills/solo").exists());
    }

    #[test]
    fn ux_skill_42_stale_share_notice_is_pruned_after_skill_changes() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.adopt_from_plan();
        f.setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap();
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest
            .master
            .skills
            .iter_mut()
            .find(|skill| skill.name == "solo")
            .unwrap()
            .files
            .insert("SKILL.md".into(), b"Updated skill".to_vec());
        f.setup.save(&manifest).unwrap();
        f.setup
            .prune_stale_skill_share_undo(&fixture_skill_renderer)
            .unwrap();
        let manifest = f.setup.load().unwrap().unwrap();
        assert!(!manifest.skill_share_undo.contains_key("solo"));
        // The Undo is gone; where the person added the skill is not.
        assert!(manifest.skill_found_in["solo"].contains("claudecode"));
    }

    #[test]
    fn ux_skill_42_stale_share_notice_is_pruned_when_the_source_changes() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.adopt_from_plan();
        f.setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap();
        f.write(".claude/skills/solo/SKILL.md", "An edited original.\n");
        f.setup
            .prune_stale_skill_share_undo(&fixture_skill_renderer)
            .unwrap();
        assert!(!f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .skill_share_undo
            .contains_key("solo"));
        assert_eq!(
            f.text(".claude/skills/solo/SKILL.md"),
            "An edited original.\n"
        );
    }

    #[test]
    fn ux_skill_42_stale_share_notice_is_pruned_when_a_copy_changes() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.adopt_from_plan();
        f.setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap();
        f.write(".agents/skills/solo/SKILL.md", "A person's edit.\n");
        f.setup
            .prune_stale_skill_share_undo(&fixture_skill_renderer)
            .unwrap();
        assert!(!f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .skill_share_undo
            .contains_key("solo"));
        assert_eq!(f.text(".agents/skills/solo/SKILL.md"), "A person's edit.\n");
    }

    #[test]
    fn ux_skill_42_undo_refuses_a_copy_that_changed_after_share() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.adopt_from_plan();
        f.setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap();
        f.write(".agents/skills/solo/SKILL.md", "A person's edit.\n");

        let error = f
            .setup
            .undo_one_skill_share("solo", &fixture_skill_renderer)
            .unwrap_err();
        assert!(error.to_string().contains("changed in"), "{error:#}");
        assert_eq!(f.text(".agents/skills/solo/SKILL.md"), "A person's edit.\n");
        assert!(
            !f.setup
                .load()
                .unwrap()
                .unwrap()
                .skill_share_undo
                .contains_key("solo"),
            "stale Undo must disappear"
        );
        assert!(!f
            .setup
            .load()
            .unwrap()
            .unwrap()
            .skill_keep_only
            .contains("solo"));
    }

    /// A tool that already has its own skill under the name keeps it, and
    /// the press says why in plain words instead of copying nothing quietly.
    #[test]
    fn ux_skill_42_use_in_all_tools_says_why_a_held_skill_stays() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
        f.adopt_from_plan();
        fs::create_dir_all(f.setup.home.join(".cursor/skills/solo")).unwrap();
        f.write(".cursor/skills/solo/SKILL.md", "Mine, different.\n");
        let before = f.text(".cursor/skills/solo/SKILL.md");
        // The other tools get it; Cursor keeps its own and is not recorded.
        assert!(f
            .setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap());
        assert_eq!(f.text(".cursor/skills/solo/SKILL.md"), before);
        let manifest = f.setup.load().unwrap().unwrap();
        let solo = manifest
            .master
            .skills
            .iter()
            .find(|skill| skill.name == "solo")
            .unwrap();
        assert!(!solo.targets.contains("cursor"), "{:?}", solo.targets);
        assert!(solo.targets.len() > 1, "{:?}", solo.targets);

        // An original edited since the last sync is not copied anywhere.
        let g = Fixture::new();
        fs::create_dir_all(g.setup.home.join(".claude/skills/draft")).unwrap();
        fs::create_dir_all(g.setup.home.join(".cursor")).unwrap();
        g.write(
            ".claude/skills/draft/SKILL.md",
            "---\nname: draft\ndescription: Fixture\n---\nOne.\n",
        );
        g.adopt_from_plan();
        g.write(
            ".claude/skills/draft/SKILL.md",
            "---\nname: draft\ndescription: Fixture\n---\nTwo.\n",
        );
        let refused = g
            .setup
            .share_one_skill("draft", &fixture_skill_renderer)
            .unwrap_err();
        assert!(
            format!("{refused:#}")
                .contains("draft stays where it is: it changed since the last sync"),
            "{refused:#}"
        );
        assert!(!g.setup.home.join(".cursor/skills/draft").exists());
    }

    /// Another tool's own identical copy is left alone, and the press says
    /// so instead of reporting a copy it did not make.
    #[test]
    fn ux_skill_42_use_in_all_tools_leaves_a_tools_own_identical_copy() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
        let text = "---\nname: solo\ndescription: Fixture\n---\nReview.\n";
        f.write(".claude/skills/solo/SKILL.md", text);
        f.adopt_from_plan();
        let enrolled = f.setup.enrolled_target_ids().unwrap();
        let mut copies = 0;
        for target in wenlan_core::rulesync_personal::PERSONAL_TARGETS
            .iter()
            .filter(|target| enrolled.contains(target.id) && target.id != "claudecode")
        {
            let folder = f.setup.home.join(target.skills.destination).join("solo");
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("SKILL.md"), text).unwrap();
            copies += 1;
        }
        assert!(copies > 0);
        let refused = f
            .setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap_err();
        assert!(
            format!("{refused:#}").contains("already have their own copy"),
            "{refused:#}"
        );
    }

    /// Tools whose skills folder sits in a Git checkout get no copy from one
    /// press (no plan was shown): the press says so and writes nothing.
    #[test]
    fn ux_skill_42_use_in_all_tools_never_writes_into_a_git_checkout() {
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.adopt_from_plan();
        let enrolled = f.setup.enrolled_target_ids().unwrap();
        for target in wenlan_core::rulesync_personal::PERSONAL_TARGETS
            .iter()
            .filter(|target| enrolled.contains(target.id) && target.id != "claudecode")
        {
            let top = std::path::Path::new(target.skills.destination)
                .components()
                .next()
                .unwrap();
            fs::create_dir_all(f.setup.home.join(top).join(".git")).unwrap();
        }
        let refused = f
            .setup
            .share_one_skill("solo", &fixture_skill_renderer)
            .unwrap_err();
        assert!(
            format!("{refused:#}").contains("inside a Git checkout"),
            "{refused:#}"
        );
        assert!(!f.setup.home.join(".agents/skills/solo").exists());
    }

    /// The names "Use in all tools" hands on: a held one-tool skill is
    /// shared, a skill saved in Wenlan is refused rather than held twice,
    /// and a name Wenlan holds nothing for is left to the caller.
    #[test]
    fn ux_skill_42_use_in_all_tools_sorts_held_saved_and_unknown_names() {
        use crate::rulesync_registry as skills;
        use wenlan_types::rulesync_skill::{SavedSkillScope, SavedSkillTool};

        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        fs::create_dir_all(f.setup.home.join(".codex")).unwrap();
        f.write(
            ".claude/skills/solo/SKILL.md",
            "---\nname: solo\ndescription: Fixture\n---\nReview.\n",
        );
        f.adopt_from_plan();
        skills::keep_for_test(
            &f.setup,
            "kept",
            SavedSkillScope::Tool {
                tool: SavedSkillTool::ClaudeCode,
            },
            [(
                std::path::PathBuf::from("SKILL.md"),
                b"---\nname: kept\ndescription: Fixture\n---\nKept.\n".to_vec(),
            )]
            .into(),
        )
        .unwrap();
        let none = wenlan_types::skill_registry::SkillImportResult {
            imported: Vec::new(),
            failed: Vec::new(),
            now_in: Default::default(),
        };
        let (result, elsewhere) = crate::rulesync_routes::share_held_skills(
            &f.setup,
            none,
            vec!["solo".into(), "kept".into(), "fresh".into()],
            &fixture_skill_renderer,
        );
        assert_eq!(result.imported, ["solo"]);
        assert_eq!(elsewhere, ["fresh"]);
        assert_eq!(result.failed.len(), 1, "{:?}", result.failed);
        assert_eq!(result.failed[0].0, "kept");
        assert!(result.failed[0].1.starts_with("kept stays where it is: "));
    }

    #[test]
    fn ux_skill_45_an_edit_never_gives_the_skill_to_a_tool_without_it() {
        use crate::rulesync_registry as skills;

        let f = Fixture::new();
        let skill = |tool: &str| format!("{tool}/skills/example/SKILL.md");
        let first = "---\nname: example\ndescription: Fixture\n---\nLook at the changes.\n";
        for tool in [".claude", ".codex"] {
            fs::create_dir_all(f.setup.home.join(tool).join("skills/example")).unwrap();
            f.write(&skill(tool), first);
        }
        fs::create_dir_all(f.setup.home.join(".cursor/skills")).unwrap();
        f.adopt_from_plan();
        let quiet = || {
            let synced = f.sync_with("");
            assert!(synced.blocked.is_empty(), "{synced:?}");
            let enrolled = f.setup.enrolled_target_ids().unwrap();
            assert!(skills::pending_skill_reviews(&f.setup, &enrolled)
                .unwrap()
                .is_empty());
            assert!(!f.setup.home.join(skill(".cursor")).exists());
        };

        // The edit goes to the tool that has the skill. Cursor does not get
        // the skill and is not asked about it.
        let second = first.replace("Look ", "Stare ");
        f.write(&skill(".claude"), &second);
        f.sync_with("");
        assert!(
            skills::send_tool_edits(&f.setup, fixture_skill_renderer)
                .unwrap()
                .answered
        );
        assert_eq!(f.text(&skill(".codex")), second);
        quiet();
        let listed = skills::sent_edit_lines(&f.setup.data).unwrap();
        assert_eq!(listed[0].tools, ["Codex"]);

        // So does the next edit of the same skill.
        let third = second.replace("Stare ", "Glance ");
        f.write(&skill(".claude"), &third);
        f.sync_with("");
        assert!(
            skills::send_tool_edits(&f.setup, fixture_skill_renderer)
                .unwrap()
                .answered
        );
        assert_eq!(f.text(&skill(".codex")), third);
        quiet();
        let listed = skills::sent_edit_lines(&f.setup.data).unwrap();
        assert_eq!(listed.len(), 1, "{listed:?}");

        // Undo gives Codex the text before that edit, and Cursor nothing.
        skills::undo_sent_edit(&f.setup, &listed[0].id, fixture_skill_renderer).unwrap();
        assert_eq!(f.text(&skill(".codex")), second);
        assert_eq!(f.text(&skill(".claude")), third);
        quiet();
    }

    /// The journey a walk on a real setup failed: give a skill only one tool
    /// has to every tool, then edit the original.
    #[test]
    fn ux_skill_42_an_edit_to_the_original_after_use_in_all_tools_reaches_the_others() {
        use crate::rulesync_registry as skills;

        let f = Fixture::new();
        f.adopt_from_plan();
        let original = ".claude/skills/walk-note-probe/SKILL.md";
        let copy = ".agents/skills/walk-note-probe/SKILL.md";
        let text = "---\nname: walk-note-probe\ndescription: Write a note.\n---\n\nWrite two short lines.\n";
        fs::create_dir_all(f.setup.home.join(original).parent().unwrap()).unwrap();
        f.write(original, text);
        let pending = || {
            let enrolled = f.setup.enrolled_target_ids().unwrap();
            skills::pending_skill_reviews(&f.setup, &enrolled).unwrap()
        };

        // A name no tool has is refused, and nothing is written.
        f.sync_with("");
        let (none, elsewhere) =
            skills::share_tool_skills(&f.setup, vec!["absent".into()], fixture_skill_renderer);
        assert!(
            none.imported.is_empty() && none.failed.is_empty() && elsewhere == ["absent"],
            "{none:?}"
        );

        let (shared, _) = skills::share_tool_skills(
            &f.setup,
            vec!["walk-note-probe".into()],
            fixture_skill_renderer,
        );
        assert_eq!(shared.imported, ["walk-note-probe"], "{shared:?}");
        assert_eq!(f.text(copy), text);
        assert_eq!(f.text(original), text);
        let synced = f.sync_with("");
        assert!(
            synced.blocked.is_empty() && synced.proposals.is_empty(),
            "{synced:?}"
        );
        assert!(pending().is_empty());

        // The original is that tool's copy now: an edit there is an edit of
        // this skill and goes to the other tools, not a new skill.
        let edited = text.replace("two", "three");
        f.write(original, &edited);
        f.sync_with("");
        assert!(
            skills::send_tool_edits(&f.setup, fixture_skill_renderer)
                .unwrap()
                .answered
        );
        assert_eq!(f.text(copy), edited);
        assert_eq!(skills::sent_edit_lines(&f.setup.data).unwrap().len(), 1);
        let synced = f.sync_with("");
        assert!(synced.blocked.is_empty(), "{synced:?}");

        // An edit made in a copy goes back to the original the same way.
        let again = edited.replace("three", "four");
        f.write(copy, &again);
        f.sync_with("");
        assert!(
            skills::send_tool_edits(&f.setup, fixture_skill_renderer)
                .unwrap()
                .answered
        );
        assert_eq!(f.text(original), again);
        let edited = again;

        // Restore takes the copies away, also one the person edited, and
        // leaves the folder the skill came from, with what was last written.
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
        assert_eq!(f.text(original), edited);
        assert!(!f.setup.home.join(copy).exists());
    }

    #[test]
    fn ux_skill_42_removing_a_skill_given_to_all_tools_leaves_the_folder_it_came_from() {
        use crate::rulesync_registry as skills;

        // Restore may come before the removal was carried out.
        for restore_first in [false, true] {
            let f = Fixture::new();
            f.adopt_from_plan();
            let original = ".claude/skills/walk-note-probe/SKILL.md";
            let copy = ".agents/skills/walk-note-probe/SKILL.md";
            let text = "---\nname: walk-note-probe\ndescription: Write a note.\n---\n\nWrite two short lines.\n";
            fs::create_dir_all(f.setup.home.join(original).parent().unwrap()).unwrap();
            f.write(original, text);
            f.sync_with("");
            let (shared, _) = skills::share_tool_skills(
                &f.setup,
                vec!["walk-note-probe".into()],
                fixture_skill_renderer,
            );
            assert_eq!(shared.imported, ["walk-note-probe"], "{shared:?}");
            assert_eq!(f.text(copy), text);

            assert!(skills::remove_saved_source_in(&f.setup, "walk-note-probe").unwrap());
            if restore_first {
                let restored = f.setup.restore().unwrap();
                assert!(restored.blocked.is_empty(), "{restored:?}");
            } else {
                let synced = f.sync_with("");
                assert!(synced.blocked.is_empty(), "{synced:?}");
                // The folder is the person's again: not offered as a new
                // skill, and later syncs say nothing about it.
                let synced = f.sync_with("");
                assert!(
                    synced.proposals.is_empty() && synced.blocked.is_empty(),
                    "{synced:?}"
                );
            }
            assert_eq!(f.text(original), text, "restore first: {restore_first}");
            assert!(!f.setup.home.join(copy).exists());
        }
    }

    #[test]
    fn ux_skill_46_an_edit_asks_nothing_when_codex_skills_sit_in_a_git_checkout() {
        use crate::rulesync_registry as skills;

        // The real shape: ~/.agents is the person's own Git checkout, so
        // Codex's skills folder is off limits, and a harness reinstalls
        // Claude Code's copy of "ship".
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".agents/.git")).unwrap();
        fs::create_dir_all(f.setup.home.join(".agents/skills/own")).unwrap();
        f.write(
            ".agents/skills/own/SKILL.md",
            "---\nname: own\ndescription: Fixture\n---\nTheirs.\n",
        );
        let skill = ".claude/skills/ship/SKILL.md";
        let first = "---\nname: ship\ndescription: Fixture\n---\nFinish the branch.\n";
        fs::create_dir_all(f.setup.home.join(".claude/skills/ship")).unwrap();
        f.write(skill, first);
        f.adopt_from_plan();
        let pending = || {
            let enrolled = f.setup.enrolled_target_ids().unwrap();
            skills::pending_skill_reviews(&f.setup, &enrolled).unwrap()
        };
        let edited = first.replace("Finish", "Ship");
        f.write(skill, &edited);
        f.sync_with("");
        assert!(
            skills::send_tool_edits(&f.setup, fixture_skill_renderer)
                .unwrap()
                .answered
        );
        assert!(pending().is_empty(), "{:?}", pending());
        assert_eq!(f.text(skill), edited);
        assert!(!f.setup.home.join(".agents/skills/ship").exists());

        // Something else under that name in a tool Wenlan can write to:
        // Wenlan cannot tell that tool lacks the skill, so it still asks.
        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".agents/skills")).unwrap();
        fs::create_dir_all(f.setup.home.join(".claude/skills/ship")).unwrap();
        f.write(skill, first);
        f.adopt_from_plan();
        f.write(".agents/skills/ship", "Not a skill folder.\n");
        f.write(skill, &edited);
        f.sync_with("");
        assert!(
            !skills::send_tool_edits(&f.setup, fixture_skill_renderer)
                .unwrap()
                .answered
        );
        let enrolled = f.setup.enrolled_target_ids().unwrap();
        assert_eq!(
            skills::pending_skill_reviews(&f.setup, &enrolled)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn ux_skill_46_an_edit_of_a_skill_only_one_tool_has_asks_nothing() {
        use crate::rulesync_registry as skills;

        let f = Fixture::new();
        let skill = ".claude/skills/solo/SKILL.md";
        let first = "---\nname: solo\ndescription: Fixture\n---\nRead the notes.\n";
        fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
        f.write(skill, first);
        fs::create_dir_all(f.setup.home.join(".cursor/skills")).unwrap();
        f.adopt_from_plan();
        let connected = f.setup.enrolled_target_ids().unwrap();
        assert!(connected.contains("cursor") && connected.contains("codexcli"));
        let pending = || {
            let enrolled = f.setup.enrolled_target_ids().unwrap();
            skills::pending_skill_reviews(&f.setup, &enrolled).unwrap()
        };

        // Any edit: new text, a line the tool runs, a new file.
        for (round, text) in [
            first.replace("Read ", "Skim "),
            format!("{first}Now: !`date`\n"),
        ]
        .iter()
        .enumerate()
        {
            f.write(skill, text);
            if round == 1 {
                f.write(".claude/skills/solo/notes.md", "More.\n");
            }
            f.sync_with("");
            assert_eq!(pending().len(), 1);
            assert!(
                skills::send_tool_edits(&f.setup, fixture_skill_renderer)
                    .unwrap()
                    .answered
            );
            assert!(pending().is_empty());
            let synced = f.sync_with("");
            assert!(synced.blocked.is_empty(), "{synced:?}");
            assert!(pending().is_empty());
            assert_eq!(f.text(skill), *text);
        }
        // Where Wenlan would lay the text out differently, the file still
        // stays byte for byte as the person wrote it.
        let third = first.replace("Read ", "Scan ");
        f.write(skill, &third);
        f.sync_with("");
        let relaid = |renderer: &str, packages: &crate::rulesync_routes::SkillPackages| {
            fixture_skill_renderer(renderer, packages).map(|mut files| {
                files.values_mut().for_each(|bytes| bytes.push(b'\n'));
                files
            })
        };
        assert!(skills::send_tool_edits(&f.setup, relaid).unwrap().answered);
        assert_eq!(f.text(skill), third);
        assert!(f.sync_with("").blocked.is_empty());
        assert!(pending().is_empty());
        assert_eq!(f.text(skill), third);

        // No other tool got the skill, and there is nothing to undo.
        assert!(!f.setup.home.join(".codex/skills/solo").exists());
        assert!(!f.setup.home.join(".cursor/skills/solo").exists());
        assert!(skills::sent_edit_lines(&f.setup.data).unwrap().is_empty());
        // Restore still works after a kept edit.
        let restored = f.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{restored:?}");
    }

    /// The sync itself asks nothing and copies nothing. The automatic share
    /// that runs after a sync (`auto_share_after_sync_in`) then gives such a
    /// skill to every tool, with Undo (UX-SKILL-42).
    #[test]
    fn ux_skill_46_a_skill_added_by_hand_stays_in_its_tool_and_asks_nothing_on_sync() {
        use crate::rulesync_registry as skills;

        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".claude/skills")).unwrap();
        f.adopt_from_plan();
        let pending = || {
            let enrolled = f.setup.enrolled_target_ids().unwrap();
            skills::pending_skill_reviews(&f.setup, &enrolled).unwrap()
        };
        fs::create_dir_all(f.setup.home.join(".claude/skills/fresh")).unwrap();
        f.write(
            ".claude/skills/fresh/SKILL.md",
            "---\nname: fresh\ndescription: Fixture\n---\nNew.\n",
        );
        let synced = f.sync_with("");
        assert!(
            synced.blocked.is_empty() && synced.proposals.is_empty(),
            "{synced:?}"
        );
        assert!(
            !skills::send_tool_edits(&f.setup, fixture_skill_renderer)
                .unwrap()
                .answered
        );
        assert!(pending().is_empty());
        assert!(!skills::has_pending_skill_reviews(&f.setup.data).unwrap());
        assert!(!f.setup.home.join(".agents/skills/fresh").exists());
        // An edit of it is as quiet.
        f.write(
            ".claude/skills/fresh/SKILL.md",
            "---\nname: fresh\ndescription: Fixture\n---\nNewer.\n",
        );
        let synced = f.sync_with("");
        assert!(
            synced.blocked.is_empty() && pending().is_empty(),
            "{synced:?}"
        );
        // "Use in all tools" still gives it to the others.
        let (shared, _) =
            skills::share_tool_skills(&f.setup, vec!["fresh".into()], fixture_skill_renderer);
        assert_eq!(shared.imported, ["fresh"], "{shared:?}");
        assert!(f.setup.home.join(".agents/skills/fresh/SKILL.md").exists());
    }

    #[test]
    fn ux_skill_46_a_new_folder_named_like_a_skill_another_tool_has_still_asks() {
        use crate::rulesync_registry as skills;

        let f = Fixture::new();
        fs::create_dir_all(f.setup.home.join(".cursor/skills/review")).unwrap();
        f.write(
            ".cursor/skills/review/SKILL.md",
            "---\nname: review\ndescription: Fixture\n---\nCursor's.\n",
        );
        f.adopt_from_plan();
        f.sync_with("");
        // Only Cursor has it; Wenlan gave it to no other tool.
        assert!(!f.setup.home.join(".claude/skills/review").exists());
        fs::create_dir_all(f.setup.home.join(".claude/skills/review")).unwrap();
        f.write(
            ".claude/skills/review/SKILL.md",
            "---\nname: review\ndescription: Fixture\n---\nClaude's.\n",
        );
        let synced = f.sync_with("");
        let enrolled = f.setup.enrolled_target_ids().unwrap();
        let pending = skills::pending_skill_reviews(&f.setup, &enrolled).unwrap();
        assert_eq!(pending.len(), 1, "{synced:?}");
        assert!(!synced.blocked.is_empty(), "{synced:?}");
    }

    #[test]
    fn ux_skill_44_a_plain_edit_in_one_tool_reaches_the_others_and_can_be_undone() {
        let f = Fixture::new();
        let first = "---\ndescription: Check\n---\n\nReview the changes.\n";
        fs::create_dir_all(f.setup.home.join(".claude/commands")).unwrap();
        fs::create_dir_all(f.setup.home.join(".cursor/commands")).unwrap();
        // Gemini CLI keeps commands in its own format and never gets this one.
        fs::create_dir_all(f.setup.home.join(".gemini")).unwrap();
        f.write(CLAUDE, first);
        let plan = f
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        f.setup
            .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();

        // Giving the command to tools that do not have it is still a question.
        let second = first.replace("Review ", "Compare ");
        f.write(CLAUDE, &second);
        assert!(!f.setup.send_tool_changes().unwrap().answered);
        assert!(!f.setup.home.join(CODEX).exists());
        let card = pullback_file(&f.sync_with(""), CLAUDE);
        assert!(card.reason.contains("Skip Gemini CLI"), "{}", card.reason);
        review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
        assert_eq!(f.text(CODEX), second);
        assert!(lines(&f).is_empty());

        // An edit that adds a command the tool runs is one too.
        f.write(CLAUDE, &format!("{second}Now: !`date`\n"));
        assert!(!f.setup.send_tool_changes().unwrap().answered);
        assert_eq!(f.text(CODEX), second);
        // So is one that would leave a tool behind: Codex does not take `$`.
        f.write(CLAUDE, &format!("{second}Focus on $ARGUMENTS.\n"));
        assert!(!f.setup.send_tool_changes().unwrap().answered);
        assert_eq!(f.text(CODEX), second);
        // So is a deleted command.
        fs::remove_file(f.setup.home.join(CLAUDE)).unwrap();
        assert!(!f.setup.send_tool_changes().unwrap().answered);
        assert_eq!(f.text(CODEX), second);

        // A plain edit goes to every tool that has the command.
        let third = second.replace("Compare ", "Compare and list ");
        f.write(CLAUDE, &third);
        assert!(f.setup.send_tool_changes().unwrap().answered);
        assert_eq!(f.text(CODEX), third);
        assert_eq!(f.text(CURSOR), third);
        assert!(f.sync_with("").proposals.is_empty());
        let listed = lines(&f);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(
            (listed[0].name.as_str(), listed[0].tool.as_str()),
            ("check", "Claude Code")
        );
        assert_eq!(listed[0].tools, ["Codex", "Cursor"]);
        assert!(is_sent(&listed[0].id));

        // A tool that changed its copy since keeps it: undo is refused.
        f.write(CURSOR, "Mine now.\n");
        let refused = f.setup.undo_sent_change(&listed[0].id).unwrap_err();
        assert!(format!("{refused:#}").contains("Cursor changed its copy"));
        assert_eq!(f.text(CODEX), third);
        f.write(CURSOR, &third);

        // Undo gives the other tools their copy back; the edit stays where
        // it was made, and nothing asks about it afterwards.
        let undone = f.setup.undo_sent_change(&listed[0].id).unwrap();
        assert_eq!(undone.tools, ["Codex", "Cursor"]);
        assert_eq!(f.text(CLAUDE), third);
        assert_eq!(f.text(CODEX), second);
        assert_eq!(f.text(CURSOR), second);
        assert!(lines(&f).is_empty());
        assert!(f.sync_with("").proposals.is_empty());
        assert_eq!(f.text(CODEX), second);
        assert!(f
            .setup
            .undo_sent_change(&listed[0].id)
            .unwrap_err()
            .to_string()
            .contains(NOT_UNDOABLE));

        // An AI tool's read of the list does not carry the line.
        let mut read = wenlan_types::rulesync::RulesReviewList {
            sent: listed.clone(),
            ..Default::default()
        };
        super::super::review_list::for_an_ai_tool(&mut read);
        assert!(read.sent.is_empty());

        // A tool with its own version is not written over.
        let fourth = third.replace("list ", "sort ");
        f.write(CLAUDE, &fourth);
        assert!(!f.setup.send_tool_changes().unwrap().answered);
        assert_eq!(f.text(CODEX), second);
    }
}
