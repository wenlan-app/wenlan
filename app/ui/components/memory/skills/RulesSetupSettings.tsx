// SPDX-License-Identifier: AGPL-3.0-only
import { useCallback, useState } from "react";
import { createPortal } from "react-dom";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import {
  adoptRulesSetup, daemonErrorMessage, previewRulesAdoption, previewUseSharedAgain, restoreRulesSetup, applySharedRulesAgain, syncRulesSetup, getRulesDelivery, undoBringInRules, isBringInUndoStale,
  type RulesAdoptionPlan, type RulesSetupNotice, type RulesSetupStatus, type RulesSyncReport,
} from "../../../lib/tauri";
import { RulesAppliedLine } from "./RulesAppliedLine";
import { RulesNeedYou, answerableRows, isSkillItem, needRows, skillAnswersHoldingRules, skillNeedRows, useSpaceRulesWaiting, type NeedRow, type NeedToolRow } from "./RulesNeedYou";
import { RulesReadState } from "./RulesReadState";
import { RuleLinesShared } from "./RuleLinesShared";
import { ConfirmDialog } from "../../ConfirmDialog";
import { Button } from "../settings/primitives";
import { SettingsChanges, reviewItemTitle, reviewItemTools } from "./RulesSetupReviews";
import { reviewItemMatches } from "./SkillsList";
import { RulesToolsHeader, ToolMark } from "./RulesToolsHeader";
import { OverflowMenu } from "../page/OverflowMenu";
import { isWebBuild } from "../../../web/runtime";
import { CommandText } from "../../../web/CommandText";
import { RulesSetupDiff, RulesSetupPathText } from "./RulesSetupDiff";
import { rulesSetupFileLabel, rulesSetupMessage, rulesSetupName, rulesSetupNotice, rulesSetupPointedFile, rulesSetupSkillSource, isPointedFileCode } from "./rulesSetupText";
import { RULES_DELIVERY_QUERY_KEY, readHealth, refreshRulesSetup, useReviewReadCap, useRulesSetup, useRulesSetupOffer, useRulesSetupRead, useRulesSetupReview } from "./useRulesSetup";

import "./rulesSetup.css";

interface RulesSetupSettingsProps {
  readonly onSkills?: boolean;
  /** Skills: the list's search, which narrows these cards too while its box is on screen. */
  readonly skillSearch?: { readonly query: string; readonly describe: (name: string) => string | null | undefined };
  /** Where the "⋯" menu goes, beside New in the page header. */
  readonly menuSlot?: HTMLElement | null;
  /** Rules page: opens a page a Space's suggested rule came from. */
  readonly onOpenPageId?: (pageId: string) => void;
  /** Rules page: opens Skills, where a skill answer that holds back a rules change waits. */
  readonly onOpenSkills?: () => void;
  /** Rules page: the waiting change a link from an AI tool opens. */
  readonly openChange?: string | null;
  readonly onChangeOpened?: () => void;
}

/** The daemon's one sentence about a server that may hold a key
 *  (`personal_settings.rs`, `key_notice`), in the person's language. A
 *  sentence this page does not know shows as it came. */
function keyNotice(t: TFunction, notice: string): string {
  const said = /^(.+) has a value in (.+?) that may be a key, so it isn't shared\.(?: Put that value in an environment variable and (?:write (\S+)|(name that variable in env_vars .+)) in its place\. Then Wenlan looks again\.)?$/.exec(notice);
  if (!said) return notice;
  const [, name, tool, form, codex] = said;
  const advice = form ? t("rulesSetup.keyNoticeWrite", { form }) : codex ? t("rulesSetup.keyNoticeCodex") : "";
  return t("rulesSetup.keyNotice", { name: name === "A server" ? t("rulesSetup.keyNoticeUnnamed") : name, tool }) + advice;
}

export function RulesSetupSettings({ onSkills = false, menuSlot, onOpenPageId, onOpenSkills, openChange, onChangeOpened, skillSearch }: RulesSetupSettingsProps = {}) {
  const setup = useRulesSetup();
  const offer = useRulesSetupOffer(!onSkills);
  const status = setup ?? offer;
  return status ? <EnabledRulesSetupSettings status={status} onSkills={onSkills} skillSearch={skillSearch} menuSlot={menuSlot} onOpenPageId={onOpenPageId}
    onOpenSkills={onOpenSkills} openChange={openChange} onChangeOpened={onChangeOpened} /> : null;
}

