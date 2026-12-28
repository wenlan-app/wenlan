// SPDX-License-Identifier: Apache-2.0
//! A change to a page that waits for the person's yes, as their AI tool's own
//! question box shows it, and the yes it relays (UX-CHAT-24).

use crate::personal_rules::AiToolAnswerSource;
use serde::{Deserialize, Serialize};

/// The [`AiToolPageChange::id`] of the suggestions on single sentences. Any
/// other id is a whole-page card's.
pub const SENTENCE_SUGGESTIONS: &str = "sentences";

/// Why the change needs the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiToolPageAbout {
    /// The page is locked.
    Locked,
    /// Every sentence it changes is the person's own: one they wrote, edited
    /// or accepted.
    YourSentences,
    /// The page holds sentences of the person's own.
    HoldsYourSentences,
    Page,
}

/// One sentence of the change. Without `now` it is added, without `new` it is
/// taken out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiToolPageLine {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new: Option<String>,
}

/// `GET /api/pages/{id}/ai-tool/waiting` lists these: only changes the
/// question box can show whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiToolPageChange {
    pub id: String,
    pub title: String,
    pub about: AiToolPageAbout,
    pub changes: Vec<AiToolPageLine>,
    /// It also changes which sources a sentence it leaves alone cites.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sources_change: bool,
    /// Names this exact change over this exact page version.
    pub token: String,
}

/// `POST /api/pages/{id}/ai-tool/answer`: the person said yes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiToolPageAnswerRequest {
    pub id: String,
    pub token: String,
    pub source: AiToolAnswerSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiToolPageAnswerReply {
    /// How many of the changes shown are on the page now.
    pub changed: usize,
}
