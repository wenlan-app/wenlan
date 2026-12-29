// SPDX-License-Identifier: AGPL-3.0-only
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { getPage, renamePage, type Page } from "../../../lib/tauri";
import { PageIcon } from "../assets/PageIcon";
import { isHowIWorkPage } from "../skills/howIWorkModel";
import { pageRenamed, pageRenameRefusal } from "./pageRenamed";
import { RowNameForm } from "./RowNameForm";

/** Whether a page's title is the person's to change, from its own screen or a list. */
export function canRename(page: Page): boolean {
  return page.status === "active" && !isHowIWorkPage(page)
    && page.creation_kind !== "entity" && page.creation_kind !== "source" && page.creation_kind !== "imported";
}

/** The page's row while its title is typed. */
export function PageRenameForm({ page, onSaveOpenPages, onRenamed, onClose }: {
  readonly page: Page;
  /** Saves what is being typed in an open page first; false when it could not. */
  readonly onSaveOpenPages?: () => Promise<boolean>;
  readonly onRenamed?: (id: string, title: string) => void;
  readonly onClose: (refocus: boolean) => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const save = async (wanted: string, refocus: boolean) => {
    try {
      if (onSaveOpenPages && !await onSaveOpenPages()) return t("pages.archive.busy");
      const now = await getPage(page.id);
      if (!now) return t("pageDetail.renameError");
      const renamed = await renamePage(page.id, wanted, now.version);
      pageRenamed(t, queryClient, renamed, now.title);
      onRenamed?.(page.id, renamed.title);
      onClose(refocus);
      return null;
    } catch (error) {
      return t(pageRenameRefusal(error) ?? "pageDetail.renameError");
    }
  };
  return <RowNameForm icon={<PageIcon size={16}/>} name={page.title} label={t("pageDetail.pageTitle")} onSave={save} onClose={onClose} />;
}
