// SPDX-License-Identifier: AGPL-3.0-only
// The Rules page's notice for a rule line a tool added to its own rules file
// that Wenlan shared with every tool without asking (UX-SKILL-10): said after,
// with a one-step Undo. It needs nothing from the person, so it is never
// counted with what waits.
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { daemonErrorMessage, undoRulesSkillUpdate, type RuleLinesSharedLine } from "../../../lib/tauri";
import { isRulesBusy, refreshRulesSetup } from "./useRulesSetup";

/** A rule line as people read it: without its list mark. */
function ruleText(line: string): string {
  return line.trim().replace(/^[-*+]\s+/u, "");
}

export function RuleLinesShared({ lines }: { readonly lines: readonly RuleLinesSharedLine[] }) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<{ failed: boolean; message: string } | null>(null);
  const names = (tools: readonly string[]) => new Intl.ListFormat(i18n.language, { style: "long", type: "conjunction" }).format(tools);
  async function undo(line: RuleLinesSharedLine) {
    const rule = line.lines.map(ruleText).join("; ");
    setBusy(line.id);
    try {
      await undoRulesSkillUpdate(line.id);
      setNote({ failed: false, message: t("rulesSetup.need.sharedLineUndone", { rule }) });
      await refreshRulesSetup(client, true);
    } catch (error) {
      setNote({ failed: true, message: t("rulesSetup.need.sharedLineUndoFailed", { rule, message: isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : daemonErrorMessage(error) ?? t("rulesSetup.changeFailed") }) });
    } finally {
      setBusy(null);
    }
  }
  if (!lines.length && !note) return null;
  return <>
    {lines.map((line) => {
      const rule = line.lines.map(ruleText).join("; ");
      return <p key={line.id} className="rules-need-skills" role="status" data-shared-rule={line.id}>
        <span>{t("rulesSetup.need.sharedLineAdded", { tool: line.tool, rule, tools: names(line.tools) })}</span>
        <button type="button" className="rules-need-link" disabled={busy !== null} aria-label={t("rulesSetup.need.sharedLineUndoNamed", { rule })} onClick={() => void undo(line)}>{t("rulesSetup.need.undoUpdate")}</button>
      </p>;
    })}
    {note && <p className="rules-need-skills" role={note.failed ? "alert" : "status"}><span>{note.message}</span></p>}
  </>;
}
