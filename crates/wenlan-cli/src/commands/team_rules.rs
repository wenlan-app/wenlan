// SPDX-License-Identifier: Apache-2.0
//! `wenlan team rules` — the team host's person reviews the Rules pages
//! this computer keeps for its team: the team-wide page (`everyone`) and
//! each Space's page. On a teammate's computer, `received` shows the team
//! Rules it got, and `everywhere on|off` keeps one team's Everywhere rules
//! in or out of the AI tools' files there, and `offer` sends the team's
//! owner a change to one of the team's Rules pages. Only a person at their
//! own terminal, except `offer`: an AI tool may offer too, and the owner
//! still decides.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

use anyhow::{bail, ensure, Result};
use clap::Subcommand;
use wenlan_core::skill_registry::printable;
use wenlan_types::team::{
    team_choice, team_lock, TeamLockReason, TeamRuleLock, TeamRulesEverywhereAnswer,
    TeamRulesHostProposal, TeamRulesOfferAnswer, TeamRulesOfferCode, TeamRulesOfferOutcome,
    TeamRulesOfferState, TeamRulesOwnOffer, TeamRulesPlace, TeamRulesReceived,
    TeamRulesReceivedTeam, TeamRulesRefusal, TeamRulesRepository, TeamSkillHeld, TeamSkillOwnOffer,
    TeamSkillRefusal,
};

use crate::client::WenlanClient;
use crate::commands::page_tools::opened_by_an_ai_tool;
use crate::commands::skills::{one_line, person_says_yes, NEEDS_A_TERMINAL};
use crate::output::{print_json, ResolvedFormat};

#[derive(Subcommand)]
pub enum TeamRulesCmd {
    /// Show the approved text of each Rules page this team host keeps.
    Shared,
    /// Show the team Rules this computer received from each team you are on.
    Received,
    /// Keep a team's Everywhere rules in your AI tools' rule files on this
    /// computer (on, the default), or keep them out (off).
    Everywhere {
        #[arg(value_enum)]
        switch: EverywhereSwitch,
        /// The team's name or address; needed when you are on more than one team.
        #[arg(long, value_name = "NAME")]
        team: Option<String>,
    },
    /// Share one `##` group of your own rules with the team, after you type yes.
    Share {
        /// The group's heading, without `##`.
        #[arg(long, value_name = "HEADING")]
        rule: String,
        /// A team Space, or `everyone` for the whole team.
        #[arg(long, value_name = "NAME", default_value = "everyone")]
        space: String,
    },
    /// Take a shared group back off the team's Rules, after you type yes.
    Unshare {
        /// The group's heading, without `##`.
        #[arg(long, value_name = "HEADING")]
        rule: String,
        /// A team Space, or `everyone` for the whole team.
        #[arg(long, value_name = "NAME", default_value = "everyone")]
        space: String,
    },
    /// List the changes to the team's Rules waiting for review: on the team
    /// host, or on the computer of the team's owner or an admin.
    Proposals {
        #[command(subcommand)]
        command: Option<TeamRulesProposalsCmd>,
    },
    /// Offer a change to one of a team's Rules pages: the team's owner or
    /// an admin decides. Or take back your offer while it waits, with --withdraw.
    #[command(group(
        clap::ArgGroup::new("offer").required(true).args(["file", "withdraw"])
    ))]
    Offer {
        /// The Space whose Rules change, or `everyone` for the team-wide
        /// (Everywhere) Rules.
        #[arg(
            long,
            value_name = "NAME",
            required_unless_present = "withdraw",
            conflicts_with = "withdraw"
        )]
        space: Option<String>,
        /// The team's name or address; needed when you are on more than one team.
        #[arg(long, value_name = "NAME")]
        team: Option<String>,
        /// A Markdown file with the whole new Rules text, or `-` to read it
        /// from standard input.
        #[arg(value_name = "FILE")]
        file: Option<PathBuf>,
        /// Take back your offer with this ID while it waits (see the IDs with
        /// `wenlan team rules received`).
        #[arg(long, value_name = "ID", conflicts_with = "file")]
        withdraw: Option<String>,
    },
    /// Lock one `##` rule on a team's Rules, for safety or permissions,
    /// after you type yes: it stays on for every teammate and wins over
    /// their own rules. Only the team's owner or an admin.
    Lock {
        /// The rule's heading, without `##`.
        #[arg(value_name = "HEADING")]
        heading: String,
        /// A team Space, or `everyone` for the team-wide (Everywhere) rules.
        #[arg(long, value_name = "NAME")]
        space: String,
        /// Why it is locked.
        #[arg(long, value_enum)]
        reason: LockReason,
        /// The team's name or address; needed when you are on more than one team.
        #[arg(long, value_name = "NAME")]
        team: Option<String>,
    },
    /// Take the lock off a team rule, after you type yes: it stays a team
    /// rule, and each teammate's own rules win over it again.
    Unlock {
        /// The rule's heading, without `##`.
        #[arg(value_name = "HEADING")]
        heading: String,
        /// A team Space, or `everyone` for the team-wide (Everywhere) rules.
        #[arg(long, value_name = "NAME")]
        space: String,
        /// The team's name or address; needed when you are on more than one team.
        #[arg(long, value_name = "NAME")]
        team: Option<String>,
    },
    /// Propose new text for a Rules page this team host keeps.
    Propose {
        /// The Space whose Rules change, or `everyone` for the team-wide Rules.
        #[arg(long, value_name = "NAME")]
        space: String,
        /// A Markdown file with the whole new Rules text.
        file: PathBuf,
    },
}

/// Why a team rule is locked: `safety` or `permissions`, nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum LockReason {
    Safety,
    Permissions,
}

impl From<LockReason> for TeamLockReason {
    fn from(reason: LockReason) -> Self {
        match reason {
            LockReason::Safety => Self::Safety,
            LockReason::Permissions => Self::Permissions,
        }
    }
}

/// `on` or `off` for `wenlan team rules everywhere`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum EverywhereSwitch {
    On,
    Off,
}

#[derive(Subcommand)]
pub enum TeamRulesProposalsCmd {
    /// Show one change, then accept it or set it aside (not now) after you
    /// type yes.
    #[command(group(
        clap::ArgGroup::new("answer").required(true).args(["accept", "not_now"])
    ))]
    Decide {
        /// The change's ID, from `wenlan team rules proposals`.
        id: String,
        /// Make this text the Space's Rules.
        #[arg(long)]
        accept: bool,
        /// Keep the current Rules and set the change aside.
        #[arg(long = "not-now", alias = "reject")]
        not_now: bool,
    },
}

impl TeamRulesCmd {
    /// `--space` of `propose`, `share` and `unshare` is the command's own
    /// argument, not the global Space selection.
    pub fn names_a_space(&self) -> bool {
        matches!(
            self,
            Self::Propose { .. }
                | Self::Share { .. }
                | Self::Unshare { .. }
                | Self::Offer { .. }
                | Self::Lock { .. }
                | Self::Unlock { .. }
        )
    }

    /// `offer` may come from an AI tool: it changes nothing until the team's
    /// owner accepts, and the owner sees that the AI tool sent it.
    pub fn open_to_ai_tools(&self) -> bool {
        matches!(self, Self::Offer { .. })
    }

    /// Reading and an offer: what a command an AI tool runs may do, though
    /// it gave no name.
    pub fn changes_nothing_yet(&self) -> bool {
        self.open_to_ai_tools()
            || matches!(
                self,
                Self::Shared | Self::Received | Self::Proposals { command: None }
            )
    }

    /// Preflight before the CLI contacts the daemon.
    pub fn require_person(&self, is_ai_caller: bool) -> Result<()> {
        if self.open_to_ai_tools() {
            return Ok(());
        }
        let locks = matches!(self, Self::Lock { .. } | Self::Unlock { .. });
        // An AI tool is told what the person runs, never to run it itself.
        ensure!(
            !(locks && is_ai_caller),
            "{}{}",
            team_lock::ONLY_THE_PERSON,
            opened_by_an_ai_tool()
        );
        ensure!(
            !is_ai_caller,
            "Only you can review the team's Rules. Run this from your own terminal outside an AI session.{}",
            opened_by_an_ai_tool()
        );
        ensure!(
            !matches!(
                self,
                Self::Proposals {
                    command: Some(TeamRulesProposalsCmd::Decide { .. })
                } | Self::Share { .. }
                    | Self::Unshare { .. }
            ) || (io::stdin().is_terminal() && io::stdout().is_terminal()),
            "{NEEDS_A_TERMINAL}"
        );
        // A lock asks on stderr when stdout goes to a file or a pipe
        // (`--format json | jq`): the person still types the yes.
        ensure!(
            !locks
                || (io::stdin().is_terminal()
                    && (io::stdout().is_terminal() || io::stderr().is_terminal())),
            "{NEEDS_A_TERMINAL}"
        );
        Ok(())
    }
}

pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    command: TeamRulesCmd,
) -> Result<()> {
    match command {
        TeamRulesCmd::Shared => {
            let shared = client.team_rules_shared().await?;
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&shared)?,
                    ResolvedFormat::Table => print!("{}", describe_shared(&shared)),
                }
            }
            Ok(())
        }
        TeamRulesCmd::Received => {
            let received = client.team_rules_received().await?;
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&received)?,
                    ResolvedFormat::Table => print!("{}", describe_received(&received)),
                }
            }
            Ok(())
        }
        TeamRulesCmd::Everywhere { switch, team } => {
            let answer = client
                .team_rules_everywhere(team, switch == EverywhereSwitch::On)
                .await?;
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&answer)?,
                    ResolvedFormat::Table => print!("{}", describe_everywhere(&answer)),
                }
            }
            Ok(())
        }
        TeamRulesCmd::Share { rule, space } => {
            change_share(client, format, &rule, &space, true).await
        }
        TeamRulesCmd::Unshare { rule, space } => {
            change_share(client, format, &rule, &space, false).await
        }
        TeamRulesCmd::Offer {
            withdraw: Some(id),
            team,
            ..
        } => {
            let answer = client.team_rules_withdraw_offer(&id, team).await?;
            finish_offer(format, quiet, &answer, None)
        }
        TeamRulesCmd::Offer {
            space: Some(space),
            team,
            file: Some(file),
            withdraw: None,
        } => {
            let markdown = if file.as_os_str() == "-" {
                let mut text = String::new();
                io::Read::read_to_string(&mut io::stdin().lock(), &mut text)?;
                text
            } else {
                std::fs::read_to_string(&file)
                    .map_err(|error| anyhow::anyhow!("Cannot read {}: {error}", file.display()))?
            };
            let again = offer_command(&space, team.as_deref(), &file.display().to_string());
            let answer = client
                .team_rules_offer(wenlan_types::team::TeamRulesOfferRequest {
                    team,
                    space,
                    markdown,
                })
                .await?;
            finish_offer(format, quiet, &answer, Some(&again))
        }
        TeamRulesCmd::Offer { .. } => {
            bail!("Name the page and the file: wenlan team rules offer --space NAME FILE")
        }
        TeamRulesCmd::Lock {
            heading,
            space,
            reason,
            team,
        } => {
            let target = LockTarget::new(heading, space, team);
            change_lock(client, format, quiet, &target, Some(reason.into())).await
        }
        TeamRulesCmd::Unlock {
            heading,
            space,
            team,
        } => {
            let target = LockTarget::new(heading, space, team);
            change_lock(client, format, quiet, &target, None).await
        }
        TeamRulesCmd::Propose { space, file } => {
            let markdown = std::fs::read_to_string(file)?;
            let id = client
                .team_rules_propose(&space, markdown)
                .await
                .map_err(plain_propose_refusal)?;
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&id)?,
                    ResolvedFormat::Table => println!(
                        "The change {} to the Rules of {} is waiting for review: wenlan team rules proposals",
                        one_line(&id),
                        one_line(&space)
                    ),
                }
            }
            Ok(())
        }
        TeamRulesCmd::Proposals { command: None } => {
            let pending = client.team_rules_proposals().await?;
            if !quiet {
                match format {
                    ResolvedFormat::Json => print_json(&pending)?,
                    ResolvedFormat::Table if pending.is_empty() => {
                        println!("No changes to the team's Rules are waiting for review.")
                    }
                    ResolvedFormat::Table => {
                        for proposal in &pending {
                            print!("{}", describe(proposal));
                        }
                    }
                }
            }
            Ok(())
        }
        TeamRulesCmd::Proposals {
            command: Some(TeamRulesProposalsCmd::Decide { id, accept, .. }),
        } => {
            let proposal = client
                .team_rules_proposals()
                .await?
                .into_iter()
                .find(|proposal| proposal.proposal.id == id)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "No change to the team's Rules with that ID is waiting for review."
                    )
                })?;
            // Accepting a stale change fails with its note, so it is said once.
            if accept && proposal.stale {
                print!("{}", describe_change(&proposal));
                bail!("{}", stale_note(&proposal));
            }
            print!("{}", describe(&proposal));
            let question = if accept {
                "Make this text the Rules?"
            } else {
                "Set this change aside and keep the current Rules?"
            };
            if !person_says_yes(&mut io::stdin().lock(), &mut io::stdout(), question)? {
                println!("Nothing changed.");
                return Ok(());
            }
            let decision = client.team_rules_decide(&id, accept).await?;
            match format {
                ResolvedFormat::Json => print_json(&decision)?,
                ResolvedFormat::Table => {
                    if let Some(note) = &decision.note {
                        println!("{}", one_line(note));
                    } else if decision.accepted {
                        println!(
                            "Accepted. These are now the Rules of {}.",
                            one_line(&decision.space)
                        );
                    } else {
                        println!(
                            "Not now. The Rules of {} did not change.",
                            one_line(&decision.space)
                        );
                    }
                }
            }
            Ok(())
        }
    }
}

async fn change_share(
    client: &WenlanClient,
    format: ResolvedFormat,
    rule: &str,
    space: &str,
    share: bool,
) -> Result<()> {
    let shared = client.team_rules_shared().await?;
    // The yes below is about the page as read now; the daemon refuses it
    // once the page moved on.
    let head = seen_head(&shared, space);
    let overview = if share {
        Some(client.personal_rules_overview().await?)
    } else {
        None
    };
    let mine = overview.as_ref().map(|overview| Mine {
        shared: &overview.shared,
        tools: overview
            .tools
            .iter()
            .map(|tool| (tool_display_name(&tool.tool), tool.text.as_str()))
            .collect(),
        team_copy: team_copy(&shared, space, rule),
        replacing: replacing(&shared, space, rule),
    });
    println!("Team: {}", one_line(&shared.team));
    let Some(text) = ask_to_change(
        &mut io::stdin().lock(),
        &mut io::stdout(),
        mine.as_ref(),
        rule,
        space,
    )?
    else {
        println!("Nothing changed.");
        return Ok(());
    };
    let decision = client.team_rules_share(rule, space, head, text).await?;
    let place = where_on_team(space);
    match format {
        ResolvedFormat::Json => print_json(&decision)?,
        ResolvedFormat::Table => {
            if decision.replaced {
                println!("{}", updated_sentence(rule, space));
            } else if share {
                println!("Shared \"{}\" with the team {place}.", one_line(rule));
            } else {
                println!(
                    "Took \"{}\" back off the team's Rules {place}.",
                    one_line(rule)
                );
            }
            if let Some(note) = &decision.note {
                println!("{}", one_line(note));
            }
        }
    }
    Ok(())
}

/// The person's own rules as a share reads them, and the team's copy of the
/// rule there.
struct Mine<'a> {
    /// The rules every tool uses: only these can be shared.
    shared: &'a str,
    /// Each tool's own lines, by the tool's display name.
    tools: Vec<(&'static str, &'a str)>,
    /// The text of the team's rule with the same heading there, as its tile
    /// shows it, when the team's page has it once.
    team_copy: Option<String>,
    /// What sharing it again replaces there, as the daemon read it with the
    /// person's rules.
    replacing: Option<wenlan_types::team::TeamRuleReplace>,
}

