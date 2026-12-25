// SPDX-License-Identifier: Apache-2.0
//! Reading the AI tools' own notes when no background AI does (UX-MEM-14): the
//! Claude Code or Codex conversation the person is in answers the questions a
//! background model would.
//!
//! It is the same pass as [`crate::ai_memory_import::follow`], with the same
//! gates. Its "model" hands each question to whichever conversation asks for
//! one and waits for the answer. A conversation that goes away leaves nothing
//! half done: the pass gives up, and what it had not decided is read again by
//! the next one.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{oneshot, Notify};
use wenlan_core::ai_memory_import as gates;
use wenlan_core::db::ai_memory_import::Following;
use wenlan_core::db::MemoryDB;
use wenlan_core::llm_provider::{LlmBackend, LlmError, LlmProvider, LlmRequest};
use wenlan_types::ai_memory_import::{
    AiMemoryAnswer, AiMemoryQuestion, AiMemorySession, AiMemorySessionRequest, AiMemorySessionState,
};

use crate::ai_memory_import::{
    ensure_compatible, follow, reading_now, scan_now, start_by_itself, Seen,
};
use crate::error::ServerError;
use crate::state::SharedState;

/// The model name of a pass a conversation answers.
pub(crate) const SESSION_MODEL: &str = "the person's AI tool";
/// How long a question waits for its answer: the conversation may be busy with
/// the person's own work.
const ANSWER_WITHIN: Duration = Duration::from_secs(10 * 60);
/// How long a call waits for the pass's next question before it says to call
/// again. Under the time an AI tool gives one tool call.
const NEXT_WITHIN: Duration = Duration::from_secs(20);

struct Open {
    question: AiMemoryQuestion,
    answer: oneshot::Sender<String>,
}

/// The one open question. A pass asks one at a time and only one pass runs.
static OPEN: Mutex<Option<Open>> = Mutex::new(None);
/// How often a pass was ended by [`end`]; counted while holding [`OPEN`].
static ENDED: AtomicU64 = AtomicU64::new(0);
/// A pass a conversation answers is running.
pub(crate) static RUNNING: AtomicBool = AtomicBool::new(false);
/// A question opened, or the pass ended.
static CHANGED: Notify = Notify::const_new();

fn open() -> MutexGuard<'static, Option<Open>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The person took reading back, for one tool or all: the open question is
/// withdrawn and the running pass asks nothing more. The next call starts
/// over with what may still be read.
pub(crate) fn end() {
    let mut open = open();
    ENDED.fetch_add(1, Ordering::SeqCst);
    *open = None;
}

pub(crate) struct SessionModel {
    answer_within: Duration,
    /// [`ENDED`] when its pass began.
    began: u64,
    /// Nobody answered in time, so nothing more is asked.
    gone: AtomicBool,
}

impl SessionModel {
    pub(crate) fn new(answer_within: Duration) -> Self {
        Self {
            answer_within,
            began: ENDED.load(Ordering::SeqCst),
            gone: AtomicBool::new(false),
        }
    }
}

