// SPDX-License-Identifier: Apache-2.0
//! Core memory data types — search results, items, stats, profiles, agents, spaces.

use serde::{Deserialize, Serialize};

/// The id a search result carries as its Space when the memory is in none
/// (`wenlan-core`'s `UNFILED_SPACE_ID`).
pub const UNFILED_SPACE_ID: &str = "00000000-0000-4000-8000-000000000001";

/// How many matches of the whole library a recall looks through for ones saved
/// in no Space. Asked of the whole library, not of "no Space" alone: only there
/// is a memory left out when a newer one in a Space replaced it.
pub const UNFILED_PROBE_LIMIT: usize = 50;

/// A preference or a fact about the person belongs to no project, so no folder
/// picks its Space (UX-CLI-5).
pub fn about_the_person(memory_type: Option<&str>) -> bool {
    matches!(memory_type.map(str::trim), Some("preference" | "identity"))
}

/// How many facts about the person join a recall that is already full.
const ABOUT_THE_PERSON_EXTRA: usize = 2;

/// The memories saved in no Space among `found`, best first, that join the
/// `shown` results of a recall for `limit` in a Space only the folder picked
/// (UX-CLI-5). They fill it up, because the Space may be newer than they are.
/// A full one still gets what is about the person when it is among the `limit`
/// best matches of the whole library.
pub fn saved_in_no_space(
    found: Vec<SearchResult>,
    limit: usize,
    shown: usize,
) -> Vec<SearchResult> {
    let room = limit.saturating_sub(shown);
    let mut kept = Vec::new();
    for (rank, hit) in found.into_iter().enumerate() {
        let unfiled = hit
            .space
            .as_deref()
            .is_none_or(|space| space.is_empty() || space == UNFILED_SPACE_ID);
        let extra = rank < limit
            && kept.len() < ABOUT_THE_PERSON_EXTRA
            && about_the_person(hit.memory_type.as_deref());
        if hit.source == "memory" && unfiled && (kept.len() < room || extra) {
            kept.push(hit);
        }
    }
    kept
}

/// A search result from hybrid (vector + FTS) search.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchResult {
    pub id: String,
    pub content: String,
    pub source: String,
    pub source_id: String,
    pub title: String,
    pub url: Option<String>,
    pub chunk_index: i32,
    pub last_modified: i64,
    pub score: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunk_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub semantic_unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_type: Option<String>,
    #[serde(default, alias = "domain", skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stability: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// T8 salience prior: per-memory importance 1-10 (NULL = unrated). Read into
    /// the ranking formula only when `WENLAN_ENABLE_SALIENCE_PRIOR` is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub importance: Option<u8>,
    /// Event timestamp (unix seconds) the memory describes, when extractable.
    /// Read into the temporal SOFT boost only when `WENLAN_ENABLE_TEMPORAL_SOFT_BOOST`
    /// is on; NULL (undated) rows stay neutral.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_date: Option<i64>,
    #[serde(default)]
    pub is_archived: bool,
    #[serde(default)]
    pub is_recap: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structured_fields: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retrieval_cue: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_text: Option<String>,
    /// Stable hash of the source document/file when a row comes from multi-chunk
    /// document ingest. Capture memories and legacy rows leave this unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    /// Raw RRF score before normalization -- for absolute relevance gating.
    #[serde(default)]
    pub raw_score: f32,
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub pending_revision: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged_from: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_delta_summary: Option<String>,
    /// For a note hit: its bases that are not `ok`. Empty for memories and for
    /// notes with nothing outstanding.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub basis: Vec<crate::page_basis::BasisRef>,
    /// For a note hit: its code bases that are not `ok`. Empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_basis: Vec<crate::code_basis::CodeBasisRef>,
    /// For a page hit: something the page relies on changed and the page has
    /// not been brought up to date yet, or a suggestion to correct it waits for
    /// the person's answer, so it may say what is no longer true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting_for_update: bool,
    /// For a memory hit: it only says what the person asked or left open. It is
    /// not a fact and nothing was decided.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open_question: bool,
    /// For a page hit: the section of the page that matched best.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_section: Option<crate::pages::PageSectionHit>,
    /// Why a memory is on hold (UX-MEM-7). Only the person's own search
    /// returns held memories; AI tools are never given them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_hold: Option<String>,
}

