use super::*;
use crate::space_header::SpaceHeader;
use crate::state::{LintServerConfig, ServerState};
use crate::truth_guard::TruthView;
use axum::extract::{Query, State};
use std::sync::Arc;
use tokio::sync::RwLock;

#[tokio::test]
async fn folder_http_routes_round_trip_and_reject_scoped_creation() {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;
    let tmp = tempfile::tempdir().unwrap();
    let db = Arc::new(
        wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
            .await
            .unwrap(),
    );
    db.create_space("work", None, false).await.unwrap();
    let root = tmp.path().join("pages");
    std::fs::create_dir(&root).unwrap();
    let state = Arc::new(RwLock::new(ServerState {
        db: Some(db),
        lint_config: LintServerConfig::new(vec![], Some(root.clone())),
        ..Default::default()
    }));
    let response = crate::router::build_router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/knowledge/folders")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"parent_path":"","name":"Writing"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = crate::router::build_router(state.clone())
        .oneshot(
            Request::builder()
                .uri("/api/knowledge/folders")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    let response: wenlan_types::responses::KnowledgeFoldersResponse =
        serde_json::from_slice(&bytes).unwrap();
    assert_eq!(response.folders[0].path, "Writing");
    assert!(!response.truncated);
    let response = crate::router::build_router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/knowledge/folders")
                .header("content-type", "application/json")
                .header("x-wenlan-space", "work")
                .body(Body::from(r#"{"parent_path":"","name":"Forbidden"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // The code is what lets the command line and AI tools show the reason.
    let body = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["code"], "folder_space_limited");
    assert!(!root.join("Forbidden").exists());
}

#[tokio::test]
async fn scoped_folder_listing_returns_only_authorized_live_ancestors() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Arc::new(
        wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
            .await
            .unwrap(),
    );
    db.create_space("work", None, false).await.unwrap();
    db.create_space("private", None, false).await.unwrap();
    let root = tmp.path().join("pages");
    std::fs::create_dir_all(root.join("Visible/Nested")).unwrap();
    std::fs::create_dir_all(root.join("Secret")).unwrap();
    std::fs::create_dir_all(root.join("Empty")).unwrap();
    for (id, space, folder) in [
        (
            "page_00000000-0000-4000-8000-000000000fb1",
            "work",
            "Visible/Nested",
        ),
        (
            "page_00000000-0000-4000-8000-000000000fb2",
            "private",
            "Secret",
        ),
    ] {
        let draft = db
            .create_page_draft_with_id_in_registered_space_and_folder(
                id,
                id,
                "Body",
                Some(space),
                folder,
            )
            .await
            .unwrap();
        let wenlan_core::pages::PageDraftPublishOutcome::Published(page) =
            db.publish_page_draft(id, draft.version).await.unwrap()
        else {
            panic!("publish")
        };
        wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root.clone(), &db)
            .write_page_gated(&db, &page)
            .await
            .unwrap();
    }
    // A live old projection must not reveal its folder after a failed verdict.
    let hidden_id = "page_00000000-0000-4000-8000-000000000fb3";
    std::fs::create_dir(root.join("HiddenTruth")).unwrap();
    let draft = db
        .create_page_draft_with_id_in_registered_space_and_folder(
            hidden_id,
            "Hidden",
            "Body",
            Some("work"),
            "HiddenTruth",
        )
        .await
        .unwrap();
    let wenlan_core::pages::PageDraftPublishOutcome::Published(hidden) = db
        .publish_page_draft(hidden_id, draft.version)
        .await
        .unwrap()
    else {
        panic!("publish")
    };
    wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root.clone(), &db)
        .write_page_gated(&db, &hidden)
        .await
        .unwrap();
    let fixture = libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
        .build()
        .await
        .unwrap();
    let conn = fixture.connect().unwrap();
    conn.execute("INSERT INTO page_truth_state(page_id,page_version,support_status,human_reviewed,updated_at,evaluated_at) VALUES(?1,?2,'provisional',0,1,1)",libsql::params![hidden_id,hidden.version]).await.unwrap();
    conn.execute("INSERT OR REPLACE INTO claim_derivation_markers(page_id,page_version,page_version_digest,extractor_version,inventory_count,created_at) VALUES(?1,?2,?3,?4,1,0)",libsql::params![hidden_id,hidden.version,wenlan_core::provenance::revision_content_digest(&hidden.content),wenlan_core::db::EXTRACTOR_VERSION]).await.unwrap();
    // Exercise enforcement explicitly; the production default promoter is advisory.
    db.set_app_metadata("claim_promoter_enforcement", "1")
        .await
        .unwrap();
    db.set_truth_cutover_generation(1).await.unwrap();
    let state = Arc::new(RwLock::new(ServerState {
        db: Some(db),
        lint_config: LintServerConfig::new(vec![], Some(root)),
        ..Default::default()
    }));
    let crate::member_view::PageResponse::Local(response) = handle_list_knowledge_folders(
        State(state.clone()),
        SpaceHeader(Some("work".into())),
        axum::http::HeaderMap::new(),
        TruthView::automatic(),
        Query(Default::default()),
    )
    .await
    .unwrap() else {
        panic!("local folder response")
    };
    assert_eq!(
        response
            .folders
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        vec!["Visible", "Visible/Nested"]
    );
    assert!(!response.truncated);
    let crate::member_view::PageResponse::Local(global) = handle_list_knowledge_folders(
        State(state.clone()),
        SpaceHeader(None),
        axum::http::HeaderMap::new(),
        TruthView::automatic(),
        Query(Default::default()),
    )
    .await
    .unwrap() else {
        panic!("local folder response")
    };
    assert!(global.folders.iter().any(|f| f.path == "Empty"));
    assert!(global.folders.iter().any(|f| f.path == "Secret"));
    assert!(handle_create_knowledge_folder(
        State(state.clone()),
        SpaceHeader(Some("work".into())),
        axum::http::HeaderMap::new(),
        Json(wenlan_types::requests::CreateKnowledgeFolderRequest {
            parent_path: "".into(),
            name: "Forbidden".into()
        })
    )
    .await
    .is_err());
    let crate::member_view::PageResponse::Local(created) = handle_create_knowledge_folder(
        State(state),
        SpaceHeader(None),
        axum::http::HeaderMap::new(),
        Json(wenlan_types::requests::CreateKnowledgeFolderRequest {
            parent_path: "Visible".into(),
            name: "New".into(),
        }),
    )
    .await
    .unwrap() else {
        panic!("local folder response")
    };
    assert_eq!(created.path, "Visible/New");
}

