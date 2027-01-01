// SPDX-License-Identifier: AGPL-3.0-only
// The Skills page's rows of what waits for the person (UX-SKILL-42): the new
// versions of adopted skills as one row with one line per skill.
import { useId, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  daemonErrorMessage, dismissRulesSkillUpdate, planRulesSkillUpdate, takeRulesSkillUpdate, undoRulesSkillUpdate,
  type RulesReviewItem, type RulesReviewList, type SkillUpdatePlan,
  type HeldSkill, type LocalSkill, type TextChanges, type ToolLeftOut,
} from "../../../lib/tauri";
import { Button } from "../settings/primitives";
import { FitText } from "./FitText";
import { ReviewToggle, Row } from "./NeedRow";
import type { ReviewNote } from "./RulesSetupReviews";
import { RulesSetupDiff, RulesSetupDiffArea, RulesSetupFileLabel } from "./RulesSetupDiff";
import { HELD_SKILLS_KEY, INSTALLED_SKILLS_KEY, LOCAL_SKILLS_KEY } from "./FindSkillsView";
import { humanName, toolList } from "./rulesSetupText";
import { dropAnswered, isRulesBusy, refreshRulesSetup, RULES_REVIEW_QUERY_KEY } from "./useRulesSetup";

export type SkillUpdateItem = RulesReviewItem & { kind: "skill_update" };

/** Update all's button: "Update both" for two, "Update all 3" for more. */
function updateAllLabel(t: TFunction, count: number): string {
  return count === 2 ? t("rulesSetup.need.updateBoth") : count === 1 ? t("rulesSetup.need.updateOne") : t("rulesSetup.need.updateAllCount", { count });
}

/** A version as people read it: a release number as it is, a commit as its first seven characters. */
export function shortVersion(revision: string): string {
  return /^[0-9a-f]{12,}$/iu.test(revision) ? revision.slice(0, 7) : revision;
}

/** Whether a version is a commit id rather than a release number. */
export function isCommit(revision: string): boolean {
  return /^[0-9a-f]{7,}$/iu.test(revision) && /[a-f]/iu.test(revision);
}

function offeredVersion(item: SkillUpdateItem): string {
  return item.update.status.state === "available" && !isCommit(item.update.status.revision) ? shortVersion(item.update.status.revision) : "";
}

/** The plan's one question, then shorter wordings for a narrow line (UX-SKILL-41). */
export function updateQuestion(t: TFunction, plan: SkillUpdatePlan): string[] {
  const to = shortVersion(plan.to);
  const count = plan.tools.length;
  if (isCommit(plan.to)) return [
    ...(count > 0 ? [t("rulesSetup.need.updateNewest", { name: plan.name, count })] : []),
    t("rulesSetup.need.updateNewestShort", { name: plan.name }),
  ];
  const tail = count > 0 ? [
    ...(plan.from && !isCommit(plan.from) ? [t("rulesSetup.need.updateFromTo", { name: plan.name, from: shortVersion(plan.from), to, count })] : []),
    t("rulesSetup.need.updateTo", { name: plan.name, to, count }),
  ] : [];
  return [...tail, t("rulesSetup.need.updateToShort", { name: plan.name, to })];
}

/** Which of the new version's files can run, by file name, or that none can. */
function runsLine(t: TFunction, language: string | undefined, plan: SkillUpdatePlan): string {
  const runs = [...new Set(plan.files.filter((file) => file.runs && file.change !== "removed").map((file) => file.path.split(/[\\/]/u).pop() ?? file.path))];
  if (!runs.length) return t("rulesSetup.need.updateRunsNone");
  return t("rulesSetup.need.updateRuns", { count: runs.length, files: new Intl.ListFormat(language, { type: "conjunction" }).format(runs) });
}

type LineState = { plan?: SkillUpdatePlan; loading?: boolean; busy?: boolean; failed?: string; seeing?: boolean };

/** Update all's own question: the plans it fetched, shown before its yes. */
type AllPlans = { shown: { item: SkillUpdateItem; plan: SkillUpdatePlan }[]; leftOut: string[]; seeing: Set<string> };

