// SPDX-License-Identifier: Apache-2.0

use super::case_runner::assert_global_executed_keys;
use super::fixture::ScopeFixture;
use axum::body::{to_bytes, Body};
use axum::extract::connect_info::ConnectInfo;
use axum::http::{Method as HttpMethod, Request, Response, StatusCode};
use std::net::SocketAddr;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tower::ServiceExt;
use wenlan_core::sources::zotero::ZoteroClient;
use wenlan_server::sensitive_read_routes::Method;

async fn response_parts(response: Response<Body>) -> (StatusCode, Vec<u8>) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, bytes.to_vec())
}

async fn send_remote_link_person(
    fixture: &ScopeFixture,
    method: HttpMethod,
    uri: &str,
    body: Option<serde_json::Value>,
    header_space: Option<&str>,
) -> Response<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(
            "x-wenlan-caller",
            wenlan_types::requests::PERSON_CALLER_VALUE,
        )
        .header(
            wenlan_types::requests::PERSON_KEY_HEADER,
            super::super::common::person_key(),
        );
    if let Some(space) = header_space {
        builder = builder.header("x-wenlan-space", space);
    }
    let body = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let mut request = builder.body(body).unwrap();
    request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
        "127.0.0.1:50000".parse().unwrap(),
    ));
    fixture.router.clone().oneshot(request).await.unwrap()
}

async fn zotero_collections_ignore_space(fixture: &ScopeFixture) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/api", listener.local_addr().unwrap());
    let client = ZoteroClient::for_test_endpoint(&endpoint).unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let observed = requests.clone();
    let upstream = axum::Router::new().route(
        "/api/users/0/collections",
        axum::routing::get(move || {
            let observed = observed.clone();
            async move {
                observed.fetch_add(1, Ordering::SeqCst);
                (
                    [
                        ("Zotero-Server-ID", "scope-fixture"),
                        ("Total-Results", "1"),
                    ],
                    axum::Json(serde_json::json!([{
                        "key": "TEST1234", "version": 1,
                        "data": {"name": "Global Zotero collection"},
                        "meta": {"numItems": 3}
                    }])),
                )
            }
        }),
    ).route(
        "/api/users/0/collections/TEST1234/items/top",
        axum::routing::get(|| async {
            (
                [("Zotero-Server-ID", "scope-fixture"), ("Total-Results", "1")],
                axum::Json(serde_json::json!([{
                    "key": "ARTICLE1", "version": 1,
                    "data": {"itemType": "journalArticle", "title": "Global selectable paper", "collections": ["TEST1234"]}
                }])),
            )
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let mut responses = Vec::new();
    for space in [None, Some("work"), Some("missing-space")] {
        // Request-local extension: no process environment or production router
        // configuration changes, and no request can reach the user's Zotero.
        let mut request = Request::builder()
            .uri("/api/zotero/collections")
            .extension(client.clone());
        if let Some(space) = space {
            request = request.header("x-wenlan-space", space);
        }
        let response = fixture
            .router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        responses.push(response_parts(response).await);
    }
    let mut item_responses = Vec::new();
    for space in [None, Some("work"), Some("missing-space")] {
        let mut request = Request::builder()
            .uri("/api/zotero/items?collection_key=TEST1234&expected_server_id=scope-fixture")
            .extension(client.clone());
        if let Some(space) = space {
            request = request.header("x-wenlan-space", space);
        }
        item_responses.push(
            response_parts(
                fixture
                    .router
                    .clone()
                    .oneshot(request.body(Body::empty()).unwrap())
                    .await
                    .unwrap(),
            )
            .await,
        );
    }
    server.abort();
    let _ = server.await;
    // Item discovery also verifies this exact collection before reading it.
    assert_eq!(requests.load(Ordering::SeqCst), 6);
    let baseline = &responses[0];
    assert_eq!(baseline.0, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&baseline.1).unwrap(),
        serde_json::json!({
            "server_id": "scope-fixture",
            "collections": [{"key": "TEST1234", "name": "Global Zotero collection", "item_count": 3}]
        })
    );
    for selected in &responses[1..] {
        assert_eq!(
            selected, baseline,
            "Global Zotero collection route honored Space"
        );
    }
    let item_baseline = &item_responses[0];
    assert_eq!(item_baseline.0, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&item_baseline.1).unwrap(),
        serde_json::json!({"server_id":"scope-fixture", "collection_key":"TEST1234", "complete":true,
            "items":[{"key":"ARTICLE1", "title":"Global selectable paper", "item_type":"journalArticle"}]})
    );
    for selected in &item_responses[1..] {
        assert_eq!(
            selected, item_baseline,
            "Global Zotero article discovery honored Space"
        );
    }
}

