// SPDX-License-Identifier: Apache-2.0

//! UX-SKILL-SHARE-2: a team's Everywhere skills on a teammate's computer,
//! in each AI tool's own skills folder, on the made-up homes of
//! [`super::real_setup_home`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wenlan_types::team::{
    TeamInfo, TeamMe, TeamMemberRules, TeamMemberRulesScope, TeamMemberSkillScope,
    TeamProjectSkillFile, TeamRole, TeamSharedSkill, TeamSkillHeld as Held,
};

use super::real_setup_home as shapes;
use super::tests::Fixture;
use super::Kind;

const URL: &str = "http://team.test:7879";
const SHIP: &str = "Run the release checklist, then tag.\n";

fn skill(name: &str, body: &str) -> TeamSharedSkill {
    TeamSharedSkill {
        name: name.into(),
        revision: "c".repeat(64),
        approved_at: None,
        files: vec![TeamProjectSkillFile {
            path: "SKILL.md".into(),
            text: format!("---\nname: {name}\ndescription: A team step\n---\n{body}"),
        }],
    }
}

/// Puts what a team server answered on this computer, as a member's
/// computer keeps it: `everywhere` skills shared Everywhere and `project`
/// ones shared in the Space "Roadmap".
fn receive(fixture: &Fixture, everywhere: Vec<TeamSharedSkill>, project: Vec<TeamSharedSkill>) {
    receive_from(fixture, URL, "team-1", everywhere, project);
}

/// As [`receive`], from the team at `url`.
fn receive_from(
    fixture: &Fixture,
    url: &str,
    team_id: &str,
    everywhere: Vec<TeamSharedSkill>,
    project: Vec<TeamSharedSkill>,
) {
    let settings = fixture.setup.team_settings();
    let me = TeamMe {
        member_id: "m1".into(),
        name: "Reader".into(),
        spaces: Vec::new(),
        library_spaces: Vec::new(),
        library_access: None,
        app_read_only: None,
        has_write_grant: None,
        team: Some(TeamInfo {
            id: team_id.into(),
            name: Some(format!("Fixture {team_id}")),
        }),
        role: TeamRole::Member,
        admin: false,
        signed_in_with: None,
        accounts: Vec::new(),
    };
    wenlan_core::shared_space::remember_membership(&settings, url, "fixture-key", &me).unwrap();
    let mut skill_scopes = Vec::new();
    if !everywhere.is_empty() {
        skill_scopes.push(TeamMemberSkillScope {
            space: "everyone".into(),
            space_id: None,
            repo_id: None,
            skills: everywhere,
        });
    }
    if !project.is_empty() {
        skill_scopes.push(TeamMemberSkillScope {
            space: "Roadmap".into(),
            space_id: Some("space-1".into()),
            repo_id: wenlan_core::rulesync_team::repo_identity("https://example.com/app.git"),
            skills: project,
        });
    }
    wenlan_core::shared_space::keep_received_for_test(
        &settings,
        url,
        "fixture-key",
        "m1",
        TeamMemberRules {
            skill_offers: Vec::new(),
            team: "Fixture team".into(),
            etag: format!("{:0>64}", skill_scopes.len()),
            scopes: vec![TeamMemberRulesScope {
                space: "everyone".into(),
                space_id: None,
                repo_id: None,
                markdown: "- Write the test first.\n".into(),
                revision: "a".repeat(64),
                approved_at: None,
                locked: Vec::new(),
            }],
            offers: Vec::new(),
            skill_scopes,
        },
    )
    .unwrap();
}

/// The skill folders Wenlan placed for a team, by path under the home.
fn placed(fixture: &Fixture) -> Vec<PathBuf> {
    let manifest = fixture.setup.load().unwrap().unwrap();
    manifest
        .active_deliveries()
        .filter(|(path, record)| {
            matches!(record.kind, Kind::TeamSkill { .. })
                && fixture.setup.home.join(path).join("SKILL.md").is_file()
        })
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn team_skills_reach_each_tool_own_names_win_and_go_when_unshared_or_off() {
    let fixture = Fixture::new();
    let home = fixture.setup.home.clone();
    // The person's own skill, brought in, and one only in a tool folder.
    let own_review = shapes::skill_md("review", "Mine", "My own review steps.\n");
    shapes::put(
        &fixture.setup.home,
        ".claude/skills/review/SKILL.md",
        &own_review,
    );
    let before = shapes::snapshot(&home);
    let adopted = fixture.adopt_from_plan();
    assert!(adopted.blocked.is_empty(), "{adopted:?}");
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    let own_notes = shapes::skill_md("notes", "Mine", "My notes.\n");
    shapes::put(
        &fixture.setup.home,
        ".codex/skills/notes/SKILL.md",
        &own_notes,
    );

    receive(
        &fixture,
        vec![
            skill("ship", SHIP),
            skill("review", "The team's review.\n"),
            skill("notes", "The team's notes.\n"),
        ],
        vec![skill("draft", "Draft it.\n")],
    );
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    // In each tool's own skills folder, as the team shared it. Their own
    // skill of the same name wins in the tool it is in, and the team's
    // goes to the other tool.
    let folders = placed(&fixture);
    assert_eq!(
        folders,
        [
            PathBuf::from(".agents/skills/review"),
            ".agents/skills/ship".into(),
            ".claude/skills/notes".into(),
            ".claude/skills/ship".into()
        ],
        "{synced:?}"
    );
    for folder in folders.iter().filter(|folder| folder.ends_with("ship")) {
        assert!(fixture
            .text(&folder.join("SKILL.md").to_string_lossy())
            .ends_with(SHIP));
    }
    // Never written over.
    assert_eq!(fixture.text(".claude/skills/review/SKILL.md"), own_review);
    assert_eq!(fixture.text(".codex/skills/notes/SKILL.md"), own_notes);
    for tool in [".claude/skills", ".agents/skills"] {
        // One project's skill goes to that project, not here.
        assert!(!home.join(tool).join("draft").exists(), "{tool}");
    }
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.team_skills_held.is_empty());
    assert!(synced
        .message
        .contains("You have your own skill named review in Claude Code, so the team's skill of that name is not used there. The team's skill stays in Codex."));
    // A second pass writes nothing.
    let again = fixture.sync_generated(&[]);
    assert!(
        again.written.is_empty() && again.blocked.is_empty(),
        "{again:?}"
    );

    // Changed in a tool: left as it is, with a reason, never written over.
    let edited = ".claude/skills/ship/SKILL.md";
    let delivered = fixture.text(edited);
    shapes::put(
        &fixture.setup.home,
        edited,
        "---\nname: ship\ndescription: Mine now\n---\nMy way.\n",
    );
    let synced = fixture.sync_generated(&[]);
    assert_eq!(synced.blocked.len(), 1, "{synced:?}");
    assert!(fixture.text(edited).contains("My way."));
    shapes::put(&fixture.setup.home, edited, &delivered);

    // Everywhere switched off: Wenlan takes out what it placed, theirs stays.
    let settings = fixture.setup.team_settings();
    wenlan_core::shared_space::set_everywhere(&settings, None, false).unwrap();
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(placed(&fixture).is_empty());
    assert!(!home.join(".claude/skills/ship").exists());
    assert!(!home.join(".agents/skills/ship").exists());
    assert_eq!(fixture.text(".claude/skills/review/SKILL.md"), own_review);
    wenlan_core::shared_space::set_everywhere(&settings, None, true).unwrap();
    fixture.sync_generated(&[]);
    assert_eq!(placed(&fixture).len(), 4);

    // The owner stops sharing it: gone. One the person changed stays theirs.
    shapes::put(
        &fixture.setup.home,
        ".agents/skills/ship/SKILL.md",
        "---\nname: ship\ndescription: Mine\n---\nKept.\n",
    );
    receive(
        &fixture,
        vec![skill("review", "The team's review.\n")],
        Vec::new(),
    );
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(!home.join(".claude/skills/ship").exists());
    assert!(fixture
        .text(".agents/skills/ship/SKILL.md")
        .contains("Kept."));
    assert_eq!(placed(&fixture), [PathBuf::from(".agents/skills/review")]);
    assert!(synced.message.contains("left it as yours"), "{synced:?}");

    // Shared again, then Restore: what Wenlan placed goes, and the
    // person's own files are as before.
    std::fs::remove_dir_all(home.join(".agents/skills/ship")).unwrap();
    std::fs::remove_dir_all(home.join(".codex/skills/notes")).unwrap();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    assert_eq!(placed(&fixture).len(), 2);
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    let end = shapes::snapshot(&home);
    for (path, at) in &before {
        assert_eq!(end.get(path), Some(at), "{}", path.display());
    }
    for folder in [".claude/skills/ship", ".agents/skills/ship"] {
        assert!(!home.join(folder).join("SKILL.md").exists(), "{folder}");
    }
}

