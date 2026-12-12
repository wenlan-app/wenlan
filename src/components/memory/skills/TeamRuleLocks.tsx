// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { X } from "@phosphor-icons/react";
import type { TFunction } from "i18next";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { teamRulesLock, teamRulesUnlock, TeamRulesShareError, TEAM_RULES_EVERYONE, type TeamLockReason, type TeamRuleLock, type TeamRulesReceived, type TeamRulesShared } from "../../../lib/tauri";
import { Button } from "../settings/primitives";
import { useTeamMemberships } from "../sharing/team";
import { sentenceGap, TEAM_RULES_RECEIVED_QUERY_KEY, TEAM_RULES_SHARED_QUERY_KEY, type RuleTile, type TileAction } from "./RulesStoreList";
import { TileMarkdown } from "./TileMarkdown";
import "../../confirmDialog.css";
import "./findSkills.css";

/** "for safety" or "for permissions", as a sentence says why. */
export function lockReasonWords(t: TFunction, reason: TeamLockReason): string {
  return t(reason === "permissions" ? "rulesSetup.store.teamReceived.forPermissions" : "rulesSetup.store.teamReceived.forSafety");
}

/** The line in the owner's or an admin's own tab of a locked team rule:
 *  who locked it, why and when, and what the lock does for teammates. */
export function teamLockLine(t: TFunction, language: string | undefined, team: string, lock: TeamRuleLock): string {
  const ms = Date.parse(lock.at);
  const date = Number.isFinite(ms) ? new Date(ms).toLocaleDateString(language ?? "en", { month: "short", day: "numeric", year: "numeric" }) : "";
  const reason = lockReasonWords(t, lock.reason);
  const by = lock.by?.trim();
  const who = by ? t("rulesSetup.store.teamReceived.lockedBy", { by, team, date, reason }) : t("rulesSetup.store.teamReceived.lockedByTeam", { team, date, reason });
  return `${who}${sentenceGap(language)}${t("rulesSetup.store.teamLock.stays")}`;
}

/** A refused lock or unlock in the person's language when the daemon named
 *  the case, else the daemon's own sentence. */
export function teamLockRefusal(t: TFunction, error: unknown, name: string): string {
  if (error instanceof TeamRulesShareError) {
    const said = error.code ? t(`rulesSetup.store.teamLock.refused.${error.code}`, { name, defaultValue: "" }) : "";
    return said || error.message;
  }
  return error instanceof Error ? error.message : String(error);
}

/** A refusal that says this page's read is out of date: the page's text
 *  moved on, or someone else changed the lock. The tab reads again. */
function outOfDate(error: unknown): boolean {
  return error instanceof TeamRulesShareError && (error.code === "stale" || error.code === "changed_since");
}

/** Where a lock goes, as the tile it is asked from knows it. */
type LockTarget = {
  /** The tile the notice belongs to. */
  readonly from: string;
  readonly heading: string;
  /** Everything under that heading the lock covers, as written. Unset
   *  when more than one rule has the heading: none of them can be locked. */
  readonly text: string | undefined;
  /** The rule's text as its tile shows it. */
  readonly body: string;
  /** `everyone`, or the team Space's name. */
  readonly space: string;
  /** The team's name, for the dialog. */
  readonly teamName: string;
  /** `null` for the team this computer hosts; else the team's address. */
  readonly team: string | null;
  /** The approved version the tile was read from. */
  readonly head: string | null | undefined;
  /** Only on the team's host, for a rule its list of locks holds more than
   *  once: when each copy was set. Unlock takes every copy off. */
  readonly copies?: readonly string[];
};

type LockNotice = { readonly from: string; readonly text: string; readonly refused: boolean; readonly undo?: { readonly label: string; readonly run: () => Promise<void> } };

/**
 * Lock and Unlock on a team rule's tab (UX-RULE-SHARE-8): on the team's
 * own Rules this computer hosts, as its owner, and on the rules received
 * from a team whose owner or admin this person is. Lock asks only why
 * (safety or permissions); Unlock goes ahead. Each says what it did in the
 * tab, with Undo. No AI tool reaches these: the calls go as the person.
 * `onAct` clears any other notice on the tab when a lock action starts, so
 * the tab always says what was done last.
 */
