use super::*;
use std::sync::Arc;

async fn test_db() -> (MemoryDB, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let db = MemoryDB::new(db_path.as_path(), Arc::new(crate::events::NoopEmitter))
        .await
        .unwrap();
    (db, dir)
}

#[test]
fn due_once_a_day_and_when_never_run() {
    let now = 1_800_000_000;
    assert!(housekeeping_due(None, now));
    assert!(!housekeeping_due(Some(now - 60), now));
    assert!(!housekeeping_due(
        Some(now - HOUSEKEEPING_INTERVAL_SECS + 1),
        now
    ));
    assert!(housekeeping_due(
        Some(now - HOUSEKEEPING_INTERVAL_SECS),
        now
    ));
    assert!(
        housekeeping_due(Some(now + 3_600), now),
        "a run recorded in the future must not stall housekeeping"
    );
}

#[tokio::test]
async fn a_run_needs_no_model_and_records_itself() {
    let (db, _dir) = test_db().await;
    assert_eq!(last_housekeeping_run(&db).await, None);

    let report = run_housekeeping(&db, 1_800_000_000).await;

    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(last_housekeeping_run(&db).await, Some(1_800_000_000));
    assert!(!housekeeping_due(
        last_housekeeping_run(&db).await,
        1_800_000_000 + 60
    ));
}

/// The scheduler's one-time cleanups record themselves, so a later pass
/// changes nothing, even with no full steep ever running reweave or recaps.
#[tokio::test]
async fn one_time_cleanups_run_once_without_a_steep() {
    let (db, _dir) = test_db().await;

    let first = run_one_time_cleanups(&db).await;
    assert!(first.errors.is_empty(), "{:?}", first.errors);
    for marker in ["kg_unfile_hub_links_v1", "recap_dedupe_by_sources_v1"] {
        assert!(
            db.get_app_metadata(marker).await.unwrap().is_some(),
            "{marker} must be recorded"
        );
    }

    let again = run_one_time_cleanups(&db).await;
    assert_eq!(again, OneTimeCleanupReport::default());
}

/// Topic types written before the type gate are folded by the same one-time
/// pass, since no automatic steep runs the phases that would see them.
#[tokio::test]
async fn one_time_cleanups_fold_old_plural_topic_types() {
    let (db, _dir) = test_db().await;
    db.test_seed_entity_shadow_page(crate::db::TestEntity::new("ent-p", "Data", "concepts"))
        .await
        .unwrap();

    let first = run_one_time_cleanups(&db).await;
    assert!(first.errors.is_empty(), "{:?}", first.errors);
    assert_eq!(first.entity_types_folded, 1);
    assert_eq!(run_one_time_cleanups(&db).await.entity_types_folded, 0);
}

/// Deletes made by an earlier version left the memory's title in the history,
/// and a short memory's title is its whole text. A memory that is only
/// forgotten can come back, so its record keeps its name.
#[tokio::test]
async fn titles_of_memories_deleted_earlier_leave_the_history() {
    let (db, dir) = test_db().await;
    db.upsert_documents(vec![crate::sources::RawDocument {
        source: "memory".into(),
        source_id: "mem_kept".into(),
        title: "Tea order".into(),
        content: "Tea order".into(),
        ..Default::default()
    }])
    .await
    .unwrap();
    for (id, detail) in [
        ("mem_gone", "forgot \"zebra salary\""),
        ("mem_gone", "destroyed \"zebra salary\""),
        ("mem_kept", "forgot \"Tea order\""),
        ("mem_gone", "forgotten on another computer"),
    ] {
        db.log_agent_activity("person", "forget", &[id.to_string()], None, detail)
            .await
            .unwrap();
    }
    let report = run_housekeeping(&db, chrono::Utc::now().timestamp()).await;
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let mut details: Vec<_> = db
        .list_agent_activity(10, None, None)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|row| row.detail)
        .collect();
    details.sort();
    assert_eq!(
        details,
        [
            "destroyed a memory",
            "forgot \"Tea order\"",
            "forgot a memory",
            "forgotten on another computer"
        ]
    );
    // The next day's run finds nothing more.
    assert_eq!(db.erase_deleted_memory_titles().await.unwrap(), 0);
    db.online_backup(&dir.path().join("copy.db")).await.unwrap();
    let copy = std::fs::read(dir.path().join("copy.db")).unwrap();
    assert!(!copy.windows(12).any(|bytes| bytes == b"zebra salary"));
}

/// Words searched for over 90 days ago are gone from the history, the
/// conversation's list and the database file; that a search happened, and what
/// it found, stays, and newer searches keep their words.
#[tokio::test]
async fn old_search_words_are_erased_and_the_search_stays() {
    let (db, dir) = test_db().await;
    let session = wenlan_types::SessionRef::parse("codex:s1").unwrap();
    let id = db
        .upsert_session_metadata(&wenlan_types::UpsertSessionRequest {
            session: "codex:s1".into(),
            ..Default::default()
        })
        .await
        .unwrap()
        .id;
    let found = ["mem_a".to_string()];
    for words in ["zebra pregnancy test", "zebra salary talk"] {
        db.log_agent_activity("codex", "search", &found, Some(words), "found 1 results")
            .await
            .unwrap();
        db.record_session_read(&session, wenlan_types::SessionReadKind::Recall, words, None)
            .await
            .unwrap();
    }
    db.record_session_read(&session, wenlan_types::SessionReadKind::Brief, "Work", None)
        .await
        .unwrap();
    // A repair keeps its own id in the same column.
    db.log_agent_activity(
        "source-repair",
        "relation_create",
        &[],
        Some("repair_1"),
        "",
    )
    .await
    .unwrap();
    let day = 24 * 60 * 60;
    let now = chrono::Utc::now().timestamp();
    db.export_fixture_sql(
        "UPDATE agent_activity SET timestamp = timestamp - 91 * 86400
          WHERE query IN (?1, 'repair_1')",
        "zebra pregnancy test",
    )
    .await;
    db.export_fixture_sql(
        "UPDATE session_reads SET created_at = created_at - 91 * 86400
          WHERE label IN (?1, 'Work')",
        "zebra pregnancy test",
    )
    .await;

    let report = run_housekeeping(&db, now).await;
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.search_words_erased, 2);

    let (searches, repairs): (Vec<_>, Vec<_>) = db
        .list_agent_activity(10, None, None)
        .await
        .unwrap()
        .into_iter()
        .partition(|row| row.action == "search");
    assert_eq!(repairs[0].query.as_deref(), Some("repair_1"));
    assert_eq!(searches.len(), 2);
    let words = |row: &wenlan_types::AgentActivityRow| row.query.clone().unwrap_or_default();
    assert_eq!(words(&searches[0]), "zebra salary talk");
    assert_eq!(words(&searches[1]), "");
    assert_eq!(searches[1].memory_ids.as_deref(), Some("mem_a"));
    let read = db
        .get_session_detail(&id, &crate::read_scope::ReadScope::Global)
        .await
        .unwrap()
        .unwrap();
    let labels: Vec<_> = read.reads.iter().map(|read| read.label.as_str()).collect();
    assert_eq!(labels, ["Work", "zebra salary talk"]);

    // The next day's run finds nothing more.
    assert_eq!(db.erase_old_search_words(now + day).await.unwrap(), 0);

    db.online_backup(&dir.path().join("copy.db")).await.unwrap();
    let bytes = std::fs::read(dir.path().join("copy.db")).unwrap();
    let holds = |text: &str| {
        bytes
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    };
    assert!(holds("zebra salary talk"));
    assert!(!holds("zebra pregnancy test"));
}
