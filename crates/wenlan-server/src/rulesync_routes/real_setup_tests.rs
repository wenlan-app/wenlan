// SPDX-License-Identifier: Apache-2.0

//! The skills journeys (bring in, send to the tools, edit, put back) on the
//! made-up long-used home of [`real_setup_home`], and on the three homes a
//! new user has. Each shape either works or is left exactly as it was.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wenlan_core::rulesync_adopt::Adoption;

use super::real_setup_home::{self as shapes, At, Entry, NewUser, Shapes};
use super::tests::Fixture;

const CLAUDE_SKILLS: &str = ".claude/skills";

fn discover(fixture: &Fixture) -> Adoption {
    let _lock = fixture.setup.lock().unwrap();
    let existing = fixture.setup.adoptable_manifest().unwrap();
    fixture
        .setup
        .discover_for_adoption(existing.as_ref())
        .unwrap()
}

/// The paths of `before` that are not the same in `after`, and those `after`
/// has that `before` did not.
fn changed(before: &BTreeMap<PathBuf, At>, after: &BTreeMap<PathBuf, At>) -> Vec<PathBuf> {
    before
        .iter()
        .filter(|(path, at)| after.get(*path) != Some(at))
        .map(|(path, _)| path.clone())
        .chain(
            after
                .keys()
                .filter(|path| !before.contains_key(*path))
                .cloned(),
        )
        .collect()
}

/// Everything under the entries Wenlan has no business with.
fn not_wenlans(home: &BTreeMap<PathBuf, At>) -> BTreeMap<PathBuf, At> {
    let left_alone: Vec<PathBuf> = shapes::CLAUDE_ENTRIES
        .iter()
        .filter(|(_, entry)| *entry != Entry::Skill)
        .map(|(name, _)| Path::new(CLAUDE_SKILLS).join(name))
        .chain([".claude/old-setup".into(), ".codex/config.toml".into()])
        .collect();
    home.iter()
        .filter(|(path, _)| left_alone.iter().any(|entry| path.starts_with(entry)))
        .map(|(path, at)| (path.clone(), at.clone()))
        .collect()
}

fn long_used_home(shapes: Shapes) -> (Fixture, BTreeMap<PathBuf, At>) {
    let fixture = Fixture::new();
    shapes::build(&fixture.setup.home, shapes);
    fixture.write(shapes::CLAUDE_RULES, &shapes::long_rule_file());
    let before = shapes::snapshot(&fixture.setup.home);
    (fixture, before)
}

