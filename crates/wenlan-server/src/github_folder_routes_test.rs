// SPDX-License-Identifier: Apache-2.0
//! Connecting a linked folder to GitHub: the person only, and only a folder
//! that already belongs to a repository there.

use super::*;
use axum::body::Body;
use axum::http::{Request as HttpRequest, StatusCode};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;
use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};

const CONNECT: &str = "/api/linked-vaults/github";
const SYNC: &str = "/api/linked-vaults/github/sync";

async fn ask(path: &str, body: Value, agent: Option<&str>) -> (StatusCode, Value) {
    send("POST", path, body, agent).await
}

pub(crate) async fn send(
    method: &str,
    path: &str,
    body: Value,
    agent: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = HttpRequest::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header(CALLER_HEADER, PERSON_CALLER_VALUE)
        .header(PERSON_KEY_HEADER, crate::person_key::test_key());
    if let Some(agent) = agent {
        request = request.header("x-agent-name", agent);
    }
    let state = Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()));
    let response = crate::router::build_router(state)
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn ux_sign_2_only_the_person_connects_a_folder_and_it_says_where_it_stands() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_folder_routes::github_folder_routes_test::ux_sign_2_only_the_person_connects_a_folder_and_it_says_where_it_stands",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("journal");
    let git = |args: &[&str]| {
        assert!(std::process::Command::new("git")
            .arg("-C")
            .arg(&vault)
            .args(args)
            .status()
            .unwrap()
            .success());
    };
    std::fs::create_dir(&vault).unwrap();
    git(&["init", "-q"]);
    wenlan_core::config::update_config(|cfg| {
        cfg.linked_vaults.push(LinkedVault {
            path: vault.clone(),
            folder: "journal".into(),
            ai_edits: None,
            linked_at: None,
            github: None,
        });
        Ok(())
    })
    .unwrap();
    let on = json!({"path": vault, "on": true});

    for (path, body) in [(CONNECT, on.clone()), (SYNC, json!({"path": vault}))] {
        let (status, answer) = ask(path, body, Some("claude-code")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(answer["error"], SYNC_NEEDS_THE_PERSON);
    }
    // It belongs to no repository on GitHub yet.
    let (status, answer) = ask(CONNECT, on.clone(), None).await;
    assert!(status.is_client_error());
    assert!(answer.to_string().contains("folder_is_not_on_github"));
    let (status, _) = ask(SYNC, json!({"path": vault}), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, answer) = send("GET", CONNECT, Value::Null, None).await;
    assert_eq!((status, answer), (StatusCode::OK, json!({"folders": []})));

    git(&["remote", "add", "origin", "git@github.com:alex/journal.git"]);
    let (_, answer) = send("GET", CONNECT, Value::Null, None).await;
    assert_eq!(
        answer["folders"],
        json!([{"path": vault, "repository": "alex/journal"}])
    );
    let (status, answer) = ask(CONNECT, on, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer["vaults"][0]["github"],
        json!({"repository": "alex/journal", "state": "not_yet"})
    );
    // Nobody is signed in here, so it stops and says so.
    let (status, answer) = ask(SYNC, json!({"path": vault}), None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer["vaults"][0]["github"],
        json!({"repository": "alex/journal", "state": "stopped",
            "problem": {"why": "sign_in_again"}})
    );
    // Whoever asked is gone before the turn came: the look still ends.
    LAST.lock().unwrap().clear();
    let turn = TURN.lock().await;
    let asked = ask(SYNC, json!({"path": vault}), None);
    assert!(tokio::time::timeout(Duration::from_secs(1), asked)
        .await
        .is_err());
    drop(turn);
    for _ in 0..100 {
        if LAST.lock().unwrap().contains_key(&vault) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(LAST.lock().unwrap().contains_key(&vault));
    let (_, answer) = ask(CONNECT, json!({"path": vault, "on": false}), None).await;
    assert_eq!(answer["vaults"][0]["github"], Value::Null);
}

#[test]
fn ux_sign_4_git_failing_again_and_again_is_told_and_offline_is_not() {
    let mut last = Last::new("alex/journal".into());
    for _ in 0..20 {
        last.after(Pass::Later("offline".into()), "journal");
    }
    let failed = || Pass::Failed("fatal: bad object".into());
    for _ in 1..TELL_AFTER {
        last.after(failed(), "journal");
        assert_eq!((last.state, &last.problem), (FolderSyncState::Later, &None));
    }
    last.after(failed(), "journal");
    assert_eq!(last.state, FolderSyncState::Stopped);
    assert_eq!(
        last.problem,
        Some(FolderSyncProblem::KeepsFailing {
            said: "fatal: bad object".into()
        })
    );
    let same = Pass::Same {
        sent: 0,
        received: 0,
        kept: vec!["plan (other version, 2026-12-27).md".into()],
    };
    last.after(same, "journal");
    assert_eq!(
        (last.state, &last.problem),
        (FolderSyncState::Synced, &None)
    );
    last.after(failed(), "journal");
    assert_eq!(last.state, FolderSyncState::Later);

    let busy = || Pass::Busy("app.log".into());
    for _ in 1..TELL_BUSY_AFTER {
        last.after(busy(), "journal");
        assert_eq!(last.problem, None);
        assert_eq!(
            last.next, None,
            "a file being written is looked at again soon"
        );
    }
    last.after(busy(), "journal");
    assert_eq!(
        last.problem,
        Some(FolderSyncProblem::KeepsChanging {
            file: "app.log".into()
        })
    );
}

#[test]
fn a_transfer_that_fails_each_time_is_tried_less_and_less_often() {
    let mut last = Last::new("alex/journal".into());
    let mut before = Duration::ZERO;
    for _ in 0..50 {
        let refused = FolderSyncProblem::SendRefused {
            said: "GH001: large files".into(),
        };
        last.after(Pass::Stopped(refused), "journal");
        let wait = last.next.unwrap() - Instant::now();
        assert!(wait <= LONGEST_WAIT && wait + Duration::from_secs(5) >= before);
        before = wait;
    }
    assert!(before > LONGEST_WAIT - Duration::from_secs(5));
    last.after(Pass::Stopped(FolderSyncProblem::NotPrivate), "journal");
    assert_eq!(last.next, None);
}
