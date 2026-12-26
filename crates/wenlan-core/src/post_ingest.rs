// SPDX-License-Identifier: Apache-2.0
//! Post-ingest enrichment pipeline.
//!
//! Legacy one-shot enrichment entrypoint retained for eval and explicit core
//! callers. Production store/import requests only register durable inputs;
//! fixed-stage ambient slices below own background work.
//!
//! Steps:
//! 1. Entity auto-linking (vector search entities > 0.85 distance → set entity_id)
//!    1b. Store-time entity extraction (LLM extract if auto-link found no match)
//! 2. Title enrichment (LLM short title if current looks truncated)
//! 4. (Removed — recaps now handled by event-driven scheduler)
//! 5. Concept growth (update matching page with new memory)
//! 6. (Removed -- enrichment status derived from per-step outcomes in enrichment_steps table)
//!
//! Removed steps (dedup_merge and detect_contradiction proposals):
//! - Dedup check: emitted dedup_merge proposals; accept path is deprecated stale-v1.
//!   Distillation handles dedup. Removed in post-PR #109 cleanup.
//! - Contradiction check: emitted detect_contradiction proposals; accept path calls
//!   flag_memory_for_revision which does not set supersedes IS NOT NULL, so proposals
//!   never surface in /brief. The topic-match-protected path in memory_routes.rs is
//!   the only working contradiction-detection path. Removed in post-PR #109 cleanup.

use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::llm_provider::LlmProvider;
use crate::prompts::PromptRegistry;
use std::sync::Arc;
use wenlan_types::requests::UpdatePageRequest;

/// Test-only seam. A test installs a `(page_id, parked, go)` handshake here
/// and `run_page_growth_slice` uses it once for that page only, right after
/// the CPU-only page match and *before* the `source_revision` counter is
/// read -- the exact window a concurrent source detach must land in to prove
/// the counter alone (without a reload of the matched page) cannot catch it.
///
/// One-shot per page (`remove`), so a retry runs unblocked. Distinct test
/// pages coexist: registering one handshake cannot drop another test's sender.
/// Compiled out entirely in non-test builds.
#[cfg(test)]
type PostMatchPauseGate = (
    tokio::sync::oneshot::Sender<()>,
    tokio::sync::oneshot::Receiver<()>,
);

#[cfg(test)]
pub(crate) static POST_MATCH_PAUSE_GATE: std::sync::Mutex<
    std::collections::BTreeMap<String, PostMatchPauseGate>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(test)]
async fn pause_after_match(page_id: &str) {
    let gate = POST_MATCH_PAUSE_GATE.lock().unwrap().remove(page_id);
    if let Some((parked, go)) = gate {
        let _ = parked.send(());
        let _ = go.await;
    }
}

#[cfg(not(test))]
#[inline(always)]
async fn pause_after_match(_page_id: &str) {}

/// Result of the title enrichment step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TitleEnrichResult {
    /// Title was replaced with an LLM-generated short title.
    Enriched,
    /// Title was not truncated (or memory is recap/merged) -- no action needed.
    NotNeeded,
    /// Title IS truncated but LLM output was rejected (too long, generic, etc.).
    LlmRejected,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TitleEnrichmentSliceReport {
    pub selected: bool,
    pub committed: bool,
    pub llm_calls: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageGrowthSliceReport {
    pub selected: bool,
    pub matched: bool,
    pub terminal_no_match: bool,
    pub committed: bool,
    pub llm_calls: usize,
}

/// Shared retry cap for durable enrichment stages. Also passed as the
/// selector argument (e.g. `get_classification_candidate`), so a lane's
/// local constant can never drift from what the selector enforces.
pub(crate) const ENRICHMENT_MAX_ATTEMPTS: u32 = 3;

/// Record a retry/abandon receipt for `step_name` at the input's version:
/// `abandoned` once `prior_attempts + 1` reaches `ENRICHMENT_MAX_ATTEMPTS`,
/// `needs_retry` otherwise.
pub(crate) async fn record_stage_failure(
    db: &MemoryDB,
    source_id: &str,
    step_name: &str,
    prior_attempts: u32,
    version: i64,
    error: &str,
) -> Result<bool, WenlanError> {
    let attempt = prior_attempts.saturating_add(1);
    let status = if attempt >= ENRICHMENT_MAX_ATTEMPTS {
        "abandoned"
    } else {
        "needs_retry"
    };
    db.record_enrichment_step_at_version(source_id, step_name, status, Some(error), version)
        .await
}

/// Advance one durable title stage. The selector admits only titles that still
/// look automatically truncated; the derived title and receipt commit together
/// against both the memory generation and the title snapshot.
pub async fn run_title_enrichment_slice(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
) -> Result<TitleEnrichmentSliceReport, WenlanError> {
    let Some(input) = db
        .get_title_enrichment_candidate(ENRICHMENT_MAX_ATTEMPTS)
        .await?
    else {
        return Ok(TitleEnrichmentSliceReport::default());
    };
    let Some(title) = crate::refinery::generate_short_title(llm, &input.content).await else {
        let committed = record_stage_failure(
            db,
            &input.source_id,
            "title_enrich",
            input.prior_attempts,
            input.version,
            "title generation failed or output was rejected",
        )
        .await?;
        return Ok(TitleEnrichmentSliceReport {
            selected: true,
            committed,
            llm_calls: 1,
        });
    };
    let committed = db
        .commit_title_at_version(&input.source_id, input.version, &input.title, &title)
        .await?;
    Ok(TitleEnrichmentSliceReport {
        selected: true,
        committed,
        llm_calls: 1,
    })
}

/// A memory that matches no growable page is finished for this generation:
/// record the step as ok at the input's version and report the terminal
/// no-match. This also covers a match that disappeared before reload or a
/// delayed input the page has already linked.
async fn terminal_no_match(
    db: &MemoryDB,
    source_id: &str,
    version: i64,
) -> Result<PageGrowthSliceReport, WenlanError> {
    let committed = db
        .record_enrichment_step_at_version(source_id, "page_growth", "ok", None, version)
        .await?;
    Ok(PageGrowthSliceReport {
        selected: true,
        matched: false,
        terminal_no_match: true,
        committed,
        llm_calls: 0,
    })
}

/// Advance one restart-safe Page-growth item. Matching is CPU-only and occurs
/// before admission to the model. A no-match result is terminal for the
/// current memory generation. New evidence gets one model request and a
/// dual Memory/Page CAS commit.
pub async fn run_page_growth_slice(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    growth_threshold: f64,
    knowledge_path: Option<&std::path::Path>,
) -> Result<PageGrowthSliceReport, WenlanError> {
    let Some(input) = db
        .get_page_growth_candidate(ENRICHMENT_MAX_ATTEMPTS, crate::db::entity_sweep_enabled())
        .await?
    else {
        return Ok(PageGrowthSliceReport::default());
    };

    let mem_embedding = match db.generate_embeddings(std::slice::from_ref(&input.content)) {
        Ok(mut embeddings) => embeddings.pop(),
        Err(error) => {
            let committed = record_stage_failure(
                db,
                &input.source_id,
                "page_growth",
                input.prior_attempts,
                input.version,
                &format!("memory embedding: {error}"),
            )
            .await?;
            return Ok(PageGrowthSliceReport {
                selected: true,
                committed,
                ..Default::default()
            });
        }
    };
    let Some(mem_embedding) = mem_embedding else {
        let committed = record_stage_failure(
            db,
            &input.source_id,
            "page_growth",
            input.prior_attempts,
            input.version,
            "memory embedding was empty",
        )
        .await?;
        return Ok(PageGrowthSliceReport {
            selected: true,
            committed,
            ..Default::default()
        });
    };

    // A NULL source Space means Unfiled. Passing None to the matcher
    // would let a more similar page in another Space win instead.
    let target_space = Some(
        input
            .space
            .as_deref()
            .unwrap_or(crate::db::UNFILED_SPACE_ID),
    );
    let Some(page) = db
        .find_growable_page_scoped(
            input.entity_id.as_deref(),
            &mem_embedding,
            growth_threshold,
            target_space,
        )
        .await?
    else {
        return terminal_no_match(db, &input.source_id, input.version).await;
    };
    pause_after_match(&page.id).await;
    let expected_source_revision = db.get_page_source_revision(&page.id).await?;
    // Reload after the counter read: the match above can be arbitrarily
    // stale (a source detach can land in the match-to-counter-read window),
    // and `expected_source_revision` alone only fences the *write* -- it
    // does not refresh `page` itself. Every downstream read of `page`
    // (content, version, source_memory_ids) must come from this fresh row
    // or a detach that landed just before the counter read gets baked back
    // into the write it is supposed to prevent.
    let Some(page) = db.get_page(&page.id).await? else {
        return terminal_no_match(db, &input.source_id, input.version).await;
    };

    // The reload refreshes the row, not the decision. `find_matching_page_scoped`
    // also reads `review_status`, `space` and page ownership, and any of those can
    // move in the match-to-reload window: a human takes the page over, it is sent
    // back for review, it is moved to another space. Ask the same question again
    // against the current rows and stop when this page is no longer the answer,
    // rather than spending a model call on a write the fences would refuse.
    if db
        .find_growable_page_scoped(
            input.entity_id.as_deref(),
            &mem_embedding,
            growth_threshold,
            target_space,
        )
        .await?
        .is_none_or(|matched| matched.id != page.id)
    {
        return terminal_no_match(db, &input.source_id, input.version).await;
    }

    // Growing it would rewrite the whole page.
    if crate::contradiction_fix::waits_for_an_ai_tool(db, &page, llm.as_ref()).await? {
        return terminal_no_match(db, &input.source_id, input.version).await;
    }

    if crate::truth_adapter::page_write_permit(db, &page.id)
        .await?
        .is_none()
    {
        // A temporary truth/write fence is not evidence of no matching page.
        // Keep this input available after the fence clears.
        return Ok(PageGrowthSliceReport {
            selected: true,
            matched: true,
            ..Default::default()
        });
    }
    let clean_current = crate::citations::strip_markers(&page.content);
    let Some(numbered) = growth_sources(
        db,
        &page,
        &input.source_id,
        &input.content,
        Some(input.version),
    )
    .await?
    else {
        if db.get_page_source_revision(&page.id).await? != expected_source_revision
            || db
                .get_page(&page.id)
                .await?
                .is_none_or(|current| current.version != page.version)
        {
            return Ok(PageGrowthSliceReport {
                selected: true,
                matched: true,
                ..Default::default()
            });
        }
        return terminal_no_match(db, &input.source_id, input.version).await;
    };
    if numbered
        .last()
        .is_none_or(|source| source.locator != input.source_id)
    {
        let committed = record_stage_failure(
            db,
            &input.source_id,
            "page_growth",
            input.prior_attempts,
            input.version,
            "triggering memory could not be resolved for citation",
        )
        .await?;
        return Ok(PageGrowthSliceReport {
            selected: true,
            matched: true,
            terminal_no_match: false,
            committed,
            llm_calls: 0,
        });
    }
    if db.get_page_source_revision(&page.id).await? != expected_source_revision {
        return Ok(PageGrowthSliceReport {
            selected: true,
            matched: true,
            terminal_no_match: false,
            committed: false,
            llm_calls: 0,
        });
    }
    let numbered = pick_growth_sources(numbered, &input.content);
    let existing_sources = &numbered[..numbered.len() - 1];
    let user_prompt = format!(
        "## Current Concept\n{}\n\n## Numbered Sources\n{}\n\n## New Memory\n[{}] {}",
        clean_current,
        crate::citations::build_numbered_block(existing_sources),
        numbered.len(),
        input.content,
    );

    let response = match llm
        .generate(crate::llm_provider::LlmRequest {
            system_prompt: Some(prompts.update_page.clone()),
            user_prompt,
            max_tokens: PAGE_GROWTH_MAX_TOKENS,
            temperature: 0.1,
            label: Some("update_page".to_string()),
            timeout_secs: Some(PAGE_GROWTH_TIMEOUT_SECS),
        })
        .await
    {
        Ok(response) => response,
        Err(error) => {
            let committed = record_stage_failure(
                db,
                &input.source_id,
                "page_growth",
                input.prior_attempts,
                input.version,
                &format!("page growth LLM: {error}"),
            )
            .await?;
            return Ok(PageGrowthSliceReport {
                selected: true,
                matched: true,
                terminal_no_match: false,
                committed,
                llm_calls: 1,
            });
        }
    };
    if crate::truth_adapter::page_write_permit(db, &page.id)
        .await?
        .is_none()
    {
        return Ok(PageGrowthSliceReport {
            selected: true,
            matched: true,
            llm_calls: 1,
            ..Default::default()
        });
    }
    let updated = crate::llm_provider::strip_think_tags(&response);
    let updated = updated.trim();
    if updated.is_empty() {
        let committed = record_stage_failure(
            db,
            &input.source_id,
            "page_growth",
            input.prior_attempts,
            input.version,
            "page growth output was empty",
        )
        .await?;
        return Ok(PageGrowthSliceReport {
            selected: true,
            matched: true,
            terminal_no_match: false,
            committed,
            llm_calls: 1,
        });
    }

    let (updated_body, citations, stats) =
        crate::citations::process_citation_output(updated, &numbered);
    if stats.insufficient_support() {
        let committed = record_stage_failure(
            db,
            &input.source_id,
            "page_growth",
            input.prior_attempts,
            input.version,
            &format!(
                "page growth citation verification failed ({})",
                stats.summary()
            ),
        )
        .await?;
        return Ok(PageGrowthSliceReport {
            selected: true,
            matched: true,
            terminal_no_match: false,
            committed,
            llm_calls: 1,
        });
    }
    if looks_cut_off(&updated_body) {
        let committed = record_stage_failure(
            db,
            &input.source_id,
            "page_growth",
            input.prior_attempts,
            input.version,
            "page growth output stops mid-sentence",
        )
        .await?;
        return Ok(PageGrowthSliceReport {
            selected: true,
            matched: true,
            terminal_no_match: false,
            committed,
            llm_calls: 1,
        });
    }
    {
        let threshold = page_growth_shrink_threshold();
        let reference = page_growth_reference_len(db, &page).await;
        if !page_growth_keeps_enough(reference, &updated_body, threshold) {
            let committed = record_stage_failure(
                db,
                &input.source_id,
                "page_growth",
                input.prior_attempts,
                input.version,
                "page growth shrink guard rejected output",
            )
            .await?;
            return Ok(PageGrowthSliceReport {
                selected: true,
                matched: true,
                terminal_no_match: false,
                committed,
                llm_calls: 1,
            });
        }
    }

    let mut source_ids = page.source_memory_ids.clone();
    if !source_ids.contains(&input.source_id) {
        source_ids.push(input.source_id.clone());
    }
    let citations_json = serde_json::to_string(&citations).unwrap_or_else(|_| "[]".to_string());
    let write = crate::post_write::update_page_growth_at_versions(
        db,
        &page.id,
        UpdatePageRequest {
            content: updated_body,
            source_memory_ids: source_ids,
            expected_version: None,
            caller_id: None,
            operation_id: None,
        },
        page.version,
        expected_source_revision,
        &input.source_id,
        input.version,
        knowledge_path,
        Some((citations_json, stats.summary())),
    )
    .await?;
    if write.wrote {
        let agent = db
            .get_memory_source_agent(&input.source_id)
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| "system".to_string());
        let source_ids = vec![page.id.clone(), input.source_id.clone()];
        if let Err(error) = db
            .log_agent_activity(
                &agent,
                "page_grow",
                &source_ids,
                None,
                &format!("grew \"{}\"", page.title),
            )
            .await
        {
            log::warn!("[page_growth] activity log failed: {error}");
        }
    }

    Ok(PageGrowthSliceReport {
        selected: true,
        matched: true,
        terminal_no_match: false,
        committed: write.wrote,
        llm_calls: 1,
    })
}

