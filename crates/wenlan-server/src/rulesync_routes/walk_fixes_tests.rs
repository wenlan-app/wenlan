// SPDX-License-Identifier: Apache-2.0
//! Failures a walk on a copy of a real setup found: each test builds the
//! shape in a fake home and checks the fix.

use super::tests::{fixture_skill_renderer, Fixture};
use std::fs;

const FRESH: &str = "---\nname: fresh\ndescription: A skill added by hand.\n---\nDo the work.\n";

/// A home with Claude Code, Codex, Gemini CLI and Cursor, taken in.
fn four_tools() -> Fixture {
    let f = Fixture::new();
    for tool in [".gemini", ".cursor"] {
        fs::create_dir_all(f.setup.home.join(tool)).unwrap();
    }
    f.adopt_from_plan();
    f
}

fn auto_share(f: &Fixture) {
    crate::rulesync_routes::auto_share_after_sync_in(&f.setup, fixture_skill_renderer).unwrap();
}

/// UX-SKILL-42: a skill added by hand to one tool after the setup was taken
/// in is shared to every tool by the next sync, with Undo.
#[test]
fn ux_skill_42_a_skill_added_by_hand_later_reaches_every_tool_on_one_sync() {
    let f = four_tools();
    let enrolled = f.setup.enrolled_target_ids().unwrap();
    assert_eq!(enrolled.len(), 4, "{enrolled:?}");
    fs::create_dir_all(f.setup.home.join(".claude/skills/fresh")).unwrap();
    f.write(".claude/skills/fresh/SKILL.md", FRESH);
    f.sync_with("");
    auto_share(&f);
    for copy in [
        ".agents/skills/fresh/SKILL.md",
        ".gemini/skills/fresh/SKILL.md",
        ".cursor/skills/fresh/SKILL.md",
    ] {
        assert_eq!(
            fs::read_to_string(f.setup.home.join(copy)).ok().as_deref(),
            Some(FRESH),
            "{copy}"
        );
    }
    let manifest = f.setup.load().unwrap().unwrap();
    let held: Vec<_> = manifest
        .master
        .skills
        .iter()
        .filter(|skill| skill.name == "fresh")
        .collect();
    assert_eq!(held.len(), 1, "{held:?}");
    for target in &enrolled {
        assert!(
            held[0].locations.contains_key(*target),
            "{target}: {held:?}"
        );
    }
    assert!(manifest.skill_share_undo.contains_key("fresh"));
    // A second sync changes nothing.
    let report = f.sync_with("");
    assert!(report.blocked.is_empty(), "{report:?}");
    auto_share(&f);
    assert_eq!(
        f.setup
            .load()
            .unwrap()
            .unwrap()
            .master
            .skills
            .iter()
            .filter(|skill| skill.name == "fresh")
            .count(),
        1
    );
    // Undo leaves it in Claude Code only, and the next sync keeps it there.
    f.setup
        .undo_one_skill_share("fresh", &fixture_skill_renderer)
        .unwrap();
    assert!(!f.setup.home.join(".cursor/skills/fresh").exists());
    assert_eq!(f.text(".claude/skills/fresh/SKILL.md"), FRESH);
    f.sync_with("");
    auto_share(&f);
    assert!(!f.setup.home.join(".cursor/skills/fresh").exists());
}
