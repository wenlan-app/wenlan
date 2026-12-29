// SPDX-License-Identifier: Apache-2.0
//! The in-chat check (UX-CHAT-1/2/6).
//!
//! `POST /api/check` is what the Claude Code Stop hook (and the MCP
//! `check_reply` tool) send the AI's latest reply to; `POST /api/check/context`
//! is the UserPromptSubmit side (Claude Code and Codex), which also hands out
//! the remembered facts the prompt bears on (UX-MEM-8). The rules are in `wenlan_core::chat_check`;
//! this file only frames HTTP and enforces the one-second budget: a check
//! that cannot answer in time returns an empty answer marked `timeout`, so
//! the caller skips and the chat is never held up.

use crate::error::ServerError;
use crate::route_registry::{post, TrackedRouter};
use crate::state::{ServerState, SharedState};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use std::sync::Arc;
use tokio::sync::RwLock;
use wenlan_core::chat_check::CHECK_BUDGET;
use wenlan_types::chat_check::{
    ChatCheckRequest, ChatCheckResponse, ChatCheckSkipped, ChatContextRequest, ChatContextResponse,
    DecisionSource,
};
use wenlan_types::sessions::SessionRef;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/check", post(handle_check))
        .route("/api/check/context", post(handle_check_context))
}

/// The in-chat check is opt-in: it runs only after the person turns it on
/// (`chat_check_enabled` in the config, `PUT /api/config`).
fn chat_check_enabled() -> bool {
    wenlan_core::config::load_config().chat_check_enabled
}

/// The session the check runs for: the body's, else the session header's.
/// A value that is not `<tool>:<id>` is ignored, like the header.
fn session_of(body: Option<&str>, headers: &HeaderMap) -> Option<String> {
    body.map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| SessionRef::parse(s).ok())
        .or_else(|| crate::session_routes::extract_session_ref(headers))
        .map(|s| s.to_string())
}

/// A check can name its session in the body, so the tool in it is held to the
/// same rule as one named in a header.
async fn refuse_a_session_turned_off(
    state: &Arc<RwLock<ServerState>>,
    headers: &HeaderMap,
    body: Option<&str>,
) -> Result<(), ServerError> {
    let tool = session_of(body, headers)
        .and_then(|s| SessionRef::parse(&s).ok())
        .map(|s| s.tool);
    crate::agent_presence::refuse_changes_from_a_tool_turned_off(state, headers, tool.as_deref())
        .await
}

fn primary_space<'a>(space: Option<&'a str>, workspace: Option<&'a str>) -> Option<&'a str> {
    space
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(workspace.map(str::trim).filter(|s| !s.is_empty()))
}

async fn db_of(
    state: &Arc<RwLock<ServerState>>,
) -> Result<Arc<wenlan_core::db::MemoryDB>, ServerError> {
    let s = state.read().await;
    s.db.clone().ok_or(ServerError::DbNotInitialized)
}

/// A source page the truth gate hides from this caller is dropped, and the
/// link falls back to the memory itself.
async fn hide_unservable_pages(
    db: &wenlan_core::db::MemoryDB,
    view: &crate::truth_guard::TruthView,
    sources: &mut [&mut DecisionSource],
) -> Result<(), ServerError> {
    let ids: Vec<String> = sources
        .iter()
        .filter_map(|s| s.page.as_ref().map(|p| p.page_id.clone()))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let visible: std::collections::HashSet<String> =
        wenlan_core::truth_adapter::filter_page_refs(db, &view.grant, ids, |id| id.as_str())
            .await?
            .into_iter()
            .collect();
    for source in sources.iter_mut() {
        if source
            .page
            .as_ref()
            .is_some_and(|p| !visible.contains(&p.page_id))
        {
            source.page = None;
            source.link = wenlan_types::chat_check::memory_link(&source.memory_id);
        }
    }
    Ok(())
}

/// POST /api/check
pub async fn handle_check(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Json(req): Json<ChatCheckRequest>,
) -> Result<Json<ChatCheckResponse>, ServerError> {
    refuse_a_session_turned_off(&state, &headers, req.session.as_deref()).await?;
    if !chat_check_enabled() {
        return Ok(Json(ChatCheckResponse {
            skipped: Some(ChatCheckSkipped::Off),
            ..Default::default()
        }));
    }
    let db = db_of(&state).await?;
    let session = session_of(req.session.as_deref(), &headers);
    let work = async {
        let scope = crate::read_scope::effective_read_scope(
            &db,
            primary_space(req.space.as_deref(), req.workspace.as_deref()),
            header_space.as_deref(),
        )
        .await?;
        let mut response = wenlan_core::chat_check::check_against_decisions(
            &db,
            &req.reply,
            session.as_deref(),
            &scope,
            chrono::Local::now(),
        )
        .await?;
        let mut sources: Vec<&mut DecisionSource> = response
            .reminders
            .iter_mut()
            .map(|r| &mut r.source)
            .collect();
        hide_unservable_pages(&db, &view, &mut sources).await?;
        Ok::<_, ServerError>(response)
    };
    match tokio::time::timeout(CHECK_BUDGET, work).await {
        Ok(result) => result.map(Json),
        Err(_) => {
            tracing::debug!("[check] reply check passed its budget; returning nothing");
            Ok(Json(ChatCheckResponse {
                skipped: Some(ChatCheckSkipped::Timeout),
                ..Default::default()
            }))
        }
    }
}

