// SPDX-License-Identifier: Apache-2.0
//! The protecting half of the M5 exposure contract.
//!
//! PR-B installed the decision (`truth_contract`), the durable substrate
//! (`db::truth_exposure`) and the wire guard (`wenlan-server::truth_guard`). What
//! it did not install was anything that *acts* on the verdict: `page_visibility`
//! had exactly one production caller, the projection invariant, which deletes
//! files. The destructive half was wired and the protective half was not, so
//! advancing the cutover generation would have evicted pages from the vault while
//! every page route kept serving them.
//!
//! This module is that missing half: four operations, each taking the grant the
//! guard resolved, that every page-bearing reader routes its pages through.
//!
//! | operation | shape | callers |
//! |---|---|---|
//! | [`filter_pages`] | `Vec<Page>` -> `Vec<Page>` | list + search readers |
//! | [`filter_page`] | `Option<Page>` -> `Option<Page>` | by-id readers |
//! | [`filter_page_refs`] | `Vec<T>` keyed by page id -> `Vec<T>` | revisions, links, changes, retrievals |
//! | [`page_write_permit`] | one page id -> [`PagePermit`] | projection writes, exports, re-distillation |
//! | [`redact_page_activity_detail`] | rows naming a page with no id -> blanked | `/api/activities` |
//!
//! Which pages AI tools read is checked even at generation 0. The generation is
//! advanced by the ceremony, which comes after this, deliberately.
//!
//! Binding spec: `docs/plans/2026-07-28-m5-prc-adapters.md`.

use crate::db::{MemoryDB, ScopedPageVersion};
use crate::pages::Page;
use crate::read_scope::ReadScope;
use crate::truth_contract::{TruthGrant, Visibility};
use crate::WenlanError;
use std::collections::HashMap;

/// Put both axes on a page. **`page.truth` is written here and nowhere else.**
///
/// Two callers reach it and they want opposite things with the prose: the
/// collection reduction below, which strips the page down to an entry, and the
/// named-page path in [`filter_pages`], which leaves it whole. What they share
/// is that the client asked for state and is contracted to render it, so the
/// mint stays one function and "which code can put axes on the wire" stays a
/// one-line answer.
fn with_truth(mut page: Page, truth: wenlan_types::pages::PageTruth) -> Page {
    page.truth = Some(truth);
    page
}

/// Strip every prose-bearing field, keep identity and state.
///
/// What survives is what `TruthGrant::CollectionEntries` is defined to allow:
/// the page ID, its title, and both truth axes. Everything a reader could quote
/// goes -- summary, body, citations, changelog, the delta summary, and the
/// stale/rebuild strings, which name why a page changed and are prose about the
/// page even though they are not the page.
///
/// An entry without both axes is the unearned trust this whole rung exists to
/// prevent, so the reduction hands straight to [`with_truth`] rather than being
/// able to produce one without them.
fn reduce_to_entry(mut page: Page, truth: wenlan_types::pages::PageTruth) -> Page {
    page.summary = None;
    page.content = String::new();
    page.citations = Vec::new();
    page.changelog = None;
    page.last_delta_summary = None;
    page.stale_reason = None;
    page.pending_rebuild = None;
    // Source IDs are not prose, but they are the join key back to the memories a
    // provisional page was distilled from, and handing them out turns a listing
    // into a retrieval plan.
    page.source_memory_ids = Vec::new();
    with_truth(page, truth)
}

/// The verdict for a batch, plus the axes for every page that must arrive
/// carrying them.
///
/// One `page_visibility` call always; a second query for the axes only when
/// this call actually owes some, which happens on a marked collection or
/// named-page call after the cutover and never before it. The returned map is
/// total over the pages that owe axes and empty of everything else, so
/// [`filter_pages`] can read "is this id in the map" as "does this page get
/// axes" without re-deriving the rule.
async fn verdicts(
    db: &MemoryDB,
    grant: &TruthGrant,
    ids: &[String],
) -> Result<
    (
        HashMap<String, Visibility>,
        HashMap<String, wenlan_types::pages::PageTruth>,
    ),
    WenlanError,
