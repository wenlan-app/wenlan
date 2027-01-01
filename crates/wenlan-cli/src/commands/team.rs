// SPDX-License-Identifier: Apache-2.0
//! `wenlan team start/stop/status/invite/update/remove/new-key/role/host/join/leave`
//! — run a team from this computer (its people, the Spaces it hosts) or
//! join one with an invite link.

use anyhow::{bail, Result};
use clap::Subcommand;
use wenlan_types::shared_space::{SharedHost, SharedSyncRequest, SharedSyncStatus};
use wenlan_types::team::{
    TeamAccess, TeamAddMemberRequest, TeamEveryone, TeamJoinResponse, TeamMember, TeamMemberKey,
    TeamMembershipInfo, TeamRole, TeamSpaceAccess, TeamStartRequest, TeamStatus,
    TeamUpdateMemberRequest,
};

use crate::client::WenlanClient;
use crate::commands::page_tools::opened_by_an_ai_tool;
use crate::output::ResolvedFormat;
use wenlan_types::team_library::{TeamLibraryReach, TeamTerminalAction};

#[path = "team_library.rs"]
mod library;
#[path = "team_rules.rs"]
pub mod rules;
#[path = "team_skills.rs"]
pub mod skills;

#[derive(Subcommand)]
pub enum TeamCmd {
    /// Prepare a private team publication draft from your personal library.
    Draft {
        #[arg(value_enum)]
        kind: library::OriginalKind,
        id: String,
    },
    /// Review and publish a personal item from the team host's terminal.
    Publish(library::PublishArgs),
    /// Withdraw a team item and its revisions from this host.
    Withdraw { item_id: String },
    /// Create a group for team pages and memories without sharing a personal Space.
    CreateSpace {
        name: String,
        /// Require a grant for this Space.
        #[arg(long)]
        restricted: bool,
    },
    /// Set a member's team-wide library grant. Their Space grants are separate.
    Grant {
        member: String,
        #[arg(value_enum)]
        access: library::LibraryAccess,
    },
    /// Start a team on this computer: others reach it with an invite link.
    Start {
        /// The team's name, such as the company's. Everyone on it sees it.
        name: String,
        /// Your own name, as the team sees what you write. Left out, the
        /// name you already have in Wenlan.
        #[arg(long = "as", value_name = "YOUR NAME")]
        person: Option<String>,
        /// The address others reach this computer at, put in every invite
        /// link. Left out, the team's last one, else Wenlan picks one: its Tailscale address first,
        /// else its address on the local network. A loopback address
        /// (`http://127.0.0.1:<PORT>`, `localhost`) keeps the team on this
        /// computer only: nothing else on the network can reach it.
        #[arg(long)]
        url: Option<String>,
        /// The port the team listens on. Left out, the team's last one, else
        /// 7879.
        #[arg(long)]
        port: Option<u16>,
    },
    /// Stop letting the team reach this computer. The team, its people and
    /// Spaces stay; `wenlan team start` turns it on again.
    Stop,
    /// Show the team this computer runs (its people and Spaces) and the
    /// teams it has joined.
    Status,
    /// Name the team; every member's Wenlan shows the name.
    Rename {
        /// The team's name, such as the company's.
        name: String,
    },
    /// Invite someone: add them and print their invite link once.
    #[command(alias = "add")]
    Invite {
        /// The person's name.
        name: String,
        /// A Space they can use, `Space` for read and write or
        /// `Space:read` for read only. Repeat for more Spaces. Left out,
        /// they get the Spaces open to everyone on the team.
        #[arg(long = "access", value_name = "SPACE[:read]", value_parser = parse_space_access)]
        spaces: Vec<TeamSpaceAccess>,
        /// The address their computer reaches this one at, put in the
        /// invite link. Left out, the address the team was started with.
        #[arg(long)]
        url: Option<String>,
    },
    /// Rename a member or replace what they can use.
    Update {
        /// The member's name, or their id from `wenlan team status --format json`.
        #[arg(value_name = "MEMBER")]
        member: String,
        /// The new name.
        #[arg(long)]
        name: Option<String>,
        /// A Space the member can use, `Space` or `Space:read`. Repeat for
        /// more; the list replaces the current one, team-wide access too
        /// (`wenlan team grant` gives that back).
        #[arg(long = "access", value_name = "SPACE[:read]", value_parser = parse_space_access)]
        spaces: Vec<TeamSpaceAccess>,
    },
    /// Remove a member: their key stops working at once.
    Remove {
        /// The member's name, or their id from `wenlan team status --format json`.
        #[arg(value_name = "MEMBER")]
        member: String,
    },
    /// Make a member an admin of the team, or an ordinary member again,
    /// after you type yes. An admin accepts offered changes to the team's
    /// rules and locks safety or permission rules, from their own computer.
    Role {
        /// The member's name, or their id from `wenlan team status --format json`.
        #[arg(value_name = "MEMBER")]
        member: String,
        /// `admin`, or `member` to take it back.
        #[arg(value_enum, value_name = "ROLE")]
        role: RoleChoice,
    },
    /// Give a member a new invite link; the old one stops working.
    NewKey {
        /// The member's name, or their id from `wenlan team status --format json`.
        #[arg(value_name = "MEMBER")]
        member: String,
        /// The address the member's computer reaches this one at, put in
        /// the invite link. Left out, the address the team was started with.
        #[arg(long)]
        url: Option<String>,
    },
    /// Change access to an existing hosted Space.
    #[command(name = "share", alias = "host")]
    Host {
        /// Existing hosted Space name.
        #[arg(value_name = "SPACE")]
        space_name: String,
        /// Open it to everyone on the team, now and when invited later:
        /// `--everyone` to read and write, `--everyone read` to read only,
        /// `--everyone nobody` to take that back. Left out, only the people
        /// given it with `--access` can use it.
        #[arg(long, value_name = "ACCESS", num_args = 0..=1, default_missing_value = "write", value_parser = parse_everyone)]
        everyone: Option<TeamEveryone>,
    },
    /// Join a team with an invite link: its published pages show in the
    /// Wenlan app right away, read live from the team. Older shared Spaces
    /// open to you are synced to this computer.
    Join {
        /// The invite link you were sent (`https://…/join#wlt_…`).
        #[arg(value_name = "INVITE LINK")]
        code: String,
        /// Take only this Space of the team (not `--space`, which picks a
        /// Space on this computer).
        #[arg(
            long = "server-space",
            value_name = "SERVER_SPACE",
            conflicts_with = "list"
        )]
        server_space: Option<String>,
        /// The Space's name on this computer. Left out, the team's name for it.
        #[arg(long = "as", value_name = "LOCAL_SPACE", requires = "server_space")]
        local_space: Option<String>,
        /// Only show the Spaces the link opens; join nothing.
        #[arg(long)]
        list: bool,
    },
    /// Leave a team you joined: its Spaces stop syncing here. The pages
    /// already on this computer stay.
    Leave {
        /// The team's name or its server's address. Not needed when this
        /// computer is on one team.
        #[arg(value_name = "TEAM")]
        team: Option<String>,
    },
    /// List the AI tools you connected to a team with `wenlan login`.
    Keys {
        /// The team's name or its server's address. Left out, every team
        /// this computer joined.
        #[arg(long, value_name = "TEAM")]
        team: Option<String>,
    },
    /// Remove an AI tool you connected: it stops working at its next request.
    RevokeKey {
        /// The tool's id, from `wenlan team keys`.
        id: String,
        /// The team's name or its server's address. Not needed when this
        /// computer is on one team.
        #[arg(long, value_name = "TEAM")]
        team: Option<String>,
    },
    /// Review the team-wide Rules and each Space's Rules this team host keeps.
    Rules {
        #[command(subcommand)]
        command: rules::TeamRulesCmd,
    },
    /// Share your own skills with the team this computer hosts.
    Skills {
        #[command(subcommand)]
        command: skills::TeamSkillsCmd,
    },
}

