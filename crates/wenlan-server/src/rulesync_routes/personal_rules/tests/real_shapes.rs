// SPDX-License-Identifier: Apache-2.0

//! A fake home made of the shapes the walks on real setups found, as small
//! made-up files, and the whole journey run on each: bring in, sync, keep the
//! tool's own version, a shared change, use the shared rules again, restore.

use super::super::super::tests::{pullback_file, review_file, CLAUDE, CODEX, SHARED_RULES};
use super::*;
use wenlan_types::rulesync::PullbackAction;

/// A shared line the person adds after the tool kept its own version.
const SHARED_LATER: &str = "Shared later.";

/// One shape of a real setup, as the journey meets it.
struct Shape {
    /// Claude's rule file before the setup is brought in.
    claude: &'static str,
    /// Other files in the home before the setup is brought in.
    files: &'static [(&'static str, &'static str)],
    /// Claude's rule file is a link to this file, which holds `claude`.
    linked_from: Option<&'static str>,
    /// The page rules Wenlan writes before the tool keeps its own version.
    page_rules: &'static [&'static str],
    /// Claude's own version, made from the file as Wenlan wrote it.
    keep: fn(&str) -> String,
    /// The page rules when the tool uses the shared rules again.
    page_rules_again: &'static [&'static str],
    /// The person's lines right after the setup is brought in, each with
    /// how often it is in Claude's file.
    first: &'static [(&'static str, usize)],
    /// The person's lines once Claude keeps its own version.
    own: &'static [(&'static str, usize)],
}

fn lines(rules: &[&str]) -> Vec<String> {
    rules.iter().map(|rule| (*rule).to_owned()).collect()
}

fn count(text: &str, line: &str) -> usize {
    text.lines().filter(|current| *current == line).count()
}

/// The home of `shape`, brought in and synced with its page rules.
fn real_shape_home(shape: &Shape) -> Fixture {
    real_shape_home_with(shape, |_| {})
}

/// The same, with Codex's rule file made by `codex` in the home first.
fn real_shape_home_with(shape: &Shape, codex: fn(&Path)) -> Fixture {
    let fixture = Fixture::new();
    let home = &fixture.setup.home;
    codex(home);
    for (path, text) in shape.files {
        let path = home.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    match shape.linked_from {
        Some(target) => {
            let target = home.join(target);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(&target, shape.claude).unwrap();
            std::fs::remove_file(home.join(CLAUDE)).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, home.join(CLAUDE)).unwrap();
            #[cfg(not(unix))]
            panic!("a linked rule file is a unix shape");
        }
        None => fixture.write(CLAUDE, shape.claude),
    }
    fixture.adopt_from_plan_with(&lines(shape.page_rules));
    let synced = fixture.sync_generated(&lines(shape.page_rules));
    assert!(synced.blocked.is_empty(), "{synced:?}");
    fixture
}

/// Every line Wenlan or the person put in Claude's file is there as often
/// as it should be, and no blank lines pile up.
fn assert_each_line_once(
    own: &[(&str, usize)],
    page_rules: &[&str],
    text: &str,
    step: &str,
    blank_lines_allowed: usize,
) {
    for (line, times) in own {
        assert_eq!(count(text, line), *times, "{step}: {line:?} in\n{text}");
    }
    let typed = |line: &str| {
        own.iter()
            .filter(|(own, _)| *own == line)
            .map(|(_, times)| times)
            .sum::<usize>()
    };
    for line in ["# Shared", "One rule.", "Second rule."] {
        assert_eq!(
            count(text, line),
            1 + typed(line),
            "{step}: {line:?} in\n{text}"
        );
    }
    if !page_rules.is_empty() {
        assert_eq!(count(text, "## My rules"), 1, "{step}: in\n{text}");
    }
    for rule in page_rules {
        let line = format!("- {rule}");
        assert_eq!(
            count(text, &line),
            1 + typed(&line),
            "{step}: {line:?} in\n{text}"
        );
    }
    assert!(
        longest_blank_run(text) <= blank_lines_allowed,
        "{step}: blank lines in {text:?}"
    );
}

/// The lines of a file only Claude loads never reach Codex's rule file.
fn assert_only_claude_loads(shape: &Shape, fixture: &Fixture, step: &str) {
    let codex = std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap_or_default();
    for (_, text) in shape.files {
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            assert_eq!(
                count(&codex, line),
                0,
                "{step}: {line:?} in Codex:\n{codex}"
            );
        }
    }
}

