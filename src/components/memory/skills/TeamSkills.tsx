// SPDX-License-Identifier: AGPL-3.0-only
// Team skills on the web Skills page (UX-SKILL-SHARE-3), as team rules are
// on the Rules page. On the computer that hosts a team, the owner shares one
// of their own skills from its tab ("Share with team", Everywhere or one team
// Space), stops sharing it, and updates the team's copy after it changed
// outside Wenlan; the tile carries the team chip. On a teammate's computer
// each skill a team shared is a read-only tile after the person's own, with
// the same chip and per-team switch as the team's received rules. On the
// host, a change a teammate (or their AI tool) offers to a shared skill is
// a tile too (UX-SKILL-SHARE-4): its tab shows each file now and after, with
// Accept and Not now. Once accepted, the owner's skill says whose change the
// team's copy holds, and Update asks before replacing it.
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { X } from "@phosphor-icons/react";
import { Button } from "../settings/primitives";
import type { TFunction } from "i18next";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import {
  TEAM_RULES_EVERYONE, TeamRulesShareError, teamSkillsDecide, teamSkillsShare, teamSkillsShared, teamSkillsUnshare,
  type TeamRulesReceived, type TeamRulesReceivedSkill, type TeamRulesReceivedTeam, type TeamSkillFileChange, type TeamSkillHostOffer, type TeamSkillsSharedRow,
  type TeamSkillTeammateChange,
} from "../../../lib/tauri";
import { confirmAction } from "../../../lib/confirmAction";
import { CommandText } from "../../../web/CommandText";
import { DetailReadingFrame } from "../DetailLayout";
import { useTeamStatus } from "../sharing/team";
import { DirectoryMark, directoryName } from "./PluginSkillList";
import { ReceivedEverywhereSwitch } from "./ReceivedEverywhereSwitch";
import { skillBodyText } from "./RulesNeedYou";
import { offeredBy, ReceivedStateLines, receivedUpdated, receivedWhen, useReceivedTeamRules, receivedTeamUnreachable } from "./RulesStoreList";
import { ShareRuleDialog, teamPlace } from "./ShareRuleDialog";
import { TileMarkdown } from "./TileMarkdown";
import { matchesQuery } from "./TileSearch";
import "./findSkills.css";
import "./rulesSetup.css";

export const TEAM_SKILLS_SHARED_QUERY_KEY = ["team-skills-shared"] as const;

/** A team tile's name as the Skills page opens it, apart from the person's
 *  own skills (a skill's name is a plain folder name, never with a colon). */
export const TEAM_SKILL_TILE = "team:";
export const isTeamSkillTile = (name: string) => name.startsWith(TEAM_SKILL_TILE);

/** The terminal command that syncs, where a skills folder could not be read. */
const SYNC_COMMAND = "wenlan rules sync";

/** "Team: Acme · Everywhere" or "Team: Acme · Roadmap only": the same chip a
 *  received team rule carries. */
export function teamSkillChip(t: TFunction, team: string | null | undefined, space: string): string {
  const name = team?.trim();
  return space === TEAM_RULES_EVERYONE
    ? name ? t("rulesSetup.store.teamReceived.chipEverywhere", { team: name }) : t("rulesSetup.store.teamReceived.chipEverywhereNoName")
    : name ? t("rulesSetup.store.teamReceived.chipSpace", { team: name, space }) : t("rulesSetup.store.teamReceived.chipSpaceNoName", { space });
}

/** A refused share or stop in the person's language when the daemon named
 *  the case, else the daemon's own sentence. */
export function teamSkillRefusal(t: TFunction, error: unknown, name: string, space: string): string {
  if (error instanceof TeamRulesShareError) {
    const said = error.code ? t(`rulesSetup.store.teamSkill.refused.${error.code}`, { name, place: teamPlace(t, space), defaultValue: "" }) : "";
    return said || error.message;
  }
  return error instanceof Error ? error.message : String(error);
}

