// SPDX-License-Identifier: Apache-2.0
import { useTranslation } from "react-i18next";
import type { SkippedTool } from "../../../lib/tauri";
import { targetDisplayName } from "./RulesToolsHeader";
import { rulesSetupMessage } from "./rulesSetupText";

/**
 * Codes a review card carries (`stuck_rule_files` takes them from the cards).
 * Only these, or no code, mean a card is waiting; any other code says why the
 * file is held as it is.
 */
const CARD = new Set([
  "scope_edit",
  "competing_rules",
  "unverified_rule",
  "read_when_needed_edit",
  "rule_file_removed",
  "personal_file_edit",
  "own_permissions_changed",
  "competing_personal_files",
]);

/** Each tool a change leaves as it is, with its reason (UX-SKILL-39). */
export function SkippedToolReasons({ skipped }: { skipped: SkippedTool[] }) {
  const { t } = useTranslation();
  if (!skipped.length) return null;
  return <ul className="rules-setup-files">{skipped.map(({ tool, reason_code }) => {
    const name = targetDisplayName(tool);
    return <li key={tool}>{reason_code && !CARD.has(reason_code)
      ? `${name} · ${rulesSetupMessage(t, reason_code)}`
      : t("rulesSetup.skippedToolReview", { tool: name })}</li>;
  })}</ul>;
}
