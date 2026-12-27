// SPDX-License-Identifier: AGPL-3.0-only
import type { QueryClient } from "@tanstack/react-query";
import { getPage, pageMove, pageSetSpace, type KnowledgeFolder, type Page, type SharedStatus } from "../../../lib/tauri";
import { spaceShare } from "../sharing/sharing";
import { inventoryPageFilename } from "./pageInventory";

/** Moves a page's file into a folder and refreshes what shows where it is.
 *  `operationId`: the same for a retry of the same move. */
export async function moveWikiPage(queryClient: QueryClient, page: Page, folderPath: string, operationId: string): Promise<string> {
  const path = inventoryPageFilename(page);
  if (!path) throw new Error("page has no file");
  const { storage_path } = await pageMove(page.id, path, folderPath, operationId);
  queryClient.setQueryData<Page | null>(["page", page.id], current => current && { ...current, storage_path });
  await Promise.all([["pages"], ["page", page.id], ["recent-pages"]].map(queryKey => queryClient.invalidateQueries({ queryKey })));
  return storage_path;
}

/** Puts a dragged page back, also into the Space it was in: Wenlan may have
 *  taken its new folder as the page joining that folder's Space. */
export async function undoPageMove(queryClient: QueryClient, page: Page, storagePath: string, from: string): Promise<void> {
  await moveWikiPage(queryClient, { ...page, storage_path: storagePath }, from, crypto.randomUUID());
  const now = await getPage(page.id);
  if (!now || (now.space ?? null) === (page.space ?? null)) return;
  await pageSetSpace(page.id, page.space ?? null, now.version);
  await Promise.all([["pages"], ["page", page.id]].map(queryKey => queryClient.invalidateQueries({ queryKey })));
}

/** Whether a page may be dragged from one folder to another. A page dropped in
 *  a Space's folder joins that Space, so a drag never crosses into or out of
 *  a place other people see, nor into a linked vault, Rules or Skills: a slip
 *  of the hand must not share a page or change what AI tools follow. Nor does
 *  a page of a shared Space whose file is kept elsewhere. */
export function canDragBetween(folders: readonly KnowledgeFolder[], shares: readonly SharedStatus[] | undefined, from: string, to: string, pageSpace: string | null = null): boolean {
  if (from === to) return false;
  const owners = (path: string) => folders.filter(folder => folder.kept_by && (path === folder.path || path.startsWith(`${folder.path}/`)));
  const [source, target] = [owners(from), owners(to)];
  const innermost = (list: readonly KnowledgeFolder[]) => list.reduce<string | null>((best, { path }) => best === null || path.length > best.length ? path : best, null);
  if ([...source, ...target].some(folder => folder.kept_by === "vault")) return false;
  if (innermost(source) === innermost(target)) return true;
  // Not known yet who sees what: wait.
  return !!shares && !(pageSpace && spaceShare(shares, pageSpace)) && [...source, ...target].every(folder => folder.kept_by === "space" && !spaceShare(shares, folder.kept_name ?? folder.name));
}
