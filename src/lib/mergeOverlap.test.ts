// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import type { TFunction } from "i18next";
import { mergeReasonText, overlapPercent } from "./mergeOverlap";

const t = ((key: string, o: Record<string, number>) =>
  key === "review.mergeReason" ? `${o.count} shared · ${o.percent}% overlap` : `${o.count} shared`) as unknown as TFunction;

describe("mergeReasonText", () => {
  it("shows an overlap figure only when it is a real one", () => {
    expect(mergeReasonText(t, 3, 0.4)).toBe("3 shared · 40% overlap");
    expect(mergeReasonText(t, 3, 0)).toBe("3 shared");
    expect(mergeReasonText(t, 3, undefined)).toBe("3 shared");
    expect(mergeReasonText(t, 0, 0)).toBe("");
    expect(overlapPercent(Number.NaN)).toBeNull();
    expect(overlapPercent(0.004)).toBeNull();
  });
});
