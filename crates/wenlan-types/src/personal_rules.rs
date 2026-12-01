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
    /// Named or previously enrolled tools that will not receive this change.
    #[serde(default)]
    pub unmanaged_tools: Vec<String>,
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
    /// What the person is asked: Wenlan's own offer to keep their rules in
    /// sync, or one change an AI tool proposed.
    #[serde(default)]
    pub kind: AiToolPlanKind,
    /// For a proposed change, each change exactly as it would apply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<PersonalRulePlanChange>,
}

impl PersonalRulePlanChange {
    /// Every line this change takes out or puts in, in its place, with the
    /// heading each one sits under, as the person is shown it. Lines are
    /// compared whole, indentation included, so a line moved to another
    /// heading shows as taken out there and put in here. Only blank lines are
    /// left out. `None` when the texts are too long to compare line by line.
    pub fn shown_lines(&self) -> Option<Vec<ShownRuleLine<'_>>> {
        let before: Vec<&str> = self.before.lines().collect();
        let after: Vec<&str> = self.after.lines().collect();
        let (rows, cols) = (before.len() + 1, after.len() + 1);
        if rows.checked_mul(cols)? > MOST_COMPARED_CELLS {
            return None;
        }
        // Longest common run of whole lines, filled from the end.
        let mut common = vec![0u32; rows * cols];
        for i in (0..before.len()).rev() {
            for j in (0..after.len()).rev() {
                common[i * cols + j] = if before[i] == after[j] {
                    common[(i + 1) * cols + j + 1] + 1
                } else {
                    common[(i + 1) * cols + j].max(common[i * cols + j + 1])
                };
            }
        }
        let is_heading = |line: &str| line.trim_start().starts_with('#');
        let mut shown = Vec::new();
        // The heading in force on each side, and the last one shown.
        let (mut heading_before, mut heading_after) = (None, None);
        let mut heading_shown: Option<&str> = None;
        let (mut i, mut j) = (0, 0);
        while i < before.len() || j < after.len() {
            let (line, change) = if i < before.len() && j < after.len() && before[i] == after[j] {
                i += 1;
                j += 1;
                (after[j - 1], None)
            } else if j < after.len()
                && (i == before.len() || common[i * cols + j + 1] > common[(i + 1) * cols + j])
            {
                j += 1;
                (after[j - 1], Some(true))
            } else {
                i += 1;
                (before[i - 1], Some(false))
            };
            let heading = is_heading(line).then(|| line.trim());
            if change != Some(true) && heading.is_some() {
                heading_before = heading;
            }
            if change != Some(false) && heading.is_some() {
                heading_after = heading;
            }
            let Some(added) = change else { continue };
            if line.trim().is_empty() {
                continue;
            }
            let under = if added { heading_after } else { heading_before };
            if heading.is_some() {
                heading_shown = heading;
            } else if under.is_some() && under != heading_shown {
                shown.push(ShownRuleLine::Under(under.unwrap_or_default()));
                heading_shown = under;
            }
            shown.push(if added {
                ShownRuleLine::Added(line.trim_end())
            } else {
                ShownRuleLine::Removed(line.trim_end())
            });
        }
        Some(shown)
    }
}

/// The most cells [`PersonalRulePlanChange::shown_lines`] compares: two
/// texts of about 2,000 lines each.
const MOST_COMPARED_CELLS: usize = 4_000_000;

/// One line of a rule change as the person is shown it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShownRuleLine<'a> {
    /// The heading the lines that follow sit under.
    Under(&'a str),
    Removed(&'a str),
    Added(&'a str),
}

impl ShownRuleLine<'_> {
    pub fn text(&self) -> &str {
        match self {
            Self::Under(line) | Self::Removed(line) | Self::Added(line) => line,
        }
    }

    /// A heading taken out or put in: every rule below it may now mean
    /// something else without any of its own lines changing.
    pub fn changes_a_heading(&self) -> bool {
        matches!(self, Self::Removed(line) | Self::Added(line) if line.trim_start().starts_with('#'))
    }
}

/// Which waiting rule change an AI tool may put in front of the person.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiToolPlanKind {
    /// Wenlan's offer to send the rules from the person's pages to their
    /// tools and keep them in sync.
    #[default]
    SyncOffer,
    /// A change to the person's rules an AI tool proposed. It is asked only
    /// in the host's own question box on this computer, never from the web.
    Change,
}

