// SPDX-License-Identifier: Apache-2.0
//! `wenlan github`: sign in to GitHub, and keep a notes folder or the whole
//! library the same as a private repository there. The daemon does the work; what changes
//! something here is asked of the person in their own terminal.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

mod library;

use anyhow::{bail, Context, Result};
use serde::Serialize;
use wenlan_core::github_sign_in::ALLOW_PAGE;
use wenlan_types::account::AccountState;
use wenlan_types::github_folder::{
    FolderSyncProblem, FolderSyncState, FolderSyncStatus, MayDelete,
};
use wenlan_types::github_sign_in::{GithubSignInProblem, GithubSignInState, GithubSignInStatus};
use wenlan_types::responses::{LinkedVaultEntry, LinkedVaultsResponse};
use wenlan_types::shared_space::{NotSynced, NotSyncedKind, NotSyncedWhy};

use super::account::{NOT_OPEN, OPEN};
use super::skills::{one_line, only_the_person, person_says_yes};
use crate::client::WenlanClient;
use crate::output::ResolvedFormat;

#[derive(clap::Subcommand, Debug)]
pub enum GithubCommand {
    /// Show who is signed in and how each connected folder stands (the
    /// default).
    Status,
    /// Keep a notes folder the same as its private GitHub repository. Signs
    /// in first when needed.
    Connect {
        /// The folder; the one you are in when left out.
        #[arg(default_value = ".")]
        folder: PathBuf,
    },
    /// Look at a connected folder now instead of within a minute.
    Sync {
        /// The folder; the one you are in when left out.
        #[arg(default_value = ".")]
        folder: PathBuf,
    },
    /// Stop keeping a folder the same. The notes stay on both sides.
    Stop {
        /// The folder; the one you are in when left out.
        #[arg(default_value = ".")]
        folder: PathBuf,
    },
    /// Keep your whole library in a private GitHub repository of its own, so
    /// your other computers have it too. Signs in first when needed; run again
    /// to bring both sides together now.
    Library {
        /// `owner/name`; `<you>/wenlan` when left out.
        repository: Option<String>,
        /// Stop on this computer. The pages stay here and on GitHub.
        #[arg(long, conflicts_with = "repository")]
        stop: bool,
    },
    /// Sign in to GitHub with a short code.
    SignIn,
    /// Sign out on this computer. The notes and pages stay on both sides.
    SignOut,
}

const THE_PERSONS: &str = "sign in to GitHub or connect a folder to it";

pub async fn run(
    client: &WenlanClient,
    command: Option<GithubCommand>,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    match command.unwrap_or(GithubCommand::Status) {
        GithubCommand::Status => status(client, format, quiet).await,
        GithubCommand::Connect { folder } => {
            open_first(client).await?;
            only_the_person(client, THE_PERSONS, "wenlan github connect")?;
            connect(client, &folder).await
        }
        GithubCommand::Sync { folder } => {
            only_the_person(client, THE_PERSONS, "wenlan github sync")?;
            sync(client, &folder).await
        }
        GithubCommand::Stop { folder } => {
            only_the_person(client, THE_PERSONS, "wenlan github stop")?;
            let link = connected(client, &folder).await?;
            client.connect_folder_to_github(&link.path, false).await?;
            println!(
                "Stopped. The notes stay in {} and on GitHub.",
                one_line(&link.path)
            );
            Ok(())
        }
        GithubCommand::Library { repository, stop } => {
            if !stop {
                open_first(client).await?;
            }
            let command = if stop {
                "wenlan github library --stop"
            } else {
                "wenlan github library"
            };
            only_the_person(client, THE_PERSONS, command)?;
            if stop {
                library::stop(client).await
            } else {
                library::keep(client, repository).await
            }
        }
        GithubCommand::SignIn => {
            open_first(client).await?;
            only_the_person(client, THE_PERSONS, "wenlan github sign-in")?;
            let before = client.github_sign_in().await?;
            if before.state == GithubSignInState::SignedIn {
                if client.account().await?.state == AccountState::SignInAgain {
                    client.sign_in_to_account().await?;
                }
                println!("{}", who(&before));
                return Ok(());
            }
            println!("{}", who(&sign_in(client).await?));
            library::say_if_it_comes_back(client).await;
            Ok(())
        }
        GithubCommand::SignOut => {
            only_the_person(client, THE_PERSONS, "wenlan github sign-out")?;
            // Signing out does not wait for this.
            let library = library_stands(client).await.ok().flatten();
            let library = library.map(|(library, _)| library);
            client.github_sign_out().await?;
            let account = client.account().await.map(|account| account.state);
            let account = account.unwrap_or(AccountState::Off);
            println!("{}", signed_out(library.is_some(), account));
            Ok(())
        }
    }
}

