// SPDX-License-Identifier: Apache-2.0
//! What the background does with an outdated page. It adds what a source says
//! that the page does not say yet, one short passage at a time
//! ([`crate::page_addition`]), and corrects a sentence a source contradicts
//! ([`crate::contradiction_fix`]). It never writes the page anew: until
//! 2026-12-28 it did, from the sources and without showing the writer the
//! page, and 33 of 35 pages came out shorter or without some of their sources.
//!
//! What neither can settle leaves the page marked outdated, for the person or
//! their AI tool: a source that is gone, a file that changed beside other
//! sources, or anything a model on this computer may not correct.
//!
//! Two cases still go to [`refresh_page`]: a page written from files alone,
//! which is their digest and follows them, and a locked page, where the result
//! is only a card the person decides on.

use std::sync::Arc;

use crate::contradiction_fix::{changed_sources, settle_changed_page, HELD};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::llm_provider::{LlmProvider, LlmRequest};
use crate::page_addition::{add_to_page, Addition};
use crate::pages::Page;
use crate::prompts::PromptRegistry;
use crate::synthesis::distill::{fits_page_update, refresh_page, RefreshOutcome, RefreshReason};
use wenlan_types::requests::UpdatePageRequest;

/// By page, the sources whose text was offered to it since it was last up to
/// date, as [`Offered`].
const OFFERED_KEY: &str = "page_catch_up_offered_v1:";

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Offered {
    /// Each as [`version_key`], so one edited again is offered again.
    sources: Vec<String>,
    /// Whether one could not be added: the page is not up to date then.
    left: bool,
}

/// One turn for an outdated page; the caller holds it. `reading` says there is
/// more to do on this page and nothing was written yet.
pub(crate) async fn catch_up(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    page_id: &str,
    knowledge_path: Option<&std::path::Path>,
) -> Result<RefreshOutcome, WenlanError> {
    let nothing = RefreshOutcome::default;
    // The fence first, so what is read after it is what it guards.
    let Some(fence) = db.try_get_page_fence(page_id).await? else {
        return Ok(nothing());
    };
    let Some(page) = db.get_page(page_id).await? else {
        return Ok(nothing());
    };
    if page.review_required || only_files(db, &page).await? {
        let reason = RefreshReason::SourceChanged;
        return refresh_page(db, llm, prompts, page_id, reason, knowledge_path).await;
    }
    if page.status != "active"
        || crate::truth_adapter::page_write_permit(db, page_id)
            .await?
            .is_none()
    {
        return Ok(nothing());
    }

    let changed = changed_sources(db, &page).await?;
    let key = format!("{OFFERED_KEY}{page_id}");
    let mut offered: Offered = db
        .get_app_metadata(&key)
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let next = changed
        .to_add
        .iter()
        .find(|source| !offered.sources.contains(&source.version_key()));
    if let Some(source) = next {
        let added = add(
            db,
            llm.as_ref(),
            prompts,
            &page,
            source,
            &fence,
            knowledge_path,
        )
        .await?;
        if added == Added::Moved {
            return Ok(nothing());
        }
        offered.sources.push(source.version_key());
        offered.left |= added == Added::Refused;
        db.set_app_metadata(&key, &serde_json::to_string(&offered)?)
            .await?;
        return Ok(RefreshOutcome {
            wrote: added == Added::Wrote,
            reading: added != Added::Wrote,
            ..nothing()
        });
    }

    let corrects = llm.corrects_sentences();
    if corrects && !offered.left && !changed.points.is_empty() {
        if let Some(report) = Box::pin(settle_changed_page(
            db,
            page_id,
            llm.as_ref(),
            knowledge_path,
        ))
        .await?
        {
            return Ok(RefreshOutcome {
                wrote: report.did_something(),
                acknowledged: !report.did_something(),
                ..nothing()
            });
        }
    }
    let settled = !offered.left
        && !changed.gone
        && !changed.unreadable
        && !changed.documents
        && !db.page_has_basis(page_id).await?
        && (corrects || !changed.edited);
    if settled {
        db.acknowledge_page_compile_at_fence(page_id, page.version, &fence, None)
            .await?;
        if let Some(path) = knowledge_path {
            crate::post_write::project_latest_page(db, page_id, path).await;
        }
        db.set_app_metadata(&key, "").await?;
        return Ok(RefreshOutcome {
            acknowledged: true,
            ..nothing()
        });
    }
    if offered.left {
        // Offered once more when a source changes next.
        db.set_app_metadata(&key, "").await?;
    }
    db.set_page_refresh_blocked_reason_at_fence(page_id, HELD, &fence)
        .await?;
    Ok(RefreshOutcome {
        discard_reason: Some(HELD.to_string()),
        ..nothing()
    })
}

