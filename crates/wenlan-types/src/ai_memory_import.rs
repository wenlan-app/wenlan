// SPDX-License-Identifier: Apache-2.0
//! Wire shapes of following what Claude Code and Codex remember on this
//! computer (`/api/import/ai-memory`).

use serde::{Deserialize, Serialize};

/// What one pass over the tools' memory did: where each memory it read went.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportCounts {
    /// Memories read.
    pub read: usize,
    /// Left out by the secret and personal-data patterns.
    pub sensitive: usize,
    /// Left out by the four questions (tool habits, expiring, private, unsure).
    pub not_knowledge: usize,
    /// Wenlan already holds it: nothing added.
    pub already: usize,
    /// Added as new points.
    pub added: usize,
    /// Disagreed with what Wenlan holds, or could not be told: left out.
    pub conflicts: usize,
    /// A model call failed, so these were not decided; tried again later.
    pub undecided: usize,
    /// Edited in the tool, so their point was brought up to date.
    #[serde(default)]
    pub updated: usize,
    /// Points removed because the tool dropped them. Always 0 since Wenlan's
    /// memory became the record: a tool's copy dropping a line keeps the
    /// point. Kept so older readers of the counts still parse.
    #[serde(default)]
    pub removed: usize,
    /// New or edited, waiting for a model to read them.
    #[serde(default)]
    pub waiting: usize,
}

/// Memories one tool keeps on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryToolCount {
    /// `claude-code` or `codex`.
    pub tool: String,
    pub memories: usize,
}

/// Following, while it is on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryImportSummary {
    /// When the person turned it on.
    pub at: i64,
    /// When the tools' memory was last read.
    #[serde(default)]
    pub last_at: i64,
    /// What that last pass did, on its own: a pass with nothing new says
    /// `added: 0`. What came in over every pass and is still there is
    /// `brought_in`.
    pub counts: ImportCounts,
    pub by_tool: Vec<AiMemoryToolCount>,
    /// For each tool, the memories the last pass left waiting for a model
    /// (`counts.waiting` split by tool): a tool with some waiting is not
    /// read yet, whatever `by_tool` says. A tool with none is left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_by_tool: Vec<AiMemoryToolCount>,
    /// For each tool, the memories following brought in that are still in
    /// Wenlan as written: what Undo for that tool takes back. A tool with
    /// none is left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brought_in: Vec<AiMemoryToolCount>,
    /// Tools the person stopped following (Undo for one tool); the others
    /// are still followed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stopped: Vec<String>,
}

/// Why an installed Codex is not used, for a terminal or an AI tool.
pub const CODEX_REFUSED: &str =
    "Codex is installed, but Wenlan could not make sure it stays out of \
     your files, so Wenlan does not run it.";

/// `GET /api/import/ai-memory`: what is on this computer to follow, and
/// following, if it is on. Counts only; no memory text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryImportStatus {
    /// Current memories waiting for the person to decide.
    #[serde(default)]
    pub held: usize,
    pub found: Vec<AiMemoryToolCount>,
    /// A model to read the memories with is set up.
    pub ready: bool,
    /// Codex is installed here and would read, but Wenlan could not make sure
    /// it stays out of the person's files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub codex_refused: bool,
    pub import: Option<AiMemoryImportSummary>,
    /// Why following, though on, cannot read the tools now, and what to do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The tools are being read now, or a read asked for waits for the one
    /// running: what each tool brought in may still grow.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reading: bool,
    /// The person turned it off: it stays off until they turn it on again.
    /// With `import` unset and this false nobody has decided, and following
    /// starts by itself once background AI is ready and a tool keeps
    /// memories here (UX-MEM-9).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// What the person has not been told yet about following having started
    /// by itself: set once something came in, until one surface says it
    /// (`POST /api/import/ai-memory/told`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<AiMemoryNotice>,
}

/// What the person is told once, after following brought something in
/// (UX-MEM-9): on whichever surface they meet first; the others then stay
/// quiet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryNotice {
    /// Memories that came in and are still in Wenlan.
    pub memories: usize,
    /// The tools they came from, as named to the person ("Claude Code").
    pub tools: Vec<String>,
    /// More are waiting to be read, or being read now.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    /// The notice in words, for a terminal or an AI tool.
    pub text: String,
    /// How to take it back or turn it off from a terminal.
    pub how: String,
}

/// `POST /api/import/ai-memory/told`: the notice, when this call is the one
/// that tells the person; `None` when there is nothing to tell or another
/// surface already told them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryTold {
    pub notice: Option<AiMemoryNotice>,
}

/// `POST /api/import/ai-memory/undo`: following turned off and what it
/// brought in taken back, if it was on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryImportUndo {
    pub undone: Option<AiMemoryImportSummary>,
}

/// `POST /api/import/ai-memory/undo-tool` and `/api/import/ai-memory/follow-tool`:
/// the one tool the person names (`claude-code` or `codex`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryToolRequest {
    pub tool: String,
}