/// The library comes back with the next sign-in, so it is named only once
/// people can sign in (UX-SIGN-17).
fn signed_out(had_library: bool, account: AccountState) -> String {
    let said = "Signed out. Your notes and pages stay here and on GitHub. To end Wenlan's access \
                there too, remove it at https://github.com/settings/installations";
    if had_library && account != AccountState::Off {
        format!(
            "{said}\nWhen you sign in again, your library syncs again. `wenlan github library \
             --stop` ends that."
        )
    } else {
        said.to_owned()
    }
}

#[derive(Serialize)]
struct Standing {
    /// Only the person sees who is signed in.
    #[serde(skip_serializing_if = "Option::is_none")]
    sign_in: Option<GithubSignInStatus>,
    folders: Vec<LinkedVaultEntry>,
    /// The library's repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    library: Option<FolderSyncStatus>,
    /// What does not come along with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    not_synced: Vec<NotSynced>,
    #[serde(skip_serializing_if = "Option::is_none")]
    library_coming: Option<library::Coming>,
    /// The person can sign in, so what they could keep there is worth a word.
    #[serde(skip)]
    open: bool,
}

/// Nobody new signs in before Wenlan's account service is live (UX-SIGN-17).
/// Who is signed in here already goes on as before.
fn is_open(sign_in: Option<&GithubSignInStatus>, account: AccountState) -> bool {
    account != AccountState::Off
        || sign_in.is_some_and(|sign_in| sign_in.state != GithubSignInState::SignedOut)
}

async fn status(client: &WenlanClient, format: ResolvedFormat, quiet: bool) -> Result<()> {
    let account = client.account().await.map(|account| account.state);
    let (sign_in, account) = if !client.is_the_persons_command() {
        (None, account.unwrap_or(AccountState::Off))
    } else {
        (
            Some(without_the_code(client.github_sign_in().await?)),
            account?,
        )
    };
    let open = is_open(sign_in.as_ref(), account);
    let (library, not_synced) = library_stands(client).await?.unzip();
    let library_coming = match (&sign_in, &library) {
        (Some(_), None) => library::Coming::of(client.library_on_github().await?),
        _ => None,
    };
    let mut folders = client.linked_vaults().await?.vaults;
    folders.retain(|link| link.github.is_some());
    let standing = Standing {
        sign_in,
        folders,
        library,
        open,
        not_synced: not_synced.unwrap_or_default(),
        library_coming,
    };
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => crate::output::print_json(&standing),
        ResolvedFormat::Table => {
            print!(
                "{}",
                for_a_person(&standing, chrono::Utc::now().timestamp())
            );
            Ok(())
        }
    }
}

/// Whoever types the code decides which account signs in, and an AI tool that
/// does not say it is one can read this. The picture is of no use in text.
fn without_the_code(status: GithubSignInStatus) -> GithubSignInStatus {
    GithubSignInStatus {
        code: None,
        picture: None,
        ..status
    }
}

fn for_a_person(standing: &Standing, now: i64) -> String {
    let mut out = String::new();
    if let Some(sign_in) = &standing.sign_in {
        out.push_str(&if standing.open {
            who(sign_in)
        } else {
            NOT_OPEN.to_owned()
        });
        out.push('\n');
    }
    if let Some(library) = &standing.library {
        out.push_str(&format!(
            "\nYour library and github.com/{}\n  {}\n",
            one_line(&library.repository),
            stands(library, now)
        ));
        out.push_str(&left(&standing.not_synced));
    }
    for link in &standing.folders {
        if let Some(github) = &link.github {
            out.push_str(&format!(
                "\n{} and github.com/{}\n  {}\n",
                one_line(&link.path),
                one_line(&github.repository),
                stands(github, now)
            ));
        }
    }
    if let Some(coming) = &standing.library_coming {
        let stands = match &coming.problem {
            None => "On its way there.".into(),
            Some(_) if coming.tries_again => format!("Not there yet. {}", library::TRIES_AGAIN),
            Some(problem) => format!(
                "Not there yet. {}",
                library::why_not_there(problem, &coming.repository)
            ),
        };
        out.push_str(&format!(
            "\nYour library and github.com/{}\n  {stands}\n",
            one_line(&coming.repository)
        ));
    } else if standing.folders.is_empty() && standing.library.is_none() {
        out.push_str(if standing.open {
            "Nothing is kept on GitHub yet. `wenlan github library` keeps your whole library in a \
             private repository, and `wenlan github connect <folder>` one notes folder.\n"
        } else {
            "Nothing is kept on GitHub.\n"
        });
    }
    out
}

