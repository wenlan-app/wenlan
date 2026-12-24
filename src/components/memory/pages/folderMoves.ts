// SPDX-License-Identifier: AGPL-3.0-only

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

/** The same view, with a new page's folder where the move put it. */
export function followFolderInView<View extends { readonly kind: string }>(view: View, move: FolderMove): View {
  if (view.kind !== "page-draft" || !("folderPath" in view) || typeof view.folderPath !== "string") return view;
  const folderPath = followFolder(view.folderPath, move);
  return folderPath === view.folderPath ? view : { ...view, folderPath };
}
