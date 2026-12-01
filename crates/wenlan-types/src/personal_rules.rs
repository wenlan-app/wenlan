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
    #[serde(default)]
    pub version: String,
    /// The last web-app suggestion for this layer and what became of it.
    /// Only the shared layer carries one; its text is never returned.
    #[serde(default)]
    pub last_suggestion: Option<WebSuggestionState>,
}

/// What became of the last suggestion a web-connected AI app made for one
/// thing. `content_hash` is the daemon's hash of the suggested content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSuggestionState {
    pub content_hash: String,
    pub status: WebSuggestionStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebSuggestionStatus {
    Pending,
    Accepted,
    Declined,
}

/// `POST /api/rules/web/suggest`: one web-connected AI app's suggested
/// change, staged as a card the person reviews. `base_version` is the
/// `version` the app last read; it is empty only for a brand-new skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WebSuggestRequest {
    Rules {
        block: String,
        base_version: String,
    },
    Skill {
        name: String,
        skill_md: String,
        base_version: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSuggestResponse {
    pub content_hash: String,
    pub status: WebSuggestionStatus,
    pub card_id: String,
    /// The thing changed after `base_version` was read.
    pub base_changed: bool,
    /// Wenlan's newer lines and the app's edit touch the same lines, so the
    /// card proposes the app's text as sent and says it replaces Wenlan's
    /// newer lines. When false and `base_changed`, the card keeps Wenlan's
    /// newer lines and adds only the app's edit, if Wenlan still had the
    /// text the app read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub base_conflict: bool,
    /// The same suggestion was already waiting; nothing new was created.
    pub duplicate: bool,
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

/// `expires_at` of a plan that waits for the person (a web app's suggestion).
/// It is the largest integer JavaScript keeps exact, so the plan survives the
/// round trip through the app unchanged; `i64::MAX` would come back rounded.
pub const PLAN_NEVER_EXPIRES: i64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalRulePlan {
    pub id: String,
    /// Unix time in seconds; the daemon enforces expiry when loading a plan.
    pub expires_at: i64,
    pub proposer: Option<String>,
    pub changes: Vec<PersonalRulePlanChange>,
    pub blocked_tools: Vec<String>,
    /// Tools that need review first: this plan leaves their rule file as it
    /// is and still reaches every other tool. Each says why and the one step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_tools: Vec<SkippedTool>,
    /// Named or previously enrolled tools that will not receive this change.
    #[serde(default)]
    pub unmanaged_tools: Vec<String>,
    /// Tools that keep their own version of their rule file: this plan
    /// changes rules they would otherwise get, and leaves them as they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_merge: Option<PageRuleMergePreview>,
    /// The plan only takes out the older "How I work" heading Wenlan wrote;
    /// every rule under it stays word for word (UX-SKILL-31).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removes_heading: bool,
    /// The rules changed after the version the proposer read.
    #[serde(default)]
    pub base_changed: bool,
    /// The proposer's edit and the newer rules touch the same lines, so
    /// applying replaces the newer lines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub base_conflict: bool,
}

/// A tool a rule change leaves unchanged until the person reviews it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedTool {
    /// The tool's rules id, as in `affected_tools`.
    pub tool: String,
    /// Why it was left out and the one step, as the Rules page says it.
    pub reason: String,
    /// The same reason as the app localizes it, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<crate::rulesync::RulesSetupCode>,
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
    /// Where the person gave their yes, when not in Wenlan itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_via: Option<AnsweredVia>,
    pub layers: Vec<PersonalRuleLayer>,
}

/// Where a person answered a waiting rule change outside Wenlan's own app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnsweredVia {
    /// The person said yes in their AI tool: the host's own prompt or the
    /// card's button, never the model's own call.
    AiTool,
}

impl AnsweredVia {
    /// The words a person reads in history.
    pub fn label(self) -> &'static str {
        match self {
            Self::AiTool => "answered in the AI tool",
        }
    }
}

/// A waiting rule change the person can answer in their AI tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiToolWaitingPlan {
    pub id: String,
    /// Unix time in seconds.
    pub expires_at: i64,
    /// How many of the person's rules the change sends.
    pub rule_count: usize,
    /// The tools that receive the rules, by display name.
    pub tools: Vec<String>,
    /// sha256 hex of the plan as the daemon holds it; the answer must name it.
    pub fingerprint: String,
    /// Tools the change leaves alone because they have something to review,
    /// by display name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_tools: Vec<String>,
}

