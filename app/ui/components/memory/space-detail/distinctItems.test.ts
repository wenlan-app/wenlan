// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { distinctItems } from "./SpaceBrief";

const lines = (...texts: string[]) => texts.map((line) => ({ line }));

describe("distinctItems", () => {
  it("drops an item that equals a whole summary sentence", () => {
    expect(distinctItems(lines("Tests pass.", "Docs next"), "Rules shipped. Tests pass.")).toEqual(lines("Docs next"));
  });

  it("drops an item that equals a whole line of the summary, listed or not", () => {
    expect(distinctItems(lines("Rye is dense", "Docs next"), "Wire the oven\nRye is dense")).toEqual(lines("Docs next"));
    expect(distinctItems(lines("Rye is dense.", "Docs next"), "- Wire the oven\n- Rye is dense")).toEqual(lines("Docs next"));
    expect(distinctItems(lines("Rye is dense", "Docs next"), "1. Wire the oven\n2. Rye is dense")).toEqual(lines("Docs next"));
    expect(distinctItems(lines("Compare rye vs. wheat", "他說「停。」"), "Compare rye vs. wheat\n他說「停。」")).toEqual([]);
  });

  it("keeps a short item that is only part of a summary sentence", () => {
    expect(distinctItems(lines("Tests"), "Rules shipped. Tests pass.")).toEqual(lines("Tests"));
  });

  it("folds identical items but keeps two that were both cut with an ellipsis", () => {
    expect(distinctItems(lines("Same", "same."), null)).toEqual(lines("Same"));
    expect(distinctItems(lines("Reworked the sync flow and…", "Reworked the sync flow and…"), null)).toHaveLength(2);
  });
});
