// SPDX-License-Identifier: Apache-2.0
//! `wenlan account`: the person's Wenlan account. Signing in and out is
//! `wenlan github sign-in` and `sign-out`; the daemon does the rest.

use anyhow::{bail, Context, Result};
use wenlan_types::account::{AccountComputer, AccountState, AccountStatus};

use super::skills::{one_line, only_the_person, person_says_yes};
use crate::client::WenlanClient;
use crate::output::ResolvedFormat;

#[derive(clap::Subcommand, Debug)]
pub enum AccountCommand {
    /// Show how you sign in, where your library is and your computers (the
    /// default).
    Status,
    /// Sign another of your computers out. Its pages stay on it.
    Remove {
        /// The computer's name, as `wenlan account` shows it.
        computer: String,
    },
    /// Delete your Wenlan account. Your pages stay on your computers and in
    /// your own GitHub.
    Delete,
}

/// Whether Wenlan's account service is live, for who may not ask the daemon.
pub(super) const OPEN: bool = false;
/// Said while Wenlan's account service is not live (UX-SIGN-17).
pub(super) const NOT_OPEN: &str =
    "Signing in to Wenlan is not open yet. It comes in a later version.";
const THE_PERSONS: &str = "see or change your Wenlan account";
const DAY_MS: i64 = 86_400_000;

pub async fn run(
    client: &WenlanClient,
    command: Option<AccountCommand>,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    match command.unwrap_or(AccountCommand::Status) {
        AccountCommand::Status => {
            if !client.is_the_persons_command() {
                anyhow::bail!(
                    "only the person can see their account. `wenlan github` says how their library \
                     stands.{}",
                    super::page_tools::opened_by_an_ai_tool()
                );
            }
            let account = client.account().await?;
            match format {
                _ if quiet => Ok(()),
                ResolvedFormat::Json => crate::output::print_json(&account),
                ResolvedFormat::Table => {
                    print!(
                        "{}",
                        for_a_person(&account, chrono::Utc::now().timestamp_millis())
                    );
                    Ok(())
                }
            }
        }
        AccountCommand::Remove { computer } => {
            only_the_person(client, THE_PERSONS, "wenlan account remove")?;
            let account = client.account().await?;
            let found = one_of(&account, &computer)?;
            let name = one_line(&found.name);
            if ask(&format!(
                "Sign {name} out? It stops syncing the next time it is online, and its pages stay \
                 on it."
            ))? {
                client.remove_account_computer(&found.id).await?;
                println!("{name} is signed out.");
            }
            Ok(())
        }
        AccountCommand::Delete => {
            only_the_person(client, THE_PERSONS, "wenlan account delete")?;
            signed_in(&client.account().await?)?;
            if ask(
                "Delete your Wenlan account? All your computers are signed out and stop syncing. \
                 It forgets how you sign in, where your library is and your computers, and cannot \
                 be undone. Your pages stay on your computers and in your own GitHub.",
            )? {
                client.delete_account().await?;
                println!("Your Wenlan account is deleted.");
            }
            Ok(())
        }
    }
}

fn ask(question: &str) -> Result<bool> {
    let yes = person_says_yes(
        &mut std::io::stdin().lock(),
        &mut std::io::stdout(),
        question,
    )?;
    if !yes {
        println!("Nothing was changed.");
    }
    Ok(yes)
}

fn signed_in(account: &AccountStatus) -> Result<()> {
    if account.state == AccountState::SignedIn {
        return Ok(());
    }
    bail!("{}", not_signed_in(account.state));
}

fn not_signed_in(state: AccountState) -> &'static str {
    match state {
        AccountState::Off => NOT_OPEN,
        AccountState::RemovedElsewhere => {
            "You signed this computer out from another one. Its pages are still here. `wenlan \
             github sign-in` signs in again."
        }
        AccountState::SignInAgain => {
            "Sign in again to see your computers: `wenlan github sign-in`. Syncing goes on \
             meanwhile."
        }
        _ => "You are not signed in to Wenlan. `wenlan github sign-in` signs you in.",
    }
}

