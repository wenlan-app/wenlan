use super::log_activity_best_effort;
use crate::{
    db::{MemoryDB, PendingMemoryRevisionPayload},
    error::WenlanError,
};
use std::path::Path;

/// Error code prefix for a page revision card that can no longer apply because
/// the page moved past the version (or source revision) it was staged on. The
/// ordinary acceptance discards the card; edited acceptance preserves it with
/// the human's draft so the caller can recover from the conflict.
pub const PAGE_REVISION_OUTDATED: &str = "page_revision_outdated";

/// Refuse an Accept or Dismiss of `id` when a newer proposal for the same
/// page replaced that card (`retire_replaced_page_card`): the person saw the
/// old body, so nothing is applied and they are pointed at the newer card.
async fn refuse_replaced_card(db: &MemoryDB, id: &str) -> Result<(), WenlanError> {
    match db.replaced_page_card(id).await? {
        Some(replaced) => Err(WenlanError::Conflict(format!(
            "{}: revision card {id} for page {} was replaced by a newer one ({}); nothing was \
             applied. Review the newer card.",
            wenlan_types::PAGE_REVISION_REPLACED,
            replaced.page_id,
            replaced.replaced_by
        ))),
        None => Ok(()),
    }
}

/// An accept that lost a race with a newer proposal fails inside its write
/// transaction as "already consumed"; say it was replaced instead when that
/// is why.
async fn explain_replaced(db: &MemoryDB, id: &str, error: WenlanError) -> WenlanError {
    match error {
        WenlanError::Conflict(_) => match refuse_replaced_card(db, id).await {
            Err(replaced) => replaced,
            Ok(()) => error,
        },
        other => other,
    }
}

pub(super) struct PageRevisionCard {
    page_id: String,
    revision_id: String,
    page_version: Option<i64>,
    source_revision: Option<i64>,
    content: String,
    source_memory_ids: Vec<String>,
    preserve_source_links: bool,
    /// The basis notes an update-from-sources card was written from (R9).
    /// Empty for every other card.
    basis_snapshot: Vec<crate::db::BasisSnapshotEntry>,
    /// The notes an agent's write relied on when it was staged as this card
    /// (a locked note). Recorded when the card is accepted. Empty for every
    /// other card.
    basis_marks: Vec<crate::db::StagedBasisMark>,
    citation_snapshots: Vec<crate::db::CitationSourceSnapshot>,
    citations: Vec<wenlan_types::pages::PageCitation>,
    citation_body_digest: Option<String>,
    steep_sources: Option<crate::steep::SteepSources>,
    research_write: Option<crate::db::research_write::ResearchWriteFence>,
    /// The earlier version this card puts back.
    restored_from: Option<i64>,
    restore_links: bool,
}

