// SPDX-License-Identifier: Apache-2.0
//! Personal rule plans and their recorded origins.

use serde::{Deserialize, Serialize};

/// The caller must choose a layer; an absent layer is not a default.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PersonalRuleLayer {
    Shared,
    Tool {
        tool: String,
    },
    /// A personal rule whose full text is read only when its `when` applies.
    ReadWhenNeeded {
        name: String,
    },
}

/// A line's origin, when the evidence for that line is still available.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalRuleOrigin {
    pub author: Option<String>,
    pub proposer: Option<String>,
    pub confirmer: Option<String>,
    pub layer: PersonalRuleLayer,
    /// Unix time in seconds, or null for an unknown earlier version.
    pub time: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<PersonalRulePageOrigin>,
    /// A page also supplied an existing shared line. Removing the page's
    /// contribution must leave the original shared line in place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept_shared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalRulePageOrigin {
    pub location: PageRuleLocation,
    pub rule_id: String,
    pub author: Option<String>,
    pub proposer: String,
    pub confirmer: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PageRuleLocation {
    /// Conversation preferences have a line position but no page.
    pub page_id: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageRuleMergePreview {
    pub rule_count: usize,
    pub excluded: Vec<PageRuleLocation>,
    pub excludes_space_only: bool,
}

/// Origin records are bound to a whole layer's exact content. If another
/// writer changes that content, stale records must not be used as attribution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalRuleLayerOrigins {
    pub layer: PersonalRuleLayer,
    pub content_digest: String,
    /// One entry per line, in order; null means unknown, not AI-authored.
    pub lines: Vec<Option<PersonalRuleOrigin>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalRuleShowRequest {
    pub layer: PersonalRuleLayer,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalRuleShow {
    pub layer: PersonalRuleLayer,
    pub text: String,
    pub origins: Vec<Option<PersonalRuleOrigin>>,
    pub affected_tools: Vec<String>,
}

/// The rules every tool gets, and each tool's own lines, as they stand now.
/// Read-only: changing them is a plan the person applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalRulesOverview {
    pub shared: String,
    pub tools: Vec<PersonalRuleToolText>,
    #[serde(default)]
    pub read_when_needed: Vec<PersonalRuleReadWhenNeeded>,
}

/// One read-when-needed rule: `path` is where its full text is delivered.
/// `only` holds personal tool ids; empty means every tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalRuleReadWhenNeeded {
    pub name: String,
    pub when: String,
    #[serde(default)]
    pub only: Vec<String>,
    pub path: String,
    /// The full text, so the Rules page can show it read-only.
    #[serde(default)]
    pub body: String,
}

/// One tool's own lines. `tool` is the tool's agent id (for example
/// `claude-code`); tools with no lines of their own are left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalRuleToolText {
    pub tool: String,
    pub text: String,
}

