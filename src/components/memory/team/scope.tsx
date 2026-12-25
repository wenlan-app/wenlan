// SPDX-License-Identifier: AGPL-3.0-only
// Which side of the library the window shows: the person's Private pages, or
// one team's. One at a time, picked at the top left, as local-first apps with
// both (Anytype, AppFlowy, Obsidian) do. A computer on no team has no switch
// and sees no trace of teams: Private is then the whole library.
//
// The switch is the window's only. What an AI tool may read stays that tool's
// own setting; it never follows the last side someone clicked.
import { parseOpenTarget } from "../../../web/openTarget";
import { createContext, useCallback, useContext, useMemo, useRef, useState, type ReactNode } from "react";
import { useShares } from "../sharing/sharing";
import { useTeamMemberships, useTeamStatus } from "../sharing/team";
import { spacesOfTeam, teamGroups, type TeamGroup } from "./TeamPage";
import { isWebBuild } from "../../../web/runtime";
import { isTeamMemberMode } from "../../../web/team";
import { useExperiment } from "../../../lib/experiments";
import type { SharedStatus } from "../../../lib/tauri";
import { useTranslation } from "react-i18next";

export { spacesOfTeam };

const STORAGE_KEY = "wenlan-scope";
const PRIVATE = "private";

export type ScopeState = {
  /** The library's teams, even on the web where there is no side switch. */
  readonly teamData?: { ready: boolean; error: boolean; retry: () => void; shares: readonly SharedStatus[] | undefined };
  /** The teams this computer is on; none hides the switch. */
  readonly teams: readonly TeamGroup[];
  /** The team shown, or null for Private. */
  readonly team: TeamGroup | null;
  readonly setScope: (key: string) => void;
  /** Every Space that belongs to a team, for keeping Private free of them. */
  readonly teamSpaces: ReadonlySet<string>;
  /** Whether a page or Space in `space` belongs on the side shown. */
  readonly inScope: (space: string | null | undefined) => boolean;
  /** The shown team's Spaces this person may write in; empty on Private. */
  readonly teamWritable: readonly string[];
  /** Every Space of the shown team; empty on Private. */
  readonly teamShown?: readonly string[];
  /** A team side is chosen and its team data is not all in yet, or failed. */
  readonly teamPending?: boolean;
  /** Personal web sidebar experiment waits for team inventory before showing pages. */
  readonly blocked?: boolean;
};

function readStored(): string {
  try {
    return window.localStorage.getItem(STORAGE_KEY) ?? PRIVATE;
  } catch {
    return PRIVATE;
  }
}

function store(key: string) {
  try {
    window.localStorage.setItem(STORAGE_KEY, key);
  } catch {
    // Remembering the side is a convenience; the window works without it.
  }
}

