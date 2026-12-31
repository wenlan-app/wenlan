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

/// The kinds of memory that give an answer a newer save can change.
const ANSWER_KINDS: &str = "'decision', 'fact', 'preference', 'lesson', 'gotcha'";

/// One the person confirmed as a way of working: an AI tool's newer version
/// waits for their yes, so nothing links over it. For the alias `m`.
const CONFIRMED_WAY: &str = "(m.memory_type NOT IN ('decision', 'fact')
     AND (COALESCE(m.confirmed, 0) = 1 OR COALESCE(m.stability, 'new') = 'confirmed'))";

/// Before the id of each decision confirmed and not yet checked against its
/// closest pages.
const CONFIRMED_KEY: &str = "contradiction_fix_confirmed_v1:";

/// Before the id of each decision saved without a word on whether it replaces
/// an earlier one that it reads like.
const UNNAMED_KEY: &str = "contradiction_fix_unnamed_v1:";

/// How many memories, and how many Brief lines, an AI tool is shown that may
/// still give a replaced answer.
const STILL_SAID: usize = 3;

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

async fn is_forgotten(conn: &libsql::Connection, id: &str) -> Result<bool, libsql::Error> {
    let mut rows = conn
        .query(
            "SELECT 1 FROM memories WHERE source_id = ?1 AND source = 'memory'
                AND supersede_mode = 'evicted' LIMIT 1",
            libsql::params![id],
        )
        .await?;
    Ok(rows.next().await?.is_some())
}

