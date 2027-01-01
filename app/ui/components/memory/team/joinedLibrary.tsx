// SPDX-License-Identifier: AGPL-3.0-only
import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { Stack } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import { teamJoinedLibrary, type JoinedTeamLibraries, type JoinedTeamLibraryState, type JoinedTeamLibrary, type TeamLibrarySpace, type TeamPageSummary } from "../../../lib/tauri";
import { recentTeamPageId, useRecentPageVisits } from "../../../lib/recentPages";
import { formatTimeAgo } from "../../../lib/dateFormat";
import { PageIcon } from "../assets/PageIcon";
import { HOME_RECENT_LISTED } from "../pages/NewPagesList";
import { useScope } from "./scope";
import { isWebBuild } from "../../../web/runtime";
import { isTeamMemberMode } from "../../../web/team";
import { useExperiment } from "../../../lib/experiments";
import type { TeamGroup } from "./TeamPage";

export const JOINED_TEAM_LIBRARY_QUERY_KEY = ["team-joined-library"] as const;

export function useJoinedTeamLibrary({ enabled = true, refetchInterval }: { readonly enabled?: boolean; readonly refetchInterval?: number } = {}) {
  return useQuery({
    enabled,
    refetchInterval,
    queryKey: JOINED_TEAM_LIBRARY_QUERY_KEY,
    queryFn: async () => {
      if (typeof teamJoinedLibrary !== "function") return { teams: [] };
      return (await teamJoinedLibrary()) ?? { teams: [] };
    },
    staleTime: 0,
    retry: false,
  });
}

export function teamName(team: JoinedTeamLibrary["team"], fallback: string): string {
  return team?.name?.trim() || fallback;
}

/** The teams whose Spaces the Spaces list shows, with the filter's Spaces only.
 *  A team's side shows that team only, and the team this computer hosts shows
 *  nowhere else. On a team's side,
 *  or under a filter, a team with nothing to list is left out. */
export function useListedTeamLibraries(filter: string): JoinedTeamLibraries["teams"] {
  const query = useJoinedTeamLibrary();
  const scope = useScope();
  const wanted = filter.trim().toLocaleLowerCase();
  const [newSidebar] = useExperiment("new-sidebar");
  // With sides, a joined team's pages are on that team's own side only. Just
  // the browser's old layout and a member's own window have none.
  const hasSides = (newSidebar || !isWebBuild()) && !isTeamMemberMode();
  return (query.data?.teams ?? []).filter(({ team }) => {
    const shown = !!scope.team && (scope.team.key === `team:${team?.id}` || scope.team.team?.id === team?.id);
    const hosted = scope.teams.some((group) => group.hosted && group.team?.id === team?.id);
    return shown || (!scope.team && !hosted && !hasSides);
  }).flatMap((joined) => {
    if (joined.library.state !== "ready") return [joined];
    const library = {
      ...joined.library,
      team_pages: wanted ? [] : joined.library.team_pages ?? [],
      spaces: joined.library.spaces.filter(({ space }) => space.name.toLocaleLowerCase().includes(wanted)),
    };
    const empty = library.team_pages.length === 0 && library.spaces.length === 0;
    return empty && (wanted || scope.team) ? [] : [{ ...joined, library }];
  });
}

