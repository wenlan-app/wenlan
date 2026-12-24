// SPDX-License-Identifier: Apache-2.0
mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower::ServiceExt;
use wenlan_core::truth_contract::{CONTRACT_HEADER, INTENT_HEADER};
use wenlan_server::{router::build_router, state::ServerState};
use wenlan_types::responses::{
    ListMemoryRevisionsResponse, ListPageRevisionsResponse, PageWriteResponse, PendingRevision,
    PendingRevisionItem, RevisionTargetKind,
};

#[tokio::test]
async fn recent_changes_default_bytes_and_per_version_envelope() {
    let (router, tmp, db) = common::test_app_no_gate().await;
    let page_id = common::create_page_fixture(
        &db,
        "Recent change contract",
        "A fixed body.",
        None,
        &[],
        "authored",
    )
    .await;
    let fixture = libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
        .build()
        .await
        .unwrap();
    fixture.connect().unwrap().execute(
        "UPDATE pages SET created_at = '2024-01-02T03:04:05Z', last_modified = '2024-01-02T03:04:05Z' WHERE id = ?1",
        libsql::params![page_id.as_str()],
    ).await.unwrap();

    let (status, bytes) = request_bytes(&router, "/api/pages/recent-changes", false, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, format!(
        "[{{\"page_id\":\"{page_id}\",\"title\":\"Recent change contract\",\"change_kind\":\"created\",\"changed_at_ms\":1704164645000,\"edited_by\":\"agent_create\"}}]"
    ).as_bytes());

    let (status, body): (StatusCode, serde_json::Value) = request_typed(
        &router,
        "/api/pages/recent-changes?per_version=true&limit=10",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["cut_short"], false);
    assert_eq!(body["changes"][0]["page_id"], page_id);
}

