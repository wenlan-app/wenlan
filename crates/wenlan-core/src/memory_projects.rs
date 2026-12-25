// SPDX-License-Identifier: Apache-2.0
//! Which project each memory belongs to, read from the folder its AI tool's
//! note was made in (UX-MEM-11). Reads a few files; runs no program.

use crate::ai_memory_import::{
    claude_cwd, claude_cwd_from_known, claude_project_name, key_tool, LoggedCwd, MemoryTool,
};
use crate::db::ai_memory_import::{Decided, LedgerRow};
use crate::db::derived_space::SpaceFacts;
use crate::folder_looks::Looks;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use wenlan_types::requests::MemoryProject;

/// Where every memory belongs, and what to remember about it.
pub struct MemoryProjects {
    noted: BTreeMap<String, BTreeMap<MemoryProject, BTreeSet<String>>>,
    /// Ledger rows, by key, whose folder was seen to belong to a repository
    /// or a Space, where the row does not say so yet.
    pub learned: Vec<(String, String)>,
    /// Whether work folders were looked into. Without, the names are only
    /// what is remembered: good to show, not to file memories by.
    pub looked: bool,
    /// Memories, with the project, whose name is only their folder's own
    /// because the system held the folder back and neither Wenlan nor Codex
    /// remembers its project.
    unsure: BTreeSet<(String, MemoryProject)>,
    /// Memories, with the project, whose name is only their folder's own.
    guessed: BTreeSet<(String, MemoryProject)>,
    /// Every folder the system held back in this read.
    held_folders: Vec<String>,
    /// The one spelling of a name that differs only in capitals, by its
    /// lower case: "Savoir" and "savoir" are one project.
    spelling: BTreeMap<String, String>,
}

impl MemoryProjects {
    /// The projects of memory `id` with the tools that noted it in each. One
    /// no tool noted is in its Space's project.
    pub fn of(&self, id: &str, space: Option<&str>) -> BTreeMap<MemoryProject, BTreeSet<String>> {
        self.noted.get(id).cloned().unwrap_or_else(|| {
            let project = match space {
                Some(space) => self.spelled(MemoryProject::Named(space.into())),
                None => MemoryProject::NoProject,
            };
            BTreeMap::from([(project, BTreeSet::new())])
        })
    }

    /// The folders the system held back, when a name is a guess for it.
    pub fn held_folders(&self) -> &[String] {
        match self.unsure.is_empty() {
            true => &[],
            false => &self.held_folders,
        }
    }

    /// Whether memory `id` is in `project` only by the name of a folder the
    /// system held back: shown, never sorted or filed by.
    pub fn is_unsure(&self, id: &str, project: &MemoryProject) -> bool {
        self.unsure.contains(&(id.to_string(), project.clone()))
    }

    /// Whether nothing but a folder's own name puts memory `id` in `project`:
    /// "src" or "app" can be anybody's, so no Space is chosen by it.
    pub fn is_guess(&self, id: &str, project: &MemoryProject) -> bool {
        self.is_unsure(id, project) || self.guessed.contains(&(id.to_string(), project.clone()))
    }

    fn spelled(&self, project: MemoryProject) -> MemoryProject {
        match project {
            MemoryProject::Named(name) => MemoryProject::Named(
                self.spelling
                    .get(&name.to_lowercase())
                    .cloned()
                    .unwrap_or(name),
            ),
            other => other,
        }
    }

    /// Folds again, keeping the spelling a project was already sorted into
    /// topics under (`sorted`), so its topics stay with it whatever else
    /// changes. The topic homes are stored by that spelling.
    pub fn keep_sorted_spellings(&mut self, spaces: &BTreeSet<String>, sorted: &BTreeSet<String>) {
        self.fold_spellings(spaces, sorted);
    }

