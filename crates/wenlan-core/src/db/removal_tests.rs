use super::*;
use crate::db::tests::test_db;
use crate::db::{BasisWrite, UNFILED_SPACE_ID};
use crate::read_scope::ReadScope;
use crate::sources::RawDocument;
use std::collections::HashMap;

async fn part_fingerprint(db: &MemoryDB, id: &str) -> Option<String> {
    let conn = db.conn.lock().await;
    let mut rows = conn.query(
        "SELECT forgotten_part_fingerprint FROM agent_activity WHERE action = 'forget' AND memory_ids = ?1 ORDER BY id DESC LIMIT 1",
        libsql::params![id],
    ).await.unwrap();
    rows.next().await.unwrap().unwrap().get(0).unwrap()
}

#[tokio::test]
async fn ux_add_7_a_deleted_forgotten_note_part_stays_forgotten_when_pasted_back() {
    let (db, _dir) = test_db().await;
    let doc = |n, text: &str| RawDocument {
        source: "memory".into(),
        source_id: format!("vault::note::{n}"),
        title: "Note".into(),
        content: text.into(),
        ..Default::default()
    };
    let first = "The garden has apple trees and a stone wall.";
    let last = "The ferry leaves the harbour every morning.";
    db.upsert_note_parts(vec![doc(0, first), doc(1, last)], "vault::note::", true)
        .await
        .unwrap();
    let listed = || async {
        db.list_filtered_held_scoped(
            Some("memory"),
            None,
            &ReadScope::Global,
            None,
            false,
            None,
            50,
        )
        .await
        .unwrap()
        .iter()
        .any(|row| row.source_id == "vault::note::1")
    };
    assert!(listed().await);
    assert_eq!(
        db.forget_memory("vault::note::1", "person", "test")
            .await
            .unwrap(),
        ForgetOutcome::Forgotten
    );
    assert!(db
        .import_source_is_forgotten("vault::note::1")
        .await
        .unwrap());
    assert!(!listed().await);
    assert_eq!(part_fingerprint(&db, "vault::note::1").await, None);
    db.upsert_note_parts(vec![doc(0, first)], "vault::note::", true)
        .await
        .unwrap();
    assert!(part_fingerprint(&db, "vault::note::1").await.is_some());
    db.upsert_note_parts(vec![doc(0, first), doc(1, last)], "vault::note::", true)
        .await
        .unwrap();
    assert_eq!(part_fingerprint(&db, "vault::note::1").await, None);
    assert!(
        !listed().await,
        "pasted text must remain forgotten and unlisted"
    );
    assert!(db
        .restore_forgotten_memory("vault::note::1", "person")
        .await
        .unwrap());
    assert!(listed().await, "restore must bring the pasted part back");
}

#[tokio::test]
async fn ux_add_7_a_forgotten_part_is_scoped_to_its_note_and_cleared_while_absent() {
    for permanent in [false, true] {
        let (db, _dir) = test_db().await;
        let doc = |prefix: &str, n, text: &str| RawDocument {
            source: "memory".into(),
            source_id: format!("{prefix}{n}"),
            title: "Note".into(),
            content: text.into(),
            ..Default::default()
        };
        let prefix = "vault::note::";
        let other = "vault::other::";
        let first = "The garden has apple trees and a stone wall.";
        let last = "The ferry leaves the harbour every morning.";
        db.upsert_note_parts(
            vec![doc(prefix, 0, first), doc(prefix, 1, last)],
            prefix,
            true,
        )
        .await
        .unwrap();
        db.forget_memory("vault::note::1", "person", "test")
            .await
            .unwrap();
        assert_eq!(part_fingerprint(&db, "vault::note::1").await, None);
        db.upsert_note_parts(vec![doc(prefix, 0, first)], prefix, true)
            .await
            .unwrap();
        {
            let conn = db.conn.lock().await;
            let mut rows = conn
                .query(
                    "SELECT forgotten_part_fingerprint FROM agent_activity \
                     WHERE action = 'forget' AND memory_ids = ?1 ORDER BY id DESC LIMIT 1",
                    libsql::params!["vault::note::1"],
                )
                .await
                .unwrap();
            let fingerprint: String = rows.next().await.unwrap().unwrap().get(0).unwrap();
            assert_eq!(fingerprint.len(), 64);
            assert!(fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert!(
                !fingerprint.contains(last),
                "never store the forgotten text"
            );
        }
        db.upsert_note_parts(vec![doc(other, 0, last)], other, true)
            .await
            .unwrap();
        let listed = db
            .list_filtered_held_scoped(
                Some("memory"),
                None,
                &ReadScope::Global,
                None,
                false,
                None,
                50,
            )
            .await
            .unwrap();
        assert!(listed.iter().any(|row| row.source_id == "vault::other::0"));
        if permanent {
            db.delete_memory_permanently("vault::note::1")
                .await
                .unwrap();
        } else {
            assert!(!db
                .restore_forgotten_memory("vault::note::1", "person")
                .await
                .unwrap());
        }
        {
            let conn = db.conn.lock().await;
            let mut rows = conn
                .query(
                    "SELECT forgotten_part_fingerprint FROM agent_activity \
                     WHERE action = 'forget' AND memory_ids = ?1 ORDER BY id DESC LIMIT 1",
                    libsql::params!["vault::note::1"],
                )
                .await
                .unwrap();
            let fingerprint: Option<String> = rows.next().await.unwrap().unwrap().get(0).unwrap();
            assert!(fingerprint.as_deref().is_none_or(str::is_empty));
        }
        db.upsert_note_parts(
            vec![doc(prefix, 0, first), doc(prefix, 1, last)],
            prefix,
            true,
        )
        .await
        .unwrap();
        assert!(!db
            .import_source_is_forgotten("vault::note::1")
            .await
            .unwrap());
        let listed = db
            .list_filtered_held_scoped(
                Some("memory"),
                None,
                &ReadScope::Global,
                None,
                false,
                None,
                50,
            )
            .await
            .unwrap();
        assert!(listed.iter().any(|row| row.source_id == "vault::note::1"));
    }
}

const SOURCE_ID: &str = "mem-kestrel-forget";

#[tokio::test]
async fn forgotten_memory_leaves_cited_source_state() {
    let (db, _tmp) = test_db().await;
    let mut live = memory_doc();
    live.source_id = "mem-live-cited-state".into();
    live.content = "A live cited marker".into();
    db.upsert_documents(vec![memory_doc(), live]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
    }
    assert!(db.cited_source_state(SOURCE_ID).await.unwrap().is_none());
    let (_, text) = db
        .cited_source_state("mem-live-cited-state")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(text, "A live cited marker");
}

#[tokio::test]
async fn forgotten_memory_leaves_deterministic_repair_readers() {
    use crate::lint::{
        context::{CancellationToken, LintClock},
        runner::LintRunner,
    };
    use crate::repair::RepairArtifactStore;
    use wenlan_types::{
        lint::{LintProfile, LintQuery},
        repair::{RepairLintScope, RepairScope, RepairTarget, RepairWriter},
        repair_plan::RepairPlanRequest,
    };

    let (db, _tmp) = test_db().await;
    let mut forgotten = memory_doc();
    forgotten.source_id = "mem-forgotten-repair".into();
    forgotten.content = "quartzite forgotten repair marker".into();
    let mut live = memory_doc();
    live.source_id = "mem-live-repair".into();
    live.content = "live repair marker".into();
    db.upsert_documents(vec![forgotten, live]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET source_agent = ' ', supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params!["mem-forgotten-repair"],
        )
        .await
        .unwrap();
        conn.execute(
            "UPDATE memories SET source_agent = ' ' WHERE source_id = ?1",
            libsql::params!["mem-live-repair"],
        )
        .await
        .unwrap();
        for (id, error) in [
            ("mem-forgotten-repair", "quartzite forgotten repair marker"),
            ("mem-live-repair", "live repair marker"),
        ] {
            conn.execute(
                "INSERT OR REPLACE INTO enrichment_steps (source_id, step_name, status, error, updated_at) VALUES (?1, 'entity_extract', 'failed', ?2, 1)",
                libsql::params![id, error],
            )
            .await
            .unwrap();
        }
    }
    let snapshot = db.open_isolated_lint_snapshot_for_test().await.unwrap();
    for (id, expected) in [("mem-forgotten-repair", false), ("mem-live-repair", true)] {
        let target = RepairTarget::memory(id.into(), RepairScope::uncategorized()).unwrap();
        assert_eq!(
            crate::repair_plan::deterministic_target_still_actionable(
                &snapshot,
                &RepairLintScope::global(),
                None,
                &target,
                RepairWriter::NormalizeMemorySourceAgent,
            )
            .await
            .unwrap(),
            expected
        );
    }
    snapshot.finish().await.unwrap();
    let general = LintRunner::new(LintClock::fixed(), CancellationToken::new())
        .run(
            &db,
            &LintQuery::new(Some(LintProfile::General), None),
            None,
            false,
        )
        .await
        .unwrap();
    let repair_root = tempfile::TempDir::new().unwrap();
    let store = RepairArtifactStore::new(repair_root.path().to_path_buf());
    let plan = crate::repair_plan::prepare_repair_plan(
        &db,
        &store,
        RepairPlanRequest::try_new(RepairLintScope::global(), general, None).unwrap(),
        None,
        1_721_000_000,
    )
    .await
    .unwrap();
    let entries = format!("{:?}", plan.entries());
    assert!(!entries.contains("quartzite"));
    assert!(entries.contains("live repair marker"));
}