/** The team this computer hosts and the skills its owner shares with it.
 *  A team managed on a server elsewhere shares from there: none here. */
export function useHostTeamSkills(enabled: boolean): { hosting: boolean; team: string | undefined; rows: TeamSkillsSharedRow[] | undefined; offers: TeamSkillHostOffer[] | undefined; spaces: string[]; failed: boolean; settled: boolean; retry: () => void } {
  const host = useTeamStatus({ enabled });
  const hosting = enabled && Boolean(host.data?.team) && !host.data?.remote;
  const shared = useQuery({ queryKey: TEAM_SKILLS_SHARED_QUERY_KEY, queryFn: teamSkillsShared, enabled: hosting, retry: false });
  return {
    hosting,
    team: hosting ? shared.data?.team?.trim() || host.data?.team?.name?.trim() || undefined : undefined,
    rows: hosting ? shared.data?.skills : undefined,
    offers: hosting ? shared.data ? shared.data.offers ?? [] : undefined : undefined,
    spaces: hosting ? [...host.data?.spaces ?? []].sort((a, b) => a.localeCompare(b)) : [],
    // Failed only when nothing was ever read: a failed refresh keeps what was shown.
    failed: (host.isError && host.data === undefined) || (hosting && shared.isError && shared.data === undefined),
    settled: !enabled || (host.data !== undefined && (!hosting || shared.data !== undefined)),
    retry: () => void (host.isError && host.data === undefined ? host.refetch() : shared.refetch()),
  };
}

/** The line in the owner's skill tab that the team's copy holds a
 *  teammate's accepted change: who, and when it was accepted. */
export function teammateChangeLine(t: TFunction, language: string | undefined, change: TeamSkillTeammateChange): string {
  const when = receivedWhen(t, language, change.accepted_at) ?? t("rulesSetup.store.teamSkill.teammate.earlier");
  const name = change.author_name?.trim();
  const ai = change.by_ai_tool === true;
  return name ? t(ai ? "rulesSetup.store.teamSkill.teammate.lineAi" : "rulesSetup.store.teamSkill.teammate.line", { name, when })
    : t(ai ? "rulesSetup.store.teamSkill.teammate.lineAiNoName" : "rulesSetup.store.teamSkill.teammate.lineNoName", { when });
}

/** A tile on the Skills page for a team's skill: one a team shared that
 *  this computer received, or one the owner still shares but no longer
 *  holds (so it can be taken back from where it shows). */
export type TeamSkillEntry = {
  readonly key: string; readonly name: string; readonly description?: string; readonly chip: string;
  /** At most one more tag, only where true. */
  readonly tag?: string;
  readonly received?: { readonly team: TeamRulesReceivedTeam; readonly skill: TeamRulesReceivedSkill; readonly everywhere: boolean };
  readonly shared?: TeamSkillsSharedRow;
  /** A change offered to a shared skill, waiting for the owner. */
  readonly offer?: TeamSkillHostOffer;
};

const placeOf = (skill: TeamRulesReceivedSkill) => skill.place.kind === "everywhere" ? TEAM_RULES_EVERYONE : skill.place.space;

/** The short tag a held-back received skill carries. */
function heldTag(t: TFunction, skill: TeamRulesReceivedSkill): string | undefined {
  return skill.held === "yours_used" ? t("rulesSetup.store.teamSkill.held.yoursUsedTag")
    : skill.held === "same_name" ? t("rulesSetup.store.teamSkill.held.sameNameTag")
    : skill.held === "folder_unreadable" ? t("rulesSetup.store.teamSkill.held.unreadableTag") : undefined;
}