pub(super) async fn resolve_page_revision_card(
    db: &MemoryDB,
    id: &str,
) -> Result<Option<PageRevisionCard>, WenlanError> {
    let payload: Option<PendingMemoryRevisionPayload> =
        db.pending_memory_revision_payload(id).await?;
    let Some(payload) = payload else {
        return Ok(None);
    };
    let structured = payload
        .structured_fields
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());

    let Some(structured) = structured else {
        return Ok(None);
    };
    if structured.get("revision_kind").and_then(|v| v.as_str()) != Some("page_write")
        || structured.get("target_kind").and_then(|v| v.as_str()) != Some("page")
    {
        return Ok(None);
    }

    // The page branch must prove itself against the database, never against
    // the card's own JSON. `structured_fields` is persisted verbatim from a
    // wire store, so routing on those three strings alone let a low-trust
    // agent stage a memory correction that carried the page markers and turn
    // the human's accept click into an overwrite of a human-authored page
    // (and their dismiss click into a deletion of a captured memory). The one
    // writer of real cards, `stage_page_revision_card`, always sets
    // `supersedes` to the page id, so this check costs a genuine card
    // nothing. It is also the same fact `list_pending_revisions_scoped` uses
    // to label the card for the human, so accept and the queue now agree.
    if db.get_page(&payload.supersedes).await?.is_none() {
        return Ok(None);
    }
    let page_id = payload.supersedes.clone();
    let source_memory_ids = structured
        .get("source_memory_ids")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let basis_snapshot = structured
        .get("basis_snapshot")
        .and_then(|v| serde_json::from_value::<Vec<crate::db::BasisSnapshotEntry>>(v.clone()).ok())
        .unwrap_or_default();
    let basis_marks = structured
        .get("basis_marks")
        .and_then(|v| serde_json::from_value::<Vec<crate::db::StagedBasisMark>>(v.clone()).ok())
        .unwrap_or_default();
    let citation_snapshots = structured
        .get("citation_source_snapshots")
        .map(|value| {
            serde_json::from_value::<Vec<crate::db::CitationSourceSnapshot>>(value.clone())
        })
        .transpose()?
        .unwrap_or_default();
    if structured.get("steep_sources").is_some()
        && (!structured.get("citations").is_some_and(|v| v.is_array())
            || !structured.get("source_memory_ids").is_some_and(|v| {
                v.as_array()
                    .is_some_and(|ids| ids.iter().all(|id| id.is_string()))
            }))
    {
        return Err(WenlanError::Validation(
            "revision citation evidence is invalid; propose the change again".into(),
        ));
    }
    let page_version = structured.get("page_version").and_then(|v| v.as_i64());
    // `stage_page_revision_card` now requires every caller to pass a real
    // counter, so a fresh card always carries a concrete number here. `None`
    // only decodes two legacy shapes: cards staged before the field existed
    // at all (missing key), and cards staged in the window where the field
    // existed but callers could still pass `None` through it (a literal JSON
    // `null`). Both are stale by construction, and
    // `accept_page_revision_card` refuses them -- see the rejection there for
    // why a missing base cannot be substituted with the version fence.
    let source_revision = structured.get("source_revision").and_then(|v| v.as_i64());

    let preserve_source_links = structured
        .get("preserve_source_links")
        .and_then(|value| value.as_bool())
        == Some(true)
        && source_memory_ids.is_empty()
        && citation_snapshots.is_empty()
        && structured.get("steep_sources").is_none()
        && structured.get("research_write").is_none();
    Ok(Some(PageRevisionCard {
        page_id,
        revision_id: payload.revision_id,
        page_version,
        source_revision,
        // The staged body, not the one chunk of it this row happens to
        // carry. `full_body` is `Some` exactly when the card spans several
        // chunk rows, which is the only case where `content` is a fragment.
        //
        // The `content` fallback is the ordinary path, not a legacy one: it
        // carries every page short enough to stage as a single row, and every
        // card a human has edited, since editing collapses a card to one row
        // holding the whole edited body. Do not turn this into an `expect` --
        // it would panic on both.
        content: payload.full_body.unwrap_or(payload.content),
        source_memory_ids,
        preserve_source_links,
        basis_snapshot,
        basis_marks,
        citation_snapshots,
        steep_sources: structured
            .get("steep_sources")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?,
        research_write: structured
            .get("research_write")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?,
        restored_from: structured.get("restored_from").and_then(|v| v.as_i64()),
        restore_links: structured
            .get("restore_links")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
        citation_body_digest: structured
            .get("citation_body_digest")
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        citations: structured
            .get("citations")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?
            .unwrap_or_default(),
    }))
}

