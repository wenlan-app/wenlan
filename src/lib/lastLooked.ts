// SPDX-License-Identifier: AGPL-3.0-only

export const LAST_LOOKED_STORAGE_PREFIX = "wenlan:last-looked:v1:";

// One small value per side and page, so no number of other pages pushes a visit out.
const pageKey = (side: string, id: string) => `${LAST_LOOKED_STORAGE_PREFIX}${side}\n${id}`;

/** The version of a page that `side` last showed, if it ever did. */
export function pageLastShown(side: string, id: string): number | undefined {
  try {
    const version = Number(globalThis.localStorage.getItem(pageKey(side, id)) || NaN);
    return Number.isSafeInteger(version) && version >= 0 ? version : undefined;
  } catch {
    return undefined;
  }
}

const listeners = new Set<() => void>();

/** Calls `listener` after any record changes, here or in another tab, so what shows it follows the store. */
export function subscribeLastLooked(listener: () => void): () => void {
  listeners.add(listener);
  // A null key is the whole store being cleared.
  const elsewhere = (event: StorageEvent) => {
    if (event.key === null || event.key.startsWith(LAST_LOOKED_STORAGE_PREFIX)) listener();
  };
  window.addEventListener("storage", elsewhere);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", elsewhere);
  };
}

export function markPageShown(side: string, id: string, version: number): void {
  if (id.length === 0 || !Number.isSafeInteger(version) || version < 0) return;
  try {
    globalThis.localStorage.setItem(pageKey(side, id), String(Math.max(version, pageLastShown(side, id) ?? 0)));
    listeners.forEach((listener) => listener());
  } catch {
    // Storage is a convenience; the viewed content remains usable without it.
  }
}

// Where this visit to private Activity starts: the newest event seen when it
// began. Kept per tab, so Back, refresh and links show the same things as new.
const VISIT_KEY = `${LAST_LOOKED_STORAGE_PREFIX}activity-visit`;

/** Starts a new visit: what has been seen by now is no longer new. */
export function moveActivityVisit(): number | undefined {
  const seen = pageLastShown("private", "activity-id");
  try {
    globalThis.sessionStorage.setItem(VISIT_KEY, String(seen ?? ""));
  } catch {
    // Storage blocked: every opening starts its own visit.
  }
  return seen;
}

/** The start of the tab's visit, beginning one if none is under way. Undefined: none was ever recorded. */
export function activityVisitStart(): number | undefined {
  try {
    const kept = globalThis.sessionStorage.getItem(VISIT_KEY);
    if (kept !== null) return kept === "" ? undefined : Number(kept);
  } catch {
    // Storage blocked: nothing was kept.
  }
  return moveActivityVisit();
}

/**
 * A newest Activity event below the seen mark means the library was reset or
 * swapped: forgets the mark and the tab's visit, and answers true. `seen` is
 * the mark as it was before that list was asked for.
 */
export function forgetActivitySeenAbove(newest: number, seen: number): boolean {
  if (newest >= seen) return false;
  try {
    globalThis.localStorage.removeItem(pageKey("private", "activity-id"));
    globalThis.sessionStorage.removeItem(VISIT_KEY);
    listeners.forEach((listener) => listener());
  } catch {
    // Storage blocked: nothing was kept.
  }
  return true;
}

/** Forgets every page's record, for the next person in this browser. */
export function forgetPagesShown(): void {
  try {
    globalThis.sessionStorage.removeItem(VISIT_KEY);
    const storage = globalThis.localStorage;
    // Read every key first: removing one moves the others' places.
    const keys = Array.from({ length: storage.length }, (_, index) => storage.key(index));
    for (const key of keys) {
      if (key?.startsWith(LAST_LOOKED_STORAGE_PREFIX)) storage.removeItem(key);
    }
    listeners.forEach((listener) => listener());
  } catch {
    // Storage blocked: nothing was kept.
  }
}
