// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::client::{AgentIdentity, WenlanClient};
use crate::tools::ToolProfile;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn server(mock: &MockServer, transport: TransportMode, profile: ToolProfile) -> WenlanMcpServer {
    WenlanMcpServer::new(
        WenlanClient::new(mock.uri()),
        transport,
        "cursor".into(),
        None,
    )
    .with_tool_profile(profile)
}

fn fact(fact: &str, said: &str) -> AboutYouFactParam {
    AboutYouFactParam {
        fact: fact.into(),
        said: said.into(),
        replaces: None,
        until: None,
        said_again: false,
    }
}

#[tokio::test]
async fn ux_you_2_a_fact_said_in_a_chat_is_added_with_the_persons_words() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/about-you/change"))
        .and(body_json(serde_json::json!({
            "add": [{"fact": "Lives in Lisbon", "said": "we moved to Lisbon",
                     "replaces": "Lives in Porto", "said_again": false}],
            "remove": []})))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "page": {"text": "# About you\n\n- Lives in Lisbon\n",
                     "lines": ["Lives in Lisbon"], "version": "v2"},
            "change": null,
            "told": "Your About you page now says Lisbon."})))
        .expect(1)
        .mount(&mock)
        .await;
    let mut moved = fact("Lives in Lisbon", "we moved to Lisbon");
    moved.replaces = Some("Lives in Porto".into());
    let result = server(&mock, TransportMode::Stdio, ToolProfile::Standard)
        .about_you_impl(AboutYouParams {
            add: vec![moved],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
    assert_eq!(
        result.structured_content.unwrap()["told"],
        "Your About you page now says Lisbon."
    );
}

/// The whole-library web app sends the fact alone, even when it still passes
/// the words.
#[tokio::test]
async fn ux_cloud_8_a_web_app_adds_a_fact_without_the_persons_words() {
    let _env = crate::lock_state::ENV_LOCK.lock().await;
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/about-you/change"))
        .and(body_json(serde_json::json!({
            "add": [{"fact": "Lives in Lisbon", "said": "", "said_again": false}],
            "remove": [], "without_words": true})))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "page": {"text": "", "lines": [], "version": "v2"}, "change": null, "told": "Added."})))
        .expect(1)
        .mount(&mock)
        .await;
    let result = server(&mock, TransportMode::Http, ToolProfile::WebWrite)
        .about_you_impl(AboutYouParams {
            add: vec![fact("Lives in Lisbon", "we moved to Lisbon")],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
}

#[tokio::test]
async fn ux_you_3_a_refused_change_reaches_the_ai_tool_with_its_reason() {
    use wenlan_types::about_you::refusal;
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/about-you/change"))
        .respond_with(
            ResponseTemplate::new(422)
                .set_body_json(serde_json::json!({ "error": refusal::TAKEN_OFF })),
        )
        .mount(&mock)
        .await;
    let result = server(&mock, TransportMode::Stdio, ToolProfile::Standard)
        .about_you_impl(AboutYouParams {
            add: vec![fact("Lives in Porto", "I live in Porto")],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(result.is_error, Some(true));
    let text = serde_json::to_string(&result.content).unwrap();
    assert!(text.contains(refusal::TAKEN_OFF), "{text}");
}

/// A teammate, a query-only web app and any other remote caller are refused
/// before the daemon is asked anything.
#[tokio::test]
async fn ux_you_5_nobody_elses_tool_reads_or_changes_the_page() {
    let mock = MockServer::start().await;
    for profile in [
        ToolProfile::Standard,
        ToolProfile::Daily,
        ToolProfile::Plugin,
        ToolProfile::QueryOnly,
        ToolProfile::WebWrite,
    ] {
        let mut remote = server(&mock, TransportMode::Http, profile);
        if profile == ToolProfile::WebWrite {
            remote.agent_identity =
                AgentIdentity::new("remote-mcp".into(), false).for_team_member("member-1".into());
        }
        for params in [
            AboutYouParams::default(),
            AboutYouParams {
                add: vec![fact("New to code", "I am new to code")],
                ..Default::default()
            },
            AboutYouParams {
                undo: Some("last".into()),
                told: Vec::new(),
                ..Default::default()
            },
        ] {
            assert!(remote.about_you_impl(params).await.is_err(), "{profile:?}");
        }
    }
    assert!(mock.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_change_and_an_undo_in_one_call_are_refused() {
    let mock = MockServer::start().await;
    let both = AboutYouParams {
        add: vec![fact("New to code", "I am new to code")],
        undo: Some("last".into()),
        told: Vec::new(),
        ..Default::default()
    };
    assert!(server(&mock, TransportMode::Stdio, ToolProfile::Standard)
        .about_you_impl(both)
        .await
        .is_err());
    assert!(mock.received_requests().await.unwrap().is_empty());
}

/// The card has no line for About you, so its change asks for no empty card.
#[tokio::test]
async fn ux_chat_29_an_about_you_change_asks_for_no_empty_card() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/about-you/change"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "page": {"text": "- New to code\n", "lines": ["New to code"], "version": "v2"},
            "change": null,
            "told": "Your About you page now says you are new to code."})))
        .mount(&mock)
        .await;
    for (app, one_card) in [(Some("claude-desktop"), true), (None, false)] {
        let result = server(&mock, TransportMode::Stdio, ToolProfile::Standard)
            .with_entrypoint(app)
            .about_you_impl(AboutYouParams {
                add: vec![fact("New to code", "I am new to code")],
                ..Default::default()
            })
            .await
            .unwrap();
        let text = serde_json::to_string(&result.content).unwrap();
        assert_eq!(text.contains("needs no show_changes"), one_card, "{text}");
    }
}

/// Read by itself, the page says how to use it, as at a chat's start.
#[tokio::test]
async fn ux_you_1_the_page_read_alone_says_it_comes_before_a_memory() {
    for (lines, noted) in [
        (serde_json::json!(["Lives in Lyon"]), true),
        (serde_json::json!([]), false),
    ] {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/about-you"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    serde_json::json!({"text": "", "lines": lines, "version": "v1"}),
                ),
            )
            .mount(&mock)
            .await;
        let result = server(&mock, TransportMode::Stdio, ToolProfile::Standard)
            .about_you_impl(AboutYouParams::default())
            .await
            .unwrap();
        let read = result.structured_content.unwrap();
        assert_eq!(read["lines"], lines);
        assert_eq!(read["note"].as_str(), noted.then_some(ABOUT_NOTE));
    }
}

#[tokio::test]
async fn ux_you_3_a_tool_that_told_the_person_reports_it() {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/about-you"))
        .and(wiremock::matchers::query_param("told", "c7,c9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({"text": "", "lines": ["Lives in Lyon"], "version": "v1"}),
        ))
        .expect(1)
        .mount(&mock)
        .await;
    let result = server(&mock, TransportMode::Stdio, ToolProfile::Standard)
        .about_you_impl(AboutYouParams {
            told: vec!["c7".into(), "c8&x".into(), "c9".into()],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
}
