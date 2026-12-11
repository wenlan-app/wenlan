// SPDX-License-Identifier: Apache-2.0
//! `offer_team_skill_change` against a mock daemon (UX-SKILL-SHARE-4).

use super::*;
use crate::client::WenlanClient;
use crate::plan_answer::AI_TOOL_MARKER;
use team_skill_offer_tool::OfferedSkillFile;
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

const SKILL_MD: &str = "---\nname: ship\ndescription: Release steps.\n---\nTag, then ship.\n";

fn params(files: bool, team: Option<&str>) -> OfferTeamSkillChangeParams {
    OfferTeamSkillChangeParams {
        name: "ship".into(),
        files: files.then(|| {
            vec![OfferedSkillFile {
                path: "SKILL.md".into(),
                text: SKILL_MD.into(),
            }]
        }),
        team: team.map(str::to_string),
    }
}

async fn daemon_answers(answer: serde_json::Value, body: serde_json::Value) -> MockServer {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/team/skills/offer"))
        .and(header(AI_TOOL_MARKER.0, AI_TOOL_MARKER.1))
        .and(body_json(body))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .expect(1)
        .mount(&mock)
        .await;
    mock
}

/// UX-SKILL-SHARE-4: the tool sends the skill's name (and files, when it
/// has them) as the person's AI tool, and says only the owner can accept.
#[tokio::test]
async fn ux_skill_share_4_offer_goes_as_the_ai_tool_and_the_owner_decides() {
    let sent = serde_json::json!({"team": "Acme", "url": "http://team.test:7879",
        "by_ai_tool": true, "outcome": "sent", "id": "offer-1", "name": "ship",
        "space": "everyone"});
    let mock = daemon_answers(
        sent.clone(),
        serde_json::json!({"team": "Acme", "name": "ship",
            "files": [{"path": "SKILL.md", "text": SKILL_MD}]}),
    )
    .await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .offer_team_skill_change_impl(params(true, Some("Acme")))
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true), "{}", text_of(&result));
    let reply = result.structured_content.clone().expect("a reply");
    assert_eq!(reply["outcome"], "sent");
    assert_eq!(reply["id"], "offer-1");
    let said = reply["message"].as_str().unwrap();
    assert!(said.starts_with("Sent as the person's AI tool."), "{said}");
    assert!(said.contains("only Acme's owner can accept it"), "{said}");
    // The team server's address stays on this computer.
    assert!(reply.get("url").is_none(), "{reply}");
    assert!(!text_of(&result).contains("team.test"));

    // Only the name: the daemon finds the changed copy on this computer.
    let mock = daemon_answers(sent, serde_json::json!({"name": "ship"})).await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .offer_team_skill_change_impl(params(false, None))
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true), "{}", text_of(&result));
}

/// UX-SKILL-SHARE-4: an out-of-date offer comes back with the team's copy
/// now; a screened copy comes back with the daemon's fixed sentence.
#[tokio::test]
async fn ux_skill_share_4_refusals_carry_the_next_step() {
    let mock = daemon_answers(
        serde_json::json!({"url": "http://team.test:7879", "by_ai_tool": true,
            "outcome": "refused", "code": "stale", "error": "changed",
            "current_files": [{"path": "SKILL.md", "text": "Now"}]}),
        serde_json::json!({"name": "ship"}),
    )
    .await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .offer_team_skill_change_impl(params(false, None))
        .await
        .unwrap();
    assert_eq!(result.is_error, Some(true));
    let reply = result.structured_content.clone().expect("a reply");
    assert_eq!(reply["code"], "stale");
    assert_eq!(reply["current_files"][0]["text"], "Now");
    assert!(reply["message"]
        .as_str()
        .unwrap()
        .contains("make the change on it and offer it again"));

    let sentence = "Your copy of \"ship\" has a line that looks like a password or key, so nothing was sent. Take that line out, then offer it again.";
    let mock = daemon_answers(
        serde_json::json!({"url": "http://team.test:7879", "by_ai_tool": true,
            "outcome": "refused", "code": "looks_like_key", "error": sentence}),
        serde_json::json!({"name": "ship"}),
    )
    .await;
    let result = server(mock.uri(), TransportMode::Stdio)
        .offer_team_skill_change_impl(params(false, None))
        .await
        .unwrap();
    assert_eq!(result.is_error, Some(true));
    let reply = result.structured_content.clone().expect("a reply");
    assert_eq!(reply["message"], sentence);
}

/// The daemon's own refusal (the team's own host, an old team server) is
/// passed on with nothing sent; a web connection has no member key.
#[tokio::test]
async fn skill_offer_relays_the_daemons_next_step_and_stays_local() {
    use wenlan_types::team::team_choice;
    for reason in [
        team_choice::SKILL_OFFER_ON_THE_HOST,
        team_choice::SKILL_TEAM_SERVER_TOO_OLD,
        team_choice::MEMBER_KEY_REVOKED,
    ] {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/team/skills/offer"))
            .respond_with(
                ResponseTemplate::new(422).set_body_json(serde_json::json!({ "error": reason })),
            )
            .mount(&mock)
            .await;
        let result = server(mock.uri(), TransportMode::Stdio)
            .offer_team_skill_change_impl(params(false, None))
            .await
            .unwrap();
        assert_eq!(result.is_error, Some(true));
        let said = text_of(&result);
        assert!(said.ends_with(reason), "{said}");
        assert!(!said.contains("HTTP"), "{said}");
    }

    let mock = MockServer::start().await;
    let refused = server(mock.uri(), TransportMode::Http)
        .offer_team_skill_change_impl(params(false, None))
        .await
        .unwrap_err();
    assert!(refused.message.contains("local stdio"), "{refused:?}");
    assert!(server(mock.uri(), TransportMode::Stdio)
        .offer_team_skill_change_impl(OfferTeamSkillChangeParams {
            name: "ship".into(),
            files: Some(Vec::new()),
            team: None,
        })
        .await
        .is_err());
    assert!(mock.received_requests().await.unwrap().is_empty());
}