/// What `wenlan team role` makes a member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum RoleChoice {
    /// An admin of the team.
    Admin,
    /// An ordinary member again.
    Member,
}

fn parse_everyone(raw: &str) -> Result<TeamEveryone, String> {
    match raw.trim().to_lowercase().as_str() {
        "write" => Ok(TeamEveryone::Write),
        "read" => Ok(TeamEveryone::Read),
        "nobody" => Ok(TeamEveryone::Nobody),
        _ => Err("use write, read or nobody".into()),
    }
}

/// `Space` is read and write; `Space:read` is read only (`:write` is
/// accepted too).
fn parse_space_access(raw: &str) -> Result<TeamSpaceAccess, String> {
    let (space, access) = match raw.rsplit_once(':') {
        Some((space, "read")) => (space, TeamAccess::Read),
        Some((space, "write")) => (space, TeamAccess::Write),
        _ => (raw, TeamAccess::Write),
    };
    let space = space.trim();
    if space.is_empty() {
        return Err("the Space name is empty".into());
    }
    Ok(TeamSpaceAccess {
        space: space.to_string(),
        access,
        id: None,
    })
}

pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    cmd: TeamCmd,
) -> Result<()> {
    // The owner's member management answers only the person: refused here,
    // before the daemon is asked, from a terminal an AI tool runs.
    if matches!(
        cmd,
        TeamCmd::Invite { .. }
            | TeamCmd::Update { .. }
            | TeamCmd::Remove { .. }
            | TeamCmd::NewKey { .. }
    ) {
        anyhow::ensure!(
            client.is_the_persons_command(),
            "{}{}",
            crate::client::ONLY_YOU_MANAGE_THE_TEAM,
            opened_by_an_ai_tool()
        );
    }
    match cmd {
        TeamCmd::Draft { kind, id } => library::draft(client, kind, &id).await,
        TeamCmd::Publish(args) => library::publish(client, args).await,
        TeamCmd::Withdraw { item_id } => {
            library::change(client, TeamTerminalAction::Withdraw { item_id }).await
        }
        TeamCmd::CreateSpace { name, restricted } => {
            library::change(client, TeamTerminalAction::CreateSpace { name, restricted }).await
        }
        TeamCmd::Grant { member, access } => {
            let member_id = member_id(client, &member).await?;
            library::change(
                client,
                TeamTerminalAction::SetGrant {
                    member_id,
                    access: access.grant(),
                },
            )
            .await
        }
        TeamCmd::Start {
            name,
            person,
            url,
            port,
        } => start(client, format, quiet, name, person, url, port).await,
        TeamCmd::Stop => {
            let team = client.team_stop().await?;
            output(format, quiet, &team, || {
                println!("The team can no longer reach this computer. The team, its people and Spaces stay.");
                println!("Turn it on again: wenlan team start <NAME>");
            })
        }
        TeamCmd::Status => status(client, format, quiet).await,
        TeamCmd::Rename { name } => {
            let team = client.team_rename(&name).await?;
            output(format, quiet, &team, || {
                println!(
                    "The team is now called {}",
                    team.name.as_deref().unwrap_or(&name)
                );
            })
        }
        TeamCmd::Invite { name, spaces, url } => {
            invite(client, format, quiet, name, spaces, url).await
        }
        TeamCmd::Update {
            member,
            name,
            spaces,
        } => {
            if name.is_none() && spaces.is_empty() {
                bail!("nothing to change: give --name or at least one --access");
            }
            let status = client.team_status().await?;
            let before = resolve_member(&status.members, &member)?;
            let member_id = before.id.clone();
            let replaces = !spaces.is_empty();
            let member = client
                .team_update_member(
                    &member_id,
                    &TeamUpdateMemberRequest {
                        name,
                        spaces: replaces.then_some(spaces),
                        only_these: replaces,
                    },
                )
                .await?;
            output(format, quiet, &member, || {
                println!("Updated {}: {}.", member.name, member_access(&member));
                if before.library_access.is_some() && member.library_access.is_none() {
                    println!(
                        "They no longer have everything open to the team. To give it back: wenlan team grant \"{}\" read",
                        member.name
                    );
                }
            })
        }
        TeamCmd::Remove { member } => {
            let member_id = member_id(client, &member).await?;
            let member = client.team_remove_member(&member_id).await?;
            output(format, quiet, &member, || {
                println!(
                    "Removed {}. Their key stopped working. Copies already on their computer stay there.",
                    member.name
                );
            })
        }
        TeamCmd::Role {
            member,
            role: choice,
        } => role(client, format, quiet, &member, choice).await,
        TeamCmd::NewKey { member, url } => {
            let member_id = member_id(client, &member).await?;
            let issued = client
                .team_new_member_key(&member_id, url.as_deref())
                .await?;
            print_key(format, quiet, "New invite link for", &issued, None)
        }
        TeamCmd::Host {
            space_name,
            everyone,
        } => {
            // Hosting an already hosted Space is another sync pass, so this
            // is also how who has it changes later.
            let counts = client.team_host_space(&space_name, None).await?;
            if everyone.is_some() {
                client.team_host_space(&space_name, everyone).await?;
            }
            output(format, quiet, &counts, || {
                println!(
                    "Hosting '{}' for the team: {} written, {} taken, {} edited at the same time, {} skipped.",
                    space_name, counts.exported, counts.applied, counts.conflicts, counts.skipped
                );
                match everyone {
                    Some(TeamEveryone::Write) => {
                        println!("Everyone on the team can read and change it.")
                    }
                    Some(TeamEveryone::Read) => println!("Everyone on the team can read it."),
                    Some(TeamEveryone::Nobody) => println!("Only the people given it can use it."),
                    None => {}
                }
            })
        }
        TeamCmd::Join {
            code,
            server_space,
            local_space,
            list,
        } => match (server_space, list) {
            (Some(server_space), _) => {
                join_one(client, format, quiet, &code, server_space, local_space).await
            }
            (None, true) => join_list(client, format, quiet, &code).await,
            (None, false) => join_all(client, format, quiet, &code).await,
        },
        TeamCmd::Leave { team } => leave(client, format, quiet, team).await,
        TeamCmd::Keys { team } => tool_keys(client, format, quiet, team).await,
        TeamCmd::RevokeKey { id, team } => revoke_tool_key(client, format, quiet, id, team).await,
        TeamCmd::Rules { command } => rules::run(client, format, quiet, command).await,
        TeamCmd::Skills { command } => skills::run(client, format, quiet, command).await,
    }
}