/** One skill's line under Update all's question: its versions, then what can run. */
function versionLine(t: TFunction, plan: SkillUpdatePlan): string {
  const to = shortVersion(plan.to);
  if (isCommit(plan.to)) return t("rulesSetup.need.updateNewestLine", { name: plan.name });
  return plan.from && !isCommit(plan.from) ? t("rulesSetup.need.updateFromToLine", { name: plan.name, from: shortVersion(plan.from), to })
    : t("rulesSetup.need.updateToLine", { name: plan.name, to });
}

/** Every new version of an adopted skill, as one row: one line per skill
 *  ("acpx · 0.23.0 · See changes · Update · Skip") and Update all under them.
 *  The plan downloads the version, so it is asked only on See changes or
 *  Update; Update then asks the plan's one question, and its yes takes exactly
 *  that plan. Update all asks every plan first and one question for all of
 *  them, and its yes takes exactly those. The daemon lists only versions it
 *  can download; one sent without can_update offers only Skip. */
export function UpdatesRow({ rowKey, items, open, onToggle, onNote }: {
  readonly rowKey: string; readonly items: readonly SkillUpdateItem[]; readonly open: boolean;
  readonly onToggle: () => void; readonly onNote: (note: ReviewNote) => void;
}) {
  const { t, i18n } = useTranslation();
  const titleId = useId();
  const client = useQueryClient();
  const [lines, setLines] = useState<Record<string, LineState>>({});
  const [all, setAll] = useState<AllPlans | null>(null);
  const [allLoading, setAllLoading] = useState(false);
  const [progress, setProgress] = useState<{ at: number; count: number } | null>(null);
  // A partial Update all says so while the list is what it left behind.
  const [allFailed, setAllFailed] = useState<{ message: string; left: string } | null>(null);
  const patch = (id: string, next: Partial<LineState>) => setLines((current) => ({ ...current, [id]: { ...current[id], ...next } }));
  const failure = (error: unknown) => isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : daemonErrorMessage(error) ?? t("rulesSetup.changeFailed");
  const idle = (item: SkillUpdateItem) => !lines[item.id]?.busy && !lines[item.id]?.loading;
  const updatable = items.filter((item) => item.can_update);
  const ids = items.map((item) => item.id).join("\u0000");

  /** Asks for the plan (it downloads the version) and shows its question. */
  async function plan(item: SkillUpdateItem): Promise<SkillUpdatePlan | undefined> {
    patch(item.id, { loading: true, failed: undefined });
    try {
      const next = await planRulesSkillUpdate(item.id);
      patch(item.id, { plan: next, loading: false });
      return next;
    } catch (error) {
      patch(item.id, { loading: false, failed: failure(error) });
      return undefined;
    }
  }

  /** The yes to the plan on screen. A refusal says its one sentence and keeps the line. */
  async function take(item: SkillUpdateItem, shown: SkillUpdatePlan): Promise<boolean> {
    patch(item.id, { busy: true, failed: undefined });
    try {
      await takeRulesSkillUpdate(item.id, shown.token);
      await dropAnswered(client, (other) => other.id === item.id);
      return true;
    } catch (error) {
      // The plan it named is gone or out of date: the next Update shows a new one.
      patch(item.id, { busy: false, failed: failure(error), plan: undefined, seeing: false });
      return false;
    }
  }

  async function update(item: SkillUpdateItem) {
    const shown = lines[item.id]?.plan;
    // The first press shows the plan's question; the yes is the next press.
    if (!shown) { await plan(item); return; }
    if (await take(item, shown)) {
      onNote({ failed: false, message: isCommit(shown.to) ? t("rulesSetup.need.updatedAny", { name: shown.name }) : t("rulesSetup.need.updated", { name: shown.name, to: shortVersion(shown.to) }) });
      await refreshRulesSetup(client, true);
    }
  }

  async function skip(item: SkillUpdateItem) {
    patch(item.id, { busy: true, failed: undefined });
    try {
      await dismissRulesSkillUpdate(item.id);
      await dropAnswered(client, (other) => other.id === item.id);
      await refreshRulesSetup(client, true);
    } catch (error) {
      patch(item.id, { busy: false, failed: failure(error) });
    }
  }

  async function seeChanges(item: SkillUpdateItem) {
    const state = lines[item.id];
    if (state?.seeing) { patch(item.id, { seeing: false }); return; }
    patch(item.id, { seeing: true });
    if (!state?.plan) await plan(item);
  }

  /** Update all's first press: every plan, one at a time, then one question.
   *  A line busy with its own Update is left to it. */
  async function askAll() {
    setAllFailed(null);
    setAllLoading(true);
    const shown: AllPlans["shown"] = [];
    const leftOut: string[] = [];
    for (const item of updatable.filter(idle)) {
      try {
        shown.push({ item, plan: await planRulesSkillUpdate(item.id) });
      } catch {
        leftOut.push(item.update.name);
      }
    }
    setAllLoading(false);
    setAll({ shown, leftOut, seeing: new Set() });
  }

  /** Update all's yes: exactly the plans its question showed, one at a time.
   *  A skill that fails keeps its line; only the skills it tried are counted. */
  async function takeAll(asked: AllPlans) {
    setAll(null);
    const present = new Set(items.map((item) => item.id));
    const tried = asked.shown.filter(({ item }) => present.has(item.id) && idle(item));
    const left = new Set(items.map((item) => item.id));
    let done = 0;
    for (const [index, { item, plan: shown }] of tried.entries()) {
      setProgress({ at: index + 1, count: tried.length });
      if (await take(item, shown)) { done += 1; left.delete(item.id); }
    }
    setProgress(null);
    if (done === tried.length) onNote({ failed: false, message: t("rulesSetup.need.updatedAll", { count: done }) });
    else setAllFailed({ message: t("rulesSetup.need.updatedSome", { done, count: tried.length }), left: items.filter((item) => left.has(item.id)).map((item) => item.id).join("\u0000") });
    await refreshRulesSetup(client, true);
  }

  const running = progress !== null || allLoading;
  const asking = all !== null;
  // The partial note goes once its lines are answered another way or the list changes.
  const partial = allFailed && allFailed.left === ids ? allFailed.message : null;
  const toolCount = all ? new Set(all.shown.flatMap(({ plan }) => plan.tools)).size : 0;
  return (
    <Row rowKey={rowKey} titleId={titleId} title={t("rulesSetup.skillUpdateCount", { count: items.length })} open={open}
      extra={<>
        <FitText className="rules-need-sub rules-need-why" texts={[t(items.length === 1 ? "rulesSetup.need.whySkillUpdate" : "rulesSetup.need.whySkillUpdates")]} />
        {progress && <p className="rules-need-sub" role="status">{t("rulesSetup.need.updating", progress)}</p>}
        {partial && !open && <p className="rules-setup-note" role="alert">{partial}</p>}
      </>}
      actions={<ReviewToggle open={open} onToggle={onToggle} />}>
      <ul className="rules-need-updates" aria-labelledby={titleId}>
        {items.map((item) => {
          const state = lines[item.id] ?? {};
          const disabled = running || asking || !!state.busy || !!state.loading;
          return <li key={item.id} data-update={item.update.name}>
            {state.plan
              ? <FitText className="rules-need-update-line" texts={updateQuestion(t, state.plan)} />
              : <span className="rules-need-update-line">
                <span className="rules-need-update-name">{item.update.name}</span>
                {offeredVersion(item) && <span className="rules-need-update-version">{offeredVersion(item)}</span>}
              </span>}
            {state.plan && <p className="rules-need-sub">{runsLine(t, i18n.resolvedLanguage, state.plan)}</p>}
            {state.loading && <p className="rules-need-sub" role="status">{t("rulesSetup.need.updateGetting")}</p>}
            {state.failed && <p className="rules-setup-note" role="alert">{state.failed}</p>}
            <div className="rules-need-actions">
              {item.can_update && <button type="button" className="rules-need-link" aria-expanded={!!state.seeing} disabled={disabled}
                aria-label={t("rulesSetup.need.seeChangesFor", { name: item.update.name })}
                onClick={() => void seeChanges(item)}>{t(state.seeing ? "rulesSetup.need.hideChanges" : "rulesSetup.need.seeChanges")}</button>}
              {item.can_update && <Button type="button" size="sm" variant="primary" disabled={disabled}
                aria-label={t("rulesSetup.need.updateNamed", { name: item.update.name })}
                onClick={() => void update(item)}>{t("rulesSetup.need.update")}</Button>}
              <Button type="button" size="sm" variant="ghost" disabled={disabled}
                aria-label={t("rulesSetup.need.skipNamed", { name: item.update.name })}
                onClick={() => void skip(item)}>{t("rulesSetup.need.skip")}</Button>
            </div>
            {state.seeing && state.plan && <UpdateFiles plan={state.plan} />}
          </li>;
        })}
      </ul>
      {all && <div className="rules-need-update-all" role="group" aria-label={t("rulesSetup.need.updateAll")}>
        {all.shown.length > 0 && <FitText className="rules-need-update-line" texts={[
          t("rulesSetup.need.updateAllQuestion", { count: all.shown.length, tools: t("rulesSetup.need.toolCount", { count: toolCount }) }),
          t("rulesSetup.need.updateAllShort", { count: all.shown.length }),
        ]} />}
        <ul className="rules-need-updates">
          {all.shown.map(({ item, plan: shown }) => {
            const seeing = all.seeing.has(item.id);
            const runs = shown.files.some((file) => file.runs && file.change !== "removed");
            return <li key={item.id} data-update-all={shown.name}>
              <span className="rules-need-update-line">{versionLine(t, shown)}</span>
              {runs && <p className="rules-need-sub">{runsLine(t, i18n.resolvedLanguage, shown)}</p>}
              <div className="rules-need-actions">
                <button type="button" className="rules-need-link" aria-expanded={seeing}
                  aria-label={t("rulesSetup.need.seeChangesFor", { name: shown.name })}
                  onClick={() => setAll((current) => {
                    if (!current) return current;
                    const next = new Set(current.seeing);
                    if (next.has(item.id)) next.delete(item.id); else next.add(item.id);
                    return { ...current, seeing: next };
                  })}>{t(seeing ? "rulesSetup.need.hideChanges" : "rulesSetup.need.seeChanges")}</button>
              </div>
              {seeing && <UpdateFiles plan={shown} />}
            </li>;
          })}
        </ul>
        {all.leftOut.map((name) => <p key={name} className="rules-setup-note" role="alert">{t("rulesSetup.need.updateLeftOut", { name })}</p>)}
        <div className="rules-setup-actions">
          {all.shown.length > 0 && <Button type="button" size="sm" variant="primary" onClick={() => void takeAll(all)}>
            {updateAllLabel(t, all.shown.length)}</Button>}
          <Button type="button" size="sm" variant="ghost" onClick={() => setAll(null)}>{t("rulesSetup.cancel")}</Button>
        </div>
      </div>}
      {!all && updatable.length > 1 && <div className="rules-setup-actions">
        <Button type="button" size="sm" variant="primary" disabled={running || updatable.filter(idle).length === 0} onClick={() => void askAll()}>
          {updateAllLabel(t, updatable.filter(idle).length)}</Button>
      </div>}
      {allLoading && <p className="rules-need-sub" role="status">{t("rulesSetup.need.updateAllGetting")}</p>}
      {partial && <p className="rules-setup-note" role="alert">{partial}</p>}
    </Row>
  );
}