#[tokio::test]
async fn forgotten_memory_leaves_notes_citing_text() {
    let (db, _tmp) = test_db().await;
    let mut forgotten = memory_doc();
    forgotten.content = "kestrel link marker".into();
    let mut live = memory_doc();
    live.source_id = "mem-live-citing".into();
    live.content = "live link marker".into();
    db.upsert_documents(vec![forgotten, live]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
        for (page, source) in [
            ("citing-forgotten", SOURCE_ID),
            ("citing-live", "mem-live-citing"),
        ] {
            conn.execute(
                "INSERT INTO pages (id, title, summary, content, version, status, created_at, last_compiled, last_modified)
                 VALUES (?1, ?1, '', '', 1, 'active', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                libsql::params![page],
            ).await.unwrap();
            conn.execute(
                "INSERT INTO page_evidence (page_id, source_kind, locator, linked_at, link_reason) VALUES (?1, 'memory', ?2, 1, 'test')",
                libsql::params![page, source],
            ).await.unwrap();
        }
    }
    let rows = db
        .notes_citing_text_with(&["link marker".into()])
        .await
        .unwrap();
    assert!(rows.iter().all(|row| !row.3.contains("kestrel")));
    assert!(rows.iter().any(|row| row.3.contains("live link marker")));
}

#[tokio::test]
async fn forgotten_memory_leaves_type_readers() {
    let (db, _tmp) = test_db().await;
    let mut live = memory_doc();
    live.source_id = "mem-live-detail".into();
    live.title = "Live marker".into();
    live.content = "A live marker".into();
    db.upsert_documents(vec![memory_doc(), live]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET memory_type = 'preference' WHERE source_id IN (?1, ?2)",
            libsql::params![SOURCE_ID, "mem-live-detail"],
        )
        .await
        .unwrap();
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
    }
    let items = db
        .load_memories_by_type_scoped("preference", 50, &ReadScope::Global)
        .await
        .unwrap();
    assert!(items.iter().all(|item| item.source_id != SOURCE_ID));
    assert!(items.iter().any(|item| item.source_id == "mem-live-detail"));
}

/// Tidying retires rows the way forgetting does, but is no forgetting: the
/// next import of the same chat finds its messages and stores none again.
#[tokio::test]
async fn a_chat_tidied_away_is_not_imported_again() {
    use crate::chat_import::{bulk_ingest::bulk_import_conversations, types::*};
    let (db, _tmp) = test_db().await;
    let db = std::sync::Arc::new(db);
    let id = Vendor::Claude.build_source_id("c1");
    let chat = [ParsedConversation {
        external_id: "c1".into(),
        vendor: Vendor::Claude,
        title: Some("Test".into()),
        created_at: None,
        summary: None,
        messages: vec![ParsedMessage {
            role: MessageRole::Assistant,
            content: "first message".into(),
            created_at: None,
        }],
        artifacts: vec![],
    }];
    for stored in [1, 0] {
        let events = std::sync::Arc::new(crate::events::NoopEmitter);
        let result = bulk_import_conversations(db.clone(), &chat, events, "imp_test")
            .await
            .unwrap();
        assert_eq!(result.memories_stored, stored);
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![id.as_str()],
        )
        .await
        .unwrap();
    }
    assert_eq!(db.stored_rows(&id).await.unwrap().len(), 1);
}

