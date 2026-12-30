// SPDX-License-Identifier: Apache-2.0
//! UX-SKILL-53: one skill several tools each keep as their own copy is one
//! card when the texts differ and no card when they read the same.

use super::tests::{fixture_skill_renderer, Fixture};
use crate::error::ServerError;
use crate::rulesync_registry::{self as skills, skill_ai_tool as ai_tool};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};
use wenlan_types::personal_rules::AiToolAnswerSource;
use wenlan_types::rulesync::LeftOutReason;
use wenlan_types::rulesync_skill::{
    AiToolSkillAnswerRequest, AiToolWaitingSkill, SaveSkillRequest, SaveSkillResult,
    SavedSkillScope, SavedSkillTool, SkillPick, SkillProposal, SkillReviewAction,
    SkillReviewRequest,
};

const CLAUDE: &str = ".claude/skills/eli5/SKILL.md";
const CODEX: &str = ".agents/skills/eli5/SKILL.md";

fn two_tools(claude: &str, codex: &str) -> Fixture {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".claude/skills")).unwrap();
    fs::create_dir_all(f.setup.home.join(".agents/skills")).unwrap();
    f.adopt_from_plan();
    for (path, text) in [(CLAUDE, claude), (CODEX, codex)] {
        fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
        f.write(path, text);
    }
    f
}

/// Codex's copy is the older one, an hour back.
fn codex_is_older(f: &Fixture) {
    let file = fs::File::options()
        .write(true)
        .open(f.setup.home.join(CODEX))
        .unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
}

fn pending(f: &Fixture) -> Vec<SkillProposal> {
    let enrolled = f.setup.enrolled_target_ids().unwrap();
    skills::pending_skill_reviews(&f.setup, &enrolled).unwrap()
}

fn answer(f: &Fixture, id: &str, action: SkillReviewAction) {
    answer_for(f, id, action, None);
}

fn answer_for(f: &Fixture, id: &str, action: SkillReviewAction, scope: Option<SavedSkillScope>) {
    let ask = |action, token| {
        skills::review_and_settle(
            &f.setup,
            SkillReviewRequest {
                id: id.into(),
                action,
                scope,
                token,
            },
            |_| Ok(()),
            fixture_skill_renderer,
        )
        .unwrap()
    };
    let token = (action == SkillReviewAction::Accept).then(|| {
        match ask(SkillReviewAction::Preview, None) {
            SaveSkillResult::ReviewPreview { delivery, .. } => {
                assert!(delivery.blocked.is_empty(), "{:?}", delivery.blocked);
                delivery.token
            }
            other => panic!("{other:?}"),
        }
    });
    ask(action, token);
}

#[test]
fn ux_skill_53_copies_that_read_the_same_ask_nothing() {
    let f = two_tools(
        "---\nname: eli5\ndescription: Explain it simply\n---\n\nBody.\n",
        "---\r\nname: eli5\r\ndescription: >\r\n  Explain it\r\n  simply\r\n---\r\nBody.  \r\n\r\n",
    );
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(synced.proposals.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty());
    assert!(!skills::has_pending_skill_reviews(&f.setup.data).unwrap());
    // Nothing was written in either tool.
    assert!(f.text(CODEX).contains("\r\n"));
}

#[test]
fn ux_skill_53_copies_that_differ_are_one_card_and_the_newer_wins() {
    let f = two_tools(
        "---\nname: eli5\ndescription: Explain it simply\n---\nNewer body.\n",
        "---\nname: eli5\ndescription: Explain it simply\n---\nOlder body.\n",
    );
    codex_is_older(&f);
    let synced = f.sync_with("");
    // One card for the skill, never one for each tool.
    let [card] = pending(&f).try_into().unwrap();
    // One reason for one card, not one for each tool.
    assert_eq!(synced.blocked.len(), 1, "{synced:?}");
    let twin = card.twin.clone().unwrap();
    assert_eq!(twin.newer, SavedSkillTool::ClaudeCode);
    assert_eq!(twin.older, [SavedSkillTool::Codex]);
    let diff = card.files[0].diff.as_deref().unwrap();
    assert!(
        diff.contains("Newer body") && diff.contains("Older body"),
        "{diff}"
    );

    answer(&f, &card.id, SkillReviewAction::Accept);
    assert!(f.text(CODEX).contains("Newer body"));
    assert!(f.text(CLAUDE).contains("Newer body"));
    // A tool that did not have the skill is not given it.
    assert!(!f.setup.home.join(".cursor/skills/eli5").exists());
    assert!(!f.setup.home.join(".gemini/skills/eli5").exists());
    assert!(pending(&f).is_empty());
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty());
}

