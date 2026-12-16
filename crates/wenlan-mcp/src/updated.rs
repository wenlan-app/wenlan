// SPDX-License-Identifier: Apache-2.0
//! Structured and plain-text summary for the "Wenlan · N things updated" MCP Apps card.

use std::cell::RefCell;
use std::future::Future;

use rmcp::model::{CallToolResult, ContentBlock, InitializeRequestParams, Meta, Resource, Tool};
use rmcp::ErrorData as McpError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use wenlan_types::personal_rules::PersonalRuleLayer;

pub const MCP_APP_EXTENSION_KEY: &str = "io.modelcontextprotocol/ui";
pub const MCP_APP_MIME_TYPE: &str = "text/html;profile=mcp-app";
/// Where every result carries the card, for hosts and the card to read.
pub const UPDATED_RESULT_META_KEY: &str = "wenlan/updated";
pub const UPDATED_CARD_URI: &str = "ui://wenlan/updated.html";
pub const UPDATED_CARD_NAME: &str = "Wenlan updated";
pub const UPDATED_CARD_HTML: &str = include_str!("updated_card.html");

pub const UPDATED_CARD_TOOL_NAMES: &[&str] = &[
    "write_page",
    "add_rule",
    "remove_rule",
    "save_skill",
    "propose_personal_rules",
    "capture",
    crate::plan_answer::ASK_TOOL_NAME,
];

/// Tools only the card calls, never the model: the card's own button.
/// Listed with `ui.visibility: ["app"]` and no card of their own.
pub const APP_ONLY_TOOL_NAMES: &[&str] = &[crate::plan_answer::CARD_ANSWER_TOOL_NAME];

const MEMORY_TITLE_MAX_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatedKind {
    Rule,
    Skill,
    Page,
    Memory,
}

impl UpdatedKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rule => "Rule",
            Self::Skill => "Skill",
            Self::Page => "Page",
            Self::Memory => "Memory",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatedToolState {
    UpToDate,
    NeedsReview,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatedToolTarget {
    pub tool: String,
    pub state: UpdatedToolState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatedItem {
    pub kind: UpdatedKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<String>>,
    /// What happened: "created", "updated" or "removed", where the save says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// Where it applies, as shown: "Space: Clinic" or "every Space".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_line: Option<String>,
    pub from: String,
    pub sent_to: Vec<UpdatedToolTarget>,
    /// Nothing changed yet: the change waits for the person's OK in Wenlan
    /// (a locked page, a skill or rules proposal, a gated memory or page edit).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting: bool,
    /// Saved, but on a page marked not for AI tools: no tool is told it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_for_ai_tools: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatedCard {
    pub count: usize,
    pub items: Vec<UpdatedItem>,
    /// A rule change waiting for the person's answer, which the card asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_plan: Option<WaitingPlanQuestion>,
}

/// What the card needs to ask about a waiting rule change. Only `question`
/// is shown; the id and fingerprint go back unchanged with the button's call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingPlanQuestion {
    pub question: String,
    pub plan_id: String,
    pub fingerprint: String,
    /// The card-only tool the "Turn on" button calls.
    pub answer_tool: String,
}

impl UpdatedItem {
    pub fn new(kind: UpdatedKind, title: impl Into<String>, from: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            before: None,
            after: None,
            changes: None,
            action: None,
            scope: None,
            open_url: None,
            open_line: None,
            from: from.into(),
            sent_to: Vec::new(),
            waiting: false,
            not_for_ai_tools: false,
        }
    }

    /// Keep the original text for details and summarize the already-sanitized preview.
    pub fn set_rule_change(&mut self, before: String, after: String, diff: &str) {
        // One-line proposals can contain hidden characters too. Only the
        // daemon's preview makes these visible to the person deciding.
        let ending_changed = !before.is_empty()
            && !after.is_empty()
            && before.ends_with('\n') != after.ends_with('\n');
        self.changes = Some(rule_changes(diff, ending_changed));
        self.before = (!before.is_empty()).then_some(before);
        self.after = (!after.is_empty()).then_some(after);
    }
}

impl UpdatedCard {
    pub fn new(items: Vec<UpdatedItem>) -> Self {
        Self {
            count: items.len(),
            items,
            waiting_plan: None,
        }
    }

    /// One rule plan: every change in it is answered with one yes, so the
    /// card counts it as one thing, however many lines it changes.
    pub fn one_plan(items: Vec<UpdatedItem>) -> Self {
        Self {
            count: usize::from(!items.is_empty()),
            items,
            waiting_plan: None,
        }
    }
}

