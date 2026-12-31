// SPDX-License-Identifier: Apache-2.0
//! Which pages and memories the person deleted for good (migration 177).
//!
//! Only ids, never text. A row is written in the same transaction as the
//! delete, so whatever keeps copies elsewhere (the shared folder, the readable
//! copies) can tell a delete the person asked for from a page that went
//! missing, and only then drop its own copy.

use std::collections::HashSet;

use super::MemoryDB;
use crate::error::WenlanError;

pub(super) const PERMANENT_DELETES_DDL: &str = "
    CREATE TABLE IF NOT EXISTS permanent_deletes (
        kind TEXT NOT NULL CHECK (kind IN ('page','memory')),
        id TEXT NOT NULL,
        deleted_at INTEGER NOT NULL,
        PRIMARY KEY (kind, id)
    );
";

fn db_err(context: &str) -> impl Fn(libsql::Error) -> WenlanError + '_ {
    move |e| WenlanError::VectorDb(format!("{context}: {e}"))
}

/// Record the delete of `id` inside the transaction that deletes it.
pub(super) async fn record_on(
    conn: &libsql::Connection,
    kind: &str,
    id: &str,
) -> Result<(), WenlanError> {
    conn.execute(
        "INSERT OR REPLACE INTO permanent_deletes (kind, id, deleted_at) VALUES (?1, ?2, ?3)",
        libsql::params![kind, id, chrono::Utc::now().timestamp()],
    )
    .await
    .map(|_| ())
    .map_err(db_err("record permanent delete"))
}

/// Takes the title out of the history rows that say memory was forgotten or
/// destroyed: a short memory's title is its whole text. `?1` narrows it to one
/// memory; NULL means every memory that is gone.
const FORGET_TITLES_SQL: &str = "
    UPDATE agent_activity
       SET detail = CASE WHEN detail LIKE 'destroyed %' THEN 'destroyed a memory'
                         ELSE 'forgot a memory' END
     WHERE action = 'forget' AND detail LIKE '%\"%'
       AND CASE WHEN ?1 IS NOT NULL THEN memory_ids = ?1
                ELSE detail LIKE 'destroyed %' OR NOT EXISTS (
                     SELECT 1 FROM memories m
                      WHERE m.source = 'memory' AND m.source_id = agent_activity.memory_ids)
           END";

/// Takes the words of memories `ids` out of the records that outlive them: the
/// words a link between two topics was read from (also where an earlier version
/// kept links, and in the notes of a link that was replaced or renamed), and their titles
/// in the saved exports of pages that cited them. One pass however many `ids`.
/// A link still in use is left alone: another memory has restated it.
async fn drop_quotes_on(
    conn: &libsql::Connection,
    ids: &HashSet<String>,
) -> Result<(u64, u64), WenlanError> {
    if ids.is_empty() {
        return Ok((0, 0));
    }
    let list = serde_json::to_string(ids)?;
    let mut erased = 0;
    for sql in [
        // Without the memory's id, a memory that states the link again owns it.
        "UPDATE edges
            SET payload = json_remove(payload, '$.span', '$.explanation', '$.source_memory_id')
          WHERE edge_type = 'relates' AND valid_until IS NOT NULL
            AND CASE WHEN json_valid(payload) THEN
                json_extract(payload, '$.source_memory_id')
                    IN (SELECT value FROM json_each(?1))
                END",
        "UPDATE relations SET explanation = NULL
          WHERE explanation IS NOT NULL
            AND source_memory_id IN (SELECT value FROM json_each(?1))",
        "UPDATE agent_activity SET detail = json_remove(detail, '$.archived.explanation')
          WHERE action IN ('relation_supersede_auto', 'relation_retire')
            AND CASE WHEN json_valid(detail) THEN
                json_extract(detail, '$.archived.explanation') IS NOT NULL
                AND json_extract(detail, '$.archived.source_memory_id')
                    IN (SELECT value FROM json_each(?1))
                END",
        "UPDATE vocab_heal_ledger SET pre_image = (
             SELECT json_group_array(json(
                        CASE WHEN json_extract(link.value, '$.source_memory_id')
                                  IN (SELECT value FROM json_each(?1))
                             THEN json_remove(link.value, '$.explanation')
                             ELSE link.value END))
               FROM json_each(vocab_heal_ledger.pre_image) link)
          WHERE kind = 'relation'
            AND CASE WHEN json_valid(pre_image) THEN EXISTS (
                SELECT 1 FROM json_each(vocab_heal_ledger.pre_image) link
                 WHERE json_extract(link.value, '$.explanation') IS NOT NULL
                   AND json_extract(link.value, '$.source_memory_id')
                       IN (SELECT value FROM json_each(?1)))
                END",
    ] {
        erased += conn
            .execute(sql, [list.as_str()])
            .await
            .map_err(db_err("delete memory quotes"))?;
    }
    let (exports, unreadable) = super::page_export::drop_source_titles_on(conn, ids).await?;
    Ok((erased + exports, unreadable))
}