fn who(sign_in: &GithubSignInStatus) -> String {
    let login = one_line(sign_in.login.as_deref().unwrap_or("you"));
    match sign_in.state {
        GithubSignInState::SignedIn => format!("Signed in to GitHub as {login}."),
        GithubSignInState::SignInAgain => format!(
            "GitHub ended the sign-in of {login}. Run `wenlan github sign-in` to sign in again."
        ),
        GithubSignInState::Waiting => "Waiting for the short code to be typed on GitHub.".into(),
        GithubSignInState::SignedOut => "Not signed in to GitHub.".into(),
    }
}

/// How the library stands with GitHub, if it is kept there. An AI tool can
/// see this too.
async fn library_stands(
    client: &WenlanClient,
) -> Result<Option<(FolderSyncStatus, Vec<NotSynced>)>> {
    let shares = client.shared_list().await?;
    Ok(shares
        .into_iter()
        .find_map(|share| Some((share.github?, share.not_synced))))
}

/// The line of `wenlan status`.
pub(super) async fn print_status_line(client: &WenlanClient) {
    if let Ok(Some((library, _))) = library_stands(client).await {
        println!(
            "Library on GitHub: {}. {}",
            one_line(&library.repository),
            stands(&library, chrono::Utc::now().timestamp())
        );
    }
}

/// What does not come along with the library, and what has not come here yet.
fn left(not_synced: &[NotSynced]) -> String {
    let (to_come, only_here): (Vec<_>, Vec<_>) =
        not_synced.iter().partition(|one| one.why.to_come());
    let line = |start: &str, items: &[&NotSynced]| {
        if items.is_empty() {
            return String::new();
        }
        let shown: Vec<String> = items.iter().take(3).map(|item| named(item)).collect();
        let more = match items.len().saturating_sub(3) {
            0 => String::new(),
            more => format!(", and {more} more"),
        };
        format!("  {start}: {}{more}.\n", shown.join(", "))
    };
    line("Only on this computer", &only_here) + &line("Not here yet", &to_come)
}

fn named(item: &NotSynced) -> String {
    use NotSyncedWhy::*;
    let name = one_line(&item.name);
    let what = match item.kind {
        NotSyncedKind::Picture => name,
        NotSyncedKind::Skill => format!("the skill {name}"),
        NotSyncedKind::Rules => match name.split_once('-') {
            _ if name.is_empty() => "rules in your library".into(),
            Some(("tool", tool)) => format!("your rules for {tool}"),
            Some(("when", rule)) => format!("the rule {rule}"),
            _ => "your shared rules".into(),
        },
    };
    let why = match item.why {
        TooLarge if item.kind == NotSyncedKind::Picture => "over 20 MB",
        TooLarge => "too long",
        NoRoom => "pictures take 200 MB already",
        NotFromWenlan => "added or changed outside Wenlan",
        LooksLikeKey => "may hold a password or key",
        HiddenCharacters => "hidden characters",
        NotText => "a file that isn't text",
        Unsupported => "something Wenlan can't sync",
        NeedsAnswer => "an edit in an AI tool's rules waits for you: `wenlan rules review`",
        NotWritten => "couldn't be saved here; Wenlan tries again",
        AllGone => "your rules here are gone, so the library keeps its own",
        Differs => "your other computer has another version",
    };
    format!("{what} ({why})")
}

/// Where a folder stands, and what the person can do.
fn stands(github: &FolderSyncStatus, now: i64) -> String {
    let state = in_one_line(github, now);
    if github.kept_both.is_empty() {
        return state;
    }
    format!(
        "{state}\n  Changed on both sides, so both versions are there: {}. Keep what you want \
         and delete the other.",
        some(&github.kept_both)
    )
}

