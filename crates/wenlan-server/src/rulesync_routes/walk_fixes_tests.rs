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

const CITE: &str = "---\nname: cite\ndescription: Cite the sources.\n---\nName each source.\n";

/// After an automatic share, Wenlan holds one entry for the name, shared,
/// with every tool's folder; also when the shared skills folder and a
/// tool's own folder held the same copy before.
#[test]
fn ux_skill_42_an_auto_shared_skill_is_one_shared_entry_with_every_tool() {
    let f = Fixture::new();
    for tool in [".gemini", ".cursor"] {
        fs::create_dir_all(f.setup.home.join(tool)).unwrap();
    }
    for copy in [".agents/skills/cite", ".claude/skills/cite"] {
        fs::create_dir_all(f.setup.home.join(copy)).unwrap();
        f.write(&format!("{copy}/SKILL.md"), CITE);
    }
    fs::create_dir_all(f.setup.home.join(".claude/skills/simple")).unwrap();
    f.write(".claude/skills/simple/SKILL.md", FRESH);
    f.adopt_from_plan();
    auto_share(&f);
    let enrolled = f.setup.enrolled_target_ids().unwrap();
    let manifest = f.setup.load().unwrap().unwrap();
    for name in ["cite", "simple"] {
        let entries: Vec<_> = manifest
            .master
            .skills
            .iter()
            .filter(|skill| skill.name == name)
            .collect();
        assert_eq!(entries.len(), 1, "{name}: {entries:?}");
        assert!(entries[0].shared, "{name}: {entries:?}");
        for target in &enrolled {
            assert!(
                entries[0].locations.contains_key(*target),
                "{name} {target}: {entries:?}"
            );
        }
    }
    // A later sync and share leave it so.
    let report = f.sync_with("");
    assert!(report.blocked.is_empty(), "{report:?}");
    auto_share(&f);
    let again = f.setup.load().unwrap().unwrap();
    assert_eq!(again.master.skills, manifest.master.skills);
}

/// Codex reads `~/.codex/skills` and `~/.agents/skills`. A skill in the older
/// one stays Codex's one copy: no second goes beside it, a saved change lands
/// in it, and different edits in two tools are one question.
#[test]
fn ux_skill_53_a_skill_in_codexs_older_folder_gets_no_second_copy() {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".gemini")).unwrap();
    let copies = [".claude", ".codex", ".gemini"].map(|at| format!("{at}/skills/cite/SKILL.md"));
    for copy in &copies[..2] {
        fs::create_dir_all(f.setup.home.join(copy).parent().unwrap()).unwrap();
        f.write(copy, CITE);
    }
    f.adopt_from_plan();
    auto_share(&f);
    let only_one = || assert!(!f.setup.home.join(".agents/skills/cite").exists());
    assert_eq!(f.text(&copies[2]), CITE);
    only_one();

    let edited = |line: &str| format!("{CITE}\n{line}\n");
    f.write(&copies[0], &edited("Say the year."));
    f.sync_with("");
    let sent = crate::rulesync_registry::send_tool_edits(&f.setup, fixture_skill_renderer);
    assert!(sent.unwrap().answered);
    for copy in &copies {
        assert!(f.text(copy).contains("Say the year."), "{copy}");
    }
    only_one();

    f.write(&copies[0], &edited("Say the page."));
    f.write(&copies[1], &edited("Say the author."));
    f.sync_with("");
    let enrolled = f.setup.enrolled_target_ids().unwrap();
    let waiting = crate::rulesync_registry::pending_skill_reviews(&f.setup, &enrolled).unwrap();
    assert_eq!(waiting.len(), 1, "{waiting:#?}");
    assert!(waiting[0].twin.is_some(), "{waiting:#?}");
    only_one();
}

#[test]
fn a_saved_two_tool_skill_reaches_a_new_tool_unless_kept_only() {
    for keep_only in [false, true] {
        let f = Fixture::new();
        for copy in [".agents/skills/cite", ".claude/skills/cite"] {
            fs::create_dir_all(f.setup.home.join(copy)).unwrap();
            f.write(&format!("{copy}/SKILL.md"), CITE);
        }
        f.adopt_from_plan();
        auto_share(&f);
        let mut manifest = f.setup.load().unwrap().unwrap();
        let skill = manifest
            .master
            .skills
            .iter_mut()
            .find(|s| s.name == "cite")
            .unwrap();
        assert_eq!(skill.targets.len(), 2);
        skill.shared = false; // A saved scope, rather than a shared-folder copy.
        if keep_only {
            manifest.skill_keep_only.insert("cite".into());
        }
        manifest
            .master
            .overlays
            .insert("geminicli".into(), String::new());
        manifest
            .master
            .overlays
            .insert("cursor".into(), String::new());
        manifest.master.unenrolled_overlays.insert("cursor".into());
        f.setup.save(&manifest).unwrap();
        fs::create_dir_all(f.setup.home.join(".gemini")).unwrap();
        fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
        f.sync_with("");
        auto_share(&f);
        assert_eq!(
            f.setup.home.join(".gemini/skills/cite/SKILL.md").is_file(),
            !keep_only
        );
        assert!(!f.setup.home.join(".cursor/skills/cite").exists());
        assert!(f.setup.load().unwrap().is_some());
    }
}

/// The tile reason of every held skill, as the Skills list states it.
fn reasons(f: &Fixture) -> std::collections::BTreeMap<String, Option<String>> {
    summaries(f)
        .into_iter()
        .map(|summary| (summary.name, summary.reason))
        .collect()
}

/// Each held skill's row, as the lists show it.
fn summaries(f: &Fixture) -> Vec<wenlan_types::held_skills::HeldSkillSummary> {
    use super::held_skills::{held_skills, place_on_disk, stated_reasons};
    let manifest = f.setup.load().unwrap().unwrap();
    let skills = held_skills(
        &manifest.master.skills,
        Vec::new(),
        Default::default(),
        &Default::default(),
    );
    let mut summaries: Vec<_> = skills.iter().map(|skill| skill.summary.clone()).collect();
    let managed: Vec<&str> = f.setup.enrolled_target_ids().unwrap().into_iter().collect();
    place_on_disk(
        &f.setup.home,
        &managed,
        &manifest.master.skills,
        &mut summaries,
    );
    stated_reasons(&f.setup.home, &f.setup.data, &manifest, &mut summaries);
    summaries
}