/// While `on`, SQLite overwrites what a statement deletes with zeros instead
/// of leaving the text in the file's unused space.
pub(super) async fn overwrite_deleted(conn: &libsql::Connection, on: bool) {
    let pragma = if on {
        "PRAGMA secure_delete = ON"
    } else {
        "PRAGMA secure_delete = OFF"
    };
    if let Err(error) = conn.query(pragma, ()).await {
        log::warn!("[permanent_delete] {pragma}: {error}");
    }
}

/// After a permanent delete committed: empties the database's write-ahead
/// file and closes the write log's segment, which both still hold the text.
/// Best effort: the delete itself is done, and a reader that keeps the
/// write-ahead file busy only delays this to a later checkpoint.
pub(super) async fn drop_journals(conn: &libsql::Connection) {
    let folded = async {
        let mut rows = conn.query("PRAGMA wal_checkpoint(TRUNCATE)", ()).await?;
        rows.next().await.map(|_| ())
    }
    .await;
    if let Err(error) = folded {
        log::warn!("[permanent_delete] checkpoint: {error}");
    }
    let log = match MemoryDB::main_db_path(conn).await {
        Ok(path) => crate::store::write_log::registered(std::path::Path::new(&path)),
        Err(error) => {
            log::warn!("[permanent_delete] database path: {error}");
            None
        }
    };
    if let Some(Err(error)) = log.map(|log| log.close_segment()) {
        log::warn!("[permanent_delete] write log segment not closed: {error}");
    }
}

impl MemoryDB {
    /// The pages the person deleted for good that are still gone. A page id
    /// can be made again (another member restored it): then the record goes,
    /// or losing that page later would count as a delete the person asked for.
    pub async fn permanently_deleted_pages(&self) -> Result<HashSet<String>, WenlanError> {
        self.permanently_deleted("page", "id IN (SELECT id FROM pages)")
            .await
    }

    /// The memories the person deleted for good that are still gone, as
    /// [`Self::permanently_deleted_pages`].
    pub async fn permanently_deleted_memories(&self) -> Result<HashSet<String>, WenlanError> {
        self.permanently_deleted(
            "memory",
            "EXISTS (SELECT 1 FROM memories m WHERE m.source_id = permanent_deletes.id)",
        )
        .await
    }

