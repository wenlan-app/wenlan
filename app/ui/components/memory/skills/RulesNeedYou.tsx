// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import type { TFunction } from "i18next";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { usePersonReadRefused } from "../../../web/NotConnectedNote";
import {
  acceptSpaceRules, applyRulesReview, declineSpaceRules, listSpaceRulesSuggestions, reviewRulesSkill, skillsFromLibraryEnabled,
  type PersonalRulePlan, type PullbackAction, type RulesReviewItem, type RulesReviewList,
  type SpaceRulesSuggestion,
} from "../../../lib/tauri";
import { Button } from "../settings/primitives";
import { FitText } from "./FitText";
import { HOW_I_WORK_QUERY_KEYS } from "./howIWorkModel";
import {
  AlsoDoesLines, SkillProposalDetails, hidesPlainText, isSkillPreview, skillConsequences, toolsLine, type SkillPreview, PersonalRuleDetails, RulesSetupReviews, planAlsoTools, putsBackFile, planAnswers, planParts, planReachTools, reviewItemTitle, reviewItemTitles, reviewItemTools,
  reviewItemWhy, savedToolName, sharedChangeCount, skillProposalTitle, skillSavedLines, usePlanAnswer, type ReviewNote,
} from "./RulesSetupReviews";
import { ReviewToggle, Row } from "./NeedRow";
import { RulesReadState } from "./RulesReadState";
import { RulesSetupDiff, RulesSetupDiffArea, RulesSetupFileLabel, RulesSetupSkillText } from "./RulesSetupDiff";
import { UpdatesRow, type SkillUpdateItem } from "./SkillsNeedYou";
import { plainWikiLinks, useRulesOverview } from "./RulesStoreList";
import { BUSY_RETRY, RULES_REVIEW_QUERY_KEY, SKILL_PREVIEW_KEY, dropAnswered, isRulesBusy, isSkillOutdated, isSkillReviewStale, readHealth, refreshRulesSetup, type ReadHealth } from "./useRulesSetup";
import { targetAgentId, targetDisplayName, toolDisplayName } from "./RulesToolsHeader";
import { humanName, latinGap, rulesSetupMessage, rulesSetupName, skillPathTool, skillSummary, toolItemKind, toolList } from "./rulesSetupText";
import "./rulesSetup.css";
import "./findSkills.css";

/** A tool that needs the person but has no card to answer: its rules file is
 *  held as it is (a link, a key, unreadable). A tool not managed yet is no row:
 *  Bring in sits in the page's "⋯". */
export interface NeedToolRow {
  readonly id: string;
  readonly name: string;
  readonly label: string;
  /** Why, with the one step; opened in place. */
  readonly reason?: string;
}

/** The Spaces read when it has no usable answer, so the Spaces row says so
 *  and the rest of the list still shows. */
export interface SpacesRead { readonly health: Exclude<ReadHealth, "ok">; readonly retry: () => void }

/** One thing the person must answer, as one row of the Rules page's list. */
export type NeedRow =
  | { readonly key: string; readonly kind: "plan"; readonly plan: PersonalRulePlan; readonly tools: string[]; readonly answers?: readonly string[];
      /** Other waiting plans with exactly the same changes: shown once, answered together. */
      readonly same?: readonly string[] }
  | { readonly key: string; readonly kind: "move"; readonly item: RulesReviewItem & { kind: "personal_plan" }; readonly tools: string[]; readonly answers?: readonly string[] }
  | { readonly key: string; readonly kind: "item"; readonly item: RulesReviewItem; readonly tools: string[] }
  | { readonly key: string; readonly kind: "spaces"; readonly spaces: readonly SpaceRulesSuggestion[] }
  | { readonly key: string; readonly kind: "spacesRead"; readonly read: SpacesRead }
  | { readonly key: string; readonly kind: "tool"; readonly tool: NeedToolRow }
  | { readonly key: string; readonly kind: "updates"; readonly items: readonly SkillUpdateItem[] };

/** Whether a waiting item is answered on the Skills page, not on Rules: a
 *  new skill, a skill's new version, or a tool's edit of a skill, command or
 *  agent ("Claude Code changed the command Harness retro"). Each page lists only its own items, so
 *  nothing is counted twice (UX-SKILL-42). */
export function isSkillItem(item: RulesReviewItem): boolean {
  if (item.kind === "skill_proposal" || item.kind === "skill_update") return true;
  // A tool's edit of a skill, command or agent: the Skills page manages those
  // files; rule-file edits stay on Rules.
  return item.kind === "tool_edit" && item.card.reason_code !== "rule_file_removed" && item.card.files.length > 0
    && item.card.files.every((file) => toolItemKind(file) !== undefined);
}

/** The Skills page's rows, in order: each new skill, each tool's edit of a
 *  skill, then the new versions as one row (UX-SKILL-42). */
export function skillNeedRows(review: RulesReviewList | undefined): NeedRow[] {
  const items = review?.items.filter(isSkillItem) ?? [];
  const rows: NeedRow[] = [];
  for (const item of items) {
    if (item.kind === "skill_update" || !review) continue;
    rows.push({ key: `item:${item.id}`, kind: "item", item, tools: reviewItemTools(item, review) });
  }
  const updates = items.filter((item): item is SkillUpdateItem => item.kind === "skill_update");
  if (updates.length) rows.push({ key: "updates", kind: "updates", items: updates });
  return rows;
}

/** The skill proposals that hold back a rules change: a plan skips or is
 *  blocked on a tool whose only waiting answer is a skill. The Rules page says
 *  so in one line that opens Skills; the plan's row doesn't repeat it. */
export function skillAnswersHoldingRules(review: RulesReviewList | undefined): { count: number; tools: Set<string> } {
  const items = review?.items ?? [];
  const toolOf = (item: RulesReviewItem) => review?.review_tools[item.id]?.id;
  const proposals = items.filter((item) => item.kind === "skill_proposal");
  const proposalTools = new Set(proposals.map(toolOf).filter((id): id is string => !!id));
  const ruleWaits = new Set(items.filter((item) => !isSkillItem(item) && item.kind !== "personal_plan")
    .flatMap((item) => review ? reviewItemTools(item, review) : []));
  const held = new Set<string>();
  for (const item of items) {
    if (item.kind !== "personal_plan") continue;
    for (const { tool } of item.plan.skipped_tools ?? []) held.add(targetAgentId(tool));
    for (const reason of item.plan.blocked_tools) {
      for (const id of proposalTools) {
        const name = review?.review_tools[proposals.find((proposal) => toolOf(proposal) === id)?.id ?? ""]?.name;
        if (name && reason.startsWith(`${rulesSetupName(name)}:`)) held.add(id);
      }
    }
  }
  const tools = new Set([...held].filter((id) => proposalTools.has(id) && !ruleWaits.has(id)));
  return { count: proposals.filter((item) => tools.has(toolOf(item) ?? "")).length, tools };
}

/** The rows the pill counts: each one waits for an answer. A Spaces row that
 *  is still loading may turn out to hold nothing, so it is not counted yet. */
export function answerableRows(rows: readonly NeedRow[]): number {
  return rows.filter((row) => row.kind !== "spacesRead").length;
}

const NO_SPACES: SpaceRulesSuggestion[] = [];

/** What a plan changes, as words: two plans with the same signature say the same thing. */
function planSignature(plan: PersonalRulePlan): string {
  // Steps it also takes count too, so a twin never takes a step nobody saw.
  return JSON.stringify([plan.changes.map((change) => [change.layer ?? null, change.diff]), plan.also_does ?? []]);
}

/** The Spaces whose rules the AI drew from pages and nobody answered yet;
 *  they count only after Accept (UX-SKILL-1). */
function useSpaceRulesQuery(enabled: boolean) {
  const example = useExampleWikiActive();
  const on = useQuery({ queryKey: HOW_I_WORK_QUERY_KEYS.enabled, queryFn: skillsFromLibraryEnabled, enabled: enabled && !example, staleTime: 30_000, retry: false });
  const live = enabled && !example && on.data === true;
  const waiting = useQuery({ queryKey: HOW_I_WORK_QUERY_KEYS.spaceSuggestions, queryFn: listSpaceRulesSuggestions, enabled: live, ...BUSY_RETRY });
  return { live, waiting };
}

