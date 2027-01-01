// SPDX-License-Identifier: Apache-2.0
//! Removing a skill Wenlan saved when the person also has their own copy of
//! it in a tool (UX-SKILL-42).

use super::tests::{fixture_skill_renderer, Fixture};
use super::*;
use std::fs;
use wenlan_types::rulesync_skill::SavedSkillScope;

const NAME: &str = "spec";
const OWN: &str = "---\nname: spec\ndescription: Write a spec.\n---\n\nMy own words.\n";
const SAVED: &str = "---\nname: spec\ndescription: Write a spec.\n---\n\nThe saved words.\n";

fn copy(f: &Fixture, tool: &str) -> std::path::PathBuf {
    f.setup.home.join(tool).join("skills").join(NAME)
}

fn auto_share(f: &Fixture) -> Result<()> {
    auto_share_after_sync_in(&f.setup, fixture_skill_renderer)
}

fn sync_and_share(f: &Fixture) {
    f.sync_with("");
    sync_registry_in(&f.setup, fixture_skill_renderer, || auto_share(f)).unwrap();
}

/// Three tools, each with a skills folder.
fn three_tools() -> Fixture {
    let f = Fixture::new();
    for folder in [
        ".claude/skills",
        ".codex",
        ".agents/skills",
        ".cursor/skills",
    ] {
        fs::create_dir_all(f.setup.home.join(folder)).unwrap();
    }
    f
}

fn write_own(f: &Fixture, tool: &str) {
    fs::create_dir_all(copy(f, tool)).unwrap();
    f.write(&format!("{tool}/skills/{NAME}/SKILL.md"), OWN);
}

fn save(f: &Fixture) {
    let files = wenlan_core::rulesync_skill::SkillFiles::from([(
        "SKILL.md".into(),
        SAVED.as_bytes().to_vec(),
    )]);
    rulesync_registry::keep_for_test(&f.setup, NAME, SavedSkillScope::Shared, files).unwrap();
}

/// What `wenlan skills remove spec` does once the person said yes.
fn remove_saved(f: &Fixture) -> Vec<String> {
    f.setup.leave_own_copies(NAME).unwrap();
    assert!(rulesync_registry::remove_saved_source_in(&f.setup, NAME).unwrap());
    sync_removed_skill_in(&f.setup, NAME, fixture_skill_renderer, || auto_share(f)).unwrap()
}

#[test]
fn removed_saved_skill_can_be_saved_again() {
    let f = three_tools();
    f.adopt_from_plan();
    write_own(&f, ".claude");
    assert!(f.sync_with("").blocked.is_empty());
    let (shared, _) =
        rulesync_registry::share_tool_skills(&f.setup, vec![NAME.into()], fixture_skill_renderer);
    assert_eq!(shared.imported, [NAME], "{shared:?}");
    assert!(f.sync_with("").blocked.is_empty());
    assert!(copy(&f, ".agents").join("SKILL.md").is_file());
    remove_saved(&f);
    let manifest = f.setup.load().unwrap().unwrap();
    let folder = Path::new(".agents/skills/spec");
    assert!(!copy(&f, ".agents").exists());
    assert!(!manifest.backup.keys().any(|p| p.starts_with(folder)));
    assert!(!manifest.delivered.keys().any(|p| p.starts_with(folder)));
    // Editing the kept original makes it a new tool skill to share again.
    f.write(".claude/skills/spec/SKILL.md", &format!("{OWN}\nAgain.\n"));
    assert!(f.sync_with("").blocked.is_empty());
    let (result, elsewhere) =
        rulesync_registry::share_tool_skills(&f.setup, vec![NAME.into()], fixture_skill_renderer);
    let (shared, _) = share_held_skills(&f.setup, result, elsewhere, &fixture_skill_renderer);
    assert_eq!(shared.imported, [NAME], "{shared:?}");
    assert!(copy(&f, ".agents").join("SKILL.md").is_file());
}

