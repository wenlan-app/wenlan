// SPDX-License-Identifier: Apache-2.0
//! `wenlan team skills` — on the computer that hosts a team, its owner
//! shares their own skills with the team (UX-SKILL-SHARE-1): `shared`
//! lists them (and teammates' offered changes), `share` shares one (or its
//! new version) after one yes, `unshare` stops sharing one, and `decide`
//! accepts a teammate's offered change or sets it aside. Only the person at
//! their own terminal. On a teammate's computer, `offer` sends the team's
//! owner a change to a shared skill (UX-SKILL-SHARE-4); an AI tool may
//! offer too, and the owner still decides.

use std::collections::BTreeMap;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Result};
use clap::Subcommand;
use wenlan_types::team::{
    TeamProjectSkillFile, TeamSkillHostOffer, TeamSkillOfferAnswer, TeamSkillOfferCode,
    TeamSkillOfferOutcome, TeamSkillOfferRequest, TeamSkillShareAnswer, TeamSkillTeammateChange,
    TeamSkillsShared,
};

use crate::client::WenlanClient;
use crate::commands::page_tools::opened_by_an_ai_tool;
use crate::commands::skills::{one_line, person_says_yes, NEEDS_A_TERMINAL};
use crate::output::{print_json, ResolvedFormat};
use wenlan_core::skill_registry::printable;

const EVERYONE: &str = "everyone";

#[derive(Subcommand)]
pub enum TeamSkillsCmd {
    /// List the skills you share with the team, and where.
    Shared,
    /// Share one of your skills with the team, after you type yes. Sharing
    /// it again sends the team your current copy.
    #[command(group(
        clap::ArgGroup::new("place").required(true).args(["everywhere", "space"])
    ))]
    Share {
        /// The skill's name, as `wenlan skills list` shows it.
        #[arg(value_name = "SKILL")]
        skill: String,
        /// Share it with the whole team, in every project.
        #[arg(long)]
        everywhere: bool,
        /// Share it in one team Space only.
        #[arg(long, value_name = "NAME")]
        space: Option<String>,
    },
    /// Stop sharing one skill with the team, after you type yes. Your own
    /// copy stays as it is.
    Unshare {
        #[arg(value_name = "SKILL")]
        skill: String,
    },
    /// On a teammate's computer: offer the team's owner a change to a skill
    /// the team shares; the owner decides. Your copy is your own skill of
    /// that name, else the team's copy you changed in an AI tool's skills
    /// folder, else the folder you name with --from. Or take back your offer
    /// while it waits, with --withdraw.
    #[command(group(
        clap::ArgGroup::new("offer").required(true).args(["skill", "withdraw"])
    ))]
    Offer {
        /// The team skill's name, as `wenlan team rules received` lists it.
        #[arg(value_name = "SKILL", conflicts_with = "withdraw")]
        skill: Option<String>,
        /// The folder that holds your changed copy (its SKILL.md and other
        /// files).
        #[arg(long, value_name = "FOLDER", conflicts_with = "withdraw")]
        from: Option<PathBuf>,
        /// The team's name or address; needed when you are on more than one team.
        #[arg(long, value_name = "NAME")]
        team: Option<String>,
        /// Take back your offer with this ID while it waits (see the IDs with
        /// `wenlan team rules received`).
        #[arg(long, value_name = "ID")]
        withdraw: Option<String>,
    },
    /// On the computer that hosts the team: show a teammate's offered
    /// change to a shared skill, then accept it or set it aside (not now)
    /// after you type yes.
    #[command(group(
        clap::ArgGroup::new("answer").required(true).args(["accept", "not_now"])
    ))]
    Decide {
        /// The offer's ID, from `wenlan team skills shared`.
        id: String,
        /// Make the offered copy the team's copy.
        #[arg(long)]
        accept: bool,
        /// Keep the team's copy and set the offer aside.
        #[arg(long = "not-now")]
        not_now: bool,
    },
}

