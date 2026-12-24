// SPDX-License-Identifier: AGPL-3.0-only
import { folderScope, inventoryFolderPath, type WikiInventoryScope } from "./pageInventory";

/** A folder was renamed, or deleted with `to` null. */
type FolderMove = { readonly from: string; readonly to: string | null };

const listeners = new Set<(move: FolderMove) => void>();

/** Where `path` is after the move. What sat in a deleted folder goes to the top level. */
export function followFolder(path: string, { from, to }: FolderMove): string {
  if (path !== from && !path.startsWith(`${from}/`)) return path;
  return to === null ? "" : `${to}${path.slice(from.length)}`;
}

/** Tells every open new page, which only this window knows about, that its folder moved. */
export function announceFolderMove(move: FolderMove) {
  for (const listener of [...listeners]) listener(move);
}

export function onFolderMove(listener: (move: FolderMove) => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

/** The same view, with its folder (a new page's own, or the list it shows) where the move put it. */
export function followFolderInView<View extends { readonly kind: string }>(view: View, move: FolderMove): View {
  const { folderPath, inventoryScope } = view as { folderPath?: string | null; inventoryScope?: WikiInventoryScope };
  const next: { folderPath?: string; inventoryScope?: WikiInventoryScope } = {};
  if (folderPath && followFolder(folderPath, move) !== folderPath) next.folderPath = followFolder(folderPath, move);
  const listed = inventoryScope && inventoryFolderPath(inventoryScope);
  if (listed && followFolder(listed, move) !== listed) next.inventoryScope = move.to === null ? "all" : folderScope(followFolder(listed, move));
  return Object.keys(next).length ? { ...view, ...next } : view;
}
