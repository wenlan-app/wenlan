// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use axum::http::{HeaderMap, HeaderValue};
use sha2::{Digest, Sha256};
use wenlan_core::rulesync_adopt::{discover, AdoptedSkill, AdoptionTarget};
use wenlan_core::skill_registry::{
    held_ready_skills, store_skill, FetchedSkill, HeldRegistrySkills, SkillFile,
};
use wenlan_types::held_skills::{HeldSkillReadRequest, HeldSkillScope, HeldSkillStore};
use wenlan_types::skill_registry::{Scope, Verdict};

use super::*;

// Shaped like a key to the credential scanner; not a real key.
const KEY_SHAPED: &str = "AKIAABCDEFGHIJKLMNOP";

fn skill_md(name: &str, description: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\n\n# {name}\n\nBody of {name}.\n")
}

fn files(pairs: &[(&str, &str)]) -> BTreeMap<PathBuf, Vec<u8>> {
    pairs
        .iter()
        .map(|(path, text)| (PathBuf::from(path), text.as_bytes().to_vec()))
        .collect()
}

fn adopted(name: &str, shared: bool, targets: &[&str], body: &str) -> AdoptedSkill {
    AdoptedSkill {
        name: name.into(),
        shared,
        targets: targets.iter().map(|t| t.to_string()).collect(),
        locations: BTreeMap::new(),
        files: files(&[("SKILL.md", body)]),
        upstream: None,
    }
}

fn shipped_brief(target: &str) -> AdoptedSkill {
    let body =
        std::str::from_utf8(include_bytes!("../../../../plugin/skills/brief/SKILL.md")).unwrap();
    adopted("brief", false, &[target], body)
}

#[test]
fn obsolete_builtin_copy_reads_current_plugin() {
    let f = crate::rulesync_routes::tests::Fixture::new();
    f.adopt_from_plan();
    std::fs::create_dir_all(f.setup.home.join(".claude")).unwrap();
    std::fs::write(
        f.setup.home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"wenlan@7xuanlu-wenlan":true}}"#,
    )
    .unwrap();
    let mut old = shipped_brief("musecode");
    old.locations.insert(
        "musecode".into(),
        BTreeSet::from([PathBuf::from(".config/muse/skills/brief")]),
    );
    assert!(super::super::share::is_old_wenlan_copy(&old));
    let mut held = held_skills(
        &[old],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    held.iter_mut()
        .find(|skill| skill.summary.name == "brief")
        .unwrap()
        .summary
        .description = Some("Old brief".into());
    add_observed_wenlan_skills(&f.setup.home, None, None, &["claudecode"], &mut held);
    let skill = held
        .iter()
        .find(|skill| skill.summary.name == "brief")
        .unwrap();
    assert_eq!(
        read_one(&held, "brief", None).unwrap().text,
        include_str!("../../../../plugin/skills/brief/SKILL.md")
    );
    assert_ne!(skill.summary.description.as_deref(), Some("Old brief"));
}

#[test]
fn modified_builtin_copy_keeps_adopted_text_and_extra_files() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".claude")).unwrap();
    std::fs::write(
        home.path().join(".claude/settings.json"),
        r#"{"enabledPlugins":{"wenlan@7xuanlu-wenlan":true}}"#,
    )
    .unwrap();
    let mut old = shipped_brief("musecode");
    old.files
        .get_mut(Path::new("SKILL.md"))
        .unwrap()
        .extend_from_slice(b"\nPersonal addition.\n");
    let mut held = held_skills(
        &[old],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    add_observed_wenlan_skills(home.path(), None, None, &["claudecode"], &mut held);
    assert!(read_one(&held, "brief", None)
        .unwrap()
        .text
        .contains("Personal addition."));

    let mut with_extra = shipped_brief("musecode");
    with_extra
        .files
        .insert(PathBuf::from("notes.md"), b"My notes".to_vec());
    let mut held = held_skills(
        &[with_extra],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    add_observed_wenlan_skills(home.path(), None, None, &["claudecode"], &mut held);
    assert_eq!(
        read_one(&held, "brief", Some("notes.md")).unwrap().text,
        "My notes"
    );
}

#[test]
fn marker_only_builtin_copy_keeps_adopted_text() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join(".config/muse/skills/wenlan-brief");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), "stale").unwrap();
    std::fs::write(folder.join(".wenlan-managed"), "0123456789abcdef").unwrap();
    let mut old = adopted(
        "brief",
        false,
        &["musecode"],
        &skill_md("brief", "Adopted text"),
    );
    old.files.insert(
        PathBuf::from(".wenlan-managed"),
        b"0123456789abcdef".to_vec(),
    );
    let mut held = held_skills(
        &[old],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    add_observed_wenlan_skills(home.path(), None, None, &["musecode"], &mut held);
    assert!(read_one(&held, "brief", None)
        .unwrap()
        .text
        .contains("Adopted text"));
}

