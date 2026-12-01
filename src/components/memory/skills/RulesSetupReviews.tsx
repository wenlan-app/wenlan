// SPDX-License-Identifier: AGPL-3.0-only
import { Fragment, useId, useState } from "react";
import { createPortal } from "react-dom";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  applyPersonalRulePlan, applyRulesReview, applyRulesSettings, declinePageRuleMerge, dismissRulesSkillUpdate, previewRulesReview, reviewRulesSkill,
  type PullbackAction, type PullbackCard, type PullbackDecision, type PullbackPreview, type RulesSettingsPlan,
  type PersonalRulePlan, type RulesReviewItem, type RulesReviewList, type RulesSetupStatus, type RulesSkillReviewRequest,
} from "../../../lib/tauri";
import { ConfirmDialog } from "../../ConfirmDialog";
import { Button } from "../settings/primitives";
import { refreshRulesSetup } from "./useRulesSetup";
import { RulesSetupDiff } from "./RulesSetupDiff";
import { SkippedToolReasons } from "./SkippedToolReasons";
import { targetDisplayName, toolDisplayName } from "./RulesToolsHeader";
import { rulesSetupFileLabel, rulesSetupMessage, rulesSetupName, rulesSetupNotice, toolList } from "./rulesSetupText";
import { useRulesOverview } from "./RulesStoreList";
import "./rulesSetup.css";

/** The daemon's refusal when the skipped tools changed after the preview; it is shown in the person's language. */
const SKIPPED_CHANGED_AFTER_PREVIEW = "A tool was reviewed after this preview";

type OtherReviewItem = Exclude<RulesReviewItem, { kind: "tool_edit" | "personal_plan" }>;

