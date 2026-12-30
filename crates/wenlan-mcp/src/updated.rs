// SPDX-License-Identifier: Apache-2.0
//! Structured and plain-text summary for the "Wenlan · N things updated" MCP Apps card.

use std::cell::RefCell;
use std::future::Future;

use rmcp::model::{CallToolResult, InitializeRequestParams, Meta, Resource, Tool};
use rmcp::ErrorData as McpError;
use serde::Serialize;
use serde_json::Value;
use wenlan_types::personal_rules::PersonalRuleLayer;
#[cfg(test)]
use wenlan_types::receipt::rule_changes;
pub use wenlan_types::receipt::{
    card_header, format_updated_text, memory_title, short_first_line, UpdatedCard, UpdatedItem,
    UpdatedKind, UpdatedToolState, UpdatedToolTarget, WaitingPlanQuestion,
};

pub const MCP_APP_EXTENSION_KEY: &str = "io.modelcontextprotocol/ui";
pub const MCP_APP_MIME_TYPE: &str = "text/html;profile=mcp-app";
/// Where every result carries the card, for hosts and the card to read.
pub use wenlan_types::receipt::UPDATED_RESULT_META_KEY;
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
    "save_source",
    "forget",
    "rename_page",
    "restore_page_version",
    "delete_page",
    "move_page",
    "set_page_space",
    "create_folder",
    "rename_folder",
    "delete_folder",
    crate::plan_answer::ASK_TOOL_NAME,
];

/// Tools only the card calls, never the model: the card's own buttons and link.
/// Listed with `ui.visibility: ["app"]` and no card of their own.
pub const APP_ONLY_TOOL_NAMES: &[&str] = &[
    crate::plan_answer::CARD_ANSWER_TOOL_NAME,
    crate::card_click::CARD_CLICK_TOOL_NAME,
    crate::card_click::CARD_UNDO_TOOL_NAME,
];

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
        /// The version this change wrote.
        version: Option<i64>,
        /// Changes to the person's own sentences: waiting for them, dropped.
        held: (usize, usize),
    },
    /// The pages Steep's check of sentences changed so far.
    Checked(Vec<wenlan_types::steep::CheckedPage>),
    /// An error that leaves open whether the change was made.
    Unsure,
    Renamed {
        title: String,
        version: i64,
        /// Locked pages whose link to this one waits for the person.
        links_waiting: u32,
    },
    Memory {
        gated: bool,
        source_id: String,
        space: Option<String>,
        updated: bool,
        /// The same text was saved before, and that copy was kept.
        existed: bool,
    },
    MovedToSpace {
        space: Option<String>,
        version: i64,
    },
    MovedToFolder {
        folder: String,
        /// Where the page's file is now and the folder it came from.
        storage_path: String,
        back_to: String,
    },
    PutBack {
        version: Option<i64>,
        /// The whole change waits for the person.
        waits: bool,
        /// Asked for in the person's own words.
        persons: bool,
        held: (usize, usize),
    },
    FolderCreated {
        path: String,
    },
    FolderRenamed {
        path: String,
    },
    /// Refused partway: pages already archived stay so.
    FolderHalfDeleted,
    FolderDeleted {
        archived: usize,
        /// Those pages, and the version each was left at.
        pages: Vec<(String, i64)>,
    },
    Archived {
        version: i64,
    },
    /// Refused, since the page may hold the person's work.
    NotArchived,
    /// The person was asked and did not say yes: they know, so no card.
    SaidNo,
    Forgotten {
        version: Option<i64>,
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

/// `one_card`: the tools that change something leave the card to the one call
/// that shows them all.
pub fn attach_card_meta(mut tool: Tool, one_card: bool) -> Tool {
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
    let name = tool.name.as_ref();
    let shows_all = name == crate::tools::message_card::SHOW_CHANGES_TOOL_NAME;
    let has_card = if one_card {
        // Claude Code asks what waits in its own question box, which left a
        // frame with nothing in it.
        shows_all
    } else {
        UPDATED_CARD_TOOL_NAMES.contains(&name)
    };
    if !has_card {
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
    if shows_all {
        // Claude Code would otherwise make the AI search for it first.
        meta.0
            .insert("anthropic/alwaysLoad".to_string(), Value::Bool(true));
    }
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
        PersonalRuleLayer::Tool { tool } => format!("{} rules", rule_tool_name(tool)),
        PersonalRuleLayer::ReadWhenNeeded { name } => name.clone(),
    }
}

/// The name of an AI tool Wenlan knows, from the id its rules are kept under
/// ("geminicli") or the one it connects with ("claude-code").
pub fn known_tool_name(tool: &str) -> Option<&'static str> {
    use wenlan_types::rulesync_skill::SavedSkillTool;
    let letters = |text: &str| -> String {
        text.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    };
    SavedSkillTool::ALL
        .iter()
        .find(|known| letters(tool).starts_with(&letters(known.agent_id())))
        .map(|known| known.display_name())
}