#[test]
fn ux_skill_53_keeping_each_tools_own_asks_again_only_when_one_changes() {
    let f = two_tools(
        "---\nname: eli5\ndescription: Explain it simply\n---\nNewer body.\n",
        "---\nname: eli5\ndescription: Explain it simply\n---\nOlder body.\n",
    );
    codex_is_older(&f);
    f.sync_with("");
    let [card] = pending(&f).try_into().unwrap();
    answer(&f, &card.id, SkillReviewAction::Dismiss);
    assert!(pending(&f).is_empty());
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty());
    assert!(f.text(CODEX).contains("Older body"));
    f.write(
        CODEX,
        "---\nname: eli5\ndescription: Explain it simply\n---\nThird body.\n",
    );
    f.sync_with("");
    assert_eq!(pending(&f).len(), 1);
}

const NEWER: &str = "---\nname: eli5\ndescription: Explain it simply\n---\nNewer body.\n";
const OLDER: &str = "---\nname: eli5\ndescription: Explain it simply\n---\nOlder body.\n";

#[test]
fn ux_skill_53_a_copy_that_runs_something_is_not_grouped() {
    let f = two_tools(NEWER, OLDER);
    // Only the older copy carries a script.
    fs::create_dir_all(f.setup.home.join(".agents/skills/eli5/scripts")).unwrap();
    f.write(".agents/skills/eli5/scripts/run.sh", "#!/bin/sh\necho hi\n");
    let card = {
        codex_is_older(&f);
        f.sync_with("");
        pending(&f)
    };
    assert!(card.iter().all(|card| card.twin.is_none()), "{card:?}");
}

#[test]
fn ux_skill_53_a_copy_in_a_git_checkout_is_not_grouped() {
    let f = two_tools(NEWER, OLDER);
    fs::create_dir_all(f.setup.home.join(".agents/.git")).unwrap();
    codex_is_older(&f);
    f.sync_with("");
    assert!(
        pending(&f).iter().all(|card| card.twin.is_none()),
        "{:?}",
        pending(&f)
    );
}

#[test]
fn ux_skill_53_restore_brings_back_the_older_copy() {
    let f = two_tools(NEWER, OLDER);
    codex_is_older(&f);
    f.sync_with("");
    let card = twin_card_or_first(&f);
    answer(&f, &card.id, SkillReviewAction::Accept);
    assert!(f.text(CODEX).contains("Newer body"));
    let restored = f.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert!(f.text(CODEX).contains("Older body"), "{}", f.text(CODEX));
}

fn twin_card_or_first(f: &Fixture) -> SkillProposal {
    let all = pending(f);
    all.into_iter()
        .find(|card| card.twin.is_some())
        .expect("a twin card")
}

/// Copies that differ ask nothing: the newest is used in every tool that
/// holds the skill, the Rules page says so once, and Undo gives the older
/// tool its own copy back (the 12-10 intent: newest wins, told once, Undo).
#[test]
fn ux_skill_53_the_newest_copy_is_used_everywhere_with_undo() {
    let f = two_tools(NEWER, OLDER);
    codex_is_older(&f);
    f.sync_with("");
    assert_eq!(pending(&f).len(), 1);
    let sent = skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
    assert!(sent.answered);
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    assert!(f.text(CODEX).contains("Newer body"));
    assert!(f.text(CLAUDE).contains("Newer body"));
    assert!(!f.setup.home.join(".cursor/skills/eli5").exists());
    let [line] = skills::sent_edit_lines(&f.setup.data)
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(line.tool, "Claude Code");
    assert_eq!(line.tools, ["Codex"]);
    // The old and the new words, as every surface shows them (UX-ASK-5).
    let [change] = line.changes.unwrap().shown.try_into().unwrap();
    assert_eq!(change.old.as_deref(), Some("Older body."));
    assert_eq!(change.new.as_deref(), Some("Newer body."));
    assert_eq!(line.all_changes, [change]);
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));

    skills::undo_sent_edit(&f.setup, &line.id, fixture_skill_renderer).unwrap();
    assert!(f.text(CODEX).contains("Older body"), "{}", f.text(CODEX));
    assert!(f.text(CLAUDE).contains("Newer body"));
    assert!(skills::sent_edit_lines(&f.setup.data).unwrap().is_empty());
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
}

/// The 2026-12-29 setup: Wenlan took eli5 in while the tools held different
/// texts, and some copies were edited since. `edits` are the later texts.
fn taken_in(edits: &[(&str, &str)]) -> Fixture {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".config/opencode")).unwrap();
    f.write(".config/opencode/AGENTS.md", "Be brief.\n");
    for (path, body) in [
        (CLAUDE, "First body."),
        (ANTIGRAVITY, "First body."),
        (CODEX, "Older body."),
        (OPENCODE, "Older body."),
    ] {
        fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
        f.write(path, &text(body));
    }
    f.adopt_from_plan();
    f.sync_with("");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    for (hours, (path, body)) in edits.iter().rev().enumerate() {
        f.write(path, &text(body));
        fs::File::options()
            .write(true)
            .open(f.setup.home.join(path))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(60 * hours as u64))
            .unwrap();
    }
    f.sync_with("");
    f
}