#[test]
fn old_wenlan_distill_tile_says_it_can_be_removed() {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".codex/skills/distill")).unwrap();
    f.write(
        ".codex/skills/distill/SKILL.md",
        "---\nname: distill\ndescription: Distill with Wenlan.\nallowed-tools: [\"mcp__plugin_origin_origin__distill\"]\n---\nDo it.\n",
    );
    f.adopt_from_plan();
    auto_share(&f);
    let tile = summaries(&f)
        .into_iter()
        .find(|skill| skill.name == "distill")
        .unwrap();
    assert!(!tile.withheld);
    assert!(tile.old_copy);
    assert_eq!(
        tile.reason.as_deref(),
        Some(super::share::OLD_WENLAN_COPY_REASON)
    );
}

/// A skill the person kept in one tool from its card says so, not that
/// another tool has its own copy, and no share moves it.
#[test]
fn ux_skill_42_a_skill_kept_in_one_tool_says_the_person_kept_it_there() {
    use wenlan_types::rulesync_skill::{SavedSkillScope, SavedSkillTool};
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
    fs::create_dir_all(f.setup.home.join(".claude/skills/ship")).unwrap();
    f.write(".claude/skills/ship/SKILL.md", CITE);
    f.adopt_from_plan();
    crate::rulesync_registry::keep_for_test(
        &f.setup,
        "ship",
        SavedSkillScope::Tool {
            tool: SavedSkillTool::ClaudeCode,
        },
        std::collections::BTreeMap::from([("SKILL.md".into(), CITE.as_bytes().to_vec())]),
    )
    .unwrap();
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest.skill_share_reasons.insert(
        "ship".into(),
        "Wenlan left this skill where it is because another tool has its own copy.".into(),
    );
    f.setup.save(&manifest).unwrap();
    auto_share(&f);
    assert!(!f.setup.home.join(".cursor/skills/ship").exists());
    assert_eq!(
        reasons(&f)["ship"].as_deref(),
        Some("You chose to keep this skill only in Claude Code.")
    );
    // Use in all tools still gives it to every tool.
    let (result, elsewhere) = crate::rulesync_registry::share_tool_skills(
        &f.setup,
        vec!["ship".into()],
        fixture_skill_renderer,
    );
    let (result, _) = crate::rulesync_routes::share_held_skills(
        &f.setup,
        result,
        elsewhere,
        &fixture_skill_renderer,
    );
    assert_eq!(result.imported, ["ship"], "{result:?}");
    assert!(f.setup.home.join(".cursor/skills/ship/SKILL.md").exists());
}

/// A tool's copy of a shared skill the person deleted by hand, while the
/// other tools still hold it, is left out of that tool: no sync puts it back
/// or reports it undelivered, and the tile says they removed it there. Use in
/// all tools puts it back and lifts that.
#[test]
fn ux_skill_46_a_shared_skill_removed_by_hand_from_one_tool_is_left_out_there() {
    let f = Fixture::new();
    for copy in [".agents/skills/cite", ".claude/skills/cite"] {
        fs::create_dir_all(f.setup.home.join(copy)).unwrap();
        f.write(&format!("{copy}/SKILL.md"), CITE);
    }
    f.adopt_from_plan();
    auto_share(&f);
    fs::remove_dir_all(f.setup.home.join(".claude/skills/cite")).unwrap();
    for _ in 0..2 {
        let report = f.sync_with("");
        assert!(report.blocked.is_empty(), "{report:?}");
        assert!(!f.setup.home.join(".claude/skills/cite").exists());
        auto_share(&f);
    }
    assert_eq!(
        reasons(&f)["cite"].as_deref(),
        Some("Not in Claude Code because you removed it there.")
    );
    // The row names the tool it is left out of, so every surface offers
    // Use in all tools there.
    let row = summaries(&f)
        .into_iter()
        .find(|row| row.name == "cite")
        .unwrap();
    assert_eq!(row.left_out, ["claudecode"]);
    // It is told once, however many syncs ran, and Undo puts back that copy.
    let told = f.setup.removed_by_hand_lines().unwrap();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].by_hand);
    assert_eq!(
        (told[0].name.as_str(), &told[0].tools[..]),
        ("cite", &["Claude Code".to_owned()][..])
    );
    let undone = f
        .setup
        .undo_removed_by_hand(&told[0].id, fixture_skill_renderer)
        .unwrap();
    assert_eq!(undone.tools, ["Claude Code"]);
    assert_eq!(f.text(".claude/skills/cite/SKILL.md"), CITE);
    assert!(f.setup.removed_by_hand_lines().unwrap().is_empty());
    assert!(f
        .setup
        .undo_removed_by_hand(&told[0].id, fixture_skill_renderer)
        .is_err());
    // Moved out of the tool, it is left out again.
    let cite = f.setup.home.join(".claude/skills/cite");
    fs::rename(cite, f.setup.home.join("cite")).unwrap();
    assert!(f.sync_with("").blocked.is_empty());
    assert_eq!(f.setup.removed_by_hand_lines().unwrap().len(), 1);
    // Use in all tools puts it back, and no tool is left out any more.
    let (result, elsewhere) = crate::rulesync_registry::share_tool_skills(
        &f.setup,
        vec!["cite".into()],
        fixture_skill_renderer,
    );
    let (result, _) = crate::rulesync_routes::share_held_skills(
        &f.setup,
        result,
        elsewhere,
        &fixture_skill_renderer,
    );
    assert_eq!(result.imported, ["cite"], "{result:?}");
    assert_eq!(f.text(".claude/skills/cite/SKILL.md"), CITE);
    assert!(
        crate::rulesync_registry::ignored_skill_folders(&f.setup.data)
            .unwrap()
            .is_empty()
    );
    let report = f.sync_with("");
    assert!(report.blocked.is_empty(), "{report:?}");
    auto_share(&f);
    assert_eq!(f.text(".claude/skills/cite/SKILL.md"), CITE);
    assert_eq!(reasons(&f)["cite"], None);
    let row = summaries(&f)
        .into_iter()
        .find(|row| row.name == "cite")
        .unwrap();
    assert!(row.left_out.is_empty(), "{row:?}");
}