/// Only 'evicted' means forgotten. A memory folded into another, or one that
/// carries 'archive' for another reason, still answers when asked for by id.
#[tokio::test]
async fn a_memory_marked_archive_is_not_taken_for_forgotten() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    let ids = [SOURCE_ID.to_string()];
    for (mode, shown) in [("archive", 1), ("evicted", 0)] {
        {
            let conn = db.conn.lock().await;
            conn.execute(
                "UPDATE memories SET supersede_mode = ?2, memory_type = 'fact' WHERE source_id = ?1",
                libsql::params![SOURCE_ID, mode],
            )
            .await
            .unwrap();
        }
        let scoped = db
            .get_memories_by_source_ids_scoped(&ids, &ReadScope::Global)
            .await
            .unwrap();
        assert_eq!(scoped.len(), shown, "scoped, {mode}");
        let unscoped = db.get_memories_by_source_ids(&ids).await.unwrap();
        assert_eq!(unscoped.len(), shown, "unscoped, {mode}");
    }
}

#[tokio::test]
async fn forgotten_memory_leaves_recent_activity_readers() {
    let (db, _tmp) = test_db().await;
    let mut live = memory_doc();
    live.source_id = "mem-live-activity".into();
    live.title = "Live activity".into();
    live.content = "A live activity marker".into();
    db.upsert_documents(vec![memory_doc(), live]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
        for (id, title, sources) in [
            (
                "page-forgotten",
                "kestrel page",
                format!("[\"{SOURCE_ID}\",\"mem-live-activity\"]"),
            ),
            (
                "page-live",
                "Live page",
                "[\"mem-live-activity\"]".to_string(),
            ),
        ] {
            conn.execute(
                "INSERT INTO pages (id, title, summary, content, source_memory_ids, version, status, created_at, last_compiled, last_modified)
                 VALUES (?1, ?2, ?2, 'content', ?3, 1, 'active', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                libsql::params![id, title, sources],
            ).await.unwrap();
        }
        for (query, ids) in [
            ("kestrel query", format!("{SOURCE_ID},mem-live-activity")),
            ("live query", "mem-live-activity".to_string()),
        ] {
            conn.execute(
                "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
                 VALUES (1, 'test', 'read', ?1, ?2, '')",
                libsql::params![ids, query],
            ).await.unwrap();
        }
    }
    let pages = db.list_recent_pages_with_badges(50, None).await.unwrap();
    assert!(pages.iter().any(|item| item.id == "page-forgotten"));
    assert!(pages.iter().any(|item| item.id == "page-live"));
    for events in [
        db.list_recent_retrievals(50).await.unwrap(),
        db.list_recent_retrievals_scoped(50, &ReadScope::Uncategorized)
            .await
            .unwrap(),
    ] {
        let event = events
            .iter()
            .find(|event| event.query.as_deref() == Some("kestrel query"))
            .unwrap();
        assert!(event.page_ids.iter().any(|id| id == "page-forgotten"));
        assert!(event
            .memory_snippets
            .iter()
            .all(|text| !text.to_lowercase().contains("kestrel")));
        assert!(events
            .iter()
            .any(|event| event.query.as_deref() == Some("live query")));
    }
}

#[tokio::test]
async fn forgotten_memory_leaves_reconcile_candidates() {
    let (db, _tmp) = test_db().await;
    let mut live = memory_doc();
    live.source_id = "mem-live-focus".into();
    live.content = "A live focus about a project".into();
    let mut candidate = memory_doc();
    candidate.source_id = "mem-live-candidate".into();
    candidate.content = "A live candidate about a project".into();
    db.upsert_documents(vec![memory_doc(), live, candidate])
        .await
        .unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
    }
    assert!(db
        .reconcile_candidates(SOURCE_ID, 0, None, false, 10, -1.0)
        .await
        .unwrap()
        .is_empty());
    let candidates = db
        .reconcile_candidates("mem-live-focus", 0, None, false, 10, -1.0)
        .await
        .unwrap();
    assert!(candidates
        .iter()
        .all(|item| !item.content.contains("kestrel")));
    assert!(candidates
        .iter()
        .any(|item| item.source_id == "mem-live-candidate"));
}