/** The Spaces waiting for an answer, and how their read stands. A busy
 *  refresh keeps the last answer; a read that failed otherwise has none. */
export function useSpaceRulesWaiting(enabled: boolean): { spaces: readonly SpaceRulesSuggestion[]; read?: SpacesRead } {
  const { live, waiting } = useSpaceRulesQuery(enabled);
  const refused = usePersonReadRefused(waiting.error);
  if (!live || refused) return { spaces: NO_SPACES };
  const health = readHealth(waiting);
  if (health !== "ok") return { spaces: NO_SPACES, read: { health, retry: () => void waiting.refetch() } };
  return { spaces: waiting.data ?? NO_SPACES };
}

/** The Rules page without a rules setup still lists the Spaces waiting for an answer. */
export function SpaceRulesWaiting({ onOpenPage }: { readonly onOpenPage: (pageId: string) => void }) {
  const { spaces, read } = useSpaceRulesWaiting(true);
  return <RulesNeedYou rows={needRows(undefined, spaces, [], read)} review={undefined} focusTool={null}
    onFocused={() => undefined} onOpenPage={onOpenPage} />;
}

/** A move of page rules into the shared rules can work unless a tool blocks
 *  it outright. A tool that needs review first is skipped and the others still
 *  get the rules, so the row stays and names who won't. */
export function moveCanWork(plan: PersonalRulePlan): boolean {
  return !plan.blocked_tools.length;
}

/** Why a change skips a tool, as one line: a held file says how it is held;
 *  "until its review is answered" only for a tool with a card waiting or a
 *  removed file; anything else is held as it is for now. */
type SkipLine = "moveSkipsLinked" | "moveSkipsKey" | "moveSkipsUnreadable" | "moveSkips" | "moveSkipsHeld";
const UNREADABLE_CODES = new Set(["rule_file_unreadable", "read_failed", "rule_encoding", "rule_unavailable", "rule_compare_failed"]);
function skipLine(code: string | undefined | null, waiting: boolean): SkipLine {
  if (code === "rule_file_linked") return "moveSkipsLinked";
  if (code === "rule_file_credential") return "moveSkipsKey";
  if (code && UNREADABLE_CODES.has(code)) return "moveSkipsUnreadable";
  return waiting || !code || code === "rule_file_removed" ? "moveSkips" : "moveSkipsHeld";
}

/** One line per reason a plan leaves tools out, naming them. A tool that
 *  waits for a review with its own row is said once, on that row; one that
 *  waits for a skill answer is the Rules page's one "Waiting on" line. */
function SkipLines({ plan, review, ownId, saidElsewhere }: {
  readonly plan: PersonalRulePlan; readonly review: RulesReviewList | undefined; readonly ownId: string;
  readonly saidElsewhere: ReadonlySet<string>;
}) {
  const { t, i18n } = useTranslation();
  const waiting = new Set(review ? review.items.filter((other) => other.id !== ownId).flatMap((other) => reviewItemTools(other, review)) : []);
  const byLine = new Map<SkipLine, string[]>();
  for (const { tool, reason_code } of plan.skipped_tools ?? []) {
    const line = skipLine(reason_code, waiting.has(targetAgentId(tool)));
    if (line === "moveSkips" && saidElsewhere.has(targetAgentId(tool))) continue;
    byLine.set(line, [...byLine.get(line) ?? [], targetDisplayName(tool)]);
  }
  return <>{[...byLine].map(([line, names]) => (
    <p key={line} className="rules-need-sub rules-need-skip">{t(`rulesSetup.need.${line}`, { count: names.length, tools: toolList(i18n.resolvedLanguage, names) })}</p>
  ))}</>;
}

/** The rows of the one list, in order: plans an AI tool proposed (each with
 *  the tool cards its "Also does" steps answer folded in), every other waiting
 *  item, the Spaces with rules from pages as one row (or the line that their
 *  read is busy or failed), the move of page rules when it can work (with the
 *  cards its own steps answer folded in the same way), then tools with
 *  nothing to answer but a step to take. */
export function needRows(
  review: RulesReviewList | undefined,
  spaces: readonly SpaceRulesSuggestion[],
  tools: readonly NeedToolRow[],
  spacesRead?: SpacesRead,
): NeedRow[] {
  const items = review?.items ?? [];
  const plans = items.filter((item): item is RulesReviewItem & { kind: "personal_plan" } => item.kind === "personal_plan" && !item.plan.page_merge);
  const moves = items.filter((item): item is RulesReviewItem & { kind: "personal_plan" } => item.kind === "personal_plan" && !!item.plan.page_merge && moveCanWork(item.plan));
  // A removed file that Apply or Move them puts back is answered by that row, listed once.
  const folded = new Map<string, string>();
  for (const { plan } of [...plans, ...moves]) {
    if (!plan.also_does?.length) continue;
    for (const item of items) {
      if (item.kind !== "tool_edit" || item.card.reason_code !== "rule_file_removed" || folded.has(item.id) || !review) continue;
      const files = item.card.files;
      if (files.length && files.every((file) => putsBackFile(plan, file, review.review_tools[file]?.id))) folded.set(item.id, plan.id);
    }
  }
  const stepTools = (plan: PersonalRulePlan) => [...planAlsoTools(plan),
    ...items.filter((item) => folded.get(item.id) === plan.id).flatMap((item) => review ? reviewItemTools(item, review) : [])];
  // The removed-file items a plan answers, so a tile pointing at one opens the plan.
  const answers = (planId: string) => items.filter((item) => folded.get(item.id) === planId).map((item) => `item:${item.id}`);
  // A proposal that comes twice with the same text is one row (UX-SKILL-55).
  const seen = new Map<string, string[]>();
  const firstOfKind = plans.filter(({ plan }) => {
    const signature = planSignature(plan);
    const earlier = seen.get(signature);
    if (earlier) { earlier.push(plan.id); return false; }
    seen.set(signature, []);
    return true;
  });
  const rows: NeedRow[] = firstOfKind.map(({ id, plan }) => ({ key: `plan:${id}`, kind: "plan", plan, tools: stepTools(plan), answers: answers(plan.id), same: seen.get(planSignature(plan)) }));
  for (const item of items) {
    // A skill's item is answered on Skills, so Rules never counts it (UX-SKILL-42).
    if (item.kind === "personal_plan" || folded.has(item.id) || !review || isSkillItem(item)) continue;
    rows.push({ key: `item:${item.id}`, kind: "item", item, tools: reviewItemTools(item, review) });
  }
  if (spacesRead) rows.push({ key: "spaces", kind: "spacesRead", read: spacesRead });
  else if (spaces.length) rows.push({ key: "spaces", kind: "spaces", spaces });
  for (const item of moves) rows.push({ key: `move:${item.id}`, kind: "move", item, tools: stepTools(item.plan), answers: answers(item.plan.id) });
  // A held file is its own step even while another file of that tool has a card.
  for (const tool of tools) rows.push({ key: `tool:${tool.id}`, kind: "tool", tool });
  return rows;
}

/** The one list of what waits for the person on the Rules page (UX-SKILL-19,
 *  UX-SKILL-25). One row per thing to answer; one row opens at a time, in place. */
