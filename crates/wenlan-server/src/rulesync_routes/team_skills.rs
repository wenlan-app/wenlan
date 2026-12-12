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
//! The person's own skill of the same name always wins, tool by tool: the
//! team's is not put in a tool whose skills folder holds the person's own,
//! and stays in every other tool. A copy Wenlan placed leaves a tool only
//! when its team no longer sends it there, or when the person's own skill
//! of that name is in that same tool's folder (see where
//! [`Setup::sync_team_skills`] takes copies out); that the person's own is
//! saved, was sent before, or is in another tool is never enough. Each
//! skill held back from every tool, and why, is kept in
//! [`Manifest::team_skills_held`] so the received list says what really
//! happened. Names are compared ignoring ASCII case, as macOS and Windows
//! keep "Review" and "review" in one folder.

use super::*;
use wenlan_core::shared_space::ReceivedSkill;
use wenlan_types::team::TeamSkillHeld as Held;

/// A team skill folder Wenlan placed was changed in the tool. Nothing is
/// written over it.
const CHANGED_HERE: &str = "was changed there, so Wenlan left it as it is. To get the team's copy back, remove that skill's folder and sync again.";

/// As [`CHANGED_HERE`], where the person's own skill of that name would go.
const CHANGED_HERE_YOURS_WAITS: &str = "was changed there, so Wenlan left it as it is and your own skill of that name is not in that tool. To use yours there, move or rename that skill's folder, then sync again.";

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
    ///
    /// Returns the folders left free for a skill the person installed, which
    /// the installed skills' delivery writes next. One still empty after
    /// that is passed back as `no_own`, and gets the team's copy.
    pub(super) fn sync_team_skills(
        &self,
        root: &FileRoot,
        manifest: &mut Manifest,
        blocked: &BTreeSet<PathBuf>,
        result: &mut RulesSyncReport,
        saved: &SavedSkillDeliveries,
        no_own: &BTreeSet<PathBuf>,
    ) -> Result<BTreeSet<PathBuf>> {
        let received = match wenlan_core::shared_space::everywhere_skills(&self.team_settings()) {
            Ok(received) => received,
            Err(error) => {
                // Without the list nothing is added or taken out.
                result.block(
                    Code::ReadFailed,
                    format!("The team skills this computer received could not be read: {error}"),
                );
                return Ok(BTreeSet::new());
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
                return Ok(BTreeSet::new());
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
            if !result
                .blocked
                .iter()
                .zip(&result.blocked_codes)
                .any(|(line, notice)| {
                    line.starts_with(&prefix) && notice.code == Code::SkillQueueFull
                })
            {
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
        let (own, unreadable) = own_skill_tools(root, &ours, wanted.keys());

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
        // A tool whose skills folder cannot be checked is left as it is:
        // nothing is put there and nothing taken out. The other tools go on.
        for target in &destinations {
            let Some((error, names)) = unreadable.get(target.id) else {
                continue;
            };
            let tool = target.tool.display_name();
            result.message.push_str(&format!(
                "\nWenlan could not read {tool}'s skills folder ({error}), so it left the team's skills there as they are: {}. A linked folder is never written through; once it is a plain folder Wenlan can read, sync again.",
                names.iter().map(|name| name.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        let unread = |target: &PersonalTarget, name: &String| {
            unreadable
                .get(target.id)
                .is_some_and(|(_, names)| names.contains(name))
        };
        if !destinations.is_empty() {
            held.extend(
                wanted
                    .keys()
                    .filter(|name| destinations.iter().all(|target| unread(target, name)))
                    .map(|name| (name.clone(), Held::FolderUnreadable)),
            );
        }
        // A skill the person installed is written, after this, to the tools
        // their skills are delivered to.
        let delivered_to = skill_delivery_targets(manifest);
        let installed_for = |target: &PersonalTarget, name: &String| {
            delivered_to.contains(target.id)
                && installed.keys().any(|own| {
                    own.eq_ignore_ascii_case(name)
                        && !saved
                            .names
                            .get(&target.tool)
                            .is_some_and(|names| names.contains(own))
                })
        };
        // Tool by tool: the team's copy goes where the person's own skill
        // of that name is not. `sent` is every folder the team's skill is
        // still sent to; `yours_in`, by name, the tools where the person's
        // own is used; `giving_way` the team copies in a tool that holds
        // the person's own, or gets it in this pass, which go when
        // unchanged; `coming` the folders an installed skill is written to
        // next.
        let mut sent: BTreeSet<PathBuf> = BTreeSet::new();
        let mut folders: BTreeMap<PathBuf, &ReceivedSkill> = BTreeMap::new();
        let mut yours_in: BTreeMap<&String, BTreeSet<&str>> = BTreeMap::new();
        let mut giving_way: BTreeMap<PathBuf, (&String, &str)> = BTreeMap::new();
        let mut coming: BTreeSet<PathBuf> = BTreeSet::new();
        // Only for the wording of a changed copy: the folders a skill the
        // person saved or installed under that name would go to.
        let mut yours_waits: BTreeSet<PathBuf> = BTreeSet::new();
        for target in &destinations {
            for (name, skill) in &wanted {
                let folder = Path::new(target.skills.destination).join(name);
                if path_blocked(&manifest.unmanaged_skills, &folder) {
                    continue;
                }
                sent.insert(folder.clone());
                if unread(target, name) {
                    continue;
                }
                let placed_here = ours.contains_key(&folder);
                let own_here = own.get(name).is_some_and(|tools| tools.contains(target.id));
                if own_here && !placed_here {
                    yours_in.entry(name).or_default().insert(target.id);
                    continue;
                }
                // A copy that waits on the full review list keeps following
                // the team; one that waits on a review is left as it is.
                if waiting.contains(&folder) {
                    folders.insert(folder, skill);
                    continue;
                }
                if path_blocked(blocked, &folder) {
                    continue;
                }
                let installed_next = !no_own.contains(&folder) && installed_for(target, name);
                let saved_here = saved
                    .names
                    .get(&target.tool)
                    .is_some_and(|names| names.iter().any(|own| own.eq_ignore_ascii_case(name)));
                if installed_next || (saved_here && delivered_to.contains(target.id)) {
                    yours_waits.insert(folder.clone());
                }
                if installed_next {
                    coming.insert(folder.clone());
                    if !placed_here {
                        yours_in.entry(name).or_default().insert(target.id);
                        continue;
                    }
                }
                if own_here || installed_next {
                    giving_way.insert(folder.clone(), (name, target.id));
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
            let yours = giving_way.get(folder);
            // Unchanged: the person's own skill is used in this tool, and
            // the team's copy goes below.
            if let (Ok(false), Some(&(name, tool))) = (&changed, yours) {
                yours_in.entry(name).or_default().insert(tool);
                continue;
            }
            match changed {
                Ok(false) => {}
                Ok(true) => {
                    let why = if yours.is_some() || yours_waits.contains(folder) {
                        CHANGED_HERE_YOURS_WAITS
                    } else {
                        CHANGED_HERE
                    };
                    block_path(
                        result,
                        folder,
                        Code::ChangedSinceDelivery,
                        format!("{} {why}", where_placed(folder)),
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

        // A skill the person's own is used for in every tool is held; one
        // in some tools only is said once, with the tools as they are.
        let mut partly: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (name, tools) in yours_in {
            if destinations.iter().all(|target| tools.contains(target.id)) {
                held.insert(name.clone(), Held::YoursUsed);
                continue;
            }
            let tools: BTreeSet<String> = tools.into_iter().map(str::to_owned).collect();
            if manifest.team_skills_yours_in.get(name) != Some(&tools) {
                let (yours, team): (Vec<_>, Vec<_>) = destinations
                    .iter()
                    .partition(|target| tools.contains(target.id));
                result.message.push_str(&format!(
                    "\nYou have your own skill named {name} in {}, so the team's skill of that name is not used there. The team's skill stays in {}.",
                    tool_names(&yours),
                    tool_names(&team)
                ));
            }
            partly.insert(name.clone(), tools);
        }
        // Own everywhere it could be, with no tool to put the team's in.
        if destinations.is_empty() {
            held.extend(
                wanted
                    .keys()
                    .filter(|name| own.contains_key(*name))
                    .map(|name| (name.clone(), Held::YoursUsed)),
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

        // The one place a copy Wenlan placed is taken out of a tool. It
        // goes only when its team no longer sends it to that tool (the
        // skill was withdrawn, the person left or switched the team's
        // items off, two teams send the name, the tool is no longer set
        // up), or when the person's own skill of that name is in that
        // tool's folder or is written there in this pass. Otherwise it
        // stays, whatever is recorded about the person's own skill.
        let mut gone: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for path in ours.keys() {
            let folder = team_folder(path, &ours);
            let leaves = !sent.contains(&folder) || giving_way.contains_key(&folder);
            if leaves
                && !kept_folders.contains(&folder)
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

        let mut changed =
            manifest.team_skills_held != held || manifest.team_skills_yours_in != partly;
        manifest.team_skills_held = held;
        manifest.team_skills_yours_in = partly;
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
        Ok(coming)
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
}

/// For each name of `wanted`, the tools (by target id) whose skills folder
/// holds the person's own skill of that name: a folder of that name that
/// Wenlan did not place for a team. Then, by tool, the names its skills
/// folder could not be checked for (a linked or unreadable folder), with
/// the error: nothing is written there, and it is not the person's own.
#[allow(clippy::type_complexity)]
fn own_skill_tools<'a>(
    root: &FileRoot,
    ours: &BTreeMap<PathBuf, Delivery>,
    wanted: impl Iterator<Item = &'a String>,
) -> (
    BTreeMap<String, BTreeSet<&'static str>>,
    BTreeMap<&'static str, (String, BTreeSet<String>)>,
) {
    let mut own: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
    let mut unreadable: BTreeMap<&'static str, (String, BTreeSet<String>)> = BTreeMap::new();
    for name in wanted {
        for target in PERSONAL_TARGETS {
            for skills_root in target.skill_roots() {
                let folder = Path::new(skills_root).join(name);
                if ours.contains_key(&folder) {
                    continue;
                }
                match root.read(&folder, false) {
                    Ok(Snapshot::Absent) => {}
                    Ok(_) => {
                        own.entry(name.clone()).or_default().insert(target.id);
                    }
                    Err(error) => {
                        unreadable
                            .entry(target.id)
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

/// The tools' names as a person reads a list: "A", "A and B", "A, B and C".
fn tool_names(targets: &[&&PersonalTarget]) -> String {
    let names: Vec<&str> = targets
        .iter()
        .map(|target| target.tool.display_name())
        .collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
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

/// The team skill folders Wenlan placed that are still there and no longer
/// as placed, or cannot be read: nothing of the person's is put over one.
pub(super) fn changed_team_skill_folders(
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
            !matches!(changed_here(root, &ours, &placed), Ok(false))
                && !matches!(all_gone(root, &placed), Ok(true))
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
