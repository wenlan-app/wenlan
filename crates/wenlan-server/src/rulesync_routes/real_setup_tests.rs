// SPDX-License-Identifier: Apache-2.0

//! The skills journeys (bring in, send to the tools, edit, put back) on the
//! made-up long-used home of [`real_setup_home`], and on the three homes a
//! new user has. Each shape either works or is left exactly as it was.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wenlan_core::rulesync_adopt::Adoption;

use super::real_setup_home::{self as shapes, At, Entry, NewUser, Shapes};
use super::tests::{slashes, Fixture};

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
        .map(|(path, skip)| (slashes(path.to_string_lossy()), format!("{:?}", skip.code)))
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

/// UX-RULE-SHARE-9: a rule the team locked is taken out of the team's own
/// section and written in a section of its own, after it, in every tool's
/// file, once. It arrives quietly over a part delivered before (no review
/// ask), stays with the team's Everywhere rules off, a hand edit refuses
/// the file until it is put back, and Restore gives back the home of
/// before.
#[test]
fn real_setup_locked_team_rules_come_last_and_stay_on() {
    let locked_heading = "## Team rules for Fixture team (locked)";
    for user in NewUser::ALL {
        let fixture = Fixture::plain();
        let home = fixture.setup.home.clone();
        user.build(&home);
        let before = shapes::snapshot(&home);
        discover(&fixture);
        let adopted = fixture.adopt_from_plan();
        assert!(adopted.blocked.is_empty(), "{user:?}: {adopted:?}");
        let settings = fixture
            .setup
            .data
            .join(wenlan_core::shared_space::SETTINGS_FILE);
        // Delivered before the lock, then the lock arrives: rewritten as
        // Wenlan's own part, with nothing asked.
        let unlocked = with_team_page(
            &settings,
            &format!("## Tests\n- {TEAM_RULE}\n\n## Never push to main\n- {LOCKED_RULE}\n"),
            Vec::new(),
        );
        assert!(fixture.sync_generated(&unlocked).blocked.is_empty());
        let generated = with_locked_team_rules(&settings);
        let synced = fixture.sync_generated(&generated);
        assert!(synced.blocked.is_empty(), "{user:?}: {synced:?}");
        assert!(synced.proposals.is_empty(), "{user:?}: {synced:?}");
        let files = rule_files(&fixture);
        assert_eq!(files.is_empty(), user == NewUser::Nothing, "{user:?}");
        for path in &files {
            let text = fixture.text(path);
            assert_eq!(text.matches(TEAM_RULE).count(), 1, "{user:?}: {text}");
            assert_eq!(text.matches(LOCKED_RULE).count(), 1, "{user:?}: {text}");
            assert_eq!(text.matches(locked_heading).count(), 1, "{text}");
            let open = text
                .find("## Team rules for Fixture team\n")
                .expect("open section");
            let locked = text.find(locked_heading).unwrap();
            assert!(
                open < locked && locked < text.find(LOCKED_RULE).unwrap(),
                "{text}"
            );
            assert!(
                text.contains(&format!("{TEAM_RULE}\n\n{locked_heading}")),
                "{text}"
            );
            assert!(
                text.contains(wenlan_core::rulesync_team_part::TEAM_RULES_LOCKED_WIN),
                "{text}"
            );
            assert!(text.trim_end().ends_with(LOCKED_RULE), "{user:?}: {text}");
        }
        assert_own_words_and_clean_overlay(&fixture, user);

        // A hand edit to the locked rules: the file is refused and left as
        // it is, never offered; put back, it syncs again.
        for edited in files.iter().take(1) {
            let delivered = fixture.text(edited);
            let damaged = delivered.replace(LOCKED_RULE, "Push to main when sure.");
            fixture.write(edited, &damaged);
            let synced = fixture.sync_generated(&generated);
            assert!(
                synced
                    .blocked
                    .iter()
                    .any(|line| line.contains("locked ones included")),
                "{user:?}: {synced:?}"
            );
            assert!(synced.proposals.is_empty(), "{user:?}: {synced:?}");
            assert_eq!(fixture.text(edited), damaged);
            fixture.write(edited, &delivered);
            assert!(fixture.sync_generated(&generated).blocked.is_empty());
        }

        // Switched off: the team's other rules go, the locked one stays.
        wenlan_core::shared_space::set_everywhere(&settings, None, false).unwrap();
        let part = crate::rulesync_layers::team_part_at(&settings).expect("locked part");
        assert!(part.starts_with(locked_heading), "{part}");
        let synced = fixture.sync_generated(&[wenlan_core::skill_grow::team_part_entry(&part)]);
        assert!(synced.blocked.is_empty(), "{user:?}: {synced:?}");
        for path in &files {
            let text = fixture.text(path);
            assert!(!text.contains(TEAM_RULE), "{user:?}: {text}");
            assert!(!text.contains("## Team rules for Fixture team\n"), "{text}");
            assert_eq!(text.matches(LOCKED_RULE).count(), 1, "{user:?}: {text}");
        }
        assert_own_words_and_clean_overlay(&fixture, user);

        let restored = fixture.setup.restore().unwrap();
        assert!(restored.blocked.is_empty(), "{user:?}: {restored:?}");
        let end = shapes::snapshot(&home);
        for (path, at) in &before {
            assert_eq!(end.get(path), Some(at), "{user:?}: {}", path.display());
        }
    }
}

