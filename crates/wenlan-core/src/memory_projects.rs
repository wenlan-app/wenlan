// SPDX-License-Identifier: Apache-2.0
//! Which project each memory belongs to, read from the folder its AI tool's
//! note was made in (UX-MEM-11). Reads a few files; runs no program.

use crate::ai_memory_import::{
    claude_cwd, claude_cwd_from_known, claude_project_name, key_tool, LoggedCwd, MemoryTool,
};
use crate::db::ai_memory_import::{Decided, LedgerRow};
use crate::db::derived_space::SpaceFacts;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use wenlan_types::requests::MemoryProject;

/// Where every memory belongs, and what to remember about it.
pub struct MemoryProjects {
    noted: BTreeMap<String, BTreeMap<MemoryProject, BTreeSet<String>>>,
    /// Ledger rows, by key, whose folder was seen to belong to a repository
    /// or a Space, where the row does not say so yet.
    pub learned: Vec<(String, String)>,
}

impl MemoryProjects {
    /// The projects of memory `id` with the tools that noted it in each. One
    /// no tool noted is in its Space's project.
    pub fn of(&self, id: &str, space: Option<&str>) -> BTreeMap<MemoryProject, BTreeSet<String>> {
        self.noted.get(id).cloned().unwrap_or_else(|| {
            let project = match space {
                Some(space) => MemoryProject::Named(space.into()),
                None => MemoryProject::NoProject,
            };
            BTreeMap::from([(project, BTreeSet::new())])
        })
    }
}

/// `spaces` are the registered Spaces' names.
pub fn memory_projects(
    rows: &[LedgerRow],
    facts: &SpaceFacts,
    spaces: &BTreeSet<String>,
    home: Option<&Path>,
) -> MemoryProjects {
    let known = facts.known_folders();
    let place = |row: &LedgerRow| {
        let tool = key_tool(&row.key)?;
        Some((tool.as_str(), row.key.split('\t').nth(1)?.to_string()))
    };
    let remembered: BTreeMap<_, _> = rows
        .iter()
        .filter_map(|row| Some((place(row)?, row.project.clone()?)))
        .collect();
    let mut resolved = BTreeMap::<(&str, String), Found>::new();
    let mut out = MemoryProjects {
        noted: BTreeMap::new(),
        learned: Vec::new(),
    };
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
                    let cwd = match claude_cwd(kept) {
                        LoggedCwd::One(cwd) => Some(cwd),
                        _ => claude_cwd_from_known(kept, &known),
                    };
                    let home = kept.ancestors().nth(3).or(home);
                    match (cwd, remembered.get(&place)) {
                        (Some(cwd), _) => (cwd, home),
                        (None, Some(project)) => {
                            return Found::other(MemoryProject::Named(project.clone()))
                        }
                        (None, None) => match unread_claude_folder(kept) {
                            Some(folder) => (folder, home),
                            // Outside home: nothing says which folder it was.
                            None => return Found::other(MemoryProject::NoProject),
                        },
                    }
                }
            };
            let found = project_of(&folder, facts, spaces, home);
            match remembered.get(&place) {
                Some(project) if found.guessed && !folder.exists() => {
                    Found::other(MemoryProject::Named(project.clone()))
                }
                _ => found,
            }
        });
        if let (true, MemoryProject::Named(name)) = (found.lasting, &found.project) {
            if row.project.as_ref() != Some(name) {
                out.learned.push((row.key.clone(), name.clone()));
            }
        }
        out.noted
            .entry(id.clone())
            .or_default()
            .entry(found.project.clone())
            .or_default()
            .insert(tool.as_str().into());
    }
    out
}

struct Found {
    project: MemoryProject,
    /// Read from a repository or a Space: worth remembering for when the
    /// folder is gone.
    lasting: bool,
    /// Only the folder's own name.
    guessed: bool,
}

impl Found {
    fn other(project: MemoryProject) -> Self {
        Self {
            project,
            lasting: false,
            guessed: false,
        }
    }
}

