// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState, type ReactNode } from "react";
import { X } from "@phosphor-icons/react";
import type { TFunction } from "i18next";
import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { getPersonalRulesOverview, teamRulesProposals, teamRulesReceived, teamRulesShared, teamRulesShare, teamRulesUnshare, TEAM_RULES_EVERYONE, TeamRulesShareError, type AppliedChangeLine, type PersonalRuleOrigin, type PersonalRulesOverview, type Page, type RulesSetupStatus, type TeamRuleGroupChange, type TeamRuleLock, type TeamRulesHostProposal, type TeamRulesReceived, type TeamRulesReceivedTeam, type TeamRulesShared } from "../../../lib/tauri";
import { relativeTime } from "../../../lib/relativeTime";
import { CommandText } from "../../../web/CommandText";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { useScope } from "../team/scope";
import { sameTeamServer, type TeamGroup } from "../team/TeamPage";
import { targetAgentId, targetDisplayName, toolDisplayName } from "./RulesToolsHeader";
import { toolList } from "./rulesSetupText";
import { showRulesAppliedAgain } from "./RulesAppliedLine";
import { howIWorkSpaceName, isHowIWorkPage, parseHowIWorkLines } from "./howIWorkModel";
import { BUSY_RETRY, RULES_OVERVIEW_QUERY_KEY, readHealth } from "./useRulesSetup";
import { ALL_PLACES, inPlace, reachOf, ToolFilterChips, type WhereFilter } from "./ToolFilterChips";
import { matchesQuery, firstWordAt, TileSearch, wordsIn } from "./TileSearch";
import { WhereChip, type Where } from "./WhereChip";
import { ToolMarks } from "./ToolMarks";
import { useTileListState } from "./tileListMemory";
import "./findSkills.css";
import { RulesReadState } from "./RulesReadState";
import { useTeamMemberships, useTeamStatus } from "../sharing/team";
import { confirmAction } from "../../../lib/confirmAction";
import { ShareRuleDialog, staleShareRefusal, teamPlace, teamShareRefusal } from "./ShareRuleDialog";
import "./rulesSetup.css";


export interface RuleGroup { readonly heading: string | null; readonly body: string; readonly rules: number }

