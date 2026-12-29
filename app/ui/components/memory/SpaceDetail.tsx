// SPDX-License-Identifier: AGPL-3.0-only
import type { SettingsSection } from "./settings/SettingsSidebar";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  confirmSpace,
  deleteSpace,
  getSpace,
  listPages,
  updateSpace,
  type Space,
} from "../../lib/tauri";
import { SpaceBrief } from "./space-detail/SpaceBrief";
import { SpaceProjectContent } from "./space-detail/SpaceProjectContent";
import { SpaceDossierHeader } from "./space-detail/SpaceDossierHeader";
import { RepoWikiButton } from "./space-detail/RepoWikiButton";
import { SPACE_DETAIL_KEY_COPY, type SpaceDetailCopy } from "./space-detail/copy";
import {
  PAGE_FETCH_LIMIT,
} from "./space-detail/model";
import { useUnobstructedContentWidth } from "./useUnobstructedContentWidth";
import { ShareDialog } from "./sharing/ShareDialog";
import { useCanShare } from "./sharing/team";
import { SharedWithLine } from "./sharing/SharedWithLine";
import { SpaceRecentChanges } from "./space-detail/SpaceRecentChanges";
import { shareOfSpace, spaceShare, useShares } from "./sharing/sharing";
import { SpaceRulesAsk } from "./skills/SpaceRulesAsk";
import { SpaceAppliesHere } from "./skills/SpaceAppliesHere";
import { RepoMark } from "./spaces/RepoMark";
import "./space-detail/space-detail-header.css";
import "./space-detail/space-detail.css";
import "./pages/pageActions.css";
import { isWebBuild } from "../../web/runtime";
import { isTeamMemberMode } from "../../web/team";
import { useTeamAccess } from "../../web/teamAccess";

export type SpaceDetailProps = {
  readonly copy?: SpaceDetailCopy;
  readonly onBack: () => void;
  readonly onSpaceDeleted?: (spaceId: string) => void;
  readonly onSpaceLoaded?: (space: Space) => void;
  readonly onSpaceRenamed?: (space: Pick<Space, "id" | "name">) => void;
  readonly onReviewAll?: () => void;
  /** Opens the big map on this Space alone, with its regions drawn. */
  readonly onOpenGraph?: (space: string) => void;
  readonly onCreatePage?: (space: string) => void;
  readonly onSelectPage: (pageId: string) => void;
  readonly onOpenMemory?: (sourceId: string) => void;
  readonly onRegisterFlush?: (flush: (() => Promise<boolean>) | null) => void;
  /** Opens Settings, where the name people see is changed. */
  readonly onOpenSettings?: (section?: SettingsSection) => void;
  /** Opens the Rules or the Skills page; without it the Space page leaves "Applies here" out. */
  readonly onOpenSection?: (section: "rules" | "skills") => void;
  readonly onOpenSkill?: (name: string) => void;
  readonly spaceName: string;
};

function SpaceDossierFrame({ children }: { readonly children: ReactNode }) {
  const frameRef = useUnobstructedContentWidth<HTMLElement>("--space-unobstructed-width", true);
  return <article ref={frameRef} className="space-dossier">{children}</article>;
}

