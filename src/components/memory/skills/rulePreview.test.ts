// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { rulePreview } from "./RulesStoreList";

describe("rulePreview", () => {
  it("shows the first rule as plain text without paths", () => {
    expect(rulePreview("<!-- hidden -->\n- **Read** [the guide](rules/model-routing.md) and `~/.agents/rules.md`\n- Later"))
      .toBe("Read the guide and");
    expect(rulePreview("- [rules/model-routing.md](rules/model-routing.md) then `config/local.md`"))
      .toBe("then");
    expect(rulePreview("- Read ./project/docs/guide.md before changing code")).toBe("Read before changing code");
    expect(rulePreview("- Read /Users/lucian/project/docs/guide.md before changing code")).toBe("Read before changing code");
    expect(rulePreview("- Read ~\\rules\\AGENTS.md before changing code")).toBe("Read before changing code");
    expect(rulePreview("- Read `my project/docs/guide.md` before changing code")).toBe("Read before changing code");
    expect(rulePreview("# **A heading**" )).toBe("A heading");
  });

  it("skips fenced examples and removes other Markdown markers", () => {
    expect(rulePreview("```md\n- Example\n```\n- [x] See [guide][ref] and <kbd>Esc</kbd>"))
      .toBe("See guide and Esc");
    expect(rulePreview("> Ask before release")).toBe("Ask before release");
    expect(rulePreview("| Name | Description |" )).toBe("Name Description");
  });
});