/// The folder of a Claude Code project whose conversations are gone, spelled
/// back from the name Claude Code gave it: `<home>/.claude/projects/<name>`
/// says where home is. One that is gone is told apart only from a folder in
/// home that holds projects.
fn unread_claude_folder(kept: &Path) -> Option<PathBuf> {
    let home = kept.ancestors().nth(3)?;
    let name = last_name(kept);
    let rest = name.strip_prefix(&claude_project_name(home))?;
    // Claude Code's own worktrees are inside the repository.
    let rest = rest.split("--claude-worktrees-").next()?;
    if rest.is_empty() {
        return Some(home.to_path_buf());
    }
    let rest = rest.strip_prefix('-')?;
    if let Some(folder) = folder_called(home, rest) {
        return Some(folder);
    }
    let parent = std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|parent| {
            rest.strip_prefix(&claude_project_name(Path::new(&last_name(parent))))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        })
        .find(|parent| !is_checkout(parent) && only_holds_projects(parent));
    Some(match parent {
        Some(parent) => {
            let inside = rest[last_name(&parent).len()..].trim_start_matches('-');
            parent.join(inside)
        }
        None => home.join(rest),
    })
}

/// The folder in `dir` that Claude Code would call `name`. Not looked for
/// inside a checkout: `app-web` is more likely a project that is gone than
/// the folder `web` of `app`.
fn folder_called(dir: &Path, name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?.flatten();
    entries.map(|entry| entry.path()).find_map(|path| {
        let rest = name.strip_prefix(&claude_project_name(Path::new(&last_name(&path))))?;
        if rest.is_empty() {
            return path.is_dir().then_some(path);
        }
        let rest = rest.strip_prefix('-')?;
        (!is_checkout(&path)).then(|| folder_called(&path, rest))?
    })
}

fn project_of(
    folder: &Path,
    facts: &SpaceFacts,
    spaces: &BTreeSet<String>,
    home: Option<&Path>,
) -> Found {
    // First: what needs no look at the folder itself.
    if is_codex_chat(folder) && facts.mapped_space(folder).is_none() {
        return Found::other(MemoryProject::CodexChats);
    }
    if home == Some(folder) {
        return Found::other(MemoryProject::NoProject);
    }
    let root = checkout_of(folder).filter(|root| home != Some(root));
    let name = facts
        .folder_space(folder, root.as_deref(), spaces)
        .or_else(|| root.as_deref().map(last_name));
    if name.is_none() && only_holds_projects(folder) {
        return Found::other(MemoryProject::NoProject);
    }
    Found {
        lasting: name.is_some(),
        guessed: name.is_none(),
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

/// The main checkout a folder is in. A `.git` folder that is no repository
/// (git needs its `HEAD`) is passed over.
fn checkout_of(folder: &Path) -> Option<PathBuf> {
    let mut from = folder.to_path_buf();
    loop {
        let root = crate::conversation_intake::repo_root_of(&from.to_string_lossy())?;
        let root = PathBuf::from(root);
        if !root.join(".git").is_dir() || is_checkout(&root) {
            return Some(root);
        }
        from = root.parent()?.to_path_buf();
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

    fn projects(found: &MemoryProjects, id: &str) -> Vec<MemoryProject> {
        found.of(id, None).into_keys().collect()
    }

    #[test]
    fn ux_mem_11_a_folder_names_its_project() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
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
        let pointer = format!("gitdir: {}/shop/.git/worktrees/shop-fix", repos.display());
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
            (outside.clone(), MemoryProject::NoProject),
        ] {
            let found = memory_projects(&[row(&folder, "one")], &facts, &spaces, Some(&home));
            assert_eq!(projects(&found, "one"), [expected], "{}", folder.display());
        }
        // Noted in two projects: in both.
        let rows = [
            row(&repos.join("shop"), "one"),
            row(&kept("code/garden-app"), "one"),
        ];
        assert_eq!(
            projects(&memory_projects(&rows, &facts, &spaces, Some(&home)), "one"),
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
        );
        assert_eq!(found.learned, [(seen.key.clone(), "shop".to_string())]);
        seen.project = Some("shop".into());
        std::fs::remove_dir_all(repos.join("shop-fix")).unwrap();
        let rows = [seen, row(&repos.join("shop-fix"), "later")];
        let found = memory_projects(&rows, &facts, &spaces, Some(&home));
        assert_eq!(projects(&found, "one"), [named("shop")]);
        assert_eq!(projects(&found, "later"), [named("shop")]);
        // So does a project outside home whose conversations are gone.
        let mut seen = row(&outside, "far");
        seen.project = Some("shop".into());
        let far = memory_projects(&[seen], &facts, &spaces, Some(&home));
        assert_eq!(projects(&far, "far"), [named("shop")]);
        // No tool noted it: its Space, else no project.
        let untied = |space| found.of("own", space).into_keys().collect::<Vec<_>>();
        assert_eq!(untied(Some("Garden")), [named("Garden")]);
        assert_eq!(untied(None), [MemoryProject::NoProject]);
    }
}
