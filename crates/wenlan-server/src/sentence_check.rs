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

use wenlan_core::contradiction_fix::{
    check_next_in_chat, put_first, settle_first_page, telling, waiting_for, waiting_for_reader,
    PAGES_IN_CHAT,
};
use wenlan_core::db::MemoryDB;
use wenlan_core::llm_provider::LlmProvider;
use wenlan_types::ai_memory_import::{AiMemoryQuestion, AiMemorySessionState};
use wenlan_types::responses::StillSaid;
use wenlan_types::steep::{
    CheckedPage, SentenceCheck, SentenceCheckRequest, SENTENCE_CHECK_OTHER_READER,
};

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

/// The pages one conversation checks for decisions it just saved (UX-HAND-17).
#[derive(Default)]
struct OwnPass {
    /// The conversation, when it said which one it is.
    session: Option<String>,
    decisions: Vec<String>,
    /// Pages it did not get to yet.
    pages: Vec<String>,
}

/// `None` while the pass is over everything that waits.
static OWN: Mutex<Option<OwnPass>> = Mutex::new(None);

/// Held from seeing that no pass runs until one is started, so two calls do
/// not both start theirs.
static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn own() -> MutexGuard<'static, Option<OwnPass>> {
    OWN.lock().unwrap_or_else(PoisonError::into_inner)
}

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
                known.left = page.left;
                known.version = page.version;
                known.own.extend(page.own);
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

// A page can be marked between a check and the conversation hearing of it.
async fn checked_for_tool(
    db: &MemoryDB,
    pages: Vec<CheckedPage>,
) -> Result<Vec<CheckedPage>, ServerError> {
    Ok(wenlan_core::truth_adapter::filter_page_refs(
        db,
        &wenlan_core::truth_contract::TruthGrant::Automatic.for_tool(),
        pages,
        |page| &page.page_id,
    )
    .await?)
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
        waits: Vec::new(),
        still_said: Vec::new(),
    }
}

