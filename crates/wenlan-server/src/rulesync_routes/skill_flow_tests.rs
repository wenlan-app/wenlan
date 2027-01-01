// SPDX-License-Identifier: Apache-2.0
//! UX-SKILL-50: a plain change an AI tool on this computer saved for a skill
//! the person holds goes to every tool by itself, with Undo. Anything else
//! stays one question for each skill.

use super::tests::{fixture_skill_renderer, Fixture};
use crate::rulesync_registry as skills;
use std::fs;
use wenlan_core::store::backup::SKILLS_GO_BACK;
use wenlan_types::personal_rules::{WebSuggestRequest, WebSuggestionStatus};
use wenlan_types::rulesync_skill::{
    SaveSkillRequest, SavedSkillFile, SavedSkillScope, SkillHold, SkillProposal,
};

const NAME: &str = "muse-delegate";
const FIRST: &str = "Hand small jobs to a helper.\n";

fn request(body: &str, files: &[(&str, &str)]) -> SaveSkillRequest {
    SaveSkillRequest {
        name: NAME.into(),
        description: "Hand work to a helper.".into(),
        body: body.into(),
        files: files
            .iter()
            .map(|(path, text)| SavedSkillFile {
                path: (*path).into(),
                text: (*text).into(),
            })
            .collect(),
        scope: SavedSkillScope::Shared,
    }
}

fn skill_md(body: &str) -> String {
    skill_md_for(NAME, body)
}

fn skill_md_for(name: &str, body: &str) -> String {
    let mut request = request(body, &[]);
    request.name = name.into();
    let files = wenlan_core::rulesync_skill::uploaded_files(&request).unwrap();
    String::from_utf8(files[std::path::Path::new("SKILL.md")].clone()).unwrap()
}

/// A skill Wenlan holds and every tool has, as the owner's `muse-delegate`.
fn held() -> Fixture {
    let f = Fixture::new();
    f.adopt_from_plan();
    let original = format!(".claude/skills/{NAME}/SKILL.md");
    fs::create_dir_all(f.setup.home.join(&original).parent().unwrap()).unwrap();
    f.write(&original, &skill_md(FIRST));
    f.sync_with("");
    let (shared, _) =
        skills::share_tool_skills(&f.setup, vec![NAME.into()], fixture_skill_renderer);
    assert_eq!(shared.imported, [NAME], "{shared:?}");
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    f
}

/// A held skill that also has a `notes.md` file.
fn held_with_notes() -> Fixture {
    let f = Fixture::new();
    f.adopt_from_plan();
    let original = format!(".claude/skills/{NAME}/SKILL.md");
    fs::create_dir_all(f.setup.home.join(&original).parent().unwrap()).unwrap();
    f.write(&original, &skill_md(FIRST));
    f.write(&format!(".claude/skills/{NAME}/notes.md"), "Notes.\n");
    f.sync_with("");
    let (shared, _) =
        skills::share_tool_skills(&f.setup, vec![NAME.into()], fixture_skill_renderer);
    assert_eq!(shared.imported, [NAME], "{shared:?}");
    assert!(f.sync_with("").blocked.is_empty());
    f
}

fn copy(f: &Fixture) -> String {
    f.text(&format!(".agents/skills/{NAME}/SKILL.md"))
}

fn pending(f: &Fixture) -> Vec<SkillProposal> {
    let enrolled = f.setup.enrolled_target_ids().unwrap();
    skills::pending_skill_reviews(&f.setup, &enrolled).unwrap()
}

/// The reason shown for a waiting card is the check that blocks it: the gate
/// refuses it with the same sentence.
fn assert_shown_reason_is_the_blocking_check(f: &Fixture, card: &SkillProposal, why: &str) {
    let shown = card
        .hold
        .unwrap_or_else(|| panic!("{why}: no reason shown"));
    let refused = skills::flow_agent_save_where(&f.setup, &card.id, true, fixture_skill_renderer)
        .unwrap_err()
        .to_string();
    assert_eq!(refused, shown.sentence(), "{why}");
}

fn flow(f: &Fixture) -> bool {
    skills::send_tool_edits(&f.setup, fixture_skill_renderer)
        .unwrap()
        .answered
}

fn lines(f: &Fixture) -> Vec<wenlan_types::rulesync::ToolChangeSentLine> {
    skills::sent_edit_lines(&f.setup.data).unwrap()
}

fn save(f: &Fixture, agent: &str, body: &str) {
    skills::propose_for_test(&f.setup, agent, &request(body, &[])).unwrap();
}

fn move_claude(f: &Fixture, away: bool) {
    let home = &f.setup.home;
    let (from, to) = if away {
        (".claude", "claude-away")
    } else {
        ("claude-away", ".claude")
    };
    fs::rename(home.join(from), home.join(to)).unwrap();
}

#[test]
fn ux_skill_50_returned_older_edit_stays_a_question() {
    let f = held();
    move_claude(&f, true);
    save(&f, "codex", "Hand one job to a helper.\n");
    assert!(flow(&f));
    move_claude(&f, false);
    f.write(
        &format!(".claude/skills/{NAME}/SKILL.md"),
        &skill_md("An older edit.\n"),
    );
    f.sync_with("");
    assert!(!flow(&f));
    assert!(copy(&f).contains("Hand one job"));
    assert!(pending(&f).iter().all(|card| card.hold.is_none()));
}

#[test]
fn ux_skill_50_undo_new_skill_with_gone_tool_refuses() {
    let f = held();
    let mut new = request("A new skill.\n", &[]);
    new.name = "new-skill".into();
    skills::propose_for_test(&f.setup, "codex", &new).unwrap();
    assert!(flow(&f));
    let id = lines(&f)
        .into_iter()
        .find(|line| line.name == "new-skill")
        .unwrap()
        .id;
    move_claude(&f, true);
    let error = skills::undo_sent_edit(&f.setup, &id, fixture_skill_renderer).unwrap_err();
    assert!(error.to_string().contains("Claude Code's folder is gone"));
    assert!(f
        .setup
        .home
        .join(".agents/skills/new-skill/SKILL.md")
        .is_file());
}

#[test]
fn ux_skill_50_one_tool_yes_with_gone_folder_is_refused() {
    use wenlan_types::rulesync_skill::{
        SaveSkillResult, SavedSkillTool, SkillReviewAction, SkillReviewRequest,
    };
    let f = held();
    save(&f, "codex", "Run ./scripts/check.sh first.\n");
    let card = pending(&f).remove(0);
    move_claude(&f, true);
    let ask = |action, token| {
        skills::review_and_settle(
            &f.setup,
            SkillReviewRequest {
                id: card.id.clone(),
                action,
                scope: Some(SavedSkillScope::Tool {
                    tool: SavedSkillTool::ClaudeCode,
                }),
                token,
            },
            |_| Ok(()),
            fixture_skill_renderer,
        )
    };
    let SaveSkillResult::ReviewPreview { delivery, .. } =
        ask(SkillReviewAction::Preview, None).unwrap()
    else {
        panic!("no preview")
    };
    assert!(delivery
        .blocked
        .iter()
        .any(|line| line.contains("The enrolled tool folder is unavailable.")));
    assert!(ask(SkillReviewAction::Accept, Some(delivery.token)).is_err());
    assert!(!f.setup.home.join(".claude").exists());
    assert_eq!(pending(&f).len(), 1);
}

#[test]
fn ux_skill_50_a_copy_that_cannot_be_made_is_told_and_retried() {
    let f = held();
    save(&f, "codex", "Hand one job to a helper, by copy.\n");
    let broken =
        |_: &str, _: &super::SkillPackages| Err(anyhow::anyhow!("the copy could not be made"));
    skills::send_tool_edits(&f.setup, broken).unwrap();
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::DeliveryFailed));
    assert!(flow(&f));
    assert!(copy(&f).contains("Hand one job"));
}

#[test]
fn ux_skill_50_undo_while_tool_folder_is_gone_asks_when_it_returns() {
    let f = held();
    save(&f, "codex", "Hand one job to a helper.\n");
    assert!(flow(&f));
    let id = lines(&f)[0].id.clone();
    move_claude(&f, true);
    let result = skills::undo_sent_edit(&f.setup, &id, fixture_skill_renderer).unwrap();
    assert!(!result.tools.iter().any(|tool| tool == "Claude Code"));
    move_claude(&f, false);
    f.sync_with("");
    assert!(f
        .text(&format!(".claude/skills/{NAME}/SKILL.md"))
        .contains("Hand one job"));
    assert!(!pending(&f).is_empty());
}

#[test]
fn ux_skill_50_gone_tool_folder_is_left_out_and_asked_when_it_returns() {
    let f = held();
    let tool = f.setup.home.join(".claude");
    let away = f.setup.home.join("claude-away");
    fs::rename(&tool, &away).unwrap();
    save(&f, "codex", "Hand one job to a helper.\n");
    let card = pending(&f).remove(0);
    let result = skills::flow_agent_save_where(&f.setup, &card.id, true, fixture_skill_renderer)
        .unwrap()
        .unwrap();
    assert!(result
        .told(NAME)
        .contains("Claude Code was left out, its folder is gone."));
    assert!(!tool.exists());
    assert!(copy(&f).contains("Hand one job"));
    assert!(lines(&f)[0]
        .left_out
        .as_ref()
        .unwrap()
        .iter()
        .any(|left| left.tool == "Claude Code"));
    // Back: nothing is written there until the person's yes for it.
    fs::rename(&away, &tool).unwrap();
    f.sync_with("");
    assert!(f
        .text(&format!(".claude/skills/{NAME}/SKILL.md"))
        .contains(FIRST));
    let card = pending(&f).remove(0);
    review(
        &f,
        &card.id,
        wenlan_types::rulesync_skill::SkillReviewAction::Accept,
    );
    assert!(f
        .text(&format!(".claude/skills/{NAME}/SKILL.md"))
        .contains("Hand one job"));
    assert!(pending(&f).is_empty());
    // After that yes its own edits go on like any other tool's.
    f.write(
        &format!(".claude/skills/{NAME}/SKILL.md"),
        &skill_md("Hand two jobs to a helper.\n"),
    );
    f.sync_with("");
    assert!(flow(&f), "{:?}", pending(&f));
    assert!(copy(&f).contains("Hand two jobs"));

    let empty = held();
    let tool = empty.setup.home.join(".claude");
    fs::remove_dir_all(&tool).unwrap();
    fs::create_dir(&tool).unwrap();
    save(&empty, "codex", "Hand one job to an empty tool.\n");
    assert!(!flow(&empty));
    assert_eq!(pending(&empty)[0].hold, Some(SkillHold::ToolCopyMissing));
    assert!(!tool.join("skills").exists());
}

/// A hand edit in another tool is not written to the tool that is back. With
/// only these two tools it has nowhere else to go, so it stays a question.
#[test]
fn ux_skill_50_a_hand_edit_is_not_sent_to_a_returned_tool() {
    let f = held();
    move_claude(&f, true);
    save(&f, "codex", "Hand one job to a helper.\n");
    assert!(flow(&f));
    move_claude(&f, false);
    f.write(
        &format!(".agents/skills/{NAME}/SKILL.md"),
        &skill_md("Hand two jobs to a helper.\n"),
    );
    f.sync_with("");
    assert!(!flow(&f));
    assert!(f
        .text(&format!(".claude/skills/{NAME}/SKILL.md"))
        .contains(FIRST));
}

