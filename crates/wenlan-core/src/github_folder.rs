// SPDX-License-Identifier: Apache-2.0
//! Keeps a connected notes folder the same as its private GitHub repository.
//!
//! The folder is the person's own Git repository. One pass takes in what
//! changed on GitHub, sends what changed here, and stops without touching
//! anything when it is not sure. It never forces a push, never leaves an
//! open merge, and never writes conflict marks into a note.
//!
//! ```text
//! folder ──(commit made beside it)──► ours ─┐
//!                                           ├─► result ──► GitHub ──► folder
//! GitHub ──(fetch)──────────────────► theirs┘
//! ```
//!
//! - **Beside the folder.** The commit and the merge are made in an index of
//!   Wenlan's own, so the person's index and files stay as they are until the
//!   result is on GitHub. A refused push therefore leaves nothing behind.
//! - **Only forward.** Files change only from `ours` to `result`, and Git
//!   refuses that when the person changed one of them meanwhile.
//! - **Only there.** GitHub is asked, signed in, whether the repository is
//!   private at the start and again right before sending. Git gets that
//!   repository's `https` address itself, never a remote's name, which the
//!   folder's settings could point elsewhere.
//! - **Changed on both sides.** GitHub's version keeps the name, and the one
//!   from here goes beside it as a second file.
//! - **What is sent:** notes and attachments. Not names that start with a dot
//!   (`.obsidian` can hold a plugin's keys), and not what the folder's ignore
//!   list names. Commits the person made are sent as they are.
//! - **A crash.** What is being sent is remembered in [`SENT`], and a move of
//!   the folder in [`MARK`]; the next pass picks both up.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use wenlan_types::github_folder::{FolderSyncProblem, MayDelete};

use crate::github_sign_in::{GithubError, GithubSignIn, Lease, RepositoryAccess};
use crate::repo_wiki;
use crate::shared_space::{SpaceFile, SPACE_FILE};

pub mod library;

/// What a fetch brought, before it is looked at.
const FETCHED: &str = "refs/wenlan/fetched";
/// The folder's state that is being sent, until the folder is moved to it.
const SENT: &str = "refs/wenlan/sent";
/// The commit made of the folder last, so a pass that stops each time does
/// not leave another one each time.
const MADE: &str = "refs/wenlan/made";
/// In the folder's `.git`, while the folder moves: `ours result`. Nothing was
/// staged in the person's index then, so it can be made again from the last
/// commit.
const MARK: &str = "wenlan-moving";
/// What Wenlan writes into the lock of the person's index while it holds it,
/// so a lock left by a crash is known to be its own.
const LOCKED: &str = "wenlan";
/// Wenlan's own index, beside the person's. It stays between passes, so
/// unchanged files are not read again.
const INDEX: &str = "wenlan-index";
/// The commit [`INDEX`] started from.
const INDEX_FROM: &str = "wenlan-index-from";
/// The index a merge is worked out in.
const MERGE_INDEX: &str = "wenlan-merge-index";
/// No Git command holds a lock this long in a copy only Wenlan uses, or in
/// Wenlan's own names: an older one is left from a power cut.
const LEFT_LOCK: Duration = Duration::from_secs(60);
/// A file changed more recently than this may still be being written.
const SETTLE: Duration = Duration::from_secs(10);
/// The largest file GitHub takes.
const LARGEST_FILE: u64 = 100 * 1024 * 1024;
/// How long one transfer may take in all, and how long it may stand still.
const TRANSFER_LIMIT: Duration = Duration::from_secs(30 * 60);
const STANDSTILL_SECS: u32 = 60;
/// More files than this gone in one pass, and this share of them, deletes
/// nothing until the person says so. Like the linked vault's own limit.
const MANY_GONE: usize = 20;
const MANY_GONE_SHARE: f64 = 0.25;
/// The most names a problem lists.
const NAMES: usize = 20;
/// Holds the token for Git, so it is in no command line and no file.
const TOKEN_ENV: &str = "WENLAN_GITHUB_TOKEN";

/// Whose files a folder holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    /// The person's notes: no version of one is ever dropped.
    Notes,
    /// The library as Wenlan writes it, in a folder of Wenlan's own
    /// ([`library`]). Each version of a page is a file of its
    /// own that never changes, and the few other files are made again from
    /// the library. So where both sides changed one, GitHub's stays.
    Library,
}

/// A connected folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    pub holds: Holds,
    /// `owner/name` on GitHub, as it was when the person connected it.
    pub repository: String,
    /// What the person said may go although it is many.
    pub may_delete: MayDelete,
}

/// Whether the person still wants it. Asked right before anything is sent:
/// getting there can take minutes, and nothing leaves after a stop.
pub type Wanted<'a> = &'a (dyn Fn() -> bool + Send + Sync);

/// What one pass did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pass {
    /// Both sides are the same now.
    Same {
        sent: usize,
        received: usize,
        /// The second versions of files both sides had changed, now or
        /// before, on this computer or another, while the first is there too:
        /// at most [`NAMES`].
        kept: Vec<String>,
    },
    /// Not now, and nothing is wrong: offline, or a note is being written.
    Later(String),
    /// This file was changed just now, so someone may still be writing it.
    Busy(String),
    /// Git failed here. It may pass; if it does not, the person should know.
    Failed(String),
    /// Only the person can settle it. Nothing changed on either side.
    Stopped(FolderSyncProblem),
}

/// Why a pass ended early.
#[derive(Debug)]
enum End {
    Later(String),
    Failed(String),
    /// This file was changed just now.
    Busy(String),
    Stopped(FolderSyncProblem),
}

impl From<FolderSyncProblem> for End {
    fn from(problem: FolderSyncProblem) -> Self {
        End::Stopped(problem)
    }
}

impl From<crate::error::WenlanError> for End {
    fn from(error: crate::error::WenlanError) -> Self {
        End::Failed(error.to_string())
    }
}

impl From<std::io::Error> for End {
    fn from(error: std::io::Error) -> Self {
        End::Failed(error.to_string())
    }
}

impl From<GithubError> for End {
    fn from(error: GithubError) -> Self {
        match error {
            GithubError::SignedOut | GithubError::SignInAgain => {
                FolderSyncProblem::SignInAgain.into()
            }
            other => End::Later(other.to_string()),
        }
    }
}

/// The ids of the libraries this `space.json` is the list of, none when it
/// is no whole list.
fn ids_of(list: impl AsRef<[u8]>) -> BTreeSet<String> {
    let list = serde_json::from_slice::<SpaceFile>(list.as_ref());
    let (members, brought_in) = list.map_or_else(
        |_| Default::default(),
        |list| (list.members, list.brought_in),
    );
    let members = members.into_iter().map(|member| member.id);
    members.chain(brought_in).collect()
}

/// Make the folder and its repository the same. One pass at a time for a
/// folder; it can take minutes on a slow line.
pub async fn sync_folder(folder: &Folder, sign_in: &Arc<GithubSignIn>, wanted: Wanted<'_>) -> Pass {
    let url = format!("https://github.com/{}.git", folder.repository);
    ended(sync_once(folder, sign_in, url, wanted).await)
}