#[tokio::test]
async fn scoped_folder_listing_uses_authoritative_page_fields_for_live_files() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Arc::new(
        wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
            .await
            .unwrap(),
    );
    db.create_space("work", None, false).await.unwrap();
    let root = tmp.path().join("pages");
    std::fs::create_dir_all(root.join("Ordinary/Nested")).unwrap();
    std::fs::create_dir_all(root.join("Overview/Nested")).unwrap();

    for (id, title, folder) in [
        (
            "page_00000000-0000-4000-8000-000000000fb4",
            "Ordinary active file",
            "Ordinary/Nested",
        ),
        (
            "page_00000000-0000-4000-8000-000000000fb5",
            wenlan_core::synthesis::overview::OVERVIEW_PAGE_TITLE,
            "Overview/Nested",
        ),
    ] {
        let draft = db
            .create_page_draft_with_id_in_registered_space_and_folder(
                id,
                title,
                "Body",
                Some("work"),
                folder,
            )
            .await
            .unwrap();
        let wenlan_core::pages::PageDraftPublishOutcome::Published(page) =
            db.publish_page_draft(id, draft.version).await.unwrap()
        else {
            panic!("publish")
        };
        wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root.clone(), &db)
            .write_page_gated(&db, &page)
            .await
            .unwrap()
            .unwrap();
    }

    let fixture = libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
        .build()
        .await
        .unwrap();
    let conn = fixture.connect().unwrap();
    conn.execute(
        "UPDATE pages SET kind = 'overview' WHERE id = ?1",
        ["page_00000000-0000-4000-8000-000000000fb4"],
    )
    .await
    .unwrap();
    conn.execute(
        "UPDATE pages SET kind = 'concept' WHERE id = ?1",
        ["page_00000000-0000-4000-8000-000000000fb5"],
    )
    .await
    .unwrap();

    let state = Arc::new(RwLock::new(ServerState {
        db: Some(db),
        lint_config: LintServerConfig::new(vec![], Some(root)),
        ..Default::default()
    }));
    let crate::member_view::PageResponse::Local(response) = handle_list_knowledge_folders(
        State(state),
        SpaceHeader(Some("work".into())),
        axum::http::HeaderMap::new(),
        TruthView::automatic(),
        Query(Default::default()),
    )
    .await
    .unwrap() else {
        panic!("local folder response")
    };
    assert_eq!(
        response
            .folders
            .iter()
            .map(|folder| folder.path.as_str())
            .collect::<Vec<_>>(),
        vec!["Ordinary", "Ordinary/Nested"]
    );
}

