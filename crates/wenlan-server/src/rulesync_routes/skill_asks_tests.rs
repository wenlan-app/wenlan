// SPDX-License-Identifier: Apache-2.0
//! UX-SKILL-50 and UX-SKILL-53 on the shapes a real setup has: one card for
//! each skill name, whatever mix of tool copies and AI tool saves is behind it.

use super::tests::{fixture_skill_renderer, Fixture};
use crate::rulesync_registry as skills;
use std::fs;
use wenlan_types::rulesync_skill::{
    SaveSkillRequest, SaveSkillResult, SavedSkillScope, SavedSkillTool, SkillProposal,
    SkillReviewAction, SkillReviewRequest, VersionMaker,
};

const ELI5: &str = "---\nname: eli5\ndescription: Explain it simply\n---\nExplain {}.\n";
const MUSE: &str = "muse-delegate";

fn pending(f: &Fixture) -> Vec<SkillProposal> {
    let enrolled = f.setup.enrolled_target_ids().unwrap();
    skills::pending_skill_reviews(&f.setup, &enrolled).unwrap()
}

fn write_copy(f: &Fixture, dir: &str, name: &str, text: &str) {
    let path = format!("{dir}/{name}/SKILL.md");
    fs::create_dir_all(f.setup.home.join(&path).parent().unwrap()).unwrap();
    f.write(&path, text);
}

/// An AI tool's `save_skill`; the answer when it adds nothing.
fn save(f: &Fixture, agent: &str, name: &str, body: &str) -> Option<SaveSkillResult> {
    let request = SaveSkillRequest {
        name: name.into(),
        description: "Hand work to a helper.".into(),
        body: body.into(),
        files: Vec::new(),
        scope: SavedSkillScope::Shared,
    };
    skills::send_for_test(&f.setup, agent, &request).unwrap()
}

/// The maintainer's real shapes: `eli5` in Claude Code, in the shared
/// `~/.agents/skills` folder Codex reads, and in OpenCode (one line
/// different); `muse-delegate` held by Wenlan, a different copy in OpenCode,
/// and several saves by AI tools.
fn real_shapes() -> Fixture {
    let f = Fixture::new();
    // OpenCode is one of the tools Wenlan sets up.
    fs::create_dir_all(f.setup.home.join(".config/opencode")).unwrap();
    f.write(".config/opencode/AGENTS.md", "Be brief.\n");
    f.adopt_from_plan();
    let first = "---\nname: muse-delegate\ndescription: Hand work to a helper.\n---\n\nHand small jobs to a helper.\n";
    write_copy(&f, ".claude/skills", MUSE, first);
    f.sync_with("");
    let (shared, _) =
        skills::share_tool_skills(&f.setup, vec![MUSE.into()], fixture_skill_renderer);
    assert_eq!(shared.imported, [MUSE], "{shared:?}");
    assert!(f.sync_with("").blocked.is_empty());
    write_copy(
        &f,
        ".config/opencode/skills",
        MUSE,
        "---\nname: muse-delegate\ndescription: Hand work to a helper.\n---\n\nOpenCode's own way.\n",
    );
    for (n, agent) in [
        "codex",
        "claude-code",
        "cursor",
        "gemini-cli",
        "wenlan-cli",
        "zed",
        "kimi",
    ]
    .into_iter()
    .enumerate()
    {
        save(&f, agent, MUSE, &format!("Hand job {n} to a helper.\n"));
    }
    let eli5 = |line: &str| ELI5.replace("{}", line);
    write_copy(&f, ".claude/skills", "eli5", &eli5("simply"));
    write_copy(&f, ".agents/skills", "eli5", &eli5("simply"));
    write_copy(
        &f,
        ".config/opencode/skills",
        "eli5",
        &eli5("like I am five"),
    );
    f.sync_with("");
    f
}

