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

/// The projects of each memory an AI tool's note is tied to, by memory id.
/// `spaces` are the registered Spaces' names.
pub fn memory_projects(
    rows: &[LedgerRow],
    facts: &SpaceFacts,
    spaces: &BTreeSet<String>,
    home: Option<&Path>,
) -> BTreeMap<String, BTreeSet<MemoryProject>> {
    let known = facts.known_folders();
    let mut resolved = BTreeMap::<(&str, &str), MemoryProject>::new();
    let mut out = BTreeMap::<String, BTreeSet<MemoryProject>>::new();
    for row in rows {
        let (Decided::Point { id, .. } | Decided::Same { id }) = &row.decided else {
            continue;
        };
        let Some(tool) = key_tool(&row.key) else {
            continue;
        };
        let folder = row.key.split('\t').nth(1).unwrap_or_default();
        let project = resolved
            .entry((tool.as_str(), folder))
            .or_insert_with(|| match tool {
                _ if folder.is_empty() => MemoryProject::NoProject,
                MemoryTool::Codex => project_of(Path::new(folder), facts, spaces, home),
                MemoryTool::ClaudeCode => {
                    let kept = Path::new(folder);
                    let cwd = match claude_cwd(kept) {
                        LoggedCwd::One(cwd) => Some(cwd),
                        _ => claude_cwd_from_known(kept, &known)
                            .or_else(|| unread_claude_folder(kept)),
                    };
                    let cwd = cwd.as_deref().unwrap_or(kept);
                    let home = kept.ancestors().nth(3).or(home);
                    project_of(cwd, facts, spaces, home)
                }
            });
        out.entry(id.clone()).or_default().insert(project.clone());
    }
    out
}

/// The folder of a Claude Code project whose conversations are gone, spelled
/// back from the name Claude Code gave it: `<home>/.claude/projects/<name>`
/// says where home is, and a folder in home that only holds projects is told
/// apart from the project's own name.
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

fn project_of(
    folder: &Path,
    facts: &SpaceFacts,
    spaces: &BTreeSet<String>,
    home: Option<&Path>,
) -> MemoryProject {
    // First: what needs no look at the folder itself.
    if is_codex_chat(folder) && facts.mapped_space(folder).is_none() {
        return MemoryProject::CodexChats;
    }
    if home == Some(folder) {
        return MemoryProject::NoProject;
    }
    let root = checkout_of(folder).filter(|root| home != Some(root));
    if let Some(space) = facts.folder_space(folder, root.as_deref(), spaces) {
        return MemoryProject::Named(space);
    }
    match root {
        Some(root) => MemoryProject::Named(last_name(&root)),
        None if only_holds_projects(folder) => MemoryProject::NoProject,
        None => MemoryProject::Named(last_name(folder)),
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
        };
        let kept = |folder: &str| {
            let folder = home.components().chain(Path::new(folder).components());
            home.join(".claude/projects")
                .join(claude_project_name(&folder.collect::<PathBuf>()))
        };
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
        ] {
            let found = memory_projects(&[row(&folder, "one")], &facts, &spaces, Some(&home));
            assert_eq!(
                found["one"],
                BTreeSet::from([expected]),
                "{}",
                folder.display()
            );
        }
        // Noted in two projects: in both.
        let rows = [
            row(&repos.join("shop"), "one"),
            row(&kept("code/garden-app"), "one"),
        ];
        assert_eq!(
            memory_projects(&rows, &facts, &spaces, Some(&home))["one"],
            BTreeSet::from([named("Garden"), named("shop")])
        );
    }
}
