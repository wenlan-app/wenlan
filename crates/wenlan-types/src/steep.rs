// SPDX-License-Identifier: Apache-2.0
//! Wire types for **steep on demand**: the caller's own AI tool rewrites the
//! notes that are waiting for steep, through the same commit path the
//! automatic background steep uses.
//!
//! The flow is list, claim, commit. A claim hands the caller a snapshot of the
//! note and its numbered sources plus an opaque token; the commit carries the
//! token back and is refused when the note or its sources moved since the
//! claim. A claim also holds the note for a while so the automatic steep and
//! another on-demand caller leave it alone.

use serde::{Deserialize, Serialize};

use crate::ai_memory_import::{AiMemoryQuestion, AiMemorySessionState};

/// `plan` of a claim: rewrite the note from the numbered sources.
pub const STEEP_PLAN_REWRITE: &str = "rewrite";
/// `plan` of a claim: the note is the user's own writing, so the rewrite is
/// staged as a revision card the user accepts or dismisses.
pub const STEEP_PLAN_REVIEW_CARD: &str = "review_card";
/// `plan` of a claim: an AI cannot settle this note alone (no sources left,
/// or it relies on other notes). Nothing is held; the note waits for the user.
pub const STEEP_PLAN_NEEDS_YOU: &str = "needs_you";

/// `plan` of a claim: the code a note relies on changed and no model has
/// judged the change yet. The caller's small model answers each check in
/// [`SteepClaimResponse::code_checks`]; nothing about the note is rewritten.
pub const STEEP_PLAN_JUDGE: &str = "judge";

/// `stale_reason` of a work item whose cited code changed in a way that
/// contradicts the note: rewrite it from the code as it reads now.
pub const STEEP_REASON_CODE_CHANGED: &str = "code_changed";
/// `stale_reason` of a work item whose cited code changed and still needs a
/// small model's judgement of whether the note is affected.
pub const STEEP_REASON_CODE_CHECK: &str = "code_check";
/// `stale_reason` of a work item that relies on another page, and that page
/// changed since this one last agreed with it: bring it in line with what the
/// other page says now.
pub const STEEP_REASON_BASIS_CHANGED: &str = "basis_changed";

/// `stale_reason` of a work item written since "source checked" needs a model
/// that read the source: the caller's small model reads the sources of the
/// sentences nobody has checked yet. Nothing about the note is rewritten.
pub const STEEP_REASON_SOURCE_CHECK: &str = "source_check";

/// `action` of a commit: write (or stage) the rewritten body.
pub const STEEP_ACTION_REWRITE: &str = "rewrite";
/// `action` of a commit: the sources changed but the note still says the same
/// thing; nothing is rewritten and the note stops waiting.
pub const STEEP_ACTION_STILL_ACCURATE: &str = "still_accurate";
/// `action` of a commit: give the note back without doing anything.
pub const STEEP_ACTION_RELEASE: &str = "release";
/// `action` of a commit: the small model's answers to a `judge` claim.
pub const STEEP_ACTION_JUDGE: &str = "judge";

/// One note waiting for steep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepWorkItem {
    pub page_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// `source_updated` or `source_removed`; `code_changed` or `code_check`
    /// when it is the code the note relies on that changed.
    pub stale_reason: String,
    /// The user wrote, edited or locked this note, or Wenlan cannot tell that
    /// they did not: a rewrite becomes a revision card.
    pub human_owned: bool,
    /// An AI cannot settle it alone (see [`STEEP_PLAN_NEEDS_YOU`]).
    pub needs_you: bool,
    /// Why an earlier rewrite did not land, when one did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    /// Who holds the note right now: `automatic` or `on_demand`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leased_by: Option<String>,
    pub source_count: u32,
}

/// `GET /api/steep/worklist`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SteepWorklistResponse {
    pub items: Vec<SteepWorkItem>,
    /// Every out-of-date note in the caller's scope, not just this page of
    /// items.
    pub total: u32,
    /// Pass back as `cursor` for the next page; `None` on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// Items of material in the caller's scope that no note uses yet
    /// (`GET /api/steep/new`). Steep writes notes from them before it brings
    /// the notes above up to date.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub new_total: u32,
    /// Notes whose new sentences wait for a model to read their sources
    /// (`source_check`). Listed after the others and not part of `total`: the
    /// notes are not out of date.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub to_check: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// One numbered source in a claim. The rewrite cites it as `[n]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepSource {
    pub n: u32,
    pub memory_id: String,
    pub text: String,
}

