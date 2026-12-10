// SPDX-License-Identifier: AGPL-3.0-only
// Team skills on the web Skills page (UX-SKILL-SHARE-3), as team rules are
// on the Rules page. On the computer that hosts a team, the owner shares one
// of their own skills from its tab ("Share with team", Everywhere or one team
// Space), stops sharing it, and updates the team's copy after it changed
// outside Wenlan; the tile carries the team chip. On a teammate's computer
// each skill a team shared is a read-only tile after the person's own, with
// the same chip and per-team switch as the team's received rules.
import { useEffect, useState, type ReactNode } from "react";
import { X } from "@phosphor-icons/react";
import type { TFunction } from "i18next";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import {
  TEAM_RULES_EVERYONE, TeamRulesShareError, teamSkillsShare, teamSkillsShared, teamSkillsUnshare,
  type TeamRulesReceived, type TeamRulesReceivedSkill, type TeamRulesReceivedTeam, type TeamSkillsSharedRow,
} from "../../../lib/tauri";
import { confirmAction } from "../../../lib/confirmAction";
import { CommandText } from "../../../web/CommandText";
import { DetailReadingFrame } from "../DetailLayout";
import { useTeamStatus } from "../sharing/team";
import { ReceivedEverywhereSwitch } from "./ReceivedEverywhereSwitch";
import { skillBodyText } from "./RulesNeedYou";
import { ReceivedStateLines, receivedUpdated, useReceivedTeamRules } from "./RulesStoreList";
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
export function useHostTeamSkills(enabled: boolean): { hosting: boolean; team: string | undefined; rows: TeamSkillsSharedRow[] | undefined; spaces: string[]; failed: boolean } {
  const host = useTeamStatus({ enabled });
  const hosting = enabled && Boolean(host.data?.team) && !host.data?.remote;
  const shared = useQuery({ queryKey: TEAM_SKILLS_SHARED_QUERY_KEY, queryFn: teamSkillsShared, enabled: hosting, retry: false });
  return {
    hosting,
    team: hosting ? shared.data?.team?.trim() || host.data?.team?.name?.trim() || undefined : undefined,
    rows: hosting ? shared.data?.skills : undefined,
    spaces: hosting ? [...host.data?.spaces ?? []].sort((a, b) => a.localeCompare(b)) : [],
    failed: hosting && shared.isError && shared.data === undefined,
  };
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

/** The skills a team placed in this computer's AI tools by itself: the tool
 *  scan finds their folders, but they are the team's, not the person's. */
export function deliveredTeamSkillNames(received: TeamRulesReceived | undefined): ReadonlySet<string> {
  const names = new Set<string>();
  for (const team of received?.teams ?? []) {
    if (team.everywhere_off) continue;
    for (const skill of team.skills ?? []) if (skill.place.kind === "everywhere" && !skill.held) names.add(skill.name.toLowerCase());
  }
  return names;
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
  return <li className="skills-list-tile" data-skill={entry.name} data-team data-received={entry.received ? true : undefined}>
    <button type="button" className="skills-tile-button" aria-label={t("rulesSetup.store.teamSkill.open", { name: entry.name, team: entry.chip })} onClick={onOpen}>
      <span className="skills-tile-title" title={entry.name}>{entry.name}</span>
      {entry.description && <span className="skills-tile-description" title={entry.description}>{entry.description}</span>}
      <span className="skills-tile-tags"><span className="skills-tile-tag" data-team>{entry.chip}</span>{entry.tag && <span className="skills-tile-tag">{entry.tag}</span>}</span>
    </button>
  </li>;
}

type Notice = { readonly text: string; readonly refused: boolean; readonly undo?: () => Promise<void> };

/** The owner's share, update and stop for one skill, in its tab. `held`:
 *  the owner holds the skill (one they no longer hold can only be taken back). */
export function useTeamSkillShare(name: string, held: boolean) {
  const { t } = useTranslation();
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
  const shareTo = async (space: string): Promise<Notice> => {
    const answer = await teamSkillsShare(name, space);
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
  const update = (space: string) => run(async () => {
    setNotice(null);
    try { setNotice(await shareTo(space)); } catch (error) { setNotice({ text: teamSkillRefusal(t, error, name, space), refused: true }); void reread(); }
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
  const changed = !!row && held && row.changed_since_shared === true;
  const notes: ReactNode = changed ? <p className="rules-received-line" role="note">{t("rulesSetup.store.teamSkill.changedLine")}</p>
    : row && !held ? <p className="rules-received-line" role="note">{t("rulesSetup.store.teamSkill.notHeldLine")}</p> : null;
  const actions: ReactNode = <>
    {changed && <button type="button" className="find-skills-link-button" disabled={busy} onClick={() => void update(row.space)}>{t("rulesSetup.store.teamSkill.update")}</button>}
    {held && <button type="button" className="find-skills-link-button" disabled={busy} onClick={() => { setNotice(null); setDialog(true); }}>{t("rulesSetup.store.teamShare.action")}</button>}
    {row && <button type="button" className="find-skills-link-button" disabled={busy} onClick={() => void stop(row.space)}>{t("rulesSetup.store.teamShare.stop")}</button>}
  </>;
  const shareDialog: ReactNode = dialog ? <ShareRuleDialog kind="skill" heading={name} team={host.team ?? ""} spaces={host.spaces}
    sharedIn={row && !row.changed_since_shared ? new Set([row.space]) : new Set()}
    differsIn={row?.changed_since_shared ? new Set([row.space]) : new Set()} lockedTo={row?.space}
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
export function TeamSkillTabView({ tileKey, onBackToList, onTitle, frame }: {
  readonly tileKey: string; readonly onBackToList: () => void; readonly onTitle?: (title: string) => void;
  readonly frame: (props: { title: string; chips?: ReactNode; description?: string; notes?: ReactNode; actions?: ReactNode; children: ReactNode }) => ReactNode;
}) {
  const { t, i18n } = useTranslation();
  const receivedTile = tileKey.startsWith(`${TEAM_SKILL_TILE}received:`);
  const sharedName = receivedTile ? "" : tileKey.slice(`${TEAM_SKILL_TILE}shared:`.length);
  const read = useReceivedTeamRules(receivedTile);
  const host = useHostTeamSkills(!receivedTile);
  const share = useTeamSkillShare(sharedName, false);
  const entry = receivedTile
    ? receivedSkillEntries(read.received, t).find((item) => item.key === tileKey)
    : notHeldSkillEntries(host.rows, host.team, t).find((item) => item.key === tileKey);
  const settled = receivedTile ? read.settled && !read.failed : host.rows !== undefined || (!host.hosting && !host.failed);
  const failed = receivedTile ? read.failed : host.failed;
  const liveName = entry?.name;
  useEffect(() => { if (liveName) onTitle?.(liveName); }, [liveName]); // eslint-disable-line react-hooks/exhaustive-deps
  const back = <button type="button" className="find-skills-link-button tile-tab-back" onClick={onBackToList}>{t("rulesSetup.tile.backToSkills")}</button>;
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
      notes: <>{read.received && <ReceivedStateLines received={read.received} teams={new Set([team.url])} />}<HeldLine skill={skill} team={teamName} /></>,
      actions: everywhere ? <ReceivedEverywhereSwitch team={team} received={read.received} /> : undefined,
      children: skill.text ? <TileMarkdown text={skillBodyText(skill.text)} name={entry.name} /> : null })}</>;
  }
  return <>{frame({ title: entry.name, chips, notes: share.notes, actions: <>{share.actions}{share.notice}</>, children: null })}{share.dialog}</>;
}