/// The person's own skill of a team skill's name replaces each unchanged
/// copy Wenlan placed, with no review; a copy the person edited stays, with
/// no card, and the sync says how to use their own skill there.
#[test]
fn saved_skill_replaces_unchanged_team_deliveries_without_review() {
    let fixture = Fixture::new();
    std::fs::create_dir(fixture.setup.home.join(".gemini")).unwrap();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    let folders = placed(&fixture);
    assert_eq!(folders.len(), 3);
    let edited = folders
        .iter()
        .find(|folder| folder.starts_with(".gemini"))
        .unwrap()
        .join("SKILL.md");
    let edited_text = format!("{}My own step.\n", fixture.text(&edited.to_string_lossy()));
    std::fs::write(fixture.setup.home.join(&edited), &edited_text).unwrap();

    let own = skill("ship", "My release steps.\n").files.remove(0).text;
    super::rulesync_registry::keep_for_test(
        &fixture.setup,
        "ship",
        wenlan_types::rulesync_skill::SavedSkillScope::Shared,
        BTreeMap::from([(PathBuf::from("SKILL.md"), own.as_bytes().to_vec())]),
    )
    .unwrap();
    let saved =
        super::sync_registry_in(&fixture.setup, super::tests::fixture_skill_renderer, || {
            Ok(())
        })
        .unwrap();
    assert!(
        saved.blocked.is_empty()
            && super::tests::slashes(&saved.message).contains(
                ".claude/skills/ship: Your skill will replace the team's copy in this tool at the next sync."
            ),
        "{saved:?}"
    );
    for _ in 0..2 {
        let synced = fixture.sync_generated(&[]);
        assert_eq!(synced.blocked, ["The team's skill ship in Gemini CLI was changed there, so Wenlan left it as it is and your own skill of that name is not in that tool. To use yours there, move or rename that skill's folder, then sync again."], "{synced:?}");
        for folder in &folders {
            let text = fixture.text(&folder.join("SKILL.md").to_string_lossy());
            if folder.join("SKILL.md") == edited {
                assert_eq!(text, edited_text);
            } else {
                assert_eq!(text, own);
            }
        }
        // Nothing is asked for the edited copy: no answer could place the
        // person's own skill over it.
        let queue = super::review_list::local_queue(&fixture.setup).unwrap();
        assert!(queue.items.is_empty(), "{:?}", queue.items);
    }
}

/// The person's own skill saved for one tool replaces the team's copy in
/// that tool only: the others keep the team's copy, which follows the
/// team's next version, and the sync names the tools as they are.
#[test]
fn team_skills_test_own_skill_for_one_tool_leaves_the_team_copy_in_the_others() {
    let fixture = Fixture::new();
    std::fs::create_dir(fixture.setup.home.join(".gemini")).unwrap();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    let folders = placed(&fixture);
    assert_eq!(folders.len(), 3);

    let own = skill("ship", "My release steps.\n").files.remove(0).text;
    super::rulesync_registry::keep_for_test(
        &fixture.setup,
        "ship",
        wenlan_types::rulesync_skill::SavedSkillScope::Tool {
            tool: wenlan_types::rulesync_skill::SavedSkillTool::ClaudeCode,
        },
        BTreeMap::from([(PathBuf::from("SKILL.md"), own.as_bytes().to_vec())]),
    )
    .unwrap();
    let said = "\nYou have your own skill named ship in Claude Code, so the team's skill of that name is not used there. The team's skill stays in Codex and Gemini CLI.";
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(synced.message.contains(said), "{synced:?}");
    let again = fixture.sync_generated(&[]);
    assert!(
        again.written.is_empty() && !again.message.contains("your own skill"),
        "{again:?}"
    );
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.team_skills_held.is_empty());

    // The team's next version reaches the tools that keep its copy.
    receive(
        &fixture,
        vec![skill("ship", "Tag, then ship.\n")],
        Vec::new(),
    );
    let synced = fixture.sync_generated(&[]);
    for folder in &folders {
        let text = fixture.text(&folder.join("SKILL.md").to_string_lossy());
        if folder.starts_with(".claude") {
            assert_eq!(text, own, "{synced:?}");
        } else {
            assert!(text.ends_with("Tag, then ship.\n"), "{folder:?} {synced:?}");
        }
    }
    // Each tool's count includes the team's skill it holds.
    let status = fixture.setup.status().unwrap();
    for tool in ["claude-code", "codex", "gemini-cli"] {
        let row = status.tools.iter().find(|row| row.tool.id == tool).unwrap();
        assert_eq!(row.counts.skills, 1, "{tool}");
    }
}

