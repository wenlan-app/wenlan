// SPDX-License-Identifier: AGPL-3.0-only
import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { pageSupport, type PageCitation, type PageTruth } from "../../lib/tauri";

interface PageTruthBadgesProps {
  readonly cutoverLive: boolean;
  readonly truth?: PageTruth | null;
  readonly citations?: readonly PageCitation[] | null;
  readonly wrapperClassName?: string;
  readonly wrapperStyle?: CSSProperties;
}

/**
 * Renders both M5 truth axes for one page: support (supported, unsupported,
 * or not checked yet)
 * and human review (reviewed/unreviewed). Renders nothing before the
 * daemon's cutover goes live, and nothing for a page with no `truth` — a
 * badge without a real axis value would be a guess, not a status, so this
 * component never invents one. `cutoverLive` comes from `useTruthStatus`.
 * "Not checked" is left out once a model has read the source of every citation: the check of the
 * whole page only runs in the background, and the sentences already say more.
 */
export function PageTruthBadges({ cutoverLive, truth, citations, wrapperClassName, wrapperStyle }: PageTruthBadgesProps) {
  const { t } = useTranslation();
  if (!cutoverLive || !truth) {
    return null;
  }

  const support = pageSupport(truth);
  const live = (citations ?? []).filter((c) => !c.historical);
  const everySourceRead = live.length > 0 && live.every((c) =>
    c.status !== "unevaluated" && !!c.checked_by && !c.checked_by.startsWith("unread/"));
  const showSupport = support !== "unevaluated" || !everySourceRead;
  const supportLabel = t(`pages.overview.truth.${support}`);
  const reviewLabel = truth.human_reviewed
    ? t("pages.overview.truth.reviewed")
    : t("pages.overview.truth.unreviewed");

  const badges = (
    <>
      {showSupport && <span
        aria-label={`${t("pages.overview.truth.supportAxis")}: ${supportLabel}`}
        className={`wiki-page-state wiki-page-state--truth-${support}`}
        data-testid="page-truth-support"
      >
        {supportLabel}
      </span>}
      <span
        aria-label={`${t("pages.overview.truth.humanReviewAxis")}: ${reviewLabel}`}
        className={`wiki-page-state wiki-page-state--truth-${truth.human_reviewed ? "reviewed" : "unreviewed"}`}
        data-testid="page-truth-review"
      >
        {reviewLabel}
      </span>
    </>
  );

  if (wrapperClassName || wrapperStyle) {
    return (
      <span className={wrapperClassName} style={wrapperStyle}>
        {badges}
      </span>
    );
  }
  return badges;
}
