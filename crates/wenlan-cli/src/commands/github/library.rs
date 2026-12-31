// SPDX-License-Identifier: Apache-2.0
//! `wenlan github library`: the whole library in a private repository of the
//! person's own.

use super::*;
use wenlan_types::github_folder::LibraryOnGithub;

pub(super) async fn keep(client: &WenlanClient, repository: Option<String>) -> Result<()> {
    signed_in(client).await?;
    let now = client.library_on_github().await?;
    if let Some(folder) = &now.other_folder {
        bail!(
            "your library already syncs through {}. Stop that first in Settings, under Account",
            one_line(folder)
        );
    }
    if let Some(library) = &now.library {
        let other = repository.filter(|asked| !asked.eq_ignore_ascii_case(&library.repository));
        if other.is_some() {
            bail!(
                "your library is kept in github.com/{}. Stop that first: `wenlan github library \
                 --stop`",
                one_line(&library.repository)
            );
        }
        return look(client).await;
    }
    if let Some(there) = now.suggested.as_deref().filter(|_| now.starting) {
        let other = repository
            .as_deref()
            .filter(|asked| !asked.eq_ignore_ascii_case(there));
        if other.is_some() {
            bail!(
                "your library is on its way to github.com/{}. Stop that first: `wenlan github \
                 library --stop`",
                one_line(there)
            );
        }
        // One that waits for GitHub is tried now.
        if now.problem.is_none() {
            println!("{}", on_its_way(there));
            return Ok(());
        }
    }
    let repository = repository
        .or_else(|| now.suggested.clone())
        .context("GitHub did not say who you are. Sign out, then sign in again")?;
    if !ask(&question(&repository))? {
        println!("{}", declined(&now));
        return Ok(());
    }
    connect(client, &repository).await
}

pub(super) fn declined(now: &LibraryOnGithub) -> String {
    match now.suggested.as_deref().filter(|_| now.starting) {
        Some(repository) => format!(
            "Nothing was changed. Your library is still on its way to github.com/{}. \
             `wenlan github library --stop` ends that.",
            one_line(repository)
        ),
        None => "Nothing was connected.".into(),
    }
}

/// What the person says yes to.
fn question(repository: &str) -> String {
    format!(
        "Keep your whole library in github.com/{}? Your pages and memories go to that private \
         repository, with what AI tools change in them, and your other computers get them from \
         there.",
        one_line(repository)
    )
}

async fn connect(client: &WenlanClient, repository: &str) -> Result<()> {
    println!("Bringing your library and GitHub together. The first time can take a while.");
    loop {
        let answer = client.keep_library_on_github(repository).await?;
        match (&answer.problem, &answer.library) {
            (Some(FolderSyncProblem::NotAllowed), _) => {
                println!("{}", to_do(repository, &answer));
                if !waits_for_enter("Then press Enter here. ")? {
                    return Ok(());
                }
            }
            (Some(problem), _) => bail!("{}", why(problem, repository)),
            (None, Some(library)) => {
                println!("{}", stands(library, chrono::Utc::now().timestamp()));
                return Ok(());
            }
            (None, None) => bail!("your library was stopped meanwhile"),
        }
    }
}

/// GitHub gives the same answer for a repository that is not there and one
/// Wenlan may not use, so this says both steps.
fn to_do(repository: &str, answer: &LibraryOnGithub) -> String {
    format!(
        "Wenlan cannot use github.com/{} yet.\n  1. If it is not there, make it, private and \
         empty: {}\n  2. Let Wenlan use just that one: {}",
        one_line(repository),
        answer.create,
        answer.allow
    )
}

fn on_its_way(repository: &str) -> String {
    format!(
        "Your library is on its way to github.com/{}. See how it stands: `wenlan github`",
        one_line(repository)
    )
}

