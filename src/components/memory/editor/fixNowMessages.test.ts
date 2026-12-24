// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { resources } from "../../../i18n/resources";
import { FIX_NOW_ERROR_KEYS, fixNowErrorKey } from "./fixNowMessages";

describe("Fix now messages", () => {
  it("give every daemon fix code its own line, or a deliberately shared one, in each language", () => {
    const rust = readFileSync(resolve("crates/wenlan-types/src/responses.rs"), "utf8");
    const codes = [...rust.matchAll(/Self::Fix\w+ => "(fix_\w+)"/g)].map((match) => match[1]);
    expect(codes.length).toBeGreaterThan(10);
    expect(Object.keys(FIX_NOW_ERROR_KEYS).sort()).toEqual([...codes].sort());
    for (const language of Object.values(resources)) {
      const errors: Record<string, string> = language.translation.pageDetail.fixNow.errors;
      for (const code of codes) expect(errors[fixNowErrorKey(code)], code).toBeTruthy();
      for (const extra of ["other", "save", "lost", "undo", "undoChanged"]) expect(errors[extra], extra).toBeTruthy();
    }
    expect(fixNowErrorKey("fix_something_new")).toBe("other");
  });
});
