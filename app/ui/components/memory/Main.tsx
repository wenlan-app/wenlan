// SPDX-License-Identifier: AGPL-3.0-only
import { createPortal } from "react-dom";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { SearchModal } from "./SearchModal";
import { isInputCompositionActive } from "../../lib/inputComposition";
import { RecentlyOpened, type RecentSearchItem } from "./RecentlyOpened";
import { ArrowLeft, ArrowRight, X } from "@phosphor-icons/react";
import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { listen } from "@tauri-apps/api/event";
import type { TrayPanelTarget } from "../TrayPanel";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { teamLabel } from "./sharing/sharing";
import {
  listMemoriesRich,
  getAiMemoryImport,
  getAiMemorySources,
  getSpaceFolders,
  listSpaces,
  listThings,
  openSearchResult as openSearchResultTarget,
  searchConversations,
  searchEntities,
  searchPages,
  takeRemotePairingLink,
  takeOpenLink,
  type OpenLinkTarget,
  type Page,
  type SearchResult,
  type Space,
  type MemoryProject, type MemoryTopic,
} from "../../lib/tauri";
import { reloadWindow } from "../../lib/reloadWindow";
import { useExperiment } from "../../lib/experiments";
import { setPendingPairingCode } from "../../lib/pairingLink";
import { confirmAction } from "../../lib/confirmAction";
import { MAIN_HEADER_HEIGHT, mainHeaderLeftInset } from "../../lib/windowChrome";
import ActivityFeed from "./ActivityFeed";
import { useSearch } from "../../hooks/useSearch";
import EntityDetail from "./EntityDetail";
import MemoryStream from "./MemoryStream";
import { MemoryProjectHeading, MemoryProjectTiles, MemoryTopicTiles, MemoryViewSwitch, projectKey, sourcesIn } from "./MemoryProjects";
import MemorySources, { MemorySourceFilters, MemoryLeftOut } from "./MemorySources";
import type { SortMode } from "./MemoryStream";
import { FirstUseGuide } from "../onboarding/FirstUseGuide";
import { useGettingStartedState } from "../onboarding/useGettingStartedState";
import { TabIntro, type IntroTab } from "../onboarding/TabIntro";
import { ExampleWikiBanner, useExampleWikiSwitch } from "../onboarding/ExampleWikiBanner";
import { exampleWikiActive, useExampleWikiActive } from "../../lib/exampleWiki/mode";
import { showExampleWikiReadOnly } from "../../lib/exampleWiki/invoke";
import { setStartIntent } from "../onboarding/startIntent";
import AtlasView from "./AtlasView";
import { SearchResults, matchesAllWords, matchingThings } from "./SearchResults";
import { ARCHIVED_PAGES_QUERY_KEY, EXPLICIT_BROWSE_QUERY_POLICY, isKnowledgePage, listAllArchivedPagesExplicitBrowse } from "./pages/listAllPages";
import { THINGS_QUERY_KEY } from "./pages/WorkingOn";
import MemoryDetail from "./MemoryDetail";
import PageDetail from "./PageDetail";
import DistillReviewPanel from "./DistillReviewPanel";
import SettingsPage from "./SettingsPage";
import { ImportView } from "./ImportView";
import { OrganizeActionsContext, type OrganizeActions } from "./askAi/TurnIntoPages";
import { SetupWizard } from "../SetupWizard";
import Sidebar, { SidebarToggleButton } from "./Sidebar";
import SettingsSidebar from "./settings/SettingsSidebar";
import SpaceDetail from "./SpaceDetail";
import { ThingDetail } from "./things/ThingDetail";
import { SpacesOverview } from "./spaces";
import { SCOPE_PRIVATE, ScopeBlockedNotice, ScopeProvider, scopeBlocked, useShownScope } from "./team/scope";
import { shownJoinedTeamPages, shownTeamsDown, teamName, useJoinedTeamLibrary, useRecentTeamPages } from "./team/joinedLibrary";
import { ScopeSwitcher } from "./team/ScopeSwitcher";
import { TeamJoinedPage } from "./team/TeamJoinedPage";
import { PagesOverview } from "./pages/PagesOverview";
import { SectionListPage, type DirectoryTab } from "./pages/SectionListPage";
import { RuleTabView, SkillTabView } from "./skills/TileTabView";
import { sideTileListMemory, TileListMemoryContext, type TileListMemory } from "./skills/tileListMemory";
import { useHomeRetired } from "./pages/homeRetired";
import { forgetParkedSides, NO_KEPT_SIDES, pruneStalePages, pruneStaleRightGroup, readBack, readCurrentView, readOpenTabs, readParkedSides, readRightGroup, rememberBack, rememberCurrentView, rememberOpenTabs, rememberParkedSides, rememberRightGroup, type KeptRightGroup, type KeptSide, type KeptSides, type KeptTab } from "../../lib/currentView";
import { ActivityAsks, useActivityNeedsYou } from "./activity/ActivityAsks";
import { LinkedVaultKept } from "./sources/LinkedVaultKept";
import { folderSection, pageSection, spaceLayout, type PageSection } from "./pages/pageSections";
import { SPACE_FOLDERS_QUERY_KEY } from "./pages/SpaceFoldersPrompt";
import { listAllActivePages } from "./pages/listAllPages";
import { SHELL_PAGES_QUERY_KEY } from "../../lib/pagesKeepUp";
import { openPageMapOnVisit } from "./page/usePageInspectorSession";
import { WikiWorkspace } from "./pages/WikiWorkspace";
import { WIKI_DIRECTORY_ID, WikiDirectory, type WikiInventoryMode } from "./pages/WikiDirectory";
import { useLibraryInventory } from "./pages/useLibraryInventory";
import { SecondaryNoteGroup, type ParkedNoteGroup, type SecondaryNoteGroupHandle } from "./pages/SecondaryNoteGroup";
import { focusGroup, NoteTabs } from "./pages/NoteTabs";
import { AboutYouView } from "./about/AboutYouView";
import { isNoteView, isTabView, isTileView, matchesNote, noteId, noteReadingKey, keepNoteTab, noteReadingPositionsFor, openPreviewNoteTab, promoteNoteTab, reorderNoteTab, tileTabKey, upsertNoteTab, type NoteTab, type NoteView, type PageTab, type TabView, type TileView } from "./pages/noteTabState";
import { EntitiesView } from "./entities/EntitiesView";
import {
  PageDraftEditor,
  type PageDraftEditorHandle,
} from "./pages/PageDraftEditor";
import SourcesView from "./SourcesView";
import { SourceDocumentPage } from "./sources/SourceDocumentReader";
import { WorkspaceReadingHostContext } from "./navigation/WorkspacePaneHost";
import type { SourceLibraryState } from "./sources/SourceLibrary";
import AboutWenlanDialog from "./AboutWenlanDialog";
import PairingApprovalDialog from "./PairingApprovalDialog";
import RemoteAccessNotifier from "./RemoteAccessNotifier";
import { searchResultTarget } from "../../lib/searchResultTarget";
import { renamePinnedPage } from "./navigation/pinnedPages";
import { forgetRecentPage, isRecentTeamPageId, readRecentPageHistory, recentTeamPageId, recordRecentPageVisit, renameRecentPage } from "../../lib/recentPages";
import { deleteRecentSpace, readRecentSpaceHistory, recordRecentSpaceVisit, renameRecentSpace } from "../../lib/recentSpaces";
import { createSpaceDetailCopy, createSpacesOverviewLabels } from "./navigation/copy";
import { activeNavigationForView, navigationForSection, withoutOpenChange, type View } from "./navigation/viewState";
import { ReviewEnvironmentBadge } from "./navigation/ReviewEnvironmentBadge";
import QuickCaptureScrim from "./QuickCaptureScrim";
import QuickCapture from "../QuickCapture";
import { usePersonReadRefused } from "../../web/NotConnectedNote";
import { parseOpenTarget } from "../../web/openTarget";
import { HELD_SKILLS_KEY, LOCAL_SKILLS_KEY } from "./skills/FindSkillsView";
import { RULES_OVERVIEW_QUERY_KEY, RULES_REVIEW_QUERY_KEY } from "./skills/useRulesSetup";
import { useResponsiveSidebar } from "./navigation/useResponsiveSidebar";
import { SidebarResizeHandle } from "./navigation/SidebarResizeHandle";
import { useAutoCompactSidebar } from "./navigation/useAutoCompactSidebar";
import { WorkspaceDemandContext } from "./navigation/workspaceDemand";
import {
  readSidebarPreferences,
  writeSidebarPreferences,
  type SidebarPreferences,
} from "./navigation/navigationPreferences";
import { ContextBrowser } from "./navigation/ContextBrowser";
import { useLaunchPinFill } from "../../lib/launchPinFill";
import type { MarkdownEditorSelection } from "./editor/MarkdownEditor";
import { NoteTabDragProvider } from "./pages/NoteTabDragProvider";
import type { NoteTabDrop } from "./pages/noteTabDragContext";
import { useViewScroll } from "./navigation/useViewScroll";
import { WorkspaceNavigationProvider } from "./navigation/WorkspaceNavigation";
import { WorkspacePaneHostContext, WorkspaceDocumentToolsHostContext, SharedWikiInspectorContext } from "./navigation/WorkspacePaneHost";
import { ReferenceNavigationProvider } from "./links/ReferenceNavigationContext";
import "./navigation/navigation-shell.css";
import "./assets/collectionToolbar.css";
import { folderScope, inventoryFolderPath, pageFolderPath } from "./pages/pageInventory";
import { followFolderInView, onFolderMove } from "./pages/folderMoves";
import { FindSkillsView } from "./skills/FindSkillsView";
import { useSavedRulesPageIds } from "./skills/useSavedRulesPages";
import { isTeamMemberMode } from "../../web/team";
import { isWebBuild } from "../../web/runtime";
import { useTeamAccess } from "../../web/teamAccess";

interface MainProps {
  initialView?: View;
  initialMemoryId?: string | null;
  initialPageId?: string | null;
  onBackFromDetail?: () => void;
  onRegisterQuitGuard?: (guard: (() => Promise<boolean>) | null) => void;
}
function scrollDestinationKey(view: View): string {
  switch (view.kind) {
    case "graph":
      return `graph:${view.focusPageId ?? (view.focusThingId ? `thing:${view.focusThingId}` : view.focusSpace ? `space:${view.focusSpace}` : view.replay ? `replay:${view.replay}` : "all")}`;
    case "source-document":
      return JSON.stringify(["source-document", view.file.source, view.file.source_id, view.file.space ?? null]);
    case "entity":
      return `entity:${view.entityId}`;
    case "memory":
      return `memory:${view.sourceId}`;
    case "page":
      return `page:${view.pageId}`;
    case "skill-tile":
      return `skill:${view.name}`;
    case "rule-tile":
      return `rule:${view.key}`;
    case "pages":
      if (view.directoryTab) return `pages:${view.directoryTab}`;
      return view.section && view.section !== "docs" ? `pages:${view.section}` : "pages";
    case "team-page":
      return `team-page:${view.teamId}:${view.pageId}`;
    case "page-draft":
      return noteReadingKey(view);
    case "settings":
      return `settings:${view.section ?? "general"}${memoryGroupKey(view)}`;
    case "space":
      return `space:${view.spaceId ?? view.spaceName}`;
    case "thing":
      return `thing:${view.thingId}`;
    default:
      return view.kind;
  }
}

/** Memories read by project, with the project and topic open in it; none for the list of all. */
const memoryGroupKey = (view: View) => view.kind === "settings" && view.byProject ? JSON.stringify([view.byProject.project ?? null, view.byProject.topic ?? null]) : "";

// Compare destinations rather than object identity. A fresh unsaved draft is
// always a new intent; persisted drafts retain their session through history.
function sameDestination(current: View, next: View): boolean {
  if (current.kind === "pages" && next.kind === "pages") {
    return (current.section ?? "docs") === (next.section ?? "docs")
      && current.directoryTab === next.directoryTab
      && (current.inventoryScope ?? "all") === (next.inventoryScope ?? "all");
  }
  if (current.kind !== next.kind) return false;
  switch (current.kind) {
    case "page": return next.kind === "page" && current.pageId === next.pageId
      && (current.mode ?? "edit") === (next.mode ?? "edit");
    case "skill-tile": return next.kind === "skill-tile" && current.name === next.name;
    case "rule-tile": return next.kind === "rule-tile" && current.key === next.key;
    case "team-page": return next.kind === "team-page" && current.teamId === next.teamId && current.pageId === next.pageId;
    case "graph": return next.kind === "graph" && current.focusPageId === next.focusPageId && current.focusThingId === next.focusThingId && current.focusSpace === next.focusSpace && current.replay === next.replay;
    case "source-document": return next.kind === "source-document" && current.file.source === next.file.source && current.file.source_id === next.file.source_id && (current.file.space ?? null) === (next.file.space ?? null);
    case "memory": return next.kind === "memory" && current.sourceId === next.sourceId;
    case "entity": return next.kind === "entity" && current.entityId === next.entityId;
    case "thing": return next.kind === "thing" && current.thingId === next.thingId;
    case "settings": return next.kind === "settings"
      && (current.section ?? "general") === (next.section ?? "general")
      && memoryGroupKey(current) === memoryGroupKey(next);
    case "space": return next.kind === "space" && (current.spaceId && next.spaceId
      ? current.spaceId === next.spaceId : current.spaceName === next.spaceName);
    case "spaces": return next.kind === "spaces" && !!current.create === !!next.create;
    case "import": return next.kind === "import" && !!current.fromFirstUse === !!next.fromFirstUse && !!current.fromHome === !!next.fromHome;
    case "first-use": return next.kind === "first-use"
      && !!current.showKnowledge === !!next.showKnowledge && current.batchId === next.batchId;
    case "page-draft": return next.kind === "page-draft" && current.space === next.space
      && (next.sessionKey != null ? current.sessionKey === next.sessionKey
        : !!next.draftId && current.draftId === next.draftId);
    default: return true;
  }
}

// Entries that a delete made the same are one press of Back or Forward; the nearest is last in both.
function distinct(entries: View[], now: View): View[] {
  return entries.filter((entry, index) => !sameDestination(entry, entries[index + 1] ?? now));
}

function navigationSettlement(callback?: () => void) {
  let settled = false;
  return {
    succeed: (action: () => void) => {
      if (settled) return;
      settled = true;
      action();
    },
    refuse: () => {
      if (settled) return;
      settled = true;
      callback?.();
    },
  };
}


/** The tabs that get a one-line explanation the first time a new user opens them. */
const INTRO_TABS: Partial<Record<View["kind"], IntroTab>> = {
  sources: "sources",
  entities: "topics",
  graph: "graph",
  spaces: "spaces",
  activity: "activity",
};

/** The sidebar button, its gap and the back and forward buttons at the
 *  header's start: the home's tab strip begins after them, never under them,
 *  when the sidebar is narrower than they are. */
const HEADER_TOOLS_WIDTH = 32 + 12 + 66;

/** What one side of the library had open, set aside while another side shows. */
interface ParkedSide {
  readonly view: View;
  readonly tabs: NoteTab[];
  readonly drafts: ReadonlyMap<string, string>;
  readonly past: View[];
  readonly forward: View[];
  readonly right?: ParkedNoteGroup;
  /** Where Back goes with no history left on that side. */
  readonly tab: "home" | "pages" | "activity";
}
type PageDraft = Extract<View, { kind: "page-draft" }>;

/** Kept tabs opened again, in order, with their names. */
function noteTabsFrom(kept: readonly KeptTab[]): NoteTab[] {
  let tabs: NoteTab[] = [];
  for (const tab of kept) {
    tabs = upsertNoteTab(tabs, tab.view).map(open => matchesNote(open, tab.view) ? { ...open, title: tab.title, preview: tab.preview } : open);
  }
  return tabs;
}

/** The right-hand group a refresh kept. A page the main group holds now (a
 * link opened it there) does not come back as a second editor. */
function rightGroupFrom(kept: KeptRightGroup | undefined, primary: readonly NoteTab[]): ParkedNoteGroup | undefined {
  if (!kept?.tabs.length) return undefined;
  const tabs = (noteTabsFrom(kept.tabs) as PageTab[]).filter(tab => !primary.some(open => matchesNote(open, tab.view)));
  if (!tabs.length) return undefined;
  const showing = kept.view;
  return { tabs, view: (showing && tabs.find(tab => matchesNote(tab, showing))?.view) ?? tabs[0].view, drafts: new Map() };
}

/** The right-hand group as a refresh keeps it: a new page saved meanwhile is
 * kept by the draft its save made, as in the main group. */
function rightToKeep(right: ParkedNoteGroup | undefined): KeptRightGroup {
  if (!right) return { tabs: [], view: null };
  const tabs = right.tabs.map(tab => {
    const draftId = tab.view.kind === "page-draft" && !tab.view.draftId ? right.drafts.get(tab.key) : undefined;
    return draftId && tab.view.kind === "page-draft" ? { ...tab, view: { ...tab.view, draftId } } : tab;
  });
  const showing = right.view;
  return { tabs, view: (showing && tabs.find(tab => matchesNote(tab, showing))?.view) ?? showing };
}

/** A side set aside, as a refresh keeps it: a new page saved meanwhile is
 *  kept by the draft its save made. */
function keptSide(parked: ParkedSide): KeptSide {
  const withDraft = <T extends View>(view: T, key: string | undefined): T => {
    const draftId = view.kind === "page-draft" && !view.draftId && key ? parked.drafts.get(key) : undefined;
    return draftId ? { ...view, draftId } : view;
  };
  const screen = parked.view;
  const screenTab = isTabView(screen) ? parked.tabs.find(tab => matchesNote(tab, screen)) : undefined;
  return { view: withDraft(parked.view, screenTab?.key), tabs: parked.tabs.map(tab => ({ ...tab, view: withDraft(tab.view, tab.key) })), right: rightToKeep(parked.right), tab: parked.tab };
}

