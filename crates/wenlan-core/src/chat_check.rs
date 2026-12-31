// SPDX-License-Identifier: Apache-2.0
//! The in-chat check (UX-CHAT-1/2/6).
//!
//! Two passes, both daemon-side so every AI tool gets the same answer:
//!
//! - [`check_against_decisions`] (Stop hook, MCP `check_reply`): does the AI's latest
//!   reply go against something decided earlier? Each hit becomes a reminder
//!   with the decided statement, its date and an openable source, logged as a
//!   `chat.reminder` history entry. At most [`CHAT_REMINDER_DAILY_CAP`] per
//!   local day, counted from that log.
//! - [`decision_context`] (UserPromptSubmit hook): the past decisions a prompt
//!   touches, handed to the AI before it answers.
//! - [`fact_context`] (the same UserPromptSubmit call, UX-MEM-8): the
//!   remembered facts of the project's Space that bear on the prompt, found
//!   with recall's own ranking. Unlike decisions these are not behind the
//!   in-chat check's switch.
//!
//! The comparison is the decision comparison the background resolution
//! already uses (`contradiction::fields_may_contradict` on decision fields),
//! reached through `contradiction::statement_contradicts_decision`. It is
//! deterministic and needs no model, so it fits the one-second budget.

use crate::contradiction::{decision_terms, statement_contradicts_decision, DecisionConflict};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::read_scope::ReadScope;
use crate::tuning::SearchScoringConfig;
use chrono::{DateTime, Local, TimeZone, Utc};
use std::collections::{HashMap, HashSet};
use wenlan_types::chat_check::{
    memory_link, page_link, ChatCheckResponse, ChatCheckSkipped, ChatReminder, DecisionSource,
    PastDecision, RememberedFact, SourcePageRef, CHAT_REMINDER_DAILY_CAP, CHAT_REMINDER_OP,
};
use wenlan_types::saved_from::{saved_from_another_tool, SAVED_FROM_NOTE};
use wenlan_types::{MemoryItem, SearchResult};

/// The work of one check must finish within this, or the route answers
/// empty (`skipped: timeout`). It is under one second so the answer, framing
/// included, reaches a hook that waits one second.
pub const CHECK_BUDGET: std::time::Duration = std::time::Duration::from_millis(800);
/// Decision memories read per check (newest first).
const DECISION_SCAN_LIMIT: usize = 300;
/// Characters of a reply that are read.
const REPLY_CHAR_LIMIT: usize = 20_000;
/// Decisions handed to the AI for one prompt.
const CONTEXT_LIMIT: usize = 3;
const DECIDED_CHAR_LIMIT: usize = 240;

/// Unix seconds of the start of the local day holding `now`.
pub fn local_day_start(now: DateTime<Local>) -> i64 {
    let midnight = now
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .expect("midnight exists");
    Local
        .from_local_datetime(&midnight)
        .earliest()
        .map(|t| t.timestamp())
        .unwrap_or_else(|| now.timestamp() - 86_400)
}

/// Sentences of a reply, outside fenced code, with list markers stripped.
pub fn split_sentences(text: &str) -> Vec<String> {
    let text: String = text.chars().take(REPLY_CHAR_LIMIT).collect();
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let line = trimmed
            .trim_start_matches(['-', '*', '+', '>', '#'])
            .trim_start();
        let mut current = String::new();
        for c in line.chars() {
            current.push(c);
            if matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | ';' | '；') {
                push_sentence(&mut out, &mut current);
            }
        }
        push_sentence(&mut out, &mut current);
    }
    out
}

fn push_sentence(out: &mut Vec<String>, current: &mut String) {
    let sentence = current.trim();
    let letters = sentence.chars().filter(|c| c.is_alphanumeric()).count();
    if letters >= 3 || (letters >= 2 && has_cjk(sentence)) {
        out.push(sentence.to_string());
    }
    current.clear();
}

fn has_cjk(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF))
}

