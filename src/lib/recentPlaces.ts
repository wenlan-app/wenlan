// SPDX-License-Identifier: AGPL-3.0-only
import { RECENT_PAGES_CHANGED_EVENT } from "./recentPages";
import { exampleWikiActive } from "./exampleWiki/mode";

/** The skills and rules the person opened on the Skills and Rules lists.
 *  They are not pages, so the page history never sees them; Recent reads
 *  both histories (with the Spaces one) as one list. */
export const RECENT_PLACES_STORAGE_KEY = "wenlan:recent-places:v1";
/** Fired on `window` when Recent asks a list to open one of its tiles. */
export const OPEN_RECENT_PLACE_EVENT = "wenlan:open-recent-place";

export type RecentPlaceKind = "skill" | "rule";

export type RecentPlaceEntry = {
  readonly kind: RecentPlaceKind;
  readonly id: string;
  readonly title: string;
  readonly visitedAt: number;
};

export type RecentPlacesStorage = {
  readonly getItem: (key: string) => string | null;
  readonly setItem: (key: string, value: string) => void;
};

export type RecentPlacesRuntime = {
  readonly storage?: RecentPlacesStorage | null;
  readonly now?: number;
};

const HISTORY_VERSION = 1;
const HISTORY_LIMIT = 50;
const VISIT_TTL_MS = 30 * 86_400_000;

function resolveStorage(runtime?: RecentPlacesRuntime): RecentPlacesStorage | null {
  if (runtime?.storage !== undefined) return runtime.storage;
  try {
    return globalThis.localStorage;
  } catch {
    return null;
  }
}

function parseEntry(value: unknown): RecentPlaceEntry | null {
  if (typeof value !== "object" || value === null) return null;
  const { kind, id, title, visitedAt } = value as Record<string, unknown>;
  if (kind !== "skill" && kind !== "rule") return null;
  if (typeof id !== "string" || !id || typeof title !== "string" || !title || typeof visitedAt !== "number") return null;
  return { kind, id, title, visitedAt };
}

/** The places opened lately, newest first; a broken or old store reads as empty. */
export function readRecentPlaces(runtime?: RecentPlacesRuntime): readonly RecentPlaceEntry[] {
  const storage = resolveStorage(runtime);
  if (storage === null) return [];
  const now = runtime?.now ?? Date.now();
  try {
    const raw = storage.getItem(RECENT_PLACES_STORAGE_KEY);
    if (raw === null) return [];
    const value = JSON.parse(raw) as { version?: unknown; entries?: unknown };
    if (value?.version !== HISTORY_VERSION || !Array.isArray(value.entries)) return [];
    const entries = value.entries.map(parseEntry);
    if (entries.some((entry) => entry === null)) return [];
    return (entries as RecentPlaceEntry[])
      .filter((entry) => Number.isFinite(entry.visitedAt) && entry.visitedAt <= now && now - entry.visitedAt < VISIT_TTL_MS)
      .sort((left, right) => right.visitedAt - left.visitedAt);
  } catch {
    return [];
  }
}

function sameEntry(left: Pick<RecentPlaceEntry, "kind" | "id">, right: Pick<RecentPlaceEntry, "kind" | "id">): boolean {
  return left.kind === right.kind && left.id === right.id;
}

function writePlaces(entries: readonly RecentPlaceEntry[], runtime?: RecentPlacesRuntime): void {
  const storage = resolveStorage(runtime);
  if (storage === null) return;
  try {
    storage.setItem(RECENT_PLACES_STORAGE_KEY, JSON.stringify({ version: HISTORY_VERSION, entries: entries.slice(0, HISTORY_LIMIT) }));
  } catch {
    return;
  }
  if (runtime?.storage === undefined && typeof window !== "undefined") {
    window.dispatchEvent(new Event(RECENT_PAGES_CHANGED_EVENT));
  }
}

/** Remember that the person opened a skill or a rule. */
export function recordRecentPlace(place: Pick<RecentPlaceEntry, "kind" | "id" | "title">, runtime?: RecentPlacesRuntime): void {
  // The example wiki's skills and rules are not the person's to come back to.
  if (!place.id || !place.title || exampleWikiActive()) return;
  const now = runtime?.now ?? Date.now();
  const rest = readRecentPlaces(runtime).filter((entry) => !sameEntry(entry, place));
  writePlaces([{ kind: place.kind, id: place.id, title: place.title, visitedAt: now }, ...rest], runtime);
}

/** Drop a place that no longer exists. */
export function forgetRecentPlace(place: Pick<RecentPlaceEntry, "kind" | "id">, runtime?: RecentPlacesRuntime): void {
  const entries = readRecentPlaces(runtime);
  if (!entries.some((entry) => sameEntry(entry, place))) return;
  writePlaces(entries.filter((entry) => !sameEntry(entry, place)), runtime);
}

/** A request older than this was for a list that never showed (it failed
 *  to load); it must not open a tile on some later, unrelated visit. */
const REQUEST_TTL_MS = 10_000;
let pending: { kind: RecentPlaceKind; id: string; at: number } | null = null;

/** Ask the Skills or Rules list to open one tile: now if it is showing,
 *  else when it next shows. */
export function requestOpenRecentPlace(place: Pick<RecentPlaceEntry, "kind" | "id">): void {
  pending = { kind: place.kind, id: place.id, at: Date.now() };
  if (typeof window !== "undefined") window.dispatchEvent(new Event(OPEN_RECENT_PLACE_EVENT));
}

/** The tile Recent asked this list to open, once. */
export function takeRequestedPlace(kind: RecentPlaceKind): string | null {
  if (pending?.kind !== kind) return null;
  const { id, at } = pending;
  pending = null;
  return Date.now() - at <= REQUEST_TTL_MS ? id : null;
}
