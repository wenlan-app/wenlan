// SPDX-License-Identifier: AGPL-3.0-only
// The Skills page's rows of what waits for the person (UX-SKILL-42): the new
// versions of adopted skills as one row with one line per skill, and the
// skills the AI tools have that Wenlan does not hold yet as one Take in row.
import { useId, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  daemonErrorMessage, dismissRulesSkillUpdate, importLocalSkills, planRulesSkillUpdate, takeRulesSkillUpdate, undoRulesSkillUpdate,
  type LocalSkill, type RulesReviewItem, type SkillUpdatedLine, type ToolChangeSentLine, type SkillUpdatePlan,
} from "../../../lib/tauri";
import { Button } from "../settings/primitives";
import { FitText } from "./FitText";
import { HELD_SKILLS_KEY, INSTALLED_SKILLS_KEY, LOCAL_SKILLS_KEY, refusalText } from "./FindSkillsView";
import { ReviewToggle, Row } from "./NeedRow";
import type { ReviewNote } from "./RulesSetupReviews";
import { RulesSetupDiff } from "./RulesSetupDiff";
import { dropAnswered, isRulesBusy, refreshRulesSetup } from "./useRulesSetup";

export type SkillUpdateItem = RulesReviewItem & { kind: "skill_update" };

/** Update all's button: "Update both" for two, "Update all 3" for more. */
function updateAllLabel(t: TFunction, count: number): string {
  return count === 2 ? t("rulesSetup.need.updateBoth") : count === 1 ? t("rulesSetup.need.updateOne") : t("rulesSetup.need.updateAllCount", { count });
}

/** A version as people read it: a release number as it is, a commit as its first seven characters. */
export function shortVersion(revision: string): string {
  return /^[0-9a-f]{12,}$/iu.test(revision) ? revision.slice(0, 7) : revision;
}

function offeredVersion(item: SkillUpdateItem): string {
  return item.update.status.state === "available" ? shortVersion(item.update.status.revision) : "";
}

/** The plan's one question, then shorter wordings for a narrow line (UX-SKILL-41). */
export function updateQuestion(t: TFunction, plan: SkillUpdatePlan): string[] {
  const to = shortVersion(plan.to);
  const count = plan.tools.length;
  const tail = count > 0 ? [
    ...(plan.from ? [t("rulesSetup.need.updateFromTo", { name: plan.name, from: shortVersion(plan.from), to, count })] : []),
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
  return plan.from ? t("rulesSetup.need.updateFromToLine", { name: plan.name, from: shortVersion(plan.from), to })
    : t("rulesSetup.need.updateToLine", { name: plan.name, to });
}

/** Every new version of an adopted skill, as one row: one line per skill
 *  ("acpx · 0.23.0 · See changes · Update · Skip") and Update all under them.
 *  The plan downloads the version, so it is asked only on See changes or
 *  Update; Update then asks the plan's one question, and its yes takes exactly
 *  that plan. Update all asks every plan first and one question for all of
 *  them, and its yes takes exactly those. A skill Wenlan can't download offers
 *  only Skip, and says where to update it. */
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
      onNote({ failed: false, message: t("rulesSetup.need.updated", { name: shown.name, to: shortVersion(shown.to) }) });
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
            {!item.can_update && <FitText className="rules-need-sub" texts={[t("rulesSetup.need.cantDownload"), t("rulesSetup.need.cantDownloadShort")]} />}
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
  return <div className="rules-need-update-files">
    {plan.files.map((file) => <section key={file.path} className="rules-need-change">
      <h3>{t(`rulesSetup.need.updateFile_${file.change}`, { file: file.path })}{file.runs && file.change !== "removed" ? ` · ${t("rulesSetup.need.updateFileRuns")}` : ""}</h3>
      {file.diff && <RulesSetupDiff diff={file.diff} exact />}
    </section>)}
  </div>;
}

/** The skills on this computer that Wenlan doesn't hold yet, as one row:
 *  Take in opens their names, and one press takes them all in. The
 *  originals stay where they are. */
