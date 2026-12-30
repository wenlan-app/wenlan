// SPDX-License-Identifier: AGPL-3.0-only
// A closing tab sends one save and never hears the answer. When the page had
// changed elsewhere that save is refused, so the words are also left here, in
// this browser. Only a window that is really going leaves any, so an open
// window's words are never taken from it, nor let go and then found again.
import type { PageEditBaseline, PendingPageSave } from "../components/memory/editor/pageSaveCoordinator";

export interface UnsavedPageWords {
  /** The page the typing started from. */
  baseline: PageEditBaseline;
  /** The page as typed. */
  source: string;
  /** A save that was sent and not yet answered. */
  pending: PendingPageSave | null;
}

const PREFIX = "wenlan.unsaved-page.v1.";
const KEEP_MS = 30 * 24 * 60 * 60 * 1000;
const leftAt = (key: string) => Number(key.split(".").slice(-2)[0]);

/** The name the words are left under, or null when the browser refuses. */
export function leaveUnsavedWords(words: UnsavedPageWords, now = Date.now()): string | null {
  try {
    const key = `${PREFIX}${words.baseline.pageId}.${now}.${Math.random().toString(36).slice(2)}`;
    localStorage.setItem(key, JSON.stringify(words));
    return key;
  } catch {
    return null;
  }
}

export function forgetUnsavedWords(key: string): void {
  try {
    localStorage.removeItem(key);
  } catch { /* Nothing was left where nothing can be read. */ }
}

/** Takes the oldest words a closed window left on this page. */
export function takeUnsavedWords(pageId: string, now = Date.now()): UnsavedPageWords | null {
  try {
    const keys = Object.keys(localStorage).filter((key) => key.startsWith(PREFIX));
    for (const key of keys) if (!(now - leftAt(key) < KEEP_MS)) localStorage.removeItem(key);
    const key = keys
      .filter((name) => name.startsWith(`${PREFIX}${pageId}.`) && localStorage.getItem(name) !== null)
      .sort((a, b) => leftAt(a) - leftAt(b))[0];
    if (!key) return null;
    const words = JSON.parse(localStorage.getItem(key) ?? "null") as UnsavedPageWords | null;
    localStorage.removeItem(key);
    return words?.baseline?.pageId === pageId && typeof words.baseline.content === "string" &&
      typeof words.baseline.version === "number" && typeof words.source === "string" ? words : null;
  } catch {
    return null;
  }
}
