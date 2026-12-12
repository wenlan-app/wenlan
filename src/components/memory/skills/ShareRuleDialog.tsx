// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { Button, Select } from "../settings/primitives";
import { TEAM_RULES_EVERYONE, TeamRulesShareError, type TeamRuleReplace } from "../../../lib/tauri";
import { RulesSetupDiff, RulesSetupDiffArea } from "./RulesSetupDiff";
import "../../confirmDialog.css";
import "./findSkills.css";

/** Where a shared rule lands, in a sentence: "everywhere" or "in “Roadmap”". */
export function teamPlace(t: TFunction, space: string): string {
  return space === TEAM_RULES_EVERYONE
    ? t("rulesSetup.store.teamShare.placeEverywhere")
    : t("rulesSetup.store.teamShare.placeSpace", { space });
}

/** A refused share or take-back in the person's language when the daemon
 *  named the case, else the daemon's own sentence. */
export function teamShareRefusal(t: TFunction, error: unknown, name: string, space: string): string {
  if (error instanceof TeamRulesShareError) {
    const key = `rulesSetup.store.teamShare.refused.${error.code ?? ""}`;
    const said = error.code ? t(key, { name, space, place: teamPlace(t, space), defaultValue: "" }) : "";
    return said || error.message;
  }
  return error instanceof Error ? error.message : String(error);
}

/** "This undoes Amy’s change you accepted on Dec 9." for one teammate's
 *  accepted change a share again would drop; the year shows only when it is
 *  not this one. */
export function undoneLine(t: TFunction, language: string | undefined, undone: { author_name?: string | null; accepted_at: string }, now = new Date()): string {
  const when = new Date(undone.accepted_at);
  if (Number.isNaN(when.getTime())) {
    return undone.author_name ? t("rulesSetup.store.teamShare.replaceUndoesEarlier", { who: undone.author_name })
      : t("rulesSetup.store.teamShare.replaceUndoesSomeoneEarlier");
  }
  const date = new Intl.DateTimeFormat(language, { month: "short", day: "numeric", ...(when.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }) }).format(when);
  return undone.author_name ? t("rulesSetup.store.teamShare.replaceUndoes", { who: undone.author_name, date })
    : t("rulesSetup.store.teamShare.replaceUndoesSomeone", { date });
}

/** Refusals that say the read the dialog opened on is out of date: sending
 *  the same text and versions again would only be refused again. */
export function staleShareRefusal(error: unknown): boolean {
  return error instanceof TeamRulesShareError && (error.code === "rule_changed" || error.code === "changed");
}

/**
 * Asks where on the team's Rules one of the person's own rule groups goes:
 * the team-wide page or one team project. It goes into the team's Rules at
 * once with no review step, so this one question is the person's yes. A
 * place that already has this rule (same heading, same text) is offered
 * disabled as "Already shared"; one whose rule of that name says something
 * else stays open, marked "Replaces the team’s version": the dialog says
 * that sharing there puts the person's text in place of the team's, with no
 * Undo, and the button reads "Replace" (the terminal asks "Replace the
 * team's …?"). Before that click it shows what goes from the team's copy
 * and what comes in, and names each teammate whose accepted change the
 * person's text would drop; with no such read for the place, Replace stays
 * off and the dialog says to share again.
 */