#[tokio::test]
async fn forgotten_memory_cannot_land_a_page_growth_write() {
    let (db, _tmp) = test_db().await;
    let mut live = memory_doc();
    live.source_id = "mem-live-growth".into();
    live.content = "A live page growth marker".into();
    db.upsert_documents(vec![memory_doc(), live]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
        for id in ["growth-forgotten", "growth-live"] {
            conn.execute(
                "INSERT INTO pages (id, title, content, source_memory_ids, version, status, created_at, last_compiled, last_modified)
                 VALUES (?1, 'Page', 'Before', '[]', 1, 'active', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                libsql::params![id],
            )
            .await
            .unwrap();
        }
    }
    for (id, source, content, expected) in [
        ("growth-forgotten", SOURCE_ID, "kestrel marker", false),
        ("growth-live", "mem-live-growth", "live marker", true),
    ] {
        let result = db
            .try_update_page_content(
                id,
                content,
                &[],
                "page_growth",
                false,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some((source, 1)),
                false,
                false,
                &BasisWrite::default(),
            )
            .await
            .unwrap();
        assert_eq!(result.is_some(), expected);
    }
}

#[tokio::test]
async fn forgotten_memory_leaves_enrichment_status() {
    let (db, _tmp) = test_db().await;
    let mut live = memory_doc();
    live.source_id = "mem-live-enrichment".into();
    db.upsert_documents(vec![memory_doc(), live]).await.unwrap();
    db.record_enrichment_step(SOURCE_ID, "test", "failed", Some("kestrel marker"))
        .await
        .unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
    }
    assert!(db
        .get_enrichment_status_scoped(SOURCE_ID, &ReadScope::Global)
        .await
        .unwrap()
        .is_none());
    assert!(db
        .get_enrichment_status_scoped("mem-live-enrichment", &ReadScope::Global)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn forgotten_memory_leaves_edge_grounding_candidates() {
    let (db, _tmp) = test_db().await;
    let mut forgotten = memory_doc();
    forgotten.space = Some("space_a".into());
    let mut live = forgotten.clone();
    live.source_id = "mem-live-edge".into();
    live.content = "A live project marker".into();
    db.upsert_documents(vec![forgotten, live]).await.unwrap();
    for (name, source, content) in [
        (
            "Kestrel",
            SOURCE_ID,
            "The Cedar project uses the amber kestrel marker for client reviews.",
        ),
        ("Live", "mem-live-edge", "A live project marker"),
    ] {
        let from = db
            .create_entity(name, "concept", Some("space_a"))
            .await
            .unwrap();
        let to = db
            .create_entity(&format!("{name} target"), "concept", Some("space_a"))
            .await
            .unwrap();
        db.create_relation_with_span(
            &from,
            &to,
            "related_to",
            Some("post_ingest"),
            None,
            None,
            Some(source),
            Some(content),
            Some(content),
            Some("test-model"),
            Some("test-prompt"),
        )
        .await
        .unwrap();
    }
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
    }
    let candidates = db.edge_grounding_candidates(0, 100).await.unwrap();
    assert!(candidates
        .iter()
        .all(|candidate| candidate.source_memory_id.as_deref() != Some(SOURCE_ID)));
    assert!(candidates.iter().all(|candidate| !candidate
        .mem_content
        .as_deref()
        .unwrap_or("")
        .contains("kestrel")));
    assert!(candidates
        .iter()
        .any(|candidate| candidate.mem_content.as_deref() == Some("A live project marker")));
}

#[tokio::test]
async fn forgotten_memory_leaves_novelty_readers() {
    let (db, _tmp) = test_db().await;
    let forgotten = memory_doc();
    let mut live = memory_doc();
    live.source_id = "mem-live-novelty".into();
    live.content = "A live memory about a different project".into();
    db.upsert_documents(vec![forgotten, live]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
    }
    let content = "The Cedar project uses the amber kestrel marker for client reviews.";
    let one = db.check_novelty(content, None).await.unwrap().unwrap();
    assert_eq!(one.0, "mem-live-novelty");
    let batch = db
        .check_novelty_batch(&[content.to_string()], &[None])
        .await
        .unwrap();
    assert_eq!(batch[0].as_ref().unwrap().0, "mem-live-novelty");
}

fn memory_doc() -> RawDocument {
    RawDocument {
        source: "memory".into(),
        source_id: SOURCE_ID.into(),
        title: "Kestrel marker".into(),
        content: "The Cedar project uses the amber kestrel marker for client reviews.".into(),
        last_modified: 1,
        metadata: HashMap::new(),
        source_agent: Some("claude-code".into()),
        confirmed: Some(true),
        ..Default::default()
    }
}

async fn modes(db: &MemoryDB) -> Vec<Option<String>> {
    let conn = db.conn.lock().await;
    let mut rows = conn
        .query(
            "SELECT supersede_mode FROM memories WHERE source = 'memory' AND source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.unwrap() {
        out.push(row.get::<Option<String>>(0).ok().flatten());
    }
    out
}

async fn found_by_search(db: &MemoryDB) -> bool {
    db.search_memory(
        "amber kestrel marker",
        20,
        None,
        &ReadScope::Global,
        None,
        None,
        None,
        None,
    )
    .await
    .unwrap()
    .iter()
    .any(|row| row.source_id == SOURCE_ID)
}

#[tokio::test]
async fn forgotten_memory_leaves_evaluation_readers() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    for visible in [true, false] {
        let checks = [
            db.get_all_source_memories_ordered()
                .await
                .unwrap()
                .iter()
                .any(|(_, text)| text.contains("kestrel marker")),
            db.fts_only_search("kestrel", 20, None)
                .await
                .unwrap()
                .iter()
                .any(|row| row.content.contains("kestrel marker")),
            db.naive_vector_search("kestrel marker", 20, None)
                .await
                .unwrap()
                .iter()
                .any(|row| row.content.contains("kestrel marker")),
        ];
        for found in checks {
            assert_eq!(found, visible);
        }
        if visible {
            let conn = db.conn.lock().await;
            conn.execute(
                "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
                libsql::params![SOURCE_ID],
            )
            .await
            .unwrap();
        }
    }
}

#[tokio::test]
async fn forgotten_memory_leaves_global_summary_buckets() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    let text = "amber kestrel marker";
    let embedding = db.embed_for_summary(text).unwrap();
    db.insert_summary_node("root", 1, None, "root", "root", &embedding, 0, 1, &[])
        .await
        .unwrap();
    db.insert_summary_node(
        "bucket",
        0,
        Some("bucket"),
        "Kestrel marker",
        text,
        &embedding,
        1,
        1,
        &[SOURCE_ID.to_string()],
    )
    .await
    .unwrap();
    for visible in [true, false] {
        let nodes = db.search_summary_nodes(text, 10).await.unwrap();
        assert_eq!(nodes.iter().any(|node| node.body.contains(text)), visible);
        if visible {
            let conn = db.conn.lock().await;
            conn.execute(
                "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
                libsql::params![SOURCE_ID],
            )
            .await
            .unwrap();
        }
    }
}

