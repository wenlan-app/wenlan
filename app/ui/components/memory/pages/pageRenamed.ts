// SPDX-License-Identifier: AGPL-3.0-only
import type { QueryClient } from "@tanstack/react-query";
import type { TFunction } from "i18next";
import type { Page, RenamePageResponse } from "../../../lib/tauri";
import { finishRenameLinks } from "./renameLinksNotice";

/** Everything that shows a page's title takes its new one. */
export function pageRenamed(t: TFunction, queryClient: QueryClient, renamed: RenamePageResponse, previousTitle: string): void {
  queryClient.setQueryData<Page | null>(["page", renamed.id], (current) =>
    current?.id === renamed.id && current.version > renamed.version
      ? current
      : current?.id === renamed.id
        ? { ...current, title: renamed.title, version: renamed.version }
        : current,
  );
  for (const queryKey of [
    ["pages"],
    ["searchPages"],
    ["search"],
    ["knowledge-graph"],
    ["constellation-cartography"],
    ["recent-pages"],
    ["space-pages"],
    ["spaces-page-counts"],
    ["sidebar-space-page-counts"],
    ["page-links"],
    ["page-revisions", renamed.id],
    ["page", renamed.id],
  ]) {
    void queryClient.invalidateQueries({ queryKey });
  }
  finishRenameLinks(t, queryClient, renamed, previousTitle);
}

/** Why a title was refused, where a reload cannot change it: which text says so. */
export function pageRenameRefusal(error: unknown): "pages.archive.titleTaken" | null {
  return String(error).includes("page title already exists") ? "pages.archive.titleTaken" : null;
}
