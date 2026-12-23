// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { getPageRevisions, SharedStatus } from "../../../lib/tauri";
import { relativeTime } from "../../../lib/relativeTime";
import { latestPageChange } from "./latestPageChange";
import { HistoryChangeDialog } from "./HistoryChangeDialog";

/** Who last changed the page's text, when it was someone else: a fact about the page, which reading does not clear. */
export function PageChangedLine({ pageId, revisions, version, since, shares }: {
  pageId: string;
  revisions: Awaited<ReturnType<typeof getPageRevisions>> | undefined;
  /** The version on screen: no line while the history is behind it. */
  version: number;
  /** The version last opened: "See what changed" compares with it. */
  since?: number;
  shares?: readonly SharedStatus[];
}) {
  const { t, i18n } = useTranslation();
  const [opened, setOpened] = useState<number | null>(null);
  const queryClient = useQueryClient();
  const change = latestPageChange(revisions, t, shares, version);
  if (!change) return null;
  const { item, name } = change;
  const today = new Date(item.at * 1000).toDateString() === new Date().toDateString();
  return <>
    <p className="text-sm text-[var(--mem-text-tertiary)]">
      {today ? t("sidebar.pageChangedToday", { name }) : t("sidebar.pageChangedWhen", { name, when: relativeTime(item.at, t, i18n.language) })} · <button type="button" style={{ textDecoration: "underline" }} onClick={() => {
        // The texts are cached apart from the history: fetch them again so a change newer than that cache is found.
        queryClient.removeQueries({ queryKey: ["page-revisions-text", pageId] });
        setOpened(item.version);
      }}>{t("sidebar.seeChange")}</button>
    </p>
    {/* A dialog left open for an older change does not come back with the next one. */}
    {opened === item.version && <HistoryChangeDialog pageId={pageId} item={item} since={since} shares={shares} onClose={() => setOpened(null)} />}
  </>;
}
