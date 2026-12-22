// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { getPageRevisions, PageHistoryItem, SharedStatus } from "../../../lib/tauri";
import { relativeTime } from "../../../lib/relativeTime";
import { changedByAfterVisit } from "./changedByAfterVisit";
import { historyRows } from "./historyItems";
import { HistoryChangeDialog } from "./HistoryChangeDialog";

export function PageChangedLine({ pageId, visitedAt, revisions, shares }: {
  pageId: string;
  visitedAt: number | undefined;
  revisions: Awaited<ReturnType<typeof getPageRevisions>> | undefined;
  shares?: readonly SharedStatus[];
}) {
  const { t, i18n } = useTranslation();
  const [openItem, setOpenItem] = useState<PageHistoryItem | null>(null);
  const queryClient = useQueryClient();
  if (visitedAt === undefined || !revisions) return null;
  // Only the latest edit counts: a later edit by the person clears the line.
  const item = historyRows(revisions.history, revisions.entries).find(change =>
    (change.kind === "person_edit" || change.kind === "ai_edit") && change.at * 1000 > visitedAt);
  if (!item) return null;
  const name = changedByAfterVisit(visitedAt, { ...revisions, history: [item] }, t, shares);
  if (!name) return null;
  const date = new Date(item.at * 1000);
  const today = date.toDateString() === new Date().toDateString();
  const label = today ? t("sidebar.pageChangedToday", { name }) : t("sidebar.pageChangedWhen", {
    name, when: relativeTime(item.at, t, i18n.language),
  });
  return <>
    <p className="text-sm text-[var(--mem-text-tertiary)]">
      {label} · <button type="button" className="underline" onClick={() => {
        // The texts are cached apart from the history: fetch them again so a change newer than that cache is found.
        queryClient.removeQueries({ queryKey: ["page-revisions-text", pageId] });
        setOpenItem(item);
      }}>{t("sidebar.seeChange")}</button>
    </p>
    {openItem && <HistoryChangeDialog pageId={pageId} item={openItem} shares={shares} onClose={() => setOpenItem(null)} />}
  </>;
}
