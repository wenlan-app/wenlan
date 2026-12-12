// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { lockedText, originalRuleGroups, ruleGroups, toolRuleCount } from "./RulesStoreList";

// The same cases `rulesync_team::rule_groups` reads: a rule shared with the
// team is exactly the group its tile shows.
const cases = JSON.parse(readFileSync(resolve("crates/wenlan-core/tests/fixtures/rule_groups/cases.json"), "utf8")) as
  { name: string; text: string; groups: { heading: string | null; body: string; rules: number }[] }[];

describe("ruleGroups", () => {
  it("reads every shared fixture case as the team share does", () => {
    expect(cases.length).toBeGreaterThan(10);
    for (const { name, text, groups } of cases) expect(originalRuleGroups(text), name).toEqual(groups);
  });

  it("joins a bare label to its neighbour only for showing the person's own rules; the groups as written stay apart", () => {
    const text = "## Safety\n\nNever force push\n\n## Reviews\n\n- Read twice.\n";
    expect(originalRuleGroups(text)).toEqual([{ heading: "Safety", body: "Never force push", rules: 0 }, { heading: "Reviews", body: "- Read twice.", rules: 1 }]);
    expect(ruleGroups(text)).toEqual([{ heading: "Reviews", body: "### Safety\n\nNever force push\n\n- Read twice.", rules: 1 }]);
  });

  it("reads what a lock covers as written, from the one rule under the heading, as `rulesync_team::locked_spans` cuts it", () => {
    // A comment on the heading line is locked and delivered too: that line shows as written.
    const page = "## Safety <!-- a\nb -->\n- Ask first.\n# Title\n<!-- kept\n## Not a heading\n-->\n```\n## In code\n```\n## Next\n- Other.\n";
    expect(lockedText(page, "Safety")).toBe("## Safety <!-- a\nb -->\n- Ask first.\n# Title\n<!-- kept\n## Not a heading\n-->\n```\n## In code\n```");
    // A heading with no rule under it is no rule: the one that has text is locked.
    expect(lockedText("## Safety\n# Title only\n## Safety\n- Require approval.\n", "Safety")).toBe("- Require approval.");
    // Two rules under one heading: the team server locks neither.
    expect(lockedText("## Safety\n- A.\n## Safety\n- B.\n", "Safety")).toBeUndefined();
    expect(lockedText("- Lead.\n", null)).toBeUndefined();
  });

  it("counts a plain sentence as one rule, as the server's tool count does", () => {
    for (const { name, text, groups } of cases) expect(toolRuleCount(text), name).toBe(groups.reduce((sum, group) => sum + Math.max(group.rules, 1), 0));
    expect(toolRuleCount("## Tone\nAlways answer in plain words.\n")).toBe(1);
  });
});