export function RulesNeedYou({ rows, review, focusTool, onFocused, skillTools, clearNote }: {
  readonly rows: readonly NeedRow[];
  readonly review: RulesReviewList | undefined;
  /** A tool chip's Review: open the row that answers that tool. */
  readonly focusTool: string | null;
  readonly onFocused: () => void;
  readonly onOpenPage: (pageId: string) => void;
  /** Rules page: tools a change skips until a skill is answered on Skills. */
  readonly skillTools?: ReadonlySet<string>;
  /** Changes each time the person undoes what the note was about: the note goes. */
  readonly clearNote?: number;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState<string | null>(null);
  const [note, setNote] = useState<ReviewNote | null>(null);
  useEffect(() => { if (clearNote) setNote(null); }, [clearNote]);
  const listRef = useRef<HTMLUListElement>(null);
  useEffect(() => {
    const openRow = (event: Event) => {
      const detail = (event as CustomEvent<string | { space_id?: string; rowKey?: string }>).detail;
      const key = typeof detail === "string" && rows.some((candidate) => candidate.key === detail)
        ? detail
        : typeof detail === "string" && detail.startsWith("item:")
          ? rows.find((candidate) => (candidate.kind === "plan" || candidate.kind === "move") && candidate.answers?.includes(detail))?.key
        : typeof detail === "string" || detail?.space_id
          ? rows.find((candidate) => candidate.kind === "spaces" && candidate.spaces.some((space) => space.space_id === (typeof detail === "string" ? detail : detail.space_id)))?.key
          : detail?.rowKey;
      const row = rows.find((candidate) => candidate.key === key);
      if (!row) return;
      if (row.kind !== "plan" && row.kind !== "move") setOpen(row.key);
      const element = [...listRef.current?.querySelectorAll<HTMLElement>("[data-row]") ?? []].find((candidate) => candidate.dataset.row === key);
      element?.scrollIntoView?.({ block: "nearest" });
      element?.focus({ preventScroll: true });
    };
    window.addEventListener("wenlan:open-review-row", openRow);
    return () => window.removeEventListener("wenlan:open-review-row", openRow);
  }, [rows]);
  useEffect(() => {
    if (!focusTool) return;
    const row = rows.find((candidate) => (candidate.kind === "tool" ? [candidate.tool.id] : "tools" in candidate ? candidate.tools : []).includes(focusTool));
    // No row answers that tool: forget the ask, so a row that comes later never opens by itself.
    if (!row) { onFocused(); return; }
    if (row.kind !== "plan" && row.kind !== "move") setOpen(row.key);
    const element = listRef.current?.querySelector<HTMLElement>(`[data-row="${CSS.escape(row.key)}"]`);
    element?.scrollIntoView?.({ block: "nearest" });
    element?.focus({ preventScroll: true });
    onFocused();
  }, [focusTool, onFocused, rows]);
  const toggle = (key: string) => { setNote(null); setOpen((current) => current === key ? null : key); };
  const onNote = (next: ReviewNote) => setNote(next);
  if (!rows.length) return note ? <p className="rules-setup-note" role={note.failed ? "alert" : "status"}>{note.message}</p> : null;
  // A change that skips a tool until its review is answered says so once: on
  // that review's own row, which names it, or in the Rules page's skill line.
  const rowTools = new Set(rows.flatMap((row) => row.kind === "item" ? row.tools : []));
  const saidElsewhere = new Set([...rowTools, ...skillTools ?? []]);
  const skipping = new Set(rows.flatMap((row) => row.kind === "plan" ? row.plan.skipped_tools ?? [] : row.kind === "move" ? row.item.plan.skipped_tools ?? [] : [])
    .filter((skipped) => skipLine(skipped.reason_code, true) === "moveSkips").map((skipped) => targetAgentId(skipped.tool)));
  return (
    <section className="rules-need" aria-label={t("rulesSetup.reviewAction")}>
      <ul className="rules-need-list" ref={listRef}>
        {rows.map((row) => {
          const isOpen = open === row.key;
          const onToggle = () => toggle(row.key);
          if (row.kind === "plan") return <PlanRow key={row.key} rowKey={row.key} plan={row.plan} same={row.same} review={review} open={isOpen} onToggle={onToggle} saidElsewhere={saidElsewhere} />;
          if (row.kind === "updates") return <UpdatesRow key={row.key} rowKey={row.key} items={row.items} open={isOpen} onToggle={onToggle} onNote={onNote} />;
          if (row.kind === "spaces") return <SpacesRow key={row.key} rowKey={row.key} spaces={row.spaces} open={isOpen} onToggle={onToggle} onNote={onNote} />;
          if (row.kind === "spacesRead") return <SpacesReadRow key={row.key} rowKey={row.key} read={row.read} />;
          if (row.kind === "tool") return <ToolRow key={row.key} rowKey={row.key} tool={row.tool} />;
          if (row.kind === "move") return <MoveRow key={row.key} rowKey={row.key} item={row.item} review={review} open={isOpen} onToggle={onToggle} saidElsewhere={saidElsewhere} />;
          const { item } = row;
          if (review && item.kind === "tool_edit" && item.card.reason_code === "rule_file_removed" && item.card.files.length === 1) {
            return <RemovedRow key={row.key} rowKey={row.key} item={item} review={review} onNote={onNote} skipped={row.tools.some((tool) => skipping.has(tool))} />;
          }
          if (review && item.kind === "tool_edit" && item.card.reason_code === OWN_PERMISSIONS) {
            return <OwnPermissionsRow key={row.key} rowKey={row.key} item={item} review={review} open={isOpen} onToggle={onToggle} onNote={onNote} />;
          }
          if (review && item.kind === "skill_proposal") {
            if (item.proposal.twin) return <TwinSkillRow key={row.key} rowKey={row.key} item={item} open={isOpen} onToggle={onToggle} onNote={onNote} />;
            return <SkillRow key={row.key} rowKey={row.key} item={item} review={review} open={isOpen} onToggle={onToggle} onNote={onNote} />;
          }
          return <ItemRow key={row.key} rowKey={row.key} item={item} review={review} open={isOpen} onToggle={onToggle} onNote={onNote}
            skipped={row.tools.filter((tool) => skipping.has(tool))} />;
        })}
      </ul>
      {note && <p className="rules-setup-note" role={note.failed ? "alert" : "status"}>{note.message}</p>}
    </section>
  );
}

/** "Updates Claude Code, Codex and Cursor", with fewer names on a narrow row. */

/** A plan an AI tool proposed: the tools it updates, its parts and "Also
 *  does" steps under it, See changes for the exact text, and Apply, which
 *  takes the steps too. */
function PlanRow({ rowKey, plan, same, review, open, onToggle, saidElsewhere }: {
  readonly rowKey: string; readonly plan: PersonalRulePlan; readonly same?: readonly string[]; readonly review: RulesReviewList | undefined; readonly open: boolean; readonly onToggle: () => void;
  readonly saidElsewhere: ReadonlySet<string>;
}) {
  const { t, i18n } = useTranslation();
  const titleId = useId();
  const { busy, failed, answer } = usePlanAnswer(plan, same);
  const labels = planAnswers(t, plan, true);
  // A title that already counts the shared changes does not say them again,
  // unless plain text the count leaves out changed too.
  const parts = plan.proposer && sharedChangeCount(plan) > 0 && !plan.changes.some(({ diff }) => hidesPlainText(diff)) ? [] : planParts(t, i18n.resolvedLanguage, plan);
  const title = reviewItemTitle(t, { id: plan.id, kind: "personal_plan", plan, answers: [] }, { items: [], review_tools: {} });
  const updates = toolsLine(t, i18n.resolvedLanguage, "rulesSetup.need.updates", planReachTools(plan).map(targetDisplayName));
  return (
    <Row rowKey={rowKey} titleId={titleId} title={title} open={open}
      actions={<>
        <Button type="button" size="sm" variant="primary" disabled={busy || !!plan.blocked_tools.length} onClick={() => void answer(true)}>{labels.apply}</Button>
        <Button type="button" size="sm" aria-expanded={open} onClick={onToggle}>{t(open ? "rulesSetup.need.hideChanges" : "rulesSetup.need.seeChanges")}</Button>
        <Button type="button" size="sm" disabled={busy} onClick={() => void answer(false)}>{labels.no}</Button>
      </>}
      extra={<>
        {updates.length > 0 && <FitText className="rules-need-sub rules-need-why" texts={updates} />}
        {parts.length > 0 && <ul className="rules-need-parts">
          {parts.map((part) => <li key={part}>{part}</li>)}
        </ul>}
        <AlsoDoesLines plan={plan} className="rules-need-parts rules-need-also" />
        <SkipLines plan={plan} review={review} ownId={plan.id} saidElsewhere={saidElsewhere} />
        {!!plan.blocked_tools.length && <p className="rules-need-sub">{t("rulesSetup.reviewRemaining")}</p>}
        {failed && <p className="rules-setup-note" role="alert">{t(failed)}</p>}
      </>}>
      <RulesSetupDiffArea><article className="rules-setup-review is-embedded" aria-labelledby={titleId}>
        <PersonalRuleDetails plan={plan} inRow />
      </article></RulesSetupDiffArea>
    </Row>
  );
}

/** The rules a move takes from pages, by their text, from its changes. */
function movedRules(plan: PersonalRulePlan): string[] {
  return [...new Set(plan.changes.flatMap((change) => change.diff.split("\n")
    .filter((line) => line.startsWith("+") && !line.startsWith("+++"))
    .map((line) => line.slice(1).replace(/^\s*(?:[-*+]|\d+[.)])\s+/u, "").trim())
    .filter(Boolean)))];
}

