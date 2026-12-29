// SPDX-License-Identifier: Apache-2.0
//! `wenlan spaces list/add/default/move/show/share-sync` — manage memory spaces.

use anyhow::{bail, Result};
use clap::Subcommand;

use wenlan_types::responses::KnowledgeFolderEntry;
use wenlan_types::shared_space::SharedKind;
use wenlan_types::sidebar_order::SidebarOrder;
use wenlan_types::Space;

use crate::client::WenlanClient;
use crate::output::ResolvedFormat;

#[derive(Subcommand)]
pub enum SpaceCmd {
    /// List all registered spaces.
    List,
    /// Register a new space.
    Add {
        /// Space name (e.g. "career", "health", "ideas").
        name: String,
        /// Also set this space as the default.
        #[arg(long)]
        default: bool,
    },
    /// Get or set the default space.
    Default {
        /// Space name to set as default. Omit to print the current default.
        #[arg(conflicts_with = "clear")]
        name: Option<String>,
        /// Clear the daemon-owned default save space.
        #[arg(long)]
        clear: bool,
    },
    /// Show or change the order of Spaces and folders in the app's sidebar.
    /// The names you give go to the top, in that order; the others stay as
    /// they were.
    Order {
        /// Spaces, or folders at the top level.
        names: Vec<String>,
        /// Put this one away under More. Can be given more than once.
        #[arg(long, value_name = "NAME")]
        more: Vec<String>,
    },
    /// Delete a Space. The pages in it stay.
    /// Asks first.
    #[command(alias = "remove")]
    Delete {
        /// Space name, as `wenlan spaces list` prints it.
        name: String,
        /// Do not ask.
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Bulk-reassign all memories from one space to another.
    #[command(hide = true)]
    Move {
        /// Source space.
        from: String,
        /// Destination space.
        to: String,
    },
    /// Show detail for a space — name, description, memory count, entity count, default + starred flags.
    Show {
        /// Space name.
        name: String,
    },
    /// Share a Space's pages through a folder a sync tool (Google Drive,
    /// iCloud) keeps the same on each member's computer: write this Space's
    /// new page versions there and take the other members' versions. Pages
    /// only; nothing from other Spaces, memories or chats goes into the folder.
    #[command(hide = true)]
    ShareSync {
        // Not called `space`: that id is the global `--space` flag, and
        // clap would fill it with this value.
        /// Space name.
        #[arg(value_name = "SPACE")]
        space_name: String,
        /// The shared folder. The first sync adds you to it.
        #[arg(long)]
        folder: std::path::PathBuf,
        /// The name the other members see for you. Left out, your display
        /// name in Settings.
        #[arg(long)]
        name: Option<String>,
    },
}

pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    strict_space: Option<&str>,
    cmd: SpaceCmd,
) -> Result<()> {
    if strict_space.is_some() && !matches!(cmd, SpaceCmd::List | SpaceCmd::Show { .. }) {
        bail!("WENLAN_SPACE limits this terminal to one Space. Run `wenlan spaces` commands other than `list` and `show` without WENLAN_SPACE.");
    }
    match cmd {
        SpaceCmd::List => list(client, format, quiet, strict_space).await,
        SpaceCmd::Add { name, default } => add(client, format, quiet, &name, default).await,
        SpaceCmd::Default { name, clear } => {
            default_cmd(client, format, quiet, name.as_deref(), clear).await
        }
        SpaceCmd::Order { names, more } => order(client, format, quiet, &names, &more).await,
        SpaceCmd::Delete { name, yes } => delete(client, quiet, &name, yes).await,
        SpaceCmd::Move { from, to } => move_cmd(client, format, quiet, &from, &to).await,
        SpaceCmd::Show { name } => {
            if let Some(strict) = strict_space.filter(|strict| *strict != name) {
                bail!("WENLAN_SPACE limits this terminal to the Space '{strict}'. Run `wenlan spaces show` without WENLAN_SPACE to see another one.");
            }
            show(client, format, quiet, &name).await
        }
        SpaceCmd::ShareSync {
            space_name,
            folder,
            name,
        } => share_sync(client, format, quiet, &space_name, &folder, name.as_deref()).await,
    }
}