/// `POST /api/steep/claim`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepClaimRequest {
    pub page_id: String,
}

/// What a claim hands the caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepClaimResponse {
    pub page_id: String,
    pub title: String,
    /// `rewrite`, `review_card` or `needs_you`.
    pub plan: String,
    /// Opaque; pass it to commit. Absent when `plan` is `needs_you`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// Unix seconds. Until then no one else may take the note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_until: Option<i64>,
    pub version: i64,
    pub stale_reason: String,
    pub current_content: String,
    /// The note's surviving sources, numbered. A removed source is not here.
    pub sources: Vec<SteepSource>,
    /// For `code_changed`: the code the note relies on, as it reads now, with
    /// what the note should say about it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code: Vec<SteepCode>,
    /// For `judge`: the system prompt every check is asked under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge_instructions: Option<String>,
    /// For `judge`: one question per changed piece of code.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_checks: Vec<SteepCodeCheck>,
    /// The other pages this note relies on, as they read now. Context for the
    /// rewrite, not numbered sources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bases: Vec<SteepBasis>,
    /// Plain words on what to do, or why the note needs the user.
    pub note: String,
}

/// A page a claimed note relies on. When it changed since the note last
/// agreed with it, `before` is the text the note agreed with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepBasis {
    pub page_id: String,
    pub title: String,
    pub version: i64,
    /// The page as it reads now.
    pub content: String,
    /// The text the note last agreed with; absent when nothing changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

/// Code a `code_changed` note relies on, as it reads now. It is context for
/// the rewrite, not a numbered source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepCode {
    pub path: String,
    pub line_start: u32,
    pub line_end: u32,
    /// The lines with a little context, numbered as in the file.
    pub excerpt: String,
    /// What the note should now say, from the model that judged the change.
    pub what_changed: String,
    /// The file was deleted from the repository: `excerpt` shows the lines as
    /// they were, and the rewrite drops or corrects what only they supported.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}

/// One question for the caller's small model in a `judge` claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepCodeCheck {
    pub n: u32,
    pub path: String,
    /// The user prompt; ask it under `judge_instructions`.
    pub prompt: String,
}

/// The small model's reply to one [`SteepCodeCheck`], passed back as-is. A
/// source check can have a second one with the same `n`, to the second question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepCodeAnswer {
    pub n: u32,
    pub answer: String,
}

/// Why a rewrite takes a sentence off the page: a source says otherwise now,
/// another sentence of the page says it, the page said it twice, or only a
/// source that is gone said it.
pub const STEEP_LEFT_OUT_REASONS: [&str; 4] = [
    "no_longer_true",
    "said_elsewhere",
    "repeated",
    "source_gone",
];

/// One sentence a rewrite takes off the page, and why (UX-ASK-8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepLeftOut {
    /// The sentence as the page has it.
    pub sentence: String,
    /// One of [`STEEP_LEFT_OUT_REASONS`].
    pub why: String,
    /// What shows it, copied word for word: the words of a source that say
    /// otherwise, or the sentence of the page that says the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

/// `POST /api/steep/commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepCommitRequest {
    pub token: String,
    /// `rewrite`, `still_accurate` or `release`.
    pub action: String,
    /// The new body for `rewrite`, citing the claim's sources as `[n]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// For `judge`: the answer to each check, by its `n`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<SteepCodeAnswer>,
    /// For `rewrite`: each sentence of the page the new body no longer has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<SteepLeftOut>,
}

/// What a commit did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteepCommitResponse {
    pub page_id: String,
    /// `written`, `review_card`, `still_accurate`, `unchanged`, `released` or
    /// `judged`.
    pub outcome: String,
    /// For `written`: the page's version it wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// Changes of the rewrite to the person's own sentences: they wait for
    /// the person's OK, or were not made.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub changes_waiting: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub changes_not_made: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_card_id: Option<String>,
    /// How many cited sentences the source text backs, e.g. `4/5 verified`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citations: Option<String>,
    /// For `judged`: what the answers settled, e.g. `1 no impact, 1 stale`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judged: Option<String>,
    /// The same commit was already applied; this is its recorded result.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replayed: bool,
    /// A problem in a ```mermaid block that would stop it drawing, one line
    /// per diagram, so the agent fixes or drops it; and which of the person's
    /// sentences the page kept against the rewrite. The write still landed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Related pages the committed page could still link but does not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub link_targets: Vec<String>,
    /// The next protocol action, in plain words for hosts with no Wenlan skill.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub next_step: String,
}

