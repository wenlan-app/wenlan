// SPDX-License-Identifier: Apache-2.0
//! A page that takes an id an earlier page used starts with nothing of it.
//!
//! A page removed, or a file page renamed away, can leave rows under its id:
//! versions, sentence decisions, search pieces, looks. When a new
//! page arrives at that id, those rows would read as the new page's own. They
//! go first, in the transaction that writes the new page, so every reader of
//! these tables keeps reading by page id alone. Notes that relied on the
//! earlier page stay: they read as deleted, since they name the earlier page's
//! own generation. A renamed file page takes its versions, sentence decisions
//! and looks with it.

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
    ("page_looks", "DELETE FROM page_looks WHERE page_id = ?1"),
];

/// What follows a file page to its new id when its file is renamed.
const FOLLOWS_RENAME: &[&str] = &[
    "UPDATE page_history SET page_id = ?2 WHERE page_id = ?1",
    "UPDATE sentence_history SET target_id = ?2 WHERE target_type = 'page' AND target_id = ?1",
    "UPDATE page_looks SET page_id = ?2 WHERE page_id = ?1",
];

/// Ready `new_id` for the file page at `old_id` and move its rows there, in
/// the caller's transaction, before the page row is written. `false`, with
/// nothing touched, when there is no file page at `old_id`.
pub(super) async fn follow_rename_on(
    conn: &libsql::Connection,
    old_id: &str,
    new_id: &str,
) -> Result<bool, libsql::Error> {
    let moves = conn
        .query(
            "SELECT 1 FROM pages WHERE id = ?1 AND creation_kind = 'source'",
            libsql::params![old_id],
        )
        .await?
        .next()
        .await?
        .is_some();
    if moves {
        clear_on(conn, new_id).await?;
        for sql in FOLLOWS_RENAME {
            conn.execute(sql, libsql::params![old_id, new_id]).await?;
        }
    }
    Ok(moves)
}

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
