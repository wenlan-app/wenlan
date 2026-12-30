// SPDX-License-Identifier: Apache-2.0
//! HTTP contract for the original files a page's material cards name.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;
use wenlan_types::page_files::{FindPageFileResponse, PageFile, PageFileState, PageFilesResponse};

/// The one test here points `WENLAN_DATA_DIR` at its own scratch folder, so
/// nothing is written to the developer's pages.
struct ScratchData {
    previous: Option<std::ffi::OsString>,
    _tmp: tempfile::TempDir,
}

impl ScratchData {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let pages = tmp.path().join("pages");
        std::fs::create_dir_all(&pages).unwrap();
        std::fs::write(
            tmp.path().join("config.json"),
            json!({ "knowledge_path": pages.to_string_lossy() }).to_string(),
        )
        .unwrap();
        let previous = std::env::var_os("WENLAN_DATA_DIR");
        std::env::set_var("WENLAN_DATA_DIR", tmp.path());
        Self {
            previous,
            _tmp: tmp,
        }
    }
}

impl Drop for ScratchData {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
            None => std::env::remove_var("WENLAN_DATA_DIR"),
        }
    }
}

async fn call(
    router: &common::AppRouter,
    method: Method,
    uri: &str,
    body: Option<Value>,
    space: Option<&str>,
) -> (StatusCode, Vec<u8>) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-agent-name", "page-files-test");
    if let Some(space) = space {
        request = request.header("x-wenlan-space", space);
    }
    let body = match body {
        Some(body) => {
            request = request.header("content-type", "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (status, bytes.to_vec())
}

fn typed<T: serde::de::DeserializeOwned>((status, bytes): (StatusCode, Vec<u8>)) -> T {
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn a_page_tells_when_an_original_changed_or_left_and_serves_only_what_its_cards_name() {
    let _data = ScratchData::new();
    let (router, _tmp, _db) = common::test_app_no_gate().await;
    let originals = tempfile::tempdir().unwrap();
    let root = originals.path().to_owned();
    let clip = root.join("glints.mp4");
    std::fs::write(&clip, b"first take").unwrap();
    let secret = root.join("secret.mp4");
    std::fs::write(&secret, b"not on the page").unwrap();
    let clip_path = clip.to_str().unwrap();

    let created: Value = typed(
        call(
            &router,
            Method::POST,
            "/api/pages",
            Some(json!({
                "title": "Material library",
                "content": format!(
                    "Footage to reuse.\n\n> [!material] Water glints\n> 4 s, 24 fps\n> `{clip_path}`\n\nNot in backticks: {}",
                    secret.display()
                ),
                "creation_kind": "authored",
            })),
            None,
        )
        .await,
    );
    let id = created["id"].as_str().unwrap();
    let files = format!("/api/pages/{id}/files");
    let look = || async {
        typed::<PageFilesResponse>(call(&router, Method::GET, &files, None, None).await).files
    };

    let first = look().await;
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0].card, "Water glints");
    assert_eq!(first[0].state, PageFileState::Ok);

    std::fs::write(&clip, b"second take, regraded").unwrap();
    assert_eq!(look().await[0].state, PageFileState::Changed);
    let settled: PageFile = typed(
        call(
            &router,
            Method::POST,
            &files,
            Some(json!({ "path": clip_path, "action": "fine" })),
            None,
        )
        .await,
    );
    assert_eq!(settled.state, PageFileState::Ok);
    assert_eq!(look().await[0].state, PageFileState::Ok);

    // Another page with a card for the same file.
    let film: Value = typed(
        call(
            &router,
            Method::POST,
            "/api/pages",
            Some(json!({
                "title": "The gorge",
                "content": format!("> [!material] Water\n> Dropped: too dark\n> `{clip_path}`"),
                "creation_kind": "authored",
            })),
            None,
        )
        .await,
    );
    let seen = &look().await[0];
    assert_eq!(seen.also_in.len(), 1, "{seen:?}");
    assert_eq!(seen.also_in[0].page_id, film["id"].as_str().unwrap());
    assert_eq!(
        seen.dropped_elsewhere().unwrap(),
        "dropped on \"The gorge\": too dark"
    );

    // A caller held to one Space hears nothing of a page outside it.
    let (status, _) = call(
        &router,
        Method::POST,
        "/api/spaces",
        Some(json!({ "name": "work" })),
        None,
    )
    .await;
    assert!(status.is_success(), "{status}");
    let created: Value = typed(
        call(
            &router,
            Method::POST,
            "/api/pages",
            Some(json!({
                "title": "Films",
                "content": format!("> [!material] Water\n> `{clip_path}`"),
                "creation_kind": "authored",
                "space": "work",
            })),
            None,
        )
        .await,
    );
    let held = format!("/api/pages/{}/files", created["id"].as_str().unwrap());
    let all: PageFilesResponse = typed(call(&router, Method::GET, &held, None, None).await);
    assert_eq!(all.files[0].also_in.len(), 2, "{all:?}");
    let own: PageFilesResponse = typed(call(&router, Method::GET, &held, None, Some("work")).await);
    assert!(own.files[0].also_in.is_empty(), "{own:?}");
    assert_eq!(own.files[0].dropped, None);

    // The file itself, and nothing the page's cards do not name.
    let show = |path: &str| {
        let query = path.bytes().map(|byte| format!("%{byte:02X}"));
        format!("{files}/show?path={}", query.collect::<String>())
    };
    let shown = call(&router, Method::GET, &show(clip_path), None, None).await;
    assert_eq!(shown, (StatusCode::OK, b"second take, regraded".to_vec()));
    let (status, _) = call(
        &router,
        Method::GET,
        &show(secret.to_str().unwrap()),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&router, Method::GET, &show(clip_path), None, Some("work")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a caller held to one Space");
    let (status, _) = call(
        &router,
        Method::POST,
        &files,
        Some(json!({ "path": secret.to_str().unwrap(), "action": "stop" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // One a sentence names in backticks is served too, to who may read the page.
    let trip: Value = typed(
        call(
            &router,
            Method::POST,
            "/api/pages",
            Some(json!({
                "title": "Trip",
                "content": format!("The boat is in `{}`.", secret.display()),
                "creation_kind": "authored",
            })),
            None,
        )
        .await,
    );
    let shown_there = show(secret.to_str().unwrap()).replace(id, trip["id"].as_str().unwrap());
    let shown = call(&router, Method::GET, &shown_there, None, None).await;
    assert_eq!(shown, (StatusCode::OK, b"not on the page".to_vec()));
    let (status, _) = call(&router, Method::GET, &shown_there, None, Some("work")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a caller held to one Space");

    // A page that is not there.
    let missing = "/api/pages/page_none/files";
    let (status, _) = call(&router, Method::GET, missing, None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Moved: missing, found nearby, and there is no file to call fine.
    std::fs::create_dir(root.join("moved")).unwrap();
    let new_place = root.join("moved").join("glints.mp4");
    std::fs::rename(&clip, &new_place).unwrap();
    assert_eq!(look().await[0].state, PageFileState::Missing);
    let found: FindPageFileResponse = typed(
        call(
            &router,
            Method::POST,
            &format!("{files}/find"),
            Some(json!({ "path": clip_path })),
            None,
        )
        .await,
    );
    assert_eq!(found.found, [new_place.to_str().unwrap()]);
    let (status, _) = call(
        &router,
        Method::POST,
        &files,
        Some(json!({ "path": clip_path, "action": "fine" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let stopped: PageFile = typed(
        call(
            &router,
            Method::POST,
            &files,
            Some(json!({ "path": clip_path, "action": "stop" })),
            None,
        )
        .await,
    );
    assert_eq!(stopped.state, PageFileState::Stopped);
    assert_eq!(look().await[0].state, PageFileState::Stopped);
}