    /// Folds names that differ only in capitals into one spelling: one
    /// already sorted into topics, else a registered Space's own, else the
    /// one most memories were noted under, else the first in order. A
    /// repository's name at its origin and its folder's name can differ
    /// only so.
    fn fold_spellings(&mut self, spaces: &BTreeSet<String>, sorted: &BTreeSet<String>) {
        let mut counts = BTreeMap::<String, BTreeMap<String, usize>>::new();
        for projects in self.noted.values() {
            for project in projects.keys() {
                if let MemoryProject::Named(name) = project {
                    *counts
                        .entry(name.to_lowercase())
                        .or_default()
                        .entry(name.clone())
                        .or_default() += 1;
                }
            }
        }
        for name in spaces.iter().chain(sorted) {
            counts
                .entry(name.to_lowercase())
                .or_default()
                .entry(name.clone())
                .or_default();
        }
        self.spelling = counts
            .into_iter()
            .filter_map(|(lower, spellings)| {
                let most_of = |keep: &dyn Fn(&str) -> bool| {
                    spellings
                        .iter()
                        .filter(|(name, _)| keep(name))
                        .max_by(|a, b| {
                            (spaces.contains(a.0), a.1)
                                .cmp(&(spaces.contains(b.0), b.1))
                                .then(b.0.cmp(a.0))
                        })
                        .map(|(name, _)| name)
                };
                let chosen = most_of(&|name| sorted.contains(name))
                    .or_else(|| most_of(&|_| true))?
                    .clone();
                (spellings.len() > 1 || chosen != lower).then_some((lower, chosen))
            })
            .collect();
        if self.spelling.is_empty() {
            return;
        }
        let mut folded = BTreeMap::<String, BTreeMap<MemoryProject, BTreeSet<String>>>::new();
        for (id, projects) in std::mem::take(&mut self.noted) {
            let entry = folded.entry(id).or_default();
            for (project, tools) in projects {
                entry
                    .entry(self.spelled(project))
                    .or_default()
                    .extend(tools);
            }
        }
        self.noted = folded;
        let respelled = |names: &BTreeSet<(String, MemoryProject)>| {
            names
                .iter()
                .map(|(id, project)| (id.clone(), self.spelled(project.clone())))
                .collect()
        };
        let (unsure, guessed) = (respelled(&self.unsure), respelled(&self.guessed));
        (self.unsure, self.guessed) = (unsure, guessed);
    }
}

/// `spaces` are the registered Spaces' names.
pub fn memory_projects(
    rows: &[LedgerRow],
    facts: &SpaceFacts,
    spaces: &BTreeSet<String>,
    home: Option<&Path>,
    codex: Option<&Path>,
) -> MemoryProjects {
    memory_projects_with(rows, facts, spaces, home, codex, &Looks::here(home))
}

/// The same, with no look into any work folder: each memory keeps the
/// project remembered for it, else what Codex remembers, else its folder's
/// name. For when the looks themselves give no answer.
pub fn memory_projects_unlooked(
    rows: &[LedgerRow],
    facts: &SpaceFacts,
    spaces: &BTreeSet<String>,
    home: Option<&Path>,
    codex: Option<&Path>,
) -> MemoryProjects {
    memory_projects_with(rows, facts, spaces, home, codex, &Looks::none())
}

