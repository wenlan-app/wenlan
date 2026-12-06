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

  it("keeps underscores inside names and drops only emphasis marks", () => {
    expect(rulePreview("- On `spawn_agent`, set fork_turns: \"none\" and **always** _check_ it."))
      .toBe("On spawn_agent, set fork_turns: \"none\" and always check it.");
  });

  it("reads a hard-wrapped rule to its end, stopping at the next item", () => {
    expect(rulePreview("- Run the verification skills. If a\n  check fails, say so.\n- Next rule"))
      .toBe("Run the verification skills. If a check fails, say so.");
  });
  it("reads page links as their words", () => {
    expect(rulePreview("Secrets are managed through [[dotenvx]], with [[Encrypted env|an encrypted file]]."))
      .toBe("Secrets are managed through dotenvx, with an encrypted file.");
  });
});
