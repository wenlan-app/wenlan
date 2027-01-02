// SPDX-License-Identifier: Apache-2.0
//! API response types for all HTTP endpoints.

use crate::entities::{Entity, EntitySearchResult};
use crate::memory::{IndexedFileInfo, MemoryItem, MemoryStats, SearchResult};
use crate::pages::Page;
use crate::repair::RepairDigest;
use crate::{Space, WriteOutcome, WriteSpaceSource};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What a request that failed because the disk is full answers, whatever the
/// database or a file said about it. Holds no submitted text or path.
pub const DISK_FULL: &str =
    "This computer's disk is full, so Wenlan could not finish this. Free some space, then try again.";

/// What a request that failed because the pages folder takes no new file
/// answers. Holds no submitted text or path.
pub const PAGES_FOLDER_LOCKED: &str =
    "Wenlan may not write in its pages folder, so it could not finish this. Give your user account write access to that folder, then try again. `wenlan doctor` names the folder.";

/// What a request that failed because the library's own files may not be
/// changed answers. Holds no submitted text or path.
pub const LIBRARY_LOCKED: &str =
    "Wenlan may not write in its own library, so it could not finish this. Its files may belong to another account, as after `sudo wenlan`: make them your account's again, then run `wenlan stop` and `wenlan start`. `wenlan doctor` names the folder.";

/// Whether a failure, in SQLite's own words, is [`LIBRARY_LOCKED`].
pub fn library_is_locked(failure: &str) -> bool {
    failure.contains("attempt to write a readonly database")
}

/// Whether a failure's message is a fixed sentence of Wenlan's that says what
/// is wrong with this computer and what to do.
pub fn says_what_to_fix(message: &str) -> bool {
    [DISK_FULL, PAGES_FOLDER_LOCKED, LIBRARY_LOCKED].contains(&message)
}

/// Whether a refusal in JSON has Wenlan's own shape: a machine reason, or an
/// error that says something. Many servers answer with a bare "Not Found" or
/// "Unauthorized", and that does not say who spoke.
pub fn refused_as_wenlan(refusal: &serde_json::Value) -> bool {
    let said = |key: &str| refusal.get(key).and_then(serde_json::Value::as_str);
    said("reason").is_some()
        || said("error").is_some_and(|error| {
            let anyones = error.split_whitespace().count() < 3
                || ["route not found", "method not allowed"]
                    .iter()
                    .any(|words| error.eq_ignore_ascii_case(words));
            error.contains('_') || !anyones
        })
}

/// Whether a health answer is Wenlan's: every Wenlan says there whether its
/// library is open.
pub fn health_is_wenlans(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .is_ok_and(|health| health.get("db_initialized").is_some())
}

// ===== Memory CRUD =====

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NearDuplicate {
    pub source_id: String,
    pub similarity: f64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StoreMemoryResponse {
    pub source_id: String,
    pub chunks_created: usize,
    /// Memory type at the moment of persistence. If caller did not supply
    /// one and enrichment is pending, this is a placeholder (`"fact"`) —
    /// check `enrichment` field to know whether to expect it to change.
    pub memory_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Schema-validation issues — actionable by the agent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub near_duplicate: Option<NearDuplicate>,
    /// True when the write was staged for human review instead of taking effect.
    /// Only a store carrying `supersedes` from an agent whose `trust_level` is not
    /// `"full"` stages. `source_id` is the staged revision's id, and it is what
    /// `POST /api/memory/revision/{id}/accept` takes.
    #[serde(default, skip_serializing_if = "is_false")]
    pub gated: bool,
    /// How structured fields were populated. "agent" | "llm" | "none" | "unknown" (forward-compat default).
    #[serde(default = "default_extraction_method")]
    pub extraction_method: String,
    /// Enrichment state for the memory. `"pending"` when the quiet/cooldown-
    /// gated ambient scheduler has authorized derived work remaining;
    /// `"paused"` when no source is pinned or the pinned source is unavailable;
    /// `"off"` when steeping is On demand (`background_ai_enabled` false).
    /// `"not_needed"` remains accepted as a legacy wire value from older
    /// daemons. Machine-readable — Tauri app uses this to drive
    /// polling / live-update UI, MCP callers can choose to relay state.
    /// Defaulted for backward compatibility with older clients.
    #[serde(default)]
    pub enrichment: String,
    /// Prose cue for caller agents — safe to relay to the user verbatim.
    /// Communicates that Wenlan is compiling the memory into reusable
    /// context in the background, so callers don't treat `None` enriched
    /// fields as failure. Empty when the store completed fully sync.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
    #[serde(default)]
    pub space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_source: Option<WriteSpaceSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_outcome: Option<WriteOutcome>,
    /// For a decision saved without `supersedes`: the standing decisions
    /// closest to it; for a fact, the one saved before that is much like it. The AI tool that saved it knows whether it takes the
    /// place of one, and says so by saving the same text with `supersedes`.
    /// For one saved with `supersedes`: the saved decisions and facts that may
    /// still say what it replaced, to be named the same way.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_decisions: Vec<EarlierDecision>,
    /// For a decision saved with `supersedes`: the lines of its Space's Brief
    /// that may still say what it replaced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_brief_lines: Vec<EarlierBriefLine>,
}

/// What may still give the answer a decision replaced (UX-WHO-15).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StillSaid {
    pub space: String,
    /// The new decision, and the one it took the place of.
    pub now: String,
    pub was: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memories: Vec<EarlierDecision>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brief_lines: Vec<EarlierBriefLine>,
}

/// A line of a Brief, as an AI tool is shown it to correct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarlierBriefLine {
    /// `None` for the summary of the last session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    /// The version an edit of this line names.
    pub version: i64,
    pub text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_details: bool,
}

/// A decision saved before, as an AI tool is shown it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EarlierDecision {
    pub source_id: String,
    pub content: String,
    /// Unix seconds.
    pub saved_at: i64,
    /// The Space it is filed in, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
}

fn default_extraction_method() -> String {
    "unknown".to_string()
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchMemoryResponse {
    pub results: Vec<SearchResult>,
    pub took_ms: f64,
    /// Distilled pages surfaced by the page channel during reranked search.
    /// Absent when no page rows were returned (back-compat: old daemons never
    /// set this field; old consumers that don't read it are unaffected).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplemental_pages: Option<Vec<SearchResult>>,
    /// Pages the `supplemental_pages` hits link to with `[[links]]`, each
    /// cut to its first paragraph (UX-FIND-5). Absent when there are none;
    /// older daemons never set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_pages: Option<Vec<LinkedPage>>,
    /// The search model is not loaded, so only items sharing words with the
    /// query were found, none by meaning (UX-FIND-12).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub words_only: bool,
}

/// What to tell whoever searched when `words_only` is set.
pub const WORDS_ONLY_NOTE: &str = "Wenlan's search model is not loaded, so this search only \
matched words, not meaning. Search again with other words for the same thing before deciding \
nothing is saved; if this goes on, `wenlan doctor` in a terminal shows why.";

/// A page a search hit links to: its point, not its whole text. The AI
/// tool reads the rest with `read_page` when it needs it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkedPage {
    pub id: String,
    pub title: String,
    /// The page's first paragraph.
    pub point: String,
    /// Titles of the hits that link to this page, in hit order.
    pub linked_from: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// Same meaning as a hit's `confirmed`: a person wrote, edited or
    /// confirmed it.
    pub confirmed: bool,
    /// The day it last changed, where the library is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    /// Same meaning as a hit's `waiting_for_update`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting_for_update: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ListMemoriesResponse {
    pub memories: Vec<IndexedFileInfo>,
    /// Asked for one project while a work folder gave no answer in time, so
    /// the list can be short or hold others.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folders_unread: bool,
    /// Folders the system held back, so some of it is a guess (UX-MEM-11).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held_folders: Vec<String>,
}

/// Shared wire format for any `deleted: bool` response.
///
/// Reused by `DELETE /api/documents/{source}/{source_id}` (server/ingest.rs).
/// A memory delete answers [`ForgetMemoryResponse`].
#[derive(Debug, Serialize, Deserialize)]
pub struct DeleteResponse {
    pub deleted: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ConfirmResponse {
    pub confirmed: bool,
    /// Whether a memory row actually matched the requested id. Defaulted to
    /// `true` so a newer client reads an older daemon's 200 as a real update.
    #[serde(default = "crate::requests::default_true")]
    pub updated: bool,
    /// After the one-time rule move, an AI tool's confirm of a preference
    /// leaves the memory unconfirmed and proposes it as a rule instead: the
    /// id of that plan, which the person confirms in the Wenlan app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_plan: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReclassifyMemoryResponse {
    pub source_id: String,
    pub memory_type: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MemoryStatsResponse {
    pub stats: MemoryStats,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct NurtureCardsResponse {
    pub cards: Vec<MemoryItem>,
}

// ===== General search/context =====

#[derive(Debug, Serialize, Deserialize)]
pub struct HealthResponse {
    pub status: String,
    pub db_initialized: bool,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_root_identity: Option<String>,
}

/// Cross-encoder reranker state, surfaced on `/api/status` so operators can see
/// whether an opt-in reranker is actually wired vs. silently degraded.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RerankerStatus {
    /// `WENLAN_RERANKER_ENABLED` was not `1` — no reranker requested.
    #[default]
    Disabled,
    /// Reranker initialized and wired.
    Active { model_id: String },
    /// Reranker was requested but init failed (e.g. model download error);
    /// search silently falls back to embedding+FTS ordering.
    Failed { reason: String },
}

/// Text-embedding model state, surfaced on `/api/status`. The daemon serves
/// without the model when it cannot load (first start offline, or the model
/// host unreachable): pages stay readable and writable, search is keyword
/// only, and the daemon keeps retrying the load in the background.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum EmbeddingModelStatus {
    /// Loaded. Also what an older daemon, which omits the field, means: it
    /// could not serve without the model.
    #[default]
    Ready,
    /// Not loaded yet. `reason` is the last load error, empty while the first
    /// load still runs.
    Unavailable { reason: String },
}

impl EmbeddingModelStatus {
    /// The line for a person while the model is missing, or `None` when it is
    /// loaded.
    pub fn missing_line(&self) -> Option<String> {
        let Self::Unavailable { reason } = self else {
            return None;
        };
        let why = if reason.is_empty() {
            "still loading"
        } else {
            "not loaded"
        };
        Some(format!(
            "Search model: {why}. Until then search matches words, not meaning."
        ))
    }
}

/// Background document-enrichment queue state, surfaced on `/api/status` so
/// operators can see whether folder-ingest enrichment is progressing, idle, or
/// paused on an LLM failure (waiting for a backoff retry). Mirrors the
/// [`RerankerStatus`] tagged-enum shape.
///
/// A document that used up its retries is a failed item, reported in
/// `failed` on whichever state the rest of the queue is in; it does not
/// make the queue `paused`. `failed` is absent when nothing failed, so the
/// wire is unchanged for a queue without failures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum QueueStatus {
    /// No documents are queued for enrichment (nothing pending, in-progress, or paused).
    Idle {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<QueueFailed>,
    },
    /// Documents are queued or being enriched. `pending` counts rows still to
    /// be worked.
    Active {
        pending: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<QueueFailed>,
    },
    /// At least one document is paused after an LLM failure and will be
    /// retried. `reason` is that pause's failure reason, `next_retry_at` the
    /// earliest Unix-secs retry time (the scheduler auto-resumes once it
    /// elapses — no daemon restart needed), and `pending` counts rows still to
    /// be worked.
    Paused {
        reason: String,
        pending: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_retry_at: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<QueueFailed>,
    },
}

impl QueueStatus {
    /// Nothing queued and nothing failed.
    pub const IDLE: Self = Self::Idle { failed: None };
}

impl Default for QueueStatus {
    fn default() -> Self {
        Self::IDLE
    }
}

/// Documents the queue gave up on after the retry cap. They will not be
/// retried on their own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueFailed {
    pub count: u64,
    /// The error of the most recent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Observable runtime selected for the local llama.cpp model.
///
/// This is additive to `/api/status`: older daemons omit it and deserialize as
/// `backend = "disabled"`. A GPU failure is visible through
/// `fallback_reason` even when the provider recovered and is serving on CPU.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnDeviceInferenceStatus {
    #[serde(default = "default_disabled_backend")]
    pub backend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_index: Option<usize>,
    #[serde(default)]
    pub gpu_layers: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
}

fn default_disabled_backend() -> String {
    "disabled".to_string()
}

impl Default for OnDeviceInferenceStatus {
    fn default() -> Self {
        Self {
            backend: default_disabled_backend(),
            device: None,
            device_index: None,
            gpu_layers: 0,
            fallback_reason: None,
        }
    }
}

/// Where this daemon stands on the M5 truth cutover.
///
/// The one thing a client cannot otherwise ask. Until this shipped, the durable
/// cutover generation was reachable only from the daemon's own maintenance
/// subcommand, so an app had no way to tell an enforcing daemon from a
/// pass-through one — and the M5 review action, whose whole precondition is
/// "the cutover is live", had nothing to gate itself on.
///
/// Carries no page identity, no title and no prose, which is why `/api/status`
/// keeps its `page_bearing: no` classification in the reader manifest. It
/// describes the daemon, not anything the daemon stores.
///
/// Additive on both sides of the wire, and **present only when the cutover is
/// live**. A daemon that predates the field omits it, a daemon at generation 0
/// omits it, and a daemon that could not read its own generation omits it —
/// three situations with one honest reading, which is why they share one
/// spelling. `None` is that reading: a client that cannot confirm the cutover is
/// live must behave as though it is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TruthStatus {
    /// The durable cutover generation, always `> 0` as served by this daemon —
    /// `0` means every truth adapter is pass-through, and that state is reported
    /// by omitting the whole object rather than by sending a zero.
    pub cutover_generation: i64,
    /// The newest truth-contract version this daemon serves. A client declaring
    /// a higher version is treated as legacy, so a client that reads this can
    /// declare what the daemon actually understands instead of guessing.
    pub contract_version: u32,
}

