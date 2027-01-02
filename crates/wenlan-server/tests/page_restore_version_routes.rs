// SPDX-License-Identifier: Apache-2.0
//! UX-WHO-2 over HTTP: an AI tool's refresh the person explicitly asked for
//! (`person_asked`) lands on the person's sentences, and
//! `POST /api/pages/{id}/restore-version` puts an earlier version back as a
//! new version. Every DB, vault and config path is scratch.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};
use tower::ServiceExt;
use wenlan_core::db::MemoryDB;
use wenlan_types::responses::{PageChangelogEntry, RestorePageVersionResponse};

/// Every test points `WENLAN_DATA_DIR` (and so the knowledge path and
/// `config.json`) at its own scratch vault and holds this lock for its whole
/// body; no test may touch the developer's vault or config.
fn data_dir_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

struct ScratchVault {
    previous: Option<std::ffi::OsString>,
    _tmp: tempfile::TempDir,
}

impl ScratchVault {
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

impl Drop for ScratchVault {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var("WENLAN_DATA_DIR", value),
            None => std::env::remove_var("WENLAN_DATA_DIR"),
        }
    }
}

#[derive(Clone, Copy)]
enum Caller {
    /// The app, with its person marker.
    Person,
    /// An AI tool, named by `x-agent-name`.
    Agent,
    /// An AI tool limited to one Space.
    AgentInSpace(&'static str),
    /// `wenlan-mcp` on this computer.
    LocalMcp,
    /// The same for a chat held to one Space.
    LocalMcpInSpace(&'static str),
    /// Says it is `wenlan-mcp`, from no known address.
    ClaimsLocalMcp,
}

async fn call(
    router: &common::AppRouter,
    method: Method,
    uri: &str,
    body: Option<Value>,
    caller: Caller,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(uri);
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    request = match caller {
        Caller::Person => request
            .header(
                wenlan_types::requests::CALLER_HEADER,
                wenlan_types::requests::PERSON_CALLER_VALUE,
            )
            .header(
                wenlan_types::requests::PERSON_KEY_HEADER,
                common::person_key(),
            ),
        Caller::Agent => request.header("x-agent-name", "claude-code"),
        Caller::AgentInSpace(space) => request
            .header("x-agent-name", "claude-code")
            .header("x-wenlan-space", space),
        Caller::LocalMcp | Caller::LocalMcpInSpace(_) | Caller::ClaimsLocalMcp => {
            request = request.header(
                wenlan_types::requests::CALLER_HEADER,
                wenlan_types::requests::MCP_CALLER_VALUE,
            );
            if let Caller::LocalMcpInSpace(space) = caller {
                request = request.header("x-wenlan-space", space);
            }
            if !matches!(caller, Caller::ClaimsLocalMcp) {
                let local = std::net::SocketAddr::from(([127, 0, 0, 1], 50_000));
                request = request.extension(axum::extract::ConnectInfo(local));
            }
            request
        }
    };
    let response = router
        .clone()
        .oneshot(
            request
                .body(
                    body.map(|b| Body::from(serde_json::to_vec(&b).unwrap()))
                        .unwrap_or_else(Body::empty),
                )
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

const SOURCES: [&str; 2] = ["mem-restore-a", "mem-restore-b"];
const AI_BODY: &str =
    "Tokio runs async tasks on a runtime.\n\nThe runtime uses a work-stealing scheduler.";
const MY_LINE: &str = "I prefer the current-thread runtime.";
const QUOTE: &str = "請把我那句改成 multi-thread runtime，我改主意了";

/// A page an AI tool wrote (version 1).
async fn ai_page(db: &Arc<MemoryDB>, title: &str) -> String {
    for id in SOURCES {
        common::insert_memory(
            db,
            id,
            "Tokio runs async tasks on a runtime with a work-stealing scheduler.",
            "memory",
            Some("test"),
            None,
            false,
            chrono::Utc::now().timestamp(),
        )
        .await;
    }
    common::create_page_fixture(db, title, AI_BODY, None, &SOURCES, "distilled").await
}

/// An AI-written page (version 1) that the person then adds one line to over
/// the app's save route (version 2).
async fn page_with_my_line(router: &common::AppRouter, db: &Arc<MemoryDB>) -> String {
    let id = ai_page(db, "Tokio Runtime").await;
    let (status, body) = call(
        router,
        Method::POST,
        &format!("/api/memory/{id}/update-page"),
        Some(json!({ "content": format!("{AI_BODY}\n\n{MY_LINE}") })),
        Caller::Person,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    id
}

async fn last_entry(db: &MemoryDB, id: &str) -> PageChangelogEntry {
    let entries: Vec<PageChangelogEntry> =
        serde_json::from_str(&db.get_page_changelog(id).await.unwrap()).unwrap();
    entries.into_iter().last().expect("a changelog entry")
}

async fn version_content(db: &MemoryDB, id: &str, version: i64) -> String {
    db.list_page_history(id, 100)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.version == version)
        .unwrap_or_else(|| panic!("no version {version}"))
        .content
}

async fn restore(
    router: &common::AppRouter,
    id: &str,
    body: Value,
    caller: Caller,
) -> (StatusCode, Value) {
    call(
        router,
        Method::POST,
        &format!("/api/pages/{id}/restore-version"),
        Some(body),
        caller,
    )
    .await
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn ux_who_2_a_person_asked_refresh_lands_and_restoring_the_earlier_version_undoes_it() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let (router, _tmp, db) = common::test_app_no_gate().await;
    let id = page_with_my_line(&router, &db).await;
    let mine = db.get_page(&id).await.unwrap().unwrap();
    let asked = format!("{AI_BODY}\n\nI prefer the multi-thread runtime now.");

    // The person asked for it in the conversation: the change lands on their
    // sentence, and history keeps their words.
    let (status, body) = call(
        &router,
        Method::PUT,
        &format!("/api/pages/{id}"),
        Some(json!({
            "content": asked,
            "source_memory_ids": SOURCES,
            "expected_version": mine.version,
            "person_asked": QUOTE,
        })),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let landed = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(landed.content, asked);
    let entry = last_entry(&db, &id).await;
    assert_eq!(entry.edited_by, "person_asked");
    assert_eq!(entry.person_asked.as_deref(), Some(QUOTE));

    // person_asked without the version read is refused, nothing written.
    let (status, body) = call(
        &router,
        Method::PUT,
        &format!("/api/pages/{id}"),
        Some(json!({
            "content": AI_BODY,
            "source_memory_ids": SOURCES,
            "person_asked": QUOTE,
        })),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(db.get_page(&id).await.unwrap().unwrap().content, asked);

    // Putting the person's own line back changes their sentence again, so the
    // restore needs their words too.
    let (status, body) = restore(
        &router,
        &id,
        json!({"version": mine.version, "expected_version": landed.version}),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "restore_needs_person_asked", "{body}");
    assert_eq!(db.get_page(&id).await.unwrap().unwrap().content, asked);

    let undo = "改回去，我還是比較喜歡 current-thread";
    let (status, body) = restore(
        &router,
        &id,
        json!({
            "version": mine.version,
            "expected_version": landed.version,
            "person_asked": undo,
        }),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let restored: RestorePageVersionResponse = serde_json::from_value(body).unwrap();
    assert_eq!(restored.restored_from, mine.version);
    let after = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(after.content, mine.content, "version 2 is back");
    assert!(after.version > landed.version, "as a new version");
    let entry = last_entry(&db, &id).await;
    assert_eq!(entry.restored_from, Some(mine.version));
    assert_eq!(entry.person_asked.as_deref(), Some(undo));
}

#[tokio::test]
async fn space_scoped_restore_card_keeps_the_original_writer() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let (router, tmp, db) = common::test_app_no_gate().await;
    db.create_space("work", None, false).await.unwrap();
    let id = page_with_my_line(&router, &db).await;
    let before = db.get_page(&id).await.unwrap().unwrap();
    db.update_page_content(&id, "The runtime has changed.", &SOURCES, "agent_refresh")
        .await
        .unwrap();
    let conn = libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
        .build()
        .await
        .unwrap()
        .connect()
        .unwrap();
    // Only the page moves: a caller held to "work" can read none of its sources,
    // so the card brings no links back.
    conn.execute(
        "UPDATE pages SET space = ?2, workspace = ?2 WHERE id = ?1",
        libsql::params![id.as_str(), "work"],
    )
    .await
    .unwrap();
    db.set_page_review_required(&id, true).await.unwrap();
    let now = db.get_page(&id).await.unwrap().unwrap();
    let request = json!({"version": before.version, "expected_version": now.version, "person_asked": "Undo that"});
    let (status, body) = restore(&router, &id, request, Caller::AgentInSpace("work")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let card = body["write"]["revision_card_id"].as_str().expect("a card");
    let path = format!("/api/memory/revision/{card}/accept");
    let (status, body) = call(
        &router,
        Method::POST,
        &path,
        Some(json!({})),
        Caller::Person,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let restored = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(restored.content, before.content);
    let rows = wenlan_core::sentences::page_authorship(&db, &restored)
        .await
        .unwrap();
    use wenlan_types::authorship::SentenceAuthor::{Ai, Person};
    let writers: Vec<_> = rows.iter().map(|row| row.author).collect();
    assert_eq!(writers, [Ai, Ai, Person], "{rows:?}");
}

/// The AI changed its own sentence and the person had an AI tool undo it, on
/// a page that is locked too, where the undo is a card they accept.
#[tokio::test]
async fn ux_who_2_an_undo_leaves_every_sentence_with_its_writer() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    for locked in [false, true] {
        let (router, _tmp, db) = common::test_app_no_gate().await;
        let id = page_with_my_line(&router, &db).await;
        let mine = db.get_page(&id).await.unwrap().unwrap();
        let writers = || async {
            let view = wenlan_core::sentences::page_sentences(&db, &id)
                .await
                .unwrap();
            let row = |s: wenlan_types::authorship::PageSentence| (s.text, s.author, s.protected);
            view.sentences.into_iter().map(row).collect::<Vec<_>>()
        };
        let before = writers().await;
        db.update_page_content(
            &id,
            &mine.content.replacen("Tokio", "The Tokio runtime", 1),
            &SOURCES,
            "agent_refresh",
        )
        .await
        .unwrap();
        db.set_page_review_required(&id, locked).await.unwrap();
        let now = db.get_page(&id).await.unwrap().unwrap();
        assert_ne!(now.content, mine.content);
        let request = json!({
            "version": mine.version,
            "expected_version": now.version,
            "person_asked": "Undo that",
        });
        let (status, body) = restore(&router, &id, request, Caller::Agent).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if locked {
            let card = body["write"]["revision_card_id"].as_str().expect("a card");
            let path = format!("/api/memory/revision/{card}/accept");
            let (status, body) = call(
                &router,
                Method::POST,
                &path,
                Some(json!({})),
                Caller::Person,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            db.set_page_review_required(&id, false).await.unwrap();
        }
        let after = db.get_page(&id).await.unwrap().unwrap();
        assert_eq!(after.content, mine.content, "locked: {locked}");
        assert_eq!(writers().await, before, "locked: {locked}");
    }
    for locked in [false, true] {
        let (router, _tmp, db) = common::test_app_no_gate().await;
        let id = page_with_my_line(&router, &db).await;
        let before = db.get_page(&id).await.unwrap().unwrap();
        db.update_page_content(
            &id,
            &before.content.replace(MY_LINE, "A different sentence."),
            &SOURCES,
            "manual_edit",
        )
        .await
        .unwrap();
        db.set_page_review_required(&id, locked).await.unwrap();
        let now = db.get_page(&id).await.unwrap().unwrap();
        let (status, body) = restore(
            &router,
            &id,
            json!({"version": before.version, "expected_version": now.version}),
            Caller::Person,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let after = db.get_page(&id).await.unwrap().unwrap();
        if locked {
            assert_eq!(after.content, now.content, "{body}");
            assert!(body["write"]["revision_card_id"].is_string(), "{body}");
        } else {
            assert_eq!(after.content, before.content, "{body}");
        }
    }
}

#[tokio::test]
async fn ux_ask_9_a_change_is_told_until_a_card_showed_it() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let (router, _tmp, db) = common::test_app_no_gate().await;
    let untold = || async {
        let uri = "/api/changes/untold";
        let (status, body) = call(&router, Method::GET, uri, None, Caller::LocalMcp).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_value::<wenlan_types::untold::UntoldChanges>(body).unwrap()
    };
    let told = |shown: Value| {
        let router = &router;
        async move {
            let uri = "/api/changes/told";
            let (status, body) =
                call(router, Method::POST, uri, Some(shown), Caller::LocalMcp).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    };

    let id = page_with_my_line(&router, &db).await;
    assert!(untold().await.pages.is_empty(), "nothing on the first day");

    // The page itself was told already.
    let now = chrono::Utc::now().timestamp();
    let first = wenlan_types::undo::undo_code("page", &id, 1);
    let earlier = json!({"until": now - 100, "codes": {first: now}}).to_string();
    db.set_app_metadata("changes_told", &earlier).await.unwrap();
    let mine = db.get_page(&id).await.unwrap().unwrap();
    let changed = mine.content.replace("work-stealing", "fair");
    let (status, body) = call(
        &router,
        Method::PUT,
        &format!("/api/pages/{id}"),
        Some(json!({
            "content": changed,
            "source_memory_ids": SOURCES,
            "expected_version": mine.version,
        })),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let first = untold().await;
    let [page] = first.pages.as_slice() else {
        panic!("one line for the page: {first:?}");
    };
    assert_eq!(page.title, "Tokio Runtime");
    assert_eq!(
        (page.version, page.back_to),
        (mine.version + 1, Some(mine.version))
    );
    assert_eq!(page.text.as_ref().unwrap().count, 1, "{page:?}");
    assert_eq!(untold().await.pages, first.pages, "asking tells nothing");

    // Only the AI tool on this computer reads or moves it.
    for (method, uri) in [
        (Method::GET, "/api/changes/untold"),
        (Method::POST, "/api/changes/told"),
    ] {
        for caller in [Caller::Agent, Caller::ClaimsLocalMcp] {
            let body = (method == Method::POST).then(|| json!({}));
            let (status, _) = call(&router, method.clone(), uri, body, caller).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}");
        }
    }

    // A rule the person asked to keep is no page news.
    let rule = json!({"text": "Keep releases on Tuesdays.", "every_space": true,
        "person_asked": "Save rule: Keep releases on Tuesdays."});
    let uri = "/api/skills/rules";
    let (status, body) = call(&router, Method::POST, uri, Some(rule), Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(untold().await.pages, first.pages);

    // A chat held to one Space hears of that Space, and ticks off no more.
    db.create_space("work", None, false).await.unwrap();
    let uri = "/api/changes/untold";
    let held = Caller::LocalMcpInSpace("work");
    let (status, body) = call(&router, Method::GET, uri, None, held).await;
    assert_eq!((status, &body), (StatusCode::OK, &json!({"pages": []})));
    told(json!({"codes": []})).await;
    assert_eq!(untold().await.pages, first.pages);

    told(json!({"codes": page.codes})).await;
    assert!(untold().await.pages.is_empty(), "its own chat showed it");

    db.set_app_metadata("changes_told", &earlier).await.unwrap();
    told(json!({"until": chrono::Utc::now().timestamp()})).await;
    assert!(untold().await.pages.is_empty(), "the list was shown");

    // In its own Space, a held chat hears of the page.
    db.set_app_metadata("changes_told", &earlier).await.unwrap();
    let uri = format!("/api/pages/{id}/space");
    let to = json!({"space": "work", "expected_version": page.version});
    let (status, body) = call(&router, Method::POST, &uri, Some(to), Caller::Person).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let uri = "/api/changes/untold";
    let (_, body) = call(&router, Method::GET, uri, None, held).await;
    assert_eq!(body["pages"][0]["title"], "Tokio Runtime", "{body}");
    assert!(body.get("until").is_none(), "{body}");
}

#[tokio::test]
async fn ux_ask_6_a_page_an_ai_tool_archived_is_told_with_its_undo() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let (router, _tmp, db) = common::test_app_no_gate().await;
    let id = ai_page(&db, "Old plan").await;
    let now = chrono::Utc::now().timestamp();
    let first = wenlan_types::undo::undo_code("page", &id, 1);
    let earlier = json!({"until": now - 100, "codes": {first: now}}).to_string();
    db.set_app_metadata("changes_told", &earlier).await.unwrap();

    let uri = format!("/api/pages/{id}?added_version=1");
    let (status, body) = call(&router, Method::DELETE, &uri, None, Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let uri = "/api/changes/untold";
    let (_, body) = call(&router, Method::GET, uri, None, Caller::LocalMcp).await;
    let page = &body["pages"][0];
    assert_eq!(
        (&page["title"], &page["archived"], &page["version"]),
        (&json!("Old plan"), &json!(true), &json!(2)),
        "{body}"
    );
    let uri = format!("/api/pages/{id}/restore");
    let undo = json!({"expected_version": 2});
    let (status, body) = call(&router, Method::POST, &uri, Some(undo), Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let uri = "/api/changes/untold";
    let (_, body) = call(&router, Method::GET, uri, None, Caller::LocalMcp).await;
    assert_eq!(body["pages"], json!([]), "put back: {body}");
}

#[tokio::test]
async fn restore_version_puts_back_an_ai_only_change_and_refuses_what_it_should() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let (router, _tmp, db) = common::test_app_no_gate().await;
    let id = page_with_my_line(&router, &db).await;
    let mine = db.get_page(&id).await.unwrap().unwrap();

    // An AI-only change lands (the person's line is untouched).
    let ai_change = format!(
        "Tokio runs async tasks on a runtime.\n\n\
         The runtime uses a work-stealing scheduler across worker threads.\n\n{MY_LINE}"
    );
    let (status, body) = call(
        &router,
        Method::PUT,
        &format!("/api/pages/{id}"),
        Some(json!({
            "content": ai_change,
            "source_memory_ids": SOURCES,
            "summary": "Tokio spreads tasks across worker threads.",
            "expected_version": mine.version,
        })),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let changed = db.get_page(&id).await.unwrap().unwrap();
    assert!(changed.content.contains("across worker threads"));

    // Refusals change nothing.
    for (request, want_status, want_code) in [
        (
            json!({"version": mine.version, "expected_version": changed.version - 1}),
            StatusCode::CONFLICT,
            "restore_version_conflict",
        ),
        (
            json!({"version": 99, "expected_version": changed.version}),
            StatusCode::NOT_FOUND,
            "restore_version_unknown",
        ),
        (
            json!({"version": changed.version, "expected_version": changed.version}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "restore_version_current",
        ),
        (
            json!({"version": mine.version, "expected_version": changed.version, "person_asked": "  "}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "person_asked_invalid",
        ),
    ] {
        let (status, body) = restore(&router, &id, request.clone(), Caller::Agent).await;
        assert_eq!(status, want_status, "{request}: {body}");
        assert_eq!(code(&body), want_code, "{request}: {body}");
        assert_eq!(body["current_version"], json!(changed.version), "{body}");
        let now = db.get_page(&id).await.unwrap().unwrap();
        assert_eq!(
            (now.version, now.content.as_str()),
            (changed.version, changed.content.as_str())
        );
    }

    // Putting version 2 back touches only the AI's sentence: no words needed.
    let (status, body) = restore(
        &router,
        &id,
        json!({"version": mine.version, "expected_version": changed.version}),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let restored: RestorePageVersionResponse = serde_json::from_value(body).unwrap();
    assert_eq!(restored.restored_from, mine.version);
    let after = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(after.content, version_content(&db, &id, mine.version).await);
    // The summary of the undone rewrite stays, so the reply says so.
    assert!(
        restored
            .write
            .warnings
            .iter()
            .any(|warning| warning.contains("Tokio spreads tasks across worker threads.")),
        "{restored:?}"
    );
    assert_eq!(after.version, changed.version + 1);
    // What the warning asks for is saved, and the reply doesn't deny it.
    let (status, body) = call(
        &router,
        Method::PUT,
        &format!("/api/pages/{id}"),
        Some(json!({
            "content": after.content,
            "source_memory_ids": SOURCES,
            "summary": "Tokio runs tasks.",
            "expected_version": after.version,
        })),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["next_step"],
        wenlan_types::responses::ONLY_SUMMARY_SAVED
    );
    let after = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(after.summary.as_deref(), Some("Tokio runs tasks."));
    assert_eq!(after.version, changed.version + 1);
    let mut sources = after.source_memory_ids.clone();
    sources.sort();
    assert_eq!(sources, SOURCES.map(String::from).to_vec());
    let entry = last_entry(&db, &id).await;
    assert_eq!(entry.edited_by, "agent_refresh");
    assert_eq!(entry.restored_from, Some(mine.version));
    assert_eq!(entry.person_asked, None);

    // An archived page is refused.
    db.archive_page(&id).await.unwrap();
    let archived = db.get_page(&id).await.unwrap().unwrap();
    let (status, body) = restore(
        &router,
        &id,
        json!({"version": mine.version, "expected_version": archived.version}),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(code(&body), "restore_page_archived", "{body}");
}

#[tokio::test]
async fn restore_version_of_a_page_outside_the_callers_space_reads_as_missing() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let (router, _tmp, db) = common::test_app_no_gate().await;
    db.create_space("home", None, false).await.unwrap();
    db.create_space("work", None, false).await.unwrap();
    let work = common::create_page_fixture(
        &db,
        "Work Note",
        "A work fact.",
        Some("work"),
        &[],
        "authored",
    )
    .await;
    let page = db.get_page(&work).await.unwrap().unwrap();
    let request = json!({"version": 1, "expected_version": page.version});
    let (outside, outside_body) = restore(
        &router,
        &work,
        request.clone(),
        Caller::AgentInSpace("home"),
    )
    .await;
    let (missing, missing_body) = restore(
        &router,
        "page_does_not_exist",
        request,
        Caller::AgentInSpace("home"),
    )
    .await;
    assert_eq!(outside, StatusCode::NOT_FOUND, "{outside_body}");
    assert_eq!((outside, outside_body), (missing, missing_body));
    assert_eq!(
        db.get_page(&work).await.unwrap().unwrap().version,
        page.version
    );
}

/// UX-WHO-2 over HTTP: an AI tool's one-line change lands even though the page
/// also cites a source its Space can no longer read, because the sentence
/// citing it is left as it was. Changing that sentence is still refused.
#[tokio::test]
async fn a_change_lands_when_an_untouched_sentence_cites_an_unreadable_source() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let (router, tmp, db) = common::test_app_no_gate().await;
    db.create_space("work", None, false).await.unwrap();
    db.create_space("home", None, false).await.unwrap();
    let facts = [
        (
            "mem-cite-a",
            "Tokio runs async tasks on a work-stealing runtime scheduler.",
        ),
        (
            "mem-cite-b",
            "Interview notes say people forget the tags they invent.",
        ),
    ];
    let put = |id: &'static str, text: &'static str, space: &'static str| {
        let db = db.clone();
        async move {
            db.upsert_documents(vec![wenlan_core::sources::RawDocument {
                source: "memory".into(),
                source_id: id.into(),
                title: format!("title-{id}"),
                content: text.into(),
                source_agent: Some("test".into()),
                space: Some(space.into()),
                last_modified: chrono::Utc::now().timestamp(),
                ..Default::default()
            }])
            .await
            .unwrap();
        }
    };
    for (id, text) in facts {
        put(id, text, "work").await;
    }
    let sources: Vec<&str> = facts.iter().map(|(id, _)| *id).collect();
    let draft = format!("{}\n\n{}", facts[0].1, facts[1].1);
    let id = common::create_page_fixture(&db, "Notes", &draft, Some("work"), &sources, "distilled")
        .await;
    let cited = "Status: draft.\n\n\
        Tokio runs async tasks on a work-stealing runtime scheduler [1].\n\n\
        Interview notes say people forget the tags they invent [2].";
    let page = db.get_page(&id).await.unwrap().unwrap();
    let (status, body) = call(
        &router,
        Method::PUT,
        &format!("/api/pages/{id}"),
        Some(json!({
            "content": cited,
            "source_memory_ids": sources,
            "expected_version": page.version,
        })),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let before = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(before.citations.len(), 2, "{:?}", before.citations);

    // The second source moves to another Space: the page's Space cannot read it.
    put(facts[1].0, facts[1].1, "home").await;
    // Old pages can list their sources in another order than their text
    // numbers them. An AI tool sends that list back as it read it.
    let sources: Vec<&str> = sources.into_iter().rev().collect();
    libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
        .build()
        .await
        .unwrap()
        .connect()
        .unwrap()
        .execute(
            "UPDATE pages SET source_memory_ids = ?1 WHERE id = ?2",
            libsql::params![json!(sources).to_string(), id.clone()],
        )
        .await
        .unwrap();
    let moved = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(moved.source_memory_ids, sources);

    let asked = cited.replace("Status: draft.", "Status: replaced by the new page.");
    let uri = format!("/api/pages/{id}");
    let write = |content: String, caller: Caller| {
        let request = json!({
            "content": content,
            "source_memory_ids": sources,
            "expected_version": before.version,
        });
        call(&router, Method::PUT, &uri, Some(request), caller)
    };

    let reworded = asked.replace("forget the tags", "never use the tags");
    let (status, body) = write(reworded, Caller::AgentInSpace("work")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("positions=1 "), "{body}");
    assert_eq!(
        db.get_page(&id).await.unwrap().unwrap().version,
        before.version
    );

    let (status, body) = write(asked.clone(), Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let landed = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(landed.content, asked);
    assert_eq!(landed.source_memory_ids.len(), 2);
    assert_eq!(landed.citations.len(), 2);
    assert_eq!(landed.citations[1].locator, before.citations[1].locator);
    assert_eq!(landed.citations[1].status, moved.citations[1].status);
    assert_eq!(
        landed.citations[1].cited_digest,
        before.citations[1].cited_digest
    );
    assert_eq!(last_entry(&db, &id).await.edited_by, "agent_refresh");

    // On a locked page the same change waits, and lands when it is accepted,
    // also when no source is left that the page's Space can read.
    put(facts[0].0, facts[0].1, "home").await;
    assert!(db.set_page_review_required(&id, true).await.unwrap());
    let again = asked.replace("the new page.", "the newest page.\n\nOld notes follow.");
    let request = json!({
        "content": again,
        "source_memory_ids": landed.source_memory_ids,
        "expected_version": landed.version,
    });
    let (status, body) = call(&router, Method::PUT, &uri, Some(request), Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let card = body["revision_card_id"].as_str().expect("a card waits");
    let accept = format!("/api/memory/revision/{card}/accept");
    let (status, body) = call(&router, Method::POST, &accept, None, Caller::Person).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let accepted = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(accepted.content, again);
    assert_eq!(accepted.citations.len(), 2, "no source number is lost");
    assert_eq!(accepted.citations[0].locator, landed.citations[0].locator);
    assert_eq!(accepted.citations[1].locator, landed.citations[1].locator);
}

/// One subject each, so a citation that moved to another source cannot pass.
const NOTES: [(&str, &str); 4] = [
    (
        "mem_b",
        "Interview notes say people forget the tags they invent.",
    ),
    (
        "mem_a",
        "Tokio runs async tasks on a work-stealing runtime scheduler.",
    ),
    (
        "mem_c",
        "Bakers proof sourdough overnight inside cold refrigerators.",
    ),
    (
        "mem_d",
        "Glaciers carve valleys while moving slowly downhill.",
    ),
];
/// What an AI tool writes when it leaves out the two it cannot read.
const SHORTER: &str = "Tokio runs async tasks on a work-stealing runtime scheduler [1].\n\n\
                       Glaciers carve valleys while moving slowly downhill [2].";

/// A page in no Space that cites four sources, two of which then sit in other
/// Spaces, as recall over the whole library lets an AI tool write it.
struct SpreadPage {
    router: common::AppRouter,
    db: Arc<MemoryDB>,
    conn: libsql::Connection,
    id: String,
    full: String,
    full_version: i64,
    _tmp: tempfile::TempDir,
}

impl SpreadPage {
    async fn new() -> Self {
        let (router, tmp, db) = common::test_app_no_gate().await;
        db.create_space("work", None, false).await.unwrap();
        db.create_space("home", None, false).await.unwrap();
        for (id, text) in NOTES.into_iter().chain([(
            "mem_stranger",
            "Violins need rosin so the bow grips each string.",
        )]) {
            let now = chrono::Utc::now().timestamp();
            common::insert_memory(&db, id, text, "memory", Some("test"), None, false, now).await;
        }
        let ids = NOTES.map(|(id, _)| id);
        let plain = NOTES.map(|(_, text)| text).join("\n\n");
        let id = common::create_page_fixture(&db, "Notes", &plain, None, &ids, "distilled").await;
        let conn = libsql::Builder::new_local(tmp.path().join("origin_memory.db"))
            .build()
            .await
            .unwrap()
            .connect()
            .unwrap();
        let mut page = Self {
            router,
            db,
            conn,
            id,
            full: String::new(),
            full_version: 0,
            _tmp: tmp,
        };
        let cited: Vec<String> = NOTES
            .iter()
            .enumerate()
            .map(|(i, (_, text))| format!("{} [{}].", text.trim_end_matches('.'), i + 1))
            .collect();
        let (status, body) = page
            .write(&cited.join("\n\n"), &ids, None, Caller::Agent)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let now = page.now().await;
        (page.full, page.full_version) = (now.content, now.version);
        for (id, space) in [
            ("mem_b", "home"),
            ("mem_c", "work"),
            ("mem_stranger", "home"),
        ] {
            page.sql(
                "UPDATE memories SET space = ?2 WHERE source_id = ?1",
                id,
                space,
            )
            .await;
        }
        page
    }

    async fn sql(&self, query: &str, id: &str, value: &str) {
        let changed = self
            .conn
            .execute(query, libsql::params![id, value])
            .await
            .unwrap();
        assert!(changed > 0, "{query}");
    }

    async fn now(&self) -> wenlan_types::pages::Page {
        self.db.get_page(&self.id).await.unwrap().unwrap()
    }

    /// An AI tool's write on the version the page has now.
    async fn write(
        &self,
        content: &str,
        ids: &[&str],
        asked: Option<&str>,
        caller: Caller,
    ) -> (StatusCode, Value) {
        let mut body = json!({
            "content": content,
            "source_memory_ids": ids,
            "expected_version": self.now().await.version,
        });
        if let Some(asked) = asked {
            body["person_asked"] = json!(asked);
        }
        let uri = format!("/api/pages/{}", self.id);
        call(&self.router, Method::PUT, &uri, Some(body), caller).await
    }

    /// The page as the bug left it: shorter text, and only the two sources
    /// its Space can read.
    async fn lose_links(&self) {
        let (status, body) = self
            .write(SHORTER, &["mem_a", "mem_d"], Some(QUOTE), Caller::Agent)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(self.now().await.source_memory_ids, ["mem_a", "mem_d"]);
        assert!(body["warnings"][0]
            .as_str()
            .is_some_and(|w| w.starts_with("2 source(s)") && w.contains("came off")));
    }

    async fn restore_in_app(&self, caller: Caller) -> (StatusCode, Value) {
        call(
            &self.router,
            Method::POST,
            &format!("/api/memory/{}/update-page", self.id),
            Some(json!({
                "content": self.full,
                "source_memory_ids": [],
                "expected_version": self.now().await.version,
                "restored_from": self.full_version,
            })),
            caller,
        )
        .await
    }
}

/// `[n]` and the source it points to, in reading order.
fn numbers(page: &wenlan_types::pages::Page) -> Vec<(u32, &str)> {
    page.citations
        .iter()
        .map(|c| (c.marker, c.locator.as_str()))
        .collect()
}

#[tokio::test]
async fn an_ai_write_keeps_the_links_it_could_not_read_and_a_person_asked_one_takes_them_off() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let page = SpreadPage::new().await;

    let (status, body) = page
        .write(SHORTER, &["mem_a", "mem_d"], None, Caller::Agent)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let now = page.now().await;
    assert_eq!(
        now.source_memory_ids,
        ["mem_a", "mem_d", "mem_b", "mem_c"],
        "kept links go last, so no number moves"
    );
    assert_eq!(numbers(&now), [(1, "mem_a"), (2, "mem_d")]);
    let warnings = body["warnings"].to_string();
    assert!(
        warnings.contains("2 source(s) this write left out stay"),
        "{warnings}"
    );
    for private in ["mem_b", "mem_c", "home", "work", "Interview", "Bakers"] {
        assert!(!warnings.contains(private), "{warnings}");
    }

    // One the page's Space can read is still the AI tool's to drop.
    let only_first = "Tokio runs async tasks on a work-stealing runtime scheduler [1].";
    let (status, body) = page
        .write(only_first, &["mem_a"], None, Caller::Agent)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        page.now().await.source_memory_ids,
        ["mem_a", "mem_b", "mem_c"]
    );

    let (status, body) = page
        .write(only_first, &["mem_a", "mem_b"], Some(QUOTE), Caller::Agent)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(page.now().await.source_memory_ids, ["mem_a", "mem_b"]);
}

#[tokio::test]
async fn restoring_in_the_app_brings_back_links_and_numbers_point_where_they_did() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let page = SpreadPage::new().await;
    page.lose_links().await;
    // What the numbers pointed to is kept wherever the page is moved.
    page.sql(
        "UPDATE pages SET space = ?2, workspace = ?2 WHERE id = ?1",
        &page.id,
        "work",
    )
    .await;

    let (status, body) = page.restore_in_app(Caller::Person).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let now = page.now().await;
    assert_eq!(now.content, page.full);
    assert_eq!(now.source_memory_ids, NOTES.map(|(id, _)| id));
    assert_eq!(
        numbers(&now),
        [(1, "mem_b"), (2, "mem_a"), (3, "mem_c"), (4, "mem_d")]
    );
}

#[tokio::test]
async fn restoring_from_an_ai_tool_brings_back_links_but_not_a_forgotten_source() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let page = SpreadPage::new().await;
    page.lose_links().await;
    page.db
        .forget_memory("mem_b", "test", "test")
        .await
        .unwrap();

    let request = json!({
        "version": page.full_version,
        "expected_version": page.now().await.version,
        "person_asked": QUOTE,
    });
    let (status, body) = restore(&page.router, &page.id, request, Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let now = page.now().await;
    assert_eq!(now.content, page.full);
    assert_eq!(now.source_memory_ids, ["mem_a", "mem_c", "mem_d"]);
    assert_eq!(
        numbers(&now),
        [(1, "mem_b"), (2, "mem_a"), (3, "mem_c"), (4, "mem_d")],
        "the numbers after the forgotten source must not move"
    );
    assert!(now.citations[0].historical && !now.citations[1].historical);

    // Nor does it come back when a write names it.
    let (status, body) = page
        .write(&page.full, &NOTES.map(|(id, _)| id), None, Caller::Agent)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
}

/// A locked page: the restore waits as a card, a source is forgotten and the
/// page moves meanwhile, and accepting it still points every number right.
#[tokio::test]
async fn accepting_a_restore_card_brings_back_links_but_not_one_forgotten_since() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    for added in ["", "\n\nOne line of mine."] {
        let page = SpreadPage::new().await;
        page.lose_links().await;
        page.db
            .set_page_review_required(&page.id, true)
            .await
            .unwrap();
        let request = json!({
            "version": page.full_version,
            "expected_version": page.now().await.version,
            "person_asked": QUOTE,
        });
        let (status, body) = restore(&page.router, &page.id, request, Caller::Agent).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let card = body["write"]["revision_card_id"]
            .as_str()
            .expect("a card")
            .to_string();
        assert_eq!(page.now().await.source_memory_ids, ["mem_a", "mem_d"]);

        page.db
            .forget_memory("mem_b", "test", "test")
            .await
            .unwrap();
        let text = format!("{}{added}", page.full);
        let edit = if added.is_empty() {
            json!({})
        } else {
            json!({"content": text, "expected_content": page.full})
        };
        let (status, body) = call(
            &page.router,
            Method::POST,
            &format!("/api/memory/revision/{card}/accept"),
            Some(edit),
            Caller::Person,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let now = page.now().await;
        assert_eq!(now.content, text);
        assert_eq!(now.source_memory_ids, ["mem_a", "mem_c", "mem_d"]);
        assert_eq!(
            numbers(&now),
            [(1, "mem_b"), (2, "mem_a"), (3, "mem_c"), (4, "mem_d")]
        );
        assert!(now.citations[0].historical);
    }
}

#[tokio::test]
async fn a_page_links_again_only_a_source_it_once_had() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let page = SpreadPage::new().await;
    page.lose_links().await;

    let never_had = ["mem_a", "mem_d", "mem_stranger"];
    let (status, body) = page.write(SHORTER, &never_had, None, Caller::Agent).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // A changed sentence may not cite one nobody could check it against.
    let again = ["mem_a", "mem_d", "mem_b", "mem_c"];
    let citing =
        format!("{SHORTER}\n\nInterview notes say people forget the tags they invent [3].");
    let (status, body) = page.write(&citing, &again, None, Caller::Agent).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (status, body) = page.write(SHORTER, &again, None, Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let now = page.now().await;
    assert_eq!(now.source_memory_ids, again);
    assert_eq!(now.content, SHORTER);
    assert_eq!(numbers(&now), [(1, "mem_a"), (2, "mem_d")]);
}

/// UX-WHO-2: a wrong sentence can be put right though its source sits in
/// another Space, by a tool that reaches the whole library.
#[tokio::test]
async fn an_ai_write_corrects_a_sentence_whose_source_is_in_another_space() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let page = SpreadPage::new().await;
    let ids = NOTES.map(|(id, _)| id);
    let corrected = page.full.replace("people forget", "that people forget");
    assert_ne!(corrected, page.full);
    let (status, body) = page.write(&corrected, &ids, None, Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let now = page.now().await;
    assert_eq!(now.content, corrected);
    assert_eq!(now.source_memory_ids, ids);
    assert_eq!(
        numbers(&now),
        [(1, "mem_b"), (2, "mem_a"), (3, "mem_c"), (4, "mem_d")]
    );

    assert!(now.citations[0].historical && now.citations[0].status == "unevaluated");
    let summary = body["citations"].as_str().unwrap();
    assert!(
        summary.starts_with(
            "2 share words with their source, 0 not confirmed by it, 2 not checked yet"
        ),
        "{summary}"
    );

    let refused = |(status, body): (StatusCode, Value), why: &str| {
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(body["error"].as_str().unwrap().starts_with(why), "{body}");
    };
    // What that source does not say, one the page never had, and any
    // correction once someone else may read the page.
    let invented = page.full.replace(
        "Interview notes say people forget the tags they invent",
        "Violins need rosin so the bow grips each string",
    );
    refused(
        page.write(&invented, &ids, None, Caller::Agent).await,
        "citations_unsupported",
    );
    let mut more = ids.to_vec();
    more.push("mem_stranger");
    let added = format!("{corrected}\n\nViolins need rosin so the bow grips each string [5].");
    let unread = "source_read_refused: positions=";
    refused(page.write(&added, &more, None, Caller::Agent).await, unread);
    let settings = wenlan_core::shared_space::settings_path();
    let share = json!({ "member_id": "me", "member_name": "Me", "folder": "/nowhere" });
    page.sql(
        "UPDATE pages SET space = ?2, workspace = ?2 WHERE id = ?1",
        &page.id,
        "work",
    )
    .await;
    for shared in [
        json!({ "spaces": {}, "pages": { &page.id: share } }),
        json!({ "spaces": { "work": share } }),
    ] {
        std::fs::write(&settings, shared.to_string()).unwrap();
        refused(
            page.write(&page.full, &ids, None, Caller::Agent).await,
            unread,
        );
        std::fs::remove_file(&settings).unwrap();
    }
    // Two sources for one sentence, one of them the page's own: still shown
    // as not checked, in the reply as on the page.
    let both = corrected.replace("invent [1]", "invent [1][3]");
    let (status, body) = page.write(&both, &ids, None, Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let statuses = page.now().await.citations;
    let shared = statuses.iter().filter(|c| c.shares_words()).count();
    let summary = body["citations"].as_str().unwrap();
    assert!(
        summary.starts_with(&format!("{shared} share words with their source")),
        "{summary}"
    );
    assert!(!statuses[0].shares_words() && !statuses[1].shares_words());
    // Nor can a tool held to the page's Space.
    let locked = Caller::AgentInSpace("work");
    refused(page.write(&page.full, &ids, None, locked).await, unread);
    assert_eq!(page.now().await.content, both);
}

#[tokio::test]
async fn a_reader_held_to_one_space_learns_nothing_from_kept_or_restored_links() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let page = SpreadPage::new().await;
    page.sql(
        "UPDATE pages SET space = ?2, workspace = ?2 WHERE id = ?1",
        &page.id,
        "work",
    )
    .await;
    for id in ["mem_a", "mem_d"] {
        page.sql(
            "UPDATE memories SET space = ?2 WHERE source_id = ?1",
            id,
            "work",
        )
        .await;
    }
    let locked = Caller::AgentInSpace("work");
    let shorter_ids = ["mem_a", "mem_d", "mem_c"];
    let (status, body) = page.write(SHORTER, &shorter_ids, Some(QUOTE), locked).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // `mem_b` is alive in Home. Naming it, or restoring the version that had
    // it, reads the same to this caller as when it is gone for good.
    let mut answers = Vec::new();
    for gone in [false, true] {
        if gone {
            page.db.delete_memory_permanently("mem_b").await.unwrap();
        }
        let named = page
            .write(SHORTER, &["mem_a", "mem_d", "mem_b"], None, locked)
            .await;
        let request = json!({
            "version": page.full_version,
            "expected_version": page.now().await.version,
            "person_asked": QUOTE,
        });
        let restored = restore(&page.router, &page.id, request, locked).await;
        assert_eq!(named.0, StatusCode::UNPROCESSABLE_ENTITY, "{}", named.1);
        assert_eq!(
            restored.0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            restored.1
        );
        answers.push((named, restored));
    }
    assert_eq!(answers[0], answers[1]);

    // The person puts it all back; this caller still reads nothing of Home.
    let page = SpreadPage::new().await;
    page.lose_links().await;
    let lost = page.now().await;
    page.sql(
        "UPDATE pages SET space = ?2, workspace = ?2 WHERE id = ?1",
        &page.id,
        "work",
    )
    .await;
    assert_eq!(page.restore_in_app(Caller::Person).await.0, StatusCode::OK);
    let uri = format!("/api/pages/{}/sources", page.id);
    let (status, body) = call(&page.router, Method::GET, &uri, None, locked).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("Interview notes"), "{body}");

    // Its own restore takes no link off, not even one it cannot read, and the
    // app's route gives it no link back.
    for id in ["mem_a", "mem_d"] {
        page.sql(
            "UPDATE memories SET space = ?2 WHERE source_id = ?1",
            id,
            "work",
        )
        .await;
    }
    let before = page.now().await;
    let request = json!({
        "version": lost.version,
        "expected_version": before.version,
        "person_asked": QUOTE,
    });
    let (status, body) = restore(&page.router, &page.id, request, locked).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut kept = page.now().await.source_memory_ids;
    kept.sort();
    assert_eq!(kept, ["mem_a", "mem_b", "mem_c", "mem_d"]);

    let (status, body) = page
        .write(SHORTER, &["mem_a", "mem_d"], Some(QUOTE), Caller::Agent)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = page.restore_in_app(locked).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(page.now().await.source_memory_ids, ["mem_a", "mem_d"]);
}

/// A card made before one of its sources was deleted is outdated: accepting it
/// says so and clears it, instead of failing the same way every time.
#[tokio::test]
async fn accepting_a_card_whose_source_was_deleted_clears_it() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let page = SpreadPage::new().await;
    let now = page.now().await;
    let staged = wenlan_core::post_write::stage_page_revision_card(
        &page.db,
        &now,
        &format!("{}\n\nOne more line.", page.full),
        &now.source_memory_ids,
        page.db.get_page_source_revision(&page.id).await.unwrap(),
        "page_growth",
        None,
    )
    .await
    .unwrap();
    let card = staged.revision_card_id.unwrap();
    page.db.delete_memory_permanently("mem_b").await.unwrap();

    let accept = format!("/api/memory/revision/{card}/accept");
    let (status, body) = call(&page.router, Method::POST, &accept, None, Caller::Person).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body.to_string().contains("page_revision_outdated"),
        "{body}"
    );
    let (status, body) = call(&page.router, Method::POST, &accept, None, Caller::Person).await;
    assert_ne!(status, StatusCode::CONFLICT, "{body}");
}

/// The rewrite being undone followed a newer fact. The old words come back, as
/// asked, and the reply names the fact that replaced them; without one it says
/// nothing about facts.
#[tokio::test]
async fn restoring_a_version_names_the_newer_fact_its_text_misses() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let (router, _tmp, db) = common::test_app_no_gate().await;
    let id = page_with_my_line(&router, &db).await;
    let mine = db.get_page(&id).await.unwrap().unwrap();
    let rewrite = mine.content.replace("work-stealing", "single-threaded");
    let undo = |version, sources| {
        let (router, db, id, rewrite) = (&router, &db, &id, &rewrite);
        async move {
            let now = db.get_page(id).await.unwrap().unwrap();
            let (status, body) = call(
                router,
                Method::PUT,
                &format!("/api/pages/{id}"),
                Some(json!({
                    "content": rewrite,
                    "source_memory_ids": sources,
                    "expected_version": now.version,
                })),
                Caller::Agent,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let changed = db.get_page(id).await.unwrap().unwrap();
            let (status, body) = restore(
                router,
                id,
                json!({"version": version, "expected_version": changed.version}),
                Caller::Agent,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let restored: RestorePageVersionResponse = serde_json::from_value(body).unwrap();
            (restored.write.warnings.join("\n"), restored.write.next_step)
        }
    };
    let (quiet, next) = undo(mine.version, SOURCES.to_vec()).await;
    assert!(!quiet.contains("mem-restore"), "{quiet}");
    assert!(!next.contains("newer facts"), "{next}");
    // Replaced twice: the last one is what holds now.
    for (id, content, old) in [
        (
            "mem-restore-newer",
            "The runtime uses one thread.",
            SOURCES[0],
        ),
        (
            "mem-restore-newest",
            "The runtime uses a single-threaded scheduler.",
            "mem-restore-newer",
        ),
    ] {
        common::insert_memory(
            &db,
            id,
            content,
            "memory",
            Some("test"),
            Some(old),
            false,
            chrono::Utc::now().timestamp(),
        )
        .await;
    }
    // The second time the page no longer stands on the newer fact itself.
    for _ in 0..2 {
        let (told, next) = undo(mine.version, vec!["mem-restore-newest", SOURCES[1]]).await;
        assert!(
            told.contains("mem-restore-newest (\"The runtime uses a single-threaded scheduler.\")"),
            "{told}"
        );
        assert!(!told.contains("uses one thread"), "{told}");
        assert!(next.contains("newer facts"), "{next}");
    }
    // A forgotten fact is never quoted; the one before it is what is left.
    let (status, body) = call(
        &router,
        Method::DELETE,
        "/api/memory/delete/mem-restore-newest",
        None,
        Caller::Person,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (told, _) = undo(mine.version, SOURCES.to_vec()).await;
    assert!(!told.contains("single-threaded scheduler"), "{told}");
    assert!(told.contains("The runtime uses one thread."), "{told}");
    let after = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(after.content, version_content(&db, &id, mine.version).await);
}

/// The text was on the page before, so a source that does not back it marks
/// its citation and does not keep the page from going back.
#[tokio::test]
async fn restore_version_puts_back_text_its_sources_no_longer_back() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let (router, _tmp, db) = common::test_app_no_gate().await;
    page_with_my_line(&router, &db).await;
    // The page as a whole is about its sources; the cited line is not in them.
    let old = "Tokio runs async tasks on a runtime with a work-stealing scheduler.\n\n\
               The Tokio runtime schedules async tasks with a work-stealing scheduler.\n\n\
               Quarterly revenue tripled after the marketing launch [1].";
    let id =
        common::create_page_fixture(&db, "Tokio scheduler", old, None, &SOURCES, "distilled").await;
    let before = db.get_page(&id).await.unwrap().unwrap();
    let write = |content: &str| {
        json!({
            "content": content,
            "source_memory_ids": SOURCES,
            "expected_version": before.version,
        })
    };
    let uri = format!("/api/pages/{id}");
    let put = |body| call(&router, Method::PUT, &uri, Some(body), Caller::Agent);
    let (status, body) = put(write(&format!("{old} Again."))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = put(write(&old.replace(
        "Quarterly revenue tripled after the marketing launch",
        "Tokio runs async tasks on a runtime",
    )))
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // One of them has been replaced since, so it is no longer read at all.
    common::insert_memory(
        &db,
        "mem-restore-newer",
        "Tokio runs async tasks on several threads.",
        "memory",
        Some("test"),
        Some(SOURCES[0]),
        false,
        chrono::Utc::now().timestamp(),
    )
    .await;
    let changed = db.get_page(&id).await.unwrap().unwrap();
    let (status, body) = restore(
        &router,
        &id,
        json!({"version": before.version, "expected_version": changed.version}),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let after = db.get_page(&id).await.unwrap().unwrap();
    assert_eq!(after.content, old);
    assert!(after.citations.iter().all(|c| c.status != "verified"));

    // On a locked page it waits, also for a caller held to one Space, and
    // goes back when the person accepts it, as it is or adjusted.
    for adjusted in [None, Some(format!("{old}\n\nOne line of mine."))] {
        assert!(db.set_page_review_required(&id, false).await.unwrap());
        let after = db.get_page(&id).await.unwrap().unwrap();
        let (status, body) = call(
            &router,
            Method::PUT,
            &uri,
            Some(json!({
                "content": changed.content,
                "source_memory_ids": [SOURCES[1]],
                "expected_version": after.version,
                "person_asked": QUOTE,
            })),
            Caller::Agent,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(db.set_page_review_required(&id, true).await.unwrap());
        let now = db.get_page(&id).await.unwrap().unwrap();
        let (status, body) = restore(
            &router,
            &id,
            json!({
                "version": before.version,
                "expected_version": now.version,
                "person_asked": QUOTE,
            }),
            Caller::AgentInSpace("uncategorized"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let card = body["write"]["revision_card_id"].as_str().expect("a card");
        let accept = format!("/api/memory/revision/{card}/accept");
        let edit = adjusted
            .as_ref()
            .map(|text| json!({"content": text, "expected_content": old}));
        let (status, body) = call(&router, Method::POST, &accept, edit, Caller::Person).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let landed = db.get_page(&id).await.unwrap().unwrap();
        assert_eq!(landed.content, adjusted.as_deref().unwrap_or(old));
        assert!(landed.citations.iter().all(|c| c.status != "verified"));
    }
}

#[tokio::test]
async fn a_write_names_the_saved_links_its_source_list_leaves_out() {
    let _guard = data_dir_lock().lock().await;
    let _vault = ScratchVault::new();
    let (router, _tmp, db) = common::test_app_no_gate().await;
    for (url, title, space) in [
        ("https://a.example/cc0/", "CC0\nterms", "films"),
        ("https://a.example/江/(1)", "River poem", "films"),
        ("https://a.example/private", "Salary notes", "personal"),
    ] {
        db.create_space(space, None, false).await.ok();
        let (status, body) = call(
            &router,
            Method::POST,
            "/api/ingest/webpage",
            Some(json!({ "url": url, "title": title, "content": title, "space": space })),
            Caller::Agent,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let content = "Lake sound, [CC0](https://a.example/cc0/).\n\n\
        Poem: [text](https://a.example/%E6%B1%9F/(1)). Also https://a.example/private and \
        https://a.example/not-saved.";
    let warnings = |body: &Value| body["warnings"].as_array().cloned().unwrap_or_default();

    let (status, body) = call(
        &router,
        Method::POST,
        "/api/pages",
        Some(
            json!({ "title": "Materials", "content": content, "space": "films",
                     "source_memory_ids": [] }),
        ),
        Caller::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let found = warnings(&body);
    assert_eq!(found.len(), 1, "{body}");
    let found = found[0].as_str().unwrap();
    assert!(found.contains("2 saved source(s)"), "{found}");
    assert!(
        found.contains("\"CC0 terms\" (https://a.example/cc0/)"),
        "{found}"
    );
    assert!(
        found.contains("\"River poem\" (https://a.example/江/(1))"),
        "{found}"
    );
    // A source saved in another Space is not this page's to know about.
    assert!(
        !found.contains("private") && !found.contains("Salary"),
        "{found}"
    );

    // Nor is this Space's to a caller held to another one.
    let (status, elsewhere) = call(
        &router,
        Method::POST,
        "/api/pages",
        Some(
            json!({ "title": "Elsewhere", "content": content, "space": "films",
                     "source_memory_ids": [] }),
        ),
        Caller::AgentInSpace("personal"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{elsewhere}");
    assert!(warnings(&elsewhere).is_empty(), "{elsewhere}");

    let id = body["id"].as_str().unwrap().to_string();
    let refresh = |sources: Value, version: i64| json!({ "content": content, "source_memory_ids": sources, "expected_version": version });
    let version = db.get_page(&id).await.unwrap().unwrap().version;
    let uri = format!("/api/pages/{id}");
    let one = refresh(json!(["https://a.example/cc0/"]), version);
    let (status, body) = call(&router, Method::PUT, &uri, Some(one), Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let found = warnings(&body);
    assert_eq!(found.len(), 1, "{body}");
    assert!(!found[0].as_str().unwrap().contains("CC0 terms"), "{body}");

    let version = db.get_page(&id).await.unwrap().unwrap().version;
    let both = refresh(
        json!(["https://a.example/cc0/", "https://a.example/江/(1)"]),
        version,
    );
    let (status, body) = call(&router, Method::PUT, &uri, Some(both), Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(warnings(&body).is_empty(), "{body}");

    // On a locked page the text waits for the person, and the note says so.
    let page = db.get_page(&id).await.unwrap().unwrap();
    db.set_page_review_required(&id, true).await.unwrap();
    let reworded = json!({ "content": format!("New opening.\n\n{content}\n\nNew ending."),
        "source_memory_ids": ["https://a.example/cc0/"], "expected_version": page.version });
    let (status, body) = call(&router, Method::PUT, &uri, Some(reworded), Caller::Agent).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["gated"], true, "{body}");
    let found = warnings(&body);
    assert_eq!(found.len(), 1, "{body}");
    let found = found[0].as_str().unwrap();
    assert!(found.contains("wait until the person accepts"), "{found}");
}