/** The move of page rules into the rules every tool gets: up to three rules
 *  are named on the row, more open with "See the N rules"; Move them answers. */
function MoveRow({ rowKey, item, review, open, onToggle, saidElsewhere }: {
  readonly rowKey: string; readonly item: RulesReviewItem & { kind: "personal_plan" }; readonly review: RulesReviewList | undefined;
  readonly open: boolean; readonly onToggle: () => void; readonly saidElsewhere: ReadonlySet<string>;
}) {
  const { t } = useTranslation();
  const titleId = useId();
  const { plan } = item;
  const { busy, failed, answer } = usePlanAnswer(plan);
  const count = plan.page_merge?.rule_count ?? 0;
  const rules = movedRules(plan);
  // Lines left out for a key are listed only in the opened rules, so those stay behind See.
  const inline = count <= 3 && rules.length === count && !plan.page_merge?.excluded.length;
  return (
    <Row rowKey={rowKey} titleId={titleId} title={reviewItemTitle(t, item, review ?? { items: [], review_tools: {} })} open={open && !inline}
      extra={<>
        {inline && <ul className="rules-need-rules" aria-label={t("rulesSetup.need.movedRules")}>{rules.map((rule) => <li key={rule}>{rule}</li>)}</ul>}
        <p className="rules-need-sub rules-need-why">{t("rulesSetup.need.whyMove")}</p>
        {/* Move them takes these steps too (UX-SKILL-40), so the row says so. */}
        <AlsoDoesLines plan={plan} className="rules-need-parts rules-need-also" />
        <SkipLines plan={plan} review={review} ownId={item.id} saidElsewhere={saidElsewhere} />
        {failed && <p className="rules-setup-note" role="alert">{t(failed)}</p>}
      </>}
      actions={<>
        <Button type="button" size="sm" variant="primary" disabled={busy} onClick={() => void answer(true)}>{t("rulesSetup.need.moveThem", { count })}</Button>
        {!inline && <Button type="button" size="sm" aria-expanded={open} onClick={onToggle}>
          {open ? t("rulesSetup.need.hideRules") : t("rulesSetup.need.seeRules", { count })}</Button>}
        <Button type="button" size="sm" disabled={busy} onClick={() => void answer(false)}>{planAnswers(t, plan, true).no}</Button>
      </>}>
      <RulesSetupDiffArea><article className="rules-setup-review is-embedded" aria-labelledby={titleId}>
        <PersonalRuleDetails plan={plan} inRow />
      </article></RulesSetupDiffArea>
    </Row>
  );
}

const OWN_PERMISSIONS = "own_permissions_changed";
const PERMISSIONS_SHOWN = 3;

/** The permissions a card names. A line taken out right before its new
 *  wording is one changed permission. */
export function ownPermissionChanges(diff: string): { readonly kind: "removed" | "added" | "changed"; readonly before?: string; readonly after?: string }[] {
  const lines = diff.split("\n").filter((line) => /^[-+]/u.test(line));
  const changes: { kind: "removed" | "added" | "changed"; before?: string; after?: string }[] = [];
  let open: string | undefined;
  for (const line of lines) {
    const text = line.slice(1);
    if (line.startsWith("-")) {
      if (open !== undefined) changes.push({ kind: "removed", before: open });
      open = text;
    } else {
      changes.push(open === undefined ? { kind: "added", after: text } : { kind: "changed", before: open, after: text });
      open = undefined;
    }
  }
  if (open !== undefined) changes.push({ kind: "removed", before: open });
  return changes;
}

/** Permissions a tool changed in its own file: one row that names them. Wenlan
 *  neither copies nor puts back a permission, so there is one answer. */
function OwnPermissionsRow({ rowKey, item, review, open, onToggle, onNote }: {
  readonly rowKey: string; readonly item: RulesReviewItem & { kind: "tool_edit" }; readonly review: RulesReviewList;
  readonly open: boolean; readonly onToggle: () => void; readonly onNote: (note: ReviewNote) => void;
}) {
  const { t } = useTranslation();
  const titleId = useId();
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  const tool = rulesSetupName(review.review_tools[item.card.files[0]]?.name) || t("rulesSetup.thisTool");
  // What a tool may do now comes before what it may no longer do.
  const changes = ownPermissionChanges(item.card.diff);
  const ordered = [...changes.filter(({ kind }) => kind !== "removed"), ...changes.filter(({ kind }) => kind === "removed")];
  const onlyRemoved = ordered.every(({ kind }) => kind === "removed");
  const more = ordered.length > PERMISSIONS_SHOWN;
  const words = ({ kind, before = "", after = "" }: (typeof ordered)[number]) => kind === "changed"
    ? t("rulesSetup.need.permissionChanged", { before, after })
    : onlyRemoved ? before : t(kind === "added" ? "rulesSetup.need.permissionAdded" : "rulesSetup.need.permissionRemoved", { permission: before || after });
  async function seen() {
    setBusy(true);
    try {
      const result = await applyRulesReview({ id: item.card.id, action: "tool_only" });
      if (result.blocked.length) onNote({ failed: false, message: t("rulesSetup.reviewRemaining") });
      else await dropAnswered(client, (other) => other.id === item.id);
    } catch (error) {
      onNote({ failed: true, message: t(isRulesBusy(error) ? "rulesSetup.busyNothingChanged" : "rulesSetup.changeFailed") });
    } finally {
      await refreshRulesSetup(client);
      setBusy(false);
    }
  }
  return (
    <Row rowKey={rowKey} titleId={titleId} open={false}
      title={t(onlyRemoved ? "rulesSetup.need.permissionsRemoved" : "rulesSetup.need.permissionsChanged", { tool, count: ordered.length })}
      extra={<>
        <p className="rules-need-sub rules-need-why">{t("rulesSetup.need.whyPermissions", { tool })}</p>
        <ul className="rules-need-rules" aria-labelledby={titleId}>
          {(open ? ordered : ordered.slice(0, PERMISSIONS_SHOWN)).map((change, index) => <li key={index}>{words(change)}</li>)}
        </ul>
      </>}
      actions={<>
        <Button type="button" size="sm" variant="primary" disabled={busy} onClick={() => void seen()}>{t("rulesSetup.need.gotIt")}</Button>
        {more && <Button type="button" size="sm" aria-expanded={open} onClick={onToggle}>
          {open ? t("rulesSetup.need.showFewer") : t("rulesSetup.need.showAll", { count: ordered.length })}</Button>}
      </>} />
  );
}

/** A tool's rules file deleted outside Wenlan: the answer needs no reading,
 *  so Put it back and Leave it sit on the row and answer in one tap. */