async fn list(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    strict_space: Option<&str>,
) -> Result<()> {
    let mut spaces = client.list_spaces().await?;
    if let Some(strict) = strict_space {
        spaces.retain(|space| space.name == strict);
        if spaces.is_empty() {
            bail!("WENLAN_SPACE limits this terminal to the Space '{strict}', which does not exist. Run `wenlan spaces list` without WENLAN_SPACE to see the ones there are.");
        }
    }
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => crate::output::print_json(&spaces)?,
        ResolvedFormat::Table => {
            if spaces.is_empty() {
                println!("(no spaces registered)");
                return Ok(());
            }
            println!(
                "{:<20} {:<10} {:<10} {:<8}",
                "NAME", "MEMORIES", "ENTITIES", "DEFAULT?"
            );
            for s in &spaces {
                println!(
                    "{:<20} {:<10} {:<10} {:<8}",
                    s.name,
                    s.memory_count,
                    s.entity_count,
                    if s.is_default { "yes" } else { "" }
                );
            }
        }
    }
    Ok(())
}
async fn add(
    client: &WenlanClient,
    _format: ResolvedFormat,
    quiet: bool,
    name: &str,
    set_default: bool,
) -> Result<()> {
    match client.create_space(name).await {
        Ok(()) => {
            if !quiet {
                println!("Registered space '{}'.", name);
            }
        }
        Err(e) => {
            // Best-effort detection of "already exists" via error string match.
            // The daemon currently returns 500 on UNIQUE constraint failure;
            // surface as a non-fatal warning so the --default flow can proceed.
            let s = e.to_string().to_lowercase();
            let already_exists = s.contains("unique constraint")
                || s.contains("already exists")
                || s.contains("duplicate");
            if already_exists {
                if !quiet {
                    println!("Space '{}' already registered (no-op).", name);
                }
            } else {
                return Err(e);
            }
        }
    }
    if set_default {
        let space = client.get_space(name).await?;
        client.set_default_space(space.id).await?;
        if !quiet {
            println!("Set '{}' as the Default save space.", name);
        }
    }
    Ok(())
}
/// The row a person means by `name`: a Space, or a top-level folder in none.
/// Rules and Skills keep rows of their own, which do not move.
fn row_key(name: &str, spaces: &[Space], folders: &[KnowledgeFolderEntry]) -> Option<String> {
    let space = |name: &str| spaces.iter().find(|space| space.name == name);
    if let Some(space) = space(name) {
        return Some(format!("space:{}", space.id));
    }
    let folder = folders
        .iter()
        .find(|folder| folder.parent_path.is_empty() && folder.name == name)?;
    match (folder.kept_by.as_deref(), folder.kept_name.as_deref()) {
        (Some("section"), _) => None,
        (Some("space"), Some(kept)) => space(kept).map(|space| format!("space:{}", space.id)),
        _ => Some(format!("folder:{}", folder.path)),
    }
}

/// `first` at the top and `away` under More; every other row keeps its place.
fn arranged(before: SidebarOrder, first: Vec<String>, away: Vec<String>) -> SidebarOrder {
    let moved = |key: &String| first.contains(key) || away.contains(key);
    let stay = |keys: Vec<String>| {
        keys.into_iter()
            .filter(|key| !moved(key))
            .collect::<Vec<_>>()
    };
    let rest = stay(before.shown.unwrap_or_default());
    let more = stay(before.more);
    SidebarOrder {
        shown: Some([first.clone(), rest].concat()),
        more: [more, away.clone()].concat(),
        inside: before.inside,
    }
}

async fn order(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    names: &[String],
    more: &[String],
) -> Result<()> {
    let spaces = client.list_spaces().await?;
    let folders = client.list_folders().await?.folders;
    let mut order = client.get_sidebar_order().await?;
    if !names.is_empty() || !more.is_empty() {
        let mut keys = Vec::new();
        for name in names.iter().chain(more) {
            let Some(key) = row_key(name, &spaces, &folders) else {
                bail!("No Space or top-level folder named '{name}'. Names are case-sensitive; `wenlan spaces order` shows them. Nothing changed.");
            };
            if keys.contains(&key) {
                bail!("'{name}' is named twice. Nothing changed.");
            }
            keys.push(key);
        }
        let away = keys.split_off(names.len());
        order = client
            .set_sidebar_order(&arranged(order, keys, away))
            .await?;
    }
    if quiet {
        return Ok(());
    }
    let mut rows: Vec<(String, &str)> = spaces
        .iter()
        .map(|space| (format!("space:{}", space.id), space.name.as_str()))
        .chain(
            folders
                .iter()
                .filter(|folder| folder.parent_path.is_empty())
                .filter(|folder| {
                    !matches!(
                        folder.kept_by.as_deref(),
                        Some("space" | "section" | "team")
                    )
                })
                .map(|folder| (format!("folder:{}", folder.path), folder.name.as_str())),
        )
        .collect();
    rows.sort_by_key(|(_, name)| name.to_lowercase());
    // A Space or folder that is gone keeps its place in the saved order, unseen.
    let named = |keys: &[String]| -> Vec<&str> {
        let name = |key: &String| {
            rows.iter()
                .find(|(row, _)| row == key)
                .map(|(_, name)| *name)
        };
        keys.iter().filter_map(name).collect()
    };
    let saved = order.shown.unwrap_or_default();
    let (shown, away) = (named(&saved), named(&order.more));
    let unplaced: Vec<&str> = rows
        .iter()
        .filter(|(key, _)| !saved.contains(key) && !order.more.contains(key))
        .map(|(_, name)| *name)
        .collect();
    if let ResolvedFormat::Json = format {
        return crate::output::print_json(&serde_json::json!({
            "shown": shown, "more": away, "not_placed": unplaced,
        }));
    }
    if shown.is_empty() && away.is_empty() {
        println!(
            "Not arranged yet: the sidebar lists the ones used most, A to Z. There are: {}",
            unplaced.join(", ")
        );
        return Ok(());
    }
    for name in shown {
        println!("{name}");
    }
    if !unplaced.is_empty() {
        println!("Then, A to Z: {}", unplaced.join(", "));
    }
    if !away.is_empty() {
        println!("Under More: {}", away.join(", "));
    }
    Ok(())
}

