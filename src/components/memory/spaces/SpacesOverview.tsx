import { useHostedSpaceNames } from "./useHostedSpaces";
import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import {
  confirmSpace,
  createSpace,
  deleteSpace,
  listSpaces,
  reorderSpace,
  teamLibraryCreateSpace,
  toggleSpaceStarred,
  updateSpace,
  type Space,
} from "../../../lib/tauri";
import { readAssetLens, writeAssetLens, type AssetLens } from "../../../lib/assetLens";
import { isKnowledgePage, listAllActivePages } from "../pages/listAllPages";
import { Funnel } from "@phosphor-icons/react";
import { AssetLensToggle } from "../assets/AssetLensToggle";
import { JoinSharedDialog } from "../sharing/JoinSharedDialog";
import { useScope } from "../team/scope";
import { PeopleIcon } from "../sharing/SharedWithLine";
import { SHARES_KEY, groupTeamSpaces, teamLabel, useShares } from "../sharing/sharing";
import { TEAM_KEY, TEAM_LIBRARY_SPACES_KEY, useTeamLibrarySpaces } from "../sharing/team";
import { ConfirmedSpaces } from "./ConfirmedSpaces";
import { SpaceEditor } from "./SpaceEditor";
import { SuggestedSpaces } from "./SuggestedSpaces";
import { filterSpaces, sortConfirmedSpaces, sortSuggestedSpaces } from "./spaceHelpers";
import type { SpaceRowAction, SpacesOverviewProps } from "./spacesTypes";
import "../assets/assetCards.css";
import "../pages/pageActions.css";
import "../pages/sectionList.css";
import "./spaces.css";
import "./spacesInventory.css";
import { useTeamAccess } from "../../../web/teamAccess";
import { isWebBuild } from "../../../web/runtime";
import { isTeamMemberMode } from "../../../web/team";
import { useExperiment } from "../../../lib/experiments";
import { JoinedTeamLibraryGroups, useJoinedTeamLibrary } from "../team/joinedLibrary";
import "../team/joinedLibrary.css";

const DEPENDENT_QUERY_KEYS = [
  "spaces",
  "spaces-page-counts",
  "pages",
  "sidebar-space-page-counts",
  "space",
  "space-pages",
  "space-memories",
  "space-entities",
  "memories",
] as const;

function assertNever(value: never): never {
  throw new TypeError(`Unsupported spaces action: ${String(value)}`);
}

async function runAction(action: SpaceRowAction): Promise<void> {
  switch (action.kind) {
    case "confirm":
      await confirmSpace(action.space.name);
      return;
    case "create":
      await createSpace(action.value.name, action.value.description);
      return;
    case "delete":
      await deleteSpace(action.space.name);
      return;
    case "rename":
      await updateSpace(action.space.name, action.value.name, action.space.description ?? undefined);
      return;
    case "reorder":
      await reorderSpace(action.space.name, action.target.sort_order);
      return;
    case "star":
      await toggleSpaceStarred(action.space.name);
      return;
    default:
      return assertNever(action);
  }
}

function actionKey(action: SpaceRowAction): string {
  return action.kind === "create" ? "create" : action.space.id;
}