fn cut(text: &str, limit: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The local date a decision was made: its structured `date` when that is a
/// `YYYY-MM-DD` date, else the day the memory was last written.
fn decided_on(memory: &MemoryItem) -> String {
    let explicit = memory
        .structured_fields
        .as_deref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .and_then(|fields| {
            fields
                .get("date")
                .and_then(|d| d.as_str())
                .map(str::to_string)
        })
        .and_then(|date| {
            let head: String = date.chars().take(10).collect();
            chrono::NaiveDate::parse_from_str(&head, "%Y-%m-%d")
                .ok()
                .map(|d| d.format("%Y-%m-%d").to_string())
        });
    explicit.unwrap_or_else(|| {
        Local
            .timestamp_opt(memory.last_modified, 0)
            .single()
            .map(|t| t.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "unknown".to_string())
    })
}

fn decided_text(memory: &MemoryItem) -> String {
    let text = if memory.content.trim().is_empty() {
        memory.title.as_str()
    } else {
        memory.content.as_str()
    };
    cut(
        &text.split_whitespace().collect::<Vec<_>>().join(" "),
        DECIDED_CHAR_LIMIT,
    )
}

/// The openable source: the newest page in scope that cites the memory, else
/// the memory itself.
async fn decision_source(
    db: &MemoryDB,
    memory: &MemoryItem,
    scope: &ReadScope,
) -> Result<DecisionSource, WenlanError> {
    let mut pages: Vec<_> = db
        .get_pages_for_memory(&memory.source_id)
        .await?
        .into_iter()
        .filter(|page| page.status == "active" && scope.matches(page.space.as_deref()))
        .collect();
    pages.sort_by(|a, b| b.last_modified.cmp(&a.last_modified));
    let page = pages.into_iter().next().map(|page| SourcePageRef {
        page_id: page.id,
        version: page.version,
        title: page.title,
    });
    let link = page
        .as_ref()
        .map(|p| page_link(&p.page_id))
        .unwrap_or_else(|| memory_link(&memory.source_id));
    Ok(DecisionSource {
        memory_id: memory.source_id.clone(),
        memory_version: memory.version,
        page,
        link,
        saved_by: memory.source_agent.clone(),
    })
}

/// The one line the person sees.
pub fn reminder_text(decided: &str, decided_on: &str, link: &str) -> String {
    if has_cjk(decided) {
        format!("之前的決定（{decided_on}）：{decided} {link}")
    } else {
        format!("Earlier decision ({decided_on}): {decided} {link}")
    }
}

async fn decisions_in_scope(
    db: &MemoryDB,
    scope: &ReadScope,
) -> Result<Vec<MemoryItem>, WenlanError> {
    db.list_memories_for_context(
        scope,
        Some("decision"),
        Some(true),
        None,
        DECISION_SCAN_LIMIT,
    )
    .await
}

/// A reminder found but not yet logged.
struct Found {
    memory: MemoryItem,
    sentence: String,
    conflict: DecisionConflict,
}

/// Check `reply` against the decisions in `scope` and log what is handed out.
/// `now` decides the local day for the cap.
pub async fn check_against_decisions(
    db: &MemoryDB,
    reply: &str,
    session: Option<&str>,
    scope: &ReadScope,
    now: DateTime<Local>,
) -> Result<ChatCheckResponse, WenlanError> {
    let sentences = split_sentences(reply);
    if sentences.is_empty() {
        return Ok(ChatCheckResponse {
            skipped: Some(ChatCheckSkipped::Empty),
            remaining_today: remaining(db, now).await?,
            ..Default::default()
        });
    }
    let day_start = local_day_start(now);
    let used = db.count_chat_reminders_since(day_start).await?;
    if used >= CHAT_REMINDER_DAILY_CAP {
        return Ok(ChatCheckResponse {
            skipped: Some(ChatCheckSkipped::DailyCap),
            ..Default::default()
        });
    }
    let budget = (CHAT_REMINDER_DAILY_CAP - used) as usize;
    let already = match session {
        Some(session) => {
            db.chat_reminder_targets_since(day_start, Some(session))
                .await?
        }
        None => HashSet::new(),
    };

    let mut found: Vec<Found> = Vec::new();
    for memory in decisions_in_scope(db, scope).await? {
        if found.len() >= budget {
            break;
        }
        if already.contains(&memory.source_id) {
            continue;
        }
        let terms = decision_terms(memory.structured_fields.as_deref(), &memory.content);
        if terms.chosen.is_empty() && terms.rejected.is_empty() {
            continue;
        }
        let hit = sentences.iter().find_map(|sentence| {
            statement_contradicts_decision(&terms, sentence).map(|c| (sentence.clone(), c))
        });
        if let Some((sentence, conflict)) = hit {
            found.push(Found {
                memory,
                sentence,
                conflict,
            });
        }
    }

    let mut reminders = Vec::new();
    for hit in found {
        let decided = decided_text(&hit.memory);
        let on = decided_on(&hit.memory);
        let source = decision_source(db, &hit.memory, scope).await?;
        let text = reminder_text(&decided, &on, &source.link);
        let reply_excerpt = cut(&hit.sentence, DECIDED_CHAR_LIMIT);
        let option = hit.conflict.option().to_string();
        let conflict = match hit.conflict {
            DecisionConflict::AdoptsRejected { .. } => "adopts_rejected",
            DecisionConflict::DropsChosen { .. } => "drops_chosen",
        };
        let data = serde_json::json!({
            "decided": decided,
            "decided_on": on,
            "reply_excerpt": reply_excerpt,
            "option": option,
            "conflict": conflict,
            "source": source,
        });
        let ts = now.timestamp();
        let target_id = hit.memory.source_id.clone();
        let version = hit.memory.version;
        let entry_text = text.clone();
        let (seq, _) = db
            .append_chat_reminder(ts, session, "memory", &target_id, |seq| {
                reminder_history_entry(ReminderEntry {
                    seq,
                    at: now.with_timezone(&Utc),
                    session,
                    target_id: &target_id,
                    version,
                    text: &entry_text,
                    data,
                })
            })
            .await?;
        reminders.push(ChatReminder {
            seq,
            text,
            decided,
            decided_on: on,
            reply_excerpt,
            option,
            source,
        });
    }
    let remaining_today = CHAT_REMINDER_DAILY_CAP.saturating_sub(used + reminders.len() as u32);
    Ok(ChatCheckResponse {
        reminders,
        skipped: None,
        remaining_today,
    })
}

async fn remaining(db: &MemoryDB, now: DateTime<Local>) -> Result<u32, WenlanError> {
    let used = db.count_chat_reminders_since(local_day_start(now)).await?;
    Ok(CHAT_REMINDER_DAILY_CAP.saturating_sub(used))
}

/// Inputs of one `chat.reminder` history entry.
pub struct ReminderEntry<'a> {
    pub seq: i64,
    pub at: DateTime<Utc>,
    pub session: Option<&'a str>,
    pub target_id: &'a str,
    pub version: i64,
    pub text: &'a str,
    pub data: serde_json::Value,
}

