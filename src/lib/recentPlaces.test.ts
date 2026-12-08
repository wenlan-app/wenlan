// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it, vi } from "vitest";
import {
  OPEN_RECENT_PLACE_EVENT,
  RECENT_PLACES_STORAGE_KEY,
  readRecentPlaces,
  recordRecentPlace,
  requestOpenRecentPlace,
  takeRequestedPlace,
  type RecentPlacesStorage,
} from "./recentPlaces";
import { RECENT_PAGES_CHANGED_EVENT } from "./recentPages";

const NOW = 2_000_000_000_000;
const DAY_MS = 86_400_000;

function memoryStorage(initial: string | null = null): RecentPlacesStorage & { value: () => string | null } {
  let value = initial;
  return { getItem: () => value, setItem: (_key, next) => { value = next; }, value: () => value };
}

describe("recent skills and rules", () => {
  it("keeps the newest open first, once per skill or rule", () => {
    const storage = memoryStorage();
    recordRecentPlace({ kind: "skill", id: "release", title: "release" }, { storage, now: NOW - 3 });
    recordRecentPlace({ kind: "rule", id: "shared-Git", title: "Git" }, { storage, now: NOW - 2 });
    recordRecentPlace({ kind: "skill", id: "release", title: "release" }, { storage, now: NOW - 1 });
    // A rule and a skill may share a name; they are different places.
    recordRecentPlace({ kind: "rule", id: "release", title: "release" }, { storage, now: NOW });
    expect(readRecentPlaces({ storage, now: NOW }).map(({ kind, id }) => `${kind}:${id}`))
      .toEqual(["rule:release", "skill:release", "rule:shared-Git"]);
  });

  it("drops opens older than thirty days and reads a broken store as empty", () => {
    const storage = memoryStorage(JSON.stringify({ version: 1, entries: [
      { kind: "skill", id: "old", title: "old", visitedAt: NOW - 31 * DAY_MS },
      { kind: "skill", id: "new", title: "new", visitedAt: NOW - DAY_MS },
    ] }));
    expect(readRecentPlaces({ storage, now: NOW }).map(({ id }) => id)).toEqual(["new"]);
    expect(readRecentPlaces({ storage: memoryStorage("{not json"), now: NOW })).toEqual([]);
    expect(readRecentPlaces({ storage: memoryStorage(JSON.stringify({ version: 1, entries: [{ kind: "page", id: "x", title: "x", visitedAt: NOW }] })), now: NOW })).toEqual([]);
    expect(() => recordRecentPlace({ kind: "skill", id: "a", title: "a" }, { storage: { getItem: () => null, setItem: () => { throw new Error("full"); } }, now: NOW })).not.toThrow();
  });

  it("tells the left side when the history changes", () => {
    const heard = vi.fn();
    window.addEventListener(RECENT_PAGES_CHANGED_EVENT, heard);
    localStorage.removeItem(RECENT_PLACES_STORAGE_KEY);
    recordRecentPlace({ kind: "skill", id: "release", title: "release" });
    window.removeEventListener(RECENT_PAGES_CHANGED_EVENT, heard);
    expect(heard).toHaveBeenCalledTimes(1);
    expect(readRecentPlaces().map(({ id }) => id)).toEqual(["release"]);
    localStorage.removeItem(RECENT_PLACES_STORAGE_KEY);
  });

  it("hands a requested tile to its own list once", () => {
    const heard = vi.fn();
    window.addEventListener(OPEN_RECENT_PLACE_EVENT, heard);
    requestOpenRecentPlace({ kind: "rule", id: "shared-Git" });
    window.removeEventListener(OPEN_RECENT_PLACE_EVENT, heard);
    expect(heard).toHaveBeenCalledTimes(1);
    expect(takeRequestedPlace("skill")).toBeNull();
    expect(takeRequestedPlace("rule")).toBe("shared-Git");
    expect(takeRequestedPlace("rule")).toBeNull();
  });

  it("forgets a request whose list never showed, so it opens nothing on a later visit", () => {
    vi.useFakeTimers();
    try {
      requestOpenRecentPlace({ kind: "skill", id: "release" });
      vi.advanceTimersByTime(11_000);
      expect(takeRequestedPlace("skill")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
});
