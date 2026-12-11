// SPDX-License-Identifier: AGPL-3.0-only
// What Wenlan did to the person's rules by itself (UX-SKILL-51, UX-SKILL-52):
// one quiet line above the Rules list with Undo. It is not a row and is never
// counted with what needs the person. It goes after Undo, or 7 days after the
// change (the daemon stops listing it).
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { daemonErrorMessage, undoRulesApplied, type AppliedChangeLine } from "../../../lib/tauri";
import { isRulesBusy, refreshRulesSetup } from "./useRulesSetup";
import "./findSkills.css";

/** The words of a result line. The weekly pass is said with no number (UX-SKILL-54). */
function appliedKey(line: AppliedChangeLine) {
  if (line.waiting) return "rulesSetup.need.appliedWaiting" as const;
  if (line.kind === "changed") return line.by ? "rulesSetup.need.appliedChanged" as const : "rulesSetup.need.appliedChangedUnnamed" as const;
  if (line.from === "weekly_preferences") return "rulesSetup.need.appliedAddedWeekly" as const;
  if (line.from === "weekly_lessons") return "rulesSetup.need.appliedAddedWeeklyLessons" as const;
  return line.kind === "added" ? "rulesSetup.need.appliedAdded" as const : "rulesSetup.need.appliedTakenOut" as const;
}

export function RulesAppliedLine({ lines, onUndone }: { readonly lines: readonly AppliedChangeLine[]; readonly onUndone?: () => void }) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState<string | null>(null);
  const [seen, setSeen] = useState<ReadonlySet<string>>(new Set());
  const [note, setNote] = useState<{ failed: boolean; message: string } | null>(null);
  if (!lines.length && !note) return null;

  async function undo(line: AppliedChangeLine) {
    if (busy) return;
    setBusy(line.id);
    setNote(null);
    try {
      const done = await undoRulesApplied(line.id);
      const kept = done.kept ?? 0;
      // Say only what happened: nothing was taken out when every line stayed.
      // A change that still waited wrote nothing: say only that it will not be sent.
      const parts = line.kind === "changed" ? [t("rulesSetup.need.appliedUndoneChanged")] : line.waiting ? [t(line.kind === "added" ? "rulesSetup.need.appliedUndoneWaiting" : "rulesSetup.need.appliedUndoneWaitingTakeOut", { count: done.count })] : [
        done.count > 0 || kept === 0 ? t(line.kind === "added" ? "rulesSetup.need.appliedUndoneAdded" : "rulesSetup.need.appliedUndoneTakenOut", { count: done.count }) : "",
        kept > 0 ? t("rulesSetup.need.appliedUndoneKept", { count: kept }) : "",
      ].filter(Boolean);
      setNote({ failed: false, message: parts.join(" ") });
      // What the Undo undid is no longer news: the answer note above it goes.
      onUndone?.();
      await refreshRulesSetup(client, true);
    } catch (error) {
      setNote({ failed: true, message: t("rulesSetup.need.appliedUndoFailed", {
        message: isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : daemonErrorMessage(error) ?? t("rulesSetup.changeFailed") }) });
    } finally {
      setBusy(null);
    }
  }

  return <div className="rules-applied" data-testid="rules-applied">
    {lines.map((line) => <div key={line.id}>
      <p className="find-skills-muted rules-applied-line">
        <span>{t(appliedKey(line), { count: line.count, app: line.by })}</span>
        {!line.waiting && !!line.texts?.length && <>
          <span aria-hidden="true"> · </span>
          <button type="button" className="rules-need-link" aria-expanded={seen.has(line.id)}
            onClick={() => setSeen((now) => { const next = new Set(now); if (!next.delete(line.id)) next.add(line.id); return next; })}>
            {t(seen.has(line.id) ? "rulesSetup.need.appliedHide" : "rulesSetup.need.appliedSee")}</button>
        </>}
        {/* A change that still waits can be undone too, so nothing is ever sent after a no. */}
        <span aria-hidden="true"> · </span>
        <button type="button" className="rules-need-link" disabled={busy !== null} onClick={() => void undo(line)}>{t("rulesSetup.need.appliedUndo")}</button>
      </p>
      {seen.has(line.id) && <ul className="find-skills-muted rules-applied-texts" dir="auto">{line.texts?.map((text, index) => <li key={index}>{text}</li>)}</ul>}
    </div>)}
    {note && <p className="find-skills-muted" role={note.failed ? "alert" : "status"}>{note.message}</p>}
  </div>;
}
