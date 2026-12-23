// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useState } from "react";
import type { TFunction } from "i18next";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { markPageShown, pageLastShown } from "../../../lib/lastLooked";
import type { getPageRevisions, PageHistoryItem, SharedStatus } from "../../../lib/tauri";
import { relativeTime } from "../../../lib/relativeTime";
import { unseenPageChange } from "./unseenPageChange";
import { HistoryChangeDialog } from "./HistoryChangeDialog";

/** "Changed today by Codex", "Changed 3 days ago"; with no name when it is not clear who. */
export function changedLabel(t: TFunction, language: string, item: PageHistoryItem, name: string | null): string {
  const today = new Date(item.at * 1000).toDateString() === new Date().toDateString();
  const when = relativeTime(item.at, t, language);
  if (name) return today ? t("sidebar.pageChangedToday", { name }) : t("sidebar.pageChangedWhen", { name, when });
  return today ? t("sidebar.pageChangedTodayNoName") : t("sidebar.pageChangedWhenNoName", { when });
}

/** What changed since this side last showed the page. Showing it, or having nothing to show, is what marks the page shown. */
export function PageChangedLine({ pageId, side, revisions, version, shares }: {
  pageId: string;
  side: string;
  revisions: Awaited<ReturnType<typeof getPageRevisions>> | undefined;
  /** The version on screen: the line names the writer of that version. */
  version: number;
  shares?: readonly SharedStatus[];
}) {
  const { t, i18n } = useTranslation();
  const [openItem, setOpenItem] = useState<PageHistoryItem | null>(null);
  const queryClient = useQueryClient();
  // What was shown before this stay, kept for the stay: marking the page shown below does not move it.
  const [lastShown] = useState(() => pageLastShown(side, pageId));
  const decided = revisions != null && revisions.current_version >= version;
  useEffect(() => {
    if (decided) markPageShown(side, pageId, version);
  }, [decided, side, pageId, version]);
  const change = unseenPageChange(lastShown, revisions, t, shares, version);
  if (!change) {
    // A dialog left open for an older change must not come back with the next one.
    if (openItem) setOpenItem(null);
    return null;
  }
  return <>
    <p className="text-sm text-[var(--mem-text-tertiary)]">
      {changedLabel(t, i18n.language, change.item, change.name)} · <button type="button" style={{ textDecoration: "underline" }} onClick={() => {
        // The texts are cached apart from the history: fetch them again so a change newer than that cache is found.
        queryClient.removeQueries({ queryKey: ["page-revisions-text", pageId] });
        setOpenItem(change.item);
      }}>{t("sidebar.seeChange")}</button>
    </p>
    {openItem && <HistoryChangeDialog pageId={pageId} item={openItem} shares={shares} onClose={() => setOpenItem(null)} />}
  </>;
}