impl TeamSkillsCmd {
    /// `offer` may come from an AI tool: it changes nothing until the team's
    /// owner accepts, and the owner sees that the AI tool sent it.
    pub fn open_to_ai_tools(&self) -> bool {
        matches!(self, Self::Offer { .. })
    }

    /// The list and an offer: what a command an AI tool runs may do, though
    /// it gave no name.
    pub fn changes_nothing_yet(&self) -> bool {
        self.open_to_ai_tools() || matches!(self, Self::Shared)
    }

    /// Preflight before the CLI contacts the daemon.
    pub fn require_person(&self, is_ai_caller: bool) -> Result<()> {
        if self.open_to_ai_tools() {
            return Ok(());
        }
        ensure!(
            !is_ai_caller,
            "Only you can share skills with the team. Run this from your own terminal outside an AI session.{}",
            opened_by_an_ai_tool()
        );
        ensure!(
            matches!(self, Self::Shared)
                || (io::stdin().is_terminal() && io::stdout().is_terminal()),
            "{NEEDS_A_TERMINAL}"
        );
        Ok(())
    }
}

pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    command: TeamSkillsCmd,
) -> Result<()> {
    match command {
        TeamSkillsCmd::Shared => {
            let shared = client.team_skills_shared().await?;
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&shared)?,
                    ResolvedFormat::Table => print!("{}", describe_shared(&shared)),
                }
            }
            Ok(())
        }
        TeamSkillsCmd::Share {
            skill,
            everywhere,
            space,
        } => {
            let space = if everywhere {
                EVERYONE.to_string()
            } else {
                space.unwrap_or_else(|| EVERYONE.to_string())
            };
            // A team's copy that holds a teammate's accepted change is
            // replaced only after the person says yes to that.
            let teammate = client.team_skills_shared().await.ok().and_then(|shared| {
                shared
                    .skills
                    .into_iter()
                    .find(|row| row.name == skill)
                    .and_then(|row| row.teammate_change)
            });
            let question = share_question(&skill, &space, teammate.as_ref());
            if !person_says_yes(&mut io::stdin().lock(), &mut io::stdout(), &question)? {
                println!("Nothing changed.");
                return Ok(());
            }
            let answer = client
                .team_skills_share(&skill, Some(&space), teammate.is_some())
                .await?;
            finish(format, &answer)
        }
        TeamSkillsCmd::Unshare { skill } => {
            let question = format!(
                "Stop sharing \"{}\" with the team? Teammates no longer get it. Your own copy stays as it is.",
                one_line(&skill)
            );
            if !person_says_yes(&mut io::stdin().lock(), &mut io::stdout(), &question)? {
                println!("Nothing changed.");
                return Ok(());
            }
            let answer = client.team_skills_share(&skill, None, false).await?;
            finish(format, &answer)
        }
        TeamSkillsCmd::Offer {
            withdraw: Some(id),
            team,
            ..
        } => {
            let answer = client.team_skills_withdraw_offer(&id, team).await?;
            finish_offer(format, quiet, &answer, None)
        }
        TeamSkillsCmd::Offer {
            skill: Some(skill),
            from,
            team,
            withdraw: None,
        } => {
            let files = from.as_deref().map(read_folder).transpose()?;
            let again = offer_command(&skill, from.as_deref(), team.as_deref());
            let answer = client
                .team_skills_offer(TeamSkillOfferRequest {
                    team,
                    name: skill,
                    files,
                })
                .await?;
            finish_offer(format, quiet, &answer, Some(&again))
        }
        TeamSkillsCmd::Offer { .. } => {
            bail!("Name the skill: wenlan team skills offer SKILL")
        }
        TeamSkillsCmd::Decide {
            id,
            accept,
            not_now: _,
        } => {
            let shared = client.team_skills_shared().await?;
            let Some(offer) = shared.offers.iter().find(|offer| offer.id == id) else {
                bail!("No change with that ID is waiting. See the waiting changes with: wenlan team skills shared");
            };
            print!("{}", describe_offer_change(offer));
            if accept && offer.stale {
                bail!("{}", stale_note(offer));
            }
            let question = if accept {
                format!(
                    "Make this the team's copy of \"{}\"? Teammates get it at their next sync.",
                    one_line(&offer.name)
                )
            } else {
                "Set this change aside? The team's copy stays as it is.".to_string()
            };
            if !person_says_yes(&mut io::stdin().lock(), &mut io::stdout(), &question)? {
                println!("Nothing changed.");
                return Ok(());
            }
            let decided = client.team_skills_decide(&id, accept).await?;
            match format {
                ResolvedFormat::Json => print_json(&decided)?,
                ResolvedFormat::Table if decided.accepted => println!(
                    "Accepted. The team's copy of \"{}\" is the offered one; teammates get it at their next sync. Your own skill stays as it is.",
                    one_line(&decided.name)
                ),
                ResolvedFormat::Table => {
                    println!("Set aside. The team's copy stays as it was.")
                }
            }
            Ok(())
        }
    }
}

