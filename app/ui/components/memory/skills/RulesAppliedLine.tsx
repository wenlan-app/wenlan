// SPDX-License-Identifier: AGPL-3.0-only
// What Wenlan did to the person's rules by itself (UX-SKILL-51, UX-SKILL-52):
// one quiet line above the Rules list with Undo. It is not a row and is never
// counted with what needs the person. Everything Wenlan stopped sending is one
// line with one Undo. It is told once: a line already shown in this browser
// is not shown again on the next visit. A tile's "not sent to your tools"
// brings it back with its Undo; `wenlan rules review` and the AI tools'
// `read_personal_rules` keep the Undo too, for 7 days. After that the line
// shows only when the tag asks for it.
import { useEffect, useMemo, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { daemonErrorMessage, undoRulesApplied, type AppliedChangeLine, type SetAsideSkillSuggestion } from "../../../lib/tauri";
import { isRulesBusy, refreshRulesSetup } from "./useRulesSetup";
import { humanName } from "./rulesSetupText";
import "./findSkills.css";

/** The words of a result line. The weekly pass is said with no number (UX-SKILL-54). */
function appliedKey(line: AppliedChangeLine) {
  if (line.waiting) return "rulesSetup.need.appliedWaiting" as const;
  if (line.kind === "changed") return line.by ? "rulesSetup.need.appliedChanged" as const : "rulesSetup.need.appliedChangedUnnamed" as const;
  if (line.from === "weekly_preferences") return "rulesSetup.need.appliedAddedWeekly" as const;
  if (line.from === "weekly_lessons") return "rulesSetup.need.appliedAddedWeeklyLessons" as const;
  return line.kind === "added" ? "rulesSetup.need.appliedAdded" as const : "rulesSetup.need.appliedTakenOut" as const;
}

const SEEN_KEY = "wenlan-rules-applied-seen";

function seenBefore(): ReadonlySet<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem(SEEN_KEY) ?? "[]") as string[]);
  } catch {
    return new Set();
  }
}

function rememberSeen(ids: readonly string[]) {
  try {
    const all = new Set([...seenBefore(), ...ids]);
    localStorage.setItem(SEEN_KEY, JSON.stringify([...all].slice(-200)));
  } catch {
    // A browser that keeps nothing shows the line again; nothing is lost.
  }
}

const AGAIN_EVENT = "wenlan:rules-applied-again";

/** Show the told-once line again, with its Undo (a tile's "not sent" tag). */
export function showRulesAppliedAgain() {
  try {
    localStorage.removeItem(SEEN_KEY);
  } catch {
    // Nothing kept, nothing to clear.
  }
  window.dispatchEvent(new Event(AGAIN_EVENT));
}

/** Keep the original changes for the told-once check and Undo. */
type ShownLine = AppliedChangeLine & { readonly changes: readonly AppliedChangeLine[] };

function oneLinePerKind(lines: readonly AppliedChangeLine[]): ShownLine[] {
  const takenOut: AppliedChangeLine[] = [];
  const changed = new Map<string, AppliedChangeLine[]>();
  const rest: ShownLine[] = [];
  for (const line of lines) {
    if (line.kind === "taken_out" && !line.waiting && (line.from ?? "pages") === "pages") {
      takenOut.push(line);
      continue;
    }
    const changes = [line];
    if (line.kind === "changed" && !line.waiting) {
      const by = line.by ?? "";
      const group = changed.get(by);
      if (group) {
        group.push(line);
        continue;
      }
      changed.set(by, changes);
    }
    rest.push({ ...line, changes });
  }
  if (!takenOut.length) return rest;
  const merged: ShownLine = {
    ...takenOut[0],
    id: takenOut.map((line) => line.id).join("+"),
    changes: takenOut,
    count: takenOut.reduce((sum, line) => sum + line.count, 0),
    texts: takenOut.flatMap((line) => line.texts ?? []),
  };
  return [merged, ...rest];
}

