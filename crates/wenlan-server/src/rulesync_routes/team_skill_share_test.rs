// SPDX-License-Identifier: Apache-2.0
//! UX-SKILL-SHARE-1 on the made-up long-used home of [`real_setup_home`]:
//! the skills that came in from Claude Code's own folder are refused for
//! the team with a step that works without the app until `wenlan rules
//! share` gives them to every tool, then they share; one that cannot be
//! given to every tool, or that a team may not receive, stays refused.
//! A skill in two tools with different text names the step that answers it
//! when it is asked to become one shared skill.

use std::path::Path;

use wenlan_core::rulesync_team::skills::{
    share_skill, NotShareableReason, SkillRefusal, SkillShareError, ToAllTools,
};
use wenlan_types::held_skills::HeldSkillScope;
use wenlan_types::rulesync::RulesReviewContent;
use wenlan_types::rulesync_skill::{
    SaveSkillResult, SavedSkillScope, SkillReviewAction, SkillReviewRequest,
};

use super::real_setup_home::{self as shapes, Shapes};
use super::tests::{fixture_skill_renderer, Fixture};
use crate::rulesync_registry as skills;

/// A team this person owns, by its settings file.
pub(super) fn owned_team(dir: &Path) -> std::path::PathBuf {
    let settings = dir.join(wenlan_core::shared_space::SETTINGS_FILE);
    wenlan_core::team::ensure_owner(
        &settings.with_file_name(wenlan_core::team::TEAM_FILE),
        "Owner",
    )
    .unwrap();
    settings
}

fn held(f: &Fixture, registry: &Path) -> super::held_skills::TeamHeld {
    super::held_skills::held_for_team_in(&f.setup, registry).unwrap()
}

fn refusal(
    settings: &Path,
    name: &str,
    held: &super::held_skills::TeamHeld,
) -> (SkillRefusal, String) {
    match share_skill(settings, "everyone", name, held.skills.get(name)) {
        Err(SkillShareError::Refused { refusal, message }) => (refusal, message),
        other => panic!("{name} is refused: {other:?}"),
    }
}

