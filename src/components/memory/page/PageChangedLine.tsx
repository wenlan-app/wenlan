// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { getPageRevisions, SharedStatus } from "../../../lib/tauri";
import { relativeTime } from "../../../lib/relativeTime";
import { latestPageChange } from "./latestPageChange";
import { HistoryChangeDialog } from "./HistoryChangeDialog";
import { PutBackButton } from "./PutBackButton";

/** Who last changed the page's text, when it was someone else and the last visit did not show that change. */
export function PageChangedLine({ pageId, revisions, version, since, shares, canPutBack }: {
  pageId: string;
  revisions: Awaited<ReturnType<typeof getPageRevisions>> | undefined;
  /** The version on screen: no line while the history is behind it, and a change newer than it is not announced. */
  version: number;
  /** The version the last visit showed, if there was one: a change up to it has been seen, as in the sidebar. */
  since?: number;
  shares?: readonly SharedStatus[];
  /** Whether the person may edit this page: a reader sees the change with no way to undo it. */
  canPutBack: boolean;
}) {
  const { t, i18n } = useTranslation();
  const [opened, setOpened] = useState<number | null>(null);
  const queryClient = useQueryClient();
  const change = latestPageChange(revisions, t, shares, version);
  if (!change || (since !== undefined && change.item.version <= since)) return null;
  const { item, name } = change;
  const today = new Date(item.at * 1000).toDateString() === new Date().toDateString();
  return <>
    <p className="flex flex-wrap gap-x-2 text-sm text-[var(--mem-text-tertiary)]">
      <span>{today ? t("sidebar.pageChangedToday", { name }) : t("sidebar.pageChangedWhen", { name, when: relativeTime(item.at, t, i18n.language) })}</span><button type="button" style={{ textDecoration: "underline" }} onClick={() => {
        // The texts are cached apart from the history: fetch them again so a change newer than that cache is found.
        queryClient.removeQueries({ queryKey: ["page-revisions-text", pageId] });
        setOpened(item.version);
      }}>{t("sidebar.seeChange")}</button>
    </p>
    {/* A dialog left open for an older change does not come back with the next one. */}
    {opened === item.version && <HistoryChangeDialog pageId={pageId} item={item} shares={shares} title={t("sidebar.pageChangedBy", { name })} onClose={() => setOpened(null)}
      action={canPutBack ? <PutBackButton pageId={pageId} item={item} onDone={() => setOpened(null)} /> : undefined} />}
  </>;
}