fn is_none_left(value: &usize) -> bool {
    *value == 0
}

/// A page the sentence check changed, or left a suggestion on (UX-HAND-9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedPage {
    pub page_id: String,
    pub title: String,
    /// Sentences changed in place.
    pub changed: usize,
    /// Suggestions that wait for the person.
    pub suggested: usize,
    /// Sentences that no longer hold and could not all change together, so the
    /// page keeps them and stays marked.
    #[serde(default, skip_serializing_if = "is_none_left")]
    pub left: usize,
    /// The page's version before the check, which restoring takes back, and
    /// after it.
    pub before: i64,
    pub version: i64,
    /// The person's own sentences among them, which changed because they typed
    /// the decision themselves (UX-ASK-5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own: Vec<OwnSentenceChange>,
    /// The conversation whose answer changed it, as it named itself in
    /// [`SentenceCheckRequest::chat`]. Any conversation may be told of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// One sentence of the person's own, as it was and as it reads now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnSentenceChange {
    pub before: String,
    pub after: String,
    /// What the person typed that settled it.
    pub said: String,
}

/// `GET /api/steep/sentences` and the `next` under it: a conversation checks
/// the person's pages against what changed (UX-HAND-9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentenceCheck {
    /// Asked how much waits, `Question` means a conversation is at it now.
    pub state: AiMemorySessionState,
    /// Settled decisions, and pages, that nobody has checked yet.
    #[serde(default)]
    pub decisions: usize,
    #[serde(default)]
    pub pages: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<AiMemoryQuestion>,
    /// What this check changed so far.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checked: Vec<CheckedPage>,
    /// Once a check of one decision is over: the pages it did not finish
    /// (UX-HAND-17).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waits: Vec<WaitingPage>,
}

/// `POST /api/steep/sentences/next`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentenceCheckRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<crate::ai_memory_import::AiMemoryAnswer>,
    /// The id of a decision this conversation just saved: only its pages are
    /// checked, now (UX-HAND-17).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    /// A name of the conversation's own, to know its changes by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
}

/// A page that still has to be checked against a decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingPage {
    pub page_id: String,
    pub title: String,
    /// A check was made and could not finish; otherwise none reached it yet.
    pub tried: bool,
}

/// Why a conversation gets no sentence to check, in fixed words.
pub const SENTENCE_CHECK_OTHER_READER: &str = "Only a Claude Code or Codex conversation on this computer checks the person's pages. Nothing was changed. To bring a waiting page up to date from here, use list, claim and commit instead.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_request_parses_without_content() {
        let req: SteepCommitRequest =
            serde_json::from_str(r#"{"token":"t","action":"release"}"#).unwrap();
        assert_eq!(req.action, STEEP_ACTION_RELEASE);
        assert_eq!(req.content, None);
        assert!(req.answers.is_empty());
        assert!(req.left_out.is_empty());
    }

    #[test]
    fn a_claim_without_code_work_carries_no_code_fields() {
        let claim = SteepClaimResponse {
            page_id: "p".into(),
            title: "t".into(),
            plan: STEEP_PLAN_REWRITE.into(),
            token: None,
            held_until: None,
            version: 1,
            stale_reason: "source_updated".into(),
            current_content: String::new(),
            sources: Vec::new(),
            code: Vec::new(),
            judge_instructions: None,
            code_checks: Vec::new(),
            bases: Vec::new(),
            note: String::new(),
        };
        let json = serde_json::to_value(&claim).unwrap();
        for absent in ["code", "judge_instructions", "code_checks", "bases"] {
            assert!(json.get(absent).is_none(), "{absent}");
        }
        let back: SteepClaimResponse = serde_json::from_value(json).unwrap();
        assert_eq!(back, claim);
    }

    #[test]
    fn worklist_omits_absent_cursor() {
        let json = serde_json::to_value(SteepWorklistResponse::default()).unwrap();
        assert!(json.get("next_cursor").is_none());
        assert_eq!(json["total"], 0);
    }
}