#[tokio::test]
async fn forgotten_memory_leaves_content_readers() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET memory_type = 'preference', stability = 'new', access_count = 1,
             session_id = 'kestrel-session' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO memories (id, content, source, source_id, title, chunk_index, last_modified, chunk_type, episode_of)
             VALUES ('kestrel-episode', 'quartz kestrel episode', 'episode', ?1, 'Kestrel', 0, 1, 'text', ?1)",
            libsql::params![SOURCE_ID],
        ).await.unwrap();
        conn.execute(
            "INSERT INTO agent_activity (timestamp, agent_name, action, memory_ids, query, detail)
             VALUES (1, 'test', 'read', ?1, '', '')",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
    }
    let ids = vec![SOURCE_ID.to_string()];
    for visible in [true, false] {
        let checks = [
            (
                "briefing",
                db.get_recent_memories_for_briefing(0, 50)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.title == "Kestrel marker"),
            ),
            (
                "scoped briefing",
                db.get_recent_memories_for_briefing_scoped(0, 50, &ReadScope::Uncategorized)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.title == "Kestrel marker"),
            ),
            (
                "narrative",
                db.get_memories_for_narrative(50)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.source_id == SOURCE_ID),
            ),
            (
                "narrative count",
                db.get_narrative_memory_count().await.unwrap() > 0,
            ),
            (
                "unlinked",
                db.get_unlinked_memories(50)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.0 == SOURCE_ID),
            ),
            (
                "recent batch",
                db.find_recent_batch("claude-code", 3_000_000_000, None)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.0 == SOURCE_ID),
            ),
            (
                "indexed files",
                db.list_indexed_files_scoped(&ReadScope::Global)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.source_id == SOURCE_ID),
            ),
            (
                "chunks",
                db.get_chunks_scoped(SOURCE_ID, &ReadScope::Global)
                    .await
                    .unwrap()
                    .is_some(),
            ),
            (
                "bulk",
                db.get_memories_by_source_ids(&ids)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.source_id == SOURCE_ID),
            ),
            (
                "source chunks",
                !db.get_memories_by_source_id("memory", SOURCE_ID)
                    .await
                    .unwrap()
                    .is_empty(),
            ),
            (
                "single chunk detail",
                db.get_memory_details("memory", SOURCE_ID, 0)
                    .await
                    .unwrap()
                    .is_some(),
            ),
            (
                "said anchor",
                db.memory_said_anchor(SOURCE_ID, &ReadScope::Global)
                    .await
                    .unwrap()
                    .is_some(),
            ),
            (
                "episode",
                db.search_episodes_scoped("quartz", 20, &ReadScope::Global)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.id == "kestrel-episode"),
            ),
            (
                "recent retrievals",
                db.list_recent_retrievals(50)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.memory_snippets.iter().any(|s| s == "Kestrel marker")),
            ),
            (
                "gate unlinked",
                db.unlinked_memories(50)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.0 == SOURCE_ID),
            ),
            (
                "confirmed type",
                db.get_memories_by_type_confirmed("preference", 0)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.title == "Kestrel marker"),
            ),
            (
                "same type",
                db.find_same_type_memories("other", "preference", None, 50)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.0 == SOURCE_ID),
            ),
            (
                "refresh source contents",
                db.get_refresh_source_contents_by_ids(&ids)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.0 == SOURCE_ID),
            ),
            (
                "scoped bulk",
                db.get_memories_by_source_ids_scoped(&ids, &ReadScope::Global)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.source_id == SOURCE_ID),
            ),
            (
                "tag inputs",
                db.get_tag_suggestion_inputs_scoped("memory", SOURCE_ID, &ReadScope::Global)
                    .await
                    .unwrap()
                    .is_some(),
            ),
            (
                "memory contents",
                !db.get_memory_contents(&ids).await.unwrap().is_empty(),
            ),
            (
                "resolution incoming",
                db.get_incoming_for_resolution(SOURCE_ID)
                    .await
                    .unwrap()
                    .is_some(),
            ),
            (
                "nurture cards",
                db.get_nurture_cards_scoped(50, &ReadScope::Global)
                    .await
                    .unwrap()
                    .iter()
                    .any(|r| r.source_id == SOURCE_ID),
            ),
            (
                "export labels",
                db.export_memory_texts(&ids)
                    .await
                    .unwrap()
                    .contains_key(SOURCE_ID),
            ),
            (
                "home top",
                db.get_home_stats()
                    .await
                    .unwrap()
                    .top_memories
                    .iter()
                    .any(|r| r.source_id == SOURCE_ID),
            ),
            (
                "scoped home top",
                db.get_home_stats_scoped(&ReadScope::Uncategorized)
                    .await
                    .unwrap()
                    .top_memories
                    .iter()
                    .any(|r| r.source_id == SOURCE_ID),
            ),
        ];
        for (reader, found) in checks {
            assert_eq!(found, visible, "{reader}");
        }
        // The detail page must still be able to offer Undo.
        assert!(db
            .get_memory_detail_scoped(SOURCE_ID, &ReadScope::Global)
            .await
            .unwrap()
            .is_some());
        if visible {
            db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
        }
    }
}

#[tokio::test]
async fn forgotten_memory_leaves_entity_readers() {
    let (db, _tmp) = test_db().await;
    let entity = db
        .create_entity("Kestrel topic", "topic", None)
        .await
        .unwrap();
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    db.link_memory_entities(SOURCE_ID, &[entity.as_str()])
        .await
        .unwrap();
    for visible in [true, false] {
        for scope in [ReadScope::Global, ReadScope::Uncategorized] {
            assert_eq!(
                db.get_memories_for_entities_scoped(std::slice::from_ref(&entity), 50, &scope)
                    .await
                    .unwrap()
                    .iter()
                    .any(|m| m.source_id == SOURCE_ID),
                visible
            );
            assert_eq!(
                db.get_knowledge_graph_scoped(&scope)
                    .await
                    .unwrap()
                    .memories
                    .iter()
                    .any(|m| m.source_id == SOURCE_ID),
                visible
            );
        }
        if visible {
            db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
        }
    }
}

#[tokio::test]
async fn archived_memory_keeps_its_episode() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'archive', memory_type = 'preference' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        ).await.unwrap();
        conn.execute(
            "INSERT INTO memories (id, content, source, source_id, title, chunk_index, last_modified, chunk_type, episode_of)
             VALUES ('archived-episode', 'quartz archive episode', 'episode', ?1, 'Kestrel', 0, 1, 'text', ?1)",
            libsql::params![SOURCE_ID],
        ).await.unwrap();
    }
    assert!(db
        .search_episodes_scoped("quartz", 20, &ReadScope::Global)
        .await
        .unwrap()
        .iter()
        .any(|r| r.id == "archived-episode"));
}

#[tokio::test]
async fn pending_revisions_hide_a_forgotten_target() {
    let (db, _tmp) = test_db().await;
    let mut revision = memory_doc();
    revision.source_id = "mem-kestrel-revision".into();
    db.upsert_documents(vec![memory_doc(), revision])
        .await
        .unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET pending_revision = 1, supersedes = ?1 WHERE source_id = ?2",
            libsql::params![SOURCE_ID, "mem-kestrel-revision"],
        )
        .await
        .unwrap();
    }
    for visible in [true, false] {
        assert_eq!(
            db.get_pending_revision_for(SOURCE_ID)
                .await
                .unwrap()
                .is_some(),
            visible
        );
        assert_eq!(
            db.get_pending_revision_for_scoped(SOURCE_ID, &ReadScope::Global)
                .await
                .unwrap()
                .is_some(),
            visible
        );
        assert_eq!(
            db.list_pending_revisions(50)
                .await
                .unwrap()
                .iter()
                .any(|r| r.revision_source_id == "mem-kestrel-revision"),
            visible
        );
        assert_eq!(
            db.list_pending_revisions_scoped(50, &ReadScope::Global)
                .await
                .unwrap()
                .iter()
                .any(|r| r.revision_source_id == "mem-kestrel-revision"),
            visible
        );
        if visible {
            db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
        }
    }
}

#[tokio::test]
async fn ux_who_7_forget_keeps_the_rows_and_restore_brings_the_memory_back() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    let before = modes(&db).await;
    assert!(!before.is_empty());
    assert!(found_by_search(&db).await);

    let outcome = db
        .forget_memory(SOURCE_ID, "claude-code", "forgot \"Kestrel marker\"")
        .await
        .unwrap();
    assert_eq!(outcome, ForgetOutcome::Forgotten);
    let forgotten = modes(&db).await;
    assert_eq!(forgotten.len(), before.len(), "forget must not delete rows");
    assert!(forgotten.iter().all(|m| m.as_deref() == Some("evicted")));
    assert!(
        !found_by_search(&db).await,
        "a forgotten memory leaves search"
    );

    assert_eq!(
        db.forget_memory(SOURCE_ID, "claude-code", "again")
            .await
            .unwrap(),
        ForgetOutcome::AlreadyForgotten
    );

    assert!(db
        .restore_forgotten_memory(SOURCE_ID, "person")
        .await
        .unwrap());
    assert_eq!(
        modes(&db).await,
        before,
        "restore puts back each row's mode"
    );
    assert!(found_by_search(&db).await);
    assert!(!db
        .restore_forgotten_memory(SOURCE_ID, "person")
        .await
        .unwrap());
}