async fn zotero_disconnect_preview_is_global(fixture: &ScopeFixture) {
    let space = fixture.db.get_space("work").await.unwrap().unwrap();
    let identity = wenlan_types::zotero::ZoteroRegistrationIdentity {
        registration_id: "scope-zotero-retained".into(),
        locator: "zotero-local/73636f70652d66697874757265/users/0/collections/TEST1234".into(),
        server_id: "scope-fixture".into(),
        space_id: space.id,
    };
    fixture
        .db
        .bind_zotero_registration(&identity)
        .await
        .unwrap();
    fixture.db.begin_zotero_disconnect(&identity).await.unwrap();
    let uri = "/api/zotero/sources/scope-zotero-retained/disconnect-preview";
    let baseline = response_parts(fixture.send(HttpMethod::GET, uri, None, None).await).await;
    assert_eq!(baseline.0, StatusCode::OK);
    let preview: wenlan_types::zotero::ZoteroDisconnectPreview =
        serde_json::from_slice(&baseline.1).unwrap();
    assert_eq!(preview.identity, identity);
    assert_eq!(preview.space_name, "work");
    assert!(preview.pending_disconnect);
    assert!(preview.impact_scope_known);
    assert!(preview.canonical_item_ids.is_empty());
    assert!(preview.affected_page_ids.is_empty());
    let json: serde_json::Value = serde_json::from_slice(&baseline.1).unwrap();
    assert!(
        json.get("content").is_none(),
        "global preview must not return Page prose"
    );
    for selected in ["work", "personal", "missing-space"] {
        assert_eq!(
            response_parts(
                fixture
                    .send(HttpMethod::GET, uri, None, Some(selected))
                    .await
            )
            .await,
            baseline,
            "registration impact metadata must not change under caller Space header"
        );
    }
    let missing = response_parts(
        fixture
            .send(
                HttpMethod::GET,
                "/api/zotero/sources/missing-zotero/disconnect-preview",
                None,
                None,
            )
            .await,
    )
    .await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    assert!(
        !String::from_utf8(missing.1)
            .unwrap()
            .contains("scope-zotero-retained"),
        "missing registration cannot disclose another retained identity"
    );
}

#[tokio::test]
async fn zotero_disconnect_preview_global_scope_metadata() {
    let fixture = ScopeFixture::new().await;
    zotero_disconnect_preview_is_global(&fixture).await;
}

