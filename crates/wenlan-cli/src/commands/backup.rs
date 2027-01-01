// SPDX-License-Identifier: Apache-2.0
//! `wenlan backup`: the daily copies Wenlan keeps apart from the library, and
//! `wenlan backup restore` to go back to one. Neither needs the daemon, so
//! both work when a damaged library keeps it from starting.

use std::io::{BufRead, IsTerminal, Write};

use anyhow::{bail, ensure, Result};
use chrono::TimeZone as _;
use wenlan_core::config;
use wenlan_core::data_lock::DaemonDataLock;
use wenlan_core::error::WenlanError;
use wenlan_core::store::backup::{self, Backup, Places};

use super::service;
use crate::output::{print_json, ResolvedFormat};

#[derive(clap::Subcommand)]
pub enum BackupCommand {
    /// Put your library, rules and skills back to a backup. What is there now is kept, so you can undo it.
    Restore {
        /// A backup's name, as `wenlan backup` lists it. Leave it out for the newest daily one.
        name: Option<String>,
    },
}

pub async fn run(
    command: Option<BackupCommand>,
    format: ResolvedFormat,
    quiet: bool,
) -> Result<()> {
    let places = Places::current();
    match command {
        None => {
            let backups = backup::list(&places.backups);
            if quiet {
                return Ok(());
            }
            if format == ResolvedFormat::Json {
                return print_json(&backups);
            }
            print!(
                "{}",
                listed(&backups, backup::last_failure(&places.data).as_deref())
            );
            if !backups.is_empty() {
                println!("They are in {}", places.backups.display());
            }
            Ok(())
        }
        Some(BackupCommand::Restore { name }) => restore(&places, name.as_deref()).await,
    }
}

/// The backup line of `wenlan status`.
pub fn print_status_line() {
    let backups = backup::backups_dir();
    let newest = backup::list(&backups)
        .into_iter()
        .find(|backup| !backup.before_restore);
    let failure = backup::last_failure(&config::data_root());
    let line = match (&newest, &failure) {
        (None, None) => return,
        (Some(newest), None) => format!("last one {}", day(newest.taken_at)),
        (newest, Some(reason)) => format!(
            "the last try failed ({reason}); {}",
            match newest {
                Some(newest) => format!("newest one {}", day(newest.taken_at)),
                None => "none yet".into(),
            }
        ),
    };
    println!("Daily backup: {line}. See them with `wenlan backup`.");
}

pub(super) fn day(at: i64) -> String {
    chrono::Local
        .timestamp_opt(at, 0)
        .earliest()
        .map(|time| time.format("%b %-d, %H:%M").to_string())
        .unwrap_or_else(|| at.to_string())
}