const fenceMarker = (line: string) => /^\s*(`{3,}|~{3,})/.exec(line)?.[1];

/** A line a reader sees, and the lines of the text as written it is made of. */
type VisibleLine = { readonly text: string; readonly from: number; readonly to: number };

const rawLines = (text: string) => text.replace(/\r\n?/g, "\n").split("\n");

/** The lines a reader sees, as `rulesync_team::visible_lines` reads them. As
 *  in Markdown a code block wins: its lines stay whole, a `<!--` in them
 *  included. Outside one, comments are taken out, and the text on either
 *  side of a comment across lines reads as one line. */
function visibleLines(text: string): VisibleLine[] {
  const out: VisibleLine[] = [];
  let fence: string | undefined;
  let open = false;
  let joining: { text: string; from: number } | null = null;
  for (const [at, line] of rawLines(text).entries()) {
    if (fence) {
      const marker = fenceMarker(line);
      if (marker && marker[0] === fence[0] && marker.length >= fence.length) fence = undefined;
      out.push({ text: line, from: at, to: at });
      continue;
    }
    let kept: string = joining?.text ?? "";
    const from: number = joining?.from ?? at;
    joining = null;
    let rest = line;
    for (;;) {
      if (open) {
        const end = rest.indexOf("-->");
        if (end < 0) { rest = ""; break; }
        rest = rest.slice(end + 3);
        open = false;
      }
      const start = rest.indexOf("<!--");
      if (start < 0) break;
      kept += rest.slice(0, start);
      rest = rest.slice(start + 4);
      open = true;
    }
    kept += rest;
    if (open) { joining = { text: kept, from }; continue; }
    fence = fenceMarker(kept);
    out.push({ text: kept, from, to: at });
  }
  if (joining !== null) out.push({ ...joining, to: rawLines(text).length - 1 });
  return out;
}

/** Every group of rule text, split at its `##` headings as
 *  `rulesync_team` splits it, one with no text under it included. Generated
 *  comments and the file's own `#` title are not rules, so they are left out. */
function splitGroups(text: string): (RuleGroup & { readonly from: number; readonly end: number })[] {
  const lines = visibleLines(text);
  // `from` is the first line as written after the heading, or the heading line itself when it is
  // written with more than its heading (a comment on it); `end` the line the next heading starts at.
  const groups: { heading: string | null; lines: string[]; rules: number; from: number; end: number }[] = [{ heading: null, lines: [], rules: 0, from: 0, end: rawLines(text).length }];
  let fence: string | null = null;
  for (const { text: line, from, to } of lines) {
    const current = groups[groups.length - 1];
    // Inside a fenced code block every line is text: no headings, no rules.
    const marker = fenceMarker(line);
    if (fence) {
      if (marker && marker[0] === fence[0] && marker.length >= fence.length) fence = null;
      current.lines.push(line);
      continue;
    }
    if (marker) { fence = marker; current.lines.push(line); continue; }
    if (/^#\s/.test(line)) continue;
    const heading = /^##\s+(.*)$/.exec(line);
    if (heading) {
      const plain = rawLines(text).slice(from, to + 1).join("\n") === line;
      current.end = from; groups.push({ heading: heading[1].trim(), lines: [], rules: 0, from: plain ? to + 1 : from, end: rawLines(text).length }); continue;
    }
    current.lines.push(line);
    // A rule is a list item: "-", "*" or "+" bullets, or numbered "1." / "1)".
    if (/^\s*(?:[-*+]|\d+[.)])\s+\S/.test(line)) current.rules += 1;
  }
  return groups.map(({ lines: body, ...group }) => ({ ...group, body: body.join("\n").trim() }));
}

/** The groups of rule text as written: one per `##` heading that has text,
 *  each with only its own text, exactly as the team server reads them
 *  (`rulesync_team::rule_groups`). A team's Rules, and anything compared
 *  with or sent to them, go by these: a heading is never joined to its
 *  neighbour there. */
export function originalRuleGroups(text: string): RuleGroup[] {
  return splitGroups(text).filter((group) => group.body.length > 0).map(({ heading, body, rules }) => ({ heading, body, rules }));
}

/** Everything under `heading` up to the next `##` heading, exactly as
 *  written, `#` lines and comments included: the whole text a lock on that
 *  rule covers and teammates receive, as the team server cuts it
 *  (`rulesync_team::locked_spans`). A heading line that carries a comment
 *  is locked and delivered with it, so that line leads the text. Undefined when no one rule has that
 *  heading: with two of them the team server locks neither. */
export function lockedText(text: string, heading: string | null): string | undefined {
  const under = heading === null ? [] : splitGroups(text).filter((group) => group.heading === heading && group.body.length > 0);
  return under.length === 1 ? rawLines(text).slice(under[0].from, under[0].end).join("\n").trim() : undefined;
}

/** The groups the person's own rules show as tiles: the groups as written,
 *  with a bare label joined to its neighbour. Only for showing the person's
 *  own rules; never for a team's. */
export function ruleGroups(text: string): RuleGroup[] {
  const filled = originalRuleGroups(text);
  // A bare label ("PR proof") is no tile: it joins the group after it, or the one before it
  // when it is last; a text of nothing else keeps its groups as they are.
  const merged: RuleGroup[] = [];
  let carried = "";
  for (const group of filled) {
    if (isBareLabel(group)) { carried += `${carried ? "\n\n" : ""}${group.heading ? `### ${group.heading}\n\n` : ""}${group.body}`; continue; }
    merged.push(carried ? { ...group, body: `${carried}\n\n${group.body}` } : group);
    carried = "";
  }
  if (carried && merged.length > 0) merged[merged.length - 1] = { ...merged[merged.length - 1], body: `${merged[merged.length - 1].body}\n\n${carried}` };
  // A text that is nothing but short lines still shows: a one-line rule ("Use pnpm") is never lost.
  return merged.length > 0 ? merged : filled;
}

/** The person's own shared rules as tiles. On the computer that hosts a
 *  team (`unmerged`) each heading is its own tile, so what is shared, and
 *  compared with the team's Rules, is exactly that heading's text. A bare
 *  label among other groups adds no rule there, as when it is joined, so
 *  every count agrees with `storeRuleCount`. */
function ownSharedGroups(text: string, unmerged: boolean): { groups: RuleGroup[]; keys: string[]; counts: number[] } {
  if (!unmerged) {
    const groups = ruleGroups(text);
    return { groups, keys: sharedRuleKeys(groups), counts: groups.map((group) => group.rules || 1) };
  }
  const groups = originalRuleGroups(text);
  const labelsOnly = groups.every(isBareLabel);
  return { groups, keys: sharedRuleKeys(groups, "shared-o:"), counts: groups.map((group) => !labelsOnly && isBareLabel(group) ? 0 : group.rules || 1) };
}

/** A group with no rule whose whole text is one short line of a few words, with
 *  no sentence in it: a label, not something to read. */
function isBareLabel(group: RuleGroup): boolean {
  if (group.rules > 0 || group.body.includes("\n") || /^\s*(?:`{3,}|~{3,})/.test(group.body)) return false;
  // Chinese and Japanese have no spaces between words: there a label is a few characters.
  if (/[\u3040-\u30ff\u3400-\u9fff\uf900-\ufaff]/u.test(group.body)) return group.body.length <= 8 && !/[。！？：]$/.test(group.body);
  return group.body.split(/\s+/).length <= 4 && group.body.length <= 32 && !/[.!?:。！？：]$/.test(group.body);
}

/** Read-only view of the rules every tool gets and each tool's own lines.
 *  Changing a rule stays a plan the person applies in To review.
 *  `onHostedSide`: a team rule's tab on the side of the team this computer
 *  hosts reads them too, to tell whether the rule is the owner's. */
export function useRulesOverview(enabled = true, onHostedSide = false) {
  const shown = useRulesStoreShown();
  return useQuery<PersonalRulesOverview>({
    queryKey: RULES_OVERVIEW_QUERY_KEY,
    queryFn: getPersonalRulesOverview,
    staleTime: 30_000,
    ...BUSY_RETRY,
    enabled: enabled && (shown || onHostedSide),
  });
}

/** Whether this computer's personal rules can show here at all: the Review
 *  fixture, the example wiki and a team's library have none to show. */
/** Whether the Rules page lists the person's rules (and the team's Rules
 *  this computer hosts): a rules setup is read, and its saved rules can be
 *  read. The list and a rule's tab both go by it. */
export function rulesStoreReadable(setup: RulesSetupStatus | undefined): boolean {
  return !!setup && !setup.notice_codes?.some((notice) => notice.code === "saved_rules_unreadable");
}

export function useRulesStoreShown(): boolean {
  const example = useExampleWikiActive();
  const { team } = useScope();
  return !__WENLAN_REVIEW__ && !example && !team;
}

/** The team whose side the window shows: its Rules page lists that team's
 *  rules, which need no tool setup here. Null on Private. */
export function useTeamRulesSide(): TeamGroup | null {
  const example = useExampleWikiActive();
  const { team } = useScope();
  return !__WENLAN_REVIEW__ && !example ? team : null;
}

/** The team Rules a window shows: with the store, those of every team here; on
 *  a team's side, that team's alone, from this computer when it hosts the
 *  team, else from what the team's server sent. */
export function useShownTeamRules(showStore: boolean, side: TeamGroup | null) {
  const host = useHostTeamRulesState(showStore || side !== null);
  const read = useReceivedTeamRules(showStore || side !== null);
  const team = side && !side.hosted ? undefined : host.team;
  const offers = !side ? host.offers
    // An offer on a team hosted elsewhere names its team; one on the team hosted here does not.
    : host.offers?.filter((offer) => side.hosted ? !offer.team : !!offer.team && offer.team.trim() === side.team?.name?.trim());
  const received = side && read.received
    ? { ...read.received, teams: read.received.teams.filter((item) => !!side.host && sameTeamServer(item.url, side.host)) } : read.received;
  const holds = teamHasRules(team) || receivedHasRules(received) || (offers?.length ?? 0) > 0;
  const failed = !holds && (side?.hosted ? host.failed || host.unread : read.failed);
  const answered = (side?.hosted ? host.settled : read.settled) && host.offersSettled;
  return {
    team, offers, received, holds, failed, syncOff: failed && !!side?.hosted && host.syncOff,
    loading: !holds && !failed && !answered,
    // Known to have none: an offers list that could not be read may still hold one.
    none: !holds && !failed && answered && !host.offersFailed,
    retry: side?.hosted ? host.retry : read.retry,
  };
}

/** A shared rule tile is known by its heading, so it keeps its key when
 *  groups above it come or go; one without a heading, or a repeated one,
 *  by its place. */
function sharedRuleKeys(groups: readonly RuleGroup[], byPlace = "shared-i:"): string[] {
  const seen = new Set<string>();
  return groups.map((group, index) => {
    const key = group.heading && !seen.has(group.heading) ? `shared-h:${group.heading}` : `${byPlace}${index}`;
    if (group.heading) seen.add(group.heading);
    return key;
  });
}

/** A rule's text as two pages are compared: line ends and spaces at the
 *  ends of lines aside. */
function ruleText(body: string): string {
  return body.split("\n").map((line) => line.trimEnd()).join("\n").trim();
}

/** Where on the team's Rules this rule already is: a group with the same
 *  heading and the same text. A group with the heading but other text is
 *  another rule, so it is not counted. */
export function teamSharedPlaces(shared: TeamRulesShared | undefined, group: Pick<RuleGroup, "heading" | "body">): ReadonlySet<string> {
  const places = new Set<string>();
  if (!group.heading) return places;
  const text = ruleText(group.body);
  for (const scope of shared?.scopes ?? []) {
    if (originalRuleGroups(scope.markdown).some((there) => there.heading === group.heading && ruleText(there.body) === text)) places.add(scope.space);
  }
  return places;
}

/** The team's Rules this computer hosts, and whether that is known yet:
 *  `settled` once the team's status (and, when hosting, its Rules) has
 *  answered; `failed` when the Rules could not be read. */
function useHostTeamRulesState(showStore: boolean): { team: TeamRulesShared | undefined; hosting: boolean; settled: boolean; failed: boolean; syncOff: boolean; noTeam: boolean; retry: () => void;
  offers: TeamRulesHostProposal[] | undefined; offersSettled: boolean; offersFailed: boolean; unread: boolean; offersUnread: boolean } {
  const host = useTeamStatus({ enabled: showStore });
  // Only the computer that hosts the team keeps its Rules pages; a team
  // managed on a server elsewhere shares from there.
  const hosting = Boolean(host.data?.team) && !host.data?.remote;
  const shared = useQuery({ queryKey: TEAM_RULES_SHARED_QUERY_KEY, queryFn: teamRulesShared, enabled: showStore && hosting, retry: false });
  // The owner of a team hosted elsewhere, or an admin, decides offers from
  // here too (UX-RULE-SHARE-7); the team server checks again on each call.
  const memberships = useTeamMemberships({ enabled: showStore });
  const decides = (memberships.data ?? []).some((membership) => membership.owner === true || membership.admin === true);
  const reviews = hosting || decides;
  // The changes teammates offer to those Rules (UX-RULE-SHARE-4), read as the person.
  const offers = useQuery({ queryKey: TEAM_RULES_OFFERS_QUERY_KEY, queryFn: teamRulesProposals, enabled: showStore && reviews, retry: false });
  const statusSettled = host.isSuccess || host.isError;
  const membershipsSettled = memberships.isSuccess || memberships.isError;
  return {
    offers: showStore && reviews ? offers.data : undefined,
    offersSettled: !showStore || (statusSettled && membershipsSettled && (!reviews || offers.data !== undefined || offers.isError)),
    offersFailed: showStore && reviews && offers.isError && offers.data === undefined,
    team: showStore && hosting ? shared.data : undefined,
    hosting: showStore && hosting,
    settled: !showStore || (statusSettled && (!hosting || shared.data !== undefined || shared.isError)),
    failed: showStore && hosting && shared.isError && shared.data === undefined,
    // The daemon refused because tool sync is off: trying again can't help.
    syncOff: shared.error instanceof TeamRulesShareError && shared.error.code === "sync_off",
    retry: () => void (host.isError ? host.refetch() : shared.refetch()),
    // The status has answered (now or earlier) and no team is hosted here.
    noTeam: statusSettled && !hosting,
    // The team's status, or who decides its offers, could not be read: nothing missing here is known to be gone.
    unread: showStore && host.isError && host.data === undefined,
    offersUnread: showStore && !hosting && ((host.isError && host.data === undefined) || (memberships.isError && memberships.data === undefined)),
  };
}

/** True when the team's Rules shown hold at least one rule tile. */
export function teamHasRules(shared: TeamRulesShared | undefined): boolean {
  return (shared?.scopes ?? []).some((scope) => originalRuleGroups(scope.markdown).length > 0);
}

/** A team rule tile is known by its page and heading, like a shared one. */
function teamRuleKeys(space: string, groups: readonly RuleGroup[]): string[] {
  return sharedRuleKeys(groups).map((key) => `team-${space}-${key.slice("shared-".length)}`);
}

export const TEAM_RULES_SHARED_QUERY_KEY = ["team-rules-shared"] as const;
export const TEAM_RULES_RECEIVED_QUERY_KEY = ["team-rules-received"] as const;
export const TEAM_RULES_OFFERS_QUERY_KEY = ["team-rules-offers"] as const;

/** The team Rules this computer received from the teams it is on, read only
 *  while the store shows. A computer on no team answers with none. */
export function useReceivedTeamRules(showStore: boolean): { received: TeamRulesReceived | undefined; settled: boolean; failed: boolean; retry: () => void } {
  const query = useQuery({ queryKey: TEAM_RULES_RECEIVED_QUERY_KEY, queryFn: teamRulesReceived, enabled: showStore, retry: false, staleTime: 30_000,
    refetchInterval: (q) => receivedRecheckMs(q.state.data) });
  return {
    received: showStore ? query.data ?? undefined : undefined,
    settled: !showStore || query.data !== undefined || query.isError,
    failed: showStore && query.isError && query.data === undefined,
    retry: () => void query.refetch(),
  };
}

/** How soon to read the received teams again: while a team is not asked yet
 *  or not reached, Wenlan keeps trying in the background, so the screen reads
 *  again until it has an answer. A link that ended waits for a new one. */
export const RECEIVED_RECHECK_MS = 15_000;
export function receivedRecheckMs(received: TeamRulesReceived | undefined): number | false {
  return received?.teams.some((team) => !team.link_ended && (team.not_asked || !team.reachable)) ? RECEIVED_RECHECK_MS : false;
}

/** The team server this tile's address names (`prefix` up to the address) has
 *  not answered: its tile missing here is not known to be gone. */
export function receivedTeamUnreachable(received: TeamRulesReceived | undefined, tileKey: string, prefix: string, after: string): boolean {
  return (received?.teams ?? []).some((team) => !team.reachable && tileKey.startsWith(`${prefix}${team.url}${after}`));
}

/** True when the received team Rules hold at least one rule tile. */
export function receivedHasRules(received: TeamRulesReceived | undefined): boolean {
  return (received?.teams ?? []).some((team) => team.scopes.some((scope) => originalRuleGroups(scope.markdown).length > 0));
}

/** "Last updated 3d ago" from a time the daemon sent; nothing when it is
 *  missing or cannot be read, never "NaNd ago". */
export function receivedUpdated(t: TFunction, language: string | undefined, at: string | null | undefined): string | undefined {
  const when = receivedWhen(t, language, at);
  return when ? t("rulesSetup.store.teamReceived.updated", { when }) : undefined;
}

/** "3d ago" from a time the daemon sent; nothing when it cannot be read. */
export function receivedWhen(t: TFunction, language: string | undefined, at: string | null | undefined): string | undefined {
  if (!at) return undefined;
  const ms = Date.parse(at);
  if (!Number.isFinite(ms)) return undefined;
  return relativeTime(ms / 1000, t, language ?? "en");
}

/** Another received team has the same name (the daemon matches names
 *  without case): then only the team's address names it to the switch. */
export function receivedNameClashes(received: TeamRulesReceived | undefined, team: TeamRulesReceivedTeam): boolean {
  const name = team.team?.trim().toLowerCase();
  return !!name && (received?.teams ?? []).some((other) => other.url !== team.url && other.team?.trim().toLowerCase() === name);
}

/** The terminal command that turns tool sync on (`wenlan rules on`). */
export const TOOL_SYNC_ON_COMMAND = "wenlan rules on";

/** The plain lines over received team rules (UX-RULE-SHARE-3), or over
 *  received team skills on the Skills page (`kind="skills"`,
 *  UX-SKILL-SHARE-3): tool sync is off, with the command that turns it on as
 *  text (nothing here turns it on), and each team whose server could not be
 *  reached, with how old what it sent is. `teams` names the teams (by
 *  address) whose tiles show. */
export function ReceivedStateLines({ received, teams, kind = "rules" }: { readonly received: TeamRulesReceived; readonly teams: ReadonlySet<string>; readonly kind?: "rules" | "skills" }) {
  const { t, i18n } = useTranslation();
  const unreachable = received.teams.filter((team) => teams.has(team.url) && !team.reachable);
  const words = kind === "skills" ? "rulesSetup.store.teamSkill" : "rulesSetup.store.teamReceived";
  return <>
    {received.tool_sync_off && <CommandText className="rules-received-line" i18nKey={`${words}.syncOff`} command={TOOL_SYNC_ON_COMMAND} />}
    {unreachable.map((team) => {
      const name = team.team?.trim() || t("rulesSetup.store.teamReceived.theTeam");
      const when = receivedWhen(t, i18n.resolvedLanguage, team.fetched_at);
      return <p key={team.url} className="rules-received-line">{when
        ? t(`${words}.unreachable`, { team: name, when })
        : t(`${words}.unreachableNoTime`, { team: name })}</p>;
    })}
  </>;
}

/** The tiles the team Rules this computer received make: one per heading
 *  as written (never joined to its neighbour), with its own text and lock,
 *  the team chip saying where it applies, and tags only where true.
 *  "Last updated" is said in the tab only, so a tile carries at most two tags. */
export function receivedRuleEntries(received: TeamRulesReceived, t: TFunction): RuleTile[] {
  const entries: RuleTile[] = [];
  for (const team of received.teams) {
    for (const scope of team.scopes) {
      const everywhere = scope.place.kind === "everywhere";
      const space = scope.place.kind === "project" ? scope.place.space : "";
      const name = team.team?.trim();
      const chip = everywhere
        ? name ? t("rulesSetup.store.teamReceived.chipEverywhere", { team: name }) : t("rulesSetup.store.teamReceived.chipEverywhereNoName")
        : name ? t("rulesSetup.store.teamReceived.chipSpace", { team: name, space }) : t("rulesSetup.store.teamReceived.chipSpaceNoName", { space });
      const groups = originalRuleGroups(scope.markdown);
      const keys = sharedRuleKeys(groups).map((key) => `received-${team.url}-${everywhere ? TEAM_RULES_EVERYONE : `p:${space}`}-${key.slice("shared-".length)}`);
      for (const [index, group] of groups.entries()) {
        // A locked rule stays on with the switch off: its tag says locked
        // and why, in place of "Off" (UX-RULE-SHARE-9). One tag at most: a
        // project rule with no copy of its repository here says that, and
        // its tab says it is locked.
        const lock = group.heading === null ? undefined : scope.locked?.find((item) => item.heading === group.heading);
        // A lock that does not hold, as the team's owner or an admin receives it.
        const lockInactive = group.heading === null || lock ? undefined : scope.inactive?.find((item) => item.heading === group.heading);
        const tags: string[] = [];
        if (scope.place.kind === "project" && scope.place.repository === "not_here") tags.push(t("rulesSetup.store.teamReceived.noRepository"));
        else if (lock) tags.push(lockedTag(t, lock));
        else if (lockInactive) tags.push(t("rulesSetup.store.teamLock.inactiveTag"));
        else if (everywhere && team.everywhere_off) tags.push(t("rulesSetup.store.teamReceived.off"));
        entries.push({ key: keys[index], title: group.heading ?? t("rulesSetup.store.general"), body: group.body,
          where: undefined, tag: chip, moreTags: tags, tools: [], rules: group.rules, received: { team, everywhere, space: everywhere ? TEAM_RULES_EVERYONE : space, heading: group.heading, revision: scope.revision, updatedAt: scope.approved_at ?? team.fetched_at, lock, lockInactive }, lockText: lockedText(scope.markdown, group.heading) });
      }
    }
  }
  return entries;
}

/** The rule tiles the shared store makes, by key, each with its heading
 *  (null for the general group), so Recent can tell whether a rule it lists
 *  is still there and name it in the current language. */
export function storeRuleTiles(overview: PersonalRulesOverview | undefined): ReadonlyMap<string, string | null> {
  const tiles = new Map<string, string | null>();
  if (!overview) return tiles;
  const shared = ruleGroups(overview.shared);
  sharedRuleKeys(shared).forEach((key, index) => tiles.set(key, shared[index].heading));
  // On a team's host each heading is its own tile; those are rules that are there too.
  const written = ownSharedGroups(overview.shared, true);
  written.keys.forEach((key, index) => { if (!tiles.has(key)) tiles.set(key, written.groups[index].heading); });
  for (const tool of overview.tools) if (ruleGroups(tool.text).length > 0) tiles.set(`tool-${tool.tool}`, toolDisplayName(tool.tool));
  for (const item of overview.read_when_needed ?? []) tiles.set(`read-${item.name}`, item.when);
  return tiles;
}

/** How many rules the shared store hands out, counting each tool's own lines. */
export function storeRuleCount(overview: PersonalRulesOverview | undefined): number {
  if (!overview) return 0;
  return ruleGroups(overview.shared).reduce((sum, group) => sum + (group.rules || 1), 0)
    + overview.tools.reduce((sum, tool) => sum + toolRuleCount(tool.text), 0) + (overview.read_when_needed?.length ?? 0);
}

/** The rules in a tool's own text. A tool-only rule is often one plain
 *  sentence, not a list item: a group with no list item is one rule, so the
 *  tile and every total count it. */
export function toolRuleCount(text: string): number {
  return ruleGroups(text).reduce((sum, group) => sum + (group.rules || 1), 0);
}

/** True once the overview has loaded and holds at least one readable rule. */
export function overviewHasRules(overview: PersonalRulesOverview | undefined): boolean {
  if (!overview) return false;
  if (overview.read_when_needed?.length) return true;
  return ruleGroups(overview.shared).length > 0 || overview.tools.some((tool) => ruleGroups(tool.text).length > 0);
}

/** Page links written as [[target]] or [[target|label]] read as their words. */
export function plainWikiLinks(text: string): string {
  return text.replace(/\[\[([^\]|]+)(?:\|([^\]]+))?\]\]/g, (_, target: string, label?: string) => (label ?? target).trim());
}

/** A list item, heading, quote or table row, which starts a line of its own. */
const LINE_START = /^\s*(?:[-*+]|\d+[.)]|#{1,6}|>|\|)\s/;

/** A short, path-free plain-text excerpt for a tile: the first rule, or with a
 *  search the one that holds the most of its words. */
export function rulePreview(text: string, query = ""): string {
  return shownRule(rulesIn(text, query), query);
}

/** The text's first rule, then with a search every line that starts one. */
function rulesIn(text: string, query: string): string[] {
  const lines = text.replace(/<!--[\s\S]*?(?:-->|$)/g, "").split(/\r?\n/);
  const prose: string[] = [];
  let fence: string | null = null;
  for (const line of lines) {
    const marker = /^\s*(`{3,}|~{3,})/.exec(line)?.[1];
    if (fence) {
      if (marker && marker[0] === fence[0] && marker.length >= fence.length) fence = null;
      continue;
    }
    if (marker) { fence = marker; continue; }
    prose.push(line);
  }
  let start = prose.findIndex((item) => /^\s*(?:[-*+]|\d+[.)])\s+\S/.test(item));
  if (start < 0) start = prose.findIndex((item) => item.trim());
  if (start < 0) return [];
  const starts = query.trim() ? prose.flatMap((line, at) => line.trim() && (at === 0 || !prose[at - 1].trim() || LINE_START.test(line)) ? [at] : []) : [];
  return [start, ...starts].map((at) => ruleAt(prose, at));
}

/** The first of these rules that holds the most of the searched words. A word
 *  only in a path, which a tile leaves out, still finds its rule. */
function shownRule(rules: readonly string[], query: string): string {
  let shown = plainRule(rules[0] ?? "");
  if (!query.trim()) return shown;
  let most = -1;
  for (const rule of rules) {
    const plain = plainRule(rule);
    const held = wordsIn(query, plain) + wordsIn(query, rule);
    if (held > most && plain) { shown = plain; most = held; }
  }
  return fromTheWord(query, shown);
}

/** A tile shows only the start of a long rule, so one whose searched word
 *  comes later starts a little before it. */
function fromTheWord(query: string, rule: string): string {
  const at = firstWordAt(query, rule);
  // A Chinese or Japanese letter is as wide as two others.
  const wide = (text: string) => text.length + (text.match(/[\u3000-\u9fff\uf900-\uff60]/gu)?.length ?? 0);
  if (at < 0 || wide(rule.slice(0, at)) < 60) return rule;
  const space = rule.lastIndexOf(" ", at - 30);
  return `…${rule.slice(space >= 0 && space > at - 60 ? space + 1 : at - 12)}`;
}

/** The rule that starts on this line: a hard-wrapped one goes on until a blank line or the next item. */
function ruleAt(prose: readonly string[], start: number): string {
  let line = prose[start];
  for (let next = start + 1; next < prose.length; next++) {
    if (!prose[next].trim() || LINE_START.test(prose[next])) break;
    line += ` ${prose[next].trim()}`;
  }
  return line;
}

function plainRule(line: string): string {
  return plainWikiLinks(line).replace(/!?\[([^\]]*)\]\([^)]*\)/g, (_, label: string) => /[\\/]/.test(label) ? "" : label)
    .replace(/!?\[([^\]]+)\]\[[^\]]*\]/g, "$1")
    .replace(/<(?:(?:https?:\/\/|mailto:)[^>]*|[^>\s]+@[^>\s]+)>/gi, "")
    .replace(/<\/?[A-Za-z][^>]*>/g, "")
    .replace(/\b(?:https?:\/\/|www\.)[^\s<>]+/gi, "")
    .replace(/`([^`]*)`/g, (_, code: string) => /[\\/]/.test(code) ? "" : code)
    .replace(/(?:[A-Za-z]:|~|\.{1,2})?[\\/][^\s)\]]+|\b[^\s/\\]+(?:[\\/][^\s/\\]+)+/g, "")
    .replace(/^\s*(?:#{1,6}\s+|[-*+]\s+|\d+[.)]\s+)/, "")
    .replace(/^\[[ xX]\]\s*/, "")
    .replace(/^\s*(?:>\s*)+/, "")
    .replace(/\s*\|\s*/g, " ")
    // Emphasis marks go; underscores inside names like spawn_agent stay.
    .replace(/(\*\*|__|~~)(\S(?:.*?\S)?)\1/g, "$2")
    .replace(/(^|[^\w*])[*_](\S(?:.*?\S)?)[*_](?![\w*])/g, "$1$2")
    .replace(/[*`]/g, "").replace(/\s+/g, " ").trim();
}

