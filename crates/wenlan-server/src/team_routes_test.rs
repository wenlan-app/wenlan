// SPDX-License-Identifier: Apache-2.0
//! The team listener on its own, with a member list and one hosted Space in
//! a scratch folder: what a key opens, and what it never does.

use super::*;
use axum::body::to_bytes;
use axum::http::Method;
use wenlan_core::shared_space::{version, SpaceMember};
use wenlan_types::team::{TeamFileList, TeamSpaceAccess};

#[path = "team_library_rules_test.rs"]
mod library_rules;
#[path = "team_member_view_test.rs"]
mod member_view;
#[path = "team_legacy_deletion_test.rs"]
mod team_legacy_deletion;
#[path = "team_library_acceptance_test.rs"]
mod team_library_acceptance;

#[path = "team_device_test.rs"]
mod device_flow;
#[path = "team_joined_library_test.rs"]
mod joined_library;

struct Fixture {
    _dir: tempfile::TempDir,
    state: TeamState,
    folder: PathBuf,
    writer: (Member, String),
    reader: (Member, String),
    outsider: (Member, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostedMode {
    Legacy,
    Migrated,
}

impl Fixture {
    fn set_hosted_mode(&mut self, mode: HostedMode) {
        self.state.library = match mode {
            HostedMode::Legacy => None,
            HostedMode::Migrated => Some(library::Host::new(&self.state.team_path, false)),
        };
    }
}

fn fixture() -> Fixture {
    fixture_in(tempfile::tempdir().unwrap())
}

fn fixture_in(dir: tempfile::TempDir) -> Fixture {
    fixture_in_profile(dir, "")
}

fn fixture_in_profile(dir: tempfile::TempDir, profile: &str) -> Fixture {
    let root = dir.path().join(profile);
    fixture_at(dir, &root)
}

/// The fixture's team, settings and hosted Space kept in `root`, for a
/// test whose routes read them from the data root; `dir` holds the rest.
fn fixture_at(dir: tempfile::TempDir, root: &std::path::Path) -> Fixture {
    let team_path = root.join(team::TEAM_FILE);
    let settings_path = root.join(shared_space::SETTINGS_FILE);
    let folder = root.join("team-spaces").join("design");
    let scope = Scope::Space("Design".into());
    shared_space::ensure_space_file(
        &folder,
        &scope,
        "Design",
        &SpaceMember {
            id: "server".into(),
            name: "Server".into(),
        },
    )
    .unwrap();
    shared_space::join_at(&settings_path, &scope, &folder, "Server").unwrap();
    shared_space::update_share(&settings_path, &scope, |share| share.hosted = true).unwrap();
    let access = |access| {
        vec![TeamSpaceAccess {
            space: "Design".into(),
            access,
            id: None,
        }]
    };
    let writer = team::add_member(&team_path, "Amy", &access(TeamAccess::Write)).unwrap();
    let reader = team::add_member(&team_path, "Bo", &access(TeamAccess::Read)).unwrap();
    let outsider = team::add_member(
        &team_path,
        "Cy",
        &[TeamSpaceAccess {
            space: "Other".into(),
            access: TeamAccess::Write,
            id: None,
        }],
    )
    .unwrap();
    Fixture {
        state: TeamState {
            team_path,
            settings_path,
            db: None,
            library: None,
            daemon_url: "http://127.0.0.1:9".into(),
            in_process_daemon: None,
            mcp: Arc::default(),
            sessions: Arc::default(),
            auth: Arc::default(),
            device: Arc::default(),
            cloud: None,
        },
        _dir: dir,
        folder,
        writer,
        reader,
        outsider,
    }
}

async fn call(
    state: &TeamState,
    method: Method,
    uri: &str,
    key: Option<&str>,
    body: Vec<u8>,
) -> (StatusCode, Vec<u8>) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(key) = key {
        req = req.header(header::AUTHORIZATION, format!("Bearer {key}"));
    }
    let response = team_router(state.clone())
        .oneshot(req.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    (status, bytes.to_vec())
}

async fn legacy_file_list(f: &Fixture) -> TeamFileList {
    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_slice(&body).unwrap()
}

async fn join_page_response(state: &TeamState, language: Option<&str>) -> Response {
    let mut request = Request::builder().method(Method::GET).uri("/join");
    if let Some(language) = language {
        request = request.header(header::ACCEPT_LANGUAGE, language);
    }
    team_router(state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn response_text(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn fixture_with_daemon() -> (Fixture, Arc<wenlan_core::db::MemoryDB>) {
    with_daemon(fixture()).await
}

async fn fixture_with_hosted_mode(mode: HostedMode) -> (Fixture, Arc<wenlan_core::db::MemoryDB>) {
    let (mut fixture, db) = fixture_with_daemon().await;
    fixture.set_hosted_mode(mode);
    (fixture, db)
}

/// [`fixture_with_hosted_mode`] whose database never loads the embedding
/// model, for tests that embed nothing: they run with no model cache and
/// no network.
async fn fixture_without_embedder(mode: HostedMode) -> (Fixture, Arc<wenlan_core::db::MemoryDB>) {
    let (mut fixture, db) = with_daemon_db(
        fixture(),
        wenlan_core::db::MemoryEmbeddingRecovery::Deferred,
    )
    .await;
    fixture.set_hosted_mode(mode);
    (fixture, db)
}

/// [`fixture_without_embedder`] kept in this process's data root, where the
/// daemon's own routes look for the team. Only for a test run in an
/// isolated child, whose data root is scratch.
async fn fixture_in_data_root(mode: HostedMode) -> (Fixture, Arc<wenlan_core::db::MemoryDB>) {
    let root = wenlan_core::config::data_root();
    std::fs::create_dir_all(&root).unwrap();
    let (mut fixture, db) = with_daemon_db(
        fixture_at(tempfile::tempdir().unwrap(), &root),
        wenlan_core::db::MemoryEmbeddingRecovery::Deferred,
    )
    .await;
    fixture.set_hosted_mode(mode);
    (fixture, db)
}

async fn with_daemon(fixture: Fixture) -> (Fixture, Arc<wenlan_core::db::MemoryDB>) {
    with_daemon_db(fixture, wenlan_core::db::MemoryEmbeddingRecovery::AtOpen).await
}

async fn with_daemon_db(
    mut fixture: Fixture,
    recovery: wenlan_core::db::MemoryEmbeddingRecovery,
) -> (Fixture, Arc<wenlan_core::db::MemoryDB>) {
    let db = Arc::new(
        wenlan_core::db::MemoryDB::new_with_embedding_recovery(
            &fixture.state.team_path.parent().unwrap().join("daemon"),
            Arc::new(wenlan_core::events::NoopEmitter),
            recovery,
        )
        .await
        .unwrap(),
    );
    db.create_space("Design", None, false).await.unwrap();
    fixture.state.db = Some(db.clone());
    let state = crate::state::ServerState {
        db: Some(db.clone()),
        ..Default::default()
    };
    fixture.state.in_process_daemon = Some(crate::router::build_router(Arc::new(
        tokio::sync::RwLock::new(state),
    )));
    (fixture, db)
}

#[tokio::test]
async fn team_library_draft_builds_cited_memories_and_marks_omitted_sources() {
    let (_fixture, db) = fixture_with_daemon().await;
    db.upsert_documents(vec![
        wenlan_core::sources::RawDocument {
            source: "memory".into(),
            source_id: "memory-1".into(),
            title: "First memory".into(),
            content: "First source text".into(),
            confirmed: Some(true),
            ..Default::default()
        },
        wenlan_core::sources::RawDocument {
            source: "memory".into(),
            source_id: "memory-2".into(),
            title: "Second memory".into(),
            content: "Second source text".into(),
            confirmed: Some(true),
            ..Default::default()
        },
    ])
    .await
    .unwrap();
    let page = wenlan_core::post_write::create_page_with_floor(
        &db,
        wenlan_types::requests::CreateConceptRequest {
            title: "Shareable page".into(),
            content: "A page with [1] and [2].".into(),
            summary: None,
            entity_id: None,
            space: Some("Design".into()).into(),
            source_memory_ids: vec!["memory-1".into(), "memory-2".into()],
            creation_kind: Some("distilled".into()),
            workspace: Some("Design".into()),
        },
        "fixture",
        None,
        1,
    )
    .await
    .unwrap();
    let citations = serde_json::json!([
        {"occurrence":1,"marker":1,"source_kind":"memory","locator":"wenlan:memory-1@1","score":1.0,"status":"verified","historical":false},
        {"occurrence":2,"marker":2,"source_kind":"memory","locator":"memory-2@1","score":1.0,"status":"verified","historical":false},
        {"occurrence":3,"marker":3,"source_kind":"external_url","locator":"https://example.com/source","score":0.0,"status":"unevaluated","historical":false}
    ])
    .to_string();
    db.set_page_citations(&page.id, Some(&citations))
        .await
        .unwrap();

    let draft = library::build_draft(
        &db,
        wenlan_types::team_library::TeamItemKind::Page,
        &page.id,
    )
    .await
    .unwrap();
    assert_eq!(draft.item.original.id, page.id);
    assert_eq!(
        draft
            .sources
            .iter()
            .map(|source| source.original.id.as_str())
            .collect::<Vec<_>>(),
        ["memory-1", "memory-2"]
    );
    assert!(draft.omitted_sources);
    assert_eq!(
        draft.authorship,
        Some(wenlan_types::team_library::TeamAuthorship::Ai)
    );
}

#[tokio::test]
async fn team_library_draft_offers_the_memories_the_page_info_lists() {
    let (fixture, db) = fixture_with_daemon().await;
    db.upsert_documents(
        ["memory-1", "memory-2", "memory-3"]
            .into_iter()
            .map(|id| wenlan_core::sources::RawDocument {
                source: "memory".into(),
                source_id: id.into(),
                title: format!("Memory {id}"),
                content: format!("Text of {id}"),
                space: Some("Design".into()),
                confirmed: Some(true),
                ..Default::default()
            })
            .collect(),
    )
    .await
    .unwrap();
    let page = wenlan_core::post_write::create_page_with_floor(
        &db,
        wenlan_types::requests::CreateConceptRequest {
            title: "Counted page".into(),
            content: "A page with [1] and [2].".into(),
            summary: None,
            entity_id: None,
            space: Some("Design".into()).into(),
            source_memory_ids: vec!["memory-1".into(), "memory-2".into(), "memory-3".into()],
            creation_kind: Some("distilled".into()),
            workspace: Some("Design".into()),
        },
        "fixture",
        None,
        1,
    )
    .await
    .unwrap();
    let citations = serde_json::json!([
        {"occurrence":1,"marker":1,"source_kind":"memory","locator":"memory-1","score":1.0,"status":"verified","historical":false},
        {"occurrence":2,"marker":2,"source_kind":"memory","locator":"memory-2","score":1.0,"status":"verified","historical":false},
        {"occurrence":3,"marker":3,"source_kind":"external_url","locator":"https://example.com/source","score":0.0,"status":"unevaluated","historical":false}
    ])
    .to_string();
    db.set_page_citations(&page.id, Some(&citations))
        .await
        .unwrap();

    // A real library's page kept an id in its older `source_memory_ids`
    // column after the page stopped citing it (its source link retired).
    // Its share review counted 10 cited memories while Info said "from 8".
    let file = fixture
        .state
        .team_path
        .parent()
        .unwrap()
        .join("daemon")
        .join("origin_memory.db");
    let conn = libsql::Builder::new_local(file)
        .build()
        .await
        .unwrap()
        .connect()
        .unwrap();
    conn.execute(
        "UPDATE edges SET valid_until = 1 WHERE edge_type = 'cites' AND src_id = ?1 AND dst_id = 'memory-3'",
        libsql::params![page.id.as_str()],
    )
    .await
    .unwrap();
    drop(conn);
    assert!(db
        .get_page(&page.id)
        .await
        .unwrap()
        .unwrap()
        .source_memory_ids
        .contains(&"memory-3".to_string()));

    // Info's list, less the web page it also cites (not a memory).
    let info: Vec<String> = db
        .get_page_sources(&page.id)
        .await
        .unwrap()
        .into_iter()
        .map(|source| source.memory_source_id)
        .filter(|id| id.starts_with("memory-"))
        .collect();
    let draft = library::build_draft(
        &db,
        wenlan_types::team_library::TeamItemKind::Page,
        &page.id,
    )
    .await
    .unwrap();
    let offered: Vec<String> = draft
        .sources
        .iter()
        .map(|source| source.original.id.clone())
        .collect();
    assert_eq!(offered, info);
    assert_eq!(offered, ["memory-1", "memory-2"]);
    assert!(draft.omitted_sources, "the web source stays private");
    // Sharing memories is off unless this computer's team turned it on.
    assert!(!draft.memories_shareable);
}

#[tokio::test]
async fn team_library_draft_cap_counts_only_memories() {
    // 32 memories is the cap; a cited web page on top must not push a
    // shareable page over it.
    let (_fixture, db) = fixture_with_daemon().await;
    let ids: Vec<String> = (1..=32).map(|n| format!("memory-{n}")).collect();
    db.upsert_documents(
        ids.iter()
            .map(|id| wenlan_core::sources::RawDocument {
                source: "memory".into(),
                source_id: id.clone(),
                title: format!("Memory {id}"),
                content: format!("Text of {id}"),
                space: Some("Design".into()),
                confirmed: Some(true),
                ..Default::default()
            })
            .collect(),
    )
    .await
    .unwrap();
    let page = wenlan_core::post_write::create_page_with_floor(
        &db,
        wenlan_types::requests::CreateConceptRequest {
            title: "Big page".into(),
            content: "A page with [1].".into(),
            summary: None,
            entity_id: None,
            space: Some("Design".into()).into(),
            source_memory_ids: ids.clone(),
            creation_kind: Some("distilled".into()),
            workspace: Some("Design".into()),
        },
        "fixture",
        None,
        1,
    )
    .await
    .unwrap();
    let citations = serde_json::json!([
        {"occurrence":1,"marker":1,"source_kind":"external_url","locator":"https://example.com/source","score":0.0,"status":"unevaluated","historical":false}
    ])
    .to_string();
    db.set_page_citations(&page.id, Some(&citations))
        .await
        .unwrap();
    let draft = library::build_draft(
        &db,
        wenlan_types::team_library::TeamItemKind::Page,
        &page.id,
    )
    .await
    .unwrap();
    assert_eq!(draft.sources.len(), 32);
    assert!(draft.omitted_sources);
}

#[tokio::test]
async fn team_library_create_space_is_idempotent_for_the_same_group() {
    let (mut fixture, db) = fixture_with_daemon().await;
    fixture.set_hosted_mode(HostedMode::Migrated);
    team::ensure_owner(&fixture.state.team_path, "Owner").unwrap();
    let host = fixture.state.library.as_ref().unwrap().clone();
    let first = library::terminal_action(
        &host,
        &fixture.state,
        &db,
        wenlan_types::team_library::TeamTerminalAction::CreateSpace {
            name: "Roadmap".into(),
            restricted: false,
        },
    )
    .await
    .unwrap();
    let second = library::terminal_action(
        &host,
        &fixture.state,
        &db,
        wenlan_types::team_library::TeamTerminalAction::CreateSpace {
            name: "Roadmap".into(),
            restricted: false,
        },
    )
    .await
    .unwrap();
    let wenlan_types::team_library::TeamTerminalReply::Space { space: first, .. } = first else {
        panic!("expected first Space");
    };
    let wenlan_types::team_library::TeamTerminalReply::Space { space: second, .. } = second else {
        panic!("expected retry Space");
    };
    assert_eq!(first, second);
    assert!(matches!(
        library::terminal_action(
            &host,
            &fixture.state,
            &db,
            wenlan_types::team_library::TeamTerminalAction::CreateSpace {
                name: "Roadmap".into(),
                restricted: true,
            },
        )
        .await,
        Err(wenlan_core::team_library::LibraryError::Conflict(_))
    ));
}

async fn create_folder_test_page(
    db: &wenlan_core::db::MemoryDB,
    title: &str,
    kind: &str,
) -> wenlan_core::post_write::WriteResult {
    wenlan_core::post_write::create_page_with_floor(
        db,
        wenlan_types::requests::CreateConceptRequest {
            title: title.into(),
            content: "Synthetic meeting notes.".into(),
            summary: None,
            entity_id: None,
            space: Some("Design".into()).into(),
            source_memory_ids: Vec::new(),
            creation_kind: Some(kind.into()),
            workspace: Some("Design".into()),
        },
        "fixture",
        None,
        1,
    )
    .await
    .unwrap()
}

async fn sync_hosted_test_folder(
    f: &Fixture,
    db: &wenlan_core::db::MemoryDB,
) -> wenlan_types::shared_space::SharedSyncCounts {
    shared_space::sync_space(
        db,
        shared_space::SyncTarget {
            scope: &Scope::Space("Design".into()),
            folder: &f.folder,
            member_name: "Server",
            settings_path: &f.state.settings_path,
            knowledge_path: None,
            member_id: None,
            host: None,
            rules_edit_proposals: &[],
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn authenticated_team_reader_sees_shared_page_without_seeded_host_memory() {
    const PRIVATE_ID: &str = "fixture-authenticated-evidence";
    const PRIVATE_TEXT: &str = "fictional amber envelope for the design";
    const SHARED: &str = "The design meeting starts on Tuesday. [1]";
    let (f, db) = fixture_with_daemon().await;
    db.upsert_documents(vec![wenlan_core::sources::RawDocument {
        source: "memory".into(),
        source_id: PRIVATE_ID.into(),
        title: "Fixture reminder".into(),
        content: PRIVATE_TEXT.into(),
        space: Some("Design".into()),
        confirmed: Some(true),
        ..Default::default()
    }])
    .await
    .unwrap();
    let page = wenlan_core::post_write::create_page_with_floor(
        &db,
        wenlan_types::requests::CreateConceptRequest {
            title: "Fixture page".into(),
            content: SHARED.into(),
            summary: None,
            entity_id: None,
            space: Some("Design".to_string()).into(),
            source_memory_ids: vec![PRIVATE_ID.into()],
            creation_kind: Some("distilled".into()),
            workspace: Some("Design".into()),
        },
        "fixture",
        None,
        1,
    )
    .await
    .unwrap();
    let citations = serde_json::json!([{
        "occurrence": 1, "marker": 1, "source_kind": "memory",
        "locator": PRIVATE_ID, "score": 1.0, "status": "verified",
    }]);
    db.set_page_citations(&page.id, Some(&citations.to_string()))
        .await
        .unwrap();

    let source_path = format!("/api/pages/{}/sources", page.id);
    let host = f
        .state
        .in_process_daemon
        .as_ref()
        .unwrap()
        .clone()
        .oneshot(
            Request::builder()
                .uri(&source_path)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(host.status(), StatusCode::OK);
    let host = response_text(host).await;
    assert!(host.contains(PRIVATE_ID) && host.contains(PRIVATE_TEXT));

    let page_path = format!("/team/v1/app/api/pages/{}", page.id);
    let (status, body) = call(&f.state, Method::GET, &page_path, Some(&f.reader.1), vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let body = String::from_utf8(body).unwrap();
    assert!(body.contains("The design meeting starts on Tuesday."));
    assert!(!body.contains("[1]"));
    assert!(!body.contains(PRIVATE_ID) && !body.contains(PRIVATE_TEXT));
    let sources = format!("/team/v1/app{source_path}");
    let (status, body) = call(&f.state, Method::GET, &sources, Some(&f.reader.1), vec![]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
        serde_json::json!([])
    );
    for (member, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some(f.outsider.1.as_str()), StatusCode::NOT_FOUND),
    ] {
        let (status, _) = call(&f.state, Method::GET, &sources, member, vec![]).await;
        assert_eq!(status, expected);
    }
}

#[tokio::test]
async fn authenticated_team_writer_can_save_and_publish_a_draft_kept_off_read_routes() {
    use serde_json::{json, Value};

    let (f, _) = fixture_with_daemon().await;
    let (status, body) = call(
        &f.state,
        Method::POST,
        "/team/v1/app/api/pages/drafts",
        Some(&f.writer.1),
        serde_json::to_vec(&json!({
            "draft_id": "page_00000000-0000-4000-8000-00000000e241",
            "title": "Draft schedule",
            "content": "First draft.",
        }))
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "draft creation");
    let draft: Value = serde_json::from_slice(&body).unwrap();
    let id = draft["page"]["id"].as_str().unwrap();
    let page_path = format!("/team/v1/app/api/pages/{id}");
    let (status, _) = call(&f.state, Method::GET, &page_path, Some(&f.reader.1), vec![]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let draft_path = format!("/team/v1/app/api/pages/drafts/{id}");
    let (status, body) = call(
        &f.state,
        Method::PUT,
        &draft_path,
        Some(&f.writer.1),
        serde_json::to_vec(&json!({
            "title": "Team schedule",
            "content": "Published schedule.",
            "expected_version": draft["page"]["version"],
        }))
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "draft save");
    let saved: Value = serde_json::from_slice(&body).unwrap();
    let publish =
        serde_json::to_vec(&json!({"expected_version": saved["page"]["version"]})).unwrap();
    let publish_path = format!("{draft_path}/publish");
    for _ in 0..2 {
        let (status, body) = call(
            &f.state,
            Method::POST,
            &publish_path,
            Some(&f.writer.1),
            publish.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "draft publication");
        let published: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(published["page"]["status"], "active");
        assert_eq!(
            published["page"]["version"].as_i64(),
            saved["page"]["version"].as_i64().map(|v| v + 1)
        );
    }
    let (status, body) = call(&f.state, Method::GET, &page_path, Some(&f.reader.1), vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let published: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(published["page"]["content"], "Published schedule.");
}

fn version_text(page: &str, member: &str, body: &str) -> String {
    let mut file = wenlan_core::store::format::page::PageFile::new("Plan", body);
    file.id = Some(page.into());
    render_test_version(&file, member)
}

fn render_test_version(file: &wenlan_core::store::format::page::PageFile, member: &str) -> String {
    version::render(
        file,
        &version::VersionMeta {
            stay: None,
            parent: None,
            merged: Vec::new(),
            body_digest: version::body_digest(&file.body),
            author: version::Author {
                member: member.into(),
                kind: version::AuthorKind::Person,
                agent: None,
            },
            ts: "2026-11-11T05:00:00Z".into(),
            archived: false,
            imported: false,
            locked: false,
            proposal: false,
            decides: None,
            device: None,
        },
    )
}

#[tokio::test]
async fn only_health_and_the_join_page_answer_without_a_member_key() {
    let f = fixture();
    let (status, _) = call(&f.state, Method::GET, "/health", None, vec![]).await;
    assert_eq!(status, StatusCode::OK);
    // An invite link opened in a browser: the team's name and what to do,
    // never anything else of the team.
    team::rename_team(&f.state.team_path, "Acme <b>").unwrap();
    let (status, body) = call(&f.state, Method::GET, "/join", None, vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let page = String::from_utf8(body.to_vec()).unwrap();
    assert!(page.contains("Join Acme &lt;b&gt; on Wenlan"), "{page}");
    assert!(!page.contains("Amy") && !page.contains("Design"));
    for uri in [
        "/team/v1/me",
        "/team/v1/spaces/Design/files",
        "/mcp",
        // The daemon's own routes are not served here at all.
        "/api/memory/search",
        "/api/shutdown",
        // The bundle's index is served only at /app, never at the root or
        // under its own file name.
        "/",
        "/index.html",
        "/assets/index-deadbeef.js",
    ] {
        let (status, _) = call(&f.state, Method::GET, uri, None, vec![]).await;
        assert!(
            status == StatusCode::UNAUTHORIZED || status == StatusCode::NOT_FOUND,
            "{uri}: {status}"
        );
    }
    let (status, _) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&team::new_key()),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call(
        &f.state,
        Method::POST,
        "/api/shutdown",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn team_app_is_the_static_bundle_with_no_key_and_nothing_of_the_team() {
    let f = fixture();
    team::rename_team(&f.state.team_path, "Acme").unwrap();
    for uri in ["/app", "/app/", "/app/anything"] {
        let response = team_router(f.state.clone())
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        // 503 when this binary was built without the web bundle.
        assert!(
            status == StatusCode::OK || status == StatusCode::SERVICE_UNAVAILABLE,
            "{uri}: {status}"
        );
        let csp = response.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .to_string();
        assert!(csp.contains("default-src 'self'"), "{csp}");
        assert!(csp.contains("connect-src 'self'"), "{csp}");
        assert!(csp.contains("frame-ancestors 'none'"), "{csp}");
        assert!(
            csp.contains("script-src 'self';"),
            "no inline script: {csp}"
        );
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
        let page = response_text(response).await;
        for private in ["Acme", "Amy", "Design", &f.writer.1] {
            assert!(!page.contains(private), "{uri} leaked {private}");
        }
    }
    let (status, _) = call(&f.state, Method::POST, "/app", None, vec![]).await;
    assert!(status == StatusCode::METHOD_NOT_ALLOWED || status == StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn team_join_page_accept_keeps_the_checked_key_and_opens_app() {
    let f = fixture();
    for (language, accept) in [
        ("en", ">Accept</button>"),
        ("zh-CN", ">接受</button>"),
        ("zh-TW", ">接受</button>"),
    ] {
        let page = response_text(join_page_response(&f.state, Some(language)).await).await;
        assert!(
            page.contains(&format!("<button id=\"accept\" type=\"button\"{accept}")),
            "{language}"
        );
        // Accept comes first; connecting an AI tool and the download stay below.
        let accept_at = page.find("id=\"accept\"").unwrap();
        assert!(accept_at < page.find("id=\"connect\"").unwrap());
        assert!(accept_at < page.find("https://wenlan.app").unwrap());
    }
    let page = response_text(join_page_response(&f.state, None).await).await;
    let script = &page[page.find("accept.addEventListener").unwrap()..];
    let check = script.find("fetch('/team/v1/me'").unwrap();
    let keep = script
        .find("localStorage.setItem('wenlan.team.key', key)")
        .unwrap();
    let open = script.find("window.location.assign('/app')").unwrap();
    assert!(
        check < keep && keep < open,
        "the key is kept only after it was checked"
    );
    assert!(script[..script.find("connect.addEventListener").unwrap()].contains("fail();"));
}

#[tokio::test]
async fn team_join_page_takes_an_invite_out_of_the_address_before_sending_it_in_a_body() {
    let f = fixture();
    let page = response_text(join_page_response(&f.state, None).await).await;
    let read = page.find("startsWith('inv_')").unwrap();
    let clear = page.find("window.history.replaceState(null, ''").unwrap();
    let send = page.find("fetch('/auth/invite/' + provider").unwrap();
    assert!(read < clear && clear < send, "cleared right after reading");
    let sent = &page[send..];
    let sent = &sent[..sent.find("window.location.assign(started.url)").unwrap()];
    assert!(
        sent.contains("method: 'POST'") && sent.contains("body: JSON.stringify({ token: invite })")
    );
    assert!(!sent.contains("localStorage"));
    for (language, label) in [
        ("en", "Sign in with Google"),
        ("zh-CN", "用 Google 登录"),
        ("zh-TW", "用 Google 登入"),
    ] {
        let page = response_text(join_page_response(&f.state, Some(language)).await).await;
        assert!(
            page.contains(&format!("\"sign_in_google\":\"{label}\"")),
            "{language}"
        );
    }
    // The key flow is still there, untouched.
    assert!(page.contains("localStorage.setItem('wenlan.team.key', key)"));
}

#[tokio::test]
async fn team_join_page_has_private_security_headers_and_no_member_key() {
    let f = fixture();
    let response = join_page_response(&f.state, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        response.headers().get(header::REFERRER_POLICY).unwrap(),
        "no-referrer"
    );
    let csp = response
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(csp.contains("default-src 'none'"), "{csp}");
    assert!(csp.contains("connect-src 'self'"), "{csp}");
    assert!(csp.contains("script-src 'nonce-"), "{csp}");
    assert!(csp.contains("style-src 'nonce-"), "{csp}");
    let page = response_text(response).await;
    assert!(page.contains("Don't want to install? Connect your AI tool"));
    assert!(page
        .contains("<p class=\"tool-question\" id=\"tool-question\">Which AI tool do you use?</p>"));
    for id in [
        "connect",
        "setup",
        "chooser",
        "spaces",
        "readonly",
        "error",
        "tool-claude",
        "tool-codex",
        "tool-cursor",
        "snippet",
        "copy",
    ] {
        assert!(page.contains(&format!("id=\"{id}\"")), "missing #{id}");
    }
    assert!(!page.contains("id=\"address\""));
    assert!(!page.contains("class=\"address\""));
    assert!(!page.contains("<strong>Address:</strong>"));
    assert!(page.contains("id=\"snippet\" hidden"));
    let snippet_start = page
        .find("<section class=\"snippet\" id=\"snippet\" hidden>")
        .unwrap();
    let snippet_end = snippet_start + page[snippet_start..].find("</section>").unwrap();
    let snippet_markup = &page[snippet_start..snippet_end];
    assert!(snippet_markup.contains(
        "<p class=\"readonly\" id=\"readonly\" hidden>Your AI tool can search this Space, but it cannot change pages.</p>"
    ));
    assert!(snippet_markup
        .contains("<p class=\"private\">Keep this private. It lets an AI tool act as you.</p>"));
    assert!(page.contains("chooser.hidden = spaces.length === 1;"));
    assert!(page.contains("button.classList.toggle('is-selected', selected)"));
    assert!(
        page.contains(".tool.is-selected { background:#5751c9; color:white; font-weight:600; }")
    );
    assert!(page.contains(".tools { display:flex; max-width:100%; gap:8px; }"));
    assert!(page.contains(".tool { flex:1 1 0; min-width:0; padding:8px; border-radius:8px; overflow:hidden; background:#e8e7e2;"));
    assert!(page
        .contains("font-size:.9rem; line-height:1.4; text-overflow:ellipsis; white-space:nowrap;"));
    assert!(page.contains(
        ".tool:focus-visible,.copy:focus-visible { outline:3px solid #5146b8; outline-offset:2px; }"
    ));
    assert!(page.contains(".tool { background:#303137; color:#ececf1; }"));
    assert!(page.contains(".tool:focus-visible,.copy:focus-visible { outline-color:#aaa5ff; }"));
    assert!(page.contains("snippet.hidden = true;\n      readonlyNode.hidden = true;"));
    for (id, tool) in [
        ("tool-claude", "claude"),
        ("tool-codex", "codex"),
        ("tool-cursor", "cursor"),
    ] {
        assert!(
            page.contains(&format!(
                "id=\"{id}\" type=\"button\" data-tool=\"{tool}\" aria-pressed=\"false\""
            )),
            "#{id} must start unchosen"
        );
    }
    assert_eq!(page.matches("id=\"copy\"").count(), 1);
    assert!(!page.contains(&f.writer.1), "member key leaked into /join");
    assert!(
        !page.contains("wlt_"),
        "a key-like value was emitted by /join"
    );
}

#[tokio::test]
async fn team_join_page_selects_english_simplified_and_traditional_chinese() {
    let f = fixture();
    let cases = [
        (
            "en-US,en;q=0.9",
            "lang=\"en\"",
            "<h1>Join a team on Wenlan</h1>",
            "Don't want to install? Connect your AI tool",
            "<p class=\"tool-question\" id=\"tool-question\">Which AI tool do you use?</p>",
        ),
        (
            "zh-CN",
            "lang=\"zh-Hans\"",
            "<h1>加入团队</h1>",
            "不想安装？直接连接你的 AI 工具",
            "<p class=\"tool-question\" id=\"tool-question\">你用哪个 AI 工具？</p>",
        ),
        (
            "zh-SG",
            "lang=\"zh-Hans\"",
            "<h1>加入团队</h1>",
            "不想安装？直接连接你的 AI 工具",
            "<p class=\"tool-question\" id=\"tool-question\">你用哪个 AI 工具？</p>",
        ),
        (
            "zh-TW",
            "lang=\"zh-Hant\"",
            "<h1>加入團隊</h1>",
            "不想安裝？直接連接你的 AI 工具",
            "<p class=\"tool-question\" id=\"tool-question\">你用哪個 AI 工具？</p>",
        ),
        (
            "zh-HK",
            "lang=\"zh-Hant\"",
            "<h1>加入團隊</h1>",
            "不想安裝？直接連接你的 AI 工具",
            "<p class=\"tool-question\" id=\"tool-question\">你用哪個 AI 工具？</p>",
        ),
        (
            "zh-MO",
            "lang=\"zh-Hant\"",
            "<h1>加入團隊</h1>",
            "不想安裝？直接連接你的 AI 工具",
            "<p class=\"tool-question\" id=\"tool-question\">你用哪個 AI 工具？</p>",
        ),
        (
            "zh-Hant",
            "lang=\"zh-Hant\"",
            "<h1>加入團隊</h1>",
            "不想安裝？直接連接你的 AI 工具",
            "<p class=\"tool-question\" id=\"tool-question\">你用哪個 AI 工具？</p>",
        ),
        (
            "en;q=0.2,zh-TW;q=0.9",
            "lang=\"zh-Hant\"",
            "<h1>加入團隊</h1>",
            "不想安裝？直接連接你的 AI 工具",
            "<p class=\"tool-question\" id=\"tool-question\">你用哪個 AI 工具？</p>",
        ),
    ];
    for (accept_language, lang, heading, button, tool_question) in cases {
        let page = response_text(join_page_response(&f.state, Some(accept_language)).await).await;
        assert!(page.contains(lang), "{accept_language}: {page}");
        assert!(page.contains(heading), "{accept_language}: {page}");
        assert!(page.contains(button), "{accept_language}: {page}");
        assert!(page.contains(tool_question), "{accept_language}: {page}");
    }
}

#[tokio::test]
async fn team_join_page_escapes_a_script_shaped_team_name() {
    let f = fixture();
    team::rename_team(
        &f.state.team_path,
        "Acme </script><script>alert(\"x\")</script> \"",
    )
    .unwrap();
    let page = response_text(join_page_response(&f.state, Some("en")).await).await;
    assert!(page
        .contains("Acme &lt;/script&gt;&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt; &quot;"));
    assert_eq!(page.matches("<script").count(), 1, "{page}");
    assert_eq!(page.matches("</script>").count(), 1, "{page}");
}

#[tokio::test]
async fn team_join_page_mcp_route_decodes_encoded_space_names() {
    async fn captured_space(Path(space): Path<String>) -> String {
        space
    }
    let response = axum::Router::new()
        .route("/mcp/{*space}", axum::routing::get(captured_space))
        .oneshot(
            Request::builder()
                .uri("/mcp/Roadmap%20%26%20Ideas")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_text(response).await, "Roadmap & Ideas");
}

#[tokio::test]
async fn bare_mcp_counts_a_space_open_to_everyone() {
    // The app's default invite names no Space: the member gets only what is
    // open to everyone. The invite page then shows the bare `/mcp` address,
    // so that address must open that one Space.
    let f = fixture();
    team::set_everyone(&f.state.team_path, "Design", Some(TeamAccess::Read)).unwrap();
    let (_, key) = team::add_member(&f.state.team_path, "Dee", &[]).unwrap();
    let (status, body) = call(&f.state, Method::GET, "/team/v1/me", Some(&key), vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let me: wenlan_types::team::TeamMe = serde_json::from_slice(&body).unwrap();
    assert_eq!(me.spaces.len(), 1);
    let (status, body) = call(&f.state, Method::GET, "/mcp", Some(&key), vec![]).await;
    let text = String::from_utf8_lossy(&body).to_string();
    assert!(
        status != StatusCode::FORBIDDEN && !text.contains("has no Space"),
        "{status}: {text}"
    );
    // One of their own plus one open to everyone is two: the page shows a
    // chooser and `/mcp/<Space>`, and the bare address says so.
    let (status, body) = call(&f.state, Method::GET, "/mcp", Some(&f.outsider.1), vec![]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(String::from_utf8_lossy(&body).contains("more than one Space"));
}

#[tokio::test]
async fn hosted_mcp_lists_tools_for_the_authenticated_space_grant() {
    let f = fixture();
    let router = team_router(f.state);
    for (key, access) in [
        (&f.reader.1, TeamAccess::Read),
        (&f.writer.1, TeamAccess::Write),
    ] {
        let request = |body: serde_json::Value, session: Option<&str>| {
            let mut builder = Request::post("/mcp")
                .header(header::HOST, "team.example.com")
                .header(header::AUTHORIZATION, format!("Bearer {key}"))
                .header(header::ACCEPT, "application/json, text/event-stream")
                .header(header::CONTENT_TYPE, "application/json");
            if let Some(session) = session {
                builder = builder
                    .header("mcp-session-id", session)
                    .header("mcp-protocol-version", "2025-06-18");
            }
            builder.body(Body::from(body.to_string())).unwrap()
        };
        let response = router
            .clone()
            .oneshot(request(
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-06-18", "capabilities": {},
                        "clientInfo": {"name": "team-test", "version": "1"}
                    }
                }),
                None,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let session = response.headers()["mcp-session-id"]
            .to_str()
            .unwrap()
            .to_owned();
        let _ = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        let response = router
            .clone()
            .oneshot(request(
                serde_json::json!({
                    "jsonrpc": "2.0", "method": "notifications/initialized"
                }),
                Some(&session),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let response = router
            .clone()
            .oneshot(request(
                serde_json::json!({
                    "jsonrpc": "2.0", "id": 2, "method": "tools/list"
                }),
                Some(&session),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response_text(response).await;
        let data = body
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .find(|data| !data.trim().is_empty())
            .unwrap_or(&body);
        let reply: serde_json::Value = serde_json::from_str(data).unwrap();
        let tools = reply["result"]["tools"].as_array().unwrap();
        let names: std::collections::HashSet<_> = tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        for tool in ["recall", "brief", "get_page_sources", "read_space_rules"] {
            assert!(names.contains(tool));
        }
        assert!(!names.contains("capture"));
        assert!(!names.contains("forget"));
        assert_eq!(names.contains("write_page"), access == TeamAccess::Write);
    }
}

#[tokio::test]
async fn a_key_reads_only_its_members_spaces() {
    let f = fixture();
    let acme = team::rename_team(&f.state.team_path, "Acme").unwrap();
    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let me: wenlan_types::team::TeamMe = serde_json::from_slice(&body).unwrap();
    assert_eq!(me.member_id, f.writer.0.id);
    assert_eq!(
        me.team,
        Some(acme.clone()),
        "the member learns the team's name"
    );
    // The server's own computer shows the hosted Space under the same team.
    let hosted = shared_space::share_statuses_at(&f.state.settings_path).unwrap();
    assert_eq!(hosted[0].team, Some(acme));

    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: TeamFileList = serde_json::from_slice(&body).unwrap();
    assert_eq!(list.access, TeamAccess::Read);
    assert_eq!(list.files, ["space.json"]);

    let (status, _) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.outsider.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/file?path=..%2Fteam.json",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn hosted_files_withhold_old_snapshots_with_private_quotes() {
    use wenlan_core::store::format::page::{Citation, Locator, PageFile};
    let (f, db) = fixture_with_daemon().await;
    let legacy_page = create_folder_test_page(&db, "Team notes", "authored").await;
    let id = legacy_page.id.as_str();
    let mut legacy = PageFile::new("Team notes", "The meeting starts on Tuesday. [1]");
    legacy.id = Some(id.into());
    legacy.citations.push(Citation {
        marker: 1,
        label: "“Fixture excerpt” (from Server's conversation)".into(),
        locator: Locator::Other("shared:quote".into()),
    });
    let old = render_test_version(&legacy, "server");
    let (old_sha, _) = version::write_version(&f.folder, "server", id, &old).unwrap();
    let old_path = format!(
        "members/server/pages/{id}/{}",
        version::version_file_name(&old_sha)
    );
    let safe_page = create_folder_test_page(&db, "Published note", "authored").await;
    sync_hosted_test_folder(&f, &db).await;
    let (status, files) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: TeamFileList = serde_json::from_slice(&files).unwrap();
    let (download, _) = call(
        &f.state,
        Method::GET,
        &format!("/team/v1/spaces/Design/file?path={old_path}"),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(
        (list.files.contains(&old_path), download),
        (false, StatusCode::NOT_FOUND),
        "an old private-source snapshot must be absent from the inventory and downloads"
    );
    let safe_path = list
        .files
        .iter()
        .find(|path| path.contains(&safe_page.id))
        .unwrap();
    let (status, body) = call(
        &f.state,
        Method::GET,
        &format!("/team/v1/spaces/Design/file?path={safe_path}"),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let safe = version::parse(safe_path.rsplit('/').next().unwrap(), &body).unwrap();
    assert_eq!(safe.page.title, "Published note");
    assert!(safe.meta.stay.is_some());
}

#[tokio::test]
async fn hosted_files_withhold_old_snapshots_of_generated_source_pages() {
    let f = fixture();
    let id = wenlan_core::document_enrichment::source_page_id("fixture", "/import.md");
    let legacy = version_text(&id, "server", "Private import fixture.");
    let (sha, _) = version::write_version(&f.folder, "server", &id, &legacy).unwrap();
    let path = format!(
        "members/server/pages/{id}/{}",
        version::version_file_name(&sha)
    );
    let (status, files) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: TeamFileList = serde_json::from_slice(&files).unwrap();
    let (download, _) = call(
        &f.state,
        Method::GET,
        &format!("/team/v1/spaces/Design/file?path={path}"),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(
        (list.files.contains(&path), download),
        (false, StatusCode::NOT_FOUND),
        "import snapshots must be absent from the inventory and downloads"
    );
}

#[tokio::test]
async fn hosted_files_withhold_ordinary_snapshots_that_name_private_imports() {
    use wenlan_core::store::format::page::{Basis, Citation, Locator, PageFile};

    let (f, db) = fixture_with_daemon().await;
    let imported_page = create_folder_test_page(&db, "Imported private title", "imported").await;
    let visible_page = create_folder_test_page(&db, "Published target", "authored").await;
    let safe_page = create_folder_test_page(&db, "Safe ordinary page", "authored").await;
    let ordinary_page = create_folder_test_page(&db, "Ordinary page", "authored").await;
    let shared_ids = db
        .list_shared_pages_scoped(
            "active",
            100,
            0,
            &wenlan_core::read_scope::ReadScope::Space("Design".into()),
        )
        .await
        .unwrap();
    assert!(shared_ids.iter().any(|page| page.id == visible_page.id));
    assert!(!shared_ids.iter().any(|page| page.id == imported_page.id));

    let import_snapshot = version_text(&imported_page.id, "server", "Legacy imported body.");
    let (import_sha, _) =
        version::write_version(&f.folder, "server", &imported_page.id, &import_snapshot).unwrap();
    let import_path = format!(
        "members/server/pages/{}/{}",
        imported_page.id,
        version::version_file_name(&import_sha)
    );

    let id = ordinary_page.id.as_str();
    let mut legacy = PageFile::new("Ordinary page", "A shared paragraph.");
    legacy.id = Some(id.to_string());
    legacy.citations.push(Citation {
        marker: 1,
        label: "[[Imported private title]]".into(),
        locator: Locator::Wenlan {
            id: imported_page.id.clone(),
            version: 1,
        },
    });
    legacy.basis.push(Basis {
        label: "[[Imported private title]]".into(),
        locator: Locator::Wenlan {
            id: imported_page.id,
            version: 1,
        },
    });
    let old = render_test_version(&legacy, "server");
    let (sha, _) = version::write_version(&f.folder, "server", id, &old).unwrap();
    let path = format!(
        "members/server/pages/{id}/{}",
        version::version_file_name(&sha)
    );

    let (status, files) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: TeamFileList = serde_json::from_slice(&files).unwrap();
    assert!(
        !list.files.contains(&import_path),
        "an ordinary-ID imported page must stay out of the inventory"
    );
    let (download, body) = call(
        &f.state,
        Method::GET,
        &format!("/team/v1/spaces/Design/file?path={path}"),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(
        (list.files.contains(&path), download),
        (false, StatusCode::NOT_FOUND),
        "an ordinary snapshot must not disclose a private import citation or basis"
    );
    assert!(!String::from_utf8_lossy(&body).contains("Imported private title"));
    let (download, _) = call(
        &f.state,
        Method::GET,
        &format!("/team/v1/spaces/Design/file?path={import_path}"),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(
        download,
        StatusCode::NOT_FOUND,
        "ordinary-ID imports stay hidden as pages"
    );

    db.mark_page_basis(&safe_page.id, &visible_page.id, 1, "fixture")
        .await
        .unwrap();
    sync_hosted_test_folder(&f, &db).await;
    let (status, files) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: TeamFileList = serde_json::from_slice(&files).unwrap();
    let safe_path = list
        .files
        .iter()
        .find(|path| path.contains(&safe_page.id))
        .expect("visible shared targets remain servable");
    let (status, body) = call(
        &f.state,
        Method::GET,
        &format!("/team/v1/spaces/Design/file?path={safe_path}"),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body = String::from_utf8(body).unwrap();
    assert!(body.contains("[[Published target]]"));
    assert!(body.contains(&visible_page.id));
}

#[tokio::test]
async fn hosted_files_withhold_old_per_private_source_placeholders() {
    use wenlan_core::store::format::page::{Citation, Locator, PageFile};

    let (f, db) = fixture_with_daemon().await;
    let page = create_folder_test_page(&db, "Old private placeholder", "authored").await;
    let id = page.id.as_str();
    let mut legacy = PageFile::new("Old private placeholder", "A shared paragraph. [1]");
    legacy.id = Some(id.into());
    legacy.citations.push(Citation {
        marker: 1,
        label: "Unavailable source".into(),
        locator: Locator::Other("shared:private-source".into()),
    });
    let old = render_test_version(&legacy, "server");
    let (sha, _) = version::write_version(&f.folder, "server", id, &old).unwrap();
    let path = format!(
        "members/server/pages/{id}/{}",
        version::version_file_name(&sha)
    );
    let (status, files) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: TeamFileList = serde_json::from_slice(&files).unwrap();
    let (download, _) = call(
        &f.state,
        Method::GET,
        &format!("/team/v1/spaces/Design/file?path={path}"),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(
        (list.files.contains(&path), download),
        (false, StatusCode::NOT_FOUND)
    );
}

#[tokio::test]
async fn hosted_files_deliver_archives_after_a_shared_page_is_deleted() {
    let (f, db) = fixture_with_daemon().await;
    let public = create_folder_test_page(&db, "Shared meeting", "authored").await;
    let imported = create_folder_test_page(&db, "Local import", "imported").await;
    assert_eq!(sync_hosted_test_folder(&f, &db).await.exported, 1);
    db.delete_page(&public.id).await.unwrap();
    db.delete_page(&imported.id).await.unwrap();
    assert_eq!(sync_hosted_test_folder(&f, &db).await.exported, 1);

    let (status, bytes) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: TeamFileList = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(list.files.len(), 2, "the archive should remain visible");
    let path = &list.files[1];
    assert!(path.contains(&public.id));
    let (status, archived) = call(
        &f.state,
        Method::GET,
        &format!("/team/v1/spaces/Design/file?path={path}"),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let version = version::parse(path.rsplit('/').next().unwrap(), &archived).unwrap();
    assert!(version.meta.archived);

    // An archive-shaped legacy file alone is no proof the import was shared.
    let mut legacy = version.page;
    legacy.id = Some(imported.id.clone());
    let old = version::render(&legacy, &version.meta);
    let (sha, _) = version::write_version(&f.folder, "server", &imported.id, &old).unwrap();
    let (status, _) = call(
        &f.state,
        Method::GET,
        &format!(
            "/team/v1/spaces/Design/file?path=members/server/pages/{}/{}",
            imported.id,
            version::version_file_name(&sha)
        ),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_writer_sends_only_their_own_whole_versions() {
    let (f, db) = fixture_with_daemon().await;
    let page = "page_plan";
    let mine = version_text(page, &f.writer.0.id, "We marry in May.");
    let name = version::version_file_name(&version::sha256_hex(mine.as_bytes()));
    let uri = format!("/team/v1/spaces/Design/versions/{page}/{name}");

    let (status, _) = call(
        &f.state,
        Method::PUT,
        &uri,
        Some(&f.writer.1),
        mine.clone().into(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(f
        .folder
        .join("members")
        .join(&f.writer.0.id)
        .join("pages")
        .join(page)
        .join(&name)
        .is_file());
    // The same file again changes nothing.
    let (status, _) = call(
        &f.state,
        Method::PUT,
        &uri,
        Some(&f.writer.1),
        mine.clone().into(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // A reader sends nothing.
    let theirs = version_text(page, &f.reader.0.id, "We marry in June.");
    let their_name = format!("{}.md", version::sha256_hex(theirs.as_bytes()));
    let (status, _) = call(
        &f.state,
        Method::PUT,
        &format!("/team/v1/spaces/Design/versions/{page}/{their_name}"),
        Some(&f.reader.1),
        theirs.into(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Another member's version, under the writer's key, is refused.
    let forged = version_text(page, &f.reader.0.id, "We marry in July.");
    let forged_name = format!("{}.md", version::sha256_hex(forged.as_bytes()));
    let (status, _) = call(
        &f.state,
        Method::PUT,
        &format!("/team/v1/spaces/Design/versions/{page}/{forged_name}"),
        Some(&f.writer.1),
        forged.into(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Bytes that do not match the name, or a version of another page.
    let (status, _) = call(
        &f.state,
        Method::PUT,
        &uri,
        Some(&f.writer.1),
        b"changed".to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = call(
        &f.state,
        Method::PUT,
        &format!("/team/v1/spaces/Design/versions/page_other/{name}"),
        Some(&f.writer.1),
        mine.into(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let pending: TeamFileList = serde_json::from_slice(&body).unwrap();
    assert_eq!(pending.files, ["space.json"]);
    assert_eq!(sync_hosted_test_folder(&f, &db).await.applied, 1);

    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: TeamFileList = serde_json::from_slice(&body).unwrap();
    assert_eq!(list.files.len(), 2);
    let path = &list.files[1];
    let (status, body) = call(
        &f.state,
        Method::GET,
        &format!(
            "/team/v1/spaces/Design/file?path={}",
            path.replace('/', "%2F")
        ),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let published = version::parse(path.rsplit('/').next().unwrap(), &body).unwrap();
    assert_eq!(published.page.body, "We marry in May.");
    assert!(published.meta.stay.is_some());
}

#[tokio::test]
async fn a_writers_proposals_and_decisions_land_in_their_own_folders() {
    let (f, db) = fixture_with_daemon().await;
    let published = create_folder_test_page(&db, "Plan", "authored").await;
    assert_eq!(sync_hosted_test_folder(&f, &db).await.exported, 1);
    let page = published.id.as_str();
    let root = &version::read_folder(&f.folder).pages[page][0];
    let render = |body: &str, proposal: bool, decides: Option<version::Decides>| {
        let mut file = wenlan_core::store::format::page::PageFile::new("Plan", body);
        file.id = Some(page.into());
        let meta = version::VersionMeta {
            stay: root.meta.stay.clone(),
            parent: Some(root.sha.clone()),
            merged: Vec::new(),
            body_digest: version::body_digest(body),
            author: version::Author {
                member: f.writer.0.id.clone(),
                kind: if proposal {
                    version::AuthorKind::Ai
                } else {
                    version::AuthorKind::Person
                },
                agent: None,
            },
            ts: "2026-11-11T05:00:00Z".into(),
            archived: false,
            imported: false,
            locked: true,
            proposal,
            decides,
            device: None,
        };
        version::render(&file, &meta)
    };
    let proposal = render("We marry in May.", true, None);
    let decision = render(
        "",
        false,
        Some(version::Decides {
            proposal: version::sha256_hex(proposal.as_bytes()),
            accepted: false,
        }),
    );
    for (text, kind) in [(proposal, "proposals"), (decision, "decisions")] {
        let name = version::version_file_name(&version::sha256_hex(text.as_bytes()));
        let (status, _) = call(
            &f.state,
            Method::PUT,
            &format!("/team/v1/spaces/Design/versions/{page}/{name}"),
            Some(&f.writer.1),
            text.into(),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{kind}");
        let dir = f.folder.join("members").join(&f.writer.0.id);
        assert!(dir.join(kind).join(page).join(&name).is_file(), "{kind}");
        assert!(!dir.join("pages").join(page).join(&name).exists(), "{kind}");
    }
    sync_hosted_test_folder(&f, &db).await;
    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: TeamFileList = serde_json::from_slice(&body).unwrap();
    assert!(list.files.iter().any(|path| path.contains("/proposals/")));
    assert!(list.files.iter().any(|path| path.contains("/decisions/")));
}

#[tokio::test]
async fn a_removed_member_is_refused_at_once() {
    let f = fixture();
    team::remove_member(&f.state.team_path, &f.writer.0.id).unwrap();
    let (status, _) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_browser_from_another_site_is_refused() {
    let f = fixture();
    let response = team_router(f.state.clone())
        .oneshot(
            Request::builder()
                .uri("/team/v1/me")
                .header(header::AUTHORIZATION, format!("Bearer {}", f.writer.1))
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[test]
fn join_codes_need_a_key_and_a_safe_address() {
    let key = team::new_key();
    assert_eq!(
        join_parts(&format!("https://team.example.com/#{key}"), None).unwrap(),
        ("https://team.example.com".to_string(), key.clone())
    );
    assert!(join_parts(&format!("http://team.example.com#{key}"), None).is_err());
    assert!(join_parts("https://team.example.com", None).is_err());
    // A link that ends in a key-shaped but wrong key asks for a new link;
    // only input that is not a link at all says "not an invite link".
    let wrong = format!("https://team.example.com/join#wlt_{}", "z".repeat(64));
    let said = |code: &str| match join_parts(code, None).unwrap_err() {
        ServerError::ValidationError(text) => text,
        other => panic!("{other:?}"),
    };
    assert!(said(&wrong).contains("not valid"), "{}", said(&wrong));
    assert!(said(&wrong).contains("new link"));
    assert!(said("https://team.example.com").contains("not an invite link"));
    assert!(said("https://team.example.com/join#hello").contains("not an invite link"));
    assert_eq!(
        join_parts("http://100.70.1.2:7879", Some(&key)).unwrap().0,
        "http://100.70.1.2:7879"
    );
}

#[tokio::test]
async fn only_the_owner_reaches_the_team_s_management_calls() {
    let f = fixture();
    for (method, uri) in [
        (Method::GET, "/team/v1/admin"),
        (Method::POST, "/team/v1/admin/members"),
        (Method::DELETE, "/team/v1/admin/members/x"),
    ] {
        let (status, _) = call(&f.state, method, uri, Some(&f.writer.1), vec![]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    let (status, _) = call(&f.state, Method::GET, "/team/v1/admin", None, vec![]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (_, owner_key) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    // Nothing but the team's own calls is passed on to this Wenlan.
    for uri in [
        "/team/v1/admin/../pages",
        "/team/v1/admin/join",
        "/team/v1/admin/members/x/y",
    ] {
        let (status, _) = call(&f.state, Method::GET, uri, Some(&owner_key), vec![]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    // A member id that a URL parser further on would read as another path
    // (`\` as `/`, then `..`), dots, or escapes: never passed on.
    for (method, uri) in [
        (Method::DELETE, "/team/v1/admin/members/..\\..\\pages\\p1"),
        (Method::PUT, "/team/v1/admin/members/..\\..\\config"),
        (
            Method::POST,
            "/team/v1/admin/members/..\\..\\..\\anything/key",
        ),
        (Method::PUT, "/team/v1/admin/members/..%5C..%5Cconfig"),
        (Method::PUT, "/team/v1/admin/members/.."),
        (Method::PUT, "/team/v1/admin/members/a.b"),
    ] {
        let (status, _) = call(&f.state, method, uri, Some(&owner_key), vec![]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    // An allowed call goes to this Wenlan over loopback (not running here).
    let (status, _) = call(
        &f.state,
        Method::GET,
        "/team/v1/admin",
        Some(&owner_key),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn the_owner_is_told_every_hosted_space_and_can_read_it() {
    let f = fixture();
    let (_, owner_key) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&owner_key),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let me: wenlan_types::team::TeamMe = serde_json::from_slice(&body).unwrap();
    assert_eq!(me.role, TeamRole::Owner);
    assert_eq!(me.spaces.len(), 1);
    assert_eq!(
        (me.spaces[0].space.as_str(), me.spaces[0].access),
        ("Design", TeamAccess::Write)
    );
    // With its id, which members' computers follow it by when renamed.
    assert!(me.spaces[0].id.is_some());
    let (status, _) = call(
        &f.state,
        Method::GET,
        "/team/v1/spaces/Design/files",
        Some(&owner_key),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

/// `people` names whoever may have changed a page the member can open, and
/// nobody else: id and name only, never a key, a key hash or an invite.
#[tokio::test]
async fn a_member_learns_only_the_names_of_people_in_their_spaces() {
    let f = fixture();
    let (owner, _) = team::owner_key(&f.state.team_path, "Lin").unwrap();
    let gone = team::add_member(
        &f.state.team_path,
        "Dee",
        &[TeamSpaceAccess {
            space: "Design".into(),
            access: TeamAccess::Write,
            id: None,
        }],
    )
    .unwrap();
    team::remove_member(&f.state.team_path, &gone.0.id).unwrap();
    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let me: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let people: Vec<wenlan_types::team::TeamPerson> =
        serde_json::from_value(me["people"].clone()).unwrap();
    let mut named: Vec<(&str, &str, bool)> = people
        .iter()
        .map(|person| (person.id.as_str(), person.name.as_str(), person.owner))
        .collect();
    named.sort();
    let mut want = vec![
        (f.writer.0.id.as_str(), "Amy", false),
        (f.reader.0.id.as_str(), "Bo", false),
        // A removed member's past changes keep their name.
        (gone.0.id.as_str(), "Dee", false),
        (owner.id.as_str(), "Lin", true),
    ];
    want.sort();
    assert_eq!(named, want, "Cy shares no Space with Bo");
    // Each person is an id, a name and the owner mark: nothing else.
    for person in me["people"].as_array().unwrap() {
        let keys: Vec<&String> = person.as_object().unwrap().keys().collect();
        assert!(
            keys.iter()
                .all(|key| ["id", "name", "owner"].contains(&key.as_str())),
            "{keys:?}"
        );
    }
    let text = String::from_utf8(body).unwrap();
    for secret in [
        &f.writer.1,
        &f.outsider.1,
        f.writer.0.key_sha256.as_ref().unwrap(),
    ] {
        assert!(!text.contains(secret.as_str()));
    }
    assert!(!text.contains("Cy") && !text.contains("Other") && !text.contains("join"));

    // Cy's only Space, "Other", is not hosted here: Cy is told of nobody.
    let (_, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.outsider.1),
        vec![],
    )
    .await;
    let me: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(me["people"], serde_json::json!([]));
}

// ===== Tool keys and the route table =====

#[test]
fn the_route_table_gives_a_browser_session_the_web_only() {
    use team::CredentialKind::{BrowserSession, LegacyKey, ToolKey};
    for path in [
        "/team/v1/me",
        "/team/v1/app/api/pages",
        "/auth/logout",
        "/auth/logout-all",
        "/team/v1/account/keys",
        "/team/v1/account/keys/k1",
        "/team/v1/account/desktop-link",
        "/auth/device/lookup",
        "/auth/device/approve",
    ] {
        assert!(credential_may_reach(BrowserSession, path), "{path}");
        assert!(
            credential_may_reach(LegacyKey, path) || path.starts_with("/auth/logout"),
            "{path}"
        );
    }
    for path in [
        "/mcp",
        "/mcp/Design",
        "/team/v1/admin",
        "/team/v1/admin/members/x/compromised",
        "/team/v1/spaces/design/files",
        "/team/v1/spaces/design/versions/p/n",
        "/team/v1/accounts",
        "/team/v1/mex",
        "/",
    ] {
        assert!(!credential_may_reach(BrowserSession, path), "{path}");
    }
    assert!(!credential_may_reach(LegacyKey, "/auth/logout"));
    assert!(!credential_may_reach(ToolKey, "/auth/logout"));
    assert!(!credential_may_reach(LegacyKey, "/auth/logout-all"));
    assert!(!credential_may_reach(ToolKey, "/auth/logout-all"));
}

#[test]
fn the_route_table_gives_a_tool_key_only_mcp() {
    use team::CredentialKind::{LegacyKey, ToolKey};
    for path in ["/mcp", "/mcp/Design", "/mcp/Design/x"] {
        assert!(credential_may_reach(ToolKey, path), "{path}");
        assert!(credential_may_reach(LegacyKey, path), "{path}");
    }
    for path in [
        "/team/v1/me",
        "/team/v1/admin",
        "/team/v1/admin/members/x/compromised",
        "/team/v1/app/anything",
        "/team/v1/spaces/design/files",
        "/team/v1/account/keys",
        "/team/v1/account/desktop-link",
        "/auth/device/approve",
        "/mcpx",
        "/",
    ] {
        assert!(!credential_may_reach(ToolKey, path), "{path}");
        assert!(credential_may_reach(LegacyKey, path), "{path}");
    }
}

#[tokio::test]
async fn a_tool_key_is_refused_on_every_route_but_mcp() {
    let f = fixture();
    let (_, tool) = team::issue_tool_key(&f.state.team_path, &f.writer.0.id, "Cursor").unwrap();
    let page = "p1";
    let name = format!("{}.md", "a".repeat(64));
    let put = format!("/team/v1/spaces/design/versions/{page}/{name}");
    let routes: Vec<(Method, String)> = vec![
        (Method::GET, "/team/v1/me".into()),
        (Method::POST, "/team/v1/me".into()),
        (Method::GET, "/team/v1/admin".into()),
        (Method::PUT, "/team/v1/admin".into()),
        (Method::POST, "/team/v1/admin/members".into()),
        (Method::POST, "/team/v1/admin/spaces".into()),
        (Method::DELETE, "/team/v1/admin/members/x".into()),
        (Method::POST, "/team/v1/admin/members/x/key".into()),
        (Method::POST, "/team/v1/admin/members/x/compromised".into()),
        (Method::GET, "/team/v1/spaces/Design/files".into()),
        (
            Method::GET,
            "/team/v1/spaces/Design/file?path=space.json".into(),
        ),
        (Method::PUT, put),
        (Method::GET, "/team/v1/app/api/pages".into()),
        (Method::POST, "/team/v1/app/api/pages".into()),
        (Method::GET, "/team/v1/account/keys".into()),
        (Method::GET, "/nothing-here".into()),
    ];
    for (method, uri) in routes {
        let (status, _) = call(&f.state, method.clone(), &uri, Some(&tool), b"x".to_vec()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    // The same key passes the table on /mcp (whatever the MCP service then
    // answers, it is not the table's 401 or 403).
    for uri in ["/mcp", "/mcp/Design"] {
        let (status, _) = call(&f.state, Method::GET, uri, Some(&tool), vec![]).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "{uri}");
        assert_ne!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
    // The member's legacy key still reaches what it did.
    let (status, _) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // A revoked or unknown tool key is 401 everywhere.
    let (id, revoked) = team::issue_tool_key(&f.state.team_path, &f.writer.0.id, "Old").unwrap();
    team::revoke_tool_key(&f.state.team_path, &f.writer.0.id, &id).unwrap();
    for uri in ["/mcp", "/team/v1/me"] {
        let (status, _) = call(&f.state, Method::GET, uri, Some(&revoked), vec![]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
}

#[tokio::test]
async fn an_owner_tool_key_does_not_open_the_management_calls() {
    let f = fixture();
    let (owner, _) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let (_, tool) = team::issue_tool_key(&f.state.team_path, &owner.id, "Cursor").unwrap();
    let uri = format!("/team/v1/admin/members/{}/compromised", f.writer.0.id);
    let (status, _) = call(&f.state, Method::POST, &uri, Some(&tool), vec![]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Nothing happened to Amy.
    assert!(team::authenticate(&f.state.team_path, &f.writer.1)
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn the_owner_resets_a_compromised_account() {
    let f = fixture();
    let (_, tool) = team::issue_tool_key(&f.state.team_path, &f.writer.0.id, "Cursor").unwrap();
    let uri = format!("/team/v1/admin/members/{}/compromised", f.writer.0.id);

    // Not for a member, or without a key.
    let (status, _) = call(&f.state, Method::POST, &uri, Some(&f.reader.1), vec![]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&f.state, Method::POST, &uri, None, vec![]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (_, owner_key) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let (status, _) = call(&f.state, Method::GET, &uri, Some(&owner_key), vec![]).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(
        &f.state,
        Method::POST,
        "/team/v1/admin/members/nobody/compromised",
        Some(&owner_key),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = call(&f.state, Method::POST, &uri, Some(&owner_key), vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let answer: wenlan_types::team::TeamMemberKey = serde_json::from_slice(&body).unwrap();
    assert_eq!(answer.member.id, f.writer.0.id);
    assert!(wenlan_types::team::is_team_key(&answer.key));
    for dead in [&f.writer.1, &tool] {
        let (status, _) = call(&f.state, Method::GET, "/mcp", Some(dead), vec![]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let (status, _) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&answer.key),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

// ===== Sign-in invites: owner admin =====

#[tokio::test]
async fn ux_team_1_only_the_shown_change_once_and_only_while_the_team_is_the_same() {
    use axum::extract::connect_info::ConnectInfo;
    use serde_json::{json, Value};
    use wenlan_types::requests::{CALLER_HEADER, MCP_CALLER_VALUE};

    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::ux_team_1_only_the_shown_change_once_and_only_while_the_team_is_the_same",
        &[("WENLAN_NO_AUTOSTART", "1"), (TEAM_URL_ENV, "https://new.example.com")], scratch.path(),
    ) {
        return;
    }
    let root = wenlan_core::config::data_root();
    let f = fixture_at(tempfile::tempdir().unwrap(), &root);
    let path = &f.state.team_path;
    team::ensure_owner(path, "Owner").unwrap();
    team::rename_team(path, "Acme").unwrap();
    with_url(&f);
    let app = crate::router::build_router(Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState::new(),
    )));
    let post = |route: &str, body: Value, extra: Option<(&str, &str)>| {
        let mut request = Request::builder()
            .method("POST")
            .uri(format!("/api/team/ai-tool/{route}"))
            .header("host", "localhost:7878")
            .header("content-type", "application/json")
            .header(CALLER_HEADER, MCP_CALLER_VALUE);
        if let Some((name, value)) = extra {
            request = request.header(name, value);
        }
        let mut req = request.body(Body::from(body.to_string())).unwrap();
        req.extensions_mut()
            .insert(ConnectInfo::<std::net::SocketAddr>(
                "127.0.0.1:50000".parse().unwrap(),
            ));
        let app = app.clone();
        async move {
            let response = app.oneshot(req).await.unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
            (status, serde_json::from_slice::<Value>(&bytes).unwrap())
        }
    };
    let ask = |change: Value| post("question", change, None);
    let yes = |question: &Value| json!({"id":question["ask"]["id"],"version":question["ask"]["version"],"source":"host_prompt"});
    let invite =
        json!({"action":"invite","person":"Dee","spaces":[{"space":"Design","access":"read"}]});
    let before = std::fs::read(path).unwrap();
    let (_, q) = ask(invite.clone()).await;
    assert_eq!(
        q["ask"]["lines"],
        json!([
            "Invite “Dee” to “Acme”?",
            "Link for https://new.example.com.",
            "Can read “Design”.",
            "Copies link to clipboard. Anyone with it can join until you remove them."
        ])
    );
    let (_, removal) = ask(json!({"action":"remove","person":"Amy"})).await;
    let mut swapped = yes(&q);
    swapped["id"] = removal["ask"]["id"].clone();
    assert_eq!(post("answer", swapped, None).await.0, StatusCode::CONFLICT);
    for header in [
        ("origin", "http://localhost:7878"),
        (crate::team_actor::MEMBER_HEADER, "member"),
    ] {
        assert!(!post("question", invite.clone(), Some(header))
            .await
            .0
            .is_success());
        assert!(!post("answer", yes(&q), Some(header)).await.0.is_success());
    }
    assert_eq!(std::fs::read(path).unwrap(), before);
    let (status, reply) = post("answer", yes(&q), None).await;
    assert_eq!(status, StatusCode::OK);
    let message = reply["message"].as_str().unwrap();
    assert_eq!(message, "Invited Dee to Acme");
    let link = reply["link"].as_str().unwrap();
    let key = link.strip_prefix("https://new.example.com/join#").unwrap();
    assert!(!message.contains(key));
    let dee = team::authenticate(path, key).unwrap().unwrap();
    assert_eq!(dee.name, "Dee");
    assert_eq!(dee.access("Design"), Some(TeamAccess::Read));
    assert_eq!(dee.library_access(), None);
    assert!(!std::fs::read_to_string(path).unwrap().contains(key));
    assert_eq!(post("answer", yes(&q), None).await.0, StatusCode::CONFLICT);

    let change = json!({"action":"change_spaces","person":"Amy","spaces":[{"space":"Design","access":"read"}]});
    let (_, q) = ask(change.clone()).await;
    assert!(q.to_string().contains("Loses editing in “Design”"));
    team::rename_team(path, "Studio").unwrap();
    assert_eq!(post("answer", yes(&q), None).await.0, StatusCode::CONFLICT);
    assert_eq!(
        team::authenticate(path, &f.writer.1)
            .unwrap()
            .unwrap()
            .access("Design"),
        Some(TeamAccess::Write)
    );
    let (_, q) = ask(change).await;
    assert!(q.to_string().contains("Studio"));
    assert_eq!(post("answer", yes(&q), None).await.0, StatusCode::OK);
    let amy = team::authenticate(path, &f.writer.1).unwrap().unwrap();
    assert_eq!(amy.access("Design"), Some(TeamAccess::Read));
    assert_eq!(amy.library_access(), None);

    let remove = json!({"action":"remove","person":"Dee"});
    let (_, q) = ask(remove).await;
    assert!(q.to_string().contains("Loses “Design” (can read)"));
    assert_eq!(post("answer", yes(&q), None).await.0, StatusCode::OK);
    assert!(team::authenticate(path, key).unwrap().is_none());
    team::add_member(path, "AMY", &[]).unwrap();
    let (_, q) = ask(json!({"action":"remove","person":"Amy"})).await;
    assert!(q["refused"]
        .as_str()
        .unwrap()
        .contains("Two or more people"));
}

fn with_url(f: &Fixture) {
    team::set_url(&f.state.team_path, Some("https://team.example.com")).unwrap();
}

#[tokio::test]
async fn the_owner_makes_an_invite_with_a_link_and_nobody_else_can() {
    let f = fixture();
    with_url(&f);
    let (owner, owner_key) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let (_, tool) = team::issue_tool_key(&f.state.team_path, &owner.id, "Cursor").unwrap();
    let request = serde_json::json!({
        "name": "Dee", "email": "dee@example.com",
        "spaces": [{"space": "Design", "access": "write"}]
    })
    .to_string()
    .into_bytes();
    let uri = "/team/v1/admin/invites";
    // A member, a tool key (the owner's too), and no key: refused.
    for key in [Some(f.writer.1.as_str()), Some(tool.as_str()), None] {
        let (status, _) = call(&f.state, Method::POST, uri, key, request.clone()).await;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED),
            "{status}"
        );
    }
    assert_eq!(
        team::read_team(&f.state.team_path)
            .unwrap()
            .members
            .iter()
            .filter(|m| m.name == "Dee")
            .count(),
        0
    );

    let (status, body) = call(
        &f.state,
        Method::POST,
        uri,
        Some(&owner_key),
        request.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let answer: wenlan_types::team::TeamInviteLink = serde_json::from_slice(&body).unwrap();
    assert_eq!(answer.member.name, "Dee");
    let token = answer
        .link
        .strip_prefix("https://team.example.com/join#")
        .unwrap();
    assert!(wenlan_types::team::is_invite_token(token));
    let dee = team::read_team(&f.state.team_path)
        .unwrap()
        .members
        .into_iter()
        .find(|m| m.id == answer.member.id)
        .unwrap();
    assert!(dee.key_sha256.is_none());
    assert_eq!(
        dee.invite.as_ref().unwrap().email.as_deref(),
        Some("dee@example.com")
    );
    assert_eq!(dee.access("Design"), Some(TeamAccess::Write));
    // The link is not a key: it opens nothing.
    let (status, _) = call(&f.state, Method::GET, "/team/v1/me", Some(token), vec![]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A bad email or name is a 400 and makes nobody.
    let bad = serde_json::json!({"name": "Eve", "email": "nope", "spaces": []})
        .to_string()
        .into_bytes();
    let (status, _) = call(&f.state, Method::POST, uri, Some(&owner_key), bad).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Reissue replaces the token; approve with nobody waiting is a 400.
    let reissue = format!("/team/v1/admin/members/{}/invite", dee.id);
    let (status, body) = call(&f.state, Method::POST, &reissue, Some(&owner_key), vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let again: wenlan_types::team::TeamInviteLink = serde_json::from_slice(&body).unwrap();
    assert_ne!(again.link, answer.link);
    let approve = format!("/team/v1/admin/members/{}/approve", dee.id);
    let (status, _) = call(&f.state, Method::POST, &approve, Some(&owner_key), vec![]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &f.state,
        Method::POST,
        "/team/v1/admin/members/nobody/approve",
        Some(&owner_key),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_invite_needs_the_teams_address_for_its_link() {
    let f = fixture();
    let (_, owner_key) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let body = serde_json::json!({"name": "Dee", "spaces": []})
        .to_string()
        .into_bytes();
    let (status, _) = call(
        &f.state,
        Method::POST,
        "/team/v1/admin/invites",
        Some(&owner_key),
        body,
    )
    .await;
    // (The test process may set WENLAN_TEAM_URL; without it this is a 409.)
    if env_value(TEAM_URL_ENV).is_none() {
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(team::read_team(&f.state.team_path)
            .unwrap()
            .members
            .iter()
            .all(|m| m.name != "Dee"));
    }
}

#[tokio::test]
async fn a_browser_session_cannot_reach_the_invite_admin_calls() {
    let f = fixture();
    with_url(&f);
    let (owner, _) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let token = f.state.sessions.create_fresh(&owner.id).unwrap();
    for (method, uri) in [
        (Method::POST, "/team/v1/admin/invites".to_string()),
        (
            Method::POST,
            format!("/team/v1/admin/members/{}/invite", f.writer.0.id),
        ),
        (
            Method::POST,
            format!("/team/v1/admin/members/{}/approve", f.writer.0.id),
        ),
    ] {
        let req = Request::builder()
            .method(method.clone())
            .uri(&uri)
            .header(header::ORIGIN, "https://team.example.com")
            .header(
                header::COOKIE,
                format!("{}={token}", crate::team_session::COOKIE_NAME),
            )
            .body(Body::from("{}"))
            .unwrap();
        let response = team_router(f.state.clone()).oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {uri}");
    }
    assert!(!credential_may_reach(
        team::CredentialKind::BrowserSession,
        "/team/v1/admin/invites"
    ));
    // The sign-in start is public, like the other /auth entry points.
    assert!(credential_may_reach(
        team::CredentialKind::BrowserSession,
        "/auth/invite/google"
    ));
}

#[tokio::test]
async fn a_tool_key_is_refused_on_the_invite_admin_calls() {
    let f = fixture();
    with_url(&f);
    let (owner, _) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let (_, tool) = team::issue_tool_key(&f.state.team_path, &owner.id, "Cursor").unwrap();
    for uri in [
        "/team/v1/admin/invites".to_string(),
        format!("/team/v1/admin/members/{}/invite", f.writer.0.id),
        format!("/team/v1/admin/members/{}/approve", f.writer.0.id),
    ] {
        let (status, _) = call(&f.state, Method::POST, &uri, Some(&tool), b"{}".to_vec()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
}

// ===== Browser sessions =====

const ORIGIN: &str = "https://team.example.com";
const DAY: u64 = 24 * 60 * 60;

/// A fixture whose session clock the test moves, and whose own address is
/// [`ORIGIN`].
fn session_fixture() -> (Fixture, Arc<std::sync::atomic::AtomicU64>) {
    use std::sync::atomic::{AtomicU64, Ordering};
    let mut f = fixture();
    team::set_url(&f.state.team_path, Some(ORIGIN)).unwrap();
    let base = std::time::Instant::now();
    let offset = Arc::new(AtomicU64::new(0));
    let seen = offset.clone();
    f.state.sessions = Arc::new(crate::team_session::SessionStore::with_clock(Arc::new(
        move || base + std::time::Duration::from_secs(seen.load(Ordering::SeqCst)),
    )));
    (f, offset)
}

async fn browser(
    state: &TeamState,
    method: Method,
    uri: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
    bearer: Option<&str>,
) -> Response {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(token) = cookie {
        req = req.header(header::COOKIE, format!("__Host-wenlan-session={token}"));
    }
    if let Some(origin) = origin {
        req = req.header(header::ORIGIN, origin);
    }
    if let Some(key) = bearer {
        req = req.header(header::AUTHORIZATION, format!("Bearer {key}"));
    }
    team_router(state.clone())
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

fn no_store(response: &Response) -> bool {
    response
        .headers()
        .get(header::CACHE_CONTROL)
        .is_some_and(|v| v == "no-store")
}

#[tokio::test]
async fn rulesync_team_project_review_requires_a_current_write_session() {
    let (f, db) = fixture_with_daemon().await;
    team::set_url(&f.state.team_path, Some(ORIGIN)).unwrap();
    team::owner_key(&f.state.team_path, "Team owner").unwrap();
    std::fs::write(
        f.state.settings_path.with_file_name("repo-wiki.json"),
        serde_json::to_vec(&serde_json::json!({
            "bindings": [{
                "space": "Design",
                "repo_root": f._dir.path().join("repo"),
                "folder": "wiki",
                "remote_url": "https://github.com/acme/design.git",
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let seed = rulesync_team::update_hosted_rules(&f.state.settings_path, "Design", "Initial rule")
        .unwrap();
    rulesync_team::decide_local_space_proposal(&f.state.settings_path, "Design", &seed, true)
        .unwrap();
    let page = create_folder_test_page(&db, "Shared project page", "authored").await;
    sync_hosted_test_folder(&f, &db).await;
    let files = "/team/v1/spaces/Design/files";
    let (status, body) = call(&f.state, Method::GET, files, Some(&f.reader.1), vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let list: TeamFileList = serde_json::from_slice(&body).unwrap();
    assert!(list.files.iter().any(|path| path.contains(&page.id)));
    let rules = list.rules.unwrap();
    assert_eq!(rules.project.as_ref().unwrap().space, "Design");
    assert!(list.files.contains(&rules.file));
    let (status, body) = call(
        &f.state,
        Method::GET,
        &format!("/team/v1/spaces/Design/file?path={}", rules.file),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the advertised Rules version must download"
    );
    assert!(String::from_utf8(body).unwrap().contains("Initial rule"));
    let revision = rules
        .file
        .rsplit('/')
        .next()
        .and_then(version::version_sha)
        .unwrap();

    let mut page = wenlan_core::store::format::page::PageFile::new("Rules", "Review every edit");
    page.id = Some(rules.page_id.clone());
    let text = version::render(
        &page,
        &version::VersionMeta {
            stay: None,
            parent: Some(revision.into()),
            merged: Vec::new(),
            body_digest: version::body_digest(&page.body),
            author: version::Author {
                member: f.reader.0.id.clone(),
                kind: version::AuthorKind::Ai,
                agent: None,
            },
            ts: "2026-11-18T05:00:00Z".into(),
            archived: false,
            imported: false,
            locked: true,
            proposal: true,
            decides: None,
            device: None,
        },
    );
    let proposal = version::sha256_hex(text.as_bytes());
    let name = version::version_file_name(&proposal);
    let upload = format!("/team/v1/spaces/Design/versions/{}/{name}", rules.page_id);
    let (status, _) = call(
        &f.state,
        Method::PUT,
        &upload,
        Some(&f.reader.1),
        text.into_bytes(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = call(
        &f.state,
        Method::GET,
        &format!(
            "/team/v1/spaces/Design/file?path=members/{}/proposals/{}/{name}",
            f.reader.0.id, rules.page_id
        ),
        Some(&f.reader.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let forged = version_text(&rules.page_id, &f.writer.0.id, "Unapproved team rules");
    let forged_name = version::version_file_name(&version::sha256_hex(forged.as_bytes()));
    let forged_path = format!(
        "/team/v1/spaces/Design/versions/{}/{forged_name}",
        rules.page_id
    );
    let (status, _) = call(
        &f.state,
        Method::PUT,
        &forged_path,
        Some(&f.writer.1),
        forged.into_bytes(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let review = "/team/v1/spaces/Design/rules/proposals";
    let (status, _) = call(&f.state, Method::GET, review, Some(&f.writer.1), vec![]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Write access alone no longer reviews: only the owner or an admin does,
    // signed in a moment ago.
    let writer = f.state.sessions.create_fresh(&f.writer.0.id).unwrap();
    let reader = f.state.sessions.create(&f.reader.0.id).unwrap();
    let response = browser(&f.state, Method::GET, review, Some(&writer), None, None).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    team::set_admin(&f.state.team_path, &f.writer.0.id, true).unwrap();
    let response = browser(&f.state, Method::GET, review, Some(&writer), None, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response_text(response).await.contains(&proposal));
    let decision = format!("{review}/{proposal}/decision");
    let accept = |token: &str| {
        team_router(f.state.clone()).oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(&decision)
                .header(header::COOKIE, format!("__Host-wenlan-session={token}"))
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"accept":true}"#))
                .unwrap(),
        )
    };
    assert_eq!(
        accept(&reader).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        accept(&writer).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        accept(&writer).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    let approved = rulesync_team::hosted_project_layer(&f.state.settings_path, "Design")
        .unwrap()
        .unwrap();
    assert_eq!(approved.markdown, "Review every edit");

    team::update_member(&f.state.team_path, &f.reader.0.id, None, Some(&[]), false).unwrap();
    let (status, _) = call(&f.state, Method::GET, files, Some(&f.reader.1), vec![]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_session_cookie_reaches_me_and_the_app_gate_and_nothing_else() {
    let (f, _) = session_fixture();
    let token = f.state.sessions.create(&f.writer.0.id).unwrap();
    let get = |uri: &'static str| browser(&f.state, Method::GET, uri, Some(&token), None, None);

    let me = get("/team/v1/me").await;
    assert_eq!(me.status(), StatusCode::OK);
    assert!(no_store(&me));
    let bytes = to_bytes(me.into_body(), 1 << 20).await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains(&f.writer.0.id));

    let gate = get("/team/v1/app/api/pages").await;
    assert_ne!(gate.status(), StatusCode::UNAUTHORIZED);
    assert_ne!(gate.status(), StatusCode::FORBIDDEN);
    assert!(no_store(&gate));
    // A write on the gate from the server's own page passes the table too.
    let post = browser(
        &f.state,
        Method::POST,
        "/team/v1/app/api/pages",
        Some(&token),
        Some(ORIGIN),
        None,
    )
    .await;
    assert_ne!(post.status(), StatusCode::UNAUTHORIZED);
    assert_ne!(post.status(), StatusCode::FORBIDDEN);

    let page = "p1";
    let name = format!("{}.md", "a".repeat(64));
    let put = format!("/team/v1/spaces/design/versions/{page}/{name}");
    for (method, uri) in [
        (Method::GET, "/mcp".to_string()),
        (Method::POST, "/mcp/Design".to_string()),
        (Method::GET, "/team/v1/spaces/Design/files".to_string()),
        (
            Method::GET,
            "/team/v1/spaces/Design/file?path=x".to_string(),
        ),
        (Method::PUT, put),
        (Method::GET, "/team/v1/admin".to_string()),
        (Method::POST, "/team/v1/admin/members".to_string()),
        (
            Method::POST,
            "/team/v1/admin/members/x/compromised".to_string(),
        ),
    ] {
        let response = browser(
            &f.state,
            method.clone(),
            &uri,
            Some(&token),
            Some(ORIGIN),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {uri}");
        assert!(no_store(&response), "{method} {uri}");
    }
    // An owner's cookie does not open the owner's calls either, yet.
    let (owner, _) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let owner_token = f.state.sessions.create(&owner.id).unwrap();
    let response = browser(
        &f.state,
        Method::GET,
        "/team/v1/admin",
        Some(&owner_token),
        None,
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_wrong_bearer_is_refused_even_with_a_good_cookie() {
    let (f, _) = session_fixture();
    let token = f.state.sessions.create(&f.writer.0.id).unwrap();
    let wrong = format!("wlt_{}", "0".repeat(64));
    for bearer in [wrong.as_str(), "", "garbage"] {
        let response = browser(
            &f.state,
            Method::GET,
            "/team/v1/me",
            Some(&token),
            None,
            Some(bearer),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{bearer:?}");
    }
    // A good key with the cookie is the key's request, as before.
    let response = browser(
        &f.state,
        Method::GET,
        "/mcp",
        Some(&token),
        None,
        Some(&f.writer.1),
    )
    .await;
    assert_ne!(response.status(), StatusCode::UNAUTHORIZED);
    assert_ne!(response.status(), StatusCode::FORBIDDEN);
    assert!(!no_store(&response) || response.status() != StatusCode::OK);
}

#[tokio::test]
async fn a_cookie_change_needs_this_servers_exact_origin() {
    let (f, _) = session_fixture();
    let token = f.state.sessions.create(&f.writer.0.id).unwrap();
    let uri = "/team/v1/app/api/pages";
    for origin in [
        None,
        Some("null"),
        Some("http://team.example.com"),
        Some("https://team.example.com:8443"),
        Some("https://team.example.com."),
        Some("https://evil.example"),
        Some("https://team.example.com/"),
    ] {
        let response = browser(&f.state, Method::POST, uri, Some(&token), origin, None).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{origin:?}");
    }
    // No Host-based fallback: a page at the very Host it called still fails.
    let response = team_router(f.state.clone())
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header(header::COOKIE, format!("__Host-wenlan-session={token}"))
                .header(header::HOST, "other.example")
                .header(header::ORIGIN, "https://other.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = browser(
        &f.state,
        Method::POST,
        uri,
        Some(&token),
        Some(ORIGIN),
        None,
    )
    .await;
    assert_ne!(response.status(), StatusCode::FORBIDDEN);
    // A read needs no Origin, but one that is present must be the server's.
    let response = browser(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = browser(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&token),
        Some("https://evil.example"),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    // Without a configured address no change passes.
    team::set_url(&f.state.team_path, None).unwrap();
    let response = browser(
        &f.state,
        Method::POST,
        uri,
        Some(&token),
        Some(ORIGIN),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_bearer_request_keeps_the_origin_rules_it_had() {
    let (f, _) = session_fixture();
    // The same-Host fallback still serves the app gate for a key.
    let response = team_router(f.state.clone())
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/team/v1/app/api/pages")
                .header(header::AUTHORIZATION, format!("Bearer {}", f.writer.1))
                .header(header::HOST, "other.example")
                .header(header::ORIGIN, "https://other.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_ne!(response.status(), StatusCode::FORBIDDEN);
    assert!(!no_store(&response) || response.status() != StatusCode::OK);
}

#[tokio::test]
async fn a_removed_members_cookie_is_refused_and_forgotten() {
    let (f, _) = session_fixture();
    let token = f.state.sessions.create(&f.writer.0.id).unwrap();
    let uri = "/team/v1/me";
    let ok = browser(&f.state, Method::GET, uri, Some(&token), None, None).await;
    assert_eq!(ok.status(), StatusCode::OK);
    team::remove_member(&f.state.team_path, &f.writer.0.id).unwrap();
    let response = browser(&f.state, Method::GET, uri, Some(&token), None, None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(no_store(&response));
    assert!(f.state.sessions.lookup(&token).is_none());
}

#[tokio::test]
async fn idle_and_absolute_expiry_refuse_and_remove_the_session() {
    use std::sync::atomic::Ordering;
    let (f, clock) = session_fixture();
    let uri = "/team/v1/me";
    let idle = f.state.sessions.create(&f.writer.0.id).unwrap();
    clock.fetch_add(30 * DAY, Ordering::SeqCst);
    let response = browser(&f.state, Method::GET, uri, Some(&idle), None, None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(f.state.sessions.len(), 0);

    let long = f.state.sessions.create(&f.writer.0.id).unwrap();
    for _ in 0..3 {
        clock.fetch_add(29 * DAY, Ordering::SeqCst);
        let response = browser(&f.state, Method::GET, uri, Some(&long), None, None).await;
        assert_eq!(response.status(), StatusCode::OK);
    }
    clock.fetch_add(3 * DAY, Ordering::SeqCst);
    let response = browser(&f.state, Method::GET, uri, Some(&long), None, None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(f.state.sessions.len(), 0);
}

#[tokio::test]
async fn logout_ends_the_session_and_clears_the_cookie() {
    let (f, _) = session_fixture();
    let token = f.state.sessions.create(&f.writer.0.id).unwrap();
    let other = f.state.sessions.create(&f.writer.0.id).unwrap();
    let uri = "/auth/logout";
    // Without the server's Origin it does nothing.
    let response = browser(&f.state, Method::POST, uri, Some(&token), None, None).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(f.state.sessions.lookup(&token).is_some());
    // A key has no session to end.
    let response = browser(&f.state, Method::POST, uri, None, None, Some(&f.writer.1)).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = browser(
        &f.state,
        Method::POST,
        uri,
        Some(&token),
        Some(ORIGIN),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let headers = response.headers();
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(
        headers[header::SET_COOKIE],
        "__Host-wenlan-session=; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=0"
    );
    let response = browser(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    // Only that browser's session ended.
    let response = browser(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&other),
        None,
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn compromise_reset_and_removal_through_the_owner_end_the_sessions() {
    let (f, _) = session_fixture();
    let (_, owner_key) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let token = f.state.sessions.create(&f.writer.0.id).unwrap();
    let uri = format!("/team/v1/admin/members/{}/compromised", f.writer.0.id);
    let (status, _) = call(&f.state, Method::POST, &uri, Some(&owner_key), vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let response = browser(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(f.state.sessions.len(), 0);
}

#[tokio::test]
async fn an_unknown_or_malformed_cookie_is_401() {
    let (f, _) = session_fixture();
    for token in ["x", &"0".repeat(64), ""] {
        let response = browser(
            &f.state,
            Method::GET,
            "/team/v1/me",
            Some(token),
            None,
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{token:?}");
    }
    let response = browser(&f.state, Method::GET, "/team/v1/me", None, None, None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn me_says_how_the_request_signed_in_and_which_accounts_are_linked() {
    let (f, _) = session_fixture();
    let json = |response: Response| async move {
        let bytes = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
    };
    // A key: no account yet.
    let by_key = browser(
        &f.state,
        Method::GET,
        "/team/v1/me",
        None,
        None,
        Some(&f.writer.1),
    )
    .await;
    assert_eq!(by_key.status(), StatusCode::OK);
    let by_key = json(by_key).await;
    assert_eq!(by_key["signed_in_with"], "key");
    assert!(by_key.get("accounts").is_none());

    // The same member with a GitHub account, by cookie: the provider and
    // the email, never the subject id.
    team::link_identity(
        &f.state.team_path,
        &f.writer.0.id,
        team::Identity {
            issuer: "https://github.com".into(),
            subject: "subject-4242".into(),
            email: Some("amy@example.com".into()),
            linked_at: String::new(),
        },
    )
    .unwrap();
    let token = f.state.sessions.create(&f.writer.0.id).unwrap();
    let by_cookie = browser(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&token),
        None,
        None,
    )
    .await;
    let text = {
        let bytes = to_bytes(by_cookie.into_body(), 1 << 20).await.unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    };
    assert!(!text.contains("subject-4242"));
    let me: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(me["signed_in_with"], "browser");
    assert_eq!(me["accounts"][0]["provider"], "github");
    assert_eq!(me["accounts"][0]["email"], "amy@example.com");
}

#[tokio::test]
async fn logout_all_ends_every_session_of_the_member_and_nobody_elses() {
    let (f, _) = session_fixture();
    let uri = "/auth/logout-all";
    let mine = f.state.sessions.create(&f.writer.0.id).unwrap();
    let mine_elsewhere = f.state.sessions.create(&f.writer.0.id).unwrap();
    let theirs = f.state.sessions.create(&f.reader.0.id).unwrap();

    // The server's exact origin only, and only from a browser.
    for origin in [None, Some("https://evil.example")] {
        let response = browser(&f.state, Method::POST, uri, Some(&mine), origin, None).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{origin:?}");
    }
    let response = browser(&f.state, Method::POST, uri, None, None, Some(&f.writer.1)).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(f.state.sessions.lookup(&mine_elsewhere).is_some());

    let response = browser(&f.state, Method::POST, uri, Some(&mine), Some(ORIGIN), None).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .contains("Max-Age=0"));
    for token in [&mine, &mine_elsewhere] {
        let me = browser(
            &f.state,
            Method::GET,
            "/team/v1/me",
            Some(token),
            None,
            None,
        )
        .await;
        assert_eq!(me.status(), StatusCode::UNAUTHORIZED);
    }
    let me = browser(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&theirs),
        None,
        None,
    )
    .await;
    assert_eq!(me.status(), StatusCode::OK);
    // Their AI tool keys are untouched.
    let (status, _) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

/// A team started at a loopback invite address (`--url http://127.0.0.1:…`)
/// listens on this computer only, never on the network; any other address
/// still listens on every network so teammates can reach it.
#[test]
fn local_only_team_listens_on_loopback_only() {
    for url in [
        "http://127.0.0.1:17944",
        "http://localhost:17944",
        "http://LOCALHOST:17944",
        "http://[::1]:17944",
        "http://127.0.0.2:17944",
    ] {
        let addr: std::net::SocketAddr = listen_addr(Some(url), 17944)
            .parse()
            .unwrap_or_else(|_| panic!("{url}: not a socket address"));
        assert!(addr.ip().is_loopback(), "{url} listened on {addr}");
        assert_eq!(addr.port(), 17944);
    }
    for url in [
        Some("http://192.168.1.20:7879"),
        Some("http://100.101.102.103:7879"),
        Some("https://wenlan.example.com"),
        None,
    ] {
        assert_eq!(listen_addr(url, 7879), "0.0.0.0:7879", "{url:?}");
    }
}

/// The loopback address really binds loopback only: the socket the team
/// listener would open is not on an unspecified (every network) address.
#[tokio::test]
async fn local_only_team_binds_loopback_socket() {
    let listener = tokio::net::TcpListener::bind(listen_addr(Some("http://127.0.0.1:0"), 0))
        .await
        .unwrap();
    let local = listener.local_addr().unwrap();
    assert!(local.ip().is_loopback(), "bound {local}");
    assert!(!local.ip().is_unspecified());
}

/// A person's Wenlan in the personal cloud takes the entrance's pass for
/// its own account and nothing else: no member key, no other account's
/// pass, no pass signed with another key or out of date.
#[tokio::test]
async fn a_cloud_wenlan_opens_only_to_its_own_accounts_pass() {
    use crate::cloud_locator::AccountId;
    use crate::cloud_pass::{PassKey, PASS_HEADER, PASS_TTL};
    let mut f = fixture();
    let (_, owner_key) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let entrance = PassKey::random().unwrap();
    let (alice, bob) = (AccountId::new(), AccountId::new());
    f.state.cloud = Some(Arc::new(CloudTenant {
        account: alice.clone(),
        key: entrance.for_account(&alice),
    }));
    let me = |headers: Vec<(&'static str, String)>| {
        let state = f.state.clone();
        async move {
            let mut req = Request::builder().method(Method::GET).uri("/team/v1/me");
            for (name, value) in headers {
                req = req.header(name, value);
            }
            let response = team_router(state)
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            (status, response_text(response).await)
        }
    };

    let (status, body) = me(vec![(
        PASS_HEADER,
        entrance.for_account(&alice).sign(&alice),
    )])
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("\"Owner\""), "{body}");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    for refused in [
        vec![],
        vec![("authorization", format!("Bearer {owner_key}"))],
        vec![(PASS_HEADER, entrance.for_account(&bob).sign(&bob))],
        vec![(PASS_HEADER, entrance.for_account(&bob).sign(&alice))],
        vec![(PASS_HEADER, entrance.sign(&alice))],
        vec![(
            PASS_HEADER,
            entrance.for_account(&alice).sign_until(&alice, now - 1),
        )],
        vec![(
            PASS_HEADER,
            entrance
                .for_account(&alice)
                .sign_until(&alice, now + PASS_TTL.as_secs() * 10),
        )],
    ] {
        let (status, _) = me(refused.clone()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{refused:?}");
    }
}

#[tokio::test]
async fn me_lists_team_only_library_spaces_apart_from_synced_ones() {
    // `wenlan team create-space Roadmap` makes a team-only library Space;
    // `team invite Bo --access Roadmap` opens it to Bo. Bo's computer syncs
    // only hosted Spaces, so it must not be in `spaces`, but it must be
    // listed: before, /me said nothing was open to Bo at all.
    let mut f = fixture();
    // The same hosted-only write grant means different app capabilities
    // depending on which gate this server runs.
    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let legacy: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(legacy["app_read_only"], false);
    f.set_hosted_mode(HostedMode::Migrated);
    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let migrated: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(migrated["app_read_only"], true);
    assert_eq!(migrated["spaces"][0]["access"], "write");
    assert!(migrated.get("library_access").is_none());
    assert!(migrated.get("library_spaces").is_none());
    let (owner, _) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let library = wenlan_core::team_library::Library::new(f.state.team_path.clone(), false);
    let roadmap = library.create_group(&owner.id, "Roadmap", false).unwrap();
    let secret = library.create_group(&owner.id, "Secret", true).unwrap();
    let grant = |space: &str| TeamSpaceAccess {
        space: space.into(),
        access: TeamAccess::Write,
        id: None,
    };
    let (bo_member, bo) =
        team::invite_with_key(&f.state.team_path, "Bo", &[grant("Roadmap")]).unwrap();

    let (status, body) = call(&f.state, Method::GET, "/team/v1/me", Some(&bo), vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let wire: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        wire["has_write_grant"], true,
        "unlinked Bo retains the write grant"
    );
    let me: wenlan_types::team::TeamMe = serde_json::from_slice(&body).unwrap();
    assert!(me.spaces.is_empty(), "{me:?}");
    // Bo joined with the link only: the grant says Write, but writing
    // needs Google or GitHub sign-in, so Bo is told Read.
    assert_eq!(
        me.library_spaces,
        vec![TeamSpaceAccess {
            space: "Roadmap".into(),
            access: TeamAccess::Read,
            id: Some(roadmap.id.clone()),
        }]
    );
    // "Connect your AI tool" on the invite page is built from this same
    // answer. It must read both lists: reading `spaces` alone told Bo, a
    // valid new member, "This link no longer works".
    let page = response_text(join_page_response(&f.state, None).await).await;
    assert!(
        page.contains("me.library_spaces") && page.contains("me.library_access"),
        "the invite page ignores team library Spaces"
    );
    assert_eq!(me.library_access, None, "Bo was invited to one Space");
    // The default invite names no Space: that member may use the whole
    // library, and the page must be told so, or it has nothing to connect
    // while the library lists no Space for them.
    let (_, cy) = team::invite_with_key(&f.state.team_path, "Cy", &[]).unwrap();
    let (status, cy_body) = call(&f.state, Method::GET, "/team/v1/me", Some(&cy), vec![]).await;
    assert_eq!(status, StatusCode::OK);
    let cy_me: wenlan_types::team::TeamMe = serde_json::from_slice(&cy_body).unwrap();
    assert!(cy_me.library_access.is_some(), "{cy_me:?}");
    let me_now = || async {
        let (status, body) = call(&f.state, Method::GET, "/team/v1/me", Some(&bo), vec![]).await;
        assert_eq!(status, StatusCode::OK);
        serde_json::from_slice::<wenlan_types::team::TeamMe>(&body).unwrap()
    };
    // Once Bo links an account, the Write grant is theirs to use.
    team::link_identity(
        &f.state.team_path,
        &bo_member.id,
        team::Identity {
            issuer: "https://accounts.google.com".into(),
            subject: "bo-1".into(),
            email: None,
            linked_at: "2026-11-25T00:00:00Z".into(),
        },
    )
    .unwrap();
    assert_eq!(me_now().await.library_spaces[0].access, TeamAccess::Write);

    // The library agrees with what /me says Bo can use (the HTTP library
    // route also migrates hosted Spaces, which needs the host database).
    let info = library.reader(&bo_member.id, None).unwrap().info();
    let names: Vec<_> = info
        .spaces
        .iter()
        .map(|group| group.name.as_str())
        .collect();
    assert_eq!(names, ["Roadmap"]);
    assert!(!String::from_utf8_lossy(&body).contains(&secret.id));

    // A member of the whole team reads every unrestricted library Space,
    // never a restricted one they were not added to; synced hosted Spaces
    // stay where they were.
    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let me: wenlan_types::team::TeamMe = serde_json::from_slice(&body).unwrap();
    assert!(
        me.library_spaces
            .iter()
            .all(|space| space.space != "Secret"),
        "{me:?}"
    );
    assert!(me.spaces.iter().all(|space| space.id.is_some()), "{me:?}");
}

/// The owner manages the team's people from their own computer
/// (`/team/v1/admin/members…`), after their own Wenlan checked it is them.
/// The server does those calls on its own file: this Wenlan's
/// `/api/team/members…` answer only the person at this computer, which the
/// owner's call is not. Only the owner reaches them: an admin cannot make
/// anyone an admin, or manage anyone.
#[tokio::test]
async fn the_owner_manages_people_and_admins_on_the_server_itself() {
    let f = fixture();
    let (_, owner_key) = team::owner_key(&f.state.team_path, "Owner").unwrap();
    let amy = &f.writer.0.id;
    let admin_uri = format!("/team/v1/admin/members/{amy}/admin");
    let on = br#"{"admin":true}"#.to_vec();

    // Nobody but the owner, an admin included, reaches the call.
    let (status, _) = call(
        &f.state,
        Method::PUT,
        &admin_uri,
        Some(&f.reader.1),
        on.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = call(
        &f.state,
        Method::PUT,
        &admin_uri,
        Some(&owner_key),
        on.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let member: TeamMember = serde_json::from_slice(&body).unwrap();
    assert!(member.admin);
    let (status, _) = call(
        &f.state,
        Method::PUT,
        &admin_uri,
        Some(&f.writer.1),
        on.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an admin manages nobody");
    let bo_admin = format!("/team/v1/admin/members/{}/admin", f.reader.0.id);
    let (status, _) = call(
        &f.state,
        Method::PUT,
        &bo_admin,
        Some(&f.writer.1),
        on.clone(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "an admin makes nobody an admin"
    );
    assert!(
        !team::member_by_id(&f.state.team_path, &f.reader.0.id)
            .unwrap()
            .unwrap()
            .admin
    );
    // Amy's own Wenlan learns it from /me; the server checks it every time.
    let (status, body) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let me: wenlan_types::team::TeamMe = serde_json::from_slice(&body).unwrap();
    assert!(me.admin);
    // The owner is never made an admin; the answer says why.
    let owner_id = team::read_team(&f.state.team_path)
        .unwrap()
        .members
        .into_iter()
        .find(|member| member.role == TeamRole::Owner)
        .unwrap()
        .id;
    let (status, body) = call(
        &f.state,
        Method::PUT,
        &format!("/team/v1/admin/members/{owner_id}/admin"),
        Some(&owner_key),
        on.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        String::from_utf8_lossy(&body),
        "Owner owns the team already."
    );

    // The other member calls are served here too, never passed on (this
    // Wenlan is not running in the test, so a passed call would be 502).
    let (status, body) = call(
        &f.state,
        Method::POST,
        "/team/v1/admin/members",
        Some(&owner_key),
        br#"{"name":"Dee","url":"http://100.64.1.2:7879"}"#.to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let added: wenlan_types::team::TeamMemberKey = serde_json::from_slice(&body).unwrap();
    assert!(added
        .join_code
        .as_deref()
        .is_some_and(|code| code.starts_with("http://100.64.1.2:7879")));
    let dee = added.member.id.clone();
    let (status, body) = call(
        &f.state,
        Method::PUT,
        &format!("/team/v1/admin/members/{dee}"),
        Some(&owner_key),
        br#"{"name":"Dee Lee"}"#.to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<TeamMember>(&body).unwrap().name,
        "Dee Lee"
    );
    // A link that cannot be made leaves the old key working.
    let (status, _) = call(
        &f.state,
        Method::POST,
        &format!("/team/v1/admin/members/{dee}/key?url=not-a-url"),
        Some(&owner_key),
        vec![],
    )
    .await;
    assert!(status.is_client_error(), "{status}");
    assert!(team::authenticate(&f.state.team_path, &added.key)
        .unwrap()
        .is_some());
    // A stolen account's credentials end whatever the address: the key comes
    // without a link.
    let (_, tool) = team::issue_tool_key(&f.state.team_path, &dee, "Cursor").unwrap();
    let (status, body) = call(
        &f.state,
        Method::POST,
        &format!("/team/v1/admin/members/{dee}/compromised?url=not-a-url"),
        Some(&owner_key),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let reset: wenlan_types::team::TeamMemberKey = serde_json::from_slice(&body).unwrap();
    assert!(reset.join_code.is_none());
    assert!(team::authenticate(&f.state.team_path, &added.key)
        .unwrap()
        .is_none());
    assert!(team::authenticate(&f.state.team_path, &tool)
        .unwrap()
        .is_none());
    let added = reset;
    let (status, body) = call(
        &f.state,
        Method::POST,
        &format!("/team/v1/admin/members/{dee}/key?url=http%3A%2F%2F100.64.1.2%3A7879"),
        Some(&owner_key),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let renewed: wenlan_types::team::TeamMemberKey = serde_json::from_slice(&body).unwrap();
    assert!(team::authenticate(&f.state.team_path, &added.key)
        .unwrap()
        .is_none());
    assert!(team::authenticate(&f.state.team_path, &renewed.key)
        .unwrap()
        .is_some());
    let (status, _) = call(
        &f.state,
        Method::DELETE,
        &format!("/team/v1/admin/members/{dee}"),
        Some(&owner_key),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(team::authenticate(&f.state.team_path, &renewed.key)
        .unwrap()
        .is_none());
    // An admin removed is an admin no more.
    let (status, _) = call(
        &f.state,
        Method::DELETE,
        &format!("/team/v1/admin/members/{amy}"),
        Some(&owner_key),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &f.state,
        Method::GET,
        "/team/v1/me",
        Some(&f.writer.1),
        vec![],
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// A deleted Space ends its share, whichever kind, and a hosted Space never
/// takes a name whose access other people already have.
#[tokio::test]
async fn a_deleted_or_renamed_space_never_reaches_another_spaces_people() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::a_deleted_or_renamed_space_never_reaches_another_spaces_people",
        &[],
        scratch.path(),
    ) {
        return;
    }
    let (f, db) = fixture_in_data_root(HostedMode::Migrated).await;
    let settings = f.state.settings_path.clone();
    assert_eq!(settings, shared_space::settings_path());
    let app = crate::router::build_router(Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState {
            db: Some(db.clone()),
            ..Default::default()
        },
    )));
    let send = |method: &str, uri: &str, body: &str| {
        app.clone().oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
    };
    let as_person = |method: &str, uri: &str, body: &str| {
        app.clone().oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .header(
                    wenlan_types::requests::CALLER_HEADER,
                    wenlan_types::requests::PERSON_CALLER_VALUE,
                )
                .header(
                    wenlan_types::requests::PERSON_KEY_HEADER,
                    crate::person_key::test_key(),
                )
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
    };
    let shared = |name: &str| {
        shared_space::share_settings_at(&settings, &Scope::Space(name.into()))
            .unwrap()
            .is_some()
    };

    // A Space the team uses changes only for the person.
    let before = std::fs::read(&f.state.team_path).unwrap();
    for (method, uri, body) in [
        ("PUT", "/api/spaces/Design", r#"{"new_name":"Plans"}"#),
        ("DELETE", "/api/spaces/Design", ""),
        ("DELETE", "/api/spaces/Design/shared", ""),
        ("DELETE", "/api/spaces/Design%20/shared", ""),
        (
            "POST",
            "/api/spaces/Design/shared/sync",
            r#"{"folder":"/another/folder"}"#,
        ),
    ] {
        let refused = send(method, uri, body).await.unwrap();
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
        assert_eq!(std::fs::read(&f.state.team_path).unwrap(), before);
        assert!(shared("Design"));
        assert!(db.get_space("Design").await.unwrap().is_some());
    }

    // Cy has access to "Other": Design cannot become it, in any letter case.
    let refused = as_person("PUT", "/api/spaces/Design", r#"{"new_name":"other"}"#)
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    assert_eq!(std::fs::read(&f.state.team_path).unwrap(), before);
    assert!(shared("Design"));

    // A Space shared only through a folder.
    let folder = scratch.path().join("shared-notes");
    let notes = Scope::Space("Notes".into());
    let me = SpaceMember {
        id: "me".into(),
        name: "Me".into(),
    };
    shared_space::ensure_space_file(&folder, &notes, "Notes", &me).unwrap();
    db.create_space("Notes", None, false).await.unwrap();
    shared_space::join_at(&settings, &notes, &folder, "Me").unwrap();
    assert!(shared("Notes"));
    let deleted = send("DELETE", "/api/spaces/Notes", "").await.unwrap();
    assert_eq!(deleted.status(), StatusCode::OK);
    assert!(!shared("Notes"), "the folder share outlived its Space");
    assert!(
        folder.join("space.json").exists(),
        "the folder keeps its files"
    );

    // Web access allowed into one Space stops there, though a new Space has
    // its name; a caller that sends no id is a local tool and goes on.
    let web = |id: &str| {
        let mut request = Request::builder()
            .uri("/api/memory/list?space=Trip")
            .header("x-wenlan-space", "Trip");
        if !id.is_empty() {
            request = request.header(crate::space_header::SPACE_ID_HEADER, id);
        }
        app.clone().oneshot(request.body(Body::empty()).unwrap())
    };
    let allowed = db.create_space("Trip", None, false).await.unwrap().id;
    let served = web(&allowed).await.unwrap().status();
    assert_ne!(served, StatusCode::UNPROCESSABLE_ENTITY);
    send("DELETE", "/api/spaces/Trip", "").await.unwrap();
    db.create_space("Trip", None, false).await.unwrap();
    let refused = web(&allowed).await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(web("").await.unwrap().status(), served);

    // A share an earlier version left behind ends when the name is used again.
    shared_space::join_at(&settings, &notes, &folder, "Me").unwrap();
    let created = send("POST", "/api/spaces", r#"{"name":"Notes"}"#)
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::OK);
    assert!(!shared("Notes"), "a new Space took over an old share");

    // So does one whose name another Space is given by a rename.
    db.delete_space("Notes", "keep").await.unwrap();
    shared_space::join_at(&settings, &notes, &folder, "Me").unwrap();
    db.create_space("Diary", None, false).await.unwrap();
    let renamed = send("PUT", "/api/spaces/Diary", r#"{"new_name":"notes"}"#)
        .await
        .unwrap();
    assert_eq!(renamed.status(), StatusCode::OK);
    assert!(!shared("Notes") && !shared("notes"));

    // At start, a share whose Space is gone ends; the others stay.
    let gone = Scope::Space("Gone".into());
    shared_space::join_at(&settings, &gone, &folder, "Me").unwrap();
    let ended = shared_space::end_orphan_shares(&db, &settings)
        .await
        .unwrap();
    assert_eq!(ended, 1);
    assert!(!shared("Gone") && shared("Design"));

    // A hosted Space takes its team access with it, and what was sent to it:
    // a new team Space of the same name is another one, and empty.
    let library = wenlan_core::team_library::Library::new(f.state.team_path.clone(), false);
    let owner = team::ensure_owner(&f.state.team_path, "Host").unwrap();
    let host = crate::team_routes::library::Host::new(&f.state.team_path, false);
    host.migrate(&f.state).await.unwrap();
    let old = library.create_group(&owner.id, "Design", true).unwrap();
    let draft = serde_json::from_value(serde_json::json!({
        "kind": "page", "title": "Reviewed", "body": "ZREVIEWED", "space_id": old.id,
    }))
    .unwrap();
    let review = library.preview(&owner.id, draft).unwrap();
    let sent = library.publish(&owner.id, review).unwrap();
    assert!(library.current(&sent.item_id).unwrap().is_some());

    // The library was replaced: the Space named Design is another one now.
    // The team's is closed to everyone and kept, whatever happens to this one.
    let design = Scope::Space("Design".into());
    let bind = |id: String| {
        shared_space::update_share(&settings, &design, |share| share.local_id = Some(id)).unwrap()
    };
    let reads = || {
        let reader = library.reader(&f.reader.0.id, None).unwrap();
        reader.can_read(Some(&old.id))
    };
    let grants = || team::read_team(&f.state.team_path).unwrap().members;
    let before = grants();
    assert!(reads());
    bind("the-one-before".into());
    shared_space::end_orphan_shares(&db, &settings)
        .await
        .unwrap();
    host.migrate(&f.state).await.unwrap();
    assert!(!reads() && team::hosted_spaces(&settings).unwrap().is_empty());
    assert!(library.create_group(&owner.id, "Design", true).is_err());
    let rename = r#"{"new_name":"Design"}"#;
    let refused = send("PUT", "/api/spaces/Trip", rename).await.unwrap();
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    for (method, uri, body) in [
        ("DELETE", "/api/spaces/Design", ""),
        ("POST", "/api/spaces", r#"{"name":"Design"}"#),
    ] {
        let done = as_person(method, uri, body).await.unwrap();
        assert_eq!(done.status(), StatusCode::OK);
        host.migrate(&f.state).await.unwrap();
        assert!(shared("Design") && !reads(), "{method}");
        assert!(library.current(&sent.item_id).unwrap().is_some());
        assert_eq!(grants(), before);
    }
    // Back again, it opens as it was.
    bind(db.get_space("Design").await.unwrap().unwrap().id);
    shared_space::end_orphan_shares(&db, &settings)
        .await
        .unwrap();
    host.migrate(&f.state).await.unwrap();
    assert!(reads() && library.current(&sent.item_id).unwrap().is_some());

    let deleted = as_person("DELETE", "/api/spaces/Design", "").await.unwrap();
    assert_eq!(deleted.status(), StatusCode::OK);
    assert!(!shared("Design"));
    let team = team::read_team(&f.state.team_path).unwrap();
    assert!(team
        .members
        .iter()
        .all(|m| !m.spaces.contains_key("Design")));
    assert!(library.current(&sent.item_id).unwrap().is_none());
    let new = library.create_group(&owner.id, "Design", true).unwrap();
    assert_ne!(new.id, old.id);
    let reader = library.reader(&owner.id, None).unwrap();
    assert_eq!(reader.page_heads(Some(&new.id)).count(), 0);
}

/// Turning a stopped team on again keeps its address and port, so members
/// reach it and a team kept to this computer is not opened to the network.
#[tokio::test]
async fn a_stopped_team_starts_again_where_it_was() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::a_stopped_team_starts_again_where_it_was",
        &[(TEAM_URL_ENV, ""), ("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    let (_f, db) = fixture_in_data_root(HostedMode::Migrated).await;
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState {
        db: Some(db),
        ..Default::default()
    }));
    let mut person = HeaderMap::new();
    person.insert(
        wenlan_types::requests::CALLER_HEADER,
        wenlan_types::requests::PERSON_CALLER_VALUE.parse().unwrap(),
    );
    let start = |url: Option<&str>, port: Option<u16>| {
        handle_start_team(
            person.clone(),
            State(state.clone()),
            Json(TeamStartRequest {
                name: "Acme".into(),
                person: "Olga".into(),
                url: url.map(str::to_string),
                port,
            }),
        )
    };
    let kept = || {
        let file = team::read_team(&team::team_path()).unwrap();
        (file.listen.unwrap(), file.url.unwrap())
    };
    let here = "http://127.0.0.1:18055";
    let ask = || {
        let mut headers = HeaderMap::new();
        headers.insert(
            wenlan_types::requests::CALLER_HEADER,
            wenlan_types::requests::MCP_CALLER_VALUE.parse().unwrap(),
        );
        let peer = Some(Extension(
            axum::extract::ConnectInfo::<std::net::SocketAddr>("127.0.0.1:50000".parse().unwrap()),
        ));
        ai_tool::question(
            State(state.clone()),
            peer,
            headers,
            Json(wenlan_types::team::TeamChange::Invite {
                person: "Dee".into(),
                spaces: vec![],
            }),
        )
    };
    // With no team here, nobody is told to start one for its address.
    let Json(wenlan_types::team::TeamQuestion::Refused(reason)) = ask().await.unwrap() else {
        panic!("there is no team here");
    };
    assert!(reason.contains("No team runs on this computer"), "{reason}");
    let _ = start(Some(here), Some(18055)).await.unwrap();
    let first = kept();
    assert_eq!(first, ("127.0.0.1:18055".into(), here.into()));
    // A running team without a saved address can use start again with its
    // current name and port. Exercise the same question before and after.
    team::set_url(&team::team_path(), None).unwrap();
    let Json(wenlan_types::team::TeamQuestion::Refused(reason)) = ask().await.unwrap() else {
        panic!("the team has no address");
    };
    assert!(
        reason.contains("wenlan team start")
            && reason.contains("--url")
            && reason.contains("--port 18055")
    );
    // This test runs in a process of its own.
    std::env::set_var(TEAM_URL_ENV, "not an address");
    let Json(wenlan_types::team::TeamQuestion::Refused(reason)) = ask().await.unwrap() else {
        panic!("the setting is no address");
    };
    assert!(reason.contains("Correct the WENLAN_TEAM_URL setting"));
    std::env::set_var(TEAM_URL_ENV, "");
    let _ = start(Some(here), Some(18055)).await.unwrap();
    let Json(wenlan_types::team::TeamQuestion::Ask { lines, .. }) = ask().await.unwrap() else {
        panic!("the saved address should allow the question");
    };
    assert!(lines.contains(&format!("Link for {here}.")));
    assert_eq!(kept(), first);
    let _ = handle_stop_team(person.clone()).await.unwrap();
    let _ = start(None, None).await.unwrap();
    assert_eq!(kept(), first);

    // Another port goes into the links too; an update that stopped the team
    // before its port was kept takes it from the address.
    let _ = start(None, Some(18056)).await.unwrap();
    let moved = (
        "127.0.0.1:18056".to_string(),
        "http://127.0.0.1:18056".to_string(),
    );
    assert_eq!(kept(), moved);
    let mut file = team::read_team(&team::team_path()).unwrap();
    (file.last_port, file.listen) = (None, None);
    std::fs::write(team::team_path(), serde_json::to_vec(&file).unwrap()).unwrap();
    let _ = start(None, None).await.unwrap();
    assert_eq!(kept(), moved);
    // A proxy's address has no port of the team's: it stays as given.
    let proxy = "https://wiki.example.com";
    let _ = start(Some(proxy), Some(18056)).await.unwrap();
    let _ = start(None, Some(18057)).await.unwrap();
    assert_eq!(kept().1, proxy);

    // Control: an address the person gives is used, on the usual port.
    let lan = "http://100.80.1.2:7879";
    let _ = start(Some(lan), None).await.unwrap();
    assert_eq!(kept(), ("0.0.0.0:7879".into(), lan.into()));
}