pub async fn global_routes_enforce_scope_contracts() {
    let fixture = ScopeFixture::new().await;
    let probes = [
        ("/api/profile", "/api/profile"),
        ("/api/agents", "/api/agents"),
        ("/api/agents/missing-agent", "/api/agents/{name}"),
        ("/api/memory/stats", "/api/memory/stats"),
        ("/api/spaces", "/api/spaces"),
        ("/api/spaces/default", "/api/spaces/default"),
        ("/api/sidebar/order", "/api/sidebar/order"),
        ("/api/profile/narrative", "/api/profile/narrative"),
        ("/api/knowledge/count", "/api/knowledge/count"),
        ("/api/onboarding/milestones", "/api/onboarding/milestones"),
        ("/api/import/state", "/api/import/state"),
        ("/api/import/batches/active", "/api/import/batches/active"),
        (
            "/api/import/batches/missing-batch/status",
            "/api/import/batches/{batch_id}/status",
        ),
        ("/api/capture-stats", "/api/capture-stats"),
        ("/api/activity", "/api/activity"),
        ("/api/trust/scan", "/api/trust/scan"),
        ("/api/decisions/domains", "/api/decisions/domains"),
        ("/api/snapshots", "/api/snapshots"),
        ("/api/palace/layout", "/api/palace/layout"),
        (
            "/api/skills/spaces/suggestions",
            "/api/skills/spaces/suggestions",
        ),
        ("/api/skills/suggestions", "/api/skills/suggestions"),
        ("/api/skills/delivery", "/api/skills/delivery"),
    ];
    let mut executed = Vec::new();

    for (uri, catalog_path) in probes {
        let baseline = response_parts(fixture.send(HttpMethod::GET, uri, None, None).await).await;
        let selected = response_parts(
            fixture
                .send(HttpMethod::GET, uri, None, Some("missing-space"))
                .await,
        )
        .await;

        assert_eq!(selected, baseline, "Global route honored Space: {uri}");
        executed.push((Method::Get, catalog_path));
    }

    let created = response_parts(
        fixture
            .send(
                HttpMethod::POST,
                "/api/knowledge/folders",
                Some(serde_json::json!({"parent_path": "", "name": "Global-folder"})),
                None,
            )
            .await,
    )
    .await;
    assert_eq!(created.0, StatusCode::OK);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&created.1).unwrap()["path"],
        "Global-folder"
    );
    assert!(fixture._tmp.path().join("pages/Global-folder").is_dir());

    let scoped_create = response_parts(
        fixture
            .send(
                HttpMethod::POST,
                "/api/knowledge/folders",
                Some(serde_json::json!({"parent_path": "", "name": "Forbidden-folder"})),
                Some("work"),
            )
            .await,
    )
    .await;
    assert_eq!(scoped_create.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!fixture._tmp.path().join("pages/Forbidden-folder").exists());

    executed.push((Method::Post, "/api/knowledge/folders"));

    for (space, status) in [
        (Some("work"), StatusCode::UNPROCESSABLE_ENTITY),
        (None, StatusCode::OK),
    ] {
        let renamed = response_parts(
            fixture
                .send(
                    HttpMethod::POST,
                    "/api/knowledge/folders/rename",
                    Some(serde_json::json!({"path": "Global-folder", "name": "Renamed-folder"})),
                    space,
                )
                .await,
        )
        .await;
        assert_eq!(renamed.0, status);
        assert_eq!(
            fixture._tmp.path().join("pages/Renamed-folder").is_dir(),
            space.is_none()
        );
    }
    executed.push((Method::Post, "/api/knowledge/folders/rename"));

    for (space, status) in [
        (Some("work"), StatusCode::UNPROCESSABLE_ENTITY),
        (None, StatusCode::OK),
    ] {
        let deleted = response_parts(
            fixture
                .send(
                    HttpMethod::POST,
                    "/api/knowledge/folders/delete",
                    Some(serde_json::json!({"path": "Renamed-folder"})),
                    space,
                )
                .await,
        )
        .await;
        assert_eq!(deleted.0, status);
        assert_eq!(
            fixture._tmp.path().join("pages/Renamed-folder").is_dir(),
            space.is_some()
        );
    }
    executed.push((Method::Post, "/api/knowledge/folders/delete"));
    for (uri, catalog_path) in [
        (
            "/api/skills/suggestions/missing-suggestion/apply",
            "/api/skills/suggestions/{id}/apply",
        ),
        (
            "/api/skills/suggestions/missing-suggestion/dismiss",
            "/api/skills/suggestions/{id}/dismiss",
        ),
        (
            "/api/skills/suggestions/missing-suggestion/undo",
            "/api/skills/suggestions/{id}/undo",
        ),
    ] {
        let baseline = response_parts(fixture.send(HttpMethod::POST, uri, None, None).await).await;
        let selected = response_parts(
            fixture
                .send(HttpMethod::POST, uri, None, Some("missing-space"))
                .await,
        )
        .await;
        assert_eq!(selected, baseline, "Global route honored Space: {uri}");
        executed.push((Method::Post, catalog_path));
    }
    // The personal rules and skills setup routes act on this computer's AI-tool
    // folders, never on a Space. Without the local person key they refuse
    // before reading anything, and a Space header cannot change that answer.
    for (method, uri) in [
        (Method::Get, "/api/rules/setup/status"),
        (Method::Post, "/api/rules/setup/adopt"),
        (Method::Post, "/api/rules/setup/adopt/preview"),
        (Method::Post, "/api/rules/setup/use-shared-again"),
        (Method::Post, "/api/rules/setup/use-shared-again/preview"),
        (Method::Post, "/api/rules/setup/share"),
        (Method::Post, "/api/rules/setup/share/preview"),
        (Method::Post, "/api/rules/personal/apply"),
        (Method::Post, "/api/rules/setup/restore"),
        (Method::Post, "/api/rules/setup/skill-updates"),
        (Method::Post, "/api/rules/setup/sync"),
        (Method::Get, "/api/rules/setup/shared-edits"),
        (Method::Post, "/api/rules/setup/shared-edits/decide"),
        (Method::Get, "/api/rules/setup/review"),
        (Method::Post, "/api/rules/setup/review"),
        (Method::Post, "/api/rules/setup/review/dismiss-update"),
        (Method::Post, "/api/rules/setup/review/update-plan"),
        (Method::Post, "/api/rules/setup/review/take-update"),
        (Method::Post, "/api/rules/setup/review/undo-update"),
        (Method::Post, "/api/rules/setup/review/preview"),
        (Method::Post, "/api/rules/setup/settings/preview"),
        (Method::Post, "/api/team/library/terminal"),
        (Method::Get, "/api/team/joined/library"),
        (Method::Get, "/api/team/library/draft"),
        (Method::Get, "/api/team/library/reach"),
        (Method::Get, "/api/team/library/spaces"),
        (Method::Get, "/api/team/library/sent"),
        (Method::Get, "/api/team/rules/shared"),
        (Method::Get, "/api/team/rules/received"),
        (Method::Post, "/api/team/rules/share"),
        (Method::Post, "/api/team/rules/unshare"),
        (Method::Post, "/api/team/rules/locks"),
        (Method::Post, "/api/team/rules/unlock"),
        (Method::Get, "/api/team/skills/shared"),
        (Method::Post, "/api/team/skills/share"),
        (Method::Post, "/api/team/skills/unshare"),
        (Method::Post, "/api/team/rules/proposals"),
        (Method::Post, "/api/team/rules/propose"),
        (Method::Post, "/api/rules/setup/settings/apply"),
        (Method::Post, "/api/rules/setup/checkout"),
        (Method::Post, "/api/skills/registry/save"),
        (Method::Post, "/api/skills/registry/share"),
        (Method::Post, "/api/skills/registry/share/undo"),
        (Method::Post, "/api/skills/registry/share/dismiss"),
        (Method::Get, "/api/skills/registry/proposals"),
        (Method::Post, "/api/skills/registry/review"),
        (Method::Post, "/api/skills/registry/remove/preview"),
        (Method::Post, "/api/rules/web/suggest"),
        (Method::Post, "/api/rules/web/withdraw"),
        (Method::Post, "/api/skills/registry/withdraw"),
    ] {
        let http_method = if method == Method::Get {
            HttpMethod::GET
        } else {
            HttpMethod::POST
        };
        let body = match uri {
            "/api/team/library/terminal" => {
                Some(serde_json::json!({"action":"withdraw","item_id":"fixture"}))
            }
            "/api/rules/personal/apply" => Some(serde_json::json!({"plan_id":"fixture"})),
            "/api/skills/registry/share"
            | "/api/skills/registry/share/undo"
            | "/api/skills/registry/share/dismiss" => Some(serde_json::json!({"name":"fixture"})),
            "/api/skills/registry/remove/preview" => Some(serde_json::json!({"name":"fixture"})),
            // No verified app name: refused before any Space or rules read.
            "/api/rules/web/suggest" => {
                Some(serde_json::json!({"kind":"rules","block":"- fixture","base_version":""}))
            }
            // No verified app name, or no AI tool: refused before any read.
            "/api/rules/web/withdraw" | "/api/skills/registry/withdraw" => {
                Some(serde_json::json!({"names":["fixture"]}))
            }
            "/api/team/rules/share" | "/api/team/rules/unshare" => {
                Some(serde_json::json!({"space":"everyone","heading":"fixture"}))
            }
            "/api/team/skills/share" | "/api/team/skills/unshare" => {
                Some(serde_json::json!({"name":"fixture","space":"everyone"}))
            }
            // On a computer on no team: refused as the person's own
            // request is checked, never a 500.
            "/api/team/rules/locks" => Some(serde_json::json!({
                "space":"everyone","heading":"fixture","reason":"safety","head":"fixture","undo":""
            })),
            "/api/team/rules/unlock" => {
                Some(serde_json::json!({"space":"everyone","heading":"fixture","undo":""}))
            }
            "/api/team/rules/propose" => {
                Some(serde_json::json!({"space":"fixture","markdown":"- fixture"}))
            }
            _ => None,
        };
        let baseline = response_parts(
            fixture
                .send(http_method.clone(), uri, body.clone(), None)
                .await,
        )
        .await;
        assert!(
            baseline.0.is_client_error(),
            "personal setup route ran without the person's key: {uri} -> {}",
            baseline.0
        );
        if uri.starts_with("/api/skills/registry/share") {
            assert!(
                String::from_utf8_lossy(&baseline.1).contains("skills_need_the_person"),
                "share route did not enforce the person gate: {uri}"
            );
        }
        let selected = response_parts(
            fixture
                .send(http_method, uri, body, Some("missing-space"))
                .await,
        )
        .await;
        assert_eq!(selected, baseline, "Global route honored Space: {uri}");
        executed.push((method, uri));
    }
    // A member's joined-team page read is person-only too: without the local
    // person key it refuses before contacting any team, whatever Space is sent.
    {
        let uri = "/api/team/joined/missing-team/pages/missing-page";
        let baseline = response_parts(fixture.send(HttpMethod::GET, uri, None, None).await).await;
        assert!(
            baseline.0.is_client_error(),
            "joined team page ran without the person's key: {}",
            baseline.0
        );
        let selected = response_parts(
            fixture
                .send(HttpMethod::GET, uri, None, Some("missing-space"))
                .await,
        )
        .await;
        assert_eq!(selected, baseline, "Global route honored Space: {uri}");
        executed.push((Method::Get, "/api/team/joined/{team_id}/pages/{page_id}"));
    }
    // The team host's Rules decision is person-only: without the local
    // person key it refuses before reading any Rules, whatever Space is sent.
    {
        let uri = "/api/team/rules/proposals/missing-proposal/decision";
        let body = Some(serde_json::json!({"accept": false}));
        let baseline = response_parts(
            fixture
                .send(HttpMethod::POST, uri, body.clone(), None)
                .await,
        )
        .await;
        assert!(
            baseline.0.is_client_error(),
            "team Rules decision ran without the person's key: {}",
            baseline.0
        );
        let selected = response_parts(
            fixture
                .send(HttpMethod::POST, uri, body, Some("missing-space"))
                .await,
        )
        .await;
        assert_eq!(selected, baseline, "Global route honored Space: {uri}");
        executed.push((Method::Post, "/api/team/rules/proposals/{id}/decision"));
    }
    // The team host's decision on a teammate's skill offer is person-only
    // too (UX-SKILL-SHARE-4).
    {
        let uri = "/api/team/skills/offers/missing-offer/decision";
        let body = Some(serde_json::json!({"accept": false}));
        let baseline = response_parts(
            fixture
                .send(HttpMethod::POST, uri, body.clone(), None)
                .await,
        )
        .await;
        assert!(
            baseline.0.is_client_error(),
            "team skill offer decision ran without the person's key: {}",
            baseline.0
        );
        let selected = response_parts(
            fixture
                .send(HttpMethod::POST, uri, body, Some("missing-space"))
                .await,
        )
        .await;
        assert_eq!(selected, baseline, "Global route honored Space: {uri}");
        executed.push((Method::Post, "/api/team/skills/offers/{id}/decision"));
    }
    // A teammate's offer to a team's Rules, and taking one back, go to the
    // team the request names, never to a Space: on a computer on no team
    // they refuse the same whatever Space is sent.
    for (uri, catalog_path, body) in [
        (
            "/api/team/rules/offer",
            "/api/team/rules/offer",
            serde_json::json!({"space":"everyone","markdown":"- fixture"}),
        ),
        (
            "/api/team/rules/offer/missing-offer/withdraw",
            "/api/team/rules/offer/{id}/withdraw",
            serde_json::json!({}),
        ),
        (
            "/api/team/skills/offer",
            "/api/team/skills/offer",
            serde_json::json!({"name":"fixture"}),
        ),
        (
            "/api/team/skills/offer/missing-offer/withdraw",
            "/api/team/skills/offer/{id}/withdraw",
            serde_json::json!({}),
        ),
    ] {
        let baseline = response_parts(
            fixture
                .send(HttpMethod::POST, uri, Some(body.clone()), None)
                .await,
        )
        .await;
        assert!(
            baseline.0.is_client_error(),
            "team Rules offer sent from a computer on no team: {uri} -> {}",
            baseline.0
        );
        let selected = response_parts(
            fixture
                .send(HttpMethod::POST, uri, Some(body), Some("missing-space"))
                .await,
        )
        .await;
        assert_eq!(selected, baseline, "Global route honored Space: {uri}");
        executed.push((Method::Post, catalog_path));
    }
    // Local personal-rule reads and proposals do not pick a Space. Use an
    // empty proposal and missing ids so these probes never change any rules.
    for (method, uri, catalog_path, body) in [
        (Method::Get, "/api/about-you", "/api/about-you", None),
        (
            Method::Post,
            "/api/about-you/change",
            "/api/about-you/change",
            Some(serde_json::json!({})),
        ),
        (
            Method::Post,
            "/api/about-you/undo",
            "/api/about-you/undo",
            Some(serde_json::json!({"id":"missing"})),
        ),
        (
            Method::Post,
            "/api/rules/personal/show",
            "/api/rules/personal/show",
            Some(serde_json::json!({"layer":{"kind":"shared"}})),
        ),
        (
            Method::Post,
            "/api/rules/personal/propose",
            "/api/rules/personal/propose",
            Some(serde_json::json!({"edits":[]})),
        ),
        (
            Method::Get,
            "/api/rules/personal/merge-pages",
            "/api/rules/personal/merge-pages",
            None,
        ),
        (
            Method::Post,
            "/api/rules/personal/merge-pages",
            "/api/rules/personal/merge-pages",
            Some(serde_json::json!({"plan_id":"missing"})),
        ),
        (
            Method::Get,
            "/api/rules/personal/plan/missing",
            "/api/rules/personal/plan/{id}",
            None,
        ),
        (
            Method::Get,
            "/api/rules/personal/applied",
            "/api/rules/personal/applied",
            None,
        ),
        (
            Method::Post,
            "/api/rules/personal/applied/missing/undo",
            "/api/rules/personal/applied/{id}/undo",
            None,
        ),
        (
            Method::Get,
            "/api/rules/personal/history",
            "/api/rules/personal/history",
            None,
        ),
        (
            Method::Get,
            "/api/rules/personal/overview",
            "/api/rules/personal/overview",
            None,
        ),
        (
            Method::Get,
            "/api/rules/personal/skills",
            "/api/rules/personal/skills",
            None,
        ),
        (
            Method::Post,
            "/api/rules/personal/skills/read",
            "/api/rules/personal/skills/read",
            Some(serde_json::json!({"name":"missing"})),
        ),
        (
            Method::Get,
            "/api/rules/personal/ai-tool/waiting",
            "/api/rules/personal/ai-tool/waiting",
            None,
        ),
        (
            Method::Post,
            "/api/rules/personal/ai-tool/answer",
            "/api/rules/personal/ai-tool/answer",
            Some(serde_json::json!({"plan_id":"missing","fingerprint":"missing"})),
        ),
        (
            Method::Post,
            "/api/rules/personal/ai-tool/undo",
            "/api/rules/personal/ai-tool/undo",
            Some(serde_json::json!({"kind":"skill","code":"missing"})),
        ),
        (
            Method::Post,
            "/api/changes/told",
            "/api/changes/told",
            Some(serde_json::json!({"codes":["missing"]})),
        ),
        (
            Method::Get,
            "/api/skills/registry/ai-tool/waiting",
            "/api/skills/registry/ai-tool/waiting",
            None,
        ),
        (
            Method::Post,
            "/api/skills/registry/ai-tool/answer",
            "/api/skills/registry/ai-tool/answer",
            Some(serde_json::json!({"id":"missing","token":"missing"})),
        ),
        (
            Method::Get,
            "/api/rules/review/ai-tool/waiting",
            "/api/rules/review/ai-tool/waiting",
            None,
        ),
        (
            Method::Post,
            "/api/rules/review/ai-tool/answer",
            "/api/rules/review/ai-tool/answer",
            Some(
                serde_json::json!({"id":"missing","token":"missing","choice":"all_tools","source":"host_prompt"}),
            ),
        ),
        (
            Method::Get,
            "/api/rules/personal/history/missing",
            "/api/rules/personal/history/{id}",
            None,
        ),
        (
            Method::Post,
            "/api/rules/personal/history/missing/propose",
            "/api/rules/personal/history/{id}/propose",
            Some(serde_json::json!({})),
        ),
        (
            Method::Post,
            "/api/rules/personal/history/missing/undo-bring-in",
            "/api/rules/personal/history/{id}/undo-bring-in",
            Some(serde_json::json!({})),
        ),
    ] {
        let http_method = if method == Method::Get {
            HttpMethod::GET
        } else {
            HttpMethod::POST
        };
        let baseline = response_parts(
            fixture
                .send(http_method.clone(), uri, body.clone(), None)
                .await,
        )
        .await;
        let selected = response_parts(
            fixture
                .send(http_method, uri, body, Some("missing-space"))
                .await,
        )
        .await;
        assert_eq!(selected, baseline, "Global route honored Space: {uri}");
        executed.push((method, catalog_path));
    }
    // An authorized tool reaches the team check or the missing question.
    // A Space pin must stop it before either check.
    for (uri, body, expected) in [
        (
            "/api/team/ai-tool/question",
            serde_json::json!({"action":"remove","person":"Amy"}),
            StatusCode::OK,
        ),
        (
            "/api/team/ai-tool/answer",
            serde_json::json!({"id":"missing","version":"missing","source":"host_prompt"}),
            StatusCode::CONFLICT,
        ),
    ] {
        for space in [None, Some("work")] {
            let mut request = Request::builder()
                .method(HttpMethod::POST)
                .uri(uri)
                .header("content-type", "application/json")
                .header(
                    wenlan_types::requests::CALLER_HEADER,
                    wenlan_types::requests::MCP_CALLER_VALUE,
                );
            if let Some(space) = space {
                request = request.header("x-wenlan-space", space);
            }
            let mut request = request.body(Body::from(body.to_string())).unwrap();
            request.extensions_mut().insert(ConnectInfo::<SocketAddr>(
                "127.0.0.1:50000".parse().unwrap(),
            ));
            let (status, bytes) =
                response_parts(fixture.router.clone().oneshot(request).await.unwrap()).await;
            if space.is_some() {
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
                assert!(String::from_utf8_lossy(&bytes).contains("limited to one Space"));
            } else {
                assert_eq!(status, expected);
            }
        }
        executed.push((Method::Post, uri));
    }
    zotero_collections_ignore_space(&fixture).await;
    executed.push((Method::Get, "/api/zotero/collections"));
    executed.push((Method::Get, "/api/zotero/items"));
    zotero_disconnect_preview_is_global(&fixture).await;
    executed.push((Method::Get, "/api/zotero/sources/{id}/disconnect-preview"));

    // These remote-link routes require a person key and loopback peer. A
    // scope probe without both would only compare the same authorization
    // failure and would not prove the global response contract.
    for (method, uri, catalog_path) in [
        (
            HttpMethod::GET,
            "/api/remote-link/status",
            "/api/remote-link/status",
        ),
        (
            HttpMethod::POST,
            "/api/remote-link/notice/take",
            "/api/remote-link/notice/take",
        ),
    ] {
        let baseline = response_parts(
            send_remote_link_person(&fixture, method.clone(), uri, None, None).await,
        )
        .await;
        assert_eq!(
            baseline.0,
            StatusCode::OK,
            "authenticated remote-link route: {uri}"
        );
        match uri {
            "/api/remote-link/status" => assert_eq!(
                serde_json::from_slice::<wenlan_types::remote_link::RemoteLinkStatus>(&baseline.1,)
                    .unwrap(),
                wenlan_types::remote_link::RemoteLinkStatus::Error {
                    error: wenlan_types::remote_link::RemoteLinkError::SupervisorUnavailable,
                }
            ),
            "/api/remote-link/notice/take" => assert_eq!(
                serde_json::from_slice::<Option<wenlan_types::remote_link::RemoteLinkNotice>>(
                    &baseline.1,
                )
                .unwrap(),
                None
            ),
            _ => unreachable!("remote-link global probe is listed above"),
        }
        let selected = response_parts(
            send_remote_link_person(&fixture, method, uri, None, Some("missing-space")).await,
        )
        .await;
        assert_eq!(selected, baseline, "Global route honored Space: {uri}");
        let catalog_method = if uri.ends_with("status") {
            Method::Get
        } else {
            Method::Post
        };
        executed.push((catalog_method, catalog_path));
    }

    // Reading the AI tools' notes: turned off first, so this never looks at
    // the notes of whoever runs the test. A conversation held to one Space
    // gets none of them.
    let undo = "/api/import/ai-memory/undo";
    let off = send_remote_link_person(&fixture, HttpMethod::POST, undo, None, None).await;
    assert_eq!(off.status(), StatusCode::OK);
    for (space, status) in [
        (None, StatusCode::OK),
        (Some("work"), StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let mut request = Request::builder()
            .method(HttpMethod::POST)
            .uri("/api/import/ai-memory/session/next")
            .header("x-agent-name", "claude-code")
            .header("content-type", "application/json");
        if let Some(space) = space {
            request = request.header("x-wenlan-space", space);
        }
        let next = response_parts(
            fixture
                .router
                .clone()
                .oneshot(request.body(Body::from("{}")).unwrap())
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(next.0, status);
        if space.is_none() {
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&next.1).unwrap(),
                serde_json::json!({"state": "off", "unread": 0})
            );
        }
    }
    executed.push((Method::Post, "/api/import/ai-memory/session/next"));
    for (space, status) in [
        (None, StatusCode::OK),
        (Some("work"), StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let mut request = Request::builder()
            .method(HttpMethod::POST)
            .uri("/api/steep/sentences/next")
            .header("x-agent-name", "claude-code")
            .header("content-type", "application/json");
        if let Some(space) = space {
            request = request.header("x-wenlan-space", space);
        }
        let next = fixture
            .router
            .clone()
            .oneshot(request.body(Body::from("{}")).unwrap())
            .await
            .unwrap();
        assert_eq!(next.status(), status);
    }
    executed.push((Method::Post, "/api/steep/sentences/next"));
    assert_global_executed_keys(executed);
}
