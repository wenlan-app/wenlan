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
use crate::shared_space::{self, pictures, version, SPACE_FILE};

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

/// The copy a first time works on. A copy of a library this computer does not
/// belong to can hold what was never sent, so only what GitHub has now is
/// looked at then.
pub async fn which_at_first(settings_path: &Path, folder: &Path) -> Which {
    if crate::shared_space::knows_library(settings_path, folder).await {
        return Which::Here;
    }
    Which::New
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
    wanted: Wanted<'_>,
) -> Pass {
    let url = format!("https://github.com/{repository}.git");
    ended(sync_from(root, repository, may_delete, which, sign_in, url, wanted).await)
}

pub(super) async fn sync_from(
    root: &Path,
    repository: &str,
    may_delete: MayDelete,
    which: Which,
    sign_in: &Arc<GithubSignIn>,
    url: String,
    wanted: Wanted<'_>,
) -> Result<Done, End> {
    let folder = Folder {
        path: prepare_from(root, repository, which, sign_in, url.clone()).await?,
        holds: Holds::Library,
        repository: repository.to_owned(),
        may_delete,
    };
    let end = match sync_once(&folder, sign_in, url.clone(), wanted).await {
        Err(end) => end,
        done => return done,
    };
    let (path, end) = blocking(move || {
        let broken = is_broken(&folder.path, &end);
        Ok((broken.then_some(folder), end))
    })
    .await?;
    let Some(folder) = path else {
        return Err(end);
    };
    log::warn!("[github] the copy of {repository} is broken and is made anew: {end:?}");
    prepare_from(root, repository, Which::New, sign_in, url.clone()).await?;
    match sync_once(&folder, sign_in, url, wanted).await {
        // It was no damage after all. A failure is tried again less and less
        // often, so all of it is not brought here every minute.
        Err(End::Stopped(problem)) if only_in_pieces(&problem) => Err(End::Failed(format!(
            "the new copy is no better: {problem:?}"
        ))),
        ended => ended,
    }
}

/// A repository that holds no library yet first takes only the list that names
/// this computer. GitHub lets one of two computers that begin at the same
/// moment through, so nothing of the other one's is ever sent: it ends with
/// [`FolderSyncProblem::TakenBackOnGithub`] and its library is not on.
pub async fn begin(
    root: &Path,
    repository: &str,
    settings_path: &Path,
    member_name: &str,
    sign_in: &Arc<GithubSignIn>,
    wanted: Wanted<'_>,
) -> Pass {
    let url = format!("https://github.com/{repository}.git");
    ended(
        begin_from(
            root,
            repository,
            settings_path,
            member_name,
            sign_in,
            url,
            wanted,
        )
        .await,
    )
}

pub(super) async fn begin_from(
    root: &Path,
    repository: &str,
    settings_path: &Path,
    member_name: &str,
    sign_in: &Arc<GithubSignIn>,
    url: String,
    wanted: Wanted<'_>,
) -> Result<Done, End> {
    let folder = folder_for(root, repository).ok_or(FolderSyncProblem::NotAllowed)?;
    let list = folder.join(SYNC_DATA).join(SPACE_FILE);
    if list.exists() || !wanted() {
        return Ok(Done::default());
    }
    let library = shared_space::Scope::Library;
    let before = shared_space::share_settings_at(settings_path, &library)?;
    if before
        .as_ref()
        .is_some_and(|now| Path::new(&now.folder) != folder)
    {
        return Err(End::Later("the library syncs in another folder".into()));
    }
    let id = shared_space::begin_library(settings_path, &folder, member_name).await?;
    let send = || {
        let none = MayDelete::default();
        sync_from(
            root,
            repository,
            none,
            Which::Here,
            sign_in,
            url.clone(),
            wanted,
        )
    };
    let mut end = send().await;
    if matches!(end, Err(End::Later(_))) {
        // GitHub may have changed between the look and the sending.
        end = send().await;
    }
    if end.is_ok() {
        shared_space::join_as(settings_path, &library, &folder, member_name, Some(&id))?;
    } else {
        // Without its list the copy is made anew the next time.
        let _ = std::fs::remove_file(&list);
    }
    end
}

/// Nobody but Wenlan uses its copy, so what the person would have to settle
/// in a folder of their own is damage there.
fn only_in_pieces(problem: &FolderSyncProblem) -> bool {
    use FolderSyncProblem as Problem;
    matches!(
        problem,
        Problem::NotARepository
            | Problem::NothingSavedYet
            | Problem::PointsElsewhere
            | Problem::MergeOpen
            | Problem::NoBranch
            | Problem::StagedChanges
    )
}