const ANTIGRAVITY: &str = ".gemini/config/skills/eli5/SKILL.md";
const OPENCODE: &str = ".config/opencode/skills/eli5/SKILL.md";
const HOLDERS: [&str; 4] = [CLAUDE, ANTIGRAVITY, CODEX, OPENCODE];

fn text(body: &str) -> String {
    format!("---\nname: eli5\ndescription: Explain it simply\n---\n{body}\n")
}

/// Copies Wenlan took in that differ, edited apart since, are one card, and one
/// yes puts the newest in every tool that holds the skill.
#[test]
fn ux_skill_53_copies_taken_in_that_differ_are_one_card_and_one_yes_settles_them() {
    let f = taken_in(&[
        (CODEX, "Middle body."),
        (OPENCODE, "Another body."),
        (CLAUDE, "Newer body."),
    ]);
    let [card] = pending(&f).try_into().unwrap();
    assert_eq!(card.twin.unwrap().newer, SavedSkillTool::ClaudeCode);
    assert!(!send(&f));
    answer(&f, &card.id, SkillReviewAction::Accept);
    for path in HOLDERS {
        assert!(f.text(path).contains("Newer body"), "{path}");
    }
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
}

/// Two tools changed a skill differently: the question shows each wording,
/// the person can pick the older one too, and Undo gives every tool its own.
#[test]
fn ux_skill_53_the_person_picks_either_wording_and_can_undo() {
    let f = taken_in(&[(CODEX, "Middle body."), (CLAUDE, "Newer body.")]);
    let own: Vec<String> = HOLDERS.iter().map(|path| f.text(path)).collect();
    let [card] = pending(&f).try_into().unwrap();
    let (wordings, all_said) = card
        .twin
        .map(|twin| (twin.wordings, twin.all_said))
        .unwrap();
    let shown: Vec<_> = wordings
        .iter()
        .map(|one| (one.tools[0], one.says.join(" ")))
        .collect();
    assert_eq!(shown[0], (SavedSkillTool::ClaudeCode, "Newer body.".into()));
    assert_eq!(shown[1], (SavedSkillTool::Codex, "Middle body.".into()));
    // The two copies nobody changed are no choice.
    assert_eq!(shown.len(), 2);
    assert!(all_said);

    let picked = SavedSkillScope::Tool {
        tool: SavedSkillTool::Codex,
    };
    answer_for(&f, &card.id, SkillReviewAction::Accept, Some(picked));
    for path in HOLDERS {
        assert!(f.text(path).contains("Middle body"), "{path}");
    }
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));

    let [line] = skills::sent_edit_lines(&f.setup.data)
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(line.tool, "Codex");
    // Their own pick is no news to them.
    let told = wenlan_types::untold::Told::default();
    let untold = skills::untold_skills(&f.setup.data, &told).unwrap();
    assert!(untold.is_empty(), "{untold:?}");
    skills::undo_sent_edit(&f.setup, &line.id, fixture_skill_renderer).unwrap();
    let back: Vec<String> = HOLDERS.iter().map(|path| f.text(path)).collect();
    assert_eq!(back, own);
    f.sync_with("");
    let back: Vec<String> = HOLDERS.iter().map(|path| f.text(path)).collect();
    assert_eq!(back, own);
}

fn asked_in_chat(f: &Fixture) -> Vec<AiToolWaitingSkill> {
    ai_tool::skills_that_differ(&f.setup, |_| Ok(()), fixture_skill_renderer).unwrap()
}

fn answer_in_chat(
    f: &Fixture,
    asked: &AiToolWaitingSkill,
    pick: SkillPick,
    source: AiToolAnswerSource,
) -> Result<SaveSkillResult, ServerError> {
    let request = AiToolSkillAnswerRequest {
        id: asked.id.clone(),
        token: asked.token.clone(),
        source,
        pick: Some(pick),
    };
    ai_tool::answer_wording(&f.setup, &request, pick, |_| Ok(()), fixture_skill_renderer)
}

const USE_CODEX: SkillPick = SkillPick::Use {
    tool: SavedSkillTool::Codex,
};