/** A tile's excerpt for a page: a How I work page reads as its first rule, without the
 *  stored line's tag, its "Source" tail or its hidden marker. */
export function pageRulePreview(page: Pick<Page, "id" | "title" | "content">, firstRule?: string, query = ""): string {
  const rules = isHowIWorkPage(page) ? parseHowIWorkLines(page.content ?? "", page).map((line) => line.text) : [];
  const all = rules.length ? rules.flatMap((rule) => rulesIn(rule, "")) : rulesIn(page.content ?? "", query);
  return shownRule(firstRule === undefined ? all : [...rulesIn(firstRule, ""), ...all], query);
}


const LIST_ITEM = /^\s*(?:[-*+]|\d+[.)])\s+\S/;

/** The rules of a body of rule text: its list items, as words. */
function listItemTexts(body: string): string[] {
  return body.split("\n").filter((line) => LIST_ITEM.test(line)).map((line) => line.replace(/^\s*(?:[-*+]|\d+[.)])\s+/, "").trim());
}

/** Every rule the shared store hands out to every tool, as the
 *  daemon compares them. A rule of a Space's page that is already one of these
 *  is shown once, in the store's tile (UX-SKILL-55). */
export function storeRuleKeys(overview: PersonalRulesOverview | undefined): ReadonlySet<string> {
  const keys = new Set<string>();
  if (!overview) return keys;
  // Only the shared text: a rule one tool holds in its own text is not what every tool gets,
  // so a Space's rule that matches it is still the Space's own.
  for (const group of ruleGroups(overview.shared)) for (const rule of listItemTexts(group.body)) keys.add(normalizedRule(rule));
  return keys;
}