/// The question before a Space goes: what stays, and who loses access.
fn delete_question(name: &str, hosted: bool) -> String {
    if hosted {
        return format!(
            "Delete the Space '{name}'? Your own pages in it stay. Pages sent to it leave the team, and your teammates lose access."
        );
    }
    format!("Delete the Space '{name}'? The pages in it stay.")
}

async fn delete(client: &WenlanClient, quiet: bool, name: &str, yes: bool) -> Result<()> {
    // Space names are case-sensitive: "wenlan" and "Wenlan" are two Spaces.
    let spaces = client.list_spaces().await?;
    let Some(space) = spaces.iter().find(|s| s.name == name) else {
        let known: Vec<&str> = spaces.iter().map(|s| s.name.as_str()).collect();
        anyhow::bail!(
            "No Space named '{name}'. Names are case-sensitive; `wenlan spaces list` shows them{}.",
            if known.is_empty() {
                String::new()
            } else {
                format!(" ({})", known.join(", "))
            }
        );
    };
    // A Space this computer hosts for a team: removing it ends the team's access.
    let hosted = client.shared_list().await.map_err(|error| {
        anyhow::anyhow!(
            "Could not check whether teammates use the Space '{}': {error:#} Nothing deleted. Try again.",
            space.name
        )
    })?;
    let hosted = hosted
        .iter()
        .any(|share| share.kind == SharedKind::Space && share.target == space.name && share.hosted);
    let question = delete_question(&space.name, hosted);
    if !super::page_tools::confirm(&question, yes, "delete")? {
        if !quiet {
            println!("Nothing deleted.");
        }
        return Ok(());
    }
    if hosted {
        client.delete_team_space(&space.name).await?;
    } else {
        client.delete_space(&space.name).await?;
    }
    if !quiet {
        println!("Deleted the Space '{}'. The pages in it stay.", space.name);
    }
    Ok(())
}

async fn default_cmd(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    name: Option<&str>,
    clear: bool,
) -> Result<()> {
    if clear {
        client.clear_default_space().await?;
        if !quiet {
            println!("Cleared the Default save space.");
        }
        return Ok(());
    }

    let response = match name {
        Some(name) => {
            let space = client.get_space(name).await?;
            client.set_default_space(space.id).await?
        }
        None => client.get_default_space().await?,
    };
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => crate::output::print_json(&response)?,
        ResolvedFormat::Table => match response.space {
            Some(space) => {
                if name.is_some() {
                    println!("Set Default save space to '{}'.", space.name);
                } else {
                    println!("{}", space.name);
                }
            }
            None => {
                println!("(no Default save space set; new writes use Uncategorized)");
            }
        },
    }
    Ok(())
}
async fn move_cmd(
    client: &WenlanClient,
    _format: ResolvedFormat,
    quiet: bool,
    from: &str,
    to: &str,
) -> Result<()> {
    let n = client.move_space(from, to).await?;
    if !quiet {
        println!(
            "Moved {} memory rows from '{}' to '{}'; pages and entities were cascaded.",
            n, from, to
        );
    }
    Ok(())
}
async fn show(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    name: &str,
) -> Result<()> {
    let space = client.get_space(name).await?;
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => crate::output::print_json(&space)?,
        ResolvedFormat::Table => {
            println!("Name:           {}", space.name);
            if let Some(desc) = &space.description {
                println!("Description:    {}", desc);
            }
            println!("Memory count:   {}", space.memory_count);
            println!("Entity count:   {}", space.entity_count);
            if space.starred {
                println!("Starred:        yes");
            }
            if space.is_default {
                println!("Default:        yes");
            }
        }
    }
    Ok(())
}

async fn share_sync(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    space: &str,
    folder: &std::path::Path,
    name: Option<&str>,
) -> Result<()> {
    // The daemon may run in another folder; it needs the whole path.
    let folder = std::path::absolute(folder)?;
    let counts = client
        .shared_sync(
            space,
            &wenlan_types::shared_space::SharedSyncRequest {
                folder: folder.to_string_lossy().into_owned(),
                member_name: name.map(str::to_string),
                host: None,
                member_id: None,
            },
        )
        .await?;
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => crate::output::print_json(&counts)?,
        ResolvedFormat::Table => {
            println!(
                "Synced '{}' with {}: {} written to the folder, {} taken from it, {} edited at the same time, {} skipped.",
                space,
                folder.display(),
                counts.exported,
                counts.applied,
                counts.conflicts,
                counts.skipped
            );
        }
    }
    Ok(())
}