/// The most blank lines in a row in `text`.
fn longest_blank_run(text: &str) -> usize {
    let (mut longest, mut run) = (0, 0);
    for line in text.lines() {
        run = if line.trim().is_empty() { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

/// Runs the whole journey on `shape`.
fn run_journey(shape: &Shape) {
    run_journey_with(shape, |_| {});
}

fn run_journey_with(shape: &Shape, codex: fn(&Path)) {
    let fixture = real_shape_home_with(shape, codex);
    let delivered = fixture.text(CLAUDE);
    assert_each_line_once(shape.first, shape.page_rules, &delivered, "brought in", 1);
    assert_only_claude_loads(shape, &fixture, "brought in");
    let synced = fixture.sync_generated(&lines(shape.page_rules));
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert_eq!(
        fixture.text(CLAUDE),
        delivered,
        "the sync after bringing in"
    );

    // The person keeps Claude's own version.
    let own = (shape.keep)(&delivered);
    fixture.write(CLAUDE, &own);
    let card = pullback_file(&fixture.sync_generated(&lines(shape.page_rules)), CLAUDE);
    let kept = review_file(&fixture, &card, PullbackAction::ToolOnly, None).unwrap();
    assert!(kept.blocked.is_empty(), "{kept:?}");
    assert_eq!(fixture.text(CLAUDE), own, "keeping writes nothing");
    assert!(fixture
        .setup
        .load()
        .unwrap()
        .unwrap()
        .master
        .kept_own_rule_files
        .contains(CLAUDE_RULES));

    // A shared change reaches the others and leaves the kept file.
    let plan = add_shared_line(&fixture, SHARED_LATER);
    apply(&fixture, &plan).unwrap();
    assert_eq!(fixture.text(CLAUDE), own, "a kept file is never written");

    // Using the shared rules again: the preview is the whole change.
    let again = crate::skill_grow::tfl(&lines(shape.page_rules_again));
    let before = fixture.text(CLAUDE);
    let before_bytes = std::fs::read(fixture.setup.home.join(CLAUDE)).unwrap();
    let plan = fixture
        .setup
        .preview_adoption_of(
            Some((CLAUDE_RULES, &again)),
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    let change = plan
        .files
        .iter()
        .find(|file| file.path == CLAUDE)
        .unwrap_or_else(|| panic!("{plan:?}"))
        .clone();
    let used = fixture
        .setup
        .adopt_of(
            Some((CLAUDE_RULES, &again)),
            &plan.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    assert!(used.blocked.is_empty(), "{used:?}");
    let written = fixture.text(CLAUDE);
    let (_, _, diff) =
        wenlan_core::rulesync_personal::describe_change(&change.path, &before, &written);
    assert_eq!(change.diff, diff, "the preview is the whole change");
    // Blank lines the person typed stay; Wenlan adds no longer run.
    assert_each_line_once(
        shape.own,
        shape.page_rules_again,
        &written,
        "used again",
        longest_blank_run(&before).max(1),
    );
    assert_eq!(count(&written, SHARED_LATER), 1, "{written}");
    assert_only_claude_loads(shape, &fixture, "used again");

    // The next round changes nothing more.
    let synced = fixture.sync_generated(&lines(shape.page_rules_again));
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert_eq!(fixture.text(CLAUDE), written, "the next sync");

    // Restore gives back the file from right before, once.
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(
        std::fs::read(fixture.setup.home.join(CLAUDE)).unwrap(),
        before_bytes,
        "{}",
        restored.message
    );
    assert!(!fixture.setup.load().unwrap().unwrap().adopted);
    for (path, text) in shape.files {
        assert_eq!(fixture.text(path), *text, "{path} is never written");
    }
}

/// Claude's file as kept: a shared rule dropped and `own` typed after
/// `after`.
fn kept_with(delivered: &str, after: &str, own: &str) -> String {
    assert!(delivered.contains(after), "{delivered}");
    delivered
        .replace("Second rule.\n", "")
        .replacen(after, &format!("{after}{own}"), 1)
}

#[test]
fn real_shapes_a_kept_file_with_the_part_wenlan_wrote_and_a_line_under_it() {
    run_journey(&Shape {
        claude: "@~/.agents/AGENTS.md\nClaude only.\n",
        files: &[],
        linked_from: None,
        page_rules: &["Page rule."],
        keep: |delivered| kept_with(delivered, "- Page rule.\n", "- Mine under my rules.\n"),
        page_rules_again: &["Page rule."],
        first: &[("Claude only.", 1)],
        own: &[("Claude only.", 1), ("- Mine under my rules.", 1)],
    });
}

#[test]
fn real_shapes_a_kept_file_with_a_spacing_edit_and_runs_of_blank_lines() {
    run_journey(&Shape {
        claude: "@~/.agents/AGENTS.md\nClaude only.\n",
        files: &[],
        linked_from: None,
        page_rules: &["Page rule."],
        keep: |delivered| {
            kept_with(delivered, "Claude only.\n", "\n\n\nMine.\n\n\n")
                .replace("One rule.", "One   rule.")
        },
        page_rules_again: &["Page rule."],
        first: &[("Claude only.", 1)],
        own: &[("Claude only.", 1), ("Mine.", 1), ("One   rule.", 0)],
    });
}

#[test]
fn real_shapes_page_rules_changed_since_the_file_was_kept() {
    run_journey(&Shape {
        claude: "@~/.agents/AGENTS.md\nClaude only.\n",
        files: &[],
        linked_from: None,
        page_rules: &["Page rule.", "Old page rule."],
        keep: |delivered| kept_with(delivered, "Claude only.\n", "Mine.\n"),
        page_rules_again: &["Page rule.", "New page rule."],
        first: &[("Claude only.", 1)],
        // The old page rule was Wenlan's when the file was kept: it goes
        // with the rest of that part, not into the person's lines.
        own: &[("Claude only.", 1), ("Mine.", 1), ("- Old page rule.", 0)],
    });
    // No page rule survives: what Wenlan wrote into the file when it was
    // kept still marks its part.
    run_journey(&Shape {
        claude: "@~/.agents/AGENTS.md\nClaude only.\n",
        files: &[],
        linked_from: None,
        page_rules: &["A.", "B."],
        keep: |delivered| kept_with(delivered, "Claude only.\n", "Mine.\n"),
        page_rules_again: &["C.", "D."],
        first: &[("Claude only.", 1)],
        own: &[("Claude only.", 1), ("Mine.", 1), ("- A.", 0), ("- B.", 0)],
    });
}

#[cfg(unix)]
#[test]
fn real_shapes_a_rule_file_whose_original_was_a_link() {
    run_journey(&Shape {
        claude: "@~/.agents/AGENTS.md\nNotes only.\n",
        files: &[],
        linked_from: Some("notes/claude.md"),
        page_rules: &["Page rule."],
        keep: |delivered| kept_with(delivered, "- Page rule.\n", "- Mine.\n"),
        page_rules_again: &["Page rule."],
        first: &[("Notes only.", 1)],
        own: &[("Notes only.", 1), ("- Mine.", 1)],
    });
}

#[test]
fn real_shapes_first_import_of_a_file_holding_my_rules_wenlan_did_not_deliver() {
    run_journey(&Shape {
        claude: "@~/.agents/AGENTS.md\nClaude only.\n\n## My rules\n\n- Page rule.\n- Mine under my rules.\n",
        files: &[],
        linked_from: None,
        page_rules: &["Page rule."],
        keep: |delivered| delivered.replace("Second rule.\n", ""),
        page_rules_again: &["Page rule."],
        first: &[("Claude only.", 1), ("- Mine under my rules.", 1)],
        own: &[("Claude only.", 1), ("- Mine under my rules.", 1)],
    });
}

#[test]
fn real_shapes_first_import_of_a_file_holding_the_older_how_i_work_part() {
    run_journey(&Shape {
        claude: "@~/.agents/AGENTS.md\nClaude only.\n\n## How I work\n\n- Page rule.\n- Mine under it.\n",
        files: &[],
        linked_from: None,
        page_rules: &["Page rule."],
        keep: |delivered| delivered.replace("Second rule.\n", ""),
        page_rules_again: &["Page rule."],
        first: &[("Claude only.", 1), ("- Mine under it.", 1), ("## How I work", 0)],
        own: &[("Claude only.", 1), ("- Mine under it.", 1), ("## How I work", 0)],
    });
}

/// Claude's command and skill in a fake home, brought in.
fn command_and_skill_home() -> Fixture {
    let fixture = Fixture::new();
    let home = &fixture.setup.home;
    std::fs::create_dir_all(home.join(".claude/commands")).unwrap();
    std::fs::create_dir_all(home.join(".claude/skills/notes")).unwrap();
    fixture.write(COMMAND, "Review the changes.\n");
    fixture.write(
        SKILL,
        "---\nname: notes\ndescription: Notes\n---\nTake notes.\n",
    );
    fixture.adopt_from_plan();
    assert!(fixture.sync_generated(&[]).blocked.is_empty());
    fixture
}

const COMMAND: &str = ".claude/commands/check.md";
const SKILL: &str = ".claude/skills/notes/SKILL.md";

/// Answers every waiting change the way restore's refusal says: sync
/// raises it and review keeps the tool's version.
fn answer_waiting_changes(fixture: &Fixture) {
    let synced = fixture.sync_generated(&[]);
    for card in &synced.proposals {
        review_file(fixture, card, PullbackAction::ToolOnly, None).unwrap();
    }
    if synced
        .blocked
        .iter()
        .any(|block| block.contains("Skill changes"))
    {
        crate::rulesync_registry::accept_only_tool_proposal(
            &fixture.setup,
            Some(wenlan_types::rulesync_skill::SavedSkillScope::Tool {
                tool: wenlan_types::rulesync_skill::SavedSkillTool::ClaudeCode,
            }),
            fixture_skill_renderer,
        )
        .unwrap();
    }
}

/// Restore goes through once the refusal's steps are followed, and a
/// second restore writes nothing.
fn assert_restore_finishes(fixture: &Fixture, refused: &RulesSyncReport) {
    for block in &refused.blocked {
        assert!(block.ends_with("then run restore again."), "{block}");
    }
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert!(!fixture.setup.load().unwrap().unwrap().adopted);
    let again = fixture.setup.restore().unwrap();
    assert!(
        again.blocked.is_empty() && again.written.is_empty(),
        "{again:?}"
    );
    assert_eq!(fixture.text(COMMAND), "Review the changes.\n");
    assert_eq!(
        fixture.text(SKILL),
        "---\nname: notes\ndescription: Notes\n---\nTake notes.\n"
    );
}

#[test]
fn real_shapes_command_edited_with_a_card_waiting_and_skill_edited_with_none() {
    let fixture = command_and_skill_home();
    fixture.write(COMMAND, "Review the changes twice.\n");
    let synced = fixture.sync_generated(&[]);
    pullback_file(&synced, COMMAND);
    fixture.write(
        SKILL,
        "---\nname: notes\ndescription: Notes\n---\nTake short notes.\n",
    );

    let refused = fixture.setup.restore().unwrap();
    for path in [COMMAND, ".claude/skills/notes"] {
        assert!(
            refused.blocked.iter().any(|block| block.starts_with(path)),
            "{refused:?}"
        );
    }
    answer_waiting_changes(&fixture);
    assert_restore_finishes(&fixture, &refused);
}

#[test]
fn real_shapes_off_with_its_backup_kept_and_an_edited_command() {
    let fixture = command_and_skill_home();
    fixture.write(COMMAND, "Review the changes twice.\n");
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    manifest.adopted = false;
    fixture.setup.save(&manifest).unwrap();

    let refused = fixture.setup.restore().unwrap();
    assert!(
        refused.message.contains("Wenlan turned it back on"),
        "{refused:?}"
    );
    assert!(fixture.setup.load().unwrap().unwrap().adopted);
    answer_waiting_changes(&fixture);
    assert_restore_finishes(&fixture, &refused);
}

#[cfg(unix)]
#[test]
fn real_shapes_a_linked_skill_folder_with_files_the_person_added() {
    let fixture = Fixture::new();
    let home = &fixture.setup.home;
    let source = home.join(".agents/skills/notes");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(
        source.join("SKILL.md"),
        "---\nname: notes\ndescription: Notes\n---\nTake notes.\n",
    )
    .unwrap();
    let folder = home.join(".claude/skills/notes");
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("../../.agents/skills/notes", &folder).unwrap();
    fixture.adopt_from_plan();
    std::fs::create_dir_all(folder.join("deep")).unwrap();
    std::fs::write(folder.join("mine.md"), "Mine.\n").unwrap();
    std::fs::write(folder.join("deep/mine.md"), "Deep mine.\n").unwrap();

    // Each refusal names what to move; doing that lets restore finish.
    let moved = home.join("moved");
    std::fs::create_dir_all(&moved).unwrap();
    let mut steps = 0;
    let restored = loop {
        let restored = fixture.setup.restore().unwrap();
        if restored.blocked.is_empty() {
            break restored;
        }
        steps += 1;
        assert!(steps <= 2, "restore keeps refusing: {restored:?}");
        let block = &restored.blocked[0];
        let named = block
            .split("Move ")
            .nth(1)
            .and_then(|rest| rest.split(" out of ").next())
            .unwrap_or_else(|| panic!("{restored:?}"));
        let from = home.join(named);
        std::fs::rename(&from, moved.join(from.file_name().unwrap())).unwrap();
    };
    assert!(restored.blocked.is_empty());
    assert_eq!(
        std::fs::read_link(&folder).unwrap(),
        std::path::Path::new("../../.agents/skills/notes")
    );
    // Nothing the person added is gone.
    let find = |name: &str, text: &str| {
        [folder.join(name), moved.join(name)]
            .iter()
            .any(|path| std::fs::read_to_string(path).ok().as_deref() == Some(text))
    };
    assert!(find("mine.md", "Mine.\n"), "mine.md");
    assert!(find("deep/mine.md", "Deep mine.\n"), "deep/mine.md");
}

/// Claude loads the shared rules and a file of the person's own by `@`.
const AT_SHAPE: Shape = Shape {
    claude: "@~/.agents/AGENTS.md\n@~/notes/extra.md\nClaude only.\n",
    files: &[("notes/extra.md", "Extra one.\nExtra two.\n")],
    linked_from: None,
    page_rules: &["Page rule."],
    keep: |delivered| kept_with(delivered, "Claude only.\n", "Mine.\n"),
    page_rules_again: &["Page rule."],
    first: &[
        ("Claude only.", 1),
        ("Extra one.", 1),
        ("Extra two.", 1),
        ("@~/notes/extra.md", 0),
    ],
    own: &[
        ("Claude only.", 1),
        ("Mine.", 1),
        ("Extra one.", 1),
        ("Extra two.", 1),
    ],
};

#[test]
fn real_shapes_an_at_line_that_loads_a_file_with_lines_of_its_own() {
    run_journey(&AT_SHAPE);
}

/// The same, with Codex's rule file a link to the shared rules.
#[cfg(unix)]
#[test]
fn real_shapes_an_at_line_with_codex_linked_to_the_shared_rules() {
    run_journey_with(&AT_SHAPE, |home| {
        std::fs::remove_file(home.join(CODEX)).unwrap();
        std::os::unix::fs::symlink(home.join(SHARED_RULES), home.join(CODEX)).unwrap();
    });
}

/// The same, with Codex's rule file generated from the shared rules.
#[test]
fn real_shapes_an_at_line_with_codex_generated_from_the_shared_rules() {
    run_journey_with(&AT_SHAPE, |home| {
        let shared = std::fs::read_to_string(home.join(SHARED_RULES)).unwrap();
        std::fs::write(
            home.join(CODEX),
            format!("<!-- Generated from ~/{SHARED_RULES} -->\n{shared}"),
        )
        .unwrap();
    });
}

#[test]
fn real_shapes_own_sections_under_wenlans_headings_stay_with_no_card() {
    for claude in [
        "@~/.agents/AGENTS.md\nClaude only.\n\n## How I work\n\n- I pair on Fridays.\n",
        "@~/.agents/AGENTS.md\nClaude only.\n\n## My rules\n\n- I pair on Fridays.\n",
    ] {
        let fixture = real_shape_home(&Shape {
            claude,
            files: &[],
            linked_from: None,
            page_rules: &["Page rule."],
            keep: |delivered| delivered.to_owned(),
            page_rules_again: &[],
            first: &[],
            own: &[],
        });
        let delivered = fixture.text(CLAUDE);
        assert_eq!(count(&delivered, "- I pair on Fridays."), 1, "{delivered}");
        let heading = claude.lines().find(|line| line.starts_with("## ")).unwrap();
        // The person's heading stays over their line; "My rules" is also
        // Wenlan's heading over the page rules, so it is there twice.
        let times = if heading == "## My rules" { 2 } else { 1 };
        assert_eq!(count(&delivered, heading), times, "{delivered}");
        assert!(
            delivered.contains(&format!("{heading}\n\n- I pair on Fridays.\n")),
            "{delivered}"
        );
        for _ in 0..2 {
            let synced = fixture.sync_generated(&lines(&["Page rule."]));
            assert!(
                synced.blocked.is_empty() && synced.proposals.is_empty(),
                "{synced:?}"
            );
            assert_eq!(fixture.text(CLAUDE), delivered, "a sync");
        }
    }
}

/// Own lines written under "My rules" (or "How I work") before any page rule
/// existed stay the person's when a page later yields one of them: an
/// ordinary sync never takes them out of the own lines.
#[test]
fn real_shapes_a_page_rule_that_matches_a_hand_written_line_leaves_it_the_persons() {
    for (heading, claude) in [
        (
            "## My rules",
            "@~/.agents/AGENTS.md\nClaude only.\n\n## My rules\n\n- Use tabs.\n- Never force-push.\n",
        ),
        (
            "## How I work",
            "@~/.agents/AGENTS.md\nClaude only.\n\n## How I work\n\n- Use tabs.\n- Never force-push.\n",
        ),
    ] {
        let fixture = real_shape_home(&Shape {
            claude,
            files: &[],
            linked_from: None,
            page_rules: &[],
            keep: |delivered| delivered.to_owned(),
            page_rules_again: &[],
            first: &[],
            own: &[],
        });
        let overlay = || {
            fixture.setup.load().unwrap().unwrap().master.overlays[CLAUDE_RULES].clone()
        };
        let before = overlay();
        assert!(before.contains("- Use tabs.\n- Never force-push.\n"), "{before}");
        for _ in 0..2 {
            let synced = fixture.sync_generated(&lines(&["Use tabs."]));
            assert!(synced.blocked.is_empty(), "{synced:?}");
            assert_eq!(overlay(), before, "a sync leaves the own lines");
        }
        let text = fixture.text(CLAUDE);
        assert!(
            text.contains(&format!("{heading}\n\n- Use tabs.\n- Never force-push.\n")),
            "the line stays where the person put it: {text}"
        );
    }
}

/// Claude's file as Wenlan writes it for `claude` and `page_rules`.
fn rendered(claude: &'static str, page_rules: &'static [&'static str]) -> &'static str {
    let fixture = real_shape_home(&Shape {
        claude,
        files: &[],
        linked_from: None,
        page_rules,
        keep: |delivered| delivered.to_owned(),
        page_rules_again: &[],
        first: &[],
        own: &[],
    });
    Box::leak(fixture.text(CLAUDE).into_boxed_str())
}

/// Claude's delivery record: its base, where the person's lines end, and
/// how many lines it knows the layer of.
fn claude_record(fixture: &Fixture) -> (String, usize, usize) {
    let manifest = fixture.setup.load().unwrap().unwrap();
    manifest
        .delivered
        .values()
        .find_map(|delivery| match &delivery.kind {
            Kind::Rule {
                target,
                base,
                authored_ends: Some([_, end]),
                line_layers,
                ..
            } if target == CLAUDE_RULES => Some((base.clone(), *end, line_layers.len())),
            _ => None,
        })
        .expect("Claude's rule file is delivered")
}

fn claude_overlay(fixture: &Fixture) -> String {
    fixture.setup.load().unwrap().unwrap().master.overlays[CLAUDE_RULES].clone()
}

/// Codex's rule file is a link to the shared rules.
#[cfg(unix)]
fn codex_linked_to_the_shared_rules(home: &Path) {
    std::fs::remove_file(home.join(CODEX)).unwrap();
    std::os::unix::fs::symlink(home.join(SHARED_RULES), home.join(CODEX)).unwrap();
}

/// A file that already reads as Wenlan writes it (synced from another
/// computer, or brought in again): bringing it in takes Wenlan's part out of
/// the person's lines at once, so keeping it and using the shared rules
/// again never makes that part the person's.
#[cfg(unix)]
#[test]
fn real_shapes_bringing_in_a_file_already_as_wenlan_writes_it() {
    bring_in_a_file_already_as_wenlan_writes_it(codex_linked_to_the_shared_rules);
}

/// The same, with Codex's rule file generated from the shared rules, as on
/// every platform. Beside a Codex file that only copies the shared rules
/// with lines of its own, the shared rules inline in Claude's file are not
/// found as shared at all (all of it is Claude's own lines), so that shape
/// has nothing to settle.
#[test]
fn real_shapes_bringing_in_a_file_already_as_wenlan_writes_it_beside_a_generated_codex_file() {
    bring_in_a_file_already_as_wenlan_writes_it(|home| {
        let shared = std::fs::read_to_string(home.join(SHARED_RULES)).unwrap();
        std::fs::write(
            home.join(CODEX),
            format!("<!-- Generated from ~/{SHARED_RULES} -->\n{shared}"),
        )
        .unwrap();
    });
}

fn bring_in_a_file_already_as_wenlan_writes_it(codex: fn(&Path)) {
    let claude = rendered("@~/.agents/AGENTS.md\nMine.\n", &["Page rule."]);
    assert!(
        claude.ends_with("Mine.\n\n## My rules\n\n- Page rule.\n"),
        "{claude}"
    );
    let shape = Shape {
        claude,
        files: &[],
        linked_from: None,
        page_rules: &["Page rule."],
        keep: |delivered| delivered.replace("Second rule.\n", ""),
        page_rules_again: &["Other rule."],
        first: &[("Mine.", 1)],
        own: &[("Mine.", 1), ("- Page rule.", 0)],
    };
    let fixture = real_shape_home_with(&shape, codex);
    assert_eq!(fixture.text(CLAUDE), claude, "nothing to write");
    assert_eq!(claude_overlay(&fixture), "Mine.\n");
    let (base, end, _) = claude_record(&fixture);
    assert!(!base[..end].contains("Page rule."), "{base:?} {end}");
    run_journey_with(&shape, codex);
}

/// A setup brought in with Codex only, synced with `page_rules`; Claude
/// Code is added to it later.
fn codex_first(page_rules: &[&str]) -> Fixture {
    let fixture = Fixture::plain();
    for dir in [".agents", ".codex"] {
        std::fs::create_dir(fixture.setup.home.join(dir)).unwrap();
    }
    let shared = "# Shared\n\nOne rule.\nSecond rule.\n";
    fixture.write(SHARED_RULES, shared);
    fixture.write(CODEX, &format!("{shared}Codex only.\n"));
    fixture.adopt_from_plan_with(&lines(page_rules));
    fixture.sync_generated(&lines(page_rules));
    std::fs::create_dir(fixture.setup.home.join(".claude")).unwrap();
    fixture
}

/// The history version a bring-in records holds the person's lines without
/// Wenlan's part: restoring it, after the person changed their lines, writes
/// each line once.
#[test]
fn real_shapes_restoring_the_version_a_bring_in_recorded() {
    let page_rules = lines(&["Page rule."]);
    let claude = rendered("@~/.agents/AGENTS.md\nMine.\n", &["Page rule."]);
    let fixture = codex_first(&["Page rule."]);
    fixture.write(CLAUDE, claude);
    let added = fixture.adopt_from_plan_with(&page_rules);
    assert!(added.written.iter().any(|path| path == CLAUDE), "{added:?}");
    fixture.sync_generated(&page_rules);
    let manifest = fixture.setup.load().unwrap().unwrap();
    let recorded = read_version(
        &fixture.setup,
        &manifest,
        manifest.personal_rule_history.last().unwrap(),
    )
    .unwrap();
    let claude_layer = PersonalRuleLayer::Tool {
        tool: CLAUDE_RULES.into(),
    };
    let recorded_lines = &recorded
        .rules
        .iter()
        .find(|rule| rule.layer == claude_layer)
        .unwrap()
        .text;
    assert!(!recorded_lines.contains("Page rule."), "{recorded_lines}");
    // The person changes their own line; restoring takes it back.
    fixture.write(
        CLAUDE,
        &fixture.text(CLAUDE).replace("Mine.\n", "Mine 2.\n"),
    );
    let edited = fixture.sync_generated(&page_rules);
    assert!(edited.proposals.is_empty(), "{edited:?}");
    assert!(claude_overlay(&fixture).contains("Mine 2."));
    let manifest = fixture.setup.load().unwrap().unwrap();
    let edits = restore_edits(&manifest, &recorded).unwrap();
    let plan = propose_with_origin(&fixture, edits, None, Some(recorded));
    apply(&fixture, &plan).unwrap();
    fixture.sync_generated(&page_rules);
    let text = fixture.text(CLAUDE);
    assert_each_line_once(
        &[("Mine.", 1), ("Mine 2.", 0)],
        &["Page rule."],
        &text,
        "restored",
        1,
    );
    assert!(!claude_overlay(&fixture).contains("Page rule."));
}

/// A file brought in WITHOUT Wenlan's part, and the sync that writes it does
/// not run: the record says what the file holds, so editing the person's own
/// line later is still a quiet edit of that line.
#[test]
fn real_shapes_a_bring_in_whose_sync_did_not_run() {
    let page_rules = lines(&["Page rule."]);
    let fixture = Fixture::new();
    fixture.write(CLAUDE, "@~/.agents/AGENTS.md\nMine.\n");
    fixture.adopt_from_plan_with(&page_rules);
    let claude = fixture.text(CLAUDE);
    assert!(!claude.contains("Page rule."), "{claude}");
    let (base, _, layers) = claude_record(&fixture);
    assert_eq!(base, claude, "the record holds what the file holds");
    assert!(layers > 0, "the record knows its lines");
    fixture.write(CLAUDE, &claude.replace("Mine.", "Mine 2."));
    let synced = fixture.sync_generated(&page_rules);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(synced.proposals.is_empty(), "no card: {synced:?}");
    assert_eq!(claude_overlay(&fixture), "Mine 2.\n");
    assert_each_line_once(
        &[("Mine 2.", 1), ("Mine.", 0)],
        &["Page rule."],
        &fixture.text(CLAUDE),
        "edited",
        1,
    );
}

/// Claude Code added to a setup with a read-when-needed rule, its file
/// already exactly as Wenlan writes it: the record holds the pointer
/// section, so a hand edit of a pointer line is refused as anywhere else.
#[test]
fn real_shapes_adding_a_file_already_written_with_read_when_needed() {
    let page_rules = lines(&["Page rule."]);
    let with_rule = || {
        let fixture = codex_first(&["Page rule."]);
        apply(
            &fixture,
            &propose(&fixture, vec![read_when_needed_edit("pr-proof", PR_PROOF)]),
        )
        .unwrap();
        fixture.sync_generated(&page_rules);
        fixture
    };
    let written = with_rule();
    written.write(CLAUDE, "@~/.agents/AGENTS.md\nMine.\n");
    written.adopt_from_plan_with(&page_rules);
    written.sync_generated(&page_rules);
    let text = written.text(CLAUDE);
    assert!(text.contains("## Read when needed"), "{text}");

    let fixture = with_rule();
    let claude = text.replace(
        &written.setup.home.display().to_string(),
        &fixture.setup.home.display().to_string(),
    );
    fixture.write(CLAUDE, &claude);
    fixture.adopt_from_plan_with(&page_rules);
    let (base, _, _) = claude_record(&fixture);
    assert!(base.contains("## Read when needed"), "{base}");
    let pointer = pointer_line(&fixture, "pr-proof", "Before opening a pull request");
    assert!(claude.contains(&pointer), "{claude}");
    let edited = claude.replace(&pointer, "- Before anything, read nothing");
    fixture.write(CLAUDE, &edited);
    let report = fixture.sync_generated(&page_rules);
    assert!(
        report
            .blocked
            .iter()
            .any(|reason| reason.contains("read-when-needed")),
        "{report:?}"
    );
    assert_eq!(fixture.text(CLAUDE), edited);
}

/// The first sync after bringing in is held by a card. "Use tabs." becomes
/// a page rule, and the person keeps their own "Use tabs." under "My rules"
/// through the card: it stays the person's line at that answer and after.
#[test]
fn real_shapes_a_line_kept_through_a_card_before_the_first_sync() {
    let fixture = Fixture::new();
    fixture.adopt_from_plan_with(&[]);
    let edited = format!("{}\n## My rules\n\n- Use tabs.\n", fixture.text(CLAUDE));
    fixture.write(CLAUDE, &edited);
    let card = pullback_file(&fixture.sync_generated(&[]), CLAUDE);
    let page_rules = lines(&["Use tabs."]);
    let kept = fixture
        .setup
        .review_using(
            &wenlan_types::rulesync::PullbackDecision {
                id: card.id.clone(),
                action: PullbackAction::ToolOnly,
                file: None,
            },
            |root, manifest| {
                fixture.setup.sync_locked(
                    root,
                    manifest,
                    &crate::skill_grow::tfl(&page_rules),
                    fixture_rule_renderer,
                    fixture_skill_renderer,
                )
            },
        )
        .unwrap();
    assert!(kept.blocked.is_empty(), "{kept:?}");
    let before = claude_overlay(&fixture);
    assert!(before.contains("## My rules\n\n- Use tabs.\n"), "{before}");
    for _ in 0..2 {
        let synced = fixture.sync_generated(&page_rules);
        assert!(synced.blocked.is_empty(), "{synced:?}");
        assert_eq!(
            claude_overlay(&fixture),
            before,
            "a sync leaves the own lines"
        );
    }
}

/// Keeping Claude's own version saves the part Wenlan wrote into it;
/// restoring the setup forgets it, and saving keeps it.
#[test]
fn real_shapes_the_part_saved_at_keeping_is_stored_and_forgotten_at_restore() {
    let fixture = Fixture::new();
    fixture.adopt_from_plan_with(&lines(&["Page rule."]));
    fixture.sync_generated(&lines(&["Page rule."]));
    let own = fixture.text(CLAUDE).replace("Second rule.\n", "");
    fixture.write(CLAUDE, &own);
    let card = pullback_file(&fixture.sync_generated(&lines(&["Page rule."])), CLAUDE);
    review_file(&fixture, &card, PullbackAction::ToolOnly, None).unwrap();
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    let part = manifest.kept_written_parts.get(CLAUDE_RULES).cloned();
    assert!(
        part.as_deref()
            .is_some_and(|part| part.contains("- Page rule.")),
        "{part:?}"
    );
    manifest
        .kept_written_parts
        .insert("codexcli".into(), "\n## My rules\n\n- Saved.\n".into());
    fixture.setup.save(&manifest).unwrap();
    let loaded = fixture.setup.load().unwrap().unwrap();
    assert_eq!(loaded.kept_written_parts, manifest.kept_written_parts);
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert!(
        fixture
            .setup
            .load()
            .unwrap()
            .unwrap()
            .kept_written_parts
            .is_empty(),
        "restore forgets the saved parts"
    );
}

/// A note added by hand under a blank line, then answered with `action`.
/// Returns Claude's rule file as it was before Wenlan took it over.
fn keep_a_hand_note_under_a_blank_line(fixture: &Fixture, action: PullbackAction) -> String {
    let original = fixture.text(CLAUDE);
    fixture.adopt_from_plan_with(&[]);
    let delivered = fixture.text(CLAUDE);
    assert!(delivered.ends_with('\n'), "{delivered:?}");
    fixture.write(CLAUDE, &format!("{delivered}\n{HAND_NOTE}\n"));
    let card = pullback_file(&fixture.sync_generated(&[]), CLAUDE);
    review_file(fixture, &card, action, None).unwrap();
    original
}

const HAND_NOTE: &str = "- Hand note: keep imports sorted.";

/// Whether each saved blank line of Claude's rule file is marked shared.
fn saved_blank_lines(fixture: &Fixture) -> Vec<bool> {
    let manifest = fixture.setup.load().unwrap().unwrap();
    let authored = serde_json::to_value(&manifest.authored_rules).unwrap();
    authored[CLAUDE]["lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|line| line["text"].as_str().unwrap().trim().is_empty())
        .map(|line| line["shared"].as_bool().unwrap())
        .collect()
}

/// A shared change that brings its own blank lines goes through, and the
/// note keeps its place under its blank line.
fn share_a_section_with_blank_lines(fixture: &Fixture) -> String {
    let plan = add_shared_line(fixture, &format!("\n## Later\n\n- {SHARED_LATER}"));
    apply(fixture, &plan).expect("a shared change goes through");
    let written = fixture.text(CLAUDE);
    assert_eq!(
        count(&written, &format!("- {SHARED_LATER}")),
        1,
        "{written}"
    );
    assert_eq!(count(&written, HAND_NOTE), 1, "{written}");
    assert!(written.contains(&format!("\n\n{HAND_NOTE}\n")), "{written}");
    written
}

/// A note added by hand under a blank line, kept for Claude only. The blank
/// line is saved for the spacing, not as a rule, so a shared change, the next
/// hand edit with its sync, putting the shared rules back, and restoring the
/// setup all still work. Releases up to now saved the same state, so this
/// also covers a setup that already holds it.
#[test]
fn real_shapes_a_hand_note_under_a_blank_line_kept_for_one_tool() {
    let fixture = Fixture::new();
    let original = keep_a_hand_note_under_a_blank_line(&fixture, PullbackAction::ToolOnly);
    assert_eq!(
        saved_blank_lines(&fixture),
        [false],
        "the blank line is saved"
    );
    let written = share_a_section_with_blank_lines(&fixture);

    let second = "- Hand note 2: keep tests small.";
    fixture.write(CLAUDE, &format!("{written}\n{second}\n"));
    let card = pullback_file(&fixture.sync_generated(&[]), CLAUDE);
    review_file(&fixture, &card, PullbackAction::Revert, None).expect("putting it back works");
    let after = fixture.text(CLAUDE);
    assert_eq!(count(&after, second), 0, "{after}");
    assert_eq!(count(&after, HAND_NOTE), 1, "{after}");
    assert!(after.contains(&format!("\n\n{HAND_NOTE}\n")), "{after}");
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");

    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CLAUDE), format!("{original}\n{HAND_NOTE}\n"));
}

/// The same note shared with every tool: the blank line above it is not a
/// shared rule, so a later shared change that adds blank lines goes through.
#[test]
fn real_shapes_a_hand_note_under_a_blank_line_shared_with_every_tool() {
    let fixture = Fixture::new();
    let original = keep_a_hand_note_under_a_blank_line(&fixture, PullbackAction::AllTools);
    assert_eq!(
        saved_blank_lines(&fixture),
        [true],
        "the blank line is saved"
    );
    let master = fixture.setup.load().unwrap().unwrap().master;
    assert_eq!(count(&master.shared, HAND_NOTE), 1, "{}", master.shared);
    // Counted as a rule, a blank line here would be a repeated shared rule:
    // the shared rules already hold more than one.
    let blanks = master.shared.lines().filter(|line| line.is_empty()).count();
    assert!(blanks >= 2, "{}", master.shared);
    share_a_section_with_blank_lines(&fixture);
    assert_eq!(
        saved_blank_lines(&fixture),
        [true],
        "the plan saves the blank line once"
    );
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    let codex = fixture.text(CODEX);
    assert_eq!(count(&codex, HAND_NOTE), 1, "{codex}");

    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CLAUDE), format!("{original}\n{HAND_NOTE}\n"));
}

/// The note shared with every tool, then deleted from the shared rules by
/// a plan: the blank line saved above it goes with it, so restoring gives
/// back the original file byte for byte.
#[test]
fn real_shapes_a_shared_hand_note_deleted_later_restores_the_original() {
    let fixture = Fixture::new();
    let original = keep_a_hand_note_under_a_blank_line(&fixture, PullbackAction::AllTools);
    let shared = fixture.setup.load().unwrap().unwrap().master.shared;
    let without = shared.replacen(&format!("\n{HAND_NOTE}\n"), "", 1);
    assert_ne!(without, shared);
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: without,
            remove: false,
        }],
    );
    apply(&fixture, &plan).expect("deleting the note goes through");
    assert_eq!(count(&fixture.text(CLAUDE), HAND_NOTE), 0);
    assert!(
        saved_blank_lines(&fixture).is_empty(),
        "the blank line goes too"
    );

    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CLAUDE), original);
}

