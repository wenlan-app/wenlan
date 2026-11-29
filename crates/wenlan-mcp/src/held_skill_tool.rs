// SPDX-License-Identifier: Apache-2.0
//! `read_skill`: an AI tool lists the skills the person holds and reads the
//! one a task needs. Read-only. Over the web it is the owner's alone, like
//! `read_personal_rules`.

use super::{query_success, WenlanMcpServer};
use crate::client::WenlanError;
use rmcp::{model::CallToolResult, ErrorData as McpError};
use serde::Deserialize;
use wenlan_types::held_skills::{HeldSkillRead, HeldSkillReadRequest, HeldSkillsList};

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadSkillParams {
    /// The skill's name, exactly as the list shows it. Leave out to list
    /// every skill the person holds.
    #[serde(default)]
    pub name: Option<String>,
    /// One file in that skill, by the path the list shows (for example
    /// `reference.md`). Leave out to read the skill's SKILL.md.
    #[serde(default)]
    pub file: Option<String>,
}

/// What the AI tool is told when the daemon refuses. Daemon text is never
/// relayed: only these fixed sentences, chosen by the daemon's reason code.
fn refusal_text(error: WenlanError) -> &'static str {
    let code = match &error {
        WenlanError::Api {
            reason: Some(reason),
            ..
        } => reason
            .split_once(':')
            .map_or(reason.as_str(), |(code, _)| code),
        _ => "",
    };
    match code {
        "held_skill_unknown" => "No such skill. Call read_skill with no name to list the skills.",
        "held_skill_file_unknown" => {
            "No such file in that skill. Call read_skill with the skill's name to see its files."
        }
        "held_skill_file_unreadable" => {
            "That file is not returned: only text files of at most 64 KiB that cannot run are read."
        }
        _ => "Wenlan could not read the held skills. No skill text was returned.",
    }
}

impl WenlanMcpServer {
    pub async fn read_skill_impl(
        &self,
        params: ReadSkillParams,
    ) -> Result<CallToolResult, McpError> {
        // The person's skills belong to no Space: over the web only the
        // owner's whole-library connection reads them.
        if self.transport != super::TransportMode::Stdio && !self.owner_web_reads_personal_rules() {
            return Err(McpError::invalid_params(
                "Skills are available only through local stdio MCP.",
                None,
            ));
        }
        let Some(name) = params.name else {
            if params.file.is_some() {
                return Err(McpError::invalid_params(
                    "Name the skill to read one of its files.",
                    None,
                ));
            }
            return match self
                .client
                .get::<HeldSkillsList>("/api/rules/personal/skills")
                .await
            {
                Ok(list) => query_success(list),
                Err(error) => Ok(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text(refusal_text(error)),
                ])),
            };
        };
        let request = HeldSkillReadRequest {
            name,
            file: params.file,
        };
        match self
            .client
            .post::<_, HeldSkillRead>("/api/rules/personal/skills/read", &request)
            .await
        {
            Ok(read) => query_success(read),
            Err(error) => Ok(CallToolResult::error(vec![
                rmcp::model::ContentBlock::text(refusal_text(error)),
            ])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_never_relays_daemon_text() {
        let leaked = WenlanError::Api {
            status: 422,
            reason: Some("held_skill_unknown: sk-live-SECRET".into()),
        };
        assert_eq!(
            refusal_text(leaked),
            "No such skill. Call read_skill with no name to list the skills."
        );
        let other = WenlanError::Api {
            status: 500,
            reason: Some("SKILL.md body text".into()),
        };
        assert!(!refusal_text(other).contains("body"));
    }
}
