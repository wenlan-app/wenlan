// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { Button, Select } from "../settings/primitives";
import { TEAM_RULES_EVERYONE, TeamRulesShareError } from "../../../lib/tauri";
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
 * team's …?").
 */
export function ShareRuleDialog({ heading, team, spaces, sharedIn, notHere = new Set(), differsIn = new Set(), onShare, onClose, kind = "rule", lockedTo, refusalText }: {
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
  /** Shares it; a refusal rejects and is shown in the dialog. */
  readonly onShare: (space: string) => Promise<void>;
  readonly onClose: () => void;
  /** A skill (UX-SKILL-SHARE-3) asks the same question in its own words. */
  readonly kind?: "rule" | "skill";
  /** A skill is shared in one place at a time: while it is shared there,
   *  every other place waits until it is no longer shared. */
  readonly lockedTo?: string;
  /** A refusal in words; the rule's own wording when left out. */
  readonly refusalText?: (error: unknown, space: string) => string;
}) {
  const { t } = useTranslation();
  const titleId = useId();
  const explainId = useId();
  const selectId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const elsewhere = (space: string) => lockedTo !== undefined && space !== lockedTo;
  const taken = (space: string) => sharedIn.has(space) || notHere.has(space) || elsewhere(space);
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
  const canShare = !busy && !stale && (mode === "everyone" ? everywhereFree : freeSpaces.includes(space));
  const replaces = differsIn.has(destination);
  const projectReason = spaces.length === 0
    ? t("rulesSetup.store.teamShare.noProject")
    : freeSpaces.length === 0 ? t(lockedTo !== undefined ? "rulesSetup.store.teamSkill.onePlace" : spaces.every((name) => sharedIn.has(name)) ? "rulesSetup.store.teamShare.noFreeProject" : "rulesSetup.store.teamShare.notHereYet") : null;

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
              {!everywhereFree && <span className="find-skills-muted">{t(sharedIn.has(TEAM_RULES_EVERYONE) ? "rulesSetup.store.teamShare.alreadyShared" : elsewhere(TEAM_RULES_EVERYONE) ? "rulesSetup.store.teamSkill.onePlace" : "rulesSetup.store.teamShare.notHereYet")}</span>}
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
                        : elsewhere(name) ? t("rulesSetup.store.teamSkill.onePlaceIn", { space: name })
                        : notHere.has(name) ? t("rulesSetup.store.teamShare.notHereIn", { space: name })
                        : differsIn.has(name) ? t("rulesSetup.store.teamShare.replacesIn", { space: name }) : name}
                    </option>
                  ))}
                </Select>
              </label>
            )}
          </fieldset>
          {replaces && canShare && <p className="find-skills-note">{t(`${words}.replaceExplain`, { name: heading, place: teamPlace(t, destination) })}</p>}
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