/// The AI tool's question box gives both wordings and every tool a pick
/// reaches; the card's Undo gives each tool its own copy back.
#[test]
fn ux_skill_53_the_person_picks_a_wording_in_the_chat_and_can_undo() {
    let f = taken_in(&[(CODEX, "Middle body."), (CLAUDE, "Newer body.")]);
    let own: Vec<String> = HOLDERS.iter().map(|path| f.text(path)).collect();
    let [asked] = asked_in_chat(&f).try_into().unwrap();
    let says: Vec<_> = asked.wordings.iter().flat_map(|one| &one.says).collect();
    assert_eq!(says, ["Newer body.", "Middle body."]);
    assert_eq!(asked.tools.len(), HOLDERS.len(), "{:?}", asked.tools);

    let box_ = AiToolAnswerSource::HostPrompt;
    let refused = answer_in_chat(&f, &asked, USE_CODEX, AiToolAnswerSource::CardButton);
    assert!(refused.is_err(), "only the box answers");
    let cursor = SkillPick::Use {
        tool: SavedSkillTool::Cursor,
    };
    let refused = answer_in_chat(&f, &asked, cursor, box_);
    assert!(refused.is_err(), "only a wording that was shown");
    let texts = || -> Vec<String> { HOLDERS.iter().map(|path| f.text(path)).collect() };
    assert_eq!(texts(), own);

    let saved = answer_in_chat(&f, &asked, USE_CODEX, box_).unwrap();
    let SaveSkillResult::Saved {
        undo: Some(undo), ..
    } = saved
    else {
        panic!("{saved:?}");
    };
    assert!(texts().iter().all(|text| text.contains("Middle body")));
    assert!(asked_in_chat(&f).is_empty());

    let take_back = || skills::undo_saved_skill(&f.setup, &undo.code, fixture_skill_renderer);
    assert_eq!(take_back().unwrap(), Some(()));
    assert_eq!(texts(), own);
    assert_eq!(take_back().unwrap(), None);
}

#[test]
fn ux_skill_53_the_person_keeps_each_tools_own_in_the_chat() {
    let f = taken_in(&[(CODEX, "Middle body."), (CLAUDE, "Newer body.")]);
    let own: Vec<String> = HOLDERS.iter().map(|path| f.text(path)).collect();
    let [asked] = asked_in_chat(&f).try_into().unwrap();
    let kept = answer_in_chat(
        &f,
        &asked,
        SkillPick::KeepOwn,
        AiToolAnswerSource::HostPrompt,
    );
    assert!(matches!(kept, Ok(SaveSkillResult::Dismissed { .. })));
    f.sync_with("");
    let now: Vec<String> = HOLDERS.iter().map(|path| f.text(path)).collect();
    assert_eq!(now, own);
    assert!(asked_in_chat(&f).is_empty());
}

/// An answer counts only for the texts the box showed.
#[test]
fn ux_skill_53_an_answer_in_the_chat_to_older_words_is_refused() {
    let f = taken_in(&[(CODEX, "Middle body."), (CLAUDE, "Newer body.")]);
    let [asked] = asked_in_chat(&f).try_into().unwrap();
    for changed in [CLAUDE, CODEX] {
        let shown = f.text(changed);
        f.write(changed, &text("Newest body."));
        for pick in [USE_CODEX, SkillPick::KeepOwn] {
            let refused = answer_in_chat(&f, &asked, pick, AiToolAnswerSource::HostPrompt);
            // It still waits, with other words: never told as gone.
            assert!(
                matches!(refused, Err(ServerError::Conflict(_))),
                "{refused:?}"
            );
        }
        assert!(f.text(changed).contains("Newest body"));
        f.write(changed, &shown);
    }
}

/// A difference the words leave out is answered in Wenlan: the AI tool can
/// only say that it waits.
#[test]
fn ux_skill_53_wordings_that_do_not_say_it_all_wait_in_wenlan() {
    let f = taken_in(&[(CODEX, "Middle **body**."), (CLAUDE, "Newer body.")]);
    let [asked] = asked_in_chat(&f).try_into().unwrap();
    assert_eq!(asked.name, "eli5");
    assert!(asked.wordings.is_empty(), "{asked:?}");
    let refused = answer_in_chat(&f, &asked, USE_CODEX, AiToolAnswerSource::HostPrompt);
    assert!(refused.is_err());
}

/// A pick drops the skill's other waiting versions, and Undo brings none back.
#[test]
fn ux_skill_53_wordings_wait_in_wenlan_while_an_ai_tool_suggests_another() {
    let f = taken_in(&[(CODEX, "Middle body."), (CLAUDE, "Newer body.")]);
    for (agent, body) in [("cursor", "One more.\n"), ("muse", "Yet another.\n")] {
        let suggestion = SaveSkillRequest {
            name: "eli5".into(),
            description: "Explain it simply".into(),
            body: body.into(),
            files: Vec::new(),
            scope: SavedSkillScope::Shared,
        };
        skills::propose_for_test(&f.setup, agent, &suggestion).unwrap();
        assert!(asked_in_chat(&f)
            .iter()
            .all(|asked| asked.wordings.is_empty()));
    }
}

/// A copy Wenlan never saw is shown beside the changed ones: its text would go.
#[test]
fn ux_skill_53_a_copy_never_seen_is_a_choice_too() {
    let f = older_copies_never_taken_in();
    f.write(ANTIGRAVITY, &text("Newest body."));
    f.sync_with("");
    let [card] = pending(&f).try_into().unwrap();
    let twin = card.twin.unwrap();
    let says: Vec<_> = twin.wordings.iter().flat_map(|one| &one.says).collect();
    assert_eq!(says, ["Newest body.", "Newer body.", "Older body."]);
    assert!(!twin.all_said);
}

