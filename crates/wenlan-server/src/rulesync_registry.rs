// SPDX-License-Identifier: Apache-2.0
//! Feed confirmed registry sources to the personal tool-file applier.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, Result};
use wenlan_core::{rulesync_personal, skill_registry as registry};
use wenlan_types::{rulesync::RulesSyncReport, skill_registry::LocalSkill};

#[path = "rulesync_skill_routes.rs"]
mod saved_skills;
#[cfg(test)]
pub(crate) use saved_skills::ai_tool as skill_ai_tool;
#[cfg(test)]
pub(crate) use saved_skills::all_renderers;
pub(crate) use saved_skills::catch_up_is_plain;
pub(crate) use saved_skills::has_waiting_agent_save;
pub(crate) use saved_skills::remove_saved_source_in;
pub(crate) use saved_skills::require_personal_scope;
pub(crate) use saved_skills::MissingSkillCopy;
#[cfg(test)]
pub(crate) use saved_skills::{
    accept_only_tool_proposal, cut_off_for_test, flow_agent_save_where, hold_for_test,
    ignore_for_test, keep_for_test, leave_out_for_test, propose_for_test, review_and_settle,
    review_only_tool_proposal, send_for_test, stack_for_test, unfold_same_for_test,
};
pub(crate) use saved_skills::{
    accept_skill_review, authored_rows, check_skill_format, clear_delivery_state,
    collect_tool_proposals_beside, discard_web_skill, forget_new_tool_skill,
    forget_removed_by_hand, has_pending_skill_reviews, ignored_skill_folders,
    kept_and_held_skill_names, kept_for_tools_only, kept_skill_key_names, kept_skill_names,
    kept_skill_savers, kept_skill_sources, leave_kept_copies, leave_out_removed_copies,
    new_tool_skills, offer_from_library, pending_skill_reviews, prepare_skill_review,
    propose_web_skill, register, released_skill_folders, remove_saved_source,
    removed_by_hand_folders, removed_by_hand_times, restored_skills, retained_new_skill_folders,
    saved_skill_deliveries, settle_caught_up, settle_new_tool_skill, share_tool_skills,
    skill_proposal_ids, take_back_kept_copies, withdraw_ai_skills, ApprovedSkills, ManagedSkill,
    NewToolSkill, SavedSkillDeliveries, SkillHome, SkillModes, SkillStore, TakenIn, WebSkillBase,
    WebSkillCheck,
};
#[cfg(test)]
pub(crate) use saved_skills::{expire_outdated_for_test, forget_outdated_content_for_test};
pub(crate) use saved_skills::{
    flow_agent_save, is_sent_edit, may_send_edit, send_tool_edits, send_tool_edits_left_for,
    sent_edit_lines, undo_saved_skill, undo_sent_edit, untold_skills,
};
pub(crate) use saved_skills::{outdated_skill_for, outdated_skill_lines, outdated_web_ids};
#[cfg(test)]
pub(crate) use saved_skills::{save_skill_on, Submitter};

// The registry swaps source directories in place. A snapshot taken during
// the swap could mistake an in-progress update for a removal. Release this
// lock before entering the applier, which may take another snapshot.
static SOURCES_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn with_sources_lock<T>(work: impl FnOnce() -> T) -> Result<T> {
    let _lock = SOURCES_LOCK
        .lock()
        .map_err(|_| anyhow!("the skill registry was interrupted"))?;
    Ok(work())
}

pub(crate) fn installed_sources() -> Result<BTreeMap<String, BTreeMap<PathBuf, Vec<u8>>>> {
    with_sources_lock(|| registry::personal_sources(&registry::default_wenlan_root()))?
}

/// What Wenlan holds, by name, for telling a new skill from a copy of a held
/// one. A stored skill that fails its checks is held by name only, so it never
/// makes the other skills in the tools look new. `None` when the store cannot
/// be listed at all.
pub(crate) fn held_for_review() -> Option<BTreeMap<String, BTreeMap<PathBuf, Vec<u8>>>> {
    with_sources_lock(|| registry::held_personal_sources(&registry::default_wenlan_root()))
        .ok()?
        .ok()
}