#[test]
fn ux_skill_42_canonical_named_copy_does_not_hide_personal_skill() {
    let mut own = adopted("brief", true, &["musecode"], &skill_md("brief", "Wenlan"));
    own.files.insert(
        PathBuf::from(".wenlan-managed"),
        b"0123456789abcdef".to_vec(),
    );
    let personal = adopted(
        "brief",
        false,
        &["claudecode"],
        &skill_md("brief", "Personal"),
    );
    let held = held_skills(
        &[personal, own],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    assert_eq!(
        names(&held),
        [
            ("brief", HeldSkillStore::Personal),
            ("wenlan-brief", HeldSkillStore::Builtin)
        ]
    );
    assert!(read_one(&held, "brief", None)
        .unwrap()
        .text
        .contains("Personal"));
    assert!(read_one(&held, "wenlan-brief", None)
        .unwrap()
        .text
        .contains("Wenlan"));
}

#[test]
fn old_wenlan_brief_folds_but_own_brief_stays_personal() {
    let old = shipped_brief("codexcli");
    let own = adopted(
        "brief",
        false,
        &["claudecode"],
        &skill_md("brief", "My notes"),
    );
    let held = held_skills(
        &[old, own],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    assert_eq!(
        names(&held),
        [
            ("brief", HeldSkillStore::Personal),
            ("wenlan-brief", HeldSkillStore::Builtin)
        ]
    );
    assert!(
        held.iter()
            .find(|skill| skill.summary.name == "wenlan-brief")
            .unwrap()
            .wenlan_owned
    );
    assert!(
        !held
            .iter()
            .find(|skill| skill.summary.name == "brief")
            .unwrap()
            .wenlan_owned
    );
    assert_eq!(
        held.iter()
            .find(|skill| skill.summary.name == "wenlan-brief")
            .unwrap()
            .summary
            .store,
        HeldSkillStore::Builtin
    );
}

#[test]
fn old_marked_bundle_resolver_is_listed_as_a_builtin_skill() {
    let mut old = adopted(
        "wenlan",
        false,
        &["claudecode"],
        &skill_md("wenlan", "Wenlan memory skill"),
    );
    old.files.insert(
        PathBuf::from(".wenlan-managed"),
        b"0123456789abcdef".to_vec(),
    );
    old.files.insert(
        PathBuf::from("scripts/resolve-space.sh"),
        include_bytes!("../../../wenlan-core/src/old_resolve_space_fixture.sh").to_vec(),
    );
    assert!(crate::rulesync_routes::share::is_old_wenlan_copy(&old));

    let held = held_skills(
        &[old],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );

    assert_eq!(names(&held), [("wenlan", HeldSkillStore::Builtin)]);
}

#[test]
fn a_personal_review_that_mentions_wenlan_stays_personal() {
    let own = adopted(
        "review",
        false,
        &["codexcli"],
        &skill_md("review", "Review Wenlan PRs"),
    );
    assert!(!crate::rulesync_routes::share::is_old_wenlan_copy(&own));
    let held = held_skills(
        &[own],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );

    assert_eq!(names(&held), [("review", HeldSkillStore::Personal)]);
    assert!(!held[0].summary.withheld);
    assert_eq!(held[0].summary.reason, None);
}

#[test]
fn shipped_review_with_a_plugin_tool_is_still_a_plugin_copy() {
    let old = adopted(
        "review",
        false,
        &["claudecode"],
        "---\nname: review\ndescription: Power-user audit of Wenlan's pending surfaces.\nallowed-tools: [\"mcp__plugin_wenlan_wenlan__list_pending\"]\n---\n",
    );

    assert!(crate::rulesync_routes::share::is_old_wenlan_copy(&old));
    let f = crate::rulesync_routes::tests::Fixture::new();
    f.adopt_from_plan();
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest.master.skills = vec![old.clone()];
    let held = held_skills(
        &[old],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    let mut summaries = vec![held[0].summary.clone()];
    stated_reasons(&f.setup.home, &f.setup.data, &manifest, &mut summaries);
    assert!(summaries[0].old_copy);
}

#[test]
fn exact_shipped_help_content_is_still_a_plugin_copy_without_tools() {
    let old = adopted(
        "help",
        false,
        &["claudecode"],
        "---\nname: help\ndescription: One-screen quick reference for the Wenlan plugin. Lists the daily verbs, the daily flow, where data lives, and how to view it without a GUI. Use when the user says \"help\", \"what can I do\", \"list origin commands\", \"how do I use origin\", or invokes `/help`.\nallowed-tools: []\n---\n",
    );

    assert!(crate::rulesync_routes::share::is_old_wenlan_copy(&old));
}

#[test]
fn personal_brief_that_mentions_wenlan_stays_personal() {
    let own = adopted(
        "brief",
        false,
        &["codexcli"],
        &skill_md("brief", "Brief Wenlan PRs"),
    );
    assert!(!crate::rulesync_routes::share::is_old_wenlan_copy(&own));
    let held = held_skills(
        &[own],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );

    assert_eq!(names(&held), [("brief", HeldSkillStore::Personal)]);
}

#[test]
fn current_shipped_brief_with_a_plugin_tool_is_still_a_plugin_copy() {
    let shipped = shipped_brief("codexcli");

    assert!(crate::rulesync_routes::share::is_old_wenlan_copy(&shipped));
}

#[test]
fn personal_brief_delivery_excludes_old_wenlan_copy() {
    let home = tempfile::tempdir().unwrap();
    let old_body =
        std::str::from_utf8(include_bytes!("../../../../plugin/skills/brief/SKILL.md")).unwrap();
    let own_body = skill_md("brief", "Mine");
    for (tool, body) in [(".claude", own_body.as_str()), (".codex", old_body)] {
        let folder = home.path().join(tool).join("skills/brief");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), body).unwrap();
    }
    let personal = adopted("brief", false, &["claudecode"], &skill_md("brief", "Mine"));
    let old = shipped_brief("codexcli");
    let held = held_skills(
        &[personal.clone(), old.clone()],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    place_on_disk(
        home.path(),
        &["claudecode", "codexcli"],
        &[personal, old],
        &mut summaries,
    );
    let mine = summaries
        .iter()
        .find(|skill| skill.name == "brief")
        .unwrap();
    assert_eq!(mine.delivered.as_ref().unwrap(), &["claudecode"]);
    assert!(!mine.shared);
}

#[test]
fn personal_brief_delivery_excludes_old_copy_listed_first() {
    let home = tempfile::tempdir().unwrap();
    let old_body =
        std::str::from_utf8(include_bytes!("../../../../plugin/skills/brief/SKILL.md")).unwrap();
    let own_body = skill_md("brief", "Mine");
    for (tool, body) in [(".claude", old_body), (".codex", own_body.as_str())] {
        let folder = home.path().join(tool).join("skills/brief");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), body).unwrap();
    }
    let old = shipped_brief("claudecode");
    let personal = adopted("brief", false, &["codexcli"], &skill_md("brief", "Mine"));
    let held = held_skills(
        &[old.clone(), personal.clone()],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    place_on_disk(
        home.path(),
        &["claudecode", "codexcli"],
        &[old, personal],
        &mut summaries,
    );
    let mine = summaries
        .iter()
        .find(|skill| skill.name == "brief")
        .unwrap();
    assert_eq!(mine.delivered.as_ref().unwrap(), &["codexcli"]);
}

#[test]
fn double_prefixed_marker_has_one_owner_decision() {
    let mut copy = adopted(
        "wenlan-wenlan-brief",
        false,
        &["codexcli"],
        &skill_md("brief", "Wenlan"),
    );
    copy.files.insert(
        PathBuf::from(".wenlan-managed"),
        b"0123456789abcdef".to_vec(),
    );
    assert_eq!(
        canonical_wenlan_copy(&copy.name, &copy.files),
        Some("brief")
    );
    assert!(crate::rulesync_routes::share::is_old_wenlan_copy(&copy));
}

#[test]
fn own_review_is_a_personal_tile_without_a_wenlan_reason() {
    let own = adopted(
        "review",
        false,
        &["codexcli"],
        &skill_md("review", "My code review checklist"),
    );
    let held = held_skills(
        &[own],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    assert_eq!(names(&held), [("review", HeldSkillStore::Personal)]);
    assert!(!held[0].summary.withheld);
    assert_eq!(held[0].summary.reason, None);
}

#[test]
fn ux_skill_42_owned_copy_avoids_both_personal_names() {
    let home = tempfile::tempdir().unwrap();
    let mut own = adopted(
        "wenlan-brief",
        true,
        &["musecode"],
        &skill_md("brief", "Wenlan"),
    );
    own.files.insert(
        PathBuf::from(".wenlan-managed"),
        b"0123456789abcdef".to_vec(),
    );
    let personal = [
        adopted(
            "brief",
            false,
            &["claudecode"],
            &skill_md("brief", "Personal"),
        ),
        adopted(
            "wenlan-brief",
            false,
            &["codexcli"],
            &skill_md("wenlan-brief", "Also personal"),
        ),
        own,
    ];
    let held = held_skills(
        &personal,
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    assert_eq!(names(&held).len(), 3);
    assert!(read_one(&held, "brief", None)
        .unwrap()
        .text
        .contains("Personal"));
    assert!(read_one(&held, "wenlan-brief", None)
        .unwrap()
        .text
        .contains("Also personal"));
    assert!(read_one(&held, "wenlan-wenlan-brief", None)
        .unwrap()
        .text
        .contains("Wenlan"));
    let bundle = home.path().join(".agents/skills/wenlan-brief");
    std::fs::create_dir_all(&bundle).unwrap();
    std::fs::write(bundle.join("SKILL.md"), skill_md("brief", "Wenlan")).unwrap();
    std::fs::write(bundle.join(".wenlan-managed"), "0123456789abcdef").unwrap();
    let reversed = [
        personal[2].clone(),
        personal[0].clone(),
        personal[1].clone(),
    ];
    for order in [&personal[..], &reversed[..]] {
        let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
        place_on_disk_at(
            home.path(),
            None,
            None,
            &["kimi_code"],
            order,
            &mut summaries,
        );
        assert!(
            summaries
                .iter()
                .find(|skill| skill.name == "wenlan-wenlan-brief")
                .unwrap()
                .shared
        );
        assert!(
            !summaries
                .iter()
                .find(|skill| skill.name == "wenlan-brief")
                .unwrap()
                .shared
        );
    }
}

#[test]
fn ux_skill_42_plugin_owned_brief_survives_two_personal_name_collisions() {
    let home = tempfile::tempdir().unwrap();
    let codex_home = home.path().join(".codex");
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::write(
        codex_home.join("config.toml"),
        "[plugins.\"wenlan@7xuanlu-wenlan\"]\nenabled = true\n",
    )
    .unwrap();
    let personal = [
        adopted(
            "brief",
            false,
            &["claudecode"],
            &skill_md("brief", "Personal"),
        ),
        adopted(
            "wenlan-brief",
            false,
            &["codexcli"],
            &skill_md("wenlan-brief", "Also personal"),
        ),
    ];
    let mut held = held_skills(
        &personal,
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    add_observed_wenlan_skills(
        home.path(),
        Some(&codex_home),
        None,
        &["codexcli"],
        &mut held,
    );
    assert!(read_one(&held, "brief", None)
        .unwrap()
        .text
        .contains("Personal"));
    assert!(read_one(&held, "wenlan-brief", None)
        .unwrap()
        .text
        .contains("Also personal"));
    assert!(read_one(&held, "wenlan-wenlan-brief", None)
        .unwrap()
        .text
        .contains("Read the current Space-owned project Brief"));
    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    place_on_disk_at(
        home.path(),
        Some(&codex_home),
        None,
        &["codexcli"],
        &personal,
        &mut summaries,
    );
    assert!(
        summaries
            .iter()
            .find(|skill| skill.name == "wenlan-wenlan-brief")
            .unwrap()
            .shared
    );
}

#[test]
fn ux_skill_42_personal_brief_and_wenlan_brief_are_both_readable() {
    let root = tempfile::tempdir().unwrap();
    let mut own_copy = adopted(
        "wenlan-brief",
        true,
        &["muse_code"],
        &skill_md("brief", "Wenlan"),
    );
    own_copy.files.insert(
        PathBuf::from(".wenlan-managed"),
        b"0123456789abcdef".to_vec(),
    );
    let personal = adopted(
        "brief",
        false,
        &["claudecode"],
        &skill_md("brief", "Personal"),
    );
    let adopted = [personal, own_copy];
    let held = held_skills(
        &adopted,
        Vec::new(),
        held_ready_skills(root.path()).unwrap(),
        &BTreeMap::new(),
    );
    assert_eq!(
        names(&held),
        [
            ("brief", HeldSkillStore::Personal),
            ("wenlan-brief", HeldSkillStore::Builtin)
        ]
    );
    assert!(read_one(&held, "brief", None)
        .unwrap()
        .text
        .contains("Personal"));
    assert!(read_one(&held, "wenlan-brief", None)
        .unwrap()
        .text
        .contains("Wenlan"));
    let kimi_copy = root.path().join(".agents/skills/wenlan-brief");
    std::fs::create_dir_all(&kimi_copy).unwrap();
    std::fs::write(kimi_copy.join("SKILL.md"), skill_md("brief", "Wenlan")).unwrap();
    std::fs::write(kimi_copy.join(".wenlan-managed"), "test-version").unwrap();
    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    place_on_disk_at(
        root.path(),
        None,
        None,
        &["kimi_code"],
        &adopted,
        &mut summaries,
    );
    assert!(
        !summaries[0].shared,
        "the person's brief must not claim Kimi"
    );
    assert!(summaries[1].shared, "Wenlan's brief is present in Kimi");
}

#[test]
fn ux_skill_42_saved_brief_and_wenlan_brief_are_both_readable() {
    let home = tempfile::tempdir().unwrap();
    let mut own_copy = adopted(
        "wenlan-brief",
        true,
        &["musecode"],
        &skill_md("brief", "Wenlan"),
    );
    own_copy.files.insert(
        PathBuf::from(".wenlan-managed"),
        b"0123456789abcdef".to_vec(),
    );
    let adopted = [own_copy];
    let held = held_skills(
        &adopted,
        vec![(
            "brief".into(),
            HeldSkillScope::Every,
            files(&[("SKILL.md", &skill_md("brief", "Saved by person"))]),
        )],
        HeldRegistrySkills {
            ready: Vec::new(),
            withheld: BTreeSet::new(),
            unchecked: Vec::new(),
            unreadable: Vec::new(),
        },
        &BTreeMap::new(),
    );
    assert_eq!(
        names(&held),
        [
            ("brief", HeldSkillStore::Saved),
            ("wenlan-brief", HeldSkillStore::Builtin),
        ]
    );
    assert!(read_one(&held, "brief", None)
        .unwrap()
        .text
        .contains("Saved by person"));
    assert!(read_one(&held, "wenlan-brief", None)
        .unwrap()
        .text
        .contains("Wenlan"));
    let bundle = home.path().join(".agents/skills/wenlan-brief");
    std::fs::create_dir_all(&bundle).unwrap();
    std::fs::write(bundle.join("SKILL.md"), skill_md("brief", "Wenlan")).unwrap();
    std::fs::write(bundle.join(".wenlan-managed"), "0123456789abcdef").unwrap();
    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    place_on_disk_at(
        home.path(),
        None,
        None,
        &["kimi_code"],
        &adopted,
        &mut summaries,
    );
    assert!(
        !summaries
            .iter()
            .find(|skill| skill.name == "brief")
            .unwrap()
            .shared
    );
    assert!(
        summaries
            .iter()
            .find(|skill| skill.name == "wenlan-brief")
            .unwrap()
            .shared
    );
}

#[test]
fn ux_skill_42_saved_skill_does_not_inherit_an_unrelated_tool_folder() {
    let home = tempfile::tempdir().unwrap();
    let mut ship = adopted("ship", false, &["codexcli"], &skill_md("ship", "Personal"));
    ship.locations.insert(
        "codexcli".into(),
        BTreeSet::from([PathBuf::from(".agents/skills/ship")]),
    );
    let folder = home.path().join(".agents/skills/ship");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), skill_md("ship", "Personal")).unwrap();
    let adopted = [ship];
    let held = held_skills(
        &adopted,
        vec![(
            "notes".into(),
            HeldSkillScope::Every,
            files(&[("SKILL.md", &skill_md("notes", "Saved"))]),
        )],
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    place_on_disk_at(
        home.path(),
        None,
        None,
        &["codexcli"],
        &adopted,
        &mut summaries,
    );
    assert!(
        !summaries
            .iter()
            .find(|skill| skill.name == "notes")
            .unwrap()
            .shared
    );
}

#[test]
fn ux_skill_42_a_failed_share_receipt_read_does_not_fail_the_skills_list() {
    let receipts = receipts_or_empty(Err("unreadable receipt".into()));
    let list = skills_list(Vec::new(), Vec::new(), receipts, &BTreeMap::new());
    assert!(list.skills.is_empty());
    assert_eq!(list.shared_count, 0);
    assert!(list.auto_shared.is_empty());
}

#[test]
fn ux_skill_42_one_unreadable_share_receipt_leaves_the_other_undo_receipts() {
    let receipts = each_receipt(vec!["broken".into(), "solo".into()], |name| {
        if name == "broken" {
            return Err("the skill share has no undo source".into());
        }
        Ok(HeldSkillsAutoShare {
            name,
            tools: vec!["Claude Code".into(), "Codex".into()],
            only_tool_id: "claudecode".into(),
            only_tool: "Claude Code".into(),
            complete: true,
            reason: None,
        })
    });
    let names: Vec<_> = receipts
        .iter()
        .map(|receipt| receipt.name.as_str())
        .collect();
    assert_eq!(names, ["solo"]);
}

fn author_hash(files: &[SkillFile]) -> String {
    let mut sorted: Vec<&SkillFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut hasher = Sha256::new();
    for file in sorted {
        hasher.update(file.path.as_bytes());
        hasher.update([0]);
        hasher.update((file.bytes.len() as u64).to_le_bytes());
        hasher.update(&file.bytes);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Install a registry skill the way Wenlan stores a downloaded one.
fn install(root: &Path, name: &str, extra: &[(&str, &str)], verdict: Verdict, scope: Scope) {
    let mut author = vec![SkillFile {
        path: "SKILL.md".into(),
        bytes: skill_md(name, &format!("Registry {name}.")).into_bytes(),
    }];
    for (path, text) in extra {
        author.push(SkillFile {
            path: (*path).into(),
            bytes: text.as_bytes().to_vec(),
        });
    }
    let fetched = FetchedSkill {
        source: "example/skills".into(),
        skill_id: name.into(),
        commit: "0".repeat(40),
        repo_path: name.into(),
        hash: author_hash(&author),
        files: author,
    };
    store_skill(root, &fetched, verdict, scope, 1).unwrap();
}

fn names(skills: &[HeldSkill]) -> Vec<(&str, HeldSkillStore)> {
    skills
        .iter()
        .map(|s| (s.summary.name.as_str(), s.summary.store))
        .collect()
}

fn read_one(skills: &[HeldSkill], name: &str, file: Option<&str>) -> Result<HeldSkillRead, String> {
    read_as(skills, name, file, false)
}

fn read_as(
    skills: &[HeldSkill],
    name: &str,
    file: Option<&str>,
    person: bool,
) -> Result<HeldSkillRead, String> {
    read_held(
        skills,
        HeldSkillReadRequest {
            name: name.into(),
            file: file.map(str::to_string),
        },
        person,
    )
    .map_err(|error| match error {
        ServerError::ValidationError(text) => text,
        other => panic!("unexpected error {other:?}"),
    })
}

/// Each skill says who put it in the person's set when that is known: the
/// one tool a personal skill was found in, a saved one, the source of an
/// installed one, Wenlan's own; a skill several tools held says nothing.
#[test]
fn held_skills_say_who_set_each_one() {
    use wenlan_types::held_skills::SkillSetBy;
    let registry_root = tempfile::tempdir().unwrap();
    install(registry_root.path(), "pdf", &[], Verdict::Pass, Scope::All);
    let registry = held_ready_skills(registry_root.path()).unwrap();
    let mut recall = adopted(
        "recall",
        false,
        &["musecode"],
        &skill_md("recall", "Wenlan"),
    );
    recall.files.insert(
        PathBuf::from(".wenlan-managed"),
        b"0123456789abcdef".to_vec(),
    );
    let personal = vec![
        recall,
        adopted("ship", false, &["claudecode"], &skill_md("ship", "Ship")),
        adopted(
            "cite",
            true,
            &["claudecode", "codexcli"],
            &skill_md("cite", "Cite"),
        ),
    ];
    let saved = vec![(
        "notes".into(),
        HeldSkillScope::Every,
        files(&[("SKILL.md", &skill_md("notes", "Notes"))]),
    )];
    let skills = held_skills(&personal, saved, registry, &BTreeMap::new());
    let set_by: BTreeMap<&str, Option<SkillSetBy>> = skills
        .iter()
        .map(|skill| (skill.summary.name.as_str(), skill.summary.set_by.clone()))
        .collect();
    assert_eq!(
        set_by,
        BTreeMap::from([
            ("cite", None),
            ("notes", Some(SkillSetBy::Saved { by: None })),
            (
                "pdf",
                Some(SkillSetBy::Installed {
                    source: "example/skills".into()
                })
            ),
            ("recall", Some(SkillSetBy::Wenlan)),
            (
                "ship",
                Some(SkillSetBy::PersonInTool {
                    tool: "claudecode".into(),
                    also: vec![],
                })
            ),
        ])
    );
    // Held by two tools when it was brought in: both are named.
    let f = crate::rulesync_routes::tests::Fixture::new();
    for folder in [".claude/skills/cite", ".agents/skills/cite"] {
        std::fs::create_dir_all(f.setup.home.join(folder)).unwrap();
        f.write(&format!("{folder}/SKILL.md"), &skill_md("cite", "Cite"));
    }
    std::fs::create_dir_all(f.setup.home.join(".cursor/rules")).unwrap();
    f.adopt_from_plan();
    let registry = tempfile::tempdir().unwrap();
    let cite = |f: &crate::rulesync_routes::tests::Fixture| {
        let (held, _, _) = gather_in(&f.setup, registry.path(), false, false).unwrap();
        held.into_iter()
            .find(|skill| skill.summary.name == "cite")
            .and_then(|skill| skill.summary.set_by)
    };
    let both = Some(SkillSetBy::PersonInTool {
        tool: "claudecode".into(),
        also: vec!["codexcli".into()],
    });
    assert_eq!(cite(&f), both);
    // Still both once it is shared to a third tool from one of them.
    crate::rulesync_routes::share::auto_share_unreasoned_skills(
        &f.setup,
        vec!["cite".into()],
        crate::rulesync_routes::tests::fixture_skill_renderer,
    )
    .unwrap();
    let shared = f.setup.load().unwrap().unwrap().skill_share_undo;
    assert!(shared.contains_key("cite"), "{:?}", shared.keys());
    assert_eq!(cite(&f), both);
    // Found in Claude Code only, but the person removed it from Codex or
    // left it out there: it may have been added in Codex, so nothing is said.
    let f = crate::rulesync_routes::tests::Fixture::new();
    std::fs::create_dir_all(f.setup.home.join(".claude/skills/ship")).unwrap();
    f.write(".claude/skills/ship/SKILL.md", &skill_md("ship", "Ship"));
    f.adopt_from_plan();
    let registry = tempfile::tempdir().unwrap();
    let ship = || {
        let (held, _, _) = gather_in(&f.setup, registry.path(), false, false).unwrap();
        held.into_iter()
            .find(|skill| skill.summary.name == "ship")
            .and_then(|skill| skill.summary.set_by)
    };
    let before = ship();
    crate::rulesync_registry::ignore_for_test(&f.setup, Path::new(".agents/skills/ship")).unwrap();
    assert_eq!(
        (before, ship()),
        (
            Some(SkillSetBy::PersonInTool {
                tool: "claudecode".into(),
                also: vec![],
            }),
            None
        )
    );
}

#[test]
fn held_skills_lists_all_three_stores_deduped_by_name() {
    let registry_root = tempfile::tempdir().unwrap();
    install(
        registry_root.path(),
        "shared-reg",
        &[],
        Verdict::Pass,
        Scope::All,
    );
    install(
        registry_root.path(),
        "only-reg",
        &[],
        Verdict::Pass,
        Scope::All,
    );
    install(
        registry_root.path(),
        "space-reg",
        &[],
        Verdict::Pass,
        Scope::Space {
            name: "Design".into(),
        },
    );
    let registry = held_ready_skills(registry_root.path()).unwrap();
    assert!(registry.withheld.is_empty());

    let personal = vec![
        adopted(
            "both",
            false,
            &["codexcli"],
            &skill_md("both", "Codex copy"),
        ),
        adopted(
            "both",
            true,
            &["claudecode", "codexcli"],
            &skill_md("both", "Personal"),
        ),
    ];
    let saved = vec![
        (
            "both".into(),
            HeldSkillScope::Every,
            files(&[("SKILL.md", &skill_md("both", "Saved"))]),
        ),
        (
            "shared-reg".into(),
            HeldSkillScope::Tools {
                tools: vec!["claude_code".into()],
            },
            files(&[("SKILL.md", &skill_md("shared-reg", "Saved copy"))]),
        ),
    ];

    let skills = held_skills(&personal, saved, registry, &BTreeMap::new());
    assert_eq!(
        names(&skills),
        [
            ("both", HeldSkillStore::Personal),
            ("only-reg", HeldSkillStore::Registry),
            ("shared-reg", HeldSkillStore::Saved),
            ("space-reg", HeldSkillStore::Registry),
        ]
    );
    let home = tempfile::tempdir().unwrap();
    let mut summaries: Vec<_> = skills.iter().map(|skill| skill.summary.clone()).collect();
    place_on_disk(
        home.path(),
        &["claudecode", "codexcli"],
        &personal,
        &mut summaries,
    );
    assert!(summaries.iter().filter(|skill| !skill.shared).all(|skill| {
        skill
            .reason
            .as_ref()
            .is_some_and(|reason| !reason.is_empty())
    }));
    assert_eq!(summaries[1].store, HeldSkillStore::Registry);
    assert!(summaries[1].reason.is_some());
    assert_eq!(summaries[2].store, HeldSkillStore::Saved);
    assert!(summaries[2].reason.is_some());
    let both = &skills[0].summary;
    // The person's own record, with the words the tools have (UX-SKILL-35).
    assert_eq!(both.description.as_deref(), Some("Saved"));
    assert_eq!(both.scope, HeldSkillScope::Every);
    assert_eq!(
        skills[2].summary.scope,
        HeldSkillScope::Tools {
            tools: vec!["claude_code".into()]
        }
    );
    assert_eq!(
        skills[3].summary.scope,
        HeldSkillScope::Space {
            name: "Design".into()
        }
    );
    let space = read_one(&skills, "space-reg", None).unwrap();
    assert!(space
        .text
        .contains("Use this skill only when working in the Wenlan Space \"Design\""));
}

#[test]
/// A registry skill that has not passed is listed as the installed skill it
/// is, as every list (the Skills page too) counts it; no other copy of the
/// name is, and one whose stored files changed is left out.
fn held_skills_list_a_registry_skill_that_has_not_passed_as_installed() {
    let root = tempfile::tempdir().unwrap();
    install(root.path(), "warned", &[], Verdict::Warn, Scope::All);
    install(root.path(), "passed", &[], Verdict::Pass, Scope::All);
    // A stored record marked failed (store_skill refuses to write one).
    install(root.path(), "failed", &[], Verdict::Pass, Scope::All);
    let record = root.path().join("skills/failed/.wenlan/skill.json");
    let text = std::fs::read_to_string(&record).unwrap();
    std::fs::write(&record, text.replace("\"pass\"", "\"fail\"")).unwrap();
    // Author files changed after Wenlan took them in.
    install(root.path(), "tampered", &[], Verdict::Pass, Scope::All);
    std::fs::write(
        root.path().join("skills/tampered/.wenlan/author/SKILL.md"),
        skill_md("tampered", "Changed later"),
    )
    .unwrap();

    let registry = held_ready_skills(root.path()).unwrap();
    assert_eq!(
        registry.withheld,
        BTreeSet::from(["failed".into(), "tampered".into(), "warned".into()])
    );
    let personal = vec![adopted(
        "warned",
        true,
        &["claudecode"],
        &skill_md("warned", "Copy"),
    )];
    let saved = vec![(
        "tampered".into(),
        HeldSkillScope::Every,
        files(&[("SKILL.md", &skill_md("tampered", "Copy"))]),
    )];
    let skills = held_skills(&personal, saved, registry, &BTreeMap::new());
    assert_eq!(
        names(&skills),
        [
            ("failed", HeldSkillStore::Registry),
            ("passed", HeldSkillStore::Registry),
            ("tampered", HeldSkillStore::Registry),
            ("warned", HeldSkillStore::Registry),
        ]
    );
    // Each one no tool gets says why, and lists no files to read.
    for skill in &skills {
        let row = &skill.summary;
        let reason = match row.name.as_str() {
            "passed" => None,
            "tampered" => Some(UNREADABLE_REASON),
            _ => Some(CHECK_FAILED_REASON),
        };
        assert_eq!(row.reason.as_deref(), reason, "{}", row.name);
        assert_eq!(row.withheld, reason.is_some(), "{}", row.name);
        assert_eq!(row.files.is_empty(), reason.is_some(), "{}", row.name);
    }
}

#[test]
fn held_skills_leave_out_a_key_shaped_skill() {
    let root = tempfile::tempdir().unwrap();
    install(
        root.path(),
        "reg-key",
        &[("notes.md", &format!("token {KEY_SHAPED}\n"))],
        Verdict::Pass,
        Scope::All,
    );
    let registry = held_ready_skills(root.path()).unwrap();
    let saved = vec![(
        "saved-key".into(),
        HeldSkillScope::Every,
        files(&[
            ("SKILL.md", &skill_md("saved-key", "Has a key")),
            ("ref.md", &format!("key = {KEY_SHAPED}\n")),
        ]),
    )];
    // The same name in a higher store is left out too.
    let personal = vec![adopted(
        "saved-key",
        true,
        &["claudecode"],
        &skill_md("saved-key", "Clean"),
    )];
    let skills = held_skills(&personal, saved, registry, &BTreeMap::new());
    assert!(skills.is_empty(), "{:?}", names(&skills));
}

fn sample() -> Vec<HeldSkill> {
    let saved = vec![(
        "writer".into(),
        HeldSkillScope::Every,
        files(&[
            (
                "SKILL.md",
                &skill_md("writer", "Write   plainly.\n  Short words."),
            ),
            ("reference.md", "Reference text.\n"),
            ("scripts/run.sh", "echo hi\n"),
            ("open.command", "echo opened\n"),
            ("notes.txt", "#!/bin/sh\necho hidden runner\n"),
            (".wenlan-managed", "marker"),
            (".wenlan/skill.json", "{}"),
        ]),
    )];
    let mut skills = held_skills(&[], saved, HeldRegistrySkills::default(), &BTreeMap::new());
    // A large text file is listed, not returned.
    let big = "x".repeat(HELD_SKILL_MAX_FILE_BYTES + 1);
    let skill = &mut skills[0];
    skill.bytes.insert("big.md".into(), big.into_bytes());
    skill.summary.files.insert(
        0,
        wenlan_types::held_skills::HeldSkillFileEntry {
            path: "big.md".into(),
            readable: false,
        },
    );
    skills
}

#[test]
fn held_skill_read_returns_skill_md_and_one_text_file_but_not_a_script() {
    let skills = sample();
    let listed: Vec<(&str, bool)> = skills[0]
        .summary
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.readable))
        .collect();
    assert_eq!(
        listed,
        [
            ("big.md", false),
            ("SKILL.md", true),
            ("notes.txt", false),
            ("open.command", false),
            ("reference.md", true),
            ("scripts/run.sh", false),
        ]
    );
    assert_eq!(
        skills[0].summary.description.as_deref(),
        Some("Write plainly. Short words.")
    );

    let md = read_one(&skills, "writer", None).unwrap();
    assert_eq!(md.file, "SKILL.md");
    assert!(md.text.contains("Body of writer."));
    assert_eq!(md.files.len(), 6);
    let reference = read_one(&skills, "writer", Some("reference.md")).unwrap();
    assert_eq!(reference.text, "Reference text.\n");

    for file in ["scripts/run.sh", "open.command", "notes.txt", "big.md"] {
        let refused = read_one(&skills, "writer", Some(file)).unwrap_err();
        assert!(
            refused.starts_with("held_skill_file_unreadable:"),
            "{refused}"
        );
        assert!(!refused.contains("echo"), "{refused}");
    }
}

/// UX-SKILL-42: the person opens a skill longer than an AI tool is given, and
/// one too long to show says so. A file that can run stays closed to both.
#[test]
fn ux_skill_42_the_person_opens_a_long_skill_an_ai_tool_is_not_given() {
    let long = skill_md("guide", "A long guide.") + &"- One more line.\n".repeat(6000);
    assert!(long.len() > HELD_SKILL_MAX_FILE_BYTES);
    let endless = "x".repeat(PERSON_MAX_FILE_BYTES + 1);
    let runs = format!("#!/bin/sh\n{long}");
    let saved = vec![(
        "guide".into(),
        HeldSkillScope::Every,
        files(&[
            ("SKILL.md", &long),
            ("endless.md", &endless),
            ("notes.txt", &runs),
        ]),
    )];
    let skills = held_skills(&[], saved, HeldRegistrySkills::default(), &BTreeMap::new());

    assert_eq!(read_as(&skills, "guide", None, true).unwrap().text, long);
    let too_long = read_as(&skills, "guide", Some("endless.md"), true).unwrap_err();
    assert!(
        too_long.starts_with("held_skill_file_too_long:"),
        "{too_long}"
    );
    for (file, person) in [
        (None, false),
        (Some("endless.md"), false),
        (Some("notes.txt"), true),
    ] {
        let refused = read_as(&skills, "guide", file, person).unwrap_err();
        assert!(
            refused.starts_with("held_skill_file_unreadable:"),
            "{refused}"
        );
    }
}

#[test]
fn held_skill_read_refuses_path_escape() {
    let skills = sample();
    for file in [
        "../x",
        "/etc/passwd",
        ".wenlan/skill.json",
        ".wenlan-managed",
        "a/../SKILL.md",
        "./SKILL.md",
        "a\\b",
        "SKILL.md\0",
        "",
        "missing.md",
    ] {
        let refused = read_one(&skills, "writer", Some(file)).unwrap_err();
        assert_eq!(
            refused, "held_skill_file_unknown: No such file in that skill.",
            "{file:?}"
        );
    }
    let unknown = read_one(&skills, "../writer", None).unwrap_err();
    assert_eq!(unknown, "held_skill_unknown: No such skill.");
}

#[test]
fn held_skills_in_a_new_users_home_with_only_one_tools_skills() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let folder = home.join(".claude/skills/tidy-notes");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("SKILL.md"),
        skill_md("tidy-notes", "Tidy notes."),
    )
    .unwrap();
    let adoption = discover(
        &home,
        &[AdoptionTarget {
            tool: "claudecode".into(),
            rules_path: None,
            skills_path: Some(".claude/skills".into()),
        }],
    )
    .unwrap();

    // No saved skills store and no registry folder yet.
    let saved =
        crate::rulesync_registry::kept_skill_sources(&temp.path().join("data/rulesync")).unwrap();
    let registry = held_ready_skills(&temp.path().join("wenlan")).unwrap();
    let skills = held_skills(&adoption.skills, saved, registry, &BTreeMap::new());

    assert_eq!(names(&skills), [("tidy-notes", HeldSkillStore::Personal)]);
    assert_eq!(
        skills[0].summary.description.as_deref(),
        Some("Tidy notes.")
    );
    let md = read_one(&skills, "tidy-notes", None).unwrap();
    assert!(md.text.contains("Body of tidy-notes."));
}

#[test]
fn held_skills_of_a_long_used_home_show_what_each_description_says() {
    use crate::rulesync_routes::real_setup_home::{self as shapes, Entry, Shapes};
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    shapes::build(
        &home,
        Shapes {
            huge_files: 12,
            many: 2,
        },
    );
    let adoption = discover(
        &home,
        &[AdoptionTarget {
            tool: "claudecode".into(),
            rules_path: None,
            skills_path: Some(".claude/skills".into()),
        }],
    )
    .unwrap();
    let saved =
        crate::rulesync_registry::kept_skill_sources(&temp.path().join("data/rulesync")).unwrap();
    let registry = held_ready_skills(&temp.path().join("wenlan")).unwrap();
    let skills = held_skills(&adoption.skills, saved, registry, &BTreeMap::new());

    // Every skill is listed once, and nothing that is not a skill is.
    let listed: Vec<&str> = skills.iter().map(|s| s.summary.name.as_str()).collect();
    let unique: BTreeSet<&str> = listed.iter().copied().collect();
    assert_eq!(listed.len(), unique.len(), "{listed:?}");
    for (name, entry) in shapes::CLAUDE_ENTRIES {
        assert_eq!(unique.contains(name), *entry == Entry::Skill, "{name}");
    }
    assert!(unique.contains(shapes::HUGE), "{listed:?}");

    let description = |name: &str| {
        let skill = skills.iter().find(|s| s.summary.name == name).unwrap();
        skill.summary.description.clone().unwrap()
    };
    // A folded description shows its words, never the `>-` that folds it.
    assert_eq!(description("tidy-notes"), shapes::FOLDED_DESCRIPTION);
    assert_eq!(description(shapes::HUGE), shapes::FOLDED_DESCRIPTION);
    assert_eq!(
        description("quoted-words"),
        "Use when: the words are quoted."
    );
    // A very long one is cut at a fixed length and says so.
    let long = description(shapes::LONG_DESCRIPTION);
    let whole = shapes::long_description();
    assert_eq!(long.chars().count(), 301, "{long}");
    assert!(long.ends_with('…') && whole.starts_with(long.trim_end_matches('…')));
    for skill in &skills {
        let shown = skill.summary.description.as_deref().unwrap_or_default();
        assert!(
            !shown.starts_with('>') && !shown.starts_with('|'),
            "{shown}"
        );
    }
    // The huge skill's files that are not text are listed and not readable.
    let huge = skills
        .iter()
        .find(|s| s.summary.name == shapes::HUGE)
        .unwrap();
    assert_eq!(huge.summary.files.len(), 12);
    let voice = huge
        .summary
        .files
        .iter()
        .find(|f| f.path == "media/voice.mp3");
    assert!(voice.is_some_and(|file| !file.readable), "{voice:?}");
}

#[test]
fn held_skill_ux_skill_36_versions_follow_files_and_the_state_follows_the_name() {
    use wenlan_types::personal_rules::{WebSuggestionState, WebSuggestionStatus};
    let list = |reference, states: BTreeMap<String, WebSuggestionState>| {
        let saved = vec![(
            "writer".into(),
            HeldSkillScope::Every,
            files(&[("reference.md", reference), ("SKILL.md", "Body.\n")]),
        )];
        held_skills(&[], saved, HeldRegistrySkills::default(), &states)
    };
    let state = WebSuggestionState {
        content_hash: "0123456789abcdef".into(),
        status: WebSuggestionStatus::Pending,
        told: None,
    };
    let clean = list("One.", BTreeMap::from([("other".into(), state.clone())]));
    let pending = list("One.", BTreeMap::from([("writer".into(), state.clone())]));
    let changed = list("Two.", BTreeMap::new());
    let expected = format!(
        "{:x}",
        Sha256::digest(b"SKILL.md\x006\x00Body.\nreference.md\x004\x00One.")
    );
    assert_eq!(clean[0].summary.version, expected[..16]);
    assert_eq!(
        files_version(&files(&[("reference.md", "One."), ("SKILL.md", "Body.\n")])),
        expected[..16]
    );
    assert_eq!(clean[0].summary.last_suggestion, None);
    assert_eq!(pending[0].summary.last_suggestion, Some(state.clone()));
    assert_eq!(clean[0].summary.version, pending[0].summary.version);
    assert_ne!(clean[0].summary.version, changed[0].summary.version);
    let read = read_one(&pending, "writer", Some("reference.md")).unwrap();
    assert_eq!(read.version, pending[0].summary.version);
    assert_eq!(read.last_suggestion, Some(state));
}

#[tokio::test]
async fn held_skill_routes_refuse_a_team_caller() {
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::team_actor::SECRET_HEADER,
        HeaderValue::from_static(crate::team_actor::secret()),
    );
    let listed = list(headers.clone()).await.unwrap_err();
    assert!(
        matches!(listed, ServerError::ValidationError(_)),
        "{listed:?}"
    );
    let refused = read(
        axum::extract::State(std::sync::Arc::new(tokio::sync::RwLock::new(
            crate::state::ServerState::default(),
        ))),
        headers,
        Json(HeldSkillReadRequest {
            name: "writer".into(),
            file: None,
        }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(refused, ServerError::ValidationError(_)),
        "{refused:?}"
    );
}

/// A real-shape home: three managed tools; a skill kept for every tool that
/// is in all three folders, one that reached only two, one only in Codex, a
/// copy in a tool Wenlan doesn't manage, an adopted skill whose folder has
/// another name, and a Space's skill. The list says where each one is on
/// disk, not where it was meant to go.
#[test]
fn held_skills_say_which_managed_tools_hold_each_one_on_disk() {
    use wenlan_core::rulesync_personal::personal_target;
    let home = tempfile::tempdir().unwrap();
    let root = |tool: &str| personal_target(tool).unwrap().skills.destination;
    let put = |folder: &Path| {
        std::fs::create_dir_all(home.path().join(folder)).unwrap();
        std::fs::write(home.path().join(folder).join("SKILL.md"), "Body.\n").unwrap();
    };
    for tool in ["claudecode", "codexcli", "cursor", "opencode"] {
        put(&Path::new(root(tool)).join("everywhere"));
    }
    for tool in ["claudecode", "codexcli"] {
        put(&Path::new(root(tool)).join("orca-cli"));
    }
    put(&Path::new(root("codexcli")).join("orchestration"));
    // Only in a tool Wenlan doesn't manage.
    put(&Path::new(root("opencode")).join("elsewhere"));
    let renamed = Path::new(root("claudecode")).join("retro-v2");
    put(&renamed);
    // A folder without its SKILL.md holds nothing.
    std::fs::create_dir_all(home.path().join(root("cursor")).join("orchestration")).unwrap();

    let mut retro = adopted("retro", false, &["claudecode"], "Body.\n");
    retro
        .locations
        .insert("claudecode".into(), BTreeSet::from([renamed.clone()]));
    let summary = |name: &str, scope: HeldSkillScope| {
        one_skill(
            name.into(),
            HeldSkillStore::Personal,
            scope,
            files(&[("SKILL.md", "Body.\n")]),
            None,
            false,
        )
        .unwrap()
        .summary
    };
    let mut skills = vec![
        summary("everywhere", HeldSkillScope::Every),
        summary("orca-cli", HeldSkillScope::Every),
        summary("orchestration", HeldSkillScope::Every),
        summary("elsewhere", HeldSkillScope::Every),
        summary(
            "retro",
            HeldSkillScope::Tools {
                tools: vec!["claudecode".into()],
            },
        ),
        summary(
            "space-only",
            HeldSkillScope::Space {
                name: "writing".into(),
            },
        ),
    ];
    let tools = place_on_disk(
        home.path(),
        &["claudecode", "codexcli", "cursor"],
        &[retro],
        &mut skills,
    );
    assert_eq!(tools, ["claudecode", "codexcli", "cursor"]);
    let delivered: Vec<_> = skills
        .iter()
        .map(|skill| (skill.name.as_str(), skill.delivered.clone()))
        .collect();
    let some = |ids: &[&str]| Some(ids.iter().map(|id| id.to_string()).collect::<Vec<_>>());
    assert_eq!(
        delivered,
        [
            ("everywhere", some(&["claudecode", "codexcli", "cursor"])),
            ("orca-cli", some(&["claudecode", "codexcli"])),
            ("orchestration", some(&["codexcli"])),
            ("elsewhere", some(&[])),
            ("retro", some(&["claudecode"])),
            ("space-only", None),
        ]
    );
    assert!(skills[0].shared);
    assert!(!skills[1].shared, "all enabled tools must receive it");
    assert!(!skills[2].shared);
    assert_eq!(
        skills[2].only_tool_id, None,
        "Every scope has no keep-only source"
    );
    assert_eq!(skills[2].reason.as_deref(), Some(NOT_IN_EVERY_TOOL));
    assert_eq!(skills[4].only_tool_id.as_deref(), Some("claudecode"));
    assert_eq!(skills[4].only_tool.as_deref(), Some("Claude Code"));
    assert_eq!(
        skills[4].reason.as_deref(),
        Some("Will be shared to every tool on the next sync.")
    );
    assert_eq!(skills[1].reason.as_deref(), Some(NOT_IN_EVERY_TOOL));
    assert_eq!(skills[3].reason.as_deref(), Some(NOT_IN_ANY_TOOL));
    // Plain reasons for every surface: no command, no app, no contradiction.
    for skill in &skills[1..5] {
        let reason = skill.reason.as_deref().unwrap();
        assert!(!reason.contains("wenlan "), "{reason}");
        assert!(!reason.contains("Wenlan app"), "{reason}");
    }
    assert_eq!(skills.iter().filter(|skill| skill.shared).count(), 1);
}

/// A skill the setup holds for two of three tools is not promised to the
/// third by the next sync: no sync copies it there (B4 of the PR walk).
#[test]
fn ux_skill_42_a_skill_held_for_some_tools_says_so_and_promises_no_sync() {
    use wenlan_core::rulesync_personal::personal_target;
    let home = tempfile::tempdir().unwrap();
    let root = |tool: &str| personal_target(tool).unwrap().skills.destination;
    let mut partial = adopted("partial", false, &["claudecode", "codexcli"], "Body.\n");
    for tool in ["claudecode", "codexcli"] {
        let folder = Path::new(root(tool)).join("partial");
        std::fs::create_dir_all(home.path().join(&folder)).unwrap();
        std::fs::write(home.path().join(&folder).join("SKILL.md"), "Body.\n").unwrap();
        partial
            .locations
            .insert(tool.into(), BTreeSet::from([folder]));
    }
    let mut skills = vec![
        one_skill(
            "partial".into(),
            HeldSkillStore::Personal,
            HeldSkillScope::Tools {
                tools: vec!["claudecode".into(), "codexcli".into()],
            },
            files(&[("SKILL.md", "Body.\n")]),
            None,
            false,
        )
        .unwrap()
        .summary,
    ];
    place_on_disk(
        home.path(),
        &["claudecode", "codexcli", "cursor"],
        &[partial],
        &mut skills,
    );
    assert!(!skills[0].shared);
    assert_eq!(skills[0].reason.as_deref(), Some(IN_SOME_TOOLS_ONLY));
}

#[test]
fn held_skills_in_a_large_library_list_every_name_once() {
    // 100 names: the first 60 held personally, 40..80 saved, 50..100 from
    // the registry, so 30 names live in two stores and 10 in all three.
    let names_of = crate::large_library_fixture::skill_names(100);
    let long = "技能說明 a description far longer than a list row ".repeat(12);
    let registry_root = tempfile::tempdir().unwrap();
    for name in &names_of[50..] {
        install(registry_root.path(), name, &[], Verdict::Pass, Scope::All);
    }
    let registry = held_ready_skills(registry_root.path()).unwrap();
    assert!(registry.withheld.is_empty());
    let personal: Vec<AdoptedSkill> = names_of[..60]
        .iter()
        .map(|name| adopted(name, true, &["claudecode"], &skill_md(name, &long)))
        .collect();
    let saved = names_of[40..80]
        .iter()
        .map(|name| {
            (
                name.clone(),
                HeldSkillScope::Every,
                files(&[("SKILL.md", &skill_md(name, "Saved copy"))]),
            )
        })
        .collect();

    let skills = held_skills(&personal, saved, registry, &BTreeMap::new());

    let listed: Vec<&str> = skills.iter().map(|s| s.summary.name.as_str()).collect();
    assert_eq!(listed, names_of, "every name once, in order");
    let from = |store| skills.iter().filter(|s| s.summary.store == store).count();
    assert_eq!(from(HeldSkillStore::Personal), 60);
    assert_eq!(from(HeldSkillStore::Saved), 20);
    assert_eq!(from(HeldSkillStore::Registry), 20);
    let description = skills[0].summary.description.as_deref().unwrap();
    assert!(description.starts_with("技能說明"));
    // 300 characters and the mark that says it was cut, on a character edge.
    assert_eq!(description.chars().count(), 301);
    assert!(description.ends_with('…'), "{description}");
    assert_eq!(
        read_one(&skills, &names_of[0], None)
            .unwrap()
            .description
            .as_deref(),
        Some(long.trim())
    );
}

#[test]
fn ux_skill_42_wenlan_plugin_and_muse_bundle_copy_are_one_shared_skill_row() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".claude")).unwrap();
    std::fs::write(
        home.path().join(".claude/settings.json"),
        r#"{"enabledPlugins":{"wenlan@7xuanlu-wenlan":true}}"#,
    )
    .unwrap();
    let codex_home = home.path().join(".codex");
    std::fs::create_dir_all(&codex_home).unwrap();
    std::fs::write(
        codex_home.join("config.toml"),
        "[plugins.\"wenlan@7xuanlu-wenlan\"]\nenabled = true\n",
    )
    .unwrap();
    let muse_skill = home.path().join(".config/muse/skills/wenlan-brief");
    std::fs::create_dir_all(&muse_skill).unwrap();
    std::fs::write(
        muse_skill.join("SKILL.md"),
        skill_md("wenlan-brief", "Give a short project brief."),
    )
    .unwrap();
    std::fs::write(muse_skill.join(".wenlan-managed"), "012f2b943a2b2c0c").unwrap();

    let mut muse_copy = adopted(
        "wenlan-brief",
        false,
        &["musecode"],
        &skill_md("wenlan-brief", "Give a short project brief."),
    );
    muse_copy.files.insert(
        PathBuf::from(".wenlan-managed"),
        b"012f2b943a2b2c0c".to_vec(),
    );
    let personal = vec![muse_copy];
    let mut held = held_skills(
        &personal,
        Vec::new(),
        HeldRegistrySkills {
            ready: Vec::new(),
            withheld: BTreeSet::new(),
            unchecked: Vec::new(),
            unreadable: Vec::new(),
        },
        &BTreeMap::new(),
    );
    add_observed_wenlan_skills(
        home.path(),
        None,
        None,
        &["claudecode", "codexcli", "musecode"],
        &mut held,
    );
    assert_eq!(held.len(), 6);
    assert_eq!(
        held.iter()
            .filter(|skill| skill.summary.name == "brief")
            .count(),
        1,
        "the Muse copy and plugin delivery make one canonical brief row"
    );
    assert!(held.iter().any(|skill| {
        skill.summary.name == "brief" && skill.summary.store == HeldSkillStore::Builtin
    }));

    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    // Held for one tool though every tool has it (as deliver-work was on a
    // walk): in every tool means kept for every tool, so the two agree.
    summaries[0].scope = HeldSkillScope::Tools {
        tools: vec!["claudecode".into()],
    };
    let tools = place_on_disk(
        home.path(),
        &["claudecode", "codexcli", "musecode"],
        &personal,
        &mut summaries,
    );
    assert_eq!(tools, ["claudecode", "codexcli", "musecode"]);
    assert_eq!(summaries.len(), 6);
    assert_eq!(summaries[0].scope, HeldSkillScope::Every);
    assert_eq!(
        summaries[0]
            .delivered
            .as_deref()
            .unwrap()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["claudecode", "codexcli", "musecode"]
    );
    assert!(summaries[0].shared);
    assert_eq!(summaries.iter().filter(|summary| summary.shared).count(), 1);

    let mut no_claude_plugin = summaries.clone();
    // As on a walk: found only in Muse Code's folder, so it read as set there.
    no_claude_plugin[0].set_by = Some(wenlan_types::held_skills::SkillSetBy::PersonInTool {
        tool: "musecode".into(),
        also: vec![],
    });
    std::fs::write(
        home.path().join(".claude/settings.json"),
        r#"{"enabledPlugins":{"other@marketplace":true}}"#,
    )
    .unwrap();
    place_on_disk(
        home.path(),
        &["claudecode", "codexcli", "musecode"],
        &personal,
        &mut no_claude_plugin,
    );
    assert!(!no_claude_plugin[0].shared);
    assert_eq!(
        (
            no_claude_plugin[0].reason.as_deref(),
            no_claude_plugin[0].set_by.as_ref()
        ),
        (None, Some(&wenlan_types::held_skills::SkillSetBy::Wenlan))
    );
    assert_eq!(
        no_claude_plugin[0]
            .delivered
            .as_deref()
            .unwrap()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["codexcli", "musecode"]
    );
    // Known as Wenlan's own only from a saved share refusal (as on a walk):
    // the tile still says Wenlan set it, not the tool its copy was found in.
    let f = crate::rulesync_routes::tests::Fixture::new();
    f.adopt_from_plan();
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest.skill_share_reasons.insert(
        no_claude_plugin[0].name.clone(),
        super::super::share::WENLAN_OWN_SKILL_REASON.into(),
    );
    let mut saved = vec![HeldSkillSummary {
        shared: false,
        reason: None,
        set_by: Some(wenlan_types::held_skills::SkillSetBy::PersonInTool {
            tool: "musecode".into(),
            also: vec![],
        }),
        ..no_claude_plugin[0].clone()
    }];
    stated_reasons(&f.setup.home, &f.setup.data, &manifest, &mut saved);
    assert_eq!(
        saved[0].set_by,
        Some(wenlan_types::held_skills::SkillSetBy::Wenlan)
    );
}

