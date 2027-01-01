// SPDX-License-Identifier: Apache-2.0
//! Routes for **steep on demand**: the caller's AI tool lists the notes
//! waiting for steep, claims one, and commits its rewrite.
//!
//! The protocol and its checks live in `wenlan_core::steep`. This module frames
//! them as HTTP and decides what the caller may see: a note outside its Space
//! or truth grant is left out of the list and answers a claim as missing.

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;
use tokio::sync::RwLock;

use wenlan_core::db::MemoryDB;
use wenlan_core::steep::SteepError;
use wenlan_types::{
    SteepClaimRequest, SteepClaimResponse, SteepCommitRequest, SteepCommitResponse,
    SteepWorklistResponse,
};

use crate::error::ServerError;
use crate::page_basis_routes::visible_ids;
use crate::route_registry::{get, post, TrackedRouter};
use crate::state::{ServerState, SharedState};

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/steep/worklist", get(handle_steep_worklist))
        .route("/api/steep/claim", post(handle_steep_claim))
        .route("/api/steep/commit", post(handle_steep_commit))
        .route(
            "/api/steep/sentences",
            get(crate::sentence_check::handle_waiting),
        )
        .route(
            "/api/steep/sentences/next",
            post(crate::sentence_check::handle_next),
        )
}

/// 404 for a note the caller cannot have, 409 for one it cannot have right
/// now, 422 for a rewrite the citation check refused (the hold is kept, so
/// the caller fixes the text and commits again), 400 for a malformed ask.
/// Steep's own refusals lead with their code (`steep_changed: ...`) so the
/// MCP client can hand the reason to the agent, which acts on it.
pub(crate) fn steep_error(error: SteepError) -> ServerError {
    let message = match error.code() {
        Some(code) => format!("{code}: {error}"),
        None => error.to_string(),
    };
    match error {
        SteepError::NotFound => ServerError::NotFound("page not found".into()),
        SteepError::NotWaiting(_)
        | SteepError::Held(_)
        | SteepError::Changed(_)
        | SteepError::PageExists(_)
        | SteepError::TokenGone => ServerError::Conflict(message),
        SteepError::CitationGate(_) => ServerError::ValidationError(message),
        SteepError::Invalid(_) => ServerError::BadRequest(message),
        SteepError::Db(inner) => ServerError::from(inner),
    }
}

/// Whether a background model judges changed code (the recheck lane's own
/// gate: background AI on and an everyday model there). When none does, steep
/// hands that judging to the caller's small model.
fn background_judges_code(state: &ServerState) -> bool {
    background_does_everyday(state)
}

/// Whether Wenlan's own everyday model does the background work (background
/// AI on and an everyday model there): the same gate decides who judges
/// changed code and who organizes new material. When none does, steep hands
/// that work to the caller's small model.
pub(crate) fn background_does_everyday(state: &ServerState) -> bool {
    let config = wenlan_core::config::load_config();
    if !config.background_ai_enabled() {
        return false;
    }
    let pin = wenlan_core::refinery::EverydaySource::parse(config.everyday_source.as_deref());
    wenlan_core::refinery::resolve_everyday(
        pin,
        state.api_llm.as_ref(),
        state.external_llm.as_ref(),
        state.llm.as_ref(),
    )
    .llm
    .is_some()
}

async fn open_db(state: &Arc<RwLock<ServerState>>) -> Result<Arc<MemoryDB>, ServerError> {
    state
        .read()
        .await
        .db
        .clone()
        .ok_or(ServerError::DbNotInitialized)
}

#[derive(Debug, Deserialize)]
pub struct SteepWorklistQuery {
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    cursor: Option<String>,
}

