// SPDX-License-Identifier: AGPL-3.0-only
/** The AI tool a memory was saved from, by the names an answer's "(saved from Claude Code)"
 *  uses. Keep both in step: `crates/wenlan-types/src/saved_from.rs` (UX-CHAT-36). */

/** Tools that also save under longer names, such as "codex-mcp-client". */
const BY_START: Readonly<Record<string, string>> = {
  "claude-code": "Claude Code",
  "codex": "Codex",
  "chatgpt": "ChatGPT",
  "gemini-cli": "Gemini CLI",
  "antigravity": "Antigravity",
  "copilot-cli": "GitHub Copilot CLI",
  "cursor": "Cursor",
  "opencode": "OpenCode",
  "muse-code": "Muse Code",
  "vscode": "VS Code",
  "windsurf": "Windsurf",
  "kiro": "Kiro",
  "kimi-code": "Kimi Code",
  "kimi-desktop": "Kimi",
  "zed": "Zed",
  "continue": "Continue",
  "raycast": "Raycast",
};

/** Names that count only when they match whole: "claude-something" can be anybody's tool. */
const WHOLE: Readonly<Record<string, string>> = {
  "claude": "Claude",
  "claude-ai": "Claude",
  "claude-desktop": "Claude",
  "anthropic/claudeai": "Claude",
  "openai-mcp": "ChatGPT",
  "codexcli": "Codex",
};

/** What AI tools on the web save under, through Wenlan's own web servers. */
const WEB = new Set(["web-ai", "remote-mcp"]);

export type SavedFrom = { kind: "tool"; name: string } | { kind: "web" };

/** `null` for anything that is not an AI tool Wenlan knows: a person, a teammate's tool, a folder, a job of Wenlan's own. */
export function savedFrom(agent: string | null | undefined): SavedFrom | null {
  const id = agent?.trim().toLowerCase();
  if (!id || id.includes("@team.")) return null;
  if (WEB.has(id)) return { kind: "web" };
  const name = Object.entries(WHOLE).find(([whole]) => whole === id)?.[1]
    ?? Object.entries(BY_START).find(([start]) => id === start || id.startsWith(`${start}-`))?.[1];
  return name ? { kind: "tool", name } : null;
}