fn ended(result: Result<Done, End>) -> Pass {
    match result {
        Ok(done) => Pass::Same {
            sent: done.sent,
            received: done.received,
            kept: done.kept,
        },
        Err(End::Later(why)) => Pass::Later(why),
        Err(End::Failed(why)) => Pass::Failed(why),
        Err(End::Busy(file)) => Pass::Busy(file),
        Err(End::Stopped(problem)) => Pass::Stopped(problem),
    }
}

async fn sync_once(
    folder: &Folder,
    sign_in: &Arc<GithubSignIn>,
    url: String,
    wanted: Wanted<'_>,
) -> Result<Done, End> {
    let given = folder.clone();
    let here = blocking(move || Here::look(&given)).await?;
    let lease = sign_in.lease().await?;
    must_be_private(sign_in, &lease, &folder.repository).await?;
    let github = GitHub {
        url,
        token: lease.token().to_owned(),
    };
    let may_delete = folder.may_delete;
    let (here, github, plan) = blocking(move || {
        let plan = here.plan(&github, may_delete)?;
        Ok((here, github, plan))
    })
    .await?;
    if plan.must_send() {
        must_be_private(sign_in, &lease, &folder.repository).await?;
        if !wanted() {
            return Err(End::Later("it was stopped".into()));
        }
    }
    let done = blocking(move || here.carry_out(&github, plan)).await;
    drop(lease);
    done
}

async fn must_be_private(
    sign_in: &GithubSignIn,
    lease: &Lease,
    repository: &str,
) -> Result<(), End> {
    Err(match sign_in.repository(lease, repository).await? {
        RepositoryAccess::Private => return Ok(()),
        RepositoryAccess::NotPrivate => FolderSyncProblem::NotPrivate,
        RepositoryAccess::NotAllowed => FolderSyncProblem::NotAllowed,
        RepositoryAccess::Moved => FolderSyncProblem::Moved,
    }
    .into())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, End> + Send + 'static,
) -> Result<T, End> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err(End::Later("the pass stopped".into())))
}

/// Where Git reaches the repository, and with what.
struct GitHub {
    url: String,
    token: String,
}

/// What a pass is going to do.
struct Plan {
    /// The branch's last commit.
    head: String,
    /// `head`, or a commit of what changed in the folder since.
    ours: String,
    /// What GitHub has, or nothing for a branch it does not have yet.
    theirs: Option<String>,
    /// What both sides will have.
    result: String,
    done: Done,
}

/// What a pass did.
#[derive(Default)]
struct Done {
    sent: usize,
    received: usize,
    kept: Vec<String>,
}

impl Plan {
    fn must_send(&self) -> bool {
        self.theirs.as_deref() != Some(self.result.as_str())
    }
}

/// One file in a difference.
struct Change {
    status: char,
    /// The mode and the content it has after the change.
    mode: String,
    content: String,
    path: String,
    /// The name it had before, when only that changed.
    old_path: Option<String>,
}

/// A file both sides changed since they were last the same: the mode and the
/// content it has here and on GitHub, `None` where it was deleted.
struct Both<'a> {
    path: &'a str,
    ours: Option<(&'a str, &'a str)>,
    theirs: Option<(&'a str, &'a str)>,
}

impl<'a> Both<'a> {
    /// From `git ls-files -u -z`: `mode content stage\tpath`, where stage 2 is
    /// from here and 3 from GitHub, sorted by path.
    fn changed(open: &'a str) -> Vec<Self> {
        let mut all: Vec<Self> = Vec::new();
        for line in open.split('\0') {
            let Some((version, path)) = line.split_once('\t') else {
                continue;
            };
            if all.last().is_none_or(|last| last.path != path) {
                all.push(Self {
                    path,
                    ours: None,
                    theirs: None,
                });
            }
            let mut fields = version.split(' ');
            let (Some(mode), Some(content), Some(stage), Some(last)) =
                (fields.next(), fields.next(), fields.next(), all.last_mut())
            else {
                continue;
            };
            match stage {
                "2" => last.ours = Some((mode, content)),
                "3" => last.theirs = Some((mode, content)),
                _ => {}
            }
        }
        all
    }
}

/// In the name of every second version.
const OTHER_VERSION: &str = " (other version, ";
/// No disk takes a longer file name, in bytes.
const LONGEST_NAME: usize = 255;
/// Nor Windows a longer path, unless each program asks for it.
const LONGEST_WINDOWS_PATH: usize = 259;

/// `trips/plan (other version, 2026-12-27).md`, its name in at most `longest`
/// bytes. `None` when that leaves nothing of `plan`.
fn second_name(path: &str, today: &str, number: usize, longest: usize) -> Option<String> {
    let (folder, name) = path.rsplit_once('/').map_or(("", path), |(folder, name)| {
        (&path[..folder.len() + 1], name)
    });
    let (stem, ending) = name
        .rfind('.')
        .filter(|at| *at > 0)
        .map_or((name, ""), |at| name.split_at(at));
    let number = match number {
        1 => String::new(),
        number => format!(" {number}"),
    };
    let after = format!("{OTHER_VERSION}{today}{number}){ending}");
    let mut end = stem.len().min(longest.checked_sub(after.len())?);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = stem[..end].trim_end();
    (!stem.is_empty()).then(|| format!("{folder}{stem}{after}"))
}

/// Whether this is a second version and the first is still there too. Once
/// either is gone, the person has chosen.
fn is_beside_the_first(name: &str, all: &[String]) -> bool {
    let Some((stem, rest)) = name.rsplit_once(OTHER_VERSION) else {
        return false;
    };
    let Some((_, ending)) = rest.split_once(')') else {
        return false;
    };
    let first = format!("{stem}{ending}");
    // The stem of a long name was cut, so the first is only known by its start.
    let long = stem.len() > 100;
    all.iter().any(|other| {
        *other == first
            || (long
                && other != name
                && other.starts_with(stem)
                && other.ends_with(ending)
                && !other.contains(OTHER_VERSION))
    })
}

/// The files that have the name of a folder another file is in.
fn also_folders<'a>(files: &BTreeSet<&'a str>) -> Vec<&'a str> {
    let folders = files.iter().flat_map(|file| {
        file.match_indices('/')
            .map(|(at, _)| &file[..at])
            .collect::<Vec<_>>()
    });
    let both: BTreeSet<&str> = folders
        .filter_map(|name| files.get(name).copied())
        .collect();
    both.into_iter().collect()
}

/// The person's folder, found fit to sync.
struct Here {
    dir: PathBuf,
    holds: Holds,
    git_dir: PathBuf,
    /// `refs/heads/main`, here and on GitHub.
    branch: String,
    /// Under these names Git keeps, for this repository and branch, what
    /// GitHub had at the last look and what is being sent.
    theirs: String,
    sent: String,
}

/// The lock of the person's index, as Git takes it. While it is held, no
/// other Git command changes the index or the branch it is on.
struct IndexLock(PathBuf);

