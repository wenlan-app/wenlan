// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import {
  acceptSpaceRules, declineSpaceRules, listSpaceRulesSuggestions, skillsFromLibraryEnabled,
  type PersonalRulePlan, type RulesReviewItem, type RulesReviewList, type SpaceRulesSuggestion,
} from "../../../lib/tauri";
import { Button } from "../settings/primitives";
import { HowIWorkLines } from "./HowIWorkLines";
import { HOW_I_WORK_QUERY_KEYS } from "./howIWorkModel";
import {
  AlsoDoesLines, PersonalRuleDetails, RulesSetupReviews, planAlsoTools, planAnswers, planParts, reviewItemTitle, reviewItemTools, reviewItemWhy,
  usePlanAnswer, type ReviewNote,
} from "./RulesSetupReviews";
import { useRulesOverview } from "./RulesStoreList";
import { BUSY_RETRY, isRulesBusy, waitsOnBusy } from "./useRulesSetup";
import { targetAgentId, targetDisplayName } from "./RulesToolsHeader";
import { toolList } from "./rulesSetupText";
import "./rulesSetup.css";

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

/** One thing the person must answer, as one row of the Rules page's list. */
export type NeedRow =
  | { readonly key: string; readonly kind: "plan"; readonly plan: PersonalRulePlan; readonly tools: string[] }
  | { readonly key: string; readonly kind: "move"; readonly item: RulesReviewItem & { kind: "personal_plan" } }
  | { readonly key: string; readonly kind: "item"; readonly item: RulesReviewItem; readonly tools: string[] }
  | { readonly key: string; readonly kind: "spaces"; readonly spaces: readonly SpaceRulesSuggestion[] }
  | { readonly key: string; readonly kind: "tool"; readonly tool: NeedToolRow };

const NO_SPACES: SpaceRulesSuggestion[] = [];

/** The Spaces whose rules the AI drew from pages and nobody answered yet;
 *  they count only after Accept (UX-SKILL-1). */
function useSpaceRulesQuery(enabled: boolean) {
  const example = useExampleWikiActive();
  const on = useQuery({ queryKey: HOW_I_WORK_QUERY_KEYS.enabled, queryFn: skillsFromLibraryEnabled, enabled: enabled && !example, staleTime: 30_000, retry: false });
  const live = enabled && !example && on.data === true;
  const waiting = useQuery({ queryKey: HOW_I_WORK_QUERY_KEYS.spaceSuggestions, queryFn: listSpaceRulesSuggestions, enabled: live, ...BUSY_RETRY });
  return { live, waiting };
}

export function useSpaceRulesWaiting(enabled: boolean): readonly SpaceRulesSuggestion[] {
  const { live, waiting } = useSpaceRulesQuery(enabled);
  return live ? waiting.data ?? NO_SPACES : NO_SPACES;
}

/** The Spaces waiting have no answer yet because Wenlan is busy. */
export function useSpaceRulesBusy(enabled: boolean): boolean {
  const { live, waiting } = useSpaceRulesQuery(enabled);
  return live && waitsOnBusy(waiting);
}

/** The Rules page without a rules setup still lists the Spaces waiting for an answer. */
export function SpaceRulesWaiting({ onOpenPage }: { readonly onOpenPage: (pageId: string) => void }) {
  const spaces = useSpaceRulesWaiting(true);
  return <RulesNeedYou rows={needRows(undefined, spaces, [])} review={undefined} focusTool={null}
    onFocused={() => undefined} onOpenPage={onOpenPage} />;
}

/** A move of page rules into the shared rules can work unless a tool blocks
 *  it outright. A tool that needs review first is skipped and the others still
 *  get the rules, so the row stays and names who won't. */
export function moveCanWork(plan: PersonalRulePlan): boolean {
  return !plan.blocked_tools.length;
}

/** Why a move skips a tool, as one line: a held file says how it is held;
 *  "something to review first" only for a tool with a card waiting or a
 *  removed file; anything else is left as it is for now. */
type SkipLine = "moveSkipsLinked" | "moveSkipsKey" | "moveSkipsUnreadable" | "moveSkips" | "moveSkipsHeld";
const UNREADABLE_CODES = new Set(["rule_file_unreadable", "read_failed", "rule_encoding", "rule_unavailable", "rule_compare_failed"]);
function skipLine(code: string | undefined | null, waiting: boolean): SkipLine {
  if (code === "rule_file_linked") return "moveSkipsLinked";
  if (code === "rule_file_credential") return "moveSkipsKey";
  if (code && UNREADABLE_CODES.has(code)) return "moveSkipsUnreadable";
  return waiting || !code || code === "rule_file_removed" ? "moveSkips" : "moveSkipsHeld";
}

