// SPDX-License-Identifier: Apache-2.0
//! Terminal review of an explicit team publication.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use wenlan_types::team::TeamAccess;
use wenlan_types::team_library::{
    TeamDraft, TeamItemKind, TeamPublication, TeamTerminalAction, TeamTerminalReply, TeamText,
};

use crate::client::WenlanClient;
use crate::commands::page_tools::opened_by_an_ai_tool;

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum OriginalKind {
    Page,
    Memory,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum LibraryAccess {
    Read,
    Write,
    None,
}

impl LibraryAccess {
    pub(super) fn grant(self) -> Option<TeamAccess> {
        match self {
            Self::Read => Some(TeamAccess::Read),
            Self::Write => Some(TeamAccess::Write),
            Self::None => None,
        }
    }
}

#[derive(clap::Args)]
pub struct PublishArgs {
    #[arg(value_enum)]
    kind: OriginalKind,
    /// ID in this computer's personal library.
    id: String,
    /// Destination Space ID. Omit to publish directly to the team.
    #[arg(long)]
    space_id: Option<String>,
    /// Publish the page as the Brief for this destination.
    #[arg(long)]
    brief: bool,
    /// A local JSON file containing edited title and body.
    #[arg(long)]
    text: Option<PathBuf>,
    /// A local JSON object mapping personal source IDs to edited title and body.
    /// Sources still require selection during review.
    #[arg(long)]
    redactions: Option<PathBuf>,
}

fn print_json(value: &impl Serialize) -> Result<()> {
    println!("{}", crate::commands::rulesync::terminal_json(value)?);
    Ok(())
}

async fn prepare(client: &WenlanClient, kind: OriginalKind, id: &str) -> Result<TeamDraft> {
    ensure!(
        client.is_local(),
        "Prepare the draft against your personal Wenlan on this computer."
    );
    let kind = match kind {
        OriginalKind::Page => TeamItemKind::Page,
        OriginalKind::Memory => TeamItemKind::Memory,
    };
    client.team_library_draft(kind, id).await
}

pub(super) async fn draft(client: &WenlanClient, kind: OriginalKind, id: &str) -> Result<()> {
    print_json(&prepare(client, kind, id).await?)
}

fn reviewable(client: &WenlanClient) -> Result<()> {
    ensure!(
        client.is_local(),
        "Use the team host's terminal or sign in to the team publication API for a joined team."
    );
    ensure!(
        client.is_the_persons_command(),
        "A person must review this from their own terminal.{}",
        opened_by_an_ai_tool()
    );
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "Use an interactive terminal to review and confirm this change."
    );
    Ok(())
}

/// Ask `question` and read one line. The answer goes on its own line after
/// "> ", so what the person types never runs on after the question.
fn answer(question: &str) -> Result<String> {
    print!("{}", prompt_text(question));
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(answer.trim().to_owned())
}

/// Said instead of the memory choice when the team does not take memories.
fn private_sources_line(count: usize) -> String {
    let cited = if count == 1 {
        "one of your memories".to_owned()
    } else {
        format!("{count} of your memories")
    };
    format!(
        "This page cites {cited}. This team doesn't take memories, so teammates see them as \"private source\"."
    )
}

fn prompt_text(question: &str) -> String {
    format!("{question}\n> ")
}

fn read_edits<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(&std::fs::read(path)?).context("Read the local review JSON")
}

pub(super) async fn publish(client: &WenlanClient, args: PublishArgs) -> Result<()> {
    reviewable(client)?;
    let mut candidate = prepare(client, args.kind, &args.id).await?;
    let kind = candidate.item.original.kind;
    ensure!(
        !args.brief || kind == TeamItemKind::Page,
        "Only a page can be a Brief."
    );
    if let Some(path) = args.text {
        candidate.item.text = read_edits(&path)?;
    }
    let mut edits: BTreeMap<String, TeamText> = args
        .redactions
        .as_deref()
        .map(read_edits)
        .transpose()?
        .unwrap_or_default();
    for source in &mut candidate.sources {
        if let Some(edit) = edits.remove(&source.original.id) {
            source.text = edit;
        }
    }
    ensure!(
        edits.is_empty(),
        "The redactions file names an unavailable personal source."
    );
    let mut selected = BTreeSet::new();
    if !candidate.sources.is_empty() && !candidate.memories_shareable {
        // This team takes no memories: offering them would only fail later.
        println!("{}", private_sources_line(candidate.sources.len()));
    } else if !candidate.sources.is_empty() {
        println!("Personal sources for review");
        for (index, source) in candidate.sources.iter().enumerate() {
            print!("[ ] {}. ", index + 1);
            print_json(&source)?;
        }
        let selections = answer("Also make any cited memories available to this team? Enter numbers separated by commas, or press Enter to skip.")?;
        for selection in selections
            .split(',')
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            let index = selection
                .parse::<usize>()
                .context("Use the numbers shown next to the sources")?;
            ensure!(
                (1..=candidate.sources.len()).contains(&index),
                "No source numbered {index}."
            );
            selected.insert(index - 1);
        }
    }
    let private_source = candidate.omitted_sources || selected.len() < candidate.sources.len();
    let mut originals = vec![candidate.item.original];
    let mut memories = Vec::new();
    for (index, source) in candidate.sources.into_iter().enumerate() {
        if selected.contains(&index) {
            originals.push(source.original);
            memories.push(source.text);
        }
    }
    let draft = TeamPublication {
        kind,
        title: candidate.item.text.title,
        body: candidate.item.text.body,
        authorship: candidate.authorship,
        space_id: args.space_id,
        item_id: None,
        expected_revision: None,
        memories,
        private_source,
        brief: args.brief,
    };
    let reply = client
        .team_library_terminal(&TeamTerminalAction::Preview { draft, originals })
        .await?;
    let TeamTerminalReply::Preview { preview } = reply else {
        bail!("The host did not return a publication preview.");
    };
    print_json(&preview)?;
    if answer("Publish the reviewed text to this audience? Type yes to confirm.")? != "yes" {
        println!("Cancelled.");
        return Ok(());
    }
    let reply = client
        .team_library_terminal(&TeamTerminalAction::Publish {
            preview_id: preview.id,
        })
        .await?;
    print_json(&reply)
}

pub(super) async fn change(client: &WenlanClient, action: TeamTerminalAction) -> Result<()> {
    reviewable(client)?;
    if matches!(&action, TeamTerminalAction::Withdraw { .. })
        && answer("Withdraw this team item and its revisions? Type yes to confirm.")? != "yes"
    {
        println!("Cancelled.");
        return Ok(());
    }
    print_json(&client.team_library_terminal(&action).await?)
}

#[cfg(test)]
mod tests {
    use super::{private_sources_line, prompt_text};

    #[test]
    fn a_team_without_memories_says_cited_ones_stay_private() {
        assert_eq!(
            private_sources_line(10),
            "This page cites 10 of your memories. This team doesn't take memories, so teammates see them as \"private source\"."
        );
        assert!(private_sources_line(1).starts_with("This page cites one of your memories."));
    }

    #[test]
    fn the_answer_goes_on_its_own_line() {
        assert_eq!(
            prompt_text("Publish the reviewed text to this audience? Type yes to confirm."),
            "Publish the reviewed text to this audience? Type yes to confirm.\n> "
        );
    }
}
