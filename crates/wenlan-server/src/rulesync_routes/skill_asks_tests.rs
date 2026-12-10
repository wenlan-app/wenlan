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

fn save(f: &Fixture, agent: &str, body: &str) {
    let request = SaveSkillRequest {
        name: MUSE.into(),
        description: "Hand work to a helper.".into(),
        body: body.into(),
        files: Vec::new(),
        scope: SavedSkillScope::Shared,
    };
    skills::propose_for_test(&f.setup, agent, &request).unwrap();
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
        save(&f, agent, &format!("Hand job {n} to a helper.\n"));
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
    save(&f, "kimi", "Hand job 99 to a helper.\n");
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
