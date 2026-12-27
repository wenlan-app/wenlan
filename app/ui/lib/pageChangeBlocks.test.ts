// SPDX-License-Identifier: AGPL-3.0-only
import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { pageChangeSegments, unusualRuns, type PageChangeSegment } from "./pageChangeBlocks";

/** One line per segment: `= n` for an unchanged run, `~ spacing` for a change
 * no block holds, `- ` / `+ ` with the source of a removed or added block. */
const outline = (segments: PageChangeSegment[]) =>
  segments.map((segment) =>
    segment.kind === "unchanged"
      ? `= ${segment.count}`
      : segment.kind === "spacing"
        ? "~ spacing"
        : `${segment.kind === "removed" ? "-" : "+"} ${segment.block.source}`,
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
  it("cuts a heading and an emphasis change into blocks, removal before addition", () => {
    const before = page("# Plan", "We ship *soon*.", "Ends here.");
    const after = page("# Release plan", "We ship **now**.", "Ends here.");
    expect(outline(pageChangeSegments(before, after))).toEqual([
      "- # Plan",
      "- We ship *soon*.",
      "+ # Release plan",
      "+ We ship **now**.",
      "= 1",
    ]);
  });

  it("counts each unchanged run between additions and deletions", () => {
    const before = page("A", "B", "C", "D", "Old", "E", "F");
    const after = page("A", "B", "C", "D", "E", "New", "F");
    const segments = pageChangeSegments(before, after);
    expect(outline(segments)).toEqual(["= 4", "- Old", "= 1", "+ New", "= 1"]);
    expect(segments[0]).toMatchObject({ kind: "unchanged", blocks: ["A", "B", "C", "D"] });
  });

  it("keeps a list whole", () => {
    const before = page("Intro", "- one\n- two\n  - nested");
    const after = page("Intro", "- one\n- three\n  - nested");
    expect(outline(pageChangeSegments(before, after))).toEqual([
      "= 1",
      "- - one\n- two\n  - nested",
      "+ - one\n- three\n  - nested",
    ]);
  });

  it("keeps a table whole, with or without leading pipes, apart from its neighbours", () => {
    const piped = ["| a | b |\n| --- | --- |\n| 1 | 2 |", "| a | b |\n| --- | --- |\n| 1 | 3 |"];
    const bare = ["a | b\n--- | ---\n1 | 2", "a | b\n--- | ---\n1 | 3"];
    for (const [was, now] of [piped, bare]) {
      expect(outline(pageChangeSegments(page("Before", was, "Old note"), page("Before", now, "New note")))).toEqual([
        "= 1",
        `- ${was}`,
        "- Old note",
        `+ ${now}`,
        "+ New note",
      ]);
    }
  });

  it("shows a change to only a checkbox", () => {
    expect(outline(pageChangeSegments("- [ ] buy milk", "- [x] buy milk"))).toEqual([
      "- - [ ] buy milk",
      "+ - [x] buy milk",
    ]);
  });

  it("shows a change to only a link's destination", () => {
    expect(outline(pageChangeSegments("See [the docs](https://a.test).", "See [the docs](https://b.test)."))).toEqual([
      "- See [the docs](https://a.test).",
      "+ See [the docs](https://b.test).",
    ]);
  });

  it("cuts fenced code, indented code, block HTML and inline HTML into their own blocks", () => {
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
        `- ${was}`,
        `+ ${now}`,
      ]);
    }
  });

  it("shows a moved paragraph as a removal and an addition in place", () => {
    const before = page("Moved", "A", "B", "C");
    const after = page("A", "B", "C", "Moved");
    expect(outline(pageChangeSegments(before, after))).toEqual(["- Moved", "= 3", "+ Moved"]);
  });

  it("matches repeated paragraphs the same way every time", () => {
    const before = page("Same", "Same", "Gone", "Same");
    const after = page("Same", "Same", "Same");
    const expected = ["= 2", "- Gone", "= 1"];
    expect(outline(pageChangeSegments(before, after))).toEqual(expected);
    expect(outline(pageChangeSegments(before, after))).toEqual(expected);
    expect(outline(pageChangeSegments(page("Same", "Gone", "Same"), page("Same", "Same")))).toEqual([
      "= 1",
      "- Gone",
      "= 1",
    ]);
  });

  it("splits Chinese text without spaces by block", () => {
    const before = page("## 計畫", "今天天氣很好，我們出去走走。", "明天見。");
    const after = page("## 計畫", "今天天氣不好，我們待在家裡。", "明天見。");
    expect(outline(pageChangeSegments(before, after))).toEqual([
      "= 1",
      "- 今天天氣很好，我們出去走走。",
      "+ 今天天氣不好，我們待在家裡。",
      "= 1",
    ]);
  });

  it("notices an edit that only changes whitespace", () => {
    expect(outline(pageChangeSegments(page("Top", "one two"), page("Top", "one  two")))).toEqual([
      "= 1",
      "- one two",
      "+ one  two",
    ]);
    expect(outline(pageChangeSegments(page("Top", "- a\n- b"), page("Top", "- a\n  - b")))).toEqual([
      "= 1",
      "- - a\n- b",
      "+ - a\n  - b",
    ]);
    expect(outline(pageChangeSegments(page("Top", "Line", "End"), page("Top", "  Line", "End")))).toEqual([
      "= 1",
      "- Line",
      "+   Line",
      "= 1",
    ]);
    expect(outline(pageChangeSegments(page("Top", "Line", "End"), page("Top", "Line  ", "End")))).toEqual([
      "= 1",
      "- Line",
      "+ Line  ",
      "= 1",
    ]);
  });

  it("says only spacing changed for an edit the blocks miss, such as an extra blank line", () => {
    expect(outline(pageChangeSegments("A\n\nB", "A\n\n\nB"))).toEqual(["~ spacing"]);
  });

  it("counts a block of only whitespace that left or arrived as spacing, keeping the unchanged run whole", () => {
    expect(outline(pageChangeSegments(page("A", "B"), page("A", "\u00A0", "B")))).toEqual(["~ spacing"]);
    expect(outline(pageChangeSegments(page("A", "B", "C"), page("A", "\u00A0", "B", "D")))).toEqual(["= 2", "- C", "+ D"]);
  });

  it("leaves blocks of only whitespace out of the matching, so moving one changes only spacing", () => {
    expect(outline(pageChangeSegments(page("A", "B", "\u00A0"), page("A", "\u00A0", "B")))).toEqual(["~ spacing"]);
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
      "- [a]: x\nAA\n---",
      "+ [a]: x\n\nAA\n---",
    ]);
  });

  it("keeps many repeated paragraphs unchanged when only the ends change", () => {
    const middle = Array.from({ length: 499 }, () => "Same.");
    const segments = pageChangeSegments(page("First.", ...middle, "Last."), page("First!", ...middle, "Last!"));
    expect(segments.filter((s) => s.kind !== "unchanged")).toHaveLength(4);
    expect(segments.find((s) => s.kind === "unchanged")).toMatchObject({ count: 499 });
  });

  it("shows the whole page when nesting is too deep to parse", () => {
    expect(outline(pageChangeSegments(">".repeat(6000) + "a", "b"))).toEqual([
      "- " + ">".repeat(6000) + "a",
      "+ b",
    ]);
  });

  it("still slices a page that starts with a byte order mark", () => {
    expect(outline(pageChangeSegments("\uFEFFPrice 1", "\uFEFFPrice 2"))).toEqual([
      "- Price 1",
      "+ Price 2",
    ]);
    expect(outline(pageChangeSegments(page("\uFEFF# Prices", "Price 1"), page("\uFEFF# Prices", "Price 2")))).toEqual([
      "= 1",
      "- Price 1",
      "+ Price 2",
    ]);
    expect(outline(pageChangeSegments("\uFEFF\uFEFFPrice 1", "\uFEFF\uFEFFPrice 2"))).toEqual([
      "- Price 1",
      "+ Price 2",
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
      "- Paragraph 0 says something.",
      "+ A new first paragraph.",
      "= 699",
      "+ Paragraph 10 says something.",
      "= 2300",
      "- Paragraph 3000 says something.",
      "+ A new middle paragraph.",
      "= 2998",
      "- Paragraph 5999 says something.",
      "+ A new last paragraph.",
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
    expect(segments[0]).toEqual({ kind: "removed", block: { source: "left", type: "paragraph" } });
    expect(segments.filter((segment) => segment.kind === "unchanged").length).toBeGreaterThan(0);
  });

  it("shows the whole page past 2000 removed and added blocks, and blocks up to it", () => {
    const side = (prefix: string, count: number) => Array.from({ length: count }, (_, k) => `${prefix} ${k}`);
    const past = pageChangeSegments(page(...side("Old", 1001)), page(...side("New", 1000)));
    expect(outline(past)).toEqual([
      `- ${page(...side("Old", 1001))}`,
      `+ ${page(...side("New", 1000))}`,
    ]);
    const at = pageChangeSegments(page(...side("Old", 1000)), page(...side("New", 1000)));
    expect(at).toHaveLength(2000);
    expect(versions(at)).toEqual({ before: side("Old", 1000), after: side("New", 1000) });
  });
});

// The app runs on macOS 11 and up, whose WebKit can be older than Safari 16.4: a lookbehind
// there is a SyntaxError that breaks the whole page view. Named groups are kept out too.
describe("change view regexes on older WebKit", () => {
  for (const file of ["app/ui/lib/pageChangeBlocks.ts", "app/ui/components/memory/page/PageChangeView.tsx", "app/ui/lib/wordDiff.ts"]) {
    it(`uses no lookbehind or named group in ${file}`, () => {
      expect(fs.readFileSync(path.resolve(process.cwd(), file), "utf8")).not.toContain("(?<");
    });
  }
});

describe("unusualRuns on a long row of emoji", () => {
  it("keeps 64,000 family emoji whole and stays fast", () => {
    const text = "👨\u200D👩\u200D👧".repeat(64000);
    const start = performance.now();
    const parts = unusualRuns(text);
    expect(performance.now() - start).toBeLessThan(500);
    expect(parts).toEqual([text]);
  });
});