/// A folder the system holds back is not looked into: it keeps the project
/// remembered for it, else its own name, and is looked at again later.
fn memory_projects_with(
    rows: &[LedgerRow],
    facts: &SpaceFacts,
    spaces: &BTreeSet<String>,
    home: Option<&Path>,
    codex: Option<&Path>,
    looks: &Looks,
) -> MemoryProjects {
    let known = facts.known_folders();
    let gone = |folder: &Path| looks.held(folder) || !folder.exists();
    let place = |row: &LedgerRow| {
        let tool = key_tool(&row.key)?;
        Some((tool.as_str(), row.key.split('\t').nth(1)?.to_string()))
    };
    let remembered: BTreeMap<_, _> = rows
        .iter()
        .filter_map(|row| Some((place(row)?, row.project.clone()?)))
        .collect();
    let mut resolved = BTreeMap::<(&str, String), Found>::new();
    let mut codex_projects = None;
    let mut out = MemoryProjects {
        noted: BTreeMap::new(),
        learned: Vec::new(),
        looked: !looks.is_none(),
        unsure: BTreeSet::new(),
        guessed: BTreeSet::new(),
        held_folders: Vec::new(),
        spelling: BTreeMap::new(),
    };
    let mut certain = BTreeSet::new();
    for row in rows {
        let (Decided::Point { id, .. } | Decided::Same { id }) = &row.decided else {
            continue;
        };
        let (Some(tool), Some(place)) = (key_tool(&row.key), place(row)) else {
            continue;
        };
        let found = resolved.entry(place.clone()).or_insert_with(|| {
            let kept = Path::new(&place.1);
            let (folder, home) = match tool {
                _ if place.1.is_empty() => return Found::other(MemoryProject::NoProject),
                MemoryTool::Codex => (kept.to_path_buf(), home),
                MemoryTool::ClaudeCode => {
                    let logged = claude_cwd(kept);
                    let several = matches!(logged, LoggedCwd::Several);
                    let cwd = match logged {
                        LoggedCwd::One(cwd) => Some(cwd),
                        _ => claude_cwd_from_known(kept, &known),
                    };
                    let home = kept.ancestors().nth(3).or(home);
                    if let Some(cwd) = cwd {
                        (cwd, home)
                    } else {
                        let (there, passed_over) = match several {
                            true => (Vec::new(), false),
                            false => standing_claude_folders(kept, looks),
                        };
                        let folder = match (there.as_slice(), remembered.get(&place)) {
                            ([folder], _) => Some(folder.clone()),
                            (_, Some(project)) => {
                                return Found::other(MemoryProject::Named(project.clone()))
                            }
                            ([], None) if !several => gone_claude_folder(kept, looks),
                            _ => None,
                        };
                        // Read from a name that can stand for another folder
                        // too: shown, never remembered.
                        return match folder {
                            Some(folder) => {
                                let found = project_of(&folder, facts, spaces, home, looks);
                                if found.guessed && (found.held || gone(&folder)) {
                                    if let Some(project) = remembered.get(&place) {
                                        return Found::other(MemoryProject::Named(project.clone()));
                                    }
                                    if let Some(name) =
                                        codex_project(&mut codex_projects, codex, &folder)
                                    {
                                        return Found::other(MemoryProject::Named(name));
                                    }
                                }
                                Found {
                                    lasting: false,
                                    // The real folder can be in the one
                                    // that was passed over.
                                    held: found.held
                                        || (found.guessed && there.is_empty() && passed_over),
                                    ..found
                                }
                            }
                            None => Found {
                                held: passed_over,
                                ..Found::other(MemoryProject::NoProject)
                            },
                        };
                    }
                }
            };
            let found = project_of(&folder, facts, spaces, home, looks);
            match remembered.get(&place) {
                Some(project) if found.guessed && (found.held || gone(&folder)) => {
                    Found::other(MemoryProject::Named(project.clone()))
                }
                _ if found.guessed && (found.held || gone(&folder)) => {
                    codex_project(&mut codex_projects, codex, &folder)
                        .map_or(found, |name| Found::other(MemoryProject::Named(name)))
                }
                _ => found,
            }
        });
        if let (true, MemoryProject::Named(name)) = (found.lasting, &found.project) {
            if row.project.as_ref() != Some(name) {
                out.learned.push((row.key.clone(), name.clone()));
            }
        }
        let named = (id.clone(), found.project.clone());
        match (found.held, found.guessed) {
            (true, _) => out.unsure.insert(named),
            (false, true) => out.guessed.insert(named),
            (false, false) => certain.insert(named),
        };
        out.noted
            .entry(id.clone())
            .or_default()
            .entry(found.project.clone())
            .or_default()
            .insert(tool.as_str().into());
    }
    out.fold_spellings(spaces, &BTreeSet::new());
    // Another folder that answered puts the memory there for certain, also
    // under a spelling that was folded into this one.
    for (id, project) in certain {
        let named = (id, out.spelled(project));
        out.unsure.remove(&named);
    }
    if out.looked {
        out.held_folders = looks.held_folders();
    }
    out
}

/// The repository Codex remembers for a folder that is gone.
fn codex_project(
    read: &mut Option<std::sync::Arc<BTreeMap<String, String>>>,
    codex: Option<&Path>,
    folder: &Path,
) -> Option<String> {
    let folder = folder.to_str()?.trim_end_matches(['/', '\\']);
    if folder.is_empty() {
        return None;
    }
    let projects = read.get_or_insert_with(|| {
        codex
            .map(crate::db::codex_state::repositories)
            .unwrap_or_default()
    });
    projects.get(folder).cloned()
}

struct Found {
    project: MemoryProject,
    /// Read from a repository or a Space: worth remembering for when the
    /// folder is gone.
    lasting: bool,
    /// Only the folder's own name.
    guessed: bool,
    /// Guessed because the system held the folder back.
    held: bool,
}

impl Found {
    fn other(project: MemoryProject) -> Self {
        Self {
            project,
            lasting: false,
            guessed: false,
            held: false,
        }
    }
}

/// Home, and what Claude Code's name for a project says after it:
/// `<home>/.claude/projects/<name>` says where home is.
fn name_in_home(kept: &Path) -> Option<(&Path, String)> {
    let home = kept.ancestors().nth(3)?;
    let name = last_name(kept);
    let rest = name.strip_prefix(&claude_project_name(home))?;
    // Claude Code's own worktrees are inside the repository.
    let rest = rest.split("--claude-worktrees-").next()?;
    if rest.is_empty() {
        return Some((home, String::new()));
    }
    Some((home, rest.strip_prefix('-')?.to_string()))
}

/// Every folder that is there and that Claude Code would give this name, and
/// whether one that can hold it was held back and passed over.
fn standing_claude_folders(kept: &Path, looks: &Looks) -> (Vec<PathBuf>, bool) {
    let (mut found, mut passed_over) = (Vec::new(), false);
    match name_in_home(kept) {
        Some((home, rest)) if rest.is_empty() => found.push(home.to_path_buf()),
        Some((home, rest)) => folders_called(home, &rest, &mut found, &mut passed_over, looks),
        None => {}
    }
    (found, passed_over)
}