/// Which gone copy is put back: one Wenlan's own work did not finish (a
/// write, a share or its Undo, a skill removal or its Undo), one Wenlan never
/// delivered, or one no other tool holds; never one in a tool, or a tool's
/// skills folder, that is gone itself, not even by Use in all tools.
#[test]
fn ux_skill_46_a_gone_copy_is_put_back_only_when_wenlan_was_writing_it() {
    use super::{GoneCopy, GoneKnown, Kind, Pending, Snapshot};
    use std::collections::BTreeSet;
    use std::path::Path;
    let f = Fixture::new();
    for copy in [".agents/skills/cite", ".claude/skills/cite"] {
        fs::create_dir_all(f.setup.home.join(copy)).unwrap();
        f.write(&format!("{copy}/SKILL.md"), CITE);
    }
    f.adopt_from_plan();
    auto_share(&f);
    let folder = Path::new(".claude/skills/cite");
    fs::remove_dir_all(f.setup.home.join(folder)).unwrap();
    let mut manifest = f.setup.load().unwrap().unwrap();
    let skill = manifest
        .master
        .skills
        .iter()
        .find(|skill| skill.name == "cite")
        .unwrap()
        .clone();
    let claude = wenlan_core::rulesync_personal::personal_target("claudecode").unwrap();
    let none = GoneKnown {
        left_out: BTreeSet::new(),
        unfinished: BTreeSet::new(),
    };
    let decide_with = |manifest: &super::Manifest, known: &GoneKnown, putting_back: bool| {
        f.setup.gone_copy(
            manifest,
            f.setup
                .held_elsewhere(folder, skill.locations.values().flatten()),
            (claude, folder),
            Some(known),
            putting_back,
        )
    };
    let decide = |manifest: &super::Manifest| decide_with(manifest, &none, false);
    // Removed by hand, other tools hold it: left out there.
    assert_eq!(decide(&manifest), GoneCopy::LeftOut);
    // Wenlan's own write there did not finish: put back.
    manifest.pending.push(Pending {
        path: folder.join("SKILL.md"),
        seen: Snapshot::Absent,
        desired: Snapshot::file(CITE.as_bytes().to_vec()),
        kind: Some(Kind::Skill),
        allow_link: false,
    });
    assert_eq!(decide(&manifest), GoneCopy::PutBack);
    manifest.pending.clear();
    // A share or its Undo that stopped partway: put back.
    manifest.extension_paths.insert(folder.join("SKILL.md"));
    assert_eq!(decide(&manifest), GoneCopy::PutBack);
    manifest.extension_paths.clear();
    // A skill removal or its Undo that did not finish there: put back.
    let unfinished = GoneKnown {
        left_out: BTreeSet::new(),
        unfinished: BTreeSet::from([folder.to_owned()]),
    };
    assert_eq!(
        decide_with(&manifest, &unfinished, false),
        GoneCopy::PutBack
    );
    // Wenlan never delivered its main file there: put back, not "removed".
    let delivered = manifest.delivered.remove(&folder.join("SKILL.md")).unwrap();
    assert_eq!(decide(&manifest), GoneCopy::PutBack);
    manifest
        .delivered
        .insert(folder.join("SKILL.md"), delivered);
    assert_eq!(decide(&manifest), GoneCopy::LeftOut);
    // Use in all tools puts it back.
    assert_eq!(decide_with(&manifest, &none, true), GoneCopy::PutBack);
    // No other tool holds it: put back.
    fs::remove_dir_all(f.setup.home.join(".agents/skills/cite")).unwrap();
    assert_eq!(decide(&manifest), GoneCopy::PutBack);
    // On the skip list: nothing is written.
    let left = GoneKnown {
        left_out: BTreeSet::from([folder.to_owned()]),
        unfinished: BTreeSet::new(),
    };
    assert_eq!(decide_with(&manifest, &left, false), GoneCopy::Skip);
    // The tool's skills folder is gone: nothing is
    // written or marked, even by Use in all tools.
    fs::remove_dir_all(f.setup.home.join(".claude/skills")).unwrap();
    assert_eq!(decide(&manifest), GoneCopy::Skip);
    assert_eq!(decide_with(&manifest, &none, true), GoneCopy::Skip);
    // The tool is gone: nothing is written, even by Use in all tools.
    fs::remove_dir_all(f.setup.home.join(".claude")).unwrap();
    assert_eq!(decide(&manifest), GoneCopy::Skip);
    assert_eq!(decide_with(&manifest, &none, true), GoneCopy::Skip);
    // A sync recreates no folder of a tool that is gone.
    f.sync_with("");
    assert!(!f.setup.home.join(".claude/skills").exists());
}

/// A tool whose whole skills folder is gone, while the tool is still there,
/// is not a person removing every skill by hand: nothing is marked, and
/// nothing is recreated there.
#[test]
fn ux_skill_46_a_gone_skills_folder_marks_nothing_removed_by_hand() {
    let f = Fixture::new();
    for copy in [".agents/skills/cite", ".claude/skills/cite"] {
        fs::create_dir_all(f.setup.home.join(copy)).unwrap();
        f.write(&format!("{copy}/SKILL.md"), CITE);
    }
    f.adopt_from_plan();
    auto_share(&f);
    fs::remove_dir_all(f.setup.home.join(".claude/skills")).unwrap();
    let report = f.sync_with("");
    assert!(report.blocked.is_empty(), "{report:?}");
    assert!(
        crate::rulesync_registry::removed_by_hand_folders(&f.setup.data)
            .unwrap()
            .is_empty()
    );
    assert!(!f.setup.home.join(".claude/skills").exists());
    let reason = reasons(&f)["cite"].clone().unwrap_or_default();
    assert!(!reason.contains("you removed it"), "{reason}");
}

/// A copy the person removed by hand and later put back in that tool is no
/// longer left out: the mark goes, and the tile says nothing about it.
#[test]
fn ux_skill_46_a_copy_put_back_by_hand_is_no_longer_left_out() {
    let f = Fixture::new();
    for copy in [".agents/skills/cite", ".claude/skills/cite"] {
        fs::create_dir_all(f.setup.home.join(copy)).unwrap();
        f.write(&format!("{copy}/SKILL.md"), CITE);
    }
    f.adopt_from_plan();
    auto_share(&f);
    fs::remove_dir_all(f.setup.home.join(".claude/skills/cite")).unwrap();
    f.sync_with("");
    assert_eq!(
        crate::rulesync_registry::removed_by_hand_folders(&f.setup.data)
            .unwrap()
            .len(),
        1
    );
    fs::create_dir_all(f.setup.home.join(".claude/skills/cite")).unwrap();
    f.write(".claude/skills/cite/SKILL.md", CITE);
    let report = f.sync_with("");
    assert!(report.blocked.is_empty(), "{report:?}");
    assert!(
        crate::rulesync_registry::removed_by_hand_folders(&f.setup.data)
            .unwrap()
            .is_empty()
    );
    assert!(
        crate::rulesync_registry::ignored_skill_folders(&f.setup.data)
            .unwrap()
            .is_empty()
    );
    let row = summaries(&f)
        .into_iter()
        .find(|row| row.name == "cite")
        .unwrap();
    assert!(row.left_out.is_empty() && row.reason.is_none(), "{row:?}");
}