/// Makes `tool` one that keeps its own rule file and holds no skill of the
/// person's: none of their saved skills is delivered to it.
fn keeps_its_own_rule_file(fixture: &Fixture, tool: &str) {
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    manifest.master.overlays.remove(tool);
    manifest.master.kept_own_rule_files.insert(tool.into());
    manifest
        .delivered
        .retain(|_, record| !matches!(&record.kind, Kind::Rule { target, .. } if target == tool));
    fixture.setup.save(&manifest).unwrap();
}

/// A tool the person's own skill is not delivered to (it keeps its own rule
/// file) is asked nothing: the team's copy stays there and follows the
/// team's next version, nothing is held back, and it goes once the team
/// stops sending it.
#[test]
fn team_skills_test_a_tool_the_own_skill_does_not_reach_keeps_the_team_copy() {
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    let folders = placed(&fixture);
    assert_eq!(folders.len(), 2);
    let kept = folders
        .iter()
        .find(|folder| folder.starts_with(".agents"))
        .unwrap();
    keeps_its_own_rule_file(&fixture, "codexcli");

    let own = skill("ship", "My release steps.\n").files.remove(0).text;
    super::rulesync_registry::keep_for_test(
        &fixture.setup,
        "ship",
        wenlan_types::rulesync_skill::SavedSkillScope::Shared,
        BTreeMap::from([(PathBuf::from("SKILL.md"), own.as_bytes().to_vec())]),
    )
    .unwrap();
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(
        synced.message.contains("\nYou have your own skill named ship in Claude Code, so the team's skill of that name is not used there. The team's skill stays in Codex."),
        "{synced:?}"
    );
    assert_eq!(fixture.text(".claude/skills/ship/SKILL.md"), own);
    let queue = super::review_list::local_queue(&fixture.setup).unwrap();
    assert!(queue.items.is_empty(), "{:?}", queue.items);

    receive(
        &fixture,
        vec![skill("ship", "Tag, then ship.\n")],
        Vec::new(),
    );
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(
        fixture
            .text(&kept.join("SKILL.md").to_string_lossy())
            .ends_with("Tag, then ship.\n"),
        "{synced:?}"
    );
    assert_eq!(fixture.text(".claude/skills/ship/SKILL.md"), own);

    receive(&fixture, Vec::new(), Vec::new());
    let synced = fixture.sync_generated(&[]);
    assert!(!fixture.setup.home.join(kept).exists(), "{synced:?}");
}

/// A tool the person's own skill is not delivered to takes no place on the
/// review list: with one place left, the own skill still replaces the
/// team's copy in the tool it is delivered to.
#[test]
fn team_skills_test_a_tool_the_own_skill_does_not_reach_takes_no_review_place() {
    use wenlan_types::rulesync_skill::{SavedSkillScope, SavedSkillTool};
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    assert_eq!(placed(&fixture).len(), 2);
    let team_text = fixture.text(".claude/skills/ship/SKILL.md");
    keeps_its_own_rule_file(&fixture, "claudecode");

    let own = |name: &str| skill(name, "My own steps.\n").files.remove(0).text;
    let codex = SavedSkillScope::Tool {
        tool: SavedSkillTool::Codex,
    };
    let waiting = (0..79).map(|index| (format!("a{index:02}"), codex));
    for (name, scope) in waiting.chain([("ship".to_string(), SavedSkillScope::Shared)]) {
        super::rulesync_registry::keep_for_test(
            &fixture.setup,
            &name,
            scope,
            BTreeMap::from([(PathBuf::from("SKILL.md"), own(&name).into_bytes())]),
        )
        .unwrap();
    }
    let synced = fixture.sync_generated(&[]);
    assert_eq!(fixture.text(".agents/skills/ship/SKILL.md"), own("ship"));
    assert_eq!(fixture.text(".claude/skills/ship/SKILL.md"), team_text);
    assert!(
        !synced
            .blocked
            .iter()
            .any(|line| line.contains("list is full")),
        "{synced:?}"
    );
}

/// A placed team skill folder with one file deleted by hand was changed by
/// the person: switching the team's Everywhere items off leaves the rest.
#[test]
fn team_skills_test_a_file_deleted_by_hand_keeps_the_rest_on_switch_off() {
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    let mut ship = skill("ship", SHIP);
    ship.files.push(TeamProjectSkillFile {
        path: "notes.md".into(),
        text: "Notes.\n".into(),
    });
    receive(&fixture, vec![ship], Vec::new());
    fixture.sync_generated(&[]);
    let folders = placed(&fixture);
    assert_eq!(folders.len(), 2);
    std::fs::remove_file(fixture.setup.home.join(&folders[0]).join("SKILL.md")).unwrap();
    let settings = fixture.setup.team_settings();
    wenlan_core::shared_space::set_everywhere(&settings, None, false).unwrap();
    let synced = fixture.sync_generated(&[]);
    assert!(
        fixture
            .setup
            .home
            .join(&folders[0])
            .join("notes.md")
            .is_file()
            && !fixture.setup.home.join(&folders[1]).exists(),
        "{synced:?}"
    );
}