/// UX-RULE-SHARE-9: tool sync off takes the team's rules, the locked one too,
/// out of every tool's file, once, and nothing else in it changes. Tool sync
/// on writes them back with nothing asked.
#[test]
fn real_setup_tool_sync_off_takes_the_team_rules_out() {
    for user in NewUser::ALL {
        let fixture = Fixture::plain();
        user.build(&fixture.setup.home);
        discover(&fixture);
        let adopted = fixture.adopt_from_plan();
        assert!(adopted.blocked.is_empty(), "{user:?}: {adopted:?}");
        let settings = fixture
            .setup
            .data
            .join(wenlan_core::shared_space::SETTINGS_FILE);
        let without_team = fixture.sync_generated(&[]);
        assert!(without_team.blocked.is_empty(), "{without_team:?}");
        let files = rule_files(&fixture);
        let own: Vec<String> = files.iter().map(|path| fixture.text(path)).collect();
        let generated = with_locked_team_rules(&settings);
        assert!(fixture.sync_generated(&generated).blocked.is_empty());
        let delivered: Vec<String> = files.iter().map(|path| fixture.text(path)).collect();
        for text in &delivered {
            assert!(text.contains(LOCKED_RULE), "{user:?}: {text}");
        }

        let taken = fixture.setup.take_out_team_rules(&settings).unwrap();
        assert!(taken.blocked.is_empty(), "{user:?}: {taken:?}");
        assert_eq!(taken.written.len(), files.len(), "{user:?}: {taken:?}");
        for (path, own) in files.iter().zip(&own) {
            assert_eq!(fixture.text(path).trim_end(), own.trim_end(), "{user:?}");
        }
        let again = fixture.setup.take_out_team_rules(&settings).unwrap();
        assert!(
            again.written.is_empty() && again.blocked.is_empty(),
            "{user:?}: {again:?}"
        );

        let back = fixture.sync_generated(&generated);
        assert!(
            back.blocked.is_empty() && back.proposals.is_empty(),
            "{user:?}: {back:?}"
        );
        for (path, delivered) in files.iter().zip(&delivered) {
            assert_eq!(&fixture.text(path), delivered, "{user:?}");
        }
        assert_own_words_and_clean_overlay(&fixture, user);
    }
}

