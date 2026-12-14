// SPDX-License-Identifier: Apache-2.0
//! Person-only controls for memories read from AI tools.
use super::{TransportMode, WenlanMcpServer};
use crate::plan_answer::{plan_answer_source, HostAnswer, AI_TOOL_MARKER};
use rmcp::model::{
    CallToolResult, ContentBlock, ElicitRequestParams, ElicitationAction, ElicitationSchema,
};
use rmcp::service::RoleServer;
use rmcp::{ErrorData as McpError, Peer};
use serde::Deserialize;
use std::time::Duration;
use wenlan_types::ai_memory_import::{
    AiMemoryImportStatus, AiMemoryImportUndo, AiMemoryToolRequest, AiMemoryToolUndo,
};
use wenlan_types::personal_rules::AiToolAnswerSource;
use wenlan_types::requests::{HeldMemoryAnswer, HeldMemoryChoice, ListMemoriesRequest};
use wenlan_types::responses::{ConfirmResponse, ListMemoriesResponse, RestoreMemoryResponse};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AiMemoryParams {
    /// Status, stop, or take_back. Only the person can approve a change.
    pub action: String,
    /// For take_back, the tool: codex or claude-code.
    pub tool: Option<String>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecideHeldMemoryParams {}

fn result(s: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(s.into())])
}
fn tool_name(tool: &str) -> &str {
    match tool {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        other => other,
    }
}
pub(super) fn status_text(status: &AiMemoryImportStatus, can_prompt: bool) -> String {
    let state = if status.off {
        "off"
    } else if status.import.is_some() {
        "on"
    } else {
        "on by default (no decision yet)"
    };
    let mut lines = vec![format!(
        "What your AI tools remember: {state} · {} on hold.",
        status.held
    )];
    if !status.off && !status.ready {
        lines.push("Waiting until an AI is set up in Wenlan.".into());
    }
    let import = status.import.as_ref();
    let brought_in = import
        .map(|summary| summary.brought_in.as_slice())
        .unwrap_or_default();
    let stopped = import
        .map(|summary| summary.stopped.as_slice())
        .unwrap_or_default();
    let tools: std::collections::BTreeSet<_> = status
        .found
        .iter()
        .chain(brought_in)
        .map(|count| &count.tool)
        .chain(stopped.iter())
        .collect();
    for tool in tools {
        let count = brought_in
            .iter()
            .find(|item| item.tool == *tool)
            .map_or(0, |item| item.memories);
        let following = if stopped.contains(tool) {
            " · not followed"
        } else {
            ""
        };
        lines.push(format!(
            "{}: {count} brought in{following}.",
            tool_name(tool)
        ));
    }
    if status.held > 0 {
        lines.push(
            if can_prompt {
                "To decide what is on hold, run `wenlan memories decide`, or ask to decide it here."
            } else {
                "To decide what is on hold, run `wenlan memories decide` in your own terminal."
            }
            .into(),
        );
    }
    if !status.off {
        let instruction = if can_prompt {
            "To turn it off or take memories back, say so here."
        } else {
            "To turn it off, run `wenlan sources ai-memory stop`. To take one tool's memories back, run `wenlan sources ai-memory undo <tool>`."
        };
        lines.push(instruction.into());
    }
    lines.join("\n")
}
fn held_schema(tool: Option<&str>, has_newer: bool) -> ElicitationSchema {
    use rmcp::model::{EnumSchema, PrimitiveSchemaDefinition};
    let mut values = Vec::new();
    let mut titles = Vec::new();
    if has_newer {
        values.push("newer".to_string());
        titles.push(format!("{}'s newer note", tool.unwrap_or("The AI tool")));
    }
    values.extend(["keep".into(), "neither".into(), "later".into()]);
    titles.extend(["What Wenlan has".into(), "Forget it".into(), "Later".into()]);
    let choice = EnumSchema::builder(values)
        .enum_titles(titles)
        .expect("matching choices")
        .title("Which is true?")
        .build();
    let mut schema = ElicitationSchema::new(std::collections::BTreeMap::from([(
        "choice".into(),
        PrimitiveSchemaDefinition::Enum(choice),
    )]));
    schema.required = Some(vec!["choice".into()]);
    schema
}
fn trusted(server: &WenlanMcpServer) -> bool {
    server.transport == TransportMode::Stdio
        && !crate::lock_state::is_locked()
        && !crate::serve::is_connector_profile(server.tool_profile)
        && server.agent_identity.team_member().is_none()
}
impl WenlanMcpServer {
    pub(super) async fn ai_memory_impl(
        &self,
        peer: &Peer<RoleServer>,
        params: AiMemoryParams,
    ) -> Result<CallToolResult, McpError> {
        let command = match (params.action.as_str(), params.tool.as_deref()) {
            ("stop", _) => "wenlan sources ai-memory stop".to_owned(),
            ("take_back", tool) => format!(
                "wenlan sources ai-memory undo {}",
                tool.filter(|t| matches!(*t, "codex" | "claude-code"))
                    .unwrap_or("<tool>")
            ),
            _ => "wenlan sources ai-memory".to_owned(),
        };
        if !trusted(self) {
            return Ok(result(format!("Use `{command}` on this computer.")));
        }
        if params.action != "status" && !self.host_prompt_reaches_the_person(peer) {
            return Ok(result(format!(
                "Only you can answer. Run `{command}` on this computer."
            )));
        }
        let status: AiMemoryImportStatus =
            match self.client.get("/api/import/ai-memory").await {
                Ok(status) => status,
                Err(_) => return Ok(result(
                    "Could not check what your AI tools remember. Try `wenlan sources ai-memory`.",
                )),
            };
        let tool = match (params.action.as_str(), params.tool.as_deref()) {
            ("status", None) => {
                return Ok(result(status_text(
                    &status,
                    self.host_prompt_reaches_the_person(peer),
                )))
            }
            ("stop", None) => None,
            ("take_back", Some(tool @ ("codex" | "claude-code"))) => Some(tool),
            _ => {
                return Ok(result(
                    "Choose status, stop, or take_back. Only take_back takes a tool name.",
                ))
            }
        };
        let question = match tool {
            Some(tool) => {
                let count = status.import.as_ref().and_then(|summary| {
                    summary.brought_in.iter().find(|row| row.tool == tool)
                }).map_or(0, |row| row.memories);
                let count_message = if count == 1 {
                    "There is currently 1 memory to take back.".to_owned()
                } else {
                    format!("There are currently {count} memories to take back.")
                };
                format!("Take back everything brought in from {}? {count_message} Wenlan also stops reading its notes. Memories you edited stay.", tool_name(tool))
            }
            None => "Turn off what your AI tools remember? Wenlan takes back what it brought in and you did not edit.".into(),
        };
        let answer = super::rule_answer_tool::ask_host(peer, &question).await;
        if plan_answer_source("ai_memory", None, answer).is_err() {
            return Ok(result("Nothing changed."));
        }
        let (header, marker) = AI_TOOL_MARKER;
        let message = if let Some(tool) = tool {
            let body = AiMemoryToolRequest {
                tool: tool.to_owned(),
            };
            match self
                .client
                .post_with_header::<_, AiMemoryToolUndo>(
                    "/api/import/ai-memory/undo-tool?source=host_prompt",
                    &body,
                    header,
                    marker,
                )
                .await
            {
                Ok(undo) => format!(
                    "Took back {} {} from {} and stopped reading its notes.",
                    undo.taken_back,
                    if undo.taken_back == 1 {
                        "memory"
                    } else {
                        "memories"
                    },
                    tool_name(tool)
                ),
                Err(_) => {
                    "Could not take the memories back. Run `wenlan sources ai-memory` to check."
                        .into()
                }
            }
        } else {
            match self
                .client
                .post_with_header::<_, AiMemoryImportUndo>(
                    "/api/import/ai-memory/undo?source=host_prompt",
                    &(),
                    header,
                    marker,
                )
                .await
            {
                Ok(_) => {
                    "Turned off. Wenlan took back what it brought in and you did not edit.".into()
                }
                Err(_) => "Could not turn it off. Run `wenlan sources ai-memory` to check.".into(),
            }
        };
        Ok(result(message))
    }

