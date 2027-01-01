// SPDX-License-Identifier: Apache-2.0
//! The wire half of the exposure contract, driven through the real router.
//!
//! The policy itself is unit-tested in `wenlan_core::truth_contract`. What only
//! shows up here is whether the guard is actually *wired*: that a marker aimed
//! at a `none`-shaped route comes back 403 rather than being quietly ignored,
//! and that a marked call leaves a row behind. Both are properties of the
//! middleware being installed, and neither is observable from the core crate.

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use std::sync::Arc;
use tokio::sync::RwLock;
use tower::ServiceExt;
use wenlan_core::truth_contract::{CONTRACT_HEADER, INTENT_HEADER};

use crate::state::ServerState;

/// A state with a real database, so the audit write has somewhere to land.
async fn db_state() -> (
    Arc<RwLock<ServerState>>,
    Arc<wenlan_core::db::MemoryDB>,
    tempfile::TempDir,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let emitter: Arc<dyn wenlan_core::events::EventEmitter> =
        Arc::new(wenlan_core::events::NoopEmitter);
    let db = Arc::new(
        wenlan_core::db::MemoryDB::new(tmp.path(), emitter)
            .await
            .expect("MemoryDB::new"),
    );
    let state = Arc::new(RwLock::new(ServerState {
        db: Some(db.clone()),
        ..Default::default()
    }));
    (state, db, tmp)
}

struct Call {
    method: &'static str,
    uri: &'static str,
    marker: bool,
    contract: bool,
}

impl Call {
    const fn new(method: &'static str, uri: &'static str) -> Self {
        Self {
            method,
            uri,
            marker: false,
            contract: false,
        }
    }
    const fn marked(mut self) -> Self {
        self.marker = true;
        self
    }
    const fn declaring(mut self) -> Self {
        self.contract = true;
        self
    }

    async fn send(&self, state: Arc<RwLock<ServerState>>) -> StatusCode {
        let mut builder = Request::builder()
            .method(self.method)
            .uri(self.uri)
            .header("Content-Type", "application/json")
            .header("x-agent-name", "test-agent");
        if self.marker {
            builder = builder.header(INTENT_HEADER, "explicit");
        }
        if self.contract {
            builder = builder.header(CONTRACT_HEADER, "1");
        }
        crate::router::build_router(state)
            .oneshot(builder.body(Body::from("{}")).unwrap())
            .await
            .unwrap()
            .status()
    }
}

async fn status_of(call: Call) -> StatusCode {
    let state = Arc::new(RwLock::new(ServerState::default()));
    call.send(state).await
}

/// The routes D3 excludes unconditionally: automatic context, search, and both
/// exports. An agent wired to transmit the marker gets nothing from them, and
/// gets told so, whoever it claims to be.
#[tokio::test]
async fn a_marker_is_refused_at_context_search_and_both_exports() {
    for (method, uri) in [
        ("POST", "/api/context"),
        ("POST", "/api/search"),
        ("POST", "/api/pages/export"),
        ("POST", "/api/pages/pg1/export"),
    ] {
        let status = status_of(Call::new(method, uri).marked().declaring()).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{method} {uri} accepted a reader-intent marker"
        );
    }
}

/// Refusal is a fact about the route, not the caller. A client that never
/// declared the contract is refused on exactly the same routes -- otherwise
/// "don't declare the contract" would be a way around the hard gate.
#[tokio::test]
async fn refusal_does_not_require_the_client_to_have_declared_anything() {
    assert_eq!(
        status_of(Call::new("POST", "/api/context").marked()).await,
        StatusCode::FORBIDDEN
    );
}

/// The other half of the same tooth: the guard must refuse *markers*, not
/// requests. Every ordinary call to these routes still goes through.
#[tokio::test]
async fn an_unmarked_call_at_a_none_shaped_route_is_not_refused() {
    for (method, uri) in [
        ("POST", "/api/context"),
        ("POST", "/api/search"),
        ("POST", "/api/pages/export"),
    ] {
        let status = status_of(Call::new(method, uri)).await;
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "{method} {uri} refused a call that sent no marker"
        );
    }
}