function RemovedRow({ rowKey, item, review, onNote, skipped }: {
  readonly rowKey: string; readonly item: RulesReviewItem & { kind: "tool_edit" }; readonly review: RulesReviewList; readonly onNote: (note: ReviewNote) => void;
  /** A rule change above skips this tool until this row is answered. */
  readonly skipped: boolean;
}) {
  const { t } = useTranslation();
  const titleId = useId();
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const tool = rulesSetupName(review.review_tools[item.card.files[0]]?.name) || t("rulesSetup.thisTool");
  async function answer(action: PullbackAction) {
    setBusy(true);
    setFailed(null);
    try {
      const result = await applyRulesReview({ id: item.card.id, action });
      if (result.blocked.length) onNote({ failed: false, message: t("rulesSetup.reviewRemaining") });
      else await dropAnswered(client, (other) => other.id === item.id);
    } catch (error) {
      setFailed(t(isRulesBusy(error) ? "rulesSetup.busyNothingChanged" : "rulesSetup.changeFailed"));
    } finally {
      await refreshRulesSetup(client);
      setBusy(false);
    }
  }
  return (
    <Row rowKey={rowKey} titleId={titleId} open={false}
      title={[t("rulesSetup.need.putBackTitle", { tool }), t("rulesSetup.need.putBackTitleShort", { tool })]}
      extra={<>
        <FitText className="rules-need-sub rules-need-why" texts={[t("rulesSetup.need.whyLeave", { tool })]} />
        {skipped && <FitText className="rules-need-sub rules-need-skip" texts={[t("rulesSetup.need.skipsUntilThis", { tool }), t("rulesSetup.need.skipsUntilThisShort", { tool })]} />}
        {failed && <p className="rules-setup-note" role="alert">{failed}</p>}
      </>}
      actions={<>
        {item.answers.includes("revert") && <Button type="button" size="sm" variant="primary" disabled={busy} onClick={() => void answer("revert")}>{t("rulesSetup.putBack")}</Button>}
        {item.answers.includes("tool_only") && <Button type="button" size="sm" disabled={busy} onClick={() => void answer("tool_only")}>{t("rulesSetup.need.leaveIt")}</Button>}
      </>} />
  );
}

/** A new skill's text as it reads: its front matter (name and description,
 *  already on the row) left out, every line kept and wrapped, never cut. */
export const skillBodyText = (text: string) => text.replace(/\r\n?/gu, "\n").replace(/^\uFEFF?---\n[\s\S]*?\n---\n?/u, "").replace(/^\n+/u, "").trimEnd();
export function SkillText({ text }: { readonly text: string }) {
  return <pre className="rules-need-skill-text" dir="auto">{skillBodyText(text)}</pre>;
}

/** Each file an answer writes, one line per tool: create, update or remove
 *  its copy, and any permission change. */
function SkillDeliveryFiles({ files }: { readonly files: SkillPreview["delivery"]["files"] }) {
  const { t } = useTranslation();
  return <ul className="rules-setup-files">{files.map((file, index) => {
    const owner = file.path ? skillPathTool(file.path) : undefined;
    const change = rulesSetupMessage(t, !file.before ? "create_copy" : !file.after ? "remove_copy" : "replace_copy");
    const mode = file.before && file.after && file.before.permissions !== file.after.permissions ? ` · ${file.before.permissions} → ${file.after.permissions}` : "";
    return <li key={`${file.path ?? ""}:${index}`}>{owner ? `${toolDisplayName(owner)}: ` : ""}{change}{mode}</li>;
  })}</ul>;
}

/** Why Use in all tools is off when the preview holds blocked destinations,
 *  naming the tools whose skills folder Wenlan can't write. */
function skillBlockedLines(t: TFunction, language: string | undefined, blocked: readonly string[], ownCopy: readonly string[] = [], name = "", canKeep = false, button = t("rulesSetup.allTools")): string[] {
  const toolsOf = (paths: readonly string[]) => [...new Set(paths.flatMap((path) => {
    const tool = skillPathTool(path);
    return tool ? [toolDisplayName(tool)] : [];
  }))];
  const tools = toolsOf(blocked);
  if (!tools.length) return [t("rulesSetup.need.skillBlockedUnknown", { button })];
  // When every blocked tool already keeps its own, different copy, that is the reason; never a permission problem.
  if (blocked.every((path) => ownCopy.includes(path))) return [`${t("rulesSetup.need.skillBlockedOwn", { count: tools.length, tools: toolList(language, tools), name, button })}${t("rulesSetup.need.sentenceGap")}${t(canKeep ? "rulesSetup.need.skillBlockedOwnKeep" : "rulesSetup.need.skillBlockedOwnLeave")}`];
  const list = toolList(language, tools);
  return [t("rulesSetup.need.skillBlocked", { count: tools.length, tools: list, button }), t("rulesSetup.need.skillBlockedShort", { count: tools.length, tools: list })];
}

/** One skill several tools each keep as their own, different copy (UX-SKILL-53): one plain line
 *  on who is newer, See changes between the newer and the next copy, and two answers. Nothing is greyed:
 *  the newer copy goes to the tools that already hold the skill. */
function TwinSkillRow({ rowKey, item, open, onToggle, onNote }: {
  readonly rowKey: string; readonly item: RulesReviewItem & { kind: "skill_proposal" };
  readonly open: boolean; readonly onToggle: () => void; readonly onNote: (note: ReviewNote) => void;
}) {
  const { t, i18n } = useTranslation();
  const language = i18n.resolvedLanguage;
  const titleId = useId();
  const client = useQueryClient();
  const { proposal } = item;
  const twin = proposal.twin!;
  const name = humanName(proposal.name);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const scope = { kind: "tool" as const, tool: twin.newer };
  async function answer(keep: boolean) {
    setBusy(true);
    setFailed(null);
    try {
      if (keep) await reviewRulesSkill({ id: proposal.id, action: "dismiss" });
      else {
        const result = await reviewRulesSkill({ id: proposal.id, action: "preview", scope });
        if (!isSkillPreview(result) || result.delivery.blocked.length) throw new Error("Skill review is blocked");
        await reviewRulesSkill({ id: proposal.id, action: "accept", scope, token: result.delivery.token });
      }
      await client.cancelQueries({ queryKey: [...SKILL_PREVIEW_KEY, proposal.id] });
      client.removeQueries({ queryKey: [...SKILL_PREVIEW_KEY, proposal.id] });
      await dropAnswered(client, (other) => other.id === item.id);
      onNote({ failed: false, message: keep ? t("rulesSetup.need.skillTwinKept", { name }) : t("rulesSetup.need.skillTwinUsed", { name, tools: toolList(language, [twin.newer, ...twin.older].map(savedToolName)) }) });
    } catch (error) {
      setFailed(t(isRulesBusy(error) ? "rulesSetup.busyNothingChanged" : isSkillReviewStale(error) ? "rulesSetup.need.skillChanged" : "rulesSetup.changeFailed"));
    } finally {
      await refreshRulesSetup(client, true);
      setBusy(false);
    }
  }
  const actions = <>
    <Button type="button" size="sm" variant="primary" disabled={busy} onClick={() => void answer(false)}>{t("rulesSetup.need.skillTwinUseNewer")}</Button>
    <Button type="button" size="sm" variant="ghost" disabled={busy} onClick={() => void answer(true)}>{t("rulesSetup.need.skillTwinKeep")}</Button>
  </>;
  return (
    <Row rowKey={rowKey} titleId={titleId} title={skillProposalTitle(t, proposal, savedToolName)} open={open}
      extra={<>
        <p className="rules-need-sub rules-need-why">{t("rulesSetup.need.skillTwinNewer", { tool: savedToolName(twin.newer) })}</p>
        <button type="button" className="rules-need-link" aria-expanded={open} onClick={onToggle}>
          {t(open ? "rulesSetup.need.hideChanges" : "rulesSetup.need.seeChanges")}</button>
        {failed && <p className="rules-setup-note" role="alert">{failed}</p>}
      </>}
      actions={actions} narrowActions={actions}>
      <RulesSetupDiffArea><article className="rules-setup-review is-embedded" aria-labelledby={titleId}>
        {proposal.files.map((file) => <section key={file.path} className="rules-need-change">
          {proposal.files.length > 1 && <h3><RulesSetupFileLabel path={file.path} /></h3>}
          {file.diff ? <RulesSetupDiff diff={file.diff} exact />
            : file.text !== null ? <RulesSetupSkillText text={file.text} /> : <p className="rules-need-sub">{rulesSetupMessage(t)}</p>}
        </section>)}
      </article></RulesSetupDiffArea>
    </Row>
  );
}

