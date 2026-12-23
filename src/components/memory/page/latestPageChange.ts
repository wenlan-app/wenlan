// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import type { getPageRevisions, PageHistoryItem, SharedStatus } from "../../../lib/tauri";
import { resolveWriter } from "../sharing/writer";
import { historyRows } from "./historyItems";

/** The latest edit that changed the page's text, and who made it, when it is certain that was not you: an AI
 *  tool, a teammate or Wenlan. `null` when no edit changed the text, when the latest one is yours or not clearly
 *  someone else's, or when the history is behind `version`, the page on screen. A rename or a citation run
 *  changes no text. The page line and Recent both read this, so they cannot disagree. */
export function latestPageChange(
  revisions: Awaited<ReturnType<typeof getPageRevisions>> | undefined,
  t: TFunction, shares?: readonly SharedStatus[], version?: number,
): { item: PageHistoryItem & { version: number }; name: string } | null {
  if (!revisions || (version !== undefined && revisions.current_version < version)) return null;
  const item = historyRows(revisions.history, revisions.entries)
    .filter((row): row is PageHistoryItem & { version: number } =>
      (row.kind === "person_edit" || row.kind === "ai_edit") && row.version != null)
    // A history seed (`migration_87`) is not a writer: its version's changelog entry says who was.
    .map((row) => {
      const entry = row.edited_by?.startsWith("migration_")
        ? revisions.entries.find((e) => e.version === row.version && !e.edited_by.startsWith("migration_"))
        : undefined;
      return entry ? { ...row, edited_by: entry.edited_by, agent: entry.agent ?? null } : row;
    })
    .find((row) => row.edited_by !== "title_rename" && row.edited_by !== "citation_backfill" && row.changed_sentences !== 0);
  if (!item) return null;
  const writer = resolveWriter(item, { shares, t });
  // A row filed as a person's edit is never credited to Wenlan or a tool: unclear means no line.
  if (item.kind === "person_edit" && writer.kind !== "teammate") return null;
  const name = writer.kind === "wenlan" ? t("team.changes.wenlan") : writer.kind === "teammate" || writer.kind === "tool" ? writer.name : null;
  return name ? { item, name } : null;
}