/** The tiles the teams' shared skills make on a teammate's computer. */
export function receivedSkillEntries(received: TeamRulesReceived | undefined, t: TFunction): TeamSkillEntry[] {
  const entries: TeamSkillEntry[] = [];
  for (const team of received?.teams ?? []) {
    for (const skill of team.skills ?? []) {
      const everywhere = skill.place.kind === "everywhere";
      const tag = heldTag(t, skill)
        ?? (everywhere && team.everywhere_off ? t("rulesSetup.store.teamReceived.off")
          : skill.place.kind === "project" && skill.place.repository === "not_here" ? t("rulesSetup.store.teamReceived.noRepository") : undefined);
      entries.push({ key: `${TEAM_SKILL_TILE}received:${team.url}|${placeOf(skill)}|${skill.name}`, name: skill.name, description: skill.description?.trim() || undefined,
        chip: teamSkillChip(t, team.team, placeOf(skill)), tag, received: { team, skill, everywhere } });
    }
  }
  return entries.sort((a, b) => a.name.localeCompare(b.name));
}

/** The tiles for skills the owner shares but no longer holds. */
export function notHeldSkillEntries(rows: readonly TeamSkillsSharedRow[] | undefined, team: string | undefined, t: TFunction): TeamSkillEntry[] {
  return (rows ?? []).filter((row) => row.not_held).map((row) => ({ key: `${TEAM_SKILL_TILE}shared:${row.name}`, name: row.name,
    chip: teamSkillChip(t, team, row.space), tag: t("rulesSetup.store.teamSkill.notHeldTag"), shared: row }));
}

/** The tiles for changes offered to the skills the owner shares, before the
 *  other team tiles: each waits for the owner's answer. */
export function offerSkillEntries(offers: readonly TeamSkillHostOffer[] | undefined, team: string | undefined, t: TFunction): TeamSkillEntry[] {
  return (offers ?? []).map((offer) => ({ key: `${TEAM_SKILL_TILE}offer:${offer.id}`, name: t("rulesSetup.store.teamSkill.offer.title", { name: offer.name }),
    chip: teamSkillChip(t, team, offer.space), tag: offeredBy(t, offer), offer }));
}

export const teamSkillMatches = (query: string, entry: TeamSkillEntry) => matchesQuery(query, entry.name, entry.description, entry.chip);

/** Shared skills a team sent that this computer kept out: never named. */
export function RefusedSkillLines({ received, teams }: { readonly received: TeamRulesReceived; readonly teams?: ReadonlySet<string> }) {
  const { t } = useTranslation();
  return <>{received.teams.filter((team) => !teams || teams.has(team.url)).flatMap((team) => (team.refused_skills ?? []).map((refused, index) =>
    <p key={`${team.url}-${index}`} className="rules-received-line">{t("rulesSetup.store.teamSkill.notKept", {
      team: team.team?.trim() || t("rulesSetup.store.teamReceived.theTeam"), reason: t(`rulesSetup.store.teamSkill.notKeptReason.${refused.reason}`) })}</p>))}</>;
}

/** One team tile in the Skills grid. */
export function TeamSkillTile({ entry, onOpen }: { readonly entry: TeamSkillEntry; readonly onOpen: () => void }) {
  const { t } = useTranslation();
  const id = useId();
  // As the person's own skill tiles: a mark, the name, and the chips under it; the description is read out.
  // A skill's name reads as a title; an offered change's line ("Change to …") stays as written.
  return <li className="skills-list-tile" data-skill={entry.name} data-team data-received={entry.received ? true : undefined}>
    <button type="button" className="skills-tile-button" aria-label={t("rulesSetup.store.teamSkill.open", { name: entry.name, team: entry.chip })} aria-describedby={entry.description ? id : undefined} onClick={onOpen}>
      <DirectoryMark name={entry.name} skill />
      <span className="skills-tile-copy">
        <span className="skills-tile-title" title={entry.name}>{/\s/u.test(entry.name) ? entry.name : directoryName(entry.name)}</span>
        {entry.description && <span id={id} className="sr-only">{entry.description}</span>}
        <span className="skills-tile-tags"><span className="skills-tile-tag" data-team>{entry.chip}</span>{entry.tag && <span className="skills-tile-tag">{entry.tag}</span>}</span>
      </span>
    </button>
  </li>;
}

