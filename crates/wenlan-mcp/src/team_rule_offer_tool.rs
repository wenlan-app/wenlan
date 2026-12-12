// SPDX-License-Identifier: Apache-2.0
//! `offer_team_rule_change`: the person's AI tool offers the team's owner or
//! an admin a change to one of the team's Rules pages, through this
//! computer's Wenlan and its member key (UX-RULE-SHARE-5). It is sent as the
//! person's AI tool and changes nothing until the owner or an admin accepts
//! it. No tool locks or unlocks a rule: only the person does.

use super::{query_success, WenlanMcpServer};
use crate::client::WenlanError;
use crate::plan_answer::AI_TOOL_MARKER;
use rmcp::{model::CallToolResult, ErrorData as McpError};
use serde::Deserialize;
use wenlan_types::team::{
    TeamRulesOfferAnswer, TeamRulesOfferCode, TeamRulesOfferOutcome, TeamRulesOfferRequest,
};

/// The daemon route the tool calls.
pub(crate) const OFFER_PATH: &str = "/api/team/rules/offer";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OfferTeamRuleChangeParams {
    /// `everyone` for the team's rules everywhere, else the team project's
    /// (Space's) name.
    pub space: String,
    /// The page's whole new text: the team's current text with your change
    /// made in it, not only the new lines.
    pub markdown: String,
    /// The team's name, as in "Team rules for <team>". Needed only when the
    /// person is on more than one team.
    #[serde(default)]
    pub team: Option<String>,
}

/// What the tool returns: the team's name, what happened and, in words,
/// what to do next. The team server's address stays on this computer.
#[derive(Debug, serde::Serialize)]
struct OfferReply {
    #[serde(skip_serializing_if = "Option::is_none")]
    team: Option<String>,
    #[serde(flatten)]
    outcome: TeamRulesOfferOutcome,
    message: String,
}

fn owner(answer: &TeamRulesOfferAnswer) -> String {
    match &answer.team {
        Some(team) => format!("{team}'s owner"),
        None => "the team's owner".into(),
    }
}

/// The words for an answer, ending with what to do next.
fn message(answer: &TeamRulesOfferAnswer) -> String {
    let owner = owner(answer);
    match &answer.outcome {
        TeamRulesOfferOutcome::Sent { .. } => format!(
            "Sent as the person's AI tool. Nothing changed yet: only {owner} can accept it, and once accepted it reaches the person's tools with the team's rules."
        ),
        TeamRulesOfferOutcome::Withdrawn { .. } => {
            "Taken back. The team's rules stay as they were.".into()
        }
        TeamRulesOfferOutcome::Refused { code, current_markdown, .. } => match code {
            TeamRulesOfferCode::Stale if current_markdown.is_some() => "Not sent: the team's rules changed since this computer last received them. current_markdown is the text now; redraft the change on it and offer it again.".into(),
            TeamRulesOfferCode::Stale => "Not sent: the team's rules changed since this computer last received them, and the text now could not be read. Try again shortly.".into(),
            TeamRulesOfferCode::NotFound => "Not sent: the team has no rules page of that name that this person can see. Use `everyone` or a project named in the person's team rules.".into(),
            TeamRulesOfferCode::SameText => "Not sent: that is the team's text already. Make the change in the text, then offer it again.".into(),
            TeamRulesOfferCode::LooksLikeKey => "Not sent: a line looks like a password or key. Take it out, then offer it again.".into(),
            TeamRulesOfferCode::Unreadable => "Not sent: the team server cannot read this page's newest version yet. Try again later.".into(),
            TeamRulesOfferCode::TooLarge => "Not sent: the text is larger than one rules page may be. Make it shorter, then offer it again.".into(),
        },
    }
}

impl WenlanMcpServer {
    pub async fn offer_team_rule_change_impl(
        &self,
        params: OfferTeamRuleChangeParams,
    ) -> Result<CallToolResult, McpError> {
        // The member key is on this computer; a web connection has none.
        if self.transport != super::TransportMode::Stdio {
            return Err(McpError::invalid_params(
                "Offering a change to the team's rules is available only through local stdio MCP.",
                None,
            ));
        }
        if params.space.trim().is_empty() || params.markdown.trim().is_empty() {
            return Err(McpError::invalid_params(
                "Name the page (`everyone` or a team project) and send its whole new text.",
                None,
            ));
        }
        let request = TeamRulesOfferRequest {
            team: params.team.filter(|team| !team.trim().is_empty()),
            space: params.space,
            markdown: params.markdown,
        };
        // Always sent as the AI tool, never as the person.
        match self
            .client
            .post_with_header::<_, TeamRulesOfferAnswer>(
                OFFER_PATH,
                &request,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await
        {
            Ok(answer) => {
                let refused = matches!(answer.outcome, TeamRulesOfferOutcome::Refused { .. });
                let message = message(&answer);
                let mut result = query_success(OfferReply {
                    team: answer.team,
                    outcome: answer.outcome,
                    message,
                })?;
                if refused {
                    result.is_error = Some(true);
                }
                Ok(result)
            }
            // The daemon's fixed sentence: which team, where to change the
            // rules instead, or why the team server did not take it. Only
            // fixed sentences come through.
            Err(WenlanError::Api {
                reason: Some(reason),
                ..
            }) => {
                let reason = reason.replace("with --team", "with `team`");
                let said = if reason.contains("nothing was sent") {
                    reason
                } else {
                    format!("Not sent. {reason}")
                };
                Ok(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text(said),
                ]))
            }
            Err(error) => Ok(CallToolResult::error(vec![
                rmcp::model::ContentBlock::text(format!(
                    "Not sent ({error}); nothing changed on the team. The person can see why with: wenlan team rules offer --space NAME FILE"
                )),
            ])),
        }
    }
}
