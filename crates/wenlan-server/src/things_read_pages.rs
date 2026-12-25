// SPDX-License-Identifier: Apache-2.0
//! What a night does with the notes a conversation read but did not cite.
//!
//! A note that cites a memory the night wrote already follows it (the page
//! refresh). A note that was only read in the conversation, by `read_page` or
//! because a recall returned it, is a candidate and nothing more: the night
//! changes one of its sentences only when a new point clearly contradicts that
//! sentence, and touches nothing else (design v5 F6, decision D15).
//!
//! Who wrote the sentence decides how it changes, by the rule the person
//! chose: the AI's own sentence on an unlocked note changes in place, through
//! the same machine write the automatic refresh uses; a sentence the person
//! wrote (or of unknown origin, or imported), and any sentence on a locked
//! note, only gets a proposal the person decides.

use std::collections::HashSet;

use wenlan_core::contradiction_fix::{fix_page, FixReport, SettledPoint};
use wenlan_core::db::MemoryDB;
use wenlan_core::llm_provider::LlmProvider;
use wenlan_core::pages::Page;

/// Most read notes one Space group's night sends to the model. A cost guard
/// (one model call per note), not a measured number.
pub(crate) const READ_PAGES_CHECKED: usize = 8;

/// A point the night just kept, as the contradiction check sees it.
pub(crate) struct NewPoint {
    pub memory_id: String,
    pub text: String,
    /// The Space the point was kept in; a note is checked only against the
    /// points of its own Space.
    pub space: Option<String>,
    /// The conversation (its session id) the point came from. A note is
    /// checked only against the points of conversations that read it.
    pub session_id: String,
}

/// Check the notes `session_ids` read against `points`. `already_following`
/// holds the memories the group wrote or replaced: a note citing one of them
/// is not a candidate, the refresh follows it. A note is checked only against
/// the points of the conversations that read it, in its own Space.
/// `knowledge_path` is the pages folder the write projects into. The caller
/// has already ruled out a computer that may not write page text. A failure
/// on one note is logged and the next is tried; nothing here fails the night.
pub(crate) async fn check_read_pages(
    db: &MemoryDB,
    session_ids: &[&str],
    points: &[NewPoint],
    already_following: &HashSet<String>,
    model: &dyn LlmProvider,
    knowledge_path: Option<&std::path::Path>,
) -> FixReport {
    let mut report = FixReport::default();
    if points.is_empty() {
        return report;
    }
    // Each note with the conversations that read it, in the order first read.
    let mut readers: Vec<(String, HashSet<&str>)> = Vec::new();
    for session in session_ids {
        match db.session_pages_seen(session).await {
            Ok(ids) => {
                for id in ids {
                    match readers.iter_mut().find(|(seen, _)| *seen == id) {
                        Some((_, sessions)) => {
                            sessions.insert(session);
                        }
                        None => readers.push((id, HashSet::from([*session]))),
                    }
                }
            }
            Err(error) => tracing::warn!("[things] the notes {session} read: {error}"),
        }
    }
    let mut asked = 0;
    for (page_id, sessions) in readers {
        if asked >= READ_PAGES_CHECKED {
            break;
        }
        let page = match candidate(db, &page_id, already_following).await {
            Ok(Some(page)) => page,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!("[things] note {page_id} not checked: {error}");
                continue;
            }
        };
        let mut own: Vec<SettledPoint> = Vec::new();
        for point in points {
            if sessions.contains(point.session_id.as_str())
                && wenlan_core::sentences::same_space(
                    db,
                    point.space.as_deref(),
                    page.space.as_deref(),
                )
                .await
            {
                own.push(SettledPoint {
                    memory_id: point.memory_id.clone(),
                    text: point.text.clone(),
                    replaced: None,
                });
            }
        }
        if own.is_empty() {
            continue;
        }
        asked += 1;
        match fix_page(db, &page, &own, model, knowledge_path).await {
            Ok(done) => {
                report.changed += done.changed;
                report.proposed += done.proposed;
                report.staged += done.staged;
            }
            Err(error) => tracing::warn!("[things] note {page_id} left as it is: {error}"),
        }
    }
    report
}

/// The note, when it may be checked at all: it stands, an automatic reader
/// may read it, the person did not keep it from AI tools, and it does not
/// already cite a memory the group wrote.
async fn candidate(
    db: &MemoryDB,
    page_id: &str,
    already_following: &HashSet<String>,
) -> Result<Option<Page>, String> {
    let Some(page) = db.get_page(page_id).await.map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let Some(page) = wenlan_core::truth_adapter::filter_page(
        db,
        &wenlan_core::truth_contract::TruthGrant::Automatic,
        Some(page),
    )
    .await
    .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    if page.status != "active"
        || page.kind == "entity"
        || wenlan_core::skill_grow::page_is_not_for_ai_tools(&page.content)
        || page
            .source_memory_ids
            .iter()
            .any(|id| already_following.contains(id))
    {
        return Ok(None);
    }
    Ok(Some(page))
}