/// `state` with what is still to check, or done when nothing is.
async fn left(
    db: &MemoryDB,
    state: AiMemorySessionState,
    grant: &wenlan_core::truth_contract::TruthGrant,
) -> Result<SentenceCheck, ServerError> {
    let waiting = waiting_for_reader(db, grant).await?;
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
    view: crate::truth_guard::TruthView,
) -> Result<axum::Json<SentenceCheck>, ServerError> {
    if crate::agent_presence::calling_tool(&headers, None).is_some() {
        refuse_other_tools(&state, &headers, SENTENCE_CHECK_OTHER_READER).await?;
    }
    if let Some(why) = not_now() {
        return Ok(axum::Json(nothing(why)));
    }
    let (db, _) = open_db(&state).await?;
    if SENTENCES.running.load(Ordering::SeqCst) {
        return Ok(axum::Json(
            left(&db, AiMemorySessionState::Question, &view.grant).await?,
        ));
    }
    let mut now = left(&db, AiMemorySessionState::Waiting, &view.grant).await?;
    // A page changed after its conversation left waits for one that says so.
    let (untold, ids) = {
        let checked = checked();
        let ids = if checked.told || !view.grant.is_tool() {
            Vec::new()
        } else {
            checked
                .pages
                .iter()
                .map(|page| page.page_id.clone())
                .collect()
        };
        (checked.untold_count(), ids)
    };
    let stopped = db.stopped_pages(&view.grant, &ids).await?;
    let untold = untold - ids.iter().filter(|id| stopped.contains(*id)).count();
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
    axum::Json(request): axum::Json<SentenceCheckRequest>,
) -> Result<axum::Json<SentenceCheck>, ServerError> {
    refuse_other_tools(&state, &headers, SENTENCE_CHECK_OTHER_READER).await?;
    if let Some(decision) = request.decision {
        return own_pages(&state, &headers, decision).await;
    }
    if let Some(why) = not_now() {
        SENTENCES.end();
        let untold = checked().untold();
        let checked = if untold.is_empty() {
            untold
        } else {
            let (db, _) = open_db(&state).await?;
            checked_for_tool(&db, untold).await?
        };
        return Ok(axum::Json(SentenceCheck {
            checked,
            ..nothing(why)
        }));
    }
    let (db, page_root) = open_db(&state).await?;
    let grant = wenlan_core::truth_contract::TruthGrant::Automatic.for_tool();
    let answered = request.answer.is_some();
    if let Some(answer) = request.answer {
        SENTENCES.give(answer)?;
    }
    // The answer to the last question ends the pass; it starts no other.
    let starting = STARTING.lock().await;
    if !answered && !SENTENCES.running.load(Ordering::SeqCst) {
        // A pass that ended after its conversation's last call: what it
        // changed is told before anything new is asked.
        let now = left(&db, AiMemorySessionState::Unfinished, &grant).await?;
        let untold = checked().untold();
        let untold = checked_for_tool(&db, untold).await?;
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
        *own() = None;
        let db = db.clone();
        SENTENCES.start(|model| async move { check_all(&db, &model, page_root).await });
    }
    drop(starting);
    let next = SENTENCES.next(NEXT_WITHIN).await;
    // Asked again: the wait is long enough for the person to turn it off.
    refuse_other_tools(&state, &headers, SENTENCE_CHECK_OTHER_READER).await?;
    // Another conversation is not told which pages this one's decisions left.
    let session = session_of(&headers);
    let mine = own()
        .as_ref()
        .is_some_and(|pass| match (&pass.session, &session) {
            (Some(its), Some(this)) => its == this,
            // A call that doesn't say which conversation it is: one that
            // answers holds the question's token.
            (its, this) => answered || its == this,
        });
    let mut reply = match next {
        _ if not_now().is_some() => {
            SENTENCES.end();
            nothing(not_now().unwrap_or(AiMemorySessionState::Off))
        }
        Next::Question(question) if mine => still_asking(&db, Some(question)).await?,
        Next::Question(question) => SentenceCheck {
            question: Some(question),
            ..nothing(AiMemorySessionState::Question)
        },
        Next::NotReady if mine => still_asking(&db, None).await?,
        Next::NotReady => nothing(AiMemorySessionState::Waiting),
        // What this conversation was asked for: its own decisions.
        Next::Over if mine => own_over(&db).await?,
        // Say what it left rather than call it done.
        Next::Over => left(&db, AiMemorySessionState::Unfinished, &grant).await?,
    };
    let pages = checked().tell();
    reply.checked = checked_for_tool(&db, pages).await?;
    // Once it is off nothing more is asked of the conversation.
    if reply.state != AiMemorySessionState::Off {
        reply.still_said = still_said(&db).await;
    }
    Ok(axum::Json(reply))
}

