// SPDX-License-Identifier: AGPL-3.0-only
//! A caller limited to one Space (the Space header) learns nothing about, and
//! changes nothing in, another one. Each test ends with a control: the same
//! request without a limit, or from the item's own Space, still works.

use crate::router::{build_router, AppRouter};
use crate::state::ServerState;
use axum::body::{to_bytes, Body};
use axum::http::Request;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::RwLock;
use tower::ServiceExt;
use wenlan_core::{db::MemoryDB, events::NoopEmitter, sources::RawDocument};

const WORK: Option<&str> = Some("work");
const CLINIC: Option<&str> = Some("clinic");
const SECRET: &str = "Zebrasecret";

async fn call(
    app: &AppRouter,
    space: Option<&str>,
    method: &str,
    path: &str,
    body: Value,
) -> (u16, Value) {
    let request = Request::builder().header("x-agent-name", "limit-test");
    send(app, request, space, method, path, body).await
}

/// The same request from the person's own app.
async fn call_as_the_person(
    app: &AppRouter,
    space: Option<&str>,
    method: &str,
    path: &str,
    body: Value,
) -> (u16, Value) {
    let key = crate::person_key::test_key();
    let request = Request::builder()
        .header(
            wenlan_types::requests::CALLER_HEADER,
            wenlan_types::requests::PERSON_CALLER_VALUE,
        )
        .header(wenlan_types::requests::PERSON_KEY_HEADER, key);
    send(app, request, space, method, path, body).await
}

