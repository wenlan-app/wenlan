// SPDX-License-Identifier: AGPL-3.0-only

/**
 * What the browser's Zotero calls throw when the daemon answers 502: the
 * daemon could not reach Zotero on this computer (Zotero closed, or its
 * "Allow other applications" setting off). The dialog says that in plain
 * words with the steps to fix it, instead of showing the daemon's reply.
 */
export const ZOTERO_UNREACHABLE = "zotero-unreachable";

export function isZoteroUnreachable(cause: unknown): boolean {
  return cause instanceof Error && cause.message === ZOTERO_UNREACHABLE;
}