export function TakeInRow({ rowKey, skills, open, onToggle, onNote }: {
  readonly rowKey: string; readonly skills: readonly LocalSkill[]; readonly open: boolean;
  readonly onToggle: () => void; readonly onNote: (note: ReviewNote) => void;
}) {
  const { t } = useTranslation();
  const titleId = useId();
  const client = useQueryClient();
  const [refused, setRefused] = useState<{ name: string; tooLarge: boolean }[]>([]);
  const take = useMutation({
    mutationFn: (names: string[]) => importLocalSkills(names),
    onSuccess: (outcome) => {
      const failed = outcome.failed.map(([name, reason]) => ({ name, tooLarge: /(is too large to take in|is too long to show in full)/u.test(reason) }));
      setRefused(failed);
      if (outcome.imported.length) onNote({ failed: false, message: t("findSkills.localImported", { count: outcome.imported.length }) });
      void client.invalidateQueries({ queryKey: LOCAL_SKILLS_KEY });
      void client.invalidateQueries({ queryKey: INSTALLED_SKILLS_KEY });
      void client.invalidateQueries({ queryKey: HELD_SKILLS_KEY });
    },
  });
  // A skill refused for size never goes in, so it is not offered again.
  const tooLarge = new Set(refused.filter((failure) => failure.tooLarge).map((failure) => failure.name));
  const takeable = skills.filter((skill) => !tooLarge.has(skill.name));
  return (
    <Row rowKey={rowKey} titleId={titleId} open={open}
      title={[t("rulesSetup.need.takeInTitle", { count: skills.length }), t("rulesSetup.need.takeInTitleShort", { count: skills.length })]}
      extra={<FitText className="rules-need-sub rules-need-why" texts={[t("rulesSetup.need.whyTakeIn"), t("rulesSetup.need.whyTakeInShort")]} />}
      actions={<ReviewToggle open={open} onToggle={onToggle} text={t("rulesSetup.need.takeIn")} />}>
      <ul className="rules-need-rules" aria-labelledby={titleId}>
        {skills.map((skill) => <li key={skill.name} title={skill.description ?? undefined}>{skill.name}</li>)}
      </ul>
      {takeable.length > 0 && <div className="rules-setup-actions">
        <Button type="button" size="sm" variant="primary" disabled={take.isPending} onClick={() => take.mutate(takeable.map((skill) => skill.name))}>
          {take.isPending ? t("findSkills.localImporting") : t("rulesSetup.need.takeThemIn", { count: takeable.length })}</Button>
      </div>}
      {refused.map(({ name, tooLarge: large }) => <p key={name} className="rules-setup-note">{t(large ? "findSkills.localTooLarge" : "findSkills.localFailed", { name })}</p>)}
      {take.isError && <p className="rules-setup-note" role="alert">{t("findSkills.localImportFailed", { message: refusalText(take.error, t) })}</p>}
    </Row>
  );
}

/** The skill versions Wenlan took by itself (UX-SKILL-43): one plain line
 *  each with Undo. They need nothing from the person, so they sit under the
 *  rows that do and are never counted with them. */
type DoneLine = { readonly id: string; readonly name: string; readonly texts: readonly string[]; readonly undo: string; readonly undone: string };

/** What Wenlan did by itself (UX-SKILL-43, UX-SKILL-44): one line each, with Undo, never counted with what needs the person. */
export function UpdatedLines({ lines, sent = [] }: { readonly lines: readonly SkillUpdatedLine[]; readonly sent?: readonly ToolChangeSentLine[] }) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState<string>();
  const [note, setNote] = useState<ReviewNote>();
  const rows: DoneLine[] = [
    ...lines.map((line) => ({ id: line.id, name: line.name, undo: t("rulesSetup.need.undoUpdateNamed", { name: line.name }), undone: t("rulesSetup.need.undoneUpdate", { name: line.name }), texts: [
      t("rulesSetup.need.updatedBySelf", { name: line.name, to: shortVersion(line.to), count: line.tools.length }),
      t("rulesSetup.need.updatedBySelfShort", { name: line.name, to: shortVersion(line.to) }),
      t("rulesSetup.need.updatedBySelfShortest", { name: line.name }),
    ] })),
    ...sent.map((line) => ({ id: line.id, name: line.name, undo: t("rulesSetup.need.undoSentNamed", { name: line.name }), undone: t("rulesSetup.need.undoneSent", { name: line.name, tool: line.tool }), texts: [
      t("rulesSetup.need.sentBySelf", { name: line.name, tool: line.tool, count: line.tools.length }),
      t("rulesSetup.need.sentBySelfShort", { name: line.name, count: line.tools.length }),
      t("rulesSetup.need.sentBySelfShortest", { name: line.name }),
    ] })),
  ];
  async function undo(line: DoneLine) {
    setBusy(line.id);
    try {
      await undoRulesSkillUpdate(line.id);
      setNote({ failed: false, message: line.undone });
      await refreshRulesSetup(client, true);
    } catch (error) {
      setNote({ failed: true, message: t("rulesSetup.need.undoUpdateFailed", { name: line.name, message: isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : daemonErrorMessage(error) ?? t("rulesSetup.changeFailed") }) });
    } finally {
      setBusy(undefined);
    }
  }
  if (!rows.length && !note) return null;
  return (
    <div className="rules-updated">
      {rows.length > 0 && <ul className="rules-updated-lines">
        {rows.map((line) => (
          <li key={line.id} data-updated={line.name}>
            <FitText as="span" className="rules-updated-text" texts={line.texts} />
            <button type="button" className="rules-need-link" disabled={busy !== undefined}
              aria-label={line.undo} onClick={() => void undo(line)}>
              {t("rulesSetup.need.undoUpdate")}</button>
          </li>
        ))}
      </ul>}
      {note && <p className="rules-setup-note" role={note.failed ? "alert" : "status"}>{note.message}</p>}
    </div>
  );
}
