// SPDX-License-Identifier: Apache-2.0
//! Following what Claude Code and Codex remember on this computer, one way
//! (see `wenlan_core::ai_memory_import` for the gates). Reads the tools'
//! memory files, never writes them.
//!
//! Wenlan's memory is the record; the tool's file is a copy Wenlan reads.
//! A pass compares the files with the ledger of memories already decided:
//! - a new memory goes through the gates and may become a point;
//! - an edited memory is read as the old one gone and a new one: the copy
//!   changing its words is no new source, so it never replaces Wenlan's
//!   point; a new text that disagrees is a conflict, kept out and left for
//!   that tool to be told about;
//! - a memory gone from the tool, or edited into something the gates leave
//!   out, keeps its point, since a copy dropping a line is not a decision
//!   that it no longer holds; its ledger row says the copy no longer has it,
//!   so Undo still finds the point and the memory coming back is known;
//! - a point the person edited is theirs and is never changed or removed; a
//!   point the person removed never comes back;
//! - a tool whose memory folder is missing is left as it was.
//!
//! Following starts by itself once background AI is ready and a tool keeps
//! memories here, unless the person turned it off (UX-MEM-9); a pass runs
//! with the background reading of conversations, on the same model
//! (`things_intake::group_model`), at most once an hour.
//! The person is told once, after something came in.
//! Dropping what a tool no longer says needs no model; new and edited
//! memories wait for one.

use std::collections::{HashMap, HashSet};

use wenlan_core::ai_memory_import::{
    self as gates, ask, Candidate, CandidateKind, FoundMemory, ImportCounts, MatchItem, MemoryTool,
    Verdict,
};
use wenlan_core::db::ai_memory_import::{AiMemoryImport, Decided, LedgerRow};
use wenlan_core::db::MemoryDB;
use wenlan_core::llm_provider::LlmProvider;
use wenlan_core::read_scope::ReadScope;
use wenlan_types::requests::StoreMemoryRequest;
use wenlan_types::session_context::TranscriptRoots;
use wenlan_types::WriteSpaceTarget;

use crate::rulesync_routes::personal_rules::ai_tool::{peer_address, require_ai_tool, Peer};
use crate::things_intake::PointWriter;
use wenlan_types::personal_rules::AiToolAnswerSource;

/// Pages and points shown with each memory.
const CANDIDATE_PAGES: usize = 3;
const CANDIDATE_POINTS: usize = 2;
/// Title kept for a new point.
const TITLE_CHARS: usize = 80;
/// How the import marks what it wrote, next to the tool's name.
pub const SOURCE_SUFFIX: &str = "-memory";
/// A background pass runs at most this often.
pub const BACKGROUND_EVERY_SECS: i64 = 60 * 60;

/// The tools' memory files as they are now.
pub struct Seen {
    pub found: Vec<FoundMemory>,
    /// Tools whose memory folder is on this computer.
    pub present: Vec<MemoryTool>,
}

/// Whether a pass is running now: only one runs at a time.
static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Reads asked for in the background (start, Follow again) that have not
/// finished yet, including one waiting for the running pass.
static ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether the tools are being read now, or a read asked for waits for the
/// one running: the status says so, so a tool followed again shows that it
/// is being read rather than nothing (UX-MEM-9).
pub(crate) fn reading_now() -> bool {
    RUNNING.load(std::sync::atomic::Ordering::SeqCst)
        || ASKED.load(std::sync::atomic::Ordering::SeqCst) > 0
}

/// What a pass answers when another one is running. Two passes asked for at
/// once both wait for the running one, and one of them then loses the race
/// to start: that is not a failure, the winner reads the tools for both.
const ALREADY_RUNNING: &str = "the AI memory pass is already running";

/// How loudly a background pass's error is logged: a pass that lost the
/// race to start is quiet, anything else is a warning.
pub(crate) fn pass_error_level(error: &str) -> tracing::Level {
    if error == ALREADY_RUNNING {
        tracing::Level::DEBUG
    } else {
        tracing::Level::WARN
    }
}