/// Every file in `folder` (by its path inside it, with `/`), as the
/// person's skills list reads a folder: hidden files and folders are left
/// out, and a link is refused.
fn read_folder(folder: &Path) -> Result<Vec<TeamProjectSkillFile>> {
    let mut files = BTreeMap::new();
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(directory) = waiting.pop() {
        let entries = std::fs::read_dir(&directory)
            .map_err(|error| anyhow::anyhow!("Cannot read {}: {error}", directory.display()))?;
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                bail!("A file name in {} is not plain text, so nothing was sent. Rename it, then offer it again.", directory.display());
            };
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                bail!("{} is a link, so nothing was sent. Put the file itself there, then offer it again.", path.display());
            }
            if kind.is_dir() {
                waiting.push(path);
                continue;
            }
            let relative = path
                .strip_prefix(folder)
                .ok()
                .and_then(|relative| {
                    relative
                        .components()
                        .map(|part| part.as_os_str().to_str())
                        .collect::<Option<Vec<_>>>()
                })
                .map(|parts| parts.join("/"))
                .unwrap_or_default();
            let Ok(text) = String::from_utf8(std::fs::read(&path)?) else {
                bail!("{} is not text, so nothing was sent. Only text skills (.md and .txt files) can be offered; take it out, then offer it again.", path.display());
            };
            files.insert(
                relative.clone(),
                TeamProjectSkillFile {
                    path: relative,
                    text,
                },
            );
        }
    }
    if files.is_empty() {
        bail!("{} holds no files, so nothing was sent. Name the folder that holds the skill's SKILL.md.", folder.display());
    }
    Ok(files.into_values().collect())
}

/// The command that offers the same change again.
fn offer_command(skill: &str, from: Option<&Path>, team: Option<&str>) -> String {
    let quoted = |text: &str| {
        let text = one_line(text);
        if text.is_empty() || text.contains(char::is_whitespace) {
            format!("\"{}\"", text.replace('"', "\\\""))
        } else {
            text
        }
    };
    let mut out = format!("wenlan team skills offer {}", quoted(skill));
    if let Some(from) = from {
        out.push_str(&format!(" --from {}", quoted(&from.display().to_string())));
    }
    if let Some(team) = team {
        out.push_str(&format!(" --team {}", quoted(team)));
    }
    out
}

/// Prints what happened to an offer, or fails with the refusal and its
/// next step.
fn finish_offer(
    format: ResolvedFormat,
    quiet: bool,
    answer: &TeamSkillOfferAnswer,
    again: Option<&str>,
) -> Result<()> {
    if let TeamSkillOfferOutcome::Refused { .. } = &answer.outcome {
        if format == ResolvedFormat::Json && !quiet {
            print_json(answer)?;
        }
        bail!("{}", describe_offer(answer, again));
    }
    if !quiet {
        match format {
            ResolvedFormat::Json => print_json(answer)?,
            ResolvedFormat::Table => print!("{}", describe_offer(answer, again)),
        }
    }
    Ok(())
}