export function useTeamRuleLocks(showStore: boolean, onAct?: () => void) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const memberships = useTeamMemberships({ enabled: showStore });
  const [asking, setAsking] = useState<LockTarget | null>(null);
  const [notice, setNotice] = useState<LockNotice | null>(null);
  const [busy, setBusy] = useState(false);
  // Answers that come back after the tab closed say nothing. Set on each
  // mount, so a remount (React's strict mode) keeps it live.
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);
  const post = (next: LockNotice | null) => { if (live.current) setNotice(next); };
  const exclusive = async (work: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    try { await work(); } finally { if (live.current) setBusy(false); }
  };
  /** Reads the place again; the version a next lock names. */
  const reread = async (target: LockTarget): Promise<string | null | undefined> => {
    if (target.team === null) {
      await client.invalidateQueries({ queryKey: TEAM_RULES_SHARED_QUERY_KEY });
      return client.getQueryData<TeamRulesShared>(TEAM_RULES_SHARED_QUERY_KEY)?.scopes.find((scope) => scope.space === target.space)?.head;
    }
    await client.invalidateQueries({ queryKey: TEAM_RULES_RECEIVED_QUERY_KEY });
    const team = client.getQueryData<TeamRulesReceived>(TEAM_RULES_RECEIVED_QUERY_KEY)?.teams.find((item) => item.url === target.team);
    const scope = team?.scopes.find((item) => target.space === TEAM_RULES_EVERYONE ? item.place.kind === "everywhere" : item.place.kind === "project" && item.place.space === target.space);
    return scope?.revision;
  };
  const refused = async (target: LockTarget, error: unknown) => {
    if (outOfDate(error)) await reread(target);
    post({ from: target.from, text: teamLockRefusal(t, error, target.heading), refused: true });
  };
  /** Locks a rule this page saw unlocked, for `reason`; Undo unlocks it. Every lock, unlock
   *  and Undo sends the lock this page saw (when it was set, or "" for none), so the team
   *  server refuses it when someone else changed the lock since. */
  const lock = async (target: LockTarget, reason: TeamLockReason) => {
    if (!target.head) throw new TeamRulesShareError(t("rulesSetup.store.teamLock.refused.stale", { name: target.heading }), "stale");
    const answer = await teamRulesLock(target.space, target.heading, reason, target.head, target.team, "");
    await reread(target);
    const said = t(answer.unchanged ? "rulesSetup.store.teamLock.alreadyLocked" : "rulesSetup.store.teamLock.locked", { name: target.heading, reason: lockReasonWords(t, reason) });
    // The team server's own note (older Wenlan versions receive it as an ordinary rule) is kept.
    const note = answer.note?.trim();
    const text = note ? `${said}${sentenceGap(i18n.resolvedLanguage)}${note}` : said;
    post({ from: target.from, text, refused: false, undo: answer.unchanged ? undefined : {
      label: t("rulesSetup.store.teamLock.undoLockNamed", { name: target.heading }),
      run: async () => {
        try { await unlock(target, reason, answer.at ?? "", false); } catch (error) { await refused(target, error); }
      } } });
  };
  /** Unlocks the lock set at `seen`; Undo locks it again for the reason it had. */
  const unlock = async (target: LockTarget, had: TeamLockReason, seen: string, withUndo = true) => {
    const answer = await teamRulesUnlock(target.space, target.heading, target.team, seen, target.copies);
    const head = await reread(target);
    // The reason it had, as the team server says it; else as this page read it.
    const reason = answer.was ?? had;
    post({ from: target.from, text: t(answer.unchanged ? "rulesSetup.store.teamLock.notLocked" : "rulesSetup.store.teamLock.unlocked", { name: target.heading }), refused: false,
      undo: withUndo && !answer.unchanged ? {
        label: t("rulesSetup.store.teamLock.undoUnlockNamed", { name: target.heading }),
        run: async () => {
          try { await lock({ ...target, head, copies: undefined }, reason); } catch (error) { await refused(target, error); }
        } } : undefined });
  };
  /** `undoable` is off for a lock that does not hold or is held twice: no one step puts that back. */
  const actions = (target: LockTarget, current: TeamRuleLock | undefined, undoable: boolean): TileAction[] => current
    // Just locked from here: the notice's Undo is the one way to take it off again, until the notice closes.
    ? notice?.undo && notice.from === target.from ? [] : [{ label: t("rulesSetup.store.teamLock.unlock"), disabled: busy, run: () => void exclusive(async () => {
      post(null);
      onAct?.();
      try { await unlock(target, current.reason, current.at, undoable); } catch (error) { await refused(target, error); }
    }) }]
    // The team server refuses a lock on a heading more than one rule has: none is offered.
    : target.head && target.text !== undefined ? [{ label: t("rulesSetup.store.teamLock.lock"), disabled: busy, run: () => { post(null); onAct?.(); setAsking(target); } }] : [];
  /** Why a rule with no lock is offered none: its heading stands on more
   *  than one rule of its page. Said to the person who could lock it. */
  const refusedLine = (target: LockTarget, current: TeamRuleLock | undefined): string | undefined =>
    !current && target.head && target.text === undefined ? t("rulesSetup.store.teamLock.refused.repeated", { name: target.heading }) : undefined;
  /** Lock or Unlock for a team rule's tab: the host's own team rule, or a
   *  received one when this person owns or is an admin of that team. */
  const actionsFor = (entry: RuleTile, hosted?: TeamRulesShared): TileAction[] => forTile(entry, hosted, actions) ?? [];
  /** The one line a tab shows in place of Lock when the rule cannot be locked. */
  const cannotLockLine = (entry: RuleTile, hosted?: TeamRulesShared): string | undefined => forTile(entry, hosted, refusedLine);
  const forTile = <T,>(entry: RuleTile, hosted: TeamRulesShared | undefined, read: (target: LockTarget, current: TeamRuleLock | undefined, undoable: boolean) => T): T | undefined => {
    // Each tile is one heading with its own text: text under no heading has no lock.
    if (entry.teamSpace !== undefined) {
      const heading = entry.shareHeading;
      if (heading === undefined || !hosted || hosted.locks_unreadable) return undefined;
      // A lock that does not hold can still be taken off.
      return read({ from: entry.key, heading, text: entry.lockText, body: entry.body, space: entry.teamSpace, teamName: hosted.team.trim(), team: null, head: entry.teamHead, copies: entry.teamLockCopies }, entry.teamLock ?? entry.teamLockInactive, !!entry.teamLock && !entry.teamLockCopies);
    }
    const received = entry.received;
    const receivedHeading = received?.heading ?? null;
    if (!received || receivedHeading === null) return undefined;
    const team = received.team;
    // Only the team's owner or an admin, as the team server last said; it checks again.
    const governs = (memberships.data ?? []).some((membership) => membership.url === team.url && (membership.owner === true || membership.admin === true));
    if (!governs) return undefined;
    return read({ from: entry.key, heading: receivedHeading, text: entry.lockText, body: entry.body, space: received.space, teamName: team.team?.trim() ?? "", team: team.url, head: received.revision }, received.lock ?? received.lockInactive, !!received.lock);
  };
  const noticeView: ReactNode = notice ? <div className="rules-share-notice" data-refused={notice.refused || undefined}>
    <p role={notice.refused ? "alert" : "status"}>{notice.text}</p>
    {notice.undo && <button type="button" className="find-skills-link-button" aria-label={notice.undo.label} disabled={busy}
      onClick={() => { const run = notice.undo?.run; if (run) void exclusive(run); }}>{t("rulesSetup.store.teamShare.undo")}</button>}
    <button type="button" className="rules-share-notice-close" aria-label={t("rulesSetup.store.teamShare.closeNotice")} onClick={() => post(null)}>
      <X size={12} weight="bold" aria-hidden="true" />
    </button>
  </div> : null;
  const dialog: ReactNode = asking?.text !== undefined ? <LockRuleDialog heading={asking.heading} text={asking.text} body={asking.body} team={asking.teamName} onClose={() => setAsking(null)}
    onLock={async (reason) => {
      setBusy(true);
      try {
        await lock(asking, reason);
        setAsking(null);
      } catch (error) {
        if (outOfDate(error)) await reread(asking);
        throw error;
      } finally { if (live.current) setBusy(false); }
    }} /> : null;
  return { actionsFor, cannotLockLine, noticeIn: (tileKey: string): ReactNode => notice?.from === tileKey ? noticeView : null, dialog, clearNotice: () => post(null) };
}