/** The rules a rules page shows as its own, and how many that is. A Space's
 *  page lists its managed lines; any other page its list items. A Space's rule
 *  the store already has (a rule for Every Space is in General) is left out
 *  here, so each rule is shown and counted once. A page with no list item and
 *  no Space is one prose rule; an empty page has none. */
export function pageRules(page: Pick<Page, "id" | "title" | "content" | "space">, store: ReadonlySet<string>): { rules: string[]; count: number } {
  const content = page.content ?? "";
  const howIWork = isHowIWorkPage(page);
  const own = howIWork ? parseHowIWorkLines(content, page).map((line) => line.text) : listItemTexts(content);
  const seen = new Set<string>();
  const unique = own.filter((text) => { const key = normalizedRule(text); if (!key || seen.has(key)) return false; seen.add(key); return true; });
  const spaceRules = howIWork && !!howIWorkSpaceName(page);
  const rules = spaceRules ? unique.filter((text) => !store.has(normalizedRule(text))) : unique;
  const prose = unique.length === 0 && !spaceRules && content.trim().length > 0;
  return { rules, count: prose ? 1 : rules.length };
}

/** The one number every count of the Rules page agrees on: the rules every
 *  tool gets, each tool's own, the read-when-needed ones, and each rules
 *  page's own rules, each rule once. The header and the chips
 *  count rules, never tiles. */
export function rulesTotal(overview: PersonalRulesOverview | undefined, pages: readonly Pick<Page, "id" | "title" | "content" | "space">[]): number {
  const store = storeRuleKeys(overview);
  return storeRuleCount(overview) + pages.reduce((sum, page) => sum + pageRules(page, store).count, 0);
}

/** A rule as the daemon compares it: case, spacing and punctuation aside. */
export function normalizedRule(text: string): string {
  return text.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "");
}

/** The rules Wenlan took out of the tools and has not put back, by their
 *  normalized words. */
export function takenOutRules(applied: readonly AppliedChangeLine[] | undefined): ReadonlySet<string> {
  const set = new Set<string>();
  for (const change of applied ?? []) {
    if (change.kind !== "taken_out" || change.waiting) continue;
    for (const text of change.texts ?? []) set.add(normalizedRule(text));
  }
  return set;
}

/** How many of a tile's rules Wenlan took out of the tools, and how many it
 *  holds. A rules page reads as its managed lines, any other body as its
 *  list items. */
function takenOutCount(body: string, taken: ReadonlySet<string>, page?: Page): { out: number; total: number } {
  if (!taken.size) return { out: 0, total: 0 };
  const managed = page && isHowIWorkPage(page) ? parseHowIWorkLines(body, page).map((line) => line.text) : [];
  const rules = (managed.length ? managed : body.split("\n").filter((line) => /^\s*(?:[-*+]|\d+[.)])\s+\S/.test(line))
    .map((line) => line.replace(/^\s*(?:[-*+]|\d+[.)])\s+/, ""))).map(normalizedRule);
  return { out: rules.filter((rule) => taken.has(rule)).length, total: rules.length };
}

export type RuleTile = { key: string;
  /** Who set the person's own rules in this tile: its newest known line. */
  origin?: PersonalRuleOrigin; notSent?: boolean; notSentCount?: number; title: string; body: string; where: Where | undefined; tag: string | null; tools: string[] | null; toolIds?: string[]; rules?: number; firstRule?: string; page?: Page; waitingReviewKey?: string; waitingSpaceId?: string;
  /** A group of the person's own rules that may be shared with the team. */
  shareHeading?: string;
  /** Where on the team's Rules this person's group already is. */
  sharedIn?: ReadonlySet<string>;
  /** A group on the team's Rules this computer hosts: the page it is on. */
  teamSpace?: string;
  /** The version of that page the tile was read from. */
  teamHead?: string | null;
  /** That team group is locked (UX-RULE-SHARE-8): why, who and when. */
  teamLock?: TeamRuleLock;
  /** A lock the team keeps on that group that does not hold: teammates
   *  receive the rule as an ordinary one. It can still be unlocked. */
  teamLockInactive?: TeamRuleLock;
  /** When each copy was set, for a group the team's list of locks holds
   *  more than once: unlocking here takes every copy off. */
  teamLockCopies?: readonly string[];
  /** Everything a lock on this team group covers, as written: its text
   *  with the `#` lines and comments the tile leaves out. Unset when the
   *  heading stands on more than one rule, so none of them can be locked. */
  lockText?: string;
  /** That team group is one of the owner's own rules, heading and text:
   *  the owner's text; null when it is not theirs; unset while their own
   *  rules are not read. */
  ownRule?: string | null;
  /** A rule on a team's Rules this computer received (a teammate's
   *  computer): read only, the team's own. */
  received?: ReceivedTile;
  /** A change a teammate offers to the team's Rules this computer hosts:
   *  the owner accepts it or sets it aside from its tab. */
  offer?: TeamRulesHostProposal;
  /** More tags after the tile's own: only what is true of it here. */
  moreTags?: readonly string[] };

/** What a received team rule's tile knows of its team and place. */
export type ReceivedTile = { readonly team: TeamRulesReceivedTeam; readonly everywhere: boolean;
  /** The page it is on as a lock names it: `everyone`, or the team Space's name. */
  readonly space: string;
  /** The group's `##` heading; null for the text before the first one. */
  readonly heading: string | null;
  /** The page's approved version received: the owner or an admin locks on it. */
  readonly revision?: string | null;
  /** When the page was approved, or else last received; said in the tab only. */
  readonly updatedAt?: string | null;
  /** The team locked this rule (UX-RULE-SHARE-9). */
  readonly lock?: TeamRuleLock;
  /** A lock on it that does not hold; only the owner or an admin receives it. */
  readonly lockInactive?: TeamRuleLock };

/** "Locked · safety" or "Locked · permissions": a locked tile's tag. */
export function lockedTag(t: TFunction, lock: TeamRuleLock): string {
  return t(lock.reason === "permissions" ? "rulesSetup.store.teamReceived.lockedPermissions" : "rulesSetup.store.teamReceived.lockedSafety");
}

/** How many of a team's Everywhere rules it locked: they stay on with its switch off. */
export function lockedEverywhereCount(team: TeamRulesReceivedTeam): number {
  return team.scopes.filter((scope) => scope.place.kind === "everywhere").reduce((sum, scope) => sum + (scope.locked?.length ?? 0), 0);
}

/** The line in a locked rule's tab: who locked it, for what, when, and that
 *  it stays on and wins (UX-RULE-SHARE-9). */
export function lockedLine(t: TFunction, language: string | undefined, team: string, lock: TeamRuleLock, everywhere: boolean, syncOff = false): string {
  const ms = Date.parse(lock.at);
  const date = Number.isFinite(ms) ? new Date(ms).toLocaleDateString(language ?? "en", { month: "short", day: "numeric", year: "numeric" }) : "";
  const reason = t(lock.reason === "permissions" ? "rulesSetup.store.teamReceived.forPermissions" : "rulesSetup.store.teamReceived.forSafety");
  const by = lock.by?.trim();
  const who = by ? t("rulesSetup.store.teamReceived.lockedBy", { by, team, date, reason }) : t("rulesSetup.store.teamReceived.lockedByTeam", { team, date, reason });
  return `${who}${sentenceGap(language)}${t(!everywhere ? "rulesSetup.store.teamReceived.lockedStaysProject" : syncOff ? "rulesSetup.store.teamReceived.lockedStaysSyncOff" : "rulesSetup.store.teamReceived.lockedStaysEverywhere", { team })}`;
}

/** What goes between two sentences: a space, none in Chinese. */
export function sentenceGap(language: string | undefined): string {
  return language?.startsWith("zh") ? "" : " ";
}

/** A tile from a team's Rules, hosted here or received: an exception that
 *  shows under All only and adds nothing to the counts. */
export const isTeamTile = (entry: RuleTile) => entry.teamSpace !== undefined || entry.received !== undefined || entry.offer !== undefined;

/** The tiles the shared rules store makes: the shared groups, each tool's own lines and what is read when needed.
 *  With the team's Rules this computer hosts, a shared group says where on them it already is. */
