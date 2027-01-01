// SPDX-License-Identifier: Apache-2.0
use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum WenlanError {
    #[error("Vector DB error: {0}")]
    VectorDb(String),

    #[error("Embedding error: {0}")]
    Embedding(String),

    #[error("Source error: {source_name}: {message}")]
    Source {
        source_name: String,
        message: String,
    },

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("LLM error: {0}")]
    Llm(String),

    #[error("Agent disabled: {0}")]
    AgentDisabled(String),

    #[error("Validation error: {0}")]
    Validation(String),

    #[error("{}", crate::shared_space::OUTDATED_HOST_EDIT_MESSAGE)]
    TeamRulesProposalRefused { proposal_ids: Vec<String> },

    #[error("Conflict: {0}")]
    Conflict(String),

    #[error("Page draft id already exists with a different snapshot: {0}")]
    PageDraftIdConflict(String),

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("{0}")]
    Generic(String),
}

impl WenlanError {
    /// The refusal a tool the person turned off gets. `name` is what it called
    /// itself and goes into the first sentence only: a tool picks its own name,
    /// so no name goes into a command the person may paste.
    pub fn agent_disabled(name: &str) -> Self {
        Self::AgentDisabled(format!(
            "Agent '{name}' is disabled. Only you can turn it back on, in Wenlan's Settings > Connections or with `wenlan agents edit <name> --enabled true` in your own terminal (`wenlan agents list` shows the names)."
        ))
    }
}

// Tauri requires Serialize to pass errors across IPC
impl Serialize for WenlanError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl From<wenlan_format::error::FormatError> for WenlanError {
    fn from(error: wenlan_format::error::FormatError) -> Self {
        match error {
            wenlan_format::error::FormatError::Io(error) => Self::Io(error),
            wenlan_format::error::FormatError::Validation(message) => Self::Validation(message),
        }
    }
}