/// What an AI tool is told about a memory marked `open_question`.
pub const OPEN_QUESTION_NOTE: &str = "The user only asked this or left it open. It is not a fact \
     and nothing was decided: never state it, or what it takes for granted, as true.";

/// A full memory item with all metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryItem {
    pub source_id: String,
    pub title: String,
    pub content: String,
    pub summary: Option<String>,
    pub memory_type: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
    pub source_agent: Option<String>,
    pub confidence: Option<f32>,
    pub confirmed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stability: Option<String>,
    pub pinned: bool,
    pub supersedes: Option<String>,
    pub last_modified: i64,
    pub chunk_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// True when an `'archive'`-mode superseder replaced this row. Such a row
    /// stays listed — `'archive'` keeps the predecessor visible but muted — and
    /// the UI fades and labels it. Distinct from `supersede_mode`, which is this
    /// row's behaviour toward the rows *it* supersedes. Parity with
    /// `SearchResult::is_archived`.
    #[serde(default)]
    pub is_archived: bool,
    #[serde(default)]
    pub is_recap: bool,
    pub enrichment_status: String,
    pub supersede_mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structured_fields: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retrieval_cue: Option<String>,
    pub access_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_text: Option<String>,
    #[serde(default = "default_version")]
    pub version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changelog: Option<String>,
    #[serde(default)]
    pub pending_revision: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged_from: Option<Vec<String>>,
    /// The agent session (`ses_...`) that wrote this memory, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// True when this row is an imported chat turn: the conversation's
    /// original text, not a fact, preference, identity or decision the person
    /// holds. Surfaces label it as conversation text and never offer to type
    /// or confirm it (UX-ADD-4).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub conversation_text: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_hold: Option<String>,
}

fn default_version() -> i64 {
    1
}

/// Per-step enrichment outcome for diagnostics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichmentStepStatus {
    pub step: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub attempts: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_version: Option<i64>,
}

/// Response for GET /api/memory/{id}/enrichment-status.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichmentStatusResponse {
    pub source_id: String,
    pub summary: String,
    pub steps: Vec<EnrichmentStepStatus>,
}

/// A single item in a version chain.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryVersionItem {
    pub source_id: String,
    pub title: String,
    pub content: String,
    pub memory_type: Option<String>,
    pub confirmed: bool,
    pub supersedes: Option<String>,
    pub last_modified: i64,
}

/// Aggregate memory statistics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryStats {
    pub total: u64,
    pub new_today: u64,
    pub confirmed: u64,
    pub domains: Vec<DomainInfo>,
    #[serde(default)]
    pub by_type: Vec<TypeBreakdown>,
    #[serde(default)]
    pub entity_linked: u64,
    #[serde(default)]
    pub enrichment_pending: u64,
    /// Memories first saved since midnight on the daemon's computer. Unlike
    /// `new_today`, a later edit, imported chat text and recaps don't count.
    /// Absent from a daemon that doesn't count them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_today: Option<u64>,
}

/// Count breakdown by memory type.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TypeBreakdown {
    pub memory_type: String,
    pub count: u64,
}

/// Count breakdown by space.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DomainInfo {
    pub name: String,
    pub count: u64,
}

/// File/document info as shown in list views.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexedFileInfo {
    #[serde(default)]
    pub source_lifecycle: crate::source_lifecycle::SourceLifecycleSummary,
    pub source_id: String,
    pub title: String,
    pub source: String,
    pub url: Option<String>,
    pub chunk_count: u64,
    pub last_modified: i64,
    pub summary: Option<String>,
    #[serde(default)]
    pub processing: bool,
    pub memory_type: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
    pub source_agent: Option<String>,
    pub confidence: Option<f32>,
    pub confirmed: Option<bool>,
    pub stability: Option<String>,
    pub pinned: bool,
    /// Unix timestamp (seconds) when the memory was first created.
    /// Populated from the `memories.created_at` column (migration 21).
    /// Defaults to 0 for rows from before migration 21.
    #[serde(default)]
    pub created_at: i64,
    /// The full memory content. Populated by `list_filtered_confirmed` for
    /// unconfirmed-review surfaces. Empty string when the producer did not
    /// include it (e.g. aggregate file-list queries).
    #[serde(default)]
    pub content: String,
    /// True when an `'archive'`-mode superseder replaced this row. Same meaning
    /// as `MemoryItem::is_archived`, which `POST /api/memory/list` responses are
    /// converted into for the UI. `false` from producers that do not compute it
    /// (e.g. `list_indexed_files`, a raw file inventory with no superseder test).
    #[serde(default)]
    pub is_archived: bool,
    /// True for an imported chat turn: the conversation's original text, not
    /// a fact, preference, identity or decision the person holds. Same
    /// meaning as `MemoryItem::conversation_text` (UX-ADD-4). `false` from
    /// older daemons.
    #[serde(default)]
    pub conversation_text: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_hold: Option<String>,
}