impl IndexLock {
    fn take(git_dir: &Path) -> Result<Self, End> {
        use std::io::Write as _;
        let path = git_dir.join("index.lock");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| End::Later("another Git command is running".into()))?;
        let lock = Self(path);
        file.write_all(LOCKED.as_bytes())?;
        // After a power cut, an empty lock would be anyone's.
        file.sync_all()?;
        Ok(lock)
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Here {
    /// Look at the folder, without the network and without a change.
    fn look(folder: &Folder) -> Result<Self, End> {
        if !git_is_here() {
            return Err(FolderSyncProblem::NoGit.into());
        }
        // Git does not take the `\\?\` paths Windows gives.
        let plain = |path: &Path| {
            let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            PathBuf::from(crate::folder_check::plain_path(
                path.to_string_lossy().into_owned(),
            ))
        };
        let dir = plain(&folder.path);
        let ask = |args: &[&str]| said(&dir, args);
        // Its own repository, not a folder inside another one: only the
        // notes are the person's to send from here.
        match ask(&["rev-parse", "--show-toplevel"]) {
            Some(top) if plain(Path::new(&top)) == dir => {}
            _ => return Err(FolderSyncProblem::NotARepository.into()),
        }
        let git_dir = ask(&["rev-parse", "--absolute-git-dir"])
            .map(|path| plain(Path::new(&path)))
            .ok_or(FolderSyncProblem::NotARepository)?;
        // In Wenlan's own copy the person's Git settings say nothing about it.
        let own = folder.holds == Holds::Library;
        let origin = if own {
            ask(&["config", "--local", "remote.origin.url"])
        } else {
            repo_wiki::origin_url(&dir)
        };
        let origin = origin.and_then(|url| repo_wiki::github_slug(&url));
        if !origin.is_some_and(|slug| slug.eq_ignore_ascii_case(&folder.repository)) {
            return Err(FolderSyncProblem::PointsElsewhere.into());
        }
        clear_away(&git_dir.join("refs/wenlan"));
        if own {
            clear_away(&git_dir.join("refs"));
            for name in ["index.lock", "HEAD.lock", "packed-refs.lock", "config.lock"] {
                remove_left_lock(&git_dir.join(name));
            }
        }
        let lock = git_dir.join("index.lock");
        if std::fs::read_to_string(&lock).is_ok_and(|text| text == LOCKED) {
            std::fs::remove_file(&lock)?;
        }
        if lock.exists() {
            return Err(End::Failed("another Git command is running".into()));
        }
        for index in [INDEX, MERGE_INDEX] {
            // Nothing else uses these, so a lock on one is a crash's.
            let _ = std::fs::remove_file(git_dir.join(format!("{index}.lock")));
        }
        if obsidian_git_is_on(&dir) {
            return Err(FolderSyncProblem::ObsidianGit.into());
        }
        let branch = ask(&["symbolic-ref", "-q", "HEAD"]).ok_or(FolderSyncProblem::NoBranch)?;
        let name = branch
            .strip_prefix("refs/heads/")
            .ok_or(FolderSyncProblem::NoBranch)?
            .to_owned();
        if ask(&["rev-parse", "-q", "--verify", "HEAD^{commit}"]).is_none() {
            return Err(FolderSyncProblem::NothingSavedYet.into());
        }
        // `main` here and `master` there, or a draft that belongs to `main`.
        if !own
            && ask(&["config", &format!("branch.{name}.merge")])
                .is_some_and(|merge| merge != branch)
        {
            return Err(FolderSyncProblem::OtherBranch.into());
        }
        // A hash, because not every name of a repository or a branch can be
        // part of these.
        use sha2::{Digest as _, Sha256};
        let key = format!("{} {branch}", folder.repository.to_lowercase());
        let id = &hex::encode(Sha256::digest(key))[..16];
        let here = Self {
            dir,
            holds: folder.holds,
            git_dir,
            theirs: format!("refs/wenlan/github/{id}"),
            sent: format!("{SENT}/{id}"),
            branch,
        };
        here.nothing_open()?;
        here.only_plain_git()?;
        // Needs no network, so it does not wait for it.
        here.finish_move()?;
        Ok(here)
    }

    /// The person is in the middle of something in Git.
    fn nothing_open(&self) -> Result<(), End> {
        const OPEN: [&str; 6] = [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "BISECT_LOG",
            "rebase-merge",
            "rebase-apply",
        ];
        if OPEN.iter().any(|name| self.git_dir.join(name).exists()) {
            return Err(FolderSyncProblem::MergeOpen.into());
        }
        Ok(())
    }

    fn nothing_staged(&self) -> Result<(), End> {
        let staged = plain_git_output(
            &self.dir,
            &["diff-index", "--cached", "--quiet", "HEAD", "--"],
        )?;
        if staged.status.success() {
            return Ok(());
        }
        Err(FolderSyncProblem::StagedChanges.into())
    }

    /// The folder is still on the branch and the commit it was on, with no Git
    /// command of the person's under way. Files are only read as changes of
    /// that commit when this holds after reading them.
    fn still_at(&self, head: &str) -> Result<(), End> {
        self.nothing_open()?;
        // Before the branch: Git moves the index first and the branch then.
        let staged = self.nothing_staged();
        if !self.on_the_branch() || self.head()? != head {
            return Err(End::Later("the folder moved to another commit".into()));
        }
        staged
    }

    fn on_the_branch(&self) -> bool {
        let branch = said(&self.dir, &["symbolic-ref", "-q", "HEAD"]);
        branch.as_deref() == Some(&self.branch)
    }

    /// Git LFS and the like need programs and hooks this does not run, and a
    /// repository inside the folder would be sent as an empty link.
    fn only_plain_git(&self) -> Result<(), End> {
        let sparse = said(&self.dir, &["config", "--bool", "core.sparseCheckout"]);
        // `S` and small letters are files the person told Git not to look at.
        let set_aside = said(&self.dir, &["ls-files", "-v"]).is_some_and(|all| {
            all.lines()
                .any(|line| line.starts_with(|c: char| c == 'S' || c.is_ascii_lowercase()))
        });
        if sparse.as_deref() == Some("true")
            || set_aside
            || self.uses_filters("HEAD")
            || self.uses_filters(&self.theirs)
            || self.dir.join(".gitmodules").exists()
        {
            return Err(FolderSyncProblem::NotSupported.into());
        }
        Ok(())
    }

    fn uses_filters(&self, commit: &str) -> bool {
        said(
            &self.dir,
            &[
                "grep",
                "-I",
                "-l",
                "-e",
                "filter=",
                commit,
                "--",
                ":(glob)**/.gitattributes",
            ],
        )
        .is_some()
    }

    /// Git in the folder, with Wenlan's own index and none of the folder's
    /// hooks.
    fn git(&self, args: &[&str]) -> Command {
        self.git_with(INDEX, args)
    }

    fn git_with(&self, index: &str, args: &[&str]) -> Command {
        let mut command = plain_git(&self.dir);
        command
            .env("GIT_INDEX_FILE", self.git_dir.join(index))
            .args(args);
        command
    }

    /// Git with the network: this address and this token, and nothing the
    /// person's Git settings say about either.
    fn git_to(&self, github: &GitHub, args: &[&str]) -> Command {
        let mut command = plain_git(&self.dir);
        let url = &github.url;
        for setting in [
            // The longest match wins, so no shorter rule sends it elsewhere.
            format!("url.{url}.insteadOf={url}"),
            format!("url.{url}.pushInsteadOf={url}"),
            "http.followRedirects=false".into(),
            "http.lowSpeedLimit=1000".into(),
            format!("http.lowSpeedTime={STANDSTILL_SECS}"),
            // An empty helper drops the ones set before it.
            "credential.helper=".into(),
            format!(
                "credential.helper=!f() {{ test \"$1\" = get && \
                 printf 'username=x-access-token\\npassword=%s\\n' \"${TOKEN_ENV}\"; }}; f"
            ),
        ] {
            command.arg("-c").arg(setting);
        }
        command.env(TOKEN_ENV, &github.token).args(args);
        command
    }

    fn run(&self, args: &[&str]) -> Result<String, End> {
        printed(self.git(args), args[0])
    }

    fn commit_of(&self, name: &str) -> Option<String> {
        said(
            &self.dir,
            &["rev-parse", "-q", "--verify", &format!("{name}^{{commit}}")],
        )
    }

    fn is_ancestor(&self, old: &str, new: &str) -> bool {
        said(&self.dir, &["merge-base", "--is-ancestor", old, new]).is_some()
    }

    fn head(&self) -> Result<String, End> {
        self.commit_of(&self.branch)
            .ok_or_else(|| FolderSyncProblem::NothingSavedYet.into())
    }

    /// Fetch, commit what changed here beside the folder, and merge. Nothing
    /// of the person's has changed when this returns, except the bookkeeping
    /// of a pass that was cut off.
    fn plan(&self, github: &GitHub, may_delete: MayDelete) -> Result<Plan, End> {
        self.goes_only_to(github)?;
        let theirs = self.fetch(github)?;
        if let (Holds::Notes, Some(theirs)) = (self.holds, &theirs) {
            let library = format!("{}/{}", library::SYNC_DATA, SPACE_FILE);
            if self.names_of(theirs)?.contains(&library) {
                return Err(FolderSyncProblem::HoldsLibrary.into());
            }
        }
        if let (Holds::Library, Some(theirs)) = (self.holds, &theirs) {
            let (mut here, there) = (self.library_at("HEAD"), self.library_at(theirs));
            // What is written here and not in a commit yet counts too: two
            // computers may have started in one empty repository.
            let list = self.dir.join(library::SYNC_DATA).join(SPACE_FILE);
            here.extend(std::fs::read(list).ok().map(ids_of).unwrap_or_default());
            if !here.is_empty() && !there.is_empty() && here.is_disjoint(&there) {
                // Another library took its place. Nothing of this one goes
                // there.
                return Err(FolderSyncProblem::TakenBackOnGithub.into());
            }
        }
        self.pick_up(theirs.as_deref())?;
        self.only_plain_git()?;
        self.nothing_staged()?;
        let head = self.head()?;
        // Before anything is read: with two such names the disk holds one
        // file, which would be taken for both.
        self.names_fit(&head)?;
        let tracked = self.notes_in(&head)?;
        let gone = |changes: &[Change]| {
            let gone = |c: &&Change| c.status == 'D' && self.counts(&c.path);
            changes.iter().filter(gone).count()
        };
        let too_many = |gone: usize, agreed: usize| {
            gone > agreed
                && ((gone > MANY_GONE && gone as f64 >= tracked as f64 * MANY_GONE_SHARE)
                    || (gone > 1 && gone >= tracked))
        };

        let changed = self.take_in(&head)?;
        // Another branch checked out while GitHub was asked: its files are no
        // edits of this one, and those it lacks are not deleted.
        if self.git_dir.join("index.lock").exists() {
            return Err(End::Later("another Git command is running".into()));
        }
        self.still_at(&head)?;
        if too_many(gone(&changed), may_delete.on_github) {
            return Err(FolderSyncProblem::ManyGone {
                count: gone(&changed),
                on_github: false,
            }
            .into());
        }
        let ours = if changed.is_empty() {
            head.clone()
        } else {
            let tree = self.run(&["write-tree"])?;
            self.commit_once(tree.trim(), &head)?
        };

        let result = match &theirs {
            None => ours.clone(),
            Some(theirs) => self.merge(&ours, theirs)?,
        };
        let received = self.between(&ours, &result)?;
        if too_many(gone(&received), may_delete.in_folder) {
            return Err(FolderSyncProblem::ManyGone {
                count: gone(&received),
                on_github: true,
            }
            .into());
        }
        self.nothing_in_the_way(&received, &result)?;
        let all = self.names_of(&result)?;
        let sent = match &theirs {
            None => all.len(),
            Some(theirs) => self.between(theirs, &result)?.len(),
        };
        Ok(Plan {
            head,
            ours,
            theirs,
            result,
            done: Done {
                sent,
                received: received.len(),
                kept: match self.holds {
                    Holds::Library => Vec::new(),
                    Holds::Notes => names(
                        all.iter()
                            .map(String::as_str)
                            .filter(|name| is_beside_the_first(name, &all)),
                    ),
                },
            },
        })
    }

    /// Git rewrites addresses by the longest rule that fits. [`Here::git_to`]
    /// gives one for the whole address; one of the person's as long as that
    /// could win.
    fn goes_only_to(&self, github: &GitHub) -> Result<(), End> {
        let rules = said(
            &self.dir,
            &[
                "config",
                "-z",
                "--get-regexp",
                r"^url\..*\.(push)?insteadof$",
            ],
        )
        .unwrap_or_default();
        // `key\nvalue`, each ended by a zero.
        if rules.split('\0').any(|rule| {
            rule.split_once('\n')
                .is_some_and(|(_, of)| of == github.url)
        }) {
            return Err(FolderSyncProblem::NotSupported.into());
        }
        Ok(())
    }

    /// What GitHub has on the branch, brought here under a name of Wenlan's.
    fn fetch(&self, github: &GitHub) -> Result<Option<String>, End> {
        let listed = over_network(
            self.git_to(github, &["ls-remote", "--heads", &github.url, &self.branch]),
            "git ls-remote",
        )
        .map_err(End::Failed)?;
        let before = self.commit_of(&self.theirs);
        // The person's own Git can have seen more: before the first look, or
        // while Wenlan was stopped.
        let origin = match self.holds {
            Holds::Notes => self.commit_of(&self.origin()),
            // Wenlan's own copy only moves to what GitHub has, once it has
            // left the empty commit every copy starts from.
            Holds::Library => self
                .commit_of(&format!("{}^", self.branch))
                .and_then(|_| self.commit_of(&self.branch)),
        };
        let Some(now) = listed.split_whitespace().next().map(str::to_owned) else {
            return match before.or(origin) {
                Some(_) => Err(FolderSyncProblem::TakenBackOnGithub.into()),
                None => Ok(None),
            };
        };
        let is_now = |seen: &String| *seen == now;
        if before.as_ref().is_some_and(is_now) && origin.as_ref().is_none_or(is_now) {
            return Ok(before);
        }
        over_network(
            self.git_to(
                github,
                &[
                    "fetch",
                    "--quiet",
                    "--no-tags",
                    "--no-write-fetch-head",
                    "--no-recurse-submodules",
                    &github.url,
                    &format!("+{}:{FETCHED}", self.branch),
                ],
            ),
            "git fetch",
        )
        .map_err(End::Failed)?;
        let Some(now) = self.commit_of(FETCHED) else {
            return Err(End::Failed("the fetch brought nothing".into()));
        };
        // Commits taken away there, such as one that held a secret, must not
        // come back from here. The person says what counts by bringing this
        // folder to it, or by pushing.
        if [before, origin]
            .iter()
            .flatten()
            .any(|seen| !self.is_ancestor(seen, &now))
            && !self.is_ancestor(&self.head()?, &now)
        {
            return Err(FolderSyncProblem::TakenBackOnGithub.into());
        }
        self.run(&["update-ref", &self.theirs, &now])?;
        Ok(Some(now))
    }

    /// The name under which the person's own Git keeps what GitHub has.
    fn origin(&self) -> String {
        self.branch
            .replacen("refs/heads/", "refs/remotes/origin/", 1)
    }

    /// What a pass that was cut off sent, or did not.
    fn pick_up(&self, theirs: Option<&str>) -> Result<(), End> {
        let Some(sent) = self.commit_of(&self.sent) else {
            return Ok(());
        };
        let head = self.head()?;
        // It reached GitHub, and the folder had this state then.
        if head != sent
            && self.is_ancestor(&head, &sent)
            && theirs.is_some_and(|theirs| self.is_ancestor(&sent, theirs))
        {
            let lock = IndexLock::take(&self.git_dir)?;
            self.still_at(&head)?;
            std::fs::write(self.git_dir.join(MARK), format!("{sent} {sent}"))?;
            self.run(&["update-ref", &self.branch, &sent, &head])?;
            drop(lock);
            self.finish_move()?;
        }
        self.forget_sent()
    }

    fn forget_sent(&self) -> Result<(), End> {
        if self.commit_of(&self.sent).is_some() {
            self.run(&["update-ref", "-d", &self.sent])?;
        }
        Ok(())
    }

    /// Finish a move of the folder that was cut off.
    fn finish_move(&self) -> Result<(), End> {
        let Ok(mark) = std::fs::read_to_string(self.git_dir.join(MARK)) else {
            return Ok(());
        };
        if let Some((ours, result)) = mark.split_once(' ') {
            // At `result` every file was there already, and what differs since
            // is the person's.
            if self.head()? == ours && ours != result {
                self.finish_files(ours, result)?;
            }
        }
        self.index_from_the_last_commit()
    }

    /// A move that was cut off can leave a file half written, or not there
    /// yet. Such a file is no edit of the person's: it gets the rest.
    fn finish_files(&self, ours: &str, result: &str) -> Result<(), End> {
        for change in self.between(ours, result)? {
            if change.status == 'D' || !change.mode.starts_with("100") {
                continue;
            }
            let file = self.dir.join(&change.path);
            let blob = self
                .git(&[
                    "cat-file",
                    "--filters",
                    &format!("{result}:{}", change.path),
                ])
                .output()?;
            if !blob.status.success() {
                continue;
            }
            let cut_off = match std::fs::read(&file) {
                Ok(have) => {
                    let before = self
                        .git(&["cat-file", "--filters", &format!("{ours}:{}", change.path)])
                        .output()?;
                    have.len() < blob.stdout.len()
                        && blob.stdout.starts_with(&have)
                        && !(before.status.success() && before.stdout == have)
                }
                Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            };
            if cut_off {
                if let Some(folder) = file.parent() {
                    std::fs::create_dir_all(folder)?;
                }
                let temp = self.git_dir.join("wenlan-file");
                std::fs::write(&temp, &blob.stdout)?;
                std::fs::rename(&temp, &file)?;
            }
        }
        Ok(())
    }

    /// The person's index as after a commit of all that was in it.
    fn index_from_the_last_commit(&self) -> Result<(), End> {
        let mut command = plain_git(&self.dir);
        command.args(["read-tree", "--reset", "HEAD"]);
        printed(command, "read-tree")?;
        std::fs::remove_file(self.git_dir.join(MARK))?;
        Ok(())
    }

    /// Put what the folder holds into Wenlan's index, and say what differs
    /// from the last commit.
    fn take_in(&self, head: &str) -> Result<Vec<Change>, End> {
        let from = self.git_dir.join(INDEX_FROM);
        let fresh = std::fs::read_to_string(&from).is_ok_and(|text| text == head)
            && self.git_dir.join(INDEX).exists();
        if !fresh {
            let _ = std::fs::remove_file(&from);
            // Changes no file. It keeps what the index knows about files that
            // are the same in this commit.
            if self.run(&["read-tree", "--reset", head]).is_err() {
                let _ = std::fs::remove_file(self.git_dir.join(INDEX));
                self.run(&["read-tree", head])?;
            }
            std::fs::write(&from, head)?;
        }
        // Says so when files differ, which is no failure.
        let _ = self.git(&["update-index", "-q", "--refresh"]).output()?;
        const NOTES: [&str; 4] = ["--", ".", ":(exclude,glob)**/.*", ":(exclude,glob)**/.*/**"];
        let mut args = vec!["ls-files", "-m", "-o", "--exclude-standard", "-z"];
        args.extend(NOTES);
        let changed = self.run(&args).inspect_err(|_| {
            // Cut off while it was written: the next pass makes a new one.
            let _ = std::fs::remove_file(self.git_dir.join(INDEX));
        })?;
        let changed: BTreeSet<&str> = changed
            .split('\0')
            .filter(|name| !name.is_empty())
            .collect();
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        if self.holds == Holds::Library {
            self.mend(&changed, head)?;
        }
        self.can_be_sent(&changed)?;
        // From here on the index holds more than the commit. The next pass
        // starts it again, so a file the person ignores by then is not in it.
        let _ = std::fs::remove_file(&from);
        let mut args = vec!["add", "-A"];
        args.extend(NOTES);
        self.run(&args)?;
        Ok(parse_changes(&self.run(&[
            "diff-index",
            "--cached",
            "--raw",
            "-z",
            "-M100%",
            "--no-abbrev",
            head,
            "--",
        ])?))
    }

    /// Look at the files before Git reads them into the repository.
    fn can_be_sent(&self, changed: &BTreeSet<&str>) -> Result<(), End> {
        let now = SystemTime::now();
        for path in changed {
            // A folder is only listed when it is a repository of its own.
            if path.ends_with('/') {
                return Err(FolderSyncProblem::NotSupported.into());
            }
            let file = match std::fs::symlink_metadata(self.dir.join(path)) {
                Ok(file) if !file.is_dir() => file,
                // Gone, which is a change like any other.
                _ => continue,
            };
            if file.len() > LARGEST_FILE {
                return Err(FolderSyncProblem::TooLarge {
                    file: (*path).to_owned(),
                }
                .into());
            }
            // Wenlan puts a file of the library there in one step.
            let still_writing = self.holds == Holds::Notes
                && file.modified().is_ok_and(|at| {
                    now.duration_since(at)
                        .unwrap_or_else(|ahead| ahead.duration())
                        < SETTLE
                });
            if still_writing {
                return Err(End::Busy((*path).to_owned()));
            }
        }
        self.need_no_filter(changed)
    }

    /// Not only the attributes files in a commit count: attributes can be set
    /// beside them too.
    fn need_no_filter(&self, paths: &BTreeSet<&str>) -> Result<(), End> {
        for some in paths.iter().collect::<Vec<_>>().chunks(100) {
            let mut args = vec!["check-attr", "-z", "filter", "--"];
            args.extend(some.iter().map(|path| **path));
            let answers = self.run(&args)?;
            // Path, attribute, value.
            let mut values = answers.split('\0').skip(2).step_by(3);
            if values.any(|value| !matches!(value, "unspecified" | "unset")) {
                return Err(FolderSyncProblem::NotSupported.into());
            }
        }
        Ok(())
    }

    /// The commit made of the same files last time, or a new one.
    fn commit_once(&self, tree: &str, head: &str) -> Result<String, End> {
        let made = said(&self.dir, &["log", "-1", "--format=%T %P", MADE, "--"]);
        if made.is_some_and(|made| made == format!("{tree} {head}")) {
            if let Some(made) = self.commit_of(MADE) {
                return Ok(made);
            }
        }
        let made = self.commit(tree, &[head])?;
        self.run(&["update-ref", MADE, &made])?;
        Ok(made)
    }

    fn commit(&self, tree: &str, parents: &[&str]) -> Result<String, End> {
        let mut args = vec!["commit-tree", tree, "-m", "Sync notes with Wenlan"];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        let mut command = self.git(&args);
        let known = [
            "-c",
            "user.useConfigOnly=true",
            "var",
            "GIT_COMMITTER_IDENT",
        ];
        // The library's copy is Wenlan's own, and GitHub refuses a push that
        // shows an address the person keeps private there.
        if self.holds == Holds::Library || said(&self.dir, &known).is_none() {
            for name in ["GIT_AUTHOR", "GIT_COMMITTER"] {
                command
                    .env(format!("{name}_NAME"), "Wenlan")
                    .env(format!("{name}_EMAIL"), "wenlan@localhost");
            }
        }
        Ok(printed(command, "commit-tree")?.trim().to_owned())
    }

    /// Both sides in one commit.
    fn merge(&self, ours: &str, theirs: &str) -> Result<String, End> {
        if self.is_ancestor(ours, theirs) {
            return Ok(theirs.to_owned());
        }
        if self.is_ancestor(theirs, ours) {
            return Ok(ours.to_owned());
        }
        let bases = said(&self.dir, &["merge-base", "--all", ours, theirs]).unwrap_or_default();
        let mut bases = bases.lines();
        let (Some(base), None) = (bases.next(), bases.next()) else {
            // No common start, or more than one.
            return Err(FolderSyncProblem::NotSupported.into());
        };
        let index = self.git_dir.join(MERGE_INDEX);
        let _ = std::fs::remove_file(&index);
        let run = |args: &[&str]| printed(self.git_with(MERGE_INDEX, args), args[0]);
        let merged = run(&["read-tree", "-i", "-m", "--aggressive", base, ours, theirs])
            .and_then(|_| run(&["ls-files", "-u", "-z"]))
            .and_then(|open| {
                let both = Both::changed(&open);
                // A folder would take the place of a file with its name, and
                // Git would not say so.
                let all = run(&["ls-files", "-c", "-z"])?;
                let clashing = also_folders(&all.split('\0').collect());
                if !clashing.is_empty() {
                    return Err(FolderSyncProblem::BothChanged {
                        files: names(clashing.into_iter()),
                    }
                    .into());
                }
                let Some(lines) = self.keep_both(&both, ours, theirs)? else {
                    return Err(FolderSyncProblem::BothChanged {
                        files: names(both.iter().map(|both| both.path)),
                    }
                    .into());
                };
                let args = ["update-index", "-z", "--index-info"];
                fed(self.git_with(MERGE_INDEX, &args), args[0], &lines)?;
                run(&["write-tree"])
            });
        let _ = std::fs::remove_file(&index);
        self.commit(merged?.trim(), &[ours, theirs])
    }

    /// What the index gets so that no version of a file both sides changed is
    /// lost. GitHub's keeps the name, so every computer has the same one there;
    /// the one from here goes beside it. A file changed on one side and
    /// deleted on the other stays.
    ///
    /// `None` when the person must settle it: a settings file, which is of no
    /// use under another name, no room for a second name, or so many files
    /// that something else is wrong.
    fn keep_both(&self, both: &[Both], ours: &str, theirs: &str) -> Result<Option<String>, End> {
        if self.holds == Holds::Library {
            let mut lines = String::new();
            for both in both {
                lines.push_str(&format!("0 {}\t{}\0", "0".repeat(40), both.path));
                if let Some((mode, content)) = both.theirs {
                    lines.push_str(&format!("{mode} {content} 0\t{}\0", both.path));
                }
            }
            return Ok(Some(lines));
        }
        let is_plain = |version: &Option<(&str, &str)>| {
            version.is_none_or(|(mode, _)| mode.starts_with("100"))
        };
        let fits =
            |both: &Both| !is_dotted(both.path) && is_plain(&both.ours) && is_plain(&both.theirs);
        if both.len() > MANY_GONE || !both.iter().all(fits) {
            return Ok(None);
        }
        let mut taken: BTreeSet<String> = BTreeSet::new();
        if !both.is_empty() {
            taken.extend(self.names_of(ours)?.iter().map(|name| folded(name)));
            taken.extend(self.names_of(theirs)?.iter().map(|name| folded(name)));
        }
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let mut lines = String::new();
        for Both { path, ours, theirs } in both {
            lines.push_str(&format!("0 {}\t{path}\0", "0".repeat(40)));
            let mut put = |(mode, content): (&str, &str), path: &str| {
                lines.push_str(&format!("{mode} {content} 0\t{path}\0"));
            };
            match (*ours, *theirs) {
                (Some(ours), Some(theirs)) => {
                    put(theirs, path);
                    if ours.1 != theirs.1 {
                        let second = (1..)
                            .map_while(|number| {
                                second_name(path, &today, number, self.room_beside(path))
                            })
                            .find(|name| {
                                std::fs::symlink_metadata(self.dir.join(name)).is_err()
                                    && taken.insert(folded(name))
                            });
                        let Some(second) = second else {
                            return Ok(None);
                        };
                        put(ours, &second);
                    }
                }
                (Some(only), None) | (None, Some(only)) => put(only, path),
                (None, None) => {}
            }
        }
        Ok(Some(lines))
    }

    /// How many bytes the name of a file beside this one may have.
    fn room_beside(&self, path: &str) -> usize {
        if !cfg!(windows) {
            return LONGEST_NAME;
        }
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        let folder = self.dir.join(folder).as_os_str().len() + 1;
        LONGEST_NAME.min(LONGEST_WINDOWS_PATH.saturating_sub(folder))
    }

    fn between(&self, old: &str, new: &str) -> Result<Vec<Change>, End> {
        if old == new {
            return Ok(Vec::new());
        }
        Ok(parse_changes(&self.run(&[
            "diff-tree",
            "-r",
            "--raw",
            "-z",
            "-M100%",
            "--no-abbrev",
            old,
            new,
        ])?))
    }

    /// The ids of the library's members in this commit, none when it has no
    /// whole list of them.
    fn library_at(&self, commit: &str) -> BTreeSet<String> {
        let list = format!("{commit}:{}/{}", library::SYNC_DATA, SPACE_FILE);
        let list = self.run(&["cat-file", "blob", &list]).ok();
        list.map(ids_of).unwrap_or_default()
    }

    fn names_of(&self, commit: &str) -> Result<Vec<String>, End> {
        let listed = self.run(&["ls-tree", "-r", "-z", "--name-only", commit])?;
        Ok(listed
            .split('\0')
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// Whether this file going counts towards too many: not a folder's
    /// settings, and not what Wenlan makes again from the library.
    fn counts(&self, name: &str) -> bool {
        match self.holds {
            Holds::Notes => !is_dotted(name),
            Holds::Library => library::is_of_the_library(name),
        }
    }

    /// How many files it holds that count.
    fn notes_in(&self, commit: &str) -> Result<usize, End> {
        let names = self.names_of(commit)?;
        Ok(names.iter().filter(|name| self.counts(name)).count())
    }

    /// On a disk that takes `Note.md` and `note.md` for one, no commit may
    /// hold both.
    fn names_fit(&self, commit: &str) -> Result<(), End> {
        let one_case = said(&self.dir, &["config", "--bool", "core.ignoreCase"]);
        if one_case.as_deref() != Some("true") {
            return Ok(());
        }
        let all = self.names_of(commit)?;
        let mut seen = BTreeSet::new();
        let clashing = names(
            all.iter()
                .map(String::as_str)
                .filter(|name| !seen.insert(folded(name))),
        );
        if clashing.is_empty() {
            return Ok(());
        }
        Err(FolderSyncProblem::SameName { files: clashing }.into())
    }

    /// The files GitHub changes here are as Wenlan last saw them, and their
    /// names fit this computer.
    fn nothing_in_the_way(&self, received: &[Change], result: &str) -> Result<(), End> {
        if received.is_empty() {
            return Ok(());
        }
        // What `take_in` left out: a dot file the person or Obsidian changed.
        let left_out = self.run(&["diff-files", "--name-only", "-z"])?;
        let left_out: BTreeSet<&str> = left_out.split('\0').collect();
        let known = self.run(&["ls-files", "-z"])?;
        let known: BTreeSet<&str> = known.split('\0').collect();
        let blocked = |path: &str| {
            self.a_file_is_where_a_folder_goes(path, &known)
                || (!known.contains(path)
                    && std::fs::symlink_metadata(self.dir.join(path)).is_ok()
                    && !self.only_differs_in_case(path, &known))
        };
        let (mut in_the_way, mut there_already) = (Vec::new(), vec!["update-index"]);
        there_already.extend(["--add", "--remove", "--"]);
        for change in received {
            let path = change.path.as_str();
            if left_out.contains(path) || (change.status != 'D' && blocked(path)) {
                if self.is_there_already(change) {
                    there_already.push(path);
                } else {
                    in_the_way.push(path);
                }
            }
            in_the_way.extend(
                change
                    .old_path
                    .as_deref()
                    .filter(|old| left_out.contains(old)),
            );
        }
        let in_the_way = names(in_the_way.into_iter());
        if !in_the_way.is_empty() {
            return Err(FolderSyncProblem::BothChanged { files: in_the_way }.into());
        }
        self.need_no_filter(&received.iter().map(|c| c.path.as_str()).collect())?;
        self.names_fit(result)?;
        // Git then moves over them without a change.
        if there_already.len() > 4 {
            let _ = std::fs::remove_file(self.git_dir.join(INDEX_FROM));
            self.run(&there_already)?;
        }
        Ok(())
    }

    /// The folder already has what GitHub changes this file to.
    fn is_there_already(&self, change: &Change) -> bool {
        if change.status == 'D' {
            return std::fs::symlink_metadata(self.dir.join(&change.path)).is_err();
        }
        change.mode.starts_with("100")
            && std::fs::symlink_metadata(self.dir.join(&change.path)).is_ok_and(|it| it.is_file())
            && said(&self.dir, &["hash-object", "--", &change.path])
                .is_some_and(|content| content == change.content)
    }

    /// GitHub adds `z/x.md`, and `z` is a file here that Git does not know.
    fn a_file_is_where_a_folder_goes(&self, path: &str, known: &BTreeSet<&str>) -> bool {
        let above = path.match_indices('/').map(|(at, _)| &path[..at]);
        above.into_iter().any(|above| {
            !known.contains(above)
                && std::fs::symlink_metadata(self.dir.join(above)).is_ok_and(|it| !it.is_dir())
        })
    }

    /// `Note.md` is found on a Mac when the folder holds `note.md`, which a
    /// rename on GitHub then replaces.
    fn only_differs_in_case(&self, path: &str, known: &BTreeSet<&str>) -> bool {
        let folded_path = folded(path);
        known.iter().any(|name| folded(name) == folded_path)
    }

    /// Send, then move the folder to the result.
    fn carry_out(&self, github: &GitHub, plan: Plan) -> Result<Done, End> {
        if self.head()? != plan.head {
            return Err(End::Later("the folder got a new commit meanwhile".into()));
        }
        if plan.must_send() {
            self.run(&["update-ref", &self.sent, &plan.ours])?;
            // Only a clear no forgets it: an answer that got lost can mean
            // that GitHub has it.
            match self.push(github, &plan.result) {
                Err(End::Stopped(problem)) => {
                    self.forget_sent()?;
                    return Err(problem.into());
                }
                other => other?,
            }
            self.run(&["update-ref", &self.theirs, &plan.result])?;
        }
        if plan.result != plan.head {
            self.move_folder(&plan).inspect_err(|_| {
                // Back on this branch later, its files are the old ones and
                // not what was sent, so that comes in like any other change.
                if !self.on_the_branch() {
                    let _ = self.forget_sent();
                }
            })?;
        }
        self.forget_sent()?;
        if self.commit_of(MADE).is_some() {
            self.run(&["update-ref", "-d", MADE])?;
        }
        // What `git status` compares with.
        let origin = self.origin();
        if self.commit_of(&origin).is_some_and(|at| at != plan.result) {
            self.run(&["update-ref", &origin, &plan.result])?;
        }
        Ok(plan.done)
    }

    /// Move the branch, the files and the person's index to the result. What
    /// was sent stays remembered when this stops, so the next pass goes on.
    fn move_folder(&self, plan: &Plan) -> Result<(), End> {
        // Sending took a while, and the person may have used Git meanwhile.
        // From here on they cannot until the lock is gone.
        let _lock = IndexLock::take(&self.git_dir)?;
        self.still_at(&plan.head)?;
        let mark = self.git_dir.join(MARK);
        std::fs::write(&mark, format!("{} {}", plan.ours, plan.result))?;
        // The folder already is what `ours` says: no file changes.
        self.run(&["update-ref", &self.branch, &plan.ours, &plan.head])?;
        let _ = std::fs::remove_file(self.git_dir.join(INDEX_FROM));
        // Git looks at every file first, and changes none when the person
        // changed one of them since. Wenlan's index then stays at `ours`.
        let moved = if plan.result == plan.ours {
            Ok(())
        } else {
            self.run(&["read-tree", "-m", "-u", &plan.ours, &plan.result])
                .and_then(|_| self.run(&["update-ref", &self.branch, &plan.result, &plan.ours]))
                .map(|_| ())
        };
        if moved.is_err() {
            self.run(&["read-tree", "--reset", &plan.ours])?;
        }
        let copy = self.git_dir.join("wenlan-index-copy");
        std::fs::copy(self.git_dir.join(INDEX), &copy)?;
        std::fs::rename(&copy, self.git_dir.join("index"))?;
        if moved.is_ok() {
            std::fs::write(self.git_dir.join(INDEX_FROM), &plan.result)?;
        }
        std::fs::remove_file(&mark)?;
        moved
    }

    fn push(&self, github: &GitHub, result: &str) -> Result<(), End> {
        let command = self.git_to(
            github,
            &[
                "push",
                "--no-follow-tags",
                "--no-recurse-submodules",
                &github.url,
                &format!("{result}:{}", self.branch),
            ],
        );
        let Err(text) = over_network(command, "git push") else {
            return Ok(());
        };
        if text.contains("fetch first") || text.contains("non-fast-forward") {
            return Err(End::Later("GitHub changed meanwhile".into()));
        }
        let github_says_no = |line: &str| {
            line.contains("[remote rejected]")
                || (line.trim_start().starts_with("remote:") && line.contains("GH0"))
        };
        if text.lines().any(github_says_no) {
            // GitHub's own lines, such as a key it found in a note.
            let said: Vec<&str> = text
                .lines()
                .filter_map(|line| line.split_once("remote:"))
                .map(|(_, said)| said.trim())
                .filter(|line| !line.is_empty())
                .take(6)
                .collect();
            return Err(FolderSyncProblem::SendRefused {
                said: said.join(" ").chars().take(400).collect(),
            }
            .into());
        }
        if text.contains("error: 403") {
            return Err(FolderSyncProblem::NotAllowed.into());
        }
        Err(End::Failed(text))
    }
}

/// A Git command that was cut off leaves its lock, and every later one stops
/// at it.
fn remove_left_lock(lock: &Path) {
    let changed = std::fs::metadata(lock).and_then(|file| file.modified());
    // A time still to come says nothing.
    if changed.is_ok_and(|at| at.elapsed().map_or(true, |age| age > LEFT_LOCK)) {
        let _ = std::fs::remove_file(lock);
    }
}

/// What a power cut left among these names: locks, and names that say nothing,
/// which Git can neither read nor write over. Git never leaves one empty.
fn clear_away(refs: &Path) {
    for entry in std::fs::read_dir(refs).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|it| it.is_dir()) {
            clear_away(&path);
        } else if path.extension().is_some_and(|ending| ending == "lock") {
            remove_left_lock(&path);
        } else if entry.metadata().is_ok_and(|file| file.len() == 0) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Git in `dir`, without its hooks and without what the daemon's own
/// surroundings say about a repository.
fn plain_git(dir: &Path) -> Command {
    let mut command = repo_wiki::git(dir);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
    ] {
        command.env_remove(name);
    }
    command
        .env("LC_ALL", "C")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "core.fsmonitor=false"]);
    command
}

