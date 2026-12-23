// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { getPageRevisions, PageHistoryItem, SharedStatus } from "../../../lib/tauri";
import { relativeTime } from "../../../lib/relativeTime";
import { unseenPageChange } from "./unseenPageChange";
import { HistoryChangeDialog } from "./HistoryChangeDialog";

export function PageChangedLine({ pageId, lastShown, revisions, version, shares }: {
  pageId: string;
  lastShown: number | undefined;
  revisions: Awaited<ReturnType<typeof getPageRevisions>> | undefined;
  /** The version on screen: the line names the writer of that version. */
  version?: number;
  shares?: readonly SharedStatus[];
}) {
  const { t, i18n } = useTranslation();
  const [openItem, setOpenItem] = useState<PageHistoryItem | null>(null);
  const queryClient = useQueryClient();
  const change = unseenPageChange(lastShown, revisions, t, shares, version);
  if (!change) {
    // A dialog left open for an older change must not come back with the next one.
    if (openItem) setOpenItem(null);
    return null;
  }
  const { item, name } = change;
  const date = new Date(item.at * 1000);
  const today = date.toDateString() === new Date().toDateString();
  const when = relativeTime(item.at, t, i18n.language);
  const label = name
    ? (today ? t("sidebar.pageChangedToday", { name }) : t("sidebar.pageChangedWhen", { name, when }))
    : (today ? t("sidebar.pageChangedTodayNoName") : t("sidebar.pageChangedWhenNoName", { when }));
  return <>
    <p className="text-sm text-[var(--mem-text-tertiary)]">
      {label} · <button type="button" style={{ textDecoration: "underline" }} onClick={() => {
        // The texts are cached apart from the history: fetch them again so a change newer than that cache is found.
        queryClient.removeQueries({ queryKey: ["page-revisions-text", pageId] });
        setOpenItem(item);
      }}>{t("sidebar.seeChange")}</button>
    </p>
    {openItem && <HistoryChangeDialog pageId={pageId} item={openItem} shares={shares} onClose={() => setOpenItem(null)} />}
  </>;
}
