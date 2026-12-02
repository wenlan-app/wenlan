// SPDX-License-Identifier: AGPL-3.0-only
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import {
  adoptRulesSetup, daemonErrorMessage, previewRulesAdoption, previewUseSharedAgain, restoreRulesSetup, applySharedRulesAgain, syncRulesSetup, getRulesDelivery,
  type RulesAdoptionPlan, type RulesReviewItem, type RulesSetupNotice, type RulesSetupStatus, type RulesSyncReport,
} from "../../../lib/tauri";
import { RulesNeedYou, answerableRows, needRows, useSpaceRulesWaiting, type NeedToolRow } from "./RulesNeedYou";
import { RulesReadState } from "./RulesReadState";
import { ConfirmDialog } from "../../ConfirmDialog";
import { Button } from "../settings/primitives";
import { PersonalRuleReview, RulesSetupReviews, SettingsChanges, reviewItemTools } from "./RulesSetupReviews";
import { RulesToolsHeader, ToolMark } from "./RulesToolsHeader";
import { OverflowMenu } from "../page/OverflowMenu";
import { RulesSetupDiff, RulesSetupPathText } from "./RulesSetupDiff";
import { rulesSetupFileLabel, rulesSetupMessage, rulesSetupName, rulesSetupNotice, rulesSetupPointedFile, rulesSetupSkillSource, isPointedFileCode } from "./rulesSetupText";
import { RULES_DELIVERY_QUERY_KEY, readHealth, refreshRulesSetup, useRulesSetup, useRulesSetupRead, useRulesSetupReview } from "./useRulesSetup";
import "./rulesSetup.css";

interface RulesSetupSettingsProps {
  readonly skillUpdates?: number;
  readonly onSkills?: boolean;
  /** Rules page: where the "⋯" menu goes, beside New in the page header. */
  readonly menuSlot?: HTMLElement | null;
  /** Rules page: opens a page a Space's suggested rule came from. */
  readonly onOpenPageId?: (pageId: string) => void;
}

export function RulesSetupSettings({ skillUpdates, onSkills = false, menuSlot, onOpenPageId }: RulesSetupSettingsProps = {}) {
  const status = useRulesSetup();
  return status ? <EnabledRulesSetupSettings status={status} skillUpdates={skillUpdates} onSkills={onSkills} menuSlot={menuSlot} onOpenPageId={onOpenPageId} /> : null;
}

