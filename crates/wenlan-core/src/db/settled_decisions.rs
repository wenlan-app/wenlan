// SPDX-License-Identifier: Apache-2.0
//! Which memories count as a settled decision (UX-HAND-7).
//!
//! Two kinds, both current: one that replaced an earlier memory, whether an
//! AI tool may replace it outright or the person accepted it, and a decision
//! the person said yes to: confirmed, or saved with their own words. A night's
//! own point carries `confirmed` without anybody's yes, so what counts is the
//! `confirmed` stability. Words that only look alike are never enough, and a
//! point still open settles nothing, whatever it replaced.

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

/// Before the id of each decision whose pages were put first ahead of the pass
/// over them all, with its date then. The pass skips it when it gets there
/// unless it changed since.
const AHEAD_KEY: &str = "contradiction_fix_ahead_v1:";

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
         AND COALESCE(m.is_recap, 0) = 0 AND m.is_open_question = 0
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

/// A plain fact someone saved: a chat often saves a correction as one that does
/// not say what it corrects. Also a decision that is not settled: one from an AI
/// app on the web carries no line of the person's.
fn saved_fact() -> String {
    format!(
        "m.source = 'memory' AND m.chunk_index = 0 AND m.memory_type IN ('fact', 'decision')
         AND m.pending_revision = 0 AND COALESCE(m.is_recap, 0) = 0 AND m.is_open_question = 0
         AND COALESCE(m.source_agent, '') <> 'folder' AND substr(m.source_id, 1, 7) <> 'import_'
         AND {self_ok} AND {not_held} AND {not_hidden} AND NOT {archived} AND NOT ({settled})",
        settled = settled(),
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
            "last_compiled = CASE WHEN stale_reason IN ('source_updated', 'source_removed') \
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

/// A memory another one replaced is no longer confirmed or held. Returns how
/// many rows of it are in `space`.
pub(super) async fn unconfirm_replaced(
    conn: &libsql::Connection,
    replaced: &str,
    space: &str,
) -> Result<u64, libsql::Error> {
    conn.execute(
        "UPDATE memories SET confirmed = 0, held_reason = NULL, held_at = NULL
          WHERE source_id = ?1 AND source = 'memory' AND space = ?2",
        libsql::params![replaced, space],
    )
    .await
}

impl MemoryDB {
    /// The standing decisions closest in meaning to a decision just saved,
    /// closest first: the ones it may take the place of. With `flagged`, also
    /// that like memory when it is a fact, and for a plain fact only that one.
    /// Never the person's own files or imported chats: this replaces none of them.
    /// Empty while no embedding model is loaded.
    pub async fn earlier_decisions(
        &self,
        saved: &str,
        content: &str,
        scope: &ReadScope,
        limit: usize,
        flagged: Option<&str>,
    ) -> Result<Vec<wenlan_types::responses::EarlierDecision>, WenlanError> {
        let Some(vector) = self.search_vector_sql(content)? else {
            return Ok(Vec::new());
        };
        let mut conditions = vec![format!(
            "m.source = 'memory' AND m.chunk_index = 0
             AND ((m.memory_type = 'decision'
                   AND EXISTS (SELECT 1 FROM memories new WHERE new.source_id = ?
                                  AND new.source = 'memory' AND new.memory_type = 'decision'))
                  OR (m.memory_type IN ('decision', 'fact') AND m.source_id = ?
                      AND COALESCE(m.source_agent, '') NOT IN ('folder', 'obsidian', 'logseq')
                      AND substr(m.source_id, 1, 7) <> 'import_'))
             AND m.pending_revision = 0 AND m.embedding IS NOT NULL
             AND COALESCE(m.is_recap, 0) = 0
             AND {} AND {} AND {} AND NOT {} AND m.source_id <> ?",
            super::not_self_archived("m"),
            super::not_held("m"),
            super::not_hidden_by_superseder(&ReadScope::Global, "m"),
            super::superseder_archives(&ReadScope::Global, "m"),
        )];
        let mut values = vec![
            libsql::Value::Text(saved.to_string()),
            libsql::Value::Text(flagged.unwrap_or_default().to_string()),
            libsql::Value::Text(saved.to_string()),
        ];
        super::push_read_scope_filter_folded(scope, "m.space", &mut conditions, &mut values);
        values.push(libsql::Value::Text(vector));
        values.push(libsql::Value::Integer(limit as i64));
        let sql = format!(
            "SELECT m.source_id, m.content, m.last_modified FROM memories m WHERE {}
              ORDER BY vector_distance_cos(m.embedding, vector32(?)), m.source_id LIMIT ?",
            conditions.join(" AND "),
        );
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("earlier decisions: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(&sql, libsql::params_from_iter(values))
            .await
            .map_err(err)?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            found.push(wenlan_types::responses::EarlierDecision {
                source_id: row.get(0).map_err(err)?,
                content: row.get(1).map_err(err)?,
                saved_at: row.get(2).map_err(err)?,
            });
        }
        Ok(found)
    }

    /// Let the decision or fact `saved` take the place of `replaced`, as if it had been
    /// saved that way. Its date moves to now, so the pages that relied on the
    /// earlier one are looked at, and so does the earlier one's, which tells
    /// when it was replaced. `false` when either does not stand on its own, or
    /// `saved` is itself one that `replaced` came after. Asked twice, it is
    /// done once.
    pub async fn replace_with_saved(
        &self,
        saved: &str,
        replaced: &str,
    ) -> Result<bool, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("replace with saved: {e}"));
        let conn = self.conn.lock().await;
        conn.execute("BEGIN", ()).await.map_err(err)?;
        let done = async {
            let mut rows = conn
                .query(
                    "SELECT 1 FROM memories WHERE source_id = ?1 AND source = 'memory'
                        AND supersedes = ?2 LIMIT 1",
                    libsql::params![saved, replaced],
                )
                .await
                .map_err(err)?;
            if rows.next().await.map_err(err)?.is_some() {
                return Ok(true);
            }
            drop(rows);
            let stands = format!(
                "m.source = 'memory' AND m.pending_revision = 0 AND {} AND {} AND {} AND NOT {}",
                super::not_self_archived("m"),
                super::not_held("m"),
                super::not_hidden_by_superseder(&ReadScope::Global, "m"),
                super::superseder_archives(&ReadScope::Global, "m"),
            );
            let now = chrono::Utc::now().timestamp();
            let linked = conn
                .execute(
                    &format!(
                        "WITH RECURSIVE earlier(id) AS (
                             SELECT ?2 UNION
                             SELECT o.supersedes FROM memories o JOIN earlier e
                                 ON o.source_id = e.id WHERE o.supersedes IS NOT NULL)
                         UPDATE memories SET supersedes = ?2, last_modified = ?3
                          WHERE source_id = ?1 AND source = 'memory' AND supersedes IS NULL
                            AND ?1 NOT IN (SELECT id FROM earlier)
                            AND EXISTS (SELECT 1 FROM memories m
                                         WHERE m.source_id = ?1 AND m.chunk_index = 0
                                           AND m.memory_type IN ('decision', 'fact') AND {stands})
                            AND EXISTS (SELECT 1 FROM memories m
                                         WHERE m.source_id = ?2 AND m.chunk_index = 0 AND {stands})"
                    ),
                    libsql::params![saved, replaced, now],
                )
                .await
                .map_err(err)?;
            if linked == 0 {
                return Ok(false);
            }
            conn.execute(
                "UPDATE memories SET last_modified = ?2 WHERE source_id = ?1 AND source = 'memory'",
                libsql::params![replaced, now],
            )
            .await
            .map_err(err)?;
            let mut rows = conn
                .query(
                    "SELECT space FROM memories WHERE source_id = ?1 AND source = 'memory' LIMIT 1",
                    libsql::params![saved],
                )
                .await
                .map_err(err)?;
            let space: Option<String> = match rows.next().await.map_err(err)? {
                Some(row) => row.get(0).map_err(err)?,
                None => None,
            };
            drop(rows);
            let space = space.unwrap_or_else(|| super::UNFILED_SPACE_ID.to_string());
            if unconfirm_replaced(&conn, replaced, &space)
                .await
                .map_err(err)?
                > 0
            {
                Self::replace_memory_page_dependency_in_transaction(&conn, replaced, saved).await?;
            }
            Ok::<bool, WenlanError>(true)
        }
        .await;
        match done {
            Ok(true) => {
                super::commit_or_rollback(&conn).await.map_err(err)?;
            }
            _ => {
                let _ = conn.execute("ROLLBACK", ()).await;
            }
        }
        done
    }

    /// When a memory was first written down: one from another computer only
    /// arrived here later. Long ago for an imported one, whose day is unknown.
    pub(crate) async fn first_written(&self, id: &str) -> Result<i64, WenlanError> {
        if id.starts_with("import_") {
            return Ok(0);
        }
        let sql = "SELECT MIN(last_modified, COALESCE(created_at, last_modified)) FROM memories
                    WHERE source_id = ?1 AND source = 'memory' AND chunk_index = 0";
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("first written: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn.query(sql, [id]).await.map_err(err)?;
        match rows.next().await.map_err(err)? {
            Some(row) => row.get(0).map_err(err),
            None => Ok(0),
        }
    }

    /// Whether this memory is a settled decision.
    pub(crate) async fn is_settled(&self, id: &str) -> Result<bool, WenlanError> {
        let sql = format!(
            "SELECT 1 FROM memories m WHERE m.source_id = ?1 AND {}",
            settled()
        );
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("is settled: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn.query(&sql, [id]).await.map_err(err)?;
        Ok(rows.next().await.map_err(err)?.is_some())
    }

    /// The first plain fact saved after `cursor`, oldest first.
    pub(crate) async fn next_saved_fact(
        &self,
        cursor: &DecisionCursor,
    ) -> Result<Option<DecisionCursor>, WenlanError> {
        self.next_one(&saved_fact(), cursor).await
    }

    /// How many plain facts [`Self::next_saved_fact`] would still give.
    pub(crate) async fn count_saved_facts(
        &self,
        cursor: &DecisionCursor,
    ) -> Result<usize, WenlanError> {
        let sql = format!(
            "SELECT COUNT(*) FROM memories m
              WHERE (m.last_modified > ?1 OR (m.last_modified = ?1 AND m.source_id > ?2)) AND {}",
            saved_fact()
        );
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("saved facts: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(&sql, libsql::params![cursor.at, cursor.id.as_str()])
            .await
            .map_err(err)?;
        let count: i64 = match rows.next().await.map_err(err)? {
            Some(row) => row.get(0).map_err(err)?,
            None => 0,
        };
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// The first decision settled after `cursor`, oldest first.
    pub async fn next_settled_decision(
        &self,
        cursor: &DecisionCursor,
    ) -> Result<Option<DecisionCursor>, WenlanError> {
        self.next_one(&settled(), cursor).await
    }

    /// The first memory after `cursor` of which `such` is so.
    async fn next_one(
        &self,
        such: &str,
        cursor: &DecisionCursor,
    ) -> Result<Option<DecisionCursor>, WenlanError> {
        let sql = format!(
            "SELECT m.last_modified, m.source_id FROM memories m
              WHERE (m.last_modified > ?1 OR (m.last_modified = ?1 AND m.source_id > ?2))
                AND {}
              ORDER BY m.last_modified, m.source_id LIMIT 1",
            such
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
                AND NOT EXISTS (SELECT 1 FROM app_metadata
                                 WHERE key = ?4 || m.source_id
                                   AND value = CAST(m.last_modified AS TEXT))
                AND {}",
            settled()
        );
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("unchecked decisions: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                &sql,
                libsql::params![cursor.at, cursor.id.as_str(), CONFIRMED_KEY, AHEAD_KEY],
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

    /// This decision, when it took another one's place and nothing took its own.
    pub async fn decision_that_replaced(
        &self,
        id: &str,
    ) -> Result<Option<DecisionCursor>, WenlanError> {
        let sql = format!(
            "SELECT m.last_modified FROM memories m
              WHERE m.source_id = ?1 AND m.supersedes IS NOT NULL AND {} LIMIT 1",
            settled()
        );
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("replacing decision: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn.query(&sql, libsql::params![id]).await.map_err(err)?;
        let Some(row) = rows.next().await.map_err(err)? else {
            return Ok(None);
        };
        Ok(Some(DecisionCursor {
            at: row.get(0).map_err(err)?,
            id: id.to_string(),
        }))
    }

    /// This decision's pages were put first before its turn came.
    pub(crate) async fn checked_ahead(&self, decision: &DecisionCursor) -> Result<(), WenlanError> {
        self.checked_confirmed_decision(&decision.id).await?;
        let key = format!("{AHEAD_KEY}{}", decision.id);
        self.set_app_metadata(&key, &decision.at.to_string()).await
    }

    /// Whether they were, as the decision still stands. Its turn came, so that
    /// is forgotten.
    pub(crate) async fn take_checked_ahead(
        &self,
        decision: &DecisionCursor,
    ) -> Result<bool, WenlanError> {
        let key = format!("{AHEAD_KEY}{}", decision.id);
        let was = self.get_app_metadata(&key).await?;
        if was.is_some() {
            let conn = self.conn.lock().await;
            conn.execute(
                "DELETE FROM app_metadata WHERE key = ?1",
                libsql::params![key],
            )
            .await
            .map_err(|e| WenlanError::VectorDb(format!("checked ahead: {e}")))?;
        }
        Ok(was.is_some_and(|at| at == decision.at.to_string()))
    }

    /// Record the decision one version of a page was changed for.
    pub(crate) async fn note_page_decision(
        &self,
        page_id: &str,
        version: i64,
        decision: &str,
    ) -> Result<(), WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("note page decision: {e}"));
        let conn = self.conn.lock().await;
        conn.execute(
            "UPDATE pages SET changelog = (
                 SELECT json_group_array(json(CASE
                            WHEN json_extract(value, '$.version') = ?2
                            THEN json_set(value, '$.decision', ?3) ELSE value END))
                   FROM (SELECT value FROM json_each(pages.changelog) ORDER BY key))
              WHERE id = ?1 AND json_valid(changelog)",
            libsql::params![page_id, version, decision],
        )
        .await
        .map_err(err)?;
        Ok(())
    }

    /// The active pages ever written from a memory this one replaced, itself or
    /// through others, the latest changed first.
    pub(crate) async fn pages_from_replaced(&self, id: &str) -> Result<Vec<String>, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("pages from replaced: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "WITH RECURSIVE replaced(id) AS (
                   SELECT supersedes FROM memories
                    WHERE source_id = ?1 AND chunk_index = 0 AND supersedes IS NOT NULL
                   UNION
                   SELECT m.supersedes FROM replaced
                     JOIN memories m ON m.source_id = replaced.id AND m.chunk_index = 0
                    WHERE m.supersedes IS NOT NULL
                 )
                 SELECT p.id FROM pages p
                  WHERE p.status = 'active'
                    AND EXISTS (SELECT 1 FROM edges
                                 WHERE edge_type = 'cites' AND src_kind = 'page' AND src_id = p.id
                                   AND dst_kind = 'memory'
                                   AND dst_id IN (SELECT id FROM replaced))
                  ORDER BY p.last_modified DESC, p.id",
                libsql::params![id],
            )
            .await
            .map_err(err)?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            found.push(row.get(0).map_err(err)?);
        }
        Ok(found)
    }

    /// How often a memory took another's place at or after `since`, from this
    /// one back over those it replaced in turn. One only edited since does not
    /// count: it has to be saved then, or accepted then, which dates the one it
    /// replaced.
    pub async fn replacements_since(&self, id: &str, since: i64) -> Result<usize, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("replacements since: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "WITH RECURSIVE replaced(id) AS (
                   SELECT ?1
                   UNION
                   SELECT m.supersedes FROM replaced
                     JOIN memories m ON m.source_id = replaced.id AND m.chunk_index = 0
                     LEFT JOIN memories old
                       ON old.source_id = m.supersedes AND old.chunk_index = 0
                    WHERE m.supersedes IS NOT NULL
                      AND (m.created_at >= ?2 OR old.last_modified >= ?2)
                 )
                 SELECT COUNT(*) - 1 FROM replaced",
                libsql::params![id, since],
            )
            .await
            .map_err(err)?;
        let count: i64 = match rows.next().await.map_err(err)? {
            Some(row) => row.get(0).map_err(err)?,
            None => 0,
        };
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// Whether a memory that took this one's place, at once or through others,
    /// stands.
    pub(crate) async fn replaced_by_one_that_stands(&self, id: &str) -> Result<bool, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("replaced by: {e}"));
        let mut later = Vec::new();
        {
            let conn = self.conn.lock().await;
            let mut rows = conn
                .query(
                    "WITH RECURSIVE later(id) AS (
                       SELECT source_id FROM memories
                        WHERE source = 'memory' AND supersedes = ?1 AND chunk_index = 0
                       UNION
                       SELECT m.source_id FROM later
                         JOIN memories m ON m.supersedes = later.id
                        WHERE m.source = 'memory' AND m.chunk_index = 0)
                     SELECT id FROM later",
                    libsql::params![id],
                )
                .await
                .map_err(err)?;
            while let Some(row) = rows.next().await.map_err(err)? {
                later.push(row.get::<String>(0).map_err(err)?);
            }
        }
        for id in later {
            if self.memory_stands(&id).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the page was ever written from a memory this one replaced, itself
    /// or through others.
    pub(crate) async fn replaced_a_source_of(
        &self,
        id: &str,
        page_id: &str,
    ) -> Result<bool, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("replaced a source: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "WITH RECURSIVE replaced(id) AS (
                   SELECT supersedes FROM memories
                    WHERE source_id = ?1 AND chunk_index = 0 AND supersedes IS NOT NULL
                   UNION
                   SELECT m.supersedes FROM replaced
                     JOIN memories m ON m.source_id = replaced.id AND m.chunk_index = 0
                    WHERE m.supersedes IS NOT NULL
                 )
                 SELECT 1 FROM edges
                  WHERE edge_type = 'cites' AND src_kind = 'page' AND src_id = ?2
                    AND dst_kind = 'memory' AND dst_id IN (SELECT id FROM replaced)
                  LIMIT 1",
                libsql::params![id, page_id],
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
        place: &ReadScope,
        since: i64,
    ) -> Result<std::collections::HashSet<String>, WenlanError> {
        let sql = format!(
            "SELECT m.source_id FROM memories m
              WHERE (?1 IS NULL OR COALESCE(m.space, '{unfiled}') = ?1)
                AND m.last_modified >= ?2 AND {}",
            settled(),
            unfiled = super::UNFILED_SPACE_ID
        );
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("settled decisions: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(&sql, libsql::params![place.stored_space(), since])
            .await
            .map_err(err)?;
        let mut out = std::collections::HashSet::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            out.insert(row.get(0).map_err(err)?);
        }
        Ok(out)
    }
}
