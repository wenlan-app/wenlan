// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { mergeEdits } from "./mergeDraft";

const base = "One.\n\nTwo.\n\nThree.\n\nFour.";
const merge = (theirs: string, mine: string, from = base) => {
  const edits = mergeEdits(from, theirs, mine);
  return edits && [...edits].reverse().reduce((text, { from: at, to, insert }) => text.slice(0, at) + insert + text.slice(to), mine);
};

describe("mergeEdits", () => {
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

  it("leaves the choice to the person when both touched one paragraph or its neighbour line", () => {
    expect(merge("One.\n\nTwo, theirs.\n\nThree.\n\nFour.", "One.\n\nTwo, mine.\n\nThree.\n\nFour.")).toBeNull();
    expect(merge("- a\n- b theirs\n- c", "- a mine\n- b\n- c", "- a\n- b\n- c")).toBeNull();
    expect(merge(`${base}\n\nTheirs.`, `${base} mine`)).toBeNull();
    expect(merge("One.\n\nFour.", "One.\n\nTwo.\n\nThree, mine.\n\nFour.")).toBeNull();
  });
});