export default function SpaceDetail({
  copy = SPACE_DETAIL_KEY_COPY,
  onBack,
  onSpaceDeleted,
  onSpaceLoaded,
  onSpaceRenamed,
  onReviewAll,
  onOpenGraph,
  onCreatePage,
  onSelectPage,
  onOpenMemory,
  onRegisterFlush,
  onOpenSettings,
  onOpenSection,
  onOpenSkill,
  spaceName,
}: SpaceDetailProps) {
  const web = isWebBuild();
  const teamAccess = useTeamAccess();
  const canShare = useCanShare();
  const queryClient = useQueryClient();
  const shares = useShares();
  const [sharing, setSharing] = useState(false);
  const spaceQuery = useQuery({
    queryKey: ["space", spaceName],
    queryFn: () => getSpace(spaceName),
    refetchInterval: 5_000,
  });
  const pagesQuery = useQuery({
    queryKey: ["space-pages", spaceName],
    queryFn: () => listPages("active", spaceName, PAGE_FETCH_LIMIT),
    refetchInterval: 10_000,
  });
  const reportedSpaceIdRef = useRef<string | null>(null);
  const identityFlushRef = useRef<(() => Promise<boolean>) | null>(null);
  const registerIdentityFlush = useCallback((flush: (() => Promise<boolean>) | null) => { identityFlushRef.current = flush; }, []);
  const flushSpace = useCallback(async () => {
    if (identityFlushRef.current && !await identityFlushRef.current()) return false;
    return true;
  }, []);

  useEffect(() => {
    onRegisterFlush?.(flushSpace);
    return () => onRegisterFlush?.(null);
  }, [flushSpace, onRegisterFlush]);

  useEffect(() => {
    const space = spaceQuery.data;
    if (!space || reportedSpaceIdRef.current === space.id) return;
    reportedSpaceIdRef.current = space.id;
    onSpaceLoaded?.(space);
  }, [onSpaceLoaded, spaceQuery.data]);

  const invalidateSpaceQueries = () => {
    queryClient.invalidateQueries({ queryKey: ["space", spaceName] });
    queryClient.invalidateQueries({ queryKey: ["spaces"] });
    queryClient.invalidateQueries({ queryKey: ["space-memories", spaceName] });
    queryClient.invalidateQueries({ queryKey: ["space-entities", spaceName] });
    queryClient.invalidateQueries({ queryKey: ["space-pages", spaceName] });
    queryClient.invalidateQueries({ queryKey: ["memories"] });
  };

  const renameMutation = useMutation({
    mutationFn: ({ newName, description }: { readonly newName: string; readonly description?: string }) =>
      updateSpace(spaceName, newName, description),
    onSuccess: (updatedSpace, variables) => {
      // Seed the renamed route before it renders, keeping the inline draft mounted.
      queryClient.setQueryData(["space", spaceName], updatedSpace);
      queryClient.setQueryData(["space", updatedSpace.name], updatedSpace);
      invalidateSpaceQueries();
      if (variables.newName !== spaceName) {
        onSpaceRenamed?.({ id: updatedSpace.id, name: updatedSpace.name });
        if (!onSpaceRenamed) onBack();
      }
    },
  });
  const deleteMutation = useMutation({
    mutationFn: () => deleteSpace(spaceName),
    onSuccess: () => {
      invalidateSpaceQueries();
      if (spaceQuery.data && onSpaceDeleted) {
        // The owner replaces the deleted route directly. Running the ordinary
        // back flush afterward would target a Space that no longer exists.
        onSpaceDeleted(spaceQuery.data.id);
        return;
      }
      onBack();
    },
  });
  const confirmMutation = useMutation({
    mutationFn: () => confirmSpace(spaceName),
    onSuccess: invalidateSpaceQueries,
  });

  if (spaceQuery.isPending) {
    return <p className="space-dossier-state" role="status">{copy.loading}</p>;
  }
  if (spaceQuery.isError) {
    return <p className="space-dossier-state" role="alert">{copy.loadError}</p>;
  }
  if (!spaceQuery.data) {
    return <p className="space-dossier-state">{copy.notFound}</p>;
  }

  const space = spaceQuery.data;
  const pages = pagesQuery.data ?? [];
  const mutationError = renameMutation.isError || deleteMutation.isError || confirmMutation.isError;
  const share = spaceShare(shares.data, space.name);

  return (
    <SpaceDossierFrame>
      <SpaceDossierHeader
        key={space.id}
        leadingAction={web ? undefined : <RepoWikiButton space={space.name} />}
        shared={!web && share !== undefined}
        sharedLine={<>{!web && share ? <SharedWithLine share={share} onOpen={() => setSharing(true)} /> : null}<span className="space-dossier-repo"><RepoMark space={space.name} named /></span></>}
        onRegisterFlush={registerIdentityFlush}
        actions={{
          onBack,
          onDelete: () => {
            deleteMutation.mutate();
          },
          onKeep: () => confirmMutation.mutate(),
          onReviewAll,
          onOpenGraph: onOpenGraph ? () => onOpenGraph(space.name) : undefined,
          onShare: canShare || share ? () => setSharing(true) : undefined,
          onCreatePage: () => onCreatePage?.(space.name),
          onSaveIdentity: async ({ name, description }) => {
            await renameMutation.mutateAsync({ newName: name, description });
          },
        }}
        copy={copy}
        mutationError={mutationError}
        space={space}
        hostedForTeam={share?.hosted === true}
      />

      <SpaceRulesAsk space={space} onOpenPage={onSelectPage} />
      <SpaceBrief spaceName={space.name} />
      {onOpenSection && <SpaceAppliesHere space={space.name} pages={pages} onOpenPage={onSelectPage} onOpenSection={onOpenSection} onOpenSkill={onOpenSkill ?? (() => onOpenSection("skills"))} />}
      {((!web && share) || (isTeamMemberMode() && !teamAccess.teamLibrary)) && <SpaceRecentChanges space={space.name} shares={shares.data} onOpenPage={onSelectPage} />}
      <SpaceProjectContent
        key={`${space.id}:${space.name}`}
        copy={copy}
        spaceId={space.id}
        spaceName={space.name}
        // Only once it is known that nobody else is in this Space.
        onOpenMemory={shares.data && !shareOfSpace(shares.data, space.name) && !isTeamMemberMode() ? onOpenMemory : undefined}
        pages={pages}
        // An empty Space waits for who shares it, so "No pages yet" never flashes over its saves.
        pagesPending={pagesQuery.isPending || (pagesQuery.isSuccess && pages.length === 0 && shares.isPending)}
        pagesError={pagesQuery.isError || (pages.length === 0 && shares.isError && !shares.data)}
        onRetryPages={() => { void pagesQuery.refetch(); if (shares.isError) void shares.refetch(); }}
        onSelectPage={onSelectPage}
        shares={shares.data}
      />
      {sharing && (
        <ShareDialog
          kind="space"
          target={space.name}
          title={space.name}
          onClose={() => setSharing(false)}
          onOpenSettings={onOpenSettings}
        />
      )}
    </SpaceDossierFrame>
  );
}
