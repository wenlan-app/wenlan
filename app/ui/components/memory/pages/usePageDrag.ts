// SPDX-License-Identifier: AGPL-3.0-only
import { useRef, useState, type DragEvent } from "react";
import type { QueryClient } from "@tanstack/react-query";
import type { TFunction } from "i18next";
import { toast } from "sonner";
import type { KnowledgeFolder, Page, SharedStatus } from "../../../lib/tauri";
import { inventoryPageFilename, pageFolderPath } from "./pageInventory";
import { canDragBetween, moveWikiPage, undoPageMove } from "./movePage";

/** Dragging a page row of the folder tree onto a folder. `dropPath` is the
 *  folder under the pointer ("" is the top level), null when a drop there
 *  would do nothing. */
export function usePageDrag({ enabled, inSidebar, folders, shares, queryClient, t }: {
  readonly enabled: boolean;
  readonly inSidebar: boolean;
  readonly folders: readonly KnowledgeFolder[];
  readonly shares: readonly SharedStatus[] | undefined;
  readonly queryClient: QueryClient;
  readonly t: TFunction;
}) {
  const dragged = useRef<Page | null>(null);
  const [dropPath, setDropPath] = useState<string | null>(null);
  const targetOf = (event: DragEvent) => {
    const page = dragged.current;
    if (!page || !(event.target instanceof Element)) return null;
    // A Space with no folder of its own takes no pages.
    if (event.target.closest("[data-no-page-drop]")) return null;
    const folder = event.target.closest<HTMLElement>("[data-folder-path]")?.dataset.folderPath;
    // In the sidebar only the pages in no folder stand for the top level: More or All Spaces is no place for a page.
    if (folder === undefined && inSidebar && !event.target.closest("[data-top-level]")) return null;
    const to = folder ?? "";
    return canDragBetween(folders, shares, pageFolderPath(page) ?? "", to, page.space ?? null) ? to : null;
  };
  const end = () => { dragged.current = null; setDropPath(null); };
  const move = async (page: Page, to: string) => {
    const from = pageFolderPath(page) ?? "";
    const name = to.split("/").pop() || t("pages.folders.rootDestination");
    try {
      const storage_path = await moveWikiPage(queryClient, page, to, crypto.randomUUID());
      toast(t("pages.folders.moved", { name }), {
        action: {
          label: t("pages.folders.undoMove"),
          onClick: () => {
            void undoPageMove(queryClient, page, storage_path, from)
              .catch(() => toast.error(t("pages.folders.moveError")));
          },
        },
      });
    } catch { toast.error(t("pages.folders.moveError")); }
  };
  return {
    dropPath,
    rowProps: (page: Page) => !enabled || page.status !== "active" || !inventoryPageFilename(page) ? undefined : {
      draggable: true,
      onDragStart: (event: DragEvent) => {
        dragged.current = page;
        event.dataTransfer.effectAllowed = "move";
        // A type of our own, so a drop on the open page types nothing into it.
        event.dataTransfer.setData("application/x-wenlan-page", page.id);
      },
      onDragEnd: end,
    },
    treeProps: !enabled ? undefined : {
      onDragOver: (event: DragEvent) => {
        const to = targetOf(event);
        setDropPath(to);
        if (to !== null) { event.preventDefault(); event.dataTransfer.dropEffect = "move"; }
      },
      onDragLeave: (event: DragEvent<HTMLElement>) => {
        if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) setDropPath(null);
      },
      onDrop: (event: DragEvent) => {
        const to = targetOf(event);
        const page = dragged.current;
        end();
        if (to === null || !page) return;
        event.preventDefault();
        void move(page, to);
      },
    },
  };
}
