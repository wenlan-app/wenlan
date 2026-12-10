// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import fixtures from "./briefText.fixtures.json";
import { readableBriefText as r, withoutMetadataLines } from "./briefText";

describe("readableBriefText", () => {
  it.each([
    "Planned the next session with the team.",
    "We should branch out into mobile.",
    "Fix the session timeout bug.",
    "Branch protection is on for main.",
    "The worktree is clean now.",
    "See https://github.com/acme/app/pull/12 for it.",
    "Edit src/components/memory/Main.tsx next.",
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
    expect(r("Merged abc1234 and head deadbeef1, see #1444.")).toBe("Merged.");
    expect(r("A defaced page, issue 7")).toBe("A defaced page, issue 7");
  });

  it("shortens only absolute paths", () => {
    expect(r("Opened /Users/me/Repos/wenlan today.")).toBe("Opened wenlan today.");
    expect(r("Opened ~/Repos/wenlan today.")).toBe("Opened wenlan today.");
    expect(r("Opened C:\\Users\\me\\wenlan and C:/Users/me/app.")).toBe("Opened wenlan and app.");
    expect(r("(/Users/me/wenlan)")).toBe("(wenlan)");
  });

  it("does not split the first sentence at e.g. or i.e.", () => {
    expect(r("Use a tool, e.g. Cursor, for it. Then rest.", true)).toBe("Use a tool, e.g. Cursor, for it.");
    expect(r("Ship it, i.e. today. Then rest.", true)).toBe("Ship it, i.e. today.");
    expect(r("One thing. Two things.", true)).toBe("One thing.");
    expect(r("在 wenlan 里修好了。下一步合并。", true)).toBe("在 wenlan 里修好了。");
  });

  it("drops verb-on-branch phrases and the gaps they leave", () => {
    expect(r("Tiles done, built on claude/tile-states.")).toBe("Tiles done.");
    expect(r("Tiles (built on claude/rules-tiles /) done")).toBe("Tiles done");
    expect(r("Fix pushed on claude/rules-tiles today")).toBe("Fix today");
    expect(r("Rules shipped in 1a2b3c4d5, tests pass")).toBe("Rules shipped, tests pass");
    expect(r("Rules shipped in \u2013, tests pass")).toBe("Rules, tests pass");
    expect(r("Fix pushed at 1a2b3c4d5 on main")).toBe("Fix pushed on main");
    expect(r("Review opened: at 1a2b3c4d5, then closed")).toBe("Review, then closed");
    expect(r("Works when built on macOS/Windows")).toBe("Works when built on macOS/Windows");
    expect(r("Needs (read/write) and/or more")).toBe("Needs (read/write) and/or more");
  });

  it("keeps prose and cleans real leftovers", () => {
    for (const keep of [
      "Check which branch this was based on.",
      "The folder it was created in, then more",
      "Look at on-call rotation first",
    ]) {
      expect(r(keep)).toBe(keep);
    }
    expect(r("Tiles built on claude/tile-states")).toBe("Tiles");
    expect(r("Work (built on claude/rules-tiles /) done")).toBe("Work done");
    expect(r("Tiles pushed on claude/rules-tiles")).toBe("Tiles");
    expect(r("Tiles shipped in \u2013, done")).toBe("Tiles, done");
    expect(r("Tiles opened: at, done")).toBe("Tiles, done");
    expect(r("It was pushed at a1b2c3d4 on main")).toBe("It was pushed on main");
    expect(r("Released at \u2014, then rolled back.")).toBe("then rolled back.");
  });
});

describe("clause level cleaning", () => {
  it("reads every shared fixture line the same as the Rust copy", () => {
    const cases = fixtures as Array<[string, string]>;
    const wrong = cases.filter(([raw, want]) => r(raw) !== want).map(([raw, want]) => `${raw} -> ${r(raw)} (want ${want})`);
    expect(wrong).toEqual([]);
  });

  it("drops a clause that is only a reference and never ends on a dangling word", () => {
    for (const [raw] of fixtures as Array<[string, string]>) {
      const out = r(raw);
      if (out === raw) continue;
      expect(out).not.toMatch(/\bPRs?\s*#?\d|#\d|\(\s*\)|,\s*,|\(\s|\s\)/);
      // A clause kept as the writer wrote it ends the line as it did before.
      if (raw.trimEnd().endsWith(out)) continue;
      // … and so does a line whose last words are the writer's own.
      if (raw.trimEnd().endsWith(out.split(" ").slice(-3).join(" "))) continue;
      expect(out).not.toMatch(/\b(?:is|was|on|in|at|to|not|which|and|of)[.,;:]*$/i);
    }
  });

  it("drops a Session metadata line from a suggestion body", () => {
    expect(withoutMetadataLines("Fixed the sync.\nSession: codex:01a15c34-0000-4000-8000-123456789abc\nMore.")).toBe("Fixed the sync.\nMore.");
    expect(withoutMetadataLines("Session: planning\nNext.")).toBe("Session: planning\nNext.");
  });
});
