// SPDX-License-Identifier: AGPL-3.0-only
import { createContext, useContext, type ReactNode } from "react";
import { accessBySpace, isTeamMemberMode, type TeamMe } from "./team";

export interface TeamAccess {
  /** True in the browser bundle a team server serves at `/app`. */
  member: boolean;
  /** Whether this member may change pages of `space`. Always true outside team mode. */
  canEdit: (space: string | null | undefined) => boolean;
  /** The Spaces this member may write in, in the server's order. Empty outside team mode. */
  writable: readonly string[];
  canWriteAnywhere: boolean;
  teamLibrary: boolean;
}

const OUTSIDE: TeamAccess = { member: false, canEdit: () => true, writable: [], canWriteAnywhere: true, teamLibrary: false };

const TeamAccessContext = createContext<TeamAccess>(OUTSIDE);

export function teamAccessFor(me: TeamMe): TeamAccess {
  const grants = accessBySpace(me);
  const teamLibrary = me.app_read_only ?? (!!me.library_access || (me.library_spaces?.length ?? 0) > 0);
  // The legacy library app gate serves reads only, regardless of grant.
  const access = teamLibrary ? new Map<string, "read" | "write">() : grants;
  const writable = [...access].filter(([, value]) => value === "write").map(([space]) => space);
  return {
    member: true,
    canEdit: (space) => !!space && access.get(space) === "write",
    writable,
    canWriteAnywhere: me.has_write_grant ?? ([...grants.values()].some((value) => value === "write") || me.library_access === "write"),
    teamLibrary,
  };
}

export function TeamAccessProvider({ value, children }: { value: TeamAccess; children: ReactNode }) {
  return <TeamAccessContext.Provider value={value}>{children}</TeamAccessContext.Provider>;
}

/**
 * The member's access. In team mode with no provider (which should not
 * happen), nothing may be changed.
 */
export function useTeamAccess(): TeamAccess {
  const value = useContext(TeamAccessContext);
  if (value === OUTSIDE && isTeamMemberMode()) return { member: true, canEdit: () => false, writable: [], canWriteAnywhere: false, teamLibrary: false };
  return value;
}
