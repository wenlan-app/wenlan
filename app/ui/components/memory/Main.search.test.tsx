// SPDX-License-Identifier: AGPL-3.0-only
import { rememberCurrentView } from "../../lib/currentView";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useEffect, useState, type ComponentProps, type ReactNode } from "react";
import { i18n } from "../../i18n";
import * as teamWeb from "../../web/team";
import { RECENT_PAGES_STORAGE_KEY } from "../../lib/recentPages";
import { RECENT_SPACES_STORAGE_KEY } from "../../lib/recentSpaces";
import type { Page, SearchResult, SharedStatus, Space } from "../../lib/tauri";
import { createPageDraft, getPage, getAiMemoryImport, getAiMemorySources, listMemoriesRich, listPagesExplicitBrowse, listShares, publishPageDraft, searchPages, sortMemoryTopics, teamJoinedLibrary, teamStatus, updatePageDraft } from "../../lib/tauri";
import { clearPendingPairingCode } from "../../lib/pairingLink";
import { setExperiment } from "../../lib/experiments";
import Main from "./Main";
import { editorViewFromTextbox, installCodeMirrorDomPolyfills, replaceDocument } from "./editor/editorTestUtils";
import { toast, Toaster } from "sonner";

const testScope = vi.hoisted(() => ({ value: null as import("./team/scope").ScopeState | null }));
vi.mock("./team/scope", async (original) => {
  const actual = await original<typeof import("./team/scope")>();
  return { ...actual, useShownScope: () => testScope.value ?? actual.useShownScope() };
});

beforeAll(() => installCodeMirrorDomPolyfills());

// Tests that mount the real draft editor run CodeMirror in jsdom. A loaded CI
// runner can take well over a second to swap a draft session, so their waits
// get a budget sized for that instead of the one-second default.
const REAL_EDITOR_WAIT = { timeout: 5_000 };
const REAL_EDITOR_TEST_TIMEOUT = 20_000;

/** The draft body is a CodeMirror editor; set its whole Markdown source. */
async function setDraftBody(value: string): Promise<void> {
  const textbox = await screen.findByRole("textbox", { name: "Content" }, REAL_EDITOR_WAIT);
  act(() => replaceDocument(editorViewFromTextbox(textbox), value));
}
import ActivityStatus from "./activity/ActivityStatus";

const addressTest = vi.hoisted(() => ({ web: false, gone: false }));
vi.mock("../../web/runtime", () => ({ isWebBuild: () => addressTest.web }));
vi.mock("./skills/TileTabView", () => ({
  SkillTabView: ({ name, onGone }: { name: string; onGone?: () => void }) => { useEffect(() => { if (addressTest.gone) onGone?.(); }, [onGone]); return <div data-testid="skill-address">{name}</div>; },
  RuleTabView: ({ tileKey, onGone }: { tileKey: string; onGone?: () => void }) => { useEffect(() => { if (addressTest.gone) onGone?.(); }, [onGone]); return <div data-testid="rule-address">{tileKey}</div>; },
}));
const eventListeners = vi.hoisted(
  () => new Map<string, (payload?: unknown) => void>(),
);
const importCompletion = vi.hoisted(() => ({ imported: 1 }));
const listSpacesMock = vi.hoisted(() => vi.fn<() => Promise<readonly Space[]>>());
const openFileMock = vi.hoisted(() => vi.fn<(url: string) => Promise<void>>());
const openSearchResultMock = vi.hoisted(() => vi.fn<(url: string) => Promise<void>>());
const draftRequestBackMock = vi.hoisted(
  () => vi.fn<(onBack: () => void) => Promise<void>>(),
);
const draftFlushMock = vi.hoisted(
  () => vi.fn<() => Promise<boolean>>(),
);
const draftIdentityMock = vi.hoisted(
  () => vi.fn<() => {
    readonly draftId: string | null;
    readonly version: number | null;
    readonly publishedPage?: Page;
    readonly projectionIssue?: { readonly expectedVersion: number };
  }>(),
);
const realDraftEditor = vi.hoisted(() => ({ enabled: false }));
const setSearchQueryMock = vi.hoisted(() => vi.fn());
const takeRemotePairingLinkMock = vi.hoisted(() => vi.fn<() => Promise<string | null>>());
const takeOpenLinkMock = vi.hoisted(() => vi.fn<() => Promise<import("../../lib/tauri").OpenLinkTarget | null>>());
const useSearchMock = vi.hoisted(() => vi.fn((): {
  query: string;
  setQuery: typeof setSearchQueryMock;
  debouncedQuery: string;
  results: SearchResult[];
  isLoading?: boolean;
  error?: unknown;
} => ({
  query: "",
  setQuery: setSearchQueryMock,
  debouncedQuery: "",
  results: [],
})));

// These walk the Home row of a library that keeps its home (UX-HOME-8).
const homeRetiredState = vi.hoisted(() => ({ retired: false, real: false }));
vi.mock("./pages/homeRetired", async original => {
  const actual = await original<typeof import("./pages/homeRetired")>();
  // `real` holds for a whole test, so the hook's order never changes within it.
  return { ...actual, useHomeRetired: (shown?: import("./team/scope").ScopeState) => (homeRetiredState.real ? actual.useHomeRetired(shown) : homeRetiredState.retired) };
});
// Only a library without a home asks what waits on Activity. Every pages view (Docs, Rules, Skills) gets the section-list stub: its reads are not this suite's subject.
const asksState = vi.hoisted(() => ({ waiting: false }));
vi.mock("./activity/ActivityAsks", () => ({ ActivityAsks: (props: { onOpenNoteSuggestion?: (location: { sourceId: string; path: string; file: string }) => void }) => (props.onOpenNoteSuggestion ? <button type="button" onClick={() => props.onOpenNoteSuggestion!({ sourceId: "vault", path: "/notes", file: "a.md" })}>suggestions can open</button> : null), useActivityNeedsYou: (enabled: boolean) => enabled && asksState.waiting }));
vi.mock("./SourcesView", () => ({ default: (props: { libraryState?: { container?: { file?: string } | null } }) => <div data-testid="sources-view" data-note={props.libraryState?.container?.file ?? ""} /> }));
vi.mock("./pages/SectionListPage", () => ({ SectionListPage: (props: { section: string; gone?: boolean; directoryTab?: string; openChange?: string | null }) => <div data-testid="section-list" data-open-change={props.openChange} data-section={props.section} data-directory-tab={props.directoryTab}>{props.gone && <p role="status">{i18n.t(props.section === "skills" ? "rulesSetup.tile.skillGone" : "rulesSetup.tile.ruleGone")}</p>}</div> }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, handler: (payload?: unknown) => void) => {
    eventListeners.set(event, handler);
    return Promise.resolve(() => eventListeners.delete(event));
  }),
}));

const reloadWindowMock = vi.hoisted(() => vi.fn());
vi.mock("../../lib/reloadWindow", () => ({ reloadWindow: reloadWindowMock }));

vi.mock("../../hooks/useSearch", () => ({
  useSearch: useSearchMock,
}));

vi.mock("../../lib/tauri", () => ({
  shouldShowWizard: vi.fn().mockResolvedValue(true),
  // "Team" in the navigation: this computer is part of no team.
  listShares: vi.fn().mockResolvedValue([]),
  teamStatus: vi.fn().mockRejectedValue(new Error("off")),
  teamMemberships: vi.fn().mockResolvedValue([]),
  teamJoinedLibrary: vi.fn().mockResolvedValue({ teams: [] }),
  listMemoriesRich: vi.fn().mockResolvedValue([]),
  agentDisplayName: (tool: string) => tool,
  getAiMemoryImport: vi.fn().mockResolvedValue(undefined),
  sortMemoryTopics: vi.fn().mockResolvedValue({ done: 0, total: 30 }),
  getAiMemorySources: vi.fn().mockResolvedValue({ tools: [], memories: {}, both: 0, held: 0, left_out: [] }),
  startAiMemoryImport: vi.fn(),
  getMemoryStats: vi.fn().mockResolvedValue({ total: 0, new_today: 0, confirmed: 0, domains: [] }),
  searchEntities: vi.fn().mockResolvedValue([]),
  searchPages: vi.fn().mockResolvedValue([]),
  listPagesExplicitBrowse: vi.fn().mockResolvedValue([]),
  searchConversations: vi.fn().mockResolvedValue([]),
  listThings: vi.fn().mockResolvedValue([]),
  // Main reads the getting-started state to decide whether the Wiki shows its directory.
  listAgents: vi.fn().mockResolvedValue([]),
  listRegisteredSources: vi.fn().mockResolvedValue([]),
  listOnboardingMilestones: vi.fn().mockResolvedValue([]),
  listSpaces: listSpacesMock,
  openFile: openFileMock,
  openSearchResult: openSearchResultMock,
  deleteFileChunks: vi.fn().mockResolvedValue(undefined),
  takeRemotePairingLink: takeRemotePairingLinkMock,
  takeOpenLink: takeOpenLinkMock,
  // Never settles, so the toolbar Activity button stays the plain navigation
  // button these routing tests click.
  getActivity: vi.fn(() => new Promise(() => {})),
  createPageDraft: vi.fn(),
  discardPageDraft: vi.fn(),
  getPage: vi.fn(),
  publishPageDraft: vi.fn(),
  updatePageDraft: vi.fn(),
}));