/// The note shared with every tool, then moved by a plan to Claude Code's
/// own rules: it is still the person's line in that file, so restoring keeps
/// it with the blank line above it.
#[test]
fn real_shapes_a_shared_hand_note_moved_to_one_tool_keeps_its_spacing() {
    let fixture = Fixture::new();
    let original = keep_a_hand_note_under_a_blank_line(&fixture, PullbackAction::AllTools);
    let master = fixture.setup.load().unwrap().unwrap().master;
    let without = master.shared.replacen(&format!("\n{HAND_NOTE}\n"), "", 1);
    assert_ne!(without, master.shared);
    let plan = propose(
        &fixture,
        vec![
            PersonalRuleEdit {
                layer: PersonalRuleLayer::Shared,
                text: without,
                remove: false,
            },
            PersonalRuleEdit {
                layer: PersonalRuleLayer::Tool {
                    tool: CLAUDE_RULES.into(),
                },
                text: format!("{}{HAND_NOTE}\n", claude_overlay(&fixture)),
                remove: false,
            },
        ],
    );
    apply(&fixture, &plan).expect("moving the note goes through");
    assert_eq!(count(&fixture.text(CLAUDE), HAND_NOTE), 1);
    assert_eq!(count(&fixture.text(CODEX), HAND_NOTE), 0);

    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CLAUDE), format!("{original}\n{HAND_NOTE}\n"));
}