#[test]
fn ux_skill_53_real_shapes_are_two_cards_in_every_list() {
    let f = real_shapes();
    let cards = pending(&f);
    let names: Vec<_> = cards.iter().map(|card| card.name.as_str()).collect();
    assert_eq!(cards.len(), 2, "{names:?}\n{cards:#?}");
    let queue = super::review_list::local_queue(&f.setup).unwrap();
    assert_eq!(queue.items.len(), 2, "{:?}", queue.items);
    assert_eq!(skills::skill_proposal_ids(&f.setup.data).unwrap().len(), 2);

    let eli5 = cards.iter().find(|card| card.name == "eli5").unwrap();
    let twin = eli5.twin.as_ref().expect("eli5 is one twin card");
    let mut tools = twin.older.clone();
    tools.push(twin.newer);
    tools.sort();
    // The card names every tool that holds the skill; the copies Claude Code
    // and Codex hold read the same and are one copy.
    let mut all = vec![
        SavedSkillTool::ClaudeCode,
        SavedSkillTool::Codex,
        SavedSkillTool::OpenCode,
    ];
    all.sort();
    assert_eq!(tools, all, "{twin:?}");

    let muse = cards.iter().find(|card| card.name == MUSE).unwrap();
    // OpenCode's copy and the AI saves are versions of this one card, each
    // listed once, and none of them is a new skill.
    assert_eq!(muse.other_versions.len(), 7, "{muse:#?}");
    let own: Vec<_> = muse
        .other_versions
        .iter()
        .filter(|version| version.made_by() == VersionMaker::Tool(SavedSkillTool::OpenCode))
        .collect();
    assert_eq!(own.len(), 1, "{muse:#?}");
    assert!(
        own[0].files.iter().all(|file| file.diff.is_some()),
        "{own:#?}"
    );
    let ids: std::collections::BTreeSet<_> = muse.other_versions.iter().map(|v| &v.id).collect();
    assert_eq!(ids.len(), 7);
}

#[test]
fn ux_skill_53_a_tool_copy_of_a_held_skill_with_no_ai_save_is_a_change_not_a_new_skill() {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".config/opencode")).unwrap();
    f.write(".config/opencode/AGENTS.md", "Be brief.\n");
    f.adopt_from_plan();
    let first = "---\nname: muse-delegate\ndescription: Hand work to a helper.\n---\n\nHand small jobs to a helper.\n";
    write_copy(&f, ".claude/skills", MUSE, first);
    f.sync_with("");
    let (shared, _) =
        skills::share_tool_skills(&f.setup, vec![MUSE.into()], fixture_skill_renderer);
    assert_eq!(shared.imported, [MUSE], "{shared:?}");
    assert!(f.sync_with("").blocked.is_empty());
    write_copy(
        &f,
        ".config/opencode/skills",
        MUSE,
        &first.replace("Hand small jobs", "OpenCode hands small jobs"),
    );
    f.sync_with("");
    let [card] = pending(&f).try_into().unwrap();
    assert_eq!(card.made_by(), VersionMaker::Tool(SavedSkillTool::OpenCode));
    // It shows what differs from the held skill, which is what the title says.
    assert!(
        card.changes.is_some() && card.files.iter().all(|file| file.diff.is_some()),
        "{card:#?}"
    );
}

/// What a card changes is checked while another answer holds the rules lock:
/// five cards do not queue behind one another.
#[test]
fn ux_skill_53_a_preview_does_not_wait_for_the_rules_lock() {
    let f = real_shapes();
    let muse = pending(&f)
        .into_iter()
        .find(|card| card.name == MUSE)
        .unwrap();
    let _held = f.setup.lock().unwrap();
    let preview = skills::review_and_settle(
        &f.setup,
        SkillReviewRequest {
            id: muse.id.clone(),
            action: SkillReviewAction::Preview,
            scope: None,
            token: None,
        },
        |_| Ok(()),
        fixture_skill_renderer,
    );
    assert!(
        matches!(preview, Ok(SaveSkillResult::ReviewPreview { .. })),
        "{preview:?}"
    );
}

/// A newer save from the same AI tool replaces its card after the tool's copy
/// was folded beside it: the copy stays on the card that remains.
#[test]
fn ux_skill_53_a_folded_tool_copy_stays_when_a_newer_save_replaces_the_card() {
    let f = real_shapes();
    save(&f, "kimi", MUSE, "Hand job 99 to a helper.\n");
    let muse = pending(&f)
        .into_iter()
        .find(|card| card.name == MUSE)
        .unwrap();
    let own = muse
        .other_versions
        .iter()
        .filter(|version| version.made_by() == VersionMaker::Tool(SavedSkillTool::OpenCode))
        .count();
    assert_eq!(own, 1, "{muse:#?}");
    assert_eq!(pending(&f).len(), 2);
}

