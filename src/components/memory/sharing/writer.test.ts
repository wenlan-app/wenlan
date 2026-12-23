// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { i18n } from "../../../i18n";
import type { SharedStatus } from "../../../lib/tauri";
import { resolveWriter } from "./writer";

const t = i18n.t.bind(i18n);
const member = (id: string, name: string) => ({ id, name });
const shares = [{
  kind: "space", target: "Wenlan", folder: "/shared", member_id: "amy1", member_name: "Amy",
  members: [member("amy1", "Amy"), member("ben2", "Ben")],
}] as SharedStatus[];
const context = { shares, memberId: "amy1", connectedTools: [], t };

describe("resolveWriter", () => {
  it("distinguishes app and file edits from raw writer values", () => {
    expect(resolveWriter({ edited_by: "manual_edit" }, context)).toEqual({ kind: "you", via: "app" });
    expect(resolveWriter({ edited_by: "fs_edit" }, context)).toEqual({ kind: "you", via: "file" });
  });

  it("does not read an id as you when another share has it as someone else", () => {
    const clash = [shares[0], { ...shares[0], member_id: "cy9", members: [member("cy9", "Cy"), member("amy1", "Zed")] }];
    expect(resolveWriter({ edited_by: "shared_person:amy1" }, { shares: clash, t })).toEqual({ kind: "teammate", id: "amy1", name: "a teammate" });
    expect(resolveWriter({ edited_by: "shared_ai:amy1" }, { shares: clash, t })).toMatchObject({ kind: "tool", name: "a teammate's AI tool" });
    // The signed-in member is still you, whatever the shares say.
    expect(resolveWriter({ edited_by: "shared_person:amy1" }, { shares: clash, memberId: "amy1", t })).toMatchObject({ kind: "you" });
  });

  it("resolves people and shared people to stable identities", () => {
    expect(resolveWriter({ edited_by: "manual_edit" }, context)).toEqual({ kind: "you", via: "app" });
    expect(resolveWriter({ edited_by: "shared_person:ben2" }, context)).toEqual({ kind: "teammate", id: "ben2", name: "a teammate" });
    expect(resolveWriter({ edited_by: "shared_person:amy1" }, context)).toEqual({ kind: "you", via: "unknown" });
    expect(resolveWriter({ edited_by: "shared_person:amy1" }, { ...context, memberId: undefined })).toEqual({ kind: "you", via: "unknown" });
    expect(resolveWriter({ edited_by: "manual_edit" }, { ...context, ownerId: "ben2" })).toEqual({ kind: "teammate", id: "ben2", name: "Ben" });
    expect(resolveWriter({ edited_by: "shared_ai:amy1" }, { ...context, shares: [{ ...shares[0], members: [member("ben2", "Ben")] }] })).toEqual({ kind: "tool", id: "shared_ai:amy1", name: "Your AI tool" });
    expect(resolveWriter({ edited_by: "ai:claude-code@team.ben2" }, context)).toEqual({ kind: "tool", id: "shared_ai:ben2", name: "a teammate's AI tool" });
    expect(resolveWriter({ edited_by: "agent_refresh", agent: "claude-code@team.ben2" }, context)).toEqual({ kind: "tool", id: "shared_ai:ben2", name: "a teammate's AI tool" });
    expect(resolveWriter({ agent_name: "claude-code@team.ben2" }, context)).toEqual({ kind: "tool", id: "shared_ai:ben2", name: "Ben's AI tool" });
    expect(resolveWriter({ agent_name: "claude-code@team-ben2" }, context)).toEqual({ kind: "tool", id: "shared_ai:ben2", name: "Ben's AI tool" });
  });

  it("reads a teammate's version as a teammate, whoever the member list says", () => {
    const zhHans = i18n.getFixedT("zh-Hans");
    const zhHant = i18n.getFixedT("zh-Hant");
    for (const [edited_by, agent] of [["shared_person:ben2", ""], ["shared-person:ben2", ""], ["shared_person:nobody", ""]]) {
      const raw = { edited_by, agent };
      expect(resolveWriter(raw, context), edited_by).toMatchObject({ kind: "teammate", name: "a teammate" });
      expect(resolveWriter(raw, { ...context, t: zhHans }), edited_by).toMatchObject({ name: "一位队友" });
      expect(resolveWriter(raw, { ...context, t: zhHant }), edited_by).toMatchObject({ name: "一位隊友" });
    }
    for (const raw of [
      { edited_by: "shared_ai:ben2" }, { edited_by: "shared-ai:ben2" }, { edited_by: "shared_ai:nobody" },
      { edited_by: "ai:claude-code@team.ben2" }, { edited_by: "agent_refresh", agent: "claude-code@team.ben2" },
    ]) {
      expect(resolveWriter(raw, context), JSON.stringify(raw)).toMatchObject({ kind: "tool", name: "a teammate's AI tool" });
      expect(resolveWriter(raw, { ...context, t: zhHans }), JSON.stringify(raw)).toMatchObject({ name: "一位队友的 AI 工具" });
      expect(resolveWriter(raw, { ...context, t: zhHant }), JSON.stringify(raw)).toMatchObject({ name: "一位隊友的 AI 工具" });
    }
    // Your own id is still you, and Activity keeps naming members.
    expect(resolveWriter({ edited_by: "shared-person:amy1" }, context)).toEqual({ kind: "you", via: "unknown" });
    expect(resolveWriter({ edited_by: "shared-ai:amy1" }, context)).toMatchObject({ name: "Your AI tool" });
    expect(resolveWriter({ agent_name: "claude-code@team.ben2" }, context)).toMatchObject({ name: "Ben's AI tool" });
  });

  it("recognizes your member id on every share, including AI attribution", () => {
    const second = { ...shares[0], member_id: "amy2", members: [member("amy2", "Amy")] };
    const twoShares = { ...context, shares: [shares[0], second] };
    expect(resolveWriter({ edited_by: "shared_person:amy2" }, twoShares)).toEqual({ kind: "you", via: "unknown" });
    expect(resolveWriter({ edited_by: "shared_ai:amy2" }, twoShares)).toEqual({ kind: "tool", id: "shared_ai:amy2", name: "Your AI tool" });
  });

  it("attributes unscoped team AI changes to the owner while honoring an explicit member suffix", () => {
    const memberContext = { ...context, ownerId: "ben2" };
    const ownerAi = { kind: "tool", id: "shared_ai:ben2", name: "Ben's AI tool" };
    for (const edited_by of ["ai:claude-code", "agent_refresh", "agent_create", "person_asked", "own_device_ai"]) {
      const raw = edited_by === "ai:claude-code" ? { edited_by } : { edited_by, agent: "claude-code" };
      expect(resolveWriter(raw, memberContext), edited_by).toEqual(ownerAi);
    }
    expect(resolveWriter({ edited_by: "agent_refresh", agent: "claude-code@team.amy1" }, memberContext)).toEqual({ kind: "tool", id: "shared_ai:amy1", name: "Your AI tool" });
    expect(resolveWriter({ edited_by: "agent_refresh", agent: "claude-code@team.ben2" }, memberContext)).toMatchObject({ name: "a teammate's AI tool" });
    expect(resolveWriter({ edited_by: "ai:unknown" }, memberContext)).toEqual(ownerAi);
  });

  it("a self-named tool with a team ending reads as that member's tool, never printing the member id", () => {
    const named = { kind: "tool", id: "shared_ai:ben2", name: "Ben's AI tool" };
    const unnamed = { kind: "tool", id: "shared_ai:ben2", name: "a teammate's AI tool" };
    expect(resolveWriter({ agent_name: "tool:you@team.ben2" }, context)).toEqual(named);
    expect(resolveWriter({ edited_by: "tool:you@team.ben2" }, context)).toEqual(unnamed);
    expect(resolveWriter({ edited_by: "ai:tool:you@team.ben2" }, context)).toEqual(unnamed);
    expect(resolveWriter({ edited_by: "agent_refresh", agent: "tool:you@team.ben2" }, context)).toEqual(unnamed);
  });

  it("resolves connected tools and keeps escaped names as tools", () => {
    const connectedTools = [{ name: "my-script", display_name: "Local API", id: "a", agent_type: "", description: null, enabled: true, trust_level: "", last_seen_at: null, memory_count: 0, created_at: 0, updated_at: 0 }];
    const toolsContext = { ...context, connectedTools };
    expect(resolveWriter({ edited_by: "agent_create", agent: "my-script" }, toolsContext)).toEqual({ kind: "tool", id: "my-script", name: "Local API" });
    expect(resolveWriter({ edited_by: "ai:claude-code" }, context)).toMatchObject({ kind: "tool", id: "claude-code" });
    expect(resolveWriter({ edited_by: "person_asked", agent: "claude-code" }, context)).toMatchObject({ kind: "tool", id: "claude-code" });
    expect(resolveWriter({ edited_by: "own_device_ai", agent: "claude-code" }, context)).toMatchObject({ kind: "tool", id: "claude-code" });
    expect(resolveWriter({ edited_by: "tool:Wenlan App" }, context)).toEqual({ kind: "tool", id: "Wenlan App", name: "an AI tool that calls itself “Wenlan App”" });
    expect(resolveWriter({ edited_by: "tool:api:x" }, context)).toEqual({ kind: "tool", id: "api:x", name: "an AI tool that calls itself “api:x”" });
    expect(resolveWriter({ edited_by: "rule_save", agent: "tool:Wenlan App" }, context)).toEqual({ kind: "tool", id: "Wenlan App", name: "an AI tool that calls itself “Wenlan App”" });
    expect(resolveWriter({ edited_by: "rule_save", agent: "tool:api:x" }, context)).toEqual({ kind: "tool", id: "api:x", name: "an AI tool that calls itself “api:x”" });
    expect(resolveWriter({ edited_by: "ai:tool:Wenlan App" }, context)).toEqual({ kind: "tool", id: "Wenlan App", name: "an AI tool that calls itself “Wenlan App”" });
    expect(resolveWriter({ edited_by: "ai:tool:api:x" }, context)).toEqual({ kind: "tool", id: "api:x", name: "an AI tool that calls itself “api:x”" });
    expect(resolveWriter({ edited_by: "ai:tool:unknown" }, { ...context, ownerId: "ben2" })).toEqual({ kind: "tool", id: "unknown", name: "an AI tool that calls itself “unknown”" });
    expect(resolveWriter({ agent_name: "tool:Wenlan App" }, context)).toEqual({ kind: "tool", id: "Wenlan App", name: "an AI tool that calls itself “Wenlan App”" });
  });

  it("recognizes Wenlan workers and leaves diagnostic or missing identities unnamed", () => {
    expect(resolveWriter({ edited_by: "distill" }, context)).toEqual({ kind: "wenlan" });
    expect(resolveWriter({ edited_by: "create" }, context)).toEqual({ kind: "wenlan" });
    expect(resolveWriter({ edited_by: "rule_save", agent: "wenlan-app" }, context)).toEqual({ kind: "you", via: "app" });
    for (const edited_by of ["distill", "re_distill", "page_growth", "refinery_merge", "citation_backfill", "link_rename", "create", "daemon", "auto", "steep", "refinery", "page_merge", "origin-worker", "wenlan-app"]) {
      expect(resolveWriter({ edited_by }, context), edited_by).toEqual({ kind: "wenlan" });
    }
    for (const edited_by of ["manual_edit", "fs_edit", "human", "own_device", "person_create", "revision_accept", "publish"]) {
      expect(resolveWriter({ edited_by }, context), edited_by).toMatchObject({ kind: "you" });
    }
    expect(resolveWriter({ agent_name: "person" }, context)).toEqual({ kind: "you", via: "unknown" });
    for (const raw of [{ edited_by: "ai:unknown" }, { edited_by: "ai:" }, { edited_by: "ai:api" }, { agent_name: "ai:smoke-test" }]) {
      expect(resolveWriter(raw, context)).toEqual({ kind: "unnamed" });
    }
    for (const agent_name of ["", "api", "unknown", "system", "test-agent", "smoke-test", "person:123", "person:any/unusual:identity"]) {
      expect(resolveWriter({ agent_name }, context), agent_name).toEqual({ kind: "unnamed" });
    }
    for (const edited_by of ["shared_unknown:amy1", "own_device_unknown", "migration", "migration_78", "migration_87", "unknown-writer"]) {
      expect(resolveWriter({ edited_by }, context), edited_by).toEqual({ kind: "unnamed" });
    }
    expect(resolveWriter({ agent: "claude-code" }, context)).toEqual({ kind: "unnamed" });
    expect(resolveWriter({}, context)).toEqual({ kind: "unnamed" });
  });

  it("reads every tool: name as an AI tool that calls itself that, never as you, the terminal or Wenlan", () => {
    for (const name of ["you", "你", "terminal", "終端機", "文瀾", "Wenlan"]) {
      for (const raw of [{ edited_by: `tool:${name}` }, { edited_by: "rule_save", agent: `tool:${name}` }, { agent_name: `tool:${name}` }]) {
        expect(resolveWriter(raw, context), JSON.stringify(raw)).toEqual({ kind: "tool", id: name, name: `an AI tool that calls itself “${name}”` });
      }
    }
  });

  it("reads a tool name that is only an id as an AI tool, never printing the id", () => {
    for (const id of ["123456", "3f2b9c1e-8a4d-4f0e-9b7a-2c6d5e4f3a21", "9F8E7D6C5B4A"]) {
      for (const raw of [{ edited_by: `tool:${id}` }, { edited_by: "rule_save", agent: `tool:${id}` }, { edited_by: `ai:tool:${id}` }, { agent_name: `tool:${id}` }]) {
        expect(resolveWriter(raw, context), JSON.stringify(raw)).toMatchObject({ kind: "tool", name: "an AI tool" });
      }
    }
    // A word spelled in hex letters, or a name with a number in it, is still a name.
    for (const name of ["deadbeef", "gpt4"]) {
      expect(resolveWriter({ edited_by: `tool:${name}` }, context)).toMatchObject({ name: `an AI tool that calls itself “${name}”` });
    }
  });

  it("names a writer only when it is clear who it was", () => {
    expect(resolveWriter({ edited_by: "agent_refresh", agent: "claude-code" }, context)).toMatchObject({ kind: "tool", name: "Claude Code" });
    expect(resolveWriter({ agent_name: "Claude-Code" }, context)).toMatchObject({ kind: "tool", name: "Claude Code" });
    // Not a known or connected tool, not the person's own act: nobody is named.
    for (const raw of [
      { edited_by: "title_rename" }, { edited_by: "you" }, { edited_by: "terminal" },
      { edited_by: "agent_refresh", agent: "terminal" }, { edited_by: "rule_save", agent: "terminal" },
      { agent_name: "you" }, { agent_name: "api:x" }, { agent_name: "constructor" }, { agent_name: "my-made-up-bot" },
    ]) expect(resolveWriter(raw, context), JSON.stringify(raw)).toEqual({ kind: "unnamed" });
  });

  it("names an AI tool Wenlan doesn't know as page history does, or as an AI tool when its name is not one to print", () => {
    expect(resolveWriter({ edited_by: "agent_refresh", agent: "web-ai" }, context)).toMatchObject({ kind: "tool", name: "Web AI" });
    expect(resolveWriter({ edited_by: "agent_create", agent: "my-made-up-bot" }, context)).toMatchObject({ kind: "tool", name: "My Made Up Bot" });
    for (const raw of [
      { edited_by: "agent_refresh", agent: "you" }, { edited_by: "ai:you" }, { edited_by: "agent_refresh", agent: "you:01a1b2c3-0000-4000-8000-000000000001" },
      { edited_by: "agent_refresh", agent: "person:amy" }, { edited_by: "agent_refresh", agent: "123456" },
    ]) expect(resolveWriter(raw, context), JSON.stringify(raw)).toMatchObject({ kind: "tool", name: "an AI tool" });
  });

  it("reads Wenlan's own jobs as Wenlan, or as the named tool one was run for", () => {
    for (const edited_by of ["re_distill", "page_growth", "create", "citation_backfill", "link_rename", "doc-enrich"]) {
      expect(resolveWriter({ edited_by }, context), edited_by).toEqual({ kind: "wenlan" });
      expect(resolveWriter({ edited_by, agent: "my-made-up-bot" }, context), edited_by).toEqual({ kind: "wenlan" });
    }
    expect(resolveWriter({ edited_by: "agent_create", agent: "wenlan-skills" }, context)).toEqual({ kind: "wenlan" });
    expect(resolveWriter({ edited_by: "agent_create", agent: "wenlan-skills" }, { ...context, ownerId: "ben2" })).toEqual({ kind: "wenlan" });
    expect(resolveWriter({ edited_by: "re_distill", agent: "wenlan" }, context)).toEqual({ kind: "wenlan" });
    expect(resolveWriter({ edited_by: "re_distill", agent: "codex" }, context)).toMatchObject({ kind: "tool", name: "ChatGPT / Codex" });
  });

  it("names the wenlan command as Activity does, never as Wenlan", () => {
    const terminal = { kind: "tool", id: "wenlan-cli", name: "Wenlan CLI" };
    expect(resolveWriter({ agent_name: "wenlan-cli" }, context)).toEqual(terminal);
    expect(resolveWriter({ edited_by: "agent_refresh", agent: "wenlan-cli" }, context)).toEqual(terminal);
    expect(resolveWriter({ edited_by: "ai:wenlan-cli" }, context)).toEqual(terminal);
    expect(resolveWriter({ edited_by: "re_distill", agent: "wenlan-cli" }, context)).toEqual({ kind: "wenlan" });
  });

  it("reads any wenlan-* job as Wenlan, however it is recorded", () => {
    for (const agent of ["wenlan-skills", "wenlan-setup", "wenlan-anything"]) {
      for (const edited_by of ["agent_create", "agent_refresh", "person_asked", "own_device_ai"]) {
        expect(resolveWriter({ edited_by, agent }, context), `${edited_by}/${agent}`).toEqual({ kind: "wenlan" });
        expect(resolveWriter({ edited_by, agent }, { ...context, ownerId: "ben2" }), `${edited_by}/${agent} owner`).toEqual({ kind: "wenlan" });
      }
      expect(resolveWriter({ edited_by: `ai:${agent}` }, context), `ai:${agent}`).toEqual({ kind: "wenlan" });
      expect(resolveWriter({ edited_by: `ai:${agent}` }, { ...context, ownerId: "ben2" }), `ai:${agent} owner`).toEqual({ kind: "wenlan" });
      expect(resolveWriter({ agent_name: agent }, context), agent).toEqual({ kind: "wenlan" });
    }
  });

  it("reads a team address as that member's AI tool, even under a name like Wenlan's", () => {
    for (const edited_by of ["agent_create", "agent_refresh", "person_asked", "own_device_ai", "distill", "re_distill"]) {
      expect(resolveWriter({ edited_by, agent: "wenlan-test@team.ben2" }, context), edited_by).toMatchObject({ kind: "tool", name: "a teammate's AI tool" });
    }
    for (const agent_name of ["wenlan-test@team.ben2", "wenlan-test@team-ben2"]) {
      expect(resolveWriter({ agent_name }, context), agent_name).toMatchObject({ kind: "tool", name: "Ben's AI tool" });
    }
  });

  it("does not read a restore as the person, but keeps accepting, publishing and creating as theirs", () => {
    expect(resolveWriter({ edited_by: "restore" }, context)).toEqual({ kind: "unnamed" });
    expect(resolveWriter({ edited_by: "restore" }, { ...context, ownerId: "ben2" })).toEqual({ kind: "unnamed" });
    for (const edited_by of ["revision_accept", "publish", "person_create"]) {
      expect(resolveWriter({ edited_by }, context), edited_by).toEqual({ kind: "you", via: "app" });
    }
  });

  it("words a tool with no name, and the person, as Activity does", () => {
    for (const agent of ["api", "unknown", "system", "agent_refresh"]) {
      expect(resolveWriter({ edited_by: "agent_refresh", agent }, context), agent).toEqual({ kind: "unnamed" });
    }
    for (const agent_name of ["human", "manual_edit", "own-device"]) {
      expect(resolveWriter({ agent_name }, context), agent_name).toEqual({ kind: "you", via: "unknown" });
    }
    expect(resolveWriter({ agent_name: "agent-refresh" }, context)).toEqual({ kind: "unnamed" });
  });

  it("reads a shared person whose member details have not loaded as a teammate, not a tool", () => {
    expect(resolveWriter({ edited_by: "shared_person:ben2" }, { t })).toEqual({ kind: "teammate", id: "ben2", name: "a teammate" });
    expect(resolveWriter({ edited_by: "manual_edit" }, { t, ownerId: "ben2" })).toEqual({ kind: "teammate", id: "ben2", name: "a teammate" });
  });
});