/// A tool file another tool generated from the shared rules, brought in with
/// that tool's note left in the middle (the shared rules above it, the
/// tool's own lines below): the note is no rule of the person's, so the
/// next write of the file leaves it out, and restoring gives back the file's
/// bytes as they were.
#[test]
fn real_shapes_a_generated_note_left_in_the_middle_of_a_tool_file() {
    let fixture = Fixture::new();
    let shared = fixture.text(SHARED_RULES);
    let original = format!("{shared}{NOTE}\n\n\n\nCodex only.\n");
    fixture.write(CODEX, &original);
    fixture.adopt_from_plan();
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");

    let plan = add_shared_line(&fixture, SHARED_LATER);
    apply(&fixture, &plan).unwrap();
    let codex = fixture.text(CODEX);
    assert_eq!(count(&codex, NOTE), 0, "{codex}");
    assert_eq!(count(&codex, "Codex only."), 1, "{codex}");
    assert_eq!(count(&codex, SHARED_LATER), 1, "{codex}");
    assert!(longest_blank_run(&codex) <= 1, "{codex:?}");
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    assert!(synced.proposals.is_empty(), "no card: {synced:?}");
    assert_eq!(fixture.text(CODEX), codex, "the next sync");

    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(
        std::fs::read(fixture.setup.home.join(CODEX)).unwrap(),
        original.into_bytes()
    );
}