/// Home dashboard statistics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeStats {
    pub total: u64,
    pub new_today: u64,
    pub confirmed: u64,
    pub total_ingested: u64,
    pub active_insights: u64,
    pub distilled_today: u64,
    pub distilled_all: u64,
    pub sources_archived: u64,
    pub times_served_today: u64,
    pub words_saved_today: u64,
    pub times_served_week: u64,
    pub words_saved_week: u64,
    pub times_served_all: u64,
    pub words_saved_all: u64,
    pub corrections_active: u64,
    pub top_memories: Vec<TopMemory>,
}

/// A top-accessed memory for the home dashboard.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopMemory {
    pub source_id: String,
    pub content: String,
    pub memory_type: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
    pub times_retrieved: u64,
}

/// A session snapshot — a compact summary of a contiguous working session.
///
/// Wire format for `GET /api/snapshots`. Mirrors `SessionSnapshotRow` in
/// wenlan-core/db.rs but lives here so wenlan-types can stay the single
/// source of truth for HTTP boundary shapes (and because capture_count is
/// serialized as a JSON number rather than a Rust `usize`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub id: String,
    pub activity_id: String,
    pub started_at: i64,
    pub ended_at: i64,
    pub primary_apps: Vec<String>,
    pub summary: String,
    pub tags: Vec<String>,
    pub capture_count: u64,
}

/// A single capture belonging to a snapshot.
///
/// Wire format for `GET /api/snapshots/{id}/captures`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotCapture {
    pub source_id: String,
    pub app_name: String,
    pub window_title: String,
    pub timestamp: i64,
    pub source: String,
}

/// A snapshot capture enriched with full chunk content + LLM summary.
///
/// Wire format for `GET /api/snapshots/{id}/captures-with-content`. The
/// frontend uses this to render the snapshot detail panel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotCaptureWithContent {
    pub source_id: String,
    pub app_name: String,
    pub window_title: String,
    pub timestamp: i64,
    pub source: String,
    pub content: String,
    pub summary: Option<String>,
}

/// User profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub bio: Option<String>,
    pub avatar_path: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// An agent connection record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConnection {
    pub id: String,
    /// Canonical technical identifier (lowercase, hyphen-case). Matches the
    /// `x-agent-name` HTTP header sent by the client. This is the value used
    /// for attribution and filtering — treat it as the primary key.
    pub name: String,
    /// Human-readable name shown in UI. If None, the frontend falls back to
    /// `KNOWN_CLIENT_DISPLAY_NAMES[name]` and then to `name` itself.
    #[serde(default)]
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

/// An agent activity log entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentActivityRow {
    pub id: i64,
    pub timestamp: i64,
    pub agent_name: String,
    pub action: String,
    pub memory_ids: Option<String>,
    pub query: Option<String>,
    pub detail: Option<String>,
    pub memory_titles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opens: Vec<ActivityOpenItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityOpenItem {
    pub kind: ActivityOpenKind,
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityOpenKind {
    Page,
    Memory,
}

/// A space (domain grouping).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub suggested: bool,
    pub starred: bool,
    #[serde(default)]
    pub is_default: bool,
    pub sort_order: i64,
    pub memory_count: u64,
    pub entity_count: u64,
    pub created_at: f64,
    pub updated_at: f64,
    /// When an AI tool last wrote down where work here stands, in Unix
    /// seconds. Absent when none did, or where private counts are left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worked_at: Option<i64>,
}

