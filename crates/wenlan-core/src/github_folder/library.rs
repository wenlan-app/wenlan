// SPDX-License-Identifier: Apache-2.0
//! The person's library in a private GitHub repository of their own.
//!
//! The library already syncs through a folder ([`crate::shared_space`]). For
//! GitHub that folder is Wenlan's own copy of the repository, in the data
//! folder, and [`super::sync_folder`] keeps the two the same:
//!
//! ```text
//! <data>/github-library/<owner>/<name>/README.md   what this is, for the person
//! <data>/github-library/<owner>/<name>/Pages/      the pages, to read (one way)
//! <data>/github-library/<owner>/<name>/Sync data/  what the other computers read
//! ```
//!
//! The names are English because GitHub shows them, whatever language the
//! person uses Wenlan in.

use super::*;
use crate::shared_space::SPACE_FILE;

/// The folder in the data folder that holds the copies.
pub const DIR: &str = "github-library";
/// The name Wenlan suggests for the repository.
pub const REPOSITORY: &str = "wenlan";
/// What the library's computers read and write.
pub const SYNC_DATA: &str = "Sync data";
/// The pages as Markdown, for reading.
pub const PAGES: &str = "Pages";
/// Where [`PAGES`] keeps the pages with no Space.
pub const NO_SPACE: &str = "No Space";

const README: &str = "README.md";
const README_TEXT: &str = "# Wenlan library

Wenlan keeps this private repository the same as your library.

- `Pages` is for reading. Wenlan writes it again when a page changes, so edit your pages in Wenlan.
- `Sync data` is what your other computers read. Please leave it as it is.

What you delete in Wenlan stays in this repository's history until you delete the repository.
";

/// Where the copy of `owner/name` is, or `None` for no such name.
pub fn folder_for(root: &Path, repository: &str) -> Option<PathBuf> {
    let (owner, name) = repository.split_once('/')?;
    crate::github_sign_in::is_slug(repository).then(|| root.join(DIR).join(owner).join(name))
}

/// The repository a library's folder is the copy of, or `None` when the
/// person chose the folder.
pub fn repository_of(folder: &Path) -> Option<String> {
    let name = folder.file_name()?.to_str()?;
    let owner = folder.parent()?;
    let dir = owner.parent()?;
    (dir.file_name()? == DIR).then(|| Some(format!("{}/{name}", owner.file_name()?.to_str()?)))?
}

/// Whether the library put something into its copy that is not on its way to
/// GitHub yet. Also when Git cannot say.
pub fn has_something_to_send(folder: &Path) -> bool {
    let ask = [&["--no-optional-locks"][..], &super::CHANGED, &super::NOTES].concat();
    super::said(folder, &ask).is_none_or(|changes| !changes.is_empty())
}

/// Which copy of the repository a pass works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// The one that is here. One that is lost or in pieces is made anew, so
    /// what is missing from it is never taken for deleted.
    Here,
    /// A new one of what GitHub has now: the person asked, because the two
    /// have no common past any more.
    New,
}

/// Make this computer's copy of the repository or find it, then make the two
/// the same ([`super::sync_folder`]). Refused unless the repository is
/// private, and empty or already a Wenlan library.
pub async fn sync(
    root: &Path,
    repository: &str,
    may_delete: MayDelete,
    which: Which,
    sign_in: &Arc<GithubSignIn>,
) -> Pass {
    let url = format!("https://github.com/{repository}.git");
    ended(sync_from(root, repository, may_delete, which, sign_in, url).await)
}

pub(super) async fn sync_from(
    root: &Path,
    repository: &str,
    may_delete: MayDelete,
    which: Which,
    sign_in: &Arc<GithubSignIn>,
    url: String,
) -> Result<Done, End> {
    let folder = Folder {
        path: prepare_from(root, repository, which, sign_in, url.clone()).await?,
        holds: Holds::Library,
        repository: repository.to_owned(),
        may_delete,
    };
    sync_once(&folder, sign_in, url).await
}

/// Sends nothing.
pub(super) async fn prepare_from(
    root: &Path,
    repository: &str,
    which: Which,
    sign_in: &Arc<GithubSignIn>,
    url: String,
) -> Result<PathBuf, End> {
    let folder = folder_for(root, repository).ok_or(FolderSyncProblem::NotAllowed)?;
    if !git_is_here() {
        return Err(FolderSyncProblem::NoGit.into());
    }
    let whole = [".git".into(), Path::new(SYNC_DATA).join(SPACE_FILE)]
        .iter()
        .all(|part: &PathBuf| folder.join(part).exists());
    if whole && which == Which::Here {
        return Ok(folder);
    }
    let lease = sign_in.lease().await?;
    must_be_private(sign_in, &lease, repository).await?;
    let github = GitHub {
        url,
        token: lease.token().to_owned(),
    };
    let origin = format!("https://github.com/{repository}.git");
    let made = blocking(move || {
        make(&folder, &origin, &github)?;
        Ok(folder)
    })
    .await;
    drop(lease);
    made
}