/// The display name of a personal tool's agent id (`claude-code`).
fn tool_display_name(agent: &str) -> &'static str {
    wenlan_core::rulesync_personal::PERSONAL_TARGETS
        .iter()
        .find(|target| target.agent == agent)
        .map_or("one tool", |target| target.tool.display_name())
}

/// The text of the team's rule `rule` on `space`'s page, when it is there
/// once.
fn team_copy(
    shared: &wenlan_types::team::TeamRulesShared,
    space: &str,
    rule: &str,
) -> Option<String> {
    let scope = shared.scopes.iter().find(|scope| scope.space == space)?;
    let mut there = wenlan_core::rulesync_team::rule_groups(&scope.markdown)
        .into_iter()
        .filter(|group| group.heading.as_deref() == Some(rule));
    match (there.next(), there.next()) {
        (Some(group), None) => Some(group.body),
        _ => None,
    }
}

/// What sharing the rule `rule` again on `space`'s page replaces there.
fn replacing(
    shared: &wenlan_types::team::TeamRulesShared,
    space: &str,
    rule: &str,
) -> Option<wenlan_types::team::TeamRuleReplace> {
    shared
        .scopes
        .iter()
        .find(|scope| scope.space == space)?
        .replacing
        .iter()
        .find(|entry| entry.heading == rule)
        .cloned()
}

/// What a share that put the person's text in place of the team's says.
fn updated_sentence(rule: &str, space: &str) -> String {
    if space == wenlan_core::rulesync_team::SPACE {
        format!("Updated \"{}\" for the team.", one_line(rule))
    } else {
        format!(
            "Updated \"{}\" for the team {}.",
            one_line(rule),
            where_on_team(space)
        )
    }
}

/// Asks the person's one yes. A share (`mine` holds the person's own rules)
/// first prints the rule's text as it goes to the team, and the yes covers
/// that text: what is returned is sent with the share, and the daemon
/// refuses a rule that no longer reads so. When the team already has a rule
/// of that name there, the question says the person's text replaces it.
/// `None` when the person did not say yes; `Some(None)` for a take-back,
/// which sends no text.
fn ask_to_change(
    input: &mut dyn io::BufRead,
    output: &mut dyn io::Write,
    mine: Option<&Mine>,
    rule: &str,
    space: &str,
) -> Result<Option<Option<String>>> {
    let place = where_on_team(space);
    let Some(mine) = mine else {
        let question = format!(
            "Take \"{}\" back off the team's Rules {place}?",
            one_line(rule)
        );
        return Ok(person_says_yes(input, output, &question)?.then_some(None));
    };
    let Some(group) = wenlan_core::rulesync_team::rule_groups(mine.shared)
        .into_iter()
        .find(|group| group.heading.as_deref() == Some(rule))
    else {
        let only_in: Vec<&str> = mine
            .tools
            .iter()
            .filter(|(_, text)| wenlan_core::rulesync_team::has_rule_group(text, rule))
            .map(|(tool, _)| *tool)
            .collect();
        if !only_in.is_empty() {
            anyhow::bail!(
                "{}",
                wenlan_core::rulesync_team::only_in_tools_sentence(&one_line(rule), &only_in)
            );
        }
        anyhow::bail!(
            "\"{}\" is not one of your rules, or has no rules under it. Share a rule by the heading it has in your rules.",
            one_line(rule)
        );
    };
    if mine.team_copy.as_deref() == Some(group.body.as_str()) {
        writeln!(
            output,
            "The team's Rules {place} already have \"{}\" as your rules have it.",
            one_line(rule)
        )?;
        return Ok(None);
    }
    // A replace shows what goes away first: the yes covers the change from
    // the team's copy, read with this same text.
    let replacing = match (&mine.team_copy, &mine.replacing) {
        (None, _) => None,
        (Some(_), Some(entry)) if entry.text == group.body => Some(entry),
        (Some(_), Some(_)) => anyhow::bail!(
            "Your rule or the team's copy of \"{}\" changed while Wenlan read them, so nothing was shared. Run the command again.",
            one_line(rule)
        ),
        (Some(_), None) => anyhow::bail!(
            "Wenlan could not read what sharing \"{}\" again would replace in the team's copy, so nothing was shared. Run the command again; if this keeps happening, run `wenlan restart` so Wenlan matches this command, then try again.",
            one_line(rule)
        ),
    };
    writeln!(output, "## {}\n", one_line(rule))?;
    for line in printable(&group.body).lines() {
        writeln!(output, "    {line}")?;
    }
    if let Some(entry) = replacing {
        writeln!(
            output,
            "\nWhat changes in the team's copy (- goes away, + comes in):"
        )?;
        // After the two lines that name the file, each hunk's own header
        // line is the only one that does not start with - or +. A change
        // only in line endings is one plain sentence.
        let diff = printable(&entry.diff);
        let lines: Vec<&str> = if diff.starts_with("--- ") {
            diff.lines()
                .skip(2)
                .filter(|line| line.starts_with(['-', '+']))
                .collect()
        } else {
            diff.lines().collect()
        };
        for line in lines {
            writeln!(output, "    {line}")?;
        }
        for undone in &entry.undoes {
            writeln!(
                output,
                "{}",
                one_line(&wenlan_core::rulesync_team::replace::undone_sentence(
                    undone
                ))
            )?;
        }
    }
    let question = if mine.team_copy.is_some() {
        format!(
            "Replace the team's \"{}\" {place} with your text, as shown above? It changes the team's Rules right away, with no review step. Your own rule stays as it is.",
            one_line(rule)
        )
    } else {
        format!(
            "Share \"{}\" from your rules with the team {place}, as shown above? It goes into the team's Rules right away, with no review step. Your own rule stays as it is.",
            one_line(rule)
        )
    };
    Ok(person_says_yes(input, output, &question)?.then_some(Some(group.body)))
}

/// The approved version of `space`'s page in the read the person answers
/// about; `None` when the page has none, or is not listed.
fn seen_head(shared: &wenlan_types::team::TeamRulesShared, space: &str) -> Option<String> {
    shared
        .scopes
        .iter()
        .find(|scope| scope.space == space)
        .and_then(|scope| scope.head.clone())
}

/// `everywhere`, or `in "Space"`, as the daemon's sentences say it.
fn where_on_team(space: &str) -> String {
    if space == wenlan_core::rulesync_team::SPACE {
        "everywhere".into()
    } else {
        format!("in \"{}\"", one_line(space))
    }
}

/// The daemon's refusal for a person who is not the team's owner on this
/// computer is one generic sentence for every Rules action. A teammate
/// offers the change to the owner instead, so say how.
fn plain_propose_refusal(error: anyhow::Error) -> anyhow::Error {
    let generic = wenlan_core::rulesync_team::ReviewError::Forbidden.to_string();
    if error.to_string().contains(&generic) {
        anyhow::anyhow!("{PROPOSE_ON_A_TEAMMATES_COMPUTER}")
    } else {
        error
    }
}

const PROPOSE_ON_A_TEAMMATES_COMPUTER: &str = "This computer does not host the team, so its rules do not change here. Offer the change to the team's owner with: wenlan team rules offer --space NAME FILE";

/// The command that offers the same change again.
fn offer_command(space: &str, team: Option<&str>, file: &str) -> String {
    let mut out = format!("wenlan team rules offer --space {}", quoted(space));
    if let Some(team) = team {
        out.push_str(&format!(" --team {}", quoted(team)));
    }
    out.push(' ');
    out.push_str(&quoted(file));
    out
}

/// A word for a command line, safe to paste into a shell: as is when it
/// holds only letters, digits and `_ . / : @ % + = , -`; in single quotes
/// when it has anything a shell expands even inside double quotes
/// (`$`, a backtick, `\`, `!`) or a single quote; else in double quotes.
fn quoted(text: &str) -> String {
    let text = one_line(text);
    let plain = |c: char| c.is_alphanumeric() || "_./:@%+=,-".contains(c);
    if !text.is_empty() && text.chars().all(plain) {
        text
    } else if text.contains(['$', '`', '\\', '!', '\'']) {
        format!("'{}'", text.replace('\'', "'\\''"))
    } else {
        format!("\"{}\"", text.replace('"', "\\\""))
    }
}

/// Prints what happened to an offer, or fails with the refusal and its
/// next step. `again` is the command that offers the same change again;
/// `None` when an offer was taken back.
fn finish_offer(
    format: ResolvedFormat,
    quiet: bool,
    answer: &TeamRulesOfferAnswer,
    again: Option<&str>,
) -> Result<()> {
    if let TeamRulesOfferOutcome::Refused { .. } = &answer.outcome {
        if format == ResolvedFormat::Json && !quiet {
            print_json(answer)?;
        }
        bail!(
            "{}",
            describe_offer(answer, again, format == ResolvedFormat::Json)
        );
    }
    if !quiet {
        match format {
            ResolvedFormat::Json => print_json(answer)?,
            ResolvedFormat::Table => print!("{}", describe_offer(answer, again, false)),
        }
    }
    Ok(())
}

/// What an offer (or taking one back) did, in plain words, ending with
/// the next step. `wenlan team rules received` is the person's own, so an
/// AI tool's next step never needs it: an out-of-date refusal hands it the
/// text now (in `current_markdown` with `json`, else after the words).
fn describe_offer(answer: &TeamRulesOfferAnswer, again: Option<&str>, json: bool) -> String {
    let owner = match &answer.team {
        Some(team) => format!("{}'s owner or an admin", one_line(team)),
        None => "The team's owner or an admin".to_string(),
    };
    let withdrawing = again.is_none();
    let again = again.unwrap_or("wenlan team rules offer --space NAME FILE");
    match &answer.outcome {
        TeamRulesOfferOutcome::Sent { id, .. } => format!(
            "Sent. {owner} decides; once accepted it reaches your tools with the team's rules.\nTake it back while it waits with: wenlan team rules offer --withdraw {}\n",
            one_line(id)
        ),
        TeamRulesOfferOutcome::Withdrawn { .. } => {
            "Taken back. The team's rules stay as they were.\n".to_string()
        }
        TeamRulesOfferOutcome::Refused {
            code,
            current_markdown,
            ..
        } if answer.by_ai_tool
            && matches!(code, TeamRulesOfferCode::NotFound | TeamRulesOfferCode::Stale) =>
        {
            match (code, current_markdown) {
                (TeamRulesOfferCode::NotFound, _) if withdrawing => {
                    "No offer with that ID is waiting, so nothing changed. Use the ID printed when the offer was sent.".to_string()
                }
                (TeamRulesOfferCode::NotFound, _) => "The team has no rules page of that name for this person, so nothing was sent. Use everyone or a project named in the team rules in your rules file, then offer it again with: wenlan team rules offer --space NAME FILE".to_string(),
                (_, Some(_)) if json => "The team's rules changed since this computer received them, so nothing was sent. Redraft your change on current_markdown, the text now, then offer it again.".to_string(),
                (_, Some(text)) => format!("The team's rules changed since this computer received them, so nothing was sent. Redraft your change on the text now, below, then offer it again.\n\n{}", printable(text)),
                (_, None) => "The team's rules changed since this computer received them, and the text now could not be read, so nothing was sent. Ask the person to check it with: wenlan team rules received".to_string(),
            }
        }
        TeamRulesOfferOutcome::Refused { code, .. } => match code {
            TeamRulesOfferCode::NotFound if withdrawing => {
                "No offer of yours with that ID is waiting, so nothing changed. See your offers with: wenlan team rules received".to_string()
            }
            TeamRulesOfferCode::NotFound => "The team has no rules page of that name that you can see, so nothing was sent. See the pages you receive with: wenlan team rules received".to_string(),
            TeamRulesOfferCode::Stale => "The team's rules changed since this computer received them, so nothing was sent. Redraft your change on the rules as they are now, then offer it again. Read the current text with: wenlan team rules received".to_string(),
            TeamRulesOfferCode::SameText => format!("That is the team's rules text already, so nothing was sent. Change the text, then offer it again: {again}"),
            TeamRulesOfferCode::LooksLikeKey => format!("A line looks like a password or key, so nothing was sent. Take it out, then offer it again: {again}"),
            TeamRulesOfferCode::Unreadable => format!("The team server cannot read this page's newest version yet, so nothing was sent. Try again later: {again}"),
            TeamRulesOfferCode::TooLarge => format!("The text is larger than one rules page may be, so nothing was sent. Make it shorter, then offer it again: {again}"),
        },
    }
}

/// The rule a `lock` or `unlock` names, as the person typed it.
struct LockTarget {
    heading: String,
    space: String,
    team: Option<String>,
}

impl LockTarget {
    fn new(heading: String, space: String, team: Option<String>) -> Self {
        Self {
            heading: heading.trim().to_string(),
            space: space.trim().to_string(),
            team: team.map(|team| team.trim().to_string()),
        }
    }

    /// Whether a lock (`locking`) or an unlock would act on this page: it
    /// has the rule to lock, or it locks the rule to unlock.
    fn acts_on(&self, locking: bool, markdown: &str, locked: &[TeamRuleLock]) -> bool {
        if locking {
            wenlan_core::rulesync_team::rule_groups(markdown)
                .iter()
                .any(|group| group.heading.as_deref() == Some(self.heading.as_str()))
        } else {
            locked.iter().any(|lock| lock.heading == self.heading)
        }
    }
}

/// The page the person locks on, as this computer last read it: the team
/// this computer hosts, or a team hosted elsewhere it received.
#[derive(Debug)]
struct LockPage {
    /// The team's name, for the question and the answer.
    team: String,
    /// How the Undo line names the team (`--team`, unquoted), when it has to.
    team_arg: Option<String>,
    /// What goes to the daemon as `team`: `None` for the hosted team.
    send_team: Option<String>,
    /// Whether this computer hosts the team: only there is a lock the
    /// team's list holds twice repaired.
    hosted: bool,
    /// The page's own name (`everyone` or the project), as the team spells
    /// it: what goes to the daemon and into the Undo line.
    space: String,
    markdown: String,
    head: Option<String>,
    locked: Vec<TeamRuleLock>,
    /// Locks the team still keeps that do not hold, as the team host's
    /// listing or an owner's or admin's received one says: they can still
    /// be unlocked.
    inactive: Vec<TeamRuleLock>,
}

/// Finds the page `target` names: on the team this computer hosts (when it
/// hosts one and no other team is named), else among the teams it received
/// rules from. With no team named and several teams, those this person
/// owns or is an admin of, as this computer last heard, come first; of
/// those, the one whose page has that rule; more than one is refused,
/// asking for `--team`. The team server decides who may lock.
async fn lock_page(client: &WenlanClient, target: &LockTarget, locking: bool) -> Result<LockPage> {
    let received = client.team_rules_received().await?;
    if received.hosts_team {
        let shared = client.team_rules_shared().await?;
        let ours = match &target.team {
            None => true,
            Some(named) => {
                let elsewhere = received.teams.iter().any(|team| {
                    team.url.trim_end_matches('/') == named.trim_end_matches('/')
                        || team
                            .team
                            .as_deref()
                            .is_some_and(|name| name.trim().eq_ignore_ascii_case(named))
                });
                !elsewhere && shared.team.trim().eq_ignore_ascii_case(named)
            }
        };
        if ours {
            ensure!(!shared.locks_unreadable, "{}", team_lock::LOCKS_UNREADABLE);
            let scope = shared
                .scopes
                .iter()
                .find(|scope| scope.space == target.space)
                .or_else(|| {
                    shared
                        .scopes
                        .iter()
                        .find(|scope| scope.space.eq_ignore_ascii_case(&target.space))
                })
                .filter(|scope| scope.head.is_some())
                .ok_or_else(|| anyhow::anyhow!("{}", team_lock::NO_RULES_THERE))?;
            return Ok(LockPage {
                team: if shared.team.trim().is_empty() {
                    "the team".into()
                } else {
                    one_line(&shared.team)
                },
                team_arg: target.team.clone(),
                send_team: target.team.clone(),
                hosted: true,
                space: scope.space.clone(),
                markdown: scope.markdown.clone(),
                head: scope.head.clone(),
                locked: scope.locked.clone(),
                inactive: scope.inactive.clone(),
            });
        }
    }
    // A list that cannot be read leaves the decision to the team server.
    let memberships = client.team_memberships().await.ok();
    received_lock_page(&received, memberships.as_deref(), target, locking)
}