> {
    let visibility = db.page_visibility(grant, ids).await?;

    // Every entry the reduction is about to create. An entry without both axes
    // is what the collection carve-out exists to forbid.
    let mut owed: Vec<String> = visibility
        .iter()
        .filter(|(_, v)| **v == Visibility::EntryOnly)
        .map(|(id, _)| id.clone())
        .collect();

    // Plus every page this call itself named and may see whole -- the other
    // half of what `NamedPages` is defined to be: "Full prose, both axes, for
    // exactly these page IDs". A page that survives on its own support while
    // riding along in the same batch was never named and gets nothing, the same
    // boundary that stops the grant from opening it.
    if let TruthGrant::NamedPages(named) = grant.base() {
        let named_and_open: Vec<String> = ids
            .iter()
            .filter(|id| named.contains(id))
            .filter(|id| visibility.get(id.as_str()) == Some(&Visibility::Full))
            .cloned()
            .collect();
        // Gated on the generation, unlike the entry half, which needs no gate
        // because `page_visibility` answers `Full` for everything at 0 and so
        // produces no entries. Without a gate here every named page would come
        // back `supported: false` while the adapters are still meant to be
        // inert -- a verdict nobody has made, reported as one.
        if !named_and_open.is_empty() && db.truth_cutover_generation().await? > 0 {
            owed.extend(named_and_open);
        }
    }

    if owed.is_empty() {
        return Ok((visibility, HashMap::new()));
    }

    // Defaulted here rather than at the call site, so a page with no
    // `page_truth_state` row still arrives with both axes rather than silently
    // with none. Post-migration that absence is the normal case.
    let states = db.page_truth_states(&owed).await?;
    let axes =
        owed.into_iter()
            .map(|id| {
                let truth = states.get(&id).map_or_else(unknown_axes, |state| {
                    wenlan_types::pages::PageTruth {
                        supported: state.supported(),
                        support: wire_support(state.support),
                        human_reviewed: state.human_reviewed,
                    }
                });
                (id, truth)
            })
            .collect();
    Ok((visibility, axes))
}

/// The axes for a page that has no `page_truth_state` row.
///
/// Unsupported and unreviewed. The absence of a support record is not evidence
/// of support, and post-migration that absence is the normal case rather than an
/// anomaly -- so the default has to be the restrictive one, not "we do not know".
fn unknown_axes() -> wenlan_types::pages::PageTruth {
    wenlan_types::pages::PageTruth {
        supported: false,
        support: wenlan_types::pages::PageSupport::Unevaluated,
        human_reviewed: false,
    }
}

fn wire_support(support: crate::truth_contract::Support) -> wenlan_types::pages::PageSupport {
    use crate::truth_contract::Support;
    use wenlan_types::pages::PageSupport;
    match support {
        Support::Supported => PageSupport::Supported,
        Support::Unsupported => PageSupport::Unsupported,
        Support::Unevaluated => PageSupport::Unevaluated,
    }
}

/// Reduce a page batch to what this call may see.
///
/// `Hidden` drops the page entirely -- not its title, not an ID with content
/// hanging off it. `EntryOnly` reduces it. `Full` keeps every field, and gains
/// both axes when the call named that page: the grant's own definition is
/// "full prose, both axes", and serving the prose alone left a client that
/// declared the contract and gestured with no way to tell a supported page from
/// a provisional one.
///
/// A page whose ID somehow carries no verdict is dropped rather than served: the
/// map is total over its input by construction, so this only fires if that ever
/// stops being true, and a missing verdict is not permission.
pub async fn filter_pages(
    db: &MemoryDB,
    grant: &TruthGrant,
    pages: Vec<Page>,
) -> Result<Vec<Page>, WenlanError> {
    if pages.is_empty() {
        return Ok(pages);
    }
    let ids: Vec<String> = pages.iter().map(|p| p.id.clone()).collect();
    let (visibility, axes) = verdicts(db, grant, &ids).await?;
    Ok(pages
        .into_iter()
        .filter(|page| grant.allows_page(&page.content))
        .filter_map(|page| match visibility.get(&page.id) {
            // Present in `axes` means this call owes the page its state --
            // which for a `Full` page is exactly "the call named it, after the
            // cutover". Absent leaves the pre-M5 wire untouched, which is what
            // every automatic reader gets.
            Some(Visibility::Full) => Some(match axes.get(&page.id) {
                Some(truth) => with_truth(page, *truth),
                None => page,
            }),
            Some(Visibility::EntryOnly) => {
                let truth = axes.get(&page.id).copied().unwrap_or_else(unknown_axes);
                Some(reduce_to_entry(page, truth))
            }
            _ => None,
        })
        .collect())
}

