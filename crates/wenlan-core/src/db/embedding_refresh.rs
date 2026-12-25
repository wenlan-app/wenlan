// SPDX-License-Identifier: Apache-2.0
//! Keeps memory vectors in step with the text they stand for.
//!
//! Enrichment gives a memory a retrieval cue after it is stored, and the cue
//! is part of the embedded text. Such rows are marked `needs_reembed`; the
//! daemon embeds them again in small background batches.

use super::{commit_or_rollback, memory_embedding_text, MemoryDB, UNFILED_SPACE_ID};
use crate::error::WenlanError;

/// Rows embedded and written in one step. Each write also updates the vector
/// index while every search and save waits, so a step stays small.
pub const EMBEDDING_REFRESH_BATCH: usize = 8;

struct OutdatedRow {
    id: String,
    content: String,
    retrieval_cue: Option<String>,
    space: Option<String>,
}

impl MemoryDB {
    /// Embed again up to `limit` memory rows marked `needs_reembed`, newest
    /// first, and return how many were written. The model runs without the
    /// database lock. A row whose text changed meanwhile stays marked for the
    /// next batch, and so does every row of a batch that is stopped early.
    pub async fn refresh_outdated_embeddings_batch(
        &self,
        limit: usize,
    ) -> Result<usize, WenlanError> {
        let failed = |e: libsql::Error| WenlanError::VectorDb(format!("embedding refresh: {e}"));
        let mut batch: Vec<OutdatedRow> = Vec::new();
        {
            let conn = self.conn.lock().await;
            let mut rows = conn
                .query(
                    "SELECT id, content, retrieval_cue, space FROM memories
                     WHERE needs_reembed = 1 AND source = 'memory'
                     ORDER BY last_modified DESC, id LIMIT ?1",
                    libsql::params![limit as i64],
                )
                .await
                .map_err(failed)?;
            while let Some(row) = rows.next().await.map_err(failed)? {
                batch.push(OutdatedRow {
                    id: row.get(0).map_err(failed)?,
                    content: row.get(1).map_err(failed)?,
                    retrieval_cue: row.get(2).map_err(failed)?,
                    space: row.get(3).map_err(failed)?,
                });
            }
        }
        if batch.is_empty() {
            return Ok(0);
        }

        let texts = batch
            .iter()
            .map(|row| {
                memory_embedding_text(
                    row.space
                        .as_deref()
                        .filter(|space| *space != UNFILED_SPACE_ID),
                    row.retrieval_cue.as_deref(),
                    &row.content,
                )
            })
            .collect();
        let vectors = self.generate_embeddings_by_length(texts).await?;

        let conn = self.conn.lock().await;
        conn.execute("BEGIN", ()).await.map_err(failed)?;
        let mut refreshed = 0usize;
        for (row, vector) in batch.into_iter().zip(vectors) {
            let Some(vector) = vector else { continue };
            let written = conn
                .execute(
                    "UPDATE memories SET embedding = vector32(?1), needs_reembed = 0
                     WHERE id = ?2 AND content IS ?3 AND retrieval_cue IS ?4 AND space IS ?5",
                    libsql::params![
                        Self::vec_to_sql(&vector),
                        row.id.as_str(),
                        row.content,
                        row.retrieval_cue,
                        row.space
                    ],
                )
                .await;
            match written {
                Ok(count) => refreshed += count as usize,
                Err(e) => log::warn!("[memory_db] embedding refresh id={}: {e}", row.id),
            }
        }
        commit_or_rollback(&conn).await.map_err(failed)?;
        Ok(refreshed)
    }
}
