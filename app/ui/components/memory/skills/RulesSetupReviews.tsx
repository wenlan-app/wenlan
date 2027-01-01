// SPDX-License-Identifier: AGPL-3.0-only
import { Fragment, useId, useState } from "react";
import { createPortal } from "react-dom";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import i18next, { type TFunction } from "i18next";
import {
  applyPersonalRulePlan, applyRulesReview, applyRulesSettings, declinePageRuleMerge, dismissRulesSkillUpdate, previewRulesReview, reviewRulesSkill,
  type PullbackAction, type PullbackCard, type PullbackDecision, type PullbackPreview, type RulesSettingsPlan,
  type PersonalRulePlan, type PersonalRulesOverview, type RulesReviewItem, type RulesReviewList, type RulesSetupStatus, type RulesSkillProposal, type RulesSkillReviewRequest, type RulesSkillReviewResult,
} from "../../../lib/tauri";
import { ConfirmDialog } from "../../ConfirmDialog";
import { Button } from "../settings/primitives";
import { dropAnswered, isRulesBusy, refreshRulesSetup } from "./useRulesSetup";
import { RulesSetupDiff, RulesSetupDiffArea, RulesSetupPathText } from "./RulesSetupDiff";
import { SkippedToolReasons } from "./SkippedToolReasons";
import { targetAgentId, targetDisplayName, toolDisplayName } from "./RulesToolsHeader";
import { humanName, rulesSetupFileLabel, rulesSetupMessage, rulesSetupName, rulesSetupNotice, skillPathTool, toolItemKind, toolList, toolListsToFit } from "./rulesSetupText";
import { postTeamFollowNotice, useRulesOverview } from "./RulesStoreList";
import { isCommit } from "./SkillsNeedYou";
import "./rulesSetup.css";

/** The daemon's refusal of a yes that no longer fits what was shown; the change stays. */
const WAITING_PLAN_OUT_OF_DATE = "Your rules or AI tools changed after this was suggested, so nothing was changed. This change is still waiting. It can be suggested again, or you can say no to it on the Rules page.";
/** The daemon's refusal when the skipped tools changed after the preview; it is shown in the person's language. */
const SKIPPED_CHANGED_AFTER_PREVIEW = "A tool was reviewed after this preview";

type OtherReviewItem = Exclude<RulesReviewItem, { kind: "tool_edit" | "personal_plan" }>;

/** What an answer did, or why it failed, for a list that shows it where the answered row was. */
export interface ReviewNote {
  readonly failed: boolean;
  readonly message: string;
  /** The skill the note says is waiting again: the note goes once it is answered. */
  readonly waitingSkill?: string;
}

/** A card opened in place inside a row of the Rules page's one list (UX-SKILL-25):
 *  the row's own title names it, and what an answer did goes to the list. */
export interface ReviewEmbedding {
  readonly labelledBy: string;
  readonly onNote: (note: ReviewNote) => void;
}

export function RulesSetupReviews({ review, embedded }: { readonly review: RulesReviewList; readonly embedded?: ReviewEmbedding }) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState<string | null>(null);
  const [preview, setPreview] = useState<{ decision: PullbackDecision; result: PullbackPreview; label: string; done?: string } | null>(null);
  const [ownFeedback, setOwnFeedback] = useState<ReviewNote | null>(null);
  // What an answer did, shown where its card was, since the card itself goes away.
  const [ownAnswered, setOwnAnswered] = useState<{ index: number; message: string } | null>(null);
  // Opened in place, the row goes away with its answer: the list keeps the note.
  const setFeedback = (note: ReviewNote | null) => { if (embedded && note) embedded.onNote(note); else setOwnFeedback(note); };
  const setAnswered = (note: { index: number; message: string } | null) => {
    if (embedded && note) embedded.onNote({ failed: false, message: note.message }); else setOwnAnswered(note);
  };
  const feedback = embedded ? null : ownFeedback;
  const answered = embedded ? null : ownAnswered;

  type OtherPreview = { id: string; label: string; details?: React.ReactNode; apply: () => Promise<unknown> };
  const [otherPreview, setOtherPreviewState] = useState<OtherPreview | null>(null);
  // On the Rules page a settings change or a skill update is answered by the
  // button pressed: its card already shows what it changes. A skill proposal
  // always shows what each tool gets first (UX-SKILL-16): its own row on the
  // Rules page does that before its buttons, and here the preview asks.
  const setOtherPreview = (next: OtherPreview, oneTap: boolean) => { if (embedded && oneTap) void applyOther(next); else setOtherPreviewState(next); };
  const failure = (error: unknown, fallback: "rulesSetup.previewFailed" | "rulesSetup.changeFailed") =>
    t(isRulesBusy(error) ? "rulesSetup.busyNothingChanged" : fallback);

  async function prepareOther(item: OtherReviewItem, action: PullbackAction, label: string) {
    setBusy(item.id);
    setFeedback(null);
    setAnswered(null);
    try {
      if (item.kind === "settings") {
        setOtherPreview({ id: item.id, label, details: <SettingsChanges plan={item.plan} />,
          apply: () => applyRulesSettings(item.plan.token) }, true);
      } else if (item.kind === "skill_update") {
        setOtherPreview({ id: item.id, label, apply: () => dismissRulesSkillUpdate(item.id) }, true);
      } else {
        const proposal = item.proposal;
        const scope = action === "all_tools" ? { kind: "shared" as const }
          : proposal.origin.kind !== "agent" ? { kind: "tool" as const, tool: proposal.origin.tool }
          : proposal.scope;
        const request: RulesSkillReviewRequest = { id: proposal.id, action: "dismiss" };
        let details: React.ReactNode;
        let writesNothing = false;
        if (action !== "dismiss") {
          const result = await reviewRulesSkill({ id: proposal.id, action: "preview", scope });
          if (result.status !== "review_preview" || result.delivery.blocked.length) throw new Error("Skill review is blocked");
          // The same plain lines as the Rules page: the tools it reaches and
          // what it replaces or removes, never a raw file mode (UX-SKILL-16).
          // Keep in one tool reaches that tool only, so its line says "Updates".
          const { reaches, lines } = skillConsequences(t, i18n.resolvedLanguage, humanName(proposal.name), result,
            action === "all_tools" ? "rulesSetup.need.skillReaches" : "rulesSetup.need.updates");
          const shown = [...reaches.slice(0, 1), ...lines];
          details = shown.length ? <ul className="rules-setup-files">
            {shown.map((line) => <li key={line}>{line}</li>)}
          </ul> : undefined;
          writesNothing = !result.delivery.files.length && !result.delivery.cleared_overrides?.length;
          Object.assign(request, { action: "accept", scope, token: result.delivery.token });
        }
        // Keeping it in the one tool it already lives in, when that writes
        // nothing, answers in one tap, as on the Rules page.
        setOtherPreview({ id: item.id, label, details, apply: () => reviewRulesSkill(request) }, action === "tool_only" && writesNothing);
      }
    } catch (error) {
      setFeedback({ failed: true, message: failure(error, "rulesSetup.previewFailed") });
      await refreshRulesSetup(client, true);
    } finally {
      setBusy(null);
    }
  }

  async function confirmOther() {
    if (!otherPreview) return;
    const chosen = otherPreview;
    setOtherPreviewState(null);
    await applyOther(chosen);
  }

  async function applyOther(chosen: OtherPreview) {
    setBusy(chosen.id);
    try {
      const result = await chosen.apply();
      const report = result && typeof result === "object" ? "delivery" in result ? result.delivery : result : undefined;
      const blocked = !!report && typeof report === "object" && "blocked" in report && Array.isArray(report.blocked) && report.blocked.length > 0;
      // A partly blocked answer leaves its row: what is still blocked waits there.
      if (blocked) setFeedback({ failed: false, message: t("rulesSetup.reviewRemaining") });
      else await dropAnswered(client, (item) => item.id === chosen.id);
    } catch (error) {
      setFeedback({ failed: true, message: failure(error, "rulesSetup.changeFailed") });
    } finally {
      await refreshRulesSetup(client, true);
      setBusy(null);
    }
  }

  async function prepare(decision: PullbackDecision, label: string, done?: string) {
    setBusy(decision.id);
    setFeedback(null);
    setAnswered(null);
    try {
      setPreview({ decision, result: await previewRulesReview(decision), label, done });
    } catch (error) {
      setFeedback({ failed: true, message: failure(error, "rulesSetup.previewFailed") });
      await refreshRulesSetup(client);
    } finally {
      setBusy(null);
    }
  }

  async function confirm() {
    if (!preview) return;
    const { decision, done } = preview;
    const index = review.items.findIndex((item) => item.id === decision.id);
    setBusy(decision.id);
    setPreview(null);
    let confirmation: string | undefined;
    try {
      const result = await applyRulesReview(decision);
      postTeamFollowNotice(client, result.team);
      if (result.blocked.length) setFeedback({ failed: false, message: t("rulesSetup.reviewRemaining") });
      else {
        confirmation = done;
        await dropAnswered(client, (item) => item.id === decision.id);
      }
    } catch (error) {
      setFeedback({ failed: true, message: failure(error, "rulesSetup.changeFailed") });
    } finally {
      await refreshRulesSetup(client);
      setBusy(null);
    }
    if (confirmation) setAnswered({ index, message: confirmation });
  }

  const currentItem = preview && review.items.find((item) => item.id === preview.decision.id);
  const currentReview = currentItem?.kind === "tool_edit" ? currentItem.card : null;
  const currentOther = otherPreview && review.items.some((item) => item.id === otherPreview.id);
  const confirmation = answered && <p className="rules-setup-note" role="status">{answered.message}</p>;
  return (
    <>
      {review.items.map((item, index) => <Fragment key={item.id}>
        {answered?.index === index && confirmation}
        {item.kind === "personal_plan" ? (
          <PersonalRuleReview plan={item.plan} labelledBy={embedded?.labelledBy} />
        ) : item.kind === "tool_edit" ? (
          <ReviewCard card={item.card} answers={item.answers} tools={review.review_tools} toolIds={reviewItemTools(item, review)} labelledBy={embedded?.labelledBy}
            busy={busy !== null || !!currentReview || !!currentOther} onChoice={(decision, label, done) => void prepare(decision, label, done)} />
        ) : (
          <OtherReviewCard item={item} toolName={review.review_tools[item.id]?.name} toolIds={reviewItemTools(item, review)} labelledBy={embedded?.labelledBy} busy={busy !== null || !!currentReview || !!currentOther}
            onChoice={(action, label) => void prepareOther(item, action, label)} />
        )}
      </Fragment>)}
      {answered && answered.index >= review.items.length && confirmation}
      {currentOther && otherPreview && createPortal(
        <ConfirmDialog tone="neutral" message={t("rulesSetup.reviewTitle")} details={otherPreview.details}
          confirmLabel={otherPreview.label} cancelLabel={t("rulesSetup.cancel")}
          onAnswer={(yes) => { if (yes) void confirmOther(); else setOtherPreviewState(null); }} />, document.body,
      )}
      {feedback && <p className="rules-setup-note" role={feedback.failed ? "alert" : "status"}>{feedback.message}</p>}
      {preview && currentReview && createPortal(
        <ConfirmDialog
          tone="neutral"
          message={t("rulesSetup.reviewTitle")}
          details={<>
            {preview.result.plan_codes?.length ? (
              <ul className="rules-setup-files">{preview.result.plan_codes.map((notice, index) => (
                <li key={index}>{rulesSetupNotice(t, i18n.language, notice)}</li>
              ))}</ul>
            ) : <p className="rules-setup-reason">{rulesSetupMessage(t)}</p>}
            <ul className="rules-setup-files">{(preview.decision.file ? [preview.decision.file] : currentReview.files).map((file) => (
              <li key={file}>{rulesSetupFileLabel(t, review.review_tools[file], file)}</li>
            ))}</ul>
            <RulesSetupDiff diff={preview.result.diff} codes={preview.result.diff_codes} />
          </>}
          confirmLabel={preview.decision.action === "revert" ? t("rulesSetup.restore") : preview.label}
          cancelLabel={t("rulesSetup.cancel")}
          onAnswer={(yes) => { if (yes) void confirm(); else setPreview(null); }}
        />, document.body,
      )}
    </>
  );
}