/** A tool name short enough for its "<tool> only" button to share one row
 *  with the others at 400px; a longer one reads "This tool only". */
const SHORT_TOOL_NAME = 12;

/** A new skill written in one tool: what it does, where it came from, and
 *  what Use in all tools changes, before the buttons (UX-SKILL-16). Use in
 *  all tools and No answer in one tap and wait until what Use in all tools
 *  changes is known; "<tool> only" answers in one tap only when it writes
 *  nothing, and otherwise lists what it writes and asks once more. See
 *  changes shows the skill's text and each file every tool gets. */
function SkillRow({ rowKey, item, review, open, onToggle, onNote }: {
  readonly rowKey: string; readonly item: RulesReviewItem & { kind: "skill_proposal" }; readonly review: RulesReviewList;
  readonly open: boolean; readonly onToggle: () => void; readonly onNote: (note: ReviewNote) => void;
}) {
  const { t, i18n } = useTranslation();
  const titleId = useId();
  const client = useQueryClient();
  const { proposal } = item;
  const agent = proposal.origin.kind === "agent";
  const update = agent && !!proposal.changes;
  const othersWait = !!(proposal.other_versions?.length || proposal.also_saved_by?.length);
  const yes = t(update ? "rulesSetup.updateAllTools" : "rulesSetup.allTools");
  const origin = proposal.origin.kind === "agent" ? (proposal.scope.kind === "tool" ? proposal.scope.tool : undefined) : proposal.origin.tool;
  const ownTool = rulesSetupName(review.review_tools[item.id]?.name) || (origin ? toolDisplayName(origin) : t("rulesSetup.thisTool"));
  // The same change in several tools is one card: its answers name them all (UX-SKILL-53).
  const sameIn = (proposal.same_in ?? []).map(toolDisplayName);
  const tool = sameIn.length ? toolList(i18n.resolvedLanguage, [ownTool, ...sameIn]) : ownTool;
  const name = humanName(proposal.name);
  const offersAll = item.answers.includes("all_tools");
  const shared = useQuery({
    queryKey: [...SKILL_PREVIEW_KEY, proposal.id, "shared"],
    queryFn: () => reviewRulesSkill({ id: proposal.id, action: "preview", scope: { kind: "shared" } }),
    enabled: offersAll, staleTime: 15_000, ...BUSY_RETRY,
  });
  const sharedFailed = readHealth(shared) === "failed";
  const data = shared.data;
  // A refetch keeps the last preview: an outdated answer still turns the yes off.
  const outdated = agent && isSkillOutdated(shared.error);
  const loaded = isSkillPreview(data) && !sharedFailed && !outdated ? data : undefined;
  const blocked = loaded?.delivery.blocked.length ? skillBlockedLines(t, i18n.resolvedLanguage, loaded.delivery.blocked, loaded.delivery.blocked_own_copy, name, item.answers.includes("tool_only") && !!origin, yes) : undefined;
  const preview: SkillPreview | undefined = loaded && !blocked ? loaded : undefined;
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  // "<tool> only" writes files: they are listed here and the answer asks once more.
  const [keep, setKeep] = useState<SkillPreview | null>(null);
  const summary = skillSummary(proposal.files.find((file) => /(?:^|[\\/])SKILL\.md$/iu.test(file.path))?.text ?? proposal.files[0]?.text);
  const consequences = preview ? skillConsequences(t, i18n.resolvedLanguage, name, preview, update ? "rulesSetup.need.updates" : undefined) : undefined;
  // "Update in all tools" already says each listed tool's copy is replaced, unless a tool's own version goes too.
  const each = update && !loaded?.delivery.cleared_overrides?.length ? [t("rulesSetup.need.skillReplacesEach")] : [];
  const toolScope = { kind: "tool" as const, tool: origin ?? "" };
  async function answer(action: PullbackAction | "keep_confirmed") {
    setBusy(true);
    setFailed(null);
    let answered = true;
    let dismissed = false;
    const sentBefore = new Set((review.sent ?? []).map((line) => line.id));
    try {
      let result: Awaited<ReturnType<typeof reviewRulesSkill>> | undefined;
      if (action === "dismiss") await reviewRulesSkill({ id: proposal.id, action: "dismiss" });
      else if (action === "all_tools") {
        if (!preview) return;
        result = await reviewRulesSkill({ id: proposal.id, action: "accept", scope: { kind: "shared" }, token: preview.delivery.token });
      } else if (action === "keep_confirmed") {
        if (!keep) return;
        result = await reviewRulesSkill({ id: proposal.id, action: "accept", scope: toolScope, token: keep.delivery.token });
      } else {
        // Kept in the tool it came from it usually writes nothing; if it does, show what first.
        const toolPreview = await reviewRulesSkill({ id: proposal.id, action: "preview", scope: toolScope });
        if (!isSkillPreview(toolPreview) || toolPreview.delivery.blocked.length) throw new Error("Skill review is blocked");
        if (toolPreview.delivery.files.length) {
          answered = false;
          setKeep(toolPreview);
          return;
        }
        result = await reviewRulesSkill({ id: proposal.id, action: "accept", scope: toolScope, token: toolPreview.delivery.token });
      }
      dismissed = agent && action === "dismiss";
      setKeep(null);
      if (agent && result && "delivery" in result && result.delivery?.blocked.length) {
        // Said by the list: the refreshed row can be a new one.
        onNote({ failed: false, message: t("rulesSetup.reviewRemaining") });
        return;
      }
      // Answered: nothing checks the old proposal again, and its row leaves now.
      await client.cancelQueries({ queryKey: [...SKILL_PREVIEW_KEY, proposal.id] });
      client.removeQueries({ queryKey: [...SKILL_PREVIEW_KEY, proposal.id] });
      await dropAnswered(client, (other) => other.id === item.id);
      if (!(agent && (action === "dismiss" || action === "all_tools"))) onNote({ failed: false, message: action === "dismiss" ? t(agent ? (othersWait ? "rulesSetup.need.skillLeftOutNext" : "rulesSetup.need.skillLeftOutAgent") : sameIn.length ? "rulesSetup.need.skillLeftOutSame" : "rulesSetup.need.skillLeftOut", { name, tool }) : t(update ? "rulesSetup.need.skillUpdated" : "rulesSetup.need.skillSaved", { name }) });
    } catch (error) {
      setKeep(null);
      setFailed(t(isRulesBusy(error) ? "rulesSetup.busyNothingChanged" : isSkillReviewStale(error) ? "rulesSetup.need.skillChanged" : "rulesSetup.changeFailed"));
      void shared.refetch();
    } finally {
      if (answered) await refreshRulesSetup(client, true);
      if (dismissed) {
        const after = client.getQueryData<RulesReviewList>(RULES_REVIEW_QUERY_KEY);
        if (!after?.sent?.some((line) => line.name === proposal.name && line.answer === "dismissed" && !sentBefore.has(line.id))) onNote({ failed: false, message: t(othersWait ? "rulesSetup.need.skillLeftOutNext" : "rulesSetup.need.skillLeftOutAgent", { name }) });
      }
      setBusy(false);
    }
  }
  // Until what Use in all tools changes is known, no answer is offered; if it
  // can't be known, Use in all tools stays off and the other answers work. An
  // AI tool's skill can be left out at once, and no tool takes an outdated one.
  const health = readHealth(shared);
  const loading = offersAll && shared.data === undefined && (health === "ok" || health === "busy");
  const only = sameIn.length ? t("rulesSetup.need.skillOnlyThese") : tool.length > SHORT_TOOL_NAME ? t("rulesSetup.need.skillOnlyThis") : t("rulesSetup.need.skillOnly", { tool });
  // The three answers; on a row too narrow for them, "Use in all tools" and
  // "Claude Code only" read "All tools" and "This tool only".
  const answers = (allTools: string, toolOnly: string) => <>
    {offersAll && !outdated && <Button type="button" size="sm" variant="primary" disabled={busy || !preview} onClick={() => void answer("all_tools")}>{allTools}</Button>}
    {item.answers.includes("tool_only") && origin && !outdated && <Button type="button" size="sm" disabled={busy || loading} onClick={() => void answer("tool_only")}>{toolOnly}</Button>}
    {agent && <Button type="button" size="sm" aria-expanded={open} onClick={onToggle}>{t(open ? "rulesSetup.need.hideChanges" : "rulesSetup.need.seeChanges")}</Button>}
    {item.answers.includes("dismiss") && <Button type="button" size="sm" variant="ghost" disabled={busy || (loading && !agent)} onClick={() => void answer("dismiss")}>{t("rulesSetup.need.leaveOut")}</Button>}
  </>;
  return (
    <Row rowKey={rowKey} titleId={titleId} title={skillProposalTitle(t, proposal)} open={open}
      extra={<>
        {/* An AI tool's card stays short: what the skill does and the finer points are under See changes. */}
        {summary && !agent && <p className="rules-need-sub rules-need-summary">{summary}</p>}
        {/* The changed-copy title names its source. Keep the list when it names additional tools. */}
        {(!proposal.changes || proposal.origin.kind !== "tool" || sameIn.length > 1) &&
          <FitText className="rules-need-sub rules-need-why" texts={[proposal.origin.kind === "agent" ? skillSavedLines(t, proposal).filter((line) => !outdated || line !== t("rulesSetup.need.hold.skill_changed")).join(t("rulesSetup.need.sentenceGap")) : t("rulesSetup.need.whySkillFrom", { tool })]} />}
        {agent && proposal.base_conflict && <p className="rules-need-sub">{t("rulesSetup.need.skillConflict")}</p>}
        {consequences?.reaches.length ? <FitText className="rules-need-sub rules-need-effect" texts={agent ? consequences.reaches.slice(0, 1) : consequences.reaches} /> : null}
        {consequences?.lines.filter((line) => !agent || !each.includes(line)).map((line) => <p key={line} className="rules-need-sub rules-need-effect">{line}</p>)}
        {blocked && <FitText className="rules-need-sub rules-need-effect" texts={blocked} />}
        {offersAll && !loaded && (loading ? <p className="rules-need-sub" role="status">{t("rulesSetup.need.skillChecking")}</p>
          : outdated ? <p className="rules-need-sub">{t("rulesSetup.need.skillOutdated")}</p>
          : <RulesReadState health={health === "stillBusy" ? health : "failed"} retry={() => void shared.refetch()}
            failed={t("rulesSetup.need.skillCheckFailed", { button: yes })} className="rules-need-sub" />)}
        {!agent && <button type="button" className="rules-need-link" aria-expanded={open} onClick={onToggle}>
          {t(open ? "rulesSetup.need.hideChanges" : "rulesSetup.need.seeChanges")}</button>}
        {keep && <div className="rules-need-keep" role="group" aria-label={only}>
          <p className="rules-need-sub">{t("rulesSetup.need.skillKeepAlso")}</p>
          <SkillDeliveryFiles files={keep.delivery.files} />
        </div>}
        {failed && <p className="rules-setup-note" role="alert">{failed}</p>}
      </>}
      actions={keep ? <>
        <Button type="button" size="sm" variant="primary" disabled={busy} onClick={() => void answer("keep_confirmed")}>{only}</Button>
        <Button type="button" size="sm" variant="ghost" disabled={busy} onClick={() => setKeep(null)}>{t("rulesSetup.cancel")}</Button>
      </> : answers(yes, only)}
      narrowActions={keep ? undefined : answers(agent ? yes : t("rulesSetup.need.allToolsShort"), t(sameIn.length ? "rulesSetup.need.skillOnlyThese" : "rulesSetup.need.skillOnlyThis"))}>
      {/* The skill as it reads, not as a diff: the lines above already say
          what each tool gets, so they are not listed again. */}
      {agent ? <article className="rules-setup-review is-embedded" aria-labelledby={titleId}>
        {summary && <p className="rules-need-sub rules-need-summary">{summary}</p>}
        {proposal.origin.kind === "agent" && proposal.base_changed && <p className="rules-need-sub">{t("rulesSetup.need.skillBaseChanged", { agent: toolDisplayName(proposal.origin.agent) })}</p>}
        {consequences?.lines.filter((line) => each.includes(line)).map((line) => <p key={line} className="rules-need-sub rules-need-effect">{line}</p>)}
        <SkillProposalDetails proposal={proposal} inRow />
      </article> : <RulesSetupDiffArea><article className="rules-setup-review is-embedded" aria-labelledby={titleId}>
        {proposal.files.map((file) => <section key={file.path} className="rules-need-change">
          {proposal.files.length > 1 && <h3><RulesSetupFileLabel path={file.path} /></h3>}
          {file.diff ? <RulesSetupDiff diff={file.diff} exact />
            : file.text !== null ? <RulesSetupSkillText text={file.text} /> : <p className="rules-need-sub">{rulesSetupMessage(t)}</p>}
        </section>)}
      </article></RulesSetupDiffArea>}
    </Row>
  );
}