function EnabledRulesSetupSettings({ status, skillUpdates, onSkills, menuSlot, onOpenPageId }: RulesSetupSettingsProps & { readonly status: RulesSetupStatus; readonly onSkills: boolean }) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  // The Rules page holds the one list of what waits for the person; Skills keeps its banner.
  const rulesPage = !onSkills;
  const { spaces, read: spacesRead } = useSpaceRulesWaiting(rulesPage);
  // A status refresh that failed (not busy) leaves an answer that may be out
  // of date: the page says so, and the pill and Sync now don't act on it.
  const statusStale = useRulesSetupRead().health === "failed";
  const [showReview, setShowReview] = useState(false);
  // The tool whose first waiting card the list should bring into view once it shows.
  const [focusTool, setFocusTool] = useState<string | null>(null);
  const sectionRef = useRef<HTMLElement>(null);
  const [showTools, setShowTools] = useState(false);
  const review = useRulesSetupReview(true);
  // A busy refresh keeps the last list; one that failed otherwise shows its
  // error and none of the old rows.
  const reviewHealth = readHealth(review);
  const reviewData = reviewHealth === "failed" ? undefined : review.data;
  const [dialog, setDialog] = useState<RulesAdoptionPlan | "restore" | null>(null);
  // Set while the dialog shows the plan for one tool that keeps its own version.
  const [sharedAgain, setSharedAgain] = useState<{ tool: string; name: string } | null>(null);
  const [busy, setBusy] = useState(false);
  // The tool whose one-tool preview is being prepared; it can take a while.
  const [preparing, setPreparing] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<{ failed: boolean; message: string; notices?: (RulesSetupNotice | undefined)[] } | null>(null);

  async function preview(oneTool?: { tool: string; name: string }) {
    setBusy(true);
    setFeedback(null);
    setPreparing(oneTool?.name ?? null);
    try {
      const plan = oneTool ? await previewUseSharedAgain(oneTool.tool) : await previewRulesAdoption();
      setSharedAgain(oneTool ?? null);
      setDialog(plan);
    } catch (error) {
      // One tool's preview is refused for a reason the person can act on
      // (its file is a link, say), so that reason is shown as it came back.
      // Only the daemon's own sentence, never the request line around it.
      const reason = oneTool ? daemonErrorMessage(error) : null;
      setFeedback({ failed: true, message: reason ? t("rulesSetup.previewRefused", { message: reason }) : t("rulesSetup.previewFailed") });
    } finally {
      setBusy(false);
      setPreparing(null);
    }
  }

  async function run(action: () => Promise<RulesSyncReport>, success: string, refreshSkills = false) {
    setDialog(null);
    setSharedAgain(null);
    setBusy(true);
    setFeedback(null);
    try {
      const result = await action();
      setFeedback({
        failed: false,
        message: result.blocked.length ? t("rulesSetup.setupRemaining") : success,
        notices: [...(result.notice_codes ?? []), ...result.blocked.map((_, index) => result.blocked_codes?.[index])],
      });
    } catch {
      setFeedback({ failed: true, message: t("rulesSetup.changeFailed") });
    } finally {
      await refreshRulesSetup(client, refreshSkills);
      setBusy(false);
    }
  }

  const canConfirmAdoption = dialog !== null && dialog !== "restore" && (
    dialog.files.some((file) => !dialog.skipped_files?.includes(file.path)) ||
    !!dialog.settings?.files.length || !!dialog.settings?.notice
  );
  // A move of page rules always shows above the banner, so the list and its count leave it out.
  const reviewItems = review.data?.items.filter((item) => !isPageMove(item)) ?? [];
  const count = review.data ? reviewItems.length : null;
  const listedTools = new Set(review.data ? reviewItems.flatMap((item) => reviewItemTools(item, review.data)) : []);
  const delivery = useQuery({ queryKey: RULES_DELIVERY_QUERY_KEY, queryFn: getRulesDelivery, staleTime: 30_000, retry: false });
  const connected = new Set((delivery.data ?? []).filter((tool) => tool.connected).map((tool) => tool.id));
  // A tool that keeps its own version of its rule file is left alone on purpose
  // (UX-SKILL-37): its row says so, but it needs no attention and no sync. Wenlan
  // no longer delivers to it, so it stays listed even though delivery leaves it out.
  const ownVersion = new Set((status.tools ?? []).filter((tool) => tool.reason_code === "rule_file_own_version").map((tool) => tool.id));
  const tools = delivery.isSuccess
    ? (status.tools ?? []).filter((tool) => connected.has(tool.id) || ownVersion.has(tool.id))
    : (status.tools ?? []);
  const deliveryProblems = new Set((delivery.isSuccess ? delivery.data : []).filter((tool) => tool.connected && !ownVersion.has(tool.id) && ["out_of_date", "blocked", "over_limit", "folder_missing", "setting_off", "isolated_run", "on_request"].includes(tool.state)).map((tool) => tool.id));
  // A tool with a change waiting counts as needing review, as its chip shows.
  const waiting = new Set(Object.values(status.review_tools ?? {}).map((tool) => tool.id));
  const shownState = (tool: (typeof tools)[number]) => tool.state === "up_to_date" && waiting.has(tool.id) ? "needs_review" as const : tool.state;
  const needsAttention = (tool: (typeof tools)[number]) => shownState(tool) !== "up_to_date" || deliveryProblems.has(tool.id);
  const attention = tools.filter(needsAttention);
  const problems = tools.filter((tool) => needsAttention(tool) || ownVersion.has(tool.id));
  const managed = tools.filter((tool) => tool.state !== "not_managed" && !ownVersion.has(tool.id));
  const lastCheck = status.last_checked_at ? new Date(status.last_checked_at * 1000) : null;
  const list = new Intl.ListFormat(i18n.resolvedLanguage, { type: "unit" });
  const syncNeeded = status.adopted && (!status.in_sync || problems.some((tool) => deliveryProblems.has(tool.id)));
  // A linked, unreadable or key-holding rules file has nothing to review: Wenlan leaves it as it is.
  const held = (tool: (typeof tools)[number]) => tool.reason_code === "rule_file_linked" || tool.reason_code === "rule_file_unreadable"
    || tool.reason_code === "rule_encoding" || tool.reason_code === "rule_file_credential";
  // On the Rules page a tool gets a row of its own only when it has no card to
  // answer but still needs a step: its file is held. Bring in sits in "⋯".
  const toolRows: NeedToolRow[] = !rulesPage || !status.adopted ? [] : problems.flatMap((tool): NeedToolRow[] => {
    if (ownVersion.has(tool.id)) return [];
    const name = rulesSetupName(tool.name) || t("rulesSetup.thisTool");
    if (held(tool)) return [{ id: tool.id, name, label: t(tool.reason_code === "rule_file_linked" ? "rulesSetup.statusLinked" : "rulesSetup.statusNotDelivered"), reason: rulesSetupMessage(t, tool.reason_code) }];
    return [];
  });
  // The list (and its pill) shows only once what waits is known: a busy first
  // load never reads as nothing waiting. A list that failed says so (below),
  // and the Spaces and held tools still show; a busy Spaces read marks only
  // its own row.
  const listKnown = reviewData !== undefined || reviewHealth === "failed";
  const rows = rulesPage && listKnown ? needRows(reviewData, spaces, toolRows, spacesRead) : [];
  const pill = statusStale ? 0 : answerableRows(rows);
  // On the Rules page Sync now follows the daemon's own answer: a sync is
  // needed for a reason other than a held file (shared rules not delivered, a
  // failed write, changes waiting to go out), and some tool can take the
  // write. "Not in sync" alone is also true while any file is held, so it
  // never shows Sync now there: a held file's own row says what to do.
  const canTakeSync = !tools.length || managed.some((tool) => shownState(tool) !== "needs_review" && !held(tool));
  const showSync = status.adopted && !statusStale && (!rulesPage ? syncNeeded : !!status.sync_needed && canTakeSync);
  const toolsLine = tools.length === 0 ? t("rulesSetup.line.noTools")
    : !status.adopted || managed.length === 0 ? t("rulesSetup.line.found", { count: tools.length })
    // The Rules page says only who uses the rules; what waits is the pill and the list under it.
    : rulesPage ? t("rulesSetup.line.usedBy", { count: managed.length })
    : attention.length === 0 && !syncNeeded && problems.length > 0
      // A file left alone on purpose is neither a problem nor "up to date" (UX-SKILL-37).
      ? t("rulesSetup.line.usedBy", { count: managed.length })
    : `${t("rulesSetup.line.usedBy", { count: managed.length })} · ${attention.length > 0
      ? t("rulesSetup.line.attention", { count: attention.length })
      : t(syncNeeded ? "rulesSetup.line.sync" : "rulesSetup.line.upToDate")}`;
  const menu = [
    ...(status.can_adopt && status.adopted && problems.some((tool) => tool.state === "not_managed")
      ? [{ key: "adopt", label: t("rulesSetup.adoptOpen"), hint: t("rulesSetup.adoptMenuHint"), onSelect: () => void preview() }] : []),
    ...(status.can_restore
      ? [{ key: "restore", label: t("rulesSetup.restoreOpen"), hint: t("rulesSetup.restoreMenuHint"), onSelect: () => setDialog("restore") }] : []),
  ];
  const reviewOpen = showReview && !!count;
  const openReview = (toolId?: string) => { setShowReview(true); setFocusTool(toolId ?? null); };
  const focused = useCallback(() => setFocusTool(null), []);
  useEffect(() => {
    if (rulesPage || !reviewOpen || !focusTool) return;
    const card = Array.from(sectionRef.current?.querySelectorAll<HTMLElement>("[data-review-tools]") ?? [])
      .find((element) => element.dataset.reviewTools?.split(" ").includes(focusTool));
    if (!card) return;
    card.scrollIntoView?.({ block: "start", behavior: "smooth" });
    card.focus({ preventScroll: true });
    setFocusTool(null);
  }, [rulesPage, reviewOpen, focusTool, review.data]);
  // Saved rules that can't be read leave nothing to show or do but start over.
  const unreadable = status.notice_codes?.find((notice) => notice.code === "saved_rules_unreadable");
  if (unreadable) {
    return (
      <section className="rules-setup-settings" aria-label={t("rulesSetup.settingsTitle")}>
        <div className="rules-setup-status rules-setup-blocked" role="alert">
          <p>{rulesSetupMessage(t, "saved_rules_unreadable")}</p>
          {unreadable.path && <p><code className="rules-setup-path">{unreadable.path}</code></p>}
        </div>
        {/* What waits that doesn't need the saved rules, such as the Spaces, still shows. */}
        {rulesPage && <RulesNeedYou rows={rows} review={reviewData} focusTool={null} onFocused={focused}
          onOpenPage={onOpenPageId ?? (() => undefined)} />}
      </section>
    );
  }
  return (
    <section ref={sectionRef} className="rules-setup-settings" aria-label={t("rulesSetup.settingsTitle")}>
      {/* Before the first Bring in it is the only way to start, so it is a button. */}
      {!status.adopted && status.can_adopt && <div className="rules-setup-start">
        <p><strong>{t("rulesSetup.adoptTitle")}</strong><span>{t("rulesSetup.adoptHint")}</span></p>
        <Button type="button" variant="primary" disabled={busy} onClick={() => void preview()}>{t("rulesSetup.adoptOpen")}</Button>
      </div>}
      {/* One quiet line: which tools use the rules and whether they are current.
          The tools' names and details open on request. */}
      <div className="rules-setup-line">
        <button type="button" className="rules-setup-line-toggle" aria-expanded={showTools} onClick={() => setShowTools(!showTools)}
          aria-label={pill > 0 ? `${toolsLine} · ${t("rulesSetup.need.pill", { count: pill })}` : undefined}>
          {tools.length > 0 && <span className="rules-setup-line-logos" aria-hidden="true">
            {(status.adopted && managed.length > 0 ? managed : tools).map((tool) => <ToolMark key={tool.id} id={tool.id} badge={(rulesSetupName(tool.name) || "?").slice(0, 1)} />)}
          </span>}
          <span>{toolsLine}</span>
          {/* The pill counts exactly the rows of the list below it. */}
          {pill > 0 && <span className="rules-need-pill">{t("rulesSetup.need.pill", { count: pill })}</span>}
          <svg className="rules-setup-line-caret" aria-hidden="true" focusable="false" viewBox="0 0 12 12" width="12" height="12">
            <path d="M4.5 2.5 8 6l-3.5 3.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </button>
        {showSync && <Button type="button" size="sm" disabled={busy}
          onClick={() => void run(syncRulesSetup, t("rulesSetup.syncDone"))}>{t("rulesSetup.sync")}</Button>}
        {/* On the Rules page the "⋯" sits beside New in the page header. */}
        {(() => {
          const more = <OverflowMenu className="rules-setup-more" label={t(onSkills ? "rulesSetup.moreSkillsActions" : "rulesSetup.moreActions")} disabled={busy} items={menu} />;
          return menuSlot ? createPortal(more, menuSlot) : more;
        })()}
      </div>
      {showTools && <div className="rules-setup-tools-detail">
        <RulesToolsHeader delivers setupOnly quiet onSkills={onSkills} reviewCount={rulesPage ? pill : count} onReview={openReview} />
        {lastCheck && <p className="rules-setup-status">{t("rulesSetup.lastCheck", { date: new Intl.DateTimeFormat(i18n.resolvedLanguage, {
          dateStyle: "medium", timeStyle: "short",
        }).format(lastCheck) })}</p>}
      </div>}
      {/* Busy is never empty: the last list stays, or this line says it tries again. */}
      {rulesPage && <RulesReadState health={reviewHealth} retry={() => void review.refetch()} failed={t("rulesSetup.reviewLoadFailed")} />}
      {/* On a large setup the list can take a while: say so while a tool has a change on its way. */}
      {rulesPage && review.isPending && waiting.size > 0 && <p className="rules-setup-status" role="status">{t("rulesSetup.reviewLoading")}</p>}
      {rulesPage && listKnown && <RulesNeedYou rows={rows} review={reviewData} focusTool={focusTool} onFocused={focused}
        onOpenPage={onOpenPageId ?? (() => undefined)} />}
      {/* A tool that keeps its own version needs nothing, so it is no row of the list; its
          line still offers the way back for that tool alone (UX-SKILL-37). */}
      {rulesPage && status.adopted && problems.some((tool) => ownVersion.has(tool.id)) && <ul className="rules-setup-plan-list rules-setup-problems">
        {problems.filter((tool) => ownVersion.has(tool.id)).map((tool) => {
          const name = rulesSetupName(tool.name) || t("rulesSetup.thisTool");
          return <li key={tool.id}><strong>{name}</strong><span>{t("rulesSetup.statusOwnVersion")} · <button type="button" className="rules-setup-row-action" disabled={busy}
            onClick={() => void preview({ tool: tool.id, name })}>{t("rulesSetup.useSharedAgain")}</button></span></li>;
        })}
      </ul>}
      {!rulesPage && status.adopted && problems.length > 0 && <ul className="rules-setup-plan-list rules-setup-problems">{problems.map((tool) => {
        const counts = [
          tool.counts.rules && t("rulesSetup.ruleCount", { count: tool.counts.rules }),
          tool.counts.skills && t("rulesSetup.skills", { count: tool.counts.skills }),
          tool.counts.commands && t("rulesSetup.commandCount", { count: tool.counts.commands }),
          tool.counts.subagents && t("rulesSetup.agentCount", { count: tool.counts.subagents }),
          tool.counts.mcp && t("rulesSetup.mcpCount", { count: tool.counts.mcp }),
        ].filter((value): value is string => typeof value === "string");
        return <li key={tool.id} title={counts.length ? list.format(counts) : undefined}>
          <strong>{rulesSetupName(tool.name) || t("rulesSetup.thisTool")}</strong>
          {(() => {
            const state = shownState(tool);
            const hasCard = listedTools.has(tool.id) || (count === null && waiting.has(tool.id));
            // A tool that keeps its own version: Wenlan doesn't update its file, and the
            // row offers the way back for that tool alone, after showing what changes (UX-SKILL-37).
            // Another of its files can still have a change waiting (a command, say): the
            // row is counted as needing attention, so it also offers Review.
            if (ownVersion.has(tool.id)) return <span>{t("rulesSetup.statusOwnVersion")} · <button type="button" className="rules-setup-row-action" disabled={busy} onClick={() => void preview({ tool: tool.id, name: rulesSetupName(tool.name) || t("rulesSetup.thisTool") })}>{t("rulesSetup.useSharedAgain")}</button>{state === "needs_review" && hasCard && <> · <button type="button" className="rules-setup-row-action" onClick={() => openReview(tool.id)}>{t("rulesSetup.banner.review")}</button></>}</span>;
            // A linked, unreadable or key-holding file has nothing to review: say Wenlan
            // isn't updating it, why, and the one step.
            const leftAlone = tool.reason_code === "rule_file_linked";
            const held = leftAlone || tool.reason_code === "rule_file_unreadable" || tool.reason_code === "rule_encoding" || tool.reason_code === "rule_file_credential";
            const label = leftAlone ? t("rulesSetup.statusLinked")
              : state === "up_to_date" ? t("rulesSetup.statusNotDelivered") : t(`rulesSetup.toolStatus.${state}`);
            // Such a rules file says why, without running a sync (UX-SKILL-30). A removed
            // file's reason lives on its review card, which this row's Review button opens.
            const reason = held && <> · {rulesSetupMessage(t, tool.reason_code)}</>;
            // Another file of the same tool can still have a card waiting: keep its Review.
            if (reason) return <span>{label}{reason}{hasCard && <> · <button type="button" className="rules-setup-row-action" onClick={() => openReview(tool.id)}>{t("rulesSetup.banner.review")}</button></>}</span>;
            // The row offers its own next step instead of pointing elsewhere: Review opens
            // the waiting list at this tool's first card. Before the list loads, the status
            // already names the tools with a card waiting.
            if (state === "needs_review" && hasCard) return <span>{label}{reason} · <button type="button" className="rules-setup-row-action" onClick={() => openReview(tool.id)}>{t("rulesSetup.banner.review")}</button></span>;
            if (state === "not_managed" && status.can_adopt) return <span>{label} · <button type="button" className="rules-setup-row-action" disabled={busy} onClick={() => void preview()}>{t("rulesSetup.adoptOpen")}</button></span>;
            return <span>{label}{reason} · {t(state === "needs_review" ? "rulesSetup.statusReviewAction" : state === "not_managed" ? "rulesSetup.statusAdoptAction" : "rulesSetup.statusSyncAction")}</span>;
          })()}
        </li>;
      })}</ul>}
      {preparing && <p className="rules-setup-status" role="status">{t("rulesSetup.useSharedAgainPreparing", { tool: preparing })}</p>}
      {status.rule_import_finished && <p className="rules-setup-status" role="status">{t("rulesSetup.ruleImportFinished")}</p>}
      {!!skillUpdates && <p className="rules-setup-status" role="status">{t("rulesSetup.skillUpdateCount", { count: skillUpdates })}</p>}
      {!rulesPage && <>
        {review.data?.items.map((item) => item.kind === "personal_plan" && item.plan.page_merge
          ? <PersonalRuleReview key={item.id} plan={item.plan} /> : null)}
        {/* Something waits for the person: one banner. Nothing waits: nothing shows. */}
        {review.isError && <p role="alert">{t("rulesSetup.reviewLoadFailed")}</p>}
        {/* On a large setup the list can take a while: say so at once instead of a Review that seems to do nothing. */}
        {showReview && !review.data && !review.isError && <p className="rules-setup-status" role="status">{t("rulesSetup.reviewLoading")}</p>}
        {!!count && <div className="rules-setup-banner" role="region" aria-label={t("rulesSetup.reviewAction")}>
          <p>{t("rulesSetup.banner.waiting", { count })}</p>
          <Button type="button" size="sm" variant={reviewOpen ? "secondary" : "primary"} aria-expanded={reviewOpen}
            onClick={() => setShowReview(!reviewOpen)}>{t(reviewOpen ? "rulesSetup.banner.hide" : "rulesSetup.banner.review")}</Button>
        </div>}
        {/* Stays mounted after the last answer so its confirmation can still show. */}
        {showReview && review.data && <RulesSetupReviews review={{ ...review.data, items: reviewItems }} />}
      </>}
        {feedback && (
          <div className="rules-setup-feedback" role={feedback.failed ? "alert" : "status"} aria-label={feedback.message}>
            <p>{feedback.message}</p>
            {!!feedback.notices?.length && <ul className="rules-setup-files">
              {feedback.notices.map((notice, index) => <li key={index}>{rulesSetupNotice(t, i18n.language, notice)}</li>)}
            </ul>}
          </div>
        )}
      {dialog && createPortal(dialog === "restore" ? (
        <ConfirmDialog
          message={t("rulesSetup.restoreQuestion")}
          details={<><p>{t("rulesSetup.restoreOriginals")}</p><p>{t("rulesSetup.restoreLaterEdits")}</p></>}
          confirmLabel={t("rulesSetup.restore")}
          cancelLabel={t("rulesSetup.cancel")}
          onAnswer={(yes) => { if (yes) void run(restoreRulesSetup, t("rulesSetup.restoreDone"), true); else setDialog(null); }}
        />
      ) : (
        <ConfirmDialog
          message={sharedAgain ? t("rulesSetup.useSharedAgainTitle", { tool: sharedAgain.name }) : t("rulesSetup.adoptPreviewTitle")}
          details={<AdoptionDetails plan={dialog} />}
          tone="neutral"
          confirmLabel={!canConfirmAdoption ? t("rulesSetup.close") : sharedAgain ? t("rulesSetup.useSharedAgain") : t("rulesSetup.adopt")}
          cancelLabel={canConfirmAdoption ? t("rulesSetup.cancel") : undefined}
          onAnswer={(yes) => {
            if (yes && canConfirmAdoption && sharedAgain) {
              const { tool, name } = sharedAgain;
              void run(() => applySharedRulesAgain(tool, dialog.token), t("rulesSetup.useSharedAgainDone", { tool: name }), true);
            } else if (yes && canConfirmAdoption) void run(() => adoptRulesSetup(dialog.token), t("rulesSetup.adoptDone"), true);
            else { setDialog(null); setSharedAgain(null); }
          }}
        />
      ), document.body)}
    </section>
  );
}