impl TruthStatus {
    /// Is fail-closed provisional enforcement live?
    ///
    /// Presence of the object is the signal; this is the redundant floor for a
    /// client holding a `TruthStatus` from somewhere that did send a zero.
    pub const fn cutover_live(&self) -> bool {
        self.cutover_generation > 0
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StatusResponse {
    pub is_running: bool,
    /// The tool Fix now would ask (`claude-code` or `codex`, or `none` when
    /// neither can be used), so the box can name it before the person
    /// presses Fix. `None` from a Wenlan before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_tool: Option<String>,
    /// With `fix_tool` `none`: an installed Codex is held back because
    /// Wenlan couldn't make sure it stays out of the person's files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fix_codex_held_back: bool,
    pub files_indexed: u64,
    pub files_total: u64,
    pub sources_connected: Vec<String>,
    /// Background document-enrichment queue state (folder-ingest). Additive:
    /// defaults to `Idle` so older daemons (which omit it) deserialize cleanly.
    #[serde(default)]
    pub queue: QueueStatus,
    /// Compile-routing queue depth (spec §3.1/§7): clusters the last routed
    /// compile left pending because no lane (cloud or healthy on-device) was
    /// available. `Active { pending }` when nonzero, `Idle` otherwise; never
    /// `Paused` (no retry/backoff concept for this gauge). Additive: defaults
    /// to `Idle` so older daemons (which omit it) deserialize cleanly.
    #[serde(default)]
    pub compile_queue: QueueStatus,
    /// Reranker on the DEEP path (`/api/memory/search` with `rerank=true`). Legacy
    /// field — for `WENLAN_RERANKER_ENABLED=1` it is the configured model, exactly as before.
    #[serde(default)]
    pub reranker: RerankerStatus,
    /// Reranker on the LIGHT paths — quick (`/api/search`) + context
    /// (`/api/context`). Populated when `WENLAN_RERANKER_MODE` is `lite`/`full`.
    /// Additive: defaults to `Disabled` so older daemons (which omit it) deserialize cleanly.
    #[serde(default)]
    pub reranker_light: RerankerStatus,
    /// Resolved reranker mode: `"off"` | `"lite"` | `"full"`. Empty string for older
    /// daemons that predate `WENLAN_RERANKER_MODE`.
    #[serde(default)]
    pub reranker_mode: String,
    /// llama.cpp runtime used by the selected on-device provider. Additive:
    /// defaults to `disabled` for older daemons and for installations without
    /// a local model.
    #[serde(default)]
    pub on_device_inference: OnDeviceInferenceStatus,
    /// Text-embedding model state. Additive: defaults to `Ready` for older
    /// daemons, which could not serve without the model.
    #[serde(default)]
    pub embedding_model: EmbeddingModelStatus,
    /// Additive daemon capabilities. Clients must negotiate against this list
    /// instead of inferring support from a version string.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// M5 truth-cutover state. Absent on daemons that predate it, which a
    /// client must read as "not live" rather than "unknown, proceed anyway".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truth: Option<TruthStatus>,
    /// Storage migration step 3: the file copy of the database the daemon
    /// keeps current, and its daily check. Absent on daemons that predate it
    /// or before its first run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_mirror: Option<FilesMirrorStatus>,
    /// The daily backup, only when the last try failed, so Settings can say
    /// so where it shows the library's folder (UX-CLI-22). Absent when the
    /// last try worked, and on daemons that predate it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_backup: Option<DailyBackupStatus>,
}

/// Why the last daily backup could not be made, and when the newest daily
/// one was taken. There only when the last try failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyBackupStatus {
    /// Unix seconds of the newest daily backup, when there is one. A copy a
    /// restore set aside is not one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_taken_at: Option<i64>,
    /// Why the last try made no backup, as `wenlan backup` shows it.
    pub failure: String,
}

/// Where the file copy of the database stands (`<data root>/files-mirror/`).
/// The database is still the truth; the copy is what it will become.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilesMirrorState {
    /// Turned off (`WENLAN_FILES_MIRROR=0`).
    Off,
    /// Not written yet, or skipped (see `note`).
    #[default]
    Waiting,
    /// Written, and the last check found the files rebuild the database.
    Ok,
    /// The last check found differences (`check-report.txt` lists them).
    Differences,
    /// The last run failed (see `note`).
    Failed,
}

/// Counts and times only, never row content.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesMirrorStatus {
    pub state: FilesMirrorState,
    /// Unix seconds when the last run started, whether or not it worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tried_at: Option<i64>,
    /// Unix seconds when the files were last written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_at: Option<i64>,
    /// How many files the last write produced.
    #[serde(default)]
    pub files: usize,
    #[serde(default)]
    pub write_ms: u64,
    /// Unix seconds of the last check (rebuild the files into a new
    /// database and compare).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_clean: Option<bool>,
    #[serde(default)]
    pub check_ms: u64,
    /// Checks run so far, and how many of them were clean.
    #[serde(default)]
    pub checks: u32,
    #[serde(default)]
    pub clean_checks: u32,
    /// Why the last run was skipped or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchResponse {
    /// At most `limit` results. The person's own memory search adds up to
    /// `limit` held memories after them, each with `on_hold` set and scored
    /// below every other result (UX-MEM-7); no other caller gets those.
    pub results: Vec<SearchResult>,
    pub took_ms: f64,
    /// Distilled pages surfaced by the shared visibility gate on `/api/search`.
    /// Absent when no page rows passed the space-scope + effective-tier gate
    /// (back-compat: old daemons never set this field; old consumers that
    /// don't read it are unaffected). Mirrors `SearchMemoryResponse`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplemental_pages: Option<Vec<SearchResult>>,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct ContextSuggestion {
    pub content: String,
    pub score: f32,
    pub source: String,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct ContextResponse {
    pub suggestions: Vec<ContextSuggestion>,
    pub took_ms: f64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct TierTokenEstimates {
    pub tier1_identity: usize,
    pub tier2_project: usize,
    pub tier3_relevant: usize,
    pub total: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProfileContext {
    pub narrative: String,
    pub identity: Vec<String>,
    pub preferences: Vec<String>,
    /// Deprecated: goal taxonomy folded into Identity by migration 45 (Phase 0).
    /// Always empty — daemon does not emit goal-typed memories. Field stays for
    /// wire backward compat; will be removed in 0.4.
    #[deprecated(
        since = "0.3.2",
        note = "Goal taxonomy folded into Identity by migration 45 (Phase 0). \
                Always empty. Will be removed in 0.4."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub goals: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct KnowledgeContext {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub relevant_memories: Vec<SearchResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub graph_context: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChatContextResponse {
    pub context: String,
    pub profile: ProfileContext,
    pub knowledge: KnowledgeContext,
    pub took_ms: f64,
    pub token_estimates: TierTokenEstimates,
}

// ===== Profile & Agents =====

#[derive(Debug, Serialize, Deserialize)]
pub struct ProfileResponse {
    pub id: String,
    pub name: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub bio: Option<String>,
    pub avatar_path: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AgentResponse {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub agent_type: String,
    pub description: Option<String>,
    pub enabled: bool,
    pub trust_level: String,
    pub last_seen_at: Option<i64>,
    pub memory_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

// ===== Knowledge graph =====

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateEntityResponse {
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_source: Option<WriteSpaceSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_outcome: Option<WriteOutcome>,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct CreateRelationResponse {
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Whether this assertion changed the graph. Absent on older daemons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrote: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AddObservationResponse {
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct CreatePageResponse {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached_to: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_source: Option<WriteSpaceSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_outcome: Option<WriteOutcome>,
    /// Every basis of the new note after the write.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub basis: Vec<crate::page_basis::BasisRef>,
    /// Every code basis of the new note after the write.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_basis: Vec<crate::code_basis::CodeBasisRef>,
    /// How the new note's `[n]` citations checked against their sources, as
    /// "N verified, N unverified, N stripped". Absent when it cited nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citations: Option<String>,
    /// Related pages the saved page could still link but does not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub link_targets: Vec<String>,
    /// The next action, in plain words for hosts with no Wenlan skill.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub next_step: String,
}

/// Result of an explicit page-title change. Does not expose page prose.
///
/// The three counts describe the other pages whose `[[links]]` pointed at the
/// page by its old title. All default to 0 so an older daemon's reply still
/// reads.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RenamePageResponse {
    pub id: String,
    pub title: String,
    pub version: i64,
    /// Pages in the same Space whose links were rewritten to the new title.
    #[serde(default)]
    pub links_updated: u32,
    /// Pages locked for review ("Ask me first") whose link update waits as a
    /// revision card instead of being applied.
    #[serde(default)]
    pub links_pending_review: u32,
    /// Pages that still link by the old title: another Space, a page Wenlan
    /// does not edit, or a page that changed while its links were updated.
    #[serde(default)]
    pub links_not_updated: u32,
}

/// The member's view of [`RenamePageResponse`]: the same fields, read back
/// with unknown fields refused, so the team server and the hosted MCP tool
/// share one closed shape.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MemberRenamePageResponse {
    pub id: String,
    pub title: String,
    pub version: i64,
    pub links_updated: u32,
    pub links_pending_review: u32,
    pub links_not_updated: u32,
}

impl From<RenamePageResponse> for MemberRenamePageResponse {
    fn from(result: RenamePageResponse) -> Self {
        Self {
            id: result.id,
            title: result.title,
            version: result.version,
            links_updated: result.links_updated,
            links_pending_review: result.links_pending_review,
            links_not_updated: result.links_not_updated,
        }
    }
}

/// Result of restoring the original archived page, without returning prose.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RestorePageResponse {
    pub id: String,
    pub title: String,
    pub version: i64,
    pub status: String,
    pub projection_status: PageProjectionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_error: Option<String>,
    /// When the restore gave the page a new title, the other pages whose
    /// `[[links]]` named its old one, counted as in [`RenamePageResponse`].
    /// All 0 for a restore under the same title, and from an older daemon.
    #[serde(default)]
    pub links_updated: u32,
    #[serde(default)]
    pub links_pending_review: u32,
    #[serde(default)]
    pub links_not_updated: u32,
}

/// What `DELETE /api/pages/{id}` and `POST /api/pages/{id}/archive` did to
/// the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageRemovalStatus {
    /// Moved to the archive with its history; `POST /api/pages/{id}/restore`
    /// brings it back.
    Archived,
    /// Removed for good with its history. Only the person can ask for this,
    /// from the app (`?permanent=true` on `DELETE`).
    Deleted,
}

/// Result of archiving or deleting a page.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PageRemovalResponse {
    pub status: PageRemovalStatus,
    /// True when the page can be brought back with
    /// `POST /api/pages/{id}/restore`.
    pub restorable: bool,
    /// The page's version after the archive, when this call archived it.
    /// `None` when the page was already archived, missing, or deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_status: Option<PageProjectionStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_error: Option<String>,
}

/// Why a page archive or delete was refused, sent as `code` in the error
/// body next to `error`. Clients switch on the code, never on the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageRemovalErrorCode {
    /// An AI tool asked to archive or delete a page that holds the person's
    /// own writing or is review-locked (403). Only the person does that.
    PageIsThePersons,
    /// Permanent delete was asked for by anything but the person in the app
    /// (403).
    PermanentDeleteNeedsPerson,
}

/// Result of `DELETE /api/memory/delete/{source_id}`. The memory is
/// forgotten, not destroyed: it leaves search, lists and pages, and
/// `POST /api/memory/restore/{source_id}` brings it back.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ForgetMemoryResponse {
    /// The memory is forgotten now (also true when it already was).
    pub deleted: bool,
    /// True when `POST /api/memory/restore/{source_id}` can bring it back.
    /// False from an older daemon, which destroyed the memory.
    #[serde(default)]
    pub restorable: bool,
    /// Names this one forgetting, for `?forgotten_version=` on the restore.
    /// `None` when the memory was already forgotten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forgotten_version: Option<i64>,
}

/// Result of `POST /api/memory/restore/{source_id}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RestoreMemoryResponse {
    /// A forgotten memory was found and put back.
    pub restored: bool,
}

/// Why `POST /api/pages/{id}/restore` refused, sent as `code` in the error
/// body next to `error` (English text) and `current_version`. Clients switch
/// on the code, never on the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestorePageErrorCode {
    /// The page moved past `expected_version` (409). Reload it first.
    PageVersionConflict,
    /// Another active page in the same Space has this title (409). Pick another.
    PageTitleTaken,
    /// The page is already active under a different title (409).
    PageNotArchived,
    /// Source and imported pages keep their original title (422).
    PageTitleFixed,
    /// Drafts and entity pages are not restored here (422).
    PageNotRestorable,
}

impl RestorePageErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PageVersionConflict => "page_version_conflict",
            Self::PageTitleTaken => "page_title_taken",
            Self::PageNotArchived => "page_not_archived",
            Self::PageTitleFixed => "page_title_fixed",
            Self::PageNotRestorable => "page_not_restorable",
        }
    }
}

/// Result of `POST /api/pages/{id}/space`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetPageSpaceResponse {
    pub page_id: String,
    /// The page's Space now; `None` when it is in no Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// The page's version now. Unchanged when the page was already there.
    pub version: i64,
    /// 1-based positions into the page's `source_memory_ids` of the sources
    /// its new Space cannot read. Positions only: a source in another Space
    /// reads exactly like one that is gone.
    #[serde(default)]
    pub unreadable_source_positions: Vec<u32>,
    pub projection_status: PageProjectionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_error: Option<String>,
}

/// Why `POST /api/pages/{id}/space` refused, sent as `code` in the error body
/// next to `error` (`"<code>: <English text>"`) and `current_version`.
/// Clients switch on the code, never on the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetPageSpaceErrorCode {
    /// The page moved past `expected_version` (409). Reload it first.
    PageSpaceVersionConflict,
    /// An active page in the target Space already has this title (409).
    PageSpaceTitleTaken,
    /// Only active ordinary notes (not drafts, source, overview or entity
    /// pages) move between Spaces (422).
    PageSpaceNotMovable,
    /// The target is not a registered Space (422).
    PageSpaceUnknown,
    /// The caller is locked to one Space; moving a page between Spaces needs
    /// an unlocked caller (403).
    PageSpaceNeedsGlobalScope,
}

impl SetPageSpaceErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PageSpaceVersionConflict => "page_space_version_conflict",
            Self::PageSpaceTitleTaken => "page_space_title_taken",
            Self::PageSpaceNotMovable => "page_space_not_movable",
            Self::PageSpaceUnknown => "page_space_unknown",
            Self::PageSpaceNeedsGlobalScope => "page_space_needs_global_scope",
        }
    }
}

/// `POST /api/memory/entities` (legacy list) and `POST /api/memory/entities/query`.
/// `total` is the number of entities matching the filter before `limit`/`offset`;
/// the legacy route sets it to `entities.len()`.
#[derive(Debug, Serialize, Deserialize)]
pub struct ListEntitiesResponse {
    pub entities: Vec<Entity>,
    #[serde(default)]
    pub total: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchEntitiesResponse {
    pub results: Vec<EntitySearchResult>,
}

/// `POST /api/memory/entities/archive` and `/restore`. `count` is the number
/// of entities the action applied to (or would apply to when `dry_run`).
/// `entity_ids` lists them, truncated to the first 1000 when larger.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityBulkResponse {
    pub count: u64,
    pub entity_ids: Vec<String>,
    pub dry_run: bool,
}