fn in_one_line(github: &FolderSyncStatus, now: i64) -> String {
    match (&github.problem, github.state) {
        (Some(problem), _) => why(problem, &github.repository),
        (None, FolderSyncState::Synced) => {
            format!("The same on both sides, {}.", ago(github.synced_at, now))
        }
        (None, FolderSyncState::NotYet) => "Not looked at yet. Wenlan looks every minute.".into(),
        (None, _) => "Offline, or a note is being written. Wenlan tries again by itself.".into(),
    }
}

fn ago(at: Option<i64>, now: i64) -> String {
    let minutes = at.map_or(0, |at| now.saturating_sub(at).max(0) / 60);
    match minutes {
        0 => "just now".into(),
        1..=59 => format!("{minutes} min ago"),
        60..=1439 => format!("{} h ago", minutes / 60),
        _ => format!("{} days ago", minutes / 1440),
    }
}

/// The first few of these files.
fn some(files: &[String]) -> String {
    let shown: Vec<String> = files.iter().take(3).map(|file| one_line(file)).collect();
    let more = if files.len() > 3 { " and others" } else { "" };
    format!("{}{more}", shown.join(", "))
}

/// Why nothing was changed, and what the person can do.
fn why(problem: &FolderSyncProblem, repository: &str) -> String {
    use FolderSyncProblem::*;
    match problem {
        NoGit => "Git is not on this computer. Install it from https://git-scm.com.".into(),
        NotARepository => "This folder is not itself a Git repository.".into(),
        NothingSavedYet => "The repository has no commit yet. Make the first one with Git.".into(),
        PointsElsewhere => format!(
            "The folder no longer belongs to github.com/{}. Stop it, then connect it again.",
            one_line(repository)
        ),
        NotPrivate => {
            "Others can read the repository, so nothing is sent. Make it private on GitHub.".into()
        }
        NotAllowed => format!("Wenlan may not use the repository. Allow it at {ALLOW_PAGE}"),
        Moved => "The repository has another name on GitHub now. Point the folder at the new one \
                  with Git, then stop it and connect it again."
            .into(),
        SignInAgain => "Sign in to GitHub again: `wenlan github sign-in`.".into(),
        MergeOpen => "A merge or rebase is open in the folder. Finish it with Git.".into(),
        NoBranch => "The folder is not on a branch. Switch to one with Git.".into(),
        StagedChanges => "Changes are staged in the folder. Commit or unstage them.".into(),
        ObsidianGit => {
            "The Obsidian Git plugin syncs this folder already. Turn one of the two off.".into()
        }
        OtherBranch => "The branch here has another name on GitHub. Switch to one that has the \
                        same name on both."
            .into(),
        TakenBackOnGithub => "Commits were taken back on GitHub, and Wenlan does not send them \
                              again. Bring the folder to what GitHub has, or push it, with Git. \
                              For your library, `wenlan github library` starts again from what \
                              GitHub has."
            .into(),
        HoldsOtherFiles => {
            "This repository holds other files. Your library needs an empty one of its own.".into()
        }
        HoldsLibrary => {
            "This repository holds your Wenlan library. Keep this folder in another one.".into()
        }
        NotSupported => {
            "The folder uses Git LFS, a repository inside it or another part of Git that Wenlan \
             does not handle."
                .into()
        }
        ManyGone { count, on_github } => {
            let place = if *on_github { "on GitHub" } else { "here" };
            format!(
                "{count} files are gone {place} at once, so none is deleted on the other side. \
                 `wenlan github sync` asks what you want, and `wenlan github library` does for \
                 your library."
            )
        }
        BothChanged { files } => format!(
            "Changed here and on GitHub: {}. Settle it with Git.",
            some(files)
        ),
        SameName { files } => format!(
            "This computer takes these names for one: {}. Rename one of them.",
            some(files)
        ),
        TooLarge { file } => format!("{} is larger than GitHub takes.", one_line(file)),
        SendRefused { said } => format!("GitHub did not take the change: {}", one_line(said)),
        TwoLibraries(_) => {
            "It holds a library of its own, and this computer has things of its own too. \
                            Nothing was sent. `wenlan github library` asks you before the two \
                            come together."
                .into()
        }
        KeepsChanging { file } => format!(
            "{} changes all the time. Leave it out with a .gitignore file.",
            one_line(file)
        ),
        KeepsFailing { said } => format!("Git keeps failing: {}", one_line(said)),
    }
}

