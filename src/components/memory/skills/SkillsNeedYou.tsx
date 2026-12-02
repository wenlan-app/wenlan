// SPDX-License-Identifier: AGPL-3.0-only
// The Skills page's rows of what waits for the person (UX-SKILL-42): the new
// versions of adopted skills as one row with one line per skill, and the
// skills the AI tools have that Wenlan does not hold yet as one Take in row.
import { useId, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  daemonErrorMessage, dismissRulesSkillUpdate, importLocalSkills, planRulesSkillUpdate, takeRulesSkillUpdate,
  type LocalSkill, type RulesReviewItem, type SkillUpdatePlan,
} from "../../../lib/tauri";
import { Button } from "../settings/primitives";
import { FitText } from "./FitText";
import { HELD_SKILLS_KEY, INSTALLED_SKILLS_KEY, LOCAL_SKILLS_KEY, refusalText } from "./FindSkillsView";
import { ReviewToggle, Row } from "./NeedRow";
import type { ReviewNote } from "./RulesSetupReviews";
import { RulesSetupDiff } from "./RulesSetupDiff";
import { dropAnswered, isRulesBusy, refreshRulesSetup } from "./useRulesSetup";

export type SkillUpdateItem = RulesReviewItem & { kind: "skill_update" };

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

/** Every new version of an adopted skill, as one row: one line per skill
 *  ("acpx · 0.23.0 · See changes · Update · Skip") and Update all under them.
 *  The plan downloads the version, so it is asked only on See changes or
 *  Update; Update then asks the plan's one question, and its yes takes exactly
 *  that plan. A skill Wenlan can't download offers only Skip. */
export function UpdatesRow({ rowKey, items, open, onToggle, onNote }: {
  readonly rowKey: string; readonly items: readonly SkillUpdateItem[]; readonly open: boolean;
  readonly onToggle: () => void; readonly onNote: (note: ReviewNote) => void;
}) {
  const { t } = useTranslation();
  const titleId = useId();
  const client = useQueryClient();
  const [lines, setLines] = useState<Record<string, LineState>>({});
  const [progress, setProgress] = useState<{ at: number; count: number } | null>(null);
  const [allFailed, setAllFailed] = useState<string | null>(null);
  const patch = (id: string, next: Partial<LineState>) => setLines((current) => ({ ...current, [id]: { ...current[id], ...next } }));
  const failure = (error: unknown) => isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : daemonErrorMessage(error) ?? t("rulesSetup.changeFailed");
  const updatable = items.filter((item) => item.can_update);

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

  /** One plan and one yes per skill, in order; a skill that fails keeps its line. */
  async function updateAll() {
    setAllFailed(null);
    let done = 0;
    for (const [index, item] of updatable.entries()) {
      setProgress({ at: index + 1, count: updatable.length });
      const shown = lines[item.id]?.plan ?? await plan(item);
      if (shown && await take(item, shown)) done += 1;
    }
    setProgress(null);
    if (done === updatable.length) onNote({ failed: false, message: t("rulesSetup.need.updatedAll", { count: done }) });
    else setAllFailed(t("rulesSetup.need.updatedSome", { done, count: updatable.length }));
    await refreshRulesSetup(client, true);
  }

  const running = progress !== null;
  return (
    <Row rowKey={rowKey} titleId={titleId} title={t("rulesSetup.skillUpdateCount", { count: items.length })} open={open}
      extra={<>
        <FitText className="rules-need-sub rules-need-why" texts={[t(items.length === 1 ? "rulesSetup.need.whySkillUpdate" : "rulesSetup.need.whySkillUpdates")]} />
        {progress && <p className="rules-need-sub" role="status">{t("rulesSetup.need.updating", progress)}</p>}
        {allFailed && !open && <p className="rules-setup-note" role="alert">{allFailed}</p>}
      </>}
      actions={<ReviewToggle open={open} onToggle={onToggle} />}>
      <ul className="rules-need-updates" aria-labelledby={titleId}>
        {items.map((item) => {
          const state = lines[item.id] ?? {};
          const disabled = running || !!state.busy || !!state.loading;
          return <li key={item.id} data-update={item.update.name}>
            {state.plan
              ? <FitText className="rules-need-update-line" texts={updateQuestion(t, state.plan)} />
              : <span className="rules-need-update-line">
                <span className="rules-need-update-name">{item.update.name}</span>
                {offeredVersion(item) && <span className="rules-need-update-version">{offeredVersion(item)}</span>}
              </span>}
            {state.plan && <p className="rules-need-sub">{runsLine(t, undefined, state.plan)}</p>}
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
      {updatable.length > 1 && <div className="rules-setup-actions">
        <Button type="button" size="sm" variant="primary" disabled={running} onClick={() => void updateAll()}>{t("rulesSetup.need.updateAll")}</Button>
      </div>}
      {allFailed && <p className="rules-setup-note" role="alert">{allFailed}</p>}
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
