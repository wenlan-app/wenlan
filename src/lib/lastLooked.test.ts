// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it } from "vitest";
import { LAST_LOOKED_STORAGE_PREFIX, markPageShown, readLastLooked, type LastLooked } from "./lastLooked";

const key = `${LAST_LOOKED_STORAGE_PREFIX}private`;

function record(pages: LastLooked["pages"] = []): LastLooked {
  return { version: 1, pages };
}

describe("last looked persistence", () => {
  beforeEach(() => localStorage.clear());

  it("keeps page versions independent by side", () => {
    markPageShown("private", "page-a", 4);
    markPageShown("team:one", "page-b", 2);

    expect(readLastLooked("private")).toEqual(record([["page-a", 4]]));
    expect(readLastLooked("team:one")).toEqual(record([["page-b", 2]]));
    expect(localStorage.getItem(key)).not.toBeNull();
  });

  it("never moves a page's recorded version backwards", () => {
    markPageShown("private", "page", 4);
    markPageShown("private", "page", 2);
    expect(readLastLooked("private").pages).toEqual([["page", 4]]);
  });

  it("merges writes made by another tab after an earlier read", () => {
    markPageShown("private", "page", 3);
    const stale = readLastLooked("private");
    localStorage.setItem(key, JSON.stringify(record([["page", 5], ["other", 2]])));
    markPageShown("private", "page", stale.pages[0]![1]);
    expect(readLastLooked("private")).toEqual(record([["page", 5], ["other", 2]]));
  });

  it("moves an updated page to the front and keeps the newest fifty", () => {
    for (let i = 0; i < 51; i += 1) markPageShown("private", `p${i}`, i);
    markPageShown("private", "p1", 90);

    const seen = readLastLooked("private");
    expect(seen.pages).toHaveLength(50);
    expect(seen.pages[0]).toEqual(["p1", 90]);
    expect(seen.pages.some(([id]) => id === "p0")).toBe(false);
  });

  it("rejects a corrupt or oversized record as a whole", () => {
    for (const raw of [
      "{not-json",
      JSON.stringify({ version: 1, pages: [["p", 1], ["p", 2]] }),
      JSON.stringify({ version: 1, pages: [["p", -1]] }),
      JSON.stringify({ version: 1, pages: [], extra: [] }),
      JSON.stringify({ version: 1, pages: Array.from({ length: 51 }, (_, i) => [`p${i}`, 1]) }),
      " ".repeat(65 * 1024),
    ]) {
      localStorage.setItem(key, raw);
      expect(readLastLooked("private")).toEqual(record());
      markPageShown("private", "fresh", 1);
      expect(readLastLooked("private")).toEqual(record([["fresh", 1]]));
    }
  });

  it("does not write an invalid page version", () => {
    markPageShown("private", "page", -1);
    markPageShown("private", "page", Number.NaN);
    markPageShown("private", "", 1);
    expect(readLastLooked("private")).toEqual(record());
  });
});
