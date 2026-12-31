// SPDX-License-Identifier: Apache-2.0
//! Who counts as the person (UX-SKILL-13, UX-SKILL-14): the marker is
//! believed only next to the person key.

use super::*;
use axum::body::Body;
use axum::http::{HeaderValue, Request as HttpRequest, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;
use wenlan_core::{db::MemoryDB, events::NoopEmitter};
use wenlan_types::requests::PERSON_CALLER_VALUE;

#[path = "../../wenlan-core/src/private_data_test.rs"]
mod private_data_test;
pub(crate) use private_data_test::private_data_dir;

#[test]
fn a_person_key_is_saved_in_a_private_data_folder() {
    let dir = private_data_dir();
    let key = PersonKey::load_or_create(dir.path()).unwrap();
    let saved = wenlan_core::person_key::read(dir.path()).unwrap();
    assert!(key.believes(saved.as_bytes()));
    assert_eq!(
        wenlan_core::person_key::readable_by_others(dir.path()),
        None
    );
}

fn marked(key: Option<&str>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(CALLER_HEADER, HeaderValue::from_static(PERSON_CALLER_VALUE));
    if let Some(key) = key {
        headers.insert(PERSON_KEY_HEADER, HeaderValue::from_str(key).unwrap());
    }
    headers
}

fn sifted(key: Option<&PersonKey>, mut headers: HeaderMap) -> HeaderMap {
    sift(key, &mut headers);
    headers
}

#[test]
fn ux_skill_13_right_key_counts_as_the_person() {
    let key = PersonKey::new("ab".repeat(32));
    let headers = sifted(Some(&key), marked(Some(&"ab".repeat(32))));
    assert!(crate::memory_routes::caller_is_person(&headers));
    assert!(
        !headers.contains_key(PERSON_KEY_HEADER),
        "the key never reaches a handler"
    );
    // An agent name still makes it an AI tool's, key or not.
    let mut named = marked(Some(&"ab".repeat(32)));
    named.insert("x-agent-name", HeaderValue::from_static("claude-code"));
    assert!(!crate::memory_routes::caller_is_person(&sifted(
        Some(&key),
        named
    )));
}

#[test]
fn ux_skill_13_missing_key_is_an_unnamed_caller() {
    let key = PersonKey::new("ab".repeat(32));
    let headers = sifted(Some(&key), marked(None));
    assert!(!crate::memory_routes::caller_is_person(&headers));
    assert!(
        !headers.contains_key(CALLER_HEADER),
        "the same as a request that never had the marker"
    );
}

#[test]
fn mcp_marker_is_preserved_without_counting_as_person() {
    let mut headers = HeaderMap::new();
    headers.insert(
        CALLER_HEADER,
        HeaderValue::from_static(wenlan_types::requests::MCP_CALLER_VALUE),
    );
    let headers = sifted(None, headers);
    assert_eq!(
        headers[CALLER_HEADER],
        wenlan_types::requests::MCP_CALLER_VALUE
    );
    assert!(!crate::memory_routes::caller_is_person(&headers));
    let mut forwarded = headers;
    forwarded.insert(
        crate::team_actor::SECRET_HEADER,
        HeaderValue::from_static("guess"),
    );
    assert!(!sifted(None, forwarded).contains_key(CALLER_HEADER));
}

#[test]
fn ux_skill_13_wrong_key_is_an_unnamed_caller() {
    let key = PersonKey::new("ab".repeat(32));
    for wrong in [
        "ac".repeat(32),
        "AB".repeat(32),
        "ab".repeat(31),
        String::new(),
        "person".to_string(),
    ] {
        let headers = sifted(Some(&key), marked(Some(&wrong)));
        assert!(
            !crate::memory_routes::caller_is_person(&headers),
            "{wrong:?}"
        );
        assert!(!headers.contains_key(PERSON_KEY_HEADER));
    }
}

#[test]
fn ux_skill_13_no_key_set_believes_nobody() {
    let headers = sifted(None, marked(Some(&"ab".repeat(32))));
    assert!(!crate::memory_routes::caller_is_person(&headers));
}

#[test]
fn ux_skill_13_team_forwarded_call_never_counts_as_the_person() {
    let key = PersonKey::new("ab".repeat(32));
    let mut headers = marked(Some(&"ab".repeat(32)));
    headers.insert(
        crate::team_actor::SECRET_HEADER,
        HeaderValue::from_str(crate::team_actor::secret()).unwrap(),
    );
    headers.insert(
        crate::team_actor::KIND_HEADER,
        HeaderValue::from_static("person"),
    );
    headers.insert(
        crate::team_actor::MEMBER_HEADER,
        HeaderValue::from_static("m-amy"),
    );
    let headers = sifted(Some(&key), headers);
    assert!(!crate::memory_routes::caller_is_person(&headers));
    // A forged team header with no real secret does not help either.
    let mut forged = marked(Some(&"ab".repeat(32)));
    forged.insert(
        crate::team_actor::SECRET_HEADER,
        HeaderValue::from_static("guess"),
    );
    assert!(!crate::memory_routes::caller_is_person(&sifted(
        Some(&key),
        forged
    )));
}

#[test]
fn ux_skill_13_a_browser_pass_works_once() {
    let key = PersonKey::new("ab".repeat(32));
    let pass = key.new_browser_pass().unwrap();
    assert!(wenlan_types::person_key::well_formed(&pass));
    assert_ne!(pass, "ab".repeat(32), "a pass is not the key");
    assert!(key.redeem_browser_pass(&"cd".repeat(32)).is_none());
    let token = key.redeem_browser_pass(&pass).expect("a session token");
    assert_ne!(token, "ab".repeat(32), "the page never gets the key");
    assert!(key.believes(token.as_bytes()));
    assert!(key.redeem_browser_pass(&pass).is_none(), "used up");
    // Asking for many keeps only the newest few.
    let first = key.new_browser_pass().unwrap();
    for _ in 0..MAX_PASSES {
        key.new_browser_pass().unwrap();
    }
    assert!(key.redeem_browser_pass(&first).is_none());
    assert!(
        !format!("{key:?}").contains("ab"),
        "Debug never shows the key"
    );
}

fn state() -> SharedState {
    Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()))
}