/** The files an update changes, each once, with what happens to it; a
 *  changed text file shows its lines. */
function UpdateFiles({ plan }: { readonly plan: SkillUpdatePlan }) {
  const { t } = useTranslation();
  return <RulesSetupDiffArea><div className="rules-need-update-files">
    {plan.files.map((file) => <section key={file.path} className="rules-need-change">
      {(() => { const label = t(`rulesSetup.need.updateFile_${file.change}`, { file: "__PATH__" }); const [before, after = ""] = label.split("__PATH__"); return <h3>{before}<RulesSetupFileLabel path={file.path} />{after}{file.runs && file.change !== "removed" ? ` · ${t("rulesSetup.need.updateFileRuns")}` : ""}</h3>; })()}
      {file.diff && <RulesSetupDiff diff={file.diff} exact />}
    </section>)}
  </div></RulesSetupDiffArea>;
}

/** The skill versions Wenlan took by itself (UX-SKILL-43): one plain line
 *  each with Undo. They need nothing from the person, so they sit under the
 *  rows that do and are never counted with them. */
export type DoneLine = { readonly id: string; readonly name: string; readonly at: number; readonly tool?: string; readonly tools?: readonly string[]; readonly from_ai_tool?: boolean; readonly from_library?: boolean; readonly added?: boolean; readonly answer?: "accepted" | "added" | "dismissed"; readonly changes?: TextChanges; readonly all_changes?: readonly { old?: string; new?: string }[]; readonly other_files?: readonly string[]; readonly left_out?: readonly ToolLeftOut[]; readonly earlier?: boolean };