type Notice = { readonly text: string; readonly refused: boolean; readonly undo?: () => Promise<void> };

/** The owner's share, update and stop for one skill, in its tab. `held`:
 *  the owner holds the skill (one they no longer hold can only be taken back). */
export function useTeamSkillShare(name: string, held: boolean) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const host = useHostTeamSkills(true);
  const row = host.rows?.find((item) => item.name === name);
  const [dialog, setDialog] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);
  const reread = () => client.invalidateQueries({ queryKey: TEAM_SKILLS_SHARED_QUERY_KEY });
  const run = async (work: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    try { await work(); } finally { setBusy(false); }
  };
  /** Sends the owner's current copy to `space`; what it did, in words. */
  const shareTo = async (space: string, replace = false): Promise<Notice> => {
    const answer = await teamSkillsShare(name, space, replace);
    await reread();
    const place = teamPlace(t, space);
    if (answer.outcome === "updated") return { text: t("rulesSetup.store.teamSkill.updated", { name, place }), refused: false };
    if (answer.outcome === "unchanged") return { text: t("rulesSetup.store.teamSkill.unchanged", { name, place }), refused: false };
    return { text: t("rulesSetup.store.teamSkill.done", { name, place }), refused: false, undo: () => run(async () => {
      try {
        await teamSkillsUnshare(name);
        await reread();
        setNotice({ text: t("rulesSetup.store.teamSkill.stopped", { name, place }), refused: false });
      } catch (error) { setNotice({ text: teamSkillRefusal(t, error, name, space), refused: true }); }
    }) };
  };
  /** Sends the owner's copy again; over a teammate's accepted change only
   *  after the owner confirms Replace. */
  const update = (space: string, replacing: boolean) => run(async () => {
    setNotice(null);
    if (replacing && !await confirmAction(t("rulesSetup.store.teamSkill.teammate.replaceConfirm", { name }),
      { confirm: t("rulesSetup.store.teamShare.replace"), cancel: t("common.cancel"), tone: "neutral" })) return;
    try { setNotice(await shareTo(space, replacing)); } catch (error) { setNotice({ text: teamSkillRefusal(t, error, name, space), refused: true }); void reread(); }
  });
  const stop = (space: string) => run(async () => {
    setNotice(null);
    const place = teamPlace(t, space);
    const yes = await confirmAction(t("rulesSetup.store.teamSkill.stopConfirm", { name, place }),
      { confirm: t("rulesSetup.store.teamShare.stop"), cancel: t("common.cancel"), tone: "neutral" });
    if (!yes) return;
    try {
      await teamSkillsUnshare(name);
    } catch (error) {
      setNotice({ text: teamSkillRefusal(t, error, name, space), refused: true });
      void reread();
      return;
    }
    await reread();
    setNotice({ text: t("rulesSetup.store.teamSkill.stopped", { name, place }), refused: false,
      // Sharing again sends the owner's copy as it is now; one they no longer hold cannot be.
      undo: held ? () => run(async () => {
        try { setNotice(await shareTo(space)); } catch (error) { setNotice({ text: teamSkillRefusal(t, error, name, space), refused: true }); }
      }) : undefined });
  });
  if (!host.hosting || host.rows === undefined) return { row: undefined, chip: undefined, notes: null, actions: null, dialog: null, notice: noticeView(), team: host.team };

  function noticeView(): ReactNode {
    return notice ? <div className="rules-share-notice" data-refused={notice.refused || undefined}>
      <p role={notice.refused ? "alert" : "status"}>{notice.text}</p>
      {notice.undo && <button type="button" className="find-skills-link-button" disabled={busy} onClick={() => void notice.undo?.()}>{t("rulesSetup.store.teamShare.undo")}</button>}
      <button type="button" className="rules-share-notice-close" aria-label={t("rulesSetup.store.teamShare.closeNotice")} onClick={() => setNotice(null)}>
        <X size={12} weight="bold" aria-hidden="true" />
      </button>
    </div> : null;
  }
  const chip = row ? teamSkillChip(t, host.team, row.space) : undefined;
  // A change made in an AI tool's folder does not reach the team by itself:
  // the line says so, and one press sends the owner's copy now.
  // A teammate's change the owner accepted: the team's copy is not the
  // owner's, whether or not the owner changed their own since.
  const teammate = row && held ? row.teammate_change ?? undefined : undefined;
  const changed = !!row && held && (row.changed_since_shared === true || !!teammate);
  const notes: ReactNode = teammate ? <p className="rules-received-line" role="note">{teammateChangeLine(t, i18n.resolvedLanguage, teammate)}</p>
    : changed ? <p className="rules-received-line" role="note">{t("rulesSetup.store.teamSkill.changedLine")}</p>
    : row && !held ? <p className="rules-received-line" role="note">{t("rulesSetup.store.teamSkill.notHeldLine")}</p> : null;
  const actions: ReactNode = <>
    {changed && <button type="button" className="find-skills-link-button" disabled={busy} onClick={() => void update(row.space, !!teammate)}>{t("rulesSetup.store.teamSkill.update")}</button>}
    {/* Once shared, Update and Stop cover every case: Share would send the same copy to the same place. */}
    {held && !row && <button type="button" className="find-skills-link-button" disabled={busy} onClick={() => { setNotice(null); setDialog(true); }}>{t("rulesSetup.store.teamShare.action")}</button>}
    {row && <button type="button" className="find-skills-link-button" disabled={busy} onClick={() => void stop(row.space)}>{t("rulesSetup.store.teamShare.stop")}</button>}
  </>;
  // Opened only while the skill is not shared, so every place is free.
  const shareDialog: ReactNode = dialog && !row ? <ShareRuleDialog kind="skill" heading={name} team={host.team ?? ""} spaces={host.spaces} sharedIn={new Set()}
    refusalText={(error, space) => teamSkillRefusal(t, error, name, space)}
    onClose={() => setDialog(false)}
    onShare={async (space) => {
      try {
        const done = await shareTo(space);
        setDialog(false);
        setNotice(done);
      } catch (error) {
        void reread();
        throw error;
      }
    }} /> : null;
  return { row, chip, notes, actions, dialog: shareDialog, notice: noticeView(), team: host.team };
}