/** Any other waiting item: its card opens in place under the row. */
function ItemRow({ rowKey, item, review, open, onToggle, onNote, skipped }: {
  readonly rowKey: string; readonly item: RulesReviewItem; readonly review: RulesReviewList | undefined;
  readonly open: boolean; readonly onToggle: () => void; readonly onNote: (note: ReviewNote) => void;
  /** Tools a rule change above skips until this row is answered. */
  readonly skipped: readonly string[];
}) {
  const { t, i18n } = useTranslation();
  const titleId = useId();
  const edited = item.kind === "tool_edit" && item.card.reason_code === "read_when_needed_edit";
  const overview = useRulesOverview(edited);
  if (!review) return null;
  // One line says what each answer does, or where it came from.
  const why = reviewItemWhy(t, item, review);
  return (
    <Row rowKey={rowKey} titleId={titleId} title={reviewItemTitles(t, item, review, overview.data)} open={open}
      extra={<>
        {why.length > 0 && <FitText className="rules-need-sub rules-need-why" texts={why} />}
        {skipped.length > 0 && <p className="rules-need-sub rules-need-skip">{t("rulesSetup.need.skipsUntilThis", {
          tool: toolList(i18n.resolvedLanguage, skipped.map((id) => toolDisplayName(id))) })}</p>}
      </>}
      actions={<ReviewToggle open={open} onToggle={onToggle} />}>
      <RulesSetupReviews review={{ ...review, items: [item] }} embedded={{ labelledBy: titleId, onNote }} />
    </Row>
  );
}

/** A tool held as it is: the reason and its one step. */
function ToolRow({ rowKey, tool }: { readonly rowKey: string; readonly tool: NeedToolRow }) {
  const titleId = useId();
  // A held file has nothing to review: the row says why and the one step (UX-SKILL-30).
  return (
    <Row rowKey={rowKey} titleId={titleId} title={`${tool.name} · ${tool.label}`} open={false}
      extra={tool.reason && <p className="rules-need-sub">{tool.reason}</p>} />
  );
}

/** The Spaces read is busy or failed: only this row says so; the rest of the
 *  list shows as usual. */
function SpacesReadRow({ rowKey, read }: { readonly rowKey: string; readonly read: SpacesRead }) {
  const { t } = useTranslation();
  const titleId = useId();
  return (
    <Row rowKey={rowKey} titleId={titleId} title={t("rulesSetup.need.spacesLoading")} open={false}
      extra={<RulesReadState health={read.health} retry={read.retry} failed={t("rulesSetup.need.spacesFailed")} className="rules-need-sub" />} />
  );
}