/// With the review list full, the person's own skill of a team skill's
/// name cannot be queued for a tool: the team's copy stays there, and the
/// sync says the list is full and what to run first, not that the person's
/// own skill is used. The copy still goes once the team stops sending it or
/// the person switches the team's Everywhere items off, or a second team
/// sends a skill of that name; one changed here stays as the person's.
#[test]
fn team_skills_test_full_review_list_keeps_the_team_copy() {
    for withdrawn in ["withdrawn", "off", "second team"] {
        let fixture = Fixture::new();
        fixture.adopt_from_plan();
        receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
        fixture.sync_generated(&[]);
        let folders = placed(&fixture);
        assert_eq!(folders.len(), 2);
        let team_text = fixture.text(&folders[0].join("SKILL.md").to_string_lossy());

        // Own skills that sort before "ship" fill the list first.
        let own = |name: &str| skill(name, "My own steps.\n").files.remove(0).text;
        let names = (0..80).map(|index| format!("a{index:02}"));
        for name in names.chain(["ship".to_string()]) {
            super::rulesync_registry::keep_for_test(
                &fixture.setup,
                &name,
                wenlan_types::rulesync_skill::SavedSkillScope::Shared,
                BTreeMap::from([(PathBuf::from("SKILL.md"), own(&name).into_bytes())]),
            )
            .unwrap();
        }
        for _ in 0..2 {
            let synced = fixture.sync_generated(&[]);
            for folder in &folders {
                assert_eq!(
                    fixture.text(&folder.join("SKILL.md").to_string_lossy()),
                    team_text,
                    "{folder:?}"
                );
                let line = format!(
                    "{}: The review list is full, so your own skill is not in this tool yet; run `wenlan rules review` first, then sync again.",
                    folder.display()
                );
                assert!(synced.blocked.contains(&line), "{synced:?}");
            }
            assert!(
                !synced.message.contains("your own skill named ship"),
                "{synced:?}"
            );
            let manifest = fixture.setup.load().unwrap().unwrap();
            assert!(
                !manifest.team_skills_held.contains_key("ship"),
                "{:?}",
                manifest.team_skills_held
            );
        }

        // While it waits, the team's copy follows the team's next version.
        receive(
            &fixture,
            vec![skill("ship", "Tag, then ship.\n")],
            Vec::new(),
        );
        fixture.sync_generated(&[]);
        let team_text = fixture.text(&folders[0].join("SKILL.md").to_string_lossy());
        assert!(team_text.ends_with("Tag, then ship.\n"));

        let edited = folders[0].join("SKILL.md");
        let edited_text = format!("{team_text}My own step.\n");
        std::fs::write(fixture.setup.home.join(&edited), &edited_text).unwrap();
        match withdrawn {
            "withdrawn" => receive(&fixture, Vec::new(), Vec::new()),
            "off" => {
                let settings = fixture.setup.team_settings();
                wenlan_core::shared_space::set_everywhere(&settings, None, false).unwrap();
            }
            // A second team sending the same name: neither is kept, as
            // when the list is not full.
            _ => receive_from(
                &fixture,
                "http://other.test:7879",
                "team-2",
                vec![skill("ship", SHIP)],
                Vec::new(),
            ),
        }
        let synced = fixture.sync_generated(&[]);
        assert!(placed(&fixture).is_empty(), "{withdrawn} {synced:?}");
        assert!(
            !fixture.setup.home.join(&folders[1]).exists(),
            "{withdrawn} {synced:?}"
        );
        assert_eq!(fixture.text(&edited.to_string_lossy()), edited_text);
        assert!(synced.message.contains("left it as yours"), "{synced:?}");
        if withdrawn == "second team" {
            // One of the two withdraws: no copy is in the tools, so the
            // person's own skill is not said to be used there.
            receive_from(
                &fixture,
                "http://other.test:7879",
                "team-2",
                Vec::new(),
                Vec::new(),
            );
            let synced = fixture.sync_generated(&[]);
            assert!(
                synced
                    .message
                    .contains("You have your own skill named ship")
                    && !synced.message.contains("is used"),
                "{synced:?}"
            );
        }
    }
}

