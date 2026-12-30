// SPDX-License-Identifier: Apache-2.0
//! Which outdated pages Wenlan leaves as they are, marked (UX-ASK-10).
//!
//! A page is brought up to date by itself, by Steep or in a chat only after a
//! new decision, a corrected fact or an edited file. The rest keep their text
//! and their mark, and say why. "Update from sources", which the person
//! presses, does what it did.
use crate::contradiction_fix::changed_sources;
use crate::db::source_lines::{memory_key, Sentences};
use crate::db::MemoryDB;
use crate::pages::Page;
use crate::WenlanError;
use std::collections::{BTreeSet, HashMap};

/// Why a page waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waits {
    SourceGone,
    LinesGone,
    NewDetail,
    BasisChanged,
}

impl Waits {
    pub fn why(self) -> &'static str {
        match self {
            Self::SourceGone => {
                "A source of this page, or a part of one, was removed or is on hold, and nothing \
                 took its place. Wenlan leaves the page as it is, marked."
            }
            Self::LinesGone => {
                "Something this page says is gone from its source, and nothing there took its \
                 place. Wenlan leaves the page as it is, marked."
            }
            Self::NewDetail => {
                "Something new about this was saved. It is no new decision and corrects nothing \
                 Wenlan knows of, so Wenlan leaves the page as it is, marked."
            }
            Self::BasisChanged => {
                "A page this one builds on changed. Wenlan leaves this page as it is, marked."
            }
        }
    }

    /// Whether not even a decision that contradicts the page changes it.
    pub(crate) fn whole_page(self) -> bool {
        matches!(self, Self::SourceGone | Self::LinesGone)
    }
}

/// Set to "on" once a test on unseen pages passed and the person said yes:
/// then no page waits for what stands here.
pub const MORE_PAGES_KEY: &str = "page_updates_beyond_simple_cases";

pub(crate) async fn more_pages(db: &MemoryDB) -> Result<bool, WenlanError> {
    Ok(db.get_app_metadata(MORE_PAGES_KEY).await?.as_deref() == Some("on"))
}

/// Why this outdated page stays as it is; `None` when it may be updated. Work
/// for changed code is not asked about: a file was edited.
pub(crate) async fn waits(db: &MemoryDB, page: &Page) -> Result<Option<Waits>, WenlanError> {
    if more_pages(db).await? {
        return Ok(None);
    }
    match page.stale_reason.as_deref() {
        Some("source_removed") => return Ok(Some(Waits::SourceGone)),
        Some("source_updated") => {}
        _ => {
            let changed = crate::steep::basis_changed(db, page).await?;
            return Ok(changed.then_some(Waits::BasisChanged));
        }
    }
    let ids = crate::steep::current_source_ids(db, page).await?;
    if source_gone(db, page, &ids).await? {
        return Ok(Some(Waits::SourceGone));
    }
    if lines_gone(db, page, &ids).await? {
        return Ok(Some(Waits::LinesGone));
    }
    let detail = changed_sources(db, page, false).await?.only_new_detail;
    Ok(detail.then_some(Waits::NewDetail))
}

/// Whether a source can't be read any more and none that stands took its
/// place. One forgotten or put on hold before the page was last written is
/// settled.
async fn source_gone(db: &MemoryDB, page: &Page, ids: &[String]) -> Result<bool, WenlanError> {
    let read = db.get_refresh_source_contents_by_ids(ids).await?;
    let kinds = db.resolve_source_kinds(ids).await?;
    let compiled =
        chrono::DateTime::parse_from_rfc3339(&page.last_compiled).map_or(0, |at| at.timestamp());
    let lately = db.forgotten_since(ids, compiled).await?;
    let ever = db.forgotten_since(ids, 0).await?;
    for id in ids {
        if read.iter().any(|(known, _)| known == id) {
            continue;
        }
        let kind = kinds.get(id).map_or("memory", String::as_str);
        let mut settled = ever.contains(id) && !lately.contains(id);
        if !settled && kind == "memory" && !lately.contains(id) {
            // On hold since before the page was written.
            settled = db.holds_changed_since(id, 0).await? > 0
                && db.holds_changed_since(id, compiled).await? == 0;
        }
        if settled || !matches!(kind, "memory" | "external_file") {
            continue;
        }
        if !db.replaced_by_one_that_stands(id).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the page says something its sources stopped saying, without a new
/// wording or a new decision in its place. In doubt, yes.
async fn lines_gone(db: &MemoryDB, page: &Page, ids: &[String]) -> Result<bool, WenlanError> {
    let cut = crate::steep::said_no_more(db, page).await?;
    if cut.is_empty() {
        return Ok(false);
    }
    let noted = db.lines_sources_said(page).await?;
    let now: Vec<Sentences> = db
        .get_refresh_source_contents_by_ids(ids)
        .await?
        .into_iter()
        .map(|(id, text)| Sentences::new(&id, &text))
        .collect();
    let mut corrected: HashMap<String, bool> = HashMap::new();
    let view = crate::sentences::page_sentences(db, &page.id).await?;
    let gone = view.sentences.iter();
    let mut old_words = Vec::new();
    let mut unexplained = Vec::new();
    'lines: for sentence in gone.filter(|s| !s.protected && cut.contains(&s.text)) {
        let said = noted.get(&sentence.hash);
        if let Some(old) = said.and_then(|said| said.new_wording(&now, &sentence.text)) {
            old_words.push(old);
            continue;
        }
        let from: BTreeSet<String> = match said {
            Some(said) if !said.from.is_empty() => said.from.clone(),
            _ => sentence
                .citations
                .iter()
                .map(|cite| cite.locator.clone())
                .collect(),
        };
        for id in &from {
            let known = match corrected.get(id) {
                Some(known) => *known,
                None => {
                    let known = db.replaced_by_one_that_stands(id).await?
                        || noted.get(&memory_key(id)).is_some_and(|was| {
                            now.iter().any(|source| {
                                source.source_id == *id && source.all_new(&was.before)
                            })
                        });
                    corrected.insert(id.clone(), known);
                    known
                }
            };
            if known {
                continue 'lines;
            }
        }
        unexplained.push(&sentence.text);
    }
    // The page can say the same old value in more than one line.
    Ok(unexplained
        .iter()
        .any(|line| !old_words.iter().any(|old| old.explain(&now, line))))
}

/// Whether a new memory may be added to this page: only a decision, and only
/// where a decision may change it.
pub(crate) async fn may_grow(
    db: &MemoryDB,
    page: &Page,
    memory_id: &str,
) -> Result<bool, WenlanError> {
    if more_pages(db).await? {
        return Ok(true);
    }
    let kind = db.get_memory_type(memory_id).await?;
    Ok(kind.as_deref() == Some("decision")
        && !waits(db, page).await?.is_some_and(Waits::whole_page))
}

/// Those of `ids` that may be added to this page now ([`may_grow`]).
pub(crate) async fn that_may_grow(
    db: &MemoryDB,
    page_id: &str,
    ids: &[String],
) -> Result<Vec<String>, WenlanError> {
    let mut may = Vec::new();
    if let Some(page) = db.get_page(page_id).await? {
        for id in ids {
            if may_grow(db, &page, id).await? {
                may.push(id.clone());
            }
        }
    }
    Ok(may)
}

/// For the tests of the updates that wait for now.
#[cfg(test)]
pub(crate) async fn open_all(db: &MemoryDB) {
    db.set_app_metadata(MORE_PAGES_KEY, "on").await.unwrap();
}

#[cfg(test)]
#[path = "page_waits_test.rs"]
mod page_waits_test;
