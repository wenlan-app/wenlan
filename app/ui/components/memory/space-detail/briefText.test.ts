// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import fixtures from "./briefText.fixtures.json";
import { readableBriefSummary, readableBriefText as r, withoutMetadataLines } from "./briefText";

describe("readableBriefText", () => {
  it.each([
    "Planned the next session with the team.",
    "We should branch out into mobile.",
    "Fix the session timeout bug.",
    "Branch protection is on for main.",
    "The worktree is clean now.",
    "See https://github.com/acme/app/pull/12 for it.",
    "Edit app/ui/components/memory/Main.tsx next.",
    "Done 3/4/5 of the steps.",
    "Keep the branch up-to-date.",
    "Fix the session time-out bug.",
    "The worktree re-sync works.",
    "Check session #3 notes.",
    "Work on branch out of date code.",
    "Works on (macOS/Windows) now.",
    "Needs (read/write) access.",
    "Fix (and/or) logic.",
    "Fix the (head of line) block.",
    "Turn on (branch protection) today.",
    "Saved (session notes) for later.",
    "Talked in session 2 about it.",
  ])("leaves normal text alone: %s", (text) => expect(r(text)).toBe(text));

  it("removes names that look like ids", () => {
    expect(r("Work on branch fix/space-page is done.")).toBe("Work is done.");
    expect(r("Pushed on branch claude/project-thread-x today.")).toBe("Pushed today.");
    expect(r("Merged branch `my branch` today.")).toBe("Merged today.");
    expect(r("Started (session name-42) today.")).toBe("Started today.");
  });

  it("cleans the real hand-off shapes before cutting", () => {
    expect(r("PR #1569 (7xuanlu/low-disk-stop, head 16e25880), 2026-12-09.", true)).toBe("2026-12-09.");
    expect(r("PR #1444 (branch claude/import-only, worktree ~/Repos/wt-import-only): import flow split", true)).toBe("import flow split");
    const c = r("in progress: rename sweep across crates, worktree ~/Repos/wenlan-rename-sweep-1209 holds the WIP", true);
    expect(c).toMatch(/^in progress: rename sweep across crates/);
    expect(c).not.toMatch(/1209|worktree|~/);
    expect(r("Merged abc1234 and head deadbeef1, see #1444.")).toBe("Merged abc1234 and head deadbeef1, see #1444.");
    expect(r("A defaced page, issue 7")).toBe("A defaced page, issue 7");
  });

  it("shortens only absolute paths", () => {
    expect(r("Opened /Users/me/Repos/wenlan today.")).toBe("Opened wenlan today.");
    expect(r("Opened ~/Repos/wenlan today.")).toBe("Opened wenlan today.");
    expect(r("Opened C:\\Users\\me\\wenlan and C:/Users/me/app.")).toBe("Opened wenlan and app.");
    expect(r("(/Users/me/wenlan)")).toBe("(wenlan)");
  });

  it("UX-SPACE-1 keeps the first two sentences of a summary", () => {
    expect(readableBriefSummary("Trust fixes merged (#1236). Signing, e.g. on Windows, waits. Next is the docs.")).toBe("Trust fixes merged. Signing, e.g. on Windows, waits.");
    expect(readableBriefSummary("修正都合併了。Windows 簽章還沒好！接下來寫文件。")).toBe("修正都合併了。Windows 簽章還沒好！");
    expect(readableBriefSummary("Starter is lively\nRye loaves still come out dense\nNext is a longer proof")).toBe("Starter is lively\nRye loaves still come out dense");
    expect(readableBriefSummary("## Done\n\n- Starter is lively\n## Not done\n- Rye is dense\n- Oven")).toBe("Done\n- Starter is lively\nNot done\n- Rye is dense");
    expect(readableBriefSummary("1. Water the bed\n2. Compare rye vs. wheat\n3. Weed")).toBe("1. Water the bed\n2. Compare rye vs. wheat");
  });

  it("does not split the first sentence at e.g. or i.e.", () => {
    expect(r("Use a tool, e.g. Cursor, for it. Then rest.", true)).toBe("Use a tool, e.g. Cursor, for it.");
    expect(r("Ship it, i.e. today. Then rest.", true)).toBe("Ship it, i.e. today.");
    expect(r("One thing. Two things.", true)).toBe("One thing.");
    expect(r("## Summary\nFixed the login bug.", true)).toBe("Fixed the login bug.");
    expect(r("## Blocked", true)).toBe("Blocked");
    expect(r("1. Fix the login. Then rest.", true)).toBe("1. Fix the login.");
    expect(r("Compare rye vs. wheat\nThen bake", true)).toBe("Compare rye vs. wheat");
    expect(r("他說「停。」\n然後我們停了。", true)).toBe("他說「停。」");
    expect(readableBriefSummary("他說「停。」\n然後我們停了。\n接著回家。")).toBe("他說「停。」\n然後我們停了。");
    expect(r("在 wenlan 里修好了。下一步合并。", true)).toBe("在 wenlan 里修好了。");
  });

  it("takes out a reference with the small lead-in that points at it, nothing more", () => {
    expect(r("Tiles done, built on claude/tile-states.")).toBe("Tiles done.");
    expect(r("Tiles (built on claude/rules-tiles /) done")).toBe("Tiles done");
    expect(r("Fix pushed on claude/rules-tiles today")).toBe("Fix pushed today");
    expect(r("Rules shipped in 1a2b3c4d5, tests pass")).toBe("Rules shipped, tests pass");
    expect(r("Fix pushed at 1a2b3c4d5 on main")).toBe("Fix pushed on main");
    expect(r("It was pushed at a1b2c3d4 on main")).toBe("It was pushed on main");
    expect(r("Works when built on macOS/Windows")).toBe("Works when built on macOS/Windows");
    expect(r("Needs (read/write) and/or more")).toBe("Needs (read/write) and/or more");
  });

  it("keeps prose and the writer's own words", () => {
    for (const keep of [
      "Check which branch this was based on.",
      "The folder it was created in, then more",
      "Look at on-call rotation first",
    ]) {
      expect(r(keep)).toBe(keep);
    }
    expect(r("Tiles built on claude/tile-states")).toBe("Tiles");
  });

  it("keeps the sentence as written when taking the reference out would leave a hole", () => {
    expect(r("PR B (#1588) is waiting on PR A.")).toBe("PR B (#1588) is waiting on PR A.");
    expect(r("Work is on claude/foo-bar and needs a rebase.")).toBe("Work is on claude/foo-bar and needs a rebase.");
    expect(r("Both PR A and PR B are green; merge A first.")).toBe("Both PR A and PR B are green; merge A first.");
    expect(r("After PR 1590 merges, turn the flag on.")).toBe("After PR 1590 merges, turn the flag on.");
    expect(r("合并了 PR #1590，然后发布。")).toBe("合并了 PR #1590，然后发布。");
    expect(r("已合并PR 12和PR 13。")).toBe("已合并PR 12和PR 13。");
  });

  it("drops a clause only when nothing but function words is left of it", () => {
    expect(r("Merged PR #12, then PR #13, done.")).toBe("Merged, done.");
    // One item of a list, or a clause left without its subject: as written.
    expect(r("Remaining: PR 12, PR 13, and the docs page.")).toBe("Remaining: PR 12, PR 13, and the docs page.");
    expect(r("PR #12 merged; turn it on.")).toBe("PR #12 merged; turn it on.");
  });
});