/// The server a `--team` names, when one is named.
async fn named_team(client: &WenlanClient, given: Option<&str>) -> Result<Option<String>> {
    let Some(given) = given else { return Ok(None) };
    let (joined, _) = joined(client).await?;
    Ok(Some(pick_team(&joined, Some(given))?.url.clone()))
}

fn print_tools(on: &wenlan_types::team::TeamToolsOnServer) {
    let label = match on.team.as_ref().and_then(|info| info.name.as_deref()) {
        Some(name) => format!("{name} ({})", on.url),
        None => on.url.clone(),
    };
    if let Some(error) = &on.error {
        println!("{label}: {error}");
        return;
    }
    if on.tools.is_empty() {
        println!(
            "{label}: no AI tools. Connect one with `wenlan login {}`.",
            on.url
        );
        return;
    }
    println!("{label}:");
    for tool in &on.tools {
        let day = tool.created_at.get(..10).unwrap_or(&tool.created_at);
        println!("  {}  {}  added {day}", tool.id, tool.name);
    }
}

async fn tool_keys(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    team: Option<String>,
) -> Result<()> {
    let url = named_team(client, team.as_deref()).await?;
    let found = client.team_my_tools(url.as_deref()).await?;
    output(format, quiet, &found, || found.iter().for_each(print_tools))
}

async fn revoke_tool_key(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    id: String,
    team: Option<String>,
) -> Result<()> {
    let url = named_team(client, team.as_deref()).await?;
    let left = client.team_remove_my_tool(&id, url.as_deref()).await?;
    output(format, quiet, &left, || {
        println!("Removed. It stops working at its next request.");
        print_tools(&left);
    })
}

async fn start(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    name: String,
    person: Option<String>,
    url: Option<String>,
    port: Option<u16>,
) -> Result<()> {
    let asked_as = person.is_some();
    let started = client
        .team_start(&TeamStartRequest {
            name: name.clone(),
            // Empty: the daemon uses the name this person already has.
            person: person.unwrap_or_default(),
            url,
            port,
        })
        .await;
    let team = match started {
        Ok(team) => team,
        // The daemon's own sentence for a missing name, plus the flag that
        // fixes it from here.
        Err(error) if !asked_as && error.to_string().contains("your name") => {
            bail!("Wenlan does not know your name yet. Add it: wenlan team start \"{name}\" --as \"<YOUR NAME>\"")
        }
        Err(error) => return Err(error),
    };
    // Best effort: an older daemon, or one off Windows, has nothing to say.
    let firewall = client.team_firewall().await.ok().flatten();
    output(format, quiet, &team, || {
        let shown = team
            .team
            .as_ref()
            .and_then(|info| info.name.clone())
            .unwrap_or(name);
        println!("Started the team {shown} on this computer.");
        match &team.url {
            Some(url) => println!("Invite links use: {url}"),
            None => println!(
                "No address others can reach was found. Give one: wenlan team start \"{shown}\" --url <ADDRESS>"
            ),
        }
        if let Some(addr) = &team.listening {
            println!("Listening on: {addr}");
        }
        if firewall.is_some_and(|firewall| !firewall.open) {
            println!("Windows Firewall is keeping other computers out. In the Wenlan app, open Settings › Team and choose Allow.");
        }
        println!("Next: wenlan team invite <NAME>, then share from the app (Share → \"With <team>\") or run wenlan team create-space <NAME> and wenlan team publish page <ID> --space-id <ID>.");
    })
}

/// The refusal of `wenlan team role` from an AI tool's terminal.
const ONLY_YOU_MAKE_ADMINS: &str = "Only you can make someone an admin of the team or take it \
     back. Run this from your own terminal outside an AI session.";

/// `wenlan team role MEMBER admin|member`: the owner makes a member an
/// admin of the team, or an ordinary member again. Only the person, at a
/// terminal, after their yes; refused before the daemon is asked otherwise.
async fn role(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    given: &str,
    choice: RoleChoice,
) -> Result<()> {
    use std::io::{self, IsTerminal};
    anyhow::ensure!(
        client.is_the_persons_command(),
        "{ONLY_YOU_MAKE_ADMINS}{}",
        opened_by_an_ai_tool()
    );
    anyhow::ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "{}",
        crate::commands::skills::NEEDS_A_TERMINAL
    );
    let status = client.team_status().await?;
    let member = resolve_member(&status.members, given)?;
    let name = crate::commands::skills::one_line(&member.name);
    let team = status
        .team
        .as_ref()
        .and_then(|team| team.name.as_deref())
        .map(crate::commands::skills::one_line)
        .unwrap_or_else(|| "the team".to_string());
    if member.removed_at.is_some() {
        bail!("{name} is no longer on the team. See who is: wenlan team status");
    }
    if member.role == TeamRole::Owner {
        bail!("{name} owns the team already.");
    }
    let admin = choice == RoleChoice::Admin;
    if member.admin == admin {
        if !quiet {
            match format {
                ResolvedFormat::Json => crate::output::print_json(member)?,
                ResolvedFormat::Table if admin => println!("{name} is already an admin of {team}."),
                ResolvedFormat::Table => println!("{name} is not an admin of {team}."),
            }
        }
        return Ok(());
    }
    let question = if admin {
        format!(
            "Make {name} an admin of {team}? An admin accepts offered changes to the team's rules and locks safety or permission rules, from their own computer."
        )
    } else {
        format!(
            "Make {name} an ordinary member of {team} again? They no longer accept offered rule changes or lock rules."
        )
    };
    if !crate::commands::skills::person_says_yes(
        &mut io::stdin().lock(),
        &mut io::stdout(),
        &question,
    )? {
        if !quiet {
            match format {
                ResolvedFormat::Json => crate::output::print_json(member)?,
                ResolvedFormat::Table => println!("Nothing changed."),
            }
        }
        return Ok(());
    }
    let member = client.team_set_admin(&member.id, admin).await?;
    output(format, quiet, &member, || {
        let undo = if admin { "member" } else { "admin" };
        if admin {
            println!("{name} is now an admin of {team}.");
        } else {
            println!("{name} is no longer an admin of {team}.");
        }
        // The name as typed when a shell reads it as it is in double quotes,
        // else the id.
        let typed = given.trim();
        let plain = !typed.starts_with('-')
            && !typed
                .chars()
                .any(|c| c.is_control() || matches!(c, '"' | '$' | '`' | '\\' | '!'));
        let who = if plain { typed } else { member.id.as_str() };
        println!("To undo: wenlan team role \"{who}\" {undo}");
    })
}

