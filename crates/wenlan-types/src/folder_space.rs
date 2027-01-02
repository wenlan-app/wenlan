// SPDX-License-Identifier: Apache-2.0
//! What a working folder says about the Space, before the registry is asked.
//!
//! The terminal, the plugin and the stdio MCP server walk the same chain
//! (`plugin/skills/README.md`, "Choosing the active space"): a
//! `~/.wenlan/spaces.toml` folder mapping first, then a Space named like the
//! git repository's folder. This module holds the folder half, so every door
//! reads it the same way; whether a name is a registered Space is the
//! caller's check. It also says whose repository a folder is in, for the Space
//! a repository gets at its first save (UX-CLI-5).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The Space names a folder points at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderSpaceHint {
    /// The Space of the longest `~/.wenlan/spaces.toml` prefix that holds the
    /// folder.
    pub mapped: Option<String>,
    /// The folder name of the git repository the folder is in. A linked
    /// worktree answers with its main repository's name.
    pub repository: Option<String>,
}

impl FolderSpaceHint {
    /// The Space this folder uses, given the registered Space names: the
    /// mapping when it names a registered Space, else the repository's name
    /// when a Space is called that.
    pub fn registered(&self, is_registered: impl Fn(&str) -> bool) -> Option<&str> {
        [self.mapped.as_deref(), self.repository.as_deref()]
            .into_iter()
            .flatten()
            .find(|name| is_registered(name))
    }
}

/// Read both hints for `cwd`. `home` expands `~` in mapping prefixes.
pub fn folder_space_hint(
    cwd: &Path,
    spaces_file: Option<&Path>,
    home: Option<&Path>,
) -> FolderSpaceHint {
    FolderSpaceHint {
        mapped: spaces_file.and_then(|file| mapped_space(cwd, file, home)),
        repository: repository_folder_name(cwd),
    }
}

/// The Space of the longest `[[mapping]]` prefix in `config` that holds
/// `cwd`. Equal-length prefixes go to the first one defined.
pub fn mapped_space(cwd: &Path, config: &Path, home: Option<&Path>) -> Option<String> {
    mappings(config, home)
        .into_iter()
        // `.rev()` makes `max_by_key` below (which returns the LAST maximum)
        // return the FIRST-defined mapping among equal-length prefix matches,
        // matching the documented tie-break (plugin/skills/README.md,
        // plugin/examples/spaces.toml) and resolve-space.sh's strict `>` check.
        .rev()
        .filter(|(expanded, _)| cwd.starts_with(expanded))
        .max_by_key(|(expanded, _)| expanded.as_os_str().len())
        .map(|(_, space)| space)
}

/// Every `[[mapping]]` of `config` as its folder (with `~` expanded against
/// `home`) and Space, in the order defined. A prefix that needs a `home` that
/// is not known is left out.
pub fn mappings(config: &Path, home: Option<&Path>) -> Vec<(PathBuf, String)> {
    let Ok(body) = std::fs::read_to_string(config) else {
        return Vec::new();
    };
    let mut mappings: Vec<(String, String)> = Vec::new();
    let mut prefix: Option<String> = None;
    let mut space: Option<String> = None;

    let mut finish = |prefix: &mut Option<String>, space: &mut Option<String>| {
        if let (Some(prefix), Some(space)) = (prefix.take(), space.take()) {
            mappings.push((prefix, space));
        }
    };
    for line in body.lines() {
        let line = line.trim();
        if line == "[[mapping]]" {
            finish(&mut prefix, &mut space);
        } else if let Some(value) = parse_toml_string(line, "prefix") {
            prefix = Some(value);
        } else if let Some(value) = parse_toml_string(line, "space") {
            space = Some(value);
        }
    }
    finish(&mut prefix, &mut space);

    mappings
        .into_iter()
        .filter_map(|(prefix, space)| {
            let expanded = if prefix == "~" {
                home.map(Path::to_path_buf)
            } else if let Some(suffix) = prefix.strip_prefix("~/") {
                home.map(|home| home.join(suffix))
            } else {
                Some(PathBuf::from(prefix))
            }?;
            Some((expanded, space))
        })
        .collect()
}

