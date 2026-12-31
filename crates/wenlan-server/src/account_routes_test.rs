// SPDX-License-Identifier: Apache-2.0
//! Signing in to GitHub signs in to the account, and being removed from
//! another computer signs out of both.

use super::*;
use crate::github_sign_in_routes::github_sign_in_routes_test::{ask, daemon};
use crate::person_key::person_key_test::private_data_dir;
use axum::http::StatusCode;
use axum::routing;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use wenlan_core::{db::MemoryDB, events::NoopEmitter, shared_space::person_name};

const ACCOUNT: (&str, &str) = ("GET", "/api/account");

/// The service: it knows Alex and two computers, until it answers every
/// session with `over`. It counts the sign-ins.
#[derive(Default)]
struct Service {
    over: std::sync::Mutex<Option<&'static str>>,
    sign_ins: AtomicUsize,
    /// Signing in is not answered.
    away: std::sync::Mutex<bool>,
}

impl Service {
    async fn start(self: &Arc<Self>) -> String {
        let known = json!({
            "sign_ins": [{"provider": "github", "login": "alex"}],
            "library": "github:alex/notes",
            "computers": [
                {"id": "laptop", "name": "MacBook", "here": true, "seen_at": 1},
                {"id": "desktop", "name": "PC", "here": false, "seen_at": 1},
            ],
        });
        let opened = json!({"session": "session-secret", "account": known});
        let me = self.clone();
        let sign_in = move || async move {
            if *me.away.lock().unwrap() {
                return Err(StatusCode::SERVICE_UNAVAILABLE);
            }
            me.sign_ins.fetch_add(1, Ordering::SeqCst);
            *me.over.lock().unwrap() = None;
            Ok(Json(opened))
        };
        let me = self.clone();
        let session = move |method: axum::http::Method| async move {
            let mut over = me.over.lock().unwrap();
            if let Some(why) = *over {
                return Err((StatusCode::UNAUTHORIZED, Json(json!({ "error": why }))));
            }
            if method == axum::http::Method::DELETE {
                *over = Some("removed");
            }
            Ok(Json(known))
        };
        let app = axum::Router::new()
            .route("/v1/sign-in", routing::post(sign_in))
            .route("/v1/account", routing::any(session.clone()))
            .route("/v1/library", routing::any(session.clone()))
            .route("/v1/devices/{id}", routing::any(session));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        base
    }

    fn over(&self, why: &'static str) {
        *self.over.lock().unwrap() = Some(why);
    }

    fn sign_ins(&self) -> usize {
        self.sign_ins.load(Ordering::SeqCst)
    }
}

async fn as_person(state: &SharedState, what: (&str, &str)) -> (StatusCode, Value) {
    ask(state, what, true, true, None).await
}

/// How the account and the GitHub sign-in stand.
async fn both(state: &SharedState) -> [Value; 2] {
    let account = as_person(state, ACCOUNT).await.1["state"].clone();
    let github = as_person(state, ("GET", "/api/github/sign-in")).await.1["state"].clone();
    [account, github]
}

async fn sign_in(state: &SharedState, account: &Arc<Account>, last: &mut Option<Instant>) {
    as_person(state, ("POST", "/api/github/sign-in/start")).await;
    as_person(state, ("POST", "/api/github/sign-in/check")).await;
    // At once, however short ago the last look was.
    look(state, account, last, EVERY).await.unwrap();
    assert_eq!(both(state).await, ["signed_in", "signed_in"]);
}