/// What a skill offer (or taking one back) did, in plain words, ending
/// with the person's own next step. `wenlan team rules received` is the
/// person's own, so an AI tool's next step never needs it.
fn describe_offer(answer: &TeamSkillOfferAnswer, again: Option<&str>) -> String {
    let owner = match &answer.team {
        Some(team) => format!("{}'s owner", one_line(team)),
        None => "The team's owner".to_string(),
    };
    let withdrawing = again.is_none();
    let again = again.unwrap_or("wenlan team skills offer SKILL");
    match &answer.outcome {
        TeamSkillOfferOutcome::Sent { id, .. } => format!(
            "Sent. {owner} decides; once accepted it reaches your AI tools with the team's skills.\nTake it back while it waits with: wenlan team skills offer --withdraw {}\n",
            one_line(id)
        ),
        TeamSkillOfferOutcome::Withdrawn { .. } => {
            "Taken back. The team's skill stays as it was.\n".to_string()
        }
        TeamSkillOfferOutcome::Refused { code, error, current_files } => match code {
            TeamSkillOfferCode::NotFound if withdrawing && answer.by_ai_tool => {
                "No offer with that ID is waiting, so nothing changed. Use the ID printed when the offer was sent.".to_string()
            }
            TeamSkillOfferCode::NotFound if withdrawing => {
                "No skill offer of yours with that ID is waiting, so nothing changed. See your offers with: wenlan team rules received".to_string()
            }
            TeamSkillOfferCode::NotFound if answer.by_ai_tool => "The team shares no skill of that name that this person receives, so nothing was sent. Use the name of a skill the team shares.".to_string(),
            TeamSkillOfferCode::NotFound => "The team shares no skill of that name that you receive, so nothing was sent. See the team's skills you receive with: wenlan team rules received".to_string(),
            TeamSkillOfferCode::Stale => {
                let mut out = "The team's copy changed since this computer received it, so nothing was sent. Make your change on the team's copy as it is now, then offer it again.".to_string();
                match current_files.as_ref().and_then(|files| files.iter().find(|file| file.path == "SKILL.md")) {
                    Some(file) => out.push_str(&format!(" Its SKILL.md now:\n\n{}", printable(&file.text))),
                    None if !answer.by_ai_tool => out.push_str(" Read it with: wenlan team rules received"),
                    None => {}
                }
                out
            }
            _ if withdrawing => one_line(error),
            _ => format!("{}\nOffer it again with: {again}", one_line(error)),
        },
    }
}

/// Who offers a change, and where it stands.
fn who_offers(offer: &TeamSkillHostOffer) -> String {
    if offer.by_owner {
        return "Your change".to_string();
    }
    match (offer.author_name.as_deref(), offer.by_ai_tool) {
        (Some(name), true) => format!("{}'s AI tool offers a change", one_line(name)),
        (Some(name), false) => format!("{} offers a change", one_line(name)),
        (None, true) => "A teammate's AI tool offers a change".to_string(),
        (None, false) => "A teammate offers a change".to_string(),
    }
}

/// Why a stale offer cannot be accepted, and what to do instead.
fn stale_note(offer: &TeamSkillHostOffer) -> String {
    if offer.not_shared {
        return format!(
            "\"{}\" is no longer shared with the team, so this change can't be accepted: choose Not now to clear it.",
            one_line(&offer.name)
        );
    }
    if offer.by_owner {
        return "The team's copy changed after you made this change: choose Not now and share your copy again.".to_string();
    }
    match offer.author_name.as_deref() {
        Some(name) => format!("The team's copy changed after this was offered: choose Not now and ask {} to offer again.", one_line(name)),
        None => "The team's copy changed after this was offered: choose Not now and ask the teammate to offer again.".to_string(),
    }
}

