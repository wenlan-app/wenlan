// SPDX-License-Identifier: Apache-2.0

//! A tool the person turned off changes nothing, and cannot turn itself back
//! on; the person still can, from the app, the web page and the terminal.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::{json, Value};
use tokio::sync::RwLock;
use tower::ServiceExt;
use wenlan_core::db::MemoryDB;
use wenlan_types::requests::{
    CreateConceptRequest, CreateEntityRequest, CALLER_HEADER, PERSON_CALLER_VALUE,
    PERSON_KEY_HEADER,
};

use crate::router::AppRouter;
use crate::state::ServerState;

const TOOL: &str = "off-bot";

/// Point the data root at a scratch folder so page writes never reach the
/// person's own pages.
struct DataDirGuard {
    previous: Option<std::ffi::OsString>,
    _tmp: tempfile::TempDir,
}

impl DataDirGuard {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let pages = tmp.path().join("pages");
        std::fs::create_dir_all(&pages).unwrap();
        std::fs::write(
            tmp.path().join("config.json"),
            json!({ "knowledge_path": pages.to_string_lossy() }).to_string(),
        )
        .unwrap();
        let previous = std::env::var_os("WENLAN_DATA_DIR");
        std::env::set_var("WENLAN_DATA_DIR", tmp.path());
        Self {
            previous,
            _tmp: tmp,
        }
    }
}

impl Drop for DataDirGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
            None => std::env::remove_var("WENLAN_DATA_DIR"),
        }
    }
}

struct Fixture {
    app: AppRouter,
    db: Arc<MemoryDB>,
    memory: &'static str,
    page: String,
    other_page: String,
    from_entity: String,
    to_entity: String,
    _tmp: tempfile::TempDir,
}

async fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
            .await
            .unwrap(),
    );
    let sources = ["mem-off-a", "mem-off-b", "mem-off-c", "mem-off-forget"];
    db.upsert_documents(
        sources
            .iter()
            .map(|id| wenlan_core::sources::RawDocument {
                source: "memory".to_string(),
                source_id: (*id).to_string(),
                title: (*id).to_string(),
                content: "Rust ownership and borrowing keep references valid".to_string(),
                last_modified: chrono::Utc::now().timestamp(),
                memory_type: Some("fact".to_string()),
                source_agent: Some(TOOL.to_string()),
                confidence: Some(0.9),
                confirmed: Some(true),
                ..Default::default()
            })
            .collect(),
    )
    .await
    .unwrap();
    let mut pages = Vec::new();
    for title in ["Rust Safety", "Rust Lifetimes"] {
        let page = wenlan_core::post_write::create_page_with_floor(
            &db,
            CreateConceptRequest {
                title: title.to_string(),
                content: "Rust ownership and borrowing keep references valid".to_string(),
                summary: None,
                entity_id: None,
                space: None.into(),
                source_memory_ids: sources[..3].iter().map(|id| (*id).to_string()).collect(),
                creation_kind: Some("distilled".to_string()),
                workspace: None,
            },
            TOOL,
            None,
            3,
        )
        .await
        .unwrap();
        pages.push(page.id);
    }
    let mut entities = Vec::new();
    for name in ["Alpha", "Beta"] {
        let entity = wenlan_core::post_write::create_entity(
            &db,
            CreateEntityRequest {
                name: name.to_string(),
                entity_type: "concept".to_string(),
                space: Default::default(),
                source_agent: None,
                confidence: None,
            },
            TOOL,
        )
        .await
        .unwrap();
        entities.push(entity.id);
    }
    db.register_trusted_agent(TOOL).await.unwrap();
    db.update_agent(TOOL, None, None, Some(false), None, None)
        .await
        .unwrap();
    let state = ServerState {
        db: Some(db.clone()),
        ..Default::default()
    };
    let app = crate::router::build_router(Arc::new(RwLock::new(state)));
    let [page, other_page] = <[String; 2]>::try_from(pages).unwrap();
    let [from_entity, to_entity] = <[String; 2]>::try_from(entities).unwrap();
    Fixture {
        app,
        db,
        memory: "mem-off-forget",
        page,
        other_page,
        from_entity,
        to_entity,
        _tmp: tmp,
    }
}