/// [`lock_page`] among the teams this computer received rules from.
fn received_lock_page(
    received: &wenlan_types::team::TeamRulesReceived,
    memberships: Option<&[wenlan_types::team::TeamMembershipInfo]>,
    target: &LockTarget,
    locking: bool,
) -> Result<LockPage> {
    let on_page = |scope: &wenlan_types::team::TeamRulesReceivedScope| match &scope.place {
        TeamRulesPlace::Everywhere => target
            .space
            .eq_ignore_ascii_case(wenlan_core::rulesync_team::SPACE),
        TeamRulesPlace::Project { space, .. } => space.eq_ignore_ascii_case(&target.space),
    };
    let page_name = |scope: &wenlan_types::team::TeamRulesReceivedScope| match &scope.place {
        TeamRulesPlace::Everywhere => wenlan_core::rulesync_team::SPACE.to_string(),
        TeamRulesPlace::Project { space, .. } => space.clone(),
    };
    let named = |team: &TeamRulesReceivedTeam, given: &str| {
        team.url.trim_end_matches('/') == given.trim_end_matches('/')
            || team
                .team
                .as_deref()
                .is_some_and(|name| name.trim().eq_ignore_ascii_case(given))
    };
    let teams: Vec<&TeamRulesReceivedTeam> = match &target.team {
        Some(given) => received
            .teams
            .iter()
            .filter(|team| named(team, given))
            .collect(),
        None => received.teams.iter().collect(),
    };
    if teams.is_empty() {
        bail!(
            "{}",
            if target.team.is_some() {
                team_choice::NO_SUCH_TEAM
            } else {
                team_choice::ON_NO_TEAM
            }
        );
    }
    // Two teams answering to the name the person gave: only `--team URL`
    // tells them apart.
    if target.team.is_some() {
        ensure!(teams.len() == 1, "{}", team_choice::NAME_CLASH);
    }
    let several = received.teams.len() > 1;
    let mut with_page: Vec<_> = teams
        .iter()
        .filter_map(|team| {
            team.scopes
                .iter()
                .find(|scope| on_page(scope))
                .map(|scope| (*team, scope))
        })
        .collect();
    if with_page.len() > 1 {
        // First the pages a lock or an unlock would act on: the ones with
        // the rule to lock, or the ones that lock the rule to unlock.
        with_page.retain(|(_, scope)| {
            target.acts_on(locking, &scope.markdown, &scope.locked)
                || target.acts_on(locking, &scope.markdown, &scope.inactive)
        });
        if with_page.is_empty() {
            if locking {
                bail!("{}", team_lock::NOT_ON_PAGE);
            }
            bail!(
                "\"{}\" is not locked on any of your teams' {} pages, so nothing changed. See the team's rules with: wenlan team rules received",
                one_line(&target.heading),
                one_line(&target.space)
            );
        }
    }
    if with_page.len() > 1 {
        // Then the teams the person owns or is an admin of, when this
        // computer knows them; the team server decides who may lock.
        if let Some(memberships) = memberships {
            let governs = |url: &str| {
                memberships
                    .iter()
                    .any(|member| member.url == url && (member.owner || member.admin))
            };
            if with_page.iter().any(|(team, _)| governs(&team.url)) {
                with_page.retain(|(team, _)| governs(&team.url));
            }
        }
    }
    let (team, scope) = match with_page.as_slice() {
        [one] => *one,
        [] => bail!("{}", team_lock::NO_RULES_THERE),
        _ => bail!("{}", team_choice::SEVERAL_TEAMS),
    };
    // A plain member of the chosen team, as this computer last heard, is
    // told before the yes; the team server decides in the end.
    if let Some(member) = memberships.and_then(|members| {
        members
            .iter()
            .find(|member| member.url.trim_end_matches('/') == team.url.trim_end_matches('/'))
    }) {
        ensure!(member.owner || member.admin, "{}", team_lock::NOT_GOVERNOR);
    }
    // The Undo line names the team by its address when another team has
    // the same name.
    let by_name = team.team.as_deref().map(str::trim).filter(|name| {
        !name.is_empty()
            && received
                .teams
                .iter()
                .filter(|other| named(other, name))
                .count()
                == 1
    });
    Ok(LockPage {
        team: team_name(team.team.as_deref(), &team.url),
        team_arg: target
            .team
            .clone()
            .or_else(|| several.then(|| one_line(by_name.unwrap_or(&team.url)))),
        send_team: Some(target.team.clone().unwrap_or_else(|| team.url.clone())),
        hosted: false,
        space: page_name(scope),
        markdown: scope.markdown.clone(),
        head: scope.revision.clone(),
        locked: scope.locked.clone(),
        inactive: scope.inactive.clone(),
    })
}

/// The lock on `heading` the person is shown before the yes, as the team
/// server compares it: when it was set, or empty for none. Sent with the
/// change, so a lock another admin set or took off since is not replaced.
fn lock_seen(page: &LockPage, heading: &str) -> String {
    copies_seen(page, heading)
        .first()
        .map(|lock| lock.at.clone())
        .unwrap_or_default()
}

/// Every lock the team's list holds for `heading`, in force or not. More
/// than one only on the team host, whose listing shows each copy.
fn copies_seen<'a>(page: &'a LockPage, heading: &str) -> Vec<&'a TeamRuleLock> {
    page.locked
        .iter()
        .chain(&page.inactive)
        .filter(|lock| lock.heading == heading)
        .collect()
}

/// Said of a lock the team host keeps that no longer holds.
const LOCK_INACTIVE: &str = "Lock inactive. Teammates receive this as an ordinary rule. Fix the headings or close the open code block.";

/// The command that locks (`reason`) or unlocks `heading` again: the Undo
/// line.
fn lock_command(
    heading: &str,
    space: &str,
    team: Option<&str>,
    reason: Option<TeamLockReason>,
) -> String {
    // A heading that starts with a dash goes after `--`, so it is not
    // read as an option.
    let dash = heading.trim_start().starts_with('-');
    let mut out = format!(
        "wenlan team rules {}{} --space {}",
        if reason.is_some() { "lock" } else { "unlock" },
        if dash {
            String::new()
        } else {
            format!(" {}", quoted(heading))
        },
        quoted(space)
    );
    if let Some(reason) = reason {
        out.push_str(&format!(" --reason {}", reason.as_str()));
    }
    if let Some(team) = team {
        out.push_str(&format!(" --team {}", quoted(team)));
    }
    if dash {
        out.push_str(&format!(" -- {}", quoted(heading)));
    }
    out
}

/// The one line on what a lock does, said before the yes.
const WHAT_A_LOCK_DOES: &str = "A locked rule stays on for every teammate, even with the team's rules switched off, and wins over their own rules.";

/// The one line on what an unlock does, said before the yes.
const WHAT_AN_UNLOCK_DOES: &str =
    "It stays one of the team's rules, and each teammate's own rules win over it again.";

/// What the person reads before the yes, then the question: the team, the
/// lock that is there now (who set it, when and why, so the yes is never
/// to a lock they have not seen), and for a lock the whole text it covers.
fn before_the_yes(
    page: &LockPage,
    target: &LockTarget,
    reason: Option<TeamLockReason>,
) -> Result<(String, String)> {
    let rule = one_line(&target.heading);
    let place = where_on_team(&page.space);
    let copies = copies_seen(page, &target.heading);
    // A doubled lock is repaired only on the computer that hosts the team.
    ensure!(
        page.hosted || copies.len() < 2,
        "The team's list of locks holds \"{rule}\" more than once, so nothing changed. Only the computer that hosts {} can repair it; there, run: {}",
        page.team,
        lock_command(&target.heading, &page.space, None, None)
    );
    let mut shown = format!("Team: {}\n", page.team);
    let now = |shown: &mut String| {
        for lock in &copies {
            if page.inactive.iter().any(|kept| std::ptr::eq(kept, *lock)) {
                shown.push_str(&format!(
                    "    \"{rule}\", set for {}{}: {LOCK_INACTIVE}\n",
                    lock.reason.as_str(),
                    by_and_on(lock)
                ));
            } else {
                shown.push_str(&lock_lines(std::slice::from_ref(*lock), "    "));
            }
        }
    };
    let question = match reason {
        Some(reason) => {
            // A rule the list holds twice is unlocked first, every copy.
            ensure!(
                copies.len() < 2,
                "The team's list of locks holds \"{rule}\" more than once, so nothing changed. Take every copy off first, then lock again: {}",
                lock_command(&target.heading, &page.space, page.team_arg.as_deref(), None)
            );
            let groups: Vec<_> = wenlan_core::rulesync_team::rule_groups(&page.markdown)
                .into_iter()
                .filter(|group| group.heading.as_deref() == Some(target.heading.as_str()))
                .collect();
            let group = match groups.as_slice() {
                [group] => group,
                [] => bail!("{}", team_lock::NOT_ON_PAGE),
                _ => bail!("{}", team_lock::REPEATED),
            };
            // Everything the lock covers, as the team server cuts it: from
            // the heading to the next one, lines a tile leaves out included.
            let as_locked = TeamRuleLock {
                heading: target.heading.clone(),
                reason,
                by: None,
                at: String::new(),
            };
            let text = match wenlan_core::rulesync_team::locked_spans(&page.markdown, &[as_locked])
                .as_slice()
            {
                [span] => page.markdown[span.clone()].to_string(),
                _ => format!("## {}\n{}", target.heading, group.body),
            };
            for line in printable(&text).lines() {
                shown.push_str(&format!("    {line}\n"));
            }
            now(&mut shown);
            let current = page
                .locked
                .iter()
                .find(|lock| lock.heading == target.heading)
                .map(|lock| lock.reason);
            match current.filter(|was| *was != reason) {
                Some(was) => format!(
                    "Lock \"{rule}\" for {} {place} for {} instead of {}? {WHAT_A_LOCK_DOES}",
                    page.team,
                    reason.as_str(),
                    was.as_str()
                ),
                None => format!(
                    "Lock \"{rule}\" for {} {place}, for {}? {WHAT_A_LOCK_DOES}",
                    page.team,
                    reason.as_str()
                ),
            }
        }
        None => {
            now(&mut shown);
            if copies.len() > 1 {
                // Every copy is shown; the yes takes all of them off.
                format!(
                    "The team's list of locks holds \"{rule}\" {} times. Unlock all of them for {} {place}? {WHAT_AN_UNLOCK_DOES}",
                    copies.len(),
                    page.team
                )
            } else {
                format!(
                    "Unlock \"{rule}\" for {} {place}? {WHAT_AN_UNLOCK_DOES}",
                    page.team
                )
            }
        }
    };
    Ok((shown, question))
}

/// Locks (`reason`) or unlocks one team rule after the person's typed yes,
/// then says what changed and the command that undoes it.
async fn change_lock(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    target: &LockTarget,
    reason: Option<TeamLockReason>,
) -> Result<()> {
    let page = lock_page(client, target, reason.is_some()).await?;
    // The rule and the question go to the person; with `--format json`
    // they go to stderr, so stdout holds only the answer.
    let json = format == ResolvedFormat::Json;
    let mut say: Box<dyn Write> =
        if (json || !io::stdout().is_terminal()) && io::stderr().is_terminal() {
            Box::new(io::stderr())
        } else {
            Box::new(io::stdout())
        };
    let copies = copies_seen(&page, &target.heading);
    let (shown, question) = before_the_yes(&page, target, reason)?;
    write!(say, "{shown}")?;
    if !person_says_yes(&mut io::stdin().lock(), &mut say, &question)? {
        writeln!(say, "Nothing changed.")?;
        return Ok(());
    }
    let answer = match reason {
        Some(reason) => {
            let head = page
                .head
                .clone()
                .ok_or_else(|| anyhow::anyhow!("{}", team_lock::NO_RULES_THERE))?;
            client
                .team_rules_lock(&wenlan_types::team::TeamRuleLockRequest {
                    team: page.send_team.clone(),
                    space: page.space.clone(),
                    heading: target.heading.clone(),
                    reason,
                    head,
                    undo: lock_seen(&page, &target.heading),
                })
                .await?
        }
        None => {
            client
                .team_rules_unlock(&wenlan_types::team::TeamRuleUnlockRequest {
                    team: page.send_team.clone(),
                    space: page.space.clone(),
                    heading: target.heading.clone(),
                    undo: lock_seen(&page, &target.heading),
                    copies: if copies.len() > 1 {
                        copies.iter().map(|lock| lock.at.clone()).collect()
                    } else {
                        Vec::new()
                    },
                })
                .await?
        }
    };
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&answer)?,
        ResolvedFormat::Table => {
            print!("{}", describe_lock_answer(&answer, &page, target))
        }
    }
    Ok(())
}

/// What a lock or an unlock did, with the command that undoes it: the
/// way back to what the team server says was there before (`answer.was`),
/// never to what this computer last received.
fn describe_lock_answer(
    answer: &wenlan_types::team::TeamRuleLockAnswer,
    page: &LockPage,
    target: &LockTarget,
) -> String {
    let rule = one_line(&target.heading);
    let place = where_on_team(&page.space);
    let team = &page.team;
    let mut out = String::new();
    match (answer.locked, answer.reason) {
        (true, Some(reason)) if answer.unchanged => out.push_str(&format!(
            "\"{rule}\" is already locked for {} for {team} {place}. Nothing changed.\n",
            reason.as_str()
        )),
        (true, Some(reason)) => out.push_str(&format!(
            "Locked \"{rule}\" for {team} {place}, for {}. Teammates get it at their next sync, last in their AI tools, where it wins over their own rules.\n",
            reason.as_str()
        )),
        (false, _) if answer.unchanged => out.push_str(&format!(
            "\"{rule}\" is not locked for {team} {place}. Nothing changed.\n"
        )),
        (false, _) => out.push_str(&format!(
            "Unlocked \"{rule}\" for {team} {place}. It stays one of the team's rules; each teammate's own rules win over it again from their next sync.\n"
        )),
        (true, None) => out.push_str(&format!("Locked \"{rule}\" for {team} {place}.\n")),
    }
    if let Some(note) = &answer.note {
        out.push_str(&one_line(note));
        out.push('\n');
    }
    // A fresh lock is undone by unlocking; an unlock or a changed reason,
    // by locking with the reason it had. An unlock whose answer does not
    // say that reason gets no Undo line rather than a wrong one.
    // Taking every copy of a doubled lock off is a repair: no one command
    // puts the copies back, so it has no Undo line either.
    // A lock that did not hold is not put back by one command either.
    let repaired = !answer.locked
        && (copies_seen(page, &target.heading).len() > 1
            || page
                .inactive
                .iter()
                .any(|lock| lock.heading == target.heading));
    if !answer.unchanged && !repaired && (answer.locked || answer.was.is_some()) {
        let undo = lock_command(
            &target.heading,
            &page.space,
            page.team_arg.as_deref(),
            answer.was,
        );
        out.push_str(&format!("To undo: {undo}\n"));
    }
    out
}

/// The team host's Rules, page by page, with each page's locked rules:
/// why, who and when (UX-RULE-SHARE-8).
fn describe_shared(shared: &wenlan_types::team::TeamRulesShared) -> String {
    let mut out = format!("Team: {}\n", one_line(&shared.team));
    if shared.locks_unreadable {
        out.push_str(team_lock::LOCKS_UNREADABLE);
        out.push('\n');
    }
    let mut any_locked = false;
    for scope in &shared.scopes {
        out.push_str(&format!(
            "\n{}\n{}\n",
            one_line(&scope.space),
            printable(&scope.markdown)
        ));
        // A heading with a copy that does not hold is said once, inactive.
        let holding: Vec<TeamRuleLock> = scope
            .locked
            .iter()
            .filter(|lock| !scope.inactive.iter().any(|off| off.heading == lock.heading))
            .cloned()
            .collect();
        any_locked |= !holding.is_empty();
        let mut said = std::collections::BTreeSet::new();
        out.push_str(&lock_lines(&holding, ""));
        for lock in scope
            .inactive
            .iter()
            .filter(|lock| said.insert(&lock.heading))
        {
            out.push_str(&format!(
                "\"{}\": {LOCK_INACTIVE}\n",
                one_line(&lock.heading)
            ));
        }
    }
    if any_locked {
        out.push_str(&format!(
            "\nLocked rules stay on for every teammate and win over their own rules. Unlock one with: {}\n",
            lock_command("HEADING", "NAME", None, None)
        ));
    } else if shared.scopes.iter().any(|scope| !scope.inactive.is_empty()) {
        out.push_str(&format!(
            "\nUnlock one with: {}\n",
            lock_command("HEADING", "NAME", None, None)
        ));
    }
    out
}