export function RulesSetupReviews({ review }: { readonly review: RulesReviewList }) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState<string | null>(null);
  const [preview, setPreview] = useState<{ decision: PullbackDecision; result: PullbackPreview; label: string; done?: string } | null>(null);
  const [feedback, setFeedback] = useState<{ failed: boolean; message: string } | null>(null);
  // What an answer did, shown where its card was, since the card itself goes away.
  const [answered, setAnswered] = useState<{ index: number; message: string } | null>(null);

  const [otherPreview, setOtherPreview] = useState<{
    id: string; label: string; details?: React.ReactNode; apply: () => Promise<unknown>;
  } | null>(null);

  async function prepareOther(item: OtherReviewItem, action: PullbackAction, label: string) {
    setBusy(item.id);
    setFeedback(null);
    setAnswered(null);
    try {
      if (item.kind === "settings") {
        setOtherPreview({ id: item.id, label, details: <SettingsChanges plan={item.plan} />,
          apply: () => applyRulesSettings(item.plan.token) });
      } else if (item.kind === "skill_update") {
        setOtherPreview({ id: item.id, label, apply: () => dismissRulesSkillUpdate(item.id) });
      } else {
        const proposal = item.proposal;
        const scope = action === "all_tools" ? { kind: "shared" as const }
          : proposal.origin.kind !== "agent" ? { kind: "tool" as const, tool: proposal.origin.tool }
          : proposal.scope;
        const request: RulesSkillReviewRequest = { id: proposal.id, action: "dismiss" };
        let details: React.ReactNode;
        if (action !== "dismiss") {
          const result = await reviewRulesSkill({ id: proposal.id, action: "preview", scope });
          if (result.status !== "review_preview" || result.delivery.blocked.length) throw new Error("Skill review is blocked");
          // One entry per destination folder: the same line for each tool reads as a repeat.
          const lines = [...new Set(result.delivery.files.map(({ before, after }) => {
            const message = rulesSetupMessage(t, !before ? "create_copy" : !after ? "remove_copy" : "replace_copy");
            return before?.permissions !== after?.permissions
              ? `${message} · ${[before?.permissions, after?.permissions].filter(Boolean).join(" → ")}` : message;
          }))];
          details = <ul className="rules-setup-files">
            {lines.map((line) => <li key={line}>{line}</li>)}
            {result.delivery.cleared_overrides?.map((tool) => <li key={tool}>{rulesSetupName(tool)}</li>)}
          </ul>;
          Object.assign(request, { action: "accept", scope, token: result.delivery.token });
        }
        setOtherPreview({ id: item.id, label, details, apply: () => reviewRulesSkill(request) });
      }
    } catch {
      setFeedback({ failed: true, message: t("rulesSetup.previewFailed") });
      await refreshRulesSetup(client, true);
    } finally {
      setBusy(null);
    }
  }

  async function confirmOther() {
    if (!otherPreview) return;
    setBusy(otherPreview.id);
    setOtherPreview(null);
    try {
      const result = await otherPreview.apply();
      if (result && typeof result === "object") {
        const report = "delivery" in result ? result.delivery : result;
        if (report && typeof report === "object" && "blocked" in report &&
            Array.isArray(report.blocked) && report.blocked.length) {
          setFeedback({ failed: false, message: t("rulesSetup.reviewRemaining") });
        }
      }
    } catch {
      setFeedback({ failed: true, message: t("rulesSetup.changeFailed") });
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
    } catch {
      setFeedback({ failed: true, message: t("rulesSetup.previewFailed") });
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
      if (result.blocked.length) setFeedback({ failed: false, message: t("rulesSetup.reviewRemaining") });
      else confirmation = done;
    } catch {
      setFeedback({ failed: true, message: t("rulesSetup.changeFailed") });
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
          <PersonalRuleReview plan={item.plan} />
        ) : item.kind === "tool_edit" ? (
          <ReviewCard card={item.card} answers={item.answers} tools={review.review_tools} toolIds={reviewItemTools(item, review)}
            busy={busy !== null || !!currentReview || !!currentOther} onChoice={(decision, label, done) => void prepare(decision, label, done)} />
        ) : (
          <OtherReviewCard item={item} toolName={review.review_tools[item.id]?.name} toolIds={reviewItemTools(item, review)} busy={busy !== null || !!currentReview || !!currentOther}
            onChoice={(action, label) => void prepareOther(item, action, label)} />
        )}
      </Fragment>)}
      {answered && answered.index >= review.items.length && confirmation}
      {currentOther && otherPreview && createPortal(
        <ConfirmDialog tone="neutral" message={t("rulesSetup.reviewTitle")} details={otherPreview.details}
          confirmLabel={otherPreview.label} cancelLabel={t("rulesSetup.cancel")}
          onAnswer={(yes) => { if (yes) void confirmOther(); else setOtherPreview(null); }} />, document.body,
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

export function PersonalRuleReview({ plan }: { readonly plan: PersonalRulePlan }) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const heading = useId();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<"rulesSetup.skippedChangedAfterPreview" | "rulesSetup.changeFailed" | false>(false);
  const move = plan.page_merge;
  const onlyReadWhenNeeded = plan.changes.length > 0 && plan.changes.every(({ layer }) => layer?.kind === "read_when_needed");
  const single = onlyReadWhenNeeded && plan.changes.length === 1 ? readWhenNeededKind(plan.changes[0]) : undefined;
  const singleWhen = single ? readWhenNeededWhen(single === "remove" ? plan.changes[0].before : plan.changes[0].after) : "";
  // How many AI tools the change reaches: the union of what each change says it affects.
  const reach = new Set(plan.changes.flatMap((change) => change.affected_tools ?? [])).size;
  // Tools that keep their own version get no shared change; the card names them
  // and never claims every tool (UX-SKILL-37).
  const kept = plan.kept_tools ?? [];
  const skipped = (plan.skipped_tools ?? []).map(({ tool }) => tool);
  // A skipped tool is left as it is, so the card never says every tool either.
  const effect = onlyReadWhenNeeded ? "rulesSetup.readWhenNeededEffect"
    : !kept.length && !skipped.length ? "rulesSetup.personalRuleEffect"
    : reach > 0 ? "rulesSetup.personalRuleEffectOthers" : "rulesSetup.personalRuleEffectNone";

  async function answer(apply: boolean) {
    setBusy(true);
    setFailed(false);
    try {
      if (apply) await applyPersonalRulePlan(plan);
      else await declinePageRuleMerge(plan.id);
    } catch (error) {
      // A tool reviewed after the preview changes who gets the change, so the
      // card says that instead of the generic failure (UX-SKILL-39).
      setFailed(String(error).includes(SKIPPED_CHANGED_AFTER_PREVIEW) ? "rulesSetup.skippedChangedAfterPreview" : "rulesSetup.changeFailed");
    } finally {
      await refreshRulesSetup(client);
      setBusy(false);
    }
  }

  return <article className="rules-setup-review" aria-labelledby={heading}>
    <h2 id={heading}>{move ? t("rulesSetup.movePageRules", { count: move.rule_count })
      : plan.removes_heading ? t("rulesSetup.removeHeadingTitle")
      : single && singleWhen ? t(`rulesSetup.readWhenNeededTitle.${single}`, { when: singleWhen }) : t("rulesSetup.reviewPersonalRule")}</h2>
    {plan.proposer && <p>{t("rulesSetup.proposedBy", { agent: toolDisplayName(plan.proposer) })}</p>}
    {plan.base_changed && <p>{t("rulesSetup.baseChanged", { agent: toolDisplayName(plan.proposer ?? "") })}</p>}
    {plan.base_conflict && <p>{t("rulesSetup.baseConflict")}</p>}
    {!move && reach > 0 && <p className="rules-setup-files">{t("rulesSetup.reachesTools", { count: reach })}</p>}
    {move?.excludes_space_only && <p>{t("rulesSetup.keepSpaceRules")}</p>}
    {/* The heading card says first that every rule stays, then shows only the heading going. */}
    {plan.removes_heading && !move && <p>{t("rulesSetup.removeHeadingEffect")}</p>}
    {plan.changes.map((change, index) => <PersonalRuleChange key={index} change={change} titled={!(single && singleWhen)} exact={!!plan.proposer} hideMoved={plan.removes_heading} />)}
    {!!move?.excluded.length && <>
      <p>{t("rulesSetup.credentialSkipped")}</p>
      <ul className="rules-setup-files">{move.excluded.map(({ page_id, line }) => (
        <li key={`${page_id}:${line}`}>{t("rulesSetup.credentialPosition", { source: page_id ?? t("rulesSetup.conversationPreferences"), line })}</li>
      ))}</ul>
    </>}
    {!!skipped.length && <p>{t("rulesSetup.skippedToolsUnchanged", { count: skipped.length, tools: toolList(i18n.resolvedLanguage, skipped.map(targetDisplayName)) })}</p>}
    <SkippedToolReasons skipped={plan.skipped_tools ?? []} />
    {!!kept.length && <p>{t("rulesSetup.keptToolsUnchanged", { count: kept.length, tools: toolList(i18n.resolvedLanguage, kept.map(targetDisplayName)) })}</p>}
    {!move && !plan.removes_heading && <p>{t(effect)}</p>}
    {!!plan.blocked_tools.length && <p>{t("rulesSetup.reviewRemaining")}</p>}
    <div className="rules-setup-actions">
      <Button type="button" variant="primary" disabled={busy || !!plan.blocked_tools.length} onClick={() => void answer(true)}>
        {t(move ? "rulesSetup.moveRules" : plan.removes_heading ? "rulesSetup.removeHeading" : single === "add" ? "rulesSetup.addRule" : single === "remove" ? "rulesSetup.removeRule" : "rulesSetup.applyPersonalRule")}
      </Button>
      <Button type="button" disabled={busy} onClick={() => void answer(false)}>{t(move ? "rulesSetup.keepPageRules" : plan.removes_heading ? "rulesSetup.keepHeading" : "rulesSetup.no")}</Button>
    </div>
    {failed && <p className="rules-setup-note" role="alert">{t(failed)}</p>}
  </article>;
}

/** The `When:` sentence of a read-when-needed rule's canonical document. */
function readWhenNeededWhen(text: string | undefined): string {
  return /^When:[ \t]*(.*)$/mu.exec(text ?? "")?.[1].trim() ?? "";
}

/** The tools named on a read-when-needed rule's `Only:` line; none means every tool. */
function readWhenNeededOnly(text: string | undefined): string[] {
  const line = /^Only:[ \t]*(.*)$/mu.exec(text ?? "")?.[1] ?? "";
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

function PersonalRuleChange({ change, titled, exact, hideMoved = false }: { readonly change: PersonalRulePlan["changes"][number]; readonly titled: boolean; readonly exact: boolean; readonly hideMoved?: boolean }) {
  const { t, i18n } = useTranslation();
  if (change.layer?.kind !== "read_when_needed") return change.diff ? <RulesSetupDiff diff={change.diff} exact={exact} hideMoved={hideMoved} skipBlank={hideMoved} /> : null;
  const kind = readWhenNeededKind(change);
  const text = kind === "remove" ? change.before : change.after;
  const when = readWhenNeededWhen(text);
  // The heading and the scope line already say the When and Only fields, so the diff shows only the rule's text.
  return <section>
    {titled && <h3>{when ? t(`rulesSetup.readWhenNeededTitle.${kind}`, { when }) : t("rulesSetup.store.readWhenNeeded")}</h3>}
    <p className="rules-setup-files">{readWhenNeededScope(t, i18n.resolvedLanguage, readWhenNeededOnly(text))}</p>
    {change.diff && <RulesSetupDiff diff={change.diff} skipBlank hide={/^(When|Only):/u} exact={exact} />}
  </section>;
}

function ReviewCard({ card, answers, tools, toolIds, busy, onChoice }: {
  readonly card: PullbackCard;
  readonly answers: PullbackAction[];
  readonly tools: RulesSetupStatus["review_tools"];
  readonly toolIds: string[];
  readonly busy: boolean;
  readonly onChoice: (decision: PullbackDecision, label: string, done?: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const headingId = useId();
  const [source, setSource] = useState(card.files[0]);
  const tool = rulesSetupName(tools[source]?.name) || t("rulesSetup.thisTool");
  const names = [...new Set(card.files.map((file) => rulesSetupName(tools[file]?.name)).filter(Boolean))];
  const [file] = card.files;
  const fileLabel = card.files.length === 1 ? rulesSetupFileLabel(t, tools[file], file) : undefined;
  const scope = card.kind === "scope";
  const edited = card.reason_code === "read_when_needed_edit";
  // A delivered rules file deleted by hand: put it back, or keep it removed (UX-SKILL-30).
  const removed = card.reason_code === "rule_file_removed";
  // Kept in its tool, this file would no longer hold the shared rules, so Wenlan
  // stops updating it; the card says so and offers the shared rules back (UX-SKILL-37).
  const leaving = !removed && !!card.leaves_shared?.includes(source);
  const overview = useRulesOverview(edited);
  const rule = edited ? overview.data?.read_when_needed?.find(({ name }) => name === /([^\\/]+)\.md$/u.exec(file)?.[1]) : undefined;
  const all = edited ? t("rulesSetup.keepEdit") : t("rulesSetup.allTools");
  const only = removed ? t("rulesSetup.keepRemoved") : leaving ? t("rulesSetup.keepOwnVersion", { tool }) : t("rulesSetup.toolOnly", { tool });
  const no = edited ? t("rulesSetup.useWenlansText") : removed ? t("rulesSetup.putBack") : leaving ? t("rulesSetup.putSharedBack") : t("rulesSetup.no");
  // Keeping a change in one tool leaves the screen looking much the same, so it says what happened.
  const done = (action: PullbackAction) => action !== "tool_only" || removed ? undefined
    : t(leaving ? "rulesSetup.keptOwnVersion" : "rulesSetup.keptInTool", { tool });
  const choice = (action: PullbackAction, label: string) =>
    onChoice({ id: card.id, action, ...((action === "tool_only" || action === "all_tools") && card.files.length > 1 ? { file: source } : {}) }, label, done(action));

  return (
    <article className="rules-setup-review" aria-labelledby={headingId} data-review-tools={toolIds.join(" ") || undefined} tabIndex={-1}>
      <h2 id={headingId}>{removed ? t("rulesSetup.fileRemovedTitle", { file: fileLabel || tool }) : edited ? (rule ? t("rulesSetup.readWhenNeededEditedNamed", { when: rule.when }) : t("rulesSetup.readWhenNeededEdited")) : names.length === 1
        ? t(scope ? "rulesSetup.ruleChanged" : "rulesSetup.toolChanged", { tool: names[0] })
        : t("rulesSetup.reviewTitle")}</h2>
      {rule && <p className="rules-setup-files">{readWhenNeededScope(t, i18n.resolvedLanguage, rule.only)}</p>}
      {scope && <p>{t("rulesSetup.alreadyApplies", { tool })}</p>}
      {leaving && <p>{t("rulesSetup.leavesShared")}</p>}
      {(!scope || card.reason_code !== "scope_edit") &&
        <p className="rules-setup-reason">{rulesSetupMessage(t, card.reason_code)}</p>}
      {edited ? null : card.files.length > 1 ? (
        <label className="rules-setup-source">
          {t("rulesSetup.chooseSource")}
          <select value={source} disabled={busy} onChange={(event) => setSource(event.target.value)}>
            {card.files.map((file) => <option key={file} value={file}>{rulesSetupFileLabel(t, tools[file], file)}</option>)}
          </select>
        </label>
      ) : !removed && fileLabel && fileLabel !== names[0] && <p className="rules-setup-files">{fileLabel}</p>}
      {removed && <p className="rules-setup-files">{t("rulesSetup.fileRemovedLines")}</p>}
      <RulesSetupDiff diff={card.diff} codes={card.diff_codes} />
      <div className="rules-setup-actions">
        {answers.includes("all_tools") && <Button type="button" variant="primary" disabled={busy} onClick={() => choice("all_tools", all)}>{all}</Button>}
        {removed && answers.includes("revert") && <Button type="button" variant="primary" disabled={busy} onClick={() => choice("revert", no)}>{no}</Button>}
        {answers.includes("tool_only") && <Button type="button" disabled={busy} onClick={() => choice("tool_only", only)}>{only}</Button>}
        {!removed && (!scope || leaving) && answers.includes("revert") && <Button type="button" variant="ghost" disabled={busy} onClick={() => choice("revert", no)}>{no}</Button>}
      </div>
      {!edited && !removed && !scope && !leaving && <p className="rules-setup-note">{names.length > 1
        ? t("rulesSetup.noEffectMany", { tools: toolList(i18n.resolvedLanguage, names) })
        : t("rulesSetup.noEffect", { tool })}</p>}
    </article>
  );
}


export function SettingsChanges({ plan }: { readonly plan: RulesSettingsPlan }) {
  const { t } = useTranslation();
  return <>
    {plan.notice && <p>{rulesSetupMessage(t, "recovery_needed")}</p>}
    {plan.files.map((file) => (
      <section key={file.path}>
        <h3>{rulesSetupName(file.tool?.name) || t("rulesSetup.thisTool")}</h3>
        <RulesSetupDiff diff={addedTextDiff(file.diff.split("\n").slice(1).filter((line) => line.startsWith("+")).map((line) => line.slice(1)))} />
      </section>
    ))}
  </>;
}

function OtherReviewCard({ item, toolName, toolIds, busy, onChoice }: {
  readonly item: OtherReviewItem;
  readonly toolName?: string;
  readonly toolIds: string[];
  readonly busy: boolean;
  readonly onChoice: (action: PullbackAction, label: string) => void;
}) {
  const { t } = useTranslation();
  const heading = useId();
  const proposal = item.kind === "skill_proposal" ? item.proposal : null;
  const tool = rulesSetupName(toolName) || t("rulesSetup.thisTool");
  const label = (action: PullbackAction) => {
    if (action === "tool_only") return t("rulesSetup.toolOnly", { tool });
    if (action === "all_tools") return t("rulesSetup.allTools");
    return t("rulesSetup.dismiss");
  };
  return (
    <article className="rules-setup-review" aria-labelledby={heading} data-review-tools={toolIds.join(" ") || undefined} tabIndex={-1}>
      <h2 id={heading}>{item.kind === "settings" ? t("rulesSetup.settingsChanges")
        : item.kind === "skill_update" ? t("rulesSetup.updateFor", { name: item.update.name })
        : t("rulesSetup.proposalFor", { name: item.proposal.name })}</h2>
      {item.kind === "settings" && (item.answers.length ? <SettingsChanges plan={item.plan} />
        : <p>{t("rulesSetup.previewFailed")}</p>)}
      {item.kind === "skill_update" && item.update.status.state === "available" && <><p>{item.update.status.revision}</p><p>{t("rulesSetup.dismissUpdateExplanation")}</p></>}
      {proposal?.origin.kind === "agent" && <p>{t("rulesSetup.proposedBy", { agent: toolDisplayName(proposal.origin.agent) })}</p>}
      {proposal?.base_changed && <p>{t("rulesSetup.baseChanged", { agent: proposal.origin.kind === "agent" ? toolDisplayName(proposal.origin.agent) : "" })}</p>}
      {proposal?.base_conflict && <p>{t("rulesSetup.baseConflict")}</p>}
      {!!proposal?.reaches_tools?.length && <p className="rules-setup-files">{t("rulesSetup.reachesTools", { count: proposal.reaches_tools.length })}</p>}
      {proposal?.files.map((file) => file.diff ? <RulesSetupDiff key={file.path} diff={file.diff} exact={proposal.origin.kind === "agent"} />
        : file.text !== null && <RulesSetupDiff key={file.path} diff={addedTextDiff(file.text.trimEnd().split("\n"))} exact={proposal.origin.kind === "agent"} />)}
      {proposal?.changes?.removed.map((path) => <p key={path}>{rulesSetupMessage(t, "remove_copy")}</p>)}
      {!!proposal?.changes?.oversized?.length && <p>{rulesSetupMessage(t)}</p>}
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
