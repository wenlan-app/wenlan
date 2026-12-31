// SPDX-License-Identifier: Apache-2.0
//! Bulk ingest helper for chat imports.
//!
//! Takes a batch of `ParsedConversation`s and stores them as raw memories.
//! Does NOT run classification, extraction, or distillation itself — that work
//! happens via post_ingest.rs on ingest and the refinery steep that runs after.

use crate::chat_import::types::{ParsedConversation, ParsedMessage, Vendor};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::events::EventEmitter;
use chrono::{DateTime, Utc};
use std::sync::Arc;

/// Tracks the state of an in-progress (or completed) bulk chat-history import.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImportState {
    pub id: String,
    pub vendor: Vendor,
    pub source_path: String,
    pub total_conversations: Option<i64>,
    pub processed_conversations: i64,
    pub stage: ImportStage,
    pub error_message: Option<String>,
    pub started_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Discrete stages of a bulk import pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportStage {
    Parsing,
    StageA,
    StageB,
    Done,
    Error,
}

impl ImportStage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Parsing => "parsing",
            Self::StageA => "stage_a",
            Self::StageB => "stage_b",
            Self::Done => "done",
            Self::Error => "error",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "parsing" => Some(Self::Parsing),
            "stage_a" => Some(Self::StageA),
            "stage_b" => Some(Self::StageB),
            "done" => Some(Self::Done),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

/// Result of a bulk import pass.
pub struct BulkImportResult {
    /// Number of conversations actually ingested (after dedup).
    pub conversations_ingested: usize,
    /// Number of already imported conversations that went on since and got
    /// their new messages.
    pub conversations_updated: usize,
    /// Number of conversations skipped because all their messages were
    /// already stored.
    pub conversations_skipped_existing: usize,
    /// Conversations the person forgot, left out of this import.
    pub conversations_left_out: usize,
    /// Number of individual memories stored.
    pub memories_stored: usize,
    /// Artifacts and canvases kept as originals (files plus pages).
    pub originals_kept: usize,
    /// Conversations whose originals could not all be kept. Their chat text
    /// is stored either way; the failure is logged.
    pub originals_failed: usize,
}

/// Where an import keeps the originals (artifacts, canvases) of the chats it
/// stores. Without one, an import keeps chat text only, as it always did.
#[derive(Debug, Clone, Copy)]
pub struct OriginalsTarget<'a> {
    /// The Wenlan data root; files go under `<data_root>/originals/`.
    pub data_root: &'a std::path::Path,
    /// The pages folder, so each original's page is also written there.
    pub knowledge_path: Option<&'a std::path::Path>,
}

/// Entries a chat import accumulates before it stores them. Each stored slice
/// is one embedding pass and one transaction, so this bounds the vector buffer
/// and how long one slice holds the writer connection. A slice only ends at a
/// conversation boundary, so a conversation longer than this is stored alone,
/// as one slice, rather than split.
const RAW_IMPORT_FLUSH_ENTRIES: usize = 128;

/// The messages of one conversation an import still has to store.
struct PendingConversation<'a> {
    conv: &'a ParsedConversation,
    /// `chunk_index` and message, for each message not stored yet.
    new: Vec<(i64, &'a ParsedMessage)>,
    /// Row id and message, for each stored turn the export now holds more of:
    /// its reply arrived, or went on, after the last import.
    grown: Vec<(String, &'a ParsedMessage)>,
}

/// Compare an already imported conversation with a newer export of it. A
/// message is matched by its text, so one that is stored is never stored
/// again. A chat none of whose stored text is in the export was rewritten in
/// Wenlan: it gets nothing, or the original would come back beside it.
fn pending_for_existing<'a>(
    conv: &'a ParsedConversation,
    stored: Vec<(String, i64, String)>,
) -> PendingConversation<'a> {
    let next_index = stored.iter().map(|row| row.1 + 1).max().unwrap_or(0);
    let mut stored: Vec<Option<(String, String)>> = stored
        .into_iter()
        .map(|(id, _, content)| Some((id, content)))
        .collect();
    let mut take = |matches: &dyn Fn(&str) -> bool| {
        stored
            .iter_mut()
            .find(|row| row.as_ref().is_some_and(|(_, content)| matches(content)))
            .and_then(Option::take)
    };
    let mut matched: Vec<bool> = conv
        .messages
        .iter()
        .map(|msg| take(&|content| content == msg.content).is_some())
        .collect();
    let mut pending = PendingConversation {
        conv,
        new: Vec::new(),
        grown: Vec::new(),
    };
    for (msg, matched) in conv.messages.iter().zip(&mut matched) {
        if *matched {
            continue;
        }
        let shorter = take(&|content| {
            msg.content
                .strip_prefix(content)
                .is_some_and(|rest| rest.starts_with('\n'))
        });
        if let Some((id, _)) = shorter {
            pending.grown.push((id, msg));
            *matched = true;
        }
    }
    // `next_index` is 0 only when nothing is stored.
    if next_index == 0 || matched.contains(&true) {
        let unmatched = conv.messages.iter().zip(&matched).filter(|(_, m)| !**m);
        pending.new = (next_index..).zip(unmatched.map(|(msg, _)| msg)).collect();
    }
    pending
}

