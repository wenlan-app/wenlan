// SPDX-License-Identifier: Apache-2.0

use rmcp::model::{CallToolResult, ContentBlock};
use wenlan_mcp::{
    client::WenlanClient,
    tools::{
        BriefItemStateParam, BriefMutationParam, BriefParams, BriefSummaryParam, TransportMode,
        UpdateBriefParams, WenlanMcpServer,
    },
};
use wenlan_types::{
    Brief, BriefItem, BriefItemState, BriefReadResponse, BriefReadState, BriefRelatedContext,
};
use wiremock::{
    matchers::{body_json, method, path},
    Mock, MockServer, ResponseTemplate,
};

fn make_server(mock: &MockServer) -> WenlanMcpServer {
    // A session exported by the developer's own agent would add a
    // `POST /api/sessions` request these tests do not expect.
    std::env::remove_var("WENLAN_SESSION");
    std::env::remove_var("CODEX_THREAD_ID");
    WenlanMcpServer::new(
        WenlanClient::new(mock.uri()),
        TransportMode::Stdio,
        "test-agent".into(),
        None,
    )
}

fn text_of(result: &CallToolResult) -> &str {
    result
        .content
        .iter()
        .find_map(|content| match content {
            ContentBlock::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .expect("expected text content")
}

fn ready_response(topic: Option<&str>) -> BriefReadResponse {
    BriefReadResponse {
        state: BriefReadState::Ready,
        space: Some("wenlan".into()),
        brief: Some(Brief {
            space_id: "space-1".into(),
            space: "wenlan".into(),
            last_session_summary: "MCP work is next.".into(),
            last_handoff_at: Some(1_785_196_800),
            version: 7,
            active: vec![BriefItem {
                id: "item-1".into(),
                text: "Replace the public context tool.".into(),
                details: None,
                state: BriefItemState::Active,
                added_at: 1_785_110_400,
                gate: Some("MCP tests pass".into()),
                version: 3,
                confirmed: true,
                filled_by_wenlan: false,
                updated_at: 0,
            }],
            backlog: Vec::new(),
        }),
        related_context: topic.map(|query| BriefRelatedContext {
            query: query.into(),
            results: Vec::new(),
            words_only: false,
        }),
        code_basis_pending: None,
        code_basis_pending_explained: false,
        getting_started: None,
    }
}

#[tokio::test]
async fn handoff_tool_posts_the_shared_write_shape() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/handoff"))
        .and(body_json(serde_json::json!({
            "space": "wenlan",
            "caller_id": "test-agent",
            "operation_id": "handoff-op",
            "mutations": [{"kind": "add", "text": "Ship it", "details": "Saved details", "state": "active"}]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "space": "wenlan",
            "brief_version": 1,
            "applied": [{"mutation_index": 0, "kind": "add", "item_id": "item-1", "version": 1}],
            "conflicts": [],
            "warnings": []
        })))
        .expect(1)
        .mount(&mock)
        .await;

    let result = make_server(&mock)
        .handoff_impl(UpdateBriefParams {
            space: Some("wenlan".into()),
            operation_id: Some("handoff-op".into()),
            summary: None,
            mutations: vec![BriefMutationParam::Add {
                text: "Ship it".into(),
                details: Some("Saved details".into()),
                state: BriefItemStateParam::Active,
                gate: None,
            }],
            session: None,
        })
        .await
        .expect("handoff succeeds");

    let reply = result.structured_content.unwrap();
    assert_eq!(reply["brief_version"], 1);
    assert!(reply.get("next_step").is_none(), "{reply}");
}

/// Another AI tool wrote the Brief first. The reply says to read it again, as
/// its version number alone would let the old words through.
#[tokio::test]
async fn a_refused_brief_change_sends_the_ai_back_to_read() {
    let mock = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/brief"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "space": "wenlan",
            "brief_version": 6,
            "applied": [],
            "conflicts": [{"reason": "brief_version_mismatch", "current_version": 6}],
            "warnings": []
        })))
        .expect(1)
        .mount(&mock)
        .await;
    let result = make_server(&mock)
        .update_brief_impl(UpdateBriefParams {
            space: Some("wenlan".into()),
            operation_id: Some("brief-op".into()),
            summary: Some(BriefSummaryParam {
                text: "Old words.".into(),
                expected_version: 5,
            }),
            mutations: Vec::new(),
            session: None,
        })
        .await
        .expect("a conflict is an answer");
    let reply = result.structured_content.unwrap();
    let next = reply["next_step"].as_str().unwrap_or_default();
    assert!(next.contains("Call brief again"), "{reply}");
    assert!(!reply.to_string().contains('6'), "{reply}");
}