/// The same file brought in by an older build, which kept the note with the
/// tool's own lines it saved: the note still goes at the next shared change
/// with no card, and restoring still gives back the file's bytes as they
/// were.
#[test]
fn real_shapes_a_generated_note_saved_by_an_older_build() {
    let fixture = Fixture::new();
    let original = brought_in_by_an_older_build(&fixture);

    let plan = add_shared_line(&fixture, SHARED_LATER);
    apply(&fixture, &plan).unwrap();
    let codex = fixture.text(CODEX);
    assert_eq!(count(&codex, NOTE), 0, "{codex}");
    assert_eq!(count(&codex, "Codex only."), 1, "{codex}");
    assert!(longest_blank_run(&codex) <= 1, "{codex:?}");
    let synced = fixture.sync_generated(&[]);
    assert!(synced.proposals.is_empty(), "no card: {synced:?}");

    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(
        std::fs::read(fixture.setup.home.join(CODEX)).unwrap(),
        original.into_bytes()
    );
}

/// The same setup, a line the person adds to the tool's file and shares
/// before anything wrote the file again.
#[test]
fn real_shapes_a_generated_note_saved_by_an_older_build_then_a_line_shared() {
    let fixture = Fixture::new();
    let original = brought_in_by_an_older_build(&fixture);
    share_a_line_added_under_the_tools_own_line(&fixture);
    // Restoring keeps the person's new line and gives back the rest of the
    // file, note and blank lines included, byte for byte.
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CODEX), format!("{original}{ADDED}\n"));
}