/// A `chat.reminder` entry in the history format of the migration spec
/// (section 4): `{seq, ts, tx, actor, op, target, version, why, text, data,
/// crc}`. `crc` is the CRC-32 of the entry serialized without it.
pub fn reminder_history_entry(entry: ReminderEntry<'_>) -> serde_json::Value {
    let agent = entry
        .session
        .and_then(|s| s.split_once(':'))
        .map(|(tool, _)| tool.to_string());
    let mut value = serde_json::json!({
        "seq": entry.seq,
        "ts": entry.at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "tx": format!("tx_{}", uuid::Uuid::new_v4().simple()),
        "actor": {
            "kind": "system",
            "name": "wenlan",
            "agent": agent,
            "session": entry.session,
        },
        "op": CHAT_REMINDER_OP,
        "target": {"type": "memory", "id": entry.target_id},
        "version": entry.version,
        "why": "the reply goes against an earlier decision",
        "text": entry.text,
        "data": entry.data,
    });
    let crc = crc32(value.to_string().as_bytes());
    value["crc"] = serde_json::Value::String(format!("{crc:08x}"));
    value
}

/// CRC-32 (IEEE 802.3), as the history format uses per entry.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "this", "that", "from", "into", "should", "would", "could",
    "what", "when", "where", "which", "how", "why", "are", "was", "were", "have", "has", "will",
    "can", "you", "your", "our", "use", "using", "let", "lets", "let's", "make", "about", "not",
    "but", "all", "any", "now", "then", "there", "here", "just", "also", "please", "want", "need",
];