export function useScopeState(): ScopeState {
  const shares = useShares();
  // The shell asks on every window. The fixture-only Review build has no team
  // server and its command contract refuses `team_status`, so it never asks:
  // with no shares there, it is on no team.
  const status = useTeamStatus({ enabled: !__WENLAN_REVIEW__ });
  const memberships = useTeamMemberships({ enabled: !__WENLAN_REVIEW__ });
  // With the new sidebar, each query keeps its latest good answer: a reset or
  // a failed refetch later never sends a screen back to waiting, nor back to
  // an older answer. Off, the window reads each query as it stands.
  const [newSidebarChosen] = useExperiment("new-sidebar");
  const newSidebar = newSidebarChosen && !isTeamMemberMode();
  const latest = useRef<{ shares?: typeof shares.data; status?: typeof status.data; memberships?: typeof memberships.data }>({});
  if (shares.data !== undefined) latest.current.shares = shares.data;
  if (status.data !== undefined) latest.current.status = status.data;
  if (memberships.data !== undefined) latest.current.memberships = memberships.data;
  const { shares: sharesData, status: statusData, memberships: membershipsData } = newSidebar
    ? latest.current : { shares: shares.data, status: status.data, memberships: memberships.data };
  const teams = useMemo(() => teamGroups(sharesData, statusData, membershipsData), [sharesData, statusData, membershipsData]);
  // A window opened at the review list starts on Private, whose items it
  // lists, with no team screen first; other windows keep their side.
  const [chosen, setChosen] = useState(() => parseOpenTarget(window.location.hash)?.kind === "review" ? PRIVATE : readStored());
  const team = teams.find((group) => group.key === chosen) ?? null;
  const setScope = useCallback((key: string) => {
    setChosen(key);
    store(key);
  }, []);
  const hostedSpaces = statusData?.spaces;
  const teamSpaces = useMemo(() => new Set(teams.flatMap((group) => spacesOfTeam(group, hostedSpaces))), [teams, hostedSpaces]);
  const teamShown = useMemo(() => (team ? spacesOfTeam(team, hostedSpaces) : []), [team, hostedSpaces]);
  const shown = useMemo(() => new Set(teamShown), [teamShown]);
  const inScope = useCallback(
    (space: string | null | undefined) => (team ? Boolean(space && shown.has(space)) : !(space && teamSpaces.has(space))),
    [team, shown, teamSpaces],
  );
  const teamWritable = useMemo(() => {
    if (!team) return [];
    // The owner writes in every Space of the team; a member where not read only.
    if (team.hosted) return spacesOfTeam(team, hostedSpaces);
    return team.shares.filter((share) => !share.read_only).map((share) => share.target);
  }, [team, hostedSpaces]);
  const ready = sharesData !== undefined && (__WENLAN_REVIEW__ || (statusData !== undefined && membershipsData !== undefined));
  // A query that never answered goes back to pending on every fetch, so a quiet
  // poll would hide the error: a query counts as failed from its last error
  // until an answer comes. Only a retry the person asked for reads as loading,
  // until every retry asked for has ended.
  const failed = (query: { errorUpdatedAt: number; dataUpdatedAt: number }) => query.errorUpdatedAt > query.dataUpdatedAt;
  const [retrying, setRetrying] = useState(0);
  const error = !ready && retrying === 0 && (failed(shares) || (!__WENLAN_REVIEW__ && (failed(status) || failed(memberships))));
  const retry = useCallback(() => {
    setRetrying((count) => count + 1);
    const asked = [shares.refetch(), ...(__WENLAN_REVIEW__ ? [] : [status.refetch(), memberships.refetch()])];
    void Promise.allSettled(asked).then(() => setRetrying((count) => count - 1));
  }, [shares.refetch, status.refetch, memberships.refetch]);
  const teamData = useMemo(() => ({ ready, error, retry, shares: sharesData }), [ready, error, retry, sharesData]);
  // Found or not, a team side waits for every team answer: shares alone can name
  // too few Spaces.
  const teamPending = chosen !== PRIVATE && !ready;
  return { teams, team, setScope, teamSpaces, inScope, teamWritable, teamShown, teamPending, teamData };
}

const everything: ScopeState = {
  teams: [],
  team: null,
  setScope: () => {},
  teamSpaces: new Set(),
  inScope: () => true,
  teamWritable: [],
  teamShown: [],
  blocked: false,
};

export function scopeBlocked(scope: ScopeState): boolean {
  return scope.blocked === true;
}

/** Explains why the personal web library is waiting for scope data. */
export function ScopeBlockedNotice({ scope }: { readonly scope: ScopeState }) {
  const { t } = useTranslation();
  if (!scopeBlocked(scope) || !scope.teamData) return null;
  if (scope.teamData.error) {
    return <p className="scope-notice" role="alert">{t("sidebar.scopeLoadFailed")} <button type="button" onClick={scope.teamData.retry}>{t("sidebar.retry")}</button></p>;
  }
  return <p className="scope-notice" role="status">{t("sidebar.loadingSpaces")}</p>;
}

/** The old browser sidebar has no switch and shows every Space. The new
 *  sidebar switches sides on the web and on desktop, and on both waits for the
 *  first team answer before showing any page. */
export function useShownScope(): ScopeState {
  const sides = useScopeState();
  const [newSidebar] = useExperiment("new-sidebar");
  const webScope = useMemo(() => ({ ...everything, teamData: sides.teamData }), [sides.teamData]);
  if (newSidebar && !isTeamMemberMode()) {
    const blocked = sides.teamData?.ready !== true;
    return blocked ? { ...sides, blocked: true, inScope: () => false } : { ...sides, blocked: false };
  }
  return isWebBuild() ? webScope : sides;
}

const ScopeContext = createContext<ScopeState>(everything);

export function ScopeProvider({ value, children }: { readonly value: ScopeState; readonly children: ReactNode }) {
  return <ScopeContext.Provider value={value}>{children}</ScopeContext.Provider>;
}

/** The side the window shows. Outside the shell (tests, the review flavor)
 *  it is the whole library. */
export function useScope(): ScopeState {
  return useContext(ScopeContext);
}

export const SCOPE_PRIVATE = PRIVATE;
