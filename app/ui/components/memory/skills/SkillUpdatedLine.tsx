// SPDX-License-Identifier: AGPL-3.0-only
// One of the person's own skills, improved in one AI tool and given to the
// others (UX-SKILL-53): one line, with See what changed and Undo.
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import type { ReviewNote } from "./RulesSetupReviews";
import { toolList } from "./rulesSetupText";
import { daysSince, useUndoLine, type DoneLine } from "./SkillsNeedYou";

/** An own skill's edit Wenlan sent on today, whose words it can show. */
export function hasUpdatedLine(line: DoneLine): boolean {
  return (!!line.changes || !!line.other_files?.length) && !line.from_ai_tool && !line.answer && daysSince(line.at) === 0;
}

/** `onAnswer` lets the list keep the line, to say how Undo went, once the change is gone from the review list. */
export function SkillUpdatedLine({ line: raw, gone = false, onAnswer }: { readonly line: DoneLine; /** The review list no longer has it. */ readonly gone?: boolean; readonly onAnswer: (line: DoneLine) => void }) {
  const { t, i18n } = useTranslation();
  const [result, setResult] = useState<ReviewNote>();
  const { line, busy, undo } = useUndoLine(raw, (note) => {
    setResult(note);
    onAnswer(raw);
  });
  const [open, setOpen] = useState(false);
  const words = useId();
  const own = (line.left_out ?? []).filter((left) => left.why === "own_version").map((left) => left.tool);
  const said = line.earlier ? t("rulesSetup.skillList.earlierStays", { name: line.name, tools: toolList(i18n.resolvedLanguage, line.tools ?? []) }) : own.length > 0
    ? t("rulesSetup.skillList.sameExcept", { name: line.name, count: own.length, tools: toolList(i18n.resolvedLanguage, own) })
    : t(line.left_out?.length === 0 ? "rulesSetup.skillList.sameEverywhere" : "rulesSetup.skillList.sameWhereHeld", { name: line.name });
  const shown = line.all_changes ?? [];
  const more = (line.changes?.count ?? 0) - shown.length;
  // Undone, or changed since: the sentence is no longer true, so only the answer stays.
  if (result && (gone || !result.failed)) return <div className="skills-updated" data-skill-updated={line.name}><p role={result.failed ? "alert" : "status"}>{result.message}</p></div>;
  return <div className="skills-updated" data-skill-updated={line.name}>
    <p>{said}{" · "}<button type="button" className="rules-need-link" aria-expanded={open} aria-controls={words}
      aria-label={t(open ? "rulesSetup.skillList.hideWhatChangedNamed" : "rulesSetup.skillList.seeWhatChangedNamed", { name: line.name })} onClick={() => setOpen(!open)}>{t(open ? "rulesSetup.need.hideChanges" : "rulesSetup.skillList.seeWhatChanged")}</button>{" · "}<button type="button" className="rules-need-link" disabled={busy} aria-label={t("rulesSetup.need.undoSentNamed", { name: line.name })} onClick={() => void undo()}>{t("rulesSetup.need.undoUpdate")}</button></p>
    {(line.left_out ?? []).filter((left) => left.why === "folder_gone").map((left) => <p key={left.tool}>{t("rulesSetup.need.folderGone", { tool: left.tool })}</p>)}
    {result && <p role="alert">{result.message}</p>}
    <div id={words} hidden={!open}>
      {shown.flatMap((change, at) => ([["old", change.old], ["new", change.new]] as const).flatMap(([side, text]) => text
        ? [<p key={`${at}-${side}`} className="skills-updated-words" data-side={side}><span aria-hidden="true">{side === "old" ? "\u2212" : "+"}</span><span className="sr-only">{t(side === "old" ? "rulesSetup.skillList.wordsBefore" : "rulesSetup.skillList.wordsNow")}</span><span>{text}</span></p>] : []))}
      {more > 0 && <p>{t("rulesSetup.skillList.moreSentences", { count: more })}</p>}
      {!!line.other_files?.length && <p>{t("rulesSetup.skillList.alsoChanged", { files: line.other_files.join(", ") })}</p>}
    </div>
  </div>;
}
