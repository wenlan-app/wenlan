// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { skipToken, useQuery, type QueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { listUnreadableFiles, type RegisteredSource, type SyncStats } from "../../../lib/tauri";
import { normalizeSourcePath } from "./sourceFileKind";
import "./SourceContainer.css";

const REASONS = {
  unsupported: "sourceContainer.notReadUnsupported",
  too_large: "sourceContainer.notReadTooLarge",
  too_large_kept: "sourceContainer.notReadTooLargeKept",
  unreadable: "sourceContainer.notReadUnopened",
  link_index: "sourceContainer.notReadLinkIndex",
  empty: "sourceContainer.notReadEmpty",
  too_short: "sourceContainer.notReadTooShort",
} as const;

/** Read, but with no page yet, or a page Wenlan wrote itself: nothing to tell. */
const NOT_NEWS = new Set(["page_waits_for_model", "wenlan_page"]);
/** The reasons the daemon's own `left_out` total counts; its file list is capped. */
const LEFT_OUT = new Set(["unsupported", "too_large"]);

const lastSyncKey = (sourceId: string) => ["lastSourceSync", sourceId];

/** Keeps what a sync the person started said, for the folder's own page. */
export function rememberSync(queryClient: QueryClient, sourceId: string, stats: SyncStats) {
  queryClient.setQueryData(lastSyncKey(sourceId), stats);
  void queryClient.invalidateQueries({ queryKey: ["unreadableFiles", sourceId] });
}

/** What the last sync the person started did not read from a folder, by reason. */
export function FilesNotRead({ source }: { source: RegisteredSource }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const { data: stats } = useQuery<SyncStats>({ queryKey: lastSyncKey(source.id), queryFn: skipToken });
  // Zotero sends articles with its own sentences, shown where they were picked.
  const shown = !!stats && source.source_type !== "zotero";
  // A file read once and refused is named by that one sync only; this keeps it.
  const refused = useQuery({ queryKey: ["unreadableFiles", source.id], queryFn: () => listUnreadableFiles(source.id), enabled: shown, refetchInterval: 10_000 });
  if (!shown) return null;
  const files = [...new Map([...(refused.data ?? []), ...(stats.skipped_files ?? [])].map((file) => [normalizeSourcePath(file.path), file])).values()]
    .filter((file) => !NOT_NEWS.has(file.reason));
  const named = files.filter((file) => LEFT_OUT.has(file.reason)).length;
  const more = Math.max(0, (stats.left_out ?? 0) - named);
  if (files.length + more === 0) return null;
  const byReason = new Map<string, string[]>();
  const prefix = `${normalizeSourcePath(source.path)}/`;
  for (const file of files) {
    const path = normalizeSourcePath(file.path);
    byReason.set(file.reason, [...(byReason.get(file.reason) ?? []), path.startsWith(prefix) ? path.slice(prefix.length) : path]);
  }
  return <section className="source-not-read">
    <button type="button" className="page-editor-action" aria-expanded={open} onClick={() => setOpen(!open)}>{t("sourceContainer.notRead", { count: files.length + more })}</button>
    {open && [...byReason].map(([reason, paths]) => <div key={reason}>
      <p>{reason in REASONS ? t(REASONS[reason as keyof typeof REASONS]) : t("sourceContainer.notReadOther", { reason })}</p>
      <ul>{paths.map((path) => <li key={path}>{path}</li>)}</ul>
    </div>)}
    {open && more > 0 && <p>{t("sourceContainer.notReadMore", { count: more })}</p>}
  </section>;
}
