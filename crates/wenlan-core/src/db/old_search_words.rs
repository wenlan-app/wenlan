// SPDX-License-Identifier: Apache-2.0
//! What was searched for is forgotten after [`SEARCH_WORDS_KEPT_DAYS`]
//! (docs/PRIVACY.md). That a search happened, by whom, when and what it
//! found stays in `agent_activity`. The file copy follows the database, and
//! the write log starts a new segment every day.

use super::MemoryDB;
use crate::error::WenlanError;

/// Qi-Xuan chose 90 days, 2026-12-23.
pub const SEARCH_WORDS_KEPT_DAYS: i64 = 90;

/// Rows per statement, so a first run over years of searches does not hold
/// the one connection for long.
const ROWS_AT_ONCE: i64 = 2_000;

impl MemoryDB {
    /// Erase the words of every search older than [`SEARCH_WORDS_KEPT_DAYS`]:
    /// blank in the activity history, and the row gone from a conversation's
    /// "looked up" list, which is only the words. Returns how many.
    pub async fn erase_old_search_words(&self, now_epoch: i64) -> Result<u64, WenlanError> {
        let cutoff = now_epoch - SEARCH_WORDS_KEPT_DAYS * 24 * 60 * 60;
        let failed = |e| WenlanError::VectorDb(format!("erase old search words: {e}"));
        let mut erased = 0;
        for statement in [
            "UPDATE agent_activity SET query = '' WHERE id IN (
                 SELECT id FROM agent_activity
                  WHERE timestamp < ?1 AND action = 'search' AND query <> '' LIMIT ?2)",
            "DELETE FROM session_reads WHERE id IN (
                 SELECT id FROM session_reads
                  WHERE created_at < ?1 AND kind = 'recall' LIMIT ?2)",
        ] {
            loop {
                let conn = self.conn.lock().await;
                // Without this SQLite leaves the words of these rows in the
                // file's freed space.
                conn.execute_batch("PRAGMA secure_delete = ON")
                    .await
                    .map_err(failed)?;
                let done = conn
                    .execute(statement, libsql::params![cutoff, ROWS_AT_ONCE])
                    .await;
                let reset = conn.execute_batch("PRAGMA secure_delete = OFF").await;
                drop(conn);
                let rows = done.map_err(failed)?;
                reset.map_err(failed)?;
                erased += rows;
                if rows < ROWS_AT_ONCE as u64 {
                    break;
                }
            }
        }
        Ok(erased)
    }
}
