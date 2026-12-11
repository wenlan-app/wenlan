import { describe, expect, it } from "vitest";
import type { TFunction } from "i18next";
import { usedNoteText } from "./SkillsList";
import type { HeldSkill } from "../../../lib/tauri";

const t = ((key: string, values: Record<string, string>) => `${key}:${values.name}:${values.tools ?? ""}`) as unknown as TFunction;

describe("usedNoteText", () => {
  it("UX-SKILL-46: after Use in all tools puts a skill back, the note names the tools the share reached, not the list read before the press", () => {
    // Before the press the list still shows the tool it was left out of as missing.
    const skill = { name: "acpx", placed: { kind: "tools", tools: ["claude_code", "codex"] } } as unknown as HeldSkill;
    expect(usedNoteText(t, "en", skill, ["Claude Code", "Codex", "Cursor"])).toContain("Cursor");
    expect(usedNoteText(t, "en", skill)).toContain("rulesSetup.skillList.usedSome:acpx:");
  });
});