/// The words of `text` that carry its meaning, and pairs of CJK characters.
pub(crate) fn tokens(text: &str) -> HashSet<String> {
    let lower = text.to_lowercase();
    let mut out = HashSet::new();
    let mut word = String::new();
    let mut cjk_run: Vec<char> = Vec::new();
    let flush_word = |word: &mut String, out: &mut HashSet<String>| {
        if word.chars().count() >= 3 && !STOPWORDS.contains(&word.as_str()) {
            out.insert(std::mem::take(word));
        } else {
            word.clear();
        }
    };
    let flush_cjk = |run: &mut Vec<char>, out: &mut HashSet<String>| {
        for pair in run.windows(2) {
            out.insert(pair.iter().collect());
        }
        run.clear();
    };
    for c in lower.chars() {
        if matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF) {
            flush_word(&mut word, &mut out);
            cjk_run.push(c);
        } else if c.is_alphanumeric() {
            flush_cjk(&mut cjk_run, &mut out);
            word.push(c);
        } else {
            flush_word(&mut word, &mut out);
            flush_cjk(&mut cjk_run, &mut out);
        }
    }
    flush_word(&mut word, &mut out);
    flush_cjk(&mut cjk_run, &mut out);
    out
}

/// The past decisions `prompt` touches, most relevant first.
pub async fn decision_context(
    db: &MemoryDB,
    prompt: &str,
    scope: &ReadScope,
) -> Result<Vec<PastDecision>, WenlanError> {
    let prompt_tokens = tokens(prompt);
    if prompt_tokens.is_empty() {
        return Ok(Vec::new());
    }
    let mut scored: Vec<(usize, MemoryItem)> = Vec::new();
    for memory in decisions_in_scope(db, scope).await? {
        let terms = decision_terms(memory.structured_fields.as_deref(), &memory.content);
        let mut decision_tokens = tokens(&memory.content);
        if let Some(context) = &terms.context {
            decision_tokens.extend(tokens(context));
        }
        let shared = decision_tokens.intersection(&prompt_tokens).count();
        let names_option = terms
            .chosen
            .iter()
            .chain(terms.rejected.iter())
            .any(|option| {
                let option_tokens = tokens(option);
                !option_tokens.is_empty() && option_tokens.is_subset(&prompt_tokens)
            });
        let score = shared + if names_option { 2 } else { 0 };
        if score >= 2 {
            scored.push((score, memory));
        }
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.last_modified.cmp(&a.1.last_modified))
    });
    let mut out = Vec::new();
    for (_, memory) in scored.into_iter().take(CONTEXT_LIMIT) {
        out.push(PastDecision {
            decided: decided_text(&memory),
            decided_on: decided_on(&memory),
            source: decision_source(db, &memory, scope).await?,
        });
    }
    Ok(out)
}

/// How closely a remembered fact must match the prompt to be handed out
/// with it (UX-MEM-8): both bars must pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FactFloor {
    /// recall's own score for the hit (`SearchResult::score`, normalized by
    /// `search_memory`) is at least this.
    pub score: f32,
    /// The fact and the prompt share at least this many content words
    /// (the words [`decision_context`] compares).
    pub shared_words: usize,
}

