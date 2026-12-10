// SPDX-License-Identifier: Apache-2.0
//! The skills a team's owner shared in one team Space, inside a copy of
//! the repository that Space is linked to (UX-SKILL-SHARE-2): in the
//! repository's `.claude/skills` (Claude Code) and `.agents/skills` (Codex),
//! kept out of Git by the repository's own local exclude file.
//!
//! The checkout record keeps every file and folder Wenlan placed, as
//! placed. Only those, unchanged, are ever taken out again: when the owner
//! stops sharing the skill, the Space is no longer linked here, or this
//! computer leaves the team. A skill of the same name the repository or the
//! person already has wins; the team's is not put beside it. Names are
//! compared ignoring ASCII case, as macOS and Windows keep "Review" and
//! "review" in one folder.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use wenlan_core::shared_space::ReceivedSkill;
use wenlan_types::rulesync::{RulesSetupCode as Code, RulesSyncReport};
use wenlan_types::team::TeamSkillHeld as Held;

use crate::rulesync_apply::{ApplyOutcome, FileRoot, Snapshot};
use crate::rulesync_routes::{text, with_bytes};

/// The project skills folders, Claude Code's and Codex's.
pub(crate) const ROOTS: [&str; 2] = [".claude/skills", ".agents/skills"];

const EXCLUDE_START: &str = "# Wenlan team skills\n";
const EXCLUDE_END: &str = "# End Wenlan team skills\n";

/// What Wenlan placed in one checkout, and the names it left to the
/// repository's or person's own skills.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Placed {
    /// Each path under the repository Wenlan placed, as placed.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) paths: BTreeMap<PathBuf, Snapshot>,
    /// Team skills not placed, and why.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) held: BTreeMap<String, Held>,
    /// Skills folders (and their parents) Wenlan made because the
    /// repository had none: taken out again once empty.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) made: BTreeSet<PathBuf>,
}

impl Placed {
    pub(crate) fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.held.is_empty() && self.made.is_empty()
    }
}

/// The skill and the AI tool whose project skills folder holds `folder`.
fn where_placed(folder: &Path) -> String {
    let name = folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tool = if folder.starts_with(ROOTS[0]) {
        "Claude Code"
    } else {
        "Codex"
    };
    format!("The team's skill {name} in this repository's {tool} skills folder")
}

/// Puts `skills` (this repository's, already chosen) in `repo`, takes out
/// what Wenlan placed that is no longer wanted, and keeps both folders out
/// of Git. Saves nothing itself: the caller keeps `placed`.
pub(crate) fn sync(
    repo: &Path,
    skills: &[ReceivedSkill],
    placed: &mut Placed,
    result: &mut RulesSyncReport,
) -> Result<()> {
    let root = FileRoot::open(repo)?;
    let mut by_name: BTreeMap<String, Vec<&ReceivedSkill>> = BTreeMap::new();
    for skill in skills {
        by_name
            .entry(skill.skill.name.to_ascii_lowercase())
            .or_default()
            .push(skill);
    }
    let mut wanted = BTreeMap::new();
    let mut held = BTreeMap::new();
    for (_, skills) in by_name {
        if skills.len() > 1 {
            held.extend(
                skills
                    .iter()
                    .map(|skill| (skill.skill.name.clone(), Held::SameName)),
            );
            continue;
        }
        let name = &skills[0].skill.name;
        let mut why = None;
        for skills_root in ROOTS {
            let folder = Path::new(skills_root).join(name);
            if placed.paths.contains_key(&folder) {
                continue;
            }
            match root.read(&folder, false) {
                Ok(Snapshot::Absent) => {}
                Ok(_) => why = Some(Held::YoursUsed),
                Err(error) => {
                    // Never written through, and not the repository's own.
                    why = why.or(Some(Held::FolderUnreadable));
                    result.message.push_str(&format!(
                        "\nWenlan could not read {skills_root} in this repository ({error}), so the team's skill {name} is not put in it. A linked folder is never written through; once it is a plain folder Wenlan can read, sync again."
                    ));
                }
            }
        }
        match why {
            Some(why) => {
                held.insert(name.clone(), why);
            }
            None => {
                wanted.insert(name.clone(), skills[0]);
            }
        }
    }
    for (name, why) in &held {
        if placed.held.get(name) == Some(why) {
            continue;
        }
        match why {
            Held::YoursUsed => result.message.push_str(&format!(
                "\nA skill folder named {name} is already in this repository, so the team's skill of that name is not put beside it."
            )),
            Held::SameName => result.message.push_str(&format!(
                "\nMore than one team Space shares a skill named {name} for this repository, so none of them is put in it."
            )),
            Held::FolderUnreadable => {}
        }
    }
    placed.held = held;

    // Every folder that may hold a team skill after this pass is kept out
    // of Git before anything is written.
    let mut folders: BTreeSet<PathBuf> = placed_folders(placed);
    for name in wanted.keys() {
        folders.extend(
            ROOTS
                .iter()
                .map(|skills_root| Path::new(skills_root).join(name)),
        );
    }
    update_exclude(repo, &folders)?;

    let mut kept = BTreeSet::new();
    for (name, skill) in &wanted {
        for skills_root in ROOTS {
            let folder = Path::new(skills_root).join(name);
            kept.insert(folder.clone());
            if let Err(error) = place(&root, &folder, skill, placed, result) {
                result.block(
                    Code::CheckoutNeedsReview,
                    format!(
                        "{} could not be put in place, so Wenlan left it as it is: {error:#}",
                        where_placed(&folder)
                    ),
                );
            }
        }
    }
    for folder in placed_folders(placed) {
        if !kept.contains(&folder) {
            // Kept on record, and tried again next time.
            if let Err(error) = take_out(&root, &folder, placed, result) {
                result.block(
                    Code::CheckoutNeedsReview,
                    format!(
                        "{} is no longer sent here, but it could not be read, so Wenlan left it as it is: {error:#}",
                        where_placed(&folder)
                    ),
                );
            }
        }
    }
    take_out_made(&root, placed);
    update_exclude(repo, &placed_folders(placed))
}