/// Run post-ingest enrichment (async, non-blocking).
/// Called after store_memory fast track returns.
#[allow(clippy::too_many_arguments)]
pub async fn run_post_ingest_enrichment(
    db: &MemoryDB,
    source_id: &str,
    content: &str,
    entity_id: Option<&str>,
    space: Option<&str>,
    llm: Option<&Arc<dyn LlmProvider>>,
    prompts: &PromptRegistry,
    tuning: &crate::tuning::RefineryConfig,
    distillation: &crate::tuning::DistillationConfig,
    knowledge_path: Option<&std::path::Path>,
    precomputed_kg: Option<Vec<crate::extract::KgExtractionResult>>,
) -> Result<(), WenlanError> {
    log::info!("[post_ingest] enriching {source_id}");

    // 1. Entity auto-linking (only if not already linked)
    if entity_id.is_none() {
        match auto_link_entity(db, source_id, content, tuning).await {
            Ok(true) => {
                db.record_enrichment_step(source_id, "entity_link", "ok", None)
                    .await
                    .ok();
            }
            Ok(false) => {
                db.record_enrichment_step(source_id, "entity_link", "ok", None)
                    .await
                    .ok();
            }
            Err(e) => {
                log::warn!("[post_ingest] entity linking failed: {e}");
                db.record_enrichment_step(source_id, "entity_link", "failed", Some(&e.to_string()))
                    .await
                    .ok();
            }
        }
    } else {
        db.record_enrichment_step(source_id, "entity_link", "skipped", None)
            .await
            .ok();
    }

    // 2b. Store-time entity extraction with time-windowed batching
    // Re-check entity_id since auto_link_entity may have set it
    let current_entity_id = db
        .get_memory_entity_id(source_id)
        .await
        .unwrap_or(entity_id.map(|s| s.to_string()));
    if current_entity_id.is_none() {
        if let Some(llm_ref) = llm {
            // Look up source_agent from the DB for batch window queries
            let agent = db.get_memory_source_agent(source_id).await.unwrap_or(None);
            let persisted_space = db.get_memory_space(source_id).await.unwrap_or(None);

            // Check for recent memories from the same agent and persisted Space
            // for batched extraction. Space is a provenance boundary for
            // derived writes even though entity identity remains global.
            let batch = match &agent {
                Some(a) => db
                    .find_recent_batch(a, tuning.batch_window_secs, persisted_space.as_deref())
                    .await
                    .unwrap_or_default(),
                None => Vec::new(),
            };

            if batch.len() > 1 {
                // Batch extraction -- combine all recent memories for richer entity/relation extraction
                let combined: String = batch
                    .iter()
                    .enumerate()
                    .map(|(i, (_, c))| {
                        format!("{}. {}", i + 1, c.chars().take(500).collect::<String>())
                    })
                    .collect::<Vec<_>>()
                    .join("\n");

                log::info!(
                    "[post_ingest] batch entity extraction: {} memories in window",
                    batch.len()
                );

                // Extract from combined content, then commit against the anchor's
                // own content so span offsets stay char offsets into
                // `memories.content` of the stamped `source_memory_id` (§2.2) --
                // never against the combined batch blob.
                let extraction = crate::refinery::extract_kg(llm_ref, prompts, &combined).await;
                let commit_result = match extraction {
                    Ok(mut kg) => {
                        // A batch-extracted quote may belong to a non-anchor
                        // window member. Re-locate it against the anchor's real
                        // content and drop it on a miss -- never guess, never
                        // fuzzy-match, never keep blob-based offsets.
                        for kg_item in &mut kg {
                            for rel in &mut kg_item.relations {
                                if let Some(quote) = &rel.span {
                                    if crate::extract::locate_span_chars(content, quote).is_none() {
                                        rel.span = None;
                                    }
                                }
                            }
                        }
                        crate::refinery::commit_kg(
                            db,
                            source_id,
                            &kg,
                            content,
                            Some(&llm_ref.model_id()),
                        )
                        .await
                    }
                    Err(e) => Err(e),
                };

                // Link entities to all batch memories
                match commit_result {
                    Ok(Some(eid)) => {
                        // Link all batch memories to the extracted entity
                        for (batch_sid, _) in &batch {
                            if batch_sid != source_id {
                                let _ = db
                                    .update_memory_entity_id_as(
                                        batch_sid,
                                        &eid,
                                        crate::db::topic_filing::writer::KG_EXTRACT,
                                    )
                                    .await;
                            }
                        }
                        log::info!(
                            "[post_ingest] batch extraction linked {} memories to entity",
                            batch.len()
                        );
                        db.record_enrichment_step(source_id, "entity_extract", "ok", None)
                            .await
                            .ok();
                    }
                    Ok(None) => {
                        db.record_enrichment_step(source_id, "entity_extract", "ok", None)
                            .await
                            .ok();
                    }
                    Err(e) => {
                        log::warn!("[post_ingest] batch entity extraction failed: {e}");
                        db.record_enrichment_step(
                            source_id,
                            "entity_extract",
                            "failed",
                            Some(&e.to_string()),
                        )
                        .await
                        .ok();
                    }
                }
            } else {
                // Single memory extraction (no batch or source_agent unknown).
                // If a pre-computed KG was supplied by the caller, commit it directly
                // (skipping the inline LLM extract). Otherwise, run the LLM extract
                // as today. Both paths return Result<Option<String>, WenlanError>.
                match match precomputed_kg {
                    Some(kg) => {
                        crate::refinery::commit_kg(
                            db,
                            source_id,
                            &kg,
                            content,
                            Some(&llm_ref.model_id()),
                        )
                        .await
                    }
                    None => {
                        crate::refinery::extract_single_memory_entities(
                            db, llm_ref, prompts, source_id, content,
                        )
                        .await
                    }
                } {
                    Ok(Some(eid)) => {
                        let eid_prefix: String = eid.chars().take(12).collect();
                        log::info!("[post_ingest] {source_id}: extracted entity {eid_prefix}");
                        db.record_enrichment_step(source_id, "entity_extract", "ok", None)
                            .await
                            .ok();
                    }
                    Ok(None) => {
                        db.record_enrichment_step(source_id, "entity_extract", "ok", None)
                            .await
                            .ok();
                    }
                    Err(e) => {
                        log::warn!("[post_ingest] store-time entity extraction failed: {e}");
                        db.record_enrichment_step(
                            source_id,
                            "entity_extract",
                            "failed",
                            Some(&e.to_string()),
                        )
                        .await
                        .ok();
                    }
                }
            }
        }
    } else {
        db.record_enrichment_step(source_id, "entity_extract", "skipped", None)
            .await
            .ok();
    }

    // 5. Title enrichment — generate short topic title if current title is a truncation
    if let Some(llm_ref) = llm {
        match enrich_title(db, source_id, content, llm_ref, false).await {
            Ok(TitleEnrichResult::Enriched) => {
                log::info!("[post_ingest] {source_id}: title enriched");
                db.record_enrichment_step(source_id, "title_enrich", "ok", None)
                    .await
                    .ok();
            }
            Ok(TitleEnrichResult::NotNeeded) => {
                db.record_enrichment_step(source_id, "title_enrich", "ok", None)
                    .await
                    .ok();
            }
            Ok(TitleEnrichResult::LlmRejected) => {
                log::info!("[post_ingest] {source_id}: title LLM-rejected, queuing for retry");
                db.record_enrichment_step(
                    source_id,
                    "title_enrich",
                    "needs_retry",
                    Some("llm_rejected"),
                )
                .await
                .ok();
            }
            Err(e) => {
                log::warn!("[post_ingest] title enrichment failed: {e}");
                db.record_enrichment_step(
                    source_id,
                    "title_enrich",
                    "failed",
                    Some(&e.to_string()),
                )
                .await
                .ok();
            }
        }
    } else {
        db.record_enrichment_step(source_id, "title_enrich", "skipped", None)
            .await
            .ok();
    }

    // 6. Recap trigger — REMOVED. Recaps are now generated by the event-driven
    // scheduler (BurstEnd trigger) at the natural end of agent work sessions,
    // not on every write. generate_recaps_public remains in refinery's public
    // API for standalone core consumers. See 2026-04-12-event-driven-steep-triggers.

    // 7. Concept growth — update matching page with new memory
    let projection = knowledge_path.map(|path| {
        crate::export::knowledge::KnowledgeProjectionWrite::new(path.to_path_buf(), db)
    });
    let growth_entity_id = db
        .get_memory_entity_id(source_id)
        .await
        .unwrap_or_else(|_| {
            current_entity_id
                .clone()
                .or_else(|| entity_id.map(str::to_string))
        });
    let growth_space = db
        .get_memory_space(source_id)
        .await
        .unwrap_or_else(|_| space.map(str::to_string));
    match grow_page(
        db,
        source_id,
        content,
        growth_entity_id.as_deref(),
        growth_space.as_deref(),
        llm,
        prompts,
        distillation.page_growth_threshold,
    )
    .await
    {
        Ok(true) => {
            log::info!("[post_ingest] {source_id}: updated matching page");
            db.record_enrichment_step(source_id, "page_growth", "ok", None)
                .await
                .ok();
            if let Some(ref projection) = projection {
                write_grown_page(db, source_id, projection).await;
            }
        }
        Ok(false) => {
            // grow_page returns false when LLM is unavailable — treat as skipped
            if llm.map(|l| l.is_available()).unwrap_or(false) {
                db.record_enrichment_step(source_id, "page_growth", "ok", None)
                    .await
                    .ok();
            } else {
                db.record_enrichment_step(source_id, "page_growth", "skipped", None)
                    .await
                    .ok();
            }
        }
        Err(e) => {
            log::warn!("[post_ingest] page growth failed: {e}");
            db.record_enrichment_step(source_id, "page_growth", "failed", Some(&e.to_string()))
                .await
                .ok();
        }
    }
    drop(projection);

    // 7b. KG quality verification — check entity self-retrieval after all linking/extraction
    let final_entity_id = db
        .get_memory_entity_id(source_id)
        .await
        .unwrap_or(entity_id.map(|s| s.to_string()));
    if let Some(ref eid) = final_entity_id {
        if let Ok(detail) = db.get_entity_detail(eid).await {
            match crate::kg_quality::verify_entity(db, eid, &detail.entity.name).await {
                Ok(ref result) => {
                    for warning in &result.warnings {
                        log::warn!("[post_ingest] {}", warning);
                    }
                }
                Err(e) => log::warn!("[post_ingest] entity verification failed: {e}"),
            }
        }
    }

    Ok(())
}

/// Auto-link memory to an existing entity via vector search.
/// Links to the best matching entity with distance < 0.15 (cosine similarity > 0.85).
pub(crate) async fn auto_link_entity(
    db: &MemoryDB,
    source_id: &str,
    content: &str,
    tuning: &crate::tuning::RefineryConfig,
) -> Result<bool, WenlanError> {
    let entities = db.search_entities_by_vector(content, 3).await?;
    let candidates: Vec<&str> = entities.iter().map(|e| e.entity.id.as_str()).collect();
    let hubs = db.hub_entity_ids(&candidates).await?;
    for entity in &entities {
        // A hub topic is too common to file a memory under.
        if hubs.contains(&entity.entity.id) {
            continue;
        }
        // distance is cosine distance — lower = more similar
        if entity.distance < tuning.entity_link_distance as f32 {
            db.update_memory_entity_id_as(
                source_id,
                &entity.entity.id,
                crate::db::topic_filing::writer::AUTO_LINK,
            )
            .await?;
            log::info!(
                "[post_ingest] auto-linked {} to entity '{}' (distance={:.3})",
                source_id,
                entity.entity.name,
                entity.distance,
            );
            return Ok(true);
        }
    }
    Ok(false)
}

/// Generate a short topic title if the current title looks like a content truncation.
///
/// By default, enrichment only fires when the title appears truncated (ends with "...",
/// matches the first content line verbatim, or is 75+ characters long). Eval benchmarks
/// use short synthetic titles that never trigger this heuristic. Set the env var
/// `EVAL_FORCE_TITLE_ENRICHMENT=1` to bypass the truncation check and always enrich.
/// Default behavior (env unset) is identical to before.
pub(crate) async fn enrich_title(
    db: &MemoryDB,
    source_id: &str,
    content: &str,
    llm: &Arc<dyn LlmProvider>,
    force: bool,
) -> Result<TitleEnrichResult, WenlanError> {
    // Skip recaps and merged memories — they get titles during generation
    if source_id.starts_with("recap_") || source_id.starts_with("merged_") {
        return Ok(TitleEnrichResult::NotNeeded);
    }

    let force_enrichment = force;

    // Check if current title is a truncation (ends with "..." or matches first line)
    let detail = db.get_memory_detail(source_id).await?;
    let current_title = match &detail {
        Some(d) => &d.title,
        None => return Ok(TitleEnrichResult::NotNeeded),
    };

    if !force_enrichment {
        let first_line = content.lines().next().unwrap_or(content);
        let is_truncated = current_title.ends_with("...")
            || current_title == first_line
            || current_title.len() >= 75;
        if !is_truncated {
            return Ok(TitleEnrichResult::NotNeeded);
        }
    }

    if let Some(short_title) = crate::refinery::generate_short_title(llm, content).await {
        db.update_title(source_id, &short_title).await?;
        Ok(TitleEnrichResult::Enriched)
    } else {
        Ok(TitleEnrichResult::LlmRejected)
    }
}

/// The smallest share of a page's length a page-growth rewrite may keep.
///
/// Page growth adds one memory to a page, so a much shorter result is a
/// failed rewrite, not an edit: a 9B model on the dev app shrank one page
/// 2522 -> 2375 -> 1964 -> 209 chars over four rewrites (2026-11-04). The
/// guard used to be off unless `WENLAN_MERGE_SHRINK_GUARD` was set; page
/// growth now uses 0.7 by default, and the variable still overrides it
/// (`0` turns it off).
const PAGE_GROWTH_MIN_KEPT: f64 = 0.7;

fn page_growth_shrink_threshold() -> f64 {
    crate::post_write::merge_shrink_threshold().unwrap_or(PAGE_GROWTH_MIN_KEPT)
}

/// How long one page-growth rewrite may run. The default on-device cap is
/// 30 s including the prompt read, and a 9B model reading a full 8K prompt
/// used most of it, so rewrites of big pages were cut off.
const PAGE_GROWTH_TIMEOUT_SECS: u64 = 120;

/// The longest rewrite page growth asks for. At 1024 tokens a page of about
/// 5,000 English characters (or 1,000 Chinese ones) could never be written
/// out whole, so the rewrite stopped mid-sentence.
const PAGE_GROWTH_MAX_TOKENS: u32 = 2048;

use crate::retrieval::integrity::looks_cut_off;

/// The length a page-growth rewrite is measured against: the longest body
/// among the page's recent machine-written versions, back to (and including)
/// the latest version a person or anything else wrote. Measuring against
/// only the current version let one bad rewrite lower the bar for the next:
/// after a page fell to 209 chars, a cut-off 714-char rewrite passed.
async fn page_growth_reference_len(db: &MemoryDB, page: &crate::pages::Page) -> usize {
    let mut longest = page.content.chars().count();
    let history = db
        .list_page_history(&page.id, PAGE_GROWTH_HISTORY_DEPTH)
        .await
        .unwrap_or_default();
    for entry in history {
        longest = longest.max(entry.content.chars().count());
        if !is_machine_rewrite(&entry.edited_by) {
            break;
        }
    }
    longest
}

const PAGE_GROWTH_HISTORY_DEPTH: i64 = 10;

fn is_machine_rewrite(edited_by: &str) -> bool {
    matches!(
        edited_by,
        "page_growth" | "agent_refresh" | "re_distill" | "distill" | "refinery_merge"
    )
}

fn page_growth_keeps_enough(reference_chars: usize, new_body: &str, threshold: f64) -> bool {
    reference_chars == 0 || new_body.chars().count() as f64 >= reference_chars as f64 * threshold
}

/// How much source text one page-growth prompt carries, in characters.
/// With the page itself and the instructions this stays inside an 8K
/// on-device context, so nothing has to be dropped from the middle.
const GROWTH_SOURCE_CHAR_BUDGET: usize = 12_000;