export function SpacesOverview(props: SpacesOverviewProps) {
  const web = isWebBuild();
  const access = useTeamAccess();
  const readOnlyMember = access.member && access.writable.length === 0;
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [joining, setJoining] = useState(false);
  const [filter, setFilter] = useState("");
  const [lens, setLens] = useState<AssetLens>(() => readAssetLens("spaces"));
  const [creating, setCreating] = useState(false);
  const [lastGood, setLastGood] = useState<readonly Space[] | null>(null);
  const [pendingIds, setPendingIds] = useState<readonly string[]>([]);
  const [mutationFailed, setMutationFailed] = useState(false);
  const pendingRef = useRef(new Set<string>());
  const query = useQuery({ queryKey: ["spaces"], queryFn: listSpaces });
  const shares = useShares();
  const joinedLibrary = useJoinedTeamLibrary();
  const scope = useScope();
  const [newSidebar] = useExperiment("new-sidebar");
  const teamLibraryQuery = useTeamLibrarySpaces({ enabled: Boolean(scope.team?.hosted) });
  const pagesQuery = useQuery({
    queryKey: ["spaces-page-counts"],
    queryFn: listAllActivePages,
  });
  const hostedSpaces = useHostedSpaceNames();
  const pageCounts = useMemo(() => {
    // Until the list has loaded there is no count to show: null, never a wrong 0.
    if (pagesQuery.data === undefined) return null;
    const counts = new Map<string, number>();
    for (const page of pagesQuery.data) {
      if (!isKnowledgePage(page)) continue;
      const spaceName = page.space === undefined ? page.domain?.trim() : page.space?.trim();
      if (spaceName === undefined || spaceName.length === 0) continue;
      // Space names are case-sensitive: "wenlan" and "Wenlan" are two Spaces,
      // and opening one lists only its own pages, so its card counts the same.
      counts.set(spaceName, (counts.get(spaceName) ?? 0) + 1);
    }
    return counts;
  }, [pagesQuery.data]);

  useEffect(() => {
    if (query.data !== undefined) setLastGood(query.data);
  }, [query.data]);

  useEffect(() => {
    if (props.createIntent !== true) return;
    if (!readOnlyMember) setCreating(true);
    props.onCreateIntentHandled?.();
  }, [props.createIntent, props.onCreateIntentHandled, readOnlyMember]);

  const execute = async (action: SpaceRowAction, key: string): Promise<boolean> => {
    try {
      // A team-side Space belongs to the team library, whether the server is
      // this computer or elsewhere. It must not first become a private Space.
      if (action.kind === "create" && scope.team?.owner) {
        await teamLibraryCreateSpace(action.value.name, false);
        await Promise.all([
          queryClient.invalidateQueries({ queryKey: TEAM_KEY }),
          queryClient.invalidateQueries({ queryKey: TEAM_LIBRARY_SPACES_KEY }),
          queryClient.invalidateQueries({ queryKey: SHARES_KEY }),
        ]);
        setCreating(false);
        return true;
      }
      await runAction(action);
      switch (action.kind) {
        case "create":
          setCreating(false);
          break;
        case "delete":
          props.onSpaceDeleted?.(action.space.id);
          break;
        case "rename":
          props.onSpaceRenamed?.({ id: action.space.id, name: action.value.name });
          break;
        case "confirm":
        case "reorder":
        case "star":
          break;
        default:
          assertNever(action);
      }
      await Promise.all(DEPENDENT_QUERY_KEYS.map((key) => queryClient.invalidateQueries({ queryKey: [key] })));
      return true;
    } catch {
      setMutationFailed(true);
      return false;
    } finally {
      pendingRef.current.delete(key);
      setPendingIds(Array.from(pendingRef.current));
    }
  };

  const submit = (action: SpaceRowAction): Promise<boolean> => {
    if (action.kind === "create" && readOnlyMember) return Promise.resolve(false);
    const key = actionKey(action);
    if (pendingRef.current.has(key)) return Promise.resolve(false);
    pendingRef.current.add(key);
    setPendingIds(Array.from(pendingRef.current));
    setMutationFailed(false);
    return execute(action, key);
  };

  const handleLensChange = (next: AssetLens): void => {
    setLens(next);
    writeAssetLens("spaces", next);
  };

  const allSpaces = query.data ?? lastGood ?? [];
  // Only the side the window shows: Private or one team, never both.
  const suggested = filterSpaces(sortSuggestedSpaces(allSpaces), filter).filter((space) => scope.inScope(space.name));
  const confirmed = filterSpaces(sortConfirmedSpaces(allSpaces), filter).filter((space) => scope.inScope(space.name));
  const { own: ownConfirmed, groups: teamGroups } = scope.teams.length > 0
    ? { own: confirmed, groups: [] }
    : groupTeamSpaces(confirmed, shares.data);
  const scopedWeb = web && !isTeamMemberMode() && newSidebar;
  const hasJoinedTeams = (joinedLibrary.data?.teams ?? []).some(({ team }) => !scopedWeb
    || (!!scope.team && !scope.team.hosted && (scope.team.key === `team:${team?.id}` || scope.team.team?.id === team?.id)));
  const hasFilter = filter.trim().length > 0;
  const noResults = hasFilter && suggested.length === 0 && confirmed.length === 0;
  const pendingCreate = pendingIds.includes("create");
  const teamLibrarySpaces = (teamLibraryQuery.data ?? []).filter((space) =>
    space.name.toLocaleLowerCase().includes(filter.trim().toLocaleLowerCase()),
  );

  return (
    <div className="spaces-overview">
      <header className={web ? "section-list-header mb-5" : undefined}>
        <h1 className={web ? undefined : "sr-only"}>{props.labels.title}</h1>
      </header>
      <div className="spaces-overview-header collection-toolbar">
        <label className="spaces-filter collection-search">
          <Funnel size={18} aria-hidden="true" />
          <input
            className="collection-search-input"
            type="search"
            aria-label={props.labels.filterLabel}
            value={filter}
            placeholder={props.labels.filterPlaceholder}
            onChange={(event) => setFilter(event.currentTarget.value)}
          />
        </label>
        <div className="spaces-header-actions collection-toolbar-actions">
          <AssetLensToggle value={lens} onChange={handleLensChange} />
          <SuggestedSpaces
            spaces={suggested}
            readOnly={readOnlyMember}
            labels={props.labels}
            pendingIds={pendingIds}
            onSelect={props.onSelectSpace}
            onKeep={(space) => submit({ kind: "confirm", space })}
            onDiscard={(space) => submit({ kind: "delete", space })}
          />
          {/* Joining a shared folder is Private's. New makes a Space on the
              side shown: a team's comes from its server, so only the team's
              owner makes one there. */}
          {!web && !scope.team && (
            <button type="button" className="spaces-join-action collection-control" onClick={() => setJoining(true)}>
              <PeopleIcon className="spaces-join-icon" />
              {t("sharing.joinEntry")}
            </button>
          )}
          {!readOnlyMember && (!scope.team || scope.team.owner) && (
            <button type="button" className="page-create-action spaces-new-action collection-control collection-control--primary" onClick={() => setCreating(true)}>
              {props.labels.newSpace}
            </button>
          )}
        </div>
      </div>
      {!web && joining ? (
        <JoinSharedDialog
          only="folder"
          onClose={() => setJoining(false)}
          onJoined={(kind, target) => {
            setJoining(false);
            props.onSharedJoined?.(kind, target);
          }}
        />
      ) : null}
      {creating && !readOnlyMember ? (
        <SpaceEditor
          labels={props.labels}
          spaces={allSpaces}
          showDescription
          submitLabel={props.labels.create}
          pending={pendingCreate}
          onCancel={() => setCreating(false)}
          onSubmit={(value) => submit({ kind: "create", value })}
        />
      ) : null}
      {query.isPending && lastGood === null ? <p className="spaces-state">{props.labels.loading}</p> : null}
      {query.isError ? (
        <div className="spaces-error" role="alert">
          <span>{props.labels.loadError}</span>
          <button className="spaces-quiet-action" onClick={() => void query.refetch()}>{props.labels.retry}</button>
        </div>
      ) : null}
      {mutationFailed ? <p className="spaces-error" role="alert">{props.labels.mutationError}</p> : null}
      {query.isPending && lastGood === null ? null : (
        <>
          {ownConfirmed.length > 0 || teamGroups.length === 0 ? (
          <div className={teamGroups.length > 0 || hasJoinedTeams ? "spaces-team-group" : undefined}>
            {teamGroups.length > 0 || hasJoinedTeams ? <h2 className="spaces-group-title">{t("team.groupMine")}</h2> : null}
          <ConfirmedSpaces
            hostedSpaces={hostedSpaces}
            spaces={ownConfirmed}
            readOnly={readOnlyMember}
            allSpaces={allSpaces}
            labels={readOnlyMember ? { ...props.labels, noConfirmed: t("spaces.overview.memberEmpty") } : props.labels}
            filter={filter}
            noResults={noResults}
            pageCounts={pageCounts}
            pendingIds={pendingIds}
            lens={lens}
            onSelect={props.onSelectSpace}
            onStar={(space) => submit({ kind: "star", space })}
            onRename={(space, value) => submit({ kind: "rename", space, value })}
            onReorder={(space, target) => submit({ kind: "reorder", space, target })}
            onDelete={(space) => submit({ kind: "delete", space })}
          />
          </div>
          ) : null}
          <JoinedTeamLibraryGroups onOpenPage={props.onOpenTeamPage} />
          {teamGroups.map((group) => (
            <div key={group.key} className="spaces-team-group">
              <h2 className="spaces-group-title">{teamLabel(t, group.team)}</h2>
          <ConfirmedSpaces
            hostedSpaces={hostedSpaces}
            spaces={group.spaces}
            readOnly={readOnlyMember}
            allSpaces={allSpaces}
            labels={props.labels}
            filter={filter}
            noResults={false}
            pageCounts={pageCounts}
            pendingIds={pendingIds}
            lens={lens}
            onSelect={props.onSelectSpace}
            onStar={(space) => submit({ kind: "star", space })}
            onRename={(space, value) => submit({ kind: "rename", space, value })}
            onReorder={(space, target) => submit({ kind: "reorder", space, target })}
            onDelete={(space) => submit({ kind: "delete", space })}
          />
            </div>
          ))}
          {scope.team?.hosted && teamLibrarySpaces.length > 0 ? (
            <div className="spaces-team-group">
              <h2 className="spaces-group-title">{teamLabel(t, scope.team.team)}</h2>
              <div className="spaces-rows" aria-label={props.labels.confirmedHeading}>
                {teamLibrarySpaces.map((space) => (
                  <button
                    key={space.id}
                    type="button"
                    className="spaces-quiet-action"
                    onClick={() => props.onSelectSpace(space.name)}
                  >
                    {space.name}
                  </button>
                ))}
              </div>
            </div>
          ) : null}
          {/* A narrow window has no room for it in the header row. */}
          {!web && !scope.team && (
            <button type="button" className="spaces-join-row spaces-quiet-action" onClick={() => setJoining(true)}>
              <PeopleIcon className="spaces-join-icon" />
              {t("sharing.joinEntry")}
            </button>
          )}
        </>
      )}
    </div>
  );
}