/// Replacement text for one named layer. A proposal may contain several.
/// `remove` deletes a read-when-needed rule; its `text` must then be empty.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalRuleEdit {
    pub layer: PersonalRuleLayer,
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remove: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalRuleProposeRequest {
    pub edits: Vec<PersonalRuleEdit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalRulePlanChange {
    pub layer: PersonalRuleLayer,
    pub before: String,
    pub after: String,
    pub diff: String,
    pub affected_tools: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalRulePlan {
    pub id: String,
    /// Unix time in seconds; the daemon enforces expiry when loading a plan.
    pub expires_at: i64,
    pub proposer: Option<String>,
    pub changes: Vec<PersonalRulePlanChange>,
    pub blocked_tools: Vec<String>,
    /// Named or previously enrolled tools that will not receive this change.
    #[serde(default)]
    pub unmanaged_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_merge: Option<PageRuleMergePreview>,
    /// The plan only takes out the older "How I work" heading Wenlan wrote;
    /// every rule under it stays word for word (UX-SKILL-31).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removes_heading: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalRuleApplyRequest {
    pub plan_id: String,
    /// The plan exactly as the person saw it. When given, the apply is
    /// refused unless the waiting plan is still that one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_plan: Option<PersonalRulePlan>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalRuleVersionSummary {
    pub id: String,
    pub time: Option<i64>,
    pub cause: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub author: Option<String>,
    pub proposer: Option<String>,
    pub confirmer: Option<String>,
    pub layers: Vec<PersonalRuleLayer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalRuleVersion {
    pub summary: PersonalRuleVersionSummary,
    pub rules: Vec<PersonalRuleShow>,
}

/// Fixed reasons the daemon gives when a personal-rule change has to wait.
/// They hold only fixed words and a known tool name, so an AI tool may be told
/// them as they are. The daemon builds them here and the MCP server checks
/// them here, so the two cannot drift apart.
pub mod refusal {
    use crate::rulesync_skill::SavedSkillTool;

    const TOOLS: [SavedSkillTool; 8] = [
        SavedSkillTool::ClaudeCode,
        SavedSkillTool::Codex,
        SavedSkillTool::GeminiCli,
        SavedSkillTool::Antigravity,
        SavedSkillTool::CopilotCli,
        SavedSkillTool::Cursor,
        SavedSkillTool::OpenCode,
        SavedSkillTool::MuseCode,
    ];

    pub const SETUP_WRITE_PENDING: &str =
        "A setup write is pending. Finish or undo it before changing rules.";

    /// The change edits the line a tool edit waiting on its scope card edited.
    pub fn conflicts_with_open_card(tool: &str) -> String {
        format!(
            "{tool}: the rule change conflicts with its edit waiting for review. Answer that card first."
        )
    }

    /// The change edits a line the tool keeps its own version of, or adds a
    /// line right beside it.
    pub fn conflicts_with_kept_line(tool: &str) -> String {
        format!(
            "{tool}: this change touches a line {tool} keeps its own version of. Edit that line in {tool}'s rule file and choose Use in all tools, then propose the change again."
        )
    }

    /// A tool that keeps its own version of a shared line can't show its own
    /// layer apart from that version.
    pub fn tool_layer_unreadable(tool: &str) -> String {
        format!(
            "{tool} keeps its own version of a shared rule, so its own rules can't be shown apart yet. Edit that line in {tool}'s rule file and choose Use in all tools to share it."
        )
    }

    /// The change edits the own layer of a tool that keeps its own version.
    pub fn tool_layer_kept(tool: &str) -> String {
        format!(
            "{tool} keeps its own version of a shared rule, so its own rules can't be changed here yet. Change the shared rules instead, or edit {tool}'s rule file and choose Use in all tools."
        )
    }

    /// The tool keeps a version that only leaves shared rules out, so
    /// sharing it would remove them from every tool: ask to put them back.
    pub fn conflicts_with_left_out_line(tool: &str) -> String {
        format!(
            "{tool}: this change touches a shared rule {tool}'s rule file leaves out. Put the shared rules back in {tool}'s rule file and sync, then propose the change again."
        )
    }

    /// Like `tool_layer_unreadable`, for a version that only leaves rules out.
    pub fn tool_layer_left_out_unreadable(tool: &str) -> String {
        format!(
            "{tool}'s rule file leaves out some shared rules, so its own rules can't be shown apart yet. Put the shared rules back in {tool}'s rule file and sync."
        )
    }

    /// Like `tool_layer_kept`, for a version that only leaves rules out.
    pub fn tool_layer_left_out(tool: &str) -> String {
        format!(
            "{tool}'s rule file leaves out some shared rules, so its own rules can't be changed here yet. Change the shared rules instead, or put them back in {tool}'s rule file and sync."
        )
    }

    /// Sharing the tool's version would leave no shared rule in any tool.
    pub fn all_tools_would_empty(tool: &str) -> String {
        format!(
            "{tool}'s rule file holds no shared rules, so using it in all tools would remove every shared rule from all your tools. Choose Keep in {tool} only, or put the rules back in its file."
        )
    }

    /// Whether `reason` is exactly one of the fixed reasons above.
    pub fn is_fixed(reason: &str) -> bool {
        reason == SETUP_WRITE_PENDING
            || TOOLS.iter().map(|tool| tool.display_name()).any(|tool| {
                reason == conflicts_with_open_card(tool)
                    || reason == conflicts_with_kept_line(tool)
                    || reason == tool_layer_kept(tool)
                    || reason == tool_layer_unreadable(tool)
                    || reason == conflicts_with_left_out_line(tool)
                    || reason == tool_layer_left_out_unreadable(tool)
                    || reason == tool_layer_left_out(tool)
                    || reason == all_tools_would_empty(tool)
            })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A new tool fails to compile here until it is added to `TOOLS`.
        fn position(tool: SavedSkillTool) -> usize {
            match tool {
                SavedSkillTool::ClaudeCode => 0,
                SavedSkillTool::Codex => 1,
                SavedSkillTool::GeminiCli => 2,
                SavedSkillTool::Antigravity => 3,
                SavedSkillTool::CopilotCli => 4,
                SavedSkillTool::Cursor => 5,
                SavedSkillTool::OpenCode => 6,
                SavedSkillTool::MuseCode => 7,
            }
        }

        #[test]
        fn every_tool_has_its_fixed_reasons() {
            for (index, tool) in TOOLS.iter().enumerate() {
                assert_eq!(position(*tool), index);
                let name = tool.display_name();
                assert!(is_fixed(&conflicts_with_open_card(name)));
                assert!(is_fixed(&conflicts_with_kept_line(name)));
                assert!(is_fixed(&tool_layer_kept(name)));
                assert!(is_fixed(&tool_layer_unreadable(name)));
                assert!(is_fixed(&conflicts_with_left_out_line(name)));
                assert!(is_fixed(&tool_layer_left_out_unreadable(name)));
                assert!(is_fixed(&tool_layer_left_out(name)));
                assert!(is_fixed(&all_tools_would_empty(name)));
            }
            assert!(is_fixed(SETUP_WRITE_PENDING));
            assert!(!is_fixed(&conflicts_with_kept_line("/Users/someone")));
            assert!(!is_fixed(&format!("{SETUP_WRITE_PENDING} extra")));
        }
    }
}
