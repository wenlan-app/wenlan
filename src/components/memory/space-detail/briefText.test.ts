// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { readableBriefText as r } from "./briefText";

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
    expect(r("Merged abc1234 and head deadbeef1, see #1444.")).toBe("Merged and, see.");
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
});