#[test]
fn ux_skill_42_plugin_only_wenlan_skills_are_listed_and_counted_once_when_enabled() {
    let home = tempfile::tempdir().unwrap();
    let codex_home = home.path().join(".codex");
    std::fs::create_dir_all(&codex_home).unwrap();
    let managed = ["claudecode", "codexcli"];
    let mut held = Vec::new();

    add_observed_wenlan_skills(home.path(), Some(&codex_home), None, &managed, &mut held);
    assert!(held.is_empty(), "unknown plugin state does not create rows");

    std::fs::create_dir_all(home.path().join(".claude")).unwrap();
    std::fs::write(
        home.path().join(".claude/settings.json"),
        r#"{"enabledPlugins":{"wenlan@7xuanlu-wenlan":true}}"#,
    )
    .unwrap();
    std::fs::write(
        codex_home.join("config.toml"),
        "[plugins.\"wenlan@7xuanlu-wenlan\"]\nenabled = true\n",
    )
    .unwrap();

    add_observed_wenlan_skills(home.path(), Some(&codex_home), None, &managed, &mut held);
    assert_eq!(
        held.iter()
            .map(|skill| skill.summary.name.as_str())
            .collect::<Vec<_>>(),
        [
            "brief",
            "capture",
            "handoff",
            "how-i-work",
            "recall",
            "wenlan"
        ]
    );
    assert!(held
        .iter()
        .all(|skill| skill.summary.store == HeldSkillStore::Builtin));

    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    let tools = place_on_disk_at(
        home.path(),
        Some(&codex_home),
        None,
        &managed,
        &[],
        &mut summaries,
    );
    assert_eq!(tools, managed);
    assert_eq!(summaries.iter().filter(|skill| skill.shared).count(), 6);
    assert!(read_one(&held, "brief", None)
        .unwrap()
        .text
        .contains("Read the current Space-owned project Brief"));
    let entry = read_one(&held, "wenlan", None).unwrap();
    for (file, text) in [
        (
            "references/status.md",
            include_str!("../../../../plugin/skills/wenlan/references/status.md"),
        ),
        (
            "references/team.md",
            include_str!("../../../../plugin/skills/wenlan/references/team.md"),
        ),
    ] {
        assert!(entry.text.contains(&format!("]({file})")));
        let reference = read_one(&held, "wenlan", Some(file)).unwrap();
        assert_eq!(reference.text, text);
        assert_eq!(reference.version, entry.version);
        assert!(read_one(&held, "brief", Some(file)).is_err());
    }
    let list = skills_list(held.clone(), tools, Vec::new(), &BTreeMap::new());
    for summary in &list.skills {
        let read = read_one(&held, &summary.name, None).unwrap();
        assert_eq!(read.name, summary.name);
        assert_eq!(read.version, summary.version);
    }
}

