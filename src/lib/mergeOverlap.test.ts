// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import type { TFunction } from "i18next";
import { createInstance } from "i18next";
import { initializeI18n } from "../i18n";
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

describe("mergeReasonText in English", () => {
  it("says 1 shared source, not sources", async () => {
    const instance = createInstance();
    await initializeI18n(instance, { storage: window.localStorage, systemLanguages: ["en-US"] });
    expect(mergeReasonText(instance.t, 1, 0)).toBe("1 shared source");
    expect(mergeReasonText(instance.t, 1, 0.4)).toBe("1 shared source · 40% overlap");
    expect(mergeReasonText(instance.t, 2, 0)).toBe("2 shared sources");
  });
});