/// The bar a fact must pass to come with a prompt, and how many may come, in a
/// Space of fewer than [`NEAR_BAR_FROM`] memories (or with no search model).
/// Set from a measurement on a copy of the maintainer's real library
/// (2026-12-11, 40 of his own prompts in 4 Spaces, every recall hit
/// labelled): sending recall's top 10 was 0.08 precise (about 950 tokens a
/// prompt); a score or a word bar alone never passed 0.17, because recall's
/// score follows the Space's size (a 9-memory Space scores every memory
/// 0.26-0.50 for any prompt). Both bars together, at most 2, was the most
/// precise (0.67, about 8 tokens a prompt on average; 9 prompts in 10 get
/// nothing). Kept strict on purpose: a wrong fact in every prompt costs more
/// than a missed one, which a tool can still find with recall.
/// Checked again when recall began weighing words by rarity (2026-12-24, 400
/// real prompts, the same hits before and after): 30 prompts got 41 facts
/// before and 27 got 38 after, 36 of them the same, so the bar stayed.
/// The bar is an absolute score, so the reminder keeps the scoring it was
/// measured with ([`reminder_scoring`]) when search changes its own.
pub const FACT_FLOOR: FactFloor = FactFloor {
    score: 0.15,
    shared_words: 3,
};
/// Memories a Space needs before [`NEAR_BAR`] is used: in a smaller one no
/// word is rare enough to tell.
const NEAR_BAR_FROM: usize = 30;

/// The bar in every larger Space. Three shared words are easy to reach with
/// common ones and hard with rare ones, so [`FACT_FLOOR`] missed most needed
/// facts. Here one rare name counts as much as several common words, and the
/// meaning must be close too.
///
/// Measured 2026-12-26 on a copy of the maintainer's library, 740 prompts (400
/// real), every fact judged needed / not needed / wrong or outdated:
/// [`FACT_FLOOR`] handed out 17 / 53 / 0, this 48 / 179 / 2. On the half of
/// the prompts it was not chosen on: 7 / 29 / 0 and 22 / 102 / 2. Reading
/// search's first 20 or 30 instead of 10 added only facts nobody needed.
struct NearBar {
    /// As [`FactFloor::score`].
    score: f32,
    /// Sum over the shared words of ln(memories / memories holding the word).
    rarity: f64,
    /// Cosine closeness of the memory's nearest part to the prompt.
    closeness: f64,
}

const NEAR_BAR: NearBar = NearBar {
    score: 0.08,
    rarity: 6.0,
    closeness: 0.55,
};

/// The most facts handed out with one prompt (see [`FACT_FLOOR`]).
pub const FACTS_PER_PROMPT: usize = 2;
/// Hits read from recall's ranking before the fact bar is applied: recall's
/// own default limit (`SearchMemoryRequest::limit` default, and MCP `recall`'s
/// `limit.unwrap_or(10)`), or the most facts asked for when that is more.
const RECALL_DEFAULT_LIMIT: usize = 10;

/// The settings [`FACT_FLOOR`] was measured with that search has since changed:
/// place constant 60, and settled memories aging 1% a day. With place constant 10
/// every hit below the first place scores lower, and no bar kept as many useful facts (2026-12-24,
/// the same 400 prompts). Any other change to search still moves these scores.
fn reminder_scoring() -> SearchScoringConfig {
    SearchScoringConfig {
        confirmation_boost: 2.5,
        rrf_k: 60.0,
        settled_aging: 0.01,
        ..Default::default()
    }
}