/// A daemon over an empty pages folder, and a POST that answers status + body.
async fn folder_daemon() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    crate::state::SharedState,
) {
    let tmp = tempfile::tempdir().unwrap();
    let db = Arc::new(
        wenlan_core::db::MemoryDB::new(tmp.path(), Arc::new(wenlan_core::events::NoopEmitter))
            .await
            .unwrap(),
    );
    let root = tmp.path().join("pages");
    std::fs::create_dir(&root).unwrap();
    let state = Arc::new(RwLock::new(ServerState {
        db: Some(db),
        lint_config: LintServerConfig::new(vec![], Some(root.clone())),
        ..Default::default()
    }));
    (tmp, root, state)
}

async fn post(
    state: &crate::state::SharedState,
    uri: &str,
    body: serde_json::Value,
) -> (axum::http::StatusCode, serde_json::Value) {
    post_as(state, uri, body, "").await
}

/// [`post`] with the caller header set: `person`, or empty for an AI tool.
async fn post_as(
    state: &crate::state::SharedState,
    uri: &str,
    body: serde_json::Value,
    caller: &str,
) -> (axum::http::StatusCode, serde_json::Value) {
    use tower::ServiceExt;
    let response = crate::router::build_router(state.clone())
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .header(wenlan_types::requests::CALLER_HEADER, caller)
                .header(
                    wenlan_types::requests::PERSON_KEY_HEADER,
                    crate::person_key::test_key(),
                )
                .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((
                    [127, 0, 0, 1],
                    12345,
                ))))
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    // A stopped page is said in one plain line, not JSON.
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into_owned().into());
    (status, body)
}

