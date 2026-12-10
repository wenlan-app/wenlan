// SPDX-License-Identifier: AGPL-3.0-only
// The Rules page's notice for a rule line a tool added to its own rules file
// that Wenlan shared with every tool without asking (UX-SKILL-10): said after,
// with a one-step Undo, or Keep to hide the notice and leave the rule where
// it is. It needs nothing from the person, so it is never counted with what
// waits. The newest shows; the rest fold into one "more shared" line.
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { daemonErrorCode, daemonErrorMessage, dismissRulesSkillUpdate, undoRulesSkillUpdate, type RuleLinesSharedLine } from "../../../lib/tauri";
import { isRulesBusy, refreshRulesSetup } from "./useRulesSetup";

/** A rule line as people read it: without its list mark. */
function ruleText(line: string): string {
  return line.trim().replace(/^[-*+]\s+/u, "");
}

export function RuleLinesShared({ lines }: { readonly lines: readonly RuleLinesSharedLine[] }) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState<{ failed: boolean; message: string } | null>(null);
  const names = (tools: readonly string[]) => new Intl.ListFormat(i18n.language, { style: "long", type: "conjunction" }).format(tools);
  const plain = (line: RuleLinesSharedLine) => line.lines.map(ruleText).join("; ");
  const gone = (error: unknown) => daemonErrorCode(error) === "rule_line_no_longer_listed";
  const failure = (error: unknown) => isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : daemonErrorMessage(error) ?? t("rulesSetup.changeFailed");
  async function answer(line: RuleLinesSharedLine, undo: boolean) {
    const rule = plain(line);
    setBusy(line.id);
    try {
      const taken = undo ? await undoRulesSkillUpdate(line.id) : (await dismissRulesSkillUpdate(line.id), null);
      // A tool whose rules file has an edit waiting for review was not written.
      const waiting = taken?.waiting ?? [];
      const reached = taken ? [taken.to, ...taken.tools].filter((tool) => !waiting.includes(tool)) : [];
      const message = !waiting.length ? t("rulesSetup.need.sharedLineUndone", { rule })
        : t(reached.length ? "rulesSetup.need.sharedLineUndoneWaiting" : "rulesSetup.need.sharedLineUndoneNowhere", { rule, tools: names(reached), waiting: names(waiting), count: waiting.length });
      setNote(undo ? { failed: false, message } : null);
      await refreshRulesSetup(client, true);
    } catch (error) {
      // The notice is out of date: say so, plainly, and show the list as it is now.
      if (gone(error)) {
        setNote({ failed: true, message: t("rulesSetup.need.sharedLineGone") });
        await refreshRulesSetup(client, true).catch(() => undefined);
      } else {
        setNote({ failed: true, message: t(undo ? "rulesSetup.need.sharedLineUndoFailed" : "rulesSetup.need.sharedLineKeepFailed", { rule, message: failure(error) }) });
      }
    } finally {
      setBusy(null);
    }
  }
  if (!lines.length && !note) return null;
  const [first, ...rest] = lines;
  const notice = (line: RuleLinesSharedLine) => {
    const rule = plain(line);
    const quoted = line.lines.map((item) => t("rulesSetup.need.sharedLineQuoted", { text: ruleText(item) })).join(" ");
    return <p key={line.id} className="rules-need-skills" role="status" data-shared-rule={line.id}>
      <span>{line.tools.length
        ? t("rulesSetup.need.sharedLineAdded", { count: line.lines.length, tool: line.tool, rule: quoted, tools: names(line.tools) })
        : t("rulesSetup.need.sharedLineAddedAlone", { count: line.lines.length, tool: line.tool, rule: quoted })}
      {line.waiting?.length ? t("rulesSetup.need.sharedLineWaiting", { count: line.waiting.length, tools: names(line.waiting) }) : ""}</span>
      <span style={{ display: "inline-flex", gap: 10, whiteSpace: "nowrap" }}><button type="button" className="rules-need-link" disabled={busy !== null} aria-label={t("rulesSetup.need.sharedLineUndoNamed", { rule })} onClick={() => void answer(line, true)}>{t("rulesSetup.need.undoUpdate")}</button><button type="button" className="rules-need-link" disabled={busy !== null} aria-label={t("rulesSetup.need.sharedLineKeepNamed", { rule })} onClick={() => void answer(line, false)}>{t("rulesSetup.need.sharedLineKeep")}</button></span>
    </p>;
  };
  return <>
    {first && notice(first)}
    {rest.length > 0 && <p className="rules-need-skills">
      <button type="button" className="rules-need-link" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? t("rulesSetup.need.sharedLineLess") : t("rulesSetup.need.sharedLineMore", { count: rest.length })}</button>
    </p>}
    {open && rest.map(notice)}
    {note && <p className="rules-need-skills" role={note.failed ? "alert" : "status"}><span>{note.message}</span></p>}
  </>;
}