export function storeRuleEntries(data: PersonalRulesOverview, t: TFunction, language: string | undefined, waitingReviewKeys: ReadonlyMap<string, string> = new Map(), team?: TeamRulesShared): RuleTile[] {
  const entries: RuleTile[] = [];
  // With a team hosted here, each heading is its own tile: Share sends that heading's own text.
  const { groups: shared, keys: sharedKeys, counts } = ownSharedGroups(data.shared, team !== undefined);
  // The daemon sends each group's origin in document order: the Nth group
  // with a heading pairs with the Nth origin with that heading.
  const seen = new Map<string | null, number>();
  for (const [index, group] of shared.entries()) {
    const places = teamSharedPlaces(team, group);
    const sharedIn = places.size > 0 ? places : undefined;
    // Shared with the team is an exception worth marking; shared everywhere is not.
    const nth = seen.get(group.heading) ?? 0;
    seen.set(group.heading, nth + 1);
    // The daemon leaves out a group with no known line, so a repeated heading
    // pairs only when every group with it has an origin; otherwise say nothing.
    const sameHeading = data.shared_origins?.filter((item) => item.heading === group.heading) ?? [];
    const groupsWithHeading = shared.filter((other) => other.heading === group.heading).length;
    const origin = sameHeading.length === groupsWithHeading ? sameHeading[nth]?.origin : undefined;
    entries.push({ key: sharedKeys[index], origin, title: group.heading ?? t("rulesSetup.store.general"), body: group.body, where: null,
      tag: sharedIn ? t("rulesSetup.store.teamShare.sharedShort") : null, tools: null, rules: counts[index],
      shareHeading: team && group.heading ? group.heading : undefined, sharedIn });
  }
  for (const tool of data.tools) {
    const name = toolDisplayName(tool.tool);
    const groups = ruleGroups(tool.text);
    if (!groups.length) continue;
    const waitingReviewKey = waitingReviewKeys.get(targetAgentId(tool.tool));
    entries.push({ key: `tool-${tool.tool}`, origin: tool.origin, title: name, body: groups.map((group) => group.heading ? `### ${group.heading}\n\n${group.body}` : group.body).join("\n\n"), where: undefined, tag: t("rulesSetup.store.tileOnly", { name }), tools: [name], toolIds: [tool.tool], rules: toolRuleCount(tool.text), waitingReviewKey });
  }
  for (const item of data.read_when_needed ?? []) {
    const names = item.only.map(targetDisplayName);
    entries.push({ key: `read-${item.name}`, origin: item.origin, title: item.when, body: item.body, where: names.length ? undefined : null, tag: names.length ? `${t("rulesSetup.store.readWhenNeeded")} · ${toolList(language, names)}` : t("rulesSetup.store.readWhenNeeded"), tools: names.length ? names : null, toolIds: names.length ? [...item.only] : undefined, rules: 1 });
  }
  return entries;
}

/** Who set a rule, in one line: "Set by you · Dec 9", "Added by Claude Code ·
 *  you said yes · Dec 9", "Added by Wenlan from your pages · Dec 9", "Brought
 *  in from Codex · Dec 9", "Changed in Codex · Dec 9"; a day in
 *  another year says the year. Nothing when that is not known (UX-SKILL-28:
 *  never a guess). */
export function ruleSetByText(t: TFunction, language: string | undefined, origin: PersonalRuleOrigin | undefined): string | undefined {
  if (!origin) return undefined;
  // The daemon ends these two with the constants in wenlan-types personal_rules.rs,
  // after names already written as people know them.
  const from = /^(.+) (hand edit|rules file)$/.exec(origin.proposer ?? "");
  const proposer = origin.proposer && !from && origin.proposer !== "Wenlan pages" ? origin.proposer : null;
  const who = origin.confirmer === "wenlan" ? t(origin.pages?.length ? "rulesSetup.store.setBy.wenlanPages" : "rulesSetup.store.setBy.byWenlan")
    : origin.confirmer === "person" && proposer ? t("rulesSetup.store.setBy.tool", { tool: proposerName(proposer) })
    : origin.author === "person" ? t("rulesSetup.store.setBy.person")
    : from ? t(from[2] === "hand edit" ? "rulesSetup.store.setBy.handEdit" : "rulesSetup.store.setBy.rulesFile", { tool: toolList(language, from[1].split(", ")) }) : undefined;
  if (!who) return undefined;
  if (origin.time === null) return who;
  const day = new Date(origin.time * 1000);
  const year = day.getFullYear() === new Date().getFullYear() ? undefined : "numeric";
  // A wrapped line breaks before the date, never inside it ("Dec" / "22").
  const date = new Intl.DateTimeFormat(language, { month: "short", day: "numeric", year }).format(day);
  return `${who} ·\u00a0${date.replace(/ /gu, "\u00a0")}`;
}

/** An AI tool's own name for itself ("claude-code", "Claude Code") as people know it. */
function proposerName(name: string): string {
  const shown = toolDisplayName(name);
  if (shown !== name) return shown;
  const agent = name.trim().toLowerCase().replace(/[\s_]+/g, "-");
  const byAgent = toolDisplayName(agent);
  return byAgent !== agent ? byAgent : targetDisplayName(agent.replace(/-/g, ""));
}

/** The rule owner for a tab: "Your rules" or a page's Space rules. */
export function ruleLayerText(t: TFunction, entry: RuleTile): string | undefined {
  if (isTeamTile(entry)) return undefined;
  if (entry.page) return typeof entry.where === "string" ? t("rulesSetup.store.layerSpace", { space: entry.where }) : undefined;
  return t("rulesSetup.store.layerYours");
}

/** The chip of a tile on the team's Rules this computer hosts: "Team: Acme"
 *  for the team-wide page, "Team: Acme · Roadmap" for a Space's. An offer's
 *  tile uses the same chip, so it reads like its neighbours. */
function hostedTeamChip(t: TFunction, team: string | null | undefined, space: string): string {
  const name = team?.trim();
  return space === TEAM_RULES_EVERYONE
    ? name ? t("rulesSetup.store.teamShare.chipTeamName", { team: name }) : t("rulesSetup.store.teamShare.chipTeam")
    : name ? t("rulesSetup.store.teamShare.chipSpace", { team: name, space }) : t("rulesSetup.store.teamShare.chipSpaceNoName", { space });
}

/** The tiles the team's Rules this computer hosts make: one per heading as
 *  written (never joined to its neighbour), each with its own text, lock
 *  and actions, and the team chip as its tag. `own` is the person's own rules, to tell a
 *  team rule shared from one of them (same heading, same text) from one
 *  that is not theirs; undefined while they are not read. */
export function teamRuleEntries(team: TeamRulesShared, own: PersonalRulesOverview | undefined, t: TFunction): RuleTile[] {
  const mine = own ? originalRuleGroups(own.shared) : [];
  const entries: RuleTile[] = [];
  for (const scope of team.scopes) {
    const groups = originalRuleGroups(scope.markdown);
    const keys = teamRuleKeys(scope.space, groups);
    // The chip says what the tile is: the team's rule, not a second copy of the person's own.
    const chip = hostedTeamChip(t, team.team, scope.space);
    for (const [index, group] of groups.entries()) {
      // A locked rule says so, and why, like a teammate's tile (UX-RULE-SHARE-8).
      const holding = group.heading === null ? [] : (scope.locked ?? []).filter((item) => item.heading === group.heading);
      const teamLock = holding[0];
      // Every copy the team's list holds for it, holding or not.
      const copies = group.heading === null ? [] : [...holding, ...(scope.inactive ?? []).filter((item) => item.heading === group.heading)];
      // A lock that does not hold is not called Locked: the tab says so, and still unlocks it.
      const teamLockInactive = group.heading === null || teamLock ? undefined : scope.inactive?.find((item) => item.heading === group.heading);
      entries.push({ key: keys[index], title: group.heading ?? t("rulesSetup.store.general"), body: group.body,
        where: undefined, tag: chip, tools: [], rules: group.rules, teamSpace: scope.space, teamHead: scope.head, shareHeading: group.heading ?? undefined,
        teamLock, teamLockInactive, teamLockCopies: copies.length > 1 ? copies.map((item) => item.at) : undefined, lockText: lockedText(scope.markdown, group.heading),
        // One quiet tag for the lock: held twice, locked and why, or not holding.
        moreTags: copies.length > 1 ? [t("rulesSetup.store.teamLock.twiceTag")] : teamLock ? [lockedTag(t, teamLock)] : teamLockInactive ? [t("rulesSetup.store.teamLock.inactiveTag")] : undefined,
        // Until the person's own rules are read, whether it is theirs is unknown.
        ownRule: own ? mine.find((rule) => rule.heading === group.heading && ruleText(rule.body) === ruleText(group.body))?.body ?? null : undefined });
    }
  }
  return entries;
}

/** Who offers a change, as its tile's tag says it: "Offered by Amy",
 *  "Offered by Amy's AI tool", a teammate when no name is recorded, or
 *  "Your change" for the owner's own (still the owner's to accept). */
export function offeredBy(t: TFunction, offer: Pick<TeamRulesHostProposal, "by_owner" | "author_name" | "by_ai_tool">): string {
  if (offer.by_owner === true) return t("rulesSetup.store.teamOffer.byOwner");
  const name = offer.author_name?.trim();
  const ai = offer.by_ai_tool === true;
  return name ? t(ai ? "rulesSetup.store.teamOffer.byAi" : "rulesSetup.store.teamOffer.by", { name })
    : t(ai ? "rulesSetup.store.teamOffer.byAiNoName" : "rulesSetup.store.teamOffer.byNoName");
}

/** The line in a team rule's tab that an offer changes it. */
export function offerTouchLine(t: TFunction, offer: TeamRulesHostProposal): string {
  if (offer.by_owner === true) return t("rulesSetup.store.teamOffer.touchesOwner");
  const name = offer.author_name?.trim();
  const ai = offer.by_ai_tool === true;
  return name ? t(ai ? "rulesSetup.store.teamOffer.touchesAi" : "rulesSetup.store.teamOffer.touches", { name })
    : t(ai ? "rulesSetup.store.teamOffer.touchesAiNoName" : "rulesSetup.store.teamOffer.touchesNoName");
}

/** The offers that change a team rule's tile: on its page, the group with
 *  its heading (the general group for one without). A change to the whole
 *  text (one that could not be split into groups) reaches the general tile
 *  only when that tile is the page's only one. */
export function offersTouching(offers: readonly TeamRulesHostProposal[] | undefined, entry: RuleTile, team?: TeamRulesShared): TeamRulesHostProposal[] {
  if (entry.teamSpace === undefined) return [];
  const heading = entry.shareHeading ?? null;
  // An offer to a team hosted elsewhere never changes a tile hosted here,
  // even when a Space shares its name.
  const scope = team?.scopes.find((item) => item.space === entry.teamSpace);
  const onlyTile = scope !== undefined && originalRuleGroups(scope.markdown).length === 1;
  return (offers ?? []).filter((offer) => offer.team == null && offer.space === entry.teamSpace && (offer.changes ?? []).some((change) => {
    if ((change.heading ?? null) !== heading) return false;
    const whole = change.heading == null && change.after === offer.markdown;
    return !whole || onlyTile;
  }));
}