fn plain_git_output(dir: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    let mut command = plain_git(dir);
    command.args(args).stdin(std::process::Stdio::null());
    command.output()
}

/// What Git printed, or `None` when it said no.
fn said(dir: &Path, args: &[&str]) -> Option<String> {
    let output = plain_git_output(dir, args).ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// A file of the folder's settings, or in one of its settings folders.
fn is_dotted(name: &str) -> bool {
    name.split('/').any(|part| part.starts_with('.'))
}

/// All that Git printed, or why it failed.
fn printed(mut command: Command, what: &str) -> Result<String, End> {
    let output = command.stdin(std::process::Stdio::null()).output()?;
    printed_by(output, what)
}

/// The same, for a command that reads `input`, which it does to the end
/// before it prints.
fn fed(mut command: Command, what: &str, input: &str) -> Result<String, End> {
    use std::io::Write as _;
    use std::process::Stdio;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes())?;
    }
    printed_by(child.wait_with_output()?, what)
}

fn printed_by(output: std::process::Output, what: &str) -> Result<String, End> {
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let error = String::from_utf8_lossy(&output.stderr);
    Err(End::Failed(format!("git {what}: {}", error.trim())))
}

fn over_network(command: Command, what: &str) -> Result<String, String> {
    repo_wiki::run_within(command, what, TRANSFER_LIMIT).map_err(|error| error.to_string())
}

