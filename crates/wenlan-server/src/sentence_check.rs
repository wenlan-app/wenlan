// SPDX-License-Identifier: Apache-2.0
//! Keeping the pages true with automatic Steep off (UX-HAND-9): the Claude
//! Code or Codex conversation the person is in says which sentences something
//! they settled since contradicts.
//!
//! It is the check the automatic refresh makes
//! ([`wenlan_core::contradiction_fix`]), with the same rules, over a
//! [`crate::conversation_model`]. Wenlan writes the change, so an answer
//! touches nothing but the sentences the question showed.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use wenlan_core::contradiction_fix::{check_next_telling, waiting};
use wenlan_core::db::MemoryDB;
use wenlan_core::llm_provider::LlmProvider;
use wenlan_types::ai_memory_import::{AiMemorySessionRequest, AiMemorySessionState};
use wenlan_types::responses::StillSaid;
use wenlan_types::steep::{CheckedPage, SentenceCheck, SENTENCE_CHECK_OTHER_READER};

use crate::conversation_model::{refuse_other_tools, Desk, Next, NEXT_WITHIN};
use crate::error::ServerError;
use crate::state::SharedState;

/// Where the questions about sentences wait.
static SENTENCES: Desk = Desk::new();

/// What the running pass, or the last one, changed.
struct Checked {
    pages: Vec<CheckedPage>,
    /// A conversation has heard of all of them.
    told: bool,
    /// The decisions the pass found to replace another (its id, the other's,
    /// their Space), until a conversation hears what may still say the other.
    replaced: Vec<(String, String, String)>,
}

static CHECKED: Mutex<Checked> = Mutex::new(Checked {
    pages: Vec::new(),
    told: true,
    replaced: Vec::new(),
});

impl Checked {
    fn add(&mut self, page: CheckedPage) {
        self.told = false;
        // One way back for a page changed twice. Not when someone else wrote
        // it in between: that would take their change back too.
        let before = self
            .pages
            .iter_mut()
            .rev()
            .find(|p| p.page_id == page.page_id);
        match before {
            Some(known) if known.version == page.before => {
                known.changed += page.changed;
                known.suggested += page.suggested;
                known.version = page.version;
            }
            _ => self.pages.push(page),
        }
    }

    fn tell(&mut self) -> Vec<CheckedPage> {
        self.told = true;
        self.pages.clone()
    }

    fn untold_count(&self) -> usize {
        let pages = if self.told { 0 } else { self.pages.len() };
        pages + self.replaced.len()
    }

    /// What no conversation heard of yet.
    fn untold(&mut self) -> Vec<CheckedPage> {
        if self.told {
            Vec::new()
        } else {
            self.tell()
        }
    }
}

fn checked() -> MutexGuard<'static, Checked> {
    CHECKED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why no conversation checks now: it is off, or Wenlan does it by itself with
/// the model chosen for pages. Beside a background that does not correct sentences
/// it is off until the person turns that on (UX-HAND-10).
fn not_now() -> Option<AiMemorySessionState> {
    let config = wenlan_core::config::load_config();
    if config.page_model_leaves_sentences() {
        (!config.pages_in_chat_beside_model()).then_some(AiMemorySessionState::Off)
    } else if config.background_ai_enabled() {
        Some(AiMemorySessionState::Automatic)
    } else if !config.pages_in_chat() {
        Some(AiMemorySessionState::Off)
    } else {
        None
    }
}

fn nothing(state: AiMemorySessionState) -> SentenceCheck {
    SentenceCheck {
        state,
        decisions: 0,
        pages: 0,
        question: None,
        checked: Vec::new(),
        still_said: Vec::new(),
    }
}

/// `state` with what is still to check, or done when nothing is.
async fn left(db: &MemoryDB, state: AiMemorySessionState) -> Result<SentenceCheck, ServerError> {
    let waiting = waiting(db).await?;
    Ok(SentenceCheck {
        decisions: waiting.decisions,
        pages: waiting.pages,
        ..nothing(if waiting.decisions + waiting.pages == 0 {
            AiMemorySessionState::Done
        } else {
            state
        })
    })
}

/// What may still give an answer the pass found to be replaced, told once. Read
/// as it is told: it may have been corrected since. Best effort: the decision
/// is linked already.
async fn still_said(db: &MemoryDB) -> Vec<StillSaid> {
    let replaced = std::mem::take(&mut checked().replaced);
    let mut found = Vec::new();
    for (saved, old, space) in replaced {
        match db.still_said(&saved, &old, &space).await {
            Ok(said) if said.memories.is_empty() && said.brief_lines.is_empty() => {}
            Ok(said) => found.push(said),
            Err(error) => tracing::warn!("[sentence-check] what still says it: {error}"),
        }
    }
    found
}