/// UX-RULE-SHARE-9: with tool sync off, a line the person added that Wenlan
/// has not seen yet stays in the file and is still offered as theirs once
/// tool sync is on, and a team part changed by hand is left as it is.
#[test]
fn real_setup_tool_sync_off_keeps_the_persons_edits() {
    let fixture = Fixture::plain();
    NewUser::OnlyClaude.build(&fixture.setup.home);
    discover(&fixture);
    assert!(fixture.adopt_from_plan().blocked.is_empty());
    let settings = fixture
        .setup
        .data
        .join(wenlan_core::shared_space::SETTINGS_FILE);
    let generated = with_locked_team_rules(&settings);
    assert!(fixture.sync_generated(&generated).blocked.is_empty());
    let path = rule_files(&fixture).remove(0);
    let delivered = fixture.text(&path);

    let changed = delivered.replace(LOCKED_RULE, "Push to main when sure.");
    fixture.write(&path, &changed);
    let left = fixture.setup.take_out_team_rules(&settings).unwrap();
    assert!(left.written.is_empty(), "{left:?}");
    assert!(
        left.blocked
            .iter()
            .any(|line| line.contains("changed by hand")),
        "{left:?}"
    );
    assert_eq!(fixture.text(&path), changed);

    let mine = "- Mine, not seen yet.";
    fixture.write(&path, &format!("{delivered}{mine}\n"));
    let taken = fixture.setup.take_out_team_rules(&settings).unwrap();
    assert!(taken.blocked.is_empty(), "{taken:?}");
    let text = fixture.text(&path);
    assert!(!text.contains("Team rules for"), "{text}");
    assert_eq!(text.matches(mine).count(), 1, "{text}");
    let back = fixture.sync_generated(&generated);
    assert!(
        back.proposals
            .iter()
            .any(|card| card.diff.contains(&format!("+{mine}"))),
        "{back:?}"
    );
    assert_eq!(fixture.text(&path).matches(mine).count(), 1);
}

/// A tool that keeps its own version ("Keep for this tool only") with a line
/// the person added at its end: the team part arriving, changing and going
/// (switched off) each applies cleanly, and the person's lines stay. The
/// team part is never part of the tool's own version.
#[test]
fn real_setup_a_tool_only_version_takes_team_part_changes() {
    for team_first in [false, true] {
        let fixture = Fixture::plain();
        NewUser::OnlyClaude.build(&fixture.setup.home);
        discover(&fixture);
        let adopted = fixture.adopt_from_plan();
        assert!(adopted.blocked.is_empty(), "{adopted:?}");
        let settings = fixture
            .setup
            .data
            .join(wenlan_core::shared_space::SETTINGS_FILE);
        let first = if team_first {
            with_team_rules(&settings)
        } else {
            Vec::new()
        };
        assert!(fixture.sync_generated(&first).blocked.is_empty());
        let path = rule_files(&fixture).remove(0);
        let mine = "- Mine at the very end.";
        fixture.write(&path, &format!("{}{mine}\n", fixture.text(&path)));
        let synced = fixture.sync_generated(&first);
        assert!(!synced.proposals.is_empty(), "{team_first}: {synced:?}");
        let synced = answer_cards(&fixture, synced, &first, super::PullbackAction::ToolOnly);
        assert!(synced.blocked.is_empty(), "{team_first}: {synced:?}");
        let changed = with_team_rules_saying(&settings, "Write the test first, always.");
        for (step, generated, rule) in [
            ("arrives", with_team_rules(&settings), Some(TEAM_RULE)),
            ("changes", changed, Some("Write the test first, always.")),
            ("goes", Vec::new(), None),
        ] {
            let synced = fixture.sync_generated(&generated);
            assert!(
                synced.blocked.is_empty() && synced.proposals.is_empty(),
                "{team_first} {step}: {synced:?}"
            );
            let text = fixture.text(&path);
            for (_, own) in NewUser::OnlyClaude.files() {
                assert_eq!(text.matches(own.trim()).count(), 1, "{step}: {text}");
            }
            assert_eq!(text.matches(mine).count(), 1, "{team_first} {step}: {text}");
            match rule {
                Some(rule) => {
                    assert!(
                        text.trim_end().ends_with(rule),
                        "{team_first} {step}: {text}"
                    );
                    assert_eq!(text.matches("## Team rules for").count(), 1, "{text}");
                    assert!(text.find(mine) < text.find("## Team rules for"), "{text}");
                }
                None => assert!(
                    !text.contains("Team rules for"),
                    "{team_first} {step}: {text}"
                ),
            }
            let manifest = fixture.setup.load().unwrap().unwrap();
            for local in manifest.master.overrides.values() {
                assert!(local.edited.contains(mine), "{step}: {local:?}");
            }
        }
    }
}