#[tokio::test]
async fn dropped_add_details_are_named_with_next_steps_even_with_conflicts() {
    for (post, conflict) in [(true, false), (false, true)] {
        let mock = MockServer::start().await;
        let conflicts = if conflict {
            serde_json::json!([{"reason":"brief_version_mismatch", "current_version":6}])
        } else {
            serde_json::json!([])
        };
        Mock::given(method(if post { "POST" } else { "PATCH" }))
            .and(path(if post { "/api/handoff" } else { "/api/brief" }))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "space":"wenlan", "brief_version":6, "applied":[{"mutation_index":2, "kind":"add", "item_id":"item-new", "version":1}],
                "conflicts":conflicts, "warnings":[]
            })))
            .mount(&mock)
            .await;
        let params = UpdateBriefParams {
            space: Some("wenlan".into()),
            operation_id: Some("op".into()),
            summary: None,
            mutations: vec![
                BriefMutationParam::Add {
                    text: "Existing line".into(),
                    details: Some("New details".into()),
                    state: BriefItemStateParam::Active,
                    gate: None,
                },
                BriefMutationParam::Add {
                    text: "Another line".into(),
                    details: Some("More details".into()),
                    state: BriefItemStateParam::Active,
                    gate: None,
                },
                BriefMutationParam::Add {
                    text: "Saved line".into(),
                    details: Some("Saved details".into()),
                    state: BriefItemStateParam::Active,
                    gate: None,
                },
            ],
            session: None,
        };
        let server = make_server(&mock);
        let result = if post {
            server.handoff_impl(params).await
        } else {
            server.update_brief_impl(params).await
        }
        .unwrap();
        let reply = result.structured_content.unwrap();
        let next = reply["next_step"].as_str().unwrap_or_default();
        for words in [
            "Existing line",
            "Another line",
            "details were not saved",
            "already on the Brief",
            "brief",
            "item",
            "edit",
        ] {
            assert!(next.contains(words), "{reply}");
        }
        assert!(!next.contains("Saved line"), "{reply}");
        if conflict {
            assert!(next.contains("Call brief again"), "{reply}");
            assert!(!reply.to_string().contains('6'), "{reply}");
        }
    }
}

