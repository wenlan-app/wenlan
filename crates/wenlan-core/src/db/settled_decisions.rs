// SPDX-License-Identifier: Apache-2.0
//! Which memories count as a settled decision (UX-HAND-7).
//!
//! Two kinds, both current: one that replaced an earlier memory, whether an
//! AI tool may replace it outright or the person accepted it, and a decision
//! the person said yes to: confirmed, or saved with their own words. A night's
//! own point carries `confirmed` without anybody's yes, so what counts is the
//! `confirmed` stability. Words that only look alike are never enough.

use super::{MemoryDB, WenlanError};
use crate::contradiction_fix::HELD;
use crate::read_scope::ReadScope;

/// The last decision looked at: when it was settled, then its id.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DecisionCursor {
    pub at: i64,
    pub id: String,
}

/// Before the id of each decision confirmed and not yet checked against its
/// closest pages.
const CONFIRMED_KEY: &str = "contradiction_fix_confirmed_v1:";

/// Remember a decision that is about to be confirmed; no-op for any other
/// memory and for one that already was.
pub(super) async fn note_confirmation(
    conn: &libsql::Connection,
    source_id: &str,
) -> Result<(), WenlanError> {
    conn.execute(
        "INSERT OR IGNORE INTO app_metadata (key, value)
         SELECT ?1 || source_id, '' FROM memories
          WHERE source_id = ?2 AND source = 'memory' AND chunk_index = 0
            AND memory_type = 'decision' AND COALESCE(stability, 'new') <> 'confirmed'",
        libsql::params![CONFIRMED_KEY, source_id],
    )
    .await
    .map_err(|e| WenlanError::VectorDb(format!("note confirmation: {e}")))?;
    Ok(())
}

fn settled() -> String {
    format!(
        "m.source = 'memory' AND m.chunk_index = 0 AND m.pending_revision = 0
         AND COALESCE(m.is_recap, 0) = 0
         AND {self_ok} AND {not_held} AND {not_hidden} AND NOT {archived}
         AND (m.supersedes IS NOT NULL
              OR (m.memory_type = 'decision'
                  AND (m.stability = 'confirmed'
                       OR EXISTS (SELECT 1 FROM json_each(COALESCE(m.said_excerpt, '[]')) line
                                   WHERE json_extract(line.value, '$.speaker') = 'you'))))",
        self_ok = super::not_self_archived("m"),
        not_held = super::not_held("m"),
        not_hidden = super::not_hidden_by_superseder(&ReadScope::Global, "m"),
        archived = super::superseder_archives(&ReadScope::Global, "m"),
    )
}

/// A page update for a write that read no sources: a page waiting for one that
/// changed keeps the day it was last checked against them, and one held for the
/// sentence check stays held. Without that the change would look checked and
/// never reach the page.
pub(super) fn keep_waiting(update: &str) -> String {
    update
        .replace(
            "last_compiled = ?3,",
            "last_compiled = CASE WHEN stale_reason = 'source_updated' \
             THEN last_compiled ELSE ?3 END,",
        )
        .replace(
            "refresh_blocked_reason = NULL,",
            &format!(
                "refresh_blocked_reason = CASE WHEN refresh_blocked_reason = '{HELD}' \
                 THEN refresh_blocked_reason END,"
            ),
        )
}

