// SPDX-License-Identifier: Apache-2.0
//! One history per page (UX-HIST-1/2).
//!
//! A page's history is one list of three kinds of change: the person's edits,
//! AI edits, and "a page this one relies on got a new version". The first two
//! come from the page's own changelog; the third is derived from the writes of
//! the pages it relies on (its `page_basis` rows), so nothing new is stored.
//! With `include_text` every edit carries the page text at that version and
//! every source update the source's text at its new version, so each entry can
//! be opened to see what changed.

use crate::db::{MemoryDB, PageHistoryEntry};
use crate::error::WenlanError;
use crate::pages::Page;
use crate::read_scope::ReadScope;
use std::collections::{HashMap, HashSet};
use wenlan_types::responses::{
    PageChangeDecision, PageChangelogEntry, PageHistoryItem, PageHistoryKind, PageHistorySource,
};

/// Versions read per page when texts or source updates are needed.
pub const HISTORY_SCAN: i64 = 1_000;

/// How long a run of the person's saves may span and still be listed as one
/// change. The editor saves each pause (650 ms), so without this every pause
/// is its own entry. Notion records one version per 10 minutes of active
/// editing: "A new version of a particular page will be recorded every 10
/// minutes as you actively edit it."
/// (https://www.notion.com/help/duplicate-delete-and-restore-content)
pub const SAVE_RUN_SECS: i64 = 10 * 60;

/// Writers whose saves are folded into one change: the editor and an edit of
/// the page's file. Both save on every pause.
pub(crate) fn folds(edited_by: Option<&str>) -> bool {
    matches!(edited_by, Some("manual_edit" | "fs_edit"))
}

/// Lists a run of the person's saves as one change (UX-HIST-3).
///
/// Only the list is folded. Every version stays stored under its own number,
/// so a citing note, a basis, a restore or a shared folder that names a
/// version still finds it. A run is consecutive versions by the same writer
/// whose first and last save are at most [`SAVE_RUN_SECS`] apart. The folded
/// entry is the run's last version; `first_version` names where it starts and
/// `changed_sentences` counts against the version before the run. `keep` are
/// versions that something else in the history points to (a version taken
/// from a shared folder names the one edited here); a run never hides them.
/// Putting a version back is its own change, so what it replaced stays listed.
pub fn fold_save_runs(
    mut items: Vec<PageHistoryItem>,
    rows: &[PageHistoryEntry],
    keep: &HashSet<i64>,
) -> Vec<PageHistoryItem> {
    items.sort_by_key(|item| item.version.unwrap_or(0));
    let mut out: Vec<PageHistoryItem> = Vec::with_capacity(items.len());
    // Where the open run starts: its first version and when that was saved.
    let mut run: Option<(i64, i64)> = None;
    for item in items {
        let joins = match (out.last(), run, item.version) {
            (Some(last), Some((_, started)), Some(version)) => {
                folds(item.edited_by.as_deref())
                    && last.edited_by == item.edited_by
                    && last.agent == item.agent
                    && last.version == Some(version - 1)
                    && !keep.contains(&(version - 1))
                    && !keep.contains(&version)
                    && item.restored_from.is_none()
                    && last.restored_from.is_none()
                    && item.at - started <= SAVE_RUN_SECS
            }
            _ => false,
        };
        if joins {
            let (first, _) = run.expect("a joined run is open");
            let mut merged = item;
            merged.first_version = Some(first);
            *out.last_mut().expect("a joined run has an entry") = merged;
        } else {
            run = match (folds(item.edited_by.as_deref()), item.version) {
                (true, Some(version)) => Some((version, item.at)),
                _ => None,
            };
            out.push(item);
        }
    }
    for folded in &mut out {
        if let Some(first) = folded.first_version {
            folded.changed_sentences = changed_between(rows, first - 1, folded.version);
        }
    }
    out
}

