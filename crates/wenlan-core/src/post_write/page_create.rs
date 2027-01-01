use super::{log_activity_best_effort, WriteOutcome, WriteResult};
use crate::{
    db::{MemoryDB, UNFILED_SPACE_ID},
    error::WenlanError,
};
use std::{collections::HashSet, path::Path};
use wenlan_types::requests::CreateConceptRequest;

const VALID_PAGE_CREATION_KINDS: [&str; 6] = [
    "distilled",
    "authored",
    "research",
    "imported",
    "source",
    "original",
];

const PAGE_BIRTH_REVIEW_STATUS: &str = "unconfirmed";

/// The creation kind a page create lands as. An explicit kind is kept as
/// given (and validated by the caller). With no kind, the daemon picks:
/// enough distinct sources to clear the distillation floor
/// (`page_min_cluster_size`) make a "distilled" page; anything less,
/// including no sources at all, makes an "authored" page. This is how a page
/// written from a conversation lands without the caller choosing a kind.
pub fn resolve_page_creation_kind<'a>(
    requested: Option<&'a str>,
    source_memory_ids: &[String],
    page_min_cluster_size: usize,
) -> &'a str {
    if let Some(kind) = requested {
        return kind;
    }
    let distinct = source_memory_ids
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>()
        .len();
    if distinct > 0 && distinct >= page_min_cluster_size {
        "distilled"
    } else {
        "authored"
    }
}

#[cfg(test)]
type CreatePagePreDbGate = (
    String,
    tokio::sync::oneshot::Sender<()>,
    tokio::sync::oneshot::Receiver<()>,
);

