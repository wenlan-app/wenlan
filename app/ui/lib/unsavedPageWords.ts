// SPDX-License-Identifier: AGPL-3.0-only
// A closing tab sends one save and never hears the answer. When the page had
// changed elsewhere that save is refused, so the words are also kept here,
// in this browser, until a save of them is confirmed.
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
/** Each window keeps its own, so two on one page never replace each other's. */
const WINDOW = crypto.randomUUID();
const ownKey = (pageId: string) => `${PREFIX}${pageId}.${WINDOW}`;

/** False when the browser refuses (site data blocked, no room). */
export function keepUnsavedWords(words: UnsavedPageWords): boolean {
  try {
    localStorage.setItem(ownKey(words.baseline.pageId), JSON.stringify(words));
    return true;
  } catch {
    return false;
  }
}

export function forgetUnsavedWords(pageId: string): void {
  try {
    localStorage.removeItem(ownKey(pageId));
  } catch { /* Nothing was kept where nothing can be read. */ }
}

/** The words an earlier window left on this page, now this window's to save. */
export function takeUnsavedWords(pageId: string): UnsavedPageWords | null {
  try {
    const key = Object.keys(localStorage).find((name) => name.startsWith(`${PREFIX}${pageId}.`));
    if (!key) return null;
    const words = JSON.parse(localStorage.getItem(key) ?? "null") as UnsavedPageWords | null;
    if (words?.baseline?.pageId !== pageId || typeof words.baseline.content !== "string" ||
        typeof words.baseline.version !== "number" || typeof words.source !== "string") {
      localStorage.removeItem(key);
      return null;
    }
    // Kept under this window's name before the old one goes.
    if (key !== ownKey(pageId) && keepUnsavedWords(words)) localStorage.removeItem(key);
    return words;
  } catch {
    return null;
  }
}