/** The terminal command that gives the same answer to a skill offer. */
export function decideSkillCommand(id: string, accept: boolean): string {
  return `wenlan team skills decide ${id} ${accept ? "--accept" : "--not-now"}`;
}

/** One file an offer changes: its path, then its text now and after; a file
 *  the offer adds shows only after, one it takes away only now. The text is
 *  shown as written, front matter included, so every change can be seen. */
function SkillOfferChange({ change }: { readonly change: TeamSkillFileChange }) {
  const { t } = useTranslation();
  const side = (label: string, text: string, kind: "before" | "after") => <div className="rules-offer-side" data-side={kind}>
    <p className="rules-offer-label">{label}</p>
    <pre className="rules-offer-text">{text}</pre>
  </div>;
  return <section className="rules-offer-change">
    <h2 className="rules-offer-heading">{change.path}</h2>
    {change.before && side(change.after ? t("rulesSetup.store.teamOffer.now") : t("rulesSetup.store.teamOffer.takenOut"), change.before, "before")}
    {change.after && side(change.before ? t("rulesSetup.store.teamOffer.after") : t("rulesSetup.store.teamOffer.added"), change.after, "after")}
  </section>;
}

/** The parts of a skill offer's tab: the stale reason, Accept and Not now
 *  (sent as the person) and each changed file. `onDecided` gets the
 *  sentence that says what happened; the offer leaves the list when the
 *  owner's shared skills are read again. */