/// Signing in again brings the library back to where it was by itself.
pub(super) async fn say_if_it_comes_back(client: &WenlanClient) {
    let Ok(now) = client.library_on_github().await else {
        return;
    };
    if let Some(library) = &now.library {
        println!(
            "Your library syncs with github.com/{} again.",
            one_line(&library.repository)
        );
    } else if let Some(Coming {
        repository,
        problem,
        tries_again,
    }) = Coming::of(now)
    {
        match problem {
            None => println!("{}", on_its_way(&repository)),
            Some(problem) => println!(
                "Your library is not back in github.com/{} yet. {}",
                one_line(&repository),
                if tries_again {
                    TRIES_AGAIN.into()
                } else {
                    why_not_there(&problem, &repository)
                }
            ),
        }
    }
}

/// Why the library did not get there, and what the person can do. Connecting
/// it again starts from what GitHub has, so nothing is asked about deleting.
pub(super) fn why_not_there(problem: &FolderSyncProblem, repository: &str) -> String {
    let again = "`wenlan github library` starts again from what GitHub has.";
    match problem {
        FolderSyncProblem::TakenBackOnGithub => {
            format!("Something was taken back on GitHub, so nothing was sent. {again}")
        }
        FolderSyncProblem::ManyGone { count, on_github } => {
            let place = if *on_github { "on GitHub" } else { "here" };
            format!("{count} files are gone {place} at once, so none was deleted. {again}")
        }
        _ => format!(
            "{} `wenlan github library` tries again.",
            why(problem, repository)
        ),
    }
}

/// A library that is not on GitHub yet: on its way, or why it did not get
/// there.
#[derive(Serialize)]
pub(super) struct Coming {
    pub(super) repository: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) problem: Option<FolderSyncProblem>,
    /// GitHub did not answer, and Wenlan goes on trying.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) tries_again: bool,
}

pub(super) const TRIES_AGAIN: &str = "GitHub could not be reached. Wenlan tries again by itself.";

impl Coming {
    pub(super) fn of(now: LibraryOnGithub) -> Option<Self> {
        let coming = now.library.is_none() && (now.starting || now.problem.is_some());
        Some(Self {
            repository: now.suggested.filter(|_| coming)?,
            tries_again: now.starting && now.problem.is_some(),
            problem: now.problem,
        })
    }
}

async fn look(client: &WenlanClient) -> Result<()> {
    look_with(|may_delete| async move {
        let answer = client.sync_library_with_github(may_delete).await?;
        answer.library.context("your library was stopped meanwhile")
    })
    .await
}

pub(super) async fn stop(client: &WenlanClient) -> Result<()> {
    let now = client.library_on_github().await?;
    if now.other_folder.is_some() {
        bail!("your library is not kept on GitHub");
    }
    // Also while the first time is still under way and it is not kept there
    // yet.
    let stopped = client.stop_syncing_library().await;
    if now.library.is_none() {
        stopped.context("your library is not kept on GitHub")?;
    } else {
        stopped?;
    }
    println!("Stopped. Your pages stay here, and on GitHub what is there already.");
    Ok(())
}

#[cfg(test)]
mod library_test {
    use super::*;

    #[test]
    fn ux_sign_9_the_question_and_the_steps_name_the_repository() {
        let asked = question("alex/wenlan");
        for part in [
            "whole library",
            "github.com/alex/wenlan",
            "private",
            "AI tools",
        ] {
            assert!(asked.contains(part), "{part}: {asked}");
        }
        let answer = LibraryOnGithub {
            suggested: None,
            create: "https://github.com/new".into(),
            allow: ALLOW_PAGE.into(),
            library: None,
            starting: false,
            other_folder: None,
            problem: Some(FolderSyncProblem::NotAllowed),
        };
        let steps = to_do("alex/wenlan\u{1b}[2J", &answer);
        assert!(steps.contains("https://github.com/new") && steps.contains(ALLOW_PAGE));
        assert!(!steps.contains('\u{1b}'), "{steps:?}");
    }
}