/// A team member's id from what was typed: their id, or their name when
/// exactly one member still on the team has it. Never a silent pick.
async fn member_id(client: &WenlanClient, given: &str) -> Result<String> {
    let status = client.team_status().await?;
    resolve_member(&status.members, given).map(|member| member.id.clone())
}

fn resolve_member<'a>(members: &'a [TeamMember], given: &str) -> Result<&'a TeamMember> {
    let given = given.trim();
    if let Some(member) = members.iter().find(|member| member.id == given) {
        return Ok(member);
    }
    let named: Vec<&TeamMember> = members
        .iter()
        .filter(|member| member.removed_at.is_none() && same_name(&member.name, given))
        .collect();
    match named.as_slice() {
        [member] => Ok(member),
        [] => bail!("no one on the team is called \"{given}\". See who is: wenlan team status"),
        several => {
            let ids = several
                .iter()
                .map(|member| format!("  {}  {}", member.id, member_access(member)))
                .collect::<Vec<_>>()
                .join("\n");
            bail!(
                "{} people on the team are called \"{given}\". Use the id of the one you mean:\n{ids}",
                several.len()
            )
        }
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

async fn invite(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    name: String,
    spaces: Vec<TeamSpaceAccess>,
    url: Option<String>,
) -> Result<()> {
    let before = client.team_status().await?;
    // A second member with the same name could not be told apart by name
    // afterwards; a new link for the same person is `new-key`.
    if before
        .members
        .iter()
        .any(|member| member.removed_at.is_none() && same_name(&member.name, &name))
    {
        bail!(
            "{name} is already on the team. A new invite link for them: wenlan team new-key \"{name}\""
        );
    }
    let issued = client
        .team_add_member(&TeamAddMemberRequest { name, spaces, url })
        .await?;
    let reach = if quiet || format == ResolvedFormat::Json || before.remote.is_some() {
        None
    } else {
        client.team_library_reach().await.ok()
    };
    let library = reach
        .as_ref()
        .and_then(|reach| reach.members.get(&issued.member.id));
    let open = with_library(&before.everyone, library.map_or(&[], Vec::as_slice));
    // Nothing is claimed about the library's Spaces when they were not told.
    let open = (reach.is_some() || !open.is_empty()).then_some(open);
    print_key(format, quiet, "Invited", &issued, open.as_deref())
}

fn output<T: serde::Serialize>(
    format: ResolvedFormat,
    quiet: bool,
    value: &T,
    table: impl FnOnce(),
) -> Result<()> {
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => crate::output::print_json(value)?,
        ResolvedFormat::Table => table(),
    }
    Ok(())
}

/// The team this computer runs or its owner manages from here, with the
/// Spaces kept only in its library: `None` when this command was not told
/// them (an AI tool runs it, or the server is elsewhere).
async fn library_reach(client: &WenlanClient, status: &TeamStatus) -> Option<TeamLibraryReach> {
    if status.remote.is_some() || !runs_a_team(status) || !client.is_the_persons_command() {
        return None;
    }
    client.team_library_reach().await.ok()
}

/// `spaces` and the library Spaces in `more` that are not in it yet.
fn with_library(spaces: &[TeamSpaceAccess], more: &[TeamSpaceAccess]) -> Vec<TeamSpaceAccess> {
    let mut all = spaces.to_vec();
    for space in more {
        if !all.iter().any(|own| own.space == space.space) {
            all.push(space.clone());
        }
    }
    all
}

fn read_only(spaces: &mut [TeamSpaceAccess]) {
    for space in spaces {
        space.access = TeamAccess::Read;
    }
}