export function JoinedTeamLibraryGroups({
  filter = "",
  onOpenPage,
}: {
  /** What the Spaces list is filtered by: a Space's name. */
  readonly filter?: string;
  readonly onOpenPage?: (teamId: string, pageId: string) => void;
}) {
  const { t } = useTranslation();
  const query = useJoinedTeamLibrary();
  const groups = useListedTeamLibraries(filter);
  const scope = useScope();

  if (groups.length === 0) return null;

  return (
    <>
      {groups.map((joined, index) => {
        const name = teamName(joined.team, t("team.unnamed"));
        const teamId = joined.team?.id ?? `joined-team-${index}`;
        return (
          <section className="spaces-team-group team-library-group" data-testid="team-joined-library" key={teamId}>
            {scope.team?.hosted ? null : <h2 className="spaces-group-title team-library-group-title">{t("team.joinedGroup", { team: name })}</h2>}
            {linkEnded(joined.library) ? (
              <p className="team-library-unreachable" role="status">{t("team.joinedLinkEnded", { team: name })}</p>
            ) : joined.library.state === "unreachable" ? (
              <div className="team-library-unreachable" role="status">
                <span>{t("team.joinedUnreachable")}</span>
                <button type="button" className="spaces-quiet-action" onClick={() => void query.refetch()}>{t("team.joinedRetry")}</button>
              </div>
            ) : (
              <div className="team-library-spaces">
                {(joined.library.team_pages?.length ?? 0) > 0 && (
                  <section className="team-library-space" aria-label={t("team.joinedWholeTeam")}>
                    <h3 className="team-library-space-name">{t("team.joinedWholeTeam")}</h3>
                    <JoinedLibraryPages pages={joined.library.team_pages ?? []} teamId={teamId} onOpenPage={onOpenPage} />
                  </section>
                )}
                {joined.library.spaces.map((space) => (
                  <JoinedLibrarySpace key={space.space.id} space={space} teamId={joined.team?.id} onOpenPage={onOpenPage} />
                ))}
              </div>
            )}
          </section>
        );
      })}
    </>
  );
}

function JoinedLibraryPages({
  pages,
  teamId,
  onOpenPage,
}: {
  readonly pages: readonly TeamPageSummary[];
  readonly teamId?: string;
  readonly onOpenPage?: (teamId: string, pageId: string) => void;
}) {
  return (
    <ul className="team-library-pages">
      {pages.map((page) => (
        <li key={page.id}>
          <button
            type="button"
            className="team-library-page"
            disabled={!teamId || !onOpenPage}
            onClick={() => teamId && onOpenPage?.(teamId, page.id)}
          >
            <Stack aria-hidden="true" size={16} />
            <span>{page.title}</span>
          </button>
        </li>
      ))}
    </ul>
  );
}