/// The request shapes the person's own surfaces send.
#[derive(Clone, Copy, Debug)]
enum Caller<'a> {
    Tool(&'a str),
    /// The desktop app: the marker and the key from the data root.
    DesktopApp,
    /// The web page the daemon serves: the marker and the browser session
    /// it redeemed with a one-time pass.
    WebPage,
    /// The `wenlan` CLI: the marker and the key, and no tool name.
    Terminal,
}

async fn send(
    app: &AppRouter,
    caller: Caller<'_>,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    request = match caller {
        Caller::Tool(name) => request.header("x-agent-name", name),
        Caller::DesktopApp | Caller::Terminal => request
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, crate::person_key::test_key()),
        Caller::WebPage => {
            crate::person_key::test_key();
            let key = crate::person_key::installed().unwrap();
            let session = key
                .redeem_browser_pass(&key.new_browser_pass().unwrap())
                .unwrap();
            request
                .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                .header(PERSON_KEY_HEADER, session)
        }
    };
    let body = if body.is_null() {
        Body::empty()
    } else {
        Body::from(body.to_string())
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1_048_576)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// What each change leaves behind, read straight from the database.
#[derive(Debug, PartialEq)]
struct Snapshot {
    memory_stands: bool,
    page_status: String,
    page_title: String,
    entities: i64,
    relations: i64,
    basis: usize,
    tool_on: bool,
    active_pages: i64,
}

async fn snapshot(f: &Fixture) -> Snapshot {
    let page = f.db.get_page(&f.page).await.unwrap().unwrap();
    Snapshot {
        memory_stands: f.db.memory_stands(f.memory).await.unwrap(),
        page_status: page.status,
        page_title: page.title,
        entities: f.db.count_entities().await.unwrap(),
        relations: f.db.count_relations().await.unwrap(),
        basis: f.db.list_page_basis(&f.page).await.unwrap().len(),
        tool_on: f.db.get_agent(TOOL).await.unwrap().unwrap().enabled,
        active_pages: f.db.count_active_pages().await.unwrap(),
    }
}

/// Every change the table tries, as (what, method, uri, body). Rename comes
/// before archive so both can land on the same page in the control.
async fn changes(f: &Fixture) -> Vec<(&'static str, Method, String, Value)> {
    let page_version = f.db.get_page(&f.page).await.unwrap().unwrap().version;
    let other_version = f.db.get_page(&f.other_page).await.unwrap().unwrap().version;
    vec![
        (
            "forget",
            Method::DELETE,
            format!("/api/memory/delete/{}", f.memory),
            Value::Null,
        ),
        (
            "entity create",
            Method::POST,
            "/api/memory/entities".to_string(),
            json!({"name": "Gamma", "entity_type": "concept"}),
        ),
        (
            "relation",
            Method::POST,
            "/api/memory/relations".to_string(),
            json!({"from_entity": f.from_entity, "to_entity": f.to_entity, "relation_type": "related_to"}),
        ),
        (
            "basis mark",
            Method::PUT,
            format!("/api/pages/{}/basis/{}", f.page, f.other_page),
            json!({"version": other_version}),
        ),
        (
            "rename",
            Method::POST,
            format!("/api/pages/{}/rename", f.page),
            json!({"title": "Rust Safety Renamed", "expected_version": page_version}),
        ),
        (
            "archive",
            Method::POST,
            format!("/api/pages/{}/archive", f.page),
            Value::Null,
        ),
    ]
}

#[tokio::test]
async fn a_tool_turned_off_changes_nothing_and_cannot_turn_itself_on() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let long = "b".repeat(65);
    f.db.register_agent(&long).await.unwrap();
    f.db.update_agent(&long, None, None, Some(false), None, None)
        .await
        .unwrap();
    let before = snapshot(&f).await;

    let mut table = changes(&f).await;
    table.push((
        "turning itself on",
        Method::PUT,
        format!("/api/agents/{TOOL}"),
        json!({"enabled": true}),
    ));
    let mut tried: Vec<(&str, Caller, Method, String, Value)> = table
        .into_iter()
        .map(|(what, method, uri, body)| (what, Caller::Tool(TOOL), method, uri, body))
        .collect();
    tried.push((
        "page write, 65-character name",
        Caller::Tool(&long),
        Method::POST,
        "/api/pages".to_string(),
        json!({"title": "Written While Off", "content": "Rust lifetimes keep references valid"}),
    ));

    for (what, caller, method, uri, body) in tried {
        let (status, answer) = send(&f.app, caller, method, &uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}: {answer}");
        let name = match caller {
            Caller::Tool(name) => name,
            _ => unreachable!(),
        };
        assert_eq!(
            answer["error"],
            format!("Agent '{name}' is disabled"),
            "{what}: {answer}"
        );
        assert_eq!(snapshot(&f).await, before, "{what} changed something");
    }
}