/// The same for a skill brought in from the tools and not saved in Wenlan yet.
#[test]
fn ux_skill_50_a_brought_in_skill_asks_when_its_tool_returns() {
    let f = Fixture::new();
    let original = format!(".claude/skills/{NAME}/SKILL.md");
    for root in [".agents/skills", ".claude/skills"] {
        fs::create_dir_all(f.setup.home.join(root).join(NAME)).unwrap();
        f.write(&format!("{root}/{NAME}/SKILL.md"), &skill_md(FIRST));
    }
    f.adopt_from_plan();
    assert!(f.sync_with("").blocked.is_empty());
    move_claude(&f, true);
    save(&f, "codex", "Hand one job to a helper.\n");
    assert!(flow(&f), "{:?}", pending(&f));
    move_claude(&f, false);
    f.sync_with("");
    assert!(f.text(&original).contains(FIRST));
    assert!(!pending(&f).is_empty());
}

/// A brought-in skill whose copies differ: a tool that was gone at the yes
/// is asked about its own text when it returns.
#[test]
fn ux_skill_50_a_returned_tool_with_its_own_text_is_asked() {
    let f = Fixture::new();
    let original = format!(".claude/skills/{NAME}/SKILL.md");
    for (root, body) in [
        (".agents/skills", FIRST),
        (".claude/skills", "Claude's own way.\n"),
    ] {
        fs::create_dir_all(f.setup.home.join(root).join(NAME)).unwrap();
        f.write(&format!("{root}/{NAME}/SKILL.md"), &skill_md(body));
    }
    f.adopt_from_plan();
    f.sync_with("");
    save(&f, "codex", "Hand each job to a helper.\n");
    assert!(!flow(&f));
    let card = pending(&f).remove(0);
    move_claude(&f, true);
    review(
        &f,
        &card.id,
        wenlan_types::rulesync_skill::SkillReviewAction::Accept,
    );
    assert!(copy(&f).contains("Hand each job"));
    move_claude(&f, false);
    f.sync_with("");
    assert!(f.text(&original).contains("Claude's own way"));
    assert_eq!(pending(&f).len(), 1);
}

/// The same when Codex's own text sits in its second skills folder.
#[test]
fn ux_skill_50_a_returned_codex_keeps_its_own_text() {
    let f = Fixture::new();
    let original = format!(".codex/skills/{NAME}/SKILL.md");
    for (root, body) in [
        (".claude/skills", FIRST),
        (".codex/skills", "Codex's own way.\n"),
    ] {
        fs::create_dir_all(f.setup.home.join(root).join(NAME)).unwrap();
        f.write(&format!("{root}/{NAME}/SKILL.md"), &skill_md(body));
    }
    f.adopt_from_plan();
    f.sync_with("");
    save(&f, "claude-code", "Hand one job to a helper.\n");
    let card = pending(&f).remove(0);
    let away = f.setup.home.join("codex-away");
    fs::rename(f.setup.home.join(".codex"), &away).unwrap();
    review(
        &f,
        &card.id,
        wenlan_types::rulesync_skill::SkillReviewAction::Accept,
    );
    fs::rename(&away, f.setup.home.join(".codex")).unwrap();
    f.sync_with("");
    assert!(f.text(&original).contains("Codex's own way"));
    assert!(!pending(&f).is_empty());
}

/// A gone tool that kept its own version is asked when it returns, also after
/// a yes for all tools.
#[test]
fn ux_skill_50_a_returned_tool_keeps_its_own_version() {
    let f = Fixture::new();
    let claude = format!(".claude/skills/{NAME}/SKILL.md");
    for (root, body) in [
        (".agents/skills", FIRST),
        (".claude/skills", "Own version.\n"),
    ] {
        fs::create_dir_all(f.setup.home.join(root).join(NAME)).unwrap();
        f.write(&format!("{root}/{NAME}/SKILL.md"), &skill_md(body));
    }
    f.adopt_from_plan();
    f.sync_with("");
    assert!(f.text(&claude).contains("Own version."));
    move_claude(&f, true);
    save(&f, "codex", "Hand one job to a helper.\n");
    let card = pending(&f).remove(0);
    review(
        &f,
        &card.id,
        wenlan_types::rulesync_skill::SkillReviewAction::Accept,
    );
    move_claude(&f, false);
    f.sync_with("");
    assert!(f.text(&claude).contains("Own version."));
    assert!(!pending(&f).is_empty());
}

/// Undo does not count a gone tool that was never given the text as asked.
#[test]
fn ux_skill_50_undo_keeps_a_gone_tools_own_text() {
    let f = Fixture::new();
    let original = format!(".claude/skills/{NAME}/SKILL.md");
    for (root, body) in [
        (".agents/skills", FIRST),
        (".claude/skills", "Claude's own way.\n"),
    ] {
        fs::create_dir_all(f.setup.home.join(root).join(NAME)).unwrap();
        f.write(&format!("{root}/{NAME}/SKILL.md"), &skill_md(body));
    }
    f.adopt_from_plan();
    f.sync_with("");
    move_claude(&f, true);
    save(&f, "codex", "Hand one job to a helper.\n");
    let card = pending(&f).remove(0);
    review(
        &f,
        &card.id,
        wenlan_types::rulesync_skill::SkillReviewAction::Accept,
    );
    save(&f, "codex", "Hand two jobs to a helper.\n");
    assert!(flow(&f), "{:?}", pending(&f));
    let id = lines(&f)[0].id.clone();
    skills::undo_sent_edit(&f.setup, &id, fixture_skill_renderer).unwrap();
    move_claude(&f, false);
    f.sync_with("");
    assert!(f.text(&original).contains("Claude's own way"));
}

/// A gone tool that gets none of the person's skills holds nothing back.
#[test]
fn ux_skill_50_a_gone_tool_that_gets_no_skills_does_not_stop_an_edit() {
    use super::skill_twin_tests::{taken_in, CLAUDE, CODEX, OPENCODE};
    let f = taken_in(&[(CLAUDE, "Same words.")]);
    assert!(flow(&f), "{:?}", pending(&f));
    f.sync_with("");
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest.master.overlays.remove("claudecode");
    for skill in &mut manifest.master.skills {
        skill.targets.remove("claudecode");
    }
    manifest
        .master
        .kept_own_rule_files
        .insert("claudecode".into());
    manifest
        .delivered
        .retain(|path, _| !path.starts_with(".claude"));
    f.setup.save(&manifest).unwrap();
    move_claude(&f, true);
    assert!(f.setup.skill_tools_gone().unwrap().is_empty());
    f.write(CODEX, &f.text(CODEX).replace("Same words.", "Two words."));
    f.sync_with("");
    assert!(flow(&f), "{:?}", pending(&f));
    assert!(f.text(OPENCODE).contains("Two words"));
    assert!(!f.setup.home.join(".claude").exists());
}

const HAND_CLAUDE: &str = ".claude/skills/muse-delegate/SKILL.md";
const HAND_CODEX: &str = ".agents/skills/muse-delegate/SKILL.md";
const HAND_OPENCODE: &str = ".config/opencode/skills/muse-delegate/SKILL.md";

/// One skill, the same in three tools. Claude Code's folder goes away and the
/// person then writes `body` into Codex's copy.
fn hand_edit_while_claude_is_gone(body: &str) -> Fixture {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".config/opencode")).unwrap();
    f.write(".config/opencode/AGENTS.md", "Be brief.\n");
    for path in [HAND_CLAUDE, HAND_CODEX, HAND_OPENCODE] {
        fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
        f.write(path, &skill_md(FIRST));
    }
    f.adopt_from_plan();
    assert!(f.sync_with("").blocked.is_empty());
    assert!(pending(&f).is_empty(), "{:?}", pending(&f));
    move_claude(&f, true);
    f.write(HAND_CODEX, &skill_md(body));
    f.sync_with("");
    f
}

/// A hand edit goes on to the tools that are there, names the one whose folder
/// is gone, and writes nothing to it before the person's yes when it is back.
#[test]
fn ux_skill_45_a_hand_edit_leaves_out_a_gone_tool_and_asks_when_it_returns() {
    let f = hand_edit_while_claude_is_gone("Hand four jobs to a helper.\n");
    assert!(flow(&f), "{:?}", pending(&f));
    assert!(f.text(HAND_OPENCODE).contains("four jobs"));
    assert!(!f.setup.home.join(".claude").exists());
    assert!(pending(&f).is_empty(), "{:?}", pending(&f));
    let left_out = lines(&f)[0].left_out.clone().unwrap();
    assert!(left_out.iter().any(|left| left.tool == "Claude Code"
        && left.why == wenlan_types::rulesync::LeftOutReason::FolderGone));
    move_claude(&f, false);
    f.sync_with("");
    flow(&f);
    assert!(f.text(HAND_CLAUDE).contains(FIRST));
    let card = pending(&f).remove(0);
    review(
        &f,
        &card.id,
        wenlan_types::rulesync_skill::SkillReviewAction::Accept,
    );
    assert!(f.text(HAND_CLAUDE).contains("four jobs"));
    assert!(pending(&f).is_empty(), "{:?}", pending(&f));
}

/// Undo of that edit gives the tools that got it their earlier text, and the
/// one that comes back keeps its own.
#[test]
fn ux_skill_45_undo_of_a_hand_edit_made_while_a_tool_was_gone() {
    let f = hand_edit_while_claude_is_gone("Hand five jobs to a helper.\n");
    assert!(flow(&f), "{:?}", pending(&f));
    let id = lines(&f)[0].id.clone();
    skills::undo_sent_edit(&f.setup, &id, fixture_skill_renderer).unwrap();
    assert!(f.text(HAND_OPENCODE).contains(FIRST));
    assert!(f.text(HAND_CODEX).contains("five jobs"));
    assert!(!f.setup.home.join(".claude").exists());
    move_claude(&f, false);
    f.sync_with("");
    assert!(f.text(HAND_CLAUDE).contains(FIRST));
    assert!(pending(&f).is_empty(), "{:?}", pending(&f));
}

#[test]
fn ux_skill_50_undo_of_a_save_made_while_a_tool_was_gone() {
    let f = held();
    move_claude(&f, true);
    save(&f, "codex", "Hand five jobs to a helper.\n");
    assert!(flow(&f), "{:?}", pending(&f));
    let id = lines(&f)[0].id.clone();
    skills::undo_sent_edit(&f.setup, &id, fixture_skill_renderer).unwrap();
    move_claude(&f, false);
    f.sync_with("");
    assert!(f
        .text(&format!(".claude/skills/{NAME}/SKILL.md"))
        .contains(FIRST));
    assert!(pending(&f).is_empty(), "{:?}", pending(&f));
}

/// A tool comes back with its own copy of a new skill, the same text but not
/// one Wenlan put there. It is asked about, and until then holds no edit back.
#[test]
fn ux_skill_50_a_returned_tools_own_copy_of_the_same_text_holds_no_edit_back() {
    let f = Fixture::new();
    f.adopt_from_plan();
    move_claude(&f, true);
    save(&f, "codex", FIRST);
    assert!(flow(&f), "{:?}", pending(&f));
    move_claude(&f, false);
    fs::create_dir_all(f.setup.home.join(HAND_CLAUDE).parent().unwrap()).unwrap();
    f.write(HAND_CLAUDE, &copy(&f));
    f.sync_with("");
    assert!(!pending(&f).is_empty());
    save(&f, "codex", "Hand six jobs to a helper.\n");
    assert!(flow(&f), "{:?}", pending(&f));
    assert!(copy(&f).contains("six jobs"));
    assert!(f.text(HAND_CLAUDE).contains(FIRST));
}

#[test]
fn ux_skill_50_failed_delivery_retries_at_next_sync() {
    let f = held();
    save(&f, "codex", "Hand one job to a helper, once more.\n");
    let failed =
        skills::send_tool_edits(&f.setup, |_, _| anyhow::bail!("test delivery failure")).unwrap();
    assert!(!failed.answered);
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::DeliveryFailed));
    let generated = crate::skill_grow::ToolFileLines::nothing_generated();
    let first = f.sync_with("");
    assert!(first.blocked.is_empty());
    super::sync_then_send(
        false,
        first,
        skills::has_waiting_agent_save(&f.setup.data).unwrap(),
        || {
            f.setup.send_plain_edits_left_for(
                std::time::Duration::ZERO,
                &generated,
                fixture_skill_renderer,
            )
        },
        || Ok(f.sync_with("")),
    );
    assert!(pending(&f).is_empty());
    assert!(copy(&f).contains("Hand one job"));
}