#[test]
fn ux_skill_42_wenlan_owned_skill_list_matches_the_plugin_contract_shared_surface() {
    let contract: serde_json::Value =
        serde_json::from_str(include_str!("../../../../plugin-contract.json")).unwrap();
    let names: Vec<_> = contract["skills"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|skill| skill["status"] == "shared_now")
        .map(|skill| skill["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, WENLAN_OWN_SKILLS);
}

#[test]
fn ux_skill_42_kimi_code_and_desktop_bundle_copies_share_the_owned_skill_rows() {
    let home = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let managed = ["kimi_code", "kimi_desktop"];
    for name in WENLAN_OWN_SKILLS {
        let copy = wenlan_bundle_copy_name(name).unwrap();
        for root in [
            home.path().join(".agents/skills"),
            config
                .path()
                .join("kimi-desktop/daimon-share/daimon/skills"),
        ] {
            let folder = root.join(&copy);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("SKILL.md"), skill_md(&copy, "Wenlan skill")).unwrap();
            std::fs::write(folder.join(".wenlan-managed"), "test-version").unwrap();
        }
    }

    let mut held = Vec::new();
    add_observed_wenlan_skills(home.path(), None, Some(config.path()), &managed, &mut held);
    assert_eq!(held.len(), 6);
    assert!(held
        .iter()
        .all(|skill| skill.summary.store == HeldSkillStore::Builtin));
    assert!(read_one(&held, "brief", None).is_ok());

    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    let tools = place_on_disk_at(
        home.path(),
        None,
        Some(config.path()),
        &managed,
        &[],
        &mut summaries,
    );
    assert_eq!(tools, managed);
    assert!(summaries.iter().all(|skill| skill.shared));
    assert!(summaries.iter().all(|skill| {
        skill.delivered.as_deref().is_some_and(|delivered| {
            delivered.iter().map(String::as_str).collect::<Vec<_>>() == managed
        })
    }));
}

#[test]
fn ux_skill_42_kimi_unmarked_copy_does_not_count_as_delivered() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(".agents/skills");
    for (name, copy) in [("wenlan", "wenlan"), ("brief", "wenlan-brief")] {
        let folder = root.join(copy);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), skill_md(name, "Wenlan skill")).unwrap();
        std::fs::write(folder.join(".wenlan-managed"), "test-version").unwrap();
    }
    let managed = managed_targets(home.path(), None, std::iter::empty());
    assert_eq!(managed, ["kimi_code"]);
    let mut held = Vec::new();
    add_observed_wenlan_skills(home.path(), None, None, &managed, &mut held);
    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    std::fs::remove_file(root.join("wenlan-brief/.wenlan-managed")).unwrap();
    place_on_disk_at(home.path(), None, None, &managed, &[], &mut summaries);
    let brief = summaries
        .iter()
        .find(|skill| skill.name == "brief")
        .unwrap();
    assert!(!brief.shared, "an unmarked copy is not Wenlan delivery");
    assert!(brief.reason.is_none());
    let mut fresh = Vec::new();
    add_observed_wenlan_skills(home.path(), None, None, &managed, &mut fresh);
    assert!(fresh.iter().all(|skill| skill.summary.name != "brief"));
}