fn answer(f: &Fixture, id: &str, action: SkillReviewAction) {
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
    let token = (action == SkillReviewAction::Accept).then(|| {
        match ask(SkillReviewAction::Preview, None) {
            SaveSkillResult::ReviewPreview { delivery, .. } => delivery.token,
            other => panic!("{other:?}"),
        }
    });
    ask(action, token);
}

/// The maintainer's real shape: Wenlan holds `eli5`, and Claude Code and the
/// shared folder Codex reads both carry the same edit of it.
fn same_edit_in_two_tools() -> Fixture {
    same_edit_in_two_tools_as("in at most 100 words")
}

/// [`same_edit_in_two_tools`] with its own edit. A card Wenlan could not
/// take is not tried again in the same process, so a test that leaves one
/// uses an edit no other test makes.
fn same_edit_in_two_tools_as(edit: &str) -> Fixture {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".agents/skills")).unwrap();
    // OpenCode also holds the skill, as Wenlan gave it.
    fs::create_dir_all(f.setup.home.join(".config/opencode")).unwrap();
    f.write(".config/opencode/AGENTS.md", "Be brief.\n");
    f.adopt_from_plan();
    write_copy(&f, ".claude/skills", "eli5", &ELI5.replace("{}", "simply"));
    f.sync_with("");
    let (shared, _) =
        skills::share_tool_skills(&f.setup, vec!["eli5".into()], fixture_skill_renderer);
    assert_eq!(shared.imported, ["eli5"], "{shared:?}");
    assert!(f.sync_with("").blocked.is_empty());
    let edited = ELI5.replace("{}", edit);
    write_copy(&f, ".claude/skills", "eli5", &edited);
    write_copy(&f, ".agents/skills", "eli5", &edited);
    // As on the maintainer's Mac, the Codex folder has its own file modes.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let codex = f.setup.home.join(".agents/skills/eli5");
        fs::set_permissions(codex.join("SKILL.md"), fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&codex, fs::Permissions::from_mode(0o700)).unwrap();
    }
    f
}

#[test]
fn ux_skill_53_the_same_edit_in_two_tools_is_one_card() {
    let f = same_edit_in_two_tools();
    // The sync report gives one reason for the one card.
    let report = f.sync_with("");
    assert_eq!(report.blocked.len(), 1, "{report:?}");
    let [card] = pending(&f).try_into().unwrap();
    assert_eq!(card.same_in, [SavedSkillTool::Codex], "{card:#?}");
    assert_eq!(
        super::review_list::local_queue(&f.setup)
            .unwrap()
            .items
            .len(),
        1
    );

    answer(&f, &card.id, SkillReviewAction::Accept);
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    for dir in [".claude/skills", ".agents/skills"] {
        let text = fs::read_to_string(f.setup.home.join(dir).join("eli5/SKILL.md")).unwrap();
        assert!(text.contains("at most 100 words"), "{dir}: {text}");
    }
    // Codex's folder keeps its own file modes.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let codex = f.setup.home.join(".agents/skills/eli5");
        let mode =
            |path: std::path::PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(codex.clone()), 0o700);
        assert_eq!(mode(codex.join("SKILL.md")), 0o600);
    }
}

#[test]
fn ux_skill_53_leaving_out_the_same_edit_leaves_it_out_in_both_tools() {
    let f = same_edit_in_two_tools();
    f.sync_with("");
    let [card] = pending(&f).try_into().unwrap();
    answer(&f, &card.id, SkillReviewAction::Dismiss);
    f.sync_with("");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
}

/// Two cards stored before the same change became one card are one card
/// from the first read, and its answer still covers both tools.
#[test]
fn ux_skill_53_cards_stored_before_the_fold_are_one_card_on_read() {
    let f = same_edit_in_two_tools();
    f.sync_with("");
    assert_eq!(skills::unfold_same_for_test(&f.setup).unwrap(), 1);
    let [card] = pending(&f).try_into().unwrap();
    assert_eq!(card.same_in, [SavedSkillTool::Codex], "{card:#?}");
    assert_eq!(skills::skill_proposal_ids(&f.setup.data).unwrap().len(), 1);
    assert_eq!(
        super::review_list::local_queue(&f.setup)
            .unwrap()
            .items
            .len(),
        1
    );
    answer(&f, &card.id, SkillReviewAction::Accept);
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
}

