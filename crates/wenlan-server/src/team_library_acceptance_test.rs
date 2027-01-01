// SPDX-License-Identifier: Apache-2.0
//! Step 4 acceptance against the authenticated team router and real MCP service.

use super::*;
use serde_json::{json, Value};

const ORIGIN: &str = "https://team.example.com";
const LIBRARY: &str = "/team/v1/library";
const PRIVATE: &str = "orchid-local-only";
const PUBLIC: &str = "orchid-team-note";
const RESTRICTED: &str = "orchid-restricted-note";

async fn profiles() -> (Fixture, Arc<wenlan_core::db::MemoryDB>) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.scratch/step4/acceptance");
    std::fs::create_dir_all(&root).unwrap();
    let run = tempfile::tempdir_in(root).unwrap();
    for profile in ["host", "writer", "reader", "outsider"] {
        let profile = run.path().join(profile);
        let pages = profile.join("pages");
        std::fs::create_dir_all(&pages).unwrap();
        std::fs::write(
            profile.join("config.json"),
            json!({"knowledge_path":pages}).to_string(),
        )
        .unwrap();
    }
    let mut f = fixture_in_profile(run, "host");
    f.state.library = Some(library::Host::new(&f.state.team_path, true));
    team::set_url(&f.state.team_path, Some(ORIGIN)).unwrap();
    let mut settings: Value =
        serde_json::from_slice(&std::fs::read(&f.state.team_path).unwrap()).unwrap();
    for m in settings["members"].as_array_mut().unwrap() {
        if m["id"] == f.writer.0.id {
            m["library_access"] = json!("write");
        }
        if m["id"] == f.reader.0.id {
            m["library_access"] = json!("read");
            m["spaces"] = json!({});
        }
    }
    std::fs::write(&f.state.team_path, serde_json::to_vec(&settings).unwrap()).unwrap();
    with_daemon(f).await
}

async fn browser(
    f: &Fixture,
    cookie: &str,
    method: Method,
    path: &str,
    data: Value,
) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::COOKIE, format!("__Host-wenlan-session={cookie}"))
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(data.to_string()))
        .unwrap();
    let response = team_router(f.state.clone()).oneshot(req).await.unwrap();
    let status = response.status();
    let body = response_text(response).await;
    (
        status,
        serde_json::from_str(&body).unwrap_or(Value::String(body)),
    )
}