/// A rejected memory entry for quality gate diagnostics.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RejectionRecord {
    pub id: String,
    pub content: String,
    pub source_agent: Option<String>,
    pub rejection_reason: String,
    pub rejection_detail: Option<String>,
    pub similarity_score: Option<f64>,
    pub similar_to_source_id: Option<String>,
    pub created_at: i64,
}

/// An event describing when an agent retrieved pages/memories from Wenlan.
///
/// Backs Zone 4 of the home page ("Where Claude leaned on you") — a proof
/// surface showing which pages were pulled into an agent's context and
/// when, giving the user evidence their curated knowledge is in use.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RetrievalEvent {
    pub timestamp_ms: i64,
    pub agent_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default)]
    pub page_titles: Vec<String>,
    /// Stable page IDs corresponding 1:1 with `page_titles`.
    /// Used by the UI to navigate directly by ID rather than doing a
    /// fragile title lookup. Empty on legacy events recorded before this
    /// field was added; the UI falls back to the title-match path in that case.
    #[serde(default)]
    pub page_ids: Vec<String>,
    #[serde(default)]
    pub memory_snippets: Vec<String>,
}

/// The kind of change that happened to a page.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PageChangeKind {
    Created,
    Revised,
    Merged,
    /// The page was archived; `edited_by` names who, when recorded.
    Archived,
    /// The page was put back from the archive; `edited_by` as for `Archived`.
    Restored,
}

/// A change event for a page — feeds the home page delta zones.
///
/// Backs Zones 1 and 3 of the home page: surfacing newly created, revised,
/// or merged pages so the user sees their knowledge base evolving.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PageChange {
    pub page_id: String,
    pub title: String,
    pub change_kind: PageChangeKind,
    pub changed_at_ms: i64,
    /// Who wrote the version that made this change (`page_history.edited_by`:
    /// `human`, an agent name, `shared_person:<member>`, ...). Absent when the
    /// page keeps no history row for its current version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_by: Option<String>,
    /// How many sentences that version changed against the one before it: the
    /// larger of sentences added and sentences removed. Absent for a new page
    /// or when either version is missing from history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_sentences: Option<u32>,
    /// The AI tool behind an `agent_refresh` change, as its changelog entry
    /// names it. Absent for any other writer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

/// One stored page version in the per-version recent changes feed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PageVersionChange {
    pub page_id: String,
    pub title: String,
    pub version: i64,
    pub at: i64,
    pub edited_by: String,
    /// For the person's saves listed as one change (UX-HIST-3): the first
    /// version of the run. `version` is its last. None for a single version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_version: Option<i64>,
    /// For such a run: when its first save was made. None for a single version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_at: Option<i64>,
}

/// The kind of item in a recent-activity feed entry.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    Page,
    Memory,
}

/// A badge summarising what changed since the user last saw an item.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActivityBadge {
    New,
    Revised,
    Refined,
    Growing { added: u32 },
    NeedsReview,
    None,
}

/// A single entry in the home-page recent-activity feed.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RecentActivityItem {
    pub kind: ActivityKind,
    pub id: String,
    pub title: String,
    pub snippet: Option<String>,
    pub timestamp_ms: u64,
    pub badge: ActivityBadge,
}

#[cfg(test)]
mod indexed_file_info_created_at_test {
    use super::*;

    fn make_info(created_at: i64) -> IndexedFileInfo {
        IndexedFileInfo {
            source_lifecycle: Default::default(),
            source_id: "mem_abc".into(),
            title: "Title".into(),
            source: "memory".into(),
            url: None,
            chunk_count: 1,
            last_modified: 1000,
            summary: None,
            processing: false,
            memory_type: None,
            space: None,
            source_agent: None,
            confidence: None,
            confirmed: None,
            stability: None,
            pinned: false,
            created_at,
            content: String::new(),
            is_archived: false,
            conversation_text: false,
            on_hold: None,
        }
    }

    #[test]
    fn created_at_serializes_in_json() {
        let info = make_info(1234);
        let s = serde_json::to_string(&info).unwrap();
        assert!(s.contains("\"created_at\":1234"), "got: {s}");
    }