/** One path spelling on every system: Windows writes `\`, the others `/`. */
const slashed = (path: string) => path.replace(/\\/g, "/");

/** Whether a plan's "Also does" puts back this card's removed file: the same
 *  tool, and its line names the same file as a whole word. The step carries
 *  no path of its own, so the line is read with either slash. Another removed
 *  file of that tool keeps its own row. */
function putsBackFile(plan: PersonalRulePlan, file: string, toolId: string | undefined): boolean {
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

/** The rows of the one list, in order: plans an AI tool proposed (each with
 *  the tool cards its "Also does" steps answer folded in), every other waiting
 *  item, the Spaces with rules from pages as one row, the move of page rules
 *  when it can work, then tools with nothing to answer but a step to take. */
export function needRows(
  review: RulesReviewList | undefined,
  spaces: readonly SpaceRulesSuggestion[],
  tools: readonly NeedToolRow[],
): NeedRow[] {
  const items = review?.items ?? [];
  const plans = items.filter((item): item is RulesReviewItem & { kind: "personal_plan" } => item.kind === "personal_plan" && !item.plan.page_merge);
  const folded = new Map<string, string>();
  for (const { plan } of plans) {
    if (!plan.also_does?.length) continue;
    for (const item of items) {
      if (item.kind !== "tool_edit" || item.card.reason_code !== "rule_file_removed" || folded.has(item.id) || !review) continue;
      const files = item.card.files;
      if (files.length && files.every((file) => putsBackFile(plan, file, review.review_tools[file]?.id))) folded.set(item.id, plan.id);
    }
  }
  const rows: NeedRow[] = plans.map(({ id, plan }) => ({
    key: `plan:${id}`, kind: "plan", plan,
    tools: [...planAlsoTools(plan), ...items.filter((item) => folded.get(item.id) === plan.id).flatMap((item) => review ? reviewItemTools(item, review) : [])],
  }));
  for (const item of items) {
    if (item.kind === "personal_plan" || folded.has(item.id) || !review) continue;
    rows.push({ key: `item:${item.id}`, kind: "item", item, tools: reviewItemTools(item, review) });
  }
  if (spaces.length) rows.push({ key: "spaces", kind: "spaces", spaces });
  for (const item of items) {
    if (item.kind === "personal_plan" && item.plan.page_merge && moveCanWork(item.plan)) rows.push({ key: `move:${item.id}`, kind: "move", item });
  }
  // A held file is its own step even while another file of that tool has a card.
  for (const tool of tools) rows.push({ key: `tool:${tool.id}`, kind: "tool", tool });
  return rows;
}

/** The one list of what waits for the person on the Rules page (UX-SKILL-19,
 *  UX-SKILL-25). One row per thing to answer; one row opens at a time, in place. */
export function RulesNeedYou({ rows, review, focusTool, onFocused, onOpenPage }: {
  readonly rows: readonly NeedRow[];
  readonly review: RulesReviewList | undefined;
  /** A tool chip's Review: open the row that answers that tool. */
  readonly focusTool: string | null;
  readonly onFocused: () => void;
  readonly onOpenPage: (pageId: string) => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState<string | null>(null);
  const [note, setNote] = useState<ReviewNote | null>(null);
  const listRef = useRef<HTMLUListElement>(null);
  useEffect(() => {
    if (!focusTool) return;
    const row = rows.find((candidate) => (candidate.kind === "tool" ? [candidate.tool.id] : "tools" in candidate ? candidate.tools : []).includes(focusTool));
    // No row answers that tool: forget the ask, so a row that comes later never opens by itself.
    if (!row) { onFocused(); return; }
    if (row.kind !== "plan") setOpen(row.key);
    const element = listRef.current?.querySelector<HTMLElement>(`[data-row="${CSS.escape(row.key)}"]`);
    element?.scrollIntoView?.({ block: "nearest" });
    element?.focus({ preventScroll: true });
    onFocused();
  }, [focusTool, onFocused, rows]);
  const toggle = (key: string) => { setNote(null); setOpen((current) => current === key ? null : key); };
  const onNote = (next: ReviewNote) => setNote(next);
  if (!rows.length) return note ? <p className="rules-setup-note" role={note.failed ? "alert" : "status"}>{note.message}</p> : null;
  return (
    <section className="rules-need" aria-label={t("rulesSetup.reviewAction")}>
      <ul className="rules-need-list" ref={listRef}>
        {rows.map((row) => {
          const isOpen = open === row.key;
          const onToggle = () => toggle(row.key);
          if (row.kind === "plan") return <PlanRow key={row.key} rowKey={row.key} plan={row.plan} open={isOpen} onToggle={onToggle} />;
          if (row.kind === "spaces") return <SpacesRow key={row.key} rowKey={row.key} spaces={row.spaces} open={isOpen} onToggle={onToggle} onOpenPage={onOpenPage} onNote={onNote} />;
          if (row.kind === "tool") return <ToolRow key={row.key} rowKey={row.key} tool={row.tool} />;
          return <ItemRow key={row.key} rowKey={row.key} item={row.item} review={review} open={isOpen} onToggle={onToggle} onNote={onNote} />;
        })}
      </ul>
      {note && <p className="rules-setup-note" role={note.failed ? "alert" : "status"}>{note.message}</p>}
    </section>
  );
}

function Row({ rowKey, titleId, title, actions, open, children, extra }: {
  readonly rowKey: string;
  readonly titleId: string;
  readonly title: string;
  readonly actions?: ReactNode;
  readonly open: boolean;
  /** Shown when the row is open, right under it. */
  readonly children?: ReactNode;
  /** Always shown under the title. */
  readonly extra?: ReactNode;
}) {
  return (
    <li className="rules-need-row" data-row={rowKey} data-open={open || undefined} tabIndex={-1}>
      <div className="rules-need-head">
        <span className="rules-need-title" id={titleId} title={title}>{title}</span>
        <span className="rules-need-actions">{actions}</span>
      </div>
      {extra}
      {open && <div className="rules-need-body">{children}</div>}
    </li>
  );
}

function ReviewToggle({ open, onToggle, label }: { readonly open: boolean; readonly onToggle: () => void; readonly label?: string }) {
  const { t } = useTranslation();
  return <Button type="button" size="sm" variant={open ? "secondary" : "primary"} aria-expanded={open} aria-label={label}
    onClick={onToggle}>{t(open ? "rulesSetup.banner.hide" : "rulesSetup.banner.review")}</Button>;
}

/** A plan an AI tool proposed: its parts and "Also does" steps under it, See
 *  changes for the exact text, and Apply, which takes the steps too. */
function PlanRow({ rowKey, plan, open, onToggle }: { readonly rowKey: string; readonly plan: PersonalRulePlan; readonly open: boolean; readonly onToggle: () => void }) {
  const { t, i18n } = useTranslation();
  const titleId = useId();
  const { busy, failed, answer } = usePlanAnswer(plan);
  const labels = planAnswers(t, plan, true);
  const parts = planParts(t, i18n.resolvedLanguage, plan);
  const title = reviewItemTitle(t, { id: plan.id, kind: "personal_plan", plan, answers: [] }, { items: [], review_tools: {} });
  return (
    <Row rowKey={rowKey} titleId={titleId} title={title} open={open}
      actions={<>
        <Button type="button" size="sm" aria-expanded={open} onClick={onToggle}>{t(open ? "rulesSetup.need.hideChanges" : "rulesSetup.need.seeChanges")}</Button>
        <Button type="button" size="sm" variant="primary" disabled={busy || !!plan.blocked_tools.length} onClick={() => void answer(true)}>{labels.apply}</Button>
        <Button type="button" size="sm" disabled={busy} onClick={() => void answer(false)}>{labels.no}</Button>
      </>}
      extra={<>
        {parts.length > 0 && <ul className="rules-need-parts">
          {parts.map((part) => <li key={part}>{part}</li>)}
        </ul>}
        <AlsoDoesLines plan={plan} className="rules-need-parts rules-need-also" />
        {!!plan.blocked_tools.length && <p className="rules-need-sub">{t("rulesSetup.reviewRemaining")}</p>}
        {failed && <p className="rules-setup-note" role="alert">{t(failed)}</p>}
      </>}>
      <article className="rules-setup-review is-embedded" aria-labelledby={titleId}>
        <PersonalRuleDetails plan={plan} inRow />
      </article>
    </Row>
  );
}

/** Any other waiting item: its card opens in place under the row. */
function ItemRow({ rowKey, item, review, open, onToggle, onNote }: {
  readonly rowKey: string; readonly item: RulesReviewItem; readonly review: RulesReviewList | undefined;
  readonly open: boolean; readonly onToggle: () => void; readonly onNote: (note: ReviewNote) => void;
}) {
  const { t, i18n } = useTranslation();
  const titleId = useId();
  const edited = item.kind === "tool_edit" && item.card.reason_code === "read_when_needed_edit";
  const overview = useRulesOverview(edited);
  if (!review) return null;
  const title = reviewItemTitle(t, item, review, overview.data);
  // A move that works for the other tools names the ones that won't get it,
  // one line per reason.
  const waiting = new Set(review.items.filter((other) => other.id !== item.id).flatMap((other) => reviewItemTools(other, review)));
  const byLine = new Map<SkipLine, string[]>();
  for (const { tool, reason_code } of item.kind === "personal_plan" ? item.plan.skipped_tools ?? [] : []) {
    const line = skipLine(reason_code, waiting.has(targetAgentId(tool)));
    byLine.set(line, [...byLine.get(line) ?? [], targetDisplayName(tool)]);
  }
  // One line says why it waits or where it came from; a move adds who won't get it.
  const why = reviewItemWhy(t, item, review);
  const extra = <>
    {why && <p className="rules-need-sub rules-need-why">{why}</p>}
    {[...byLine].map(([line, names]) => (
      <p key={line} className="rules-need-sub">{t(`rulesSetup.need.${line}`, { count: names.length, tools: toolList(i18n.resolvedLanguage, names) })}</p>
    ))}
  </>;
  return (
    <Row rowKey={rowKey} titleId={titleId} title={title} open={open} extra={extra} actions={<ReviewToggle open={open} onToggle={onToggle} />}>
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

/** Every Space with rules the AI drew from its pages, as one row. Opened, each
 *  Space shows all its rules with Accept and No beside its name, and Accept all
 *  sits after them. An answer only ever follows rules the person was shown, and
 *  each is for that Space only (UX-SKILL-1). */
function SpacesRow({ rowKey, spaces, open, onToggle, onOpenPage, onNote }: {
  readonly rowKey: string; readonly spaces: readonly SpaceRulesSuggestion[]; readonly open: boolean;
  readonly onToggle: () => void; readonly onOpenPage: (pageId: string) => void; readonly onNote: (note: ReviewNote) => void;
}) {
  const { t } = useTranslation();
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
  // Accept all is the same per-Space Accept, once for each Space listed, in order.
  // Each Space can take a while, so Accept all says which one it is on.
  async function run(list: readonly SpaceRulesSuggestion[], accept: boolean) {
    setBusy(true);
    setFailed(null);
    const done: string[] = [];
    try {
      for (const [index, space] of list.entries()) {
        if (accept && list.length > 1) setProgress({ at: index + 1, count: list.length });
        await (accept ? acceptSpaceRules(space.space_id, true) : declineSpaceRules(space.space_id, true));
        answered(space.space_id);
        done.push(space.space_name);
      }
      if (accept && list.length > 1) onNote({ failed: false, message: t("rulesSetup.need.spacesAccepted", { count: list.length }) });
    } catch (error) {
      setFailed(accept && list.length > 1 && done.length
        ? t("rulesSetup.need.spacesPartly", { done: done.length, count: list.length })
        : isRulesBusy(error) ? t("rulesSetup.busyNothingChanged") : t("howIWork.ask.failed"));
    } finally {
      if (accept && done.length) changedPages(done);
      setProgress(null);
      setBusy(false);
    }
  }
  return (
    <Row rowKey={rowKey} titleId={titleId} title={t("rulesSetup.need.spaces", { count: spaces.length })} open={open}
      extra={<>
        <p className="rules-need-sub rules-need-why">{t("rulesSetup.need.whySpaces")}</p>
        {progress && <p className="rules-need-sub" role="status">{t("rulesSetup.need.accepting", progress)}</p>}
      </>}
      actions={<ReviewToggle open={open} onToggle={onToggle} />}>
      <ul className="rules-need-spaces" aria-labelledby={titleId}>
        {spaces.map((space) => {
          const label = `${space.space_name} · ${t("rulesSetup.ruleCount", { count: space.lines.length })}`;
          return <li key={space.space_id} aria-label={label}>
            <div className="rules-need-space-head">
              <span className="rules-need-space" title={space.space_name}>
                <span className="rules-need-space-name">{space.space_name}</span>
                <span className="rules-need-space-count">{t("rulesSetup.ruleCount", { count: space.lines.length })}</span>
              </span>
              <span className="rules-need-actions">
                <Button type="button" size="sm" disabled={busy} aria-label={t("rulesSetup.need.acceptSpace", { space: space.space_name })}
                  onClick={() => void run([space], true)}>{t("rulesSetup.need.accept")}</Button>
                <Button type="button" size="sm" variant="ghost" disabled={busy} aria-label={t("rulesSetup.need.declineSpace", { space: space.space_name })}
                  onClick={() => void run([space], false)}>{t("rulesSetup.no")}</Button>
              </span>
            </div>
            <div className="rules-need-space-lines"><HowIWorkLines lines={space.lines} onOpenPage={onOpenPage} showEdited={false} /></div>
          </li>;
        })}
      </ul>
      {/* After every Space's rules were shown; one Space has its own Accept. */}
      {spaces.length > 1 && <div className="rules-setup-actions">
        <Button type="button" size="sm" variant="primary" disabled={busy} onClick={() => void run(spaces, true)}>{t("rulesSetup.need.acceptAll")}</Button>
      </div>}
      {failed && <p className="rules-setup-note" role="alert">{failed}</p>}
    </Row>
  );
}