fn access_list(spaces: &[TeamSpaceAccess]) -> String {
    if spaces.is_empty() {
        return "no Spaces".to_string();
    }
    spaces
        .iter()
        .map(|s| match s.access {
            TeamAccess::Read => format!("{} (read)", s.space),
            TeamAccess::Write => s.space.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Everything a member can use: their own Spaces and their team-wide access.
fn member_access(member: &TeamMember) -> String {
    access_and_wide(&member.spaces, member.library_access)
}

/// `spaces`, then the team-wide access that opens Spaces beyond them.
fn access_and_wide(spaces: &[TeamSpaceAccess], wide: Option<TeamAccess>) -> String {
    let wide = match wide {
        None => return access_list(spaces),
        Some(TeamAccess::Read) => "everything open to the team (read)",
        Some(TeamAccess::Write) => "everything open to the team",
    };
    if spaces.is_empty() {
        wide.to_string()
    } else {
        format!("{} + {wide}", access_list(spaces))
    }
}

/// The Spaces of one joined team here, from everything this Wenlan syncs.
fn team_shares<'a>(shares: &'a [SharedSyncStatus], url: &str) -> Vec<&'a SharedSyncStatus> {
    shares
        .iter()
        .filter(|share| share.host.as_deref() == Some(url))
        .collect()
}

/// The teams this computer has joined: the ones the daemon keeps, plus any
/// server a Space still syncs with (a daemon older than the list route).
fn joined_teams(
    memberships: Vec<TeamMembershipInfo>,
    shares: &[SharedSyncStatus],
) -> Vec<TeamMembershipInfo> {
    let mut joined = memberships;
    for share in shares {
        let Some(host) = &share.host else { continue };
        if !joined.iter().any(|team| &team.url == host) {
            joined.push(TeamMembershipInfo {
                url: host.clone(),
                team: share.team.clone(),
                owner: false,
                admin: false,
                library_spaces: Vec::new(),
                link_ended: false,
            });
        }
    }
    joined
}

fn team_label(team: &TeamMembershipInfo) -> String {
    match team.team.as_ref().and_then(|info| info.name.as_deref()) {
        Some(name) => format!("{name} ({})", team.url),
        None => team.url.clone(),
    }
}

async fn joined(client: &WenlanClient) -> Result<(Vec<TeamMembershipInfo>, Vec<SharedSyncStatus>)> {
    let shares = client.shared_list().await?;
    // An older daemon has no list route: the Spaces still say which servers.
    let memberships = client.team_memberships().await.unwrap_or_default();
    Ok((joined_teams(memberships, &shares), shares))
}

/// Whether this computer runs a team: named, listening, or with anyone or
/// anything on it. A fresh Wenlan answers `GET /api/team` with none of it.
fn runs_a_team(status: &TeamStatus) -> bool {
    status.remote.is_none()
        && (status.listening.is_some()
            || !status.spaces.is_empty()
            || !status.members.is_empty()
            || status.team.as_ref().is_some_and(|team| team.name.is_some()))
}

async fn status(client: &WenlanClient, format: ResolvedFormat, quiet: bool) -> Result<()> {
    let status = client.team_status().await?;
    let (joined, shares) = joined(client).await?;
    if quiet {
        return Ok(());
    }
    let reach = library_reach(client, &status).await;
    if format == ResolvedFormat::Json {
        let mut value = serde_json::to_value(&status)?;
        if let Some(object) = value.as_object_mut() {
            object.insert("joined".to_string(), serde_json::to_value(&joined)?);
            // `null` when this command was not told them.
            object.insert("library".to_string(), serde_json::to_value(&reach)?);
        }
        return crate::output::print_json(&value);
    }
    let runs = runs_a_team(&status);
    if !runs && status.remote.is_none() && joined.is_empty() {
        println!("This computer is not on a team.");
        println!("  Start one: wenlan team start <NAME>");
        println!("  Join one:  wenlan team join <INVITE LINK>");
        return Ok(());
    }
    if runs || status.remote.is_some() {
        print_own_team(&status, reach.as_ref());
    }
    for team in &joined {
        // The team this person owns and manages from here is shown above.
        if status.remote.as_deref() == Some(team.url.as_str()) {
            continue;
        }
        println!("Joined: {}", team_label(team));
        if team.link_ended {
            println!("  {LINK_ENDED}");
            continue;
        }
        let spaces = team_shares(&shares, &team.url);
        if spaces.is_empty() && team.library_spaces.is_empty() {
            println!("  No legacy Spaces are open to you yet. Published pages are read-only in the team library and appear in the app when the server is reachable.");
        }
        for share in spaces {
            let access = if share.read_only { " (read)" } else { "" };
            println!("  {}{access}", share.target);
        }
        print_library_spaces(&team.library_spaces, "  ");
    }
    Ok(())
}

/// The server no longer accepts this person's link.
const LINK_ENDED: &str = "Your link to this team stopped working. Ask the team's owner for a new one, then: wenlan team join <INVITE LINK>";

/// Said instead of "none" when this command was not told the Spaces of the
/// team library.
const LIBRARY_NOT_SHOWN: &str = "not shown here (to see the Spaces in the team library, run this yourself on the computer that hosts the team, with Wenlan up to date)";

fn print_own_team(status: &TeamStatus, reach: Option<&TeamLibraryReach>) {
    match status.team.as_ref().and_then(|team| team.name.as_deref()) {
        Some(name) => println!("Team: {name}"),
        None => println!("Team: not named yet (wenlan team rename <NAME>)"),
    }
    match (&status.remote, &status.listening) {
        (Some(server), _) => println!("Runs on: {server} (you manage it from this computer)"),
        (None, Some(addr)) => println!("Listening on: {addr}"),
        (None, None) => {
            println!("Not started: others cannot reach it (wenlan team start <NAME>)")
        }
    }
    if let Some(url) = &status.url {
        println!("Invite links use: {url}");
    }
    let mut hosted = status.spaces.clone();
    for space in reach.map_or(&[][..], |reach| &reach.spaces) {
        if !hosted.contains(space) {
            hosted.push(space.clone());
        }
    }
    if hosted.is_empty() && reach.is_none() {
        println!("Hosted Spaces: {LIBRARY_NOT_SHOWN}");
    } else if hosted.is_empty() {
        println!("Hosted Spaces: none (share from the app: Share → \"With <team>\", or run wenlan team create-space <NAME> then wenlan team publish page <ID> --space-id <ID>)");
    } else {
        println!("Hosted Spaces: {}", hosted.join(", "));
        if reach.is_none() {
            println!("  Spaces in the team library: {LIBRARY_NOT_SHOWN}");
        }
    }
    if !status.everyone.is_empty() {
        println!("Open to everyone: {}", access_list(&status.everyone));
    }
    let (owners, active): (Vec<&TeamMember>, Vec<&TeamMember>) = status
        .members
        .iter()
        .filter(|member| member.removed_at.is_none())
        .partition(|member| member.role == TeamRole::Owner);
    if let Some(owner) = owners.first() {
        println!("Owner: {}", owner.name);
    }
    if active.is_empty() {
        println!("No one invited yet (wenlan team invite <NAME>)");
        return;
    }
    println!("{:<20} SPACES", "NAME");
    for member in active {
        let link_only = if link_only(member) {
            "  [invite link: read only until they add Google or GitHub]"
        } else {
            ""
        };
        let name = if member.admin {
            format!("{} · admin", member.name)
        } else {
            member.name.clone()
        };
        // Team-wide access already covers what the library opens to them.
        let library = reach
            .filter(|_| member.library_access.is_none())
            .and_then(|reach| reach.members.get(&member.id));
        let spaces = with_library(&member.spaces, library.map_or(&[], Vec::as_slice));
        let spaces = if spaces.is_empty() && reach.is_none() && member.library_access.is_none() {
            "not shown here".to_string()
        } else {
            access_and_wide(&spaces, member.library_access)
        };
        println!("{name:<20} {spaces}{link_only}");
    }
}

/// Joined, or will join, with only an invite link's key: no Google or
/// GitHub account linked and no sign-in invite open. Writing needs sign-in,
/// so they read.
fn link_only(member: &TeamMember) -> bool {
    member.sign_in.as_ref().is_none_or(|sign_in| {
        sign_in.providers.is_empty() && !sign_in.invited && sign_in.waiting_email.is_none()
    })
}

/// Prints the invite link (or the key). It is shown only this once.
/// `everyone` is the team's Spaces every member has, for saying what the
/// new person can use.
fn print_key(
    format: ResolvedFormat,
    quiet: bool,
    verb: &str,
    issued: &TeamMemberKey,
    everyone: Option<&[TeamSpaceAccess]>,
) -> Result<()> {
    // The link is the point of the command, so --quiet still prints it as
    // the one thing on stdout, never a status line.
    if quiet {
        println!("{}", issued.join_code.as_deref().unwrap_or(&issued.key));
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => crate::output::print_json(issued)?,
        ResolvedFormat::Table => {
            println!("{} {}.", verb, issued.member.name);
            match &issued.join_code {
                Some(code) => println!("Invite link: {code}"),
                None => {
                    println!("Key: {}", issued.key);
                    println!("For a link they can open, give the address their computer reaches this one at: --url <ADDRESS>");
                }
            }
            println!("This is shown only once. Send it to them privately.");
            if link_only(&issued.member) {
                println!("With the link only they can read. To write, they add Google or GitHub on the team's web page.");
            }
            if let Some(everyone) = everyone {
                let mut spaces = with_library(&issued.member.spaces, everyone);
                if spaces.is_empty() {
                    println!(
                        "No Spaces are open to them yet. Share from the app: Share → \"With <team>\", or run wenlan team create-space <NAME> then wenlan team publish page <ID> --space-id <ID>.",
                    );
                } else {
                    // The server keeps the access that was asked for; a key
                    // without a sign-in can only read, so say that here.
                    if link_only(&issued.member) {
                        read_only(&mut spaces);
                    }
                    println!("They can use: {}", access_list(&spaces));
                }
            }
        }
    }
    Ok(())
}

fn print_open_spaces(joined: &TeamJoinResponse) {
    println!("Server: {}", joined.url);
    println!("You are {}.", joined.me.name);
    if joined.me.spaces.is_empty() && joined.me.library_spaces.is_empty() {
        println!("No Spaces are open to you yet.");
        return;
    }
    if !joined.me.spaces.is_empty() {
        println!("Spaces you can use:");
    }
    for s in &joined.me.spaces {
        println!("  {} ({})", s.space, access_words(s.access));
    }
    print_library_spaces(&joined.me.library_spaces, "");
}

fn access_words(access: TeamAccess) -> &'static str {
    match access {
        TeamAccess::Read => "read only",
        TeamAccess::Write => "read and write",
    }
}