    #[test]
    fn created_at_defaults_to_zero_when_missing() {
        let json = r#"{"source_id":"x","title":"T","source":"memory","url":null,
            "chunk_count":1,"last_modified":1000,"processing":false,
            "memory_type":null,"space":null,"source_agent":null,
            "confidence":null,"confirmed":null,"stability":null,"pinned":false}"#;
        let info: IndexedFileInfo = serde_json::from_str(json).unwrap();
        assert_eq!(info.created_at, 0);
    }

    #[test]
    fn content_round_trips() {
        let mut info = make_info(9999);
        info.content = "memory body".to_string();
        let json = serde_json::to_string(&info).unwrap();
        let back: IndexedFileInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(back.content, "memory body");
    }

    #[test]
    fn content_defaults_to_empty_when_missing() {
        let json = r#"{"source_id":"x","title":"T","source":"memory","url":null,
            "chunk_count":1,"last_modified":1000,"processing":false,
            "memory_type":null,"space":null,"source_agent":null,
            "confidence":null,"confirmed":null,"stability":null,"pinned":false}"#;
        let info: IndexedFileInfo = serde_json::from_str(json).unwrap();
        assert_eq!(info.content, "");
    }

    #[test]
    fn legacy_domain_alias_deserializes_to_space() {
        let json = r#"{"source_id":"x","title":"T","source":"memory","url":null,
            "chunk_count":1,"last_modified":1000,"processing":false,
            "memory_type":null,"domain":"work","source_agent":null,
            "confidence":null,"confirmed":null,"stability":null,"pinned":false}"#;
        let info: IndexedFileInfo =
            serde_json::from_str(json).expect("legacy domain key should deserialize");
        assert_eq!(
            info.space.as_deref(),
            Some("work"),
            "alias should map domain -> space"
        );
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn ux_cli_5_a_full_recall_still_finds_what_you_prefer() {
        use super::{saved_in_no_space, SearchResult, UNFILED_SPACE_ID};
        let hit = |id: &str, space: &str, kind: &str| SearchResult {
            source_id: id.into(),
            source: "memory".into(),
            space: Some(space.into()),
            memory_type: Some(kind.into()),
            ..Default::default()
        };
        let found = || {
            vec![
                hit("here", "acme-api", "fact"),
                hit("loose", UNFILED_SPACE_ID, "fact"),
                hit("liked", UNFILED_SPACE_ID, "preference"),
                hit("weak", UNFILED_SPACE_ID, "preference"),
            ]
        };
        let ids = |shown| -> Vec<String> {
            saved_in_no_space(found(), 3, shown)
                .into_iter()
                .map(|hit| hit.source_id)
                .collect()
        };
        assert_eq!(ids(3), ["liked"], "full: only a good match about you");
        assert_eq!(ids(2), ["loose", "liked"]);
        assert_eq!(ids(0), ["loose", "liked", "weak"]);
    }

    #[test]
    fn activity_badge_serializes_as_tagged_enum() {
        use super::ActivityBadge;
        assert_eq!(
            serde_json::to_string(&ActivityBadge::New).unwrap(),
            r#"{"kind":"new"}"#
        );
        assert_eq!(
            serde_json::to_string(&ActivityBadge::Refined).unwrap(),
            r#"{"kind":"refined"}"#
        );
        assert_eq!(
            serde_json::to_string(&ActivityBadge::Revised).unwrap(),
            r#"{"kind":"revised"}"#
        );
        assert_eq!(
            serde_json::to_string(&ActivityBadge::NeedsReview).unwrap(),
            r#"{"kind":"needs_review"}"#
        );
        assert_eq!(
            serde_json::to_string(&ActivityBadge::None).unwrap(),
            r#"{"kind":"none"}"#
        );
        assert_eq!(
            serde_json::to_string(&ActivityBadge::Growing { added: 3 }).unwrap(),
            r#"{"kind":"growing","added":3}"#
        );
    }

    #[test]
    fn recent_activity_item_round_trips() {
        use super::{ActivityBadge, ActivityKind, RecentActivityItem};
        let item = RecentActivityItem {
            kind: ActivityKind::Memory,
            id: "mem_abc".into(),
            title: "A memory".into(),
            snippet: Some("Snippet text".into()),
            timestamp_ms: 1_776_000_000_000,
            badge: ActivityBadge::New,
        };
        let s = serde_json::to_string(&item).unwrap();
        let back: RecentActivityItem = serde_json::from_str(&s).unwrap();
        assert_eq!(back.id, "mem_abc");
        assert!(matches!(back.kind, ActivityKind::Memory));
        assert!(matches!(back.badge, ActivityBadge::New));
    }

    #[test]
    fn retrieval_event_includes_memory_snippets() {
        use super::RetrievalEvent;
        let evt = RetrievalEvent {
            timestamp_ms: 1,
            agent_name: "claude-code".into(),
            query: None,
            page_titles: vec![],
            page_ids: vec![],
            memory_snippets: vec!["The first line of the memory".into()],
        };
        let s = serde_json::to_string(&evt).unwrap();
        assert!(s.contains("memory_snippets"));
    }
}