impl MemoryDB {
    /// The first decision settled after `cursor`, oldest first.
    pub async fn next_settled_decision(
        &self,
        cursor: &DecisionCursor,
    ) -> Result<Option<DecisionCursor>, WenlanError> {
        let sql = format!(
            "SELECT m.last_modified, m.source_id FROM memories m
              WHERE (m.last_modified > ?1 OR (m.last_modified = ?1 AND m.source_id > ?2))
                AND {}
              ORDER BY m.last_modified, m.source_id LIMIT 1",
            settled()
        );
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("next settled decision: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(&sql, libsql::params![cursor.at, cursor.id.as_str()])
            .await
            .map_err(err)?;
        let Some(row) = rows.next().await.map_err(err)? else {
            return Ok(None);
        };
        Ok(Some(DecisionCursor {
            at: row.get(0).map_err(err)?,
            id: row.get(1).map_err(err)?,
        }))
    }

    /// How many decisions [`Self::next_settled_decision`] and
    /// [`Self::next_confirmed_decision`] would still give.
    pub async fn count_unchecked_decisions(
        &self,
        cursor: &DecisionCursor,
    ) -> Result<usize, WenlanError> {
        let sql = format!(
            "SELECT COUNT(*) FROM memories m
              WHERE (m.last_modified > ?1 OR (m.last_modified = ?1 AND m.source_id > ?2)
                     OR EXISTS (SELECT 1 FROM app_metadata WHERE key = ?3 || m.source_id))
                AND {}",
            settled()
        );
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("unchecked decisions: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                &sql,
                libsql::params![cursor.at, cursor.id.as_str(), CONFIRMED_KEY],
            )
            .await
            .map_err(err)?;
        let count: i64 = match rows.next().await.map_err(err)? {
            Some(row) => row.get(0).map_err(err)?,
            None => 0,
        };
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// A decision the person said yes to that waits for its closest pages:
    /// confirming keeps a memory's date, so [`Self::next_settled_decision`]
    /// may have gone by it. One that no longer counts is dropped here.
    pub async fn next_confirmed_decision(&self) -> Result<Option<String>, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("confirmed decision: {e}"));
        let conn = self.conn.lock().await;
        conn.execute(
            &format!(
                "DELETE FROM app_metadata WHERE substr(key, 1, length(?1)) = ?1
                   AND NOT EXISTS (SELECT 1 FROM memories m
                                    WHERE ?1 || m.source_id = app_metadata.key AND {})",
                settled()
            ),
            libsql::params![CONFIRMED_KEY],
        )
        .await
        .map_err(err)?;
        let mut rows = conn
            .query(
                "SELECT substr(key, length(?1) + 1) FROM app_metadata
                  WHERE substr(key, 1, length(?1)) = ?1 ORDER BY rowid LIMIT 1",
                libsql::params![CONFIRMED_KEY],
            )
            .await
            .map_err(err)?;
        match rows.next().await.map_err(err)? {
            Some(row) => Ok(Some(row.get(0).map_err(err)?)),
            None => Ok(None),
        }
    }

    /// The pages closest to this confirmed decision were checked.
    pub async fn checked_confirmed_decision(&self, id: &str) -> Result<(), WenlanError> {
        let conn = self.conn.lock().await;
        conn.execute(
            "DELETE FROM app_metadata WHERE key = ?1 || ?2",
            libsql::params![CONFIRMED_KEY, id],
        )
        .await
        .map_err(|e| WenlanError::VectorDb(format!("checked confirmed decision: {e}")))?;
        Ok(())
    }

    /// Whether this memory took another's place at or after `since`, rather
    /// than only being edited since: it was saved then, or accepted then,
    /// which dates the one it replaced.
    pub async fn replaced_another_since(&self, id: &str, since: i64) -> Result<bool, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("replaced since: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT 1 FROM memories m
                   LEFT JOIN memories old ON old.source_id = m.supersedes AND old.chunk_index = 0
                  WHERE m.source_id = ?1 AND m.chunk_index = 0 AND m.supersedes IS NOT NULL
                    AND (m.created_at >= ?2 OR old.last_modified >= ?2)",
                libsql::params![id, since],
            )
            .await
            .map_err(err)?;
        Ok(rows.next().await.map_err(err)?.is_some())
    }

    /// Date every memory this many seconds earlier.
    #[cfg(test)]
    pub(crate) async fn age_memories(&self, seconds: i64) {
        let conn = self.conn.lock().await;
        conn.execute(
            "UPDATE memories SET created_at = created_at - ?1, last_modified = last_modified - ?1",
            libsql::params![seconds],
        )
        .await
        .unwrap();
    }

    /// Mark a page outdated again after a write to a part of it, with the date
    /// it was last brought up to date as a whole.
    pub(crate) async fn keep_page_outdated(
        &self,
        page_id: &str,
        last_compiled: &str,
        reason: &str,
    ) -> Result<(), WenlanError> {
        let conn = self.conn.lock().await;
        conn.execute(
            "UPDATE pages SET last_compiled = ?2, stale_reason = COALESCE(stale_reason, ?3)
              WHERE id = ?1",
            libsql::params![page_id, last_compiled, reason],
        )
        .await
        .map_err(|e| WenlanError::VectorDb(format!("keep page outdated: {e}")))?;
        Ok(())
    }

    /// The decisions of `space` settled at or after `since`.
    pub async fn settled_decisions_since(
        &self,
        space: &str,
        since: i64,
    ) -> Result<std::collections::HashSet<String>, WenlanError> {
        let sql = format!(
            "SELECT m.source_id FROM memories m
              WHERE m.space = ?1 AND m.last_modified >= ?2 AND {}",
            settled()
        );
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("settled decisions: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(&sql, libsql::params![space, since])
            .await
            .map_err(err)?;
        let mut out = std::collections::HashSet::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            out.insert(row.get(0).map_err(err)?);
        }
        Ok(out)
    }
}
