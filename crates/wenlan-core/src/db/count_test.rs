use super::super::tests::test_db;

#[tokio::test]
async fn direct_count_preserves_row_fetch_failure_while_legacy_count_stays_zero() {
    // Given
    let (db, _temp) = test_db().await;
    let conn = db.conn.lock().await;
    conn.execute_batch(
        "DROP TABLE memories;
         CREATE VIEW memories AS
         SELECT json_extract('not-json', '$') AS source;",
    )
    .await
    .unwrap();
    drop(conn);
    assert_eq!(db.count().await.unwrap(), 0);

    // When
    let result = db.count_direct().await;

    // Then
    assert!(result.is_err());
}

#[tokio::test]
async fn count_decoder_rejects_empty_rows() {
    // Given
    let database = libsql::Builder::new_local(":memory:")
        .build()
        .await
        .unwrap();
    let conn = database.connect().unwrap();
    let mut rows = conn.query("SELECT 1 WHERE 0", ()).await.unwrap();

    // When
    let result = super::read_count(&mut rows).await;

    // Then
    assert!(result.is_err());
}

#[tokio::test]
async fn count_decoder_rejects_non_integer_rows() {
    // Given
    let database = libsql::Builder::new_local(":memory:")
        .build()
        .await
        .unwrap();
    let conn = database.connect().unwrap();
    let mut rows = conn.query("SELECT 'not-a-count'", ()).await.unwrap();

    // When
    let result = super::read_count(&mut rows).await;

    // Then
    assert!(result.is_err());
}

#[tokio::test]
async fn saved_today_counts_only_memories_first_saved_since_then() {
    let (db, _temp) = test_db().await;
    let conn = db.conn.lock().await;
    // id, created, modified, version, recap, pending, unit, mode, supersedes
    for (id, created, modified, version, recap, pending, unit, mode, supersedes) in [
        ("new", 200, 200, 1, 0, 0, "", "hide", ""),
        ("new-then-edited", 200, 300, 2, 0, 0, "", "hide", ""),
        ("old-edited-today", 50, 300, 2, 0, 0, "", "hide", ""),
        ("old-saved-again", 300, 300, 2, 0, 0, "", "hide", ""),
        ("recap", 200, 200, 1, 1, 0, "", "hide", ""),
        ("suggestion", 200, 200, 1, 0, 1, "", "hide", ""),
        ("chat-text", 200, 200, 1, 0, 0, "chat_turn", "hide", ""),
        ("forgotten", 200, 200, 1, 0, 0, "", "evicted", ""),
        ("replaced", 200, 200, 1, 0, 0, "", "hide", ""),
        ("replacement", 210, 210, 1, 0, 0, "", "hide", "replaced"),
        ("old-choice", 200, 200, 1, 0, 0, "", "hide", ""),
        ("new-choice", 210, 210, 1, 0, 0, "", "archive", "old-choice"),
        ("restored", 200, 200, 3, 0, 0, "", "hide", ""),
        ("on-hold", 200, 200, 2, 0, 0, "", "hide", ""),
        ("merged_a", 200, 200, 1, 0, 0, "", "hide", ""),
    ] {
        conn.execute(
            "INSERT INTO memories (id, content, source, source_id, title, chunk_index, \
             created_at, last_modified, version, is_recap, pending_revision, semantic_unit, \
             supersede_mode, supersedes, chunk_type) \
             VALUES (?1, 'x', 'memory', ?1, ?1, 0, ?2, ?3, ?4, ?5, ?6, NULLIF(?7, ''), ?8, \
             NULLIF(?9, ''), 'text')",
            libsql::params![id, created, modified, version, recap, pending, unit, mode, supersedes],
        )
        .await
        .unwrap();
    }

    // A forget that was undone, and a hold, leave their steps in the changelog.
    // Only a decision replaces by archiving.
    conn.execute_batch(
        "UPDATE memories SET changelog = '[{\"version\":3}]' WHERE id = 'restored';
         UPDATE memories SET changelog = '[{\"version\":2}]', held_reason = 'conflict'
          WHERE id = 'on-hold';
         UPDATE memories SET memory_type = 'decision' WHERE id = 'new-choice';",
    )
    .await
    .unwrap();

    // "new", "new-then-edited", "replacement", "new-choice" and "restored".
    assert_eq!(super::count_saved_since(&conn, 100).await.unwrap(), 5);
}
