// SPDX-License-Identifier: Apache-2.0
//! API request types for all HTTP endpoints.

use crate::entities::EntityStatus;
use crate::WriteSpaceTarget;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// ===== Caller =====

/// Header an AI tool sends with a save the person did not ask for: a decision
/// they settled in the conversation (UX-WHO-12). It only narrows what the daemon
/// accepts, so a tool that leaves it out gains nothing.
pub const UNASKED_SAVE_HEADER: &str = "x-wenlan-unasked";

/// Header the desktop app sends on a request the person made with their own
/// gesture (delete a page, forget a memory). The daemon treats a request as
/// the person's only when it carries this header with [`PERSON_CALLER_VALUE`],
/// the person key in [`PERSON_KEY_HEADER`], and no `x-agent-name`; a request
/// without both is treated as an AI tool's, named or not. The marker alone is
/// a label any local program can write; the key is what the daemon believes
/// (see [`crate::person_key`]). The remote relay forwards neither.
pub const CALLER_HEADER: &str = "x-wenlan-caller";
/// The value of [`CALLER_HEADER`] that marks the person, in the app.
pub const PERSON_CALLER_VALUE: &str = "person";
/// A local MCP caller, never a person credential.
pub const MCP_CALLER_VALUE: &str = "ai-tool";
/// Header that carries the person key next to [`CALLER_HEADER`]. Only the
/// Wenlan app, the `wenlan` command and the page the daemon serves send it;
/// `wenlan-mcp` never does.
pub const PERSON_KEY_HEADER: &str = "x-wenlan-person-key";

// ===== Memory CRUD =====

/// Optional body for accepting an edited pending revision. Both fields are
/// required for an edit; omitting the body or sending `{}` preserves ordinary acceptance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionAcceptEditRequest {
    pub expected_content: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoreMemoryRequest {
    pub content: String,
    #[serde(default)]
    pub memory_type: Option<String>,
    #[serde(
        default,
        alias = "domain",
        skip_serializing_if = "WriteSpaceTarget::is_inherit"
    )]
    pub space: WriteSpaceTarget,
    #[serde(default)]
    pub source_agent: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub confidence: Option<f32>,
    #[serde(default)]
    pub supersedes: Option<String>,
    /// Entity name for resolution (e.g. "Alice", "PostgreSQL")
    #[serde(default)]
    pub entity: Option<String>,
    /// What `entity` is (person, project, tool, ...). With a name that no
    /// entity has yet, the daemon creates the entity and links the memory to
    /// it; without one, an unknown name is left unlinked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_type: Option<String>,
    /// Direct entity ID (bypasses name resolution)
    #[serde(default)]
    pub entity_id: Option<String>,
    #[serde(default)]
    pub structured_fields: Option<serde_json::Value>,
    #[serde(default)]
    pub retrieval_cue: Option<String>,
    /// The lines of the conversation this memory comes from, word for word,
    /// as the AI tool saw them. Kept so opening a sentence can show them when
    /// the conversation itself can't be read (UX-WHO-6). The daemon keeps at
    /// most [`crate::conversations::MAX_KEPT_SAID_LINES`] and stamps each
    /// with the save time; a caller's `at` is ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<Vec<crate::conversations::ConversationLine>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchMemoryRequest {
    pub query: String,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default)]
    pub memory_type: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
    /// Filter: return only memories written by this agent. This is not
    /// caller attribution (that travels in the `x-agent-name` header); a
    /// client that puts its own name here sees nothing but its own rows.
    #[serde(default)]
    pub source_agent: Option<String>,
    /// When `true` AND the daemon has a reranker wired (via
    /// `WENLAN_RERANKER_ENABLED=1`), results pass through a cross-encoder
    /// reranker after the embedding+FTS hybrid step. When `true` but no
    /// reranker is available, the daemon logs a warning and falls back to
    /// the plain hybrid ordering. Default `false` to preserve current
    /// behavior for callers that don't opt in.
    #[serde(default)]
    pub rerank: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NotedBy {
    Several,
    Only(String),
}

/// The project a memory belongs to, read from the folder its AI tool's note
/// was made in, or its Space's when no tool noted it (UX-MEM-11).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum MemoryProject {
    Named(String),
    /// Folders Codex makes for chats held outside any project.
    CodexChats,
    /// The home folder, a folder that only holds projects, or no folder; and
    /// a memory no tool noted that is in no Space.
    NoProject,
}

/// Where a memory sits among the topics of a sorted project (UX-MEM-12).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum MemoryTopic {
    Named(String),
    NotFiledYet,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ListMemoriesRequest {
    #[serde(default)]
    pub memory_type: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
    #[serde(default = "default_list_limit")]
    pub limit: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<bool>,
    /// Only memories on hold (UX-MEM-7).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noted_by: Option<NotedBy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<MemoryProject>,
    /// One topic of `project`, which it needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<MemoryTopic>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmRequest {
    #[serde(default = "default_confirmed")]
    pub confirmed: bool,
}

/// A person's choice in their AI tool about the two versions they saw.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HeldMemoryChoice {
    Newer,
    Keep,
    Neither,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldMemoryAnswer {
    pub source: crate::personal_rules::AiToolAnswerSource,
    pub choice: HeldMemoryChoice,
    pub shown_content: String,
    pub shown_reason: String,
}

/// The person's yes in their AI tool to archiving a page only they may.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchivePageYes {
    pub source: crate::personal_rules::AiToolAnswerSource,
    /// The page as it was when the box named it.
    pub shown_title: String,
    pub shown_space: Option<String>,
    pub shown_version: i64,
}
/// Refusal of a yes to words the memory no longer has. Fixed, so AI tools see it.
pub const WAITING_MEMORY_CHANGED: &str =
    "This memory changed or no longer waits. Ask again to see it as it is now.";

