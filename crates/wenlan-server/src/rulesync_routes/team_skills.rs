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
//! put in any tool (or is taken back out, when unchanged). Each skill held
//! back, and why, is kept in [`Manifest::team_skills_held`] so the received
//! list says what really happened. Names are compared ignoring ASCII case,
//! as macOS and Windows keep "Review" and "review" in one folder.

use super::*;
use wenlan_core::shared_space::ReceivedSkill;
use wenlan_types::team::TeamSkillHeld as Held;

/// A team skill folder Wenlan placed was changed in the tool. Nothing is
/// written over it.
const CHANGED_HERE: &str = "was changed there, so Wenlan left it as it is. To get the team's copy back, remove that skill's folder and sync again.";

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
        let installed = match rulesync_registry::installed_sources() {
            Ok(installed) => installed,
            Err(error) => {
                // Unknown installed names could be covered: add or take out
                // nothing this time.
                result.block(
                    Code::ReadFailed,
                    format!("The skills installed on this computer could not be read, so the team's skills were left as they are: {error:#}"),
                );
                return Ok(());
            }
        };
        let ours: BTreeMap<PathBuf, Delivery> = manifest
            .active_deliveries()
            .filter(|(_, record)| matches!(record.kind, Kind::TeamSkill { .. }))
            .map(|(path, record)| (path.clone(), record.clone()))
            .collect();
        // A copy pull-back left in place because the review list is full
        // stays only while its team, and no other, still sends that skill
        // here: `waiting` holds those folders, `withdrawn` the ones no
        // longer sent or sent by two teams.
        let mut waiting: BTreeSet<&PathBuf> = BTreeSet::new();
        let mut withdrawn: BTreeSet<&PathBuf> = BTreeSet::new();
        for (folder, record) in &ours {
            let Kind::TeamSkill { team, name } = &record.kind else {
                continue;
            };
            let prefix = format!("{}:", folder.display());
            let mut lines = result
                .blocked
                .iter()
                .zip(&result.blocked_codes)
                .filter(|(line, _)| line.starts_with(&prefix));
            // Held with no line of its own: the person's own skill puts
            // nothing in this tool, so the team's copy stays as well.
            let unsaid = blocked.contains(folder) && lines.clone().next().is_none();
            if !unsaid && !lines.any(|(_, notice)| notice.code == Code::SkillQueueFull) {
                continue;
            }
            let named = |skill: &&ReceivedSkill| skill.skill.name.eq_ignore_ascii_case(name);
            let sent = received
                .iter()
                .filter(named)
                .any(|skill| skill.team == *team);
            if sent && received.iter().filter(named).count() == 1 {
                waiting.insert(folder);
            } else {
                withdrawn.insert(folder);
            }
        }
        let mut by_name: BTreeMap<String, Vec<ReceivedSkill>> = BTreeMap::new();
        for skill in received {
            by_name
                .entry(skill.skill.name.to_ascii_lowercase())
                .or_default()
                .push(skill);
        }
        // Two teams sharing one name: neither has a clear source.
        let mut held: BTreeMap<String, Held> = BTreeMap::new();
        let mut wanted = BTreeMap::new();
        for (_, mut skills) in by_name {
            if skills.len() > 1 {
                held.extend(
                    skills
                        .iter()
                        .map(|skill| (skill.skill.name.clone(), Held::SameName)),
                );
                continue;
            }
            let skill = skills.remove(0);
            wanted.insert(skill.skill.name.clone(), skill);
        }
        let (own, unreadable) =
            self.own_skill_names(root, manifest, saved, &installed, &ours, wanted.keys());
        // The person's own skill is not used in a tool where the team's
        // copy still waits on the full review list or stays for good, so
        // it is not said.
        let stays = |name: &String| {
            waiting.iter().any(|folder| {
                folder
                    .file_name()
                    .is_some_and(|folder| folder.to_string_lossy().eq_ignore_ascii_case(name))
            })
        };
        wanted.retain(|name, _| !own.contains(name) || !stays(name));
        held.extend(
            own.into_iter()
                .filter(|name| !stays(name))
                .map(|name| (name, Held::YoursUsed)),
        );
        for (skills_root, (error, names)) in &unreadable {
            let names: Vec<&String> = names
                .iter()
                .filter(|name| !held.contains_key(*name))
                .collect();
            if names.is_empty() {
                continue;
            }
            result.message.push_str(&format!(
                "\nWenlan could not read the skills folder {} ({error}), so it puts no team skill in your AI tools that could meet one there: {}. A linked folder is never written through; once it is a plain folder Wenlan can read, sync again.",
                skills_root.display(),
                names.iter().map(|name| name.as_str()).collect::<Vec<_>>().join(", ")
            ));
            held.extend(
                names
                    .into_iter()
                    .map(|name| (name.clone(), Held::FolderUnreadable)),
            );
        }
        for (name, why) in &held {
            if manifest.team_skills_held.get(name) == Some(why) {
                continue;
            }
            match why {
                Held::YoursUsed => result.message.push_str(&format!(
                    "\nYou have your own skill named {name}, so the team's skill of that name is not in your AI tools."
                )),
                Held::SameName => result.message.push_str(&format!(
                    "\nMore than one team shares a skill named {name}, so none of them is in your AI tools."
                )),
                Held::FolderUnreadable => {}
            }
        }
        wanted.retain(|name, _| !held.contains_key(name));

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
            let changed = if placed.is_empty() {
                Ok(false)
            } else {
                changed_here(root, &ours, &placed)
                    .and_then(|changed| Ok(changed && !all_gone(root, &placed)?))
            };
            match changed {
                Ok(false) => {}
                Ok(true) => {
                    block_path(
                        result,
                        folder,
                        Code::ChangedSinceDelivery,
                        format!("{} {CHANGED_HERE}", where_placed(folder)),
                    );
                    kept_folders.insert(folder.clone());
                    desired_paths.extend(placed);
                    continue;
                }
                // A linked or unreadable path: only this skill waits.
                Err(error) => {
                    block_path(
                        result,
                        folder,
                        Code::ReadFailed,
                        format!("{} could not be read ({error:#}), so Wenlan left it as it is. A linked file or folder is never written through.", where_placed(folder)),
                    );
                    kept_folders.insert(folder.clone());
                    desired_paths.extend(placed);
                    continue;
                }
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
                        format!(
                            "{} could not be put in place: {error:#}",
                            where_placed(folder)
                        ),
                    )
                }
            }
        }

        // Every folder Wenlan placed that is no longer wanted.
        let mut gone: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for path in ours.keys() {
            let folder = team_folder(path, &ours);
            if !kept_folders.contains(&folder)
                && (!path_blocked(blocked, &folder) || withdrawn.contains(&folder))
            {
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
            let checked = (|| -> Result<_> {
                let planned = paths
                    .iter()
                    .map(|path| {
                        let current = root.read(path, false)?;
                        Ok((path.clone(), current, ours[path].delivered.clone()))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let removing: BTreeSet<PathBuf> = paths.iter().cloned().collect();
                let mut unchanged = true;
                // A file deleted by hand is a change by the person while
                // another file is still there: the rest is theirs.
                let no_file_left = !planned
                    .iter()
                    .any(|(_, current, _)| matches!(current, Snapshot::File { .. }));
                for (path, current, delivered) in &planned {
                    if *current == Snapshot::Absent {
                        unchanged &= no_file_left;
                        continue;
                    }
                    unchanged &= if current.is_directory() {
                        delivered.is_directory() && root.children(path)?.is_subset(&removing)
                    } else {
                        current == delivered
                    };
                }
                Ok((planned, unchanged))
            })();
            let (planned, unchanged) = match checked {
                Ok(checked) => checked,
                // Kept on record, and tried again next time.
                Err(error) => {
                    block_path(
                        result,
                        &folder,
                        Code::ReadFailed,
                        format!("{} is no longer sent here, but it could not be read ({error:#}), so Wenlan left it as it is.", where_placed(&folder)),
                    );
                    continue;
                }
            };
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
                    "\n{}: the team no longer sends this skill here, and it was changed there, so Wenlan left it as yours.",
                    where_placed(&folder)
                ));
                released.extend(planned.into_iter().map(|(path, ..)| path));
            }
        }

        let mut changed = manifest.team_skills_held != held;
        manifest.team_skills_held = held;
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

    /// Whether `folder` holds a skill Wenlan placed there for a team.
    pub(crate) fn holds_team_copy(&self, folder: &Path) -> Result<bool> {
        Ok(self.load()?.is_some_and(|manifest| {
            manifest.active_deliveries().any(|(path, record)| {
                path == folder && matches!(record.kind, Kind::TeamSkill { .. })
            })
        }))
    }

    /// Whether the team that placed the skill at `folder` no longer sends
    /// it here (withdrawn, or the team's Everywhere items switched off).
    /// False when the received list cannot be read.
    pub(super) fn team_copy_withdrawn(&self, manifest: &Manifest, folder: &Path) -> bool {
        let Some(Kind::TeamSkill { team, name }) =
            manifest.delivered.get(folder).map(|record| &record.kind)
        else {
            return false;
        };
        wenlan_core::shared_space::everywhere_skills(&self.team_settings()).is_ok_and(|received| {
            !received
                .iter()
                .any(|skill| skill.team == *team && skill.skill.name.eq_ignore_ascii_case(name))
        })
    }

    /// The names of `wanted` the person has a skill of their own by: one
    /// they brought in, saved in Wenlan or installed, or a folder of that
    /// name in any tool's skills folder that Wenlan did not place for a
    /// team. Then, by skills folder, the names that folder could not be
    /// checked for (a linked or unreadable folder), with the error: those
    /// are never written either, but they are not the person's own.
    #[allow(clippy::type_complexity)]
    fn own_skill_names<'a>(
        &self,
        root: &FileRoot,
        manifest: &Manifest,
        saved: &SavedSkillDeliveries,
        installed: &BTreeMap<String, impl Sized>,
        ours: &BTreeMap<PathBuf, Delivery>,
        wanted: impl Iterator<Item = &'a String>,
    ) -> (
        BTreeSet<String>,
        BTreeMap<PathBuf, (String, BTreeSet<String>)>,
    ) {
        let named: BTreeSet<String> = manifest
            .master
            .skills
            .iter()
            .map(|skill| &skill.name)
            .chain(saved.names.values().flatten())
            .chain(installed.keys())
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let mut own = BTreeSet::new();
        let mut unreadable: BTreeMap<PathBuf, (String, BTreeSet<String>)> = BTreeMap::new();
        for name in wanted {
            if named.contains(&name.to_ascii_lowercase()) {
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
                        Ok(_) => {
                            own.insert(name.clone());
                        }
                        Err(error) => {
                            unreadable
                                .entry(PathBuf::from(skills_root))
                                .or_insert_with(|| (error.to_string(), BTreeSet::new()))
                                .1
                                .insert(name.clone());
                        }
                    }
                }
            }
        }
        (own, unreadable)
    }
}

