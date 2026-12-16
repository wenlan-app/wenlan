import { describe, expect, it } from "vitest";
import { i18n } from "../../../i18n";
import type { RulesSkillProposal } from "../../../lib/tauri";
import { skillProposalTitle, skillSavedLines, skillVersionMaker } from "./RulesSetupReviews";

const proposal = (extra: Partial<RulesSkillProposal>): RulesSkillProposal => ({
  id: "abc", name: "muse-delegate", origin: { kind: "agent", agent: "wenlan-cli" }, scope: { kind: "shared" }, files: [], ...extra,
});

describe("UX-SKILL-50: a waiting skill is worded plainly", () => {
  const t = i18n.getFixedT("en");
  it("reads a change to a held skill as a change, and shows no tool id", () => {
    const change = proposal({ changes: { removed: [] } });
    expect(skillProposalTitle(t, change)).toBe("Muse delegate: change suggested by an AI tool");
    expect(skillSavedLines(t, change)).toEqual(["From an AI tool on this computer."]);
    expect(skillSavedLines(t, change).join(" ")).not.toContain("wenlan-cli");
  });
  it("keeps New skill for a skill Wenlan does not hold, and names a web save", () => {
    expect(skillProposalTitle(t, proposal({}))).toBe("New skill: Muse delegate");
    expect(skillSavedLines(t, proposal({ from_web: true }))).toEqual(["From a web AI app."]);
  });
  it("says another tool saved a different version", () => {
    expect(skillSavedLines(t, proposal({ also_saved_by: ["codex"] }))).toEqual([
      "From an AI tool on this computer.", "Another version of this skill is waiting. See changes shows it too, or leave this one out to bring it up.",
    ]);
  });
  it("UX-SKILL-53: a tool's own different copy of a held skill is a copy that differs, and each other version says who made it", () => {
    const copy = proposal({ origin: { kind: "tool", tool: "open_code" }, changes: { removed: [] } });
    expect(skillProposalTitle(t, copy)).toBe("Muse delegate: OpenCode’s copy differs");
    expect(skillVersionMaker(t, copy)).toBe("OpenCode’s own copy");
    expect(skillVersionMaker(t, proposal({ origin: { kind: "agent", agent: "codex" } }))).toBe("Saved by Codex");
    expect(skillVersionMaker(t, proposal({}))).toBe("Saved by an AI tool on this computer");
    expect(skillVersionMaker(t, proposal({ from_web: true }))).toBe("Saved from a web AI app");
  });
  it("UX-SKILL-53: the same change in two tools' copies is one card naming both", () => {
    const copy = proposal({ origin: { kind: "tool", tool: "claude_code" }, changes: { removed: [] }, same_in: ["codex"] });
    expect(skillProposalTitle(t, copy)).toBe("Muse delegate: the copy in Claude Code and Codex differs");
  });
  it("counts the other versions kept on the card", () => {
    const other = proposal({});
    expect(skillSavedLines(t, proposal({ other_versions: [other] }))).toHaveLength(2);
  });
  it("says why a held save asks, from the check that stopped it, in every language", () => {
    const reasons = ["runs_command", "looks_like_key", "hidden_text", "file_added_or_removed", "undone_before", "left_out_other", "no_save_time", "skill_changed", "under_review", "from_author", "tool_has_own_version", "tool_never_had_it"] as const;
    for (const language of ["en", "zh-Hans", "zh-Hant"]) {
      const words = i18n.getFixedT(language);
      const lines = reasons.map((hold) => skillSavedLines(words, proposal({ hold })).slice(-1)[0]);
      expect(new Set(lines).size).toBe(reasons.length);
    }
    expect(skillSavedLines(t, proposal({ hold: "runs_command" }))).toEqual(["From an AI tool on this computer.", "It adds a line that can run a command."]);
    // Another AI tool's version is already said by its own line.
    expect(skillSavedLines(t, proposal({ hold: "other_version", also_saved_by: ["codex"] }))).toHaveLength(2);
  });
  it("names no jargon for a save with no recorded time", () => {
    expect(skillSavedLines(t, proposal({ hold: "no_save_time" })).slice(-1)[0]).toBe("Saved before this update, so it waits for you.");
    for (const language of ["zh-Hans", "zh-Hant"]) expect(skillSavedLines(i18n.getFixedT(language), proposal({ hold: "no_save_time" })).slice(-1)[0]).not.toMatch(/Wenlan/u);
  });
  it("joins Chinese sentences with no space", () => {
    for (const language of ["zh-Hans", "zh-Hant"]) expect(i18n.getFixedT(language)("rulesSetup.need.sentenceGap")).toBe("");
    expect(t("rulesSetup.need.sentenceGap")).toBe(" ");
  });
  it("is worded in Traditional Chinese too", () => {
    const hant = i18n.getFixedT("zh-Hant");
    expect(skillProposalTitle(hant, proposal({ changes: { removed: [] } }))).toBe("Muse delegate：AI 工具建議的改動");
    expect(skillSavedLines(hant, proposal({}))).toEqual(["來自這台電腦上的 AI 工具。"]);
  });
});
