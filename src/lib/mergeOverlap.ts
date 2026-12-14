// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";

/** The overlap percent worth showing: a real figure above 0, else null. */
export function overlapPercent(ratio: number | null | undefined): number | null {
  if (typeof ratio !== "number" || !Number.isFinite(ratio)) return null;
  const percent = Math.round(ratio * 100);
  return percent > 0 ? percent : null;
}

/** "3 shared sources · 40% overlap"; no overlap figure when it is 0 or missing. */
export function mergeReasonText(t: TFunction, count: number, ratio: number | null | undefined): string {
  const percent = overlapPercent(ratio);
  if (percent !== null) return t("review.mergeReason", { count, percent });
  return count > 0 ? t("review.mergeReasonShared", { count }) : "";
}
