// SPDX-License-Identifier: AGPL-3.0-only
// An app update never takes a row of its own in the sidebar: it is said on the
// row that leads to it. A calm dot while a version is on offer, a ring that
// fills while it installs, an amber dot when it failed.
import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { ArrowCircleUp, WarningCircle } from "@phosphor-icons/react";
import { useServiceNotices } from "../../lib/serviceNotices";
import { installUpdate, retryUpdate } from "../../lib/appUpdate";
import "./IdentityCard.css";

/** What the mark says in words, for a name or a tooltip. */
export function useUpdateLabel(): string | null {
  const { t } = useTranslation();
  const { update } = useServiceNotices();
  if (!update) return null;
  if (update.phase === "available") return t("updater.available");
  if (update.phase === "failed") return t("updater.failed");
  return update.pct === null ? t("updater.updating") : t("updater.updatingPct", { pct: update.pct });
}

export function UpdateMark() {
  const { update } = useServiceNotices();
  if (!update) return null;
  if (update.phase === "available") return <span className="identity-update-dot" data-testid="identity-update-dot" />;
  if (update.phase === "failed") return <span className="identity-update-dot identity-update-dot--failed" data-testid="identity-update-failed" />;
  return (
    <span
      className={`identity-update-ring${update.pct === null ? " identity-update-ring--waiting" : ""}`}
      data-testid="identity-update-ring"
      style={{ "--identity-update-pct": `${update.pct ?? 25}%` } as CSSProperties}
    />
  );
}

/** The one action for the update there is, or how far it is. */
export function UpdateAction({ className, role, compact = false, onPressed }: {
  readonly className: string;
  readonly role?: string;
  /** The icon alone. */
  readonly compact?: boolean;
  readonly onPressed?: () => void;
}) {
  const { t } = useTranslation();
  const { update } = useServiceNotices();
  const progress = useUpdateLabel();
  if (!update) return null;
  const failed = update.phase === "failed";
  const label = update.phase === "available" ? t("updater.updateTo", { version: update.version })
    : failed ? t("updater.retry") : progress ?? "";
  const testId = update.phase === "available" ? "identity-update" : failed ? "identity-update-retry" : "identity-update-progress";
  return (
    <button
      aria-label={compact ? label : undefined}
      className={`${className} ${failed ? "identity-menu-item--failed" : "identity-menu-item--update"}`}
      data-testid={testId}
      disabled={update.phase === "installing"}
      onClick={() => {
        onPressed?.();
        void (failed ? retryUpdate() : installUpdate()).catch(() => {});
      }}
      role={role}
      title={compact ? label : t(failed ? "updater.failedBody" : "updater.installBody")}
      type="button"
    >
      <span aria-hidden="true" className="notes-navigation-glyph">{failed ? <WarningCircle /> : <ArrowCircleUp />}</span>
      {!compact && label}
    </button>
  );
}