/// Folds the per-version feed's saves the way a page's history lists them
/// ([`fold_save_runs`], per page), newest first. A folded row is its run's
/// last version; `first_version` names where the run starts. `restored` names
/// the versions that put an earlier one back, by page: each stays its own row.
pub fn fold_version_changes(
    changes: Vec<wenlan_types::PageVersionChange>,
    restored: &HashMap<(String, i64), i64>,
) -> Vec<wenlan_types::PageVersionChange> {
    let mut by_page: HashMap<String, Vec<wenlan_types::PageVersionChange>> = HashMap::new();
    for change in changes {
        by_page
            .entry(change.page_id.clone())
            .or_default()
            .push(change);
    }
    let mut out = Vec::new();
    for (page_id, saves) in by_page {
        let title = saves[0].title.clone();
        let at_of: HashMap<i64, i64> = saves.iter().map(|save| (save.version, save.at)).collect();
        let items = saves
            .into_iter()
            .map(|save| PageHistoryItem {
                restored_from: restored.get(&(page_id.clone(), save.version)).copied(),
                left_out: Vec::new(),
                decision: None,
                kind: kind_of_edit(&save.edited_by),
                at: save.at,
                version: Some(save.version),
                edited_by: Some(save.edited_by),
                agent: None,
                delta_summary: None,
                text: None,
                source: None,
                changed_sentences: None,
                person_asked: None,
                first_version: None,
            })
            .collect();
        out.extend(
            fold_save_runs(items, &[], &HashSet::new())
                .into_iter()
                .map(|item| wenlan_types::PageVersionChange {
                    page_id: page_id.clone(),
                    title: title.clone(),
                    version: item.version.unwrap_or_default(),
                    at: item.at,
                    edited_by: item.edited_by.unwrap_or_default(),
                    first_version: item.first_version,
                    first_at: item
                        .first_version
                        .and_then(|first| at_of.get(&first).copied()),
                }),
        );
    }
    out.sort_by(|a, b| {
        b.at.cmp(&a.at)
            .then_with(|| a.page_id.cmp(&b.page_id))
            .then_with(|| b.version.cmp(&a.version))
    });
    out
}

/// Sentences changed from `before` to `after`; the page's empty start when
/// `before` is 0. `None` when either text is no longer kept.
fn changed_between(rows: &[PageHistoryEntry], before: i64, after: Option<i64>) -> Option<u32> {
    let after = rows.iter().find(|row| Some(row.version) == after)?;
    let before = if before <= 0 {
        ""
    } else {
        rows.iter()
            .find(|row| row.version == before)?
            .content
            .as_str()
    };
    Some(crate::authorship::changed_sentence_count(
        before,
        &after.content,
    ))
}

/// Changelog writers that are the person: the editor, an edit of the file,
/// and putting back an archived page.
pub fn kind_of_edit(edited_by: &str) -> PageHistoryKind {
    match edited_by {
        "manual_edit" | "fs_edit" | "restore" | "person_create" => PageHistoryKind::PersonEdit,
        // The person on another of their own computers.
        crate::shared_space::OWN_DEVICE_PERSON => PageHistoryKind::PersonEdit,
        // Another member of a shared Space, in person.
        _ if matches!(
            crate::shared_space::shared_writer(edited_by),
            Some((crate::shared_space::version::AuthorKind::Person, _))
        ) =>
        {
            PageHistoryKind::PersonEdit
        }
        _ => PageHistoryKind::AiEdit,
    }
}

/// How many sentences the write that produced `version` added, changed or
/// removed against the version before it. `rows` is the page's history,
/// newest first. `None` when `version` or the one before it is not in `rows`
/// (the first version counts every sentence as added).
pub fn changed_sentences_at(rows: &[PageHistoryEntry], version: i64) -> Option<u32> {
    let at = rows.iter().position(|row| row.version == version)?;
    let before = match rows.get(at + 1) {
        Some(row) => row.content.as_str(),
        None if version <= 1 => "",
        None => return None,
    };
    Some(crate::authorship::changed_sentence_count(
        before,
        &rows[at].content,
    ))
}

fn texts_by_version(rows: &[PageHistoryEntry]) -> HashMap<i64, &str> {
    rows.iter()
        .map(|row| (row.version, row.content.as_str()))
        .collect()
}

/// The ids of the pages `page_id` relies on.
pub async fn basis_page_ids(db: &MemoryDB, page_id: &str) -> Result<Vec<String>, WenlanError> {
    Ok(db
        .list_page_basis(page_id)
        .await?
        .into_iter()
        .map(|basis| basis.basis_page_id)
        .collect())
}