/** The bullet or number a rule line starts with. */
const LIST_MARK = /^\s*(?:[-*+]|\d+[.)])\s+/;

/** An offer tile's preview: the first line the offer adds, or, when it only
 *  takes lines out, the first line it takes out, said so. */
export function offerPreview(t: TFunction, changes: readonly TeamRuleGroupChange[]): string {
  const lines = (text: string) => text.split("\n").map((line) => line.trim()).filter(Boolean);
  for (const change of changes) {
    const before = new Set(lines(change.before));
    const added = lines(change.after).find((line) => !before.has(line));
    if (added) return added;
  }
  for (const change of changes) {
    const after = new Set(lines(change.after));
    const removed = lines(change.before).find((line) => !after.has(line));
    if (removed) return t("rulesSetup.store.teamOffer.takenOutLine", { line: removed.replace(LIST_MARK, "") });
  }
  return "";
}

/** A tile's key for an offer. */
export const offerKey = (offer: TeamRulesHostProposal) => `offer-${offer.id}`;

/** The tiles the open offers make, among the team's tiles: one per offer,
 *  titled by the groups it changes, with the team chip saying where it
 *  applies and who offers it. */
export function offerRuleEntries(team: TeamRulesShared | undefined, offers: readonly TeamRulesHostProposal[], t: TFunction, language: string | undefined): RuleTile[] {
  return offers.map((offer) => {
    // An offer on a team hosted elsewhere names its own team.
    const chip = hostedTeamChip(t, offer.team ?? team?.team, offer.space);
    const changes = offer.changes ?? [];
    const names = [...new Set(changes.map((change) => change.heading?.trim() || t("rulesSetup.store.general")))];
    const title = names.length === 0 ? t("rulesSetup.store.teamOffer.titleNone")
      : names.length <= 2 ? t("rulesSetup.store.teamOffer.title", { names: toolList(language, names) })
      : t("rulesSetup.store.teamOffer.titleMore", { name: names[0], count: names.length - 1 });
    const body = offerPreview(t, changes);
    return { key: offerKey(offer), title, body, where: undefined, tag: chip, moreTags: [offeredBy(t, offer)], tools: [], offer };
  });
}

/** What the page says after the person shared or took back a rule. It is
 *  the page's, not a tile's: the tile it came from may move or go, so the
 *  Rules list and a rule's tab show the same one. */
/** What the page says after a share or a stop, with the key of the tile
 *  whose tab it came from: that tab shows it, and no other. */
type ShareNotice = { text: string; refused: boolean; from: string; undo?: { label: string; run: () => Promise<void> } };

/** A tile's button for sharing or taking back. */
export type TileAction = { readonly label: string; readonly run: () => void; readonly disabled?: boolean };

/** What the page did when a refusal came back. */
type PageStep = "stop" | "undoShare" | "undoStop";

/** A refusal shown on the page, not in the dialog: one that says a read is
 *  out of date names what the person did and where to go next; any other
 *  says what the dialog would. */
function pageRefusal(t: TFunction, error: unknown, name: string, space: string, step: PageStep): string {
  const code = error instanceof TeamRulesShareError ? error.code : undefined;
  const key = code === "changed" ? ({ stop: "stopChanged", undoShare: "undoShareChanged", undoStop: "undoStopChanged" } as const)[step]
    : code === "rule_changed" && step === "undoStop" ? "undoStopRuleChanged" : undefined;
  return key ? t(`rulesSetup.store.teamShare.pageRefused.${key}`, { name, place: teamPlace(t, space) }) : teamShareRefusal(t, error, name, space);
}

/** The page version of one place on the team's Rules, as last read. */
function headOf(shared: TeamRulesShared | undefined, space: string): string | null | undefined {
  const scope = shared?.scopes.find((item) => item.space === space);
  return scope ? scope.head : undefined;
}

/** How many groups on one place of the team's Rules have this heading as
 *  written, one with no text under it included (sharing there would still
 *  replace or repeat it); with this text when one is given. */
function groupsThere(shared: TeamRulesShared | undefined, space: string, heading: string, text?: string): number {
  const scope = shared?.scopes.find((item) => item.space === space);
  if (!scope) return 0;
  return splitGroups(scope.markdown).filter((group) => group.heading === heading && (text === undefined || ruleText(group.body) === ruleText(text))).length;
}

/** The notice and the busy flag, kept with the page's queries so the Rules
 *  list and a rule's tab share them, and a fresh setup starts with none. */
type ShareState = { readonly notice: ShareNotice | null; readonly busy: boolean };
const IDLE: ShareState = { notice: null, busy: false };
const SHARE_STATE_KEY = ["team-rules-share-state"] as const;

/** After the person applied a change to their own rules on a team's host:
 *  what it did to the team's copies of their shared rules ("Updated …", or
 *  that one was left and sharing again replaces it), in the page's notice.
 *  These are the daemon's sentences, in English like its other text. */
export function postTeamFollowNotice(client: QueryClient, sentences: readonly string[] | undefined) {
  if (!sentences?.length) return;
  const read = client.getQueryData<ShareState>(SHARE_STATE_KEY) ?? IDLE;
  client.setQueryData<ShareState>(SHARE_STATE_KEY, { ...read, notice: { from: "", text: sentences.join(" "), refused: false } });
}

/** The team owner's share and take-back on the Rules page: the team's Rules
 *  this computer hosts, what each tile offers, the share question and the
 *  page's notice. The Rules list shows the notice at its top; a rule's tab
 *  shows the actions, the question and the same notice. */