/// A path Wenlan placed that became a link holds back only its skill; a
/// tool skills folder that is a link holds back only that tool, says so
/// plainly, and is never counted as the person's own skill; two teams
/// sharing one name are both skipped, with that reason.
#[test]
fn team_skills_a_linked_path_holds_back_only_its_skill_and_one_name_from_two_teams_is_skipped() {
    let fixture = Fixture::new();
    let home = fixture.setup.home.clone();
    assert!(fixture.adopt_from_plan().blocked.is_empty());
    receive(
        &fixture,
        vec![skill("ship", SHIP), skill("lint", "Lint A.\n")],
        Vec::new(),
    );
    receive_from(
        &fixture,
        "http://other.test:7879",
        "team-2",
        vec![skill("lint", "Lint B.\n")],
        Vec::new(),
    );
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert_eq!(placed(&fixture).len(), 2, "{synced:?}");
    for tool in [".claude/skills", ".agents/skills"] {
        assert!(!home.join(tool).join("lint").exists(), "{tool}");
    }
    assert!(
        synced
            .message
            .contains("More than one team shares a skill named lint"),
        "{synced:?}"
    );
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(manifest.team_skills_held.get("lint"), Some(&Held::SameName));

    // Links need Unix here; the checks above run everywhere.
    #[cfg(unix)]
    {
        // A placed file replaced by a link: that skill in that tool waits; the
        // rest of the sync goes on, a newly shared skill included.
        let linked = home.join(".claude/skills/ship/SKILL.md");
        std::fs::remove_file(&linked).unwrap();
        std::fs::write(home.join("elsewhere.md"), "Elsewhere.\n").unwrap();
        std::os::unix::fs::symlink(home.join("elsewhere.md"), &linked).unwrap();
        receive(
            &fixture,
            vec![skill("ship", SHIP), skill("draft", "Draft it.\n")],
            Vec::new(),
        );
        let synced = fixture.sync_generated(&[]);
        assert_eq!(synced.blocked.len(), 1, "{synced:?}");
        // No raw system error, and the next step.
        assert_eq!(
            synced.blocked,
            ["The team's skill ship in Claude Code could not be read, so Wenlan left it as it is. A linked file or folder is never written through: put a real folder or file there, then sync again."],
            "{synced:?}"
        );
        assert!(
            home.join(".claude/skills/draft/SKILL.md").is_file(),
            "{synced:?}"
        );
        assert!(
            home.join(".agents/skills/draft/SKILL.md").is_file(),
            "{synced:?}"
        );
        // No longer shared while linked: kept on record, the link left alone.
        receive(&fixture, vec![skill("draft", "Draft it.\n")], Vec::new());
        let synced = fixture.sync_generated(&[]);
        assert_eq!(synced.blocked.len(), 1, "{synced:?}");
        assert!(std::fs::symlink_metadata(&linked).unwrap().is_symlink());
        assert!(!home.join(".agents/skills/ship").exists(), "{synced:?}");
        std::fs::remove_file(&linked).unwrap();
        let synced = fixture.sync_generated(&[]);
        assert!(synced.blocked.is_empty(), "{synced:?}");
        assert!(!home.join(".claude/skills/ship").exists(), "{synced:?}");

        // A tool's skills folder that is a link: the team's skills are held
        // back as a read problem naming the folder, not as the person's own.
        std::fs::remove_dir_all(home.join(".claude/skills")).unwrap();
        std::os::unix::fs::symlink(home.join(".agents/skills"), home.join(".claude/skills"))
            .unwrap();
        receive(&fixture, vec![skill("plan", "Plan it.\n")], Vec::new());
        let synced = fixture.sync_generated(&[]);
        assert!(
            synced
                .message
                .contains("Wenlan could not read Claude Code's skills folder (")
                && synced
                    .message
                    .contains("so it left the team's skills there as they are: plan."),
            "{synced:?}"
        );
        assert!(
            !synced.message.contains("your own skill named plan"),
            "{synced:?}"
        );
        // Codex's own folder is a plain one: the team's skill goes there.
        assert!(
            home.join(".agents/skills/plan/SKILL.md").is_file(),
            "{synced:?}"
        );
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert!(!manifest.team_skills_held.contains_key("plan"));
        // The only tool there is cannot be checked: the skill is held.
        std::fs::remove_dir_all(home.join(".codex")).unwrap();
        receive(
            &fixture,
            vec![skill("plan", "Plan it.\n"), skill("park", "Park it.\n")],
            Vec::new(),
        );
        fixture.sync_generated(&[]);
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert_eq!(
            manifest.team_skills_held.get("park"),
            Some(&Held::FolderUnreadable)
        );
    }
}

/// UX-SKILL-SHARE-3: the scan of skills the AI tools have leaves out only the
/// folders Wenlan placed for a team, by path, so the web and `wenlan skills
/// scan` agree. The person's own tool skill of a team skill's name is listed
/// before the first sync that receives it and after it.
#[test]
fn ux_skill_share_3_the_tool_scan_leaves_out_only_folders_placed_for_a_team() {
    let fixture = Fixture::new();
    let home = fixture.setup.home.clone();
    let adopted = fixture.adopt_from_plan();
    assert!(adopted.blocked.is_empty(), "{adopted:?}");
    fixture.sync_generated(&[]);
    let registry = tempfile::tempdir().unwrap();
    let scan = || {
        let folders = fixture
            .setup
            .load()
            .unwrap()
            .map(|manifest| {
                super::team_skill_folders_in(&fixture.setup.home_files().unwrap(), &manifest)
            })
            .unwrap_or_default();
        crate::rulesync_registry::scan_sources(registry.path(), &home, &folders, false)
            .into_iter()
            .map(|skill| skill.name)
            .collect::<Vec<_>>()
    };
    shapes::put(
        &home,
        ".codex/skills/notes/SKILL.md",
        shapes::skill_md("notes", "Mine", "My notes.\n"),
    );
    // Received, not synced yet: nothing placed, the person's own is listed.
    receive(
        &fixture,
        vec![skill("ship", SHIP), skill("notes", "The team's notes.\n")],
        Vec::new(),
    );
    assert!(scan().contains(&"notes".to_string()), "{:?}", scan());
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    // The team's "notes" goes only to the tool that has none of the
    // person's own by that name.
    assert_eq!(
        placed(&fixture),
        [
            PathBuf::from(".agents/skills/ship"),
            ".claude/skills/notes".into(),
            ".claude/skills/ship".into()
        ]
    );
    let found = scan();
    assert!(found.contains(&"notes".to_string()), "{found:?}");
    assert!(!found.contains(&"ship".to_string()), "{found:?}");
    // Without the manifest's list the same folders would be listed.
    let unfiltered: Vec<_> = crate::rulesync_registry::scan_sources(
        registry.path(),
        &home,
        &std::collections::BTreeSet::new(),
        false,
    )
    .into_iter()
    .map(|skill| skill.name)
    .collect();
    assert!(unfiltered.contains(&"ship".to_string()), "{unfiltered:?}");
}

/// UX-SKILL-SHARE-3: a placed team skill folder the person then edited is
/// theirs to keep, so the tool scan lists it and Bring in can take it.
#[test]
fn ux_skill_share_3_the_tool_scan_lists_a_placed_team_skill_the_person_edited() {
    // Also UX-SKILL-SHARE-4: that edited copy is the one a teammate offers.
    let fixture = Fixture::new();
    let home = fixture.setup.home.clone();
    let adopted = fixture.adopt_from_plan();
    assert!(adopted.blocked.is_empty(), "{adopted:?}");
    fixture.sync_generated(&[]);
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    let registry = tempfile::tempdir().unwrap();
    let scan = || tool_scan(&fixture, registry.path());
    assert!(!scan().contains(&"ship".to_string()), "{:?}", scan());

    let copies = || {
        let manifest = fixture.setup.load().unwrap().unwrap();
        let root = fixture.setup.home_files().unwrap();
        super::team_skills::changed_team_skill_copies(&root, &manifest, "ship")
    };
    assert!(copies().is_empty(), "an unchanged copy is not offered");
    let edited = home.join(".claude/skills/ship/SKILL.md");
    let text = std::fs::read_to_string(&edited).unwrap();
    std::fs::write(&edited, format!("{text}My own step.\n")).unwrap();
    assert!(scan().contains(&"ship".to_string()), "{:?}", scan());
    // UX-SKILL-SHARE-4: the edited copy is the one a teammate offers.
    let found = copies();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(String::from_utf8_lossy(&found[0]["SKILL.md"]).ends_with("My own step.\n"));
    // The next sync keeps the edit and still holds the folder on record;
    // the scan keeps listing it.
    let synced = fixture.sync_generated(&[]);
    assert_eq!(synced.blocked.len(), 1, "{synced:?}");
    assert!(std::fs::read_to_string(&edited)
        .unwrap()
        .ends_with("My own step.\n"));
    assert!(scan().contains(&"ship".to_string()), "{:?}", scan());
}

