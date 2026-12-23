// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import { newestUnseenChange } from "../../../lib/lastLooked";
import type { getPageRevisions, PageHistoryItem, SharedStatus } from "../../../lib/tauri";
import { resolveWriter, writerName } from "../sharing/writer";
import { historyRows } from "./historyItems";

/** The newest edit after the version a side last showed, and who made it.
 *  A page that side never showed has no "since", so no change. With the
 *  version on screen, only the edits up to it count, and none unless the
 *  history has that version's own edit: a later or missing one is not named. */
export function unseenPageChange(
  lastShown: number | undefined, revisions: Awaited<ReturnType<typeof getPageRevisions>> | undefined,
  t: TFunction, shares?: readonly SharedStatus[], version?: number,
): { item: PageHistoryItem; name: string } | null {
  if (!revisions || lastShown === undefined) return null;
  const edits = historyRows(revisions.history, revisions.entries)
    .filter((row): row is PageHistoryItem & { version: number } =>
      (row.kind === "person_edit" || row.kind === "ai_edit") && row.version != null
      && (version === undefined || row.version <= version));
  if (version !== undefined && !edits.some((row) => row.version === version)) return null;
  const context = { shares, t };
  const item = newestUnseenChange(edits, lastShown, context);
  return item && { item, name: writerName(resolveWriter(item, context), t) };
}