async fn open_db(state: &SharedState) -> Result<(Arc<MemoryDB>, Option<PathBuf>), ServerError> {
    let state = state.read().await;
    Ok((
        state.db.clone().ok_or(ServerError::DbNotInitialized)?,
        state
            .lint_config
            .page_root()
            .map(std::path::Path::to_path_buf),
    ))
}

/// GET /api/steep/sentences
///
/// How much waits for a conversation to check. Counts only. The state says
/// whether one is at it already, so no other is asked. The person may ask too;
/// an AI tool only when it may check.
pub async fn handle_waiting(
    axum::extract::State(state): axum::extract::State<SharedState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<SentenceCheck>, ServerError> {
    if crate::agent_presence::calling_tool(&headers, None).is_some() {
        refuse_other_tools(&state, &headers, SENTENCE_CHECK_OTHER_READER).await?;
    }
    if let Some(why) = not_now() {
        return Ok(axum::Json(nothing(why)));
    }
    let (db, _) = open_db(&state).await?;
    if SENTENCES.running.load(Ordering::SeqCst) {
        return Ok(axum::Json(left(&db, AiMemorySessionState::Question).await?));
    }
    let mut now = left(&db, AiMemorySessionState::Waiting).await?;
    // A page changed after its conversation left waits for one that says so.
    let untold = checked().untold_count();
    if untold > 0 {
        now.pages += untold;
        now.state = AiMemorySessionState::Waiting;
    }
    Ok(axum::Json(now))
}

/// POST /api/steep/sentences/next
///
/// Takes the answer to the open question, when there is one, and gives the
/// next. The first call starts the pass. Whether a conversation may check is
/// asked on every call: the person may have turned it off since the last.
pub async fn handle_next(
    axum::extract::State(state): axum::extract::State<SharedState>,
    headers: axum::http::HeaderMap,
    axum::Json(request): axum::Json<AiMemorySessionRequest>,
) -> Result<axum::Json<SentenceCheck>, ServerError> {
    refuse_other_tools(&state, &headers, SENTENCE_CHECK_OTHER_READER).await?;
    if let Some(why) = not_now() {
        SENTENCES.end();
        return Ok(axum::Json(SentenceCheck {
            checked: checked().untold(),
            ..nothing(why)
        }));
    }
    let (db, page_root) = open_db(&state).await?;
    let answered = request.answer.is_some();
    if let Some(answer) = request.answer {
        SENTENCES.give(answer)?;
    }
    // The answer to the last question ends the pass; it starts no other.
    if !answered && !SENTENCES.running.load(Ordering::SeqCst) {
        // A pass that ended after its conversation's last call: what it
        // changed is told before anything new is asked.
        let now = left(&db, AiMemorySessionState::Unfinished).await?;
        let untold = checked().untold();
        let still_said = still_said(&db).await;
        let news = !untold.is_empty() || !still_said.is_empty();
        if now.state == AiMemorySessionState::Done || news {
            return Ok(axum::Json(SentenceCheck {
                checked: untold,
                still_said,
                ..now
            }));
        }
        checked().pages.clear();
        let db = db.clone();
        SENTENCES.start(|model| async move { check_all(&db, &model, page_root).await });
    }
    let next = SENTENCES.next(NEXT_WITHIN).await;
    // Asked again: the wait is long enough for the person to turn it off.
    refuse_other_tools(&state, &headers, SENTENCE_CHECK_OTHER_READER).await?;
    let mut reply = match next {
        _ if not_now().is_some() => {
            SENTENCES.end();
            nothing(not_now().unwrap_or(AiMemorySessionState::Off))
        }
        Next::Question(question) => SentenceCheck {
            question: Some(question),
            ..nothing(AiMemorySessionState::Question)
        },
        Next::NotReady => nothing(AiMemorySessionState::Waiting),
        // Say what it left rather than call it done.
        Next::Over => left(&db, AiMemorySessionState::Unfinished).await?,
    };
    reply.checked = checked().tell();
    // Once it is off nothing more is asked of the conversation.
    if reply.state != AiMemorySessionState::Off {
        reply.still_said = still_said(&db).await;
    }
    Ok(axum::Json(reply))
}

/// Everything that waits, one after the other, until the conversation is gone.
async fn check_all(db: &MemoryDB, model: &dyn LlmProvider, page_root: Option<PathBuf>) {
    while model.is_available() {
        let tell = |page| checked().add(page);
        match check_next_telling(db, model, page_root.as_deref(), tell).await {
            Ok(Some(report)) => checked().replaced.extend(report.replaced),
            Ok(None) => return,
            Err(error) => {
                tracing::warn!("[sentence-check] a conversation's pass stopped: {error}");
                return;
            }
        }
    }
}

#[cfg(test)]
#[path = "sentence_check_test.rs"]
mod sentence_check_test;
