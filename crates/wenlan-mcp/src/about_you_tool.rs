// SPDX-License-Identifier: Apache-2.0
//! `about_you`: read and change the person's page of facts about themself
//! (UX-YOU-1). It belongs to no Space, so only their own AI tools reach it,
//! like their personal rules.

use super::start_read::ABOUT_NOTE;
use super::{message_card, query_success, ToolProfile, TransportMode, WenlanMcpServer};
use crate::client::WenlanError;
use rmcp::{model::CallToolResult, ErrorData as McpError};
use serde::Deserialize;
use wenlan_types::about_you::{
    AboutYou, AboutYouChangeRequest, AboutYouChanged, AboutYouFact, AboutYouUndoRequest,
};

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AboutYouParams {
    /// Facts the person just told you about themself.
    #[serde(default)]
    pub add: Vec<AboutYouFactParam>,
    /// Lines the person asks to take off, as they stand on the page.
    #[serde(default)]
    pub remove: Vec<String>,
    /// The id of a change to take back, or `last`.
    #[serde(default)]
    pub undo: Option<String>,
    /// The ids in `tell_the_person` whose line you have told the person.
    #[serde(default)]
    pub told: Vec<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
// `said` is optional only for a web app, which is not offered it.
#[schemars(extend("required" = ["fact", "said"]))]
pub struct AboutYouFactParam {
    /// One short sentence in the person's language, like "New to code": what
    /// is true now, not what it was before.
    pub fact: String,
    /// The person's own words it comes from, quoted exactly.
    #[serde(default)]
    pub said: String,
    /// The line on the page this fact makes out of date, as it stands there.
    #[serde(default)]
    pub replaces: Option<String>,
    /// For a plan that ends: the last day it is true, YYYY-MM-DD.
    #[serde(default)]
    pub until: Option<String>,
    /// True only when a line that was taken off the page was just said again.
    #[serde(default)]
    pub said_again: bool,
}

/// The page with how to use it, as the start read gives it.
#[derive(serde::Serialize)]
struct PageRead {
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'static str>,
    #[serde(flatten)]
    page: AboutYou,
}

impl From<AboutYou> for PageRead {
    fn from(page: AboutYou) -> Self {
        Self {
            note: (!page.lines.is_empty()).then_some(ABOUT_NOTE),
            page,
        }
    }
}

impl WenlanMcpServer {
    pub async fn about_you_impl(&self, params: AboutYouParams) -> Result<CallToolResult, McpError> {
        if self.transport != TransportMode::Stdio && !self.owner_web_reads_personal_rules() {
            return Err(McpError::invalid_params(
                "About you is available only to the person's own AI tools.",
                None,
            ));
        }
        let changing = !params.add.is_empty() || !params.remove.is_empty();
        if changing && params.undo.is_some() {
            return Err(McpError::invalid_params(
                "Undo a change, or make one, not both in one call.",
                None,
            ));
        }
        if !params.told.is_empty() {
            let page = self.client.get::<AboutYou>(&told_path(&params.told)).await;
            if page.is_err() || (!changing && params.undo.is_none()) {
                return answer(page.map(PageRead::from));
            }
        }
        if let Some(id) = params.undo {
            let request = AboutYouUndoRequest {
                id: (id != "last").then_some(id),
            };
            return self.told_in_a_line(
                self.client
                    .post::<_, AboutYouChanged>("/api/about-you/undo", &request)
                    .await,
            );
        }
        if !changing {
            let page = self.client.get::<AboutYou>("/api/about-you").await;
            return answer(page.map(PageRead::from));
        }
        // An app on the web never sends the person's exact words (UX-CLOUD-8).
        let without_words = self.tool_profile == ToolProfile::WebWrite;
        let request = AboutYouChangeRequest {
            without_words,
            add: params
                .add
                .into_iter()
                .map(|fact| AboutYouFact {
                    fact: fact.fact,
                    said: if without_words {
                        String::new()
                    } else {
                        fact.said
                    },
                    replaces: fact.replaces,
                    until: fact.until,
                    said_again: fact.said_again,
                })
                .collect(),
            remove: params.remove,
        };
        self.told_in_a_line(
            self.client
                .post::<_, AboutYouChanged>("/api/about-you/change", &request)
                .await,
        )
    }

    /// The card has no line for this page yet, so where one card tells a
    /// message's changes, the AI tool is not to ask for an empty one.
    fn told_in_a_line(
        &self,
        result: Result<AboutYouChanged, WenlanError>,
    ) -> Result<CallToolResult, McpError> {
        let mut reply = answer(result)?;
        let empty = self
            .message_changes
            .as_ref()
            .is_some_and(|changes| changes.is_empty());
        if empty && reply.is_error != Some(true) {
            reply.content.push(rmcp::model::ContentBlock::text(
                message_card::TOLD_IN_A_LINE,
            ));
        }
        Ok(reply)
    }
}

/// What is not an id is left out, so it cannot change the address.
fn told_path(ids: &[String]) -> String {
    let ids: Vec<&str> = ids
        .iter()
        .map(String::as_str)
        .filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric()))
        .collect();
    format!("/api/about-you?told={}", ids.join(","))
}

fn answer<T: serde::Serialize>(result: Result<T, WenlanError>) -> Result<CallToolResult, McpError> {
    match result {
        Ok(value) => query_success(value),
        Err(error) => {
            let why = match error {
                WenlanError::Api {
                    reason: Some(reason),
                    ..
                } => reason,
                _ => "Wenlan did not answer.".to_owned(),
            };
            Ok(CallToolResult::error(vec![
                rmcp::model::ContentBlock::text(format!("{why} The page did not change.")),
            ]))
        }
    }
}

#[cfg(test)]
#[path = "about_you_tool_test.rs"]
mod tests;