#[tokio::test]
async fn ux_chat_29_undo_takes_back_one_forgetting_and_not_a_later_one() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    assert_eq!(db.forgotten_version(SOURCE_ID).await.unwrap(), None);
    db.forget_memory(SOURCE_ID, "codex", "one").await.unwrap();
    let first = db.forgotten_version(SOURCE_ID).await.unwrap();
    db.restore_forgotten_memory(SOURCE_ID, "person")
        .await
        .unwrap();
    db.forget_memory(SOURCE_ID, "codex", "two").await.unwrap();
    let second = db.forgotten_version(SOURCE_ID).await.unwrap();
    assert!(first.is_some() && first != second);

    let late = db.undo_forgetting(SOURCE_ID, "codex", first).await;
    assert!(matches!(late, Err(crate::error::WenlanError::Conflict(_))));
    assert!(!found_by_search(&db).await, "the later forgetting stays");
    assert!(db
        .undo_forgetting(SOURCE_ID, "codex", second)
        .await
        .unwrap());
    assert!(found_by_search(&db).await);
}

#[tokio::test]
async fn ux_who_7_forget_and_restore_each_write_an_activity_record() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    db.forget_memory(SOURCE_ID, "codex", "forgot \"Kestrel marker\"")
        .await
        .unwrap();
    db.restore_forgotten_memory(SOURCE_ID, "person")
        .await
        .unwrap();
    let rows = db.list_agent_activity(50, None, None).await.unwrap();
    let forget = rows
        .iter()
        .find(|row| row.action == "forget")
        .expect("forget row");
    assert_eq!(forget.agent_name, "codex");
    assert_eq!(forget.detail.as_deref(), Some("forgot \"Kestrel marker\""));
    assert!(forget
        .memory_ids
        .as_deref()
        .unwrap_or_default()
        .contains(SOURCE_ID));
    let restore = rows
        .iter()
        .find(|row| row.action == "memory_restore")
        .expect("restore row");
    assert_eq!(restore.agent_name, "person");
}

#[tokio::test]
async fn forgetting_a_missing_memory_changes_and_records_nothing() {
    let (db, _tmp) = test_db().await;
    assert_eq!(
        db.forget_memory("no-such-memory", "codex", "x")
            .await
            .unwrap(),
        ForgetOutcome::NotFound
    );
    let rows = db.list_agent_activity(50, None, None).await.unwrap();
    assert!(rows.iter().all(|row| row.action != "forget"));
}

#[tokio::test]
async fn restore_leaves_rows_evicted_for_another_reason() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            libsql::params![SOURCE_ID],
        )
        .await
        .unwrap();
    }
    assert!(!db
        .restore_forgotten_memory(SOURCE_ID, "person")
        .await
        .unwrap());
    assert!(modes(&db)
        .await
        .iter()
        .all(|m| m.as_deref() == Some("evicted")));
}

#[tokio::test]
async fn a_forget_is_logged_once_with_who_asked() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    let logs = crate::test_log::LogCapture::start();
    db.forget_memory(SOURCE_ID, "codex", "forgot")
        .await
        .unwrap();
    db.forget_memory(SOURCE_ID, "codex", "again").await.unwrap();
    let lines = logs.matching("INFO", &["[forget]", SOURCE_ID, "forgotten by codex"]);
    assert_eq!(lines.len(), 1, "{:?}", logs.lines());
}

async fn listed(db: &MemoryDB, confirmed: Option<bool>) -> bool {
    db.list_filtered_held_scoped(
        Some("memory"),
        None,
        &ReadScope::Global,
        confirmed,
        false,
        None,
        50,
    )
    .await
    .unwrap()
    .iter()
    .any(|row| row.source_id == SOURCE_ID)
}

/// The memory list (`wenlan memories`, the app's Recent memories) leaves a
/// forgotten memory out, as recall does, and lists it again once restored.
#[tokio::test]
async fn a_forgotten_memory_leaves_the_memory_list_and_restore_lists_it_again() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    assert!(listed(&db, None).await);
    db.forget_memory(SOURCE_ID, "person", "not true")
        .await
        .unwrap();
    for confirmed in [None, Some(true), Some(false)] {
        assert!(
            !listed(&db, confirmed).await,
            "a forgotten memory is not listed (confirmed {confirmed:?})"
        );
    }
    assert!(db
        .restore_forgotten_memory(SOURCE_ID, "person")
        .await
        .unwrap());
    assert!(listed(&db, None).await);
}

#[tokio::test]
async fn forgotten_note_part_moves_and_restores_with_its_current_words() {
    let (db, _dir) = test_db().await;
    let doc = |id: &str, content: &str| RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: "Note".into(),
        content: content.into(),
        ..Default::default()
    };
    let original = "The ferry leaves the small harbour every morning. The captain takes passengers across the bay, then returns before sunset.";
    let revised = "The ferry leaves the small harbour every morning. The captain takes passengers across the bay, then returns before dusk.";
    let unrelated = "The garden has several apple trees and flowers. Each spring the gardener plants fresh seeds near the old stone wall.";
    db.upsert_note_parts(vec![doc("vault::note::0", original)], "vault::note::", true)
        .await
        .unwrap();
    db.forget_memory("vault::note::0", "person", "test")
        .await
        .unwrap();
    db.upsert_note_parts(
        vec![
            doc("vault::note::0", unrelated),
            doc("vault::note::1", revised),
        ],
        "vault::note::",
        true,
    )
    .await
    .unwrap();
    assert!(!db
        .import_source_is_forgotten("vault::note::0")
        .await
        .unwrap());
    assert!(db
        .import_source_is_forgotten("vault::note::1")
        .await
        .unwrap());
    db.restore_forgotten_memory("vault::note::1", "person")
        .await
        .unwrap();
    let rows = db
        .get_memories_by_source_id("memory", "vault::note::1")
        .await
        .unwrap();
    assert!(rows.iter().any(|row| row.content.contains("before dusk")));
}