vi.mock("./ActivityFeed", () => ({ default: ({ lead }: { lead?: ReactNode }) => <div data-testid="activity-feed">{lead}</div> }));
// The approval dialog has its own tests; here only that Main shows it, and where.
vi.mock("./PairingApprovalDialog", async () => {
  const { usePendingPairingCode } = await import("../../lib/pairingLink");
  return { default: () => (usePendingPairingCode() ? <div role="dialog" data-testid="pairing-dialog" /> : null) };
});
vi.mock("./RemoteAccessNotifier", () => ({ default: () => <div data-testid="remote-access-notifier" /> }));
vi.mock("./IdentityDetail", () => ({ default: () => <div /> }));
vi.mock("./MemoryStream", () => ({ default: ({ toolbarActions, filterControls, viewSwitch, body, filter = "", onFilterChange, memories = [] }: { toolbarActions?: import("react").ReactNode; viewSwitch?: import("react").ReactNode; body?: import("react").ReactNode; filterControls?: import("react").ReactNode; filter?: string; onFilterChange?: (value: string) => void; memories?: unknown[] }) => <div><input aria-label="Memory search" value={filter} onChange={(event) => onFilterChange?.(event.target.value)} />{viewSwitch}{body ? body : memories.length ? <p>Memory rows</p> : <p>No memories yet.</p>}{toolbarActions}{filterControls}</div> }));
vi.mock("./AtlasView", () => ({
  default: (props: {
    onBack?: () => void;
    onNodeClick?: (target: { kind: "entity" | "memory"; id: string }) => void;
  }) => (
    <div data-testid="atlas-view">
      <button type="button" onClick={() => props.onBack?.()}>
        Atlas back
      </button>
      <button type="button" onClick={() => props.onNodeClick?.({ kind: "entity", id: "ent-1" })}>
        Atlas node
      </button>
      <button
        type="button"
        onClick={() => props.onNodeClick?.({ kind: "memory", id: "memory-1" })}
      >
        Atlas memory node
      </button>
    </div>
  ),
}));
vi.mock("./EntityDetail", () => ({ default: () => <div data-testid="entity-detail" /> }));
vi.mock("./MemorySearchResult", () => ({
  default: (props: { result: { content: string; source_id: string }; onClick?: (sourceId: string) => void }) => (
    <button type="button" onClick={() => props.onClick?.(props.result.source_id)}>
      {props.result.content}
    </button>
  ),
}));
vi.mock("./MemoryDetail", () => ({ default: ({ sourceId, onGone }: { sourceId: string; onGone?: () => void }) => { useEffect(() => { if (addressTest.gone) onGone?.(); }, [onGone]); return <div data-testid="memory-detail">{sourceId}</div>; } }));
vi.mock("./things/ThingDetail", () => ({ ThingDetail: ({ thingId }: { thingId: string }) => <div data-testid="thing-detail" data-thing-id={thingId} /> }));
vi.mock("./PageDetail", () => ({
  default: (props: {
    onBack?: () => void;
    onPageLoaded?: (page: Pick<Page, "id" | "status" | "title">) => void;
    onSavePendingChange?: (pending: boolean) => void;
    pageId: string;
  }) => (
    <div
      data-page-id={props.pageId}
      data-testid="page-detail"
    >
      <button
        onClick={() => props.onPageLoaded?.({ id: props.pageId, status: "active", title: "Visited page" })}
        type="button"
      >
        Finish loading page
      </button>
      <button onClick={() => props.onPageLoaded?.({ id: props.pageId, status: "archived", title: "Archived page" })} type="button">Finish loading archived page</button>
      <button onClick={props.onBack} type="button">Page back</button>
      <button type="button" onClick={() => props.onSavePendingChange?.(true)}>Start mocked page save</button>
      <button type="button" onClick={() => props.onSavePendingChange?.(false)}>Finish mocked page save</button>
    </div>
  ),
}));
vi.mock("./DistillReviewPanel", () => ({ default: () => <div /> }));
vi.mock("./SettingsPage", () => ({
  default: (props: { onSetupAgent?: () => void; onImport?: () => void; section?: string; onBack?: () => void; memories?: import("react").ReactNode }) => (
    <div data-testid="settings-page" data-section={props.section}>
      <button type="button" onClick={props.onSetupAgent}>Connect agent</button>
      <button type="button" onClick={props.onBack}>Settings back</button>
      <button type="button" onClick={props.onImport}>Settings import</button>
      {props.section === "memories" && <><h1>Memories</h1>{props.memories}</>}
    </div>
  ),
}));
vi.mock("../SetupWizard", () => ({ SetupWizard: () => <div data-testid="client-setup-wizard" /> }));
vi.mock("./Sidebar", () => ({
  default: (props: {
    activeNavigation?: string | null;
    hidden: boolean;
    mode: "icons" | "labels";
    open?: boolean;
    onEntityClick: (entityId: string) => void;
    onNavigateActivity?: () => void;
    activityCurrent?: boolean;
    onNavigateGraph?: () => void;
    onNavigatePages?: () => void;
    onNavigateSkills?: () => void;
    onNavigateHome?: () => void;
    onNavigateSettings?: (section: string) => void;
    onNavigateSpaces?: (create: boolean) => void;
    onCreatePage?: () => void;
    onOpenSearch?: (trigger: HTMLButtonElement) => void;
    onRequestClose?: () => void;
    searchDisabled?: boolean;
    searchOpen?: boolean;
    presentation?: string;
    newSidebar?: boolean;
    activityNeedsYou?: boolean;
    /** The new sidebar's own list of pages, which holds the New page button. */
    pagesSection?: React.ReactElement<{ onNewPage?: () => void }>;
  }) => (
    <aside
      data-needs-you={String(!!props.activityNeedsYou)}
      data-home-row={props.onNavigateHome ? "shown" : "hidden"}
      data-new-sidebar={props.newSidebar ? "on" : "off"}
      data-active={props.activeNavigation ?? "none"}
      data-collapsed={props.hidden ? "true" : "false"}
      data-mode={props.mode}
      data-open={props.open ? "true" : "false"}
      data-presentation={props.presentation ?? "desktop"}
    >
      <button
        aria-expanded={props.searchOpen ?? false}
        disabled={props.searchDisabled}
        onClick={(event) => props.onOpenSearch?.(event.currentTarget)}
        type="button"
      >
        {i18n.t("main.searchButton")}
      </button>
      <button type="button" onClick={() => props.onEntityClick("__create_profile__")}>
        Open avatar menu destination
      </button>
      <ActivityStatus onOpenActivity={props.onNavigateActivity ?? (() => {})} current={props.activityCurrent} />
      <button type="button" onClick={props.onNavigateHome}>Open home</button>
      <button type="button" onClick={() => (props.pagesSection ? props.pagesSection.props.onNewPage : props.onCreatePage)?.()}>Sidebar new page</button>
      <button type="button" onClick={props.onNavigatePages}>Open wiki</button>
      <button type="button" onClick={props.onNavigateSkills}>Open skills row</button>
      <button type="button" onClick={() => props.onNavigateSettings?.("general")}>Open settings</button>
      <button type="button" onClick={props.onNavigateGraph}>Open graph</button>
      <button type="button" onClick={() => props.onNavigateSpaces?.(false)}>Open spaces</button>
      <button type="button" onClick={() => props.onNavigateSpaces?.(true)}>Create space</button>
      {props.presentation === "overlay" && props.open && (
        <button type="button" aria-label="Close sidebar" onClick={props.onRequestClose} />
      )}
    </aside>
  ),
  SidebarToggleButton: (props: { onToggle: () => void; ref?: React.Ref<HTMLButtonElement> }) => (
    <button ref={props.ref} type="button" aria-label="Toggle sidebar" onClick={props.onToggle} />
  ),
  SidebarHeaderDivider: (props: { visible: boolean }) => (
    props.visible ? <div data-sidebar-header-divider="true" /> : null
  ),
}));
vi.mock("./navigation/ContextBrowser", () => ({
  ContextBrowser: (props: {
    currentPageId: string | null;
    onCreatePage: () => void;
    onSelectDraft: (draftId: string, space: string | null) => void;
    onSelectPage: (page: Page) => void;
  }) => (
    <div data-current-page={props.currentPageId ?? "none"} data-testid="context-browser">
      <button type="button" onClick={props.onCreatePage}>New context page</button>
      <button type="button" onClick={() => props.onSelectDraft("draft-a", null)}>Select draft A</button>
      <button type="button" onClick={() => props.onSelectDraft("draft-b", null)}>Select draft B</button>
      <button type="button" onClick={() => props.onSelectPage({ id: "page-1", status: "active", title: "Recent page" } as Page)}>Open recent page</button>
    </div>
  ),
}));
vi.mock("./pages/WikiWorkspace", () => ({
  WikiWorkspace: (props: {
    children: React.ReactNode;
    tabs?: React.ReactNode;
    currentPageId?: string | null;
    directoryHidden?: boolean;
    onCreatePage: () => void;
    onOpenDraft: (draftId: string, space: string | null) => void;
    onOpenPage: (page: Page) => void;
  }) => (
    <div data-current-page={props.currentPageId ?? "none"} data-directory-hidden={props.directoryHidden ? "true" : undefined} data-testid="wiki-workspace">
      {props.tabs}{props.children}
      <button type="button" onClick={() => props.onCreatePage()}>New context page</button>
      <button type="button" onClick={() => props.onOpenDraft("draft-a", null)}>Select draft A</button>
      <button type="button" onClick={() => props.onOpenDraft("draft-b", null)}>Select draft B</button>
      <button type="button" onClick={() => props.onOpenDraft("draft-new", null)}>Open saved draft</button>
      <button type="button" onClick={() => props.onOpenPage({ id: "page-1", status: "active", title: "Recent page" } as Page)}>Open recent page</button>
    </div>
  ),
}));
vi.mock("./pages/PagesOverview", () => ({
  PagesOverview: (props: {
    onCreatePage: (space: string | null) => void;
    onSelectDraft: (draftId: string, space: string | null) => void;
  }) => (
    <section data-testid="pages-overview">
      <button
        onClick={() => props.onCreatePage(null)}
        type="button"
      >
        Create standalone draft
      </button>
      <button
        onClick={() => props.onSelectDraft("draft-resume", "Research")}
        type="button"
      >
        Resume draft
      </button>
    </section>
  ),
}));
vi.mock("./pages/PageDraftEditor", async () => {
  const React = await import("react");
  const actual = await vi.importActual<typeof import("./pages/PageDraftEditor")>("./pages/PageDraftEditor");
  return {
    PageDraftEditor: React.forwardRef((props: {
      draftId?: string;
      onBack: () => void;
      onDraftIdentity?: (draftId: string) => void;
      onEscapeBeforeLeave?: () => boolean;
      onOpenExisting: (pageId: string) => void;
      onPublished: (pageId: string) => void;
      space: string | null;
    }, ref) => {
      if (realDraftEditor.enabled) return <actual.PageDraftEditor {...props} ref={ref as React.Ref<import("./pages/PageDraftEditor").PageDraftEditorHandle>} />;
      const requestBack = () => draftRequestBackMock(props.onBack);
      React.useImperativeHandle(ref, () => ({
        flush: async () => {
          const saved = await draftFlushMock();
          const identity = draftIdentityMock();
          if (saved && identity.draftId) props.onDraftIdentity?.(identity.draftId);
          return saved;
        },
        getIdentity: draftIdentityMock,
        requestBack,
      }));
      React.useEffect(() => {
        const handleEscape = (event: KeyboardEvent) => {
          if (event.key !== "Escape") return;
          event.preventDefault();
          event.stopPropagation();
          if (props.onEscapeBeforeLeave?.()) return;
          void requestBack();
        };
        window.addEventListener("keydown", handleEscape, true);
        return () => window.removeEventListener("keydown", handleEscape, true);
      });
      return (
        <section
          data-draft-id={props.draftId ?? "new"}
          data-space={props.space ?? "none"}
          data-testid="page-draft-editor"
        >
          <button onClick={() => void requestBack()} type="button">Draft back</button>
          <button onClick={() => props.onPublished(props.draftId ?? "draft-new")} type="button">
            Publish draft
          </button>
          <button onClick={() => props.onOpenExisting("page-existing")} type="button">
            Open existing conflict
          </button>
        </section>
      );
    }),
  };
});
vi.mock("./settings/SettingsSidebar", () => ({
  default: (props: { onSelect: (section: "general" | "memories") => void }) => <aside>
    <button type="button" onClick={() => props.onSelect("general")}>Open General</button>
    <button type="button" onClick={() => props.onSelect("memories")}>Open Memories</button>
  </aside>,
}));
vi.mock("./navigation/ReviewEnvironmentBadge", () => ({
  ReviewEnvironmentBadge: (props: { compact?: boolean }) => (
    <div data-compact={props.compact ? "true" : "false"} data-testid="review-environment-badge" />
  ),
}));
vi.mock("./SpaceDetail", () => ({
  default: (props: {
    onBack: () => void;
    onCreatePage?: (space: string) => void;
    onSpaceDeleted?: (spaceId: string) => void;
    onSpaceLoaded?: (space: Space) => void;
    onSpaceRenamed?: (space: Pick<Space, "id" | "name">) => void;
    spaceName: string;
  }) => (
    <div data-space-name={props.spaceName} data-testid="space-detail">
      <textarea aria-label="Space description" />
      <button type="button" onClick={props.onBack}>Space parent</button>
      <button type="button" onClick={() => props.onCreatePage?.(props.spaceName)}>Create Space draft</button>
      <button type="button" onClick={() => props.onSpaceLoaded?.(space("space-1", props.spaceName))}>Finish loading space</button>
      <button type="button" onClick={() => props.onSpaceRenamed?.({ id: "space-1", name: "Renamed Work" })}>Rename loaded space</button>
      <button type="button" onClick={() => props.onSpaceDeleted?.("space-1")}>Delete loaded space</button>
      <button type="button" onClick={() => {
        props.onSpaceDeleted?.("space-1");
        props.onBack();
      }}>Complete Space deletion</button>
    </div>
  ),
}));
vi.mock("./spaces", () => ({
  SpacesOverview: (props: { createIntent?: boolean; onSelectSpace: (name: string) => void }) => (
    <section data-testid="spaces-overview">
      {props.createIntent && <input aria-label="Space name" autoFocus />}
      <button type="button" onClick={() => props.onSelectSpace("Work")}>Open managed space</button>
    </section>
  ),
}));
vi.mock("./DecisionLog", () => ({ default: () => <div /> }));
vi.mock("./MemoryCard", () => ({ default: () => <div /> }));
vi.mock("./ImportView", () => ({
  ImportView: (props: {
    onComplete: (source: string, result: { batch_id: string; imported: number }) => void;
    onBack: () => void;
  }) => (
    <div data-testid="import-view">
      <button
        type="button"
        onClick={() => props.onComplete("chatgpt", {
          batch_id: "import-batch-1",
          imported: importCompletion.imported,
        })}
      >
        Finish import
      </button>
      <button type="button" onClick={props.onBack}>Cancel import</button>
    </div>
  ),
}));
vi.mock("../onboarding/FirstUseGuide", () => ({
  FirstUseGuide: (props: {
    initialView?: string;
    batchId?: string;
    onImport: () => void;
    onBack: () => void;
    onOpenPage: (id: string) => void;
  }) => (
    <section
      data-testid="first-use-guide"
      data-view={props.initialView}
      data-batch-id={props.batchId ?? "none"}
    >
      <button type="button" onClick={props.onImport}>Bring memories</button>
      <button type="button" onClick={props.onBack}>Leave first use</button>
      <button type="button" onClick={() => props.onOpenPage("library-page")}>Open knowledge result</button>
    </section>
  ),
}));

function draftPage(id: string, title: string, content: string): Page {
  return {
    id, title, content, summary: null, entity_id: null, domain: null, space: null,
    source_memory_ids: [], version: 1, status: "draft", creation_kind: "authored",
    review_status: "unconfirmed", created_at: "", last_compiled: "", last_modified: "",
  };
}

function activePage(page: Page, version = page.version + 1): Page {
  return { ...page, status: "active", version };
}

function space(id: string, name: string): Space {
  return {
    id,
    name,
    description: null,
    suggested: false,
    starred: false,
    sort_order: 0,
    memory_count: 1,
    entity_count: 0,
    created_at: 0,
    updated_at: 1,
  };
}

function stubResponsiveViewport(initialMatches: boolean) {
  let matches = initialMatches;
  const listeners = new Set<(event: { readonly matches: boolean }) => void>();
  vi.stubGlobal("matchMedia", vi.fn((query: string) => ({
    get matches() { return matches; },
    media: query,
    onchange: null,
    addEventListener: (_type: string, listener: (event: { readonly matches: boolean }) => void) => listeners.add(listener),
    removeEventListener: (_type: string, listener: (event: { readonly matches: boolean }) => void) => listeners.delete(listener),
    addListener: vi.fn(),
    removeListener: vi.fn(),
    dispatchEvent: vi.fn(),
  })));
  return {
    setMatches(next: boolean) {
      matches = next;
      for (const listener of listeners) listener({ matches: next });
    },
  };
}

function renderMain(props: ComponentProps<typeof Main> = {}) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const view = render(
    <QueryClientProvider client={queryClient}>
      <Main {...props} />
    </QueryClientProvider>,
  );
  return {
    ...view,
    queryClient,
    rerenderMain: (nextProps: ComponentProps<typeof Main> = {}) =>
      view.rerender(
        <QueryClientProvider client={queryClient}>
          <Main {...nextProps} />
        </QueryClientProvider>,
      ),
  };
}

async function openManagedSpace(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole("button", { name: "Open spaces" }));
  await user.click(screen.getByRole("button", { name: "Open managed space" }));
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((next) => {
    resolve = next;
  });
  return { promise, resolve };
}

function getSearchInput() {
  if (!screen.queryByRole("dialog")) {
    fireEvent.click(screen.getByRole("button", { name: i18n.t("main.searchButton") }));
  }
  return screen.getByPlaceholderText(i18n.t("main.searchPlaceholder"));
}