/**
 * All the text a lock covers, the same in the Lock question and in the
 * locked rule's tab. Where that is more than the tile's own text (a line
 * starting with one `#`, a comment teammates still receive), it shows as
 * written, as plain text, so nothing a lock covers is left out or restyled.
 */
export function LockCoveredText({ body, covered }: { readonly body: string; readonly covered: string | undefined }) {
  return covered === undefined || covered === body ? <TileMarkdown text={body} />
    : <div className="rules-store-body tile-tab-body lock-covered-text" dir="auto">{covered}</div>;
}

/**
 * Asks why a team rule is locked: for safety or for permissions, with the
 * one line on what a lock does and the text that is locked. Lock stays off
 * until a reason is chosen.
 */
export function LockRuleDialog({ heading, text, body, team, onLock, onClose }: {
  readonly heading: string;
  /** Everything under that heading as written: exactly what the lock covers. */
  readonly text: string;
  /** The rule's text as its tile shows it. */
  readonly body: string;
  /** The team's name; empty when it has none yet. */
  readonly team: string;
  /** Locks it; a refusal rejects and is shown in the dialog. */
  readonly onLock: (reason: TeamLockReason) => Promise<void>;
  readonly onClose: () => void;
}) {
  const { t } = useTranslation();
  const titleId = useId();
  const explainId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const [reason, setReason] = useState<TeamLockReason | null>(null);
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  const [stale, setStale] = useState(false);

  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    panel.current?.querySelector<HTMLElement>("input:not(:disabled), button")?.focus();
    const focusin = (event: FocusEvent) => {
      if (event.target instanceof Node && panel.current && !panel.current.contains(event.target)) {
        panel.current.querySelector<HTMLElement>("input:not(:disabled), button:not(:disabled)")?.focus();
      }
    };
    document.addEventListener("focusin", focusin);
    return () => {
      document.removeEventListener("focusin", focusin);
      if (previous?.isConnected) previous.focus();
    };
  }, []);

  const submit = async () => {
    if (!reason || busy || stale) return;
    setBusy(true);
    setRefusal(null);
    try {
      await onLock(reason);
    } catch (error) {
      setRefusal(teamLockRefusal(t, error, heading));
      if (outOfDate(error)) setStale(true);
      setBusy(false);
    }
  };

  return (
    <div className="confirm-dialog-overlay" onClick={(event) => { if (event.target === event.currentTarget && !busy) onClose(); }}>
      <div ref={panel} role="dialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={explainId} className="confirm-dialog"
        onKeyDown={(event) => {
          if (event.key === "Escape" && !event.nativeEvent.isComposing) {
            event.preventDefault();
            event.stopPropagation();
            if (!busy) close.current();
            return;
          }
          if (event.key !== "Tab") return;
          const controls = Array.from(panel.current?.querySelectorAll<HTMLElement>("input:not(:disabled), button:not(:disabled)") ?? []);
          const first = controls[0];
          const last = controls[controls.length - 1];
          if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
          else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus(); }
        }}>
        <p id={titleId} className="confirm-dialog-message">
          {team ? t("rulesSetup.store.teamLock.title", { name: heading, team }) : t("rulesSetup.store.teamLock.titleNoName", { name: heading })}
        </p>
        <div className="confirm-dialog-details share-rule-choices">
          <p id={explainId} className="find-skills-muted">{t("rulesSetup.store.teamLock.explain")}</p>
          <div role="group" aria-label={t("rulesSetup.store.teamLock.textLabel")} className="lock-rule-text"><LockCoveredText body={body} covered={text} /></div>
          <fieldset className="share-rule-fieldset" disabled={busy || stale}>
            <legend className="find-skills-muted">{t("rulesSetup.store.teamLock.why")}</legend>
            {(["safety", "permissions"] as const).map((choice) => (
              <label key={choice} className="share-rule-choice">
                <input type="radio" name={`${titleId}-why`} checked={reason === choice} onChange={() => { setReason(choice); if (!stale) setRefusal(null); }} />
                <span>{t(choice === "safety" ? "rulesSetup.store.teamLock.safety" : "rulesSetup.store.teamLock.permissions")}</span>
              </label>
            ))}
          </fieldset>
          {refusal && <p role="alert" className="find-skills-note">{refusal}</p>}
        </div>
        <div className="confirm-dialog-actions">
          <Button variant="ghost" disabled={busy} onClick={onClose}>{t("common.cancel")}</Button>
          <Button variant="primary" loading={busy} disabled={!reason || busy || stale} onClick={() => void submit()}>{t("rulesSetup.store.teamLock.action")}</Button>
        </div>
      </div>
    </div>
  );
}