/// POST /api/check/context
///
/// Past decisions (only while the in-chat check is on) and remembered facts
/// (always, UX-MEM-8) that bear on the prompt. Both share the one budget: the
/// decisions are looked for first, and facts not found by the end of the
/// budget are left out, so the prompt never waits longer than before.
pub async fn handle_check_context(
    State(state): State<Arc<RwLock<ServerState>>>,
    headers: axum::http::HeaderMap,
    crate::space_header::SpaceHeader(header_space): crate::space_header::SpaceHeader,
    view: crate::truth_guard::TruthView,
    Json(req): Json<ChatContextRequest>,
) -> Result<Json<ChatContextResponse>, ServerError> {
    refuse_a_session_turned_off(&state, &headers, req.session.as_deref()).await?;
    if req.prompt.trim().is_empty() {
        return Ok(Json(ChatContextResponse {
            skipped: Some(ChatCheckSkipped::Empty),
            ..Default::default()
        }));
    }
    let decisions_on = chat_check_enabled();
    // Facts are private memories: a caller that may not read them (a
    // teammate through a hosted Space) gets none, as from recall.
    let facts_allowed = crate::team_actor::can_read_private_memories(&headers);
    if !decisions_on && !facts_allowed {
        return Ok(Json(ChatContextResponse {
            skipped: Some(ChatCheckSkipped::Off),
            ..Default::default()
        }));
    }
    let db = db_of(&state).await?;
    let (fact_floor, facts_per_prompt) = {
        let s = state.read().await;
        (s.fact_floor, s.facts_per_prompt)
    };
    let deadline = tokio::time::Instant::now() + CHECK_BUDGET;
    let first = async {
        let scope = crate::read_scope::effective_read_scope(
            &db,
            primary_space(req.space.as_deref(), req.workspace.as_deref()),
            header_space.as_deref(),
        )
        .await?;
        let mut decisions = if decisions_on {
            wenlan_core::chat_check::decision_context(&db, &req.prompt, &scope).await?
        } else {
            Vec::new()
        };
        let mut sources: Vec<&mut DecisionSource> =
            decisions.iter_mut().map(|d| &mut d.source).collect();
        hide_unservable_pages(&db, &view, &mut sources).await?;
        Ok::<_, ServerError>((scope, decisions))
    };
    let (scope, decisions) = match tokio::time::timeout_at(deadline, first).await {
        Ok(result) => result?,
        Err(_) => {
            return Ok(Json(ChatContextResponse {
                skipped: Some(ChatCheckSkipped::Timeout),
                ..Default::default()
            }))
        }
    };
    let mut timed_out = false;
    let facts = if facts_allowed {
        let shown: std::collections::HashSet<String> = decisions
            .iter()
            .map(|d| d.source.memory_id.clone())
            .collect();
        let work = async {
            let mut facts = wenlan_core::chat_check::fact_context(
                &db,
                &req.prompt,
                &scope,
                &shown,
                fact_floor,
                facts_per_prompt,
            )
            .await?;
            let mut sources: Vec<&mut DecisionSource> =
                facts.iter_mut().map(|f| &mut f.source).collect();
            hide_unservable_pages(&db, &view, &mut sources).await?;
            Ok::<_, ServerError>(facts)
        };
        match tokio::time::timeout_at(deadline, work).await {
            Ok(result) => result?,
            Err(_) => {
                tracing::debug!("[check] facts for the prompt passed the budget; left out");
                timed_out = true;
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    // What was handed out, for the loop guard (UX-MEM-5).
    let ids = decisions
        .iter()
        .map(|d| d.source.memory_id.clone())
        .chain(facts.iter().map(|f| f.source.memory_id.clone()))
        .collect::<Vec<_>>();
    crate::memory_routes::record_served_points(&db, &headers, req.session.as_deref(), &ids).await;
    let skipped = if timed_out {
        Some(ChatCheckSkipped::Timeout)
    } else if !decisions_on {
        Some(ChatCheckSkipped::Off)
    } else {
        None
    };
    Ok(Json(ChatContextResponse {
        context: wenlan_core::chat_check::context_block(
            &decisions,
            &facts,
            req.session
                .as_deref()
                .and_then(|session| session.split_once(':'))
                .map(|(tool, _)| tool),
        ),
        decisions,
        facts,
        skipped,
    }))
}

#[cfg(test)]
#[path = "check_routes_test.rs"]
mod tests;