/// Store all memories from a batch of parsed conversations. A conversation
/// whose `external_id` is already in the database gets only the messages it
/// does not hold yet.
///
/// Each memory is stored with `source = 'memory'`, `source_id` set to the
/// conversation-level import key (e.g. `import_claude_{conv_external_id}`),
/// and `memory_type = NULL`. All messages in the same conversation share
/// the same `source_id`, with `chunk_index` distinguishing ordinal position.
///
/// Memories are stored with `source = 'memory'` and `memory_type = NULL`;
/// post-ingest classification runs via `post_ingest.rs` on each stored memory.
///
/// Conversations are stored and embedded in slices of whole conversations
/// that each commit on their own. An import that fails part way keeps every
/// finished slice, and a retry resumes through the per-conversation dedup.
/// The dedup reads committed rows once, before any write, so callers that can
/// overlap on the same export must serialize (the daemon's chat-export route
/// holds a process-wide lock for this).
pub async fn bulk_import_conversations(
    db: Arc<MemoryDB>,
    batch: &[ParsedConversation],
    emitter: Arc<dyn EventEmitter>,
    import_id: &str,
) -> Result<BulkImportResult, WenlanError> {
    bulk_import_conversations_with_flush(
        db,
        batch,
        emitter,
        import_id,
        RAW_IMPORT_FLUSH_ENTRIES,
        None,
    )
    .await
}

/// [`bulk_import_conversations`], also keeping each new conversation's
/// artifacts and canvases as originals (see `chat_import::originals`). The
/// originals of a slice are kept once its memories are committed, because
/// each original's page cites the conversation's memory.
pub async fn bulk_import_conversations_keeping_originals(
    db: Arc<MemoryDB>,
    batch: &[ParsedConversation],
    emitter: Arc<dyn EventEmitter>,
    import_id: &str,
    originals: OriginalsTarget<'_>,
) -> Result<BulkImportResult, WenlanError> {
    bulk_import_conversations_with_flush(
        db,
        batch,
        emitter,
        import_id,
        RAW_IMPORT_FLUSH_ENTRIES,
        Some(originals),
    )
    .await
}

/// Keep the originals of conversations whose memories just committed.
/// A failure is logged and counted; the chat text stays imported.
async fn keep_slice_originals(
    db: &MemoryDB,
    target: Option<OriginalsTarget<'_>>,
    slice: &[&ParsedConversation],
    kept: &mut usize,
    failed: &mut usize,
) {
    let Some(target) = target else {
        return;
    };
    for conv in slice.iter().filter(|c| !c.artifacts.is_empty()) {
        match crate::chat_import::originals::keep_conversation_originals(
            db,
            target.data_root,
            target.knowledge_path,
            conv,
        )
        .await
        {
            Ok(originals) => *kept += originals.len(),
            Err(error) => {
                *failed += 1;
                log::warn!(
                    "[chat_import] could not keep the originals of {} conversation {}: {error}",
                    conv.vendor.as_str(),
                    conv.external_id
                );
            }
        }
    }
}

/// Say how many of the export's conversations are in, so a screen can show it.
/// A failed write costs only the number; the import goes on.
async fn record_progress(db: &MemoryDB, import_id: &str, done: usize) {
    let done = Some(done as i64);
    if let Err(error) = db
        .update_import_state_stage(import_id, ImportStage::StageA, None, done)
        .await
    {
        log::warn!("[chat_import] could not record the progress of {import_id}: {error}");
    }
}