function EnabledRulesSetupSettings({ status, onSkills, menuSlot, onOpenPageId, onOpenSkills, openChange, onChangeOpened, skillSearch }: RulesSetupSettingsProps & { readonly status: RulesSetupStatus; readonly onSkills: boolean }) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  // Rules and Skills each hold one list of what waits for the person, with
  // only their own items in it (UX-SKILL-19, UX-SKILL-42).
  const rulesPage = !onSkills;
  // Bringing in edits the AI tools' own files, which only the app or the CLI can do.
  const web = isWebBuild();
  const { spaces, read: spacesRead } = useSpaceRulesWaiting(rulesPage);
  // A status refresh that failed (not busy) leaves an answer that may be out
  // of date: the page says so, and the pill and Sync now don't act on it.
  const statusStale = useRulesSetupRead().health === "failed";
  // The tool whose row the list should bring into view and open.
  const [focusTool, setFocusTool] = useState<string | null>(null);
  const [showTools, setShowTools] = useState(false);
  const review = useRulesSetupReview(status.enabled);
  // A busy refresh keeps the last list; one that failed otherwise shows its
  // error and none of the old rows.
  // A first read that runs past the busy retries' two minutes offers Try
  // again instead of loading on and on.
  const reviewCap = useReviewReadCap(review, status.enabled);
  const readState = readHealth(review);
  const reviewHealth = reviewCap.over && readState !== "failed" ? "stillBusy" : readState;
  const reviewData = reviewHealth === "failed" ? undefined : review.data;
  const [dialog, setDialog] = useState<RulesAdoptionPlan | "restore" | null>(null);
  // Set while the dialog shows the plan for one tool that keeps its own version.
  const [sharedAgain, setSharedAgain] = useState<{ tool: string; name: string } | null>(null);
  const [busy, setBusy] = useState(false);
  // What Bring in is doing while its button is grey.
  const [bringIn, setBringIn] = useState<"adoptReading" | "adoptWorking" | null>(null);
  // The tool whose one-tool preview is being prepared; it can take a while.
  const [preparing, setPreparing] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<{ failed: boolean; message: string; notices?: (RulesSetupNotice | undefined)[]; undoId?: string; left?: RulesSyncReport["left_as_edited"] } | null>(null);

  async function preview(oneTool?: { tool: string; name: string }) {
    setBusy(true);
    setFeedback(null);
    setPreparing(oneTool?.name ?? null);
    setBringIn(oneTool ? null : "adoptReading");
    try {
      const plan = oneTool ? await previewUseSharedAgain(oneTool.tool) : await previewRulesAdoption();
      setSharedAgain(oneTool ?? null);
      setDialog(plan);
    } catch (error) {
      // A preview is refused for a reason the person can act on (a file is a
      // link, say, or was changed since Restore), so that reason is shown as
      // it came back. Only the daemon's own sentence, never the request line
      // around it.
      const reason = daemonErrorMessage(error);
      setFeedback({ failed: true, message: reason ? t("rulesSetup.previewRefused", { message: reason }) : t("rulesSetup.previewFailed") });
    } finally {
      setBusy(false);
      setBringIn(null);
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
        undoId: result.bring_in_undo_id,
        left: result.left_as_edited,
        notices: [...(result.notice_codes ?? []), ...result.blocked.map((_, index) => result.blocked_codes?.[index])],
      });
    } catch {
      setFeedback({ failed: true, message: t("rulesSetup.changeFailed") });
    } finally {
      await refreshRulesSetup(client, refreshSkills);
      setBusy(false);
      setBringIn(null);
    }
  }

  async function undoBringIn(receiptId = feedback?.undoId ?? status?.bring_in_undo_id) {
    const id = receiptId;
    if (!id) return;
    setBusy(true);
    setFeedback(null);
    try {
      await undoBringInRules(id);
      setFeedback({ failed: false, message: t("rulesSetup.bringInUndoDone") });
    } catch (error) {
      // The daemon's own text can hold ids, paths or commands, so only fixed
      // sentences are shown: which one depends on whether it answered at all.
      const said = daemonErrorMessage(error);
      const key = isBringInUndoStale(error)
        ? "rulesSetup.bringInUndoFailed"
        : said === null || said === undefined
          ? "rulesSetup.bringInUndoError"
          : said.includes("no longer available")
            ? "rulesSetup.bringInUndoGone"
            : "rulesSetup.bringInUndoRefused";
      setFeedback({ failed: true, message: t(key) });
    } finally {
      await refreshRulesSetup(client, true);
      setBusy(false);
    }
  }

  const canConfirmAdoption = dialog !== null && dialog !== "restore" && (
    dialog.files.some((file) => !dialog.skipped_files?.includes(file.path)) ||
    !!dialog.settings?.files.length || !!dialog.settings?.notice
  );
  const delivery = useQuery({ queryKey: RULES_DELIVERY_QUERY_KEY, queryFn: getRulesDelivery, enabled: status.enabled, staleTime: 30_000, retry: false });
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
  const problems = tools.filter((tool) => needsAttention(tool) || ownVersion.has(tool.id));
  const managed = tools.filter((tool) => tool.state !== "not_managed" && !ownVersion.has(tool.id));
  const lastCheck = status.last_checked_at ? new Date(status.last_checked_at * 1000) : null;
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
  const skillQuery = rulesPage ? "" : skillSearch?.query ?? "";
  const allRows: NeedRow[] = !listKnown ? [] : rulesPage ? needRows(reviewData, spaces, toolRows, spacesRead) : skillNeedRows(reviewData);
  // On Skills the search box narrows these cards too, by the title each card shows.
  const rows = rulesPage || !skillQuery.trim() || !reviewData ? allRows : allRows.flatMap((row): NeedRow[] => {
    const shows = (item: Parameters<typeof reviewItemTitle>[1]) => reviewItemMatches(skillQuery, reviewItemTitle(t, item, reviewData), item, skillSearch?.describe ?? (() => undefined));
    if (row.kind === "item") return shows(row.item) ? [row] : [];
    if (row.kind === "updates") { const items = row.items.filter(shows); return items.length ? [{ ...row, items }] : []; }
    return [row];
  });
  // The Rules pill counts everything that waits there.
  const pill = statusStale ? 0 : answerableRows(allRows);
  // A rules change held back by a skill answer says so once, and opens Skills.
  const skillHold = rulesPage ? skillAnswersHoldingRules(reviewData) : undefined;
  // On the Rules page Sync now follows the daemon's own answer: a sync is
  // needed for a reason other than a held file (shared rules not delivered, a
  // failed write, changes waiting to go out), and some tool can take the
  // write. "Not in sync" alone is also true while any file is held, so it
  // never shows Sync now there: a held file's own row says what to do.
  const canTakeSync = !tools.length || managed.some((tool) => shownState(tool) !== "needs_review" && !held(tool));
  const showSync = status.adopted && !statusStale && !!status.sync_needed && canTakeSync;
  // The line says only who uses them; what waits is the pill and the list under it.
  const toolsLine = tools.length === 0 ? t("rulesSetup.line.noTools")
    : !status.adopted || managed.length === 0 ? t("rulesSetup.line.found", { count: tools.length })
    : t("rulesSetup.line.usedBy", { count: managed.length });
  const menu = [
    ...(status.can_adopt && !web && status.adopted && problems.some((tool) => tool.state === "not_managed")
      ? [{ key: "adopt", label: t("rulesSetup.adoptOpen"), hint: t("rulesSetup.adoptMenuHint"), onSelect: () => void preview() }] : []),
    ...(status.can_restore
      ? [{ key: "restore", label: t("rulesSetup.restoreOpen"), hint: t("rulesSetup.restoreMenuHint"), onSelect: () => setDialog("restore") }] : []),
  ];
  // On Rules, a tool whose only waiting items are skill items has no row here:
  // its chip opens Skills, where they are answered.
  const onlySkills = new Set<string>();
  if (rulesPage && onOpenSkills && reviewData) {
    const ruleTools = new Set([...reviewData.items.filter((item) => !isSkillItem(item)).flatMap((item) => reviewItemTools(item, reviewData)),
      ...toolRows.map((row) => row.id)]);
    for (const item of reviewData.items.filter(isSkillItem)) {
      for (const id of reviewItemTools(item, reviewData)) if (!ruleTools.has(id)) onlySkills.add(id);
    }
  }
  const openReview = (toolId?: string) => {
    if (toolId && onlySkills.has(toolId) && onOpenSkills) onOpenSkills();
    else setFocusTool(toolId ?? null);
  };
  const [undone, setUndone] = useState(0);
  const focused = useCallback(() => setFocusTool(null), []);
  const list = <>
    <RulesAppliedLine lines={rulesPage ? reviewData?.applied ?? [] : []} heldBack={rulesPage ? reviewData?.held_back ?? [] : []} setAside={onSkills ? reviewData?.set_aside ?? [] : []}
      onUndone={() => setUndone((count) => count + 1)} />
    <RulesNeedYou rows={rows} review={reviewData} focusTool={focusTool} onFocused={focused} openChange={rulesPage ? openChange : null} onChangeOpened={onChangeOpened}
      onOpenPage={onOpenPageId ?? (() => undefined)} skillTools={skillHold?.tools} clearNote={undone} />
    {rulesPage && <RuleLinesShared lines={reviewData?.shared_lines ?? []} />}
  </>;
  const skillLine = !!skillHold?.count && (
    <p className="rules-need-skills" role="status">
      <span>{t("rulesSetup.need.waitingSkills", { count: skillHold.count })}</span>
      {onOpenSkills && <button type="button" className="rules-need-link" onClick={onOpenSkills}>{t("rulesSetup.need.openSkills")}</button>}
    </p>
  );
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
        {list}
      </section>
    );
  }
  return (
    <section className="rules-setup-settings" aria-label={t("rulesSetup.settingsTitle")}>
      {/* Before the first Bring in it is the only way to start, so it is a button. */}
      {!status.adopted && status.can_adopt && <div className="rules-setup-start">
        <p><strong>{t("rulesSetup.adoptTitle")}</strong><span>{t("rulesSetup.adoptHint")}</span></p>
        {web ? <CommandText i18nKey="rulesSetup.adoptWeb" command="wenlan rules adopt" className="rules-setup-status" data-testid="rules-adopt-web-pointer" />
          : <Button type="button" variant="primary" disabled={busy} onClick={() => void preview()}>{t("rulesSetup.adoptOpen")}</Button>}
      </div>}
      {/* The button waits while the tools are read or written, so say what it waits for. */}
      {bringIn && <p className="rules-setup-status" role="status">{t(`rulesSetup.${bringIn}`)}</p>}
      {/* One quiet line: which tools use the rules and whether they are current.
          The tools' names and details open on request. */}
      {status.enabled && <div className="rules-setup-line" style={onSkills && !showSync && menuSlot ? { display: "none" } : undefined}>
        {/* The Skills tab starts at its filters and tiles, like Plugins and Connectors (UX-SKILL-42); the tools' status is on Rules. */}
        {!onSkills && <button type="button" className="rules-setup-line-toggle" aria-expanded={showTools} onClick={() => setShowTools(!showTools)}
          aria-label={pill > 0 ? `${toolsLine} · ${t("rulesSetup.need.pill", { count: pill })}` : undefined}>
          {tools.length > 0 && <span className="rules-setup-line-logos" aria-hidden="true">
            {(status.adopted && managed.length > 0 ? managed : tools).map((tool) => <ToolMark key={tool.id} id={tool.id} badge={(rulesSetupName(tool.name) || "?").slice(0, 1)} />)}
          </span>}
          <span>{toolsLine}</span>
          {pill > 0 && <span className="rules-need-pill">{t("rulesSetup.need.pill", { count: pill })}</span>}
          <svg className="rules-setup-line-caret" aria-hidden="true" focusable="false" viewBox="0 0 12 12" width="12" height="12">
            <path d="M4.5 2.5 8 6l-3.5 3.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </button>}
        {showSync && <Button type="button" size="sm" disabled={busy}
          onClick={() => void run(syncRulesSetup, t("rulesSetup.syncDone"))}>{t("rulesSetup.sync")}</Button>}
        {/* On the Rules page the "⋯" sits beside New in the page header. */}
        {(() => {
          const more = <OverflowMenu className="rules-setup-more" label={t(onSkills ? "rulesSetup.moreSkillsActions" : "rulesSetup.moreActions")} disabled={busy} items={menu} />;
          return menuSlot ? createPortal(more, menuSlot) : more;
        })()}
      </div>}
      {/* One short line however many there are; opening it says which, and how to share each. */}
      {rulesPage && !!status.mcp_key_notices?.length && <details className="rules-setup-status rules-setup-key-notices">
        <summary>{t("rulesSetup.keyNotices", { count: status.mcp_key_notices.length })}</summary>
        {status.mcp_key_notices.map((notice, index) => <p key={index}>{keyNotice(t, notice)}</p>)}
      </details>}
      {showTools && <div className="rules-setup-tools-detail">
        <RulesToolsHeader delivers setupOnly quiet reviewCount={pill} onReview={openReview} opensSkills={onlySkills} />
        {lastCheck && <p className="rules-setup-status">{t("rulesSetup.lastCheck", { date: new Intl.DateTimeFormat(i18n.resolvedLanguage, {
          dateStyle: "medium", timeStyle: "short",
        }).format(lastCheck) })}</p>}
      </div>}
      {/* Busy is never empty: the last list stays, or this line says it tries again. */}
      <RulesReadState health={reviewHealth} retry={reviewCap.retry} failed={t("rulesSetup.reviewLoadFailed")} />
      {/* On a large setup the list can take a while: say so while a tool has a change on its way. */}
      {review.isPending && reviewHealth === "ok" && waiting.size > 0 && <p className="rules-setup-status" role="status">{t("rulesSetup.reviewLoading")}</p>}
      {listKnown && list}
      {/* Under the list, as the last thing that waits (UX-SKILL-25). */}
      {skillLine}
      {/* A tool that keeps its own version needs nothing, so it is no row of the list; its
          line still offers the way back for that tool alone (UX-SKILL-37). */}
      {rulesPage && status.adopted && problems.some((tool) => ownVersion.has(tool.id)) && <ul className="rules-setup-plan-list rules-setup-problems">
        {problems.filter((tool) => ownVersion.has(tool.id)).map((tool) => {
          const name = rulesSetupName(tool.name) || t("rulesSetup.thisTool");
          return <li key={tool.id}><strong>{name}</strong><span>{t("rulesSetup.statusOwnVersion")} · <button type="button" className="rules-setup-row-action" disabled={busy}
            onClick={() => void preview({ tool: tool.id, name })}>{t("rulesSetup.useSharedAgain")}</button></span></li>;
        })}
      </ul>}
      {preparing && <p className="rules-setup-status" role="status">{t("rulesSetup.useSharedAgainPreparing", { tool: preparing })}</p>}
      {status.rule_import_finished && <p className="rules-setup-status" role="status">{t("rulesSetup.ruleImportFinished")}</p>}
      {!feedback && status.bring_in_undo_id && <div className="rules-setup-feedback" role="status">
        <p>{t("rulesSetup.bringInUndoAvailable")}</p>
        <button type="button" className="rules-setup-row-action" disabled={busy} onClick={() => void undoBringIn(status.bring_in_undo_id)}>{t("rulesSetup.bringInUndo")}</button>
      </div>}
        {feedback && (
          <div className="rules-setup-feedback" role={feedback.failed ? "alert" : "status"} aria-label={feedback.message}>
            <p>{feedback.message}</p>
            {feedback.undoId && <button type="button" className="rules-setup-row-action" disabled={busy} onClick={() => void undoBringIn()}>{t("rulesSetup.bringInUndo")}</button>}
            {!!feedback.notices?.length && <ul className="rules-setup-files">
              {feedback.notices.map((notice, index) => <li key={index}>{rulesSetupNotice(t, i18n.language, notice)}</li>)}
            </ul>}
            {feedback.left?.map((file) => <div key={file.tool}>
              <p>{t(file.original ? "rulesSetup.restoreLeft" : "rulesSetup.restoreLeftNoOriginal", { tool: file.tool })}</p>
              {file.original && <pre className="rules-need-skill-text" dir="auto">{file.original}</pre>}
            </div>)}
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
            } else if (yes && canConfirmAdoption) { setBringIn("adoptWorking"); void run(() => adoptRulesSetup(dialog.token), t("rulesSetup.adoptDone"), true); }
            else { setDialog(null); setSharedAgain(null); }
          }}
        />
      ), document.body)}
    </section>
  );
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