/// `POST /api/import/ai-memory/undo-tool`: what following brought in from
/// one tool taken back, and that tool no longer followed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryToolUndo {
    pub tool: String,
    /// Memories taken back. One the person edited since is theirs and stays.
    pub taken_back: usize,
    /// Following as it stands now.
    pub import: Option<AiMemoryImportSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemorySources {
    pub tools: Vec<AiMemorySourceTool>,
    pub memories: std::collections::BTreeMap<String, Vec<String>>,
    pub both: usize,
    pub held: usize,
    pub left_out: Vec<AiMemoryLeftOut>,
    /// Every memory, each counted once.
    #[serde(default)]
    pub total: usize,
    /// Every memory by project, most memories first. One noted in two
    /// projects is in both.
    #[serde(default)]
    pub projects: Vec<AiMemoryProject>,
    /// Why no project is sorted into topics by itself now (UX-MEM-12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topics_wait: Option<MemoryTopicProblem>,
    /// Codex is installed here and would read, but Wenlan could not make sure
    /// it stays out of the person's files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub codex_refused: bool,
    /// Work folders did not answer in time, so some project names
    /// may be wrong or out of date (UX-MEM-11).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folders_unread: bool,
    /// Folders the system held back, so some of it is a guess (UX-MEM-11).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held_folders: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryProject {
    pub project: crate::requests::MemoryProject,
    #[serde(flatten)]
    pub group: AiMemoryGroup,
    /// The tools whose notes put a memory here.
    pub tools: std::collections::BTreeSet<String>,
    /// Its topics once it is sorted, most memories first and
    /// those not filed yet last; empty until then (UX-MEM-12).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub topics: Vec<AiMemoryTopic>,
    /// The sort running now, or why the last one stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<MemoryTopicSort>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryTopic {
    pub topic: crate::requests::MemoryTopic,
    #[serde(flatten)]
    pub group: AiMemoryGroup,
}

/// `POST /api/memory/sort-topics`: sort this project's memories into topics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortTopicsRequest {
    pub project: crate::requests::MemoryProject,
}

/// Sorting one project into topics.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryTopicSort {
    /// Memories read so far, of `total`.
    pub done: usize,
    pub total: usize,
    /// Why it stopped. Nothing was changed then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<MemoryTopicProblem>,
}

/// A project with fewer memories is not sorted: its topics came out thin.
pub const MIN_MEMORIES_TO_SORT: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryTopicProblem {
    /// No AI model is set up to sort with.
    NoModel,
    /// The model did not answer, or not in a way that could be used.
    NoAnswer,
    /// The topics could not be written down.
    NotSaved,
    /// Background work is on demand, so only the person starts a sort.
    OnDemand,
    /// Too few are left without those on hold or that look like a secret.
    TooFew,
}

/// The memories of one project, or of one topic in it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryGroup {
    pub count: usize,
    pub held: usize,
    /// How many of them more than one tool noted.
    pub both: usize,
    /// How many of them only this tool noted, by tool.
    pub only: std::collections::BTreeMap<String, usize>,
    /// Its newest memories, newest first: enough for two under every filter.
    pub newest: Vec<AiMemoryNewest>,
}

/// One of a project's newest memories, by its first line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryNewest {
    pub source_id: String,
    pub line: String,
    pub held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemorySourceTool {
    pub tool: String,
    pub tool_name: String,
    pub folder: String,
    pub only: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryLeftOut {
    pub reason: String,
    pub notes: usize,
}

/// Why a conversation gets no question, in fixed words that hold nothing of
/// the notes, so an AI tool may be told them.
pub const OLD_LEDGER: &str = "What your AI tools remember was set up by an older Wenlan and has stopped reading them. Turn it off, then on again to read them afresh.";
pub const NEWER_LEDGER: &str =
    "What your AI tools remember was set up by a newer Wenlan; update Wenlan to keep reading them";
pub const OTHER_READER: &str = "Only a Claude Code or Codex conversation on this computer reads these notes. Nothing was read.";
pub const QUESTION_CLOSED: &str = "That question is closed: it was answered already, or waited too long. Call again without an answer for the open one.";

/// Whether `reason` is one of the refusals above.
pub fn is_fixed_refusal(reason: &str) -> bool {
    [OLD_LEDGER, NEWER_LEDGER, OTHER_READER, QUESTION_CLOSED].contains(&reason)
}

/// What a conversation reading the tools' notes is told (UX-MEM-14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiMemorySessionState {
    /// Answer `question`, then call again with the answer.
    Question,
    /// Notes are waiting, or the next question is not ready: call (again).
    Waiting,
    /// Every note was read.
    Done,
    /// The pass ended with `unread` notes not read: an answer was missing or
    /// could not be used.
    Unfinished,
    /// The person turned reading the tools' notes off.
    Off,
    /// Wenlan reads them in the background by itself.
    Automatic,
}

/// One question about the notes, in full.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryQuestion {
    pub id: String,
    pub text: String,
}

/// The answer to the question with this id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemoryAnswer {
    pub id: String,
    pub text: String,
}

/// `GET /api/import/ai-memory/session` and the `next` under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemorySession {
    pub state: AiMemorySessionState,
    /// Notes nobody has read yet, where `state` is about them.
    #[serde(default)]
    pub unread: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<AiMemoryQuestion>,
}

/// `POST /api/import/ai-memory/session/next`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiMemorySessionRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<AiMemoryAnswer>,
}
