// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import type { FixSourceItem, FixSourceReport, UndoFixSourceReport } from "../../../lib/tauri";

/**
 * The second half of Fix now: after the sentence is right on the page, the
 * memory or page it came from is corrected too. It runs on its own, so a slow
 * source never holds the page.
 */
export interface FixSourceRun {
  /** The page version the fix made, which Undo names. */
  readonly version: number;
  /** Null when the source could not be corrected. */
  readonly answer: Promise<FixSourceReport | null>;
  /** Undefined until it answers. */
  readonly report?: FixSourceReport | null;
}

/** Undone before the source answered: its answer is not told. Outside the
 * page view, which may be left and drawn again meanwhile. */
export const undoneSources = new WeakSet<Promise<FixSourceReport | null>>();

const MAX_TITLE = 60;
const MAX_NAMED = 3;

function named(items: readonly FixSourceItem[], t: TFunction, language: string): string {
  // A source that is gone or can't be read has no title to show.
  const titled = items.filter(({ title }) => title.trim());
  const quoted = titled.slice(0, MAX_NAMED).map(({ title }) => {
    // A memory's title is often a whole sentence: its full stop ends ours too.
    const chars = [...title.trim().replace(/[.。]$/u, "")];
    return t("pageDetail.fixNow.source.name", {
      title: chars.length > MAX_TITLE ? `${chars.slice(0, MAX_TITLE).join("").trimEnd()}…` : chars.join(""),
    });
  });
  const more = items.length - quoted.length;
  if (more) quoted.push(t(quoted.length ? "pageDetail.fixNow.source.more" : "pageDetail.fixNow.source.unnamed", { count: more }));
  return new Intl.ListFormat(language, { type: "conjunction" }).format(quoted);
}

/** What stays as it was and still says the old thing. A source that never
 * said it is not worth a line. */
function stillOld(report: FixSourceReport): readonly FixSourceItem[] {
  return report.left.filter(({ why }) => why !== "never_said_it");
}

/** What the strip above the fixed sentence says about where it came from. */
export function fixSourceLines(report: FixSourceReport | null | undefined, t: TFunction, language: string): string[] {
  if (report === undefined) return [t("pageDetail.fixNow.source.checking")];
  if (report === null) return [t("pageDetail.fixNow.source.failed")];
  const lines: string[] = [];
  if (report.corrected.length) lines.push(t("pageDetail.fixNow.source.corrected", { titles: named(report.corrected, t, language) }));
  if (report.pages_to_check.length) lines.push(t("pageDetail.fixNow.source.checkedNext", { count: report.pages_to_check.length }));
  const left = stillOld(report);
  if (left.length) lines.push(t("pageDetail.fixNow.source.left", { titles: named(left, t, language) }));
  return lines;
}

/** Said after Undo when a source could not be put back; null when all was. */
export function fixSourceUndoProblem({ left, left_may_be_incomplete: more }: UndoFixSourceReport, t: TFunction, language: string): string | null {
  // Stopped halfway, the fix may have reached more than what is named.
  if (!left.length) return more ? t("pageDetail.fixNow.source.undoStoppedUnnamed") : null;
  const failed = t("pageDetail.fixNow.source.undoFailed", { titles: named(left, t, language) });
  return more ? `${failed} ${t("pageDetail.fixNow.source.undoStopped")}` : failed;
}