fn one_of<'a>(account: &'a AccountStatus, name: &str) -> Result<&'a AccountComputer> {
    signed_in(account)?;
    let named = |computer: &&AccountComputer| computer.name == name || computer.id == name;
    let mut found = account.computers.iter().filter(named);
    let computer = found
        .next()
        .context("none of your computers has that name. `wenlan account` lists them")?;
    if found.next().is_some() {
        let ids: Vec<&str> = account
            .computers
            .iter()
            .filter(named)
            .map(|computer| computer.id.as_str())
            .collect();
        bail!(
            "more than one of your computers has that name. Say which: {}",
            ids.join(", ")
        );
    }
    if computer.here {
        bail!("that is this computer. `wenlan github sign-out` signs it out");
    }
    Ok(computer)
}

fn for_a_person(account: &AccountStatus, now: i64) -> String {
    if account.state != AccountState::SignedIn {
        return format!("{}\n", not_signed_in(account.state));
    }
    let with: Vec<String> = account
        .sign_ins
        .iter()
        .map(|sign_in| {
            let provider = match sign_in.provider.as_str() {
                "github" => "GitHub",
                other => other,
            };
            format!("{} as {}", one_line(provider), one_line(&sign_in.login))
        })
        .collect();
    let mut out = format!("Signed in to Wenlan with {}.\n", with.join(" and "));
    if let Some(place) = &account.library {
        out.push_str(&format!(
            "Your library is in {}.\n",
            one_line(&place.replacen("github:", "github.com/", 1))
        ));
    }
    out.push_str("\nYour computers\n");
    for computer in &account.computers {
        let when = match (now.saturating_sub(computer.seen_at)).max(0) / DAY_MS {
            _ if computer.here => "this one".to_owned(),
            0 | 1 => "used lately".to_owned(),
            days => format!("last used {days} days ago"),
        };
        out.push_str(&format!("  {}, {when}\n", one_line(&computer.name)));
    }
    out
}

#[cfg(test)]
mod account_test {
    use super::*;
    use wenlan_types::account::AccountSignIn;

    fn computer(id: &str, name: &str, here: bool, days: i64) -> AccountComputer {
        AccountComputer {
            id: id.into(),
            name: name.into(),
            here,
            seen_at: (100 - days) * DAY_MS,
        }
    }

    fn account(computers: Vec<AccountComputer>) -> AccountStatus {
        AccountStatus {
            state: AccountState::SignedIn,
            sign_ins: vec![AccountSignIn {
                provider: "github".into(),
                login: "alex".into(),
            }],
            library: Some("github:alex/wenlan".into()),
            computers,
        }
    }

    #[test]
    fn ux_sign_10_the_account_says_who_where_and_which_computers() {
        let account = account(vec![
            computer("a", "MacBook", true, 0),
            computer("b", "Windows\u{1b}[2J PC", false, 9),
        ]);
        let said = for_a_person(&account, 100 * DAY_MS);
        for part in [
            "with GitHub as alex.",
            "github.com/alex/wenlan",
            "MacBook, this one",
            "last used 9 days ago",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert!(!said.contains('\u{1b}'));
        let removed = AccountStatus {
            state: AccountState::RemovedElsewhere,
            ..AccountStatus::default()
        };
        assert!(for_a_person(&removed, 0).contains("pages are still here"));
    }

    #[test]
    fn removing_names_exactly_one_other_computer() {
        let account = account(vec![
            computer("a", "MacBook", true, 0),
            computer("b", "PC", false, 0),
            computer("c", "PC", false, 0),
            computer("d", "Mini", false, 0),
        ]);
        assert_eq!(one_of(&account, "Mini").unwrap().id, "d");
        assert_eq!(one_of(&account, "c").unwrap().id, "c");
        for (name, why) in [
            ("PC", "b, c"),
            ("MacBook", "sign-out"),
            ("Old", "lists them"),
        ] {
            let error = one_of(&account, name).unwrap_err().to_string();
            assert!(error.contains(why), "{name}: {error}");
        }
        let signed_out = AccountStatus::default();
        assert!(one_of(&signed_out, "Mini").is_err());
    }
}