#[test]
fn ux_skill_42_kimi_installed_copies_contribute_to_the_skills_list_shared_count() {
    let home = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let managed = managed_targets(home.path(), Some(config.path()), std::iter::empty());
    assert!(managed.is_empty());

    let roots = [
        home.path().join(".agents/skills"),
        config
            .path()
            .join("kimi-desktop/daimon-share/daimon/skills"),
    ];
    for root in &roots {
        for name in WENLAN_OWN_SKILLS {
            let folder = root.join(wenlan_bundle_copy_name(name).unwrap());
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("SKILL.md"), skill_md(name, "Wenlan skill")).unwrap();
            std::fs::write(folder.join(".wenlan-managed"), "test-version").unwrap();
        }
    }
    let managed = managed_targets(home.path(), Some(config.path()), std::iter::empty());
    assert_eq!(managed, ["kimi_code", "kimi_desktop"]);

    let mut held = Vec::new();
    add_observed_wenlan_skills(home.path(), None, Some(config.path()), &managed, &mut held);
    let mut summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    let tools = place_on_disk_at(
        home.path(),
        None,
        Some(config.path()),
        &managed,
        &[],
        &mut summaries,
    );
    for (skill, summary) in held.iter_mut().zip(summaries) {
        skill.summary = summary;
    }
    let list = skills_list(held, tools, Vec::new(), &BTreeMap::new());
    assert_eq!(list.shared_count, 6);
    assert_eq!(list.tools, ["kimi_code", "kimi_desktop"]);
    assert_eq!(serde_json::to_value(list).unwrap()["sharedCount"], 6);
}