/// The skill and the AI tools whose skills folder holds `folder`, as a
/// person knows them.
fn where_placed(folder: &Path) -> String {
    let name = folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tools: Vec<&str> = PERSONAL_TARGETS
        .iter()
        .filter(|target| folder.parent() == Some(Path::new(target.skills.destination)))
        .map(|target| target.tool.display_name())
        .collect();
    if tools.is_empty() {
        format!("The team's skill {name}")
    } else {
        format!("The team's skill {name} in {}", tools.join(", "))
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

/// The team skill folders Wenlan placed that are still exactly as placed,
/// by the same check that guards their removal. A folder that was changed,
/// is gone, or cannot be read is not in the set.
pub(super) fn unchanged_team_skill_folders(
    root: &FileRoot,
    manifest: &Manifest,
) -> BTreeSet<PathBuf> {
    let ours: BTreeMap<PathBuf, Delivery> = manifest
        .active_deliveries()
        .filter(|(_, record)| matches!(record.kind, Kind::TeamSkill { .. }))
        .map(|(path, record)| (path.clone(), record.clone()))
        .collect();
    ours.iter()
        .filter(|(path, record)| {
            record.delivered.is_directory() && team_folder(path, &ours) == **path
        })
        .filter(|(folder, _)| {
            let placed = placed_under(&ours, folder);
            matches!(changed_here(root, &ours, &placed), Ok(false))
                && matches!(all_gone(root, &placed), Ok(false))
        })
        .map(|(path, _)| path.clone())
        .collect()
}

/// The copies of the team's skill `name` that Wenlan placed in the AI
/// tools and the person changed since (UX-SKILL-SHARE-4), each as its files
/// by path, one per distinct copy. A folder holding a link, or one that
/// cannot be read whole, is left out: its copy is not known.
pub(super) fn changed_team_skill_copies(
    root: &FileRoot,
    manifest: &Manifest,
    name: &str,
) -> Vec<BTreeMap<String, Vec<u8>>> {
    let ours: BTreeMap<PathBuf, Delivery> = manifest
        .active_deliveries()
        .filter(|(_, record)| matches!(&record.kind, Kind::TeamSkill { name: placed, .. } if placed.eq_ignore_ascii_case(name)))
        .map(|(path, record)| (path.clone(), record.clone()))
        .collect();
    let mut copies: Vec<BTreeMap<String, Vec<u8>>> = Vec::new();
    for (folder, record) in &ours {
        if !record.delivered.is_directory() || team_folder(folder, &ours) != *folder {
            continue;
        }
        let placed = placed_under(&ours, folder);
        if !matches!(changed_here(root, &ours, &placed), Ok(true)) {
            continue;
        }
        let Some(files) = read_copy(root, folder) else {
            continue;
        };
        if !files.is_empty() && !copies.contains(&files) {
            copies.push(files);
        }
    }
    copies
}

/// Every file under `folder`, by its path inside it; `None` when a link or
/// an unreadable entry is in it.
fn read_copy(root: &FileRoot, folder: &Path) -> Option<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    let mut waiting = vec![folder.to_owned()];
    while let Some(directory) = waiting.pop() {
        for child in root.children(&directory).ok()? {
            // As the person's skills list reads a folder: hidden files and
            // folders (a `.DS_Store`) are not part of the skill.
            if child
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| name.starts_with('.'))
            {
                continue;
            }
            match root.read(&child, false).ok()? {
                Snapshot::File { bytes, .. } => {
                    let relative = child.strip_prefix(folder).ok()?;
                    let parts: Vec<&str> = relative
                        .components()
                        .map(|part| part.as_os_str().to_str())
                        .collect::<Option<_>>()?;
                    files.insert(parts.join("/"), bytes);
                }
                Snapshot::Directory { .. } => waiting.push(child),
                Snapshot::Absent => {}
                Snapshot::Symlink { .. } | Snapshot::SettingsDigest { .. } => return None,
            }
        }
    }
    Some(files)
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
