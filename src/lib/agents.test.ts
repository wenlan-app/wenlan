// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { i18n } from "../i18n";
import {
  WENLAN_WORKER_IDS,
  clientTypeFamily,
  isThePerson,
  isUnnamedAgent,
  familyDisplayName,
  resolveAgentActionName,
  resolveAgentDisplayName,
  toolFamilyOf,
} from "./agents";
import type { AgentConnection } from "./tauri";

describe("resolveAgentDisplayName", () => {
  it("drops a session id glued to a tool name instead of showing it", () => {
    expect(resolveAgentDisplayName("codex:01a10ab0-f674-7092-b309-71f62926e293")).toBe("ChatGPT / Codex");
  });

  it("uses the built-in registry for known IDs", () => {
    expect(resolveAgentDisplayName("claude-code")).toBe("Claude Code");
    expect(resolveAgentDisplayName("codex")).toBe("ChatGPT / Codex");
    expect(resolveAgentDisplayName("openai-mcp")).toBe("ChatGPT");
    expect(resolveAgentDisplayName("chatgpt-mcp")).toBe("ChatGPT");
    expect(resolveAgentDisplayName("claude-ai")).toBe("Claude");
    expect(resolveAgentDisplayName("copilot-cli")).toBe("GitHub Copilot CLI");
  });

  it("shows Wenlan's localized name for its own background identities", async () => {
    // The same entries as WENLAN_WORKERS in the terminal's activity command.
    expect([...WENLAN_WORKER_IDS]).toEqual(["wenlan", "wenlan-app", "origin", "daemon", "auto", "steep", "refinery", "distill", "re_distill", "re-distill", "page_growth", "page-growth", "doc-enrich", "post_ingest", "post-ingest", "citation_backfill", "page_merge", "refinery_merge"]);
    for (const [locale, expected] of [["en", "Wenlan"], ["zh-Hant", "文瀾"]] as const) {
      await i18n.changeLanguage(locale);
      for (const id of [...WENLAN_WORKER_IDS, "origin-old", "origin-legacy-worker"]) {
        expect(resolveAgentDisplayName(id)).toBe(expected);
        expect(toolFamilyOf({ name: id, agent_type: "" })).toBe("wenlan");
      }
      expect(resolveAgentDisplayName("wenlan-cli")).toBe("Wenlan CLI");
      expect(resolveAgentDisplayName("wenlan-setup")).toBe("Wenlan Setup");
    }
    expect(resolveAgentDisplayName("wenlan", [{ name: "wenlan", display_name: "My Wenlan" } as AgentConnection])).toBe("My Wenlan");
  });

  it("UX-MEM-1 names a memory followed from a tool's own notes as that tool", () => {
    expect(resolveAgentDisplayName("codex-memory")).toBe("Codex");
    expect(resolveAgentDisplayName("claude-code-memory")).toBe("Claude Code");
    expect(resolveAgentDisplayName("cursor-memory")).toBe("Cursor");
    expect(resolveAgentDisplayName("team-memory")).toBe("Team Memory");
    expect(toolFamilyOf({ name: "codex-memory", agent_type: "" })).toBe("codex");
  });

  it("prefers a user's registered display_name over the registry", () => {
    const connections: AgentConnection[] = [
      { name: "claude-code", display_name: "My Laptop" } as AgentConnection,
    ];
    expect(resolveAgentDisplayName("claude-code", connections)).toBe("My Laptop");
  });

  it("prettifies an unrecognized slug instead of passing it through raw", () => {
    expect(resolveAgentDisplayName("codex-mcp-client")).toBe("Codex MCP Client");
    expect(resolveAgentDisplayName("My Bot")).toBe("My Bot");
  });

  it("applies the acronym map for cli/api/ai/vscode", () => {
    expect(resolveAgentDisplayName("codex-ulw-loop")).toBe("Codex Ulw Loop");
    expect(resolveAgentDisplayName("cursor-vscode")).toBe("Cursor VS Code");
    expect(resolveAgentDisplayName("some-ai-cli")).toBe("Some AI CLI");
  });

  it("handles underscores the same as hyphens", () => {
    expect(resolveAgentDisplayName("foo_bar_baz")).toBe("Foo Bar Baz");
  });

  it("never returns empty for a non-empty input", () => {
    expect(resolveAgentDisplayName("x")).toBe("X");
  });
});

describe("resolveAgentActionName", () => {
  it("keeps a narrow executable name for Codex CLI actions", () => {
    expect(resolveAgentActionName("codex")).toBe("Codex");
    expect(resolveAgentActionName("codex", [
      { name: "codex", display_name: "ChatGPT / Codex" } as AgentConnection,
    ])).toBe("Codex");
    expect(resolveAgentActionName("claude-code")).toBe("Claude Code");
    expect(resolveAgentActionName("my-bot")).toBe("My Bot");
  });
});

