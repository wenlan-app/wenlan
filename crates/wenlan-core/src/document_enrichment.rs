// SPDX-License-Identifier: Apache-2.0
//! Canonical document-tier enrichment route (folder / multi-format ingest).
//!
//! [`run_document_enrichment_slice`] is the path the scheduler actually drives:
//! the ambient Document lane (`wenlan-server/src/scheduler/ambient.rs:309` via
//! `run_document_enrichment_slice_tick`, ambient.rs:518-530) calls it once per
//! ambient turn, spending exactly one LLM request and yielding at its durable
//! checkpoint. [`run_document_enrichment`] is the unbudgeted variant retained
//! for tests — it map-folds a whole document in one call sequence with no
//! per-turn checkpoint yield. Both are thin wrappers over the private
//! `run_document_enrichment_with_request_budget`, differing only in its
//! `requests_remaining` argument (`None` for the unbudgeted variant, `Some(1)`
//! for the slice). Sharing that inner function is what keeps seed-vs-production
//! fidelity by construction (Google "Rules of ML", Rule #32: re-use code
//! between training and serving pipelines) — mirroring the skew-discipline of
//! [`crate::ingest::run_canonical_enrichment`] for the memory tier.
//!
//! Pipeline for one file:
//! 1. **Parse** via [`crate::sources::directory::file_to_documents`], wrapped in
//!    `tokio::task::spawn_blocking` (PDF text extraction is CPU-heavy and must
//!    never run inline on an async request path).
//! 2. **Upsert** the merged file body through [`crate::db::MemoryDB::upsert_documents`]
//!    so EVERY chunk is embedded + provenance-stamped and the document is
//!    immediately searchable — before any LLM digest runs (§8-q2).
//! 3. **Map-fold**: one analysis LLM call per chunk, folding into a rolling
//!    digest capped at ~15K chars, with the fold spanning multiple ambient
//!    turns under the slice's one-request-per-turn budget. Each chunk's
//!    analysis is persisted as that chunk's summary and the queue is
//!    checkpointed AFTER every chunk ([`crate::db::MemoryDB::checkpoint_chunk`]),
//!    so a restart (or the next ambient turn) resumes mid-document without
//!    re-sending already-analyzed chunks to the LLM.
//! 4. **Outputs**: a summary + best-effort entities + exactly ONE
//!    `creation_kind='source'` page citing its own chunks (chunk-granular).
//!
//! Robustness: log-and-degrade at every step (an LLM/DB error warns and the step
//! degrades, never panics). On an LLM failure the route produces a DETERMINISTIC
//! stub SOURCE page (so the document is ALWAYS represented) and signals pause
//! (`mark_paused` with backoff) instead of burning retries in-loop — the
//! scheduler re-claims after the backoff and resumes from the checkpoint,
//! upgrading the stub to the real digest. A file that parses to nothing is
//! terminal (durable sync receipt + queue completion, no page).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::db::{DocEnrichmentQueueEntry, MemoryDB, MemoryDetail, UNFILED_SPACE_ID};
use crate::error::WenlanError;
use crate::llm_provider::{LlmProvider, LlmRequest};
use crate::post_write::{page_write, PageWrite};
use crate::prompts::PromptRegistry;
use crate::sources::directory::{
    document_source_id, file_to_documents, provenance_path, FileOutcome,
};
use crate::sources::okf::{concept_file_to_documents, ConceptOutcome, OkfConcept};
use crate::sources::{Source, SourceType};
#[cfg(test)]
use wenlan_types::requests::CreateConceptRequest;

/// Why a prepared document has no page: writing it failed.
pub(crate) const SOURCE_PAGE_NOT_WRITTEN: &str = "source page write failed";

/// Rolling-digest character cap (~15K).
const DIGEST_CHAR_CAP: usize = 15_000;

/// System prompt for the per-chunk map-fold analysis call. The document tier has
/// no registry prompt (the registry is memory-tier); this is a fixed, minimal
/// framing that folds each section into the running digest.
const ANALYSIS_SYSTEM_PROMPT: &str = "You are building a running digest of a document, one section at a time. \
Given the digest so far and the next section, reply with 1-3 concise sentences that capture the new section's key facts. \
Do not repeat the earlier digest; summarize only the new section.";

/// Result of enriching one queued document.
#[derive(Debug, Clone)]
pub struct DocumentEnrichmentOutcome {
    /// The canonical document `source_id` (`{source_id}::{provenance}`) under
    /// which the file's chunks live in `memories`.
    pub doc_source_id: String,
    /// The SOURCE page id. Set whenever a page (stub or digest) was written;
    /// empty when the file produced no ingestable content.
    pub page_id: String,
    /// The chunk ids the page cites (chunk-granular provenance).
    pub chunk_ids: Vec<String>,
    /// The folded map-fold digest (success), or the deterministic stub body
    /// (LLM failure / no LLM).
    pub summary: String,
    /// Best-effort entities extracted from the digest. Empty on the stub path or
    /// when extraction degrades.
    pub entities: Vec<String>,
    /// True when the map-fold ran to completion and the row was marked done.
    pub completed: bool,
    /// True when enrichment paused for retry (LLM failure or a transient DB/IO
    /// error), leaving the checkpoint intact for a later resume.
    pub paused: bool,
}

impl DocumentEnrichmentOutcome {
    fn terminal_no_page(doc_source_id: String) -> Self {
        Self {
            doc_source_id,
            page_id: String::new(),
            chunk_ids: Vec::new(),
            summary: String::new(),
            entities: Vec::new(),
            completed: false,
            paused: false,
        }
    }

    fn paused_no_page(doc_source_id: String) -> Self {
        Self {
            doc_source_id,
            page_id: String::new(),
            chunk_ids: Vec::new(),
            summary: String::new(),
            entities: Vec::new(),
            completed: false,
            paused: true,
        }
    }
}

/// How a queued document from an OKF bundle source is read. Documents of every
/// other source type have no profile and keep the folder parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OkfSourceProfile {
    /// The registered bundle root; concept ids are relative to it.
    pub bundle_root: PathBuf,
    /// The Space a newly imported concept page lands in.
    pub space: Option<String>,
}

/// The OKF profile of `source_id` among the registered sources, if it is an
/// OKF source.
pub fn okf_source_profile(sources: &[Source], source_id: &str) -> Option<OkfSourceProfile> {
    sources
        .iter()
        .find(|source| source.id == source_id && source.source_type == SourceType::Okf)
        .map(|source| OkfSourceProfile {
            bundle_root: source.path.clone(),
            space: source.space.clone(),
        })
}

/// The Space a folder source (`wenlan sources add <path> --space X`) puts
/// its new pages in, if it names one. OKF sources carry theirs in
/// [`OkfSourceProfile`] instead.
pub fn folder_source_space(sources: &[Source], source_id: &str) -> Option<String> {
    sources
        .iter()
        .find(|source| source.id == source_id && source.source_type == SourceType::Directory)
        .and_then(|source| source.space.clone())
}

/// Enrich a single queued document end-to-end. See the module docs for the full
/// contract. Never propagates an error: every failure mode maps to a returned
/// [`DocumentEnrichmentOutcome`] plus a queue transition
/// (`done` / `paused` / `waiting_for_provider`).
pub async fn run_document_enrichment(
    db: &MemoryDB,
    entry: &DocEnrichmentQueueEntry,
    knowledge_path: Option<&Path>,
    llm: Option<&Arc<dyn LlmProvider>>,
    prompts: &PromptRegistry,
) -> DocumentEnrichmentOutcome {
    run_document_enrichment_with_profile(db, entry, knowledge_path, llm, prompts, None).await
}

/// [`run_document_enrichment`] with the source profile given instead of looked
/// up, so a caller that already holds the registered sources does not read
/// the config file.
pub async fn run_document_enrichment_with_profile(
    db: &MemoryDB,
    entry: &DocEnrichmentQueueEntry,
    knowledge_path: Option<&Path>,
    llm: Option<&Arc<dyn LlmProvider>>,
    prompts: &PromptRegistry,
    profile: Option<&OkfSourceProfile>,
) -> DocumentEnrichmentOutcome {
    run_document_enrichment_with_request_budget(
        db,
        entry,
        knowledge_path,
        llm,
        prompts,
        None,
        profile,
        None,
    )
    .await
}

