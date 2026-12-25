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
    assert_eq!(db.refresh_outdated_embeddings_batch(2).await.unwrap(), 2);
    assert_eq!(outdated(&db).await, 1);
    assert_eq!(db.refresh_outdated_embeddings_batch(2).await.unwrap(), 1);
    assert_eq!(db.refresh_outdated_embeddings_batch(2).await.unwrap(), 0);
    for i in 0..3 {
        let refreshed = vector(&db, &format!("late-{i}")).await.unwrap();
        assert!(cosine(&refreshed, &wanted) > 0.9999);
    }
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
}