function isPageMove(item: RulesReviewItem): boolean {
  return item.kind === "personal_plan" && !!item.plan.page_merge;
}

function AdoptionDetails({ plan }: { readonly plan: RulesAdoptionPlan }) {
  const { t, i18n } = useTranslation();
  const skippedPaths = new Set(plan.skipped_files);
  const skippedRows = plan.files.filter((file) => skippedPaths.has(file.path));
  const pointed = skippedRows.filter((file) => isPointedFileCode(file.notice_codes?.[0]));
  const skipped = skippedRows.filter((file) => !isPointedFileCode(file.notice_codes?.[0]));
  const planned = plan.files.filter((file) => !skippedPaths.has(file.path));
  // A rule read when needed shows its text in its own section above.
  const readWhenNeededFiles = new Set(plan.read_when_needed?.map((item) => item.path));
  const changed = planned.filter((file) => !readWhenNeededFiles.has(file.path));
  const list = new Intl.ListFormat(i18n.resolvedLanguage, { type: "unit" });
  const notes = plan.notes?.flatMap((note, index) =>
    plan.skipped_tools?.includes(note) ? [] : [plan.note_codes?.[index]]) ?? [];
  const counts = (tool: NonNullable<RulesAdoptionPlan["tools"]>[number]) => list.format([
    ...(tool.rule_files ? [t("rulesSetup.ruleFiles", { count: tool.rule_files })] : []),
    ...(tool.skills ? [t("rulesSetup.skills", { count: tool.skills })] : []),
    ...(tool.other_files ? [t("rulesSetup.otherFiles", { count: tool.other_files })] : []),
  ]);
  return (
    <div className="rules-setup-adoption">
      {plan.tools && plan.tools.length > 0 &&
        <section>
          <h3>{t("rulesSetup.updatedTools")}</h3>
          <ul className="rules-setup-plan-list">{plan.tools.map((tool) => (
            <li key={tool.name}><strong>{rulesSetupName(tool.name) || t("rulesSetup.thisTool")}</strong><span>{counts(tool)}</span></li>
          ))}</ul>
        </section>}
      {!!plan.read_when_needed?.length &&
        <section>
          <h3>{t("rulesSetup.adoptReadWhenNeeded")}</h3>
          <ul className="rules-setup-plan-list">{plan.read_when_needed.map((item) => (
            <li key={item.name}>
              <span><strong>{item.name}</strong> · <RulesSetupPathText text={item.when} /></span>
              <details className="rules-setup-item-text">
                <summary>{t("rulesSetup.adoptReadWhenNeededText")}</summary>
                <div className="rules-setup-diff" dir="auto">{item.text.split("\n").filter((line) => line.trim())
                  .slice(0, 5).map((line, index) => (
                    <div key={index} dir="auto"><RulesSetupPathText text={line} /></div>
                  ))}</div>
              </details>
            </li>
          ))}</ul>
        </section>}
      {(skipped.length > 0 || !!plan.skipped_tools?.length) &&
        <section>
          <h3>{t("rulesSetup.skipped")}</h3>
          <ul className="rules-setup-plan-list">
            {plan.skipped_tools?.map((_, index) => (
              <li key={index}>{rulesSetupNotice(t, i18n.language, plan.skipped_tool_codes?.[index])}</li>
            ))}
            {skipped.map((file) => (
              <li key={file.path}>
                <strong>{rulesSetupFileLabel(t, file.tool, file.path)}</strong>
                <span>{rulesSetupMessage(t, file.notice_codes?.[0])}</span>
              </li>
            ))}</ul>
        </section>}
      {pointed.length > 0 &&
        <section>
          <h3>{t("rulesSetup.skippedPointed")}</h3>
          <p className="rules-setup-section-note">{t("rulesSetup.skippedPointedNote")}</p>
          <ul className="rules-setup-plan-list">{pointed.map((file) => {
            const { name, reason } = rulesSetupPointedFile(t, file.notice_codes![0], file.path);
            return <li key={file.path}><span>{name ? <><strong>{name}</strong> · {reason}</> : reason}</span></li>;
          })}</ul>
        </section>}
      {planned.length === 0 && !plan.settings?.files.length && <p>{t("rulesSetup.nothingToAdopt")}</p>}
      {plan.rule_sources?.map((path) => <p className="break-all" key={path}>{t("rulesSetup.sharedUntouched", { path })}</p>)}
      {changed.length > 0 && <details>
        <summary>{t("rulesSetup.fileChanges")}</summary>
        {changed.map((file) => (
          <section key={file.path}>
            <h3>{rulesSetupFileLabel(t, file.tool, file.path)}</h3>
            {file.text_diff === undefined ? <p>{rulesSetupMessage(t)}</p> :
              <RulesSetupDiff diff={file.text_diff.kind === "extracted" ? file.text_diff.diff : file.diff}
                codes={file.notice_codes} fileNames />}
          </section>
        ))}
      </details>}
      {plan.settings && <details open>
        <summary>{t("rulesSetup.settingsChanges")}</summary>
        <SettingsChanges plan={plan.settings} />
      </details>}
      {plan.skills.length > 0 && <details>
        <summary>{t("rulesSetup.skillSources")}</summary>
        <ul className="rules-setup-plan-list">{plan.skills.map((skill) => (
          <li key={skill.path}>
            <strong>{rulesSetupFileLabel(t, skill.tool, skill.path, "rulesSetup.sharedSource")}</strong>
            <span>{skill.outcome === "skipped" ? rulesSetupMessage(t, skill.reason_code) : skill.outcome === "plain_copy"
              ? t("rulesSetup.plainSkill")
              : t("rulesSetup.trackedSkill", { source: rulesSetupSkillSource(
                skill.upstream.kind === "github" ? skill.upstream.repository : skill.upstream.package,
              ) || (skill.upstream.kind === "github" ? "GitHub" : "npm") })}
              {(skill.byte_copy_reason_code || skill.byte_copy_reason) && <> · {rulesSetupMessage(t, skill.byte_copy_reason_code)}</>}
            </span>
          </li>
        ))}</ul>
      </details>}
      {notes.length > 0 && <details>
        <summary>{t("rulesSetup.planNotes")}</summary>
        <ul className="rules-setup-files">{notes.map((notice, index) => <li key={index}>{rulesSetupNotice(t, i18n.language, notice)}</li>)}</ul>
      </details>}
    </div>
  );
}