/// Refusal of a yes to a memory a newer one replaced: asking again would show
/// the same words. Fixed, so AI tools see it.
pub const WAITING_MEMORY_REPLACED: &str =
    "A newer memory replaced this one, so it no longer waits for a yes. Look at the newer one.";

/// The person's yes in their AI tool to a memory that waited for it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitingMemoryYes {
    pub source: crate::personal_rules::AiToolAnswerSource,
    pub shown_content: String,
    /// Where it was and what kind it was: they decide what the box promised.
    pub shown_space: Option<String>,
    pub shown_type: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReclassifyMemoryRequest {
    pub memory_type: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ImportMemoriesRequest {
    pub source: String,
    pub content: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "WriteSpaceTarget::is_inherit")]
    pub space: WriteSpaceTarget,
    /// Chunked import: every chunk of one user-facing import sends the same id,
    /// so progress aggregates across requests. Absent means a single-shot
    /// import and the server mints one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<String>,
    /// 0-based position of this chunk, for logs and the chunk counter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_index: Option<u32>,
    /// How many chunks this batch will send in total, when the caller knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunk_total: Option<u32>,
}

// ===== General search/context =====

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchRequest {
    pub query: String,
    #[serde(default = "default_limit")]
    pub limit: usize,
    pub source_filter: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct ContextRequest {
    pub current_file: String,
    pub cursor_prefix: String,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChatContextRequest {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default = "default_max_chunks")]
    pub max_chunks: usize,
    #[serde(default)]
    pub relevance_threshold: Option<f64>,
    /// Deprecated: goal-typed memories were folded into identity by migration 45
    /// (Phase 0). Daemon ignores this field — no goal-load path exists anymore.
    /// Field stays for wire backward compat; will be removed in 0.4.
    #[deprecated(
        since = "0.3.2",
        note = "Goal taxonomy folded into Identity by migration 45 (Phase 0). \
                Daemon ignores this field. Will be removed in 0.4."
    )]
    #[serde(default = "default_true")]
    pub include_goals: bool,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
}

// ===== Knowledge graph =====

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateEntityRequest {
    pub name: String,
    pub entity_type: String,
    #[serde(
        default,
        alias = "domain",
        skip_serializing_if = "WriteSpaceTarget::is_inherit"
    )]
    pub space: WriteSpaceTarget,
    #[serde(default)]
    pub source_agent: Option<String>,
    #[serde(default)]
    pub confidence: Option<f32>,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct CreateRelationRequest {
    pub from_entity: String,
    pub to_entity: String,
    pub relation_type: String,
    #[serde(default)]
    pub source_agent: Option<String>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub explanation: Option<String>,
    #[serde(default)]
    pub source_memory_id: Option<String>,
    /// Verbatim source-memory quote the relation was extracted from (M3g
    /// span capture). Daemon-internal (KG extraction) only -- the
    /// `/api/memory/relations` wire route strips this to `None` before the
    /// core call, so an agent-triggered request can never set it.
    #[serde(default)]
    pub span: Option<String>,
    /// Extraction model id/version that produced `span` (§6.6 versioning).
    /// Daemon-internal only -- stripped on the wire route, same as `span`.
    #[serde(default)]
    pub model_version: Option<String>,
    /// `extract_knowledge_graph` prompt version that produced `span`.
    /// Daemon-internal only -- stripped on the wire route, same as `span`.
    #[serde(default)]
    pub prompt_version: Option<String>,
    /// Refuse to replace a different active relation for this directed pair.
    /// When the same canonical relation already exists, preserve its current
    /// evidence and return it unchanged. Defaults to the legacy behavior.
    #[serde(default, skip_serializing_if = "is_false_create_relation")]
    pub preserve_existing: bool,
}

fn is_false_create_relation(value: &bool) -> bool {
    !value
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AddObservationRequest {
    pub entity_id: String,
    pub content: String,
    #[serde(default)]
    pub source_agent: Option<String>,
    #[serde(default)]
    pub confidence: Option<f32>,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct LinkEntityRequest {
    pub source_id: String,
    pub entity_id: String,
}

/// `POST /api/memory/entities` (legacy, returns `Vec<Entity>`) and the
/// filter half of `POST /api/memory/entities/query`, `/archive`, `/restore`.
/// Every field is optional so the legacy `{entity_type, space}` body still
/// parses. `limit`/`offset` are ignored by the legacy route.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ListEntitiesRequest {
    #[serde(default)]
    pub entity_type: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
    /// Lifecycle filter. `None` on the legacy route means "not archived";
    /// `None` on `/query` means all three states.
    #[serde(default)]
    pub status: Option<EntityStatus>,
    /// Inclusive lower bound on linked-memory count.
    #[serde(default)]
    pub min_memories: Option<u32>,
    /// Inclusive upper bound on linked-memory count.
    #[serde(default)]
    pub max_memories: Option<u32>,
    /// Case-insensitive substring match on name and aliases.
    #[serde(default)]
    pub query: Option<String>,
    /// Page size for `/query`; default 100, clamped to 1000.
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
}

/// Which entities a bulk archive/restore acts on: explicit `ids`, or every
/// entity matching `filter` (a [`ListEntitiesRequest`] whose `limit`/`offset`
/// are ignored). Exactly one must be present; both or neither is a 400.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EntitySelection {
    #[serde(default)]
    pub ids: Option<Vec<String>>,
    #[serde(default)]
    pub filter: Option<ListEntitiesRequest>,
}

/// `POST /api/memory/entities/archive`. Archives the selected entities that are
/// not already archived (reuses `archive_entity`: page status archived, incident
/// edges retired and tagged, entity row kept). `dry_run` returns the count and
/// ids without mutating.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ArchiveEntitiesRequest {
    #[serde(flatten)]
    pub selection: EntitySelection,
    #[serde(default)]
    pub dry_run: bool,
}

/// `POST /api/memory/entities/restore`. Exact inverse of archive for the
/// selected archived entities: page status active, tagged edges un-retired.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RestoreEntitiesRequest {
    #[serde(flatten)]
    pub selection: EntitySelection,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchEntitiesRequest {
    pub query: String,
    #[serde(default = "default_entity_search_limit")]
    pub limit: usize,
}