/** How a plan reads: its kind of change, and the one rule a single read-when-needed change is about. */
function planShape(plan: PersonalRulePlan) {
  const onlyReadWhenNeeded = plan.changes.length > 0 && plan.changes.every(({ layer }) => layer?.kind === "read_when_needed");
  const single = onlyReadWhenNeeded && plan.changes.length === 1 ? readWhenNeededKind(plan.changes[0]) : undefined;
  const singleWhen = single ? readWhenNeededWhen(single === "remove" ? plan.changes[0].before : plan.changes[0].after) : "";
  return { onlyReadWhenNeeded, single, singleWhen };
}

/** A plan's title, on its card and on its row in the one list. */
export function planTitle(t: TFunction, plan: PersonalRulePlan, row = false): string {
  const { single, singleWhen } = planShape(plan);
  if (plan.page_merge) return t(row ? "rulesSetup.need.movePages" : "rulesSetup.movePageRules", { count: plan.page_merge.rule_count });
  if (plan.removes_heading) return t("rulesSetup.removeHeadingTitle");
  if (single && singleWhen) return t(`rulesSetup.readWhenNeededTitle.${single}`, { when: singleWhen });
  // On its row, a plan an AI tool made says which tool; the card says it under its title.
  // No tool brand: the tools it reaches are named under the title (UX-SKILL-55).
  if (row && plan.proposer) {
    const changes = sharedChangeCount(plan);
    return changes > 0 ? t("rulesSetup.need.suggestsShared", { count: changes }) : t("rulesSetup.need.suggests");
  }
  return t("rulesSetup.reviewPersonalRule");
}

/** How many rules a plan changes when every change is to the shared rules, else 0. */
export function sharedChangeCount(plan: PersonalRulePlan): number {
  if (plan.page_merge || plan.removes_heading || !plan.changes.length) return 0;
  if (!plan.changes.every(({ layer }) => !layer || layer.kind === "shared")) return 0;
  const counts = plan.changes.reduce((sum, change) => addCounts(sum, ruleLineCounts(change.diff)), NO_COUNTS);
  return counts.updated + counts.added + counts.removed;
}

/** The yes and no of a plan, named for what it does. */
export function planAnswers(t: TFunction, plan: PersonalRulePlan, row = false): { apply: string; no: string } {
  const { single } = planShape(plan);
  const move = !!plan.page_merge;
  return {
    apply: t(move ? "rulesSetup.moveRules" : plan.removes_heading ? "rulesSetup.removeHeading" : single === "add" ? "rulesSetup.addRule"
      : single === "remove" ? "rulesSetup.removeRule" : row ? "rulesSetup.need.apply" : "rulesSetup.applyPersonalRule"),
    no: t(move ? "rulesSetup.keepPageRules" : plan.removes_heading ? "rulesSetup.keepHeading" : "rulesSetup.no"),
  };
}

/** The tools a plan updates (by rules target id): what each change reaches,
 *  less the tools it leaves as they are. */
export function planReachTools(plan: PersonalRulePlan): string[] {
  const skipped = new Set((plan.skipped_tools ?? []).map(({ tool }) => tool));
  const kept = new Set(plan.kept_tools ?? []);
  return [...new Set(plan.changes.flatMap((change) => change.affected_tools ?? []))].filter((tool) => !skipped.has(tool) && !kept.has(tool));
}

/** The tools a plan's "Also does" steps reach, by the id review items and tool chips use. */
export function planAlsoTools(plan: PersonalRulePlan): Set<string> {
  return new Set((plan.also_does ?? []).map((step) => targetAgentId(step.tool)));
}

/** One line per "Also does" step. A step the app knows reads in the person's
 *  language; any other shows the daemon's own line, its paths hidden (UX-SKILL-40). */
export function AlsoDoesLines({ plan, className = "rules-setup-files" }: { readonly plan: PersonalRulePlan; readonly className?: string }) {
  const { t } = useTranslation();
  if (!plan.also_does?.length) return null;
  return <ul className={className} data-testid="also-does">{plan.also_does.map((step, index) => (
    <li key={`${step.tool}:${index}`} data-also="">{step.kind === "put_back_removed_file"
      ? t("rulesSetup.need.alsoPutBack", { tool: targetDisplayName(step.tool) })
      : <RulesSetupPathText text={step.line} />}</li>
  ))}</ul>;
}

