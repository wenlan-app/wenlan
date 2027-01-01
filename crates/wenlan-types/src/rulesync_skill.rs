// SPDX-License-Identifier: Apache-2.0
//! Requests and proposals for skills in a person's tool setup.

use serde::{Deserialize, Serialize};

use crate::{rulesync::RulesSyncReport, skill_registry::SkillPreviewFile};

pub const MAX_SAVED_SKILL_FILES: usize = 100;
pub const MAX_SAVED_SKILL_FILE_BYTES: usize = 256 * 1024;
pub const MAX_SAVED_SKILL_BYTES: usize = 512 * 1024;
pub const PENDING_SKILLS_COMMAND: &str = crate::rulesync::TO_REVIEW_COMMAND;

/// The first word of what a save says when the skill is new.
pub const SKILL_ADDED: &str = "Added";

/// `POST /api/skills/registry/save?read_version=…`: the version `read_skill`
/// showed the AI tool that saves. An older daemon does not look at it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveSkillQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_version: Option<String>,
}

/// Said to an AI tool whose save would drop what changed since it read the skill.
pub const SKILL_CHANGED_SINCE_READ: &str =
    "This skill changed since you read it, and saving your text would drop that change. Call read_skill, put your edit onto the text there, and save again with its `version` as base_version.";

/// What a save says when the skill already held exactly that text.
pub const SKILL_UNCHANGED: &str = "Already the same as the saved skill; nothing changed.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveSkillRequest {
    pub name: String,
    pub description: String,
    /// The Markdown after the skill's front matter.
    pub body: String,
    #[serde(default)]
    pub files: Vec<SavedSkillFile>,
    #[serde(default)]
    pub scope: SavedSkillScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSkillFile {
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SavedSkillScope {
    #[default]
    Shared,
    Tool {
        tool: SavedSkillTool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedSkillTool {
    ClaudeCode,
    Codex,
    GeminiCli,
    Antigravity,
    CopilotCli,
    Cursor,
    OpenCode,
    MuseCode,
}

impl SavedSkillTool {
    pub const ALL: [Self; 8] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::GeminiCli,
        Self::Antigravity,
        Self::CopilotCli,
        Self::Cursor,
        Self::OpenCode,
        Self::MuseCode,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::GeminiCli => "Gemini CLI",
            Self::Antigravity => "Antigravity",
            Self::CopilotCli => "GitHub Copilot CLI",
            Self::Cursor => "Cursor",
            Self::OpenCode => "OpenCode",
            Self::MuseCode => "Muse Code",
        }
    }

    /// The agent id a person types in the terminal, as in
    /// `wenlan rules use-shared-again claude-code`.
    pub fn agent_id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::GeminiCli => "gemini-cli",
            Self::Antigravity => "antigravity",
            Self::CopilotCli => "copilot-cli",
            Self::Cursor => "cursor",
            Self::OpenCode => "opencode",
            Self::MuseCode => "muse-code",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillProposal {
    /// Identifies the exact text, scope, and origin the person reviewed.
    pub id: String,
    pub name: String,
    pub origin: SkillProposalOrigin,
    pub scope: SavedSkillScope,
    pub files: Vec<SkillPreviewFile>,
    /// Present when `files` contains only changed paths from a managed skill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<SkillProposalChanges>,
    /// The saved skill changed after the version the proposer read.
    #[serde(default)]
    pub base_changed: bool,
    /// The proposer's edit and the newer saved skill touch the same lines,
    /// so accepting replaces the newer lines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub base_conflict: bool,
    /// The personal tool ids (as in a rule plan) an accepted change reaches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reaches_tools: Vec<String>,
    /// Other AI tools that saved a different version of this skill while this
    /// one waits: the person decides between the versions (UX-SKILL-50).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_saved_by: Vec<String>,
    /// Those other versions, each as a change of its own, so the person can
    /// see them. Leaving this card out brings the newest of them up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_versions: Vec<SkillProposal>,
    /// A web AI app suggested it, not an AI tool on this computer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_web: bool,
    /// Why an AI tool's save of a skill the person holds asks instead of going
    /// on by itself: the check that stopped it (UX-SKILL-50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<SkillHold>,
    /// Two or more tools hold their own copy of this skill and the texts
    /// differ: one card, the newest copy as its text (UX-SKILL-53).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub twin: Option<SkillTwin>,
    /// Other tools whose own copy holds exactly this change to a skill Wenlan
    /// holds: one card, and its answer covers each of them (UX-SKILL-53).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub same_in: Vec<SavedSkillTool>,
}

/// The name in place of an AI tool's when a skill came along from another of
/// the person's computers, through the library.
pub const FROM_LIBRARY: &str = "another computer";

/// Who made a version of a skill that waits beside a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionMaker {
    /// A tool's own copy in its skills folder, or an AI tool it names.
    Tool(SavedSkillTool),
    /// An AI tool on this computer that did not say which.
    AiTool,
    /// A web AI app.
    WebApp,
    /// It came along from another of the person's computers.
    OtherComputer,
}

impl SkillProposal {
    pub fn made_by(&self) -> VersionMaker {
        match &self.origin {
            SkillProposalOrigin::Tool { tool } => VersionMaker::Tool(*tool),
            SkillProposalOrigin::Agent { agent } if agent == FROM_LIBRARY => {
                VersionMaker::OtherComputer
            }
            SkillProposalOrigin::Agent { agent } if !self.from_web => SavedSkillTool::ALL
                .iter()
                .find(|tool| tool.agent_id() == agent)
                .map_or(VersionMaker::AiTool, |tool| VersionMaker::Tool(*tool)),
            _ if self.from_web => VersionMaker::WebApp,
            _ => VersionMaker::AiTool,
        }
    }
}

/// The tools that each keep their own, different copy of one skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillTwin {
    /// The tool whose copy was changed last.
    pub newer: SavedSkillTool,
    /// The other tools that hold the skill, newest first; a copy that reads
    /// the same as the newer one is named too.
    pub older: Vec<SavedSkillTool>,
    /// Each different text, the newest first, so the person can pick either.
    /// Empty when a copy changed since the question was made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wordings: Vec<SkillWording>,
    /// `wordings` say every difference. Otherwise a screen offers the changes
    /// too, so nobody picks a text with a part they were not shown.
    #[serde(default)]
    pub all_said: bool,
}

