// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { mergeEdits } from "./mergeDraft";

const base = "One.\n\nTwo.\n\nThree.\n\nFour.";
const merge = (theirs: string, mine: string, from = base) => {
  const edits = mergeEdits(from, theirs, mine);
  return edits && [...edits].reverse().reduce((text, { from: at, to, insert }) => text.slice(0, at) + insert + text.slice(to), mine);
};

describe("mergeEdits", () => {
  it("asks when removing the last line break meets an appended item", () => {
    expect.soft(merge("- a", "- a\n- b\n", "- a\n")).toBeNull();
    expect.soft(merge("- a\n- b\n", "- a", "- a\n")).toBeNull();
  });

  it("asks when both edits add the same item beside a replacement", () => {
    expect.soft(merge("- A\n- b\n", "- a\n- b\n", "- a\n")).toBeNull();
    expect.soft(merge("- a\n- b\n", "- A\n- b\n", "- a\n")).toBeNull();
  });

  it("asks when a list continuation and the next item both change", () => {
    const list = "- a\n  note\n- b\n";
    expect.soft(merge("- a\n  changed\n- b\n", "- a\n  note\n- B\n", list)).toBeNull();
    expect.soft(merge("- a\n  note\n- B\n", "- a\n  changed\n- b\n", list)).toBeNull();
  });

  it("keeps both when different paragraphs changed, whichever comes first", () => {
    expect(merge("One.\n\nTwo.\n\nThree, theirs.\n\nFour.", "One, mine.\n\nNew mine.\n\nTwo.\n\nThree.\n\nFour."))
      .toBe("One, mine.\n\nNew mine.\n\nTwo.\n\nThree, theirs.\n\nFour.");
    expect(merge("Zero.\n\nOne.\n\nThree.\n\nFour.", "One.\n\nTwo.\n\nThree.\n\nFour, mine."))
      .toBe("Zero.\n\nOne.\n\nThree.\n\nFour, mine.");
    expect(merge(`${base}\n\nFive, theirs.`, "One, mine.\n\nTwo.\n\nThree.\n\nFour."))
      .toBe("One, mine.\n\nTwo.\n\nThree.\n\nFour.\n\nFive, theirs.");
  });

  it("gives back exactly the other text when nothing was typed", () => {
    const theirs = "Zero.\n\nTwo.\n\nThree!\n\nFour.\n";
    expect(merge(theirs, base)).toBe(theirs);
  });

  it("never mixes one paragraph, quote or code block from both, however many lines it has", () => {
    const trip = "The trip is on Monday,\nwith the whole team,\nand we leave at nine.";
    expect(merge(trip.replace("on Monday", "off"), trip.replace("nine", "ten"), trip)).toBeNull();
    const code = "Intro.\n\n```\na = 1\n\nb = 2\n\nc = 3\n```\n\nEnd.";
    expect(merge(code.replace("a = 1", "a = 9"), code.replace("c = 3", "c = 9"), code)).toBeNull();
    expect(merge(code.replace("a = 1", "a = 9"), code.replace("End.", "The end."), code))
      .toBe(code.replace("a = 1", "a = 9").replace("End.", "The end."));
  });

  it("takes a code block to its own end, past a line that only looks like one", () => {
    const code = "```\na = 1\n\n```js\n\nb = 2\n```\n\nEnd.";
    expect(merge(code.replace("a = 1", "a = 9"), code.replace("b = 2", "b = 9"), code)).toBeNull();
  });

  it("keeps both in separate items of one list", () => {
    const list = "- a\n- b\n  more b\n- c\n- d";
    expect(merge(list.replace("- a", "- a, theirs"), list.replace("- d", "- d, mine"), list)).toBe("- a, theirs\n- b\n  more b\n- c\n- d, mine");
    expect(merge(list.replace("- b", "- b, theirs"), list.replace("more b", "more b, mine"), list)).toBeNull();
  });

  it("UX-SAVE-1 asks about lines added on both sides of one paragraph", () => {
    const middle = "Middle.\n";
    const above = "Above.\n" + middle;
    const below = middle + "Below.\n";
    expect(mergeEdits(middle, above, below)).toBeNull();
    expect(merge(below, above, middle)).toBeNull();
    expect(merge("Above.\n\n" + middle, middle + "\nBelow.\n", middle)).toBe("Above.\n\nMiddle.\n\nBelow.\n");
    expect(merge("- a\n- b\n", "- b\n- c\n", "- b\n")).toBe("- a\n- b\n- c\n");
  });

  it("asks when replacing both blank lines joins one paragraph", () => {
    const plan = "# Plan\n\nMiddle.\n\n# Next\n";
    expect(merge(plan.replace("\n\n", "\nAbove\n"), plan.replace(".\n\n", ".\nBelow\n"), plan)).toBeNull();
  });

  it("joins separate pieces beside the same line", () => {
    expect.soft(merge("Above.\n\nMiddle.\n", "Middle.\nBelow.\n", "Middle.\n")).toBe("Above.\n\nMiddle.\nBelow.\n");
    expect.soft(merge("- a\n- b\n", "- b\n  more b\n", "- b\n")).toBe("- a\n- b\n  more b\n");
  });

  it("UX-SAVE-1 asks when a line that appears twice leaves open where a change belongs", () => {
    const prices = "## Tea\n\n$10\n\n## Coffee\n\n$10\n";
    // Coffee went, and its price changed meanwhile: $12 must not land under Tea.
    expect.soft(merge("## Tea\n\n$10\n", "## Tea\n\n$10\n\n## Coffee\n\n$12\n", prices)).toBeNull();
    expect.soft(merge("## Tea\n\n$10\n\n## Coffee\n\n$12\n", "## Tea\n\n$10\n", prices)).toBeNull();
    const twice = "- call\n- pay\n- call\n";
    expect.soft(merge("- call\n", "- call\n- pay\n- call Ana\n", twice)).toBeNull();
    // A third $10 came in, and one of the two became $12: before or after it?
    expect.soft(merge("$10\n\n$10\n\n$10\n\nEnd.\n", "$10\n\n$12\n\nEnd.\n", "$10\n\n$10\n\nEnd.\n")).toBeNull();
    // Nothing is open when both readings give the same text.
    expect.soft(merge(prices.replace("## Tea", "## Green tea"), prices.replace(/\$10\n$/, "$12\n"), prices))
      .toBe("## Green tea\n\n$10\n\n## Coffee\n\n$12\n");
    expect.soft(merge(prices.replace("## Coffee", "Hot.\n\n## Coffee"), prices.replace(/\$10\n$/, "$12\n"), prices))
      .toBe("## Tea\n\n$10\n\nHot.\n\n## Coffee\n\n$12\n");
  });

  it("UX-SAVE-1 does not take the blank lines between paragraphs for repeated lines", () => {
    expect.soft(merge("p0\n\nT\n\np1\n\np2\n", "M\n\np1\n\np2\n", "p0\n\np1\n\np2\n")).toBe("M\n\nT\n\np1\n\np2\n");
  });

  it("UX-SAVE-1 asks when two changes would meet in one code block", () => {
    const open = "Intro.\n\nMiddle.\n\nEnd.\n";
    // Theirs opens a block above, drops what stood between, and ours lands inside it.
    expect.soft(merge("Intro.\n\n```\na = 1\n\nEnd.\n", "Intro.\n\nMiddle.\n\nEnd.\n\nb = 2\n", open)).toBeNull();
    const indented = "Run this\n\n    a = 1\n\n    b = 2\n\nDone.\n";
    expect.soft(merge(indented.replace("a = 1", "a = 9"), indented.replace("b = 2", "b = 9"), indented)).toBeNull();
    expect.soft(merge(indented.replace("a = 1", "a = 9"), indented.replace("Done.", "All done."), indented))
      .toBe("Run this\n\n    a = 9\n\n    b = 2\n\nAll done.\n");
    for (const opener of ["## Run\n", "Intro.\n\n* * *\n\n"]) {
      const block = `${opener}    a = 1\n\n    b = 2\n`;
      expect.soft(merge(block.replace("a = 1", "a = 9"), block.replace("b = 2", "b = 9"), block)).toBeNull();
    }
    // Indented text of a list item is not code.
    const list = "- a\n\n    one\n\n    two\n";
    expect.soft(merge(list.replace("one", "one, theirs"), list.replace("two", "two, mine"), list))
      .toBe("- a\n\n    one, theirs\n\n    two, mine\n");
  });

  it("leaves the choice to the person when both touched one paragraph or its neighbour line", () => {
    expect(merge("One.\n\nTwo, theirs.\n\nThree.\n\nFour.", "One.\n\nTwo, mine.\n\nThree.\n\nFour.")).toBeNull();
    expect(merge("- a\n- b theirs\n- c", "- a mine\n- b\n- c", "- a\n- b\n- c")).toBeNull();
    expect(merge(`${base}\n\nTheirs.`, `${base} mine`)).toBeNull();
    expect(merge("One.\n\nFour.", "One.\n\nTwo.\n\nThree, mine.\n\nFour.")).toBeNull();
  });
});