/// Choose which of a page's sources go into a growth prompt.
///
/// `numbered` is the page's sources in linked order with the new memory
/// last. A page can cite hundreds of sources (588 on one real page), far
/// more than fit; sending them all meant the middle was dropped and the
/// rewrite drifted to whatever unrelated sources survived. This keeps the
/// new memory and the existing sources that share the most words with it
/// (Chinese, Japanese and Korean text compared by character pairs), up to
/// [`GROWTH_SOURCE_CHAR_BUDGET`], in their original order, numbered from 1.
fn pick_growth_sources(
    numbered: Vec<crate::citations::NumberedSource>,
    new_content: &str,
) -> Vec<crate::citations::NumberedSource> {
    let total: usize = numbered.iter().map(|s| s.text.chars().count()).sum();
    if total <= GROWTH_SOURCE_CHAR_BUDGET || numbered.len() < 2 {
        return numbered;
    }
    let target = overlap_terms(new_content);
    let last = numbered.len() - 1;
    let mut ranked: Vec<(usize, f64)> = numbered[..last]
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let terms = overlap_terms(&s.text);
            let shared = terms.intersection(&target).count() as f64;
            let norm = ((terms.len().max(1) * target.len().max(1)) as f64).sqrt();
            (i, shared / norm)
        })
        .collect();
    // Higher score first; among equals the newer (later linked) source wins.
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
    let mut budget = GROWTH_SOURCE_CHAR_BUDGET.saturating_sub(numbered[last].text.chars().count());
    let mut keep = vec![false; numbered.len()];
    keep[last] = true;
    for (i, _) in ranked {
        let len = numbered[i].text.chars().count();
        if len <= budget {
            budget -= len;
            keep[i] = true;
        }
    }
    numbered
        .into_iter()
        .zip(keep)
        .filter(|(_, kept)| *kept)
        .enumerate()
        .map(|(i, (mut source, _))| {
            source.index = (i + 1) as u32;
            source
        })
        .collect()
}

/// Lowercased words of two or more letters or digits, plus each pair of
/// adjacent CJK characters.
pub(crate) fn overlap_terms(text: &str) -> std::collections::HashSet<String> {
    let mut terms = std::collections::HashSet::new();
    let mut word = String::new();
    let mut previous_cjk: Option<char> = None;
    for c in text.chars() {
        let cjk = matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF);
        if cjk {
            if let Some(p) = previous_cjk {
                terms.insert(format!("{p}{c}"));
            }
            previous_cjk = Some(c);
        } else {
            previous_cjk = None;
        }
        if c.is_alphanumeric() && !cjk {
            word.extend(c.to_lowercase());
        } else {
            if word.chars().count() >= 2 {
                terms.insert(std::mem::take(&mut word));
            }
            word.clear();
        }
    }
    if word.chars().count() >= 2 {
        terms.insert(word);
    }
    terms
}

/// A same-second or unknown timestamp cannot prove the source was already read.
fn source_already_cited(linked_at: i64, last_modified: i64) -> bool {
    linked_at > 0 && last_modified > 0 && linked_at > last_modified
}

/// None means the matching page already cites this input. A missing trigger
/// stays a failed lookup so the caller can use its existing retry path.
async fn growth_sources(
    db: &MemoryDB,
    page: &crate::pages::Page,
    source_id: &str,
    content: &str,
    expected_version: Option<i64>,
) -> Result<Option<Vec<crate::citations::NumberedSource>>, WenlanError> {
    use crate::read_scope::ReadScope;
    let scope = match page.space.as_deref() {
        None | Some(crate::db::UNFILED_SPACE_ID) => ReadScope::Uncategorized,
        Some(space) => ReadScope::Space(space.to_owned()),
    };
    // The triggering source can be a folder document or a web page. The
    // scoped citation reader supports both as well as ordinary memories.
    let Some(trigger) = db
        .citation_source_metadata(&[source_id.to_owned()], &scope)
        .await?
        .pop()
    else {
        return Ok(Some(Vec::new()));
    };
    let evidence = db.get_page_evidence(&page.id).await?;
    let current =
        expected_version.map_or_else(|| trigger.content == content, |v| trigger.version == v);
    // Links have no generation stamp. A replacement may preserve an older
    // timestamp, so the link must postdate the first version of this input.
    let linked = |reasons: &[&str]| {
        current
            && trigger.version == 1
            && evidence.iter().any(|edge| {
                edge.source_kind == "memory"
                    && edge.locator.as_deref() == Some(source_id)
                    && edge
                        .link_reason
                        .as_deref()
                        .is_some_and(|r| reasons.contains(&r))
                    && source_already_cited(edge.linked_at, trigger.last_modified)
            })
    };
    if linked(&["distill", "re_distill", "page_growth"]) {
        return Ok(None);
    }

    // An attachment alone says nothing about what the author used. A later
    // edit can establish that by citing this exact, complete memory.
    if linked(&["steep_attach"]) && !page.citations.is_empty() {
        let Some(source) = db
            .citation_sources(&[source_id.to_owned()], &scope)
            .await?
            .pop()
            .flatten()
        else {
            return Ok(Some(Vec::new()));
        };
        let snapshot = &source.snapshot;
        if source.source_kind == "memory"
            && snapshot.source == "memory"
            && snapshot.source_id == source_id
            && snapshot.version == trigger.version
            && source.full_text == content
            && page.citations.iter().any(|c| {
                c.source_kind == "memory"
                    && c.locator == source_id
                    && c.shares_words()
                    && !c.historical
                    && !c.disproven
                    && c.cited_version == Some(snapshot.version)
                    && c.cited_digest.as_deref() == Some(snapshot.text_digest.as_str())
            })
            && crate::citations::citation_claim_groups(&page.content, &page.citations).is_some()
        {
            return Ok(None);
        }
    }

    // Keep prior references in the page's own source list. Only number the
    // inputs readable in this Space, in link order, with the trigger last.
    let locators: Vec<_> = evidence
        .into_iter()
        .filter(|edge| edge.source_kind == "memory")
        .filter_map(|edge| edge.locator)
        .filter(|s| s != source_id)
        .collect();
    // A hold or retirement can leave a historical link in place. Use
    // the same current-source checks as the trigger before building a prompt.
    let mut memories = db.citation_source_metadata(&locators, &scope).await?;
    memories.push(trigger);
    let ids: Vec<_> = memories.iter().map(|m| m.source_id.clone()).collect();
    let kinds = db.resolve_source_kinds(&ids).await?;
    let numbered = memories
        .into_iter()
        .enumerate()
        .map(|(index, memory)| crate::citations::NumberedSource {
            index: (index + 1) as u32,
            source_kind: kinds
                .get(&memory.source_id)
                .cloned()
                .unwrap_or_else(|| "memory".to_string()),
            locator: memory.source_id,
            text: memory.content.chars().take(800).collect(),
        })
        .collect();
    Ok(Some(numbered))
}

/// Check if new memory matches an existing page; if so, update it.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn grow_page(
    db: &MemoryDB,
    source_id: &str,
    content: &str,
    entity_id: Option<&str>,
    space: Option<&str>,
    llm: Option<&Arc<dyn LlmProvider>>,
    prompts: &PromptRegistry,
    growth_threshold: f64,
) -> Result<bool, WenlanError> {
    let llm = match llm {
        Some(l) if l.is_available() => l,
        _ => return Ok(false),
    };

    let target_space = Some(space.unwrap_or(crate::db::UNFILED_SPACE_ID));
    // Get memory embedding for similarity check
    let embeddings = db.generate_embeddings(&[content.to_string()])?;
    let mem_embedding = match embeddings.first() {
        Some(e) => e,
        None => return Ok(false),
    };

    let page = match db
        .find_page_to_grow_scoped(entity_id, mem_embedding, growth_threshold, target_space)
        .await?
    {
        Some(c) => c,
        None => return Ok(false),
    };
    pause_after_match(&page.id).await;
    let expected_source_revision = db.get_page_source_revision(&page.id).await?;
    // Reload after the counter read, same reasoning as
    // `run_page_growth_slice`: the match above can be arbitrarily stale (a
    // source detach can land in the match-to-counter-read window), and
    // `expected_source_revision` alone only fences the *write* below -- it
    // does not refresh `page` itself. A detach landing just before the
    // counter read would otherwise get baked back into the write.
    let Some(page) = db.get_page(&page.id).await? else {
        return Ok(false);
    };

    // Same recheck as `run_page_growth_slice`, same reason: the reload refreshes
    // the row but not the decision, and a page that stopped being a legal growth
    // target in the match-to-reload window must not reach the model.
    if db
        .find_page_to_grow_scoped(entity_id, mem_embedding, growth_threshold, target_space)
        .await?
        .is_none_or(|matched| matched.id != page.id)
    {
        return Ok(false);
    }

    // (a) Input hygiene — strip stale [N] markers from the current body before
    // it goes into the prompt (⚖ §4). The old markers pointed at a numbered
    // list that no longer exists once we rebuild it below.
    let clean_current = crate::citations::strip_markers(&page.content);

    // (b) Numbered source list = this page's memory-kind evidence (linked
    // order), with the triggering new memory appended last.
    let Some(numbered) = growth_sources(db, &page, source_id, content, None).await? else {
        return Ok(false);
    };
    if numbered
        .last()
        .is_none_or(|s| s.locator.as_str() != source_id)
    {
        // The triggering memory failed to resolve (or the list shifted) —
        // nothing to cite against.
        return Ok(false);
    }
    let numbered = pick_growth_sources(numbered, content);
    let existing_sources = &numbered[..numbered.len() - 1];

    // LLM: update page with new memory
    let user_prompt = format!(
        "## Current Concept\n{}\n\n## Numbered Sources\n{}\n\n## New Memory\n[{}] {}",
        clean_current,
        crate::citations::build_numbered_block(existing_sources),
        numbered.len(),
        content
    );

    let response = llm
        .generate(crate::llm_provider::LlmRequest {
            system_prompt: Some(prompts.update_page.clone()),
            user_prompt,
            max_tokens: PAGE_GROWTH_MAX_TOKENS,
            temperature: 0.1,
            label: Some("update_page".to_string()),
            timeout_secs: Some(PAGE_GROWTH_TIMEOUT_SECS),
        })
        .await
        .map_err(|e| WenlanError::Llm(format!("page growth LLM: {e}")))?;

    let updated = crate::llm_provider::strip_think_tags(&response);
    let updated = updated.trim();

    if updated.is_empty() {
        return Ok(false);
    }

    // (c) Verify [N] markers against the numbered sources; out-of-range
    // markers are stripped from the body before it is saved.
    let (updated_body, cites, stats) =
        crate::citations::process_citation_output(updated, &numbered);
    log::info!(
        "[grow_page] page '{}' citations: {}",
        page.title,
        stats.summary()
    );

    if stats.insufficient_support() {
        log::warn!(
            "[grow_page] citation verification failed for page {}: {}",
            page.id,
            stats.summary()
        );
        return Ok(false);
    }

    // Shrink-guard pre-check (T17): early-exit before calling update_page.
    // update_page has its own shrink-guard backstop, but this early-exit
    // preserves the Ok(false) contract (skipped-growth) rather than Err.
    // Matches the is_empty() early-return contract at line 572.
    if looks_cut_off(&updated_body) {
        log::warn!(
            "[grow_page] skipped growth for page {}: the rewrite stops mid-sentence",
            page.id
        );
        return Ok(false);
    }
    {
        let threshold = page_growth_shrink_threshold();
        let reference = page_growth_reference_len(db, &page).await;
        if !page_growth_keeps_enough(reference, &updated_body, threshold) {
            log::warn!(
                "[grow_page] shrink-guard skipped growth for page {}: new body ({} chars) < {}% of {} chars",
                page.id,
                updated_body.chars().count(),
                (threshold * 100.0) as u32,
                reference,
            );
            return Ok(false);
        }
    }

    // Update page with new content + add source memory
    let mut source_ids = page.source_memory_ids.clone();
    if !source_ids.contains(&source_id.to_string()) {
        source_ids.push(source_id.to_string());
    }
    let citations_json = serde_json::to_string(&cites).unwrap_or_else(|_| "[]".to_string());
    let write_result = crate::post_write::update_page_at_source_revision(
        db,
        &page.id,
        UpdatePageRequest {
            content: updated_body,
            source_memory_ids: source_ids,
            expected_version: None,
            caller_id: None,
            operation_id: None,
        },
        "page_growth",
        false,
        expected_source_revision,
        None,
        Some((citations_json, stats.summary())),
    )
    .await?;
    if write_result.gated || !write_result.wrote {
        return Ok(false);
    }

    // Log activity: attribute to the agent who authored the triggering memory.
    let agent = db
        .get_memory_source_agent(source_id)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| "system".to_string());
    let detail = format!("grew \"{}\"", page.title);
    let ids = vec![page.id.clone(), source_id.to_string()];
    if let Err(e) = db
        .log_agent_activity(&agent, "page_grow", &ids, None, &detail)
        .await
    {
        log::warn!("[post_ingest] log page_grow activity failed: {e}");
    }

    Ok(true)
}

