// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { i18n } from "../../../i18n";
import { localSkillsByName, localSkillTag } from "./SkillsList";

const local = (name: string, tool: string, tooLarge = false) => ({ name, path: `/h/.${tool}/skills/${name}`, description: null, tool, tooLarge });

describe("UX-SKILL-12: a skill the tools have that Wenlan does not hold is one tile that names every tool", () => {
  it("UX-SKILL-12: two tools with the same skill are one entry naming both", () => {
    const [eli5, other] = localSkillsByName([local("eli5", "claudecode"), local("other", "codexcli"), local("eli5", "codexcli")]);
    expect(eli5.tools).toEqual(["claudecode", "codexcli"]);
    expect(other.tools).toEqual(["codexcli"]);
    const t = i18n.getFixedT("en");
    expect(localSkillTag(t, "en", eli5, false)).toBe("Only in Claude Code and Codex");
    expect(localSkillTag(t, "en", other, false)).toBe("Only in Codex");
  });

  it("UX-SKILL-12: a name is too large if any copy is, and the tag says which", () => {
    const [big] = localSkillsByName([local("big", "claudecode"), local("big", "codexcli", true)]);
    expect(big.tooLarge).toBe(true);
    expect(big.tooLargeIn).toEqual(["codexcli"]);
    expect(localSkillTag(i18n.getFixedT("en"), "en", big, true)).toBe("Only in Claude Code and Codex · too large in Codex");
    expect(localSkillTag(i18n.getFixedT("zh-Hans"), "zh-Hans", big, true)).toContain("Codex 的那份太大");
    expect(localSkillTag(i18n.getFixedT("zh-Hant"), "zh-Hant", big, true)).toContain("Codex 的那份太大");
  });
});
