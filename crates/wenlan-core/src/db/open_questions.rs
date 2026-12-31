// SPDX-License-Identifier: Apache-2.0
//! Memories that only say what the person asked or left open (UX-FIND-11).

use std::collections::HashSet;

use super::{steep_new::legacy_questions, MemoryDB, SearchResult};
use crate::error::WenlanError;

const OLDER_QUESTIONS_MARKED: &str = "open_questions_marked_older_rows";

const MARK_MERGED_FROM_QUESTIONS: &str = "\
    UPDATE memories SET is_open_question = 1
     WHERE source = 'memory' AND is_open_question = 0
       AND source_id IN (
           SELECT json_extract(change.value, '$.new')
             FROM (SELECT data FROM thing_history
                    WHERE op = 'thing.dream' AND json_valid(data)) night,
                  json_each(night.data, '$.changes') change
            WHERE json_extract(change.value, '$.kind') = 'tidy'
              AND json_extract(change.value, '$.wrote') = 1
              AND NOT EXISTS (
                  SELECT 1 FROM json_each(change.value, '$.old') old
                   WHERE NOT EXISTS (
                       SELECT 1 FROM memories m
                        WHERE m.source = 'memory' AND m.source_id = old.value
                          AND m.is_open_question = 1)))";

fn failed(e: libsql::Error) -> WenlanError {
    WenlanError::VectorDb(format!("open questions: {e}"))
}

impl MemoryDB {
    /// Mark, once per library, the open points a night kept before the mark
    /// existed. Nothing recorded then whether the person reworded one since, so
    /// such a one is marked too until they edit it again. Returns how many
    /// memories were marked.
    pub async fn mark_open_questions_once(&self) -> Result<u64, WenlanError> {
        if self
            .get_app_metadata(OLDER_QUESTIONS_MARKED)
            .await?
            .is_some()
        {
            return Ok(0);
        }
        let marked = {
            let conn = self.conn.lock().await;
            let ids = legacy_questions(&conn).await?;
            let mut marked = conn
                .execute(
                    "UPDATE memories SET is_open_question = 1
                      WHERE source = 'memory' AND is_open_question = 0
                        AND source_id IN (SELECT value FROM json_each(?1))",
                    libsql::params![ids],
                )
                .await
                .map_err(failed)?;
            // One a night merged from open points only is still open, and may
            // have been merged again.
            loop {
                let merged = conn
                    .execute(MARK_MERGED_FROM_QUESTIONS, ())
                    .await
                    .map_err(failed)?;
                if merged == 0 {
                    break;
                }
                marked += merged;
            }
            marked
        };
        self.set_app_metadata(OLDER_QUESTIONS_MARKED, "1").await?;
        Ok(marked)
    }

    /// Which of these memories only say what the person asked or left open.
    pub async fn open_questions_among(
        &self,
        memory_ids: &[String],
    ) -> Result<HashSet<String>, WenlanError> {
        let mut open = HashSet::new();
        if memory_ids.is_empty() {
            return Ok(open);
        }
        let ids = serde_json::to_string(memory_ids)?;
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT DISTINCT source_id FROM memories
                  WHERE source = 'memory' AND is_open_question = 1
                    AND source_id IN (SELECT value FROM json_each(?1))",
                libsql::params![ids],
            )
            .await
            .map_err(failed)?;
        while let Some(row) = rows.next().await.map_err(failed)? {
            open.insert(row.get::<String>(0).map_err(failed)?);
        }
        Ok(open)
    }

    /// Whether this memory is kept in exactly these words.
    pub(super) async fn is_worded(&self, id: &str, text: &str) -> Result<bool, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                &format!("SELECT 1 FROM memories
                  WHERE source = 'memory' AND source_id = ?1 AND chunk_index = 0 AND content = ?2 AND {}",
                  super::not_self_archived("memories")),
                libsql::params![id, text],
            )
            .await
            .map_err(failed)?;
        Ok(rows.next().await.map_err(failed)?.is_some())
    }

    /// Whether what a night writes in the place of `memory_ids` is still only
    /// an open question: every one of them was.
    pub async fn all_open_questions(&self, memory_ids: &[String]) -> Result<bool, WenlanError> {
        let open = self.open_questions_among(memory_ids).await?;
        Ok(!memory_ids.is_empty() && memory_ids.iter().all(|id| open.contains(id)))
    }

    /// Say on each memory hit whether it is only an open question.
    pub async fn mark_open_questions(&self, hits: &mut [SearchResult]) -> Result<(), WenlanError> {
        let ids: Vec<String> = hits
            .iter()
            .filter(|hit| hit.source == "memory")
            .map(|hit| hit.source_id.clone())
            .collect();
        let open = self.open_questions_among(&ids).await?;
        for hit in hits.iter_mut().filter(|hit| hit.source == "memory") {
            hit.open_question = open.contains(&hit.source_id);
        }
        Ok(())
    }
}
