// SPDX-License-Identifier: Apache-2.0
//! The words of conversations, for search (UX-FIND-1, UX-FIND-2).
//!
//! Search finds the sentence someone said, in the transcript the AI tool
//! keeps, and shows a little of what came before and after; "show all" reads
//! the whole conversation. These routes are for the app: a caller that names
//! itself as an AI tool (`x-agent-name`) is turned away, so a tool's own
//! words are not handed to another tool through Wenlan's MCP and CLI. Like
//! the daemon's other caller checks this relies on callers naming
//! themselves; it is not a lock against a local program that does not.

use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;

use wenlan_core::db::conversations::SearchableConversation;
use wenlan_core::db::sessions::SaidAnchor;
use wenlan_core::said_lines::{quoted_line, said_lines};
use wenlan_core::transcript_lines::{
    conversation_lines, excerpt, head, line_matches, search_terms, tail,
};
use wenlan_types::conversations::{
    ConversationHit, ConversationLine, ConversationLinesResponse, ConversationSearchResponse,
    MemorySaidResponse, SaidLine,
};

use crate::error::ServerError;
use crate::memory_routes::extract_agent_name;
use crate::route_registry::{get, TrackedRouter};
use crate::space_header::SpaceHeader;
use crate::state::SharedState;

/// Conversations search looks through, newest first.
const SEARCHED_CONVERSATIONS: usize = 300;
/// Sentences one conversation contributes, so one long chat does not fill
/// the list.
const HITS_PER_CONVERSATION: usize = 3;
const DEFAULT_HITS: usize = 12;
const MAX_HITS: usize = 50;
/// Search stops looking once it has spent this long reading transcripts.
const SEARCH_BUDGET: Duration = Duration::from_secs(2);
const HIT_CHARS: usize = 240;
/// Text kept from each line a memory came from.
const SAID_CHARS: usize = 400;
const CONTEXT_CHARS: usize = 160;
/// Lines "show all" returns, the newest kept.
const MAX_LINES: usize = 5_000;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route(
            "/api/conversations/search",
            get(handle_search_conversations),
        )
        .route("/api/sessions/{id}/lines", get(handle_conversation_lines))
        .route("/api/memories/{source_id}/said", get(handle_memory_said))
}

/// Whether this caller may read the person's words in a conversation: the
/// app, which sends no agent name. Every AI tool names itself (UX-FIND-1).
pub(crate) fn may_read_conversation_words(headers: &HeaderMap) -> bool {
    extract_agent_name(headers, None) == "unknown"
}