#[async_trait::async_trait]
impl LlmProvider for SessionModel {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        if self.gone.load(Ordering::SeqCst) {
            return Err(LlmError::NotAvailable);
        }
        let (answer, answered) = oneshot::channel();
        let question = match request.system_prompt {
            Some(system) => format!("{system}\n\n{}", request.user_prompt),
            None => request.user_prompt,
        };
        {
            let mut open = open();
            if ENDED.load(Ordering::SeqCst) != self.began {
                self.gone.store(true, Ordering::SeqCst);
                return Err(LlmError::NotAvailable);
            }
            *open = Some(Open {
                question: AiMemoryQuestion {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    text: question,
                },
                answer,
            });
        }
        CHANGED.notify_waiters();
        match tokio::time::timeout(self.answer_within, answered).await {
            Ok(Ok(text)) => Ok(text),
            _ => {
                self.gone.store(true, Ordering::SeqCst);
                *open() = None;
                Err(LlmError::Timeout)
            }
        }
    }
    fn is_available(&self) -> bool {
        !self.gone.load(Ordering::SeqCst)
    }
    fn name(&self) -> &str {
        SESSION_MODEL
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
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

/// Only Claude Code and Codex on this computer read the notes, as the person
/// was told, and not when that tool is turned off or held to one Space: the
/// notes belong to the person, not to a Space.
async fn refuse_other_readers(
    state: &SharedState,
    headers: &axum::http::HeaderMap,
) -> Result<(), ServerError> {
    crate::space_header::refuse_space_limit(headers)?;
    let tool = crate::agent_presence::calling_tool(headers, None);
    if !tool.is_some_and(|name| {
        gates::MemoryTool::from_name(&crate::agent_presence::tool_family(&name)).is_some()
    }) {
        return Err(ServerError::ValidationError(
            wenlan_types::ai_memory_import::OTHER_READER.into(),
        ));
    }
    crate::agent_presence::refuse_changes_from_a_tool_turned_off(state, headers, None).await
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
    refuse_other_readers(&state, &headers).await?;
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
    refuse_other_readers(&state, &headers).await?;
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
        give(answer)?;
    }
    // The answer to the last question ends the pass; it starts no other.
    if !answered && !RUNNING.load(Ordering::SeqCst) {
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
        start_pass(db.clone(), Arc::new(writer), seen);
    }
    let next = next(NEXT_WITHIN).await;
    // Asked again: the wait is long enough for the person to turn it off.
    refuse_other_readers(&state, &headers).await?;
    let stopped = match may_read(&state, &db).await? {
        Ok(stopped) => stopped,
        Err(why) => return Ok(axum::Json(nothing(why))),
    };
    if next.state != AiMemorySessionState::Done {
        // One tool stopped during the wait withdraws the question.
        let is_open = open().as_ref().map(|open| open.question.clone()) == next.question;
        return Ok(axum::Json(if is_open {
            next
        } else {
            nothing(AiMemorySessionState::Waiting)
        }));
    }
    // The pass is over: say what it left unread rather than call it done.
    let seen = scan_now().await.map_err(ServerError::ValidationError)?;
    Ok(axum::Json(left(
        AiMemorySessionState::Unfinished,
        unread(&db, &seen, &stopped).await?,
    )))
}

pub(crate) fn give(answer: AiMemoryAnswer) -> Result<(), ServerError> {
    let mut open = open();
    match open.take() {
        Some(waiting) if waiting.question.id == answer.id => {
            let _ = waiting.answer.send(answer.text);
            Ok(())
        }
        other => {
            *open = other;
            Err(ServerError::Conflict(
                wenlan_types::ai_memory_import::QUESTION_CLOSED.into(),
            ))
        }
    }
}

fn start_pass(db: Arc<MemoryDB>, writer: Arc<dyn crate::things_intake::PointWriter>, seen: Seen) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    struct Ended;
    impl Drop for Ended {
        fn drop(&mut self) {
            *open() = None;
            RUNNING.store(false, Ordering::SeqCst);
            CHANGED.notify_waiters();
        }
    }
    let ended = Ended;
    let model = SessionModel::new(ANSWER_WITHIN);
    tokio::spawn(async move {
        let _ended = ended;
        if let Err(error) = follow(&db, Some(&model), writer.as_ref(), seen).await {
            tracing::warn!("[ai-memory] pass answered by a conversation: {error}");
        }
    });
}

/// The next question, once there is one, or that the pass is done.
pub(crate) async fn next(within: Duration) -> AiMemorySession {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        let changed = CHANGED.notified();
        tokio::pin!(changed);
        // Listening before looking, so nothing falls between the two.
        changed.as_mut().enable();
        let question = open().as_ref().map(|open| open.question.clone());
        if question.is_some() {
            return AiMemorySession {
                question,
                ..nothing(AiMemorySessionState::Question)
            };
        }
        if !RUNNING.load(Ordering::SeqCst) {
            return nothing(AiMemorySessionState::Done);
        }
        if tokio::time::timeout_at(deadline, changed).await.is_err() {
            return nothing(AiMemorySessionState::Waiting);
        }
    }
}