/// A copy that lets a file run where the other does not keeps its own card,
/// so what it lets run is shown for that tool.
#[cfg(unix)]
#[test]
fn ux_skill_53_the_same_edit_that_lets_a_file_run_in_one_tool_is_not_folded() {
    use std::os::unix::fs::PermissionsExt;
    let f = same_edit_in_two_tools();
    for dir in [".claude/skills", ".agents/skills"] {
        f.write(&format!("{dir}/eli5/notes.txt"), "Plain notes.\n");
    }
    let notes = f.setup.home.join(".agents/skills/eli5/notes.txt");
    fs::set_permissions(&notes, fs::Permissions::from_mode(0o755)).unwrap();
    f.sync_with("");
    let cards = pending(&f);
    assert_eq!(cards.len(), 2, "{cards:#?}");
    assert!(
        cards.iter().all(|card| card.same_in.is_empty()),
        "{cards:#?}"
    );
    // The same file allowed to run in both is the same change again.
    fs::set_permissions(
        f.setup.home.join(".claude/skills/eli5/notes.txt"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    f.sync_with("");
    let [card] = pending(&f).try_into().unwrap();
    assert_eq!(card.same_in, [SavedSkillTool::Codex], "{card:#?}");
}

/// The maintainer's own plain edit, made the same way in Claude Code and the
/// folder Codex reads, goes to his other tools by itself (UX-SKILL-53, the
/// 12-02 decision): no card is left behind.
#[test]
fn ux_skill_53_the_same_plain_edit_in_two_tools_is_sent_on_by_itself() {
    let f = same_edit_in_two_tools();
    assert!(f
        .setup
        .home
        .join(".config/opencode/skills/eli5/SKILL.md")
        .exists());
    f.sync_with("");
    let sent = skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
    assert!(sent.answered);
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
}

/// When every tool that holds the skill already has the edit (the
/// maintainer's 12-10 setup: Wenlan sent it on earlier, or he made it
/// everywhere), only Wenlan's own copy is behind. Nothing is left to ask:
/// the card settles with nothing sent and nothing listed.
#[test]
fn ux_skill_53_an_edit_every_tool_already_has_leaves_no_card() {
    let f = same_edit_in_two_tools();
    let edited = ELI5.replace("{}", "in at most 100 words");
    write_copy(&f, ".config/opencode/skills", "eli5", &edited);
    f.sync_with("");
    assert_eq!(pending(&f).len(), 1, "{:#?}", pending(&f));
    let sent = skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
    assert!(sent.answered);
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    let synced = f.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(pending(&f).is_empty(), "{:#?}", pending(&f));
    assert!(skills::sent_edit_lines(&f.setup.data).unwrap().is_empty());
}

/// A tool that holds a different edit still leaves the card: only copies
/// that all read the same settle by themselves.
#[test]
fn ux_skill_53_an_edit_one_tool_holds_differently_stays_a_card() {
    let f = same_edit_in_two_tools_as("in few words");
    write_copy(
        &f,
        ".config/opencode/skills",
        "eli5",
        &ELI5.replace("{}", "in one line"),
    );
    f.sync_with("");
    let before = pending(&f).len();
    assert!(before >= 1);
    skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
    assert_eq!(pending(&f).len(), before, "{:#?}", pending(&f));
    assert!(skills::sent_edit_lines(&f.setup.data).unwrap().is_empty());
}

/// Two older copies of a skill Wenlan does not hold yet, with the same text
/// but their own file modes, stay a card: Undo could not give each its own
/// modes back (UX-SKILL-53).
#[cfg(unix)]
#[test]
fn ux_skill_53_older_copies_with_their_own_modes_still_ask() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, SystemTime};
    let f = Fixture::new();
    for folder in [".claude/skills", ".agents/skills", ".config/opencode"] {
        fs::create_dir_all(f.setup.home.join(folder)).unwrap();
    }
    f.write(".config/opencode/AGENTS.md", "Be brief.\n");
    f.adopt_from_plan();
    let newer = ELI5.replace("{}", "in a newer way");
    let older = ELI5.replace("{}", "in an older way");
    write_copy(&f, ".claude/skills", "eli5", &newer);
    for root in [".agents/skills", ".config/opencode/skills"] {
        write_copy(&f, root, "eli5", &older);
        fs::File::options()
            .write(true)
            .open(f.setup.home.join(root).join("eli5/SKILL.md"))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
    }
    let codex = f.setup.home.join(".agents/skills/eli5/SKILL.md");
    fs::set_permissions(&codex, fs::Permissions::from_mode(0o600)).unwrap();
    let opencode = f.setup.home.join(".config/opencode/skills/eli5/SKILL.md");
    fs::set_permissions(&opencode, fs::Permissions::from_mode(0o644)).unwrap();
    f.sync_with("");
    assert!(pending(&f).iter().any(|card| card.twin.is_some()));
    skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
    assert!(fs::read_to_string(&codex).unwrap().contains("older way"));
    assert!(pending(&f).iter().any(|card| card.twin.is_some()));
}