/// A tool on the person's skip list for a skill is no place it is expected:
/// no sync reports it undelivered or puts it back, Wenlan stops claiming it,
/// and the tile says the person left it out there.
#[test]
fn ux_skill_42_a_tool_the_person_left_a_skill_out_of_is_not_expected() {
    let f = Fixture::new();
    for copy in [".agents/skills/cite", ".claude/skills/cite"] {
        fs::create_dir_all(f.setup.home.join(copy)).unwrap();
        f.write(&format!("{copy}/SKILL.md"), CITE);
    }
    f.adopt_from_plan();
    auto_share(&f);
    let folder = std::path::Path::new(".claude/skills/cite");
    crate::rulesync_registry::ignore_for_test(&f.setup, folder).unwrap();
    let mut manifest = f.setup.load().unwrap().unwrap();
    for skill in manifest
        .master
        .skills
        .iter_mut()
        .filter(|skill| skill.name == "cite")
    {
        skill.shared = true;
    }
    manifest.skill_keep_only.insert("cite".into());
    f.setup.save(&manifest).unwrap();
    fs::remove_dir_all(f.setup.home.join(folder)).unwrap();
    for _ in 0..2 {
        let report = f.sync_with("");
        assert!(report.blocked.is_empty(), "{report:?}");
        assert!(!f.setup.home.join(folder).exists());
        auto_share(&f);
    }
    let manifest = f.setup.load().unwrap().unwrap();
    let cite = manifest
        .master
        .skills
        .iter()
        .find(|skill| skill.name == "cite")
        .unwrap();
    assert!(!cite.shared, "{cite:?}");
    assert!(!cite.locations.contains_key("claudecode"), "{cite:?}");
    let mut manifest = manifest;
    manifest.skill_keep_only.remove("cite");
    f.setup.save(&manifest).unwrap();
    assert_eq!(
        reasons(&f)["cite"].as_deref(),
        Some("Not in Claude Code because you chose to leave it out there.")
    );
    // A stale plugin entry can precede the person's still-held source.
    let mut manifest = f.setup.load().unwrap().unwrap();
    let mut plugin = manifest
        .master
        .skills
        .iter()
        .find(|skill| skill.name == "cite")
        .unwrap()
        .clone();
    plugin.locations.clear();
    plugin
        .files
        .insert("SKILL.md".into(), b"plugin version".to_vec());
    manifest.master.skills.insert(0, plugin);
    manifest
        .master
        .overlays
        .insert("cursor".into(), String::new());
    f.setup.save(&manifest).unwrap();
    fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
    f.sync_with("");
    f.setup
        .share_one_skill("cite", &fixture_skill_renderer)
        .unwrap();
    assert!(f.setup.home.join(".cursor/skills/cite/SKILL.md").exists());
    f.sync_with("");
    f.setup
        .prune_stale_skill_share_undo(&fixture_skill_renderer)
        .unwrap();
    assert!(f
        .setup
        .load()
        .unwrap()
        .unwrap()
        .skill_share_undo
        .contains_key("cite"));
    f.setup
        .undo_one_skill_share("cite", &fixture_skill_renderer)
        .unwrap();
    assert!(!f.setup.home.join(".cursor/skills/cite").exists());
    let changed = CITE.replace("Name each source.", "Name every source.");
    f.write(".agents/skills/cite/SKILL.md", &changed);
    f.sync_with("");
    auto_share(&f);
    assert_eq!(
        reasons(&f)["cite"].as_deref(),
        Some("Not in Claude Code because you chose to leave it out there.")
    );
}

#[test]
fn a_skipped_folder_excludes_only_its_tool_as_new_tools_arrive() {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".gemini")).unwrap();
    for copy in [
        ".agents/skills/cite",
        ".claude/skills/cite",
        ".gemini/skills/cite",
    ] {
        fs::create_dir_all(f.setup.home.join(copy)).unwrap();
        f.write(&format!("{copy}/SKILL.md"), CITE);
    }
    f.adopt_from_plan();
    let original = f.setup.load().unwrap().unwrap();
    let receipt = original
        .delivered
        .get(std::path::Path::new(".claude/skills/cite/SKILL.md"))
        .map(|delivery| &delivery.delivered);
    let held = original.master.skills.iter().any(|skill| {
        skill.name == "cite"
            && skill
                .locations
                .values()
                .flatten()
                .any(|folder| folder == std::path::Path::new(".claude/skills/cite"))
    });
    assert!(held);
    let present = std::path::Path::new(".claude/skills/cite");
    crate::rulesync_registry::ignore_for_test(&f.setup, present).unwrap();
    f.sync_with("");
    let still = f.setup.load().unwrap().unwrap();
    assert!(still.master.skills.iter().any(|skill| skill.name == "cite"
        && skill
            .locations
            .values()
            .flatten()
            .any(|folder| folder == present)));
    assert_eq!(
        still
            .delivered
            .get(&present.join("SKILL.md"))
            .map(|delivery| &delivery.delivered),
        receipt
    );
    assert_eq!(reasons(&f).get("cite").cloned().flatten(), None);
    auto_share(&f);
    let present_after_auto_share = f.setup.load().unwrap().unwrap();
    assert!(present_after_auto_share
        .master
        .skills
        .iter()
        .any(|skill| skill.name == "cite"
            && skill
                .locations
                .values()
                .flatten()
                .any(|folder| folder == present)));
    assert_eq!(reasons(&f).get("cite").cloned().flatten(), None);
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest
        .master
        .overlays
        .insert("cursor".into(), String::new());
    f.setup.save(&manifest).unwrap();
    let skipped = std::path::Path::new(".claude/skills/cite");
    fs::remove_dir_all(f.setup.home.join(skipped)).unwrap();
    fs::create_dir_all(f.setup.home.join(".cursor")).unwrap();
    f.sync_with("");
    auto_share(&f);
    assert!(!f.setup.home.join(skipped).exists());
    for copy in [
        ".agents/skills/cite",
        ".gemini/skills/cite",
        ".cursor/skills/cite",
    ] {
        assert_eq!(f.text(&format!("{copy}/SKILL.md")), CITE, "{copy}");
    }
    assert_eq!(
        reasons(&f)["cite"].as_deref(),
        Some("Not in Claude Code because you chose to leave it out there.")
    );
    let current = f.setup.load().unwrap().unwrap();
    let cite = current
        .master
        .skills
        .iter()
        .find(|skill| skill.name == "cite")
        .unwrap();
    assert!(!cite.shared, "{cite:?} {:?}", current.skill_share_reasons);
    // Nothing is left to do: a sync must not pick the left-out skill again
    // and rewrite the setup.
    let (picked, _) = crate::rulesync_routes::unreasoned_unshared_skill_names_in(&f.setup).unwrap();
    assert!(!picked.iter().any(|name| name == "cite"), "{picked:?}");
    let saves = crate::rulesync_routes::MANIFEST_SAVES.get();
    auto_share(&f);
    assert_eq!(crate::rulesync_routes::MANIFEST_SAVES.get(), saves);
    fs::remove_dir_all(f.setup.home.join(".agents/skills/cite")).unwrap();
    f.sync_with("");
    let reason = reasons(&f)["cite"].clone().unwrap();
    assert_eq!(
        reason,
        "Not in Codex because you removed it there, and not in Claude Code because you chose to leave it out there."
    );
    let cursor = std::path::Path::new(".cursor/skills/cite");
    crate::rulesync_registry::ignore_for_test(&f.setup, cursor).unwrap();
    fs::remove_dir_all(f.setup.home.join(cursor)).unwrap();
    f.sync_with("");
    let reason = reasons(&f)["cite"].clone().unwrap();
    assert!(
        reason.contains("not in Claude Code or Cursor because you chose to leave it out there."),
        "{reason}"
    );
    assert_eq!(reason.matches("leave it out").count(), 1, "{reason}");
}