/** A single prompt leads into a compact tile review for Spaces whose rules came from pages. */
function SpacesRow({ rowKey, spaces, open, onToggle, onNote }: {
  readonly rowKey: string; readonly spaces: readonly SpaceRulesSuggestion[]; readonly open: boolean;
  readonly onToggle: () => void; readonly onNote: (note: ReviewNote) => void;
}) {
  const { t, i18n } = useTranslation();
  const titleId = useId();
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [progress, setProgress] = useState<{ at: number; count: number } | null>(null);
  const answered = (spaceId: string) => client.setQueryData<SpaceRulesSuggestion[]>(
    HOW_I_WORK_QUERY_KEYS.spaceSuggestions, (current) => current?.filter((item) => item.space_id !== spaceId) ?? []);
  const changedPages = (names: readonly string[]) => {
    for (const name of names) void client.invalidateQueries({ queryKey: ["space-pages", name] });
    void client.invalidateQueries({ queryKey: ["pages"] });
  };
  // The Spaces the person accepted one by one: the library-wide yes needs one of them.
  const acceptedHere = useRef<string[]>([]);
  async function answer(space: SpaceRulesSuggestion, accept: boolean) {
    if (busy) return;
    setBusy(true);
    setFailed(null);
    try {
      // An answer on one Space is for that Space alone. Once every Space shown
      // has an answer and at least one was an Accept, the last call also gives
      // the library's yes (UX-SKILL-55).
      const last = spaces.length === 1;
      if (accept) await acceptSpaceRules(space.space_id, !last);
      else {
        await declineSpaceRules(space.space_id, true);
        if (last && acceptedHere.current.length > 0) await acceptSpaceRules(acceptedHere.current[0], false);
      }
      if (accept) acceptedHere.current.push(space.space_id);
      answered(space.space_id);
      if (accept) {
        void client.invalidateQueries({ queryKey: HOW_I_WORK_QUERY_KEYS.spaceSuggestions });
        changedPages([space.space_name]);
        await refreshRulesSetup(client);
      }
    } catch (error) {
      setFailed(isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : t("howIWork.ask.failed"));
    } finally {
      setBusy(false);
    }
  }
  // Accept all remains the existing sequential, per-Space action, with progress
  // and a partial-completion message if an answer fails partway through.
  async function acceptAll() {
    setBusy(true);
    setFailed(null);
    const done: string[] = [];
    try {
      for (const [index, space] of spaces.entries()) {
        setProgress({ at: index + 1, count: spaces.length });
        // The person saw every one of these Spaces, so each Accept is their own
        // yes for that Space alone: none is left for the evidence bar to judge.
        // The last also gives the library's one yes.
        await acceptSpaceRules(space.space_id, index + 1 < spaces.length);
        answered(space.space_id);
        done.push(space.space_name);
      }
      onNote({ failed: false, message: t("rulesSetup.need.spacesAccepted", { count: spaces.length }) });
    } catch (error) {
      setFailed(done.length
        ? t(isRulesBusy(error) ? "rulesSetup.need.spacesPartlyBusy" : "rulesSetup.need.spacesPartly", { done: done.length, count: spaces.length })
        : isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : t("howIWork.ask.failed"));
    } finally {
      if (done.length) {
        void client.invalidateQueries({ queryKey: HOW_I_WORK_QUERY_KEYS.spaceSuggestions });
        changedPages(done);
        void refreshRulesSetup(client);
      }
      setProgress(null);
      setBusy(false);
    }
  }
  // No leaves every Space's new rules out, as `wenlan rules review spaces no` does.
  async function declineAll() {
    setBusy(true);
    setFailed(null);
    const done: string[] = [];
    try {
      for (const space of spaces) {
        await declineSpaceRules(space.space_id, true);
        answered(space.space_id);
        done.push(space.space_name);
      }
      onNote({ failed: false, message: t("rulesSetup.need.spacesDeclined") });
    } catch (error) {
      setFailed(isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : t("howIWork.ask.failed"));
    } finally {
      if (done.length) void client.invalidateQueries({ queryKey: HOW_I_WORK_QUERY_KEYS.spaceSuggestions });
      setBusy(false);
    }
  }
  // One plain card: it names the Spaces and how many rules wait, then the same
  // three answers as every other ask on the page (UX-SKILL-55).
  const ruleTotal = spaces.reduce((sum, space) => sum + space.lines.length, 0);
  const language = i18n.resolvedLanguage;
  const names = spaces.map((space) => space.space_name);
  const named = names.length <= 3 ? toolList(language, names)
    : t("rulesSetup.need.andMore", { tools: latinGap(language, names.slice(0, 2).join(language?.startsWith("zh") ? "、" : ", ")), count: names.length - 2 });
  const line = t(`rulesSetup.need.spacesLine_${spaces.length === 1 ? "oneSpace" : "manySpaces"}_${ruleTotal === 1 ? "oneRule" : "manyRules"}`, { names: latinGap(language, named), rules: ruleTotal });
  return (
    <Row rowKey={rowKey} titleId={titleId} title={t("rulesSetup.need.spacesCardTitle")} open={open}
      extra={<>
        <p className="rules-need-sub rules-need-why">{line}</p>
        <p className="rules-need-sub">{t(spaces.some((space) => space.lines.some((candidate) => candidate.general)) ? "rulesSetup.need.whySpacesEvery" : "rulesSetup.need.spacesReviewLine")}</p>
        {progress && <p className="rules-need-sub" role="status">{t("rulesSetup.need.accepting", progress)}</p>}
        {failed && !open && <p className="rules-setup-note" role="alert">{failed}</p>}
      </>}
      actions={<>
        <Button type="button" size="sm" variant="primary" disabled={busy} onClick={() => void acceptAll()}>{t("rulesSetup.need.acceptAll")}</Button>
        <Button type="button" size="sm" aria-expanded={open} onClick={onToggle}>{t(open ? "rulesSetup.need.hideSpaceRules" : "rulesSetup.need.goThroughSpaces")}</Button>
        <Button type="button" size="sm" disabled={busy} onClick={() => void declineAll()}>{t("rulesSetup.no")}</Button>
      </>}>
      <ul className="skills-list-tiles space-rules-tiles" aria-labelledby={titleId}>
        {spaces.map((space) => {
          const pageCount = new Set(space.lines.map((line) => line.source_page_id)).size;
          return <li key={space.space_id} className="skills-list-tile">
            <div className="skills-tile-content">
              <span className="skills-tile-title">{space.space_name}</span>
              <span className="skills-tile-description">{t(`rulesSetup.need.${space.lines.length === 1 ? "spaceRuleCount" : "spaceRulesCount"}_${pageCount === 1 ? "onePage" : "otherPages"}`, { rules: space.lines.length, pages: pageCount })}</span>
              <div className="rules-store-body">
                {space.lines.map((line) => <div key={line.id}>
                  <ReactMarkdown remarkPlugins={[remarkGfm]} components={{ a: ({ children, href }) => <span className="rules-store-link" title={href}>{children}</span> }}>{plainWikiLinks(line.text)}</ReactMarkdown>
                  {line.general && <span className="skills-tile-tag">{t("rulesSetup.need.everySpace")}</span>}
                </div>)}
              </div>
              <div className="rules-need-actions">
                <Button type="button" size="sm" variant="primary" disabled={busy} aria-label={t("rulesSetup.need.acceptSpace", { space: space.space_name })}
                  onClick={() => void answer(space, true)}>{t("rulesSetup.need.accept")}</Button>
                <Button type="button" size="sm" disabled={busy} aria-label={t("rulesSetup.need.declineSpace", { space: space.space_name })}
                  onClick={() => void answer(space, false)}>{t("rulesSetup.need.skipSpaceRules")}</Button>
              </div>
            </div>
          </li>;
        })}
      </ul>
      {failed && <p className="rules-setup-note" role="alert">{failed}</p>}
    </Row>
  );
}