/// `POST /api/memory/entities/{id}/merge` response. `applied` is `false`
/// for a `dry_run` preview (nothing mutated) and `true` once the merge ran.
#[derive(Debug, Serialize, Deserialize)]
pub struct MergeEntityResponse {
    pub canonical_id: String,
    pub canonical_name: String,
    pub loser_id: String,
    pub loser_name: String,
    /// Distinct memories newly linked to the canonical (both link sources
    /// the merge moves). The graph hides superseded memories and pending
    /// revisions, so it can gain fewer links than this count.
    pub memory_links: u64,
    pub observations: u64,
    /// Distinct re-pointed edges newly landing on the canonical; a
    /// loser↔canonical edge is retired, not re-pointed, and is not
    /// counted.
    pub edges: u64,
    pub aliases_added: Vec<String>,
    pub applied: bool,
}

/// `POST /api/memory/entities/{id}/aliases` response.
#[derive(Debug, Serialize, Deserialize)]
pub struct EntityAliasesResponse {
    pub entity_id: String,
    pub aliases: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchPagesResponse {
    pub pages: Vec<Page>,
}

/// A browse-visible page with best-effort metadata for its live Markdown file.
#[derive(Debug, Serialize, Deserialize)]
pub struct PageInventoryEntry {
    #[serde(flatten)]
    pub page: Page,
    /// Verified navigation targets for historical citations outside the
    /// live source list. Only a full detail read can populate this field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detached_memory_ids: Vec<String>,
    /// Live Markdown path relative to the configured Wiki root, never an absolute
    /// path. `None` means no matching live file was verified. Older daemons omit
    /// this field; neither a page title nor a projection-state entry proves it.
    #[serde(default)]
    pub storage_path: Option<String>,
    /// Durable initial placement for a draft; active files use storage_path.
    #[serde(default)]
    pub folder_path: Option<String>,
    /// The bases of this note that are not `ok`; empty for most notes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub basis: Vec<crate::page_basis::BasisRef>,
    /// The code bases of this note that are not `ok`; empty for most notes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_basis: Vec<crate::code_basis::CodeBasisRef>,
    /// The page's tags: its front matter `tags:` and every `#tag` in its body,
    /// in any language, as Obsidian reads them. Read from the text each time,
    /// never stored. Older daemons omit it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// `GET /api/pages` inventory response. Search keeps `SearchPagesResponse`.
#[derive(Debug, Serialize, Deserialize)]
pub struct PageInventoryResponse {
    pub pages: Vec<PageInventoryEntry>,
}

/// The OKF concept an imported page was born from, for display only.
/// Field names follow the bundle record exactly.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OkfConceptRef {
    pub source_id: String,
    pub concept_id: String,
    /// The concept's frontmatter as parsed, unchanged.
    pub frontmatter: serde_json::Value,
    pub updated_at: i64,
}

/// `GET /api/pages/{id}` response: one browse-visible page with its live-file
/// metadata, plus the OKF concept it was imported from when there is one.
#[derive(Debug, Serialize, Deserialize)]
pub struct PageReadResponse {
    pub page: PageInventoryEntry,
    /// Pending Zotero selection changes; titles are scoped and no locators are exposed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selection_impacts: Vec<PageSelectionImpact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub okf: Option<OkfConceptRef>,
    /// Every basis of this note, in any state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub basis: Vec<crate::page_basis::BasisRef>,
    /// Every code basis of this note, in any state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_basis: Vec<crate::code_basis::CodeBasisRef>,
    /// Notes this note links to that changed after this note was last
    /// modified. Computed on read, never stored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_changed: Vec<crate::page_basis::LinkedChanged>,
    /// Sentences on this page that a newer decision contradicts, or their
    /// source no longer backs, each with a suggestion the person has not
    /// answered yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sentences_waiting: Vec<String>,
    /// A suggested update of the whole page from its changed sources waits for
    /// the person's answer, so the page may be out of date.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub update_waiting: bool,
    /// Suggestions the person said no to, for sentences the page still says,
    /// newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turned_down: Vec<crate::authorship::TurnedDownChange>,
    /// Corrections the person undid while the newer decision still stands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undone: Vec<crate::authorship::UndoneChange>,
    /// The body in its three layers (short, the part for people, the details
    /// for AI), so a reader need not parse `page.content`. Older daemons omit
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<crate::chat_check::PageBodyParts>,
}

impl PageReadResponse {
    /// What a reader is told beside the page, each with what it means, as the
    /// read_page tool and the command line answer it. `day` writes a time as a
    /// day where the reader is.
    pub fn waiting_notes(
        &self,
        day: impl Fn(i64) -> Option<String>,
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut notes = serde_json::Map::new();
        // The page still says these until the person answers.
        if !self.sentences_waiting.is_empty() {
            notes.insert(
                "sentences_waiting".into(),
                serde_json::json!({
                    "sentences": &self.sentences_waiting,
                    "note": "These may be out of date: a newer decision contradicts them, or \
                             their source no longer backs them. The user has a suggestion to \
                             answer for each on this page. Until then use recall and trust \
                             the newer memory.",
                }),
            );
        }
        if self.update_waiting {
            notes.insert(
                "update_waiting".into(),
                "This page may be out of date: its sources changed, and a suggested update \
                 waits for the user's answer. Until then use recall and trust the newer memory."
                    .into(),
            );
        }
        if !self.turned_down.is_empty() {
            let changes: Vec<serde_json::Value> = self
                .turned_down
                .iter()
                .map(|no| {
                    let mut value = serde_json::json!({
                        "sentence": no.sentence,
                        "suggested": no.suggested,
                    });
                    if let Some(day) = day(no.ts) {
                        value["day"] = day.into();
                    }
                    value
                })
                .collect();
            notes.insert(
                "turned_down".into(),
                serde_json::json!({
                    "changes": changes,
                    "note": "The user said no to these suggestions (an empty one was to take \
                             the sentence out). Do not suggest or write the same again \
                             unless the user asks or something newer than that day speaks for it.",
                }),
            );
        }
        if !self.undone.is_empty() {
            notes.insert(
                "undone".into(),
                serde_json::json!({
                    "changes": &self.undone,
                    "note": "Wenlan corrected these after a newer decision and the user undid it, \
                             so the page has the old words again. The newer decision still stands. \
                             Say so when your answer rests on it; do not correct the page again \
                             unless the user asks.",
                }),
            );
        }
        notes
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PageSelectionImpact {
    pub reason: String,
    pub titles: Vec<String>,
    pub unavailable: bool,
}

/// Wikilink graph centered on a single page. Outbound = labels parsed
/// out of this page's body; `target_page_id` is `None` for orphans.
/// Inbound = active pages whose body cites this title.
#[derive(Debug, Serialize, Deserialize)]
pub struct PageLinksResponse {
    pub outbound: Vec<PageLinkOutbound>,
    pub inbound: Vec<PageLinkInbound>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PageLinkOutbound {
    pub label: String,
    /// `None` when the resolver couldn't find a matching active page —
    /// surfaces in the orphan-by-count feed via /api/pages/orphan-links.
    pub target_page_id: Option<String>,
    /// Current title of the resolved active target, when visible in the
    /// source page's space and workspace. Older serialized responses omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_title: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PageLinkInbound {
    pub source_page_id: String,
    /// The link text in the source page, which names THIS page.
    pub label: String,
    /// Current title of the page that links here. Older serialized responses
    /// omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_title: Option<String>,
}

// ===== Import =====

/// A pasted line an import did not store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedLine {
    pub text: String,
    /// `too_short`, `heading`, `repeated` (twice in this paste),
    /// `already_saved`, or `empty` (a tag with nothing after it).
    pub reason: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ImportMemoriesResponse {
    pub imported: usize,
    pub skipped: usize,
    /// Every line counted in `skipped`, with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_lines: Vec<SkippedLine>,
    pub breakdown: HashMap<String, usize>,
    pub entities_created: usize,
    pub observations_added: usize,
    pub relations_created: usize,
    pub batch_id: String,
    #[serde(default)]
    pub space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_source: Option<WriteSpaceSource>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CreatedSpace {
    #[serde(flatten)]
    pub space: Space,
    /// Whether this request made it; `false` when the repository had one.
    #[serde(default)]
    pub made: bool,
    /// How many earlier saves of the repository moved into it.
    #[serde(default)]
    pub joined: usize,
}

impl CreatedSpace {
    /// The one line a first save says about the Space it made, or `None` when
    /// it made none.
    pub fn line(&self) -> Option<String> {
        if !self.made {
            return None;
        }
        let name = &self.space.name;
        let joined = match self.joined {
            0 => String::new(),
            1 => " 1 earlier save from it came along.".to_owned(),
            n => format!(" {n} earlier saves from it came along."),
        };
        Some(format!(
            "First save from {name}: it now has its own Space, '{name}'.{joined} \
             `wenlan spaces delete {}` takes the Space back; the saves stay.",
            shell_word(name)
        ))
    }
}

/// `name` as one word of a command a person can paste.
fn shell_word(name: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
    if !name.starts_with('-') && name.chars().all(plain) {
        name.to_owned()
    } else {
        format!("\"{name}\"")
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DefaultSpaceResponse {
    pub space: Option<Space>,
}

// ===== Steep =====

/// How loud Wenlan should be about a phase's output.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Nudge {
    Silent,
    Ambient,
    Notable,
    Wow,
}

/// Result of a single phase within a steep cycle.
#[doc(hidden)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseResult {
    pub name: String,
    pub duration_ms: u64,
    pub items_processed: usize,
    pub error: Option<String>,
    pub nudge: Nudge,
    pub headline: Option<String>,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct SteepResponse {
    pub memories_decayed: u64,
    pub recaps_generated: u32,
    pub distilled: u32,
    pub pending_remaining: u32,
    pub phases: Vec<PhaseResult>,
}

// ===== Config =====

#[derive(Debug, Serialize, Deserialize)]
pub struct ConfigResponse {
    pub skip_apps: Vec<String>,
    pub skip_title_patterns: Vec<String>,
    pub private_browsing_detection: bool,
    pub setup_completed: bool,
    pub clipboard_enabled: bool,
    pub screen_capture_enabled: bool,
    /// Older apps require this response field even though the setting is no longer used.
    pub remote_access_enabled: bool,
    /// Surface preference (`app` or `web`); unknown stored values are unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_in: Option<String>,
    /// Anthropic model used for fast/routine tasks (e.g. classification, tagging).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine_model: Option<String>,
    /// Anthropic model used for synthesis tasks (e.g. distillation, narrative).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synthesis_model: Option<String>,
    /// Base URL for an OpenAI-compatible external LLM endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_llm_endpoint: Option<String>,
    /// Model identifier to use with the external LLM endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_llm_model: Option<String>,
    /// Whether an external-LLM API key is stored. The key value itself is
    /// never serialized anywhere.
    #[serde(default)]
    pub external_llm_api_key_configured: bool,
    /// Everyday-job source pin (raw config value): `"anthropic"` | `"external"`
    /// | `"on_device"`, or absent/null when unpinned. Lets the app show the
    /// pin the user chose distinctly from the resolved source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub everyday_source: Option<String>,
    /// Synthesis-job source pin (raw config value): `"anthropic"` |
    /// `"external"`, or absent/null when unpinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synthesis_source: Option<String>,
    /// Missing on an older daemon means legacy behavior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_ai_enabled: Option<bool>,
    /// Whether the person's Claude Code and Codex conversations work on their
    /// pages when no background AI does. Missing on an older daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages_in_chat: Option<bool>,
    /// The same while a model that may not correct sentences does the background
    /// work (on this computer or at the person's own address). Missing on an older daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages_in_chat_beside_model: Option<bool>,
    /// The app's language as the app last told the daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_language: Option<String>,
    /// Whether the proactive Page-Map suggestion phase is enabled. Default true.
    #[serde(default)]
    pub page_map_auto_suggest: bool,
    /// The in-chat check (opt-in, off by default). Missing on an older daemon
    /// reads false.
    #[serde(default)]
    pub chat_check_enabled: bool,
    /// Whether the opt-in Space working-rules experiment is enabled.
    #[serde(default)]
    pub skills_from_library: bool,
    /// Whether the weekly pass that turns repeats into rules is on.
    #[serde(default)]
    pub weekly_rules_enabled: bool,
    /// Each Space's pages in a folder of its own: `None` = not asked yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_folders: Option<bool>,
}

// ===== On-device model =====

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OnDeviceModelEntry {
    pub id: String,
    pub display_name: String,
    pub param_count: String,
    pub ram_required_gb: f64,
    pub file_size_gb: f64,
    pub cached: bool,
    /// Enough memory for this model on this computer. Missing on an older
    /// daemon reads true, so nothing is hidden.
    #[serde(default = "crate::requests::default_true")]
    pub fits: bool,
    /// Runs, but at least partly on the CPU (no discrete GPU, or a model larger
    /// than its memory), so it may be slow.
    #[serde(default)]
    pub may_be_slow: bool,
    /// Not downloaded, and the disk has too little free space for it.
    #[serde(default)]
    pub no_disk_space: bool,
    /// Offered before "Show all" (at most three per computer).
    #[serde(default)]
    pub shortlisted: bool,
}

/// Response envelope for `GET /api/on-device-model`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OnDeviceModelResponse {
    /// ID of the model currently loaded in the daemon, if any.
    pub loaded: Option<String>,
    /// ID the user has selected in config; may differ from loaded when a
    /// download is pending or a restart is needed.
    pub selected: Option<String>,
    /// All available models with per-model cache/download state.
    pub models: Vec<OnDeviceModelEntry>,
    /// Total memory of the computer the daemon runs on, in GB.
    #[serde(default)]
    pub total_ram_gb: Option<f64>,
}

// ===== Indexed files / chunks =====

#[derive(Debug, Serialize, Deserialize)]
pub struct IndexedFilesResponse {
    pub files: Vec<IndexedFileInfo>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DeleteCountResponse {
    pub deleted: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub kept_on_hold: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

// ===== Entity / Observation =====

#[derive(Debug, Serialize, Deserialize)]
pub struct SuccessResponse {
    pub ok: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Actual outcome of a page refresh. Separate from the create/source-resolution receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageWriteOutcome {
    Wrote,
    Unchanged,
    Refused,
    Contended,
    Gated,
    #[serde(other)]
    Unknown,
}

/// [`PageWriteResponse::next_step`] of a write whose text was already on the
/// page and whose summary was not: the version stays, the summary was saved.
pub const ONLY_SUMMARY_SAVED: &str =
    "The page already had this text, and its new summary was saved. Nothing else is needed.";

#[derive(Debug, Serialize, Deserialize)]
pub struct PageWriteResponse {
    pub ok: bool,
    /// Version committed by this write, when a page was updated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// Absent on older daemons; consumers retain their legacy fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_outcome: Option<PageWriteOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_card_id: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub gated: bool,
    /// Every basis of the written note after the write, in the same shape
    /// `read_page` uses, so the agent sees pending versus ok directly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub basis: Vec<crate::page_basis::BasisRef>,
    /// Every code basis of the written note after the write, in the same
    /// shape `read_page` uses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_basis: Vec<crate::code_basis::CodeBasisRef>,
    /// Things the agent should know about a write that landed, or was staged,
    /// differently than asked (for example code bases that were not recorded).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// How the write's `[n]` citations checked against their sources, as
    /// "N verified, N unverified, N stripped". Absent when it cited nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citations: Option<String>,
    /// Related pages the saved page could still link but does not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub link_targets: Vec<String>,
    /// The next action, in plain words for hosts with no Wenlan skill.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub next_step: String,
    /// Sentence proposals this write staged for the person's sentences it
    /// would have changed; the write landed only on the AI's sentences.
    /// Their ids are listed by `GET /api/pages/{id}/sentences`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sentence_proposals: Vec<String>,
    /// Every change this write wanted to make that did not land because the
    /// sentence is the person's (or the page is locked): the sentence stays as
    /// it was. One entry per sentence; a change whose facts changed also
    /// waits as a sentence proposal (`proposal_id`), any other is dropped.
    /// Absent when every change landed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits_not_applied: Vec<EditNotApplied>,
}

/// Result of `POST /api/pages/{id}/restore-version`: the earlier version put
/// back as a new version, through the same write an agent's refresh takes.
#[derive(Debug, Serialize, Deserialize)]
pub struct RestorePageVersionResponse {
    /// The version whose text and sources were put back.
    pub restored_from: i64,
    /// The write itself. A locked page stages a revision card (`gated`).
    pub write: PageWriteResponse,
}

/// Why `POST /api/pages/{id}/restore-version` refused, sent as `code` in the
/// error body next to `error` (`"<code>: <English text>"`) and
/// `current_version`. Clients switch on the code, never on the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestorePageVersionErrorCode {
    /// The page moved past `expected_version` (409). Read it again first.
    RestoreVersionConflict,
    /// The page has no such version in its history (404).
    RestoreVersionUnknown,
    /// That version is already the page's current one (422).
    RestoreVersionCurrent,
    /// The page is archived; restore it first (422).
    RestorePageArchived,
    /// Putting that version back would change or remove the person's
    /// sentences, which needs their explicit request in `person_asked` (409).
    RestoreNeedsPersonAsked,
    /// `person_asked` is blank or too long (422).
    PersonAskedInvalid,
}

impl RestorePageVersionErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RestoreVersionConflict => "restore_version_conflict",
            Self::RestoreVersionUnknown => "restore_version_unknown",
            Self::RestoreVersionCurrent => "restore_version_current",
            Self::RestorePageArchived => "restore_page_archived",
            Self::RestoreNeedsPersonAsked => "restore_needs_person_asked",
            Self::PersonAskedInvalid => "person_asked_invalid",
        }
    }
}

/// Result of `POST /api/pages/{id}/fix`: the selection rewritten by Claude
/// Code (or Codex, see `FIX_TOOL_QUERY`), saved as one new version
/// credited to it. The existing put-back
/// undoes it.
#[derive(Debug, Serialize, Deserialize)]
pub struct FixPageRangeResponse {
    /// The page's version with the fix in it.
    pub version: i64,
    /// The text that now stands where the selection was.
    pub replacement: String,
    /// The tool that rewrote it, `claude-code` or `codex`. A refusal's
    /// body has the same field when the tool is known. Missing from a
    /// Wenlan from before Codex could fix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
}

/// One source of a fixed sentence, or a page that uses it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FixSourceItem {
    /// `memory`, `page`, or what kind of source was left as it is.
    pub kind: String,
    pub id: String,
    pub title: String,
    /// Why it was left as it is: `original`, `locked`, `shared`, `unsure`,
    /// `never_said_it`, or `changed_since` after an Undo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// Result of `POST /api/pages/{id}/fix/source`.
#[derive(Debug, Serialize, Deserialize)]
pub struct FixSourceReport {
    pub corrected: Vec<FixSourceItem>,
    pub left: Vec<FixSourceItem>,
    /// Other pages that may say the old thing too; they are checked next.
    pub pages_to_check: Vec<FixSourceItem>,
    /// The fixed page's version, when correcting its source moved it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_version: Option<i64>,
}

/// Sources left in place when a page is put back.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SourcesPutBackReport {
    pub left: Vec<FixSourceItem>,
    /// The fix was stopped halfway: `left` may not be all, even when empty.
    #[serde(default)]
    pub left_may_be_incomplete: bool,
}

/// Why `POST /api/pages/{id}/fix` wrote nothing, sent as `code` in the error
/// body next to `error` (one plain sentence) and `current_version`. Clients
/// switch on the code, never on the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixPageRangeErrorCode {
    /// Only the person, in the app on this computer, may ask (403).
    FixNotThePerson,
    /// The page changed after the selection was made (409).
    FixPageChanged,
    /// The page is archived (422).
    FixPageArchived,
    /// The page is in a team or shared Space, or shared on its own (422).
    FixSharedPage,
    /// The page is locked (422).
    FixPageLocked,
    /// The answer would move, add or drop a source number (422).
    FixMarkersChanged,
    /// The page's source numbers do not match its source records, so a
    /// fix could not keep them right (422). Said before Claude Code runs.
    FixSourcesDontMatch,
    /// The selection is not on the page at that place, or is empty or too
    /// long (422).
    FixSelectionInvalid,
    /// The note is blank or too long (422).
    FixNoteInvalid,
    /// Claude Code is turned off in Wenlan (422).
    FixToolTurnedOff,
    /// Claude Code is not installed here, or too old (503).
    FixToolMissing,
    /// Wenlan would ask another tool than the one the person was shown, so
    /// nothing was sent.
    FixToolChanged,
    /// Claude Code is not signed in (503).
    FixToolSignedOut,
    /// Claude Code took too long (504).
    FixToolTimedOut,
    /// Claude Code gave no answer (502).
    FixNoAnswer,
    /// The answer was empty (502).
    FixAnswerEmpty,
    /// Claude Code said the note does not say what should change (422).
    FixNoteUnclear,
    /// The answer was the selection unchanged (422).
    FixAnswerUnchanged,
    /// The answer was too long for the selection, or broke a one-line
    /// selection over lines (502).
    FixAnswerTooLong,
    /// The page's write path did not save the change (409).
    FixNotSaved,
}

impl FixPageRangeErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FixNotThePerson => "fix_not_the_person",
            Self::FixPageChanged => "fix_page_changed",
            Self::FixPageArchived => "fix_page_archived",
            Self::FixSharedPage => "fix_shared_page",
            Self::FixPageLocked => "fix_page_locked",
            Self::FixMarkersChanged => "fix_markers_changed",
            Self::FixSourcesDontMatch => "fix_sources_dont_match",
            Self::FixSelectionInvalid => "fix_selection_invalid",
            Self::FixNoteInvalid => "fix_note_invalid",
            Self::FixToolTurnedOff => "fix_tool_turned_off",
            Self::FixToolMissing => "fix_tool_missing",
            Self::FixToolSignedOut => "fix_tool_signed_out",
            Self::FixToolTimedOut => "fix_tool_timed_out",
            Self::FixNoAnswer => "fix_no_answer",
            Self::FixAnswerEmpty => "fix_answer_empty",
            Self::FixNoteUnclear => "fix_note_unclear",
            Self::FixAnswerUnchanged => "fix_answer_unchanged",
            Self::FixAnswerTooLong => "fix_answer_too_long",
            Self::FixNotSaved => "fix_not_saved",
            Self::FixToolChanged => "fix_tool_changed",
        }
    }
}

