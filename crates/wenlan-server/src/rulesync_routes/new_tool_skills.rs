// SPDX-License-Identifier: Apache-2.0
//! A new skill the person puts in one tool's folder by hand after the setup
//! was brought in is held like the skills Bring in found (Product goal: one
//! shared harness; UX-SKILL-42). The sync takes it in as a skill of that
//! tool, and the automatic share after it gives it to every other tool, with
//! Undo. A folder Bring in would also have left where it is (one that holds
//! a key or a link) stays where it is, and the log says why once.

use super::*;
use wenlan_core::rulesync_adopt::AdoptionTarget;

impl Setup {
    /// Take in each new hand-added skill a sync found. One that cannot be
    /// taken in stays in its tool; a failure never stops the others.
    pub(super) fn take_in_new_tool_skills(&self) -> Result<Vec<String>> {
        let mut taken = Vec::new();
        for skill in rulesync_registry::new_tool_skills(&self.data)? {
            let version = format!("{}", skill.folder.display());
            if auto_share_retry::waiting(&self.data, &skill.name, &version) {
                continue;
            }
            match self.take_in_new_tool_skill(&skill) {
                Ok(Some(true)) => {
                    auto_share_retry::settled(&self.data, &skill.name);
                    taken.push(skill.name);
                }
                // Not one to take in (its name is held, its folder is left
                // alone or was delivered, its tool is not set up): settled
                // until the folder changes, so no sync reads it again and it
                // holds no place among the quiet drafts.
                Ok(Some(false)) => {
                    if let Err(error) =
                        rulesync_registry::settle_new_tool_skill(&self.data, &skill.folder)
                    {
                        tracing::warn!(skill = %skill.name, "[skills] could not settle a new skill: {error:#}");
                    }
                }
                // No setup taken in yet: Bring in finds it then.
                Ok(None) => {}
                Err(error) => {
                    // Logged once per folder; the next try waits.
                    if auto_share_retry::failures(&self.data, &skill.name, &version) == 0 {
                        tracing::info!(
                            skill = %skill.name,
                            "[skills] a new skill stays in its tool: {error:#}"
                        );
                    }
                    auto_share_retry::failed(&self.data, &skill.name, &version);
                }
            }
        }
        Ok(taken)
    }

    /// `Some(true)` once taken in, `Some(false)` for a skill that stays in
    /// its tool, `None` without a setup taken in.
    fn take_in_new_tool_skill(
        &self,
        skill: &rulesync_registry::NewToolSkill,
    ) -> Result<Option<bool>> {
        let _lock = self.lock()?;
        let Some(mut manifest) = self
            .adoptable_manifest()?
            .filter(|manifest| manifest.adopted && !manifest.settings_only)
        else {
            return Ok(None);
        };
        let target = PERSONAL_TARGETS
            .iter()
            .find(|target| target.tool == skill.tool)
            .context("unknown personal skill target")?;
        if !manifest.master.enrolls_target(target.id)
            || manifest
                .master
                .skills
                .iter()
                .any(|held| held.name == skill.name)
            || manifest
                .unmanaged_skills
                .iter()
                .any(|folder| skill.folder.starts_with(folder))
            || manifest.delivered.contains_key(&skill.folder)
        {
            return Ok(Some(false));
        }
        let skills_root = skill
            .folder
            .parent()
            .context("a skill folder has no parent")?
            .to_owned();
        let adoption = wenlan_core::rulesync_adopt::discover(
            &self.home,
            &[AdoptionTarget {
                tool: target.id.into(),
                rules_path: None,
                skills_path: Some(skills_root),
            }],
        )?;
        if let Some(skip) = adoption
            .skipped
            .iter()
            .find(|(path, _)| path.starts_with(&skill.folder) || skill.folder.starts_with(path))
        {
            bail!("{}", skip.1.reason);
        }
        ensure!(
            !adoption
                .links
                .keys()
                .any(|path| path.starts_with(&skill.folder)),
            "it contains a link or another item that is not a plain file"
        );
        let Some(adopted) = adoption.skills.iter().find(|adopted| {
            adopted
                .locations
                .get(target.id)
                .is_some_and(|folders| folders.contains(&skill.folder))
        }) else {
            return Ok(Some(false));
        };
        ensure!(
            adopted.name == skill.name,
            "the folder's skill name changed since the sync"
        );
        let root = self.home_files()?;
        let mut operations = Vec::new();
        for (path, file) in adoption
            .files
            .iter()
            .filter(|(path, _)| path.starts_with(&skill.folder))
        {
            let seen = root.read(path, true)?;
            ensure!(
                adoption_entry_matches(&file.before, &seen),
                "{} changed while Wenlan read it",
                path.display()
            );
            let kind = if seen.is_directory() {
                Kind::Directory
            } else {
                Kind::Skill
            };
            operations.push(Pending {
                path: path.clone(),
                seen: seen.clone(),
                desired: seen,
                kind: Some(kind),
                allow_link: false,
            });
        }
        ensure!(!operations.is_empty(), "the skill folder is empty");
        for (path, status) in
            self.run_batch(&root, &mut manifest, operations, BatchMode::Extend, None)?
        {
            ensure!(
                status == ApplyOutcome::Applied,
                "{} changed while Wenlan took it in",
                path.display()
            );
        }
        manifest.master.skills.push(AdoptedSkill {
            name: adopted.name.clone(),
            shared: false,
            targets: BTreeSet::from([target.id.to_owned()]),
            locations: BTreeMap::from([(
                target.id.to_owned(),
                BTreeSet::from([skill.folder.clone()]),
            )]),
            files: adopted.files.clone(),
            upstream: adopted.upstream.clone(),
        });
        manifest.extension_paths.clear();
        self.save(&manifest)?;
        // Under the setup lock, so no other take-in reads the draft again.
        rulesync_registry::forget_new_tool_skill(&self.data, &skill.folder)?;
        drop(_lock);
        tracing::info!(skill = %skill.name, "[skills] took in a new skill found in {}", target.tool.display_name());
        Ok(Some(true))
    }
}