/// A word without the common English endings ing, ed, es, s and e, so "rule",
/// "rules" and "ruled" are one word. Other scripts and words with digits stay as they are.
fn stem(word: &str) -> String {
    if !word.bytes().all(|b| b.is_ascii_lowercase()) {
        return word.to_string();
    }
    let mut stem = word;
    if !word.ends_with("ss") {
        let ending = ["ing", "ed", "es", "s"]
            .into_iter()
            .find(|ending| word.len() >= ending.len() + 3 && word.ends_with(ending));
        stem = &word[..word.len() - ending.map_or(0, str::len)];
    }
    let bytes = stem.as_bytes();
    let doubled = |b: &[u8]| b[b.len() - 1] == b[b.len() - 2] && !b"ls".contains(&b[b.len() - 1]);
    if stem.len() > 3 && doubled(bytes) {
        stem = &stem[..stem.len() - 1];
    }
    if stem.len() > 3 {
        stem = stem.strip_suffix('e').unwrap_or(stem);
    }
    stem.to_string()
}

/// The words [`stem`] brings back to `stem`, to look them up in the word index.
pub(crate) fn word_forms(stem: &str) -> Vec<String> {
    let mut bases = ["", "e", "ee"].map(|end| format!("{stem}{end}")).to_vec();
    if let Some(last) = stem.chars().last().filter(|c| !"ls".contains(*c)) {
        bases.push(format!("{stem}{last}"));
    }
    bases
        .iter()
        .flat_map(|base| ["", "s", "es", "ed", "ing"].map(|ending| format!("{base}{ending}")))
        .filter(|form| self::stem(form) == stem)
        .collect()
}

fn stems(text: &str) -> HashSet<String> {
    tokens(text).iter().map(|word| stem(word)).collect()
}

/// The words a hit shares with the prompt, without their endings. Longest
/// first: those are the rarer ones, so the fewest have to be counted.
fn shared_stems(prompt: &HashSet<String>, hit: &SearchResult) -> Vec<String> {
    let mut words = stems(&hit.content);
    words.extend(stems(&hit.title));
    let mut shared: Vec<String> = words.intersection(prompt).cloned().collect();
    shared.sort_by_key(|word| (std::cmp::Reverse(word.chars().count()), word.clone()));
    shared
}

/// How long the words of one prompt may be counted. A long prompt can share
/// hundreds with a memory; one not counted in time weighs nothing, so a fact
/// may stay out, and those already picked still come.
const WORD_COUNT_TIME: std::time::Duration = std::time::Duration::from_millis(250);

/// The hits that pass [`NEAR_BAR`], in recall's order, one per memory, at most
/// `max`. `None` when it can't be used: a small Space, or no search model.
async fn pick_near_facts<'a>(
    db: &MemoryDB,
    prompt: &str,
    scope: &ReadScope,
    hits: &'a [SearchResult],
    max: usize,
) -> Result<Option<Vec<&'a SearchResult>>, WenlanError> {
    let memories = db.memories_holding(scope, None).await?;
    if memories < NEAR_BAR_FROM {
        return Ok(None);
    }
    let mut seen = HashSet::new();
    let hits: Vec<&SearchResult> = hits
        .iter()
        .filter(|hit| hit.source == "memory" && !hit.is_archived)
        .filter(|hit| hit.score.is_finite() && hit.score >= NEAR_BAR.score)
        .filter(|hit| seen.insert(hit.source_id.as_str()))
        .collect();
    let ids: Vec<&str> = hits.iter().map(|hit| hit.source_id.as_str()).collect();
    let Some(closeness) = db.fact_closeness(prompt, &ids).await? else {
        return Ok(None);
    };
    let prompt_stems = stems(prompt);
    let started = std::time::Instant::now();
    let mut rarity: HashMap<String, f64> = HashMap::new();
    let mut picked = Vec::new();
    for hit in hits {
        if picked.len() == max {
            break;
        }
        let close = closeness.get(&hit.source_id);
        if !close.is_some_and(|close| *close >= NEAR_BAR.closeness) {
            continue;
        }
        let mut sum = 0.0;
        for word in shared_stems(&prompt_stems, hit) {
            if sum >= NEAR_BAR.rarity {
                break;
            }
            if !rarity.contains_key(&word) {
                if started.elapsed() >= WORD_COUNT_TIME {
                    continue;
                }
                let holding = db.memories_holding(scope, Some(&word)).await?;
                rarity.insert(word.clone(), word_rarity(memories, holding));
            }
            sum += rarity[&word];
        }
        if sum >= NEAR_BAR.rarity {
            picked.push(hit);
        }
    }
    Ok(Some(picked))
}

