// SPDX-License-Identifier: Apache-2.0
//! Requests and proposals for skills in a person's tool setup.

use serde::{Deserialize, Serialize};

use crate::{rulesync::RulesSyncReport, skill_registry::SkillPreviewFile};

pub const MAX_SAVED_SKILL_FILES: usize = 100;
pub const MAX_SAVED_SKILL_FILE_BYTES: usize = 256 * 1024;
pub const MAX_SAVED_SKILL_BYTES: usize = 512 * 1024;
pub const PENDING_SKILLS_COMMAND: &str = crate::rulesync::TO_REVIEW_COMMAND;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SaveSkillResult {
    Saved {
        name: String,
        delivery: Option<RulesSyncReport>,
    },
    Proposed {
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
    /// The question's lines for this file: each line taken out or put in,
    /// in its place, as [`crate::personal_rules::shown_text_lines`] shows a
    /// rule change. `SKILL.md`'s front matter is shown as its `name:` and
    /// `description:` lines, the shape Wenlan writes; the `---` lines around
    /// them never change. A new file's last newline is not shown.
    ///
    /// `None` when the file is not Markdown, is taken out, its front matter
    /// has another shape, nothing is taken out or put in, or the change
    /// cannot be shown whole and safely in a plain question.
    pub fn shown_lines(&self) -> Option<Vec<String>> {
        // The path is shown as it is, so it holds only plain path characters.
        let plain_path = self
            .path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
        if !plain_path || !self.path.ends_with(".md") || self.after.is_empty() {
            return None;
        }
        let before = readable(&self.path, &self.before)?;
        let mut after = readable(&self.path, &self.after)?;
        if before.is_empty() && !after.ends_with('\n') {
            after.push('\n');
        }
        let shown = crate::personal_rules::shown_text_lines(&before, &after)?;
        shown
            .iter()
            .any(|line| line.is_change())
            .then(|| shown.iter().map(|line| line.asked()).collect())
    }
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
    (name.starts_with("name: ") && description.starts_with("description: "))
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
    fn ux_chat_20_a_new_skill_md_is_shown_with_its_front_matter_lines() {
        let new = change(
            "SKILL.md",
            "",
            "---\nname: run-tests\ndescription: \"Run the tests.\"\n---\nRun cargo test before you push.",
        );
        assert_eq!(
            new.shown_lines().unwrap(),
            [
                "  at the very top:",
                "  add: name: run-tests",
                "  add: description: \"Run the tests.\"",
                "  add: Run cargo test before you push.",
            ]
        );
        let changed = change(
            "SKILL.md",
            "---\nname: run-tests\ndescription: \"Run the tests.\"\n---\nRun cargo test.\n",
            "---\nname: run-tests\ndescription: \"Run the tests.\"\n---\nRun cargo test --all.\n",
        );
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
            // A heading, a blank line or a hidden link.
            ("notes.md", "", "# Title\n"),
            ("notes.md", "", "One.\n\nTwo.\n"),
            ("notes.md", "", "See [here](https://example.com).\n"),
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
