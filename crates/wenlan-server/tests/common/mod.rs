// SPDX-License-Identifier: Apache-2.0
//! Shared helpers for origin-server integration tests.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tokio::sync::RwLock;
use wenlan_core::db::MemoryDB;
use wenlan_core::events::NoopEmitter;
use wenlan_core::quality_gate::QualityGate;
use wenlan_core::sources::RawDocument;
pub use wenlan_server::router::{build_router, AppRouter};
use wenlan_server::state::ServerState;
use wenlan_types::requests::CreateConceptRequest;

/// Insert a page with a single wikilink reference whose target does not exist,
/// producing an orphan `page_links` row (`target_page_id IS NULL`).
///
/// The `[[orphan_label]]` syntax in content causes the PageWrite create path
/// (`create_page_fixture` below) to run `refresh_page_wikilinks`, which writes
/// a `page_links` row with `target_page_id = NULL` (orphan) because no page
/// with that title exists yet.
#[allow(dead_code)]
pub async fn insert_page_with_orphan_link(
    db: &Arc<MemoryDB>,
    page_id: &str,
    page_title: &str,
    orphan_label: &str,
) {
    let content = format!("References [[{orphan_label}]] in this page.");
    let created_id = create_page_fixture(db, page_title, &content, None, &[], "authored").await;
    assert!(
        !created_id.is_empty(),
        "page fixture should return a generated id for requested fixture id {page_id}"
    );
}

#[allow(dead_code)]
pub async fn create_page_fixture(
    db: &Arc<MemoryDB>,
    title: &str,
    content: &str,
    space: Option<&str>,
    source_ids: &[&str],
    creation_kind: &str,
) -> String {
    let req = CreateConceptRequest {
        title: title.to_string(),
        content: content.to_string(),
        summary: None,
        entity_id: None,
        space: (space.map(str::to_string)).into(),
        source_memory_ids: source_ids.iter().map(|id| (*id).to_string()).collect(),
        creation_kind: Some(creation_kind.to_string()),
        workspace: space.map(str::to_string),
    };
    let result = if creation_kind == "distilled" {
        wenlan_core::post_write::create_page_with_floor(
            db,
            req,
            "test",
            None,
            source_ids.len().max(1),
        )
        .await
    } else {
        wenlan_core::post_write::create_page(db, req, "test", None).await
    }
    .expect("page fixture must be created through PageWrite");
    db.set_page_review_status(&result.id, "confirmed")
        .await
        .expect("page fixture review status must be confirmed");
    result.id
}

/// Open a test database in `dir`, copied from one migrated, never-used
/// database that is built once per test run.
///
/// On an empty directory `MemoryDB::new` replays every migration, commit by
/// commit: hundreds of disk syncs, which is slow on a hosted Windows runner.
/// Tests that are about creating or upgrading a database keep calling
/// `MemoryDB::new` themselves.
#[allow(dead_code)]
pub async fn open_test_db(dir: &Path) -> MemoryDB {
    copy_migrated_db(dir).await;
    MemoryDB::new(dir, Arc::new(NoopEmitter))
        .await
        .expect("open the test database")
}

const DB_FILE: &str = "origin_memory.db";

/// Nextest runs each test in its own process, so the built database is shared
/// through `target/tmp`, under a file lock, and tagged with the run it belongs
/// to so that a later build never sees an older schema.
async fn copy_migrated_db(dir: &Path) {
    let cache = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    // A run from a nextest archive starts without this folder.
    std::fs::create_dir_all(&cache).expect("test database cache folder");
    let image = cache.join("migrated-test.db");
    let built_by = cache.join("migrated-test.run");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(cache.join("migrated-test.lock"))
        .expect("open the test database lock");
    lock.lock().expect("lock the test database");

    let run = test_run_id();
    if std::fs::read_to_string(&built_by).ok().as_deref() != Some(run) {
        let build = tempfile::tempdir_in(&cache).expect("test database build directory");
        drop(
            MemoryDB::new(build.path(), Arc::new(NoopEmitter))
                .await
                .expect("build the test database"),
        );
        // Closing checkpoints the write-ahead log into the main file.
        assert!(
            !build.path().join(format!("{DB_FILE}-wal")).exists(),
            "the built test database still has a write-ahead log"
        );
        // A run stopped halfway through the copy must not leave it named whole.
        std::fs::write(&built_by, "").expect("clear the test database run");
        std::fs::copy(build.path().join(DB_FILE), &image).expect("keep the test database");
        std::fs::write(&built_by, run).expect("record the test database run");
    }

    std::fs::create_dir_all(dir).expect("test database directory");
    std::fs::copy(&image, dir.join(DB_FILE)).expect("copy the test database");
}

/// Nextest gives every process of one run the same id. Under `cargo test` the
/// process is the run.
fn test_run_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("NEXTEST_RUN_ID").unwrap_or_else(|_| {
            let started = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after 1970");
            format!("{}-{}", std::process::id(), started.as_nanos())
        })
    })
}