#[tokio::test]
async fn a_tool_turned_off_still_reads() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;

    for (method, uri, body) in [
        (Method::GET, format!("/api/pages/{}", f.page), Value::Null),
        (Method::GET, format!("/api/agents/{TOOL}"), Value::Null),
        (
            Method::POST,
            "/api/memory/search".to_string(),
            json!({"query": "rust ownership"}),
        ),
    ] {
        let (status, answer) = send(&f.app, Caller::Tool(TOOL), method.clone(), &uri, body).await;
        assert_eq!(status, StatusCode::OK, "{method} {uri}: {answer}");
    }
}

#[tokio::test]
async fn only_the_person_turns_a_tool_on_and_then_it_changes_things_again() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let other = "other-bot";
    f.db.register_trusted_agent(other).await.unwrap();

    // Another tool that is on cannot flip or rename it either, nor remove it.
    for (method, body) in [
        (Method::PUT, json!({"enabled": true})),
        (Method::PUT, json!({"display_name": "Renamed"})),
        (Method::DELETE, Value::Null),
    ] {
        let (status, answer) = send(
            &f.app,
            Caller::Tool(other),
            method.clone(),
            &format!("/api/agents/{TOOL}"),
            body,
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{method}: {answer}"
        );
        assert!(
            answer["error"]
                .as_str()
                .unwrap_or_default()
                .contains("agent_switch_needs_the_person"),
            "{method}: {answer}"
        );
    }
    let still = f.db.get_agent(TOOL).await.unwrap().unwrap();
    assert!(!still.enabled);
    assert_eq!(still.display_name, None);

    // Each of the person's surfaces turns it off and on, and renames it.
    for surface in [Caller::DesktopApp, Caller::WebPage, Caller::Terminal] {
        for enabled in [false, true] {
            let (status, answer) = send(
                &f.app,
                surface,
                Method::PUT,
                &format!("/api/agents/{TOOL}"),
                json!({"enabled": enabled, "display_name": format!("{surface:?}")}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{surface:?}: {answer}");
            let agent = f.db.get_agent(TOOL).await.unwrap().unwrap();
            assert_eq!(agent.enabled, enabled, "{surface:?}");
            assert_eq!(
                agent.display_name,
                Some(format!("{surface:?}")),
                "{surface:?}"
            );
        }
    }

    // Turned on, the same tool makes every change the off table refused.
    let before = snapshot(&f).await;
    for (what, method, uri, body) in changes(&f).await {
        let (status, answer) = send(&f.app, Caller::Tool(TOOL), method, &uri, body).await;
        assert!(status.is_success(), "{what}: {status} {answer}");
    }
    let after = snapshot(&f).await;
    assert!(before.memory_stands && !after.memory_stands, "forget");
    assert_eq!(after.entities, before.entities + 1, "entity create");
    assert_eq!(after.relations, before.relations + 1, "relation");
    assert_eq!(after.basis, before.basis + 1, "basis mark");
    assert_eq!(after.page_title, "Rust Safety Renamed", "rename");
    assert_ne!(after.page_status, before.page_status, "archive");

    let long = "c".repeat(65);
    f.db.register_agent(&long).await.unwrap();
    let (status, answer) = send(
        &f.app,
        Caller::Tool(&long),
        Method::POST,
        "/api/pages",
        json!({"title": "Written While On", "content": "Rust lifetimes keep references valid"}),
    )
    .await;
    assert!(
        status.is_success(),
        "page write, 65-character name: {status} {answer}"
    );
}