/// What the person runs in their own terminal to settle a memory on hold.
pub const HELD_DECIDE_COMMAND: &str = "wenlan memories decide";

/// Extract the tool and its exact note from the reason written by the importer.
pub fn tool_disagreement(reason: &str) -> Option<(&str, Option<&str>)> {
    let (tool, note) = disagreement_parts(reason)?;
    // Older imports cut notes at 200 characters without marking the cut.
    Some((
        tool,
        note.filter(|text| !text.trim().is_empty() && text.chars().count() != 200),
    ))
}

/// Return a bounded preview and the number of characters omitted.
pub fn shortened(text: &str) -> Option<(String, usize)> {
    let total = text.chars().count();
    if total <= 400 && text.lines().count() <= 5 {
        return None;
    }
    let preview: String = text
        .split_inclusive('\n')
        .take(5)
        .flat_map(str::chars)
        .take(400)
        .collect();
    let omitted = total - preview.chars().count();
    Some((preview, omitted))
}

fn disagreement_parts(reason: &str) -> Option<(&str, Option<&str>)> {
    let (tool, rest) = reason.split_once(" remembers it differently")?;
    if tool.is_empty() {
        return None;
    }
    match rest {
        "." | "" => Some((tool, None)),
        _ => Some((tool, Some(rest.strip_prefix(": ")?))),
    }
}

/// The line every text interface (AI tools, the CLI) shows for a memory on
/// hold: both versions (what Wenlan has, `held`, and what the tool now
/// says), that no AI tool gets it, and how you settle it in your own
/// terminal. Spoken to you, with no internal id: an AI tool relays it and
/// never takes the decision as its own (UX-MEM-7).
pub fn on_hold_line(reason: &str, held: Option<&str>) -> String {
    format!(
        "{} No AI tool gets it until you decide: run `wenlan memories decide` in your own terminal.",
        hold_versions(reason, held)
    )
}

/// The same line under a memory `wenlan memories --held` lists: the title and
/// what Wenlan has are already at the start of its entry, so the line points
/// there instead of repeating them. `held` is what Wenlan has when that
/// entry shows it cut short.
pub fn on_hold_line_listed(reason: &str, held: Option<&str>) -> String {
    let held = held.map_or(Held::Above, Held::Text);
    format!(
        "{} No AI tool gets it until you decide: run `wenlan memories decide` in your own terminal.",
        versions(reason, held)
    )
}

/// What Wenlan has, as a hold line can name it.
enum Held<'a> {
    /// Not known here.
    Unknown,
    /// Its text.
    Text(&'a str),
    /// Shown just above the line.
    Above,
}

/// Why a memory is on hold, with both versions where they are known. A
/// reason reads "<Tool> remembers it differently: <its note>" (or without
/// the note), as `MemoryTool::conflict_reason` in wenlan-core writes it.
/// Ends with a full stop; the caller adds what to do next.
pub fn hold_versions(reason: &str, held: Option<&str>) -> String {
    versions(reason, held.map_or(Held::Unknown, Held::Text))
}