#[tokio::test]
async fn renaming_a_folder_takes_its_drafts_along_and_says_why_when_it_cannot() {
    let (_tmp, root, state) = folder_daemon().await;
    for folder in ["Work/Deep", "Taken", "Rules"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
    }
    let db = state.read().await.db.clone().unwrap();
    let draft = "page_00000000-0000-4000-8000-000000000fc1";
    db.create_page_draft_with_id_in_registered_space_and_folder(
        draft,
        "Plan",
        "Body",
        None,
        "Work/Deep",
    )
    .await
    .unwrap();

    for (path, name, status, code) in [
        ("Work", "taken", 409, "folder_name_taken"),
        ("Work", "a/b", 422, "folder_name_invalid"),
        ("Work", "Skills", 409, "folder_name_reserved"),
        ("Rules", "Other", 409, "folder_is_section"),
        ("Gone", "Other", 404, "folder_missing"),
    ] {
        let (got, body) = post(
            &state,
            "/api/knowledge/folders/rename",
            serde_json::json!({ "path": path, "name": name }),
        )
        .await;
        assert_eq!((got.as_u16(), body["code"].as_str()), (status, Some(code)));
        assert!(body["error"].as_str().unwrap().ends_with('.'), "{body}");
    }
    assert!(root.join("Work/Deep").is_dir());

    // The app offers no rename where the answer would be no.
    let Json(crate::member_view::PageResponse::Local(listed)) = Json(
        handle_list_knowledge_folders(
            State(state.clone()),
            SpaceHeader(None),
            Default::default(),
            TruthView::automatic(),
            Query(Default::default()),
        )
        .await
        .unwrap(),
    ) else {
        panic!("owner view")
    };
    let kept: Vec<_> = listed
        .folders
        .iter()
        .filter_map(|folder| Some((folder.path.as_str(), folder.kept_by.as_deref()?)))
        .collect();
    assert_eq!(kept, [("Rules", "section")]);

    let mine = serde_json::json!({ "shown": ["folder:Work"], "inside": { "Work": ["Deep"] } });
    let mine = serde_json::from_value(mine).unwrap();
    wenlan_core::sidebar_order::save(&db, &mine).await.unwrap();
    let (status, body) = post(
        &state,
        "/api/knowledge/folders/rename",
        serde_json::json!({ "path": "Work", "name": " Job " }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["path"], "Job");
    assert!(root.join("Job/Deep").is_dir() && !root.join("Work").exists());
    assert_eq!(
        db.page_initial_folder_path(draft).await.unwrap(),
        "Job/Deep"
    );
    let order = wenlan_core::sidebar_order::load(&db).await.unwrap();
    assert_eq!(order.shown.unwrap(), ["folder:Job"]);
    assert_eq!(order.inside["Job"], ["Deep"]);
}

#[tokio::test]
async fn an_ai_tool_renames_no_folder_that_holds_a_page_the_person_stopped() {
    let (_tmp, root, state) = folder_daemon().await;
    let db = state.read().await.db.clone().unwrap();
    for (n, folder) in ["Page", "Draft", "", "Gone"].into_iter().enumerate() {
        std::fs::create_dir_all(root.join(folder)).unwrap();
        let id = format!("page_00000000-0000-4000-8000-000000000fe{n}");
        db.create_page_draft_with_id_in_registered_space_and_folder(
            &id,
            &id,
            "#not-for-ai-tools\nBody",
            None,
            folder,
        )
        .await
        .unwrap();
        if folder == "Page" {
            let version = db.get_page(&id).await.unwrap().unwrap().version;
            let wenlan_core::pages::PageDraftPublishOutcome::Published(page) =
                db.publish_page_draft(&id, version).await.unwrap()
            else {
                panic!("publish")
            };
            wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root.clone(), &db)
                .write_page_gated(&db, &page)
                .await
                .unwrap();
        }
    }
    std::fs::remove_dir(root.join("Gone")).unwrap();
    let uri = "/api/knowledge/folders/rename";
    let to = |path: &str| serde_json::json!({ "path": path, "name": format!("New {path}") });
    for path in ["Page", "Draft"] {
        let (status, body) = post(&state, uri, to(path)).await;
        assert_eq!(status.as_u16(), 403, "{body}");
        assert_eq!(body, wenlan_types::responses::PAGE_STOPPED);
        assert!(root.join(path).is_dir());
        let (status, body) = post_as(&state, uri, to(path), "person").await;
        assert_eq!(status.as_u16(), 200, "{body}");
    }
    // Nothing would move, so the answer is about the folder.
    for (path, code) in [("", "folder_name_invalid"), ("Gone", "folder_missing")] {
        assert_eq!(post(&state, uri, to(path)).await.1["code"], code);
    }
}