async fn send(
    path: &str,
    caller: Option<&str>,
    key: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let mut request = HttpRequest::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json");
    if let Some(caller) = caller {
        request = request.header(CALLER_HEADER, caller);
    }
    if let Some(key) = key {
        request = request.header(PERSON_KEY_HEADER, key);
    }
    let response = crate::router::build_router(state())
        .oneshot(request.body(Body::from("{}")).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

fn refusal(answer: &serde_json::Value) -> &str {
    answer["error"].as_str().unwrap_or_default()
}

/// UX-SKILL-14 / card accept at the daemon's own door: a card is accepted
/// only by a request with the marker and the right key.
#[tokio::test]
async fn ux_skill_14_router_believes_the_marker_only_with_the_right_key() {
    let right = test_key();
    let accept = "/api/memory/revision/no-such-card/accept";
    for (caller, key) in [
        (Some(PERSON_CALLER_VALUE), None),
        (Some(PERSON_CALLER_VALUE), Some("ac".repeat(32))),
        (None, Some(right.to_string())),
    ] {
        let (status, answer) = send(accept, caller, key.as_deref()).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{caller:?} {key:?}"
        );
        assert!(
            refusal(&answer).starts_with("card_needs_the_person"),
            "{answer}"
        );
    }
    // With the right key the person check passes; this test daemon has no
    // store, so the answer is that, not the refusal.
    let (_, answer) = send(accept, Some(PERSON_CALLER_VALUE), Some(right)).await;
    assert!(
        !refusal(&answer).starts_with("card_needs_the_person"),
        "{answer}"
    );
}

/// UX-SKILL-13: the browser pass is the person's, and it is not the key.
#[tokio::test]
async fn ux_skill_13_browser_pass_route_needs_the_person() {
    let right = test_key();
    let path = "/api/person/browser-pass";
    let (status, answer) = send(path, Some(PERSON_CALLER_VALUE), None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(refusal(&answer).starts_with("browser_pass_needs_the_person"));
    let (status, answer) = send(path, Some(PERSON_CALLER_VALUE), Some(right)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let pass = answer["pass"].as_str().unwrap();
    assert!(wenlan_types::person_key::well_formed(pass));
    assert!(!answer.to_string().contains(right), "never the key itself");
}

/// GET /api/person/here answers whether the asking tab counts as the
/// person: only with the marker and the key, a session token or the cookie,
/// and never for an AI tool.
#[tokio::test]
async fn person_here_says_whether_the_tab_counts_as_the_person() {
    let right = test_key();
    let (cookie_name, cookie_value) = installed().unwrap().browser_cookie();
    let cookie = format!("{cookie_name}={cookie_value}");
    let cases: [(&[(&str, &str)], bool); 5] = [
        (&[], false),
        (&[(CALLER_HEADER, PERSON_CALLER_VALUE)], false),
        (
            &[
                (CALLER_HEADER, PERSON_CALLER_VALUE),
                (PERSON_KEY_HEADER, right),
            ],
            true,
        ),
        (
            &[(CALLER_HEADER, PERSON_CALLER_VALUE), ("cookie", &cookie)],
            true,
        ),
        (
            &[
                (CALLER_HEADER, PERSON_CALLER_VALUE),
                (PERSON_KEY_HEADER, right),
                ("x-agent-name", "claude-code"),
            ],
            false,
        ),
    ];
    for (headers, expected) in cases {
        let mut request = HttpRequest::builder().method("GET").uri("/api/person/here");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = crate::router::build_router(state())
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{headers:?}");
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let answer: PersonHereResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(answer.person, expected, "{headers:?}");
    }
}

async fn send_with(
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (StatusCode, serde_json::Value) {
    let mut request = HttpRequest::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = crate::router::build_router(state())
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn team_library_person_only_routes_refuse_ai_and_missing_key() {
    let preview = r#"{"action":"preview","draft":{"kind":"memory","title":"t","body":"b","authorship":null,"space_id":null,"item_id":null,"expected_revision":null,"memories":[],"private_source":false,"brief":false},"originals":[]}"#;
    let requests = [
        (
            "GET",
            "/api/team/library/draft?kind=memory&id=memory-1",
            "{}",
        ),
        ("POST", "/api/team/library/terminal", preview),
        (
            "POST",
            "/api/team/library/terminal",
            r#"{"action":"publish","preview_id":"preview-1"}"#,
        ),
    ];
    for (method, path, body) in requests {
        let request = |agent: bool| {
            let mut request = HttpRequest::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .header(CALLER_HEADER, PERSON_CALLER_VALUE);
            if agent {
                request = request.header("x-agent-name", "claude-code");
            }
            request.body(Body::from(body)).unwrap()
        };
        let response = crate::router::build_router(state())
            .oneshot(request(true))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::FORBIDDEN,
            "AI {method} {path}"
        );

        let response = crate::router::build_router(state())
            .oneshot(request(false))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::FORBIDDEN,
            "missing key {method} {path}"
        );
    }
}

#[tokio::test]
async fn team_library_draft_and_spaces_are_routed_person_only() {
    let scratch = tempfile::tempdir().unwrap();
    if !in_isolated_child(
        "person_key::person_key_test::team_library_draft_and_spaces_are_routed_person_only",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }

    let key = test_key();
    let team_path = wenlan_core::team::team_path();
    wenlan_core::team::ensure_owner(&team_path, "Owner").unwrap();
    let library = wenlan_core::team_library::Library::new(team_path, false);
    library
        .create_group(
            &wenlan_core::team::read_team(&wenlan_core::team::team_path())
                .unwrap()
                .members[0]
                .id,
            "Product",
            false,
        )
        .unwrap();

    let root = std::path::PathBuf::from(std::env::var("WENLAN_DATA_DIR").unwrap());
    let db = Arc::new(
        MemoryDB::new(&root.join("db"), Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    db.create_space("Product", None, false).await.unwrap();
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "memory-1".into(),
        title: "A cited memory".into(),
        content: "The source text.".into(),
        confirmed: Some(true),
        ..Default::default()
    }])
    .await
    .unwrap();
    let page = wenlan_core::post_write::create_page_with_floor(
        &db,
        wenlan_types::requests::CreateConceptRequest {
            title: "A shareable page".into(),
            content: "A page body.".into(),
            summary: None,
            entity_id: None,
            space: Some("Product".into()).into(),
            source_memory_ids: vec!["memory-1".into()],
            creation_kind: Some("authored".into()),
            workspace: Some("Product".into()),
        },
        "fixture",
        None,
        1,
    )
    .await
    .unwrap();
    db.set_page_citations(
        &page.id,
        Some(r#"[{"source_kind":"memory","locator":"wenlan:memory-1@1","historical":false}]"#),
    )
    .await
    .unwrap();

    let state = state();
    state.write().await.db = Some(db);
    let app = crate::router::build_router(state);
    async fn get(
        app: &crate::router::AppRouter,
        path: &str,
        key: Option<&str>,
        agent: bool,
    ) -> StatusCode {
        let mut request = HttpRequest::builder()
            .method("GET")
            .uri(path)
            .header(CALLER_HEADER, PERSON_CALLER_VALUE);
        if let Some(key) = key {
            request = request.header(PERSON_KEY_HEADER, key);
        }
        if agent {
            request = request.header("x-agent-name", "claude-code");
        }
        app.clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }
    let draft_path = format!("/api/team/library/draft?kind=page&id={}", page.id);
    let sent_path = format!("/api/team/library/sent?kind=page&id={}", page.id);
    for path in [
        draft_path.as_str(),
        "/api/team/library/spaces",
        "/api/team/library/reach",
        sent_path.as_str(),
    ] {
        assert_eq!(
            get(&app, path, Some(key), true).await,
            StatusCode::FORBIDDEN,
            "AI {path}"
        );
        assert_eq!(
            get(&app, path, None, false).await,
            StatusCode::FORBIDDEN,
            "missing key {path}"
        );
        assert_eq!(
            get(&app, path, Some(&"0f".repeat(32)), false).await,
            StatusCode::FORBIDDEN,
            "wrong key {path}"
        );
        assert_eq!(
            get(&app, path, Some(key), false).await,
            StatusCode::OK,
            "person {path}"
        );
    }
    // What the person's own `wenlan team status` reads: the Space and who has it.
    let request = HttpRequest::builder()
        .uri("/api/team/library/reach")
        .header(CALLER_HEADER, PERSON_CALLER_VALUE)
        .header(PERSON_KEY_HEADER, key);
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let reach: wenlan_types::team_library::TeamLibraryReach =
        serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reach.spaces, ["Product"]);
    assert!(reach
        .members
        .values()
        .any(|open| open[0].space == "Product"));

    // The owner's own app lists and opens what lives only in the team library.
    let owner = wenlan_core::team::read_team(&wenlan_core::team::team_path())
        .unwrap()
        .members[0]
        .id
        .clone();
    let publish = |title: &str, space_id: Option<String>| {
        let preview = library
            .preview(
                &owner,
                wenlan_types::team_library::TeamPublication {
                    kind: wenlan_types::team_library::TeamItemKind::Page,
                    title: title.into(),
                    body: "Shared words.".into(),
                    authorship: None,
                    space_id,
                    item_id: None,
                    expected_revision: None,
                    memories: Vec::new(),
                    private_source: false,
                    brief: false,
                },
            )
            .unwrap();
        library.publish(&owner, preview).unwrap()
    };
    let space = library.reader(&owner, None).unwrap().space("Product");
    let whole = publish("For everyone", None);
    publish("For Product", space);
    let read = |path: String, agent: bool| {
        let app = app.clone();
        async move {
            let mut request = HttpRequest::builder()
                .uri(path)
                .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                .header(PERSON_KEY_HEADER, key);
            if agent {
                request = request.header("x-agent-name", "claude-code");
            }
            let response = app
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (
                status,
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default(),
            )
        }
    };
    let (_, listed) = read("/api/team/joined/library".into(), false).await;
    assert_eq!(listed["teams"].as_array().unwrap().len(), 1);
    let team = &listed["teams"][0];
    assert_eq!(team["library"]["state"], "ready");
    assert_eq!(team["library"]["team_pages"][0]["title"], "For everyone");
    assert_eq!(team["library"]["spaces"][0]["space"]["name"], "Product");
    assert_eq!(
        team["library"]["spaces"][0]["pages"][0]["title"],
        "For Product"
    );
    let page_path = format!("/api/team/joined/{}/pages/{}", whole.team_id, whole.item_id);
    let (_, opened) = read(page_path.clone(), false).await;
    assert_eq!(opened["state"], "ready");
    assert_eq!(opened["page"]["body"], "Shared words.");
    let (_, gone) = read(
        format!("/api/team/joined/{}/pages/no-such-page", whole.team_id),
        false,
    )
    .await;
    assert_eq!(gone["state"], "not_shared");
    assert_eq!(read(page_path, true).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn team_library_person_only_routes_refuse_an_external_bind() {
    let scratch = tempfile::tempdir().unwrap();
    if !in_isolated_child(
        "person_key::person_key_test::team_library_person_only_routes_refuse_an_external_bind",
        &[
            ("WENLAN_NO_AUTOSTART", "1"),
            ("WENLAN_BIND_ADDR", "0.0.0.0:17917"),
        ],
        scratch.path(),
    ) {
        return;
    }
    let key = test_key();
    let app = crate::router::build_router(state());
    for path in [
        "/api/team/library/draft?kind=page&id=page-1",
        "/api/team/library/spaces",
        "/api/team/library/reach",
        "/api/team/library/sent?kind=page&id=page-1",
    ] {
        let request = HttpRequest::builder()
            .method("GET")
            .uri(path)
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, key);
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
}

/// The marker with no key, and with a wrong one, at each door only the
/// person may use.
fn marker_without_the_key() -> Vec<Vec<(&'static str, String)>> {
    vec![
        vec![(CALLER_HEADER, PERSON_CALLER_VALUE.to_string())],
        vec![
            (CALLER_HEADER, PERSON_CALLER_VALUE.to_string()),
            (PERSON_KEY_HEADER, "0f".repeat(32)),
        ],
    ]
}

/// UX-SKILL-13: installing, taking in and removing a skill at the daemon's
/// own door need the key next to the marker.
#[tokio::test]
async fn ux_skill_13_skill_changes_refuse_the_marker_without_the_right_key() {
    test_key();
    let install = serde_json::to_string(&wenlan_types::skill_registry::SkillInstallRequest {
        source: "o/r".into(),
        skill_id: "meeting-notes".into(),
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        repo_path: "skills/meeting-notes".into(),
        scope: wenlan_types::skill_registry::Scope::All,
    })
    .unwrap();
    for (path, body) in [
        ("/api/skills/registry/install", install.as_str()),
        ("/api/skills/registry/import", r#"{"names":["my-review"]}"#),
        ("/api/skills/registry/share", r#"{"name":"my-review"}"#),
        ("/api/skills/registry/share/undo", r#"{"name":"my-review"}"#),
        (
            "/api/skills/registry/share/dismiss",
            r#"{"name":"my-review"}"#,
        ),
        ("/api/skills/registry/remove", r#"{"name":"meeting-notes"}"#),
    ] {
        for headers in marker_without_the_key() {
            let headers: Vec<_> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
            let (status, answer) = send_with(path, &headers, body).await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{path} {headers:?}"
            );
            assert!(
                refusal(&answer).starts_with("skills_need_the_person"),
                "{path}: {answer}"
            );
        }
    }
    // With the right key the person check passes: this skill is not held.
    let (_, answer) = send_with(
        "/api/skills/registry/remove",
        &[
            (CALLER_HEADER, PERSON_CALLER_VALUE),
            (PERSON_KEY_HEADER, test_key()),
        ],
        r#"{"name":"meeting-notes"}"#,
    )
    .await;
    assert!(
        !refusal(&answer).starts_with("skills_need_the_person"),
        "{answer}"
    );
}

#[tokio::test]
async fn ux_skill_56_bring_in_undo_requires_the_person_key() {
    test_key();
    for headers in marker_without_the_key() {
        let headers: Vec<_> = headers
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let (status, _) = send_with(
            "/api/rules/personal/history/missing/undo-bring-in",
            &headers,
            r#"{}"#,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

/// UX-SKILL-14: the app's one-press Remove of a saved rule needs the key;
/// without it the request is an unnamed caller's, which must quote the
/// person's words.
#[tokio::test]
async fn ux_skill_14_one_press_rule_remove_refuses_the_marker_without_the_right_key() {
    test_key();
    let path = "/api/skills/rules/0123456789abcdef01234567/remove";
    let press = r#"{"person_asked":""}"#;
    for headers in marker_without_the_key() {
        let headers: Vec<_> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
        let (status, answer) = send_with(path, &headers, press).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{headers:?}");
        assert!(
            refusal(&answer).contains("person_asked must quote"),
            "{answer}"
        );
    }
    // With the key the press is the person's: it gets past the words (this
    // test daemon has no store, so the answer is that).
    let (_, answer) = send_with(
        path,
        &[
            (CALLER_HEADER, PERSON_CALLER_VALUE),
            (PERSON_KEY_HEADER, test_key()),
        ],
        press,
    )
    .await;
    assert!(!refusal(&answer).contains("person_asked"), "{answer}");
}

/// UX-SKILL-13: a call the team gate forwards is never the person's, even
/// with the marker and the right key, at the daemon's own door.
#[tokio::test]
async fn ux_skill_13_router_never_counts_a_team_forwarded_call_as_the_person() {
    use wenlan_core::{db::MemoryDB, events::NoopEmitter};

    const SPACE: &str = "Project";
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(dir.path(), Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    db.create_space(SPACE, None, false).await.unwrap();
    let draft = db
        .create_page_draft("My note", "I wrote this.", Some(SPACE), None)
        .await
        .unwrap();
    db.publish_page_draft(&draft.id, draft.version)
        .await
        .unwrap();
    let state = state();
    state.write().await.db = Some(db);
    let app = crate::router::build_router(state);
    let archive = |forwarded| {
        // This page route admits a forwarded call and consults the person marker.
        let mut request = HttpRequest::builder()
            .method("DELETE")
            .uri(format!("/api/pages/{}", draft.id))
            .header(crate::space_header::HEADER_NAME, SPACE)
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, test_key());
        if forwarded {
            request = request
                .header(
                    crate::team_actor::SECRET_HEADER,
                    crate::team_actor::secret(),
                )
                .header(crate::team_actor::KIND_HEADER, "person")
                .header(crate::team_actor::MEMBER_HEADER, "m-amy");
        }
        app.clone().oneshot(request.body(Body::empty()).unwrap())
    };
    let member = archive(true).await.unwrap();
    assert_eq!(member.status(), StatusCode::FORBIDDEN);
    let bytes = axum::body::to_bytes(member.into_body(), 64 * 1024)
        .await
        .unwrap();
    let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(answer["code"], "page_is_the_persons", "{answer}");
    assert_eq!(archive(false).await.unwrap().status(), StatusCode::OK);
}

/// UX-SKILL-13: the browser's session token works at the door like the
/// key, and a key holder that starts afresh (a restarted daemon) does not
/// know it.
#[tokio::test]
async fn ux_skill_13_browser_session_token_works_and_dies_with_the_daemon() {
    test_key();
    let daemon = installed().expect("a key is set");
    let pass = daemon.new_browser_pass().unwrap();
    let token = daemon.redeem_browser_pass(&pass).unwrap();
    let accept = "/api/memory/revision/no-such-card/accept";
    let (_, answer) = send_with(
        accept,
        &[
            (CALLER_HEADER, PERSON_CALLER_VALUE),
            (PERSON_KEY_HEADER, &token),
        ],
        "{}",
    )
    .await;
    assert!(
        !refusal(&answer).starts_with("card_needs_the_person"),
        "{answer}"
    );
    let restarted = PersonKey::new(test_key().to_string());
    assert!(!restarted.believes(token.as_bytes()));
}

/// The repair router has no route only the person may use, so the gate's
/// effect cannot be seen there through a request; this pins that both
/// builders put it in front of every route.
#[test]
fn both_routers_put_the_person_gate_in_front_of_every_route() {
    let source = include_str!("router.rs");
    let builders = [
        "pub fn build_router_with_shutdown(",
        "pub fn build_repair_router(",
    ];
    for builder in builders {
        let start = source.find(builder).expect(builder);
        let body = &source[start..];
        let end = body.find("\n}\n").expect("builder end");
        assert!(
            body[..end].contains(".layer(axum::middleware::from_fn(crate::person_key::gate))"),
            "{builder} has no person gate"
        );
    }
}

/// Which AI tools get the rules, and the rule files in the person's home
/// folder, are the person's to see: a program on this computer without the
/// key (or with a wrong one) is refused before anything is read.
#[tokio::test]
async fn rules_delivery_needs_the_person_key() {
    test_key();
    async fn get(headers: &[(&str, &str)]) -> (StatusCode, serde_json::Value) {
        let mut request = HttpRequest::builder()
            .method("GET")
            .uri("/api/skills/delivery");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = crate::router::build_router(state())
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }
    let mut strangers: Vec<Vec<(&str, String)>> = vec![vec![]];
    strangers.extend(marker_without_the_key());
    for headers in strangers {
        let headers: Vec<_> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
        let (status, answer) = get(&headers).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{headers:?}");
        assert!(
            refusal(&answer).starts_with("rules_delivery_needs_the_person"),
            "{headers:?}: {answer}"
        );
    }
    // With the key the person check passes (this test daemon has no store).
    let (_, answer) = get(&[
        (CALLER_HEADER, PERSON_CALLER_VALUE),
        (PERSON_KEY_HEADER, test_key()),
    ])
    .await;
    assert!(
        !refusal(&answer).starts_with("rules_delivery_needs_the_person"),
        "{answer}"
    );
}

#[tokio::test]
async fn rulesync_router_rejects_session_on_person_only_routes() {
    let scratch = tempfile::tempdir().unwrap();
    if !in_isolated_child(
        "person_key::person_key_test::rulesync_router_rejects_session_on_person_only_routes",
        &[],
        scratch.path(),
    ) {
        return;
    }
    let app = crate::router::build_router(state());
    // Adopt is not person-only: an AI session may adopt a confirmed preview
    // (rulesync_ai_adoption_requires_the_current_confirmed_plan).
    for (path, body) in [
        ("/api/rules/setup/restore", "{}"),
        (
            "/api/rules/setup/review",
            r#"{"id":"test","action":"dismiss"}"#,
        ),
        (
            "/api/rules/setup/shared-edits/decide",
            r#"{"id":"test","send":true}"#,
        ),
    ] {
        for identity in ["session", "agent"] {
            let mut request = HttpRequest::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/json")
                .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                .header(PERSON_KEY_HEADER, test_key());
            if identity == "agent" {
                request = request.header("x-agent-name", "codex");
            } else {
                request = request.header(wenlan_types::SESSION_HEADER, "codex:fixture");
            }
            let request = request.body(Body::from(body)).unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            let bytes = axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap();
            let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert!(
                refusal(&answer).contains("only the person using the daemon"),
                "{path}: {answer}"
            );
        }
    }
}

/// PR5 design test 5 (server half): the team host's Rules review answers
/// only the person, never an AI session or a named agent.
#[tokio::test]
async fn team_rules_routes_refuse_an_ai_tool() {
    let scratch = tempfile::tempdir().unwrap();
    if !in_isolated_child(
        "person_key::person_key_test::team_rules_routes_refuse_an_ai_tool",
        &[("WENLAN_RULESYNC", "1")],
        scratch.path(),
    ) {
        return;
    }
    // This computer hosts a team, so the person's own read succeeds: a
    // refusal below is the person gate's, not a missing team.
    let settings = wenlan_core::shared_space::settings_path();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    wenlan_core::team::ensure_owner(
        &settings.with_file_name(wenlan_core::team::TEAM_FILE),
        "Owner",
    )
    .unwrap();
    let app = crate::router::build_router(state());
    let person = HttpRequest::builder()
        .uri("/api/team/rules/shared")
        .header(CALLER_HEADER, PERSON_CALLER_VALUE)
        .header(PERSON_KEY_HEADER, test_key())
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(person).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // The host receives no team Rules from its own team, and says it hosts.
    let person = HttpRequest::builder()
        .uri("/api/team/rules/received")
        .header(CALLER_HEADER, PERSON_CALLER_VALUE)
        .header(PERSON_KEY_HEADER, test_key())
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(person).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
        serde_json::json!({"teams": [], "hosts_team": true})
    );
    // The person's own Everywhere switch reaches the core: on the host
    // there is no team to switch.
    let person = HttpRequest::builder()
        .method("PUT")
        .uri("/api/team/rules/everywhere")
        .header("content-type", "application/json")
        .header(CALLER_HEADER, PERSON_CALLER_VALUE)
        .header(PERSON_KEY_HEADER, test_key())
        .body(Body::from(r#"{"on":false}"#))
        .unwrap();
    let response = app.clone().oneshot(person).await.unwrap();
    assert!(response.status().is_client_error(), "{}", response.status());
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(refusal(&answer).contains("on no team"), "{answer}");
    // An offer to the team's Rules is open to an AI tool too (UX-RULE-SHARE-5),
    // but this computer hosts the team: every caller is told to propose here.
    for identity in ["person", "agent", "ai-tool"] {
        let request = HttpRequest::builder()
            .method("POST")
            .uri("/api/team/rules/offer")
            .header("content-type", "application/json");
        let request = match identity {
            "person" => request
                .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                .header(PERSON_KEY_HEADER, test_key()),
            "agent" => request.header("x-agent-name", "codex"),
            _ => request.header(CALLER_HEADER, wenlan_types::requests::MCP_CALLER_VALUE),
        };
        let request = request
            .body(Body::from(r#"{"space":"everyone","markdown":"- A rule"}"#))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{identity}"
        );
        let bytes = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            refusal(&answer),
            wenlan_core::shared_space::OFFER_ON_THE_HOST,
            "{identity}: {answer}"
        );
    }
    // So is an offer of a change to a team skill (UX-SKILL-SHARE-4): on the
    // computer that hosts the team, every caller is told to share here.
    for identity in ["person", "agent", "ai-tool"] {
        let request = HttpRequest::builder()
            .method("POST")
            .uri("/api/team/skills/offer")
            .header("content-type", "application/json");
        let request = match identity {
            "person" => request
                .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                .header(PERSON_KEY_HEADER, test_key()),
            "agent" => request.header("x-agent-name", "codex"),
            _ => request.header(CALLER_HEADER, wenlan_types::requests::MCP_CALLER_VALUE),
        };
        let request = request
            .body(Body::from(
                r#"{"name":"ship","files":[{"path":"SKILL.md","text":"---\nname: ship\ndescription: Ship it.\n---\nGo.\n"}]}"#,
            ))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{identity}"
        );
        let bytes = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            refusal(&answer),
            wenlan_types::team::team_choice::SKILL_OFFER_ON_THE_HOST,
            "{identity}: {answer}"
        );
    }
    for (method, path, body) in [
        ("GET", "/api/team/rules/received", ""),
        ("PUT", "/api/team/rules/everywhere", r#"{"on":false}"#),
        ("GET", "/api/team/rules/shared", ""),
        (
            "POST",
            "/api/team/rules/share",
            r#"{"space":"everyone","heading":"Rule"}"#,
        ),
        (
            "POST",
            "/api/team/rules/unshare",
            r#"{"space":"everyone","heading":"Rule"}"#,
        ),
        ("GET", "/api/team/skills/shared", ""),
        (
            "POST",
            "/api/team/skills/share",
            r#"{"name":"ship","space":"everyone"}"#,
        ),
        ("POST", "/api/team/skills/unshare", r#"{"name":"ship"}"#),
        (
            "POST",
            "/api/team/skills/offers/abc/decision",
            r#"{"accept":true}"#,
        ),
        ("POST", "/api/team/rules/proposals", "{}"),
        (
            "POST",
            "/api/team/rules/propose",
            r#"{"space":"Roadmap","markdown":"- A rule"}"#,
        ),
        (
            "POST",
            "/api/team/rules/proposals/abc/decision",
            r#"{"accept":true}"#,
        ),
        (
            "POST",
            "/api/team/rules/locks",
            r#"{"space":"everyone","heading":"Rule","reason":"safety","head":"abc","undo":""}"#,
        ),
        (
            "POST",
            "/api/team/rules/unlock",
            r#"{"space":"everyone","heading":"Rule","undo":""}"#,
        ),
    ] {
        for identity in ["session", "agent", "unproven", "ai-tool"] {
            let mut request = HttpRequest::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json");
            request = match identity {
                "agent" => request
                    .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                    .header(PERSON_KEY_HEADER, test_key())
                    .header("x-agent-name", "codex"),
                "session" => request
                    .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                    .header(PERSON_KEY_HEADER, test_key())
                    .header(wenlan_types::SESSION_HEADER, "codex:fixture"),
                "ai-tool" => {
                    request.header(CALLER_HEADER, wenlan_types::requests::MCP_CALLER_VALUE)
                }
                // Says it is the person without the person's key.
                _ => request.header(CALLER_HEADER, PERSON_CALLER_VALUE),
            };
            let request = request.body(Body::from(body)).unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap();
            let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            // Every caller here, the one without the person's key included,
            // is stopped by the person gate itself.
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{path} {identity}: {answer}"
            );
            let expected = if path.ends_with("/received") {
                "only the person using the daemon on this computer can see the team Rules it received"
            } else if path.contains("/skills/") {
                "only the person using the daemon on this computer can share skills with the team"
            } else if path.ends_with("/everywhere") {
                "only the person using the daemon on this computer can switch a team's Everywhere rules"
            } else if path.ends_with("/locks") || path.ends_with("/unlock") {
                wenlan_types::team::team_lock::ONLY_THE_PERSON
            } else {
                "only the person using the daemon on this computer can review the team's Rules"
            };
            assert_eq!(refusal(&answer), expected, "{path} {identity}: {answer}");
            if path.contains("share") || path.contains("lock") {
                // The share screens key their own wording on the code.
                assert_eq!(answer["code"], "only_person", "{path}: {answer}");
            }
        }
    }
}

#[tokio::test]
async fn rulesync_shared_edits_get_does_not_write_answers() {
    let scratch = tempfile::tempdir().unwrap();
    if !in_isolated_child(
        "person_key::person_key_test::rulesync_shared_edits_get_does_not_write_answers",
        &[],
        scratch.path(),
    ) {
        return;
    }
    let data = std::path::PathBuf::from(std::env::var_os("WENLAN_DATA_DIR").unwrap());
    std::fs::create_dir_all(&data).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let key_temp =
        crate::rulesync_routes::seed_recorded_key_temp_for_shared_edits_get_test().unwrap();
    let key_temp_bytes = std::fs::read(&key_temp).unwrap();
    let key_temp_mtime = std::fs::metadata(&key_temp).unwrap().modified().unwrap();
    let path = data.join("shared-edit-answers.json");
    let bytes = br#"{"format":1,"waiting":{},"answers":{}}"#;
    std::fs::write(&path, bytes).unwrap();
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    let request = HttpRequest::builder()
        .uri("/api/rules/setup/shared-edits")
        .header(CALLER_HEADER, PERSON_CALLER_VALUE)
        .header(PERSON_KEY_HEADER, test_key())
        .body(Body::empty())
        .unwrap();
    let response = crate::router::build_router(state())
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        before
    );
    assert_eq!(std::fs::read(&key_temp).unwrap(), key_temp_bytes);
    assert_eq!(
        std::fs::metadata(&key_temp).unwrap().modified().unwrap(),
        key_temp_mtime
    );
}

/// Run one test of this file again in a child process whose data root and
/// tool-state folder are scratch, so the tool-sync switch never comes from
/// the machine's real data root. Returns false in the parent after the child
/// passed; true means "this is the child, run the body".
pub(crate) fn in_isolated_child(
    test: &str,
    envs: &[(&str, &str)],
    scratch: &std::path::Path,
) -> bool {
    if std::env::var_os("WENLAN_RULESYNC_ISOLATED_CHILD").is_some() {
        return true;
    }
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test, "--nocapture"])
        .env("WENLAN_RULESYNC_ISOLATED_CHILD", "1")
        .env("WENLAN_DATA_DIR", scratch.join("data"))
        .env("WENLAN_DEV_STATE_DIR", scratch)
        .env_remove("WENLAN_RULESYNC");
    command.envs(envs.iter().copied());
    let child = command.output().unwrap();
    assert!(
        child.status.success(),
        "{test} {envs:?}: {}{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    false
}

#[tokio::test]
async fn rulesync_router_refuses_session_when_feature_off() {
    let scratch = tempfile::tempdir().unwrap();
    if !in_isolated_child(
        "person_key::person_key_test::rulesync_router_refuses_session_when_feature_off",
        &[],
        scratch.path(),
    ) {
        return;
    }
    assert!(!wenlan_core::rulesync_personal::enabled());
    let app = crate::router::build_router(state());
    for (method, path) in [
        ("GET", "/api/rules/setup/status"),
        ("POST", "/api/rules/setup/sync"),
        ("GET", "/api/rules/setup/review"),
    ] {
        let request = HttpRequest::builder()
            .method(method)
            .uri(path)
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, test_key())
            .header(wenlan_types::SESSION_HEADER, "codex:fixture")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(
            refusal(&answer).contains(wenlan_core::rulesync_personal::SYNC_OFF),
            "{path}: {answer}"
        );
    }
}

/// Bring in is offered while tool sync is off; only the person's yes to a
/// current preview may turn it on.
#[tokio::test]
async fn ux_skill_22_a_refused_bring_in_leaves_tool_sync_off() {
    let scratch = tempfile::tempdir().unwrap();
    if !in_isolated_child(
        "person_key::person_key_test::ux_skill_22_a_refused_bring_in_leaves_tool_sync_off",
        &[("WENLAN_RULESYNC_BINARY", "/bin/false")],
        scratch.path(),
    ) {
        return;
    }
    let app = crate::router::build_router(state());
    let send = |method: &str, path: &str, body: serde_json::Value, session: bool| {
        let mut request = HttpRequest::builder()
            .method(method)
            .uri(path)
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, test_key())
            .header("content-type", "application/json");
        if session {
            request = request.header(wenlan_types::SESSION_HEADER, "codex:fixture");
        }
        let request = request.body(Body::from(body.to_string())).unwrap();
        let app = app.clone();
        async move {
            let response = app.oneshot(request).await.unwrap();
            let ok = response.status().is_success();
            let bytes = axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap();
            let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            (ok, answer)
        }
    };
    let status = || {
        send(
            "GET",
            "/api/rules/setup/status",
            serde_json::Value::Null,
            false,
        )
    };
    let (_, off) = status().await;
    assert_eq!(off["enabled"], false, "{off}");
    assert_eq!(off["can_adopt"], true, "{off}");

    let stale = serde_json::json!({ "token": "stale" });
    for session in [true, false] {
        let (ok, answer) = send("POST", "/api/rules/setup/adopt", stale.clone(), session).await;
        assert!(!ok, "{answer}");
        assert_eq!(
            refusal(&answer).contains(wenlan_core::rulesync_personal::SYNC_OFF),
            session,
            "{answer}"
        );
        assert!(!wenlan_core::rulesync_personal::enabled());
    }

    // An AI tool's Bring in waits behind other work while the person turns
    // tool sync off: it is refused, and tool sync stays off.
    wenlan_core::rulesync_personal::set_enabled(true).unwrap();
    let busy = crate::skill_grow::SKILLS_MUTATION_LOCK.lock().await;
    let waiting = send("POST", "/api/rules/setup/adopt", stale, true);
    let switch_off = async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        wenlan_core::rulesync_personal::set_enabled(false).unwrap();
        drop(busy);
    };
    let ((ok, answer), ()) = tokio::join!(waiting, switch_off);
    assert!(!ok, "{answer}");
    assert!(
        refusal(&answer).contains(wenlan_core::rulesync_personal::SYNC_OFF),
        "{answer}"
    );
    assert!(!wenlan_core::rulesync_personal::enabled());
}

#[tokio::test]
async fn rulesync_router_session_access_matrix() {
    if std::env::var_os("WENLAN_RULESYNC_ISOLATED_CHILD").is_none() {
        let scratch = tempfile::tempdir().unwrap();
        for bind in ["127.0.0.1:17917", "0.0.0.0:17917"] {
            in_isolated_child(
                "person_key::person_key_test::rulesync_router_session_access_matrix",
                &[("WENLAN_RULESYNC", "1"), ("WENLAN_BIND_ADDR", bind)],
                scratch.path(),
            );
        }
        return;
    }
    let external = std::env::var("WENLAN_BIND_ADDR")
        .unwrap()
        .starts_with("0.0.0.0");
    let app = crate::router::build_router(state());
    for (method, path) in [
        ("GET", "/api/rules/setup/status"),
        ("POST", "/api/rules/setup/sync"),
        ("GET", "/api/rules/setup/review"),
    ] {
        for key in [Some(test_key()), None, Some("wrong")] {
            let mut request = HttpRequest::builder()
                .method(method)
                .uri(path)
                .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                .header(wenlan_types::SESSION_HEADER, "codex:fixture");
            if let Some(key) = key {
                request = request.header(PERSON_KEY_HEADER, key);
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let bytes = axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap();
            let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let refused = refusal(&answer).contains("only the person using the daemon");
            assert_eq!(
                refused,
                external || key != Some(test_key()),
                "{method} {path} key={key:?}: {answer}"
            );
        }
    }
}

/// The share review learns from the draft whether this computer's team takes
/// cited memories, so it never offers boxes the host would refuse.
async fn draft_memories_shareable() -> bool {
    let key = test_key();
    let root = std::path::PathBuf::from(std::env::var("WENLAN_DATA_DIR").unwrap());
    let db = Arc::new(
        MemoryDB::new(&root.join("db"), Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: "memory-1".into(),
        title: "A cited memory".into(),
        content: "The source text.".into(),
        confirmed: Some(true),
        ..Default::default()
    }])
    .await
    .unwrap();
    let page = wenlan_core::post_write::create_page_with_floor(
        &db,
        wenlan_types::requests::CreateConceptRequest {
            title: "A shareable page".into(),
            content: "A page body.".into(),
            summary: None,
            entity_id: None,
            space: None.into(),
            source_memory_ids: vec!["memory-1".into()],
            creation_kind: Some("authored".into()),
            workspace: None,
        },
        "fixture",
        None,
        1,
    )
    .await
    .unwrap();
    let state = state();
    state.write().await.db = Some(db);
    let response = crate::router::build_router(state)
        .oneshot(
            HttpRequest::builder()
                .method("GET")
                .uri(format!("/api/team/library/draft?kind=page&id={}", page.id))
                .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                .header(PERSON_KEY_HEADER, key)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    let draft: wenlan_types::team_library::TeamDraft = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(draft.sources.len(), 1);
    draft.memories_shareable
}

#[tokio::test]
async fn team_library_draft_says_memory_sharing_is_off_by_default() {
    let scratch = tempfile::tempdir().unwrap();
    if !in_isolated_child(
        "person_key::person_key_test::team_library_draft_says_memory_sharing_is_off_by_default",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    assert!(!draft_memories_shareable().await);
}

#[tokio::test]
async fn team_library_draft_says_memory_sharing_is_on_when_the_team_takes_memories() {
    let scratch = tempfile::tempdir().unwrap();
    if !in_isolated_child(
        "person_key::person_key_test::team_library_draft_says_memory_sharing_is_on_when_the_team_takes_memories",
        &[
            ("WENLAN_NO_AUTOSTART", "1"),
            (wenlan_core::team_library::MEMORIES_ENV, "1"),
        ],
        scratch.path(),
    ) {
        return;
    }
    assert!(draft_memories_shareable().await);
}

/// A browser that signed in once (`wenlan open`) keeps counting as the
/// person through its cookie, only with the marker, only with this key's
/// cookie, and never for a call the team gate forwards.
#[test]
fn signed_in_browser_cookie_counts_as_the_person() {
    let key = PersonKey::new("ab".repeat(32));
    let (name, value) = key.browser_cookie();
    assert!(name.starts_with("wenlan-person-"));
    assert_ne!(value, "ab".repeat(32), "the cookie is not the key");
    let with_cookie = |cookie: &str| {
        let mut headers = marked(None);
        headers.insert(
            axum::http::header::COOKIE,
            HeaderValue::from_str(cookie).unwrap(),
        );
        headers
    };
    let good = format!("theme=dark; {name}={value}");
    assert!(crate::memory_routes::caller_is_person(&sifted(
        Some(&key),
        with_cookie(&good)
    )));
    // Without the marker the cookie makes nobody the person.
    let mut unmarked = with_cookie(&good);
    unmarked.remove(CALLER_HEADER);
    assert!(!crate::memory_routes::caller_is_person(&sifted(
        Some(&key),
        unmarked
    )));
    // Another key's cookie, a wrong value, or the same name twice: refused.
    let other = PersonKey::new("cd".repeat(32));
    let (other_name, other_value) = other.browser_cookie();
    for bad in [
        format!("{other_name}={other_value}"),
        format!("{name}={}", "00".repeat(32)),
        format!("{name}={value}; {name}={value}"),
    ] {
        assert!(
            !crate::memory_routes::caller_is_person(&sifted(Some(&key), with_cookie(&bad))),
            "{bad}"
        );
    }
    // A forwarded member call never counts, cookie or not.
    let mut forwarded = with_cookie(&good);
    forwarded.insert(
        crate::team_actor::SECRET_HEADER,
        HeaderValue::from_static("guess"),
    );
    assert!(!crate::memory_routes::caller_is_person(&sifted(
        Some(&key),
        forwarded
    )));
    // A tab opened before Wenlan restarted still sends its forgotten session
    // token: the cookie still counts, and a forgotten token alone does not.
    let stale = "ef".repeat(32);
    let mut stale_with_cookie = marked(Some(&stale));
    stale_with_cookie.insert(
        axum::http::header::COOKIE,
        HeaderValue::from_str(&good).unwrap(),
    );
    assert!(crate::memory_routes::caller_is_person(&sifted(
        Some(&key),
        stale_with_cookie
    )));
    assert!(!crate::memory_routes::caller_is_person(&sifted(
        Some(&key),
        marked(Some(&stale))
    )));
    // The cookie the page gets is script-proof and same-site only.
    let set = key.set_browser_cookie();
    assert!(set.starts_with(&format!("{name}={value};")));
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict"));
}

/// The owner's member management on this computer (`/api/team/members*`
/// and `/api/team/invites`) answers only the person (maintainer decision
/// 2026-12-11): an AI tool, an AI session, or a caller without the person's
/// key is refused before anything changes. Listing a member's AI tools by
/// name stays open, like the member list itself.
#[tokio::test]
async fn team_member_routes_refuse_an_ai_tool() {
    let scratch = tempfile::tempdir().unwrap();
    if !in_isolated_child(
        "person_key::person_key_test::team_member_routes_refuse_an_ai_tool",
        &[("WENLAN_TEAM_URL", "http://127.0.0.1:7879")],
        scratch.path(),
    ) {
        return;
    }
    let path = wenlan_core::team::team_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    wenlan_core::team::ensure_owner(&path, "Owner").unwrap();
    let (amy, _) = wenlan_core::team::add_member(&path, "Amy", &[]).unwrap();
    let (tool, _) = wenlan_core::team::issue_tool_key(&path, &amy.id, "Codex").unwrap();
    let before = std::fs::read(&path).unwrap();
    let id = amy.id.clone();
    let routes = [
        ("POST", "/api/team/members".to_string(), r#"{"name":"Bo"}"#),
        (
            "PUT",
            format!("/api/team/members/{id}"),
            r#"{"name":"Amy B"}"#,
        ),
        ("POST", format!("/api/team/members/{id}/key"), ""),
        (
            "POST",
            "/api/team/invites".to_string(),
            r#"{"name":"Cy","spaces":[]}"#,
        ),
        ("POST", format!("/api/team/members/{id}/invite"), ""),
        ("POST", format!("/api/team/members/{id}/approve"), ""),
        ("POST", format!("/api/team/members/{id}/compromised"), ""),
        ("DELETE", format!("/api/team/members/{id}/keys/{tool}"), ""),
        (
            "PUT",
            format!("/api/team/members/{id}/admin"),
            r#"{"admin":true}"#,
        ),
        ("DELETE", format!("/api/team/members/{id}"), ""),
        // Running the team, and this person's own place in one.
        ("PUT", "/api/team".to_string(), r#"{"name":"New"}"#),
        (
            "POST",
            "/api/team/spaces".to_string(),
            r#"{"space":"Notes"}"#,
        ),
        (
            "POST",
            "/api/team/start".to_string(),
            r#"{"name":"New","person":"Owner"}"#,
        ),
        ("POST", "/api/team/stop".to_string(), ""),
        ("DELETE", "/api/team/my-tools/x".to_string(), ""),
        (
            "DELETE",
            "/api/team/membership?url=http%3A%2F%2Fteam.test%3A7879".to_string(),
            "",
        ),
        // Joining a team, both ways.
        (
            "POST",
            "/api/team/membership".to_string(),
            r#"{"code":"x"}"#,
        ),
        (
            "POST",
            "/api/spaces/Notes/shared/sync".to_string(),
            r#"{"folder":"","host":{"code":"x"}}"#,
        ),
    ];
    let app = crate::router::build_router(state());
    let mut ran = Vec::new();
    for identity in ["agent", "session", "ai-tool", "unproven"] {
        for (method, uri, body) in &routes {
            let request = HttpRequest::builder()
                .method(*method)
                .uri(uri.as_str())
                .header("content-type", "application/json");
            let request = match identity {
                "agent" => request
                    .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                    .header(PERSON_KEY_HEADER, test_key())
                    .header("x-agent-name", "codex"),
                "session" => request
                    .header(CALLER_HEADER, PERSON_CALLER_VALUE)
                    .header(PERSON_KEY_HEADER, test_key())
                    .header(wenlan_types::SESSION_HEADER, "codex:fixture"),
                "ai-tool" => {
                    request.header(CALLER_HEADER, wenlan_types::requests::MCP_CALLER_VALUE)
                }
                // Says it is the person without the person's key.
                _ => request.header(CALLER_HEADER, PERSON_CALLER_VALUE),
            };
            let response = app
                .clone()
                .oneshot(request.body(Body::from(*body)).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap();
            let answer: serde_json::Value =
                serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
            let changed = std::fs::read(&path).unwrap() != before;
            let expected = if uri.ends_with("/admin") {
                crate::team_routes::ONLY_THE_PERSON_GRANTS_ADMIN
            } else if ["/team", "/spaces", "/start", "/stop", "/my-tools/x"]
                .iter()
                .any(|end| uri.ends_with(end))
                || *method == "DELETE" && uri.contains("/membership?")
            {
                crate::team_routes::ONLY_THE_PERSON_RUNS_THE_TEAM
            } else if uri.ends_with("/membership") || uri.ends_with("/shared/sync") {
                crate::team_routes::ONLY_THE_PERSON_JOINS
            } else {
                crate::team_routes::ONLY_THE_PERSON_MANAGES
            };
            if status != StatusCode::UNPROCESSABLE_ENTITY || refusal(&answer) != expected || changed
            {
                let said: String = String::from_utf8_lossy(&bytes).chars().take(90).collect();
                ran.push(format!(
                    "{identity} {method} {uri} -> {status}{} {said}",
                    if changed { " (team.json changed)" } else { "" }
                ));
            }
            std::fs::write(&path, &before).unwrap();
        }
    }
    assert!(
        ran.is_empty(),
        "member management answered a caller who is not the person:\n{}",
        ran.join("\n")
    );
    // The member list and a member's AI tools by name stay readable.
    let request = HttpRequest::builder()
        .uri(format!("/api/team/members/{id}/keys"))
        .header("x-agent-name", "codex")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // The person changes the team as before, and makes Amy an admin.
    for (method, uri, body) in [
        ("PUT", "/api/team".to_string(), r#"{"name":"New"}"#),
        (
            "PUT",
            format!("/api/team/members/{id}"),
            r#"{"name":"Amy B"}"#,
        ),
        (
            "PUT",
            format!("/api/team/members/{id}/admin"),
            r#"{"admin":true}"#,
        ),
    ] {
        let request = HttpRequest::builder()
            .method(method)
            .uri(uri.as_str())
            .header("content-type", "application/json")
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, test_key())
            .body(Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
    }
    // The person passes both ways of joining: the bad link is what fails.
    for (uri, body) in [
        ("/api/team/membership", r#"{"code":"x"}"#),
        (
            "/api/spaces/Notes/shared/sync",
            r#"{"folder":"","host":{"code":"x"}}"#,
        ),
    ] {
        let request = HttpRequest::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, test_key())
            .body(Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        let said = String::from_utf8_lossy(&bytes);
        assert!(!said.contains("Only the person"), "{uri}: {said}");
    }
    let amy = wenlan_core::team::member_by_id(&path, &id)
        .unwrap()
        .unwrap();
    assert_eq!((amy.name.as_str(), amy.admin), ("Amy B", true));
    // The owner is never made an admin: they may do everything one may.
    let owner = wenlan_core::team::read_team(&path)
        .unwrap()
        .members
        .into_iter()
        .find(|member| member.role == wenlan_types::team::TeamRole::Owner)
        .unwrap();
    let request = HttpRequest::builder()
        .method("PUT")
        .uri(format!("/api/team/members/{}/admin", owner.id))
        .header("content-type", "application/json")
        .header(CALLER_HEADER, PERSON_CALLER_VALUE)
        .header(PERSON_KEY_HEADER, test_key())
        .body(Body::from(r#"{"admin":true}"#))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(refusal(&answer), "Owner owns the team already.");
}