async fn check_steep_card_citations(
    db: &MemoryDB,
    body: &str,
    source_ids: &[String],
    scope: &crate::read_scope::ReadScope,
    page: &crate::pages::Page,
) -> Result<(Option<String>, Vec<crate::db::CitationSourceSnapshot>), WenlanError> {
    // Every source it was written from counts, cited or not.
    let outside = crate::citations::SourcesOutside::read(db, page, source_ids).await?;
    if !outside.allowed {
        return Err(WenlanError::Conflict(
            crate::citations::OTHERS_READ_THE_PAGE.into(),
        ));
    }
    // A rewrite keeps no sentence as it stood: each one is checked. Its source
    // may be in another Space, as it may when the rewrite is written.
    let page = crate::citations::PageAsItStands {
        body: "",
        citations: &[],
        source_ids: &page.source_memory_ids,
        earlier: &[],
        other_spaces: Some(crate::citations::OtherSpaces {
            page: &page.id,
            space: page.space.as_deref(),
        }),
    };
    let checked = crate::citations::check_write_citations_keeping(
        db,
        body,
        source_ids,
        scope,
        Some(page),
        false,
    )
    .await?;
    match checked {
        Ok(crate::citations::WriteCitations::Checked {
            body: checked_body,
            citations_json,
            snapshots,
            ..
        }) if checked_body == body => Ok((Some(citations_json), snapshots)),
        Ok(crate::citations::WriteCitations::Uncited { snapshots }) => Ok((None, snapshots)),
        _ => Err(WenlanError::Conflict(
            "revision citation sources no longer support the proposal".into(),
        )),
    }
}

// Current PageWrite cards record the Page version *and* the source revision
// they were staged from, and `try_accept_page_revision` checks both atomically
// with card consumption. A card carrying no `source_revision` is refused
// outright and its page re-queued; a card carrying no `page_version` still
// accepts on the source-revision fence, which is the stronger of the two.
pub(super) async fn accept_page_revision_card(
    db: &MemoryDB,
    card: PageRevisionCard,
    knowledge_path: Option<&Path>,
    actor: &str,
) -> Result<wenlan_types::RevisionAcceptResponse, WenlanError> {
    accept_page_revision_card_with_edit(db, card, knowledge_path, actor, None).await
}