/// The merged history, newest first, with requested texts attached to the
/// changelog too. Hosted revisions keep only versions witnessed in the given Space.
pub async fn build_page_history(
    db: &MemoryDB,
    page: &Page,
    entries: &mut Vec<PageChangelogEntry>,
    visible_bases: &HashSet<String>,
    include_text: bool,
    shared_scope: Option<&ReadScope>,
) -> Result<Vec<PageHistoryItem>, WenlanError> {
    build_page_history_inner(db, page, entries, visible_bases, include_text, shared_scope)
        .await
        .map(|(items, _)| items)
}

pub async fn build_member_page_history(
    db: &MemoryDB,
    page: &Page,
    mut entries: Vec<PageChangelogEntry>,
    visible_bases: &HashSet<String>,
    include_text: bool,
    scope: &ReadScope,
    include_snapshots: bool,
) -> Result<crate::member_view::MemberRevisions, WenlanError> {
    let (items, own) = build_page_history_inner(
        db,
        page,
        &mut entries,
        visible_bases,
        include_text,
        Some(scope),
    )
    .await?;
    let witnessed = own.iter().map(|row| row.version).collect();
    let snapshots = if include_snapshots {
        own.into_iter()
            .map(|row| (row.version, row.content))
            .collect()
    } else {
        HashMap::new()
    };
    Ok(crate::member_view::MemberRevisions::new(
        page, entries, items, &witnessed, snapshots,
    ))
}

/// The decisions the page changed for, by id, in the saved words. One forgotten
/// since has none left to show, and one from another Space than the page's is
/// left out: a tool held to this one may be asking.
async fn decisions_of(
    db: &MemoryDB,
    page: &Page,
    entries: &[PageChangelogEntry],
) -> Result<HashMap<String, PageChangeDecision>, WenlanError> {
    let mut found = HashMap::new();
    for id in entries.iter().filter_map(|entry| entry.decision.as_ref()) {
        if found.contains_key(id) {
            continue;
        }
        let Some(memory) = db.get_memory_detail(id).await? else {
            continue;
        };
        if memory.supersede_mode == "evicted" {
            continue;
        }
        if page.space != memory.space
            && !crate::sentences::same_space(db, page.space.as_deref(), memory.space.as_deref())
                .await
        {
            continue;
        }
        found.insert(
            id.clone(),
            PageChangeDecision {
                id: id.clone(),
                text: memory.content,
                typed: false,
            },
        );
    }
    Ok(found)
}