fn may_start(sign_in: &GithubSignInStatus, account: AccountState) -> Result<()> {
    anyhow::ensure!(is_open(Some(sign_in), account), NOT_OPEN);
    Ok(())
}

/// Before accounts are open, nobody is sent to a terminal of their own to sign
/// in (UX-SIGN-17). An AI tool is refused before the daemon is asked anything.
async fn open_first(client: &WenlanClient) -> Result<()> {
    if !client.is_the_persons_command() {
        anyhow::ensure!(OPEN, NOT_OPEN);
        return Ok(());
    }
    match (client.github_sign_in().await, client.account().await) {
        (Ok(sign_in), Ok(account)) => may_start(&sign_in, account.state),
        // The steps that follow say what is wrong.
        _ => Ok(()),
    }
}

/// Show the short code, and wait until it is used.
async fn sign_in(client: &WenlanClient) -> Result<GithubSignInStatus> {
    may_start(
        &client.github_sign_in().await?,
        client.account().await?.state,
    )?;
    let mut status = client.github_sign_in_start().await?;
    if let (Some(code), Some(open)) = (&status.code, &status.open) {
        println!("Open {open} and type this code:\n\n    {code}\n\nWaiting. Ctrl-C stops.");
    }
    while status.state == GithubSignInState::Waiting && status.problem.is_none() {
        let pause = status.check_every.unwrap_or(5).clamp(1, 60);
        tokio::time::sleep(Duration::from_secs(pause)).await;
        status = client.github_sign_in_check().await?;
    }
    match (status.state, status.problem) {
        (GithubSignInState::SignedIn, None) => Ok(status),
        (_, Some(GithubSignInProblem::CodeExpired)) => {
            bail!("nobody typed the code in time. Run the command again for a new one")
        }
        (_, Some(GithubSignInProblem::Declined)) => bail!("you said no on GitHub"),
        (_, Some(GithubSignInProblem::Refused)) => {
            bail!("GitHub did not take the sign-in. Try again later")
        }
        _ => bail!("the sign-in was stopped"),
    }
}

/// Sign in when needed, and say who that is. Whether it was needed.
async fn signed_in(client: &WenlanClient) -> Result<bool> {
    let mut status = client.github_sign_in().await?;
    let needed = status.state != GithubSignInState::SignedIn;
    if needed {
        status = sign_in(client).await?;
    }
    println!("{}\n", who(&status));
    Ok(needed)
}

async fn connect(client: &WenlanClient, folder: &Path) -> Result<()> {
    let path = full_path(folder)?;
    let shown = one_line(&path);
    let repository = wenlan_core::repo_wiki::origin_url(Path::new(&path))
        .and_then(|url| wenlan_core::repo_wiki::github_slug(&url))
        .with_context(|| {
            format!(
                "{shown} does not belong to a repository on GitHub. Put it in a private one first, \
                 then run this again"
            )
        })?;
    if signed_in(client).await? {
        library::say_if_it_comes_back(client).await;
    }
    let links = client.linked_vaults().await?.vaults;
    let link = entry(&links, &path);
    let question = question(&shown, &repository, link.is_none());
    if !ask(&question)? {
        println!("Nothing was connected.");
        return Ok(());
    }
    let path = match link {
        Some(link) => link.path.clone(),
        None => {
            client
                .link_vault(&path)
                .await
                .map_err(|error| cannot_link(error, &shown))?;
            path
        }
    };
    client.connect_folder_to_github(&path, true).await?;
    look(client, &path).await
}

/// What the person says yes to.
fn question(folder: &str, repository: &str, new_to_wenlan: bool) -> String {
    let pages = if new_to_wenlan {
        " Its notes become pages in Wenlan."
    } else {
        ""
    };
    format!(
        "Keep {folder} the same as github.com/{}?{pages} Your notes and attachments go to GitHub, \
         with what AI tools change in them.",
        one_line(repository)
    )
}