#[cfg(test)]
pub(super) static CREATE_PAGE_PRE_DB_GATE: std::sync::Mutex<Option<CreatePagePreDbGate>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
async fn create_page_pre_db_pause(page_id: &str) {
    let gate = {
        let mut slot = CREATE_PAGE_PRE_DB_GATE.lock().unwrap();
        if slot
            .as_ref()
            .is_some_and(|(target, _, _)| target == page_id)
        {
            slot.take()
        } else {
            None
        }
    };
    if let Some((_, parked, resume)) = gate {
        let _ = parked.send(());
        let _ = resume.await;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn write_document_source_page_impl(
    db: &MemoryDB,
    page_id: &str,
    title: &str,
    summary: Option<&str>,
    content: &str,
    source_memory_ids: &[String],
    queue_source_id: &str,
    file_path: &str,
    expected_content_hash: Option<&str>,
    expected_page_version: Option<i64>,
    space: Option<&str>,
    agent: &str,
) -> Result<WriteResult, WenlanError> {
    if title.trim().is_empty() || content.trim().is_empty() || source_memory_ids.is_empty() {
        return Err(WenlanError::Validation(
            "document source Page requires title, content, and source ids".into(),
        ));
    }
    let source_refs: Vec<&str> = source_memory_ids.iter().map(String::as_str).collect();
    let now = chrono::Utc::now().to_rfc3339();
    let wrote = match expected_page_version {
        Some(version) => {
            db.replace_source_page_at_document_hash(
                page_id,
                title,
                summary,
                content,
                &source_refs,
                agent,
                queue_source_id,
                file_path,
                expected_content_hash,
                version,
            )
            .await?
        }
        None => {
            db.insert_document_source_page_at_hash(
                page_id,
                title,
                summary,
                content,
                &source_refs,
                &now,
                queue_source_id,
                file_path,
                expected_content_hash,
                space,
            )
            .await?
        }
    };
    if !wrote {
        return Err(WenlanError::Conflict(format!(
            "document source Page input changed: {page_id}"
        )));
    }

    let action = if expected_page_version.is_some() {
        "page_update"
    } else {
        "page_create"
    };
    let detail = format!("title={title}, sources={}", source_memory_ids.len());
    let ids = std::iter::once(page_id.to_string())
        .chain(source_memory_ids.iter().cloned())
        .collect::<Vec<_>>();
    if let Err(error) = db
        .log_agent_activity(agent, action, &ids, None, &detail)
        .await
    {
        log::warn!("[document_source_page] activity log failed: {error}");
    }
    Ok(WriteResult {
        version: None,
        basis_confirm: None,
        id: page_id.to_string(),
        attached_to: None,
        warnings: Vec::new(),
        wrote: true,
        revision_card_id: None,
        gated: false,
        acknowledged: false,
        outcome: WriteOutcome::Wrote,
        sentence_proposals: Vec::new(),
        edits_not_applied: Vec::new(),
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn replace_source_page_impl(
    db: &MemoryDB,
    page_id: &str,
    title: &str,
    summary: Option<&str>,
    content: &str,
    source_memory_ids: &[String],
    agent: &str,
) -> Result<WriteResult, WenlanError> {
    if title.trim().is_empty() || content.trim().is_empty() || source_memory_ids.is_empty() {
        return Err(WenlanError::Validation(
            "source Page replacement requires title, content, and source ids".into(),
        ));
    }
    let content = crate::export::provenance::validate_canonical_page_content(content)?;
    let current = db
        .get_page(page_id)
        .await?
        .ok_or_else(|| WenlanError::NotFound(format!("Page not found: {page_id}")))?;
    // A review lock holds a source page the same way a human edit does: the
    // enrichment replacement is a machine write and never lands on it. The
    // db-layer UPDATE carries the same predicate for a lock set after this read.
    if current.creation_kind != "source" || current.user_edited || current.review_required {
        return Err(WenlanError::Conflict(format!(
            "source Page {page_id} is not machine-owned"
        )));
    }

    // Nothing to write: this enrichment recomputed exactly what the page
    // already says. Mirrors the same early return on the Update path, and
    // matters more here — a document whose analysis LLM is unreachable rebuilds
    // a byte-identical stub body on every retry, and without this each retry
    // would bump the version and append another identical history row.
    //
    // Canonical storage is exact source, so compare the validated incoming
    // representation directly with the stored representation.
    let stored_sources: HashSet<&str> = current
        .source_memory_ids
        .iter()
        .map(String::as_str)
        .collect();
    let incoming_sources: HashSet<&str> = source_memory_ids.iter().map(String::as_str).collect();
    if current.title == title
        && current.summary.as_deref() == summary
        && current.content == content
        && stored_sources == incoming_sources
    {
        return Ok(WriteResult {
            version: None,
            basis_confirm: None,
            id: page_id.to_string(),
            attached_to: None,
            warnings: Vec::new(),
            wrote: false,
            revision_card_id: None,
            gated: false,
            acknowledged: false,
            outcome: WriteOutcome::Unchanged,
            sentence_proposals: Vec::new(),
            edits_not_applied: Vec::new(),
        });
    }

    let source_refs: Vec<&str> = source_memory_ids.iter().map(String::as_str).collect();
    if !db
        .replace_source_page(page_id, title, summary, content, &source_refs, agent)
        .await?
    {
        return Err(WenlanError::Conflict(format!(
            "source Page {page_id} changed ownership before replacement"
        )));
    }
    let detail = format!("title={title}, sources={}", source_memory_ids.len());
    let ids = std::iter::once(page_id.to_string())
        .chain(source_memory_ids.iter().cloned())
        .collect::<Vec<_>>();
    if let Err(error) = db
        .log_agent_activity(agent, "page_update", &ids, None, &detail)
        .await
    {
        log::warn!("[replace_source_page] activity log failed: {error}");
    }
    Ok(WriteResult {
        version: None,
        basis_confirm: None,
        id: page_id.to_string(),
        attached_to: None,
        warnings: Vec::new(),
        wrote: true,
        revision_card_id: None,
        gated: false,
        outcome: WriteOutcome::Wrote,
        acknowledged: false,
        sentence_proposals: Vec::new(),
        edits_not_applied: Vec::new(),
    })
}

pub(super) async fn attach_page_sources_checked(
    db: &MemoryDB,
    page_id: &str,
    source_memory_ids: &[String],
    link_reason: &str,
    agent: &str,
    snapshots: &[crate::db::CitationSourceSnapshot],
) -> Result<WriteResult, WenlanError> {
    if !snapshots.is_empty() {
        db.link_page_sources_with_citation_snapshot(
            page_id,
            source_memory_ids,
            link_reason,
            snapshots,
        )
        .await?;
    } else {
        for sid in source_memory_ids {
            db.link_page_source(page_id, sid, link_reason).await?;
        }
    }
    log_activity_best_effort(db, agent, "page_attach", page_id).await;
    Ok(WriteResult {
        version: None,
        basis_confirm: None,
        id: page_id.to_string(),
        attached_to: Some(page_id.to_string()),
        warnings: vec![],
        wrote: true,
        revision_card_id: None,
        gated: false,
        outcome: WriteOutcome::Wrote,
        acknowledged: false,
        sentence_proposals: Vec::new(),
        edits_not_applied: Vec::new(),
    })
}

async fn page_source_reference_exists(
    db: &MemoryDB,
    creation_kind: &str,
    source_id: &str,
) -> Result<bool, WenlanError> {
    if db.get_memory_detail(source_id).await?.is_some() {
        return Ok(true);
    }
    if creation_kind != "source" {
        return Ok(false);
    }
    db.has_active_non_episode_memory_id(source_id).await
}

pub(super) struct CreatePageInput<'a> {
    pub(super) page_id: Option<&'a str>,
    pub(super) req: CreateConceptRequest,
    pub(super) agent: &'a str,
    pub(super) knowledge_path: Option<&'a Path>,
    pub(super) page_min_cluster_size: usize,
    pub(super) page_match_threshold: f64,
    pub(super) citations_json: Option<&'a str>,
    pub(super) citation_snapshots: &'a [crate::db::CitationSourceSnapshot],
    pub(super) basis_marks: &'a [(String, i64)],
    pub(super) basis_space_guard: Option<&'a crate::read_scope::ReadScope>,
    pub(super) skip_protected_title_match: bool,
    pub(super) member_write: bool,
    pub(super) research_write: Option<crate::db::research_write::ResearchWriteFence>,
    pub(super) new_page_only: bool,
    pub(super) grant: &'a crate::truth_contract::TruthGrant,
}

/// Whether each source may be added to this page now. Nothing would write in
/// the others, so they would only mark it as out of date (UX-ASK-10).
async fn all_may_join(db: &MemoryDB, page: &str, ids: &[String]) -> Result<bool, WenlanError> {
    let may = crate::page_waits::that_may_grow(db, page, ids).await?;
    Ok(may.len() == ids.len())
}

/// The result of a create that found the page and changed nothing.
fn already_exists(id: String, title: &str) -> WriteResult {
    WriteResult {
        version: None,
        basis_confirm: None,
        id,
        attached_to: None,
        warnings: vec![format!(
            "Page '{title}' already exists; no duplicate was created"
        )],
        wrote: false,
        revision_card_id: None,
        gated: false,
        outcome: WriteOutcome::Unchanged,
        acknowledged: false,
        sentence_proposals: Vec::new(),
        edits_not_applied: Vec::new(),
    }
}

pub(super) async fn create_page_impl(
    db: &MemoryDB,
    input: CreatePageInput<'_>,
) -> Result<WriteResult, WenlanError> {
    let CreatePageInput {
        page_id,
        mut req,
        agent,
        knowledge_path,
        page_min_cluster_size,
        page_match_threshold,
        citations_json,
        citation_snapshots,
        basis_marks,
        basis_space_guard,
        skip_protected_title_match,
        member_write,
        research_write,
        new_page_only,
        grant,
    } = input;

    // Pre-write validation
    if req.title.trim().is_empty() {
        return Err(WenlanError::Validation(
            "page title must not be empty".into(),
        ));
    }
    if req.content.trim().is_empty() {
        return Err(WenlanError::Validation(
            "page content must not be empty".into(),
        ));
    }
    crate::export::provenance::validate_canonical_page_content(&req.content)?;
    let creation_kind = resolve_page_creation_kind(
        req.creation_kind.as_deref(),
        &req.source_memory_ids,
        page_min_cluster_size,
    )
    .to_string();
    if member_write
        && !matches!(
            creation_kind.as_str(),
            "authored" | "research" | "distilled" | "original"
        )
    {
        return Err(WenlanError::Validation(
            "this kind of page cannot be created in a shared Space".into(),
        ));
    }
    if creation_kind == "distilled" && req.source_memory_ids.is_empty() {
        return Err(WenlanError::Validation(
            "distilled page must cite at least one source memory".into(),
        ));
    }
    if !VALID_PAGE_CREATION_KINDS.contains(&creation_kind.as_str()) {
        return Err(WenlanError::Validation(format!(
            "invalid creation_kind '{creation_kind}' (expected one of: distilled, authored, research, imported, source, original)"
        )));
    }
    if creation_kind == "source" && page_id.is_none() {
        return Err(WenlanError::Validation(
            "source page requires a deterministic page id".into(),
        ));
    }
    if creation_kind == "source" && req.source_memory_ids.is_empty() {
        return Err(WenlanError::Validation(
            "source page must cite at least one source memory".into(),
        ));
    }
    let distinct_source_count = req
        .source_memory_ids
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>()
        .len();
    if creation_kind == "distilled" && distinct_source_count < page_min_cluster_size {
        return Err(WenlanError::Validation(format!(
            "distilled page requires at least {page_min_cluster_size} distinct source memories (got {distinct_source_count})"
        )));
    }
    let review_status = PAGE_BIRTH_REVIEW_STATUS;
    // Resolution check: every source id must exist
    for sid in &req.source_memory_ids {
        if !page_source_reference_exists(db, &creation_kind, sid).await? {
            return Err(WenlanError::Validation(format!(
                "source memory '{sid}' does not exist"
            )));
        }
    }
    if page_id.is_none() && creation_kind != "source" {
        req.title = crate::page_titles::title_case_if_lowercase_ascii(req.title.trim());
        let scope = basis_space_guard
            .cloned()
            .unwrap_or(crate::read_scope::ReadScope::Global);
        let space = req.workspace.as_deref().or(req.space.named());
        if let Some(existing) = crate::page_titles::strict_same_title_note_for(
            db,
            &scope,
            space,
            &req.title,
            skip_protected_title_match,
            member_write,
        )
        .await?
        {
            if !db
                .stopped_pages(grant, std::slice::from_ref(&existing.page_id))
                .await?
                .is_empty()
            {
                return Err(WenlanError::AgentDisabled(
                    crate::truth_contract::PAGE_STOPPED.into(),
                ));
            }
            if research_write.is_some() {
                return Err(WenlanError::Conflict(format!(
                    "organizing topic already exists: {}; read it and write_page with its page_id",
                    existing.page_id
                )));
            }
            if skip_protected_title_match && existing.protected {
                return Ok(WriteResult {
                    version: None,
                    basis_confirm: None,
                    id: existing.page_id,
                    attached_to: None,
                    warnings: vec![format!(
                        "Page '{}' already exists and is hand-edited or locked; nothing was changed",
                        existing.title
                    )],
                    wrote: false,
                    revision_card_id: None,
                    gated: false,
                    outcome: WriteOutcome::Unchanged,
                    acknowledged: false,
                    sentence_proposals: Vec::new(),
                    edits_not_applied: Vec::new(),
                });
            }
            // A same-title match is safe to reuse for a member because the
            // query above filters it through the shared-read eligibility
            // predicate. Keep that reuse read-only: source attachment has a
            // separate transaction path and must not race a page becoming
            // private after this lookup.
            if !member_write
                && !new_page_only
                && !req.source_memory_ids.is_empty()
                && all_may_join(db, &existing.page_id, &req.source_memory_ids).await?
            {
                return attach_page_sources_checked(
                    db,
                    &existing.page_id,
                    &req.source_memory_ids,
                    "same_title",
                    agent,
                    citation_snapshots,
                )
                .await;
            }
            return Ok(already_exists(existing.page_id, &existing.title));
        }
    }
    // Hallucination guard (only when sources are present). An original is
    // the AI's own output kept verbatim from the chat it cites, not prose
    // synthesized from it, so it is not held to similarity with that chat.
    if !req.source_memory_ids.is_empty() && creation_kind != "original" {
        let passed =
            crate::kg_quality::hallucination_guard(db, &req.content, &req.source_memory_ids)
                .await?;
        if !passed {
            return Err(WenlanError::Validation(
                "page body diverges from cited sources (cos sim < 0.6)".into(),
            ));
        }
    }

    // Semantic dedup searches pages by workspace and edit state, not the
    // member eligibility predicate. A member create must not attach to a
    // hidden same-Space page discovered through its embedding.
    if creation_kind == "distilled" && !member_write {
        let embed_text =
            crate::pages::page_embedding_text(&req.title, req.summary.as_deref(), &req.content);
        let embedding = match db.generate_embeddings(&[embed_text]) {
            Ok(mut embeddings) => embeddings.pop(),
            Err(e) => {
                log::warn!("[create_page] dedup embedding failed: {e}");
                None
            }
        };
        let workspace = req
            .workspace
            .as_deref()
            .or(req.space.as_deref())
            .or_else(|| {
                matches!(req.space, wenlan_types::WriteSpaceTarget::Uncategorized)
                    .then_some(UNFILED_SPACE_ID)
            });
        if let (Some(embedding), Some(workspace)) = (embedding, workspace) {
            if let Some(matched) = db
                .find_matching_page_scoped(
                    req.entity_id.as_deref(),
                    &embedding,
                    page_match_threshold,
                    Some(workspace),
                    false,
                )
                .await?
            {
                if !grant.allows_page(&matched.content) {
                    return Err(WenlanError::AgentDisabled(
                        crate::truth_contract::PAGE_STOPPED.into(),
                    ));
                }
                if research_write.is_some() {
                    return Err(WenlanError::Conflict(format!(
                        "organizing topic matches {}; read it and write_page with its page_id",
                        matched.id
                    )));
                }
                if new_page_only || !all_may_join(db, &matched.id, &req.source_memory_ids).await? {
                    return Ok(already_exists(matched.id, &matched.title));
                }
                let matched_id = matched.id;
                return attach_page_sources_checked(
                    db,
                    &matched_id,
                    &req.source_memory_ids,
                    "page_write_attach",
                    agent,
                    citation_snapshots,
                )
                .await;
            }
        }
    }

    // Build page
    let id = page_id
        .map(str::to_string)
        .unwrap_or_else(crate::pages::new_page_id);
    let now = chrono::Utc::now().to_rfc3339();
    let page = crate::pages::Page {
        matched_section: None,
        id: id.clone(),
        title: req.title.clone(),
        summary: req.summary.clone(),
        content: req.content.clone(),
        entity_id: req.entity_id.clone(),
        space: req.space.named().map(str::to_string),
        source_memory_ids: req.source_memory_ids.clone(),
        version: 1,
        status: "active".to_string(),
        created_at: now.clone(),
        last_compiled: now.clone(),
        last_modified: now.clone(),
        sources_updated_count: 0,
        stale_reason: None,
        pending_rebuild: None,
        refresh_blocked_reason: None,
        review_required: false,
        user_edited: false,
        relevance_score: 0.0,
        last_edited_by: None,
        last_edited_at: None,
        human_edited_at: None,
        last_delta_summary: None,
        changelog: None,
        creation_kind: creation_kind.clone(),
        review_status: review_status.to_string(),
        workspace: req.workspace.clone(),
        citations: citations_json
            .and_then(|raw| serde_json::from_str(raw).ok())
            .unwrap_or_default(),
        // `insert_page` never sets `kind` explicitly, so the row lands with the
        // schema DEFAULT ('concept') -- mirror that here for consistency.
        kind: "concept".to_string(),
        truth: None,
    };

    // md-first write (only if a knowledge_path was provided)
    let projection = knowledge_path.map(|path| {
        crate::export::knowledge::KnowledgeProjectionWrite::new(path.to_path_buf(), db)
    });
    if let Some(ref projection) = projection {
        let _ = projection
            .write_page_gated(db, &page)
            .await
            .map_err(|e| WenlanError::VectorDb(format!("write_page: {e}")))?;
    }

    #[cfg(test)]
    create_page_pre_db_pause(&id).await;

    // DB index
    let source_refs: Vec<&str> = req.source_memory_ids.iter().map(|s| s.as_str()).collect();
    if let Err(e) = db
        .insert_page_with_basis(
            &id,
            &req.title,
            req.summary.as_deref(),
            &req.content,
            req.entity_id.as_deref(),
            req.space.as_deref(),
            &source_refs,
            &now,
            &creation_kind,
            review_status,
            req.workspace.as_deref(),
            citations_json,
            basis_marks,
            agent,
            basis_space_guard,
            citation_snapshots,
            research_write.as_ref(),
        )
        .await
    {
        // Rollback md if it was written
        if let Some(ref projection) = projection {
            if let Err(rb) = projection.remove_page(&id) {
                log::warn!(
                    "[create_page] DB insert failed and md rollback also failed for {id}: db_err={e}, rollback_err={rb}"
                );
            }
        }
        return Err(e);
    }
    drop(projection);

    // Post-write enrichment
    let mut warnings: Vec<String> = Vec::new();

    // A new page does not ask whether to keep it: the AI tool wrote it on the
    // person's behalf, and a keep/archive card on every birth reads as "needs
    // review" when nothing does. Thin pages are left to the maintenance lanes.

    // The library-wide sweep can update links on notes a member cannot see.
    if !member_write {
        if let Err(e) = db.resolve_orphan_page_links().await {
            log::warn!("[create_page] orphan link resolve failed for {id}: {e}");
            warnings.push(format!("orphan link resolve failed: {e}"));
        }
    }

    // 2. Activity log: page first, followed by source ids.
    let detail = format!(
        "title={}, sources={}",
        req.title,
        req.source_memory_ids.len()
    );
    let ids = std::iter::once(id.clone())
        .chain(req.source_memory_ids.iter().cloned())
        .collect::<Vec<_>>();
    if let Err(e) = db
        .log_agent_activity(agent, "page_create", &ids, None, &detail)
        .await
    {
        log::warn!("[create_page] activity log failed: {e}");
    }

    Ok(WriteResult {
        version: None,
        basis_confirm: None,
        id,
        attached_to: None,
        warnings,
        wrote: true,
        revision_card_id: None,
        gated: false,
        outcome: WriteOutcome::Wrote,
        acknowledged: false,
        sentence_proposals: Vec::new(),
        edits_not_applied: Vec::new(),
    })
}