pub(super) async fn accept_page_revision_card_with_edit(
    db: &MemoryDB,
    mut card: PageRevisionCard,
    knowledge_path: Option<&Path>,
    actor: &str,
    edit: Option<&wenlan_types::requests::RevisionAcceptEditRequest>,
) -> Result<wenlan_types::RevisionAcceptResponse, WenlanError> {
    if let Some(edit) = edit {
        // Early feedback only. The same baseline is checked again inside the
        // transaction that writes the page and consumes this exact card.
        if card.content != edit.expected_content {
            return Err(WenlanError::Conflict(
                "pending revision changed before acceptance; re-read the proposal".into(),
            ));
        }
        card.content = edit.content.clone();
    }
    // A card staged before source-revision fencing (PR #598) records no base
    // to check its evidence against. `version` alone cannot stand in: it does
    // not move when a source is attached to or detached from the page, so a
    // card compiled from evidence the page no longer holds would still pass
    // the version fence and write prose citing sources that are gone. Nothing
    // on the row can tell us whether that happened. So refuse the card,
    // delete it, and mark the page stale -- `"source_updated"` is the reason
    // string every stale-page consumer queries -- so the refresh lane
    // regenerates a fenced card from the evidence the page holds now.
    //
    // Stale first, delete second: if the delete fails the page is merely
    // re-queued twice, whereas the other order can drop the card while
    // leaving the page unqueued, with nothing left to rebuild it from.
    if card.source_revision.is_none() {
        if edit.is_some() {
            return Err(WenlanError::Conflict(
                "revision card has no source-revision fence; re-read the page and propose again"
                    .into(),
            ));
        }
        db.set_page_stale(&card.page_id, "source_updated").await?;
        db.delete_by_source_id("memory", &card.revision_id).await?;
        return Err(WenlanError::Conflict(format!(
            "revision card {} for page {} was staged before source-revision fencing, so it \
             cannot be checked against the page's current sources. The card has been \
             discarded and the page re-queued to be regenerated from the sources it holds now.",
            card.revision_id, card.page_id
        )));
    }

    let current = db
        .get_page(&card.page_id)
        .await?
        .ok_or_else(|| WenlanError::NotFound(format!("Page not found: {}", card.page_id)))?;
    // An earlier version put back gets the links it can have now, not when the
    // card was made: a source may have been forgotten since.
    let restored = match card.restored_from {
        Some(version) if card.restore_links && card.citation_snapshots.is_empty() => {
            db.restored_page_links(&card.page_id, version, &current.source_memory_ids)
                .await?
        }
        _ => None,
    };
    let source_memory_ids = if let Some(links) = &restored {
        links.source_ids.clone()
    } else if card.source_memory_ids.is_empty() && card.steep_sources.is_none() {
        current.source_memory_ids.clone()
    } else {
        card.source_memory_ids.clone()
    };
    let citation_scope = current
        .space
        .clone()
        .filter(|space| space != crate::db::UNFILED_SPACE_ID)
        .map(crate::read_scope::ReadScope::Space)
        .unwrap_or(crate::read_scope::ReadScope::Uncategorized);
    let mut citation_snapshots = card.citation_snapshots.clone();
    let citations_json = if let Some(steep_sources) = &card.steep_sources {
        let staged_content =
            edit.map_or(card.content.as_str(), |edit| edit.expected_content.as_str());
        // A source-free proposal cannot have numbered evidence. A person may
        // still type bracketed numbers as ordinary text when adjusting it.
        if steep_sources.numbered > source_memory_ids.len()
            || (steep_sources.attached.is_empty()
                && source_memory_ids
                    .iter()
                    .filter(|id| !current.source_memory_ids.contains(id))
                    .count()
                    > steep_sources.beside)
            || (steep_sources.numbered == 0
                && crate::citations::process_citation_output(staged_content, &[])
                    .2
                    .stripped
                    > 0)
            || card.citation_body_digest.as_deref()
                != Some(crate::pdf_citations::body_digest(staged_content).as_str())
        {
            return Err(WenlanError::Conflict(
                "revision citation evidence is invalid; propose the change again".into(),
            ));
        }
        let numbered = &source_memory_ids[..steep_sources.numbered];
        let (original_json, original_snapshots) =
            check_steep_card_citations(db, staged_content, numbered, &citation_scope, &current)
                .await?;
        let original: Vec<wenlan_types::pages::PageCitation> = original_json
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        if original.len() != card.citations.len()
            || original.iter().zip(&card.citations).any(|(fresh, staged)| {
                fresh.occurrence != staged.occurrence
                    || fresh.marker != staged.marker
                    || fresh.locator != staged.locator
                    || fresh.source_kind != staged.source_kind
            })
        {
            return Err(WenlanError::Conflict(
                "revision citation evidence is invalid; propose the change again".into(),
            ));
        }
        if edit.is_some() {
            let (json, snapshots) =
                check_steep_card_citations(db, &card.content, numbered, &citation_scope, &current)
                    .await?;
            citation_snapshots = snapshots;
            json
        } else {
            citation_snapshots = original_snapshots;
            original_json
        }
    } else if let Some(links) = &restored {
        // The person may have adjusted the text: its numbers keep pointing
        // where they did, unless the numbers themselves were changed.
        let staged = edit.map_or(card.content.as_str(), |edit| edit.expected_content.as_str());
        links
            .citations
            .as_ref()
            .filter(|_| {
                card.citation_body_digest.as_deref()
                    == Some(crate::pdf_citations::body_digest(staged).as_str())
            })
            .and_then(|records| {
                crate::citations::carry_citations_over_one_change(staged, records, &card.content)
            })
            .map(|records| serde_json::to_string(&records))
            .transpose()?
    } else if citation_snapshots.is_empty() {
        // None of the page's sources could be read when the card was made: it
        // can only hold records its page already has, and keeps those.
        let only_the_pages_own = edit.is_none()
            && !card.citations.is_empty()
            && card.source_memory_ids == current.source_memory_ids
            && card.citation_body_digest.as_deref()
                == Some(crate::pdf_citations::body_digest(&card.content).as_str())
            && card.citations.iter().all(|cited| {
                current
                    .citations
                    .iter()
                    .any(|own| own.marker == cited.marker && own.locator == cited.locator)
            });
        only_the_pages_own
            .then(|| serde_json::to_string(&card.citations))
            .transpose()?
    } else {
        let missing: Vec<String> = source_memory_ids
            .iter()
            .filter(|id| !current.source_memory_ids.contains(id))
            .cloned()
            .collect();
        let earlier = db.earlier_page_sources(&current.id, &missing).await?;
        // Read the same way as when the card was made: against the page the
        // write read, whose untouched sentences keep their records.
        match crate::citations::check_write_citations_keeping(
            db,
            &card.content,
            &source_memory_ids,
            &citation_scope,
            Some(crate::citations::PageAsItStands {
                body: &current.content,
                citations: &current.citations,
                source_ids: &current.source_memory_ids,
                earlier: &earlier,
                // The person accepts it, and the whole library is theirs.
                other_spaces: Some(crate::citations::OtherSpaces {
                    page: &current.id,
                    space: current.space.as_deref(),
                }),
            }),
            card.restored_from.is_some(),
        )
        .await?
        {
            Ok(crate::citations::WriteCitations::Checked {
                body,
                mut citations_json,
                snapshots,
                ..
            }) => {
                // The target was checked before staging and identifies immutable original bytes.
                // Only an unchanged proposal may inherit occurrence-specific positions.
                if edit.is_none()
                    && body == card.content
                    && card.citation_body_digest.as_deref()
                        == Some(crate::pdf_citations::body_digest(&body).as_str())
                {
                    let mut checked: Vec<wenlan_types::pages::PageCitation> =
                        serde_json::from_str(&citations_json)?;
                    for citation in &mut checked {
                        if let Some(old) = card.citations.iter().find(|old| {
                            old.occurrence == citation.occurrence
                                && old.marker == citation.marker
                                && old.locator == citation.locator
                                && old.source_kind == citation.source_kind
                        }) {
                            citation.pdf_target = old.pdf_target.clone();
                        }
                    }
                    crate::pdf_citations::validate_pdf_targets(&checked, &citation_scope).await?;
                    citations_json = serde_json::to_string(&checked)?;
                }
                citation_snapshots.extend(snapshots);
                // Adopt preserves the exact human choice. Marker cleanup must not
                // attach occurrence indexes computed for a different body.
                (body == card.content).then_some(citations_json)
            }
            Ok(crate::citations::WriteCitations::Uncited { snapshots }) => {
                citation_snapshots.extend(snapshots);
                None
            }
            Err(_) if edit.is_some() => None, // Human-edited prose never inherits old verified records.
            Err(_) => {
                return Err(WenlanError::Conflict(
                    "revision citation sources no longer support the proposal".into(),
                ))
            }
        }
    };
    let source_refs: Vec<&str> = source_memory_ids.iter().map(String::as_str).collect();
    let old_set: std::collections::HashSet<&str> = current
        .source_memory_ids
        .iter()
        .map(|s| s.as_str())
        .collect();
    let new_set: std::collections::HashSet<&str> = source_refs.iter().copied().collect();
    let mut added_sources: Vec<&str> = new_set.difference(&old_set).copied().collect();
    added_sources.sort_unstable();
    let added_sources_json = serde_json::Value::Array(
        added_sources
            .iter()
            .map(|s| serde_json::Value::String((*s).to_string()))
            .collect(),
    );
    let new_version = current.version + 1;
    let mut entry = serde_json::json!({
        "version": new_version,
        "at": chrono::Utc::now().timestamp(),
        "edited_by": "revision_accept",
        "delta_summary": crate::db::compute_page_delta_summary(
            &current.content,
            &current.source_memory_ids,
            &card.content,
            &source_refs,
            "revision_accept",
        ),
        "incoming_source_ids": added_sources_json,
    });
    crate::db::add_page_delta_counts(
        &mut entry,
        &current.content,
        &current.source_memory_ids,
        &card.content,
        &source_refs,
    );
    let existing_cl = db.get_page_changelog(&card.page_id).await?;
    const DEFAULT_CHANGELOG_CAP: usize = 20;
    let new_changelog =
        crate::db::append_changelog_entry(&existing_cl, entry, DEFAULT_CHANGELOG_CAP)?;

    let projection = knowledge_path.map(|path| {
        crate::export::knowledge::KnowledgeProjectionWrite::new(path.to_path_buf(), db)
    });
    let accepted = db
        .try_accept_page_revision(
            &card.page_id,
            &card.content,
            &source_refs,
            &new_changelog,
            card.page_version,
            card.source_revision,
            &card.revision_id,
            edit.map(|edit| edit.expected_content.as_str()),
            &crate::db::BasisWrite {
                actor: actor.to_string(),
                research_write: card.research_write.clone(),
                citation_snapshots,
                space_guard: (!card.citation_snapshots.is_empty() || card.steep_sources.is_some())
                    .then_some(citation_scope),
                steep_sources: card.steep_sources.clone(),
                confirm_snapshot: card.basis_snapshot.clone(),
                card_marks: card.basis_marks.clone(),
                preserve_source_links: card.preserve_source_links,
                ..crate::db::BasisWrite::default()
            },
            citations_json.as_deref(),
        )
        .await;
    let wrote = match accepted {
        Ok(wrote) => wrote,
        // A note the agent's change relied on can no longer be relied on
        // (archived, deleted, id reused). The accept
        // transaction rolled back, so the page is unchanged. The plan's rule
        // is that a refused mark refuses the whole write. Nothing tells the
        // card if or when the note becomes usable again (an archive may never
        // be undone), so keeping the card would strand it: every accept fails
        // the same way until then.
        // Discard it, the same way an outdated card is, and say so with a
        // code the app and the MCP client both recognise.
        Err(WenlanError::Conflict(reason))
            if edit.is_none() && reason.starts_with(wenlan_types::PAGE_REVISION_BASIS_REFUSED) =>
        {
            db.delete_by_source_id("memory", &card.revision_id).await?;
            saved_rule_card_gone(db, &card.revision_id).await;
            return Err(WenlanError::Conflict(format!(
                "{reason}. Revision card {} for page {} was discarded and the page is \
                 unchanged. Re-read the page and propose the change again.",
                card.revision_id, card.page_id
            )));
        }
        Err(error) => return Err(error),
    };

    if !wrote {
        // A concurrent accept or dismiss of this same card consumes it in its
        // own transaction, which also moves the page past this card's fences.
        // That is not an outdated card: the change may well have landed, so
        // never tell the human it was discarded. The check is sound after the
        // failed write because the fences only move forward: once this CAS
        // missed, no later accept of the card can succeed either.
        if db
            .pending_memory_revision_payload(&card.revision_id)
            .await?
            .is_none()
        {
            return Err(WenlanError::NotFound(format!(
                "revision card {} for page {} was already resolved",
                card.revision_id, card.page_id
            )));
        }
        if edit.is_some() {
            return Err(WenlanError::Conflict(format!(
                "{PAGE_REVISION_OUTDATED}: page {} changed after revision card {} was proposed; re-read the page",
                card.page_id, card.revision_id
            )));
        }
        let current_version = db
            .get_page(&card.page_id)
            .await?
            .ok_or_else(|| WenlanError::NotFound(format!("Page not found: {}", card.page_id)))?
            .version;
        let Some(staged_version) = card.page_version else {
            return Err(WenlanError::Conflict(format!(
                "page revision card {} for page {} did not write",
                card.revision_id, card.page_id
            )));
        };
        // Both fences only ever move forward, so a card that missed them once
        // can never land. Leaving it queued strands it: every later accept
        // fails the same way and the page keeps showing a pending revision
        // the human cannot clear (a locked page edited by hand after an agent
        // proposed a change is the common case). Discard it, the same way a
        // dismiss would, and say so with a machine code the app and the MCP
        // client both recognise. The human's prose is untouched.
        let mut msg = format!(
            "{PAGE_REVISION_OUTDATED}: page {} changed after revision card {} was proposed \
             (staged version {}, current version {}",
            card.page_id, card.revision_id, staged_version, current_version
        );
        // A source attached after this card was staged bumps only
        // `source_revision`, leaving `version` unchanged -- so a
        // source-revision-only conflict would otherwise report identical
        // staged/current versions here with no clue why the write was
        // rejected. Name the counter that actually moved.
        if let Some(staged_source_revision) = card.source_revision {
            let current_source_revision = db.try_get_page_source_revision(&card.page_id).await?;
            msg.push_str(&format!(
                ", staged source revision {staged_source_revision}, current source revision {}",
                current_source_revision
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "unknown".to_string())
            ));
        }
        msg.push_str("); the card was discarded. Re-read the page and propose the change again.");
        db.delete_by_source_id("memory", &card.revision_id).await?;
        saved_rule_card_gone(db, &card.revision_id).await;
        return Err(WenlanError::Conflict(msg));
    }

    if let Some(from) = card.restored_from {
        crate::sentences::record_put_back(db, &card.page_id, from, new_version).await;
    }

    // A rule the person asked to be saved, which waited as this very card
    // because its page was locked, counts from this version on
    // (UX-SKILL-14). No other card's accept does that.
    if let Err(error) = db
        .saved_rule_card_accepted(&card.revision_id, new_version)
        .await
    {
        log::warn!(
            "[accept_page_revision_card] saved rule of card {} not settled: {error}",
            card.revision_id
        );
    }

    if let Some(ref projection) = projection {
        if let Ok(Some(updated_page)) = db.get_page(&card.page_id).await {
            if let Err(e) = projection.write_page_gated(db, &updated_page).await {
                log::warn!(
                    "[accept_page_revision_card] md re-write failed for {}: {e}",
                    card.page_id
                );
            }
        }
    }
    drop(projection);

    Ok(wenlan_types::RevisionAcceptResponse {
        target_source_id: card.page_id,
        revision_source_id: card.revision_id,
        wrote: true,
        skipped_tools: Vec::new(),
    })
}

