// SPDX-License-Identifier: Apache-2.0

mod common;

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use std::sync::Arc;
use tokio::sync::RwLock;
use tower::ServiceExt;
use wenlan_core::{db::MemoryDB, sources::RawDocument};
use wenlan_server::{router::build_router, state::ServerState};
use wenlan_types::{BriefItemState, BriefReadResponse, BriefReadState, BriefUpdateReceipt};

async fn fixture() -> (
    wenlan_server::router::AppRouter,
    tempfile::TempDir,
    Arc<MemoryDB>,
) {
    let temp = tempfile::tempdir().unwrap();
    let db = Arc::new(common::open_test_db(&temp.path().join("db")).await);
    let state = ServerState {
        db: Some(Arc::clone(&db)),
        ..ServerState::default()
    }
    .with_brief_status_root(temp.path().join("status"));
    (build_router(Arc::new(RwLock::new(state))), temp, db)
}

async fn json_request(
    app: wenlan_server::router::AppRouter,
    method: Method,
    body: serde_json::Value,
    space_header: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri("/api/brief")
        .header("content-type", "application/json");
    if let Some(space) = space_header {
        builder = builder.header("x-wenlan-space", space);
    }
    let response = app
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn handoff_request(
    app: wenlan_server::router::AppRouter,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let response = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/handoff")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn update(space: &str, operation_id: &str, text: &str) -> serde_json::Value {
    serde_json::json!({
        "space": space,
        "caller_id": "brief-route-test",
        "operation_id": operation_id,
        "mutations": [{
            "kind": "add",
            "text": text,
            "state": "active"
        }]
    })
}

#[tokio::test]
async fn unresolved_read_is_typed_and_write_free() {
    let (app, _temp, db) = fixture().await;

    let (status, body) = json_request(app, Method::POST, serde_json::json!({}), None).await;

    assert_eq!(status, StatusCode::OK);
    let response: BriefReadResponse = serde_json::from_value(body).unwrap();
    assert_eq!(response.state, BriefReadState::SpaceNotResolved);
    assert!(db.list_spaces().await.unwrap().is_empty());
    // A new library gets its next step even when the folder is no project.
    let getting_started = response
        .getting_started
        .expect("a new library has a next step");
    assert_eq!(getting_started.pages, 0);
    assert_eq!(
        getting_started.next,
        wenlan_types::GettingStartedStep::AddMaterial
    );
}

#[tokio::test]
async fn registered_space_without_brief_is_typed_and_write_free() {
    let (app, _temp, db) = fixture().await;
    db.create_space("work", None, false).await.unwrap();

    let (status, body) = json_request(
        app,
        Method::POST,
        serde_json::json!({"space": "work"}),
        None,
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let response: BriefReadResponse = serde_json::from_value(body).unwrap();
    assert_eq!(response.state, BriefReadState::BriefNotCreated);
    assert_eq!(response.space.as_deref(), Some("work"));
    assert!(db.get_brief_by_space_name("work").await.unwrap().is_none());
}

#[tokio::test]
async fn no_topic_returns_the_complete_brief_without_related_context() {
    let (app, _temp, db) = fixture().await;
    db.apply_brief_update(
        &serde_json::from_value(update("work", "create-work", "ship release")).unwrap(),
    )
    .await
    .unwrap();

    let (_, body) = json_request(
        app,
        Method::POST,
        serde_json::json!({"space": "work"}),
        None,
    )
    .await;
    let response: BriefReadResponse = serde_json::from_value(body).unwrap();

    assert_eq!(response.state, BriefReadState::Ready);
    assert_eq!(response.brief.unwrap().active[0].text, "ship release");
    assert!(response.related_context.is_none());
}

#[tokio::test]
async fn topic_keeps_the_complete_brief_and_recalls_only_inside_the_same_space() {
    let (app, _temp, db) = fixture().await;
    db.apply_brief_update(
        &serde_json::from_value(update("work", "create-work", "ship release")).unwrap(),
    )
    .await
    .unwrap();
    db.create_space("personal", None, false).await.unwrap();
    for (source_id, content, space) in [
        (
            "work-release",
            "release gate work-only marker",
            Some("work".to_string()),
        ),
        (
            "personal-release",
            "release gate personal-only marker",
            Some("personal".to_string()),
        ),
    ] {
        db.upsert_documents(vec![RawDocument {
            source: "memory".into(),
            source_id: source_id.into(),
            title: source_id.into(),
            content: content.into(),
            last_modified: 1,
            confirmed: Some(true),
            space,
            ..Default::default()
        }])
        .await
        .unwrap();
    }

    let (_, body) = json_request(
        app,
        Method::POST,
        serde_json::json!({"space": "work", "topic": "release gate"}),
        None,
    )
    .await;
    let response: BriefReadResponse = serde_json::from_value(body).unwrap();

    assert_eq!(response.brief.unwrap().active[0].text, "ship release");
    let related = response.related_context.unwrap();
    assert_eq!(related.query, "release gate");
    assert!(related
        .results
        .iter()
        .any(|result| result.content.contains("work-only marker")));
    assert!(!related
        .results
        .iter()
        .any(|result| result.content.contains("personal-only marker")));
}

#[tokio::test]
async fn ux_hand_18_topic_finds_saved_context_and_item_details() {
    let (app, _temp, db) = fixture().await;
    for space in ["work", "other"] {
        db.create_space(space, None, false).await.unwrap();
        db.upsert_documents(vec![RawDocument {
            source: "memory".into(),
            source_id: format!("{space}-export"),
            title: format!("{space} Harbour export"),
            content: format!("Harbour export {space} decision"),
            last_modified: 1,
            confirmed: Some(true),
            space: Some(space.into()),
            ..Default::default()
        }])
        .await
        .unwrap();
    }
    let (_, body) = json_request(
        app.clone(),
        Method::POST,
        serde_json::json!({"space":"work", "topic":"Harbour export"}),
        None,
    )
    .await;
    let response: BriefReadResponse = serde_json::from_value(body).unwrap();
    assert_eq!(response.state, BriefReadState::BriefNotCreated);
    let hits = response.related_context.unwrap().results;
    assert!(hits.iter().any(|hit| hit.source_id == "work-export"));
    assert!(!hits.iter().any(|hit| hit.source_id == "other-export"));
    assert!(db.get_brief_by_space_name("work").await.unwrap().is_none());

    let encoding = "Use UTF-16LE and preserve original column order";
    for (op, line, details) in [
        ("task", "Finish Harbour export", encoding),
        ("short", "港口匯出規則", "UTF-8"),
    ] {
        let mut task = update("work", op, line);
        task["mutations"][0]["details"] = serde_json::json!(details);
        let (status, _) = handoff_request(app.clone(), task).await;
        assert_eq!(status, StatusCode::OK);
    }
    for (topic, item, expected) in [
        ("Harbour export", None, Some(encoding)),
        ("UTF-16LE original column order", None, Some(encoding)),
        ("匯出", None, Some("UTF-8")),
        ("UTF-8", None, Some("UTF-8")),
        ("UTF", None, None), // ambiguous
        ("Harbour exports", None, None),
        ("Harbour export", Some("unknown"), None),
        ("   ", None, None),
        ("!!!", None, None),
    ] {
        let (_, body) = json_request(
            app.clone(),
            Method::POST,
            serde_json::json!({"space":"work", "topic":topic, "item":item}),
            None,
        )
        .await;
        let response: BriefReadResponse = serde_json::from_value(body).unwrap();
        let brief = response.brief.unwrap();
        let details: Vec<_> = brief
            .active
            .iter()
            .filter_map(|i| i.details.as_deref())
            .collect();
        assert_eq!(
            details,
            expected.as_slice(),
            "topic {topic:?}, item {item:?}"
        );
    }
}

#[tokio::test]
async fn explicit_then_header_then_default_choose_the_brief_space() {
    let (app, _temp, db) = fixture().await;
    for (index, space) in ["default", "header", "explicit"].iter().enumerate() {
        db.apply_brief_update(
            &serde_json::from_value(update(
                space,
                &format!("create-{index}"),
                &format!("{space} item"),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    }
    let default = db.get_space("default").await.unwrap().unwrap();
    db.set_default_space(&default.id).await.unwrap();

    for (body, header, expected) in [
        (serde_json::json!({}), None, "default"),
        (serde_json::json!({}), Some("header"), "header"),
        (
            serde_json::json!({"space": "explicit"}),
            Some("header"),
            "explicit",
        ),
    ] {
        let (_, body) = json_request(app.clone(), Method::POST, body, header).await;
        let response: BriefReadResponse = serde_json::from_value(body).unwrap();
        assert_eq!(response.space.as_deref(), Some(expected));
    }
}

#[tokio::test]
async fn patch_commits_safe_changes_reports_stale_conflicts_and_projects_receipt() {
    let (app, temp, _db) = fixture().await;
    let (_, created) = json_request(
        app.clone(),
        Method::PATCH,
        update("work", "create", "ship release"),
        None,
    )
    .await;
    let created: BriefUpdateReceipt = serde_json::from_value(created).unwrap();
    let item_id = created.applied[0].item_id.clone().unwrap();
    assert_eq!(
        created.projection_path.as_deref(),
        Some(temp.path().join("status").join("work.md").to_str().unwrap())
    );
    assert!(temp.path().join("status").join("work.md").is_file());

    let (_, stale) = json_request(
        app,
        Method::PATCH,
        serde_json::json!({
            "space": "work",
            "caller_id": "brief-route-test",
            "operation_id": "stale-and-safe",
            "mutations": [
                {
                    "kind": "edit",
                    "item_id": item_id,
                    "expected_version": 9,
                    "text": "must not overwrite"
                },
                {
                    "kind": "add",
                    "text": "safe parallel item",
                    "state": BriefItemState::Backlog
                }
            ]
        }),
        None,
    )
    .await;
    let stale: BriefUpdateReceipt = serde_json::from_value(stale).unwrap();

    assert_eq!(stale.conflicts.len(), 1);
    assert_eq!(stale.applied.len(), 1);
    assert!(temp.path().join("status").join("work.md").is_file());
}

#[tokio::test]
async fn ux_hand_1_handoff_route_uses_the_shared_brief_write_contract() {
    let (app, _temp, db) = fixture().await;
    let body = update("work", "handoff-route-op", "one shared handoff line");

    let (first_status, first) = handoff_request(app.clone(), body.clone()).await;
    let (replay_status, replay) = handoff_request(app, body).await;

    assert_eq!(first_status, StatusCode::OK, "{first}");
    assert_eq!(replay_status, StatusCode::OK, "{replay}");
    // A replay returns the stored receipt; only the first write projects.
    let mut first_without_projection = first.clone();
    first_without_projection
        .as_object_mut()
        .unwrap()
        .remove("projection_path");
    assert_eq!(first_without_projection, replay);
    let brief = db.get_brief_by_space_name("work").await.unwrap().unwrap();
    assert_eq!(brief.active.len(), 1);
    assert_eq!(brief.active[0].text, "one shared handoff line");
}

#[tokio::test]
async fn brief_omits_details_by_default_and_returns_only_requested_item_details() {
    let (app, _temp, _db) = fixture().await;
    let mut first = update("work", "details-one", "First line");
    first["mutations"][0]["details"] = serde_json::json!("First private AI detail");
    let mut second = update("work", "details-two", "Second line");
    second["mutations"][0]["details"] = serde_json::json!("Second private AI detail");
    let (_, first_receipt) = handoff_request(app.clone(), first).await;
    let (_, second_receipt) = handoff_request(app.clone(), second).await;
    let first_id = first_receipt["applied"][0]["item_id"].as_str().unwrap();
    let second_id = second_receipt["applied"][0]["item_id"].as_str().unwrap();

    let (status, default_body) = json_request(
        app.clone(),
        Method::POST,
        serde_json::json!({"space":"work"}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(default_body["brief"]["active"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item.get("details").is_none()));

    let (_, selected) = json_request(
        app,
        Method::POST,
        serde_json::json!({"space":"work", "item": first_id}),
        None,
    )
    .await;
    let items = selected["brief"]["active"].as_array().unwrap();
    let first = items.iter().find(|item| item["id"] == first_id).unwrap();
    let second = items.iter().find(|item| item["id"] == second_id).unwrap();
    assert_eq!(first["details"], "First private AI detail");
    assert!(second.get("details").is_none());
}

async fn get_request(
    app: wenlan_server::router::AppRouter,
    uri: &str,
    space_header: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder().method(Method::GET).uri(uri);
    if let Some(space) = space_header {
        builder = builder.header("x-wenlan-space", space);
    }
    let response = app
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn history_lists_updates_newest_first_and_show_returns_the_old_brief() {
    let (app, _temp, _db) = fixture().await;
    for (op, text) in [("op-1", "first item"), ("op-2", "second item")] {
        let (status, _) =
            json_request(app.clone(), Method::PATCH, update("work", op, text), None).await;
        assert_eq!(status, StatusCode::OK);
    }

    let (status, body) = get_request(app.clone(), "/api/brief/history?space=work", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let response: wenlan_types::BriefHistoryResponse = serde_json::from_value(body).unwrap();
    assert_eq!(response.space.as_deref(), Some("work"));
    let versions: Vec<i64> = response.entries.iter().map(|e| e.version).collect();
    assert_eq!(versions, vec![2, 1]);
    assert_eq!(response.entries[0].caller_id, "brief-route-test");
    assert_eq!(response.entries[0].operation_id, "op-2");
    assert_eq!(response.entries[0].mutation_count, 1);

    let (_, body) = get_request(app.clone(), "/api/brief/history?space=work&limit=1", None).await;
    let limited: wenlan_types::BriefHistoryResponse = serde_json::from_value(body).unwrap();
    assert_eq!(limited.entries.len(), 1);
    assert_eq!(limited.entries[0].version, 2);

    // the header selects the Space just like the Brief read route
    let (_, body) = get_request(app.clone(), "/api/brief/history", Some("work")).await;
    let by_header: wenlan_types::BriefHistoryResponse = serde_json::from_value(body).unwrap();
    assert_eq!(by_header.entries.len(), 2);

    let (status, body) = get_request(app.clone(), "/api/brief/history/1?space=work", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let old: wenlan_types::BriefVersionResponse = serde_json::from_value(body).unwrap();
    assert_eq!(old.entry.version, 1);
    assert_eq!(old.brief.version, 1);
    assert_eq!(old.brief.active.len(), 1);
    assert_eq!(old.brief.active[0].text, "first item");

    let (status, _) = get_request(app, "/api/brief/history/9?space=work", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn history_is_scoped_to_the_resolved_space() {
    let (app, _temp, db) = fixture().await;
    json_request(
        app.clone(),
        Method::PATCH,
        update("work", "work-op", "work only item"),
        None,
    )
    .await;
    db.create_space("personal", None, false).await.unwrap();

    // another Space sees nothing and cannot read the version
    let (status, body) = get_request(app.clone(), "/api/brief/history", Some("personal")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["entries"].as_array().unwrap().len(), 0);
    let (status, body) = get_request(app.clone(), "/api/brief/history/1", Some("personal")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(!body.to_string().contains("work only item"));

    // explicit query Space wins over the header
    let (_, body) = get_request(
        app.clone(),
        "/api/brief/history?space=work",
        Some("personal"),
    )
    .await;
    assert_eq!(body["entries"].as_array().unwrap().len(), 1);

    // an unknown Space is rejected, not silently widened
    let (status, _) = get_request(app.clone(), "/api/brief/history", Some("missing")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = get_request(app, "/api/brief/history/1", Some("missing")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn ux_space_2_plain_route_reads_the_nights_lines_for_the_resolved_space() {
    let (app, _temp, db) = fixture().await;
    let (status, _) = json_request(
        app.clone(),
        Method::PATCH,
        update("work", "op-1", "Merge the share PR"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // nothing written yet: the Space resolves, with no lines
    let (status, body) = get_request(app.clone(), "/api/brief/plain?space=work", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let empty: wenlan_types::BriefPlainView = serde_json::from_value(body).unwrap();
    assert_eq!(empty.space.as_deref(), Some("work"));
    assert!(empty.lines.is_empty());
    assert_eq!(empty.summary, None);

    let space = db.get_space("work").await.unwrap().unwrap();
    let item_id = db
        .get_brief_by_space_name("work")
        .await
        .unwrap()
        .unwrap()
        .active[0]
        .id
        .clone();
    let plain = wenlan_core::brief_plain::BriefPlain {
        brief_version: 1,
        language: "English".into(),
        summary: Some("Sharing is nearly done.".into()),
        lines: [(item_id.clone(), "Merge sharing".to_string())].into(),
        written_at: i64::MAX / 2,
    };
    db.set_app_metadata(
        &wenlan_core::brief_plain::metadata_key(&space.id),
        &serde_json::to_string(&plain).unwrap(),
    )
    .await
    .unwrap();

    // the header selects the Space just like the Brief read route
    let (status, body) = get_request(app.clone(), "/api/brief/plain", Some("work")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let view: wenlan_types::BriefPlainView = serde_json::from_value(body).unwrap();
    assert_eq!(view.brief_version, Some(1));
    assert_eq!(view.summary.as_deref(), Some("Sharing is nearly done."));
    assert_eq!(view.lines[&item_id], "Merge sharing");

    // another Space never sees these lines; an unknown one is rejected
    db.create_space("personal", None, false).await.unwrap();
    let (status, body) = get_request(app.clone(), "/api/brief/plain?space=personal", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let other: wenlan_types::BriefPlainView = serde_json::from_value(body).unwrap();
    assert!(other.lines.is_empty());
    let (status, _) = get_request(app, "/api/brief/plain", Some("missing")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn ux_space_2_plain_lines_outlive_a_version_bump_for_unchanged_items() {
    let (app, _temp, db) = fixture().await;
    for (op, text) in [
        ("op-1", "Ship the share flow"),
        (
            "op-2",
            "PR #1444 (branch claude/import-only, head 16e25880): import flow split",
        ),
    ] {
        let (status, _) =
            json_request(app.clone(), Method::PATCH, update("work", op, text), None).await;
        assert_eq!(status, StatusCode::OK);
    }
    let brief = db.get_brief_by_space_name("work").await.unwrap().unwrap();
    let space = db.get_space("work").await.unwrap().unwrap();
    let id_of = |text: &str| {
        brief
            .active
            .iter()
            .find(|item| item.text == text)
            .unwrap()
            .id
            .clone()
    };
    let kept = id_of("Ship the share flow");
    let edited = id_of("PR #1444 (branch claude/import-only, head 16e25880): import flow split");
    // Written at an older version (as the night's lines are after many
    // hand-offs), later than every item here: nothing has changed since.
    let write = |written_at: i64| {
        let plain = wenlan_core::brief_plain::BriefPlain {
            brief_version: brief.version - 1,
            language: "English".into(),
            summary: Some("Sharing is nearly done.".into()),
            lines: [
                (kept.clone(), "Plain share line".to_string()),
                (edited.clone(), "Plain import line".to_string()),
            ]
            .into(),
            written_at,
        };
        let db = db.clone();
        let key = wenlan_core::brief_plain::metadata_key(&space.id);
        async move {
            db.set_app_metadata(&key, &serde_json::to_string(&plain).unwrap())
                .await
                .unwrap()
        }
    };
    write(i64::MAX / 2).await;
    let (_, body) = get_request(app.clone(), "/api/brief/plain?space=work", None).await;
    let view: wenlan_types::BriefPlainView = serde_json::from_value(body).unwrap();
    assert_eq!(
        view.lines.len(),
        2,
        "unchanged items keep their plain lines"
    );
    assert!(view.fallback.is_empty());

    // Lines written before the items changed fall back to cleaned Brief words.
    write(1).await;
    let (_, body) = get_request(app, "/api/brief/plain?space=work", None).await;
    let view: wenlan_types::BriefPlainView = serde_json::from_value(body).unwrap();
    assert!(view.lines.is_empty());
    assert_eq!(view.fallback[&kept], "Ship the share flow");
    assert_eq!(view.fallback[&edited], "import flow split");
}
