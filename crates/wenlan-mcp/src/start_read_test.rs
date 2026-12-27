use super::*;
use crate::client::WenlanClient;
use crate::tools::{PersonalRuleLayerParam, ReadPersonalRulesParams};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn server(mock: &MockServer) -> WenlanMcpServer {
    WenlanMcpServer::new(
        WenlanClient::new(mock.uri()),
        TransportMode::Stdio,
        "cursor".into(),
        None,
    )
}

fn skill(name: &str, description: &str) -> serde_json::Value {
    serde_json::json!({"name": name, "description": description,
        "store": "personal", "scope": {"kind": "every"}, "files": []})
}

async fn answer(mock: &MockServer, verb: &str, at: &str, body: serde_json::Value) {
    Mock::given(method(verb))
        .and(path(at))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(mock)
        .await;
}

/// A daemon that knows the rules and nothing else yet.
async fn daemon() -> MockServer {
    let mock = MockServer::start().await;
    let shown = serde_json::json!({"layer": {"kind": "shared"},
        "text": "Keep answers short.", "origins": [null], "affected_tools": []});
    answer(&mock, "POST", "/api/rules/personal/show", shown).await;
    mock
}

async fn read(mock: &MockServer) -> SharedRulesRead {
    let result = server(mock)
        .read_personal_rules_impl(ReadPersonalRulesParams {
            layer: PersonalRuleLayerParam::Shared,
        })
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
    serde_json::from_value(result.structured_content.unwrap()).unwrap()
}

#[tokio::test]
async fn ux_hand_14_one_read_brings_rules_skills_and_current_work() {
    let mock = daemon().await;
    answer(
        &mock,
        "GET",
        "/api/rules/personal/overview",
        serde_json::json!({"shared": "", "tools": [], "read_when_needed": [
            {"name": "pr-proof", "when": "Before a pull request", "only": ["codexcli"],
             "path": "/secret/pr-proof.md", "body": "Show the evidence."}]}),
    )
    .await;
    answer(
        &mock,
        "GET",
        HELD_SKILLS_PATH,
        serde_json::json!({"skills": [skill("deliver", "Finish what was asked.")]}),
    )
    .await;
    let item = serde_json::json!({"id": "brief_item_1", "text": "Ship the sidebar.",
        "details": "The long story.", "state": "active", "added_at": 1,
        "gate": "the review", "version": 1});
    answer(
        &mock,
        "POST",
        "/api/brief",
        serde_json::json!({"state": "ready", "space": "work", "brief": {
            "space_id": "s1", "space": "work", "version": 1, "last_session_summary": "Drew the sidebar.",
            "active": [item], "backlog": []}}),
    )
    .await;

    let got = read(&mock).await;
    assert_eq!(got.rules.text, "Keep answers short.");
    assert_eq!(
        got.other_rules,
        ["pr-proof: Before a pull request (only for codexcli)"]
    );
    assert_eq!(got.skills, ["deliver: Finish what was asked."]);
    let work = got.current_work.as_ref().unwrap();
    assert_eq!(work.space.as_deref(), Some("work"));
    assert_eq!(work.last_session, "Drew the sidebar.");
    assert_eq!(work.open, ["Ship the sidebar. [gate: the review]"]);
    // Whole texts and places on disk stay one named read away.
    let sent = serde_json::to_string(&got).unwrap();
    for left_out in ["Show the evidence.", "The long story.", "/secret/"] {
        assert!(!sent.contains(left_out), "{sent}");
    }
}

#[tokio::test]
async fn ux_hand_14_the_rules_come_even_when_nothing_else_does() {
    let got = read(&daemon().await).await;
    assert_eq!(got.rules.text, "Keep answers short.");
    assert!(got.other_rules.is_empty() && got.skills.is_empty());
    assert!(got.current_work.is_none());
}

/// Two hundred skills with long descriptions: every name still comes, and the
/// list stays small enough for an AI tool to show whole.
#[test]
fn ux_hand_14_every_skill_is_named_within_the_budget() {
    let skills: Vec<_> = (0..200)
        .map(|n| skill(&format!("skill-{n}"), &"what it is for ".repeat(40)))
        .collect();
    let list: HeldSkillsList =
        serde_json::from_value(serde_json::json!({"skills": skills})).unwrap();
    let lines = skill_lines(&list);
    assert_eq!(lines.len(), 200);
    let weight: usize = lines.iter().map(|line| estimate_tokens(line)).sum();
    assert!(weight <= SKILLS_BUDGET_TOKENS, "{weight}");
}
