// SPDX-License-Identifier: Apache-2.0
//! A row stored without a vector (big import) and embedded later by the
//! background catch-up must end with the vector the write path would have
//! given it: same `[space]` prefix, same retrieval cue, and no prefix for a
//! row filed under no Space (whose column holds the Unfiled sentinel).

use super::tests::test_db;
use super::MemoryDB;
use crate::sources::RawDocument;

fn doc(source_id: &str, space: Option<&str>, cue: Option<&str>) -> RawDocument {
    RawDocument {
        source: "memory".to_string(),
        source_id: source_id.to_string(),
        title: "Delta grid checklist".to_string(),
        content: "The delta grid checklist lists every survey marker along the river \
                  bend, which ones were reset last spring, and who checks them next."
            .to_string(),
        last_modified: 1_760_000_000,
        space: space.map(str::to_string),
        retrieval_cue: cue.map(str::to_string),
        ..Default::default()
    }
}

async fn vector(db: &MemoryDB, source_id: &str) -> Option<Vec<f32>> {
    let conn = db.conn.lock().await;
    let mut rows = conn
        .query(
            "SELECT CASE WHEN embedding IS NULL THEN NULL \
                    ELSE vector_extract(embedding) END \
             FROM memories WHERE source = 'memory' AND source_id = ?1",
            libsql::params![source_id],
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().expect("stored row");
    let text: Option<String> = row.get(0).unwrap();
    text.map(|text| serde_json::from_str(&text).expect("vector text"))
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    dot / (norm(a) * norm(b))
}

#[tokio::test]
async fn a_row_embedded_later_gets_the_vector_the_write_path_gives() {
    let (db, _dir) = test_db().await;
    let cases = [
        ("spaced", Some("Cartography"), None),
        (
            "cued",
            Some("Cartography"),
            Some("survey markers by the river"),
        ),
        ("unfiled", None, None),
    ];
    for (name, space, cue) in cases {
        db.upsert_documents(vec![doc(&format!("{name}-now"), space, cue)])
            .await
            .unwrap();
        db.upsert_documents_without_embeddings(vec![doc(&format!("{name}-later"), space, cue)])
            .await
            .unwrap();
        assert!(
            vector(&db, &format!("{name}-later")).await.is_none(),
            "{name}: stored without a vector"
        );
    }

    db.recover_null_memory_embeddings(&crate::events::NoopEmitter)
        .await
        .unwrap();

    for (name, _, _) in cases {
        let now = vector(&db, &format!("{name}-now")).await.expect("embedded");
        let later = vector(&db, &format!("{name}-later"))
            .await
            .expect("embedded by the catch-up");
        let similarity = cosine(&now, &later);
        assert!(
            similarity > 0.9999,
            "{name}: catch-up embedded different text (cosine {similarity})"
        );
    }
}

/// How many rows are marked outdated.
async fn outdated(db: &MemoryDB) -> i64 {
    let conn = db.conn.lock().await;
    let mut rows = conn
        .query("SELECT count(*) FROM memories WHERE needs_reembed = 1", ())
        .await
        .unwrap();
    rows.next().await.unwrap().unwrap().get(0).unwrap()
}

#[tokio::test]
async fn a_cue_added_after_storing_reaches_the_vector_in_small_batches() {
    let (db, _dir) = test_db().await;
    let cue = "survey markers by the river";
    for i in 0..3 {
        db.upsert_documents(vec![doc(&format!("late-{i}"), Some("Cartography"), None)])
            .await
            .unwrap();
        db.apply_enrichment(
            &format!("late-{i}"),
            "fact",
            None,
            None,
            "hide",
            None,
            Some(cue),
            None,
            None,
            None,
        )
        .await
        .unwrap();
    }
    db.upsert_documents(vec![doc("cued", Some("Cartography"), Some(cue))])
        .await
        .unwrap();
    let wanted = vector(&db, "cued").await.unwrap();
    assert!(cosine(&vector(&db, "late-0").await.unwrap(), &wanted) < 0.999);
    assert_eq!(outdated(&db).await, 3);

    // A stop after the first batch leaves the rest marked, not lost.
    let mut cursor = None;
    for (refreshed, left) in [(2, 1), (1, 0), (0, 0)] {
        let written = db.refresh_outdated_embeddings_batch(2, &mut cursor).await;
        assert_eq!(written.unwrap(), refreshed);
        assert_eq!(outdated(&db).await, left);
    }
    assert!(cursor.is_none(), "the pass is over");
    for i in 0..3 {
        let refreshed = vector(&db, &format!("late-{i}")).await.unwrap();
        assert!(cosine(&refreshed, &wanted) > 0.9999);
    }
}

async fn run(db: &MemoryDB, sql: &str) {
    db.conn.lock().await.execute(sql, ()).await.unwrap();
}

#[tokio::test]
async fn a_renamed_space_reaches_the_vector() {
    let (mut db, _dir) = test_db().await;
    db.create_space("Cartography", None, false).await.unwrap();
    db.upsert_documents(vec![doc("moved", Some("Cartography"), None)])
        .await
        .unwrap();
    db.update_space("Cartography", "Cooking", None)
        .await
        .unwrap();
    assert_eq!(outdated(&db).await, 1);

    // With no model loaded the row waits, and that is not an error.
    let model = std::mem::take(&mut db.embedder);
    let written = db.refresh_outdated_embeddings_batch(2, &mut None).await;
    assert_eq!(written.unwrap(), 0);
    assert_eq!(outdated(&db).await, 1);
    db.embedder = model;

    db.refresh_outdated_embeddings_batch(2, &mut None)
        .await
        .unwrap();
    db.upsert_documents(vec![doc("fresh", Some("Cooking"), None)])
        .await
        .unwrap();
    let wanted = vector(&db, "fresh").await.unwrap();
    assert!(cosine(&vector(&db, "moved").await.unwrap(), &wanted) > 0.9999);
}

#[tokio::test]
async fn an_edit_during_the_refresh_keeps_the_row_marked() {
    let (db, _dir) = test_db().await;
    db.upsert_documents(vec![doc("edited", None, None)])
        .await
        .unwrap();
    run(&db, "UPDATE memories SET needs_reembed = 1").await;
    let before = vector(&db, "edited").await;
    let batch = db.outdated_rows(8, None).await.unwrap();
    run(&db, "UPDATE memories SET content = 'Another text.'").await;
    let stale = vec![Some(vec![0.5; super::EMBEDDING_DIM])];
    assert_eq!(db.store_refreshed(batch, stale).await.unwrap(), 0);
    assert_eq!(outdated(&db).await, 1);
    assert_eq!(vector(&db, "edited").await, before);
}

#[tokio::test]
async fn rows_that_always_fail_do_not_hold_back_older_ones() {
    let (db, _dir) = test_db().await;
    for name in ["older", "broken"] {
        db.upsert_documents(vec![doc(name, None, None)])
            .await
            .unwrap();
    }
    run(&db, "UPDATE memories SET needs_reembed = 1").await;
    run(
        &db,
        "CREATE TRIGGER refuse BEFORE UPDATE OF embedding ON memories
         WHEN OLD.source_id = 'broken' BEGIN SELECT RAISE(ABORT, 'broken'); END",
    )
    .await;
    let mut cursor = None;
    for refreshed in [0, 1] {
        let written = db.refresh_outdated_embeddings_batch(1, &mut cursor).await;
        assert_eq!(written.unwrap(), refreshed);
    }
}

#[tokio::test]
async fn rows_from_older_versions_are_marked_once() {
    let (db, _dir) = test_db().await;
    db.upsert_documents(vec![
        doc("cued", None, Some("river")),
        doc("plain", None, None),
    ])
    .await
    .unwrap();
    for marked in [1, 0] {
        db.mark_embeddings_from_older_versions().await.unwrap();
        assert_eq!(outdated(&db).await, marked);
        run(&db, "UPDATE memories SET needs_reembed = 0").await;
    }
}

#[tokio::test]
async fn a_library_over_the_limit_uses_the_vector_index() {
    let (db, _dir) = test_db().await;
    db.upsert_documents(vec![doc("one", None, None), doc("two", None, None)])
        .await
        .unwrap();
    let conn = db.conn.lock().await;
    assert!(super::scan_every_vector(&conn, 2).await);
    assert!(!super::scan_every_vector(&conn, 1).await);
}

#[tokio::test]
async fn whole_library_search_finds_rows_the_vector_index_lost() {
    let (db, _dir) = test_db().await;
    db.upsert_documents(vec![doc("lost", None, None)])
        .await
        .unwrap();
    db.conn
        .lock()
        .await
        .execute("DROP INDEX memories_vec_idx", ())
        .await
        .unwrap();
    // No word in common, so only the meaning search can find it.
    let query = "who inspects geographic reference points";
    let scope = crate::read_scope::ReadScope::Global;
    let hits = db
        .search_memory(query, 5, None, &scope, None, None, None, None)
        .await
        .unwrap();
    assert!(hits.iter().any(|hit| hit.source_id == "lost"));
}

#[tokio::test]
async fn shared_question_marker_survives_same_id_replacement_on_every_chunk() {
    let (db, _dir) = test_db().await;
    let text = "Which route should the survey team take along the river bend? ".repeat(500);
    let mut file = crate::store::format::memory::MemoryFile::new("shared-question", text.clone());
    file.other.insert("is_open_question".into(), true.into());
    db.apply_shared_memory(&file).await.unwrap();

    let assert_marked = |rows: Vec<super::export_reads::ExportMemoryRow>| {
        let chunks: Vec<_> = rows
            .iter()
            .filter(|row| row.source_id == "shared-question")
            .collect();
        assert!(chunks.len() > 1, "expected multiple chunks");
        assert!(chunks.iter().all(|row| row.is_open_question));
    };
    assert_marked(db.export_memory_rows().await.unwrap());

    let mut replacement = doc("shared-question", None, None);
    replacement.content = format!("Updated question. {text}");
    db.upsert_documents_without_embeddings(vec![replacement])
        .await
        .unwrap();
    assert_marked(db.export_memory_rows().await.unwrap());

    // UX-FIND-11: once the person rewrote it on another computer, it is what
    // they say here too. The same words from one that never marked it change
    // nothing.
    let new = crate::store::format::memory::MemoryFile::new;
    let mut asked = new("short-question", "Which bank is higher?");
    asked.other.insert("is_open_question".into(), true.into());
    db.apply_shared_memory(&asked).await.unwrap();
    for (words, open) in [
        ("Which bank is higher?", true),
        ("The left bank is.", false),
    ] {
        db.apply_shared_memory(&new("short-question", words))
            .await
            .unwrap();
        let rows = db.export_memory_rows().await.unwrap();
        let row = rows
            .iter()
            .find(|row| row.source_id == "short-question")
            .unwrap();
        assert_eq!(row.is_open_question, open);
    }
}

/// An entity saved before the model loaded must not keep the library shut at
/// the next start: the daemon opens without the model, then catches up.
#[tokio::test]
async fn a_library_with_an_entity_saved_without_the_model_opens_again() {
    let dir = tempfile::tempdir().unwrap();
    let emitter = || std::sync::Arc::new(crate::events::NoopEmitter);
    let open_as_the_daemon = || {
        MemoryDB::new_with_embedding_recovery(
            dir.path(),
            emitter(),
            super::MemoryEmbeddingRecovery::Deferred,
        )
    };
    async fn without_vector(db: &MemoryDB) -> i64 {
        let conn = db.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT count(*) FROM pages WHERE kind = 'entity' AND embedding IS NULL",
                (),
            )
            .await
            .unwrap();
        rows.next().await.unwrap().unwrap().get(0).unwrap()
    }

    let db = open_as_the_daemon().await.unwrap();
    db.store_entity("Delta Survey", "organization", None, None, None)
        .await
        .unwrap();
    drop(db);

    let db = open_as_the_daemon()
        .await
        .expect("the library opens without the model");
    assert_eq!(without_vector(&db).await, 1, "left for the catch-up");
    let (with_model, _dir) = test_db().await;
    db.embedder
        .set(with_model.shared_embedder_for_test().unwrap())
        .unwrap_or_else(|_| panic!("the model was already loaded"));
    assert_eq!(db.backfill_page_embeddings().await.unwrap(), 1);
    assert_eq!(without_vector(&db).await, 0);
}