/// The person's yes from their AI tool, bound to the plan they were shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiToolAnswerRequest {
    pub plan_id: String,
    pub fingerprint: String,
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

    /// The tool keeps its own version of its rule file, so Wenlan neither
    /// shows nor changes that tool's own rules. This reaches AI tools as
    /// written, so it names the person as the only one who can undo it, and
    /// the exact command with the tool's agent id (`<tool>` when unknown).
    pub fn tool_keeps_own_version(tool: &str, agent: Option<&str>) -> String {
        let agent = agent.unwrap_or("<tool>");
        format!(
            "{tool} keeps its own version of its rule file, so Wenlan doesn't change it. Only the person, not an AI tool, can use the shared rules again in {tool}: in the Wenlan app, or with `wenlan rules use-shared-again {agent}` in their own terminal."
        )
    }

    /// The change edits shared lines that a tool's own edit, kept in its
    /// rule file, also changed, so Wenlan can't place the change there. It
    /// names every such tool, in a fixed order, and the step that clears it.
    /// This reaches AI tools as written, so it names the person as the only
    /// one who can take that step.
    pub fn same_lines_as_tool_edit(tools: &[&str]) -> String {
        let mut tools = tools.to_vec();
        tools.sort_by_key(|name| {
            TOOLS
                .iter()
                .position(|tool| tool.display_name() == *name)
                .unwrap_or(TOOLS.len())
        });
        tools.dedup();
        let names = match tools.as_slice() {
            [] => String::new(),
            [one] => (*one).to_owned(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        };
        let (file, them) = if tools.len() == 1 {
            ("that tool's rule file", "it")
        } else {
            ("each of those rule files", "each")
        };
        format!(
            "{names}: the person's own edit in {file} changed the same lines this change edits, so the change was not made. Only the person, not an AI tool, can clear this: in {file}, put those lines back as the shared rules have them and answer the card Wenlan shows for {them}. Then the change can be proposed again."
        )
    }

    /// Using a tool's rule file in all tools would empty the shared rules.
    pub fn all_tools_would_empty(tool: &str) -> String {
        format!(
            "{tool}'s rule file holds no shared rules, so using it in all tools would remove every shared rule from all your tools. Choose Keep {tool}'s own version, or put the shared rules back."
        )
    }

    /// The opening of a "needs review first" refusal (UX-SKILL-39), when
    /// `reason` opens with one: only tool names and fixed words, never the
    /// file path or reason that follows it. An AI tool is given this much.
    pub fn needs_review_first(reason: &str) -> Option<&str> {
        const ENDS: [&str; 3] = [
            " needs review first, so this change can't reach it.",
            " needs review first, so this change can't reach any tool.",
            " need review first, so this change can't reach any tool.",
        ];
        ENDS.iter().find_map(|end| {
            let at = reason.find(end)?;
            let named = reason[..at]
                .split(", ")
                .flat_map(|part| part.split(" and "))
                .all(|name| TOOLS.iter().any(|tool| tool.display_name() == name));
            named.then(|| &reason[..at + end.len()])
        })
    }

    /// Whether `reason` is exactly one of the fixed reasons above.
    pub fn is_fixed(reason: &str) -> bool {
        // Every set of tools, named in their fixed order.
        let tool_sets = (1..1usize << TOOLS.len()).map(|set| {
            TOOLS
                .iter()
                .enumerate()
                .filter(|(at, _)| set & (1 << at) != 0)
                .map(|(_, tool)| tool.display_name())
                .collect::<Vec<_>>()
        });
        reason == SETUP_WRITE_PENDING
            || tool_sets
                .into_iter()
                .any(|names| reason == same_lines_as_tool_edit(&names))
            || TOOLS.iter().any(|tool| {
                let name = tool.display_name();
                reason == conflicts_with_open_card(name)
                    || reason == tool_keeps_own_version(name, Some(tool.agent_id()))
                    || reason == all_tools_would_empty(name)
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
                let same_lines = same_lines_as_tool_edit(&[name]);
                assert!(is_fixed(&same_lines));
                // It reaches AI tools too: only the person takes its step.
                assert!(same_lines.contains("Only the person, not an AI tool"));
                assert!(same_lines.starts_with(&format!("{name}: ")));
                let kept = tool_keeps_own_version(name, Some(tool.agent_id()));
                assert!(is_fixed(&kept));
                // It reaches AI tools: it must not tell them to do what only
                // the person can, and it gives the whole command.
                assert!(kept.contains("Only the person, not an AI tool"));
                assert!(kept.contains(&format!(
                    "`wenlan rules use-shared-again {}`",
                    tool.agent_id()
                )));
                assert!(is_fixed(&all_tools_would_empty(name)));
            }
            assert!(is_fixed(SETUP_WRITE_PENDING));
            // Several tools are all named, in the fixed order.
            let several = same_lines_as_tool_edit(&["Cursor", "Claude Code", "Codex"]);
            assert!(
                several.starts_with("Claude Code, Codex and Cursor: "),
                "{several}"
            );
            assert!(is_fixed(&several));
            assert!(!is_fixed(&same_lines_as_tool_edit(&["/Users/someone"])));
            assert!(!is_fixed(&tool_keeps_own_version("/Users/someone", None)));
            assert!(tool_keeps_own_version("Codex", None)
                .contains("`wenlan rules use-shared-again <tool>`"));
            assert!(!is_fixed(&format!("{SETUP_WRITE_PENDING} extra")));
        }
    }
}
