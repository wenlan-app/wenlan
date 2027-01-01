// SPDX-License-Identifier: AGPL-3.0-only
import { useSyncExternalStore } from "react";
import type { FixNowSettings } from "../editor/fixNow";
import type { FixSourceRun } from "./fixSource";

/** What is said once the page is shown: a known line, or the reason Wenlan gave. */
export type FixNowNotice = "changed" | "lost" | "undoChanged" | { readonly reason: string };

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
  readonly notice?: FixNowNotice | null;
  readonly done: {
    readonly from: number;
    readonly to: number;
    readonly before: string;
    readonly takeKeys?: boolean;
    readonly inText?: boolean;
    readonly content: string;
    readonly fromVersion: number;
    readonly version: number;
  } | null;
  /** Correcting where the fixed sentence came from; absent on a page with no sources. */
  readonly source?: FixSourceRun;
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

/** The keys are on the page itself or in the Fix now box or strip: only
 * then may Fix now move them by itself. Never from another field, the Find
 * panel or the page text. */
export function fixNowKeysFree(doc: Document): boolean {
  const active = doc.activeElement;
  return !active || active === doc.body
    || Boolean(active.closest(".cm-fix-now-wrap, .cm-fix-now, .cm-fix-now-before"));
}