/// `POST /api/memory/entities/{id}/merge` — merge `{id}` (the loser) into
/// `into` (the canonical). `dry_run` returns the preview counts without
/// mutating anything.
#[derive(Debug, Serialize, Deserialize)]
pub struct MergeEntityRequest {
    pub into: String,
    #[serde(default)]
    pub dry_run: bool,
}

/// `POST /api/memory/entities/{id}/aliases` — declare `alias` as an
/// additional name for entity `{id}`.
#[derive(Debug, Serialize, Deserialize)]
pub struct AddEntityAliasRequest {
    pub alias: String,
}

// ===== Profile & Agents =====

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateProfileRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub avatar_path: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateAgentRequest {
    #[serde(default)]
    pub agent_type: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub trust_level: Option<String>,
    /// Empty string clears the field; None leaves it unchanged.
    #[serde(default)]
    pub display_name: Option<String>,
}

/// `POST /api/agents` — register a tool the user has just connected so its
/// first read already sees what a trusted agent sees.
#[derive(Debug, Serialize, Deserialize)]
pub struct RegisterAgentRequest {
    pub name: String,
}

// ===== Spaces =====

impl CreateSpaceRequest {
    /// The first save from `project`. The name is left blank, so a daemon from
    /// before UX-CLI-5 refuses it instead of making an ordinary Space.
    pub fn for_project(project: crate::folder_space::Project) -> Self {
        Self {
            name: String::new(),
            description: None,
            project: Some(project),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CreateSpaceRequest {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Set for the first save from a repository of the person's (UX-CLI-5):
    /// answers with the Space that repository uses, making one only when it
    /// has none, and refuses (409) where none may be made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<crate::folder_space::Project>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateSpaceRequest {
    pub new_name: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SetDefaultSpaceRequest {
    pub space_id: String,
}

// ===== Concepts =====

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct CreateConceptRequest {
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub entity_id: Option<String>,
    #[serde(
        default,
        alias = "domain",
        skip_serializing_if = "WriteSpaceTarget::is_inherit"
    )]
    pub space: WriteSpaceTarget,
    #[serde(default)]
    pub source_memory_ids: Vec<String>,
    #[serde(default)]
    pub creation_kind: Option<String>,
    /// Dedicated workspace axis (P3), the authoritative axis for page
    /// filtering. When Some, persisted to `pages.workspace`. Distinct from
    /// `space`, the legacy scope input defaulted from the `X-Origin-Space`
    /// header when the body omits it (see `handle_create_page`).
    #[serde(default)]
    pub workspace: Option<String>,
}

/// First durable snapshot for a human-authored Page draft.
///
/// The client only sends this request once either `title` or `content` is
/// meaningful. Both fields default to empty so title-first and body-first
/// writing flows share one wire shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatePageDraftRequest {
    /// Stable client-generated id used to make an ambiguous create retry safe.
    pub draft_id: String,
    pub title: String,
    pub content: String,
    pub space: Option<String>,
    /// Immutable first-placement intent relative to the Wiki root.
    pub folder_path: Option<String>,
    space_provided: bool,
}

impl CreatePageDraftRequest {
    /// Build a request with an explicit `space` value.
    ///
    /// Passing `None` serializes as `"space": null`.
    pub fn new(draft_id: String, title: String, content: String, space: Option<String>) -> Self {
        Self {
            draft_id,
            title,
            content,
            space,
            folder_path: None,
            space_provided: true,
        }
    }

    /// Build a request that omits `space`, allowing the server to inherit the
    /// `X-Wenlan-Space` request header.
    pub fn new_inheriting_header_space(draft_id: String, title: String, content: String) -> Self {
        Self {
            draft_id,
            title,
            content,
            space: None,
            folder_path: None,
            space_provided: false,
        }
    }

    /// Whether the JSON body contained a `space` key.
    ///
    /// This distinguishes an omitted key (inherit the request header) from an
    /// explicit `null` (clear the header-provided Space).
    pub fn space_was_provided(&self) -> bool {
        self.space_provided
    }
}

impl Serialize for CreatePageDraftRequest {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;

        let field_count =
            3 + usize::from(self.space_provided) + usize::from(self.folder_path.is_some());
        let mut state = serializer.serialize_struct("CreatePageDraftRequest", field_count)?;
        state.serialize_field("draft_id", &self.draft_id)?;
        state.serialize_field("title", &self.title)?;
        state.serialize_field("content", &self.content)?;
        if let Some(folder_path) = &self.folder_path {
            state.serialize_field("folder_path", folder_path)?;
        }
        if self.space_provided {
            state.serialize_field("space", &self.space)?;
        }
        state.end()
    }
}

impl<'de> Deserialize<'de> for CreatePageDraftRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Wire {
            draft_id: String,
            #[serde(default)]
            title: String,
            #[serde(default)]
            content: String,
            #[serde(default, deserialize_with = "double_option")]
            space: Option<Option<String>>,
            #[serde(default)]
            folder_path: Option<String>,
        }

        let wire = Wire::deserialize(deserializer)?;
        let (space_provided, space) = match wire.space {
            Some(space) => (true, space),
            None => (false, None),
        };
        Ok(Self {
            draft_id: wire.draft_id,
            title: wire.title,
            content: wire.content,
            space,
            folder_path: wire.folder_path,
            space_provided,
        })
    }
}

/// Complete replacement snapshot for an existing Page draft.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UpdatePageDraftRequest {
    pub expected_version: i64,
    pub title: String,
    pub content: String,
    pub space: Option<String>,
}