#[test]
fn a_long_used_homes_tool_skills_share_with_the_team_after_rules_share() {
    let team = tempfile::tempdir().unwrap();
    let settings = owned_team(team.path());
    let registry = team.path().join("registry");
    let f = Fixture::new();
    shapes::build(
        &f.setup.home,
        Shapes {
            huge_files: 0,
            many: 0,
        },
    );
    f.write(shapes::CLAUDE_RULES, &shapes::long_rule_file());
    // Cursor keeps its own different text under one Claude Code skill's name.
    shapes::put(
        &f.setup.home,
        ".cursor/skills/quoted-words/SKILL.md",
        shapes::skill_md("quoted-words", "Cursor's own.", "Its own text.\n"),
    );
    // And an empty folder under another one's name, as a tool left it.
    shapes::put(
        &f.setup.home,
        ".claude/skills/left-behind/SKILL.md",
        shapes::skill_md("left-behind", "A small skill.", "Small.\n"),
    );
    std::fs::create_dir_all(f.setup.home.join(".cursor/skills/left-behind")).unwrap();
    let adopted = f.adopt_from_plan();
    assert!(adopted.blocked.is_empty(), "{adopted:?}");
    f.sync_with("");

    // Kept for Claude Code only: refused, naming the command that helps.
    let before = held(&f, &registry);
    for name in ["tidy-notes", shapes::LONG_DESCRIPTION] {
        let (refused, message) = refusal(&settings, name, &before);
        assert_eq!(
            refused,
            SkillRefusal::OneTool {
                tools: vec!["Claude Code".into()],
                step: ToAllTools::RulesShare,
            },
            "{name}"
        );
        assert!(
            message.contains("is kept for Claude Code only")
                && message.contains("Run `wenlan rules share`"),
            "{message}"
        );
    }

    let preview = f.setup.preview_share_using(fixture_skill_renderer).unwrap();
    let shared = f
        .setup
        .share_using(&preview.token, fixture_skill_renderer)
        .unwrap();
    assert!(shared.blocked.is_empty(), "{shared:?}");
    f.sync_with("");

    // Every tool now holds them: the team owner shares them, the folded and
    // the long description alike.
    let after = held(&f, &registry);
    for name in ["tidy-notes", shapes::LONG_DESCRIPTION] {
        assert_eq!(after.skills[name].scope, HeldSkillScope::Every, "{name}");
        let done = share_skill(&settings, "everyone", name, after.skills.get(name)).unwrap();
        assert_eq!(done.outcome, "shared", "{name}");
    }
    // Scripts that can run are never shared, in every tool or not.
    assert!(matches!(
        refusal(&settings, "run-checks", &after).0,
        SkillRefusal::NotShareable(NotShareableReason::Runnable(_))
    ));
    // Cursor keeps its own different copy, which Wenlan took in, so `wenlan
    // rules share` passed the name over (removing it by hand would not
    // help): the refusal names saving the copy to share for all tools, and
    // Cursor's copy is left as it was.
    let (refused, message) = refusal(&settings, "quoted-words", &after);
    assert_eq!(
        refused,
        SkillRefusal::OneTool {
            tools: vec!["Claude Code".into()],
            step: ToAllTools::OwnCopy {
                tools: vec!["Cursor".into()],
                kept_apart: true,
            },
        }
    );
    assert!(
        message.contains("Wenlan leaves what Cursor has under that name as it is")
            && message.contains("`wenlan skills save quoted-words` and no `--tool`"),
        "{message}"
    );
    assert!(f
        .text(".cursor/skills/quoted-words/SKILL.md")
        .contains("Its own text."));
    // The step it names works.
    let claude_copy = f.text(".claude/skills/quoted-words/SKILL.md");
    crate::rulesync_registry::keep_for_test(
        &f.setup,
        "quoted-words",
        SavedSkillScope::Shared,
        std::collections::BTreeMap::from([(
            std::path::PathBuf::from("SKILL.md"),
            claude_copy.into_bytes(),
        )]),
    )
    .unwrap();
    let saved = held(&f, &registry);
    let done = share_skill(
        &settings,
        "everyone",
        "quoted-words",
        saved.skills.get("quoted-words"),
    )
    .unwrap();
    assert_eq!(done.outcome, "shared");

    // An empty folder a tool had under another one's name when the setup
    // was taken in is left alone for good, so it names the save step too.
    let (refused, message) = refusal(&settings, "left-behind", &after);
    assert_eq!(
        refused,
        SkillRefusal::OneTool {
            tools: vec!["Claude Code".into(), "Codex".into()],
            step: ToAllTools::OwnCopy {
                tools: vec!["Cursor".into()],
                kept_apart: true,
            },
        }
    );
    assert!(
        message.contains("`wenlan skills save left-behind` and no `--tool`"),
        "{message}"
    );
}

/// A folder put in another tool's skills folder after the setup was taken
/// in is that tool's own: the refusal names removing it, and after that
/// step and `wenlan rules share` the skill shares.
#[test]
fn a_tool_folder_put_there_later_names_removing_it() {
    let team = tempfile::tempdir().unwrap();
    let settings = owned_team(team.path());
    let registry = team.path().join("registry");
    let f = Fixture::new();
    std::fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
    shapes::put(
        &f.setup.home,
        ".claude/skills/solo/SKILL.md",
        shapes::skill_md("solo", "A small skill.", "Small.\n"),
    );
    f.adopt_from_plan();
    std::fs::create_dir_all(f.setup.home.join(".cursor/skills/solo")).unwrap();
    f.sync_with("");
    let (refused, message) = refusal(&settings, "solo", &held(&f, &registry));
    assert!(
        matches!(
            &refused,
            SkillRefusal::OneTool {
                step: ToAllTools::OwnCopy { tools, kept_apart: false },
                ..
            } if tools == &["Cursor".to_string()]
        ),
        "{refused:?}"
    );
    assert!(
        message.contains("Cursor already has another skill or folder of that name")
            && message.contains("Remove or rename the one in Cursor's skills folder"),
        "{message}"
    );
    std::fs::remove_dir(f.setup.home.join(".cursor/skills/solo")).unwrap();
    let preview = f.setup.preview_share_using(fixture_skill_renderer).unwrap();
    let shared = f
        .setup
        .share_using(&preview.token, fixture_skill_renderer)
        .unwrap();
    assert!(shared.blocked.is_empty(), "{shared:?}");
    let now = held(&f, &registry);
    let done = share_skill(&settings, "everyone", "solo", now.skills.get("solo")).unwrap();
    assert_eq!(done.outcome, "shared");
}

