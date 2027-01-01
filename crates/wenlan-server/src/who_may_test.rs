// SPDX-License-Identifier: Apache-2.0
use super::*;
use axum::body::Body;
use std::collections::BTreeSet;
use tower::ServiceExt;

#[test]
fn ux_who_17_every_change_says_who_may_make_it() {
    let mut listed = BTreeSet::new();
    for [method, path, who] in rows() {
        assert!(
            matches!(who, "free" | "person" | "handler"),
            "{method} {path}: {who} is not one of free, person, handler"
        );
        assert!(
            listed.insert((method, path)),
            "{method} {path} is there twice"
        );
    }
    let registered = crate::route_registry::changes();
    let missing: Vec<_> = registered.difference(&listed).collect();
    let gone: Vec<_> = listed.difference(&registered).collect();
    assert!(
        missing.is_empty() && gone.is_empty(),
        "Say in route_registry/who_may.txt who may make each new request. Is it free for an AI \
         tool, only the person's, or does the handler ask? New: {missing:?}. No longer there: \
         {gone:?}"
    );
}

/// Each `person` row on the real router: refused before its handler for an AI
/// tool and for a caller that says nothing, let through for the person.
#[tokio::test]
async fn ux_who_17_only_the_person_makes_the_persons_changes() {
    let app = crate::router::build_router(std::sync::Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState::default(),
    )));
    for [method, path, _] in rows().filter(|[_, _, who]| *who == "person") {
        let uri: String = path
            .split('/')
            .map(|part| if part.starts_with('{') { "x" } else { part })
            .collect::<Vec<_>>()
            .join("/");
        for (caller, refused) in [
            ("an AI tool", true),
            ("nobody", true),
            ("the person", false),
        ] {
            let mut request = axum::http::Request::builder()
                .method(method.to_uppercase().as_str())
                .uri(&uri);
            if caller == "an AI tool" {
                request = request.header("x-agent-name", "codex");
            }
            if caller == "the person" {
                request = request
                    .header(
                        wenlan_types::requests::CALLER_HEADER,
                        wenlan_types::requests::PERSON_CALLER_VALUE,
                    )
                    .header(
                        wenlan_types::requests::PERSON_KEY_HEADER,
                        crate::person_key::test_key(),
                    );
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let told = String::from_utf8_lossy(&body).contains("needs_the_person");
            assert_eq!(told, refused, "{caller}: {method} {path}");
        }
    }
}
