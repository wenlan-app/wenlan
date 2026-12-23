// SPDX-License-Identifier: AGPL-3.0-only

import { resolveWriter, type WriterContext } from "../components/memory/sharing/writer";

export const LAST_LOOKED_STORAGE_PREFIX = "wenlan:last-looked:v1:";

const RECORD_VERSION = 1 as const;
const PAGE_LIMIT = 50;
const ACTIVITY_LIMIT = 200;
const MAX_RECORD_LENGTH = 64 * 1024;

export type SeenId = readonly ["page", string, number] | readonly ["event", number];

export type LastLooked = {
  readonly version: typeof RECORD_VERSION;
  /** Newest shown page version first. */
  readonly pages: readonly (readonly [string, number])[];
  /** Newest shown Activity identity first. */
  readonly activity: readonly SeenId[];
};

type LastLookedStorage = Pick<globalThis.Storage, "getItem" | "setItem">;

const EMPTY: LastLooked = { version: RECORD_VERSION, pages: [], activity: [] };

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

function validSeenId(value: unknown): value is SeenId {
  if (!Array.isArray(value)) return false;
  if (value[0] === "page") {
    return value.length === 3 && validPage([value[1], value[2]]);
  }
  return value[0] === "event"
    && value.length === 2
    && Number.isSafeInteger(value[1])
    && (value[1] as number) >= 0;
}

function parse(raw: string | null): LastLooked {
  if (raw === null || raw.length > MAX_RECORD_LENGTH) return EMPTY;
  try {
    const value: unknown = JSON.parse(raw);
    if (!isRecord(value) || value.version !== RECORD_VERSION) return EMPTY;
    const keys = Object.keys(value);
    if (keys.length !== 3 || !keys.includes("version") || !keys.includes("pages") || !keys.includes("activity")) return EMPTY;
    if (!Array.isArray(value.pages) || value.pages.length > PAGE_LIMIT) return EMPTY;
    if (!Array.isArray(value.activity) || value.activity.length > ACTIVITY_LIMIT) return EMPTY;
    const pages = value.pages;
    const activity = value.activity;
    if (!pages.every(validPage) || !activity.every(validSeenId)) return EMPTY;
    const pageKeys = new Set<string>();
    for (const [id] of pages) {
      const key = id;
      if (pageKeys.has(key)) return EMPTY;
      pageKeys.add(key);
    }
    const activityKeys = new Set(activity.map((id) => JSON.stringify(id)));
    if (activityKeys.size !== activity.length) return EMPTY;
    return { version: RECORD_VERSION, pages, activity };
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

export function markActivityShown(side: string, ids: readonly SeenId[]): void {
  if (ids.length === 0 || !ids.every(validSeenId)) return;
  const valid: SeenId[] = [];
  const seen = new Set<string>();
  for (const id of ids) {
    const key = JSON.stringify(id);
    if (!seen.has(key)) valid.push(id);
    seen.add(key);
  }
  write(side, (current) => {
    const keyOf = (id: SeenId) => JSON.stringify(id);
    const incoming = new Set(valid.map(keyOf));
    return {
      ...current,
      activity: [...valid, ...current.activity.filter((id) => !incoming.has(keyOf(id)))].slice(0, ACTIVITY_LIMIT),
    };
  });
}

/** Entries must be newest first. A person's app edit also counts as a look. */
export function newestUnseenChange<T extends { version: number; edited_by?: string | null }>(
  entries: readonly T[], lastShown: number | null, context: WriterContext,
): T | null {
  for (const entry of entries) {
    if (lastShown !== null && entry.version <= lastShown) return null;
    const writer = resolveWriter(entry, context);
    if (writer.kind !== "you") return entry;
    if (writer.via === "app") return null;
  }
  return null;
}
