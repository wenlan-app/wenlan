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

/** Forgets every page's record, for the next person in this browser. */
export function forgetPagesShown(): void {
  try {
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