describe("Main search", () => {
  // The new sidebar is read once when the app loads: a change in another tab
  // or in Settings shows after a reload, and nothing open is pulled away.
  const changeExperimentElsewhere = () => act(() => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    window.dispatchEvent(new StorageEvent("storage", { key: "wenlan-experiment-new-sidebar", newValue: "on" }));
  });
  const changeExperimentInSettings = () => act(() => setExperiment("new-sidebar", false));
  const sidebar = () => document.querySelector("aside[data-new-sidebar]");

  it("keeps an unsaved draft and the loaded sidebar when the experiment changes in another tab and in Settings", async () => {
    addressTest.web = true;
    realDraftEditor.enabled = true;
    vi.mocked(createPageDraft).mockImplementation(async request => draftPage(request.clientDraftId, request.title, request.content));
    renderMain();
    await userEvent.click(screen.getByRole("button", { name: "New context page" }));
    const title = await screen.findByRole("textbox", { name: "Title" }, REAL_EDITOR_WAIT);
    const body = await screen.findByRole("textbox", { name: "Content" }, REAL_EDITOR_WAIT);
    fireEvent.change(title, { target: { value: "Unsaved title" } });
    act(() => replaceDocument(editorViewFromTextbox(body), "Unsaved body"));
    changeExperimentElsewhere();
    changeExperimentInSettings();
    changeExperimentElsewhere();
    expect(sidebar()).toHaveAttribute("data-new-sidebar", "off");
    expect(screen.getByRole("textbox", { name: "Title" })).toBe(title);
    expect(title).toHaveValue("Unsaved title");
    expect(editorViewFromTextbox(screen.getByRole("textbox", { name: "Content" })).state.doc.toString()).toBe("Unsaved body");
    await waitFor(() => expect(createPageDraft).toHaveBeenCalledWith(expect.objectContaining({ title: "Unsaved title", content: "Unsaved body" })), REAL_EDITOR_WAIT);
  }, REAL_EDITOR_TEST_TIMEOUT);

  it.each([
    ["a Space description being edited", "Open spaces", "Space description"],
    ["a half-made Space in All Spaces", "Create space", "Space name"],
  ])("keeps %s and the loaded sidebar when the experiment changes in another tab and in Settings", async (_case, open, field) => {
    addressTest.web = true;
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: open }));
    if (open === "Open spaces") await user.click(screen.getByRole("button", { name: "Open managed space" }));
    const input = screen.getByRole("textbox", { name: field });
    await user.type(input, "Half typed");
    changeExperimentElsewhere();
    changeExperimentInSettings();
    changeExperimentElsewhere();
    expect(sidebar()).toHaveAttribute("data-new-sidebar", "off");
    expect(screen.getByRole("textbox", { name: field })).toBe(input);
    expect(input).toHaveValue("Half typed");
  });

  it("blocks a restored Space list while scope is unknown", async () => {
    addressTest.web = true;
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    testScope.value = {
      teams: [], team: null, setScope: vi.fn(), teamSpaces: new Set(), inScope: () => false, teamWritable: [], blocked: true,
      teamData: { ready: false, error: true, retry: vi.fn(), shares: undefined },
    };
    renderMain({ initialView: { kind: "space", spaceId: null, spaceName: "Team" } });
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't load your pages.");
    expect(screen.queryByTestId("space-detail")).not.toBeInTheDocument();
  });

  it("keeps a draft restored by a reload while team data is unknown, and waits to start a new page", async () => {
    addressTest.web = true;
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    testScope.value = {
      teams: [], team: null, setScope: vi.fn(), teamSpaces: new Set(), inScope: () => false, teamWritable: [], blocked: true,
      teamData: { ready: false, error: false, retry: vi.fn(), shares: undefined },
    };
    sessionStorage.setItem("wenlan:current-view:v1", JSON.stringify({ kind: "page-draft", space: null, draftId: "restored" }));
    renderMain();
    expect(await screen.findByTestId("page-draft-editor")).toHaveAttribute("data-draft-id", "restored");
    await userEvent.click(screen.getByRole("button", { name: "New context page" }));
    expect(screen.getByTestId("page-draft-editor")).toHaveAttribute("data-draft-id", "restored");
    expect(screen.getByRole("button", { name: "New page" })).toBeDisabled();
  });

  it.each(["home", "pages"] as const)("blocks %s while the personal web scope is unknown", async (kind) => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const retry = vi.fn();
    testScope.value = {
      teams: [], team: null, setScope: vi.fn(), teamSpaces: new Set(), inScope: () => false, teamWritable: [], blocked: true,
      teamData: { ready: false, error: true, retry, shares: undefined },
    };
    renderMain({ initialView: kind === "home" ? { kind: "home" } : { kind: "pages" } });
    expect(await screen.findByText("Couldn't load your pages.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Sidebar new page" }));
    expect(screen.queryByTestId("page-draft-editor")).not.toBeInTheDocument();
    expect(screen.getByTestId("wiki-workspace")).toHaveAttribute("data-directory-hidden", "true");
    await userEvent.click(screen.getAllByRole("button", { name: "Retry" })[0]!);
    expect(retry).toHaveBeenCalledOnce();
  });

  it("shows the directory on the unblocked Pages view", () => {
    renderMain({ initialView: { kind: "pages" } });
    expect(screen.getByTestId("wiki-workspace")).not.toHaveAttribute("data-directory-hidden");
  });

  it("blocks empty and typed Search states while the personal web scope is unknown", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    testScope.value = {
      teams: [], team: null, setScope: vi.fn(), teamSpaces: new Set(), inScope: () => false, teamWritable: [], blocked: true,
      teamData: { ready: false, error: true, retry: vi.fn(), shares: undefined },
    };
    const { rerenderMain } = renderMain();
    const input = getSearchInput();
    const dialog = screen.getByRole("dialog", { name: "Search" });
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Couldn't load your pages.");
    expect(within(dialog).queryByText("Recently opened")).not.toBeInTheDocument();
    useSearchMock.mockReturnValue({
      query: "private page", setQuery: setSearchQueryMock, debouncedQuery: "private page",
      results: [{ id: "private-search", content: "Private only note", source: "local_files", source_id: "private-source", title: "private.md", url: "/private.md", chunk_index: 0, last_modified: 0, score: 1 }],
    });
    rerenderMain();
    expect(input).toHaveValue("private page");
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Couldn't load your pages.");
    expect(within(dialog).queryByText("Recently opened")).not.toBeInTheDocument();
    expect(within(dialog).queryByText("Private only note")).not.toBeInTheDocument();
  });

  it.each([
    ["activity", "activity-feed", ""],
    ["memory/m1", "memory-detail", "m1"],
    ["skill/s1", "skill-address", "s1"],
    ["rule/r1", "rule-address", "r1"],
  ])("UX-FIND-8 opens %s at load and clears the address", async (address, id, value) => {
    addressTest.web = true;
    window.history.replaceState(null, "", `#/${address}`);
    renderMain();
    expect(await screen.findByTestId(id)).toHaveTextContent(value);
    expect(window.location.hash).toBe("");
  });

  it.each(["team", "unknown", "member", "private"] as const)("UX-HOME-8 shows what waits and the dot only on a side known to be Private: %s", async (side) => {
    const member = vi.spyOn(teamWeb, "isTeamMemberMode").mockReturnValue(side === "member");
    homeRetiredState.retired = true;
    asksState.waiting = true;
    const team = { key: "hosted", hosted: true, shares: [] } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>;
    testScope.value = {
      teams: side === "team" ? [team] : [], team: side === "team" ? team : null, setScope: vi.fn(), teamSpaces: new Set(), inScope: () => true, teamWritable: [],
      teamData: { ready: side !== "unknown", error: false, retry: vi.fn(), shares: undefined },
    };
    try {
      renderMain({ initialView: { kind: "activity" } });
      expect(await screen.findByTestId("activity-feed")).toBeInTheDocument();
      expect(screen.queryByText("suggestions can open") !== null).toBe(side === "private");
      expect(document.querySelector("[data-needs-you]")).toHaveAttribute("data-needs-you", String(side === "private"));
    } finally {
      homeRetiredState.retired = false;
      asksState.waiting = false;
      member.mockRestore();
    }
  });

  it("UX-HOME-8 keeps the Home row on a team side, whatever the size of the person's own library", async () => {
    // Last start had no Home, and this start's library is still being listed.
    homeRetiredState.real = true;
    localStorage.setItem("wenlan-home-retired", "1");
    vi.mocked(listPagesExplicitBrowse).mockReturnValue(new Promise(() => {}));
    const team = { key: "hosted", hosted: true, shares: [] } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>;
    testScope.value = {
      teams: [team], team, setScope: vi.fn(), teamSpaces: new Set(), inScope: () => true, teamWritable: [],
      teamData: { ready: true, error: false, retry: vi.fn(), shares: undefined },
    };
    try {
      renderMain({ initialView: { kind: "activity" } });
      expect(await screen.findByTestId("activity-feed")).toBeInTheDocument();
      expect(document.querySelector("[data-home-row]")).toHaveAttribute("data-home-row", "shown");
    } finally {
      homeRetiredState.real = false;
      vi.mocked(listPagesExplicitBrowse).mockResolvedValue([]);
    }
  });

  it("does not show a note suggestion after Back onto a team side", async () => {
    homeRetiredState.retired = true;
    const side = (team: NonNullable<import("./team/scope").ScopeState["team"]> | null) => ({
      teams: team ? [team] : [], team, setScope: vi.fn(), teamSpaces: new Set<string>(), inScope: () => true, teamWritable: [],
      teamData: { ready: true, error: false, retry: vi.fn(), shares: undefined },
    });
    testScope.value = side(null);
    try {
      const user = userEvent.setup();
      renderMain({ initialView: { kind: "activity" } });
      await user.click(await screen.findByRole("button", { name: "suggestions can open" }));
      expect(await screen.findByTestId("sources-view")).toHaveAttribute("data-note", "a.md");

      testScope.value = side({ key: "hosted", hosted: true, shares: [] } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>);
      await user.click(screen.getByRole("button", { name: "Open spaces" }));
      await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));

      expect(await screen.findByTestId("sources-view")).toHaveAttribute("data-note", "");
    } finally {
      homeRetiredState.retired = false;
    }
  });

  it("UX-HOME-8 lets Activity open a note suggestion in the web build too", async () => {
    addressTest.web = true;
    homeRetiredState.retired = true;
    vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] });
    window.history.replaceState(null, "", "#/activity");
    try {
      renderMain();
      expect(await screen.findByText("suggestions can open")).toBeInTheDocument();
    } finally {
      homeRetiredState.retired = false;
    }
  });

  it("UX-FIND-8 switches on hashchange and clears the address", async () => {
    addressTest.web = true;
    renderMain();
    act(() => { window.history.replaceState(null, "", "#/memory/m1"); window.dispatchEvent(new HashChangeEvent("hashchange")); });
    expect(await screen.findByTestId("memory-detail")).toHaveTextContent("m1");
    expect(window.location.hash).toBe("");
  });

  it("UX-CHAT-25 a link to a waiting rule change opens Rules at that change", async () => {
    addressTest.web = true;
    window.history.replaceState(null, "", "#/rule-change/ab12");
    renderMain();
    const list = await screen.findByTestId("section-list");
    expect(list).toHaveAttribute("data-section", "rules");
    await waitFor(() => expect(list).toHaveAttribute("data-open-change", "ab12"));
    expect(window.location.hash).toBe("");
  });

  it.each([
    ["skill/missing", "rulesSetup.tile.skillGone"],
    ["rule/missing", "rulesSetup.tile.ruleGone"],
    ["memory/missing", "memoryDetail.gone"],
  ] as const)("UX-FIND-8 returns a missing %s to its list", async (address, key) => {
    addressTest.web = true;
    addressTest.gone = true;
    window.history.replaceState(null, "", `#/${address}`);
    renderMain();
    expect(await screen.findByText(i18n.t(key))).toBeInTheDocument();
    if (address === "memory/missing") expect(screen.getByLabelText("Memory search")).toBeInTheDocument();
  });

  beforeEach(async () => {
    addressTest.web = false;
    addressTest.gone = false;
    window.history.replaceState(null, "", window.location.pathname);
    realDraftEditor.enabled = false;
    vi.mocked(createPageDraft).mockReset();
    vi.mocked(getPage).mockReset();
    vi.mocked(publishPageDraft).mockReset();
    vi.mocked(updatePageDraft).mockReset();
    vi.mocked(getAiMemoryImport).mockReset().mockResolvedValue(undefined as never);
    vi.mocked(getAiMemorySources).mockReset().mockResolvedValue({ tools: [], memories: {}, both: 0, held: 0, left_out: [] });
    eventListeners.clear();
    importCompletion.imported = 1;
    listSpacesMock.mockReset();
    listSpacesMock.mockResolvedValue([]);
    openFileMock.mockReset();
    openFileMock.mockResolvedValue(undefined);
    openSearchResultMock.mockReset();
    openSearchResultMock.mockResolvedValue(undefined);
    setSearchQueryMock.mockReset();
    vi.mocked(searchPages).mockReset();
    vi.mocked(searchPages).mockResolvedValue([]);
    vi.mocked(listShares).mockReset().mockResolvedValue([]);
    vi.mocked(teamStatus).mockReset().mockRejectedValue(new Error("off"));
    vi.mocked(teamJoinedLibrary).mockReset().mockResolvedValue({ teams: [] });
    takeRemotePairingLinkMock.mockReset();
    takeRemotePairingLinkMock.mockResolvedValue(null);
    takeOpenLinkMock.mockReset();
    takeOpenLinkMock.mockResolvedValue(null);
    clearPendingPairingCode();
    draftRequestBackMock.mockReset();
    draftRequestBackMock.mockImplementation(async (onBack) => onBack());
    draftFlushMock.mockReset();
    draftFlushMock.mockResolvedValue(true);
    draftIdentityMock.mockReset();
    draftIdentityMock.mockReturnValue({ draftId: "draft-new", version: 1 });
    useSearchMock.mockReset();
    useSearchMock.mockReturnValue({ query: "", setQuery: setSearchQueryMock, debouncedQuery: "", results: [] });
    localStorage.clear();
    // Most of these walk the old sidebar; a test of the new one turns it on.
    localStorage.setItem("wenlan-experiment-new-sidebar", "off");
    testScope.value = null;
    vi.unstubAllGlobals();
    await i18n.changeLanguage("en");
  });

  it("UX-MEM-10 asks for every filtered list across all memories", async () => {
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [{ tool: "codex", memories: 3 }], ready: true, import: { at: 1, last_at: 1, counts: {} as never, by_tool: [], brought_in: [{ tool: "codex", memories: 3 }], stopped: [] } });
    vi.mocked(getAiMemorySources).mockResolvedValue({ tools: [{ tool: "codex", tool_name: "Codex", folder: "/notes", only: 3 }], memories: { one: ["codex"] }, both: 2, held: 1, left_out: [] });
    vi.mocked(listMemoriesRich).mockClear();
    renderMain({ initialView: { kind: "settings", section: "memories" } });
    await screen.findByRole("button", { name: "From more than one tool (2)" });
    for (const [label, count, held, noted] of [["From more than one tool (2)", 2, false, "several"], ["Only from Codex (3)", 3, false, { only: "codex" }], ["On hold (1)", 1, true, undefined]] as const) {
      fireEvent.click(screen.getByRole("button", { name: label }));
      await waitFor(() => expect(listMemoriesRich).toHaveBeenCalledWith(undefined, undefined, undefined, count, held, noted));
    }
  });

  it("UX-MEM-10 returns to All when a source count drops to zero without blanking the list", async () => {
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [{ tool: "codex", memories: 3 }], ready: true, import: { at: 1, last_at: 1, counts: {} as never, by_tool: [], brought_in: [{ tool: "codex", memories: 3 }], stopped: [] } });
    vi.mocked(getAiMemorySources).mockResolvedValue({ tools: [{ tool: "codex", tool_name: "Codex", folder: "/notes", only: 3 }], memories: { one: ["codex"] }, both: 2, held: 0, left_out: [] });
    vi.mocked(listMemoriesRich).mockResolvedValue([{ source_id: "one" }] as never);
    const { queryClient } = renderMain({ initialView: { kind: "settings", section: "memories" } });
    fireEvent.click(await screen.findByRole("button", { name: "From more than one tool (2)" }));
    vi.mocked(getAiMemorySources).mockResolvedValue({ tools: [{ tool: "codex", tool_name: "Codex", folder: "/notes", only: 3 }], memories: { one: ["codex"] }, both: 0, held: 0, left_out: [] });
    await queryClient.invalidateQueries({ queryKey: ["memories", "sources"] });
    await waitFor(() => expect(screen.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true"));
    expect(screen.getByText("Memory rows")).toBeInTheDocument();
    expect(screen.queryByText("No memories yet.")).not.toBeInTheDocument();
  });

  it("UX-MEM-11 opens a project with its own counts and keeps the tool filter in it", async () => {
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [{ tool: "codex", memories: 3 }], ready: true, import: { at: 1, last_at: 1, counts: {} as never, by_tool: [], brought_in: [{ tool: "codex", memories: 3 }], stopped: [] } });
    const project = (named: string, count: number, only: number) => ({ project: { named }, count, held: 0, both: count - only, only: { codex: only }, tools: ["codex"], newest: [] });
    vi.mocked(getAiMemorySources).mockResolvedValue({ tools: [{ tool: "codex", tool_name: "Codex", folder: "/notes", only: 304 }], memories: {}, both: 2, held: 0, left_out: [], projects: [project("shop", 302, 300), project("garden", 4, 4)] });
    vi.mocked(listMemoriesRich).mockClear();
    const { queryClient } = renderMain({ initialView: { kind: "settings", section: "memories" } });
    fireEvent.click(await screen.findByRole("button", { name: "By project" }));
    fireEvent.change(screen.getByLabelText("Memory search"), { target: { value: "sho" } });
    expect(screen.queryByRole("button", { name: /^garden/ })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /^shop/ }));
    // Its newest 200; all of them once something is typed.
    await waitFor(() => expect(listMemoriesRich).toHaveBeenCalledWith(undefined, undefined, undefined, 200, false, undefined, { named: "shop" }));
    expect(screen.getByLabelText("Memory search")).toHaveValue("");
    // Back goes up to the projects, not out of Memories, and Forward into the project again.
    fireEvent.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByRole("button", { name: /^garden/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(await screen.findByRole("heading", { name: "shop" })).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Memory search"), { target: { value: "old" } });
    await waitFor(() => expect(listMemoriesRich).toHaveBeenCalledWith(undefined, undefined, undefined, 302, false, undefined, { named: "shop" }));
    fireEvent.click(screen.getByRole("button", { name: "From more than one tool (2)" }));
    await waitFor(() => expect(listMemoriesRich).toHaveBeenCalledWith(undefined, undefined, undefined, 2, false, "several", { named: "shop" }));
    // Back at the projects, the filter counts in each of them.
    fireEvent.click(screen.getByRole("button", { name: "All projects" }));
    expect(screen.getByRole("button", { name: /^shop\s*2 memories/ })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^garden/ })).not.toBeInTheDocument();
    // With import off, every memory still has a project; only the tool filters go.
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [], ready: true, import: null });
    await queryClient.invalidateQueries({ queryKey: ["aiMemoryImport"] });
    await waitFor(() => expect(screen.queryByRole("button", { name: "All" })).not.toBeInTheDocument());
    expect(screen.getByRole("button", { name: "By project" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: /^garden\s*4 memories/ }));
    await waitFor(() => expect(listMemoriesRich).toHaveBeenCalledWith(undefined, undefined, undefined, 4, false, undefined, { named: "garden" }));
  });

  it("UX-MEM-12 topics come by themselves, and one opens", async () => {
    vi.mocked(getAiMemoryImport).mockResolvedValue({ found: [{ tool: "codex", memories: 3 }], ready: true, import: { at: 1, last_at: 1, counts: {} as never, by_tool: [], brought_in: [{ tool: "codex", memories: 3 }], stopped: [] } });
    const group = (count: number, only: number, line?: string) => ({ count, held: 0, both: count - only, only: { codex: only }, newest: line ? [{ source_id: line, line, held: false }] : [] });
    const sources = (shop: object, more: object = {}) => ({ ...more, tools: [{ tool: "codex", tool_name: "Codex", folder: "/notes", only: 24 }], memories: {}, both: 6, held: 0, left_out: [], projects: [{ project: { named: "shop" }, tools: ["codex"], ...group(30, 24), ...shop }, { project: { named: "garden" }, tools: [], ...group(19, 19) }] });
    const show = async (shop: object, more?: object) => {
      vi.mocked(getAiMemorySources).mockResolvedValue(sources(shop, more));
      await queryClient.invalidateQueries({ queryKey: ["memories", "sources"] });
    };
    vi.mocked(getAiMemorySources).mockResolvedValue(sources({}));
    vi.mocked(listMemoriesRich).mockClear();
    const { queryClient } = renderMain({ initialView: { kind: "settings", section: "memories" } });
    fireEvent.click(await screen.findByRole("button", { name: "By project" }));
    expect(screen.queryByText(/may be wrong or out of date/)).not.toBeInTheDocument();
    // Folders that did not answer in time: some names may be wrong, and the line says so.
    await show({}, { folders_unread: true });
    expect(await screen.findByText(/some project names may be wrong or out of date/)).toBeInTheDocument();
    // A folder the system holds back is named, with what helps.
    await show({}, { held_folders: ["Documents"] });
    expect(await screen.findByText(/no answer from Documents.*look for a window/)).toBeInTheDocument();
    expect(screen.queryByText(/may be wrong or out of date/)).not.toBeInTheDocument();
    await show({});
    await waitFor(() => expect(screen.queryByText(/no answer from/)).not.toBeInTheDocument());
    // Too few memories for topics.
    fireEvent.click(screen.getByRole("button", { name: /^garden/ }));
    expect(screen.queryByText(/Topics are on their way/)).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "All projects" }));
    fireEvent.click(screen.getByRole("button", { name: /^shop/ }));
    expect(screen.getByText(/Topics are on their way/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Sort into topics" })).not.toBeInTheDocument();
    await show({ sort: { done: 0, total: 30, problem: "no_answer" } });
    expect(await screen.findByText(/Nothing was changed\. Wenlan will try again by itself/)).toBeInTheDocument();
    await show({ sort: { done: 0, total: 30, problem: "no_answer" } }, { topics_wait: "no_model", codex_refused: true });
    expect(await screen.findByRole("button", { name: "Open Settings" })).toBeInTheDocument();
    // It names what works: Claude Code or Anthropic, not any AI tool.
    expect(screen.getByRole("status")).toHaveTextContent(/^To sort into topics, add or update Claude Code, or choose Anthropic as the synthesis model in Settings\. Codex is installed, but Wenlan couldn’t make sure/);
    expect(screen.queryByRole("button", { name: "Sort into topics" })).not.toBeInTheDocument();
    // On demand nothing starts by itself, so the person can.
    await show({}, { topics_wait: "on_demand" });
    expect(await screen.findByText(/do not come by themselves/)).toBeInTheDocument();
    vi.mocked(getAiMemorySources).mockResolvedValue(sources({ sort: { done: 10, total: 30 } }));
    fireEvent.click(screen.getByRole("button", { name: "Sort into topics" }));
    expect(await screen.findByText(/10 of 30 memories sorted/)).toBeInTheDocument();
    expect(sortMemoryTopics).toHaveBeenCalledWith({ named: "shop" });
    // "Not filed yet" stays last, whatever its size.
    await show({ topics: [{ topic: { named: "Tills" }, ...group(8, 8, "Till two sticks") }, { topic: { named: "Opening hours" }, ...group(2, 2) }, { topic: "not_filed_yet", ...group(20, 14) }] });
    const tiles = () => screen.getAllByRole("listitem").map((item) => item.textContent);
    await waitFor(() => expect(tiles()).toEqual(["Tills8 memoriesTill two sticks", "Opening hours2 memories", "Not filed yet20 memories"]));
    fireEvent.click(screen.getByRole("button", { name: /^Tills/ }));
    await waitFor(() => expect(listMemoriesRich).toHaveBeenCalledWith(undefined, undefined, undefined, 8, false, undefined, { named: "shop" }, { named: "Tills" }));
    expect(screen.queryByRole("button", { name: "All projects" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "All topics in shop" }));
    fireEvent.click(screen.getByRole("button", { name: "From more than one tool (6)" }));
    expect(tiles()).toEqual(["Not filed yet6 memories"]);
    // Sorting again asks first.
    vi.mocked(sortMemoryTopics).mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Sort again" }));
    const ask = await screen.findByRole("alertdialog");
    expect(sortMemoryTopics).not.toHaveBeenCalled();
    fireEvent.click(within(ask).getByRole("button", { name: "Sort again" }));
    await waitFor(() => expect(sortMemoryTopics).toHaveBeenCalledTimes(1));
    // Refused for a folder the system holds back: "Try again" would not help.
    await show({ topics: [{ topic: { named: "Tills" }, ...group(30, 24) }] }, { held_folders: ["Documents"] });
    const refuse = async (reason: string) => {
      vi.mocked(sortMemoryTopics).mockRejectedValueOnce(new Error(reason));
      fireEvent.click(await screen.findByRole("button", { name: "Sort again" }));
      fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Sort again" }));
    };
    // Another reason is not the folder's.
    await refuse("This project has 15 memories; topics need at least 20");
    expect(await screen.findByText("Sorting did not start. Try again.")).toBeInTheDocument();
    await refuse('{"error":"Wenlan got no answer from Documents, so nothing was sorted."}');
    expect(await screen.findByText(/no answer from Documents, so nothing was sorted/)).toBeInTheDocument();
    expect(screen.queryByText(/Try again/)).not.toBeInTheDocument();
  });

  it("UX-MEM-10 searches all memories instead of the newest 200", async () => {
    vi.mocked(listMemoriesRich).mockClear().mockResolvedValue([{ source_id: "older" }] as never);
    renderMain({ initialView: { kind: "settings", section: "memories" } });
    fireEvent.change(screen.getByLabelText("Memory search"), { target: { value: "older" } });
    await waitFor(() => expect(listMemoriesRich).toHaveBeenCalledWith(undefined, undefined, undefined, Number.MAX_SAFE_INTEGER));
  });

  it("shows returned page excerpts and opens the same page from search", async () => {
    vi.mocked(searchPages).mockResolvedValue([{
      id: "page-recovery", title: "Recovery", domain: "Wenlan", summary: null,
      content: `${"Introduction. ".repeat(30)}Rollback preserves the original source.`,
    } as Page]);
    useSearchMock.mockImplementation(() => {
      const [query, setQuery] = useState("rollback");
      setSearchQueryMock.mockImplementation(setQuery);
      return { query, setQuery: setSearchQueryMock, debouncedQuery: query, results: [] };
    });
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: i18n.t("main.searchButton") }));
    const row = await screen.findByRole("button", { name: /Recovery.*Rollback preserves the original source/ });
    expect(searchPages).toHaveBeenCalledWith("rollback", 5);
    await user.click(row);
    expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", "page-recovery");
  });

  it("opens the first page result when Enter is pressed in search", async () => {
    vi.mocked(searchPages).mockResolvedValue([{
      id: "page-recovery", title: "Recovery", domain: "Wenlan", summary: null,
      content: `${"Introduction. ".repeat(30)}Rollback preserves the original source.`,
    } as Page]);
    useSearchMock.mockImplementation(() => {
      const [query, setQuery] = useState("rollback");
      setSearchQueryMock.mockImplementation(setQuery);
      return { query, setQuery: setSearchQueryMock, debouncedQuery: query, results: [] };
    });
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: i18n.t("main.searchButton") }));
    const input = await screen.findByRole("textbox", { name: i18n.t("main.searchButton") });
    const opened = () => screen.queryByTestId("page-detail")?.getAttribute("data-page-id") === "page-recovery";
    // An empty box: Enter does nothing.
    await user.clear(input);
    await user.keyboard("{Enter}");
    expect(opened()).toBe(false);
    await user.type(input, "rollback");
    await screen.findByRole("button", { name: /Recovery.*Rollback preserves the original source/ });
    // Enter that confirms an input-method candidate is not a search Enter.
    fireEvent.keyDown(input, { key: "Enter", keyCode: 229, isComposing: true });
    expect(opened()).toBe(false);
    await user.keyboard("{Enter}");
    expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", "page-recovery");
  });

  it.each([[false, true], [true, false]])("Enter pressed while searching opens the top result once it is there, unless more is typed (typed: %s)", async (typed, opens) => {
    let answer = (_: Page[]) => {};
    vi.mocked(searchPages).mockImplementation((query) => query === "rollback"
      ? new Promise((resolve) => { answer = resolve; }) : Promise.resolve([]));
    useSearchMock.mockImplementation(() => {
      const [query, setQuery] = useState("rollback");
      setSearchQueryMock.mockImplementation(setQuery);
      return { query, setQuery: setSearchQueryMock, debouncedQuery: query, results: [] };
    });
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: i18n.t("main.searchButton") }));
    const input = await screen.findByRole("textbox", { name: i18n.t("main.searchButton") });
    await user.click(input);
    await user.keyboard("{Enter}");
    if (typed) { await user.type(input, "x"); await user.type(input, "{Backspace}"); }
    await act(async () => answer([{ id: "page-recovery", title: "Recovery", domain: "Wenlan", summary: null, content: "Rollback preserves it." } as Page]));
    if (opens) await waitFor(() => expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", "page-recovery"));
    else {
      await screen.findByRole("button", { name: /Recovery/ });
      expect(screen.queryByTestId("page-detail")).toBeNull();
    }
  });

  it("keeps the Wiki directory inside the workspace instead of the header", () => {
    renderMain();
    expect(screen.getByTestId("wiki-workspace")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Pages and folders" })).not.toBeInTheDocument();
  });

  it("traverses Wiki, Spaces, and Page in both directions without resetting root history", async () => {
    const user = userEvent.setup();
    renderMain();
    const back = () => screen.getByRole("button", { name: i18n.t("main.back") });
    const forward = () => screen.getByRole("button", { name: i18n.t("main.forward") });
    expect(back()).toBeDisabled();
    expect(forward()).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Open home" }));
    expect(back()).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Open spaces" }));
    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Open recent page" }));
    expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", "page-1");
    expect(screen.getByRole("main")).toHaveClass("memory-main-content--wiki");
    await user.click(back());
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    await user.click(back());
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
    await user.click(back());
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    expect(back()).toBeDisabled();
    await user.click(forward());
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
    await user.click(forward());
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    await user.click(forward());
    expect(screen.getByTestId("page-detail")).toBeVisible();
    expect(forward()).toBeDisabled();
  });

  it("keeps Activity and Spaces in the shared history across sidebar roots", async () => {
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Activity" }));
    await user.click(screen.getByTestId("activity-summary-open"));
    expect(screen.getByTestId("activity-feed")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Open spaces" }));
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByTestId("activity-feed")).toBeVisible();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    expect(screen.getByRole("button", { name: i18n.t("main.back") })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(screen.getByTestId("activity-feed")).toBeVisible();
    await user.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
  });

  it("uses Spaces as the initial Space fallback and records both exits for Forward", async () => {
    const user = userEvent.setup();
    renderMain({ initialView: { kind: "space", spaceId: "space-1", spaceName: "Work" } });
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    await user.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
    await user.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(screen.getByTestId("space-detail")).toHaveAttribute("data-space-name", "Work");
  });

  it("clears Forward when a new sidebar destination branches from Back", async () => {
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Open spaces" }));
    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Open recent page" }));
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeEnabled();
    await user.click(screen.getByRole("button", { name: "Open graph" }));
    expect(screen.getByTestId("atlas-view")).toBeVisible();
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
  });

  it("uses the external detail exit only after local history is exhausted", async () => {
    const user = userEvent.setup();
    const onBackFromDetail = vi.fn();
    renderMain({ initialMemoryId: "memory-1", onBackFromDetail });
    await user.click(screen.getByRole("button", { name: "Open spaces" }));
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByTestId("memory-detail")).toBeVisible();
    expect(onBackFromDetail).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(onBackFromDetail).toHaveBeenCalledOnce();
  });

  it("reloads on Cmd+R only after the open draft has saved", async () => {
    const user = userEvent.setup();
    const flush = deferred<boolean>();
    draftFlushMock.mockReturnValue(flush.promise);
    reloadWindowMock.mockReset();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    fireEvent.keyDown(window, { key: "r", metaKey: true });
    expect(reloadWindowMock).not.toHaveBeenCalled();
    await act(async () => flush.resolve(true));
    expect(reloadWindowMock).toHaveBeenCalledOnce();
  });

  it("keeps global Back in a draft until it saves and restores the saved identity with Forward", async () => {
    const user = userEvent.setup();
    const flush = deferred<boolean>();
    draftFlushMock.mockReturnValue(flush.promise);
    renderMain();
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByTestId("page-draft-editor")).toHaveAttribute("data-draft-id", "new");
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
    await act(async () => flush.resolve(true));
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    await user.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(screen.getByTestId("page-draft-editor")).toHaveAttribute("data-draft-id", "draft-new");
  });

  it("clears Forward when an external memory replaces the current route", async () => {
    const user = userEvent.setup();
    const view = renderMain();
    await user.click(screen.getByRole("button", { name: "Open spaces" }));
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    view.rerenderMain({ initialMemoryId: "memory-1" });
    expect(await screen.findByTestId("memory-detail")).toBeVisible();
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
  });

  it("dismisses the search results and mobile overlay when Back or Forward commits", async () => {
    useSearchMock.mockImplementation(() => {
      const [query, setLocalQuery] = useState("");
      return { query, debouncedQuery: query, results: [], setQuery: setLocalQuery as typeof setSearchQueryMock };
    });
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Open spaces" }));
    const search = getSearchInput();
    await user.click(screen.getByRole("button", { name: "Search" }));
    await user.type(search, "architecture");
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.queryByRole("dialog", { name: "Search" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Search" })).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Search" }));
    await user.type(getSearchInput(), "new query");
    await user.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(screen.queryByRole("dialog", { name: "Search" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Search" })).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
  });

  it("dismisses search on a same-destination sidebar intent without pushing history", async () => {
    useSearchMock.mockImplementation(() => {
      const [query, setLocalQuery] = useState("");
      return { query, debouncedQuery: query, results: [], setQuery: setLocalQuery as typeof setSearchQueryMock };
    });
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Search" }));
    const search = getSearchInput();
    await user.type(search, "architecture");
    await user.click(screen.getByRole("button", { name: "Open home" }));
    expect(screen.queryByRole("dialog", { name: "Search" })).not.toBeInTheDocument();
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    expect(screen.getByRole("button", { name: "Search" })).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByRole("button", { name: i18n.t("main.back") })).toBeDisabled();
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
  });

  it("UX-HOME-8: a refresh keeps the project open in Memories, and Back still goes up to the projects", async () => {
    const project = (named: string) => ({ project: { named }, count: 4, held: 0, both: 0, only: {}, tools: [], newest: [] });
    vi.mocked(getAiMemorySources).mockResolvedValue({ tools: [], memories: {}, both: 0, held: 0, left_out: [], projects: [project("shop"), project("garden")] });
    const first = renderMain({ initialView: { kind: "settings", section: "memories" } });
    fireEvent.click(await screen.findByRole("button", { name: "By project" }));
    fireEvent.click(screen.getByRole("button", { name: /^shop/ }));
    expect(await screen.findByRole("heading", { name: "shop" })).toBeInTheDocument();
    first.unmount();
    renderMain();
    expect(await screen.findByRole("heading", { name: "shop" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(await screen.findByRole("button", { name: /^garden/ })).toBeInTheDocument();
  });

  it("UX-HOME-8: Memories left and opened again by project is still by project for Back after a refresh, and All memories shows all", async () => {
    const project = (named: string) => ({ project: { named }, count: 4, held: 0, both: 0, only: {}, tools: [], newest: [] });
    vi.mocked(getAiMemorySources).mockResolvedValue({ tools: [], memories: {}, both: 0, held: 0, left_out: [], projects: [project("shop"), project("garden")] });
    const first = renderMain({ initialView: { kind: "settings", section: "memories" } });
    fireEvent.click(await screen.findByRole("button", { name: "By project" }));
    fireEvent.click(screen.getByRole("button", { name: "Open General" }));
    fireEvent.click(screen.getByRole("button", { name: "Open Memories" }));
    fireEvent.click(await screen.findByRole("button", { name: /^shop/ }));
    expect(await screen.findByRole("heading", { name: "shop" })).toBeInTheDocument();
    first.unmount();
    renderMain();
    fireEvent.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    fireEvent.click(await screen.findByRole("button", { name: /^shop/ }));
    fireEvent.click(await screen.findByRole("button", { name: "All memories" }));
    expect(screen.getByRole("button", { name: "All memories" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByRole("button", { name: /^garden/ })).toBeNull();
    expect(screen.queryByRole("heading", { name: "shop" })).toBeNull();
  });

  it("UX-HOME-8: a link to a page wins over the screen a refresh would reopen", () => {
    sessionStorage.setItem("wenlan:current-view:v1", JSON.stringify({ kind: "pages", section: "rules" }));
    renderMain({ initialPageId: "page-1" });
    expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", "page-1");
  });

  it("keeps the search overlay on a same-Page intent until its pending save ends", async () => {
    const user = userEvent.setup();
    renderMain({ initialPageId: "page-1" });
    const searchAction = screen.getByRole("button", { name: "Search" });
    await user.click(searchAction);
    await user.click(screen.getByRole("button", { name: "Start mocked page save" }));
    await user.click(screen.getByRole("button", { name: "Open recent page" }));
    expect(searchAction).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", "page-1");
    await user.click(screen.getByRole("button", { name: "Finish mocked page save" }));
    await user.click(screen.getByRole("button", { name: "Open recent page" }));
    expect(searchAction).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
  });

  it("retains a draft's pending search and overlay when the latest Back save fails", async () => {
    const flush = deferred<boolean>();
    draftFlushMock.mockReturnValue(flush.promise);
    useSearchMock.mockImplementation(() => {
      const [query, setLocalQuery] = useState("");
      return { query, debouncedQuery: query, results: [], setQuery: setLocalQuery as typeof setSearchQueryMock };
    });
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    await user.click(screen.getByRole("button", { name: "Search" }));
    const search = getSearchInput();
    await user.type(search, "architecture");
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    await act(async () => flush.resolve(false));
    expect(search).toHaveValue("architecture");
    expect(screen.getByRole("button", { name: "Search" })).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByTestId("page-draft-editor")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
  });

  it("replaces a deleted Space with its parent so Back cannot reopen the deleted destination", async () => {
    const user = userEvent.setup();
    renderMain();
    await openManagedSpace(user);
    await user.click(screen.getByRole("button", { name: "Complete Space deletion" }));
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
    expect(screen.queryByTestId("space-detail")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(screen.getByTestId("spaces-overview")).toBeVisible();
    expect(screen.queryByTestId("space-detail")).not.toBeInTheDocument();
  });

  it("shows the approval dialog for a wenlan://pair link that launched the app, without leaving the screen", async () => {
    takeRemotePairingLinkMock.mockResolvedValueOnce("a".repeat(64));
    renderMain();
    expect(await screen.findByTestId("pairing-dialog")).toBeVisible();
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    expect(screen.queryByTestId("settings-page")).not.toBeInTheDocument();
  });

  it("listens for Web access notices from the app shell, whichever screen is open", async () => {
    renderMain();
    expect(await screen.findByTestId("remote-access-notifier")).toBeInTheDocument();
  });

  it("shows the approval dialog when a pairing link arrives while the app is open", async () => {
    renderMain();
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    expect(screen.queryByTestId("pairing-dialog")).not.toBeInTheDocument();
    takeRemotePairingLinkMock.mockResolvedValueOnce("a".repeat(64));
    await act(async () => { eventListeners.get("remote-pairing-link")?.(); });
    expect(await screen.findByTestId("pairing-dialog")).toBeVisible();
    expect(screen.getByTestId("pages-overview")).toBeVisible();
    expect(screen.queryByTestId("settings-page")).not.toBeInTheDocument();
  });

  it("opens the page a wenlan://page link names, at launch and while open", async () => {
    takeOpenLinkMock.mockResolvedValueOnce({ kind: "page", pageId: "page-1" });
    renderMain();
    expect(await screen.findByTestId("page-detail")).toHaveAttribute("data-page-id", "page-1");
    takeOpenLinkMock.mockResolvedValueOnce({ kind: "page", pageId: "page-2" });
    await act(async () => { eventListeners.get("wenlan-open-link")?.(); });
    expect(await screen.findByTestId("page-detail")).toHaveAttribute("data-page-id", "page-2");
  });

  it("UX-CHAT-7: opens the thing a wenlan://thing link names", async () => {
    takeOpenLinkMock.mockResolvedValueOnce({ kind: "thing", thingId: "thg_1" });
    renderMain();
    expect(await screen.findByTestId("thing-detail")).toHaveAttribute("data-thing-id", "thg_1");
  });

  it("completes a Settings import in Memories and returns to Wiki", async () => {
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Open settings" }));
    await user.click(screen.getByRole("button", { name: "Settings import" }));
    expect(screen.getByTestId("import-view")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Finish import" }));
    expect(screen.getByRole("heading", { name: "Memories" })).toBeVisible();
    expect(screen.getByTestId("settings-page")).toHaveAttribute("data-section", "memories");
    await user.click(screen.getByRole("button", { name: "Settings back" }));
    expect(screen.getByTestId("settings-page")).toHaveAttribute("data-section", "general");
    await user.click(screen.getByRole("button", { name: "Settings back" }));
    expect(screen.getByTestId("pages-overview")).toBeVisible();
  });

  it("cancels a Settings import back to its settings context", async () => {
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Open settings" }));
    await user.click(screen.getByRole("button", { name: "Settings import" }));
    await user.click(screen.getByRole("button", { name: "Cancel import" }));
    expect(screen.getByTestId("settings-page")).toHaveAttribute("data-section", "general");
    expect(screen.queryByRole("heading", { name: "Memories" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Settings back" }));
    expect(screen.getByTestId("pages-overview")).toBeVisible();
  });

  it("migrates the legacy collapsed preference to hidden labels", async () => {
    // Given a legacy collapsed value, Main preserves its hidden state in the current two-state model
    localStorage.setItem("wenlan-sidebar-collapsed", "true");
    const user = userEvent.setup();

    // When Main mounts and the user toggles it
    renderMain();
    const sidebar = screen.getByRole("complementary");
    expect(sidebar).toHaveAttribute("data-collapsed", "true");
    expect(sidebar).toHaveAttribute("data-mode", "labels");
    await user.click(screen.getByRole("button", { name: "Toggle sidebar" }));

    // Then the sidebar is hidden without losing the selected icon mode
    expect(sidebar).toHaveAttribute("data-collapsed", "false");
    await waitFor(() => expect(JSON.parse(localStorage.getItem("wenlan-navigation-v1")!).sidebar).toEqual({ visible: true, mode: "labels" }));
  });

  it("keeps the top bar uninterrupted when the sidebar toggles", async () => {
    const user = userEvent.setup();
    renderMain();

    expect(document.querySelector('[data-sidebar-header-divider="true"]')).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Toggle sidebar" }));
    expect(document.querySelector('[data-sidebar-header-divider="true"]')).not.toBeInTheDocument();
  });

  it("routes Spaces and create intent to one overview with focused creation", async () => {
    // Given the Wiki view
    const user = userEvent.setup();
    renderMain();

    // When the sidebar add action is used
    await user.click(screen.getByRole("button", { name: "Create space" }));

    // Then the shared overview opens and focuses its create form
    expect(screen.getByTestId("spaces-overview")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Space name" })).toHaveFocus();
    expect(screen.getByRole("complementary")).toHaveAttribute("data-active", "spaces");
  });

  it("uses parent replacement for Spaces and Escape for pushed history", async () => {
    // Given a recent Space opened from Wiki
    const user = userEvent.setup();
    renderMain();
    await openManagedSpace(user);

    // When Escape is pressed
    fireEvent.keyDown(window, { key: "Escape" });

    // Then pushed history returns the Spaces overview that launched the detail
    expect(screen.getByTestId("spaces-overview")).toBeInTheDocument();

    // Given the Space is opened again and its parent is used
    await openManagedSpace(user);
    await user.click(screen.getByRole("button", { name: "Space parent" }));

    // Then the parent always replaces with the Spaces overview
    expect(screen.getByTestId("spaces-overview")).toBeInTheDocument();
  });

  it("UX-HOME-8: names the Settings exit in the top bar after where it leads", async () => {
    // Given a narrow viewport, where the Settings sidebar and its own exit are closed
    stubResponsiveViewport(true);
    const user = userEvent.setup();
    const first = renderMain();
    await user.click(screen.getByRole("button", { name: "Open settings" }));
    expect(screen.getByRole("button", { name: "Back to home" })).toBeVisible();
    first.unmount();
    // A new window, not a refresh: it does not reopen the Settings this one showed.
    sessionStorage.removeItem("wenlan:current-view:v1");

    // When the library has no home any more, the same arrow leads to Docs and says so
    homeRetiredState.retired = true;
    try {
      renderMain();
      await user.click(screen.getByRole("button", { name: "Open settings" }));
      expect(screen.queryByRole("button", { name: "Back to home" })).not.toBeInTheDocument();
      // One way back: the header Back arrow, no second "Back to Pages" control.
      expect(screen.queryByRole("button", { name: "Back to Pages" })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Back" })).toBeEnabled();
    } finally {
      homeRetiredState.retired = false;
    }
  });

  it("closes a narrow drawer without mutating desktop preference and returns focus", async () => {
    // Given a narrow viewport and a collapsed desktop preference
    localStorage.setItem("wenlan-navigation-v1", JSON.stringify({ version: 1, visible: ["pages", "spaces", "graph"], sidebar: { visible: false, mode: "icons" } }));
    stubResponsiveViewport(true);
    const user = userEvent.setup();
    renderMain();
    const toggle = screen.getByRole("button", { name: "Toggle sidebar" });

    // When the drawer opens and its backdrop closes it
    await user.click(toggle);
    expect(screen.getByRole("complementary")).toHaveAttribute("data-presentation", "overlay");
    expect(screen.getByRole("complementary")).toHaveAttribute("data-open", "true");
    await user.click(screen.getByRole("button", { name: "Close sidebar" }));

    // Then the desktop preference is untouched and focus returns to the toggle
    expect(JSON.parse(localStorage.getItem("wenlan-navigation-v1")!).sidebar).toEqual({ visible: false, mode: "icons" });
    expect(toggle).toHaveFocus();
  });

  it("uses the first narrow Escape only for the drawer and the next Escape for Space history", async () => {
    // Given a Space opened from Wiki with the 899px drawer open
    stubResponsiveViewport(true);
    const user = userEvent.setup();
    renderMain();
    await openManagedSpace(user);
    const toggle = screen.getByRole("button", { name: "Toggle sidebar" });
    await user.click(toggle);
    expect(screen.getByRole("complementary")).toHaveAttribute("data-open", "true");

    // When Escape is pressed once
    fireEvent.keyDown(window, { key: "Escape" });

    // Then only the overlay closes and the Space plus its history remain
    expect(screen.getByRole("complementary")).toHaveAttribute("data-open", "false");
    expect(screen.getByTestId("space-detail")).toBeInTheDocument();
    expect(toggle).toHaveFocus();

    // When Escape is pressed again after the drawer has closed
    fireEvent.keyDown(window, { key: "Escape" });

    // Then the pushed history returns the Spaces overview that launched the detail
    expect(screen.getByTestId("spaces-overview")).toBeInTheDocument();
  });

  it("returns focus when 899px overlay content becomes a collapsed 900px desktop sidebar", async () => {
    // Given a persisted collapsed desktop sidebar with overlay focus at 899px
    localStorage.setItem("wenlan-navigation-v1", JSON.stringify({ version: 1, visible: ["pages", "spaces", "graph"], sidebar: { visible: false, mode: "icons" } }));
    const viewport = stubResponsiveViewport(true);
    const user = userEvent.setup();
    renderMain();
    const toggle = screen.getByRole("button", { name: "Toggle sidebar" });
    await user.click(toggle);
    const drawerDestination = screen.getByRole("button", { name: "Open spaces" });
    drawerDestination.focus();
    expect(drawerDestination).toHaveFocus();

    // When the viewport crosses from overlay to desktop at 900px
    act(() => viewport.setMatches(false));

    // Then focus leaves the aria-hidden sidebar without changing the desktop preference
    expect(screen.getByRole("complementary")).toHaveAttribute("data-presentation", "desktop");
    expect(screen.getByRole("complementary")).toHaveAttribute("data-open", "false");
    expect(toggle).toHaveFocus();
    expect(JSON.parse(localStorage.getItem("wenlan-navigation-v1")!).sidebar).toEqual({ visible: false, mode: "icons" });
  });

  it("prunes a missing MRU id on the next unrelated successful Space visit", async () => {
    // Given valid MRU entries for one current and one deleted Space
    const current = space("space-1", "Work");
    listSpacesMock.mockResolvedValue([current]);
    localStorage.setItem(RECENT_SPACES_STORAGE_KEY, JSON.stringify({
      version: 1,
      entries: [
        { id: "missing", name: "Deleted elsewhere", visitedAt: Date.now() - 2 },
        { id: current.id, name: current.name, visitedAt: Date.now() - 3 },
      ],
    }));
    const user = userEvent.setup();
    renderMain();
    await openManagedSpace(user);

    // When an unrelated current Space finishes loading and records its visit
    await user.click(screen.getByRole("button", { name: "Finish loading space" }));

    // Then the successful write reconciles history against the current inventory
    const stored: unknown = JSON.parse(localStorage.getItem(RECENT_SPACES_STORAGE_KEY) ?? "null");
    expect(stored).toEqual({
      version: 1,
      entries: [expect.objectContaining({ id: current.id, name: current.name })],
    });
  });

  it("records a loaded Space when its inventory query is still pending", async () => {
    // Given Space detail can load before the shared inventory query resolves
    const current = space("space-1", "Work");
    const other = space("space-2", "Previously visited");
    const inventory = deferred<readonly Space[]>();
    listSpacesMock.mockReturnValue(inventory.promise);
    localStorage.setItem(RECENT_SPACES_STORAGE_KEY, JSON.stringify({
      version: 1,
      entries: [
        { id: other.id, name: other.name, visitedAt: Date.now() - 100 },
      ],
    }));
    const user = userEvent.setup();
    renderMain();
    await openManagedSpace(user);

    // When the selected Space finishes loading first, followed by the inventory
    await user.click(screen.getByRole("button", { name: "Finish loading space" }));
    await act(async () => {
      inventory.resolve([current, other]);
      await inventory.promise;
    });

    // Then the genuine visit persists without adding an unvisited inventory item
    const stored: unknown = JSON.parse(localStorage.getItem(RECENT_SPACES_STORAGE_KEY) ?? "null");
    expect(stored).toEqual({
      version: 1,
      entries: [
        expect.objectContaining({ id: current.id, name: current.name }),
        expect.objectContaining({ id: other.id, name: other.name }),
      ],
    });
  });

  it("preserves unrelated Recent Spaces when rename happens before inventory resolves", async () => {
    const current = space("space-1", "Work");
    const other = space("space-2", "Previously visited");
    const inventory = deferred<readonly Space[]>();
    listSpacesMock.mockReturnValue(inventory.promise);
    localStorage.setItem(RECENT_SPACES_STORAGE_KEY, JSON.stringify({
      version: 1,
      entries: [
        { id: current.id, name: current.name, visitedAt: Date.now() - 50 },
        { id: other.id, name: other.name, visitedAt: Date.now() - 100 },
      ],
    }));
    const user = userEvent.setup();
    renderMain();
    await openManagedSpace(user);

    await user.click(screen.getByRole("button", { name: "Rename loaded space" }));

    const stored: unknown = JSON.parse(localStorage.getItem(RECENT_SPACES_STORAGE_KEY) ?? "null");
    expect(stored).toEqual({
      version: 1,
      entries: [
        expect.objectContaining({ id: current.id, name: "Renamed Work" }),
        expect.objectContaining({ id: other.id, name: other.name }),
      ],
    });
    await act(async () => {
      inventory.resolve([current, other]);
      await inventory.promise;
    });
  });

  it("removes only the deleted Recent Space before inventory resolves", async () => {
    const current = space("space-1", "Work");
    const other = space("space-2", "Previously visited");
    const inventory = deferred<readonly Space[]>();
    listSpacesMock.mockReturnValue(inventory.promise);
    localStorage.setItem(RECENT_SPACES_STORAGE_KEY, JSON.stringify({
      version: 1,
      entries: [
        { id: current.id, name: current.name, visitedAt: Date.now() - 50 },
        { id: other.id, name: other.name, visitedAt: Date.now() - 100 },
      ],
    }));
    const user = userEvent.setup();
    renderMain();
    await openManagedSpace(user);

    await user.click(screen.getByRole("button", { name: "Delete loaded space" }));

    const stored: unknown = JSON.parse(localStorage.getItem(RECENT_SPACES_STORAGE_KEY) ?? "null");
    expect(stored).toEqual({
      version: 1,
      entries: [expect.objectContaining({ id: other.id, name: other.name })],
    });
    await act(async () => {
      inventory.resolve([other]);
      await inventory.promise;
    });
  });

  it("keeps a selected Recent Space active by id when its name changes", async () => {
    // Given a Recent Space selected from its stable production object
    const current = space("space-1", "Work");
    listSpacesMock.mockResolvedValue([current]);
    const user = userEvent.setup();
    renderMain();
    await openManagedSpace(user);
    await user.click(screen.getByRole("button", { name: "Finish loading space" }));
    expect(JSON.parse(localStorage.getItem(RECENT_SPACES_STORAGE_KEY)!).entries[0]).toMatchObject({ id: current.id, name: current.name });

    // When the loaded Space is renamed under the same id
    await user.click(screen.getByRole("button", { name: "Rename loaded space" }));

    // Then selection remains on that id while the detail route refreshes its name
    expect(JSON.parse(localStorage.getItem(RECENT_SPACES_STORAGE_KEY)!).entries[0]).toMatchObject({ id: current.id, name: "Renamed Work" });
    expect(screen.getByTestId("space-detail")).toHaveAttribute("data-space-name", "Renamed Work");
  });

  it("creates on the current side from an archived page", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const team = { key: "hosted", hosted: true, shares: [] } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>;
    testScope.value = { teams: [team], team, setScope: vi.fn(), teamSpaces: new Set(["Work"]), inScope: (space) => space === "Work", teamWritable: ["Work"] };
    const user = userEvent.setup();
    renderMain({ initialPageId: "archived-page" });
    await user.click(screen.getByRole("button", { name: "Finish loading archived page" }));
    await user.click(screen.getByRole("button", { name: "Sidebar new page" }));
    expect(await screen.findByTestId("page-draft-editor")).toHaveAttribute("data-space", "Work");
  });

  it.each([["on", "skills"], ["off", "plugins"]] as const)("with the new sidebar %s, the Skills row opens the %s list", async (state, tab) => {
    if (state === "on") {
      localStorage.setItem("wenlan-experiment-new-sidebar", "on");
      vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] });
    }
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Open skills row" }));
    const list = await screen.findByTestId("section-list");
    expect(list).toHaveAttribute("data-section", "skills");
    expect(list).toHaveAttribute("data-directory-tab", tab);
  });

  it("tells the hosted team's owner to start the page in Private, in one message however often pressed", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const team = { key: "hosted", hosted: true, team: { id: "t1", name: "Acme" }, shares: [] } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>;
    testScope.value = { teams: [team], team, setScope: vi.fn(), teamSpaces: new Set(), inScope: () => false, teamWritable: [] };
    const error = vi.spyOn(toast, "error");
    const user = userEvent.setup();
    render(<Toaster />);
    renderMain();
    for (let i = 0; i < 4; i += 1) await user.click(screen.getByRole("button", { name: "Sidebar new page" }));
    expect(error).toHaveBeenLastCalledWith("Start the page in Private, then share it with Acme from the page.", { id: "team-new-page" });
    await waitFor(() => expect(document.querySelectorAll("[data-sonner-toast]")).toHaveLength(1));
    expect(screen.queryByTestId("page-draft-editor")).not.toBeInTheDocument();
    error.mockRestore();
  });

  it("records a Recent Page only after its detail finishes loading", async () => {
    const user = userEvent.setup();
    renderMain({ initialPageId: "page-1" });

    expect(screen.getByTestId("wiki-workspace")).toHaveAttribute("data-current-page", "page-1");
    expect(localStorage.getItem(RECENT_PAGES_STORAGE_KEY)).toBeNull();
    await user.click(screen.getByRole("button", { name: "Finish loading page" }));

    const stored: unknown = JSON.parse(localStorage.getItem(RECENT_PAGES_STORAGE_KEY) ?? "null");
    expect(stored).toEqual({
      version: 1,
      entries: [expect.objectContaining({ id: "page-1", title: "Visited page" })],
    });
  });

  it("replaces a Wiki draft editor with the published Page while preserving Wiki history", async () => {
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));

    expect(screen.getByTestId("page-draft-editor")).toHaveAttribute("data-space", "none");
    expect(screen.getByRole("complementary")).toHaveAttribute("data-active", "pages");
    draftFlushMock.mockResolvedValue(false);
    await user.click(screen.getByRole("button", { name: "Publish draft" }));
    expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", "draft-new");

    await user.click(screen.getByRole("button", { name: "Page back" }));
    expect(screen.getByTestId("pages-overview")).toBeInTheDocument();
  });

  it("saves sidebar New page into a distinct draft without changing the old page", async () => {
    realDraftEditor.enabled = true;
    // Each create is one draft; `latest` holds what each draft holds now. On a
    // slow runner the 700 ms autosave can fire mid-typing, so a session may
    // create its draft early and then update that same draft.
    const saved: Page[] = [];
    const latest = new Map<string, Page>();
    vi.mocked(createPageDraft).mockImplementation(async (request) => {
      const draft = draftPage(request.clientDraftId, request.title, request.content);
      saved.push(draft);
      latest.set(draft.id, draft);
      return draft;
    });
    vi.mocked(updatePageDraft).mockImplementation(async (request) => {
      if (!latest.has(request.id)) throw new Error(`Missing saved draft ${request.id}`);
      const draft = { ...draftPage(request.id, request.title, request.content), version: request.expectedVersion + 1 };
      latest.set(draft.id, draft);
      return draft;
    });
    vi.mocked(publishPageDraft).mockImplementation(async (request) => {
      const draft = latest.get(request.id);
      if (!draft) throw new Error(`Missing saved draft ${request.id}`);
      return activePage(draft, request.expectedVersion + 1);
    });
    const user = userEvent.setup();
    const { rerenderMain } = renderMain();
    await user.click(screen.getByRole("button", { name: "New context page" }));
    await user.type(await screen.findByRole("textbox", { name: "Title" }, REAL_EDITOR_WAIT), "Original");
    await setDraftBody("Keep this body");
    rerenderMain();
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue("Original");

    await user.click(screen.getByRole("button", { name: "New context page" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(""), REAL_EDITOR_WAIT);
    expect(saved).toHaveLength(1);
    await user.type(screen.getByRole("textbox", { name: "Title" }), "Second");
    await setDraftBody("Separate body");
    await user.click(screen.getByRole("button", { name: "Open graph" }));
    await screen.findByTestId("atlas-view", {}, REAL_EDITOR_WAIT);

    expect(saved).toHaveLength(2);
    const [first, second] = saved.map((draft) => latest.get(draft.id)!);
    expect(first).toMatchObject({ title: "Original", content: "Keep this body" });
    expect(second).toMatchObject({ title: "Second", content: "Separate body" });
    expect(first.id).not.toBe(second.id);
    // Any early update writes part of its own session's text, never the other's.
    const typed = new Map([[first.id, first], [second.id, second]]);
    for (const [request] of vi.mocked(updatePageDraft).mock.calls) {
      const own = typed.get(request.id);
      expect(own).toBeDefined();
      expect(own!.title.startsWith(request.title)).toBe(true);
      expect(own!.content.startsWith(request.content)).toBe(true);
    }
    expect(publishPageDraft).toHaveBeenCalledTimes(2);
    expect(publishPageDraft).toHaveBeenNthCalledWith(1, {
      id: first.id,
      expectedVersion: first.version,
    });
    expect(publishPageDraft).toHaveBeenNthCalledWith(2, {
      id: second.id,
      expectedVersion: second.version,
    });
  }, REAL_EDITOR_TEST_TIMEOUT);

  it("starts a distinct session even when both old and new drafts have no persisted id", async () => {
    realDraftEditor.enabled = true;
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "New context page" }));
    const oldTitle = await screen.findByRole("textbox", { name: "Title" }, REAL_EDITOR_WAIT);
    await user.click(screen.getByRole("button", { name: "New context page" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).not.toBe(oldTitle), REAL_EDITOR_WAIT);
    expect(createPageDraft).not.toHaveBeenCalled();
  }, REAL_EDITOR_TEST_TIMEOUT);

  it("keeps the autosaved page mounted while typing, then finalizes it once on quit", async () => {
    realDraftEditor.enabled = true;
    const saved = new Map<string, Page>();
    let published: Page | null = null;
    vi.mocked(createPageDraft).mockImplementation(async (request) => {
      const draft = draftPage(request.clientDraftId, request.title, request.content);
      saved.set(draft.id, draft);
      return draft;
    });
    vi.mocked(updatePageDraft).mockImplementation(async (request) => {
      const draft = { ...draftPage(request.id, request.title, request.content), version: request.expectedVersion + 1 };
      saved.set(draft.id, draft);
      return draft;
    });
    vi.mocked(publishPageDraft).mockImplementation(async (request) => {
      const draft = saved.get(request.id);
      if (!draft) throw new Error(`Missing saved draft ${request.id}`);
      published = activePage(draft, request.expectedVersion + 1);
      return published;
    });
    let quitGuard: (() => Promise<boolean>) | null = null;
    const props = { onRegisterQuitGuard: (guard: (() => Promise<boolean>) | null) => { quitGuard = guard; } };
    const user = userEvent.setup();
    const { rerenderMain } = renderMain(props);
    await user.click(screen.getByRole("button", { name: "New context page" }));
    const title = await screen.findByRole("textbox", { name: "Title" }, REAL_EDITOR_WAIT);
    await user.type(title, "Stable page");
    await waitFor(() => expect(createPageDraft).toHaveBeenCalledTimes(1), { timeout: 2_000 });
    rerenderMain(props);
    expect(screen.getByRole("textbox", { name: "Title" })).toBe(title);
    expect(title).toHaveValue("Stable page");
    await setDraftBody("More content");
    await act(async () => { expect(await quitGuard!()).toBe(true); });
    expect(createPageDraft).toHaveBeenCalledTimes(1);
    expect(updatePageDraft).toHaveBeenCalledWith(expect.objectContaining({
      id: vi.mocked(createPageDraft).mock.calls[0][0].clientDraftId,
      title: "Stable page", content: "More content",
    }));
    const draftId = vi.mocked(createPageDraft).mock.calls[0]![0].clientDraftId;
    expect(publishPageDraft).toHaveBeenCalledTimes(1);
    expect(publishPageDraft).toHaveBeenCalledWith({ id: draftId, expectedVersion: 2 });
    expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", draftId);
    // The canonical Page keeps the draft id; Main's test renderer does not
    // mount the tab strip, so this also proves the same note was promoted.
    expect(published).toMatchObject({
      id: draftId,
      title: "Stable page",
      content: "More content",
      status: "active",
      version: 3,
    });
    expect(saved.get(draftId)).toMatchObject({ title: "Stable page", content: "More content", version: 2 });
  }, REAL_EDITOR_TEST_TIMEOUT);

  it("remounts an existing draft A to cached draft B instead of retaining A's autosave identity", async () => {
    realDraftEditor.enabled = true;
    const saved = new Map<string, Page>([
      ["draft-a", draftPage("draft-a", "A title", "A body")],
      ["draft-b", draftPage("draft-b", "B title", "B body")],
    ]);
    vi.mocked(getPage).mockImplementation(async (id) => saved.get(id) ?? null);
    vi.mocked(updatePageDraft).mockImplementation(async (request) => {
      const draft = { ...draftPage(request.id, request.title, request.content), version: request.expectedVersion + 1 };
      saved.set(draft.id, draft);
      return draft;
    });
    vi.mocked(publishPageDraft).mockImplementation(async (request) => {
      const draft = saved.get(request.id);
      if (!draft) throw new Error(`Missing saved draft ${request.id}`);
      const page = activePage(draft, request.expectedVersion + 1);
      saved.set(page.id, page);
      return page;
    });
    const user = userEvent.setup();
    const { queryClient } = renderMain();
    queryClient.setQueryData(["page-draft", "draft-b"], draftPage("draft-b", "B title", "B body"));
    await user.click(screen.getByRole("button", { name: "Select draft A" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue("A title"), REAL_EDITOR_WAIT);
    await user.click(screen.getByRole("button", { name: "Select draft B" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue("B title"), REAL_EDITOR_WAIT);
    await setDraftBody("B body changed");
    await user.click(screen.getByRole("button", { name: "Open graph" }));
    await screen.findByTestId("atlas-view", {}, REAL_EDITOR_WAIT);
    expect(updatePageDraft).toHaveBeenCalledWith(expect.objectContaining({ id: "draft-b", content: "B body changed" }));
    expect(updatePageDraft).not.toHaveBeenCalledWith(expect.objectContaining({ id: "draft-a" }));
  }, REAL_EDITOR_TEST_TIMEOUT);

  it("keeps the same editor and content when New page cannot flush", async () => {
    realDraftEditor.enabled = true;
    vi.mocked(createPageDraft).mockRejectedValue(new Error("offline"));
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "New page" }));
    const oldTitle = await screen.findByRole("textbox", { name: "Title" }, REAL_EDITOR_WAIT);
    await user.type(oldTitle, "Unsaved original");
    await user.click(screen.getByRole("button", { name: "New page" }));
    await screen.findByRole("alert", {}, REAL_EDITOR_WAIT);
    expect(screen.getByRole("textbox", { name: "Title" })).toBe(oldTitle);
    expect(oldTitle).toHaveValue("Unsaved original");
  }, REAL_EDITOR_TEST_TIMEOUT);

  it("waits for an in-flight New page flush before allocating the next editor session", async () => {
    realDraftEditor.enabled = true;
    const saving = deferred<Page>();
    vi.mocked(createPageDraft).mockReturnValue(saving.promise);
    vi.mocked(publishPageDraft).mockResolvedValue(
      activePage(draftPage("draft-original", "Pending original", ""), 2),
    );
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "New page" }));
    const oldTitle = await screen.findByRole("textbox", { name: "Title" }, REAL_EDITOR_WAIT);
    await user.type(oldTitle, "Pending original");
    await user.click(screen.getByRole("button", { name: "New page" }));
    await user.click(screen.getByRole("button", { name: "New page" }));
    expect(screen.getByRole("textbox", { name: "Title" })).toBe(oldTitle);
    expect(oldTitle).toHaveValue("Pending original");
    expect(createPageDraft).toHaveBeenCalledTimes(1);
    await act(async () => saving.resolve(draftPage("draft-original", "Pending original", "")));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(""), REAL_EDITOR_WAIT);
    expect(screen.getByRole("textbox", { name: "Title" })).not.toBe(oldTitle);
  }, REAL_EDITOR_TEST_TIMEOUT);

  it("keeps the editor mounted until a sidebar destination passes the draft flush gate", async () => {
    const flush = deferred<boolean>();
    draftFlushMock.mockReturnValue(flush.promise);
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    await user.click(screen.getByRole("button", { name: "Open spaces" }));

    expect(screen.getByTestId("page-draft-editor")).toBeInTheDocument();
    expect(draftFlushMock).toHaveBeenCalledTimes(1);

    await act(async () => {
      flush.resolve(true);
      await flush.promise;
    });
    expect(await screen.findByTestId("spaces-overview")).toBeInTheDocument();
  });

  it("registers a quit guard that flushes only while a draft editor is active", async () => {
    const onRegisterQuitGuard = vi.fn();
    const user = userEvent.setup();
    renderMain({ onRegisterQuitGuard });
    const lastRegistration = onRegisterQuitGuard.mock.calls[
      onRegisterQuitGuard.mock.calls.length - 1
    ];
    const guard = lastRegistration?.[0] as () => Promise<boolean>;

    await expect(guard()).resolves.toBe(true);
    expect(draftFlushMock).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    draftFlushMock.mockResolvedValue(false);

    await expect(guard()).resolves.toBe(false);
    expect(draftFlushMock).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("page-draft-editor")).toBeInTheDocument();
  });

  it("promotes a newly saved draft into history before leaving for Graph", async () => {
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    await user.click(screen.getByRole("button", { name: "Open graph" }));

    expect(await screen.findByTestId("atlas-view")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });

    expect(await screen.findByTestId("page-draft-editor")).toHaveAttribute(
      "data-draft-id",
      "draft-new",
    );
  });

  it("flushes a new draft before its first global search query while keeping the editor mounted", async () => {
    const flush = deferred<boolean>();
    draftFlushMock.mockReturnValue(flush.promise);
    useSearchMock.mockImplementation(() => {
      const [query, setLocalQuery] = useState("");
      return {
        query,
        debouncedQuery: query,
        results: [],
        setQuery: ((next: string) => {
          setSearchQueryMock(next);
          setLocalQuery(next);
        }) as typeof setSearchQueryMock,
      };
    });
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    const originalEditor = screen.getByTestId("page-draft-editor");
    await user.type(
      getSearchInput(),
      "architecture",
    );

    expect(draftFlushMock).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("page-draft-editor")).toBe(originalEditor);
    await act(async () => {
      flush.resolve(true);
      await flush.promise;
    });

    expect(screen.getByTestId("page-draft-editor")).toBeInTheDocument();
    const search = getSearchInput();
    expect(search).toHaveValue(
      "architecture",
    );
    await user.clear(search);
    expect(await screen.findByTestId("page-draft-editor")).toBe(originalEditor);
    expect(originalEditor).toHaveAttribute("data-draft-id", "new");
    await user.click(screen.getByRole("button", { name: "Open saved draft" }));
    expect(screen.getAllByTestId("page-draft-editor")).toHaveLength(1);
    expect(screen.getByTestId("page-draft-editor")).toBe(originalEditor);
  });

  it("cancels a pending draft search without resurrecting it or promoting the mounted editor", async () => {
    const flush = deferred<boolean>();
    draftFlushMock.mockReturnValue(flush.promise);
    draftIdentityMock.mockReturnValue({
      draftId: "draft-new",
      version: 1,
      publishedPage: activePage(draftPage("draft-new", "Untitled page", ""), 2),
    });
    useSearchMock.mockImplementation(() => {
      const [query, setLocalQuery] = useState("");
      return {
        query,
        debouncedQuery: query,
        results: [],
        setQuery: ((next: string) => {
          setSearchQueryMock(next);
          setLocalQuery(next);
        }) as typeof setSearchQueryMock,
      };
    });
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    const search = getSearchInput();

    await user.type(search, "architecture");
    await user.clear(search);
    expect(search).toHaveValue("");
    expect(screen.getByTestId("page-draft-editor")).toHaveAttribute("data-draft-id", "new");

    await act(async () => {
      flush.resolve(true);
      await flush.promise;
    });

    expect(search).toHaveValue("");
    expect(screen.queryByTestId("search-results")).not.toBeInTheDocument();
    expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", "draft-new");
    expect(screen.queryByTestId("page-draft-editor")).not.toBeInTheDocument();
  });

  it("drops the words when search is closed while the page is still saving", async () => {
    const flush = deferred<boolean>();
    draftFlushMock.mockReturnValue(flush.promise);
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    await user.click(screen.getByRole("button", { name: "Search" }));
    await user.type(getSearchInput(), "ar");
    await user.click(screen.getByRole("button", { name: "Close search" }));
    await act(async () => flush.resolve(true));
    expect(screen.getByRole("button", { name: "Search" })).toHaveAttribute("aria-expanded", "false");
    expect(setSearchQueryMock).not.toHaveBeenCalled();
  });

  it("UX-FIND-1: searches, with the editor still open, when the page cannot be saved", async () => {
    draftFlushMock.mockResolvedValue(false);
    useSearchMock.mockImplementation(() => {
      const [query, setLocalQuery] = useState("");
      return {
        query,
        debouncedQuery: query,
        results: [],
        setQuery: ((next: string) => {
          setSearchQueryMock(next);
          setLocalQuery(next);
        }) as typeof setSearchQueryMock,
      };
    });
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    await user.type(
      getSearchInput(),
      "architecture",
    );

    expect(await screen.findByTestId("page-draft-editor")).toBeInTheDocument();
    expect(getSearchInput()).toHaveValue(
      "architecture",
    );
    await waitFor(() => expect(setSearchQueryMock).toHaveBeenCalledWith("architecture"));
  });

  it("stays in the editor when a sidebar destination cannot save the draft", async () => {
    draftFlushMock.mockResolvedValue(false);
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    await user.click(screen.getByRole("button", { name: "Open spaces" }));

    expect(screen.getByTestId("page-draft-editor")).toBeInTheDocument();
    expect(screen.queryByTestId("spaces-overview")).not.toBeInTheDocument();
  });

  it("routes a cross-window memory arrival through the draft flush gate", async () => {
    const flush = deferred<boolean>();
    draftFlushMock.mockReturnValue(flush.promise);
    const user = userEvent.setup();
    const view = renderMain();
    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));

    view.rerenderMain({ initialMemoryId: "memory-1" });

    expect(screen.getByTestId("page-draft-editor")).toBeInTheDocument();
    await act(async () => {
      flush.resolve(true);
      await flush.promise;
    });
    expect(await screen.findByTestId("memory-detail")).toBeInTheDocument();
  });

  it("keeps the editor when a cross-window memory arrival cannot save the draft", async () => {
    draftFlushMock.mockResolvedValue(false);
    const user = userEvent.setup();
    const view = renderMain();
    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));

    view.rerenderMain({ initialMemoryId: "memory-1" });

    expect(await screen.findByTestId("page-draft-editor")).toBeInTheDocument();
    expect(screen.queryByTestId("memory-detail")).not.toBeInTheDocument();
  });

  it.each([
    ["memory", { initialMemoryId: "memory-1" }, "memory-detail"],
    ["page", { initialPageId: "page-1" }, "page-detail"],
  ])("cancels a withdrawn external %s destination while draft flush is pending", async (
    _label,
    externalProps,
    destinationTestId,
  ) => {
    const flush = deferred<boolean>();
    draftFlushMock.mockReturnValue(flush.promise);
    draftIdentityMock.mockReturnValue({
      draftId: "draft-new",
      version: 1,
      publishedPage: activePage(draftPage("draft-new", "Untitled page", ""), 2),
    });
    const user = userEvent.setup();
    const view = renderMain();
    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));

    view.rerenderMain(externalProps);
    view.rerenderMain({});
    await act(async () => {
      flush.resolve(true);
      await flush.promise;
    });

    if (destinationTestId === "memory-detail") {
      expect(screen.queryByTestId(destinationTestId)).not.toBeInTheDocument();
    } else {
      expect(screen.getByTestId(destinationTestId)).not.toHaveAttribute("data-page-id", "page-1");
    }
    expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", "draft-new");
    expect(screen.queryByTestId("page-draft-editor")).not.toBeInTheDocument();
  });

  it("clears a discarded resumed draft identity before putting it in navigation history", async () => {
    draftIdentityMock.mockReturnValue({ draftId: null, version: null });
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Resume draft" }));

    await user.click(screen.getByRole("button", { name: "Open graph" }));
    fireEvent.keyDown(window, { key: "Escape" });

    expect(await screen.findByTestId("page-draft-editor")).toHaveAttribute(
      "data-draft-id",
      "new",
    );
  });

  it("replaces a resumed draft with an existing conflict destination without pushing history", async () => {
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Resume draft" }));

    expect(screen.getByTestId("page-draft-editor")).toHaveAttribute("data-draft-id", "draft-resume");
    await user.click(screen.getByRole("button", { name: "Open existing conflict" }));
    expect(screen.getByTestId("page-detail")).toHaveAttribute("data-page-id", "page-existing");

    await user.click(screen.getByRole("button", { name: "Page back" }));
    expect(screen.getByTestId("pages-overview")).toBeInTheDocument();
  });

  it("awaits the editor-owned Escape gate before returning to the originating Space", async () => {
    const gate = deferred<void>();
    draftRequestBackMock.mockImplementationOnce(async (onBack) => {
      await gate.promise;
      onBack();
    });
    const user = userEvent.setup();
    renderMain();

    await openManagedSpace(user);
    await user.click(screen.getByRole("button", { name: "Create Space draft" }));
    expect(screen.getByTestId("page-draft-editor")).toHaveAttribute("data-space", "Work");
    expect(screen.getByRole("complementary")).toHaveAttribute("data-active", "pages");

    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.getByTestId("page-draft-editor")).toBeInTheDocument();
    await act(async () => {
      gate.resolve();
      await gate.promise;
    });
    expect(screen.getByTestId("space-detail")).toHaveAttribute("data-space-name", "Work");
  });

  it("uses the first narrow Escape only for the drawer while a Page draft is open", async () => {
    stubResponsiveViewport(true);
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Open home" }));
    await user.click(screen.getByRole("button", { name: "Create standalone draft" }));
    await user.click(screen.getByRole("button", { name: "Toggle sidebar" }));
    expect(screen.getByRole("complementary")).toHaveAttribute("data-open", "true");

    fireEvent.keyDown(window, { key: "Escape" });

    expect(screen.getByRole("complementary")).toHaveAttribute("data-open", "false");
    expect(screen.getByTestId("page-draft-editor")).toBeInTheDocument();
    expect(draftRequestBackMock).not.toHaveBeenCalled();
  });

  it("keeps the Wenlan brand out of the top chrome", () => {
    renderMain();

    expect(screen.queryByAltText("Wenlan")).toBeNull();
    expect(screen.queryByRole("button", { name: "Go to home" })).toBeNull();
  });

  it("keeps Settings out of the top chrome because the account menu owns it", () => {
    renderMain();

    expect(screen.queryByRole("button", { name: "Settings" })).toBeNull();
  });

  it("labels the global search around pages, memories, and sources", () => {
    renderMain();

    expect(getSearchInput()).toBeInTheDocument();
    expect(useSearchMock).toHaveBeenCalledWith();
    expect(useSearchMock).not.toHaveBeenCalledWith("memory");
  });

  it("offers a compact search action below the desktop breakpoint", async () => {
    const user = userEvent.setup();
    renderMain();

    const searchAction = screen.getByRole("button", { name: "Search" });
    expect(searchAction).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByPlaceholderText("Search pages, memories, sources...")).not.toBeInTheDocument();
    await user.click(searchAction);
    const searchInput = screen.getByPlaceholderText("Search pages, memories, sources...");

    expect(searchAction).toHaveAttribute("aria-expanded", "true");
    expect(searchInput).toHaveFocus();
    fireEvent.keyDown(searchInput, { key: "Escape" });
    expect(searchAction).toHaveAttribute("aria-expanded", "false");
  });

  it("opens a portal dialog, makes the background inert, and restores focus", async () => {
    const user = userEvent.setup();
    renderMain();
    const trigger = screen.getByRole("button", { name: "Search" });
    await user.click(trigger);

    const dialog = screen.getByRole("dialog", { name: "Search" });
    const shell = document.querySelector(".memory-shell");
    const input = screen.getByPlaceholderText("Search pages, memories, sources...");
    expect(shell).toHaveAttribute("inert");
    expect(input).toHaveFocus();

    fireEvent.keyDown(input, { key: "Escape" });

    expect(dialog).not.toBeInTheDocument();
    expect(shell).not.toHaveAttribute("inert");
    expect(trigger).toHaveFocus();
  });

  it("shows loading and search errors without claiming there are no matches", () => {
    useSearchMock.mockReturnValue({
      query: "offline",
      debouncedQuery: "offline",
      setQuery: setSearchQueryMock,
      results: [],
      isLoading: true,
      error: null,
    });
    const firstRender = renderMain();
    getSearchInput();
    expect(screen.getByRole("status")).toHaveTextContent("Searching");
    expect(screen.queryByText(/No close matches/)).not.toBeInTheDocument();

    firstRender.unmount();
    useSearchMock.mockReturnValue({
      query: "offline",
      debouncedQuery: "offline",
      setQuery: setSearchQueryMock,
      results: [],
      isLoading: false,
      error: new Error("offline"),
    });
    renderMain();
    getSearchInput();
    expect(screen.getByRole("alert")).toHaveTextContent("could not be loaded");
    expect(screen.queryByText(/No close matches/)).not.toBeInTheDocument();
  });

  it("shows recent pages in an empty search and opens the selected page", async () => {
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({
      version: 1,
      entries: [{ id: "page-recent", title: "Research pages", visitedAt: Date.now() }],
    }));
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Search" }));

    expect(await screen.findByText("Recently opened")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open Page: Research pages" }));
    expect(await screen.findByTestId("page-detail")).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: "Search" })).not.toBeInTheDocument();
  });

  it("a team server's shared browser shows no recent page this member cannot read", async () => {
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({
      version: 1,
      entries: [{ id: "page-of-another-member", title: "Layoffs plan", visitedAt: Date.now() }],
    }));
    const member = vi.spyOn(teamWeb, "isTeamMemberMode").mockReturnValue(true);
    try {
      const user = userEvent.setup();
      renderMain();
      await user.click(screen.getByRole("button", { name: "Search" }));
      expect(await screen.findByRole("dialog", { name: "Search" })).toBeInTheDocument();
      expect(screen.queryByText(/Layoffs plan/)).not.toBeInTheDocument();
    } finally {
      member.mockRestore();
    }
  });

  it("filters recent pages to the selected side in personal web Search", async () => {
    const now = Date.now();
    addressTest.web = true;
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const team = { key: "team:t1", hosted: false, shares: [] } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>;
    testScope.value = { teams: [team], team, setScope: vi.fn(), teamSpaces: new Set(["Team Space"]), inScope: (spaceName) => spaceName === "Team Space", teamWritable: [] };
    const privatePages = Array.from({ length: 6 }, (_, i) => ({ ...activePage(draftPage(`private-${i}`, `Private ${i}`, ""), 2), space: "Private Space" }));
    const teamPage = { ...activePage(draftPage("team-page", "Team notes", ""), 2), space: "Team Space" };
    vi.mocked(listPagesExplicitBrowse).mockImplementation(async (status) => status === "active" ? [...privatePages, teamPage] : []);
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({ version: 1, entries: [
      ...privatePages.map((page, i) => ({ id: page.id, title: page.title, visitedAt: now - i })),
      { id: "team-page", title: "Team notes", visitedAt: now - 10 },
    ] }));
    renderMain();
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(await screen.findByRole("button", { name: "Open Page: Team notes" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open Page: Private 0" })).not.toBeInTheDocument();
  });

  it("fills desktop Search recents from the team side with the experiment on, past newer Private Spaces and an older Private page", async () => {
    const now = Date.now();
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const team = { key: "team:t1", hosted: false, shares: [] } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>;
    testScope.value = {
      teams: [team], team, setScope: vi.fn(), teamSpaces: new Set(["Team Space"]),
      inScope: (spaceName) => spaceName === "Team Space", teamWritable: [],
    };
    const privateSpaces = Array.from({ length: 6 }, (_, i) => space(`private-space-${i}`, `Private Space ${i}`));
    listSpacesMock.mockResolvedValue(privateSpaces);
    const privatePage = { ...activePage(draftPage("private-page", "Private notes", ""), 2), space: "Private Space 0" };
    const teamPages = Array.from({ length: 6 }, (_, i) => ({ ...activePage(draftPage(`team-${i}`, `Team ${i}`, ""), 2), space: "Team Space" }));
    vi.mocked(listPagesExplicitBrowse).mockImplementation(async (status) => status === "active" ? [privatePage, ...teamPages] : []);
    localStorage.setItem(RECENT_SPACES_STORAGE_KEY, JSON.stringify({
      version: 1,
      entries: privateSpaces.map((privateSpace, i) => ({ id: privateSpace.id, name: privateSpace.name, visitedAt: now - i })),
    }));
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({
      version: 1,
      entries: [
        { id: "private-page", title: "Private notes", visitedAt: now - 10 },
        ...teamPages.map((page, i) => ({ id: page.id, title: page.title, visitedAt: now - 20 - i })),
      ],
    }));
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Search" }));

    const recent = within(await screen.findByRole("region", { name: "Recently opened" }));
    await waitFor(() => expect(recent.getAllByRole("button")).toHaveLength(6));
    teamPages.forEach((page) => expect(recent.getByRole("button", { name: `Open Page: ${page.title}` })).toBeInTheDocument());
    expect(recent.queryByRole("button", { name: "Open Page: Private notes" })).not.toBeInTheDocument();
  });

  it("with the experiment off, desktop Search recents take the newest six, then keep the team side's, as before", async () => {
    const now = Date.now();
    const team = { key: "team:t1", hosted: false, shares: [] } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>;
    testScope.value = {
      teams: [team], team, setScope: vi.fn(), teamSpaces: new Set(["Team Space"]),
      inScope: (spaceName) => spaceName === "Team Space", teamWritable: [],
    };
    const privateSpaces = Array.from({ length: 5 }, (_, i) => space(`private-space-${i}`, `Private Space ${i}`));
    listSpacesMock.mockResolvedValue(privateSpaces);
    const teamPages = Array.from({ length: 6 }, (_, i) => ({ ...activePage(draftPage(`team-${i}`, `Team ${i}`, ""), 2), space: "Team Space" }));
    vi.mocked(listPagesExplicitBrowse).mockImplementation(async (status) => status === "active" ? teamPages : []);
    localStorage.setItem(RECENT_SPACES_STORAGE_KEY, JSON.stringify({
      version: 1,
      entries: privateSpaces.map((privateSpace, i) => ({ id: privateSpace.id, name: privateSpace.name, visitedAt: now - i })),
    }));
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({
      version: 1,
      entries: teamPages.map((page, i) => ({ id: page.id, title: page.title, visitedAt: now - 20 - i })),
    }));
    const user = userEvent.setup();
    renderMain();
    await user.click(screen.getByRole("button", { name: "Search" }));

    const recent = within(await screen.findByRole("region", { name: "Recently opened" }));
    expect(await recent.findByRole("button", { name: "Open Page: Team 0" })).toBeInTheDocument();
    expect(recent.getAllByRole("button")).toHaveLength(1);
  });

  it.each([["on", true], ["off", false]] as const)("with the experiment %s, page search on a team's side keeps the side's matches past five of another side's", async (state, found) => {
    if (state === "on") localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const team = { key: "team:t1", hosted: false, shares: [] } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>;
    testScope.value = { teams: [team], team, setScope: vi.fn(), teamSpaces: new Set(["Team Space"]), inScope: (spaceName) => spaceName === "Team Space", teamWritable: [] };
    const matches = [
      ...Array.from({ length: 5 }, (_, i) => ({ ...activePage(draftPage(`private-${i}`, `Private notes ${i}`, "notes"), 2), space: "Private Space" })),
      { ...activePage(draftPage("team-page", "Team notes", "notes"), 2), space: "Team Space" },
    ];
    vi.mocked(searchPages).mockImplementation(async (_query, limit) => matches.slice(0, limit ?? 5));
    useSearchMock.mockReturnValue({ query: "notes", setQuery: setSearchQueryMock, debouncedQuery: "notes", results: [] });
    renderMain();
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    await waitFor(() => expect(searchPages).toHaveBeenCalled());
    if (found) expect(await screen.findByRole("button", { name: /Team notes/ })).toBeInTheDocument();
    else {
      expect(searchPages).toHaveBeenCalledWith("notes", 5);
      await waitFor(() => expect(screen.getByText(/No close matches/)).toBeInTheDocument());
      expect(screen.queryByRole("button", { name: /Team notes/ })).not.toBeInTheDocument();
    }
    expect(screen.queryByRole("button", { name: /Private notes/ })).not.toBeInTheDocument();
  });

  it("UX-TEAM-MEMBER-8 Search on a joined team's side says the link stopped working, with no Retry", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const team = { key: "team:t1", hosted: false, shares: [], team: { id: "t1", name: "Acme" } } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>;
    testScope.value = { teams: [team], team, setScope: vi.fn(), teamSpaces: new Set(["Team Space"]), inScope: (spaceName) => spaceName === "Team Space", teamWritable: [] };
    vi.mocked(teamJoinedLibrary).mockResolvedValue({ teams: [{ team: { id: "t1", name: "Acme" }, library: { state: "unreachable", reason: "link_ended" } }] } as never);
    useSearchMock.mockReturnValue({ query: "notes", setQuery: setSearchQueryMock, debouncedQuery: "notes", results: [] });
    renderMain();
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    const dialog = screen.getByRole("dialog", { name: "Search" });
    expect(await within(dialog).findByText("Your link to Acme stopped working. Ask the team's owner for a new one.")).toBeInTheDocument();
    expect(within(dialog).queryByText(/Can't reach the team server/)).not.toBeInTheDocument();
    expect(within(dialog).queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
  });

  it("filters recent pages to the selected side in desktop Search when the experiment is on", async () => {
    const now = Date.now();
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const team = { key: "team:t1", hosted: false, shares: [] } as unknown as NonNullable<import("./team/scope").ScopeState["team"]>;
    testScope.value = { teams: [team], team, setScope: vi.fn(), teamSpaces: new Set(["Team Space"]), inScope: (spaceName) => spaceName === "Team Space", teamWritable: [] };
    const privatePages = Array.from({ length: 6 }, (_, i) => ({ ...activePage(draftPage(`private-${i}`, `Private ${i}`, ""), 2), space: "Private Space" }));
    const teamPage = { ...activePage(draftPage("team-page", "Team notes", ""), 2), space: "Team Space" };
    vi.mocked(listPagesExplicitBrowse).mockImplementation(async (status) => status === "active" ? [...privatePages, teamPage] : []);
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({ version: 1, entries: [
      ...privatePages.map((page, i) => ({ id: page.id, title: page.title, visitedAt: now - i })),
      { id: "team-page", title: "Team notes", visitedAt: now - 10 },
    ] }));
    renderMain();
    await userEvent.click(screen.getByRole("button", { name: "Search" }));
    expect(await screen.findByRole("button", { name: "Open Page: Team notes" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open Page: Private 0" })).not.toBeInTheDocument();
  });

  it("waits for the first team answer on desktop: Search shows no Private pages and New page is off, then both work", async () => {
    const now = Date.now();
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    localStorage.setItem("wenlan-scope", "team:t1");
    const shares = deferred<SharedStatus[]>();
    vi.mocked(listShares).mockReturnValue(shares.promise);
    vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] });
    const privatePage = { ...activePage(draftPage("private-page", "Private notes", ""), 2), space: "Private Space" };
    const teamPage = { ...activePage(draftPage("team-page", "Team notes", ""), 2), space: "Team Space" };
    vi.mocked(listPagesExplicitBrowse).mockImplementation(async (status) => status === "active" ? [privatePage, teamPage] : []);
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({ version: 1, entries: [
      { id: "private-page", title: "Private notes", visitedAt: now },
      { id: "team-page", title: "Team notes", visitedAt: now - 1 },
    ] }));
    // A refresh of the team's Home: a fresh start would open the team's Activity, which has no tab bar.
    rememberCurrentView({ kind: "home" });
    const user = userEvent.setup();
    renderMain();
    expect(screen.getByRole("button", { name: "New page" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Search" }));
    const dialog = screen.getByRole("dialog", { name: "Search" });
    expect(within(dialog).getByRole("status")).toHaveTextContent("Loading your Spaces");
    expect(within(dialog).queryByRole("button", { name: "Open Page: Private notes" })).not.toBeInTheDocument();
    await act(async () => shares.resolve([{ kind: "space", target: "Team Space", host: "https://team.example.com", team: { id: "t1", name: "Acme" } } as unknown as SharedStatus]));
    expect(await within(dialog).findByRole("button", { name: "Open Page: Team notes" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("button", { name: "Open Page: Private notes" })).not.toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.getByRole("button", { name: "New page" })).toBeEnabled();
    sessionStorage.clear();
  });

  it("opens URL-backed source search results through the file bridge", async () => {
    useSearchMock.mockReturnValue({
      query: "source",
      setQuery: setSearchQueryMock,
      debouncedQuery: "source",
      results: [{
        id: "source-hit",
        content: "Source credibility pages",
        source: "local_files",
        source_id: "source-1",
        title: "source.md",
        url: "/tmp/source.md",
        chunk_index: 0,
        last_modified: 0,
        score: 0.9,
      }],
    });
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Search" }));
    await user.click(await screen.findByRole("button", { name: /Source credibility pages/ }));

    expect(openSearchResultMock).toHaveBeenCalledWith("/tmp/source.md");
  });

  it("passes a file:// source url through to the file bridge intact", async () => {
    useSearchMock.mockReturnValue({
      query: "source",
      setQuery: setSearchQueryMock,
      debouncedQuery: "source",
      results: [{
        id: "source-hit",
        content: "Source credibility pages",
        source: "local_files",
        source_id: "source-1",
        title: "source.md",
        url: "file:///tmp/source.md",
        chunk_index: 0,
        last_modified: 0,
        score: 0.9,
      }],
    });
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Search" }));
    await user.click(await screen.findByRole("button", { name: /Source credibility pages/ }));

    expect(openSearchResultMock).toHaveBeenCalledWith("file:///tmp/source.md");
  });

  it("uses one Activity action instead of a Home and Activity segmented control", async () => {
    const user = userEvent.setup();
    renderMain();

    const activity = screen.getByRole("button", { name: "Activity" });
    expect(within(activity.parentElement!).queryByRole("button", { name: "Home" })).not.toBeInTheDocument();
    await user.click(activity);
    await user.click(screen.getByTestId("activity-summary-open"));

    expect(await screen.findByTestId("activity-feed")).toBeInTheDocument();
  });

  it("routes the former profile sentinel to General settings instead of the old profile page", async () => {
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Open avatar menu destination" }));

    expect(await screen.findByTestId("settings-page")).toBeInTheDocument();
    expect(screen.queryByTestId("profile-page")).not.toBeInTheDocument();
  });

  it("keeps the compact Review marker visible when Settings or Connect Agent replaces the standard sidebar", async () => {
    const user = userEvent.setup();
    renderMain();

    expect(screen.queryByTestId("review-environment-badge")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Open avatar menu destination" }));
    expect(await screen.findByTestId("settings-page")).toBeInTheDocument();
    expect(screen.getByTestId("review-environment-badge")).toHaveAttribute("data-compact", "true");

    await user.click(screen.getByRole("button", { name: "Connect agent" }));
    expect(screen.getByTestId("review-environment-badge")).toHaveAttribute("data-compact", "true");
  });

  it("opens and focuses responsive search from the Tauri event when the placeholder is translated", async () => {
    await i18n.changeLanguage("zh-Hant");
    renderMain();

    const searchInput = getSearchInput();
    const searchAction = screen.getByRole("button", { name: "搜尋" });
    act(() => eventListeners.get("focus-search")?.());

    expect(searchAction).toHaveAttribute("aria-expanded", "true");
    expect(searchInput).toHaveFocus();
  });

  it.each([
    ["Win32", "ctrlKey", "metaKey"],
    ["MacIntel", "metaKey", "ctrlKey"],
  ] as const)("opens search on Cmd/Ctrl+K in a browser, from a field too (%s)", async (platform, modifier, other) => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue(platform);
    addressTest.web = true;
    try {
      renderMain();
      const field = document.body.appendChild(document.createElement("textarea"));
      field.focus();
      const press = (key: "ctrlKey" | "metaKey") => {
        const event = new KeyboardEvent("keydown", { key: "k", [key]: true, bubbles: true, cancelable: true });
        act(() => { field.dispatchEvent(event); });
        return event.defaultPrevented;
      };
      expect(press(other)).toBe(false);
      expect(field).toHaveFocus();
      expect(press(modifier)).toBe(true);
      expect(getSearchInput()).toHaveFocus();
      field.remove();
    } finally {
      addressTest.web = false;
      vi.restoreAllMocks();
    }
  });

  it("renders AtlasView as the Graph view — back returns Wiki, node clicks open the entity", async () => {
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Open graph" }));
    expect(screen.getByTestId("atlas-view")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Atlas back" }));
    expect(screen.getByTestId("pages-overview")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Open graph" }));
    await user.click(screen.getByRole("button", { name: "Atlas node" }));
    expect(screen.getByTestId("entity-detail")).toBeInTheDocument();
  });

  it("opens the memory, not an entity, when a memory node is clicked in the Graph view", async () => {
    const user = userEvent.setup();
    renderMain();

    await user.click(screen.getByRole("button", { name: "Open graph" }));
    await user.click(screen.getByRole("button", { name: "Atlas memory node" }));

    expect(await screen.findByTestId("memory-detail")).toBeInTheDocument();
    expect(screen.queryByTestId("entity-detail")).not.toBeInTheDocument();
  });

  it("opens memory detail when initialMemoryId arrives after mount", async () => {
    const view = renderMain();

    expect(screen.getByTestId("pages-overview")).toBeInTheDocument();

    view.rerenderMain({ initialMemoryId: "memory-1" });

    expect(await screen.findByTestId("memory-detail")).toBeInTheDocument();
  });
});