async fn forget_unnamed(conn: &libsql::Connection, saved: &str) -> Result<(), libsql::Error> {
    conn.execute(
        "DELETE FROM app_metadata WHERE key = ?1 || ?2",
        libsql::params![UNNAMED_KEY, saved],
    )
    .await?;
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
    /// that like memory whatever its kind, and for a plain fact only that one;
    /// for a decision, one of another kind takes no decision's place here
    /// ([`Self::earlier_answers_of_another_kind`] finds it).
    /// With `replaced`, find standing decisions and facts closest to the old
    /// answer instead, excluding later memories and any the person confirmed.
    /// Never a fact of the person's own files or imported chats.
    /// Empty while no embedding model is loaded.
    pub async fn earlier_decisions(
        &self,
        saved: &str,
        content: &str,
        replaced: Option<&str>,
        scope: &ReadScope,
        limit: usize,
        flagged: Option<&str>,
    ) -> Result<Vec<wenlan_types::responses::EarlierDecision>, WenlanError> {
        let Some(vector) = self.search_vector_sql(replaced.unwrap_or(content))? else {
            return Ok(Vec::new());
        };
        let mut conditions = vec![format!(
            "m.source = 'memory' AND m.chunk_index = 0
             AND ((m.memory_type = 'decision'
                   AND EXISTS (SELECT 1 FROM memories new WHERE new.source_id = ?
                                  AND new.source = 'memory' AND new.memory_type = 'decision'))
                  OR (m.memory_type IN ({ANSWER_KINDS}) AND NOT {CONFIRMED_WAY}
                      AND (? OR m.source_id = ?)
                      AND (? OR m.memory_type = 'decision' OR NOT EXISTS
                           (SELECT 1 FROM memories new WHERE new.source_id = ? AND new.memory_type = 'decision'))
                      AND COALESCE(m.source_agent, '') NOT IN ('folder', 'obsidian', 'logseq')
                      AND substr(m.source_id, 1, 7) <> 'import_'))
             AND m.pending_revision = 0 AND m.embedding IS NOT NULL
             AND COALESCE(m.is_recap, 0) = 0 AND m.is_open_question = 0
             AND {} AND {} AND {} AND NOT {} AND m.source_id <> ?",
            super::not_self_archived("m"),
            super::not_held("m"),
            super::not_hidden_by_superseder(&ReadScope::Global, "m"),
            super::superseder_archives(&ReadScope::Global, "m"),
        )];
        let mut values = vec![
            libsql::Value::Text(saved.to_string()),
            libsql::Value::Integer(i64::from(replaced.is_some())),
            libsql::Value::Text(flagged.unwrap_or_default().to_string()),
            libsql::Value::Integer(i64::from(replaced.is_some())),
            libsql::Value::Text(saved.to_string()),
            libsql::Value::Text(saved.to_string()),
        ];
        if replaced.is_some() {
            // These may be forgotten: never one saved since, which may be the
            // newest answer, nor one the person said yes to, nor one that
            // replaced another, which would come back.
            conditions.push(
                "COALESCE(m.stability, 'new') <> 'confirmed' AND m.supersedes IS NULL
                 AND (m.created_at, m.rowid) < (SELECT s.created_at, s.rowid FROM memories s
                                       WHERE s.source_id = ? AND s.source = 'memory'
                                         AND s.chunk_index = 0)"
                    .to_string(),
            );
            values.push(libsql::Value::Text(saved.to_string()));
        }
        self.closest_first(conditions, values, vector, scope, limit)
            .await
    }

    /// The standing memories closest in meaning to one just saved that
    /// [`Self::earlier_decisions`] leaves out for their kind: a decision often
    /// changes what was kept as a preference or a fact, and the other way
    /// round. None the person confirmed as a way of working, which waits for
    /// their own yes, and nothing of their files or imported chats.
    /// Empty for a plain fact, which there are too many of.
    pub async fn earlier_answers_of_another_kind(
        &self,
        saved: &str,
        content: &str,
        scope: &ReadScope,
        limit: usize,
    ) -> Result<Vec<wenlan_types::responses::EarlierDecision>, WenlanError> {
        let Some(vector) = self.search_vector_sql(content)? else {
            return Ok(Vec::new());
        };
        let conditions = vec![format!(
            "m.source = 'memory' AND m.chunk_index = 0 AND m.memory_type IN ({ANSWER_KINDS})
             AND EXISTS (SELECT 1 FROM memories new
                          WHERE new.source_id = ? AND new.source = 'memory'
                            AND new.memory_type IN ({ANSWER_KINDS}) AND new.memory_type <> 'fact'
                            AND NOT (new.memory_type = 'decision' AND m.memory_type = 'decision'))
             AND NOT {CONFIRMED_WAY}
             AND COALESCE(m.source_agent, '') NOT IN ('folder', 'obsidian', 'logseq')
             AND substr(m.source_id, 1, 7) <> 'import_'
             AND m.pending_revision = 0 AND m.embedding IS NOT NULL
             AND COALESCE(m.is_recap, 0) = 0 AND m.is_open_question = 0
             AND {} AND {} AND {} AND NOT {} AND m.source_id <> ?",
            super::not_self_archived("m"),
            super::not_held("m"),
            super::not_hidden_by_superseder(&ReadScope::Global, "m"),
            super::superseder_archives(&ReadScope::Global, "m"),
        )];
        let values = vec![
            libsql::Value::Text(saved.to_string()),
            libsql::Value::Text(saved.to_string()),
        ];
        self.closest_first(conditions, values, vector, scope, limit)
            .await
    }

    async fn closest_first(
        &self,
        mut conditions: Vec<String>,
        mut values: Vec<libsql::Value>,
        vector: String,
        scope: &ReadScope,
        limit: usize,
    ) -> Result<Vec<wenlan_types::responses::EarlierDecision>, WenlanError> {
        super::push_read_scope_filter_folded(scope, "m.space", &mut conditions, &mut values);
        values.push(libsql::Value::Text(vector));
        values.push(libsql::Value::Integer(limit as i64));
        let sql = format!(
            "SELECT m.source_id, m.content, m.last_modified, m.space FROM memories m WHERE {}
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
                space: row
                    .get::<Option<String>>(3)
                    .map_err(err)?
                    .filter(|space| space != super::UNFILED_SPACE_ID),
            });
        }
        drop(rows);
        let mut texts: Vec<_> = found
            .iter()
            .map(|m| (m.source_id.clone(), m.content.clone()))
            .collect();
        super::whole_texts::fill(&conn, &mut texts).await?;
        for (memory, (_, text)) in found.iter_mut().zip(texts) {
            memory.content = text;
        }
        Ok(found)
    }

    /// Of `earlier`, the ones that share at least half their words with
    /// `content`: a decision about the same thing.
    pub fn reads_like(
        content: &str,
        earlier: Vec<wenlan_types::responses::EarlierDecision>,
    ) -> Vec<wenlan_types::responses::EarlierDecision> {
        use crate::faithfulness::{content_tokens, overlap_fraction};
        let alike = |of: &str, with: &str| {
            content_tokens(of).len() >= 2 && overlap_fraction(of, with) >= 0.5
        };
        earlier
            .into_iter()
            .filter(|e| alike(content, &e.content) || alike(&e.content, content))
            .collect()
    }

    /// Remember that `saved` reads like an earlier decision and the tool that
    /// saved it has not said that it replaces one.
    pub async fn note_unnamed_decision(&self, saved: &str) -> Result<(), WenlanError> {
        self.set_app_metadata(&format!("{UNNAMED_KEY}{saved}"), "")
            .await
    }

    /// The decisions [`Self::note_unnamed_decision`] kept, oldest first.
    pub(crate) async fn unnamed_decisions(&self) -> Result<Vec<String>, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("unnamed decisions: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT substr(key, length(?1) + 1) FROM app_metadata
                  WHERE substr(key, 1, length(?1)) = ?1
                  ORDER BY (SELECT created_at FROM memories
                             WHERE source_id = substr(key, length(?1) + 1) LIMIT 1), key",
                libsql::params![UNNAMED_KEY],
            )
            .await
            .map_err(err)?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            found.push(row.get(0).map_err(err)?);
        }
        Ok(found)
    }

    /// Whether `earlier` was saved before `saved` and the person never said yes
    /// to it: only then may a model decide that it is replaced.
    pub(crate) async fn may_replace_unasked(
        &self,
        saved: &str,
        earlier: &str,
    ) -> Result<bool, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("may replace unasked: {e}"));
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT 1 FROM memories new, memories old
                  WHERE new.source_id = ?1 AND new.source = 'memory' AND new.chunk_index = 0
                    AND old.source_id = ?2 AND old.source = 'memory' AND old.chunk_index = 0
                    AND new.supersedes IS NULL AND new.space IS old.space
                    AND (old.created_at, old.rowid) < (new.created_at, new.rowid)
                    AND COALESCE(old.stability, 'new') <> 'confirmed'",
                libsql::params![saved, earlier],
            )
            .await
            .map_err(err)?;
        Ok(rows.next().await.map_err(err)?.is_some())
    }

    #[cfg(test)]
    pub(crate) async fn set_created_at_for_test(&self, id: &str, at: i64) {
        self.conn
            .lock()
            .await
            .execute(
                "UPDATE memories SET created_at = ?2 WHERE source_id = ?1",
                libsql::params![id, at],
            )
            .await
            .unwrap();
    }

    pub(crate) async fn checked_unnamed_decision(&self, saved: &str) -> Result<(), WenlanError> {
        let conn = self.conn.lock().await;
        forget_unnamed(&conn, saved)
            .await
            .map_err(|e| WenlanError::VectorDb(format!("checked unnamed decision: {e}")))
    }

    /// What of `space` may still give the answer of `replaced`, now that
    /// `saved` took its place. Only its own Space: another may say so for
    /// itself.
    pub async fn still_said(
        &self,
        saved: &str,
        replaced: &str,
        space: &str,
    ) -> Result<wenlan_types::responses::StillSaid, WenlanError> {
        let (Some(now), Some(was)) = (
            self.get_memory_detail(saved).await?,
            self.get_memory_detail(replaced).await?,
        ) else {
            return Ok(Default::default());
        };
        // Undone, forgotten or replaced since: its answer does not hold.
        if now.supersedes.as_deref() != Some(replaced) || !self.memory_stands(saved).await? {
            return Ok(Default::default());
        }
        let scope = if space.is_empty() {
            ReadScope::Uncategorized
        } else {
            ReadScope::Space(space.to_string())
        };
        if !scope.matches(now.space.as_deref()) {
            return Ok(Default::default());
        }
        let was = was.content;
        Ok(wenlan_types::responses::StillSaid {
            memories: self
                .earlier_decisions(saved, &was, Some(&was), &scope, STILL_SAID, None)
                .await?,
            brief_lines: if space.is_empty() {
                Vec::new()
            } else {
                self.brief_lines_like(space, &was, STILL_SAID).await?
            },
            space: space.to_string(),
            now: now.content,
            was,
        })
    }

    /// The lines of the Space's Brief that share the most words with the text of
    /// a decision that was replaced, most first: the ones that may still say it.
    pub async fn brief_lines_like(
        &self,
        space: &str,
        replaced: &str,
        limit: usize,
    ) -> Result<Vec<wenlan_types::responses::EarlierBriefLine>, WenlanError> {
        let Some(brief) = self.get_brief_by_space_name(space).await? else {
            return Ok(Vec::new());
        };
        let words: std::collections::HashSet<String> =
            crate::faithfulness::content_tokens(replaced)
                .into_iter()
                .collect();
        let shared = |text: &str| {
            let of_line: std::collections::HashSet<String> =
                crate::faithfulness::content_tokens(text)
                    .into_iter()
                    .collect();
            of_line.intersection(&words).count()
        };
        let summary = wenlan_types::responses::EarlierBriefLine {
            item_id: None,
            version: brief.version,
            text: brief.last_session_summary,
            has_details: false,
        };
        let mut lines = vec![(shared(&summary.text), summary)];
        for item in brief.active.into_iter().chain(brief.backlog) {
            let details = item.details.as_deref().unwrap_or_default();
            lines.push((
                shared(&format!("{}\n{details}", item.text)),
                wenlan_types::responses::EarlierBriefLine {
                    has_details: !details.is_empty(),
                    item_id: Some(item.id),
                    version: item.version,
                    text: item.text,
                },
            ));
        }
        // One word in common is chance, unless the decision has only one.
        let enough = words.len().clamp(1, 2);
        lines.retain(|(count, _)| *count >= enough);
        lines.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
        lines.truncate(limit);
        Ok(lines.into_iter().map(|(_, line)| line).collect())
    }

    /// Let the decision or fact `saved` take the place of `replaced`, as if it had been
    /// saved that way. Its date moves to now, so the pages that relied on the
    /// earlier one are looked at, and so does the earlier one's, which tells
    /// when it was replaced. `false` when either does not stand on its own, or
    /// `saved` is itself one that `replaced` came after. Asked twice, it is
    /// done once. When `saved` already replaced one, `replaced` said the same
    /// as that one: it is forgotten, and can be restored. A memory names only
    /// one that it replaced, and a second one kept standing or linked behind it
    /// would come back when the other is forgotten. `false` when `replaced`
    /// is in another Space, was confirmed by the person, or replaced one itself,
    /// which would then come back. Never one in another Space, a line of the
    /// person's files or imported chats, or a way of working they confirmed.
    pub async fn replace_with_saved(
        &self,
        saved: &str,
        replaced: &str,
    ) -> Result<bool, WenlanError> {
        self.link_saved(saved, replaced, None).await
    }

    /// A check can spend minutes waiting for the answer. Recheck the words and
    /// who may be replaced under the same lock as the write.
    pub(crate) async fn link_saved(
        &self,
        saved: &str,
        replaced: &str,
        quoted: Option<(&str, &str)>,
    ) -> Result<bool, WenlanError> {
        let err = |e: libsql::Error| WenlanError::VectorDb(format!("replace with saved: {e}"));
        let conn = self.conn.lock().await;
        conn.execute("BEGIN", ()).await.map_err(err)?;
        let done = async {
            if let Some((now, was)) = quoted {
                let mut rows = conn.query(
                    "SELECT 1 FROM memories new, memories old
                      WHERE new.source_id = ?1 AND old.source_id = ?2
                        AND new.chunk_index = 0 AND old.chunk_index = 0
                        AND new.source = 'memory' AND old.source = 'memory'
                        AND new.memory_type = 'decision' AND old.memory_type = 'decision'
                        AND new.supersedes IS NULL AND new.space IS old.space
                        AND (old.created_at, old.rowid) < (new.created_at, new.rowid)
                        AND COALESCE(old.stability, 'new') <> 'confirmed'
                        AND COALESCE(new.authored_content, new.content) = ?3 AND old.content = ?4",
                    libsql::params![saved, replaced, now, was],
                ).await.map_err(err)?;
                if rows.next().await.map_err(err)?.is_none() {
                    return Ok(false);
                }
            }
            // `saved` and all it replaced, newest first.
            let mut rows = conn
                .query(
                    "WITH RECURSIVE replaced(id, depth) AS (
                         SELECT ?1, 0 UNION
                         SELECT m.supersedes, r.depth + 1 FROM memories m JOIN replaced r
                             ON m.source_id = r.id
                          WHERE m.source = 'memory' AND m.supersedes IS NOT NULL AND r.depth < 50)
                     SELECT id FROM replaced ORDER BY depth",
                    libsql::params![saved],
                )
                .await
                .map_err(err)?;
            let mut chain: Vec<String> = Vec::new();
            while let Some(row) = rows.next().await.map_err(err)? {
                chain.push(row.get(0).map_err(err)?);
            }
            if chain.iter().skip(1).any(|id| id == replaced) {
                return Ok(true);
            }
            let behind = chain.get(1).cloned();
            drop(rows);
            if behind.is_some() && is_forgotten(&conn, replaced).await.map_err(err)? {
                return Ok(true);
            }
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
                         UPDATE memories SET supersedes = COALESCE(?3, ?2)
                          WHERE source_id = ?1 AND source = 'memory' AND supersedes IS ?3
                            AND ?1 NOT IN (SELECT id FROM earlier)
                            AND (?3 IS NULL OR ((SELECT COUNT(*) FROM earlier) = 1
                                 AND EXISTS (SELECT 1 FROM memories m
                                              WHERE m.source_id = ?2 AND m.chunk_index = 0
                                                AND COALESCE(m.stability, 'new') <> 'confirmed'
                                                AND m.memory_type IN ({ANSWER_KINDS})
                                                AND (m.created_at, m.rowid) < (memories.created_at, memories.rowid)
                                                AND m.space IS memories.space)))
                            AND EXISTS (SELECT 1 FROM memories m
                                         WHERE m.source_id = ?1 AND m.chunk_index = 0
                                           AND m.memory_type IN ({ANSWER_KINDS}) AND {stands}
                                           AND COALESCE(m.source_agent, '') NOT IN ('folder', 'obsidian', 'logseq'))
                            AND EXISTS (SELECT 1 FROM memories m
                                         WHERE m.source_id = ?2 AND m.chunk_index = 0 AND {stands}
                                           AND (m.created_at, m.rowid) < (memories.created_at, memories.rowid)
                                           AND m.space IS memories.space AND NOT {CONFIRMED_WAY}
                                           AND COALESCE(m.source_agent, '')
                                               NOT IN ('folder', 'obsidian', 'logseq')
                                           AND substr(m.source_id, 1, 7) <> 'import_')"
                    ),
                    libsql::params![saved, replaced, behind.clone()],
                )
                .await
                .map_err(err)?;
            if linked == 0 {
                return Ok(false);
            }
            conn.execute(
                "UPDATE memories SET last_modified = ?3
                  WHERE source_id IN (?1, ?2) AND source = 'memory'",
                libsql::params![saved, replaced, now],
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
            forget_unnamed(&conn, saved).await.map_err(err)?;
            if behind.is_some() {
                let why = "Said what a replaced decision said";
                Self::forget_in_transaction(&conn, replaced, "wenlan", why, false).await?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::RawDocument;

    async fn save(db: &MemoryDB, id: &str, kind: &str, text: &str) {
        db.upsert_documents(vec![RawDocument {
            source: "memory".into(),
            source_id: id.into(),
            content: text.into(),
            memory_type: Some(kind.into()),
            last_modified: chrono::Utc::now().timestamp(),
            ..Default::default()
        }])
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn earlier_answers_include_the_whole_memory() {
        let (db, _dir) = crate::db::tests::test_db().await;
        let text = format!(
            "{}The final condition matters.",
            "A long report detail. ".repeat(100)
        );
        save(&db, "long", "fact", &text).await;
        assert!(
            db.get_memory_detail("long")
                .await
                .unwrap()
                .unwrap()
                .chunk_count
                > 1
        );
        save(
            &db,
            "new_decision",
            "decision",
            "Reports now have a different rule.",
        )
        .await;
        let found = db
            .earlier_answers_of_another_kind("new_decision", "report rule", &ReadScope::Global, 3)
            .await
            .unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].content.contains("The final condition matters."));
        save(&db, "new_fact", "fact", "Reports have a new condition.").await;
        let found = db
            .earlier_decisions(
                "new_fact",
                "report rule",
                None,
                &ReadScope::Global,
                3,
                Some("long"),
            )
            .await
            .unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].content.contains("The final condition matters."));
    }

    #[tokio::test]
    async fn an_unconfirmed_quick_capture_changed_to_lesson_can_be_replaced() {
        let (db, _dir) = crate::db::tests::test_db().await;
        save(&db, "capture", "fact", "The reports need a title.").await;
        db.update_memory_type("capture", "lesson").await.unwrap();
        db.conn
            .lock()
            .await
            .execute(
                "UPDATE memories SET confirmed = NULL WHERE source_id = 'capture'",
                (),
            )
            .await
            .unwrap();
        save(&db, "new", "decision", "The reports need a heading.").await;
        let found = db
            .earlier_answers_of_another_kind("new", "report title", &ReadScope::Global, 3)
            .await
            .unwrap();
        assert!(found.iter().any(|m| m.source_id == "capture"));
        assert!(db.replace_with_saved("new", "capture").await.unwrap());
    }

    #[tokio::test]
    async fn a_flagged_preference_does_not_take_a_decisions_place() {
        let (db, _dir) = crate::db::tests::test_db().await;
        for id in ["d1", "d2", "d3"] {
            save(
                &db,
                id,
                "decision",
                &format!("Reports are checked by {id}."),
            )
            .await;
        }
        save(
            &db,
            "pref",
            "preference",
            "Reports are checked by a person.",
        )
        .await;
        save(
            &db,
            "new",
            "decision",
            "Reports are checked by a person now.",
        )
        .await;
        let vector = db
            .search_embedding("Reports are checked by a person")
            .unwrap();
        let opposite: Vec<f32> = vector.iter().map(|v| -v).collect();
        let conn = db.conn.lock().await;
        conn.execute(
            "UPDATE memories SET embedding = vector32(?1) WHERE source_id = 'pref'",
            libsql::params![MemoryDB::vec_to_sql(&vector)],
        )
        .await
        .unwrap();
        conn.execute(
            "UPDATE memories SET embedding = vector32(?1) WHERE source_id IN ('d1', 'd2', 'd3')",
            libsql::params![MemoryDB::vec_to_sql(&opposite)],
        )
        .await
        .unwrap();
        drop(conn);
        let found = db
            .earlier_decisions(
                "new",
                "Reports are checked by a person",
                None,
                &ReadScope::Global,
                3,
                Some("pref"),
            )
            .await
            .unwrap();
        assert_eq!(found.len(), 3);
        assert!(found.iter().all(|m| m.source_id.starts_with('d')));
    }
}