/// One offered change: who, which skill and where, then each file before
/// and after.
fn describe_offer_change(offer: &TeamSkillHostOffer) -> String {
    let mut out = format!(
        "{}  {} to \"{}\" · {}  {}\n",
        one_line(&offer.id),
        who_offers(offer),
        one_line(&offer.name),
        place(&offer.space),
        one_line(&offer.offered_at)
    );
    let indented = |out: &mut String, text: &str| {
        for line in printable(text).lines() {
            out.push_str("      ");
            out.push_str(line);
            out.push('\n');
        }
    };
    for change in &offer.changes {
        let what = match (change.before.is_empty(), change.after.is_empty()) {
            (true, _) => " (new)",
            (_, true) => " (taken away)",
            _ => "",
        };
        out.push_str(&format!("  {}{what}\n", one_line(&change.path)));
        if !change.before.is_empty() {
            out.push_str("    Before:\n");
            indented(&mut out, &change.before);
        }
        if !change.after.is_empty() {
            out.push_str("    After:\n");
            indented(&mut out, &change.after);
        }
    }
    out
}

/// "a change from Amy", "a change from Amy's AI tool", or a teammate's.
fn teammate_words(change: &TeamSkillTeammateChange) -> String {
    match (change.author_name.as_deref(), change.by_ai_tool) {
        (Some(name), true) => format!("a change from {}'s AI tool", one_line(name)),
        (Some(name), false) => format!("a change from {}", one_line(name)),
        (None, true) => "a change from a teammate's AI tool".to_string(),
        (None, false) => "a teammate's change".to_string(),
    }
}

/// " on 2026-12-10", from the time the owner accepted it.
fn accepted_on(change: &TeamSkillTeammateChange) -> String {
    change
        .accepted_at
        .get(..10)
        .filter(|day| {
            day.bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'-')
        })
        .map(|day| format!(" on {day}"))
        .unwrap_or_default()
}

/// The one question `share` asks: over a teammate's accepted change it
/// asks to replace it.
fn share_question(skill: &str, space: &str, teammate: Option<&TeamSkillTeammateChange>) -> String {
    match teammate {
        Some(change) => format!(
            "Replace the team's copy of \"{}\" {} with your own copy? It has {} you accepted{}, and teammates lose it at their next sync. This can't be undone.",
            one_line(skill),
            place(space),
            teammate_words(change),
            accepted_on(change)
        ),
        None => format!(
            "Share your skill \"{}\" with the team {}? Teammates get it right away, with no review step. Your own copy stays as it is.",
            one_line(skill),
            place(space)
        ),
    }
}

fn finish(format: ResolvedFormat, answer: &TeamSkillShareAnswer) -> Result<()> {
    match format {
        ResolvedFormat::Json => print_json(answer)?,
        ResolvedFormat::Table => println!("{}", describe_answer(answer)),
    }
    Ok(())
}

/// `everywhere`, or `in "Space"`.
fn place(space: &str) -> String {
    if space == EVERYONE {
        "everywhere".into()
    } else {
        format!("in \"{}\"", one_line(space))
    }
}

fn describe_answer(answer: &TeamSkillShareAnswer) -> String {
    let name = one_line(&answer.name);
    let place = place(&answer.space);
    match answer.outcome.as_str() {
        "shared" => format!("Shared \"{name}\" with the team {place}."),
        "updated" => format!("Sent your current copy of \"{name}\" to the team {place}."),
        "unchanged" => format!("The team's copy of \"{name}\" {place} is already your current copy."),
        "stopped" => format!(
            "Stopped sharing \"{name}\" with the team. To share it again: wenlan team skills share {name} {}",
            if answer.space == EVERYONE {
                "--everywhere".to_string()
            } else {
                format!("--space \"{}\"", one_line(&answer.space))
            }
        ),
        other => format!("\"{name}\": {}", one_line(other)),
    }
}