/// A tool file brought in that already holds team sections (synced from
/// another computer, or written by an older approval): every section that
/// is recognizably Wenlan's is dropped, so no team text becomes the
/// person's own, and the current team part is written once, last. A part
/// a tool changed refuses the file, and nothing is written.
#[test]
fn real_setup_a_brought_in_file_keeps_no_team_section_as_its_own() {
    use wenlan_core::rulesync_team_part::team_section;
    let own = "Answer in short sentences.\n";
    let stale = team_section("Fixture team", "2026-11-01", "- An older team rule.\n");
    for (case, brought_in) in [
        ("an older section", format!("{own}\n{stale}")),
        ("an older section and the current part", String::new()),
    ] {
        let fixture = Fixture::plain();
        let settings = fixture
            .setup
            .data
            .join(wenlan_core::shared_space::SETTINGS_FILE);
        let generated = with_team_rules(&settings);
        let current = crate::rulesync_layers::team_part_at(&settings).expect("the team part");
        let brought_in = if brought_in.is_empty() {
            format!("{own}\n{stale}\n{current}")
        } else {
            brought_in
        };
        NewUser::OnlyClaude.build(&fixture.setup.home);
        fixture.write(shapes::CLAUDE_RULES, &brought_in);
        discover(&fixture);
        let adopted = fixture.adopt_from_plan_with(&generated);
        assert!(adopted.blocked.is_empty(), "{case}: {adopted:?}");
        let synced = fixture.sync_generated(&generated);
        assert!(synced.blocked.is_empty(), "{case}: {synced:?}");
        let text = fixture.text(shapes::CLAUDE_RULES);
        assert!(!text.contains("An older team rule"), "{case}: {text}");
        assert!(!text.contains("2026-11-01"), "{case}: {text}");
        assert_eq!(text.matches(own.trim()).count(), 1, "{case}: {text}");
        assert_eq!(
            text.matches("## Team rules for").count(),
            1,
            "{case}: {text}"
        );
        assert!(text.trim_end().ends_with(TEAM_RULE), "{case}: {text}");
        assert_own_words_and_clean_overlay(&fixture, NewUser::OnlyClaude);
        let manifest = fixture.setup.load().unwrap().unwrap();
        for text in manifest.master.overlays.values() {
            assert!(!text.contains("An older team rule"), "{case}: {text}");
        }
    }

    // A tool translated the team part's first words: nothing is brought in.
    let fixture = Fixture::plain();
    let settings = fixture
        .setup
        .data
        .join(wenlan_core::shared_space::SETTINGS_FILE);
    let generated = with_team_rules(&settings);
    let current = crate::rulesync_layers::team_part_at(&settings).expect("the team part");
    let damaged = format!("{own}\n{current}").replace(
        wenlan_core::rulesync_team_part::TEAM_PART_INTRO,
        "Von Wenlan aus den Regeln meines Teams.",
    );
    NewUser::OnlyClaude.build(&fixture.setup.home);
    fixture.write(shapes::CLAUDE_RULES, &damaged);
    discover(&fixture);
    let lines = crate::skill_grow::ToolFileLines::from_lines(generated);
    let refused = {
        let _lock = fixture.setup.lock().unwrap();
        let existing = fixture.setup.adoptable_manifest().unwrap();
        let adoption = fixture
            .setup
            .discover_for_adoption(existing.as_ref())
            .unwrap();
        let master = wenlan_core::rulesync_personal::PersonalMaster::new(&adoption);
        let root = fixture.setup.home_files().unwrap();
        fixture
            .setup
            .apply_adoption(&root, adoption, master, BTreeMap::new(), &lines, None)
            .expect_err("a changed team part is refused")
    };
    assert!(
        refused.to_string().contains("team rules Wenlan keeps"),
        "{refused:#}"
    );
    assert!(
        refused.to_string().contains(".claude/CLAUDE.md"),
        "{refused:#}"
    );
    assert_eq!(fixture.text(shapes::CLAUDE_RULES), damaged);
    assert!(fixture
        .setup
        .load()
        .unwrap()
        .is_none_or(|manifest| !manifest.adopted));
}