/// Bring in, send, edit one skill in its tool, send again, put back.
fn run_the_skills_journey(fixture: &Fixture, before: &BTreeMap<PathBuf, At>, huge_files: usize) {
    let home = fixture.setup.home.clone();
    let adoption = discover(fixture);

    // What cannot be a skill is named with its reason, and nothing else is.
    let skipped: BTreeMap<String, String> = adoption
        .skipped
        .iter()
        .map(|(path, skip)| {
            (
                path.to_string_lossy().into_owned(),
                format!("{:?}", skip.code),
            )
        })
        .collect();
    let mut expected: BTreeMap<String, String> = [
        ("loose-parts", "SkillEntryMissing"),
        ("empty-shell", "SkillEntryMissing"),
    ]
    .into_iter()
    .map(|(name, code)| (format!("{CLAUDE_SKILLS}/{name}"), code.to_owned()))
    .collect();
    if cfg!(unix) {
        for name in ["gone-one", "gone-two"] {
            expected.insert(format!("{CLAUDE_SKILLS}/{name}"), "SkillUnreadable".into());
        }
    }
    assert_eq!(skipped, expected);
    for skip in adoption.skipped.values() {
        assert!(!skip.reason.trim().is_empty(), "{skip:?}");
    }

    // Every real skill is found whole.
    let found: BTreeMap<&str, usize> = adoption
        .skills
        .iter()
        .filter(|skill| skill.targets.contains("claudecode"))
        .map(|skill| (skill.name.as_str(), skill.files.len()))
        .collect();
    for (name, entry) in shapes::CLAUDE_ENTRIES {
        assert_eq!(
            found.contains_key(name),
            *entry == Entry::Skill,
            "{name}: {found:?}"
        );
    }
    assert_eq!(found["run-checks"], 3);
    if huge_files > 0 {
        assert_eq!(found[shapes::HUGE], huge_files);
    }

    let adopted = fixture.adopt_from_plan();
    assert!(adopted.blocked.is_empty(), "{adopted:?}");
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");

    let after = shapes::snapshot(&home);
    // Dead links, folders without a SKILL.md, loose files, the tool's own
    // dot folder and its settings file are exactly as they were.
    assert_eq!(not_wenlans(&after), not_wenlans(before));
    // No skill is half there: every file of every skill is still in its
    // tool, and only a SKILL.md may have been written again.
    for (path, at) in before {
        if !path.starts_with(CLAUDE_SKILLS) || matches!(at, At::Link(_)) {
            continue;
        }
        let now = after
            .get(path)
            .unwrap_or_else(|| panic!("{} is gone", path.display()));
        if path.file_name().is_some_and(|name| name != "SKILL.md") {
            assert_eq!(now, at, "{}", path.display());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let script = home.join(CLAUDE_SKILLS).join("run-checks/scripts/check.sh");
        assert_ne!(script.metadata().unwrap().permissions().mode() & 0o111, 0);
    }

    // The person edits a skill in the tool. The next send keeps their
    // words and says the change waits for them, and how to answer it.
    let edited = format!("{CLAUDE_SKILLS}/tidy-notes/SKILL.md");
    let delivered = fixture.text(&edited);
    fixture.write(
        &edited,
        &format!("{delivered}\nAnd name who owns each next step.\n"),
    );
    let again = fixture.sync_generated(&[]);
    assert_eq!(again.blocked.len(), 1, "{again:?}");
    assert!(
        again.blocked[0].contains("tidy-notes") && again.blocked[0].contains("wenlan rules review"),
        "{again:?}"
    );
    assert!(fixture.text(&edited).contains("who owns each next step"));

    // Putting it back while that change waits is refused with the reason,
    // and nothing in the home moves.
    let waiting = shapes::snapshot(&home);
    let refused = fixture.setup.restore().unwrap();
    assert_eq!(refused.blocked.len(), 1, "{refused:?}");
    assert!(
        refused.blocked[0].contains("tidy-notes") && refused.blocked[0].contains("wenlan rules"),
        "{refused:?}"
    );
    assert_eq!(
        changed(&waiting, &shapes::snapshot(&home)),
        Vec::<PathBuf>::new()
    );

    // With the edit taken back, the home the person had returns byte for
    // byte: dead links, loose files and every file of the huge skill.
    fixture.write(&edited, &delivered);
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(
        changed(before, &shapes::snapshot(&home)),
        Vec::<PathBuf>::new()
    );
}

#[test]
fn real_setup_skills_journey_leaves_every_odd_shape_as_it_was() {
    let shapes = Shapes {
        huge_files: 48,
        many: 4,
    };
    let (fixture, before) = long_used_home(shapes);
    run_the_skills_journey(&fixture, &before, shapes.huge_files);
}

/// The full size of the biggest real skill: 668 files in 19 MB. About a
/// minute in a debug build, so it runs by hand:
/// `cargo test -p wenlan-server --lib real_setup_skills_journey_at_full_size -- --ignored`
#[test]
#[ignore = "about a minute; run by hand after changing how skills are copied"]
fn real_setup_skills_journey_at_full_size() {
    let shapes = Shapes {
        huge_files: shapes::HUGE_FILES,
        many: 85,
    };
    let (fixture, before) = long_used_home(shapes);
    run_the_skills_journey(&fixture, &before, shapes.huge_files);
}

#[test]
fn real_setup_new_user_homes_come_in_sync_and_go_back() {
    for user in NewUser::ALL {
        let fixture = Fixture::plain();
        let home = fixture.setup.home.clone();
        user.build(&home);
        let before = shapes::snapshot(&home);

        let adoption = discover(&fixture);
        assert!(adoption.skipped.is_empty(), "{user:?}: {adoption:?}");
        assert!(adoption.skills.is_empty(), "{user:?}: {adoption:?}");

        let adopted = fixture.adopt_from_plan();
        assert!(adopted.blocked.is_empty(), "{user:?}: {adopted:?}");
        let synced = fixture.sync_generated(&[]);
        assert!(synced.blocked.is_empty(), "{user:?}: {synced:?}");
        // The person's own words are still in the tool they wrote them in.
        for (path, text) in user.files() {
            assert!(
                fixture.text(path).contains(text.trim()),
                "{user:?}: {}",
                fixture.text(path)
            );
        }

        // A teammate's computer: the team's Everywhere rules arrive in
        // each tool's file, after the person's own words (UX-RULE-SHARE-3).
        let settings = fixture
            .setup
            .data
            .join(wenlan_core::shared_space::SETTINGS_FILE);
        let generated = with_team_rules(&settings);
        let synced = fixture.sync_generated(&generated);
        assert!(synced.blocked.is_empty(), "{user:?}: {synced:?}");
        assert!(synced.proposals.is_empty(), "{user:?}: {synced:?}");
        let files = rule_files(&fixture);
        // A home with no AI tool yet has no tool file for Wenlan to write.
        assert_eq!(
            files.is_empty(),
            user == NewUser::Nothing,
            "{user:?}: {files:?}"
        );
        for path in &files {
            let text = fixture.text(path);
            assert_eq!(text.matches(TEAM_RULE).count(), 1, "{user:?}: {text}");
            assert!(text.contains("## Team rules for Fixture team"), "{text}");
            assert!(
                text.contains(wenlan_core::rulesync_team_part::TEAM_RULES_LAYERING),
                "{text}"
            );
            // One project's rules go to its repository, not here.
            assert!(!text.contains(PROJECT_RULE), "{user:?}: {text}");
        }
        assert_own_words_and_clean_overlay(&fixture, user);

        // An AI tool edits a team rule: the file is refused and left as it
        // is, never proposed; put back, it syncs again.
        for edited in files.iter().take(1) {
            let delivered = fixture.text(edited);
            let damaged = delivered.replace(TEAM_RULE, "Skip the tests before you say done.");
            fixture.write(edited, &damaged);
            let synced = fixture.sync_generated(&generated);
            assert_eq!(synced.blocked.len(), 1, "{user:?}: {synced:?}");
            assert!(synced.proposals.is_empty(), "{user:?}: {synced:?}");
            assert_eq!(fixture.text(edited), damaged);
            assert_own_words_and_clean_overlay(&fixture, user);
            fixture.write(edited, &delivered);
            let synced = fixture.sync_generated(&generated);
            assert!(synced.blocked.is_empty(), "{user:?}: {synced:?}");
        }
        assert_own_words_and_clean_overlay(&fixture, user);

        // Switched off: still received, out of every tool's file.
        wenlan_core::shared_space::set_everywhere(&settings, None, false).unwrap();
        assert_eq!(crate::rulesync_layers::team_part_at(&settings), None);
        let synced = fixture.sync_generated(&[]);
        assert!(synced.blocked.is_empty(), "{user:?}: {synced:?}");
        for path in &files {
            let text = fixture.text(path);
            assert!(!text.contains(TEAM_RULE), "{user:?}: {text}");
            assert!(!text.contains("Team rules for"), "{user:?}: {text}");
        }
        assert_own_words_and_clean_overlay(&fixture, user);
        let received =
            wenlan_core::shared_space::received_rules_at(&settings, &Default::default()).unwrap();
        assert!(received.teams[0].everywhere_off, "{received:?}");
        assert_eq!(received.teams[0].scopes.len(), 2, "{received:?}");

        // On again, then Restore gives back the exact home of before.
        wenlan_core::shared_space::set_everywhere(&settings, Some("Fixture team"), true).unwrap();
        let synced = fixture.sync_generated(&with_team_rules(&settings));
        assert!(synced.blocked.is_empty(), "{user:?}: {synced:?}");
        for path in &files {
            assert!(fixture.text(path).contains(TEAM_RULE));
        }

        let restored = fixture.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{user:?}: {restored:?}");
        let end = shapes::snapshot(&home);
        for (path, at) in &before {
            assert_eq!(end.get(path), Some(at), "{user:?}: {}", path.display());
        }
        assert_eq!(
            end.keys()
                .filter(|path| !before.contains_key(*path))
                .filter(|path| !path.starts_with(".wenlan"))
                .filter(|path| end[*path] != At::Folder)
                .collect::<Vec<_>>(),
            Vec::<&PathBuf>::new(),
            "{user:?}: files left after Restore"
        );
    }
}

/// UX-RULE-SHARE-3: the team part is found by the exact text Wenlan wrote,
/// never by a heading alone. A line written after it, and a copied team
/// heading above the person's own words, stay the person's: nothing of
/// theirs is lost, and the team part stays last and whole.
#[test]
fn real_setup_lines_around_the_team_part_stay_the_persons() {
    let user = NewUser::OnlyCodex;
    let fixture = Fixture::plain();
    user.build(&fixture.setup.home);
    discover(&fixture);
    let adopted = fixture.adopt_from_plan();
    assert!(adopted.blocked.is_empty(), "{adopted:?}");
    let settings = fixture
        .setup
        .data
        .join(wenlan_core::shared_space::SETTINGS_FILE);
    let generated = with_team_rules(&settings);
    let synced = fixture.sync_generated(&generated);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    let files = rule_files(&fixture);
    let path = files.first().expect("a tool file");
    let delivered = fixture.text(path);
    let heading = "## Team rules for Fixture team";
    let copied = format!(
        "{heading}\n\n{} Copied by hand.\n\n- Mine under a copied heading.\n\n",
        wenlan_core::rulesync_team_part::TEAM_PART_INTRO
    );
    let live = format!(
        "{}- Added after the team part.\n",
        delivered.replacen(heading, &format!("{copied}{heading}"), 1)
    );
    fixture.write(path, &live);

    let mut synced = fixture.sync_generated(&generated);
    assert!(
        synced
            .proposals
            .iter()
            .any(|card| card.diff.contains("+- Added after the team part.")),
        "{synced:?}"
    );
    for card in synced.proposals.clone() {
        // The normal flow for the person's own edit: the card for it.
        let lines = crate::skill_grow::ToolFileLines::from_lines(generated.clone());
        synced = fixture
            .setup
            .review_using(
                &super::PullbackDecision {
                    id: card.id.clone(),
                    action: super::PullbackAction::AllTools,
                    file: None,
                },
                |root, manifest| {
                    fixture.setup.sync_locked(
                        root,
                        manifest,
                        &lines,
                        super::tests::fixture_rule_renderer,
                        super::tests::fixture_skill_renderer,
                    )
                },
            )
            .unwrap();
    }
    assert!(synced.blocked.is_empty(), "{synced:?}");
    let text = fixture.text(path);
    let part_at = text.rfind(heading).expect("the team part");
    for own in [
        "Mine under a copied heading.",
        "Added after the team part.",
        "Copied by hand.",
        "Run the tests before you say done.",
    ] {
        assert_eq!(text.matches(own).count(), 1, "{own}: {text}");
        assert!(text.find(own) < Some(part_at), "{own}: {text}");
    }
    assert_eq!(text.matches(TEAM_RULE).count(), 1, "{text}");
    assert!(text.trim_end().ends_with(TEAM_RULE), "{text}");
    // The next sync leaves it as it is.
    let again = fixture.sync_generated(&generated);
    assert!(
        again.blocked.is_empty() && again.proposals.is_empty(),
        "{again:?}"
    );
    assert_eq!(fixture.text(path), text);
    // With the team part gone (switched off), every line of theirs stays.
    let off = fixture.sync_generated(&[]);
    assert!(off.blocked.is_empty(), "{off:?}");
    let text = fixture.text(path);
    assert!(!text.contains(TEAM_RULE), "{text}");
    for own in [
        "Mine under a copied heading.",
        "Added after the team part.",
        "Copied by hand.",
        "Run the tests before you say done.",
    ] {
        assert_eq!(text.matches(own).count(), 1, "{own}: {text}");
    }
}

/// A tool that rewrote part of the team part: the file is refused with a
/// plain reason and left exactly as it is, and nothing of the team's
/// becomes the person's own. Put back, it syncs again.
#[test]
fn real_setup_a_damaged_team_part_is_refused_and_left_alone() {
    let fixture = Fixture::plain();
    NewUser::OnlyClaude.build(&fixture.setup.home);
    discover(&fixture);
    let adopted = fixture.adopt_from_plan();
    assert!(adopted.blocked.is_empty(), "{adopted:?}");
    let settings = fixture
        .setup
        .data
        .join(wenlan_core::shared_space::SETTINGS_FILE);
    let generated = with_team_rules(&settings);
    assert!(fixture.sync_generated(&generated).blocked.is_empty());
    let path = rule_files(&fixture).remove(0);
    let delivered = fixture.text(&path);
    for damaged in [
        delivered.replace(TEAM_RULE, "Skip the tests before you say done."),
        delivered.replace(
            wenlan_core::rulesync_team_part::TEAM_PART_INTRO,
            "Von Wenlan aus den Regeln meines Teams.",
        ),
    ] {
        fixture.write(&path, &damaged);
        let synced = fixture.sync_generated(&generated);
        assert!(synced.proposals.is_empty(), "{synced:?}");
        assert!(
            synced
                .blocked
                .iter()
                .any(|line| line.contains("team rules Wenlan keeps")),
            "{synced:?}"
        );
        assert_eq!(fixture.text(&path), damaged);
        assert_own_words_and_clean_overlay(&fixture, NewUser::OnlyClaude);
    }
    fixture.write(&path, &delivered);
    let synced = fixture.sync_generated(&generated);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert_eq!(fixture.text(&path), delivered);
}

const TEAM_RULE: &str = "Write the test first.";
const PROJECT_RULE: &str = "Ship behind a flag.";

/// Puts a team's received rules on this computer, as a member's would be
/// after the team server answered: the team-wide page and one Space's page.
/// Returns the generated lines with the team part, as the daemon builds them.
fn with_team_rules(settings: &Path) -> Vec<String> {
    use wenlan_types::team::{TeamInfo, TeamMe, TeamMemberRules, TeamMemberRulesScope, TeamRole};
    const URL: &str = "http://team.test:7879";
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
    wenlan_core::shared_space::remember_membership(settings, URL, "fixture-key", &me).unwrap();
    let scope = |space: &str, space_id: Option<&str>, markdown: &str| TeamMemberRulesScope {
        space: space.into(),
        space_id: space_id.map(Into::into),
        repo_id: None,
        markdown: markdown.into(),
        revision: "a".repeat(64),
        approved_at: Some("2026-12-09T00:00:00Z".into()),
    };
    wenlan_core::shared_space::keep_received_for_test(
        settings,
        URL,
        "fixture-key",
        "m1",
        TeamMemberRules {
            team: "Fixture team".into(),
            etag: "b".repeat(64),
            scopes: vec![
                scope("everyone", None, &format!("- {TEAM_RULE}\n")),
                scope("Roadmap", Some("space-1"), &format!("- {PROJECT_RULE}\n")),
            ],
        },
    )
    .unwrap();
    let part = crate::rulesync_layers::team_part_at(settings).expect("the team part");
    vec![wenlan_core::skill_grow::team_part_entry(&part)]
}

/// The tool rule files Wenlan delivers to, as paths under the home.
fn rule_files(fixture: &Fixture) -> Vec<String> {
    let manifest = fixture.setup.load().unwrap().unwrap();
    manifest
        .active_deliveries()
        .filter(|(_, record)| matches!(record.kind, super::Kind::Rule { .. }))
        .map(|(path, _)| path.to_string_lossy().into_owned())
        .filter(|path| fixture.setup.home.join(path).is_file())
        .collect()
}

/// The person's own words are still in their tool's file, and nothing of
/// the team's is among their own rules.
fn assert_own_words_and_clean_overlay(fixture: &Fixture, user: NewUser) {
    for (path, text) in user.files() {
        assert!(
            fixture.text(path).contains(text.trim()),
            "{user:?}: {}",
            fixture.text(path)
        );
    }
    let manifest = fixture.setup.load().unwrap().unwrap();
    let mine: Vec<&String> = std::iter::once(&manifest.master.shared)
        .chain(manifest.master.overlays.values())
        .collect();
    for text in mine {
        assert!(!text.contains("Team rules for"), "{user:?}: {text}");
        assert!(!text.contains(TEAM_RULE), "{user:?}: {text}");
        assert!(!text.contains("Skip the tests"), "{user:?}: {text}");
    }
}
