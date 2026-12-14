// SPDX-License-Identifier: Apache-2.0
//! `offer_team_rule_change` against a mock daemon (UX-RULE-SHARE-5).

use super::*;
use crate::client::WenlanClient;
use crate::plan_answer::AI_TOOL_MARKER;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn server(uri: String, transport: TransportMode) -> WenlanMcpServer {
    WenlanMcpServer::new(WenlanClient::new(uri), transport, "agent".into(), None)
}

fn text_of(result: &CallToolResult) -> String {
    let mut out: Vec<String> = result
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.clone()),
            _ => None,
        })
        .collect();
    if let Some(structured) = &result.structured_content {
        out.push(structured.to_string());
    }
    out.join("\n")
}

fn params(team: Option<&str>) -> OfferTeamRuleChangeParams {
    OfferTeamRuleChangeParams {
        space: "everyone".into(),
        markdown: "- Write the test first.\n- Keep it short.\n".into(),
        team: team.map(str::to_string),
    }
}

async fn daemon_answers(answer: serde_json::Value, team: Option<&str>) -> MockServer {
    let mock = MockServer::start().await;
    let mut body = serde_json::json!({
        "space": "everyone",
        "markdown": "- Write the test first.\n- Keep it short.\n",
    });
    if let Some(team) = team {
        body["team"] = team.into();
    }
    Mock::given(method("POST"))
        .and(path("/api/team/rules/offer"))
        .and(header(AI_TOOL_MARKER.0, AI_TOOL_MARKER.1))
        .and(body_json(body))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .expect(1)
        .mount(&mock)
        .await;
    mock
}

/// UX-RULE-SHARE-5: the tool sends the page's whole text as the person's AI
/// tool, and says only the owner can accept it.
#[tokio::test]
async fn ux_rule_share_5_offer_goes_as_the_ai_tool_and_the_owner_decides() {
    let mock = daemon_answers(
        serde_json::json!({"team": "Acme", "url": "http://team.test:7879", "by_ai_tool": true,
            "outcome": "sent", "id": "offer-1", "space": "everyone"}),
        Some("Acme"),
    )
    .await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .offer_team_rule_change_impl(params(Some("Acme")))
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true), "{}", text_of(&result));
    let reply = result.structured_content.clone().expect("a reply");
    assert_eq!(reply["outcome"], "sent");
    assert_eq!(reply["id"], "offer-1");
    let said = reply["message"].as_str().unwrap();
    assert!(said.starts_with("Sent as the person's AI tool."), "{said}");
    assert!(said.contains("only Acme's owner can accept it"), "{said}");
    assert_eq!(reply["team"], "Acme");
    // The team server's address stays on this computer.
    assert!(reply.get("url").is_none(), "{reply}");
    assert!(
        !text_of(&result).contains("team.test"),
        "{}",
        text_of(&result)
    );
}

/// UX-RULE-SHARE-5: an out-of-date offer comes back with the current text
/// and says to redraft on it.
#[tokio::test]
async fn ux_rule_share_5_a_stale_offer_carries_the_current_text() {
    let mock = daemon_answers(
        serde_json::json!({"team": "Acme", "url": "http://team.test:7879", "by_ai_tool": true,
            "outcome": "refused", "code": "stale", "error": "changed",
            "current_markdown": "- The owner's own change.\n"}),
        None,
    )
    .await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .offer_team_rule_change_impl(params(None))
        .await
        .unwrap();
    assert_eq!(result.is_error, Some(true));
    let reply = result.structured_content.clone().expect("a reply");
    assert_eq!(reply["code"], "stale");
    assert_eq!(reply["current_markdown"], "- The owner's own change.\n");
    assert!(
        reply["message"]
            .as_str()
            .unwrap()
            .contains("redraft the change on it and offer it again"),
        "{reply}"
    );
}

/// The daemon's own refusal (several teams, the team's own host) is passed
/// on with nothing sent; a web connection has no member key.
#[tokio::test]
async fn offer_relays_the_daemons_next_step_and_stays_local() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/team/rules/offer"))
        .respond_with(ResponseTemplate::new(422).set_body_json(serde_json::json!({
            "error": "This computer is on more than one team. Name one with --team."
        })))
        .mount(&mock)
        .await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .offer_team_rule_change_impl(params(None))
        .await
        .unwrap();
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        text_of(&result),
        "Not sent. This computer is on more than one team. Name one with `team`."
    );

    let refused = server(mock.uri(), TransportMode::Http)
        .offer_team_rule_change_impl(params(None))
        .await
        .unwrap_err();
    assert!(refused.message.contains("local stdio"), "{refused:?}");
    assert_eq!(mock.received_requests().await.unwrap().len(), 1);
}

/// The team server's refusals the daemon cannot fix reach the AI tool as
/// one fixed sentence with the next step, never as an HTTP code.
#[tokio::test]
async fn offer_relays_why_the_team_server_did_not_take_it() {
    use wenlan_types::team::team_choice;
    for reason in [
        team_choice::MEMBER_KEY_REVOKED,
        team_choice::TEAM_SERVER_UNREACHABLE,
        team_choice::TEAM_SERVER_TOO_OLD,
    ] {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/team/rules/offer"))
            .respond_with(
                ResponseTemplate::new(422).set_body_json(serde_json::json!({ "error": reason })),
            )
            .mount(&mock)
            .await;
        let result = server(mock.uri(), TransportMode::Stdio)
            .offer_team_rule_change_impl(params(None))
            .await
            .unwrap();
        assert_eq!(result.is_error, Some(true));
        let text = format!("{:?}", result.content);
        assert!(!text.contains("rules received"), "{text}");
        assert_eq!(text_of(&result), reason);
        assert!(!reason.contains("HTTP"));
    }
}

/// UX-RULE-SHARE-8: the offer tool says a locked rule can be offered a
/// change too, decided by the owner or an admin; no tool locks or unlocks
/// a rule.
#[test]
fn ux_rule_share_8_the_offer_tool_names_locked_rules_and_no_tool_locks() {
    let tools = WenlanMcpServer::tool_router().list_all();
    let offer = tools
        .iter()
        .find(|tool| tool.name == "offer_team_rule_change")
        .expect("offer tool");
    let description = offer.description.as_deref().unwrap_or_default();
    assert!(
        description.contains(
            "changes nothing until the owner or an admin accepts; that holds for a locked rule too."
        ),
        "{description}"
    );
    for tool in &tools {
        assert!(
            !tool.name.contains("lock"),
            "no AI tool locks or unlocks a team rule: {}",
            tool.name
        );
    }
}