export default function Main({
  initialView,
  initialMemoryId,
  initialPageId,
  onBackFromDetail,
  onRegisterQuitGuard,
}: MainProps) {
  const teamAccess = useTeamAccess();
  const web = isWebBuild();
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  // Give the unpinned routing jobs a source once per launch. Main is the first
  // screen a set-up user reaches, and the only fills before this one lived in
  // the webview, so a quit during the model download left both jobs blank
  // forever. See app/ui/lib/launchPinFill.ts.
  useLaunchPinFill();
  const mainContentRef = useRef<HTMLElement>(null);
  const pageDraftEditorRef = useRef<PageDraftEditorHandle>(null);
  const nextDraftSessionRef = useRef(0);
  const secondaryGroupRef = useRef<SecondaryNoteGroupHandle>(null);
  const [secondaryOpen, setSecondaryOpen] = useState(false);
  const [groupToolsHost, setGroupToolsHost] = useState<HTMLDivElement | null>(null);
  const [sharedReadingHost, setSharedReadingHost] = useState<HTMLDivElement | null>(null);
  const [sharedToolsHost, setSharedToolsHost] = useState<HTMLDivElement | null>(null);
  const [secondaryHost, setSecondaryHost] = useState<HTMLDivElement | null>(null);
  const focusedGroup = useRef<"primary" | "secondary">("primary");
  const [activeNoteGroupId, setActiveNoteGroupId] = useState<"primary" | "secondary">("primary");
  const [ownershipNotice, setOwnershipNotice] = useState<{ side: "primary" | "secondary"; note: NoteView } | null>(null);
  const [movingNote, setMovingNote] = useState(false);
  const movingNoteRef = useRef(false);
  const focusPrimaryGroup = useCallback(() => { focusedGroup.current = "primary"; setActiveNoteGroupId("primary"); }, []);
  const focusSecondaryGroup = useCallback(() => { focusedGroup.current = "secondary"; setActiveNoteGroupId("secondary"); }, []);
  const setSecondaryPresence = useCallback((present: boolean) => {
    setSecondaryOpen(present);
    if (!present) { focusedGroup.current = "primary"; setActiveNoteGroupId("primary"); }
  }, []);
  // A team member's browser keeps the old sidebar, so nothing here may follow the new one.
  const [newSidebarChoice] = useExperiment("new-sidebar");
  const newSidebarOn = newSidebarChoice && !isTeamMemberMode();
  // The right group takes its whole strip with it when its last tab closes, so
  // focus it held falls to the page body: with the new sidebar it goes to the
  // group that stays. Off, it stays where it fell, as before.
  const secondaryWasOpen = useRef(false);
  useLayoutEffect(() => {
    if (newSidebarOn && secondaryWasOpen.current && !secondaryOpen && document.activeElement === document.body) {
      const strip = document.querySelector('[data-note-tab-group="primary"]');
      const find = (selector: string) => strip?.querySelector<HTMLElement>(selector);
      focusGroup([find('[role="tab"][aria-selected="true"]'), find(".note-tab-create"), find(".note-tab-home")]);
    }
    secondaryWasOpen.current = secondaryOpen;
  }, [secondaryOpen, newSidebarOn]);
  const pendingDraftNavigationRef = useRef<{
    readonly action: (sourceView: View) => void;
    readonly refuse: () => void;
    readonly token: symbol;
  } | null>(null);
  const draftNavigationFlushRef = useRef<Promise<boolean> | null>(null);
  const pendingDraftSearchCancelRef = useRef<(() => void) | null>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const searchReturnFocusRef = useRef<HTMLElement | null>(null);
  const searchFallbackFocusRef = useRef<HTMLElement | null>(null);
  const searchHeaderButtonRef = useRef<HTMLButtonElement>(null);
  const selectSearchOnOpenRef = useRef(false);
  const sidebarToggleRef = useRef<HTMLButtonElement>(null);
  const initialPageRequestRef = useRef<{
    observed: string | null;
    pending: string | null;
    inFlight: symbol | null;
  }>({ observed: initialPageId ?? null, pending: null, inFlight: null });
  const initialMemoryRequestRef = useRef<{
    observed: string | null;
    active: string | null;
    pending: { memoryId: string | null } | null;
    inFlight: symbol | null;
  }>({
    observed: initialMemoryId ?? null,
    active: initialMemoryId ?? null,
    pending: null,
    inFlight: null,
  });
  const pageFlushRef = useRef<(() => Promise<boolean>) | null>(null);
  // The open primary page's own archive action, so a list row archives it
  // through its editor (save first, same lock) instead of around it.
  const pageArchiveRef = useRef<{ pageId: string; archive: () => Promise<boolean> } | null>(null);
  const registerPageArchive = useCallback((pageId: string, archive: (() => Promise<boolean>) | null) => {
    if (archive) pageArchiveRef.current = { pageId, archive };
    else if (pageArchiveRef.current?.pageId === pageId) pageArchiveRef.current = null;
  }, []);
  const memoryFlushRef = useRef<(() => Promise<boolean>) | null>(null);
  const registerMemoryFlush = useCallback((flush: (() => Promise<boolean>) | null) => {
    memoryFlushRef.current = flush;
  }, []);
  const topicFlushRef = useRef<(() => Promise<boolean>) | null>(null);
  const registerTopicFlush = useCallback((flush: (() => Promise<boolean>) | null) => {
    topicFlushRef.current = flush;
  }, []);
  const spaceIdentityFlushRef = useRef<(() => Promise<boolean>) | null>(null);
  const registerSpaceIdentityFlush = useCallback((flush: (() => Promise<boolean>) | null) => {
    spaceIdentityFlushRef.current = flush;
  }, []);
  const sourceDescriptionFlushRef = useRef<(() => Promise<boolean>) | null>(null);
  const registerSourceDescriptionFlush = useCallback((flush: (() => Promise<boolean>) | null) => {
    sourceDescriptionFlushRef.current = flush;
  }, []);
  const pageNavigationTokenRef = useRef<symbol | null>(null);
  const deletedPageIdsRef = useRef(new Set<string>());
  const registerPageFlush = useCallback((flush: (() => Promise<boolean>) | null) => {
    pageFlushRef.current = flush;
    // A remembered View object may be reused by Back/Notes. Readiness belongs
    // to the mounted editor, so a departed editor cannot unlock restoration.
    if (!flush) setReadyEditorView(null);
  }, []);
  const pageSavePendingRef = useRef(false);
  const pageEditDirtyRef = useRef(false);
  // A refresh opens exactly what this browser tab showed: the screen and the
  // tabs open beside it (UX-HOME-8). A link to a page or memory still wins.
  // The example wiki is a wiki to browse, so it opens on its pages.
  const [restoredView] = useState<View | null>(() =>
    initialMemoryId || initialPageId || initialView || exampleWikiActive() ? null : readCurrentView());
  const [startsFresh] = useState(() => !initialMemoryId && !initialPageId && !initialView && !exampleWikiActive() && restoredView === null);
  const [view, setView] = useState<View>(
    initialMemoryId ? { kind: "memory", sourceId: initialMemoryId }
    : initialPageId ? { kind: "page", pageId: initialPageId }
    : initialView
    ?? (exampleWikiActive() ? { kind: "pages" } : restoredView ?? { kind: "home" }),
  );
  const [noteTabs, setNoteTabs] = useState<NoteTab[]>(() => {
    const kept = exampleWikiActive() ? [] : noteTabsFrom(readOpenTabs());
    return isTabView(view) ? upsertNoteTab(kept, view) : kept;
  });
  // With the new sidebar, the side the open tabs belong to and the sides set
  // aside (switchSide): kept for a refresh too, so it gives each side its own tabs.
  // With it off nothing of this is kept (and what was kept is dropped), so a
  // side chosen meanwhile in the old sidebar never gets another side's tabs.
  const [startSides] = useState<KeptSides>(() => !newSidebarOn || exampleWikiActive() ? NO_KEPT_SIDES : readParkedSides());
  // The pages open beside them, with the same one showing.
  const [startRight] = useState(() => exampleWikiActive() ? undefined : rightGroupFrom(readRightGroup(), noteTabs));
  const [startParked] = useState(() => new Map([...startSides.sides].map(([key, kept]): [string, ParkedSide] => {
    const tabs = noteTabsFrom(kept.tabs);
    return [key, { view: kept.view, tabs, drafts: new Map(), past: [], forward: [], right: rightGroupFrom(kept.right, tabs), tab: kept.tab }];
  })));
  const workspaceSide = useRef<string | null>(null);
  const parkedSides = useRef(startParked);
  const keepParkedSides = () => {
    if (exampleWikiActive()) return;
    if (!newSidebarOn) { forgetParkedSides(); return; }
    rememberParkedSides(workspaceSide.current ?? startSides.shown, new Map([...parkedSides.current].map(([key, parked]) => [key, keptSide(parked)])));
  };
  const noteTabsRef = useRef(noteTabs);
  const primaryDraftIdentityByTab = useRef(new Map<string, string>());
  // Written on every change of screen or tabs in either group, and when a new
  // page gets its saved identity, so no screen leaves the refresh to fall
  // back elsewhere. The right-hand group is only copied here, never flushed.
  const keepTabState = () => {
    if (exampleWikiActive()) return;
    const savedDraftId = (tab: NoteTab | undefined) => tab ? primaryDraftIdentityByTab.current.get(tab.key) : undefined;
    const withDraftId = (tab: NoteTab): NoteTab => {
      const draftId = tab.view.kind === "page-draft" && !tab.view.draftId ? savedDraftId(tab) : undefined;
      return draftId && tab.view.kind === "page-draft" ? { ...tab, view: { ...tab.view, draftId } } : tab;
    };
    const current = viewRef.current;
    const currentTab = isTabView(current) ? noteTabsRef.current.find(tab => matchesNote(tab, current)) : undefined;
    rememberCurrentView(current, undefined, savedDraftId(currentTab));
    rememberOpenTabs(noteTabsRef.current.map(withDraftId));
    // No group mounted yet: what was kept stays, not an empty group over it.
    const right = secondaryGroupRef.current?.park();
    if (right) rememberRightGroup(rightToKeep(right));
    rememberBack(viewHistoryRef.current);
    keepParkedSides();
  };
  const keepTabStateRef = useRef(keepTabState);
  keepTabStateRef.current = keepTabState;
  const [wikiCreationFolderPath, setWikiCreationFolderPath] = useState<string | null>(null);
  const [wikiInventoryMode, setWikiInventoryMode] = useState<WikiInventoryMode>("folders");
  const [wikiDirectoryOpenRequest, setWikiDirectoryOpenRequest] = useState(0);
  const [wikiDirectoryCloseRequest, setWikiDirectoryCloseRequest] = useState(0);
  // The one Wiki directory renders into the left sidebar, or into the Wiki
  // workspace's own column when the sidebar has no room for it.
  const [workspaceDirectoryHost, setWorkspaceDirectoryHost] = useState<HTMLDivElement | null>(null);
  const updateNoteTabs = (next: NoteTab[]) => { noteTabsRef.current = next; setNoteTabs(next); };
  const keepTab = (key: string) => updateNoteTabs(keepNoteTab(noteTabsRef.current, key));
  const findPrimaryNoteTab = (next: TabView) => noteTabsRef.current.find(tab =>
    matchesNote(tab, next)
    || (next.kind === "page-draft" && !!next.draftId && primaryDraftIdentityByTab.current.get(tab.key) === next.draftId)
  );
  const viewRef = useRef(view);
  viewRef.current = view;
  const primaryDraftTabKey = view.kind === "page-draft"
    ? noteTabsRef.current.find(item => matchesNote(item, view))?.key
    : undefined;
  const reportPrimaryDraftIdentity = useCallback((draftId: string) => {
    if (primaryDraftTabKey && noteTabsRef.current.some(item => item.key === primaryDraftTabKey)) {
      primaryDraftIdentityByTab.current.set(primaryDraftTabKey, draftId);
      keepTabStateRef.current();
    }
  }, [primaryDraftTabKey]);
  const exampleWiki = useExampleWikiActive();
  // A refresh keeps where Back goes too.
  const [viewHistory, setViewHistory] = useState<View[]>(() => restoredView ? readBack() : []);
  const viewHistoryRef = useRef(viewHistory);
  useEffect(() => { keepTabStateRef.current(); }, [view, noteTabs, viewHistory]);
  const [viewForward, setViewForward] = useState<View[]>([]);
  const viewForwardRef = useRef<View[]>([]);
  const updateHistory = (past: View[], forward: View[]) => {
    // A link's open fold, its waiting change and the row's new visit answer one arrival: Back and Forward show Activity without them.
    const plain = (entry: View): View => entry.kind === "activity" ? { kind: "activity" } : withoutOpenChange(entry);
    viewHistoryRef.current = past.map(plain);
    viewForwardRef.current = forward.map(plain);
    setViewHistory(viewHistoryRef.current);
    setViewForward(viewForwardRef.current);
  };
  // Opening or leaving the example wiki starts the workspace over (see
  // switchExampleWiki). The epoch remounts the right group, so no tab, draft
  // or editor of one wiki survives into the other.
  const [exampleWorkspaceEpoch, setExampleWorkspaceEpoch] = useState(0);
  const exampleSwitchPendingRef = useRef(false);
  // Withdrawn first: cancelling also reports the save as refused, and only a
  // save that was really refused lets the waiting words search.
  const withdrawDraftSearch = () => {
    const cancel = pendingDraftSearchCancelRef.current;
    pendingDraftSearchCancelRef.current = null;
    cancel?.();
  };
  const dismissSearch = () => {
    withdrawDraftSearch();
    setPendingDraftSearchQuery(null);
    if (query) setQuery("");
    setMobileSearchOpen(false);
  };
  const openSearch = (trigger?: HTMLElement | null) => {
    if (pageSavePendingRef.current) return;
    const activeElement = document.activeElement;
    searchReturnFocusRef.current = trigger ?? (
      activeElement instanceof HTMLElement && activeElement !== document.body
        ? activeElement
        : searchFallbackFocusRef.current
    );
    if (responsiveSidebar.presentation === "overlay" && responsiveSidebar.open) responsiveSidebar.close();
    setMobileSearchOpen(true);
  };
  const openSearchRef = useRef(openSearch);
  openSearchRef.current = openSearch;
  // A team member writes a new page only in a Space they may write in; none, no page.
  const inMemberSpace = (draft: PageDraft): PageDraft | null =>
    !teamAccess.member || teamAccess.canEdit(draft.space) ? draft
      : teamAccess.writable.length === 0 ? null : { ...draft, space: teamAccess.writable[0] };
  // `preview`: a page opened by one click (the tree, a list, Back) takes the preview tab's place instead of adding a tab.
  const showView = (next: View, dismissSearchOverlay = true, preview?: { title?: string }) => {
    // The example wiki is read-only: no draft opens inside it.
    if (exampleWikiActive() && next.kind === "page-draft") { showExampleWikiReadOnly(); return; }
    if (next.kind === "page-draft") {
      const draft = inMemberSpace(next);
      if (!draft) return;
      next = draft;
    }
    setOwnershipNotice(null);
    if (dismissSearchOverlay) dismissSearch();
    if (isNoteView(next) && secondaryGroupRef.current?.contains(next)) {
      void secondaryGroupRef.current.open(next);
      if (isTabView(viewRef.current) || viewRef.current.kind === "pages" || viewRef.current.kind === "home") return;
      next = { kind: "pages" };
    }
    if (isTabView(next)) {
      const existing = findPrimaryNoteTab(next);
      if (existing) next = existing.view;
      else if (next.kind === "page" && preview) updateNoteTabs(openPreviewNoteTab(noteTabsRef.current, next, preview.title));
      else updateNoteTabs(upsertNoteTab(noteTabsRef.current, next));
    }
    const currentView = viewRef.current;
    if (currentView.kind === "sources" || currentView.kind === "source-document") {
      readingPositions.set(scrollDestinationKey(currentView), mainContentRef.current?.scrollTop ?? 0);
    }
    viewRef.current = next;
    setView(next);
    setReadySourceView(null);
    if (next.kind === "pages" || next.kind === "home") setActiveTab(next.kind);
    else if (next.kind === "activity") setActiveTab("activity");
  };
  // Identity promotion and completed workflows replace the current entry.
  // Their abandoned forward branch must not restore a superseded editor.
  const replaceView = (next: View, here = false) => {
    const source = viewRef.current;
    if (source.kind === "page-draft" && next.kind === "page") {
      updateNoteTabs(promoteNoteTab(noteTabsRef.current, source, next));
    }
    if (here && source.kind === "page-draft" && next.kind === "page") {
      // The person is still writing: the place in the page and an open search stay.
      readingPositions.set(noteReadingKey(next), readingPositions.get(noteReadingKey(source)) ?? 0);
      showView(next, false);
      return;
    }
    updateHistory(viewHistoryRef.current, []);
    showView(next);
  };
  const pageSelectionsRef = useRef(new Map<string, MarkdownEditorSelection>());
  const readingPositions = noteReadingPositionsFor(pageSelectionsRef.current);
  // The Skills and Rules lists keep their filters and search while a tile is open as a tab, per side.
  const [tileListMemories] = useState(() => new Map<string, TileListMemory>());
  const [readyEditorView, setReadyEditorView] = useState<View | null>(null);
  const [readySourceView, setReadySourceView] = useState<View | null>(null);
  const [sourceLibraryState, setSourceLibraryState] = useState<SourceLibraryState>({ search: "", filter: "all" });
  const contextSpace = viewHistory.slice().reverse().find(
    (item): item is Extract<View, { kind: "space" }> => item.kind === "space",
  );
  const [activeTab, setActiveTab] = useState<"home" | "pages" | "activity">(view.kind === "activity" || view.kind === "pages" ? view.kind : "home");
  const activeTabRef = useRef(activeTab);
  activeTabRef.current = activeTab;
  const [aboutOpen, setAboutOpen] = useState(false);
  const [pageSavePending, setPageSavePending] = useState(false);
  const [pageEditDirty, setPageEditDirty] = useState(false);
  const reportPageDirty = useCallback((value: boolean) => {
    pageEditDirtyRef.current = value; setPageEditDirty(value);
    // An edited page is kept: the next click no longer replaces its tab.
    const current = viewRef.current;
    if (value && current.kind === "page") {
      const open = noteTabsRef.current.find(tab => matchesNote(tab, current));
      if (open?.preview) updateNoteTabs(keepNoteTab(noteTabsRef.current, open.key));
    }
  }, []);
  const reportPageSaving = useCallback((value: boolean) => { pageSavePendingRef.current = value; setPageSavePending(value); }, []);
  const [mobileSearchOpen, setMobileSearchOpen] = useState(false);
  const [webCaptureOpen, setWebCaptureOpen] = useState(false);
  const searchDialogOpenRef = useRef(mobileSearchOpen);
  searchDialogOpenRef.current = mobileSearchOpen;
  const [recentSearchItems, setRecentSearchItems] = useState<RecentSearchItem[]>([]);
  const [documentToolsHost, setDocumentToolsHost] = useState<HTMLDivElement | null>(null);
  const [workspacePaneHost, setWorkspacePaneHost] = useState<HTMLDivElement | null>(null);
  const setWorkspacePaneHostRef = useCallback((node: HTMLDivElement | null) => setWorkspacePaneHost(node), []);
  const [pendingDraftSearchQuery, setPendingDraftSearchQuery] = useState<string | null>(null);
  const [pageInventoryFilter, setPageInventoryFilter] = useState("");
  const viewScrollDestination = scrollDestinationKey(view);
  pageSavePendingRef.current = pageSavePending;
  pageEditDirtyRef.current = pageEditDirty;

  // Calls onLeave, or onStay, once. An unsaved page draft asks first; the
  // returned cancel stays on the page if the question is still open.
  const leaveCurrentPage = (onLeave: () => void, onStay: () => void): (() => void) => {
    if (pageSavePending) { onStay(); return () => {}; }
    if (view.kind !== "page" || !pageEditDirty) {
      if (pageEditDirty) setPageEditDirty(false);
      onLeave();
      return () => {};
    }
    const sourceView = view;
    let settled = false;
    void confirmAction(t("pageDetail.editor.discardConfirm"), {
      confirm: t("pageDetail.editor.discard"),
      cancel: t("common.cancel"),
    }).then((discard) => {
      if (settled) return;
      settled = true;
      if (!discard || viewRef.current !== sourceView) { onStay(); return; }
      setPageEditDirty(false);
      onLeave();
    });
    return () => {
      if (settled) return;
      settled = true;
      onStay();
    };
  };

  const saveOpenWork = useCallback(async (publishDraft: boolean): Promise<boolean> => {
    if (movingNoteRef.current || (secondaryGroupRef.current && !await secondaryGroupRef.current.flush(publishDraft))) return false;
    if (viewRef.current.kind === "memory" && memoryFlushRef.current) {
      try { return await memoryFlushRef.current(); } catch { return false; }
    }
    if (viewRef.current.kind === "entity" && topicFlushRef.current) {
      try { return await topicFlushRef.current(); } catch { return false; }
    }
    if (viewRef.current.kind === "space" && spaceIdentityFlushRef.current) {
      try { return await spaceIdentityFlushRef.current(); } catch { return false; }
    }
    if ((viewRef.current.kind === "source-document" || viewRef.current.kind === "sources") && sourceDescriptionFlushRef.current) {
      try { return await sourceDescriptionFlushRef.current(); } catch { return false; }
    }
    if (viewRef.current.kind === "page" && pageFlushRef.current) {
      try { return await pageFlushRef.current(); } catch { return false; }
    }
    if (pageSavePendingRef.current || pageEditDirtyRef.current) return false;
    const editor = pageDraftEditorRef.current;
    if (viewRef.current.kind !== "page-draft" || !editor || !publishDraft) return true;
    const source = viewRef.current;
    const saved = await editor.flush();
    if (saved && source.kind === "page-draft" && viewRef.current === source) {
      const identity = editor.getIdentity();
      if (identity.publishedPage) {
        const next: View = { kind: "page", pageId: identity.publishedPage.id, inventoryScope: source.inventoryScope, projectionIssue: identity.projectionIssue };
        updateNoteTabs(promoteNoteTab(noteTabsRef.current, source, next).map(tab => matchesNote(tab, next) ? { ...tab, title: identity.publishedPage!.title } : tab));
        showView(next, false);
      }
    }
    return saved;
  }, []);
  const prepareForQuit = useCallback(() => saveOpenWork(true), [saveOpenWork]);
  // Deleting a folder archives its pages, never a page still being started: that one saves itself.
  const saveOpenPages = useCallback(() => saveOpenWork(false), [saveOpenWork]);
  useEffect(() => onFolderMove(move => {
    updateNoteTabs(noteTabsRef.current.map(tab => ({ ...tab, view: followFolderInView(tab.view, move) })));
    const follow = (entry: View) => followFolderInView(entry, move);
    const [past, now, forward] = [viewHistoryRef.current.map(follow), follow(viewRef.current), viewForwardRef.current.map(follow)];
    updateHistory(distinct(past, now), distinct(forward, now));
    viewRef.current = now;
    setView(viewRef.current);
  }), []);

  useEffect(() => {
    onRegisterQuitGuard?.(prepareForQuit);
    return () => onRegisterQuitGuard?.(null);
  }, [onRegisterQuitGuard, prepareForQuit]);


  const afterPageDraftFlush = (action: (sourceView: View) => void, onRefused?: () => void): (() => void) => {
    const settlement = navigationSettlement(onRefused);
    const editor = pageDraftEditorRef.current;
    if (view.kind !== "page-draft" || !editor) {
      settlement.succeed(() => action(view));
      return () => {};
    }

    const token = Symbol("draft-navigation");
    pendingDraftNavigationRef.current?.refuse();
    pendingDraftNavigationRef.current = {
      action: source => settlement.succeed(() => action(source)),
      refuse: settlement.refuse,
      token,
    };
    const cancel = () => {
      if (pendingDraftNavigationRef.current?.token === token) {
        pendingDraftNavigationRef.current = null;
        settlement.refuse();
      }
    };
    if (draftNavigationFlushRef.current) return cancel;

    const flush = editor.flush();
    draftNavigationFlushRef.current = flush;
    void flush.then(
      (saved) => {
        const pending = pendingDraftNavigationRef.current;
        pendingDraftNavigationRef.current = null;
        if (saved && viewRef.current === view) {
          const identity = editor.getIdentity();
          const sourceView: View = identity.publishedPage
            ? { kind: "page", pageId: identity.publishedPage.id, inventoryScope: view.inventoryScope, projectionIssue: identity.projectionIssue }
            : { ...view, draftId: identity.draftId ?? undefined };
          if (view.kind === "page-draft" && sourceView.kind === "page") {
            const currentTab = noteTabsRef.current.find(tab => matchesNote(tab, view));
            if (currentTab) primaryDraftIdentityByTab.current.delete(currentTab.key);
            updateNoteTabs(promoteNoteTab(noteTabsRef.current, view, sourceView).map(tab => matchesNote(tab, sourceView) ? { ...tab, title: identity.publishedPage!.title } : tab));
          } else if (view.kind === "page-draft" && sourceView.kind === "page-draft") {
            const currentTab = noteTabsRef.current.find(tab => matchesNote(tab, view));
            if (currentTab) {
              if (identity.draftId) primaryDraftIdentityByTab.current.set(currentTab.key, identity.draftId);
              else primaryDraftIdentityByTab.current.delete(currentTab.key);
              updateNoteTabs(noteTabsRef.current.map(tab => tab.key === currentTab.key ? { ...tab, view: sourceView } : tab));
            }
          }
          // The intermediate setView may be batched away by navigation.
          if (sourceView.kind === "page") showView(sourceView, false);
          pending?.action(sourceView);
        } else pending?.refuse();
      },
      () => {
        const pending = pendingDraftNavigationRef.current;
        pendingDraftNavigationRef.current = null;
        pending?.refuse();
      },
    ).finally(() => {
      if (draftNavigationFlushRef.current === flush) {
        draftNavigationFlushRef.current = null;
      }
    });
    return cancel;
  };

  const afterPrimaryNavigationGuards = (
    action: (sourceView: View) => void,
    onRefused?: () => void,
  ): (() => void) => {
    const settlement = navigationSettlement(onRefused);
    const flush = view.kind === "page" ? pageFlushRef.current
      : view.kind === "entity" ? topicFlushRef.current
      : view.kind === "memory" ? memoryFlushRef.current
      : view.kind === "space" ? spaceIdentityFlushRef.current
      : view.kind === "source-document" || view.kind === "sources" ? sourceDescriptionFlushRef.current : null;
    if (flush) {
      const sourceView = view;
      const token = Symbol("page-navigation");
      pageNavigationTokenRef.current = token;
      void flush().then((saved) => {
        if (pageNavigationTokenRef.current !== token || viewRef.current !== sourceView) { settlement.refuse(); return; }
        pageNavigationTokenRef.current = null;
        if (saved) settlement.succeed(() => action(sourceView));
        else settlement.refuse();
      }, () => {
        if (pageNavigationTokenRef.current === token) pageNavigationTokenRef.current = null;
        settlement.refuse();
      });
      return () => {
        if (pageNavigationTokenRef.current === token) pageNavigationTokenRef.current = null;
        settlement.refuse();
      };
    }
    let cancelDraftFlush = () => {};
    const cancelLeave = leaveCurrentPage(() => {
      cancelDraftFlush = afterPageDraftFlush(
        source => settlement.succeed(() => action(source)),
        settlement.refuse,
      );
    }, settlement.refuse);
    return () => {
      cancelLeave();
      cancelDraftFlush();
    };
  };

  const leaveSpaceToParent = () => {
    afterPrimaryNavigationGuards(() => replaceView({ kind: "spaces" }));
  };

  const groupNavigationToken = useRef<symbol | null>(null);
  const groupNavigationCancelRef = useRef<(() => void) | null>(null);
  const afterNavigationGuards = (action: (source: View) => void, onRefused?: () => void, includeSecondary = false) => {
    if (!includeSecondary || !secondaryOpen) return afterPrimaryNavigationGuards(action, onRefused);
    groupNavigationCancelRef.current?.();
    const settlement = navigationSettlement(onRefused);
    const token = Symbol("workspace-navigation"); groupNavigationToken.current = token;
    let cancelPrimary = () => {};
    let cancelled = false;
    const cancel = () => {
      if (cancelled) return;
      cancelled = true;
      if (groupNavigationToken.current === token) groupNavigationToken.current = null;
      if (groupNavigationCancelRef.current === cancel) groupNavigationCancelRef.current = null;
      cancelPrimary();
      settlement.refuse();
    };
    groupNavigationCancelRef.current = cancel;
    void (secondaryGroupRef.current?.flush() ?? Promise.resolve(true)).then(saved => {
      if (cancelled || groupNavigationToken.current !== token) { settlement.refuse(); return; }
      if (!saved) { settlement.refuse(); return; }
      cancelPrimary = afterPrimaryNavigationGuards(source => {
        if (cancelled || groupNavigationToken.current !== token) { settlement.refuse(); return; }
        settlement.succeed(() => action(source));
      }, settlement.refuse);
    }).catch(() => settlement.refuse());
    return cancel;
  };

  useEffect(() => {
    const request = initialPageRequestRef.current;
    const next = initialPageId ?? null;
    if (request.observed !== next) {
      request.observed = next;
      request.pending = next;
    }
    const target = request.pending;
    if (!target || pageSavePending || movingNoteRef.current || request.inFlight) return;
    if (
      (view.kind === "page" && view.pageId === target)
    ) {
      request.pending = null;
      return;
    }
    const token = Symbol("initial-page-navigation");
    request.inFlight = token;
    const settle = () => { if (request.inFlight === token) request.inFlight = null; };
    const cancel = afterNavigationGuards(() => {
      if (request.inFlight !== token) return;
      settle();
      if (request.pending === target) request.pending = null;
      replaceView({ kind: "page", pageId: target });
    }, settle);
    // An autosave changes pending state while this navigation waits. Do not
    // cancel the requested destination merely because that state changed.
    return pageFlushRef.current || topicFlushRef.current || memoryFlushRef.current
      || spaceIdentityFlushRef.current || sourceDescriptionFlushRef.current ? undefined : cancel;
  }, [initialPageId, pageSavePending, movingNote]);

  useEffect(() => {
    const request = initialMemoryRequestRef.current;
    const next = initialMemoryId ?? null;
    if (request.observed !== next) {
      request.observed = next;
      request.pending = next || request.active ? { memoryId: next } : null;
    }
    const target = request.pending;
    if (!target || pageSavePending || movingNoteRef.current || request.inFlight) return;
    if (target.memoryId) {
      if (
        view.kind === "memory"
        && view.sourceId === target.memoryId
      ) {
        request.active = target.memoryId;
        request.pending = null;
        return;
      }
    } else if (view.kind === activeTab) {
      request.active = null;
      request.pending = null;
      return;
    }
    const token = Symbol("initial-memory-navigation");
    request.inFlight = token;
    const settle = () => { if (request.inFlight === token) request.inFlight = null; };
    const cancel = afterNavigationGuards(() => {
      if (request.inFlight !== token) return;
      settle();
      if (request.pending === target) request.pending = null;
      request.active = target.memoryId;
      updateHistory([], []);
      showView(
        target.memoryId
          ? { kind: "memory", sourceId: target.memoryId }
          : { kind: activeTab },
      );
    }, settle);
    return pageFlushRef.current || topicFlushRef.current || memoryFlushRef.current
      || spaceIdentityFlushRef.current || sourceDescriptionFlushRef.current ? undefined : cancel;
  }, [initialMemoryId, activeTab, pageSavePending, movingNote]);

  // New destinations branch from the current entry only after saving succeeds.
  // Private or one team, picked at the top left; none of it shows for
  // someone on no team.
  const scope = useShownScope();
  const teamSide = scope.team;
  // Home has no job here, so it has no row or tab button (UX-HOME-8).
  // Not yet known counts as no home, so a big library's first start never
  // shows a Home row that is about to go; the team side answers at once.
  const noHome = useHomeRetired(scope) !== false;
  // Unknown until the teams answer: what is the person's own waits for that.
  // A team member's browser never holds anything of the person's own.
  const privateSide = !teamSide && !isTeamMemberMode() && !!scope.teamData?.ready;
  // Private Activity shows wherever the new sidebar does, on the person's own side.
  const privateActivity = newSidebarOn && privateSide;
  // Where there is no Home, what waits is headed on Activity and dots its row.
  const activityNeedsYou = useActivityNeedsYou(privateSide && noHome);
  // A page started on a team's side belongs to that team: it goes in the
  // Space being looked at, else the team's first Space the person can edit.
  // Never in Private, where the team's side would lose it.
  const onSide = (next: View): View => {
    if (next.kind !== "page-draft" || next.space || next.draftId || !teamSide) return next;
    const current = viewRef.current;
    const here = current.kind === "space" ? current.spaceName : null;
    const space = here && scope.teamWritable.includes(here) ? here : scope.teamWritable[0];
    return space ? { ...next, space } : next;
  };
  // With the new sidebar, a new page on a team's side goes in a Space of the
  // team this person may write in: with none, it is refused, never Private.
  const refusesTeamDraft = (next: View): boolean => {
    if (!newSidebarOn || !teamSide || next.kind !== "page-draft" || next.space || next.draftId || next.sessionKey != null) return false;
    // One message however often it is pressed.
    toast.error(t(teamSide.hosted ? "sidebar.teamHasNoSpace" : "sidebar.cannotCreateInTeam", { team: teamLabel(t, teamSide.team) }), { id: "team-new-page" });
    return true;
  };
  /** Memories opens the way it was last read, all or by project. */
  const readByProjectRef = useRef(false);
  useEffect(() => { if (view.kind === "settings" && view.section === "memories") readByProjectRef.current = !!view.byProject; }, [view]);
  const asLastRead = (next: View): View => next.kind === "settings" && next.section === "memories" && !next.byProject && readByProjectRef.current
    ? { ...next, byProject: {} } : next;
  const navigateTo = (requested: View, onRefused?: () => void, preview?: { title?: string }, onAccepted?: () => void) => {
    let next = asLastRead(onSide(requested));
    // Until the teams load, a new page has no side to go to; a draft already
    // started has one.
    if (scopeBlocked(scope) && next.kind === "page-draft" && next.sessionKey == null && !next.draftId) { onRefused?.(); return; }
    if (refusesTeamDraft(next)) { onRefused?.(); return; }
    if (movingNoteRef.current) return;
    if (exampleWikiActive() && next.kind === "page-draft") { showExampleWikiReadOnly(); onRefused?.(); return; }
    if (isNoteView(next) && secondaryGroupRef.current?.contains(next)) {
      const ownedNote = next;
      if (isTabView(viewRef.current) || viewRef.current.kind === "pages" || viewRef.current.kind === "home") {
        setOwnershipNotice({ side: "secondary", note: ownedNote });
      }
      else afterNavigationGuards(() => { showView({ kind: "home" }); void secondaryGroupRef.current?.open(ownedNote); }, onRefused, true);
      return;
    }
    if (next.kind === "page-draft" && next.draftId) {
      const open = findPrimaryNoteTab(next);
      if (open?.view.kind === "page-draft") next = { ...next, sessionKey: open.view.sessionKey };
    }
    if (sameDestination(viewRef.current, next)) {
      // Already on Activity, a link that promises the background work still opens it.
      if (next.kind === "activity" && next.openBackground) showView(next);
      if (next.kind === "pages" && next.openChange) showView(next);
      if (onAccepted || query || pendingDraftSearchQuery || mobileSearchOpen) {
        afterNavigationGuards(() => { onAccepted?.(); dismissSearch(); }, onRefused);
      }
      return;
    }
    const destination = next;
    const existingTab = isTabView(destination) ? findPrimaryNoteTab(destination) : undefined;
    afterNavigationGuards((sourceView) => {
      // A tab may be closed while the current editor's asynchronous save runs.
      // Completion must not resurrect that explicitly closed destination.
      if (existingTab && !noteTabsRef.current.some(tab => tab.key === existingTab.key)) return;
      onAccepted?.();
      // A skill or rule tab that was closed (it is gone) is not a place to come back to.
      const sourceGone = isTileView(sourceView) && !noteTabsRef.current.some(tab => tab.key === tileTabKey(sourceView));
      // The "no longer here" line answers one address: Back shows the list without it.
      const unanswered = "gone" in sourceView ? { ...sourceView, gone: undefined } : sourceView;
      const source = withoutOpenChange(unanswered);
      updateHistory(sourceGone ? viewHistoryRef.current : [...viewHistoryRef.current, source], []);
      // Allocate only after the current editor's save guard succeeds.
      showView(existingTab?.view ?? (next.kind === "page-draft" && next.sessionKey == null
        ? { ...next, sessionKey: ++nextDraftSessionRef.current }
        : next), true, preview);
    }, onRefused, !isTabView(next) && next.kind !== "pages" && next.kind !== "home");
  };

  // The map re-centres in place: the current tab becomes the target page
  // instead of a new tab opening beside it.
  const replacePageInTab = (pageId: string) => {
    const next: View = { kind: "page", pageId };
    if (movingNoteRef.current || sameDestination(viewRef.current, next)) return;
    afterNavigationGuards((source) => {
      if (isNoteView(source) && isNoteView(next)) updateNoteTabs(promoteNoteTab(noteTabsRef.current, source, next));
      updateHistory([...viewHistoryRef.current, source], []);
      showView(next);
    });
  };
  const closeNoteTab = (tab: NoteTab) => {
    if (movingNoteRef.current) return;
    const active = isTabView(viewRef.current) && matchesNote(tab, viewRef.current);
    const close = () => {
      const before = noteTabsRef.current;
      const index = before.findIndex(current => current.key === tab.key);
      if (index < 0) return;
      const remaining = before.filter(current => current.key !== tab.key);
      primaryDraftIdentityByTab.current.delete(tab.key);
      updateNoteTabs(remaining);
      if (active) {
        const next = remaining[Math.min(index, remaining.length - 1)]?.view ?? { kind: "home" } as View;
        showView(next);
      }
    };
    if (active) afterNavigationGuards(close);
    else close();
  };
  const openWikiNote = (next: NoteView, preview?: { title?: string }) => {
    if (movingNoteRef.current) return;
    if (findPrimaryNoteTab(next)) {
      if (secondaryOpen && focusedGroup.current === "secondary") {
        setOwnershipNotice({ side: "primary", note: next });
      } else { focusPrimaryGroup(); navigateTo(next, undefined, preview); }
    }
    else if (secondaryOpen && focusedGroup.current === "secondary") void secondaryGroupRef.current?.open(next);
    else navigateTo(next, undefined, preview);
  };
  const moveToSecondary = (tab: NoteTab, beforeKey?: string | null) => {
    // A skill or Rules tab is not a page: the second group holds pages only.
    if (movingNoteRef.current || isTileView(tab.view)) return;
    // Block editing only during the save-and-transfer transaction. Neither
    // group gives up its tab until both current documents have been saved.
    movingNoteRef.current = true; setMovingNote(true);
    const finish = () => { movingNoteRef.current = false; setMovingNote(false); };
    const source = viewRef.current;
    afterPrimaryNavigationGuards(() => {
      const found = noteTabsRef.current.find(item => item.key === tab.key);
      if (!found || !isNoteView(found.view) || !secondaryGroupRef.current) { finish(); return; }
      const current = found as PageTab;
      const draftId = primaryDraftIdentityByTab.current.get(current.key);
      const outgoing = draftId && current.view.kind === "page-draft"
        ? { ...current, view: { ...current.view, draftId } }
        : current;
      void secondaryGroupRef.current.open(outgoing.view, outgoing, () => {
        if (viewRef.current !== source && source.kind !== "page-draft") return false;
        const before = noteTabsRef.current;
        const index = before.findIndex(item => item.key === current.key);
        if (index < 0) return false;
        const active = isNoteView(viewRef.current) && matchesNote(current, viewRef.current);
        const remaining = before.filter(item => item.key !== current.key);
        primaryDraftIdentityByTab.current.delete(current.key);
        updateNoteTabs(remaining);
        const retained = (entry: View) => !isNoteView(entry) || !matchesNote(current, entry);
        updateHistory(viewHistoryRef.current.filter(retained), viewForwardRef.current.filter(retained));
        if (active) {
          const next = remaining[Math.min(index, remaining.length - 1)]?.view ?? { kind: "home" } as View;
          showView(next);
        }
        return true;
      }, beforeKey).finally(finish);
    }, finish);
  };
  const moveToPrimary = (tab: NoteTab, commit: () => boolean, beforeKey?: string | null): Promise<boolean> => new Promise(resolve => {
    if (movingNoteRef.current) { resolve(false); return; }
    movingNoteRef.current = true; setMovingNote(true);
    const finish = (saved: boolean) => { movingNoteRef.current = false; setMovingNote(false); resolve(saved); };
    afterPrimaryNavigationGuards(() => {
      if (beforeKey != null && !noteTabsRef.current.some(item => item.key === beforeKey)) { finish(false); return; }
      if (!commit()) { finish(false); return; }
      showView(tab.view);
      updateNoteTabs(noteTabsRef.current.map(item => matchesNote(item, tab.view) ? { ...item, title: tab.title } : item));
      if (beforeKey !== undefined) {
        const inserted = noteTabsRef.current.find(item => matchesNote(item, tab.view));
        if (inserted) updateNoteTabs(reorderNoteTab(noteTabsRef.current, inserted.key, beforeKey));
      }
      focusPrimaryGroup();
      finish(true);
    }, () => finish(false));
  });
  const dropNoteTab = ({ sourceGroup, targetGroup, tabKey, beforeKey }: NoteTabDrop) => {
    if (movingNoteRef.current) return;
    if (sourceGroup === targetGroup) {
      if (sourceGroup === "primary") updateNoteTabs(reorderNoteTab(noteTabsRef.current, tabKey, beforeKey));
      else secondaryGroupRef.current?.reorder(tabKey, beforeKey);
    } else if (sourceGroup === "primary") {
      const tab = noteTabsRef.current.find(item => item.key === tabKey);
      if (tab) moveToSecondary(tab, beforeKey);
    } else void secondaryGroupRef.current?.move(tabKey, beforeKey);
  };
  // The draft the central group's New page button starts.
  const newPageDraft = (): PageDraft => ({
    kind: "page-draft",
    space: null,
    folderPath: wikiInventoryMode === "folders" ? creationFolderPath ?? undefined : undefined,
    inventoryScope: wikiInventoryMode === "folders" && (view.kind === "pages" || view.kind === "page" || view.kind === "page-draft")
      ? view.inventoryScope : undefined,
  });
  // The right group opens at the root of the Space the central group would use: navigateTo's team side and showView's team member rules.
  // With the new sidebar off it keeps its old draft: no Space.
  const newSecondaryDraft = (): NoteView | null => {
    if (!newSidebarOn) return { kind: "page-draft", space: null };
    const next = onSide({ kind: "page-draft", space: null });
    return next.kind === "page-draft" && !refusesTeamDraft(next) ? inMemberSpace(next) : null;
  };
  const noteTabStrip = <NoteTabs tabs={noteTabs}
    activeKey={isTabView(view) ? noteTabs.find(tab => matchesNote(tab, view))?.key : undefined}
    onSelect={tab => { focusPrimaryGroup(); navigateTo(tab.view); }} onClose={closeNoteTab} onKeep={tab => keepTab(tab.key)}
    onHome={noHome ? undefined : () => { focusPrimaryGroup(); navigateHome(); }} homeActive={view.kind === "home"}
    onMoveToOtherGroup={moveToSecondary} moveLabel={t("pages.groups.moveToRight")}
    createDisabled={scopeBlocked(scope)}
    onCreate={exampleWiki || (teamAccess.member && teamAccess.writable.length === 0) ? undefined : () => navigateTo(newPageDraft())} />;

  const navigateSpaces = (create: boolean) => navigateTo(create
    ? { kind: "spaces", create: true } : { kind: "spaces" });
  const navigatePages = () => navigateTo({ kind: "pages" });
  const navigateHome = () => navigateTo({ kind: "home" });
  // Every import finish inside this window hands new material on through
  // these. Stable, so the cards under it do not re-render with the shell.
  const addressRef = useRef<string | null>(null);
  const [addressVisit, setAddressVisit] = useState(0);
  const navigateToRef = useRef(navigateTo);
  navigateToRef.current = navigateTo;
  const organizeActions = useMemo<OrganizeActions>(() => ({
    onConnectTool: () => navigateToRef.current({ kind: "connect-agent" }),
    onOpenIntelligence: () => navigateToRef.current({ kind: "settings", section: "intelligence" }),
    onOpenActivity: () => navigateToRef.current({ kind: "activity", openBackground: true }),
    onSelectPage: (pageId) => navigateToRef.current({ kind: "page", pageId }),
  }), []);
  const navigateSettingsHome = () => {
    if (noHome) {
      setWikiInventoryMode("folders");
      navigateTo({ kind: "pages" });
    }
    else navigateHome();
    if (responsiveSidebar.presentation === "overlay") responsiveSidebar.close();
  };
  // A section's row always opens that section's list (UX-FIND-4).
  // A skill or Rules tile opens as a tab, as a doc does.
  // The tab's title follows the live skill or rule once it has loaded.
  const handleTileTitle = (key: string, title: string) => {
    const next = noteTabsRef.current.map(tab => tab.key === key && tab.title !== title ? { ...tab, title } : tab);
    if (next.some((tab, index) => tab !== noteTabsRef.current[index])) updateNoteTabs(next);
  };
  const openSkillTile = (name: string) => navigateTo({ kind: "skill-tile", name });
  const openRuleTile = (key: string, title: string) => navigateTo({ kind: "rule-tile", key, title });
  // A tab whose skill or rule has gone: close it and show the list it came from.
  const leaveTile = (tile: TileView, gone = false) => {
    const key = tileTabKey(tile);
    updateNoteTabs(noteTabsRef.current.filter(tab => tab.key !== key));
    // Back must not re-show the tile that is gone, as with a deleted page.
    const isTile = (candidate: View) => isTileView(candidate) && tileTabKey(candidate) === key;
    updateHistory(viewHistoryRef.current.filter(candidate => !isTile(candidate)), viewForwardRef.current.filter(candidate => !isTile(candidate)));
    const destination: View = { kind: "pages", section: tile.kind === "skill-tile" ? "skills" : "rules", ...(gone ? { gone: true as const } : {}) };
    if (gone) showView(destination);
    else navigateTo(destination);
  };
  const navigateSection = (section: PageSection) => navigateTo(section === "docs" ? { kind: "pages" } : { kind: "pages", section });
  // Existing Skills links and Back open the Skills tab. The rail opens Plugins.
  const openDirectory = (tab: DirectoryTab) => navigateTo({
    kind: "pages", section: "skills", ...(tab === "skills" ? {} : { directoryTab: tab }),
  });

  const externalDetailExit = view.kind === "memory" && !!initialMemoryId
    && !!onBackFromDetail && viewHistory.length === 0;
  const fallbackView: View = view.kind === "source-document" ? { kind: "sources" } : view.kind === "space" ? { kind: "spaces" } : { kind: activeTab };
  const canNavigateBack = viewHistory.length > 0 || externalDetailExit || !sameDestination(view, fallbackView);
  const applyBackNavigation = (sourceView: View) => {
    const sourceStillExists = sourceView.kind !== "page" || !deletedPageIdsRef.current.has(sourceView.pageId);
    const past = viewHistoryRef.current;
    if (past.length === 0) {
      if (sourceView.kind === "memory" && initialMemoryId && onBackFromDetail) {
        onBackFromDetail();
        return;
      }
      const fallback: View = sourceView.kind === "source-document" ? { kind: "sources" } : sourceView.kind === "space" ? { kind: "spaces" } : { kind: activeTab };
      if (sameDestination(sourceView, fallback)) return;
      updateHistory([], sourceStillExists ? [...viewForwardRef.current, sourceView] : viewForwardRef.current);
      showView(fallback);
      return;
    }
    updateHistory(past.slice(0, -1), sourceStillExists ? [...viewForwardRef.current, sourceView] : viewForwardRef.current);
    const back = past[past.length - 1];
    showView(back, true, back.kind === "page" ? {} : undefined);
  };
  const navigateBack = () => {
    if (movingNoteRef.current) return;
    const destination = viewHistoryRef.current[viewHistoryRef.current.length - 1] ?? fallbackView;
    const leavingNotes = !isTabView(destination) && destination.kind !== "pages" && destination.kind !== "home";
    afterNavigationGuards(applyBackNavigation, undefined, leavingNotes);
  };
  const navigateForward = () => {
    if (movingNoteRef.current) return;
    if (viewForwardRef.current.length === 0) return;
    afterNavigationGuards((sourceView) => {
      const forward = viewForwardRef.current;
      if (!forward.length) return;
      updateHistory([...viewHistoryRef.current, sourceView], forward.slice(0, -1));
      const ahead = forward[forward.length - 1];
      showView(ahead, true, ahead.kind === "page" ? {} : undefined);
    }, undefined, (() => { const next = viewForwardRef.current[viewForwardRef.current.length - 1]; return !!next && !isTabView(next) && next.kind !== "pages" && next.kind !== "home"; })());
  };

  // Legacy standalone PageDetail confirms before calling this callback.
  const navigateBackFromPageDetail = () => {
    if (pageFlushRef.current) {
      navigateBack();
      return;
    }
    if (pageSavePending) return;
    setPageEditDirty(false);
    applyBackNavigation(viewRef.current);
  };
  const [sortMode, setSortMode] = useState<SortMode>("recent");
  const [memoryCollectionFilter, setMemoryCollectionFilter] = useState("");
  const [memorySourceFilter, setMemorySourceFilter] = useState("all");
  // The view says how Memories is read and which project and topic are open, so
  // Back and a refresh keep them.
  const memoryGroup = view.kind === "settings" ? view.byProject : undefined;
  const memoriesByProject = !!memoryGroup;
  const openMemoryProject = memoryGroup?.project;
  const openMemoryTopic = memoryGroup?.topic;
  const [stabilityFilter, setStabilityFilter] = useState<string | null>(null);
  const [sidebarPreferences, setSidebarPreferences] = useState<SidebarPreferences>(readSidebarPreferences);
  useEffect(() => writeSidebarPreferences(sidebarPreferences), [sidebarPreferences]);
  const [sidebarPreview, setSidebarPreview] = useState<SidebarPreferences | null>(null);
  const autoSidebar = useAutoCompactSidebar(sidebarPreferences, view.kind !== "connect-agent", newSidebarOn);
  const shownSidebarPreferences: SidebarPreferences = autoSidebar.compact ? { ...sidebarPreferences, mode: "icons" } : sidebarPreferences;
  const effectiveSidebar = sidebarPreview ?? shownSidebarPreferences;
  const { query, setQuery, debouncedQuery, results, isLoading: memorySearchLoading, error: memorySearchError } = useSearch();
  const isWikiWorkspaceView = view.kind === "pages" || view.kind === "home" || view.kind === "page" || view.kind === "page-draft" || isTileView(view);

  useViewScroll(mainContentRef, viewScrollDestination,
    view.kind === "source-document" ? readySourceView === view : view.kind !== "page" || view.mode === "read" || readyEditorView === view,
    isWikiWorkspaceView ? ".wiki-workspace-content" : undefined, readingPositions);
  const handleSearchQueryChange = (nextQuery: string) => {
    const needsFlush = view.kind === "page-draft" || (view.kind === "page" && !!pageFlushRef.current)
      || (view.kind === "entity" && !!topicFlushRef.current) || (view.kind === "memory" && !!memoryFlushRef.current)
      || (view.kind === "space" && !!spaceIdentityFlushRef.current)
      || ((view.kind === "source-document" || view.kind === "sources") && !!sourceDescriptionFlushRef.current);
    if (!query && nextQuery && !needsFlush) {
      leaveCurrentPage(() => applySearchQuery(nextQuery), () => {});
      return;
    }
    if (!query && nextQuery && needsFlush) {
      withdrawDraftSearch();
      setPendingDraftSearchQuery(nextQuery);
      pendingDraftSearchCancelRef.current = afterNavigationGuards(() => {
        pendingDraftSearchCancelRef.current = null;
        setQuery(nextQuery);
        setPendingDraftSearchQuery(null);
      }, () => {
        // Search opens over the page, so an edit that couldn't be saved stays there.
        if (pendingDraftSearchCancelRef.current) applySearchQuery(nextQuery);
      });
      return;
    }
    applySearchQuery(nextQuery);
  };
  const applySearchQuery = (nextQuery: string) => {
    withdrawDraftSearch();
    setPendingDraftSearchQuery(null);
    setQuery(nextQuery);
  };
  const displayedSearchQuery = pendingDraftSearchQuery ?? query;
  // Memories are the AI's notes, not what was said: search shows the
  // conversation's own words instead (UX-FIND-1), and source passages with them.
  const { pages: inventoryPages } = useLibraryInventory();
  // Main reads this before it provides ScopeContext to its children.
  const pagesOnSide = scopeBlocked(scope) ? [] : inventoryPages;
  // Search follows the side shown. A team's side finds only the team's
  // pages: conversations, sources, topics and things are the person's own.
  const onTeamSide = Boolean(teamSide);
  const sourceResults = onTeamSide || web ? [] : results.filter((result) => searchResultTarget(result).kind === "file");

  useEffect(() => {
    if (view.kind !== "page-draft" && view.kind !== "page") setPendingDraftSearchQuery(null);
  }, [view.kind]);

  const { data: entityResults = [], isFetching: entitySearchLoading, error: entitySearchError } = useQuery({
    queryKey: ["searchEntities", debouncedQuery],
    queryFn: () => searchEntities(debouncedQuery, 5),
    enabled: debouncedQuery.length > 0,
  });

  // With the new sidebar on a computer on a team, Search asks for more pages
  // and keeps the shown side's first five, so another side's matches never
  // crowd them out. Off, it asks for five, as before.
  const pagesBySide = newSidebarOn && scope.teams.length > 0;
  const { data: conceptResults = [], isFetching: conceptSearchLoading, error: conceptSearchError } = useQuery({
    queryKey: pagesBySide ? ["searchPages", debouncedQuery, "by-side"] : ["searchPages", debouncedQuery],
    queryFn: () => searchPages(debouncedQuery, pagesBySide ? 50 : 5),
    enabled: debouncedQuery.length > 0,
  });

  const { data: conversationHits = [], isFetching: conversationSearchLoading } = useQuery({
    queryKey: ["searchConversations", debouncedQuery],
    queryFn: () => searchConversations(debouncedQuery, 5),
    enabled: debouncedQuery.trim().length > 0,
  });

  // What you're working on: the home list, matched here by title. An
  // experiment: while it is off, search shows no things either.
  const [thingsOn] = useExperiment("things");
  const { data: allThings = [] } = useQuery({
    queryKey: THINGS_QUERY_KEY,
    queryFn: listThings,
    enabled: thingsOn && debouncedQuery.trim().length > 0,
  });
  const thingResults = thingsOn && !onTeamSide ? matchingThings(allThings, debouncedQuery) : [];
  // Archived pages are out of the folder tree (as in Obsidian), so search is
  // where you find one: matched by title, opened read only with Restore.
  const { data: archivedPages = [] } = useQuery({
    queryKey: ARCHIVED_PAGES_QUERY_KEY,
    queryFn: listAllArchivedPagesExplicitBrowse,
    ...EXPLICIT_BROWSE_QUERY_POLICY,
    enabled: debouncedQuery.trim().length > 0,
  });
  const archivedResults = archivedPages
    .filter(page => isKnowledgePage(page) && scope.inScope(page.space) && matchesAllWords(page.title, debouncedQuery))
    .slice(0, 3);
  const pageResultsOnSide = conceptResults.filter((page) => scope.inScope(page.space)).slice(0, pagesBySide ? 5 : undefined);
  const joinedSearch = useJoinedTeamLibrary({ enabled: newSidebarOn && !!teamSide && mobileSearchOpen });
  const joinedResults = !newSidebarOn ? [] : shownJoinedTeamPages(joinedSearch.data, teamSide)
    .filter(({ page }) => matchesAllWords(page.title, debouncedQuery));
  // A link the team server no longer accepts is not the server being away:
  // it says so, with no Retry (UX-TEAM-MEMBER-8).
  const joinedSide = newSidebarOn ? teamSide : null;
  const joinedLinkEnded = shownTeamsDown("link_ended", joinedSearch.data, joinedSide)[0];
  const joinedUnavailable = !!joinedSide
    && (joinedSearch.isError || shownTeamsDown("away", joinedSearch.data, joinedSide).length > 0);
  // The new sidebar keeps the side's newest six. Off, it takes the newest six,
  // then keeps the side's when this computer is on a team, as before.
  const pageIdsOnSide = new Set((newSidebarOn ? pagesOnSide.filter((page) => scope.inScope(page.space)) : pagesOnSide).map((page) => page.id));
  const recentTeamPages = useRecentTeamPages(joinedSearch.data, newSidebarOn ? teamSide : null);
  const isRecentOnSide = (item: RecentSearchItem) => item.kind === "space" ? scope.inScope(item.title) : pageIdsOnSide.has(item.id);
  const recentOnSide = newSidebarOn ? [...recentSearchItems.filter(isRecentOnSide), ...recentTeamPages.map((page) => ({ ...page, kind: "team-page" as const }))]
    .sort((left, right) => right.visitedAt - left.visitedAt).slice(0, 6)
    // A team server's browser may be shared: only pages this member reads.
    : scope.teams.length > 0 || isTeamMemberMode() ? recentSearchItems.slice(0, 6).filter(isRecentOnSide)
      : recentSearchItems.slice(0, 6);

  const searchLoading = !!displayedSearchQuery.trim() && (
    displayedSearchQuery !== debouncedQuery || memorySearchLoading || entitySearchLoading || conceptSearchLoading || (newSidebarOn && !!teamSide && joinedSearch.isPending)
  );
  // Conversation words are best effort: an older daemon without the route,
  // or a transcript that moved, leaves that group empty rather than failing.
  const searchError = displayedSearchQuery === debouncedQuery
    && !!(memorySearchError || entitySearchError || conceptSearchError);

  const toggleSidebar = () => {
    setSidebarPreview(null);
    if (autoSidebar.compact) {
      autoSidebar.keepExpanded();
      return;
    }
    setSidebarPreferences((current) => ({ ...current, visible: !current.visible }));
  };
  // The pages already loaded for Recent tell which section an open page
  // lights, and which folder a new page beside it lands in.
  const { data: shellPages, isSuccess: shellPagesLoaded, isPending: shellPagesPending, refetch: listShellPages } = useQuery({ queryKey: SHELL_PAGES_QUERY_KEY, queryFn: listAllActivePages, staleTime: 30_000 });
  // Once, on the first good page list: a page deleted since the refresh leaves no tab behind.
  const restoredPageIds = useRef<Set<string> | null>(null);
  const restoredRightTabs = [startRight, ...[...startParked.values()].map(side => side.right)].flatMap(right => right?.tabs ?? []);
  restoredPageIds.current ??= new Set([...noteTabs, ...restoredRightTabs, ...(restoredView ? [view, ...viewHistory].map(shown => ({ view: shown })) : []), ...[...startParked.values()].flatMap(side => [side, ...side.tabs])]
    .flatMap(item => item.view.kind === "page" ? [item.view.pageId] : []));
  const prunedRestored = useRef(false);
  useEffect(() => {
    if (prunedRestored.current || !shellPagesLoaded || !shellPages) return;
    prunedRestored.current = true;
    const live = new Set(shellPages.map(page => page.id));
    const pruned = pruneStalePages(noteTabsRef.current, viewRef.current, restoredPageIds.current!, live);
    if (pruned.tabs.length !== noteTabsRef.current.length) updateNoteTabs(pruned.tabs);
    if (pruned.view !== viewRef.current) setView(pruned.view);
    const kept = (entries: View[]) => entries.filter(entry => pruneStalePages([], entry, restoredPageIds.current!, live).view === entry);
    const [past, forward] = [kept(viewHistoryRef.current), kept(viewForwardRef.current)];
    // A page dropped here, or the one showing, can leave the screen now shown
    // nearest behind or ahead of itself: one press must still move.
    if (past.length !== viewHistoryRef.current.length || forward.length !== viewForwardRef.current.length || pruned.view !== viewRef.current) {
      updateHistory(distinct(past, pruned.view), distinct(forward, pruned.view));
    }
    secondaryGroupRef.current?.pruneRestoredPages(restoredPageIds.current!, live);
    // The sides set aside before the refresh lose them too, right-hand group and all.
    for (const [key, parked] of parkedSides.current) {
      const left = pruneStalePages(parked.tabs, parked.view, restoredPageIds.current!, live);
      const parkedRight = parked.right;
      const right = parkedRight ? pruneStaleRightGroup(parkedRight.tabs, parkedRight.view, restoredPageIds.current!, live) : undefined;
      if (left.tabs.length === parked.tabs.length && left.view === parked.view
        && (!right || !parkedRight || (right.tabs.length === parkedRight.tabs.length && right.view === parkedRight.view))) continue;
      parkedSides.current.set(key, {
        ...parked, tabs: left.tabs, view: left.view === parked.view ? parked.view : left.tabs[0]?.view ?? { kind: "home" },
        right: right && parkedRight ? { ...parkedRight, tabs: right.tabs, view: right.view } : parkedRight,
      });
    }
    keepParkedSides();
  }, [shellPages, shellPagesLoaded]);
  const openPage = view.kind === "page" ? shellPages?.find((page) => page.id === view.pageId) : undefined;
  const savedRulesPages = useSavedRulesPageIds();
  // Only a page whose folders carry a section's name needs the daemon's
  // setting, to tell a Space's own folder from one the person named.
  const { data: spaceFoldersOn } = useQuery({ queryKey: SPACE_FOLDERS_QUERY_KEY, queryFn: () => getSpaceFolders(), enabled: !!openPage && pageSection(openPage, undefined, savedRulesPages) !== "docs", retry: false, staleTime: Infinity });
  const shellLayout = useMemo(() => spaceLayout(shellPages ?? [], spaceFoldersOn === true, scope.teamSpaces), [shellPages, spaceFoldersOn, scope.teamSpaces]);
  const activeNavigation = openPage ? navigationForSection(pageSection(openPage, shellLayout, savedRulesPages)) : activeNavigationForView(view);
  const creationFolderPath = view.kind === "pages"
    ? wikiCreationFolderPath
    : openPage ? pageFolderPath(openPage) || null
      : view.kind === "page-draft" ? view.folderPath ?? null : null;
  const wikiInventoryScope = view.kind === "pages" || view.kind === "page" || view.kind === "page-draft"
    ? view.inventoryScope ?? "all"
    : "all";
  const retainWikiScope = view.kind === "pages" || view.kind === "page" || view.kind === "page-draft";
  const openWikiDraft = (draftId: string, space: string | null) => openWikiNote({
    kind: "page-draft", draftId, space, inventoryScope: retainWikiScope ? view.inventoryScope : undefined,
  });
  // There is no home here (UX-HOME-8). The first time this run arrives at
  // it, the app opens the page read last; later (Back, the last tab closed)
  // it goes to Docs, never reopening a page the person just left.
  // A start that already opened a screen (a refresh, even of home) counts as having arrived.
  const openedWhereLeftOffRef = useRef(view.kind !== "home" || restoredView !== null);
  const leaveHome = (pages: readonly Page[]) => {
    if (viewRef.current.kind !== "home") return;
    const first = !openedWhereLeftOffRef.current;
    openedWhereLeftOffRef.current = true;
    // Before a big library has listed, the last start's answer sends us here
    // with no pages yet: take the history as written, not as filtered by none.
    const last = first ? readRecentPageHistory(pages.length > 0 ? { pages } : undefined).entries.find(entry => !isRecentTeamPageId(entry.id)) : undefined;
    // Docs, not an archived list a moment ago's Back would have kept.
    setWikiInventoryMode("folders");
    replaceView(last ? { kind: "page", pageId: last.id } : { kind: "pages" });
    // A page the right-hand group holds opens there and leaves this group on
    // home, which shows nothing now: show Docs here instead.
    if (viewRef.current.kind === "home") replaceView({ kind: "pages" });
    // The tab is named at once, not "New page" until the page has loaded.
    if (last?.title) {
      updateNoteTabs(noteTabsRef.current.map(tab => tab.key === `note:${last.id}` && !tab.title ? { ...tab, title: last.title } : tab));
    }
  };
  // Pages opens on the page read last, so its folders and pages show once, in
  // the tree beside it (UX-FIND-4). The pages screen itself is for when there
  // is no such page. A new page still open as a tab counts as the last one.
  const pagesListed = shellPages !== undefined && !scopeBlocked(scope);
  const pagesRowWaitingRef = useRef<View | null>(null);
  const openPagesRow = () => {
    setWikiInventoryMode("folders");
    if (view.kind !== "pages" && docsTreeShown) {
      // Already there: on a narrow window the tree waits behind its button.
      setWikiDirectoryOpenRequest(request => request + 1);
      return;
    }
    if (!pagesListed) {
      // Which page to open is not known yet: wait on the pages screen, until the person moves on.
      navigateTo({ kind: "pages" });
      pagesRowWaitingRef.current = viewRef.current;
      if (shellPages === undefined) void listShellPages();
      return;
    }
    const pageById = new Map(shellPages.map(page => [page.id, page]));
    // The right-hand group keeps its own pages; this row is for the main one.
    const free = (note: View) => isNoteView(note) && !secondaryGroupRef.current?.contains(note);
    const listed = (pageId: string) => {
      const page = pageById.get(pageId);
      return !!page && page.status === "active" && scope.inScope(page.space) && pageSection(page, shellLayout, savedRulesPages) === "docs";
    };
    const left = viewHistoryRef.current.slice().reverse().find(item => free(item) && findPrimaryNoteTab(item as NoteView)
      && (item.kind === "page-draft" ? scope.inScope(item.space) && folderSection(item.folderPath ?? null, shellLayout) === "docs" : item.kind === "page" && listed(item.pageId)));
    if (left) { focusPrimaryGroup(); navigateTo(left); return; }
    const last = readRecentPageHistory({ pages: shellPages }).entries.find(entry => listed(entry.id) && free({ kind: "page", pageId: entry.id }));
    if (last) { focusPrimaryGroup(); navigateTo({ kind: "page", pageId: last.id }, undefined, { title: last.title }); }
    else navigateTo({ kind: "pages" });
  };
  useEffect(() => {
    const stayed = pagesRowWaitingRef.current === view && wikiInventoryMode === "folders";
    if (stayed && !pagesListed) return;
    pagesRowWaitingRef.current = null;
    if (stayed) openPagesRow();
    // eslint-disable-next-line react-hooks/exhaustive-deps -- finishes one waiting click, when the pages have listed
  }, [pagesListed, view, wikiInventoryMode]);
  const openWikiPage = (page: Page, newTab = false) => {
    const next: NoteView = {
      kind: "page", pageId: page.id, mode: page.status === "archived" ? "read" : undefined,
      inventoryScope: retainWikiScope ? view.inventoryScope : undefined,
    };
    if (!newTab) { openWikiNote(next, { title: page.title }); return; }
    // Asked for by name, so the tab stays: a preview of the same page is kept.
    const open = findPrimaryNoteTab(next);
    if (open) keepTab(open.key);
    openWikiNote(next);
  };
  // The menu bar panel hands over here once it has shown this window: a page
  // from its recent list, or the review list for an AI edit waiting on the
  // user. "Open Wenlan" sends Home, which keeps whatever was open.
  const trayPanelNavigateRef = useRef<(target: TrayPanelTarget) => void>(() => {});
  trayPanelNavigateRef.current = (target) => {
    if (target.kind === "page") navigateTo({ kind: "page", pageId: target.pageId });
    else if (target.kind === "review") openReviewList();
    else if (target.kind === "memories") navigateTo({ kind: "settings", section: "memories" });
    else if (target.kind === "activity") openBackgroundWork();
  };
  useEffect(() => {
    const unlisten = listen<TrayPanelTarget>("tray-panel-navigate", ({ payload }) => {
      trayPanelNavigateRef.current(payload);
    });
    return () => { unlisten.then((f) => f()); };
  }, []);
  const responsiveSidebar = useResponsiveSidebar(!sidebarPreferences.visible, toggleSidebar, sidebarToggleRef);
  useEffect(() => setSidebarPreview(null), [view.kind, responsiveSidebar.isNarrow]);
  const sidebarCollapsed = responsiveSidebar.isNarrow ? responsiveSidebar.collapsed : !effectiveSidebar.visible;
  const sidebarOpen = responsiveSidebar.isNarrow ? responsiveSidebar.open : effectiveSidebar.visible;
  searchFallbackFocusRef.current = searchHeaderButtonRef.current ?? sidebarToggleRef.current;
  const standardSidebarMounted = view.kind !== "settings" && view.kind !== "connect-agent";
  const sidebarLayout = responsiveSidebar.presentation === "overlay"
    ? "overlay"
    : (!effectiveSidebar.visible || view.kind === "connect-agent")
      ? "zero"
      : effectiveSidebar.mode;
  const headerSidebarBackdropClass = `is-sidebar-backdrop-${sidebarLayout}`;
  // The toggle lines up with the sidebar icons under it (or, hidden, with where they return).
  const headerLeftInset = mainHeaderLeftInset(sidebarLayout === "overlay" ? "labels" : effectiveSidebar.mode);
  // The left side never lists pages: a section opens its list in the main
  // area (UX-FIND-4), so no directory sits in the sidebar or beside it.
  const spacesOverviewLabels = createSpacesOverviewLabels(t);
  const spaceDetailCopy = createSpaceDetailCopy(t);
  const { data: spaces, isPending: spacesPending } = useQuery({ queryKey: ["spaces"], queryFn: listSpaces });
  const spacesOnSide = useMemo(() => (spaces ?? []).filter((space) => !space.suggested && scope.inScope(space.name)), [spaces, scope]);
  const gettingStarted = useGettingStartedState();
  const exampleWikiSwitch = useExampleWikiSwitch();
  // Opening or leaving the example changes which wiki every read answers
  // from and refuses every write, so both editor groups save first, under the
  // same lock as moving a page between groups (the workspace is inert and
  // takes no input until the switch settles). Only once both have saved is
  // the workspace started over and the dataset changed. A refused save keeps
  // the user where they are, with their text.
  const switchExampleWiki = (active: boolean, startOwn = false) => {
    if (active === exampleWikiActive() || exampleSwitchPendingRef.current || movingNoteRef.current) return;
    exampleSwitchPendingRef.current = true;
    movingNoteRef.current = true;
    setMovingNote(true);
    const settled = () => {
      exampleSwitchPendingRef.current = false;
      movingNoteRef.current = false;
      setMovingNote(false);
    };
    afterNavigationGuards(() => {
      updateNoteTabs([]);
      primaryDraftIdentityByTab.current.clear();
      updateHistory([], []);
      pageSelectionsRef.current.clear();
      readingPositions.clear();
      tileListMemories.clear();
      setOwnershipNotice(null);
      setSecondaryOpen(false);
      setExampleWorkspaceEpoch(value => value + 1);
      setPageInventoryFilter("");
      dismissSearch();
      focusPrimaryGroup();
      // The example is a wiki to browse, so it opens on its pages; leaving it
      // comes back Home.
      showView(active ? { kind: "pages" } : { kind: "home" }, false);
      // Starting your own opens "Add your material" on the way back.
      if (startOwn) setStartIntent("material");
      if (active) exampleWikiSwitch.open(); else exampleWikiSwitch.close();
      settled();
    }, settled, true);
  };
  // With the new sidebar each side, Private or a team, keeps its own tabs, back
  // history and open screen, and switching never carries one side's tabs to the other.
  // Switching saves both editor groups first, under the same lock as above; a
  // refused save keeps the person on the side they are on, with their text.
  const side = teamSide?.key ?? SCOPE_PRIVATE;
  /** Sides that still exist. One gone keeps what it set aside, but it can no
   *  longer be chosen, so nothing of it shows. */
  const sideLives = (key: string) => key === SCOPE_PRIVATE || scope.teams.some(team => team.key === key);
  /** What was set aside, without pages and drafts deleted since. */
  const withoutDeleted = <T extends NoteTab>(tabs: readonly T[], drafts: ReadonlyMap<string, string>) => {
    const deleted = deletedPageIdsRef.current;
    const isGone = (candidate: View) => {
      if (!isNoteView(candidate)) return false;
      const tab = tabs.find(item => matchesNote(item, candidate));
      return deleted.has(noteId(candidate) ?? "") || (tab !== undefined && deleted.has(drafts.get(tab.key) ?? ""));
    };
    return { isGone, tabs: tabs.filter(tab => !isGone(tab.view)) };
  };
  const switchSide = (key: string, onRefused?: () => void, arrive?: View) => {
    if (key === workspaceSide.current) { scope.setScope(key); return; }
    if (movingNoteRef.current) return;
    movingNoteRef.current = true;
    setMovingNote(true);
    const settled = () => { movingNoteRef.current = false; setMovingNote(false); };
    afterNavigationGuards((sourceView) => {
      // Settings belongs to no side: starting or joining a team there stays there,
      // and each side keeps the screen behind Settings, which Back then opens.
      const inSettings = sourceView.kind === "settings";
      // The review list, or Rules at a link's waiting change, open here and to
      // arrive on Private, leaves this side's trail: it is never this side's
      // screen. Activity is, and so is Rules the person opened here.
      const onlyPassing = arrive?.kind === "distill-review" || (sourceView.kind === "pages" && sourceView.openChange !== undefined);
      const trail = [...viewHistoryRef.current, ...(onlyPassing && arrive && sameDestination(sourceView, arrive) ? [] : [withoutOpenChange(sourceView)])].filter(entry => entry.kind !== "settings")
        .filter((entry, index, all) => index === 0 || !sameDestination(entry, all[index - 1]));
      if (workspaceSide.current !== null) {
        parkedSides.current.set(workspaceSide.current, {
          view: trail[trail.length - 1] ?? noteTabsRef.current[0]?.view ?? { kind: "home" }, tabs: noteTabsRef.current, drafts: new Map(primaryDraftIdentityByTab.current),
          past: trail.slice(0, -1), forward: viewForwardRef.current, right: secondaryGroupRef.current?.park(), tab: activeTabRef.current,
        });
      }
      const kept = parkedSides.current.get(key);
      parkedSides.current.delete(key);
      const left = withoutDeleted(kept?.tabs ?? [], kept?.drafts ?? new Map());
      const right = withoutDeleted(kept?.right?.tabs ?? [], kept?.right?.drafts ?? new Map());
      workspaceSide.current = key;
      primaryDraftIdentityByTab.current = new Map(kept?.drafts);
      updateNoteTabs(left.tabs);
      // Behind Settings: the screen that side showed, or a new team's Activity.
      const behindSettings = (!inSettings ? [] : kept ? [kept.view] : key !== SCOPE_PRIVATE ? [{ kind: "activity" } as View] : [])
        .filter(entry => !arrive || !sameDestination(entry, arrive));
      updateHistory([...(kept?.past ?? []), ...behindSettings].filter(entry => !left.isGone(entry)), (kept?.forward ?? []).filter(entry => !left.isGone(entry)));
      secondaryGroupRef.current?.restore(kept?.right && {
        ...kept.right, tabs: right.tabs,
        view: kept.right.view && !right.isGone(kept.right.view) ? kept.right.view : right.tabs[0]?.view ?? null,
      });
      setPageInventoryFilter("");
      scope.setScope(key);
      // Back with no history left ends where it did on that side, not on the other side's Activity.
      setActiveTab(kept?.tab ?? "home");
      if (!inSettings || arrive) {
        focusPrimaryGroup();
        // A team shown for the first time in this window opens on its Activity;
        // a side shown before goes back to what it showed. A screen asked for
        // from outside opens over it, and Back goes there.
        const landing: View = key !== SCOPE_PRIVATE && !kept ? { kind: "activity" }
          : kept && !left.isGone(kept.view) ? kept.view : left.tabs[0]?.view ?? { kind: "home" };
        if (arrive && !inSettings && !sameDestination(landing, arrive)) updateHistory([...viewHistoryRef.current, landing], []);
        showView(arrive ?? landing);
      }
      keepParkedSides();
      settled();
    }, () => { settled(); onRefused?.(); }, true);
  };
  // The review list holds Private's items, so opened from outside this window
  // (the menu bar panel, a link) it opens on Private, the way the side switch
  // goes there; a save that refuses keeps the person where they are. Before
  // the sides are known it opens at once, and the start below moves it.
  const openOnPrivate = (target: View) => {
    if (!scope.team || (newSidebarOn && (workspaceSide.current === null || movingNoteRef.current))) navigateTo(target);
    else if (newSidebarOn) switchSide(SCOPE_PRIVATE, undefined, target);
    else navigateTo(target, undefined, undefined, () => scope.setScope(SCOPE_PRIVATE));
  };
  const openReviewList = () => openOnPrivate({ kind: "distill-review" });
  // So does the background work, which a team's Activity leaves out.
  const openBackgroundWork = () => openOnPrivate({ kind: "activity", openBackground: true });
  const openBackgroundWorkRef = useRef(openBackgroundWork);
  openBackgroundWorkRef.current = openBackgroundWork;
  const openReviewListRef = useRef(openReviewList);
  openReviewListRef.current = openReviewList;
  // And the waiting rule changes, looked for in a list read anew: an older one
  // may not hold this one yet.
  const openRuleChange = (planId: string) => {
    void queryClient.resetQueries({ queryKey: RULES_REVIEW_QUERY_KEY, exact: true });
    openOnPrivate({ kind: "pages", section: "rules", openChange: planId });
  };
  const openRuleChangeRef = useRef(openRuleChange);
  openRuleChangeRef.current = openRuleChange;
  // Opened once: neither Back nor a refresh opens it again.
  const changeOpened = () => {
    const shown = viewRef.current;
    if (shown.kind === "pages" && shown.openChange) showView(withoutOpenChange(shown), false);
  };
  // The side can also change by itself: a team joined, left or no longer
  // shared. The tabs then follow it. When a save holds them back, the window
  // goes back to the side they belong to; if that side is gone, they stay open.
  useEffect(() => {
    if (!newSidebarOn || scopeBlocked(scope)) return;
    if (workspaceSide.current === null) {
      // After a refresh this window shows its own side again, with its tabs,
      // also when another window chose another side since (UX-HOME-8).
      const shown = startSides.shown;
      // The review list, the background work, or a waiting rule change showing when the sides become
      // known opens on Private.
      if ((view.kind === "distill-review" || (view.kind === "activity" && view.openBackground) || (view.kind === "pages" && view.openChange)) && (shown ?? side) !== SCOPE_PRIVATE) {
        workspaceSide.current = shown ?? side;
        keepParkedSides();
        switchSide(SCOPE_PRIVATE, undefined, view);
        return;
      }
      if (shown !== null && shown !== side && sideLives(shown)) {
        workspaceSide.current = shown;
        keepParkedSides();
        scope.setScope(shown);
        return;
      }
      // A side gone since takes its tabs with it (switchSide below).
      workspaceSide.current = shown ?? side;
      keepParkedSides();
      // An app start on a team opens its Activity; a link or a refresh keeps what it named.
      if (side === workspaceSide.current && side !== SCOPE_PRIVATE && startsFresh && view.kind === "home") showView({ kind: "activity" }, false);
    }
    if (workspaceSide.current !== side) {
      const from = workspaceSide.current;
      switchSide(side, () => {
        if (from === SCOPE_PRIVATE || scope.teams.some(team => team.key === from)) scope.setScope(from);
        else workspaceSide.current = side;
      });
    }
  }, [newSidebarOn, scope.blocked, side, movingNote]);
  useEffect(() => {
    if (!mobileSearchOpen) return;
    // A team's pages come from its own list (see recentTeamPages).
    const pages = readRecentPageHistory().entries.filter((entry) => !isRecentTeamPageId(entry.id)).map((entry) => ({
      kind: "page" as const,
      id: entry.id,
      title: entry.title,
      visitedAt: entry.visitedAt,
    }));
    const spacesHistory = readRecentSpaceHistory(spaces === undefined ? undefined : { spaces });
    const recentSpaces = spacesHistory.entries.map((entry) => ({
      kind: "space" as const,
      id: entry.id,
      title: entry.name,
      visitedAt: entry.visitedAt,
    }));
    // Kept whole: Search takes six of these (see recentOnSide).
    setRecentSearchItems([...pages, ...recentSpaces]
      .sort((left, right) => right.visitedAt - left.visitedAt || left.kind.localeCompare(right.kind) || left.id.localeCompare(right.id)));
  }, [mobileSearchOpen, spaces]);

  const loadedPageStatusRef = useRef(new Map<string, Page["status"]>());
  const handlePageLoaded = useCallback((page: Pick<Page, "id" | "status" | "title">, notShown?: boolean) => {
    loadedPageStatusRef.current.set(page.id, page.status);
    if (page.status === "active") deletedPageIdsRef.current.delete(page.id);
    // An AI tool wrote or archived this page since the list was read: read it again, so Pages and Recent agree with the page.
    const listed = queryClient.getQueryData<Page[]>(SHELL_PAGES_QUERY_KEY);
    if (listed && listed.some(item => item.id === page.id) !== (page.status === "active")) void queryClient.invalidateQueries({ queryKey: SHELL_PAGES_QUERY_KEY });
    if (notShown) renameRecentPage(page.id, page.title);
    else recordRecentPageVisit(page);
    const next = noteTabsRef.current.map(tab => noteId(tab.view) === page.id ? { ...tab, title: page.title } : tab);
    if (next.some((tab, index) => tab.title !== noteTabsRef.current[index].title)) updateNoteTabs(next);
  }, [queryClient]);
  // A page that never loads names its tab "couldn't be loaded" (the failure may be a stopped daemon, not a deleted page) instead of staying blank.
  const handlePageLoadFailed = useCallback((pageId: string) => {
    const next = noteTabsRef.current.map(tab => noteId(tab.view) === pageId && !tab.title ? { ...tab, title: t("pages.editor.loadError") } : tab);
    if (next.some((tab, index) => tab !== noteTabsRef.current[index])) updateNoteTabs(next);
  }, [t]);
  const handlePageDeleted = useCallback((pageId: string) => {
    deletedPageIdsRef.current.add(pageId);
    forgetRecentPage(pageId);
    const isPage = (candidate: View) => candidate.kind === "page" && candidate.pageId === pageId;
    updateNoteTabs(noteTabsRef.current.filter(tab => !isPage(tab.view)));
    updateHistory(viewHistoryRef.current.filter(candidate => !isPage(candidate)), viewForwardRef.current.filter(candidate => !isPage(candidate)));
    pageSelectionsRef.current.delete(pageId);
    secondaryGroupRef.current?.removePage(pageId);
    if (isPage(viewRef.current)) {
      pageFlushRef.current = null;
      pageNavigationTokenRef.current = null;
      pageSavePendingRef.current = false;
      pageEditDirtyRef.current = false;
      setPageSavePending(false);
      setPageEditDirty(false);
      setReadyEditorView(null);
    }
  }, []);
  // A list row asks to archive a page. When an editor has the page open, that
  // editor archives it (it saves first and holds the action lock), and the
  // list must not. Archive never runs the delete bookkeeping above: the page
  // keeps its tabs, its back history and its place in recently opened.
  const archiveOpenPage = async (pageId: string): Promise<boolean> => {
    const busy = () => { toast(t("pages.archive.busy")); return true; };
    if (movingNoteRef.current) return busy();
    const current = viewRef.current;
    if (current.kind === "page" && current.pageId === pageId) {
      const owner = pageArchiveRef.current;
      if (owner?.pageId !== pageId || !await owner.archive()) return busy();
      return true;
    }
    const secondary = await secondaryGroupRef.current?.archiveOpenPage(pageId);
    if (secondary === "busy") return busy();
    return secondary === "handled";
  };
  // Restored from Archived pages: it exists again for back and forward.
  const handlePageRestored = useCallback((pageId: string) => {
    deletedPageIdsRef.current.delete(pageId);
  }, []);
  // A note deleted from the Wiki directory (published page or draft) may have a
  // tab here. Drop it, and when it was on screen show its neighbour or the Wiki
  // home. No navigation guard runs: the note no longer exists to be saved.
  const handleDirectoryNoteDeleted = (id: string) => {
    const before = noteTabsRef.current;
    const goneTabs = before.filter(tab => noteId(tab.view) === id || primaryDraftIdentityByTab.current.get(tab.key) === id);
    const firstIndex = before.findIndex(tab => goneTabs.includes(tab));
    const isGone = (candidate: View) => isNoteView(candidate)
      && (noteId(candidate) === id || goneTabs.some(tab => matchesNote(tab, candidate)));
    const wasOnScreen = isGone(viewRef.current);
    handlePageDeleted(id);
    if (goneTabs.length > 0) {
      for (const tab of goneTabs) primaryDraftIdentityByTab.current.delete(tab.key);
      updateNoteTabs(noteTabsRef.current.filter(tab => !goneTabs.some(gone => gone.key === tab.key)));
    }
    updateHistory(viewHistoryRef.current.filter(entry => !isGone(entry)), viewForwardRef.current.filter(entry => !isGone(entry)));
    if (!wasOnScreen) return;
    const remaining = noteTabsRef.current;
    const next: View = remaining[Math.min(Math.max(firstIndex, 0), remaining.length - 1)]?.view ?? { kind: "home" };
    showView(next);
  };
  const handleDraftTitleChange = useCallback((title: string) => {
    const current = viewRef.current;
    if (current.kind !== "page-draft") return;
    const next = noteTabsRef.current.map(tab => matchesNote(tab, current) ? { ...tab, title } : tab);
    if (next.some((tab, index) => tab.title !== noteTabsRef.current[index].title)) updateNoteTabs(next);
  }, []);
  const handleSpaceLoaded = useCallback((space: Space) => {
    const runtime = spaces === undefined
      ? undefined
      : { spaces: [space, ...spaces.filter((current) => current.id !== space.id)] };
    recordRecentSpaceVisit(space, runtime);
    setView((current) => current.kind === "space" && current.spaceName === space.name
      ? { ...current, spaceId: space.id }
      : current);
  }, [spaces]);
  const handleSpaceRenamed = useCallback((space: Pick<Space, "id" | "name">) => {
    const runtime = spaces === undefined
      ? undefined
      : {
          spaces: spaces.map((current) => current.id === space.id
            ? { ...current, name: space.name }
            : current),
        };
    renameRecentSpace(space, runtime);
    setView((current) => current.kind === "space" && current.spaceId === space.id
      ? { ...current, spaceName: space.name }
      : current);
  }, [spaces]);
  const handleSpaceDeleted = useCallback((spaceId: string) => {
    const runtime = spaces === undefined
      ? undefined
      : { spaces: spaces.filter(({ id }) => id !== spaceId) };
    deleteRecentSpace(spaceId, runtime);
  }, [spaces]);

  const isMemories = view.kind === "settings" && view.section === "memories";
  const memorySearch = memoryCollectionFilter.trim();
  const memoryListLimit = memorySearch ? Number.MAX_SAFE_INTEGER : 200;
  const { data: memories = [] } = useQuery({
    queryKey: memorySearch ? ["memories", "all"] : ["memories"],
    queryFn: () => listMemoriesRich(undefined, undefined, undefined, memoryListLimit),
    placeholderData: keepPreviousData,
    refetchInterval: isMemories && !memorySearch ? 5000 : false,
  });

  const memoryImport = useQuery({ queryKey: ["aiMemoryImport"], queryFn: getAiMemoryImport, enabled: isMemories && !exampleWiki, retry: false, refetchInterval: (query) => query.state.data?.reading ? 2000 : false });
  const sourceTiles = !memoryImport.isError && !!memoryImport.data?.import;
  const memorySources = useQuery({ queryKey: ["memories", "sources"], queryFn: getAiMemorySources, enabled: isMemories && !exampleWiki, refetchInterval: (query) => memoriesByProject && query.state.data?.projects?.some((project) => project.sort && !project.sort.problem) ? 2000 : sourceTiles || memoriesByProject ? 5000 : false });
  // Projects cover every memory, so they do not wait for an import.
  const byProjectOffered = !exampleWiki && !!memorySources.data;
  const sourcesRefused = usePersonReadRefused(memorySources.error);
  const memoryProject = memoriesByProject && openMemoryProject ? memorySources.data?.projects?.find((item) => projectKey(item.project) === projectKey(openMemoryProject)) : undefined;
  const projectTiles = memoriesByProject && byProjectOffered && !!memorySources.data?.projects?.length && !memoryProject;
  const memoryTopic = openMemoryTopic ? memoryProject?.topics?.find((item) => JSON.stringify(item.topic) === JSON.stringify(openMemoryTopic)) : undefined;
  // Typing in a sorted project searches all of its memories.
  const topicTiles = !!memoryProject?.topics?.length && !memoryTopic && !memorySearch;
  const openGroup = memoryTopic ?? memoryProject;
  const shownSources = memorySources.data && openGroup ? sourcesIn(memorySources.data, openGroup) : memorySources.data;
  // Going up a level is Back when that is where the person came from.
  const showMemoryProjects = (byProject: boolean, project?: MemoryProject, topic?: MemoryTopic) => {
    readByProjectRef.current = byProject;
    const next: View = { kind: "settings", section: "memories", ...(byProject ? { byProject: { ...(project ? { project } : {}), ...(topic ? { topic } : {}) } } : {}) };
    const last = viewHistoryRef.current[viewHistoryRef.current.length - 1];
    if (sameDestination(viewRef.current, next)) replaceView(next);
    else if (last && sameDestination(last, next)) navigateBack();
    else navigateTo(next);
  };
  // What was typed narrowed the other list.
  const memoryListKey = isMemories ? memoryGroupKey(view) : null;
  const typedForRef = useRef(memoryListKey);
  useEffect(() => {
    if (memoryListKey === null) return;
    if (typedForRef.current !== null && typedForRef.current !== memoryListKey) setMemoryCollectionFilter("");
    typedForRef.current = memoryListKey;
  }, [memoryListKey]);
  // The chosen filter, asked of the daemon so it covers every memory; its
  // count is the one its chip shows. Unknown (a tool taken back) reads as All.
  const onlyTool = shownSources?.tools.find((tool) => memorySourceFilter === `only:${tool.tool}`);
  const filterCount = memorySourceFilter === "held" ? shownSources?.held : memorySourceFilter === "several" ? shownSources?.both : onlyTool?.only;
  const effectiveMemorySourceFilter = sourceTiles && filterCount && filterCount > 0 ? memorySourceFilter : "all";
  const effectiveOnlyTool = shownSources?.tools.find((tool) => effectiveMemorySourceFilter === `only:${tool.tool}`);
  const effectiveFilterCount = effectiveMemorySourceFilter === "held" ? shownSources?.held : effectiveMemorySourceFilter === "several" ? shownSources?.both : effectiveOnlyTool?.only ?? openGroup?.count;
  const filtering = byProjectOffered && !projectTiles && !topicTiles && (effectiveMemorySourceFilter !== "all" || !!memoryProject);
  // A project can hold thousands: its newest first, all of them to search.
  const notedLimit = memoryProject && !memorySearch ? Math.min(effectiveFilterCount ?? 0, memoryListLimit) : effectiveFilterCount;
  const openProjectKey = memoryProject && projectKey(memoryProject.project) + JSON.stringify(memoryTopic?.topic ?? null);
  const notedMemories = useQuery({
    queryKey: ["memories", "noted", effectiveMemorySourceFilter, openProjectKey, notedLimit, effectiveFilterCount],
    queryFn: () => listMemoriesRich(undefined, undefined, undefined, notedLimit, effectiveMemorySourceFilter === "held", effectiveMemorySourceFilter === "several" ? "several" : effectiveOnlyTool ? { only: effectiveOnlyTool.tool } : undefined, ...(memoryProject ? [memoryProject.project] : []), ...(memoryTopic ? [memoryTopic.topic] : [])),
    placeholderData: (previous, previousQuery) => previousQuery?.queryKey[2] === effectiveMemorySourceFilter && previousQuery.queryKey[3] === openProjectKey ? previous : undefined,
    enabled: isMemories && filtering,
    refetchInterval: 5000,
  });
  const toolsByMemory = Object.fromEntries(Object.entries(memorySources.data?.memories ?? {}).map(([id, tools]) => [id, tools.map((tool) => ({ tool, name: memorySources.data?.tools.find((item) => item.tool === tool)?.tool_name ?? tool }))]));

  // Listen for capture events
  useEffect(() => {
    const unlisten = listen<{ source: string }>("capture-event", () => {
      queryClient.invalidateQueries({ queryKey: ["memories"] });
      queryClient.invalidateQueries({ queryKey: ["memoryStats"] });
      queryClient.invalidateQueries({ queryKey: ["recentChanges"] });
      queryClient.invalidateQueries({ queryKey: ["recentRetrievals"] });
      queryClient.invalidateQueries({ queryKey: ["spaces"] });
    });
    return () => { unlisten.then((f) => f()); };
  }, [queryClient]);

  // "Open in Wenlan" on the relay pairing page sends a wenlan://pair link. The
  // native side holds the code until asked, so a link that launched the app is
  // not lost before this listener exists. The approval dialog takes it from here.
  useEffect(() => {
    if (web) return;
    const pull = () => {
      takeRemotePairingLink()
        .then((code) => { if (code) setPendingPairingCode(code); })
        .catch(() => {});
    };
    pull();
    const unlisten = listen("remote-pairing-link", pull);
    return () => { unlisten.then((f) => f()); };
  }, [web]);

  // wenlan://page/{id}, wenlan://memory/{id} and wenlan://thing/{id} links (an
  // AI tool prints them next to an in-chat reminder, or where a conversation
  // was saved) open that page, memory or thing. As with pairing,
  // the native side holds the link until asked, so a cold start keeps it.
  const openLinkNavigateRef = useRef<(target: OpenLinkTarget) => void>(() => {});
  openLinkNavigateRef.current = (target) => {
    if (target.kind === "page") navigateTo({ kind: "page", pageId: target.pageId });
    else if (target.kind === "memory") navigateTo({ kind: "memory", sourceId: target.memoryId });
    else if (target.kind === "thing") navigateTo({ kind: "thing", thingId: target.thingId });
  };
  useEffect(() => {
    if (web) return;
    const pull = () => {
      takeOpenLink()
        .then((target) => { if (target) openLinkNavigateRef.current(target); })
        .catch(() => {});
    };
    pull();
    const unlisten = listen("wenlan-open-link", pull);
    return () => { unlisten.then((f) => f()); };
  }, [web]);

  // Cmd/Ctrl+K is delivered by App.tsx and opens the shared search dialog.
  const focusSearchRef = useRef<() => void>(() => {});
  useEffect(() => {
    const focusSearch = () => {
      if (pageSavePending || isInputCompositionActive()) return;
      if (searchDialogOpenRef.current) {
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
        return;
      }
      selectSearchOnOpenRef.current = true;
      openSearchRef.current();
    };
    focusSearchRef.current = focusSearch;
    const unlisten = listen("focus-search", focusSearch);
    const unlistenMemory = web && listen<{ sourceId: string }>("navigate-to-memory", ({ payload }) => {
      navigateToRef.current({ kind: "memory", sourceId: payload.sourceId });
    });
    const openAddress = () => {
      const target = parseOpenTarget(window.location.hash);
      if (!target) return;
      window.history.replaceState(window.history.state, "", window.location.pathname + window.location.search);
      const open = (destination: View, address: string | null = null, keys: readonly (readonly unknown[])[] = []) => {
        navigateToRef.current(destination, undefined, undefined, () => {
          addressRef.current = address;
          setAddressVisit(visit => visit + 1);
          for (const queryKey of keys) void queryClient.resetQueries({ queryKey, exact: true });
        });
      };
      if (target.kind === "page") open({ kind: "page", pageId: target.pageId });
      else if (target.kind === "review") openReviewListRef.current();
      else if (target.kind === "search") focusSearch();
      else if (target.kind === "skills") open({ kind: "pages", section: "skills" });
      else if (target.kind === "rule-change") openRuleChangeRef.current(target.planId);
      else if (target.kind === "activity") openBackgroundWorkRef.current();
      else if (target.kind === "memories") open({ kind: "settings", section: "memories" });
      else if (target.kind === "memory") {
        open({ kind: "memory", sourceId: target.sourceId }, `memory:${target.sourceId}`, [["memoryDetail", target.sourceId]]);
      } else if (target.kind === "skill" || target.kind === "rule") {
        const destination: TileView = target.kind === "skill"
          ? { kind: "skill-tile", name: target.name }
          : { kind: "rule-tile", key: target.key, title: t("sidebar.rules") };
        open(destination, tileTabKey(destination), [RULES_OVERVIEW_QUERY_KEY, HELD_SKILLS_KEY, LOCAL_SKILLS_KEY, ["team"], ["team-memberships"], ["team-rules-shared"], ["team-rules-received"], ["team-rules-offers"], ["team-skills-shared"]]);
      } else setWebCaptureOpen(true);
    };
    if (web) {
      openAddress();
      window.addEventListener("hashchange", openAddress);
    }
    return () => {
      if (web) window.removeEventListener("hashchange", openAddress);
      unlisten.then((f) => f());
      if (unlistenMemory) unlistenMemory.then((f) => f());
    };
  }, [pageSavePending, web]);

  useEffect(() => {
    if (!mobileSearchOpen || !selectSearchOnOpenRef.current) return;
    selectSearchOnOpenRef.current = false;
    searchInputRef.current?.select();
  }, [mobileSearchOpen]);

  // Keyboard shortcuts
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      // keyCode 229 is the IME's own keydown (WebView2 reports it before
      // compositionstart); the observer covers keys pressed while a candidate
      // window is open in any field.
      if (e.defaultPrevented || e.isComposing || e.keyCode === 229 || isInputCompositionActive()) return;
      // Cmd/Ctrl+R reloads the window, like other desktop apps built on a web
      // view. It works from inside an editor too, and saves the open note first.
      if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "r") {
        e.preventDefault();
        afterPrimaryNavigationGuards(() => reloadWindow());
        return;
      }
      // In the app the system hands Cmd/Ctrl+K over (see focus-search above); a
      // browser tab has only its own keys. Ctrl+K on a Mac deletes to the end
      // of the line, so there only Cmd+K searches.
      if (web && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "k"
        && (/Mac|iPhone|iPad/.test(navigator.platform) ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey)) {
        e.preventDefault();
        focusSearchRef.current();
        return;
      }
      if (e.key === "Escape" && movingNoteRef.current) return;
      const target = e.target;
      const closesOpenSearch = e.key === "Escape" && mobileSearchOpen;
      if (
        target instanceof Element
        && target.closest(
          'input, textarea, select, [contenteditable]:not([contenteditable="false"])',
        )
        && !closesOpenSearch
      ) {
        return;
      }
      if (e.key === "/" && !e.metaKey && !e.ctrlKey) {
        if (pageSavePending) return;
        e.preventDefault();
        openSearch();
      }
      if (e.key === "Escape") {
        if (e.defaultPrevented) return;
        if (!query && !mobileSearchOpen && target instanceof Element && target.closest('[data-note-group-id="secondary"]')) return;
        if (responsiveSidebar.presentation === "overlay" && responsiveSidebar.open) return;
        if (query) {
          setQuery("");
        } else if (mobileSearchOpen) {
          dismissSearch();
        } else if (view.kind === "page-draft") {
          // PageDraftEditor owns Escape so it can await the same flush gate as Back.
          return;
        } else if (view.kind === "source-document" || view.kind === "entity" || view.kind === "memory" || view.kind === "settings" || view.kind === "import" || view.kind === "graph" || view.kind === "page" || view.kind === "team-page" || view.kind === "space" || view.kind === "thing" || view.kind === "distill-review") {
          navigateBack();
        }
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [mobileSearchOpen, pageEditDirty, pageSavePending, query, responsiveSidebar.open, responsiveSidebar.presentation, view, web]);

  // Close dropdowns on outside click
  const handleEntityClick = (entityId: string) => {
    if (entityId === "__create_profile__") {
      navigateTo({ kind: "settings", section: "general" });
    } else if (entityId.startsWith("memory:")) {
      navigateTo({ kind: "memory", sourceId: entityId.replace("memory:", "") });
    } else if (entityId.startsWith("page:")) {
      navigateTo({ kind: "page", pageId: entityId.replace("page:", "") });
    } else {
      navigateTo({ kind: "entity", entityId });
    }
  };

  const openSearchResult = async (result: SearchResult) => {
    dismissSearch();
    const target = searchResultTarget(result);
    if (target.kind === "page") {
      navigateTo({ kind: "page", pageId: target.pageId });
    } else if (target.kind === "file") {
      try {
        await openSearchResultTarget(target.url);
      } catch (err) {
        console.warn("[search] open file failed", err);
        toast(t("sourceAccess.openFileFailed"));
      }
    } else {
      navigateTo({ kind: "memory", sourceId: result.source_id });
    }
  };

  const isSettingsView = view.kind === "settings";
  const keyboardShortcutModifier = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘" : "Ctrl";
  const searchActionLabel = t(isSettingsView ? (noHome ? "settings.backToDocs" : "settings.home") : "main.searchButton");
  const searchActionTitle = isSettingsView
    ? searchActionLabel
    : `${searchActionLabel} (${t("main.searchShortcut", { modifier: keyboardShortcutModifier })})`;
  const globalActions = (
          <div className="workspace-header-actions relative z-[1] flex items-center gap-1 shrink-0">
            {!(isSettingsView && noHome) && (view.kind === "connect-agent" || sidebarLayout === "zero" || (responsiveSidebar.presentation === "overlay" && !responsiveSidebar.open)) && (
              <button
                aria-expanded={isSettingsView ? undefined : mobileSearchOpen}
                aria-label={searchActionLabel}
                className="mem-icon-action workspace-panel-toggle workspace-header-search-fallback"
                disabled={pageSavePending}
                onClick={(event) => isSettingsView ? navigateSettingsHome() : openSearch(event.currentTarget)}
                ref={searchHeaderButtonRef}
                title={searchActionTitle}
                type="button"
              >
                {isSettingsView ? <ArrowLeft size={18} aria-hidden="true" /> : (
                <svg aria-hidden="true" fill="none" height="18" stroke="currentColor" viewBox="0 0 24 24" width="18">
                  <path d="m21 21-4.35-4.35m2.35-5.65a8 8 0 1 1-16 0 8 8 0 0 1 16 0Z" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.8" />
                </svg>
                )}
              </button>
            )}
            <div className="workspace-document-tools-host" ref={setDocumentToolsHost} />
          </div>
  );

  // Archived pages are a short detour beside the reading column, opened
  // from Home; nothing else lists pages outside the main area.
  // Docs keeps its folder tree beside the page, as in Obsidian: shown on the
  // Docs list and on a Docs page, never on Home, Rules or Skills (UX-FIND-4).
  const docsTreeShown = (view.kind === "pages" && (view.section ?? "docs") === "docs")
    || (view.kind === "page" && (!openPage || pageSection(openPage, shellLayout, savedRulesPages) === "docs"))
    || (view.kind === "page-draft" && folderSection(view.folderPath ?? null, shellLayout) === "docs");
  // The new sidebar holds that list itself, on every screen.
  const wikiDirectoryShown = !newSidebarOn && !scopeBlocked(scope) && (wikiInventoryMode === "archived" || docsTreeShown);
  const wikiDirectoryTarget = isWikiWorkspaceView && wikiDirectoryShown ? workspaceDirectoryHost : null;
  const openGraph = newSidebarOn && !teamAccess.member && scope.teamData?.ready && !teamSide
    ? () => navigateTo({ kind: "graph" }) : undefined;
  // New page beside the open page, or in the open Space.
  const createPageHere = () => {
    if (view.kind === "team-page") { toast.error(t("sidebar.cannotCreateInTeam")); return; }
    if (exampleWiki) { showExampleWikiReadOnly(); return; }
    const currentPage = view.kind === "page" ? pagesOnSide.find((page) => page.id === view.pageId) : undefined;
    const archivedPage = newSidebarOn && view.kind === "page" && loadedPageStatusRef.current.get(view.pageId) === "archived";
    if (view.kind === "page" && !currentPage && !archivedPage) { toast.error(t("sidebar.cannotCreateFromPage")); return; }
    const currentPageSpace = archivedPage ? null : currentPage?.space;
    const currentSpace = view.kind === "space" ? view.spaceName
      : view.kind === "page" ? currentPageSpace ?? null
        : view.kind === "page-draft" ? view.space : null;
    if (!teamSide && currentSpace && !scope.inScope(currentSpace)) { toast.error(t("sidebar.cannotCreateInCurrentSpace")); return; }
    if (teamSide && currentSpace && !scope.teamWritable.includes(currentSpace)) { toast.error(t("sidebar.cannotCreateInTeam")); return; }
    const createSpace = teamSide
      ? currentSpace ?? scope.teamWritable[0] ?? null
      : currentSpace && scope.inScope(currentSpace) ? currentSpace : null;
    // The owner writes in every Space of the team, so an empty list
    // means the team has none yet, not that this person may not write.
    if (teamSide && createSpace === null) { toast.error(t(teamSide.hosted && scope.teamWritable.length === 0 ? "sidebar.teamHasNoSpace" : "sidebar.cannotCreateInTeam", { team: teamLabel(t, teamSide.team) }), { id: "team-new-page" }); return; }
    navigateTo({
      kind: "page-draft",
      space: createSpace,
      folderPath: wikiInventoryMode === "folders" ? creationFolderPath ?? undefined : undefined,
      inventoryScope: wikiInventoryMode === "folders" && (view.kind === "pages" || view.kind === "page" || view.kind === "page-draft")
        ? view.inventoryScope : undefined,
    });
  };
  // The sidebar's list back in view: in a narrow window its drawer opens,
  // shrunk to icons it widens, hidden it returns.
  const showSidebarList = () => {
    if (responsiveSidebar.isNarrow) { if (!responsiveSidebar.open) responsiveSidebar.toggle(); return; }
    setSidebarPreview(null);
    if (autoSidebar.compact) autoSidebar.keepExpanded();
    setSidebarPreferences((current) => ({ ...current, visible: true, mode: "labels" }));
  };
  // With the list in view in the sidebar, the pages screen holds only a start.
  // The example has nothing to start: it opens on its pages, in the main area.
  const pagesInSidebar = newSidebarOn && sidebarLayout === "labels" && !exampleWiki;
  // Only the person's own library has "About you", never a team's or the example.
  // After a refresh, a window that was on a team counts as the team's until it is back there.
  const backToTeam = workspaceSide.current === null && (startSides.shown ?? SCOPE_PRIVATE) !== SCOPE_PRIVATE;
  const ownLibrary = !exampleWiki && !teamAccess.member && !scope.team && !scope.teamPending && !backToTeam;
  const wikiDirectory = (
    <WikiDirectory
      sidebar={newSidebarOn ? {
        spaces: spacesOnSide,
        ready: !spacesPending && !shellPagesPending,
        activeSpaceId: view.kind === "space" ? view.spaceId ?? spacesOnSide.find((space) => space.name === view.spaceName)?.id : null,
        allSpacesOpen: view.kind === "spaces",
        onOpenAboutYou: !ownLibrary ? undefined : () => navigateTo({ kind: "about-you", title: t("aboutYou.title") }),
        aboutYouOpen: view.kind === "about-you",
        onOpenSpace: (spaceId, spaceName) => navigateTo({ kind: "space", spaceId, spaceName }),
        onOpenAllSpaces: () => navigateSpaces(false),
        onOpenTeamPage: (teamId, pageId) => navigateTo({ kind: "team-page", teamId, pageId }),
        onPageRenamed: (id, title) => {
          renameRecentPage(id, title);
          renamePinnedPage(id, title);
          updateNoteTabs(noteTabsRef.current.map((tab) => tab.view.kind === "page" && tab.view.pageId === id ? { ...tab, title } : tab));
          secondaryGroupRef.current?.renamePage(id, title);
        },
      } : undefined}
      onNewPage={newSidebarOn ? createPageHere : undefined}
      onOpenGraph={openGraph}
      archivedEntry={noHome && !exampleWiki && !teamAccess.member && !scope.team}
      key={exampleWiki ? "example" : "own"}
      id={WIKI_DIRECTORY_ID}
      inventoryMode={wikiInventoryMode}
      onInventoryModeChange={setWikiInventoryMode}
      inventoryScope={wikiInventoryScope}
      currentPageId={view.kind === "page" ? view.pageId : view.kind === "page-draft" ? view.draftId ?? null : null}
      currentFolderPath={view.kind === "page-draft" ? view.folderPath : undefined}
      browsing={view.kind === "pages" || view.kind === "home"}
      filter={pageInventoryFilter}
      onFilterChange={setPageInventoryFilter}
      onBrowse={(scope) => navigateTo({ kind: "pages", inventoryScope: scope })}
      onCreatePage={(folderPath, space) => navigateTo({ kind: "page-draft", space: space ?? null, folderPath, inventoryScope: retainWikiScope ? view.inventoryScope : undefined })}
      onOpenDraft={openWikiDraft}
      onOpenPage={openWikiPage}
      onDeletePage={handleDirectoryNoteDeleted}
      onArchiveOpenPage={archiveOpenPage}
      onSaveOpenPages={saveOpenPages}
      onRestorePage={handlePageRestored}
      onNavigate={() => {
        setWikiDirectoryCloseRequest(request => request + 1);
        if (newSidebarOn && responsiveSidebar.presentation === "overlay") responsiveSidebar.close();
      }}
      onRevealRequest={newSidebarOn ? showSidebarList : () => setWikiDirectoryOpenRequest(request => request + 1)}
    />
  );

  return (
    <ScopeProvider value={scope}>
    <TileListMemoryContext.Provider value={sideTileListMemory(tileListMemories, scope.team?.key ?? SCOPE_PRIVATE)}>
    <ReferenceNavigationProvider
      onOpenPage={(pageId) => navigateTo({ kind: "page", pageId })}
      onOpenMemory={(sourceId) => navigateTo({ kind: "memory", sourceId })}
    >
    <WorkspaceNavigationProvider>
    <WorkspaceReadingHostContext.Provider value={mainContentRef}>
    <WorkspacePaneHostContext.Provider value={workspacePaneHost}>
    <WorkspaceDocumentToolsHostContext.Provider value={documentToolsHost}>
    <SharedWikiInspectorContext.Provider value={isWikiWorkspaceView ? { activeGroupId: activeNoteGroupId, readingElement: sharedReadingHost, toolsElement: sharedToolsHost, isSplit: secondaryOpen } : null}>
    <WorkspaceDemandContext.Provider value={autoSidebar.demand}>
    <OrganizeActionsContext.Provider value={organizeActions}>
    <div
      className="memory-shell h-screen w-full"
      data-new-sidebar={newSidebarOn || undefined}
      data-side={newSidebarOn && teamSide && view.kind !== "settings" ? "team" : undefined}
      data-sidebar-layout={sidebarLayout}
      data-sidebar-auto-transition={autoSidebar.transitioning || undefined}
      data-note-workspace={isWikiWorkspaceView || undefined}
      inert={mobileSearchOpen || movingNote}
      style={{ backgroundColor: "var(--mem-bg)", color: "var(--mem-text)", "--workspace-labels-width": `${effectiveSidebar.width ?? 240}px`, "--workspace-header-tools-end": `${headerLeftInset + HEADER_TOOLS_WIDTH}px` } as CSSProperties}
    >
      {/* Header follows the width of the primary workspace. */}
      <header
        className="memory-workspace-header workspace-header-container relative flex items-center gap-3 shrink-0"
        style={{
          height: MAIN_HEADER_HEIGHT,
          paddingLeft: headerLeftInset,
          paddingRight: "var(--workspace-header-right-padding, 20px)",
          background: "transparent",
        }}
        data-tauri-drag-region
      >
        {view.kind !== "connect-agent" && (
          <SidebarToggleButton collapsed={sidebarCollapsed || (!responsiveSidebar.isNarrow && autoSidebar.compact)} onToggle={responsiveSidebar.toggle} ref={sidebarToggleRef} />
        )}
        <div className="workspace-history-navigation" role="group" aria-label={t("main.historyNavigation")}>
          <button type="button" aria-label={t("main.back")} title={t("main.back")}
            className="workspace-history-button" disabled={!canNavigateBack}
            onClick={navigateBack}><ArrowLeft size={20} aria-hidden="true" /></button>
          <button type="button" aria-label={t("main.forward")} title={t("main.forward")}
            className="workspace-history-button" disabled={!viewForward.length}
            onClick={navigateForward}><ArrowRight size={20} aria-hidden="true" /></button>
        </div>
        {view.kind === "memory" && (
          <ContextBrowser
            key={activeNavigation}
            kind="memories"
            inventoryScope="all"
            browsingPages={false}
            currentPageId={null}
            currentMemoryId={view.kind === "memory" ? (view.sourceId ?? null) : null}
            onBrowsePages={() => navigateTo({ kind: "pages" })}
            onCreatePage={() => navigateTo({ kind: "page-draft", space: null })}
            onSelectDraft={openWikiDraft}
            onSelectPage={openWikiPage}
            onSelectMemory={(sourceId) => navigateTo({ kind: "memory", sourceId })}
          />
        )}
        {(!standardSidebarMounted || !responsiveSidebar.open) && <ReviewEnvironmentBadge compact />}
        <div className="flex-1" data-tauri-drag-region />

        {isWikiWorkspaceView && groupToolsHost ? createPortal(globalActions, groupToolsHost) : globalActions}

        <div
          aria-hidden="true"
          className={`workspace-header-sidebar-backdrop ${headerSidebarBackdropClass}`}
        />

      </header>

      <SidebarResizeHandle
        key={view.kind}
        enabled={!responsiveSidebar.isNarrow && view.kind !== "connect-agent"}
        preferences={shownSidebarPreferences}
        onPreview={setSidebarPreview}
        onCommit={setSidebarPreferences}
        onHidden={() => sidebarToggleRef.current?.focus()}
      />

      {/* Sidebar + Content row */}
      <div className="memory-shell-content flex flex-1 overflow-hidden">
        {view.kind === "settings" ? (
        <SettingsSidebar
            hidden={sidebarCollapsed}
            mode={effectiveSidebar.mode}
            active={view.section ?? "general"}
            open={sidebarOpen}
            presentation={responsiveSidebar.presentation}
            onRequestClose={responsiveSidebar.close}
            onNavigateHome={navigateSettingsHome}
            noHome={noHome}
            navigationDisabled={pageSavePending}
            onOpenAbout={web || !newSidebarOn ? undefined : () => setAboutOpen(true)}
            onConnectTool={() => navigateTo({ kind: "connect-agent" })}
            ownLibrary={ownLibrary}
            onSelect={(section) => {
              navigateTo({ kind: "settings", section });
              if (responsiveSidebar.presentation === "overlay") responsiveSidebar.close();
            }}
          />
        ) : view.kind === "connect-agent" ? null : (
          <Sidebar
            activeNavigation={view.kind === "activity" ? "activity" : activeNavigation}
            scopeNoticeShown={scopeBlocked(scope) && ["home", "pages", "spaces", "space"].includes(view.kind)}
            hidden={sidebarCollapsed}
            mode={effectiveSidebar.mode}
            onEntityClick={handleEntityClick}
            onNavigateActivity={() => navigateTo({ kind: "activity", openBackground: true })}
            // Only the Activity row starts a new visit.
            onActivityRow={() => navigateTo({ kind: "activity", newVisit: true })}
            onOpenSource={(source) => {
              setSourceLibraryState((state) => ({ ...state, container: source ? { sourceId: source.id, path: source.path } : null }));
              navigateTo({ kind: "sources" });
            }}
            activityCurrent={view.kind === "activity"}
            activityNeedsYou={activityNeedsYou}
            onConnectTool={() => navigateTo({ kind: "connect-agent" })}
            onNavigateHome={noHome ? undefined : navigateHome}
            onNavigatePages={newSidebarOn ? showSidebarList : openPagesRow}
            // The old sidebar names this row Plugins; the new one names it Skills.
            onNavigateSkills={() => openDirectory(newSidebarOn ? "skills" : "plugins")}
            onNavigateRules={() => navigateSection("rules")}
            onOpenSkill={openSkillTile}
            onOpenRule={openRuleTile}
            onOpenPinnedPage={teamSide && !newSidebarOn ? undefined : (pageId) => navigateTo({ kind: "page", pageId })}
            onOpenSpace={(spaceId, spaceName) => navigateTo({ kind: "space", spaceId, spaceName })}
            onOpenTeamPage={(teamId, pageId) => navigateTo({ kind: "team-page", teamId, pageId })}
            activePageId={view.kind === "page" ? view.pageId : null}
            activeRecentTile={view.kind === "skill-tile" ? { kind: "skill", id: view.name } : view.kind === "rule-tile" ? { kind: "rule", id: view.key } : view.kind === "team-page" ? { kind: "team-page", id: recentTeamPageId(view.teamId, view.pageId) } : null}
            // The graph and topics read the whole library, so a team's side
            // leaves them out.
            onNavigateEntities={teamSide ? undefined : () => navigateTo({ kind: "entities" })}
            onNavigateGraph={teamSide ? undefined : () => navigateTo({ kind: "graph" })}
            onNavigateSpaces={navigateSpaces}
            newSidebar={newSidebarOn}
            pagesSection={newSidebarOn && !scopeBlocked(scope) ? wikiDirectory : undefined}
            isPageOpen={(pageId) => !!findPrimaryNoteTab({ kind: "page", pageId }) || !!secondaryGroupRef.current?.contains({ kind: "page", pageId })}
            switcher={web && (!newSidebarOn || teamAccess.member) ? undefined : (compact) => (
              <ScopeSwitcher
                compact={compact}
                titled={newSidebarOn}
                onSwitched={() => navigateTo({ kind: "home" })}
                onPick={newSidebarOn ? switchSide : undefined}
                onJoined={(teamKey) => { scope.setScope(teamKey); if (!newSidebarOn) navigateTo({ kind: "home" }); }}
              />
            )}
            onNavigateSettings={(section) => navigateTo({ kind: "settings", section })}
            onOpenSearch={openSearch}
            onOpenAbout={web ? undefined : () => setAboutOpen(true)}
            searchOpen={mobileSearchOpen}
            searchDisabled={pageSavePending}
            onRequestClose={responsiveSidebar.close}
            open={sidebarOpen}
            presentation={responsiveSidebar.presentation}
          />
        )}

        {/* Main content */}
        <main ref={mainContentRef} className={`flex-1 ${view.kind === "graph" || view.kind === "sources" || view.kind === "connect-agent" ? "min-w-0 overflow-hidden p-0" : isWikiWorkspaceView ? "memory-main-content memory-main-content--wiki overflow-hidden" : `memory-main-content overflow-y-auto${view.kind === "memory" || view.kind === "source-document" || view.kind === "entity" || view.kind === "thing" ? " memory-main-content--page" : ["spaces", "entities", "team"].includes(view.kind) ? " memory-main-content--collection" : ""}`}`}>
          <TabIntro tab={isMemories ? "memories" : INTRO_TABS[view.kind] ?? null} newUser={gettingStarted.newLibrary} areaRef={mainContentRef} />
          {view.kind === "import" ? (
            <ImportView
              onBack={navigateBack}
              completeLabel={view.fromFirstUse ? t("firstUse.guide.seeKnowledge") : view.fromHome ? t("setup.done.backToWiki") : undefined}
              title={view.fromHome ? t("sourceAccess.chatQuickTitle") : undefined}
              onComplete={(_source, result) => {
                if (view.fromHome) {
                  // From the getting-started checklist: back to it, where the
                  // next step hands the imported chats to the AI tool.
                  navigateBack();
                } else if (view.fromFirstUse) {
                  showView({
                    kind: "first-use",
                    showKnowledge: true,
                    batchId: result.imported > 0 ? result.batch_id : undefined,
                  });
                  updateHistory([{ kind: "home" }], []);
                } else {
                  replaceView(asLastRead({ kind: "settings", section: "memories" }));
                }
              }}
            />
          ) : view.kind === "settings" ? (
            <SettingsPage
              currentSpace={contextSpace?.spaceName}
              section={view.section ?? "general"}
              ownLibrary={ownLibrary}
              onBack={navigateBack}
              onSetupAgent={() => navigateTo({ kind: "connect-agent" })}
              onOpenConnections={() => navigateTo({ kind: "settings", section: "agents" })}
              onOpenIntelligence={() => navigateTo({ kind: "settings", section: "intelligence" })}
              onOpenActivity={() => navigateTo({ kind: "activity", openBackground: true })}
              onImport={() => navigateTo({ kind: "import" })}
              onOpenLibrary={() => navigateTo({ kind: "sources" })}
              memories={
                <div className="memory-settings">
                  {view.gone && <p role="status" className="memory-list-notice">{t("memoryDetail.gone")}</p>}
                  {!exampleWiki && <MemorySources status={memoryImport.data} sources={memorySources.data} loading={memorySources.isLoading} />}
                  <MemoryStream
                    memories={filtering ? notedMemories.data ?? [] : memories}
                    loading={(filtering && !notedMemories.data) || (!!openMemoryProject && memorySources.isPending)}
                    toolsByMemory={toolsByMemory}
                    viewSwitch={byProjectOffered ? <MemoryViewSwitch byProject={memoriesByProject} onChange={(byProject) => byProject !== memoriesByProject && showMemoryProjects(byProject)} /> : null}
                    filterLabel={projectTiles ? t("sourceAccess.aiMemoryProjectsFilter") : undefined}
                    filterControls={byProjectOffered && shownSources ? <>
                      {memoryProject && <MemoryProjectHeading project={memoryProject} topic={memoryTopic} topicsWait={memorySources.data?.topics_wait} codexRefused={memorySources.data?.codex_refused} heldFolders={memorySources.data?.held_folders} onBack={() => showMemoryProjects(true, memoryTopic ? memoryProject.project : undefined)} onOpenSettings={() => navigateTo({ kind: "settings", section: "intelligence" })} />}
                      {sourceTiles && <MemorySourceFilters sources={shownSources} filter={effectiveMemorySourceFilter} onChange={setMemorySourceFilter} />}
                    </> : null}
                    body={projectTiles && memorySources.data ? <MemoryProjectTiles sources={memorySources.data} filter={effectiveMemorySourceFilter} search={memorySearch} onClearSearch={() => setMemoryCollectionFilter("")} onOpen={(project) => showMemoryProjects(true, project)} />
                      : topicTiles && memorySources.data && memoryProject?.topics ? <MemoryTopicTiles sources={memorySources.data} filter={effectiveMemorySourceFilter} topics={memoryProject.topics} onOpen={(topic) => showMemoryProjects(true, memoryProject.project, topic)} /> : undefined}
                    selectedDomain={null}
                    sortMode={sortMode}
                    onSortChange={setSortMode}
                    stabilityFilter={stabilityFilter}
                    onStabilityFilterChange={setStabilityFilter}
                    onSelectMemory={(sid) => navigateTo({ kind: "memory", sourceId: sid })}
                    presentation="parent-list"
                    filter={memoryCollectionFilter}
                    onFilterChange={setMemoryCollectionFilter}
                  />
                  {!memorySearch && !projectTiles && !topicTiles && (memoryProject ? (effectiveFilterCount ?? 0) > memoryListLimit : !filtering && memories.length === memoryListLimit) && <p className="memory-list-notice">{t("sourceAccess.aiMemoryListLimit", { count: memoryListLimit })}</p>}
                  {memorySources.isError && !sourcesRefused && <p role="alert" className="memory-list-notice">{t("sourceAccess.aiMemoryListLoadError")} <button type="button" className="page-editor-action" onClick={() => void memorySources.refetch()}>{t("sourceAccess.retry")}</button></p>}
                  {filtering && notedMemories.isError && <p role="alert" className="memory-list-notice">{t("sourceAccess.aiMemoryListLoadError")} <button type="button" className="page-editor-action" onClick={() => void notedMemories.refetch()}>{t("sourceAccess.retry")}</button></p>}
                  {sourceTiles && memorySources.data && <MemoryLeftOut sources={memorySources.data} />}
                </div>
              }
            />
          ) : (view.kind === "pages" || view.kind === "home") ? (
            <WikiWorkspace key={exampleWiki ? "example" : "own"}
              // Home holds what is in motion; the directory of every page
              // belongs to the Wiki.
              directoryHidden={!wikiDirectoryShown}
              pagesListed={pagesInSidebar}
              tabs={noteTabStrip} onGroupFocus={focusPrimaryGroup} onGlobalToolsHost={setGroupToolsHost}
              onSharedReadingHost={setSharedReadingHost} onSharedToolsHost={setSharedToolsHost}
              secondaryOpen={secondaryOpen} onSecondaryHost={setSecondaryHost}
              inventoryMode={wikiInventoryMode}
              directoryOpenRequest={wikiDirectoryOpenRequest}
              directoryCloseRequest={wikiDirectoryCloseRequest}
              externalDirectory
              onDirectoryHost={setWorkspaceDirectoryHost}
              onInventoryModeChange={setWikiInventoryMode}
              inventoryScope={wikiInventoryScope}
              browsing
              filter={pageInventoryFilter}
              onFilterChange={setPageInventoryFilter}
              onBrowse={(scope) => navigateTo({ kind: "pages", inventoryScope: scope })}
              onCreatePage={(folderPath) => navigateTo({ kind: "page-draft", space: null, folderPath, inventoryScope: view.kind === "pages" ? view.inventoryScope : undefined })}
              onOpenDraft={openWikiDraft}
              onOpenPage={openWikiPage}
              onDeletePage={handleDirectoryNoteDeleted}
              onArchiveOpenPage={archiveOpenPage}
              onSaveOpenPages={saveOpenPages}
              onRestorePage={handlePageRestored}
            >
              {scopeBlocked(scope) ? <ScopeBlockedNotice scope={scope} /> : view.kind === "pages" ? <SectionListPage
                key={`${view.section ?? "docs"}:${view.inventoryScope ?? "all"}`}
                section={view.section ?? "docs"}
                gone={view.gone}
                directoryTab={view.directoryTab ?? "skills"}
                onDirectoryTabChange={openDirectory}
                folderPath={inventoryFolderPath(view.inventoryScope ?? "all")}
                onBrowseFolder={(path) => navigateTo(path === null ? { kind: "pages" } : { kind: "pages", inventoryScope: folderScope(path) })}
                onCreatePage={(folderPath) => navigateTo({ kind: "page-draft", space: null, folderPath, inventoryScope: view.inventoryScope })}
                onOpenDraft={openWikiDraft}
                onOpenPage={openWikiPage}
                onOpenPageId={(pageId) => navigateTo({ kind: "page", pageId })}
                onDeletePage={handleDirectoryNoteDeleted}
                onArchiveOpenPage={archiveOpenPage}
                onFindSkills={() => navigateTo({ kind: "skills" })}
                onOpenSkills={() => navigateSection("skills")}
                openChange={view.openChange}
                onChangeOpened={changeOpened}
                onOpenSkill={openSkillTile}
                onOpenRule={openRuleTile}
                onCreationFolderPathChange={setWikiCreationFolderPath}
                onOpenTeamPage={(teamId, pageId) => navigateTo({ kind: "team-page", teamId, pageId })}
                onAddSource={() => navigateTo({ kind: "sources" })}
                onOpenGraph={openGraph}
                onBrowseArchived={noHome ? () => {
                  setWikiInventoryMode("archived");
                  if (newSidebarOn) showSidebarList(); else setWikiDirectoryOpenRequest(request => request + 1);
                } : undefined}
              /> : <PagesOverview
                onNoHome={leaveHome}
                onOpenTeamPage={(teamId, pageId) => navigateTo({ kind: "team-page", teamId, pageId })}
                onBrowseArchived={() => {
                  // A browse mode for now only: the app never reopens in it.
                  setWikiInventoryMode("archived");
                  if (newSidebarOn) showSidebarList(); else setWikiDirectoryOpenRequest(request => request + 1);
                }}
                onBrowseAll={() => {
                  // The home lists only the newest pages; every page is in the
                  // Wiki, by folder.
                  setWikiInventoryMode("folders");
                  navigatePages();
                }}
                onBrowseSpaces={() => navigateTo({ kind: "spaces" })}
                onBrowseFolder={(inventoryScope) => navigateTo({ kind: "pages", inventoryScope })}
                onCreatePage={(space, folderPath) => navigateTo({ kind: "page-draft", space, folderPath })}
                onSelectDraft={openWikiDraft}
                onSelectPage={(id) => navigateTo({ kind: "page", pageId: id })}
                onSelectSpace={(spaceName) => navigateTo({ kind: "space", spaceId: null, spaceName })}
                onOpenThing={(thingId) => navigateTo({ kind: "thing", thingId })}
                onReplayNight={() => navigateTo({ kind: "graph", replay: Date.now() })}
                onConnectTool={web ? undefined : () => navigateTo({ kind: "connect-agent" })}
                onSeeExample={() => switchExampleWiki(true)}
                onImportChatsQuick={web ? undefined : () => navigateTo({ kind: "import", fromHome: true })}
                onOpenIntelligence={web ? undefined : () => navigateTo({ kind: "settings", section: "intelligence" })}
                onOpenNoteSuggestion={teamAccess.member ? undefined : (container) => {
                  setSourceLibraryState({ search: "", filter: "all", container });
                  navigateTo({ kind: "sources" });
                }}
              />}
            </WikiWorkspace>
          ) : view.kind === "entities" ? (
            <EntitiesView
              onEntityClick={handleEntityClick}
            />
          ) : view.kind === "spaces" && scopeBlocked(scope) ? (
            <ScopeBlockedNotice scope={scope} />
          ) : view.kind === "spaces" ? (
            <SpacesOverview
              createIntent={view.create}
              labels={spacesOverviewLabels}
              onCreateIntentHandled={() => replaceView({ kind: "spaces" })}
              onSelectSpace={(spaceName) => navigateTo({ kind: "space", spaceId: null, spaceName })}
              onSharedJoined={(kind, target) => navigateTo(kind === "team"
                ? { kind: "home" }
                : kind === "space"
                ? { kind: "space", spaceId: null, spaceName: target }
                : { kind: "page", pageId: target })}
              onOpenTeamPage={(teamId, pageId) => navigateTo({ kind: "team-page", teamId, pageId })}
              onSpaceDeleted={handleSpaceDeleted}
              onSpaceRenamed={handleSpaceRenamed}
            />
          ) : view.kind === "space" && scopeBlocked(scope) ? (
            <ScopeBlockedNotice scope={scope} />
          ) : view.kind === "space" ? (
            <SpaceDetail
              copy={spaceDetailCopy}
              spaceName={view.spaceName}
              onBack={leaveSpaceToParent}
              onCreatePage={(space) => navigateTo({ kind: "page-draft", space })}
              onReviewAll={() => navigateTo({ kind: "distill-review" })}
              onOpenGraph={(space) => navigateTo({ kind: "graph", focusSpace: space })}
              onSelectPage={(id) => navigateTo({ kind: "page", pageId: id })}
              onOpenMemory={(sourceId) => navigateTo({ kind: "memory", sourceId })}
              onSpaceDeleted={(spaceId) => {
                handleSpaceDeleted(spaceId);
                replaceView({ kind: "spaces" });
              }}
              onSpaceLoaded={handleSpaceLoaded}
              onSpaceRenamed={handleSpaceRenamed}
              onRegisterFlush={registerSpaceIdentityFlush}
              onOpenSettings={(section) => navigateTo({ kind: "settings", section: section ?? "general" })}
              onOpenSection={navigateSection}
              onOpenSkill={openSkillTile}
            />
          ) : view.kind === "team-page" ? (
            <TeamJoinedPage teamId={view.teamId} pageId={view.pageId} onBack={navigateBack} />
          ) : view.kind === "memory" ? (
            <MemoryDetail
              key={`${view.sourceId}:${addressRef.current === `memory:${view.sourceId}` ? addressVisit : ""}`}
              onRegisterFlush={registerMemoryFlush}
              sourceId={view.sourceId}
              onGone={addressRef.current === `memory:${view.sourceId}` ? () => {
                addressRef.current = null;
                const matches = (candidate: View) => candidate.kind === "memory" && candidate.sourceId === view.sourceId;
                updateHistory(viewHistoryRef.current.filter(candidate => !matches(candidate)), viewForwardRef.current.filter(candidate => !matches(candidate)));
                showView(asLastRead({ kind: "settings", section: "memories", gone: true }));
              } : undefined}
              onBack={navigateBack}
              onNavigateEntity={handleEntityClick}
              onNavigateMemory={(sid) => navigateTo({ kind: "memory", sourceId: sid })}
              onNavigatePage={(pageId) => navigateTo({ kind: "page", pageId })}
            />
          ) : view.kind === "connect-agent" ? (
            <SetupWizard
              embedded
              initialStep="connect"
              onComplete={navigateBack}
            />
          ) : view.kind === "thing" ? (
            <ThingDetail
              key={view.thingId}
              thingId={view.thingId}
              onBack={navigateBack}
              onOpenPage={(pageId) => navigateTo({ kind: "page", pageId })}
              onOpenThing={(thingId) => navigateTo({ kind: "thing", thingId })}
              onOpenGraph={(thingId) => navigateTo({ kind: "graph", focusThingId: thingId })}
            />
          ) : view.kind === "entity" ? (
            <EntityDetail
              key={view.entityId}
              entityId={view.entityId}
              onRegisterFlush={registerTopicFlush}
              onBack={navigateBack}
              onEntityClick={handleEntityClick}
              onMemoryClick={(sid) => navigateTo({ kind: "memory", sourceId: sid })}
              onPageClick={(pageId) => navigateTo({ kind: "page", pageId })}
            />
          ) : view.kind === "page-draft" ? (
            <WikiWorkspace key={exampleWiki ? "example" : "own"}
              tabs={noteTabStrip} onGroupFocus={focusPrimaryGroup} onGlobalToolsHost={setGroupToolsHost}
              onSharedReadingHost={setSharedReadingHost} onSharedToolsHost={setSharedToolsHost}
              secondaryOpen={secondaryOpen} onSecondaryHost={setSecondaryHost}
              inventoryMode={wikiInventoryMode}
              directoryOpenRequest={wikiDirectoryOpenRequest}
              directoryCloseRequest={wikiDirectoryCloseRequest}
              externalDirectory
              onDirectoryHost={setWorkspaceDirectoryHost}
              onInventoryModeChange={setWikiInventoryMode}
              inventoryScope={wikiInventoryScope}
              directoryHidden={!wikiDirectoryShown}
              currentPageId={view.draftId ?? null}
              currentFolderPath={view.folderPath}
              filter={pageInventoryFilter}
              onFilterChange={setPageInventoryFilter}
              onBrowse={(scope) => navigateTo({ kind: "pages", inventoryScope: scope })}
              onCreatePage={(folderPath) => navigateTo({ kind: "page-draft", space: null, folderPath, inventoryScope: view.inventoryScope })}
              onOpenDraft={openWikiDraft}
              onOpenPage={openWikiPage}
              onDeletePage={handleDirectoryNoteDeleted}
              onArchiveOpenPage={archiveOpenPage}
              onSaveOpenPages={saveOpenPages}
              onRestorePage={handlePageRestored}
            >
            <PageDraftEditor
              key={view.sessionKey ?? view.draftId ?? "new"}
              draftId={view.draftId}
              askInstead={gettingStarted.visible}
              onDraftIdentity={reportPrimaryDraftIdentity}
              onTitleChange={handleDraftTitleChange}
              onBack={() => {
                if (responsiveSidebar.presentation === "overlay" && responsiveSidebar.open) {
                  responsiveSidebar.close();
                  return;
                }
                navigateBack();
              }}
              onEscapeBeforeLeave={() => {
                if (
                  responsiveSidebar.presentation === "overlay"
                  && responsiveSidebar.open
                ) {
                  responsiveSidebar.close();
                  return true;
                }
                return false;
              }}
              onOpenExisting={(pageId) => {
                afterPageDraftFlush(() => replaceView({ kind: "page", pageId }));
              }}
              onPublished={(pageId, projectionIssue, here) => replaceView({ kind: "page", pageId, inventoryScope: view.inventoryScope, projectionIssue }, here)}
              ref={pageDraftEditorRef}
              folderPath={view.folderPath ?? (view.inventoryScope ? inventoryFolderPath(view.inventoryScope) ?? undefined : undefined)}
              space={view.space}
            />
            </WikiWorkspace>
          ) : view.kind === "page" ? (
            <WikiWorkspace key={exampleWiki ? "example" : "own"}
              tabs={noteTabStrip} onGroupFocus={focusPrimaryGroup} onGlobalToolsHost={setGroupToolsHost}
              onSharedReadingHost={setSharedReadingHost} onSharedToolsHost={setSharedToolsHost}
              secondaryOpen={secondaryOpen} onSecondaryHost={setSecondaryHost}
              inventoryMode={wikiInventoryMode}
              directoryOpenRequest={wikiDirectoryOpenRequest}
              directoryCloseRequest={wikiDirectoryCloseRequest}
              externalDirectory
              onDirectoryHost={setWorkspaceDirectoryHost}
              onInventoryModeChange={setWikiInventoryMode}
              inventoryScope={wikiInventoryScope}
              directoryHidden={!wikiDirectoryShown}
              currentPageId={view.pageId}
              filter={pageInventoryFilter}
              onFilterChange={setPageInventoryFilter}
              fullBleed
              onBrowse={(scope) => navigateTo({ kind: "pages", inventoryScope: scope })}
              onCreatePage={(folderPath) => navigateTo({ kind: "page-draft", space: null, folderPath, inventoryScope: view.inventoryScope })}
              onOpenDraft={openWikiDraft}
              onOpenPage={openWikiPage}
              onDeletePage={handleDirectoryNoteDeleted}
              onArchiveOpenPage={archiveOpenPage}
              onSaveOpenPages={saveOpenPages}
              onRestorePage={handlePageRestored}
            >
            <PageDetail
              pageId={view.pageId}
              onDeleted={handlePageDeleted}
              onOpenReview={(reviewItemId) => navigateTo({ kind: "distill-review", reviewItemId })}
              projectionIssue={view.projectionIssue}
              onProjectionResolved={() => replaceView({ ...view, projectionIssue: undefined })}
              initialSelection={pageSelectionsRef.current.get(view.pageId)}
              onSelectionChange={(selection) => pageSelectionsRef.current.set(view.pageId, selection)}
              onEditorReady={() => setReadyEditorView(view)}
              initialMode={view.mode ?? "edit"}
              onBack={navigateBackFromPageDetail}
              onRegisterFlush={registerPageFlush}
              onRegisterArchive={registerPageArchive}
              onRestored={handlePageRestored}
              onEditDirtyChange={reportPageDirty}
              onMemoryClick={(sid) => navigateTo({ kind: "memory", sourceId: sid })}
              onOpenGraph={(pageId) => navigateTo({ kind: "graph", focusPageId: pageId })}
              onPageLoaded={handlePageLoaded}
              onPageLoadFailed={handlePageLoadFailed}
              onPageClick={(id) => navigateTo({ kind: "page", pageId: id })}
              onReplacePage={replacePageInTab}
              onEntityClick={handleEntityClick}
              onSavePendingChange={reportPageSaving}
              onOpenSettings={(section) => navigateTo({ kind: "settings", section: section ?? "general" })}
              pageTour={gettingStarted.visible || exampleWiki}
            />
            </WikiWorkspace>
          ) : isTileView(view) ? (
            <WikiWorkspace key={exampleWiki ? "example" : "own"}
              tabs={noteTabStrip} onGroupFocus={focusPrimaryGroup} onGlobalToolsHost={setGroupToolsHost}
              onSharedReadingHost={setSharedReadingHost} onSharedToolsHost={setSharedToolsHost}
              secondaryOpen={secondaryOpen} onSecondaryHost={setSecondaryHost}
              inventoryMode={wikiInventoryMode}
              directoryOpenRequest={wikiDirectoryOpenRequest}
              directoryCloseRequest={wikiDirectoryCloseRequest}
              externalDirectory
              onDirectoryHost={setWorkspaceDirectoryHost}
              onInventoryModeChange={setWikiInventoryMode}
              directoryHidden={!wikiDirectoryShown}
              filter={pageInventoryFilter}
              onFilterChange={setPageInventoryFilter}
              onBrowse={(scope) => navigateTo({ kind: "pages", inventoryScope: scope })}
              onCreatePage={(folderPath) => navigateTo({ kind: "page-draft", space: null, folderPath })}
              onOpenDraft={openWikiDraft}
              onOpenPage={openWikiPage}
              onDeletePage={handleDirectoryNoteDeleted}
              onArchiveOpenPage={archiveOpenPage}
              onSaveOpenPages={saveOpenPages}
              onRestorePage={handlePageRestored}
            >
              {view.kind === "about-you" ? <AboutYouView onTitle={(title) => handleTileTitle(tileTabKey(view), title)} />
                : view.kind === "skill-tile"
                ? <SkillTabView key={`${view.name}:${addressRef.current === tileTabKey(view) ? addressVisit : ""}`} name={view.name} onGone={addressRef.current === tileTabKey(view) ? () => { addressRef.current = null; leaveTile(view, true); } : undefined} onBackToList={() => leaveTile(view)} onTitle={(title) => handleTileTitle(tileTabKey(view), title)} />
                : <RuleTabView key={`${view.key}:${addressRef.current === tileTabKey(view) ? addressVisit : ""}`} tileKey={view.key} title={view.title} onGone={addressRef.current === tileTabKey(view) ? () => { addressRef.current = null; leaveTile(view, true); } : undefined} onBackToList={() => leaveTile(view)} onTitle={(title) => handleTileTitle(tileTabKey(view), title)} onOpenTile={openRuleTile} />}
            </WikiWorkspace>
          ) : view.kind === "distill-review" ? (
            <DistillReviewPanel
              currentSpace={contextSpace?.spaceName}
              onBack={navigateBack}
              onOpenActivity={() => navigateTo({ kind: "activity", openBackground: true })}
              initialReviewItemId={view.reviewItemId}
              onPageClick={(id) => navigateTo({ kind: "page", pageId: id, mode: "read" })}
              onMemoryClick={(sid) => navigateTo({ kind: "memory", sourceId: sid })}
            />
          ) : view.kind === "first-use" ? (
            <FirstUseGuide
              onBack={() => navigatePages()}
              batchId={view.batchId}
              onImport={() => navigateTo({ kind: "import", fromFirstUse: true })}
              onOpenIntelligence={() => navigateTo({ kind: "settings", section: "intelligence" })}
              onOpenPage={(id) => {
                updateHistory([...viewHistoryRef.current, {
                  kind: "first-use",
                  showKnowledge: true,
                  batchId: view.batchId,
                }], []);
                showView({ kind: "page", pageId: id });
              }}
            />
          ) : view.kind === "activity" ? (
            <ActivityFeed
              onOpenReview={(reviewItemId) => navigateTo({ kind: "distill-review", reviewItemId })}
              onOpenPage={(pageId) => navigateTo({ kind: "page", pageId })}
              onOpenTeamPage={(teamId, pageId) => navigateTo({ kind: "team-page", teamId, pageId })}
              onOpenSkill={openSkillTile}
              onOpenRules={() => navigateSection("rules")}
              onNavigateMemory={(sid) => navigateTo({ kind: "memory", sourceId: sid })}
              onOpenIntelligence={() => navigateTo({ kind: "settings", section: "intelligence" })}
              privateActivity={privateActivity}
              spaces={scope.teamPending ? [] : teamSide ? scope.teamShown ?? [] : undefined}
              spacesLoading={scope.teamPending && !scope.teamData?.error}
              teamShares={teamSide && !scope.teamPending ? teamSide.shares : undefined}
              spacesRetry={scope.teamPending && scope.teamData?.error ? scope.teamData.retry : undefined}
              openBackground={view.openBackground ? view : undefined}
              newVisit={view.newVisit}
              lead={noHome && privateSide ? (
                <ActivityAsks
                  waitingTitle={privateActivity && activityNeedsYou ? t("activityStatus.waitingForYou") : undefined}
                  onOpenPage={(pageId) => navigateTo({ kind: "page", pageId })}
                  onReplayNight={() => navigateTo({ kind: "graph", replay: Date.now() })}
                  onConnectTool={web ? undefined : () => navigateTo({ kind: "connect-agent" })}
                  onOpenIntelligence={web ? undefined : () => navigateTo({ kind: "settings", section: "intelligence" })}
                  onOpenNoteSuggestion={(container) => {
                    setSourceLibraryState({ search: "", filter: "all", container });
                    navigateTo({ kind: "sources" });
                  }}
                />
              ) : privateSide ? <LinkedVaultKept /> : undefined}
            />
          ) : view.kind === "source-document" ? (
            <SourceDocumentPage key={JSON.stringify([view.file.source, view.file.source_id, view.file.space ?? null])} file={view.file} onReady={() => setReadySourceView(view)} onRegisterFlush={registerSourceDescriptionFlush} onOpenPage={(pageId) => navigateTo({ kind: "page", pageId })} onDeleted={navigateBack} />
          ) : view.kind === "skills" ? (
            <FindSkillsView />
          ) : view.kind === "sources" ? (
            <SourcesView
              // A suggestion's note is the person's own: Back onto a team side shows the library instead.
              libraryState={privateSide || !sourceLibraryState.container?.file ? sourceLibraryState : { ...sourceLibraryState, container: null }}
              onLibraryStateChange={setSourceLibraryState}
              onOpenDocument={(file) => navigateTo({ kind: "source-document", file })}
              onRegisterFlush={registerSourceDescriptionFlush}
              onManageSources={() => navigateTo({ kind: "settings", section: "sources" })}
            />
          ) : view.kind === "graph" ? (
            <div style={{ position: "relative", width: "100%", height: "100%" }}>
              <AtlasView
                key={view.focusPageId ?? (view.focusThingId ? `thing:${view.focusThingId}` : view.focusSpace ? `space:${view.focusSpace}` : view.replay ? `replay:${view.replay}` : "all")}
                focusPageId={view.focusPageId}
                focusSpace={view.focusSpace}
                focusThingId={view.focusThingId}
                replay={view.replay}
                onNodeClick={(target) =>
                  target.kind === "memory"
                    ? navigateTo({ kind: "memory", sourceId: target.id })
                    : target.kind === "page"
                      ? navigateTo({ kind: "page", pageId: target.id })
                      : target.kind === "thing"
                        ? navigateTo({ kind: "thing", thingId: target.id })
                        : handleEntityClick(target.id)
                }
                onOpenMindMap={(pageId) => {
                  openPageMapOnVisit(queryClient, pageId, exampleWiki);
                  navigateTo({ kind: "page", pageId });
                }}
                onBack={navigateBack}
                onOpenTopics={() => navigateTo({ kind: "entities" })}
              />
            </div>
          ) : null}
        </main>
      </div>
      {/* While the example wiki is open, one line says so and leads back. */}
      <ExampleWikiBanner onLeave={startOwn => switchExampleWiki(false, startOwn)} areaRef={mainContentRef} />

      {ownershipNotice && <div className="note-owner-notice" role="status">
        <span>{t(ownershipNotice.side === "secondary" ? "pages.groups.openInRight" : "pages.groups.openInCentral")}</span>
        <button type="button" onClick={() => {
          const notice = ownershipNotice; setOwnershipNotice(null);
          if (notice.side === "secondary") {
            if (secondaryGroupRef.current?.contains(notice.note)) void secondaryGroupRef.current.open(notice.note);
          } else if (findPrimaryNoteTab(notice.note)) { focusPrimaryGroup(); navigateTo(notice.note); }
        }}>{t("pages.groups.showNote")}</button>
        <button className="note-owner-notice-dismiss" type="button" aria-label={t("pages.groups.dismiss")} onClick={() => setOwnershipNotice(null)}><X size={16} aria-hidden="true" /></button>
      </div>}
      <SecondaryNoteGroup key={exampleWorkspaceEpoch} readingPositions={readingPositions} selections={pageSelectionsRef.current} ref={secondaryGroupRef} host={isWikiWorkspaceView ? secondaryHost : null}
        initial={exampleWorkspaceEpoch === 0 ? startRight : undefined}
        onTabStateChange={() => keepTabStateRef.current()}
        movingNote={movingNote}
        onPageDeleted={handlePageDeleted}
        onPresenceChange={setSecondaryPresence} onFocus={focusSecondaryGroup}
        onNavigationIntent={() => { groupNavigationCancelRef.current?.(); }}
        onNavigate={navigateTo} onNewPage={newSecondaryDraft} onOpenNote={next => {
          if (findPrimaryNoteTab(next)) {
            setOwnershipNotice({ side: "primary", note: next });
          }
          else void secondaryGroupRef.current?.open(next);
        }} onMove={moveToPrimary} allocateDraftSession={() => ++nextDraftSessionRef.current} />
      <div className="workspace-pane-host" ref={setWorkspacePaneHostRef} />
      {wikiDirectoryTarget && createPortal(wikiDirectory, wikiDirectoryTarget)}

      {!web && <AboutWenlanDialog open={aboutOpen} onClose={() => setAboutOpen(false)} />}
      {/* The approval dialog opens over whatever screen is showing; it never navigates. */}
      {!web && <PairingApprovalDialog currentSpace={contextSpace?.spaceName} />}
      {!web && <RemoteAccessNotifier />}
      {!web && <QuickCaptureScrim />}
      {web && <QuickCapture isOpen={webCaptureOpen} onClose={() => setWebCaptureOpen(false)} />}
      <SearchModal
        open={mobileSearchOpen}
        query={displayedSearchQuery}
        placeholder={t("main.searchPlaceholder")}
        inputRef={searchInputRef}
        returnFocusRef={searchReturnFocusRef}
        fallbackFocusRef={searchFallbackFocusRef}
        loading={!scopeBlocked(scope) && searchLoading}
        error={!scopeBlocked(scope) && searchError}
        onQueryChange={handleSearchQueryChange}
        onClose={dismissSearch}
      >
        {scopeBlocked(scope) ? <ScopeBlockedNotice scope={scope} /> : <RecentlyOpened
          query={displayedSearchQuery}
          items={recentOnSide}
          onSelect={(item) => {
            dismissSearch();
            const team = item.kind === "team-page" ? recentTeamPages.find((page) => page.id === item.id) : undefined;
            navigateTo(team ? { kind: "team-page", teamId: team.teamId, pageId: team.pageId }
              : item.kind === "page" ? { kind: "page", pageId: item.id }
              : { kind: "space", spaceId: item.id, spaceName: item.title });
          }}
        />}
        {!scopeBlocked(scope) && <SearchResults
          query={displayedSearchQuery}
          thingResults={thingResults}
          conceptResults={pageResultsOnSide}
          joinedResults={joinedResults}
          joinedUnavailable={joinedUnavailable}
          joinedLinkEnded={joinedLinkEnded ? teamName(joinedLinkEnded.team, t("team.unnamed")) : undefined}
          onRetryJoined={() => { void joinedSearch.refetch(); }}
          archivedResults={archivedResults}
          conversationHits={onTeamSide ? [] : conversationHits}
          conversationsLoading={!onTeamSide && conversationSearchLoading}
          sourceResults={sourceResults}
          entityResults={onTeamSide ? [] : entityResults}
          loading={searchLoading}
          error={searchError}
          ready={!searchLoading && !searchError}
          onOpenThing={(thingId) => { dismissSearch(); navigateTo({ kind: "thing", thingId }); }}
          onOpenResult={(result) => void openSearchResult(result)}
          onOpenPage={(pageId) => { dismissSearch(); navigateTo({ kind: "page", pageId }); }}
          onOpenTeamPage={(teamId, pageId) => { dismissSearch(); navigateTo({ kind: "team-page", teamId, pageId }); }}
          onOpenEntity={(entityId) => { dismissSearch(); handleEntityClick(entityId); }}
        />}
      </SearchModal>
      <NoteTabDragProvider onDrop={dropNoteTab} disabled={movingNote || !isWikiWorkspaceView || mobileSearchOpen} />
    </div>
    </OrganizeActionsContext.Provider>
    </WorkspaceDemandContext.Provider>
    </SharedWikiInspectorContext.Provider>
    </WorkspaceDocumentToolsHostContext.Provider>
    </WorkspacePaneHostContext.Provider>
    </WorkspaceReadingHostContext.Provider>
    </WorkspaceNavigationProvider>
    </ReferenceNavigationProvider>
    </TileListMemoryContext.Provider>
    </ScopeProvider>
  );
}