/// Team-only Spaces in the team library: open to this person, read through
/// the team server, never copied to this computer. Says so, so nobody is
/// told nothing is open to them.
fn print_library_spaces(spaces: &[TeamSpaceAccess], indent: &str) {
    if spaces.is_empty() {
        return;
    }
    println!("{indent}In the team library (shown in the Wenlan app under the team's name and read from the team server):");
    for s in spaces {
        println!("{indent}  {} ({})", s.space, access_words(s.access));
    }
}

/// `--list`: what the link opens. Nothing is joined.
async fn join_list(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    code: &str,
) -> Result<()> {
    let joined = client.team_join(code).await?;
    output(format, quiet, &joined, || {
        print_open_spaces(&joined);
        println!("Join them: wenlan team join <INVITE LINK>");
    })
}

/// The name a team's Space gets on this computer. A Space here with the
/// same name may hold this person's own pages: the team's copy goes beside
/// it as `<name> (<team>)`, never into it. A Space that already syncs with
/// this team keeps its name, so joining twice makes nothing new.
fn local_space_name(
    server_space: &str,
    team: &str,
    server: &str,
    here: &[String],
    shares: &[SharedSyncStatus],
) -> String {
    let syncs_with_team = |name: &str| {
        shares
            .iter()
            .any(|share| share.host.as_deref() == Some(server) && same_name(&share.target, name))
    };
    let taken = |name: &str| here.iter().any(|space| same_name(space, name));
    if !taken(server_space) || syncs_with_team(server_space) {
        return server_space.to_string();
    }
    format!("{server_space} ({team})")
}

/// One Space the join synced.
#[derive(serde::Serialize)]
struct JoinedSpace {
    /// Its name on the team's server.
    space: String,
    /// Its name on this computer.
    local: String,
    access: TeamAccess,
    counts: wenlan_types::shared_space::SharedSyncCounts,
}

#[derive(serde::Serialize)]
struct JoinedTeam {
    url: String,
    me: wenlan_types::team::TeamMe,
    spaces: Vec<JoinedSpace>,
}

/// Joins the team the way the app's Join does: keeps the membership (so
/// Spaces opened later follow), then syncs every Space open to this person.
async fn join_all(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    code: &str,
) -> Result<()> {
    client.joining_person()?;
    let found = client.team_join(code).await?;
    let me = client.team_remember_membership(code).await?;
    let here: Vec<String> = client
        .list_spaces()
        .await?
        .into_iter()
        .map(|space| space.name)
        .collect();
    let shares = client.shared_list().await?;
    let team = me
        .team
        .as_ref()
        .and_then(|team| team.name.clone())
        .unwrap_or_else(|| found.url.clone());
    let mut spaces = Vec::new();
    for entry in &me.spaces {
        let local = local_space_name(&entry.space, &team, &found.url, &here, &shares);
        let counts = client
            .shared_sync(&local, &host_request(code, &entry.space))
            .await?;
        spaces.push(JoinedSpace {
            space: entry.space.clone(),
            local,
            access: entry.access,
            counts,
        });
    }
    let joined = JoinedTeam {
        url: found.url,
        me,
        spaces,
    };
    let library = if quiet || format == ResolvedFormat::Json {
        None
    } else {
        client.team_joined_library().await.ok()
    };
    output(format, quiet, &joined, || {
        println!("Joined {team} as {}.", joined.me.name);
        if joined.spaces.is_empty() && joined.me.library_spaces.is_empty() {
            println!("No legacy Spaces are open to you yet. Published pages are read-only in the team library and appear here when the server is reachable.");
        }
        for space in &joined.spaces {
            let access = match space.access {
                TeamAccess::Read => " (read only)",
                TeamAccess::Write => "",
            };
            let pages = pages_taken(&space.counts);
            if space.local == space.space {
                println!("  {}{access}: {pages}", space.space);
            } else {
                println!(
                    "  {}{access}: {pages}, here as \"{}\"",
                    space.space, space.local
                );
            }
        }
        print_library_spaces(&joined.me.library_spaces, "");
        print_joined_library_summary(&joined, library.as_ref());
    })
}

