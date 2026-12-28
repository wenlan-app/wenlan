// SPDX-License-Identifier: AGPL-3.0-only
import type { MarkdownEditorState } from "./MarkdownEditor";

/**
 * What the new-page screen had open when its page became an ordinary page.
 * The page screen takes it once and goes on from there, so the person keeps
 * typing in the same place with the same undo steps.
 */
export interface PageHandover {
  /** The text on screen, which may be newer than the saved page. */
  readonly document: string;
  /** What that text started from, when the page has changed since. */
  readonly base?: { readonly version: number; readonly content: string };
  readonly editor: MarkdownEditorState | null;
  /** The caret was in the text. */
  readonly focused: boolean;
}

const waiting = new Map<string, PageHandover>();

export function handOverPage(pageId: string, handover: PageHandover): void {
  waiting.set(pageId, handover);
}

export function takePageHandover(pageId: string): PageHandover | null {
  const handover = waiting.get(pageId) ?? null;
  waiting.delete(pageId);
  return handover;
}

/** Names one save, so that a repeat of it is not a second edit. */
export function createPageOperationId(): string {
  return globalThis.crypto.randomUUID();
}
