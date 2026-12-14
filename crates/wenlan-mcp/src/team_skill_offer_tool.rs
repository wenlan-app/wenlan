// SPDX-License-Identifier: Apache-2.0
//! `offer_team_skill_change`: the person's AI tool offers the team's owner
//! a change to a skill the team shares, through this computer's Wenlan and
//! its member key (UX-SKILL-SHARE-4). It is sent as the person's AI tool
//! and changes nothing until the owner accepts it.

use super::{query_success, WenlanMcpServer};
use crate::client::WenlanError;
use crate::plan_answer::AI_TOOL_MARKER;
use rmcp::{model::CallToolResult, ErrorData as McpError};
use serde::Deserialize;
use wenlan_types::team::{
    TeamProjectSkillFile, TeamSkillOfferAnswer, TeamSkillOfferCode, TeamSkillOfferOutcome,
    TeamSkillOfferRequest,
};

/// The daemon route the tool calls.
pub(crate) const OFFER_PATH: &str = "/api/team/skills/offer";

/// One file of the changed skill.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OfferedSkillFile {
    /// The file's path inside the skill's folder, such as `SKILL.md`.
    pub path: String,
    /// The file's whole text.
    pub text: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OfferTeamSkillChangeParams {
    /// The shared skill's name.
    pub name: String,
    /// Every file of the changed skill, SKILL.md included. Leave out to
    /// offer the team's copy as changed in this computer's skills folder.
    #[serde(default)]
    pub files: Option<Vec<OfferedSkillFile>>,
    /// The team's name. Needed only when the person is on more than one
    /// team.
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
    outcome: TeamSkillOfferOutcome,
    message: String,
}

/// The words for an answer, ending with what to do next.
fn message(answer: &TeamSkillOfferAnswer) -> String {
    let owner = match &answer.team {
        Some(team) => format!("{team}'s owner"),
        None => "the team's owner".into(),
    };
    match &answer.outcome {
        TeamSkillOfferOutcome::Sent { .. } => format!(
            "Sent as the person's AI tool. Nothing changed yet: only {owner} can accept it, and once accepted it reaches the person's AI tools with the team's skills."
        ),
        TeamSkillOfferOutcome::Withdrawn { .. } => {
            "Taken back. The team's skill stays as it was.".into()
        }
        TeamSkillOfferOutcome::Refused { code, error, current_files } => match code {
            TeamSkillOfferCode::Stale if current_files.is_some() => "Not sent: the team's copy changed since this computer received it. current_files is the team's copy now; make the change on it and offer it again with files.".into(),
            TeamSkillOfferCode::Stale => "Not sent: the team's copy changed since this computer received it, and the copy now could not be read. Try again shortly.".into(),
            TeamSkillOfferCode::NotFound => "Not sent: the team shares no skill of that name that this person receives. Use the name of a skill the team shares.".into(),
            TeamSkillOfferCode::NoCopy => "Not sent: this computer holds no changed copy of that skill. Change the team's copy in a skills folder, or send its files, then offer it again.".into(),
            TeamSkillOfferCode::CopiesDiffer => "Not sent: the AI tools on this computer hold different changed copies of that skill. Send the files of the copy to offer.".into(),
            // The daemon's fixed sentence for what the copy holds, which
            // ends with the next step.
            _ => error.clone(),
        },
    }
}

impl WenlanMcpServer {
    pub async fn offer_team_skill_change_impl(
        &self,
        params: OfferTeamSkillChangeParams,
    ) -> Result<CallToolResult, McpError> {
        // The member key and the skills folders are on this computer; a web
        // connection has neither.
        if self.transport != super::TransportMode::Stdio {
            return Err(McpError::invalid_params(
                "Offering a change to a team skill is available only through local stdio MCP.",
                None,
            ));
        }
        if params.name.trim().is_empty()
            || params.files.as_ref().is_some_and(|files| files.is_empty())
        {
            return Err(McpError::invalid_params(
                "Name the shared skill, and either send every file of the changed skill or leave files out.",
                None,
            ));
        }
        let request = TeamSkillOfferRequest {
            team: params.team.filter(|team| !team.trim().is_empty()),
            name: params.name,
            files: params.files.map(|files| {
                files
                    .into_iter()
                    .map(|file| TeamProjectSkillFile {
                        path: file.path,
                        text: file.text,
                    })
                    .collect()
            }),
        };
        // Always sent as the AI tool, never as the person.
        match self
            .client
            .post_with_header::<_, TeamSkillOfferAnswer>(
                OFFER_PATH,
                &request,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await
        {
            Ok(answer) => {
                let refused = matches!(answer.outcome, TeamSkillOfferOutcome::Refused { .. });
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
            // skill instead, or why the team server did not take it.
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
                    "Not sent ({error}); nothing changed on the team. The person can see why with: wenlan team skills offer NAME"
                )),
            ])),
        }
    }
}