    pub(super) async fn decide_held_memory_impl(
        &self,
        peer: &Peer<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        if !trusted(self) || !self.host_prompt_reaches_the_person(peer) {
            return Ok(result(
                "Only you can decide. Run `wenlan memories decide` on this computer.",
            ));
        }
        let request = ListMemoriesRequest {
            memory_type: None,
            space: super::effective_space(&None),
            limit: i64::MAX as usize,
            confirmed: None,
            held: true,
        };
        let list: ListMemoriesResponse = match self
            .client
            .post_with_header(
                "/api/memory/list",
                &request,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await
        {
            Ok(list) => list,
            Err(_) => {
                return Ok(result(
                    "Could not check held memories. Run `wenlan memories decide`.",
                ))
            }
        };
        let mut total = list.memories.len();
        let mut decided = 0;
        let mut skipped = false;
        let mut refused: Vec<String> = Vec::new();
        for mut memory in list.memories {
            // The list contains one representative chunk. A decision must
            // show the whole text that the update would replace.
            if memory.chunk_count > 1 {
                let path = format!(
                    "/api/memory/{}/detail",
                    super::url_encode_simple(&memory.source_id)
                );
                let detail = self
                    .client
                    .get::<wenlan_types::responses::MemoryDetailResponse>(&path)
                    .await;
                let Some(full) = detail.ok().and_then(|reply| reply.memory) else {
                    skipped = true;
                    continue;
                };
                memory.content = full.content;
                memory.on_hold = full.on_hold;
            }
            let Some(reason) = memory.on_hold.as_deref() else {
                total -= 1;
                continue;
            };
            let (tool, newer) = wenlan_types::memory::tool_disagreement(reason)
                .map(|(tool, newer)| (Some(tool), newer))
                .unwrap_or((None, None));
            if memory.content.is_empty() {
                skipped = true;
                continue;
            }
            let opening = tool
                .map(|tool| format!("{tool} remembers it differently."))
                .unwrap_or_else(|| "A memory is on hold.".into());
            let display = |text: &str| {
                match wenlan_types::memory::shortened(text) {
                Some((preview, omitted)) => format!(
                    "{}\n… {omitted} more characters not shown. To read it all, run `wenlan memories decide` or open the memory in Wenlan.",
                    preview.trim_end()
                ),
                None => text.to_string(),
            }
            };
            let mut question = format!("{opening}\nWenlan has: {}", display(&memory.content));
            if let Some(newer) = newer {
                question.push_str(&format!(
                    "\n{} now says: {}",
                    tool.unwrap_or("The AI tool"),
                    display(newer)
                ));
            } else {
                let tool = tool.unwrap_or("The AI tool");
                if reason.contains("remembers it differently: ") {
                    question.push_str(&format!(
                        "\n{tool}'s newer note is too long to offer here; open {tool} to read it."
                    ));
                } else {
                    question.push_str(&format!(
                        "\n{tool} has a different note; open {tool} to read it."
                    ));
                }
            }
            question
                .push_str("\nUntil you choose, no AI tool gets either. Only you can answer this.");
            let response = peer
                .create_elicitation_with_timeout(
                    ElicitRequestParams::FormElicitationParams {
                        meta: None,
                        message: question,
                        requested_schema: held_schema(tool, newer.is_some()),
                    },
                    Some(Duration::from_secs(300)),
                )
                .await;
            let Ok(response) = response else {
                return Ok(result(
                    "Only you can answer. Run `wenlan memories decide` to continue.",
                ));
            };
            let host = match response.action {
                ElicitationAction::Accept => HostAnswer::Accept,
                ElicitationAction::Decline => HostAnswer::Decline,
                _ => HostAnswer::Cancel,
            };
            let source = plan_answer_source("decide_held_memory", None, Some(host));
            let choice = response
                .content
                .as_ref()
                .and_then(|v| v.get("choice"))
                .and_then(|v| v.as_str());
            let (Ok(_), Some(choice)) = (source, choice) else {
                if decided == 0 {
                    return Ok(result(if refused.is_empty() {
                        "Nothing changed.".into()
                    } else {
                        format!("{}\nNothing changed.", refused.join("\n"))
                    }));
                }
                break;
            };
            let choice = match choice {
                "newer" if newer.is_some() => HeldMemoryChoice::Newer,
                "keep" => HeldMemoryChoice::Keep,
                "neither" => HeldMemoryChoice::Neither,
                _ => continue,
            };
            let answer = HeldMemoryAnswer {
                source: AiToolAnswerSource::HostPrompt,
                choice,
                shown_content: memory.content.clone(),
                shown_reason: reason.to_owned(),
            };
            let path = format!(
                "/api/memory/confirm/{}",
                super::url_encode_simple(&memory.source_id)
            );
            let reply: Result<ConfirmResponse, _> = self
                .client
                .post_with_header(&path, &answer, AI_TOOL_MARKER.0, AI_TOOL_MARKER.1)
                .await;
            match reply {
                Ok(r) if r.updated => {}
                // The daemon's own reason is shown, and the memory waits.
                Err(crate::client::WenlanError::Api {
                    reason: Some(reason),
                    ..
                }) => {
                    if !refused.contains(&reason) {
                        refused.push(reason);
                    }
                    continue;
                }
                _ => return Ok(result("A memory changed or could not be saved. Run `wenlan memories decide` to see it again.")),
            }
            if choice == HeldMemoryChoice::Neither {
                let answer = super::rule_answer_tool::ask_host(
                    peer,
                    "Forgot it. Undo? It comes back on hold.",
                )
                .await;
                if plan_answer_source("decide_held_memory", None, answer).is_ok() {
                    let path = format!(
                        "/api/memory/restore/{}",
                        super::url_encode_simple(&memory.source_id)
                    );
                    let restored: Result<RestoreMemoryResponse, _> = self
                        .client
                        .post_with_header(&path, &(), AI_TOOL_MARKER.0, AI_TOOL_MARKER.1)
                        .await;
                    if !matches!(restored, Ok(r) if r.restored) {
                        return Ok(result("Could not bring the memory back. Run `wenlan memories decide` to check it."));
                    }
                    continue;
                }
            }
            decided += 1;
        }
        Ok(result(if total == 0 {
            "No tool disagreement is waiting for your decision.".into()
        } else {
            let left = total - decided;
            let mut summary = if left == 0 {
                format!("Decided {decided}.")
            } else {
                format!("Decided {decided}. {left} left for later.")
            };
            if skipped {
                summary.push_str(" Run `wenlan memories decide` to see the rest.");
            }
            for reason in refused {
                summary.push('\n');
                summary.push_str(&reason);
            }
            summary
        }))
    }
}