/// UX-SKILL-SHARE-3: the person's own skill put back at the path of a placed
/// team skill folder is listed by the tool scan, not hidden as the team's.
#[test]
fn ux_skill_share_3_the_tool_scan_lists_own_skill_put_at_a_placed_path() {
    let fixture = Fixture::new();
    let home = fixture.setup.home.clone();
    let adopted = fixture.adopt_from_plan();
    assert!(adopted.blocked.is_empty(), "{adopted:?}");
    fixture.sync_generated(&[]);
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    let registry = tempfile::tempdir().unwrap();
    let scan = || tool_scan(&fixture, registry.path());
    assert!(!scan().contains(&"ship".to_string()), "{:?}", scan());

    std::fs::remove_dir_all(home.join(".claude/skills/ship")).unwrap();
    shapes::put(
        &home,
        ".claude/skills/ship/SKILL.md",
        shapes::skill_md("ship", "Mine", "My own release steps.\n"),
    );
    assert!(scan().contains(&"ship".to_string()), "{:?}", scan());
}

/// The names the tool scan lists, leaving out the team folders the manifest
/// holds as placed and unchanged.
fn tool_scan(fixture: &Fixture, registry: &Path) -> Vec<String> {
    let folders = fixture
        .setup
        .load()
        .unwrap()
        .map(|manifest| {
            super::team_skill_folders_in(&fixture.setup.home_files().unwrap(), &manifest)
        })
        .unwrap_or_default();
    crate::rulesync_registry::scan_sources(registry, &fixture.setup.home, &folders, false)
        .into_iter()
        .map(|skill| skill.name)
        .collect()
}

/// Answers the skill card `id` as the person would.
fn answer(fixture: &Fixture, id: &str, action: wenlan_types::rulesync_skill::SkillReviewAction) {
    use wenlan_types::rulesync_skill::{SaveSkillResult, SkillReviewAction, SkillReviewRequest};
    let ask = |action, token| {
        super::rulesync_registry::review_and_settle(
            &fixture.setup,
            SkillReviewRequest {
                id: id.into(),
                action,
                scope: None,
                token,
            },
            |_| Ok(()),
            super::tests::fixture_skill_renderer,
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

fn cards(fixture: &Fixture) -> Vec<wenlan_types::rulesync_skill::SkillProposal> {
    let enrolled = fixture.setup.enrolled_target_ids().unwrap();
    super::rulesync_registry::pending_skill_reviews(&fixture.setup, &enrolled).unwrap()
}

/// The team's copy leaves a tool for the person's own skill only when that
/// skill is in that tool's folder. One an AI tool proposed for Codex while
/// Codex kept its own rule file was written nowhere: after Codex takes the
/// shared rules again, the team's copy is still there and follows the team.
#[test]
fn team_skills_test_an_own_skill_never_written_to_a_tool_leaves_the_team_copy() {
    use wenlan_types::rulesync_skill::{
        SaveSkillRequest, SavedSkillScope, SavedSkillTool, SkillReviewAction,
    };
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    assert_eq!(placed(&fixture).len(), 2);
    let team_text = fixture.text(".agents/skills/ship/SKILL.md");
    keeps_its_own_rule_file(&fixture, "codexcli");

    let request = SaveSkillRequest {
        name: "ship".into(),
        description: "My release steps".into(),
        body: "My release steps.\n".into(),
        files: Vec::new(),
        scope: SavedSkillScope::Tool {
            tool: SavedSkillTool::Codex,
        },
    };
    let card =
        super::rulesync_registry::propose_for_test(&fixture.setup, "codex", &request).unwrap();
    answer(&fixture, &card.id, SkillReviewAction::Accept);
    assert_eq!(fixture.text(".agents/skills/ship/SKILL.md"), team_text);

    let lines = crate::skill_grow::tfl(&[]);
    let plan = fixture
        .setup
        .preview_adoption_of(
            Some(("codexcli", &lines)),
            super::tests::fixture_rule_renderer,
            super::tests::fixture_skill_renderer,
        )
        .unwrap();
    let used = fixture
        .setup
        .adopt_of(
            Some(("codexcli", &lines)),
            &plan.token,
            super::tests::fixture_rule_renderer,
            super::tests::fixture_skill_renderer,
        )
        .unwrap();
    assert!(used.blocked.is_empty(), "{used:?}");

    let synced = fixture.sync_generated(&[]);
    assert_eq!(
        fixture.text(".agents/skills/ship/SKILL.md"),
        team_text,
        "{synced:?}"
    );
    receive(
        &fixture,
        vec![skill("ship", "Tag, then ship.\n")],
        Vec::new(),
    );
    let synced = fixture.sync_generated(&[]);
    assert!(!synced.message.contains("your own skill"), "{synced:?}");
    for tool in [".agents/skills", ".claude/skills"] {
        assert!(
            fixture
                .text(&format!("{tool}/ship/SKILL.md"))
                .ends_with("Tag, then ship.\n"),
            "{tool} {synced:?}"
        );
    }
}

/// The person's own skill saved for Claude Code, its delivery there left
/// out by the person: nothing of theirs is in Claude Code, so the team's
/// copy stays and follows the team's next version.
#[test]
fn team_skills_test_a_left_out_own_skill_delivery_leaves_the_team_copy() {
    use wenlan_types::rulesync_skill::{SavedSkillScope, SavedSkillTool, SkillReviewAction};
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    assert_eq!(placed(&fixture).len(), 2);

    let own = skill("ship", "My release steps.\n").files.remove(0).text;
    super::rulesync_registry::keep_for_test(
        &fixture.setup,
        "ship",
        SavedSkillScope::Tool {
            tool: SavedSkillTool::ClaudeCode,
        },
        BTreeMap::from([(PathBuf::from("SKILL.md"), own.as_bytes().to_vec())]),
    )
    .unwrap();
    super::sync_registry_in(&fixture.setup, super::tests::fixture_skill_renderer, || {
        Ok(())
    })
    .unwrap();
    let waiting = cards(&fixture);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    answer(&fixture, &waiting[0].id, SkillReviewAction::Dismiss);

    receive(
        &fixture,
        vec![skill("ship", "Tag, then ship.\n")],
        Vec::new(),
    );
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(!synced.message.contains("your own skill"), "{synced:?}");
    for folder in [".claude/skills/ship", ".agents/skills/ship"] {
        let file = fixture.setup.home.join(folder).join("SKILL.md");
        assert!(file.is_file(), "{folder} {synced:?}");
        assert!(
            std::fs::read_to_string(file)
                .unwrap()
                .ends_with("Tag, then ship.\n"),
            "{folder} {synced:?}"
        );
    }
}

/// A linked skills folder in one tool, holding a folder of a team skill's
/// name, says nothing about the other tools: their copies of the team's
/// skill stay and follow the team's next version.
#[cfg(unix)]
#[test]
fn team_skills_test_a_linked_skills_folder_in_one_tool_leaves_the_other_tools_alone() {
    let fixture = Fixture::new();
    let home = fixture.setup.home.clone();
    std::fs::create_dir(home.join(".gemini")).unwrap();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("pair", "Pair up.\n")], Vec::new());
    fixture.sync_generated(&[]);
    let folders = placed(&fixture);
    assert_eq!(folders.len(), 3);

    shapes::put(
        &home,
        "elsewhere/pair/SKILL.md",
        shapes::skill_md("pair", "Mine", "My own pairing.\n"),
    );
    std::fs::create_dir(home.join(".cursor")).unwrap();
    std::os::unix::fs::symlink(home.join("elsewhere"), home.join(".cursor/skills")).unwrap();
    receive(
        &fixture,
        vec![skill("pair", "Pair, then swap.\n")],
        Vec::new(),
    );
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(!synced.message.contains("pair"), "{synced:?}");
    for folder in &folders {
        let file = home.join(folder).join("SKILL.md");
        assert!(file.is_file(), "{folder:?} {synced:?}");
        assert!(
            std::fs::read_to_string(file)
                .unwrap()
                .ends_with("Pair, then swap.\n"),
            "{folder:?} {synced:?}"
        );
    }
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.team_skills_held.is_empty());
}

