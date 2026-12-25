// SPDX-License-Identifier: Apache-2.0
//! Keeps memory vectors in step with the text they stand for.
//!
//! The embedded text holds the memory's Space and its retrieval cue. Both can
//! change after the memory is stored: enrichment adds the cue, and a Space can
//! be renamed or merged. Such rows are marked `needs_reembed`; the daemon
//! embeds them again in small background batches.

use super::{commit_or_rollback, memory_embedding_text, MemoryDB, UNFILED_SPACE_ID};
use crate::error::WenlanError;

/// Rows embedded and written in one step. Each write also updates the vector
/// index while every search and save waits, so a step stays small.
pub const EMBEDDING_REFRESH_BATCH: usize = 8;

/// Set once [`MemoryDB::mark_embeddings_from_older_versions`] has run.
const OLDER_VERSIONS_MARKED: &str = "embedding_refresh_marked_older_rows";

pub(super) struct OutdatedRow {
    rowid: i64,
    id: String,
    content: String,
    retrieval_cue: Option<String>,
    space: Option<String>,
}

fn failed(e: libsql::Error) -> WenlanError {
    WenlanError::VectorDb(format!("embedding refresh: {e}"))
}

impl MemoryDB {
    /// Mark, once per library, the enriched rows an older version may have
    /// embedded without their Space or cue.
    pub async fn mark_embeddings_from_older_versions(&self) -> Result<(), WenlanError> {
        if self
            .get_app_metadata(OLDER_VERSIONS_MARKED)
            .await?
            .is_some()
        {
            return Ok(());
        }
        self.conn
            .lock()
            .await
            .execute(
                "UPDATE memories SET needs_reembed = 1
                 WHERE source = 'memory' AND chunk_index = 0
                   AND (retrieval_cue IS NOT NULL OR structured_fields IS NOT NULL)",
                (),
            )
            .await
            .map_err(failed)?;
        self.set_app_metadata(OLDER_VERSIONS_MARKED, "1").await
    }

    /// Embed again up to `limit` memory rows marked `needs_reembed`, newest
    /// first, and return how many were written. The model runs without the
    /// database lock. A row whose text changed meanwhile, or that could not be
    /// embedded, stays marked.
    ///
    /// `cursor` walks one pass over the marked rows: it moves past every row
    /// read, even when the batch fails, so rows that always fail cannot hold
    /// back older ones. It is `None` again when the pass is over.
    ///
    /// Does nothing while no embedding model is loaded.
    pub async fn refresh_outdated_embeddings_batch(
        &self,
        limit: usize,
        cursor: &mut Option<i64>,
    ) -> Result<usize, WenlanError> {
        if !self.embedder_ready() {
            return Ok(0);
        }
        let batch = self.outdated_rows(limit, *cursor).await?;
        *cursor = batch.last().map(|row| row.rowid);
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
        self.store_refreshed(batch, vectors).await
    }

    pub(super) async fn outdated_rows(
        &self,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<OutdatedRow>, WenlanError> {
        let conn = self.conn.lock().await;
        let mut rows = conn
            .query(
                "SELECT rowid, id, content, retrieval_cue, space FROM memories
                 WHERE needs_reembed = 1 AND source = 'memory' AND rowid < ?1
                 ORDER BY rowid DESC LIMIT ?2",
                libsql::params![before.unwrap_or(i64::MAX), limit as i64],
            )
            .await
            .map_err(failed)?;
        let mut batch = Vec::new();
        while let Some(row) = rows.next().await.map_err(failed)? {
            batch.push(OutdatedRow {
                rowid: row.get(0).map_err(failed)?,
                id: row.get(1).map_err(failed)?,
                content: row.get(2).map_err(failed)?,
                retrieval_cue: row.get(3).map_err(failed)?,
                space: row.get(4).map_err(failed)?,
            });
        }
        Ok(batch)
    }

    /// Write each vector unless its row's text changed since it was read.
    pub(super) async fn store_refreshed(
        &self,
        batch: Vec<OutdatedRow>,
        vectors: Vec<Option<Vec<f32>>>,
    ) -> Result<usize, WenlanError> {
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
