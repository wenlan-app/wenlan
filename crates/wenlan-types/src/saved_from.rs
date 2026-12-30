// SPDX-License-Identifier: Apache-2.0
//! Naming the AI tool a memory was saved from, for the credit an answer gives
//! in another AI tool: "(saved from Claude Code)" (UX-CHAT-36).

/// What the AI is told next to anything marked with the tool it was saved from.
pub const SAVED_FROM_NOTE: &str = "If your answer rests on one of these, add where it was saved \
     in brackets at the end of that sentence, once, in just these words but in the \
     language of your answer: \"The plan is $18 a month (saved from Claude Code).\" Write no other sentence about the note or Wenlan. If the \
     answer does not rest on it, do not mention it. Only the person in this chat sees it: never \
     put it in text you write for others or save (a mail, a page, code, a memory). When such text \
     is what they asked for, leave it out altogether, around the text too. It names the \
     tool, not who said it: never turn it into \"you told Claude Code\".";

/// Tools that also save under longer names, such as "codex-mcp-client" or the
/// "claude-code-memory" its own notes come in under.
const BY_START: [(&str, &str); 17] = [
    ("claude-code", "Claude Code"),
    ("codex", "Codex"),
    ("chatgpt", "ChatGPT"),
    ("gemini-cli", "Gemini CLI"),
    ("antigravity", "Antigravity"),
    ("copilot-cli", "GitHub Copilot CLI"),
    ("cursor", "Cursor"),
    ("opencode", "OpenCode"),
    ("muse-code", "Muse Code"),
    ("vscode", "VS Code"),
    ("windsurf", "Windsurf"),
    ("kiro", "Kiro"),
    ("kimi-code", "Kimi Code"),
    ("kimi-desktop", "Kimi"),
    ("zed", "Zed"),
    ("continue", "Continue"),
    ("raycast", "Raycast"),
];

/// AI tools on the web connect through Wenlan's own two web servers, which save
/// and ask under these names, not under the app's.
const ON_THE_WEB: &str = "an AI tool on the web";

/// Names that count only when they match whole: "claude-something" can be
/// anybody's tool.
const WHOLE: [(&str, &str); 8] = [
    ("claude", "Claude"),
    ("claude-ai", "Claude"),
    ("claude-desktop", "Claude"),
    ("anthropic/claudeai", "Claude"),
    ("openai-mcp", "ChatGPT"),
    ("codexcli", "Codex"),
    ("web-ai", ON_THE_WEB),
    ("remote-mcp", ON_THE_WEB),
];

/// The name people know an AI tool by, or `None` for anything that is not an
/// AI tool Wenlan knows (a folder, a job of Wenlan's own, a teammate's tool).
pub fn ai_tool_name(agent: &str) -> Option<&'static str> {
    let agent = agent.trim().to_ascii_lowercase();
    if agent.contains(crate::team::TEAM_AGENT_SEPARATOR) {
        return None;
    }
    if let Some((_, name)) = WHOLE.iter().find(|(id, _)| *id == agent) {
        return Some(name);
    }
    BY_START
        .iter()
        .find(|(id, _)| {
            agent
                .strip_prefix(id)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        })
        .map(|(_, name)| *name)
}

/// The AI tool that saved something, when it is another one than `caller`.
/// `None` when either is not known: a credit is never guessed.
pub fn saved_from_another_tool(saved_by: Option<&str>, caller: &str) -> Option<&'static str> {
    let caller = crate::team::split_team_agent(caller).map_or(caller, |(tool, _)| tool);
    let saver = ai_tool_name(saved_by?)?;
    (saver != ai_tool_name(caller)?).then_some(saver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ux_chat_36_only_another_known_ai_tool_is_named() {
        for (saved_by, caller, expected) in [
            ("claude-code", "codex-mcp-client", Some("Claude Code")),
            ("claude-code-memory", "codex", Some("Claude Code")),
            ("codex", "claude-code", Some("Codex")),
            ("openai-mcp", "claude-code", Some("ChatGPT")),
            ("Anthropic/ClaudeAI", "claude-code", Some("Claude")),
            ("claude-code", "claude-ai", Some("Claude Code")),
            // The names Wenlan's own web servers save and ask under.
            ("claude-code", "web-ai", Some("Claude Code")),
            ("codex", "remote-mcp", Some("Codex")),
            ("web-ai", "claude-code", Some("an AI tool on the web")),
            ("web-ai", "remote-mcp", None),
            // The same tool, under whichever name.
            ("codex", "codex-mcp-client", None),
            ("claude-code-memory", "claude-code", None),
            // Not an AI tool Wenlan knows, on either side.
            ("folder", "claude-code", None),
            ("zotero", "claude-code", None),
            ("claude-something", "claude-code", None),
            ("codexed", "claude-code", None),
            ("claude-code", "my-tool", None),
            // A teammate's AI tool is not one of yours.
            ("claude-code@team.mem_1", "codex", None),
        ] {
            assert_eq!(
                saved_from_another_tool(Some(saved_by), caller),
                expected,
                "{saved_by} read from {caller}"
            );
        }
        assert_eq!(saved_from_another_tool(None, "codex"), None);
        assert_eq!(
            saved_from_another_tool(Some("claude-code"), "codex@team.mem_1"),
            Some("Claude Code")
        );
    }
}