/// What a write tool learned about its own change, noted from inside its
/// impl where the typed daemon response is at hand, so the card never
/// re-reads the tool's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardNote {
    Page {
        page_id: String,
        title: Option<String>,
        change: wenlan_types::SavedPageChange,
        space: Option<String>,
    },
    Memory {
        gated: bool,
        source_id: String,
        space: Option<String>,
        updated: bool,
    },
}

tokio::task_local! {
    static CARD_NOTE: RefCell<Option<CardNote>>;
}

/// Record the change for the card; a no-op outside [`with_card_note`].
pub fn note_change(note: CardNote) {
    let _ = CARD_NOTE.try_with(|cell| *cell.borrow_mut() = Some(note));
}

/// Run a tool impl and return what it noted about its change, if anything.
pub async fn with_card_note<F: Future>(future: F) -> (F::Output, Option<CardNote>) {
    CARD_NOTE
        .scope(RefCell::new(None), async {
            let output = future.await;
            let note = CARD_NOTE.with(|cell| cell.borrow_mut().take());
            (output, note)
        })
        .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UiToolMeta<'a> {
    resource_uri: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct McpUiCapabilities<'a> {
    mime_types: &'a [&'a str],
}

pub fn ui_extension_capabilities() -> rmcp::model::ExtensionCapabilities {
    let mut extensions = rmcp::model::ExtensionCapabilities::new();
    let mime_types = [MCP_APP_MIME_TYPE];
    let caps = McpUiCapabilities {
        mime_types: &mime_types,
    };
    let Value::Object(obj) = serde_json::to_value(caps).expect("UI capabilities serialize") else {
        unreachable!("McpUiCapabilities serializes to a JSON object");
    };
    extensions.insert(MCP_APP_EXTENSION_KEY.to_string(), obj);
    extensions
}

pub fn updated_card_resource() -> Resource {
    Resource::new(UPDATED_CARD_URI, UPDATED_CARD_NAME).with_mime_type(MCP_APP_MIME_TYPE)
}

pub fn attach_card_meta(mut tool: Tool) -> Tool {
    if APP_ONLY_TOOL_NAMES.contains(&tool.name.as_ref()) {
        let meta = tool.meta.get_or_insert_with(Meta::new);
        meta.0.insert(
            "ui".to_string(),
            serde_json::json!({ "visibility": ["app"] }),
        );
        meta.0
            .insert("openai/widgetAccessible".to_string(), Value::Bool(true));
        return tool;
    }
    if !UPDATED_CARD_TOOL_NAMES.contains(&tool.name.as_ref()) {
        return tool;
    }
    let meta = tool.meta.get_or_insert_with(Meta::new);
    if let Ok(ui_meta) = serde_json::to_value(UiToolMeta {
        resource_uri: UPDATED_CARD_URI,
    }) {
        meta.0.insert("ui".to_string(), ui_meta);
    }
    meta.0.insert(
        "openai/outputTemplate".to_string(),
        Value::String(UPDATED_CARD_URI.to_string()),
    );
    tool
}

pub fn display_client_name(name: &str, title: Option<&str>) -> String {
    let trimmed = name.trim();
    match trimmed {
        "claude-code" => return "Claude Code".to_string(),
        "codex" | "codexcli" | "codex-mcp-client" => return "Codex".to_string(),
        "openai-mcp" => return "ChatGPT".to_string(),
        "Anthropic/ClaudeAI" => return "Claude".to_string(),
        _ => {}
    }
    if let Some(title) = title.map(str::trim).filter(|value| !value.is_empty()) {
        return title.to_string();
    }
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    "Wenlan".to_string()
}

pub fn client_from_label(
    peer_info: Option<&InitializeRequestParams>,
    fallback_agent: &str,
) -> String {
    let display = match peer_info {
        Some(info) => {
            display_client_name(&info.client_info.name, info.client_info.title.as_deref())
        }
        None => display_client_name(fallback_agent, None),
    };
    format!("{display} chat")
}

pub fn personal_rule_layer_title(layer: &PersonalRuleLayer) -> String {
    match layer {
        PersonalRuleLayer::Shared => "Shared rules".to_string(),
        PersonalRuleLayer::Tool { tool } => format!("{} rules", display_client_name(tool, None)),
        PersonalRuleLayer::ReadWhenNeeded { name } => name.clone(),
    }
}