/// One line per lock: "Locked for safety by NAME on 2026-12-11: HEADING".
fn lock_lines(locks: &[TeamRuleLock], indent: &str) -> String {
    let mut out = String::new();
    for lock in locks {
        out.push_str(&format!(
            "{indent}Locked for {}{}: {}\n",
            lock.reason.as_str(),
            by_and_on(lock),
            one_line(&lock.heading)
        ));
    }
    out
}

/// Who set a lock and on which day, as far as the team says.
fn by_and_on(lock: &TeamRuleLock) -> String {
    let by = lock
        .by
        .as_deref()
        .map(|by| format!(" by {}", one_line(by)))
        .unwrap_or_default();
    // A time that does not read as a date is left out.
    let on = chrono::DateTime::parse_from_rfc3339(&lock.at)
        .ok()
        .and_then(|_| lock.at.get(..10))
        .map(|day| format!(" on {day}"))
        .unwrap_or_default();
    format!("{by}{on}")
}

/// Each team, when its Rules last arrived and whether its server answered
/// last time, then each page under where it applies, then the pages this
/// computer kept out and why. Plain words; no ids.
fn describe_received(received: &TeamRulesReceived) -> String {
    const ON_THE_HOST: &str = "This computer hosts the team, so it receives no team rules from it. See the team's rules here with: wenlan team rules shared\n";
    if received.teams.is_empty() {
        return if received.hosts_team {
            ON_THE_HOST.into()
        } else {
            "This computer is on no team, so it has received no team rules.\n".into()
        };
    }
    let mut out = String::new();
    if received.hosts_team {
        out.push_str(ON_THE_HOST);
        out.push('\n');
    }
    if received.tool_sync_off {
        out.push_str(TOOL_SYNC_OFF);
        out.push('\n');
    }
    for team in &received.teams {
        let name = team_name(team.team.as_deref(), &team.url);
        out.push_str(&format!("Team: {name}\n"));
        match &team.fetched_at {
            Some(at) => out.push_str(&format!("  Last received: {}\n", one_line(at))),
            None if team.link_ended || team.not_asked => {}
            None => out.push_str("  Nothing received yet.\n"),
        }
        if team.link_ended {
            out.push_str(&format!("  {}\n", super::LINK_ENDED));
        } else if team.not_asked {
            out.push_str("  Not checked yet: Wenlan asks the team server within a few minutes.\n");
        } else if !team.reachable {
            out.push_str(if team.fetched_at.is_some() {
                "  The team server did not send its rules last time; these are the ones received before.\n"
            } else {
                "  The team server has not sent its rules yet; Wenlan asks again by itself.\n"
            });
        } else if team.fetched_at.is_some()
            && team.scopes.is_empty()
            && team.refused.is_empty()
            && team.skills.is_empty()
            && team.refused_skills.is_empty()
        {
            out.push_str("  The team has no rules for you yet.\n");
        }
        let locked_everywhere: usize = team
            .scopes
            .iter()
            .filter(|scope| scope.place == TeamRulesPlace::Everywhere)
            .map(|scope| scope.locked.len())
            .sum();
        if team.everywhere_off && locked_everywhere > 0 && !received.tool_sync_off {
            out.push_str(&format!(
                "  Everywhere rules: off on this computer, except {} the team locked, which {} in your AI tools' files. Turn the rest on with: wenlan team rules everywhere on --team {}\n",
                locked_count(locked_everywhere),
                if locked_everywhere == 1 { "stays" } else { "stay" },
                command_name(team.team.as_deref(), &team.url)
            ));
        } else if team.everywhere_off {
            out.push_str(&format!(
                "  Everywhere rules: off on this computer, so they are not in your AI tools' files. Turn them on with: wenlan team rules everywhere on --team {}\n",
                command_name(team.team.as_deref(), &team.url)
            ));
        } else if !received.tool_sync_off
            && team
                .scopes
                .iter()
                .any(|scope| scope.place == TeamRulesPlace::Everywhere)
        {
            out.push_str(&format!(
                "  Everywhere rules: in your AI tools' own rule files, after your own rules, which win when they disagree. Keep them out with: wenlan team rules everywhere off --team {}\n",
                command_name(team.team.as_deref(), &team.url)
            ));
        }
        for scope in &team.scopes {
            out.push_str(&format!("\n  {}\n", place(&scope.place)));
            for line in printable(&scope.markdown).lines() {
                out.push_str("      ");
                out.push_str(line);
                out.push('\n');
            }
            out.push_str(&describe_locks(
                &scope.place,
                &scope.locked,
                team.team.as_deref(),
                received.tool_sync_off,
            ));
            // A second copy of a lock that holds is not an inactive lock:
            // the rule is locked, and the team's list holds it twice.
            let mut said = std::collections::BTreeSet::new();
            for lock in scope
                .inactive
                .iter()
                .filter(|lock| said.insert(&lock.heading))
            {
                let rule = one_line(&lock.heading);
                if scope.locked.iter().any(|held| held.heading == lock.heading) {
                    let space = match &scope.place {
                        TeamRulesPlace::Everywhere => wenlan_core::rulesync_team::SPACE,
                        TeamRulesPlace::Project { space, .. } => space,
                    };
                    out.push_str(&format!(
                        "    \"{rule}\": Locked twice: the team's list of locks holds this rule more than once. The team's owner takes every copy off on the computer that hosts the team with: {}\n",
                        lock_command(&lock.heading, space, None, None)
                    ));
                } else {
                    out.push_str(&format!("    \"{rule}\": {LOCK_INACTIVE}\n"));
                }
            }
        }
        for scope in &team.refused {
            let why = match scope.reason {
                TeamRulesRefusal::KeyLike => "a line looks like a password or key",
                TeamRulesRefusal::TooLarge => "they are larger than one rules page may be",
            };
            let which = match &scope.place {
                TeamRulesPlace::Everywhere => "the team-wide rules".to_string(),
                // The name was not kept: it looked like a password or key.
                TeamRulesPlace::Project { space, .. } if space.trim().is_empty() => {
                    "the rules for one of the team's projects (its name looks like a password or key too)".to_string()
                }
                TeamRulesPlace::Project { space, .. } => {
                    format!("the rules for the project \"{}\"", one_line(space))
                }
            };
            out.push_str(&format!(
                "\n  Not kept: {which}, because {why}. Ask the team owner to change them.\n"
            ));
        }
        out.push_str(&describe_received_skills(team, received.tool_sync_off));
        out.push_str(&describe_own_offers(&team.offers));
        out.push_str(&describe_own_skill_offers(&team.skill_offers));
        out.push('\n');
    }
    out.push_str(PROJECT_RULES_GO);
    out
}

/// The skills a team shared, each with where it applies and whether it is
/// in use here, then those this computer kept out and why (never their
/// names). Nothing when the team shared none (UX-SKILL-SHARE-2).
fn describe_received_skills(team: &TeamRulesReceivedTeam, tool_sync_off: bool) -> String {
    if team.skills.is_empty() && team.refused_skills.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n  Skills the team shares:\n");
    for skill in &team.skills {
        let held = match (&skill.held, &skill.place) {
            (Some(TeamSkillHeld::YoursUsed), TeamRulesPlace::Everywhere) => {
                Some("yours is used here: you have your own skill of that name".to_string())
            }
            (Some(TeamSkillHeld::YoursUsed), TeamRulesPlace::Project { space, .. }) => Some(format!(
                "in the project \"{}\": not put in your copy of its repository, which already has a skill of that name",
                one_line(space)
            )),
            (Some(TeamSkillHeld::SameName), TeamRulesPlace::Everywhere) => Some(
                "skipped: another team shares a skill of the same name, so neither is in your AI tools. Ask the team owners to rename one".to_string(),
            ),
            (Some(TeamSkillHeld::SameName), TeamRulesPlace::Project { space, .. }) => Some(format!(
                "in the project \"{}\": skipped, because another team Space shares a skill of the same name for that repository. Ask the team owners to rename one",
                one_line(space)
            )),
            (Some(TeamSkillHeld::FolderUnreadable), _) => Some(
                "skipped: Wenlan could not read a skills folder where it goes (a linked or unreadable folder). Run wenlan rules sync to see which".to_string(),
            ),
            (None, _) => None,
        };
        let state = match &skill.place {
            _ if held.is_some() => held.unwrap_or_default(),
            TeamRulesPlace::Everywhere if team.everywhere_off => {
                "off on this computer, like the team's Everywhere rules".to_string()
            }
            TeamRulesPlace::Everywhere if tool_sync_off => {
                "not updated while tool sync is off; a copy already in your AI tools' skills folders stays".to_string()
            }
            _ if tool_sync_off => {
                "not in your AI tools while tool sync is off, apart from a copy you changed".to_string()
            }
            TeamRulesPlace::Everywhere => "in your AI tools' own skills folders".to_string(),
            TeamRulesPlace::Project { space, repository } => {
                let at = match repository {
                    TeamRulesRepository::Here => "in your copy of its repository, hidden from Git",
                    TeamRulesRepository::NotHere => {
                        "goes into a copy of its repository once one is on this computer"
                    }
                    TeamRulesRepository::NotLinked => {
                        "waits until the team links a repository to it"
                    }
                };
                format!("in the project \"{}\": {at}", one_line(space))
            }
        };
        let place = match skill.place {
            TeamRulesPlace::Everywhere => "Everywhere",
            TeamRulesPlace::Project { .. } => "One project",
        };
        out.push_str(&format!(
            "    {}  {place}  {state}\n",
            one_line(&skill.name)
        ));
    }
    for refused in &team.refused_skills {
        let why = match refused.reason {
            TeamSkillRefusal::KeyLike => "a line looks like a password or key",
            TeamSkillRefusal::NotText => "it is not plain text in the shared skill format",
            TeamSkillRefusal::PlaceFull => {
                "the team shares more skills, or more text, there than Wenlan takes for one project or for Everywhere"
            }
        };
        let which = match &refused.place {
            TeamRulesPlace::Everywhere => "a skill shared Everywhere".to_string(),
            TeamRulesPlace::Project { space, .. } => {
                format!("a skill for the project \"{}\"", one_line(space))
            }
        };
        out.push_str(&format!(
            "    Not kept: {which}, because {why}. Ask the team owner to change it.\n"
        ));
    }
    if team.skills.iter().any(|skill| {
        skill.place == TeamRulesPlace::Everywhere && skill.held.is_none() && !team.everywhere_off
    }) {
        out.push_str(&format!(
            "  The team's Everywhere skills follow the same switch as its Everywhere rules: wenlan team rules everywhere off --team {}\n",
            command_name(team.team.as_deref(), &team.url)
        ));
    }
    out
}

/// The member's own offers to a team's Rules and where each stands, with
/// how to take back one that waits. Nothing when there are none.
fn describe_own_offers(offers: &[TeamRulesOwnOffer]) -> String {
    if offers.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n  Your offers to the team's rules:\n");
    for offer in offers {
        let page = if offer.space == wenlan_core::rulesync_team::SPACE {
            "Everywhere".to_string()
        } else {
            format!("In the project \"{}\"", one_line(&offer.space))
        };
        let state = match offer.state {
            TeamRulesOfferState::Open => "waiting",
            TeamRulesOfferState::Accepted => "accepted",
            TeamRulesOfferState::NotNow => "not now",
            TeamRulesOfferState::Stale => "out of date – offer again",
        };
        out.push_str(&format!(
            "    {}  {page}  {state}  (offered {})\n",
            one_line(&offer.id),
            one_line(&offer.offered_at)
        ));
    }
    if offers.iter().any(|offer| {
        matches!(
            offer.state,
            TeamRulesOfferState::Open | TeamRulesOfferState::Stale
        )
    }) {
        out.push_str("  Take back one that waits with: wenlan team rules offer --withdraw ID\n");
    }
    out
}

/// The member's own offers to a team's shared skills and where each
/// stands, with how to take back one that waits (UX-SKILL-SHARE-4).
/// Nothing when there are none.
fn describe_own_skill_offers(offers: &[TeamSkillOwnOffer]) -> String {
    if offers.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n  Your offers to the team's skills:\n");
    for offer in offers {
        let place = if offer.space == "everyone" {
            "Everywhere".to_string()
        } else {
            format!("In the project \"{}\"", one_line(&offer.space))
        };
        let state = match offer.state {
            TeamRulesOfferState::Open => "waiting",
            TeamRulesOfferState::Accepted => "accepted",
            TeamRulesOfferState::NotNow => "not now",
            TeamRulesOfferState::Stale => "out of date – offer again",
        };
        out.push_str(&format!(
            "    {}  {}  {place}  {state}  (offered {})\n",
            one_line(&offer.id),
            one_line(&offer.name),
            one_line(&offer.offered_at)
        ));
    }
    if offers.iter().any(|offer| {
        matches!(
            offer.state,
            TeamRulesOfferState::Open | TeamRulesOfferState::Stale
        )
    }) {
        out.push_str("  Take back one that waits with: wenlan team skills offer --withdraw ID\n");
    }
    out
}

const TOOL_SYNC_OFF: &str = "Tool sync is off on this computer, so Wenlan takes the team's rules out of your AI tools' files. A team section you changed by hand, or one in a file Wenlan cannot safely write, stays there until you delete it. In a copy of a repository it goes too, and Wenlan keeps a copy of your edits. Turn tool sync on with: wenlan rules on\n";

const PROJECT_RULES_GO: &str = "A project's rules go into the local rule files Wenlan keeps for a copy of its repository (wenlan repo rules-checkout).\n";

/// A team's name, or its address before it is named.
fn team_name(team: Option<&str>, url: &str) -> String {
    team.map_or_else(|| format!("the team at {}", one_line(url)), one_line)
}

/// How to name a team in a command: its name, quoted when it has spaces,
/// or its address.
fn command_name(team: Option<&str>, url: &str) -> String {
    let name = team.map_or_else(|| one_line(url), one_line);
    if name.contains(char::is_whitespace) {
        format!("\"{}\"", name.replace('"', "\\\""))
    } else {
        name
    }
}

/// What the Everywhere switch did, and when the tool files change.
fn describe_everywhere(answer: &TeamRulesEverywhereAnswer) -> String {
    let name = team_name(answer.team.as_deref(), &answer.url);
    let mut out = if answer.on {
        format!("The Everywhere rules of {name} are on for this computer: they go into your AI tools' rule files at the next sync, after your own rules, which win when they disagree.\n")
    } else {
        format!("The Everywhere rules of {name} are off for this computer: the next sync takes them out of your AI tools' rule files. They are still received; see them with: wenlan team rules received\n")
    };
    if answer.locked_stay > 0 && !answer.tool_sync_off {
        let one = answer.locked_stay == 1;
        out.push_str(&format!(
            "The {} {name} locked {} on either way: written last in your AI tools' rule files, {} over your own rules.\n",
            locked_count(answer.locked_stay),
            if one { "stays" } else { "stay" },
            if one { "it wins" } else { "they win" },
        ));
    }
    if answer.tool_sync_off {
        out.push_str(TOOL_SYNC_OFF);
    } else {
        out.push_str(&format!(
            "Sync now with: {}\n",
            wenlan_types::rulesync::SYNC_COMMAND
        ));
    }
    out
}

/// "1 rule" or "N rules".
fn locked_count(count: usize) -> String {
    if count == 1 {
        "1 rule".into()
    } else {
        format!("{count} rules")
    }
}