async fn preview(f: &Fixture, cookie: &str, draft: Value) -> Value {
    let (status, body) = browser(
        f,
        cookie,
        Method::POST,
        &format!("{LIBRARY}/preview"),
        draft,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

async fn confirm(f: &Fixture, cookie: &str, preview: &Value) -> (StatusCode, Value) {
    browser(
        f,
        cookie,
        Method::POST,
        &format!("{LIBRARY}/publish"),
        json!({"preview_id": preview["id"]}),
    )
    .await
}

async fn publish(f: &Fixture, cookie: &str, draft: Value) -> Value {
    let p = preview(f, cookie, draft).await;
    let (status, body) = confirm(f, cookie, &p).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn page(body: &str, space_id: Option<&str>) -> Value {
    json!({"kind":"page","title":"Release decision","body":body,"space_id":space_id})
}

async fn read(f: &Fixture, key: &str, path: &str) -> (StatusCode, String) {
    let (status, bytes) = call(&f.state, Method::GET, path, Some(key), vec![]).await;
    (status, String::from_utf8(bytes).unwrap())
}

async fn rpc(
    f: &Fixture,
    key: &str,
    path: &str,
    session: Option<&str>,
    message: Value,
) -> Response {
    let mut request = Request::post(path)
        .header(header::HOST, "team.example.com")
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(session) = session {
        request = request
            .header("mcp-session-id", session)
            .header("mcp-protocol-version", "2025-06-18");
    }
    team_router(f.state.clone())
        .oneshot(request.body(Body::from(message.to_string())).unwrap())
        .await
        .unwrap()
}

async fn initialize(f: &Fixture, key: &str, path: &str) -> String {
    let response = rpc(
        f,
        key,
        path,
        None,
        json!({
            "jsonrpc":"2.0", "id":1, "method":"initialize",
            "params":{"protocolVersion":"2025-06-18","capabilities":{},
                      "clientInfo":{"name":"step4-acceptance","version":"1"}}
        }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = response.headers()["mcp-session-id"]
        .to_str()
        .unwrap()
        .to_owned();
    drop(response_text(response).await);
    let response = rpc(
        f,
        key,
        path,
        Some(&session),
        json!({"jsonrpc":"2.0", "method":"notifications/initialized"}),
    )
    .await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    session
}

async fn tool(f: &Fixture, key: &str, path: &str, session: &str, name: &str, args: Value) -> Value {
    let response = rpc(
        f,
        key,
        path,
        Some(session),
        json!({
            "jsonrpc":"2.0", "id":2, "method":"tools/call",
            "params":{"name":name,"arguments":args}
        }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_text(response).await;
    let data = body
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .find(|data| !data.trim().is_empty())
        .unwrap_or(&body);
    serde_json::from_str(data).unwrap()
}

async fn seed(db: &wenlan_core::db::MemoryDB, id: &str, body: &str) {
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: "Private title".into(),
        content: body.into(),
        confirmed: Some(true),
        ..Default::default()
    }])
    .await
    .unwrap();
}

#[tokio::test]
async fn step4_mcp_reads_apply_grants_before_retrieval() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (mut f, db) = profiles().await;
    let personal_requests = Arc::new(AtomicUsize::new(0));
    let counter = personal_requests.clone();
    f.state.in_process_daemon = Some(crate::router::AppRouter::from_test_router(
        axum::Router::new().fallback(move || async move {
            counter.fetch_add(1, Ordering::SeqCst);
            StatusCode::INTERNAL_SERVER_ERROR
        }),
    ));
    seed(&db, "host-personal-id", PRIVATE).await;
    let writer = f.state.sessions.create_fresh(&f.writer.0.id).unwrap();
    let mut draft = page(PUBLIC, None);
    draft["brief"] = json!(true);
    draft["private_source"] = json!(true);
    let published = publish(&f, &writer, draft).await;
    let id = published["item_id"].as_str().unwrap();
    publish(&f, &writer, page(RESTRICTED, Some("design"))).await;
    let (owner, _) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let owner_session = f.state.sessions.create_fresh(&owner.id).unwrap();
    let (status, group) = browser(
        &f,
        &owner_session,
        Method::POST,
        &format!("{LIBRARY}/spaces"),
        json!({"name":"Roadmap"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ordinary = publish(
        &f,
        &writer,
        page("A team-wide decision", group["id"].as_str()),
    )
    .await;
    let ordinary_url = format!("{LIBRARY}/pages/{}", ordinary["item_id"].as_str().unwrap());
    assert_eq!(read(&f, &f.reader.1, &ordinary_url).await.0, StatusCode::OK);

    let session = initialize(&f, &f.reader.1, "/mcp").await;
    for (name, args, marker) in [
        ("recall", json!({"topic":"orchid"}), PUBLIC),
        ("brief", json!({"topic":"orchid"}), PUBLIC),
        ("list_pages", json!({}), "Release decision"),
        ("read_page", json!({"page_id":id}), PUBLIC),
        ("get_page_sources", json!({"page_id":id}), "private source"),
    ] {
        let value = tool(&f, &f.reader.1, "/mcp", &session, name, args).await;
        let result = &value["result"];
        assert_ne!(result["isError"], true, "{name}: {value}");
        let blob = result["structuredContent"].to_string();
        assert!(blob.contains(marker), "{name}: {value}");
        assert!(
            !blob.contains(PRIVATE) && !blob.contains(RESTRICTED),
            "{blob}"
        );
        if name == "read_page" {
            assert!(
                blob.contains("publisher") && blob.contains(&f.writer.0.id),
                "{blob}"
            );
            assert!(
                blob.contains("revision") && blob.contains("human"),
                "{blob}"
            );
        }
    }
    let miss = tool(
        &f,
        &f.reader.1,
        "/mcp",
        &session,
        "recall",
        json!({"topic":PRIVATE}),
    )
    .await;
    assert_eq!(miss["result"]["structuredContent"]["memories"], json!([]));
    assert_eq!(miss["result"]["structuredContent"]["pages"], json!([]));
    assert_eq!(personal_requests.load(Ordering::SeqCst), 0);

    let (guest, key) = team::invite_with_key(
        &f.state.team_path,
        "Guest",
        &[TeamSpaceAccess {
            space: "Design".into(),
            access: TeamAccess::Read,
            id: None,
        }],
    )
    .unwrap();
    assert_ne!(guest.id, f.reader.0.id);
    let session = initialize(&f, &key, "/mcp/Design").await;
    let reply = tool(
        &f,
        &key,
        "/mcp/Design",
        &session,
        "recall",
        json!({"topic":"orchid"}),
    )
    .await;
    assert!(reply.to_string().contains(RESTRICTED) && !reply.to_string().contains(PUBLIC));
    let (status, issued) = browser(
        &f,
        &writer,
        Method::POST,
        &format!("{LIBRARY}/tool-keys"),
        json!({"name":"Narrow connector","space_id":"design"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let pinned_key = issued["key"].as_str().unwrap();
    let pinned = initialize(&f, pinned_key, "/mcp").await;
    let result = tool(
        &f,
        pinned_key,
        "/mcp",
        &pinned,
        "recall",
        json!({"query":"orchid"}),
    )
    .await;
    assert!(result.to_string().contains(RESTRICTED) && !result.to_string().contains(PUBLIC));
    assert_eq!(
        read(&f, pinned_key, &format!("{LIBRARY}/pages/{id}"))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        read(&f, &key, &format!("{LIBRARY}/pages/{id}")).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(read(&f, &key, &ordinary_url).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        read(&f, &f.outsider.1, &format!("{LIBRARY}/pages/{id}"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read(&f, "invalid-outsider-key", &format!("{LIBRARY}/pages/{id}"))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn step4_review_publishes_only_approved_snapshot_and_retries_once() {
    let (f, _) = profiles().await;
    let local = wenlan_core::db::MemoryDB::new(
        &f._dir.path().join("writer"),
        Arc::new(wenlan_core::events::NoopEmitter),
    )
    .await
    .unwrap();
    seed(&local, "writer-approved-id", "raw orchid budget 173").await;
    seed(&local, "writer-declined-id", "declined private quote").await;
    let cookie = f.state.sessions.create_fresh(&f.writer.0.id).unwrap();
    let mut draft = page(PUBLIC, None);
    draft["memories"] = json!([{"title":"Approved note","body":"approved redacted orchid"}]);
    draft["private_source"] = json!(true);
    let p = preview(&f, &cookie, draft).await;
    assert_eq!(p["draft"]["body"], PUBLIC);
    assert!(p["audience"]["now"].to_string().contains(&f.reader.0.id));
    assert!(!p["audience"]["later"].as_str().unwrap().is_empty());
    let (status, receipt) = confirm(&f, &cookie, &p).await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    assert_eq!(confirm(&f, &cookie, &p).await, (status, receipt.clone()));
    assert_eq!(receipt["memory_ids"].as_array().unwrap().len(), 1);
    let id = receipt["item_id"].as_str().unwrap();
    local
        .update_memory("writer-approved-id", "edited original")
        .await
        .unwrap();

    let (status, sources) = read(&f, &f.reader.1, &format!("{LIBRARY}/pages/{id}/sources")).await;
    assert_eq!(status, StatusCode::OK);
    let list: Value = serde_json::from_str(&sources).unwrap();
    assert_eq!(list["sources"].as_array().unwrap().len(), 2);
    assert!(sources.contains("approved redacted orchid") && sources.contains("private source"));
    let mcp = initialize(&f, &f.reader.1, "/mcp").await;
    let result = tool(
        &f,
        &f.reader.1,
        "/mcp",
        &mcp,
        "recall",
        json!({"query":"orchid"}),
    )
    .await;
    let memories = result["result"]["structuredContent"]["memories"]
        .as_array()
        .unwrap();
    assert_eq!(memories.len(), 1);
    assert_eq!(memories[0]["body"], "approved redacted orchid");
    for suffix in ["", "/sources", "/history", "/file"] {
        let (status, body) = read(&f, &f.reader.1, &format!("{LIBRARY}/pages/{id}{suffix}")).await;
        assert_eq!(status, StatusCode::OK, "{suffix}: {body}");
        for forbidden in [
            "raw orchid budget",
            "declined private",
            "writer-approved-id",
            "writer-declined-id",
            "edited original",
        ] {
            assert!(
                !body.contains(forbidden),
                "{suffix} exposed {forbidden}: {body}"
            );
        }
    }

    // A host's terminal review also checks the personal original again,
    // before it can create any team copy or save a personal receipt.
    use wenlan_types::team_library::{TeamOriginal, TeamTerminalAction, TeamTerminalReply};
    // Without an owner (a team started here before 0.22.8) the terminal is
    // refused; the owner recorded when the team starts here can publish.
    let host = f.state.library.as_ref().unwrap();
    assert!(!team::has_owner(&f.state.team_path).unwrap());
    assert!(matches!(
        library::terminal_action(
            host,
            &f.state,
            &local,
            TeamTerminalAction::Withdraw {
                item_id: "none".into()
            },
        )
        .await,
        Err(wenlan_core::team_library::LibraryError::Denied)
    ));
    team::ensure_owner(&f.state.team_path, "Host").unwrap();
    let original = local
        .get_memory_detail("writer-approved-id")
        .await
        .unwrap()
        .unwrap();
    let draft = serde_json::from_value(json!({
        "kind":"memory","title":"Terminal snap","body":"approved terminal text"
    }))
    .unwrap();
    let reply = library::terminal_action(
        host,
        &f.state,
        &local,
        TeamTerminalAction::Preview {
            draft,
            originals: vec![TeamOriginal {
                kind: wenlan_types::team_library::TeamItemKind::Memory,
                id: original.source_id,
                revision: original.version,
            }],
        },
    )
    .await
    .unwrap();
    let TeamTerminalReply::Preview { preview } = reply else {
        panic!("expected terminal preview");
    };
    local
        .update_memory("writer-approved-id", "changed during review")
        .await
        .unwrap();
    assert!(matches!(
        library::terminal_action(
            host,
            &f.state,
            &local,
            TeamTerminalAction::Publish {
                preview_id: preview.id
            },
        )
        .await,
        Err(wenlan_core::team_library::LibraryError::Conflict(_))
    ));
    assert!(
        !read(&f, &f.reader.1, &format!("{LIBRARY}/recall?topic=terminal"))
            .await
            .1
            .contains("approved terminal text")
    );
}

/// `grant` gives a guest limited to some Spaces the whole team. The owner has
/// fixed access: refused with a reason and a 422, not a bare 503.
#[tokio::test]
async fn granting_a_guest_opens_the_team_and_granting_the_owner_is_refused() {
    use wenlan_types::team_library::TeamTerminalAction;
    let (f, _) = profiles().await;
    let local = wenlan_core::db::MemoryDB::new(
        &f._dir.path().join("writer"),
        Arc::new(wenlan_core::events::NoopEmitter),
    )
    .await
    .unwrap();
    let owner = team::ensure_owner(&f.state.team_path, "Host").unwrap();
    let (guest, _) = team::invite_with_key(
        &f.state.team_path,
        "Guest",
        &[wenlan_types::team::TeamSpaceAccess {
            space: "Design".into(),
            access: TeamAccess::Read,
            id: None,
        }],
    )
    .unwrap();
    let host = f.state.library.as_ref().unwrap();
    let grant = |member_id| TeamTerminalAction::SetGrant {
        member_id,
        access: Some(TeamAccess::Write),
    };
    library::terminal_action(host, &f.state, &local, grant(guest.id.clone()))
        .await
        .unwrap();
    let guest = team::member_by_id(&f.state.team_path, &guest.id).unwrap();
    assert_eq!(guest.unwrap().library_access(), Some(TeamAccess::Write));
    let error = library::terminal_action(host, &f.state, &local, grant(owner.id))
        .await
        .unwrap_err();
    use axum::response::IntoResponse;
    let response = library::failure(error).into_response();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn step4_human_write_recheck_forget_and_withdraw() {
    let (mut f, _) = profiles().await;
    let cookie = f.state.sessions.create_fresh(&f.writer.0.id).unwrap();
    let read_cookie = f.state.sessions.create_fresh(&f.reader.0.id).unwrap();
    let mut draft = page(PUBLIC, Some("design"));
    draft["memories"] = json!([{"title":"No partial write","body":"partially committed source"}]);
    let p = preview(&f, &cookie, draft.clone()).await;
    let uri = format!("{LIBRARY}/publish");
    let (status, _) = call(
        &f.state,
        Method::POST,
        &uri,
        Some(&f.writer.1),
        json!({"preview_id":p["id"]}).to_string().into_bytes(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        browser(
            &f,
            &read_cookie,
            Method::POST,
            &format!("{LIBRARY}/preview"),
            page(PUBLIC, None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    team::update_member(&f.state.team_path, &f.writer.0.id, None, Some(&[]), false).unwrap();
    assert_eq!(confirm(&f, &cookie, &p).await.0, StatusCode::FORBIDDEN);
    let (status, pages) = read(&f, &f.writer.1, &format!("{LIBRARY}/pages")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&pages).unwrap()["pages"],
        json!([])
    );
    assert!(!read(
        &f,
        &f.writer.1,
        &format!("{LIBRARY}/recall?topic=partially")
    )
    .await
    .1
    .contains("partially committed source"));

    let local = wenlan_core::db::MemoryDB::new(
        &f._dir.path().join("writer"),
        Arc::new(wenlan_core::events::NoopEmitter),
    )
    .await
    .unwrap();
    seed(
        &local,
        "private-original",
        "private original remains personal",
    )
    .await;
    seed(&local, "another-original", "another private original").await;
    let mut draft = page(PUBLIC, None);
    draft["memories"] = json!([{"title":"Reviewed snapshot","body":"reviewed orchid"},
                               {"title":"Other snapshot","body":"other review"}]);
    let receipt = publish(&f, &cookie, draft).await;
    let id = receipt["item_id"].as_str().unwrap();
    let memory = receipt["memory_ids"][0].as_str().unwrap();
    local
        .forget_memory("private-original", "person", "acceptance")
        .await
        .unwrap();
    let sources = format!("{LIBRARY}/pages/{id}/sources");
    assert!(read(&f, &f.reader.1, &sources)
        .await
        .1
        .contains("reviewed orchid"));
    f.state.library = Some(library::Host::new(&f.state.team_path, false));
    assert_eq!(
        read(&f, &f.reader.1, &format!("{LIBRARY}/memories/{memory}"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert!(!read(&f, &f.reader.1, &sources)
        .await
        .1
        .contains("reviewed orchid"));
    assert_eq!(
        browser(
            &f,
            &cookie,
            Method::POST,
            &format!("{LIBRARY}/withdraw/{memory}"),
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    f.state.library = Some(library::Host::new(&f.state.team_path, true));
    let blob = read(&f, &f.reader.1, &sources).await.1;
    assert!(blob.contains("private source") && !blob.contains("reviewed orchid"));
    assert!(local
        .get_memory_detail("another-original")
        .await
        .unwrap()
        .is_some());

    let edit = preview(
        &f,
        &cookie,
        json!({
            "kind":"page","title":"Release decision","body":"offline edit",
            "item_id":id,"expected_revision":1
        }),
    )
    .await;
    assert_eq!(
        browser(
            &f,
            &cookie,
            Method::POST,
            &format!("{LIBRARY}/withdraw/{id}"),
            Value::Null
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(confirm(&f, &cookie, &edit).await.0, StatusCode::CONFLICT);
    f.state.library = Some(library::Host::new(&f.state.team_path, true));
    let replay = browser(
        &f,
        &cookie,
        Method::POST,
        &format!("{LIBRARY}/preview"),
        edit["draft"].clone(),
    )
    .await;
    assert_eq!(replay.0, StatusCode::CONFLICT);
    assert!(
        replay.1.to_string().contains("The item is unavailable"),
        "{replay:?}"
    );
    for suffix in ["", "/file", "/history", "/sources"] {
        assert_eq!(
            read(&f, &f.reader.1, &format!("{LIBRARY}/pages/{id}{suffix}"))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }

    let session = initialize(&f, &f.reader.1, "/mcp").await;
    team::remove_member(&f.state.team_path, &f.reader.0.id).unwrap();
    assert_eq!(
        browser(&f, &read_cookie, Method::GET, &sources, Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let reply = rpc(
        &f,
        &f.reader.1,
        "/mcp",
        Some(&session),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}),
    )
    .await;
    assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
}

/// Sending a page again takes back the line that was removed and the memory
/// that was unticked, also from the older versions other members can reach.
#[tokio::test]
async fn sending_again_takes_back_the_old_line_and_the_unticked_memory() {
    let (f, _) = profiles().await;
    let cookie = f.state.sessions.create_fresh(&f.writer.0.id).unwrap();
    let mut draft = page("Public line. ZOLDLINE.", None);
    draft["memories"] = json!([{"title":"One","body":"ZMEMONE"}, {"title":"Two","body":"ZMEMTWO"}]);
    let receipt = publish(&f, &cookie, draft.clone()).await;
    let id = receipt["item_id"].as_str().unwrap();
    let one = receipt["memory_ids"][0].as_str().unwrap();
    draft["item_id"] = json!(id);
    draft["expected_revision"] = json!(1);
    draft["memories"] = json!([{"title":"Two","body":"ZMEMTWO"}]);

    // Only the tick changed: that alone is something to send.
    let review = preview(&f, &cookie, draft.clone()).await;
    assert_ne!(review["unchanged"], true, "{review}");
    assert_eq!(confirm(&f, &cookie, &review).await.0, StatusCode::OK);
    assert_eq!(
        read(&f, &f.reader.1, &format!("{LIBRARY}/memories/{one}"))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let sources = read(&f, &f.reader.1, &format!("{LIBRARY}/pages/{id}/sources"))
        .await
        .1;
    assert!(
        !sources.contains("ZMEMONE")
            && sources.contains("ZMEMTWO")
            && sources.contains("private source"),
        "{sources}"
    );

    draft["expected_revision"] = json!(2);
    draft["body"] = json!("Public line.");
    publish(&f, &cookie, draft).await;
    let history = format!("{LIBRARY}/pages/{id}/history");
    let (status, seen) = read(&f, &f.reader.1, &history).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        seen.contains("Public line.") && !seen.contains("ZOLDLINE"),
        "{seen}"
    );
    // The person who sent it still has every version.
    let own = read(&f, &f.writer.1, &history).await.1;
    assert!(own.contains("ZOLDLINE"), "{own}");
}

/// The host goes back to an earlier day, and undoes it. What a teammate wrote
/// on a page of theirs is only in the team's library.
#[tokio::test]
async fn ux_cli_22_a_teammates_edit_stays_when_the_host_goes_back_to_an_earlier_day() {
    async fn open(dir: &std::path::Path) -> Arc<wenlan_core::db::MemoryDB> {
        let emitter = Arc::new(wenlan_core::events::NoopEmitter);
        Arc::new(wenlan_core::db::MemoryDB::new(dir, emitter).await.unwrap())
    }
    // The library as it is now, for a later day to go back to.
    fn keep(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for file in std::fs::read_dir(from).unwrap().flatten() {
            if file.file_type().unwrap().is_file() {
                std::fs::copy(file.path(), to.join(file.file_name())).unwrap();
            }
        }
    }
    // What the daemon does at its start, and on a restore before it.
    async fn start(f: &mut Fixture, db: &Arc<wenlan_core::db::MemoryDB>, restored: bool) {
        let mark = f
            .state
            .team_path
            .with_file_name(wenlan_core::store::backup::TEAM_FOLLOWS);
        if restored {
            std::fs::write(&mark, "").unwrap();
        }
        f.state.db = Some(db.clone());
        let host = library::Host::new(&f.state.team_path, false);
        host.library.follow_restore(db).await.unwrap();
        assert!(!mark.exists());
        f.state.library = Some(host);
    }
    async fn edit(db: &wenlan_core::db::MemoryDB, id: &str, body: &str) {
        db.update_page_content(id, body, &[], "manual_edit")
            .await
            .unwrap();
    }
    let (mut f, now) = profiles().await;
    f.state.library = Some(library::Host::new(&f.state.team_path, false));
    let root = f.state.team_path.parent().unwrap().to_path_buf();
    let id = create_folder_test_page(&now, "Guests", "authored").await.id;
    let moved = create_folder_test_page(&now, "Menu", "authored").await.id;
    let untouched = create_folder_test_page(&now, "Songs", "authored").await.id;
    sync_hosted_test_folder(&f, &now).await;
    keep(&root.join("daemon"), &root.join("earlier"));
    for page in [&id, &moved, &untouched] {
        edit(&now, page, "A later day.").await;
    }
    // This one left the Space and came back: another stay there.
    now.create_space("Home", None, false).await.unwrap();
    for space in ["Home", "Design"] {
        let version = now.get_page(&moved).await.unwrap().unwrap().version;
        let all = wenlan_core::read_scope::ReadScope::Global;
        now.set_page_space(&moved, Some(space), version, &all)
            .await
            .unwrap();
    }
    sync_hosted_test_folder(&f, &now).await;

    let cookie = f.state.sessions.create_fresh(&f.writer.0.id).unwrap();
    let at = |id: &str| format!("{LIBRARY}/pages/{id}");
    let key = f.writer.1.clone();
    for page in [&id, &moved] {
        let item: Value = serde_json::from_str(&read(&f, &key, &at(page)).await.1).unwrap();
        let mut draft = json!({"kind":"page","title":"Ours","body":"Ben comes too."});
        draft["space_id"] = item["space_id"].clone();
        draft["item_id"] = json!(page);
        draft["expected_revision"] = item["revision"].clone();
        publish(&f, &cookie, draft).await;
    }
    let team_text = |(status, body): (StatusCode, String)| {
        status == StatusCode::OK && body.contains("Ben comes too.")
    };
    assert!(team_text(read(&f, &key, &at(&id)).await));

    let earlier = open(&root.join("earlier")).await;
    start(&mut f, &earlier, true).await;
    for _ in 0..2 {
        assert!(team_text(read(&f, &key, &at(&id)).await));
    }
    // As before: what came at another time, or nobody changed, leaves. What
    // the host shares on that earlier day may come in its place.
    for page in [&moved, &untouched] {
        let (status, seen) = read(&f, &key, &at(page)).await;
        let later = ["Ben comes too.", "A later day."];
        assert!(
            !later.iter().any(|text| seen.contains(text)),
            "{status} {seen}"
        );
    }
    // The undo.
    start(&mut f, &now, true).await;
    assert!(team_text(read(&f, &key, &at(&id)).await));

    // The host's own edit after a restore replaces it, also one made while
    // nobody from the team was asking.
    start(&mut f, &earlier, true).await;
    edit(&earlier, &id, "The host's newer list.").await;
    start(&mut f, &earlier, false).await;
    assert!(!team_text(read(&f, &key, &at(&id)).await));
}

#[tokio::test]
async fn step4_legacy_migration_keeps_only_member_heads_and_refuses_uploads() {
    let (mut f, db) = profiles().await;
    f.state.library = Some(library::Host::new(&f.state.team_path, false));
    let public = create_folder_test_page(&db, "Legacy shared page", "authored").await;
    let hidden = create_folder_test_page(&db, "Legacy private page", "imported").await;
    seed(&db, "legacy-personal-memory", PRIVATE).await;
    sync_hosted_test_folder(&f, &db).await;
    let old = team::list_folder_files(&f.folder, &db.shared_folder_pages("Design").await.unwrap())
        .into_iter()
        .find(|path| path.contains(&public.id))
        .unwrap();
    db.update_page_content(&public.id, "Second authorized edition.", &[], "manual_edit")
        .await
        .unwrap();
    sync_hosted_test_folder(&f, &db).await;
    // Capture the original hosted gate before the library reader migrates it.
    let host = f.state.library.take().unwrap();
    let (status, legacy_spaces) = read(&f, &f.writer.1, "/team/v1/app/api/spaces").await;
    assert_eq!(status, StatusCode::OK);
    let legacy_spaces: Value = serde_json::from_str(&legacy_spaces).unwrap();
    f.state.library = Some(host);
    let (owner, _) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let owner_session = f.state.sessions.create_fresh(&owner.id).unwrap();
    let (status, roadmap) = browser(
        &f,
        &owner_session,
        Method::POST,
        &format!("{LIBRARY}/spaces"),
        json!({"name":"Roadmap"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    publish(
        &f,
        &owner_session,
        page("Roadmap page", roadmap["id"].as_str()),
    )
    .await;
    let (status, spaces) = read(&f, &f.writer.1, "/team/v1/app/api/spaces").await;
    assert_eq!(status, StatusCode::OK);
    let spaces: Value = serde_json::from_str(&spaces).unwrap();
    for legacy in legacy_spaces.as_array().unwrap() {
        assert!(
            spaces
                .as_array()
                .unwrap()
                .iter()
                .any(|space| space["name"] == legacy["name"]),
            "lost hosted space {legacy}: {spaces}"
        );
    }
    assert!(
        spaces
            .as_array()
            .unwrap()
            .iter()
            .any(|space| space["name"] == "Roadmap"),
        "{spaces}"
    );
    assert!(
        spaces
            .as_array()
            .unwrap()
            .iter()
            .any(|space| space["name"] == "Design"),
        "{spaces}"
    );
    let (status, whole_spaces) = read(&f, &f.reader.1, "/team/v1/app/api/spaces").await;
    assert_eq!(status, StatusCode::OK);
    let whole_spaces: Value = serde_json::from_str(&whole_spaces).unwrap();
    assert!(
        whole_spaces
            .as_array()
            .unwrap()
            .iter()
            .any(|space| space["name"] == "Roadmap"),
        "{whole_spaces}"
    );
    let (_, guest) = team::invite_with_key(
        &f.state.team_path,
        "Guest",
        &[wenlan_types::team::TeamSpaceAccess {
            space: "Roadmap".into(),
            access: TeamAccess::Read,
            id: None,
        }],
    )
    .unwrap();
    let (status, spaces) = read(&f, &guest, "/team/v1/app/api/spaces").await;
    assert_eq!(status, StatusCode::OK);
    let spaces: Value = serde_json::from_str(&spaces).unwrap();
    assert_eq!(spaces.as_array().unwrap().len(), 1, "{spaces}");
    assert_eq!(spaces[0]["name"], "Roadmap");
    let file = format!("{LIBRARY}/pages/{}", public.id);
    assert_eq!(read(&f, &f.writer.1, &file).await.0, StatusCode::OK);
    assert_eq!(
        read(&f, &f.writer.1, &format!("{LIBRARY}/pages/{}", hidden.id))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(read(&f, &f.reader.1, &file).await.0, StatusCode::NOT_FOUND);

    let (status, body) = read(&f, &f.writer.1, "/team/v1/spaces/Design/files").await;
    assert_eq!(status, StatusCode::OK);
    let files: TeamFileList = serde_json::from_str(&body).unwrap();
    let path = files
        .files
        .iter()
        .find(|path| path.contains(&public.id))
        .unwrap();
    let url = format!("/team/v1/spaces/Design/file?path={path}");
    assert_eq!(
        read(&f, &f.writer.1, &url).await,
        (
            StatusCode::OK,
            std::fs::read_to_string(f.folder.join(path)).unwrap()
        )
    );
    assert_eq!(
        read(
            &f,
            &f.writer.1,
            &format!("/team/v1/spaces/Design/file?path={old}")
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let upload = format!(
        "/team/v1/spaces/Design/versions/{}/{}",
        public.id,
        path.rsplit('/').next().unwrap()
    );
    assert_eq!(
        call(&f.state, Method::PUT, &upload, Some(&f.writer.1), vec![])
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    team::set_everyone(&f.state.team_path, "Design", Some(TeamAccess::Read)).unwrap();
    let (_, future) = team::add_member(&f.state.team_path, "Future", &[]).unwrap();
    assert_eq!(read(&f, &future, &file).await.0, StatusCode::OK);
    f.state.library = Some(library::Host::new(&f.state.team_path, true));
    f.state.in_process_daemon = Some(crate::router::AppRouter::from_test_router(
        axum::Router::new().route(
            "/api/skills/rules",
            axum::routing::get(|| async {
                Json(json!({"space_id":"design","space_name":"Design","lines":[]}))
            }),
        ),
    ));
    let session = initialize(&f, &future, "/mcp/Design").await;
    let reply = tool(
        &f,
        &future,
        "/mcp/Design",
        &session,
        "recall",
        json!({"topic":PRIVATE}),
    )
    .await;
    assert_eq!(reply["result"]["structuredContent"]["memories"], json!([]));
    let rules = tool(
        &f,
        &future,
        "/mcp/Design",
        &session,
        "read_space_rules",
        json!({}),
    )
    .await;
    assert_eq!(rules["result"]["structuredContent"]["space_name"], "Design");
    let refused = tool(
        &f,
        &future,
        "/mcp/Design",
        &session,
        "write_page",
        json!({}),
    )
    .await;
    assert_eq!(refused["result"]["isError"], true);
    let (owner, _) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let cookie = f.state.sessions.create_fresh(&owner.id).unwrap();
    let withdrawal = browser(
        &f,
        &cookie,
        Method::POST,
        &format!("{LIBRARY}/withdraw/{}", public.id),
        Value::Null,
    )
    .await;
    assert_eq!(withdrawal.0, StatusCode::NO_CONTENT);
    assert_eq!(read(&f, &future, &url).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        read(
            &f,
            &future,
            &format!("/team/v1/app/api/pages/{}", public.id)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (_, spaces) = read(&f, &f.writer.1, "/team/v1/app/api/spaces").await;
    let spaces: Value = serde_json::from_str(&spaces).unwrap();
    assert!(
        !spaces
            .as_array()
            .unwrap()
            .iter()
            .any(|space| space["name"] == "Design"),
        "withdrawn last page: {spaces}"
    );
    let published = publish(
        &f,
        &cookie,
        page("Separately published Design page", Some("design")),
    )
    .await;
    let published_id = published["item_id"].as_str().unwrap();
    shared_space::update_share(
        &f.state.settings_path,
        &Scope::Space("Design".into()),
        |share| share.hosted = false,
    )
    .unwrap();
    let (status, spaces) = read(&f, &f.writer.1, "/team/v1/app/api/spaces").await;
    assert_eq!(status, StatusCode::OK);
    let spaces: Value = serde_json::from_str(&spaces).unwrap();
    assert_eq!(
        read(
            &f,
            &f.writer.1,
            &format!("/team/v1/app/api/pages/{published_id}")
        )
        .await
        .0,
        StatusCode::OK
    );
    assert!(
        spaces
            .as_array()
            .unwrap()
            .iter()
            .any(|space| space["name"] == "Design"),
        "published page survives stopped hosting: {spaces}"
    );
    assert!(
        spaces
            .as_array()
            .unwrap()
            .iter()
            .any(|space| space["name"] == "Roadmap"),
        "team-only group: {spaces}"
    );
    // Ungrouped pages do not appear in this app and must not count toward offsets.
    // Publish pairs until an ungrouped id sorts before a grouped id.
    let mut ungrouped_before_grouped = false;
    for _ in 0..100 {
        let ungrouped = publish(&f, &cookie, page("Whole team page", None)).await;
        let grouped = publish(&f, &cookie, page("More Roadmap", roadmap["id"].as_str())).await;
        if ungrouped["item_id"].as_str().unwrap() < grouped["item_id"].as_str().unwrap() {
            ungrouped_before_grouped = true;
            break;
        }
    }
    assert!(
        ungrouped_before_grouped,
        "could not arrange the pagination fixture"
    );
    let (_, before) = read(&f, &f.reader.1, "/team/v1/app/api/pages?limit=200").await;
    let before: Value = serde_json::from_str(&before).unwrap();
    for (offset, page) in before["pages"].as_array().unwrap().iter().enumerate() {
        let (_, result) = read(
            &f,
            &f.reader.1,
            &format!("/team/v1/app/api/pages?limit=1&offset={offset}"),
        )
        .await;
        let result: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(
            result["pages"][0]["id"], page["id"],
            "pagination must skip ungrouped pages before applying limit and offset: {result}"
        );
    }
}

#[tokio::test]
async fn resending_the_same_original_revises_the_team_copy_and_unchanged_sends_nothing() {
    use wenlan_types::team_library::{
        TeamItemKind, TeamOriginal, TeamPublication, TeamTerminalAction, TeamTerminalReply,
    };
    let (f, _) = profiles().await;
    let local = wenlan_core::db::MemoryDB::new(
        &f._dir.path().join("host"),
        Arc::new(wenlan_core::events::NoopEmitter),
    )
    .await
    .unwrap();
    seed(&local, "host-release-id", "how we release").await;
    let owner = team::ensure_owner(&f.state.team_path, "Host").unwrap();
    let host = f.state.library.as_ref().unwrap();
    let detail = local
        .get_memory_detail("host-release-id")
        .await
        .unwrap()
        .unwrap();
    let original = TeamOriginal {
        kind: TeamItemKind::Memory,
        id: detail.source_id,
        revision: detail.version,
    };
    let send = |body: &'static str| {
        let original = original.clone();
        let local = &local;
        let state = &f.state;
        async move {
            let draft: TeamPublication = serde_json::from_value(
                json!({"kind":"memory","title":"How we release","body":body}),
            )
            .unwrap();
            let TeamTerminalReply::Preview { preview } = library::terminal_action(
                host,
                state,
                local,
                TeamTerminalAction::Preview {
                    draft,
                    originals: vec![original],
                },
            )
            .await
            .unwrap() else {
                panic!("expected a preview");
            };
            let TeamTerminalReply::Published { receipt } = library::terminal_action(
                host,
                state,
                local,
                TeamTerminalAction::Publish {
                    preview_id: preview.id.clone(),
                },
            )
            .await
            .unwrap() else {
                panic!("expected a receipt");
            };
            (preview, receipt)
        }
    };
    let copies = || {
        host.library
            .reader(&owner.id, None)
            .unwrap()
            .recall(None, "release", 20)
            .memories
    };

    let (first, receipt) = send("Tag, then run the release workflow.").await;
    assert!(!first.unchanged);
    assert_eq!(first.draft.item_id, None);
    let first_time = host
        .library
        .current(&receipt.item_id)
        .unwrap()
        .unwrap()
        .published_at;

    // Unchanged: the review says so and publishing writes no new version.
    let (again, same) = send("Tag, then run the release workflow.").await;
    assert!(again.unchanged);
    assert_eq!(
        again.draft.item_id.as_deref(),
        Some(receipt.item_id.as_str())
    );
    assert_eq!(
        (same.item_id.as_str(), same.revision),
        (receipt.item_id.as_str(), 1)
    );
    assert_eq!(copies().len(), 1, "a re-send must never add a second copy");

    // Changed: the same team item gets revision 2 and the new send time.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let (edited, revised) = send("Tag, wait for CI, then run the release workflow.").await;
    assert!(!edited.unchanged);
    assert_eq!(
        (revised.item_id.as_str(), revised.revision),
        (receipt.item_id.as_str(), 2)
    );
    let listed = copies();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(
        listed[0].body,
        "Tag, wait for CI, then run the release workflow."
    );
    // The owner's page Info names the one place it was sent, with the new time.
    let reader = host.library.reader(&owner.id, None).unwrap();
    let places = library::sent_places(
        host,
        &f.state.team_path,
        &reader,
        TeamItemKind::Memory,
        &original.id,
    )
    .unwrap();
    assert_eq!(places.len(), 1, "{places:?}");
    assert_eq!(places[0].item_id, receipt.item_id);
    assert_eq!(places[0].space, None);
    assert_eq!(places[0].published_at, listed[0].published_at);
    assert!(library::sent_places(
        host,
        &f.state.team_path,
        &reader,
        TeamItemKind::Page,
        &original.id
    )
    .unwrap()
    .is_empty());
    assert!(
        listed[0].published_at > first_time,
        "{listed:?} vs {first_time:?}"
    );
}