/// The same setup shared to every tool with `wenlan rules share`: the note
/// is never offered as a line to share, the share is not refused for the
/// note the write drops, and no tool's file gets the note.
#[test]
fn real_shapes_a_generated_note_saved_by_an_older_build_shared_to_every_tool() {
    const PORTABLE: &str = "Keep each change small.";
    let fixture = Fixture::new();
    brought_in_by_an_older_build_with(&fixture, PORTABLE);
    let preview = fixture
        .setup
        .build_share_preview(Some(&[]), false, fixture_skill_renderer)
        .unwrap();
    let offered: Vec<_> = preview
        .rules
        .iter()
        .map(|rule| rule.line.as_str())
        .collect();
    assert_eq!(offered, [PORTABLE], "{preview:#?}");
    assert!(
        preview
            .rule_stays
            .iter()
            .all(|stay| stay.line.as_deref() != Some(NOTE)),
        "{preview:#?}"
    );
    share_fixture_rules(&fixture);
    let master = fixture.setup.load().unwrap().unwrap().master;
    assert_eq!(count(&master.shared, NOTE), 0, "{}", master.shared);
    assert_eq!(count(&master.shared, PORTABLE), 1, "{}", master.shared);
    for path in [CLAUDE, CODEX] {
        let text = fixture.text(path);
        assert_eq!(count(&text, NOTE), 0, "{text}");
        assert_eq!(count(&text, PORTABLE), 1, "{text}");
    }
}