/// Asked with a save that replaced a decision: its first pages for this
/// conversation, and the rest put ahead for the next one.
async fn own_pages(
    state: &SharedState,
    headers: &axum::http::HeaderMap,
    decision: String,
) -> Result<axum::Json<SentenceCheck>, ServerError> {
    if !wenlan_core::config::load_config().decision_fixes_pages_in_chat() {
        return Ok(axum::Json(nothing(AiMemorySessionState::Off)));
    }
    if let Some(why) = not_now() {
        return Ok(axum::Json(nothing(why)));
    }
    let (db, page_root) = open_db(state).await?;
    let mut pages = put_first(&db, &decision).await?;
    if pages.is_empty() {
        return Ok(axum::Json(nothing(AiMemorySessionState::Done)));
    }
    pages.truncate(PAGES_IN_CHAT);
    let session = session_of(headers);
    let starting = STARTING.lock().await;
    let running = SENTENCES.running.load(Ordering::SeqCst);
    let mine = {
        let mut own = own();
        match own.as_mut() {
            // A second change in the same conversation joins its check.
            Some(pass) if running && session.is_some() && pass.session == session => {
                pass.decisions.push(decision.clone());
                pages.retain(|id| !pass.pages.contains(id));
                pass.pages.append(&mut pages);
                true
            }
            _ if running => false,
            _ => {
                *own = Some(OwnPass {
                    session,
                    decisions: vec![decision.clone()],
                    pages,
                });
                true
            }
        }
    };
    if !mine {
        // Another conversation is at it, and its question is not this one's.
        return Ok(axum::Json(SentenceCheck {
            waits: waiting_for(&db, &decision).await?,
            ..nothing(AiMemorySessionState::Unfinished)
        }));
    }
    if !running {
        if checked().told {
            checked().pages.clear();
        }
        let db = db.clone();
        SENTENCES.start(|model| async move { check_own(&db, &model, page_root).await });
    }
    drop(starting);
    let next = SENTENCES.next(NEXT_WITHIN).await;
    // Asked again: the wait is long enough for the person to turn it off.
    refuse_other_tools(state, headers, SENTENCE_CHECK_OTHER_READER).await?;
    let mut reply = match next {
        _ if not_now().is_some() => {
            SENTENCES.end();
            nothing(not_now().unwrap_or(AiMemorySessionState::Off))
        }
        Next::Question(question) => still_asking(&db, Some(question)).await?,
        Next::NotReady => still_asking(&db, None).await?,
        Next::Over => own_over(&db).await?,
    };
    let pages = checked().tell();
    reply.checked = checked_for_tool(&db, pages).await?;
    Ok(axum::Json(reply))
}

/// The conversation that calls, when its tool says which one it is.
fn session_of(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get(wenlan_types::SESSION_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// The conversation may answer the person here, before the check is over, so it
/// is told which pages its own decisions have not reached.
async fn still_asking(
    db: &MemoryDB,
    question: Option<AiMemoryQuestion>,
) -> Result<SentenceCheck, ServerError> {
    let state = match question {
        Some(_) => AiMemorySessionState::Question,
        None => AiMemorySessionState::Waiting,
    };
    Ok(SentenceCheck {
        waits: own_over(db).await?.waits,
        question,
        ..nothing(state)
    })
}

/// The check of its own decisions is over: the pages that still wait.
async fn own_over(db: &MemoryDB) -> Result<SentenceCheck, ServerError> {
    let decisions = own()
        .as_ref()
        .map(|pass| pass.decisions.clone())
        .unwrap_or_default();
    let mut reply = nothing(AiMemorySessionState::Done);
    for decision in decisions {
        for page in waiting_for(db, &decision).await? {
            if !reply
                .waits
                .iter()
                .any(|known| known.page_id == page.page_id)
            {
                reply.waits.push(page);
            }
        }
    }
    Ok(reply)
}

/// The pages of the conversation's own decisions, until it is gone. What it
/// leaves stays ahead of everything else.
async fn check_own(db: &MemoryDB, model: &dyn LlmProvider, page_root: Option<PathBuf>) {
    loop {
        let next = match own().as_mut() {
            Some(pass) if !pass.pages.is_empty() => pass.pages.remove(0),
            _ => return,
        };
        let check = settle_first_page(db, &next, model, page_root.as_deref());
        // What a page keeps is told with the pages that still wait.
        let tell = |page: CheckedPage| {
            if page.changed + page.suggested > 0 {
                checked().add(CheckedPage { left: 0, ..page });
            }
        };
        if let Err(error) = telling(tell, check).await {
            tracing::warn!("[sentence-check] a conversation's pass stopped: {error}");
            return;
        }
    }
}

/// Everything that waits, one after the other, until the conversation is gone.
async fn check_all(db: &MemoryDB, model: &dyn LlmProvider, page_root: Option<PathBuf>) {
    while model.is_available() {
        let next = check_next_in_chat(db, model, page_root.as_deref());
        match telling(|page| checked().add(page), next).await {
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