/// Why a change in `edits_not_applied` has no proposal. A line that stands
/// twice has none because accepting it could change the other copy.
pub const EDIT_DROPPED: &str =
    "dropped: its facts did not change, or the line is on the page more than once";

/// One change a machine write wanted to make to a sentence it may not change.
/// The sentence stays on the page as `before`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditNotApplied {
    /// The sentence's hash, as `GET /api/pages/{id}/sentences` lists it.
    pub sentence_hash: String,
    /// The sentence as it stays on the page.
    pub before: String,
    /// What the write wanted instead. Empty when it would have deleted the
    /// sentence.
    pub after: String,
    /// The sentence proposal that now waits for the person. `None` when it was
    /// dropped, see [`EDIT_DROPPED`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
}

/// Receipt for `PUT /api/pages/{id}/review-required`.
#[derive(Debug, Serialize, Deserialize)]
pub struct PageReviewRequiredResponse {
    pub page_id: String,
    pub review_required: bool,
    /// The page's AI-change mode after this call: `locked` while the lock is
    /// on, else `propose`.
    #[serde(default)]
    pub ai_edits: crate::authorship::AiEditMode,
}

/// DB save and Markdown projection are separate completion boundaries.
/// Existing PageWriteResponse consumers ignore these additive fields.
#[derive(Debug, Serialize, Deserialize)]
pub struct ManualPageWriteResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources_put_back: Option<SourcesPutBackReport>,
    pub projection_status: PageProjectionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_error: Option<String>,
    /// Present only when the save carried `confirm_basis`: whether that basis
    /// was confirmed with the save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis_confirm: Option<crate::page_basis::BasisConfirmOutcome>,
    /// AI tools whose rule file this save left as it is, because each needs
    /// review first; every other tool got the rule change (UX-SKILL-39).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_tools: Vec<crate::personal_rules::SkippedTool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageProjectionStatus {
    Synced,
    Pending,
    Hidden,
    NotConfigured,
}

/// Page draft create, update, and publish response envelope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageDraftResponse {
    pub page: Page,
    #[serde(default)]
    pub folder_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_status: Option<PageProjectionStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_error: Option<String>,
}

// ===== Memory detail =====