/// A page card is gone without being accepted: a rule that waited as it
/// (UX-SKILL-14) no longer waits, so nothing later can bring it in.
pub(crate) async fn saved_rule_card_gone(db: &MemoryDB, card_id: &str) {
    if let Err(error) = db.saved_rule_card_gone(card_id).await {
        log::warn!("[page_revision_card] saved rule of card {card_id} not dropped: {error}");
    }
}

/// Accept a pending memory revision. Canonical entry for both agent-triggered
/// (`/api/memory/revision/{id}/accept`) and daemon-internal accept-dispatch.
/// Activates the revision row, suppresses the original, and logs activity.
/// Returns `NotFound` if no pending revision exists for the supplied id.
pub async fn accept_pending_revision(
    db: &MemoryDB,
    id: &str,
    agent: &str,
) -> Result<wenlan_types::RevisionAcceptResponse, WenlanError> {
    accept_pending_revision_with_knowledge_path(db, id, agent, None).await
}

pub async fn accept_pending_revision_with_knowledge_path(
    db: &MemoryDB,
    id: &str,
    agent: &str,
    knowledge_path: Option<&Path>,
) -> Result<wenlan_types::RevisionAcceptResponse, WenlanError> {
    refuse_replaced_card(db, id).await?;
    if let Some(card) = resolve_page_revision_card(db, id).await? {
        let revision_id = card.revision_id.clone();
        let result = match accept_page_revision_card(db, card, knowledge_path, agent).await {
            Ok(result) => result,
            Err(error) => return Err(explain_replaced(db, &revision_id, error).await),
        };
        log_activity_best_effort(db, agent, "revision_accept", &result.target_source_id).await;
        return Ok(result);
    }

    // `id` may be the revision's own source_id (exact) or its target's (legacy);
    // the DB resolves it and returns the actual (target, revision) pair acted on.
    let (target_source_id, revision_source_id) = db.accept_pending_revision(id).await?;
    log_activity_best_effort(db, agent, "revision_accept", &target_source_id).await;

    Ok(wenlan_types::RevisionAcceptResponse {
        target_source_id,
        revision_source_id,
        wrote: true,
        skipped_tools: Vec::new(),
    })
}

