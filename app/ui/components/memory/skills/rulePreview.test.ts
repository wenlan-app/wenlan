// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { pageRulePreview, rulePreview } from "./RulesStoreList";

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

describe("UX-SKILL-19: rulePreview with a search", () => {
  const rules = "## Git\n\n- Rebase before merging.\n- Ask before a force push,\n  also on your own branch.\n\nNever skip a hook.";
  it("shows the rule holding the most of the words, its wrapped end and a plain paragraph too", () => {
    expect(rulePreview(rules, "own branch")).toBe("Ask before a force push, also on your own branch.");
    expect(rulePreview(rules, "HOOK")).toBe("Never skip a hook.");
  });
  it("keeps the first rule when it answers as well, or when no rule holds a word", () => {
    expect(rulePreview(rules, "before")).toBe("Rebase before merging.");
    expect(rulePreview(rules, "zzz")).toBe("Rebase before merging.");
  });
  it("starts a long rule a little before the word, since a tile shows only its start", () => {
    const long = `- ${"Read the plan and say what is still open. ".repeat(6)}Then stop the daemon you started.`;
    expect(rulePreview(long, "daemon")).toBe("…is still open. Then stop the daemon you started.");
    expect(pageRulePreview({ id: "p1", title: "How I work — Team", content: long }, undefined, "daemon")).toBe("…is still open. Then stop the daemon you started.");
    expect(rulePreview(`- ${"先讀計畫再動手。".repeat(8)}最後關掉你開的服務。`, "服務")).toBe("…畫再動手。最後關掉你開的服務。");
    // Also when the word stands early enough that no space could come before it.
    expect(rulePreview(`- ${"先讀計畫再動手。".repeat(5)}最後關掉你開的服務。`, "服務")).toBe("…畫再動手。最後關掉你開的服務。");
  });
  it("finds a rule by a path in it, though the tile leaves the path out", () => {
    expect(rulePreview("- Rebase before merging.\n- Never commit `app/.env` here.", ".env")).toBe("Never commit here.");
  });
});

describe("pageRulePreview", () => {
  const stored = "- [decision] Keep the weekly review short — Source: Weekly notes (Notes) r3 at 1700000000 — Quote: Keep the weekly review short <!-- wenlan-rule:abc123 -->";
  it("reads a stored How I work line as its rule, without tag, source or marker", () => {
    expect(pageRulePreview({ id: "p1", title: "How I work — Team", content: stored })).toBe("Keep the weekly review short");
  });
  it("reads a plain bulleted rule on a How I work page without its tag", () => {
    expect(pageRulePreview({ id: "p2", title: "How I work — Team", content: "These are this Space's approved working rules.\n\n- [pitfall] Never ship on Friday" })).toBe("Never ship on Friday");
  });
  it("leaves any other page to the generic excerpt", () => {
    expect(pageRulePreview({ id: "p3", title: "Notes", content: "- [decision] stays as written" })).toBe("[decision] stays as written");
  });
});
