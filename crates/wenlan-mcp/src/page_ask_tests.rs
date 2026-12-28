// SPDX-License-Identifier: Apache-2.0
//! UX-CHAT-24: a page change that waits for the person is asked about in the AI
//! tool's own question box, and only its "Yes" is relayed.

use serde_json::{json, Value};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::plan_answer::AI_TOOL_MARKER;
use crate::updated_tool_tests::{server, McpTestClient};

const QUESTION: &str = "You locked “Spring launch plan”. Change it?

Change 1 of 2
Now: “We launch in March.”
New: “We launch on April 14.”

Change 2 of 2
Now: “The price is $12 a month.”
New: “The price is $9 a month.”

Only you can answer this.";

/// A locked page: the write waits as a card with two changes. The daemon
/// expects `answers` relayed yeses.
async fn locked_page(answers: u64) -> MockServer {
    let daemon = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/api/pages/page_x"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "gated": true,
            "write_outcome": "gated",
            "revision_card_id": "mem_card",
            "warnings": ["human-owned page; staged revision card instead of overwriting content"],
        })))
        .expect(1)
        .mount(&daemon)
        .await;
    let change = |now: &str, new: &str| json!({"now": now, "new": new});
    Mock::given(method("GET"))
        .and(path("/api/pages/page_x/ai-tool/waiting"))
        .and(header(AI_TOOL_MARKER.0, AI_TOOL_MARKER.1))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "id": "mem_card",
            "title": "Spring launch plan",
            "about": "locked",
            "changes": [
                change("We launch in March.", "We launch on April 14."),
                change("The price is $12 a month.", "The price is $9 a month."),
            ],
            "token": "t1",
        }])))
        .mount(&daemon)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/pages/page_x/ai-tool/answer"))
        .and(header(AI_TOOL_MARKER.0, AI_TOOL_MARKER.1))
        .and(body_json(
            json!({"id": "mem_card", "token": "t1", "source": "host_prompt"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"changed": 2})))
        .expect(answers)
        .mount(&daemon)
        .await;
    daemon
}

/// Write the page from `tool`, answering its question box with `answer`.
/// Returns the reply's text and what the box was sent.
async fn write_from(tool: &str, daemon: &MockServer, answer: Value) -> (String, Value) {
    let (mut client, _, _task) = McpTestClient::connect_with(
        server(daemon.uri()),
        json!({"name": tool, "version": "1.0.0"}),
        json!({"elicitation": {}}),
    )
    .await;
    let mut shown = Value::Null;
    let reply = client
        .request_answering(
            "tools/call",
            json!({"name": "write_page", "arguments": {
                "page_id": "page_x", "content": "New text.", "expected_version": 3,
                "person_asked": "Move the launch to April 14 and make it $9.",
            }}),
            |request| {
                shown = request["params"].clone();
                Some(answer.clone())
            },
        )
        .await;
    let text = reply["result"]["content"][0]["text"].as_str();
    (text.unwrap_or_default().to_string(), shown)
}

#[tokio::test]
async fn ux_chat_24_a_yes_in_the_question_box_lands_the_page_change() {
    let daemon = locked_page(1).await;
    let yes = json!({"action": "accept", "content": {"answer": "Yes"}});

    let (text, shown) = write_from("claude-code", &daemon, yes).await;

    assert_eq!(shown["message"], QUESTION);
    let choice = &shown["requestedSchema"]["properties"]["answer"];
    assert_eq!(choice["enum"], json!(["Yes", "Not now"]), "{shown}");
    // Neither is picked for the person.
    assert!(choice.get("default").is_none(), "{shown}");
    assert!(
        text.contains(
            "Done. Both changes are on the page. The old version is in the page's history."
        ),
        "{text}"
    );
    for gone in ["gated", "revision", "waits"] {
        assert!(!text.contains(gone), "{gone}: {text}");
    }
    daemon.verify().await;
}

#[tokio::test]
async fn ux_chat_24_only_a_picked_yes_changes_the_page() {
    for answer in [
        json!({"action": "accept", "content": {"answer": "Not now"}}),
        json!({"action": "accept", "content": {}}),
        json!({"action": "decline"}),
        json!({"action": "cancel"}),
    ] {
        let daemon = locked_page(0).await;
        let (text, _) = write_from("claude-code", &daemon, answer.clone()).await;
        assert!(text.contains("left it waiting"), "{answer}: {text}");
        assert!(
            text.contains("revision_card_id: mem_card"),
            "{answer}: {text}"
        );
        daemon.verify().await;
    }
}

/// The person's sentence already had this suggestion, so the write only names
/// it: the box asks all the same, and after a yes nothing says it waits.
#[tokio::test]
async fn ux_chat_24_a_suggestion_that_already_waited_is_asked_about_too() {
    let daemon = MockServer::start().await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "write_outcome": "unchanged",
            "edits_not_applied": [
                {"sentence_hash": "h1", "before": "I like tea.", "after": "I like coffee.", "proposal_id": "sp_1"},
            ],
            "warnings": ["1 change(s) were not applied: \"I like tea.\" (waits as proposal sp_1)"],
            "next_step": "changes with a proposal_id wait for them to accept in the Wenlan app",
        })))
        .mount(&daemon)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/pages/page_x/ai-tool/waiting"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "id": "sentences",
            "title": "Me",
            "about": "your_sentences",
            "changes": [{"now": "I like tea.", "new": "I like coffee."}],
            "token": "t1",
        }])))
        .mount(&daemon)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"changed": 1})))
        .expect(1)
        .mount(&daemon)
        .await;
    let yes = json!({"action": "accept", "content": {"answer": "Yes"}});
    let (text, shown) = write_from("claude-code", &daemon, yes).await;
    let message = shown["message"].as_str().unwrap();
    assert!(
        message.starts_with("This sentence in “Me” is yours. Change it?"),
        "{message}"
    );
    assert!(text.contains("Done. The change is on the page."), "{text}");
    for gone in ["sp_1", "wait"] {
        assert!(!text.contains(gone), "{gone}: {text}");
    }
    daemon.verify().await;
}

/// Codex scrolls its form, not the message above it, so the changes go in the
/// form; a changed text there is not a yes to what waits.
#[tokio::test]
async fn ux_chat_24_codex_shows_the_changes_inside_its_form() {
    let changes = QUESTION
        .strip_prefix("You locked “Spring launch plan”. Change it?\n\n")
        .and_then(|rest| rest.strip_suffix("\n\nOnly you can answer this."))
        .unwrap();
    for (sent, answers) in [(changes, 1), ("something else", 0)] {
        let daemon = locked_page(answers).await;
        let yes = json!({"action": "accept", "content": {"answer": "Yes", "changes": sent}});
        let (_, shown) = write_from("codex-mcp-client", &daemon, yes).await;
        assert_eq!(
            shown["message"],
            "You locked “Spring launch plan”. Change it? Only you can answer this."
        );
        let field = &shown["requestedSchema"]["properties"]["changes"];
        assert_eq!(field["default"], changes);
        daemon.verify().await;
    }
}
