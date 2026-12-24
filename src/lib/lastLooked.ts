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
// The saves first shown during this visit, which stay new until the next one.
const VISIT_SAVES_KEY = `${LAST_LOOKED_STORAGE_PREFIX}activity-visit-saves`;
/** The newest read shown, kept apart so a read never counts a change as seen, nor a change a read. */
export const READS_SEEN = "activity-read-id";
const VISIT_READS_KEY = `${LAST_LOOKED_STORAGE_PREFIX}activity-visit-reads`;

function startReadsVisit(): number | undefined {
  let seen = pageLastShown("private", READS_SEEN);
  try {
    const key = pageKey("private", READS_SEEN);
    if (globalThis.localStorage.getItem(key) === null) {
      // Before reads had a record of their own, the one record took reads in
      // too. Kept even when empty, so a later record of changes is never taken for reads.
      seen = pageLastShown("private", "activity-id");
      globalThis.localStorage.setItem(key, String(seen ?? ""));
    }
    globalThis.sessionStorage.setItem(VISIT_READS_KEY, String(seen ?? ""));
  } catch {
    // Storage blocked: every opening starts its own visit.
  }
  return seen;
}

/** Starts a new visit: what has been seen by now is no longer new. */
export function moveActivityVisit(): number | undefined {
  const seen = pageLastShown("private", "activity-id");
  try {
    globalThis.sessionStorage.removeItem(VISIT_SAVES_KEY);
    globalThis.sessionStorage.setItem(VISIT_KEY, String(seen ?? ""));
  } catch {
    // Storage blocked: every opening starts its own visit.
  }
  startReadsVisit();
  return seen;
}

/**
 * The start of the tab's visit, for changes or for `reads`, beginning one if
 * none is under way. Undefined: none was ever recorded.
 */
export function activityVisitStart(reads = false): number | undefined {
  try {
    const kept = globalThis.sessionStorage.getItem(reads ? VISIT_READS_KEY : VISIT_KEY);
    if (kept !== null) return kept === "" ? undefined : Number(kept);
  } catch {
    // Storage blocked: nothing was kept.
  }
  // A visit begun before reads had a start of their own keeps its changes' start.
  return reads ? startReadsVisit() : moveActivityVisit();
}

function visitSaves(): string[] {
  try {
    return globalThis.sessionStorage.getItem(VISIT_SAVES_KEY)?.split("\n") ?? [];
  } catch {
    return [];
  }
}

/**
 * Whether a save (`page:version`) is new to this visit. A save has no growing
 * number to compare, so each is marked when first shown. None is new until
 * saves were listed once, or the first list would be new from end to end.
 */
export function isNewSave(id: string): boolean {
  return visitSaves().includes(id)
    || (pageLastShown("private", "activity-saves") !== undefined && pageLastShown("private", id) === undefined);
}

/** Records the saves now on screen as seen. */
export function markSavesShown(ids: string[]): void {
  const fresh = new Set([...visitSaves(), ...ids.filter(isNewSave)]);
  try {
    globalThis.sessionStorage.setItem(VISIT_SAVES_KEY, [...fresh].join("\n"));
  } catch {
    // Storage blocked: nothing is kept.
  }
  for (const id of [...ids, "activity-saves"]) {
    if (pageLastShown("private", id) === undefined) markPageShown("private", id, 0);
  }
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
    globalThis.sessionStorage.removeItem(VISIT_SAVES_KEY);
    globalThis.sessionStorage.removeItem(VISIT_READS_KEY);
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