pub fn short_first_line(content: &str, max_chars: usize) -> String {
    let first = content
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return "Memory".to_string();
    }
    let count = first.chars().count();
    if count <= max_chars {
        return first.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut clipped: String = first.chars().take(keep).collect();
    clipped.push('…');
    clipped
}

pub fn memory_title(content: &str) -> String {
    short_first_line(content, MEMORY_TITLE_MAX_CHARS)
}

/// "Wenlan · 1 thing updated", or "… waits for your OK" when nothing in the
/// card has changed yet. One tool call never mixes the two.
pub fn card_header(card: &UpdatedCard) -> String {
    let waiting = !card.items.is_empty() && card.items.iter().all(|item| item.waiting);
    let noun = if card.count == 1 { "thing" } else { "things" };
    let verb = match (waiting, card.count == 1) {
        (false, _) => "updated",
        (true, true) => "waits for your OK",
        (true, false) => "wait for your OK",
    };
    format!("Wenlan · {} {noun} {verb}", card.count)
}

/// "Claude Code and Codex keep their own version and were not changed." for a
/// rule plan's `kept_tools`, by the names the person sees.
pub fn kept_tools_sentence(tools: &[String]) -> Option<String> {
    use wenlan_types::rulesync_skill::SavedSkillTool as Tool;
    const TOOLS: [Tool; 8] = [
        Tool::ClaudeCode,
        Tool::Codex,
        Tool::GeminiCli,
        Tool::Antigravity,
        Tool::CopilotCli,
        Tool::Cursor,
        Tool::OpenCode,
        Tool::MuseCode,
    ];
    let letters = |text: &str| -> String {
        text.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    };
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| {
            TOOLS
                .iter()
                .find(|known| letters(tool).starts_with(&letters(known.agent_id())))
                .map_or(tool.as_str(), |known| known.display_name())
        })
        .collect();
    let (last, rest) = names.split_last()?;
    Some(if rest.is_empty() {
        format!("{last} keeps its own version and was not changed.")
    } else {
        format!(
            "{} and {last} keep their own version and were not changed.",
            rest.join(", ")
        )
    })
}

// The daemon already redacts secrets and marks invisible characters in the
// plan diff. Keep its signed lines in order, including moves and repeated rules.
// Empty means the host must offer the full text instead of guessing a change.
fn rule_changes(diff: &str, ending_changed: bool) -> Vec<String> {
    let mut changes: Vec<String> = Vec::new();
    for line in diff.lines().skip_while(|line| !line.starts_with("@@ ")) {
        if line.starts_with("@@ ") {
            continue;
        }
        if line == "\\ No newline at end of file" {
            if let Some(last) = changes.last_mut().filter(|_| ending_changed) {
                last.push_str(" [no final newline]");
            }
            continue;
        }
        if !line.starts_with(['-', '+']) {
            return Vec::new();
        }
        let (sign, text) = line.split_at(1);
        changes.push(if text.trim().is_empty() {
            format!("{sign}[whitespace: {text:?}]")
        } else {
            line.to_owned()
        });
    }
    changes
}

/// Return a shared heading only when its changed group definitely has a tile.
pub fn shared_changed_heading(before: &str, after: &str) -> Option<String> {
    fn groups(text: &str) -> Option<Vec<(String, String)>> {
        if text.contains("<!--") {
            return None;
        }
        let mut groups: Vec<(String, String)> = Vec::new();
        let mut fence: Option<(char, usize)> = None;
        for line in text.lines() {
            let trimmed = line.trim_start();
            let marker = trimmed.chars().next().filter(|c| *c == '`' || *c == '~');
            let count = marker
                .map(|c| trimmed.chars().take_while(|v| *v == c).count())
                .unwrap_or(0);
            if count >= 3 {
                if fence.is_some_and(|(c, n)| marker == Some(c) && count >= n) {
                    fence = None;
                } else if fence.is_none() {
                    fence = Some((marker?, count));
                }
                if let Some((_, body)) = groups.last_mut() {
                    body.push_str(line);
                    body.push('\n');
                }
                continue;
            }
            if fence.is_none() && line.starts_with("## ") {
                let heading = line[3..].trim();
                if heading.is_empty()
                    || heading.contains("<!--")
                    || groups.iter().any(|(h, _)| h == heading)
                {
                    return None;
                }
                groups.push((heading.into(), String::new()));
            } else if let Some((_, body)) = groups.last_mut() {
                body.push_str(line);
                body.push('\n');
            }
        }
        Some(groups)
    }
    let old = groups(before)?;
    let new = groups(after)?;
    for (heading, body) in new {
        let previous = old
            .iter()
            .find(|(h, _)| h == &heading)
            .map(|(_, b)| b.trim())
            .unwrap_or("");
        if previous == body.trim() {
            continue;
        }
        let body = body.trim();
        let list = body.lines().any(|line| {
            let line = line.trim_start();
            line.strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))
                .or_else(|| line.strip_prefix("+ "))
                .is_some_and(|v| !v.trim().is_empty())
        });
        if body.is_empty() || (!body.contains('\n') && !list && body.chars().count() <= 32) {
            return None;
        }
        return Some(heading);
    }
    None
}