/// Takes out each skills folder Wenlan made that is empty again; one that
/// holds anything else is the repository's now, and Wenlan forgets it.
fn take_out_made(root: &FileRoot, placed: &mut Placed) {
    let mut made: Vec<PathBuf> = placed.made.iter().cloned().collect();
    made.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for folder in made {
        if placed.paths.keys().any(|path| path.starts_with(&folder)) {
            continue;
        }
        let empty = match root.read(&folder, false) {
            Ok(seen @ Snapshot::Directory { .. }) => match root.children(&folder) {
                Ok(children) if children.is_empty() => Some(seen),
                Ok(_) => None,
                Err(_) => continue,
            },
            Ok(_) => None,
            Err(_) => continue,
        };
        if let Some(seen) = empty {
            if apply(root, &folder, &seen, &Snapshot::Absent).is_err() {
                continue;
            }
        }
        placed.made.remove(&folder);
    }
}

/// The skill folders Wenlan placed: each placed path's folder right under
/// a skills folder.
fn placed_folders(placed: &Placed) -> BTreeSet<PathBuf> {
    placed
        .paths
        .keys()
        .filter_map(|path| {
            ROOTS.iter().find_map(|skills_root| {
                let rest = path.strip_prefix(skills_root).ok()?;
                let name = rest.components().next()?;
                Some(Path::new(skills_root).join(name))
            })
        })
        .collect()
}

fn under<'a>(placed: &'a Placed, folder: &'a Path) -> impl Iterator<Item = &'a PathBuf> + 'a {
    placed
        .paths
        .keys()
        .filter(move |path| path.starts_with(folder))
}