/// A text the person left out is asked about again, never sent by itself.
#[test]
fn ux_skill_53_a_text_left_out_before_is_not_sent() {
    let f = taken_in(&[]);
    let suggestion = SaveSkillRequest {
        name: "eli5".into(),
        description: "Explain it simply".into(),
        body: "Left out body.\n".into(),
        files: Vec::new(),
        scope: SavedSkillScope::Shared,
    };
    skills::propose_for_test(&f.setup, "cursor", &suggestion).unwrap();
    let [card] = pending(&f).try_into().unwrap();
    answer(&f, &card.id, SkillReviewAction::Dismiss);
    f.write(CLAUDE, &text("Left out body."));
    f.sync_with("");
    assert!(!send(&f));
    assert_eq!(pending(&f).len(), 1, "{:#?}", pending(&f));
    // The AI tool can say that it waits.
    assert_eq!(asked_in_chat(&f).len(), 1);
}

/// UX-SKILL-50: after a restore the tools have their old text and `read_skill`
/// gives that one, so a save made on it is never sent back to read again.
#[test]
fn ux_skill_50_a_save_on_the_text_read_after_a_restore_goes_on() {
    let f = taken_in(&[(CLAUDE, "Newer body.")]);
    assert!(send(&f));
    let restored = f.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    let read = crate::rulesync_routes::shown_version(&f.setup, "eli5").unwrap();
    let suggestion = SaveSkillRequest {
        name: "eli5".into(),
        description: "Explain it simply".into(),
        body: "Another body.\n".into(),
        files: Vec::new(),
        scope: SavedSkillScope::Shared,
    };
    let save = |read: &str| {
        let agent = skills::Submitter::Agent("codex".into());
        skills::save_skill_on(&f.setup, agent, suggestion.clone(), Some(read))
    };
    assert!(save("an older text").is_err());
    save(&read.unwrap()).unwrap();
}

/// An answer cut off while it writes is finished with the text the person
/// picked, not with the newest one.
#[test]
fn ux_skill_53_a_pick_cut_off_halfway_finishes_with_the_picked_text() {
    let f = taken_in(&[(CODEX, "Middle body."), (CLAUDE, "Newer body.")]);
    let [card] = pending(&f).try_into().unwrap();
    let codex = SavedSkillScope::Tool {
        tool: SavedSkillTool::Codex,
    };
    skills::cut_off_for_test(&f.setup, &card.id, codex, fixture_skill_renderer).unwrap();
    f.write(CLAUDE, &text("Middle body."));
    let [card] = pending(&f).try_into().unwrap();
    // The page offers only the text being written, under its own tool.
    assert!(card.twin.as_ref().unwrap().wordings.is_empty());
    assert_eq!(card.twin.as_ref().unwrap().newer, SavedSkillTool::Codex);
    answer_for(&f, &card.id, SkillReviewAction::Accept, Some(codex));
    for path in HOLDERS {
        assert!(f.text(path).contains("Middle body"), "{path}");
    }
    f.sync_with("");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
}

/// A tool that does not hold the skill is no answer: nothing changes.
#[test]
fn ux_skill_53_only_a_tool_that_holds_the_skill_can_be_picked() {
    let f = taken_in(&[(CODEX, "Middle body."), (CLAUDE, "Newer body.")]);
    let [card] = pending(&f).try_into().unwrap();
    let request = SkillReviewRequest {
        id: card.id,
        action: SkillReviewAction::Preview,
        scope: Some(SavedSkillScope::Tool {
            tool: SavedSkillTool::Cursor,
        }),
        token: None,
    };
    assert!(
        skills::review_and_settle(&f.setup, request, |_| Ok(()), fixture_skill_renderer).is_err()
    );
    assert!(f.text(CODEX).contains("Middle body") && f.text(CLAUDE).contains("Newer body"));
}

/// "Keep each tool's own" settles them too, until a copy changes again.
#[test]
fn ux_skill_53_copies_taken_in_can_each_stay_as_they_are() {
    let f = taken_in(&[(CODEX, "Middle body."), (CLAUDE, "Newer body.")]);
    let [card] = pending(&f).try_into().unwrap();
    answer(&f, &card.id, SkillReviewAction::Dismiss);
    f.sync_with("");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    assert!(f.text(CODEX).contains("Middle body"));
    assert!(f.text(ANTIGRAVITY).contains("First body"));
    f.write(CLAUDE, &text("Newest body."));
    f.sync_with("");
    assert_eq!(pending(&f).len(), 1);
}

fn send(f: &Fixture) -> bool {
    skills::send_tool_edits(&f.setup, fixture_skill_renderer)
        .unwrap()
        .answered
}