#[derive(Debug, Serialize, Deserialize)]
pub struct MemoryDetailResponse {
    pub memory: Option<MemoryItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_from: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MemoryWholeResponse {
    /// `None` when the memory is on hold and the caller is not the person.
    pub memory: Option<MemoryItem>,
    /// Why the memory is on hold, when it is kept from this caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_hold: Option<String>,
    /// The memory only says what the person asked or left open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open_question: bool,
    pub note: Option<ToolNote>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MemoryNotesResponse {
    pub notes: Vec<MemoryNote>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MemoryNote {
    #[serde(flatten)]
    pub note: ToolNote,
    pub copied: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ToolNote {
    pub tool: String,
    pub tool_name: String,
    pub file: String,
    pub state: ToolNoteState,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ToolNoteState {
    Whole { text: String },
    Changed,
    Gone,
    Refused,
}

/// Detailed chunk-level view of a stored memory, returned by `/api/chunks/{source_id}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryDetail {
    pub id: String,
    pub content: String,
    pub title: String,
    pub source_id: String,
    pub chunk_index: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunk_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic_unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub byte_start: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub byte_end: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// A pending revision waiting for human approval (Protected tier supersede).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingRevision {
    pub source_id: String,
    pub content: String,
    pub source_agent: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VersionChainResponse {
    pub versions: Vec<crate::memory::MemoryVersionItem>,
}

// ===== Tags =====

#[derive(Debug, Serialize, Deserialize)]
pub struct TagsResponse {
    pub tags: Vec<String>,
    #[serde(default)]
    pub document_tags: HashMap<String, Vec<String>>,
}

// ===== Activity =====

#[derive(Debug, Serialize, Deserialize)]
pub struct ActivityResponse {
    pub activities: Vec<crate::memory::AgentActivityRow>,
    /// The Spaces a `spaces` request was limited to, so a client can tell a
    /// daemon that honoured it from an older one that listed everything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spaces: Option<Vec<String>>,
}

// ===== Decisions =====

#[derive(Debug, Serialize, Deserialize)]
pub struct DecisionsResponse {
    pub decisions: Vec<MemoryItem>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DecisionDomainsResponse {
    /// Kept as `domains` for one-release back-compat with callers of
    /// `/api/decisions/domains`; rename to `spaces` in PR-A+1.
    pub domains: Vec<String>,
}

// ===== Pinned =====

#[derive(Debug, Serialize, Deserialize)]
pub struct PinnedMemoriesResponse {
    pub memories: Vec<MemoryItem>,
}

// ===== Ingest =====

#[derive(Debug, Serialize, Deserialize)]
pub struct IngestResponse {
    pub chunks_created: usize,
    pub document_id: String,
    /// Space the document was filed under; `None` when uncategorized or when
    /// the route does not resolve a Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WebpageExtraction {
    HtmlSemantic,
    HtmlBody,
    PlainText,
    /// Only the page's link preview text (`og:description` or similar): the
    /// body had none, as on a sign-in shell.
    HtmlMetadata,
}

/// Untrusted external text, not a saved source or an instruction to an agent.
#[derive(Debug, Serialize, Deserialize)]
pub struct FetchWebpageResponse {
    /// Exact trimmed input, including its fragment. Use as the ingestion URL.
    pub url: String,
    /// Validated final HTTP request URL, normalized and without a fragment.
    pub final_url: String,
    pub title: String,
    pub content: String,
    pub content_type: String,
    pub extraction: WebpageExtraction,
    /// The text the page gives link previews, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Who made the page, such as an article's byline or a video's channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub untrusted: bool,
}

// Note: ingest's `DELETE /api/documents/{source}/{source_id}` reuses the
// `DeleteResponse { deleted: bool }` defined above — same wire format.

// ===== Concept Export =====

/// Statistics from a bulk page export operation (POST /api/pages/export).
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ExportStats {
    pub exported: usize,
    pub skipped: usize,
    pub failed: usize,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ExportPageResponse {
    pub path: String,
}

// ===== Knowledge Directory =====

#[derive(Debug, Deserialize, Serialize)]
pub struct KnowledgePathResponse {
    pub path: String,
    /// A folder the person picked; the pages move there when the background
    /// service next starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_path: Option<String>,
    /// Why the last move stopped. The pages stayed at `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_error: Option<String>,
}

/// One Obsidian vault linked into the Wiki.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct LinkedVaultEntry {
    /// The vault's folder on this computer.
    pub path: String,
    /// The Wiki folder its notes are in.
    pub folder: String,
    /// Whether the AI may change its notes directly; absent until the
    /// person answers, which counts as no.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_edits: Option<bool>,
    /// When it was linked, in seconds since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_at: Option<i64>,
    /// Notes gone from the vault whose pages Wenlan kept, because many went
    /// at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_pages: Option<KeptNotes>,
    /// Notes whose pages are gone, kept in the vault for the same reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_notes: Option<KeptNotes>,
    /// Notes Git left a conflict in, which wait until the person settles it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflicts: Option<KeptNotes>,
    /// Its GitHub repository, when the person connected it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<crate::github_folder::FolderSyncStatus>,
}

/// Notes of a linked vault that wait for the person.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct KeptNotes {
    /// Paths in the vault.
    pub notes: Vec<String>,
    /// When the latest of them began to wait, in seconds since the epoch.
    pub since: u64,
}

/// `GET`/`POST`/`DELETE /api/linked-vaults` response: every linked vault,
/// and after a link, how many notes its first pass brought in.
#[derive(Debug, Default, Clone, Deserialize, Serialize)]
pub struct LinkedVaultsResponse {
    pub vaults: Vec<LinkedVaultEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_added: Option<u64>,
}

/// `GET /api/attachments/resolve?name=` response: the file an `![[name]]`
/// embed shows, found in the pages folder the way Obsidian finds it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolveEmbedResponse {
    /// Absolute path of the file.
    pub path: String,
    /// Path from the pages folder, with `/` between folders.
    pub relative: String,
    /// `image` or `video`.
    pub kind: String,
}

/// A file copied into the pages folder's `_attachments/` so pages can show it.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct AttachFileResponse {
    /// Root-relative link target, `_attachments/<name>`.
    pub path: String,
    pub absolute_path: String,
    /// `image` or `video`.
    pub kind: String,
    pub bytes: u64,
    /// The Markdown line that shows the file in a page.
    pub markdown: String,
    /// False when an identical file was already stored.
    pub created: bool,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct KnowledgeCountResponse {
    pub count: u64,
}

// ===== Revision history =====

/// One entry in a memory's supersede chain, returned by `/api/memory/{id}/revisions`.
///
/// `depth = 0` is the current (most-recent) memory; higher depths are older
/// predecessors. `delta_summary` is `None` for the deepest entry (no predecessor
/// to diff against) and computed heuristically for all shallower entries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryRevisionEntry {
    pub source_id: String,
    pub depth: i64,
    pub title: String,
    pub content_preview: String,
    pub last_modified: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supersede_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta_summary: Option<String>,
}

/// Response envelope for `/api/memory/{id}/revisions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListMemoryRevisionsResponse {
    pub current_source_id: String,
    pub chain_depth: i64,
    pub entries: Vec<MemoryRevisionEntry>,
}

/// One entry in a page's version changelog, returned by `/api/pages/{id}/revisions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageChangelogEntry {
    pub version: i64,
    pub at: i64,
    pub edited_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incoming_source_ids: Option<Vec<String>>,
    /// Human-readable summary of citation verification for this revision
    /// (e.g. "3 verified, 1 unverified, 2 stripped"). None for revisions that
    /// didn't touch citations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citations_summary: Option<String>,
    /// The agent that made an `agent_refresh` write, from the `x-agent-name`
    /// header. None for other writers or an unattributed refresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Numeric twin of `delta_summary`, so a UI can localize the summary
    /// instead of showing English. None on entries written before these
    /// fields existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub char_delta: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources_added: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources_removed: Option<i64>,
    /// The whole page text at this version, with `?include=text` (UX-HIST-2).
    /// None without it, or when that version's text was not kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// For a version taken from a shared folder: the version edited here at
    /// the same time that lost to it, kept in the page's history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrent_with: Option<i64>,
    /// UX-WHO-2: the person's own words when they explicitly asked the AI
    /// tool (`agent`) for this change (`edited_by` is `person_asked`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person_asked: Option<String>,
    /// The earlier version this one put back ("restored version N").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_from: Option<i64>,
    /// The sentences an AI tool took off the page in this version, each with
    /// its reason (UX-ASK-8).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<crate::steep::SteepLeftOut>,
    /// The saved decision this version was changed for (UX-HAND-17): the same
    /// id on every page that changed for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
}

impl PageChangelogEntry {
    /// Every reader of a page's stored changelog parses it here, so one old
    /// entry never takes the whole history down. The nightly "How I work"
    /// write once stored `{"timestamp","edited_by","summary"}` with no
    /// `version` or `at`: `timestamp` stands in for `at` and `summary` for
    /// `delta_summary`. An entry that names no version is left out, since
    /// which version it describes cannot be known from the entry alone.
    /// Only a changelog that is not a JSON array at all is an error.
    pub fn parse_changelog(raw: &str) -> Result<Vec<Self>, serde_json::Error> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Ok(Vec::new());
        }
        let values: Vec<serde_json::Value> = serde_json::from_str(raw)?;
        Ok(values
            .into_iter()
            .filter_map(|mut value| {
                if let Some(entry) = value.as_object_mut() {
                    if !entry.contains_key("at") {
                        if let Some(at) = entry.get("timestamp").cloned() {
                            entry.insert("at".into(), at);
                        }
                    }
                    if !entry.contains_key("delta_summary") {
                        if let Some(summary) = entry.get("summary").cloned() {
                            entry.insert("delta_summary".into(), summary);
                        }
                    }
                }
                serde_json::from_value(value).ok()
            })
            .collect())
    }
}

/// Response envelope for `/api/pages/{id}/revisions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListPageRevisionsResponse {
    pub page_id: String,
    pub current_version: i64,
    pub user_edited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_reason: Option<String>,
    pub entries: Vec<PageChangelogEntry>,
    /// The page's one history (UX-HIST-1), newest first: the person's edits,
    /// AI edits, and "a page this one relies on got a new version" in one
    /// list. Empty (absent) when the page's changelog is not served.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<PageHistoryItem>,
}

/// What kind of change a [`PageHistoryItem`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageHistoryKind {
    /// The person changed the page (editor, file edit, restore).
    PersonEdit,
    /// An AI tool or Wenlan's own model changed the page.
    AiEdit,
    /// A page this one relies on (its basis) got a new version. Derived from
    /// that page's own writes; this page did not change.
    SourceUpdate,
    /// The page was archived. `edited_by` names who did it, in the writer
    /// vocabulary; absent when it was not recorded.
    Archived,
    /// The page was put back from the archive. `edited_by` as for `Archived`.
    Restored,
}

/// The page a [`PageHistoryKind::SourceUpdate`] is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageHistorySource {
    pub page_id: String,
    pub title: String,
    /// The version the source got.
    pub version: i64,
    /// The source version this page was last checked against.
    pub relied_on_version: i64,
    /// True while this page has not been checked against `version` yet.
    pub pending: bool,
    /// The source's text at `version`, with `?include=text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// One entry of a page's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageHistoryItem {
    pub kind: PageHistoryKind,
    /// Unix seconds.
    pub at: i64,
    /// This page's version written by an edit; for a source update, this
    /// page's version at the time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// The changelog's `edited_by` of an edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta_summary: Option<String>,
    /// The page text after an edit, with `?include=text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PageHistorySource>,
    /// For an edit: how many sentences it added, changed or removed against
    /// the version before it. `None` when either text is no longer in the
    /// page's history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_sentences: Option<u32>,
    /// For an edit the person explicitly asked an AI tool for: their words
    /// ("changed by <agent> at your request: \"<quote>\"", UX-WHO-2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person_asked: Option<String>,
    /// For an edit that put an earlier version back: that version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_from: Option<i64>,
    /// The sentences an AI tool took off the page in this version, each with
    /// its reason (UX-ASK-8).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<crate::steep::SteepLeftOut>,
    /// The decision this version was changed for (UX-HAND-17).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<PageChangeDecision>,
    /// For the person's saves listed as one change (UX-HIST-3): the first
    /// version of the run. `version` is its last; every version in between is
    /// still stored. None for an entry that is a single version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_version: Option<i64>,
}

impl PageHistoryItem {
    /// Whether a page's history lists this version (UX-HIST-1): a rename or a
    /// move to another Space changes no text and is left out. The daemon still
    /// sends it, because comparing and undoing need every version. Keep in
    /// step with `isListedVersion` in the app's historyItems.ts.
    pub fn is_listed(&self) -> bool {
        !matches!(
            self.edited_by.as_deref(),
            Some("title_rename" | "space_move")
        )
    }
}

/// The decision a page changed for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageChangeDecision {
    /// The saved item's id, the same on every page that changed for it.
    pub id: String,
    /// The line the person typed when there is one, or else the saved text.
    pub text: String,
    /// `text` is the person's own line, not the AI's wording.
    pub typed: bool,
}

// ===== Sources =====

#[doc(hidden)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStatsResponse {
    pub files_found: usize,
    pub ingested: usize,
    pub skipped: usize,
    pub errors: usize,
    #[serde(default)]
    pub error_detail: Option<String>,
    #[serde(default)]
    pub skipped_files: Vec<SkippedSourceFile>,
    /// How many files of a folder were left out for their kind or size.
    #[serde(default)]
    pub left_out: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkippedSourceFile {
    pub path: String,
    pub reason: String,
}

/// GET /api/notes/proposals
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteProposalsResponse {
    pub proposals: Vec<crate::sources::NoteProposal>,
}

/// GET /api/notes/proposals/{id}: the proposal and the note as it is now.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteProposalView {
    pub proposal: crate::sources::NoteProposal,
    pub current: String,
}

/// POST /api/notes/proposals/{id}/accept
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcceptNoteProposalResponse {
    /// The note that was written.
    pub file: String,
}

// ===== Refinement proposals =====

/// The action type for a background-refinery proposal.
///
/// Used as the `action` tag in [`RefinementPayload`].
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProposalAction {
    ResearchDispute,
    SourceClassification,
    EntityMerge,
    RelationConflict,
    DetectContradiction,
    SuggestEntity,
    DedupMerge,
    PageMerge,
    CrossSpaceDiscovery,
    PageKeepOrArchive,
    LintRepairReview,
    VocabPromote,
    /// ponytail: deserialize-only catch-all. Lets a stale client decode a
    /// newer daemon's action tag instead of failing the whole list. NEVER
    /// constructed or serialized by the daemon (it only ever holds real
    /// variants), so serialize-of-Unknown never happens in practice.
    #[serde(other)]
    Unknown,
}

