// SPDX-License-Identifier: AGPL-3.0-only
import { useSyncExternalStore } from "react";
import type { FixNowSettings } from "../editor/fixNow";

/**
 * Fix now, per page, outside the page view: leaving for another section
 * unmounts the page, and a running fix still ends here, so coming back shows
 * how it ended. Kept in memory only.
 */
export interface FixNowEntry {
  readonly phase: FixNowSettings["phase"];
  /** The stretch and the exact editor text it was selected in. */
  readonly pinned: { readonly from: number; readonly to: number; readonly text: string } | null;
  readonly error: string | null;
  readonly draft: string;
  /** A notice still to show: it waits while the page is not shown. */
  readonly notice?: "changed" | "lost" | "undoChanged" | null;
  readonly done: {
    readonly from: number;
    readonly to: number;
    readonly before: string;
    readonly content: string;
    readonly fromVersion: number;
    readonly version: number;
  } | null;
}

const entries = new Map<string, FixNowEntry>();
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function fixNowEntry(id: string): FixNowEntry | null {
  return entries.get(id) ?? null;
}

export function setFixNowEntry(
  id: string,
  next: FixNowEntry | null | ((entry: FixNowEntry | null) => FixNowEntry | null),
): void {
  const current = entries.get(id) ?? null;
  const value = typeof next === "function" ? next(current) : next;
  if (value === current) return;
  if (value) entries.set(id, value);
  else entries.delete(id);
  for (const listener of listeners) listener();
}

export function useFixNowEntry(id: string | null): FixNowEntry | null {
  return useSyncExternalStore(subscribe, () => (id ? entries.get(id) ?? null : null));
}

/** For tests: forget every page's fix. */
export function clearFixNowEntries(): void {
  entries.clear();
  for (const listener of listeners) listener();
}