/// Accept human-edited text while fencing the exact proposal the editor read.
/// The original proposal and live target remain unchanged on any conflict.
pub async fn accept_pending_revision_edited_with_knowledge_path(
    db: &MemoryDB,
    id: &str,
    agent: &str,
    knowledge_path: Option<&Path>,
    edit: &wenlan_types::requests::RevisionAcceptEditRequest,
) -> Result<wenlan_types::RevisionAcceptResponse, WenlanError> {
    if edit.content.trim().is_empty() {
        return Err(WenlanError::Validation(
            "edited revision content must not be empty".into(),
        ));
    }
    refuse_replaced_card(db, id).await?;
    let result = if let Some(card) = resolve_page_revision_card(db, id).await? {
        if card.revision_id != id {
            return Err(WenlanError::NotFound(format!(
                "No exact pending revision: {id}"
            )));
        }
        match accept_page_revision_card_with_edit(db, card, knowledge_path, agent, Some(edit)).await
        {
            Ok(result) => result,
            Err(error) => return Err(explain_replaced(db, id, error).await),
        }
    } else {
        let (target_source_id, revision_source_id) =
            db.accept_pending_revision_with_edit(id, Some(edit)).await?;
        wenlan_types::RevisionAcceptResponse {
            target_source_id,
            revision_source_id,
            wrote: true,
            skipped_tools: Vec::new(),
        }
    };
    log_activity_best_effort(db, agent, "revision_accept", &result.target_source_id).await;
    Ok(result)
}