/// The names `held_for_review` holds, without reading each skill's files.
pub(crate) fn held_names_for_review() -> Option<std::collections::BTreeSet<String>> {
    with_sources_lock(|| registry::held_personal_names(&registry::default_wenlan_root()))
        .ok()?
        .ok()
}

/// A person can also take skills in from each of the delivery folders. The
/// folders Wenlan placed for a team (`team_folders`, by path under `home`)
/// are the team's, not the person's, and are left out (UX-SKILL-SHARE-3).
pub(crate) fn scan_sources(
    root: &Path,
    home: &Path,
    team_folders: &BTreeSet<PathBuf>,
    keep_tool_copies: bool,
) -> Vec<LocalSkill> {
    let dirs: Vec<_> = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .flat_map(|target| target.skill_roots().map(|root| home.join(root)))
        .collect();
    registry::scan_local_in_home(root, &dirs, home, keep_tool_copies, |dir| {
        dir.strip_prefix(home)
            .is_ok_and(|under| team_folders.contains(under))
    })
}

pub(crate) fn invoke_delivery() -> Result<RulesSyncReport> {
    crate::rulesync_routes::sync_registry_now()
}

/// "Use in all tools" for skills only one tool has. `None` when the tool
/// setup has not been brought in, so there is nothing to share them through.
pub(crate) fn use_in_all_tools(
    names: Vec<String>,
) -> Result<Option<(wenlan_types::skill_registry::SkillImportResult, Vec<String>)>> {
    crate::rulesync_routes::share_tool_skills_now(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use wenlan_types::skill_registry::Scope;

    fn skill(home: &Path, folder: &str, markdown: &str) -> PathBuf {
        let path = home.join(folder);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("SKILL.md"), markdown).unwrap();
        path
    }

    #[test]
    fn ux_skill_42_a_scanned_skill_over_the_take_in_limits_says_so() {
        let scratch = tempfile::tempdir().unwrap();
        let (root, home) = (scratch.path().join("wenlan"), scratch.path().join("home"));
        let small = skill(
            &home,
            ".claude/skills/small",
            "---\nname: small\n---\nText.\n",
        );
        let many = skill(
            &home,
            ".claude/skills/many",
            "---\nname: many\n---\nText.\n",
        );
        fs::create_dir(many.join("data")).unwrap();
        for index in 0..100 {
            fs::write(many.join(format!("data/{index}.txt")), "x").unwrap();
        }
        let found = scan_sources(&root, &home, &BTreeSet::new(), false);
        let large = |name: &str| {
            found
                .iter()
                .find(|skill| skill.name == name)
                .unwrap()
                .too_large
        };
        assert!(large("many") && !large("small"));
        // The scan and the take-in agree.
        assert!(registry::import_local_fully_shown(&root, &many, 1).is_err());
        assert!(registry::import_local_fully_shown(&root, &small, 1).is_ok());
    }

    #[test]
    fn ux_skill_42_a_skill_that_holds_a_key_is_never_taken_in() {
        let scratch = tempfile::tempdir().unwrap();
        let (root, home) = (scratch.path().join("wenlan"), scratch.path().join("home"));
        let keyed = skill(
            &home,
            ".claude/skills/keyed",
            "---\nname: keyed\n---\nText.\n",
        );
        fs::write(
            keyed.join("config.env"),
            "SERVICE_TOKEN=Z8sm1sFz7dJ5dKwS9E4nyP2g_87\n",
        )
        .unwrap();
        let refused = registry::import_local_fully_shown(&root, &keyed, 1).unwrap_err();
        assert!(
            refused.to_string().contains("looks like a key"),
            "{refused}"
        );
        assert!(registry::personal_sources(&root).unwrap().is_empty());
    }

    #[test]
    fn ux_skill_42_a_scanned_skill_names_the_tool_whose_folder_holds_it() {
        let scratch = tempfile::tempdir().unwrap();
        let (root, home) = (scratch.path().join("wenlan"), scratch.path().join("home"));
        skill(
            &home,
            ".claude/skills/solo",
            "---\nname: solo\n---\nText.\n",
        );
        let found = scan_sources(&root, &home, &BTreeSet::new(), false);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].tool.as_deref(), Some("claudecode"));
        skill(
            &home,
            ".agents/skills/solo",
            "---\nname: solo\n---\nText.\n",
        );
        assert_eq!(scan_sources(&root, &home, &BTreeSet::new(), false).len(), 1);
    }

    #[test]
    fn rulesync_registry_snapshot_uses_author_bytes_and_only_all_spaces() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("wenlan");
        let home = scratch.path().join("home");
        let markdown = "\u{feff}---\nname: example\n---\nAuthor content.\n";
        let source = skill(&home, ".claude/skills/example", markdown);
        fs::create_dir(source.join("assets")).unwrap();
        fs::write(source.join("assets/data.bin"), [0, 255]).unwrap();
        registry::import_local_fully_shown(&root, &source, 1).unwrap();
        registry::set_additions(&root, "example", "My addition.").unwrap();
        skill(&root, "skills/handmade", "Unauthorised registry source.\n");
        fs::write(root.join("skills/example/SKILL.md"), "Edited ready copy.\n").unwrap();

        let sources = registry::personal_sources(&root).unwrap();
        let files = &sources["example"];
        assert_eq!(sources.len(), 1);
        assert_eq!(files.len(), 2);
        assert_eq!(
            files[Path::new("SKILL.md")],
            format!("{markdown}\n## My additions\n\nMy addition.\n").into_bytes()
        );
        assert_eq!(files[Path::new("assets/data.bin")], vec![0, 255]);

        registry::set_scope(
            &root,
            "example",
            Scope::Space {
                name: "Work".into(),
            },
        )
        .unwrap();
        assert!(registry::personal_sources(&root).unwrap().is_empty());
    }

    #[test]
    fn rulesync_registry_snapshot_rejects_corruption_instead_of_reporting_a_removal() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("wenlan");
        let source = skill(scratch.path(), "example", "Author content.\n");
        registry::import_local_fully_shown(&root, &source, 1).unwrap();
        let control = root.join("skills/example/.wenlan");
        fs::write(control.join("author/SKILL.md"), "Unreviewed replacement.\n").unwrap();
        assert!(registry::personal_sources(&root)
            .unwrap_err()
            .to_string()
            .contains("differ"));

        fs::write(control.join("skill.json"), "incomplete registry record").unwrap();
        assert!(registry::personal_sources(&root)
            .unwrap_err()
            .to_string()
            .contains("example"));
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_registry_scan_finds_known_paths_without_reading_outside_home() {
        let scratch = tempfile::tempdir().unwrap();
        let home = scratch.path().join("home");
        let root = scratch.path().join("wenlan");
        let claude = skill(&home, ".claude/skills/claude", "Claude copy.\n");
        let codex = skill(&home, ".codex/skills/codex", "Codex copy.\n");
        let agents = skill(&home, ".agents/skills/shared", "Shared copy.\n");
        let outside = skill(scratch.path(), "outside", "Outside the tool home.\n");
        std::os::unix::fs::symlink(&outside, claude.with_file_name("outside")).unwrap();
        let skill_link = codex.with_file_name("linked-file");
        fs::create_dir(&skill_link).unwrap();
        std::os::unix::fs::symlink(outside.join("SKILL.md"), skill_link.join("SKILL.md")).unwrap();

        assert_eq!(
            scan_sources(&root, &home, &BTreeSet::new(), false)
                .into_iter()
                .map(|skill| PathBuf::from(skill.path))
                .collect::<Vec<_>>(),
            vec![claude, codex, agents],
        );
    }
}