fn require_person(headers: &HeaderMap) -> Result<(), ServerError> {
    if !may_read_conversation_words(headers) {
        return Err(ServerError::ValidationError(
            "conversation_words_are_for_the_person: only the app reads a conversation's words"
                .into(),
        ));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct ConversationSearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    limit: Option<usize>,
}

/// GET /api/conversations/search?q=&limit=
///
/// Sentences with every search word, newest conversation first, each with the
/// line before and after it.
pub async fn handle_search_conversations(
    State(state): State<SharedState>,
    SpaceHeader(header_space): SpaceHeader,
    headers: HeaderMap,
    Query(query): Query<ConversationSearchQuery>,
) -> Result<Json<ConversationSearchResponse>, ServerError> {
    require_person(&headers)?;
    let terms = search_terms(&query.q);
    if terms.is_empty() {
        return Ok(Json(ConversationSearchResponse::default()));
    }
    let limit = query.limit.unwrap_or(DEFAULT_HITS).clamp(1, MAX_HITS);
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let conversations = db
        .searchable_conversations(&scope, SEARCHED_CONVERSATIONS)
        .await?;
    let hits = tokio::task::spawn_blocking(move || search(conversations, &terms, limit))
        .await
        .map_err(|e| ServerError::Internal(format!("conversation search: {e}")))?;
    Ok(Json(ConversationSearchResponse { hits }))
}

fn search(
    conversations: Vec<SearchableConversation>,
    terms: &[String],
    limit: usize,
) -> Vec<ConversationHit> {
    let started = Instant::now();
    let mut hits = Vec::new();
    for conversation in conversations {
        if hits.len() >= limit || started.elapsed() > SEARCH_BUDGET {
            break;
        }
        let session = &conversation.session;
        let Some(path) = session.transcript_path.as_deref() else {
            continue;
        };
        let Some(lines) = conversation_lines(&session.tool, std::path::Path::new(path)) else {
            continue;
        };
        let found: Vec<usize> = (0..lines.len())
            .rev()
            .filter(|&i| line_matches(&lines[i].text, terms))
            .take(HITS_PER_CONVERSATION)
            .collect();
        if found.is_empty() {
            continue;
        }
        let title = conversation_title(session);
        for index in found {
            if hits.len() >= limit {
                break;
            }
            let mut line = lines[index].clone();
            line.text = excerpt(&line.text, terms, HIT_CHARS);
            let (before, after) = around(&lines, index);
            hits.push(ConversationHit {
                session_id: session.id.clone(),
                tool: session.tool.clone(),
                title: title.clone(),
                thing_id: conversation.thing.as_ref().map(|t| t.id.clone()),
                thing_title: conversation.thing.as_ref().and_then(|t| t.title.clone()),
                index,
                line,
                before,
                after,
            });
        }
    }
    hits
}

/// A little of the lines before and after `index`.
fn around(
    lines: &[ConversationLine],
    index: usize,
) -> (Option<ConversationLine>, Option<ConversationLine>) {
    let before = index.checked_sub(1).map(|i| {
        let mut l = lines[i].clone();
        l.text = tail(&l.text, CONTEXT_CHARS);
        l
    });
    let after = lines.get(index + 1).map(|l| {
        let mut l = l.clone();
        l.text = head(&l.text, CONTEXT_CHARS);
        l
    });
    (before, after)
}

/// The stored title, else the one Claude Code wrote into its transcript, else
/// the first thing the person said in it.
fn conversation_title(session: &wenlan_types::AgentSession) -> Option<String> {
    if let Some(title) = session
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        return Some(title.to_string());
    }
    if session.tool != "claude-code" {
        return None;
    }
    let path = std::path::Path::new(session.transcript_path.as_deref()?);
    // Only the person reads these lines, so their first words may name it.
    wenlan_core::db::sessions::last_ai_title(path)
        .or_else(|| wenlan_core::transcript_lines::first_said(&session.tool, path))
}