impl<'de> Deserialize<'de> for UpdatePageDraftRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Wire {
            expected_version: i64,
            title: String,
            content: String,
            #[serde(default, deserialize_with = "double_option")]
            space: Option<Option<String>>,
        }

        let wire = Wire::deserialize(deserializer)?;
        let space = wire
            .space
            .ok_or_else(|| serde::de::Error::missing_field("space"))?;
        Ok(Self {
            expected_version: wire.expected_version,
            title: wire.title,
            content: wire.content,
            space,
        })
    }
}

/// Optimistic-concurrency body shared by draft publish and discard.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PageDraftVersionRequest {
    pub expected_version: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum AcceptRefinementRequest {
    Accept {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    PickSpace {
        space: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchPagesRequest {
    pub query: String,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
}

// ===== Attachments =====

/// Copy an image, video or sound on this computer into the pages folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachFileRequest {
    /// Absolute path of the file on the daemon's computer.
    pub source_path: String,
    /// Alt text for the Markdown line; the file name when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
}

/// Move the pages folder to `path` when the background service next starts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetKnowledgePathRequest {
    /// Absolute path of an empty or new folder, such as one inside a vault.
    pub path: String,
}

/// `POST /api/linked-vaults`: link an Obsidian vault into the Wiki;
/// `DELETE`: stop linking it (its pages stay).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LinkVaultRequest {
    /// The vault's folder, absolute.
    pub path: String,
}

/// `POST /api/linked-vaults/ai-edits`: the person's answer to "may the AI
/// change this vault's notes directly?".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkedVaultAiEditsRequest {
    /// The linked vault's folder, as `GET /api/linked-vaults` lists it.
    pub path: String,
    pub allow: bool,
}

// ===== Ingest =====

#[derive(Debug, Serialize, Deserialize)]
pub struct IngestTextRequest {
    pub source: String,
    pub source_id: String,
    pub title: String,
    pub content: String,
    pub url: Option<String>,
    pub metadata: Option<HashMap<String, String>>,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct IngestWebpageRequest {
    pub url: String,
    pub title: String,
    pub content: String,
    pub metadata: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub create_only: bool,
    /// Destination Space. Omitted inherits the Space header, then the default
    /// Space, like every other write; `null` files it uncategorized.
    #[serde(
        default,
        alias = "domain",
        skip_serializing_if = "WriteSpaceTarget::is_inherit"
    )]
    pub space: WriteSpaceTarget,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Fetch public text for preview. Saving remains a separate ingestion action.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FetchWebpageRequest {
    pub url: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IngestMemoryRequest {
    pub source: String,
    pub source_id: String,
    pub title: String,
    pub content: String,
    pub url: Option<String>,
    pub tags: Option<Vec<String>>,
    pub metadata: Option<HashMap<String, String>>,
}

// ===== Sources =====

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct AddSourceRequest {
    pub source_type: String,
    /// Filesystem path as a string. Kept as `String` (not `PathBuf`) because
    /// this is an HTTP wire format — the handler converts it to `PathBuf`.
    pub path: String,
    /// `Some(false)` registers the source as import-once: it is read on the
    /// first sync and on a manual refresh, but background polling skips it
    /// (stored as `SyncStatus::Paused`). Omitted means follow changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_changes: Option<bool>,
}

/// PATCH /api/sources/{id} -- switch a source between following changes
/// (`Active`) and import-once (`Paused`).
#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateSourceRequest {
    pub follow_changes: bool,
}

/// PUT /api/sources/{id}/ai-changes -- whether AI may change the person's own
/// notes at `path` (vault-relative: `""` the vault, `dir/` a folder,
/// `dir/note.md` one file). `None` clears the setting there.
#[derive(Debug, Serialize, Deserialize)]
pub struct SetNoteAiChangesRequest {
    #[serde(default)]
    pub path: String,
    pub value: Option<crate::sources::AiChanges>,
}

/// POST /api/notes/proposals -- an AI proposes a change to one of the person's
/// notes. `file` is the note's absolute path; `content` is the whole new note.
#[derive(Debug, Serialize, Deserialize)]
pub struct ProposeNoteChangeRequest {
    pub file: String,
    pub content: String,
    #[serde(default)]
    pub reason: String,
}

// ===== Config =====

