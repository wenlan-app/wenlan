// SPDX-License-Identifier: Apache-2.0

//! The skills a team's owner shared Everywhere, in each AI tool's own skills
//! folder on a teammate's computer (UX-SKILL-SHARE-2).
//!
//! Each file and folder Wenlan puts there is a [`Kind::TeamSkill`] delivery
//! in the manifest, so it is tracked like every other delivery: Restore
//! takes it away, and a pass takes it away once the owner stops sharing it
//! or the person switches the team's Everywhere rules and skills off here.
//! Only what Wenlan placed, unchanged, is ever removed.
//!
//! The person's own skill of the same name always wins: the team's is not
//! put in any tool (or is taken back out, when unchanged) and the name is
//! kept in [`Manifest::team_skills_yours`] so the received list can say so.

use super::*;
use wenlan_core::shared_space::ReceivedSkill;

/// A team skill folder Wenlan placed was changed in the tool. Nothing is
/// written over it.
const CHANGED_HERE: &str = "This team skill was changed in the tool, so Wenlan left it as it is. To get the team's copy back, remove the folder and sync again.";

impl Setup {
    /// The sharing settings beside this setup's data folder, where the team
    /// skills this computer received are listed.
    pub(super) fn team_settings(&self) -> PathBuf {
        self.data
            .parent()
            .map_or_else(wenlan_core::shared_space::settings_path, |root| {
                root.join(wenlan_core::shared_space::SETTINGS_FILE)
            })
    }