#[test]
fn ux_skill_42_kimi_bundle_does_not_reduce_user_skill_delivery() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join(".claude/skills/custom");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), skill_md("custom", "Custom")).unwrap();
    let kimi = home.path().join(".agents/skills/wenlan");
    std::fs::create_dir_all(&kimi).unwrap();
    std::fs::write(kimi.join("SKILL.md"), skill_md("wenlan", "Wenlan")).unwrap();
    std::fs::write(kimi.join(".wenlan-managed"), "test-version").unwrap();
    let managed = managed_targets(home.path(), None, ["claudecode"].into_iter());
    let mut held = held_skills(
        &[adopted(
            "custom",
            true,
            &["claudecode"],
            &skill_md("custom", "Custom"),
        )],
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    let mut summaries: Vec<_> = held.drain(..).map(|skill| skill.summary).collect();
    place_on_disk_at(home.path(), None, None, &managed, &[], &mut summaries);
    assert!(summaries[0].shared);
}

/// "Your skills" are the held ones and the ones a tool has that Wenlan does
/// not hold yet, each once by name: a name two tools have counts once, and a
/// held name is not listed again.
#[test]
fn ux_skill_12_not_held_skills_are_each_name_once() {
    let held = held_skills(
        &[adopted(
            "own",
            true,
            &["claudecode"],
            &skill_md("own", "Mine"),
        )],
        Vec::new(),
        Default::default(),
        &BTreeMap::new(),
    );
    let summaries: Vec<_> = held.iter().map(|skill| skill.summary.clone()).collect();
    let local =
        |name: &str, tool: &str, too_large: bool| wenlan_types::skill_registry::LocalSkill {
            name: name.into(),
            path: format!("/home/x/.{tool}/skills/{name}"),
            description: None,
            tool: Some(tool.into()),
            too_large,
        };
    let not = not_held(
        &summaries,
        vec![
            local("own", "codexcli", false),
            local("last30days", "claudecode", true),
            local("eli5", "claudecode", false),
            local("eli5", "codexcli", false),
            local("remotion-best-practices", "codexcli", true),
            local("remotion-best-practices", "claudecode", false),
        ],
    );
    let names: Vec<_> = not.iter().map(|skill| skill.name.as_str()).collect();
    assert_eq!(names, ["eli5", "last30days", "remotion-best-practices"]);
    assert!(not[1].too_large);
    assert_eq!(not[1].too_large_in, ["claudecode"]);
    // A skill two tools have names both, not only the first one found.
    assert_eq!(not[0].tools, ["claudecode", "codexcli"]);
    assert!(!not[0].too_large);
    // Too large if any copy is, and which one.
    assert!(not[2].too_large);
    assert_eq!(not[2].tools, ["codexcli", "claudecode"]);
    assert_eq!(not[2].too_large_in, ["codexcli"]);
}