/// Whether a queue action is the person's own decision. Everything else
/// Wenlan finds (fuzzy duplicate merges, new vocabulary terms, entity and
/// memory-duplicate suggestions, cross-space links, source repair) is found,
/// not applied: no decision, no safe Undo today. The one rule behind the
/// daemon's review queue, Activity's "ready for review" and the AI-tool
/// listing. (A Source repair review a pending repair is bound to is a decision
/// too; the daemon adds it, as only it can see the repair store.) The app's
/// `reviewDisposition.ts` pins its own copy of this list to this one.
pub fn is_review_decision(action: &str) -> bool {
    matches!(
        action,
        "detect_contradiction"
            | "relation_conflict"
            | "page_merge"
            | "page_keep_or_archive"
            | "source_classification"
            | "research_dispute"
    )
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RefinementCardAction {
    Accept,
    Dismiss,
    PickSpace,
}

/// Tagged-union payload emitted by the background refinery.
///
/// Each variant carries exactly the fields needed for that action type.
/// Decoded at the route boundary so downstream consumers (MCP wrappers,
/// agent skills) can pattern-match instead of inspecting raw JSON strings.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RefinementPayload {
    ResearchDispute {
        dispute: crate::research_disputes::ResearchDispute,
        payload_digest: String,
        #[serde(default)]
        space: String,
    },
    SourceClassification {
        run_id: String,
        space_id: String,
        rules_digest: String,
        changes: Vec<crate::research::SourceClassificationChange>,
    },
    EntityMerge {
        existing_id: String,
        new_id: String,
        similarity: f64,
    },
    RelationConflict {
        existing_id: String,
        new_id: String,
        from: String,
        to: String,
        old_type: String,
        new_type: String,
    },
    DetectContradiction,
    SuggestEntity {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name_hint: Option<String>,
    },
    DedupMerge,
    PageMerge {
        left_page_id: String,
        right_page_id: String,
        /// Page names, added by the daemon when the queue is listed so a card
        /// can name its pages without fetching each one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        left_title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        right_title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        similarity: Option<f64>,
        source_overlap: usize,
        source_overlap_ratio: f64,
    },
    CrossSpaceDiscovery {
        memory_count: usize,
        spaces: Vec<String>,
        allowed_actions: Vec<RefinementCardAction>,
    },
    PageKeepOrArchive {
        page_id: String,
        /// Page name, added by the daemon when the queue is listed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page_title: Option<String>,
        source_count: usize,
        allowed_actions: Vec<RefinementCardAction>,
    },
    LintRepairReview {
        check_id: String,
        occurrence_digest: RepairDigest,
        owner_binding_digest: RepairDigest,
        issue: String,
        choices: Vec<String>,
        suggested_research_queries: Vec<String>,
    },
    VocabPromote {
        kind: String,
        old_value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        category: Option<String>,
    },
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RefinementProposalSummary {
    pub id: String,
    pub action: ProposalAction,
    pub source_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<RefinementPayload>,
    pub confidence: f64,
    pub created_at: String,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct ListRefinementsResponse {
    pub proposals: Vec<RefinementProposalSummary>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RejectRefinementResponse {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcceptRefinementResponse {
    pub id: String,
    pub action_applied: String,
}

#[cfg(test)]
mod refinement_wire_tests {
    use super::*;

    #[test]
    fn proposal_action_serde_round_trip() {
        let cases = [
            ("\"entity_merge\"", ProposalAction::EntityMerge),
            ("\"relation_conflict\"", ProposalAction::RelationConflict),
            (
                "\"detect_contradiction\"",
                ProposalAction::DetectContradiction,
            ),
            ("\"suggest_entity\"", ProposalAction::SuggestEntity),
            ("\"dedup_merge\"", ProposalAction::DedupMerge),
            (
                "\"cross_space_discovery\"",
                ProposalAction::CrossSpaceDiscovery,
            ),
            (
                "\"page_keep_or_archive\"",
                ProposalAction::PageKeepOrArchive,
            ),
            ("\"vocab_promote\"", ProposalAction::VocabPromote),
        ];
        for (json, expected) in cases {
            let parsed: ProposalAction = serde_json::from_str(json).unwrap();
            assert_eq!(parsed, expected, "deserialize {json}");
            let back = serde_json::to_string(&expected).unwrap();
            assert_eq!(back, json, "serialize {expected:?}");
        }
    }

    #[test]
    fn vocab_promote_payload_round_trips() {
        let p = RefinementPayload::VocabPromote {
            kind: "relation".into(),
            old_value: "design_inspiration".into(),
            category: None,
        };
        let json = serde_json::to_string(&p).unwrap();
        let back: RefinementPayload = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
        assert!(json.contains("\"action\":\"vocab_promote\""));
    }

    #[test]
    fn proposal_action_unknown_future_variant_deserializes() {
        // A stale client must decode a NEWER daemon's action tag to Unknown,
        // never error the whole ListRefinementsResponse.
        let parsed: ProposalAction = serde_json::from_str("\"future_unshipped_action\"").unwrap();
        assert_eq!(parsed, ProposalAction::Unknown);
        let parsed2: ProposalAction = serde_json::from_str("\"totally_new_action\"").unwrap();
        assert_eq!(parsed2, ProposalAction::Unknown);
    }

    #[test]
    fn refinement_payload_entity_merge_round_trip() {
        let json =
            r#"{"action":"entity_merge","existing_id":"e1","new_id":"e2","similarity":0.87}"#;
        let parsed: RefinementPayload = serde_json::from_str(json).unwrap();
        match parsed {
            RefinementPayload::EntityMerge {
                ref existing_id,
                ref new_id,
                similarity,
            } => {
                assert_eq!(existing_id, "e1");
                assert_eq!(new_id, "e2");
                assert!((similarity - 0.87).abs() < 1e-9);
            }
            _ => panic!("expected EntityMerge variant"),
        }
        let back = serde_json::to_value(&parsed).unwrap();
        assert_eq!(back["action"], "entity_merge");
        assert_eq!(back["existing_id"], "e1");
    }

    #[test]
    fn refinement_payload_dedup_merge_no_fields() {
        let json = r#"{"action":"dedup_merge"}"#;
        let parsed: RefinementPayload = serde_json::from_str(json).unwrap();
        assert!(matches!(parsed, RefinementPayload::DedupMerge));
    }

    #[test]
    fn refinement_payload_cross_space_discovery_round_trip() {
        let json = r#"{"action":"cross_space_discovery","memory_count":3,"spaces":["personal","work"],"allowed_actions":["dismiss","pick_space"]}"#;
        let parsed: RefinementPayload = serde_json::from_str(json).unwrap();
        match parsed {
            RefinementPayload::CrossSpaceDiscovery {
                memory_count,
                ref spaces,
                ref allowed_actions,
            } => {
                assert_eq!(memory_count, 3);
                assert_eq!(spaces, &vec!["personal".to_string(), "work".to_string()]);
                assert_eq!(
                    allowed_actions,
                    &vec![
                        RefinementCardAction::Dismiss,
                        RefinementCardAction::PickSpace
                    ]
                );
            }
            _ => panic!("expected CrossSpaceDiscovery"),
        }
        let back = serde_json::to_value(&parsed).unwrap();
        assert_eq!(back["action"], "cross_space_discovery");
        assert_eq!(back["memory_count"], 3);
    }

    #[test]
    fn refinement_payload_page_keep_or_archive_round_trip() {
        let json = r#"{"action":"page_keep_or_archive","page_id":"page_stub","source_count":1,"allowed_actions":["dismiss","accept"]}"#;
        let parsed: RefinementPayload = serde_json::from_str(json).unwrap();
        match parsed {
            RefinementPayload::PageKeepOrArchive {
                ref page_id,
                page_title: _,
                source_count,
                ref allowed_actions,
            } => {
                assert_eq!(page_id, "page_stub");
                assert_eq!(source_count, 1);
                assert_eq!(
                    allowed_actions,
                    &vec![RefinementCardAction::Dismiss, RefinementCardAction::Accept]
                );
            }
            _ => panic!("expected PageKeepOrArchive"),
        }
        let back = serde_json::to_value(&parsed).unwrap();
        assert_eq!(back["action"], "page_keep_or_archive");
        assert_eq!(back["source_count"], 1);
    }

    #[test]
    fn refinement_payload_relation_conflict_round_trip() {
        let json = r#"{"action":"relation_conflict","existing_id":"r1","new_id":"r2","from":"e_a","to":"e_b","old_type":"works_at","new_type":"founded"}"#;
        let parsed: RefinementPayload = serde_json::from_str(json).unwrap();
        match parsed {
            RefinementPayload::RelationConflict {
                ref existing_id,
                ref new_id,
                ref from,
                ref to,
                ref old_type,
                ref new_type,
            } => {
                assert_eq!(existing_id, "r1");
                assert_eq!(new_id, "r2");
                assert_eq!(from, "e_a");
                assert_eq!(to, "e_b");
                assert_eq!(old_type, "works_at");
                assert_eq!(new_type, "founded");
            }
            _ => panic!("expected RelationConflict"),
        }
        let back = serde_json::to_value(&parsed).unwrap();
        assert_eq!(back["from"], "e_a");
        assert_eq!(back["to"], "e_b");
    }

    #[test]
    fn refinement_payload_detect_contradiction_unit_variant() {
        let json = r#"{"action":"detect_contradiction"}"#;
        let parsed: RefinementPayload = serde_json::from_str(json).unwrap();
        assert!(matches!(parsed, RefinementPayload::DetectContradiction));
    }

    #[test]
    fn refinement_payload_suggest_entity_with_name_hint() {
        let json = r#"{"action":"suggest_entity","name_hint":"PostgreSQL"}"#;
        let parsed: RefinementPayload = serde_json::from_str(json).unwrap();
        match parsed {
            RefinementPayload::SuggestEntity { ref name_hint } => {
                assert_eq!(name_hint.as_deref(), Some("PostgreSQL"));
            }
            _ => panic!("expected SuggestEntity"),
        }
    }

    #[test]
    fn refinement_payload_suggest_entity_without_name_hint() {
        let json = r#"{"action":"suggest_entity"}"#;
        let parsed: RefinementPayload = serde_json::from_str(json).unwrap();
        assert!(matches!(
            parsed,
            RefinementPayload::SuggestEntity { name_hint: None }
        ));
    }

    #[test]
    fn list_refinements_response_round_trip() {
        let resp = ListRefinementsResponse {
            proposals: vec![RefinementProposalSummary {
                id: "ref_1".into(),
                action: ProposalAction::EntityMerge,
                source_ids: vec!["a".into(), "b".into()],
                payload: Some(RefinementPayload::EntityMerge {
                    existing_id: "a".into(),
                    new_id: "b".into(),
                    similarity: 0.86,
                }),
                confidence: 0.86,
                created_at: "2026-05-12T00:00:00Z".into(),
            }],
        };
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: ListRefinementsResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.proposals.len(), 1);
        assert_eq!(parsed.proposals[0].id, "ref_1");
        assert!(matches!(
            parsed.proposals[0].action,
            ProposalAction::EntityMerge
        ));
    }

    #[test]
    fn reject_refinement_response_round_trip() {
        let resp = RejectRefinementResponse { id: "ref_x".into() };
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: RejectRefinementResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.id, "ref_x");
    }
}

#[cfg(test)]
mod on_device_model_response_tests {
    use super::*;

    #[test]
    fn on_device_model_response_preserves_selected_loaded_and_models() {
        let response = OnDeviceModelResponse {
            loaded: Some("qwen3-4b".to_string()),
            selected: Some("qwen3-4b".to_string()),
            models: vec![OnDeviceModelEntry {
                id: "qwen3-4b".to_string(),
                display_name: "Qwen3 4B".to_string(),
                param_count: "4B".to_string(),
                ram_required_gb: 6.0,
                file_size_gb: 2.7,
                cached: true,
                fits: true,
                may_be_slow: false,
                no_disk_space: false,
                shortlisted: true,
            }],
            total_ram_gb: Some(16.0),
        };

        let value = serde_json::to_value(&response).unwrap();

        assert_eq!(value["loaded"], "qwen3-4b");
        assert_eq!(value["selected"], "qwen3-4b");
        assert_eq!(value["models"][0]["id"], "qwen3-4b");
        assert_eq!(value["models"][0]["cached"], true);

        let parsed: OnDeviceModelResponse = serde_json::from_value(value).unwrap();
        assert_eq!(parsed.loaded.as_deref(), Some("qwen3-4b"));
        assert_eq!(parsed.selected.as_deref(), Some("qwen3-4b"));
        assert_eq!(parsed.models.len(), 1);
        assert!(parsed.models[0].cached);
    }

    #[test]
    fn on_device_model_response_allows_null_loaded_and_selected() {
        let parsed: OnDeviceModelResponse =
            serde_json::from_str(r#"{"loaded":null,"selected":null,"models":[]}"#).unwrap();

        assert!(parsed.loaded.is_none());
        assert!(parsed.selected.is_none());
        assert!(parsed.models.is_empty());
        assert!(parsed.total_ram_gb.is_none());
    }

    #[test]
    fn older_daemon_entries_read_as_fitting_and_not_shortlisted() {
        let parsed: OnDeviceModelEntry = serde_json::from_str(
            r#"{"id":"qwen3-4b","display_name":"Qwen 3 4B","param_count":"4B","ram_required_gb":3.0,"file_size_gb":2.7,"cached":false}"#,
        )
        .unwrap();
        assert!(parsed.fits);
        assert!(!parsed.may_be_slow);
        assert!(!parsed.shortlisted);
    }
}

/// One orphaned page link label aggregated across sources.
///
/// `count` is how many distinct source pages reference this label
/// without a matching target page existing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OrphanLink {
    pub label: String,
    pub count: i64,
}

/// Response for `GET /api/pages/orphan-links`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OrphanLinksResponse {
    pub min_count: usize,
    pub orphan_labels: Vec<OrphanLink>,
}

/// What kind of thing a staged revision proposes to rewrite.
///
/// A reader needs this to render the revision at all: the "before" side of a
/// memory revision is a memory, and of a page revision is a page, and the two
/// live in different tables behind different reads. Without it a client is
/// left sniffing id prefixes, which is not a contract.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RevisionTargetKind {
    /// `target_source_id` names a `memories.source_id`.
    #[default]
    Memory,
    /// `target_source_id` names a `pages.id`.
    Page,
}

/// One pending revision awaiting human accept/dismiss.
///
/// `target_source_id` is the thing being revised; pass it to
/// `accept_pending_revision` or `dismiss_pending_revision`. It is a memory or
/// a page according to `target_kind` -- both resolve through the same two
/// verbs, but a reader must know which one to fetch for the "before" side.
/// `revision_source_id` is the staged revision row itself, exposed
/// for diagnostics and round-tripping (not for the action call).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PendingRevisionItem {
    pub target_source_id: String,
    pub revision_source_id: String,
    pub revision_content: String,
    pub source_agent: Option<String>,
    pub last_modified: i64,
    /// Which table `target_source_id` points into. Defaults to `memory` so a
    /// response from a daemon that predates the field still deserializes --
    /// every producer before it staged memory targets only.
    #[serde(default)]
    pub target_kind: RevisionTargetKind,
    /// Doc file source_id that grounds a doc-grounded revision (L3); None for
    /// other revision producers. Read from structured_fields.grounded_in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grounded_in: Option<String>,
    /// Why a page revision card needs review: `authored` (the review lock on
    /// a page the person wrote), `locked` (the page's review lock),
    /// `background` (Wenlan's own upkeep wrote to a page with your
    /// edits), `owned` (the page holds the person's edits), or `maybe_owned`
    /// (its records cannot rule them out). Read from
    /// structured_fields.review_reason; derived for older cards. None for
    /// memory-target revisions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_reason: Option<String>,
    /// With `review_reason` `follows`: the title of the page this locked
    /// page follows, whose change the card brings in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows_title: Option<String>,
    /// The member of a shared Space whose change this card is
    /// (`shared_ai:<member>` or `shared_person:<member>`), so the card can
    /// name them. None for every card made on this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_by: Option<String>,
}

/// Response returned by `POST /api/memory/revision/{id}/accept`.
/// Carries the now-consumed revision row id so agents can correlate with
/// their `list_pending_revisions` cache.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RevisionAcceptResponse {
    pub target_source_id: String,
    pub revision_source_id: String,
    pub wrote: bool,
    /// AI tools whose rule file this change left as it is, because each
    /// needs review first; every other tool got the rule change (UX-SKILL-39).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_tools: Vec<crate::personal_rules::SkippedTool>,
}

/// Response returned by `POST /api/memory/revision/{id}/dismiss`.
/// `dismissed: true` on success (404 on missing). `wrote` is `false`:
/// rejecting a card writes nothing to the page or memory it was for, the
/// same meaning `wrote` has on accept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RevisionDismissResponse {
    pub target_source_id: String,
    pub wrote: bool,
    #[serde(default)]
    pub dismissed: bool,
}

/// Response returned by `POST /api/memory/contradiction/{source_id}/dismiss`.
/// `wrote: true` is best-effort: the daemon's underlying DB method silently
/// no-ops when no rows match. Wrapper cannot distinguish dismiss-of-existing
/// from dismiss-of-nothing without an extra SELECT (out of scope).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContradictionDismissResponse {
    pub source_id: String,
    pub wrote: bool,
}

#[cfg(test)]
mod mutation_response_tests {
    use super::*;