/// Distinguishes an omitted JSON field (outer None) from an explicit `null`
/// (Some(None)). Used for presence-sensitive wire fields.
fn double_option<'de, T, D>(de: D) -> Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    serde::Deserialize::deserialize(de).map(Some)
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateConfigRequest {
    #[serde(default)]
    pub skip_apps: Option<Vec<String>>,
    #[serde(default)]
    pub skip_title_patterns: Option<Vec<String>>,
    #[serde(default)]
    pub private_browsing_detection: Option<bool>,
    #[serde(default)]
    pub setup_completed: Option<bool>,
    #[serde(default)]
    pub clipboard_enabled: Option<bool>,
    #[serde(default)]
    pub screen_capture_enabled: Option<bool>,
    /// Surface for opening links: `app` or `web`. Omitted preserves; `""` clears.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_in: Option<String>,
    /// Anthropic model used for fast/routine tasks (e.g. classification, tagging).
    #[serde(default)]
    pub routine_model: Option<String>,
    /// Anthropic model used for synthesis tasks (e.g. distillation, narrative).
    #[serde(default)]
    pub synthesis_model: Option<String>,
    /// Base URL for an OpenAI-compatible external LLM endpoint.
    #[serde(default)]
    pub external_llm_endpoint: Option<String>,
    /// Model identifier to use with the external LLM endpoint.
    #[serde(default)]
    pub external_llm_model: Option<String>,
    /// API key for the external endpoint. Tri-state: omitted = preserve stored
    /// key, unless this request changes the endpoint (it is dropped then); `null` or `""` = clear; non-empty = replace. Never echoed back.
    #[serde(
        default,
        deserialize_with = "double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub external_llm_api_key: Option<Option<String>>,
    /// Per-job source pin for everyday work: `"anthropic"` | `"external"` |
    /// `"on_device"`. Omitted = preserve; `""` = clear; other values are
    /// validated by the config route.
    #[serde(default)]
    pub everyday_source: Option<String>,
    /// Per-job source pin for synthesis: `"anthropic"` | `"external"`
    /// (`"on_device"` only when the compile gate is set). Omitted = preserve;
    /// `""` = clear; validated by the config route.
    #[serde(default)]
    pub synthesis_source: Option<String>,
    /// Omitted preserves the current preference; present explicitly toggles
    /// automatic generative work without removing models or routing pins.
    #[serde(default)]
    pub background_ai_enabled: Option<bool>,
    /// Whether the person's Claude Code and Codex conversations work on their
    /// pages when no background AI does. Omitted = preserve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages_in_chat: Option<bool>,
    /// The same while a model that may not correct sentences does the background
    /// work (on this computer or at the person's own address). Omitted = preserve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages_in_chat_beside_model: Option<bool>,
    /// The app's language (`en`, `zh-Hans`, `zh-Hant`…), which the titles
    /// and lines Wenlan writes about conversations follow. Omitted = preserve;
    /// `""` = clear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_language: Option<String>,
    /// Gates the proactive Page-Map suggestion phase in the scheduler. Omitted =
    /// preserve stored value; present = set. Never gates the explicit improve route.
    #[serde(default)]
    pub page_map_auto_suggest: Option<bool>,
    /// The in-chat check (opt-in). Omitted = preserve; present = set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_check_enabled: Option<bool>,
    /// Suggest and maintain approved Space working rules. Omitted = preserve;
    /// present = set. Defaults off in the daemon config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills_from_library: Option<bool>,
    /// "Learn from the week" (UX-SKILL-54). Omitted = preserve; present = set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_rules_enabled: Option<bool>,
    /// Keep each Space's pages in a folder of its own. Omitted = preserve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_folders: Option<bool>,
    /// Scopes `everyday_source` and `synthesis_source` in this same request to
    /// jobs that are currently unpinned. No other field is affected. Omitted or
    /// `false` = overwrite, which is what every caller did before this field
    /// existed, so an older client keeps its behavior unchanged.
    ///
    /// A fill-the-blanks caller reads routing and then writes the pins it found
    /// unset. Those are two requests, so without this flag a pin the user sets
    /// in between is silently overwritten. With it the daemon re-checks under
    /// the write, and an invalid value is still rejected before anything saves.
    #[serde(default)]
    pub only_if_unset: Option<bool>,
}

// ===== Chunks / indexed files =====