/// Build a test app and return `(router, tmp, db_arc)`.
///
/// The caller binds `_tmp` to keep the `TempDir` alive for the test's
/// duration; it drops (and cleans up) when the test function returns.
#[allow(dead_code)]
pub async fn test_app() -> (AppRouter, tempfile::TempDir, Arc<MemoryDB>) {
    let dir = tempfile::tempdir().unwrap();
    let db = open_test_db(dir.path()).await;
    let db_arc = Arc::new(db);
    let state = ServerState {
        db: Some(db_arc.clone()),
        ..ServerState::default()
    }
    .with_page_root(dir.path().join("pages"));
    // These fixtures model a ready daemon with no pending repair recovery.
    state.maintenance_coordinator.finish_recovery();
    let router = build_router(Arc::new(RwLock::new(state)));
    (router, dir, db_arc)
}

/// Build a test app with the quality gate disabled.
///
/// Use this when the test needs to store memories through the HTTP API
/// (exercising the full store handler) but wants no gate noise at all —
/// e.g. no `near_duplicate` flag/warning on content that is intentionally
/// similar to an existing memory, such as when testing the
/// topic-match-protected path.
#[allow(dead_code)]
pub async fn test_app_no_gate() -> (AppRouter, tempfile::TempDir, Arc<MemoryDB>) {
    let dir = tempfile::tempdir().unwrap();
    let db = open_test_db(dir.path()).await;
    let db_arc = Arc::new(db);
    let gate_cfg = wenlan_core::tuning::GateConfig {
        enabled: false,
        ..Default::default()
    };
    let state = ServerState {
        db: Some(db_arc.clone()),
        quality_gate: QualityGate::new(gate_cfg),
        ..ServerState::default()
    }
    .with_page_root(dir.path().join("pages"));
    // These fixtures model a ready daemon with no pending repair recovery.
    state.maintenance_coordinator.finish_recovery();
    let router = build_router(Arc::new(RwLock::new(state)));
    (router, dir, db_arc)
}

/// Build a quality-gate-disabled test app with an isolated Page projection root.
#[allow(dead_code)]
pub async fn test_app_no_gate_with_page_root() -> (AppRouter, tempfile::TempDir, Arc<MemoryDB>) {
    let dir = tempfile::tempdir().unwrap();
    let db = open_test_db(dir.path()).await;
    let db_arc = Arc::new(db);
    let gate_cfg = wenlan_core::tuning::GateConfig {
        enabled: false,
        ..Default::default()
    };
    let state = ServerState {
        db: Some(db_arc.clone()),
        quality_gate: QualityGate::new(gate_cfg),
        ..ServerState::default()
    }
    .with_page_root(dir.path().join("pages"));
    // These fixtures model a ready daemon with no pending repair recovery.
    state.maintenance_coordinator.finish_recovery();
    let router = build_router(Arc::new(RwLock::new(state)));
    (router, dir, db_arc)
}

/// Count `agent_activity` rows matching both `action` and `agent_name`.
/// Used by curation mutate HTTP tests to verify activity logging without
/// requiring direct access to the private `conn` field.
#[allow(dead_code)]
pub async fn count_activity_for_action_and_agent(
    db: &Arc<MemoryDB>,
    action: &str,
    agent_name: &str,
) -> i64 {
    let rows = db
        .list_agent_activity(1000, Some(agent_name), None)
        .await
        .unwrap();
    rows.iter().filter(|r| r.action == action).count() as i64
}

/// Insert a memory row directly via `upsert_documents`.
///
/// Matches the `insert_memory_for_test` helper used in `origin-core`'s DB
/// unit tests. All NOT NULL columns in `memories` are covered.
#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
pub async fn insert_memory(
    db: &Arc<MemoryDB>,
    source_id: &str,
    content: &str,
    source: &str,
    source_agent: Option<&str>,
    supersedes: Option<&str>,
    pending_revision: bool,
    last_modified: i64,
) {
    let doc = RawDocument {
        source: source.to_string(),
        source_id: source_id.to_string(),
        title: format!("title-{}", source_id),
        content: content.to_string(),
        source_agent: source_agent.map(|s| s.to_string()),
        supersedes: supersedes.map(|s| s.to_string()),
        pending_revision,
        last_modified,
        ..Default::default()
    };
    db.upsert_documents(vec![doc]).await.unwrap();
}

/// The person key every test in this process believes, set on first use.
/// A request that stands in for the app's person gesture sends it next to
/// the person marker (`wenlan_server::person_key`).
#[allow(dead_code)]
pub fn person_key() -> &'static str {
    test_person_key()
}

/// The same, for test files that do not use this module.
#[allow(dead_code)]
pub fn test_person_key() -> &'static str {
    const KEY: &str = "7e577e577e577e577e577e577e577e577e577e577e577e577e577e577e577e57";
    wenlan_server::person_key::install(wenlan_server::person_key::PersonKey::new(KEY.into()));
    KEY
}

/// A request the person makes from their own app.
#[allow(dead_code)]
pub fn person_request() -> axum::http::request::Builder {
    axum::http::Request::builder()
        .header(
            wenlan_types::requests::CALLER_HEADER,
            wenlan_types::requests::PERSON_CALLER_VALUE,
        )
        .header(wenlan_types::requests::PERSON_KEY_HEADER, person_key())
}
