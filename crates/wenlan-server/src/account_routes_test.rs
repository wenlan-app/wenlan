// SPDX-License-Identifier: Apache-2.0
//! Signing in to GitHub signs in to the account, and being removed from
//! another computer signs out of both.

use super::*;
use crate::github_sign_in_routes::github_sign_in_routes_test::{ask, daemon};
use axum::http::StatusCode;
use axum::routing;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};

const ACCOUNT: (&str, &str) = ("GET", "/api/account");

/// The service: it knows Alex and two computers, until `gone`.
async fn service(gone: Arc<AtomicBool>) -> String {
    let known = json!({
        "sign_ins": [{"provider": "github", "login": "alex"}],
        "library": "github:alex/notes",
        "computers": [
            {"id": "laptop", "name": "MacBook", "here": true, "seen_at": 1},
            {"id": "desktop", "name": "PC", "here": false, "seen_at": 1},
        ],
    });
    let opened = json!({"session": "session-secret", "account": known});
    let app = axum::Router::new()
        .route("/v1/sign-in", routing::post(move || async { Json(opened) }))
        .route(
            "/v1/account",
            routing::get(move || async move {
                if gone.load(Ordering::SeqCst) {
                    Err((
                        StatusCode::UNAUTHORIZED,
                        Json(json!({"error": "signed_out"})),
                    ))
                } else {
                    Ok(Json(known))
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    base
}

async fn as_person(state: &SharedState, what: (&str, &str)) -> (StatusCode, Value) {
    ask(state, what, true, true, None).await
}

#[tokio::test]
async fn ux_sign_10_signing_in_to_github_signs_in_to_wenlan_and_removal_ends_both() {
    let root = tempfile::tempdir().unwrap();
    // Signing out touches the sharing settings of the data folder.
    if !crate::person_key::person_key_test::in_isolated_child(
        "account_routes::account_routes_test::ux_sign_10_signing_in_to_github_signs_in_to_wenlan_and_removal_ends_both",
        &[("WENLAN_NO_AUTOSTART", "1")],
        root.path(),
    ) {
        return;
    }
    let gone = Arc::new(AtomicBool::new(false));
    std::env::set_var("WENLAN_ACCOUNT_URL", service(gone.clone()).await);
    let state = daemon(root.path()).await;
    let account = Account::open(root.path()).unwrap();
    state.write().await.account = Some(account.clone());

    for (method, path) in [
        ACCOUNT,
        ("DELETE", "/api/account"),
        ("DELETE", "/api/account/computers/desktop"),
    ] {
        let (status, _) = ask(&state, (method, path), true, true, Some("claude-code")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{method} {path}");
    }
    let mut last = None;
    look(&state, &account, &mut last, EVERY).await.unwrap();
    assert_eq!(as_person(&state, ACCOUNT).await.1["state"], "signed_out");

    as_person(&state, ("POST", "/api/github/sign-in/start")).await;
    as_person(&state, ("POST", "/api/github/sign-in/check")).await;
    look(&state, &account, &mut last, EVERY).await.unwrap();
    let (_, answer) = as_person(&state, ACCOUNT).await;
    assert_eq!(answer["state"], "signed_in");
    assert_eq!(answer["computers"][1]["name"], "PC");
    assert!(!answer.to_string().contains("session-secret"));
    // This computer is offered the library the other one has.
    let (_, library) = as_person(&state, ("GET", "/api/library/github")).await;
    assert_eq!(library["suggested"], "alex/notes");

    gone.store(true, Ordering::SeqCst);
    look(&state, &account, &mut last, EVERY).await.unwrap();
    assert_eq!(
        as_person(&state, ACCOUNT).await.1["state"],
        "signed_in",
        "not asked yet"
    );
    look(&state, &account, &mut last, Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(
        as_person(&state, ACCOUNT).await.1["state"],
        "removed_elsewhere"
    );
    let (_, github) = as_person(&state, ("GET", "/api/github/sign-in")).await;
    assert_eq!(github["state"], "signed_out");
}