#[derive(Debug, Serialize, Deserialize)]
pub struct DeleteByTimeRangeRequest {
    pub start: i64,
    pub end: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BulkDeleteItem {
    pub source: String,
    pub source_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BulkDeleteRequest {
    pub items: Vec<BulkDeleteItem>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateChunkRequest {
    pub content: String,
}

// ===== Entity / Observation CRUD =====

#[derive(Debug, Serialize, Deserialize)]
pub struct ConfirmEntityRequest {
    #[serde(default = "default_confirmed")]
    pub confirmed: bool,
}

/// `PUT /api/memory/entities/{id}/type` — explicitly correct an entity's
/// canonical type. The server validates the value against its built-in
/// vocabulary; this request never creates vocabulary entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeEntityTypeRequest {
    pub entity_type: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AddEntityObservationRequest {
    pub content: String,
    #[serde(default)]
    pub source_agent: Option<String>,
    #[serde(default)]
    pub confidence: Option<f32>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateObservationRequest {
    pub content: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ConfirmObservationRequest {
    #[serde(default = "default_confirmed")]
    pub confirmed: bool,
}

// ===== Spaces extended =====

#[derive(Debug, Serialize, Deserialize)]
pub struct ReorderSpaceRequest {
    pub name: String,
    pub new_order: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SetDocumentSpaceRequest {
    pub space_name: String,
}

// ===== Tags =====

#[derive(Debug, Serialize, Deserialize)]
pub struct SetDocumentTagsRequest {
    #[serde(default)]
    pub source: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentTagAction {
    Add,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchDocumentTagRequest {
    pub source: String,
    pub tag: String,
    pub action: DocumentTagAction,
}

// ===== Memory update =====

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdateMemoryRequest {
    #[serde(default)]
    pub content: Option<String>,
    /// Refuse a content edit unless the current chunk-zero body still matches
    /// the editor's loaded baseline. Omitted for legacy update callers.
    #[serde(default)]
    pub expected_content: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
    #[serde(default)]
    pub confirmed: Option<bool>,
    #[serde(default)]
    pub memory_type: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SetStabilityRequest {
    pub stability: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CorrectMemoryRequest {
    pub correction_prompt: String,
}

// ===== Concepts update =====

#[derive(Debug, Serialize, Deserialize)]
pub struct UpdatePageRequest {
    pub content: String,
    /// Source memory IDs to associate with this page version.
    /// Omitted or empty by HTTP callers that preserve existing sources;
    /// always populated by `post_write::update_page`.
    #[serde(default)]
    pub source_memory_ids: Vec<String>,
    /// Optimistic-concurrency guard for the M0 write gate. `Some(v)` lands the
    /// write only while the stored page is still at version `v`; a mismatch is
    /// refused instead of overwriting whatever landed in between.
    ///
    /// Omitted by legacy clients, in which case the server guards on the version
    /// it loaded to make the ownership decision — so the decision and the write
    /// always describe the same row.
    #[serde(default)]
    pub expected_version: Option<i64>,
    /// Retry identity. Sent together, `caller_id` and `operation_id` make the
    /// write replayable: the same pair with the same request replays the
    /// stored response instead of writing again, and the same pair with a
    /// different request is a conflict. This is what turns "the response was
    /// lost, the client retried" into a no-op rather than a second version.
    ///
    /// Either one alone is ignored — an operation id is only meaningful
    /// within the caller that minted it.
    #[serde(default)]
    pub caller_id: Option<String>,
    #[serde(default)]
    pub operation_id: Option<String>,
}

/// Body for `PUT /api/pages/{id}` — agent-side refresh of a stale page.
///
/// Distinct from `UpdatePageRequest` (manual content edit via POST) because:
///  - `source_memory_ids` is replaced, not preserved.
///  - `summary` is optionally updated.
///  - The handler clears `stale_reason` in the same transaction.
///
/// v1 deliberately excludes title / entity_id / space changes — slug rename
/// has its own concurrent-read failure mode and lands as a separate route.
#[derive(Debug, Serialize, Deserialize)]
pub struct RefreshPageRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organize_space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organize_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub citation_targets: Vec<crate::pages::PdfCitationInput>,
    pub content: String,
    /// May be empty only when the existing page has no sources (an authored
    /// page written from a conversation); a sourced page refuses an empty set.
    #[serde(default)]
    pub source_memory_ids: Vec<String>,
    #[serde(default)]
    pub summary: Option<String>,
    /// The `version` the caller read. When set and the page has moved on, the
    /// write is refused with 409; when set and current, an agent may update a
    /// human-owned page directly (only the review lock still stages a card).
    #[serde(default)]
    pub expected_version: Option<i64>,
    /// Notes this write relied on, each with the version the agent read. A
    /// listed note is confirmed only if it is still at that version; otherwise
    /// it lands pending. Memory ids never go here, and note ids never go in
    /// `source_memory_ids`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub basis: Vec<crate::page_basis::BasisInput>,
    /// Lines of code this write relied on. Each is read from disk by the
    /// daemon when the write lands; a file it cannot read fails the whole
    /// request. Existing code bases of the page stay as they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_basis: Vec<crate::code_basis::CodeBasisInput>,
    /// Marks this write as a small edit, so a note relying on this one is told
    /// the change was minor. It never suppresses the pending notice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minor: Option<bool>,
    /// UX-WHO-2: the person's own words, quoted exactly, when they explicitly
    /// asked for this change in the conversation. Needs `expected_version`;
    /// at most 500 characters and not blank. The write then may change the
    /// person's sentences, and history shows it as asked by the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person_asked: Option<String>,
}

/// Body for `POST /api/pages/{id}/restore-version`: put an earlier version's
/// text and sources back as a new version.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestorePageVersionRequest {
    /// The earlier version to put back.
    pub version: i64,
    /// The page's current version, as the caller read it.
    pub expected_version: i64,
    /// The person's own words, needed when the restore would change or
    /// remove their sentences (see [`RefreshPageRequest::person_asked`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person_asked: Option<String>,
}

/// The query parameter of `POST /api/pages/{id}/fix` that says which tool
/// the person was shown: `claude-code`, `codex` or `none` (the `fix_tool`
/// of `/api/status`). Only with it may the fix be asked of Codex, where
/// Claude Code is not used; a tool other than the one shown is never asked.
/// Without it the fix is asked of Claude Code alone. A query parameter, so a
/// Wenlan from before it ignores it.
pub const FIX_TOOL_QUERY: &str = "tool";

/// Body for `POST /api/pages/{id}/fix`: the person selected a stretch of
/// the page in the app and asks the person's own Claude Code to rewrite it
/// as their note says ("Fix now").
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixPageRangeRequest {
    /// The page's current version, as the app showed it.
    pub expected_version: i64,
    /// Where the selection starts in the page's Markdown body, in bytes.
    pub start: usize,
    /// Where the selection ends in the page's Markdown body, in bytes.
    pub end: usize,
    /// The selected Markdown, exactly as it stands between `start` and `end`.
    pub text: String,
    /// What the person wants changed, in their own words.
    pub note: String,
}

/// Body for `POST /api/pages/{id}/fix/source`: a fix that landed, so the
/// memory or page the sentence came from can be corrected too.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixSourceRequest {
    /// The page version the fix made.
    pub version: i64,
    /// Where the new text starts in that version's Markdown body, in bytes.
    pub start: usize,
    /// What stood there before the fix.
    pub was: String,
    /// What stands there now.
    pub now: String,
    /// What the person wrote.
    pub note: String,
}

/// Body for `POST /api/pages/{id}/fix/source/undo`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UndoFixSourceRequest {
    /// The page version the fix made.
    pub version: i64,
}

/// Body for `POST /api/memory/{id}/update-page` (the human save). The edit
/// itself is an [`UpdatePageRequest`]; the extra fields are flattened in
/// so the wire stays one flat object.
#[derive(Debug, Serialize, Deserialize)]
pub struct ManualPageEditRequest {
    #[serde(flatten)]
    pub edit: UpdatePageRequest,
    /// Save as a small edit (stored on the version's history row).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minor: Option<bool>,
    /// Confirm one basis of this note in the same transaction as the save, and
    /// only if the basis is still at `version`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_basis: Option<crate::page_basis::ConfirmBasisInput>,
    /// The earlier version this save puts back: history lists it as "restored
    /// version N". Refused when `content` is not that version's text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_from: Option<i64>,
}

/// Body for `POST /api/pages`: the page itself plus the notes it relies on.
#[derive(Debug, Serialize, Deserialize)]
pub struct CreatePageWithBasisRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organize_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub citation_targets: Vec<crate::pages::PdfCitationInput>,
    #[serde(flatten)]
    pub create: CreateConceptRequest,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub basis: Vec<crate::page_basis::BasisInput>,
    /// Lines of code the new note relies on (see [`RefreshPageRequest`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_basis: Vec<crate::code_basis::CodeBasisInput>,
}

/// Request body for `PUT /api/pages/{id}/review-required`: set or clear the
/// review lock that makes every machine write stage a revision card.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetPageReviewRequiredRequest {
    pub required: bool,
}

/// Explicit metadata edit, separate from content refresh. A caller must have
/// read the page version so a stale rename cannot overwrite a newer decision.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenamePageRequest {
    pub title: String,
    pub expected_version: i64,
}

/// Restore an archived ordinary page, optionally choosing an unoccupied title.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestorePageRequest {
    pub expected_version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Move one ordinary page into another Space, or into no Space. The page's
/// sources and body are not rewritten.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetPageSpaceRequest {
    /// The registered Space to move the page into. `None` or an empty string
    /// moves it into no Space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    pub expected_version: i64,
}

// ===== Concept Export =====

/// Request body for `POST /api/pages/export` (bulk export all pages to an Obsidian vault).
#[derive(Debug, Deserialize, Serialize)]
pub struct ExportPagesRequest {
    pub vault_path: Option<String>,
    /// Bundle format. Absent (or `obsidian`) keeps the historical
    /// Obsidian-vault behavior byte for byte; `okf` writes a pure OKF v0.2
    /// bundle instead. Same scope resolution and `page_write_permit` filter
    /// either way.
    #[serde(default)]
    pub format: Option<ExportFormat>,
}

/// Bundle format for `POST /api/pages/export`. Serde-only: the daemon
/// matches on the variant, nothing else reads this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Obsidian,
    Okf,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ExportPageRequest {
    pub vault_path: String,
}

// ===== LLM test =====

/// `POST /api/llm/test` — probe an OpenAI-compatible LLM endpoint with a 1-shot prompt.
/// Used by the app settings UI to validate a custom endpoint before saving.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestLlmRequest {
    pub endpoint: String,
    pub model: String,
    /// Optional override prompt. Defaults to "Say 'hello' and nothing else." server-side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Optional bearer key for this probe only — not persisted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestLlmResponse {
    pub response: String,
}

// ===== On-device model =====

/// Body for `POST /api/on-device-model/download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnDeviceModelRequest {
    pub model_id: String,
}