/// Made beside its place and moved there whole, so one that was cut off is
/// never taken for a copy.
fn make(folder: &Path, origin: &str, github: &GitHub) -> Result<(), End> {
    let beside = folder.parent().unwrap_or(folder);
    std::fs::create_dir_all(beside)?;
    let temp = tempfile::Builder::new()
        .prefix(".making-")
        .tempdir_in(beside)?;
    let dir = temp.path();
    let git = |args: &[&str]| {
        let mut command = plain_git(dir);
        command.args(args);
        printed(command, args[0])
    };
    git(&["init", "--quiet"])?;
    git(&["remote", "add", "origin", origin])?;
    for (name, value) in [
        // The files are named by their content, so no line ending may change.
        ("core.autocrlf", "false"),
        // A link could lead what Wenlan writes out of the folder.
        ("core.symlinks", "false"),
        // What the person's own Git leaves out is not left out here.
        ("core.excludesFile", ""),
        ("core.attributesFile", ""),
        ("core.longpaths", "true"),
    ] {
        git(&["config", name, value])?;
    }
    let mut here = Here {
        dir: dir.to_path_buf(),
        git_dir: dir.join(".git"),
        holds: Holds::Library,
        branch: "refs/heads/main".into(),
        theirs: String::new(),
        sent: String::new(),
    };
    here.goes_only_to(github)?;
    let ask = |args: &[&str]| {
        over_network(here.git_to(github, args), "git ls-remote").map_err(End::Failed)
    };
    let heads = ask(&["ls-remote", "--symref", &github.url, "HEAD", "refs/heads/*"])?;
    if heads.is_empty() {
        // The same commit on every computer, so two that start at once still
        // have a common start.
        let nothing = fed(here.git(&["mktree"]), "mktree", "")?;
        let mut first = here.git(&["commit-tree", nothing.trim(), "-m", "Wenlan library"]);
        for who in ["GIT_AUTHOR", "GIT_COMMITTER"] {
            first
                .env(format!("{who}_NAME"), "Wenlan")
                .env(format!("{who}_EMAIL"), "wenlan@localhost")
                .env(format!("{who}_DATE"), "2026-01-01T00:00:00Z");
        }
        let first = printed(first, "commit-tree")?;
        git(&["update-ref", &here.branch, first.trim()])?;
    } else {
        let branch = heads
            .lines()
            .find_map(|line| line.strip_prefix("ref: ")?.strip_suffix("\tHEAD"))
            .ok_or(FolderSyncProblem::HoldsOtherFiles)?;
        here.branch = branch.to_owned();
        // Not yet the branch this folder is on: Git does not fetch into that.
        git(&["symbolic-ref", "HEAD", "refs/heads/wenlan-none"])?;
        let get = format!("+{branch}:{branch}");
        over_network(
            here.git_to(
                github,
                &["fetch", "--quiet", "--no-tags", &github.url, &get],
            ),
            "git fetch",
        )
        .map_err(End::Failed)?;
        let names = here.names_of(branch)?;
        let space_file = format!("{SYNC_DATA}/{SPACE_FILE}");
        if !names.contains(&space_file) && !names.iter().all(|name| is_made_by_github(name)) {
            return Err(FolderSyncProblem::HoldsOtherFiles.into());
        }
        if here.uses_filters(branch) {
            return Err(FolderSyncProblem::NotSupported.into());
        }
    }
    git(&["symbolic-ref", "HEAD", &here.branch])?;
    git(&["read-tree", "--reset", "-u", "HEAD"])?;
    let has_readme = here.names_of("HEAD")?.iter().any(|name| {
        let name = name.to_lowercase();
        name.starts_with("readme") && !name.contains('/')
    });
    if !has_readme {
        std::fs::write(dir.join(README), README_TEXT)?;
    }
    if folder.exists() {
        // Kept, once: it can hold what never reached GitHub.
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let before = beside.join(format!(".before-{name}"));
        if before.exists() {
            std::fs::remove_dir_all(&before)?;
        }
        std::fs::rename(folder, before)?;
    }
    std::fs::rename(temp.keep(), folder)?;
    Ok(())
}

/// What GitHub's page for a new repository can put in it.
fn is_made_by_github(name: &str) -> bool {
    let name = name.to_lowercase();
    !name.contains('/') && (name.starts_with("readme") || name.starts_with("license"))
}

#[cfg(test)]
#[path = "library_test.rs"]
mod library_test;