/// One tool's improvement goes to every other tool without a question, also
/// where the older copies differ, closes the questions, and Undo gives each
/// tool the very copy it had. The next improvement goes on the same way.
#[test]
fn ux_skill_53_one_tools_edit_goes_to_every_copy_taken_in_and_undo_is_exact() {
    let f = taken_in(&[(CLAUDE, "Newer body.")]);
    let old = HOLDERS.map(|path| f.text(path));
    assert!(send(&f), "{:#?}", pending(&f));
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    assert!(HOLDERS
        .iter()
        .all(|path| f.text(path).contains("Newer body")));
    // Synced again, nothing is asked and nothing changes.
    f.sync_with("");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));

    let [line] = skills::sent_edit_lines(&f.setup.data)
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(
        (line.name.as_str(), line.tools.len()),
        ("eli5", 3),
        "{line:?}"
    );
    skills::undo_sent_edit(&f.setup, &line.id, fixture_skill_renderer).unwrap();
    assert_eq!(HOLDERS.map(|path| f.text(path)), old);
    f.sync_with("");
    assert!(!send(&f) && pending(&f).is_empty(), "{:#?}", pending(&f));
    assert_eq!(HOLDERS.map(|path| f.text(path)), old);
}

/// Once every tool has the same text, an improvement in any of them goes on.
#[test]
fn ux_skill_53_a_second_edit_of_copies_taken_in_goes_on_too() {
    let f = taken_in(&[(CLAUDE, "Newer body.")]);
    assert!(send(&f));
    f.write(CODEX, &text("Newest body."));
    f.sync_with("");
    assert!(send(&f), "{:#?}", pending(&f));
    assert!(HOLDERS
        .iter()
        .all(|path| f.text(path).contains("Newest body")));
    assert!(pending(&f).is_empty());
}

/// Two older wordings were replaced: both are named, and a second edit keeps
/// the first Undo, so each tool can get its very first copy back (a try on a
/// real setup, 2026-12-29: six tools' own line was replaced and not named).
#[test]
fn ux_skill_53_every_replaced_wording_is_named_and_undo_goes_back_twice() {
    let f = taken_in(&[(CLAUDE, "Newer body.")]);
    // A tool's header is laid out its own way, as the real renderer may.
    let quoted = |renderer: &str, skills: &crate::rulesync_routes::SkillPackages| {
        let mut out = fixture_skill_renderer(renderer, skills)?;
        for bytes in out.values_mut() {
            let text = String::from_utf8(bytes.clone()).unwrap();
            let text = text.replace(": Explain it simply", ": \"Explain it simply\"");
            *bytes = text.into_bytes();
        }
        Ok(out)
    };
    let send = |f: &Fixture| skills::send_tool_edits(&f.setup, quoted).unwrap().answered;
    assert!(send(&f), "{:#?}", pending(&f));
    assert!(f.text(CODEX).contains("\"Explain it simply\""));
    let first = skills::sent_edit_lines(&f.setup.data).unwrap().remove(0);
    let olds = |line: &wenlan_types::rulesync::ToolChangeSentLine| {
        let mut olds: Vec<String> = line
            .all_changes
            .iter()
            .filter_map(|c| c.old.clone())
            .collect();
        olds.sort();
        olds
    };
    assert_eq!(olds(&first), ["First body.", "Older body."], "{first:#?}");
    let new = first.all_changes.iter().filter(|c| c.new.is_some());
    assert_eq!(new.count(), 1, "{first:#?}");
    assert_eq!(first.changes.as_ref().unwrap().count, 2);

    f.write(CLAUDE, &text("Newest body."));
    f.sync_with("");
    assert!(send(&f), "{:#?}", pending(&f));
    let [second] = skills::sent_edit_lines(&f.setup.data)
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(olds(&second), ["Newer body."]);
    assert!(!first.earlier && !second.earlier);
    skills::undo_sent_edit(&f.setup, &second.id, quoted).unwrap();
    f.sync_with("");
    assert!(!send(&f) && pending(&f).is_empty(), "{:#?}", pending(&f));
    assert!(f.text(CODEX).contains("Newer body"));

    let [again] = skills::sent_edit_lines(&f.setup.data)
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(again.id, first.id);
    // Claude Code has moved on, so the line may not say all are the same.
    assert!(again.earlier);
    skills::undo_sent_edit(&f.setup, &again.id, quoted).unwrap();
    f.sync_with("");
    assert!(!send(&f) && pending(&f).is_empty(), "{:#?}", pending(&f));
    for (path, body) in [
        (ANTIGRAVITY, "First body."),
        (CODEX, "Older body."),
        (OPENCODE, "Older body."),
    ] {
        assert_eq!(f.text(path), text(body), "{path}");
    }
    assert!(f.text(CLAUDE).contains("Newest body."));
    assert!(skills::sent_edit_lines(&f.setup.data).unwrap().is_empty());
}