async fn write_grown_page(
    db: &MemoryDB,
    source_id: &str,
    projection: &crate::export::knowledge::KnowledgeProjectionWrite,
) {
    match db.find_page_by_source_memory(source_id).await {
        Ok(Some(page)) => match projection.write_page_gated(db, &page).await {
            Ok(Some(path)) => log::info!("[post_ingest] wrote page to {path}"),
            // Debug, not info: past the cutover this is the steady state for
            // every provisional page, so at info it would be pure noise. It is
            // still worth a line -- a page that silently stops being projected
            // is exactly the thing someone will come looking for.
            Ok(None) => log::debug!(
                "[post_ingest] not projecting page {} — an automatic reader may not see it",
                page.id
            ),
            Err(e) => log::warn!("[post_ingest] knowledge write failed: {e}"),
        },
        Ok(None) => {}
        Err(e) => log::warn!("[post_ingest] page lookup for knowledge write failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// Helper to create an in-memory test database.
    async fn test_db() -> (MemoryDB, tempfile::TempDir) {
        let dir = tempfile::TempDir::new().unwrap();
        let db_path = dir.path().join("test.db");
        let db = MemoryDB::new(
            db_path.as_path(),
            std::sync::Arc::new(crate::events::NoopEmitter),
        )
        .await
        .unwrap();
        (db, dir)
    }

    /// Helper to build a minimal RawDocument for testing.
    fn make_doc(source_id: &str, content: &str) -> crate::sources::RawDocument {
        crate::sources::RawDocument {
            source: "memory".to_string(),
            source_id: source_id.to_string(),
            title: content.chars().take(40).collect(),
            summary: None,
            content: content.to_string(),
            url: None,
            last_modified: chrono::Utc::now().timestamp(),
            metadata: std::collections::HashMap::new(),
            memory_type: Some("fact".to_string()),
            space: None,
            source_agent: Some("test".to_string()),
            confidence: Some(0.7),
            confirmed: Some(false),
            stability: None,
            supersedes: None,
            pending_revision: false,
            entity_id: None,
            quality: None,
            importance: None,
            is_recap: false,
            enrichment_status: "raw".to_string(),
            supersede_mode: "hide".to_string(),
            structured_fields: None,
            retrieval_cue: None,
            source_text: None,
            content_hash: None,
        }
    }

    #[tokio::test]
    async fn test_auto_link_entity_no_entities() {
        let (db, _dir) = test_db().await;
        let tuning = crate::tuning::RefineryConfig::default();
        let linked = auto_link_entity(&db, "mem_test", "Some content about nothing", &tuning)
            .await
            .unwrap();
        assert!(!linked, "should not link when no entities exist");
    }

    #[tokio::test]
    async fn title_slice_commits_one_current_result() {
        let (db, _dir) = test_db().await;
        let content = "The ambient scheduler keeps enrichment invisible to users.";
        db.upsert_documents(vec![make_doc("mem_title_slice", content)])
            .await
            .unwrap();
        {
            let conn = db.test_primary_session().await;
            conn.execute(
                "UPDATE memories SET title=?1 WHERE source_id='mem_title_slice'",
                libsql::params![content],
            )
            .await
            .unwrap();
        }
        let llm: Arc<dyn LlmProvider> =
            Arc::new(crate::llm_provider::SequencedMockProvider::new(vec![
                "Invisible Ambient Enrichment",
            ]));

        let report = run_title_enrichment_slice(&db, &llm).await.unwrap();

        assert!(report.selected);
        assert!(report.committed);
        assert_eq!(report.llm_calls, 1);
        let detail = db
            .get_memory_detail("mem_title_slice")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(detail.title, "Invisible Ambient Enrichment");
        let receipt = db
            .get_enrichment_steps("mem_title_slice")
            .await
            .unwrap()
            .into_iter()
            .find(|step| step.step == "title_enrich")
            .expect("title receipt");
        assert_eq!(receipt.status, "ok");
        assert_eq!(receipt.input_version, Some(1));
    }

    #[tokio::test]
    async fn test_full_enrichment_pipeline() {
        let (db, _dir) = test_db().await;
        let doc = make_doc("mem_enrich_test", "The capital of France is Paris");
        db.upsert_documents(vec![doc]).await.unwrap();

        // Run enrichment — should complete without error
        run_post_ingest_enrichment(
            &db,
            "mem_enrich_test",
            "The capital of France is Paris",
            None,
            None,
            None,
            &crate::prompts::PromptRegistry::default(),
            &crate::tuning::RefineryConfig::default(),
            &crate::tuning::DistillationConfig::default(),
            None,
            None, // precomputed_kg
        )
        .await
        .unwrap();

        // Verify enrichment_summary is derived from per-step outcomes
        let summary = db.get_enrichment_summary("mem_enrich_test").await.unwrap();
        assert_eq!(summary, "enriched");
    }

    #[tokio::test]
    async fn test_enrichment_records_per_step_outcomes() {
        let (db, _dir) = test_db().await;
        let doc = make_doc("mem_step_record", "The capital of France is Paris");
        db.upsert_documents(vec![doc]).await.unwrap();

        run_post_ingest_enrichment(
            &db,
            "mem_step_record",
            "The capital of France is Paris",
            None,
            None,
            None,
            &crate::prompts::PromptRegistry::default(),
            &crate::tuning::RefineryConfig::default(),
            &crate::tuning::DistillationConfig::default(),
            None,
            None, // precomputed_kg
        )
        .await
        .unwrap();

        let steps = db.get_enrichment_steps("mem_step_record").await.unwrap();
        assert!(!steps.is_empty(), "should have recorded enrichment steps");

        // No provider is deferred work, not a terminal successful skip. Leaving
        // the step absent lets the ambient entity lane pick it up later.
        assert!(
            steps.iter().all(|s| s.step != "entity_extract"),
            "no-provider entity extraction must remain ambient backlog"
        );
        assert!(
            steps
                .iter()
                .all(|step| step.step != "entity_suggestion" && step.step != "page_contradiction"),
            "obsolete stub/heuristic stages must not emit receipts"
        );

        // title_enrich should be skipped (no LLM)
        let title = steps.iter().find(|s| s.step == "title_enrich").unwrap();
        assert_eq!(title.status, "skipped");

        // page_growth should be skipped (no LLM)
        let growth = steps.iter().find(|s| s.step == "page_growth").unwrap();
        assert_eq!(growth.status, "skipped");

        // Summary should be enriched (no failures)
        let summary = db.get_enrichment_summary("mem_step_record").await.unwrap();
        assert_eq!(summary, "enriched");
    }

    /// Regression guard for time-windowed store-time entity-extraction batching.
    ///
    /// `post_ingest::run_post_ingest_enrichment` at lines 62–134 looks for
    /// other recent same-agent memories lacking an `entity_id` and — if the
    /// batch size is >1 — runs one combined entity-extraction LLM call
    /// across all of them, then links the resulting entity to every batch
    /// member. This lets 10 `mcp__origin__remember` calls from the same
    /// agent coalesce into fewer LLM invocations instead of 10 isolated
    /// ones.
    ///
    /// The primitive under test is `MemoryDB::find_recent_batch` at
    /// `db.rs:6786`, which filters by:
    ///   - source = 'memory' AND chunk_index = 0
    ///   - source_agent = <agent>
    ///   - entity_id IS NULL
    ///   - last_modified > now - window_secs
    ///
    /// This test seeds three memories from the same agent through the
    /// normal `upsert_documents` path (so chunking + FTS triggers fire
    /// exactly as in production) and asserts they all show up in the
    /// batch window. Then it confirms that filling in an `entity_id` on
    /// one of them causes it to drop out of the batch — matching the
    /// real-world pattern where a prior enrichment pass has already
    /// linked the memory, so it shouldn't be redundantly re-extracted.
    ///
    /// NOTE: this test requires the FastEmbed model cache. In offline /
    /// cert-failing environments `test_db()` will fail at init — skip at
    /// the harness level, not by gating this test, since the blocker is
    /// shared with ~240 other tests in the crate.
    #[tokio::test]
    async fn find_recent_batch_collects_same_agent_memories_without_entity_id() {
        let (db, _dir) = test_db().await;
        let agent = "mcp-batch-test";
        let mut doc_a = make_doc(
            "mem_batch_a",
            "Alice joined the research team this quarter.",
        );
        doc_a.source_agent = Some(agent.to_string());
        let mut doc_b = make_doc(
            "mem_batch_b",
            "Alice presented the eval results at standup.",
        );
        doc_b.source_agent = Some(agent.to_string());
        let mut doc_c = make_doc("mem_batch_c", "Alice is migrating the daemon to axum 0.8.");
        doc_c.source_agent = Some(agent.to_string());
        db.upsert_documents(vec![doc_a, doc_b, doc_c])
            .await
            .unwrap();

        let window_secs = 600; // 10 min — generous, covers any test timing jitter
        let batch = db
            .find_recent_batch(agent, window_secs, None)
            .await
            .unwrap();
        let ids: Vec<String> = batch.iter().map(|(id, _)| id.clone()).collect();
        assert!(ids.contains(&"mem_batch_a".to_string()));
        assert!(ids.contains(&"mem_batch_b".to_string()));
        assert!(ids.contains(&"mem_batch_c".to_string()));
        assert_eq!(
            batch.len(),
            3,
            "all three same-agent memories must be in the batch window, got: {ids:?}"
        );

        // Flip one memory's entity_id — simulate a prior enrichment pass
        // that already linked it. find_recent_batch must drop it so the
        // next extraction doesn't re-process it. UX-GRAPH-8: only a shown
        // (active) topic becomes a memory's main topic, so seed its page.
        db.test_seed_entity_shadow_page(crate::db::TestEntity::new(
            "entity_alice",
            "Alice",
            "person",
        ))
        .await
        .unwrap();
        db.update_memory_entity_id("mem_batch_b", "entity_alice")
            .await
            .unwrap();
        let batch_after = db
            .find_recent_batch(agent, window_secs, None)
            .await
            .unwrap();
        let ids_after: Vec<String> = batch_after.iter().map(|(id, _)| id.clone()).collect();
        assert!(
            !ids_after.contains(&"mem_batch_b".to_string()),
            "memories with a linked entity_id must be filtered out, got: {ids_after:?}"
        );
        assert_eq!(
            batch_after.len(),
            2,
            "batch should shrink by exactly one after linking one entity"
        );
    }

    /// Second regression guard: agent isolation. Two agents storing at the
    /// same time should each see their own batch; one agent's memories
    /// must never leak into the other's extraction window.
    #[tokio::test]
    async fn find_recent_batch_isolates_by_source_agent() {
        let (db, _dir) = test_db().await;
        let mut doc_claude = make_doc("mem_iso_claude", "Claude Code scaffolded the plugin.");
        doc_claude.source_agent = Some("claude-code".to_string());
        let mut doc_cursor = make_doc("mem_iso_cursor", "Cursor produced a diff for the hook.");
        doc_cursor.source_agent = Some("cursor".to_string());
        db.upsert_documents(vec![doc_claude, doc_cursor])
            .await
            .unwrap();

        let claude_batch = db
            .find_recent_batch("claude-code", 600, None)
            .await
            .unwrap();
        let cursor_batch = db.find_recent_batch("cursor", 600, None).await.unwrap();
        let claude_ids: Vec<String> = claude_batch.iter().map(|(id, _)| id.clone()).collect();
        let cursor_ids: Vec<String> = cursor_batch.iter().map(|(id, _)| id.clone()).collect();

        assert_eq!(claude_ids, vec!["mem_iso_claude"]);
        assert_eq!(cursor_ids, vec!["mem_iso_cursor"]);
    }

    #[tokio::test]
    async fn find_recent_batch_never_mixes_persisted_spaces() {
        let (db, _dir) = test_db().await;
        db.create_space("work", None, false).await.unwrap();
        db.create_space("personal", None, false).await.unwrap();

        let agent = "space-partition-test";
        let mut work_a = make_doc("mem_space_work_a", "Work Space batch item A.");
        work_a.source_agent = Some(agent.to_string());
        work_a.space = Some("work".to_string());
        let mut work_b = make_doc("mem_space_work_b", "Work Space batch item B.");
        work_b.source_agent = Some(agent.to_string());
        work_b.space = Some("work".to_string());
        let mut personal = make_doc("mem_space_personal", "Personal Space batch item.");
        personal.source_agent = Some(agent.to_string());
        personal.space = Some("personal".to_string());
        let mut uncategorized =
            make_doc("mem_space_uncategorized", "Uncategorized Space batch item.");
        uncategorized.source_agent = Some(agent.to_string());

        db.upsert_documents(vec![work_a, work_b, personal, uncategorized])
            .await
            .unwrap();

        let work_batch = db
            .find_recent_batch(agent, 600, Some("work"))
            .await
            .unwrap();
        let work_ids: Vec<&str> = work_batch.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            work_ids,
            vec!["mem_space_work_a", "mem_space_work_b"],
            "derived extraction must stay inside the persisted work Space"
        );

        let uncategorized_batch = db.find_recent_batch(agent, 600, None).await.unwrap();
        let uncategorized_ids: Vec<&str> = uncategorized_batch
            .iter()
            .map(|(id, _)| id.as_str())
            .collect();
        assert_eq!(uncategorized_ids, vec!["mem_space_uncategorized"]);
    }

    // ---- M3g Important-1: batch span base must be the anchor's own content ----

    /// A CannedLlmProvider that always returns one Alice-works_on-Acme
    /// relation carrying `quote` as its span, keyed on the
    /// extract_knowledge_graph prompt (same pattern as `canned_alice` in
    /// `kg/entity_extraction.rs`).
    fn canned_relation_with_span(
        quote: &str,
    ) -> (
        crate::prompts::PromptRegistry,
        std::sync::Arc<dyn crate::llm_provider::LlmProvider>,
    ) {
        use crate::llm_provider::CannedLlmProvider;
        let prompts = crate::prompts::PromptRegistry::default();
        let key_fragment: String = prompts.extract_knowledge_graph.chars().take(30).collect();
        let kg_json = serde_json::json!([{
            "entities": [{"name": "Alice", "type": "person"}, {"name": "Acme", "type": "org"}],
            "observations": [],
            "relations": [{"from": "Alice", "to": "Acme", "type": "works_on", "span": quote}]
        }])
        .to_string();
        let canned: std::sync::Arc<dyn crate::llm_provider::LlmProvider> =
            std::sync::Arc::new(CannedLlmProvider::new("DEFAULT").with(key_fragment, kg_json));
        (prompts, canned)
    }

    /// Fetch the `relates` edge payload between two entities by name.
    async fn relates_payload_between(
        db: &MemoryDB,
        from_name: &str,
        to_name: &str,
    ) -> Option<String> {
        let conn = db.test_primary_session().await;
        let mut rows = conn
            .query(
                "SELECT e.payload FROM edges e \
                 JOIN entity_page_map fm ON fm.entity_id = e.src_id \
                 JOIN pages fp ON fp.id = fm.page_id \
                     AND fp.kind = 'entity' AND fp.status = 'active' \
                 JOIN entity_page_map tm ON tm.entity_id = e.dst_id \
                 JOIN pages tp ON tp.id = tm.page_id \
                     AND tp.kind = 'entity' AND tp.status = 'active' \
                 WHERE e.edge_type = 'relates' AND fp.title = ?1 AND tp.title = ?2",
                libsql::params![from_name, to_name],
            )
            .await
            .unwrap();
        rows.next()
            .await
            .unwrap()
            .and_then(|row| row.get::<Option<String>>(0).unwrap_or(None))
    }

    /// A quote that is real text from the combined batch blob but belongs to
    /// the non-anchor window member must be dropped entirely, never located
    /// against the blob and never left as a null-offset placeholder.
    #[tokio::test]
    async fn batch_extraction_span_not_in_anchor_is_dropped() {
        let (db, _dir) = test_db().await;
        let anchor_content = "Alice joined Acme in 2020.";
        let other_content = "Bob left Beta Corp last year.";
        db.upsert_documents(vec![
            make_doc("mem_batch_anchor", anchor_content),
            make_doc("mem_batch_other", other_content),
        ])
        .await
        .unwrap();

        let (prompts, canned) = canned_relation_with_span("Bob left Beta Corp");

        run_post_ingest_enrichment(
            &db,
            "mem_batch_anchor",
            anchor_content,
            None,
            None,
            Some(&canned),
            &prompts,
            &crate::tuning::RefineryConfig::default(),
            &crate::tuning::DistillationConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();

        let payload = relates_payload_between(&db, "Alice", "Acme").await.expect(
            "payload must be written -- model_version/prompt_version are always Some on this path",
        );
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert!(
            payload["span"].is_null(),
            "a quote that only locates in a non-anchor batch member must be dropped entirely, got {payload}"
        );
    }

    /// A quote that is genuinely the anchor's own text must locate with
    /// correct anchor-based char offsets, exactly as the single-memory path
    /// already does.
    #[tokio::test]
    async fn batch_extraction_span_in_anchor_locates_with_anchor_offsets() {
        let (db, _dir) = test_db().await;
        let anchor_content = "Alice joined Acme in 2020.";
        let other_content = "Bob left Beta Corp last year.";
        db.upsert_documents(vec![
            make_doc("mem_batch_anchor", anchor_content),
            make_doc("mem_batch_other", other_content),
        ])
        .await
        .unwrap();

        let quote = "Alice joined Acme";
        let (prompts, canned) = canned_relation_with_span(quote);

        run_post_ingest_enrichment(
            &db,
            "mem_batch_anchor",
            anchor_content,
            None,
            None,
            Some(&canned),
            &prompts,
            &crate::tuning::RefineryConfig::default(),
            &crate::tuning::DistillationConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();

        let payload = relates_payload_between(&db, "Alice", "Acme")
            .await
            .expect("payload must be written");
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(payload["span"]["quote"], serde_json::json!(quote));
        assert_eq!(payload["span"]["char_start"], serde_json::json!(0));
        assert_eq!(
            payload["span"]["char_end"],
            serde_json::json!(quote.chars().count())
        );
    }

    #[tokio::test]
    async fn test_enrichment_honesty_end_to_end() {
        let (db, _dir) = test_db().await;

        // Store memory A -- full enrichment (no LLM, so LLM steps get skipped)
        let doc_a = make_doc("mem_honest_a", "The Eiffel Tower is in Paris");
        db.upsert_documents(vec![doc_a]).await.unwrap();
        run_post_ingest_enrichment(
            &db,
            "mem_honest_a",
            "The Eiffel Tower is in Paris",
            None,
            None,
            None,
            &crate::prompts::PromptRegistry::default(),
            &crate::tuning::RefineryConfig::default(),
            &crate::tuning::DistillationConfig::default(),
            None,
            None, // precomputed_kg
        )
        .await
        .unwrap();

        // Summary should be enriched (all non-LLM steps ok, LLM steps skipped)
        let summary_a = db.get_enrichment_summary("mem_honest_a").await.unwrap();
        assert_eq!(summary_a, "enriched");

        // list_memories should show enriched
        let items = db.list_memories(None, None, None, None, 10).await.unwrap();
        let item_a = items
            .iter()
            .find(|i| i.source_id == "mem_honest_a")
            .unwrap();
        assert_eq!(item_a.enrichment_status, "enriched");

        // Store memory B -- no enrichment run yet
        let doc_b = make_doc("mem_honest_b", "Tokyo is the capital of Japan");
        db.upsert_documents(vec![doc_b]).await.unwrap();

        // Should be raw (no steps recorded)
        let summary_b = db.get_enrichment_summary("mem_honest_b").await.unwrap();
        assert_eq!(summary_b, "raw");

        let items = db.list_memories(None, None, None, None, 10).await.unwrap();
        let item_b = items
            .iter()
            .find(|i| i.source_id == "mem_honest_b")
            .unwrap();
        assert_eq!(item_b.enrichment_status, "raw");
    }

    /// TDD gate for Task 1.2 — precomputed_kg parameter.
    ///
    /// DB-A: run_post_ingest_enrichment with precomputed_kg = None (canned LLM called for extract).
    /// DB-B: run_post_ingest_enrichment with precomputed_kg = Some(kg) (precomputed KG passed in;
    ///        LLM must NOT be called for extract on this arm).
    ///
    /// Asserts: both link source_id to an entity with the same name, and both record
    /// entity_extract = "ok".
    #[tokio::test]
    async fn precomputed_kg_matches_inline_extract() {
        use crate::llm_provider::{CannedLlmProvider, LlmProvider};
        use std::sync::Arc;

        let prompts = crate::prompts::PromptRegistry::default();

        // Build a CannedLlmProvider that returns a KG with "Alice" as entity.
        // Key = first 30 chars of the extract_knowledge_graph prompt (matches the `sys.contains(key)` check).
        let key_fragment: String = prompts.extract_knowledge_graph.chars().take(30).collect();
        let kg_json =
            r#"[{"entities":[{"name":"Alice","type":"person"}],"observations":[],"relations":[]}]"#;
        let canned: Arc<dyn LlmProvider> =
            Arc::new(CannedLlmProvider::new("DEFAULT").with(key_fragment.clone(), kg_json));

        // Pre-compute the KG using extract_kg (pure, no DB).
        let precomputed = crate::refinery::extract_kg(&canned, &prompts, "Alice joined Acme")
            .await
            .expect("extract_kg failed in test setup");
        assert!(
            !precomputed.is_empty(),
            "precomputed KG must be non-empty for a useful test"
        );

        // ----- DB-A: None arm (inline LLM extract) -----
        let (db_a, _dir_a) = test_db().await;
        let doc_a = make_doc("mem_pkg_a", "Alice joined Acme");
        db_a.upsert_documents(vec![doc_a]).await.unwrap();
        let canned_a: Arc<dyn LlmProvider> =
            Arc::new(CannedLlmProvider::new("DEFAULT").with(key_fragment.clone(), kg_json));
        run_post_ingest_enrichment(
            &db_a,
            "mem_pkg_a",
            "Alice joined Acme",
            None,
            None,
            Some(&canned_a),
            &prompts,
            &crate::tuning::RefineryConfig::default(),
            &crate::tuning::DistillationConfig::default(),
            None,
            None, // precomputed_kg = None
        )
        .await
        .unwrap();

        // ----- DB-B: Some(kg) arm (precomputed KG, LLM should NOT be called for extract) -----
        let (db_b, _dir_b) = test_db().await;
        let doc_b = make_doc("mem_pkg_b", "Alice joined Acme");
        db_b.upsert_documents(vec![doc_b]).await.unwrap();
        // Use a CannedLlmProvider that returns DEFAULT (no entities) — if extract_kg is mistakenly
        // called on the B arm, it would extract nothing and the test would fail.
        let canned_b_no_extract: Arc<dyn LlmProvider> = Arc::new(CannedLlmProvider::new("[]"));
        run_post_ingest_enrichment(
            &db_b,
            "mem_pkg_b",
            "Alice joined Acme",
            None,
            None,
            Some(&canned_b_no_extract),
            &prompts,
            &crate::tuning::RefineryConfig::default(),
            &crate::tuning::DistillationConfig::default(),
            None,
            Some(precomputed), // precomputed_kg = Some(kg)
        )
        .await
        .unwrap();

        // Both arms must record entity_extract = "ok"
        let steps_a = db_a.get_enrichment_steps("mem_pkg_a").await.unwrap();
        let extract_a = steps_a
            .iter()
            .find(|s| s.step == "entity_extract")
            .expect("entity_extract step missing on arm A");
        assert_eq!(
            extract_a.status, "ok",
            "arm A entity_extract status must be ok"
        );

        let steps_b = db_b.get_enrichment_steps("mem_pkg_b").await.unwrap();
        let extract_b = steps_b
            .iter()
            .find(|s| s.step == "entity_extract")
            .expect("entity_extract step missing on arm B");
        assert_eq!(
            extract_b.status, "ok",
            "arm B entity_extract status must be ok"
        );

        // Both arms must link source_id to an entity, and that entity must be "Alice"
        let eid_a = db_a
            .get_memory_entity_id("mem_pkg_a")
            .await
            .unwrap()
            .expect("arm A must have an entity_id");
        let eid_b = db_b
            .get_memory_entity_id("mem_pkg_b")
            .await
            .unwrap()
            .expect("arm B must have an entity_id");

        // Verify entity name for each arm
        let (name_a, _) = db_a
            .get_entity_name_type(&eid_a)
            .await
            .unwrap()
            .expect("entity from arm A not found");
        assert_eq!(
            name_a, "Alice",
            "arm A entity name must be Alice, got: {name_a}"
        );

        let (name_b, _) = db_b
            .get_entity_name_type(&eid_b)
            .await
            .unwrap()
            .expect("entity from arm B not found");
        assert_eq!(
            name_b, "Alice",
            "arm B entity name must be Alice, got: {name_b}"
        );
    }

    // ── grow_page (Task 6: citation-numbered growth path) ──────────────────

    /// Stub LLM provider that captures the exact prompt it received, so
    /// tests can assert on input hygiene (e.g. that a stale marker never
    /// reached the LLM) as well as the fixed output it returns.
    struct CapturingStubProvider {
        response: String,
        captured_prompt: std::sync::Mutex<Option<String>>,
    }

    #[async_trait::async_trait]
    impl LlmProvider for CapturingStubProvider {
        async fn generate(
            &self,
            request: crate::llm_provider::LlmRequest,
        ) -> Result<String, crate::llm_provider::LlmError> {
            *self.captured_prompt.lock().unwrap() = Some(request.user_prompt.clone());
            Ok(self.response.clone())
        }
        fn is_available(&self) -> bool {
            true
        }
        fn name(&self) -> &str {
            "capturing-stub"
        }
        fn backend(&self) -> crate::llm_provider::LlmBackend {
            crate::llm_provider::LlmBackend::OnDevice
        }
    }

    enum GrowthMutation {
        None,
        Memory { source_id: String },
        Page { page_id: String, source_id: String },
    }

    struct MutatingGrowthProvider {
        db: Arc<MemoryDB>,
        response: String,
        mutation: GrowthMutation,
        calls: std::sync::atomic::AtomicUsize,
    }

    #[async_trait::async_trait]
    impl LlmProvider for MutatingGrowthProvider {
        async fn generate(
            &self,
            _request: crate::llm_provider::LlmRequest,
        ) -> Result<String, crate::llm_provider::LlmError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.mutation {
                GrowthMutation::None => {}
                GrowthMutation::Memory { source_id } => {
                    self.db
                        .apply_memory_update(
                            source_id,
                            Some("newer memory content won the race"),
                            None,
                            false,
                            None,
                            None,
                        )
                        .await
                        .unwrap();
                }
                GrowthMutation::Page { page_id, source_id } => {
                    let page = self.db.get_page(page_id).await.unwrap().unwrap();
                    assert!(self
                        .db
                        .try_update_page_content_with_changelog_at_version(
                            page_id,
                            "human edit won the race",
                            &[source_id.as_str()],
                            "fs_edit",
                            "[]",
                            None,
                            page.version,
                            None,
                        )
                        .await
                        .unwrap());
                }
            }
            Ok(self.response.clone())
        }

        fn is_available(&self) -> bool {
            true
        }

        fn name(&self) -> &str {
            "mutating-growth"
        }

        fn backend(&self) -> crate::llm_provider::LlmBackend {
            crate::llm_provider::LlmBackend::OnDevice
        }
    }

    async fn seed_page_growth_memory(
        db: &MemoryDB,
        source_id: &str,
        content: &str,
        entity_id: Option<&str>,
        space: Option<&str>,
    ) {
        let mut doc = make_doc(source_id, content);
        doc.entity_id = entity_id.map(str::to_string);
        doc.space = space.map(str::to_string);
        db.upsert_documents(vec![doc]).await.unwrap();
        assert!(db
            .record_enrichment_step_at_version(source_id, "entity_extract", "ok", None, 1,)
            .await
            .unwrap());
    }

    async fn insert_growth_page(
        db: &MemoryDB,
        id: &str,
        entity_id: &str,
        scope: &str,
        content: &str,
    ) {
        db.insert_page_with_kind(
            id,
            id,
            None,
            content,
            Some(entity_id),
            Some(scope),
            &[],
            &chrono::Utc::now().to_rfc3339(),
            "research",
            "confirmed",
            Some(scope),
            None,
        )
        .await
        .unwrap();
    }

    #[test]
    fn already_cited_requires_strict_positive_timestamps() {
        assert!(source_already_cited(101, 100));
        assert!(!source_already_cited(100, 100));
        assert!(!source_already_cited(99, 100));
        assert!(!source_already_cited(0, 100));
        assert!(!source_already_cited(101, 0));
        assert!(!source_already_cited(101, -1));
    }

    #[tokio::test]
    async fn growth_attachment_needs_current_verified_citation() {
        let (db, _dir) = test_db().await;
        let entity = db
            .create_entity("Growth", "Topic", Some("work"))
            .await
            .unwrap();
        let id = "attached";
        let text = "Check the time zone on every date.";
        let mut doc = make_doc(id, text);
        doc.entity_id = Some(entity.clone());
        doc.space = Some("work".into());
        doc.last_modified = 1_000;
        db.upsert_documents(vec![doc]).await.unwrap();
        insert_growth_page(&db, "page", &entity, "work", text).await;
        db.link_page_source("page", id, "steep_attach")
            .await
            .unwrap();

        let mut page = db.get_page("page").await.unwrap().unwrap();
        assert!(growth_sources(&db, &page, id, text, Some(1))
            .await
            .unwrap()
            .is_some());
        let scope = crate::read_scope::ReadScope::Space("work".into());
        let checked = crate::citations::check_write_citations(
            &db,
            &format!("{text} [1]"),
            &[id.to_owned()],
            &scope,
        )
        .await
        .unwrap()
        .unwrap();
        let crate::citations::WriteCitations::Checked {
            body,
            citations_json,
            ..
        } = checked
        else {
            panic!("the edit must have a citation");
        };
        page.content = body;
        page.citations = serde_json::from_str(&citations_json).unwrap();
        assert!(page.citations[0].shares_words());
        assert!(growth_sources(&db, &page, id, text, Some(1))
            .await
            .unwrap()
            .is_none());
        assert!(growth_sources(&db, &page, id, text, None)
            .await
            .unwrap()
            .is_none());

        let cited = page.citations[0].clone();
        page.citations[0].historical = true;
        assert!(growth_sources(&db, &page, id, text, Some(1))
            .await
            .unwrap()
            .is_some());
        page.citations[0] = cited;
        page.citations[0].cited_digest = Some("stale".into());
        assert!(growth_sources(&db, &page, id, text, Some(1))
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn page_growth_uses_only_new_and_current_evidence() {
        let (db, _dir) = test_db().await;
        let entity = db
            .create_entity("Growth", "Topic", Some("work"))
            .await
            .unwrap();
        let page_id = "growth-check";
        insert_growth_page(&db, page_id, &entity, "work", "Checked prose.").await;
        let prior = "prior";
        let original = "already incorporated";
        let mut doc = make_doc(prior, original);
        doc.entity_id = Some(entity.clone());
        doc.space = Some("work".into());
        doc.last_modified = 1_000;
        db.upsert_documents(vec![doc]).await.unwrap();
        db.record_enrichment_step_at_version(prior, "entity_extract", "ok", None, 1)
            .await
            .unwrap();
        db.link_page_source(page_id, prior, "distill")
            .await
            .unwrap();
        let prompts = PromptRegistry::default();
        let stub = Arc::new(CapturingStubProvider {
            response: "Checked prose. Fresh work evidence.[2]".into(),
            captured_prompt: std::sync::Mutex::new(None),
        });
        let llm: Arc<dyn LlmProvider> = stub.clone();

        // A delayed job can arrive after distillation included the same source.
        let before = db.get_page(page_id).await.unwrap().unwrap();
        let revision = db.get_page_source_revision(page_id).await.unwrap();
        let report = run_page_growth_slice(&db, &llm, &prompts, -1.0, None)
            .await
            .unwrap();
        assert!(report.terminal_no_match && report.committed);
        assert_eq!(report.llm_calls, 0);
        assert!(!grow_page(
            &db,
            prior,
            original,
            Some(&entity),
            Some("work"),
            Some(&llm),
            &prompts,
            -1.0
        )
        .await
        .unwrap());
        assert!(stub.captured_prompt.lock().unwrap().is_none());
        let after = db.get_page(page_id).await.unwrap().unwrap();
        assert_eq!(
            (after.version, after.content),
            (before.version, before.content)
        );
        assert_eq!(after.source_memory_ids, before.source_memory_ids);
        assert_eq!(
            db.get_page_source_revision(page_id).await.unwrap(),
            revision
        );

        // Neither a reference to another Space nor a held point is current evidence.
        for (id, space) in [("outside", "personal"), ("held", "work")] {
            seed_page_growth_memory(&db, id, "unusable evidence", Some(&entity), Some(space)).await;
            db.link_page_source(page_id, id, "distill").await.unwrap();
            if id == "held" {
                db.hold_memory(id, "conflict", 100).await.unwrap();
            }
            let version = db.get_memory_detail(id).await.unwrap().unwrap().version;
            assert!(db
                .record_enrichment_step_at_version(id, "page_growth", "ok", None, version)
                .await
                .unwrap());
        }
        let mut expected = db
            .get_page(page_id)
            .await
            .unwrap()
            .unwrap()
            .source_memory_ids;
        assert!(expected.iter().any(|s| s == "held") && expected.iter().any(|s| s == "outside"));
        seed_page_growth_memory(
            &db,
            "added",
            "fresh work evidence",
            Some(&entity),
            Some("work"),
        )
        .await;
        let report = run_page_growth_slice(&db, &llm, &prompts, -1.0, None)
            .await
            .unwrap();
        assert!(report.committed && report.matched);
        assert_eq!(report.llm_calls, 1);
        let prompt = stub.captured_prompt.lock().unwrap().clone().unwrap();
        assert!(!prompt.contains("unusable evidence"), "{prompt}");
        assert!(prompt.contains("[1] already incorporated"), "{prompt}");
        assert!(
            prompt.contains("## New Memory\n[2] fresh work evidence"),
            "{prompt}"
        );
        expected.push("added".into());
        let page = db.get_page(page_id).await.unwrap().unwrap();
        assert_eq!(page.source_memory_ids, expected);

        // An import can preserve the old timestamp while replacing the text.
        let mut revised = make_doc(prior, "Revised work evidence.");
        revised.entity_id = Some(entity);
        revised.space = Some("work".into());
        revised.last_modified = 1_000;
        db.upsert_documents(vec![revised]).await.unwrap();
        assert!(db
            .record_enrichment_step_at_version(prior, "entity_extract", "ok", None, 2)
            .await
            .unwrap());
        let report = run_page_growth_slice(&db, &llm, &prompts, -1.0, None)
            .await
            .unwrap();
        assert!(report.matched && !report.terminal_no_match);
        assert_eq!(report.llm_calls, 1);
        let prompt = stub.captured_prompt.lock().unwrap().clone().unwrap();
        assert!(
            prompt.contains("## New Memory\n[2] Revised work evidence."),
            "{prompt}"
        );
    }

    #[tokio::test]
    async fn growth_checks_citation_support_in_both_paths() {
        let supported = "New evidence for the ambient page";
        let unsupported = "Unrelated invented claim";
        let cases = [
            (format!("{unsupported}.[1]"), false),
            ("A claim with no citation marker.".to_string(), false),
            (
                format!("{supported}.[1]\n\n{unsupported}.[1]\n\nAnother invented claim.[1]"),
                false,
            ),
            (format!("{supported}.[1]\n\n{unsupported}.[1]"), true),
        ];
        for legacy in [false, true] {
            for (response, accepted) in &cases {
                let (db, _dir) = test_db().await;
                let entity = db
                    .create_entity("Citation Gate", "Topic", Some("work"))
                    .await
                    .unwrap();
                insert_growth_page(&db, "citation-gate-page", &entity, "work", "Original page.")
                    .await;
                seed_page_growth_memory(
                    &db,
                    "citation-gate-memory",
                    supported,
                    Some(&entity),
                    Some("work"),
                )
                .await;
                let before = db.get_page("citation-gate-page").await.unwrap().unwrap();
                let llm: Arc<dyn LlmProvider> = Arc::new(CapturingStubProvider {
                    response: response.clone(),
                    captured_prompt: std::sync::Mutex::new(None),
                });
                if legacy {
                    let grew = grow_page(
                        &db,
                        "citation-gate-memory",
                        supported,
                        Some(&entity),
                        Some("work"),
                        Some(&llm),
                        &PromptRegistry::default(),
                        -1.0,
                    )
                    .await
                    .unwrap();
                    assert_eq!(grew, *accepted);
                } else {
                    let report =
                        run_page_growth_slice(&db, &llm, &PromptRegistry::default(), -1.0, None)
                            .await
                            .unwrap();
                    assert!(report.selected && report.matched && report.committed);
                    assert_eq!(report.llm_calls, 1);
                    let receipt = db
                        .get_enrichment_steps("citation-gate-memory")
                        .await
                        .unwrap()
                        .into_iter()
                        .find(|step| step.step == "page_growth")
                        .expect("page growth receipt");
                    assert_eq!(receipt.status, if *accepted { "ok" } else { "needs_retry" });
                    assert_eq!(receipt.input_version, Some(1));
                }
                let after = db.get_page("citation-gate-page").await.unwrap().unwrap();
                if *accepted {
                    assert_eq!(&after.content, response);
                    assert!(after
                        .source_memory_ids
                        .contains(&"citation-gate-memory".to_string()));
                    assert_eq!(
                        after.citations.iter().filter(|c| c.shares_words()).count(),
                        1
                    );
                    assert_eq!(
                        after
                            .citations
                            .iter()
                            .filter(|c| c.status == "unverified")
                            .count(),
                        1
                    );
                } else {
                    assert_eq!(
                        (after.version, after.content, after.source_memory_ids),
                        (before.version, before.content, before.source_memory_ids),
                        "legacy={legacy}, response={response}"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn page_growth_slice_commits_one_current_result() {
        let (db, _dir) = test_db().await;
        let db = Arc::new(db);
        let entity_id = db
            .create_entity("Ambient Growth", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "ambient-growth-page",
            &entity_id,
            "work",
            "existing machine-owned page body",
        )
        .await;
        seed_page_growth_memory(
            &db,
            "ambient-growth-memory",
            "new evidence for the ambient page",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        db.set_page_review_status("ambient-growth-page", "unconfirmed")
            .await
            .unwrap();
        let embedding = db
            .generate_embeddings(&["new evidence for the ambient page".to_string()])
            .unwrap()
            .remove(0);
        assert_eq!(
            db.find_matching_page_scoped(Some(&entity_id), &embedding, 2.0, Some("work"), false)
                .await
                .unwrap()
                .map(|page| page.id),
            Some("ambient-growth-page".to_string()),
            "dedup matches an unconfirmed page like growth does"
        );
        let provider = Arc::new(MutatingGrowthProvider {
            db: db.clone(),
            response: "existing machine-owned page body. New evidence.[1]".to_string(),
            mutation: GrowthMutation::None,
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let llm: Arc<dyn LlmProvider> = provider.clone();

        let report = run_page_growth_slice(&db, &llm, &PromptRegistry::default(), -1.0, None)
            .await
            .unwrap();

        assert!(report.selected);
        assert!(report.matched);
        assert!(report.committed);
        assert_eq!(report.llm_calls, 1);
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
        let page = db.get_page("ambient-growth-page").await.unwrap().unwrap();
        assert!(page
            .source_memory_ids
            .contains(&"ambient-growth-memory".to_string()));
        let receipt = db
            .get_enrichment_steps("ambient-growth-memory")
            .await
            .unwrap()
            .into_iter()
            .find(|step| step.step == "page_growth")
            .expect("page growth receipt");
        assert_eq!(receipt.status, "ok");
        assert_eq!(receipt.input_version, Some(1));
    }

    #[tokio::test]
    async fn page_growth_write_fence_defers_without_consuming_source() {
        let (db, _dir) = test_db().await;
        let db = Arc::new(db);
        let entity_id = db
            .create_entity("Deferred Growth", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "deferred-page",
            &entity_id,
            "work",
            "existing machine-owned page body",
        )
        .await;
        seed_page_growth_memory(
            &db,
            "deferred-memory",
            "new evidence for the ambient page",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        let provider = Arc::new(MutatingGrowthProvider {
            db: db.clone(),
            response: "existing machine-owned page body. New evidence.[1]".to_string(),
            mutation: GrowthMutation::None,
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let llm: Arc<dyn LlmProvider> = provider.clone();
        let lease = db.begin_cutover().await.unwrap();
        let deferred = run_page_growth_slice(&db, &llm, &PromptRegistry::default(), -1.0, None)
            .await
            .unwrap();
        assert!(deferred.selected && deferred.matched);
        assert!(!deferred.committed && !deferred.terminal_no_match);
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
        assert!(db
            .get_enrichment_steps("deferred-memory")
            .await
            .unwrap()
            .iter()
            .all(|step| step.step != "page_growth"));
        db.abort_cutover(lease).await.unwrap();
        let retried = run_page_growth_slice(&db, &llm, &PromptRegistry::default(), -1.0, None)
            .await
            .unwrap();
        assert!(retried.committed);
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
        assert!(db
            .get_page("deferred-page")
            .await
            .unwrap()
            .unwrap()
            .source_memory_ids
            .contains(&"deferred-memory".to_string()));
    }

    #[tokio::test]
    async fn page_growth_legacy_no_match_repair_runs_once_and_preserves_linked_receipts() {
        let (db, _dir) = test_db().await;
        for id in ["repair-orphan", "repair-linked", "repair-archived"] {
            seed_page_growth_memory(
                &db,
                id,
                "same durable source evidence for growth repair",
                None,
                Some("work"),
            )
            .await;
            db.record_enrichment_step_at_version(id, "page_growth", "ok", None, 1)
                .await
                .unwrap();
        }
        let entity = db
            .create_entity("Repair", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "repair-page",
            &entity,
            "work",
            "existing research content",
        )
        .await;
        db.link_page_source("repair-page", "repair-linked", "page_growth")
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "archived-repair-page",
            &entity,
            "work",
            "archived research content",
        )
        .await;
        db.link_page_source("archived-repair-page", "repair-archived", "page_growth")
            .await
            .unwrap();
        db.archive_page("archived-repair-page").await.unwrap();
        let candidate = db
            .get_page_growth_candidate(3, true)
            .await
            .unwrap()
            .unwrap();
        assert!(["repair-orphan", "repair-archived"].contains(&candidate.source_id.as_str()));
        db.record_enrichment_step_at_version(&candidate.source_id, "page_growth", "ok", None, 1)
            .await
            .unwrap();
        let second = db
            .get_page_growth_candidate(3, true)
            .await
            .unwrap()
            .unwrap();
        assert!(["repair-orphan", "repair-archived"].contains(&second.source_id.as_str()));
        assert_ne!(candidate.source_id, second.source_id);
        db.record_enrichment_step_at_version(&second.source_id, "page_growth", "ok", None, 1)
            .await
            .unwrap();
        assert!(
            db.get_page_growth_candidate(3, true)
                .await
                .unwrap()
                .is_none(),
            "one-time repair must not restart terminal work"
        );
        let linked = db
            .get_enrichment_steps("repair-linked")
            .await
            .unwrap()
            .into_iter()
            .find(|step| step.step == "page_growth")
            .unwrap();
        assert_eq!(linked.status, "ok");
        assert_eq!(linked.attempts, 1);
    }

    #[tokio::test]
    async fn page_growth_slice_no_match_is_terminal_without_inference() {
        let (db, _dir) = test_db().await;
        let db = Arc::new(db);
        seed_page_growth_memory(
            &db,
            "ambient-growth-no-match",
            "evidence with no matching page",
            None,
            Some("work"),
        )
        .await;
        let provider = Arc::new(MutatingGrowthProvider {
            db: db.clone(),
            response: "must never be used".to_string(),
            mutation: GrowthMutation::None,
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let llm: Arc<dyn LlmProvider> = provider.clone();

        let first = run_page_growth_slice(&db, &llm, &PromptRegistry::default(), 0.85, None)
            .await
            .unwrap();
        let second = run_page_growth_slice(&db, &llm, &PromptRegistry::default(), 0.85, None)
            .await
            .unwrap();

        assert!(first.selected);
        assert!(!first.matched);
        assert!(first.committed);
        assert!(
            first.terminal_no_match,
            "the scheduler needs an explicit signal before exempting this measured outcome"
        );
        assert_eq!(first.llm_calls, 0);
        assert!(
            !second.selected,
            "terminal no-match receipt must stop re-spins"
        );
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    }

    /// PR A: a review-locked page is dropped from the growth match set before
    /// the model call. The memory that matched only the locked page records a
    /// terminal no-match (so it stops being picked first), and the next
    /// candidate, which matches an eligible page, still grows it.
    #[tokio::test]
    async fn page_growth_skips_a_review_locked_page_before_the_model_call() {
        let (db, _dir) = test_db().await;
        let db = Arc::new(db);
        let locked_entity = db
            .create_entity("Locked Growth", "Topic", Some("work"))
            .await
            .unwrap();
        let open_entity = db
            .create_entity("Open Growth", "Topic", Some("personal"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "growth-locked-page",
            &locked_entity,
            "work",
            "locked page body a person is reviewing",
        )
        .await;
        insert_growth_page(
            &db,
            "growth-open-page",
            &open_entity,
            "personal",
            "existing machine-owned page body",
        )
        .await;
        assert!(db
            .set_page_review_required("growth-locked-page", true)
            .await
            .unwrap());
        seed_page_growth_memory(
            &db,
            "growth-lock-a-memory",
            "new evidence for the locked page",
            Some(&locked_entity),
            Some("work"),
        )
        .await;
        seed_page_growth_memory(
            &db,
            "growth-lock-b-memory",
            "new evidence for the open page",
            Some(&open_entity),
            Some("personal"),
        )
        .await;
        let provider = Arc::new(MutatingGrowthProvider {
            db: db.clone(),
            response: "existing machine-owned page body. New evidence.[1]".to_string(),
            mutation: GrowthMutation::None,
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let llm: Arc<dyn LlmProvider> = provider.clone();

        // The open page lives in another space: any similarity clears the bar,
        // so only scope keeps the locked page's memory from growing it.
        let first = run_page_growth_slice(&db, &llm, &PromptRegistry::default(), -1.0, None)
            .await
            .unwrap();
        assert!(first.selected);
        assert!(first.terminal_no_match, "{first:?}");
        assert_eq!(first.llm_calls, 0);
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            0,
            "the locked page consumes no model call"
        );
        let receipt = db
            .get_enrichment_steps("growth-lock-a-memory")
            .await
            .unwrap()
            .into_iter()
            .find(|step| step.step == "page_growth")
            .expect("the skipped attempt is recorded");
        assert_eq!(receipt.status, "ok");

        let second = run_page_growth_slice(&db, &llm, &PromptRegistry::default(), -1.0, None)
            .await
            .unwrap();
        assert!(second.matched && second.committed, "{second:?}");
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
        let open = db.get_page("growth-open-page").await.unwrap().unwrap();
        assert!(open
            .source_memory_ids
            .contains(&"growth-lock-b-memory".to_string()));
        let locked = db.get_page("growth-locked-page").await.unwrap().unwrap();
        assert_eq!(locked.content, "locked page body a person is reviewing");
    }

    #[tokio::test]
    async fn page_growth_slice_rejects_memory_changed_during_inference() {
        let (db, _dir) = test_db().await;
        let db = Arc::new(db);
        let entity_id = db
            .create_entity("Memory CAS", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "memory-cas-page",
            &entity_id,
            "work",
            "page before memory race",
        )
        .await;
        seed_page_growth_memory(
            &db,
            "memory-cas-source",
            "memory before race",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        let llm: Arc<dyn LlmProvider> = Arc::new(MutatingGrowthProvider {
            db: db.clone(),
            response: "stale generated page.[1]".to_string(),
            mutation: GrowthMutation::Memory {
                source_id: "memory-cas-source".to_string(),
            },
            calls: std::sync::atomic::AtomicUsize::new(0),
        });

        let report = run_page_growth_slice(&db, &llm, &PromptRegistry::default(), -1.0, None)
            .await
            .unwrap();

        assert!(report.selected);
        assert!(report.matched);
        assert!(!report.committed);
        assert_eq!(report.llm_calls, 1);
        let page = db.get_page("memory-cas-page").await.unwrap().unwrap();
        assert_eq!(page.content, "page before memory race");
        assert!(db
            .get_enrichment_steps("memory-cas-source")
            .await
            .unwrap()
            .iter()
            .all(|step| step.step != "page_growth"));

        assert!(
            db.record_enrichment_step_at_version(
                "memory-cas-source",
                "entity_extract",
                "ok",
                None,
                2,
            )
            .await
            .unwrap()
        );
        assert!(db
            .get_page_growth_candidate(3, true)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn page_growth_slice_rejects_linked_source_changed_during_inference() {
        let (db, _dir) = test_db().await;
        let db = Arc::new(db);
        let entity_id = db
            .create_entity("Linked Source CAS", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "linked-source-cas-page",
            &entity_id,
            "work",
            "page before linked source race",
        )
        .await;
        seed_page_growth_memory(
            &db,
            "linked-source-existing",
            "existing linked evidence before race",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        db.link_page_source(
            "linked-source-cas-page",
            "linked-source-existing",
            "test_existing_source",
        )
        .await
        .unwrap();
        seed_page_growth_memory(
            &db,
            "linked-source-trigger",
            "new evidence that triggers page growth",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        let page_version_before = db
            .get_page("linked-source-cas-page")
            .await
            .unwrap()
            .unwrap()
            .version;
        let source_revision_before = db
            .get_page_source_revision("linked-source-cas-page")
            .await
            .unwrap();
        let llm: Arc<dyn LlmProvider> = Arc::new(MutatingGrowthProvider {
            db: db.clone(),
            response: "stale generated page.[1][2]".to_string(),
            mutation: GrowthMutation::Memory {
                source_id: "linked-source-existing".to_string(),
            },
            calls: std::sync::atomic::AtomicUsize::new(0),
        });

        let report = run_page_growth_slice(&db, &llm, &PromptRegistry::default(), -1.0, None)
            .await
            .unwrap();

        assert!(report.selected);
        assert!(report.matched);
        assert!(!report.committed);
        assert_eq!(report.llm_calls, 1);
        let page = db
            .get_page("linked-source-cas-page")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(page.content, "page before linked source race");
        assert_eq!(
            page.version, page_version_before,
            "linked source invalidation must not need a Page content-version bump"
        );
        assert_eq!(
            db.get_page_source_revision("linked-source-cas-page")
                .await
                .unwrap(),
            source_revision_before + 1
        );
        assert!(db
            .get_enrichment_steps("linked-source-trigger")
            .await
            .unwrap()
            .iter()
            .all(|step| step.step != "page_growth"));
    }

    /// Both pages must be registered before either consumer starts: a single
    /// global slot loses the first sender even without scheduler interleaving.
    #[tokio::test]
    async fn post_match_pause_gates_for_distinct_pages_coexist() {
        let first_id = "pause-gate-isolation-first";
        let second_id = "pause-gate-isolation-second";
        let (first_parked_tx, first_parked_rx) = tokio::sync::oneshot::channel();
        let (first_go_tx, first_go_rx) = tokio::sync::oneshot::channel();
        let (second_parked_tx, second_parked_rx) = tokio::sync::oneshot::channel();
        let (second_go_tx, second_go_rx) = tokio::sync::oneshot::channel();
        {
            let mut gates = POST_MATCH_PAUSE_GATE.lock().unwrap();
            assert!(gates
                .insert(first_id.to_string(), (first_parked_tx, first_go_rx))
                .is_none());
            assert!(gates
                .insert(second_id.to_string(), (second_parked_tx, second_go_rx))
                .is_none());
        }
        pause_after_match("pause-gate-isolation-unregistered").await;
        {
            let gates = POST_MATCH_PAUSE_GATE.lock().unwrap();
            assert!(gates.contains_key(first_id));
            assert!(gates.contains_key(second_id));
        }
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let release = async {
                let (first, second) = tokio::join!(first_parked_rx, second_parked_rx);
                first.expect("the first page handshake must survive the second registration");
                second.expect("the second page handshake must remain available");
                first_go_tx
                    .send(())
                    .expect("the first page must still be parked");
                second_go_tx
                    .send(())
                    .expect("the second page must still be parked");
            };
            tokio::join!(
                pause_after_match(first_id),
                pause_after_match(second_id),
                release
            );
        })
        .await
        .expect("both independent handshakes must complete");
        let gates = POST_MATCH_PAUSE_GATE.lock().unwrap();
        assert!(!gates.contains_key(first_id));
        assert!(!gates.contains_key(second_id));
    }

    /// G1: a source detached in the window between the CPU-only match and
    /// the `source_revision` counter read must not be re-attached by the
    /// growth write. The counter itself cannot catch this -- nothing
    /// mutates the counter *after* it is read here, so the CAS token still
    /// matches at write time. Only a reload of the matched page (after the
    /// counter read) keeps the stale `source_memory_ids` snapshot out of the
    /// write. Mutation check: drop the post-counter-read reload and this
    /// test re-attaches the detached source.
    #[tokio::test]
    async fn page_growth_slice_reloads_the_page_after_a_source_detach_lands_before_the_counter_read(
    ) {
        let (db, _dir) = test_db().await;
        let db = Arc::new(db);
        let entity_id = db
            .create_entity("Match Reload Race", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "match-reload-page",
            &entity_id,
            "work",
            "page before match-reload race",
        )
        .await;
        seed_page_growth_memory(
            &db,
            "match-reload-a",
            "source A evidence",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        seed_page_growth_memory(
            &db,
            "match-reload-b",
            "source B evidence",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        db.link_page_source("match-reload-page", "match-reload-a", "test_source_a")
            .await
            .unwrap();
        db.link_page_source("match-reload-page", "match-reload-b", "test_source_b")
            .await
            .unwrap();
        seed_page_growth_memory(
            &db,
            "match-reload-trigger",
            "new evidence that triggers page growth",
            Some(&entity_id),
            Some("work"),
        )
        .await;

        let provider = Arc::new(MutatingGrowthProvider {
            db: db.clone(),
            response: "page after match-reload race.[1][2]".to_string(),
            mutation: GrowthMutation::None,
            calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let llm: Arc<dyn LlmProvider> = provider.clone();

        let (parked_tx, parked_rx) = tokio::sync::oneshot::channel();
        let (go_tx, go_rx) = tokio::sync::oneshot::channel();
        POST_MATCH_PAUSE_GATE
            .lock()
            .unwrap()
            .insert("match-reload-page".to_string(), (parked_tx, go_rx));

        let prompts = PromptRegistry::default();
        let slice = run_page_growth_slice(&db, &llm, &prompts, -1.0, None);
        let detach = async {
            parked_rx
                .await
                .expect("growth slice must reach the post-match pause");
            db.replace_page_sources("match-reload-page", &["match-reload-a"], "test_detach_b")
                .await
                .unwrap();
            go_tx.send(()).expect("growth slice must still be parked");
        };

        let (report, _) = tokio::join!(slice, detach);
        let report = report.unwrap();

        assert!(report.selected);
        assert!(report.matched);
        assert!(
            report.committed,
            "the write must still land against source A + trigger"
        );
        assert_eq!(report.llm_calls, 1);
        let page = db.get_page("match-reload-page").await.unwrap().unwrap();
        assert!(
            !page.source_memory_ids.contains(&"match-reload-b".to_string()),
            "a source detached before the counter read must not be re-attached by the growth write: {:?}",
            page.source_memory_ids
        );
        assert!(page
            .source_memory_ids
            .contains(&"match-reload-a".to_string()));
    }

    /// The reload after the counter read refreshes the matched row but never
    /// re-asks whether that row is still a legal growth target. A human taking
    /// the page over in the match-to-reload window leaves a page
    /// `find_matching_page_scoped` would now refuse, and the slice would still
    /// spend a model call on it. Mutation check: delete the post-reload match
    /// recheck and this test sees `llm_calls == 1`.
    #[tokio::test]
    async fn page_growth_slice_skips_a_page_that_stopped_matching_before_the_reload() {
        let (db, _dir) = test_db().await;
        let db = Arc::new(db);
        let entity_id = db
            .create_entity("Post Reload Recheck", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "recheck-page",
            &entity_id,
            "work",
            "page before the human took it over",
        )
        .await;
        seed_page_growth_memory(
            &db,
            "recheck-source",
            "source evidence for the post-reload recheck",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        db.link_page_source("recheck-page", "recheck-source", "test_source")
            .await
            .unwrap();
        seed_page_growth_memory(
            &db,
            "recheck-trigger",
            "new evidence that triggers page growth",
            Some(&entity_id),
            Some("work"),
        )
        .await;

        let stub = Arc::new(CapturingStubProvider {
            response: "growth that must never be generated.[1][2]".to_string(),
            captured_prompt: std::sync::Mutex::new(None),
        });
        let llm: Arc<dyn LlmProvider> = stub.clone();

        let (parked_tx, parked_rx) = tokio::sync::oneshot::channel();
        let (go_tx, go_rx) = tokio::sync::oneshot::channel();
        POST_MATCH_PAUSE_GATE
            .lock()
            .unwrap()
            .insert("recheck-page".to_string(), (parked_tx, go_rx));

        let prompts = PromptRegistry::default();
        let slice = run_page_growth_slice(&db, &llm, &prompts, -1.0, None);
        let take_over = async {
            parked_rx
                .await
                .expect("growth slice must reach the post-match pause");
            let page = db.get_page("recheck-page").await.unwrap().unwrap();
            assert!(db
                .try_update_page_content_with_changelog_at_version(
                    "recheck-page",
                    "the human owns this page now",
                    &["recheck-source"],
                    "fs_edit",
                    "[]",
                    None,
                    page.version,
                    None,
                )
                .await
                .unwrap());
            go_tx.send(()).expect("growth slice must still be parked");
        };

        let (report, _) = tokio::join!(slice, take_over);
        let report = report.unwrap();

        assert!(report.selected);
        assert!(
            !report.matched,
            "a page that no longer satisfies the match predicate is not a match"
        );
        assert!(report.terminal_no_match);
        assert!(
            report.committed,
            "the memory is done for this generation, so its receipt must land"
        );
        assert_eq!(
            report.llm_calls, 0,
            "the recheck must land before the model call, not after it"
        );
        assert!(
            stub.captured_prompt.lock().unwrap().is_none(),
            "no prompt may be built for a page that stopped matching"
        );
        let page = db.get_page("recheck-page").await.unwrap().unwrap();
        assert_eq!(page.content, "the human owns this page now");
        assert!(page.user_edited);
    }

    #[tokio::test]
    async fn page_growth_slice_rejects_page_changed_during_inference() {
        let (db, _dir) = test_db().await;
        let db = Arc::new(db);
        let entity_id = db
            .create_entity("Page CAS", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "page-cas-page",
            &entity_id,
            "work",
            "page before human race",
        )
        .await;
        seed_page_growth_memory(
            &db,
            "page-cas-source",
            "memory for page race",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        let llm: Arc<dyn LlmProvider> = Arc::new(MutatingGrowthProvider {
            db: db.clone(),
            response: "memory for page race.[1]".to_string(),
            mutation: GrowthMutation::Page {
                page_id: "page-cas-page".to_string(),
                source_id: "page-cas-source".to_string(),
            },
            calls: std::sync::atomic::AtomicUsize::new(0),
        });

        let report = run_page_growth_slice(&db, &llm, &PromptRegistry::default(), -1.0, None)
            .await
            .unwrap();

        assert!(report.selected);
        assert!(report.matched);
        assert!(!report.committed);
        assert_eq!(report.llm_calls, 1);
        let page = db.get_page("page-cas-page").await.unwrap().unwrap();
        assert_eq!(page.content, "human edit won the race");
        assert!(page.user_edited);
        assert!(db
            .get_enrichment_steps("page-cas-source")
            .await
            .unwrap()
            .iter()
            .all(|step| step.step != "page_growth"));
    }

    #[tokio::test]
    async fn page_growth_mutates_only_the_memory_scope() {
        let (db, _dir) = test_db().await;
        let entity_id = db
            .create_entity("Scoped Growth Entity", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "growth-personal",
            &entity_id,
            "personal",
            "personal page must remain unchanged",
        )
        .await;
        insert_growth_page(
            &db,
            "growth-work",
            &entity_id,
            "work",
            "work page accepts the new evidence",
        )
        .await;

        let source_id = "growth-scope-memory";
        let content = "new scoped evidence belongs only to the work page";
        let mut doc = make_doc(source_id, content);
        doc.space = Some("work".to_string());
        doc.entity_id = Some(entity_id.clone());
        db.upsert_documents(vec![doc]).await.unwrap();

        let stub: Arc<dyn LlmProvider> = Arc::new(CapturingStubProvider {
            response: "work page accepts the new evidence.[1]".to_string(),
            captured_prompt: std::sync::Mutex::new(None),
        });
        // Any similarity clears the bar, so this pins scoping only: a global
        // entity lookup would see the personal Page first.
        let distillation = crate::tuning::DistillationConfig {
            page_growth_threshold: -1.0,
            ..Default::default()
        };
        run_post_ingest_enrichment(
            &db,
            source_id,
            content,
            Some(&entity_id),
            Some("work"),
            Some(&stub),
            &crate::prompts::PromptRegistry::default(),
            &crate::tuning::RefineryConfig::default(),
            &distillation,
            None,
            None,
        )
        .await
        .unwrap();

        let personal = db.get_page("growth-personal").await.unwrap().unwrap();
        let work = db.get_page("growth-work").await.unwrap().unwrap();
        assert!(
            !personal.source_memory_ids.contains(&source_id.to_string()),
            "cross-scope Page must not be grown"
        );
        assert!(
            work.source_memory_ids.contains(&source_id.to_string()),
            "same-scope Page must receive the new source"
        );
    }

    #[tokio::test]
    async fn page_growth_dependency_waits_for_enabled_entity_lane_only() {
        let (db, _dir) = test_db().await;
        db.upsert_documents(vec![make_doc(
            "growth-dependency",
            "memory waiting on an enabled entity lane",
        )])
        .await
        .unwrap();

        assert!(db
            .get_page_growth_candidate(3, true)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            db.get_page_growth_candidate(3, false)
                .await
                .unwrap()
                .map(|input| input.source_id),
            Some("growth-dependency".to_string()),
        );
    }

    #[tokio::test]
    async fn page_growth_uses_entity_linked_during_current_enrichment() {
        let (db, _dir) = test_db().await;
        let entity_name = "Current Run Entity";
        let entity_id = db
            .create_entity(entity_name, "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "growth-current-entity",
            &entity_id,
            "work",
            "page linked to the entity extracted in this run",
        )
        .await;

        let source_id = "growth-current-entity-memory";
        let content = "this memory is linked to an entity during enrichment";
        let mut doc = make_doc(source_id, content);
        doc.space = Some("work".to_string());
        db.upsert_documents(vec![doc]).await.unwrap();

        let precomputed_kg = vec![crate::extract::KgExtractionResult {
            index: 0,
            entities: vec![crate::extract::ExtractedEntity {
                name: entity_name.to_string(),
                entity_type: "Topic".to_string(),
            }],
            observations: Vec::new(),
            relations: Vec::new(),
        }];
        let stub: Arc<dyn LlmProvider> = Arc::new(CapturingStubProvider {
            response: "page linked to the entity extracted in this run.[1]".to_string(),
            captured_prompt: std::sync::Mutex::new(None),
        });
        let tuning = crate::tuning::RefineryConfig {
            entity_link_distance: -1.0,
            ..Default::default()
        };
        let distillation = crate::tuning::DistillationConfig {
            page_growth_threshold: -1.0,
            ..Default::default()
        };

        run_post_ingest_enrichment(
            &db,
            source_id,
            content,
            None,
            Some("work"),
            Some(&stub),
            &crate::prompts::PromptRegistry::default(),
            &tuning,
            &distillation,
            None,
            Some(precomputed_kg),
        )
        .await
        .unwrap();

        assert_eq!(
            db.get_memory_entity_id(source_id).await.unwrap().as_deref(),
            Some(entity_id.as_str()),
            "fixture must link the entity during this enrichment run"
        );
        let page = db.get_page("growth-current-entity").await.unwrap().unwrap();
        assert!(
            page.source_memory_ids.contains(&source_id.to_string()),
            "Page growth must use the entity linked after extraction"
        );
    }

    #[tokio::test]
    async fn grow_page_strips_stale_markers_and_persists_citations() {
        let (db, _dir) = test_db().await;

        // Seed the source memory behind the existing page, then create the
        // page with a STALE [3] marker in its content (pointing at a
        // numbered list that no longer exists).
        let mem_v1 = "mem_grow_v1";
        let v1_content = "Rust is a systems programming language with memory safety guarantees";
        db.upsert_documents(vec![make_doc(mem_v1, v1_content)])
            .await
            .unwrap();

        let page_req = wenlan_types::requests::CreateConceptRequest {
            title: "Rust".to_string(),
            content: format!("{v1_content}.[3]"),
            summary: None,
            entity_id: None,
            space: None.into(),
            source_memory_ids: vec![mem_v1.to_string()],
            // Machine-owned kind on purpose: this test exercises the in-place
            // grow + citation-persistence path. An `authored` (human-owned) page
            // would be intercepted by the PageWrite ownership gate (spec §5.2)
            // into a revision card and never grown in place. `research` is
            // floor-exempt (single source ok) and not human-owned.
            creation_kind: Some("research".to_string()),
            workspace: None,
        };
        let page_id = crate::post_write::create_page(&db, page_req, "test", None)
            .await
            .unwrap()
            .id;
        db.set_page_review_status(&page_id, "confirmed")
            .await
            .unwrap();

        // Seed the NEW memory that triggers growth.
        let mem_new = "mem_grow_new";
        let new_content =
            "Rust also provides zero-cost abstractions for high-performance systems programming";
        db.upsert_documents(vec![make_doc(mem_new, new_content)])
            .await
            .unwrap();

        let stub = std::sync::Arc::new(CapturingStubProvider {
            response: format!(
                "{v1_content}.[1] It also provides zero-cost abstractions for high-performance systems programming.[2]"
            ),
            captured_prompt: std::sync::Mutex::new(None),
        });
        let llm: std::sync::Arc<dyn LlmProvider> = stub.clone();

        let grew = grow_page(
            &db,
            mem_new,
            new_content,
            None,
            None,
            Some(&llm),
            &crate::prompts::PromptRegistry::default(),
            0.0,
        )
        .await
        .unwrap();
        assert!(grew, "grow_page should report growth");

        // Input hygiene: the stale [3] marker must never reach the prompt.
        let captured = stub.captured_prompt.lock().unwrap().clone().unwrap();
        assert!(
            !captured.contains("[3]"),
            "stale marker leaked into prompt: {captured}"
        );

        // Output: page.citations populated, changelog carries a citations_summary.
        let page = db.get_page(&page_id).await.unwrap().unwrap();
        assert!(!page.citations.is_empty(), "citations should be populated");

        let log: Vec<wenlan_types::responses::PageChangelogEntry> =
            serde_json::from_str(&db.get_page_changelog(&page_id).await.unwrap()).unwrap();
        assert!(log.last().unwrap().citations_summary.is_some());
    }

    #[test]
    fn growth_keeps_the_sources_related_to_the_new_memory() {
        let source = |index: u32, text: String| crate::citations::NumberedSource {
            index,
            source_kind: "memory".to_string(),
            locator: format!("m{index}"),
            text,
        };
        let filler = |topic: &str| format!("{topic} ").repeat(150);
        let mut numbered: Vec<_> = (1..=40)
            .map(|i| source(i, filler(&format!("relay lease renewal step{i}"))))
            .collect();
        numbered[9] = source(10, filler("reranker cross encoder graph_stream ablation"));
        numbered.push(source(
            41,
            "graph_stream stays off after the reranker ablation".to_string(),
        ));

        let picked = pick_growth_sources(
            numbered,
            "graph_stream stays off after the reranker ablation",
        );

        let total: usize = picked.iter().map(|s| s.text.chars().count()).sum();
        assert!(total <= GROWTH_SOURCE_CHAR_BUDGET);
        assert_eq!(
            picked.last().unwrap().locator,
            "m41",
            "the new memory stays last"
        );
        assert!(
            picked.iter().any(|s| s.locator == "m10"),
            "the related source is kept"
        );
        assert!(picked.len() < 41);
        let indexes: Vec<u32> = picked.iter().map(|s| s.index).collect();
        assert_eq!(indexes, (1..=picked.len() as u32).collect::<Vec<_>>());
    }

    #[test]
    fn chinese_sources_are_compared_by_character_pairs() {
        let terms = overlap_terms("混合搜尋 hybrid");
        assert!(terms.contains("混合") && terms.contains("搜尋") && terms.contains("hybrid"));
    }

    #[test]
    fn a_rewrite_that_stops_mid_sentence_is_cut_off() {
        assert!(looks_cut_off(
            "Hybrid search fuses results.\n\nIt ranks with fusion for quality gate"
        ));
        assert!(looks_cut_off("…while web searches help"));
        assert!(looks_cut_off("混合搜尋先融合結果，再"));
        assert!(!looks_cut_off("Hybrid search fuses results.[3]"));
        assert!(!looks_cut_off("混合搜尋先融合結果。"));
        assert!(!looks_cut_off("Notes:\n- keyword search\n- vector search"));
        assert!(!looks_cut_off("## Open questions"));
        assert!(!looks_cut_off("| a | b |"));
        assert!(!looks_cut_off("1. first step"));
        assert!(!looks_cut_off(""));
    }

    /// A machine-owned page with a long body, plus the memory that triggers
    /// growth. Returns (page id, body).
    async fn seed_growth_page(db: &MemoryDB) -> (String, String) {
        let mem_v1 = "mem_shrink_v1";
        let v1_content = "Hybrid search fuses keyword and vector results with reciprocal rank \
            fusion, then reranks the top fifty with a cross encoder before graph expansion";
        db.upsert_documents(vec![make_doc(mem_v1, v1_content)])
            .await
            .unwrap();
        let body = format!("{v1_content}. ").repeat(6);
        let page_id = crate::post_write::create_page(
            db,
            wenlan_types::requests::CreateConceptRequest {
                title: "Hybrid search".to_string(),
                content: body.clone(),
                summary: None,
                entity_id: None,
                space: None.into(),
                source_memory_ids: vec![mem_v1.to_string()],
                creation_kind: Some("research".to_string()),
                workspace: None,
            },
            "test",
            None,
        )
        .await
        .unwrap()
        .id;
        db.set_page_review_status(&page_id, "confirmed")
            .await
            .unwrap();
        db.upsert_documents(vec![make_doc(
            "mem_shrink_new",
            "Hybrid search keeps graph_stream off by default after the ablation",
        )])
        .await
        .unwrap();
        (page_id, body)
    }

    async fn grow_with(db: &MemoryDB, response: &str) -> bool {
        let llm: std::sync::Arc<dyn LlmProvider> = std::sync::Arc::new(CapturingStubProvider {
            response: response.to_string(),
            captured_prompt: std::sync::Mutex::new(None),
        });
        grow_page(
            db,
            "mem_shrink_new",
            "Hybrid search keeps graph_stream off by default after the ablation",
            None,
            None,
            Some(&llm),
            &crate::prompts::PromptRegistry::default(),
            0.0,
        )
        .await
        .unwrap()
    }

    /// A rewrite that keeps only a fragment of the page is a failed rewrite:
    /// with no shrink variable set, page growth still refuses it and the page
    /// keeps its body.
    #[tokio::test]
    async fn grow_page_refuses_a_rewrite_that_loses_most_of_the_page() {
        std::env::remove_var("WENLAN_MERGE_SHRINK_GUARD");
        let (db, _dir) = test_db().await;
        let (page_id, body) = seed_growth_page(&db).await;

        let grew = grow_with(&db, "0, p<1e-5), graph_stream OFF is firm.[2]").await;

        assert!(!grew, "a fragment must not replace the page");
        let page = db.get_page(&page_id).await.unwrap().unwrap();
        assert_eq!(page.content, body);
    }

    /// One bad machine rewrite must not lower the bar for the next one: the
    /// guard measures against the longest recent machine version.
    #[tokio::test]
    async fn grow_page_measures_against_the_last_good_length() {
        std::env::remove_var("WENLAN_MERGE_SHRINK_GUARD");
        let (db, _dir) = test_db().await;
        let (page_id, body) = seed_growth_page(&db).await;
        let broken = "graph_stream OFF is firm.";
        // Walk the page down to the broken body the way a run of bad machine
        // rewrites would, each step small enough to pass the general
        // shrink-guard on its own.
        let mut len = body.chars().count();
        let mut steps = Vec::new();
        while len > 48 {
            len = len * 3 / 5;
            steps.push(format!(
                "graph_stream OFF is firm {}.",
                "x".repeat(len.saturating_sub(26))
            ));
        }
        steps.push(broken.to_string());
        for content in steps {
            crate::post_write::update_page(
                &db,
                &page_id,
                UpdatePageRequest {
                    content,
                    source_memory_ids: vec!["mem_shrink_v1".to_string()],
                    expected_version: None,
                    caller_id: None,
                    operation_id: None,
                },
                "page_growth",
                false,
                None,
                None,
            )
            .await
            .unwrap();
        }

        // Three times the broken body, still far short of the good one.
        let grew = grow_with(
            &db,
            "graph_stream OFF is firm.[1] Hybrid search keeps it off by default.[2] \
             It ranks with fusion.",
        )
        .await;

        assert!(
            !grew,
            "a cut-off rewrite must not pass because the last one was worse"
        );
        let page = db.get_page(&page_id).await.unwrap().unwrap();
        assert_eq!(page.content, broken);
    }

    /// G2(b): same class of bug as G1's `run_page_growth_slice` seam, but for
    /// the legacy `grow_page` entrypoint -- a source detached in the window
    /// between the CPU-only match and the `source_revision` counter read
    /// must not be re-attached by the write. Also covers the fence itself:
    /// `grow_page` used to write through the generic, unfenced `update_page`
    /// wrapper (hardcoded `expected_source_revision: None`), so even a
    /// same-generation write had no CAS protection against a concurrent
    /// source change. Mutation check: drop the post-counter-read reload, or
    /// revert the write back to the generic `update_page` wrapper, and this
    /// test re-attaches the detached source.
    #[tokio::test]
    async fn grow_page_reloads_the_page_after_a_source_detach_lands_before_the_counter_read() {
        let (db, _dir) = test_db().await;
        let entity_id = db
            .create_entity("Grow Page Match Reload Race", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "grow-page-match-reload-page",
            &entity_id,
            "work",
            "page before grow_page match-reload race",
        )
        .await;
        seed_page_growth_memory(
            &db,
            "grow-page-match-reload-a",
            "source A evidence",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        seed_page_growth_memory(
            &db,
            "grow-page-match-reload-b",
            "source B evidence",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        db.link_page_source(
            "grow-page-match-reload-page",
            "grow-page-match-reload-a",
            "test_source_a",
        )
        .await
        .unwrap();
        db.link_page_source(
            "grow-page-match-reload-page",
            "grow-page-match-reload-b",
            "test_source_b",
        )
        .await
        .unwrap();
        seed_page_growth_memory(
            &db,
            "grow-page-match-reload-trigger",
            "new evidence that triggers page growth",
            Some(&entity_id),
            Some("work"),
        )
        .await;

        let stub = std::sync::Arc::new(CapturingStubProvider {
            response: "source B evidence.[1] New evidence that triggers page growth.[2]"
                .to_string(),
            captured_prompt: std::sync::Mutex::new(None),
        });
        let llm: std::sync::Arc<dyn LlmProvider> = stub.clone();

        let (parked_tx, parked_rx) = tokio::sync::oneshot::channel();
        let (go_tx, go_rx) = tokio::sync::oneshot::channel();
        POST_MATCH_PAUSE_GATE.lock().unwrap().insert(
            "grow-page-match-reload-page".to_string(),
            (parked_tx, go_rx),
        );

        let prompts = crate::prompts::PromptRegistry::default();
        let grow = grow_page(
            &db,
            "grow-page-match-reload-trigger",
            "new evidence that triggers page growth",
            Some(&entity_id),
            Some("work"),
            Some(&llm),
            &prompts,
            -1.0,
        );
        let detach = async {
            parked_rx
                .await
                .expect("grow_page must reach the post-match pause");
            db.replace_page_sources(
                "grow-page-match-reload-page",
                &["grow-page-match-reload-a"],
                "test_detach_b",
            )
            .await
            .unwrap();
            go_tx.send(()).expect("grow_page must still be parked");
        };

        let (grew, _) = tokio::join!(grow, detach);
        assert!(grew.unwrap(), "grow_page should report growth");

        let page = db
            .get_page("grow-page-match-reload-page")
            .await
            .unwrap()
            .unwrap();
        assert!(
            !page
                .source_memory_ids
                .contains(&"grow-page-match-reload-b".to_string()),
            "a source detached before the counter read must not be re-attached by grow_page's write: {:?}",
            page.source_memory_ids
        );
        assert!(page
            .source_memory_ids
            .contains(&"grow-page-match-reload-a".to_string()));
    }

    /// The same post-reload recheck on the legacy `grow_page` entrypoint.
    /// `grow_page` matches with `allow_user_edited = true` and dedup ignores
    /// `review_status`, so what bites there is a page moved to another space in
    /// the match-to-reload window: it stops being a dedup target for this
    /// memory's space. Mutation check: delete the recheck and `grow_page`
    /// generates and writes anyway.
    #[tokio::test]
    async fn grow_page_skips_a_page_that_stopped_matching_before_the_reload() {
        let (db, _dir) = test_db().await;
        let entity_id = db
            .create_entity("Grow Page Post Reload Recheck", "Topic", Some("work"))
            .await
            .unwrap();
        insert_growth_page(
            &db,
            "grow-recheck-page",
            &entity_id,
            "work",
            "page before it moved to another space",
        )
        .await;
        seed_page_growth_memory(
            &db,
            "grow-recheck-source",
            "source evidence for the grow_page recheck",
            Some(&entity_id),
            Some("work"),
        )
        .await;
        db.link_page_source("grow-recheck-page", "grow-recheck-source", "test_source")
            .await
            .unwrap();
        seed_page_growth_memory(
            &db,
            "grow-recheck-trigger",
            "new evidence that triggers page growth",
            Some(&entity_id),
            Some("work"),
        )
        .await;

        let stub = std::sync::Arc::new(CapturingStubProvider {
            response: "growth that must never be generated.[1][2]".to_string(),
            captured_prompt: std::sync::Mutex::new(None),
        });
        let llm: std::sync::Arc<dyn LlmProvider> = stub.clone();

        let (parked_tx, parked_rx) = tokio::sync::oneshot::channel();
        let (go_tx, go_rx) = tokio::sync::oneshot::channel();
        POST_MATCH_PAUSE_GATE
            .lock()
            .unwrap()
            .insert("grow-recheck-page".to_string(), (parked_tx, go_rx));

        let prompts = crate::prompts::PromptRegistry::default();
        let grow = grow_page(
            &db,
            "grow-recheck-trigger",
            "new evidence that triggers page growth",
            Some(&entity_id),
            Some("work"),
            Some(&llm),
            &prompts,
            -1.0,
        );
        let unconfirm = async {
            parked_rx
                .await
                .expect("grow_page must reach the post-match pause");
            db.set_page_workspace("grow-recheck-page", Some("personal"))
                .await
                .unwrap();
            go_tx.send(()).expect("grow_page must still be parked");
        };

        let (grew, _) = tokio::join!(grow, unconfirm);
        assert!(
            !grew.unwrap(),
            "a page that moved out of the memory's space must not be grown"
        );
        assert!(
            stub.captured_prompt.lock().unwrap().is_none(),
            "no prompt may be built for a page that stopped matching"
        );
        let page = db.get_page("grow-recheck-page").await.unwrap().unwrap();
        assert_eq!(page.content, "page before it moved to another space");
    }

    /// Spec §5.1 (True source kinds): `grow_page`'s numbered-source list must
    /// resolve the triggering memory's typed kind instead of hardcoding
    /// `'memory'`, else a folder-doc source that grows an existing page is
    /// mis-badged as a plain memory citation.
    #[tokio::test]
    async fn grow_page_resolves_external_file_kind_for_folder_doc_trigger() {
        let (db, _dir) = test_db().await;

        let mem_v1 = "mem_grow_kind_v1";
        let v1_content = "Rust is a systems programming language with memory safety guarantees";
        db.upsert_documents(vec![make_doc(mem_v1, v1_content)])
            .await
            .unwrap();

        let page_req = wenlan_types::requests::CreateConceptRequest {
            title: "Rust".to_string(),
            content: v1_content.to_string(),
            summary: None,
            entity_id: None,
            space: None.into(),
            source_memory_ids: vec![mem_v1.to_string()],
            creation_kind: Some("research".to_string()),
            workspace: None,
        };
        let page_id = crate::post_write::create_page(&db, page_req, "test", None)
            .await
            .unwrap()
            .id;
        db.set_page_review_status(&page_id, "confirmed")
            .await
            .unwrap();

        // The NEW triggering source is a folder document: source_agent='folder'
        // + the `{source_id}::{provenance}` id shape stamped by
        // `sources::directory::document_source_id` (directory.rs:372).
        let mem_new = "folder-notes::rust/new.md";
        let new_content =
            "Rust also provides zero-cost abstractions for high-performance systems programming";
        let mut folder_doc = make_doc(mem_new, new_content);
        folder_doc.source_agent = Some("folder".to_string());
        db.upsert_documents(vec![folder_doc]).await.unwrap();

        let stub = std::sync::Arc::new(CapturingStubProvider {
            response: format!(
                "{v1_content}.[1] It also provides zero-cost abstractions for high-performance systems programming.[2]"
            ),
            captured_prompt: std::sync::Mutex::new(None),
        });
        let llm: std::sync::Arc<dyn LlmProvider> = stub.clone();

        let grew = grow_page(
            &db,
            mem_new,
            new_content,
            None,
            None,
            Some(&llm),
            &crate::prompts::PromptRegistry::default(),
            0.0,
        )
        .await
        .unwrap();
        assert!(grew, "grow_page should report growth");

        let page = db.get_page(&page_id).await.unwrap().unwrap();
        let kind_of = page
            .citations
            .iter()
            .find(|c| c.locator == mem_new)
            .map(|c| c.source_kind.clone());
        assert_eq!(
            kind_of.as_deref(),
            Some("external_file"),
            "a folder-doc source growing a page must carry source_kind='external_file', not 'memory'"
        );
    }

    #[tokio::test]
    async fn grow_page_staged_revision_card_reports_skipped_and_does_not_log_growth() {
        let (db, _dir) = test_db().await;

        let mem_v1 = "mem_grow_gate_v1";
        let v1_content = "Rust ownership keeps memory safety rules explicit in systems code";
        db.upsert_documents(vec![make_doc(mem_v1, v1_content)])
            .await
            .unwrap();

        let page_req = wenlan_types::requests::CreateConceptRequest {
            title: "Rust Ownership".to_string(),
            content: v1_content.to_string(),
            summary: None,
            entity_id: None,
            space: None.into(),
            source_memory_ids: vec![mem_v1.to_string()],
            creation_kind: Some("authored".to_string()),
            workspace: None,
        };
        let page_id = crate::post_write::create_page(&db, page_req, "test", None)
            .await
            .unwrap()
            .id;
        db.set_page_review_status(&page_id, "confirmed")
            .await
            .unwrap();
        let before = db.get_page(&page_id).await.unwrap().unwrap();
        assert_eq!(
            before.creation_kind, "authored",
            "precondition: authored pages are human-owned"
        );

        let mem_new = "mem_grow_gate_new";
        let new_content =
            "Rust ownership lets the compiler enforce memory safety during page refresh";
        db.upsert_documents(vec![make_doc(mem_new, new_content)])
            .await
            .unwrap();

        let proposed = format!("{v1_content}.[1] {new_content}.[2]");
        let stub = std::sync::Arc::new(CapturingStubProvider {
            response: proposed.clone(),
            captured_prompt: std::sync::Mutex::new(None),
        });
        let llm: std::sync::Arc<dyn LlmProvider> = stub;

        let grew = grow_page(
            &db,
            mem_new,
            new_content,
            None,
            None,
            Some(&llm),
            &crate::prompts::PromptRegistry::default(),
            0.0,
        )
        .await
        .unwrap();

        assert!(
            !grew,
            "grow_page must report skipped when PageWrite stages a revision card"
        );
        let after = db.get_page(&page_id).await.unwrap().unwrap();
        assert_eq!(
            after.content, before.content,
            "gated page growth must not overwrite human-owned page prose"
        );
        assert_eq!(
            after.version, before.version,
            "gated page growth must not bump the protected page version"
        );

        let revisions = db.list_pending_revisions(10).await.unwrap();
        assert!(
            revisions
                .iter()
                .any(|r| { r.target_source_id == page_id && r.revision_content == proposed }),
            "gated page growth must stage the proposed prose as a revision card"
        );

        let activities = db.list_agent_activity(20, None, None).await.unwrap();
        assert!(
            !activities.iter().any(|a| a.action == "page_grow"),
            "gated page growth must not log a successful page_grow activity"
        );
    }
}