async fn send(
    app: &AppRouter,
    request: axum::http::request::Builder,
    space: Option<&str>,
    method: &str,
    path: &str,
    body: Value,
) -> (u16, Value) {
    let mut request = request
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(space) = space {
        request = request.header(crate::space_header::HEADER_NAME, space);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

fn memory(id: &str, space: &str, content: &str) -> RawDocument {
    RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: id.into(),
        content: content.into(),
        last_modified: chrono::Utc::now().timestamp(),
        memory_type: Some("fact".into()),
        space: Some(space.into()),
        source_agent: Some("test".into()),
        confirmed: Some(true),
        ..Default::default()
    }
}

/// Two Spaces, each with three like memories; the clinic's hold `SECRET`.
async fn fixture() -> (AppRouter, Arc<MemoryDB>, tempfile::TempDir) {
    let scratch = tempfile::tempdir().unwrap();
    let db = Arc::new(
        MemoryDB::new(scratch.path(), Arc::new(NoopEmitter))
            .await
            .unwrap(),
    );
    let mut rows = Vec::new();
    for (space, text) in [
        ("work", "red boxes ship on Monday".to_string()),
        ("clinic", format!("{SECRET} knee surgery was postponed")),
    ] {
        db.create_space(space, None, false).await.unwrap();
        for i in 0..3 {
            rows.push(memory(&format!("mem_{space}_{i}"), space, &text));
        }
    }
    db.upsert_documents(rows).await.unwrap();
    let state = ServerState {
        db: Some(db.clone()),
        ..ServerState::default()
    };
    state.maintenance_coordinator.finish_recovery();
    let app = build_router(Arc::new(RwLock::new(state)));
    (app, db, scratch)
}

async fn page(app: &AppRouter, space: &str, title: &str, content: &str) -> String {
    let (status, reply) = call(
        app,
        None,
        "POST",
        "/api/pages",
        json!({"title": title, "content": content, "space": space}),
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    reply["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn distill_gives_only_the_callers_space() {
    let (app, _db, _scratch) = fixture().await;
    page(
        &app,
        "clinic",
        "Knee notes",
        &format!("See [[{SECRET} ward]]."),
    )
    .await;

    let (status, reply) = call(&app, WORK, "POST", "/api/distill", json!({})).await;
    assert_eq!(status, 200, "{reply}");
    let text = reply.to_string();
    assert!(text.contains("mem_work_0"), "{text}");
    assert!(!text.contains(SECRET) && !text.contains("clinic"), "{text}");
    // A target outside answers as one that does not exist.
    for (target, unknown) in [("clinic", "nowhere"), ("Knee notes", "No such page")] {
        let mut replies = Vec::new();
        for name in [target, unknown] {
            let body = json!({"target": name});
            let (status, reply) = call(&app, WORK, "POST", "/api/distill", body).await;
            replies.push((status, reply.to_string().replace(name, "NAME")));
        }
        assert_eq!(replies[0], replies[1]);
    }

    let (_, reply) = call(&app, None, "POST", "/api/distill", json!({})).await;
    let text = reply.to_string();
    assert!(
        text.contains("mem_work_0") && text.contains("mem_clinic_0"),
        "{text}"
    );
}

#[tokio::test]
async fn review_cards_are_seen_and_dismissed_only_inside_the_space() {
    let (app, db, _scratch) = fixture().await;
    let ids = |list: &[&str]| list.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    for (card, sources) in [
        ("card_work", ids(&["mem_work_0", "mem_work_1"])),
        ("card_clinic", ids(&["mem_clinic_0", "mem_clinic_1"])),
        ("card_both", ids(&["mem_work_0", "mem_clinic_0"])),
    ] {
        db.insert_refinement_proposal(card, "dedup_merge", &sources, None, 0.9)
            .await
            .unwrap();
        db.resolve_refinement_if_open(card, "awaiting_review")
            .await
            .unwrap();
    }
    let (_, reply) = call(
        &app,
        WORK,
        "GET",
        "/api/refinery/queue?include_found=true",
        json!({}),
    )
    .await;
    let text = reply.to_string();
    assert!(text.contains("card_work"), "{text}");
    assert!(
        !text.contains("card_clinic") && !text.contains("card_both"),
        "{text}"
    );
    for (card, status) in [("card_clinic", 404), ("card_both", 404), ("card_work", 200)] {
        let path = format!("/api/refinery/queue/{card}/reject");
        assert_eq!(
            call(&app, WORK, "POST", &path, json!({})).await.0,
            status,
            "{card}"
        );
    }
    let (_, reply) = call(
        &app,
        None,
        "GET",
        "/api/refinery/queue?include_found=true",
        json!({}),
    )
    .await;
    let text = reply.to_string();
    assert!(
        text.contains("card_clinic") && text.contains("card_both"),
        "{text}"
    );
}

#[tokio::test]
async fn a_page_map_and_its_changes_stay_in_the_pages_space() {
    let (app, _db, _scratch) = fixture().await;
    let body = format!("# Patients\n\n- {SECRET}\n");
    let secret = page(&app, "clinic", "Patient list", &body).await;
    let map = format!("/api/pages/{secret}/map");
    let layout = json!({"base_revision": 0, "positions": []});
    let node = json!({"base_revision": 0, "ref_kind": "memory", "ref_id": "mem_clinic_0"});
    for (method, path, body) in [
        ("GET", map.clone(), json!({})),
        ("PUT", format!("{map}/layout"), layout),
        ("DELETE", map.clone(), json!({})),
        ("POST", format!("{map}/nodes"), node),
        ("POST", format!("{map}/improve"), json!({})),
        (
            "PUT",
            format!("/api/pages/{secret}/review-required"),
            json!({"required": true}),
        ),
    ] {
        let (status, reply) = call(&app, WORK, method, &path, body).await;
        assert!(!reply.to_string().contains(SECRET), "{reply}");
        assert_eq!(status, 404, "{method} {path}: {reply}");
    }
    for space in [CLINIC, None] {
        let (status, reply) = call(&app, space, "GET", &map, json!({})).await;
        assert_eq!(status, 200);
        assert!(reply.to_string().contains(SECRET), "{reply}");
        let path = format!("/api/pages/{secret}/review-required");
        let (status, _) = call(&app, space, "PUT", &path, json!({"required": true})).await;
        assert_eq!(status, 200);
    }
}

#[tokio::test]
async fn a_memory_is_changed_by_id_only_from_its_space() {
    let (app, db, _scratch) = fixture().await;
    let mut revision = memory("rev_clinic", "clinic", "the surgery is cancelled");
    revision.supersedes = Some("mem_clinic_0".into());
    revision.pending_revision = true;
    revision.confirmed = Some(false);
    let mut unconfirmed = memory("mem_new", "clinic", "a new clinic note");
    unconfirmed.confirmed = Some(false);
    db.upsert_documents(vec![revision, unconfirmed])
        .await
        .unwrap();

    let confirm = ("POST", "/api/memory/confirm/mem_new");
    let dismiss = ("POST", "/api/memory/revision/mem_clinic_0/dismiss");
    let forget = ("DELETE", "/api/memory/delete/mem_clinic_1");
    for (method, path) in [confirm, dismiss, forget] {
        let (status, reply) = call(&app, WORK, method, path, json!({"confirmed": true})).await;
        assert_eq!(status, 404, "{path}: {reply}");
    }
    assert_eq!(db.list_pending_revisions(10).await.unwrap().len(), 1);
    assert!(db
        .get_memory_detail("mem_clinic_1")
        .await
        .unwrap()
        .is_some());
    // Its own Space, and a caller with no limit, still can.
    for (space, (method, path)) in [(CLINIC, confirm), (None, dismiss), (CLINIC, forget)] {
        let (status, reply) = call(&app, space, method, path, json!({"confirmed": true})).await;
        assert_eq!(status, 200, "{path}: {reply}");
    }

    // The other by-id changes, `mem_clinic_1` being forgotten by now.
    for (method, path, body) in [
        (
            "PUT",
            "mem_clinic_0/update",
            json!({"content": "a red knee"}),
        ),
        ("POST", "mem_clinic_0/pin", json!({})),
        ("POST", "mem_clinic_0/unpin", json!({})),
        (
            "PUT",
            "mem_clinic_0/stability",
            json!({"stability": "learned"}),
        ),
        (
            "POST",
            "reclassify/mem_clinic_0",
            json!({"memory_type": "decision"}),
        ),
        ("POST", "contradiction/mem_clinic_0/dismiss", json!({})),
        ("POST", "restore/mem_clinic_1", json!({})),
    ] {
        let path = format!("/api/memory/{path}");
        for (space, wanted) in [(WORK, 404), (CLINIC, 200), (None, 200)] {
            let body = body.clone();
            // New words for a memory are the person's (UX-WHO-17).
            let (status, reply) = if path.ends_with("/update") {
                call_as_the_person(&app, space, method, &path, body).await
            } else {
                call(&app, space, method, &path, body).await
            };
            assert_eq!(status, wanted, "{space:?} {path}: {reply}");
        }
    }

    let file = "/api/documents/mem_clinic_0/space";
    let to_work = json!({"space_name": "work"});
    let (status, reply) = call(&app, WORK, "POST", file, to_work).await;
    assert_eq!(status, 404, "{reply}");
    let delete = "/api/documents/memory/mem_clinic_0";
    let merge = "/api/spaces/clinic/move-to/work";
    for (method, path, refused) in [("DELETE", delete, 404), ("POST", merge, 422)] {
        for (space, wanted) in [(WORK, refused), (None, 200)] {
            let (status, reply) = call_as_the_person(&app, space, method, path, json!({})).await;
            assert_eq!(status, wanted, "{space:?} {path}: {reply}");
        }
    }
}

/// A capture that replaces a memory by id is a change to that memory.
#[tokio::test]
async fn a_capture_replaces_only_a_memory_of_its_space() {
    let (app, db, _scratch) = fixture().await;
    let replace = |space: Option<&'static str>, target: &'static str| {
        let app = app.clone();
        async move {
            let content = format!("this note takes the place of {target} for {space:?}");
            let body = json!({"content": content, "memory_type": "fact", "supersedes": target});
            call(&app, space, "POST", "/api/memory/store", body).await
        }
    };
    let listed = || {
        let db = db.clone();
        async move {
            let rows = db.list_memories(None, None, None, None, 50).await.unwrap();
            let mut ids: Vec<String> = rows.into_iter().map(|row| row.source_id).collect();
            ids.sort();
            ids
        }
    };
    let before = listed().await;
    let (status, reply) = replace(WORK, "mem_clinic_0").await;
    assert_eq!(status, 404, "{reply}");
    assert_eq!(
        reply,
        replace(WORK, "mem_nowhere").await.1,
        "as an id that does not exist"
    );
    assert_eq!(listed().await, before, "nothing stored");
    for (space, target) in [(CLINIC, "mem_clinic_0"), (None, "mem_clinic_1")] {
        let (status, reply) = replace(space, target).await;
        assert_eq!(status, 200, "{reply}");
        assert!(!listed().await.contains(&target.to_string()));
    }
}

#[tokio::test]
async fn saving_a_link_never_takes_it_from_another_space() {
    let (app, db, _scratch) = fixture().await;
    let url = "https://example.com/letter";
    let save = |space: Option<&'static str>, target: Option<&'static str>, text: &'static str| {
        let app = app.clone();
        async move {
            let mut body = json!({"url": url, "title": "Letter", "content": text});
            if let Some(target) = target {
                body["space"] = json!(target);
            }
            call(&app, space, "POST", "/api/ingest/webpage", body).await
        }
    };
    let saved_in = |scope: &'static str| {
        let db = db.clone();
        async move {
            let scope = wenlan_core::read_scope::ReadScope::Space(scope.into());
            !db.webpage_saved_outside(url, &scope).await.unwrap()
        }
    };
    assert_eq!(save(CLINIC, None, "the clinic letter").await.0, 200);
    let (status, reply) = save(WORK, None, "a work note").await;
    assert_eq!(status, 422, "{reply}");
    assert!(!reply.to_string().contains("clinic"), "{reply}");
    assert!(saved_in("clinic").await);
    // Again from its own Space; no save moves it, not one with no limit either.
    assert_eq!(save(CLINIC, None, "the clinic letter, again").await.0, 200);
    assert_eq!(save(None, WORK, "a work note").await.0, 409);
    assert!(saved_in("clinic").await);
    // Only its own Space can delete it.
    let copy = "/api/documents/webpage/https%3A%2F%2Fexample.com%2Fletter";
    assert_eq!(call(&app, WORK, "DELETE", copy, json!({})).await.0, 404);
    assert!(saved_in("clinic").await);
    assert_eq!(call(&app, CLINIC, "DELETE", copy, json!({})).await.0, 200);
    assert_eq!(call(&app, CLINIC, "DELETE", copy, json!({})).await.0, 404);
    // No link can be saved under the id of a memory elsewhere.
    let body = json!({"url": "mem_clinic_0", "title": "x", "content": "a work note"});
    let save = call(&app, WORK, "POST", "/api/ingest/webpage", body).await;
    assert_eq!(save.0, 422, "{}", save.1);
    for source in ["webpage", "memory"] {
        let path = format!("/api/documents/{source}/mem_clinic_0");
        let deleted = call_as_the_person(&app, WORK, "DELETE", &path, json!({})).await;
        assert_eq!(deleted.0, 404);
    }
}

#[tokio::test]
async fn save_replies_and_the_brief_say_nothing_about_other_spaces() {
    let (app, db, _scratch) = fixture().await;
    let person = json!({"name": format!("{SECRET} Lindqvist"), "entity_type": "person"});
    let (_, clinic) = call(&app, CLINIC, "POST", "/api/memory/entities", person.clone()).await;
    let clinic_id = clinic["id"].as_str().unwrap().to_string();
    let (status, reply) = call(&app, WORK, "POST", "/api/memory/entities", person.clone()).await;
    assert_eq!(status, 200, "{reply}");
    let text = reply.to_string();
    assert!(
        !text.contains(&clinic_id) && !text.contains("clinic"),
        "{text}"
    );
    let (_, reply) = call(&app, None, "POST", "/api/memory/entities", person).await;
    assert!(reply["id"].as_str().is_some(), "{reply}");

    // The very text of a clinic memory: no "already exists", no id of it.
    let same = json!({"content": format!("{SECRET} knee surgery was postponed")});
    let (status, reply) = call(&app, WORK, "POST", "/api/memory/store", same.clone()).await;
    assert_eq!(status, 200, "{reply}");
    assert!(!reply.to_string().contains("mem_clinic"), "{reply}");
    // Nor in the list of flagged captures; the person's own list has the id.
    db.log_rejection(
        "rej_limit",
        "red boxes ship on Monday",
        None,
        "near_duplicate",
        Some("similarity 0.99 to mem_clinic_0"),
        Some(0.99),
        Some("mem_clinic_0"),
        Some("mem_work_0"),
        None,
    )
    .await
    .unwrap();
    for (space, named) in [(WORK, false), (None, true)] {
        let (_, reply) = call(&app, space, "GET", "/api/memory/rejections", json!({})).await;
        let text = reply.to_string();
        assert!(text.contains("rej_limit"), "{text}");
        assert_eq!(text.contains("mem_clinic"), named, "{text}");
    }
    let (status, _) = call(&app, CLINIC, "POST", "/api/memory/store", same).await;
    assert_eq!(status, 422);

    let brief = json!({"topic": "boxes"});
    let (_, limited) = call(&app, WORK, "POST", "/api/brief", brief.clone()).await;
    assert!(limited["getting_started"].is_null(), "{limited}");
    let (_, open) = call(&app, None, "POST", "/api/brief", brief).await;
    assert!(open["getting_started"].is_object(), "{open}");
}

#[tokio::test]
async fn files_and_chat_imports_that_belong_to_no_space_are_refused_inside_one() {
    let (_, db, scratch) = fixture().await;
    let pages = scratch.path().join("pages");
    std::fs::create_dir_all(pages.join("clinic")).unwrap();
    std::fs::write(pages.join("clinic/knee.png"), b"x").unwrap();
    let state = ServerState {
        db: Some(db),
        lint_config: crate::state::LintServerConfig::new(Vec::new(), Some(pages)),
        ..ServerState::default()
    };
    state.maintenance_coordinator.finish_recovery();
    let app = build_router(Arc::new(RwLock::new(state)));

    let resolve = "/api/attachments/resolve?name=knee.png";
    let (status, reply) = call(&app, WORK, "GET", resolve, json!({})).await;
    assert_eq!(status, 404, "{reply}");
    assert!(!reply.to_string().contains("clinic"), "{reply}");
    let (status, reply) = call(&app, None, "GET", resolve, json!({})).await;
    assert_eq!(status, 200, "{reply}");

    // Without a limit the same request gets as far as looking for the file.
    let body = json!({"path": scratch.path().join("no-such.zip")});
    let import = "/api/import/chat-export";
    let (status, reply) = call(&app, WORK, "POST", import, body.clone()).await;
    assert_eq!(status, 422, "{reply}");
    assert!(
        reply.to_string().contains("limited to one Space"),
        "{reply}"
    );
    let (_, reply) = call(&app, None, "POST", import, body.clone()).await;
    assert!(reply.to_string().contains("failed to stat"), "{reply}");

    // The same file sent by a browser is refused for the same reason.
    let upload = "/api/import/chat-export/upload?name=claude-export.zip";
    let (status, reply) = call(&app, WORK, "POST", upload, body.clone()).await;
    assert_eq!(status, 422, "{reply}");
    assert!(
        reply.to_string().contains("limited to one Space"),
        "{reply}"
    );
    let (_, reply) = call(&app, None, "POST", upload, body).await;
    assert!(
        !reply.to_string().contains("limited to one Space"),
        "{reply}"
    );
}

#[tokio::test]
async fn whole_library_steps_by_raw_id_are_refused_inside_one_space() {
    let (app, db, _scratch) = fixture().await;
    let id = "mem_clinic_0";
    let text = "a work note, long enough to be kept";
    let steps = [
        (
            "POST",
            "/api/ingest/text",
            json!({"source": "memory", "source_id": id, "title": "x", "content": text}),
        ),
        (
            "POST",
            "/api/ingest/memory",
            json!({"source": "memory", "source_id": id, "title": "x", "content": text}),
        ),
        (
            "PUT",
            "/api/chunks/mem_clinic_0/update",
            json!({"content": text}),
        ),
        (
            "DELETE",
            "/api/chunks/time-range",
            json!({"start": 0, "end": i64::MAX}),
        ),
        (
            "POST",
            "/api/chunks/delete-bulk",
            json!({"items": [{"source": "memory", "source_id": id}]}),
        ),
    ];
    for (method, path, body) in steps {
        let (status, reply) = call_as_the_person(&app, WORK, method, path, body).await;
        assert_eq!(status, 422, "{path}: {reply}");
        assert!(
            reply.to_string().contains("limited to one Space"),
            "{path}: {reply}"
        );
    }
    let kept = db.get_memory_detail(id).await.unwrap().unwrap();
    assert!(kept.content.contains("knee surgery"), "{}", kept.content);
}