function JoinedLibrarySpace({
  space,
  teamId,
  onOpenPage,
}: {
  readonly space: TeamLibrarySpace;
  readonly teamId?: string;
  readonly onOpenPage?: (teamId: string, pageId: string) => void;
}) {
  return (
    <section className="team-library-space" aria-label={space.space.name}>
      <h3 className="team-library-space-name">{space.space.name}</h3>
      {space.pages.length > 0 && (
        <ul className="team-library-pages">
          {space.pages.map((page) => (
            <li key={page.id}>
              <button
                type="button"
                className="team-library-page"
                disabled={!teamId || !onOpenPage}
                onClick={() => teamId && onOpenPage?.(teamId, page.id)}
              >
                <Stack aria-hidden="true" size={16} />
                <span>{page.title}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** One page of a joined team, with the Space it sits in (null: whole team). */
export interface ShownTeamPage {
  readonly page: TeamPageSummary;
  readonly teamId: string;
  readonly space: string | null;
}

/** The pages of the joined team the window shows ("every": all joined
 *  teams), newest send first. Empty on Private and while the team's server is
 *  out of reach. On the team this computer hosts, these are the pages sent to
 *  the team; the ones in its own Spaces are in the local lists. */
export function shownJoinedTeamPages(
  libraries: JoinedTeamLibraries | undefined,
  team: TeamGroup | "every" | null,
): ShownTeamPage[] {
  if (!team) return [];
  const rows: ShownTeamPage[] = [];
  for (const joined of libraries?.teams ?? []) {
    const teamId = joined.team?.id;
    if (!teamId || joined.library.state !== "ready") continue;
    if (team !== "every" && team.key !== `team:${teamId}` && team.team?.id !== teamId) continue;
    rows.push(
      ...(joined.library.team_pages ?? []).map((page) => ({ page, teamId, space: null })),
      ...joined.library.spaces.flatMap((space) => space.pages.map((page) => ({ page, teamId, space: space.space.name }))),
    );
  }
  const seen = new Set<string>();
  return rows
    .filter((row) => !seen.has(row.page.id) && Boolean(seen.add(row.page.id)))
    .sort((a, b) => (Date.parse(b.page.published_at ?? "") || 0) - (Date.parse(a.page.published_at ?? "") || 0));
}

/** The shown team pages opened lately on this computer, newest first. One the
 *  team took back is left out, and a renamed one has its new name. */
export function useRecentTeamPages(libraries: JoinedTeamLibraries | undefined, team: TeamGroup | "every" | null): readonly { readonly id: string; readonly title: string; readonly teamId: string; readonly pageId: string; readonly visitedAt: number }[] {
  const visits = useRecentPageVisits();
  return useMemo(() => {
    const shown = new Map(shownJoinedTeamPages(libraries, team).map((row) => [recentTeamPageId(row.teamId, row.page.id), row] as const));
    return visits.flatMap(({ id, visitedAt }) => {
      const row = shown.get(id);
      return row ? [{ id, title: row.page.title, teamId: row.teamId, pageId: row.page.id, visitedAt }] : [];
    });
  }, [libraries, team, visits]);
}

/** The team's server answered that this person's link no longer works. */
function linkEnded(library: JoinedTeamLibraryState): boolean {
  return library.state === "unreachable" && library.reason === "link_ended";
}

/** The shown teams this computer joined whose pages cannot be read, and why. */
export function shownTeamsDown(
  why: "away" | "link_ended",
  libraries: JoinedTeamLibraries | undefined,
  team: TeamGroup | "every" | null,
): JoinedTeamLibraries["teams"] {
  if (!team) return [];
  return (libraries?.teams ?? []).filter(({ team: info, library }) =>
    Boolean(info?.id) && library.state === "unreachable" && linkEnded(library) === (why === "link_ended")
      && (team === "every" || team.key === `team:${info?.id}` || team.team?.id === info?.id));
}

/** Which joined teams' pages the window's side shows. The old browser sidebar
 *  has no switch, so it shows all joined teams. */
export function useShownJoinedSide(): TeamGroup | "every" | null {
  const scope = useScope();
  const [newSidebar] = useExperiment("new-sidebar");
  if (scope.team) return scope.team;
  // A team member's browser reads the team's server itself: it joined none.
  return isWebBuild() && !isTeamMemberMode() && !newSidebar ? "every" : null;
}

/** Whether Docs should wait or not say "No pages yet": the shown joined team
 *  is loading, cannot be read, or has pages. */
export function joinedTeamHoldsDocs(
  query: { readonly isPending: boolean; readonly data?: JoinedTeamLibraries },
  side: TeamGroup | "every" | null,
): boolean {
  if (side === null) return false;
  return query.isPending
    || shownTeamsDown("away", query.data, side).length > 0
    || shownTeamsDown("link_ended", query.data, side).length > 0
    || shownJoinedTeamPages(query.data, side).length > 0;
}

/**
 * A joined team's pages on its Home and Docs (UX-TEAM-MEMBER-6). They live on
 * the team's server, not in this library, so the local page lists never hold
 * them; without this the team's side read empty everywhere but Spaces.
 * Read-only rows: opening one shows the team's copy.
 */
export function JoinedTeamPages(props: {
  readonly variant: "home" | "docs" | "sidebar";
  readonly onOpenPage?: (teamId: string, pageId: string) => void;
}) {
  const { t } = useTranslation();
  const side = useShownJoinedSide();
  const query = useJoinedTeamLibrary({ enabled: side !== null });
  return (
    <>
      {shownTeamsDown("link_ended", query.data, side).map(({ team }) => (
        <p className="team-library-unreachable" role="status" key={team?.id}>
          {t("team.joinedLinkEnded", { team: teamName(team, t("team.unnamed")) })}
        </p>
      ))}
      <JoinedTeamPageRows {...props} />
    </>
  );
}

function JoinedTeamPageRows({
  variant,
  onOpenPage,
}: {
  readonly variant: "home" | "docs" | "sidebar";
  readonly onOpenPage?: (teamId: string, pageId: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const side = useShownJoinedSide();
  const query = useJoinedTeamLibrary({ enabled: side !== null });
  if (side === null) return null;
  if (shownTeamsDown("away", query.data, side).length > 0) {
    return (
      <div className="team-library-unreachable" role="status">
        <span>{t("team.joinedUnreachable")}</span>
        <button type="button" className="spaces-quiet-action" onClick={() => void query.refetch()}>{t("team.joinedRetry")}</button>
      </div>
    );
  }
  const rows = shownJoinedTeamPages(query.data, side);
  if (rows.length === 0) return null;
  const meta = (row: ShownTeamPage) => {
    const at = Math.floor((Date.parse(row.page.published_at ?? "") || 0) / 1000);
    return [
      row.space ?? t("team.joinedWholeTeam"),
      row.page.published_by?.name?.trim() || null,
      at > 0 ? formatTimeAgo(at, locale) : null,
    ].filter(Boolean).join(" · ");
  };
  if (variant === "sidebar") {
    return (
      <ul className="notes-page-list notes-inventory-root-pages" aria-label={t("team.joinedPagesTitle")}>
        {rows.map((row) => (
          <li key={row.page.id}>
            <button type="button" className="notes-page-button notes-inventory-page" title={row.page.title} disabled={!onOpenPage} onClick={() => onOpenPage?.(row.teamId, row.page.id)}>
              <PageIcon size={16} />
              <span className="notes-page-title">{row.page.title}</span>
            </button>
          </li>
        ))}
      </ul>
    );
  }
  if (variant === "docs") {
    return (
      <section data-testid="joined-team-pages" aria-labelledby="joined-team-pages-title">
        <h2 className="section-list-label" id="joined-team-pages-title">{t("team.joinedPagesTitle")}</h2>
        <ul className="section-list-pages" aria-labelledby="joined-team-pages-title">
          {rows.map((row) => (
            <li key={row.page.id}>
              <button
                type="button"
                className="section-list-page"
                title={row.page.title}
                disabled={!onOpenPage}
                onClick={() => onOpenPage?.(row.teamId, row.page.id)}
              >
                <span className="section-list-page-title">{row.page.title}</span>
                <span className="section-list-page-time">{meta(row)}</span>
              </button>
            </li>
          ))}
        </ul>
      </section>
    );
  }
  return (
    <section className="wiki-new-pages" data-testid="joined-team-pages" aria-labelledby="joined-team-pages-title">
      <header className="wiki-new-pages-header">
        <h2 id="joined-team-pages-title">{t("team.joinedPagesTitle")}</h2>
      </header>
      <ul>
        {rows.slice(0, HOME_RECENT_LISTED).map((row) => (
          <li key={row.page.id}>
            <button
              type="button"
              className="wiki-new-pages-row"
              disabled={!onOpenPage}
              onClick={() => onOpenPage?.(row.teamId, row.page.id)}
            >
              <span className="wiki-new-pages-head">
                <PageIcon className="wiki-new-pages-icon" size={16} />
                <span className="wiki-new-pages-title" title={row.page.title}>{row.page.title}</span>
              </span>
              <span className="wiki-new-pages-by">{meta(row)}</span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** How many joined team pages to include in the Docs tree's total. */
export function useShownJoinedPageCount(): number | null {
  const side = useShownJoinedSide();
  const library = useJoinedTeamLibrary({ enabled: side !== null });
  // Still being fetched: no number yet, so the Docs count is not shown short.
  if (side !== null && library.isPending) return null;
  return shownJoinedTeamPages(library.data, side).length;
}