/// Without Apple's developer tools, `/usr/bin/git` on a Mac only opens a
/// window that offers to install them.
fn git_is_here() -> bool {
    #[cfg(target_os = "macos")]
    {
        let tools = Command::new("/usr/bin/xcode-select").arg("-p").output();
        if !tools.is_ok_and(|output| output.status.success()) {
            return false;
        }
    }
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

/// Whether the plugin that commits and pushes by itself is switched on.
fn obsidian_git_is_on(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(".obsidian/community-plugins.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .is_some_and(|plugins| plugins.iter().any(|id| id == "obsidian-git"))
}

/// `git diff --raw -z`: `:old new oid oid X\0path\0`, and a second path for a
/// rename.
fn parse_changes(raw: &str) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut parts = raw.split('\0');
    while let Some(meta) = parts.next() {
        let mut fields = meta.trim_start_matches(':').split(' ');
        let (Some(mode), Some(content), Some(status)) =
            (fields.nth(1), fields.nth(1), fields.next())
        else {
            break;
        };
        let status = status.chars().next().unwrap_or('M');
        let Some(mut path) = parts.next() else { break };
        let mut old_path = None;
        if matches!(status, 'R' | 'C') {
            let Some(new) = parts.next() else { break };
            old_path = (status == 'R').then(|| path.to_owned());
            path = new;
        }
        changes.push(Change {
            status,
            mode: mode.to_owned(),
            content: content.to_owned(),
            path: path.to_owned(),
            old_path,
        });
    }
    changes
}

fn names<'a>(all: impl Iterator<Item = &'a str>) -> Vec<String> {
    all.filter(|name| !name.is_empty())
        .take(NAMES)
        .map(str::to_owned)
        .collect()
}

/// A name as a Mac or Windows disk compares it.
fn folded(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    name.nfc().collect::<String>().to_lowercase()
}

#[cfg(test)]
#[path = "github_folder_test.rs"]
mod github_folder_test;