#[tokio::test]
async fn of_two_near_identical_note_parts_only_the_forgotten_one_stays_hidden() {
    let list = "Check the ropes, the lamps and the ladders, then write the date in the book. ";
    let part = |dock: &str, end: &str| RawDocument {
        source: "memory".into(),
        source_id: format!("vault::note::{}", if dock == "A" { 0 } else { 1 }),
        title: "Note".into(),
        content: format!("Dock {dock}. {}{end}", list.repeat(8)),
        ..Default::default()
    };
    // Before and after: the live part takes the forgotten one's ending, then
    // the forgotten part itself is edited.
    for (a, b, new_a, new_b) in [
        (
            "Repairs pending.",
            "Open for ferries.",
            "Repairs pending.",
            "Repairs pending.",
        ),
        (
            "Due on June 1.",
            "Due on June 2.",
            "Due on June 3.",
            "Due on June 2.",
        ),
    ] {
        let (db, _dir) = test_db().await;
        db.upsert_note_parts(vec![part("A", a), part("B", b)], "vault::note::", true)
            .await
            .unwrap();
        db.forget_memory("vault::note::0", "person", "test")
            .await
            .unwrap();
        db.upsert_note_parts(
            vec![part("A", new_a), part("B", new_b)],
            "vault::note::",
            true,
        )
        .await
        .unwrap();
        assert!(db
            .import_source_is_forgotten("vault::note::0")
            .await
            .unwrap());
        assert!(!db
            .import_source_is_forgotten("vault::note::1")
            .await
            .unwrap());
    }
}

#[tokio::test]
async fn ux_add_7_a_live_note_part_is_never_taken_for_a_forgotten_neighbour() {
    let (db, _dir) = test_db().await;
    let note = |texts: [&str; 3]| -> Vec<RawDocument> {
        let parts = texts.iter().enumerate();
        parts
            .map(|(n, text)| RawDocument {
                source: "memory".into(),
                source_id: format!("vault::note::{n}"),
                title: "Note".into(),
                content: text.to_string(),
                ..Default::default()
            })
            .collect()
    };
    let same = "Dock 22. Check the ropes and lamps before each shift.";
    let before = note([
        "Dock 11. Check the ropes and lamps before each shift.",
        same,
        "Dock 23. Check the ropes and lamps before each morning shift.",
    ]);
    let after = note([
        "Dock 11. Check the ropes and lamps before each night shift.",
        same,
        "Dock 23. Check the ropes and lamps before each shift.",
    ]);
    db.upsert_note_parts(before, "vault::note::", true)
        .await
        .unwrap();
    db.forget_memory("vault::note::0", "person", "test")
        .await
        .unwrap();
    db.upsert_note_parts(after, "vault::note::", true)
        .await
        .unwrap();
    for (n, forgotten) in [(0, true), (1, false), (2, false)] {
        let id = format!("vault::note::{n}");
        assert_eq!(
            db.import_source_is_forgotten(&id).await.unwrap(),
            forgotten,
            "{id}"
        );
    }
}

#[test]
fn a_reworded_chinese_part_is_the_same_part() {
    let old = "我們明天早上要去港口搭渡輪，下午回到家裡準備晚餐。";
    let edited = "我們明天早上要去港口搭渡輪，晚上回到家裡準備晚餐。";
    let unrelated = "今天公司討論新的預算計畫，工程團隊開始設計產品。";
    assert!(same_text_share(old, edited) >= SAME_PART_SHARE);
    assert!(same_text_share(old, unrelated) < SAME_PART_SHARE);
}

