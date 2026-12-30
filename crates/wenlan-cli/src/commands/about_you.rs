// SPDX-License-Identifier: Apache-2.0
//! `wenlan about-you`: read and change the page of facts about the person
//! that their AI tools get at the start of a chat (UX-YOU-4).

use anyhow::Result;
use clap::Subcommand;
use wenlan_types::about_you::{
    AboutYouChangeRequest, AboutYouChanged, AboutYouFact, AboutYouUndoRequest,
};

use crate::client::WenlanClient;
use crate::output::{print_json, ResolvedFormat};

#[derive(Subcommand)]
pub enum AboutYouCmd {
    /// Add one fact, such as "New to code".
    Add {
        /// One short sentence.
        fact: String,
        /// The line on the page it takes the place of.
        #[arg(long, value_name = "LINE")]
        replaces: Option<String>,
        /// For a plan that ends: its last day. The line drops off after it.
        #[arg(long, value_name = "YYYY-MM-DD")]
        until: Option<String>,
        /// The person's own words, when an AI tool runs this for them.
        #[arg(long, value_name = "WORDS")]
        said: Option<String>,
    },
    /// Take one line off the page.
    Remove {
        /// The line as it stands on the page.
        line: String,
    },
    /// Take the last change back.
    Undo {
        /// The id of an earlier change.
        id: Option<String>,
    },
}

const EMPTY: &str = "Your About you page is empty. Tell any AI tool about yourself, or add a line:\n  wenlan about-you add \"New to code\"";

pub async fn run(
    client: &WenlanClient,
    format: ResolvedFormat,
    quiet: bool,
    cmd: Option<AboutYouCmd>,
) -> Result<()> {
    // An Undo is not itself undone.
    let undoing = matches!(cmd, Some(AboutYouCmd::Undo { .. }));
    let changed = match cmd {
        None => {
            let page = client.about_you().await?;
            match format {
                ResolvedFormat::Json => print_json(&page)?,
                ResolvedFormat::Table if page.text.is_empty() => println!("{EMPTY}"),
                ResolvedFormat::Table => println!("{}", page.text),
            }
            return Ok(());
        }
        Some(AboutYouCmd::Add {
            fact,
            replaces,
            until,
            said,
        }) => {
            let request = AboutYouChangeRequest {
                add: vec![AboutYouFact {
                    // Typed in the terminal, the line is what they said, and
                    // saying it again puts back a line they once took off.
                    said_again: said.is_none(),
                    said: said.unwrap_or_else(|| fact.clone()),
                    fact,
                    replaces,
                    until,
                }],
                remove: Vec::new(),
                without_words: false,
            };
            client.change_about_you(&request).await?
        }
        Some(AboutYouCmd::Remove { line }) => {
            let request = AboutYouChangeRequest {
                add: Vec::new(),
                remove: vec![line],
                without_words: false,
            };
            client.change_about_you(&request).await?
        }
        Some(AboutYouCmd::Undo { id }) => {
            client.undo_about_you(&AboutYouUndoRequest { id }).await?
        }
    };
    if quiet {
        return Ok(());
    }
    match format {
        ResolvedFormat::Json => print_json(&changed),
        ResolvedFormat::Table => {
            println!("{}", said_back(&changed, undoing));
            Ok(())
        }
    }
}

fn said_back(changed: &AboutYouChanged, undoing: bool) -> String {
    match &changed.change {
        Some(change) if !undoing => format!(
            "{}\nTo take it back: wenlan about-you undo {}",
            changed.told, change.id
        ),
        _ => changed.told.clone(),
    }
}