/// Taken in alike from two tools, older copies nobody took in in two others,
/// then improved in Claude Code.
fn older_copies_never_taken_in() -> Fixture {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".config/opencode")).unwrap();
    f.write(".config/opencode/AGENTS.md", "Be brief.\n");
    for path in [CLAUDE, ANTIGRAVITY] {
        f.write(path, &text("First body."));
    }
    f.adopt_from_plan();
    f.sync_with("");
    for path in [CODEX, OPENCODE] {
        f.write(path, &text("Older body."));
        fs::File::options()
            .write(true)
            .open(f.setup.home.join(path))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
    }
    f.write(CLAUDE, &text("Newer body."));
    f.sync_with("");
    f
}

/// Qi-Xuan's eli5: taken in alike from two tools, older copies nobody took in
/// in others, then improved in one. It goes to all of them and no question is left.
#[test]
fn ux_skill_53_an_edit_also_replaces_older_copies_never_taken_in() {
    let f = older_copies_never_taken_in();
    let old = HOLDERS.map(|path| f.text(path));
    assert!(send(&f), "{:#?}", pending(&f));
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    assert!(HOLDERS
        .iter()
        .all(|path| f.text(path).contains("Newer body")));
    let line = skills::sent_edit_lines(&f.setup.data).unwrap().remove(0);
    skills::undo_sent_edit(&f.setup, &line.id, fixture_skill_renderer).unwrap();
    assert_eq!(HOLDERS.map(|path| f.text(path)), old);
}

/// A skill two tools share, changed differently in both, is one question
/// too, and the yes leaves one skill both share.
#[test]
fn ux_skill_53_two_different_edits_of_a_shared_skill_are_one_question() {
    let f = Fixture::new();
    for path in [CLAUDE, CODEX] {
        f.write(path, &text("First body."));
    }
    f.adopt_from_plan();
    f.sync_with("");
    f.write(CODEX, &text("Codex body."));
    f.write(CLAUDE, &text("Claude body."));
    f.sync_with("");
    assert!(!send(&f));
    let [card] = pending(&f).try_into().unwrap();
    assert!(card.twin.is_some(), "{card:?}");
    answer(&f, &card.id, SkillReviewAction::Accept);
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    assert_eq!(f.text(CLAUDE), f.text(CODEX));
}

/// A folder Wenlan made is closed to other users of the computer, the
/// person's own is not. That is no reason to leave the question to Wenlan's
/// page, and the pick opens no folder.
#[cfg(unix)]
#[test]
fn ux_skill_53_a_pick_in_the_chat_leaves_folder_permissions_alone() {
    use std::os::unix::fs::PermissionsExt;
    let f = taken_in(&[
        (CLAUDE, "Newer body."),
        (OPENCODE, "Older body."),
        (CODEX, "Another body."),
    ]);
    let folder = f.setup.home.join(OPENCODE);
    let folder = folder.parent().unwrap();
    let mode = || fs::metadata(folder).unwrap().permissions().mode() & 0o777;
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
    f.sync_with("");
    let asked = asked_in_chat(&f).remove(0);
    assert_eq!(asked.wordings.len(), 2, "{asked:?}");
    answer_in_chat(&f, &asked, USE_CODEX, AiToolAnswerSource::HostPrompt).unwrap();
    assert!(HOLDERS.iter().all(|at| f.text(at).contains("Another body")));
    assert_eq!(mode(), 0o700);
}

/// Two tools changed it differently: one question, and nothing is written.
#[test]
fn ux_skill_53_two_different_edits_of_copies_taken_in_ask() {
    let f = taken_in(&[(CLAUDE, "Newer body."), (CODEX, "Another body.")]);
    assert!(!send(&f));
    assert_eq!(pending(&f).len(), 1, "{:#?}", pending(&f));
    assert!(f.text(OPENCODE).contains("Older body") && f.text(CODEX).contains("Another body"));
}

/// After "Keep each tool's own", an edit asks instead of going on by itself.
#[test]
fn ux_skill_53_after_keeping_each_tools_own_an_edit_asks() {
    let f = taken_in(&[(CLAUDE, "Newer body."), (CODEX, "Another body.")]);
    let [card] = pending(&f).try_into().unwrap();
    answer(&f, &card.id, SkillReviewAction::Dismiss);
    f.write(OPENCODE, &text("Third body."));
    f.sync_with("");
    assert!(!send(&f));
    assert!(f.text(CLAUDE).contains("Newer body"));
}

/// Keeping each tool's own settles an edit not sent yet too: no card comes
/// back for the older copies, and a later edit asks.
#[test]
fn ux_skill_53_keeping_before_an_edit_is_sent_leaves_no_card() {
    let f = older_copies_never_taken_in();
    let [card] = pending(&f).try_into().unwrap();
    answer(&f, &card.id, SkillReviewAction::Dismiss);
    f.sync_with("");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    f.write(CLAUDE, &text("Newest body."));
    f.sync_with("");
    assert!(!send(&f));
    assert_eq!(pending(&f).len(), 1);
}