/// Whether the page was written from files and nothing else.
async fn only_files(db: &MemoryDB, page: &Page) -> Result<bool, WenlanError> {
    let kinds = db.resolve_source_kinds(&page.source_memory_ids).await?;
    Ok(!kinds.is_empty() && kinds.values().all(|kind| kind == "external_file"))
}

/// A source whose text the page may not have yet.
pub(crate) struct SourceToAdd {
    pub(crate) id: String,
    pub(crate) text: String,
    pub(crate) last_modified: i64,
}

impl SourceToAdd {
    fn version_key(&self) -> String {
        format!("{}@{}", self.id, self.last_modified)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Added {
    Wrote,
    /// The page says all of it already, or it is about something else.
    Nothing,
    /// The model gave nothing that can be used.
    Refused,
    /// The page changed meanwhile.
    Moved,
}

async fn add(
    db: &MemoryDB,
    llm: &dyn LlmProvider,
    prompts: &PromptRegistry,
    page: &Page,
    source: &SourceToAdd,
    fence: &crate::db::PageFence,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Added, WenlanError> {
    let system_prompt = prompts.add_to_page.clone();
    let user_prompt = crate::post_ingest::growth_prompt(page, &source.text);
    if !fits_page_update(llm, &system_prompt, &user_prompt) {
        log::info!("[catch-up] page {}: a source is too long to add", page.id);
        return Ok(Added::Refused);
    }
    let answer = llm
        .generate(LlmRequest {
            system_prompt: Some(system_prompt),
            user_prompt,
            max_tokens: crate::post_ingest::PAGE_GROWTH_MAX_TOKENS,
            temperature: 0.1,
            label: Some("add_to_page".to_string()),
            timeout_secs: Some(crate::post_ingest::PAGE_GROWTH_TIMEOUT_SECS),
        })
        .await
        .map_err(|e| WenlanError::Llm(format!("page catch-up LLM: {e}")))?;
    let numbered = crate::citations::NumberedSource {
        index: 1,
        source_kind: "memory".to_string(),
        locator: source.id.clone(),
        text: source.text.clone(),
    };
    let (content, citations) = match add_to_page(page, &numbered, &answer) {
        Addition::Adds { content, citations } => (content, citations),
        Addition::Nothing => return Ok(Added::Nothing),
        Addition::Refused(why) => {
            log::warn!("[catch-up] page {} stays as it is: {why}", page.id);
            return Ok(Added::Refused);
        }
    };
    let written = crate::post_write::update_page_at_source_revision(
        db,
        &page.id,
        UpdatePageRequest {
            content,
            source_memory_ids: page.source_memory_ids.clone(),
            expected_version: None,
            caller_id: None,
            operation_id: None,
        },
        "page_growth",
        false,
        fence.source_revision,
        knowledge_path,
        citations,
    )
    .await;
    match written {
        Ok(result) if result.wrote => Ok(Added::Wrote),
        Ok(_) => Ok(Added::Moved),
        Err(WenlanError::Validation(why)) => {
            log::warn!("[catch-up] page {} stays as it is: {why}", page.id);
            Ok(Added::Refused)
        }
        Err(error) => Err(error),
    }
}