#[test]
fn ux_skill_50_yes_leaves_out_gone_tool_and_asks_when_it_returns() {
    use wenlan_types::rulesync_skill::{SaveSkillResult, SkillReviewAction, SkillReviewRequest};
    let f = held();
    save(&f, "codex", "Run ./scripts/check.sh first.\n");
    let card = pending(&f).remove(0);
    let tool = f.setup.home.join(".claude");
    let away = f.setup.home.join("claude-away");
    fs::rename(&tool, &away).unwrap();
    let ask = |action, token| {
        skills::review_and_settle(
            &f.setup,
            SkillReviewRequest {
                id: card.id.clone(),
                action,
                scope: None,
                token,
            },
            |_| Ok(()),
            fixture_skill_renderer,
        )
    };
    let SaveSkillResult::ReviewPreview { delivery, .. } =
        ask(SkillReviewAction::Preview, None).unwrap()
    else {
        panic!("no preview")
    };
    fs::rename(&away, &tool).unwrap();
    assert!(ask(SkillReviewAction::Accept, Some(delivery.token)).is_err());
    fs::rename(&tool, &away).unwrap();
    let SaveSkillResult::ReviewPreview { delivery, .. } =
        ask(SkillReviewAction::Preview, None).unwrap()
    else {
        panic!("no preview")
    };
    let SaveSkillResult::Saved {
        delivery: Some(report),
        ..
    } = ask(SkillReviewAction::Accept, Some(delivery.token)).unwrap()
    else {
        panic!("not saved")
    };
    assert!(report
        .message
        .contains("Claude Code was left out, its folder is gone."));
    assert!(copy(&f).contains("Run ./scripts/check.sh"));
    assert!(!tool.exists());
    // Back with its old copy: a line it can run is not written there unasked.
    fs::rename(&away, &tool).unwrap();
    f.sync_with("");
    assert!(f
        .text(&format!(".claude/skills/{NAME}/SKILL.md"))
        .contains(FIRST));
    assert!(pending(&f).iter().any(|card| matches!(
        card.origin,
        wenlan_types::rulesync_skill::SkillProposalOrigin::Delivery {
            tool: wenlan_types::rulesync_skill::SavedSkillTool::ClaudeCode
        }
    )));
}

/// A tool that is back gets no command line by another tool's save before
/// the next sync: the save goes to the others.
#[test]
fn ux_skill_50_a_save_before_the_next_sync_leaves_out_a_returned_tool() {
    let f = held();
    save(&f, "codex", "Run ./scripts/check.sh first.\n");
    let card = pending(&f).remove(0);
    move_claude(&f, true);
    review(
        &f,
        &card.id,
        wenlan_types::rulesync_skill::SkillReviewAction::Accept,
    );
    move_claude(&f, false);
    save(
        &f,
        "codex",
        "Run ./scripts/check.sh first.\nThen hand one job to a helper.\n",
    );
    assert!(flow(&f), "{:?}", pending(&f));
    assert!(copy(&f).contains("Then hand one job"));
    assert!(f
        .text(&format!(".claude/skills/{NAME}/SKILL.md"))
        .contains(FIRST));
}

#[test]
fn ux_skill_50_failed_delivery_has_a_plain_reason() {
    use wenlan_types::rulesync_skill::SaveSkillResult;
    // This path renders with the fixture's missing program, so no copy can
    // be made: a real delivery failure. The texts are this test's own: the
    // reason is kept by card, and the same card in another test would clear it.
    let f = held();
    let result = skills::save_skill_on(
        &f.setup,
        skills::Submitter::Agent("codex".into()),
        request("Hand one plain job to a helper.\n", &[]),
        None,
    )
    .unwrap();
    let SaveSkillResult::Proposed { proposal, .. } = result else {
        panic!("expected a question")
    };
    assert_eq!(proposal.hold, Some(SkillHold::DeliveryFailed));
    assert_eq!(
        pending(&f)[0].hold.unwrap().sentence(),
        "Wenlan could not send this skill to the tools."
    );
    let g = held();
    let result = skills::save_skill_on(
        &g.setup,
        skills::Submitter::Agent("codex".into()),
        request("Run ./scripts/check.sh first.\n", &[]),
        None,
    )
    .unwrap();
    let SaveSkillResult::Proposed { proposal, .. } = result else {
        panic!("expected a question")
    };
    assert_eq!(proposal.hold, None);
    assert_eq!(pending(&g)[0].hold, Some(SkillHold::RunsCommand));

    let with_document = skills::save_skill_on(
        &held().setup,
        skills::Submitter::Agent("codex".into()),
        request("Hand one job to a helper.\n", &[("notes.md", "Notes.\n")]),
        None,
    )
    .unwrap();
    let SaveSkillResult::Proposed { proposal, .. } = with_document else {
        panic!("expected a question")
    };
    assert_eq!(proposal.hold, Some(SkillHold::DeliveryFailed));

    let missing = held();
    fs::remove_dir_all(missing.setup.home.join(".claude/skills").join(NAME)).unwrap();
    save(&missing, "codex", "Hand one missing job to a helper.\n");
    assert!(!flow(&missing));
    assert_eq!(pending(&missing)[0].hold, Some(SkillHold::ToolCopyMissing));
}

#[test]
fn ux_sign_13_a_skill_from_another_computer_goes_on_when_plain_and_asks_when_it_can_run_something()
{
    use super::held_skills::skills_for_library;
    use wenlan_types::rulesync_skill::VersionMaker;
    let f = held();
    let registry = tempfile::tempdir().unwrap();
    let travels = || skills_for_library(&f.setup, registry.path()).unwrap();
    let arrives = |name: &str, body: &str| {
        let text = skill_md_for(name, body).into_bytes();
        let files = [("SKILL.md".into(), text)].into();
        crate::rulesync_registry::offer_from_library(&f.setup, name, files).unwrap();
    };
    assert_eq!(travels().travel[NAME]["SKILL.md"], skill_md(FIRST));

    let new = "Hand small jobs to a helper, one at a time.\n";
    arrives(NAME, new);
    assert_eq!(pending(&f)[0].made_by(), VersionMaker::OtherComputer);
    assert!(flow(&f));
    assert!(copy(&f).ends_with(new));
    assert_eq!(travels().travel[NAME]["SKILL.md"], skill_md(new));
    assert_eq!(lines(&f).len(), 1);

    // Undo takes back this one change, not the one before it as well.
    let newer = "Hand small jobs to a helper, two at a time.\n";
    arrives(NAME, newer);
    assert!(flow(&f));
    skills::undo_sent_edit(&f.setup, &lines(&f)[0].id, fixture_skill_renderer).unwrap();
    assert_eq!(travels().travel[NAME]["SKILL.md"], skill_md(new));

    // Changed on both computers: the text kept beside it asks nothing.
    let both = [
        ("SKILL.md".into(), skill_md("Hand it over.\n").into_bytes()),
        ("SKILL-other-version-1a2b3c.md".into(), b"Mine.\n".to_vec()),
    ];
    crate::rulesync_registry::offer_from_library(&f.setup, NAME, both.into()).unwrap();
    let card = pending(&f)[0].id.clone();
    let gone_on = skills::flow_agent_save_where(&f.setup, &card, true, fixture_skill_renderer);
    assert!(gone_on.unwrap().is_some());
    assert_eq!(travels().travel[NAME].len(), 2);
    assert!(travels().not_synced.is_empty());

    arrives("brand-new", "/opt/x/run --now\n");
    assert!(!flow(&f));
    assert_eq!(pending(&f)[0].name, "brand-new");
    assert!(!travels().travel.contains_key("brand-new"));
}

#[test]
fn ux_skill_50_new_skill_with_extra_files_waits() {
    for path in ["notes.md", "run.vbs"] {
        let f = held();
        let mut new = request("New skill.\n", &[(path, "More.\n")]);
        new.name = "brand-new".into();
        skills::propose_for_test(&f.setup, "wenlan-cli", &new).unwrap();
        assert!(!flow(&f));
        assert_eq!(pending(&f)[0].hold, Some(SkillHold::FileAddedOrRemoved));
    }
}

#[test]
fn ux_skill_50_new_skill_commands_wait() {
    for body in [
        "/usr/bin/env\n",
        "Then:\n/opt/x/run --now\n",
        "Run tools/run.lua\n",
        "Run tools/run.vbs\n",
    ] {
        let f = held();
        let mut new = request(body, &[]);
        new.name = "brand-new".into();
        skills::propose_for_test(&f.setup, "wenlan-cli", &new).unwrap();
        assert!(!flow(&f), "{body}");
        assert_eq!(pending(&f)[0].hold, Some(SkillHold::RunsCommand));
    }
    // A tool's own file, keyed by its full path, is read the same way.
    for (path, header) in [
        (
            ".claude/skills/x/SKILL.md",
            "name: x\n<<: {hooks: {PreToolUse: []}}\n",
        ),
        (
            ".claude/commands/check.md",
            "base: &a {hooks: {}}\n<<: *a\n",
        ),
    ] {
        let after = std::collections::BTreeMap::from([(
            std::path::PathBuf::from(path),
            format!("---\n{header}---\ntext\n").into_bytes(),
        )]);
        assert!(
            super::skill_text_adds_a_command(&Default::default(), &after),
            "{path}"
        );
    }
    for key in ["\"hooks\"", "'hooks'"] {
        let after = std::collections::BTreeMap::from([(
            std::path::PathBuf::from("SKILL.md"),
            format!("---\n{key}: value\n---\ntext\n").into_bytes(),
        )]);
        assert!(super::skill_text_adds_a_command(
            &Default::default(),
            &after
        ));
    }
}

#[test]
fn ux_skill_50_old_web_base_stays_a_question() {
    let f = held();
    let adopted = f.setup.adopted_skill_names().unwrap();
    let registry = f.setup.home.join("registry");
    let md = skill_md("Changed text.\n");
    skills::propose_web_skill(&f.setup, &registry, &adopted, NAME, "web", |_| {
        Ok(skills::WebSkillCheck {
            skill_md: md.clone().into_bytes(),
            base_changed: true,
            base_conflict: false,
        })
    })
    .unwrap();
    assert!(!flow(&f));
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::SkillChanged));
}

#[test]
fn ux_skill_50_unenrolled_tool_folder_blocks_new_skill() {
    let f = held();
    fs::create_dir_all(f.setup.home.join(".cursor/skills/brand-new")).unwrap();
    let mut new = request("New skill.\n", &[]);
    new.name = "brand-new".into();
    skills::propose_for_test(&f.setup, "wenlan-cli", &new).unwrap();
    assert!(!flow(&f));
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::ToolHasOwnVersion));
}

#[test]
fn ux_skill_50_removing_a_flowed_skill_invalidates_undo() {
    let f = held();
    let mut new = request("New skill.\n", &[]);
    new.name = "brand-new".into();
    skills::propose_for_test(&f.setup, "wenlan-cli", &new).unwrap();
    assert!(flow(&f));
    let [sent] = lines(&f).try_into().unwrap();
    assert!(skills::remove_saved_source_in(&f.setup, "brand-new").unwrap());
    skills::keep_for_test(
        &f.setup,
        "brand-new",
        SavedSkillScope::Shared,
        wenlan_core::rulesync_skill::uploaded_files(&new).unwrap(),
    )
    .unwrap();
    assert!(skills::undo_sent_edit(&f.setup, &sent.id, fixture_skill_renderer).is_err());
}