// ===== Default value functions =====

fn default_limit() -> usize {
    10
}

fn default_list_limit() -> usize {
    100
}

fn default_confirmed() -> bool {
    true
}

fn default_max_chunks() -> usize {
    5
}

pub(crate) fn default_true() -> bool {
    true
}

fn default_entity_search_limit() -> usize {
    20
}

#[cfg(test)]
mod search_pages_page_type_test {
    use super::*;

    #[test]
    fn search_pages_request_accepts_page_type() {
        let json = r#"{"query":"foo","limit":10,"page_type":"recap"}"#;
        let parsed: SearchPagesRequest = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.page_type.as_deref(), Some("recap"));
    }

    #[test]
    fn search_pages_request_page_type_optional() {
        let json = r#"{"query":"foo","limit":10}"#;
        let parsed: SearchPagesRequest = serde_json::from_str(json).unwrap();
        assert!(parsed.page_type.is_none());
    }

    #[test]
    fn search_pages_request_accepts_optional_space() {
        let json = r#"{"query":"foo","space":"work"}"#;
        let parsed: SearchPagesRequest = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.space.as_deref(), Some("work"));

        let omitted: SearchPagesRequest = serde_json::from_str(r#"{"query":"foo"}"#).unwrap();
        assert!(omitted.space.is_none());
    }
}

#[cfg(test)]
mod list_memories_confirmed_test {
    use super::*;

    #[test]
    fn confirmed_false_serializes_to_json() {
        let req = ListMemoriesRequest {
            memory_type: None,
            space: None,
            limit: 20,
            confirmed: Some(false),
            held: false,
            noted_by: None,
            project: None,
            topic: None,
        };
        let s = serde_json::to_string(&req).unwrap();
        assert!(s.contains("\"confirmed\":false"), "got: {s}");
    }

    #[test]
    fn confirmed_none_skips_serialization() {
        let req = ListMemoriesRequest {
            memory_type: None,
            space: None,
            limit: 20,
            confirmed: None,
            held: false,
            noted_by: None,
            project: None,
            topic: None,
        };
        let s = serde_json::to_string(&req).unwrap();
        assert!(!s.contains("confirmed"), "got: {s}");
    }
}

#[cfg(test)]
mod set_document_tags_test {
    use super::*;