/// Without the model, words are all search has: a page with some of them is
/// kept, best match first, instead of being dropped as too weak a hit.
#[tokio::test]
async fn ux_find_12_without_the_model_a_page_with_some_of_the_words_is_found() {
    use crate::read_scope::ReadScope;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new_with_embedding_recovery(
        dir.path(),
        std::sync::Arc::new(crate::events::NoopEmitter),
        super::MemoryEmbeddingRecovery::Deferred,
    )
    .await
    .unwrap();
    assert!(!db.embedder_ready());
    // The better match has the later id, so an order by id would show.
    for (id, content) in [
        ("page_a", "Parking rules for visitors at the front gate."),
        (
            "page_b",
            "Wind limit rules: children stay ashore from force 3.",
        ),
    ] {
        db.insert_page(
            id,
            id,
            None,
            content,
            None,
            None,
            &[],
            "2026-12-28T00:00:00Z",
        )
        .await
        .unwrap();
    }
    let none = std::collections::HashSet::new();
    // Every Space at once and one Space search along different paths.
    for scope in [ReadScope::Global, ReadScope::Uncategorized] {
        let found = db
            .search_pages_scoped("wind limit rules for toddlers", 10, None, &scope)
            .await
            .unwrap();
        let shown = db
            .select_visible_pages_scoped(found, &scope, &none, "full", 3)
            .await;
        let ids: Vec<&str> = shown.iter().map(|page| page.id.as_str()).collect();
        assert_eq!(ids, ["page_b", "page_a"], "{scope:?}");
    }
}

