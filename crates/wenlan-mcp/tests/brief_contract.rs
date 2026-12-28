// SPDX-License-Identifier: Apache-2.0

use rmcp::model::{CallToolResult, ContentBlock};
use wenlan_mcp::{
    client::WenlanClient,
    tools::{
        BriefItemStateParam, BriefMutationParam, BriefParams, CaptureParams, TransportMode,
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
            "mutations": [{"kind": "add", "text": "Ship it", "state": "active"}]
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
                details: None,
                state: BriefItemStateParam::Active,
                gate: None,
            }],
            session: None,
        })
        .await
        .expect("handoff succeeds");

    assert_eq!(result.structured_content.unwrap()["brief_version"], 1);
}

/// A first chat saves a fact before its work has a Space. The handoff that
/// makes the Space names it; one into a Space that was there does not.
#[tokio::test]
async fn the_handoff_that_makes_a_space_names_what_was_saved_outside_it() {
    let made = "Made a new Space \"Zeewind\", because none has that name.";
    for (warnings, versions, named) in [
        (vec![made], 1, true),
        (vec![], 1, false),
        // Another tool corrected it before the handoff.
        (vec![made], 2, false),
    ] {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/memory/store"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "source_id": "mem_loose", "chunks_created": 1, "memory_type": "fact",
                "warnings": [], "extraction_method": "none", "write_outcome": "created"
            })))
            .mount(&mock)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/handoff"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "space": "Zeewind", "brief_version": 1, "applied": [], "conflicts": [],
                "warnings": warnings
            })))
            .mount(&mock)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/memory/mem_loose/detail"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "memory": {
                    "source_id": "mem_loose", "title": "Posters", "content": "",
                    "summary": null, "memory_type": "fact", "space": null,
                    "source_agent": "test-agent", "confidence": 0.7, "confirmed": false,
                    "stability": "new", "pinned": false, "supersedes": null,
                    "last_modified": 1, "chunk_count": 1, "is_recap": false,
                    "enrichment_status": "raw", "supersede_mode": "hide",
                    "access_count": 0, "version": 1, "pending_revision": false
                }
            })))
            .mount(&mock)
            .await;
        let version = serde_json::json!({
            "source_id": "mem_loose", "title": "Posters", "content": "",
            "memory_type": "fact", "confirmed": false, "supersedes": null, "last_modified": 1
        });
        Mock::given(method("GET"))
            .and(path("/api/memory/mem_loose/versions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "versions": vec![version; versions]
            })))
            .mount(&mock)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/documents/mem_loose/space"))
            .and(body_json(serde_json::json!({ "space_name": "Zeewind" })))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({ "ok": true })),
            )
            .expect(u64::from(named))
            .mount(&mock)
            .await;
        let server = make_server(&mock);
        let capture = |space: Option<&str>| {
            server.capture_impl(CaptureParams {
                content: "Joost makes the posters for the concert".into(),
                memory_type: None,
                space: space.map(str::to_string),
                session: None,
                confidence: None,
                supersedes: None,
                structured_fields: None,
                retrieval_cue: None,
                said: None,
                entity: None,
                entity_type: None,
                entity_id: None,
                unasked: None,
            })
        };
        let saved = capture(None).await.expect("capture succeeds");
        assert_ne!(saved.is_error, Some(true), "{saved:?}");
        let result = server
            .handoff_impl(UpdateBriefParams {
                space: Some("Zeewind".into()),
                operation_id: None,
                summary: None,
                mutations: vec![BriefMutationParam::Add {
                    text: "Make the posters".into(),
                    details: None,
                    state: BriefItemStateParam::Active,
                    gate: None,
                }],
                session: None,
            })
            .await
            .expect("handoff succeeds")
            .structured_content
            .unwrap();
        let loose = &result["saved_in_no_space"];
        if named {
            assert_eq!(loose["memories"][0]["id"], "mem_loose");
            assert_eq!(
                loose["memories"][0]["content"],
                "Joost makes the posters for the concert"
            );
            assert!(loose["next_step"]
                .as_str()
                .unwrap()
                .contains("space \"Zeewind\""));
        } else {
            assert!(loose.is_null(), "{result}");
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

/// The Brief says 19 June; a later chat saved 26 June and handed off nothing.
#[tokio::test]
async fn a_brief_names_what_was_saved_after_it() {
    let mock = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/brief"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ready_response(None)))
        .mount(&mock)
        .await;
    let saved = |id: &str, content: &str, created_at: i64, is_archived: bool| {
        serde_json::json!({
            "source_id": id, "title": content, "source": "memory", "url": null,
            "chunk_count": 1, "last_modified": created_at, "summary": null,
            "memory_type": "decision", "space": "wenlan", "source_agent": "codex",
            "confidence": 0.7, "confirmed": false, "stability": null, "pinned": false,
            "created_at": created_at, "content": content, "is_archived": is_archived
        })
    };
    let written = 1_785_196_800;
    Mock::given(method("POST"))
        .and(path("/api/memory/list"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "memories": [
                saved("mem_new", "The concert is on\n26 June", written + 60, false),
                saved("mem_replaced", "The concert is on 25 June", written + 30, true),
                saved("mem_before", "The concert is on 19 June", written - 60, false),
            ]
        })))
        .mount(&mock)
        .await;
    let read = |item: Option<&str>| {
        let server = make_server(&mock);
        let item = item.map(str::to_string);
        async move {
            let result = server
                .brief_impl(BriefParams {
                    offset: None,
                    session: None,
                    topic: None,
                    item,
                    space: Some("wenlan".into()),
                })
                .await
                .expect("brief reads");
            text_of(&result).to_string()
        }
    };
    let text = read(None).await;
    let newer = text
        .find("The concert is on 26 June (mem_new)")
        .expect(&text);
    assert!(newer < text.find("Active (1)").expect(&text), "{text}");
    assert!(text.contains("the Brief is old"), "{text}");
    assert!(!text.contains("mem_replaced"), "{text}");
    assert!(!text.contains("mem_before"), "{text}");
    assert!(!read(Some("item-1")).await.contains("mem_new"));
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
            Some("3 pages rely on code that changed; /wenlan steep brings them up to date (Codex: $wenlan steep)"),
        ),
        (
            Some(1),
            Some("1 page relies on code that changed; /wenlan steep brings them up to date (Codex: $wenlan steep)"),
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
                assert!(!text.contains("/wenlan steep brings"), "{text}");
            }
        }
    }

    // A Space with no Brief yet still reports drift.
    for (pending, expected) in [
        (
            Some(2_u32),
            Some(
                "2 pages rely on code that changed; /wenlan steep brings them up to date (Codex: $wenlan steep)",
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
            text.contains("AI has looked at them; /wenlan steep fixes the obvious ones and the rest need a person (Codex: $wenlan steep)."),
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
        assert!(text.contains("`wenlan init`"), "{text}");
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
    assert!(text.contains("The user's Spaces: Home, Klei."), "{text}");
    assert!(text.contains("call brief again with `space`"), "{text}");
}
