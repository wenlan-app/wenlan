// SPDX-License-Identifier: AGPL-3.0-only
// On the computer that hosts a team, the tab of a change a teammate offers to
// the team's Rules (or the owner's own change waiting there) (UX-RULE-SHARE-4): what it changes, group by group, before
// and after, and the owner's two answers, Accept and Not now, sent as the
// person. An offer made on a version the team has since changed can only be
// set aside.
import { useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { teamRulesDecide, TEAM_RULES_EVERYONE, TeamRulesShareError, type TeamRuleGroupChange, type TeamRulesHostProposal } from "../../../lib/tauri";
import { CommandText } from "../../../web/CommandText";
import { Button } from "../settings/primitives";
import { originalRuleGroups, TEAM_RULES_OFFERS_QUERY_KEY, TEAM_RULES_RECEIVED_QUERY_KEY, TEAM_RULES_SHARED_QUERY_KEY } from "./RulesStoreList";
import { LockCoveredText } from "./TeamRuleLocks";
import { TileMarkdown } from "./TileMarkdown";

/** The terminal command that gives the same answer. */
export function decideCommand(id: string, accept: boolean): string {
  return `wenlan team rules proposals decide ${id} ${accept ? "--accept" : "--not-now"}`;
}

/** One group's text as a Rules tile reads it. A side that holds more (a
 *  line starting with one `#`, a comment: accepting carries them) shows as
 *  written instead. */
function tileText(text: string): string {
  const groups = originalRuleGroups(text);
  // A whole text with a comment shows as written: rendered Markdown drops comments.
  if (groups.length > 1) return text.includes("<!--") ? "" : text;
  return groups[0]?.body ?? "";
}

/** One changed group: its heading, then the rules now and after; a group
 *  the offer adds shows only after, one it takes out only now. */
function OfferChange({ change }: { readonly change: TeamRuleGroupChange }) {
  const { t } = useTranslation();
  const before = change.before.trim();
  const after = change.after.trim();
  const side = (label: string, text: string, kind: "before" | "after") => <div className="rules-offer-side" data-side={kind}>
    <p className="rules-offer-label">{label}</p>
    <LockCoveredText body={tileText(text)} covered={text} />
  </div>;
  return <section className="rules-offer-change">
    <h2 className="rules-offer-heading">{change.heading?.trim() || t("rulesSetup.store.general")}</h2>
    {before && side(after ? t("rulesSetup.store.teamOffer.now") : t("rulesSetup.store.teamOffer.takenOut"), before, "before")}
    {after && side(before ? t("rulesSetup.store.teamOffer.after") : t("rulesSetup.store.teamOffer.added"), after, "after")}
  </section>;
}

type Refusal = { readonly message: string; readonly accept: boolean };

/** The parts of an offer's tab: the stale reason, the two answers and the
 *  changes. `onDecided` gets the sentence that says what happened; the offer
 *  leaves the list when the owner's offers are read again. */
export function useOfferDecision(offer: TeamRulesHostProposal | undefined, onDecided: (text: string) => void): { notes: ReactNode; actions: ReactNode; body: ReactNode } | null {
  const { t } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<Refusal | null>(null);
  if (!offer) return null;
  const name = offer.author_name?.trim();
  const decide = async (accept: boolean) => {
    setBusy(true);
    setRefusal(null);
    let note: string | null | undefined;
    try {
      note = (await teamRulesDecide(offer.id, accept)).note;
    } catch (error) {
      const message = error instanceof TeamRulesShareError ? error.message : error instanceof Error ? error.message : String(error);
      setRefusal({ message, accept });
      setBusy(false);
      // An offer that went stale meanwhile shows as such once read again.
      void client.invalidateQueries({ queryKey: TEAM_RULES_OFFERS_QUERY_KEY });
      return;
    }
    // On the host, a note on Accept means the Space has no repository linked
    // (or it has no origin): teammates receive the text, but no AI tool gets
    // it until one is linked. A team hosted elsewhere links its own
    // repositories, so there the note says this computer's own tool files
    // were not updated. The team-wide rules go to teammates' own tool files,
    // not to a repository, so a note on them says the same of this computer.
    // The daemon's English note is not shown as is.
    const elsewhere = offer.team !== undefined && offer.team !== null;
    const noted = Boolean(note?.trim());
    onDecided(t(!accept ? "rulesSetup.store.teamOffer.setAside"
      : !noted ? "rulesSetup.store.teamOffer.accepted"
        : elsewhere || offer.space === TEAM_RULES_EVERYONE ? "rulesSetup.store.teamOffer.acceptedToolsHere" : "rulesSetup.store.teamOffer.acceptedNoRepository"));
    setBusy(false);
    void client.invalidateQueries({ queryKey: TEAM_RULES_OFFERS_QUERY_KEY });
    if (accept) void client.invalidateQueries({ queryKey: elsewhere ? TEAM_RULES_RECEIVED_QUERY_KEY : TEAM_RULES_SHARED_QUERY_KEY });
  };
  const stale = offer.stale === true;
  const staleText = offer.by_owner === true ? t("rulesSetup.store.teamOffer.staleOwner")
    : name ? t("rulesSetup.store.teamOffer.stale", { name }) : t("rulesSetup.store.teamOffer.staleNoName");
  const notes: ReactNode = stale ? <p className="rules-received-line" role="note">{staleText}</p> : null;
  const actions = <>
    {!stale && <Button type="button" variant="primary" size="sm" disabled={busy} onClick={() => void decide(true)}>{t("rulesSetup.store.teamOffer.accept")}</Button>}
    <Button type="button" size="sm" disabled={busy} onClick={() => void decide(false)}>{t("rulesSetup.store.teamOffer.notNow")}</Button>
    {refusal && <div className="find-skills-note" role="alert">
      <p>{t("rulesSetup.store.teamOffer.refused", { message: refusal.message })}</p>
      <CommandText i18nKey="rulesSetup.store.teamReceived.refusedCommand" command={decideCommand(offer.id, refusal.accept)} />
    </div>}
  </>;
  const changes = offer.changes ?? [];
  return { notes, actions, body: changes.length > 0
    ? <>{changes.map((change, index) => <OfferChange key={`${change.heading ?? ""}-${index}`} change={change} />)}</>
    : <TileMarkdown text={offer.markdown} /> };
}