/// Whether what Wenlan placed in `folder` is as it placed it, with nothing
/// added.
fn unchanged(root: &FileRoot, folder: &Path, placed: &Placed) -> Result<bool> {
    let ours: BTreeSet<&PathBuf> = under(placed, folder).collect();
    for path in &ours {
        let current = root.read(path, false)?;
        let same = if current.is_directory() {
            placed.paths[*path].is_directory()
                && root
                    .children(path)?
                    .iter()
                    .all(|child| ours.contains(child))
        } else {
            current == placed.paths[*path]
        };
        if !same {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Writes one skill at `folder`, unless what Wenlan placed there before was
/// changed.
fn place(
    root: &FileRoot,
    folder: &Path,
    skill: &ReceivedSkill,
    placed: &mut Placed,
    result: &mut RulesSyncReport,
) -> Result<()> {
    let before: Vec<PathBuf> = under(placed, folder).cloned().collect();
    let gone = before
        .iter()
        .map(|path| root.read(path, false).map(|now| now == Snapshot::Absent))
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .all(|gone| gone);
    if !before.is_empty() && !gone && !unchanged(root, folder, placed)? {
        result.block(
            Code::CheckoutNeedsReview,
            format!("{} was changed there, so Wenlan left it as it is. To get the team's copy back, remove that skill's folder and sync again.", where_placed(folder)),
        );
        return Ok(());
    }
    let mut directories = BTreeSet::from([folder.to_owned()]);
    let mut files = BTreeMap::new();
    for file in &skill.skill.files {
        let relative = Path::new(&file.path);
        ensure!(
            relative
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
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
    // The skills folder itself, when the repository has none yet.
    if let Some(parent) = folder.parent() {
        for ancestor in parent.ancestors().collect::<Vec<_>>().into_iter().rev() {
            if ancestor.as_os_str().is_empty() {
                continue;
            }
            match root.read(ancestor, false)? {
                Snapshot::Directory { .. } => {}
                Snapshot::Absent => {
                    apply(
                        root,
                        ancestor,
                        &Snapshot::Absent,
                        &Snapshot::private_directory(),
                    )?;
                    placed.made.insert(ancestor.to_owned());
                }
                _ => bail!("{} is not a folder", ancestor.display()),
            }
        }
    }
    let wanted: BTreeSet<PathBuf> = directories.iter().chain(files.keys()).cloned().collect();
    // Paths of an earlier copy that this one no longer has, deepest first.
    let mut stale: Vec<PathBuf> = before
        .into_iter()
        .filter(|path| !wanted.contains(path))
        .collect();
    stale.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for path in stale {
        let seen = root.read(&path, false)?;
        if seen != Snapshot::Absent {
            apply(root, &path, &seen, &Snapshot::Absent)?;
        }
        placed.paths.remove(&path);
    }
    for path in directories {
        let seen = root.read(&path, false)?;
        let desired = match &seen {
            Snapshot::Directory { .. } if placed.paths.contains_key(&path) => seen.clone(),
            Snapshot::Absent => Snapshot::private_directory(),
            _ => bail!("{} is in the way", path.display()),
        };
        if seen != desired {
            apply(root, &path, &seen, &desired)?;
        }
        placed.paths.insert(path, desired);
    }
    for (path, bytes) in files {
        let seen = root.read(&path, false)?;
        let desired = match &seen {
            Snapshot::File { .. } if placed.paths.contains_key(&path) => with_bytes(&seen, bytes),
            Snapshot::Absent => Snapshot::file(bytes),
            _ => bail!("{} is in the way", path.display()),
        };
        if seen != desired {
            apply(root, &path, &seen, &desired)?;
            result.written.push(path.display().to_string());
        }
        placed.paths.insert(path, desired);
    }
    Ok(())
}

/// Takes out what Wenlan placed at `folder` when it is unchanged; a changed
/// one stays the person's, and Wenlan forgets it.
fn take_out(
    root: &FileRoot,
    folder: &Path,
    placed: &mut Placed,
    result: &mut RulesSyncReport,
) -> Result<()> {
    let mut paths: Vec<PathBuf> = under(placed, folder).cloned().collect();
    if unchanged(root, folder, placed)? {
        paths.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
        for path in &paths {
            let seen = root.read(path, false)?;
            if seen != Snapshot::Absent {
                apply(root, path, &seen, &Snapshot::Absent)?;
            }
        }
    } else {
        result.message.push_str(&format!(
            "\n{}: the team no longer sends this skill here, and it was changed there, so Wenlan left it as yours.",
            where_placed(folder)
        ));
    }
    for path in paths {
        placed.paths.remove(&path);
    }
    Ok(())
}

fn apply(root: &FileRoot, path: &Path, seen: &Snapshot, desired: &Snapshot) -> Result<()> {
    ensure!(
        root.apply(path, seen, desired, false)? == ApplyOutcome::Applied,
        "{} changed during sync",
        path.display()
    );
    Ok(())
}

/// Lists `folders` in Wenlan's own part of the repository's local Git
/// exclude file, and nothing else there; no part when there are none.
fn update_exclude(repo: &Path, folders: &BTreeSet<PathBuf>) -> Result<()> {
    let root = FileRoot::open(&crate::rulesync_checkout_local::git_common_dir(repo)?)?;
    let path = Path::new("info/exclude");
    let seen = root.read(path, false)?;
    let original = match &seen {
        Snapshot::File { .. } => text(&seen)?.to_owned(),
        Snapshot::Absent if folders.is_empty() => return Ok(()),
        Snapshot::Absent => String::new(),
        _ => bail!("Git exclude is not a regular file"),
    };
    let mut base = original.clone();
    if let Some(start) = base.find(EXCLUDE_START) {
        let end = base[start..]
            .find(EXCLUDE_END)
            .map(|n| start + n + EXCLUDE_END.len())
            .context("Git exclude Wenlan markers changed")?;
        base.replace_range(start..end, "");
    }
    if !folders.is_empty() {
        if !base.is_empty() && !base.ends_with('\n') {
            base.push('\n');
        }
        base.push_str(EXCLUDE_START);
        for folder in folders {
            let line = folder
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            base.push_str(&format!("/{line}/\n"));
        }
        base.push_str(EXCLUDE_END);
    }
    if base != original {
        if seen == Snapshot::Absent {
            if let Some(info) = path.parent() {
                if root.read(info, false)? == Snapshot::Absent {
                    apply(
                        &root,
                        info,
                        &Snapshot::Absent,
                        &Snapshot::private_directory(),
                    )?;
                }
            }
        }
        let desired = if seen == Snapshot::Absent {
            Snapshot::file(base.into_bytes())
        } else {
            with_bytes(&seen, base.into_bytes())
        };
        apply(&root, path, &seen, &desired)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};
    use wenlan_types::team::{TeamProjectSkillFile, TeamSharedSkill};

    fn git(repo: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn shared(name: &str, body: &str) -> ReceivedSkill {
        ReceivedSkill {
            team: "team-digest".into(),
            team_name: "Fixture team".into(),
            space: "Roadmap".into(),
            repo_id: Some("repo-identity".into()),
            skill: TeamSharedSkill {
                name: name.into(),
                revision: "c".repeat(64),
                approved_at: None,
                files: vec![
                    TeamProjectSkillFile {
                        path: "SKILL.md".into(),
                        text: format!("---\nname: {name}\ndescription: A team step\n---\n{body}"),
                    },
                    TeamProjectSkillFile {
                        path: "notes/more.md".into(),
                        text: "More.\n".into(),
                    },
                ],
            },
        }
    }

    /// UX-SKILL-SHARE-2: one project's team skills go into the repository's
    /// own Claude Code and Codex skills folders, hidden from Git; the
    /// repository's own skill of the same name wins; when the team stops
    /// sharing, only what Wenlan placed, unchanged, goes.
    #[test]
    fn rulesync_checkout_project_team_skills_are_placed_hidden_from_git_and_taken_out() {
        let scratch = tempfile::tempdir().unwrap();
        let repo = scratch.path().join("checkout");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "--quiet"]);
        let own = "---\nname: review\ndescription: The repository's own\n---\nOurs.\n";
        fs::create_dir_all(repo.join(".claude/skills/review")).unwrap();
        fs::write(repo.join(".claude/skills/review/SKILL.md"), own).unwrap();
        git(&repo, &["add", "."]);

        let mut placed = Placed::default();
        let mut result = crate::rulesync_routes::report("checkout");
        sync(
            &repo,
            &[shared("ship", "Tag it.\n"), shared("review", "Theirs.\n")],
            &mut placed,
            &mut result,
        )
        .unwrap();
        for skills_root in ROOTS {
            let text = fs::read_to_string(repo.join(skills_root).join("ship/SKILL.md")).unwrap();
            assert!(text.ends_with("Tag it.\n"), "{text}");
            assert!(repo.join(skills_root).join("ship/notes/more.md").is_file());
        }
        // Hidden from Git: nothing new shows as untracked.
        assert_eq!(
            git(&repo, &["status", "--porcelain", "--untracked-files=all"]),
            "A  .claude/skills/review/SKILL.md\n"
        );
        // The repository's own skill wins, in both folders.
        assert_eq!(
            fs::read_to_string(repo.join(".claude/skills/review/SKILL.md")).unwrap(),
            own
        );
        assert!(!repo.join(".agents/skills/review").exists());
        assert_eq!(
            placed.held,
            BTreeMap::from([("review".to_string(), Held::YoursUsed)])
        );
        assert!(
            result
                .message
                .contains("A skill folder named review is already in this repository"),
            "{result:?}"
        );
        assert!(result.blocked.is_empty(), "{result:?}");

        // Changed in the repository: left as it is, with a reason.
        let edited = repo.join(".agents/skills/ship/SKILL.md");
        fs::write(&edited, "Mine now.\n").unwrap();
        let mut result = crate::rulesync_routes::report("checkout");
        sync(
            &repo,
            &[shared("ship", "Tag it again.\n")],
            &mut placed,
            &mut result,
        )
        .unwrap();
        assert_eq!(result.blocked.len(), 1, "{result:?}");
        assert_eq!(fs::read_to_string(&edited).unwrap(), "Mine now.\n");
        assert!(
            fs::read_to_string(repo.join(".claude/skills/ship/SKILL.md"))
                .unwrap()
                .ends_with("Tag it again.\n")
        );

        // No longer shared: the unchanged copy goes, the changed one stays
        // the person's, and Git sees it again.
        let mut result = crate::rulesync_routes::report("checkout");
        sync(&repo, &[], &mut placed, &mut result).unwrap();
        assert!(!repo.join(".claude/skills/ship").exists());
        assert_eq!(fs::read_to_string(&edited).unwrap(), "Mine now.\n");
        assert!(result.message.contains("left it as yours"), "{result:?}");
        assert!(
            placed.paths.is_empty() && placed.held.is_empty(),
            "{placed:?}"
        );
        let exclude = fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
        assert!(!exclude.contains(EXCLUDE_START), "{exclude}");
        assert!(
            git(&repo, &["status", "--porcelain", "--untracked-files=all"])
                .contains("?? .agents/skills/ship/")
        );
    }

    /// Two team Spaces sharing one name for this repository (whatever its
    /// case) are both skipped with that reason; a linked skills folder holds
    /// back what would go there as a read problem, not as the repository's
    /// own; and the skills folders Wenlan made go once they are empty.
    #[test]
    fn rulesync_checkout_team_skills_same_name_and_a_linked_folder_are_held_and_made_folders_go() {
        let scratch = tempfile::tempdir().unwrap();
        let repo = scratch.path().join("checkout");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "--quiet"]);

        let mut placed = Placed::default();
        let mut result = crate::rulesync_routes::report("checkout");
        let mut other = shared("Lint", "B.\n");
        other.space = "Other".into();
        sync(
            &repo,
            &[shared("ship", "Tag it.\n"), shared("lint", "A.\n"), other],
            &mut placed,
            &mut result,
        )
        .unwrap();
        assert!(result.blocked.is_empty(), "{result:?}");
        assert_eq!(placed.held.get("lint"), Some(&Held::SameName));
        assert_eq!(placed.held.get("Lint"), Some(&Held::SameName));
        assert!(
            result
                .message
                .contains("More than one team Space shares a skill named lint"),
            "{result:?}"
        );
        for skills_root in ROOTS {
            assert!(repo.join(skills_root).join("ship/SKILL.md").is_file());
            assert!(!repo.join(skills_root).join("lint").exists());
        }

        // No longer shared: what Wenlan placed goes, and so do the skills
        // folders it made.
        let mut result = crate::rulesync_routes::report("checkout");
        sync(&repo, &[], &mut placed, &mut result).unwrap();
        assert!(result.blocked.is_empty(), "{result:?}");
        assert!(placed.is_empty(), "{placed:?}");
        assert!(!repo.join(".claude").exists());
        assert!(!repo.join(".agents").exists());

        // Links need Unix here; the checks above run everywhere.
        #[cfg(unix)]
        {
            // A linked skills folder: nothing is written through it, and the
            // reason is a read problem, not "already in this repository".
            fs::create_dir_all(repo.join("elsewhere")).unwrap();
            fs::create_dir_all(repo.join(".claude")).unwrap();
            std::os::unix::fs::symlink(repo.join("elsewhere"), repo.join(".claude/skills"))
                .unwrap();
            let mut result = crate::rulesync_routes::report("checkout");
            sync(
                &repo,
                &[shared("ship", "Tag it.\n")],
                &mut placed,
                &mut result,
            )
            .unwrap();
            assert_eq!(placed.held.get("ship"), Some(&Held::FolderUnreadable));
            assert!(
                result.message.contains("could not read .claude/skills"),
                "{result:?}"
            );
            assert!(
                !result.message.contains("already in this repository"),
                "{result:?}"
            );
            assert!(!repo.join("elsewhere/ship").exists());
            assert!(!repo.join(".agents/skills/ship").exists());
        }
    }
}
