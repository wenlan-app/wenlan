// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import { RULE_REMOVED_IN_APP, type PageChangelogEntry, type PageHistoryItem, type SharedStatus } from "../../../lib/tauri";
import { sharedWriter } from "../sharing/sharing";
import { teamAiWriter, writerAgentName } from "../sharing/teamPeople";
import { revisionWriterLabel } from "./format";

// The writers the daemon records for a person (app editor, vault file edit).
const PERSON_WRITERS = new Set(["manual_edit", "fs_edit", "human", "own_device"]);

// The writers whose version changes the page's text. A rename, a link rewrite, a citation run or a writer not listed is not a text change.
// A `migration_` seed is the first text of a page that predates history.
const TEXT_WRITERS = new Set([
  "manual_edit", "fs_edit", "human", "own_device", "own_device_ai", "person_create", "revision_accept", "restore", "publish",
  "person_asked", "rule_save", "agent_refresh", "agent_create", "create", "distill", "re_distill", "page_growth", "refinery_merge", "page_merge",
]);
const TEXT_WRITER_PREFIX = /^(shared[_-](person|ai):|ai:|tool:|migration_)/;

/** Whether a version changed the page's text: written by a writer known to write text, with a count of changed sentences above zero. An unknown count is not a text change. */
export function isTextChange(version: { edited_by?: string | null; changed_sentences?: number | null }): boolean {
  const writer = version.edited_by ?? "";
  return (TEXT_WRITERS.has(writer) || TEXT_WRITER_PREFIX.test(writer)) && (version.changed_sentences ?? 0) > 0;
}

/** Who archived or restored a page, as a name for a sentence: a member,
 * you, or an AI tool. `null` when nobody was recorded (an archive or restore
 * from before this was kept); the caller then uses its unnamed sentence. */
export function lifecycleActorName(
  t: TFunction,
  actor: string | null | undefined,
  shares?: readonly SharedStatus[],
): string | null {
  if (!actor) return null;
  const member = sharedWriter(actor, shares, t);
  if (member) return member;
  const teamAi = teamAiWriter(t, actor);
  if (teamAi) return teamAi;
  if (actor.startsWith("ai:")) {
    return writerAgentName(t, actor.slice(3)) ?? t("team.changes.yourAi");
  }
  return t("team.changes.you");
}

/** The person's own words kept with a change, to show under it. A Remove
 * the person pressed in the app carries none: the daemon keeps a fixed
 * note there, which is not something they said. */
export function historyItemQuote(item: Pick<PageHistoryItem, "person_asked" | "agent" | "edited_by">): string | null {
  if (item.edited_by === "rule_save" && item.agent === RULE_REMOVED_IN_APP) return null;
  return item.person_asked?.trim() ? item.person_asked : null;
}

/** Who or what made one change, in the person's words. A change taken
 * from a shared folder names the member who made it. `entry` is the
 * changelog entry the row summarizes, where the caller has it. */
export function historyItemLabel(
  t: TFunction,
  item: PageHistoryItem,
  shares?: readonly SharedStatus[],
  entry?: Pick<PageChangelogEntry, "char_delta"> | null,
): string {
  if (item.kind === "source_update") {
    return t("pageHistory.sourceUpdate", { title: item.source?.title || t("pageHistory.untitledSource") });
  }
  if (item.kind === "archived" || item.kind === "restored") {
    const who = lifecycleActorName(t, item.edited_by, shares);
    const archived = item.kind === "archived";
    if (who == null) return t(archived ? "pageHistory.archivedUnnamed" : "pageHistory.restoredUnnamed");
    return t(archived ? "pageHistory.archivedBy" : "pageHistory.restoredBy", { who });
  }
  if (item.restored_from != null) {
    return t("pageHistory.restored", { version: item.restored_from });
  }
  return sharedWriter(item.edited_by, shares, t)
    ?? teamAiWriter(t, item.edited_by, item.agent)
    ?? revisionWriterLabel(t, item.edited_by ?? "", item.agent, entry?.char_delta ?? ruleDelta(item));
}