/// Tools whose folder has the skill.
fn in_tools(f: &Fixture) -> Vec<&'static str> {
    [".claude", ".agents", ".cursor"]
        .into_iter()
        .filter(|tool| copy(f, tool).join("SKILL.md").is_file())
        .collect()
}

/// The report of 2026-12-26: "spec" was saved in Wenlan and also in Claude
/// Code's own folder; removing it put it in all eight tools.
#[test]
fn ux_skill_42_removing_a_saved_skill_never_gives_the_own_copy_to_every_tool() {
    let f = three_tools();
    f.adopt_from_plan();
    write_own(&f, ".claude");
    save(&f);
    sync_and_share(&f);

    assert_eq!(remove_saved(&f), ["Claude Code"]);
    for _ in 0..2 {
        assert_eq!(in_tools(&f), [".claude"]);
        assert_eq!(f.text(".claude/skills/spec/SKILL.md"), OWN);
        sync_and_share(&f);
    }

    // One more removal takes the copy, with Undo.
    let registry = f.setup.data.join("registry");
    let folders = f
        .setup
        .preview_remove_skill(&registry, NAME, None)
        .unwrap()
        .unwrap();
    let removed = f
        .setup
        .remove_local_skill(&registry, NAME, None, false, Some(&folders))
        .unwrap()
        .unwrap();
    let skipped = || rulesync_registry::ignored_skill_folders(&f.setup.data).unwrap();
    sync_and_share(&f);
    assert!(in_tools(&f).is_empty());
    assert!(skipped().is_empty(), "a later skill may use the place");

    // Undo puts it back in that one tool, and it still stays there.
    f.setup
        .undo_removed_skill(removed.undo_id.as_deref().unwrap())
        .unwrap();
    sync_and_share(&f);
    assert_eq!(in_tools(&f), [".claude"]);
}

/// A sync that runs while the removal is under way shares nothing either.
#[test]
fn ux_skill_42_a_sync_during_the_removal_does_not_share_the_own_copy() {
    let f = three_tools();
    f.adopt_from_plan();
    write_own(&f, ".claude");
    save(&f);
    sync_and_share(&f);

    f.setup.leave_own_copies(NAME).unwrap();
    assert!(rulesync_registry::remove_saved_source_in(&f.setup, NAME).unwrap());
    sync_and_share(&f);
    assert_eq!(in_tools(&f), [".claude"]);
}

/// Wenlan had also taken the copy in from one tool: it stays in that tool,
/// is named, and a second removal takes it with Undo.
#[test]
fn ux_skill_42_a_taken_in_copy_under_a_saved_skill_stays_in_its_tool() {
    let f = three_tools();
    write_own(&f, ".claude");
    f.adopt_from_plan();
    save(&f);
    sync_and_share(&f);

    assert_eq!(remove_saved(&f), ["Claude Code"]);
    sync_and_share(&f);
    assert_eq!(in_tools(&f), [".claude"]);
}

/// `deliver-work`, 2026-12-26: Wenlan had also taken the skill in, and none
/// of its folders is left. Removing the saved skill leaves nothing listed.
#[test]
fn ux_skill_42_a_taken_in_skill_in_no_folder_goes_with_the_saved_one() {
    let f = three_tools();
    write_own(&f, ".claude");
    f.adopt_from_plan();
    save(&f);
    sync_and_share(&f);
    fs::remove_dir_all(copy(&f, ".claude")).unwrap();
    sync_and_share(&f);

    assert!(remove_saved(&f).is_empty());
    assert!(!f.setup.adopted_skill_names().unwrap().contains(NAME));
    assert!(in_tools(&f).is_empty());
}