/// The background pass puts the person's own skill over the team's
/// unchanged copy as a sync does, so no card waits for it and the rest of
/// the delivery goes on: a skill the team shared since reaches the tools.
#[test]
fn team_skills_test_the_background_pass_replaces_the_team_copy_and_delivers_the_rest() {
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    assert_eq!(placed(&fixture).len(), 2);

    let own = skill("ship", "My release steps.\n").files.remove(0).text;
    super::rulesync_registry::keep_for_test(
        &fixture.setup,
        "ship",
        wenlan_types::rulesync_skill::SavedSkillScope::Shared,
        BTreeMap::from([(PathBuf::from("SKILL.md"), own.as_bytes().to_vec())]),
    )
    .unwrap();
    receive(
        &fixture,
        vec![skill("ship", SHIP), skill("lint", "Lint it.\n")],
        Vec::new(),
    );
    let root = fixture.setup.home_files().unwrap();
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    fixture
        .setup
        .watch_delivery(
            &root,
            &mut manifest,
            &crate::skill_grow::tfl(&[]),
            super::tests::fixture_rule_renderer,
            super::tests::fixture_skill_renderer,
        )
        .unwrap();
    assert!(cards(&fixture).is_empty(), "{:?}", cards(&fixture));
    for tool in [".claude/skills", ".agents/skills"] {
        assert_eq!(fixture.text(&format!("{tool}/ship/SKILL.md")), own);
        assert!(
            fixture
                .setup
                .home
                .join(tool)
                .join("lint/SKILL.md")
                .is_file(),
            "{tool}"
        );
    }
}

/// The person saves their own skill with the team's name and text: each
/// unchanged copy is theirs from then on, and stays when the team stops
/// sharing the skill.
#[test]
fn team_skills_test_an_own_skill_of_the_same_text_makes_the_team_copy_theirs() {
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    let folders = placed(&fixture);
    assert_eq!(folders.len(), 2);
    let own = fixture.text(".claude/skills/ship/SKILL.md");

    super::rulesync_registry::keep_for_test(
        &fixture.setup,
        "ship",
        wenlan_types::rulesync_skill::SavedSkillScope::Shared,
        BTreeMap::from([(PathBuf::from("SKILL.md"), own.as_bytes().to_vec())]),
    )
    .unwrap();
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(cards(&fixture).is_empty(), "{:?}", cards(&fixture));
    assert!(placed(&fixture).is_empty(), "{:?}", placed(&fixture));

    receive(&fixture, Vec::new(), Vec::new());
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    for folder in &folders {
        let text = fixture.text(&folder.join("SKILL.md").to_string_lossy());
        assert_eq!(text, own, "{folder:?}");
    }
}

/// Runs the calling test again in a process of its own, whose installed
/// skills are kept in a folder no other test reads (they are found through
/// `WENLAN_DATA_DIR`, one per process). True in that process, where the
/// test's body runs; false in the one that started it.
fn in_own_installed_skills(test: &str) -> bool {
    const CHILD: &str = "WENLAN_TEST_TEAM_SKILL_INSTALLED_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let temp = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("rulesync_routes::team_skills_test::{test}"),
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env("WENLAN_DATA_DIR", temp.path())
        .env("WENLAN_NO_AUTOSTART", "1")
        .env_remove("WENLAN_SESSION")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

/// Installs the skill `name` with `body` for every tool, as the person
/// does from the skills list.
fn install(name: &str, body: &str) {
    let source = tempfile::tempdir().unwrap();
    let folder = source.path().join(name);
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), body).unwrap();
    wenlan_core::skill_registry::import_local(
        &wenlan_core::skill_registry::default_wenlan_root(),
        &folder,
        1,
    )
    .unwrap();
}