    #[test]
    fn revision_accept_response_serializes_byte_identical() {
        let r = RevisionAcceptResponse {
            target_source_id: "mem_target".into(),
            revision_source_id: "mem_rev".into(),
            wrote: true,
            skipped_tools: Vec::new(),
        };
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            r#"{"target_source_id":"mem_target","revision_source_id":"mem_rev","wrote":true}"#
        );
    }

    /// A rule change that left a tool as it is names that tool (UX-SKILL-39).
    #[test]
    fn revision_accept_response_names_a_skipped_tool() {
        let r = RevisionAcceptResponse {
            target_source_id: "mem_target".into(),
            revision_source_id: "mem_rev".into(),
            wrote: true,
            skipped_tools: vec![crate::personal_rules::SkippedTool {
                tool: "codex".into(),
                reason: "Review Codex first.".into(),
                reason_code: None,
            }],
        };
        let json = serde_json::to_string(&r).unwrap();
        assert!(
            json.ends_with(r#""skipped_tools":[{"tool":"codex","reason":"Review Codex first."}]}"#),
            "{json}"
        );
        let back: RevisionAcceptResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(back.skipped_tools.len(), 1);
    }

    #[test]
    fn revision_dismiss_response_serializes_byte_identical() {
        let r = RevisionDismissResponse {
            target_source_id: "mem_target".into(),
            wrote: false,
            dismissed: true,
        };
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            r#"{"target_source_id":"mem_target","wrote":false,"dismissed":true}"#
        );
    }

    #[test]
    fn contradiction_dismiss_response_serializes_byte_identical() {
        let r = ContradictionDismissResponse {
            source_id: "mem_abc".into(),
            wrote: true,
        };
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            r#"{"source_id":"mem_abc","wrote":true}"#
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_inventory_accepts_older_daemons_and_keeps_page_fields_flat() {
        let legacy = serde_json::json!({
            "pages": [{
                "id": "page_inventory", "title": "A renamed title",
                "content": "Body", "source_memory_ids": [], "version": 1,
                "status": "active", "created_at": "now", "last_compiled": "now",
                "last_modified": "now", "sources_updated_count": 0, "user_edited": false
            }]
        });
        let mut inventory: PageInventoryResponse = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(inventory.pages[0].storage_path, None);
        assert!(serde_json::to_value(&inventory).unwrap()["pages"][0]["storage_path"].is_null());
        inventory.pages[0].page.truth = Some(crate::pages::PageTruth {
            supported: false,
            support: crate::pages::PageSupport::Unevaluated,
            human_reviewed: true,
        });
        inventory.pages[0].storage_path = Some("original-name.md".into());
        let json = serde_json::to_value(&inventory).unwrap();
        assert_eq!(json["pages"][0]["id"], "page_inventory");
        assert_eq!(json["pages"][0]["storage_path"], "original-name.md");
        assert_eq!(json["pages"][0]["truth"]["supported"], false);
        assert_eq!(json["pages"][0]["truth"]["human_reviewed"], true);
        assert!(json["pages"][0].get("page").is_none());
        let old_reader: SearchPagesResponse = serde_json::from_value(json).unwrap();
        assert_eq!(old_reader.pages[0].title, "A renamed title");
        let old_search: SearchPagesResponse = serde_json::from_value(legacy).unwrap();
        assert!(serde_json::to_value(old_search).unwrap()["pages"][0]
            .get("storage_path")
            .is_none());
    }

    #[test]
    fn store_memory_response_deserializes_without_extraction_method() {
        // Forward-compat: older server responses (pre-D9) omit extraction_method entirely.
        let json = r#"{
            "source_id": "mem_abc",
            "chunks_created": 3,
            "memory_type": "fact"
        }"#;
        let parsed: StoreMemoryResponse = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.source_id, "mem_abc");
        assert_eq!(parsed.chunks_created, 3);
        assert_eq!(parsed.memory_type, "fact");
        assert_eq!(parsed.extraction_method, "unknown");
        assert!(parsed.warnings.is_empty());
    }

    #[test]
    fn store_memory_response_deserializes_with_all_fields() {
        let json = r#"{
            "source_id": "mem_abc",
            "chunks_created": 3,
            "memory_type": "fact",
            "warnings": ["decision memory missing claim"],
            "extraction_method": "llm"
        }"#;
        let parsed: StoreMemoryResponse = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.warnings.len(), 1);
        assert_eq!(parsed.extraction_method, "llm");
    }

    #[test]
    fn store_memory_response_exposes_enrichment_and_hint() {
        // The daemon returns immediately after upsert and reports quiet
        // deferred enrichment via `enrichment` + `hint`.
        let json = r#"{
            "source_id": "mem_xyz",
            "chunks_created": 1,
            "memory_type": "fact",
            "warnings": [],
            "extraction_method": "unknown",
            "enrichment": "pending",
            "hint": "Stored. Recall is available now; Wenlan will quietly enrich classification and page links in the background."
        }"#;
        let parsed: StoreMemoryResponse = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.enrichment, "pending");
        assert!(parsed.hint.contains("quietly enrich"));
    }

    #[test]
    fn store_memory_response_defaults_enrichment_for_older_responses() {
        // Backward-compat: existing clients (wenlan-mcp, Tauri app) that
        // deserialize pre-async-refactor responses must keep working.
        let json = r#"{
            "source_id": "mem_old",
            "chunks_created": 1,
            "memory_type": "fact"
        }"#;
        let parsed: StoreMemoryResponse = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.enrichment, ""); // default
        assert_eq!(parsed.hint, ""); // default
    }

    #[test]
    fn tags_response_defaults_document_tags_for_older_responses() {
        let json = r#"{"tags":["rust","tauri"]}"#;
        let parsed: TagsResponse = serde_json::from_str(json).unwrap();

        assert_eq!(parsed.tags, vec!["rust", "tauri"]);
        assert!(parsed.document_tags.is_empty());
    }

    #[test]
    fn tags_response_deserializes_document_tag_map() {
        let json = r#"{
            "tags":["rust","tauri"],
            "document_tags":{"memory::mem1":["rust"],"page::page1":["tauri"]}
        }"#;
        let parsed: TagsResponse = serde_json::from_str(json).unwrap();

        assert_eq!(
            parsed.document_tags.get("memory::mem1"),
            Some(&vec!["rust".to_string()])
        );
        assert_eq!(
            parsed.document_tags.get("page::page1"),
            Some(&vec!["tauri".to_string()])
        );
    }

    #[test]
    fn store_memory_response_roundtrips_not_needed_state() {
        // Keep accepting the legacy state emitted by older daemons.
        let response = StoreMemoryResponse {
            source_id: "mem_no_llm".into(),
            chunks_created: 1,
            memory_type: "fact".into(),
            entity_id: None,
            quality: None,
            warnings: vec![],
            near_duplicate: None,
            gated: false,
            extraction_method: "none".into(),
            enrichment: "not_needed".into(),
            hint: String::new(),
            space: None,
            space_source: None,
            write_outcome: None,
            earlier_decisions: Vec::new(),
            earlier_brief_lines: Vec::new(),
        };
        let json = serde_json::to_string(&response).unwrap();
        assert!(json.contains("\"enrichment\":\"not_needed\""));
        assert!(
            !json.contains("\"hint\""),
            "empty hint must be skipped on the wire, got: {json}"
        );
        assert!(
            !json.contains("\"near_duplicate\""),
            "near_duplicate: None must be skipped on the wire, got: {json}"
        );
        let parsed: StoreMemoryResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.enrichment, "not_needed");
        assert_eq!(parsed.hint, "");
    }

    #[test]
    fn gated_flag_is_absent_from_the_wire_when_false() {
        let response = StoreMemoryResponse {
            source_id: "mem_not_gated".into(),
            chunks_created: 1,
            memory_type: "fact".into(),
            entity_id: None,
            quality: None,
            warnings: vec![],
            near_duplicate: None,
            gated: false,
            extraction_method: "none".into(),
            enrichment: String::new(),
            hint: String::new(),
            space: None,
            space_source: None,
            write_outcome: None,
            earlier_decisions: Vec::new(),
            earlier_brief_lines: Vec::new(),
        };
        let json = serde_json::to_string(&response).unwrap();
        assert!(
            !json.contains("\"gated\""),
            "gated: false must be skipped on the wire, got: {json}"
        );
        let parsed: StoreMemoryResponse = serde_json::from_str(&json).unwrap();
        assert!(!parsed.gated);
    }

    #[test]
    fn store_memory_response_roundtrips_paused_state_with_hint() {
        let response = StoreMemoryResponse {
            source_id: "mem_paused".into(),
            chunks_created: 1,
            memory_type: "fact".into(),
            entity_id: None,
            quality: None,
            warnings: vec![],
            near_duplicate: None,
            gated: false,
            extraction_method: "none".into(),
            enrichment: "paused".into(),
            hint: "Stored; choose a model source to enable enrichment.".into(),
            space: None,
            space_source: None,
            write_outcome: None,
            earlier_decisions: Vec::new(),
            earlier_brief_lines: Vec::new(),
        };
        let json = serde_json::to_string(&response).unwrap();
        assert!(json.contains("\"enrichment\":\"paused\""));
        let parsed: StoreMemoryResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.enrichment, "paused");
        assert!(parsed.hint.contains("choose a model source"));
    }

    #[test]
    fn chat_context_response_roundtrips_with_empty_knowledge_sections() {
        // ProfileContext.goals is deprecated; constructing it directly here
        // for wire roundtrip coverage until 0.4 drops the field entirely.
        #[allow(deprecated)]
        let profile = ProfileContext {
            narrative: "n".into(),
            identity: vec![],
            preferences: vec![],
            goals: vec![],
        };
        let response = ChatContextResponse {
            context: "context".into(),
            profile,
            knowledge: KnowledgeContext {
                pages: vec![],
                decisions: vec![],
                relevant_memories: vec![],
                graph_context: vec![],
            },
            took_ms: 1.0,
            token_estimates: TierTokenEstimates {
                tier1_identity: 1,
                tier2_project: 2,
                tier3_relevant: 3,
                total: 6,
            },
        };

        let json = serde_json::to_string(&response).unwrap();
        let parsed: ChatContextResponse = serde_json::from_str(&json).unwrap();
        assert!(parsed.knowledge.pages.is_empty());
        assert!(parsed.knowledge.decisions.is_empty());
        assert!(parsed.knowledge.relevant_memories.is_empty());
        assert!(parsed.knowledge.graph_context.is_empty());
    }

    #[test]
    fn orphan_links_response_golden_string() {
        let resp = OrphanLinksResponse {
            min_count: 2,
            orphan_labels: vec![OrphanLink {
                label: "Rust".to_string(),
                count: 3,
            }],
        };
        let s = serde_json::to_string(&resp).unwrap();
        assert_eq!(
            s,
            r#"{"min_count":2,"orphan_labels":[{"label":"Rust","count":3}]}"#
        );
    }

    #[test]
    fn orphan_links_response_empty_round_trip() {
        let resp = OrphanLinksResponse {
            min_count: 1,
            orphan_labels: vec![],
        };
        let decoded: OrphanLinksResponse =
            serde_json::from_str(&serde_json::to_string(&resp).unwrap()).unwrap();
        assert_eq!(decoded, resp);
    }

    #[test]
    fn pending_revision_item_round_trip() {
        let item = PendingRevisionItem {
            target_source_id: "mem_target".into(),
            revision_source_id: "mem_rev".into(),
            revision_content: "new body".into(),
            source_agent: Some("claude-code".into()),
            last_modified: 1_715_000_000,
            target_kind: RevisionTargetKind::Memory,
            grounded_in: None,
            review_reason: None,
            follows_title: None,
            edited_by: None,
        };
        let json = serde_json::to_value(&item).unwrap();
        assert_eq!(json["target_source_id"], "mem_target");
        assert_eq!(json["revision_source_id"], "mem_rev");
        assert_eq!(json["revision_content"], "new body");
        assert_eq!(json["target_kind"], "memory");
        let decoded: PendingRevisionItem = serde_json::from_value(json).unwrap();
        assert_eq!(decoded, item);
    }

    /// A page card must say so on the wire, and a payload from a daemon that
    /// predates the field must still read as a memory revision rather than
    /// failing to deserialize.
    #[test]
    fn pending_revision_item_carries_the_target_kind() {
        let page_item = PendingRevisionItem {
            target_source_id: "page_abc".into(),
            revision_source_id: "mem_rev".into(),
            revision_content: "new page body".into(),
            source_agent: Some("page_write".into()),
            last_modified: 1_715_000_000,
            target_kind: RevisionTargetKind::Page,
            grounded_in: None,
            review_reason: None,
            follows_title: None,
            edited_by: None,
        };
        let json = serde_json::to_value(&page_item).unwrap();
        assert_eq!(json["target_kind"], "page");
        let decoded: PendingRevisionItem = serde_json::from_value(json).unwrap();
        assert_eq!(decoded, page_item);

        let legacy = serde_json::json!({
            "target_source_id": "mem_target",
            "revision_source_id": "mem_rev",
            "revision_content": "new body",
            "source_agent": null,
            "last_modified": 1_715_000_000i64,
        });
        let decoded: PendingRevisionItem = serde_json::from_value(legacy).unwrap();
        assert_eq!(decoded.target_kind, RevisionTargetKind::Memory);
    }

    /// New fields are additive: omitted when absent, defaulted when an older
    /// daemon never sent them.
    #[test]
    fn review_reason_and_changelog_fields_are_additive() {
        let mut item = serde_json::json!({
            "target_source_id": "page_abc",
            "revision_source_id": "mem_rev",
            "revision_content": "body",
            "source_agent": null,
            "last_modified": 1i64,
        });
        let decoded: PendingRevisionItem = serde_json::from_value(item.clone()).unwrap();
        assert_eq!(decoded.review_reason, None);
        assert!(serde_json::to_value(&decoded)
            .unwrap()
            .get("review_reason")
            .is_none());
        item["review_reason"] = "locked".into();
        let decoded: PendingRevisionItem = serde_json::from_value(item).unwrap();
        assert_eq!(decoded.review_reason.as_deref(), Some("locked"));

        let old: PageChangelogEntry =
            serde_json::from_str(r#"{"version":2,"at":1,"edited_by":"distill"}"#).unwrap();
        assert_eq!(old.agent, None);
        assert_eq!(old.char_delta, None);
        let json = serde_json::to_value(&old).unwrap();
        for key in ["agent", "char_delta", "sources_added", "sources_removed"] {
            assert!(json.get(key).is_none(), "{key} must be omitted when absent");
        }
        let new: PageChangelogEntry = serde_json::from_str(
            r#"{"version":3,"at":2,"edited_by":"agent_refresh","agent":"claude-code","char_delta":-4,"sources_added":1,"sources_removed":0}"#,
        )
        .unwrap();
        assert_eq!(new.agent.as_deref(), Some("claude-code"));
        assert_eq!(
            (new.char_delta, new.sources_added, new.sources_removed),
            (Some(-4), Some(1), Some(0))
        );
    }

    /// UX-HIST-1: a changelog holding the old nightly "How I work" entry
    /// (`timestamp`, `summary`, no `version` or `at`) still parses; the
    /// entries around it are kept whole.
    #[test]
    fn ux_hist_1_a_legacy_nightly_rules_entry_does_not_break_the_changelog() {
        let raw = r#"[
            {"version":2,"at":10,"edited_by":"agent_refresh","delta_summary":"accepted"},
            {"timestamp":20,"edited_by":"agent_refresh","summary":"Wenlan maintained approved working rules"},
            {"version":3,"timestamp":30,"edited_by":"agent_refresh","summary":"kept"},
            {"version":4,"at":40,"edited_by":"manual_edit"}
        ]"#;
        let entries = PageChangelogEntry::parse_changelog(raw).unwrap();
        let shape: Vec<_> = entries
            .iter()
            .map(|e| {
                (
                    e.version,
                    e.at,
                    e.edited_by.as_str(),
                    e.delta_summary.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                (2, 10, "agent_refresh", Some("accepted")),
                (3, 30, "agent_refresh", Some("kept")),
                (4, 40, "manual_edit", None),
            ]
        );
        assert!(PageChangelogEntry::parse_changelog("").unwrap().is_empty());
        assert!(PageChangelogEntry::parse_changelog("[]")
            .unwrap()
            .is_empty());
        assert!(PageChangelogEntry::parse_changelog("{not json").is_err());
    }
}

