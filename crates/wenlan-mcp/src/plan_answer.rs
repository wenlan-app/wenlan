// SPDX-License-Identifier: Apache-2.0
//! Classifies the source of an answer to a waiting rule plan.
//!
//! The person's yes to a waiting rule change counts only from the host's own
//! prompt (MCP elicitation), or from the card's button, whose call the host
//! tags with `openai/action_name`. A plain call from the model is refused.
//! [`plan_answer_source`] is the one place that decides it; both tools that
//! relay a yes (`ask_to_sync_rules` and the card-only `answer_rule_plan`)
//! call it before they reach the daemon.
//!
//! Any caller can write the button's tag, so it proves the button only when
//! the caller is a host that sets it itself. From the web that is ChatGPT
//! alone: the relay forwards `answer_rule_plan` only for a connection
//! recorded as ChatGPT and refuses it for every other client
//! (`relay/src/proxy.ts`, `CARD_BUTTON_TOOL`). A program on this computer
//! running as the same person can still write the tag; that is the stated
//! residual risk.

use rmcp::model::Meta;

/// The tool the host prompt runs in.
pub const ASK_TOOL_NAME: &str = "ask_to_sync_rules";
/// The tool only the card's button calls.
pub const CARD_ANSWER_TOOL_NAME: &str = "answer_rule_plan";

/// The one header `wenlan-mcp` adds to its daemon requests for a relayed
/// answer: it says the request comes from this AI-tool server. It is never
/// the person's marker, and no person key goes with it.
pub(crate) const AI_TOOL_MARKER: (&str, &str) = (
    wenlan_types::requests::CALLER_HEADER,
    wenlan_types::requests::MCP_CALLER_VALUE,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerSource {
    HostPrompt,
    CardButton,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostAnswer {
    Accept,
    Decline,
    Cancel,
}

/// A host decline or cancellation never grants permission, even if metadata
/// is present. A card action must name the tool currently being called.
pub fn plan_answer_source(
    tool_name: &str,
    call_meta: Option<&Meta>,
    host_answer: Option<HostAnswer>,
) -> Result<AnswerSource, &'static str> {
    match host_answer {
        Some(HostAnswer::Accept) => return Ok(AnswerSource::HostPrompt),
        Some(HostAnswer::Decline | HostAnswer::Cancel) => return Err("Left waiting."),
        None => {}
    }
    if call_meta
        .and_then(|meta| meta.0.get("openai/action_name"))
        .and_then(serde_json::Value::as_str)
        == Some(tool_name)
    {
        return Ok(AnswerSource::CardButton);
    }
    Err("Please answer in Wenlan.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_host_accept_or_matching_card_action_accepts() {
        let mut meta = Meta::new();
        assert!(plan_answer_source("answer_rule_plan", None, None).is_err());
        assert!(plan_answer_source("answer_rule_plan", Some(&meta), None).is_err());
        meta.0.insert("openai/action_name".into(), "other".into());
        assert!(plan_answer_source("answer_rule_plan", Some(&meta), None).is_err());
        meta.0
            .insert("openai/action_name".into(), "answer_rule_plan".into());
        assert_eq!(
            plan_answer_source("answer_rule_plan", Some(&meta), None),
            Ok(AnswerSource::CardButton)
        );
        assert_eq!(
            plan_answer_source("answer_rule_plan", None, Some(HostAnswer::Accept)),
            Ok(AnswerSource::HostPrompt)
        );
        for answer in [HostAnswer::Decline, HostAnswer::Cancel] {
            assert!(plan_answer_source("answer_rule_plan", Some(&meta), Some(answer)).is_err());
        }
    }
}