/// The by-id form. `None` in, `None` out; hidden in, `None` out.
///
/// Collapsing hidden to `None` is what makes the by-id readers return their
/// existing 404 rather than needing a new status of their own -- and a 404 is
/// the honest answer, because for this caller the page is not there.
pub async fn filter_page(
    db: &MemoryDB,
    grant: &TruthGrant,
    page: Option<Page>,
) -> Result<Option<Page>, WenlanError> {
    let Some(page) = page else {
        return Ok(None);
    };
    Ok(filter_pages(db, grant, vec![page])
        .await?
        .into_iter()
        .next())
}

/// Drop every item whose page the caller may not see in full.
///
/// For things that hang off a page rather than being one: revisions, links,
/// changelog entries, retrieval records, map nodes. There is no entry form for
/// these -- a revision body is prose and a link exposes a title -- so anything
/// short of `Full` drops. `EntryOnly` is a carve-out for listings of pages, not
/// a licence to serve their contents in another shape.
pub async fn filter_page_refs<T>(
    db: &MemoryDB,
    grant: &TruthGrant,
    items: Vec<T>,
    page_id: impl Fn(&T) -> &str,
) -> Result<Vec<T>, WenlanError> {
    if items.is_empty() {
        return Ok(items);
    }
    let ids: Vec<String> = items.iter().map(|i| page_id(i).to_string()).collect();
    let visibility = db.page_visibility(grant, &ids).await?;
    Ok(items
        .into_iter()
        .filter(|item| visibility.get(page_id(item)) == Some(&Visibility::Full))
        .collect())
}

/// Recheck truth visibility and the scoped page state after reading a snapshot.
pub async fn filter_page_refs_at_scoped_state<T>(
    db: &MemoryDB,
    grant: &TruthGrant,
    items: Vec<T>,
    scope: &ReadScope,
    candidate_states: &HashMap<String, ScopedPageVersion>,
    page_id: impl Fn(&T) -> &str,
) -> Result<Vec<T>, WenlanError> {
    if items.is_empty() {
        return Ok(items);
    }
    let ids = items
        .iter()
        .map(|item| page_id(item).to_string())
        .collect::<Vec<_>>();
    let current = db.scoped_page_versions(&ids, scope).await?;
    let visible = filter_page_refs(db, grant, items, &page_id).await?;
    let after = db.scoped_page_versions(&ids, scope).await?;
    Ok(visible
        .into_iter()
        .filter(|item| {
            let id = page_id(item);
            candidate_states.get(id).is_some_and(|candidate| {
                current.get(id) == Some(candidate) && after.get(id) == Some(candidate)
            })
        })
        .collect())
}

/// Proof that one page may be written where an automatic reader will find it.
///
/// Minted only by [`page_write_permit`] -- the field is private, so a caller
/// cannot fabricate one, and a write path that takes `&PagePermit` cannot be
/// reached without having asked. That is the point: the projection write, the
/// export write and the re-distillation lane all sit outside the request path,
/// where there is no guard to forget to call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagePermit {
    page_id: String,
}

impl PagePermit {
    /// Which page this permit is for. A write path must check it against the
    /// page in hand; a permit for page A is not permission to write page B.
    pub fn page_id(&self) -> &str {
        &self.page_id
    }
}

/// May this page be written somewhere an automatic reader can reach it?
///
/// `Automatic` is the only honest grant here. These are not request paths: a
/// projection file, an exported vault entry and a re-distilled body are all read
/// later by someone who declared no contract and made no gesture, so the write
/// has to satisfy the reader who will show up, not the process doing the writing.
///
/// `None` means no. It is not an error -- declining to project an unsupported
/// page is the contract working, and callers log it and move on.
///
/// # The fence
///
/// While a cutover is `preparing`, every page write is refused regardless of the
/// page's truth state. Pages are projected at runtime, so without this a page
/// written mid-ceremony would land in the vault behind the pass that just
/// examined it -- the one file nobody ever ruled on. An unreadable fence refuses
/// too, by propagating: an indeterminate fence is exactly the state where
/// letting writers through is unsafe.
pub async fn page_write_permit(
    db: &MemoryDB,
    page_id: &str,
) -> Result<Option<PagePermit>, WenlanError> {
    if db.cutover_fence().await?.phase == crate::db::CutoverPhase::Preparing {
        return Ok(None);
    }
    let ids = vec![page_id.to_string()];
    let visibility = db.page_visibility(&TruthGrant::Automatic, &ids).await?;
    Ok(if visibility.get(page_id) == Some(&Visibility::Full) {
        Some(PagePermit {
            page_id: page_id.to_string(),
        })
    } else {
        None
    })
}