/// Advance a queued document by at most one LLM request, then yield its durable
/// checkpoint back to the ambient scheduler. Parsing and initial embedding are
/// still one bounded-by-file-size preparation step; map-fold and entity
/// extraction never share the same ambient turn.
///
/// The document's source profile is looked up here, from the registered
/// sources, so both ambient lanes (import prep and the ordinary tick) read an
/// OKF concept the same way.
pub async fn run_document_enrichment_slice(
    db: &MemoryDB,
    entry: &DocEnrichmentQueueEntry,
    knowledge_path: Option<&Path>,
    llm: Option<&Arc<dyn LlmProvider>>,
    prompts: &PromptRegistry,
) -> DocumentEnrichmentOutcome {
    let sources = crate::config::load_config().sources;
    let profile = okf_source_profile(&sources, &entry.source_id);
    let folder_space = folder_source_space(&sources, &entry.source_id);
    run_document_enrichment_with_request_budget(
        db,
        entry,
        knowledge_path,
        llm,
        prompts,
        Some(1),
        profile.as_ref(),
        folder_space.as_deref(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_document_enrichment_with_request_budget(
    db: &MemoryDB,
    entry: &DocEnrichmentQueueEntry,
    knowledge_path: Option<&Path>,
    llm: Option<&Arc<dyn LlmProvider>>,
    prompts: &PromptRegistry,
    mut requests_remaining: Option<usize>,
    profile: Option<&OkfSourceProfile>,
    folder_space: Option<&str>,
) -> DocumentEnrichmentOutcome {
    let source_id = entry.source_id.clone();
    let file_path = entry.file_path.clone();

    // Canonical document source_id — recomputed from provenance (a pure path op)
    // so a resumed run finds the file's chunks WITHOUT re-parsing. Shares the
    // ONE key authority (`document_source_id`) with folder-sync deletion so the
    // write-side id and the delete-side id can never drift apart.
    let provenance = provenance_path(Path::new(&file_path), knowledge_path);
    let doc_source_id = document_source_id(&source_id, Path::new(&file_path), knowledge_path);

    let is_fresh = entry.last_completed_chunk < 0;
    let mut prepared_chunks = None;
    let mut title = Path::new(&file_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("document")
        .to_string();

    // ── (1)+(2) fresh run only: parse (spawn_blocking) + upsert (embed all chunks) ──
    if is_fresh {
        let parse_source_id = source_id.clone();
        let parse_path = PathBuf::from(&file_path);
        let parse_knowledge = knowledge_path.map(|p| p.to_path_buf());
        let parse_bundle_root = profile.map(|profile| profile.bundle_root.clone());
        let parsed = tokio::task::spawn_blocking(move || match parse_bundle_root {
            Some(bundle_root) => okf_file_outcome(concept_file_to_documents(
                &parse_source_id,
                &parse_path,
                &bundle_root,
                parse_knowledge.as_deref(),
            )),
            None => (
                file_to_documents(&parse_source_id, &parse_path, parse_knowledge.as_deref()),
                None,
            ),
        })
        .await;

        let (docs, okf_concept) = match parsed {
            Ok((FileOutcome::Ingested(docs), concept)) => (docs, concept),
            Ok((outcome, _)) => {
                let (reason, now_blank) = match outcome {
                    FileOutcome::Skipped(reason) => (reason, true),
                    FileOutcome::NotRead(reason) | FileOutcome::Error(reason) => (reason, false),
                    FileOutcome::Ingested(_) => unreachable!("matched above"),
                };
                // The file was read and no longer holds the text stored from
                // it. A file that could not be read keeps its last text.
                if now_blank {
                    if let Err(error) = clear_stored_text(db, entry, &doc_source_id).await {
                        log::warn!("[doc-enrich] {file_path}: old text not removed: {error}");
                        pause(db, entry, "old text not removed").await;
                        return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
                    }
                }
                // A file that yields nothing ingestable won't improve on retry.
                // Still record sync_state so the next sync skips it instead of
                // re-parsing it every tick.
                log::warn!("[doc-enrich] {file_path}: not ingestable ({reason}); marking done");
                if !complete_with_sync_receipt(db, entry, false, Some(&reason)).await {
                    return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
                }
                return DocumentEnrichmentOutcome::terminal_no_page(doc_source_id);
            }
            Err(join_err) => {
                log::warn!("[doc-enrich] {file_path}: parse task failed: {join_err}");
                pause(db, entry, "parse task failed").await;
                return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
            }
        };

        if let Some(concept) = &okf_concept {
            title = concept.title.clone();
        } else if let Some(first) = docs.first() {
            title = first.title.clone();
        }
        // One file = one document: merge the parsed docs' bodies under the
        // canonical source_id. All chunks of a file share its content_hash.
        let body = docs
            .iter()
            .map(|d| d.content.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        let content_hash = docs.iter().find_map(|d| d.content_hash.clone());
        let Some(parsed_hash) = content_hash.as_deref() else {
            log::warn!("[doc-enrich] {file_path}: parsed document omitted content hash; pausing");
            pause(db, entry, "parsed document omitted content hash").await;
            return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
        };
        if entry.content_hash.as_deref() != Some(parsed_hash) {
            log::info!(
                "[doc-enrich] {file_path}: file hash changed after claim; requeueing current generation"
            );
            if let Err(error) = db
                .enqueue_document(&source_id, &file_path, Some(parsed_hash))
                .await
            {
                log::warn!("[doc-enrich] {file_path}: hash requeue failed: {error}");
                pause(db, entry, "file hash changed and requeue failed").await;
                return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
            }
            return DocumentEnrichmentOutcome {
                page_id: source_page_id(&source_id, &file_path),
                doc_source_id,
                chunk_ids: Vec::new(),
                summary: String::new(),
                entities: Vec::new(),
                completed: false,
                paused: false,
            };
        }
        // An OKF concept's provenance and links are stored before any page
        // write, so the write's own link refresh already sees them. Its Space
        // follows the page when the page exists (a user's move sticks), else
        // the source's Space.
        let mut document_space: Option<String> = None;
        if let (Some(concept), Some(profile)) = (&okf_concept, profile) {
            let page_id = source_page_id(&source_id, &file_path);
            if let Err(error) = db
                .upsert_okf_concept(
                    &page_id,
                    &source_id,
                    &concept.concept_id,
                    &concept.frontmatter,
                    &concept.links,
                )
                .await
            {
                log::warn!(
                    "[doc-enrich] {file_path}: OKF provenance write failed: {error}; pausing"
                );
                pause(db, entry, "OKF provenance write failed").await;
                return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
            }
            document_space = match db.get_page(&page_id).await {
                Ok(Some(page)) => Some(page.space.unwrap_or_else(|| UNFILED_SPACE_ID.to_string())),
                Ok(None) => profile.space.clone(),
                Err(error) => {
                    log::warn!(
                        "[doc-enrich] {file_path}: page Space read failed: {error}; pausing"
                    );
                    pause(db, entry, "page Space read failed").await;
                    return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
                }
            };
        } else if let Some(space) = folder_space {
            // A folder added to a Space: the same rule, the page's Space when
            // it exists (a user's move sticks), else the folder's.
            let page_id = source_page_id(&source_id, &file_path);
            document_space = match db.get_page(&page_id).await {
                Ok(Some(page)) => Some(page.space.unwrap_or_else(|| UNFILED_SPACE_ID.to_string())),
                Ok(None) => Some(space.to_string()),
                Err(error) => {
                    log::warn!(
                        "[doc-enrich] {file_path}: page Space read failed: {error}; pausing"
                    );
                    pause(db, entry, "page Space read failed").await;
                    return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
                }
            };
        }
        match db
            .prepared_document_generation(&doc_source_id, parsed_hash)
            .await
        {
            Ok(Some(chunks)) => {
                prepared_chunks = Some(chunks);
            }
            Ok(None) => {}
            Err(error) => {
                log::warn!(
                    "[doc-enrich] {file_path}: prepared generation check failed: {error}; pausing"
                );
                pause(db, entry, "prepared generation check failed").await;
                return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
            }
        }
        let last_modified = docs
            .first()
            .map(|d| d.last_modified)
            .unwrap_or_else(|| chrono::Utc::now().timestamp());
        let mut metadata = std::collections::HashMap::new();
        if let Some(ext) = docs.first().and_then(|d| d.metadata.get("extension")) {
            metadata.insert("extension".to_string(), ext.clone());
        }
        metadata.insert("path".to_string(), provenance.clone());

        let doc = crate::sources::RawDocument {
            source: "memory".to_string(),
            source_id: doc_source_id.clone(),
            title: title.clone(),
            content: body,
            last_modified,
            metadata,
            source_agent: Some("folder".to_string()),
            content_hash,
            space: document_space,
            ..Default::default()
        };
        if prepared_chunks.is_none() {
            if let Err(e) = db.upsert_whole_file(doc).await {
                log::warn!("[doc-enrich] {file_path}: upsert failed: {e}; pausing");
                pause(db, entry, "upsert failed").await;
                return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
            }
        }
    }

    // A file the person forgot keeps its new text for a restore, and goes no
    // further: no model and no page.
    match db.import_source_is_forgotten(&doc_source_id).await {
        Ok(true) => {
            if !complete_with_sync_receipt(db, entry, false, None).await {
                return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
            }
            return DocumentEnrichmentOutcome::terminal_no_page(doc_source_id);
        }
        Ok(false) => {}
        Err(error) => {
            log::warn!("[doc-enrich] {file_path}: forgotten state read failed: {error}");
            pause(db, entry, "forgotten state read failed").await;
            return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
        }
    }

    // ── read the stored chunks (ordered by chunk_index) ──
    let chunks = match prepared_chunks {
        Some(chunks) => chunks,
        None => match db.get_memories_by_source_id("memory", &doc_source_id).await {
            Ok(c) => c,
            Err(e) => {
                log::warn!("[doc-enrich] {file_path}: read chunks failed: {e}; pausing");
                pause(db, entry, "read chunks failed").await;
                return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
            }
        },
    };
    let chunk_ids: Vec<String> = chunks.iter().map(|c| c.id.clone()).collect();
    let page_id = source_page_id(&source_id, &file_path);

    if chunks.is_empty() {
        log::warn!("[doc-enrich] {file_path}: no chunks after upsert; marking done");
        if !complete_with_sync_receipt(db, entry, false, None).await {
            return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
        }
        return DocumentEnrichmentOutcome::terminal_no_page(doc_source_id);
    }
    // A legacy desktop watcher could have stored the same file under its
    // bare path (`local_files`) before the registered folder source queued this
    // canonical `folder` generation. Retire that legacy search copy only after
    // the committed canonical chunks have been read back. OKF has its own
    // provenance and Space rules, so it is deliberately excluded here.
    if profile.is_none() && is_fresh {
        if let Some(expected_hash) = entry.content_hash.as_deref() {
            let legacy_paths = match matching_legacy_directory_copy_paths(db, &file_path).await {
                Ok(paths) => paths,
                Err(error) => {
                    log::error!(
                        "[doc-enrich] {file_path}: legacy duplicate path lookup failed: {error}; pausing"
                    );
                    pause(db, entry, "legacy duplicate path lookup failed").await;
                    return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
                }
            };
            for legacy_path in legacy_paths {
                match db
                    .retire_legacy_directory_copies(
                        &legacy_path,
                        &source_id,
                        Path::new(&file_path),
                        knowledge_path,
                        expected_hash,
                        None,
                    )
                    .await
                {
                    Ok(retired) if retired > 0 => log::info!(
                        "[doc-enrich] {file_path}: retired {retired} retained legacy duplicate chunk(s) from {legacy_path}"
                    ),
                    Ok(_) => {}
                    Err(error) => {
                        log::error!(
                            "[doc-enrich] {file_path}: legacy duplicate reconciliation failed: {error}; pausing"
                        );
                        pause(db, entry, "legacy duplicate reconciliation failed").await;
                        return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
                    }
                }
            }
        } else {
            log::warn!(
                "[doc-enrich] {file_path}: cannot reconcile legacy duplicate without a committed content hash"
            );
        }
    }
    if let Some(stored_title) = chunks
        .iter()
        .map(|c| c.title.trim())
        .find(|title| !title.is_empty())
    {
        title = stored_title.to_string();
    }
    // The page is the whole file, not the section its first chunk came from.
    let title = crate::chunker::markdown::strip_section_label(&title);

    // ── (3) map-fold: rebuild the digest from checkpointed summaries, then
    // analyze only the not-yet-completed chunks. ──
    let mut digest = String::new();
    for c in &chunks {
        if (c.chunk_index as i64) <= entry.last_completed_chunk {
            if let Some(s) = c.summary.as_deref() {
                fold_digest(&mut digest, s);
            }
        }
    }

    let start = (entry.last_completed_chunk + 1).max(0);
    let mut llm_failed = false;
    if let Some(llm) = llm {
        for c in chunks.iter().filter(|c| (c.chunk_index as i64) >= start) {
            if requests_remaining == Some(0) {
                return yield_document_slice(db, entry, doc_source_id, page_id, chunk_ids, digest)
                    .await;
            }
            if let Some(remaining) = requests_remaining.as_mut() {
                *remaining = remaining.saturating_sub(1);
            }
            let user_prompt = format!("Digest so far:\n{}\n\nNext section:\n{}", digest, c.content);
            match llm
                .generate(LlmRequest {
                    system_prompt: Some(ANALYSIS_SYSTEM_PROMPT.to_string()),
                    user_prompt,
                    max_tokens: 256,
                    temperature: 0.2,
                    label: Some("doc_analysis".to_string()),
                    timeout_secs: None,
                })
                .await
            {
                Ok(analysis) => {
                    let analysis = analysis.trim().to_string();
                    // The summary and resume point are one durable fact. Commit
                    // them atomically before yielding this bounded slice.
                    if let Err(e) = db
                        .persist_document_chunk_progress_at_hash(
                            &doc_source_id,
                            c.chunk_index as i64,
                            &analysis,
                            &source_id,
                            &file_path,
                            entry.content_hash.as_deref(),
                        )
                        .await
                    {
                        log::warn!(
                            "[doc-enrich] {file_path}: durable chunk checkpoint({}) failed: {e}; pausing",
                            c.chunk_index
                        );
                        pause(db, entry, "durable chunk checkpoint failed").await;
                        return DocumentEnrichmentOutcome {
                            doc_source_id,
                            page_id,
                            chunk_ids,
                            summary: digest,
                            entities: Vec::new(),
                            completed: false,
                            paused: true,
                        };
                    }
                    fold_digest(&mut digest, &analysis);
                }
                Err(e) => {
                    // LLM failure: do NOT burn retries in-loop. Fall through to the
                    // deterministic stub page + pause; the checkpoint preserves the
                    // chunks already analyzed for the retry.
                    log::warn!(
                        "[doc-enrich] {file_path}: analysis LLM failed at chunk {}: {e}; pausing",
                        c.chunk_index
                    );
                    llm_failed = true;
                    break;
                }
            }
        }
    }

    if !llm_failed && llm.is_some() && requests_remaining == Some(0) {
        return yield_document_slice(db, entry, doc_source_id, page_id, chunk_ids, digest).await;
    }

    // ── (4) outputs: exactly one SOURCE page (always), summary + entities ──
    let page_space = profile
        .and_then(|profile| profile.space.as_deref())
        .or(folder_space);
    if llm_failed || llm.is_none() {
        // Deterministic stub SOURCE page so the document is ALWAYS represented.
        // An OKF concept's own description stands in for the missing summary.
        let body = stub_page_body(&chunks);
        let description = match profile {
            Some(_) => okf_description(db, &page_id).await,
            None => None,
        };
        let mut stub_page_failed = false;
        if let Err(e) = write_document_source_page(
            db,
            entry,
            &page_id,
            &title,
            description.as_deref(),
            &body,
            &chunk_ids,
            page_space,
        )
        .await
        {
            if db
                .import_source_is_forgotten(&doc_source_id)
                .await
                .unwrap_or(false)
            {
                if !complete_with_sync_receipt(db, entry, false, None).await {
                    return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
                }
                return DocumentEnrichmentOutcome::terminal_no_page(doc_source_id);
            }
            log::warn!("[doc-enrich] {file_path}: stub source page write failed: {e}");
            stub_page_failed = true;
        }
        if llm_failed {
            pause(db, entry, "analysis LLM failed").await;
            return DocumentEnrichmentOutcome {
                doc_source_id,
                page_id,
                chunk_ids,
                summary: body,
                entities: Vec::new(),
                completed: false,
                paused: true,
            };
        }
        // The deterministic preparation is searchable, but model-derived
        // enrichment remains parked until the user authorizes a provider.
        let reason = stub_page_failed.then_some(SOURCE_PAGE_NOT_WRITTEN);
        if !complete_with_sync_receipt(db, entry, true, reason).await {
            return DocumentEnrichmentOutcome {
                doc_source_id,
                page_id,
                chunk_ids,
                summary: body,
                entities: Vec::new(),
                completed: false,
                paused: true,
            };
        }
        return DocumentEnrichmentOutcome {
            doc_source_id,
            page_id,
            chunk_ids,
            summary: body,
            entities: Vec::new(),
            completed: false,
            paused: false,
        };
    }

    // Success: best-effort entity extraction over the digest, then the real page.
    let entities = match llm {
        Some(llm) => {
            if let Some(remaining) = requests_remaining.as_mut() {
                *remaining = remaining.saturating_sub(1);
            }
            let user_prompt: String = digest.chars().take(4000).collect();
            match llm
                .generate(LlmRequest {
                    system_prompt: Some(prompts.extract_knowledge_graph.clone()),
                    user_prompt,
                    max_tokens: 512,
                    temperature: 0.1,
                    label: Some("doc_entities".to_string()),
                    timeout_secs: None,
                })
                .await
            {
                Ok(out) => parse_entities(&out),
                Err(e) => {
                    log::warn!("[doc-enrich] {file_path}: entity extraction failed: {e}");
                    Vec::new()
                }
            }
        }
        None => Vec::new(),
    };

    // An OKF concept carries its own one-line description. Prefer it over a
    // digest prefix here too, so a bundle imported with a provider and the
    // same bundle imported without one do not summarize differently.
    let summary_line: String = match profile {
        Some(_) => match okf_description(db, &page_id).await {
            Some(description) => description,
            None => digest.chars().take(280).collect(),
        },
        None => digest.chars().take(280).collect(),
    };
    if let Err(e) = write_document_source_page(
        db,
        entry,
        &page_id,
        &title,
        Some(&summary_line),
        &digest,
        &chunk_ids,
        page_space,
    )
    .await
    {
        if db
            .import_source_is_forgotten(&doc_source_id)
            .await
            .unwrap_or(false)
        {
            if !complete_with_sync_receipt(db, entry, false, None).await {
                return DocumentEnrichmentOutcome::paused_no_page(doc_source_id);
            }
            return DocumentEnrichmentOutcome::terminal_no_page(doc_source_id);
        }
        log::warn!("[doc-enrich] {file_path}: source page write failed: {e}; pausing");
        pause(db, entry, SOURCE_PAGE_NOT_WRITTEN).await;
        return DocumentEnrichmentOutcome {
            doc_source_id,
            page_id,
            chunk_ids,
            summary: digest,
            entities,
            completed: false,
            paused: true,
        };
    }

    if !complete_with_sync_receipt(db, entry, false, None).await {
        return DocumentEnrichmentOutcome {
            doc_source_id,
            page_id,
            chunk_ids,
            summary: digest,
            entities,
            completed: false,
            paused: true,
        };
    }
    DocumentEnrichmentOutcome {
        doc_source_id,
        page_id,
        chunk_ids,
        summary: digest,
        entities,
        completed: true,
        paused: false,
    }
}

/// Enumerate old watcher paths once for a fresh canonical generation and
/// resolve physical identity away from the database connection's async lock.
/// Returning the original spelling preserves the exact legacy source_id used
/// by the transactional retirement helper.
async fn matching_legacy_directory_copy_paths(
    db: &MemoryDB,
    registered_file_path: &str,
) -> Result<Vec<String>, WenlanError> {
    let legacy_paths = db.legacy_directory_copy_paths().await?;
    let registered_file_path = PathBuf::from(registered_file_path);
    tokio::task::spawn_blocking(move || {
        let Ok(registered_canonical) = std::fs::canonicalize(&registered_file_path) else {
            return Vec::new();
        };
        legacy_paths
            .into_iter()
            .filter(|legacy_path| {
                std::fs::canonicalize(legacy_path)
                    .is_ok_and(|legacy_canonical| legacy_canonical == registered_canonical)
            })
            .collect()
    })
    .await
    .map_err(|error| WenlanError::VectorDb(format!("legacy-copy path resolution: {error}")))
}

async fn yield_document_slice(
    db: &MemoryDB,
    entry: &DocEnrichmentQueueEntry,
    doc_source_id: String,
    page_id: String,
    chunk_ids: Vec<String>,
    summary: String,
) -> DocumentEnrichmentOutcome {
    match db
        .yield_document_enrichment_at_hash(
            &entry.source_id,
            &entry.file_path,
            entry.content_hash.as_deref(),
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            log::info!(
                "[doc-enrich] {}: stale worker did not yield a newer generation",
                entry.file_path
            );
            return DocumentEnrichmentOutcome {
                doc_source_id,
                page_id,
                chunk_ids,
                summary,
                entities: Vec::new(),
                completed: false,
                paused: false,
            };
        }
        Err(error) => {
            log::warn!(
                "[doc-enrich] {}: failed to yield ambient slice: {error}",
                entry.file_path
            );
            pause(db, entry, "ambient slice yield failed").await;
            return DocumentEnrichmentOutcome {
                doc_source_id,
                page_id,
                chunk_ids,
                summary,
                entities: Vec::new(),
                completed: false,
                paused: true,
            };
        }
    }
    DocumentEnrichmentOutcome {
        doc_source_id,
        page_id,
        chunk_ids,
        summary,
        entities: Vec::new(),
        completed: false,
        paused: false,
    }
}

/// Atomically record the file's tracked `source_sync_state` and transition the
/// queue row to its next durable state. A failed receipt pauses the row for retry.
/// `reason` stays on the finished row (why it is unreadable, or what failed).
/// The scan-side mtime+hash skip and the deletion diff both read this table:
/// without the write, a directory file is re-enqueued on every sync and its
/// chunks are never reaped after deletion.
///
/// Self-healing against mid-enrichment modification: the file is re-stat'd and
/// re-hashed NOW. If the hash still matches the enqueue-time hash, the row gets
/// the current mtime (normal). If it no longer matches — or the file vanished —
/// the row is written with `mtime_ns = 0` and the ENQUEUE-time hash, so the
/// next sync cannot mtime-skip it: it re-hashes, sees the drift, and re-enriches
/// (or, for a vanished file, the deletion diff reaps the chunks just written).
async fn complete_with_sync_receipt(
    db: &MemoryDB,
    entry: &DocEnrichmentQueueEntry,
    wait_for_provider: bool,
    reason: Option<&str>,
) -> bool {
    let path = PathBuf::from(&entry.file_path);
    let stat = tokio::task::spawn_blocking(move || {
        let meta = std::fs::metadata(&path).ok()?;
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);
        let bytes = crate::sources::directory::read_file_bytes(&path).ok()?;
        Some((mtime_ns, crate::sources::directory::sha256_hex(&bytes)))
    })
    .await
    .ok()
    .flatten();

    let enqueue_hash = entry.content_hash.as_deref();
    let (mtime_ns, hash) = match (&stat, enqueue_hash) {
        (Some((m, now)), Some(eh)) if now == eh => (*m, now.clone()),
        // No pinned enqueue hash: trust the file as it stands now.
        (Some((m, now)), None) => (*m, now.clone()),
        // Changed mid-enrichment: force the next sync to re-check content.
        (Some(_), Some(eh)) => (0, eh.to_string()),
        // Vanished mid-enrichment: still track it so the deletion diff reaps
        // the chunks this run just wrote.
        (None, eh) => (0, eh.unwrap_or_default().to_string()),
    };
    let receipt = if wait_for_provider {
        db.defer_document_enrichment_until_provider(
            &entry.source_id,
            &entry.file_path,
            mtime_ns,
            &hash,
            reason,
        )
        .await
    } else if let Some(reason) = reason {
        db.complete_unreadable_document(&entry.source_id, &entry.file_path, mtime_ns, &hash, reason)
            .await
    } else {
        db.complete_document_enrichment(&entry.source_id, &entry.file_path, mtime_ns, &hash)
            .await
    };
    if let Err(e) = receipt {
        log::warn!(
            "[doc-enrich] {}: completion receipt failed: {e}; pausing",
            entry.file_path
        );
        pause(db, entry, "source sync receipt failed").await;
        return false;
    }
    true
}

/// Pause a document for retry with an exponential-ish backoff. `mark_paused`
/// bumps the attempt counter; the checkpoint is left intact.
async fn pause(db: &MemoryDB, entry: &DocEnrichmentQueueEntry, reason: &str) {
    let retry_at = chrono::Utc::now().timestamp() + retry_backoff_secs(entry.attempt_count);
    match db
        .mark_paused_at_hash(
            &entry.source_id,
            &entry.file_path,
            entry.content_hash.as_deref(),
            reason,
            Some(retry_at),
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => log::info!(
            "[doc-enrich] {}: stale worker did not pause a newer generation",
            entry.file_path
        ),
        Err(e) => log::warn!("[doc-enrich] {}: mark_paused failed: {e}", entry.file_path),
    }
}

/// Return the exact claimed generation to the retry queue after an unwind at
/// an outer task boundary. The content-hash CAS prevents a stale worker from
/// pausing a newer file generation, while preserving the durable checkpoint.
pub async fn pause_document_enrichment_after_panic(db: &MemoryDB, entry: &DocEnrichmentQueueEntry) {
    pause(db, entry, "document enrichment panicked").await;
}

/// Map an OKF concept read onto the folder parse's outcome, keeping the
/// concept for provenance. A deprecated concept yields nothing to ingest: the
/// sync removes deprecated concepts, and a file that turned deprecated after
/// it was queued fails the completion receipt's re-hash, so the next sync
/// sees it as changed and removes it.
fn okf_file_outcome(outcome: ConceptOutcome) -> (FileOutcome, Option<OkfConcept>) {
    match outcome {
        ConceptOutcome::Ingested { concept, documents } => {
            (FileOutcome::Ingested(documents), Some(concept))
        }
        ConceptOutcome::Deprecated(concept) => (
            FileOutcome::NotRead(format!("OKF concept {} is deprecated", concept.concept_id)),
            None,
        ),
        ConceptOutcome::Skipped(reason) => (FileOutcome::NotRead(reason), None),
        ConceptOutcome::Error(reason) => (FileOutcome::Error(reason), None),
    }
}

/// The stored `description` of an imported concept, trimmed, if any.
async fn okf_description(db: &MemoryDB, page_id: &str) -> Option<String> {
    let record = match db.get_okf_concept(page_id).await {
        Ok(record) => record?,
        Err(error) => {
            log::warn!("[doc-enrich] {page_id}: OKF provenance read failed: {error}");
            return None;
        }
    };
    record
        .frontmatter
        .get("description")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|description| !description.is_empty())
        .map(str::to_string)
}

/// Take an emptied file's old text out of its source page and its passages, so
/// search no longer answers with it. A page the person edited is left alone.
async fn clear_stored_text(
    db: &MemoryDB,
    entry: &DocEnrichmentQueueEntry,
    doc_source_id: &str,
) -> Result<(), WenlanError> {
    let page_id = source_page_id(&entry.source_id, &entry.file_path);
    if let Some(page) = db.get_page(&page_id).await? {
        if page.creation_kind == "source" && !page.user_edited {
            // Not written when the page or the file changed meanwhile.
            db.replace_source_page_at_document_hash(
                &page_id,
                &page.title,
                None,
                "",
                &[],
                "doc-enrich",
                &entry.source_id,
                &entry.file_path,
                entry.content_hash.as_deref(),
                page.version,
            )
            .await?;
        }
    }
    db.delete_by_source_id("memory", doc_source_id).await
}

#[allow(clippy::too_many_arguments)]
async fn write_document_source_page(
    db: &MemoryDB,
    entry: &DocEnrichmentQueueEntry,
    page_id: &str,
    title: &str,
    summary: Option<&str>,
    content: &str,
    chunk_ids: &[String],
    space: Option<&str>,
) -> Result<(), WenlanError> {
    let expected_page_version = db.get_page(page_id).await?.map(|page| page.version);
    page_write(
        db,
        PageWrite::DocumentSource {
            page_id,
            title,
            summary,
            content,
            source_memory_ids: chunk_ids,
            queue_source_id: &entry.source_id,
            file_path: &entry.file_path,
            expected_content_hash: entry.content_hash.as_deref(),
            expected_page_version,
            space,
            agent: "doc-enrich",
        },
    )
    .await?;
    refresh_okf_linkers(db, page_id).await;
    Ok(())
}

/// Once an imported concept's page is written, pages of its bundle that
/// link to it re-resolve, so a link written before its target arrived stops
/// being unresolved. Best effort: the page write already succeeded, and a
/// missed refresh only leaves that link unresolved until the linking page is
/// written again.
async fn refresh_okf_linkers(db: &MemoryDB, page_id: &str) {
    let record = match db.get_okf_concept(page_id).await {
        Ok(Some(record)) => record,
        Ok(None) => return,
        Err(error) => {
            log::warn!("[doc-enrich] {page_id}: OKF provenance read failed: {error}");
            return;
        }
    };
    if let Err(error) = db
        .refresh_okf_concept_linkers(&record.source_id, &[record.concept_id], &[])
        .await
    {
        log::warn!("[doc-enrich] {page_id}: OKF linker refresh failed: {error}");
    }
}

/// Write (idempotently) the single `creation_kind='source'` page for a document,
/// citing its chunks. Existing machine-owned source Pages update in place so a
/// failed retry cannot delete the last valid Page or its provenance.
#[cfg(test)]
async fn write_source_page(
    db: &MemoryDB,
    page_id: &str,
    title: &str,
    summary: Option<&str>,
    content: &str,
    chunk_ids: &[String],
) -> Result<(), WenlanError> {
    if db.get_page(page_id).await?.is_some() {
        return page_write(
            db,
            PageWrite::ReplaceSource {
                page_id,
                title,
                summary,
                content,
                source_memory_ids: chunk_ids,
                agent: "doc-enrich",
            },
        )
        .await
        .map(|_| ());
    }
    let req = CreateConceptRequest {
        title: title.to_string(),
        content: content.to_string(),
        summary: summary.map(str::to_string),
        entity_id: None,
        space: (None).into(),
        source_memory_ids: chunk_ids.to_vec(),
        creation_kind: Some("source".to_string()),
        workspace: None,
    };
    page_write(
        db,
        PageWrite::Create {
            page_id: Some(page_id),
            req,
            agent: "doc-enrich",
            knowledge_path: None,
            page_min_cluster_size: 1,
            page_match_threshold: 0.0,
            citations_json: None,
            basis_marks: Vec::new(),
            basis_space_guard: None,
            skip_protected_title_match: false,
            member_write: false,
            research_write: None,
        },
    )
    .await
    .map(|_| ())
}

/// Retry backoff (seconds) for a paused document, given the attempt count BEFORE
/// this failure (`mark_paused` increments it). Exponential-ish, capped at 1h.
fn retry_backoff_secs(attempt_count: i64) -> i64 {
    let base: i64 = 60;
    let shift = attempt_count.clamp(0, 6) as u32;
    base.saturating_mul(1i64 << shift).min(3600)
}

/// Deterministic SOURCE page id for a document, stable across retries.
pub fn source_page_id(source_id: &str, file_path: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"source_page::");
    hasher.update(source_id.as_bytes());
    hasher.update(b"::");
    hasher.update(file_path.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    format!("src_{}", &hex[..16])
}

/// Recognize old shared copies that retained the id but lack the source kind.
pub(crate) fn is_source_page_id(id: &str) -> bool {
    id.strip_prefix("src_").is_some_and(|suffix| {
        suffix.len() == 16
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

/// Deterministic stub page body (no LLM) — the file's chunk text, capped. Used
/// so a SOURCE page always exists even when enrichment has not run yet. The text
/// stays as the file has it: every reader shows the page title on its own.
fn stub_page_body(chunks: &[MemoryDetail]) -> String {
    let mut body = String::new();
    for c in chunks {
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(&c.content);
    }
    body.chars().take(DIGEST_CHAR_CAP).collect()
}

/// Fold a chunk analysis into the rolling digest, capping at [`DIGEST_CHAR_CAP`]
/// characters (UTF-8 safe — never byte-slices mid-char).
fn fold_digest(digest: &mut String, analysis: &str) {
    let trimmed = analysis.trim();
    if trimmed.is_empty() {
        return;
    }
    if !digest.is_empty() {
        digest.push('\n');
    }
    digest.push_str(trimmed);
    if digest.chars().count() > DIGEST_CHAR_CAP {
        *digest = digest.chars().take(DIGEST_CHAR_CAP).collect();
    }
}

/// Leniently pull entity names out of an LLM response. Accepts a plain array of
/// names (`["rust","tdd"]`), the `extract_knowledge_graph` shape
/// (`[{"entities":[{"name":"..."}]}]`), or a single `{"entities":[...]}` object.
/// Degrades to an empty vec on any parse failure. Names are trimmed + deduped
/// (order-preserving).
fn parse_entities(response: &str) -> Vec<String> {
    let json = crate::engine::extract_json_array(response)
        .or_else(|| crate::engine::extract_json(response).map(|s| s.to_string()));
    let Some(json) = json else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&json) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    collect_entity_names(&value, &mut names);
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| !n.is_empty() && seen.insert(n.clone()));
    names
}

fn collect_entity_names(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) => out.push(s.trim().to_string()),
        serde_json::Value::Array(arr) => {
            for v in arr {
                collect_entity_names(v, out);
            }
        }
        serde_json::Value::Object(map) => {
            if let Some(serde_json::Value::String(n)) = map.get("name") {
                out.push(n.trim().to_string());
            }
            if let Some(ents) = map.get("entities") {
                collect_entity_names(ents, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::NoopEmitter;
    use crate::llm_provider::{LlmBackend, LlmError, SequencedMockProvider};
    use crate::read_scope::ReadScope;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn test_db() -> (MemoryDB, tempfile::TempDir) {
        let dir = tempfile::TempDir::new().unwrap();
        let db_path = dir.path().join("origin_memory.db");
        let db = MemoryDB::new(db_path.as_path(), Arc::new(NoopEmitter))
            .await
            .unwrap();
        (db, dir)
    }

    /// Write a temp file whose prose reliably chunks into several (>= 3) chunks in
    /// both the char-based and token-aware chunker configurations, and enqueue it.
    /// Returns (path, canonical unique marker present in the content).
    fn write_doc(dir: &Path) -> PathBuf {
        let path = dir.join("doc.txt");
        // ~6K chars of distinct sentences; contains the unique token "Wenlanborg"
        // so a search proves the chunks are embedded + retrievable.
        let mut body = String::new();
        body.push_str("Wenlanborg is the code name for the folder ingestion subsystem.\n\n");
        for i in 0..80 {
            body.push_str(&format!(
                "Paragraph {i} describes an aspect of the document ingestion pipeline in careful, \
                 concrete detail so that the fixed-size and token-aware chunkers both split it into \
                 multiple sections rather than a single chunk. It keeps going for a while.\n\n"
            ));
        }
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(body.as_bytes()).unwrap();
        path
    }

    /// Corruption recovery needs three distinguishable chunks, not a large
    /// prose document. Each paragraph fits the token budget, while two do not;
    /// the same text also spans several character-fallback chunks.
    fn write_prepared_generation_doc(dir: &Path) -> PathBuf {
        let path = dir.join("doc.txt");
        let mut body = String::new();
        for index in 0..3 {
            body.push_str(&format!(
                "Section {index}. {}\n\n",
                "go do no up by on in of to we ".repeat(31)
            ));
        }
        std::fs::write(&path, body).unwrap();
        path
    }

    /// Markdown fixture whose parsed chunk title differs from the file stem.
    /// This exposes resume-title drift: a resumed run should reuse the stored
    /// parsed title from chunks instead of falling back to `file_stem`.
    fn write_markdown_doc(dir: &Path) -> PathBuf {
        let path = dir.join("resume-title.md");
        let mut body = String::new();
        body.push_str("# Canonical Parsed Heading\n\n");
        body.push_str("Wenlanborg is the code name for the folder ingestion subsystem.\n\n");
        for i in 0..80 {
            body.push_str(&format!(
                "Paragraph {i} describes an aspect of the document ingestion pipeline in careful, \
                 concrete detail so that the markdown chunker splits this note into multiple \
                 sections rather than a single chunk. It keeps going for a while.\n\n"
            ));
        }
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(body.as_bytes()).unwrap();
        path
    }

    fn analysis_responses() -> Vec<String> {
        (0..128)
            .map(|i| format!("SECTION_ANALYSIS_{i:03}"))
            .collect()
    }

    fn file_hash(path: &Path) -> String {
        crate::sources::directory::sha256_hex(&std::fs::read(path).unwrap())
    }

    fn mock(responses: &[String]) -> Arc<dyn LlmProvider> {
        Arc::new(SequencedMockProvider::new(
            responses.iter().map(String::as_str).collect(),
        ))
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct MemoryInventoryRow {
        id: String,
        content: String,
        title: String,
        source: String,
        source_id: String,
        chunk_index: i64,
        content_hash: Option<String>,
        space: Option<String>,
        version: i64,
        summary: Option<String>,
    }

    async fn memory_inventory(db: &MemoryDB, source_id: &str) -> Vec<MemoryInventoryRow> {
        let conn = db.test_primary_session().await;
        let mut rows = conn
            .query(
                "SELECT id, content, title, source, source_id, chunk_index,
                        content_hash, space, version, summary
                 FROM memories
                 WHERE source = 'memory' AND source_id = ?1
                 ORDER BY chunk_index ASC, id ASC",
                [source_id],
            )
            .await
            .unwrap();
        let mut inventory = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            inventory.push(MemoryInventoryRow {
                id: row.get::<String>(0).unwrap(),
                content: row.get::<String>(1).unwrap(),
                title: row.get::<String>(2).unwrap(),
                source: row.get::<String>(3).unwrap(),
                source_id: row.get::<String>(4).unwrap(),
                chunk_index: row.get::<i64>(5).unwrap(),
                content_hash: row.get::<Option<String>>(6).unwrap(),
                space: row.get::<Option<String>>(7).unwrap(),
                version: row.get::<i64>(8).unwrap(),
                summary: row.get::<Option<String>>(9).unwrap(),
            });
        }
        inventory
    }

    #[derive(Debug, Clone, Copy)]
    enum PreparedGenerationCorruption {
        BlobContentHash,
        BlobContent,
        BlobSummary,
        NullVersion,
        MixedVersion,
        ZeroVersion,
        DuplicateChunkIndex,
        GappedChunkIndex,
        NonzeroStartChunkIndex,
    }

    impl PreparedGenerationCorruption {
        fn expected_replacement_version(self) -> i64 {
            match self {
                Self::MixedVersion => 3,
                Self::ZeroVersion => 1,
                _ => 2,
            }
        }
    }

    async fn assert_corrupt_prepared_generation_is_replaced(
        corruption: PreparedGenerationCorruption,
    ) {
        let (db, dir) = test_db().await;
        let path = write_prepared_generation_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let first_entry = db.claim_next_pending().await.unwrap().expect("first claim");
        let llm: Arc<dyn LlmProvider> = Arc::new(FailingProvider);
        let first = run_document_enrichment(
            &db,
            &first_entry,
            None,
            Some(&llm),
            &PromptRegistry::default(),
        )
        .await;
        assert!(
            first.paused,
            "{corruption:?}: first attempt prepares chunks"
        );
        let mut expected_inventory = memory_inventory(&db, &first.doc_source_id).await;
        assert!(
            expected_inventory.len() >= 3,
            "{corruption:?}: fixture is multi-chunk"
        );
        assert!(
            expected_inventory.len() <= 8,
            "{corruption:?}: corruption fixture must stay bounded"
        );
        let first_id = expected_inventory[0].id.clone();
        let second_id = expected_inventory[1].id.clone();
        let last_id = expected_inventory.last().unwrap().id.clone();

        {
            let conn = db.test_primary_session().await;
            match corruption {
                PreparedGenerationCorruption::BlobContentHash => {
                    conn.execute(
                        "UPDATE memories SET content_hash = x'80' WHERE id = ?1",
                        [first_id.as_str()],
                    )
                    .await
                    .unwrap();
                }
                PreparedGenerationCorruption::BlobContent => {
                    conn.execute(
                        "UPDATE memories SET content = x'80' WHERE id = ?1",
                        [first_id.as_str()],
                    )
                    .await
                    .unwrap();
                }
                PreparedGenerationCorruption::BlobSummary => {
                    conn.execute(
                        "UPDATE memories SET summary = x'80' WHERE id = ?1",
                        [first_id.as_str()],
                    )
                    .await
                    .unwrap();
                }
                PreparedGenerationCorruption::NullVersion => {
                    conn.execute(
                        "UPDATE memories SET version = NULL WHERE id = ?1",
                        [first_id.as_str()],
                    )
                    .await
                    .unwrap();
                }
                PreparedGenerationCorruption::MixedVersion => {
                    conn.execute(
                        "UPDATE memories SET version = 2 WHERE id = ?1",
                        [first_id.as_str()],
                    )
                    .await
                    .unwrap();
                }
                PreparedGenerationCorruption::ZeroVersion => {
                    conn.execute(
                        "UPDATE memories SET version = 0
                         WHERE source = 'memory' AND source_id = ?1",
                        [first.doc_source_id.as_str()],
                    )
                    .await
                    .unwrap();
                }
                PreparedGenerationCorruption::DuplicateChunkIndex => {
                    conn.execute(
                        "UPDATE memories SET chunk_index = 0 WHERE id = ?1",
                        [second_id.as_str()],
                    )
                    .await
                    .unwrap();
                }
                PreparedGenerationCorruption::GappedChunkIndex => {
                    conn.execute(
                        "UPDATE memories SET chunk_index = ?2 WHERE id = ?1",
                        libsql::params![last_id.as_str(), expected_inventory.len() as i64],
                    )
                    .await
                    .unwrap();
                }
                PreparedGenerationCorruption::NonzeroStartChunkIndex => {
                    conn.execute(
                        "UPDATE memories SET chunk_index = chunk_index + 1
                         WHERE source = 'memory' AND source_id = ?1",
                        [first.doc_source_id.as_str()],
                    )
                    .await
                    .unwrap();
                }
            }
            conn.execute(
                "UPDATE document_enrichment_queue
                 SET next_retry_at = ?3
                 WHERE source_id = ?1 AND file_path = ?2",
                libsql::params![
                    "folder-notes",
                    file_path.as_str(),
                    chrono::Utc::now().timestamp() - 1
                ],
            )
            .await
            .unwrap();
        }

        if matches!(
            corruption,
            PreparedGenerationCorruption::BlobContentHash
                | PreparedGenerationCorruption::BlobContent
        ) {
            let error = db
                .citation_sources(
                    std::slice::from_ref(&first.doc_source_id),
                    &crate::read_scope::ReadScope::Global,
                )
                .await
                .err()
                .expect("invalid stored bytes cannot produce a trusted source snapshot");
            assert!(
                matches!(error, WenlanError::Validation(ref message)
                    if message.starts_with("source_read_refused: malformed stored source")),
                "{corruption:?}: malformed values are refused without hiding database failures"
            );
        }

        let retry_entry = db
            .claim_next_pending()
            .await
            .unwrap()
            .expect("same-hash retry claim");
        let retry = run_document_enrichment(
            &db,
            &retry_entry,
            None,
            Some(&llm),
            &PromptRegistry::default(),
        )
        .await;
        assert!(
            retry.paused,
            "{corruption:?}: replacement reaches the expected provider failure"
        );
        let queue = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            queue.error_detail.as_deref(),
            Some("analysis LLM failed"),
            "{corruption:?}: corrupt preparation falls back to replacement before inference"
        );

        let expected_version = corruption.expected_replacement_version();
        for row in &mut expected_inventory {
            row.version = expected_version;
        }
        let repaired_inventory = memory_inventory(&db, &first.doc_source_id).await;
        assert_eq!(
            repaired_inventory, expected_inventory,
            "{corruption:?}: atomic replacement restores the parsed inventory"
        );
        assert!(
            db.prepared_document_generation(&first.doc_source_id, &content_hash)
                .await
                .unwrap()
                .is_some(),
            "{corruption:?}: repaired rows form one exact generation"
        );
    }

    // ── pure-helper unit tests ───────────────────────────────────────────────

    #[test]
    fn parse_entities_plain_array() {
        assert_eq!(
            parse_entities(r#"["rust","tdd","rust"]"#),
            vec!["rust".to_string(), "tdd".to_string()],
            "plain string array → deduped names"
        );
    }

    #[test]
    fn parse_entities_kg_shape() {
        let out = parse_entities(
            r#"prose [{"i":0,"entities":[{"name":"Alice Chen","type":"person"},{"name":"rust","type":"technology"}]}] trailing"#,
        );
        assert_eq!(out, vec!["Alice Chen".to_string(), "rust".to_string()]);
    }

    #[test]
    fn parse_entities_object_shape() {
        let out = parse_entities(r#"{"entities":[{"name":"origin"}]}"#);
        assert_eq!(out, vec!["origin".to_string()]);
    }

    #[test]
    fn parse_entities_garbage_degrades_to_empty() {
        assert!(parse_entities("no json here").is_empty());
        assert!(parse_entities("").is_empty());
    }

    #[test]
    fn fold_digest_caps_at_15k_utf8_safe() {
        let mut d = String::new();
        // Multibyte char to prove the cap never byte-slices mid-char.
        let big = "é".repeat(20_000);
        fold_digest(&mut d, &big);
        assert_eq!(d.chars().count(), DIGEST_CHAR_CAP);
        // Round-trips as valid UTF-8 (would panic on a bad boundary).
        assert!(d.chars().all(|c| c == 'é'));
    }

    // ── failing-provider double: always errors ───────────────────────────────

    struct FailingProvider;
    #[async_trait::async_trait]
    impl LlmProvider for FailingProvider {
        async fn generate(&self, _req: LlmRequest) -> Result<String, LlmError> {
            Err(LlmError::InferenceFailed("boom".into()))
        }
        fn is_available(&self) -> bool {
            true
        }
        fn name(&self) -> &str {
            "failing"
        }
        fn backend(&self) -> LlmBackend {
            LlmBackend::OnDevice
        }
    }

    // ── hang-after double: serves N responses, then hangs forever (crash sim) ─

    struct HangAfterProvider {
        responses: Vec<String>,
        hang_after: usize,
        calls: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl LlmProvider for HangAfterProvider {
        async fn generate(&self, _req: LlmRequest) -> Result<String, LlmError> {
            let i = self.calls.fetch_add(1, Ordering::SeqCst);
            if i >= self.hang_after {
                // Never resolves — the caller's future is dropped by a timeout,
                // simulating a process kill after `hang_after` chunks.
                std::future::pending::<()>().await;
            }
            Ok(self.responses[i.min(self.responses.len() - 1)].clone())
        }
        fn is_available(&self) -> bool {
            true
        }
        fn name(&self) -> &str {
            "hang-after"
        }
        fn backend(&self) -> LlmBackend {
            LlmBackend::OnDevice
        }
    }

    // ── integration: full happy-path enrichment ──────────────────────────────

    #[tokio::test]
    async fn enriches_multichunk_doc_end_to_end() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");
        assert_eq!(entry.last_completed_chunk, -1, "fresh claim");

        let responses = analysis_responses();
        let llm = mock(&responses);
        let prompts = PromptRegistry::default();

        let outcome = run_document_enrichment(&db, &entry, None, Some(&llm), &prompts).await;

        assert!(outcome.completed, "map-fold ran to completion");
        assert!(!outcome.paused);

        // All chunks embedded + stored.
        let chunks = db
            .get_memories_by_source_id("memory", &outcome.doc_source_id)
            .await
            .unwrap();
        let n = chunks.len();
        assert!(n >= 3, "doc should chunk into >= 3 chunks, got {n}");
        assert_eq!(outcome.chunk_ids.len(), n);

        // Searchable: the unique document token retrieves this document's chunks.
        let results = db
            .search_memory(
                "Wenlanborg",
                30,
                None,
                &ReadScope::Global,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert!(
            results.iter().any(|r| r.source_id == outcome.doc_source_id),
            "document chunks must be searchable after upsert"
        );

        // Exactly ONE creation_kind='source' page, citing its chunks (chunk-granular).
        let page = db.get_page(&outcome.page_id).await.unwrap().expect("page");
        assert_eq!(page.creation_kind, "source");
        assert_eq!(
            page.source_memory_ids.len(),
            n,
            "page cites every chunk (chunk-granular provenance)"
        );
        assert_eq!(count_source_pages(&db).await, 1, "exactly one SOURCE page");

        // Digest folded: the page body carries multiple chunk analyses.
        assert!(page.content.contains("SECTION_ANALYSIS_000"));
        assert!(page
            .content
            .contains(&format!("SECTION_ANALYSIS_{:03}", n - 1)));

        // Queue marked done.
        let q = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(q.status, "done");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn first_canonical_enrichment_retires_physical_path_alias() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let alias = dir.path().join("legacy-doc-alias.txt");
        std::os::unix::fs::symlink(&path, &alias).unwrap();
        let file_path = path.to_string_lossy().to_string();
        let legacy_path = alias.to_string_lossy().to_string();
        let content_hash = file_hash(&path);

        db.upsert_documents(vec![crate::sources::RawDocument {
            source: "local_files".into(),
            source_id: legacy_path.clone(),
            title: "legacy-doc-alias.txt".into(),
            content: std::fs::read_to_string(&path).unwrap(),
            url: Some(format!("file://{legacy_path}")),
            last_modified: 1,
            ..Default::default()
        }])
        .await
        .unwrap();
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");

        let outcome = run_document_enrichment(
            &db,
            &entry,
            None,
            Some(&mock(&analysis_responses())),
            &PromptRegistry::default(),
        )
        .await;
        assert!(outcome.completed, "canonical enrichment succeeds");

        let specific = db
            .search_memory(
                "Wenlanborg",
                50,
                None,
                &ReadScope::Global,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert!(specific
            .iter()
            .any(|row| row.source_id == outcome.doc_source_id));
        assert!(specific.iter().all(|row| row.source_id != legacy_path));

        let general = db
            .search("Wenlanborg", 50, None, &ReadScope::Global)
            .await
            .unwrap();
        assert!(general
            .iter()
            .any(|row| row.source_id == outcome.doc_source_id));
        assert!(general.iter().all(|row| row.source_id != legacy_path));

        let conn = db.test_primary_session().await;
        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM memories WHERE source = 'local_files' AND source_id = ?1",
                [legacy_path.as_str()],
            )
            .await
            .unwrap();
        let retained: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert!(retained > 0, "retirement retains the legacy source rows");
    }

    #[tokio::test]
    async fn ambient_slice_yields_after_exactly_one_llm_request() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");

        let responses = analysis_responses();
        let provider = Arc::new(SequencedMockProvider::new(
            responses.iter().map(String::as_str).collect(),
        ));
        let llm: Arc<dyn LlmProvider> = provider.clone();
        let prompts = PromptRegistry::default();

        let outcome = run_document_enrichment_slice(&db, &entry, None, Some(&llm), &prompts).await;

        assert_eq!(provider.call_count(), 1, "one slice is one LLM request");
        assert!(!outcome.completed, "more chunks remain for later slices");
        assert!(!outcome.paused, "budget yield is not a provider failure");

        let queued = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .expect("queue row");
        assert_eq!(queued.status, "pending", "the next poll can reclaim it");
        assert_eq!(queued.last_completed_chunk, 0, "the first chunk is durable");
        assert_eq!(queued.attempt_count, 0, "yield does not burn a retry");
    }

    #[tokio::test]
    async fn changed_file_requeues_new_hash_before_any_inference() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let queued_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&queued_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");
        std::fs::write(
            &path,
            "The file changed after discovery and must be requeued before inference. ".repeat(80),
        )
        .unwrap();
        let new_hash = file_hash(&path);
        assert_ne!(new_hash, queued_hash);
        let provider = Arc::new(SequencedMockProvider::new(vec!["must not be called"]));
        let llm: Arc<dyn LlmProvider> = provider.clone();

        let outcome = run_document_enrichment_slice(
            &db,
            &entry,
            None,
            Some(&llm),
            &PromptRegistry::default(),
        )
        .await;

        assert_eq!(provider.call_count(), 0);
        assert!(!outcome.completed);
        assert!(!outcome.paused);
        let queued = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(queued.status, "pending");
        assert_eq!(queued.content_hash.as_deref(), Some(new_hash.as_str()));
        assert_eq!(queued.last_completed_chunk, -1);
    }

    #[tokio::test]
    async fn changed_file_after_failed_preparation_requeues_before_any_retry_inference() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let queued_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&queued_hash))
            .await
            .unwrap();
        let first_entry = db.claim_next_pending().await.unwrap().expect("first claim");
        let failing_llm: Arc<dyn LlmProvider> = Arc::new(FailingProvider);

        let first = run_document_enrichment(
            &db,
            &first_entry,
            None,
            Some(&failing_llm),
            &PromptRegistry::default(),
        )
        .await;
        assert!(first.paused, "first attempt prepares chunks, then pauses");

        std::fs::write(
            &path,
            "The file changed after failed preparation and must be requeued before inference. "
                .repeat(80),
        )
        .unwrap();
        let new_hash = file_hash(&path);
        assert_ne!(new_hash, queued_hash);
        {
            let conn = db.test_primary_session().await;
            conn.execute(
                "UPDATE document_enrichment_queue
                 SET next_retry_at = ?3
                 WHERE source_id = ?1 AND file_path = ?2",
                libsql::params![
                    "folder-notes",
                    file_path.as_str(),
                    chrono::Utc::now().timestamp() - 1
                ],
            )
            .await
            .unwrap();
        }
        let retry_entry = db.claim_next_pending().await.unwrap().expect("retry claim");
        assert_eq!(
            retry_entry.content_hash.as_deref(),
            Some(queued_hash.as_str())
        );
        let provider = Arc::new(SequencedMockProvider::new(vec!["must not be called"]));
        let retry_llm: Arc<dyn LlmProvider> = provider.clone();

        let retry = run_document_enrichment_slice(
            &db,
            &retry_entry,
            None,
            Some(&retry_llm),
            &PromptRegistry::default(),
        )
        .await;

        assert_eq!(provider.call_count(), 0);
        assert!(!retry.completed);
        assert!(!retry.paused);
        let queued = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(queued.status, "pending");
        assert_eq!(queued.content_hash.as_deref(), Some(new_hash.as_str()));
        assert_eq!(queued.last_completed_chunk, -1);
    }

    #[tokio::test]
    async fn forgotten_file_keeps_its_new_text_without_inference_or_a_new_page() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let source_id = format!("folder-notes::{file_path}");
        let hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&hash))
            .await
            .unwrap();
        let first = db.claim_next_pending().await.unwrap().unwrap();
        run_document_enrichment(&db, &first, None, None, &PromptRegistry::default()).await;
        db.forget_memory(&source_id, "person", "test")
            .await
            .unwrap();
        let changed = "A new description of the little harbour and its ferries. ".repeat(80);
        std::fs::write(&path, &changed).unwrap();
        let hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().unwrap();
        let provider = Arc::new(SequencedMockProvider::new(vec!["must not be called"]));
        let llm: Arc<dyn LlmProvider> = provider.clone();
        let outcome =
            run_document_enrichment(&db, &entry, None, Some(&llm), &PromptRegistry::default())
                .await;
        assert_eq!(provider.call_count(), 0);
        assert!(outcome.page_id.is_empty());
        assert_eq!(
            db.get_queue_entry("folder-notes", &file_path)
                .await
                .unwrap()
                .unwrap()
                .status,
            "done"
        );
        db.restore_forgotten_memory(&source_id, "person")
            .await
            .unwrap();
        let rows = db
            .get_memories_by_source_id("memory", &source_id)
            .await
            .unwrap();
        assert!(rows.iter().any(|row| row
            .content
            .contains("new description of the little harbour")));
        assert!(!db.import_source_is_forgotten(&source_id).await.unwrap());
    }

    #[tokio::test]
    async fn restoring_edited_forgotten_file_schedules_page_refresh() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let source_id = format!("folder-notes::{file_path}");
        db.enqueue_document("folder-notes", &file_path, Some(&file_hash(&path)))
            .await
            .unwrap();
        let first = db.claim_next_pending().await.unwrap().unwrap();
        let outcome =
            run_document_enrichment(&db, &first, None, None, &PromptRegistry::default()).await;
        assert!(db.get_page(&outcome.page_id).await.unwrap().is_some());
        assert_eq!(
            db.forget_memory(&source_id, "person", "test")
                .await
                .unwrap(),
            crate::db::ForgetOutcome::Forgotten
        );
        std::fs::write(
            &path,
            "The new harbour description mentions green ferries. ".repeat(80),
        )
        .unwrap();
        db.enqueue_document("folder-notes", &file_path, Some(&file_hash(&path)))
            .await
            .unwrap();
        let changed = db.claim_next_pending().await.unwrap().unwrap();
        let skipped =
            run_document_enrichment(&db, &changed, None, None, &PromptRegistry::default()).await;
        assert!(skipped.page_id.is_empty());
        assert!(db.import_source_is_forgotten(&source_id).await.unwrap());
        assert!(db
            .restore_forgotten_memory(&source_id, "person")
            .await
            .unwrap());
        let queue = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(queue.status, "pending");
        assert_eq!(queue.last_completed_chunk, -1);
        let retry = db.claim_next_pending().await.unwrap().unwrap();
        run_document_enrichment(&db, &retry, None, None, &PromptRegistry::default()).await;
        let page = db.get_page(&outcome.page_id).await.unwrap().unwrap();
        assert!(page.content.contains("green ferries"));
    }

    #[tokio::test]
    async fn forgotten_file_rejects_a_page_ready_to_write() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let source_id = format!("folder-notes::{file_path}");
        let page_id = source_page_id("folder-notes", &file_path);
        db.enqueue_document("folder-notes", &file_path, Some(&file_hash(&path)))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().unwrap();
        db.upsert_whole_file(crate::sources::RawDocument {
            source: "memory".into(),
            source_id: source_id.clone(),
            title: "Document".into(),
            content: std::fs::read_to_string(&path).unwrap(),
            ..Default::default()
        })
        .await
        .unwrap();
        let chunks = db
            .get_memories_by_source_id("memory", &source_id)
            .await
            .unwrap();
        assert!(!chunks.is_empty());
        assert!(db.get_page(&page_id).await.unwrap().is_none());
        let chunk_ids: Vec<_> = chunks.iter().map(|chunk| chunk.id.clone()).collect();
        assert_eq!(
            db.forget_memory(&source_id, "person", "test")
                .await
                .unwrap(),
            crate::db::ForgetOutcome::Forgotten
        );
        assert!(db.import_source_is_forgotten(&source_id).await.unwrap());
        let _ = write_document_source_page(
            &db,
            &entry,
            &page_id,
            "Document",
            Some("Summary"),
            "Page content",
            &chunk_ids,
            None,
        )
        .await;
        assert!(
            db.get_page(&page_id).await.unwrap().is_none(),
            "a page must not be created after its source was forgotten"
        );
        assert!(db
            .restore_forgotten_memory(&source_id, "person")
            .await
            .unwrap());
        // Undo queues the file again, so its page comes from the new job.
        let entry = db.claim_next_pending().await.unwrap().unwrap();
        write_document_source_page(
            &db,
            &entry,
            &page_id,
            "Document",
            None,
            "Original page",
            &chunk_ids,
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            db.forget_memory(&source_id, "person", "test")
                .await
                .unwrap(),
            crate::db::ForgetOutcome::Forgotten
        );
        let before = db.get_page(&page_id).await.unwrap().unwrap();
        let _ = write_document_source_page(
            &db,
            &entry,
            &page_id,
            "Document",
            None,
            "Replacement",
            &chunk_ids,
            None,
        )
        .await;
        let after = db.get_page(&page_id).await.unwrap().unwrap();
        assert_eq!(
            after.content, before.content,
            "a forgotten file must not replace the page"
        );
        assert_eq!(after.version, before.version);
    }

    #[tokio::test]
    async fn changed_hash_replacement_preserves_assigned_space_and_invalidates_projection() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let source_id = format!("folder-notes::{file_path}");
        let initial_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&initial_hash))
            .await
            .unwrap();
        let initial_entry = db.claim_next_pending().await.unwrap().expect("claim v1");
        run_document_enrichment(&db, &initial_entry, None, None, &PromptRegistry::default()).await;

        db.update_memory_space(&source_id, "m4-live").await.unwrap();
        let from = db
            .create_entity("M4 source", "concept", Some("m4-live"))
            .await
            .unwrap();
        let to = db
            .create_entity("M4 target", "concept", Some("m4-live"))
            .await
            .unwrap();
        db.create_relation(
            &from,
            &to,
            "related_to",
            Some("document_enrichment"),
            Some(0.9),
            None,
            Some(&source_id),
        )
        .await
        .unwrap();
        let edge_id = crate::provenance::compute_edge_id(
            "relates",
            "entity",
            &from,
            "entity",
            &to,
            "related_to",
        );
        assert_eq!(
            db.edge_snapshot_for_test(&edge_id).await.unwrap()["valid_until"],
            serde_json::Value::Null,
            "fixture must begin with an active source-owned edge"
        );

        std::fs::write(
            &path,
            "The third semantic generation replaces the folder document body. ".repeat(80),
        )
        .unwrap();
        let replacement_hash = file_hash(&path);
        assert_ne!(replacement_hash, initial_hash);
        db.enqueue_document("folder-notes", &file_path, Some(&replacement_hash))
            .await
            .unwrap();
        let replacement_entry = db.claim_next_pending().await.unwrap().expect("claim v3");
        run_document_enrichment(
            &db,
            &replacement_entry,
            None,
            None,
            &PromptRegistry::default(),
        )
        .await;

        let stored = db
            .get_memories_by_source_id("memory", &source_id)
            .await
            .unwrap();
        assert!(!stored.is_empty());
        let (stored_spaces, stored_versions) = {
            let conn = db.test_primary_session().await;
            let mut rows = conn
                .query(
                    "SELECT space, version FROM memories
                     WHERE source = 'memory' AND source_id = ?1
                     ORDER BY chunk_index",
                    libsql::params![source_id.as_str()],
                )
                .await
                .unwrap();
            let mut spaces = Vec::new();
            let mut versions = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                spaces.push(row.get::<String>(0).unwrap());
                versions.push(row.get::<i64>(1).unwrap());
            }
            (spaces, versions)
        };
        assert!(
            stored_spaces.iter().all(|space| space == "m4-live"),
            "replacement without an explicit space must preserve the assigned space"
        );
        assert!(
            stored_versions.iter().all(|version| *version == 3),
            "v1 ingest + v2 assignment + replacement must produce v3"
        );
        assert!(
            db.list_relations_between(&from, &to)
                .await
                .unwrap()
                .is_empty(),
            "semantic replacement must delete the old source-owned relation"
        );
        assert!(
            db.edge_snapshot_for_test(&edge_id).await.unwrap()["valid_until"].is_number(),
            "semantic replacement must soft-invalidate the old source-owned edge"
        );
    }

    // ── integration: kill after 2 chunks (drop), then resume from checkpoint ──

    #[tokio::test]
    async fn resumes_from_checkpoint_without_reanalyzing() {
        let (db, dir) = test_db().await;
        let path = write_markdown_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");

        let run1_responses = analysis_responses();
        let provider = Arc::new(HangAfterProvider {
            responses: run1_responses.clone(),
            hang_after: 2, // serve chunks 0 and 1, hang on chunk 2 (index 2)
            calls: AtomicUsize::new(0),
        });
        let hang: Arc<dyn LlmProvider> = provider.clone();
        let prompts = PromptRegistry::default();

        // Drive the future until chunk 2's LLM call has STARTED (calls == 3 — the
        // loop awaits checkpoint_chunk(1) before generate(chunk 2), so this
        // guarantees chunks 0+1 are checkpointed), then DROP it (simulated kill).
        // Condition-based, not wall-clock: a fixed delay flakes under
        // parallel-test CPU contention.
        {
            let enrich = run_document_enrichment(&db, &entry, None, Some(&hang), &prompts);
            tokio::pin!(enrich);
            let reached_hang = tokio::time::timeout(std::time::Duration::from_secs(60), async {
                tokio::select! {
                    _ = &mut enrich => false,
                    _ = async {
                        while provider.calls.load(Ordering::SeqCst) < 3 {
                            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                        }
                    } => true,
                }
            })
            .await
            .expect("enrichment should reach chunk 2 within 60s");
            assert!(reached_hang, "run should hang on chunk 2 and be dropped");
        }

        // Checkpoint committed chunks 0 and 1 (resume point = 1); row still in_progress.
        let mid = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(mid.last_completed_chunk, 1, "checkpointed after chunk 1");
        assert_eq!(mid.status, "in_progress");

        // Chunks 0 and 1 carry their analyses (persisted); chunk 2 does not.
        let doc_source_id = format!("folder-notes::{file_path}");
        let mid_chunks = db
            .get_memories_by_source_id("memory", &doc_source_id)
            .await
            .unwrap();
        assert_eq!(
            mid_chunks[0].summary.as_deref(),
            Some("SECTION_ANALYSIS_000")
        );
        assert_eq!(
            mid_chunks[1].summary.as_deref(),
            Some("SECTION_ANALYSIS_001")
        );
        assert_eq!(mid_chunks[2].summary, None, "chunk 2 not yet analyzed");
        let stored_title = mid_chunks[0].title.clone();
        let file_stem_title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap()
            .to_string();
        assert_ne!(
            stored_title, file_stem_title,
            "fixture must split, so its chunks carry a section label"
        );
        let n = mid_chunks.len();

        // Re-run with a FRESH provider — it must be asked to analyze only chunks
        // 2..n plus the single entity call: (n-2)+1 = n-1 total calls.
        let resume_provider =
            SequencedMockProvider::new(run1_responses.iter().map(String::as_str).collect());
        // We need call_count afterwards, so hold a concrete handle.
        let resume_arc = Arc::new(resume_provider);
        let resume_dyn: Arc<dyn LlmProvider> = resume_arc.clone();
        let entry2 = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();

        let outcome =
            run_document_enrichment(&db, &entry2, None, Some(&resume_dyn), &prompts).await;
        assert!(outcome.completed);

        assert_eq!(
            resume_arc.call_count(),
            n - 1,
            "resume analyzes only chunks 2..n (+1 entity call); chunks 0-1 NOT re-analyzed"
        );

        // Chunks 0-1 still carry their ORIGINAL run-1 analyses (never overwritten).
        let final_chunks = db
            .get_memories_by_source_id("memory", &doc_source_id)
            .await
            .unwrap();
        assert_eq!(
            final_chunks[0].summary.as_deref(),
            Some("SECTION_ANALYSIS_000")
        );
        assert_eq!(
            final_chunks[1].summary.as_deref(),
            Some("SECTION_ANALYSIS_001")
        );

        // One SOURCE page, done.
        assert_eq!(count_source_pages(&db).await, 1);
        let page = db.get_page(&outcome.page_id).await.unwrap().expect("page");
        assert_eq!(
            page.title, file_stem_title,
            "the page is named after the file, without the chunk's section label"
        );
        let q = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(q.status, "done");
    }

    // ── integration: LLM failure → deterministic stub page + pause ────────────

    #[tokio::test]
    async fn llm_failure_writes_stub_page_and_pauses() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");

        let llm: Arc<dyn LlmProvider> = Arc::new(FailingProvider);
        let prompts = PromptRegistry::default();

        let outcome = run_document_enrichment(&db, &entry, None, Some(&llm), &prompts).await;

        // Chunks still embedded (upsert ran before the LLM).
        let chunks = db
            .get_memories_by_source_id("memory", &outcome.doc_source_id)
            .await
            .unwrap();
        assert!(chunks.len() >= 3);

        // A deterministic stub SOURCE page exists and cites the chunks.
        assert!(outcome.paused, "LLM failure signals pause");
        assert!(!outcome.completed);
        assert_eq!(count_source_pages(&db).await, 1, "stub SOURCE page exists");
        let page = db
            .get_page(&outcome.page_id)
            .await
            .unwrap()
            .expect("stub page");
        assert_eq!(page.creation_kind, "source");
        assert!(page.content.starts_with("Wenlanborg is the code name"));
        assert_eq!(page.source_memory_ids.len(), chunks.len());

        // Pause is signaled on the queue, with a retry scheduled and attempt bumped.
        let q = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(q.status, "paused");
        assert_eq!(q.attempt_count, 1);
        assert!(q.next_retry_at.is_some());
    }

    #[tokio::test]
    async fn same_hash_retry_does_not_reupsert_prepared_generation_after_first_llm_failure() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let first_entry = db.claim_next_pending().await.unwrap().expect("first claim");
        let llm: Arc<dyn LlmProvider> = Arc::new(FailingProvider);

        let first = run_document_enrichment(
            &db,
            &first_entry,
            None,
            Some(&llm),
            &PromptRegistry::default(),
        )
        .await;
        assert!(first.paused, "first attempt prepares chunks, then pauses");
        let inventory_v1 = memory_inventory(&db, &first.doc_source_id).await;
        assert!(!inventory_v1.is_empty(), "prepared generation is durable");
        assert!(
            inventory_v1.iter().all(|row| row.version == 1),
            "fresh prepared generation starts at v1"
        );
        let first_queue = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first_queue.attempt_count, 1);

        {
            let conn = db.test_primary_session().await;
            conn.execute(
                "UPDATE document_enrichment_queue
                 SET next_retry_at = ?3
                 WHERE source_id = ?1 AND file_path = ?2",
                libsql::params![
                    "folder-notes",
                    file_path.as_str(),
                    chrono::Utc::now().timestamp() - 1
                ],
            )
            .await
            .unwrap();
        }
        let retry_entry = db
            .claim_next_pending()
            .await
            .unwrap()
            .expect("same-hash retry claim");
        assert_eq!(
            retry_entry.content_hash.as_deref(),
            Some(content_hash.as_str())
        );
        let second = run_document_enrichment(
            &db,
            &retry_entry,
            None,
            Some(&llm),
            &PromptRegistry::default(),
        )
        .await;
        assert!(second.paused, "second provider failure pauses again");

        let inventory_after_retry = memory_inventory(&db, &second.doc_source_id).await;
        assert_eq!(
            inventory_after_retry, inventory_v1,
            "same-hash retry must not semantically replace the prepared generation"
        );
        assert!(
            inventory_after_retry.iter().all(|row| row.version == 1),
            "same-hash retry keeps the source-wide generation at v1"
        );
        let retry_queue = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retry_queue.attempt_count, 2);
    }

    #[tokio::test]
    async fn same_hash_retry_replaces_prepared_generation_with_malformed_hash_storage_type() {
        assert_corrupt_prepared_generation_is_replaced(
            PreparedGenerationCorruption::BlobContentHash,
        )
        .await;
    }

    #[tokio::test]
    async fn same_hash_retry_replaces_prepared_generation_with_malformed_required_text() {
        assert_corrupt_prepared_generation_is_replaced(PreparedGenerationCorruption::BlobContent)
            .await;
    }

    #[tokio::test]
    async fn same_hash_retry_replaces_prepared_generation_with_malformed_optional_text() {
        assert_corrupt_prepared_generation_is_replaced(PreparedGenerationCorruption::BlobSummary)
            .await;
    }

    // One test per corruption so nextest runs them in parallel; together they
    // cover every invalid version or chunk shape a same-hash retry must replace.
    #[tokio::test]
    async fn same_hash_retry_replaces_prepared_generation_with_null_version() {
        assert_corrupt_prepared_generation_is_replaced(PreparedGenerationCorruption::NullVersion)
            .await;
    }

    #[tokio::test]
    async fn same_hash_retry_replaces_prepared_generation_with_mixed_version() {
        assert_corrupt_prepared_generation_is_replaced(PreparedGenerationCorruption::MixedVersion)
            .await;
    }

    #[tokio::test]
    async fn same_hash_retry_replaces_prepared_generation_with_duplicate_chunk_index() {
        assert_corrupt_prepared_generation_is_replaced(
            PreparedGenerationCorruption::DuplicateChunkIndex,
        )
        .await;
    }

    #[tokio::test]
    async fn same_hash_retry_replaces_prepared_generation_with_gapped_chunk_index() {
        assert_corrupt_prepared_generation_is_replaced(
            PreparedGenerationCorruption::GappedChunkIndex,
        )
        .await;
    }

    #[tokio::test]
    async fn same_hash_retry_replaces_prepared_generation_with_nonzero_start_chunk_index() {
        assert_corrupt_prepared_generation_is_replaced(
            PreparedGenerationCorruption::NonzeroStartChunkIndex,
        )
        .await;
    }

    #[tokio::test]
    async fn same_hash_retry_replaces_prepared_generation_with_zero_version() {
        assert_corrupt_prepared_generation_is_replaced(PreparedGenerationCorruption::ZeroVersion)
            .await;
    }

    #[tokio::test]
    async fn document_source_page_creation_routes_through_pagewrite() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");
        let prompts = PromptRegistry::default();

        let outcome = run_document_enrichment(&db, &entry, None, None, &prompts).await;

        assert!(!outcome.paused);
        assert!(!outcome.page_id.is_empty());
        let page = db
            .get_page(&outcome.page_id)
            .await
            .unwrap()
            .expect("source page");
        assert_eq!(page.creation_kind, "source");
        assert_eq!(page.review_status, "unconfirmed");
        let activity = db.list_agent_activity(20, None, None).await.unwrap();
        assert!(
            activity.iter().any(|entry| {
                entry.action == "page_create"
                    && entry.memory_ids.as_deref() == Some(&std::iter::once(outcome.page_id.clone()).chain(outcome.chunk_ids.iter().cloned()).collect::<Vec<_>>().join(","))
            }),
            "document source-page creation must route through PageWrite and log page_create with chunk provenance, got {activity:?}"
        );
        let evidence = db.get_page_evidence(&outcome.page_id).await.unwrap();
        assert_eq!(evidence.len(), outcome.chunk_ids.len());
        assert!(
            evidence
                .iter()
                .all(|row| row.source_kind == "external_file"),
            "document source-page evidence must preserve folder chunk provenance, got {evidence:?}"
        );
        let queued = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .expect("document queue row");
        assert_eq!(queued.status, "waiting_for_provider");
        assert!(
            db.get_sync_state("folder-notes", &file_path)
                .await
                .unwrap()
                .is_some(),
            "searchable preparation must publish the sync receipt before waiting for model consent"
        );
        assert!(
            db.claim_next_pending_for_provider(false)
                .await
                .unwrap()
                .is_none(),
            "without model consent, prepared documents must stay parked instead of spinning"
        );
        let resumed = db
            .claim_next_pending_for_provider(true)
            .await
            .unwrap()
            .expect("configured model must resume the parked document");
        assert_eq!(resumed.source_id, "folder-notes");
        assert_eq!(resumed.file_path, file_path);
        assert_eq!(resumed.status, "in_progress");
    }

    #[tokio::test]
    async fn document_source_page_write_routes_through_the_hash_guard() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");
        let outcome =
            run_document_enrichment(&db, &entry, None, None, &PromptRegistry::default()).await;
        let before = db.get_page(&outcome.page_id).await.unwrap().unwrap();
        {
            let conn = db.test_primary_session().await;
            conn.execute(
                "UPDATE document_enrichment_queue
                 SET status='in_progress', content_hash='old-hash'
                 WHERE source_id=?1 AND file_path=?2",
                libsql::params!["folder-notes", file_path.as_str()],
            )
            .await
            .unwrap();
        }
        let stale_entry = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        {
            let conn = db.test_primary_session().await;
            conn.execute(
                "UPDATE document_enrichment_queue SET content_hash='new-hash'
                 WHERE source_id=?1 AND file_path=?2",
                libsql::params!["folder-notes", file_path.as_str()],
            )
            .await
            .unwrap();
        }

        write_document_source_page(
            &db,
            &stale_entry,
            &outcome.page_id,
            "Stale title",
            None,
            "Stale folded body",
            &outcome.chunk_ids,
            None,
        )
        .await
        .expect_err("the production PageWrite route must reject an old queue hash");

        let after = db.get_page(&outcome.page_id).await.unwrap().unwrap();
        assert_eq!(after.title, before.title);
        assert_eq!(after.content, before.content);
        assert_eq!(after.version, before.version);
    }

    /// G6 edges-parity repair: drives the real `write_document_source_page`
    /// path (the production route, not the `#[cfg(test)]` `write_source_page`
    /// shim) twice over the same folder-doc source page with a growing chunk
    /// set -- the 29->48 shape from the incident, reduced to a deterministic
    /// keep/drop/add triple. Both prior defects fired in this exact call
    /// path: `replace_source_page_inner`'s over-retire of carried-over
    /// evidence (fix b) and the page_sources/backfill kind-derivation
    /// disagreement with the live writer (fix a). Folder-agent sids (source_id
    /// containing "::") resolve via `resolve_page_evidence_source_kind` to
    /// `external_file` -> `dst_kind="external"`, the same rule
    /// `insert_resolved_page_evidence` uses.
    ///
    /// RED control (source mutation, run by hand 2026-08-05): reverting fix
    /// (a) alone (hard-coding `dst_kind="memory"` back into the
    /// `compute_edges_parity_report` page_sources contributor) fails the FIRST
    /// `drift_count == 0` assertion (left=2, right=0), because the sweep then
    /// expects a memory-kind edge no writer ever mints. Reverting fix (b)
    /// alone (restoring `replace_source_page_inner`'s retire loop to run
    /// AFTER `insert_resolved_page_evidence`, with the old memory-kind-only
    /// subtraction) fails the SECOND `drift_count == 0` assertion instead
    /// (left=1, right=0): the over-retire kills the carried-over `keep_sid`
    /// edge after `insert_resolved_page_evidence` re-asserts it, and the
    /// still-intact `page_sources`/`page_evidence` rows then disagree with
    /// the now-retired live edge. Both reverts confirmed to fail by hand,
    /// then the fix restored and this test re-confirmed green.
    #[tokio::test]
    async fn write_document_source_page_replace_keeps_carried_over_retires_dropped() {
        use crate::sources::RawDocument;

        let (db, _dir) = test_db().await;
        let file_path = "fake/g6-red-control-doc.md".to_string();
        db.enqueue_document("folder-notes", &file_path, Some("hash-v1"))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");

        let keep_sid = "doc_g6_red::chunk_keep";
        let drop_sid = "doc_g6_red::chunk_drop";
        let new_sid = "doc_g6_red::chunk_new";
        for sid in [keep_sid, drop_sid, new_sid] {
            let doc = RawDocument {
                source: "memory".to_string(),
                source_id: sid.to_string(),
                title: format!("chunk-{sid}"),
                summary: None,
                content: format!("Folder-doc content for {sid}."),
                url: None,
                last_modified: chrono::Utc::now().timestamp(),
                metadata: std::collections::HashMap::new(),
                memory_type: Some("fact".to_string()),
                space: Some("work".to_string()),
                source_agent: Some("folder".to_string()),
                confidence: Some(0.9),
                confirmed: Some(false),
                ..Default::default()
            };
            db.upsert_documents(vec![doc]).await.unwrap();
        }

        write_document_source_page(
            &db,
            &entry,
            "page_g6_red_control",
            "Source page v1",
            None,
            "content v1",
            &[keep_sid.to_string(), drop_sid.to_string()],
            None,
        )
        .await
        .unwrap();
        // G6 Stage 2 PR 2b: parity oracle retired, correctness carried by per-writer regression tests (item 7).

        write_document_source_page(
            &db,
            &entry,
            "page_g6_red_control",
            "Source page v2",
            None,
            "content v2, grown",
            &[keep_sid.to_string(), new_sid.to_string()],
            None,
        )
        .await
        .unwrap();
        // G6 Stage 2 PR 2b: parity oracle retired, correctness carried by per-writer regression tests (item 7).

        let conn = db.test_primary_session().await;
        let keep_edge_id = crate::provenance::compute_edge_id(
            "cites",
            "page",
            "page_g6_red_control",
            "external",
            keep_sid,
            keep_sid,
        );
        let drop_edge_id = crate::provenance::compute_edge_id(
            "cites",
            "page",
            "page_g6_red_control",
            "external",
            drop_sid,
            drop_sid,
        );
        let new_edge_id = crate::provenance::compute_edge_id(
            "cites",
            "page",
            "page_g6_red_control",
            "external",
            new_sid,
            new_sid,
        );
        for (edge_id, label, expect_active) in [
            (keep_edge_id.as_str(), "carried-over", true),
            (drop_edge_id.as_str(), "dropped", false),
            (new_edge_id.as_str(), "newly added", true),
        ] {
            let mut rows = conn
                .query(
                    "SELECT valid_until FROM edges WHERE edge_id = ?1",
                    libsql::params![edge_id],
                )
                .await
                .unwrap();
            let row = rows
                .next()
                .await
                .unwrap()
                .unwrap_or_else(|| panic!("{label} edge must exist"));
            let valid_until: Option<u64> = row.get(0).unwrap();
            assert_eq!(
                valid_until.is_none(),
                expect_active,
                "{label} locator's cites edge active-state mismatch"
            );
        }
    }

    #[tokio::test]
    async fn source_page_replacement_failure_preserves_last_valid_page_and_provenance() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");
        let outcome =
            run_document_enrichment(&db, &entry, None, None, &PromptRegistry::default()).await;
        let before = db.get_page(&outcome.page_id).await.unwrap().unwrap();
        let evidence_before = db.get_page_evidence(&outcome.page_id).await.unwrap();
        assert!(!evidence_before.is_empty());

        {
            let conn = db.test_primary_session().await;
            conn.execute_batch(&format!(
                "CREATE TRIGGER abort_source_page_replacement
                 BEFORE UPDATE OF content ON pages
                 WHEN OLD.id = '{}'
                 BEGIN SELECT RAISE(ABORT, 'blocked source page replacement'); END;",
                outcome.page_id.replace('\'', "''")
            ))
            .await
            .unwrap();
        }
        let err = write_source_page(
            &db,
            &outcome.page_id,
            &before.title,
            before.summary.as_deref(),
            "replacement body",
            &outcome.chunk_ids,
        )
        .await
        .expect_err("replacement insert fault must be returned");
        assert!(err.to_string().contains("blocked source page replacement"));
        let after_failure = db.get_page(&outcome.page_id).await.unwrap();
        let evidence_after_failure = db.get_page_evidence(&outcome.page_id).await.unwrap();

        {
            let conn = db.test_primary_session().await;
            conn.execute("DROP TRIGGER abort_source_page_replacement", ())
                .await
                .unwrap();
        }
        write_source_page(
            &db,
            &outcome.page_id,
            &before.title,
            before.summary.as_deref(),
            "replacement body",
            &outcome.chunk_ids,
        )
        .await
        .expect("connection and replacement path must remain reusable");

        assert!(
            after_failure.is_some(),
            "failed replacement must preserve the last valid source Page"
        );
        assert_eq!(after_failure.unwrap().content, before.content);
        assert_eq!(
            evidence_after_failure.len(),
            evidence_before.len(),
            "failed replacement must preserve Page provenance"
        );
    }

    #[tokio::test]
    async fn a_file_whose_page_could_not_be_written_shows_why() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");
        {
            let conn = db.test_primary_session().await;
            conn.execute_batch(
                "CREATE TRIGGER abort_source_page_write
                 BEFORE INSERT ON pages
                 BEGIN SELECT RAISE(ABORT, 'blocked source page write'); END;",
            )
            .await
            .unwrap();
        }

        let outcome =
            run_document_enrichment(&db, &entry, None, None, &PromptRegistry::default()).await;

        assert!(!outcome.completed);
        let q = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(q.status, "waiting_for_provider");
        assert_eq!(q.error_detail.as_deref(), Some("source page write failed"));
        assert!(
            db.get_sync_state("folder-notes", &file_path)
                .await
                .unwrap()
                .is_some(),
            "the file keeps its sync receipt"
        );

        db.claim_next_pending().await.unwrap().expect("reclaim");
        let q = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((q.status.as_str(), q.error_detail), ("in_progress", None));
        db.reset_in_progress_documents().await.unwrap();
        let q = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((q.status.as_str(), q.error_detail), ("pending", None));
    }

    #[tokio::test]
    async fn sync_receipt_failure_does_not_leave_same_hash_queue_terminal() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");
        {
            let conn = db.test_primary_session().await;
            conn.execute_batch(
                "CREATE TRIGGER abort_source_sync_receipt
                 BEFORE INSERT ON source_sync_state
                 BEGIN SELECT RAISE(ABORT, 'blocked source sync receipt'); END;",
            )
            .await
            .unwrap();
        }

        run_document_enrichment(&db, &entry, None, None, &PromptRegistry::default()).await;
        let queue_after_failure = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        let receipt_after_failure = db.get_sync_state("folder-notes", &file_path).await.unwrap();

        {
            let conn = db.test_primary_session().await;
            conn.execute("DROP TRIGGER abort_source_sync_receipt", ())
                .await
                .unwrap();
        }
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .expect("connection and queue must remain reusable");
        let queue_after_reenqueue = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();

        assert!(
            receipt_after_failure.is_some() || queue_after_failure.status != "done",
            "terminal queue state must imply a durable source-sync receipt"
        );
        assert_ne!(
            queue_after_reenqueue.status, "done",
            "same-hash re-enqueue must recover a missing sync receipt"
        );
    }

    // ── self-healing loop: LLM failure pauses with backoff, then re-claims ────

    #[tokio::test]
    async fn llm_failure_pauses_with_backoff_then_reclaims_after_retry_elapses() {
        let (db, dir) = test_db().await;
        let path = write_doc(dir.path());
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");

        let llm: Arc<dyn LlmProvider> = Arc::new(FailingProvider);
        let prompts = PromptRegistry::default();
        let outcome = run_document_enrichment(&db, &entry, None, Some(&llm), &prompts).await;
        assert!(outcome.paused, "LLM failure pauses (no in-loop retry burn)");

        // Paused: attempt bumped, a FUTURE retry scheduled → not yet claimable.
        let paused = db
            .get_queue_entry("folder-notes", &file_path)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(paused.status, "paused");
        assert_eq!(paused.attempt_count, 1);
        let retry_at = paused.next_retry_at.expect("backoff sets next_retry_at");
        assert!(
            retry_at > chrono::Utc::now().timestamp(),
            "backoff schedules the retry in the future"
        );
        assert!(
            db.claim_next_pending().await.unwrap().is_none(),
            "not claimable before backoff elapses"
        );

        // Advance time past next_retry_at (simulate elapsed backoff) → claimable
        // again, so the scheduler auto-resumes with no daemon restart.
        db.mark_paused(
            "folder-notes",
            &file_path,
            "analysis LLM failed",
            Some(chrono::Utc::now().timestamp() - 1),
        )
        .await
        .unwrap();
        let reclaimed = db
            .claim_next_pending()
            .await
            .unwrap()
            .expect("claimable after backoff elapses");
        assert_eq!(reclaimed.file_path, file_path);
        assert_eq!(
            reclaimed.attempt_count, 2,
            "attempts keep incrementing across retries"
        );
    }

    #[tokio::test]
    async fn exhausted_document_is_not_claimed_while_fresh_pending_claims() {
        let (db, _dir) = test_db().await;
        db.enqueue_document("folder", "/poison.md", Some("poison-hash"))
            .await
            .unwrap();
        for _ in 0..MemoryDB::DOC_ENRICHMENT_MAX_ATTEMPTS {
            db.mark_paused(
                "folder",
                "/poison.md",
                "poison document",
                Some(chrono::Utc::now().timestamp() - 1),
            )
            .await
            .unwrap();
        }
        db.enqueue_document("folder", "/fresh.md", Some("fresh-hash"))
            .await
            .unwrap();

        let claimed = db
            .claim_next_pending()
            .await
            .unwrap()
            .expect("fresh pending document remains claimable");
        assert_eq!(claimed.file_path, "/fresh.md");
        assert!(
            db.claim_next_pending().await.unwrap().is_none(),
            "the capped poison document is not claimable"
        );

        let poison = db
            .get_queue_entry("folder", "/poison.md")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            poison.attempt_count,
            MemoryDB::DOC_ENRICHMENT_MAX_ATTEMPTS,
            "poison row reaches the retry cap"
        );
        let status = db.document_enrichment_queue_status().await.unwrap();
        assert_eq!(status.exhausted, 1);
        // The exhausted poison row is one failed document: counted as
        // failed with its error, not as pending work and not as a pause of
        // the queue, whose fresh document is still being worked.
        assert_eq!(status.pending, 1, "only the fresh document is pending");
        assert!(status.paused_reason.is_none(), "{status:?}");
        assert!(status.exhausted_reason.is_some(), "{status:?}");
    }

    // ── queue observability: status summary reflects pending + paused ─────────

    #[tokio::test]
    async fn queue_status_summarizes_pending_and_paused() {
        let (db, _dir) = test_db().await;

        // Empty queue → nothing pending, no pause.
        let empty = db.document_enrichment_queue_status().await.unwrap();
        assert_eq!(empty.pending, 0);
        assert!(empty.paused_reason.is_none());
        assert!(empty.next_retry_at.is_none());
        assert_eq!(empty.exhausted, 0);

        // Two enqueued, one paused with a reason + retry time.
        db.enqueue_document("folder", "/a.md", Some("h"))
            .await
            .unwrap();
        db.enqueue_document("folder", "/b.md", Some("h"))
            .await
            .unwrap();
        db.mark_paused(
            "folder",
            "/a.md",
            "analysis LLM failed",
            Some(1_712_678_400),
        )
        .await
        .unwrap();

        let status = db.document_enrichment_queue_status().await.unwrap();
        assert_eq!(status.pending, 2, "pending counts all not-done rows");
        assert_eq!(status.paused_reason.as_deref(), Some("analysis LLM failed"));
        assert_eq!(status.next_retry_at, Some(1_712_678_400));
        assert_eq!(status.exhausted, 0);

        // Once done, rows drop out of the pending count and the pause clears.
        db.mark_done("folder", "/a.md").await.unwrap();
        db.mark_done("folder", "/b.md").await.unwrap();
        let drained = db.document_enrichment_queue_status().await.unwrap();
        assert_eq!(drained.pending, 0);
        assert!(drained.paused_reason.is_none());
        assert!(drained.next_retry_at.is_none());
        assert_eq!(drained.exhausted, 0);
    }

    #[tokio::test]
    async fn queue_status_counts_an_exhausted_document_as_failed_not_paused() {
        let (db, _dir) = test_db().await;
        db.enqueue_document("folder", "/poison.md", Some("poison-hash"))
            .await
            .unwrap();
        for _ in 0..MemoryDB::DOC_ENRICHMENT_MAX_ATTEMPTS {
            db.mark_paused(
                "folder",
                "/poison.md",
                "poison document",
                Some(chrono::Utc::now().timestamp() - 1),
            )
            .await
            .unwrap();
        }

        let status = db.document_enrichment_queue_status().await.unwrap();
        // One document that gave up is one failed item with its error. It
        // is not pending work (it will never be claimed again) and it does
        // not pause the queue (`crates/wenlan-server/src/routes.rs` reports
        // `Paused` only for a retryable pause).
        assert_eq!(status.exhausted, 1);
        assert_eq!(status.exhausted_reason.as_deref(), Some("poison document"));
        assert_eq!(status.pending, 0, "{status:?}");
        assert!(status.paused_reason.is_none(), "{status:?}");
        assert!(
            status.next_retry_at.is_none(),
            "an all-exhausted queue has no next retry to report"
        );
    }

    #[tokio::test]
    async fn queue_status_keeps_a_retryable_pause_apart_from_a_failed_document() {
        let (db, _dir) = test_db().await;
        db.enqueue_document("folder", "/poison.md", Some("poison-hash"))
            .await
            .unwrap();
        for _ in 0..MemoryDB::DOC_ENRICHMENT_MAX_ATTEMPTS {
            db.mark_paused(
                "folder",
                "/poison.md",
                "poison document",
                Some(chrono::Utc::now().timestamp() - 1),
            )
            .await
            .unwrap();
        }
        db.enqueue_document("folder", "/retrying.md", Some("retrying-hash"))
            .await
            .unwrap();
        db.mark_paused(
            "folder",
            "/retrying.md",
            "analysis LLM failed",
            Some(1_712_678_400),
        )
        .await
        .unwrap();

        let status = db.document_enrichment_queue_status().await.unwrap();
        assert_eq!(status.exhausted, 1);
        assert_eq!(status.exhausted_reason.as_deref(), Some("poison document"));
        assert_eq!(status.pending, 1, "only the retrying document is pending");
        assert_eq!(
            status.paused_reason.as_deref(),
            Some("analysis LLM failed"),
            "the pause is the retryable row's own"
        );
        assert_eq!(
            status.next_retry_at,
            Some(1_712_678_400),
            "next_retry_at still tracks the retryable row"
        );
    }

    // ── restart resume: in_progress rows are requeued (checkpoint preserved) ──

    #[tokio::test]
    async fn reset_in_progress_requeues_orphaned_docs_preserving_checkpoint() {
        let (db, _dir) = test_db().await;
        db.enqueue_document("folder", "/a.md", Some("h"))
            .await
            .unwrap();
        let claimed = db.claim_next_pending().await.unwrap().expect("claim");
        assert_eq!(claimed.status, "in_progress");
        db.checkpoint_chunk("folder", "/a.md", 4).await.unwrap();
        // Simulate a crash: the row is stuck in_progress and NOT claimable.
        assert!(db.claim_next_pending().await.unwrap().is_none());

        // A fresh daemon start requeues orphaned in_progress rows.
        let requeued = db.reset_in_progress_documents().await.unwrap();
        assert_eq!(requeued, 1, "one orphaned in_progress row requeued");
        let entry = db
            .get_queue_entry("folder", "/a.md")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(entry.status, "pending");
        assert_eq!(
            entry.last_completed_chunk, 4,
            "checkpoint preserved so the resume skips analyzed chunks"
        );

        // Claimable again, resuming from the checkpoint.
        let resumed = db
            .claim_next_pending()
            .await
            .unwrap()
            .expect("claimable after reset");
        assert_eq!(resumed.last_completed_chunk, 4);
    }

    // ── OKF bundle sources ───────────────────────────────────────────────

    /// Write a concept file with enough prose to survive the quality gate.
    fn write_concept(dir: &Path, rel: &str, title: &str, body_extra: &str) -> PathBuf {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut body = format!(
            "---\ntype: concept\ntitle: {title}\ndescription: What {title} means here.\n---\n\n# {title}\n\n"
        );
        for i in 0..40 {
            body.push_str(&format!(
                "Paragraph {i} of {title} describes one aspect of the idea in careful, concrete \
                 detail so the markdown chunker splits this concept into several sections \
                 rather than one chunk. It keeps going for a while.\n\n"
            ));
        }
        body.push_str(body_extra);
        std::fs::write(&path, body).unwrap();
        path
    }

    async fn enqueue_and_claim(db: &MemoryDB, path: &Path) -> DocEnrichmentQueueEntry {
        let file_path = path.to_string_lossy().to_string();
        let hash = file_hash(path);
        db.enqueue_document("okf-wiki", &file_path, Some(&hash))
            .await
            .unwrap();
        db.claim_next_pending().await.unwrap().expect("claim")
    }

    async fn chunk_spaces(db: &MemoryDB, doc_source_id: &str) -> Vec<Option<String>> {
        db.get_memories_by_source_ids(&[doc_source_id.to_string()])
            .await
            .unwrap()
            .into_iter()
            .map(|chunk| chunk.space)
            .collect()
    }

    #[tokio::test]
    async fn okf_concept_keeps_its_provenance_links_and_the_source_space() {
        let (db, dir) = test_db().await;
        db.create_space("Research", None, false).await.unwrap();
        let bundle = dir.path().join("wiki");
        let alpha = write_concept(
            &bundle,
            "concepts/alpha.md",
            "Alpha",
            "It builds on [Beta](beta.md).\n",
        );
        let profile = OkfSourceProfile {
            bundle_root: bundle.clone(),
            space: Some("Research".to_string()),
        };
        let entry = enqueue_and_claim(&db, &alpha).await;
        let prompts = PromptRegistry::default();

        let outcome =
            run_document_enrichment_with_profile(&db, &entry, None, None, &prompts, Some(&profile))
                .await;

        // Provenance: the concept row carries the bundle-relative id and the
        // frontmatter as parsed, and the page is the document's source page.
        let record = db
            .get_okf_concept(&outcome.page_id)
            .await
            .unwrap()
            .expect("concept row");
        assert_eq!(record.concept_id, "concepts/alpha");
        assert_eq!(record.source_id, "okf-wiki");
        assert_eq!(record.frontmatter["type"], "concept");
        assert_eq!(
            outcome.doc_source_id,
            document_source_id("okf-wiki", &alpha, None),
            "the key authority stays shared with folder sync"
        );

        // Space: page and chunks land in the source's Space.
        let page = db
            .get_page(&outcome.page_id)
            .await
            .unwrap()
            .expect("source page");
        assert_eq!(page.space.as_deref(), Some("Research"));
        assert_eq!(page.creation_kind, "source");
        assert_ne!(
            page.review_status, "confirmed",
            "bundle data never confirms a page by itself"
        );
        let spaces = chunk_spaces(&db, &outcome.doc_source_id).await;
        assert!(!spaces.is_empty());
        assert!(spaces
            .iter()
            .all(|space| space.as_deref() == Some("Research")));
        let chunks = db
            .get_memories_by_source_ids(std::slice::from_ref(&outcome.doc_source_id))
            .await
            .unwrap();
        assert!(chunks
            .iter()
            .all(|chunk| chunk.source_agent.as_deref() == Some("folder")));

        // Links: the missing target is stored unresolved, and a later refresh
        // that knows nothing of OKF keeps it.
        let links = db
            .get_page_outbound_links_scoped(&outcome.page_id, &ReadScope::Global)
            .await
            .unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].label, "concepts/beta");
        assert!(links[0].target_page_id.is_none());
        db.refresh_page_wikilinks(&outcome.page_id, &page.content)
            .await
            .unwrap();
        let after = db
            .get_page_outbound_links_scoped(&outcome.page_id, &ReadScope::Global)
            .await
            .unwrap();
        assert_eq!(after.len(), 1, "OKF links survive a non-worker refresh");
        assert_eq!(after[0].label, "concepts/beta");
    }

    #[tokio::test]
    async fn a_moved_okf_page_keeps_its_space_and_its_chunks_follow() {
        let (db, dir) = test_db().await;
        db.create_space("Research", None, false).await.unwrap();
        db.create_space("Archive", None, false).await.unwrap();
        let bundle = dir.path().join("wiki");
        let alpha = write_concept(&bundle, "alpha.md", "Alpha", "");
        let profile = OkfSourceProfile {
            bundle_root: bundle.clone(),
            space: Some("Research".to_string()),
        };
        let prompts = PromptRegistry::default();
        let entry = enqueue_and_claim(&db, &alpha).await;
        let first =
            run_document_enrichment_with_profile(&db, &entry, None, None, &prompts, Some(&profile))
                .await;

        db.set_page_workspace(&first.page_id, Some("Archive"))
            .await
            .unwrap();
        let mut edited = std::fs::read_to_string(&alpha).unwrap();
        edited.push_str("\nOne more sentence changes the file's bytes and its hash.\n");
        std::fs::write(&alpha, &edited).unwrap();
        let entry = enqueue_and_claim(&db, &alpha).await;
        let second =
            run_document_enrichment_with_profile(&db, &entry, None, None, &prompts, Some(&profile))
                .await;

        assert_eq!(second.page_id, first.page_id);
        let page = db
            .get_page(&second.page_id)
            .await
            .unwrap()
            .expect("source page");
        assert_eq!(
            page.space.as_deref(),
            Some("Archive"),
            "a user's move wins over the source's Space"
        );
        let spaces = chunk_spaces(&db, &second.doc_source_id).await;
        assert!(!spaces.is_empty());
        assert!(
            spaces
                .iter()
                .all(|space| space.as_deref() == Some("Archive")),
            "chunks follow the page: {spaces:?}"
        );
    }

    #[tokio::test]
    async fn a_deprecated_concept_is_never_ingested() {
        let (db, dir) = test_db().await;
        let bundle = dir.path().join("wiki");
        let path = write_concept(&bundle, "gone.md", "Gone", "");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("type: concept\n", "type: concept\nstatus: deprecated\n");
        std::fs::write(&path, text).unwrap();
        let profile = OkfSourceProfile {
            bundle_root: bundle.clone(),
            space: None,
        };
        let entry = enqueue_and_claim(&db, &path).await;
        let prompts = PromptRegistry::default();

        let outcome =
            run_document_enrichment_with_profile(&db, &entry, None, None, &prompts, Some(&profile))
                .await;

        assert_eq!(
            count_source_pages(&db).await,
            0,
            "no page for a deprecated concept"
        );
        assert!(db
            .get_memories_by_source_id("memory", &outcome.doc_source_id)
            .await
            .unwrap()
            .is_empty());
        let queued = db
            .get_queue_entry("okf-wiki", &path.to_string_lossy())
            .await
            .unwrap()
            .expect("queue row");
        assert_eq!(queued.status, "done", "it will not improve on retry");
    }

    /// Enrich one uniquely-named Markdown file through the real folder route
    /// and return the outcome (document id, SOURCE page id, chunk ids).
    #[tokio::test]
    async fn a_folder_added_to_a_space_puts_its_page_there_until_the_person_moves_it() {
        let (db, dir) = test_db().await;
        db.create_space("work", None, false).await.unwrap();
        db.create_space("home", None, false).await.unwrap();
        let path = dir.path().join("deploy.md");
        let prompts = PromptRegistry::default();
        let mut page_id = String::new();
        for (version, expected) in [("one", "work"), ("two", "home")] {
            std::fs::write(
                &path,
                format!(
                    "# Deploy notes\n\nVersion {version}: we deploy after the checklist passes.\n"
                ),
            )
            .unwrap();
            let file_path = path.to_string_lossy().to_string();
            db.enqueue_document("folder-notes", &file_path, Some(&file_hash(&path)))
                .await
                .unwrap();
            let entry = db
                .claim_fresh_document("folder-notes", &file_path)
                .await
                .unwrap()
                .expect("claim the named document");
            let outcome = run_document_enrichment_with_request_budget(
                &db,
                &entry,
                None,
                None,
                &prompts,
                Some(1),
                None,
                Some("work"),
            )
            .await;
            let page = db.get_page(&outcome.page_id).await.unwrap().expect("page");
            assert_eq!(page.space.as_deref(), Some(expected), "version {version}");
            assert!(chunk_spaces(&db, &outcome.doc_source_id)
                .await
                .iter()
                .all(|space| space.as_deref() == Some(expected)));
            assert!(page.content.contains(&format!("Version {version}")));
            page_id = outcome.page_id.clone();
            // The person moves the page after the first import; the folder's
            // Space must not pull it back.
            db.update_memory_space(&outcome.doc_source_id, "home")
                .await
                .unwrap();
        }
        assert!(!page_id.is_empty());
    }

    #[test]
    fn only_a_folder_source_names_a_folder_space() {
        let source = |id: &str, source_type: SourceType, space: Option<&str>| Source {
            display_name: None,
            id: id.to_string(),
            source_type,
            path: PathBuf::from("/tmp/x"),
            status: crate::sources::SyncStatus::Active,
            last_sync: None,
            file_count: 0,
            memory_count: 0,
            last_sync_errors: 0,
            last_sync_error_detail: None,
            space: space.map(str::to_string),
            queued_files: 0,
            waiting_files: 0,
            is_file: false,
        };
        let sources = [
            source("directory-a", SourceType::Directory, Some("work")),
            source("directory-b", SourceType::Directory, None),
            source("okf-c", SourceType::Okf, Some("Research")),
        ];
        assert_eq!(
            folder_source_space(&sources, "directory-a").as_deref(),
            Some("work")
        );
        assert_eq!(folder_source_space(&sources, "directory-b"), None);
        assert_eq!(folder_source_space(&sources, "okf-c"), None);
        assert_eq!(folder_source_space(&sources, "missing"), None);
    }

    async fn enrich_named_doc(db: &MemoryDB, dir: &Path, name: &str) -> DocumentEnrichmentOutcome {
        let path = dir.join(name);
        let mut body = String::new();
        body.push_str("# Canonical Parsed Heading\n\n");
        body.push_str("Wenlanborg is the code name for the folder ingestion subsystem.\n\n");
        for i in 0..80 {
            body.push_str(&format!(
                "Paragraph {i} describes an aspect of the document ingestion pipeline in careful, \
                 concrete detail so that the markdown chunker splits this note into multiple \
                 sections rather than a single chunk. It keeps going for a while.\n\n"
            ));
        }
        std::fs::write(&path, &body).unwrap();
        let file_path = path.to_string_lossy().to_string();
        let content_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&content_hash))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim");
        let responses = analysis_responses();
        let llm = mock(&responses);
        let outcome =
            run_document_enrichment(db, &entry, None, Some(&llm), &PromptRegistry::default()).await;
        assert!(outcome.completed, "map-fold ran to completion");
        assert!(!outcome.page_id.is_empty(), "SOURCE page written");
        outcome
    }

    async fn edge_spaces(db: &MemoryDB, page_id: &str) -> Vec<String> {
        let conn = db.test_primary_session().await;
        let mut rows = conn
            .query(
                "SELECT DISTINCT space FROM edges
                 WHERE src_id = ?1 AND src_kind = 'page' AND edge_type = 'cites'
                   AND valid_until IS NULL",
                libsql::params![page_id],
            )
            .await
            .unwrap();
        let mut spaces = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            spaces.push(row.get::<String>(0).unwrap());
        }
        spaces.sort();
        spaces
    }

    #[tokio::test]
    async fn folder_space_move_carries_source_page_and_scoped_reads_follow() {
        let (db, dir) = test_db().await;
        let outcome = enrich_named_doc(&db, dir.path(), "move.md").await;
        let doc = outcome.doc_source_id.clone();
        let page_id = outcome.page_id.clone();
        let before = db.get_page(&page_id).await.unwrap().expect("source page");
        assert_eq!(before.creation_kind, "source");
        let n = outcome.chunk_ids.len();
        assert!(n >= 3, "doc should chunk into >= 3 chunks, got {n}");

        db.update_memory_space(&doc, "work").await.unwrap();

        let work = ReadScope::Space("work".to_string());
        let memory = db
            .get_memory_detail_scoped(&doc, &work)
            .await
            .unwrap()
            .expect("memory reads in the new scope");
        assert_eq!(memory.space.as_deref(), Some("work"));
        assert!(
            db.get_memory_detail_scoped(&doc, &ReadScope::Uncategorized)
                .await
                .unwrap()
                .is_none(),
            "old scope must no longer read the memory"
        );

        let moved = db
            .get_page_scoped(&page_id, &work)
            .await
            .unwrap()
            .expect("page reads in the new scope");
        assert_eq!(moved.space.as_deref(), Some("work"));
        assert_eq!(moved.content, before.content, "content preserved");
        assert_eq!(
            format!("{:?}", moved.citations),
            format!("{:?}", before.citations),
            "citations preserved"
        );
        assert_eq!(
            moved.source_memory_ids, before.source_memory_ids,
            "provenance preserved"
        );
        assert_eq!(moved.version, before.version + 1);
        assert!(
            db.get_page_scoped(&page_id, &ReadScope::Uncategorized)
                .await
                .unwrap()
                .is_none(),
            "old scope must no longer read the page"
        );

        let sources = db.get_page_sources_scoped(&page_id, &work).await.unwrap();
        assert_eq!(sources.len(), n, "new scope reads every chunk source");
        assert!(
            db.get_page_sources_scoped(&page_id, &ReadScope::Uncategorized)
                .await
                .is_err(),
            "old scope must not read the page sources"
        );
        assert_eq!(edge_spaces(&db, &page_id).await, vec!["work".to_string()]);

        // Named-to-named: work -> personal.
        db.update_memory_space(&doc, "personal").await.unwrap();
        let personal = ReadScope::Space("personal".to_string());
        assert!(
            db.get_page_scoped(&page_id, &personal)
                .await
                .unwrap()
                .is_some(),
            "page follows a named-to-named move"
        );
        assert!(
            db.get_page_scoped(&page_id, &work).await.unwrap().is_none(),
            "prior named scope denied after named-to-named move"
        );

        // Explicit clear returns the page to unfiled.
        db.update_memory_space_opt(&doc, None).await.unwrap();
        let unfiled_page = db
            .get_page_scoped(&page_id, &ReadScope::Uncategorized)
            .await
            .unwrap()
            .expect("explicit clear returns the page to unfiled");
        assert_eq!(unfiled_page.space, None);
        assert!(
            db.get_memory_detail_scoped(&doc, &ReadScope::Uncategorized)
                .await
                .unwrap()
                .is_some(),
            "explicit clear returns the memory to unfiled"
        );
    }

    #[tokio::test]
    async fn folder_space_move_skips_edited_multisource_and_okf_pages() {
        let (db, dir) = test_db().await;
        let multi = enrich_named_doc(&db, dir.path(), "multi.md").await;
        let edited = enrich_named_doc(&db, dir.path(), "edited.md").await;
        let okf = enrich_named_doc(&db, dir.path(), "okf.md").await;
        let control = enrich_named_doc(&db, dir.path(), "control.md").await;

        // Multi-source: page cites a foreign chunk alongside its own.
        let page = db.get_page(&multi.page_id).await.unwrap().unwrap();
        let mut refs = page.source_memory_ids.clone();
        refs.push(edited.chunk_ids[0].clone());
        let refs_json = serde_json::to_string(&refs).unwrap();
        // Edited: human-owned pages never move.
        // OKF: concept-backed pages never move.
        let conn = db.test_primary_session().await;
        conn.execute(
            "UPDATE pages SET source_memory_ids = ?1 WHERE id = ?2",
            libsql::params![refs_json.as_str(), multi.page_id.as_str()],
        )
        .await
        .unwrap();
        conn.execute(
            "UPDATE pages SET user_edited = 1 WHERE id = ?1",
            libsql::params![edited.page_id.as_str()],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO okf_concepts
                 (page_id, source_id, concept_id, concept_key, frontmatter_json, updated_at)
             VALUES (?1, 'folder-notes', 'concept-1', 'key-1', '{}', 1)",
            libsql::params![okf.page_id.as_str()],
        )
        .await
        .unwrap();
        drop(conn);

        for doc in [
            &multi.doc_source_id,
            &edited.doc_source_id,
            &okf.doc_source_id,
            &control.doc_source_id,
        ] {
            db.update_memory_space(doc, "work").await.unwrap();
        }

        let work = ReadScope::Space("work".to_string());
        for (label, page_id) in [
            ("multi-source", &multi.page_id),
            ("edited", &edited.page_id),
            ("okf", &okf.page_id),
        ] {
            assert!(
                db.get_page_scoped(page_id, &work).await.unwrap().is_none(),
                "{label} page must stay out of the new scope"
            );
            assert!(
                db.get_page_scoped(page_id, &ReadScope::Uncategorized)
                    .await
                    .unwrap()
                    .is_some(),
                "{label} page must stay unfiled"
            );
        }
        assert!(
            db.get_page_scoped(&control.page_id, &work)
                .await
                .unwrap()
                .is_some(),
            "eligible control page must move"
        );
    }

    #[tokio::test]
    async fn folder_space_move_skips_ambiguous_chunk_reference() {
        let (db, dir) = test_db().await;
        let outcome = enrich_named_doc(&db, dir.path(), "ambiguous.md").await;
        db.upsert_documents(vec![crate::sources::RawDocument {
            source: "memory".to_string(),
            source_id: outcome.chunk_ids[0].clone(),
            title: "Unrelated document".to_string(),
            content: "A different document uses the first document's chunk id as its source id."
                .to_string(),
            ..Default::default()
        }])
        .await
        .unwrap();

        db.update_memory_space(&outcome.doc_source_id, "work")
            .await
            .unwrap();
        assert!(db
            .get_page_scoped(&outcome.page_id, &ReadScope::Space("work".to_string()))
            .await
            .unwrap()
            .is_none());
        assert!(db
            .get_page_scoped(&outcome.page_id, &ReadScope::Uncategorized)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn folder_space_move_rolls_back_when_page_write_fails() {
        let (db, dir) = test_db().await;
        let outcome = enrich_named_doc(&db, dir.path(), "rollback.md").await;
        let before_space = db.get_memory_space(&outcome.doc_source_id).await.unwrap();
        let before_page = db.get_page(&outcome.page_id).await.unwrap().unwrap();

        let conn = db.test_primary_session().await;
        conn.execute(
            &format!(
                "CREATE TRIGGER fail_source_page_move BEFORE UPDATE OF space ON pages \
                 WHEN NEW.id = '{}' \
                 BEGIN SELECT RAISE(ABORT, 'forced page move failure'); END",
                outcome.page_id
            ),
            (),
        )
        .await
        .unwrap();
        drop(conn);

        let result = db.update_memory_space(&outcome.doc_source_id, "work").await;
        assert!(result.is_err(), "page failure must fail the memory move");

        assert_eq!(
            db.get_memory_space(&outcome.doc_source_id).await.unwrap(),
            before_space,
            "memory move must roll back with the page move"
        );
        let after_page = db.get_page(&outcome.page_id).await.unwrap().unwrap();
        assert_eq!(
            after_page.space, before_page.space,
            "page scope must roll back with the memory move"
        );

        let conn = db.test_primary_session().await;
        conn.execute("DROP TRIGGER fail_source_page_move", ())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn folder_reimport_preserves_reassigned_page_space() {
        let (db, dir) = test_db().await;
        let path = dir.path().join("reimport.md");
        let mut body = String::new();
        body.push_str("# Canonical Parsed Heading\n\n");
        body.push_str("Wenlanborg is the code name for the folder ingestion subsystem.\n\n");
        for i in 0..80 {
            body.push_str(&format!(
                "Paragraph {i} describes an aspect of the document ingestion pipeline in careful, \
                 concrete detail so that the markdown chunker splits this note into multiple \
                 sections rather than a single chunk. It keeps going for a while.\n\n"
            ));
        }
        std::fs::write(&path, &body).unwrap();
        let file_path = path.to_string_lossy().to_string();
        db.enqueue_document("folder-notes", &file_path, Some(&file_hash(&path)))
            .await
            .unwrap();
        let entry = db.claim_next_pending().await.unwrap().expect("claim v1");
        let v1_responses = analysis_responses();
        let first = run_document_enrichment(
            &db,
            &entry,
            None,
            Some(&mock(&v1_responses)),
            &PromptRegistry::default(),
        )
        .await;
        assert!(first.completed);

        db.update_memory_space(&first.doc_source_id, "work")
            .await
            .unwrap();

        std::fs::write(
            &path,
            "The third semantic generation replaces the folder document body. ".repeat(80),
        )
        .unwrap();
        let replacement_hash = file_hash(&path);
        db.enqueue_document("folder-notes", &file_path, Some(&replacement_hash))
            .await
            .unwrap();
        let replacement_entry = db.claim_next_pending().await.unwrap().expect("claim v2");
        let v2_responses: Vec<String> = (0..128)
            .map(|i| format!("REIMPORT_ANALYSIS_{i:03}"))
            .collect();
        let llm_v2 = mock(&v2_responses);
        run_document_enrichment(
            &db,
            &replacement_entry,
            None,
            Some(&llm_v2),
            &PromptRegistry::default(),
        )
        .await;

        let page = db.get_page(&first.page_id).await.unwrap().expect("page");
        assert_eq!(
            page.space.as_deref(),
            Some("work"),
            "reimport must preserve the reassigned page space"
        );
        assert!(
            page.content.contains("REIMPORT_ANALYSIS_000"),
            "reimport must still refresh the page body"
        );
    }

    /// Count active `creation_kind='source'` pages.
    async fn count_source_pages(db: &MemoryDB) -> i64 {
        let conn = db.test_primary_session().await;
        let mut rows = conn
            .query(
                "SELECT COUNT(*) FROM pages WHERE creation_kind = 'source' AND status = 'active'",
                (),
            )
            .await
            .unwrap();
        rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap()
    }
}