/// What came in from a team's Space, and what did not.
fn pages_taken(counts: &wenlan_types::shared_space::SharedSyncCounts) -> String {
    let pages = |count: u32| format!("{count} page{}", if count == 1 { "" } else { "s" });
    let mut line = format!("{} taken", pages(counts.applied));
    if counts.conflicts > 0 {
        let both = counts.conflicts;
        let yours = if both == 1 {
            "yours is in the page's history or on a page of its own"
        } else {
            "yours are in each page's history or on a page of their own"
        };
        line += &format!(", {both} also edited here (the team's version was taken, {yours})");
    }
    if counts.skipped > 0 {
        line += &format!(", {} could not be taken yet", pages(counts.skipped));
    }
    line
}

fn print_joined_library_summary(
    joined: &JoinedTeam,
    library: Option<&wenlan_types::team_library::JoinedTeamLibraries>,
) {
    let team_id = joined.me.team.as_ref().map(|team| team.id.as_str());
    let entry = library.and_then(|all| {
        all.teams
            .iter()
            .find(|candidate| candidate.team.as_ref().map(|team| team.id.as_str()) == team_id)
    });
    match entry.map(|entry| &entry.library) {
        Some(wenlan_types::team_library::JoinedTeamLibraryState::Ready {
            spaces,
            team_pages,
            ..
        }) => {
            println!("Published pages open in the team library:");
            if spaces.is_empty() && team_pages.is_empty() {
                println!("  No published pages are open yet.");
            } else {
                if !team_pages.is_empty() {
                    println!("  Whole team: {}", page_count(team_pages.len()));
                }
                for space in spaces {
                    println!("  {}: {}", space.space.name, page_count(space.pages.len()));
                }
            }
        }
        _ => println!(
            "Published pages will show in the Wenlan app when the team server is reachable."
        ),
    }
    println!(
        "Connect your AI tool too: `wenlan login {} --tool <TOOL>`.",
        joined.url
    );
}

fn host_request(code: &str, server_space: &str) -> SharedSyncRequest {
    SharedSyncRequest {
        bring_together: None,
        folder: String::new(),
        member_name: None,
        host: Some(SharedHost {
            code: code.to_string(),
            key: None,
            space: Some(server_space.to_string()),
        }),
        member_id: None,
    }
}

async fn join_one(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    code: &str,
    server_space: String,
    local_space: Option<String>,
) -> Result<()> {
    let local = local_space.unwrap_or_else(|| server_space.clone());
    let counts = client
        .shared_sync(&local, &host_request(code, &server_space))
        .await?;
    output(format, quiet, &counts, || {
        println!(
            "Synced '{}' with '{}' on the team server: {} sent, {} taken, {} edited at the same time, {} skipped.",
            local, server_space, counts.exported, counts.applied, counts.conflicts, counts.skipped
        );
    })
}

/// The joined team that `given` names: its server's address or the team's
/// name. With nothing given, the only team this computer is on.
fn pick_team<'a>(
    joined: &'a [TeamMembershipInfo],
    given: Option<&str>,
) -> Result<&'a TeamMembershipInfo> {
    let listed = || {
        joined
            .iter()
            .map(|team| format!("  {}", team_label(team)))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let Some(given) = given.map(str::trim).filter(|given| !given.is_empty()) else {
        return match joined {
            [] => bail!("this computer has not joined a team"),
            [team] => Ok(team),
            _ => bail!(
                "this computer is on {} teams. Say which: wenlan team leave <TEAM>\n{}",
                joined.len(),
                listed()
            ),
        };
    };
    let matches: Vec<&TeamMembershipInfo> = joined
        .iter()
        .filter(|team| {
            team.url.trim_end_matches('/') == given.trim_end_matches('/')
                || team
                    .team
                    .as_ref()
                    .and_then(|info| info.name.as_deref())
                    .is_some_and(|name| same_name(name, given))
        })
        .collect();
    match matches.as_slice() {
        [team] => Ok(team),
        [] if joined.is_empty() => bail!("this computer has not joined a team"),
        [] => bail!(
            "this computer is not on a team called \"{given}\". It is on:\n{}",
            listed()
        ),
        _ => bail!(
            "more than one team here is called \"{given}\". Use its address:\n{}",
            listed()
        ),
    }
}

#[derive(serde::Serialize)]
struct LeftTeam {
    url: String,
    /// The Spaces that stopped syncing; their pages stay here.
    spaces: Vec<String>,
}

/// Leaves a team the way the app does: every Space it shares stops syncing
/// here, then the team is forgotten. Pages already here stay.
async fn leave(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    given: Option<String>,
) -> Result<()> {
    let (joined, shares) = joined(client).await?;
    let team = pick_team(&joined, given.as_deref())?;
    let label = team_label(team);
    // Forgetting comes first: only the person may do it, so a refusal stops
    // here with every Space still syncing.
    client.team_forget_membership(&team.url).await?;
    let mut spaces = Vec::new();
    for share in team_shares(&shares, &team.url) {
        client.shared_leave(&share.target).await?;
        spaces.push(share.target.clone());
    }
    let left = LeftTeam {
        url: team.url.clone(),
        spaces,
    };
    output(format, quiet, &left, || {
        println!("Left {label}.");
        if !left.spaces.is_empty() {
            println!(
                "Stopped syncing: {}. The pages already on this computer stay.",
                left.spaces.join(", ")
            );
        }
    })
}

