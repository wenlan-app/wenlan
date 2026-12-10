// SPDX-License-Identifier: Apache-2.0

//! UX-SKILL-SHARE-2: a team's Everywhere skills on a teammate's computer,
//! in each AI tool's own skills folder, on the made-up homes of
//! [`super::real_setup_home`].

use std::path::PathBuf;

use wenlan_types::team::{
    TeamInfo, TeamMe, TeamMemberRules, TeamMemberRulesScope, TeamMemberSkillScope,
    TeamProjectSkillFile, TeamRole, TeamSharedSkill,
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
            id: "team-1".into(),
            name: Some("Fixture team".into()),
        }),
        role: TeamRole::Member,
        signed_in_with: None,
        accounts: Vec::new(),
    };
    wenlan_core::shared_space::remember_membership(&settings, URL, "fixture-key", &me).unwrap();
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
        URL,
        "fixture-key",
        "m1",
        TeamMemberRules {
            team: "Fixture team".into(),
            etag: format!("{:0>64}", skill_scopes.len()),
            scopes: vec![TeamMemberRulesScope {
                space: "everyone".into(),
                space_id: None,
                repo_id: None,
                markdown: "- Write the test first.\n".into(),
                revision: "a".repeat(64),
                approved_at: None,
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
    // In each tool's own skills folder, as the team shared it.
    let folders = placed(&fixture);
    assert_eq!(
        folders,
        [
            PathBuf::from(".agents/skills/ship"),
            ".claude/skills/ship".into()
        ],
        "{synced:?}"
    );
    for folder in &folders {
        assert!(fixture
            .text(&folder.join("SKILL.md").to_string_lossy())
            .ends_with(SHIP));
    }
    // Their own skill of the same name wins, and is never written over.
    assert_eq!(fixture.text(".claude/skills/review/SKILL.md"), own_review);
    assert_eq!(fixture.text(".codex/skills/notes/SKILL.md"), own_notes);
    for tool in [".claude/skills", ".agents/skills"] {
        assert!(!home.join(tool).join("notes").exists(), "{tool}");
        // One project's skill goes to that project, not here.
        assert!(!home.join(tool).join("draft").exists(), "{tool}");
    }
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(
        manifest.team_skills_yours.iter().collect::<Vec<_>>(),
        ["notes", "review"]
    );
    assert!(synced.message.contains("Your own skill review is used"));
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
    assert_eq!(placed(&fixture).len(), 2);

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
    assert!(placed(&fixture).is_empty());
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