/// Not looked for inside a checkout or worktree: `app-web` is more likely a
/// project that is gone than the folder `web` of `app`.
fn folders_called(
    dir: &Path,
    name: &str,
    found: &mut Vec<PathBuf>,
    passed_over: &mut bool,
    looks: &Looks,
) {
    for path in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = path.path();
        let Some(rest) = name.strip_prefix(&encoded(&path)) else {
            continue;
        };
        if looks.held(&path) {
            *passed_over |= rest.is_empty() || rest.starts_with('-');
            continue;
        }
        if rest.is_empty() && path.is_dir() {
            found.push(path);
        } else if let Some(rest) = rest.strip_prefix('-') {
            if !is_checkout(&path) && !path.join(".git").is_file() {
                folders_called(&path, rest, found, passed_over, looks);
            }
        }
    }
}

/// A project folder that is gone, told apart only from a folder in home that
/// holds projects.
fn gone_claude_folder(kept: &Path, looks: &Looks) -> Option<PathBuf> {
    let (home, rest) = name_in_home(kept)?;
    let parent = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .find(|parent| {
            rest.strip_prefix(&encoded(parent))
                .is_some_and(|rest| rest.starts_with('-'))
                && !looks.held(parent)
                && !is_checkout(parent)
                && only_holds_projects(parent)
        });
    let (parent, name) = match &parent {
        Some(parent) => (parent.as_path(), &rest[encoded(parent).len()..]),
        None => (home, rest.as_str()),
    };
    let name = name.trim_start_matches('-');
    // Nothing is left of a name in Chinese, say.
    (!name.is_empty()).then(|| parent.join(name))
}

/// What Claude Code makes of a folder's own name.
fn encoded(folder: &Path) -> String {
    claude_project_name(Path::new(&last_name(folder)))
}

fn project_of(
    folder: &Path,
    facts: &SpaceFacts,
    spaces: &BTreeSet<String>,
    home: Option<&Path>,
    looks: &Looks,
) -> Found {
    // First: what needs no look at the folder itself.
    if is_codex_chat(folder) && facts.mapped_space(folder).is_none() {
        return Found::other(MemoryProject::CodexChats);
    }
    if home == Some(folder) {
        return Found::other(MemoryProject::NoProject);
    }
    if looks.held(folder) {
        return Found {
            lasting: false,
            guessed: true,
            held: true,
            project: MemoryProject::Named(last_name(folder)),
        };
    }
    let root = checkout_of(folder, looks);
    let held = root.is_err();
    let root = root.ok().flatten().filter(|root| home != Some(root));
    let name = facts
        .folder_space(folder, root.as_deref(), spaces)
        .or_else(|| root.as_deref().map(last_name));
    if name.is_none() && only_holds_projects(folder) {
        return Found::other(MemoryProject::NoProject);
    }
    Found {
        lasting: name.is_some(),
        guessed: name.is_none(),
        held: held && name.is_none(),
        project: MemoryProject::Named(name.unwrap_or_else(|| last_name(folder))),
    }
}

/// `Documents/Codex/<date>/…`: the folder Codex makes for a chat held
/// outside any project.
fn is_codex_chat(folder: &Path) -> bool {
    let parts: Vec<_> = folder
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    parts.windows(3).any(|w| {
        w[0] == "Documents"
            && w[1] == "Codex"
            && w[2]
                .get(..10)
                .is_some_and(|date| chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok())
    })
}

/// A folder the system holds back, so nobody can say what is in it.
struct HeldBack;

/// The main checkout a folder is in. A `.git` folder that is no repository
/// (git needs its `HEAD`) is passed over. An error when it is held back.
fn checkout_of(folder: &Path, looks: &Looks) -> Result<Option<PathBuf>, HeldBack> {
    let mut from = folder.to_path_buf();
    loop {
        let Some(root) = crate::conversation_intake::repo_root_of(&from.to_string_lossy()) else {
            return Ok(None);
        };
        let root = PathBuf::from(root);
        // A worktree's main checkout can be in an area held back.
        if looks.held(&root) {
            return Err(HeldBack);
        }
        if !root.join(".git").is_dir() || is_checkout(&root) {
            return Ok(Some(root));
        }
        let Some(parent) = root.parent() else {
            return Ok(None);
        };
        from = parent.to_path_buf();
    }
}

fn is_checkout(folder: &Path) -> bool {
    folder.join(".git/HEAD").is_file()
}

/// A folder such as `~/Repos`: no project itself, with checkouts in it.
fn only_holds_projects(folder: &Path) -> bool {
    std::fs::read_dir(folder)
        .is_ok_and(|entries| entries.flatten().any(|entry| is_checkout(&entry.path())))
}