/// One text of a skill whose copies differ, in the words only it has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillWording {
    /// The tools whose copy reads this way, newest first. Answering with the
    /// first one's scope puts this text in every tool that holds the skill.
    pub tools: Vec<SavedSkillTool>,
    /// The sentences this text has and the one it is compared with lacks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub says: Vec<String>,
    /// Set when `says` is empty: the sentences this text does without.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lacks: Vec<String>,
    /// Sentences that differ beyond the ones listed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more: usize,
    /// Other files of the skill that differ, by path in its folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_files: Vec<String>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// The check that stopped an AI tool's save from going to the tools by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillHold {
    /// The save adds a line or file that can run a command.
    RunsCommand,
    /// The save holds text that looks like a key or password.
    LooksLikeKey,
    /// The save holds text a person could not see.
    HiddenText,
    /// The save adds or removes a file.
    FileAddedOrRemoved,
    /// Another version of the skill waits: a tool's own copy or an AI tool's save.
    OtherVersion,
    /// The person undid or left out this text before.
    UndoneBefore,
    /// The person left out another version of this skill, and this one came up.
    LeftOutOther,
    /// Saved before Wenlan kept save times.
    NoSaveTime,
    /// The skill changed after this save was drafted.
    SkillChanged,
    /// The skill is under review: a person is still deciding on it.
    UnderReview,
    /// The skill came from an author.
    FromAuthor,
    /// A tool keeps its own version of this skill.
    ToolHasOwnVersion,
    /// A connected tool has never been given this skill.
    ToolNeverHadIt,
    /// A tool's copy is missing.
    ToolCopyMissing,
    /// The daemon is reachable beyond this computer.
    ListensBeyondComputer,
    /// Delivery could not be completed.
    DeliveryFailed,
}