    /// Puts each team's Everywhere skills in every enrolled tool's skills
    /// folder, and takes out those Wenlan placed that are no longer wanted.
    pub(super) fn sync_team_skills(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        blocked: &BTreeSet<PathBuf>,
        result: &mut RulesSyncReport,
        saved: &SavedSkillDeliveries,
    ) -> Result<()> {
        let received = match wenlan_core::shared_space::everywhere_skills(&self.team_settings()) {
            Ok(received) => received,
            Err(error) => {
                // Without the list nothing is added or taken out.
                result.block(
                    Code::ReadFailed,
                    format!("The team skills this computer received could not be read: {error}"),
                );
                return Ok(());
            }
        };
        let ours: BTreeMap<PathBuf, Delivery> = manifest
            .active_deliveries()
            .filter(|(_, record)| matches!(record.kind, Kind::TeamSkill { .. }))
            .map(|(path, record)| (path.clone(), record.clone()))
            .collect();
        let mut by_name: BTreeMap<String, Vec<ReceivedSkill>> = BTreeMap::new();
        for skill in received {
            by_name
                .entry(skill.skill.name.clone())
                .or_default()
                .push(skill);
        }
        // Two teams sharing one name: neither has a clear source.
        let mut wanted = BTreeMap::new();
        for (name, mut skills) in by_name {
            if skills.len() > 1 {
                result.message.push_str(&format!(
                    "\nMore than one team shares a skill named {name}, so neither is in your AI tools."
                ));
                continue;
            }
            wanted.insert(name, skills.remove(0));
        }
        let own = self.own_skill_names(root, manifest, saved, &ours, wanted.keys())?;
        let yours: BTreeSet<String> = wanted
            .keys()
            .filter(|name| own.contains(*name))
            .cloned()
            .collect();
        for name in yours.difference(&manifest.team_skills_yours) {
            result.message.push_str(&format!(
                "\nYour own skill {name} is used, so the team's skill of that name is not in your AI tools."
            ));
        }
        wanted.retain(|name, _| !yours.contains(name));

        let destinations: Vec<&PersonalTarget> = PERSONAL_TARGETS
            .iter()
            .filter(|target| manifest.master.enrolls_target(target.id))
            .filter(|target| {
                matches!(
                    root.read(target.folder(), false),
                    Ok(Snapshot::Directory { .. })
                )
            })
            .collect();
        let mut folders: BTreeMap<PathBuf, &ReceivedSkill> = BTreeMap::new();
        for target in destinations {
            for (name, skill) in &wanted {
                let folder = Path::new(target.skills.destination).join(name);
                if path_blocked(blocked, &folder)
                    || path_blocked(&manifest.unmanaged_skills, &folder)
                {
                    continue;
                }
                folders.insert(folder, skill);
            }
        }

        let mut writes = Vec::new();
        let mut kept_folders = BTreeSet::new();
        let mut desired_paths: BTreeSet<PathBuf> = BTreeSet::new();
        for (folder, skill) in &folders {
            let placed = placed_under(&ours, folder);
            if !placed.is_empty()
                && changed_here(root, &ours, &placed)?
                && !all_gone(root, &placed)?
            {
                block_path(
                    result,
                    folder,
                    Code::ChangedSinceDelivery,
                    format!("{}: {CHANGED_HERE}", folder.display()),
                );
                kept_folders.insert(folder.clone());
                desired_paths.extend(placed);
                continue;
            }
            match plan_folder(root, folder, skill, &ours) {
                Ok(Some((ops, paths))) => {
                    kept_folders.insert(folder.clone());
                    writes.extend(ops);
                    desired_paths.extend(paths);
                }
                // Something of the person's is in the way: leave it.
                Ok(None) => {
                    kept_folders.insert(folder.clone());
                    desired_paths.extend(placed);
                }
                Err(error) => {
                    kept_folders.insert(folder.clone());
                    desired_paths.extend(placed);
                    block_path(
                        result,
                        folder,
                        Code::ReadFailed,
                        format!("{}: {error:#}", folder.display()),
                    )
                }
            }
        }

        // Every folder Wenlan placed that is no longer wanted.
        let mut gone: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for path in ours.keys() {
            let folder = team_folder(path, &ours);
            if !kept_folders.contains(&folder) && !path_blocked(blocked, &folder) {
                gone.entry(folder).or_default().push(path.clone());
            }
        }
        // Inside a wanted folder: a file the team's copy no longer has.
        for folder in &kept_folders {
            for path in placed_under(&ours, folder) {
                if !desired_paths.contains(&path) {
                    gone.entry(folder.clone()).or_default().push(path);
                }
            }
        }
        let mut removals = Vec::new();
        let mut released = Vec::new();
        for (folder, mut paths) in gone {
            paths.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
            let planned = paths
                .iter()
                .map(|path| {
                    let record = &ours[path];
                    let current = root.read(path, false)?;
                    Ok((path.clone(), current, record.delivered.clone()))
                })
                .collect::<Result<Vec<_>>>()?;
            let removing: BTreeSet<PathBuf> = paths.iter().cloned().collect();
            let mut unchanged = true;
            for (path, current, delivered) in &planned {
                if *current == Snapshot::Absent {
                    continue;
                }
                let same = if current.is_directory() {
                    delivered.is_directory() && root.children(path)?.is_subset(&removing)
                } else {
                    current == delivered
                };
                unchanged &= same;
            }
            if unchanged {
                for (path, current, _) in planned {
                    if current == Snapshot::Absent {
                        released.push(path);
                        continue;
                    }
                    removals.push(Pending {
                        path,
                        seen: current,
                        desired: Snapshot::Absent,
                        kind: None,
                        allow_link: false,
                    });
                }
            } else {
                // Changed by the person: it is theirs now, and stays.
                result.message.push_str(&format!(
                    "\n{}: the team no longer sends this skill here, and it was changed in the tool, so Wenlan left it as yours.",
                    folder.display()
                ));
                released.extend(planned.into_iter().map(|(path, ..)| path));
            }
        }

        let mut changed = manifest.team_skills_yours != yours;
        manifest.team_skills_yours = yours;
        for path in released {
            changed |= manifest.delivered.remove(&path).is_some();
        }
        if changed {
            self.save(manifest)?;
        }
        let writes = with_missing_parents(root, writes, None)?;
        let operations: Vec<Pending> = removals.into_iter().chain(writes).collect();
        let files: BTreeSet<PathBuf> = operations
            .iter()
            .filter(|op| op.seen != op.desired && !op.desired.is_directory())
            .map(|op| op.path.clone())
            .collect();
        for (path, status) in self.sync_batch(root, manifest, operations, result)? {
            if status == ApplyOutcome::Applied {
                if files.contains(&path) {
                    result.written.push(path.display().to_string());
                }
            } else {
                block_path(
                    result,
                    &path,
                    Code::ChangedDuringSync,
                    format!("{} changed during sync", path.display()),
                );
            }
        }
        Ok(())
    }

    /// The names of `wanted` the person has a skill of their own by: one
    /// they brought in, saved in Wenlan or installed, or a folder of that
    /// name in any tool's skills folder that Wenlan did not place for a
    /// team.
    fn own_skill_names<'a>(
        &self,
        root: &FileRoot,
        manifest: &Manifest,
        saved: &SavedSkillDeliveries,
        ours: &BTreeMap<PathBuf, Delivery>,
        wanted: impl Iterator<Item = &'a String>,
    ) -> Result<BTreeSet<String>> {
        let mut named: BTreeSet<String> = manifest
            .master
            .skills
            .iter()
            .map(|skill| skill.name.clone())
            .collect();
        named.extend(saved.names.values().flatten().cloned());
        if let Ok(installed) = rulesync_registry::installed_sources() {
            named.extend(installed.into_keys());
        }
        let mut own = BTreeSet::new();
        for name in wanted {
            if named.contains(name) {
                own.insert(name.clone());
                continue;
            }
            for target in PERSONAL_TARGETS {
                for skills_root in target.skill_roots() {
                    let folder = Path::new(skills_root).join(name);
                    if ours.contains_key(&folder) {
                        continue;
                    }
                    match root.read(&folder, false) {
                        Ok(Snapshot::Absent) => {}
                        // Unreadable counts as theirs: never cover it.
                        _ => {
                            own.insert(name.clone());
                        }
                    }
                }
            }
        }
        Ok(own)
    }
}