/// GET /api/steep/worklist?space=&limit=&cursor=
///
/// The notes waiting for steep that the caller may see, newest change first,
/// with the full count, after a check of the code they rely on. Needs no
/// model.
pub async fn handle_steep_worklist(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Query(query): Query<SteepWorklistQuery>,
) -> Result<Json<SteepWorklistResponse>, ServerError> {
    let db = open_db(&state).await?;
    let judge_code = !background_judges_code(&*state.read().await);
    let scope = crate::read_scope::effective_read_scope(
        &db,
        query.space.as_deref(),
        header_space.as_deref(),
    )
    .await?;
    // Code changed, renamed or deleted since the last look is steep's work
    // too, so the files are looked at first (cheap: a `stat` per quiet file).
    crate::code_basis_routes::recheck_for_list(&db, &scope).await;
    let waiting = wenlan_core::steep::waiting_page_ids(&db).await?;
    let visible = visible_ids(&db, &view.grant, &scope, &waiting).await?;
    let list = wenlan_core::steep::list_work(
        &db,
        &scope,
        |id| visible.contains(id),
        query.limit.unwrap_or(20),
        query.cursor.as_deref(),
        judge_code,
    )
    .await?;
    // Best effort: a failed count leaves the list as it was.
    let new_total = wenlan_core::steep_new::worth_a_run(&db, &scope)
        .await
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
        .unwrap_or(0);
    Ok(Json(SteepWorklistResponse {
        items: list.items,
        total: list.total,
        next_cursor: list.next_cursor,
        new_total,
        to_check: list.to_check,
    }))
}

/// POST /api/steep/claim
///
/// Snapshot one note and its surviving sources, numbered, and hold it for
/// this caller. The plan says whether to rewrite it, stage the rewrite as a
/// revision card, or leave it to the user.
pub async fn handle_steep_claim(
    State(state): State<Arc<RwLock<ServerState>>>,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Json(req): Json<SteepClaimRequest>,
) -> Result<Json<SteepClaimResponse>, ServerError> {
    let (db, judge_instructions) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            (!background_judges_code(&s)).then(|| s.prompts.code_basis_recheck.clone()),
        )
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    // The claim hands out the note and its sources in full: a note the caller
    // may not read in full is not there for it.
    view.require_pages(&db, std::slice::from_ref(&req.page_id))
        .await?;
    let visible = visible_ids(&db, &view.grant, &scope, std::slice::from_ref(&req.page_id)).await?;
    if !visible.contains(&req.page_id) {
        return Err(ServerError::NotFound("page not found".into()));
    }
    // The claim hands out the pages the note relies on in full too: a note
    // relying on a page the caller may not read stays with the person.
    let basis_ids: Vec<String> = db
        .list_page_basis(&req.page_id)
        .await?
        .into_iter()
        .filter(|basis| {
            basis.state == wenlan_core::db::BASIS_STATE_OK
                || basis.state == wenlan_core::db::BASIS_STATE_PENDING
        })
        .map(|basis| basis.basis_page_id)
        .collect();
    if !basis_ids.is_empty() {
        let readable = visible_ids(&db, &view.grant, &scope, &basis_ids).await?;
        if basis_ids.iter().any(|id| !readable.contains(id)) {
            let page = db
                .get_page(&req.page_id)
                .await?
                .ok_or_else(|| ServerError::NotFound("page not found".into()))?;
            return Ok(Json(SteepClaimResponse {
                page_id: page.id,
                title: page.title,
                plan: wenlan_types::steep::STEEP_PLAN_NEEDS_YOU.to_string(),
                token: None,
                held_until: None,
                version: page.version,
                stale_reason: page.stale_reason.unwrap_or_default(),
                current_content: page.content,
                sources: Vec::new(),
                code: Vec::new(),
                judge_instructions: None,
                code_checks: Vec::new(),
                bases: Vec::new(),
                note: "This page relies on a page you cannot read, so its owner updates it.".into(),
            }));
        }
    }
    let claim = wenlan_core::steep::claim(&db, &req.page_id, &scope, judge_instructions.as_deref())
        .await
        .map_err(steep_error)?;
    Ok(Json(SteepClaimResponse {
        page_id: claim.page_id,
        title: claim.title,
        plan: claim.plan.to_string(),
        token: claim.token,
        held_until: claim.held_until,
        version: claim.version,
        stale_reason: claim.stale_reason,
        current_content: claim.current_content,
        sources: claim.sources,
        code: claim.code,
        judge_instructions: claim.judge_instructions,
        code_checks: claim.code_checks,
        bases: claim.bases,
        note: claim.note,
    }))
}