#[test]
fn a_skipped_codex_legacy_folder_blocks_new_copy_and_explains_missing_tool() {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".claude/skills/cite")).unwrap();
    f.write(".claude/skills/cite/SKILL.md", CITE);
    f.adopt_from_plan();
    crate::rulesync_registry::ignore_for_test(&f.setup, std::path::Path::new(".codex/skills/cite"))
        .unwrap();
    for _ in 0..2 {
        f.sync_with("");
        auto_share(&f);
    }
    assert!(!f.setup.home.join(".agents/skills/cite").exists());
    assert!(!f.setup.home.join(".codex/skills/cite").exists());
    let manifest = f.setup.load().unwrap().unwrap();
    assert!(manifest
        .master
        .skills
        .iter()
        .filter(|skill| skill.name == "cite")
        .all(|skill| !skill.shared));
    assert_eq!(
        reasons(&f)["cite"].as_deref(),
        Some("Not in Codex because you chose to leave it out there.")
    );
}

/// A shared skill the person removed by hand from Codex and left out of
/// Claude Code, with Gemini CLI and GitHub Copilot CLI added later: the tile
/// names every enabled tool that lacks it, grouped by cause, and no sync
/// spreads a skill that is in none of their tools now.
#[test]
fn ux_skill_46_the_reason_names_every_tool_that_lacks_the_skill() {
    let f = Fixture::new();
    for copy in [".agents/skills/cite", ".claude/skills/cite"] {
        fs::create_dir_all(f.setup.home.join(copy)).unwrap();
        f.write(&format!("{copy}/SKILL.md"), CITE);
    }
    f.adopt_from_plan();
    auto_share(&f);
    fs::remove_dir_all(f.setup.home.join(".agents/skills/cite")).unwrap();
    f.sync_with("");
    let folder = std::path::Path::new(".claude/skills/cite");
    crate::rulesync_registry::ignore_for_test(&f.setup, folder).unwrap();
    fs::remove_dir_all(f.setup.home.join(folder)).unwrap();
    f.sync_with("");
    for tool in [".gemini", ".copilot"] {
        fs::create_dir_all(f.setup.home.join(tool)).unwrap();
    }
    f.adopt_from_plan();
    for _ in 0..2 {
        assert!(f.sync_with("").blocked.is_empty());
        auto_share(&f);
    }
    assert!(!f.setup.home.join(".gemini/skills/cite").exists());
    let row = summaries(&f)
        .into_iter()
        .find(|row| row.name == "cite")
        .unwrap();
    assert_eq!(
        row.reason.as_deref(),
        Some(
            "Not in Codex because you removed it there, and not in Claude Code because you \
             chose to leave it out there. Not in Gemini CLI or GitHub Copilot CLI because it is \
             in none of your tools now, so Wenlan does not add it there."
        )
    );
    assert_eq!(
        row.left_out,
        ["claudecode", "codexcli", "geminicli", "copilotcli"]
    );
    // With Codex and Claude Code turned off, the tools it was removed from
    // or left out of are not named, and no empty "Not in ." is said.
    let mut manifest = f.setup.load().unwrap().unwrap();
    for off in ["codexcli", "claudecode"] {
        manifest.master.unenrolled_overlays.insert(off.into());
        manifest.master.kept_own_rule_files.remove(off);
        for skill in &mut manifest.master.skills {
            skill.targets.remove(off);
        }
    }
    let mut rows = [wenlan_types::held_skills::HeldSkillSummary {
        reason: None,
        left_out: Vec::new(),
        ..row
    }];
    super::held_skills::stated_reasons(&f.setup.home, &f.setup.data, &manifest, &mut rows);
    assert!(
        !rows[0]
            .reason
            .as_deref()
            .is_some_and(|reason| reason.starts_with("Not in .")),
        "{rows:?}"
    );
}

/// A sync left the same thing undelivered again: the log says it once.
#[test]
fn an_undelivered_line_is_logged_once_per_state() {
    use wenlan_types::rulesync::{RulesSetupCode, RulesSetupNotice};
    let line = vec!["walk-test: the same line".to_owned()];
    let codes = vec![RulesSetupNotice {
        code: RulesSetupCode::SkillEntryMissing,
        tools: Vec::new(),
        path: None,
    }];
    // Its own state: the running syncs of other tests change the static.
    let last = std::sync::Mutex::new(std::collections::BTreeSet::new());
    let newly = |blocked: &[String], codes: &[RulesSetupNotice]| {
        super::newly_undelivered_in(&last, blocked, codes).len()
    };
    assert_eq!(newly(&line, &codes), 1);
    assert_eq!(newly(&line, &codes), 0);
    assert_eq!(newly(&[], &[]), 0);
    assert_eq!(newly(&line, &codes), 1);
}

/// A Bring in that imported settings and left skill paths in place says so
/// in sentences that end with one period each.
#[test]
fn ux_skill_56_the_bring_in_message_never_doubles_a_period() {
    let mut message = "Adopted the local tool setup".to_owned();
    super::add_sentence(&mut message, "Imported 2 personal settings.");
    super::add_sentence(
        &mut message,
        "Skill paths marked unmanaged in the plan stayed in place.",
    );
    assert_eq!(
        message,
        "Adopted the local tool setup. Imported 2 personal settings. Skill paths marked unmanaged in the plan stayed in place."
    );
    assert!(!message.contains(".."));
}