describe("clientTypeFamily", () => {
  it("maps each known client_type to its family", () => {
    expect(clientTypeFamily("claude_code")).toBe("claude-code");
    expect(clientTypeFamily("codex_cli")).toBe("codex");
    expect(clientTypeFamily("claude_desktop")).toBe("claude-desktop");
    expect(clientTypeFamily("cursor")).toBe("cursor");
    expect(clientTypeFamily("gemini_cli")).toBe("gemini-cli");
    expect(clientTypeFamily("muse_code")).toBe("muse-code");
  });

  it("returns empty string for an unknown client_type", () => {
    expect(clientTypeFamily("obsidian")).toBe("");
    expect(clientTypeFamily("")).toBe("");
  });
});

describe("toolFamilyOf", () => {
  it("folds a name with a session id glued on into its tool, so the tool is listed once", () => {
    expect(toolFamilyOf({ name: "codex:01a1b2c3-0000-4000-8000-0123456789ab", agent_type: "" })).toBe("codex");
  });

  it("(a) trusts agent_type when it names a known client", () => {
    expect(toolFamilyOf({ name: "whatever", agent_type: "codex_cli" })).toBe("codex");
    expect(toolFamilyOf({ name: "x", agent_type: "claude_code" })).toBe("claude-code");
  });

  it("(b) matches an exact registry key when agent_type is unhelpful", () => {
    expect(toolFamilyOf({ name: "cursor", agent_type: "" })).toBe("cursor");
    expect(toolFamilyOf({ name: "codex", agent_type: "mcp" })).toBe("codex");
  });

  it("(b) aliases openai-mcp into the chatgpt family", () => {
    expect(toolFamilyOf({ name: "openai-mcp", agent_type: "" })).toBe("chatgpt");
  });

  it("(c) coalesces suffixed identities by longest known-key prefix", () => {
    expect(toolFamilyOf({ name: "codex-ulw-loop", agent_type: "" })).toBe("codex");
    expect(toolFamilyOf({ name: "codex-mcp-client", agent_type: "" })).toBe("codex");
    // `claude-code` must win over `claude-desktop`'s shorter shared root.
    expect(toolFamilyOf({ name: "claude-code-x", agent_type: "" })).toBe("claude-code");
  });

  it("keeps Kimi (the desktop app) and Kimi Code apart", () => {
    expect(clientTypeFamily("kimi_desktop")).toBe("kimi-desktop");
    expect(clientTypeFamily("kimi_code")).toBe("kimi-code");
    expect(toolFamilyOf({ name: "kimi-desktop", agent_type: "" })).toBe("kimi-desktop");
    expect(toolFamilyOf({ name: "kimi-code", agent_type: "" })).toBe("kimi-code");
    expect(familyDisplayName("kimi-desktop")).toBe("Kimi");
    expect(familyDisplayName("kimi-code")).toBe("Kimi Code");
  });

  it("(d) keeps the wizard probe as its own family, then passes names through", () => {
    expect(toolFamilyOf({ name: "wenlan-setup", agent_type: "" })).toBe("wenlan-setup");
    expect(toolFamilyOf({ name: "my-custom-bot", agent_type: "" })).toBe("my-custom-bot");
  });
});

describe("familyDisplayName", () => {
  it("uses the registry for a known family, prettifies an unknown one", () => {
    expect(familyDisplayName("codex")).toBe("ChatGPT / Codex");
    expect(familyDisplayName("claude-code")).toBe("Claude Code");
    expect(familyDisplayName("my-custom-bot")).toBe("My Custom Bot");
  });
});

describe("isThePerson", () => {
  it("matches the person's own acts and no tool", () => {
    for (const id of ["person", "human", "manual_edit", "manual-edit", "fs-edit", "own-device"]) {
      expect(isThePerson(id)).toBe(true);
    }
    for (const id of ["codex", "", "unknown"]) expect(isThePerson(id)).toBe(false);
  });
});

describe("isUnnamedAgent", () => {
  it("matches the names the daemon records when no tool was named, as the CLI does", () => {
    for (const id of ["", "unknown", "API", "system", "test-agent", "smoke-test", "agent_refresh", "agent-refresh", "unknown:01a1b2c3-d4e5-f6a7-b8c9-d0e1f2a3b4c5"]) {
      expect(isUnnamedAgent(id)).toBe(true);
    }
    for (const id of ["codex", "claude-code", "person", "wenlan-cli"]) {
      expect(isUnnamedAgent(id)).toBe(false);
    }
  });
});