/// The same setup, the tool's own line edited in its file while the
/// background check is watching: the edit stays Codex's own, once, and the
/// note comes back with neither the saved lines nor the file.
#[test]
fn real_shapes_a_generated_note_saved_by_an_older_build_then_a_watched_edit() {
    use super::super::super::watch::{test_round as round, RulesWatch};
    let fixture = Fixture::new();
    brought_in_by_an_older_build(&fixture);
    fixture.write(CODEX, &fixture.text(CODEX).replace("Codex only.", EDITED));
    let mut watch = RulesWatch::default();
    round(&mut watch, &fixture).unwrap();
    round(&mut watch, &fixture).unwrap();
    assert!(fixture.setup.status().unwrap().proposals.is_empty());
    let master = fixture.setup.load().unwrap().unwrap().master;
    assert_eq!(master.overlays["codexcli"], format!("{EDITED}\n"));
    let codex = fixture.text(CODEX);
    assert_eq!(count(&codex, EDITED), 1, "{codex}");
    assert_eq!(count(&codex, "Codex only."), 0, "{codex}");
    assert_eq!(count(&codex, NOTE), 0, "{codex}");
    assert_eq!(count(&fixture.text(CLAUDE), EDITED), 0);
}

/// The same setup, a line the person adds to the tool's file and keeps for
/// that tool only: the file stays as the person left it, nothing goes to
/// the other tools, and restoring gives the file back as the person left it.
#[test]
fn real_shapes_a_generated_note_saved_by_an_older_build_then_a_line_kept_for_the_tool() {
    let fixture = Fixture::new();
    let original = brought_in_by_an_older_build(&fixture);
    let edited = format!("{original}{ADDED}\n");
    fixture.write(CODEX, &edited);
    let card = pullback_file(&fixture.sync_generated(&[]), CODEX);
    let kept = review_file(&fixture, &card, PullbackAction::ToolOnly, None).unwrap();
    assert!(kept.blocked.is_empty(), "{kept:?}");
    let synced = fixture.sync_generated(&[]);
    assert!(synced.proposals.is_empty(), "no card: {synced:?}");
    let codex = fixture.text(CODEX);
    assert_eq!(count(&codex, NOTE), 0, "{codex}");
    assert_eq!(count(&codex, "Codex only."), 1, "{codex}");
    assert_eq!(count(&codex, ADDED), 1, "{codex}");
    assert_eq!(count(&fixture.text(CLAUDE), ADDED), 0);
    let master = fixture.setup.load().unwrap().unwrap().master;
    assert_eq!(count(&master.shared, ADDED), 0, "{}", master.shared);
    let overlay = master.overlays.get("codexcli").cloned().unwrap_or_default();
    assert_eq!(count(&overlay, NOTE), 0, "{overlay}");

    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CODEX), edited);
}

