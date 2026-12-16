// SPDX-License-Identifier: AGPL-3.0-only
import { expect, it } from "vitest";
import { originalRuleGroups } from "./RulesStoreList";

// The same samples as `shared_heading_matches_the_rules_page_heading_samples`
// in crates/wenlan-mcp/src/updated.rs: a receipt's rule address must name a
// heading this page has.
it.each([
  ["## First\n- Keep\n## 寫作, 好的!\n- New\n", ["First", "寫作, 好的!"]],
  ["##\tNotes\n- New\n", ["Notes"]],
  ["##\u00a0Notes\n- New\n", ["Notes"]],
  ["## First\n- Keep\n# Title\n", ["First"]],
])("reads the headings of %j as the AI tool's receipt does", (text, headings) => {
  const groups = originalRuleGroups(text);
  expect(groups.map(({ heading }) => heading)).toEqual(headings);
  expect(groups[0].body).not.toContain("Title");
});
