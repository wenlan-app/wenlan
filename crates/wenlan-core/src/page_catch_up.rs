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
//! is only a card the person decides on. "Update from sources" follows the
//! same rules ([`catch_up_now`]).

use std::collections::HashSet;
use std::sync::Arc;

use crate::authorship::sentence_units;
use crate::contradiction_fix::{
    changed_sources, check_again, settle_changed_page, HELD, SOURCE_REMOVED, WAITS_FOR_AI_TOOL,
};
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
    turn(db, llm, prompts, page_id, knowledge_path, false).await
}

/// `asked`: the person pressed "Update from sources", so it also takes pages
/// that wait ([`crate::page_waits`]).
async fn turn(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    page_id: &str,
    knowledge_path: Option<&std::path::Path>,
    asked: bool,
) -> Result<RefreshOutcome, WenlanError> {
    let nothing = RefreshOutcome::default;
    // The fence first, so what is read after it is what it guards.
    let Some(fence) = db.try_get_page_fence(page_id).await? else {
        return Ok(nothing());
    };
    let Some(page) = db.get_page(page_id).await? else {
        return Ok(nothing());
    };
    if !asked && page.status == "active" {
        if let Some(waits) = crate::page_waits::waits(db, &page).await? {
            db.set_page_refresh_blocked_reason_at_fence(page_id, HELD, &fence)
                .await?;
            return Ok(left(waits.why()));
        }
    }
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

    let changed = changed_sources(db, &page, asked).await?;
    let news = news(db, page_id, &changed.to_add).await?;
    let corrects = llm.corrects_sentences();
    if let Some(source) = news.next.filter(|_| corrects) {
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
    if corrects {
        let settle = settle_changed_page(db, page_id, llm.as_ref(), knowledge_path, asked);
        if let Some(report) = Box::pin(settle).await? {
            return Ok(RefreshOutcome {
                wrote: report.did_something(),
                acknowledged: !report.did_something(),
                gated: report.staged > 0,
                suggested: report.proposed,
                ..nothing()
            });
        }
    }
    let settled = news.next.is_none()
        && !news.refused
        && !changed.incomplete()
        && !db.page_has_basis(page_id).await?
        && crate::contradiction_fix::open_points(db, &page)
            .await?
            .is_empty()
        && (corrects || !changed.edited)
        && !crate::steep::says_what_was_cut(db, page_id).await?;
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
    let why = if corrects { HELD } else { WAITS_FOR_AI_TOOL };
    db.set_page_refresh_blocked_reason_at_fence(page_id, why, &fence)
        .await?;
    check_again(db, page_id).await?;
    Ok(RefreshOutcome {
        discard_reason: Some(why.to_string()),
        ..nothing()
    })
}

/// How long one "Update from sources" goes on starting new turns: someone waits
/// for it, and the app gives up after ten minutes.
const WHEN_ASKED: std::time::Duration = std::time::Duration::from_secs(240);

/// Most turns it takes, for a page no turn can finish.
const TURNS_WHEN_ASKED: usize = 24;

/// "Update from sources": the turns the background would take one by one, in
/// one go. Asking does not let a model do more to the page than it may by
/// itself. What is left stays marked, and the next press goes on from there.
pub(crate) async fn catch_up_now(
    db: &MemoryDB,
    llm: &Arc<dyn LlmProvider>,
    prompts: &PromptRegistry,
    page_id: &str,
    knowledge_path: Option<&std::path::Path>,
) -> Result<RefreshOutcome, WenlanError> {
    let missing = || WenlanError::Validation(format!("page '{page_id}' does not exist"));
    let before = db.get_page(page_id).await?.ok_or_else(missing)?;
    // Pages it follows, unlike memories, can only be read by writing it again.
    // That is a card the person decides on, and never a job for a model that
    // may not judge the page.
    let as_a_card =
        before.review_required || (llm.corrects_sentences() && db.page_has_basis(page_id).await?);
    if before.status != "active" || as_a_card || only_files(db, &before).await? {
        let reason = RefreshReason::UserForced;
        return refresh_page(db, llm, prompts, page_id, reason, knowledge_path).await;
    }
    match before.stale_reason.as_deref() {
        Some("source_updated") => {}
        // Marked for something adding and correcting cannot settle.
        Some(SOURCE_REMOVED) => return Ok(left(SOURCE_REMOVED)),
        Some(_) => return Ok(left(HELD)),
        None if db.has_page_sources_changed(&before).await? => {
            db.set_page_stale(page_id, "source_updated").await?;
        }
        None => {
            return Ok(RefreshOutcome {
                acknowledged: true,
                ..RefreshOutcome::default()
            })
        }
    }

    let started = std::time::Instant::now();
    let mut all = RefreshOutcome::default();
    for _ in 0..TURNS_WHEN_ASKED {
        let Some(_hold) = crate::steep::hold_for_automatic(db, page_id) else {
            if all.wrote {
                break;
            }
            return Err(WenlanError::Conflict(
                "Wenlan or an AI tool is updating this page right now. Try again in a few minutes."
                    .into(),
            ));
        };
        let turn = match turn(db, llm, prompts, page_id, knowledge_path, true).await {
            Ok(turn) => turn,
            // What landed before it stays, and is what the person is told.
            Err(error) if all.wrote => {
                log::warn!("[catch-up] page {page_id} is only updated in part: {error}");
                break;
            }
            Err(error) => return Err(error),
        };
        all.wrote |= turn.wrote;
        all.gated |= turn.gated;
        all.suggested += turn.suggested;
        if !(turn.wrote || turn.reading) || started.elapsed() > WHEN_ASKED {
            break;
        }
    }
    // A turn also counts as one when it only filed a suggestion or only
    // checked, so what the person is told is read off the page.
    let after = db.get_page(page_id).await?.ok_or_else(missing)?;
    all.wrote = after.content != before.content;
    if after.stale_reason.is_some() {
        all.discard_reason =
            left(after.refresh_blocked_reason.as_deref().unwrap_or(HELD)).discard_reason;
    } else {
        all.acknowledged = !all.wrote && !all.gated && all.suggested == 0;
    }
    Ok(all)
}

fn left(why: &str) -> RefreshOutcome {
    RefreshOutcome {
        discard_reason: Some(why.to_string()),
        ..RefreshOutcome::default()
    }
}

/// Whether the page was written from files and nothing else.
pub(crate) async fn only_files(db: &MemoryDB, page: &Page) -> Result<bool, WenlanError> {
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
