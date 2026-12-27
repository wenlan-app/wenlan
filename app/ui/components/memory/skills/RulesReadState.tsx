// SPDX-License-Identifier: AGPL-3.0-only
import { useTranslation } from "react-i18next";
import { Button } from "../settings/primitives";
import type { ReadHealth } from "./useRulesSetup";

/** One quiet line for a rules read that has no usable answer: busy and trying
 *  again, still busy after about two minutes, or failed. The last two offer
 *  Try again. Nothing shows while the read is fine. */
export function RulesReadState({ health, retry, failed, className = "rules-setup-status" }: {
  readonly health: ReadHealth;
  readonly retry: () => void;
  /** What a failed read says, in the person's language. */
  readonly failed: string;
  readonly className?: string;
}) {
  const { t } = useTranslation();
  if (health === "ok") return null;
  if (health === "busy") return <p className={className} role="status">{t("rulesSetup.busyRetrying")}</p>;
  return (
    <p className={`${className} rules-read-state`} role={health === "failed" ? "alert" : "status"}>
      <span>{health === "failed" ? failed : t("rulesSetup.stillBusy")}</span>
      <Button type="button" size="sm" onClick={retry}>{t("rulesSetup.tryAgain")}</Button>
    </p>
  );
}