#[cfg(test)]
mod queue_status_tests {
    use super::*;

    #[test]
    fn status_response_defaults_queue_to_idle_when_absent() {
        // Old daemons omit `queue` entirely — it must default to Idle so the
        // wire change stays additive (a new client reads an old response).
        let json =
            r#"{"is_running":true,"files_indexed":0,"files_total":0,"sources_connected":[]}"#;
        let parsed: StatusResponse = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.queue, QueueStatus::IDLE);
        assert_eq!(
            parsed.on_device_inference,
            OnDeviceInferenceStatus::default()
        );
    }

    #[test]
    fn on_device_inference_status_round_trips_vulkan_device_and_fallback() {
        let status = OnDeviceInferenceStatus {
            backend: "vulkan".into(),
            device: Some("NVIDIA GeForce RTX 3060 Laptop GPU".into()),
            device_index: Some(2),
            gpu_layers: 99,
            fallback_reason: None,
        };
        let json = serde_json::to_string(&status).unwrap();
        let parsed: OnDeviceInferenceStatus = serde_json::from_str(&json).unwrap();

        assert_eq!(parsed, status);
        assert!(json.contains("\"backend\":\"vulkan\""));
        assert!(json.contains("RTX 3060"));

        let fallback: OnDeviceInferenceStatus = serde_json::from_str(
            r#"{"backend":"cpu","gpu_layers":0,"fallback_reason":"Vulkan context creation failed"}"#,
        )
        .unwrap();
        assert_eq!(fallback.backend, "cpu");
        assert_eq!(
            fallback.fallback_reason.as_deref(),
            Some("Vulkan context creation failed")
        );
    }

    #[test]
    fn queue_status_paused_round_trips_with_reason_and_retry() {
        let s = QueueStatus::Paused {
            reason: "analysis LLM failed".into(),
            pending: 2,
            next_retry_at: Some(1_712_678_400),
            failed: None,
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"state\":\"paused\""), "got: {json}");
        assert!(
            json.contains("\"reason\":\"analysis LLM failed\""),
            "got: {json}"
        );
        assert!(json.contains("\"next_retry_at\":1712678400"), "got: {json}");
        assert_eq!(serde_json::from_str::<QueueStatus>(&json).unwrap(), s);
    }

    #[test]
    fn queue_status_active_round_trips() {
        let s = QueueStatus::Active {
            pending: 3,
            failed: None,
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"state\":\"active\""), "got: {json}");
        assert!(json.contains("\"pending\":3"), "got: {json}");
        assert_eq!(serde_json::from_str::<QueueStatus>(&json).unwrap(), s);
    }

    #[test]
    fn queue_status_idle_serializes_state_only() {
        let json = serde_json::to_string(&QueueStatus::IDLE).unwrap();
        assert_eq!(json, r#"{"state":"idle"}"#);
    }

    #[test]
    fn queue_status_carries_failed_documents_beside_its_state() {
        let s = QueueStatus::Idle {
            failed: Some(QueueFailed {
                count: 1,
                reason: Some("source page write failed".into()),
            }),
        };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(
            json,
            r#"{"state":"idle","failed":{"count":1,"reason":"source page write failed"}}"#
        );
        assert_eq!(serde_json::from_str::<QueueStatus>(&json).unwrap(), s);
        // A daemon from before `failed` existed still reads.
        assert_eq!(
            serde_json::from_str::<QueueStatus>(r#"{"state":"active","pending":2}"#).unwrap(),
            QueueStatus::Active {
                pending: 2,
                failed: None
            }
        );
    }
}

#[cfg(test)]
mod reranker_status_tests {
    use super::*;

    #[test]
    fn status_response_defaults_reranker_to_disabled() {
        // Old daemons omit reranker AND the newer reranker_light/reranker_mode fields
        // entirely — all three must default cleanly (additive wire change, no break).
        let json =
            r#"{"is_running":true,"files_indexed":0,"files_total":0,"sources_connected":[]}"#;
        let parsed: StatusResponse = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.reranker, RerankerStatus::Disabled);
        assert_eq!(parsed.reranker_light, RerankerStatus::Disabled);
        assert_eq!(parsed.reranker_mode, "");
        assert_eq!(parsed.embedding_model, EmbeddingModelStatus::Ready);
    }

    #[test]
    fn status_response_roundtrips_per_path_reranker() {
        let s = StatusResponse {
            is_running: true,
            fix_tool: None,
            fix_codex_held_back: false,
            files_indexed: 0,
            files_total: 0,
            sources_connected: vec![],
            queue: QueueStatus::IDLE,
            compile_queue: QueueStatus::IDLE,
            reranker: RerankerStatus::Active {
                model_id: "BGERerankerBase".into(),
            },
            reranker_light: RerankerStatus::Active {
                model_id: "JINARerankerV1TurboEn".into(),
            },
            reranker_mode: "full".into(),
            on_device_inference: OnDeviceInferenceStatus::default(),
            embedding_model: EmbeddingModelStatus::Unavailable {
                reason: "offline".into(),
            },
            capabilities: vec!["default_save_space".into()],
            truth: None,
            files_mirror: None,
            daily_backup: None,
        };
        let json = serde_json::to_string(&s).unwrap();
        let parsed: StatusResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.reranker, s.reranker);
        assert_eq!(parsed.reranker_light, s.reranker_light);
        assert_eq!(parsed.reranker_mode, "full");
        assert_eq!(parsed.embedding_model, s.embedding_model);
    }

    #[test]
    fn reranker_status_active_roundtrips() {
        let s = RerankerStatus::Active {
            model_id: "BGERerankerBase".into(),
        };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<RerankerStatus>(&json).unwrap(), s);
        assert!(json.contains("\"state\":\"active\""));
    }
}

#[cfg(test)]
mod search_memory_response_tests {
    use super::SearchMemoryResponse;

    /// Old daemon responses (no `supplemental_pages` key) must deserialize
    /// successfully with `supplemental_pages == None`.  This locks in the
    /// back-compat guarantee: clients talking to an older daemon never see a
    /// deserialization error.
    #[test]
    fn back_compat_missing_supplemental_pages_is_none() {
        let json = r#"{"results":[],"took_ms":1.0}"#;
        let resp: SearchMemoryResponse = serde_json::from_str(json).expect("should deserialize");
        assert!(
            resp.supplemental_pages.is_none(),
            "should be None when key absent"
        );
        assert_eq!(resp.took_ms, 1.0);
    }

    /// `supplemental_pages` absent means the field is omitted on the wire
    /// (skip_serializing_if = "Option::is_none").
    #[test]
    fn none_supplemental_pages_not_serialized() {
        let resp = SearchMemoryResponse {
            words_only: false,
            linked_pages: None,
            results: vec![],
            took_ms: 2.0,
            supplemental_pages: None,
        };
        let json = serde_json::to_string(&resp).expect("serialize");
        assert!(
            !json.contains("supplemental_pages"),
            "None field must be omitted from wire: {}",
            json
        );
    }

    /// When pages are present they round-trip correctly.
    #[test]
    fn some_supplemental_pages_round_trips() {
        let json = r#"{"results":[],"took_ms":0.5,"supplemental_pages":[]}"#;
        let resp: SearchMemoryResponse = serde_json::from_str(json).expect("deserialize");
        assert!(
            resp.supplemental_pages.is_some(),
            "supplemental_pages should be Some"
        );
        assert!(
            resp.supplemental_pages.unwrap().is_empty(),
            "empty array should deserialize to empty vec"
        );
    }
}

#[cfg(test)]
mod search_response_tests {
    use super::SearchResponse;

    /// Old daemon responses (no `supplemental_pages` key) must deserialize
    /// successfully with `supplemental_pages == None`. Back-compat guarantee:
    /// a client built against the new wire type can still read an older
    /// `/api/search` response that predates the additive page field.
    #[test]
    fn back_compat_missing_supplemental_pages_is_none() {
        let json = r#"{"results":[],"took_ms":1.0}"#;
        let resp: SearchResponse = serde_json::from_str(json).expect("should deserialize");
        assert!(
            resp.supplemental_pages.is_none(),
            "should be None when key absent"
        );
        assert_eq!(resp.took_ms, 1.0);
    }

    /// `supplemental_pages == None` is omitted on the wire
    /// (skip_serializing_if = "Option::is_none").
    #[test]
    fn none_supplemental_pages_not_serialized() {
        let resp = SearchResponse {
            results: vec![],
            took_ms: 2.0,
            supplemental_pages: None,
        };
        let json = serde_json::to_string(&resp).expect("serialize");
        assert!(
            !json.contains("supplemental_pages"),
            "None field must be omitted from wire: {}",
            json
        );
    }

    /// When pages are present they round-trip correctly.
    #[test]
    fn some_supplemental_pages_round_trips() {
        let json = r#"{"results":[],"took_ms":0.5,"supplemental_pages":[]}"#;
        let resp: SearchResponse = serde_json::from_str(json).expect("deserialize");
        assert!(
            resp.supplemental_pages.is_some(),
            "supplemental_pages should be Some"
        );
        assert!(
            resp.supplemental_pages.unwrap().is_empty(),
            "empty array should deserialize to empty vec"
        );
    }
}

/// What a successful page review records, and what a retry of it replays.
///
/// This is the whole of §7's allowed payload and nothing else: protocol
/// version, nonce **digest**, verification time, the page version and content
/// digest the human actually read, and caller/operation identity. No HMAC, no
/// raw nonce, no secret — which is why this type can be stored as the receipt,
/// returned in the response, and logged, all from one shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageReviewReceipt {
    pub page_id: String,
    pub human_reviewed: bool,
    /// The version the digest below belongs to, read from the row rather than
    /// taken from the request.
    pub reviewed_page_version: i64,
    pub reviewed_page_digest: String,
    pub protocol_version: u32,
    pub nonce_digest: String,
    pub verified_at: i64,
    pub caller_id: String,
    pub operation_id: String,
}

#[cfg(test)]
mod manual_page_projection_compatibility_tests {
    use super::*;

    #[test]
    fn committed_save_with_pending_projection_decodes_as_saved_for_existing_clients() {
        let response = ManualPageWriteResponse {
            basis_confirm: None,
            sources_put_back: None,
            ok: true,
            projection_status: PageProjectionStatus::Pending,
            projection_error: Some("external edit preserved".into()),
            skipped_tools: Vec::new(),
        };
        let json = serde_json::to_value(response).unwrap();
        let old: PageWriteResponse = serde_json::from_value(json.clone()).unwrap();
        assert!(old.ok && !old.gated);
        assert!(old.revision_card_id.is_none());
        let typed: ManualPageWriteResponse = serde_json::from_value(json).unwrap();
        assert_eq!(typed.projection_status, PageProjectionStatus::Pending);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnowledgeFolderEntry {
    pub path: String,
    pub parent_path: String,
    pub name: String,
    /// Why this folder keeps its name and place: `space`, `team`, `vault` or
    /// `section` (Rules, Skills). Absent on a folder the person may rename.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_by: Option<String>,
    /// The name of that Space, team, vault or section.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_name: Option<String>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct KnowledgeFoldersResponse {
    pub folders: Vec<KnowledgeFolderEntry>,
    pub truncated: bool,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct CreateKnowledgeFolderResponse {
    pub path: String,
    /// The folder was there before this call.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub existed: bool,
}
/// Where the renamed folder is now.
#[derive(Debug, Serialize, Deserialize)]
pub struct RenameKnowledgeFolderResponse {
    pub path: String,
}
/// The deleted folder, and how many of its pages went to Archived pages.
#[derive(Debug, Serialize, Deserialize)]
pub struct DeleteKnowledgeFolderResponse {
    pub path: String,
    pub archived_pages: usize,
    /// Each page this archived, and the version that left it at.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub archived: Vec<(String, i64)>,
    /// Nothing was deleted: these pages are in it, and the person is asked first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ask_about: Vec<String>,
    /// How many pages in it are still being written, those in `ask_about`
    /// included. They are kept as they are, outside the folder.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub drafts: usize,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct MovePageResponse {
    pub storage_path: String,
}

#[cfg(test)]
mod page_write_response_warnings_tests {
    use super::*;

    #[test]
    fn warnings_are_omitted_when_empty_and_old_bodies_still_parse() {
        let old: PageWriteResponse = serde_json::from_str(r#"{"ok":true}"#).unwrap();
        assert!(old.warnings.is_empty());
        assert_eq!(old.write_outcome, None);
        let quiet = serde_json::to_value(&old).unwrap();
        assert!(quiet.get("warnings").is_none(), "{quiet}");
        assert!(quiet.get("write_outcome").is_none());
        let unchanged: PageWriteResponse =
            serde_json::from_str(r#"{"ok":true,"write_outcome":"unchanged"}"#).unwrap();
        assert_eq!(unchanged.write_outcome, Some(PageWriteOutcome::Unchanged));

        let warned = PageWriteResponse {
            warnings: vec!["code_basis was not recorded".into()],
            ..old
        };
        let value = serde_json::to_value(&warned).unwrap();
        assert_eq!(value["warnings"][0], "code_basis was not recorded");
    }
}

/// `GET /api/fs/folder-check?path=…`: what is at a path the person typed on
/// the owner's web build, which has no folder dialog. `path` is the absolute,
/// resolved path (a leading `~` expanded, links followed) when something is
/// there, and `null` when nothing is.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FolderCheckResponse {
    pub exists: bool,
    pub is_dir: bool,
    pub path: Option<String>,
    pub readable: bool,
}

#[cfg(test)]
mod restore_page_error_code_tests {
    use super::RestorePageErrorCode;

    #[test]
    fn restore_page_error_codes_serialize_as_their_wire_names() {
        for code in [
            RestorePageErrorCode::PageVersionConflict,
            RestorePageErrorCode::PageTitleTaken,
            RestorePageErrorCode::PageNotArchived,
            RestorePageErrorCode::PageTitleFixed,
            RestorePageErrorCode::PageNotRestorable,
        ] {
            assert_eq!(serde_json::to_value(code).unwrap(), code.as_str());
        }
    }
}

pub const PAGE_STOPPED: &str = "The person stopped AI tools from reading this page.";