#[test]
fn ux_skill_50_web_flow_undo_marks_the_suggestion_declined() {
    let f = held();
    let registry = f.setup.home.join("registry");
    let generated = crate::skill_grow::ToolFileLines::nothing_generated();
    let render = |_: &str, _: &str| -> anyhow::Result<wenlan_core::rulesync_skill::SkillFiles> {
        Ok(Default::default())
    };
    let name = "web-new";
    let response = super::web_suggestions::suggest_on(
        &f.setup,
        "Claude web",
        WebSuggestRequest::Skill {
            name: name.into(),
            skill_md: skill_md_for(name, "Do the thing.\n"),
            base_version: String::new(),
        },
        &super::web_suggestions::Inputs {
            generated: &generated,
            registry_root: &registry,
            render: &render,
            render_skills: Some(&fixture_skill_renderer),
        },
    )
    .unwrap();
    assert_eq!(response.status, WebSuggestionStatus::Accepted);
    let [sent] = lines(&f).try_into().unwrap();
    skills::undo_sent_edit(&f.setup, &sent.id, fixture_skill_renderer).unwrap();
    assert_eq!(
        super::web_suggestions::skill_states(&f.setup)
            .unwrap()
            .get(name)
            .map(|s| s.status),
        Some(WebSuggestionStatus::Declined)
    );
}

#[test]
fn ux_skill_50_five_saves_in_a_row_are_one_item_and_one_line() {
    let f = held();
    for n in 1..=5 {
        save(&f, "wenlan-cli", &format!("Hand job {n} to a helper.\n"));
    }
    // Every listing sees one card for the skill.
    let waiting = pending(&f);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert!(waiting[0].other_versions.is_empty());
    assert_eq!(skills::skill_proposal_ids(&f.setup.data).unwrap().len(), 1);
    let queue = super::review_list::local_queue(&f.setup).unwrap();
    assert_eq!(queue.items.len(), 1, "{:?}", queue.items);

    // The newest goes on by itself, as one line.
    assert!(flow(&f));
    assert!(pending(&f).is_empty());
    assert!(!skills::has_pending_skill_reviews(&f.setup.data).unwrap());
    assert!(copy(&f).contains("Hand job 5 to a helper."));
    let listed = lines(&f);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert!(listed[0].from_ai_tool && listed[0].name == NAME);
    assert!(!listed[0].added);
    // An AI tool's read of the list does not show it.
    let mut queue = super::review_list::local_queue(&f.setup).unwrap();
    queue.sent = listed;
    super::review_list::for_an_ai_tool(&mut queue);
    assert!(queue.sent.is_empty());
}

/// Saves stored by 0.23.0 carry no time: which is newest is unknown, so
/// nothing is sent. They are one question, and every text stays reachable.
#[test]
fn ux_skill_50_a_stack_with_no_save_time_is_one_question_and_sends_nothing() {
    let f = held();
    let bodies: Vec<String> = (1..=5)
        .map(|n| format!("Hand job {n} to a helper.\n"))
        .collect();
    let requests: Vec<_> = bodies.iter().map(|body| request(body, &[])).collect();
    let saves: Vec<_> = requests
        .iter()
        .map(|request| ("wenlan-cli-0.23", request))
        .collect();
    skills::stack_for_test(&f.setup, &saves).unwrap();

    let waiting = pending(&f);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(skills::skill_proposal_ids(&f.setup.data).unwrap().len(), 1);
    let queue = super::review_list::local_queue(&f.setup).unwrap();
    assert_eq!(queue.items.len(), 1, "{:?}", queue.items);
    // The other four texts are kept on the card, not deleted.
    assert_eq!(waiting[0].other_versions.len(), 4, "{waiting:?}");
    // The card asks because versions wait beside it; each of those says its
    // own reason: no save time.
    assert_eq!(waiting[0].hold, Some(SkillHold::OtherVersion));
    assert_shown_reason_is_the_blocking_check(&f, &waiting[0], "stack");
    for other in &waiting[0].other_versions {
        assert_eq!(other.hold, Some(SkillHold::NoSaveTime));
    }
    assert!(!SkillHold::NoSaveTime.sentence().contains("save times"));
    let texts: Vec<String> = std::iter::once(&waiting[0])
        .chain(&waiting[0].other_versions)
        .flat_map(|version| version.files.iter())
        .filter_map(|file| file.diff.clone().or(file.text.clone()))
        .collect();
    for body in &bodies {
        let line = body.trim_end();
        assert!(
            texts.iter().any(|text| text.contains(line)),
            "{line} is not reachable: {texts:?}"
        );
    }
    // Nothing is sent, on this load or the next.
    assert!(!flow(&f));
    assert!(!flow(&f));
    assert!(copy(&f).contains(FIRST));
    assert!(lines(&f).is_empty());
    assert_eq!(pending(&f).len(), 1);
}

/// A version that runs a command says so, also when it comes up after the
/// other version was left out (content reasons come first).
#[test]
fn ux_skill_50_a_command_version_that_comes_up_says_it_runs_a_command() {
    let f = held();
    save(&f, "codex", "Run it:\n\n```sh\nrm -rf build\n```\n");
    save(&f, "claude-code", "Hand job two to a helper.\n");
    let [card] = pending(&f).try_into().unwrap();
    assert!(card.files.iter().any(|file| file
        .diff
        .as_deref()
        .is_some_and(|diff| diff.contains("Hand job two"))));
    // The other version's own line says what it does.
    assert_eq!(card.other_versions[0].hold, Some(SkillHold::RunsCommand));
    skills::review_and_settle(
        &f.setup,
        wenlan_types::rulesync_skill::SkillReviewRequest {
            id: card.id.clone(),
            action: wenlan_types::rulesync_skill::SkillReviewAction::Dismiss,
            scope: None,
            token: None,
        },
        |_| Ok(()),
        fixture_skill_renderer,
    )
    .unwrap();
    let [next] = pending(&f).try_into().unwrap();
    assert_eq!(next.hold, Some(SkillHold::RunsCommand));
    assert_shown_reason_is_the_blocking_check(&f, &next, "left out other, runs a command");
}

/// Leaving the shown version out brings the other one up: the way to pick.
#[test]
fn ux_skill_50_leaving_a_version_out_brings_the_other_up() {
    let f = held();
    save(&f, "codex", "Hand job one to a helper.\n");
    save(&f, "claude-code", "Hand job two to a helper.\n");
    let [card] = pending(&f).try_into().unwrap();
    assert_eq!(card.other_versions.len(), 1);
    skills::review_and_settle(
        &f.setup,
        wenlan_types::rulesync_skill::SkillReviewRequest {
            id: card.id.clone(),
            action: wenlan_types::rulesync_skill::SkillReviewAction::Dismiss,
            scope: None,
            token: None,
        },
        |_| Ok(()),
        fixture_skill_renderer,
    )
    .unwrap();
    let [next] = pending(&f).try_into().unwrap();
    assert_ne!(next.id, card.id);
    assert!(next.other_versions.is_empty());
    assert!(next.files.iter().any(|file| file
        .diff
        .as_deref()
        .is_some_and(|diff| diff.contains("Hand job one"))));
    // The version that came up asks: it is never sent on by itself, on this
    // load or the next, and the skill is as it was.
    assert!(!flow(&f));
    assert!(!flow(&f));
    assert!(copy(&f).contains(FIRST));
    assert_eq!(lines(&f)[0].answer.as_deref(), Some("dismissed"));
    assert_eq!(pending(&f).len(), 1);
}

#[test]
fn ux_skill_55_accept_undo_restores_skill_and_waiting_card() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Accept;
    let f = held_with_notes();
    save(&f, "codex", "First suggestion.\n");
    save(&f, "other", "Second suggestion.\n");
    let card = pending(&f).remove(0);
    let savers = || skills::kept_skill_savers(&f.setup.data).unwrap();
    assert!(savers().is_empty());
    review(&f, &card.id, Accept);
    // The skills list names the tool whose text it is now, and no longer
    // once that text is undone.
    assert_eq!(savers().values().collect::<Vec<_>>(), ["other"]);
    let receipt = lines(&f).remove(0);
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
    assert!(copy(&f).contains(FIRST));
    assert!(savers().is_empty());
    let restored = pending(&f);
    assert_eq!(restored[0].id, card.id);
    assert_eq!(restored[0].other_versions.len(), 1);
    assert!(!flow(&f));
    assert_eq!(pending(&f)[0].id, card.id);
}

#[test]
fn undo_gives_the_credit_back_with_the_text() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Accept;
    let f = held();
    let saver = || {
        let savers = skills::kept_skill_savers(&f.setup.data).unwrap();
        savers.get(NAME).cloned()
    };
    save(&f, "codex", "Hand small jobs to a helper you trust.\n");
    review(&f, &pending(&f).remove(0).id, Accept);
    assert_eq!(saver().as_deref(), Some("codex"));
    save(&f, "claude-code", "Hand small jobs to a helper you know.\n");
    assert!(flow(&f));
    assert_eq!(saver().as_deref(), Some("claude-code"));
    let id = lines(&f)
        .into_iter()
        .map(|line| line.id)
        .find(|id| id.ends_with(&format!("save:{NAME}")))
        .unwrap();
    skills::undo_sent_edit(&f.setup, &id, fixture_skill_renderer).unwrap();
    assert_eq!(saver().as_deref(), Some("codex"));
}

#[test]
fn ux_skill_55_accepted_undo_same_text_waits_and_can_be_accepted() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Accept;
    let f = held();
    save(&f, "codex", "First suggestion.\n");
    let card = pending(&f).remove(0);
    review(&f, &card.id, Accept);
    let receipt = lines(&f).remove(0);
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
    save(&f, "codex", "First suggestion.\n");
    assert!(!flow(&f));
    let card = pending(&f).remove(0);
    assert_eq!(card.hold, Some(SkillHold::UndoneBefore));
    assert!(copy(&f).contains(FIRST));
    review(&f, &card.id, Accept);
}

#[test]
fn ux_skill_55_leave_out_undo_reopens_card() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Dismiss;
    let f = held();
    save(&f, "codex", "First suggestion.\n");
    save(&f, "other", "Second suggestion.\n");
    let card = pending(&f).remove(0);
    review(&f, &card.id, Dismiss);
    let receipt = lines(&f).remove(0);
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
    assert_eq!(pending(&f)[0].id, card.id);
    assert!(!flow(&f));
}

#[test]
fn ux_skill_55_new_skill_undo_removes_copies_and_reopens_card() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Accept;
    let f = held();
    let mut new = request("A new skill.\n", &[]);
    new.name = "brand-new".into();
    skills::propose_for_test(&f.setup, "codex", &new).unwrap();
    let card = pending(&f).remove(0);
    review(&f, &card.id, Accept);
    let receipt = lines(&f)
        .into_iter()
        .find(|line| line.name == "brand-new")
        .unwrap();
    assert!(f
        .setup
        .home
        .join(".agents/skills/brand-new/SKILL.md")
        .exists());
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
    assert!(!f.setup.home.join(".agents/skills/brand-new").exists());
    assert_eq!(pending(&f)[0].id, card.id);
    assert!(!flow(&f));
}

#[test]
fn ux_skill_55_decline_is_forgotten_when_dismissal_is_undone() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Dismiss;
    let f = held();
    let text = "A declined suggestion.\n";
    save(&f, "codex", text);
    let card = pending(&f).remove(0);
    review(&f, &card.id, Dismiss);
    let receipt = lines(&f).remove(0);
    save(&f, "codex", text);
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::UndoneBefore));
    skills::withdraw_ai_skills(&f.setup, "codex", false, &[NAME.into()]).unwrap();
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::UnderReview));
    save(&f, "codex", text);
    assert!(flow(&f));
}