fn counted(count: usize, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

fn memories(count: usize) -> String {
    format!("{count} {}", if count == 1 { "memory" } else { "memories" })
}

fn size(bytes: u64) -> String {
    let mb = bytes.div_ceil(1_000_000);
    if mb < 1_000 {
        format!("{mb} MB")
    } else {
        format!("{:.1} GB", bytes as f64 / 1e9)
    }
}

fn listed(backups: &[Backup], failure: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(reason) = failure {
        out += &format!("The last try made no backup: {reason}. Wenlan keeps trying.\n");
    }
    let (kept, daily): (Vec<_>, Vec<_>) = backups.iter().partition(|backup| backup.before_restore);
    match daily.first() {
        None => {
            out += "No daily backup yet. Wenlan makes the first one about ten minutes after it \
                    starts.\n";
        }
        Some(_) => {
            out += "Daily backups of your library, rules and skills (pages counts archived and \
                    automatic ones too):\n";
        }
    }
    for backup in &daily {
        out += &format!(
            "  {}  {}, {}, {}\n",
            backup.name,
            counted(backup.pages, "page"),
            memories(backup.memories),
            size(backup.bytes)
        );
    }
    if !kept.is_empty() {
        out += "Set aside by a restore. To free the space, delete a folder you no longer need:\n";
    }
    for backup in &kept {
        out += &format!("  {}  {}\n", backup.name, size(backup.bytes));
    }
    if let Some(newest) = daily.first().or(kept.first()) {
        out += &format!(
            "Go back to the newest: wenlan backup restore {}\n",
            newest.name
        );
    }
    out
}

async fn restore(places: &Places, name: Option<&str>) -> Result<()> {
    let backups = backup::list(&places.backups);
    let chosen = match name {
        Some(name) => backups.iter().find(|backup| backup.name == name),
        None => backups.iter().find(|backup| !backup.before_restore),
    };
    let Some(chosen) = chosen else {
        match name {
            Some(name) => bail!("There is no backup named {name}. See them with `wenlan backup`."),
            None => bail!("There is no backup to go back to yet. See why with `wenlan backup`."),
        }
    };
    ensure!(
        super::page_tools::confirm_is_the_persons(
            false,
            std::io::stdin().is_terminal(),
            std::io::stdout().is_terminal()
        ),
        "Only you can go back to a backup. Run `wenlan backup restore {}` in your own terminal.{}",
        chosen.name,
        super::page_tools::opened_by_an_ai_tool()
    );
    println!("{}", question(chosen));
    print!("Go back? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        println!("Nothing changed.");
        return Ok(());
    }

    println!("Checking and copying the backup. This can take a minute.");
    let was_running = service::ask_to_stop().await;
    let outcome = {
        // The daemon may still be letting go, or be between two starts.
        let mut lock = DaemonDataLock::acquire(&places.data, false);
        for _ in 0..300 {
            if lock.is_ok() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            lock = DaemonDataLock::acquire(&places.data, false);
        }
        match lock {
            Ok(_lock) => backup::restore(places, chosen, chrono::Utc::now().timestamp())
                .await
                .map_err(plain),
            Err(_) => Err(anyhow::anyhow!(
                "Wenlan is still running, so nothing changed. Quit it with `wenlan stop`, then \
                 try again."
            )),
        }
    };
    // A restore that stopped part way keeps the daemon from starting; its
    // own message says what to do.
    let mut start_by_hand = None;
    if backup::unfinished(&places.data).is_none() {
        match service::start_again().await {
            Ok(true) => {}
            Ok(false) if was_running => {
                start_by_hand =
                    Some("Wenlan is stopped. Start it again the way you started it.".to_string());
            }
            Ok(false) => {}
            Err(error) => {
                start_by_hand = Some(format!(
                    "Wenlan did not start again ({error:#}). Run `wenlan start`."
                ));
            }
        }
    }
    let done = match outcome {
        Ok(done) => done,
        Err(error) => {
            if let Some(line) = start_by_hand {
                eprintln!("{line}");
            }
            return Err(error);
        }
    };
    let kept = done
        .before_restore
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    println!(
        "Your library is back to {}.\nUndo: wenlan backup restore {kept}",
        when(chosen)
    );
    if done.rules_need_a_new_start {
        println!(
            "A file your tools had before Wenlan may hold a sign-in, so it is in no backup. \
             Wenlan can't read its record of your rules without it. Your rules and skills are back. To \
             share them with your tools again, move the folder {} away, then run `wenlan rules \
             adopt`.",
            places.data.join("rulesync").display()
        );
    }
    if !done.settings_kept {
        println!(
            "Which AI tools are on, and the team rules your projects use, are as they were in \
             that library. Check the tools with `wenlan agents list`."
        );
    }
    if let Some(copy) = &done.team_copy {
        println!(
            "Your team's pages, rules and skills did not go back, so nothing you took back is \
             shared again. The copy from that day is in {}.",
            copy.display()
        );
    }
    if let Some(line) = start_by_hand {
        println!("{line}");
    }
    Ok(())
}

/// The reason alone, without the kind of error in front.
fn plain(error: WenlanError) -> anyhow::Error {
    match error {
        WenlanError::Validation(reason) => anyhow::anyhow!(reason),
        other => other.into(),
    }
}

fn when(backup: &Backup) -> String {
    if backup.before_restore {
        format!("how it was before the restore of {}", day(backup.taken_at))
    } else {
        day(backup.taken_at)
    }
}

fn question(backup: &Backup) -> String {
    let holds = if backup.before_restore {
        String::new()
    } else {
        format!(
            " ({}, {})",
            counted(backup.pages, "page"),
            memories(backup.memories)
        )
    };
    let settings = if backup.before_restore {
        "Which AI tools are on goes back too. Your keys and sign-ins stay as they are."
    } else {
        "Your keys, sign-ins and settings stay as they are."
    };
    format!(
        "Your library, rules and skills go back to {}{holds}.\n\
         What changed since then is taken out, but kept, so you can undo this.\n\
         {settings}",
        when(backup)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_backup(name: &str) -> Backup {
        Backup {
            name: name.into(),
            dir: name.into(),
            taken_at: 1_700_000_000,
            pages: 1,
            memories: 2,
            bytes: 1_500_000_000,
            before_restore: name.starts_with(backup::BEFORE_RESTORE),
        }
    }

    #[test]
    fn the_list_says_what_there_is_and_how_to_go_back() {
        let text = listed(
            &[a_backup("before-restore-x"), a_backup("2023-11-14-120000")],
            None,
        );
        assert_eq!(
            text,
            "Daily backups of your library, rules and skills (pages counts archived and \
             automatic ones too):\n  \
             2023-11-14-120000  1 page, 2 memories, 1.5 GB\n\
             Set aside by a restore. To free the space, delete a folder you no longer need:\n  \
             before-restore-x  1.5 GB\n\
             Go back to the newest: wenlan backup restore 2023-11-14-120000\n"
        );
        let text = listed(&[], Some("not enough free disk space"));
        assert!(text.contains("made no backup: not enough free disk space"));
        assert!(text.contains("No daily backup yet"));
    }
}