/// Wenlan had already given the taken-in copy to every tool: the answer
/// names them all, so the terminal can ask about it, and one more removal
/// takes every copy.
#[test]
fn ux_skill_42_a_taken_in_copy_in_every_tool_is_named_and_goes_in_one_more_removal() {
    let f = three_tools();
    write_own(&f, ".claude");
    f.adopt_from_plan();
    sync_and_share(&f);
    save(&f);
    sync_and_share(&f);

    assert_eq!(remove_saved(&f), ["Claude Code", "Codex", "Cursor"]);
    let folders = f
        .setup
        .preview_remove_skill(&f.setup.data.join("registry"), NAME, None)
        .unwrap()
        .unwrap();
    assert_eq!(folders.len(), 3);
    f.setup
        .remove_adopted_skill(NAME, true, Some(&folders))
        .unwrap()
        .unwrap();
    sync_and_share(&f);
    assert!(in_tools(&f).is_empty());
}

/// A copy Wenlan wrote and the person edited keeps its receipts, so the
/// removal still reports it instead of calling it gone.
#[test]
fn ux_skill_42_an_edited_delivered_copy_is_still_reported() {
    let f = three_tools();
    write_own(&f, ".claude");
    f.adopt_from_plan();
    save(&f);
    fs::remove_dir_all(copy(&f, ".claude")).unwrap();
    write_own(&f, ".cursor");
    let mut manifest = f.setup.load().unwrap().unwrap();
    let mut receipt = manifest.delivered[Path::new(".claude/skills/spec")].clone();
    receipt.kind = Kind::RegistryDirectory { name: NAME.into() };
    manifest
        .delivered
        .insert(".cursor/skills/spec".into(), receipt);
    let mut edited = manifest.delivered[Path::new(".claude/skills/spec/SKILL.md")].clone();
    edited.kind = Kind::RegistrySkill { name: NAME.into() };
    if let Snapshot::File { bytes, .. } = &mut edited.delivered {
        *bytes = SAVED.as_bytes().to_vec();
    }
    manifest
        .delivered
        .insert(".cursor/skills/spec/SKILL.md".into(), edited);
    f.setup.save(&manifest).unwrap();

    remove_saved(&f);
    assert!(!registry_pending_paths_in(&f.setup, NAME)
        .unwrap()
        .is_empty());
    assert_eq!(f.text(".cursor/skills/spec/SKILL.md"), OWN);
}

/// Two removals can be undone in either order. Once Wenlan holds the skill
/// again, undoing the other one does not leave its folder out.
#[test]
fn ux_skill_42_undoing_a_kept_copy_after_the_skill_is_held_again_leaves_nothing_out() {
    let f = three_tools();
    write_own(&f, ".claude");
    f.adopt_from_plan();
    write_own(&f, ".cursor");
    f.setup.leave_own_copies(NAME).unwrap();
    let skipped = || rulesync_registry::ignored_skill_folders(&f.setup.data).unwrap();
    assert!(skipped().contains(Path::new(".cursor/skills/spec")));

    let registry = f.setup.data.join("registry");
    let folders = |tool| {
        let found = f.setup.preview_remove_skill(&registry, NAME, tool);
        found.unwrap().unwrap()
    };
    let held = folders(None);
    // As paths: on Windows the two spell the same folder with other slashes.
    let paths = |found: &[String]| found.iter().map(PathBuf::from).collect::<Vec<_>>();
    assert_eq!(paths(&held), [copy(&f, ".claude")]);
    let first = f
        .setup
        .remove_adopted_skill(NAME, true, Some(&held))
        .unwrap()
        .unwrap();
    let own = folders(Some("cursor"));
    assert_eq!(paths(&own), [copy(&f, ".cursor")]);
    let second = f
        .setup
        .remove_local_skill(&registry, NAME, Some("cursor"), false, Some(&own))
        .unwrap()
        .unwrap();
    assert!(in_tools(&f).is_empty());

    for removed in [first, second] {
        f.setup
            .undo_removed_skill(removed.undo_id.as_deref().unwrap())
            .unwrap();
    }
    assert_eq!(in_tools(&f), [".claude", ".cursor"]);
    assert!(f.setup.adopted_skill_names().unwrap().contains(NAME));
    assert!(skipped().is_empty());
}
