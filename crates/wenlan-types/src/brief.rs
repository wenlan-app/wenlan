// SPDX-License-Identifier: Apache-2.0

use crate::memory::SearchResult;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefItemState {
    Active,
    Backlog,
}

impl BriefItemState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Backlog => "backlog",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BriefItem {
    pub id: String,
    pub text: String,
    /// AI-facing context for this line: goals, decisions, attempts, unknowns, and next steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    pub state: BriefItemState,
    pub added_at: i64,
    /// When the line last changed (0 from a daemon that does not send it).
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<String>,
    pub version: i64,
    /// False only for an idle fallback synthesized from a local transcript.
    #[serde(default = "default_confirmed")]
    pub confirmed: bool,
    /// The UI label for an idle fallback ("filled in by Wenlan" / 「Wenlan 補的」).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub filled_by_wenlan: bool,
}

const fn default_confirmed() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Brief {
    pub space_id: String,
    pub space: String,
    pub last_session_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_handoff_at: Option<i64>,
    pub version: i64,
    pub active: Vec<BriefItem>,
    pub backlog: Vec<BriefItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefReadState {
    SpaceNotResolved,
    BriefNotCreated,
    Ready,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BriefRelatedContext {
    pub query: String,
    pub results: Vec<SearchResult>,
    /// The search model is not loaded, so only words were matched, not
    /// meaning (UX-FIND-12).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub words_only: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefReadRequest {
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default, alias = "domain")]
    pub space: Option<String>,
    /// Return AI-facing details for this item only. Details are omitted by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    // Internal compatibility marker: never serialized on the Brief wire.
    #[doc(hidden)]
    #[serde(skip)]
    pub legacy_context_limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BriefReadResponse {
    pub state: BriefReadState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<Brief>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_context: Option<BriefRelatedContext>,
    /// How many notes in the Space rely on code that changed or went missing
    /// (at least one `pending` or `unavailable` code basis). Absent when the
    /// Space has no code bases at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_basis_pending: Option<u32>,
    /// True when the count above is not zero and the everyday model has
    /// already judged every one of those code bases (`stale` or
    /// `needs_human`; none is left unexamined or unavailable). Absent
    /// otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub code_basis_pending_explained: bool,
    /// Where a new library stands, so whichever AI tool reads the Brief can
    /// tell the user what to do next. Library-wide, not per Space. Absent once
    /// the library is established or the user has asked about their notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub getting_started: Option<GettingStarted>,
}

impl BriefReadResponse {
    /// A topic can have hits before the first handoff. A missing-Brief
    /// response carrying a Brief is inconsistent, so do not surface its hits.
    pub fn scoped_context(&self) -> Option<&BriefRelatedContext> {
        match self.state {
            BriefReadState::Ready => self.related_context.as_ref(),
            BriefReadState::BriefNotCreated
                if self.brief.is_none()
                    && self.space.as_deref().is_some_and(|s| !s.trim().is_empty()) =>
            {
                self.related_context.as_ref()
            }
            _ => None,
        }
    }
}

/// The next thing a new user does, in the same order as the app's
/// getting-started checklist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GettingStartedStep {
    /// No pages and nothing waiting: bring notes, files or AI chats in.
    AddMaterial,
    /// Material waits and no page exists yet: an AI tool writes the pages.
    WritePages,
    /// An AI tool holds every waiting item and is writing them now.
    Writing,
    /// Pages exist: ask the AI tool about them.
    Ask,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GettingStarted {
    /// Pages written from material or by hand; copies of brought-in files
    /// and entity pages do not count.
    pub pages: u32,
    /// Items (a note, chat, file or capture) no page uses yet.
    pub waiting: u32,
    /// Of those, the ones an AI tool is writing up right now.
    pub held: u32,
    pub next: GettingStartedStep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefSummaryUpdate {
    pub text: String,
    pub expected_version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BriefMutation {
    Add {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<String>,
        state: BriefItemState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        added_at: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gate: Option<String>,
    },
    Edit {
        item_id: String,
        expected_version: i64,
        text: String,
        /// When absent, preserve the current details.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<String>,
    },
    Move {
        item_id: String,
        expected_version: i64,
        state: BriefItemState,
    },
    SetGate {
        item_id: String,
        expected_version: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gate: Option<String>,
    },
    Complete {
        item_id: String,
        expected_version: i64,
    },
}

impl BriefMutation {
    pub fn kind(&self) -> BriefMutationKind {
        match self {
            Self::Add { .. } => BriefMutationKind::Add,
            Self::Edit { .. } => BriefMutationKind::Edit,
            Self::Move { .. } => BriefMutationKind::Move,
            Self::SetGate { .. } => BriefMutationKind::SetGate,
            Self::Complete { .. } => BriefMutationKind::Complete,
        }
    }

    pub fn item_id(&self) -> Option<&str> {
        match self {
            Self::Add { .. } => None,
            Self::Edit { item_id, .. }
            | Self::Move { item_id, .. }
            | Self::SetGate { item_id, .. }
            | Self::Complete { item_id, .. } => Some(item_id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefUpdateRequest {
    pub space: String,
    pub caller_id: String,
    pub operation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<BriefSummaryUpdate>,
    #[serde(default)]
    pub mutations: Vec<BriefMutation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefMutationKind {
    Summary,
    Add,
    Edit,
    Move,
    SetGate,
    Complete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefAppliedMutation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutation_index: Option<usize>,
    pub kind: BriefMutationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BriefConflictReason {
    BriefVersionMismatch,
    VersionMismatch,
    ItemNotFound,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefMutationConflict {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutation_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    pub reason: BriefConflictReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_version: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefUpdateReceipt {
    pub space: String,
    pub brief_version: i64,
    pub applied: Vec<BriefAppliedMutation>,
    pub conflicts: Vec<BriefMutationConflict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection_path: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl BriefUpdateReceipt {
    /// The adds with details that were neither saved nor refused: the line was
    /// already on the Brief, so its new details were left out.
    pub fn unsaved_add_details<'a>(&self, request: &'a BriefUpdateRequest) -> Vec<&'a str> {
        request
            .mutations
            .iter()
            .enumerate()
            .filter_map(|(index, mutation)| {
                let BriefMutation::Add {
                    text,
                    details: Some(details),
                    ..
                } = mutation
                else {
                    return None;
                };
                let answered = self
                    .applied
                    .iter()
                    .map(|applied| applied.mutation_index)
                    .chain(self.conflicts.iter().map(|refused| refused.mutation_index))
                    .any(|answered| answered == Some(index));
                (!details.trim().is_empty() && !answered).then_some(text.trim())
            })
            .collect()
    }

    /// One sentence on those adds, with what to do about them, the same in
    /// every place that reports them to a tool that can be sent somewhere.
    pub fn unsaved_add_details_message(&self, request: &BriefUpdateRequest) -> Option<String> {
        let (fact, count) = self.unsaved_add_details_words(request)?;
        let item = if count == 1 { "item's" } else { "items'" };
        Some(format!(
            "{fact} Read the {item} details, put your change into them, and send an edit."
        ))
    }

    /// What was not saved, without words telling anyone what to do next:
    /// the receipt of a connector that does only what its call asked.
    pub fn unsaved_add_details_fact(&self, request: &BriefUpdateRequest) -> Option<String> {
        self.unsaved_add_details_words(request)
            .map(|(fact, _)| fact)
    }

    fn unsaved_add_details_words(&self, request: &BriefUpdateRequest) -> Option<(String, usize)> {
        let details = self.unsaved_add_details(request);
        if details.is_empty() {
            return None;
        }
        let names = details
            .iter()
            .take(3)
            .map(|text| {
                let line = text.replace(['\n', '\r'], " ");
                let mut chars = line.chars();
                let mut clipped: String = chars.by_ref().take(80).collect();
                if chars.next().is_some() {
                    clipped.push_str("...");
                }
                format!("\"{}\"", clipped.replace('"', "\\\""))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let remaining = if details.len() > 3 {
            format!(" and {} more", details.len() - 3)
        } else {
            String::new()
        };
        let subject = if details.len() == 1 {
            "the line was"
        } else {
            "the lines were"
        };
        Some((
            format!(
                "The details were not saved because {subject} already on the Brief: {names}{remaining}."
            ),
            details.len(),
        ))
    }
}

/// The write contract exposed as `handoff` over HTTP, CLI, and MCP.
/// `update_brief` remains a compatibility HTTP surface with this same shape.
pub type HandoffRequest = BriefUpdateRequest;
pub type HandoffReceipt = BriefUpdateReceipt;

pub const HANDOFF_FILE_SCHEMA: &str = "wenlan.handoff.v1";

/// Portable handoff file used when the local daemon cannot be reached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffFile {
    pub schema: String,
    pub request: HandoffRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// A Space Brief said for people (UX-SPACE-2): what `GET /api/brief/plain`
/// answers. The night writes these lines; an empty answer means none were
/// written yet for this Brief version.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefPlainView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// The Brief version the lines are for; absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief_version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// One line per active item, by item id.
    #[serde(default)]
    pub lines: std::collections::BTreeMap<String, String>,
    /// For each active item without a plain line, the Brief's own words with
    /// ids (PR numbers, commit ids, branch and worktree names, paths) taken
    /// out and cut short, by item id. Display only.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fallback: std::collections::BTreeMap<String, String>,
}

/// One successful Brief update, newest-first in `BriefHistoryResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefHistoryEntry {
    /// Brief version after this update.
    pub version: i64,
    pub created_at: i64,
    pub caller_id: String,
    pub operation_id: String,
    /// Session summary as it stood after this update.
    pub summary: String,
    pub mutation_count: usize,
    pub mutations: Vec<BriefAppliedMutation>,
    /// The agent session (`ses_...`) that made this update, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefHistoryResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    pub entries: Vec<BriefHistoryEntry>,
}

/// The full Brief as it stood right after one past update.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BriefVersionResponse {
    pub entry: BriefHistoryEntry,
    pub brief: Brief,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unsaved_add_details_message_limits_and_quotes_lines() {
        let long = "a".repeat(81);
        let request = BriefUpdateRequest {
            space: "work".into(),
            caller_id: "test".into(),
            operation_id: "op".into(),
            summary: None,
            mutations: ["A \"quote\"\nline", &long, "Third", "Fourth", "Fifth"]
                .into_iter()
                .map(|text| BriefMutation::Add {
                    text: text.into(),
                    details: Some("details".into()),
                    state: BriefItemState::Active,
                    added_at: None,
                    gate: None,
                })
                .collect(),
        };
        let receipt = BriefUpdateReceipt {
            space: "work".into(),
            brief_version: 1,
            applied: vec![],
            conflicts: vec![],
            projection_path: None,
            warnings: vec![],
        };
        assert_eq!(receipt.unsaved_add_details_message(&request), Some(format!("The details were not saved because the lines were already on the Brief: \"A \\\"quote\\\" line\", \"{}...\", \"Third\" and 2 more. Read the items' details, put your change into them, and send an edit.", "a".repeat(80))));
    }

    #[test]
    fn brief_read_states_are_explicit_on_the_wire() {
        assert_eq!(
            serde_json::to_value(BriefReadState::SpaceNotResolved).unwrap(),
            json!("space_not_resolved")
        );
        assert_eq!(
            serde_json::to_value(BriefReadState::BriefNotCreated).unwrap(),
            json!("brief_not_created")
        );
        assert_eq!(
            serde_json::to_value(BriefReadState::Ready).unwrap(),
            json!("ready")
        );
    }

    #[test]
    fn existing_item_mutations_carry_expected_versions() {
        let mutations = [
            BriefMutation::Edit {
                item_id: "item-1".into(),
                expected_version: 4,
                text: "ship the release".into(),
                details: None,
            },
            BriefMutation::Move {
                item_id: "item-1".into(),
                expected_version: 4,
                state: BriefItemState::Backlog,
            },
            BriefMutation::SetGate {
                item_id: "item-1".into(),
                expected_version: 4,
                gate: Some("CI green".into()),
            },
            BriefMutation::Complete {
                item_id: "item-1".into(),
                expected_version: 4,
            },
        ];

        for mutation in mutations {
            let value = serde_json::to_value(mutation).unwrap();
            assert_eq!(value["item_id"], "item-1");
            assert_eq!(value["expected_version"], 4);
        }
    }

    #[test]
    fn mutation_receipt_separates_applied_changes_from_conflicts() {
        let receipt = BriefUpdateReceipt {
            space: "wenlan".into(),
            brief_version: 3,
            applied: vec![BriefAppliedMutation {
                mutation_index: Some(0),
                kind: BriefMutationKind::Add,
                item_id: Some("item-new".into()),
                version: Some(1),
            }],
            conflicts: vec![BriefMutationConflict {
                mutation_index: Some(1),
                item_id: Some("item-old".into()),
                reason: BriefConflictReason::VersionMismatch,
                current_version: Some(7),
            }],
            projection_path: None,
            warnings: Vec::new(),
        };

        let value = serde_json::to_value(receipt).unwrap();
        assert_eq!(value["applied"][0]["kind"], "add");
        assert_eq!(value["conflicts"][0]["reason"], "version_mismatch");
    }

    #[test]
    fn history_entry_round_trips_with_mutations() {
        let entry = BriefHistoryEntry {
            version: 2,
            created_at: 10,
            caller_id: "agent".into(),
            operation_id: "op-1".into(),
            summary: "did a thing".into(),
            mutation_count: 1,
            mutations: vec![BriefAppliedMutation {
                mutation_index: Some(0),
                kind: BriefMutationKind::Add,
                item_id: Some("item-1".into()),
                version: Some(1),
            }],
            session_id: None,
        };
        let value = serde_json::to_value(&entry).unwrap();
        assert_eq!(value["mutations"][0]["kind"], "add");
        let back: BriefHistoryEntry = serde_json::from_value(value).unwrap();
        assert_eq!(back, entry);
    }
}