describe("shared fixtures", () => {
  it("reads every shared fixture line the same as the Rust copy", () => {
    const cases = fixtures as Array<[string, string]>;
    const wrong = cases.filter(([raw, want]) => r(raw) !== want).map(([raw, want]) => `${raw} -> ${r(raw)} (want ${want})`);
    expect(wrong).toEqual([]);
  });

  it("leaves no stray punctuation or reference where it changed a line", () => {
    for (const [raw] of fixtures as Array<[string, string]>) {
      const out = r(raw);
      if (out === raw) continue;
      expect(out).not.toMatch(/\(\s*\)|,\s*,|\s[,.;:]|\(\s|\s\)/);
      expect(out).not.toMatch(/\bPRs?\s*#?\d|#\d{2,}/);
    }
  });

  it("drops a Session metadata line from a suggestion body", () => {
    expect(withoutMetadataLines("Fixed the sync.\nSession: codex:01a15c34-0000-4000-8000-123456789abc\nMore.")).toBe("Fixed the sync.\nMore.");
    expect(withoutMetadataLines("Session: planning\nNext.")).toBe("Session: planning\nNext.");
  });
});

describe("readableBriefText firstSentenceOnly", () => {
  it("cuts a long first sentence at a word, near 80 characters, with an ellipsis", () => {
    const long = `${"Reworked the sync flow ".repeat(8)}end.`;
    const out = r(long, true);
    expect(out.endsWith("…")).toBe(true);
    expect(Array.from(out).length).toBeLessThanOrEqual(81);
    expect(r("Short line. Second.", true)).toBe("Short line.");
  });

  it("never ends the cut on a dangling word (same case as brief_text.rs)", () => {
    expect(r("Quick note Weekly retro step 1 and the follow-up review of the open work for this cycle today", true)).toBe(
      "Quick note Weekly retro step 1 and the follow-up review of the open work…",
    );
  });
});