/// A tool's copy the person left as it is stays out of the update.
#[test]
fn ux_skill_53_a_copy_left_out_before_is_not_replaced() {
    let f = taken_in(&[(CODEX, "Middle body.")]);
    let folder = Path::new(CODEX).parent().unwrap();
    skills::leave_out_for_test(&f.setup, folder, SavedSkillTool::Codex).unwrap();
    f.write(CLAUDE, &text("Newer body."));
    f.sync_with("");
    assert!(send(&f), "{:#?}", pending(&f));
    assert!(f.text(CODEX).contains("Middle body"));
    assert!(f.text(OPENCODE).contains("Newer body"));
    // The line names the tool left out, and why (UX-ASK-5).
    let line = skills::sent_edit_lines(&f.setup.data).unwrap().remove(0);
    let own: Vec<&str> = line
        .left_out
        .iter()
        .flatten()
        .filter(|left| left.why == LeftOutReason::OwnVersion)
        .map(|left| left.tool.as_str())
        .collect();
    assert_eq!(own, ["Codex"], "{line:#?}");
    // The next improvement goes on too, still not to Codex.
    f.write(CLAUDE, &text("Newest body."));
    f.sync_with("");
    assert!(send(&f), "{:#?}", pending(&f));
    assert!(f.text(CODEX).contains("Middle body"));
    assert!(f.text(OPENCODE).contains("Newest body"));
}

/// Undo puts back the very bytes, a header wrapped its own way included, and
/// the next sync leaves them.
#[test]
fn ux_skill_53_undo_keeps_a_header_wrapped_its_own_way() {
    let f = taken_in(&[]);
    let wrapped = "---\nname: eli5\ndescription: >-\n  Explain it simply\n---\nOlder body.\n";
    f.write(CODEX, wrapped);
    f.sync_with("");
    assert!(!send(&f) && pending(&f).is_empty(), "{:#?}", pending(&f));
    f.write(CLAUDE, &text("Newer body."));
    f.sync_with("");
    let relaid = |renderer: &str, skills: &crate::rulesync_routes::SkillPackages| {
        let mut out = fixture_skill_renderer(renderer, skills)?;
        for bytes in out.values_mut() {
            let text = String::from_utf8(bytes.clone()).unwrap();
            *bytes = text
                .replace(
                    "description: >-\n  Explain it simply",
                    "description: Explain it simply",
                )
                .into_bytes();
        }
        Ok(out)
    };
    assert!(skills::send_tool_edits(&f.setup, relaid).unwrap().answered);
    assert!(f.text(CODEX).contains("Newer body"));
    let line = skills::sent_edit_lines(&f.setup.data).unwrap().remove(0);
    // A header wrapped another way is no change of words.
    let olds: BTreeSet<_> = line
        .all_changes
        .iter()
        .filter_map(|c| c.old.as_deref())
        .collect();
    assert_eq!(olds, ["First body.", "Older body."].into(), "{line:#?}");
    skills::undo_sent_edit(&f.setup, &line.id, relaid).unwrap();
    assert_eq!(f.text(CODEX), wrapped);
    f.sync_with("");
    assert_eq!(f.text(CODEX), wrapped);
}

/// An AI tool's own version waits: two different changes, so the person picks.
#[test]
fn ux_skill_53_an_edit_is_not_sent_past_a_waiting_suggestion() {
    let f = taken_in(&[]);
    let suggestion = SaveSkillRequest {
        name: "eli5".into(),
        description: "Explain it simply".into(),
        body: "An AI tool's body.\n".into(),
        files: Vec::new(),
        scope: SavedSkillScope::Shared,
    };
    skills::propose_for_test(&f.setup, "cursor", &suggestion).unwrap();
    // A card once refused stays refused for the process: a text of its own.
    f.write(CLAUDE, &text("Newer body beside a suggestion."));
    f.sync_with("");
    assert!(!send(&f));
    assert!(f.text(OPENCODE).contains("Older body"));
}

/// A file only one copy has would stay behind and ask for ever.
#[test]
fn ux_skill_53_a_copy_with_a_file_of_its_own_keeps_its_card() {
    let f = taken_in(&[]);
    f.write(".agents/skills/eli5/notes.md", "Only here.\n");
    f.write(CLAUDE, &text("Newer body."));
    f.sync_with("");
    assert!(pending(&f).iter().all(|card| card.twin.is_none()));
    assert!(f.text(CODEX).contains("Older body"));
}

/// The person made every copy the same by hand: nothing is left to ask.
#[test]
fn ux_skill_53_copies_taken_in_that_now_read_the_same_ask_nothing() {
    let f = taken_in(&[(CODEX, "Middle body."), (CLAUDE, "Newer body.")]);
    for path in HOLDERS {
        f.write(path, &text("Newer body."));
    }
    f.sync_with("");
    skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
    f.sync_with("");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
}
