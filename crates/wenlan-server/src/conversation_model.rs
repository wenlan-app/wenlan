// SPDX-License-Identifier: Apache-2.0
//! A "model" that is the Claude Code or Codex conversation the person is in:
//! it hands each question to whichever conversation asks for one and waits for
//! the answer. Work a background model does runs over it unchanged
//! ([`crate::ai_memory_session`], [`crate::sentence_check`]). A conversation
//! that goes away leaves nothing half done: the pass gives up, and what it had
//! not decided is asked again by the next one.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{oneshot, Notify};
use wenlan_core::ai_memory_import as gates;
use wenlan_core::llm_provider::{LlmBackend, LlmError, LlmProvider, LlmRequest};
use wenlan_types::ai_memory_import::{AiMemoryAnswer, AiMemoryQuestion};

use crate::error::ServerError;

/// The model name of a pass a conversation answers.
pub(crate) const CONVERSATION_MODEL: &str = "the person's AI tool";
/// How long a question waits for its answer: the conversation may be busy with
/// the person's own work.
const ANSWER_WITHIN: Duration = Duration::from_secs(10 * 60);
/// How long a call waits for the pass's next question before it says to call
/// again. Under the time an AI tool gives one tool call.
pub(crate) const NEXT_WITHIN: Duration = Duration::from_secs(20);

struct Open {
    question: AiMemoryQuestion,
    answer: oneshot::Sender<String>,
}

/// One kind of work conversations answer for. A pass asks one question at a
/// time and only one pass of a kind runs.
pub(crate) struct Desk {
    open: Mutex<Option<Open>>,
    /// How often a pass was ended by [`Desk::end`]; counted while holding `open`.
    ended: AtomicU64,
    /// A pass a conversation answers is running.
    pub(crate) running: AtomicBool,
    /// A question opened, or the pass ended.
    changed: Notify,
}

/// What a call finds at a [`Desk`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Question(AiMemoryQuestion),
    /// The pass is still at work on the next question.
    NotReady,
    /// No pass is running.
    Over,
}

impl Desk {
    pub(crate) const fn new() -> Self {
        Self {
            open: Mutex::new(None),
            ended: AtomicU64::new(0),
            running: AtomicBool::new(false),
            changed: Notify::const_new(),
        }
    }

    fn open(&self) -> MutexGuard<'_, Option<Open>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn question(&self) -> Option<AiMemoryQuestion> {
        self.open().as_ref().map(|open| open.question.clone())
    }

    /// The person took it back: the open question is withdrawn and the running
    /// pass asks nothing more. The next call starts over with what may still
    /// be asked.
    pub(crate) fn end(&self) {
        let mut open = self.open();
        self.ended.fetch_add(1, Ordering::SeqCst);
        *open = None;
    }

    pub(crate) fn give(&self, answer: AiMemoryAnswer) -> Result<(), ServerError> {
        let mut open = self.open();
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

    /// Runs `pass` over the conversations that call, unless one is running.
    pub(crate) fn start<F>(&'static self, pass: impl FnOnce(ConversationModel) -> F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        struct Ended(&'static Desk);
        impl Drop for Ended {
            fn drop(&mut self) {
                *self.0.open() = None;
                self.0.running.store(false, Ordering::SeqCst);
                self.0.changed.notify_waiters();
            }
        }
        let ended = Ended(self);
        let pass = pass(ConversationModel::new(self, ANSWER_WITHIN));
        tokio::spawn(async move {
            let _ended = ended;
            pass.await;
        });
    }

    /// The next question, once there is one, or that the pass is over.
    pub(crate) async fn next(&self, within: Duration) -> Next {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            // Listening before looking, so nothing falls between the two.
            changed.as_mut().enable();
            if let Some(question) = self.question() {
                return Next::Question(question);
            }
            if !self.running.load(Ordering::SeqCst) {
                return Next::Over;
            }
            if tokio::time::timeout_at(deadline, changed).await.is_err() {
                return Next::NotReady;
            }
        }
    }
}

pub(crate) struct ConversationModel {
    desk: &'static Desk,
    answer_within: Duration,
    /// [`Desk::ended`] when its pass began.
    began: u64,
    /// Nobody answered in time, so nothing more is asked.
    gone: AtomicBool,
}

impl ConversationModel {
    pub(crate) fn new(desk: &'static Desk, answer_within: Duration) -> Self {
        Self {
            desk,
            answer_within,
            began: desk.ended.load(Ordering::SeqCst),
            gone: AtomicBool::new(false),
        }
    }
}

#[async_trait::async_trait]
impl LlmProvider for ConversationModel {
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
            let mut open = self.desk.open();
            if self.desk.ended.load(Ordering::SeqCst) != self.began {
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
        self.desk.changed.notify_waiters();
        match tokio::time::timeout(self.answer_within, answered).await {
            Ok(Ok(text)) => Ok(text),
            _ => {
                self.gone.store(true, Ordering::SeqCst);
                *self.desk.open() = None;
                Err(LlmError::Timeout)
            }
        }
    }
    fn is_available(&self) -> bool {
        !self.gone.load(Ordering::SeqCst)
    }
    fn name(&self) -> &str {
        CONVERSATION_MODEL
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
    fn corrects_sentences(&self) -> bool {
        true
    }
}

/// Only Claude Code and Codex on this computer answer, as the person was told,
/// and not when that tool is turned off or held to one Space: the work spans
/// the whole library. `why` is said to any other.
pub(crate) async fn refuse_other_tools(
    state: &crate::state::SharedState,
    headers: &axum::http::HeaderMap,
    why: &str,
) -> Result<(), ServerError> {
    crate::space_header::refuse_space_limit(headers)?;
    let tool = crate::agent_presence::calling_tool(headers, None);
    if !tool.is_some_and(|name| {
        gates::MemoryTool::from_name(&crate::agent_presence::tool_family(&name)).is_some()
    }) {
        return Err(ServerError::ValidationError(why.into()));
    }
    crate::agent_presence::refuse_changes_from_a_tool_turned_off(state, headers, None).await
}