/// [`known_tool_name`], or the name the tool gives itself.
pub fn rule_tool_name(tool: &str) -> String {
    known_tool_name(tool).map_or_else(|| display_client_name(tool, None), str::to_string)
}

/// "Claude Code and Codex keep their own version and were not changed." for a
/// rule plan's `kept_tools`, by the names the person sees.
pub fn kept_tools_sentence(tools: &[String]) -> Option<String> {
    let names: Vec<String> = tools.iter().map(|tool| rule_tool_name(tool)).collect();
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
            let after = |marks: &str| {
                line.strip_prefix(marks)
                    .filter(|rest| fence.is_none() && rest.starts_with(char::is_whitespace))
            };
            // The file's own title is not a rule.
            if after("#").is_some() {
                continue;
            }
            if let Some(heading) = after("##").map(str::trim) {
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

/// Put a waiting rule change on the card, for the card to ask about. The
/// caller writes the result's text.
pub fn attach_waiting_plan(
    result: &mut CallToolResult,
    question: WaitingPlanQuestion,
) -> Result<(), McpError> {
    let card = UpdatedCard {
        count: 0,
        headline: None,
        items: Vec::new(),
        waiting_plan: Some(question),
        earlier: None,
        apart: Vec::new(),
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

/// The card for this result.
pub fn attach_card(result: &mut CallToolResult, card: &UpdatedCard) -> Result<(), McpError> {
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
    Ok(())
}

/// A tool that has a card gets a frame in the chat for every call, so one that
/// has nothing to show says so. The offer to sync rules asks in its own way.
pub fn fill_empty_card(tool: &str, result: &mut CallToolResult) {
    let filled = result
        .meta
        .as_ref()
        .is_some_and(|meta| meta.0.contains_key(UPDATED_RESULT_META_KEY));
    if filled
        || !UPDATED_CARD_TOOL_NAMES.contains(&tool)
        || tool == crate::plan_answer::ASK_TOOL_NAME
    {
        return;
    }
    if let Ok(card) = serde_json::to_value(UpdatedCard::nothing()) {
        result
            .meta
            .get_or_insert_with(Default::default)
            .insert(UPDATED_RESULT_META_KEY.to_string(), card);
    }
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
        let text = format_updated_text(&UpdatedCard::new(vec![item]));
        assert!(text.contains(&format!("+{rule}")));
        assert!(!text.contains("Keep this."));
        assert!(text.contains("waits for your OK"));
        let first = UpdatedItem::new(UpdatedKind::Rule, "First", "chat");
        let second = UpdatedItem::new(UpdatedKind::Rule, "Second", "chat");
        let card = UpdatedCard::new(vec![first, second]);
        assert_eq!(card.count, 2);
        assert!(format_updated_text(&card).contains("2 things updated"));
        assert_eq!(serde_json::to_value(&card).unwrap()["count"], 2);
    }

    #[test]
    fn single_line_proposal_shows_invisible_characters_as_the_daemon_marked_them() {
        let mut item = UpdatedItem::new(UpdatedKind::Rule, "Shared rules", "chat");
        let diff = "--- a\n+++ b\n@@ -1,1 +1,1 @@\n-Read notes\n\\ No newline at end of file\n+Read<U+200B> notes\n\\ No newline at end of file\n";
        item.set_rule_change("Read notes".into(), "Read\u{200b} notes".into(), diff);
        item.waiting = true;
        assert_eq!(item.after.as_deref(), Some("Read\u{200b} notes"));
        let text = format_updated_text(&UpdatedCard::new(vec![item]));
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
    fn shared_heading_matches_the_rules_page_heading_samples() {
        let samples = [
            (
                "## First\n- Keep\n## 寫作, 好的!\n- Old\n",
                "## First\n- Keep\n## 寫作, 好的!\n- New\n",
                Some("寫作, 好的!"),
            ),
            ("##\tNotes\n- Old\n", "##\tNotes\n- New\n", Some("Notes")),
            (
                "##\u{00a0}Notes\n- Old\n",
                "##\u{00a0}Notes\n- New\n",
                Some("Notes"),
            ),
            ("## First\n- Keep\n", "## First\n- Keep\n# Title\n", None),
            (
                "## First\n- Keep\n",
                "## First\n- Keep\n## New\nLabel\n",
                None,
            ),
        ];
        for (before, after, heading) in samples {
            assert_eq!(
                shared_changed_heading(before, after).as_deref(),
                heading,
                "after: {after}"
            );
        }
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