/// `body`, a `spaces.toml`, with the Space `from` named `to`; `None` when no
/// line names it. Every other line stays as the person wrote it. A name with
/// a quotation mark can't be read from this file, so `to` must have none.
pub fn with_renamed_space(body: &str, from: &str, to: &str) -> Option<String> {
    let named = to.replace('\\', r"\\");
    let mut renamed = false;
    let lines: Vec<String> = body
        .split_inclusive('\n')
        .map(|line| {
            if parse_toml_string(line.trim(), "space").as_deref() != Some(from) {
                return line.to_string();
            }
            let (Some(open), Some(close)) = (line.find('"'), line.rfind('"')) else {
                return line.to_string();
            };
            renamed = true;
            format!("{}{named}{}", &line[..=open], &line[close..])
        })
        .collect();
    renamed.then(|| lines.concat())
}

fn parse_toml_string(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.trim_start();
    let rest = rest.strip_prefix('=')?.trim();
    let value = rest.strip_prefix('"')?.strip_suffix('"')?.trim();
    // A Windows path in a TOML string: `C:\\Users` with each `\` doubled. One
    // written with single ones is read as it is.
    let doubled = !value.replace(r"\\", "").contains('\\');
    let value = if doubled {
        value.replace(r"\\", r"\")
    } else {
        value.to_string()
    };
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
#[test]
fn ux_space_6_folders_tied_to_a_renamed_space_follow_it() {
    let body = "# Mine, \"Trips\" too\r\n[[mapping]]\r\nprefix = \"~/Trips\"\r\n  space  = \"Trips\"\r\n\n[[mapping]]\nprefix = \"~/work\"\nspace = \"Work\"";
    assert_eq!(
        with_renamed_space(body, "Trips", r"Journeys\2027").unwrap(),
        body.replace("  space  = \"Trips\"", r#"  space  = "Journeys\\2027""#)
    );
    assert!(with_renamed_space(body, "Home", "House").is_none());
}

/// Run `git` in `cwd`, without a console window flashing on Windows.
fn git_output(cwd: &Path, args: &[&str]) -> Option<std::process::Output> {
    let mut command = Command::new("git");
    command
        .args(args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command.output().ok()
}

/// The folder name of the git repository `cwd` is in.
pub fn repository_folder_name(cwd: &Path) -> Option<String> {
    repository_folder(cwd)?
        .file_name()?
        .to_str()
        .map(ToOwned::to_owned)
}

/// The folder of the git repository `cwd` is in; a linked worktree answers
/// with its main repository's.
fn repository_folder(cwd: &Path) -> Option<PathBuf> {
    let common = git_output(
        cwd,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    if !common.status.success() {
        return None;
    }
    let common = PathBuf::from(String::from_utf8(common.stdout).ok()?.trim());
    if common.file_name().and_then(|name| name.to_str()) == Some(".git") {
        return common.parent().map(Path::to_path_buf);
    }

    let root = git_output(cwd, &["rev-parse", "--show-toplevel"])?;
    if !root.status.success() {
        return None;
    }
    Some(PathBuf::from(String::from_utf8(root.stdout).ok()?.trim()))
}

/// The repository a folder is in, as the request that makes its Space names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// The repository's folder name, and the name its Space gets.
    pub name: String,
    pub root: PathBuf,
    /// The address of `origin`, with no sign-in in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

/// The repository `cwd` is in, unless its folder is the home folder, one that
/// holds it, or temporary: nobody's project lives there. Runs `git`.
pub fn project(cwd: &Path, home: Option<&Path>) -> Option<Project> {
    let root = repository_folder(cwd)?;
    let folder = real(&root);
    if home.is_some_and(|home| real(home).starts_with(&folder))
        || folder.starts_with(real(&std::env::temp_dir()))
        // macOS keeps its own temporary folder elsewhere, and `TMPDIR` may too.
        || cfg!(unix)
            && ["/tmp", "/var/tmp"]
                .iter()
                .any(|shared| folder.starts_with(real(Path::new(shared))))
    {
        return None;
    }
    let remote = git_line(&root, &["config", "--get", "remote.origin.url"]);
    Some(Project {
        name: root.file_name()?.to_str()?.to_owned(),
        remote: remote.map(|url| crate::session_context::strip_url_credentials(&url)),
        root,
    })
}

fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Whether the repository `cwd` is in is the home folder or holds it. Runs `git`.
pub fn holds_home(cwd: &Path, home: Option<&Path>) -> bool {
    home.is_some_and(|home| {
        repository_folder(cwd).is_some_and(|root| real(home).starts_with(real(&root)))
    })
}

/// How many of the latest commits are looked through for the person's own.
const COMMITS_READ: &str = "5000";
/// How long GitHub may take to say whether the person can push.
const GITHUB_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

impl Project {
    /// Whether the repository is the person's: nobody else's is known (no
    /// `origin`), they committed to it, or GitHub lets them push. Runs `git`,
    /// and `gh` only when `git` leaves it open.
    pub fn is_yours(&self) -> bool {
        // The same override `wenlan repo` reads (`repo_wiki::find_gh`).
        let gh = std::env::var_os("WENLAN_GH_BIN").unwrap_or_else(|| "gh".into());
        self.remote.is_none() || self.has_your_commit() || self.github_lets_you_push(&gh)
    }

    fn has_your_commit(&self) -> bool {
        let Some(email) = git_line(&self.root, &["config", "user.email"]) else {
            return false;
        };
        git_output(&self.root, &["log", "-n", COMMITS_READ, "--format=%ae"])
            .filter(|output| output.status.success())
            .is_some_and(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .any(|author| author.eq_ignore_ascii_case(&email))
            })
    }

    fn github_lets_you_push(&self, gh: &std::ffi::OsStr) -> bool {
        let deadline = std::time::Instant::now() + GITHUB_BUDGET;
        crate::session_context::run_until(
            Command::new(gh)
                .args(["repo", "view", "--json", "viewerPermission"])
                .args(["--jq", ".viewerPermission"])
                .current_dir(&self.root)
                .env("GH_PROMPT_DISABLED", "1"),
            deadline,
        )
        .is_some_and(|permission| matches!(permission.as_str(), "ADMIN" | "MAINTAIN" | "WRITE"))
    }
}

/// The one line `git` answers with, or `None` when it fails or says nothing.
fn git_line(cwd: &Path, args: &[&str]) -> Option<String> {
    let output = git_output(cwd, args)?;
    let line = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(mapped: Option<&str>, repository: Option<&str>) -> FolderSpaceHint {
        FolderSpaceHint {
            mapped: mapped.map(str::to_string),
            repository: repository.map(str::to_string),
        }
    }

    fn repository(parent: &Path, name: &str, origin: Option<&str>) -> PathBuf {
        let root = parent.join(name);
        std::fs::create_dir_all(&root).unwrap();
        for args in [
            ["init", "--quiet"].as_slice(),
            &["config", "user.email", "me@example.com"],
            &["config", "user.name", "Me"],
            &["config", "commit.gpgsign", "false"],
        ] {
            assert!(git_output(&root, args).unwrap().status.success());
        }
        if let Some(origin) = origin {
            git_output(&root, &["remote", "add", "origin", origin]).unwrap();
        }
        root
    }

    fn commit_as(root: &Path, email: &str) {
        let author = format!("Someone <{email}>");
        let args = ["commit", "--allow-empty", "-qm", "x", "--author", &author];
        assert!(git_output(root, &args).unwrap().status.success());
    }

    #[test]
    fn ux_cli_5_whose_repository_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        let at = |root: PathBuf| Project {
            name: "app".into(),
            remote: git_line(&root, &["config", "--get", "remote.origin.url"]),
            root,
        };
        // Not on GitHub, so `gh` has nothing to say about it.
        let origin = Some("https://git.example.invalid/them/app.git");
        assert!(at(repository(tmp.path(), "local", None)).is_yours());

        let cloned = repository(tmp.path(), "cloned", origin);
        commit_as(&cloned, "them@example.com");
        assert!(!at(cloned.clone()).is_yours());
        commit_as(&cloned, "Me@example.com");
        assert!(at(cloned).is_yours());
    }

    #[cfg(unix)]
    #[test]
    fn ux_cli_5_a_repository_github_lets_you_push_to_is_yours() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = repository(tmp.path(), "team", Some("https://github.com/team/app.git"));
        let project = Project {
            name: "team".into(),
            root,
            remote: None,
        };
        let gh = tmp.path().join("gh");
        for (says, yours) in [("WRITE", true), ("READ", false)] {
            std::fs::write(&gh, format!("#!/bin/sh\necho {says}\n")).unwrap();
            std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(
                project.github_lets_you_push(gh.as_os_str()),
                yours,
                "{says}"
            );
        }
    }

    #[test]
    fn a_temporary_or_home_folder_is_no_project() {
        let tmp = tempfile::tempdir().unwrap();
        let root = repository(tmp.path(), "app", None);
        assert_eq!(project(&root, None), None, "temporary");

        // Outside the temporary folder: this checkout, or none at all when
        // the sources were unpacked without git.
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        if let Some(found) = project(here, None) {
            assert!(here.starts_with(&found.root) || found.root.is_dir());
            assert_eq!(project(here, Some(&found.root)), None, "home");
            // A folder that is there: Windows writes the path of one that
            // isn't another way.
            assert_eq!(project(here, Some(&found.root.join(".git"))), None, "above");
        }
    }

    #[test]
    fn a_registered_mapping_wins_over_the_repository_name() {
        let both = hint(Some("mapped"), Some("repo"));
        assert_eq!(both.registered(|_| true), Some("mapped"));
        assert_eq!(both.registered(|name| name == "repo"), Some("repo"));
        assert_eq!(both.registered(|_| false), None);
    }

    #[test]
    fn a_folder_outside_any_repository_and_mapping_names_no_space() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("spaces.toml");
        std::fs::write(
            &config,
            "[[mapping]]\nprefix = \"/nowhere/else\"\nspace = \"x\"\n",
        )
        .unwrap();
        assert_eq!(mapped_space(tmp.path(), &config, None), None);
    }

    #[test]
    fn a_windows_folder_written_as_a_toml_string_is_read_as_one() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("spaces.toml");
        for (written, folder) in [
            (r"C:\\Users\\ana", r"C:\Users\ana"),
            (r"C:\Users\ana", r"C:\Users\ana"),
            (r"\\nas\ana", r"\\nas\ana"),
        ] {
            let text = format!("[[mapping]]\nprefix = \"{written}\"\nspace = \"x\"\n");
            std::fs::write(&config, text).unwrap();
            let found = mappings(&config, None);
            assert_eq!(found, [(PathBuf::from(folder), "x".to_string())]);
        }
    }

    #[test]
    fn a_tilde_prefix_is_read_against_the_home_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work/app");
        std::fs::create_dir_all(&work).unwrap();
        let config = tmp.path().join("spaces.toml");
        std::fs::write(
            &config,
            "[[mapping]]\nprefix = \"~/work\"\nspace = \"job\"\n",
        )
        .unwrap();
        assert_eq!(
            mapped_space(&work, &config, Some(tmp.path())).as_deref(),
            Some("job")
        );
        assert_eq!(mapped_space(&work, &config, None), None);
    }
}
