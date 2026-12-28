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

use std::collections::HashSet;
use std::sync::Arc;

use crate::authorship::sentence_units;
use crate::contradiction_fix::{changed_sources, check_again, settle_changed_page, HELD};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::llm_provider::{LlmProvider, LlmRequest};
use crate::page_addition::{add_to_page, Addition};
use crate::page_fit::{self, Fit};
use crate::pages::Page;
use crate::prompts::PromptRegistry;
use crate::synthesis::distill::{fits_page_update, refresh_page, RefreshOutcome, RefreshReason};
use wenlan_types::requests::UpdatePageRequest;

/// By page, the sources whose text was offered to it, as [`Offered`]. It is
/// kept when the page is up to date: a passage someone took out again by
/// restoring an earlier version is not added a second time.
const OFFERED_KEY: &str = "page_catch_up_offered_v1:";

/// Each source as [`SourceToAdd::version_key`], so one edited again is offered
/// again.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Offered {
    sources: Vec<String>,
    /// Those that could not be added: the page is not up to date while one is
    /// among what changed. Each is offered twice, as one answer can go wrong.
    refused: Vec<String>,
    /// Those read against the page that belong on it, to be added next.
    #[serde(default)]
    fits: Vec<String>,
    /// The sentences added from sources that looked alike, by their hash.
    #[serde(default)]
    added: Vec<String>,
}

async fn offered(db: &MemoryDB, page_id: &str) -> Result<Offered, WenlanError> {
    Ok(db
        .get_app_metadata(&format!("{OFFERED_KEY}{page_id}"))
        .await?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

/// What the background added to the page from sources that looked alike, as
/// the hashes of its sentences.
pub(crate) async fn added(db: &MemoryDB, page_id: &str) -> Result<Vec<String>, WenlanError> {
    Ok(offered(db, page_id).await?.added)
}

/// What is left of the news for a page.
pub(crate) struct News<'a> {
    /// The next source to offer to it.
    pub(crate) next: Option<&'a SourceToAdd>,
    /// Whether one could not be added.
    pub(crate) refused: bool,
}

pub(crate) async fn news<'a>(
    db: &MemoryDB,
    page_id: &str,
    to_add: &'a [SourceToAdd],
) -> Result<News<'a>, WenlanError> {
    let offered = offered(db, page_id).await?;
    let among = |list: &[String], source: &SourceToAdd| list.contains(&source.version_key());
    Ok(News {
        next: to_add.iter().find(|s| !among(&offered.sources, s)),
        refused: to_add.iter().any(|s| among(&offered.refused, s)),
    })
}

/// Offer `source` to the page and remember that.
async fn add_next(
    db: &MemoryDB,
    llm: &dyn LlmProvider,
    prompts: &PromptRegistry,
    page: &Page,
    source: &SourceToAdd,
    fence: &crate::db::PageFence,
    knowledge_path: Option<&std::path::Path>,
) -> Result<Added, WenlanError> {
    let version = source.version_key();
    let unread = source.matched && !offered(db, &page.id).await?.fits.contains(&version);
    // One call to the model a turn is all the background gives a page, so a
    // memory that belongs is added at the next one.
    let added = if unread {
        match page_fit::fit(db, llm, page, &source.text).await? {
            Fit::Yes => Added::Belongs,
            Fit::No => Added::Nothing,
            Fit::Unread => Added::Refused,
        }
    } else {
        add(db, llm, prompts, page, source, fence, knowledge_path).await?
    };
    if added != Added::Moved {
        let mut offered = offered(db, &page.id).await?;
        if added == Added::Wrote && source.matched {
            let hashes = |text: &str| -> HashSet<String> {
                sentence_units(text).into_iter().map(|u| u.hash).collect()
            };
            if let Some(now) = db.get_page(&page.id).await? {
                let new = &hashes(&now.content) - &hashes(&page.content);
                offered.added.extend(new);
            }
        }
        let twice = offered.refused.contains(&version);
        if added == Added::Belongs {
            offered.fits.push(version);
        } else if added == Added::Refused && !twice {
            offered.refused.push(version);
        } else {
            if added != Added::Refused {
                offered.refused.retain(|refused| *refused != version);
            }
            offered.fits.retain(|fits| *fits != version);
            offered.sources.push(version);
        }
        let key = format!("{OFFERED_KEY}{}", page.id);
        db.set_app_metadata(&key, &serde_json::to_string(&offered)?)
            .await?;
    }
    Ok(added)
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
    let news = news(db, page_id, &changed.to_add).await?;
    if let Some(source) = news.next {
        let added = add_next(
            db,
            llm.as_ref(),
            prompts,
            &page,
            source,
            &fence,
            knowledge_path,
        )
        .await?;
        return Ok(RefreshOutcome {
            wrote: added == Added::Wrote,
            reading: matches!(added, Added::Belongs | Added::Nothing | Added::Refused),
            ..nothing()
        });
    }
    let corrects = llm.corrects_sentences();
    if corrects {
        let settle = settle_changed_page(db, page_id, llm.as_ref(), knowledge_path);
        if let Some(report) = Box::pin(settle).await? {
            return Ok(RefreshOutcome {
                wrote: report.did_something(),
                acknowledged: !report.did_something(),
                ..nothing()
            });
        }
    }
    let settled = !news.refused
        && !changed.incomplete()
        && !db.page_has_basis(page_id).await?
        && (corrects || !changed.edited);
    if settled {
        db.acknowledge_page_compile_at_fence(page_id, page.version, &fence, None)
            .await?;
        if let Some(path) = knowledge_path {
            crate::post_write::project_latest_page(db, page_id, path).await;
        }
        return Ok(RefreshOutcome {
            acknowledged: true,
            ..nothing()
        });
    }
    db.set_page_refresh_blocked_reason_at_fence(page_id, HELD, &fence)
        .await?;
    check_again(db, page_id).await?;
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
    /// Put on the page after it was written, with nothing on it to correct.
    pub(crate) put_on_since: bool,
    /// Put there because it looked like the page's subject, so it is read
    /// against the page first.
    pub(crate) matched: bool,
}

impl SourceToAdd {
    fn version_key(&self) -> String {
        format!("{}@{}", self.id, self.last_modified)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Added {
    Wrote,
    /// Nothing yet: it was read against the page and is about its subject.
    Belongs,
    /// The page says all of it already, or it is about something else.
    Nothing,
    /// The model gave nothing that can be used, or the page takes nothing now.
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
            // The exact page it was written for, so it lands on one the person
            // edited too.
            expected_version: Some(page.version),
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
        Ok(result) if result.gated => Ok(Added::Refused),
        Ok(_) => Ok(Added::Moved),
        Err(WenlanError::Conflict(_)) => Ok(Added::Moved),
        Err(WenlanError::Validation(why)) => {
            log::warn!("[catch-up] page {} stays as it is: {why}", page.id);
            Ok(Added::Refused)
        }
        Err(error) => Err(error),
    }
}