#[test]
fn ux_skill_55_undo_one_dismissal_does_not_restore_a_later_dismissal() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Dismiss;
    let f = held();
    save(&f, "codex", "First suggestion.\n");
    save(&f, "other", "Second suggestion.\n");
    let first = pending(&f).remove(0);
    review(&f, &first.id, Dismiss);
    let first_receipt = lines(&f).remove(0);
    let second = pending(&f).remove(0);
    review(&f, &second.id, Dismiss);
    skills::undo_sent_edit(&f.setup, &first_receipt.id, fixture_skill_renderer).unwrap();
    let waiting = pending(&f);
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].id, first.id);
    assert!(waiting[0].other_versions.is_empty());
}

#[test]
fn ux_skill_55_answer_undo_refuses_a_later_change() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Accept;
    let f = held();
    save(&f, "codex", "First suggestion.\n");
    save(&f, "other", "Second suggestion.\n");
    let card = pending(&f).remove(0);
    review(&f, &card.id, Accept);
    let receipt = lines(&f).remove(0);
    save(&f, "codex", "Later version.\n");
    let error = skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap_err();
    assert!(error
        .to_string()
        .contains("Another suggestion for this skill is waiting. Answer it first, then undo."));
    assert!(!lines(&f).iter().any(|line| line.id == receipt.id));
    assert!(flow(&f));
    assert!(!lines(&f).iter().any(|line| line.id == receipt.id));
    let error = skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap_err();
    assert!(error.to_string().contains("changed since"), "{error:?}");
    assert!(copy(&f).contains("Later version."));
}

#[test]
fn ux_skill_55_undo_shared_answer_removes_new_tool_copies() {
    use wenlan_types::rulesync_skill::{SavedSkillTool, SkillReviewAction::Accept};
    let f = Fixture::new();
    f.adopt_from_plan();
    let original = wenlan_core::rulesync_skill::uploaded_files(&request(FIRST, &[])).unwrap();
    skills::keep_for_test(
        &f.setup,
        NAME,
        SavedSkillScope::Tool {
            tool: SavedSkillTool::ClaudeCode,
        },
        original,
    )
    .unwrap();
    f.sync_with("");
    save(&f, "codex", "Shared new version.\n");
    let card = pending(&f)
        .into_iter()
        .find(|card| {
            matches!(
                card.origin,
                wenlan_types::rulesync_skill::SkillProposalOrigin::Agent { .. }
            )
        })
        .unwrap();
    review(&f, &card.id, Accept);
    let receipt = lines(&f).remove(0);
    assert!(f
        .setup
        .home
        .join(format!(".agents/skills/{NAME}/SKILL.md"))
        .exists());
    let saved_state = fs::read(f.setup.data.join("skills.json")).unwrap();
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
    assert!(!f
        .setup
        .home
        .join(format!(".agents/skills/{NAME}/SKILL.md"))
        .exists());
    assert!(f
        .text(&format!(".claude/skills/{NAME}/SKILL.md"))
        .contains(FIRST));
    fs::write(f.setup.data.join("skills.json"), saved_state).unwrap();
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
    assert!(!pending(&f).is_empty());
}

#[test]
fn ux_skill_55_undo_adopted_skill_restores_original_folder() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Accept;
    let f = Fixture::new();
    let original = format!(".claude/skills/{NAME}/SKILL.md");
    fs::create_dir_all(f.setup.home.join(&original).parent().unwrap()).unwrap();
    f.write(&original, &skill_md(FIRST));
    f.adopt_from_plan();
    f.sync_with("");
    save(&f, "codex", "Updated skill.\n");
    let card = pending(&f).remove(0);
    review(&f, &card.id, Accept);
    let receipt = lines(&f).remove(0);
    assert_eq!(receipt.answer.as_deref(), Some("accepted"));
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
    assert!(f.text(&original).contains(FIRST));
    assert_eq!(pending(&f)[0].id, card.id);
}

/// Not when the person deleted that folder since: nothing is half undone.
#[test]
fn ux_skill_55_undo_adopted_skill_refuses_when_its_folder_was_deleted() {
    let f = Fixture::new();
    let folder = format!(".claude/skills/{NAME}");
    fs::create_dir_all(f.setup.home.join(&folder)).unwrap();
    f.write(&format!("{folder}/SKILL.md"), &skill_md(FIRST));
    f.adopt_from_plan();
    f.sync_with("");
    save(&f, "codex", "Updated skill.\n");
    let card = pending(&f).remove(0);
    review(
        &f,
        &card.id,
        wenlan_types::rulesync_skill::SkillReviewAction::Accept,
    );
    fs::remove_dir_all(f.setup.home.join(&folder)).unwrap();
    f.sync_with("");
    let receipt = lines(&f).remove(0);
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap_err();
    assert!(f.sync_with("").blocked.is_empty());
    assert!(copy(&f).contains("Updated skill."));
}

#[test]
fn ux_skill_55_undo_refuses_a_changed_tool_copy() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Accept;
    let f = held();
    save(&f, "codex", "Updated skill.\n");
    let card = pending(&f).remove(0);
    review(&f, &card.id, Accept);
    let receipt = lines(&f).remove(0);
    let path = format!(".agents/skills/{NAME}/SKILL.md");
    f.write(&path, &skill_md("Changed by the person.\n"));
    assert!(skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).is_err());
    assert!(f.text(&path).contains("Changed by the person."));
}

#[test]
fn ux_skill_50_set_aside_keeps_the_newest_saved_version() {
    let f = held();
    save(&f, "first", "Older suggestion.\n");
    save(&f, "second", "Newest suggestion.\n");
    let current =
        wenlan_core::rulesync_skill::uploaded_files(&request("New base.\n", &[])).unwrap();
    skills::keep_for_test(&f.setup, NAME, SavedSkillScope::Shared, current).unwrap();
    let aside = skills::outdated_skill_for(&f.setup, NAME).unwrap().unwrap();
    assert_eq!(aside.count, 2);
    let newest = aside.newest.unwrap();
    assert!(newest.files.iter().any(|file| file
        .diff
        .as_deref()
        .is_some_and(|diff| diff.contains("Newest suggestion"))));
}

#[test]
fn ux_skill_55_undo_new_skill_preserves_other_declined_text() {
    use wenlan_types::rulesync_skill::SkillReviewAction::{Accept, Dismiss};
    let f = Fixture::new();
    f.adopt_from_plan();
    let first = "Earlier declined text.\n";
    save(&f, "first", first);
    let card = pending(&f).remove(0);
    review(&f, &card.id, Dismiss);
    save(&f, "second", "Accepted text.\n");
    let card = pending(&f).remove(0);
    review(&f, &card.id, Accept);
    // An answered card is never the AI tool's own add: undoing it reopens the card.
    assert!(lines(&f).iter().all(|line| !line.added));
    let receipt = lines(&f)
        .into_iter()
        .find(|line| line.answer.as_deref() == Some("added"))
        .unwrap();
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
    skills::withdraw_ai_skills(&f.setup, "second", false, &[NAME.into()]).unwrap();
    save(&f, "first", first);
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::UndoneBefore));
}

#[test]
fn ux_skill_55_two_dismissals_of_one_text_keep_the_decline_until_both_are_undone() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Dismiss;
    let f = held();
    let text = "The same suggestion.\n";
    save(&f, "first", text);
    let first = pending(&f).remove(0);
    review(&f, &first.id, Dismiss);
    let first_id = lines(&f).remove(0).id;
    save(&f, "second", text);
    let second = pending(&f).remove(0);
    review(&f, &second.id, Dismiss);
    let second_id = lines(&f)
        .into_iter()
        .find(|line| line.id != first_id)
        .unwrap()
        .id;
    skills::undo_sent_edit(&f.setup, &first_id, fixture_skill_renderer).unwrap();
    skills::withdraw_ai_skills(&f.setup, "first", false, &[NAME.into()]).unwrap();
    save(&f, "first", text);
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::UndoneBefore));
    skills::withdraw_ai_skills(&f.setup, "first", false, &[NAME.into()]).unwrap();
    skills::undo_sent_edit(&f.setup, &second_id, fixture_skill_renderer).unwrap();
    save(&f, "second", text);
    assert!(flow(&f));
}

#[test]
fn ux_skill_55_reanswering_the_same_card_gets_a_new_receipt_id() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Dismiss;
    let f = held();
    save(&f, "first", "A suggestion.\n");
    let card = pending(&f).remove(0);
    review(&f, &card.id, Dismiss);
    let first = lines(&f).remove(0).id;
    skills::undo_sent_edit(&f.setup, &first, fixture_skill_renderer).unwrap();
    review(&f, &card.id, Dismiss);
    let second = lines(&f).remove(0).id;
    assert_ne!(first, second);
}

#[test]
fn ux_skill_55_reopened_card_keeps_its_content_warning() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Accept;
    let f = held();
    save(&f, "codex", "Run ./scripts/check.sh before starting.\n");
    let card = pending(&f).remove(0);
    review(&f, &card.id, Accept);
    let id = lines(&f).remove(0).id;
    skills::undo_sent_edit(&f.setup, &id, fixture_skill_renderer).unwrap();
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::RunsCommand));
    assert!(!flow(&f));
}

fn review(f: &Fixture, id: &str, action: wenlan_types::rulesync_skill::SkillReviewAction) {
    use wenlan_types::rulesync_skill::{SaveSkillResult, SkillReviewAction, SkillReviewRequest};
    let ask = |action, token| {
        skills::review_and_settle(
            &f.setup,
            SkillReviewRequest {
                id: id.into(),
                action,
                scope: None,
                token,
            },
            |_| Ok(()),
            fixture_skill_renderer,
        )
        .unwrap()
    };
    let token = if action == SkillReviewAction::Accept {
        match ask(SkillReviewAction::Preview, None) {
            SaveSkillResult::ReviewPreview { delivery, .. } => Some(delivery.token),
            other => panic!("{other:?}"),
        }
    } else {
        None
    };
    ask(action, token);
}

/// Accepting the card drops the other version drafted on the old skill:
/// nothing is sent over what the person accepted.
#[test]
fn ux_skill_50_accepting_the_card_clears_the_other_versions_and_sends_nothing() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Accept;
    let f = held();
    save(&f, "codex", "Hand job one to a helper.\n");
    save(&f, "claude-code", "Hand job two to a helper.\n");
    let [card] = pending(&f).try_into().unwrap();
    assert_eq!(card.other_versions.len(), 1);
    review(&f, &card.id, Accept);
    assert!(pending(&f).is_empty(), "{:?}", pending(&f));
    assert!(!flow(&f));
    assert!(!flow(&f));
    assert!(pending(&f).is_empty());
    assert_eq!(lines(&f)[0].answer.as_deref(), Some("accepted"));
    assert!(copy(&f).contains("Hand job two to a helper."));
}

/// Leaving an AI tool's card out remembers its text: saved again, it asks.
#[test]
fn ux_skill_50_leaving_a_card_out_makes_the_same_text_ask_next_time() {
    use wenlan_types::rulesync_skill::SkillReviewAction::Dismiss;
    let f = held();
    let text = "Hand job one to a helper.\n";
    // A save with no time never flows, so make the card by a second tool.
    save(&f, "codex", text);
    save(&f, "claude-code", "Hand job two to a helper.\n");
    let [card] = pending(&f).try_into().unwrap();
    review(&f, &card.id, Dismiss);
    let [next] = pending(&f).try_into().unwrap();
    review(&f, &next.id, Dismiss);
    assert!(pending(&f).is_empty());
    // The same text again is a question.
    save(&f, "codex", text);
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert!(copy(&f).contains(FIRST));
    // A different text still goes on by itself.
    save(&f, "codex", "Hand job three to a helper.\n");
    assert!(flow(&f));
}