export function useSkillOfferDecision(offer: TeamSkillHostOffer | undefined, onDecided: (text: string) => void): { notes: ReactNode; actions: ReactNode; body: ReactNode } | null {
  const { t } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<{ message: string; accept: boolean } | null>(null);
  if (!offer) return null;
  const who = offer.author_name?.trim();
  const decide = async (accept: boolean) => {
    setBusy(true);
    setRefusal(null);
    try {
      await teamSkillsDecide(offer.id, accept);
    } catch (error) {
      setRefusal({ message: error instanceof Error ? error.message : String(error), accept });
      setBusy(false);
      // An offer that went stale meanwhile shows as such once read again.
      void client.invalidateQueries({ queryKey: TEAM_SKILLS_SHARED_QUERY_KEY });
      return;
    }
    onDecided(t(accept ? "rulesSetup.store.teamSkill.offer.accepted" : "rulesSetup.store.teamSkill.offer.setAside", { name: offer.name }));
    setBusy(false);
    void client.invalidateQueries({ queryKey: TEAM_SKILLS_SHARED_QUERY_KEY });
  };
  const stale = offer.stale === true;
  const staleText = offer.not_shared === true ? t("rulesSetup.store.teamSkill.offer.notShared", { name: offer.name })
    : offer.by_owner === true ? t("rulesSetup.store.teamSkill.offer.staleOwner")
    : who ? t("rulesSetup.store.teamSkill.offer.stale", { name: who }) : t("rulesSetup.store.teamSkill.offer.staleNoName");
  const notes: ReactNode = stale ? <p className="rules-received-line" role="note">{staleText}</p> : null;
  const actions = <>
    {!stale && <Button type="button" variant="primary" size="sm" disabled={busy} onClick={() => void decide(true)}>{t("rulesSetup.store.teamOffer.accept")}</Button>}
    <Button type="button" size="sm" disabled={busy} onClick={() => void decide(false)}>{t("rulesSetup.store.teamOffer.notNow")}</Button>
    {refusal && <div className="find-skills-note" role="alert">
      <p>{t("rulesSetup.store.teamOffer.refused", { message: refusal.message })}</p>
      <CommandText i18nKey="rulesSetup.store.teamReceived.refusedCommand" command={decideSkillCommand(offer.id, refusal.accept)} />
    </div>}
  </>;
  return { notes, actions, body: <>{offer.changes.map((change) => <SkillOfferChange key={change.path} change={change} />)}</> };
}

/** Why a received team skill is not in use here, in plain words. */
function HeldLine({ skill, team }: { readonly skill: TeamRulesReceivedSkill; readonly team: string }) {
  const { t } = useTranslation();
  if (skill.held === "yours_used") return <p className="rules-received-line" role="note">{t("rulesSetup.store.teamSkill.held.yoursUsed", { name: skill.name, team })}</p>;
  if (skill.held === "same_name") return <p className="rules-received-line" role="note">{t("rulesSetup.store.teamSkill.held.sameName", { name: skill.name })}</p>;
  if (skill.held === "folder_unreadable") return <CommandText className="rules-received-line" i18nKey="rulesSetup.store.teamSkill.held.unreadable" command={SYNC_COMMAND} />;
  return null;
}

/** A team skill's tile opened as a tab: read only on a teammate's computer,
 *  with the team's one switch for an Everywhere skill; on the owner's, one
 *  they no longer hold, with Stop sharing. */