/// Dismiss a pending memory revision. Canonical entry for both
/// agent-triggered (`/api/memory/revision/{id}/dismiss`) and daemon-internal
/// triggers. Unstages the pending revision (clears its false revision link,
/// keeping it as an independent row); the original is untouched.
/// Returns `NotFound` if no pending revision exists for the supplied id.
///
/// A PAGE revision card is the exception and is DELETED, mirroring the accept
/// path's `consume_revision_id`. Unstage-and-keep is right for a memory card,
/// which is a distinct capture that merely topic-matched; a page card is
/// manufactured by `stage_page_revision_card` from the page's own prose, so
/// keeping it would leave a permanent standalone copy of the page body in
/// `memories` — reachable from every memory reader, carrying none of the
/// page's truth state.
pub async fn dismiss_pending_revision(
    db: &MemoryDB,
    id: &str,
    agent: &str,
) -> Result<wenlan_types::RevisionDismissResponse, WenlanError> {
    refuse_replaced_card(db, id).await?;
    if let Some(card) = resolve_page_revision_card(db, id).await? {
        db.delete_by_source_id("memory", &card.revision_id).await?;
        saved_rule_card_gone(db, &card.revision_id).await;
        log_activity_best_effort(db, agent, "revision_dismiss", &card.page_id).await;
        return Ok(wenlan_types::RevisionDismissResponse {
            target_source_id: card.page_id,
            wrote: false,
            dismissed: true,
        });
    }

    let (target_source_id, _revision_source_id) = db.dismiss_pending_revision(id).await?;
    log_activity_best_effort(db, agent, "revision_dismiss", &target_source_id).await;
    Ok(wenlan_types::RevisionDismissResponse {
        target_source_id,
        wrote: false,
        dismissed: true,
    })
}

/// Dismiss all awaiting-review contradiction flags for a memory. Canonical
/// entry for both agent-triggered (`/api/memory/contradiction/{source_id}/dismiss`)
/// and daemon-internal triggers. `wrote: true` is best-effort: the DB method
/// silently no-ops when no rows match. See spec §3 for the caveat.
pub async fn dismiss_contradiction(
    db: &MemoryDB,
    source_id: &str,
    agent: &str,
) -> Result<wenlan_types::ContradictionDismissResponse, WenlanError> {
    db.dismiss_contradiction_for_source(source_id).await?;
    log_activity_best_effort(db, agent, "contradiction_dismiss", source_id).await;
    Ok(wenlan_types::ContradictionDismissResponse {
        source_id: source_id.to_string(),
        wrote: true,
    })
}