export function useTeamRuleShare(showStore: boolean) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const host = useHostTeamRulesState(showStore);
  const team = host.team;
  const state = useQuery<ShareState>({ queryKey: SHARE_STATE_KEY, queryFn: () => client.getQueryData<ShareState>(SHARE_STATE_KEY) ?? IDLE,
    initialData: IDLE, staleTime: Infinity, gcTime: Infinity, structuralSharing: false }).data ?? IDLE;
  const read = () => client.getQueryData<ShareState>(SHARE_STATE_KEY) ?? IDLE;
  const write = (patch: Partial<ShareState>) => client.setQueryData<ShareState>(SHARE_STATE_KEY, { ...read(), ...patch });
  const setNotice = (notice: ShareNotice | null) => { if (read().notice !== notice) write({ notice }); };
  // The dialog keeps the read it opened on: what it offers, the page
  // versions the share names, and the rule's text as its tile showed it, so
  // a page or a rule changed since is refused.
  // `reading`: the fresh read the dialog asked for on opening is not back yet.
  const [sharing, setSharing] = useState<{ from: string; heading: string; text: string; sharedIn: ReadonlySet<string>; team: TeamRulesShared; reading?: boolean } | null>(null);
  // A notice belongs to the team's Rules shown here: once they are not
  // (a joined team's view, or no team), it goes, and a late answer is dropped.
  const live = useRef(false);
  live.current = showStore && team !== undefined;
  const gone = !showStore || (host.settled && !host.hosting);
  // The notice is hidden while the team's Rules do not show; it is forgotten
  // only when that lasts (a joined team's side, the example wiki, or no team hosted
  // here), not while a list that is opening has not read its setup yet.
  const ownSide = useRulesStoreShown();
  const shownHere = !!useTeamRulesSide()?.hosted || ownSide;
  const forget = !shownHere || host.noTeam;
  useEffect(() => { if (forget) setNotice(null); }, [forget]); // eslint-disable-line react-hooks/exhaustive-deps
  const post = (next: ShareNotice) => { if (live.current) setNotice(next); };
  // One take-back or Undo at a time, on the list and in a tab alike: while
  // one runs the page's other share, stop and Undo controls wait, so a late
  // answer never covers a newer one.
  const exclusive = async (work: () => Promise<void>) => {
    if (read().busy) return;
    write({ busy: true });
    try { await work(); } finally { write({ busy: false }); }
  };
  /** Reads the team's Rules again and returns what came back. */
  const reread = async (): Promise<TeamRulesShared | undefined> => {
    await client.invalidateQueries({ queryKey: TEAM_RULES_SHARED_QUERY_KEY });
    return client.getQueryData<TeamRulesShared>(TEAM_RULES_SHARED_QUERY_KEY);
  };
  /** A refusal that says a read is out of date reads both again, so the
   *  next try starts from what is there now. */
  const refusedAfter = (error: unknown) => {
    if (!staleShareRefusal(error)) return;
    void client.invalidateQueries({ queryKey: RULES_OVERVIEW_QUERY_KEY });
    void client.invalidateQueries({ queryKey: TEAM_RULES_SHARED_QUERY_KEY });
  };
  const refused = (from: string, error: unknown, heading: string, space: string, step: PageStep) => {
    refusedAfter(error);
    post({ from, text: pageRefusal(t, error, heading, space, step), refused: true });
  };
  // The daemon's delivery note is English text for a terminal; the page
  // says only what changed, and offers Undo where it is safe.
  /** After a share: Undo takes back exactly what the share put there, at
   *  the version read right after the share. */
  const afterShare = (from: string, heading: string, text: string, space: string, after: TeamRulesShared | undefined) => {
    const head = headOf(after, space);
    const done = t("rulesSetup.store.teamShare.done", { name: heading, place: teamPlace(t, space) });
    // Undo only when the read after the share shows this rule there, once.
    const safe = head !== undefined && groupsThere(after, space, heading) === 1 && groupsThere(after, space, heading, text) === 1;
    post({ from, text: done, refused: false, undo: safe ? { label: t("rulesSetup.store.teamShare.undoShareNamed", { name: heading }), run: async () => {
      try {
        await teamRulesUnshare(space, heading, head);
        await reread();
        post({ from, text: t("rulesSetup.store.teamShare.stopped", { name: heading, place: teamPlace(t, space) }), refused: false });
      } catch (error) { refused(from, error, heading, space, "undoShare"); }
    } } : undefined });
  };
  const share = async (from: string, heading: string, text: string, space: string, read: TeamRulesShared) => {
    let decision;
    try {
      decision = await teamRulesShare(space, heading, headOf(read, space) ?? null, text);
    } catch (error) {
      refusedAfter(error);
      throw error;
    }
    setSharing(null);
    const after = await reread();
    // Sharing again put the owner's text in place of the team's copy:
    // taking it back would not restore the copy before, so no Undo.
    if (decision?.replaced) {
      post({ from, text: space === TEAM_RULES_EVERYONE ? t("rulesSetup.store.teamShare.updatedEverywhere", { name: heading })
        : t("rulesSetup.store.teamShare.updated", { name: heading, place: teamPlace(t, space) }), refused: false });
      return;
    }
    afterShare(from, heading, text, space, after);
  };
  /** Takes a group off the team's Rules: "Stop sharing" for one of the
   *  owner's own rules, "Remove from team" for one that is not (put there
   *  by a proposal, or since changed); the same one yes either way. Undo
   *  shares the owner's own text there again; a rule that is not theirs
   *  cannot be shared back from here, so it gets none. */
  const stopSharing = (from: string, heading: string, space: string, head: string | null, own: string | null) => exclusive(async () => {
    setNotice(null);
    const place = teamPlace(t, space);
    const yes = await confirmAction(t(own !== null ? "rulesSetup.store.teamShare.stopConfirm" : "rulesSetup.store.teamShare.removeConfirm", { name: heading, place }),
      { confirm: t(own !== null ? "rulesSetup.store.teamShare.stop" : "rulesSetup.store.teamShare.remove"), cancel: t("common.cancel"), tone: "neutral" });
    if (!yes) return;
    try {
      await teamRulesUnshare(space, heading, head);
    } catch (error) {
      refused(from, error, heading, space, "stop");
      return;
    }
    const after = await reread();
    const afterHead = headOf(after, space);
    const text = t(own !== null ? "rulesSetup.store.teamShare.stopped" : "rulesSetup.store.teamShare.removed", { name: heading, place });
    const safe = own !== null && afterHead !== undefined && groupsThere(after, space, heading) === 0;
    post({ from, text, refused: false, undo: safe ? { label: t("rulesSetup.store.teamShare.undoStopNamed", { name: heading }), run: async () => {
      try {
        await teamRulesShare(space, heading, afterHead, own);
        await reread();
        post({ from, text: t("rulesSetup.store.teamShare.done", { name: heading, place }), refused: false });
      } catch (error) { refused(from, error, heading, space, "undoStop"); }
    } } : undefined });
  });
  const busy = state.busy;
  /** What a tile offers: share and stop sharing on the person's own rule,
   *  stop sharing or remove on a team rule once it is known whose it is. */
  const actionsFor = (entry: RuleTile): TileAction[] => {
    const heading = entry.shareHeading;
    if (heading === undefined) return [];
    if (entry.teamSpace !== undefined) {
      // A locked rule cannot be taken off the team's rules: it is unlocked first (UX-RULE-SHARE-8).
      // One whose lock does not hold is unlocked first too: taking it off would be refused.
      // A heading two rules share: the team server refuses any change to it, so none is offered.
      if (entry.ownRule === undefined || entry.teamLock || entry.teamLockInactive || entry.lockText === undefined) return [];
      const ownText = entry.ownRule;
      return [{ label: t(ownText !== null ? "rulesSetup.store.teamShare.stop" : "rulesSetup.store.teamShare.remove"),
        disabled: busy, run: () => void stopSharing(entry.key, heading, entry.teamSpace!, entry.teamHead ?? null, ownText) }];
    }
    const actions: TileAction[] = [{ label: t("rulesSetup.store.teamShare.action"), disabled: busy, run: () => {
      if (!team) return;
      setNotice(null);
      // The dialog opens at once and reads the team's Rules again: what a
      // replace there would change is read with the person's rules as they
      // are now. The person's rules are read again too, so a tile behind
      // them is current when the person closes this and shares again.
      const opened = { from: entry.key, heading, text: entry.body };
      setSharing({ ...opened, sharedIn: entry.sharedIn ?? new Set(), team, reading: true });
      void client.invalidateQueries({ queryKey: RULES_OVERVIEW_QUERY_KEY });
      void reread().catch(() => undefined).then((fresh) => setSharing((now) =>
        now && now.from === opened.from && now.heading === opened.heading && now.text === opened.text
          ? { ...now, reading: false, ...(fresh ? { team: fresh, sharedIn: teamSharedPlaces(fresh, { heading, body: entry.body }) } : {}) } : now));
    } }];
    for (const space of sortedPlaces(entry.sharedIn)) {
      actions.push({ label: t("rulesSetup.store.teamShare.stopAt", { place: teamPlace(t, space) }), disabled: busy,
        run: () => void stopSharing(entry.key, heading, space, headOf(team, space) ?? null, entry.body) });
    }
    return actions;
  };
  // Hidden at once when the team's Rules stop showing here; the effect above forgets it.
  const notice = gone ? null : state.notice;
  const noticeView: ReactNode = notice ? <div className="rules-share-notice" data-refused={notice.refused || undefined}>
    <p role={notice.refused ? "alert" : "status"}>{notice.text}</p>
    {notice.undo && <button type="button" className="find-skills-link-button" aria-label={notice.undo.label} disabled={busy}
      onClick={() => { const run = notice.undo?.run; if (run) void exclusive(run); }}>{t("rulesSetup.store.teamShare.undo")}</button>}
    <button type="button" className="rules-share-notice-close" aria-label={t("rulesSetup.store.teamShare.closeNotice")} onClick={() => setNotice(null)}>
      <X size={12} weight="bold" aria-hidden="true" />
    </button>
  </div> : null;
  const dialog: ReactNode = sharing && team ? <ShareRuleDialog heading={sharing.heading} team={sharing.team.team}
    spaces={sharing.team.scopes.map((scope) => scope.space).filter((space) => space !== TEAM_RULES_EVERYONE)}
    sharedIn={sharing.sharedIn} reading={sharing.reading} onClose={() => setSharing(null)}
    notHere={new Set(sharing.team.scopes.filter((scope) => scope.unreadable).map((scope) => scope.space))}
    differsIn={new Set(sharing.team.scopes.map((scope) => scope.space)
      .filter((space) => !sharing.sharedIn.has(space) && groupsThere(sharing.team, space, sharing.heading) > 0))}
    repeatedIn={new Set(sharing.team.scopes.map((scope) => scope.space).filter((space) => groupsThere(sharing.team, space, sharing.heading) > 1))}
    replacing={new Map(sharing.team.scopes.flatMap((scope) => (scope.replacing ?? [])
      .filter((entry) => entry.heading === sharing.heading && entry.text === sharing.text).map((entry) => [scope.space, entry] as const)))}
    onShare={(space) => share(sharing.from, sharing.heading, sharing.text, space, sharing.team)} /> : null;
  /** The notice in a rule's tab: only the tab it came from shows it. */
  const noticeIn = (tileKey: string): ReactNode => notice?.from === tileKey ? noticeView : null;
  return { team, settled: host.settled, failed: host.failed, offers: host.offers, syncOff: host.syncOff, offersSettled: host.offersSettled, offersFailed: host.offersFailed, unread: host.unread, offersUnread: host.offersUnread,
    actionsFor, noticeView, noticeIn, dialog, clearNotice: () => setNotice(null) };
}

/** "Shared with the team: Everywhere and Roadmap" for one of the person's own rules already there. */
export function sharedWithTeamText(t: TFunction, language: string | undefined, entry: RuleTile): string | undefined {
  if (!entry.sharedIn) return undefined;
  const places = sortedPlaces(entry.sharedIn).map((space) => space === TEAM_RULES_EVERYONE ? t("rulesSetup.store.teamShare.everywhere") : space);
  return t("rulesSetup.store.teamShare.sharedIn", { places: toolList(language, places) });
}