/// Answers every card in `synced` with `action`, syncing with `generated`.
fn answer_cards(
    fixture: &Fixture,
    mut synced: super::RulesSyncReport,
    generated: &[String],
    action: super::PullbackAction,
) -> super::RulesSyncReport {
    for card in synced.proposals.clone() {
        let lines = crate::skill_grow::ToolFileLines::from_lines(generated.to_vec());
        synced = fixture
            .setup
            .review_using(
                &super::PullbackDecision {
                    id: card.id.clone(),
                    action,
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
    synced
}

const TEAM_RULE: &str = "Write the test first.";
const PROJECT_RULE: &str = "Ship behind a flag.";

/// Puts a team's received rules on this computer, as a member's would be
/// after the team server answered: the team-wide page and one Space's page.
/// Returns the generated lines with the team part, as the daemon builds them.
fn with_team_rules(settings: &Path) -> Vec<String> {
    with_team_rules_saying(settings, TEAM_RULE)
}

/// [`with_team_rules`] with `rule` as the team-wide page's one rule.
fn with_team_rules_saying(settings: &Path, rule: &str) -> Vec<String> {
    with_team_page(settings, &format!("- {rule}\n"), Vec::new())
}

const LOCKED_RULE: &str = "Open a pull request; never push to main.";

/// [`with_team_rules`] with a team-wide page of two rule groups, the second
/// one locked for safety by Amy (UX-RULE-SHARE-9).
pub(crate) fn with_locked_team_rules(settings: &Path) -> Vec<String> {
    with_team_page(
        settings,
        &format!("## Tests\n- {TEAM_RULE}\n\n## Never push to main\n- {LOCKED_RULE}\n"),
        vec![wenlan_types::team::TeamRuleLock {
            heading: "Never push to main".into(),
            reason: wenlan_types::team::TeamLockReason::Safety,
            by: Some("Amy".into()),
            at: "2026-12-11T09:00:00Z".into(),
        }],
    )
}

/// The received team-wide page `everyone`, with `locked` on it, and one
/// Space's page.
fn with_team_page(
    settings: &Path,
    everyone: &str,
    locked: Vec<wenlan_types::team::TeamRuleLock>,
) -> Vec<String> {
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
        admin: false,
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
        locked: Vec::new(),
    };
    wenlan_core::shared_space::keep_received_for_test(
        settings,
        URL,
        "fixture-key",
        "m1",
        TeamMemberRules {
            skill_offers: Vec::new(),
            team: "Fixture team".into(),
            etag: "b".repeat(64),
            scopes: vec![
                TeamMemberRulesScope {
                    locked,
                    ..scope("everyone", None, everyone)
                },
                scope("Roadmap", Some("space-1"), &format!("- {PROJECT_RULE}\n")),
            ],
            offers: Vec::new(),
            skill_scopes: Vec::new(),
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
