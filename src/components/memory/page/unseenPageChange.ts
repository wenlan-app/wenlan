// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import { newestUnseenChange } from "../../../lib/lastLooked";
import type { getPageRevisions, PageHistoryItem, SharedStatus } from "../../../lib/tauri";
import { resolveWriter, writerName } from "../sharing/writer";
import { historyRows } from "./historyItems";

/** The newest edit after the version a side last showed, and who made it
 *  (`null` when it is not clear who). A page that side never showed has no "since", so no change. With the
 *  version on screen, only the edits up to it count, and none unless the
 *  history has that version's own edit: a later or missing one is not named. */
export function unseenPageChange(
  lastShown: number | undefined, revisions: Awaited<ReturnType<typeof getPageRevisions>> | undefined,
  t: TFunction, shares?: readonly SharedStatus[], version?: number,
): { item: PageHistoryItem; name: string | null } | null {
  if (!revisions || lastShown === undefined) return null;
  const context = { shares, t };
  const edits = historyRows(revisions.history, revisions.entries)
    .filter((row): row is PageHistoryItem & { version: number } =>
      (row.kind === "person_edit" || row.kind === "ai_edit") && row.version != null
      && (version === undefined || row.version <= version))
    // A history seed (`migration_87`) is not a writer: its version's changelog entry says who was.
    .map((row) => {
      const entry = row.edited_by?.startsWith("migration_")
        ? revisions.entries.find((e) => e.version === row.version && !e.edited_by.startsWith("migration_"))
        : undefined;
      return entry ? { ...row, edited_by: entry.edited_by, agent: entry.agent ?? null } : row;
    });
  if (version !== undefined && !edits.some((row) => row.version === version)) return null;
  // A citation run is written at the version it annotated, so it would stand in for the edit there; and a
  // tool's or Wenlan's refresh that left the page text as it was is nothing to look at. Neither is a change.
  const changes = edits.filter((row) => row.edited_by !== "citation_backfill"
    && !(row.changed_sentences === 0 && ["tool", "wenlan"].includes(resolveWriter(row, context).kind)));
  const item = newestUnseenChange(changes, lastShown, context);
  return item && { item, name: writerName(resolveWriter(item, context), t) };
}