export function ShareRuleDialog({ heading, team, spaces, sharedIn, notHere = new Set(), differsIn = new Set(), repeatedIn = new Set(), replacing = new Map(), reading = false, onShare, onClose, kind = "rule", refusalText }: {
  readonly heading: string;
  /** The team's name; empty when the host has not named it. */
  readonly team: string;
  /** The team projects (team Spaces) that keep Rules, team-wide page left out. */
  readonly spaces: readonly string[];
  /** Where this rule (heading and text) is already on the team's Rules. */
  readonly sharedIn: ReadonlySet<string>;
  /** Places with a version not on this computer yet; a share there waits. */
  readonly notHere?: ReadonlySet<string>;
  /** Places whose team rule of this name says something else: sharing
   *  there replaces the team's version. */
  readonly differsIn?: ReadonlySet<string>;
  /** By place: what sharing there replaces in the team's copy, read with
   *  the text this share sends. */
  readonly replacing?: ReadonlyMap<string, TeamRuleReplace>;
  /** Places whose page has this rule's heading more than once: the share
   *  there is refused with its own reason, so no change is read for it. */
  readonly repeatedIn?: ReadonlySet<string>;
  /** The read of what a replace changes is still on its way: Replace waits. */
  readonly reading?: boolean;
  /** Shares it; a refusal rejects and is shown in the dialog. */
  readonly onShare: (space: string) => Promise<void>;
  readonly onClose: () => void;
  /** A skill (UX-SKILL-SHARE-3) asks the same question in its own words. */
  readonly kind?: "rule" | "skill";
  /** A refusal in words; the rule's own wording when left out. */
  readonly refusalText?: (error: unknown, space: string) => string;
}) {
  const { t, i18n } = useTranslation();
  const titleId = useId();
  const explainId = useId();
  const selectId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const taken = (space: string) => sharedIn.has(space) || notHere.has(space);
  const words = kind === "skill" ? "rulesSetup.store.teamSkill" : "rulesSetup.store.teamShare";
  const everywhereFree = !taken(TEAM_RULES_EVERYONE);
  const freeSpaces = spaces.filter((space) => !taken(space));
  const [mode, setMode] = useState<"everyone" | "space">(everywhereFree || freeSpaces.length === 0 ? "everyone" : "space");
  const [space, setSpace] = useState(freeSpaces[0] ?? "");
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  // Once the rule or the team's page changed since the dialog opened, Share
  // stays off: the person closes and opens it again on the new text.
  const [stale, setStale] = useState(false);
  const destination = mode === "everyone" ? TEAM_RULES_EVERYONE : space;
  const replaces = differsIn.has(destination);
  const preview = replaces ? replacing.get(destination) : undefined;
  const open = !busy && !stale && (mode === "everyone" ? everywhereFree : freeSpaces.includes(space));
  // A replace is asked only with what it replaces in view.
  const unread = replaces && preview === undefined && !repeatedIn.has(destination);
  const canShare = open && !unread && !(replaces && reading);
  const projectReason = spaces.length === 0
    ? t("rulesSetup.store.teamShare.noProject")
    : freeSpaces.length === 0 ? t(spaces.every((name) => sharedIn.has(name)) ? "rulesSetup.store.teamShare.noFreeProject" : "rulesSetup.store.teamShare.notHereYet") : null;

  useEffect(() => {
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    panel.current?.querySelector<HTMLElement>("input:not(:disabled):checked, input:not(:disabled), button")?.focus();
    // The question is modal: focus that wanders out comes back to it.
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

  const share = async () => {
    if (!canShare) return;
    setBusy(true);
    setRefusal(null);
    try {
      await onShare(destination);
    } catch (error) {
      setRefusal(refusalText ? refusalText(error, destination) : teamShareRefusal(t, error, heading, destination));
      if (staleShareRefusal(error)) setStale(true);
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
          const controls = Array.from(panel.current?.querySelectorAll<HTMLElement>("input:not(:disabled), select:not(:disabled), button:not(:disabled)") ?? []);
          const first = controls[0];
          const last = controls[controls.length - 1];
          if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
          else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus(); }
        }}>
        <p id={titleId} className="confirm-dialog-message">
          {team ? t(`${words}.title`, { name: heading, team }) : t(`${words}.titleNoName`, { name: heading })}
        </p>
        <div className="confirm-dialog-details share-rule-choices">
          <p id={explainId} className="find-skills-muted">{t(`${words}.explain`)}</p>
          <fieldset className="share-rule-fieldset" disabled={busy || stale}>
            <legend className="find-skills-muted">{t("rulesSetup.store.teamShare.where")}</legend>
            <label className="share-rule-choice">
              <input type="radio" name={`${titleId}-where`} checked={mode === "everyone"} disabled={!everywhereFree}
                onChange={() => { setMode("everyone"); if (!stale) setRefusal(null); }} />
              <span>{t("rulesSetup.store.teamShare.everywhere")}</span>
              {!everywhereFree && <span className="find-skills-muted">{t(sharedIn.has(TEAM_RULES_EVERYONE) ? "rulesSetup.store.teamShare.alreadyShared" : "rulesSetup.store.teamShare.notHereYet")}</span>}
              {everywhereFree && differsIn.has(TEAM_RULES_EVERYONE) && <span className="find-skills-muted">{t("rulesSetup.store.teamShare.replacesTag")}</span>}
            </label>
            <label className="share-rule-choice">
              <input type="radio" name={`${titleId}-where`} checked={mode === "space"} disabled={projectReason !== null}
                onChange={() => { setMode("space"); if (!stale) setRefusal(null); }} />
              <span>{t("rulesSetup.store.teamShare.oneProject")}</span>
              {projectReason && <span className="find-skills-muted">{projectReason}</span>}
            </label>
            {mode === "space" && (
              <label className="share-rule-project" htmlFor={selectId}>
                <span className="find-skills-muted">{t("rulesSetup.store.teamShare.chooseProject")}</span>
                <Select id={selectId} size="sm" value={space} onChange={(event) => { setSpace(event.target.value); if (!stale) setRefusal(null); }}>
                  {spaces.map((name) => (
                    <option key={name} value={name} disabled={taken(name)}>
                      {sharedIn.has(name) ? t("rulesSetup.store.teamShare.alreadyIn", { space: name })
                        : notHere.has(name) ? t("rulesSetup.store.teamShare.notHereIn", { space: name })
                        : differsIn.has(name) ? t("rulesSetup.store.teamShare.replacesIn", { space: name }) : name}
                    </option>
                  ))}
                </Select>
              </label>
            )}
          </fieldset>
          {replaces && canShare && <p className="find-skills-note">{t("rulesSetup.store.teamShare.replaceExplain", { name: heading, place: teamPlace(t, destination) })}</p>}
          {replaces && preview && (open || busy) && <>
            {(preview.undoes ?? []).map((undone, index) => <p key={index} className="find-skills-note">{undoneLine(t, i18n.language, undone)}</p>)}
            <p className="find-skills-muted">{t("rulesSetup.store.teamShare.replaceChanges")}</p>
            <RulesSetupDiffArea><RulesSetupDiff diff={preview.diff} exact /></RulesSetupDiffArea>
          </>}
          {unread && open && !reading && <p role="alert" className="find-skills-note">{t("rulesSetup.store.teamShare.replaceUnread")}</p>}
          {refusal && <p role="alert" className="find-skills-note">{refusal}</p>}
        </div>
        <div className="confirm-dialog-actions">
          <Button variant="ghost" disabled={busy} onClick={onClose}>{t("common.cancel")}</Button>
          <Button variant="primary" loading={busy} disabled={!canShare} onClick={() => void share()}>{t(replaces ? "rulesSetup.store.teamShare.replace" : "rulesSetup.store.teamShare.share")}</Button>
        </div>
      </div>
    </div>
  );
}