export function daysSince(at: number): number {
  const now = new Date();
  const then = new Date(at * 1000);
  const day = (date: Date) => Date.UTC(date.getFullYear(), date.getMonth(), date.getDate());
  return Math.max(0, Math.floor((day(now) - day(then)) / 86400000));
}

/** Undo for one line of what Wenlan did by itself; the page's note says how it went. */
export function useUndoLine(raw: DoneLine, onNote: (note: ReviewNote) => void) {
  const { t } = useTranslation();
  // An AI tool's save is named as its card names it ("Muse delegate"), never by its slug.
  const line = raw.from_ai_tool ? { ...raw, name: humanName(raw.name) } : raw;
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  async function undo() {
    setBusy(true);
    try {
      await undoRulesSkillUpdate(line.id);
      onNote({ failed: false, waitingSkill: line.answer ? raw.name : undefined, message: line.answer ? t("rulesSetup.skillList.answerUndone", { name: line.name }) : line.from_library ? t(line.added ? "rulesSetup.need.undoneLibraryAdded" : "rulesSetup.need.undoneLibraryChange", { name: line.name }) : line.from_ai_tool ? t(line.added ? "rulesSetup.need.undoneAiAdded" : "rulesSetup.need.undoneAiSave", { name: line.name }) : line.tool ? t("rulesSetup.need.undoneSent", { name: line.name, tool: line.tool }) : t("rulesSetup.need.undoneUpdate", { name: line.name }) });
      await refreshRulesSetup(client, true);
    } catch (error) {
      onNote({ failed: true, message: t("rulesSetup.need.undoUpdateFailed", { name: line.name, message: isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : daemonErrorMessage(error) ?? t("rulesSetup.changeFailed") }) });
    } finally {
      setBusy(false);
    }
  }
  return { line, busy, undo };
}