/** Whether a rule change added or took out text, from the daemon's own
 * summary (`+24 chars`) when no changelog entry is at hand. */
function ruleDelta(item: Pick<PageHistoryItem, "edited_by" | "delta_summary">): number | null {
  if (item.edited_by !== "rule_save") return null;
  const sign = /([+-])\d+ chars/u.exec(item.delta_summary ?? "")?.[1];
  return sign === undefined ? null : sign === "+" ? 1 : -1;
}

// The versions a rename or a move to another Space makes. They change no text.
const UNLISTED_WRITERS = new Set(["title_rename", "space_move"]);

/** Whether a page's history lists this version (UX-HIST-1): not a rename or a move. */
export function isListedVersion(version: { readonly edited_by?: string | null }): boolean {
  return !UNLISTED_WRITERS.has(version.edited_by ?? "");
}

/**
 * The rows of the page's one history (UX-HIST-1), newest first, without
 * renames and moves, the page's own or a source's. They leave only this list:
 * comparing, putting back and undoing need every version in the daemon's
 * answer. Uses the merged history when the daemon serves it; an older daemon
 * only has the changelog, which becomes edit rows.
 */
export function historyRows(
  history: readonly PageHistoryItem[] | undefined,
  entries: readonly PageChangelogEntry[],
  listed: (version: { readonly edited_by?: string | null }) => boolean = isListedVersion,
): PageHistoryItem[] {
  if (history && history.length > 0) {
    return history.filter(listed).sort((a, b) => b.at - a.at || (b.version ?? 0) - (a.version ?? 0));
  }
  return entries.filter(listed)
    .sort((a, b) => b.version - a.version)
    .map((entry) => ({
      kind: PERSON_WRITERS.has(entry.edited_by) ? "person_edit" as const : "ai_edit" as const,
      at: entry.at,
      version: entry.version,
      edited_by: entry.edited_by,
      agent: entry.agent ?? null,
      delta_summary: entry.delta_summary ?? null,
      person_asked: entry.person_asked ?? null,
      restored_from: entry.restored_from ?? null,
    }));
}

/**
 * The version a put-back names as restored: `version`, or the last listed one
 * before it when `version` is a rename or a move, which the list does not show
 * and which left the text as that one had it.
 */
export function listedVersionAtOrBefore(
  history: readonly Pick<PageHistoryItem, "kind" | "version" | "edited_by">[],
  version: number,
): number {
  let found = version;
  for (;;) {
    const at = found;
    const row = history.find((item) => item.kind !== "source_update" && item.version === at);
    if (!row || isListedVersion(row) || found <= 1) return found;
    found -= 1;
  }
}

/**
 * The changelog entry a history row summarizes. A run of saves listed as one
 * change (UX-HIST-3) adds up the run's entries, so its summary covers every
 * save in it, not only the last one.
 */
export function entryForItem(
  item: PageHistoryItem,
  entryByVersion: ReadonlyMap<number, PageChangelogEntry>,
): PageChangelogEntry | undefined {
  if (item.kind === "source_update" || item.version == null) return undefined;
  const last = entryByVersion.get(item.version);
  const first = item.first_version;
  if (!last || first == null || first >= item.version) return last;
  const run: PageChangelogEntry[] = [];
  for (let version = first; version <= item.version; version += 1) {
    const entry = entryByVersion.get(version);
    if (entry) run.push(entry);
  }
  const sum = (pick: (entry: PageChangelogEntry) => number | null | undefined) =>
    run.some((entry) => pick(entry) != null)
      ? run.reduce((total, entry) => total + (pick(entry) ?? 0), 0)
      : null;
  const incoming = [...new Set(run.flatMap((entry) => entry.incoming_source_ids ?? []))];
  return {
    ...last,
    delta_summary: null,
    char_delta: sum((entry) => entry.char_delta),
    sources_added: sum((entry) => entry.sources_added),
    sources_removed: sum((entry) => entry.sources_removed),
    incoming_source_ids: incoming.length > 0 ? incoming : null,
  };
}
