// SPDX-License-Identifier: AGPL-3.0-only
// The one line a page shows when it was edited in two places at the same time,
// here and by someone they share it with or on another of the person's
// computers, and the other edit was kept. It shows once, on
// the computer whose edit lost; that edit stays in the page's history.
import { useTranslation } from "react-i18next";
import type { PageChangelogEntry } from "../../../lib/tauri";
import "./sharing.css";

const SEEN_KEY = "wenlan-shared-conflict-seen";

/** What Wenlan writes for a version from another of the person's computers. */
const OWN_COMPUTER: ReadonlySet<string> = new Set(["own_device", "own_device_ai", "own_device_unknown"]);

function seenVersions(): Record<string, number> {
  try {
    const raw = globalThis.localStorage?.getItem(SEEN_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : {};
    return parsed && typeof parsed === "object" ? parsed as Record<string, number> : {};
  } catch {
    return {};
  }
}

/** The changelog entry of the page's current version when it replaced an
 * edit made here at the same time, unless the person already closed it. */
export function unseenConcurrentEdit(
  pageId: string,
  pageVersion: number,
  entries: readonly PageChangelogEntry[] | undefined,
): PageChangelogEntry | undefined {
  const entry = entries?.find((candidate) => candidate.version === pageVersion);
  if (entry?.concurrent_with == null) return undefined;
  return seenVersions()[pageId] === pageVersion ? undefined : entry;
}

/** Whether the edit that was kept came from another of the person's own
 * computers. A move or an archive can come after it as an entry of its own. */
export function keptFromOwnComputer(entry: PageChangelogEntry, entries: readonly PageChangelogEntry[]): boolean {
  const since = entries.filter(({ version }) => version > (entry.concurrent_with ?? version) && version <= entry.version);
  return since.some(({ edited_by }) => OWN_COMPUTER.has(edited_by ?? ""))
    && !since.some(({ edited_by }) => edited_by?.startsWith("shared_"));
}

export function markConcurrentEditSeen(pageId: string, version: number) {
  try {
    globalThis.localStorage?.setItem(SEEN_KEY, JSON.stringify({ ...seenVersions(), [pageId]: version }));
  } catch {
    // Without storage the line simply shows again next time.
  }
}

export function ConcurrentEditLine({ name, onSeeMine, onDismiss }: {
  /** The member who made the other edit; `null` when it came from another of
   *  the person's own computers. */
  readonly name: string | null;
  readonly onSeeMine: () => void;
  readonly onDismiss: () => void;
}) {
  const { t } = useTranslation();
  return (
    <p className="shared-with-line shared-conflict-line" role="status">
      <span>{name ? t("sharing.conflictLine", { name }) : t("sharing.conflictLineOwn")}</span>
      <button type="button" className="share-link" onClick={onSeeMine}>{name ? t("sharing.conflictSeeMine") : t("sharing.conflictSeeOther")}</button>
      <button type="button" className="share-link" onClick={onDismiss}>{t("sharing.conflictOk")}</button>
    </p>
  );
}