async fn build_page_history_inner(
    db: &MemoryDB,
    page: &Page,
    entries: &mut Vec<PageChangelogEntry>,
    visible_bases: &HashSet<String>,
    include_text: bool,
    shared_scope: Option<&ReadScope>,
) -> Result<(Vec<PageHistoryItem>, Vec<PageHistoryEntry>), WenlanError> {
    let page_id = page.id.as_str();
    let own = match shared_scope {
        Some(scope) => {
            db.list_shared_page_history(page_id, scope, HISTORY_SCAN)
                .await?
        }
        None => db.list_page_history(page_id, HISTORY_SCAN).await?,
    };
    let texts = texts_by_version(&own);
    if shared_scope.is_some() {
        entries.retain_mut(|entry| {
            let Some(row) = own.iter().find(|row| row.version == entry.version) else {
                return false;
            };
            entry.at = row.created_at;
            entry.text = include_text.then(|| row.content.clone());
            true
        });
    }
    if include_text {
        for entry in entries.iter_mut() {
            entry.text = texts.get(&entry.version).map(|text| (*text).to_string());
        }
    }
    let decisions = if shared_scope.is_some() {
        HashMap::new()
    } else {
        decisions_of(db, page, entries).await?
    };
    let mut items: Vec<PageHistoryItem> = entries
        .iter()
        .map(|entry| PageHistoryItem {
            changed_sentences: if shared_scope.is_some() {
                changed_between(&own, entry.version - 1, Some(entry.version))
            } else {
                changed_sentences_at(&own, entry.version)
            },
            kind: kind_of_edit(&entry.edited_by),
            at: entry.at,
            version: Some(entry.version),
            edited_by: Some(entry.edited_by.clone()),
            agent: entry.agent.clone(),
            delta_summary: entry.delta_summary.clone(),
            text: entry.text.clone(),
            source: None,
            person_asked: entry.person_asked.clone(),
            restored_from: entry.restored_from,
            left_out: if shared_scope.is_some() {
                Vec::new()
            } else {
                entry.left_out.clone()
            },
            decision: entry
                .decision
                .as_ref()
                .and_then(|id| decisions.get(id).cloned())
                .map(|decision| match &entry.person_asked {
                    Some(said) => PageChangeDecision {
                        text: said.clone(),
                        typed: true,
                        ..decision
                    },
                    None => decision,
                }),
            first_version: None,
        })
        .collect();

    // The changelog starts empty, so the page's first version has no entry.
    // It is listed as the page's birth, so the first edit has a version to
    // be compared with. Who made it decides the kind: the person, or else
    // the AI (an older `create` row whose maker is not known is the AI's
    // kind too; its `edited_by` stays `create`).
    let birth = match shared_scope {
        Some(_) => own.last(),
        None => own.iter().find(|row| row.version == 1),
    };
    if let Some(birth) =
        birth.filter(|birth| !entries.iter().any(|entry| entry.version == birth.version))
    {
        let person = if birth.version == 1 {
            // The authorized page already carries the authorship inputs.
            page.kind != "entity"
                && crate::sentences::first_version_author(page, &own)
                    == Some(crate::authorship::VersionAuthor::Person)
        } else {
            crate::authorship::version_author(&birth.edited_by, "")
                == crate::authorship::VersionAuthor::Person
        };
        // The local actor field is private attribution for the first version.
        let agent = if shared_scope.is_none() && birth.edited_by == "agent_create" {
            db.page_birth_agent(page_id).await?
        } else {
            None
        };
        items.push(PageHistoryItem {
            kind: if person {
                PageHistoryKind::PersonEdit
            } else {
                PageHistoryKind::AiEdit
            },
            at: birth.created_at,
            version: Some(birth.version),
            edited_by: Some(birth.edited_by.clone()),
            agent,
            delta_summary: None,
            text: include_text.then(|| birth.content.clone()),
            source: None,
            changed_sentences: if shared_scope.is_some() {
                changed_between(&own, birth.version - 1, Some(birth.version))
            } else {
                changed_sentences_at(&own, birth.version)
            },
            person_asked: None,
            restored_from: None,
            left_out: Vec::new(),
            decision: None,
            first_version: None,
        });
    }

    // A full changelog has dropped its oldest AI entries and kept the person's
    // (`append_changelog_entry`); the versions themselves are all kept. A
    // dropped edit is listed from its own row, so no change goes missing
    // without a word. Such a row does not say which AI tool wrote it. Another
    // member's list stays as the changelog has it. The oldest row is how the
    // page began, not an edit: the birth above lists it where it is known.
    let full = entries.len() >= crate::db::PAGE_CHANGELOG_CAP;
    let listed: HashSet<i64> = items.iter().filter_map(|item| item.version).collect();
    let mut from_rows: HashSet<i64> = HashSet::new();
    if full && shared_scope.is_none() {
        let first = own.last().map(|row| row.version);
        for row in own.iter().filter(|row| {
            !listed.contains(&row.version)
                && row.edited_by != "archive"
                && Some(row.version) != first
        }) {
            from_rows.insert(row.version);
            items.push(PageHistoryItem {
                kind: kind_of_edit(&row.edited_by),
                at: row.created_at,
                version: Some(row.version),
                edited_by: Some(row.edited_by.clone()),
                agent: None,
                delta_summary: None,
                text: None,
                source: None,
                changed_sentences: None,
                person_asked: None,
                restored_from: None,
                left_out: Vec::new(),
                decision: None,
                first_version: None,
            });
        }
    }

    // This page's version at a moment: the newest edit at or before it.
    let mut edits: Vec<(i64, i64)> = items
        .iter()
        .filter_map(|item| Some((item.at, item.version?)))
        .collect();
    edits.sort_unstable();
    let version_at = |at: i64| {
        edits
            .iter()
            .take_while(|(edit_at, _)| *edit_at <= at)
            .last()
            .map(|(_, version)| *version)
    };
    // A version taken from a shared folder names the one edited here; both
    // stay their own entries so "see mine" can open it.
    let keep: HashSet<i64> = entries
        .iter()
        .filter_map(|entry| entry.concurrent_with.map(|other| [entry.version, other]))
        .flatten()
        .collect();
    let mut items = fold_save_runs(items, &own, &keep);
    // Read only for the rows still listed: a long history folds to few.
    for item in &mut items {
        let Some(version) = item.version.filter(|version| from_rows.contains(version)) else {
            continue;
        };
        if item.first_version.is_none() {
            item.changed_sentences = changed_sentences_at(&own, version);
        }
        if include_text {
            item.text = texts.get(&version).map(|text| (*text).to_string());
        }
    }

    // Archives and restores, with who did them when that was recorded. A
    // restore already has its changelog entry; an archive has only its
    // history row.
    let mut lifecycle = db.page_lifecycle_rows(page_id).await?;
    if shared_scope.is_some() {
        lifecycle.retain(|(version, _, _, _)| texts.contains_key(version));
    }
    for item in &mut items {
        if item.edited_by.as_deref() == Some("restore") {
            item.kind = PageHistoryKind::Restored;
            item.edited_by = lifecycle
                .iter()
                .find(|(version, marker, _, _)| {
                    Some(*version) == item.version && marker == "restore"
                })
                .and_then(|(_, _, _, actor)| actor.clone());
        }
    }
    for (version, marker, at, actor) in &lifecycle {
        if marker != "archive" {
            continue;
        }
        items.push(PageHistoryItem {
            kind: PageHistoryKind::Archived,
            at: *at,
            version: Some(*version),
            edited_by: actor.clone(),
            agent: None,
            delta_summary: None,
            text: None,
            source: None,
            changed_sentences: None,
            person_asked: None,
            restored_from: None,
            left_out: Vec::new(),
            decision: None,
            first_version: None,
        });
    }

    for basis in db.list_page_basis(page_id).await? {
        // A basis that is gone, or whose id another page now has, adds nothing.
        if !visible_bases.contains(&basis.basis_page_id) || basis.current_version.is_none() {
            continue;
        }
        let rows = match shared_scope {
            Some(scope) => {
                db.list_shared_page_history(&basis.basis_page_id, scope, HISTORY_SCAN)
                    .await?
            }
            None => {
                db.list_page_history(&basis.basis_page_id, HISTORY_SCAN)
                    .await?
            }
        };
        if shared_scope.is_some()
            && !rows
                .iter()
                .any(|row| row.version == basis.confirmed_version)
        {
            continue;
        }
        // A version this page has not been checked against yet is always an
        // update; an older one counts when it was written after this page
        // started relying on the source.
        for row in rows
            .iter()
            .filter(|row| row.version > basis.confirmed_version || row.created_at > basis.added_at)
        {
            items.push(PageHistoryItem {
                kind: PageHistoryKind::SourceUpdate,
                at: row.created_at,
                version: version_at(row.created_at),
                edited_by: Some(row.edited_by.clone()),
                agent: None,
                delta_summary: None,
                text: None,
                source: Some(PageHistorySource {
                    page_id: basis.basis_page_id.clone(),
                    title: basis.title.clone(),
                    version: row.version,
                    relied_on_version: basis.confirmed_version,
                    pending: row.version > basis.confirmed_version,
                    text: include_text.then(|| row.content.clone()),
                }),
                changed_sentences: None,
                person_asked: None,
                restored_from: None,
                left_out: Vec::new(),
                decision: None,
                first_version: None,
            });
        }
    }

    items.sort_by(|a, b| {
        b.at.cmp(&a.at)
            .then_with(|| b.version.unwrap_or(0).cmp(&a.version.unwrap_or(0)))
    });
    Ok((items, own))
}

#[cfg(test)]
#[path = "page_history_test.rs"]
mod tests;