export function RulesStoreList({ showStore, spacePages, pages, toolIds = [], waitingReviewKeys = new Map(), waitingSpaceIds = new Map(), applied, onOpen, openPage, openMenu }: {
  /** Open a rules tile that is not a page as a tab. */
  readonly onOpen: (key: string, title: string) => void;
  readonly showStore: boolean;
  /** A Space's rules page, with the Space it is for (read from the page, as the page list does). */
  readonly spacePages: readonly { page: Page; label: string; space: string }[];
  readonly pages: readonly { page: Page; label: string }[]; readonly toolIds?: readonly string[];
  readonly waitingReviewKeys?: ReadonlyMap<string, string>;
  readonly waitingSpaceIds?: ReadonlyMap<string, string>;
  /** What Wenlan took out of the tools by itself (the applied changes). */
  readonly applied?: readonly AppliedChangeLine[];
  readonly openPage: (page: Page) => void;
  readonly openMenu: (page: Page, invoker: HTMLElement, x: number, y: number) => void;
}) {
  const { t, i18n } = useTranslation();
  const overview = useRulesOverview(showStore);
  const side = useTeamRulesSide();
  const teamShare = useTeamRuleShare(showStore || side !== null);
  const { team, offers, received } = useShownTeamRules(showStore, side);
  const list = useTileListState("rules");
  const { filter, place, query } = list;
  // A search or a filter changes what the page shows: the notice about an earlier step goes.
  const setFilter = (value: string | null) => { list.setFilter(value); teamShare.clearNotice(); };
  const setPlace = (value: WhereFilter) => { list.setPlace(value); teamShare.clearNotice(); };
  const setQuery = (value: string) => { list.setQuery(value); teamShare.clearNotice(); };
  const health = readHealth(overview);
  const data = showStore && health !== "failed" ? overview.data : undefined;
  const entries: RuleTile[] = data ? storeRuleEntries(data, t, i18n.resolvedLanguage, waitingReviewKeys, team) : [];
  if (team) entries.push(...teamRuleEntries(team, data, t));
  const taken = takenOutRules(applied);
  for (const entry of entries) {
    if (!entry.key.startsWith("shared-") && !entry.key.startsWith("tool-")) continue;
    const { out, total } = takenOutCount(entry.body, taken);
    if (out > 0 && out === total) entry.notSent = true;
  }
  // Each open offer from a teammate sits among the team's tiles (UX-RULE-SHARE-4).
  if (offers?.length) entries.push(...offerRuleEntries(team, offers, t, i18n.resolvedLanguage));
  const tools = new Map<string, string>();
  for (const id of toolIds) tools.set(targetDisplayName(id), id);
  const store = storeRuleKeys(data);
  for (const { page, label, space } of spacePages) {
    const waitingSpaceId = page.space ? waitingSpaceIds.get(page.space) : undefined;
    const { out, total } = takenOutCount(page.content ?? "", taken, page);
    const { rules, count } = pageRules(page, store);
    // Every rule of this page is already in the shared tile: nothing of its own to show.
    if (count === 0 && parseHowIWorkLines(page.content ?? "", page).length > 0) continue;
    entries.push({ key: `page-${page.id}`, title: label, body: page.content, where: space, tag: null, tools: [], page, rules: count, firstRule: rules[0], waitingSpaceId, ...(out > 0 && out === total ? { notSent: true } : out > 0 ? { notSentCount: out } : {}) });
  }
  for (const { page, label } of pages) {
    const { rules, count } = pageRules(page, store);
    entries.push({ key: `page-${page.id}`, title: label, body: page.content, where: page.space || undefined, tag: page.space ? null : t("rulesSetup.store.tilePage"), tools: [], page, rules: count, firstRule: rules[0] });
  }
  // The team rules this computer received come after the person's own rules and pages.
  if (received) entries.push(...receivedRuleEntries(received, t));
  // A rules page with no Space is only known to be a page: it carries no where chip.
  const matches = (entry: RuleTile, name: string) => entry.tools === null || entry.tools.includes(name);
  // Chips count the person's own rules, as the title does (rulesTotal),
  // never tiles: a rules page counts its own rules. A team tile is a copy that no tool here reads, so it adds none.
  const ruleTotal = (list: readonly RuleTile[]) => list.reduce((sum, entry) => sum + (isTeamTile(entry) ? 0 : entry.rules ?? 1), 0);
  // Only in some tools: a tool's own rules, or a read-when-needed item for some tools.
  const isSome = isSomeTools;
  // The search reads a tile's title, its tag and every rule in it.
  const spaceNames = [...new Set(entries.flatMap((entry) => typeof entry.where === "string" ? [entry.where] : []))].sort((a, b) => a.localeCompare(b));
  const spaces = spaceNames.map((name) => ({ name, count: ruleTotal(entries.filter((entry) => entry.where === name)) }))
    .filter(({ count }) => count > 0);
  // A chosen chip (a Space, Pages, Shared, Only some tools) that no longer has anything falls back to All, so the page is never left blank with no chip pressed.
  // The same number that shows or hides the chip decides it.
  const placeCount = place.kind === "space" ? (spaces.find(({ name }) => name === place.name)?.count ?? 0)
    : place.kind === "pages" ? ruleTotal(entries.filter(isPageOnly))
    : place.kind === "everywhere" ? ruleTotal(entries.filter((entry) => entry.where === null))
    : place.kind === "some" ? ruleTotal(entries.filter(isSome)) : 1;
  const shownPlace = placeCount === 0 ? ALL_PLACES : place;
  // The same for a chosen tool that no longer has a chip.
  const shownFilter = filter !== null && tools.has(filter) ? filter : null;
  const visible = (shownFilter ? entries.filter((entry) => matches(entry, shownFilter)) : entries)
    .filter((entry) => shownPlace.kind === "all" || (!isTeamTile(entry) && inPlace(shownPlace, entry.where, isSome(entry))))
    .filter((entry) => matchesQuery(query, entry.title, entry.where === null ? t("rulesSetup.where.everywhere") : entry.where, entry.tag, entry.body));
  const status = showStore && health === "ok" && overview.data === undefined && !overview.isError
    ? <p className="section-list-state" role="status">{t("rulesSetup.loadingRules")}</p>
    : showStore && (health !== "ok" || overview.data === undefined)
      ? <RulesReadState health={health} retry={() => void overview.refetch()} className="section-list-state" failed={t("rulesSetup.store.loadFailed")} /> : null;
  // With only the team's tiles (none of the person's own) the chips would all
  // read 0 and filter nothing the team tiles show under: they are left out.
  // A team's side leaves them out too: they would count only some of its tiles.
  const ownTiles = !side && entries.some((entry) => !isTeamTile(entry));
  // While received tiles show, plain lines above them say what holds them
  // back: tool sync off, or a team server that could not be reached.
  const shownTeams = new Set(visible.flatMap((entry) => entry.received ? [entry.received.team.url] : []));
  return <>
    {status}
    {teamShare.noticeView}
    {teamShare.offersFailed && !(side && teamShare.syncOff) && <CommandText className="rules-received-line" i18nKey="rulesSetup.store.teamOffer.listFailed" command="wenlan team rules proposals" />}
    {entries.length > 0 && <section className="skills-list rules-tiles" aria-label={t("sidebar.rules")}>
      <TileSearch value={query} onChange={setQuery} label={t("rulesSetup.store.search")} />
      {ownTiles && <ToolFilterChips all={ruleTotal(entries)} active={shownFilter} onChange={setFilter} label={t("rulesSetup.where.placeLabel")} toolsLabel={t("rulesSetup.store.filterLabel")}
        everywhere={ruleTotal(entries.filter((entry) => entry.where === null))} some={ruleTotal(entries.filter(isSome))} pages={ruleTotal(entries.filter(isPageOnly))} place={shownPlace} onPlace={setPlace}
        spaces={spaces}
        tools={[...tools].sort(([a], [b]) => a.localeCompare(b)).map(([name, id]) => ({ name, id, count: ruleTotal(entries.filter((entry) => matches(entry, name))) }))} />}
      {received && shownTeams.size > 0 && <ReceivedStateLines received={received} teams={shownTeams} />}
      <ul className="skills-list-tiles">
        {visible.map((entry) => {
          const title = rulePreview(entry.title);
          // A search that the name alone answers leaves the tile as it is.
          const looked = matchesQuery(query, title) ? "" : query;
          const preview = entry.page ? pageRulePreview(entry.page, entry.firstRule, looked) : rulePreview(entry.body, looked);
          return <FragmentTile key={entry.key} entry={entry} title={title} preview={preview}
            open={() => onOpen(entry.key, title)} openPage={openPage} openMenu={openMenu} />;
        })}
      </ul>
      {visible.length === 0 && <p className="skills-list-none" role="status">{query.trim() ? t("rulesSetup.store.searchNone", { query: query.trim() }) : t("rulesSetup.where.none")}{query.trim() && <> <button type="button" className="rules-need-link" onClick={() => setQuery("")}>{t("rulesSetup.where.clearSearch")}</button></>}</p>}
    </section>}
  </>;
}

/** The team-wide page first, then projects by name. */
function sortedPlaces(places: ReadonlySet<string> | undefined): string[] {
  return [...places ?? []].sort((a, b) => a === TEAM_RULES_EVERYONE ? -1 : b === TEAM_RULES_EVERYONE ? 1 : a.localeCompare(b));
}

const isSomeTools = (entry: RuleTile) => entry.tools !== null && entry.tools.length > 0;
/** A rules page in no Space: not shared, not a tool's, not a Space's. */
const isPageOnly = (entry: RuleTile) => entry.where === undefined && !isSomeTools(entry);

/** A tile's tag. Where tools hold it the logos say so; a read-when-needed
 *  tile keeps its words and shows them beside it. The tab says it all in words. */
function RuleTileTag({ entry }: { readonly entry: RuleTile }) {
  const { t } = useTranslation();
  const marks = entry.toolIds && entry.tools ? <ToolMarks tools={entry.toolIds.map((id, index) => ({ id, name: entry.tools![index] }))} /> : null;
  if (!marks) return entry.tag ? <><span className="skills-tile-tag" data-team={isTeamTile(entry) || undefined}>{entry.tag}</span>
    {entry.moreTags?.map((tag) => <span key={tag} className="skills-tile-tag">{tag}</span>)}</> : null;
  return entry.key.startsWith("read-") ? <><span className="skills-tile-tag">{t("rulesSetup.store.readWhenNeeded")}</span>{marks}</> : marks;
}

function FragmentTile({ entry, title, preview, open, openPage, openMenu }: {
  entry: RuleTile; title: string; preview: string; open: () => void;
  openPage: (page: Page) => void; openMenu: (page: Page, invoker: HTMLElement, x: number, y: number) => void;
}) {
  const { t, i18n } = useTranslation();
  const setBy = ruleSetByText(t, i18n.resolvedLanguage, entry.origin);
  return <>
    <li className="skills-list-tile" data-reach={reachOf(entry.where, isSomeTools(entry))} data-team={isTeamTile(entry) || undefined} data-received={entry.received !== undefined || undefined} data-offer={entry.offer !== undefined || undefined} data-page-id={entry.page?.id} data-rule-key={entry.page ? undefined : entry.key}>
      <button type="button" className="skills-tile-button"
        onClick={() => entry.page ? openPage(entry.page) : open()}
        onContextMenu={(event) => { if (!entry.page) return; event.preventDefault(); openMenu(entry.page, event.currentTarget, event.clientX, event.clientY); }}
        onKeyDown={(event) => { if (!entry.page || (event.key !== "ContextMenu" && !(event.key === "F10" && event.shiftKey))) return; event.preventDefault(); const bounds = event.currentTarget.getBoundingClientRect(); openMenu(entry.page, event.currentTarget, bounds.left, bounds.bottom); }}>
        <span className="rules-tile-heading"><span className="skills-tile-title">{title}</span>
          {entry.rules !== undefined && entry.rules > 0 && <span className="rules-tile-count">{t("rulesSetup.store.count", { count: entry.rules })}</span>}</span>
        {setBy && <span className="skills-tile-set-by">{setBy}</span>}
        {preview && <span className="skills-tile-description">{preview}</span>}
        <span className="skills-tile-tags">{entry.where !== undefined && <WhereChip where={entry.where} />}<RuleTileTag entry={entry} /></span>
      </button>
      {/* What Wenlan stopped sending: brings back the told-once line with its Undo. */}
      {(entry.notSent || !!entry.notSentCount) && <button type="button" className="skills-tile-state" data-testid={entry.notSent ? "rule-not-sent" : "rule-not-sent-some"}
        onClick={showRulesAppliedAgain}>{entry.notSent ? t("rulesSetup.store.notSent") : t("rulesSetup.store.notSentSome", { count: entry.notSentCount })}</button>}
      {(entry.waitingReviewKey || entry.waitingSpaceId) && <button type="button" className="skills-tile-state skills-tile-attention" aria-label={t("rulesSetup.skillList.needsAnswerNamed", { name: title })}
        onClick={() => window.dispatchEvent(new CustomEvent("wenlan:open-review-row", { detail: entry.waitingSpaceId ? "spaces" : entry.waitingReviewKey }))}>{t("rulesSetup.skillList.needsAnswer")}</button>}
    </li>
  </>;
}