pub fn format_updated_text(card: &UpdatedCard) -> String {
    let single = card.items.len() == 1;
    let mut lines = Vec::new();
    if !single {
        lines.push(card_header(card));
    }
    for item in &card.items {
        let removed = item.action.as_deref() == Some("removed");
        let action = match (item.waiting, removed) {
            (true, true) => "removal waits for your OK",
            (true, false) => "waits for your OK",
            (false, _) => item.action.as_deref().unwrap_or("saved"),
        };
        if single {
            lines.push(format!(
                "Wenlan · {} {action}",
                item.kind.label().to_lowercase()
            ));
            let scope = item
                .scope
                .as_ref()
                .map(|s| format!(" · {s}"))
                .unwrap_or_default();
            // Older servers identify a removed rule only by its page.
            let quote = if removed && item.scope.is_none() {
                ""
            } else {
                "\""
            };
            lines.push(format!("{quote}{}{quote}{scope}", item.title));
        } else {
            lines.push(format!(
                "{} {action}: \"{}\"",
                item.kind.label(),
                item.title
            ));
            if let Some(scope) = &item.scope {
                lines.push(format!("  {scope}"));
            }
        }
        if let Some(changes) = &item.changes {
            if changes.is_empty() {
                lines.push("  See the full change in Wenlan.".into());
            } else {
                lines.extend(changes.iter().map(|line| format!("  {line}")));
            }
        } else {
            if let Some(before) = &item.before {
                lines.push(format!("  before: {before}"));
            }
            if let Some(after) = &item.after {
                if after != &item.title {
                    lines.push(format!(
                        "  {}: {after}",
                        if item.waiting { "proposed" } else { "now" }
                    ));
                }
            }
        }
        if !item.waiting && item.not_for_ai_tools {
            lines.push("  not sent to AI tools: its page is marked not for AI tools".into());
        } else if !item.waiting && !item.sent_to.is_empty() {
            let chips: Vec<_> = item
                .sent_to
                .iter()
                .map(|target| match target.state {
                    UpdatedToolState::UpToDate => format!("✓ {}", target.tool),
                    UpdatedToolState::NeedsReview => format!("! {} needs review", target.tool),
                })
                .collect();
            lines.push(format!("  sent to: {}", chips.join(", ")));
        }
        if !removed || item.waiting {
            lines.extend(item.open_line.iter().map(|line| format!("  {line}")));
        }
    }
    lines.join("\n")
}

/// Put a waiting rule change on the card, for the card to ask about. The
/// caller writes the result's text.
pub fn attach_waiting_plan(
    result: &mut CallToolResult,
    question: WaitingPlanQuestion,
) -> Result<(), McpError> {
    let card = UpdatedCard {
        count: 0,
        items: Vec::new(),
        waiting_plan: Some(question),
    };
    let value = serde_json::to_value(&card)
        .map_err(|err| McpError::internal_error(err.to_string(), None))?;
    if let Some(Value::Object(map)) = &mut result.structured_content {
        map.insert("updated".to_string(), value.clone());
    }
    result
        .meta
        .get_or_insert_with(Default::default)
        .insert(UPDATED_RESULT_META_KEY.to_string(), value);
    Ok(())
}

pub fn attach_updated(result: &mut CallToolResult, card: &UpdatedCard) -> Result<(), McpError> {
    let updated_value = serde_json::to_value(card)
        .map_err(|err| McpError::internal_error(err.to_string(), None))?;
    // A tool that already returns structured output carries the card in it.
    if let Some(Value::Object(map)) = &mut result.structured_content {
        map.insert("updated".to_string(), updated_value.clone());
    }
    // Always in the result's metadata too. A text-only tool gets no structured
    // output of its own: hosts such as Claude Code then show the model only
    // that JSON and drop the tool's text (the page id, the next step).
    result
        .meta
        .get_or_insert_with(Default::default)
        .insert(UPDATED_RESULT_META_KEY.to_string(), updated_value);
    result
        .content
        .push(ContentBlock::text(format_updated_text(card)));
    Ok(())
}