#[test]
fn ux_skill_50_the_same_skill_under_a_second_name_waits_as_one_card() {
    let f = Fixture::new();
    assert!(save(&f, "codex", MUSE, "Hand the work to a helper.\n").is_none());
    let message = |answer: Option<SaveSkillResult>| match answer {
        Some(SaveSkillResult::Saved {
            delivery: Some(report),
            ..
        }) => report.message,
        other => panic!("{other:?}"),
    };
    let twin = save(
        &f,
        "claude-code",
        "muse-again",
        "Hand the work to a helper.\n\n",
    );
    assert_eq!(
        message(twin),
        "The same skill is already waiting for the person as `muse-delegate`; nothing new was added."
    );
    let cards = pending(&f);
    assert_eq!(cards.len(), 1, "{cards:#?}");
    assert_eq!(cards[0].name, MUSE);

    // The same text with a file beside it is a different skill: its own card.
    let with_file = SaveSkillRequest {
        name: "muse-plus".into(),
        description: "Hand work to a helper.".into(),
        body: "Hand the work to a helper.\n".into(),
        files: vec![wenlan_types::rulesync_skill::SavedSkillFile {
            path: "notes.md".into(),
            text: "Which helper to pick.\n".into(),
        }],
        scope: SavedSkillScope::Shared,
    };
    assert!(skills::send_for_test(&f.setup, "codex", &with_file)
        .unwrap()
        .is_none());
    assert_eq!(pending(&f).len(), 2);

    // A skill the person already holds is named the same way.
    let held = SaveSkillRequest {
        name: "eli5".into(),
        description: "Explain it simply".into(),
        body: "Explain it like I am five.\n".into(),
        files: Vec::new(),
        scope: SavedSkillScope::Shared,
    };
    let files = wenlan_core::rulesync_skill::uploaded_files(&held).unwrap();
    skills::keep_for_test(&f.setup, "eli5", SavedSkillScope::Shared, files).unwrap();
    assert!(
        message(save(&f, "codex", "simple", "Explain it like I am five.\n"))
            .starts_with("You already have this skill as `eli5`")
    );
    assert_eq!(pending(&f).len(), 2);
}

/// A skill Wenlan holds whose description its author wrapped over two lines,
/// which one tool never got: any real change to it asks.
fn held_with_a_wrapped_description() -> Fixture {
    let f = Fixture::new();
    f.adopt_from_plan();
    skills::keep_for_test(
        &f.setup,
        MUSE,
        SavedSkillScope::Shared,
        [(
            std::path::PathBuf::from("SKILL.md"),
            b"---\nname: muse-delegate\ndescription: >\n  Hand work\n  to a helper.\n---\n\nHand small jobs to a helper.\n"
                .to_vec(),
        )]
        .into(),
    )
    .unwrap();
    f
}

fn muse_save(body: &str) -> SaveSkillRequest {
    SaveSkillRequest {
        name: MUSE.into(),
        description: "Hand work to a helper.".into(),
        body: body.into(),
        files: Vec::new(),
        scope: SavedSkillScope::Shared,
    }
}

