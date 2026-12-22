// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it } from "vitest";
import {
  LAST_LOOKED_STORAGE_PREFIX,
  markActivityShown,
  markPageShown,
  newestUnseenChange,
  readLastLooked,
  type LastLooked,
} from "./lastLooked";

const key = `${LAST_LOOKED_STORAGE_PREFIX}private`;

function record(pages: LastLooked["pages"] = [], activity: LastLooked["activity"] = []): LastLooked {
  return { version: 1, pages, activity };
}

describe("last looked persistence", () => {
  beforeEach(() => localStorage.clear());

  it("keeps page versions and Activity identities independent by side", () => {
    markPageShown("private", "page-a", 4);
    markActivityShown("private", [["event", 9], ["page", "page-a", 4]]);
    markPageShown("team:one", "page-b", 2);
    markActivityShown("private", [["event", 10]]);

    expect(readLastLooked("private")).toEqual(record(
      [["page-a", 4]],
      [["event", 10], ["event", 9], ["page", "page-a", 4]],
    ));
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
    localStorage.setItem(key, JSON.stringify(record([["page", 5], ["other", 2]], [["event", 9]])));
    markActivityShown("private", [["event", 10]]);
    markPageShown("private", "page", stale.pages[0]![1]);
    expect(readLastLooked("private")).toEqual(record([["page", 5], ["other", 2]], [["event", 10], ["event", 9]]));
  });

  it("moves updated page and Activity identities to the front and enforces each bound", () => {
    for (let i = 0; i < 51; i += 1) markPageShown("private", `p${i}`, i);
    markPageShown("private", "p1", 90);
    markActivityShown("private", Array.from({ length: 201 }, (_, i) => ["event", 200 - i] as const));
    markActivityShown("private", [["event", 3]]);

    const seen = readLastLooked("private");
    expect(seen.pages).toHaveLength(50);
    expect(seen.pages[0]).toEqual(["p1", 90]);
    expect(seen.pages.some(([id]) => id === "p0")).toBe(false);
    expect(seen.activity).toHaveLength(200);
    expect(seen.activity[0]).toEqual(["event", 3]);
    expect(seen.activity).not.toContainEqual(["event", 0]);
  });

  it("rejects a corrupt or oversized record as a whole", () => {
    for (const raw of [
      "{not-json",
      JSON.stringify({ version: 1, pages: [["p", 1], ["p", 2]], activity: [] }),
      JSON.stringify({ version: 1, pages: [], activity: [["event", 1], ["event", "bad"]] }),
      JSON.stringify({ version: 1, pages: [], activity: [["event", -1]] }),
      JSON.stringify({ version: 1, pages: Array.from({ length: 51 }, (_, i) => [`p${i}`, 1]), activity: [] }),
      " ".repeat(65 * 1024),
    ]) {
      localStorage.setItem(key, raw);
      expect(readLastLooked("private")).toEqual(record());
      markPageShown("private", "fresh", 1);
      expect(readLastLooked("private")).toEqual(record([["fresh", 1]]));
    }
  });

  it("does not write invalid page versions or partial invalid Activity batches", () => {
    markPageShown("private", "page", -1);
    markActivityShown("private", [["event", 1], ["event", Number.NaN]] as never);
    markActivityShown("private", [["event", -1]]);

    expect(readLastLooked("private")).toEqual(record());
  });

  it("deduplicates repeated identities in one Activity batch", () => {
    markActivityShown("private", [["event", 7], ["event", 7], ["page", "p", 3], ["page", "p", 3]]);

    expect(readLastLooked("private")).toEqual(record([], [["event", 7], ["page", "p", 3]]));
  });
});


describe("newest unseen page change", () => {
  const context = { t: ((key: string) => key) as never };
  const ai = { version: 3, edited_by: "ai:claude" };

  it("treats an in-app edit as having seen earlier changes", () => {
    expect(newestUnseenChange([{ version: 4, edited_by: "manual_edit" }, ai], null, context)).toBeNull();
  });

  it("does not treat a file edit as having seen earlier changes", () => {
    expect(newestUnseenChange([{ version: 4, edited_by: "fs_edit" }, ai], null, context)).toEqual(ai);
  });

  it("returns the newest unseen change even if an older app edit was seen", () => {
    const newer = { version: 5, edited_by: "shared_person:ben2" };
    expect(newestUnseenChange([newer, { version: 4, edited_by: "manual_edit" }, ai], null, context)).toEqual(newer);
  });

  it("excludes the last shown version", () => {
    expect(newestUnseenChange([ai], 3, context)).toBeNull();
  });
});
