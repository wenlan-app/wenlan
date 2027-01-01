// SPDX-License-Identifier: Apache-2.0
//! UX-ANYWHERE-14 over HTTP: a folder that holds another library takes this
//! one in only after the person's yes, and an AI tool cannot say that yes.
//! One test, because the settings file follows `WENLAN_DATA_DIR`, which is
//! the whole process's.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;
use wenlan_types::shared_space::{SharedFolderResponse, SharedSyncCounts};

async fn post(
    router: &common::AppRouter,
    request: axum::http::request::Builder,
    uri: &str,
    json: serde_json::Value,
) -> (StatusCode, Vec<u8>) {
    let request = request
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(json.to_string()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (status, bytes.to_vec())
}

#[tokio::test]
async fn ux_anywhere_14_only_the_person_brings_two_libraries_together() {
    const SYNC: &str = "/api/library/shared/sync";
    const LOOK: &str = "/api/shared/folder";
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().to_string_lossy().into_owned();
    let sync = serde_json::json!({ "folder": path, "member_name": "Ana" });

    // The first computer: an empty folder asks nothing.
    let first = tempfile::tempdir().unwrap();
    std::env::set_var("WENLAN_DATA_DIR", first.path());
    let (router, _tmp, db) = common::test_app_no_gate().await;
    common::create_page_fixture(&db, "Seating", "Table 1: Ana.", None, &[], "authored").await;
    let (status, _) = post(&router, Request::builder(), SYNC, sync.clone()).await;
    assert_eq!(status, StatusCode::OK);

    // The second one has a page of its own.
    let second = tempfile::tempdir().unwrap();
    std::env::set_var("WENLAN_DATA_DIR", second.path());
    let (router, _tmp, db) = common::test_app_no_gate().await;
    common::create_page_fixture(&db, "Dinner", "Ben cooks.", None, &[], "authored").await;

    let look = serde_json::json!({ "folder": path });
    let (_, body) = post(&router, common::person_request(), LOOK, look.clone()).await;
    let seen: SharedFolderResponse = serde_json::from_slice(&body).unwrap();
    let both = seen
        .shared
        .unwrap()
        .two_libraries
        .expect("the person sees both");
    assert_eq!((both.here.pages, both.there.pages), (1, 1));
    let yes_to = |library: &str| serde_json::json!({ "folder": path, "member_name": "Ana", "bring_together": library });
    let yes = yes_to(&both.library);
    let look_again = look.clone();
    let (_, body) = post(&router, Request::builder(), LOOK, look).await;
    let seen: SharedFolderResponse = serde_json::from_slice(&body).unwrap();
    assert!(seen.shared.unwrap().two_libraries.is_none());

    let (status, body) = post(&router, common::person_request(), SYNC, sync).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(String::from_utf8_lossy(&body).contains("Nothing was sent"));
    let (status, _) = post(&router, common::person_request(), SYNC, yes_to("another")).await;
    assert_eq!(status, StatusCode::CONFLICT, "a yes to another library");
    let (status, _) = post(&router, Request::builder(), SYNC, yes.clone()).await;
    assert!(status.is_client_error(), "an AI tool cannot say yes");
    assert_eq!(db.list_pages("active", 10, 0).await.unwrap().len(), 1);

    // A yes with one page or Space says nothing about the library.
    for other in [
        "/api/spaces/Home/shared/sync",
        "/api/pages/page_1/shared/sync",
    ] {
        let (status, _) = post(&router, common::person_request(), other, yes.clone()).await;
        assert!(status.is_client_error(), "{other}: {status}");
    }
    let (_, body) = post(&router, common::person_request(), LOOK, look_again).await;
    let seen: SharedFolderResponse = serde_json::from_slice(&body).unwrap();
    assert!(seen.shared.unwrap().two_libraries.is_some());

    let (status, body) = post(&router, common::person_request(), SYNC, yes).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let counts: SharedSyncCounts = serde_json::from_slice(&body).unwrap();
    assert_eq!((counts.exported, counts.applied), (1, 1));
    assert_eq!(db.list_pages("active", 10, 0).await.unwrap().len(), 2);
}