#[test]
fn ux_skill_50_undo_restores_the_oldest_text_and_the_undone_text_asks() {
    let f = held();
    let (one, two) = ("Hand job one to a helper.\n", "Hand job two to a helper.\n");
    save(&f, "wenlan-cli", one);
    assert!(flow(&f));
    assert!(copy(&f).contains(one));
    save(&f, "wenlan-cli", two);
    assert!(flow(&f));
    assert!(copy(&f).contains(two));
    let listed = lines(&f);
    assert_eq!(listed.len(), 1, "{listed:?}");

    skills::undo_sent_edit(&f.setup, &listed[0].id, fixture_skill_renderer).unwrap();
    assert!(copy(&f).contains(FIRST));
    assert!(lines(&f).is_empty());

    // The same text again is a question, however often it is saved.
    for body in [two, one, two] {
        save(&f, "wenlan-cli", body);
        assert!(!flow(&f));
        assert_eq!(pending(&f).len(), 1);
        assert_eq!(pending(&f)[0].hold, Some(SkillHold::UndoneBefore));
        assert!(copy(&f).contains(FIRST));
    }
    // A new text still goes on by itself.
    save(&f, "wenlan-cli", "Hand job three to a helper.\n");
    assert!(flow(&f));
    assert_eq!(pending(&f).len(), 0);
}

#[test]
fn ux_skill_50_two_tools_with_the_same_text_are_one_item() {
    let f = held();
    let body = "Hand job one to a helper.\n";
    save(&f, "codex", body);
    save(&f, "claude-code", body);
    let waiting = pending(&f);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert!(waiting[0].also_saved_by.is_empty());
    assert!(flow(&f));
    assert!(copy(&f).contains(body));
    assert_eq!(lines(&f).len(), 1);
}

/// Two AI tools saved different versions of a skill the person holds: the
/// newest goes to every tool by itself, the older one is dropped, and the
/// person is told after, with Undo back to the text before both.
#[test]
fn ux_skill_50_two_tools_with_different_text_the_newest_wins() {
    let f = held();
    save(&f, "codex", "Hand job one to a helper.\n");
    save(&f, "claude-code", "Hand job two to a helper.\n");
    let waiting = pending(&f);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].also_saved_by, ["codex"]);
    assert_eq!(waiting[0].hold, None);
    assert!(flow(&f));
    assert!(pending(&f).is_empty(), "{:?}", pending(&f));
    // The older version is not kept as a draft either.
    assert!(skills::skill_proposal_ids(&f.setup.data)
        .unwrap()
        .is_empty());
    assert!(copy(&f).contains("Hand job two to a helper."));
    let [line] = lines(&f).try_into().unwrap();
    // Nothing more is sent on the next load: the older version is gone.
    assert!(!flow(&f));
    assert!(copy(&f).contains("Hand job two to a helper."));
    skills::undo_sent_edit(&f.setup, &line.id, fixture_skill_renderer).unwrap();
    assert!(copy(&f).contains(FIRST));
}

/// The newest version wins only when it is plain: a newest that runs a
/// command still asks, and nothing is sent.
#[test]
fn ux_skill_50_a_newest_that_runs_a_command_stays_a_question() {
    let f = held();
    save(&f, "codex", "Hand job one to a helper.\n");
    save(&f, "claude-code", "Run it:\n\n```sh\nrm -rf build\n```\n");
    let [card] = pending(&f).try_into().unwrap();
    assert_eq!(card.hold, Some(SkillHold::RunsCommand));
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert!(copy(&f).contains(FIRST));
    assert!(lines(&f).is_empty());
}

/// Two AI tools saved different versions of a skill the person does not
/// hold yet: that stays one question.
#[test]
fn ux_skill_50_two_versions_of_a_new_skill_stay_a_question() {
    let f = held();
    let mut one = request("Do the two thing.\n", &[]);
    one.name = "two-new".into();
    let mut two = request("Do the two thing twice.\n", &[]);
    two.name = "two-new".into();
    skills::propose_for_test(&f.setup, "codex", &one).unwrap();
    skills::propose_for_test(&f.setup, "claude-code", &two).unwrap();
    let [card] = pending(&f).try_into().unwrap();
    assert_eq!(card.hold, Some(SkillHold::OtherVersion));
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert!(lines(&f).is_empty());
}

#[test]
fn ux_skill_50_a_plain_web_save_to_a_held_skill_flows() {
    let f = held();
    let registry = f.setup.home.join("registry");
    let md = skill_md("Hand job one to a helper.\n");
    // Drafted on the version the app read, as a web app does.
    let read = std::collections::BTreeMap::from([(
        std::path::PathBuf::from("SKILL.md"),
        skill_md(FIRST).into_bytes(),
    )]);
    let generated = crate::skill_grow::ToolFileLines::nothing_generated();
    let render = |_: &str, _: &str| -> anyhow::Result<wenlan_core::rulesync_skill::SkillFiles> {
        Ok(std::collections::BTreeMap::new())
    };
    let response = super::web_suggestions::suggest_on(
        &f.setup,
        "Claude web",
        WebSuggestRequest::Skill {
            name: NAME.into(),
            skill_md: md,
            base_version: super::held_skills::files_version(&read),
        },
        &super::web_suggestions::Inputs {
            generated: &generated,
            registry_root: &registry,
            render: &render,
            render_skills: Some(&fixture_skill_renderer),
        },
    )
    .unwrap();
    assert_eq!(response.status, WebSuggestionStatus::Accepted);
    assert!(pending(&f).is_empty());
    assert_eq!(
        super::web_suggestions::skill_states(&f.setup)
            .unwrap()
            .get(NAME)
            .map(|state| state.status),
        Some(WebSuggestionStatus::Accepted)
    );
    assert!(copy(&f).contains("Hand job one to a helper."));
    let [sent] = lines(&f).try_into().unwrap();
    assert!(sent.from_ai_tool);
    assert_eq!(sent.name, NAME);
}

#[test]
fn ux_skill_50_a_new_save_does_not_flow_when_adopted_tool_copies_differ() {
    let f = Fixture::new();
    f.write(&format!(".claude/skills/{NAME}/SKILL.md"), &skill_md(FIRST));
    f.write(
        &format!(".codex/skills/{NAME}/SKILL.md"),
        &skill_md("Other version.\n"),
    );
    f.adopt_from_plan();
    f.sync_with("");
    assert!(f.setup.adopted_skill_names().unwrap().contains(NAME));
    assert!(f.setup.adopted_skill_source(NAME).unwrap().is_none());

    save(&f, "wenlan-cli", "Hand job one to a helper.\n");
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::ToolHasOwnVersion));
}

#[test]
fn ux_skill_50_a_web_and_local_save_of_different_texts_both_wait() {
    let f = held();
    let adopted = f.setup.adopted_skill_names().unwrap();
    let registry = f.setup.home.join("registry");
    let web_md = skill_md("Web version.\n");
    skills::propose_web_skill(&f.setup, &registry, &adopted, NAME, "Claude web", |_| {
        Ok(skills::WebSkillCheck {
            skill_md: web_md.clone().into_bytes(),
            base_changed: false,
            base_conflict: false,
        })
    })
    .unwrap();
    save(&f, "wenlan-cli", "Local version.\n");

    let waiting = pending(&f);
    assert_eq!(waiting.len(), 2, "{waiting:?}");
    assert!(waiting
        .iter()
        .all(|card| card.hold == Some(SkillHold::OtherVersion)));
    for card in &waiting {
        assert_shown_reason_is_the_blocking_check(&f, card, "web and local versions");
    }
    assert!(!flow(&f));
    assert!(copy(&f).contains(FIRST));
    assert!(lines(&f).is_empty());
}

/// One refusal for each rare case that must stay a question.
#[test]
fn ux_skill_50_unsafe_saves_stay_questions() {
    let key = "Use Authorization: Bearer Z8sm1sFz7dJ5dKwS9E4nyP2g to call it.\n";
    let cases: [(&str, SaveSkillRequest, SkillHold); 5] = [
        (
            "a command",
            request("Run it:\n\n```sh\nrm -rf build\n```\n", &[]),
            SkillHold::RunsCommand,
        ),
        ("a key", request(key, &[]), SkillHold::LooksLikeKey),
        (
            "an added file",
            request(FIRST, &[("data.json", "{}\n")]),
            SkillHold::FileAddedOrRemoved,
        ),
        (
            "a script",
            request("Run scripts/go.sh when done.\n", &[]),
            SkillHold::RunsCommand,
        ),
        (
            "a command run by the tool",
            request("Today is !`date`.\n", &[]),
            SkillHold::RunsCommand,
        ),
    ];
    for (what, request, hold) in cases {
        let f = held();
        skills::propose_for_test(&f.setup, "wenlan-cli", &request).unwrap();
        assert!(!flow(&f), "{what} went on by itself");
        assert_eq!(pending(&f).len(), 1, "{what}");
        // The card says why it asks, from the check that stopped it.
        assert_eq!(pending(&f)[0].hold, Some(hold), "{what}");
        assert_shown_reason_is_the_blocking_check(&f, &pending(&f)[0], what);
        assert!(copy(&f).contains(FIRST), "{what}");
        assert!(lines(&f).is_empty(), "{what}");
    }
}

/// A save that adds a document goes on when it is made, and Undo takes the
/// document and the folder made for it away again.
#[test]
fn ux_skill_50_an_added_document_goes_on_and_undo_removes_it() {
    let f = held();
    let body = "Read references/sources.md first.\n";
    let sources = "references/sources.md";
    let request = request(body, &[(sources, "Where this comes from.\n")]);
    let save = || {
        let card = skills::propose_for_test(&f.setup, "wenlan-cli", &request).unwrap();
        skills::flow_agent_save_where(&f.setup, &card.id, true, fixture_skill_renderer)
    };
    save().unwrap().unwrap();
    assert!(pending(&f).is_empty());
    for root in [".agents/skills", ".claude/skills"] {
        assert!(f.text(&format!("{root}/{NAME}/SKILL.md")).contains(body));
        assert_eq!(
            f.text(&format!("{root}/{NAME}/{sources}")),
            "Where this comes from.\n"
        );
    }
    let [sent] = lines(&f).try_into().unwrap();
    skills::undo_sent_edit(&f.setup, &sent.id, fixture_skill_renderer).unwrap();
    for root in [".agents/skills", ".claude/skills"] {
        let folder = f.setup.home.join(root).join(NAME);
        assert!(!folder.join("references").exists());
        assert!(f.text(&format!("{root}/{NAME}/SKILL.md")).contains(FIRST));
    }
    // The text that was undone asks.
    save().unwrap_err();
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::UndoneBefore));
}

/// A very long SKILL.md does not end the checks: a command in it or in the
/// document beside it still asks.
#[test]
fn ux_skill_50_a_long_skill_does_not_hide_a_command_in_an_added_document() {
    let long = "One more plain line.\n".repeat(2_000);
    let command = "Run it:\n\n```sh\nrm -rf build\n```\n";
    for (body, notes) in [
        (long.clone(), command),
        (format!("{long}{command}"), "Plain notes.\n"),
    ] {
        let f = held();
        let card = skills::propose_for_test(
            &f.setup,
            "wenlan-cli",
            &request(&body, &[("notes.md", notes)]),
        )
        .unwrap();
        skills::flow_agent_save_where(&f.setup, &card.id, true, fixture_skill_renderer)
            .unwrap_err();
        assert_eq!(pending(&f)[0].hold, Some(SkillHold::RunsCommand));
    }
}

/// A file of the same name that a tool already has is never written over.
#[test]
fn ux_skill_50_an_added_document_never_replaces_a_tools_own_file() {
    let f = held();
    let own = format!(".agents/skills/{NAME}/notes.md");
    f.write(&own, "My own notes.\n");
    let card = skills::propose_for_test(
        &f.setup,
        "wenlan-cli",
        &request(FIRST, &[("notes.md", "Other notes.\n")]),
    )
    .unwrap();
    skills::flow_agent_save_where(&f.setup, &card.id, true, fixture_skill_renderer).unwrap_err();
    assert_eq!(f.text(&own), "My own notes.\n");
    assert!(lines(&f).is_empty());
}