/// For a team share, the copy every tool holds wins over another copy of
/// the same name listed first, and its files are the ones shared.
#[test]
fn held_for_a_team_share_prefers_the_copy_every_tool_holds() {
    let other = adopted("glossary", false, &["codexcli"], "Old text.\n");
    let claude = adopted("glossary", false, &["claudecode"], "Current text.\n");
    let gemini = adopted("glossary", false, &["geminicli"], "Current text.\n");
    let personal = [other, claude, gemini];
    let team = ForTeam {
        every: PERSONAL_TARGETS
            .iter()
            .filter(|target| ["claudecode", "geminicli"].contains(&target.id))
            .collect(),
        on_disk: &|_| None,
    };
    let (held, _) = held_and_key_like(
        &personal,
        Vec::new(),
        &BTreeSet::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
        Some(&team),
    );
    assert_eq!(held[0].summary.scope, HeldSkillScope::Every);
    assert_eq!(held[0].bytes["SKILL.md"], b"Current text.\n");
    // A person's own list keeps naming the tools of the first copy.
    let listed = held_skills(
        &personal,
        Vec::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
    );
    assert_eq!(
        listed[0].summary.scope,
        HeldSkillScope::Tools {
            tools: vec!["codexcli".into()]
        }
    );
}

/// UX-SKILL-35: a skill brought in from a tool and changed in Wenlan since is
/// read with the words every tool now has, not the ones it was brought in with.
#[test]
fn ux_skill_35_a_skill_is_read_with_the_words_the_tools_have() {
    let saved = |scope: HeldSkillScope| {
        vec![(
            "left".to_string(),
            scope,
            files(&[("SKILL.md", "Newer text.\n")]),
        )]
    };
    let read = |personal: AdoptedSkill, scope| {
        let mut held = held_skills(
            &[personal],
            saved(scope),
            HeldRegistrySkills::default(),
            &BTreeMap::new(),
        );
        assert_eq!(held.len(), 1);
        let left = held.remove(0);
        assert_eq!(left.summary.store, HeldSkillStore::Personal);
        String::from_utf8(left.bytes["SKILL.md"].clone()).unwrap()
    };
    let brought_in = || adopted("left", true, &["claudecode"], "Older text.\n");
    assert_eq!(read(brought_in(), HeldSkillScope::Every), "Newer text.\n");
    // A copy saved for one tool is not what the others have.
    let one = HeldSkillScope::Tools {
        tools: vec!["codexcli".into()],
    };
    assert_eq!(read(brought_in(), one.clone()), "Older text.\n");
    // Unless it is the only tool that has the skill.
    let codex_only = adopted("left", false, &["codexcli"], "Older text.\n");
    assert_eq!(read(codex_only, one), "Newer text.\n");
    // After a restore no tool is known to have the saved copy.
    let (held, _) = held_and_key_like(
        &[brought_in()],
        saved(HeldSkillScope::Every),
        &BTreeSet::from(["left".to_string()]),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
        None,
    );
    assert_eq!(held[0].bytes["SKILL.md"], b"Older text.\n");
    // The person's own version of an author's skill is what the tools have.
    let mut published = brought_in();
    published.upstream = Some(wenlan_types::rulesync::SkillUpstream::Npm {
        package: "left".into(),
        version: "1.0.0".into(),
        directory: String::new(),
    });
    assert_eq!(read(published, HeldSkillScope::Every), "Newer text.\n");
}

/// For a team share a saved copy is read first, and an adopted copy of the
/// same name that holds a key still keeps the name out.
#[test]
fn held_for_a_team_share_reads_the_saved_copy_and_still_blocks_a_key() {
    let team = ForTeam {
        every: PERSONAL_TARGETS
            .iter()
            .filter(|target| target.id == "claudecode")
            .collect(),
        on_disk: &|_| None,
    };
    let saved = |name: &str, text: &str| {
        (
            name.to_string(),
            HeldSkillScope::Every,
            files(&[("SKILL.md", text)]),
        )
    };
    let personal = [
        adopted("ship", true, &["claudecode"], "Adopted text.\n"),
        adopted("keyed", false, &["claudecode"], KEY_SHAPED),
    ];
    let (held, key_like) = held_and_key_like(
        &personal,
        vec![saved("ship", "Saved text.\n"), saved("keyed", "Clean.\n")],
        &BTreeSet::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
        Some(&team),
    );
    assert_eq!(names(&held), [("ship", HeldSkillStore::Saved)]);
    assert_eq!(held[0].bytes["SKILL.md"], b"Saved text.\n");
    assert_eq!(key_like, BTreeSet::from(["keyed".to_string()]));
}

/// A key in any adopted copy of a name keeps it out of a team share, even
/// when another, clean copy every tool holds is the one read; and a tool
/// folder's copy that holds a key never makes a skill count as in every
/// tool, while a `.DS_Store` beside an equal copy does not make it differ.
#[test]
fn held_for_a_team_share_blocks_a_key_in_any_copy_and_ignores_tool_state() {
    let keyed = adopted("glossary", false, &["codexcli"], KEY_SHAPED);
    let claude = adopted("glossary", false, &["claudecode"], "Current text.\n");
    let gemini = adopted("glossary", false, &["geminicli"], "Current text.\n");
    let every = || {
        PERSONAL_TARGETS
            .iter()
            .filter(|target| ["claudecode", "geminicli"].contains(&target.id))
            .collect()
    };
    let team = ForTeam {
        every: every(),
        on_disk: &|_| None,
    };
    let (held, key_like) = held_and_key_like(
        &[keyed, claude.clone(), gemini],
        Vec::new(),
        &BTreeSet::new(),
        HeldRegistrySkills::default(),
        &BTreeMap::new(),
        Some(&team),
    );
    assert!(held.is_empty(), "{:?}", names(&held));
    assert_eq!(key_like, BTreeSet::from(["glossary".to_string()]));

    let gemini_folder = |extra: &'static [(&'static str, &'static str)]| {
        move |folder: &Path| {
            folder.starts_with(".gemini").then(|| {
                let mut copy = files(&[("SKILL.md", "Current text.\n")]);
                copy.extend(files(extra));
                copy
            })
        }
    };
    let read = |on_disk: &dyn Fn(&Path) -> Option<SkillFiles>| {
        let team = ForTeam {
            every: every(),
            on_disk,
        };
        held_and_key_like(
            std::slice::from_ref(&claude),
            Vec::new(),
            &BTreeSet::new(),
            HeldRegistrySkills::default(),
            &BTreeMap::new(),
            Some(&team),
        )
        .0[0]
            .summary
            .scope
            .clone()
    };
    assert_eq!(
        read(&gemini_folder(&[(".DS_Store", "finder state")])),
        HeldSkillScope::Every
    );
    assert_eq!(
        read(&gemini_folder(&[("notes.env", KEY_SHAPED)])),
        HeldSkillScope::Tools {
            tools: vec!["claudecode".into()]
        }
    );
}

/// Copies whose front matter differs only in how it is written are the same
/// skill; a setting with another value, text or not, is not.
#[test]
fn same_skill_reads_every_front_matter_setting() {
    let md = |front: &str| files(&[("SKILL.md", &format!("---\n{front}---\nBody.\n"))]);
    let plain = md("name: x\ndescription: Do it\ndisable-model-invocation: true\n");
    assert!(same_skill(
        &plain,
        &md("name: x\ndescription: \"Do it\"\ndisable-model-invocation: true\n")
    ));
    assert!(!same_skill(
        &plain,
        &md("name: x\ndescription: Do it\ndisable-model-invocation: false\n")
    ));
    assert!(!same_skill(
        &md("name: x\nmetadata:\n  a:\n    b: 1\n"),
        &md("name: x\nmetadata:\n  a:\n  b: 1\n")
    ));
    assert!(!same_skill(
        &md("name: x\ndescription: Do it\nallowed-tools:\n  - Read\n"),
        &md("name: x\ndescription: Do it\nallowed-tools:\n  - Bash\n")
    ));
}

/// One list for every reader (UX-SKILL-12): the held skills, an installed
/// skill whose check said "warn" among them, then each skill a tool's folder
/// has that Wenlan does not hold, a too-large one too; each name once.
#[test]
fn ux_skill_12_the_list_names_held_installed_and_not_held_skills_once() {
    let root = tempfile::tempdir().unwrap();
    install(root.path(), "eli5", &[], Verdict::Warn, Scope::All);
    let registry = held_ready_skills(root.path()).unwrap();
    let personal = vec![adopted(
        "cite",
        true,
        &["claudecode"],
        &skill_md("cite", "Held"),
    )];
    let skills = held_skills(&personal, Vec::new(), registry, &BTreeMap::new());
    let summaries: Vec<_> = skills.iter().map(|skill| skill.summary.clone()).collect();
    let local =
        |name: &str, tool: &str, too_large: bool| wenlan_types::skill_registry::LocalSkill {
            name: name.into(),
            path: format!("/home/{tool}/{name}"),
            description: None,
            tool: Some(tool.into()),
            too_large,
        };
    let scanned = vec![
        local("cite", "claudecode", false),
        local("eli5", "claudecode", false),
        local("huge", "claudecode", true),
        local("huge", "codexcli", true),
    ];
    let not_held = not_held(&summaries, scanned);
    let mut listed: Vec<&str> = summaries.iter().map(|skill| skill.name.as_str()).collect();
    listed.extend(not_held.iter().map(|skill| skill.name.as_str()));
    assert_eq!(listed, ["cite", "eli5", "huge"]);
    assert!(not_held[0].too_large);
}

/// An installed skill whose safety check said "warn" is listed once by
/// name, in no tool and with why, so every list counts it; but its text is
/// never read and a team share never sees it.
#[test]
fn ux_skill_12_a_skill_whose_check_did_not_pass_is_named_but_never_read_or_shared() {
    let f = crate::rulesync_routes::tests::Fixture::new();
    f.adopt_from_plan();
    let root = tempfile::tempdir().unwrap();
    install(root.path(), "eli5", &[], Verdict::Warn, Scope::All);
    let skills = held_skills(
        &[],
        Vec::new(),
        held_ready_skills(root.path()).unwrap(),
        &BTreeMap::new(),
    );
    let rows: Vec<_> = skills.iter().filter(|s| s.summary.name == "eli5").collect();
    assert_eq!(rows.len(), 1);
    let row = &rows[0].summary;
    assert!(row.withheld);
    assert!(!row.shared);
    assert!(row.files.is_empty());
    assert_eq!(row.scope, HeldSkillScope::Tools { tools: Vec::new() });
    assert_eq!(row.reason.as_deref(), Some(CHECK_FAILED_REASON));
    let refused = read_one(&skills, "eli5", None).unwrap_err();
    assert!(refused.starts_with("held_skill_withheld:"), "{refused}");
    assert!(!refused.contains("Body of eli5"), "{refused}");
    // The reasons a tile states after the disk is read leave it as it is.
    let mut summaries = vec![row.clone()];
    let manifest = f.setup.load().unwrap().unwrap();
    stated_reasons(&f.setup.home, &f.setup.data, &manifest, &mut summaries);
    assert_eq!(summaries[0].reason.as_deref(), Some(CHECK_FAILED_REASON));
    // A team share does not see it.
    let team = held_for_team_in(&f.setup, root.path()).unwrap();
    assert!(!team.skills.contains_key("eli5"));
}

