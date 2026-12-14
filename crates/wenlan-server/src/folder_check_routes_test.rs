// SPDX-License-Identifier: Apache-2.0
//! The folder check answers the person only, and tells a missing path, a
//! file and a folder apart.

use super::*;
use axum::body::Body;
use axum::http::{Request as HttpRequest, StatusCode};
use std::sync::Arc;
use tower::ServiceExt;
use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};

fn state() -> SharedState {
    Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()))
}

async fn ask(path: &str, person: bool, agent: Option<&str>) -> (StatusCode, serde_json::Value) {
    let uri = format!(
        "/api/fs/folder-check?path={}",
        url::form_urlencoded::byte_serialize(path.as_bytes()).collect::<String>()
    );
    let mut request = HttpRequest::builder().method("GET").uri(uri);
    if person {
        request = request
            .header(CALLER_HEADER, PERSON_CALLER_VALUE)
            .header(PERSON_KEY_HEADER, crate::person_key::test_key());
    }
    if let Some(agent) = agent {
        request = request.header("x-agent-name", agent);
    }
    let response = crate::router::build_router(state())
        .oneshot(request.body(Body::empty()).unwrap())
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
async fn folder_check_refuses_anyone_but_the_person() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().to_string_lossy().into_owned();
    // No marker, or the marker without the key: refused.
    let (status, answer) = ask(&path, false, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(answer["error"], CHECK_NEEDS_THE_PERSON);
    // An AI tool, even next to the key.
    let (status, answer) = ask(&path, true, Some("claude-code")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(answer["error"], CHECK_NEEDS_THE_PERSON);
    // The person.
    let (status, answer) = ask(&path, true, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["exists"], true);
    assert_eq!(answer["is_dir"], true);
    assert_eq!(answer["readable"], true);
}

#[tokio::test]
async fn folder_check_tells_missing_file_and_folder_apart() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("note.md");
    std::fs::write(&file, "x").unwrap();

    let (status, missing) = ask(&tmp.path().join("nope").to_string_lossy(), true, None).await;
    assert_eq!(status, StatusCode::OK, "{missing}");
    assert_eq!(
        missing,
        serde_json::json!({ "exists": false, "is_dir": false, "path": null, "readable": false })
    );

    let (status, not_folder) = ask(&file.to_string_lossy(), true, None).await;
    assert_eq!(status, StatusCode::OK, "{not_folder}");
    assert_eq!(not_folder["exists"], true);
    assert_eq!(not_folder["is_dir"], false);
    assert!(not_folder["path"].as_str().unwrap().ends_with("note.md"));

    let (status, relative) = ask("Documents", true, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(relative["error"].as_str().unwrap().contains("full path"));
}

#[tokio::test]
async fn folder_check_expands_a_leading_tilde() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("Drive")).unwrap();
    let Json(answer) = check("~/Drive".into(), Some(home.path().to_path_buf()))
        .await
        .unwrap();
    assert!(answer.exists && answer.is_dir && answer.readable);
    let expected = std::fs::canonicalize(home.path().join("Drive")).unwrap();
    assert!(answer
        .path
        .as_deref()
        .unwrap()
        .ends_with(&*expected.file_name().unwrap().to_string_lossy()));
}

#[test]
fn looks_past_the_cap_are_refused_until_one_ends() {
    static TEST_LOOKS: AtomicUsize = AtomicUsize::new(0);
    let mut running: Vec<Look> = (0..MAX_LOOKS)
        .map(|_| Look::start_on(&TEST_LOOKS).expect("under the cap"))
        .collect();
    assert!(Look::start_on(&TEST_LOOKS).is_none());
    running.pop();
    assert!(Look::start_on(&TEST_LOOKS).is_some());
}
