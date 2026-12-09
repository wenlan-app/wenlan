// SPDX-License-Identifier: Apache-2.0
//! UX-SKILL-53: one skill several tools each keep as their own copy is one
//! card when the texts differ and no card when they read the same.

use super::tests::{fixture_skill_renderer, Fixture};
use crate::rulesync_registry as skills;
use std::fs;
use std::time::{Duration, SystemTime};
use wenlan_types::rulesync_skill::{
    SaveSkillResult, SavedSkillTool, SkillProposal, SkillReviewAction, SkillReviewRequest,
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
    assert_eq!(synced.blocked.len(), 2, "{synced:?}");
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