#[tokio::test]
async fn per_version_limit_goes_above_the_default_cap_up_to_the_maximum() {
    let (router, tmp, db) = common::test_app_no_gate().await;
    let page_id = common::create_page_fixture(&db, "T", "body", None, &[], "authored").await;
    libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
        .build()
        .await
        .unwrap()
        .connect()
        .unwrap()
        .execute(
            "WITH RECURSIVE n(v) AS (VALUES(2) UNION ALL SELECT v + 1 FROM n WHERE v < 1200) \
             INSERT INTO page_history (page_id, version, content, edited_by, created_at) \
             SELECT ?1, v, '', 'manual_edit', v FROM n",
            libsql::params![page_id.as_str()],
        )
        .await
        .unwrap();

    for (asked, expected) in [(150, 150), (5000, 1000), (0, 1), (-5, 1)] {
        let (status, body): (StatusCode, serde_json::Value) = request_typed(
            &router,
            &format!("/api/pages/recent-changes?per_version=true&limit={asked}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["changes"].as_array().unwrap().len(), expected);
        assert_eq!(body["cut_short"], true);
    }
}

#[tokio::test]
async fn per_version_feed_drops_pages_the_truth_gate_hides() {
    let (router, tmp, db) = common::test_app_no_gate().await;
    db.set_truth_cutover_generation(1).await.unwrap();
    db.set_app_metadata("claim_promoter_enforcement", "1")
        .await
        .unwrap();
    let hidden_id =
        common::create_page_fixture(&db, "Hidden history", "body", None, &[], "authored").await;
    for version in 1..=5 {
        db.update_page_content(&hidden_id, &format!("hidden body {version}"), &[], "human")
            .await
            .unwrap();
    }
    let hidden = db.get_page(&hidden_id).await.unwrap().unwrap();
    let visible_id =
        common::create_page_fixture(&db, "Visible history", "visible", None, &[], "authored").await;
    let conn = libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
        .build()
        .await
        .unwrap()
        .connect()
        .unwrap();
    conn.execute(
        "INSERT INTO page_truth_state(page_id,page_version,support_status,human_reviewed,updated_at,evaluated_at) VALUES(?1,?2,'provisional',0,1,1)",
        libsql::params![hidden_id.as_str(), hidden.version],
    ).await.unwrap();
    conn.execute(
        "INSERT INTO claim_derivation_markers(page_id,page_version,page_version_digest,extractor_version,inventory_count,created_at) VALUES(?1,?2,?3,1,0,1)",
        libsql::params![hidden_id.as_str(), hidden.version, wenlan_core::provenance::revision_content_digest(&hidden.content)],
    ).await.unwrap();
    conn.execute(
        "UPDATE page_history SET created_at = 10000 + version WHERE page_id = ?1",
        libsql::params![hidden_id.as_str()],
    )
    .await
    .unwrap();
    conn.execute(
        "UPDATE page_history SET created_at = 1 WHERE page_id = ?1",
        libsql::params![visible_id.as_str()],
    )
    .await
    .unwrap();

    let (status, body): (StatusCode, serde_json::Value) = request_typed(
        &router,
        "/api/pages/recent-changes?per_version=true&limit=100",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["changes"].as_array().unwrap().len(), 1, "{body}");
    assert_eq!(body["changes"][0]["page_id"], visible_id);

    // Hidden versions use up no limit and leave no `cut_short`: the six newest
    // are hidden, and the one visible row still comes back.
    let (_, body): (StatusCode, serde_json::Value) = request_typed(
        &router,
        "/api/pages/recent-changes?per_version=true&limit=6",
        None,
    )
    .await;
    assert_eq!(body["changes"].as_array().unwrap().len(), 1, "{body}");
    assert_eq!(body["changes"][0]["page_id"], visible_id);
    assert_eq!(body["cut_short"], false);
}

/// The `(page_id, version)` rows of the person's own saves, and `cut_short`.
async fn own_saves(router: &common::AppRouter, limit: i64) -> (Vec<(String, i64)>, bool) {
    let (status, body): (StatusCode, serde_json::Value) = request_typed(
        router,
        &format!("/api/pages/recent-changes?per_version=true&person_only=true&limit={limit}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut rows = body["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["page_id"].as_str().unwrap().to_string(),
                row["version"].as_i64().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    rows.sort();
    (rows, body["cut_short"].as_bool().unwrap())
}

#[tokio::test]
async fn per_version_person_only_leaves_out_other_writers() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    // An AI tool makes a page, you edit it, the tool edits it again.
    let edited = common::create_page_fixture(&db, "Theirs", "one", None, &[], "authored").await;
    for (body, writer) in [("two", "manual_edit"), ("three", "agent_refresh")] {
        db.update_page_content(&edited, body, &[], writer)
            .await
            .unwrap();
    }
    // A page you create names no tool, and is stored as `person_create`.
    let created = wenlan_core::post_write::create_page(
        &db,
        wenlan_types::requests::CreateConceptRequest {
            title: "Yours".into(),
            content: "one".into(),
            summary: None,
            entity_id: None,
            space: None::<String>.into(),
            source_memory_ids: Vec::new(),
            creation_kind: Some("authored".into()),
            workspace: None,
        },
        "unknown",
        None,
    )
    .await
    .unwrap()
    .id;

    let mut yours = vec![(edited, 2), (created, 1)];
    yours.sort();
    assert_eq!(own_saves(&router, 100).await, (yours, false));
}

#[tokio::test]
async fn per_version_person_only_leaves_out_archived_pages() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    let live = common::create_page_fixture(&db, "Live", "one", None, &[], "authored").await;
    let gone = common::create_page_fixture(&db, "Gone", "one", None, &[], "authored").await;
    for id in [&live, &gone] {
        db.update_page_content(id, "two", &[], "manual_edit")
            .await
            .unwrap();
    }
    db.archive_page(&gone).await.unwrap();

    assert_eq!(own_saves(&router, 100).await, (vec![(live, 2)], false));
}

#[tokio::test]
async fn per_version_person_only_limit_counts_your_saves_alone() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    let page = common::create_page_fixture(&db, "Busy", "one", None, &[], "authored").await;
    for (body, writer) in [
        ("two", "manual_edit"),
        ("three", "agent_refresh"),
        ("four", "page_growth"),
    ] {
        db.update_page_content(&page, body, &[], writer)
            .await
            .unwrap();
    }

    assert_eq!(
        own_saves(&router, 1).await,
        (vec![(page.clone(), 2)], false)
    );

    // Two more saves right away are one run: one row, naming where it starts.
    for body in ["five", "six"] {
        db.update_page_content(&page, body, &[], "manual_edit")
            .await
            .unwrap();
    }
    assert_eq!(own_saves(&router, 1).await, (vec![(page.clone(), 6)], true));
    let (_, body): (StatusCode, serde_json::Value) = request_typed(
        &router,
        "/api/pages/recent-changes?per_version=true&person_only=true&limit=2",
        None,
    )
    .await;
    assert_eq!(body["changes"][0]["first_version"], 5, "{body}");
    assert!(body["changes"][1].get("first_version").is_none(), "{body}");
    assert_eq!(body["cut_short"], false);
}

#[derive(Debug, Deserialize)]
struct ErrorEnvelope {
    error: String,
}

async fn request_bytes(
    router: &common::AppRouter,
    uri: &str,
    marked: bool,
    space: Option<&str>,
) -> (StatusCode, Vec<u8>) {
    let mut request = Request::builder().method(Method::GET).uri(uri);
    if let Some(space) = space {
        request = request.header("x-wenlan-space", space);
    }
    if marked {
        request = request
            .header(INTENT_HEADER, "explicit")
            .header(CONTRACT_HEADER, "1")
            .header("x-agent-name", "memory-revision-route-contract");
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .unwrap()
        .to_vec();
    (status, bytes)
}

async fn request_typed<T>(
    router: &common::AppRouter,
    uri: &str,
    space: Option<&str>,
) -> (StatusCode, T)
where
    T: DeserializeOwned,
{
    let (status, bytes) = request_bytes(router, uri, false, space).await;
    let decoded = serde_json::from_slice::<T>(&bytes).unwrap_or_else(|error| {
        panic!(
            "GET {uri} returned a non-contract response ({error}): {}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, decoded)
}

async fn seed_memory(
    db: &Arc<wenlan_core::db::MemoryDB>,
    source_id: &str,
    content: &str,
    supersedes: Option<&str>,
    pending_revision: bool,
    last_modified: i64,
    space: &str,
) {
    common::insert_memory(
        db,
        source_id,
        content,
        "memory",
        Some("memory-revision-route-contract"),
        supersedes,
        pending_revision,
        last_modified,
    )
    .await;
    db.update_memory_space(source_id, space).await.unwrap();
}

#[tokio::test]
async fn moved_memory_revision_handlers_preserve_typed_contracts() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    db.create_space("work", None, false).await.unwrap();
    db.create_space("personal", None, false).await.unwrap();

    for (source_id, content, supersedes, last_modified, space) in [
        ("work-chain-base", "Work chain base.", None, 100, "work"),
        (
            "work-chain-current",
            "Work chain current.",
            Some("work-chain-base"),
            200,
            "work",
        ),
        (
            "personal-chain-base",
            "Personal chain base.",
            None,
            300,
            "personal",
        ),
        (
            "personal-chain-current",
            "Personal chain current.",
            Some("personal-chain-base"),
            400,
            "personal",
        ),
        (
            "work-pending-target",
            "Work pending target.",
            None,
            500,
            "work",
        ),
        (
            "personal-pending-target",
            "Personal pending target.",
            None,
            600,
            "personal",
        ),
    ] {
        seed_memory(
            &db,
            source_id,
            content,
            supersedes,
            false,
            last_modified,
            space,
        )
        .await;
    }
    for (source_id, content, target, last_modified, space) in [
        (
            "work-pending-revision",
            "Work staged revision.",
            "work-pending-target",
            700,
            "work",
        ),
        (
            "personal-pending-revision",
            "Personal staged revision.",
            "personal-pending-target",
            800,
            "personal",
        ),
    ] {
        seed_memory(
            &db,
            source_id,
            content,
            Some(target),
            true,
            last_modified,
            space,
        )
        .await;
    }

    let (status, history): (StatusCode, ListMemoryRevisionsResponse) = request_typed(
        &router,
        "/api/memory/work-chain-current/revisions",
        Some("work"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history.current_source_id, "work-chain-current");
    assert_eq!(history.chain_depth, 1);
    assert_eq!(history.entries.len(), 2);
    assert_eq!(history.entries[0].source_id, "work-chain-current");
    assert_eq!(history.entries[1].source_id, "work-chain-base");

    let (status, items): (StatusCode, Vec<PendingRevisionItem>) = request_typed(
        &router,
        "/api/memory/pending-revisions?limit=10",
        Some("work"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].target_source_id, "work-pending-target");
    assert_eq!(items[0].revision_source_id, "work-pending-revision");
    assert_eq!(items[0].revision_content, "Work staged revision.");
    assert_eq!(
        items[0].target_kind,
        RevisionTargetKind::Memory,
        "a revision of a memory must say so, so a reader knows what to fetch for the before side"
    );

    let (status, revision): (StatusCode, Option<PendingRevision>) = request_typed(
        &router,
        "/api/memory/pending-revision/work-pending-target",
        Some("work"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let revision = revision.expect("work pending revision");
    assert_eq!(revision.source_id, "work-pending-revision");
    assert_eq!(revision.content, "Work staged revision.");

    for uri in [
        "/api/memory/personal-chain-current/revisions",
        "/api/memory/missing/revisions",
        "/api/memory/pending-revision/personal-pending-target",
        "/api/memory/pending-revision/missing",
    ] {
        let (status, error): (StatusCode, ErrorEnvelope) =
            request_typed(&router, uri, Some("work")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(error.error, "memory not found");
    }

    for uri in [
        "/api/memory/work-chain-current/revisions",
        "/api/memory/pending-revisions",
        "/api/memory/pending-revision/work-pending-target",
    ] {
        let (status, error): (StatusCode, ErrorEnvelope) =
            request_typed(&router, uri, Some("missing-space")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.error, "unknown Space: missing-space");

        let (status, body) = request_bytes(&router, uri, true, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let refusal: ErrorEnvelope = serde_json::from_slice(&body).unwrap();
        assert!(refusal.error.contains("reader-intent marker"));
    }

    let no_db = build_router(Arc::new(RwLock::new(ServerState::default())));
    for uri in [
        "/api/memory/missing/revisions",
        "/api/memory/pending-revisions",
        "/api/memory/pending-revision/missing",
    ] {
        let (status, error): (StatusCode, ErrorEnvelope) = request_typed(&no_db, uri, None).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error.error, "Database not initialized");
    }
}

/// The Review lane's own reader, at the surface where the bug was seen.
///
/// `PUT /api/pages/{id}` on a review-locked page is gated: the daemon stages a
/// revision card and leaves the prose alone. `GET /api/memory/pending-revisions`
/// then returned `[]`, because its target-existence check only knew how to
/// resolve a target that lives in `memories` — and a page does not. The staged
/// card existed and nothing ever showed it.
///
/// Accept is proven at the core layer instead (`post_write::tests`): the accept
/// handler re-projects markdown through the process-wide configured knowledge
/// path, which a router test cannot isolate.
#[tokio::test]
async fn pending_revisions_lists_a_gated_page_write_card() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    db.create_space("work", None, false).await.unwrap();
    seed_memory(
        &db,
        "work-page-source",
        "Ferns reproduce by spores.",
        None,
        false,
        100,
        "work",
    )
    .await;
    let page_id = common::create_page_fixture(
        &db,
        "Ferns",
        "Ferns reproduce by spores.",
        Some("work"),
        &[],
        "authored",
    )
    .await;
    assert!(db.set_page_review_required(&page_id, true).await.unwrap());
    let version = db.get_page(&page_id).await.unwrap().unwrap().version;

    // Adds a sentence, so the locked page stages a card.
    let proposed = "Ferns reproduce by spores. They have no seeds.";
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/pages/{page_id}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": proposed,
                        "source_memory_ids": ["work-page-source"],
                        "expected_version": version,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .unwrap();
    let gated: PageWriteResponse = serde_json::from_slice(&bytes).unwrap();
    assert!(
        gated.gated,
        "a review-locked page must gate a machine refresh"
    );
    let card_id = gated
        .revision_card_id
        .expect("a gated refresh must stage a revision card");
    assert_eq!(
        db.get_page(&page_id).await.unwrap().unwrap().content,
        "Ferns reproduce by spores.",
        "precondition: the gated refresh left the page prose alone"
    );

    for space in [Some("work"), None] {
        let (status, items): (StatusCode, Vec<PendingRevisionItem>) =
            request_typed(&router, "/api/memory/pending-revisions?limit=10", space).await;
        assert_eq!(status, StatusCode::OK);
        let card = items
            .iter()
            .find(|item| item.revision_source_id == card_id)
            .unwrap_or_else(|| {
                panic!("staged page card missing from pending-revisions for space {space:?}")
            });
        assert_eq!(
            card.target_source_id, page_id,
            "the Review lane sends this id back to accept/dismiss"
        );
        assert_eq!(card.revision_content, proposed);
        assert_eq!(
            card.target_kind,
            RevisionTargetKind::Page,
            "the card must name its target kind so the Review lane fetches a page, not a memory"
        );
    }

    // Freeze the wire spelling, not just the Rust enum: the desktop app and
    // every MCP client read this field off the JSON.
    let (_, bytes) = request_bytes(
        &router,
        "/api/memory/pending-revisions?limit=10",
        false,
        Some("work"),
    )
    .await;
    let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let entry = raw
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["revision_source_id"] == card_id.as_str())
        .expect("staged page card must be present in the raw payload");
    assert_eq!(entry["target_kind"], "page");
    assert_eq!(entry["target_source_id"], page_id.as_str());
}

async fn refresh_page_as(
    router: &common::AppRouter,
    page_id: &str,
    agent: &str,
    content: &str,
    expected_version: i64,
) -> PageWriteResponse {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/pages/{page_id}"))
                .header("content-type", "application/json")
                .header("x-agent-name", agent)
                .body(Body::from(
                    serde_json::json!({
                        "content": content,
                        "source_memory_ids": [],
                        "expected_version": expected_version,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// A refresh on a review-locked page stages a card that says why: the page
/// is locked. The list item the Review lane reads carries `review_reason`.
#[tokio::test]
async fn pending_revisions_card_for_a_locked_page_says_it_is_locked() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    let page_id = common::create_page_fixture(
        &db,
        "Lichens",
        "Lichens are symbioses.",
        None,
        &[],
        "authored",
    )
    .await;
    assert!(db.set_page_review_required(&page_id, true).await.unwrap());
    let version = db.get_page(&page_id).await.unwrap().unwrap().version;

    let gated = refresh_page_as(
        &router,
        &page_id,
        "claude-code",
        // Adds a sentence, so the locked page stages a card.
        "Lichens are symbioses. They join fungi and algae.",
        version,
    )
    .await;
    assert!(gated.gated);
    let card_id = gated.revision_card_id.expect("a locked page stages a card");

    let (status, items): (StatusCode, Vec<PendingRevisionItem>) =
        request_typed(&router, "/api/memory/pending-revisions?limit=10", None).await;
    assert_eq!(status, StatusCode::OK);
    let card = items
        .iter()
        .find(|item| item.revision_source_id == card_id)
        .expect("staged card is listed");
    assert_eq!(card.review_reason.as_deref(), Some("locked"));
    assert_eq!(card.source_agent.as_deref(), Some("claude-code"));
}

/// A direct agent refresh records which agent wrote the version, so the app
/// can say "Updated by Claude Code" instead of showing `agent_refresh`.
#[tokio::test]
async fn page_revisions_name_the_agent_behind_a_refresh() {
    let (router, _tmp, db) = common::test_app_no_gate().await;
    let page_id =
        common::create_page_fixture(&db, "Mosses", "Mosses are small.", None, &[], "research")
            .await;
    let version = db.get_page(&page_id).await.unwrap().unwrap().version;

    let written = refresh_page_as(
        &router,
        &page_id,
        "claude-code",
        "Mosses are small, non-vascular plants.",
        version,
    )
    .await;
    assert!(
        !written.gated,
        "an unlocked page takes the refresh directly"
    );

    let (status, revisions): (StatusCode, ListPageRevisionsResponse) =
        request_typed(&router, &format!("/api/pages/{page_id}/revisions"), None).await;
    assert_eq!(status, StatusCode::OK);
    let entry = revisions.entries.last().expect("the refresh is logged");
    assert_eq!(entry.edited_by, "agent_refresh");
    assert_eq!(entry.agent.as_deref(), Some("claude-code"));
    assert_eq!(entry.char_delta, Some(21));
    assert_eq!(entry.sources_added, Some(0));
    assert_eq!(entry.sources_removed, Some(0));

    // The change is listed in Activity under that tool, as a new page is.
    let rows = db.list_agent_activity(100, None, None).await.unwrap();
    assert!(
        rows.iter().any(|row| row.action == "page_update"
            && row.agent_name == "claude-code"
            && row
                .memory_ids
                .as_deref()
                .is_some_and(|ids| ids.contains(&page_id))),
        "{rows:?}"
    );
}