#[tokio::test]
async fn deleting_a_folder_archives_its_pages_only_when_told_and_keeps_other_files() {
    let (_tmp, root, state) = folder_daemon().await;
    let db = state.read().await.db.clone().unwrap();
    std::fs::create_dir_all(root.join("Work/Deep")).unwrap();
    std::fs::create_dir_all(root.join("Empty/Inner")).unwrap();
    std::fs::create_dir_all(root.join("Notes/Rules")).unwrap();
    let id = "page_00000000-0000-4000-8000-000000000fd1";
    let waiting = "page_00000000-0000-4000-8000-000000000fd2";
    let stuck = "page_00000000-0000-4000-8000-000000000fd3";
    for id in [id, waiting, stuck] {
        db.create_page_draft_with_id_in_registered_space_and_folder(
            id,
            id,
            "Body",
            None,
            "Work/Deep",
        )
        .await
        .unwrap();
    }
    for id in [id, stuck] {
        let version = db.get_page(id).await.unwrap().unwrap().version;
        let wenlan_core::pages::PageDraftPublishOutcome::Published(page) =
            db.publish_page_draft(id, version).await.unwrap()
        else {
            panic!("publish")
        };
        wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root.clone(), &db)
            .write_page_gated(&db, &page)
            .await
            .unwrap();
    }
    let delete = |path: &'static str, archive_pages: bool| {
        let state = state.clone();
        async move {
            let body = serde_json::json!({ "path": path, "archive_pages": archive_pages });
            let uri = "/api/knowledge/folders/delete";
            let (status, body) = post_as(&state, uri, body, "person").await;
            (status.as_u16(), body)
        }
    };

    // Nothing in it: it goes at once, inner folders too.
    let (status, body) = delete("Empty", false).await;
    assert_eq!(
        (status, &body["archived_pages"]),
        (200, &0.into()),
        "{body}"
    );
    assert!(!root.join("Empty").exists());

    // A folder Wenlan reads as rules stays, also from one level up.
    let (status, body) = delete("Notes", true).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (409, Some("folder_is_section"))
    );
    assert_eq!(delete("Gone", false).await.0, 404);
    assert_eq!(delete("", true).await.0, 404);

    // A page in it: refused with the count until told.
    let (status, body) = delete("Work", false).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (409, Some("folder_has_pages"))
    );
    assert_eq!(body["pages"], 2);
    // `wenlan pages delete-folder` reads the number from the sentence.
    assert!(body["error"].as_str().unwrap().contains("holds pages (2)"));

    // A file of the person's keeps the folder, and no page is touched.
    std::fs::write(root.join("Work/photo.png"), b"theirs").unwrap();
    let (status, body) = delete("Work", true).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (409, Some("folder_has_files"))
    );
    assert_eq!(db.get_page(id).await.unwrap().unwrap().status, "active");
    std::fs::remove_file(root.join("Work/photo.png")).unwrap();

    // The person's own yes covers the pages they were asked about, no other.
    let uri = "/api/knowledge/folders/delete";
    let ask = serde_json::json!({ "path": "Work", "ask_first": true });
    let (status, body) = post_as(&state, uri, ask, "person").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let mut asked: Vec<String> = serde_json::from_value(body["ask_about"].clone()).unwrap();
    asked.sort();
    let mut held = [id, waiting, stuck].map(str::to_string);
    held.sort();
    assert_eq!((asked.as_slice(), &body["drafts"]), (&held[..], &1.into()));
    let other =
        serde_json::json!({ "path": "Work", "archive_pages": true, "shown_pages": [id, waiting] });
    let (_, body) = post_as(&state, uri, other, "person").await;
    assert_eq!(body["code"], "folder_changed", "{body}");

    // The person wrote them, so an AI tool may not, and nothing has moved.
    let (status, body) = post(
        &state,
        "/api/knowledge/folders/delete",
        serde_json::json!({ "path": "Work", "archive_pages": true }),
    )
    .await;
    assert_eq!(
        (status.as_u16(), body["code"].as_str()),
        (409, Some("folder_has_persons_pages"))
    );
    assert_eq!(db.get_page(id).await.unwrap().unwrap().status, "active");

    // A page whose archive stopped before its file moved does not hold the
    // folder: the next delete finishes it.
    wenlan_core::post_write::archive_page_as(
        &db,
        stuck,
        wenlan_core::post_write::PageRemover::Person,
        &wenlan_core::read_scope::ReadScope::Global,
    )
    .await
    .unwrap();
    let (status, body) = delete("Work", true).await;
    assert_eq!(
        (status, &body["archived_pages"]),
        (200, &2.into()),
        "{body}"
    );
    assert!(!root.join("Work").exists());
    let archived = db.get_page(id).await.unwrap().unwrap();
    // The one this archived, not the one that already was.
    assert_eq!(
        body["archived"],
        serde_json::json!([[id, archived.version]])
    );
    assert_eq!(
        (archived.status.as_str(), archived.content.trim()),
        ("archived", "Body")
    );
    // A draft meant for the folder goes to the top level.
    assert_eq!(db.page_initial_folder_path(waiting).await.unwrap(), "");
}