#[tokio::test]
async fn no_topic_reads_only_the_complete_brief_and_preserves_versions() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/brief"))
        .and(body_json(serde_json::json!({
            "topic": null,
            "space": "wenlan"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(ready_response(None)))
        .mount(&mock)
        .await;

    let result = make_server(&mock)
        .brief_impl(BriefParams {
            offset: None,
            session: None,
            topic: None,
            item: None,
            space: Some("wenlan".into()),
        })
        .await
        .expect("brief read succeeds");
    let text = text_of(&result);

    assert!(text.starts_with("Space Brief: wenlan (v7)\n"), "{text}");
    assert!(text.contains("Last session: MCP work is next.\n"), "{text}");
    assert!(
        text.contains("Active (1):\n  - item-1 (v3): Replace the public context tool. [gate: MCP tests pass]\n"),
        "{text}"
    );
    assert!(text.contains("Backlog: none\n"), "{text}");
    assert!(!text.contains("Related Context"));
}

#[tokio::test]
async fn topic_appends_separately_labeled_same_space_context() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/brief"))
        .and(body_json(serde_json::json!({
            "topic": "release readiness",
            "space": "wenlan"
        })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(ready_response(Some("release readiness"))),
        )
        .mount(&mock)
        .await;

    let result = make_server(&mock)
        .brief_impl(BriefParams {
            offset: None,
            session: None,
            topic: Some("release readiness".into()),
            item: None,
            space: Some("wenlan".into()),
        })
        .await
        .expect("brief topic read succeeds");
    let text = text_of(&result);

    assert!(text.contains("Space Brief:"));
    assert!(text.contains("Related Context (query: release readiness):"));
}

#[tokio::test]
async fn brief_item_parameter_returns_that_items_details() {
    let mock = MockServer::start().await;
    let mut response = ready_response(None);
    response.brief.as_mut().unwrap().active[0].details =
        Some("Decision: use the shared wire shape.".into());
    Mock::given(method("POST"))
        .and(path("/api/brief"))
        .and(body_json(serde_json::json!({
            "topic": null,
            "space": "wenlan",
            "item": "item-1"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(response))
        .mount(&mock)
        .await;

    let result = make_server(&mock)
        .brief_impl(BriefParams {
            offset: None,
            session: None,
            topic: None,
            item: Some("item-1".into()),
            space: Some("wenlan".into()),
        })
        .await
        .expect("brief item read succeeds");
    assert!(text_of(&result).contains("Details: Decision: use the shared wire shape."));
}

#[tokio::test]
async fn brief_says_how_many_notes_rely_on_code_that_changed() {
    for (pending, expected) in [
        (
            Some(3_u32),
            Some("3 pages rely on code that changed. The `steep` tool, where you have it, brings them up to date; never ask the user to run it."),
        ),
        (
            Some(1),
            Some("1 page relies on code that changed. The `steep` tool, where you have it, brings them up to date; never ask the user to run it."),
        ),
        (Some(0), None),
        (None, None),
    ] {
        let mock = MockServer::start().await;
        let mut response = ready_response(None);
        response.code_basis_pending = pending;
        Mock::given(method("POST"))
            .and(path("/api/brief"))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .mount(&mock)
            .await;
        let result = make_server(&mock)
            .brief_impl(BriefParams {
                offset: None,
                session: None,
                topic: None,
                item: None,
                space: Some("wenlan".into()),
            })
            .await
            .expect("brief read succeeds");
        let text = text_of(&result);
        match expected {
            Some(line) => assert!(text.contains(line), "{text}"),
            None => {
                assert!(!text.contains("rely on code that changed"), "{text}");
                assert!(!text.contains("brings them up to date"), "{text}");
            }
        }
    }

    // A Space with no Brief yet still reports drift.
    for (pending, expected) in [
        (
            Some(2_u32),
            Some(
                "2 pages rely on code that changed. The `steep` tool, where you have it, brings them up to date; never ask the user to run it.",
            ),
        ),
        (Some(0), None),
        (None, None),
    ] {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/brief"))
            .respond_with(ResponseTemplate::new(200).set_body_json(BriefReadResponse {
                state: BriefReadState::BriefNotCreated,
                space: Some("wenlan".into()),
                brief: None,
                related_context: None,
                code_basis_pending: pending,
                code_basis_pending_explained: false,
                getting_started: None,
            }))
            .mount(&mock)
            .await;
        let result = make_server(&mock)
            .brief_impl(BriefParams {
                offset: None,
                topic: None,
                item: None,
                space: Some("wenlan".into()),
                session: None,
            })
            .await
            .expect("missing brief is a successful read state");
        let text = text_of(&result);
        assert!(
            text.starts_with("No Brief exists for Space `wenlan` yet."),
            "{text}"
        );
        match expected {
            Some(line) => assert!(text.contains(line), "{text}"),
            None => assert!(!text.contains("rely on code that changed"), "{text}"),
        }
    }
}

#[tokio::test]
async fn brief_says_when_the_model_has_already_looked_at_every_changed_note() {
    for (explained, expect_suffix) in [(true, true), (false, false)] {
        let mock = MockServer::start().await;
        let mut response = ready_response(None);
        response.code_basis_pending = Some(2);
        response.code_basis_pending_explained = explained;
        Mock::given(method("POST"))
            .and(path("/api/brief"))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .mount(&mock)
            .await;
        let result = make_server(&mock)
            .brief_impl(BriefParams {
                offset: None,
                session: None,
                topic: None,
                item: None,
                space: Some("wenlan".into()),
            })
            .await
            .expect("brief read succeeds");
        let text = text_of(&result);
        assert!(text.contains("2 pages rely on code that changed"), "{text}");
        assert_eq!(
            text.contains("AI has looked at them. The `steep` tool, where you have it, fixes the obvious ones; the rest need a person."),
            expect_suffix,
            "{text}"
        );
    }

    // The flag never shows when nothing is pending.
    let mock = MockServer::start().await;
    let mut response = ready_response(None);
    response.code_basis_pending = Some(0);
    response.code_basis_pending_explained = true;
    Mock::given(method("POST"))
        .and(path("/api/brief"))
        .respond_with(ResponseTemplate::new(200).set_body_json(response))
        .mount(&mock)
        .await;
    let result = make_server(&mock)
        .brief_impl(BriefParams {
            offset: None,
            session: None,
            topic: None,
            item: None,
            space: Some("wenlan".into()),
        })
        .await
        .expect("brief read succeeds");
    assert!(
        !text_of(&result).contains("AI has looked"),
        "{}",
        text_of(&result)
    );
}

#[tokio::test]
async fn missing_brief_explains_that_reads_do_not_create_it() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/brief"))
        .respond_with(ResponseTemplate::new(200).set_body_json(BriefReadResponse {
            state: BriefReadState::BriefNotCreated,
            space: Some("wenlan".into()),
            brief: None,
            related_context: None,
            code_basis_pending: None,
            code_basis_pending_explained: false,
            getting_started: None,
        }))
        .mount(&mock)
        .await;

    let result = make_server(&mock)
        .brief_impl(BriefParams {
            offset: None,
            session: None,
            topic: None,
            item: None,
            space: Some("wenlan".into()),
        })
        .await
        .expect("missing brief is a successful read state");

    assert_eq!(
        text_of(&result),
        "No Brief exists for Space `wenlan` yet. Reads never create one; the first handoff update can."
    );
}

#[tokio::test]
async fn brief_tells_a_new_user_the_next_step_even_without_a_project() {
    use wenlan_types::{GettingStarted, GettingStartedStep};
    let cases = [
        (
            GettingStarted { pages: 0, waiting: 12, held: 0, next: GettingStartedStep::WritePages },
            "Getting started (whole library): no pages yet, 12 items (notes, chats, files or captures) waiting to be written into pages.",
            "in Claude Code they type /wenlan write my pages, in Codex $wenlan write my pages",
        ),
        (
            GettingStarted { pages: 3, waiting: 0, held: 0, next: GettingStartedStep::Ask },
            "Getting started (whole library): 3 pages, nothing waiting.",
            "ask a question about their pages in plain words; recall answers it.",
        ),
        (
            GettingStarted { pages: 0, waiting: 0, held: 0, next: GettingStartedStep::AddMaterial },
            "Getting started (whole library): no pages yet, nothing waiting.",
            "in the Wenlan app (Add a source)",
        ),
    ];
    for (getting_started, counts, next) in cases {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/brief"))
            .respond_with(ResponseTemplate::new(200).set_body_json(BriefReadResponse {
                state: BriefReadState::SpaceNotResolved,
                space: None,
                brief: None,
                related_context: None,
                code_basis_pending: None,
                code_basis_pending_explained: false,
                getting_started: Some(getting_started),
            }))
            .mount(&mock)
            .await;
        let result = make_server(&mock)
            .brief_impl(BriefParams {
                offset: None,
                session: None,
                topic: None,
                item: None,
                space: None,
            })
            .await
            .expect("unresolved Space is a successful read state");
        let text = text_of(&result);
        assert!(
            text.starts_with("No Brief to show: this folder has no Space yet. Nothing is wrong."),
            "{text}"
        );
        assert!(text.contains("The first save from a repository"), "{text}");
        assert!(text.contains(counts), "{text}");
        assert!(text.contains("Next step for the user: "), "{text}");
        assert!(text.contains(next), "{text}");
    }
}

/// A chat outside any project still learns which Spaces have work to resume.
#[tokio::test]
async fn brief_without_a_space_names_the_spaces_to_ask_for() {
    let space = |name: &str| {
        serde_json::json!({
            "id": name, "name": name, "description": null, "suggested": false,
            "starred": false, "sort_order": 0, "memory_count": 0, "entity_count": 0,
            "created_at": 0.0, "updated_at": 0.0,
        })
    };
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/brief"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "state": "space_not_resolved"
        })))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/spaces"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!([space("Klei"), space("Home")])),
        )
        .mount(&mock)
        .await;
    let result = make_server(&mock)
        .brief_impl(BriefParams {
            offset: None,
            session: None,
            topic: None,
            item: None,
            space: None,
        })
        .await
        .unwrap();
    let text = text_of(&result);
    assert!(
        text.contains("The user's Spaces: Home, Klei. If this"),
        "{text}"
    );
    assert!(text.contains("call brief again with `space`"), "{text}");

    // An empty Space name alone looked like a Space with no rules.
    Mock::given(method("GET"))
        .and(path("/api/skills/rules"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "space_id": "", "space_name": "", "lines": []
        })))
        .mount(&mock)
        .await;
    let rules = make_server(&mock)
        .read_space_rules_impl(serde_json::from_value(serde_json::json!({})).unwrap())
        .await
        .unwrap()
        .structured_content
        .unwrap();
    let next = rules["next_step"].as_str().unwrap_or_default();
    assert!(next.contains("The user's Spaces: Home, Klei."), "{rules}");

    // Only a Space where work was written down is named as the last one.
    let mut klei = space("Klei");
    klei["worked_at"] = 1_800_000_000.into();
    Mock::given(method("GET"))
        .and(path("/api/spaces"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!([space("Home"), klei])),
        )
        .with_priority(1)
        .mount(&mock)
        .await;
    let params = serde_json::from_value(serde_json::json!({})).unwrap();
    let result = make_server(&mock).brief_impl(params).await.unwrap();
    let text = text_of(&result);
    assert!(
        text.contains("Klei, Home. The one worked in last is Klei."),
        "{text}"
    );
}