/// UX-SKILL-12 on a real-shape setup: a skill a tool holds that is too large
/// for Wenlan to take in is not held, and the list route names it once,
/// too large, beside the held ones: the CLI, the AI tools and the page read
/// the same names.
#[test]
fn ux_skill_12_a_too_large_skill_a_tool_holds_is_listed_once_as_not_held() {
    let f = crate::rulesync_routes::tests::Fixture::new();
    for folder in [".claude/skills/cite", ".claude/skills/huge/data"] {
        std::fs::create_dir_all(f.setup.home.join(folder)).unwrap();
    }
    f.write(".claude/skills/cite/SKILL.md", &skill_md("cite", "Cite"));
    f.write(".claude/skills/huge/SKILL.md", &skill_md("huge", "Huge"));
    // Over what the setup brings in (2048 entries), so it is not held.
    for index in 0..2100 {
        f.write(&format!(".claude/skills/huge/data/{index}.txt"), "x");
    }
    f.adopt_from_plan();
    let registry = tempfile::tempdir().unwrap();
    let (held, _, _) = gather_in(&f.setup, registry.path(), true, false).unwrap();
    let summaries: Vec<_> = held.into_iter().map(|skill| skill.summary).collect();
    let scanned = crate::rulesync_registry::scan_sources(
        registry.path(),
        &f.setup.home,
        &BTreeSet::new(),
        false,
    );
    let not_held = not_held(&summaries, scanned_not_in_setup(&f.setup, scanned));
    let mut names: Vec<&str> = summaries.iter().map(|skill| skill.name.as_str()).collect();
    names.extend(not_held.iter().map(|skill| skill.name.as_str()));
    names.retain(|name| ["cite", "huge"].contains(name));
    assert_eq!(names, ["cite", "huge"], "{summaries:?} {not_held:?}");
    let huge = not_held
        .iter()
        .find(|skill| skill.name == "huge")
        .expect("the too-large skill is listed as not held");
    assert!(huge.too_large, "{huge:?}");
}

/// The scan as the Skills page and the list route read it: what the setup
/// holds is left out.
fn scanned_not_in_setup(
    setup: &Setup,
    mut scanned: Vec<wenlan_types::skill_registry::LocalSkill>,
) -> Vec<wenlan_types::skill_registry::LocalSkill> {
    let held = crate::rulesync_routes::personal_skill_names_in(setup);
    scanned.retain(|skill| !held.contains(&skill.name));
    scanned
}

/// UX-SKILL-12: a skill added to one tool later that is over the take-in
/// size limit by bytes (one file over 1 MiB) is not held, and the list route
/// names it once as not held and too large, from the same scan the Skills
/// page reads, so the CLI, the AI tools and the page list the same names.
#[test]
fn ux_skill_12_a_skill_too_large_by_bytes_is_listed_once_as_not_held() {
    let f = crate::rulesync_routes::tests::Fixture::new();
    for folder in [".claude/skills/cite", ".codex"] {
        std::fs::create_dir_all(f.setup.home.join(folder)).unwrap();
    }
    f.write(".claude/skills/cite/SKILL.md", &skill_md("cite", "Cite"));
    f.adopt_from_plan();
    f.sync_with("");
    std::fs::create_dir_all(f.setup.home.join(".claude/skills/big")).unwrap();
    f.write(".claude/skills/big/SKILL.md", &skill_md("big", "Big"));
    f.write(".claude/skills/big/blob.txt", &"x".repeat(1024 * 1024 + 1));
    for _ in 0..2 {
        assert!(f.sync_with("").blocked.is_empty());
    }
    let registry = tempfile::tempdir().unwrap();
    let (held, _, _) = gather_in(&f.setup, registry.path(), true, false).unwrap();
    let summaries: Vec<_> = held.into_iter().map(|skill| skill.summary).collect();
    let scanned = crate::rulesync_registry::scan_sources(
        registry.path(),
        &f.setup.home,
        &BTreeSet::new(),
        false,
    );
    // What the Skills page lists beside the held skills.
    let page: Vec<String> = scanned_not_in_setup(&f.setup, scanned.clone())
        .into_iter()
        .filter(|skill| !summaries.iter().any(|held| held.name == skill.name))
        .map(|skill| skill.name)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let not_held = not_held(&summaries, scanned_not_in_setup(&f.setup, scanned));
    let listed: Vec<String> = not_held.iter().map(|skill| skill.name.clone()).collect();
    assert_eq!(listed, ["big"], "{summaries:?}");
    assert_eq!(listed, page);
    assert!(not_held[0].too_large && not_held[0].too_large_in == ["claudecode"]);
    assert!(!summaries.iter().any(|skill| skill.name == "big"));
}

/// UX-SKILL-42: the page reads the folder from the end of these words.
#[test]
fn ux_skill_42_a_skill_too_long_to_show_names_its_file() {
    let named = too_long_words(Some(Path::new(".claude/skills/orca.cli")));
    assert!(named.starts_with("held_skill_file_too_long:"), "{named}");
    assert!(
        named.ends_with(" To read it, open SKILL.md in ~/.claude/skills/orca.cli."),
        "{named}"
    );
    let unnamed = too_long_words(None);
    assert!(
        unnamed.starts_with("held_skill_file_too_long:"),
        "{unnamed}"
    );
    assert!(!unnamed.contains(" in ~/"), "{unnamed}");
}

/// UX-SKILL-42: the folder named is one that still holds the skill's file.
#[test]
fn ux_skill_42_a_long_skills_folder_is_one_that_still_has_it() {
    let f = crate::rulesync_routes::tests::Fixture::new();
    std::fs::create_dir_all(f.setup.home.join(".claude/skills/ship")).unwrap();
    f.write(".claude/skills/ship/SKILL.md", &skill_md("ship", "Ship"));
    f.adopt_from_plan();
    let folder = tool_folder_of(&f.setup, "ship").unwrap().unwrap();
    assert_eq!(folder.file_name().unwrap(), "ship");
    assert!(f.setup.home.join(&folder).join("SKILL.md").is_file());

    let manifest = f.setup.load().unwrap().unwrap();
    let places = manifest
        .master
        .skills
        .iter()
        .flat_map(|skill| skill.locations.values().flatten());
    for place in places {
        let _ = std::fs::remove_file(f.setup.home.join(place).join("SKILL.md"));
    }
    assert_eq!(tool_folder_of(&f.setup, "ship").unwrap(), None);
    assert_eq!(tool_folder_of(&f.setup, "another").unwrap(), None);
}

#[test]
fn regression_held_and_removed_saved_tool_ids_match_personal_targets() {
    let old = skill_md("eli5", "Original");
    let new = skill_md("eli5", "Updated");
    let personal = [adopted(
        "eli5",
        false,
        &["claudecode", "antigravity-ide"],
        &old,
    )];
    let scope = |tools: &[&str]| HeldSkillScope::Tools {
        tools: tools.iter().map(|tool| (*tool).into()).collect(),
    };
    for (tools, expected) in [
        (vec!["claude_code", "antigravity"], "Updated"),
        (vec!["claude_code"], "Original"),
    ] {
        let held = held_skills(
            &personal,
            vec![("eli5".into(), scope(&tools), files(&[("SKILL.md", &new)]))],
            HeldRegistrySkills::default(),
            &BTreeMap::new(),
        );
        assert!(read_one(&held, "eli5", None)
            .unwrap()
            .text
            .contains(expected));
    }
}

#[test]
fn regression_held_and_removed_absent_keep_own_tool_is_not_expected_in_skills() {
    let f = crate::rulesync_routes::tests::Fixture::new();
    let body = skill_md("eli5", "Example");
    for folder in [".claude/skills/eli5", ".codex/skills/eli5"] {
        f.write(&format!("{folder}/SKILL.md"), &body);
    }
    f.adopt_from_plan();
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest
        .master
        .kept_own_rule_files
        .insert("musecode".into());
    let skill = manifest
        .master
        .skills
        .iter_mut()
        .find(|s| s.name == "eli5")
        .unwrap();
    skill.targets.insert("musecode".into());
    skill.locations.insert(
        "musecode".into(),
        BTreeSet::from([PathBuf::from(".config/muse/skills/eli5")]),
    );
    manifest.skill_share_undo.insert(
        "eli5".into(),
        super::super::SkillShareUndo {
            source_tool: "claudecode".into(),
            source_version: None,
            source_folder: None,
            source_tree_version: None,
            added: BTreeMap::new(),
        },
    );
    f.setup.save(&manifest).unwrap();
    let receipts = auto_share_receipts(&f.setup, &manifest);
    assert_eq!(receipts.len(), 1);
    assert!(receipts[0].complete, "{receipts:?}");
    let registry = tempfile::tempdir().unwrap();
    let (held, tools, _) = gather_in(&f.setup, registry.path(), true, false).unwrap();
    assert!(!tools.iter().any(|tool| tool == "musecode"), "{tools:?}");
    let mut summary = held
        .iter()
        .find(|skill| skill.summary.name == "eli5")
        .unwrap()
        .summary
        .clone();
    assert!(summary.shared, "{summary:?}");
    summary.shared = false;
    let removed = BTreeSet::from([PathBuf::from(".config/muse/skills/eli5")]);
    assert!(not_in_tools(
        &f.setup.home,
        &removed,
        &BTreeSet::new(),
        &manifest,
        &summary
    )
    .is_none());
    assert!(f
        .setup
        .load()
        .unwrap()
        .unwrap()
        .master
        .kept_own_rule_files
        .contains("musecode"));
}

#[test]
fn regression_held_and_removed_absent_keep_own_tool_is_not_a_skill_holder() {
    let f = crate::rulesync_routes::tests::Fixture::new();
    f.write(".claude/skills/eli5/SKILL.md", &skill_md("eli5", "Example"));
    f.adopt_from_plan();
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest
        .master
        .kept_own_rule_files
        .insert("musecode".into());
    manifest
        .master
        .skills
        .iter_mut()
        .find(|s| s.name == "eli5")
        .unwrap()
        .locations
        .insert(
            "musecode".into(),
            BTreeSet::from([PathBuf::from(".claude/skills/eli5")]),
        );
    let holders = super::super::skill_holders_in(&f.setup.home, &manifest, &["eli5".into()]);
    assert!(
        !holders["eli5"].iter().any(|tool| tool == "Muse Code"),
        "{holders:?}"
    );
}

#[test]
fn regression_held_and_removed_kept_tool_reason_excludes_only_absent_tool() {
    use wenlan_types::rulesync_skill::SavedSkillTool::{ClaudeCode, MuseCode};
    let f = crate::rulesync_routes::tests::Fixture::new();
    f.adopt_from_plan();
    let mut manifest = f.setup.load().unwrap().unwrap();
    manifest
        .master
        .kept_own_rule_files
        .insert("musecode".into());
    assert_eq!(
        kept_tool_reason(&f.setup.home, &manifest, &[ClaudeCode, MuseCode]),
        "You chose to keep this skill only in Claude Code."
    );
    assert_eq!(
        kept_tool_reason(&f.setup.home, &manifest, &[MuseCode]),
        "Wenlan cannot find the folders of the tools you chose for this skill."
    );
    manifest.master.kept_own_rule_files.remove("musecode");
    assert_eq!(
        kept_tool_reason(&f.setup.home, &manifest, &[MuseCode]),
        "You chose to keep this skill only in Muse Code."
    );
}
