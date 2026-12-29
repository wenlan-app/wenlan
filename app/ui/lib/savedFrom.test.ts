// SPDX-License-Identifier: AGPL-3.0-only
import { expect, it } from "vitest";
import { savedFrom } from "./savedFrom";

it("UX-SPACE-5 names only AI tools Wenlan knows, as an answer in the chat does", () => {
  const cases: [string | null, string | null][] = [
    ["claude-code", "Claude Code"], ["claude-code-memory", "Claude Code"], ["codex", "Codex"],
    ["codex-mcp-client", "Codex"], ["openai-mcp", "ChatGPT"], ["Anthropic/ClaudeAI", "Claude"], ["claude-desktop", "Claude"],
    ["folder", null], ["zotero", null], ["claude-something", null], ["codexed", null], ["wenlan-app", null],
    ["claude-code@team.mem_1", null], ["constructor", null], ["", null], [null, null],
  ];
  for (const [agent, name] of cases) expect(savedFrom(agent), String(agent)).toEqual(name && { kind: "tool", name });
  expect(savedFrom("web-ai")).toEqual({ kind: "web" });
  expect(savedFrom("remote-mcp")).toEqual({ kind: "web" });
});