fn describe_shared(shared: &TeamSkillsShared) -> String {
    let mut out = format!("Team: {}\n", one_line(&shared.team));
    if !shared.offers.is_empty() {
        out.push_str("\nChanges teammates offer:\n");
        for offer in &shared.offers {
            out.push_str(&describe_offer_change(offer));
            if offer.stale {
                out.push_str(&format!("  {}\n", stale_note(offer)));
            }
        }
        out.push_str("Answer one with: wenlan team skills decide ID --accept (or --not-now)\n");
    }
    if shared.skills.is_empty() {
        out.push_str(
            "You share no skills with the team. Share one: wenlan team skills share <skill> --everywhere\n",
        );
        return out;
    }
    for skill in &shared.skills {
        let name = one_line(&skill.name);
        out.push_str(&format!("\n{name} · {}\n", place(&skill.space)));
        let again = format!(
            "wenlan team skills share {name} {}",
            if skill.space == EVERYONE {
                "--everywhere".to_string()
            } else {
                format!("--space \"{}\"", one_line(&skill.space))
            }
        );
        if let Some(change) = skill.teammate_change.as_ref().filter(|_| !skill.not_held) {
            out.push_str(&format!(
                "  The team's copy has {} you accepted{}, so it differs from your own skill. Your own skill stays as it is. To replace the team's copy with yours: {again} (it asks first).\n",
                teammate_words(change),
                accepted_on(change)
            ));
        } else if skill.not_held {
            out.push_str(&format!(
                "  You no longer have this skill; teammates still get the team's copy. Stop sharing it: wenlan team skills unshare {name}\n"
            ));
        } else if skill.changed_since_shared {
            out.push_str(&format!(
                "  Changed since shared: run {again} to update the team's copy.\n"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use wenlan_types::team::TeamSkillsSharedRow;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: TeamSkillsCmd,
    }

    fn row(name: &str, space: &str, changed: bool) -> TeamSkillsSharedRow {
        TeamSkillsSharedRow {
            name: name.into(),
            space: space.into(),
            revision: "a".repeat(64),
            approved_at: None,
            changed_since_shared: changed,
            not_held: false,
            teammate_change: None,
        }
    }

    /// `share` needs a place; `--everywhere` and `--space` are one choice;
    /// an AI tool is refused before the daemon.
    #[test]
    fn ux_skill_share_1_share_parses_its_place_and_refuses_an_ai_tool() {
        let cli = Cli::try_parse_from(["t", "share", "ship", "--everywhere"]).unwrap();
        assert!(matches!(
            &cli.command,
            TeamSkillsCmd::Share { skill, everywhere: true, space: None } if skill == "ship"
        ));
        assert!(cli.command.require_person(true).is_err());
        let cli = Cli::try_parse_from(["t", "share", "ship", "--space", "Roadmap"]).unwrap();
        assert!(matches!(
            &cli.command,
            TeamSkillsCmd::Share { space: Some(space), everywhere: false, .. } if space == "Roadmap"
        ));
        assert!(Cli::try_parse_from(["t", "share", "ship"]).is_err());
        assert!(
            Cli::try_parse_from(["t", "share", "ship", "--everywhere", "--space", "Roadmap"])
                .is_err()
        );
        let cli = Cli::try_parse_from(["t", "unshare", "ship"]).unwrap();
        assert!(cli.command.require_person(true).is_err());
        let cli = Cli::try_parse_from(["t", "shared"]).unwrap();
        assert!(cli.command.require_person(true).is_err());
        assert!(cli.command.require_person(false).is_ok());
    }

    /// `shared` says where each skill is shared, and for a copy changed in
    /// an AI tool's folder, the command that updates the team's copy.
    #[test]
    fn ux_skill_share_1_shared_says_where_and_what_changed() {
        let shared = TeamSkillsShared {
            team: "Acme".into(),
            skills: vec![row("review", "Roadmap", false), row("ship", EVERYONE, true)],
            offers: Vec::new(),
        };
        assert_eq!(
            describe_shared(&shared),
            "Team: Acme\n\nreview · in \"Roadmap\"\n\nship · everywhere\n  Changed since shared: run wenlan team skills share ship --everywhere to update the team's copy.\n"
        );
        let empty = TeamSkillsShared {
            team: "Acme".into(),
            skills: Vec::new(),
            offers: Vec::new(),
        };
        assert!(describe_shared(&empty).contains("wenlan team skills share <skill> --everywhere"));
        let answer = |outcome: &str| TeamSkillShareAnswer {
            name: "ship".into(),
            space: EVERYONE.into(),
            outcome: outcome.into(),
        };
        assert_eq!(
            describe_answer(&answer("shared")),
            "Shared \"ship\" with the team everywhere."
        );
        assert!(describe_answer(&answer("stopped"))
            .ends_with("wenlan team skills share ship --everywhere"));
    }

    /// After the owner accepted a teammate's change, `shared` says whose
    /// change the team's copy has and that it differs from the owner's own
    /// skill, also once the owner changed theirs; `share` then asks to
    /// replace it.
    #[test]
    fn ux_skill_share_4_shared_names_an_accepted_teammate_change() {
        let change = TeamSkillTeammateChange {
            author_name: Some("Amy".into()),
            by_ai_tool: true,
            accepted_at: "2026-12-10T09:30:00+00:00".into(),
        };
        let mut ship = row("ship", EVERYONE, true);
        ship.teammate_change = Some(change.clone());
        let shared = TeamSkillsShared {
            team: "Acme".into(),
            skills: vec![ship],
            offers: Vec::new(),
        };
        let said = describe_shared(&shared);
        assert_eq!(
            said,
            "Team: Acme\n\nship · everywhere\n  The team's copy has a change from Amy's AI tool you accepted on 2026-12-10, so it differs from your own skill. Your own skill stays as it is. To replace the team's copy with yours: wenlan team skills share ship --everywhere (it asks first).\n"
        );
        assert!(!said.contains("earlier copy"), "{said}");
        let question = share_question("ship", EVERYONE, Some(&change));
        assert!(
            question.starts_with("Replace the team's copy of \"ship\" everywhere with your own copy? It has a change from Amy's AI tool you accepted on 2026-12-10"),
            "{question}"
        );
        assert!(share_question("ship", EVERYONE, None).starts_with("Share your skill"));
        let unnamed = TeamSkillTeammateChange {
            author_name: None,
            by_ai_tool: false,
            accepted_at: String::new(),
        };
        assert!(share_question("ship", "Roadmap", Some(&unnamed)).contains(
            "in \"Roadmap\" with your own copy? It has a teammate's change you accepted, and"
        ));
    }

    /// `offer` names a skill or an offer to take back, never both, and is
    /// the one command an AI tool may run (UX-SKILL-SHARE-4).
    #[test]
    fn ux_skill_share_4_offer_parses_and_is_open_to_ai_tools() {
        let cli = Cli::try_parse_from(["t", "offer", "ship"]).unwrap();
        assert!(matches!(
            &cli.command,
            TeamSkillsCmd::Offer { skill: Some(skill), withdraw: None, from: None, .. } if skill == "ship"
        ));
        assert!(cli.command.open_to_ai_tools());
        assert!(cli.command.require_person(true).is_ok());
        let cli = Cli::try_parse_from(["t", "offer", "--withdraw", "abc"]).unwrap();
        assert!(
            matches!(&cli.command, TeamSkillsCmd::Offer { withdraw: Some(id), .. } if id == "abc")
        );
        assert!(Cli::try_parse_from(["t", "offer"]).is_err());
        assert!(Cli::try_parse_from(["t", "offer", "ship", "--withdraw", "abc"]).is_err());
        let cli = Cli::try_parse_from(["t", "decide", "abc", "--accept"]).unwrap();
        assert!(!cli.command.open_to_ai_tools());
        assert!(cli.command.require_person(true).is_err());
        assert!(Cli::try_parse_from(["t", "decide", "abc"]).is_err());
        assert!(Cli::try_parse_from(["t", "decide", "abc", "--accept", "--not-now"]).is_err());
        assert_eq!(
            offer_command("ship", Some(Path::new("/tmp/my copy")), Some("Acme")),
            "wenlan team skills offer ship --from \"/tmp/my copy\" --team Acme"
        );
    }

    /// The answer names the person's own next step; an AI tool's never
    /// points at a command only the person runs.
    #[test]
    fn ux_skill_share_4_offer_answers_name_the_next_step() {
        let answer = |outcome: TeamSkillOfferOutcome, by_ai_tool: bool| TeamSkillOfferAnswer {
            team: Some("Acme".into()),
            url: "http://127.0.0.1:1".into(),
            by_ai_tool,
            outcome,
        };
        let sent = answer(
            TeamSkillOfferOutcome::Sent {
                id: "o1".into(),
                name: "ship".into(),
                space: EVERYONE.into(),
            },
            false,
        );
        let said = describe_offer(&sent, Some("wenlan team skills offer ship"));
        assert!(said.starts_with("Sent. Acme's owner decides"), "{said}");
        assert!(
            said.contains("wenlan team skills offer --withdraw o1"),
            "{said}"
        );
        let refused = |code, by_ai_tool| {
            answer(
                TeamSkillOfferOutcome::Refused {
                    code,
                    error: "Your copy of \"ship\" has a line that looks like a password or key, so nothing was sent. Take that line out, then offer it again.".into(),
                    current_files: None,
                },
                by_ai_tool,
            )
        };
        let said = describe_offer(
            &refused(TeamSkillOfferCode::LooksLikeKey, false),
            Some("wenlan team skills offer ship"),
        );
        assert!(
            said.ends_with("Offer it again with: wenlan team skills offer ship"),
            "{said}"
        );
        let said = describe_offer(&refused(TeamSkillOfferCode::NotFound, true), Some("x"));
        assert!(!said.contains("wenlan team rules received"), "{said}");
        let said = describe_offer(&refused(TeamSkillOfferCode::NotFound, false), None);
        assert!(said.ends_with("wenlan team rules received"), "{said}");
        let stale = answer(
            TeamSkillOfferOutcome::Refused {
                code: TeamSkillOfferCode::Stale,
                error: String::new(),
                current_files: Some(vec![TeamProjectSkillFile {
                    path: "SKILL.md".into(),
                    text: "Now text".into(),
                }]),
            },
            true,
        );
        assert!(describe_offer(&stale, Some("x")).ends_with("Its SKILL.md now:\n\nNow text"));
    }

    /// `shared` lists each waiting change with who offers it and each
    /// file's before and after; a stale one says why only Not now fits.
    #[test]
    fn ux_skill_share_4_shared_lists_offered_changes() {
        let offer = |by_owner: bool, by_ai_tool: bool, stale: bool| TeamSkillHostOffer {
            id: "o1".into(),
            name: "ship".into(),
            space: EVERYONE.into(),
            author_name: Some("Amy".into()),
            by_ai_tool,
            by_owner,
            stale,
            not_shared: false,
            offered_at: "t1".into(),
            changes: vec![wenlan_types::team::TeamSkillFileChange {
                path: "SKILL.md".into(),
                before: "Old step".into(),
                after: "New step".into(),
            }],
        };
        let shared = TeamSkillsShared {
            team: "Acme".into(),
            skills: vec![row("ship", EVERYONE, false)],
            offers: vec![offer(false, true, false)],
        };
        let said = describe_shared(&shared);
        assert!(
            said.contains("o1  Amy's AI tool offers a change to \"ship\" · everywhere"),
            "{said}"
        );
        assert!(
            said.contains("    Before:\n      Old step\n    After:\n      New step\n"),
            "{said}"
        );
        assert!(
            said.contains("wenlan team skills decide ID --accept"),
            "{said}"
        );
        assert_eq!(who_offers(&offer(true, false, false)), "Your change");
        assert_eq!(
            who_offers(&offer(false, false, false)),
            "Amy offers a change"
        );
        let stale = describe_shared(&TeamSkillsShared {
            team: "Acme".into(),
            skills: Vec::new(),
            offers: vec![offer(false, false, true)],
        });
        assert!(
            stale.contains("choose Not now and ask Amy to offer again"),
            "{stale}"
        );
    }
}
