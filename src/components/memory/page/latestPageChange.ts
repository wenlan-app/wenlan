// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import type { getPageRevisions, PageHistoryItem, SharedStatus } from "../../../lib/tauri";
import { resolveWriter } from "../sharing/writer";
import { historyRows, isTextChange } from "./historyItems";

/** The latest edit that changed the page's text, and who made it, when it is certain that was not you: an AI
 *  tool, a teammate or Wenlan. `null` when no edit changed the text, when the latest one is yours or not clearly
 *  someone else's, when a teammate is named before the member list is known, or when the history is behind
 *  `version`, the page on screen; a change that starts after `version` is not yet on screen and is passed over, and so
 *  is an edit of the page's file, made outside Wenlan. Only a writer known to write text counts: a rename, a link
 *  rewrite, a citation run or an unknown writer changes none.
 *  The page line and Recent both read this, so they cannot disagree. */
export function latestPageChange(
  revisions: Awaited<ReturnType<typeof getPageRevisions>> | undefined,
  t: TFunction, shares?: readonly SharedStatus[], version?: number,
): { item: PageHistoryItem & { version: number }; name: string } | null {
  if (!revisions || (version !== undefined && revisions.current_version < version)) return null;
  const all = historyRows(revisions.history, revisions.entries);
  // The page's first recorded version, a migration seed included, has nothing before it: it is not a change.
  const oldest = Math.min(...all.flatMap((row) => (row.version == null ? [] : [row.first_version ?? row.version])));
  const rows = all
    .filter((row): row is PageHistoryItem & { version: number } =>
      (row.kind === "person_edit" || row.kind === "ai_edit") && row.version != null
      // A history ahead of the page on screen is not on screen yet: the latest change is the latest one it shows.
      // Your saves listed as one row count from the first version the row covers, not its last.
      && (version === undefined || (row.first_version ?? row.version) <= version))
    // The history's own order is the version: the times come from clocks that can disagree.
    .sort((a, b) => b.version - a.version)
    // A history seed (`migration_87`) is not a writer: its version's changelog entry says who was.
    .map((row) => {
      const entry = row.edited_by?.startsWith("migration_")
        ? revisions.entries.find((e) => e.version === row.version && !e.edited_by.startsWith("migration_"))
        : undefined;
      return entry ? { ...row, edited_by: entry.edited_by, agent: entry.agent ?? null } : row;
    });
  for (const item of rows) {
    if ((item.first_version ?? item.version) <= oldest) return null;
    // An edit of the page's file, made outside Wenlan, is not a look: it hides no change before it.
    if (item.edited_by === "fs_edit") continue;
    // A person's save ends the search whatever it changed: an undo changes no sentence and is still the latest change.
    if (item.kind === "ai_edit" && !isTextChange(item)) continue;
    const writer = resolveWriter(item, { shares, t });
    // Who a member is, and whether it was you, waits for the member list: no line until it is known.
    if (shares === undefined && (writer.kind === "teammate" || (writer.kind === "tool" && writer.id.startsWith("shared_ai:")))) return null;
    // A row filed as a person's edit is never credited to Wenlan or a tool: unclear means no line.
    if (item.kind === "person_edit" && writer.kind !== "teammate") return null;
    const name = writer.kind === "wenlan" ? t("team.changes.wenlan") : writer.kind === "teammate" || writer.kind === "tool" ? writer.name : null;
    return name ? { item, name } : null;
  }
  return null;
}