/// Wait until no pass is running. A pass reads the tools as they were
/// when it began, so a tool followed again (or a pass asked for) while one
/// runs is read by a new pass right after it, not an hour later.
async fn after_the_running_pass() {
    while RUNNING.load(std::sync::atomic::Ordering::SeqCst) {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

/// The memory files on this computer, read off the async runtime.
pub async fn scan_now() -> Result<Seen, String> {
    let roots = TranscriptRoots::from_env(dirs::home_dir());
    tokio::task::spawn_blocking(move || Seen {
        found: gates::scan(&roots),
        present: gates::tools_present(&roots),
    })
    .await
    .map_err(|e| e.to_string())
}

/// How many memories each tool keeps here, before anything is read by a
/// model: what the person sees before saying yes.
pub fn count_by_tool(found: &[FoundMemory]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for memory in found {
        let tool = memory.tool.as_str();
        match counts.iter_mut().find(|(t, _)| t == tool) {
            Some((_, n)) => *n += 1,
            None => counts.push((tool.to_string(), 1)),
        }
    }
    counts
}

/// A memory to decide.
struct Fresh {
    key: String,
    memory: FoundMemory,
}

struct Kept {
    fresh: Fresh,
    /// About the person's own life: filed unsorted, never in a project's or
    /// a shared Space.
    personal: bool,
    space: Option<String>,
    candidates: Vec<Candidate>,
    /// How many of them are from where it is filed; the rest are unsorted.
    in_scope: usize,
}

/// The ledger shape this build writes: one row per fact, keyed by tool,
/// project folder and text.
const LEDGER_VERSION: u32 = 2;
use wenlan_types::ai_memory_import::{NEWER_LEDGER, OLD_LEDGER};

/// The person turns following on, also after they turned it off. Does
/// nothing when it is already on.
pub async fn start(db: &MemoryDB) -> Result<(), String> {
    match db.ai_memory_import().await.map_err(|e| e.to_string())? {
        None => {
            db.record_ai_memory_import(&AiMemoryImport {
                at: chrono::Utc::now().timestamp(),
                version: LEDGER_VERSION,
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        }
        Some(record) => ensure_compatible(db, &record).await?,
    }
    Ok(())
}

pub(crate) async fn ensure_compatible(
    db: &MemoryDB,
    record: &AiMemoryImport,
) -> Result<(), String> {
    if record.version > LEDGER_VERSION {
        return Err(NEWER_LEDGER.into());
    }
    if record.version < LEDGER_VERSION
        && db
            .ai_memory_ledger_nonempty()
            .await
            .map_err(|e| e.to_string())?
    {
        return Err(OLD_LEDGER.into());
    }
    Ok(())
}

/// One pass over `seen`, while following is on. With no `model`, only
/// removals are made; new and edited memories wait. Every decision is noted
/// as it is made, so a pass that fails partway leaves nothing half done and
/// the next one carries on.
///
/// New memories come in in batches, one tool and project after another
/// (UX-MEM-9): a batch is the memories one sorting call reads, taken all the
/// way to Wenlan before the next one starts, so a pass stopped partway keeps
/// every finished batch. After each batch what the pass did so far is
/// recorded, so the person sees it as it comes in; following turned off, or
/// a tool stopped, is noticed there too.
pub async fn follow(
    db: &MemoryDB,
    model: Option<&dyn LlmProvider>,
    writer: &dyn PointWriter,
    seen: Seen,
) -> Result<AiMemoryImport, String> {
    let facts = tokio::task::spawn_blocking(wenlan_core::db::derived_space::SpaceFacts::here)
        .await
        .map_err(|e| e.to_string())?;
    follow_with_facts(db, model, writer, seen, &facts).await
}

/// A memory the sorting call kept, waiting for its match call.
struct Sorted {
    fresh: Fresh,
    personal: bool,
    space: Option<String>,
}

/// Where a pass is, between batches.
enum Between {
    /// Go on, leaving out the tools stopped since the pass began.
    Go(Vec<MemoryTool>),
    /// Following was turned off: stop here.
    Off,
}

/// What changed since the pass began: following turned off, or tools the
/// person stopped following. What a stopped tool brought in during the last
/// batch is taken back, as Undo for it took back the rest.
async fn between_batches(db: &MemoryDB, stopped: &[MemoryTool]) -> Result<Between, String> {
    let err = |e: wenlan_core::WenlanError| e.to_string();
    let Some(record) = db.ai_memory_import().await.map_err(err)? else {
        db.clear_ai_memory_leftovers().await.map_err(err)?;
        return Ok(Between::Off);
    };
    let now: Vec<MemoryTool> = record
        .stopped
        .iter()
        .filter_map(|t| MemoryTool::from_name(t))
        .collect();
    for tool in now.iter().filter(|t| !stopped.contains(t)) {
        db.undo_ai_memory_tool(*tool).await.map_err(err)?;
    }
    Ok(Between::Go(now))
}

async fn follow_with_facts(
    db: &MemoryDB,
    model: Option<&dyn LlmProvider>,
    writer: &dyn PointWriter,
    seen: Seen,
    facts: &wenlan_core::db::derived_space::SpaceFacts,
) -> Result<AiMemoryImport, String> {
    struct Running;
    impl Drop for Running {
        fn drop(&mut self) {
            RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
    if RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err(ALREADY_RUNNING.into());
    }
    let _running = Running;
    let watched = model.map(|inner| gates::Watched {
        inner,
        refused: Default::default(),
    });
    let model = watched.as_ref().map(|m| m as &dyn LlmProvider);
    let Some(mut record) = db.ai_memory_import().await.map_err(|e| e.to_string())? else {
        return Err("following AI tools' memory is off".into());
    };
    let err = |e: wenlan_core::WenlanError| e.to_string();

    let mut counts = ImportCounts {
        read: seen.found.len(),
        ..Default::default()
    };
    // Only the tools this read actually reads: a stopped tool is not read,
    // so it must not look read ("read, nothing kept") afterwards.
    let stopped_names: Vec<String> = record.stopped.clone();
    let by_tool: Vec<(String, usize)> = count_by_tool(&seen.found)
        .into_iter()
        .filter(|(tool, _)| !stopped_names.contains(tool))
        .collect();
    // A scan cut short at the cap is not a list of what the tools hold: what
    // it missed must not read as deleted.
    let complete = seen.found.len() < gates::MAX_MEMORIES;
    // A tool the person stopped following is left as it is: not read, and
    // nothing it no longer has is marked gone.
    let mut stopped: Vec<MemoryTool> = record
        .stopped
        .iter()
        .filter_map(|t| MemoryTool::from_name(t))
        .collect();
    let present: Vec<MemoryTool> = seen
        .present
        .iter()
        .copied()
        .filter(|t| !stopped.contains(t))
        .collect();

    let ledger = db.ai_memory_ledger().await.map_err(err)?;
    if record.version > LEDGER_VERSION {
        return Err(NEWER_LEDGER.into());
    }
    if record.version < LEDGER_VERSION {
        if db.ai_memory_ledger_nonempty().await.map_err(err)? {
            return Err(OLD_LEDGER.into());
        }
        record.version = LEDGER_VERSION;
        db.record_ai_memory_import(&record).await.map_err(err)?;
    }
    let found: HashSet<String> = seen
        .found
        .iter()
        .filter(|m| !stopped.contains(&m.tool))
        .map(gates::memory_key)
        .collect();
    let mut retry = HashSet::new();
    let mut retried = Vec::new();
    // Asked once, before the first old hold is lifted: whether the model
    // answers at all. When it does not (an expired sign-in, for one) old
    // holds stay as they are and wait for a pass in which it does.
    // A conversation answering (UX-MEM-14) is not probed: those holds wait
    // for a background model.
    let by_session =
        model.is_some_and(|m| m.name() == crate::conversation_model::CONVERSATION_MODEL);
    let mut model_up: Option<bool> = by_session.then_some(false);
    let result = async {
    let mut released = 0;
    for row in &ledger {
        let Decided::Conflict { held, rule } = &row.decided else {
            continue;
        };
        if *rule >= wenlan_core::db::ai_memory_import::HOLD_RULE {
            continue;
        }
        // A tool the person stopped following keeps its rows for later.
        if gates::key_tool(&row.key).is_some_and(|tool| stopped.contains(&tool)) {
            continue;
        }
        // With no model nothing could judge the note again: keep the hold as it is.
        let Some(model) = model.filter(|_| found.contains(&row.key)) else {
            continue;
        };
        // A hold another note shares is left as it is, without asking.
        if held.as_ref().is_some_and(|id| {
            ledger.iter().any(|other| {
                other.key != row.key
                    && matches!(&other.decided, Decided::Conflict { held: Some(other_id), .. } if other_id == id)
            })
        }) {
            continue;
        }
        if model_up.is_none() {
            let probe = seen
                .found
                .iter()
                .find(|m| gates::memory_key(m) == row.key)
                .map(|m| m.text.as_str())
                .unwrap_or_default();
            model_up = Some(
                ask(model, gates::keep_prompt(&[probe]), "ai_memory_keep")
                    .await
                    .is_some(),
            );
        }
        if model_up == Some(false) {
            continue;
        }
        let mut original_reason = None;
        let mut original_content = None;
        let eligible = match held {
                None => true,
                Some(id) if !ledger.iter().any(|other| other.key != row.key && matches!(&other.decided, Decided::Conflict { held: Some(other_id), .. } if other_id == id)) => {
                    let prefix = gates::key_tool(&row.key).map(|tool| tool.conflict_reason(None));
                    let detail = db.get_memory_detail(id).await.map_err(err)?;
                    let detail = detail.filter(|m| !m.is_archived && m.supersede_mode != "evicted");
                    let reason = detail.as_ref().and_then(|m| m.on_hold.clone());
                    if reason.as_ref().is_some_and(|reason| {
                        prefix.as_ref().is_some_and(|p| reason.starts_with(p.trim_end_matches('.')))
                    }) {
                        if db.release_hold(id).await.map_err(err)? {
                            released += 1;
                            original_reason = reason;
                            original_content = detail.map(|m| m.content);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                }
                // Another note holds the same point: leave both rows as they are.
                Some(_) => continue,
        };
        if eligible {
            if let Err(error) = db.drop_ai_memory_decided(&row.key).await {
                if let (Some(id), Some(reason)) = (held.as_ref(), original_reason.as_ref()) {
                    db.hold_memory(id, reason, chrono::Utc::now().timestamp()).await.map_err(err)?;
                }
                return Err(err(error));
            }
            retried.push((row.clone(), original_reason, original_content));
            retry.insert(row.key.clone());
        } else {
            let updated = LedgerRow {
                decided: Decided::Conflict {
                    held: held.clone(),
                    rule: wenlan_core::db::ai_memory_import::HOLD_RULE,
                },
                ..row.clone()
            };
            db.set_ai_memory_decided(&updated.key, &updated.file, &updated.decided)
                .await
                .map_err(err)?;
            if updated.gone {
                db.set_ai_memory_gone(&updated, true).await.map_err(err)?;
            }
        }
    }
    tracing::info!(released, "Released holds for re-judging");
    let known: HashSet<&str> = ledger
        .iter()
        .filter(|r| !retry.contains(&r.key))
        .map(|r| r.key.as_str())
        .collect();
    let mut found_keys = HashSet::new();
    let mut fresh = Vec::new();
    for memory in seen.found {
        if stopped.contains(&memory.tool) {
            continue;
        }
        let key = gates::memory_key(&memory);
        found_keys.insert(key.clone());
        if !known.contains(key.as_str()) {
            fresh.push(Fresh { key, memory });
        }
    }
    // One tool, then one project after another: each batch is about one
    // place, and a pass stopped partway has finished whole projects first.
    fresh.sort_by(|a, b| {
        (a.memory.tool.as_str(), project_of(&a.memory))
            .cmp(&(b.memory.tool.as_str(), project_of(&b.memory)))
    });
    // Back in the tool's copy after it was gone: the same memory, known.
    for row in ledger
        .iter()
        .filter(|r| r.gone && found_keys.contains(&r.key) && !retry.contains(&r.key))
    {
        db.set_ai_memory_gone(row, false).await.map_err(err)?;
    }
    let gone: Vec<LedgerRow> = ledger
        .iter()
        .filter(|r| !r.gone)
        .filter(|r| complete && !found_keys.contains(&r.key))
        .filter(|r| gates::key_tool(&r.key).is_some_and(|t| present.contains(&t)))
        .cloned()
        .collect();

    // Gone from the tool: only the copy changed. Its point stays in Wenlan,
    // the record, and the row says the copy no longer has it.
    for row in &gone {
        db.set_ai_memory_gone(row, true).await.map_err(err)?;
    }

    // 1. Secrets and personal data: never sent to a model, never kept.
    let mut clean = Vec::new();
    for f in fresh {
        if f.memory.sensitive || gates::looks_sensitive(&f.memory.text) {
            counts.sensitive += 1;
            settle(db, &f, Decided::Sensitive, &mut counts).await?;
        } else {
            clean.push(f);
        }
    }

    let Some(model) = model else {
        // Not read: each tool's new memories wait for a model, and the tool
        // must say so, not look read.
        counts.waiting = clean.len();
        let found: Vec<FoundMemory> = clean.into_iter().map(|f| f.memory).collect();
        return finish(db, counts, by_tool, count_by_tool(&found)).await;
    };

    // Each batch: 2. the questions, knowledge only, the person's own life
    // filed apart; 3. each one kept is compared with what Wenlan already
    // holds in its Space and written. A match call takes memories from more
    // than one batch, so no call goes out half empty: what waits for it at a
    // stop is read again by the next pass.
    let mut spaces: HashMap<std::path::PathBuf, Option<String>> = HashMap::new();
    let known_folders = facts.known_folders();
    let projects = match clean.is_empty() {
        true => None,
        false => projects_of(db, &ledger, &clean).await,
    };
    let mut waiting: Vec<Sorted> = Vec::new();
    let mut written = HashMap::new();
    // A conversation may leave partway: what it left is reported as not read.
    let asked: Vec<(String, MemoryTool)> = if by_session {
        clean.iter().map(|f| (f.key.clone(), f.memory.tool)).collect()
    } else {
        Vec::new()
    };
    for batch in chunked(clean, gates::KEEP_BATCH) {
        match between_batches(db, &stopped).await? {
            Between::Off => return Ok(record),
            Between::Go(now) => stopped = now,
        }
        waiting.retain(|w| !stopped.contains(&w.fresh.memory.tool));
        let batch: Vec<Fresh> = batch
            .into_iter()
            .filter(|f| !stopped.contains(&f.memory.tool))
            .collect();
        if batch.is_empty() {
            continue;
        }
        let texts: Vec<&str> = batch.iter().map(|f| f.memory.text.as_str()).collect();
        if let Some(answer) = ask(model, gates::keep_prompt(&texts), "ai_memory_keep").await {
            let keeps = gates::parse_keep(&answer, texts.len());
            for (f, keep) in batch.into_iter().zip(keeps) {
                let personal = match keep {
                    gates::Keep::Work => false,
                    gates::Keep::Personal => true,
                    gates::Keep::Unanswered => {
                        counts.undecided += 1;
                        continue;
                    }
                    gates::Keep::Drop => {
                        counts.not_knowledge += 1;
                        settle(db, &f, Decided::NotKnowledge, &mut counts).await?;
                        continue;
                    }
                };
                let space = match personal {
                    true => None,
                    false => match space_of(db, facts, &known_folders, &mut spaces, &f).await {
                        Some(space) => Some(space),
                        None => project_space(db, facts, &known_folders, projects.as_ref(), &f).await,
                    },
                };
                waiting.push(Sorted {
                    fresh: f,
                    personal,
                    space,
                });
            }
        } else {
            counts.undecided += batch.len();
        }
        while waiting.len() >= gates::MATCH_BATCH {
            let next: Vec<Sorted> = waiting.drain(..gates::MATCH_BATCH).collect();
            match_and_write(db, model, writer, next, &mut counts, &mut written).await?;
        }
        progress(db, &counts, &by_tool).await?;
    }
    if !waiting.is_empty() {
        match between_batches(db, &stopped).await? {
            Between::Off => return Ok(record),
            Between::Go(now) => stopped = now,
        }
        waiting.retain(|w| !stopped.contains(&w.fresh.memory.tool));
        while !waiting.is_empty() {
            let take = waiting.len().min(gates::MATCH_BATCH);
            let next: Vec<Sorted> = waiting.drain(..take).collect();
            match_and_write(db, model, writer, next, &mut counts, &mut written).await?;
        }
    }
    if let Between::Off = between_batches(db, &stopped).await? {
        return Ok(record);
    }
    let decided: HashSet<String> = db.ai_memory_ledger().await.map_err(err)?.into_iter().map(|row| row.key).collect();
    let mut left: Vec<(String, usize)> = Vec::new();
    for (_, tool) in asked.iter().filter(|(key, tool)| !decided.contains(key) && !stopped.contains(tool)) {
        match left.iter_mut().find(|(name, _)| name == tool.as_str()) {
            Some((_, notes)) => *notes += 1,
            None => left.push((tool.as_str().into(), 1)),
        }
    }
    counts.waiting = left.iter().map(|(_, notes)| notes).sum();
    finish(db, counts, by_tool, left).await
    }.await;
    let Some(following) = db.ai_memory_import().await.map_err(err)? else {
        return result;
    };
    let current = db.ai_memory_ledger().await.map_err(err)?;
    // The model answered when asked at the start of this pass, and can still
    // be used: a background model reads as unavailable once background AI is
    // off, and the calls it refused then judged nothing, so those holds wait
    // for a later pass.
    let model_answered = model_up == Some(true)
        && model.is_some_and(|m| m.is_available())
        && !watched
            .as_ref()
            .is_some_and(|m| m.refused.load(std::sync::atomic::Ordering::SeqCst));
    for (row, reason, content) in retried {
        if gates::key_tool(&row.key)
            .is_some_and(|tool| following.stopped.iter().any(|name| name == tool.as_str()))
        {
            continue;
        }
        // A note set aside as not knowledge cannot hold a memory, so its
        // old hold stays lifted. With no verdict at all (a failed call, an
        // unusable answer) the hold comes back, marked as judged: it was
        // tried once in a pass where the model answered.
        let unjudged = !current.iter().any(|existing| existing.key == row.key);
        if unjudged {
            let row = LedgerRow {
                decided: match &row.decided {
                    Decided::Conflict { held, .. } if model_answered => Decided::Conflict {
                        held: held.clone(),
                        rule: wenlan_core::db::ai_memory_import::HOLD_RULE,
                    },
                    other => other.clone(),
                },
                ..row
            };
            if let (Decided::Conflict { held: Some(id), .. }, Some(reason)) = (&row.decided, reason)
            {
                if !db
                    .get_memory_detail(id)
                    .await
                    .map_err(err)?
                    .is_some_and(|m| {
                        !m.is_archived
                            && m.supersede_mode != "evicted"
                            && m.on_hold.is_none()
                            && Some(m.content) == content
                    })
                {
                    continue;
                }
                db.hold_memory(id, &reason, chrono::Utc::now().timestamp())
                    .await
                    .map_err(err)?;
            }
            db.set_ai_memory_decided(&row.key, &row.file, &row.decided)
                .await
                .map_err(err)?;
            if row.gone {
                db.set_ai_memory_gone(&row, true).await.map_err(err)?;
            }
        }
    }
    result
}

/// The project folder a memory belongs to, as its ledger key names it.
fn project_of(memory: &FoundMemory) -> String {
    match memory.tool {
        MemoryTool::ClaudeCode => memory.project_dir.as_deref(),
        MemoryTool::Codex => memory.cwd.as_deref(),
    }
    .map(|p| p.to_string_lossy().into_owned())
    .unwrap_or_default()
}

/// The project of every new memory, told the way the Memories page tells it
/// (UX-MEM-11): also for a folder that is gone, by what Wenlan or its tool
/// remembers. A new memory stands under its key.
async fn projects_of(
    db: &MemoryDB,
    ledger: &[LedgerRow],
    fresh: &[Fresh],
) -> Option<wenlan_core::memory_projects::MemoryProjects> {
    let mut rows = ledger.to_vec();
    rows.extend(fresh.iter().map(|f| LedgerRow {
        key: f.key.clone(),
        file: String::new(),
        decided: Decided::Same { id: f.key.clone() },
        gone: false,
        project: None,
    }));
    crate::memory_detail_routes::memory_projects(db, rows)
        .await
        .map_err(|error| tracing::warn!("[ai-memory] projects: {error}"))
        .ok()
        .filter(|projects| projects.looked)
}

/// The Space named like the project a new memory is shown under, when its
/// folder alone gave none. Never one shared with other people.
async fn project_space(
    db: &MemoryDB,
    facts: &wenlan_core::db::derived_space::SpaceFacts,
    known: &[std::path::PathBuf],
    projects: Option<&wenlan_core::memory_projects::MemoryProjects>,
    f: &Fresh,
) -> Option<String> {
    let projects = projects?;
    let mut of = projects.of(&f.key, None).into_keys();
    let (Some(project), None) = (of.next(), of.next()) else {
        return None;
    };
    let wenlan_types::requests::MemoryProject::Named(name) = &project else {
        return None;
    };
    // The person's own mapping names the Space, also when that one is gone.
    let mapped = folder_of(known, f).is_some_and(|dir| facts.mapped_space(&dir).is_some());
    if mapped || f.memory.cwd_unclear || projects.is_guess(&f.key, &project) {
        return None;
    }
    let space = db.get_space_without_private_counts(name).await.ok()??;
    (facts.is_shared(&space.name) == Some(false)).then_some(space.name)
}

/// The folder a memory was noted in. Known folders stand in only when no
/// conversation names one: when two folders are named, guessing could put a
/// fact in the wrong Space.
fn folder_of(known: &[std::path::PathBuf], f: &Fresh) -> Option<std::path::PathBuf> {
    f.memory.cwd.clone().or_else(|| {
        (f.memory.tool == MemoryTool::ClaudeCode && !f.memory.cwd_unclear)
            .then_some(f.memory.project_dir.as_deref())
            .flatten()
            .and_then(|project| gates::claude_cwd_from_known(project, known))
    })
}

/// The Space a kept memory's folder is tied to: none (unsorted) for a
/// project not tied to one, or whose Space is shared with other people.
async fn space_of(
    db: &MemoryDB,
    facts: &wenlan_core::db::derived_space::SpaceFacts,
    known: &[std::path::PathBuf],
    spaces: &mut HashMap<std::path::PathBuf, Option<String>>,
    f: &Fresh,
) -> Option<String> {
    let dir = folder_of(known, f)?;
    if let Some(space) = spaces.get(&dir) {
        return space.clone();
    }
    // What a tool's own notes hold is the person's: it never goes into a
    // Space shared with other people, even one their repository is tied to.
    // Such a fact is kept unsorted until the person shares it themselves.
    let space = db
        .derived_folder_space(facts, &dir)
        .await
        .filter(|space| facts.is_shared(space) == Some(false));
    spaces.insert(dir, space.clone());
    space
}

/// Compare kept memories with what Wenlan holds now, in their Space, and
/// write each. An edit in the tool is read the same way: the copy changing
/// its words is no new source, so a text that disagrees with Wenlan is a
/// conflict to tell that tool about, not a replacement of Wenlan's point.
/// Candidates are looked up here, not when the memory was sorted, so they
/// include what earlier batches of this pass wrote.
async fn match_and_write(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    writer: &dyn PointWriter,
    sorted: Vec<Sorted>,
    counts: &mut ImportCounts,
    written: &mut HashMap<(Option<String>, String), String>,
) -> Result<(), String> {
    let mut kept = Vec::new();
    for s in sorted {
        let scope = match (&s.space, s.personal) {
            (_, true) => ReadScope::Uncategorized,
            (Some(space), false) => ReadScope::Space(space.clone()),
            (None, false) => ReadScope::Uncategorized,
        };
        // A conversation is handed no page text here: what a page says may be
        // out of date, and the points it was written from are compared anyway.
        let pages = if model.name() == crate::conversation_model::CONVERSATION_MODEL {
            0
        } else {
            CANDIDATE_PAGES
        };
        let mut found = candidates(db, &s.fresh.memory.text, &scope, pages).await?;
        let in_scope = found.len();
        if s.space.is_some() {
            // An earlier copy can still be unsorted, from before its project
            // had a Space or its folder was known.
            let unsorted = ReadScope::Uncategorized;
            found.extend(candidates(db, &s.fresh.memory.text, &unsorted, 0).await?);
        }
        kept.push(Kept {
            fresh: s.fresh,
            personal: s.personal,
            space: s.space,
            candidates: found,
            in_scope,
        });
    }
    decide_and_write(db, model, writer, kept, counts, written).await
}

/// Start following by itself (UX-MEM-9), when nobody has decided and a tool
/// keeps memories here (`here`). The caller holds a model, so background AI
/// is on and ready. A person who turned it off has decided, and nothing
/// starts. Returns whether this call started it.
pub(crate) async fn start_by_itself(db: &MemoryDB, here: &Seen) -> Result<bool, String> {
    use wenlan_core::db::ai_memory_import::Following;
    let err = |e: wenlan_core::WenlanError| e.to_string();
    let undecided = db.ai_memory_following().await.map_err(err)? == Following::Undecided;
    if !gates::starts_by_itself(undecided, true, here.found.len()) {
        return Ok(false);
    }
    // Recorded only while still undecided, in one step: the person turning
    // it off at this moment is not overruled.
    let started = db
        .start_ai_memory_import_if_undecided(&AiMemoryImport {
            at: chrono::Utc::now().timestamp(),
            version: LEDGER_VERSION,
            ..Default::default()
        })
        .await
        .map_err(err)?;
    if started {
        tracing::info!("[ai-memory] following started by itself");
    }
    Ok(started)
}

/// A background pass, when following is on and the last pass is an hour
/// old. `None` when it did not run.
///
/// This is also where following starts by itself (UX-MEM-9), with the
/// background scheduler and never at a request: see [`start_by_itself`].
pub async fn follow_in_background(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    writer: &dyn PointWriter,
) -> Result<Option<AiMemoryImport>, String> {
    use wenlan_core::db::ai_memory_import::Following;
    let err = |e: wenlan_core::WenlanError| e.to_string();
    // Background AI may have gone off while the tools were read (the caller
    // asked just before): then following neither starts by itself nor runs
    // a pass.
    let ai_on = || wenlan_core::config::load_config().background_ai_enabled();
    let mut seen = None;
    let record = match db.ai_memory_following().await.map_err(err)? {
        Following::Off => return Ok(None),
        Following::On(record) => record,
        Following::Undecided => {
            let here = scan_now().await?;
            if !ai_on() || !start_by_itself(db, &here).await? {
                return Ok(None);
            }
            seen = Some(here);
            match db.ai_memory_import().await.map_err(err)? {
                Some(record) => record,
                None => return Ok(None),
            }
        }
    };
    if chrono::Utc::now().timestamp() - record.last_at < BACKGROUND_EVERY_SECS {
        return Ok(None);
    }
    let seen = match seen {
        Some(seen) => seen,
        None => scan_now().await?,
    };
    if !ai_on() {
        return Ok(None);
    }
    follow(db, Some(model), writer, seen).await.map(Some)
}

fn chunked(items: Vec<Fresh>, size: usize) -> Vec<Vec<Fresh>> {
    let mut out: Vec<Vec<Fresh>> = Vec::new();
    for item in items {
        match out.last_mut() {
            Some(last) if last.len() < size => last.push(item),
            _ => out.push(vec![item]),
        }
    }
    out
}

async fn finish(
    db: &MemoryDB,
    counts: ImportCounts,
    by_tool: Vec<(String, usize)>,
    waiting_by_tool: Vec<(String, usize)>,
) -> Result<AiMemoryImport, String> {
    // While their folders are still here, remember what projects they are.
    let rows = db.ai_memory_ledger().await.map_err(|e| e.to_string())?;
    let learned = crate::memory_detail_routes::memory_projects(db, rows)
        .await
        .map_err(|e| e.to_string())?
        .learned;
    db.set_ai_memory_projects(&learned)
        .await
        .map_err(|e| e.to_string())?;
    let record = save_counts(db, counts, by_tool, waiting_by_tool, true).await?;
    tracing::info!("[ai-memory] pass done: {:?}", record.counts);
    Ok(record)
}

/// What the pass did so far, recorded after each batch so the person sees
/// it as it comes in. The time of the last pass is left as it was until the
/// pass finishes, so a pass stopped partway is picked up again soon.
async fn progress(
    db: &MemoryDB,
    counts: &ImportCounts,
    by_tool: &[(String, usize)],
) -> Result<(), String> {
    save_counts(db, counts.clone(), by_tool.to_vec(), Vec::new(), false)
        .await
        .map(|_| ())
}

async fn save_counts(
    db: &MemoryDB,
    counts: ImportCounts,
    by_tool: Vec<(String, usize)>,
    waiting_by_tool: Vec<(String, usize)>,
    done: bool,
) -> Result<AiMemoryImport, String> {
    // Read following as it is now: the person may have stopped a tool, or
    // turned following off, while this pass ran. Off, the pass does not
    // turn it back on.
    let Some(mut record) = db.ai_memory_import().await.map_err(|e| e.to_string())? else {
        return Ok(AiMemoryImport {
            counts,
            by_tool,
            waiting_by_tool,
            ..Default::default()
        });
    };
    if done {
        record.last_at = chrono::Utc::now().timestamp();
    }
    record.counts = counts;
    record.by_tool = by_tool;
    record.waiting_by_tool = waiting_by_tool;
    db.save_ai_memory_progress(&record)
        .await
        .map_err(|e| e.to_string())?;
    Ok(record)
}

/// Write a point and take its fingerprint. When Wenlan's own checks refuse
/// it (too short to be a memory, for one) the answer is `Decided::Refused`;
/// when Wenlan already holds the same text it is `Decided::Already`. Either
/// way that memory is left out and the pass goes on. Any other failure stops
/// the pass, which the next one picks up where it stopped.
async fn store(
    db: &MemoryDB,
    writer: &dyn PointWriter,
    request: StoreMemoryRequest,
) -> Result<Decided, String> {
    let id = match writer.write(request, false).await {
        Ok(id) => id,
        Err(error) if error.contains(REFUSED) => {
            tracing::info!("[ai-memory] a memory was refused: {error}");
            return Ok(Decided::Refused);
        }
        Err(error) if error.contains(DUPLICATE) => {
            tracing::info!("[ai-memory] a memory is already held: {error}");
            return Ok(Decided::Already);
        }
        Err(error) => return Err(error),
    };
    let hash = db
        .ai_memory_point_fingerprint(&id)
        .await
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    Ok(Decided::Point { id, hash })
}

/// What the store says when its quality checks refuse a memory.
const REFUSED: &str = "Quality gate rejected";

/// What the store says when it already holds the same text.
const DUPLICATE: &str = "Duplicate: a memory with this content already exists";

/// Note what became of a memory.
async fn note(db: &MemoryDB, f: &Fresh, decided: Decided) -> Result<(), String> {
    db.set_ai_memory_decided(&f.key, &f.memory.path.to_string_lossy(), &decided)
        .await
        .map_err(|e| e.to_string())
}

/// A memory left out.
async fn settle(
    db: &MemoryDB,
    f: &Fresh,
    decided: Decided,
    _counts: &mut ImportCounts,
) -> Result<(), String> {
    note(db, f, decided).await
}

/// Whether what this memory says may put candidate `with` on hold: a point,
/// and never an unsorted one, which can be another project's.
fn can_hold(k: &Kept, with: usize) -> bool {
    k.candidates[with].kind == CandidateKind::Point && with < k.in_scope
}

async fn decide_and_write(
    db: &MemoryDB,
    model: &dyn LlmProvider,
    writer: &dyn PointWriter,
    kept: Vec<Kept>,
    counts: &mut ImportCounts,
    // IDs written in this pass: the store's duplicate response does not
    // carry an ID, and a ranked search cannot reliably recover it.
    written: &mut HashMap<(Option<String>, String), String>,
) -> Result<(), String> {
    for batch in kept.chunks(gates::MATCH_BATCH) {
        let items: Vec<MatchItem<'_>> = batch
            .iter()
            .map(|k| MatchItem {
                memory: &k.fresh.memory.text,
                candidates: &k.candidates,
            })
            .collect();
        let Some(answer) = ask(model, gates::match_prompt(&items), "ai_memory_match").await else {
            counts.undecided += batch.len();
            continue;
        };
        let mut verdicts = gates::parse_match(&answer, &items);
        // A conflict that leaves out one of its two sentences is asked once
        // more; one still left out only looks alike.
        let unquoted: Vec<usize> = (0..verdicts.len())
            .filter(|i| {
                matches!(verdicts[*i], Verdict::Unquoted { with } if can_hold(&batch[*i], with))
            })
            .collect();
        if !unquoted.is_empty() {
            let again: Vec<MatchItem<'_>> = unquoted
                .iter()
                .map(|i| MatchItem {
                    memory: items[*i].memory,
                    candidates: items[*i].candidates,
                })
                .collect();
            let answer = ask(model, gates::match_prompt(&again), "ai_memory_match").await;
            let second = match answer {
                Some(answer) => gates::parse_match(&answer, &again),
                None => vec![Verdict::Unanswered; again.len()],
            };
            for (i, verdict) in unquoted.into_iter().zip(second) {
                verdicts[i] = match verdict {
                    Verdict::Unquoted { .. } => Verdict::New,
                    verdict => verdict,
                };
            }
        }
        for (i, verdict) in verdicts.into_iter().enumerate() {
            let k = &batch[i];
            let scope = if k.personal { None } else { k.space.clone() };
            let written_key = (scope, k.fresh.memory.text.trim().to_string());
            let verdict = match verdict {
                Verdict::ConflictWith { with } if !can_hold(k, with) => Verdict::New,
                other => other,
            };
            let decided = match verdict {
                Verdict::New | Verdict::Unquoted { .. } => {
                    match store(db, writer, new_point(k)).await? {
                        Decided::Refused => {
                            counts.not_knowledge += 1;
                            Decided::Refused
                        }
                        Decided::Already => {
                            counts.already += 1;
                            written
                                .get(&written_key)
                                .map_or(Decided::Already, |id| Decided::Same { id: id.clone() })
                        }
                        decided => {
                            counts.added += 1;
                            if let Decided::Point { id, .. } = &decided {
                                written.insert(written_key, id.clone());
                            }
                            decided
                        }
                    }
                }
                // Wenlan already holds it: nothing is added or changed.
                Verdict::Same { with } => {
                    counts.already += 1;
                    let candidate = &k.candidates[with];
                    match candidate.kind {
                        CandidateKind::Point => {
                            let id = candidate.id.clone();
                            if let Some(modified) = k.fresh.memory.modified {
                                if db
                                    .served_before(&id, k.fresh.memory.tool.as_str(), modified)
                                    .await
                                    .map_err(|e| e.to_string())?
                                {
                                    Decided::Echo { id }
                                } else {
                                    Decided::Same { id }
                                }
                            } else {
                                Decided::Same { id }
                            }
                        }
                        CandidateKind::Page | CandidateKind::Document => Decided::Already,
                    }
                }
                Verdict::Unanswered => {
                    counts.undecided += 1;
                    continue;
                }
                Verdict::ConflictWith { with } => {
                    counts.conflicts += 1;
                    let candidate = &k.candidates[with];
                    let held = if candidate.kind == CandidateKind::Point {
                        let reason =
                            k.fresh.memory.tool.conflict_reason(
                                k.fresh.memory.whole.then_some(&k.fresh.memory.text),
                            );
                        match db
                            .hold_ai_memory_conflict(
                                &k.fresh.key,
                                &k.fresh.memory.path.to_string_lossy(),
                                &candidate.id,
                                &reason,
                                chrono::Utc::now().timestamp(),
                            )
                            .await
                        {
                            Ok(()) => continue,
                            Err(wenlan_core::WenlanError::NotFound(_)) => None,
                            Err(e) => return Err(e.to_string()),
                        }
                    } else {
                        None
                    };
                    Decided::Conflict {
                        held,
                        rule: wenlan_core::db::ai_memory_import::HOLD_RULE,
                    }
                }
            };
            note(db, &k.fresh, decided).await?;
        }
    }
    Ok(())
}

/// The existing pages and points nearest to `text` in `scope`.
async fn candidates(
    db: &MemoryDB,
    text: &str,
    scope: &ReadScope,
    page_limit: usize,
) -> Result<Vec<Candidate>, String> {
    // Words only: page search reads its query as full-text syntax, where a
    // stray period or quote is an error, not a character.
    let text: String = text
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let text = text.as_str();
    let mut out = Vec::new();
    let pages = if page_limit == 0 {
        Vec::new()
    } else {
        db.search_pages_scoped(text, page_limit, None, scope)
            .await
            .map_err(|e| e.to_string())?
    };
    for page in pages {
        out.push(Candidate {
            kind: CandidateKind::Page,
            id: page.id,
            title: page.title,
            text: page.content,
        });
    }
    let points = db
        .search_memory(text, CANDIDATE_POINTS, None, scope, None, None, None, None)
        .await
        .map_err(|e| e.to_string())?;
    // A replaced point is not what Wenlan holds now; matching a tool's copy
    // against it would count the copy as agreeing with an old decision.
    for point in crate::memory_routes::current_only(points) {
        out.push(Candidate {
            kind: if point.source == "memory" {
                CandidateKind::Point
            } else {
                CandidateKind::Document
            },
            id: point.source_id,
            title: point.title,
            text: point.content,
        });
    }
    out.truncate(gates::MATCH_CANDIDATES);
    Ok(out)
}

/// A new memory written as a point, in its project's Space.
fn new_point(kept: &Kept) -> StoreMemoryRequest {
    point_request(
        &kept.fresh.memory,
        match &kept.space {
            _ if kept.personal => WriteSpaceTarget::Uncategorized,
            Some(space) => WriteSpaceTarget::Named(space.clone()),
            None => WriteSpaceTarget::Uncategorized,
        },
    )
}

/// A memory as a point, marked as coming from its tool's memory.
fn point_request(memory: &FoundMemory, space: WriteSpaceTarget) -> StoreMemoryRequest {
    // The title is shown as plain text (the memory's detail, its history,
    // Recent memories): the first line's Markdown markers go, its words
    // stay. The content keeps them.
    let first = memory.text.lines().next().unwrap_or_default();
    let plain = wenlan_core::page_look::plain_text(first)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let title: String = if plain.is_empty() { first } else { &plain }
        .chars()
        .take(TITLE_CHARS)
        .collect();
    StoreMemoryRequest {
        content: memory.text.clone(),
        memory_type: Some("fact".into()),
        space,
        source_agent: Some(format!("{}{SOURCE_SUFFIX}", memory.tool.as_str())),
        title: Some(title),
        confidence: None,
        supersedes: None,
        entity: None,
        entity_type: None,
        entity_id: None,
        structured_fields: None,
        retrieval_cue: None,
        said: None,
    }
}

// ---- Routes -------------------------------------------------------------

fn summary(pass: &AiMemoryImport) -> wenlan_types::ai_memory_import::AiMemoryImportSummary {
    wenlan_types::ai_memory_import::AiMemoryImportSummary {
        at: pass.at,
        last_at: pass.last_at,
        counts: pass.counts.clone(),
        by_tool: tool_counts(&pass.by_tool),
        waiting_by_tool: tool_counts(&pass.waiting_by_tool),
        brought_in: Vec::new(),
        stopped: pass.stopped.clone(),
    }
}

/// Following as it stands, with what it brought in from each tool: what the
/// person is told after a pass, next to Undo for that tool (UX-MEM-9).
async fn summary_now(
    db: &MemoryDB,
    pass: &AiMemoryImport,
) -> Result<wenlan_types::ai_memory_import::AiMemoryImportSummary, crate::error::ServerError> {
    let mut out = summary(pass);
    out.brought_in = tool_counts(&db.ai_memory_brought_in().await?);
    Ok(out)
}

/// The tool a request names, or what to send instead.
fn named_tool(name: &str) -> Result<MemoryTool, crate::error::ServerError> {
    MemoryTool::from_name(name.trim()).ok_or_else(|| {
        crate::error::ServerError::ValidationError(format!(
            "Wenlan follows the memory of claude-code and codex; name one of those, not {name:?}."
        ))
    })
}

fn tool_counts(
    counts: &[(String, usize)],
) -> Vec<wenlan_types::ai_memory_import::AiMemoryToolCount> {
    counts
        .iter()
        .map(
            |(tool, memories)| wenlan_types::ai_memory_import::AiMemoryToolCount {
                tool: tool.clone(),
                memories: *memories,
            },
        )
        .collect()
}

pub(crate) async fn open_db(
    state: &crate::state::SharedState,
) -> Result<std::sync::Arc<MemoryDB>, crate::error::ServerError> {
    let state = state.read().await;
    state
        .db
        .clone()
        .ok_or(crate::error::ServerError::DbNotInitialized)
}

fn require_person(headers: &axum::http::HeaderMap) -> Result<(), crate::error::ServerError> {
    if !crate::memory_routes::caller_is_person(headers) {
        return Err(crate::error::ServerError::ValidationError(
            "Only the person turns following AI tools' memory on or off, or takes back what it brought in; ask them to do it in Wenlan or in their own terminal (`wenlan sources ai-memory stop`, `wenlan sources ai-memory undo <tool>`)"
                .into(),
        ));
    }
    Ok(())
}

#[derive(Default, serde::Deserialize)]
pub struct UndoQuery {
    pub source: Option<AiToolAnswerSource>,
}

/// Only the local host prompt can currently ask these questions. The web
/// card and its trusted relay grant are specific to the rule-answer tool.
pub(crate) fn require_memory_answer(
    headers: &axum::http::HeaderMap,
    peer: Peer,
    source: AiToolAnswerSource,
) -> Result<(), crate::error::ServerError> {
    require_ai_tool(
        headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    if source != AiToolAnswerSource::HostPrompt
        || headers.contains_key(crate::space_header::HEADER_NAME)
        || headers.contains_key(crate::space_header::HEADER_NAME_LEGACY)
    {
        return Err(crate::error::ServerError::ValidationError(
            "Only you can answer this on your computer.".into(),
        ));
    }
    Ok(())
}

fn require_undo_answer(
    headers: &axum::http::HeaderMap,
    peer: Peer,
    query: UndoQuery,
) -> Result<(), crate::error::ServerError> {
    match query.source {
        Some(source) => require_memory_answer(headers, peer, source),
        None => require_person(headers),
    }
}

/// GET /api/import/ai-memory
///
/// How many memories Claude Code and Codex keep on this computer, whether a
/// model is set up to read them, following if it is on, whether the person
/// turned it off, and what they have not been told yet. Counts only.
pub async fn handle_status(
    axum::extract::State(state): axum::extract::State<crate::state::SharedState>,
) -> Result<
    axum::Json<wenlan_types::ai_memory_import::AiMemoryImportStatus>,
    crate::error::ServerError,
> {
    let db = open_db(&state).await?;
    let seen = scan_now()
        .await
        .map_err(crate::error::ServerError::ValidationError)?;
    let ready = crate::things_intake::group_model_ready(&state).await;
    use wenlan_core::db::ai_memory_import::Following;
    let following = db.ai_memory_following().await?;
    let record = match &following {
        Following::On(record) => Some(record.clone()),
        Following::Undecided | Following::Off => None,
    };
    // A pass that cannot run fails in the background, so say so here too.
    let problem = match &record {
        Some(record) => ensure_compatible(&db, record).await.err(),
        None => None,
    };
    let import = match &record {
        Some(record) => Some(summary_now(&db, record).await?),
        None => None,
    };
    let off = matches!(following, Following::Off);
    let notice = match &record {
        Some(record) if !db.ai_memory_told().await? => notice_now(&db, record).await?,
        _ => None,
    };
    Ok(axum::Json(
        wenlan_types::ai_memory_import::AiMemoryImportStatus {
            held: db.held_memory_count().await?,
            found: tool_counts(&count_by_tool(&seen.found)),
            ready,
            codex_refused: !ready && crate::things_intake::codex_refused(),
            import,
            problem,
            reading: reading_now(),
            off,
            notice,
        },
    ))
}

/// What the person would be told now about what came in (UX-MEM-9): what is
/// in Wenlan from each tool still followed, and whether more is waiting or
/// being read. `None` while nothing came in.
async fn notice_now(
    db: &MemoryDB,
    record: &AiMemoryImport,
) -> Result<Option<wenlan_types::ai_memory_import::AiMemoryNotice>, crate::error::ServerError> {
    let followed = |tool: &String| !record.stopped.contains(tool);
    let brought_in: Vec<(String, usize)> = db
        .ai_memory_brought_in()
        .await?
        .into_iter()
        .filter(|(tool, _)| followed(tool))
        .collect();
    let more = reading_now()
        || record
            .waiting_by_tool
            .iter()
            .any(|(tool, waiting)| *waiting > 0 && followed(tool));
    Ok(gates::first_notice(&brought_in, more))
}

/// POST /api/import/ai-memory/told
///
/// A surface about to tell the person that following brought something in
/// (an AI tool's session start, the terminal, the web) asks here first. The
/// one call that marks it gets the notice and shows it; every later call
/// gets none, so the person is told once in total (UX-MEM-9). With nothing
/// brought in, or following off, nothing is marked and nothing is told.
/// Any caller: it changes nothing but who tells.
pub async fn handle_told(
    axum::extract::State(state): axum::extract::State<crate::state::SharedState>,
) -> Result<axum::Json<wenlan_types::ai_memory_import::AiMemoryTold>, crate::error::ServerError> {
    let db = open_db(&state).await?;
    let notice = match db.ai_memory_import().await? {
        Some(record) if !db.ai_memory_told().await? => notice_now(&db, &record).await?,
        _ => None,
    };
    let notice = match notice {
        Some(notice)
            if db
                .claim_ai_memory_told(chrono::Utc::now().timestamp())
                .await? =>
        {
            Some(notice)
        }
        _ => None,
    };
    Ok(axum::Json(wenlan_types::ai_memory_import::AiMemoryTold {
        notice,
    }))
}

/// POST /api/import/ai-memory
///
/// The person turns following on, after they turned it off or before it
/// started by itself (or, when it is on, asks for a pass now).
/// The pass runs in the background, since a first one over many memories
/// takes a while; the answer is following as it stands. Without a model set
/// up, only removals are made and new memories wait for one.
pub async fn handle_run(
    axum::extract::State(state): axum::extract::State<crate::state::SharedState>,
    headers: axum::http::HeaderMap,
) -> Result<
    axum::Json<wenlan_types::ai_memory_import::AiMemoryImportSummary>,
    crate::error::ServerError,
> {
    require_person(&headers)?;
    let db = open_db(&state).await?;
    start(&db)
        .await
        .map_err(crate::error::ServerError::ValidationError)?;
    let record = db.ai_memory_import().await?.ok_or_else(|| {
        crate::error::ServerError::ValidationError("following did not start".into())
    })?;
    let answer = summary_now(&db, &record).await?;
    pass_in_background(state, db).await;
    Ok(axum::Json(answer))
}

/// Read the tools' memory now, in the background: a first pass over many
/// memories takes a while. While a pass runs, this one waits for it and
/// then reads the tools again.
async fn pass_in_background(state: crate::state::SharedState, db: std::sync::Arc<MemoryDB>) {
    // The person asked for it: once started it is not cut short when
    // background AI goes off, though it still needs it on to start.
    let model = crate::things_intake::asked_group_model_while_on(&state).await;
    struct Asked;
    impl Drop for Asked {
        fn drop(&mut self) {
            ASKED.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let asked = Asked;
    tokio::spawn(async move {
        let _asked = asked;
        after_the_running_pass().await;
        let seen = match scan_now().await {
            Ok(seen) => seen,
            Err(error) => {
                tracing::warn!("[ai-memory] reading the memory folders: {error}");
                return;
            }
        };
        let writer = crate::things_intake::DaemonWriter(state.clone());
        let model = model.as_deref();
        if let Err(error) = follow(&db, model, &writer, seen).await {
            if pass_error_level(&error) == tracing::Level::DEBUG {
                tracing::debug!("[ai-memory] pass: {error}; the running one reads the tools");
            } else {
                tracing::warn!("[ai-memory] pass: {error}");
            }
        }
    });
}

/// POST /api/import/ai-memory/undo
///
/// The person turns following off: every point it brought in that they did
/// not edit is taken back, and it never starts by itself again. They can
/// turn it on again.
pub async fn handle_undo(
    axum::extract::State(state): axum::extract::State<crate::state::SharedState>,
    headers: axum::http::HeaderMap,
    peer: Peer,
    axum::extract::Query(query): axum::extract::Query<UndoQuery>,
) -> Result<axum::Json<wenlan_types::ai_memory_import::AiMemoryImportUndo>, crate::error::ServerError>
{
    require_undo_answer(&headers, peer, query)?;
    let db = open_db(&state).await?;
    if db
        .ai_memory_import()
        .await?
        .is_some_and(|record| record.version > LEDGER_VERSION)
    {
        return Err(crate::error::ServerError::ValidationError(
            NEWER_LEDGER.into(),
        ));
    }
    let undone = db.undo_ai_memory_import().await?.as_ref().map(summary);
    crate::ai_memory_session::end();
    Ok(axum::Json(
        wenlan_types::ai_memory_import::AiMemoryImportUndo { undone },
    ))
}

const FOLLOWING_OFF: &str =
    "What your AI tools remember is off, so there is nothing to take back or follow. Turn it on first: `wenlan sources ai-memory start`.";
const NOT_STARTED: &str =
    "What your AI tools remember has not read anything yet, so there is nothing to take back or follow. `wenlan sources ai-memory` shows where it stands.";

/// Why there is nothing to take back or follow: the person turned it off,
/// or it has not started reading yet.
async fn not_on(db: &MemoryDB) -> Result<crate::error::ServerError, crate::error::ServerError> {
    use wenlan_core::db::ai_memory_import::Following;
    let why = match db.ai_memory_following().await? {
        Following::Undecided => NOT_STARTED,
        Following::Off | Following::On(_) => FOLLOWING_OFF,
    };
    Ok(crate::error::ServerError::ValidationError(why.into()))
}

/// POST /api/import/ai-memory/undo-tool
///
/// Undo for one tool (UX-MEM-9): what following brought in from it is taken
/// back, except what the person edited since, and that tool is no longer
/// followed; the other tools still are, and are read again now for the facts
/// they shared with it. Only the person.
pub async fn handle_undo_tool(
    axum::extract::State(state): axum::extract::State<crate::state::SharedState>,
    headers: axum::http::HeaderMap,
    peer: Peer,
    axum::extract::Query(query): axum::extract::Query<UndoQuery>,
    axum::Json(req): axum::Json<wenlan_types::ai_memory_import::AiMemoryToolRequest>,
) -> Result<axum::Json<wenlan_types::ai_memory_import::AiMemoryToolUndo>, crate::error::ServerError>
{
    require_undo_answer(&headers, peer, query)?;
    let tool = named_tool(&req.tool)?;
    let db = open_db(&state).await?;
    if let Some(record) = db.ai_memory_import().await? {
        ensure_compatible(&db, &record)
            .await
            .map_err(crate::error::ServerError::ValidationError)?;
    }
    let Some(taken_back) = db.undo_ai_memory_tool(tool).await? else {
        return Err(not_on(&db).await?);
    };
    crate::ai_memory_session::end();
    let import = match db.ai_memory_import().await? {
        Some(record) => Some(summary_now(&db, &record).await?),
        None => None,
    };
    if taken_back > 0 {
        pass_in_background(state, db).await;
    }
    Ok(axum::Json(
        wenlan_types::ai_memory_import::AiMemoryToolUndo {
            tool: tool.as_str().into(),
            taken_back,
            import,
        },
    ))
}

/// POST /api/import/ai-memory/follow-tool
///
/// Follow a tool the person stopped following again, and read it now in the
/// background. Only the person.
pub async fn handle_follow_tool(
    axum::extract::State(state): axum::extract::State<crate::state::SharedState>,
    headers: axum::http::HeaderMap,
    axum::Json(req): axum::Json<wenlan_types::ai_memory_import::AiMemoryToolRequest>,
) -> Result<
    axum::Json<wenlan_types::ai_memory_import::AiMemoryImportSummary>,
    crate::error::ServerError,
> {
    require_person(&headers)?;
    let tool = named_tool(&req.tool)?;
    let db = open_db(&state).await?;
    if let Some(record) = db.ai_memory_import().await? {
        ensure_compatible(&db, &record)
            .await
            .map_err(crate::error::ServerError::ValidationError)?;
    }
    let Some(record) = db.follow_ai_memory_tool_again(tool).await? else {
        return Err(not_on(&db).await?);
    };
    let answer = summary_now(&db, &record).await?;
    pass_in_background(state, db).await;
    Ok(axum::Json(answer))
}

#[cfg(test)]
#[path = "ai_memory_import_test.rs"]
mod tests;