/// `holding` is 0 when the index can't find a word the memory does hold (an
/// English name written against Chinese text): nothing says that it is rare.
fn word_rarity(memories: usize, holding: usize) -> f64 {
    if holding == 0 {
        return 0.0;
    }
    (memories as f64 / holding as f64).ln().max(0.0)
}

/// A fact's text for the prompt: one too long to show whole starts at the
/// sentence that shares the most words with it, so the point is not cut off.
fn fact_text(memory: &MemoryItem, prompt: &str) -> String {
    let whole = decided_text(memory);
    let content = memory.content.trim();
    let one_spaced = content
        .split_whitespace()
        .map(|word| word.chars().count() + 1);
    if one_spaced.sum::<usize>() <= DECIDED_CHAR_LIMIT + 1 {
        return whole;
    }
    let prompt = stems(prompt);
    let starts = sentence_starts(content);
    let mut best = (0, 0);
    for (at, start) in starts.iter().enumerate() {
        let end = starts.get(at + 1).copied().unwrap_or(content.len());
        let shared = stems(&content[*start..end]).intersection(&prompt).count();
        if shared > best.0 {
            best = (shared, *start);
        }
    }
    if best.1 == 0 {
        return whole;
    }
    let rest: Vec<&str> = content[best.1..].split_whitespace().collect();
    cut(&format!("… {}", rest.join(" ")), DECIDED_CHAR_LIMIT)
}

/// Where the lines and sentences of `text` start. A dot inside a version, an
/// address or a file name ends nothing.
fn sentence_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    let mut before = ' ';
    for (at, c) in text.char_indices() {
        let next = at + c.len_utf8();
        let ends = matches!(c, '\n' | '。' | '！' | '？')
            || (c.is_whitespace() && matches!(before, '.' | '!' | '?'));
        if ends && next < text.len() {
            starts.push(next);
        }
        before = c;
    }
    starts
}

/// The hits of recall's ranking that pass `floor`, best first, at most `max`,
/// one per memory. Only memory rows that are current count: a page row or an
/// archived (replaced) memory is never a fact to hand out, as in recall. A
/// remembered decision is a fact like any other, as in recall: with the Beta
/// in-chat check off it still comes, under the facts, not as a reminder.
pub fn pick_facts<'a>(
    prompt: &str,
    hits: &'a [SearchResult],
    floor: FactFloor,
    max: usize,
) -> Vec<&'a SearchResult> {
    let prompt_tokens = tokens(prompt);
    let mut seen = HashSet::new();
    hits.iter()
        .filter(|hit| hit.source == "memory" && !hit.is_archived)
        .filter(|hit| hit.score.is_finite() && hit.score >= floor.score)
        .filter(|hit| {
            let mut words = tokens(&hit.content);
            words.extend(tokens(&hit.title));
            words.intersection(&prompt_tokens).count() >= floor.shared_words
        })
        .filter(|hit| seen.insert(hit.source_id.clone()))
        .take(max)
        .collect()
}

