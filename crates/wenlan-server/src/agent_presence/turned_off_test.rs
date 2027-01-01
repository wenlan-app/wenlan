// SPDX-License-Identifier: Apache-2.0

//! A tool the person turned off gets no answer and changes nothing, and cannot
//! turn itself back on; the person still can, from the app, the web page and
//! the terminal.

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
use wenlan_types::sessions::SessionRef;

use crate::page_routes::create_page_endpoint_tests::DataDirGuard;
use crate::router::AppRouter;
use crate::state::ServerState;

const TOOL: &str = "off-bot";

/// What a tool turned off is told. Only the first sentence takes its name.
fn refusal(name: &str) -> String {
    format!(
        "Agent '{name}' is disabled. Only you can turn it back on, in Wenlan's Settings > Connections or with `wenlan agents edit <name> --enabled true` in your own terminal (`wenlan agents list` shows the names)."
    )
}

struct Fixture {
    app: AppRouter,
    state: crate::state::SharedState,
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
    let state = Arc::new(RwLock::new(state));
    let app = crate::router::build_router(state.clone());
    let [page, other_page] = <[String; 2]>::try_from(pages).unwrap();
    let [from_entity, to_entity] = <[String; 2]>::try_from(entities).unwrap();
    Fixture {
        app,
        state,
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
    /// A tool name sent as these bytes.
    ToolBytes(&'a [u8]),
    /// No tool name in a header: the body's `source_agent`, if any, names it.
    Unnamed,
    /// An AI session's own requests, `x-wenlan-session: <tool>:<id>`, with no
    /// tool name in `x-agent-name`.
    Session(&'a str),
    /// The person's marker and key, on a request that also names an AI session.
    MarkedSession(&'a str),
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
        Caller::ToolBytes(name) => request.header("x-agent-name", name),
        Caller::Unnamed => request,
        Caller::Session(session) => request.header(wenlan_types::SESSION_HEADER, session),
        Caller::MarkedSession(session) => request
            .header(wenlan_types::SESSION_HEADER, session)
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, crate::person_key::test_key()),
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
    observations: usize,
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
        observations: f
            .db
            .get_observations_for_entities(std::slice::from_ref(&f.from_entity), 100)
            .await
            .unwrap()
            .len(),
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
        assert_eq!(answer["error"], refusal(name), "{what}: {answer}");
        assert_eq!(snapshot(&f).await, before, "{what} changed something");
    }
}

#[tokio::test]
async fn a_tool_name_that_cannot_be_read_changes_nothing() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let before = snapshot(&f).await;

    for (what, method, uri, body) in changes(&f).await {
        // Latin-1, not UTF-8.
        let caller = Caller::ToolBytes(b"off-b\xf6t");
        let (status, answer) = send(&f.app, caller, method, &uri, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{what}: {answer}");
        assert_eq!(
            answer["error"], "The tool name in x-agent-name can't be read, so nothing was changed.",
            "{what}: {answer}"
        );
        assert_eq!(snapshot(&f).await, before, "{what} changed something");
    }
}

/// A tool turned off gets no answer either: some reads write down what they
/// saw. The person's app names no tool, so it still reads and turns it on.
#[tokio::test]
async fn a_tool_turned_off_reads_nothing() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let session = format!("{TOOL}:sess-1");
    let reads = [
        (Method::GET, "/api/health".to_string(), Value::Null),
        (Method::GET, "/api/pages".to_string(), Value::Null),
        (Method::GET, "/api/steep/worklist".to_string(), Value::Null),
        (Method::GET, format!("/api/pages/{}", f.page), Value::Null),
        (Method::POST, "/api/brief".to_string(), json!({})),
        (
            Method::POST,
            "/api/memory/search".to_string(),
            json!({"query": "rust ownership"}),
        ),
    ];
    for caller in [
        Caller::Tool(TOOL),
        Caller::Session(&session),
        Caller::MarkedSession(&session),
    ] {
        for (method, uri, body) in reads.clone() {
            let (status, answer) = send(&f.app, caller, method, &uri, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{caller:?} {uri}: {answer}");
        }
    }
    for (method, uri, body) in reads {
        let (status, answer) = send(&f.app, Caller::DesktopApp, method, &uri, body).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "{uri}: {answer}");
    }

    let (status, answer) = send(
        &f.app,
        Caller::DesktopApp,
        Method::PUT,
        &format!("/api/agents/{TOOL}"),
        json!({"enabled": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, answer) = send(
        &f.app,
        Caller::Tool(TOOL),
        Method::GET,
        "/api/pages",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

/// Nor is its handshake taken, which rewrites what Wenlan keeps about the
/// session, whether it sends the session header or names it in the body alone.
#[tokio::test]
async fn a_tool_turned_off_cannot_open_a_session() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let session = format!("{TOOL}:sess-1");
    let id = wenlan_core::db::sessions::session_row_id(&SessionRef::parse(&session).unwrap());

    for caller in [Caller::Session(&session), Caller::Unnamed] {
        let (status, answer) = send(
            &f.app,
            caller,
            Method::POST,
            "/api/sessions",
            json!({"session": session, "title": "Opened while off"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{caller:?}: {answer}");
        assert!(f.db.get_session(&id).await.unwrap().is_none(), "{caller:?}");
    }

    f.db.register_trusted_agent("on-bot").await.unwrap();
    let (status, answer) = send(
        &f.app,
        Caller::Session("on-bot:sess-1"),
        Method::POST,
        "/api/sessions",
        json!({"session": "on-bot:sess-1", "title": "Opened while on"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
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

    // Another tool that is on cannot flip, rename or trust it either, nor
    // remove it.
    for (method, body) in [
        (Method::PUT, json!({"enabled": true})),
        (Method::PUT, json!({"display_name": "Renamed"})),
        (Method::PUT, json!({"trust_level": "review"})),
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
    assert_eq!(still.trust_level, "full");

    // Each of the person's surfaces turns it off and on, and renames it.
    for surface in [Caller::DesktopApp, Caller::WebPage, Caller::Terminal] {
        for enabled in [false, true] {
            let (status, answer) = send(
                &f.app,
                surface,
                Method::PUT,
                &format!("/api/agents/{TOOL}"),
                json!({
                    "enabled": enabled,
                    "display_name": format!("{surface:?}"),
                    "trust_level": if enabled { "full" } else { "review" },
                }),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{surface:?}: {answer}");
            let agent = f.db.get_agent(TOOL).await.unwrap().unwrap();
            assert_eq!(agent.enabled, enabled, "{surface:?}");
            assert_eq!(
                agent.trust_level,
                if enabled { "full" } else { "review" },
                "{surface:?}"
            );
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

/// A request that names the tool only in its body's `source_agent`.
#[tokio::test]
async fn a_tool_turned_off_is_refused_when_only_the_body_names_it() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let on = "on-bot";
    f.db.register_trusted_agent(on).await.unwrap();
    let tried = |agent: &str| {
        vec![
            (
                "relation",
                "/api/memory/relations".to_string(),
                json!({"from_entity": f.from_entity, "to_entity": f.to_entity,
                       "relation_type": "related_to", "source_agent": agent}),
            ),
            (
                "relation kept beside the old one",
                "/api/memory/relations/preserve".to_string(),
                json!({"from_entity": f.to_entity, "to_entity": f.from_entity,
                       "relation_type": "depends_on", "source_memory_id": "mem-off-a",
                       "source_agent": agent}),
            ),
            (
                "observation",
                "/api/memory/observations".to_string(),
                json!({"entity_id": f.from_entity, "content": "Alpha borrows from Beta",
                       "source_agent": agent}),
            ),
            (
                "observation on the entity",
                format!("/api/memory/entities/{}/observations", f.from_entity),
                json!({"content": "Alpha lends to Beta", "source_agent": agent}),
            ),
            (
                "entity",
                "/api/memory/entities".to_string(),
                json!({"name": format!("Gamma from {agent}"), "entity_type": "concept",
                       "source_agent": agent}),
            ),
        ]
    };
    let before = snapshot(&f).await;
    for (what, uri, body) in tried(TOOL) {
        let (status, answer) = send(&f.app, Caller::Unnamed, Method::POST, &uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}: {answer}");
        assert_eq!(answer["error"], refusal(TOOL), "{what}");
        assert_eq!(snapshot(&f).await, before, "{what} changed something");
    }
    // The same requests from a tool that is on go through.
    for (what, uri, body) in tried(on) {
        let (status, answer) = send(&f.app, Caller::Unnamed, Method::POST, &uri, body).await;
        assert!(status.is_success(), "{what}: {status} {answer}");
    }
    let after = snapshot(&f).await;
    assert_eq!(after.relations, before.relations + 2);
    assert_eq!(after.observations, before.observations + 2);
    assert_eq!(after.entities, before.entities + 1);
}

/// An AI session's requests name the tool in `x-wenlan-session` alone, as
/// `wenlan` does in a terminal an AI tool opened.
#[tokio::test]
async fn an_ai_session_of_a_tool_turned_off_changes_nothing() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let before = snapshot(&f).await;
    let session = format!("{TOOL}:sess-1");
    for (what, method, uri, body) in changes(&f).await {
        let (status, answer) = send(&f.app, Caller::Session(&session), method, &uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}: {answer}");
        assert_eq!(answer["error"], refusal(TOOL), "{what}");
        assert_eq!(snapshot(&f).await, before, "{what} changed something");
    }
    // A session of a tool that is on still writes.
    f.db.register_trusted_agent("on-bot").await.unwrap();
    let (status, answer) = send(
        &f.app,
        Caller::Session("on-bot:sess-1"),
        Method::POST,
        "/api/memory/entities",
        json!({"name": "Gamma", "entity_type": "concept"}),
    )
    .await;
    assert!(status.is_success(), "{status} {answer}");
}

/// The person's marker does not lift the refusal: a request that also names a
/// tool turned off, here by its AI session, changes nothing, turning that tool
/// back on included.
#[tokio::test]
async fn the_persons_marker_does_not_let_a_tool_turned_off_change_anything() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let before = snapshot(&f).await;
    let session = format!("{TOOL}:sess-1");
    let mut table = changes(&f).await;
    table.push((
        "turning itself on",
        Method::PUT,
        format!("/api/agents/{TOOL}"),
        json!({"enabled": true}),
    ));
    for (what, method, uri, body) in table {
        let caller = Caller::MarkedSession(&session);
        let (status, answer) = send(&f.app, caller, method, &uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}: {answer}");
        assert_eq!(snapshot(&f).await, before, "{what} changed something");
    }
}

/// A tool picks its own name, so neither that name nor a stored one goes into
/// the command the person may paste.
#[tokio::test]
async fn the_command_in_the_refusal_is_the_same_whatever_a_tool_calls_itself() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let shell = "codex-x;id;:";
    f.db.register_trusted_agent(shell).await.unwrap();
    f.db.update_agent(shell, None, None, Some(false), None, None)
        .await
        .unwrap();
    for name in [shell, "codex-mcp-client", TOOL] {
        let (status, answer) = send(
            &f.app,
            Caller::Tool(name),
            Method::POST,
            "/api/memory/entities",
            json!({"name": "Gamma", "entity_type": "concept"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{name}: {answer}");
        assert_eq!(answer["error"], refusal(name));
    }
}

/// Another name of a tool turned off is that tool.
#[tokio::test]
async fn another_name_of_a_tool_turned_off_changes_nothing() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    f.db.register_trusted_agent("codex").await.unwrap();
    f.db.update_agent("codex", None, None, Some(false), None, None)
        .await
        .unwrap();
    let before = snapshot(&f).await;
    let alias = "codex-mcp-client";
    for (what, method, uri, body) in changes(&f).await {
        let (status, answer) = send(&f.app, Caller::Tool(alias), method, &uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}: {answer}");
        assert_eq!(answer["error"], refusal(alias));
        assert_eq!(snapshot(&f).await, before, "{what} changed something");
    }
    assert!(f.db.get_agent(alias).await.unwrap().is_none());

    // A name that only starts with the same letters, and a teammate's Codex,
    // are other tools.
    for (name, entity) in [("codexicon", "Gamma"), ("codex@team.m1", "Delta")] {
        let (status, answer) = send(
            &f.app,
            Caller::Tool(name),
            Method::POST,
            "/api/memory/entities",
            json!({"name": entity, "entity_type": "concept"}),
        )
        .await;
        assert!(status.is_success(), "{name}: {status} {answer}");
    }
}

/// The WebSocket's ingest is a write too, also on a socket the tool opened
/// before it was turned off.
#[tokio::test]
async fn a_tool_turned_off_cannot_ingest_over_the_websocket() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = f.app.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, app.into_make_service())
            .await
            .unwrap();
    });

    let ingest = |source_id: &str| {
        json!({"type": "ingest", "data": {"source": "memory", "source_id": source_id,
               "title": "Sent over the socket", "content": "Rust traits describe shared behaviour"}})
        .to_string()
    };
    let mut answers = Vec::new();
    let turns = [(Some(TOOL), "ws-off"), (None, "ws-new"), (None, "ws-new")];
    for (name, source_id) in turns {
        let mut request = format!("ws://{address}/ws/updates")
            .into_client_request()
            .unwrap();
        if let Some(name) = name {
            request
                .headers_mut()
                .insert("x-agent-name", name.parse().unwrap());
        }
        if name.is_some() {
            assert!(tokio_tungstenite::connect_async(request.clone())
                .await
                .is_err());
            f.db.update_agent(TOOL, None, None, Some(true), None, None)
                .await
                .unwrap();
        }
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        f.db.update_agent(TOOL, None, None, Some(false), None, None)
            .await
            .unwrap();
        socket
            .send(Message::Text(ingest(source_id).into()))
            .await
            .unwrap();
        let answer = tokio::time::timeout(std::time::Duration::from_secs(30), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        answers.push(serde_json::from_str::<Value>(answer.to_text().unwrap()).unwrap());
        socket.close(None).await.unwrap();
    }
    server.abort();

    assert_eq!(answers[0]["type"], "error", "{}", answers[0]);
    assert!(
        answers[0]["message"]
            .as_str()
            .unwrap_or_default()
            .contains(&refusal(TOOL)),
        "{}",
        answers[0]
    );
    assert!(!f.db.memory_stands("ws-off").await.unwrap());
    assert_eq!(answers[1]["type"], "ingest_complete", "{}", answers[1]);
    // Saving under that id again would replace its words (UX-WHO-17).
    assert_eq!(answers[2]["type"], "error", "{}", answers[2]);
    assert!(answers[2].to_string().contains("needs_the_person"));
}

/// The chat checks name their session in the body, and that counts too.
#[tokio::test]
async fn a_tool_turned_off_gets_no_chat_check_for_the_session_in_its_body() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let session = format!("{TOOL}:sess-1");
    for (uri, body) in [
        (
            "/api/check",
            json!({"reply": "Let us switch databases.", "session": session}),
        ),
        (
            "/api/check/context",
            json!({"prompt": "Should we switch databases?", "session": session}),
        ),
    ] {
        let (status, answer) = send(&f.app, Caller::Unnamed, Method::POST, uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {answer}");
        assert_eq!(answer["error"], refusal(TOOL));
    }
}

/// Turning a tool off closes the sockets it already has open, and no other.
#[tokio::test]
async fn turning_a_tool_off_closes_its_open_websockets() {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    f.db.update_agent(TOOL, None, None, Some(true), None, None)
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = f.app.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, app.into_make_service())
            .await
            .unwrap();
    });
    let subscribe = json!({"type": "subscribe", "channels": ["index_progress"]}).to_string();
    let wait = std::time::Duration::from_secs(30);
    let mut sockets = Vec::new();
    for name in [TOOL, "on-bot"] {
        let mut request = format!("ws://{address}/ws/updates")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("x-agent-name", name.parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        socket
            .send(Message::Text(subscribe.clone().into()))
            .await
            .unwrap();
        tokio::time::timeout(wait, socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        sockets.push(socket);
    }

    let (status, answer) = send(
        &f.app,
        Caller::DesktopApp,
        Method::PUT,
        &format!("/api/agents/{TOOL}"),
        json!({"enabled": false}),
    )
    .await;
    assert!(status.is_success(), "{status} {answer}");

    let closed = tokio::time::timeout(wait, sockets[0].next())
        .await
        .expect("the socket is closed");
    assert!(
        matches!(closed, None | Some(Ok(Message::Close(_)))),
        "{closed:?}"
    );
    sockets[1]
        .send(Message::Text(subscribe.into()))
        .await
        .unwrap();
    let answer = tokio::time::timeout(wait, sockets[1].next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(
        answer.to_text().unwrap().contains("index_progress"),
        "{answer:?}"
    );
    server.abort();
}

/// Trust decides whether a tool's replacements wait for the person, so a
/// tool may not set its own.
#[tokio::test]
async fn only_the_person_sets_how_far_a_tool_is_trusted() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let tool = "on-bot";
    f.db.register_trusted_agent(tool).await.unwrap();
    f.db.update_agent(tool, None, None, None, Some("review"), None)
        .await
        .unwrap();
    let (status, answer) = send(
        &f.app,
        Caller::Tool(tool),
        Method::PUT,
        &format!("/api/agents/{tool}"),
        json!({"trust_level": "full"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(
        answer["error"]
            .as_str()
            .unwrap_or_default()
            .contains("agent_switch_needs_the_person"),
        "{answer}"
    );
    assert_eq!(
        f.db.get_agent(tool).await.unwrap().unwrap().trust_level,
        "review"
    );

    let (status, answer) = send(
        &f.app,
        Caller::Terminal,
        Method::PUT,
        &format!("/api/agents/{tool}"),
        json!({"trust_level": "full"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        f.db.get_agent(tool).await.unwrap().unwrap().trust_level,
        "full"
    );
}

/// Connecting a tool is what trusts one nobody has set yet. Connecting it
/// again, as the plugin does at the start of every session, never changes a
/// level the person chose, and never turns a tool back on.
#[tokio::test]
async fn connecting_a_tool_again_keeps_the_level_the_person_set() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    for (tool, trust) in [("review-bot", "review"), ("search-bot", "unknown")] {
        f.db.register_trusted_agent(tool).await.unwrap();
        f.db.update_agent(tool, None, None, None, Some(trust), None)
            .await
            .unwrap();
    }
    let level = |tool: &'static str| {
        let db = f.db.clone();
        async move {
            let agent = db.get_agent(tool).await.unwrap().unwrap();
            (agent.trust_level, agent.enabled)
        }
    };
    for tool in ["review-bot", "search-bot", TOOL] {
        let before = level(tool).await;
        for caller in [Caller::Unnamed, Caller::Tool(tool)] {
            send(
                &f.app,
                caller,
                Method::POST,
                "/api/agents",
                json!({"name": tool}),
            )
            .await;
            assert_eq!(level(tool).await, before, "{tool} from {caller:?}");
        }
    }
    assert_eq!(level("review-bot").await, ("review".to_string(), true));
    assert_eq!(level("search-bot").await, ("unknown".to_string(), true));
    assert!(!level(TOOL).await.1, "the tool stays off");
}

/// While a repair holds the writer, the repair-only router answers; a tool
/// turned off may not apply or cancel a repair there either.
#[tokio::test]
async fn the_repair_only_router_refuses_a_tool_turned_off_too() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    f.db.register_trusted_agent("on-bot").await.unwrap();
    let repair = crate::router::build_repair_router(f.state.clone());
    let (status, answer) = send(
        &repair,
        Caller::Tool(TOOL),
        Method::POST,
        "/api/repairs/apply",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["error"], refusal(TOOL));
    let (status, answer) = send(
        &repair,
        Caller::Tool("on-bot"),
        Method::POST,
        "/api/repairs/apply",
        json!({}),
    )
    .await;
    assert_ne!(status, StatusCode::FORBIDDEN, "{answer}");
}

/// When nobody can tell whether the tool is on, its change waits.
#[tokio::test]
async fn a_change_is_refused_when_nobody_can_tell_whether_the_tool_is_on() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let before = f.db.count_entities().await.unwrap();
    let side = libsql::Builder::new_local(f._tmp.path().join("origin_memory.db"))
        .build()
        .await
        .unwrap()
        .connect()
        .unwrap();
    side.execute(
        "ALTER TABLE agent_connections RENAME TO agent_connections_away",
        (),
    )
    .await
    .unwrap();
    let (status, answer) = send(
        &f.app,
        Caller::Tool("on-bot"),
        Method::POST,
        "/api/memory/entities",
        json!({"name": "Gamma", "entity_type": "concept"}),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
    assert!(
        answer["error"]
            .as_str()
            .unwrap_or_default()
            .contains("could not tell whether the tool 'on-bot' is turned off"),
        "{answer}"
    );
    side.execute(
        "ALTER TABLE agent_connections_away RENAME TO agent_connections",
        (),
    )
    .await
    .unwrap();
    assert_eq!(f.db.count_entities().await.unwrap(), before);
}

/// A call the team gate forwards: its secret, the Space, and either a
/// member's AI tool (`<tool>@team.<member>`) or the member in person.
async fn send_forwarded(
    app: &AppRouter,
    tool: Option<&str>,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .header(crate::space_header::HEADER_NAME, "Design")
        .header(
            crate::team_actor::SECRET_HEADER,
            crate::team_actor::secret(),
        );
    request = match tool {
        Some(tool) => request.header("x-agent-name", tool),
        None => request
            .header(crate::team_actor::KIND_HEADER, "person")
            .header(crate::team_actor::MEMBER_HEADER, "m1"),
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

#[tokio::test]
async fn a_tool_turned_off_cannot_write_a_team_page() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let off = "off-bot@team.m1";
    let on = "on-bot@team.m1";
    f.db.register_trusted_agent(off).await.unwrap();
    f.db.update_agent(off, None, None, Some(false), None, None)
        .await
        .unwrap();
    f.db.create_space("Design", None, false).await.unwrap();
    let page = wenlan_core::post_write::create_page_with_floor(
        &f.db,
        CreateConceptRequest {
            title: "Team Rust Notes".to_string(),
            content: "Notes the team keeps together.".to_string(),
            summary: None,
            entity_id: None,
            space: Some("Design".into()).into(),
            source_memory_ids: Vec::new(),
            creation_kind: Some("authored".to_string()),
            workspace: Some("Design".to_string()),
        },
        "host",
        None,
        1,
    )
    .await
    .unwrap();
    let title = |db: Arc<MemoryDB>, id: String| async move {
        db.get_page(&id).await.unwrap().unwrap().title
    };
    let rename = |to: &str, version: i64| json!({"title": to, "expected_version": version});
    let version = || async { f.db.get_page(&page.id).await.unwrap().unwrap().version };
    let pages_before = f.db.count_active_pages().await.unwrap();

    let uri = format!("/api/pages/{}/rename", page.id);
    let (status, answer) = send_forwarded(
        &f.app,
        Some(off),
        Method::POST,
        &uri,
        rename("Renamed While Off", version().await),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["error"], refusal(off));
    let (status, answer) = send_forwarded(
        &f.app,
        Some(off),
        Method::POST,
        "/api/pages",
        json!({"title": "Team Page While Off", "content": "Rust lifetimes keep references valid"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(
        title(f.db.clone(), page.id.clone()).await,
        "Team Rust Notes"
    );
    assert_eq!(f.db.count_active_pages().await.unwrap(), pages_before);

    // The team's own forwarded writes still go through: a member's tool that
    // is on, and the member in person.
    let (status, answer) = send_forwarded(
        &f.app,
        Some(on),
        Method::POST,
        &uri,
        rename("Team Rust Notes By Tool", version().await),
    )
    .await;
    assert!(status.is_success(), "{status}: {answer}");
    assert_eq!(
        title(f.db.clone(), page.id.clone()).await,
        "Team Rust Notes By Tool"
    );
    let (status, answer) = send_forwarded(
        &f.app,
        None,
        Method::POST,
        &uri,
        rename("Team Rust Notes By Member", version().await),
    )
    .await;
    assert!(status.is_success(), "{status}: {answer}");
    assert_eq!(
        title(f.db.clone(), page.id.clone()).await,
        "Team Rust Notes By Member"
    );

    // And the person.
    let (status, answer) = send(
        &f.app,
        Caller::DesktopApp,
        Method::POST,
        &uri,
        rename("Team Rust Notes By You", version().await),
    )
    .await;
    assert!(status.is_success(), "{status}: {answer}");
    assert_eq!(
        title(f.db.clone(), page.id.clone()).await,
        "Team Rust Notes By You"
    );
}

/// A tool turned off and named only in the body learns nothing from a save,
/// not even that the same memory is already kept.
#[tokio::test]
async fn a_tool_turned_off_does_not_learn_that_a_memory_is_kept() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let _env = DataDirGuard::new();
    let f = fixture().await;
    let body = |agent: &str| {
        json!({"content": "Rust ownership and borrowing keep references valid",
               "memory_type": "fact", "source_agent": agent})
    };
    let (status, answer) = send(
        &f.app,
        Caller::DesktopApp,
        Method::POST,
        "/api/memory/store",
        body(""),
    )
    .await;
    // The same save from the person is a duplicate, so the tool's would be too.
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(
        answer["error"]
            .as_str()
            .unwrap_or("")
            .starts_with("Duplicate"),
        "{answer}"
    );
    let (status, answer) = send(
        &f.app,
        Caller::Unnamed,
        Method::POST,
        "/api/memory/store",
        body(TOOL),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["error"], refusal(TOOL));
}