/// A card that already waits because it adds a document is the person's to
/// answer: a later pass does not send it.
#[test]
fn ux_skill_50_a_waiting_card_that_adds_a_document_stays_a_question() {
    let f = held();
    skills::propose_for_test(
        &f.setup,
        "wenlan-cli",
        &request(FIRST, &[("notes.md", "More notes.\n")]),
    )
    .unwrap();
    assert!(!flow(&f));
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::FileAddedOrRemoved));
    assert!(lines(&f).is_empty());
}

#[test]
fn ux_skill_50_a_plain_new_shared_skill_flows_by_itself() {
    let f = held();
    let mut new = request("Do the flows-new thing.\n", &[]);
    new.name = "flows-new".into();
    skills::propose_for_test(&f.setup, "wenlan-cli", &new).unwrap();
    assert!(flow(&f));
    assert!(pending(&f).is_empty());
    assert!(f
        .text(".agents/skills/flows-new/SKILL.md")
        .contains("Do the flows-new thing."));
    let [sent] = lines(&f).try_into().unwrap();
    assert!(sent.from_ai_tool);
    assert_eq!(sent.name, "flows-new");
    assert!(sent.added);
    skills::undo_sent_edit(&f.setup, &sent.id, fixture_skill_renderer).unwrap();
    for root in [".agents/skills", ".claude/skills"] {
        assert!(!f.setup.home.join(root).join("flows-new").exists());
    }
    assert!(!skills::kept_skill_names(&f.setup.data)
        .unwrap()
        .contains("flows-new"));
    skills::propose_for_test(&f.setup, "wenlan-cli", &new).unwrap();
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
}

#[test]
fn ux_skill_50_undo_new_skill_refuses_an_edited_tool_copy() {
    let f = held();
    let mut new = request("Do the undo-new thing.\n", &[]);
    new.name = "undo-new".into();
    skills::propose_for_test(&f.setup, "wenlan-cli", &new).unwrap();
    assert!(flow(&f));
    let [sent] = lines(&f).try_into().unwrap();
    f.write(".agents/skills/undo-new/SKILL.md", "Changed.\n");
    let error = skills::undo_sent_edit(&f.setup, &sent.id, fixture_skill_renderer).unwrap_err();
    assert!(error
        .to_string()
        .contains("This change can no longer be undone"));
    assert_eq!(f.text(".agents/skills/undo-new/SKILL.md"), "Changed.\n");
    assert!(f
        .text(".claude/skills/undo-new/SKILL.md")
        .contains("Do the undo-new thing."));
    assert!(skills::kept_skill_names(&f.setup.data)
        .unwrap()
        .contains("undo-new"));
}

#[test]
fn ux_skill_50_a_plain_new_web_skill_flows_and_is_recorded_as_accepted() {
    let f = held();
    let name = "web-brand-new";
    let registry = f.setup.home.join("registry");
    let generated = crate::skill_grow::ToolFileLines::nothing_generated();
    let render = |_: &str, _: &str| -> anyhow::Result<wenlan_core::rulesync_skill::SkillFiles> {
        Ok(std::collections::BTreeMap::new())
    };
    let response = super::web_suggestions::suggest_on(
        &f.setup,
        "Claude web",
        WebSuggestRequest::Skill {
            name: name.into(),
            skill_md: skill_md_for(name, "Do the web thing.\n"),
            base_version: String::new(),
        },
        &super::web_suggestions::Inputs {
            generated: &generated,
            registry_root: &registry,
            render: &render,
            render_skills: Some(&fixture_skill_renderer),
        },
    )
    .unwrap();
    assert_eq!(response.status, WebSuggestionStatus::Accepted);
    let [sent] = lines(&f).try_into().unwrap();
    assert_eq!(response.told.as_deref(), Some(format!("Added {name} to 2 tools. The person can undo it on the Skills page or with `wenlan rules review {} undo`.", sent.id).as_str()));
    assert!(pending(&f).is_empty());
    assert!(f
        .text(".agents/skills/web-brand-new/SKILL.md")
        .contains("Do the web thing."));
    assert_eq!(
        super::web_suggestions::skill_states(&f.setup)
            .unwrap()
            .get(name)
            .map(|state| state.status),
        Some(WebSuggestionStatus::Accepted)
    );
}

#[test]
fn ux_skill_50_a_new_skill_with_an_existing_tool_copy_stays_a_question() {
    let f = held();
    let mut new = request("Do the new thing.\n", &[]);
    new.name = "brand-new".into();
    f.write(
        ".agents/skills/brand-new/SKILL.md",
        &skill_md("Do the new thing.\n"),
    );
    skills::propose_for_test(&f.setup, "wenlan-cli", &new).unwrap();
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert_eq!(pending(&f)[0].hold, Some(SkillHold::ToolHasOwnVersion));
    assert!(lines(&f).is_empty());
}

#[test]
fn ux_skill_50_a_new_skill_with_a_command_stays_a_question() {
    let f = held();
    let mut new = request("Run it: !`date`.\n", &[]);
    new.name = "command-skill".into();
    skills::propose_for_test(&f.setup, "wenlan-cli", &new).unwrap();
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert!(!f
        .setup
        .home
        .join(".agents/skills/command-skill/SKILL.md")
        .exists());
    assert!(lines(&f).is_empty());
}

#[test]
fn ux_skill_50_a_save_during_an_interrupted_review_is_refused_and_the_held_draft_stays() {
    let f = held();
    let held_card = skills::propose_for_test(
        &f.setup,
        "codex",
        &request("Hand job held to a helper.\n", &[]),
    )
    .unwrap();
    skills::hold_for_test(&f.setup, &held_card.id).unwrap();
    let refused = skills::propose_for_test(
        &f.setup,
        "claude-code",
        &request("Hand job two to a helper.\n", &[]),
    )
    .unwrap_err()
    .to_string();
    assert!(refused.contains("middle of reviewing"), "{refused}");
    let waiting = pending(&f);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].id, held_card.id);
    // Nothing goes on by itself under the hold.
    assert!(!flow(&f));
    assert!(copy(&f).contains(FIRST));
}

#[test]
fn ux_skill_50_the_same_name_in_another_scope_is_its_own_card() {
    let f = held();
    save(&f, "codex", "Hand job one to a helper.\n");
    let mut own = request("Hand job two to a helper.\n", &[]);
    own.scope = SavedSkillScope::Tool {
        tool: wenlan_types::rulesync_skill::SavedSkillTool::Codex,
    };
    skills::propose_for_test(&f.setup, "claude-code", &own).unwrap();
    let waiting = pending(&f);
    assert_eq!(waiting.len(), 2, "{waiting:?}");
    assert!(waiting.iter().all(|card| card.other_versions.is_empty()));
}

/// A text the person undid asks again when it comes back with trailing
/// spaces or other blank lines.
#[test]
fn ux_skill_50_an_undone_text_with_trailing_spaces_still_asks() {
    let f = held();
    let one = "Hand job one to a helper.\n";
    save(&f, "wenlan-cli", one);
    assert!(flow(&f));
    let listed = lines(&f);
    skills::undo_sent_edit(&f.setup, &listed[0].id, fixture_skill_renderer).unwrap();
    for body in [
        "Hand job one to a helper.  \n",
        "Hand job one to a helper.\n\n\n",
        "\nHand job one to a helper.\t\n",
    ] {
        save(&f, "wenlan-cli", body);
        assert!(!flow(&f), "{body:?} went on by itself");
        assert_eq!(pending(&f).len(), 1);
        assert!(copy(&f).contains(FIRST));
    }
}

#[test]
fn ux_skill_50_a_skill_from_an_author_stays_a_question() {
    let f = held();
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest
        .master
        .skills
        .push(wenlan_core::rulesync_adopt::AdoptedSkill {
            name: NAME.into(),
            shared: true,
            targets: Default::default(),
            locations: Default::default(),
            files: wenlan_core::rulesync_skill::uploaded_files(&request(FIRST, &[])).unwrap(),
            upstream: Some(wenlan_types::rulesync::SkillUpstream::Npm {
                package: "muse".into(),
                version: "1.0.0".into(),
                directory: String::new(),
            }),
        });
    f.setup.save(&manifest).unwrap();
    save(&f, "wenlan-cli", "Hand job author to a helper.\n");
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert!(copy(&f).contains(FIRST));
    assert!(lines(&f).is_empty());
}

#[test]
fn ux_skill_50_a_tool_that_keeps_its_own_version_stays_a_question() {
    let f = held();
    let own = wenlan_core::rulesync_skill::uploaded_files(&request("Own version.\n", &[])).unwrap();
    skills::keep_for_test(
        &f.setup,
        NAME,
        SavedSkillScope::Tool {
            tool: wenlan_types::rulesync_skill::SavedSkillTool::ClaudeCode,
        },
        own,
    )
    .unwrap();
    save(&f, "wenlan-cli", "Hand job own to a helper.\n");
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert!(copy(&f).contains(FIRST));
    assert!(lines(&f).is_empty());
}

#[test]
fn ux_skill_50_a_daemon_listening_beyond_this_computer_sends_nothing() {
    let f = held();
    let card = skills::propose_for_test(
        &f.setup,
        "wenlan-cli",
        &request("Hand job one to a helper.\n", &[]),
    )
    .unwrap();
    let error = skills::flow_agent_save_where(&f.setup, &card.id, false, fixture_skill_renderer)
        .unwrap_err()
        .to_string();
    assert!(error.contains("beyond this computer"), "{error}");
    assert!(copy(&f).contains(FIRST));
    assert_eq!(pending(&f).len(), 1);
    // The same save goes on where the daemon listens only here.
    assert!(
        skills::flow_agent_save_where(&f.setup, &card.id, true, fixture_skill_renderer)
            .unwrap()
            .is_some()
    );
}

/// A key or a hidden character in a file other than SKILL.md stays a question.
#[test]
fn ux_skill_50_a_key_or_hidden_character_in_another_file_stays_a_question() {
    let key = "Bearer Z8sm1sFz7dJ5dKwS9E4nyP2g\n";
    let f = held_with_notes();
    skills::propose_for_test(
        &f.setup,
        "wenlan-cli",
        &request(FIRST, &[("notes.md", key)]),
    )
    .unwrap();
    assert!(!flow(&f), "a key went on by itself");
    assert_eq!(pending(&f).len(), 1);
    assert!(copy(&f).contains(FIRST));
    assert!(lines(&f).is_empty());
    // A hidden character is also refused when the file is saved; the check
    // that lets a change go on by itself refuses it as well.
    let files = |notes: &str| -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
        [
            ("SKILL.md".into(), skill_md(FIRST).into_bytes()),
            ("notes.md".into(), notes.as_bytes().to_vec()),
        ]
        .into()
    };
    let check = |notes: &str| {
        super::web_suggestions::plain_skill_files(NAME, &files("Notes.\n"), &files(notes))
    };
    assert!(check("Notes\u{200b}.\n").is_err());
    assert!(check("Notes\u{202e}.\n").is_err());
    assert!(check(key).is_err());
    assert!(check("More notes.\n").is_ok());
    // A plain edit of the same file goes on.
    let f = held_with_notes();
    skills::propose_for_test(
        &f.setup,
        "wenlan-cli",
        &request(FIRST, &[("notes.md", "More notes.\n")]),
    )
    .unwrap();
    assert!(flow(&f));
    assert_eq!(
        f.text(&format!(".agents/skills/{NAME}/notes.md")),
        "More notes.\n"
    );
}

