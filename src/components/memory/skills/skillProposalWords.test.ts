import { describe, expect, it } from "vitest";
import { i18n } from "../../../i18n";
import type { RulesSkillProposal } from "../../../lib/tauri";
import { skillProposalTitle, skillSavedLines } from "./RulesSetupReviews";

const proposal = (extra: Partial<RulesSkillProposal>): RulesSkillProposal => ({
  id: "abc", name: "muse-delegate", origin: { kind: "agent", agent: "wenlan-cli" }, scope: { kind: "shared" }, files: [], ...extra,
});

describe("UX-SKILL-47: a waiting skill is worded plainly", () => {
  const t = i18n.getFixedT("en");
  it("reads a change to a held skill as a change, and shows no tool id", () => {
    const change = proposal({ changes: { removed: [] } });
    expect(skillProposalTitle(t, change)).toBe("Muse delegate: change suggested by an AI tool");
    expect(skillSavedLines(t, change)).toEqual(["Saved by an AI tool on this computer."]);
    expect(skillSavedLines(t, change).join(" ")).not.toContain("wenlan-cli");
  });
  it("keeps New skill for a skill Wenlan does not hold, and names a web save", () => {
    expect(skillProposalTitle(t, proposal({}))).toBe("New skill: Muse delegate");
    expect(skillSavedLines(t, proposal({ from_web: true }))).toEqual(["Saved from a web AI app."]);
  });
  it("says another tool saved a different version", () => {
    expect(skillSavedLines(t, proposal({ also_saved_by: ["codex"] }))).toEqual([
      "Saved by an AI tool on this computer.", "Another AI tool saved a different version. See it below, or leave this one out to bring it up.",
    ]);
  });
  it("counts the other versions kept on the card", () => {
    const other = proposal({});
    expect(skillSavedLines(t, proposal({ other_versions: [other] }))).toHaveLength(2);
  });
  it("is worded in Traditional Chinese too", () => {
    const hant = i18n.getFixedT("zh-Hant");
    expect(skillProposalTitle(hant, proposal({ changes: { removed: [] } }))).toBe("Muse delegate：AI 工具建議的改動");
    expect(skillSavedLines(hant, proposal({}))).toEqual(["由這台電腦上的 AI 工具儲存。"]);
  });
});