fn versions(reason: &str, held: Held) -> String {
    let sentence = |text: &str| text.trim().trim_end_matches(['.', '。']).to_string();
    // What Wenlan has: the memory's first line, cut short when long.
    let held_text = match held {
        Held::Text(text) => text.lines().map(str::trim).find(|line| !line.is_empty()),
        _ => None,
    }
    .map(|line| {
        let line = sentence(line);
        if line.chars().count() > 200 {
            format!("{}…", line.chars().take(199).collect::<String>())
        } else {
            line
        }
    });
    let wenlan_has = held_text
        .as_ref()
        .map(|held| format!(" Wenlan has: {held}."))
        .unwrap_or_default();
    let reason = reason.trim();
    match disagreement_parts(reason) {
        Some((tool, note)) => {
            let raw_note = note.unwrap_or_default();
            let note = shortened(raw_note)
                .map(|(preview, omitted)| {
                    format!("{} (… {omitted} more characters)", preview.trim_end())
                })
                .unwrap_or_else(|| sentence(raw_note));
            let says = match (note.is_empty(), held) {
                (true, _) => String::new(),
                (false, Held::Above) => {
                    format!(" Wenlan has the memory above; {tool} now says: {note}.")
                }
                (false, _) => format!(" {tool} now says: {note}."),
            };
            format!("On hold: {tool} remembers it differently.{wenlan_has}{says}")
        }
        _ => format!("On hold: {}.{wenlan_has}", sentence(reason)),
    }
}

#[cfg(test)]
mod hold_line_tests {
    use super::{on_hold_line, on_hold_line_listed, tool_disagreement};

    #[test]
    fn ux_mem_7_disagreement_preserves_the_exact_newer_note() {
        assert_eq!(
            tool_disagreement("Codex remembers it differently:  first\nsecond. "),
            Some(("Codex", Some(" first\nsecond. ")))
        );
        assert_eq!(
            tool_disagreement("Claude Code remembers it differently."),
            Some(("Claude Code", None))
        );
        assert_eq!(tool_disagreement("A different reason"), None);
        assert_eq!(
            tool_disagreement("Codex remembers it differently, perhaps"),
            None
        );
        assert_eq!(
            tool_disagreement(&format!(
                "Codex remembers it differently: {}",
                "x".repeat(200)
            )),
            Some(("Codex", None))
        );
    }

    /// UX-MEM-7: a hold line speaks to you, names both versions and carries
    /// no internal id.
    #[test]
    fn ux_mem_7_a_hold_line_names_both_versions_and_no_id() {
        let line = on_hold_line(
            "Codex remembers it differently: Disk pressure no longer regrows; a shared target folder is set.",
            Some("Disk pressure regrows: no shared Cargo target folder.\nMore detail."),
        );
        assert_eq!(
            line,
            "On hold: Codex remembers it differently. Wenlan has: Disk pressure regrows: no shared Cargo target folder. Codex now says: Disk pressure no longer regrows; a shared target folder is set. No AI tool gets it until you decide: run `wenlan memories decide` in your own terminal."
        );
        for word in ["mem_", "the person", "<id>", "their"] {
            assert!(!line.contains(word), "{word}: {line}");
        }
    }

    #[test]
    fn ux_mem_7_a_listed_hold_points_to_decide() {
        let line = on_hold_line_listed("Codex remembers it differently: use npm", Some("Use pnpm"));
        assert_eq!(
            line,
            "On hold: Codex remembers it differently. Wenlan has: Use pnpm. Codex now says: use npm. No AI tool gets it until you decide: run `wenlan memories decide` in your own terminal."
        );
        // The entry above shows what Wenlan has in full: the line says so
        // instead of repeating it.
        assert_eq!(
            on_hold_line_listed("Codex remembers it differently: use npm", None),
            "On hold: Codex remembers it differently. Wenlan has the memory above; Codex now says: use npm. No AI tool gets it until you decide: run `wenlan memories decide` in your own terminal."
        );
    }

    #[test]
    fn ux_mem_7_a_hold_without_the_tools_words_or_wenlans_says_what_it_knows() {
        let bare = on_hold_line("Claude Code remembers it differently.", None);
        assert!(
            bare.starts_with("On hold: Claude Code remembers it differently. No AI tool gets it until you decide"),
            "{bare}"
        );
        let other = on_hold_line("A source corrected it.", Some(""));
        assert!(
            other.starts_with("On hold: A source corrected it. No AI tool"),
            "{other}"
        );
        let long = on_hold_line("Codex remembers it differently: x", Some(&"a".repeat(300)));
        assert!(
            long.contains(&format!("Wenlan has: {}….", "a".repeat(199))),
            "{long}"
        );
    }
}