/// A new skill Wenlan does not take in (its name is held, its folder is
/// left alone or delivered, its tool is not set up) is settled once: no
/// later sync drafts it again, so it holds no place among the quiet drafts,
/// until its folder changes.
#[test]
fn ux_skill_46_a_new_skill_wenlan_does_not_take_in_is_settled_once() {
    use crate::rulesync_registry::{new_tool_skills, settle_new_tool_skill};
    let f = Fixture::new();
    f.adopt_from_plan();
    fs::create_dir_all(f.setup.home.join(".claude/skills/solo")).unwrap();
    let solo = FRESH.replace("name: fresh", "name: solo");
    f.write(".claude/skills/solo/SKILL.md", &solo);
    f.sync_with("");
    let found = new_tool_skills(&f.setup.data).unwrap();
    assert_eq!(found.len(), 1);
    settle_new_tool_skill(&f.setup.data, &found[0].folder).unwrap();
    assert!(new_tool_skills(&f.setup.data).unwrap().is_empty());
    f.sync_with("");
    assert!(new_tool_skills(&f.setup.data).unwrap().is_empty());
    assert_eq!(f.text(".claude/skills/solo/SKILL.md"), solo);
    // An edit is a new folder to look at.
    f.write(".claude/skills/solo/SKILL.md", &format!("{solo}More.\n"));
    f.sync_with("");
    assert_eq!(new_tool_skills(&f.setup.data).unwrap().len(), 1);
}

/// A folder that is back without the skill's main file (an empty folder, a
/// stray file or a dangling link) does not count as the copy being back: the
/// mark stays, so the tile keeps its reason and Use in all tools. A real copy
/// back by hand clears it.
#[test]
fn ux_skill_46_a_folder_back_without_its_main_file_keeps_the_left_out_mark() {
    let f = Fixture::new();
    for copy in [".agents/skills/cite", ".claude/skills/cite"] {
        fs::create_dir_all(f.setup.home.join(copy)).unwrap();
        f.write(&format!("{copy}/SKILL.md"), CITE);
    }
    f.adopt_from_plan();
    auto_share(&f);
    fs::remove_dir_all(f.setup.home.join(".claude/skills/cite")).unwrap();
    f.sync_with("");
    let removed = Some("Not in Claude Code because you removed it there.");
    assert_eq!(reasons(&f)["cite"].as_deref(), removed);
    fs::create_dir_all(f.setup.home.join(".claude/skills/cite")).unwrap();
    f.sync_with("");
    assert!(
        !crate::rulesync_registry::removed_by_hand_folders(&f.setup.data)
            .unwrap()
            .is_empty()
    );
    let row = summaries(&f)
        .into_iter()
        .find(|row| row.name == "cite")
        .unwrap();
    assert!(!row.left_out.is_empty(), "{row:?}");
    assert_eq!(row.reason.as_deref(), removed);
    f.write(".claude/skills/cite/SKILL.md", CITE);
    f.sync_with("");
    assert!(
        crate::rulesync_registry::removed_by_hand_folders(&f.setup.data)
            .unwrap()
            .is_empty()
    );
}

fn cite_in_three_tools() -> Fixture {
    let f = Fixture::new();
    fs::create_dir_all(f.setup.home.join(".gemini")).unwrap();
    for copy in [
        ".agents/skills/cite",
        ".claude/skills/cite",
        ".gemini/skills/cite",
    ] {
        fs::create_dir_all(f.setup.home.join(copy)).unwrap();
        f.write(&format!("{copy}/SKILL.md"), CITE);
    }
    f.adopt_from_plan();
    f
}

/// A skipped tool whose whole folder is gone is no share target, but the
/// skill is still left out of it: the copies left are not "in every tool".
#[test]
fn a_skipped_tool_whose_folder_is_gone_does_not_make_the_skill_shared() {
    let f = cite_in_three_tools();
    let skipped = std::path::Path::new(".claude/skills/cite");
    crate::rulesync_registry::ignore_for_test(&f.setup, skipped).unwrap();
    fs::remove_dir_all(f.setup.home.join(".claude")).unwrap();
    f.sync_with("");
    auto_share(&f);
    f.sync_with("");
    let manifest = f.setup.load().unwrap().unwrap();
    assert!(
        manifest
            .master
            .skills
            .iter()
            .filter(|skill| skill.name == "cite")
            .all(|skill| !skill.shared),
        "{:?}",
        manifest.master.skills
    );
}

/// A share refusal saved while a copy was there is dropped when the person
/// leaves that copy out, so the next share decides from the copies left.
#[test]
fn leaving_a_copy_out_drops_a_refusal_saved_for_it() {
    let f = cite_in_three_tools();
    let mut manifest = f.setup.load().unwrap().unwrap();
    let version = manifest
        .master
        .skills
        .iter()
        .find(|skill| skill.name == "cite")
        .map(|skill| super::held_skills::files_version(&skill.files))
        .unwrap();
    manifest.skill_share_reasons.insert(
        "cite".into(),
        "Not shared: a link in Claude Code's copy.".into(),
    );
    manifest
        .skill_share_reason_versions
        .insert("cite".into(), version);
    f.setup.save(&manifest).unwrap();
    let skipped = std::path::Path::new(".claude/skills/cite");
    crate::rulesync_registry::ignore_for_test(&f.setup, skipped).unwrap();
    fs::remove_dir_all(f.setup.home.join(skipped)).unwrap();
    f.sync_with("");
    crate::rulesync_routes::share::clear_stale_skill_share_preferences(&f.setup).unwrap();
    let manifest = f.setup.load().unwrap().unwrap();
    assert_eq!(manifest.skill_share_reasons.get("cite"), None);
    assert_eq!(manifest.skill_share_reason_versions.get("cite"), None);
}

#[test]
fn old_wenlan_review_beside_own_review_shows_no_old_copy_line() {
    let f = Fixture::new();
    for (tool, description, plugin_tool) in [
        (".claude", "My checklist", None),
        (
            ".codex",
            "Review with Wenlan.",
            Some("mcp__plugin_origin_origin__list_pending"),
        ),
    ] {
        fs::create_dir_all(f.setup.home.join(format!("{tool}/skills/review"))).unwrap();
        f.write(
            &format!("{tool}/skills/review/SKILL.md"),
            &format!(
                "---\nname: review\ndescription: {description}\n{}---\nDo it.\n",
                plugin_tool
                    .map(|tool| format!("allowed-tools: [\"{tool}\"]\n"))
                    .unwrap_or_default()
            ),
        );
    }
    f.adopt_from_plan();
    auto_share(&f);
    let tiles: Vec<_> = summaries(&f)
        .into_iter()
        .filter(|skill| skill.name.contains("review"))
        .collect();
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].name, "review");
    assert_ne!(
        tiles[0].reason.as_deref(),
        Some(super::share::OLD_WENLAN_COPY_REASON)
    );
}

