// SPDX-License-Identifier: Apache-2.0
import { useTranslation } from "react-i18next";
import type { SkippedTool } from "../../../lib/tauri";
import { targetDisplayName } from "./RulesToolsHeader";
import { rulesSetupMessage } from "./rulesSetupText";

/** Held files say why and what to do; any other reason is a change waiting for review. */
const HELD = new Set(["rule_file_linked", "rule_file_unreadable", "rule_encoding", "rule_file_credential"]);

/** Each tool a change leaves as it is, with its reason and the one step (UX-SKILL-39). */
export function SkippedToolReasons({ skipped }: { skipped: SkippedTool[] }) {
  const { t } = useTranslation();
  if (!skipped.length) return null;
  return <ul className="rules-setup-files">{skipped.map(({ tool, reason_code }) => {
    const name = targetDisplayName(tool);
    return <li key={tool}>{reason_code && HELD.has(reason_code)
      ? `${name} · ${rulesSetupMessage(t, reason_code)}`
      : t("rulesSetup.skippedToolReview", { tool: name })}</li>;
  })}</ul>;
}
