// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { resources } from "../../../i18n/resources";
import { FIX_NOW_ERROR_KEYS, fixNowErrorKey, fixNowMissingKey } from "./fixNowMessages";

describe("Fix now messages", () => {
  it("give every daemon fix code its own line, or a deliberately shared one, in each language", () => {
    const rust = readFileSync(resolve("crates/wenlan-types/src/responses.rs"), "utf8");
    const codes = [...rust.matchAll(/Self::Fix\w+ => "(fix_\w+)"/g)].map((match) => match[1]);
    expect(codes.length).toBeGreaterThan(10);
    expect(Object.keys(FIX_NOW_ERROR_KEYS).sort()).toEqual([...codes].sort());
    for (const language of Object.values(resources)) {
      const errors: Record<string, string> = language.translation.pageDetail.fixNow.errors;
      for (const code of codes) expect(errors[fixNowErrorKey(code)], code).toBeTruthy();
      for (const extra of ["other", "save", "lost", "undoChanged"]) expect(errors[extra], extra).toBeTruthy();
    }
    expect(fixNowErrorKey("fix_something_new")).toBe("other");
  });

  it("name the tool that is asked, never Claude Code by default, in each language", () => {
    // Only the lines about Claude Code itself name it.
    const aboutClaudeCode = new Set(["fix_tool_missing", "fix_tool_missing_codex", "fix_tool_missing_none"]);
    for (const language of Object.values(resources)) {
      const box: Record<string, unknown> = language.translation.pageDetail.fixNow;
      const lines = { ...box, ...(box.errors as Record<string, string>) };
      for (const [key, line] of Object.entries(lines)) {
        if (typeof line !== "string" || aboutClaudeCode.has(key)) continue;
        expect(line, key).not.toContain("Claude Code");
      }
      expect(box.to).toMatch(/\{\{toolMid\}\}/);
      for (const tool of ["claude-code", "codex", null]) expect(lines[fixNowMissingKey(tool)]).toBeTruthy();
    }
  });
});