const ADDED: &str = "Codex added line.";
const EDITED: &str = "Codex only, edited.";
const NOTE: &str = "<!-- Generated from ~/.agents/AGENTS.md. Edit the canonical source and reinstall this payload. -->";

/// Brings in Codex's file with a generated note in the middle the way an
/// older build did, which took the note for one of the person's lines and
/// saved it with them. Returns the file as it was.
///
/// This build drops the note, so the file is brought in with a line of the
/// same length in its place that this build keeps, and the note is then put
/// back everywhere the setup holds it: the file, the saved lines, what was
/// delivered and the backup.
fn brought_in_by_an_older_build(fixture: &Fixture) -> String {
    brought_in_by_an_older_build_with(fixture, "Codex only.")
}

/// [`brought_in_by_an_older_build`] with `own` as the line under the note.
fn brought_in_by_an_older_build_with(fixture: &Fixture, own: &str) -> String {
    let stand_in = NOTE.replace("Generated", "Xenerated");
    let shared = fixture.text(SHARED_RULES);
    let original = format!("{shared}{NOTE}\n\n\n\n{own}\n");
    fixture.write(CODEX, &original.replace(NOTE, &stand_in));
    fixture.adopt_from_plan();
    assert_eq!(fixture.text(CODEX), original.replace(NOTE, &stand_in));
    let manifest = fixture.setup.load().unwrap().unwrap();
    let mut saved = serde_json::to_value(&manifest).unwrap();
    // The saved setup keys its files by the hash of their bytes, which
    // saving works out again; no other record holds a hash of them.
    assert!(!saved.to_string().contains("digest"), "{saved}");
    put_note_back(&mut saved, &stand_in, NOTE);
    let manifest: Manifest = serde_json::from_value(saved).unwrap();
    assert!(manifest.master.overlays["codexcli"].contains(NOTE));
    fixture.setup.save(&manifest).unwrap();
    fixture.write(CODEX, &original);
    original
}

/// Right after bringing it in, the person adds a line under Codex's own
/// line and shares it: the new line goes to the shared rules once, Codex's
/// own line stays once with Codex, and the note is in neither.
fn share_a_line_added_under_the_tools_own_line(fixture: &Fixture) {
    fixture.write(CODEX, &format!("{}{ADDED}\n", fixture.text(CODEX)));
    let card = pullback_file(&fixture.sync_generated(&[]), CODEX);
    let shared = review_file(fixture, &card, PullbackAction::AllTools, None).unwrap();
    assert!(shared.blocked.is_empty(), "{shared:?}");
    let synced = fixture.sync_generated(&[]);
    assert!(synced.proposals.is_empty(), "no card: {synced:?}");
    let master = fixture.setup.load().unwrap().unwrap().master;
    let codex = fixture.text(CODEX);
    assert_eq!(count(&master.shared, ADDED), 1, "{}", master.shared);
    assert_eq!(count(&codex, ADDED), 1, "{codex}");
    assert_eq!(count(&fixture.text(CLAUDE), ADDED), 1);
    assert_eq!(count(&codex, "Codex only."), 1, "{codex}");
    assert_eq!(count(&codex, NOTE), 0, "{codex}");
    let overlay = master.overlays.get("codexcli").cloned().unwrap_or_default();
    assert_eq!(overlay, "Codex only.\n");
}

/// Replaces `from` with `to` (the same length) in every text and every byte
/// list of a saved setup.
fn put_note_back(value: &mut serde_json::Value, from: &str, to: &str) {
    use serde_json::Value;
    assert_eq!(from.len(), to.len());
    match value {
        Value::String(text) => *text = text.replace(from, to),
        Value::Array(items) => {
            let bytes = items
                .iter()
                .map(|item| item.as_u64().and_then(|byte| u8::try_from(byte).ok()))
                .collect::<Option<Vec<u8>>>();
            match bytes.and_then(|bytes| String::from_utf8(bytes).ok()) {
                Some(text) if !items.is_empty() && text.contains(from) => {
                    *items = text
                        .replace(from, to)
                        .into_bytes()
                        .into_iter()
                        .map(Value::from)
                        .collect();
                }
                _ => items
                    .iter_mut()
                    .for_each(|item| put_note_back(item, from, to)),
            }
        }
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|item| put_note_back(item, from, to)),
        _ => {}
    }
}
