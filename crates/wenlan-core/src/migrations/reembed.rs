// SPDX-License-Identifier: Apache-2.0
//! Re-embedding migration phase. Re-runs the embedding pipeline on chunks
//! whose stored embedding metadata indicates a stale model/version.

use crate::db::MemoryDB;
use crate::error::WenlanError;

/// Run one batch of re-embedding (see
/// [`MemoryDB::refresh_outdated_embeddings_batch`], which the daemon also runs
/// by itself). Returns the count of memories that were re-embedded.
pub async fn run(db: &MemoryDB, batch_size: usize) -> Result<usize, WenlanError> {
    db.refresh_outdated_embeddings_batch(batch_size).await
}