    /// When the person deleted this `page` or `memory` for good.
    pub async fn permanently_deleted_at(
        &self,
        kind: &str,
        id: &str,
    ) -> Result<Option<i64>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT deleted_at FROM permanent_deletes WHERE kind = ?1 AND id = ?2",
                [kind, id],
            )
            .await
            .map_err(db_err("permanent delete time"))?;
        rows.next()
            .await
            .map_err(db_err("permanent delete time"))?
            .map(|row| row.get(0).map_err(db_err("permanent delete time")))
            .transpose()
    }

    async fn permanently_deleted(
        &self,
        kind: &str,
        made_again: &str,
    ) -> Result<HashSet<String>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                &format!("SELECT id, {made_again} FROM permanent_deletes WHERE kind = ?1"),
                [kind],
            )
            .await
            .map_err(db_err("permanent deletes"))?;
        let mut ids = HashSet::new();
        let mut again = false;
        while let Some(row) = rows.next().await.map_err(db_err("permanent delete row"))? {
            if row.get(1).map_err(db_err("permanent delete made again"))? {
                again = true;
            } else {
                ids.insert(row.get(0).map_err(db_err("permanent delete id"))?);
            }
        }
        drop(rows);
        if again {
            // The readable copies read a snapshot opened read-only, where this
            // fails; the live database drops the record at its own next read.
            let sql = format!("DELETE FROM permanent_deletes WHERE kind = ?1 AND {made_again}");
            if let Err(error) = conn.execute(&sql, [kind]).await {
                log::debug!("[permanent_delete] records made again kept: {error}");
            }
        }
        Ok(ids)
    }

    /// Take the words of memories the person deleted for good out of the
    /// history, links and saved exports, for the deletes made before a delete
    /// did it itself. Returns how many records changed.
    pub async fn erase_deleted_memory_words(&self) -> Result<u64, WenlanError> {
        let conn = self.conn.lock().await;
        overwrite_deleted(&conn, true).await;
        let done = async {
            let mut erased = conn
                .execute(FORGET_TITLES_SQL, [libsql::Value::Null])
                .await
                .map_err(db_err("erase deleted memory titles"))?;
            // Deletes by an earlier version are known only from the history.
            let mut rows = conn
                .query(
                    "SELECT id FROM (
                         SELECT id FROM permanent_deletes WHERE kind = 'memory'
                         UNION
                         SELECT memory_ids FROM agent_activity WHERE action = 'forget') gone
                      WHERE gone.id <> '' AND NOT EXISTS (
                            SELECT 1 FROM memories m
                             WHERE m.source = 'memory' AND m.source_id = gone.id)",
                    (),
                )
                .await
                .map_err(db_err("deleted memories"))?;
            let mut gone = HashSet::new();
            while let Some(row) = rows.next().await.map_err(db_err("deleted memory"))? {
                gone.insert(row.get(0).map_err(db_err("deleted memory id"))?);
            }
            drop(rows);
            erased += drop_quotes_on(&conn, &gone).await?.0;
            Ok::<_, WenlanError>(erased)
        }
        .await;
        overwrite_deleted(&conn, false).await;
        // An earlier step may have erased something before a later one failed.
        if !matches!(done, Ok(0)) {
            drop_journals(&conn).await;
        }
        done
    }

    /// The person deletes memory `source_id` for good.
    pub async fn delete_memory_permanently(&self, source_id: &str) -> Result<u64, WenlanError> {
        let conn = self.conn.lock().await;
        conn.execute("BEGIN", ())
            .await
            .map_err(db_err("delete memory begin"))?;
        overwrite_deleted(&conn, true).await;
        let result = async {
            // The earlier texts library sync kept of it go too.
            let earlier = Self::earlier_memory_ids(&conn, source_id).await?;
            for id in std::iter::once(source_id).chain(earlier.iter().map(String::as_str)) {
                self.delete_by_source_id_in_transaction(&conn, "memory", id, false)
                    .await?;
                record_on(&conn, "memory", id).await?;
                conn.execute(FORGET_TITLES_SQL, [id])
                    .await
                    .map_err(db_err("delete memory title"))?;
            }
            let gone = earlier.into_iter().chain([source_id.to_string()]).collect();
            let (_, unreadable_exports) = drop_quotes_on(&conn, &gone).await?;
            // The first-memory milestone quotes the memory it was fired for.
            conn.execute(
                "UPDATE onboarding_milestones SET payload = json_remove(payload, '$.preview')
                 WHERE json_valid(payload) AND json_extract(payload, '$.memory_id') = ?1",
                libsql::params![source_id],
            )
            .await
            .map_err(db_err("delete memory milestone"))?;
            Ok(unreadable_exports)
        }
        .await;
        overwrite_deleted(&conn, false).await;
        let unreadable_exports = match result {
            Ok(count) => count,
            Err(error) => {
                let _ = conn.execute("ROLLBACK", ()).await;
                return Err(error);
            }
        };
        super::commit_or_rollback(&conn)
            .await
            .map_err(db_err("delete memory commit"))?;
        drop_journals(&conn).await;
        Ok(unreadable_exports)
    }
}