/// A skill saved for one tool is refused with the save step, and the same
/// new skill in two tools with different text, asked to become one shared
/// skill, names the answers that work.
#[test]
fn a_one_tool_skill_and_a_skill_in_two_tools_name_a_working_step() {
    let team = tempfile::tempdir().unwrap();
    let settings = owned_team(team.path());
    let registry = team.path().join("registry");
    let f = Fixture::new();
    f.adopt_from_plan();
    let body = |text: &str| shapes::skill_md("pair", "Review in pairs.", text);
    shapes::put(
        &f.setup.home,
        ".claude/skills/pair/SKILL.md",
        body("Newer.\n"),
    );
    shapes::put(
        &f.setup.home,
        ".codex/skills/pair/SKILL.md",
        body("Older.\n"),
    );
    // "Newer" is by change time: written a moment apart, the two copies
    // can share one, so the older copy is dated a minute back.
    std::fs::File::options()
        .write(true)
        .open(f.setup.home.join(".codex/skills/pair/SKILL.md"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
        .unwrap();
    f.sync_with("");
    let queue = super::review_list::local_queue(&f.setup).unwrap();
    let proposal = queue
        .items
        .iter()
        .find_map(|item| match &item.content {
            RulesReviewContent::SkillProposal { proposal } if proposal.name == "pair" => {
                Some(proposal.clone())
            }
            _ => None,
        })
        .expect("one card for the skill in two tools");
    assert!(proposal.twin.is_some());
    let review = |action, scope, token| {
        skills::review_and_settle(
            &f.setup,
            SkillReviewRequest {
                id: proposal.id.clone(),
                action,
                scope,
                token,
            },
            |_| Ok(()),
            fixture_skill_renderer,
        )
    };
    let refused = review(
        SkillReviewAction::Preview,
        Some(SavedSkillScope::Shared),
        None,
    )
    .unwrap_err();
    let message = format!("{refused:?}");
    assert!(
        message.contains(&format!(
            "`wenlan skills review {} accept` with no --shared or --tool",
            proposal.id
        )) && message.contains(&format!("`wenlan skills review {} dismiss`", proposal.id)),
        "{message}"
    );
    // The step it names works: the newer copy, for each tool that has it.
    let Ok(SaveSkillResult::ReviewPreview { delivery, .. }) =
        review(SkillReviewAction::Preview, None, None)
    else {
        panic!("the newer copy previews");
    };
    assert!(delivery.blocked.is_empty(), "{delivery:?}");
    assert!(matches!(
        review(SkillReviewAction::Accept, None, Some(delivery.token)),
        Ok(SaveSkillResult::Saved { .. })
    ));
    assert!(f.text(".codex/skills/pair/SKILL.md").contains("Newer."));

    // Kept for those two tools while the person uses more: refused with
    // the save step, as `wenlan rules share` passes saved skills over.
    let pair = held(&f, &registry);
    let (refused, message) = refusal(&settings, "pair", &pair);
    assert!(
        matches!(
            refused,
            SkillRefusal::OneTool {
                step: ToAllTools::SaveAgain,
                ..
            }
        ),
        "{refused:?}"
    );
    assert!(
        message.contains("`wenlan skills save pair` and no `--tool`"),
        "{message}"
    );
}

/// A link in another tool's skills folder under the name is never one the
/// refusal asks the person to remove: removing it could remove the skill
/// it points at. It names saving the copy to share instead.
#[cfg(unix)]
#[test]
fn a_link_under_the_name_is_never_asked_to_be_removed() {
    let team = tempfile::tempdir().unwrap();
    let settings = owned_team(team.path());
    let registry = team.path().join("registry");
    let f = Fixture::new();
    std::fs::create_dir_all(f.setup.home.join(".cursor/skills")).unwrap();
    shapes::put(
        &f.setup.home,
        ".claude/skills/solo/SKILL.md",
        shapes::skill_md("solo", "A small skill.", "Small.\n"),
    );
    f.adopt_from_plan();
    shapes::link(
        &f.setup.home,
        ".cursor/skills/solo",
        "../../.claude/skills/solo",
    );
    let (refused, message) = refusal(&settings, "solo", &held(&f, &registry));
    assert!(
        matches!(
            &refused,
            SkillRefusal::OneTool {
                step: ToAllTools::OwnCopy {
                    kept_apart: true,
                    ..
                },
                ..
            }
        ),
        "{refused:?}"
    );
    assert!(
        !message.contains("Remove") && message.contains("`wenlan skills save solo`"),
        "{message}"
    );
}
