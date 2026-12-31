// SPDX-License-Identifier: Apache-2.0
//! The GitHub sign-in answers the person only, and never says a token.

use super::*;
use crate::person_key::person_key_test::private_data_dir;
use axum::body::Body;
use axum::http::{Request as HttpRequest, StatusCode};
use axum::routing;
use serde_json::{json, Value};
use tower::ServiceExt;
use wenlan_core::github_sign_in::GithubUrls;
use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};

const ROUTES: [(&str, &str); 4] = [
    ("GET", "/api/github/sign-in"),
    ("POST", "/api/github/sign-in/start"),
    ("POST", "/api/github/sign-in/check"),
    ("POST", "/api/github/sign-out"),
];

/// A daemon whose GitHub is a local stand-in that says yes to everything.
pub(crate) async fn daemon(root: &std::path::Path) -> SharedState {
    daemon_of(root, "alex").await
}

/// The same, where `login` is who signs in. No repository is open to Wenlan.
pub(crate) async fn daemon_of(root: &std::path::Path, login: &'static str) -> SharedState {
    let github = axum::Router::new()
        .route(
            "/device",
            routing::post(|| async {
                Json(
                    json!({"device_code": "device-secret", "user_code": "WDJB-MJHT",
                    "expires_in": 900, "interval": 0}),
                )
            }),
        )
        .route(
            "/token",
            routing::post(|| async {
                Json(json!({"access_token": "ghu_secret", "expires_in": 28_800,
                    "refresh_token": "ghr_secret", "refresh_token_expires_in": 15_724_800}))
            }),
        )
        .route(
            "/user",
            routing::get(move || async move { Json(json!({ "login": login })) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, github).await });
    let urls = GithubUrls {
        device_code: format!("{base}/device"),
        token: format!("{base}/token"),
        pictures: format!("{base}/pictures/"),
        api: base,
    };
    let mut state = crate::state::ServerState::new();
    state.github_sign_in = Some(GithubSignIn::open(root, urls).unwrap());
    Arc::new(tokio::sync::RwLock::new(state))
}

pub(crate) async fn ask(
    state: &SharedState,
    (method, path): (&str, &str),
    marker: bool,
    key: bool,
    agent: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = HttpRequest::builder().method(method).uri(path);
    if marker {
        request = request.header(CALLER_HEADER, PERSON_CALLER_VALUE);
    }
    if key {
        request = request.header(PERSON_KEY_HEADER, crate::person_key::test_key());
    }
    if let Some(agent) = agent {
        request = request.header("x-agent-name", agent);
    }
    let response = crate::router::build_router(state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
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
async fn ux_sign_2_only_the_person_can_sign_in_or_out() {
    let dir = tempfile::tempdir().unwrap();
    let state = daemon(dir.path()).await;
    let _ = crate::person_key::test_key();
    for route in ROUTES {
        for (marker, key, agent) in [
            (false, false, None),
            (true, false, None),
            (false, false, Some("claude-code")),
            (true, true, Some("claude-code")),
        ] {
            let (status, answer) = ask(&state, route, marker, key, agent).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{route:?}");
            assert_eq!(answer["error"], SIGN_IN_NEEDS_THE_PERSON);
        }
    }
    // None of the refused calls started anything.
    let (_, answer) = ask(&state, ROUTES[0], true, true, None).await;
    assert_eq!(answer, json!({"state": "signed_out"}));
}

#[tokio::test]
async fn a_daemon_open_to_the_network_takes_no_sign_in_but_ends_one() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_sign_in_routes::github_sign_in_routes_test::a_daemon_open_to_the_network_takes_no_sign_in_but_ends_one",
        &[
            ("WENLAN_NO_AUTOSTART", "1"),
            ("WENLAN_BIND_ADDR", "0.0.0.0:17917"),
        ],
        scratch.path(),
    ) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let state = daemon(dir.path()).await;
    for route in &ROUTES[..3] {
        let (status, answer) = ask(&state, *route, true, true, None).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{route:?}");
        assert_eq!(answer["error"], SIGN_IN_NEEDS_THIS_COMPUTER);
    }
    let (status, _) = ask(&state, ROUTES[3], true, true, None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn ux_sign_1_the_person_signs_in_and_out() {
    let dir = private_data_dir();
    let state = daemon(dir.path()).await;
    let mut answers = String::new();
    for (route, expected) in [
        (ROUTES[0], "signed_out"),
        (ROUTES[1], "waiting"),
        (ROUTES[0], "waiting"),
        (ROUTES[2], "signed_in"),
        (ROUTES[0], "signed_in"),
        (ROUTES[3], "signed_out"),
    ] {
        let (status, answer) = ask(&state, route, true, true, None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["state"], expected);
        answers.push_str(&answer.to_string());
    }
    assert!(answers.contains("WDJB-MJHT") && answers.contains("alex"));
    assert!(!answers.contains("secret"), "{answers}");
    assert!(!dir
        .path()
        .join(wenlan_core::github_sign_in::FILE_NAME)
        .exists());
}