/** Short lines that say what a plan changes, from the plan's own changes. */
export function planParts(t: TFunction, language: string | undefined, plan: PersonalRulePlan): string[] {
  const { single } = planShape(plan);
  if (plan.page_merge || plan.removes_heading || single) return [];
  const sharedChanges = plan.changes.filter(({ layer }) => !layer || layer.kind === "shared");
  const toolChanges = plan.changes.filter(({ layer }) => layer?.kind === "tool");
  const tools = [...new Set(toolChanges.flatMap(({ layer }) => layer?.kind === "tool" ? [targetDisplayName(layer.tool)] : []))];
  const readWhenNeeded = plan.changes.filter(({ layer }) => layer?.kind === "read_when_needed");
  // Each part says what it does to the rules: so many updated, added or removed.
  const counted = (changes: typeof plan.changes) => {
    const words = changeWords(t, changes.reduce((sum, change) => addCounts(sum, ruleLineCounts(change.diff)), NO_COUNTS));
    return words && changes.some(({ diff }) => hidesPlainText(diff)) ? [words, t("rulesSetup.need.otherText")].join(t("rulesSetup.need.countSep")) : words;
  };
  const shared = counted(sharedChanges);
  const sections = sharedChanges.reduce((sum, change) => sum + sectionsChanged(change), 0);
  const ownWords = counted(toolChanges);
  const rwn = readWhenNeeded.reduce((sum, change) => {
    const kind = readWhenNeededKind(change);
    return addCounts(sum, { updated: kind === "edit" ? 1 : 0, added: kind === "add" ? 1 : 0, removed: kind === "remove" ? 1 : 0 });
  }, NO_COUNTS);
  return [
    ...(shared ? [t("rulesSetup.need.partShared", { changes: shared })] : sections ? [t("rulesSetup.need.partSharedSections", { count: sections })] : []),
    ...(tools.length ? [t("rulesSetup.need.partTools", { tools: toolList(language, tools), changes: ownWords || t("rulesSetup.need.partChanged") })] : []),
    ...(readWhenNeeded.length ? [t("rulesSetup.need.partReadWhenNeeded", { changes: changeWords(t, rwn) })] : []),
  ];
}

interface RuleCounts { readonly updated: number; readonly added: number; readonly removed: number }
const NO_COUNTS: RuleCounts = { updated: 0, added: 0, removed: 0 };
const addCounts = (a: RuleCounts, b: RuleCounts): RuleCounts => ({ updated: a.updated + b.updated, added: a.added + b.added, removed: a.removed + b.removed });

/** How many rules a diff updates, adds and removes. A rule is a list item; in
 *  each changed place a removed rule and an added one pair up as an update. */
export function ruleLineCounts(diff: string): RuleCounts {
  const rule = /^\s*(?:[-*+]|\d+[.)])\s+\S/u;
  let counts = NO_COUNTS;
  let added = 0;
  let removed = 0;
  const flush = () => {
    const updated = Math.min(added, removed);
    counts = addCounts(counts, { updated, added: added - updated, removed: removed - updated });
    added = 0;
    removed = 0;
  };
  for (const line of diff.split("\n")) {
    if (line.startsWith("+++") || line.startsWith("---")) continue;
    if (line.startsWith("@@")) { flush(); continue; }
    if (line.startsWith("+") && rule.test(line.slice(1))) added += 1;
    else if (line.startsWith("-") && rule.test(line.slice(1))) removed += 1;
  }
  flush();
  return counts;
}

/** Whether a diff adds or removes plain text the rule counts leave out. A line
 *  that goes on from the list item right above it is part of that rule. */
export function hidesPlainText(diff: string): boolean {
  return ["+", "-"].some((sign) => {
    let inRule = false;
    return diff.split("\n").some((line) => {
      if (/^(?:\+\+\+|---)/u.test(line)) return false;
      const text = line.slice(1);
      if (line.startsWith("@@") || !text.trim()) { inRule = false; return false; }
      if (!line.startsWith(sign) && !line.startsWith(" ")) return false;
      if (/^\s*(?:[-*+]|\d+[.)])\s+\S/u.test(text)) { inRule = true; return false; }
      if (/^\s*#/u.test(text)) { inRule = false; return false; }
      return !inRule && line.startsWith(sign);
    });
  });
}

/** "3 updated, 1 added, 2 removed", leaving out what is none; empty for none at all. */
function changeWords(t: TFunction, counts: RuleCounts): string {
  return [
    ...(counts.updated ? [t("rulesSetup.need.countUpdated", { count: counts.updated })] : []),
    ...(counts.added ? [t("rulesSetup.need.countAdded", { count: counts.added })] : []),
    ...(counts.removed ? [t("rulesSetup.need.countRemoved", { count: counts.removed })] : []),
  ].join(t("rulesSetup.need.countSep"));
}

/** How many `## ` sections of the rules one change touches; without the
 *  texts before and after, how many places its diff changes. */
