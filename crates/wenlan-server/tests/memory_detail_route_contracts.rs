// SPDX-License-Identifier: Apache-2.0
mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower::ServiceExt;
use wenlan_core::truth_contract::{CONTRACT_HEADER, INTENT_HEADER};
use wenlan_server::{router::build_router, state::ServerState};
use wenlan_types::responses::{MemoryDetailResponse, PinnedMemoriesResponse};

#[derive(Debug, Deserialize)]
struct CaptureStatsResponse {
    total_chunks: u64,
}

#[derive(Debug, Deserialize)]
struct ErrorEnvelope {
    error: String,
}

async fn request_bytes(
    router: &common::AppRouter,
    method: Method,
    uri: &str,
    marked: bool,
    space: Option<&str>,
) -> (StatusCode, Vec<u8>) {
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(space) = space {
        request = request.header("x-wenlan-space", space);
    }
    if marked {
        request = request
            .header(INTENT_HEADER, "explicit")
            .header(CONTRACT_HEADER, "1")
            .header("x-agent-name", "memory-detail-route-contract");
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .unwrap()
        .to_vec();
    (status, bytes)
}

async fn request_typed<T>(
    router: &common::AppRouter,
    method: Method,
    uri: &str,
    space: Option<&str>,
) -> (StatusCode, T)
where
    T: DeserializeOwned,
{
    let (status, bytes) = request_bytes(router, method.clone(), uri, false, space).await;
    let decoded = serde_json::from_slice::<T>(&bytes).unwrap_or_else(|error| {
        panic!(
            "{method} {uri} returned a non-contract response ({error}): {}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, decoded)
}

async fn assert_marked_refusal(router: &common::AppRouter, uri: &str) {
    let (status, body) = request_bytes(router, Method::GET, uri, true, None).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "GET {uri} must retain its None marker shape"
    );
    let refusal: ErrorEnvelope = serde_json::from_slice(&body).unwrap();
    assert!(refusal.error.contains("reader-intent marker"));
}

#[tokio::test]
async fn moved_memory_detail_handlers_preserve_typed_contracts() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    db.create_space("work", None, false).await.unwrap();
    db.create_space("personal", None, false).await.unwrap();
    for (source_id, content, space, last_modified) in [
        (
            "work-detail-source",
            "A work memory used by the detail route contract.",
            "work",
            100,
        ),
        (
            "personal-detail-source",
            "A personal memory hidden from the work scope.",
            "personal",
            200,
        ),
    ] {
        common::insert_memory(
            &db,
            source_id,
            content,
            "memory",
            Some("memory-detail-route-contract"),
            None,
            false,
            last_modified,
        )
        .await;
        db.update_memory_space(source_id, space).await.unwrap();
    }

    for uri in [
        "/api/capture-stats",
        "/api/memory/work-detail-source/detail",
        "/api/memory/by-ids?ids=work-detail-source",
    ] {
        assert_marked_refusal(&router, uri).await;
    }

    let (status, capture): (StatusCode, CaptureStatsResponse) =
        request_typed(&router, Method::GET, "/api/capture-stats", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(capture.total_chunks, 2);
    let (status, selected_capture): (StatusCode, CaptureStatsResponse) = request_typed(
        &router,
        Method::GET,
        "/api/capture-stats",
        Some("missing-space"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(selected_capture.total_chunks, capture.total_chunks);

    let (status, detail): (StatusCode, MemoryDetailResponse) = request_typed(
        &router,
        Method::GET,
        "/api/memory/work-detail-source/detail",
        Some("work"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        detail
            .memory
            .as_ref()
            .map(|memory| memory.source_id.as_str()),
        Some("work-detail-source")
    );

    let (status, hidden): (StatusCode, ErrorEnvelope) = request_typed(
        &router,
        Method::GET,
        "/api/memory/personal-detail-source/detail",
        Some("work"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(hidden.error, "memory not found");

    let (status, scoped): (StatusCode, PinnedMemoriesResponse) = request_typed(
        &router,
        Method::GET,
        "/api/memory/by-ids?ids=personal-detail-source,work-detail-source,missing",
        Some("work"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(scoped.memories.len(), 1);
    assert_eq!(scoped.memories[0].source_id, "work-detail-source");

    let (status, global): (StatusCode, PinnedMemoriesResponse) = request_typed(
        &router,
        Method::GET,
        "/api/memory/by-ids?ids=personal-detail-source,work-detail-source,missing",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let source_ids: Vec<&str> = global
        .memories
        .iter()
        .map(|memory| memory.source_id.as_str())
        .collect();
    assert_eq!(
        source_ids,
        vec!["personal-detail-source", "work-detail-source"]
    );

    let no_db = build_router(Arc::new(RwLock::new(ServerState::default())));
    for uri in [
        "/api/capture-stats",
        "/api/memory/missing/detail",
        "/api/memory/by-ids?ids=missing",
    ] {
        let (status, error): (StatusCode, ErrorEnvelope) =
            request_typed(&no_db, Method::GET, uri, None).await;
        assert_eq!(
            status,
            StatusCode::SERVICE_UNAVAILABLE,
            "GET {uri} did not preserve its deterministic no-DB error"
        );
        assert_eq!(error.error, "Database not initialized");
    }
}

#[tokio::test]
async fn whole_memory_reads_the_tool_note_and_hides_holds_from_tools() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    db.create_space("work", None, false).await.unwrap();
    db.create_space("personal", None, false).await.unwrap();
    common::insert_memory(
        &db,
        "held-whole",
        "A held memory.",
        "memory",
        None,
        None,
        false,
        100,
    )
    .await;
    db.update_memory_space("held-whole", "personal")
        .await
        .unwrap();
    let (status, whole): (StatusCode, wenlan_types::responses::MemoryWholeResponse) =
        request_typed(
            &router,
            Method::GET,
            "/api/memory/held-whole/whole",
            Some("personal"),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(whole.memory.unwrap().source_id, "held-whole");
    assert!(whole.note.is_none());
    // Point to a scratch Claude directory for the full original-note read.
    let claude = _tmp.path().join("scratch-claude");
    let file = claude.join("projects/p/memory/topic.md");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text = format!("{} end of original", "long words ".repeat(400));
    std::fs::write(&file, &text).unwrap();
    let roots = wenlan_types::session_context::TranscriptRoots {
        claude_dir: Some(claude.clone()),
        codex_dir: None,
    };
    let found = wenlan_core::ai_memory_import::scan(&roots);
    let key = wenlan_core::ai_memory_import::memory_key(&found[0]);
    let stored = serde_json::json!({"f": file.to_str().unwrap(), "o": "point", "id": "held-whole", "hash": "unused"});
    db.upsert_sync_state("ai-memory", &key, 0, &stored.to_string())
        .await
        .unwrap();
    struct RestoreEnv(Option<std::ffi::OsString>);
    impl Drop for RestoreEnv {
        fn drop(&mut self) {
            if let Some(value) = &self.0 {
                std::env::set_var("CLAUDE_CONFIG_DIR", value);
            } else {
                std::env::remove_var("CLAUDE_CONFIG_DIR");
            }
        }
    }
    let _restore = RestoreEnv(std::env::var_os("CLAUDE_CONFIG_DIR"));
    std::env::set_var("CLAUDE_CONFIG_DIR", &claude);
    let (status, whole): (StatusCode, wenlan_types::responses::MemoryWholeResponse) =
        request_typed(
            &router,
            Method::GET,
            "/api/memory/held-whole/whole",
            Some("personal"),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        matches!(whole.note.unwrap().state, wenlan_types::responses::ToolNoteState::Whole { text: actual } if actual == text)
    );
    db.hold_memory("held-whole", "A tool disagrees", 100)
        .await
        .unwrap();
    let (status, kept): (StatusCode, wenlan_types::responses::MemoryWholeResponse) = request_typed(
        &router,
        Method::GET,
        "/api/memory/held-whole/whole",
        Some("personal"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(kept.memory.is_none() && kept.note.is_none());
    assert_eq!(kept.on_hold.as_deref(), Some("A tool disagrees"));
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/memory/held-whole/whole")
                .header("x-wenlan-space", "personal")
                .header(
                    wenlan_types::requests::CALLER_HEADER,
                    wenlan_types::requests::PERSON_CALLER_VALUE,
                )
                .header(
                    wenlan_types::requests::PERSON_KEY_HEADER,
                    common::person_key(),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .unwrap();
    let whole: wenlan_types::responses::MemoryWholeResponse =
        serde_json::from_slice(&body).unwrap();
    assert!(
        matches!(whole.note.unwrap().state, wenlan_types::responses::ToolNoteState::Whole { text: actual } if actual == text)
    );
    let codex_file = _tmp.path().join("missing-codex-note.md");
    let same =
        serde_json::json!({"f": codex_file.to_str().unwrap(), "o": "same", "id": "held-whole"});
    db.upsert_sync_state("ai-memory", "codex\tother", 0, &same.to_string())
        .await
        .unwrap();
    let gone = serde_json::json!({"f": file.to_str().unwrap(), "o": "same", "id": "held-whole", "g": true});
    db.upsert_sync_state("ai-memory", "claude-code\told", 0, &gone.to_string())
        .await
        .unwrap();
    let person = |method: Method, uri: &str, space: &str, body: Body| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("x-wenlan-space", space)
            .header(
                wenlan_types::requests::CALLER_HEADER,
                wenlan_types::requests::PERSON_CALLER_VALUE,
            )
            .header(
                wenlan_types::requests::PERSON_KEY_HEADER,
                common::person_key(),
            )
            .header("content-type", "application/json")
            .body(body)
            .unwrap()
    };
    let response = router
        .clone()
        .oneshot(person(
            Method::GET,
            "/api/memory/held-whole/notes",
            "personal",
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let notes: wenlan_types::responses::MemoryNotesResponse = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 256 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(notes.notes.len(), 2);
    assert!(notes.notes[0].copied && !notes.notes[1].copied);
    let response = router
        .clone()
        .oneshot(person(
            Method::GET,
            "/api/memory/held-whole/notes",
            "work",
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    for uri in ["/api/memory/held-whole/notes", "/api/memory/noted-by"] {
        let response = router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert!(!response.status().is_success());
    }
    let filter = serde_json::json!({"noted_by":"several", "limit": 100});
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/memory/list")
                .header("content-type", "application/json")
                .body(Body::from(filter.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(!response.status().is_success());
    // A hold on a memory no tool's note points at counts as well.
    common::insert_memory(
        &db,
        "held-own",
        "My own note.",
        "memory",
        None,
        None,
        false,
        100,
    )
    .await;
    db.update_memory_space("held-own", "personal")
        .await
        .unwrap();
    db.hold_memory("held-own", "A tool disagrees", 100)
        .await
        .unwrap();
    let response = router
        .clone()
        .oneshot(person(
            Method::GET,
            "/api/memory/noted-by",
            "personal",
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let sources: wenlan_types::ai_memory_import::AiMemorySources = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 256 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(sources.left_out.is_empty());
    for (filter, count) in [
        (serde_json::json!("several"), sources.both),
        (
            serde_json::json!({"only":"codex"}),
            sources
                .tools
                .iter()
                .find(|t| t.tool == "codex")
                .unwrap()
                .only,
        ),
    ] {
        let body = serde_json::json!({"noted_by":filter, "limit":100});
        let response = router
            .clone()
            .oneshot(person(
                Method::POST,
                "/api/memory/list",
                "personal",
                Body::from(body.to_string()),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let list: wenlan_types::responses::ListMemoriesResponse = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 256 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(list.memories.len(), count);
    }
    assert_eq!(sources.both, 1);
    assert_eq!(sources.held, 2);
    // UX-MEM-11: noted in two projects, so in both groups and counted once.
    use wenlan_types::requests::MemoryProject;
    for folder in ["/gone/shop", "/gone/garden"] {
        db.upsert_sync_state(
            "ai-memory",
            &format!("codex\t{folder}\thash"),
            0,
            &same.to_string(),
        )
        .await
        .unwrap();
    }
    // An old recap row, which the list hides, is in no count.
    common::insert_memory(
        &db,
        "recap_old",
        "What happened that week.",
        "memory",
        None,
        None,
        false,
        200,
    )
    .await;
    db.update_memory_space("recap_old", "personal")
        .await
        .unwrap();
    let total = sources.total;
    let read = |request| async {
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), 256 * 1024)
            .await
            .unwrap()
    };
    let sources: wenlan_types::ai_memory_import::AiMemorySources = serde_json::from_slice(
        &read(person(
            Method::GET,
            "/api/memory/noted-by",
            "personal",
            Body::empty(),
        ))
        .await,
    )
    .unwrap();
    assert_eq!(sources.total, total);
    for (project, id) in [
        (MemoryProject::Named("shop".into()), "held-whole"),
        (MemoryProject::Named("garden".into()), "held-whole"),
        (MemoryProject::Named("personal".into()), "held-own"),
    ] {
        let group = sources
            .projects
            .iter()
            .find(|group| group.project == project)
            .unwrap();
        assert!(group
            .group
            .newest
            .iter()
            .any(|newest| newest.source_id == id));
        let body = serde_json::json!({"project": project}).to_string();
        let list: wenlan_types::responses::ListMemoriesResponse = serde_json::from_slice(
            &read(person(
                Method::POST,
                "/api/memory/list",
                "personal",
                Body::from(body.clone()),
            ))
            .await,
        )
        .unwrap();
        assert_eq!(list.memories.len(), group.group.count);
        assert!(list.memories.iter().all(|m| m.source_id != "recap_old"));
        assert!(list.memories.iter().any(|memory| memory.source_id == id));
        let unmarked = Request::builder()
            .method(Method::POST)
            .uri("/api/memory/list")
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = router.clone().oneshot(unmarked).await.unwrap();
        assert!(!response.status().is_success());
    }
    let counted: usize = sources.projects.iter().map(|group| group.group.count).sum();
    assert!(counted > sources.total);

    // UX-MEM-12: only the person starts a sort by hand, and only in a project
    // with enough memories.
    let shop = MemoryProject::Named("shop".into());
    let sort = serde_json::json!({"project": shop}).to_string();
    let unmarked = Request::builder()
        .method(Method::POST)
        .uri("/api/memory/sort-topics")
        .header("content-type", "application/json")
        .header("x-agent-name", "codex")
        .body(Body::from(sort.clone()))
        .unwrap();
    let small = person(
        Method::POST,
        "/api/memory/sort-topics",
        "personal",
        Body::from(sort),
    );
    for (request, why) in [(unmarked, "Only the person"), (small, "at least 20")] {
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = axum::body::to_bytes(response.into_body(), 256 * 1024)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&body).contains(why));
    }
    // A topic's count is what its list shows, in each project of its own; a
    // memory the sort has not read is not filed yet.
    for (project, id, topic) in [
        ("shop", "held-whole", "Tills"),
        ("garden", "held-whole", "Pumps"),
        ("personal", "recap_old", "Weeks"),
    ] {
        let homes = [(id.to_string(), Some(topic.to_string()))].into();
        db.set_memory_topic_homes(&MemoryProject::Named(project.into()), &homes, true)
            .await
            .unwrap();
    }
    let sources: wenlan_types::ai_memory_import::AiMemorySources = serde_json::from_slice(
        &read(person(
            Method::GET,
            "/api/memory/noted-by",
            "personal",
            Body::empty(),
        ))
        .await,
    )
    .unwrap();
    let mut seen = Vec::new();
    for project in &sources.projects {
        let counted: usize = project.topics.iter().map(|topic| topic.group.count).sum();
        assert!(project.topics.is_empty() || counted == project.group.count);
        for topic in &project.topics {
            let body = serde_json::json!({"project": project.project, "topic": topic.topic});
            let list: wenlan_types::responses::ListMemoriesResponse = serde_json::from_slice(
                &read(person(
                    Method::POST,
                    "/api/memory/list",
                    "personal",
                    Body::from(body.to_string()),
                ))
                .await,
            )
            .unwrap();
            assert_eq!(list.memories.len(), topic.group.count);
            if let wenlan_types::requests::MemoryTopic::Named(name) = &topic.topic {
                seen.push(name.clone());
            }
        }
    }
    seen.sort();
    assert_eq!(seen, ["Pumps", "Tills"]);
}

/// UX-FIND-11: a search and a full read both say what was only asked.
#[tokio::test]
async fn ux_find_11_a_question_the_person_asked_comes_back_as_one() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    let doc = |id: &str, content: &str, asked: bool| wenlan_types::RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: content.into(),
        content: content.into(),
        last_modified: 100,
        memory_type: Some("fact".into()),
        space: Some("work".into()),
        metadata: asked
            .then(|| ("_wenlan_is_open_question".to_string(), "true".to_string()))
            .into_iter()
            .collect(),
        ..Default::default()
    };
    db.create_space("work", None, false).await.unwrap();
    db.upsert_documents(vec![
        doc("mem_asked", "Why does tram 28 stop at midnight?", true),
        doc("mem_fact", "Tram 28 stops at the harbour.", false),
    ])
    .await
    .unwrap();

    let ask = |uri: &str, body: serde_json::Value| {
        let request = Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let router = router.clone();
        async move {
            let response = router.oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
        }
    };
    let query = serde_json::json!({ "query": "tram 28", "limit": 10, "space": "work" });
    let found: wenlan_types::responses::SearchMemoryResponse =
        serde_json::from_slice(&ask("/api/memory/search", query.clone()).await).unwrap();
    let mut marks: Vec<(&str, bool)> = found
        .results
        .iter()
        .map(|hit| (hit.source_id.as_str(), hit.open_question))
        .collect();
    marks.sort();
    assert_eq!(marks, [("mem_asked", true), ("mem_fact", false)]);

    // Related memories come with a Brief only.
    let brief = serde_json::json!({
        "space": "work",
        "caller_id": "test",
        "operation_id": "create-work",
        "mutations": [{"kind": "add", "text": "Plan the tram trip", "state": "active"}],
    });
    db.apply_brief_update(&serde_json::from_value(brief).unwrap())
        .await
        .unwrap();
    let context: serde_json::Value =
        serde_json::from_slice(&ask("/api/context", query).await).unwrap();
    let text = context["context"].as_str().unwrap();
    assert!(text.contains("(open question) Why does tram 28"), "{text}");
    assert!(text.contains("] Tram 28 stops at the harbour."), "{text}");

    for (id, asked) in marks {
        let uri = format!("/api/memory/{id}/whole");
        let (status, whole): (StatusCode, wenlan_types::responses::MemoryWholeResponse) =
            request_typed(&router, Method::GET, &uri, None).await;
        assert_eq!((status, whole.open_question), (StatusCode::OK, asked));
    }
}

#[tokio::test]
async fn ux_mem_19_a_memory_on_hold_names_no_tool() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    common::insert_memory(
        &db,
        "held-origin",
        "A memory two tools noted.",
        "memory",
        Some("claude-code-memory"),
        None,
        false,
        100,
    )
    .await;
    db.set_ai_memory_decided(
        "codex\tproject\tone",
        "memory.md",
        &wenlan_core::db::ai_memory_import::Decided::Same {
            id: "held-origin".into(),
        },
    )
    .await
    .unwrap();
    let uri = "/api/memory/held-origin/whole";
    let (_, whole): (StatusCode, wenlan_types::responses::MemoryWholeResponse) =
        request_typed(&router, Method::GET, uri, None).await;
    assert_eq!(whole.also_from, ["claude-code", "codex"]);

    db.hold_memory("held-origin", "A tool disagrees", 100)
        .await
        .unwrap();
    let (_, kept): (StatusCode, wenlan_types::responses::MemoryWholeResponse) =
        request_typed(&router, Method::GET, uri, None).await;
    assert!(kept.memory.is_none() && kept.also_from.is_empty());
    // The person still reads their own memory, and it names no tool either.
    let response = router
        .clone()
        .oneshot(
            common::person_request()
                .method(Method::GET)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .unwrap();
    let whole: wenlan_types::responses::MemoryWholeResponse =
        serde_json::from_slice(&body).unwrap();
    assert!(whole.memory.is_some() && whole.also_from.is_empty());
}
