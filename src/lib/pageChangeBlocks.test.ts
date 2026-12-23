// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { pageChangeSegments, type PageChangeSegment } from "./pageChangeBlocks";

/** One line per segment: `= n` for an unchanged run, `~ spacing` for a change
 * no block holds, `- ` / `+ ` with the display flag and source for a removed or added block. */
const outline = (segments: PageChangeSegment[]) =>
  segments.map((segment) =>
    segment.kind === "unchanged"
      ? `= ${segment.count}`
      : segment.kind === "spacing"
        ? "~ spacing"
        : `${segment.kind === "removed" ? "-" : "+"} ${segment.block.display}: ${segment.block.source}`,
  );

const page = (...blocks: string[]) => blocks.join("\n\n");

/** Each version as the segments tell it: unchanged plus removed blocks give the
 * before page, unchanged plus added blocks the after page. */
const versions = (segments: PageChangeSegment[]) => {
  const before: string[] = [];
  const after: string[] = [];
  for (const segment of segments) {
    if (segment.kind === "unchanged") {
      before.push(...segment.blocks);
      after.push(...segment.blocks);
    } else if (segment.kind !== "spacing") (segment.kind === "removed" ? before : after).push(segment.block.source);
  }
  return { before, after };
};

describe("pageChangeSegments", () => {
  it("shows a heading and an emphasis change formatted, removal before addition", () => {
    const before = page("# Plan", "We ship *soon*.", "Ends here.");
    const after = page("# Release plan", "We ship **now**.", "Ends here.");
    expect(outline(pageChangeSegments(before, after))).toEqual([
      "- rendered: # Plan",
      "- rendered: We ship *soon*.",
      "+ rendered: # Release plan",
      "+ rendered: We ship **now**.",
      "= 1",
    ]);
  });

  it("counts each unchanged run between additions and deletions", () => {
    const before = page("A", "B", "C", "D", "Old", "E", "F");
    const after = page("A", "B", "C", "D", "E", "New", "F");
    const segments = pageChangeSegments(before, after);
    expect(outline(segments)).toEqual(["= 4", "- rendered: Old", "= 1", "+ rendered: New", "= 1"]);
    expect(segments[0]).toMatchObject({ kind: "unchanged", blocks: ["A", "B", "C", "D"] });
  });

  it("keeps a list whole and shows a plain list formatted", () => {
    const before = page("Intro", "- one\n- two\n  - nested");
    const after = page("Intro", "- one\n- three\n  - nested");
    expect(outline(pageChangeSegments(before, after))).toEqual([
      "= 1",
      "- rendered: - one\n- two\n  - nested",
      "+ rendered: - one\n- three\n  - nested",
    ]);
  });

  it("falls back for a table, with or without leading pipes, and keeps the neighbours formatted", () => {
    const piped = ["| a | b |\n| --- | --- |\n| 1 | 2 |", "| a | b |\n| --- | --- |\n| 1 | 3 |"];
    const bare = ["a | b\n--- | ---\n1 | 2", "a | b\n--- | ---\n1 | 3"];
    for (const [was, now] of [piped, bare]) {
      expect(outline(pageChangeSegments(page("Before", was, "Old note"), page("Before", now, "New note")))).toEqual([
        "= 1",
        `- fallback: ${was}`,
        "- rendered: Old note",
        `+ fallback: ${now}`,
        "+ rendered: New note",
      ]);
    }
  });

  it("falls back when only a checkbox changes", () => {
    expect(outline(pageChangeSegments("- [ ] buy milk", "- [x] buy milk"))).toEqual([
      "- fallback: - [ ] buy milk",
      "+ fallback: - [x] buy milk",
    ]);
  });

  it("falls back when only a link's destination changes", () => {
    expect(outline(pageChangeSegments("See [the docs](https://a.test).", "See [the docs](https://b.test)."))).toEqual([
      "- fallback: See [the docs](https://a.test).",
      "+ fallback: See [the docs](https://b.test).",
    ]);
  });

  it("falls back for fenced code, indented code, block HTML and inline HTML", () => {
    const cases: [string, string][] = [
      ["```js\nlet a = 1;\n```", "```js\nlet a = 2;\n```"],
      ["    let a = 1;", "    let a = 2;"],
      ["<div>one</div>", "<div>two</div>"],
      ["Say <b>one</b>.", "Say <b>two</b>."],
      ["Look ![cat](a.png)", "Look ![cat](b.png)"],
      ["[x]: https://a.test", "[x]: https://b.test"],
    ];
    for (const [was, now] of cases) {
      expect(outline(pageChangeSegments(page("Top", was), page("Top", now)))).toEqual([
        "= 1",
        `- fallback: ${was}`,
        `+ fallback: ${now}`,
      ]);
    }
  });

  it("shows a moved paragraph as a removal and an addition in place", () => {
    const before = page("Moved", "A", "B", "C");
    const after = page("A", "B", "C", "Moved");
    expect(outline(pageChangeSegments(before, after))).toEqual(["- rendered: Moved", "= 3", "+ rendered: Moved"]);
  });

  it("matches repeated paragraphs the same way every time", () => {
    const before = page("Same", "Same", "Gone", "Same");
    const after = page("Same", "Same", "Same");
    const expected = ["= 2", "- rendered: Gone", "= 1"];
    expect(outline(pageChangeSegments(before, after))).toEqual(expected);
    expect(outline(pageChangeSegments(before, after))).toEqual(expected);
    expect(outline(pageChangeSegments(page("Same", "Gone", "Same"), page("Same", "Same")))).toEqual([
      "= 1",
      "- rendered: Gone",
      "= 1",
    ]);
  });

  it("splits Chinese text without spaces by block", () => {
    const before = page("## 計畫", "今天天氣很好，我們出去走走。", "明天見。");
    const after = page("## 計畫", "今天天氣不好，我們待在家裡。", "明天見。");
    expect(outline(pageChangeSegments(before, after))).toEqual([
      "= 1",
      "- rendered: 今天天氣很好，我們出去走走。",
      "+ rendered: 今天天氣不好，我們待在家裡。",
      "= 1",
    ]);
  });

  it("notices an edit that only changes whitespace", () => {
    expect(outline(pageChangeSegments(page("Top", "one two"), page("Top", "one  two")))).toEqual([
      "= 1",
      "- rendered: one two",
      "+ rendered: one  two",
    ]);
    expect(outline(pageChangeSegments(page("Top", "- a\n- b"), page("Top", "- a\n  - b")))).toEqual([
      "= 1",
      "- rendered: - a\n- b",
      "+ rendered: - a\n  - b",
    ]);
    expect(outline(pageChangeSegments(page("Top", "Line", "End"), page("Top", "  Line", "End")))).toEqual([
      "= 1",
      "- rendered: Line",
      "+ rendered:   Line",
      "= 1",
    ]);
    expect(outline(pageChangeSegments(page("Top", "Line", "End"), page("Top", "Line  ", "End")))).toEqual([
      "= 1",
      "- rendered: Line",
      "+ rendered: Line  ",
      "= 1",
    ]);
  });

  it("says only spacing changed for an edit the blocks miss, such as an extra blank line", () => {
    expect(outline(pageChangeSegments("A\n\nB", "A\n\n\nB"))).toEqual(["~ spacing"]);
  });

  it("says only spacing changed on a page of nothing but blanks, and nothing for a line-ending change", () => {
    expect(outline(pageChangeSegments("", "   \n"))).toEqual(["~ spacing"]);
    expect(outline(pageChangeSegments("\n", "\n\n"))).toEqual(["~ spacing"]);
    expect(pageChangeSegments("A\r\n", "A\n")).toEqual([{ kind: "unchanged", blocks: ["A"], count: 1 }]);
  });

  it("does not mark an untouched heading changed when blocks overlap", () => {
    const segments = pageChangeSegments("[a]: x\nAA\n---", "[a]: y\nAA\n---");
    expect(segments.flatMap((s) => (s.kind === "unchanged" || s.kind === "spacing" ? [] : [s.block.source]))).toEqual([
      "[a]: x\nAA\n---",
      "[a]: y\nAA\n---",
    ]);
  });

  it("shows both pages whole when only one side can't be split", () => {
    expect(outline(pageChangeSegments("[a]: x\nAA\n---", "[a]: x\n\nAA\n---"))).toEqual([
      "- fallback: [a]: x\nAA\n---",
      "+ fallback: [a]: x\n\nAA\n---",
    ]);
  });

  it("keeps many repeated paragraphs unchanged when only the ends change", () => {
    const middle = Array.from({ length: 499 }, () => "Same.");
    const segments = pageChangeSegments(page("First.", ...middle, "Last."), page("First!", ...middle, "Last!"));
    expect(segments.filter((s) => s.kind !== "unchanged")).toHaveLength(4);
    expect(segments.find((s) => s.kind === "unchanged")).toMatchObject({ count: 499 });
  });

  it("falls back to the whole page when nesting is too deep to parse", () => {
    expect(outline(pageChangeSegments(">".repeat(6000) + "a", "b"))).toEqual([
      "- fallback: " + ">".repeat(6000) + "a",
      "+ fallback: b",
    ]);
  });

  it("still slices a page that starts with a byte order mark", () => {
    expect(outline(pageChangeSegments("\uFEFFPrice 1", "\uFEFFPrice 2"))).toEqual([
      "- rendered: Price 1",
      "+ rendered: Price 2",
    ]);
    expect(outline(pageChangeSegments(page("\uFEFF# Prices", "Price 1"), page("\uFEFF# Prices", "Price 2")))).toEqual([
      "= 1",
      "- rendered: Price 1",
      "+ rendered: Price 2",
    ]);
    expect(outline(pageChangeSegments("\uFEFF\uFEFFPrice 1", "\uFEFF\uFEFFPrice 2"))).toEqual([
      "- rendered: Price 1",
      "+ rendered: Price 2",
    ]);
  });

  it("reports no change for the same page", () => {
    const text = page("# Title", "Body", "- item");
    expect(outline(pageChangeSegments(text, text))).toEqual(["= 3"]);
    expect(outline(pageChangeSegments(text.replace(/\n/g, "\r\n"), text))).toEqual(["= 3"]);
  });

  it("matches a long page and rebuilds both versions", () => {
    const paragraphs = Array.from({ length: 6000 }, (_, k) => `Paragraph ${k} says something.`);
    const changed = [...paragraphs];
    changed[0] = "A new first paragraph.";
    changed[3000] = "A new middle paragraph.";
    changed[5999] = "A new last paragraph.";
    changed.splice(700, 0, "Paragraph 10 says something.");
    const segments = pageChangeSegments(page(...paragraphs), page(...changed));
    expect(outline(segments)).toEqual([
      "- rendered: Paragraph 0 says something.",
      "+ rendered: A new first paragraph.",
      "= 699",
      "+ rendered: Paragraph 10 says something.",
      "= 2300",
      "- rendered: Paragraph 3000 says something.",
      "+ rendered: A new middle paragraph.",
      "= 2998",
      "- rendered: Paragraph 5999 says something.",
      "+ rendered: A new last paragraph.",
    ]);
    expect(versions(segments)).toEqual({ before: paragraphs, after: changed });
  });

  it("survives a very long page whose repeats only come apart one at a time", () => {
    // p1 p0 p2 p1 p3 p2 ...: each round of unique matches frees one more block.
    const inner = Array.from({ length: 5000 }, (_, k) => [`p${k + 1}`, `p${k}`]).flat();
    inner.push("p5000", ...Array<string>(502).fill("pad"));
    const before = ["left", ...inner, "left"];
    const after = ["right", ...inner, "right"];
    expect(before).toHaveLength(10_505);
    const segments = pageChangeSegments(page(...before), page(...after));
    expect(versions(segments)).toEqual({ before, after });
    expect(segments[0]).toEqual({ kind: "removed", block: { source: "left", display: "rendered", type: "paragraph" } });
    expect(segments.filter((segment) => segment.kind === "unchanged").length).toBeGreaterThan(0);
  });

  it("shows the whole page past 2000 removed and added blocks, and blocks up to it", () => {
    const side = (prefix: string, count: number) => Array.from({ length: count }, (_, k) => `${prefix} ${k}`);
    const past = pageChangeSegments(page(...side("Old", 1001)), page(...side("New", 1000)));
    expect(outline(past)).toEqual([
      `- fallback: ${page(...side("Old", 1001))}`,
      `+ fallback: ${page(...side("New", 1000))}`,
    ]);
    const at = pageChangeSegments(page(...side("Old", 1000)), page(...side("New", 1000)));
    expect(at).toHaveLength(2000);
    expect(versions(at)).toEqual({ before: side("Old", 1000), after: side("New", 1000) });
  });
});