/** What Wenlan did by itself (UX-SKILL-43, UX-SKILL-44): one line each, with Undo, never counted with what needs the person. */
export function TileUpdate({ line: raw, otherWaiting = false, onNote }: { readonly line: DoneLine; readonly otherWaiting?: boolean; readonly onNote: (note: ReviewNote) => void }) {
  const { t } = useTranslation();
  const { line, busy, undo } = useUndoLine(raw, onNote);
  const days = daysSince(line.at);
  const answerText = line.answer === "dismissed" ? t(otherWaiting ? "rulesSetup.need.skillLeftOutNext" : "rulesSetup.need.skillLeftOutAgent", { name: line.name }) : line.answer === "added" ? t("rulesSetup.skillList.answer_added", { name: line.name }) : undefined;
  const undoLabel = line.answer === "dismissed" ? "rulesSetup.skillList.undoDismissed" : line.answer === "added" ? "rulesSetup.skillList.undoAdded" : line.answer === "accepted" || line.from_library ? "rulesSetup.need.undoUpdateNamed" : line.from_ai_tool ? (line.added ? "rulesSetup.need.undoAiAddedNamed" : "rulesSetup.need.undoAiSaveNamed") : line.tool ? "rulesSetup.need.undoSentNamed" : "rulesSetup.need.undoUpdateNamed";
  const separator = line.answer === "dismissed" ? " " : " · ";
  return <div className="skills-tile-state" data-updated={raw.name}>
      <span>{answerText ?? (line.from_ai_tool ? t(line.added ? "rulesSetup.skillList.answer_added" : "rulesSetup.skillList.aiUpdated", { name: line.name }) : days === 0 ? t("rulesSetup.skillList.updatedToday") : t("rulesSetup.skillList.updatedDays", { count: days }))}{separator}</span>
      <button type="button" className="rules-need-link" disabled={busy} aria-label={t(undoLabel, { name: line.name })} onClick={() => void undo()}>{t("rulesSetup.need.undoUpdate")}</button>
      {(line.left_out ?? []).filter((left) => left.why === "folder_gone").map((left) => <span key={left.tool}> {t("rulesSetup.need.folderGone", { tool: left.tool })}</span>)}
    </div>;
}