fn cannot_link(error: anyhow::Error, folder: &str) -> anyhow::Error {
    let code = error.to_string();
    let reason = [
        (
            "linked_vault_is_a_source",
            "Wenlan already reads it as a source. Remove it with `wenlan sources remove` first",
        ),
        (
            "linked_vault_overlaps_pages_folder",
            "it is one of Wenlan's own folders, or overlaps one",
        ),
        (
            "linked_vault_folder_taken",
            "there is a folder of pages with that name already",
        ),
    ]
    .into_iter()
    .find(|(known, _)| code.contains(known));
    match reason {
        Some((_, reason)) => anyhow::anyhow!("{folder} cannot be added: {reason}"),
        None => error,
    }
}

async fn sync(client: &WenlanClient, folder: &Path) -> Result<()> {
    let link = connected(client, folder).await?;
    look(client, &link.path).await
}

/// Look at the folder now, and settle what one answer can settle.
async fn look(client: &WenlanClient, path: &str) -> Result<()> {
    look_with(|may_delete| async move {
        let answer = client.sync_folder_with_github(path, may_delete).await?;
        standing_of(&answer, path)
    })
    .await
}

async fn look_with<F>(bring_together: impl Fn(MayDelete) -> F) -> Result<()>
where
    F: std::future::Future<Output = Result<FolderSyncStatus>>,
{
    println!("Looking at both sides.");
    let mut may_delete = MayDelete::default();
    loop {
        let github = bring_together(may_delete).await?;
        println!("{}", stands(&github, chrono::Utc::now().timestamp()));
        match &github.problem {
            Some(FolderSyncProblem::NotAllowed) => {
                if !waits_for_enter("Pick just this repository there, then press Enter here. ")? {
                    return Ok(());
                }
            }
            Some(FolderSyncProblem::ManyGone { count, on_github }) => {
                // More can go while this waits: then it asks again.
                let (place, yes) = if *on_github {
                    ("here", &mut may_delete.in_folder)
                } else {
                    ("on GitHub", &mut may_delete.on_github)
                };
                if !ask(&format!("Delete these {count} files {place} too?"))? {
                    println!("None was deleted.");
                    return Ok(());
                }
                *yes = *count;
            }
            _ => return Ok(()),
        }
    }
}

/// Whether the person pressed Enter, and did not end the input.
fn waits_for_enter(say: &str) -> Result<bool> {
    print!("{say}");
    std::io::stdout().flush()?;
    Ok(std::io::stdin().lock().read_line(&mut String::new())? > 0)
}

fn ask(question: &str) -> Result<bool> {
    person_says_yes(
        &mut std::io::stdin().lock(),
        &mut std::io::stdout(),
        question,
    )
}

fn standing_of(answer: &LinkedVaultsResponse, path: &str) -> Result<FolderSyncStatus> {
    answer
        .vaults
        .iter()
        .find(|link| link.path == path)
        .and_then(|link| link.github.clone())
        .context("the folder was stopped meanwhile")
}

async fn connected(client: &WenlanClient, folder: &Path) -> Result<LinkedVaultEntry> {
    // One that is gone from the disk can still be stopped.
    let path = full_path(folder).or_else(|error| {
        let given = std::path::absolute(folder)
            .ok()
            .and_then(|path| path.into_os_string().into_string().ok());
        given.ok_or(error)
    })?;
    let links = client.linked_vaults().await?.vaults;
    entry(&links, &path)
        .filter(|link| link.github.is_some())
        .cloned()
        .with_context(|| {
            format!(
                "{} is not connected to GitHub. `wenlan github` lists the folders that are",
                one_line(&path)
            )
        })
}

/// The linked folder at `path`, however the settings spell it.
fn entry<'a>(links: &'a [LinkedVaultEntry], path: &str) -> Option<&'a LinkedVaultEntry> {
    links.iter().find(|link| {
        link.path == path || full_path(Path::new(&link.path)).is_ok_and(|full| full == path)
    })
}

fn full_path(folder: &Path) -> Result<String> {
    let full = std::fs::canonicalize(folder)
        .with_context(|| format!("there is no folder {}", folder.display()))?;
    let text = full
        .into_os_string()
        .into_string()
        .ok()
        .context("the folder's name is not plain text")?;
    Ok(wenlan_core::folder_check::plain_path(text))
}

#[cfg(test)]
#[path = "github_test.rs"]
mod github_test;