export function RulesAppliedLine({ lines, heldBack = [], setAside = [], onUndone }: {
  readonly lines: readonly AppliedChangeLine[];
  /** Rules taken out longer ago that nobody put back: shown only once a tile's tag asks. */
  readonly heldBack?: readonly AppliedChangeLine[];
  readonly setAside?: readonly SetAsideSkillSuggestion[];
  readonly onUndone?: () => void;
}) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState<string | null>(null);
  const [seen, setSeen] = useState<ReadonlySet<string>>(new Set());
  const [note, setNote] = useState<{ failed: boolean; message: string } | null>(null);
  // What this browser had already shown when the page opened stays hidden;
  // what is new shows for this visit and is remembered for the next.
  const [shownBefore, setShownBefore] = useState(seenBefore);
  const [asked, setAsked] = useState(false);
  useEffect(() => {
    const again = () => { setShownBefore(new Set()); setAsked(true); };
    window.addEventListener(AGAIN_EVENT, again);
    return () => window.removeEventListener(AGAIN_EVENT, again);
  }, []);
  const shown = useMemo(() => oneLinePerKind([...lines.filter((line) => line.waiting || !shownBefore.has(line.id)), ...asked ? heldBack : []]), [lines, heldBack, shownBefore, asked]);
  const shownSetAside = useMemo(() => setAside.filter((entry) => !shownBefore.has(entry.id)), [setAside, shownBefore]);
  useEffect(() => {
    const fresh = [...shown.flatMap((line) => line.waiting ? [] : line.changes.map((change) => change.id)), ...shownSetAside.map((entry) => entry.id)];
    if (fresh.length) rememberSeen(fresh);
  }, [shown, shownSetAside]);
  if (!shown.length && !shownSetAside.length && !note) return null;

  async function undo(changes: readonly AppliedChangeLine[]) {
    if (busy) return;
    const [line] = changes;
    setBusy(line.id);
    setNote(null);
    try {
      let done = { count: 0, kept: 0 };
      for (const { id } of changes) {
        const one = await undoRulesApplied(id);
        done = { count: done.count + one.count, kept: done.kept + (one.kept ?? 0) };
      }
      const kept = done.kept;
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

  const dateTime = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: "medium", timeStyle: "short" });
  return <div className="rules-applied" data-testid="rules-applied">
    {shownSetAside.map((entry) => <p key={entry.id} className="find-skills-muted rules-applied-line">
      <span>{t("rulesSetup.need.setAsideSkill", { count: entry.count, name: humanName(entry.name) })}</span>
    </p>)}
    {shown.map((line) => {
      const folded = line.kind === "changed" && line.changes.length > 1;
      const key = folded ? `changed:${line.by ?? ""}` : line.id;
      const sentence = folded
        ? t(line.by ? "rulesSetup.need.appliedChangedTimes" : "rulesSetup.need.appliedChangedUnnamedTimes", { count: line.changes.length, app: line.by })
        : t(appliedKey(line), { count: line.count, app: line.by });
      return <div key={key}>
        <p className="find-skills-muted rules-applied-line">
          {folded || line.texts?.length ? <button type="button" className="rules-need-link rules-applied-toggle" aria-expanded={seen.has(key)}
            onClick={() => setSeen((now) => { const next = new Set(now); if (!next.delete(key)) next.add(key); return next; })}>
            {sentence}</button> : <span>{sentence}</span>}
          {!folded && <>
            <span aria-hidden="true"> · </span>
            <button type="button" className="rules-need-link" disabled={busy !== null} onClick={() => void undo(line.changes)}>{t("rulesSetup.need.appliedUndo")}</button>
          </>}
        </p>
        {seen.has(key) && <ul className="find-skills-muted rules-applied-texts" dir="auto">
          {folded ? line.changes.map((change) => <li key={change.id} className="rules-applied-change">
            <span className="rules-applied-change-head">{dateTime.format(change.at * 1000)}<span aria-hidden="true"> · </span>
              <button type="button" className="rules-need-link" aria-label={`${t("rulesSetup.need.appliedUndo")} ${dateTime.format(change.at * 1000)}`} disabled={busy !== null} onClick={() => void undo([change])}>{t("rulesSetup.need.appliedUndo")}</button></span>
            {change.texts?.map((text, index) => <div key={index} className="rules-applied-change-text">{text}</div>)}
          </li>) : line.texts?.map((text, index) => <li key={index}>{text}</li>)}
        </ul>}
      </div>;
    })}
    {note && <p className="find-skills-muted" role={note.failed ? "alert" : "status"}>{note.message}</p>}
  </div>;
}