#[cfg(test)]
mod kept_tools_tests {
    use super::kept_tools_sentence;

    #[test]
    fn ux_skill_37_a_rule_plan_names_the_tools_it_leaves_alone() {
        assert_eq!(kept_tools_sentence(&[]), None);
        assert_eq!(
            kept_tools_sentence(&["claudecode".into()]).as_deref(),
            Some("Claude Code keeps its own version and was not changed.")
        );
        assert_eq!(
            kept_tools_sentence(&["claudecode".into(), "codexcli".into(), "musecode".into()])
                .as_deref(),
            Some("Claude Code, Codex and Muse Code keep their own version and were not changed.")
        );
    }
}

#[cfg(test)]
mod compact_rule_change_tests {
    use super::*;

    #[test]
    fn one_new_rule_preserves_the_originals_and_only_previews_the_addition() {
        let before = "Keep this.\n".repeat(100);
        let rule = format!("- {}", "新規則".repeat(110));
        let after = format!("{before}{rule}\n");
        let mut item = UpdatedItem::new(UpdatedKind::Rule, "Shared rules", "chat");
        item.set_rule_change(
            before.clone(),
            after.clone(),
            &format!("--- shared rules\n+++ shared rules\n@@ -100,0 +101,1 @@\n+{rule}\n"),
        );
        item.waiting = true;
        assert_eq!(item.before, Some(before));
        assert_eq!(item.after, Some(after));
        let text = format_updated_text(&UpdatedCard::one_plan(vec![item]));
        assert!(text.contains(&format!("+{rule}")));
        assert!(!text.contains("Keep this."));
        assert!(text.contains("waits for your OK"));
    }

    #[test]
    fn single_line_proposal_shows_invisible_characters_as_the_daemon_marked_them() {
        let mut item = UpdatedItem::new(UpdatedKind::Rule, "Shared rules", "chat");
        let diff = "--- a\n+++ b\n@@ -1,1 +1,1 @@\n-Read notes\n\\ No newline at end of file\n+Read<U+200B> notes\n\\ No newline at end of file\n";
        item.set_rule_change("Read notes".into(), "Read\u{200b} notes".into(), diff);
        item.waiting = true;
        assert_eq!(item.after.as_deref(), Some("Read\u{200b} notes"));
        let text = format_updated_text(&UpdatedCard::one_plan(vec![item]));
        assert!(text.contains("+Read<U+200B> notes"));
        assert!(!text.contains('\u{200b}'));
        assert!(!text.contains("no final newline"));
    }

    #[test]
    fn shared_heading_choice_and_removed_receipt() {
        let before = "## First\n- Keep\n## 寫作, 好的!\n- Old\n";
        let after = "## First\n- Keep\n## 寫作, 好的!\n- New\n";
        assert_eq!(
            shared_changed_heading(before, after).as_deref(),
            Some("寫作, 好的!")
        );
        assert_eq!(
            shared_changed_heading(before, "## First\n- Keep\n## 寫作, 好的!\nLabel\n"),
            None
        );
        assert_eq!(
            shared_changed_heading(before, "## First\n- Keep\n## First\n- New\n"),
            None
        );
        let mut item = UpdatedItem::new(UpdatedKind::Rule, "Old", "chat");
        item.action = Some("removed".into());
        item.open_line = Some("Open x".into());
        assert_eq!(
            format_updated_text(&UpdatedCard::new(vec![item.clone()])),
            "Wenlan · rule removed\nOld"
        );
        // A removal that waits still says it is a removal, and opens its page.
        item.waiting = true;

        assert_eq!(
            format_updated_text(&UpdatedCard::new(vec![item.clone()])),
            "Wenlan · rule removal waits for your OK\nOld\n  Open x"
        );
    }

    #[test]
    fn keep_hunk_order_signed_content_and_visible_whitespace() {
        let diff = "--- a\n+++ b\n@@ -2,1 +2,1 @@\n---old\n+++new\n@@ -5,1 +5,1 @@\n- \n+<U+0009>\n\\ No newline at end of file\n";
        assert_eq!(
            rule_changes(diff, true),
            [
                "---old",
                "+++new",
                "-[whitespace: \" \"]",
                "+<U+0009> [no final newline]"
            ]
        );
        assert!(rule_changes("no preview", false).is_empty());
    }
}