#[test]
fn ux_skill_50_a_save_with_the_same_words_asks_nothing() {
    let f = held_with_a_wrapped_description();
    let save = |body: &str| {
        skills::save_skill_on(
            &f.setup,
            skills::Submitter::Agent("codex".into()),
            muse_save(body),
            None,
        )
        .unwrap()
    };
    let SaveSkillResult::Saved { delivery, .. } = save("Hand small jobs to a helper.\n") else {
        panic!("the same words became a question");
    };
    assert_eq!(
        delivery.unwrap().message,
        wenlan_types::rulesync_skill::SKILL_UNCHANGED
    );
    assert!(pending(&f).is_empty());

    // One word more is a change, and still asks here.
    assert!(matches!(
        save("Hand small jobs to a trusted helper.\n"),
        SaveSkillResult::Proposed { .. }
    ));
    assert_eq!(pending(&f).len(), 1);
}

#[test]
fn ux_skill_50_a_waiting_save_with_the_same_words_goes_away() {
    let f = held_with_a_wrapped_description();
    skills::propose_for_test(
        &f.setup,
        "codex",
        &muse_save("Hand small jobs to a helper.\n"),
    )
    .unwrap();
    assert_eq!(pending(&f).len(), 1);
    let sent = skills::send_tool_edits(&f.setup, fixture_skill_renderer).unwrap();
    assert!(sent.written.is_empty(), "{sent:?}");
    assert!(pending(&f).is_empty());
}

/// Another tool's different version waits as before when a later save says only
/// what Wenlan already has: nobody left it out.
#[test]
fn ux_skill_50_a_different_version_still_waits_after_a_save_with_the_same_words() {
    let f = held_with_a_wrapped_description();
    let waiting =
        skills::propose_for_test(&f.setup, "cursor", &muse_save("An older idea.\n")).unwrap();
    let hold = |f: &Fixture| pending(f)[0].hold;
    let before = hold(&f);
    let saved = skills::save_skill_on(
        &f.setup,
        skills::Submitter::Agent("codex".into()),
        muse_save("Hand small jobs to a helper.\n"),
        None,
    )
    .unwrap();
    assert!(matches!(saved, SaveSkillResult::Saved { .. }));
    let [card] = pending(&f).try_into().unwrap();
    assert_eq!(card.id, waiting.id);
    assert_eq!(hold(&f), before);
}

/// A version that came up because the person left a newer one out keeps that
/// reason to ask after a later save with the same words.
#[test]
fn ux_skill_50_a_left_out_version_is_remembered_after_a_save_with_the_same_words() {
    let f = held_with_a_wrapped_description();
    let older =
        skills::propose_for_test(&f.setup, "cursor", &muse_save("An older idea.\n")).unwrap();
    let newer = skills::propose_for_test(&f.setup, "codex", &muse_save("A newer idea.\n")).unwrap();
    answer(&f, &newer.id, SkillReviewAction::Dismiss);
    let left_out = |f: &Fixture| {
        f.sync_with("");
        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(f.setup.data.join("skills.json")).unwrap()).unwrap();
        assert!(pending(f).iter().any(|card| card.id == older.id));
        state["state"]["saved"][&older.id]["from_parked"].clone()
    };
    assert_eq!(left_out(&f), true);
    skills::save_skill_on(
        &f.setup,
        skills::Submitter::Agent("codex".into()),
        muse_save("Hand small jobs to a helper.\n"),
        None,
    )
    .unwrap();
    assert_eq!(left_out(&f), true);
}

/// A folder Wenlan made is closed to other users of the computer, the
/// person's own is not. That is no reason to leave the question to Wenlan's
/// page, and the pick opens no folder.
#[cfg(unix)]
#[test]
fn ux_skill_53_a_pick_in_the_chat_leaves_folder_permissions_alone() {
    use super::skill_twin_tests::{
        answer_in_chat, asked_in_chat, taken_in, CLAUDE, CODEX, HOLDERS, OPENCODE, USE_CODEX,
    };
    use std::os::unix::fs::PermissionsExt;
    use wenlan_types::personal_rules::AiToolAnswerSource;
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