/// The paths Wenlan placed under `folder`, the folder itself included.
fn placed_under(ours: &BTreeMap<PathBuf, Delivery>, folder: &Path) -> Vec<PathBuf> {
    ours.keys()
        .filter(|path| path.starts_with(folder))
        .cloned()
        .collect()
}

/// The skill folder a placed path belongs to: its outermost placed
/// ancestor.
fn team_folder(path: &Path, ours: &BTreeMap<PathBuf, Delivery>) -> PathBuf {
    path.ancestors()
        .filter(|ancestor| ours.contains_key(*ancestor))
        .last()
        .unwrap_or(path)
        .to_owned()
}

/// Whether anything Wenlan placed is not as it was placed.
fn changed_here(
    root: &FileRoot,
    records: &BTreeMap<PathBuf, Delivery>,
    placed: &[PathBuf],
) -> Result<bool> {
    let ours: BTreeSet<&PathBuf> = placed.iter().collect();
    for path in placed {
        let current = root.read(path, false)?;
        let changed = if current.is_directory() {
            !records[path].delivered.is_directory()
                || !root
                    .children(path)?
                    .iter()
                    .all(|child| ours.contains(child))
        } else {
            current != records[path].delivered
        };
        if changed {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether every path Wenlan placed is gone: the folder was taken away
/// whole, and the team's copy is put back.
fn all_gone(root: &FileRoot, placed: &[PathBuf]) -> Result<bool> {
    for path in placed {
        if root.read(path, false)? != Snapshot::Absent {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The writes that put `skill` at `folder`, and every path the folder
/// holds then. `None` when a path is in the way that Wenlan did not place
/// there.
fn plan_folder(
    root: &FileRoot,
    folder: &Path,
    skill: &ReceivedSkill,
    ours: &BTreeMap<PathBuf, Delivery>,
) -> Result<Option<(Vec<Pending>, BTreeSet<PathBuf>)>> {
    let kind = Kind::TeamSkill {
        team: skill.team.clone(),
        name: skill.skill.name.clone(),
    };
    let mut directories = BTreeSet::from([folder.to_owned()]);
    let mut files = BTreeMap::new();
    for file in &skill.skill.files {
        let relative = Path::new(&file.path);
        ensure!(
            relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "a team skill file path is not safe"
        );
        let path = folder.join(relative);
        for parent in path
            .ancestors()
            .skip(1)
            .take_while(|parent| *parent != folder)
        {
            directories.insert(parent.to_owned());
        }
        files.insert(path, file.text.as_bytes().to_vec());
    }
    let mut operations = Vec::new();
    let paths: BTreeSet<PathBuf> = directories
        .iter()
        .cloned()
        .chain(files.keys().cloned())
        .collect();
    let up_to_date = |path: &Path, desired: &Snapshot| {
        ours.get(path).is_some_and(|record| {
            record.observed.is_none()
                && record.delivered == *desired
                && matches!(&record.kind, Kind::TeamSkill { team, name }
                    if *team == skill.team && *name == skill.skill.name)
        })
    };
    for path in directories {
        let seen = root.read(&path, false)?;
        let desired = match &seen {
            Snapshot::Directory { .. } if ours.contains_key(&path) => seen.clone(),
            Snapshot::Absent => Snapshot::private_directory(),
            _ => return Ok(None),
        };
        if seen != desired || !up_to_date(&path, &desired) {
            operations.push(Pending {
                path,
                seen,
                desired,
                kind: Some(kind.clone()),
                allow_link: false,
            });
        }
    }
    for (path, bytes) in files {
        let seen = root.read(&path, false)?;
        let desired = match &seen {
            Snapshot::File { .. } if ours.contains_key(&path) => with_bytes(&seen, bytes),
            Snapshot::Absent => Snapshot::file(bytes),
            _ => return Ok(None),
        };
        if seen != desired || !up_to_date(&path, &desired) {
            operations.push(Pending {
                path,
                seen,
                desired,
                kind: Some(kind.clone()),
                allow_link: false,
            });
        }
    }
    Ok(Some((operations, paths)))
}