/** The removal just made, kept for the Skills page the tab closes onto: the
 *  tools whose changed copy stayed come only with the answer to Remove. */
export const REMOVED_NOTE_KEY = ["skills", "removed-note"] as const;
export interface RemovedNote {
  readonly name: string; readonly undoId?: string; readonly createdAt?: number; readonly kept: readonly string[]; readonly folders?: readonly string[]; readonly tool?: string; readonly undoUnavailable?: boolean;
  readonly held?: HeldSkill; readonly local?: readonly LocalSkill[];
}

/** The removal just made, while the Skills page still shows it. */
export function useRemovedNote(): readonly RemovedNote[] {
  const note = useQuery<RemovedNote[]>({ queryKey: REMOVED_NOTE_KEY, queryFn: () => [], enabled: false, staleTime: Infinity });
  return note.data ?? [];
}

/** "Removed forget · Undo" (UX-SKILL-42): Undo is there while Wenlan still holds what it took away. */
export function TileRemoved({ name, undoId, kept = [], folders = [], recoveryPending = false, undoUnavailable = false, byHand, onNote }: {
  readonly name: string; readonly undoId?: string; readonly kept?: readonly string[]; readonly folders?: readonly string[]; readonly recoveryPending?: boolean; readonly undoUnavailable?: boolean; readonly byHand?: readonly string[]; readonly onNote: (note: ReviewNote) => void;
}) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  async function undo() {
    if (!undoId || undoUnavailable) return;
    setBusy(true);
    try {
      await undoRulesSkillUpdate(undoId);
      const removed = client.getQueryData<RemovedNote[]>(REMOVED_NOTE_KEY)?.find((item) => item.undoId === undoId);
      if (removed?.name === name && removed.undoId === undoId) {
        if (removed.held) client.setQueryData<HeldSkill[]>(HELD_SKILLS_KEY, (old) => [...(old ?? []).filter((skill) => skill.name !== name), removed.held!]);
        if (removed.local?.length) client.setQueryData<LocalSkill[]>(LOCAL_SKILLS_KEY, (old) => {
          const restored = removed.local!;
          const retained = (old ?? []).filter((skill) => !restored.some((item) => item.name === skill.name
            && item.tool === skill.tool && item.path === skill.path));
          return [...retained, ...restored];
        });
      }
      client.setQueryData<{ removed?: { id: string }[] }>(RULES_REVIEW_QUERY_KEY, (old) => old && { ...old, removed: old.removed?.filter((line) => line.id !== undoId) });
      client.setQueryData<RemovedNote[]>(REMOVED_NOTE_KEY, (old) => (old ?? []).filter((item) => item.undoId !== undoId));
      onNote({ failed: false, message: t("rulesSetup.skillList.undoneRemove", { name }) });
      await Promise.all([refreshRulesSetup(client, true, true), client.invalidateQueries({ queryKey: INSTALLED_SKILLS_KEY })]);
    } catch (error) {
      const message = isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : error instanceof Error ? error.message : daemonErrorMessage(error) ?? t("rulesSetup.changeFailed");
      const occupiedFolder = message.match(/^Something is already at (.+?)\. Move or rename that folder, then try Undo again\.$/u)?.[1];
      const recoveryFolder = message.match(/Recovery copy missing for .+?\. Tool folder: `([^`]+)`\. Partial files restored there; inspect it, then try Undo again\./u)?.[1];
      const partialCopies = message.match(/Recovery copy missing for .+?\. Tool folder: `([^`]+)`\. (\d+) tool folder\(s\) could not be restored; restore the missing skill manually, then retry Undo to clear this item\./u);
      if (occupiedFolder) {
        onNote({ failed: true, message: t("rulesSetup.skillList.undoCollision", { path: occupiedFolder }) });
      } else if (recoveryFolder) {
        onNote({ failed: true, message: t("rulesSetup.skillList.undoPartialRestore", { path: recoveryFolder }) });
        void refreshRulesSetup(client, true, true).catch(() => undefined);
        void client.invalidateQueries({ queryKey: INSTALLED_SKILLS_KEY }).catch(() => undefined);
      } else if (partialCopies) {
        onNote({ failed: true, message: t("rulesSetup.skillList.undoPartialRestoreMany", { path: partialCopies[1], count: Number(partialCopies[2]) }) });
        void refreshRulesSetup(client, true, true).catch(() => undefined);
        void client.invalidateQueries({ queryKey: INSTALLED_SKILLS_KEY }).catch(() => undefined);
      } else if (/can no longer be undone/u.test(message)) {
        client.setQueryData<RemovedNote[]>(REMOVED_NOTE_KEY, (old) => [
          ...(old ?? []).filter((note) => note.undoId !== undoId),
          { name, undoId, kept, folders, undoUnavailable: true },
        ]);
        onNote({ failed: true, message: t("rulesSetup.skillList.undoCannotRestore", { name }) });
      } else {
        onNote({ failed: true, message: t("rulesSetup.need.undoUpdateFailed", { name, message }) });
      }
    } finally {
      setBusy(false);
    }
  }
  const said = recoveryPending
    ? t("rulesSetup.skillList.recoveryPendingLine", { name })
    : byHand
      ? t("rulesSetup.skillList.removedByHandLine", { name, tools: toolList(i18n.resolvedLanguage, byHand) })
    : kept.length > 0
      ? t("rulesSetup.skillList.removedKeptLine", { name, tools: toolList(i18n.resolvedLanguage, kept) })
      : t("rulesSetup.skillList.removedLine", { name });
  function clearLine() {
    client.setQueryData<RemovedNote[]>(REMOVED_NOTE_KEY, (old) => (old ?? []).filter((item) => item.undoId !== undoId));
    client.setQueryData<RulesReviewList>(RULES_REVIEW_QUERY_KEY, (old) => old && { ...old, removed: old.removed?.filter((line) => line.id !== undoId) });
  }
  return <p className="find-skills-muted skills-list-used" role={recoveryPending ? "alert" : "status"} data-removed={name} data-recovery-pending={recoveryPending || undefined}>{said}{!byHand && folders.length > 0 && <> · {t("rulesSetup.skillList.removedFolders", { folders: folders.join(", ") })}</>}
    {undoId && !undoUnavailable && <> · <button type="button" className="rules-need-link" disabled={busy} aria-label={t(byHand ? "rulesSetup.skillList.putBackNamed" : "rulesSetup.skillList.undoRemoveNamed", { name })} onClick={() => void undo()}>{t(byHand ? "rulesSetup.skillList.putBack" : "rulesSetup.need.undoUpdate")}</button></>}
    {undoUnavailable && <> · <button type="button" className="rules-need-link" aria-label={t("rulesSetup.skillList.clearRemovedNamed", { name })} onClick={clearLine}>{t("rulesSetup.skillList.clearRemoved")}</button></>}
  </p>;
}