/// [`bulk_import_conversations`] with the slice size as a parameter, so tests
/// can exercise slice boundaries with a handful of messages.
pub(crate) async fn bulk_import_conversations_with_flush(
    db: Arc<MemoryDB>,
    batch: &[ParsedConversation],
    emitter: Arc<dyn EventEmitter>,
    import_id: &str,
    flush_entries: usize,
    originals: Option<OriginalsTarget<'_>>,
) -> Result<BulkImportResult, WenlanError> {
    if batch.is_empty() {
        return Ok(BulkImportResult {
            conversations_ingested: 0,
            conversations_updated: 0,
            conversations_skipped_existing: 0,
            conversations_left_out: 0,
            memories_stored: 0,
            originals_kept: 0,
            originals_failed: 0,
        });
    }

    // 1. Compute candidate source_ids for dedup.
    let candidates: Vec<String> = batch
        .iter()
        .map(|c| c.vendor.build_source_id(&c.external_id))
        .collect();
    let existing = db.check_existing_import_source_ids(&candidates).await?;

    // 2. Keep new conversations whole, and of the others what they lack.
    let mut pending: Vec<PendingConversation<'_>> = Vec::new();
    let mut conversations_ingested = 0usize;
    let mut conversations_updated = 0usize;
    let mut conversations_left_out = 0usize;
    for conv in batch {
        let source_id = conv.vendor.build_source_id(&conv.external_id);
        if existing.contains(&source_id) && db.import_source_is_forgotten(&source_id).await? {
            conversations_left_out += 1;
            continue;
        }
        if !existing.contains(&source_id) {
            conversations_ingested += 1;
            pending.push(PendingConversation {
                conv,
                new: (0..).zip(&conv.messages).collect(),
                grown: Vec::new(),
            });
            continue;
        }
        let stored = db
            .get_memories_by_source_id("memory", &source_id)
            .await?
            .into_iter()
            .map(|row| (row.id, i64::from(row.chunk_index), row.content))
            .collect();
        let missing = pending_for_existing(conv, stored);
        if !missing.new.is_empty() || !missing.grown.is_empty() {
            conversations_updated += 1;
            pending.push(missing);
        }
    }
    let skipped = batch.len() - pending.len() - conversations_left_out;

    // 3. Store memories in slices of whole conversations, each one embedded and
    //    committed as a unit. A slice is stored before the next conversation
    //    would push it past `flush_entries`. It never splits a conversation:
    //    dedup would then skip a half-stored conversation on every retry.
    //    Emit progress events every 10 memories accumulated (conversation boundary).
    let total_estimate: usize = pending.iter().map(|c| c.new.len()).sum();
    #[allow(clippy::type_complexity)]
    let mut entries: Vec<(
        String,
        String,
        Option<String>,
        Option<chrono::DateTime<chrono::Utc>>,
        i64,
    )> = Vec::new();
    let mut memories_stored: usize = 0;
    let mut forgotten = std::collections::HashSet::new();
    let mut last_emitted_count: usize = 0;
    let mut slice: Vec<&ParsedConversation> = Vec::new();
    // Conversations already in from an earlier import count as done.
    let mut done = skipped + conversations_left_out;
    let mut originals_kept = 0usize;
    let mut originals_failed = 0usize;

    for PendingConversation { conv, new, grown } in &pending {
        if !entries.is_empty() && entries.len() + new.len() > flush_entries {
            let (stored, left_out) = db.store_raw_import_memories_batch_checked(&entries).await?;
            memories_stored += stored;
            forgotten.extend(left_out);
            entries.clear();
            done += slice.len();
            slice.retain(|conv| {
                !forgotten.contains(&conv.vendor.build_source_id(&conv.external_id))
            });
            keep_slice_originals(
                &db,
                originals,
                &slice,
                &mut originals_kept,
                &mut originals_failed,
            )
            .await;
            record_progress(&db, import_id, done).await;
            slice.clear();
        }
        slice.push(*conv);
        let source_id = conv.vendor.build_source_id(&conv.external_id);
        for (row_id, msg) in grown {
            if !db.extend_raw_import_memory(row_id, &msg.content).await?
                && db.import_source_is_forgotten(&source_id).await?
            {
                forgotten.insert(source_id.clone());
            }
        }
        for (chunk_index, msg) in new {
            entries.push((
                source_id.clone(),
                msg.content.clone(),
                conv.title.clone(),
                msg.created_at,
                *chunk_index,
            ));
        }

        // Emit progress if we crossed a multiple-of-10 boundary since last emission.
        let current_count = memories_stored + entries.len();
        if current_count / 10 > last_emitted_count / 10 {
            let payload = serde_json::json!({
                "import_id": import_id,
                "stage": "stage_a",
                "memories_processed": current_count,
                "memories_total": total_estimate,
                "entity_counts": {"people": 0, "projects": 0, "pages": 0, "decisions": 0, "tools": 0},
                "pages_written": 0,
                "pages_total": 0,
                "latest_page_titles": []
            });
            let _ = emitter.emit("chat-import-progress", &payload.to_string());
            last_emitted_count = current_count;
        }
    }

    if !entries.is_empty() {
        let (stored, left_out) = db.store_raw_import_memories_batch_checked(&entries).await?;
        memories_stored += stored;
        forgotten.extend(left_out);
    }
    slice.retain(|conv| !forgotten.contains(&conv.vendor.build_source_id(&conv.external_id)));
    keep_slice_originals(
        &db,
        originals,
        &slice,
        &mut originals_kept,
        &mut originals_failed,
    )
    .await;

    // Final progress emission — always fire so the frontend sees the
    // definitive 100% signal regardless of whether the count landed on an
    // exact multiple of 10 during the loop above.
    if total_estimate > 0 {
        let payload = serde_json::json!({
            "import_id": import_id,
            "stage": "stage_a",
            "memories_processed": memories_stored,
            "memories_total": total_estimate,
            "entity_counts": {"people": 0, "projects": 0, "pages": 0, "decisions": 0, "tools": 0},
            "pages_written": 0,
            "pages_total": 0,
            "latest_page_titles": []
        });
        let _ = emitter.emit("chat-import-progress", &payload.to_string());
    }

    for item in &pending {
        if forgotten.contains(&item.conv.vendor.build_source_id(&item.conv.external_id)) {
            conversations_left_out += 1;
            if existing.contains(&item.conv.vendor.build_source_id(&item.conv.external_id)) {
                conversations_updated -= 1;
            } else {
                conversations_ingested -= 1;
            }
        }
    }
    Ok(BulkImportResult {
        conversations_ingested,
        conversations_updated,
        conversations_skipped_existing: skipped,
        conversations_left_out,
        memories_stored,
        originals_kept,
        originals_failed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat_import::types::{MessageRole, Vendor};
    use crate::events::NoopEmitter;

    fn make_convo(external_id: &str, contents: &[&str]) -> ParsedConversation {
        ParsedConversation {
            external_id: external_id.into(),
            vendor: Vendor::Claude,
            title: Some("Test".into()),
            created_at: None,
            summary: None,
            messages: contents
                .iter()
                .map(|c| ParsedMessage {
                    role: MessageRole::Assistant,
                    content: c.to_string(),
                    created_at: None,
                })
                .collect(),
            artifacts: vec![],
        }
    }

    fn noop_emitter() -> Arc<dyn EventEmitter> {
        Arc::new(NoopEmitter)
    }

    #[tokio::test]
    async fn bulk_import_stores_all_memories() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db_arc = Arc::new(db);

        let batch = vec![
            make_convo("c1", &["m1", "m2", "m3"]),
            make_convo("c2", &["m4"]),
        ];
        let result = bulk_import_conversations(db_arc.clone(), &batch, noop_emitter(), "imp_test")
            .await
            .unwrap();
        assert_eq!(result.conversations_ingested, 2);
        assert_eq!(result.conversations_skipped_existing, 0);
        assert_eq!(result.memories_stored, 4);
    }

    /// Chunk indexes stored for one imported conversation, in order.
    async fn stored_chunk_indexes(db: &MemoryDB, external_id: &str) -> Vec<i32> {
        db.get_memories_by_source_id("memory", &Vendor::Claude.build_source_id(external_id))
            .await
            .unwrap()
            .iter()
            .map(|row| row.chunk_index)
            .collect()
    }

    async fn unembedded(db: &MemoryDB, external_id: &str) -> usize {
        db.count_unembedded_chunks("memory", &Vendor::Claude.build_source_id(external_id))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn bulk_import_embeds_every_stored_row() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db_arc = Arc::new(db);

        let batch = vec![
            make_convo(
                "c1",
                &["m1", "my dog Biscuit loves running on the beach", "m3"],
            ),
            make_convo("c2", &["m4"]),
        ];
        let result = bulk_import_conversations(db_arc.clone(), &batch, noop_emitter(), "imp_test")
            .await
            .unwrap();
        assert_eq!(result.memories_stored, 4);

        // The rows must exist before "zero unembedded" means anything.
        assert_eq!(stored_chunk_indexes(&db_arc, "c1").await, vec![0, 1, 2]);
        assert_eq!(stored_chunk_indexes(&db_arc, "c2").await, vec![0]);
        assert_eq!(unembedded(&db_arc, "c1").await, 0);
        assert_eq!(unembedded(&db_arc, "c2").await, 0);

        // Vector-only proof: the row is in the DiskANN index, so a query with
        // no word overlap reaches it without FTS.
        let hits = db_arc
            .naive_vector_search("pet canine seaside", 10, None)
            .await
            .unwrap();
        assert!(
            hits.iter()
                .any(|hit| hit.content == "my dog Biscuit loves running on the beach"),
            "imported row missing from vector-only search: {:?}",
            hits.iter().map(|hit| &hit.content).collect::<Vec<_>>()
        );
    }

    async fn import_with_fault(
        db: &Arc<MemoryDB>,
        batch: &[ParsedConversation],
        flush_entries: usize,
        marker: &'static str,
        fault: crate::db::RawImportEmbeddingFault,
    ) -> Result<BulkImportResult, WenlanError> {
        crate::db::with_raw_import_embedding_fault(
            marker,
            fault,
            bulk_import_conversations_with_flush(
                db.clone(),
                batch,
                noop_emitter(),
                "imp_test",
                flush_entries,
                None,
            ),
        )
        .await
    }

    #[tokio::test]
    async fn bulk_import_flushes_only_at_conversation_boundaries() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db_arc = Arc::new(db);

        // Slice size 2 over conversations of 3, 1, 3 and 1 messages. The fault
        // fires on the slice holding c's last message. A slice cut at the
        // flush size would already have committed c's first messages; whole
        // conversation slices commit a and b and leave no row of c or d.
        let batch = vec![
            make_convo("a", &["a0", "a1", "a2"]),
            make_convo("b", &["b0"]),
            make_convo("c", &["c0", "c1", "c2 boom"]),
            make_convo("d", &["d0"]),
        ];
        db_arc
            .start_import_state("imp_test", Vendor::Claude, "/tmp/export.zip")
            .await
            .unwrap();
        let failed = import_with_fault(
            &db_arc,
            &batch,
            2,
            "boom",
            crate::db::RawImportEmbeddingFault::Fail,
        )
        .await;
        assert!(
            matches!(failed, Err(WenlanError::Embedding(_))),
            "the faulted slice must fail the import"
        );
        let state = db_arc.load_import_state("imp_test").await.unwrap().unwrap();
        assert_eq!(state.processed_conversations, 2, "a and b were in");
        assert_eq!(stored_chunk_indexes(&db_arc, "a").await, vec![0, 1, 2]);
        assert_eq!(stored_chunk_indexes(&db_arc, "b").await, vec![0]);
        assert_eq!(stored_chunk_indexes(&db_arc, "c").await, Vec::<i32>::new());
        assert_eq!(stored_chunk_indexes(&db_arc, "d").await, Vec::<i32>::new());

        // The retry resumes through dedup and completes every conversation.
        let retry = bulk_import_conversations_with_flush(
            db_arc.clone(),
            &batch,
            noop_emitter(),
            "imp",
            2,
            None,
        )
        .await
        .unwrap();
        assert_eq!(retry.conversations_skipped_existing, 2);
        assert_eq!(retry.conversations_ingested, 2);
        assert_eq!(retry.memories_stored, 4);
        for (id, len) in [("a", 3), ("b", 1), ("c", 3), ("d", 1)] {
            assert_eq!(
                stored_chunk_indexes(&db_arc, id).await,
                (0..len).collect::<Vec<i32>>(),
                "conversation {id} must be stored whole"
            );
            assert_eq!(unembedded(&db_arc, id).await, 0, "conversation {id}");
        }
    }

    #[tokio::test]
    async fn bulk_import_stores_an_oversized_conversation_as_its_own_slice() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db_arc = Arc::new(db);
        let big: Vec<String> = (0..5).map(|i| format!("big{i}")).collect();
        let big: Vec<&str> = big.iter().map(String::as_str).collect();

        // Fault after the oversized conversation: it was committed whole, so it
        // shared no slice with the faulted conversation after it.
        let after = vec![
            make_convo("x1", &["x1"]),
            make_convo("big1", &big),
            make_convo("y1", &["y1 boom"]),
        ];
        let failed = import_with_fault(
            &db_arc,
            &after,
            2,
            "boom",
            crate::db::RawImportEmbeddingFault::Fail,
        )
        .await;
        assert!(failed.is_err());
        assert_eq!(stored_chunk_indexes(&db_arc, "x1").await, vec![0]);
        assert_eq!(
            stored_chunk_indexes(&db_arc, "big1").await,
            vec![0, 1, 2, 3, 4]
        );
        assert_eq!(unembedded(&db_arc, "big1").await, 0);
        assert_eq!(stored_chunk_indexes(&db_arc, "y1").await, Vec::<i32>::new());

        // Fault inside the oversized conversation: the conversation before it
        // stays committed, and no part of the oversized one lands.
        let mut big_boom = big.clone();
        big_boom[4] = "big4 boom";
        let inside = vec![
            make_convo("x2", &["x2"]),
            make_convo("big2", &big_boom),
            make_convo("y2", &["y2"]),
        ];
        let failed = import_with_fault(
            &db_arc,
            &inside,
            2,
            "boom",
            crate::db::RawImportEmbeddingFault::Fail,
        )
        .await;
        assert!(failed.is_err());
        assert_eq!(stored_chunk_indexes(&db_arc, "x2").await, vec![0]);
        assert_eq!(
            stored_chunk_indexes(&db_arc, "big2").await,
            Vec::<i32>::new()
        );
        assert_eq!(stored_chunk_indexes(&db_arc, "y2").await, Vec::<i32>::new());
    }

    #[tokio::test]
    async fn bulk_import_embedding_failure_leaves_no_rows() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db_arc = Arc::new(db);
        let batch = vec![
            make_convo("c1", &["m1", "m2 boom"]),
            make_convo("c2", &["m3"]),
        ];

        for fault in [
            crate::db::RawImportEmbeddingFault::Fail,
            crate::db::RawImportEmbeddingFault::MissingVector,
        ] {
            let failed =
                import_with_fault(&db_arc, &batch, RAW_IMPORT_FLUSH_ENTRIES, "boom", fault).await;
            assert!(
                matches!(failed, Err(WenlanError::Embedding(_))),
                "{fault:?} must fail the import"
            );
            assert_eq!(stored_chunk_indexes(&db_arc, "c1").await, Vec::<i32>::new());
            assert_eq!(stored_chunk_indexes(&db_arc, "c2").await, Vec::<i32>::new());
        }

        // Nothing was half-written, so a clean retry imports both whole.
        let retry = bulk_import_conversations(db_arc.clone(), &batch, noop_emitter(), "imp")
            .await
            .unwrap();
        assert_eq!(retry.conversations_skipped_existing, 0);
        assert_eq!(retry.memories_stored, 3);
        assert_eq!(unembedded(&db_arc, "c1").await, 0);
    }

    #[tokio::test]
    async fn bulk_import_registers_restart_safe_scheduler_origin() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db_arc = Arc::new(db);
        let source_id = Vendor::Claude.build_source_id("scheduler-origin");

        bulk_import_conversations(
            db_arc.clone(),
            &[make_convo(
                "scheduler-origin",
                &["Imported conversation body"],
            )],
            noop_emitter(),
            "imp_scheduler_origin",
        )
        .await
        .unwrap();

        assert_eq!(
            db_arc.resolve_enrichment_origin(&source_id).await.unwrap(),
            crate::db::EnrichmentOrigin {
                memory_type_explicit: false,
                structured_fields_explicit: false,
                space_rejected: false,
            }
        );
        assert_eq!(
            db_arc
                .get_classification_candidate(3)
                .await
                .unwrap()
                .map(|candidate| candidate.source_id),
            Some(source_id)
        );
    }

    #[tokio::test]
    async fn bulk_import_skips_existing_conversations() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db_arc = Arc::new(db);

        let first = vec![make_convo("c1", &["m1"])];
        bulk_import_conversations(db_arc.clone(), &first, noop_emitter(), "imp_test")
            .await
            .unwrap();

        // Re-import the same conversation plus a new one.
        let second = vec![make_convo("c1", &["m1"]), make_convo("c2", &["m2"])];
        let result = bulk_import_conversations(db_arc.clone(), &second, noop_emitter(), "imp_test")
            .await
            .unwrap();
        assert_eq!(result.conversations_ingested, 1);
        assert_eq!(result.conversations_skipped_existing, 1);
        assert_eq!(result.memories_stored, 1);
    }

    #[tokio::test]
    async fn ux_add_7_a_newer_export_adds_nothing_to_a_forgotten_chat() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db = Arc::new(db);
        let id = Vendor::Claude.build_source_id("c1");
        let import = |messages: &'static [&'static str]| {
            let db = db.clone();
            async move {
                bulk_import_conversations(
                    db,
                    &[make_convo("c1", messages)],
                    noop_emitter(),
                    "imp_test",
                )
                .await
                .unwrap()
            }
        };
        let earlier = &["User: ferry?\nAssistant: At 11:25."][..];
        let later = &[
            "User: ferry?\nAssistant: At 11:25.",
            "User: and back?\nAssistant: At 18:40.",
        ][..];
        import(earlier).await;
        db.forget_memory(&id, "person", "test").await.unwrap();

        let result = import(later).await;
        assert_eq!(
            (result.memories_stored, result.conversations_updated),
            (0, 0)
        );

        // Restored, the next import brings the rest in.
        db.restore_forgotten_memory(&id, "person").await.unwrap();
        let rows = db.get_memories_by_source_id("memory", &id).await.unwrap();
        assert_eq!(rows.len(), 1, "the new message was stored");
        assert_eq!(import(later).await.memories_stored, 1);
    }

    #[tokio::test]
    async fn forgotten_chat_rejects_an_import_already_ready_to_write() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db = Arc::new(db);
        let id = Vendor::Claude.build_source_id("c1");
        let first = bulk_import_conversations(
            db.clone(),
            &[make_convo("c1", &["first message"])],
            noop_emitter(),
            "imp_test",
        )
        .await
        .unwrap();
        assert_eq!(first.memories_stored, 1);
        assert!(!db.import_source_is_forgotten(&id).await.unwrap());
        let rows = db.get_memories_by_source_id("memory", &id).await.unwrap();
        assert_eq!(rows.len(), 1);
        let stored = rows
            .into_iter()
            .map(|row| (row.id, i64::from(row.chunk_index), row.content))
            .collect();
        let later = make_convo("c1", &["first message", "new message"]);
        let missing = pending_for_existing(&later, stored);
        assert_eq!(missing.new.len(), 1);
        let pending: Vec<_> = missing
            .new
            .iter()
            .map(|(index, message)| {
                (
                    id.clone(),
                    message.content.clone(),
                    later.title.clone(),
                    message.created_at,
                    *index,
                )
            })
            .collect();
        assert_eq!(
            db.forget_memory(&id, "person", "test").await.unwrap(),
            crate::db::ForgetOutcome::Forgotten
        );
        assert!(db.import_source_is_forgotten(&id).await.unwrap());
        let mut mixed = pending;
        let other_id = Vendor::Claude.build_source_id("c2");
        mixed.push((other_id.clone(), "other message".into(), None, None, 0));
        let (stored, left_out) = db
            .store_raw_import_memories_batch_checked(&mixed)
            .await
            .unwrap();
        assert_eq!(stored, 1);
        assert!(left_out.contains(&id));
        assert_eq!(
            db.get_memories_by_source_id("memory", &other_id)
                .await
                .unwrap()
                .len(),
            1
        );
        let rows = db.get_memories_by_source_id("memory", &id).await.unwrap();
        assert_eq!(rows.len(), 1, "the new message must not be stored");
    }

    /// A newer export of a chat that went on: the last question got its reply,
    /// a reply got the rest of its text, and a repeated message was sent again.
    #[tokio::test]
    async fn bulk_import_adds_the_new_messages_of_a_chat_that_went_on() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db_arc = Arc::new(db);
        let earlier = [
            "User: ferry?\nAssistant: Let me look.",
            "User: go on\nAssistant: ok",
            "User: and back?",
        ];
        let later = [
            "User: ferry?\nAssistant: Let me look.\n\nIt leaves at 11:25.",
            "User: go on\nAssistant: ok",
            "User: and back?\nAssistant: At 18:40.",
            "User: go on\nAssistant: ok",
            "User: book it\nAssistant: Done.",
        ];
        for (messages, updated, stored) in
            [(&earlier[..], 0, 3), (&later[..], 1, 2), (&later, 0, 0)]
        {
            let result = bulk_import_conversations(
                db_arc.clone(),
                &[make_convo("c1", messages)],
                noop_emitter(),
                "imp_test",
            )
            .await
            .unwrap();
            assert_eq!(result.conversations_updated, updated);
            assert_eq!(result.memories_stored, stored);
        }
        let contents: Vec<String> = db_arc
            .get_memories_by_source_id("memory", &Vendor::Claude.build_source_id("c1"))
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.content)
            .collect();
        assert_eq!(contents, later);
        assert_eq!(
            stored_chunk_indexes(&db_arc, "c1").await,
            vec![0, 1, 2, 3, 4]
        );
        assert_eq!(unembedded(&db_arc, "c1").await, 0);

        // The person moved the chat, then edited an earlier message in the
        // vendor's app: the edited message joins the chat where it is now.
        let source_id = Vendor::Claude.build_source_id("c1");
        for space in ["Travel", "Work"] {
            db_arc.create_space(space, None, false).await.unwrap();
        }
        db_arc
            .update_memory_space(&source_id, "Travel")
            .await
            .unwrap();
        let mut edited = later;
        edited[2] = "User: and back on Sunday?\nAssistant: At 17:10.";
        let import_edited = || async {
            bulk_import_conversations(
                db_arc.clone(),
                &[make_convo("c1", &edited)],
                noop_emitter(),
                "imp_test",
            )
            .await
            .unwrap()
            .memories_stored
        };
        assert_eq!(import_edited().await, 1);
        let rows = db_arc
            .get_memories_by_source_id("memory", &source_id)
            .await
            .unwrap();
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[5].content, edited[2]);
        assert_eq!(
            db_arc
                .scalar_for_test("SELECT COUNT(*) FROM memories WHERE space = 'Travel'")
                .await,
            6
        );
        // With its new messages it can still be moved.
        db_arc
            .update_memory_space(&source_id, "Work")
            .await
            .unwrap();
        assert_eq!(
            db_arc
                .scalar_for_test("SELECT COUNT(*) FROM memories WHERE space = 'Work'")
                .await,
            6
        );

        // A chat the person rewrote in Wenlan does not get its original back.
        db_arc
            .update_memory(&source_id, "Ferry booked for Sunday.")
            .await
            .unwrap();
        assert_eq!(import_edited().await, 0);
    }

    #[tokio::test]
    async fn bulk_import_empty_batch_returns_zeros() {
        let (db, _tmp) = crate::db::tests::test_db().await;
        let db_arc = Arc::new(db);

        let result = bulk_import_conversations(db_arc.clone(), &[], noop_emitter(), "imp_test")
            .await
            .unwrap();
        assert_eq!(result.conversations_ingested, 0);
        assert_eq!(result.conversations_skipped_existing, 0);
        assert_eq!(result.memories_stored, 0);
    }

    #[tokio::test]
    async fn import_state_roundtrip() {
        use super::ImportStage;

        let (db, _tmp) = crate::db::tests::test_db().await;
        let db_arc = Arc::new(db);

        let id = "imp_xyz".to_string();
        db_arc
            .start_import_state(&id, Vendor::Claude, "/tmp/test.zip")
            .await
            .unwrap();

        let loaded = db_arc.load_import_state(&id).await.unwrap().expect("row");
        assert_eq!(loaded.id, id);
        assert_eq!(loaded.vendor, Vendor::Claude);
        assert_eq!(loaded.stage, ImportStage::Parsing);

        db_arc
            .update_import_state_stage(&id, ImportStage::StageA, Some(42), Some(5))
            .await
            .unwrap();
        let loaded = db_arc.load_import_state(&id).await.unwrap().expect("row");
        assert_eq!(loaded.stage, ImportStage::StageA);
        assert_eq!(loaded.total_conversations, Some(42));
        assert_eq!(loaded.processed_conversations, 5);

        db_arc
            .update_import_state_stage(&id, ImportStage::Done, None, None)
            .await
            .unwrap();
        let loaded = db_arc.load_import_state(&id).await.unwrap().expect("row");
        assert_eq!(loaded.stage, ImportStage::Done);
        // total_conversations should be preserved from prior update
        assert_eq!(loaded.total_conversations, Some(42));
    }

    #[tokio::test]
    async fn fail_unfinished_imports_ends_only_non_terminal_rows() {
        use super::ImportStage;

        let (db, _tmp) = crate::db::tests::test_db().await;
        for (id, stage, error) in [
            ("imp_parsing", ImportStage::Parsing, None),
            ("imp_stage_a", ImportStage::StageA, None),
            ("imp_done", ImportStage::Done, None),
            (
                "imp_error",
                ImportStage::Error,
                Some("bulk ingest: disk full"),
            ),
        ] {
            db.start_import_state(id, Vendor::Claude, "/tmp/export.zip")
                .await
                .unwrap();
            db.update_import_state_stage_with_error(id, stage, Some(3), Some(1), error)
                .await
                .unwrap();
        }
        let done_before = db.load_import_state("imp_done").await.unwrap().unwrap();
        assert_eq!(db.list_pending_imports().await.unwrap().len(), 2);

        let message = "interrupted: the daemon restarted before this import finished";
        assert_eq!(db.fail_unfinished_imports(message).await.unwrap(), 2);

        for id in ["imp_parsing", "imp_stage_a"] {
            let row = db.load_import_state(id).await.unwrap().unwrap();
            assert_eq!(row.stage, ImportStage::Error, "{id}");
            assert_eq!(row.error_message.as_deref(), Some(message), "{id}");
            assert_eq!(row.processed_conversations, 1, "{id} keeps its progress");
        }
        let done = db.load_import_state("imp_done").await.unwrap().unwrap();
        assert_eq!(done.stage, ImportStage::Done);
        assert_eq!(done.error_message, None);
        assert_eq!(done.updated_at, done_before.updated_at);
        let error = db.load_import_state("imp_error").await.unwrap().unwrap();
        assert_eq!(error.stage, ImportStage::Error);
        assert_eq!(
            error.error_message.as_deref(),
            Some("bulk ingest: disk full"),
            "an already failed import keeps its own reason"
        );
        assert!(db.list_pending_imports().await.unwrap().is_empty());

        // Idempotent: a second boot finds nothing left to end.
        assert_eq!(db.fail_unfinished_imports(message).await.unwrap(), 0);
    }
}