impl SkillHold {
    /// The reason in plain words, for the terminal.
    pub fn sentence(self) -> &'static str {
        match self {
            Self::RunsCommand => "It adds a line that can run a command.",
            Self::LooksLikeKey => "It holds text that looks like a key.",
            Self::HiddenText => "It holds text you could not see.",
            Self::FileAddedOrRemoved => "It adds or removes a file.",
            Self::OtherVersion => "Another version of this skill is waiting.",
            Self::UndoneBefore => "You undid this text before.",
            Self::LeftOutOther => "You left out another version of this skill.",
            Self::NoSaveTime => "Saved before this update, so it waits for you.",
            Self::SkillChanged => "The skill changed after this was saved.",
            Self::UnderReview => "You are still deciding on this skill.",
            Self::FromAuthor => "This skill came from an author.",
            Self::ToolHasOwnVersion => "An AI tool keeps its own version of this skill.",
            Self::ToolNeverHadIt => "A connected AI tool does not have this skill yet.",
            Self::ToolCopyMissing => "An AI tool's copy of this skill is missing.",
            Self::ListensBeyondComputer => "Wenlan listens beyond this computer.",
            Self::DeliveryFailed => "Wenlan could not send this skill to the tools.",
        }
    }

    pub fn is_delivery(self) -> bool {
        matches!(
            self,
            Self::ToolCopyMissing | Self::ListensBeyondComputer | Self::DeliveryFailed
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillProposalChanges {
    /// Paths removed from the managed skill; added and changed paths are in `files`.
    pub removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub oversized: Vec<OversizedSkillFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<SkillPermissionChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPermissionChange {
    pub path: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OversizedSkillFile {
    pub path: String,
    pub before: Option<SkillFileDigest>,
    pub after: SkillFileDigest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFileDigest {
    pub bytes: usize,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDeliveryPreview {
    pub token: String,
    pub files: Vec<SkillDeliveryChange>,
    pub blocked: Vec<String>,
    /// The blocked paths where the tool already keeps its own copy of this
    /// skill, which Wenlan does not write over from here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_own_copy: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleared_overrides: Vec<SavedSkillTool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDeliveryChange {
    /// Home-relative destination, including the tool's folder.
    pub path: String,
    /// The previous spelling of a path on a case-insensitive volume.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<String>,
    pub before: Option<SkillDeliveryFile>,
    pub after: Option<SkillDeliveryFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDeliveryFile {
    pub digest: SkillFileDigest,
    pub permissions: String,
    /// Directory entries also appear in the existing destination list.
    #[serde(default, skip_serializing_if = "is_false")]
    pub directory: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SkillProposalOrigin {
    Agent { agent: String },
    Tool { tool: SavedSkillTool },
    Delivery { tool: SavedSkillTool },
}

/// How Wenlan's card takes a skill save back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUndo {
    /// Names this save as it stands: a later save of the skill ends it.
    pub code: String,
    /// How many saves in a row it takes back.
    pub saves: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SaveSkillResult {
    Saved {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        outdated: bool,
        name: String,
        delivery: Option<RulesSyncReport>,
        /// For an AI tool's save that can still be taken back.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        undo: Option<SkillUndo>,
    },
    Proposed {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        outdated: bool,
        proposal: SkillProposal,
    },
    ReviewPreview {
        proposal: SkillProposal,
        delivery: SkillDeliveryPreview,
    },
    Dismissed {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillProposalsResponse {
    pub proposals: Vec<SkillProposal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillReviewRequest {
    pub id: String,
    pub action: SkillReviewAction,
    /// Choose the original tool or shared scope when accepting a tool's change.
    #[serde(default)]
    pub scope: Option<SavedSkillScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillReviewAction {
    Preview,
    Accept,
    Dismiss,
}

/// A skill an AI tool proposed, waiting for the person, that their AI tool
/// may ask about in its own question box on this computer: every file it
/// adds or changes is a Markdown text file the question can show whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiToolWaitingSkill {
    pub id: String,
    pub name: String,
    /// No saved skill has this name yet.
    pub new_skill: bool,
    /// The tools an accepted skill reaches, by display name.
    pub tools: Vec<String>,
    /// The delivery preview's token; the answer must name it.
    pub token: String,
    /// Each added or changed file, whole, before and after.
    pub files: Vec<SkillTextChange>,
    /// Set when two tools changed the skill differently: the person picks one
    /// of these, or keeps each tool's own. `files` is empty then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wordings: Vec<SkillWording>,
}

/// What the person picked when two tools' copies of a skill differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SkillPick {
    /// The text this tool has now, for every tool that holds the skill.
    Use { tool: SavedSkillTool },
    /// Each tool keeps its own text.
    KeepOwn,
}

/// One Markdown file of a proposed skill, as it is and as it would be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillTextChange {
    pub path: String,
    /// Empty for a new file.
    pub before: String,
    pub after: String,
}

impl SkillTextChange {
    /// The line naming this file in the question: "SKILL.md (new):" for a
    /// new file, shown whole; the path for a changed one.
    pub fn title(&self) -> String {
        if self.before.is_empty() {
            format!("{} (new):", self.path)
        } else {
            self.path.clone()
        }
    }

    /// The question's lines for this file.
    ///
    /// A new file is shown whole and as it is, every line after "  | ",
    /// blank lines and headings too ([`new_file_lines`]). A changed file
    /// shows each line taken out or put in, in its place, as
    /// [`crate::personal_rules::shown_text_lines`] shows a rule change;
    /// `SKILL.md`'s front matter is shown as its `name:` and `description:`
    /// lines, the shape Wenlan writes, and the `---` lines around them never
    /// change.
    ///
    /// `None` when the file is not Markdown, is taken out, its front matter
    /// has another shape, nothing is taken out or put in, or the file cannot
    /// be shown whole and safely in a plain question.
    pub fn shown_lines(&self) -> Option<Vec<String>> {
        // The path is shown as it is, so it holds only plain path characters.
        let plain_path = self
            .path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
        if !plain_path || !self.path.ends_with(".md") || self.after.is_empty() {
            return None;
        }
        if self.before.is_empty() {
            return new_file_lines(&self.path, &self.after);
        }
        let before = readable(&self.path, &self.before)?;
        let after = readable(&self.path, &self.after)?;
        let shown = crate::personal_rules::shown_text_lines(&before, &after)?;
        shown
            .iter()
            .any(|line| line.is_change())
            .then(|| shown.iter().map(|line| line.asked()).collect())
    }
}

/// A new file, every line as it is after "  | " ("  |" for a blank line).
/// A new file has no place to name, so headings and blank lines are shown
/// as they are, and so are fenced code blocks, whose lines are shown as
/// text. `SKILL.md` must start with the front matter Wenlan writes, whose
/// `---` lines are shown too.
///
/// `None` for a character the box may not show as itself, a tab, trailing
/// spaces, and outside a code block anything a rule question refuses other
/// than a heading or a blank line: an HTML tag or comment, a link or
/// footnote definition, a link, an image or a table, a link left open, a
/// rule or underline line. A fence must open with a plain word or nothing
/// after its marks, and close.
fn new_file_lines(path: &str, text: &str) -> Option<Vec<String>> {
    use crate::personal_rules::{hidden_char, hides_text, shapes_the_text};

    let lines: Vec<&str> = text.lines().collect();
    let front = if path == "SKILL.md" {
        readable(path, text)?;
        4
    } else {
        0
    };
    // The closing marks of the fence the line is in.
    let mut fence: Option<&str> = None;
    for (at, line) in lines.iter().enumerate() {
        if line.chars().any(|c| c == '\t' || hidden_char(c)) || *line != line.trim_end() {
            return None;
        }
        let marks = ["```", "~~~"]
            .into_iter()
            .find(|marks| line.trim_start().starts_with(marks));
        match (fence, marks) {
            // Inside a block, only its closing line may hold fence marks.
            (Some(open), Some(_)) if *line == open => fence = None,
            (Some(_), Some(_)) => return None,
            (Some(_), None) => {}
            (None, Some(marks)) => {
                let info = line.strip_prefix(marks)?;
                if !info
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+'))
                    || info.starts_with(['`', '~'])
                {
                    return None;
                }
                fence = Some(marks);
            }
            (None, None) => {
                let front_matter_mark = at < front && *line == "---" && (at == 0 || at == 3);
                if !line.is_empty()
                    && !front_matter_mark
                    && (shapes_the_text(line) || hides_text(line))
                {
                    return None;
                }
            }
        }
    }
    (fence.is_none() && lines.iter().any(|line| !line.is_empty())).then(|| {
        lines
            .iter()
            .map(|line| {
                if line.is_empty() {
                    "  |".to_string()
                } else {
                    format!("  | {line}")
                }
            })
            .collect()
    })
}

/// The text the person reads: for `SKILL.md`, its front matter's two lines
/// followed by the body, without the fixed `---` lines around them.
fn readable(path: &str, text: &str) -> Option<String> {
    if path != "SKILL.md" || text.is_empty() {
        return Some(text.to_owned());
    }
    let rest = text.strip_prefix("---\n")?;
    let (name, rest) = rest.split_once('\n')?;
    let (description, rest) = rest.split_once('\n')?;
    let body = rest.strip_prefix("---\n")?;
    // A quoted value with an escape is read back decoded, so it would not
    // say what the question shows.
    (name.starts_with("name: ")
        && description.starts_with("description: ")
        && ![name, description].iter().any(|line| line.contains('\\')))
    .then(|| format!("{name}\n{description}\n{body}"))
}

/// The person's yes to a waiting skill, given in their AI tool's own
/// question box and bound to the delivery they were shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiToolSkillAnswerRequest {
    pub id: String,
    pub token: String,
    /// Where the yes was given. Only the host's own question box answers a
    /// skill; left out, it counts as the card's button and is refused.
    #[serde(default)]
    pub source: crate::personal_rules::AiToolAnswerSource,
    /// Only for a skill listed with `wordings`, which needs one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pick: Option<SkillPick>,
}

/// An AI tool takes back skills it suggested that still wait for the person
/// (`withdraw_skill`, or `save_skill` with `replaces`). Only that tool's own
/// waiting suggestions are taken back; nothing reaches or leaves any tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WithdrawSkillsRequest {
    pub names: Vec<String>,
}

/// Which named skills had a waiting suggestion from this AI tool that is now
/// gone, and which had none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawSkillsResponse {
    pub withdrawn: Vec<String>,
    pub not_waiting: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outdated: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, before: &str, after: &str) -> SkillTextChange {
        SkillTextChange {
            path: path.into(),
            before: before.into(),
            after: after.into(),
        }
    }

    #[test]
    fn ux_chat_20_a_new_skill_md_is_shown_whole_and_a_change_in_place() {
        let new = change(
            "SKILL.md",
            "",
            "---\nname: run-tests\ndescription: \"Run the tests.\"\n---\n# Run tests\n\nBefore you push:\n\n```sh\ncargo test --workspace | tee test.log\n```\n",
        );
        assert_eq!(new.title(), "SKILL.md (new):");
        assert_eq!(
            new.shown_lines().unwrap(),
            [
                "  | ---",
                "  | name: run-tests",
                "  | description: \"Run the tests.\"",
                "  | ---",
                "  | # Run tests",
                "  |",
                "  | Before you push:",
                "  |",
                "  | ```sh",
                "  | cargo test --workspace | tee test.log",
                "  | ```",
            ]
        );
        let changed = change(
            "SKILL.md",
            "---\nname: run-tests\ndescription: \"Run the tests.\"\n---\nRun cargo test.\n",
            "---\nname: run-tests\ndescription: \"Run the tests.\"\n---\nRun cargo test --all.\n",
        );
        assert_eq!(changed.title(), "SKILL.md");
        assert_eq!(
            changed.shown_lines().unwrap(),
            [
                "  after: description: \"Run the tests.\"",
                "  remove: Run cargo test.",
                "  add: Run cargo test --all.",
            ]
        );
    }

    #[test]
    fn ux_chat_20_what_a_skill_question_cannot_show_is_refused() {
        for (path, before, after) in [
            // Not Markdown.
            ("run.sh", "", "cargo test\n"),
            ("notes.txt", "", "Plain words.\n"),
            // A path the box may not show as itself.
            ("*notes*.md", "", "Plain words.\n"),
            // Taken out whole.
            ("notes.md", "Plain words.\n", ""),
            // Front matter of another shape.
            ("SKILL.md", "", "---\nname: x\n---\nBody.\n"),
            ("SKILL.md", "", "Body without front matter.\n"),
            // A front matter value with an escape, new or changed.
            (
                "SKILL.md",
                "",
                "---\nname: x\ndescription: \"Say \\\"hi\\\"\\u0021\"\n---\nBody.\n",
            ),
            (
                "SKILL.md",
                "---\nname: x\ndescription: \"Plain.\"\n---\nBody.\n",
                "---\nname: x\ndescription: \"Tab\\there.\"\n---\nBody.\n",
            ),
            // A changed file still may not add a heading or a blank line.
            ("notes.md", "One.\n", "# Title\nOne.\n"),
            ("notes.md", "One.\n", "One.\n\nTwo.\n"),
            // A new file with a hidden link, an HTML tag or comment, a rule
            // line, a definition or a table.
            ("notes.md", "", "See [here](https://example.com).\n"),
            ("notes.md", "", "<details>\nHidden.\n</details>\n"),
            ("notes.md", "", "Text <!-- hidden -->\n"),
            ("notes.md", "", "One.\n\n---\n"),
            ("notes.md", "", "[x]: https://example.com\n"),
            ("notes.md", "", "| a | b |\n"),
            // A fence left open, one with more than a word after its marks,
            // an indented one, or fence marks inside a block.
            ("notes.md", "", "```sh\ncargo test\n"),
            ("notes.md", "", "```sh title=\"x\"\ncargo test\n```\n"),
            ("notes.md", "", "  ```\ncargo test\n  ```\n"),
            ("notes.md", "", "```\n~~~\n```\n"),
            // A tab, trailing spaces or a hidden character.
            ("notes.md", "", "\tIndented.\n"),
            ("notes.md", "", "Break here.  \n"),
            ("notes.md", "", "Zero\u{200b}width.\n"),
            // Only blank lines.
            ("notes.md", "", "\n\n"),
            // Nothing changes.
            ("notes.md", "Same.\n", "Same.\n"),
        ] {
            assert_eq!(
                change(path, before, after).shown_lines(),
                None,
                "{path}: {after:?}"
            );
        }
    }
}
