// SPDX-License-Identifier: Apache-2.0
//! Read-only view of every skill the person holds, for an AI tool that reads
//! a skill when a task needs it (`read_skill`). Three stores feed it: the
//! adopted personal setup, skills the person saved and accepted, and skills
//! installed from the registry that passed their checks.

use serde::{Deserialize, Serialize};

/// Longest file, in bytes, whose text a read returns. A longer file is
/// listed by name with `readable: false`.
pub const HELD_SKILL_MAX_FILE_BYTES: usize = 64 * 1024;

/// Where the person keeps the skill. When two stores hold the same name,
/// the personal setup wins, then the saved skills, then the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldSkillStore {
    /// Taken in from the person's AI tool folders.
    Personal,
    /// Saved through `save_skill` or the app and accepted by the person.
    Saved,
    /// Installed from skills.sh or another source, checks passed.
    Registry,
    /// Shipped with Wenlan and listed only for the owner's web connection.
    Builtin,
}

/// Where the skill is used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HeldSkillScope {
    /// Every AI tool and every Space.
    Every,
    /// Only these AI tools (Wenlan's tool ids).
    Tools { tools: Vec<String> },
    /// Only while working in this Space.
    Space { name: String },
}

/// One file in a skill folder, by its path relative to that folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSkillFileEntry {
    pub path: String,
    /// Whether `read_skill` returns this file's text: UTF-8 text, at most
    /// [`HELD_SKILL_MAX_FILE_BYTES`], and not a file that can run.
    pub readable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSkillSummary {
    pub name: String,
    /// The front matter `description`, on one line.
    pub description: Option<String>,
    pub store: HeldSkillStore,
    pub scope: HeldSkillScope,
    pub files: Vec<HeldSkillFileEntry>,
    #[serde(default)]
    pub version: String,
    /// The last web-app suggestion for this skill and what became of it.
    #[serde(default)]
    pub last_suggestion: Option<crate::personal_rules::WebSuggestionState>,
    /// The managed tools (Wenlan's tool ids) whose skills folder holds this
    /// skill on disk now, which can differ from `scope`. Only for the app's
    /// Skills page: absent for a Space's skill, without a setup, and in what
    /// an AI tool reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered: Option<Vec<String>>,
}

/// `GET /api/rules/personal/skills`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSkillsList {
    pub skills: Vec<HeldSkillSummary>,
    /// The tools Wenlan manages (Wenlan's tool ids): a skill `delivered` to
    /// all of them is in every AI tool. Empty without a setup and in what an
    /// AI tool reads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
}

/// `POST /api/rules/personal/skills/read`. Without `file`, the skill's
/// `SKILL.md` is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldSkillReadRequest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSkillRead {
    pub name: String,
    pub description: Option<String>,
    pub store: HeldSkillStore,
    pub scope: HeldSkillScope,
    /// The path that was read, relative to the skill folder.
    pub file: String,
    pub text: String,
    /// Every file in the skill, the one read included.
    pub files: Vec<HeldSkillFileEntry>,
    #[serde(default)]
    pub version: String,
    /// The last web-app suggestion for this skill and what became of it.
    #[serde(default)]
    pub last_suggestion: Option<crate::personal_rules::WebSuggestionState>,
}