/// Chinese puts no space between words, and the index takes a whole run as one
/// word: a search for 公寓 found no memory and no page that says 找新公寓.
#[tokio::test]
async fn ux_find_12_a_chinese_word_inside_a_sentence_is_found() {
    use crate::read_scope::ReadScope;
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDB::new_with_embedding_recovery(
        dir.path(),
        std::sync::Arc::new(crate::events::NoopEmitter),
        super::MemoryEmbeddingRecovery::Deferred,
    )
    .await
    .unwrap();
    let memory = |id: &str, content: &str| crate::sources::RawDocument {
        source: "memory".into(),
        source_id: id.into(),
        title: id.into(),
        content: content.into(),
        last_modified: 1_798_450_000,
        memory_type: Some("fact".into()),
        ..Default::default()
    };
    db.upsert_documents(vec![
        memory("mem_flat", "幫媽媽找新公寓，要有電梯，離醫院近。"),
        memory("mem_choir", "合唱團星期二晚上在社區中心練習。"),
        memory("mem_lift", "The lift in Oostplein is broken."),
    ])
    .await
    .unwrap();
    for (id, content) in [
        ("page_choir", "合唱團星期二晚上練習。"),
        ("page_flat", "媽媽正在找新公寓，要有電梯。"),
    ] {
        db.insert_page(
            id,
            id,
            None,
            content,
            None,
            None,
            &[],
            "2026-12-28T00:00:00Z",
        )
        .await
        .unwrap();
    }
    for (query, wanted) in [
        ("公寓", "flat"),
        ("公寓 電梯 一樓", "flat"),
        ("媽媽的公寓在哪裡？", "flat"),
        ("星期二練習", "choir"),
        ("what is 公寓", "flat"),
    ] {
        let found = db
            .search_memory(query, 5, None, &ReadScope::Global, None, None, None, None)
            .await
            .unwrap();
        let ids: Vec<&str> = found.iter().map(|hit| hit.source_id.as_str()).collect();
        assert_eq!(ids, [format!("mem_{wanted}")], "{query}");
        for scope in [ReadScope::Global, ReadScope::Uncategorized] {
            let pages = db
                .search_pages_scoped(query, 5, None, &scope)
                .await
                .unwrap();
            let ids: Vec<&str> = pages.iter().map(|page| page.id.as_str()).collect();
            assert_eq!(ids, [format!("page_{wanted}")], "{query} {scope:?}");
        }
    }
    // Only a page with every word may pass for a good match by words alone.
    let conn = db.conn.lock().await;
    for (query, every) in [("公寓 電梯", true), ("公寓 飛機", false)] {
        let rows = crate::retrieval::ranking::unspaced_page_rows(&conn, query)
            .await
            .unwrap();
        assert_eq!((rows[0] != "[]", rows[1] != "[]"), (every, true), "{query}");
    }
    // A word nobody saved weakens the match, inside a question too.
    let share = |query: &'static str| {
        let conn = &conn;
        async move {
            let hits = crate::retrieval::ranking::rows_by_word_rarity(conn, query).await;
            hits.unwrap()[0].share
        }
    };
    assert!(share("公寓 電梯").await > 0.99);
    assert!(share("公寓 飛機").await < 0.7);
    assert!(share("公寓飛機晚點").await < 0.7);
    drop(conn);
    let nothing = db
        .search_memory(
            "飛機票",
            5,
            None,
            &ReadScope::Global,
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();
    assert!(nothing.is_empty(), "{nothing:?}");
}
