// SPDX-License-Identifier: AGPL-3.0-only
import type { QueryClient } from "@tanstack/react-query";
import type { TFunction } from "i18next";
import { toast } from "sonner";
import { confirmAction } from "../../../lib/confirmAction";
import { exampleWikiActive } from "../../../lib/exampleWiki/mode";
import { daemonErrorCode, daemonErrorValue, knowledgeFolderDelete } from "../../../lib/tauri";
import { KNOWLEDGE_FOLDERS_QUERY_KEY } from "./useKnowledgeFolders";

const REFUSALS = ["folder_has_files", "folder_has_persons_pages", "folder_page_stays", "folder_busy", "folder_changed", "folder_missing"] as const;

/** Deletes a folder: an empty one at once, one with pages after the person
 *  agreed that they move to Archived pages, and those still being written out
 *  of the folder, with `save` keeping what is still being typed. Resolves true
 *  once it is gone. */
export async function deleteFolderFromTree(queryClient: QueryClient, path: string, t: TFunction, save?: () => Promise<boolean>): Promise<boolean> {
  const name = path.split("/").pop() ?? path;
  try {
    const { ask_about: held, drafts = 0 } = await knowledgeFolderDelete(path);
    if (held?.length) {
      const pages = held.length - drafts;
      const question = [
        pages > 0 ? t("pages.folders.deleteFolderConfirm", { name, count: pages }) : t("pages.folders.deleteFolderAsk", { name }),
        ...(drafts > 0 ? [t("pages.folders.deleteFolderDrafts", { count: drafts })] : []),
      ].join(t("rulesSetup.need.sentenceGap"));
      if (!await confirmAction(question, {
        confirm: t("pages.folders.deleteFolder"),
        cancel: t("common.cancel"),
        tone: "neutral",
      }) || exampleWikiActive()) return false;
      if (save && !await save()) { toast(t("pages.archive.busy")); return false; }
      await knowledgeFolderDelete(path, held);
    }
    return true;
  } catch (failure) {
    const code = daemonErrorCode(failure);
    const refusal = code?.startsWith("folder_is_") ? "folder_kept" : REFUSALS.find(known => known === code);
    toast(refusal ? t(`pages.folders.deleteFolderErrors.${refusal}`, { name, count: Number(daemonErrorValue(failure, "files") ?? 0) }) : t("pages.folders.deleteFolderError"));
    return false;
  } finally {
    // Pages may have been archived even when the folder stayed.
    void Promise.all([
      KNOWLEDGE_FOLDERS_QUERY_KEY, ["page"], ["pages"], ["recent-pages"], ["searchPages"], ["search"],
      ["knowledge-graph"], ["constellation-cartography"], ["space-pages"], ["spaces-page-counts"], ["sidebar-space-page-counts"], ["page-links"],
    ].map(queryKey => queryClient.invalidateQueries({ queryKey })));
  }
}
