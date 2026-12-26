// SPDX-License-Identifier: Apache-2.0
//! Reading the AI tools' own notes when no background AI does (UX-MEM-14): the
//! Claude Code or Codex conversation the person is in answers the questions a
//! background model would.
//!
//! It is the same pass as [`crate::ai_memory_import::follow`], with the same
//! gates, over a [`crate::conversation_model`].

use std::collections::HashSet;
use std::sync::atomic::Ordering;

use wenlan_core::ai_memory_import as gates;
use wenlan_core::db::ai_memory_import::Following;
use wenlan_core::db::MemoryDB;
use wenlan_types::ai_memory_import::{
    AiMemorySession, AiMemorySessionRequest, AiMemorySessionState, OTHER_READER,
};

use crate::ai_memory_import::{
    ensure_compatible, follow, reading_now, scan_now, start_by_itself, Seen,
};
use crate::conversation_model::{refuse_other_tools, Desk, Next, NEXT_WITHIN};
use crate::error::ServerError;
use crate::state::SharedState;

/// Where the questions about the notes wait.
pub(crate) static NOTES: Desk = Desk::new();

/// The person took reading back, for one tool or all.
pub(crate) fn end() {
    NOTES.end();
}

/// How many notes are new since Wenlan last read them, leaving out the tools
/// the person stopped and what looks like a secret, which nothing reads.
pub(crate) async fn unread(
    db: &MemoryDB,
    seen: &Seen,
    stopped: &[String],
) -> Result<usize, ServerError> {
    let known: HashSet<String> = db
        .ai_memory_ledger()
        .await?
        .into_iter()
        .map(|row| row.key)
        .collect();
    Ok(seen
        .found
        .iter()
        .filter(|note| !stopped.iter().any(|tool| tool == note.tool.as_str()))
        .filter(|note| !note.sensitive && !gates::looks_sensitive(&note.text))
        .filter(|note| !known.contains(&gates::memory_key(note)))
        .count())
}

/// The tools the person stopped, or why no conversation reads the notes now.
async fn may_read(
    state: &SharedState,
    db: &MemoryDB,
) -> Result<Result<Vec<String>, AiMemorySessionState>, ServerError> {
    if crate::things_intake::group_model_ready(state).await {
        return Ok(Err(AiMemorySessionState::Automatic));
    }
    Ok(match db.ai_memory_following().await? {
        Following::Off => Err(AiMemorySessionState::Off),
        Following::On(record) => {
            ensure_compatible(db, &record)
                .await
                .map_err(ServerError::ValidationError)?;
            Ok(record.stopped)
        }
        Following::Undecided => Ok(Vec::new()),
    })
}

fn nothing(state: AiMemorySessionState) -> AiMemorySession {
    AiMemorySession {
        state,
        unread: 0,
        question: None,
    }
}

/// GET /api/import/ai-memory/session
///
/// How many notes wait for a conversation to read them. A count only.
pub async fn handle_waiting(
    axum::extract::State(state): axum::extract::State<SharedState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<AiMemorySession>, ServerError> {
    refuse_other_tools(&state, &headers, OTHER_READER).await?;
    let db = crate::ai_memory_import::open_db(&state).await?;
    Ok(axum::Json(match may_read(&state, &db).await? {
        Err(why) => nothing(why),
        Ok(stopped) => {
            let seen = scan_now().await.map_err(ServerError::ValidationError)?;
            left(
                AiMemorySessionState::Waiting,
                unread(&db, &seen, &stopped).await?,
            )
        }
    }))
}

/// `state` with this many notes not read, or done when there are none.
fn left(state: AiMemorySessionState, unread: usize) -> AiMemorySession {
    AiMemorySession {
        unread,
        ..nothing(if unread == 0 {
            AiMemorySessionState::Done
        } else {
            state
        })
    }
}

/// POST /api/import/ai-memory/session/next
///
/// Takes the answer to the open question, when there is one, and gives the
/// next. The first call starts the pass. Whether a conversation may read is
/// asked on every call: the person may have turned it off since the last.
pub async fn handle_next(
    axum::extract::State(state): axum::extract::State<SharedState>,
    headers: axum::http::HeaderMap,
    axum::Json(request): axum::Json<AiMemorySessionRequest>,
) -> Result<axum::Json<AiMemorySession>, ServerError> {
    refuse_other_tools(&state, &headers, OTHER_READER).await?;
    let db = crate::ai_memory_import::open_db(&state).await?;
    let stopped = match may_read(&state, &db).await? {
        Ok(stopped) => stopped,
        Err(why) => {
            end();
            return Ok(axum::Json(nothing(why)));
        }
    };
    let answered = request.answer.is_some();
    if let Some(answer) = request.answer {
        NOTES.give(answer)?;
    }
    // The answer to the last question ends the pass; it starts no other.
    if !answered && !NOTES.running.load(Ordering::SeqCst) {
        let seen = scan_now().await.map_err(ServerError::ValidationError)?;
        if unread(&db, &seen, &stopped).await? == 0 {
            return Ok(axum::Json(nothing(AiMemorySessionState::Done)));
        }
        if reading_now() {
            // Another pass is at it: wait here, not in calls one after another.
            tokio::time::sleep(NEXT_WITHIN).await;
            return Ok(axum::Json(nothing(AiMemorySessionState::Waiting)));
        }
        // Undecided counts as on (UX-MEM-9); turned off a moment ago stays off.
        start_by_itself(&db, &seen)
            .await
            .map_err(ServerError::ValidationError)?;
        let writer = crate::things_intake::DaemonWriter(state.clone());
        let db = db.clone();
        NOTES.start(|model| async move {
            if let Err(error) = follow(&db, Some(&model), &writer, seen).await {
                tracing::warn!("[ai-memory] pass answered by a conversation: {error}");
            }
        });
    }
    let next = NOTES.next(NEXT_WITHIN).await;
    // Asked again: the wait is long enough for the person to turn it off.
    refuse_other_tools(&state, &headers, OTHER_READER).await?;
    let stopped = match may_read(&state, &db).await? {
        Ok(stopped) => stopped,
        Err(why) => return Ok(axum::Json(nothing(why))),
    };
    match next {
        // One tool stopped during the wait withdraws the question.
        Next::Question(question) if NOTES.question().as_ref() == Some(&question) => {
            return Ok(axum::Json(AiMemorySession {
                question: Some(question),
                ..nothing(AiMemorySessionState::Question)
            }))
        }
        Next::Question(_) | Next::NotReady => {
            return Ok(axum::Json(nothing(AiMemorySessionState::Waiting)))
        }
        Next::Over => {}
    }
    // The pass is over: say what it left unread rather than call it done.
    let seen = scan_now().await.map_err(ServerError::ValidationError)?;
    Ok(axum::Json(left(
        AiMemorySessionState::Unfinished,
        unread(&db, &seen, &stopped).await?,
    )))
}
