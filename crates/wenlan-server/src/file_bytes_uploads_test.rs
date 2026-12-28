// SPDX-License-Identifier: Apache-2.0
//! Documents a browser drops: kept, said once, and undone, for the person only.

use super::*;
use crate::source_routes::tests::{new_test_db, DataDirGuard};
use axum::http::{Method, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;
use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};

async fn send(
    router: &crate::route_registry::AppRouter,
    method: Method,
    uri: &str,
    body: &'static str,
    person: bool,
) -> (StatusCode, serde_json::Value) {
    let mut request = Request::builder().method(method).uri(uri);
    if person {
        request = request
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, crate::person_key::test_key());
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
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
async fn ux_add_2_a_dropped_file_is_kept_said_once_and_can_be_undone() {
    let _lock = crate::TEST_DATA_DIR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let env = DataDirGuard::new();
    let (db, _db_dir) = new_test_db().await;
    let state = crate::state::ServerState {
        db: Some(db),
        ..Default::default()
    };
    state.maintenance_coordinator.finish_recovery();
    let router = crate::router::build_router(Arc::new(tokio::sync::RwLock::new(state)));
    let dir = uploads::uploads_dir();

    let add = "/api/uploads?name=notes.md";
    let (status, _) = send(&router, Method::POST, add, "# Notes", false).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "not the person");
    assert!(!dir.exists());

    let (status, outcome) = send(&router, Method::POST, add, "# Notes", true).await;
    assert_eq!(status, StatusCode::OK, "{outcome}");
    assert_eq!(outcome["paths"], serde_json::json!(["notes.md"]));
    assert!(dir.join("notes.md").is_file());
    let connected = || {
        wenlan_core::config::load_config()
            .sources
            .iter()
            .filter(|source| source.path == dir)
            .count()
    };
    assert_eq!(connected(), 1);

    let (_, again) = send(&router, Method::POST, add, "# Notes", true).await;
    assert_eq!(again["already"], serde_json::json!(["notes.md"]));
    assert_eq!(connected(), 1, "the uploads folder is connected once");

    let (_, picture) = send(&router, Method::POST, "/api/uploads?name=a.png", "x", true).await;
    assert_eq!(picture["skipped"][0]["reason"], "format");

    // Only an uploaded file can go.
    let outside = env.path().join("mine.md");
    std::fs::write(&outside, "mine").unwrap();
    let uri = "/api/uploads?path=..%2Fmine.md";
    let (status, _) = send(&router, Method::DELETE, uri, "", true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(outside.exists());

    let undo = "/api/uploads?path=notes.md";
    let (status, _) = send(&router, Method::DELETE, undo, "", false).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "not the person");
    let (status, _) = send(&router, Method::DELETE, undo, "", true).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!dir.join("notes.md").exists());
}