/// A skill from a publisher goes back to the tools after a restore too.
#[test]
fn team_skills_test_an_installed_skill_gone_since_the_backup_goes_back() {
    if !in_own_installed_skills(
        "team_skills_test_an_installed_skill_gone_since_the_backup_goes_back",
    ) {
        return;
    }
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    let own = skill("ship", "My release steps.\n").files.remove(0).text;
    install("ship", &own);
    fixture.sync_generated(&[]);
    for tool in [".claude/skills", ".agents/skills"] {
        std::fs::remove_dir_all(fixture.setup.home.join(tool).join("ship")).unwrap();
    }
    let mark = fixture.setup.data.join(super::SKILLS_GO_BACK);
    std::fs::write(&mark, "").unwrap();
    let back = fixture.sync_generated(&[]);
    assert!(back.blocked.is_empty(), "{back:?}");
    for tool in [".claude/skills", ".agents/skills"] {
        assert_eq!(fixture.text(&format!("{tool}/ship/SKILL.md")), own);
    }
    assert!(!mark.exists());
}

/// A sync whose skills are staged by `render`.
fn sync_rendering(
    fixture: &Fixture,
    render: impl Fn(&str, &super::SkillPackages) -> anyhow::Result<super::SkillFiles>,
) -> anyhow::Result<super::RulesSyncReport> {
    let root = fixture.setup.home_files().unwrap();
    let _lock = fixture.setup.lock().unwrap();
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    fixture.setup.sync_locked(
        &root,
        &mut manifest,
        &crate::skill_grow::tfl(&[]),
        super::tests::fixture_rule_renderer,
        render,
    )
}

/// An installed skill of a team skill's name that cannot be put in a tool
/// leaves the team's copy there, untouched, and is not called the person's
/// own skill in that tool; a delivery that stops with an error leaves every
/// copy.
#[test]
fn team_skills_test_an_installed_skill_that_does_not_land_leaves_the_team_copy() {
    if !in_own_installed_skills(
        "team_skills_test_an_installed_skill_that_does_not_land_leaves_the_team_copy",
    ) {
        return;
    }
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    assert_eq!(placed(&fixture).len(), 2);
    let team = skill("ship", SHIP).files.remove(0).text;

    let own = skill("ship", "My release steps.\n").files.remove(0).text;
    install("ship", &own);

    // The delivery stops with an error (what it would write looks like a
    // key): nothing of the team's is taken out.
    let (credential, _) = super::tests::RULE_CREDENTIALS[0];
    let keyed = |renderer: &str, skills: &super::SkillPackages| {
        let mut files = super::tests::fixture_skill_renderer(renderer, skills)?;
        for bytes in files.values_mut() {
            bytes.extend_from_slice(format!("{credential}\n").as_bytes());
        }
        Ok(files)
    };
    let stopped = sync_rendering(&fixture, keyed);
    assert!(stopped.is_err(), "{stopped:?}");
    for tool in [".claude/skills", ".agents/skills"] {
        assert_eq!(fixture.text(&format!("{tool}/ship/SKILL.md")), team);
    }
    assert_eq!(placed(&fixture).len(), 2);

    // Claude Code cannot take the installed skill; Codex can. Pass after
    // pass the team's copy in Claude Code is not rewritten.
    let claude_fails = |renderer: &str, skills: &super::SkillPackages| {
        anyhow::ensure!(renderer != "claudecode", "this tool takes no skills now");
        super::tests::fixture_skill_renderer(renderer, skills)
    };
    for pass in 0..2 {
        let synced = sync_rendering(&fixture, claude_fails).unwrap();
        assert_eq!(fixture.text(".claude/skills/ship/SKILL.md"), team);
        assert_eq!(fixture.text(".agents/skills/ship/SKILL.md"), own);
        assert_eq!(placed(&fixture), [PathBuf::from(".claude/skills/ship")]);
        assert!(
            !synced
                .written
                .iter()
                .any(|path| path.contains(".claude/skills/ship")),
            "{pass} {synced:?}"
        );
        assert!(
            !synced.message.contains("is not in your AI tools"),
            "{synced:?}"
        );
        assert_eq!(
            synced.message.contains(
                "You have your own skill named ship in Codex, so the team's skill of that name is not used there. The team's skill stays in Claude Code."
            ),
            pass == 0,
            "{pass} {synced:?}"
        );
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert!(manifest.team_skills_held.is_empty(), "{manifest:?}");
    }
}

/// An installed skill of a team skill's name takes the place of the team's
/// unchanged copy in each tool, and the team's copy comes back once the
/// installed skill is removed.
#[test]
fn team_skills_test_an_installed_skill_replaces_the_unchanged_team_copy() {
    if !in_own_installed_skills(
        "team_skills_test_an_installed_skill_replaces_the_unchanged_team_copy",
    ) {
        return;
    }
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    receive(&fixture, vec![skill("ship", SHIP)], Vec::new());
    fixture.sync_generated(&[]);
    assert_eq!(placed(&fixture).len(), 2);
    let team = skill("ship", SHIP).files.remove(0).text;

    let own = skill("ship", "My release steps.\n").files.remove(0).text;
    install("ship", &own);
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    for tool in [".claude/skills", ".agents/skills"] {
        assert_eq!(fixture.text(&format!("{tool}/ship/SKILL.md")), own);
    }
    assert!(placed(&fixture).is_empty());
    let said = "You have your own skill named ship, so the team's skill of that name is not in your AI tools.";
    assert!(synced.message.contains(said), "{synced:?}");
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(
        manifest.team_skills_held,
        BTreeMap::from([("ship".to_owned(), Held::YoursUsed)])
    );
    // Said once, and nothing is written again.
    let again = fixture.sync_generated(&[]);
    assert!(!again.message.contains(said), "{again:?}");
    assert!(
        !again.written.iter().any(|path| path.contains("ship")),
        "{again:?}"
    );

    let root = wenlan_core::skill_registry::default_wenlan_root();
    wenlan_core::skill_registry::remove(&root, "ship", &[]).unwrap();
    let back = fixture.sync_generated(&[]);
    assert!(back.blocked.is_empty(), "{back:?}");
    for tool in [".claude/skills", ".agents/skills"] {
        assert_eq!(fixture.text(&format!("{tool}/ship/SKILL.md")), team);
    }
    assert_eq!(placed(&fixture).len(), 2);
}
