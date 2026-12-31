use super::*;
use crate::db::tests::test_db;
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
async fn deleted_forgotten_note_part_stays_forgotten_when_pasted_back() {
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
async fn forgotten_part_is_scoped_to_its_note_and_cleared_while_absent() {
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