fn page_count(count: usize) -> String {
    if count == 1 {
        "1 page".to_string()
    } else {
        format!("{count} pages")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ux_add_8_joining_a_team_says_what_did_not_come_in() {
        let mut counts = wenlan_types::shared_space::SharedSyncCounts {
            applied: 1,
            ..Default::default()
        };
        assert_eq!(pages_taken(&counts), "1 page taken");
        counts.conflicts = 1;
        counts.skipped = 2;
        assert_eq!(
            pages_taken(&counts),
            "1 page taken, 1 also edited here (the team's version was taken, yours is in the \
             page's history or on a page of its own), 2 pages could not be taken yet"
        );
    }

    #[test]
    fn space_access_suffix() {
        let r = parse_space_access("Work:read").unwrap();
        assert_eq!((r.space.as_str(), r.access), ("Work", TeamAccess::Read));
        let w = parse_space_access("Work").unwrap();
        assert_eq!(w.access, TeamAccess::Write);
        // A colon that is not an access suffix stays in the name.
        assert_eq!(parse_space_access("a:b").unwrap().space, "a:b");
        assert!(parse_space_access(":read").is_err());
    }

    fn member(id: &str, name: &str, removed: bool) -> TeamMember {
        TeamMember {
            id: id.into(),
            name: name.into(),
            spaces: vec![],
            added_at: "2026-11-15T00:00:00Z".into(),
            removed_at: removed.then(|| "2026-11-15T01:00:00Z".into()),
            role: Default::default(),
            admin: false,
            sign_in: None,
            library_access: None,
        }
    }

    #[test]
    fn a_member_is_found_by_id_or_by_a_name_only_one_person_has() {
        let members = [
            member("m1", "Amy", false),
            member("m2", "Bo", true),
            member("m3", "Bo", false),
        ];
        assert_eq!(resolve_member(&members, "m2").unwrap().id, "m2");
        assert_eq!(resolve_member(&members, " amy ").unwrap().id, "m1");
        // A removed member's name does not make the name ambiguous.
        assert_eq!(resolve_member(&members, "Bo").unwrap().id, "m3");
        assert!(resolve_member(&members, "Cy").is_err());
    }

    #[test]
    fn two_people_with_one_name_are_never_picked_between() {
        let members = [member("m1", "Amy", false), member("m2", "amy", false)];
        let error = resolve_member(&members, "Amy").unwrap_err().to_string();
        assert!(error.contains("m1") && error.contains("m2"), "{error}");
    }

    fn share(target: &str, host: Option<&str>) -> SharedSyncStatus {
        serde_json::from_value(serde_json::json!({
            "kind": "space", "target": target, "folder": "/f", "host": host,
            "member_id": "m", "member_name": "Amy", "members": [], "last": null,
        }))
        .unwrap()
    }

    #[test]
    fn only_someone_with_just_the_invite_link_is_shown_read_only() {
        let member = |sign_in: Option<wenlan_types::team::TeamMemberSignIn>| TeamMember {
            sign_in,
            ..serde_json::from_value(serde_json::json!({
                "id": "m1", "name": "Bo", "spaces": [], "added_at": "2026-11-25T00:00:00Z"
            }))
            .unwrap()
        };
        let signed = |providers: &[&str], invited: bool| {
            Some(wenlan_types::team::TeamMemberSignIn {
                providers: providers.iter().map(|p| p.to_string()).collect(),
                invited,
                ..Default::default()
            })
        };
        assert!(link_only(&member(None)));
        assert!(link_only(&member(signed(&[], false))));
        assert!(!link_only(&member(signed(&["google"], false))));
        // A sign-in invite not used yet: they will sign in to join.
        assert!(!link_only(&member(signed(&[], true))));
    }

    #[test]
    fn an_invite_key_without_sign_in_is_shown_with_read_access() {
        let issued: TeamMemberKey = serde_json::from_value(serde_json::json!({
            "member": { "id": "m1", "name": "Ilse", "added_at": "2026-11-25T00:00:00Z",
                        "spaces": [{ "space": "Product", "access": "write" }] },
            "key": "wlt_x",
        }))
        .unwrap();
        let mut shown = issued.member.spaces.clone();
        read_only(&mut shown);
        assert_eq!(access_list(&shown), "Product (read)");
        // The key itself is printed as the server gave it.
        assert_eq!(issued.member.spaces[0].access, TeamAccess::Write);
    }

    #[test]
    fn a_teams_space_goes_beside_an_own_space_of_the_same_name() {
        let here = vec!["Product".to_string()];
        let server = "http://team.test:7879";
        // Nothing here by that name: the team's name for it.
        assert_eq!(
            local_space_name("Notes", "Acme", server, &here, &[]),
            "Notes"
        );
        // This person's own Space has the name: the team's copy goes beside it.
        assert_eq!(
            local_space_name("Product", "Acme", server, &here, &[]),
            "Product (Acme)"
        );
        // It already syncs with this team: joining again makes nothing new.
        let synced = [share("Product", Some(server))];
        assert_eq!(
            local_space_name("Product", "Acme", server, &here, &synced),
            "Product"
        );
        // Syncing with another team does not count.
        let other = [share("Product", Some("http://other.test:7879"))];
        assert_eq!(
            local_space_name("Product", "Acme", server, &here, &other),
            "Product (Acme)"
        );
    }

    fn joined_team(url: &str, name: Option<&str>) -> TeamMembershipInfo {
        TeamMembershipInfo {
            url: url.into(),
            team: name.map(|name| wenlan_types::team::TeamInfo {
                id: url.into(),
                name: Some(name.into()),
            }),
            owner: false,
            admin: false,
            library_spaces: Vec::new(),
            link_ended: false,
        }
    }

    #[test]
    fn the_team_to_leave_is_the_only_one_or_the_one_named() {
        let one = [joined_team("http://a.test:7879", Some("Acme"))];
        assert_eq!(pick_team(&one, None).unwrap().url, "http://a.test:7879");
        let two = [
            joined_team("http://a.test:7879", Some("Acme")),
            joined_team("http://b.test:7879", Some("Beta")),
        ];
        assert!(pick_team(&two, None).is_err());
        assert_eq!(
            pick_team(&two, Some("beta")).unwrap().url,
            "http://b.test:7879"
        );
        assert_eq!(
            pick_team(&two, Some("http://a.test:7879/")).unwrap().url,
            "http://a.test:7879"
        );
        assert!(pick_team(&two, Some("Gamma")).is_err());
        assert!(pick_team(&[], None).is_err());
    }

    #[test]
    fn a_space_that_still_syncs_names_a_team_the_daemon_did_not_list() {
        let shares = [
            share("Product", Some("http://a.test:7879")),
            share("Own", None),
        ];
        let joined = joined_teams(vec![], &shares);
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].url, "http://a.test:7879");
        // Listed by the daemon already: not listed twice.
        let listed = vec![joined_team("http://a.test:7879", Some("Acme"))];
        assert_eq!(joined_teams(listed, &shares).len(), 1);
    }

    #[test]
    fn everyone_takes_write_read_or_nobody() {
        assert_eq!(parse_everyone("Read").unwrap(), TeamEveryone::Read);
        assert_eq!(parse_everyone("nobody").unwrap(), TeamEveryone::Nobody);
        assert!(parse_everyone("all").is_err());
    }
}