/// The rules a team locked on one received page: each with why, who and
/// when, and that it is written last and wins (UX-RULE-SHARE-9). Nothing
/// when none is locked.
fn describe_locks(
    place: &TeamRulesPlace,
    locks: &[wenlan_types::team::TeamRuleLock],
    team: Option<&str>,
    tool_sync_off: bool,
) -> String {
    let mut out = lock_lines(locks, "    ");
    if !locks.is_empty() {
        let (space, files, off) = match place {
            TeamRulesPlace::Everywhere => (
                wenlan_core::rulesync_team::SPACE.to_string(),
                "your AI tools' rule files",
                ", even with the team's Everywhere rules off here",
            ),
            TeamRulesPlace::Project { space, .. } => {
                (one_line(space), "the project's rule files", "")
            }
        };
        let offer = offer_command(&space, team, "FILE");
        let written = if tool_sync_off {
            format!("Once tool sync is on, locked rules are written last in {files} and win over your own rules{off}")
        } else {
            format!("Locked rules are written last in {files} and win over your own rules{off}")
        };
        out.push_str(&format!(
            "    {written}. To change one, offer a change: {offer}\n"
        ));
    }
    out
}

/// Where a received page applies, in words.
fn place(place: &TeamRulesPlace) -> String {
    match place {
        TeamRulesPlace::Everywhere => "Everywhere".into(),
        TeamRulesPlace::Project { space, repository } => {
            let repository = match repository {
                TeamRulesRepository::Here => "its repository is on this computer",
                TeamRulesRepository::NotHere => "its repository is not on this computer yet",
                TeamRulesRepository::NotLinked => "the team has not linked a repository to it yet",
            };
            format!("In the project \"{}\" ({repository})", one_line(space))
        }
    }
}

/// Who offers the change and where, when, each group of rules it changes
/// (before and after), and why it cannot be accepted when the team's
/// rules moved on since.
fn describe(proposal: &TeamRulesHostProposal) -> String {
    let mut out = describe_change(proposal);
    if proposal.stale {
        out.push_str(&format!("  {}\n", stale_note(proposal)));
    }
    out
}

/// [`describe`] without the note on a stale change.
fn describe_change(proposal: &TeamRulesHostProposal) -> String {
    let mut place = if proposal.space == wenlan_core::rulesync_team::SPACE {
        "Everywhere".to_string()
    } else {
        format!("\"{}\"", one_line(&proposal.space))
    };
    // On a computer that decides for a team hosted elsewhere, the team.
    if let Some(team) = proposal.team.as_deref().map(one_line) {
        place = format!("{place} in {team}");
    }
    let what = if proposal.by_owner {
        format!("Your change to {place}")
    } else {
        format!("{} a change to {place}", who_offers(proposal))
    };
    let mut out = format!(
        "{}  {what}  {}\n",
        one_line(&proposal.proposal.id),
        one_line(&proposal.proposal.proposed_at),
    );
    let indented = |out: &mut String, text: &str, indent: &str| {
        for line in printable(text).lines() {
            out.push_str(indent);
            out.push_str(line);
            out.push('\n');
        }
    };
    if proposal.changes.is_empty() {
        indented(&mut out, &proposal.proposal.markdown, "    ");
    }
    for change in &proposal.changes {
        let heading = change.heading.as_deref().map_or_else(
            || "Rules without a heading".to_string(),
            |h| format!("## {}", one_line(h)),
        );
        let what = match (change.before.is_empty(), change.after.is_empty()) {
            (true, _) => " (new)",
            (_, true) => " (taken away)",
            _ => "",
        };
        out.push_str(&format!("  {heading}{what}\n"));
        if !change.before.is_empty() {
            out.push_str("    Before:\n");
            indented(&mut out, &change.before, "      ");
        }
        if !change.after.is_empty() {
            out.push_str("    After:\n");
            indented(&mut out, &change.after, "      ");
        }
    }
    out
}

/// "Amy offers", "Amy's AI tool offers", or "Someone offers" when no
/// person is recorded (an edit made in a tool's rules file).
fn who_offers(proposal: &TeamRulesHostProposal) -> String {
    match (proposal.author_name.as_deref(), proposal.by_ai_tool) {
        (Some(name), true) => format!("{}'s AI tool offers", one_line(name)),
        (Some(name), false) => format!("{} offers", one_line(name)),
        (None, true) => "An AI tool offers".to_string(),
        (None, false) => "Someone offers".to_string(),
    }
}