/// Blank page activity detail after cutover and remove page opens that the
/// request's grant cannot see in full. Historical detail is still ambiguous,
/// even when a matching page can be found, so it remains conservatively blanked.
pub async fn redact_page_activity_detail(
    db: &MemoryDB,
    grant: &TruthGrant,
    mut rows: Vec<wenlan_types::memory::AgentActivityRow>,
) -> Result<Vec<wenlan_types::memory::AgentActivityRow>, WenlanError> {
    let cutover = db.truth_cutover_generation().await? >= 1;
    if !cutover && !grant.is_tool() {
        return Ok(rows);
    }
    let mut ids: Vec<String> = rows
        .iter()
        .flat_map(|row| row.opens.iter())
        .filter(|item| item.kind == wenlan_types::memory::ActivityOpenKind::Page)
        .map(|item| item.id.clone())
        .collect();
    for row in &rows {
        if matches!(
            row.action.as_str(),
            "page_read" | "skill_read" | "skill_reported"
        ) {
            ids.extend(
                row.memory_ids
                    .as_deref()
                    .unwrap_or_default()
                    .split(',')
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned),
            );
        }
    }
    let mut possible_page_ids = Vec::new();
    for row in &rows {
        if matches!(
            row.action.as_str(),
            "page_create" | "page_update" | "page_grow"
        ) {
            if let Some(id) = row
                .memory_ids
                .as_deref()
                .and_then(|ids| ids.split(',').next())
                .map(str::trim)
            {
                if !id.is_empty() {
                    possible_page_ids.push(id.to_owned());
                }
            }
        }
    }
    let page_ids = db.existing_browse_page_ids(&possible_page_ids).await?;
    ids.extend(page_ids);
    let visibility = db.page_visibility(grant, &ids).await?;
    let hidden: std::collections::HashSet<String> = ids
        .iter()
        .filter(|id| visibility.get(*id) != Some(&Visibility::Full))
        .cloned()
        .collect();
    if grant.is_tool() {
        rows.retain(|row| {
            !matches!(
                row.action.as_str(),
                "page_read"
                    | "page_create"
                    | "page_update"
                    | "page_grow"
                    | "skill_read"
                    | "skill_reported"
            ) || !row
                .memory_ids
                .as_deref()
                .unwrap_or_default()
                .split(',')
                .any(|id| hidden.contains(id.trim()))
        });
    }
    let titles = db.stopped_activity_titles(grant).await?;
    for row in &mut rows {
        if row
            .detail
            .as_ref()
            .is_some_and(|detail| titles.iter().any(|title| detail.contains(title)))
        {
            row.detail = None;
        }
        if !hidden.is_empty() {
            let has_hidden_id = row
                .memory_ids
                .as_deref()
                .unwrap_or_default()
                .split(',')
                .any(|id| hidden.contains(id.trim()));
            if let Some(ids) = &row.memory_ids {
                let retained = ids
                    .split(',')
                    .filter(|id| !hidden.contains(id.trim()))
                    .collect::<Vec<_>>()
                    .join(",");
                row.memory_ids = (!retained.is_empty()).then_some(retained);
            }
            if matches!(row.action.as_str(), "skill_read" | "skill_reported") && has_hidden_id {
                row.detail = None;
            }
        }
        if cutover && row.action.starts_with("page_") {
            row.detail = None;
        }
        row.opens.retain(|item| {
            item.kind != wenlan_types::memory::ActivityOpenKind::Page
                || visibility.get(&item.id) == Some(&Visibility::Full)
        });
    }
    Ok(rows)
}

#[cfg(test)]
#[path = "truth_adapter_test.rs"]
mod tests;