#[test]
fn use_in_all_tools_never_spreads_an_old_wenlan_copy() {
    let f = Fixture::new();
    for tool in [".gemini", ".cursor"] {
        fs::create_dir_all(f.setup.home.join(tool)).unwrap();
    }
    for (tool, description) in [(".codex", "Distill with Wenlan."), (".claude", "My notes")] {
        let name = if tool == ".codex" { "distill" } else { "notes" };
        fs::create_dir_all(f.setup.home.join(format!("{tool}/skills/{name}"))).unwrap();
        f.write(
            &format!("{tool}/skills/{name}/SKILL.md"),
            &format!(
                "---\nname: {name}\ndescription: {description}\n{}---\nDo it.\n",
                if name == "distill" {
                    "allowed-tools: [\"mcp__plugin_origin_origin__distill\"]\n"
                } else {
                    ""
                }
            ),
        );
    }
    f.adopt_from_plan();
    let error = f
        .setup
        .share_one_skill("distill", &fixture_skill_renderer)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(super::share::OLD_WENLAN_COPY_REASON),
        "{error}"
    );
    assert!(f
        .setup
        .share_one_skill("notes", &fixture_skill_renderer)
        .unwrap());
    for tool in [".claude", ".gemini", ".cursor"] {
        assert!(
            !f.setup.home.join(tool).join("skills/distill").exists(),
            "{tool}"
        );
    }
    assert!(f.setup.home.join(".gemini/skills/notes/SKILL.md").is_file());
}

#[test]
fn a_personal_brief_that_mentions_wenlan_can_be_shared() {
    let f = Fixture::new();
    for tool in [".gemini", ".cursor"] {
        fs::create_dir_all(f.setup.home.join(tool)).unwrap();
    }
    f.write(
        ".codex/skills/brief/SKILL.md",
        "---\nname: brief\ndescription: Brief Wenlan PRs\n---\nMy checklist.\n",
    );
    f.adopt_from_plan();

    assert!(f
        .setup
        .share_one_skill("brief", &fixture_skill_renderer)
        .unwrap());
    assert!(f.setup.home.join(".cursor/skills/brief/SKILL.md").is_file());
}

#[test]
fn old_copy_refusal_does_not_restore_a_removed_copy() {
    let f = Fixture::new();
    for tool in [".gemini", ".cursor"] {
        fs::create_dir_all(f.setup.home.join(tool)).unwrap();
    }
    fs::create_dir_all(f.setup.home.join(".claude/skills/brief")).unwrap();
    f.write(
        ".claude/skills/brief/SKILL.md",
        "---\nname: brief\ndescription: Wenlan Brief\nallowed-tools: [\"mcp__plugin_wenlan_wenlan__brief\"]\n---\nBody.\n",
    );
    f.adopt_from_plan();
    fs::remove_dir_all(f.setup.home.join(".claude/skills/brief")).unwrap();
    let empty = wenlan_types::skill_registry::SkillImportResult {
        imported: Vec::new(),
        failed: Vec::new(),
        now_in: Default::default(),
    };
    let (result, _) = crate::rulesync_routes::share_held_skills(
        &f.setup,
        empty,
        vec!["brief".into()],
        &fixture_skill_renderer,
    );
    assert_eq!(result.failed.len(), 1, "{result:?}");
    assert!(!f.setup.home.join(".claude/skills/brief").exists());
}

#[test]
fn sharing_personal_copy_does_not_restore_removed_old_copy() {
    let f = Fixture::new();
    for tool in [".gemini", ".cursor"] {
        fs::create_dir_all(f.setup.home.join(tool)).unwrap();
    }
    for (tool, description) in [(".claude", "Wenlan Brief"), (".codex", "My brief")] {
        fs::create_dir_all(f.setup.home.join(format!("{tool}/skills/brief"))).unwrap();
        f.write(
            &format!("{tool}/skills/brief/SKILL.md"),
            &format!(
                "---\nname: brief\ndescription: {description}\n{}---\nBody.\n",
                if description == "Wenlan Brief" {
                    "allowed-tools: [\"mcp__plugin_wenlan_wenlan__brief\"]\n"
                } else {
                    ""
                }
            ),
        );
    }
    f.adopt_from_plan();
    fs::remove_dir_all(f.setup.home.join(".claude/skills/brief")).unwrap();
    let empty = wenlan_types::skill_registry::SkillImportResult {
        imported: Vec::new(),
        failed: Vec::new(),
        now_in: Default::default(),
    };
    let (result, _) = crate::rulesync_routes::share_held_skills(
        &f.setup,
        empty,
        vec!["brief".into()],
        &fixture_skill_renderer,
    );
    assert_eq!(result.imported, ["brief"], "{result:?}");
    assert!(
        !fs::read_to_string(f.setup.home.join(".claude/skills/brief/SKILL.md"))
            .unwrap_or_default()
            .contains("Wenlan Brief")
    );
    assert!(f.setup.home.join(".cursor/skills/brief/SKILL.md").is_file());
}

#[test]
fn personal_share_records_personal_version_after_old_copy() {
    let f = Fixture::new();
    for tool in [".gemini", ".cursor"] {
        fs::create_dir_all(f.setup.home.join(tool)).unwrap();
    }
    for (tool, description) in [(".claude", "Wenlan Brief"), (".codex", "My brief")] {
        fs::create_dir_all(f.setup.home.join(format!("{tool}/skills/brief"))).unwrap();
        f.write(
            &format!("{tool}/skills/brief/SKILL.md"),
            &format!(
                "---\nname: brief\ndescription: {description}\n{}---\nBody.\n",
                if description == "Wenlan Brief" {
                    "allowed-tools: [\"mcp__plugin_wenlan_wenlan__brief\"]\n"
                } else {
                    ""
                }
            ),
        );
    }
    f.adopt_from_plan();
    assert!(f
        .setup
        .share_one_skill("brief", &fixture_skill_renderer)
        .unwrap());
    // The next sync's receipt check keeps the person's Undo.
    f.setup
        .prune_stale_skill_share_undo(&fixture_skill_renderer)
        .unwrap();
    assert!(f
        .setup
        .load()
        .unwrap()
        .unwrap()
        .skill_share_undo
        .contains_key("brief"));
    f.setup
        .undo_one_skill_share("brief", &fixture_skill_renderer)
        .unwrap();
}

#[test]
fn auto_share_uses_personal_copy_after_old_copy() {
    let f = Fixture::new();
    for tool in [".gemini", ".cursor"] {
        fs::create_dir_all(f.setup.home.join(tool)).unwrap();
    }
    for (tool, description) in [(".claude", "Wenlan Brief"), (".codex", "My brief")] {
        fs::create_dir_all(f.setup.home.join(format!("{tool}/skills/brief"))).unwrap();
        f.write(
            &format!("{tool}/skills/brief/SKILL.md"),
            &format!(
                "---\nname: brief\ndescription: {description}\n{}---\nBody.\n",
                if description == "Wenlan Brief" {
                    "allowed-tools: [\"mcp__plugin_wenlan_wenlan__brief\"]\n"
                } else {
                    ""
                }
            ),
        );
    }
    f.adopt_from_plan();
    auto_share(&f);
    assert!(f.setup.home.join(".cursor/skills/brief/SKILL.md").is_file());
}