/// Why a stale change cannot be accepted, and what to do instead.
fn stale_note(proposal: &TeamRulesHostProposal) -> String {
    if proposal.by_owner {
        return "The team's rules changed after you made this change: choose Not now and propose it again.".to_string();
    }
    let name = proposal
        .author_name
        .as_deref()
        .map_or_else(|| "whoever offered it".to_string(), one_line);
    format!(
        "The team's rules changed after this was offered: choose Not now and ask {name} to offer again."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use wenlan_types::team::{TeamRuleGroupChange, TeamRulesProposal};

    #[test]
    fn a_refused_proposal_points_a_teammate_to_offer() {
        let generic = wenlan_core::rulesync_team::ReviewError::Forbidden.to_string();
        let said = plain_propose_refusal(anyhow::anyhow!("{generic}")).to_string();
        assert_eq!(said, PROPOSE_ON_A_TEAMMATES_COMPUTER);
        assert!(said.ends_with("wenlan team rules offer --space NAME FILE"));
        let other = plain_propose_refusal(anyhow::anyhow!("no such Space")).to_string();
        assert_eq!(other, "no such Space");
    }

    fn offered(changes: Vec<TeamRuleGroupChange>) -> TeamRulesHostProposal {
        TeamRulesHostProposal {
            space: "everyone".into(),
            author_name: None,
            by_ai_tool: false,
            by_owner: false,
            stale: false,
            changes,
            team: None,
            proposal: TeamRulesProposal {
                id: "abc".into(),
                author: "member-1".into(),
                markdown: "Ship behind a flag.\nWrite the test first.".into(),
                base: "base".into(),
                proposed_at: "2026-11-27T00:00:00Z".into(),
            },
        }
    }

    #[test]
    fn a_proposal_without_a_recorded_person_shows_someone() {
        let mut proposal = offered(Vec::new());
        assert_eq!(
            describe(&proposal),
            "abc  Someone offers a change to Everywhere  2026-11-27T00:00:00Z\n    Ship behind a flag.\n    Write the test first.\n"
        );
        proposal.author_name = Some("Amy".into());
        assert!(describe(&proposal).contains("Amy offers a change to Everywhere"));
        proposal.by_ai_tool = true;
        proposal.space = "Roadmap".into();
        assert!(describe(&proposal).contains("Amy's AI tool offers a change to \"Roadmap\""));
    }

    #[test]
    fn a_change_on_a_team_hosted_elsewhere_names_the_team() {
        let mut proposal = offered(Vec::new());
        proposal.author_name = Some("Amy".into());
        proposal.team = Some("Acme".into());
        let said = describe(&proposal);
        assert!(
            said.starts_with("abc  Amy offers a change to Everywhere in Acme  "),
            "{said}"
        );
    }

    #[test]
    fn the_owners_own_change_reads_your_change() {
        let mut proposal = offered(Vec::new());
        proposal.author_name = Some("Olivia".into());
        proposal.by_owner = true;
        assert!(describe(&proposal).starts_with("abc  Your change to Everywhere  "));
        proposal.stale = true;
        assert!(describe(&proposal).ends_with(
            "  The team's rules changed after you made this change: choose Not now and propose it again.\n"
        ));
    }

    #[test]
    fn an_offer_shows_each_changed_group_and_says_when_it_is_stale() {
        let mut proposal = offered(vec![
            TeamRuleGroupChange {
                heading: Some("Writing".into()),
                before: "- Keep it short.".into(),
                after: "- Keep it shorter.".into(),
            },
            TeamRuleGroupChange {
                heading: Some("Review".into()),
                before: String::new(),
                after: "- Read the diff twice.".into(),
            },
        ]);
        proposal.author_name = Some("Amy".into());
        assert_eq!(
            describe(&proposal),
            "abc  Amy offers a change to Everywhere  2026-11-27T00:00:00Z\n  ## Writing\n    Before:\n      - Keep it short.\n    After:\n      - Keep it shorter.\n  ## Review (new)\n    After:\n      - Read the diff twice.\n"
        );
        proposal.stale = true;
        assert!(describe(&proposal).ends_with(
            "  The team's rules changed after this was offered: choose Not now and ask Amy to offer again.\n"
        ));
    }
}

#[cfg(test)]
mod share_command_tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: TeamRulesCmd,
    }

    #[test]
    fn share_and_unshare_name_their_own_space_and_refuse_an_ai_tool() {
        for action in ["share", "unshare"] {
            let cli = Cli::try_parse_from([
                "rules",
                action,
                "--rule",
                "Always test",
                "--space",
                "Roadmap",
            ])
            .unwrap();
            assert!(cli.command.names_a_space());
            assert!(cli.command.require_person(true).is_err());
        }
        let cli = Cli::try_parse_from(["rules", "share", "--rule", "Always test"]).unwrap();
        let TeamRulesCmd::Share { space, .. } = &cli.command else {
            panic!("share");
        };
        assert_eq!(space, wenlan_core::rulesync_team::SPACE);
        let cli = Cli::try_parse_from(["rules", "shared"]).unwrap();
        assert!(!cli.command.names_a_space());
        assert!(cli.command.require_person(true).is_err());
    }

    #[test]
    fn the_yes_names_the_page_version_it_read() {
        let shared: wenlan_types::team::TeamRulesShared =
            serde_json::from_value(serde_json::json!({"team": "Fixture team", "scopes": [
                {"space": "everyone", "markdown": "", "head": null},
                {"space": "Roadmap", "markdown": "## Writing\n", "head": "abc123"}
            ]}))
            .unwrap();
        assert_eq!(seen_head(&shared, "Roadmap").as_deref(), Some("abc123"));
        assert_eq!(seen_head(&shared, "everyone"), None);
        assert_eq!(seen_head(&shared, "Nowhere"), None);
    }

    /// The share question shows the rule's text, and the yes sends exactly
    /// that text, so the daemon can refuse a rule changed since.
    #[test]
    fn the_share_question_shows_the_text_it_sends() {
        let personal = "# Mine\n\n## Writing\n- Keep it short. <!-- private -->\n\n## Review\n- Read the diff twice.\n";
        let mine = Mine {
            shared: personal,
            tools: Vec::new(),
            team_copy: None,
            replacing: None,
        };
        let personal = &mine;
        let mut out = Vec::new();
        let sent = ask_to_change(
            &mut io::Cursor::new("y\n"),
            &mut out,
            Some(personal),
            "Writing",
            "Roadmap",
        )
        .unwrap();
        let said = String::from_utf8(out).unwrap();
        assert!(
            said.contains("## Writing\n\n    - Keep it short."),
            "{said}"
        );
        assert!(
            !said.contains("private") && !said.contains("Read the diff"),
            "{said}"
        );
        assert!(
            said.contains(
                "Share \"Writing\" from your rules with the team in \"Roadmap\", as shown above?"
            ),
            "{said}"
        );
        assert_eq!(sent, Some(Some("- Keep it short.".to_string())));
        // No yes, nothing sent.
        let sent = ask_to_change(
            &mut io::Cursor::new("n\n"),
            &mut Vec::new(),
            Some(personal),
            "Writing",
            "everyone",
        )
        .unwrap();
        assert_eq!(sent, None);
        // A take-back sends no text.
        let sent = ask_to_change(
            &mut io::Cursor::new("y\n"),
            &mut Vec::new(),
            None,
            "Writing",
            "everyone",
        )
        .unwrap();
        assert_eq!(sent, Some(None));
        // A rule not in the person's rules is not asked about.
        let error = ask_to_change(
            &mut io::Cursor::new("y\n"),
            &mut Vec::new(),
            Some(personal),
            "Missing",
            "everyone",
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("\"Missing\" is not one of your rules"),
            "{error}"
        );
    }

    /// `--not-now` sets a change aside; the older `--reject` still works
    /// but is not shown; one answer is required, and only one.
    #[test]
    fn decide_takes_not_now_and_the_hidden_reject() {
        for flag in ["--not-now", "--reject"] {
            let cli = Cli::try_parse_from(["rules", "proposals", "decide", "abc", flag]).unwrap();
            let TeamRulesCmd::Proposals {
                command:
                    Some(TeamRulesProposalsCmd::Decide {
                        id,
                        accept,
                        not_now,
                    }),
            } = cli.command
            else {
                panic!("expected decide");
            };
            assert_eq!(
                (id.as_str(), accept, not_now),
                ("abc", false, true),
                "{flag}"
            );
        }
        assert!(Cli::try_parse_from(["rules", "proposals", "decide", "abc"]).is_err());
        assert!(Cli::try_parse_from([
            "rules",
            "proposals",
            "decide",
            "abc",
            "--accept",
            "--not-now"
        ])
        .is_err());
        let help = {
            use clap::CommandFactory;
            let mut command = Cli::command();
            let decide = command
                .find_subcommand_mut("proposals")
                .and_then(|proposals| proposals.find_subcommand_mut("decide"))
                .unwrap();
            decide.render_long_help().to_string()
        };
        assert!(
            help.contains("--not-now") && !help.contains("--reject"),
            "{help}"
        );
    }

    #[test]
    fn received_parses_and_needs_the_person() {
        let cli = Cli::try_parse_from(["rules", "received"]).unwrap();
        assert!(matches!(cli.command, TeamRulesCmd::Received));
        assert!(!cli.command.names_a_space());
        assert!(cli.command.require_person(true).is_err());
        assert!(cli.command.require_person(false).is_ok());
    }

    /// A server that was not asked yet, or that no longer accepts this
    /// person's link, is not one that did not send its rules.
    #[test]
    fn received_blames_the_server_only_for_not_answering() {
        let one = |state: &str| {
            describe_received(
                &serde_json::from_value(serde_json::json!({"teams": [
                    {"team": "Acme", "url": "http://a.test:7879", "reachable": false,
                     "scopes": [], state: true}
                ]}))
                .unwrap(),
            )
        };
        assert!(one("not_asked").contains("Not checked yet"));
        assert!(one("link_ended").contains("Your link to this team stopped working."));
        for said in [one("not_asked"), one("link_ended")] {
            assert!(!said.contains("not sen"), "{said}");
            assert!(!said.contains("Nothing received"), "{said}");
        }
    }

    /// Each team, each page under where it applies in plain words, and
    /// the pages kept out; no ids or versions.
    #[test]
    fn received_says_where_each_page_applies() {
        let received: TeamRulesReceived = serde_json::from_value(serde_json::json!({"teams": [
            {"team": "Fixture team", "url": "http://team.test:7879",
             "fetched_at": "2026-12-09T10:00:00Z", "reachable": false,
             "scopes": [
                {"place": {"kind": "everywhere"}, "markdown": "- Write the test first.\n"},
                {"place": {"kind": "project", "space": "Roadmap", "repository": "here"},
                 "markdown": "- Ship behind a flag.\n"},
                {"place": {"kind": "project", "space": "Later", "repository": "not_linked"},
                 "markdown": "- Later.\n"}
             ],
             "refused": [{"place": {"kind": "project", "space": "Deploy", "repository": "not_here"},
                          "reason": "key_like"}]},
            {"url": "http://other.test:7879", "reachable": true, "scopes": []}
        ]}))
        .unwrap();
        let said = describe_received(&received);
        for expected in [
            "Team: Fixture team\n  Last received: 2026-12-09T10:00:00Z\n",
            "did not send its rules last time; these are the ones received before.",
            "\n  Everywhere\n      - Write the test first.\n",
            "In the project \"Roadmap\" (its repository is on this computer)\n      - Ship behind a flag.",
            "In the project \"Later\" (the team has not linked a repository to it yet)",
            "Not kept: the rules for the project \"Deploy\", because a line looks like a password or key.",
            "Team: the team at http://other.test:7879",
            "Nothing received yet.",
            "Everywhere rules: in your AI tools' own rule files, after your own rules, which win when they disagree. Keep them out with: wenlan team rules everywhere off --team \"Fixture team\"",
            "A project's rules go into the local rule files Wenlan keeps",
        ] {
            assert!(said.contains(expected), "{expected:?} in\n{said}");
        }
        assert!(!said.contains("Tool sync is off"), "{said}");
        assert_eq!(
            describe_received(&TeamRulesReceived {
                teams: Vec::new(),
                hosts_team: false,
                tool_sync_off: false,
            }),
            "This computer is on no team, so it has received no team rules.\n"
        );
    }

    /// UX-SKILL-SHARE-2: each received skill says where it applies and
    /// whether it is in use here; one kept out says why, never its name.
    #[test]
    fn received_lists_the_team_skills_and_where_they_apply() {
        let received: TeamRulesReceived = serde_json::from_value(serde_json::json!({"teams": [
            {"team": "Fixture team", "url": "http://team.test:7879",
             "fetched_at": "2026-12-09T10:00:00Z", "reachable": true, "scopes": [],
             "skills": [
                {"name": "ship", "place": {"kind": "everywhere"}},
                {"name": "review", "place": {"kind": "everywhere"}, "held": "yours_used"},
                {"name": "lint", "place": {"kind": "everywhere"}, "held": "same_name"},
                {"name": "notes", "place": {"kind": "everywhere"}, "held": "folder_unreadable"},
                {"name": "draft", "place": {"kind": "project", "space": "Roadmap", "repository": "here"}},
                {"name": "plan", "place": {"kind": "project", "space": "Roadmap", "repository": "here"}, "held": "yours_used"}
             ],
             "refused_skills": [{"place": {"kind": "everywhere"}, "reason": "key_like"}]}
        ]}))
        .unwrap();
        let said = describe_received(&received);
        for expected in [
            "Skills the team shares:\n",
            "    ship  Everywhere  in your AI tools' own skills folders\n",
            "    review  Everywhere  yours is used here: you have your own skill of that name\n",
            "    draft  One project  in the project \"Roadmap\": in your copy of its repository, hidden from Git\n",
            "    lint  Everywhere  skipped: another team shares a skill of the same name",
            "    notes  Everywhere  skipped: Wenlan could not read a skills folder where it goes",
            "    plan  One project  in the project \"Roadmap\": not put in your copy of its repository, which already has a skill of that name\n",
            "Not kept: a skill shared Everywhere, because a line looks like a password or key.",
            "follow the same switch as its Everywhere rules: wenlan team rules everywhere off --team \"Fixture team\"",
        ] {
            assert!(said.contains(expected), "{expected:?} in\n{said}");
        }
        assert!(
            !said.contains("The team has no rules for you yet"),
            "{said}"
        );
    }

    /// On the computer that hosts a team there is no membership to receive
    /// from: it says so and points to the host's own rules.
    #[test]
    fn received_on_the_team_host_points_to_its_own_rules() {
        let received: TeamRulesReceived =
            serde_json::from_value(serde_json::json!({"teams": [], "hosts_team": true})).unwrap();
        let said = describe_received(&received);
        assert!(!said.contains("on no team"), "{said}");
        assert!(said.contains("This computer hosts the team"), "{said}");
        assert!(said.contains("wenlan team rules shared"), "{said}");
    }

    /// A refused page whose Space name was withheld is named without it.
    #[test]
    fn a_refused_page_without_its_name_is_still_described() {
        let received: TeamRulesReceived = serde_json::from_value(serde_json::json!({"teams": [
            {"team": "Fixture team", "url": "http://team.test:7879", "reachable": true,
             "fetched_at": "2026-12-09T10:00:00Z", "scopes": [],
             "refused": [{"place": {"kind": "project", "space": "", "repository": "not_linked"},
                          "reason": "key_like"}]}
        ]}))
        .unwrap();
        let said = describe_received(&received);
        assert!(!said.contains("\"\""), "{said}");
        assert!(
            said.contains("Not kept: the rules for one of the team's projects (its name looks like a password or key too), because"),
            "{said}"
        );
    }

    /// UX-RULE-SHARE-9: `received` shows each locked rule with why, who
    /// and when, says it stays with the team's Everywhere rules off, and
    /// `everywhere off` says how many stay on.
    #[test]
    fn ux_rule_share_9_received_and_everywhere_name_the_locked_rules() {
        let received: TeamRulesReceived = serde_json::from_value(serde_json::json!({
            "teams": [{"team": "Acme", "url": "http://team.test:7879", "reachable": true,
                "fetched_at": "2026-12-11T10:00:00Z", "everywhere_off": true,
                "scopes": [
                    {"place": {"kind": "everywhere"},
                     "markdown": "## Never push to main\n- Open a pull request.\n\n## Style\n- Short.\n",
                     "locked": [{"heading": "Never push to main", "reason": "safety",
                                 "by": "Amy", "at": "2026-12-11T09:00:00Z"}]},
                    {"place": {"kind": "project", "space": "Road map", "repository": "here"},
                     "markdown": "## Keys\n- Ask first.\n",
                     "locked": [{"heading": "Keys", "reason": "permissions",
                                 "at": "2026-12-10T09:00:00Z"}],
                     "inactive": [{"heading": "Keys", "reason": "safety",
                                   "at": "2026-12-10T10:00:00Z"},
                                  {"heading": "Old", "reason": "safety",
                                   "at": "2026-12-09T09:00:00Z"}]}
                ]}]
        }))
        .unwrap();
        let said = describe_received(&received);
        // A lock the team's list holds twice is locked, not inactive, and
        // the line says how the owner repairs the list.
        assert!(
            said.contains("    \"Keys\": Locked twice: the team's list of locks holds this rule more than once. The team's owner takes every copy off on the computer that hosts the team with: wenlan team rules unlock Keys --space \"Road map\"\n"),
            "{said}"
        );
        assert!(!said.contains("\"Keys\": Lock inactive"), "{said}");
        assert!(said.contains("    \"Old\": Lock inactive."), "{said}");
        assert!(
            said.contains("    Locked for safety by Amy on 2026-12-11: Never push to main\n"),
            "{said}"
        );
        assert!(
            said.contains("    Locked for permissions on 2026-12-10: Keys\n"),
            "{said}"
        );
        assert!(
            said.contains("Everywhere rules: off on this computer, except 1 rule the team locked, which stays in your AI tools' files."),
            "{said}"
        );
        assert!(
            said.contains("even with the team's Everywhere rules off here. To change one, offer a change: wenlan team rules offer --space everyone --team Acme FILE"),
            "{said}"
        );
        assert!(
            said.contains(
                "offer a change: wenlan team rules offer --space \"Road map\" --team Acme FILE"
            ),
            "{said}"
        );
        // With tool sync off, nothing is in the files: the text says so.
        let mut sync_off = received.clone();
        sync_off.tool_sync_off = true;
        let said = describe_received(&sync_off);
        assert!(!said.contains("stays in your AI tools' files"), "{said}");
        assert!(
            said.contains("    Once tool sync is on, locked rules are written last in your AI tools' rule files"),
            "{said}"
        );
        let off = describe_everywhere(&TeamRulesEverywhereAnswer {
            team: Some("Acme".into()),
            url: "http://team.test:7879".into(),
            on: false,
            tool_sync_off: true,
            locked_stay: 2,
        });
        assert!(!off.contains("locked stay on"), "{off}");
        let off = describe_everywhere(&TeamRulesEverywhereAnswer {
            team: Some("Acme".into()),
            url: "http://team.test:7879".into(),
            on: false,
            tool_sync_off: false,
            locked_stay: 2,
        });
        assert!(
            off.contains("The 2 rules Acme locked stay on either way: written last in your AI tools' rule files, they win over your own rules."),
            "{off}"
        );
        let on = describe_everywhere(&TeamRulesEverywhereAnswer {
            team: Some("Acme".into()),
            url: "http://team.test:7879".into(),
            on: true,
            tool_sync_off: false,
            locked_stay: 1,
        });
        assert!(
            on.contains("The 1 rule Acme locked stays on either way"),
            "{on}"
        );
    }

    /// UX-RULE-SHARE-3: `everywhere on|off` is the person's only, names
    /// its team, and `received` says when a team's are off or tool sync is.
    #[test]
    fn everywhere_parses_needs_the_person_and_is_listed() {
        let cli =
            Cli::try_parse_from(["rules", "everywhere", "off", "--team", "Fixture team"]).unwrap();
        let TeamRulesCmd::Everywhere { switch, team } = &cli.command else {
            panic!("everywhere");
        };
        assert_eq!(*switch, EverywhereSwitch::Off);
        assert_eq!(team.as_deref(), Some("Fixture team"));
        assert!(!cli.command.names_a_space());
        assert!(cli.command.require_person(true).is_err());
        assert!(cli.command.require_person(false).is_ok());
        let cli = Cli::try_parse_from(["rules", "everywhere", "on"]).unwrap();
        assert!(matches!(
            cli.command,
            TeamRulesCmd::Everywhere {
                switch: EverywhereSwitch::On,
                team: None
            }
        ));
        assert!(Cli::try_parse_from(["rules", "everywhere", "maybe"]).is_err());

        let received: TeamRulesReceived = serde_json::from_value(serde_json::json!({
            "tool_sync_off": true,
            "teams": [{"team": "Fixture", "url": "http://team.test:7879", "reachable": true,
                "fetched_at": "2026-12-09T10:00:00Z", "everywhere_off": true,
                "scopes": [{"place": {"kind": "everywhere"}, "markdown": "- One.\n"}]}]
        }))
        .unwrap();
        let said = describe_received(&received);
        assert!(
            said.starts_with("Tool sync is off on this computer"),
            "{said}"
        );
        assert!(
            said.contains("Everywhere rules: off on this computer, so they are not in your AI tools' files. Turn them on with: wenlan team rules everywhere on --team Fixture"),
            "{said}"
        );
        let said = describe_everywhere(&TeamRulesEverywhereAnswer {
            team: Some("Fixture".into()),
            url: "http://team.test:7879".into(),
            on: false,
            tool_sync_off: false,
            locked_stay: 0,
        });
        assert!(said.contains("are off for this computer"), "{said}");
        assert!(said.contains("still received"), "{said}");
        let sync_now = format!("Sync now with: {}", wenlan_types::rulesync::SYNC_COMMAND);
        assert!(said.contains(&sync_now), "{said}");
        let on = describe_everywhere(&TeamRulesEverywhereAnswer {
            team: Some("Fixture".into()),
            url: "http://team.test:7879".into(),
            on: true,
            tool_sync_off: false,
            locked_stay: 0,
        });
        assert!(on.contains(&sync_now), "{on}");
        // With tool sync off, a sync would not change the files.
        let off_here = describe_everywhere(&TeamRulesEverywhereAnswer {
            team: Some("Fixture".into()),
            url: "http://team.test:7879".into(),
            on: true,
            tool_sync_off: true,
            locked_stay: 0,
        });
        assert!(!off_here.contains(&sync_now), "{off_here}");
    }

    /// A share of a rule the team already has there asks to replace the
    /// team's copy; the same text asks nothing; a rule only in one tool's own
    /// lines names that tool and the step that makes it every tool's rule.
    #[test]
    fn share_again_asks_to_replace_and_a_tool_only_rule_names_the_tool() {
        let mine = Mine {
            shared: "## Reviews\n- Ask for a second review on schema changes and migrations.\n",
            tools: vec![("Claude Code", "## Only here\n- Claude only.\n")],
            team_copy: Some("- Ask for a second review on schema changes.".into()),
            replacing: Some(wenlan_core::rulesync_team::replace::replace(
                "Reviews",
                "- Ask for a second review on schema changes.",
                "- Ask for a second review on schema changes and migrations.",
                &[wenlan_core::rulesync_team::replace::AcceptedChange {
                    author_name: Some("Amy".into()),
                    accepted_at: "2025-12-09T12:00:00Z".into(),
                    changes: vec![wenlan_types::team::TeamRuleGroupChange {
                        heading: Some("Reviews".into()),
                        before: "- Ask for a review.".into(),
                        after: "- Ask for a second review on schema changes.".into(),
                    }],
                }],
            )),
        };
        let mut out = Vec::new();
        let sent = ask_to_change(
            &mut io::Cursor::new("y\n"),
            &mut out,
            Some(&mine),
            "Reviews",
            "everyone",
        )
        .unwrap();
        let said = String::from_utf8(out).unwrap();
        assert!(
            said.contains(
                "Replace the team's \"Reviews\" everywhere with your text, as shown above?"
            ),
            "{said}"
        );
        // Before the yes: what goes from the team's copy and what comes in,
        // and the teammate's accepted change it drops, by name.
        assert!(
            said.contains(
                "What changes in the team's copy (- goes away, + comes in):\n    -- Ask for a second review on schema changes.\n    +- Ask for a second review on schema changes and migrations.\n"
            ),
            "{said}"
        );
        assert!(
            said.contains("This undoes Amy's change you accepted on Dec ")
                && said.contains(", 2025.\n"),
            "{said}"
        );
        assert!(
            said.find("This undoes").unwrap() < said.find("Replace the team's").unwrap(),
            "{said}"
        );
        // A read that does not match the rule's text now asks nothing.
        let moved = Mine {
            shared: mine.shared,
            tools: mine.tools.clone(),
            team_copy: mine.team_copy.clone(),
            replacing: mine
                .replacing
                .clone()
                .map(|entry| wenlan_types::team::TeamRuleReplace {
                    text: "- Older text.".into(),
                    ..entry
                }),
        };
        let mut out = Vec::new();
        let error = ask_to_change(
            &mut io::Cursor::new("y\n"),
            &mut out,
            Some(&moved),
            "Reviews",
            "everyone",
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("Run the command again"),
            "{error}"
        );
        assert!(!String::from_utf8(out).unwrap().contains("Replace"));
        // No read of the change at all: nothing is asked either, and the
        // next step is not only to try again.
        let unread = Mine {
            shared: mine.shared,
            tools: mine.tools.clone(),
            team_copy: mine.team_copy.clone(),
            replacing: None,
        };
        let mut out = Vec::new();
        let error = ask_to_change(
            &mut io::Cursor::new("y\n"),
            &mut out,
            Some(&unread),
            "Reviews",
            "everyone",
        )
        .unwrap_err();
        assert!(error.to_string().contains("wenlan restart"), "{error}");
        assert!(!String::from_utf8(out).unwrap().contains("Replace"));
        assert_eq!(
            sent,
            Some(Some(
                "- Ask for a second review on schema changes and migrations.".to_string()
            ))
        );
        assert_eq!(
            updated_sentence("Reviews", "everyone"),
            "Updated \"Reviews\" for the team."
        );
        assert_eq!(
            updated_sentence("Reviews", "Roadmap"),
            "Updated \"Reviews\" for the team in \"Roadmap\"."
        );

        let same = Mine {
            team_copy: Some("- Ask for a second review on schema changes and migrations.".into()),
            replacing: None,
            ..mine
        };
        let mut out = Vec::new();
        let sent = ask_to_change(
            &mut io::Cursor::new("y\n"),
            &mut out,
            Some(&same),
            "Reviews",
            "everyone",
        )
        .unwrap();
        assert_eq!(sent, None);
        assert!(String::from_utf8(out)
            .unwrap()
            .contains("already have \"Reviews\" as your rules have it"),);

        let error = ask_to_change(
            &mut io::Cursor::new("y\n"),
            &mut Vec::new(),
            Some(&same),
            "Only here",
            "everyone",
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "\"Only here\" is only in Claude Code, so it is not shared. Run `wenlan rules share` to use it in all your tools, then share it with the team."
        );
        assert_eq!(tool_display_name("claude-code"), "Claude Code");
    }

    #[test]
    fn the_question_says_where() {
        assert_eq!(where_on_team("everyone"), "everywhere");
        assert_eq!(where_on_team("Roadmap"), "in \"Roadmap\"");
    }

    /// UX-RULE-SHARE-5: `offer` takes a page and a file (or `-`), or an ID
    /// to take back; an AI tool may run it.
    #[test]
    fn ux_rule_share_5_offer_parses_and_is_open_to_an_ai_tool() {
        let cli = Cli::try_parse_from([
            "rules", "offer", "--space", "everyone", "--team", "Acme", "new.md",
        ])
        .unwrap();
        let TeamRulesCmd::Offer {
            space,
            team,
            file,
            withdraw,
        } = &cli.command
        else {
            panic!("offer");
        };
        assert_eq!(space.as_deref(), Some("everyone"));
        assert_eq!(team.as_deref(), Some("Acme"));
        assert_eq!(file.as_deref(), Some(std::path::Path::new("new.md")));
        assert!(withdraw.is_none());
        assert!(cli.command.names_a_space());
        assert!(cli.command.require_person(true).is_ok());
        let cli = Cli::try_parse_from(["rules", "offer", "--space", "Roadmap", "-"]).unwrap();
        assert!(
            matches!(&cli.command, TeamRulesCmd::Offer { file: Some(file), .. } if file.as_os_str() == "-")
        );
        let cli = Cli::try_parse_from(["rules", "offer", "--withdraw", "abc"]).unwrap();
        assert!(
            matches!(&cli.command, TeamRulesCmd::Offer { withdraw: Some(id), space: None, .. } if id == "abc")
        );
        for wrong in [
            vec!["rules", "offer"],
            vec!["rules", "offer", "new.md"],
            vec!["rules", "offer", "--space", "everyone"],
            vec!["rules", "offer", "--withdraw", "abc", "--space", "everyone"],
            vec!["rules", "offer", "--withdraw", "abc", "new.md"],
        ] {
            assert!(Cli::try_parse_from(&wrong).is_err(), "{wrong:?}");
        }
    }

    fn offer_answer(outcome: serde_json::Value) -> TeamRulesOfferAnswer {
        let mut value = serde_json::json!({"team": "Acme", "url": "http://team.test:7879"});
        value
            .as_object_mut()
            .unwrap()
            .extend(outcome.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    }

    /// UX-RULE-SHARE-5: a sent offer says who decides; each refusal ends
    /// with the next command.
    #[test]
    fn ux_rule_share_5_offer_says_who_decides_and_each_refusal_the_next_step() {
        let again = offer_command("everyone", Some("Fixture team"), "new.md");
        assert_eq!(
            again,
            "wenlan team rules offer --space everyone --team \"Fixture team\" new.md"
        );
        let sent = describe_offer(
            &offer_answer(serde_json::json!({"outcome": "sent", "id": "abc", "space": "everyone"})),
            Some(&again),
            false,
        );
        assert!(
            sent.starts_with("Sent. Acme's owner or an admin decides; once accepted it reaches your tools with the team's rules.\n"),
            "{sent}"
        );
        assert!(
            sent.contains("wenlan team rules offer --withdraw abc"),
            "{sent}"
        );
        for (code, ends_with) in [
            (
                "stale",
                "Read the current text with: wenlan team rules received",
            ),
            (
                "not_found",
                "See the pages you receive with: wenlan team rules received",
            ),
            ("same_text", again.as_str()),
            ("looks_like_key", again.as_str()),
            ("unreadable", again.as_str()),
            ("too_large", again.as_str()),
        ] {
            let said = describe_offer(
                &offer_answer(
                    serde_json::json!({"outcome": "refused", "code": code, "error": "x"}),
                ),
                Some(&again),
                false,
            );
            assert!(said.contains("nothing was sent"), "{code}: {said}");
            assert!(said.ends_with(ends_with), "{code}: {said}");
        }
        let gone = describe_offer(
            &offer_answer(
                serde_json::json!({"outcome": "refused", "code": "not_found", "error": "x"}),
            ),
            None,
            false,
        );
        assert!(
            gone.ends_with("See your offers with: wenlan team rules received"),
            "{gone}"
        );
        let taken = describe_offer(
            &offer_answer(
                serde_json::json!({"outcome": "withdrawn", "id": "abc", "space": "everyone"}),
            ),
            None,
            false,
        );
        assert_eq!(taken, "Taken back. The team's rules stay as they were.\n");
    }

    /// UX-RULE-SHARE-5: `received` lists the member's own offers and where
    /// each stands.
    #[test]
    fn ux_rule_share_5_received_lists_your_offers() {
        let received: TeamRulesReceived = serde_json::from_value(serde_json::json!({"teams": [
            {"team": "Acme", "url": "http://team.test:7879", "reachable": true,
             "fetched_at": "2026-12-09T10:00:00Z", "scopes": [],
             "offers": [
                {"id": "o1", "space": "everyone", "offered_at": "t1", "state": "open"},
                {"id": "o2", "space": "Roadmap", "offered_at": "t2", "state": "accepted"},
                {"id": "o3", "space": "everyone", "offered_at": "t3", "state": "not_now"},
                {"id": "o4", "space": "everyone", "offered_at": "t4", "state": "stale"}
             ]}
        ]}))
        .unwrap();
        let said = describe_received(&received);
        for expected in [
            "  Your offers to the team's rules:\n",
            "    o1  Everywhere  waiting  (offered t1)\n",
            "    o2  In the project \"Roadmap\"  accepted  (offered t2)\n",
            "    o3  Everywhere  not now  (offered t3)\n",
            "    o4  Everywhere  out of date – offer again  (offered t4)\n",
            "Take back one that waits with: wenlan team rules offer --withdraw ID",
        ] {
            assert!(said.contains(expected), "{expected:?} in\n{said}");
        }
    }
    /// UX-RULE-SHARE-5: an AI tool's refusal never points it to the
    /// person-only `received`: an out-of-date one hands it the text now.
    #[test]
    fn ux_rule_share_5_an_ai_tools_refusal_needs_no_person_only_command() {
        let again = offer_command("everyone", None, "new.md");
        let ai = |outcome: serde_json::Value| {
            let mut answer = offer_answer(outcome);
            answer.by_ai_tool = true;
            answer
        };
        let stale = ai(
            serde_json::json!({"outcome": "refused", "code": "stale", "error": "x",
            "current_markdown": "- The owner's change.\n"}),
        );
        let said = describe_offer(&stale, Some(&again), false);
        assert!(said.ends_with("- The owner's change.\n"), "{said}");
        let said = describe_offer(&stale, Some(&again), true);
        assert!(said.contains("current_markdown"), "{said}");
        for (answer, again) in [
            (stale.clone(), Some(again.as_str())),
            (
                ai(serde_json::json!({"outcome": "refused", "code": "not_found", "error": "x"})),
                Some(again.as_str()),
            ),
            (
                ai(serde_json::json!({"outcome": "refused", "code": "not_found", "error": "x"})),
                None,
            ),
        ] {
            for json in [false, true] {
                let said = describe_offer(&answer, again, json);
                assert!(!said.contains("rules received"), "{said}");
                assert!(said.contains("nothing"), "{said}");
            }
        }
        // The person's own words stay as they were.
        let mut person = stale;
        person.by_ai_tool = false;
        assert!(describe_offer(&person, Some(&again), false)
            .ends_with("Read the current text with: wenlan team rules received"));
    }

    /// The member's own skill offers are listed with their name and state,
    /// and how to take back one that waits (UX-SKILL-SHARE-4).
    #[test]
    fn ux_skill_share_4_received_lists_own_skill_offers() {
        let offer = |state: &str| -> TeamSkillOwnOffer {
            serde_json::from_value(serde_json::json!(
                {"id": "o2", "name": "ship", "space": "Roadmap", "offered_at": "t1", "state": state}
            ))
            .unwrap()
        };
        assert!(describe_own_skill_offers(&[]).is_empty());
        let said = describe_own_skill_offers(&[offer("not_now")]);
        assert!(
            said.contains("o2  ship  In the project \"Roadmap\"  not now"),
            "{said}"
        );
        assert!(!said.contains("Take back"), "{said}");
        let said = describe_own_skill_offers(&[offer("open")]);
        assert!(
            said.contains("wenlan team skills offer --withdraw ID"),
            "{said}"
        );
    }

    /// "Take back one that waits" is said only when one waits.
    #[test]
    fn ux_rule_share_5_take_back_only_when_an_offer_waits() {
        let offer = |state: &str| -> TeamRulesOwnOffer {
            serde_json::from_value(serde_json::json!(
                {"id": "o1", "space": "everyone", "offered_at": "t1", "state": state}
            ))
            .unwrap()
        };
        let said = describe_own_offers(&[offer("accepted"), offer("not_now")]);
        assert!(said.contains("o1  Everywhere  accepted"), "{said}");
        assert!(!said.contains("Take back"), "{said}");
        for waiting in ["open", "stale"] {
            let said = describe_own_offers(&[offer("accepted"), offer(waiting)]);
            assert!(
                said.contains("Take back one that waits"),
                "{waiting}: {said}"
            );
        }
    }

    /// Splits a command line the way a shell would for the plain words and
    /// double quotes these sentences use.
    fn words(line: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut word = String::new();
        let mut quoted = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' if quoted && chars.peek() == Some(&'"') => word.push(chars.next().unwrap()),
                '"' => quoted = !quoted,
                // Outside quotes a backslash keeps the next character.
                '\\' if !quoted => word.extend(chars.next()),
                // Single quotes take everything up to the next one as is.
                '\'' if !quoted => {
                    for c in chars.by_ref() {
                        if c == '\'' {
                            break;
                        }
                        word.push(c);
                    }
                }
                c if c.is_whitespace() && !quoted => {
                    if !word.is_empty() {
                        out.push(std::mem::take(&mut word));
                    }
                }
                c => word.push(c),
            }
        }
        if !word.is_empty() {
            out.push(word);
        }
        out
    }

    /// Parses a `wenlan team rules ...` command as the CLI would.
    fn parses(command: &str) -> TeamRulesCmd {
        let words = words(command);
        assert_eq!(&words[..3], ["wenlan", "team", "rules"], "{command}");
        let mut argv = vec!["rules".to_string()];
        argv.extend(words[3..].iter().cloned());
        Cli::try_parse_from(argv)
            .unwrap_or_else(|error| panic!("{command}: {error}"))
            .command
    }

    /// Every `wenlan team rules ...` command a sentence names.
    fn commands_in(sentence: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = sentence;
        while let Some(at) = rest.find("wenlan team rules ") {
            let tail = &rest[at..];
            let end = tail.find(['(', ')']).unwrap_or(tail.len());
            out.push(tail[..end].trim().trim_end_matches('.').to_string());
            rest = &tail[end..];
        }
        out
    }

    /// UX-RULE-SHARE-8: lock and unlock name the rule and its page, take
    /// only the two reasons, and refuse an AI tool with what the person
    /// runs (a real command), never with a step the tool should take.
    #[test]
    fn ux_rule_share_8_lock_and_unlock_parse_and_refuse_an_ai_tool() {
        let cli = Cli::try_parse_from([
            "rules",
            "lock",
            "Never push to main",
            "--space",
            "everyone",
            "--reason",
            "permissions",
            "--team",
            "Acme",
        ])
        .unwrap();
        let TeamRulesCmd::Lock {
            heading,
            space,
            reason,
            team,
        } = &cli.command
        else {
            panic!("lock");
        };
        assert_eq!(heading, "Never push to main");
        assert_eq!(space, "everyone");
        assert_eq!(TeamLockReason::from(*reason), TeamLockReason::Permissions);
        assert_eq!(team.as_deref(), Some("Acme"));
        assert!(cli.command.names_a_space());
        assert!(!cli.command.open_to_ai_tools());
        let refused = cli.command.require_person(true).unwrap_err().to_string();
        assert_eq!(refused, team_lock::ONLY_THE_PERSON);
        // No other reason, and the page is always named.
        for argv in [
            vec![
                "rules", "lock", "X", "--space", "everyone", "--reason", "style",
            ],
            vec!["rules", "lock", "X", "--space", "everyone"],
            vec!["rules", "lock", "X", "--reason", "safety"],
            vec!["rules", "unlock", "X"],
            vec![
                "rules", "unlock", "X", "--space", "everyone", "--reason", "safety",
            ],
        ] {
            assert!(Cli::try_parse_from(&argv).is_err(), "{argv:?}");
        }
        let cli = Cli::try_parse_from(["rules", "unlock", "Keys", "--space", "Road map"]).unwrap();
        assert!(cli.command.names_a_space());
        assert_eq!(
            cli.command.require_person(true).unwrap_err().to_string(),
            team_lock::ONLY_THE_PERSON
        );
        // The sentence an AI tool gets says what the person runs, and that
        // command is one this CLI takes.
        assert!(team_lock::ONLY_THE_PERSON.contains("They run: wenlan team rules lock"));
        let named = commands_in(team_lock::ONLY_THE_PERSON);
        assert_eq!(named.len(), 2, "{named:?}");
        assert!(matches!(parses(&named[0]), TeamRulesCmd::Lock { .. }));
        assert!(matches!(parses(&named[1]), TeamRulesCmd::Unlock { .. }));
    }

    /// UX-RULE-SHARE-8: each refusal of a lock ends with a next step, and
    /// every command it names is one this CLI takes.
    #[test]
    fn ux_rule_share_8_each_lock_refusal_names_a_real_next_step() {
        let sentences = [
            team_lock::ONLY_THE_PERSON,
            team_lock::NOT_GOVERNOR,
            team_lock::TOOL_KEY,
            team_lock::SIGN_IN_AGAIN,
            team_lock::NO_HEADING,
            team_lock::HEADING_TOO_LONG,
            team_lock::LOOKS_LIKE_KEY,
            team_lock::NO_RULES_THERE,
            team_lock::NOT_ON_PAGE,
            team_lock::REPEATED,
            team_lock::STALE,
            team_lock::CHANGED_SINCE,
            team_lock::LOCKS_UNREADABLE,
            team_lock::TEAM_SERVER_TOO_OLD,
        ];
        let mut named = 0;
        for sentence in sentences {
            for command in commands_in(sentence) {
                let command = command.replace("NAME FILE", "everyone rules.md");
                parses(&command);
                named += 1;
            }
        }
        assert!(named >= 5, "{named}");
    }

    fn page(team_arg: Option<&str>) -> LockPage {
        page_on(team_arg, "everyone")
    }

    fn page_on(team_arg: Option<&str>, space: &str) -> LockPage {
        LockPage {
            team: "Acme".into(),
            team_arg: team_arg.map(Into::into),
            send_team: None,
            hosted: true,
            space: space.into(),
            markdown: "## Never push to main\n- Open a pull request.\n".into(),
            head: Some("abc".into()),
            locked: Vec::new(),
            inactive: Vec::new(),
        }
    }

    fn lock_answer(value: serde_json::Value) -> wenlan_types::team::TeamRuleLockAnswer {
        serde_json::from_value(value).unwrap()
    }

    /// UX-RULE-SHARE-8: a lock says what it does and its Undo (the unlock);
    /// an unlock's Undo locks again for the reason it had; nothing changed
    /// has no Undo. Every Undo is a command this CLI takes.
    #[test]
    fn ux_rule_share_8_lock_and_unlock_say_their_undo() {
        let target = LockTarget::new(
            "Never push to main".into(),
            "everyone".into(),
            Some("Acme".into()),
        );
        let locked = lock_answer(serde_json::json!({"space": "everyone",
            "heading": "Never push to main", "locked": true, "reason": "safety",
            "note": team_lock::OLDER_MEMBERS}));
        let said = describe_lock_answer(&locked, &page(Some("Acme")), &target);
        assert!(
            said.starts_with("Locked \"Never push to main\" for Acme everywhere, for safety."),
            "{said}"
        );
        assert!(said.contains(team_lock::OLDER_MEMBERS), "{said}");
        let undo = "wenlan team rules unlock \"Never push to main\" --space everyone --team Acme";
        assert!(said.ends_with(&format!("To undo: {undo}\n")), "{said}");
        assert!(matches!(parses(undo), TeamRulesCmd::Unlock { .. }));

        // An unlock whose answer does not say why it was locked has no Undo line.
        let unsaid = lock_answer(serde_json::json!({"space": "everyone",
            "heading": "Never push to main", "locked": false}));
        let said = describe_lock_answer(&unsaid, &page(None), &target);
        assert!(!said.contains("To undo"), "{said}");
        let unlocked = lock_answer(serde_json::json!({"space": "everyone",
            "heading": "Never push to main", "locked": false, "was": "safety"}));
        let said = describe_lock_answer(&unlocked, &page(None), &target);
        assert!(
            said.starts_with("Unlocked \"Never push to main\""),
            "{said}"
        );
        let undo = "wenlan team rules lock \"Never push to main\" --space everyone --reason safety";
        assert!(said.ends_with(&format!("To undo: {undo}\n")), "{said}");
        assert!(matches!(parses(undo), TeamRulesCmd::Lock { .. }));

        // A new reason is undone by the reason it had.
        let changed = lock_answer(serde_json::json!({"space": "Road map",
            "heading": "Keys", "locked": true, "reason": "permissions", "was": "safety"}));
        // The Undo line names the page as the team spells it, not as typed.
        let keys = LockTarget::new("Keys".into(), "road MAP".into(), None);
        let said = describe_lock_answer(&changed, &page_on(None, "Road map"), &keys);
        assert!(
            said.contains(
                "To undo: wenlan team rules lock Keys --space \"Road map\" --reason safety"
            ),
            "{said}"
        );

        // A heading a shell would read as more than a word, or as an
        // option, is pasted back word for word; a team named with a space
        // is quoted once.
        for heading in [
            "Run `rm -rf` never",
            "Keep $HOME clean",
            "Don't push!",
            r"C:\temp",
            "Deploy;reboot",
            "#1 rule",
            "Tests&lint",
            "-f is banned",
            "--force push",
        ] {
            let odd = LockTarget::new(heading.into(), "everyone".into(), None);
            let said = describe_lock_answer(&unlocked, &page(Some("Acme Corp")), &odd);
            let undo = said.lines().last().unwrap().trim_start_matches("To undo: ");
            match parses(undo) {
                TeamRulesCmd::Lock {
                    heading: got, team, ..
                } => {
                    assert_eq!(got, heading, "{undo}");
                    assert_eq!(team.as_deref(), Some("Acme Corp"), "{undo}");
                }
                _ => panic!("{undo}: not a lock"),
            }
        }
        // Only plain words go bare: a shell splits nothing else.
        assert_eq!(quoted("Deploy;reboot"), "\"Deploy;reboot\"");
        assert_eq!(quoted("#1"), "\"#1\"");
        assert_eq!(quoted("No*"), "\"No*\"");
        assert_eq!(quoted("Don't"), "'Don'\\''t'");
        assert_eq!(quoted("Roadmap"), "Roadmap");
        assert_eq!(quoted("发布规则"), "发布规则");

        for unchanged in [
            serde_json::json!({"space": "everyone", "heading": "Never push to main",
                "locked": true, "reason": "safety", "unchanged": true}),
            serde_json::json!({"space": "everyone", "heading": "Never push to main",
                "locked": false, "unchanged": true}),
        ] {
            let said = describe_lock_answer(&lock_answer(unchanged), &page(None), &target);
            assert!(said.contains("Nothing changed."), "{said}");
            assert!(!said.contains("To undo"), "{said}");
        }
    }

    /// UX-RULE-SHARE-8: before the yes the person reads the lock that is
    /// there now (who, when, why) and the whole text a lock covers; a lock
    /// that does not hold is never said to be locked; taking every copy of
    /// a doubled lock off has no Undo line.
    #[test]
    fn ux_rule_share_8_the_yes_names_the_lock_there_now_and_the_whole_text() {
        let target = LockTarget::new("Never push to main".into(), "everyone".into(), None);
        let lock = |reason: &str, at: &str| -> TeamRuleLock {
            serde_json::from_value(serde_json::json!({"heading": "Never push to main",
                "reason": reason, "by": "Second admin", "at": at}))
            .unwrap()
        };
        let mut page = LockPage {
            markdown: "## Never push to main\n- Open a pull request.\n<!-- kept note -->\n# Aside\nAlso this.\n## Next\n- Other.\n".into(),
            locked: vec![lock("permissions", "2026-03-04T05:06:07Z")],
            ..page(None)
        };
        let there =
            "    Locked for permissions by Second admin on 2026-03-04: Never push to main\n";
        let (shown, question) = before_the_yes(&page, &target, None).unwrap();
        assert!(shown.ends_with(there), "{shown}");
        assert!(
            question.starts_with("Unlock \"Never push to main\""),
            "{question}"
        );
        // A lock shows every line it covers, up to the next rule's heading.
        let (shown, question) =
            before_the_yes(&page, &target, Some(TeamLockReason::Safety)).unwrap();
        for line in [
            "    <!-- kept note -->\n",
            "    # Aside\n",
            "    Also this.\n",
            there,
        ] {
            assert!(shown.contains(line), "{line}: {shown}");
        }
        assert!(!shown.contains("Other."), "{shown}");
        assert!(
            question.contains("for safety instead of permissions"),
            "{question}"
        );

        // Two copies, one of which does not hold: none is said to be
        // locked that is not, and the repair has no Undo line.
        page.inactive = vec![lock("safety", "2026-01-01T00:00:00Z")];
        let (shown, question) = before_the_yes(&page, &target, None).unwrap();
        assert!(shown.contains(there), "{shown}");
        assert!(
            shown.contains(&format!(
                "    \"Never push to main\", set for safety by Second admin on 2026-01-01: {LOCK_INACTIVE}\n"
            )),
            "{shown}"
        );
        assert_eq!(shown.matches("Locked for").count(), 1, "{shown}");
        assert!(question.contains("Unlock all of them"), "{question}");
        let repaired = lock_answer(serde_json::json!({"space": "everyone",
            "heading": "Never push to main", "locked": false, "was": "safety"}));
        let said = describe_lock_answer(&repaired, &page, &target);
        assert!(
            said.starts_with("Unlocked") && !said.contains("To undo"),
            "{said}"
        );
        // Away from the team's host the repair is refused before the yes.
        page.hosted = false;
        let refused = before_the_yes(&page, &target, None).unwrap_err();
        assert!(
            refused.to_string().ends_with(
                "can repair it; there, run: wenlan team rules unlock \"Never push to main\" --space everyone"
            ),
            "{refused}"
        );
        // One lock that does not hold, taken off: no Undo line; a time
        // that is not a date is not printed.
        page.hosted = true;
        page.locked.clear();
        page.inactive = vec![lock("safety", "<b>not a time</b>")];
        let said = describe_lock_answer(&repaired, &page, &target);
        assert!(!said.contains("To undo"), "{said}");
        let (shown, _) = before_the_yes(&page, &target, None).unwrap();
        assert!(
            shown.contains("set for safety by Second admin: Lock inactive"),
            "{shown}"
        );
    }

    /// UX-RULE-SHARE-8: with several teams and none named, a lock goes to
    /// the team whose page has the rule and an unlock to the one that
    /// locks it, the person's own teams first; the request and the Undo
    /// line name the page as the team spells it, and a team by its address
    /// when another has its name.
    #[test]
    fn ux_rule_share_8_lock_picks_the_team_and_page() {
        let scope = |space: Option<&str>, markdown: &str, locked: &[&str]| {
            let place = match space {
                None => serde_json::json!({"kind": "everywhere"}),
                Some(space) => {
                    serde_json::json!({"kind": "project", "space": space, "repository": "not_here"})
                }
            };
            serde_json::json!({"place": place, "markdown": markdown, "revision": "r1",
                "locked": locked.iter().map(|heading| serde_json::json!({
                    "heading": heading, "reason": "safety", "at": "2026-12-11T09:00:00Z"}))
                    .collect::<Vec<_>>()})
        };
        let team = |name: &str, url: &str, scopes: Vec<serde_json::Value>| serde_json::json!({"team": name, "url": url, "reachable": true, "scopes": scopes});
        let received = |teams: Vec<serde_json::Value>| -> wenlan_types::team::TeamRulesReceived {
            serde_json::from_value(serde_json::json!({"teams": teams})).unwrap()
        };
        let member = |url: &str, admin: bool| -> wenlan_types::team::TeamMembershipInfo {
            serde_json::from_value(serde_json::json!({"url": url, "admin": admin})).unwrap()
        };
        let rule = "## Never push to main\n- Open a pull request.\n";
        let both = received(vec![
            team(
                "Acme",
                "https://a.test",
                vec![scope(None, rule, &[]), scope(Some("Road map"), rule, &[])],
            ),
            team(
                "Beta",
                "https://b.test",
                vec![scope(None, rule, &["Never push to main"])],
            ),
        ]);
        let admin_of_a = [
            member("https://a.test", true),
            member("https://b.test", false),
        ];
        let target = |space: &str| LockTarget::new("Never push to main".into(), space.into(), None);

        // A lock: both pages have the rule; the person's own team is chosen.
        let page = received_lock_page(&both, Some(&admin_of_a), &target("EVERYONE"), true).unwrap();
        assert_eq!(page.send_team.as_deref(), Some("https://a.test"));
        assert_eq!(page.team_arg.as_deref(), Some("Acme"));
        assert_eq!(page.space, "everyone");
        // Without the list, both are left: the person names one.
        let refused = received_lock_page(&both, None, &target("everyone"), true).unwrap_err();
        assert_eq!(refused.to_string(), team_choice::SEVERAL_TEAMS);
        // A project page, as the team spells it.
        let page = received_lock_page(&both, None, &target("road MAP"), true).unwrap();
        assert_eq!(
            (page.space.as_str(), page.send_team.as_deref()),
            ("Road map", Some("https://a.test"))
        );

        // An unlock goes where the rule is locked; a plain member of that
        // team is told before the yes, and anyone else is let through.
        let refused =
            received_lock_page(&both, Some(&admin_of_a), &target("everyone"), false).unwrap_err();
        assert_eq!(refused.to_string(), team_lock::NOT_GOVERNOR);
        let page = received_lock_page(&both, Some(&[]), &target("everyone"), false).unwrap();
        assert_eq!(page.send_team.as_deref(), Some("https://b.test"));
        // A rule locked on no page, or on no page at all, says which.
        let other = LockTarget::new("Keys".into(), "everyone".into(), None);
        let refused = received_lock_page(&both, None, &other, false)
            .unwrap_err()
            .to_string();
        assert!(
            refused.starts_with("\"Keys\" is not locked on any of your teams' everyone pages"),
            "{refused}"
        );
        let refused = received_lock_page(&both, None, &other, true).unwrap_err();
        assert_eq!(refused.to_string(), team_lock::NOT_ON_PAGE);

        // Two teams of one name: the Undo line names the team by address,
        // and naming it by name is refused.
        let twins = received(vec![
            team("Acme", "https://a.test", vec![scope(None, rule, &[])]),
            team("acme", "https://b.test", vec![scope(None, rule, &[])]),
        ]);
        let page =
            received_lock_page(&twins, Some(&admin_of_a), &target("everyone"), true).unwrap();
        assert_eq!(page.team_arg.as_deref(), Some("https://a.test"));
        let named = LockTarget::new(
            "Never push to main".into(),
            "everyone".into(),
            Some("Acme".into()),
        );
        let refused = received_lock_page(&twins, None, &named, true).unwrap_err();
        assert_eq!(refused.to_string(), team_choice::NAME_CLASH);
    }

    #[test]
    fn member_cannot_lock_or_unlock_a_selected_received_team() {
        let received = serde_json::from_value(serde_json::json!({"teams": [{
            "team": "Acme", "url": "https://a.test", "reachable": true,
            "scopes": [{"place": {"kind": "everywhere"}, "markdown": "## Tests\n", "revision": "r1"}]
        }]}))
        .unwrap();
        let members = [serde_json::from_value(serde_json::json!({
            "url": "https://a.test", "owner": false, "admin": false
        }))
        .unwrap()];
        // The team's address is taken with or without its last slash.
        for team in [
            None,
            Some("Acme".to_string()),
            Some("https://a.test/".to_string()),
        ] {
            let target = LockTarget::new("Tests".into(), "everyone".into(), team);
            for locking in [true, false] {
                let refused =
                    received_lock_page(&received, Some(&members), &target, locking).unwrap_err();
                assert_eq!(refused.to_string(), team_lock::NOT_GOVERNOR);
                assert!(received_lock_page(&received, None, &target, locking).is_ok());
                assert!(received_lock_page(&received, Some(&[]), &target, locking).is_ok());
            }
        }
    }

    /// UX-RULE-SHARE-8: the owner's listing names each locked rule, why,
    /// who and when, and how to unlock; a list that cannot be read says so.
    #[test]
    fn ux_rule_share_8_shared_lists_the_locks() {
        let shared: wenlan_types::team::TeamRulesShared =
            serde_json::from_value(serde_json::json!({"team": "Acme", "scopes": [
                {"space": "everyone", "head": "abc",
                 "markdown": "## Never push to main\n- Open a pull request.\n",
                 "locked": [{"heading": "Never push to main", "reason": "safety",
                             "by": "Bo", "at": "2026-12-11T09:00:00Z"}]},
                {"space": "Roadmap", "head": "def", "markdown": "## Writing\n- Short.\n"}
            ]}))
            .unwrap();
        let said = describe_shared(&shared);
        assert!(
            said.contains("Locked for safety by Bo on 2026-12-11: Never push to main\n"),
            "{said}"
        );
        assert!(
            said.contains("Unlock one with: wenlan team rules unlock HEADING --space NAME"),
            "{said}"
        );
        assert!(!said.contains(team_lock::LOCKS_UNREADABLE), "{said}");
        // A lock that no longer holds is said to be inactive, not locked.
        let mut unclear = shared.clone();
        unclear.scopes[0].inactive = std::mem::take(&mut unclear.scopes[0].locked);
        let said = describe_shared(&unclear);
        assert!(
            said.contains("\"Never push to main\": Lock inactive. Teammates receive this as an ordinary rule. Fix the headings or close the open code block.\n"),
            "{said}"
        );
        assert!(!said.contains("Locked for"), "{said}");
        assert!(said.contains("Unlock one with"), "{said}");
        assert!(!said.contains("Locked rules stay on"), "{said}");
        // A heading held twice, one copy not holding, is said once.
        unclear.scopes[0].locked = unclear.scopes[0].inactive.clone();
        let said = describe_shared(&unclear);
        assert!(!said.contains("Locked"), "{said}");
        assert_eq!(said.matches("Lock inactive").count(), 1, "{said}");
        let mut damaged = shared;
        damaged.locks_unreadable = true;
        for scope in &mut damaged.scopes {
            scope.locked.clear();
        }
        let said = describe_shared(&damaged);
        assert!(said.contains(team_lock::LOCKS_UNREADABLE), "{said}");
        assert!(!said.contains("Unlock one with"), "{said}");
    }

    /// UX-RULE-SHARE-8: a lock or an unlock sends the lock the person was
    /// shown (when it was set, or empty for none), so the team server
    /// refuses it when another admin changed the lock since.
    #[test]
    fn ux_rule_share_8_a_change_names_the_lock_the_person_saw() {
        let locked: Vec<TeamRuleLock> = serde_json::from_value(serde_json::json!([
            {"heading": "Keys", "reason": "safety", "at": "2026-12-11T09:00:00Z"}
        ]))
        .unwrap();
        let mut seen = page(None);
        seen.locked = locked.clone();
        assert_eq!(lock_seen(&seen, "Keys"), "2026-12-11T09:00:00Z");
        assert_eq!(lock_seen(&seen, "Never push to main"), "");
        // A lock the host keeps that no longer holds is still the lock
        // seen, so the owner can take it off; a heading held twice shows
        // every copy.
        let mut seen = page(None);
        seen.inactive = locked.clone();
        assert_eq!(lock_seen(&seen, "Keys"), "2026-12-11T09:00:00Z");
        seen.locked = locked;
        assert_eq!(copies_seen(&seen, "Keys").len(), 2);
    }

    /// The question before the yes says what a lock does in one line.
    #[test]
    fn ux_rule_share_8_the_question_says_what_a_lock_does() {
        assert!(WHAT_A_LOCK_DOES.contains("stays on for every teammate"));
        assert!(WHAT_A_LOCK_DOES.contains("wins over their own rules"));
        assert!(WHAT_AN_UNLOCK_DOES.contains("own rules win over it again"));
    }
}