    #[test]
    fn set_document_tags_request_accepts_optional_source() {
        let req: SetDocumentTagsRequest =
            serde_json::from_str(r#"{"source":"manual","tags":["rust"]}"#).unwrap();

        assert_eq!(req.source.as_deref(), Some("manual"));
        assert_eq!(req.tags, vec!["rust"]);
    }

    #[test]
    fn set_document_tags_request_defaults_source_for_old_payloads() {
        let req: SetDocumentTagsRequest = serde_json::from_str(r#"{"tags":["rust"]}"#).unwrap();

        assert!(req.source.is_none());
        assert_eq!(req.tags, vec!["rust"]);
    }

    #[test]
    fn patch_document_tag_request_uses_typed_add_remove_actions() {
        let add: PatchDocumentTagRequest =
            serde_json::from_str(r#"{"source":"file","tag":"rust","action":"add"}"#).unwrap();
        assert_eq!(add.action, DocumentTagAction::Add);
        let remove: PatchDocumentTagRequest =
            serde_json::from_str(r#"{"source":"webpage","tag":"rust","action":"remove"}"#).unwrap();
        assert_eq!(remove.action, DocumentTagAction::Remove);
        assert!(serde_json::from_str::<PatchDocumentTagRequest>(
            r#"{"source":"memory","tag":"rust","action":"replace"}"#
        )
        .is_err());
    }
}

#[cfg(test)]
mod on_device_model_request_test {
    use super::*;

    #[test]
    fn on_device_model_request_round_trips_model_id() {
        let req: OnDeviceModelRequest = serde_json::from_str(r#"{"model_id":"qwen3-4b"}"#).unwrap();

        assert_eq!(req.model_id, "qwen3-4b");
        assert_eq!(
            serde_json::to_string(&req).unwrap(),
            r#"{"model_id":"qwen3-4b"}"#
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webpage_create_only_is_opt_in_and_legacy_serialization_is_unchanged() {
        let mut request: IngestWebpageRequest = serde_json::from_str(
            r#"{"url":"https://example.com","title":"Example","content":"Excerpt"}"#,
        )
        .unwrap();
        assert!(!request.create_only);
        assert!(serde_json::to_value(&request)
            .unwrap()
            .get("create_only")
            .is_none());
        request.create_only = true;
        assert_eq!(serde_json::to_value(&request).unwrap()["create_only"], true);
    }

    #[test]
    fn update_config_request_external_key_tristate() {
        let r: UpdateConfigRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(r.external_llm_api_key, None); // omitted
        let r: UpdateConfigRequest =
            serde_json::from_str(r#"{"external_llm_api_key":null}"#).unwrap();
        assert_eq!(r.external_llm_api_key, Some(None)); // explicit null
        let r: UpdateConfigRequest =
            serde_json::from_str(r#"{"external_llm_api_key":"sk-x"}"#).unwrap();
        assert_eq!(r.external_llm_api_key, Some(Some("sk-x".to_string())));
    }

    #[test]
    fn update_config_request_only_if_unset_defaults_to_absent() {
        // Every body written before this field existed must still deserialize,
        // and must mean "overwrite" exactly as it did then.
        let r: UpdateConfigRequest =
            serde_json::from_str(r#"{"everyday_source":"on_device"}"#).unwrap();
        assert_eq!(r.only_if_unset, None);
        let r: UpdateConfigRequest =
            serde_json::from_str(r#"{"everyday_source":"on_device","only_if_unset":true}"#)
                .unwrap();
        assert_eq!(r.only_if_unset, Some(true));
    }

    #[test]
    fn update_config_request_preserves_open_in_wire_value() {
        let request: UpdateConfigRequest = serde_json::from_str(r#"{"open_in":"app"}"#).unwrap();
        assert_eq!(request.open_in.as_deref(), Some("app"));
        let clear: UpdateConfigRequest = serde_json::from_str(r#"{"open_in":""}"#).unwrap();
        assert_eq!(clear.open_in.as_deref(), Some(""));
        let omitted: UpdateConfigRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(omitted.open_in, None);
    }

    #[test]
    fn test_llm_request_api_key_optional() {
        let r: TestLlmRequest =
            serde_json::from_str(r#"{"endpoint":"http://x","model":"m"}"#).unwrap();
        assert!(r.api_key.is_none());
    }
}

// ===== UI presence (M5 D7) =====

/// A capability the app's Tauri backend minted for one gesture, as it crosses
/// the wire.
///
/// Binding spec: `docs/plans/2026-07-27-m5-presence-threat-model.md`. `nonce`
/// and `mac` are lowercase hex of the app's raw bytes; the daemon needs the
/// raw nonce to recompute the HMAC, and stores only its digest.
///
/// **Deserialize only, on purpose.** The app's own `PresenceCapability`
/// refuses to implement `Serialize` so no Tauri command can hand a capability
/// to JavaScript (T1). This is the same guarantee facing the other way: with no
/// `Serialize`, a receipt, a log line, or an error body physically cannot carry
/// one, so §7's redaction contract holds by construction rather than by every
/// future call site remembering it.
#[derive(Clone, Deserialize)]
pub struct PresenceCapability {
    pub protocol_version: u32,
    /// `attest_claim` or `review_page`. A string rather than an enum so an
    /// unknown action is a refusal the daemon words, not a deserialize error
    /// that echoes the submitted value back.
    pub action: String,
    pub target_ids: Vec<String>,
    /// Digest of the exact content the gesture was made against (T6).
    pub base_digest: String,
    pub caller_id: String,
    pub operation_id: String,
    pub minted_at: u64,
    pub expires_at: u64,
    pub nonce: String,
    pub mac: String,
}

/// Redacted by construction (§7): the derived `Debug` would print the HMAC and
/// the raw nonce into the first log line that ever formatted a request.
impl std::fmt::Debug for PresenceCapability {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresenceCapability")
            .field("protocol_version", &self.protocol_version)
            .field("action", &self.action)
            .field("target_ids", &self.target_ids)
            .field("base_digest", &self.base_digest)
            .field("caller_id", &self.caller_id)
            .field("operation_id", &self.operation_id)
            .field("minted_at", &self.minted_at)
            .field("expires_at", &self.expires_at)
            .field("nonce", &"<redacted>")
            .field("mac", &"<redacted>")
            .finish()
    }
}

/// Mark one page as human-reviewed.
///
/// The capability already names the page and the exact content the human read,
/// so there is nothing else to send. In particular the reviewed version is not
/// a field: the daemon derives it from the row whose content matches
/// `base_digest`, rather than believing a caller about which version it saw.
#[derive(Debug, Clone, Deserialize)]
pub struct ReviewPageRequest {
    pub presence: PresenceCapability,
}

/// Create one physical child directory; this never changes Space.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateKnowledgeFolderRequest {
    #[serde(default)]
    pub parent_path: String,
    pub name: String,
}
/// Renames the folder at `path` where it is; `name` is one folder name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenameKnowledgeFolderRequest {
    pub path: String,
    pub name: String,
}
/// Deletes the folder at `path`. One that holds pages is refused unless
/// `archive_pages` says they move to Archived pages, and those still being
/// written out of the folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteKnowledgeFolderRequest {
    pub path: String,
    #[serde(default)]
    pub archive_pages: bool,
    /// Delete an empty folder, and for one with pages change nothing and answer
    /// which pages the person must be asked about.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask_first: bool,
    /// The pages the person was asked about, as the daemon named them. Their
    /// yes covers these and no other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_pages: Option<Vec<String>>,
    /// The person's yes in their AI tool's box: the folder may go with pages
    /// they wrote in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yes: Option<DeleteFolderYes>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteFolderYes {
    pub source: crate::personal_rules::AiToolAnswerSource,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MovePageRequest {
    pub expected_storage_path: String,
    pub folder_path: String,
    pub operation_id: String,
}