const FSCK: [&str; 3] = ["fsck", "--no-dangling", "--no-progress"];

/// Whether the pass ended because Wenlan's own copy is in pieces, as after a
/// power cut.
fn is_broken(folder: &Path, end: &End) -> bool {
    match end {
        // An older commit that is damaged makes GitHub's newer ones look as if
        // they did not come after it. Only the commits decide that, so only
        // they are read.
        End::Stopped(FolderSyncProblem::TakenBackOnGithub) => {
            finds_damage(folder, &["rev-list", "--count", "--all"])
        }
        End::Stopped(problem) => only_in_pieces(problem),
        // GitHub did not answer, before anything here was read.
        End::Failed(said) if said.starts_with("git ls-remote") => false,
        // Git reads all it has here, which takes a moment.
        // Newer Git calls a lock beside a name damage. The lock goes by itself a
        // minute later, so it counts for nothing when all else is whole. Older
        // Git does not know the option, and minds no lock either.
        End::Failed(_) => {
            finds_damage(folder, &FSCK)
                && !(holds_lock(&folder.join(".git/refs"))
                    && said(folder, &[&FSCK[..], &["--no-references"]].concat()).is_some())
        }
        End::Later(_) | End::Busy(_) => false,
    }
}

/// Whether a file under `refs` is a lock.
fn holds_lock(refs: &Path) -> bool {
    std::fs::read_dir(refs)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => holds_lock(&entry.path()),
            _ => entry.path().extension().is_some_and(|it| it == "lock"),
        })
}

/// Whether Git ends this look with an error. A full disk is no damage, nor is
/// a look that was cut off itself.
fn finds_damage(folder: &Path, look: &[&str]) -> bool {
    plain_git_output(folder, look)
        .is_ok_and(|output| output.status.code().is_some_and(|code| code != 0))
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

impl Here {
    /// A power cut can leave a file of [`SYNC_DATA`] empty that was whole
    /// before. It is never sent: it gets what the last commit has, or goes,
    /// and the library writes it again.
    pub(super) fn mend(&self, changed: &BTreeSet<&str>, head: &str) -> Result<(), End> {
        for path in changed.iter().filter(|path| is_damaged(&self.dir, path)) {
            log::warn!("[github] {path} is damaged here and is not sent");
            let file = self.dir.join(path);
            let sent = self.run(&["ls-tree", "--name-only", head, "--", path])?;
            if sent.is_empty() {
                std::fs::remove_file(&file)?;
                continue;
            }
            // Without it, the pass ends here and the copy is made anew.
            let kept = self
                .git(&["cat-file", "blob", &format!("{head}:{path}")])
                .output()?;
            if !kept.status.success() {
                return Err(End::Failed(format!("git cat-file: {path} is damaged")));
            }
            let temp = self.git_dir.join("wenlan-file");
            std::fs::write(&temp, &kept.stdout)?;
            std::fs::rename(&temp, &file)?;
        }
        Ok(())
    }
}

/// Its pages, memories and the like. Pictures would hide how many of those go,
/// as none of them ever does.
pub(super) fn is_of_the_library(path: &str) -> bool {
    path.strip_prefix(SYNC_DATA)
        .and_then(|name| name.strip_prefix('/'))
        .is_some_and(|name| in_pictures(name).is_none())
}

/// The name of a picture, from its path in [`SYNC_DATA`].
fn in_pictures(name: &str) -> Option<&str> {
    name.strip_prefix(pictures::PICTURES_DIR)?.strip_prefix('/')
}

/// Whether this file is there and holds something else than its name says.
fn is_damaged(dir: &Path, path: &str) -> bool {
    let Some(name) = path
        .strip_prefix(SYNC_DATA)
        .and_then(|p| p.strip_prefix('/'))
    else {
        return false;
    };
    let Ok(holds) = std::fs::read(dir.join(path)) else {
        return false;
    };
    if name.ends_with(".json") {
        return serde_json::from_slice::<serde_json::Value>(&holds).is_err();
    }
    if let Some(picture) = in_pictures(name) {
        return pictures::is_damaged(picture, &holds);
    }
    // A version is named by the hash of what it holds.
    let file = name.rsplit('/').next().unwrap_or(name);
    version::version_sha(file).is_some_and(|sha| sha != version::sha256_hex(&holds))
}

/// What GitHub's page for a new repository can put in it.
fn is_made_by_github(name: &str) -> bool {
    let name = name.to_lowercase();
    !name.contains('/') && (name.starts_with("readme") || name.starts_with("license"))
}

#[cfg(test)]
#[path = "library_test.rs"]
mod library_test;