/// The person's yes from their AI tool, bound to the plan they were shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiToolAnswerRequest {
    pub plan_id: String,
    pub fingerprint: String,
    /// Where the yes was given. Left out, it counts as the card's button,
    /// which answers only Wenlan's sync offer.
    #[serde(default)]
    pub source: AiToolAnswerSource,
}

/// Where the person said yes inside their AI tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiToolAnswerSource {
    /// The AI tool's own question box on this computer.
    HostPrompt,
    /// The Wenlan card's button, from the web.
    #[default]
    CardButton,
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

    /// Whether `reason` is exactly one of the fixed reasons above.
    pub fn is_fixed(reason: &str) -> bool {
        reason == SETUP_WRITE_PENDING
            || TOOLS.iter().map(|tool| tool.display_name()).any(|tool| {
                reason == conflicts_with_open_card(tool)
                    || reason == conflicts_with_kept_line(tool)
                    || reason == tool_layer_kept(tool)
                    || reason == tool_layer_unreadable(tool)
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
            }
            assert!(is_fixed(SETUP_WRITE_PENDING));
            assert!(!is_fixed(&conflicts_with_kept_line("/Users/someone")));
            assert!(!is_fixed(&format!("{SETUP_WRITE_PENDING} extra")));
        }
    }
}

#[cfg(test)]
mod shown_lines_tests {
    use super::*;

    fn shown(before: &str, after: &str) -> Vec<String> {
        PersonalRulePlanChange {
            layer: PersonalRuleLayer::Shared,
            before: before.into(),
            after: after.into(),
            diff: String::new(),
            affected_tools: Vec::new(),
        }
        .shown_lines()
        .unwrap()
        .iter()
        .map(|line| match line {
            ShownRuleLine::Under(text) => format!("under {text}"),
            ShownRuleLine::Removed(text) => format!("remove {text}"),
            ShownRuleLine::Added(text) => format!("add {text}"),
        })
        .collect()
    }

    /// UX-CHAT-19: a line that moves to another heading is shown taken out
    /// there and put in here, each under its heading.
    #[test]
    fn ux_chat_19_a_line_moved_between_headings_is_shown_in_both_places() {
        assert_eq!(
            shown("## A\n- x\n- y\n## B\n- z\n", "## A\n- x\n## B\n- z\n- y\n"),
            ["under ## A", "remove - y", "under ## B", "add - y"]
        );
    }

    /// UX-CHAT-19: when the swap is cheapest shown as a heading taken out and
    /// put back, the heading lines are shown changed, which the AI tool may
    /// not ask about: rules under a moved heading change meaning unseen.
    #[test]
    fn ux_chat_19_a_rule_turned_around_shows_a_heading_change() {
        let change = PersonalRulePlanChange {
            layer: PersonalRuleLayer::Shared,
            before: "## Always\n- ask before pushing\n## Never\n- force push\n".into(),
            after: "## Always\n- force push\n## Never\n- ask before pushing\n- be concise\n".into(),
            diff: String::new(),
            affected_tools: Vec::new(),
        };
        let lines = change.shown_lines().unwrap();
        assert!(
            lines.iter().any(ShownRuleLine::changes_a_heading),
            "{lines:?}"
        );
    }

    /// UX-CHAT-19: indentation and a dropped copy of a line are shown; only
    /// blank lines are left out.
    #[test]
    fn ux_chat_19_indentation_and_duplicates_are_shown_and_blank_lines_are_not() {
        assert_eq!(
            shown("- a\n  - b\n", "- a\n- b\n"),
            ["remove   - b", "add - b"]
        );
        assert_eq!(shown("- a\n- a\n", "- a\n"), ["remove - a"]);
        assert!(shown("- a\n\n- b\n", "- a\n- b\n\n").is_empty());
        assert_eq!(shown("## Old\n- a\n", "- a\n"), ["remove ## Old"]);
    }
}