fn last_name(folder: &Path) -> String {
    folder
        .file_name()
        .unwrap_or(folder.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folder with links resolved. Windows writes that as `\\\\?\\C:\\…`,
    /// which no AI tool notes.
    fn plain_home(folder: &tempfile::TempDir) -> PathBuf {
        let home = folder.path().canonicalize().unwrap();
        match home.to_str().and_then(|home| home.strip_prefix(r"\\?\")) {
            Some(plain) => PathBuf::from(plain),
            None => home,
        }
    }

    /// A worktree's `.git` file, which git writes with `/` on every system.
    fn gitdir(folder: &Path) -> String {
        format!(
            "gitdir: {}",
            folder.display().to_string().replace('\\', "/")
        )
    }

    fn projects(found: &MemoryProjects, id: &str) -> Vec<MemoryProject> {
        found.of(id, None).into_keys().collect()
    }

    #[test]
    fn ux_mem_11_a_folder_names_its_project() {
        let tmp = tempfile::tempdir().unwrap();
        let home = plain_home(&tmp);
        let repos = home.join("code");
        let checkout = |name: &str| {
            std::fs::create_dir_all(repos.join(name).join(".git")).unwrap();
            std::fs::write(repos.join(name).join(".git/HEAD"), "ref: x").unwrap();
        };
        checkout("shop");
        checkout("garden-app");
        // A stray `.git` folder does not make `code` a repository.
        std::fs::create_dir_all(repos.join(".git")).unwrap();
        std::fs::create_dir_all(repos.join("shop-fix")).unwrap();
        let pointer = gitdir(&repos.join("shop/.git/worktrees/shop-fix"));
        std::fs::write(repos.join("shop-fix/.git"), pointer).unwrap();
        std::fs::create_dir_all(repos.join("plain")).unwrap();
        let spaces_file = home.join("spaces.toml");
        std::fs::write(
            &spaces_file,
            "[[mapping]]\nprefix = \"~/code/garden-app\"\nspace = \"Garden\"\n",
        )
        .unwrap();
        let facts = SpaceFacts::read(
            &home.join("no-settings"),
            &home.join("no-store"),
            Some(&spaces_file),
            Some(&home),
        );
        let spaces = BTreeSet::from(["Garden".to_string()]);
        let named = |name: &str| MemoryProject::Named(name.into());
        let row = |folder: &Path, id: &str| LedgerRow {
            key: format!(
                "{}\t{}\thash",
                if folder.starts_with(home.join(".claude")) {
                    "claude-code"
                } else {
                    "codex"
                },
                folder.display()
            ),
            file: "file".into(),
            decided: Decided::Same { id: id.into() },
            gone: false,
            project: None,
        };
        let kept = |folder: &str| {
            let folder = home.components().chain(Path::new(folder).components());
            home.join(".claude/projects")
                .join(claude_project_name(&folder.collect::<PathBuf>()))
        };
        std::fs::create_dir_all(home.join("work/client/big-shop")).unwrap();
        std::fs::create_dir_all(repos.join("shop/web")).unwrap();
        let outside = home.join(".claude/projects/-Volumes-disk-shop");
        std::fs::create_dir_all(&outside).unwrap();
        // Two folders Claude Code names alike, and a name it cannot spell.
        for folder in ["work/a/b", "work/a-b", "專案/live/.git"] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
        std::fs::write(home.join("專案/live/.git/HEAD"), "ref: x").unwrap();
        // The folder `web` of a worktree is not the project `shop-fix-web`.
        std::fs::create_dir_all(repos.join("shop-fix/web")).unwrap();
        for (folder, expected) in [
            (repos.join("shop"), named("shop")),
            (repos.join("shop-fix"), named("shop")),
            (repos.join("garden-app/src"), named("Garden")),
            (
                home.join("Documents/Codex/2026-01-02/a-chat"),
                MemoryProject::CodexChats,
            ),
            (home.clone(), MemoryProject::NoProject),
            (PathBuf::new(), MemoryProject::NoProject),
            (repos.clone(), MemoryProject::NoProject),
            (repos.join("plain"), named("plain")),
            (repos.join("removed-worktree"), named("removed-worktree")),
            // Claude Code's name for a folder, its conversations gone.
            (kept("code/removed-app"), named("removed-app")),
            (kept("code/shop/.claude/worktrees/fix"), named("shop")),
            (kept(""), MemoryProject::NoProject),
            (kept("work/client/big-shop"), named("big-shop")),
            (kept("code/shop-web"), named("shop-web")),
            (kept("code/shop-fix-web"), named("shop-fix-web")),
            (kept("work/a/b"), MemoryProject::NoProject),
            (kept("專案/gone"), named("gone")),
            (kept("專案/日記"), MemoryProject::NoProject),
            (outside.clone(), MemoryProject::NoProject),
        ] {
            let found = memory_projects(&[row(&folder, "one")], &facts, &spaces, Some(&home), None);
            assert_eq!(projects(&found, "one"), [expected], "{}", folder.display());
        }
        // Noted in two projects: in both.
        let rows = [
            row(&repos.join("shop"), "one"),
            row(&kept("code/garden-app"), "one"),
        ];
        assert_eq!(
            projects(
                &memory_projects(&rows, &facts, &spaces, Some(&home), None),
                "one"
            ),
            [named("Garden"), named("shop")]
        );
        // A worktree seen once keeps its project after it is deleted, also
        // for a note read later. A plain folder is not remembered.
        let mut seen = row(&repos.join("shop-fix"), "one");
        let found = memory_projects(
            &[seen.clone(), row(&repos.join("plain"), "two")],
            &facts,
            &spaces,
            Some(&home),
            None,
        );
        assert_eq!(found.learned, [(seen.key.clone(), "shop".to_string())]);
        seen.project = Some("shop".into());
        std::fs::remove_dir_all(repos.join("shop-fix")).unwrap();
        let rows = [seen, row(&repos.join("shop-fix"), "later")];
        let found = memory_projects(&rows, &facts, &spaces, Some(&home), None);
        assert_eq!(projects(&found, "one"), [named("shop")]);
        assert_eq!(projects(&found, "later"), [named("shop")]);
        // So does a project outside home whose conversations are gone.
        let mut seen = row(&outside, "far");
        seen.project = Some("shop".into());
        let far = memory_projects(&[seen], &facts, &spaces, Some(&home), None);
        assert_eq!(projects(&far, "far"), [named("shop")]);
        // No tool noted it: its Space, else no project.
        let untied = |space| found.of("own", space).into_keys().collect::<Vec<_>>();
        assert_eq!(untied(Some("Garden")), [named("Garden")]);
        assert_eq!(untied(None), [MemoryProject::NoProject]);
    }
    #[test]
    fn ux_mem_11_deleted_folder_uses_codex_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let home = plain_home(&tmp);
        let codex = home.join(".codex");
        std::fs::create_dir(&codex).unwrap();
        let folder = home.join("code/gone-fix");
        let other = home.join("code/gone too");
        let state = crate::db::codex_state::write_for_test(
            &codex,
            &[
                "CREATE TABLE threads(cwd TEXT, git_origin_url TEXT)".into(),
                // The newest row for a folder wins.
                format!(
                    "INSERT INTO threads VALUES ('{}', 'https://example.com/me/old.git')",
                    folder.display()
                ),
                format!(
                    "INSERT INTO threads VALUES ('{}', 'git@github.com:me/shop.git')",
                    folder.display()
                ),
                format!(
                    "INSERT INTO threads VALUES ('{}/', 'https://example.com/me/garden/')",
                    other.display()
                ),
            ],
        );
        let before = std::fs::read(&state).unwrap();
        let facts = SpaceFacts::read(
            &home.join("no-settings"),
            &home.join("no-store"),
            None,
            Some(&home),
        );
        let row = LedgerRow {
            key: format!("codex\t{}\thash", folder.display()),
            file: "file".into(),
            decided: Decided::Same { id: "one".into() },
            gone: false,
            project: None,
        };
        let found = memory_projects(
            std::slice::from_ref(&row),
            &facts,
            &BTreeSet::new(),
            Some(&home),
            Some(&codex),
        );
        assert_eq!(
            projects(&found, "one"),
            [MemoryProject::Named("shop".into())]
        );
        assert!(found.learned.is_empty());
        let mut row = row;
        row.key = format!("codex\t{}\thash", other.display());
        let found = memory_projects(&[row], &facts, &BTreeSet::new(), Some(&home), Some(&codex));
        assert_eq!(
            projects(&found, "one"),
            [MemoryProject::Named("garden".into())]
        );
        // Codex's file is as it was, with nothing left beside it.
        assert_eq!(std::fs::read(&state).unwrap(), before);
        assert_eq!(std::fs::read_dir(&codex).unwrap().count(), 1);
    }

    #[test]
    fn ux_mem_11_deleted_folder_without_codex_answer_keeps_its_name() {
        let tmp = tempfile::tempdir().unwrap();
        let home = plain_home(&tmp);
        let codex = home.join(".codex");
        std::fs::create_dir(&codex).unwrap();
        let folder = home.join("code/gone-fix");
        let facts = SpaceFacts::read(
            &home.join("no-settings"),
            &home.join("no-store"),
            None,
            Some(&home),
        );
        let row = LedgerRow {
            key: format!("codex\t{}\thash", folder.display()),
            file: "file".into(),
            decided: Decided::Same { id: "one".into() },
            gone: false,
            project: None,
        };
        for create_table in [false, true] {
            if create_table {
                crate::db::codex_state::write_for_test(
                    &codex,
                    &["CREATE TABLE threads(cwd TEXT)".into()],
                );
            }
            let found = memory_projects(
                std::slice::from_ref(&row),
                &facts,
                &BTreeSet::new(),
                Some(&home),
                Some(&codex),
            );
            assert_eq!(
                projects(&found, "one"),
                [MemoryProject::Named("gone-fix".into())]
            );
        }
    }

    #[test]
    fn ux_mem_11_a_folder_held_back_keeps_its_name_and_holds_nobody() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::{Duration, Instant};
        let tmp = tempfile::tempdir().unwrap();
        let home = plain_home(&tmp);
        // A checkout in an area the system holds back, and one beside it.
        for folder in ["Papers/shop", "code/garden"] {
            std::fs::create_dir_all(home.join(folder).join(".git")).unwrap();
            std::fs::write(home.join(folder).join(".git/HEAD"), "ref: refs/heads/main").unwrap();
        }
        std::fs::create_dir(home.join("Papers/shop/docs")).unwrap();
        let (held, asked) = (
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicUsize::new(0)),
        );
        let probe = {
            let (held, asked, area) = (held.clone(), asked.clone(), home.join("Papers"));
            move |path: &Path| {
                if path == area {
                    asked.fetch_add(1, Ordering::SeqCst);
                    while held.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                true
            }
        };
        let probe: Arc<dyn Fn(&Path) -> bool + Send + Sync> = Arc::new(probe);
        let facts = SpaceFacts::read(
            &home.join("no-settings"),
            &home.join("no-store"),
            None,
            Some(&home),
        );
        let row = |folder: &str, id: &str, project: Option<&str>| LedgerRow {
            key: format!("codex\t{}\t{id}", home.join(folder).display()),
            file: "file".into(),
            decided: Decided::Same { id: id.into() },
            gone: false,
            project: project.map(str::to_string),
        };
        // A worktree in an open folder whose main checkout is held back.
        for tree in ["fix", "old"] {
            let kept = home.join("Papers/shop/.git/worktrees").join(tree);
            std::fs::create_dir_all(&kept).unwrap();
            std::fs::create_dir_all(home.join("wt").join(tree)).unwrap();
            std::fs::write(home.join("wt").join(tree).join(".git"), gitdir(&kept)).unwrap();
        }
        // A Claude Code project that only its folder's encoded name tells.
        let claude = home
            .join(".claude/projects")
            .join(format!("{}-Papers-shop", claude_project_name(&home)));
        std::fs::create_dir_all(&claude).unwrap();
        let mut from_claude = row("", "five", None);
        from_claude.key = format!("claude-code\t{}\tfive", claude.display());
        let rows = [
            row("Papers/shop/docs", "one", None),
            row("Papers/shop-old", "two", Some("shop")),
            row("code/garden", "three", None),
            row("wt/fix", "four", None),
            from_claude,
            row("wt/old", "eight", Some("shop")),
            // Noted under a held folder too, but this one answered.
            row("Papers/garden", "six", None),
            row("code/garden", "six", None),
            // Capitals fold: the guess goes with its spelling.
            row("Papers/Garden", "seven", None),
            row("Papers/Garden", "nine", None),
            row("code/garden", "nine", None),
        ];
        let read = || {
            let looks = Looks::with(Some(&home), probe.clone(), Duration::from_secs(1));
            memory_projects_with(&rows, &facts, &BTreeSet::new(), Some(&home), None, &looks)
        };
        let named = |name: &str| [MemoryProject::Named(name.into())];
        let began = Instant::now();
        let found = read();
        // Its own name, or the project remembered for it; never learned.
        assert_eq!(projects(&found, "one"), named("docs"));
        assert_eq!(projects(&found, "two"), named("shop"));
        assert_eq!(projects(&found, "three"), named("garden"));
        // Only the made-up name is unsure: nothing is sorted by it.
        assert!(found.is_unsure("one", &named("docs")[0]));
        assert!(!found.is_unsure("two", &named("shop")[0]));
        assert!(!found.is_unsure("three", &named("garden")[0]));
        assert!(found.looked);
        assert_eq!(found.held_folders(), ["Papers"]);
        let unsure = |id: &str| {
            projects(&found, id)
                .iter()
                .all(|name| found.is_unsure(id, name))
        };
        assert!(unsure("four"), "{:?}", projects(&found, "four"));
        assert!(unsure("five"), "{:?}", projects(&found, "five"));
        assert!(!unsure("six"));
        assert_eq!(projects(&found, "nine"), named("garden"));
        assert!(!unsure("nine"));
        // What is remembered for such a worktree is known, not a guess.
        assert_eq!(projects(&found, "eight"), named("shop"));
        assert!(!unsure("eight"));
        let mut folded = read();
        folded.keep_sorted_spellings(&BTreeSet::new(), &BTreeSet::new());
        assert_eq!(projects(&folded, "seven"), named("garden"));
        assert!(folded.is_unsure("seven", &named("garden")[0]));
        // Only the three rows of the folder that answered.
        assert_eq!(found.learned.len(), 3);
        assert!(found.learned.iter().all(|(_, name)| name == "garden"));
        // While the look still waits, the next reads start no look of their own.
        read();
        read();
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert!(began.elapsed() < Duration::from_secs(10));
        // Once the system lets the folder be read, it is read again.
        held.store(false, Ordering::SeqCst);
        let until = Instant::now() + Duration::from_secs(5);
        while projects(&read(), "one") != named("shop") && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let found = read();
        for id in ["one", "four", "five"] {
            assert_eq!(projects(&found, id), named("shop"), "{id}");
        }
        assert!(found.held_folders().is_empty());
        // Learned from every checkout that was read, never from a name that
        // Claude Code encoded ("five").
        assert_eq!(found.learned.len(), 5);
    }

    #[test]
    fn ux_mem_11_without_looks_each_memory_keeps_what_is_remembered() {
        let tmp = tempfile::tempdir().unwrap();
        let home = plain_home(&tmp);
        std::fs::create_dir_all(home.join("code/garden/.git")).unwrap();
        std::fs::write(home.join("code/garden/.git/HEAD"), "ref: refs/heads/main").unwrap();
        std::fs::create_dir(home.join("code/garden/beds")).unwrap();
        let facts = SpaceFacts::read(
            &home.join("no-settings"),
            &home.join("no-store"),
            None,
            Some(&home),
        );
        let row = |folder: &str, id: &str, project: Option<&str>| LedgerRow {
            key: format!("codex\t{}\t{id}", home.join(folder).display()),
            file: "file".into(),
            decided: Decided::Same { id: id.into() },
            gone: false,
            project: project.map(str::to_string),
        };
        let rows = [
            row("code/garden/beds", "one", Some("garden")),
            row("code/garden/beds-two", "two", None),
        ];
        let found = memory_projects_unlooked(&rows, &facts, &BTreeSet::new(), Some(&home), None);
        let named = |name: &str| [MemoryProject::Named(name.into())];
        assert_eq!(projects(&found, "one"), named("garden"));
        assert_eq!(projects(&found, "two"), named("beds-two"));
        assert!(
            found.learned.is_empty(),
            "nothing is learned without a look"
        );
    }
    #[test]
    fn ux_mem_11_names_that_differ_only_in_capitals_are_one_project() {
        let tmp = tempfile::tempdir().unwrap();
        let home = plain_home(&tmp);
        let facts = SpaceFacts::read(
            &home.join("no-settings"),
            &home.join("no-store"),
            None,
            Some(&home),
        );
        let row = |folder: &str, id: &str| LedgerRow {
            key: format!("codex\t{}\t{id}", home.join(folder).display()),
            file: "file".into(),
            decided: Decided::Same { id: id.into() },
            gone: false,
            project: None,
        };
        let rows = [
            row("code/Savoir", "one"),
            row("old/savoir", "two"),
            row("more/savoir", "three"),
        ];
        let named = |name: &str| vec![MemoryProject::Named(name.into())];
        // The spelling most memories were noted under.
        let found = memory_projects_unlooked(&rows, &facts, &BTreeSet::new(), Some(&home), None);
        for id in ["one", "two", "three"] {
            assert_eq!(projects(&found, id), named("savoir"));
        }
        // A registered Space's own spelling wins, also for a memory only the
        // Space holds.
        let spaces = BTreeSet::from(["Savoir".to_string()]);
        let found = memory_projects_unlooked(&rows, &facts, &spaces, Some(&home), None);
        for id in ["one", "two", "three"] {
            assert_eq!(projects(&found, id), named("Savoir"));
        }
        assert_eq!(
            found
                .of("in-space-only", Some("savoir"))
                .into_keys()
                .collect::<Vec<_>>(),
            named("Savoir")
        );
        // Already sorted into topics under one spelling: that one stays,
        // so its topics stay with it.
        let mut found = found;
        found.keep_sorted_spellings(&spaces, &BTreeSet::from(["savoir".to_string()]));
        for id in ["one", "two", "three"] {
            assert_eq!(projects(&found, id), named("savoir"));
        }
    }
}