/// A page still being written is not a file yet, but its folder is not empty:
/// deleting it asks too, says how many, and keeps the page at the top level.
#[tokio::test]
async fn ux_find_4_a_folder_with_a_page_still_being_written_is_not_deleted_unasked() {
    let (_tmp, root, state) = folder_daemon().await;
    let db = state.read().await.db.clone().unwrap();
    std::fs::create_dir_all(root.join("Trips/Deep")).unwrap();
    std::fs::create_dir_all(root.join("Trips 2")).unwrap();
    let draft = "page_00000000-0000-4000-8000-000000000ff1";
    db.create_page_draft_with_id_in_registered_space_and_folder(
        draft,
        "Kyoto",
        "Half a plan",
        None,
        "Trips/Deep",
    )
    .await
    .unwrap();
    let uri = "/api/knowledge/folders/delete";
    let delete = |body: serde_json::Value, caller: &'static str| {
        let state = state.clone();
        async move {
            let (status, body) = post_as(&state, uri, body, caller).await;
            (status.as_u16(), body)
        }
    };

    let (status, body) = delete(serde_json::json!({ "path": "Trips" }), "person").await;
    assert_eq!(
        (
            status,
            body["code"].as_str(),
            &body["pages"],
            &body["drafts"]
        ),
        (409, Some("folder_has_pages"), &0.into(), &1.into()),
        "{body}"
    );
    assert!(body["error"]
        .as_str()
        .unwrap()
        .contains("still being written (1)"));
    assert!(root.join("Trips/Deep").is_dir());

    // An AI tool may not delete it without the person's yes in its box.
    let boxed = wenlan_types::requests::MCP_CALLER_VALUE;
    let told = serde_json::json!({ "path": "Trips", "archive_pages": true });
    let (status, body) = delete(told.clone(), boxed).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (409, Some("folder_has_persons_pages")),
        "{body}"
    );
    let ask = serde_json::json!({ "path": "Trips", "ask_first": true });
    let (status, body) = delete(ask, boxed).await;
    assert_eq!(
        (status, &body["ask_about"], &body["drafts"]),
        (200, &serde_json::json!([draft]), &1.into()),
        "{body}"
    );
    // A yes that was not about this page does not cover it.
    let mut yes = told.clone();
    yes["yes"] = serde_json::json!({ "source": "host_prompt" });
    yes["shown_pages"] = serde_json::json!([]);
    let (status, body) = delete(yes, boxed).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (409, Some("folder_changed")),
        "{body}"
    );
    assert!(root.join("Trips/Deep").is_dir());

    // A folder whose name only starts the same holds nothing.
    let (status, body) = delete(serde_json::json!({ "path": "Trips 2" }), "person").await;
    assert_eq!(status, 200, "{body}");

    let mut yes = told;
    yes["shown_pages"] = serde_json::json!([draft]);
    let (status, body) = delete(yes, "person").await;
    assert_eq!(
        (status, &body["archived_pages"], &body["drafts"]),
        (200, &0.into(), &1.into()),
        "{body}"
    );
    assert!(!root.join("Trips").exists());
    let kept = db.get_page(draft).await.unwrap().unwrap();
    assert_eq!(
        (kept.status.as_str(), kept.content.as_str()),
        ("draft", "Half a plan")
    );
    assert_eq!(db.page_initial_folder_path(draft).await.unwrap(), "");
}