#[tokio::test]
async fn a_marker_at_a_shaped_route_is_served() {
    for (method, uri) in [
        ("GET", "/api/pages"),
        ("GET", "/api/pages/pg1"),
        ("GET", "/api/pages/pg1/links"),
    ] {
        // A real database, because this asserts a property of the route's
        // *shape*. Without one the grant is unauditable and the fail-closed
        // rule below refuses it, which would make this test pass or fail for a
        // reason that has nothing to do with shape.
        let (state, _db, _tmp) = db_state().await;
        let status = Call::new(method, uri)
            .marked()
            .declaring()
            .send(state)
            .await;
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "{method} {uri} refused a marker it is shaped to accept"
        );
    }
}

/// The two recent-activity feeds advertised `collection` until PR-C. Their wire
/// types cannot carry what that shape promises -- `RecentActivityItem` has a
/// prose `snippet` and no axes, `PageChange` a bare title -- so they were
/// demoted to `none`, and `none` refuses rather than downgrades. A client that
/// sends a marker here is misconfigured, and this is where it finds out.
#[tokio::test]
async fn the_recent_feeds_refuse_a_marker_they_cannot_honour() {
    for (method, uri) in [
        ("GET", "/api/pages/recent"),
        ("GET", "/api/pages/recent-changes"),
    ] {
        let status = status_of(Call::new(method, uri).marked().declaring()).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{method} {uri} accepted a marker its wire type cannot carry"
        );
    }
}

/// The audit row is the only compensating control for the one attack D3
/// concedes: `Collection` and `NamedPage` compose, so a caller willing to forge
/// the marker can enumerate provisional IDs and fetch them one at a time. A
/// grant that leaves no row is that walk, unobserved -- so it is refused rather
/// than served.
///
/// A server with no database is the reachable form of "the row could not be
/// written": it also cannot be asked what generation it is on, and unknown is
/// not permission. The other form -- a live database at generation >= 1 whose
/// audit INSERT fails -- takes the same branch by construction but cannot be
/// provoked from here without a fault-injection seam this does not have.
#[tokio::test]
async fn a_grant_that_cannot_be_audited_is_refused() {
    for (method, uri) in [("GET", "/api/pages"), ("GET", "/api/pages/pg1")] {
        let status = status_of(Call::new(method, uri).marked().declaring()).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{method} {uri} issued an exposure grant it could not record"
        );
    }
}

// ---- the audit row: the only compensating control there is -----------------

#[tokio::test]
async fn a_granted_call_records_the_caller_and_the_page_it_named() {
    let (state, db, _tmp) = db_state().await;
    Call::new("GET", "/api/pages/pg1")
        .marked()
        .declaring()
        .send(state)
        .await;

    let rows = db.recent_truth_markers(10).await.unwrap();
    assert_eq!(rows.len(), 1, "a marked call left no audit row");
    assert_eq!(rows[0].caller, "test-agent");
    assert_eq!(rows[0].method, "GET");
    assert_eq!(
        rows[0].path, "/api/pages/{id}",
        "the route template, not the URI"
    );
    assert_eq!(rows[0].page_ids, vec!["pg1".to_string()]);
    assert_eq!(rows[0].outcome, "granted_named_page");
}

/// A refusal is the signature of a misconfigured integration, so it is worth
/// exactly as much as a grant in the log.
#[tokio::test]
async fn a_refused_call_is_recorded_too() {
    let (state, db, _tmp) = db_state().await;
    Call::new("POST", "/api/context")
        .marked()
        .declaring()
        .send(state)
        .await;

    let rows = db.recent_truth_markers(10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outcome, "refused");
    assert_eq!(rows[0].path, "/api/context");
}

/// The 10-second sidebar poll from a fully M5-aware app. It declares the
/// contract, it hits a `collection` route, and it must be indistinguishable
/// from any other machine read -- including in the audit log, which would
/// otherwise fill with noise and hide the walk it exists to show.
#[tokio::test]
async fn a_declared_clients_unmarked_poll_records_nothing() {
    let (state, db, _tmp) = db_state().await;
    Call::new("GET", "/api/pages").declaring().send(state).await;
    assert!(
        db.recent_truth_markers(10).await.unwrap().is_empty(),
        "an unmarked call wrote an audit row"
    );
}

/// Marked, shaped, but the client never declared it renders both axes. The
/// marker did nothing, and the log says so rather than claiming a grant.
#[tokio::test]
async fn a_marked_call_from_an_undeclared_client_records_automatic() {
    let (state, db, _tmp) = db_state().await;
    Call::new("GET", "/api/pages/pg1")
        .marked()
        .send(state)
        .await;

    let rows = db.recent_truth_markers(10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outcome, "automatic");
}