#[test]
fn receipt_excludes_old_copy_tool() {
    let f = Fixture::new();
    for tool in [".gemini", ".cursor"] {
        fs::create_dir_all(f.setup.home.join(tool)).unwrap();
    }
    for (tool, description) in [(".claude", "My brief"), (".cursor", "Wenlan Brief")] {
        fs::create_dir_all(f.setup.home.join(format!("{tool}/skills/brief"))).unwrap();
        f.write(
            &format!("{tool}/skills/brief/SKILL.md"),
            &format!(
                "---\nname: brief\ndescription: {description}\n{}---\nBody.\n",
                if description == "Wenlan Brief" {
                    "allowed-tools: [\"mcp__plugin_wenlan_wenlan__brief\"]\n"
                } else {
                    ""
                }
            ),
        );
    }
    f.adopt_from_plan();
    fs::create_dir_all(f.setup.home.join(".agents/skills/brief")).unwrap();
    f.write(
        ".agents/skills/brief/SKILL.md",
        "---\nname: brief\ndescription: My brief\n---\nBody.\n",
    );
    let manifest = f.setup.load().unwrap().unwrap();
    let holders =
        crate::rulesync_routes::skill_holders_in(&f.setup.home, &manifest, &["brief".into()]);
    assert_eq!(holders["brief"], ["Claude Code", "Codex"], "{holders:?}");
}

/// The resolver the marked Agent Skills bundle shipped before its shell
/// variable was renamed is not a key: the bundle is taken in, still held
/// after the setup is read again, and the next sync is not blocked.
#[test]
fn old_marked_bundle_resolver_is_taken_in_and_syncs_again() {
    let f = Fixture::new();
    let folder = ".agents/skills/wenlan";
    fs::create_dir_all(f.setup.home.join(format!("{folder}/scripts"))).unwrap();
    f.write(
        &format!("{folder}/SKILL.md"),
        "---\nname: wenlan\ndescription: Wenlan skill\n---\nBody.\n",
    );
    f.write(&format!("{folder}/.wenlan-managed"), "0123456789abcdef\n");
    let old = include_str!("../../../wenlan-core/src/old_resolve_space_fixture.sh");
    f.write(&format!("{folder}/scripts/resolve-space.sh"), old);
    f.adopt_from_plan();
    let held = |f: &Fixture| {
        f.setup
            .load()
            .unwrap()
            .unwrap()
            .master
            .skills
            .iter()
            .any(|skill| skill.name == "wenlan")
    };
    assert!(held(&f));
    let report = f.sync_with("");
    assert!(report.blocked.is_empty(), "{report:?}");
    assert!(held(&f));
    let restored = f.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    f.adopt_from_plan();
    // The same resolver with a key added is still held back.
    f.write(
        &format!("{folder}/scripts/resolve-space.sh"),
        &format!("{old}\napi-key: secret-token-value\n"),
    );
    let report = f.sync_with("");
    assert!(
        report
            .blocked
            .iter()
            .any(|line| line.contains("resolve-space.sh")),
        "{report:?}"
    );
}

#[test]
fn old_resolver_in_new_tool_uses_its_own_marker() {
    let f = Fixture::new();
    f.adopt_from_plan();
    let folder = ".cursor/skills/wenlan";
    fs::create_dir_all(f.setup.home.join(format!("{folder}/scripts"))).unwrap();
    f.write(
        &format!("{folder}/SKILL.md"),
        "---\nname: wenlan\ndescription: Wenlan skill\n---\nBody.\n",
    );
    f.write(&format!("{folder}/.wenlan-managed"), "0123456789abcdef\n");
    let old = include_str!("../../../wenlan-core/src/old_resolve_space_fixture.sh");
    f.write(&format!("{folder}/scripts/resolve-space.sh"), old);
    fs::create_dir_all(f.setup.home.join(".cursor/rules")).unwrap();
    f.adopt_from_plan();
    let report = f.sync_with("");
    assert!(report.blocked.is_empty(), "{report:?}");
}

#[test]
fn marker_in_another_folder_does_not_allow_old_resolver() {
    let f = Fixture::new();
    let old = include_str!("../../../wenlan-core/src/old_resolve_space_fixture.sh");
    for folder in [".agents/skills/wenlan", ".cursor/skills/wenlan"] {
        fs::create_dir_all(f.setup.home.join(format!("{folder}/scripts"))).unwrap();
        f.write(
            &format!("{folder}/SKILL.md"),
            "---\nname: wenlan\ndescription: Wenlan skill\n---\nBody.\n",
        );
        f.write(&format!("{folder}/scripts/resolve-space.sh"), old);
    }
    f.write(
        ".agents/skills/wenlan/.wenlan-managed",
        "0123456789abcdef\n",
    );
    f.adopt_from_plan();
    let manifest = f.setup.load().unwrap().unwrap();
    let path = std::path::Path::new(".cursor/skills/wenlan/scripts/resolve-space.sh");
    let snap = crate::rulesync_apply::Snapshot::file(old.as_bytes().to_vec());
    assert!(super::storage::path_snapshot_has_credentials(
        &manifest,
        path,
        &snap,
        Some(&f.setup.home)
    ));
}

/// A folder left alone earlier (its resolver looked like a key) is managed
/// again once the person restores and takes the setup in on purpose.
#[test]
fn taking_in_again_clears_an_old_unmanaged_resolver_folder() {
    let f = Fixture::new();
    let folder = ".agents/skills/wenlan";
    let old = include_str!("../../../wenlan-core/src/old_resolve_space_fixture.sh");
    fs::create_dir_all(f.setup.home.join(format!("{folder}/scripts"))).unwrap();
    f.write(
        &format!("{folder}/SKILL.md"),
        "---\nname: wenlan\ndescription: Wenlan skill\n---\nBody.\n",
    );
    f.write(&format!("{folder}/.wenlan-managed"), "0123456789abcdef\n");
    f.write(
        &format!("{folder}/scripts/resolve-space.sh"),
        &format!("{old}\napi-key: secret-token-value\n"),
    );
    f.adopt_from_plan();
    let unmanaged = |f: &Fixture| {
        f.setup
            .load()
            .unwrap()
            .unwrap()
            .unmanaged_skills
            .iter()
            .any(|path| path.starts_with(folder))
    };
    assert!(unmanaged(&f));
    f.write(&format!("{folder}/scripts/resolve-space.sh"), old);
    f.setup.restore().unwrap();
    f.adopt_from_plan();
    assert!(!unmanaged(&f));
    let report = f.sync_with("");
    assert!(report.blocked.is_empty(), "{report:?}");
}