/// The person's yes in their AI tool's box deletes a folder with pages they
/// wrote. Without the box's proof, or with other pages than the box asked
/// about, nothing goes, also when their number is the same.
#[tokio::test]
async fn ux_chat_35_a_yes_in_the_box_deletes_a_folder_with_the_persons_pages() {
    let (_tmp, root, state) = folder_daemon().await;
    let db = state.read().await.db.clone().unwrap();
    std::fs::create_dir_all(root.join("Trips")).unwrap();
    let id = "page_00000000-0000-4000-8000-000000000fe1";
    let other = "page_00000000-0000-4000-8000-000000000fe2";
    db.create_page_draft_with_id_in_registered_space_and_folder(id, id, "Body", None, "Trips")
        .await
        .unwrap();
    let version = db.get_page(id).await.unwrap().unwrap().version;
    let wenlan_core::pages::PageDraftPublishOutcome::Published(page) =
        db.publish_page_draft(id, version).await.unwrap()
    else {
        panic!("publish")
    };
    wenlan_core::export::knowledge::KnowledgeProjectionWrite::new(root.clone(), &db)
        .write_page_gated(&db, &page)
        .await
        .unwrap();
    let boxed = wenlan_types::requests::MCP_CALLER_VALUE;
    let delete = |yes: serde_json::Value, caller: &'static str| {
        let state = state.clone();
        async move {
            let mut body = serde_json::json!({ "path": "Trips", "archive_pages": true });
            if !yes.is_null() {
                body["yes"] = serde_json::json!({"source": "host_prompt"});
                body["shown_pages"] = yes;
            }
            let uri = "/api/knowledge/folders/delete";
            let (status, body) = post_as(&state, uri, body, caller).await;
            (status.as_u16(), body)
        }
    };
    let yes = |pages: &[&str]| serde_json::json!(pages);

    let uri = "/api/knowledge/folders/delete";
    let ask = serde_json::json!({ "path": "Trips", "ask_first": true });
    // Without a question box they are not asked for a yes that can't count.
    let (_, body) = post_as(&state, uri, ask.clone(), "").await;
    assert_eq!(body["code"], "folder_has_persons_pages", "{body}");
    let (status, body) = post_as(&state, uri, ask, boxed).await;
    assert_eq!(
        (status.as_u16(), &body["ask_about"]),
        (200, &serde_json::json!([id])),
        "{body}"
    );

    let (status, body) = delete(serde_json::Value::Null, boxed).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(delete(yes(&[id]), "").await.0, 422);
    // The page they said yes to left as another came, or one more came.
    for shown in [&[other][..], &[id, other], &[]] {
        let (status, body) = delete(yes(shown), boxed).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (409, Some("folder_changed")),
            "{shown:?}"
        );
    }
    assert_eq!(db.get_page(id).await.unwrap().unwrap().status, "active");

    let (status, body) = delete(yes(&[id]), boxed).await;
    assert_eq!(
        (status, &body["archived_pages"]),
        (200, &1.into()),
        "{body}"
    );
    assert!(!root.join("Trips").exists());
    assert_eq!(db.get_page(id).await.unwrap().unwrap().status, "archived");
}