/// Caller identity is the whole point of the row. An anonymous call is recorded
/// as `unknown` -- honest-unknown, the same convention the rest of agent
/// attribution uses -- rather than guessed at or dropped.
#[tokio::test]
async fn a_caller_that_does_not_identify_itself_is_recorded_as_unknown() {
    let (state, db, _tmp) = db_state().await;
    crate::router::build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/pages/pg1")
                .header(INTENT_HEADER, "explicit")
                .header(CONTRACT_HEADER, "1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    let rows = db.recent_truth_markers(10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].caller, "unknown");
}

/// PR-B installs the guard; it does not switch anything on. If this ever fails,
/// the adapters have gone live without the PR-C ceremony.
#[tokio::test]
async fn the_cutover_is_off_on_a_freshly_migrated_database() {
    let (_state, db, _tmp) = db_state().await;
    assert_eq!(db.truth_cutover_generation().await.unwrap(), 0);
}

// ---- both axes reaching the wire on a named-page read ----------------------

/// Page ids are validated against `page_<uuid-v4>`, so the short `pg1` the
/// shape tests above use cannot name a row that actually exists.
const NAMED_PAGE_ID: &str = "page_00000000-0000-4000-8000-000000000001";

/// End to end, through the real router: header to grant to adapter to JSON.
///
/// `truth_adapter` proves the axes are attached; only this proves they arrive.
/// Three seams sit between the two — the guard resolving the grant, the handler
/// asking for `TruthView`, and the handler passing that grant to `filter_page`
/// — and a break in any of them leaves the adapter correct and the client blind.
#[tokio::test]
async fn a_named_page_read_returns_both_axes_after_the_cutover() {
    let (state, db, _tmp) = db_state().await;
    db.create_page_draft_with_id(NAMED_PAGE_ID, "Page One", "body", None, None)
        .await
        .unwrap();
    db.set_truth_cutover_generation(1).await.unwrap();

    let response = crate::router::build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/pages/{NAMED_PAGE_ID}"))
                .header("x-agent-name", "test-agent")
                .header(INTENT_HEADER, "explicit")
                .header(CONTRACT_HEADER, "1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 1_048_576)
        .await
        .unwrap();
    let decoded: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(
        decoded["page"]["content"], "body",
        "the page the call named opens in full"
    );
    assert_eq!(
        decoded["page"]["truth"],
        serde_json::json!({ "supported": false, "support": "unevaluated", "human_reviewed": false }),
        "and arrives with the state the client is contracted to render: {decoded}"
    );
}

/// The same read from a caller that neither declared the contract nor gestured.
/// It renders no axes, so it is handed none, and its wire stays the pre-M5
/// shape byte for byte.
#[tokio::test]
async fn an_automatic_page_read_carries_no_axes() {
    let (state, db, _tmp) = db_state().await;
    db.create_page_draft_with_id(NAMED_PAGE_ID, "Page One", "body", None, None)
        .await
        .unwrap();
    db.set_truth_cutover_generation(1).await.unwrap();

    let response = crate::router::build_router(state)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/pages/{NAMED_PAGE_ID}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(response.into_body(), 1_048_576)
        .await
        .unwrap();
    let decoded: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        decoded["page"]["truth"].is_null(),
        "an automatic reader must see the pre-M5 page shape: {decoded}"
    );
}

#[tokio::test]
async fn ux_skill_2_page_reads() {
    let (state, db, _tmp) = db_state().await;
    let app = crate::router::build_router(state);
    db.create_space("Atlas", None, false).await.unwrap();
    db.register_agent("test-agent").await.unwrap();
    db.apply_brief_update(&wenlan_types::BriefUpdateRequest {
        space: "Atlas".into(),
        caller_id: "test".into(),
        operation_id: "atlas-1".into(),
        summary: None,
        mutations: vec![wenlan_types::BriefMutation::Add {
            text: "Check the notes".into(),
            details: None,
            state: wenlan_types::BriefItemState::Active,
            added_at: None,
            gate: None,
        }],
    })
    .await
    .unwrap();
    let mut ids = Vec::new();
    for title in ["Atlas public", "Atlas private"] {
        let page = wenlan_core::post_write::create_page(
            &db,
            wenlan_types::requests::CreateConceptRequest {
                title: title.into(),
                content: "Atlas earlier words".into(),
                summary: Some(title.into()),
                entity_id: None,
                space: Some("Atlas".to_string()).into(),
                source_memory_ids: vec![],
                creation_kind: Some("authored".into()),
                workspace: Some("Atlas".into()),
            },
            "test",
            None,
        )
        .await
        .unwrap();
        ids.push(page.id);
    }
    let id = &ids[1];
    db.update_page_content(id, "#NOT-FOR-AI-TOOLS\nAtlas private words", &[], "edit")
        .await
        .unwrap();
    let before = db.get_page(id).await.unwrap().unwrap();
    let marked = Request::builder()
        .uri(format!("/api/pages/{id}"))
        .header(INTENT_HEADER, "explicit")
        .header(CONTRACT_HEADER, "1")
        .header("x-wenlan-caller", "person")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(marked).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let staged = wenlan_core::post_write::stage_page_revision_card(
        &db,
        &before,
        "#NOT-FOR-AI-TOOLS\nAtlas private words, shorter",
        &[],
        0,
        "agent",
        None,
    )
    .await
    .unwrap();
    let call = |person: bool, method: &str, path: String, body: &str| {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-wenlan-caller", "person");
        if person {
            req = req.header("x-wenlan-person-key", crate::person_key::test_key());
        } else {
            req = req.header("x-agent-name", "test-agent");
        }
        let req = req.body(Body::from(body.to_owned())).unwrap();
        let app = app.clone();
        async move {
            let response = app.oneshot(req).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap();
            (status, String::from_utf8(bytes.to_vec()).unwrap())
        }
    };
    for (method, path, body) in [
        ("GET", "", ""),
        ("GET", "/revisions?include=text&version=1", ""),
        ("GET", "/sources?links=true", ""),
        ("GET", "/links", ""),
        ("GET", "/sessions", ""),
        ("GET", "/sentences", ""),
        ("GET", "/look", ""),
        ("GET", "/look/data", ""),
        ("GET", "/map", ""),
        ("GET", "/files", ""),
        ("GET", "/original", ""),
        (
            "POST",
            "/rename",
            r#"{"title":"Changed","expected_version":2}"#,
        ),
        ("POST", "/archive", "{}"),
        ("PUT", "", r#"{"content":"Changed","source_memory_ids":[]}"#),
        ("DELETE", "", ""),
    ] {
        let uri = format!("/api/pages/{id}{path}");
        let (status, text) = call(false, method, uri.clone(), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
        assert_eq!(text, wenlan_types::responses::PAGE_STOPPED, "{uri}");
        if method == "GET" {
            let (status, text) = call(true, method, uri.clone(), body).await;
            assert!(
                status.is_success() || (path == "/original" && status == StatusCode::NOT_FOUND),
                "{uri} {text}"
            );
            if path.is_empty() {
                assert!(text.contains("Atlas private words"));
            }
            if path.starts_with("/revisions") {
                assert!(text.contains("Atlas earlier words"));
            }
        }
    }
    // A waiting change to the page holds its words under an id of its own.
    let card = staged.revision_card_id.as_ref().unwrap();
    for path in [
        format!("/api/chunks/{card}"),
        format!("/api/memory/{card}/detail"),
        format!("/api/memory/{card}/revisions"),
        format!("/api/memory/pending-revision/{id}"),
    ] {
        let (status, text) = call(false, "GET", path.clone(), "").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path} {text}");
        assert_eq!(text, wenlan_types::responses::PAGE_STOPPED, "{path}");
    }
    let (status, text) = call(true, "GET", format!("/api/chunks/{card}"), "").await;
    assert!(
        status.is_success() && text.contains("private words, shorter"),
        "{text}"
    );
    // The same read also takes the id of one stored row.
    let rows: serde_json::Value = serde_json::from_str(&text).unwrap();
    let row = format!("/api/chunks/{}", rows[0]["id"].as_str().unwrap());
    let (status, text) = call(false, "GET", row, "").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    for list in ["/api/memory/recent", "/api/indexed-files"] {
        for person in [false, true] {
            let (status, text) = call(person, "GET", list.into(), "").await;
            assert!(status.is_success(), "{list} {text}");
            assert_eq!(text.contains(card.as_str()), person, "{list} {text}");
        }
    }
    let list = "/api/memory/pending-revisions";
    for person in [false, true] {
        let (status, text) = call(person, "GET", list.into(), "").await;
        assert!(status.is_success(), "{text}");
        assert_eq!(text.contains(card.as_str()), person, "{text}");
    }
    // The first recall ends the getting-started checklist.
    for (person, count) in [(false, 1), (true, 2)] {
        let (status, text) =
            call(person, "POST", "/api/brief".into(), r#"{"space":"Atlas"}"#).await;
        assert!(status.is_success(), "{text}");
        let brief: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(brief["getting_started"]["pages"], count, "{text}");
    }
    for (method, path, body) in [
        ("GET", "/api/pages?limit=1", ""),
        ("GET", "/api/pages/recent?limit=1", ""),
        ("GET", "/api/pages/recent-changes?limit=1", ""),
        (
            "GET",
            "/api/pages/recent-changes?per_version=true&limit=1",
            "",
        ),
        (
            "POST",
            "/api/pages/search",
            r#"{"query":"Atlas","limit":1}"#,
        ),
        (
            "POST",
            "/api/memory/search",
            r#"{"query":"Atlas","limit":1,"rerank":true}"#,
        ),
        ("POST", "/api/search", r#"{"query":"Atlas","limit":1}"#),
        (
            "POST",
            "/api/pages/search",
            r#"{"query":"Atlas","space":"Atlas","limit":2}"#,
        ),
        (
            "POST",
            "/api/context",
            r#"{"query":"Atlas","space":"Atlas"}"#,
        ),
        ("POST", "/api/brief", r#"{"topic":"Atlas","space":"Atlas"}"#),
    ] {
        let (status, text) = call(false, method, path.into(), body).await;
        assert!(status.is_success(), "{path} {text}");
        assert!(
            !text.contains(id) && !text.contains("Atlas private"),
            "{path} {text}"
        );
        if (path.starts_with("/api/pages") || method == "POST")
            && path != "/api/context"
            && path != "/api/brief"
            && path != "/api/search"
        {
            assert!(text.contains(&ids[0]), "{path} {text}");
        }
        let (status, text) = call(true, method, path.into(), body).await;
        assert!(status.is_success(), "{path} {text}");
        if body.contains("space") && path != "/api/context" && path != "/api/brief" {
            assert!(text.contains(&ids[0]), "{path} {text}");
        }
        if (path.starts_with("/api/pages") || method == "POST")
            && path != "/api/context"
            && path != "/api/brief"
            && path != "/api/search"
            && !path.contains("limit=1")
            && !body.contains("\"limit\":1")
        {
            assert!(text.contains(id), "{path} {text}");
        }
    }
    // The brief's own search returns no pages today. If this fails, check here
    // which pages a tool gets. The member's brief below does return pages.
    let (status, text) = call(
        true,
        "POST",
        "/api/brief".into(),
        r#"{"topic":"Atlas","space":"Atlas"}"#,
    )
    .await;
    assert!(status.is_success(), "{text}");
    let answer: serde_json::Value = serde_json::from_str(&text).unwrap();
    let results = answer["related_context"]["results"].as_array().unwrap();
    assert!(results.iter().all(|row| row["source"] != "page"), "{text}");
    db.log_agent_activity("test-agent", "page_read", &[], None, "Read Atlas private")
        .await
        .unwrap();
    for person in [false, true] {
        let (status, text) = call(person, "GET", "/api/activities?limit=100".into(), "").await;
        assert!(status.is_success(), "{text}");
        assert_eq!(text.contains("Read Atlas private"), person, "{text}");
    }
    let member = Request::builder()
        .method("POST")
        .uri("/api/brief")
        .header("content-type", "application/json")
        .header(
            crate::team_actor::SECRET_HEADER,
            crate::team_actor::secret(),
        )
        .header(crate::team_actor::KIND_HEADER, "person")
        .header(crate::team_actor::MEMBER_HEADER, "m-1")
        .header(crate::space_header::HEADER_NAME, "Atlas")
        .header("x-wenlan-caller", "person")
        .header("x-wenlan-person-key", crate::person_key::test_key())
        .body(Body::from(r#"{"topic":"Atlas"}"#))
        .unwrap();
    let response = app.clone().oneshot(member).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let text = String::from_utf8(
        axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        !text.contains("Atlas private") && !text.contains(id),
        "{text}"
    );
    assert!(text.contains("Atlas public"), "{text}");
    let (status, text) = call(false, "POST", "/api/pages".into(), r#"{"title":"Atlas private","space":"Atlas","content":"Changed","creation_kind":"authored","source_memory_ids":[]}"#).await;
    assert_eq!(
        (status, text.as_str()),
        (StatusCode::FORBIDDEN, wenlan_types::responses::PAGE_STOPPED)
    );
    let after = db.get_page(id).await.unwrap().unwrap();
    assert_eq!(
        (after.version, after.content, after.title),
        (before.version, before.content, before.title)
    );
    let (status, text) = call(
        true,
        "POST",
        format!("/api/memory/{id}/update-page"),
        r##"{"content":"#not-for-ai-tools\nMy edit"}"##,
    )
    .await;
    assert!(status.is_success(), "{text}");
    assert!(db
        .get_page(id)
        .await
        .unwrap()
        .unwrap()
        .content
        .contains("My edit"));
    // Both write to every page of the Space.
    for (method, path, body, as_person) in [
        (
            "POST",
            "/api/spaces/Atlas/wiki/run",
            "",
            StatusCode::NOT_FOUND,
        ),
        (
            "PUT",
            "/api/spaces/Atlas",
            r#"{"new_name":"Atlas 2"}"#,
            StatusCode::OK,
        ),
    ] {
        let (status, text) = call(false, method, path.into(), body).await;
        assert_eq!(
            (status, text.as_str()),
            (StatusCode::FORBIDDEN, wenlan_types::responses::PAGE_STOPPED),
            "{path}"
        );
        let (status, text) = call(true, method, path.into(), body).await;
        assert_eq!(status, as_person, "{path} {text}");
    }
    assert!(db.get_space("Atlas 2").await.unwrap().is_some());
}

#[test]
fn page_readers_use_the_request_view() {
    use wenlan_core::truth_manifest::{PageBearing, HTTP_READERS};
    // Named routes get the guard before the handler. A collection must
    // explicitly use the request view to filter its rows before returning.
    let sources = [
        include_str!("page_routes.rs"),
        include_str!("routes.rs"),
        include_str!("page_basis_routes.rs"),
        include_str!("code_basis_routes.rs"),
        include_str!("memory_routes.rs"),
        include_str!("memory_revision_routes.rs"),
        include_str!("refinery_routes.rs"),
        include_str!("brief_routes.rs"),
        include_str!("session_routes.rs"),
        include_str!("things_routes.rs"),
        include_str!("activity_tag_routes.rs"),
        include_str!("entity_graph_routes.rs"),
        include_str!("source_annotation_routes.rs"),
        include_str!("check_routes.rs"),
        include_str!("knowledge_routes.rs"),
        include_str!("trust_scan_routes.rs"),
        include_str!("steep_routes.rs"),
        include_str!("untold_routes.rs"),
        include_str!("spaces_routes.rs"),
        include_str!("indexed_files_routes.rs"),
    ];
    for reader in HTTP_READERS {
        if reader.page_bearing != PageBearing::Yes || super::named_page_path(reader.path) {
            continue;
        }
        // The manifest also covers memory, document, repair, rule and team
        // responses. A new reader needs a checked handler or a review here.
        if matches!(
            reader.adapter,
            "handle_delete_agent"
                | "handle_get_briefing"
                | "handle_capture_stats"
                | "handle_get_webpage_chunks"
                | "handle_get_home_stats"
                | "handle_lint"
                | "handle_lint_submission"
                | "handle_get_memories_by_ids"
                | "handle_link_entity"
                | "handle_list_memories"
                | "handle_list_pinned_memories"
                | "handle_get_repair_memory_detail"
                | "handle_next"
                | "handle_apply"
                | "handle_status"
                | "handle_cancel"
                | "handle_plan_entries"
                | "handle_prepare"
                | "handle_prepare_current"
                | "handle_prepare_operation"
                | "handle_prepare_status"
                | "handle_prepare_cancel"
                | "handle_get_repair_recovery"
                | "handle_read_rules"
                | "merge_preview"
                | "personal_rules::plan"
                | "review_list::list"
                | "rulesync_team::local_space_proposals"
                | "handle_space_suggestions"
                | "handle_suggestions"
                | "handle_apply_suggestion"
                | "handle_dismiss_suggestion"
                | "handle_undo_suggestion"
                | "handle_record"
                | "handle_shutdown"
                | "terminal"
                | "handle_joined_library"
                | "handle_joined_page"
                | "draft"
                | "shared_space::received_rules_at"
                | "shared_space::offer_team_rules"
                | "rulesync_team::host_shared_rules"
                | "rulesync_team::host_proposals"
                | "handle_toggle_space_starred"
        ) {
            continue;
        }
        let signature = format!("fn {}(", reader.adapter);
        let handler = sources
            .iter()
            .find_map(|source| source.split_once(&signature))
            .map(|(_, rest)| rest.split("\n}").next().unwrap())
            .unwrap_or_default();
        assert!(
            handler.contains("TruthView") && handler.matches("view").count() > 1,
            "{}",
            reader.path
        );
    }
}

/// UX-CLOUD-12: a connection made through an app directory's listing reads a
/// Space's own rules with `read_space_rules`, and no rules through the pages
/// that hold them. Every other AI tool reads those pages as before.
#[tokio::test]
async fn ux_cloud_12_a_directory_connection_reads_no_rules_page() {
    let (state, db, tmp) = db_state().await;
    let pages = tmp.path().join("pages");
    let control = pages.join(".wenlan");
    std::fs::create_dir_all(&control).unwrap();
    let plain = serde_json::json!({"schema_version": 2, "pages": {}}).to_string();
    std::fs::write(control.join("state.json"), &plain).unwrap();
    state.write().await.lint_config =
        crate::state::LintServerConfig::new(vec![], Some(pages.clone()));
    let app = crate::router::build_router(state);
    db.create_space("Atlas", None, false).await.unwrap();
    db.register_agent("test-agent").await.unwrap();
    let mut ids = Vec::new();
    for (title, words) in [
        ("Atlas plan", "Atlas ships in May"),
        ("Rules I saved", "- Atlas zebra rule for every project"),
        ("Atlas rules", "- Atlas zebra rule of this Space"),
        ("Atlas rules now", "- Atlas zebra rule saved later"),
        ("Atlas once", "Atlas shipped in March"),
    ] {
        let page = wenlan_core::post_write::create_page(
            &db,
            wenlan_types::requests::CreateConceptRequest {
                title: title.into(),
                content: words.into(),
                summary: None,
                entity_id: None,
                space: Some("Atlas".to_string()).into(),
                source_memory_ids: vec![],
                creation_kind: Some("authored".into()),
                workspace: Some("Atlas".into()),
            },
            "test",
            None,
        )
        .await
        .unwrap();
        ids.push(page.id);
    }
    let archived = ids.pop().unwrap();
    db.edit_saved_rules_page("", |entry| entry.page_id = ids[1].clone())
        .await
        .unwrap();
    let space = db.get_space("Atlas").await.unwrap().unwrap();
    // The Space's page was replaced by a new one and still holds its rules.
    for id in &ids[2..] {
        db.edit_saved_rules_page(&space.id, |entry| entry.page_id = id.clone())
            .await
            .unwrap();
    }
    let call = |directory: bool, method: &str, path: String, body: &str| {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-agent-name", "test-agent");
        if directory {
            req = req.header("x-wenlan-surface", "muse-directory");
        }
        let req = req.body(Body::from(body.to_owned())).unwrap();
        let app = app.clone();
        async move {
            let response = app.oneshot(req).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap();
            (status, String::from_utf8(bytes.to_vec()).unwrap())
        }
    };
    for id in &ids[1..] {
        for (method, path, body) in [
            ("GET", "", ""),
            ("GET", "/sources?links=true", ""),
            ("GET", "/revisions?include=text&version=1", ""),
            (
                "POST",
                "/rename",
                r#"{"title":"Changed","expected_version":1}"#,
            ),
            ("POST", "/archive", "{}"),
            ("PUT", "", r#"{"content":"Changed","expected_version":1}"#),
            ("DELETE", "", ""),
        ] {
            let uri = format!("/api/pages/{id}{path}");
            let (status, text) = call(true, method, uri.clone(), body).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri} {text}");
            assert!(!text.contains("zebra"), "{uri} {text}");
        }
        let (status, text) = call(false, "GET", format!("/api/pages/{id}"), "").await;
        assert!(status.is_success() && text.contains("zebra"), "{text}");
    }
    let (status, text) = call(true, "GET", format!("/api/pages/{}", ids[0]), "").await;
    assert!(status.is_success() && text.contains("May"), "{text}");
    for (method, path, body) in [
        ("GET", "/api/pages?limit=5", ""),
        (
            "POST",
            "/api/pages/search",
            r#"{"query":"Atlas","limit":5}"#,
        ),
        (
            "POST",
            "/api/memory/search",
            r#"{"query":"Atlas","limit":5}"#,
        ),
    ] {
        let (status, text) = call(true, method, path.into(), body).await;
        assert!(status.is_success(), "{path} {text}");
        assert!(text.contains(&ids[0]), "{path} {text}");
        assert!(
            !text.contains("zebra") && !ids[1..].iter().any(|id| text.contains(id)),
            "{path} {text}"
        );
        // Which of them a search ranks first is the model's to say.
        let (_, text) = call(false, method, path.into(), body).await;
        assert!(ids[1..].iter().any(|id| text.contains(id)), "{path} {text}");
    }
    // An archived page is left out, whatever it held.
    db.archive_page(&archived).await.unwrap();
    let (status, text) = call(true, "GET", format!("/api/pages/{archived}"), "").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");
    // A row limit is filled past the pages left out.
    let (_, text) = call(
        true,
        "POST",
        "/api/pages/search".into(),
        r#"{"query":"Atlas","limit":1}"#,
    )
    .await;
    assert!(text.contains(&ids[0]), "{text}");
    // A folder record that is missing or damaged leaves the directory no pages.
    for damaged in [true, false] {
        if damaged {
            std::fs::write(control.join("state.json"), "damaged").unwrap();
        } else {
            std::fs::remove_file(control.join("state.json")).unwrap();
        }
        let (status, text) = call(true, "GET", format!("/api/pages/{}", ids[0]), "").await;
        assert!(!status.is_success() && !text.contains("May"), "{text}");
        let (status, _) = call(false, "GET", format!("/api/pages/{}", ids[0]), "").await;
        assert!(status.is_success());
    }
    // A page that was in a folder named Rules is left out after anyone moves
    // it on, also once the folder's record was lost and written anew.
    std::fs::write(control.join("state.json"), &plain).unwrap();
    for folder in ["Rules", "Notes"] {
        std::fs::create_dir(pages.join(folder)).unwrap();
    }
    let page = db.get_page(&ids[0]).await.unwrap().unwrap();
    wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(pages.clone(), &db)
        .write_page_gated(&db, &page)
        .await
        .unwrap();
    let uri = format!("/api/pages/{}", ids[0]);
    let (status, text) = call(true, "GET", uri.clone(), "").await;
    assert!(status.is_success(), "{text}");
    for (from, to) in [("", "Rules"), ("Rules/", "Notes")] {
        let body = serde_json::json!({
            "expected_storage_path": format!("{from}atlas-plan.md"),
            "folder_path": to,
            "operation_id": format!("to-{to}"),
        });
        let (status, text) = call(false, "POST", format!("{uri}/move"), &body.to_string()).await;
        assert!(status.is_success(), "{text}");
    }
    // A draft is left out too, and one started in such a folder stays out once
    // the folder is deleted and the page published outside it.
    std::fs::create_dir_all(pages.join("Rules/Temporary")).unwrap();
    let id = "page_00000000-0000-4000-8000-00000000c012";
    let draft = db
        .create_page_draft_with_id_in_registered_space_and_folder(
            id,
            "Atlas habit",
            "Atlas zebra habit",
            None,
            "Rules/Temporary",
        )
        .await
        .unwrap();
    let uri_draft = format!("/api/pages/{id}");
    let (status, text) = call(true, "GET", uri_draft.clone(), "").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");
    let by_the_person = Request::post("/api/knowledge/folders/delete")
        .header("content-type", "application/json")
        .header(wenlan_types::requests::CALLER_HEADER, "person")
        .header(
            wenlan_types::requests::PERSON_KEY_HEADER,
            crate::person_key::test_key(),
        )
        .body(Body::from(
            r#"{"path":"Rules/Temporary","archive_pages":true}"#,
        ))
        .unwrap();
    let status = app.clone().oneshot(by_the_person).await.unwrap().status();
    assert!(status.is_success(), "{status}");
    db.publish_page_draft(id, draft.version).await.unwrap();
    let (status, text) = call(false, "GET", uri_draft.clone(), "").await;
    assert!(status.is_success(), "{text}");
    let (status, text) = call(true, "GET", uri_draft, "").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{text}");
    for lost in [false, true] {
        if lost {
            std::fs::write(control.join("state.json"), &plain).unwrap();
        }
        let (status, text) = call(true, "GET", uri.clone(), "").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "lost: {lost} {text}");
    }
}
