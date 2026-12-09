// SPDX-License-Identifier: Apache-2.0
//! `wenlan team skills` — on the computer that hosts a team, its owner
//! shares their own skills with the team (UX-SKILL-SHARE-1): `shared`
//! lists them, `share` shares one (or its new version) after one yes, and
//! `unshare` stops sharing one. Only the person at their own terminal.

use std::io::{self, IsTerminal};

use anyhow::{ensure, Result};
use clap::Subcommand;
use wenlan_types::team::{TeamSkillShareAnswer, TeamSkillsShared};

use crate::client::WenlanClient;
use crate::commands::skills::{one_line, person_says_yes, NEEDS_A_TERMINAL};
use crate::output::{print_json, ResolvedFormat};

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
}

impl TeamSkillsCmd {
    /// Preflight before the CLI contacts the daemon.
    pub fn require_person(&self, is_ai_caller: bool) -> Result<()> {
        ensure!(
            !is_ai_caller,
            "Only you can share skills with the team. Run this from your own terminal outside an AI session."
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
            let question = format!(
                "Share your skill \"{}\" with the team {}? Teammates get it right away, with no review step. Your own copy stays as it is.",
                one_line(&skill),
                place(&space)
            );
            if !person_says_yes(&mut io::stdin().lock(), &mut io::stdout(), &question)? {
                println!("Nothing changed.");
                return Ok(());
            }
            let answer = client.team_skills_share(&skill, Some(&space)).await?;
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
            let answer = client.team_skills_share(&skill, None).await?;
            finish(format, &answer)
        }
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
    if shared.skills.is_empty() {
        out.push_str(
            "You share no skills with the team. Share one: wenlan team skills share <skill> --everywhere\n",
        );
        return out;
    }
    for skill in &shared.skills {
        let name = one_line(&skill.name);
        out.push_str(&format!("\n{name} · {}\n", place(&skill.space)));
        if skill.not_held {
            out.push_str(&format!(
                "  You no longer have this skill; teammates still get the team's copy. Stop sharing it: wenlan team skills unshare {name}\n"
            ));
        } else if skill.changed_since_shared {
            out.push_str(&format!(
                "  Changed since shared: run wenlan team skills share {name} {} to update the team's copy.\n",
                if skill.space == EVERYONE {
                    "--everywhere".to_string()
                } else {
                    format!("--space \"{}\"", one_line(&skill.space))
                }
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
        };
        assert_eq!(
            describe_shared(&shared),
            "Team: Acme\n\nreview · in \"Roadmap\"\n\nship · everywhere\n  Changed since shared: run wenlan team skills share ship --everywhere to update the team's copy.\n"
        );
        let empty = TeamSkillsShared {
            team: "Acme".into(),
            skills: Vec::new(),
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
}