#[tokio::test]
async fn ux_sign_10_signing_in_to_github_signs_in_to_wenlan_and_removal_ends_both() {
    let root = private_data_dir();
    // Signing out touches the sharing settings of the data folder.
    if !crate::person_key::person_key_test::in_isolated_child(
        "account_routes::account_routes_test::ux_sign_10_signing_in_to_github_signs_in_to_wenlan_and_removal_ends_both",
        &[("WENLAN_NO_AUTOSTART", "1")],
        root.path(),
    ) {
        return;
    }
    let service = Arc::new(Service::default());
    std::env::set_var("WENLAN_ACCOUNT_URL", service.start().await);
    let state = daemon(root.path()).await;
    let account = Account::open(root.path()).unwrap();
    state.write().await.account = Some(account.clone());
    let db = MemoryDB::new(&root.path().join("db"), Arc::new(NoopEmitter))
        .await
        .unwrap();
    db.bootstrap_profile().await.unwrap();
    let db = Arc::new(db);
    state.write().await.db = Some(db.clone());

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

    sign_in(&state, &account, &mut last).await;
    let (_, answer) = as_person(&state, ACCOUNT).await;
    assert_eq!(answer["computers"][1]["name"], "PC");
    // Nobody types the name others see: the sign-in gave it.
    assert_eq!(person_name(&db).await.unwrap().as_deref(), Some("alex"));
    let profile = db.get_profile().await.unwrap().unwrap();
    db.update_profile(&profile.id, None, Some("Alex P"), None, None, None)
        .await
        .unwrap();
    assert!(!answer.to_string().contains("session-secret"));
    // This computer is offered the library the other one has.
    let (_, library) = as_person(&state, ("GET", "/api/library/github")).await;
    assert_eq!(library["suggested"], "alex/notes");

    // Whatever the service says, only the person opens another session.
    service.over("signed_out");
    let now = Duration::ZERO;
    assert!(look(&state, &account, &mut last, now).await.is_err());
    for _ in 0..3 {
        look(&state, &account, &mut last, now).await.unwrap();
    }
    assert_eq!(both(&state).await, ["sign_in_again", "signed_in"]);
    assert_eq!(service.sign_ins(), 1);
    // Looking at a sign-in that is there already is not signing in.
    as_person(&state, ("POST", "/api/github/sign-in/check")).await;
    look(&state, &account, &mut last, now).await.unwrap();
    assert_eq!(service.sign_ins(), 1);
    let sign_in_again = ("POST", "/api/account");
    let (status, _) = ask(&state, sign_in_again, true, true, Some("claude-code")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(service.sign_ins(), 1);
    // The service is away: they are told, and can press again.
    *service.away.lock().unwrap() = true;
    let (status, _) = as_person(&state, sign_in_again).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(both(&state).await, ["sign_in_again", "signed_in"]);
    *service.away.lock().unwrap() = false;
    let (_, answer) = as_person(&state, sign_in_again).await;
    assert_eq!(answer["computers"][1]["name"], "PC");
    assert_eq!(service.sign_ins(), 2);

    // Removed: whichever call hears it first, both end and stay so.
    for heard_by in ["a look", "removing", "the library", "a restart"] {
        service.over("removed");
        match heard_by {
            "a look" => {
                let answer = look(&state, &account, &mut last, now).await;
                assert!(answer.is_err());
            }
            "removing" => {
                let remove = ("DELETE", "/api/account/computers/desktop");
                let (status, _) = as_person(&state, remove).await;
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            }
            "the library" => library_is(&state, "alex/notes").await,
            _ => {
                // Stopped after GitHub was signed out and before the rest.
                sign_out_of_github(&state).await.unwrap();
            }
        }
        look(&state, &account, &mut last, now).await.unwrap();
        let account_now = match heard_by {
            "a restart" => "signed_out",
            _ => "removed_elsewhere",
        };
        assert_eq!(
            both(&state).await,
            [account_now, "signed_out"],
            "{heard_by}"
        );
        sign_in(&state, &account, &mut last).await;
    }

    // Signing in again after a removal, with the service away until it was no
    // longer tried by itself: they can still ask for it.
    service.over("removed");
    assert!(look(&state, &account, &mut last, now).await.is_err());
    as_person(&state, ("POST", "/api/github/sign-in/start")).await;
    as_person(&state, ("POST", "/api/github/sign-in/check")).await;
    account.no_longer_anew();
    assert_eq!(both(&state).await, ["sign_in_again", "signed_in"]);
    let (_, answer) = as_person(&state, sign_in_again).await;
    assert_eq!(answer["state"], "signed_in");

    // Signing in again before the removal was heard: the person's word counts.
    service.over("removed");
    sign_in(&state, &account, &mut last).await;

    let before = service.sign_ins();
    let (status, answer) = as_person(&state, ("DELETE", "/api/account")).await;
    assert_eq!(
        (status, &answer["state"]),
        (StatusCode::OK, &json!("signed_out"))
    );
    look(&state, &account, &mut last, now).await.unwrap();
    assert_eq!(both(&state).await, ["signed_out", "signed_out"]);
    assert_eq!(service.sign_ins(), before, "the account is not made again");

    sign_in(&state, &account, &mut last).await;
    let chosen = person_name(&db).await.unwrap();
    assert_eq!(chosen.as_deref(), Some("Alex P"), "their own name stays");
    as_person(&state, ("POST", "/api/github/sign-out")).await;
    assert_eq!(both(&state).await, ["signed_out", "signed_out"]);
    assert!(!root.path().join(wenlan_core::account::FILE_NAME).exists());
}