/// The remembered facts `prompt` bears on, most relevant first (UX-MEM-8).
///
/// Ranked by recall's own search (`MemoryDB::search_memory`, which already
/// leaves out held, forgotten, pending and superseded memories) in `scope`,
/// then cut by [`NEAR_BAR`], or by `floor` where that can't be used, and
/// `max`: the daemon passes [`FACT_FLOOR`] and
/// [`FACTS_PER_PROMPT`]; a test of the plumbing may pass a looser bar, since
/// recall's score in a tiny test library is far below one measured on a real
/// library. Facts come only when
/// `scope` is one Space: with no Space (or only the unsorted memories) the
/// project is unknown, and such facts are kept out of project work rather
/// than guessed (UX-MEM-6). `leave_out` names memories already handed out in
/// the same answer (the decisions), so nothing is given twice.
pub async fn fact_context(
    db: &MemoryDB,
    prompt: &str,
    scope: &ReadScope,
    leave_out: &HashSet<String>,
    floor: FactFloor,
    max: usize,
) -> Result<Vec<RememberedFact>, WenlanError> {
    if !matches!(scope, ReadScope::Space(_)) || prompt.trim().is_empty() {
        return Ok(Vec::new());
    }
    let hits = db
        .search_memory(
            prompt,
            RECALL_DEFAULT_LIMIT.max(max),
            None,
            scope,
            None,
            None,
            None,
            Some(&reminder_scoring()),
        )
        .await?;
    let ids: Vec<String> = hits.iter().map(|hit| hit.source_id.clone()).collect();
    // What the person only asked is nothing Wenlan remembers as so (UX-FIND-11).
    let open = db.open_questions_among(&ids).await?;
    let hits: Vec<SearchResult> = hits
        .into_iter()
        .filter(|hit| !leave_out.contains(&hit.source_id) && !open.contains(&hit.source_id))
        .collect();
    let picked = match pick_near_facts(db, prompt, scope, &hits, max).await {
        Ok(Some(picked)) => picked,
        Ok(None) => pick_facts(prompt, &hits, floor, max),
        // The prompt still gets its decisions.
        Err(e) => {
            log::warn!("[chat_check] facts for the prompt left out: {e}");
            Vec::new()
        }
    };
    let picked: Vec<String> = picked
        .into_iter()
        .map(|hit| hit.source_id.clone())
        .collect();
    // The whole memory, read again in the same scope, for its full text and
    // version; one the scope does not hold is not handed out.
    let memories = db.get_memories_by_source_ids_scoped(&picked, scope).await?;
    let mut out = Vec::new();
    for id in &picked {
        let Some(memory) = memories.iter().find(|m| &m.source_id == id) else {
            continue;
        };
        out.push(RememberedFact {
            fact: fact_text(memory, prompt),
            source: decision_source(db, memory, scope).await?,
        });
    }
    Ok(out)
}

/// The context block the UserPromptSubmit hook hands the AI: the past
/// decisions, then the remembered facts. Empty when there are neither. What
/// another AI tool than `caller` saved carries that tool's name, for the credit
/// the answer gives (UX-CHAT-36).
pub fn context_block(
    decisions: &[PastDecision],
    facts: &[RememberedFact],
    caller: Option<&str>,
) -> String {
    let mut out = String::new();
    let mut credited = false;
    let mut credit = |source: &DecisionSource| {
        let tool =
            caller.and_then(|caller| saved_from_another_tool(source.saved_by.as_deref(), caller));
        credited |= tool.is_some();
        tool.map(|tool| format!(" [saved from {tool}]"))
            .unwrap_or_default()
    };
    if !decisions.is_empty() {
        out.push_str(
            "Past decisions in Wenlan that bear on this (check before contradicting them):\n",
        );
        for decision in decisions {
            out.push_str(&format!(
                "- {}: {} ({}){}\n",
                decision.decided_on,
                decision.decided,
                decision.source.link,
                credit(&decision.source)
            ));
        }
    }
    if !facts.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str("Wenlan remembers (from your earlier work):\n");
        for fact in facts {
            out.push_str(&format!(
                "- {} ({}){}\n",
                fact.fact,
                fact.source.link,
                credit(&fact.source)
            ));
        }
    }
    if credited {
        out.push_str(&format!("About [saved from ...]: {SAVED_FROM_NOTE}\n"));
    }
    out
}

#[cfg(test)]
#[path = "chat_check_test.rs"]
mod tests;