/// GET /api/sessions/{id}/lines
///
/// The whole conversation, oldest line first. 404 when the conversation is
/// unknown, out of the caller's Space, or its transcript is gone or in a
/// format Wenlan does not read.
pub async fn handle_conversation_lines(
    State(state): State<SharedState>,
    SpaceHeader(header_space): SpaceHeader,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ConversationLinesResponse>, ServerError> {
    require_person(&headers)?;
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let not_found = || ServerError::NotFound("conversation not found".to_string());
    let conversation = db
        .searchable_conversation(&id, &scope)
        .await?
        .ok_or_else(not_found)?;
    let SearchableConversation { session, thing } = conversation;
    let session_id = session.id.clone();
    let tool = session.tool.clone();
    let (title, lines) = tokio::task::spawn_blocking(move || {
        let path = std::path::PathBuf::from(session.transcript_path.clone().unwrap_or_default());
        let lines = conversation_lines(&session.tool, &path);
        (conversation_title(&session), lines.map(|l| (*l).clone()))
    })
    .await
    .map_err(|e| ServerError::Internal(format!("conversation lines: {e}")))?;
    let mut lines = lines.ok_or_else(not_found)?;
    let first_index = lines.len().saturating_sub(MAX_LINES);
    lines.drain(..first_index);
    Ok(Json(ConversationLinesResponse {
        session_id,
        tool,
        title,
        thing_id: thing.as_ref().map(|t| t.id.clone()),
        thing_title: thing.and_then(|t| t.title),
        first_index,
        lines,
    }))
}

/// GET /api/memories/{source_id}/said
///
/// The lines of the conversation a memory was saved in that say the same
/// thing, each with the line before and after it (UX-WHO-6). Indexes match
/// `/api/sessions/{id}/lines`, so "show all" opens at the same line.
///
/// When the conversation can't be read (a chat in ChatGPT or Claude on the
/// web, or a transcript that is gone) or no line in it says the same thing,
/// the lines the AI tool sent with the memory are returned instead, marked
/// `kept`. 404 when the memory is unknown or out of the caller's Space, or
/// there is neither a readable conversation nor kept lines.
pub async fn handle_memory_said(
    State(state): State<SharedState>,
    SpaceHeader(header_space): SpaceHeader,
    headers: HeaderMap,
    Path(source_id): Path<String>,
) -> Result<Json<MemorySaidResponse>, ServerError> {
    require_person(&headers)?;
    let db = {
        let state = state.read().await;
        state.db.clone().ok_or(ServerError::DbNotInitialized)?
    };
    let scope = crate::read_scope::effective_read_scope(&db, None, header_space.as_deref()).await?;
    let not_found = || ServerError::NotFound("conversation not found".to_string());
    let anchor = db
        .memory_said_anchor(&source_id, &scope)
        .await?
        .ok_or_else(not_found)?;
    let conversation = match anchor.session_id.as_deref() {
        Some(id) => db.searchable_conversation(id, &scope).await?,
        None => None,
    };
    let (thing_id, thing_title) = conversation
        .as_ref()
        .and_then(|c| c.thing.as_ref())
        .map(|t| (Some(t.id.clone()), t.title.clone()))
        .unwrap_or((None, None));
    let (tool, title, read) = match conversation {
        Some(SearchableConversation { session, .. }) => {
            let tool = session.tool.clone();
            let session_id = session.id.clone();
            let anchor = anchor.clone();
            let (title, lines) = tokio::task::spawn_blocking(move || {
                let path =
                    std::path::PathBuf::from(session.transcript_path.clone().unwrap_or_default());
                let lines = conversation_lines(&session.tool, &path)
                    .map(|lines| transcript_said(&anchor, &lines));
                (conversation_title(&session), lines)
            })
            .await
            .map_err(|e| ServerError::Internal(format!("memory said: {e}")))?;
            (tool, title, lines.map(|lines| (session_id, lines)))
        }
        None => (
            anchor
                .source_agent
                .clone()
                .unwrap_or_else(|| "unknown".to_string()),
            None,
            None,
        ),
    };
    let seen_again = db.seen_again_count(&source_id, &scope).await?;
    let response =
        |session_id: Option<String>, kept: bool, lines: Vec<SaidLine>| MemorySaidResponse {
            session_id,
            tool: tool.clone(),
            kept,
            title: title.clone(),
            thing_id: thing_id.clone(),
            thing_title: thing_title.clone(),
            lines,
            seen_again,
        };
    match read {
        // The conversation itself says it: its own lines win over a copy.
        Some((session_id, lines)) if !lines.is_empty() || anchor.kept.is_empty() => {
            Ok(Json(response(Some(session_id), false, lines)))
        }
        _ if !anchor.kept.is_empty() => Ok(Json(response(
            anchor.session_id.clone(),
            true,
            kept_said_lines(&anchor.kept),
        ))),
        _ => Err(not_found()),
    }
}

/// The transcript lines `anchor` came from: the line a night's point named,
/// or else the lines that share its words.
fn transcript_said(anchor: &SaidAnchor, lines: &[ConversationLine]) -> Vec<SaidLine> {
    // A night's point names the line it came from; the words it shares with
    // the conversation are only a fallback (UX-WHO-6).
    anchor
        .line
        .as_deref()
        .and_then(|quoted| quoted_line(quoted, lines))
        .map(|index| vec![index])
        .unwrap_or_else(|| said_lines(&anchor.text, anchor.saved_at, lines))
        .into_iter()
        .map(|index| {
            let mut line = lines[index].clone();
            line.text = head(&line.text, SAID_CHARS);
            let (before, after) = around(lines, index);
            SaidLine {
                index,
                line,
                before,
                after,
            }
        })
        .collect()
}

/// The lines an AI tool kept with a memory, nearest the save last, shown
/// the same way as transcript lines but with no conversation around them.
/// At most [`wenlan_core::said_lines::MAX_SAID_LINES`] are shown.
fn kept_said_lines(kept: &[ConversationLine]) -> Vec<SaidLine> {
    let skip = kept
        .len()
        .saturating_sub(wenlan_core::said_lines::MAX_SAID_LINES);
    kept.iter()
        .enumerate()
        .skip(skip)
        .map(|(index, line)| {
            let mut line = line.clone();
            line.text = head(&line.text, SAID_CHARS);
            SaidLine {
                index,
                line,
                before: None,
                after: None,
            }
        })
        .collect()
}
