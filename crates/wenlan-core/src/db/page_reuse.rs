// SPDX-License-Identifier: Apache-2.0
//! A page that takes an id an earlier page used starts with nothing of it.
//!
//! A file page renamed away, or a page removed, can leave rows under its id:
//! versions, sentence decisions, search pieces. When a new page arrives at
//! that id, those rows would read as the new page's own. They go first, in
//! the transaction that writes the new page, so every reader of these tables
//! keeps reading by page id alone. Notes that relied on the earlier page stay:
//! they read as deleted, since they name the earlier page's own generation.

/// What an earlier page left under an id, by table.
const LEFT_UNDER_ID: &[(&str, &str)] = &[
    (
        "page_history",
        "DELETE FROM page_history WHERE page_id = ?1",
    ),
    (
        "sentence_history",
        "DELETE FROM sentence_history WHERE target_type = 'page' AND target_id = ?1",
    ),
    ("page_chunks", "DELETE FROM page_chunks WHERE page_id = ?1"),
];

/// Remove what an earlier page left under `id`, inside the caller's
/// transaction, right before a new page row is written there. Does nothing
/// while a page holds `id`. A table an older schema does not have yet holds
/// nothing to remove.
pub(super) async fn clear_on(conn: &libsql::Connection, id: &str) -> Result<(), libsql::Error> {
    let held = conn
        .query("SELECT 1 FROM pages WHERE id = ?1", libsql::params![id])
        .await?
        .next()
        .await?
        .is_some();
    if held {
        return Ok(());
    }
    let mut present = Vec::new();
    let mut rows = conn
        .query("SELECT name FROM sqlite_master WHERE type = 'table'", ())
        .await?;
    while let Some(row) = rows.next().await? {
        present.push(row.get::<String>(0)?);
    }
    drop(rows);
    super::permanent_deletes::overwrite_deleted(conn, true).await;
    let cleared = async {
        for (table, sql) in LEFT_UNDER_ID {
            if present.iter().any(|name| name == table) {
                conn.execute(sql, libsql::params![id]).await?;
            }
        }
        conn.execute(
            "DELETE FROM app_metadata WHERE key = ?1",
            libsql::params![crate::citations::attempt_key(id)],
        )
        .await
        .map(|_| ())
    }
    .await;
    super::permanent_deletes::overwrite_deleted(conn, false).await;
    cleared
}