export function TeamSkillTabView({ tileKey, onBackToList, onTitle, onGone, frame }: {
  readonly tileKey: string; readonly onBackToList: () => void; readonly onGone?: () => void; readonly onTitle?: (title: string) => void;
  readonly frame: (props: { title: string; chips?: ReactNode; description?: string; notes?: ReactNode; actions?: ReactNode; children: ReactNode }) => ReactNode;
}) {
  const { t, i18n } = useTranslation();
  const receivedTile = tileKey.startsWith(`${TEAM_SKILL_TILE}received:`);
  const offerTile = tileKey.startsWith(`${TEAM_SKILL_TILE}offer:`);
  const sharedName = receivedTile || offerTile ? "" : tileKey.slice(`${TEAM_SKILL_TILE}shared:`.length);
  const read = useReceivedTeamRules(receivedTile);
  const host = useHostTeamSkills(!receivedTile);
  const share = useTeamSkillShare(sharedName, false);
  // What the owner's answer to an offer did: said in the tab, also once the offer has left the list.
  const [decided, setDecided] = useState<string | null>(null);
  const entry = receivedTile
    ? receivedSkillEntries(read.received, t).find((item) => item.key === tileKey)
    : offerTile
    ? offerSkillEntries(host.offers, host.team, t).find((item) => item.key === tileKey)
    : notHeldSkillEntries(host.rows, host.team, t).find((item) => item.key === tileKey);
  const offer = useSkillOfferDecision(entry?.offer, setDecided);
  const settled = receivedTile ? read.settled && !read.failed : host.settled;
  const failed = receivedTile ? read.failed || receivedTeamUnreachable(read.received, tileKey, `${TEAM_SKILL_TILE}received:`, "|") : host.failed;
  const seen = useRef(false);
  if (entry) seen.current = true;
  useEffect(() => { if (!entry && settled && !failed && !seen.current) onGone?.(); }, [entry, settled, failed, onGone]);
  const liveName = entry?.name;
  useEffect(() => { if (liveName) onTitle?.(liveName); }, [liveName]); // eslint-disable-line react-hooks/exhaustive-deps
  const back = <button type="button" className="find-skills-link-button tile-tab-back" onClick={onBackToList}>{t("rulesSetup.tile.backToSkills")}</button>;
  if (!entry && decided) return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    <p className="find-skills-muted" role="status">{decided}</p>{back}
  </DetailReadingFrame></div>;
  if (!entry) return <div className="page-detail tile-tab"><DetailReadingFrame className="page-detail-document">
    {share.notice}
    {failed ? <p className="find-skills-note" role="alert">{t("rulesSetup.skillList.readFailed")}</p>
      : settled ? <><p className="find-skills-muted" role="status">{t("rulesSetup.tile.skillGone")}</p>{back}</>
      : <p className="find-skills-muted" role="status">{t("findSkills.opening")}</p>}
  </DetailReadingFrame></div>;
  const chips = <><span className="skills-tile-tag" data-team>{entry.chip}</span>{entry.tag && <span className="skills-tile-tag">{entry.tag}</span>}</>;
  if (entry.received) {
    const { team, skill, everywhere } = entry.received;
    const teamName = team.team?.trim() || t("rulesSetup.store.teamReceived.theTeam");
    const updated = receivedUpdated(t, i18n.resolvedLanguage, skill.approved_at ?? team.fetched_at);
    return <>{frame({ title: entry.name, description: entry.description,
      chips: <>{chips}{updated && <span className="skills-tile-tag">{updated}</span>}</>,
      notes: <>{read.received && <ReceivedStateLines received={read.received} teams={new Set([team.url])} kind="skills" />}<HeldLine skill={skill} team={teamName} /></>,
      actions: everywhere ? <ReceivedEverywhereSwitch team={team} received={read.received} /> : undefined,
      children: skill.text ? <TileMarkdown text={skillBodyText(skill.text)} name={entry.name} /> : null })}</>;
  }
  if (entry.offer && offer) {
    return <>{frame({ title: entry.name, chips, notes: offer.notes,
      actions: <>{offer.actions}{decided && <div className="rules-share-notice"><p role="status">{decided}</p></div>}</>,
      children: offer.body })}</>;
  }
  return <>{frame({ title: entry.name, chips, notes: share.notes, actions: <>{share.actions}{share.notice}</>, children: null })}{share.dialog}</>;
}
