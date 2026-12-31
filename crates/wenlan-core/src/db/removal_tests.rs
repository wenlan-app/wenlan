use super::*;
use crate::db::tests::test_db;
use crate::read_scope::ReadScope;
use crate::sources::RawDocument;
use std::collections::HashMap;

const SOURCE_ID: &str = "mem-kestrel-forget";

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
