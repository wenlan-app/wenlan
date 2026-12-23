// SPDX-License-Identifier: AGPL-3.0-only

export const LAST_LOOKED_STORAGE_PREFIX = "wenlan:last-looked:v1:";

const RECORD_VERSION = 1 as const;
const PAGE_LIMIT = 50;
const MAX_RECORD_LENGTH = 64 * 1024;

export type LastLooked = {
  readonly version: typeof RECORD_VERSION;
  /** Newest shown page version first. */
  readonly pages: readonly (readonly [string, number])[];
};

type LastLookedStorage = Pick<globalThis.Storage, "getItem" | "setItem">;

const EMPTY: LastLooked = { version: RECORD_VERSION, pages: [] };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function validPage(value: unknown): value is readonly [string, number] {
  return Array.isArray(value)
    && value.length === 2
    && typeof value[0] === "string"
    && value[0].length > 0
    && Number.isSafeInteger(value[1])
    && (value[1] as number) >= 0;
}

function parse(raw: string | null): LastLooked {
  if (raw === null || raw.length > MAX_RECORD_LENGTH) return EMPTY;
  try {
    const value: unknown = JSON.parse(raw);
    if (!isRecord(value) || value.version !== RECORD_VERSION) return EMPTY;
    const keys = Object.keys(value);
    if (keys.length !== 2 || !keys.includes("version") || !keys.includes("pages")) return EMPTY;
    if (!Array.isArray(value.pages) || value.pages.length > PAGE_LIMIT) return EMPTY;
    const pages = value.pages;
    if (!pages.every(validPage)) return EMPTY;
    if (new Set(pages.map(([id]) => id)).size !== pages.length) return EMPTY;
    return { version: RECORD_VERSION, pages };
  } catch {
    return EMPTY;
  }
}

function sideKey(side: string): string {
  return LAST_LOOKED_STORAGE_PREFIX + side;
}

function storage(): LastLookedStorage | null {
  try {
    return globalThis.localStorage;
  } catch {
    return null;
  }
}

export function readLastLooked(side: string): LastLooked {
  const target = storage();
  if (target === null) return EMPTY;
  try {
    return parse(target.getItem(sideKey(side)));
  } catch {
    return EMPTY;
  }
}

/** The version of a page that `side` last showed, if it ever did. */
export function pageLastShown(side: string, id: string): number | undefined {
  return readLastLooked(side).pages.find(([seenId]) => seenId === id)?.[1];
}

const listeners = new Set<() => void>();

/** Calls `listener` after any record changes, so what shows it follows the store. */
export function subscribeLastLooked(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function write(side: string, update: (current: LastLooked) => LastLooked): void {
  const target = storage();
  if (target === null) return;
  const key = sideKey(side);
  try {
    const next = update(parse(target.getItem(key)));
    const raw = JSON.stringify(next);
    if (raw.length <= MAX_RECORD_LENGTH) {
      target.setItem(key, raw);
      listeners.forEach((listener) => listener());
    }
  } catch {
    // Storage is a convenience; the viewed content remains usable without it.
  }
}

export function markPageShown(side: string, id: string, version: number): void {
  if (id.length === 0 || !Number.isSafeInteger(version) || version < 0) return;
  write(side, (current) => {
    const previous = current.pages.find(([seenId]) => seenId === id)?.[1] ?? 0;
    const page: readonly [string, number] = [id, Math.max(version, previous)];
    return {
      ...current,
      pages: [page, ...current.pages.filter(([seenId]) => seenId !== id)].slice(0, PAGE_LIMIT),
    };
  });
}