/// POST /api/steep/commit
///
/// Settle a claimed note with the claim's token: write the rewrite (or stage
/// it as a revision card), record that the note still holds, or give it back.
/// Refused with nothing written when the note or its sources moved since the
/// claim. The same token twice returns the first result.
pub async fn handle_steep_commit(
    view: crate::truth_guard::TruthView,
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: axum::http::HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    Json(req): Json<SteepCommitRequest>,
) -> Result<Json<SteepCommitResponse>, ServerError> {
    let (db, page_root) = {
        let s = state.read().await;
        (
            s.db.clone().ok_or(ServerError::DbNotInitialized)?,
            s.lint_config.page_root().map(std::path::Path::to_path_buf),
        )
    };
    if view.grant.is_tool() {
        if let Some(id) = wenlan_core::steep::commit_page_id(&db, &req.token).await? {
            view.require_pages(&db, std::slice::from_ref(&id)).await?;
        }
    }
    // The tool committing is named on the page's history and on a revision
    // card, as for write_page. Only the header counts.
    let agent = crate::agent_presence::agent_name_header(&headers)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    // A tool that rewrites a page is registered like a memory writer, so
    // its recall sees the pages it wrote. Giving a claim back is not a write.
    if req.action != wenlan_types::steep::STEEP_ACTION_RELEASE {
        crate::agent_presence::note_page_writer(
            &db,
            crate::agent_presence::calling_tool(&headers, None).as_deref(),
        )
        .await?;
    }
    let session = crate::session_routes::extract_session_ref(&headers);
    let write_started_at = chrono::Utc::now().timestamp();
    let done = wenlan_core::steep::commit_saying(
        &db,
        &req.token,
        &req.action,
        req.content.as_deref(),
        &req.answers,
        &req.left_out,
        page_root.as_deref(),
        agent.as_deref(),
    )
    .await
    .map_err(steep_error)?;
    // The conversation behind the rewrite, recorded on the version it wrote.
    // Best effort, as for write_page: the page is already written.
    if let (Some(session), "written", false) = (&session, done.outcome, done.replayed) {
        let space = db
            .get_page(&done.page_id)
            .await
            .ok()
            .flatten()
            .and_then(|p| p.space);
        if let Err(error) = db
            .stamp_page_history_session(&done.page_id, write_started_at, session, space.as_deref())
            .await
        {
            tracing::warn!(
                "[session] failed to stamp page {} with {session}: {error}",
                done.page_id
            );
        }
    }
    let mut warnings = match (done.outcome, req.content.as_deref()) {
        ("written" | "review_card", Some(content)) => {
            wenlan_core::diagrams::diagram_warnings(content)
        }
        _ => Vec::new(),
    };
    warnings.extend(crate::page_routes::edits_not_applied_warning(
        &done.edits_not_applied,
    ));
    if done.replayed && done.outcome == "written" {
        warnings.push(
            "This rewrite was already saved. Its first answer named any of the person's \
             sentences the page kept; read the page if you did not get that answer."
                .to_string(),
        );
    }
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let link_targets = match db.get_page(&done.page_id).await? {
        Some(page)
            if scope.matches(page.workspace.as_deref().or(page.space.as_deref()))
                && done.outcome != "released" =>
        {
            let sources = db
                .get_memory_contents_by_ids(&page.source_memory_ids)
                .await?;
            wenlan_core::steep_new::unused_link_targets_for(
                &view.grant,
                &db,
                &scope,
                page.workspace.as_deref().or(page.space.as_deref()),
                &sources,
                &page.id,
                &page.content,
            )
            .await
        }
        _ => Vec::new(),
    };
    let edits = |waits: bool| {
        let held = done.edits_not_applied.iter();
        held.filter(|edit| edit.proposal_id.is_some() == waits)
            .count() as u32
    };
    let (changes_waiting, changes_not_made) = (edits(true), edits(false));
    let next_step = match done.outcome {
        "review_card" => "The page did not change: the revision card waits for the person. Continue with the next waiting page of your list; call steep with action \"list\" only when you have none.",
        "judged" => "If your answers settled something and more is still stale or not checked, claim this page again. Otherwise continue with the next waiting page of your list.",
        _ => "Continue with the next waiting page of your list; call steep with action \"list\" only when you have none.",
    };
    Ok(Json(SteepCommitResponse {
        page_id: done.page_id,
        outcome: done.outcome.to_string(),
        version: done.version.filter(|_| done.outcome == "written"),
        changes_waiting,
        changes_not_made,
        revision_card_id: done.revision_card_id,
        citations: done.citations,
        judged: done.judged,
        replayed: done.replayed,
        warnings,
        link_targets,
        next_step: next_step.to_string(),
    }))
}