function sectionsChanged(change: PersonalRulePlan["changes"][number]): number {
  if (change.before !== undefined && change.after !== undefined) {
    const sections = (text: string) => {
      const found = new Map<string, string>();
      for (const part of text.replace(/\r\n?/gu, "\n").split(/^(?=## )/mu)) {
        const key = part.startsWith("## ") ? part.split("\n", 1)[0].trim() : "";
        found.set(key, `${found.get(key) ?? ""}${part}`.trim());
      }
      return found;
    };
    const before = sections(change.before);
    const after = sections(change.after);
    const changed = [...new Set([...before.keys(), ...after.keys()])].filter((key) => before.get(key) !== after.get(key)).length;
    if (changed) return changed;
  }
  return change.diff.match(/^@@/gmu)?.length ?? (change.diff.trim() ? 1 : 0);
}

/** Apply or decline one plan. The app shows a plan's "Also does" steps, so Apply takes them too. */
/** One path spelling on every system: Windows writes `\`, the others `/`. */
const slashed = (path: string) => path.replace(/\\/g, "/");

/** Whether a plan's "Also does" puts back this card's removed file: the same
 *  tool, and its line names the same file as a whole word. The step carries
 *  no path of its own, so the line is read with either slash. Another removed
 *  file of that tool keeps its own row. */
export function putsBackFile(plan: PersonalRulePlan, file: string, toolId: string | undefined): boolean {
  const name = slashed(file);
  return (plan.also_does ?? []).some((step) => {
    if (step.kind !== "put_back_removed_file" || targetAgentId(step.tool) !== toolId) return false;
    const line = slashed(step.line);
    let at = line.indexOf(name);
    for (; at >= 0; at = line.indexOf(name, at + 1)) {
      const before = at === 0 ? " " : line[at - 1];
      const after = line[at + name.length] ?? " ";
      if (/\s/.test(before) && /\s/.test(after)) return true;
    }
    return false;
  });
}

/** Whether answering this plan answers that item too: the plan itself, and on
 *  Apply each removed file its "Also does" steps put back. */
function answeredWithPlan(plan: PersonalRulePlan, apply: boolean, item: RulesReviewItem, list: RulesReviewList): boolean {
  if (item.kind === "personal_plan") return item.plan.id === plan.id;
  return apply && item.kind === "tool_edit" && item.card.reason_code === "rule_file_removed" && item.card.files.length > 0
    && item.card.files.every((file) => putsBackFile(plan, file, list.review_tools[file]?.id));
}

/** All a plan shows, without which one it is and who suggested it. */
const planShown = (plan: PersonalRulePlan) => JSON.stringify({ ...plan, id: "", proposer: "", expires_at: 0 });

/** `same`: other waiting plans that say exactly the same; they are left out
 *  with the answer. When the shown one is out of date, Apply takes one of
 *  them that shows exactly the same. */
export function usePlanAnswer(plan: PersonalRulePlan, same: readonly PersonalRulePlan[] = []) {
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<"rulesSetup.waitingPlanOutOfDate" | "rulesSetup.skippedChangedAfterPreview" | "rulesSetup.changeFailed" | "rulesSetup.busyNothingChanged" | false>(false);
  async function answer(apply: boolean) {
    setBusy(true);
    setFailed(false);
    try {
      let answered = plan;
      if (apply) {
        const twins = same.filter((twin) => planShown(twin) === planShown(plan));
        const applyFirst = async (): Promise<Awaited<ReturnType<typeof applyPersonalRulePlan>>> => {
          try {
            return await applyPersonalRulePlan(answered, true);
          } catch (error) {
            const next = String(error).includes(WAITING_PLAN_OUT_OF_DATE) && twins.shift();
            if (!next) throw error;
            answered = next;
            return applyFirst();
          }
        };
        postTeamFollowNotice(client, (await applyFirst())?.team);
      } else await declinePageRuleMerge(plan.id);
      // The same proposal made again is answered with it, so it does not come back.
      for (const { id } of [plan, ...same]) {
        if (id !== answered.id) await declinePageRuleMerge(id).catch(() => undefined);
      }
      // Answered: the row leaves now, not after the next read.
      await dropAnswered(client, (item, list) => answeredWithPlan(plan, apply, item, list));
    } catch (error) {
      // A tool reviewed after the preview changes who gets the change, so the
      // card says that instead of the generic failure (UX-SKILL-39).
      setFailed(String(error).includes(WAITING_PLAN_OUT_OF_DATE) ? "rulesSetup.waitingPlanOutOfDate"
        : String(error).includes(SKIPPED_CHANGED_AFTER_PREVIEW) ? "rulesSetup.skippedChangedAfterPreview"
        : isRulesBusy(error) ? "rulesSetup.busyNothingChanged" : "rulesSetup.changeFailed");
    } finally {
      await refreshRulesSetup(client);
      setBusy(false);
    }
  }
  return { busy, failed, answer };
}

export function PersonalRuleReview({ plan, labelledBy }: { readonly plan: PersonalRulePlan; readonly labelledBy?: string }) {
  const { t } = useTranslation();
  const heading = useId();
  const { busy, failed, answer } = usePlanAnswer(plan);
  const labels = planAnswers(t, plan);
  return <article className={labelledBy ? "rules-setup-review is-embedded" : "rules-setup-review"} aria-labelledby={labelledBy ?? heading}>
    {!labelledBy && <h2 id={heading}>{planTitle(t, plan)}</h2>}
    {labelledBy ? <RulesSetupDiffArea><PersonalRuleDetails plan={plan} /></RulesSetupDiffArea> : <PersonalRuleDetails plan={plan} />}
    {!!plan.blocked_tools.length && <p>{t("rulesSetup.reviewRemaining")}</p>}
    <div className="rules-setup-actions">
      <Button type="button" variant="primary" disabled={busy || !!plan.blocked_tools.length} onClick={() => void answer(true)}>{labels.apply}</Button>
      <Button type="button" disabled={busy} onClick={() => void answer(false)}>{labels.no}</Button>
    </div>
    {failed && <p className="rules-setup-note" role="alert">{t(failed)}</p>}
  </article>;
}

/** What a plan's card shows between its title and its buttons: who proposed
 *  it, who it reaches, the exact text, its "Also does" steps, and the tools it
 *  leaves as they are. */
/** `inRow`: the plan's row on the Rules page shows it. Its title already names
 *  who proposed it and its lines the "Also does" steps, so each change is
 *  labelled by where it goes and the tools it reaches are named. */
export function PersonalRuleDetails({ plan, inRow = false }: { readonly plan: PersonalRulePlan; readonly inRow?: boolean }) {
  const { t, i18n } = useTranslation();
  const move = plan.page_merge;
  const { onlyReadWhenNeeded, single, singleWhen } = planShape(plan);
  // How many AI tools the change reaches: the union of what each change says it affects.
  const reachTools = [...new Set(plan.changes.flatMap((change) => change.affected_tools ?? []))];
  const reach = reachTools.length;
  // Tools that keep their own version get no shared change; the card names them
  // and never claims every tool (UX-SKILL-37).
  const kept = plan.kept_tools ?? [];
  const skipped = (plan.skipped_tools ?? []).map(({ tool }) => tool);
  // A skipped tool is left as it is, so the card never says every tool either.
  const effect = onlyReadWhenNeeded ? "rulesSetup.readWhenNeededEffect"
    : !kept.length && !skipped.length ? "rulesSetup.personalRuleEffect"
    : reach > 0 ? "rulesSetup.personalRuleEffectOthers" : "rulesSetup.personalRuleEffectNone";

  return <>
    {plan.proposer && !inRow && <p>{t("rulesSetup.proposedBy", { agent: toolDisplayName(plan.proposer) })}</p>}
    {plan.base_changed && <p>{t("rulesSetup.baseChanged", { agent: toolDisplayName(plan.proposer ?? "") })}</p>}
    {plan.base_conflict && <p>{t("rulesSetup.baseConflict")}</p>}
    {/* On its row the closed line already names the tools it updates. */}
    {!move && reach > 0 && !inRow && <p className="rules-setup-files">{t("rulesSetup.reachesTools", { count: reach })}</p>}
    {move?.excludes_space_only && <p>{t("rulesSetup.keepSpaceRules")}</p>}
    {/* The heading card says first that every rule stays, then shows only the heading going. */}
    {plan.removes_heading && !move && <p>{t("rulesSetup.removeHeadingEffect")}</p>}
    {plan.changes.map((change, index) => <Fragment key={index}>
      {/* On its row the read-when-needed rules sit under one heading, each named once. */}
      {inRow && change.layer?.kind === "read_when_needed" && plan.changes.findIndex(({ layer }) => layer?.kind === "read_when_needed") === index
        && <h3 className="rules-need-subhead">{t("rulesSetup.store.readWhenNeeded")}</h3>}
      <PersonalRuleChange change={change} titled={!(single && singleWhen)} exact={!!plan.proposer} hideMoved={plan.removes_heading} labelled={inRow} />
    </Fragment>)}
    {!inRow && <AlsoDoesLines plan={plan} />}
    {!!move?.excluded.length && <>
      <p>{t("rulesSetup.credentialSkipped")}</p>
      <ul className="rules-setup-files">{move.excluded.map(({ page_id, line }) => (
        <li key={`${page_id}:${line}`}>{t("rulesSetup.credentialPosition", { source: page_id ?? t("rulesSetup.conversationPreferences"), line })}</li>
      ))}</ul>
    </>}
    {/* On its row the closed lines already say who it updates and skips, and why. */}
    {!inRow && !!skipped.length && <p>{t("rulesSetup.skippedToolsUnchanged", { count: skipped.length, tools: toolList(i18n.resolvedLanguage, skipped.map(targetDisplayName)) })}</p>}
    {!inRow && <SkippedToolReasons skipped={plan.skipped_tools ?? []} />}
    {!!kept.length && <p>{t("rulesSetup.keptToolsUnchanged", { count: kept.length, tools: toolList(i18n.resolvedLanguage, kept.map(targetDisplayName)) })}</p>}
    {!inRow && !move && !plan.removes_heading && <p>{t(effect)}</p>}
  </>;
}

/** The `When:` sentence of a read-when-needed rule's canonical document. */
function readWhenNeededWhen(text: string | undefined): string {
  return /^When:[ \t]*(.*)$/mu.exec(text ?? "")?.[1].trim() ?? "";
}

/** The tools named on a read-when-needed rule's `Only:` line; none means every
 *  tool. Only the second line counts, as in Wenlan's own reading of it. */
function readWhenNeededOnly(text: string | undefined): string[] {
  const line = /^Only:[ \t]*(.*)$/u.exec((text ?? "").split("\n")[1]?.trimEnd() ?? "")?.[1] ?? "";
  return line.split(",").map((id) => id.trim()).filter(Boolean);
}

/** What a read-when-needed change does: add, remove, or edit. */
function readWhenNeededKind(change: PersonalRulePlan["changes"][number]): "add" | "remove" | "edit" {
  if (!change.before?.trim()) return "add";
  return change.after?.trim() ? "edit" : "remove";
}

/** Which tools a read-when-needed rule reaches, said the same way on every card. */
export function readWhenNeededScope(t: TFunction, language: string | undefined, only: readonly string[]): string {
  return only.length
    ? t("rulesSetup.store.onlyFor", { tool: toolList(language, only.map(targetDisplayName)) })
    : t("rulesSetup.readWhenNeededAllTools");
}

/** "All your tools (was: Only for Codex)" when an edit changes which tools a
 *  read-when-needed rule is for; the diff leaves that line out. */
function scopeChange(t: TFunction, language: string | undefined, change: PersonalRulePlan["changes"][number]): string | null {
  if (change.layer?.kind !== "read_when_needed" || readWhenNeededKind(change) !== "edit") return null;
  const [was, now] = [readWhenNeededOnly(change.before), readWhenNeededOnly(change.after)];
  if ([...was].sort().join() === [...now].sort().join()) return null;
  return t("rulesSetup.readWhenNeededScopeWas", { now: readWhenNeededScope(t, language, now), was: readWhenNeededScope(t, language, was) });
}

/** One line per rule that a plan gives to other tools, for its closed row:
 *  Apply is there too, so it says this before the change is opened. */
export function planScopeChanges(t: TFunction, language: string | undefined, plan: PersonalRulePlan): string[] {
  return plan.changes.flatMap((change) => {
    const scope = scopeChange(t, language, change);
    if (!scope || change.layer?.kind !== "read_when_needed") return [];
    const name = humanName(change.layer.name ?? "");
    return [name ? `${name} · ${scope}` : scope];
  });
}

function PersonalRuleChange({ change, titled, exact, hideMoved = false, labelled = false }: { readonly change: PersonalRulePlan["changes"][number]; readonly titled: boolean; readonly exact: boolean; readonly hideMoved?: boolean; readonly labelled?: boolean }) {
  const { t, i18n } = useTranslation();
  if (change.layer?.kind !== "read_when_needed") {
    const diff = change.diff ? <RulesSetupDiff diff={change.diff} exact={exact} hideMoved={hideMoved} skipBlank={hideMoved} /> : null;
    if (!labelled || !diff) return diff;
    // Where this part of the change goes: the shared rules or one tool's own lines.
    return <section className="rules-need-change">
      <h3>{change.layer?.kind === "tool" ? t("rulesSetup.need.layerTool", { tool: targetDisplayName(change.layer.tool) }) : t("rulesSetup.need.layerShared")}</h3>
      {diff}
    </section>;
  }
  const kind = readWhenNeededKind(change);
  const text = kind === "remove" ? change.before : change.after;
  const when = readWhenNeededWhen(text);
  const only = readWhenNeededOnly(text);
  const moved = scopeChange(t, i18n.resolvedLanguage, change);
  const scope = moved ?? readWhenNeededScope(t, i18n.resolvedLanguage, only);
  // The heading and the scope line say these fields, so the diff leaves them
  // out; an edit's old `When:`, or an `Only:` line in its text, is said nowhere else.
  const onlyInText = [change.before, change.after].some((doc) => (doc ?? "").split("\n").slice(2).some((line) => line.startsWith("Only:")));
  const hide = kind !== "edit" ? /^(When|Only):/u : moved && !onlyInText ? /^Only:/u : undefined;
  // Only who the rule is for changes: the scope line says all of it.
  const textChanges = !moved || !hide || (change.diff ?? "").split("\n").some((line) => /^[+-](?![+-]{2} )/u.test(line) && !!line.slice(1).trim() && !hide.test(line.slice(1)));
  if (labelled) {
    // On a row: the group's heading says "Read when needed" once; each rule is
    // its title, the tools only when not every tool, then its text.
    // Its short name in the heading; the full When line under it, at most two lines.
    const name = change.layer.name ? humanName(change.layer.name) : when;
    return <section className="rules-need-change rules-need-rwn">
      <h4>{name ? t(`rulesSetup.readWhenNeededTitle.${kind}`, { when: name }) : t("rulesSetup.store.readWhenNeeded")}
        {(moved || only.length > 0) && ` · ${scope}`}</h4>
      {when && when !== name && <p className="rules-need-when" title={when}>{when}</p>}
      {change.diff && textChanges && <RulesSetupDiff diff={change.diff} skipBlank hide={hide} exact={exact} />}
    </section>;
  }
  return <section>
    {titled && <h3>{when ? t(`rulesSetup.readWhenNeededTitle.${kind}`, { when }) : t("rulesSetup.store.readWhenNeeded")}</h3>}
    <p className="rules-setup-files">{scope}</p>
    {change.diff && textChanges && <RulesSetupDiff diff={change.diff} skipBlank hide={hide} exact={exact} />}
  </section>;
}

/** A waiting item's title, on its own card and on its row in the one list. */
/** The one short line under a row of the Rules page list: why it waits, or
 *  where it came from, so it can be decided without opening the change. */
/** The one short line under a row: for a tool's edit, what each answer
 *  does; otherwise where it came from. Shorter wordings follow for a narrow
 *  row. */
export function reviewItemWhy(t: TFunction, item: RulesReviewItem, review: RulesReviewList): string[] {
  if (item.kind === "personal_plan") return item.plan.page_merge ? [t("rulesSetup.need.whyMove")] : [];
  if (item.kind === "settings") return [t("rulesSetup.need.whySettings")];
  if (item.kind === "skill_update") return [t("rulesSetup.need.whySkillUpdate")];
  if (item.kind === "skill_proposal") {
    // One line: its parts are not shorter wordings of each other.
    if (item.proposal.origin.kind === "agent") return [skillSavedLines(t, item.proposal).join(t("rulesSetup.need.sentenceGap"))];
    const tool = rulesSetupName(review.review_tools[item.id]?.name);
    return [tool ? t("rulesSetup.need.whySkillFrom", { tool }) : t("rulesSetup.need.whySkillProposalAny")];
  }
  const names = [...new Set(item.card.files.map((file) => rulesSetupName(review.review_tools[file]?.name)).filter(Boolean))];
  const tool = sameInSeveral(item.card) ? toolList(i18next.resolvedLanguage, names) : names[0];
  if (item.card.reason_code === "rule_file_removed") return [t("rulesSetup.need.whyLeave", { tool: tool || t("rulesSetup.thisTool") })];
  if (item.card.reason_code === "read_when_needed_edit") return [tool ? t("rulesSetup.need.whyToolEdit", { tool }) : t("rulesSetup.need.whyToolEditAny")];
  // Both outcomes in plain words: share it, or put the tool back (or keep it there).
  const { answers } = item;
  // A deleted command, agent or skill: remove it everywhere, from this tool only, or put it back.
  if (removesFile(item.card) && answers.includes("revert") && item.card.kind !== "scope") {
    if (deletedFromOnlyTool(item.card)) return [...(tool ? [t("rulesSetup.need.whyDeletedOnly", { tool })] : []), t("rulesSetup.need.whyDeletedKeepShort")];
    if (answers.includes("all_tools") && answers.includes("tool_only")) {
      return [...(tool ? [t("rulesSetup.need.whyDeletedAll", { tool }), t("rulesSetup.need.whyDeletedAllShort", { tool })] : []), t("rulesSetup.need.whyDeletedAllShortest")];
    }
    if (answers.includes("all_tools")) return [...(tool ? [t("rulesSetup.need.whyDeletedShare", { tool })] : []), t("rulesSetup.need.whyDeletedShareShort")];
    if (answers.includes("tool_only")) return [...(tool ? [t("rulesSetup.need.whyDeletedKeep", { tool })] : []), t("rulesSetup.need.whyDeletedKeepShort")];
  }
  // The line names the card's own buttons, in their order: Use in all tools,
  // Keep in <tool> only, No (which undoes it).
  if (answers.includes("all_tools") && answers.includes("revert") && answers.includes("tool_only") && item.card.kind !== "scope") {
    return [...(tool ? [t("rulesSetup.need.whyAllKeepUndo", { tool }), t("rulesSetup.need.whyAllKeepUndoShort", { tool })] : []), t("rulesSetup.need.whyAllKeepUndoShortest")];
  }
  if (answers.includes("all_tools") && answers.includes("revert") && item.card.kind !== "scope") {
    return [...(tool ? [t("rulesSetup.need.whyShareOrUndo", { tool })] : []), t("rulesSetup.need.whyShareOrUndoShort")];
  }
  if (answers.includes("all_tools") && answers.includes("tool_only")) {
    return [...(tool ? [t("rulesSetup.need.whyShareOrKeep", { tool })] : []), t("rulesSetup.need.whyShareOrKeepShort")];
  }
  return [tool ? t("rulesSetup.need.whyToolEdit", { tool }) : t("rulesSetup.need.whyToolEditAny")];
}

/** A row's title, then shorter wordings for a narrow row: a tool's edit of a
 *  skill, command or subagent names its kind ("Claude Code changed the skill
 *  Harness retro"). */
export function reviewItemTitles(t: TFunction, item: RulesReviewItem, review: RulesReviewList, overview?: PersonalRulesOverview): string[] {
  const title = reviewItemTitle(t, item, review, overview);
  if (item.kind !== "tool_edit" || item.card.files.length !== 1 || item.card.kind === "scope") return [title];
  const [file] = item.card.files;
  const tool = rulesSetupName(review.review_tools[file]?.name);
  const label = rulesSetupFileLabel(t, review.review_tools[file], file);
  const kind = toolItemKind(file);
  const itemName = tool && label.startsWith(`${tool} · `) ? humanName(label.slice(tool.length + 3)) : "";
  if (!kind || !itemName || item.card.reason_code === "read_when_needed_edit" || item.card.reason_code === "rule_file_removed") return [title];
  return removesFile(item.card)
    ? [t(`rulesSetup.need.toolDeleted_${kind}`, { tool, item: itemName }), t("rulesSetup.need.toolDeletedItem", { tool, item: itemName })]
    : [t(`rulesSetup.need.toolChanged_${kind}`, { tool, item: itemName }), t("rulesSetup.need.toolChangedItem", { tool, item: itemName })];
}

/** A tool's edit that deleted its file(s), as the daemon says: the file is
 *  gone, not emptied or cut. The row says "missing", not "changed". */
export function removesFile(card: Pick<PullbackCard, "files" | "removed">): boolean {
  const removed = card.removed ?? [];
  return removed.length > 0 && card.files.every((file) => removed.includes(file));
}

/** A deletion of a command or subagent no other tool had: Wenlan only
 *  reports it, and the answers are keep it removed or put it back. */
export function deletedFromOnlyTool(card: Pick<PullbackCard, "files" | "removed" | "only_in_its_tool">): boolean {
  const only = card.only_in_its_tool ?? [];
  return removesFile(card) && card.files.every((file) => only.includes(file));
}

/** Saved-skill tool ids (a skill's own versions) as people read them. */
export const SAVED_SKILL_TOOLS: Readonly<Record<string, string>> = {
  claude_code: "claude-code", codex: "codex", gemini_cli: "gemini-cli", antigravity: "antigravity", copilot_cli: "copilot-cli",
  cursor: "cursor", open_code: "opencode", muse_code: "muse-code",
};
export const savedToolName = (id: string) => toolDisplayName(SAVED_SKILL_TOOLS[id] ?? id);

export type SkillPreview = Extract<RulesSkillReviewResult, { status: "review_preview" }>;
export const isSkillPreview = (result: RulesSkillReviewResult | undefined): result is SkillPreview => result?.status === "review_preview";

export function toolsLine(t: TFunction, language: string | undefined, key: "rulesSetup.need.updates" | "rulesSetup.need.skillReaches", names: readonly string[]): string[] {
  return names.length ? toolListsToFit(t, language, names).map((tools) => t(key, { tools })) : [];
}

/** What Use in all tools does, in plain lines: the tools it reaches, any
 *  tool's own version it replaces or copy it removes, and permission changes
 *  of a copy a tool already has. A new copy's own file modes are never shown:
 *  they say nothing a person can judge. */
export function skillConsequences(t: TFunction, language: string | undefined, name: string, preview: SkillPreview,
  reachKey: "rulesSetup.need.updates" | "rulesSetup.need.skillReaches" = "rulesSetup.need.skillReaches"): { reaches: string[]; lines: string[] } {
  const named = (paths: readonly (string | undefined)[]) => [...new Set(paths.flatMap((path) => {
    const tool = path ? skillPathTool(path) : undefined;
    return tool ? [toolDisplayName(tool)] : [];
  }))];
  const { files, cleared_overrides: cleared = [] } = preview.delivery;
  const reaches = named(files.filter((file) => file.after).map((file) => file.path));
  const replacedTools = [...new Set([...cleared.map(savedToolName), ...named(files.filter((file) => file.before && file.after).map((file) => file.path))])];
  const removed = named(files.filter((file) => file.before && !file.after).map((file) => file.path));
  const permissions = named(files.filter((file) => file.before && file.after && file.before.permissions !== file.after.permissions).map((file) => file.path));
  const list = (names: readonly string[]) => toolList(language, names);
  // Name the whole set once, without FitText shortening it to “and N more”.
  // Different destinations or removals still need their own explicit lists.
  const sameTools = (tools: string[]) => tools.length === reaches.length && reaches.every(tool => tools.includes(tool));
  if (reaches.length > 1 && !removed.length && sameTools(replacedTools) && sameTools(permissions)) {
    return {
      reaches: [t(reachKey, { tools: list(reaches) })],
      lines: [t("rulesSetup.need.skillReplacesEach"), t("rulesSetup.need.skillPermissionsEach")],
    };
  }
  // An update that replaces the copy in every tool it names says the names once.
  const replacesEach = reachKey === "rulesSetup.need.updates" && reaches.length > 1 && sameTools(replacedTools);
  return {
    reaches: replacesEach ? [t(reachKey, { tools: list(reaches) })] : toolsLine(t, language, reachKey, reaches),
    lines: [
      ...(replacesEach ? [t("rulesSetup.need.skillReplacesEach")] : replacedTools.length ? [t("rulesSetup.need.skillReplaces", { count: replacedTools.length, tools: list(replacedTools), name })] : []),
      ...(removed.length ? [t("rulesSetup.need.skillRemoves", { tools: list(removed) })] : []),
      ...(permissions.length ? [t("rulesSetup.need.skillPermissions", { tools: list(permissions) })] : []),
    ],
  };
}


/** A waiting skill's title: a change to a skill Wenlan holds reads as an update of that skill (UX-SKILL-50). */
export function skillProposalTitle(t: TFunction, proposal: RulesSkillProposal, toolName: (id: string) => string = savedToolName): string {
  const name = humanName(proposal.name);
  if (proposal.twin) {
    const { newer, wordings = [] } = proposal.twin;
    // The tools whose words differ; a copy nobody touched is not named.
    const older = wordings.length > 1 ? wordings.slice(1).map((one) => one.tools[0]) : proposal.twin.older;
    const other = older.length === 1 ? toolName(older[0]) : t("rulesSetup.need.skillTwinOthers", { count: older.length });
    return t("rulesSetup.need.skillTwinTitle", { name, newer: toolName(newer), other });
  }
  // A tool's own copy of a skill Wenlan holds is a copy that differs, not a new skill.
  if (proposal.origin.kind === "tool" && proposal.changes) {
    const same = proposal.same_in ?? [];
    if (same.length) {
      // The same change in several tools is one card (UX-SKILL-53).
      const other = same.length === 1 ? toolName(same[0]) : t("rulesSetup.need.skillTwinOthers", { count: same.length });
      return t("rulesSetup.need.skillToolChangeSame", { name, tool: toolName(proposal.origin.tool), other });
    }
    return t("rulesSetup.need.skillToolChange", { name, tool: toolName(proposal.origin.tool) });
  }
  if (proposal.origin.kind !== "agent" || !proposal.changes) return t("rulesSetup.need.skillProposal", { name });
  return t(proposal.origin.agent === FROM_LIBRARY ? "rulesSetup.need.skillChangeLibrary" : "rulesSetup.need.skillChange", { name });
}

/** Who made a version that waits beside a card, in plain words: a tool's own copy, an AI tool it
 *  names, an AI tool on this computer, or a web AI app. */
export function skillVersionMaker(t: TFunction, version: RulesSkillProposal, toolName: (id: string) => string = savedToolName): string {
  const { origin } = version;
  if (origin.kind === "tool") return t("rulesSetup.need.versionOwnCopy", { tool: toolName(origin.tool) });
  if (origin.kind === "agent" && !version.from_web) {
    if (origin.agent === FROM_LIBRARY) return t("rulesSetup.skillList.setBy.fromLibrary");
    const known = knownSaver(origin.agent);
    return known ? t("rulesSetup.need.versionSavedBy", { tool: known }) : t("rulesSetup.need.versionSavedByAi");
  }
  return t(version.from_web ? "rulesSetup.need.versionSavedByWeb" : "rulesSetup.need.versionSavedByAi");
}
/** Who the daemon says saved a skill that came along through the library (`FROM_LIBRARY`). */
export const FROM_LIBRARY = "another computer";
const SAVED_TOOL_AGENTS = ["claude-code", "codex", "gemini-cli", "antigravity", "copilot-cli", "cursor", "opencode", "muse-code"];
/** The name of the AI tool that saved something; nothing for an id a person would not know. */
export function knownSaver(agent: string): string | undefined {
  const id = agent === "codex-mcp-client" ? "codex" : agent;
  return SAVED_TOOL_AGENTS.includes(id) ? toolDisplayName(id) : undefined;
}

/** Where an AI tool's waiting skill came from, in plain words with no tool ids; more when two tools saved different versions. */
export function skillSavedLines(t: TFunction, proposal: RulesSkillProposal): string[] {
  if (proposal.origin.kind !== "agent") return [];
  const others = proposal.other_versions?.length ? proposal.other_versions : (proposal.also_saved_by ?? []);
  const from = proposal.from_web ? "savedByWeb" : proposal.origin.agent === FROM_LIBRARY ? "fromLibrary" : "savedByLocal";
  // Another AI tool's version is already said by its own line.
  const why = proposal.hold && proposal.hold !== "other_version" ? [t(`rulesSetup.need.hold.${proposal.hold}`)] : [];
  return [
    t(`rulesSetup.need.${from}`),
    ...(others.length ? [t("rulesSetup.need.alsoSavedBy", { count: others.length })] : []),
    ...why,
  ];
}

export function reviewItemTitle(t: TFunction, item: RulesReviewItem, review: RulesReviewList, overview?: PersonalRulesOverview): string {
  if (item.kind === "personal_plan") return planTitle(t, item.plan, true);
  if (item.kind === "settings") return t("rulesSetup.settingsChanges");
  if (item.kind === "skill_update") return t("rulesSetup.updateFor", { name: item.update.name });
  if (item.kind === "skill_proposal") return skillProposalTitle(t, item.proposal);
  const { card } = item;
  const tools = review.review_tools;
  const [file] = card.files;
  const tool = rulesSetupName(tools[file]?.name) || t("rulesSetup.thisTool");
  const names = [...new Set(card.files.map((path) => rulesSetupName(tools[path]?.name)).filter(Boolean))];
  const fileLabel = card.files.length === 1 ? rulesSetupFileLabel(t, tools[file], file) : undefined;
  // A row's line stays short; the card under it says where it was removed.
  if (card.reason_code === "rule_file_removed") return t("rulesSetup.need.fileDeleted", { tool: fileLabel || tool });
  if (card.reason_code === "read_when_needed_edit") {
    const rule = overview?.read_when_needed?.find(({ name }) => name === /([^\\/]+)\.md$/u.exec(file)?.[1]);
    return rule ? t("rulesSetup.readWhenNeededEditedNamed", { when: rule.when }) : t("rulesSetup.readWhenNeededEdited");
  }
  if (names.length > 1 && sameInSeveral(card)) return t("rulesSetup.toolChanged", { tool: toolList(i18next.resolvedLanguage, names) });
  if (names.length !== 1) return t("rulesSetup.reviewTitle");
  if (card.kind === "scope") return t("rulesSetup.ruleChanged", { tool: names[0] });
  // "Claude Code changed harness-retro": the skill, command or agent by its name.
  const prefix = `${names[0]} · `;
  const itemName = fileLabel?.startsWith(prefix) ? fileLabel.slice(prefix.length) : "";
  if (!itemName) return t("rulesSetup.toolChanged", { tool: names[0] });
  return t(removesFile(card) ? "rulesSetup.need.toolDeletedItem" : "rulesSetup.need.toolChangedItem", { tool: names[0], item: humanName(itemName) });
}

/** Several tools' rules files got the very same change: one question for all of them. */
function sameInSeveral(card: PullbackCard): boolean {
  return card.files.length > 1 && (card.reason_code === "unverified_rule" || card.reason_code === "scope_edit");
}

function ReviewCard({ card, answers, tools, toolIds, busy, onChoice, labelledBy }: {
  readonly card: PullbackCard;
  readonly answers: PullbackAction[];
  readonly tools: RulesSetupStatus["review_tools"];
  readonly toolIds: string[];
  readonly busy: boolean;
  readonly labelledBy?: string;
  readonly onChoice: (decision: PullbackDecision, label: string, done?: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const headingId = useId();
  const [source, setSource] = useState(card.files[0]);
  const names = [...new Set(card.files.map((file) => rulesSetupName(tools[file]?.name)).filter(Boolean))];
  const same = sameInSeveral(card);
  const tool = (same && toolList(i18n.resolvedLanguage, names)) || rulesSetupName(tools[source]?.name) || t("rulesSetup.thisTool");
  const [file] = card.files;
  const fileLabel = card.files.length === 1 ? rulesSetupFileLabel(t, tools[file], file) : undefined;
  const exactFileLabels = Object.fromEntries(card.files.map((path) => [
    path,
    `${rulesSetupName(tools[path]?.name) || t("rulesSetup.thisTool")} · ${path.split(/[\\/]/u).pop() || path}`,
  ]));
  const exactFileLabelList = card.files.map((path) => exactFileLabels[path]);
  const plainFileLabelList = card.files.map((path) => rulesSetupName(tools[path]?.name) || t("rulesSetup.thisTool"));
  const choosing = card.files.length > 1 && !same;
  const scope = card.kind === "scope";
  const edited = card.reason_code === "read_when_needed_edit";
  // A delivered rules file deleted by hand: put it back, or keep it removed (UX-SKILL-30).
  const removed = card.reason_code === "rule_file_removed";
  // Kept in its tool, this file would no longer hold the shared rules, so Wenlan
  // stops updating it; the card says so and offers the shared rules back (UX-SKILL-37).
  const leaving = !removed && !!card.leaves_shared?.includes(source);
  // A command, agent or skill missing from the tool: its answers say remove or put back.
  const deleted = !removed && card.kind !== "scope" && removesFile(card);
  // Only this tool had it: Wenlan reports the deletion and asks nothing to spread.
  const onlyHere = deleted && deletedFromOnlyTool(card);
  const overview = useRulesOverview(edited);
  const rule = edited ? overview.data?.read_when_needed?.find(({ name }) => name === /([^\\/]+)\.md$/u.exec(file)?.[1]) : undefined;
  const all = edited ? t("rulesSetup.keepEdit") : deleted ? t("rulesSetup.removeEverywhere") : t("rulesSetup.allTools");
  const only = removed || onlyHere ? t("rulesSetup.keepRemoved") : deleted ? t("rulesSetup.removeToolOnly", { tool })
    : leaving ? t("rulesSetup.keepOwnVersion", { tool }) : t("rulesSetup.toolOnly", { tool });
  const no = edited ? t("rulesSetup.useWenlansText") : removed || deleted ? t("rulesSetup.putBack") : leaving ? t("rulesSetup.putSharedBack") : t("rulesSetup.no");
  // Keeping a change in one tool leaves the screen looking much the same, so it says what happened.
  const done = (action: PullbackAction) => action !== "tool_only" || removed || onlyHere || same ? undefined
    : t(deleted ? "rulesSetup.removedInTool" : leaving ? "rulesSetup.keptOwnVersion" : "rulesSetup.keptInTool", { tool });
  const choice = (action: PullbackAction, label: string) =>
    onChoice({ id: card.id, action, ...((action === "tool_only" || action === "all_tools") && choosing ? { file: source } : {}) }, label, done(action));

  return (
    <article className={labelledBy ? "rules-setup-review is-embedded" : "rules-setup-review"} aria-labelledby={labelledBy ?? headingId} data-review-tools={toolIds.join(" ") || undefined} tabIndex={-1}>
      {!labelledBy && <h2 id={headingId}>{removed ? t("rulesSetup.fileRemovedTitle", { file: fileLabel || tool }) : edited ? (rule ? t("rulesSetup.readWhenNeededEditedNamed", { when: rule.when }) : t("rulesSetup.readWhenNeededEdited")) : names.length === 1 || same
        ? t(scope ? "rulesSetup.ruleChanged" : deleted ? "rulesSetup.toolDeleted" : "rulesSetup.toolChanged", { tool })
        : t("rulesSetup.reviewTitle")}</h2>}
      {rule && <p className="rules-setup-files">{readWhenNeededScope(t, i18n.resolvedLanguage, rule.only)}</p>}
      {scope && <p>{t("rulesSetup.alreadyApplies", { tool })}</p>}
      {leaving && <p>{t("rulesSetup.leavesShared")}</p>}
      {(!scope || card.reason_code !== "scope_edit") && !same &&
        <p className="rules-setup-reason">{onlyHere ? t("rulesSetup.deletedOnlyReason", { tool }) : deleted ? t("rulesSetup.deletedReason", { tool }) : rulesSetupMessage(t, card.reason_code)}</p>}
      {edited ? null : choosing ? (
        <label className="rules-setup-source">
          {t("rulesSetup.chooseSource")}
          <select value={source} disabled={busy} onChange={(event) => setSource(event.target.value)}>
            {card.files.map((file) => <option key={file} value={file}>{rulesSetupFileLabel(t, tools[file], file)}</option>)}
          </select>
        </label>
      ) : !removed && fileLabel && fileLabel !== names[0] && <p className="rules-setup-files">{fileLabel}</p>}
      {removed && <p className="rules-setup-files">{t("rulesSetup.fileRemovedLines")}</p>}
      {labelledBy ? <RulesSetupDiffArea><RulesSetupDiff diff={card.diff} codes={card.diff_codes} fileLabels={exactFileLabels} fileLabelList={exactFileLabelList} plainFileLabelList={plainFileLabelList} /></RulesSetupDiffArea> : <RulesSetupDiff diff={card.diff} codes={card.diff_codes} />}
      <div className="rules-setup-actions">
        {answers.includes("all_tools") && <Button type="button" variant="primary" disabled={busy} onClick={() => choice("all_tools", all)}>{all}</Button>}
        {removed && answers.includes("revert") && <Button type="button" variant="primary" disabled={busy} onClick={() => choice("revert", no)}>{no}</Button>}
        {answers.includes("tool_only") && <Button type="button" disabled={busy} onClick={() => choice("tool_only", only)}>{only}</Button>}
        {!removed && (!scope || leaving) && answers.includes("revert") && <Button type="button" variant="ghost" disabled={busy} onClick={() => choice("revert", no)}>{no}</Button>}
      </div>
      {!edited && !removed && !deleted && !scope && !leaving && <p className="rules-setup-note">{names.length > 1
        ? t("rulesSetup.noEffectMany", { tools: toolList(i18n.resolvedLanguage, names) })
        : t("rulesSetup.noEffect", { tool })}</p>}
    </article>
  );
}


export function SettingsChanges({ plan, area = false }: { readonly plan: RulesSettingsPlan; readonly area?: boolean }) {
  const { t } = useTranslation();
  const content = <>
    {plan.notice && <p>{rulesSetupMessage(t, "recovery_needed")}</p>}
    {plan.files.map((file) => (
      <section key={file.path}>
        <h3>{rulesSetupName(file.tool?.name) || t("rulesSetup.thisTool")}</h3>
        <RulesSetupDiff diff={addedTextDiff(file.diff.split("\n").slice(1).filter((line) => line.startsWith("+")).map((line) => line.slice(1)))} />
      </section>
    ))}
  </>;
  return area ? <RulesSetupDiffArea>{content}</RulesSetupDiffArea> : content;
}

export function SkillProposalDetails({ proposal, inRow, hypothetical }: { readonly proposal: RulesSkillProposal; readonly inRow?: boolean; readonly hypothetical?: boolean }) {
  const { t } = useTranslation();
  const exact = proposal.origin.kind === "agent";
  const shown = (files: RulesSkillProposal["files"], exactText: boolean) => files.map((file) => file.diff ? <RulesSetupDiff key={file.path} diff={file.diff} exact={exactText} />
    : file.text !== null && <RulesSetupDiff key={file.path} diff={addedTextDiff(file.text.trimEnd().split("\n"))} exact={exactText} />);
  // The other version follows the same Plain or Exact choice as the main text.
  // A reason is said once: a version repeats no reason the one before it gave.
  const others = proposal.other_versions?.map((other, index, all) => (
    <div key={other.id} className="rules-setup-other-version">
      {index === 0 && <h3 className="rules-setup-files">{t("rulesSetup.need.otherVersions")}</h3>}
      <p className="rules-setup-files">{skillVersionMaker(t, other)}</p>
      {other.hold && other.hold !== "other_version" && other.hold !== (index === 0 ? proposal.hold : all[index - 1]?.hold) && <p className="rules-setup-files">{t(`rulesSetup.need.hold.${other.hold}`)}</p>}
      {shown(other.files, true)}
    </div>
  ));
  const content = proposal.files.length || others?.length ? <>{shown(proposal.files, exact)}{others}</> : null;
  return <>
    {inRow && content ? <RulesSetupDiffArea hypothetical={hypothetical}>{content}</RulesSetupDiffArea> : content}
    {proposal.changes?.removed.map((path) => <p key={path}>{rulesSetupMessage(t, "remove_copy")}</p>)}
    {!!proposal.changes?.oversized?.length && <p>{rulesSetupMessage(t)}</p>}
  </>;
}

function OtherReviewCard({ item, toolName, toolIds, busy, onChoice, labelledBy }: {
  readonly item: OtherReviewItem;
  readonly toolName?: string;
  readonly toolIds: string[];
  readonly busy: boolean;
  readonly labelledBy?: string;
  readonly onChoice: (action: PullbackAction, label: string) => void;
}) {
  const { t } = useTranslation();
  const heading = useId();
  const proposal = item.kind === "skill_proposal" ? item.proposal : null;
  const tool = rulesSetupName(toolName) || t("rulesSetup.thisTool");
  const label = (action: PullbackAction) => {
    if (action === "tool_only") return t("rulesSetup.toolOnly", { tool });
    // A change to a skill Wenlan holds is an update, not a new skill (UX-SKILL-50).
    const change = !!proposal?.changes && proposal.origin.kind === "agent";
    if (action === "all_tools") return t(change ? "rulesSetup.updateAllTools" : "rulesSetup.allTools");
    if (change) return t("rulesSetup.need.leaveOut");
    // A new version is skipped, the same word as on the Skills page (略過, never 忽略).
    return t(item.kind === "skill_update" ? "rulesSetup.need.skip" : "rulesSetup.dismiss");
  };
  return (
    <article className={labelledBy ? "rules-setup-review is-embedded" : "rules-setup-review"} aria-labelledby={labelledBy ?? heading} data-review-tools={toolIds.join(" ") || undefined} tabIndex={-1}>
      {!labelledBy && <h2 id={heading}>{item.kind === "settings" ? t("rulesSetup.settingsChanges")
        : item.kind === "skill_update" ? t("rulesSetup.updateFor", { name: item.update.name })
        : t("rulesSetup.proposalFor", { name: humanName(item.proposal.name) })}</h2>}
      {item.kind === "settings" && (item.answers.length ? <SettingsChanges plan={item.plan} area={!!labelledBy} />
        : <p>{t("rulesSetup.previewFailed")}</p>)}
      {item.kind === "skill_update" && item.update.status.state === "available" && <>{!isCommit(item.update.status.revision) && <p>{item.update.status.revision}</p>}<p>{t("rulesSetup.dismissUpdateExplanation")}</p></>}
      {/* Opened in a row, the row's own line already says where it came from and why it asks. */}
      {proposal && !labelledBy && skillSavedLines(t, proposal).map((line) => <p key={line}>{line}</p>)}
      {proposal?.base_changed && <p>{t("rulesSetup.baseChanged", { agent: proposal.origin.kind === "agent" ? toolDisplayName(proposal.origin.agent) : "" })}</p>}
      {proposal?.base_conflict && <p>{t("rulesSetup.baseConflict")}</p>}
      {!!proposal?.reaches_tools?.length && <p className="rules-setup-files">{t("rulesSetup.reachesTools", { count: proposal.reaches_tools.length })}</p>}
      {proposal && <SkillProposalDetails proposal={proposal} inRow={!!labelledBy} />}
      <div className="rules-setup-actions">
        {item.answers.map((action) => (
          <Button key={action} type="button" disabled={busy} onClick={() => onChoice(action, label(action))}>{label(action)}</Button>
        ))}
      </div>
    </article>
  );
}

/** The tools a waiting item belongs to, so a tool's Review can open at its card. */
export function reviewItemTools(item: RulesReviewItem, review: RulesReviewList): string[] {
  const ids = item.kind === "tool_edit" ? item.card.files.map((file) => review.review_tools[file]?.id)
    : item.kind === "settings" ? item.plan.files.map((file) => file.tool?.id)
    : item.kind === "personal_plan" ? []
    : [review.review_tools[item.id]?.id];
  return [...new Set(ids.filter((id): id is string => !!id))];
}

function addedTextDiff(lines: string[]): string {
  if (!lines.length) return "";
  return ["--- ", "+++ ", `@@ -0,0 +1,${lines.length} @@`, ...lines.map((line) => "+" + line)].join("\n");
}