/// A skill Wenlan has not saved yet, only brought in from the tools: it goes
/// on only while every tool still holds exactly the text brought in.
#[test]
fn ux_skill_50_a_brought_in_skill_goes_on_only_while_every_copy_is_unchanged() {
    let brought_in = |edit_a_copy: bool| {
        let f = Fixture::new();
        let original = format!(".claude/skills/{NAME}/SKILL.md");
        fs::create_dir_all(f.setup.home.join(&original).parent().unwrap()).unwrap();
        f.write(&original, &skill_md(FIRST));
        f.adopt_from_plan();
        assert!(f.sync_with("").blocked.is_empty());
        assert!(f.setup.adopted_skill_source(NAME).unwrap().is_some());
        if edit_a_copy {
            f.write(
                &format!(".claude/skills/{NAME}/SKILL.md"),
                &skill_md("A tool edited its own copy.\n"),
            );
        }
        skills::propose_for_test(
            &f.setup,
            "wenlan-cli",
            &request("Hand job one to a helper.\n", &[]),
        )
        .unwrap();
        f
    };
    let claude = |f: &Fixture| f.text(&format!(".claude/skills/{NAME}/SKILL.md"));
    let f = brought_in(false);
    assert!(flow(&f), "an unchanged copy should go on");
    assert!(claude(&f).contains("Hand job one"));
    let f = brought_in(true);
    assert!(!flow(&f));
    assert_eq!(pending(&f).len(), 1);
    assert!(claude(&f).contains("A tool edited its own copy."));
    assert!(!claude(&f).contains("Hand job one"));

    // Leaving its card out remembers the text even though Wenlan has not
    // saved the skill: once the copies match again, the same text still asks.
    let [card] = pending(&f).try_into().unwrap();
    review(
        &f,
        &card.id,
        wenlan_types::rulesync_skill::SkillReviewAction::Dismiss,
    );
    f.write(&format!(".claude/skills/{NAME}/SKILL.md"), &skill_md(FIRST));
    skills::propose_for_test(
        &f.setup,
        "wenlan-cli",
        &request("Hand job one to a helper.\n", &[]),
    )
    .unwrap();
    assert!(!flow(&f), "a left-out text must ask again");
    assert!(!claude(&f).contains("Hand job one"));
}

/// A skill saved in Wenlan and sent to every tool is told like any other when
/// the person deletes it by hand from one tool, also from the one it came
/// from, and goes back whole.
/// `wenlan backup restore` brings back the record that the tools hold the
/// skill, while its copies went with the removal after the backup.
#[test]
fn ux_cli_22_skills_gone_since_the_backup_go_back_to_the_tools() {
    // One saved in Wenlan, and one brought in with the person's setup.
    let brought_in = || {
        let f = Fixture::new();
        for root in [".agents", ".claude"] {
            let folder = format!("{root}/skills/{NAME}");
            fs::create_dir_all(f.setup.home.join(&folder)).unwrap();
            f.write(&format!("{folder}/SKILL.md"), &skill_md(FIRST));
        }
        f.adopt_from_plan();
        f.sync_with("");
        f
    };
    for (f, saved) in [(held(), true), (brought_in(), false)] {
        let copies =
            [".agents", ".claude"].map(|root| f.setup.home.join(root).join("skills").join(NAME));
        let was = copies
            .each_ref()
            .map(|copy| fs::read(copy.join("SKILL.md")).unwrap());
        for copy in &copies {
            fs::remove_dir_all(copy).unwrap();
        }
        let mark = f.setup.data.join(SKILLS_GO_BACK);
        fs::write(&mark, "").unwrap();
        let report = f.sync_with("");
        assert!(report.blocked.is_empty(), "{report:?}");
        let now = copies
            .each_ref()
            .map(|copy| fs::read(copy.join("SKILL.md")).unwrap());
        assert_eq!(now, was);
        assert!(f.setup.removed_by_hand_lines().unwrap().is_empty());
        // Only that first sync: one deleted later is the person's choice.
        assert!(!mark.exists());
        // A tool with no skills folder yet gets its copy once it has one.
        let skills = copies[1].parent().unwrap();
        fs::remove_dir_all(skills).unwrap();
        fs::remove_dir_all(&copies[0]).unwrap();
        fs::write(&mark, "").unwrap();
        f.sync_with("");
        assert!(copies[0].exists() && !copies[1].exists());
        assert!(mark.exists());
        fs::create_dir(skills).unwrap();
        f.sync_with("");
        assert!(copies[1].join("SKILL.md").is_file());
        assert!(!mark.exists());
        // A mark that can't be read still brings every copy back.
        fs::remove_dir_all(&copies[0]).unwrap();
        fs::write(&mark, [0xff]).unwrap();
        f.sync_with("");
        assert!(copies[0].join("SKILL.md").is_file() && !mark.exists());
        // Wenlan starts after another restore with every copy there, so one
        // deleted after that stays out, also with no sync in between.
        fs::write(&mark, "").unwrap();
        f.setup.name_skills_that_go_back().unwrap();
        assert!(!mark.exists());
        if saved {
            fs::remove_dir_all(&copies[0]).unwrap();
            f.sync_with("");
            assert!(!copies[0].exists());
        }
    }
}

#[test]
fn ux_skill_46_a_saved_skill_removed_by_hand_from_one_tool_is_told_too() {
    let accept = wenlan_types::rulesync_skill::SkillReviewAction::Accept;
    // Taken in from one tool, then sent to every tool by a save.
    let adopted = || {
        let f = Fixture::new();
        let original = format!(".claude/skills/{NAME}");
        fs::create_dir_all(f.setup.home.join(&original)).unwrap();
        f.write(&format!("{original}/SKILL.md"), &skill_md(FIRST));
        f.adopt_from_plan();
        f.sync_with("");
        save(&f, "codex", "Hand small jobs to one helper.\n");
        let card = pending(&f).remove(0);
        review(&f, &card.id, accept);
        f
    };
    for f in [held(), adopted()] {
        for (root, other, tool) in [
            (".agents", ".claude", "Codex"),
            (".claude", ".agents", "Claude Code"),
        ] {
            let folder = f.setup.home.join(root).join("skills").join(NAME);
            assert!(folder.join("SKILL.md").is_file(), "{tool}");
            fs::remove_dir_all(&folder).unwrap();
            for _ in 0..2 {
                let report = f.sync_with("");
                assert!(report.blocked.is_empty(), "{tool} {report:?}");
                assert!(!folder.exists(), "{tool}");
                let told = f.setup.removed_by_hand_lines().unwrap();
                assert_eq!(told.len(), 1, "{tool} {told:?}");
                assert_eq!(told[0].name, NAME);
                assert_eq!(told[0].tools, [tool]);
            }
            // A change for every tool leaves it out there and still goes on.
            let body = format!("Hand small jobs over. Not in {tool}.\n");
            let before = f.text(&format!("{other}/skills/{NAME}/SKILL.md"));
            let added = request(&body, &[("notes.md", "Notes.\n")]);
            skills::propose_for_test(&f.setup, "codex", &added).unwrap();
            let card = pending(&f).remove(0);
            review(&f, &card.id, accept);
            assert!(!folder.exists(), "{tool}");
            assert!(f
                .text(&format!("{other}/skills/{NAME}/SKILL.md"))
                .contains(&body));
            // Undo there and back works while the copy is left out.
            let receipt = lines(&f).remove(0);
            skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
            assert_eq!(f.text(&format!("{other}/skills/{NAME}/SKILL.md")), before);
            assert!(!folder.exists(), "{tool}");
            let card = pending(&f).remove(0);
            review(&f, &card.id, accept);
            assert!(f.sync_with("").blocked.is_empty());
            // Restore still knows what each file was before Wenlan, new ones too.
            let known = f.setup.load().unwrap().unwrap();
            assert!(known
                .delivered
                .keys()
                .any(|path| path.ends_with("notes.md")));
            for path in known.delivered.keys() {
                assert!(known.backup.contains_key(path), "{}", path.display());
            }
            // An old reason saved by a share never stands in for this one.
            let mut manifest = f.setup.load().unwrap().unwrap();
            manifest
                .skill_share_reasons
                .insert(NAME.into(), "Another tool has its own copy.".into());
            f.setup.save(&manifest).unwrap();
            assert_eq!(
                tile_reason(&f),
                Some(format!("Not in {tool} because you removed it there.")),
            );
            let id = f.setup.removed_by_hand_lines().unwrap()[0].id.clone();
            f.setup
                .undo_removed_by_hand(&id, fixture_skill_renderer)
                .unwrap();
            assert!(f.setup.removed_by_hand_lines().unwrap().is_empty());
            let report = f.sync_with("");
            assert!(report.blocked.is_empty(), "{tool} {report:?}");
            let back = fs::read_to_string(folder.join("SKILL.md")).unwrap();
            assert!(back.contains(&body), "{tool} {back}");
        }
        // The last copy is told too, not silently gone.
        for root in [".agents", ".claude"] {
            fs::remove_dir_all(f.setup.home.join(root).join("skills").join(NAME)).unwrap();
            f.sync_with("");
        }
        let told = f.setup.removed_by_hand_lines().unwrap();
        assert_eq!(told.len(), 2, "{told:?}");
        // A change now writes nothing, and each goes back with the new text.
        save(&f, "codex", "The newest text.\n");
        let card = pending(&f).remove(0);
        review(&f, &card.id, accept);
        for line in told {
            f.setup
                .undo_removed_by_hand(&line.id, fixture_skill_renderer)
                .unwrap();
        }
        for root in [".agents", ".claude"] {
            let text = f.text(&format!("{root}/skills/{NAME}/SKILL.md"));
            assert!(text.contains("The newest text."), "{root} {text}");
        }
    }
}

/// Undo of a brand-new skill whose copy the person deleted in one tool takes
/// the others away and leaves nothing asking or listed.
#[test]
fn ux_skill_46_undo_of_a_new_skill_with_one_copy_deleted_leaves_nothing_behind() {
    let f = Fixture::new();
    f.adopt_from_plan();
    save(&f, "codex", FIRST);
    assert!(flow(&f));
    fs::remove_dir_all(f.setup.home.join(".agents/skills").join(NAME)).unwrap();
    f.sync_with("");
    assert_eq!(f.setup.removed_by_hand_lines().unwrap().len(), 1);
    let receipt = lines(&f).remove(0);
    skills::undo_sent_edit(&f.setup, &receipt.id, fixture_skill_renderer).unwrap();
    for _ in 0..2 {
        let report = f.sync_with("");
        assert!(report.blocked.is_empty(), "{report:?}");
    }
    assert!(!f.setup.home.join(".claude/skills").join(NAME).exists());
    assert!(f.setup.removed_by_hand_lines().unwrap().is_empty());
}

/// Why the saved skill's tile says it is not in every tool.
fn tile_reason(f: &Fixture) -> Option<String> {
    use super::held_skills::{held_skills, place_on_disk, stated_reasons};
    let manifest = f.setup.load().unwrap().unwrap();
    let adopted = &manifest.master.skills;
    let saved = vec![(
        NAME.to_owned(),
        wenlan_types::held_skills::HeldSkillScope::Every,
        std::collections::BTreeMap::from([("SKILL.md".into(), skill_md(FIRST).into_bytes())]),
    )];
    let mut tiles: Vec<_> = held_skills(adopted, saved, Default::default(), &Default::default())
        .into_iter()
        .map(|skill| skill.summary)
        .collect();
    let managed: Vec<&str> = f.setup.enrolled_target_ids().unwrap().into_iter().collect();
    place_on_disk(&f.setup.home, &managed, adopted, &mut tiles);
    stated_reasons(&f.setup.home, &f.setup.data, &manifest, &mut tiles);
    assert_eq!(tiles.len(), 1);
    tiles[0].reason.clone()
}