/// A save without a type, which background AI still has to classify.
async fn unclassified_memory(db: &MemoryDB) {
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    db.upsert_enrichment_origin(
        SOURCE_ID,
        crate::db::EnrichmentOrigin {
            memory_type_explicit: false,
            structured_fields_explicit: false,
            space_rejected: true,
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn ux_who_7_background_ai_leaves_a_forgotten_memory_forgotten() {
    let (db, _tmp) = test_db().await;
    unclassified_memory(&db).await;
    assert!(db.get_classification_candidate(3).await.unwrap().is_some());

    db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
    assert!(db.get_classification_candidate(3).await.unwrap().is_none());

    // Restored, it is classified again.
    db.restore_forgotten_memory(SOURCE_ID, "person")
        .await
        .unwrap();
    assert!(db.get_classification_candidate(3).await.unwrap().is_some());
}

#[tokio::test]
async fn ux_who_7_an_answer_that_arrives_after_the_forget_changes_nothing() {
    let (db, _tmp) = test_db().await;
    unclassified_memory(&db).await;
    let mut input = db.get_classification_candidate(3).await.unwrap().unwrap();
    db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
    // One asked before the forget, and one that knows the row's new version.
    for version in [input.version, input.version + 1] {
        input.version = version;
        let committed = crate::ingest::apply_classification_output(
            &db,
            &input,
            Ok(
                r#"{"memory_type":"fact","domain":null,"quality":"high","importance":5,"tags":[]}"#
                    .into(),
            ),
        )
        .await
        .unwrap();
        assert!(!committed);
        assert!(modes(&db)
            .await
            .iter()
            .all(|mode| mode.as_deref() == Some("evicted")));
        assert!(!found_by_search(&db).await);
    }
    // The pass that runs right after a save has no version to compare.
    db.apply_enrichment(
        SOURCE_ID, "fact", None, None, "hide", None, None, None, None, None,
    )
    .await
    .unwrap();
    assert!(!found_by_search(&db).await);
}

#[tokio::test]
async fn ux_who_7_a_recap_or_decision_log_leaves_a_forgotten_memory_out() {
    let (db, _tmp) = test_db().await;
    let mut decision = memory_doc();
    decision.memory_type = Some("decision".into());
    decision.last_modified = chrono::Utc::now().timestamp();
    db.upsert_documents(vec![decision]).await.unwrap();
    assert_eq!(
        db.get_recent_memories_for_recap(0, 9).await.unwrap().len(),
        1
    );
    assert_eq!(
        db.get_recent_decisions_for_recap(0, 9).await.unwrap().len(),
        1
    );

    db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
    assert!(db
        .get_recent_memories_for_recap(0, 9)
        .await
        .unwrap()
        .is_empty());
    assert!(db
        .get_recent_decisions_for_recap(0, 9)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn ux_who_7_a_forgotten_replacement_does_not_keep_the_restored_one_unsorted() {
    let (db, _tmp) = test_db().await;
    unclassified_memory(&db).await;
    let mut newer = memory_doc();
    newer.source_id = "mem-newer".into();
    newer.content = "The Cedar project uses the green heron marker for client reviews.".into();
    newer.supersedes = Some(SOURCE_ID.into());
    db.upsert_documents(vec![newer]).await.unwrap();
    let waits = || db.get_classification_candidate_for(SOURCE_ID, 3);
    assert!(waits().await.unwrap().is_none(), "replaced, so left alone");

    db.forget_memory("mem-newer", "person", "test")
        .await
        .unwrap();
    db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
    db.restore_forgotten_memory(SOURCE_ID, "person")
        .await
        .unwrap();
    let input = waits().await.unwrap().expect("restored, so sorted again");
    // A try that fails is counted, so it stops after a few.
    crate::ingest::apply_classification_output(&db, &input, Ok("no answer".into()))
        .await
        .unwrap();
    let input = waits().await.unwrap().unwrap();
    assert_eq!(input.prior_attempts, 1);
    let committed = crate::ingest::apply_classification_output(
        &db,
        &input,
        Ok(
            r#"{"memory_type":"fact","domain":null,"quality":"high","importance":5,"tags":[]}"#
                .into(),
        ),
    )
    .await
    .unwrap();
    assert!(committed);
}

#[tokio::test]
async fn ux_who_7_no_background_step_takes_up_a_forgotten_memory() {
    let (db, _tmp) = test_db().await;
    let mut long_title = memory_doc();
    long_title.title = long_title.content.clone();
    db.upsert_documents(vec![long_title]).await.unwrap();
    async fn taken_up(db: &MemoryDB) -> [bool; 5] {
        [
            !db.reconcile_capture_frontier(0, "", -1, 9)
                .await
                .unwrap()
                .is_empty(),
            !db.find_memories_without_entities(9)
                .await
                .unwrap()
                .is_empty(),
            db.get_title_enrichment_candidate(3)
                .await
                .unwrap()
                .is_some(),
            db.get_page_growth_candidate(3, false)
                .await
                .unwrap()
                .is_some(),
            db.run_entity_enrichment_slice(|_| async { Err(WenlanError::Llm("not now".into())) })
                .await
                .unwrap()
                > 0,
        ]
    }
    assert_eq!(taken_up(&db).await, [true; 5]);
    db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
    assert_eq!(taken_up(&db).await, [false; 5]);
    db.restore_forgotten_memory(SOURCE_ID, "person")
        .await
        .unwrap();
    assert_eq!(taken_up(&db).await, [true; 5]);
}

#[tokio::test]
async fn ux_who_7_a_forgotten_file_is_not_compared_with_what_is_saved() {
    let (db, _tmp) = test_db().await;
    let mut file = memory_doc();
    file.source_agent = Some("folder".into());
    db.upsert_documents(vec![file]).await.unwrap();
    let seen = || db.reconcile_doc_frontier(0, "", -1, 9);
    assert_eq!(seen().await.unwrap().len(), 1);
    db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
    assert!(seen().await.unwrap().is_empty());
}

#[tokio::test]
async fn scoped_version_chains_walk_past_forgotten_memory() {
    let (db, _tmp) = test_db().await;
    let mut old = memory_doc();
    old.source_id = "chain-old".into();
    old.content = "older live version".into();
    let mut middle = memory_doc();
    middle.supersedes = Some("chain-old".into());
    let mut new = memory_doc();
    new.source_id = "chain-new".into();
    new.content = "newer live version".into();
    new.supersedes = Some(SOURCE_ID.into());
    db.upsert_documents(vec![old, middle, new]).await.unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET supersede_mode = 'evicted' WHERE source_id = ?1",
            [SOURCE_ID],
        )
        .await
        .unwrap();
    }
    for scope in [ReadScope::Global, ReadScope::Uncategorized] {
        let versions = db
            .get_version_chain_scoped("chain-new", &scope)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            versions
                .iter()
                .map(|v| v.source_id.as_str())
                .collect::<Vec<_>>(),
            vec!["chain-old", "chain-new"]
        );
        let revisions = db
            .walk_supersede_chain_scoped("chain-new", &scope)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            revisions
                .iter()
                .map(|v| v.source_id.as_str())
                .collect::<Vec<_>>(),
            vec!["chain-new", "chain-old"]
        );
        assert!(revisions
            .iter()
            .all(|v| !v.content_preview.contains("kestrel")));
    }
}

#[tokio::test]
async fn knowledge_graph_omits_relations_from_forgotten_memories() {
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    let a = db.create_entity("Graph A", "concept", None).await.unwrap();
    let b = db.create_entity("Graph B", "concept", None).await.unwrap();
    let c = db.create_entity("Graph C", "concept", None).await.unwrap();
    let d = db.create_entity("Graph D", "concept", None).await.unwrap();
    db.create_relation(&a, &b, "related_to", None, None, None, Some(SOURCE_ID))
        .await
        .unwrap();
    db.create_relation(&a, &c, "related_to", None, None, None, None)
        .await
        .unwrap();
    db.create_relation(
        &a,
        &d,
        "related_to",
        None,
        None,
        None,
        Some("missing-source"),
    )
    .await
    .unwrap();
    db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
    let graph = db
        .get_knowledge_graph_scoped(&ReadScope::Global)
        .await
        .unwrap();
    assert!(!graph.relations.iter().any(|r| r.to_entity == b));
    assert!(graph.relations.iter().any(|r| r.to_entity == c));
    assert!(graph.relations.iter().any(|r| r.to_entity == d));
}

#[tokio::test]
async fn page_sessions_omit_forgotten_cited_memories() {
    use wenlan_types::UpsertSessionRequest;
    let (db, _tmp) = test_db().await;
    db.upsert_documents(vec![memory_doc()]).await.unwrap();
    db.upsert_session_metadata(&UpsertSessionRequest {
        session: "codex:forgotten-session".into(),
        ..Default::default()
    })
    .await
    .unwrap();
    let session = wenlan_types::SessionRef::parse("codex:forgotten-session").unwrap();
    db.stamp_memory_session(SOURCE_ID, &session, None)
        .await
        .unwrap();
    {
        let conn = db.conn.lock().await;
        conn.execute("INSERT INTO pages (id,title,summary,content,source_memory_ids,version,status,created_at,last_compiled,last_modified) VALUES ('session-page','Page','','','[]',1,'active','2026-01-01','2026-01-01','2026-01-01')", ()).await.unwrap();
        conn.execute("INSERT INTO edges (edge_id,src_id,src_kind,dst_id,dst_kind,edge_type,lineage,grounded,space,created_at) VALUES ('session-cite','session-page','page',?1,'memory','cites','legacy',0,?2,1)", libsql::params![SOURCE_ID, UNFILED_SPACE_ID]).await.unwrap();
    }
    assert_eq!(
        db.list_page_sessions("session-page", &ReadScope::Global)
            .await
            .unwrap()
            .sessions
            .len(),
        1
    );
    db.forget_memory(SOURCE_ID, "person", "test").await.unwrap();
    assert!(db
        .list_page_sessions("session-page", &ReadScope::Global)
        .await
        .unwrap()
        .sessions
        .is_empty());
}
