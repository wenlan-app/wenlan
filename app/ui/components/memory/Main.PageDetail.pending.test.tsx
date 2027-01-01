// SPDX-License-Identifier: AGPL-3.0-only
import { BACK_STORAGE_KEY, PARKED_SIDES_STORAGE_KEY, rememberBack, rememberCurrentView } from "../../lib/currentView";
import { forgetLoadedExperiments } from "../../lib/experiments";
import { setExampleWikiActive } from "../../lib/exampleWiki/mode";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import Main from "./Main";
import { toast } from "sonner";
import { i18n } from "../../i18n";
import { clearPendingPairingCode, setPendingPairingCode } from "../../lib/pairingLink";
import { createRef } from "react";
import { SecondaryNoteGroup, type SecondaryNoteGroupHandle } from "./pages/SecondaryNoteGroup";
import { ScopeProvider } from "./team/scope";
import { TeamAccessProvider, teamAccessFor, type TeamAccess } from "../../web/teamAccess";
import { listPages, listShares, teamMemberships, teamStatus } from "../../lib/tauri";

const archiveHarness = vi.hoisted(() => ({ enabled: true, action: vi.fn<(id:string)=>Promise<boolean>>(), handled: vi.fn() }));
// These walk the Home row of a library that keeps its home (UX-HOME-8), unless a test retires it.
const homeHarness = vi.hoisted(() => ({ retired: false }));
const webTest = vi.hoisted(() => ({ web: false, openChanges: [] as (string | null | undefined)[] }));
vi.mock("../../web/runtime", async (original) => ({ ...await original<typeof import("../../web/runtime")>(), isWebBuild: () => webTest.web }));
vi.mock("./pages/SectionListPage", async (original) => {
  const { SectionListPage } = await original<typeof import("./pages/SectionListPage")>();
  return { SectionListPage: (props: Parameters<typeof SectionListPage>[0]) => { webTest.openChanges.push(props.openChange); return <SectionListPage {...props} />; } };
});
vi.mock("./pages/homeRetired", async original => ({ ...await original<typeof import("./pages/homeRetired")>(), useHomeRetired: () => homeHarness.retired }));
vi.mock("sonner", async original => {
  const actual = await original<typeof import("sonner")>();
  return { ...actual, toast: Object.assign(vi.fn(), actual.toast) };
});
const flushHarness = vi.hoisted(() => ({
  enabled: false,
  flush: vi.fn<() => Promise<boolean>>(),
  draftIdentity: { draftId: null as string | null, version: null as number | null },
}));
const routeFlushHarness = vi.hoisted(() => ({
  enabled: false,
  flush: vi.fn<() => Promise<boolean>>(),
}));

const eventListeners = vi.hoisted(
  () => new Map<string, (payload?: unknown) => void>(),
);

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, handler: (payload?: unknown) => void) => {
    eventListeners.set(event, handler);
    return Promise.resolve(() => {
      if (eventListeners.get(event) === handler) eventListeners.delete(event);
    });
  }),
}));

vi.mock("../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/tauri")>()),
  FACET_COLORS: {},
  STABILITY_TIERS: {},
  shouldShowWizard: vi.fn().mockResolvedValue(true),
  listMemoriesRich: vi.fn().mockResolvedValue([]),
  listSpaces: vi.fn().mockResolvedValue([]),
  listShares: vi.fn().mockResolvedValue([]),
  teamStatus: vi.fn().mockResolvedValue({ members: [], spaces: [] }),
  teamMemberships: vi.fn().mockResolvedValue([]),
  listPages: vi.fn().mockRejectedValue(new Error("page list not mocked")),
  getMemoryStats: vi.fn().mockResolvedValue({
    total: 0,
    new_today: 0,
    confirmed: 0,
    domains: [],
  }),
  search: vi.fn().mockResolvedValue([]),
  searchEntities: vi.fn().mockResolvedValue([]),
  searchPages: vi.fn().mockResolvedValue([]),
  searchConversations: vi.fn().mockResolvedValue([]),
  listThings: vi.fn().mockResolvedValue([]),
  openFile: vi.fn().mockResolvedValue(undefined),
  deleteFileChunks: vi.fn().mockResolvedValue(undefined),
}));

// Only what Main hands it.
const feedHarness = vi.hoisted(() => ({ openBackground: undefined as unknown }));
vi.mock("./ActivityFeed", () => ({ default: (props: { privateActivity?: boolean; lead?: { type: { name: string } }; openBackground?: unknown; newVisit?: boolean }) => {
  feedHarness.openBackground = props.openBackground;
  return <div data-testid="activity-feed" data-private={String(!!props.privateActivity)} data-lead={props.lead?.type.name} data-open-background={String(!!props.openBackground)} data-new-visit={String(!!props.newVisit)} />;
} }));
vi.mock("./IdentityDetail", () => ({ default: () => <div /> }));
vi.mock("./MemoryStream", () => ({ default: () => <div /> }));
vi.mock("./AtlasView", () => ({ default: () => <div /> }));
vi.mock("./MemorySearchResult", () => ({ default: () => <div /> }));
vi.mock("./MemoryDetail", () => ({
  default: ({ sourceId }: { sourceId: string }) => (
    <div data-testid="memory-detail">{sourceId}</div>
  ),
}));
vi.mock("./PageDetail", async () => {
  const { useEffect } = await import("react");
  return ({
  default: (props: {
    onRegisterArchive?: (id: string, archive: (() => Promise<boolean>) | null) => void;
    onRegisterFlush?: (flush: (() => Promise<boolean>) | null) => void;
    onBack?: () => void;
    onDeleted?: (pageId: string) => void;
    onPageLoadFailed?: (pageId: string) => void;
    onEditDirtyChange?: (dirty: boolean) => void;
    onSavePendingChange?: (pending: boolean) => void;
    pageId: string;
    initialMode?: "read" | "edit";
  }) => {
    useEffect(() => {
      if (!flushHarness.enabled) return;
      props.onRegisterFlush?.(flushHarness.flush);
      return () => props.onRegisterFlush?.(null);
    }, [props.onRegisterFlush]);
    useEffect(() => {
      if (!archiveHarness.enabled) return;
      props.onRegisterArchive?.(props.pageId, () => archiveHarness.action(props.pageId));
      return () => props.onRegisterArchive?.(props.pageId, null);
    }, [props.onRegisterArchive, props.pageId]);
    return (
    <section data-testid="page-detail" data-editor-intent={props.initialMode}>
      <h1>{props.pageId === "page-two" ? "Second page" : "Pending page"}</h1>
      <button type="button" onClick={() => props.onPageLoadFailed?.(props.pageId)}>
        Fail page load
      </button>
      <button type="button" onClick={() => props.onEditDirtyChange?.(true)}>
        Make page dirty
      </button>
      <button type="button" onClick={() => props.onSavePendingChange?.(true)}>
        Start page save
      </button>
      <button type="button" onClick={() => props.onSavePendingChange?.(false)}>
        Finish page save
      </button>
      <button type="button" onClick={() => { props.onDeleted?.(props.pageId); props.onBack?.(); }}>
        Delete current page
      </button>
      <button
        type="button"
        onClick={() => {
          if (flushHarness.enabled || confirm("Discard your unsaved draft?")) props.onBack?.();
        }}
      >
        PageDetail back
      </button>
      <div aria-label="Page editor" contentEditable role="textbox" />
      <textarea aria-label="Page pages" />
      <select aria-label="Block style" defaultValue="paragraph">
        <option value="paragraph">Paragraph</option>
      </select>
    </section>
  ); },
}); });
// The links to Activity: Review's and Settings' own, and the writing card's "See progress on Activity".
vi.mock("./DistillReviewPanel", async () => {
  const { useOrganizeActions } = await import("./askAi/TurnIntoPages");
  return { default: (props: { onOpenActivity?: () => void }) => {
    const actions = useOrganizeActions();
    return <>
      <button type="button" onClick={props.onOpenActivity}>Review's Activity link</button>
      <button type="button" onClick={actions?.onOpenActivity}>See progress on Activity</button>
    </>;
  } };
});
vi.mock("./SettingsPage", () => ({ default: (props: { onOpenActivity?: () => void; onBack?: () => void }) => (
  <div data-testid="settings-page"><button type="button" onClick={props.onOpenActivity}>Settings' Activity link</button><button type="button" onClick={props.onBack}>Settings back</button></div>
) }));
vi.mock("../SetupWizard", () => ({ SetupWizard: () => <div /> }));
vi.mock("./Sidebar", () => ({
  default: (props: {
    onNavigatePages: () => void;
    onNavigateHome: () => void;
    onActivityRow?: () => void;
    onNavigateActivity?: () => void;
    onNavigateSettings?: () => void;
    onOpenSearch?: (trigger: HTMLButtonElement) => void;
    searchDisabled?: boolean;
    searchOpen?: boolean;
    switcher?: (compact: boolean) => React.ReactNode;
    /** The new sidebar's own list of pages, in place of a Pages row. */
    pagesSection?: React.ReactElement<{ onBrowse: (scope: "all") => void }>;
  }) => (
    <aside>
      {props.switcher?.(false)}
      <button
        aria-expanded={props.searchOpen ?? false}
        disabled={props.searchDisabled}
        onClick={(event) => props.onOpenSearch?.(event.currentTarget)}
        type="button"
      >
        Search
      </button>
      <button type="button" onClick={props.onNavigateHome}>
        Sidebar Home
      </button>
      <button type="button" onClick={() => props.pagesSection ? props.pagesSection.props.onBrowse("all") : props.onNavigatePages()}>
        Sidebar Wiki
      </button>
      <button type="button" onClick={props.onActivityRow}>
        Sidebar Activity
      </button>
      <button type="button" onClick={props.onNavigateActivity}>
        Unreachable source's Activity link
      </button>
      <button type="button" onClick={props.onNavigateSettings}>
        Sidebar Settings
      </button>
    </aside>
  ),
  SidebarToggleButton: (props: {
    onToggle: () => void;
    ref?: React.Ref<HTMLButtonElement>;
  }) => (
    <button ref={props.ref} type="button" onClick={props.onToggle}>
      Toggle sidebar
    </button>
  ),
  SidebarHeaderDivider: () => null,
}));
vi.mock("./navigation/ContextBrowser", () => ({
  ContextBrowser: (props: { currentPageId: string | null; onSelectPage: (page: { id: string }) => void }) => (
    <div data-testid="context-browser">
      <button type="button" onClick={() => props.onSelectPage({ id: "page-two" })}>Context browser second page</button>
      {props.currentPageId && <button type="button" onClick={() => props.onSelectPage({ id: props.currentPageId! })}>Reselect current page</button>}
    </div>
  ),
}));
vi.mock("./pages/WikiWorkspace", () => ({
  WikiWorkspace: (props: {
    children: React.ReactNode;
    tabs?: React.ReactNode;
    onSecondaryHost?: (node: HTMLDivElement | null) => void;
    currentPageId?: string | null;
    inventoryMode?: string;
    directoryOpenRequest?: number;
    onOpenPage: (page: { id: string; status?: string }) => void;
    onCreatePage?: () => void;
    onOpenDraft?: (draftId: string, space: string | null) => void;
    onDeletePage?: (pageId: string) => void;
    onArchiveOpenPage?: (pageId: string) => Promise<boolean>;
  }) => (
    <div data-current-page={props.currentPageId ?? "none"} data-inventory-mode={props.inventoryMode} data-directory-request={props.directoryOpenRequest ?? 0} data-testid="wiki-workspace">
      {props.tabs}{props.children}<div ref={props.onSecondaryHost} />
      {props.currentPageId && <button type="button" onClick={() => props.onOpenPage({ id: props.currentPageId! })}>Reselect current page</button>}
      <button type="button" onClick={() => props.onOpenPage({ id: "page-two" })}>Wiki directory second page</button>
      <button type="button" onClick={() => props.onOpenPage({ id: "archived-page", status: "archived" })}>Read archived page</button>
      {props.onArchiveOpenPage && <button type="button" onClick={() => void props.onArchiveOpenPage!("page-one").then(archiveHarness.handled)}>Archive first page from directory</button>}
      {props.onDeletePage && <button type="button" onClick={() => props.onDeletePage!("page-two")}>Delete second page from directory</button>}
      {props.onDeletePage && <button type="button" onClick={() => props.onDeletePage!("draft-x")}>Delete draft X from directory</button>}
      {props.onCreatePage && <button type="button" onClick={props.onCreatePage}>Create note draft</button>}
      {props.onOpenDraft && <button type="button" onClick={() => props.onOpenDraft!("draft-x", null)}>Open draft X</button>}
    </div>
  ),
}));
vi.mock("./pages/PagesOverview", () => ({
  PagesOverview: ({ onSelectPage, onBrowseArchived }: { onSelectPage: (id: string) => void; onBrowseArchived?: () => void }) => (
    <div data-testid="pages-overview">
      <button type="button" onClick={onBrowseArchived}>Browse archived notes</button>
      <button type="button" onClick={() => onSelectPage("page-two")}>
        Open second page
      </button>
    </div>
  ),
}));
vi.mock("./pages/PageDraftEditor", async () => {
  const React = await import("react");
  return { PageDraftEditor: React.forwardRef((props: {
    draftId?: string;
    space?: string | null;
    folderPath?: string;
    onBack?: () => void;
    onDraftIdentity?: (draftId: string) => void;
  }, ref) => {
    React.useImperativeHandle(ref, () => props.draftId ? null : ({
      flush: () => flushHarness.enabled ? flushHarness.flush() : Promise.resolve(true),
      getIdentity: () => flushHarness.draftIdentity,
      requestBack: async () => {},
    }));
    return (
      <div data-testid="draft-editor" data-space={props.space ?? ""} data-folder={props.folderPath ?? ""}>
        {props.draftId && <p>Unhydrated draft</p>}
        <button type="button" onClick={() => {
          flushHarness.draftIdentity = { draftId: "draft-x", version: 1 };
          props.onDraftIdentity?.("draft-x");
        }}>Report draft X identity</button>
        <button type="button" onClick={props.onBack}>Draft back</button>
      </div>
    );
  }) };
});
vi.mock("./spaces", () => ({ SpacesOverview: () => <div /> }));
vi.mock("./settings/SettingsSidebar", () => ({ default: (props: { ownLibrary?: boolean }) => <aside data-testid="settings-list">{props.ownLibrary && "About you"}</aside> }));
vi.mock("./SpaceDetail", async () => {
  const { useEffect } = await import("react");
  return { default: (props: { onRegisterFlush?: (flush: (() => Promise<boolean>) | null) => void; onBack?: () => void }) => {
    useEffect(() => {
      if (!routeFlushHarness.enabled) return;
      props.onRegisterFlush?.(routeFlushHarness.flush);
      return () => props.onRegisterFlush?.(null);
    }, [props.onRegisterFlush]);
    return <div data-testid="space-detail"><button type="button" onClick={props.onBack}>Space back</button></div>;
  } };
});
vi.mock("./SourcesView", async () => {
  const { useEffect } = await import("react");
  return { default: (props: { onRegisterFlush?: (flush: (() => Promise<boolean>) | null) => void }) => {
    useEffect(() => {
      if (!routeFlushHarness.enabled) return;
      props.onRegisterFlush?.(routeFlushHarness.flush);
      return () => props.onRegisterFlush?.(null);
    }, [props.onRegisterFlush]);
    return <div data-testid="sources-view" />;
  } };
});
vi.mock("./sources/SourceDocumentReader", async () => {
  const { useEffect } = await import("react");
  return { SourceDocumentPage: (props: { onRegisterFlush?: (flush: (() => Promise<boolean>) | null) => void }) => {
    useEffect(() => {
      if (!routeFlushHarness.enabled) return;
      props.onRegisterFlush?.(routeFlushHarness.flush);
      return () => props.onRegisterFlush?.(null);
    }, [props.onRegisterFlush]);
    return <div data-testid="source-document" />;
  } };
});
vi.mock("./ImportView", () => ({
  ImportView: () => <div data-testid="import-view" />,
}));
vi.mock("./AboutWenlanDialog", () => ({ default: () => <div /> }));
// The approval dialog has its own tests; here only that Main shows it over the page.
vi.mock("./PairingApprovalDialog", async () => {
  const { usePendingPairingCode } = await import("../../lib/pairingLink");
  return { default: () => (usePendingPairingCode() ? <div role="dialog" data-testid="pairing-dialog" /> : null) };
});
vi.mock("./RemoteAccessNotifier", () => ({ default: () => null }));

interface RenderMainProps {
  initialView?: React.ComponentProps<typeof Main>["initialView"];
  initialMemoryId?: string | null;
  initialPageId?: string | null;
  onRegisterQuitGuard?: (guard: (() => Promise<boolean>) | null) => void;
}

function renderMain(props: RenderMainProps = { initialPageId: "page-one" }, access?: TeamAccess) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const tree = (nextProps: RenderMainProps) => {
    const main = (
      <QueryClientProvider client={client}>
        <Main {...nextProps} />
      </QueryClientProvider>
    );
    return access ? <TeamAccessProvider value={access}>{main}</TeamAccessProvider> : main;
  };
  const rendered = render(tree(props));
  return {
    client,
    user: userEvent.setup(),
    ...rendered,
    rerenderMain: (nextProps: RenderMainProps) => rendered.rerender(tree(nextProps)),
  };
}

describe("Main published PageDetail navigation guards", () => {
  beforeEach(() => {
    // Most of these walk the old sidebar; a test of the new one turns it on.
    localStorage.setItem("wenlan-experiment-new-sidebar", "off");
    vi.clearAllMocks();
    vi.mocked(listShares).mockResolvedValue([]);
    vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] } as never);
    vi.mocked(teamMemberships).mockResolvedValue([]);
    vi.mocked(listPages).mockRejectedValue(new Error("page list not mocked"));
    homeHarness.retired = false;
    archiveHarness.enabled = true; archiveHarness.action.mockReset().mockResolvedValue(true); vi.mocked(toast).mockClear(); archiveHarness.handled.mockReset();
    flushHarness.enabled = false;
    flushHarness.flush.mockReset();
    routeFlushHarness.enabled = false;
    routeFlushHarness.flush.mockReset();
    flushHarness.draftIdentity = { draftId: null, version: null };
    eventListeners.clear();
  });

  afterEach(() => {
    vi.restoreAllMocks();
    clearPendingPairingCode();
  });

  it("keeps a page in the right group and waits to start a new page while the teams load", async () => {
    const scope = { teams: [], team: null, setScope: vi.fn(), teamSpaces: new Set<string>(), inScope: () => false, teamWritable: [], blocked: true, teamData: { ready: false, error: true, retry: vi.fn(), shares: undefined } };
    const group = createRef<SecondaryNoteGroupHandle>();
    render(<ScopeProvider value={scope}><SecondaryNoteGroup ref={group} host={document.body} readingPositions={new Map()} selections={new Map()} onPresenceChange={vi.fn()} onFocus={vi.fn()} onNavigationIntent={vi.fn()} onNavigate={vi.fn()} onNewPage={vi.fn()} onOpenNote={vi.fn()} onMove={vi.fn()} allocateDraftSession={() => 1} /></ScopeProvider>);
    await act(async () => { await group.current!.open({ kind: "page", pageId: "page-one" }); });
    const right = screen.getByRole("region", { name: "Right pages" });
    expect(within(right).getByTestId("page-detail")).toBeInTheDocument();
    expect(within(right).getByRole("button", { name: "New page" })).toBeDisabled();
  });

  it.each([
    [{ kind: "distill-review" }, "Review's Activity link"],
    [{ kind: "distill-review" }, "See progress on Activity"],
    [{ kind: "settings", section: "diagnostics" }, "Settings' Activity link"],
    [{ kind: "distill-review" }, "Unreachable source's Activity link"],
  ] as const)("opens Activity with its fold open from a link that promises it: %o, %s", async (initialView, link) => {
    const { user } = renderMain({ initialView });
    await user.click(await screen.findByRole("button", { name: link }));
    expect(await screen.findByTestId("activity-feed")).toHaveAttribute("data-open-background", "true");
  });

  it("opens the fold from a link while Activity is already open, each time", async () => {
    const { user } = renderMain({ initialView: { kind: "activity" } });
    const feed = await screen.findByTestId("activity-feed");
    expect(feed).toHaveAttribute("data-open-background", "false");

    await user.click(screen.getByRole("button", { name: "Unreachable source's Activity link" }));
    expect(feed).toHaveAttribute("data-open-background", "true");
    // Each click is its own arrival, so a fold closed since opens again.
    const first = feedHarness.openBackground;
    await user.click(screen.getByRole("button", { name: "Unreachable source's Activity link" }));
    expect(feedHarness.openBackground).not.toBe(first);
  });

  it("does not bring a link's open fold back with Back or Forward", async () => {
    const { user } = renderMain({ initialView: { kind: "distill-review" } });
    await user.click(await screen.findByRole("button", { name: "Review's Activity link" }));
    await user.click(screen.getByRole("button", { name: "Sidebar Wiki" }));

    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(await screen.findByTestId("activity-feed")).toHaveAttribute("data-open-background", "false");
  });

  it("does not bring a link's open fold back with Forward", async () => {
    const { user } = renderMain({ initialView: { kind: "distill-review" } });
    await user.click(await screen.findByRole("button", { name: "Review's Activity link" }));
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    await user.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(await screen.findByTestId("activity-feed")).toHaveAttribute("data-open-background", "false");
  });

  it("asks for a new visit only from the sidebar's Activity row, even while teams load", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockReturnValue(new Promise(() => {}));
    const { user } = renderMain({ initialView: { kind: "distill-review" } });
    const feed = () => screen.findByTestId("activity-feed");

    await user.click(await screen.findByRole("button", { name: "Review's Activity link" }));
    // Already there, the row opens nothing.
    await user.click(screen.getByRole("button", { name: "Sidebar Activity" }));
    expect(await feed()).toHaveAttribute("data-new-visit", "false");

    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    await user.click(await screen.findByRole("button", { name: "Sidebar Activity" }));
    expect(await feed()).toHaveAttribute("data-new-visit", "true");

    await user.click(screen.getByRole("button", { name: "Sidebar Settings" }));
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(await feed()).toHaveAttribute("data-new-visit", "false");
  });

  it.each([false, true])("leads private Activity with the asks where there is no Home, and beside a Home with the waiting vault notes (no Home: %s)", async (retired) => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    homeHarness.retired = retired;
    const { user } = renderMain({ initialView: { kind: "pages" } });
    await user.click(screen.getByRole("button", { name: "Sidebar Activity" }));
    const feed = await screen.findByTestId("activity-feed");
    await waitFor(() => expect(feed).toHaveAttribute("data-private", "true"));
    expect(feed).toHaveAttribute("data-lead", retired ? "ActivityAsks" : "LinkedVaultKept");
  });

  it("archive browse requests open the directory each time", async () => {
    const { user } = renderMain({});
    const workspace = await screen.findByTestId("wiki-workspace");
    expect(workspace).toHaveAttribute("data-directory-request", "0");
    await user.click(screen.getByRole("button", { name: "Browse archived notes" }));
    expect(workspace).toHaveAttribute("data-inventory-mode", "archived");
    expect(workspace).toHaveAttribute("data-directory-request", "1");
    await user.click(screen.getByRole("button", { name: "Browse archived notes" }));
    expect(workspace).toHaveAttribute("data-directory-request", "2");
  });

  it("archived directory navigation explicitly requests read mode", async () => {
    const { user } = renderMain({});
    await user.click(screen.getByRole("button", { name: "Read archived page" }));
    await waitFor(() => expect(screen.getByTestId("page-detail")).toHaveAttribute("data-editor-intent", "read"));
  });

  it("directory archive delegates to the current primary editor owner", async()=>{
    const {user}=renderMain();
    await user.click(screen.getByRole("button",{name:"Archive first page from directory"}));
    await waitFor(()=>expect(archiveHarness.action).toHaveBeenCalledWith("page-one"));
    expect(archiveHarness.handled).toHaveBeenCalledWith(true);
  });
  it("directory archive fails closed, with a short message, until an open editor registers its action",async()=>{
    archiveHarness.enabled=false;const {user}=renderMain();
    await user.click(screen.getByRole("button",{name:"Archive first page from directory"}));
    await waitFor(()=>expect(archiveHarness.handled).toHaveBeenCalledWith(true));
    expect(archiveHarness.action).not.toHaveBeenCalled();
    expect(toast).toHaveBeenCalledWith("This page is busy. Try again in a moment.");
  });
  it("tells the person when the open editor refuses the archive because it is busy",async()=>{
    archiveHarness.action.mockResolvedValue(false);const {user}=renderMain();
    await user.click(screen.getByRole("button",{name:"Archive first page from directory"}));
    await waitFor(()=>expect(archiveHarness.handled).toHaveBeenCalledWith(true));
    expect(toast).toHaveBeenCalledWith("This page is busy. Try again in a moment.");
  });
  it("does not swallow an archive request while a page is moving between groups",async()=>{
    flushHarness.enabled=true;
    let release!:(saved:boolean)=>void;
    flushHarness.flush.mockReturnValueOnce(new Promise<boolean>(resolve=>{release=resolve;})).mockResolvedValue(true);
    const {user}=renderMain();
    await user.pointer({keys:"[MouseRight]",target:document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')!});
    await user.click(screen.getByRole("menuitem",{name:"Move to right group"}));
    await user.click(screen.getByRole("button",{name:"Archive first page from directory"}));
    await waitFor(()=>expect(archiveHarness.handled).toHaveBeenCalledWith(true));
    expect(archiveHarness.action).not.toHaveBeenCalled();
    expect(toast).toHaveBeenCalledWith("This page is busy. Try again in a moment.");
    await act(async()=>release(true));
  });
  it("lets the list archive a page that no editor has open",async()=>{
    const {user}=renderMain({initialPageId:"page-two"});
    await user.click(screen.getByRole("button",{name:"Archive first page from directory"}));
    await waitFor(()=>expect(archiveHarness.handled).toHaveBeenCalledWith(false));
    expect(archiveHarness.action).not.toHaveBeenCalled();
    expect(toast).not.toHaveBeenCalled();
  });
  it("directory archive delegates to the independently mounted secondary editor",async()=>{
    flushHarness.enabled=true;flushHarness.flush.mockResolvedValue(true);
    const {user}=renderMain();
    await user.pointer({keys:"[MouseRight]",target:document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')!});
    await user.click(screen.getByRole("menuitem",{name:"Move to right group"}));
    await screen.findByRole("region",{name:"Right pages"});
    await user.click(screen.getByRole("button",{name:"Open second page"}));
    await user.click(screen.getByRole("button",{name:"Archive first page from directory"}));
    await waitFor(()=>expect(archiveHarness.action).toHaveBeenCalledWith("page-one"));
    expect(archiveHarness.handled).toHaveBeenCalledWith(true);
  });
  it("includes the independently mounted right editor in the quit guard", async () => {
    flushHarness.enabled = true;
    flushHarness.flush.mockResolvedValue(true);
    let quitGuard: (() => Promise<boolean>) | null = null;
    const { user } = renderMain({ initialPageId: "page-one", onRegisterQuitGuard: guard => { quitGuard = guard; } });
    await user.pointer({ keys: "[MouseRight]", target: document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')! });
    await user.click(screen.getByRole("menuitem", { name: "Move to right group" }));
    const right = await screen.findByRole("region", { name: "Right pages" });
    await user.click(screen.getByRole("button", { name: "Open second page" }));
    expect(within(right).getByRole("heading", { name: "Pending page" })).toBeInTheDocument();
    flushHarness.flush.mockResolvedValue(false);
    await act(async () => { await expect(quitGuard!()).resolves.toBe(false); });
    expect(within(right).getByRole("heading", { name: "Pending page" })).toBeInTheDocument();
    flushHarness.flush.mockResolvedValue(true);
    await act(async () => { await expect(quitGuard!()).resolves.toBe(true); });
  });

  it("waits for a source-description save before navigation and quit", async () => {
    routeFlushHarness.enabled = true;
    let settle!: (saved: boolean) => void;
    const saving = new Promise<boolean>((resolve) => { settle = resolve; });
    routeFlushHarness.flush.mockReturnValue(saving);
    let quitGuard: (() => Promise<boolean>) | null = null;
    const initialView = { kind: "source-document", file: { source: "webpage", source_id: "https://example.com", title: "Source", chunk_count: 0, last_modified: 0 } } as never;
    const { user } = renderMain({ initialView, onRegisterQuitGuard: (guard) => { quitGuard = guard; } });
    await screen.findByTestId("source-document");
    await user.click(screen.getByRole("button", { name: "Sidebar Home" }));
    expect(screen.getByTestId("source-document")).toBeInTheDocument();
    expect(routeFlushHarness.flush).toHaveBeenCalledOnce();
    const quitting = quitGuard!();
    await act(async () => settle(true));
    await expect(quitting).resolves.toBe(true);
    expect(await screen.findByTestId("pages-overview")).toBeInTheDocument();
  });

  it("keeps a Space visible and prevents quit when its identity flush fails", async () => {
    routeFlushHarness.enabled = true;
    routeFlushHarness.flush.mockResolvedValue(false);
    let quitGuard: (() => Promise<boolean>) | null = null;
    const initialView = { kind: "space", spaceId: null, spaceName: "Reading" } as never;
    const { user } = renderMain({ initialView, onRegisterQuitGuard: (guard) => { quitGuard = guard; } });
    await screen.findByTestId("space-detail");
    await user.click(screen.getByRole("button", { name: "Space back" }));
    expect(screen.getByTestId("space-detail")).toBeInTheDocument();
    await expect(quitGuard!()).resolves.toBe(false);
  });

  it("blocks Back, Escape, and tab close while a page move waits, then remains recoverable", async () => {
    flushHarness.enabled = true;
    let settle!: (saved: boolean) => void;
    const saving = new Promise<boolean>((resolve) => { settle = resolve; });
    flushHarness.flush.mockReturnValue(saving);
    let quitGuard: (() => Promise<boolean>) | null = null;
    const { user } = renderMain({ initialPageId: "page-one", onRegisterQuitGuard: guard => { quitGuard = guard; } });

    await user.pointer({ keys: "[MouseRight]", target: document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')! });
    await user.click(screen.getByRole("menuitem", { name: "Move to right group" }));
    expect(flushHarness.flush).toHaveBeenCalledOnce();

    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    fireEvent.keyDown(window, { key: "Escape" });
    await user.click(screen.getByRole("button", { name: "Close Loading page…" }));
    expect(flushHarness.flush).toHaveBeenCalledOnce();
    await act(async () => settle(true));

    const right = await screen.findByRole("region", { name: "Right pages" });
    expect(within(right).getByRole("heading", { name: "Pending page" })).toBeInTheDocument();
    await expect(quitGuard!()).resolves.toBe(true);
  });

  it("keeps an initial Page destination pending until a page move completes", async () => {
    flushHarness.enabled = true;
    let settle!: (saved: boolean) => void;
    const saving = new Promise<boolean>((resolve) => { settle = resolve; });
    flushHarness.flush.mockReturnValue(saving);
    const { user, rerenderMain } = renderMain();

    await user.pointer({ keys: "[MouseRight]", target: document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')! });
    await user.click(screen.getByRole("menuitem", { name: "Move to right group" }));
    rerenderMain({ initialPageId: "page-two" });
    expect(flushHarness.flush).toHaveBeenCalledOnce();
    expect(screen.getByText("Pending page")).toBeInTheDocument();

    await act(async () => settle(true));
    expect(await screen.findByText("Second page")).toBeInTheDocument();
  });

  it("releases a refused initial-memory request after draft flush failure", async () => {
    flushHarness.enabled = true;
    flushHarness.flush
      .mockResolvedValueOnce(false)
      .mockResolvedValue(true);
    const initialView = { kind: "page-draft" as const, space: null, sessionKey: 90 };
    const { rerenderMain } = renderMain({ initialView });

    rerenderMain({ initialView, initialMemoryId: "memory-one" });
    await waitFor(() => expect(flushHarness.flush).toHaveBeenCalledOnce());

    rerenderMain({ initialView, initialMemoryId: "memory-two" });
    await waitFor(() => expect(flushHarness.flush).toHaveBeenCalledTimes(2));
    expect(await screen.findByTestId("memory-detail")).toHaveTextContent("memory-two");
  });

  it("names a tab whose page failed to load 'couldn't be loaded', not 'no longer exists'", async () => {
    const { user } = renderMain();
    const tabs = screen.getByRole("tablist", { name: "Open pages" });
    await user.click(screen.getByRole("button", { name: "Fail page load" }));
    expect(await within(tabs).findByRole("tab", { name: "Page couldn't be loaded." })).toBeInTheDocument();
    expect(within(tabs).queryByRole("tab", { name: "This page no longer exists." })).toBeNull();
  });

  it("removes a deleted primary page from tabs and does not restore it with Forward", async () => {
    const { user } = renderMain();
    await user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
    expect(await screen.findByText("Second page")).toBeInTheDocument();
    const tabs = screen.getByRole("tablist", { name: "Open pages" });
    expect(within(tabs).getAllByRole("tab")).toHaveLength(2);

    await user.click(screen.getByRole("button", { name: "Delete current page" }));
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    expect(within(tabs).getAllByRole("tab")).toHaveLength(1);
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
  });

  it("closes a page deleted from the Wiki directory and leaves the previous page on screen", async () => {
    const { user } = renderMain();
    await user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
    expect(await screen.findByText("Second page")).toBeInTheDocument();
    const tabs = screen.getByRole("tablist", { name: "Open pages" });
    expect(within(tabs).getAllByRole("tab")).toHaveLength(2);

    await user.click(screen.getByRole("button", { name: "Delete second page from directory" }));
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    expect(within(tabs).getAllByRole("tab")).toHaveLength(1);
    expect(screen.queryByText("Second page")).toBeNull();
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
  });

  it("closes a page deleted from the Wiki directory that is open in a background tab", async () => {
    const { user } = renderMain();
    await user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
    expect(await screen.findByText("Second page")).toBeInTheDocument();
    const tabs = screen.getByRole("tablist", { name: "Open pages" });
    await user.click(within(tabs).getAllByRole("tab")[0]);
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    expect(within(tabs).getAllByRole("tab")).toHaveLength(2);

    await user.click(screen.getByRole("button", { name: "Delete second page from directory" }));
    await waitFor(() => expect(within(tabs).getAllByRole("tab")).toHaveLength(1));
    expect(screen.getByText("Pending page")).toBeInTheDocument();
  });

  it("closes a draft deleted from the Wiki directory and returns to the previous page", async () => {
    const { user } = renderMain();
    await user.click(screen.getByRole("button", { name: "Open draft X" }));
    expect(await screen.findByTestId("draft-editor")).toBeInTheDocument();
    const tabs = screen.getByRole("tablist", { name: "Open pages" });
    expect(within(tabs).getAllByRole("tab")).toHaveLength(2);

    await user.click(screen.getByRole("button", { name: "Delete draft X from directory" }));
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    expect(screen.queryByTestId("draft-editor")).toBeNull();
    expect(within(tabs).getAllByRole("tab")).toHaveLength(1);
  });

  it("closes an unhydrated secondary draft and allows quit without an editor handle", async () => {
    let quitGuard: (() => Promise<boolean>) | null = null;
    const { user } = renderMain({
      initialView: { kind: "page-draft", draftId: "missing-draft", space: null, sessionKey: 72 },
      onRegisterQuitGuard: guard => { quitGuard = guard; },
    });
    await user.pointer({ keys: "[MouseRight]", target: document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')! });
    await user.click(screen.getByRole("menuitem", { name: "Move to right group" }));
    const right = await screen.findByRole("region", { name: "Right pages" });
    expect(within(right).getByText("Unhydrated draft")).toBeInTheDocument();
    await expect(quitGuard!()).resolves.toBe(true);

    await user.click(within(right).getByRole("button", { name: "Draft back" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Right pages" })).toBeNull());
  });

  it("with the new sidebar, moves focus to the central group when the last right-hand tab closes, never to the page body", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    try {
      const { user } = renderMain({ initialPageId: "page-one" });
      await user.pointer({ keys: "[MouseRight]", target: document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')! });
      await user.click(screen.getByRole("menuitem", { name: "Move to right group" }));
      const right = await screen.findByRole("region", { name: "Right pages" });
      await user.click(within(right).getByRole("button", { name: /^Close / }));
      await waitFor(() => expect(screen.queryByRole("region", { name: "Right pages" })).toBeNull());
      expect(document.body).not.toHaveFocus();
      expect(document.activeElement?.closest('[data-note-tab-group="primary"]')).not.toBeNull();
    } finally { localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("with the new sidebar off, leaves focus where it falls when the last right-hand tab closes, as before", async () => {
    const { user } = renderMain({ initialPageId: "page-one" });
    await user.pointer({ keys: "[MouseRight]", target: document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')! });
    await user.click(screen.getByRole("menuitem", { name: "Move to right group" }));
    const right = await screen.findByRole("region", { name: "Right pages" });
    await user.click(within(right).getByRole("button", { name: /^Close / }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Right pages" })).toBeNull());
    expect(document.body).toHaveFocus();
  });

  const moveToRightGroup = async (user: ReturnType<typeof userEvent.setup>) => {
    await user.pointer({ keys: "[MouseRight]", target: document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')! });
    await user.click(screen.getByRole("menuitem", { name: "Move to right group" }));
    return screen.findByRole("region", { name: "Right pages" });
  };

  const listed = (id: string, storage_path: string) => ({
    id, title: id, content: "", summary: null, entity_id: null, domain: null, space: "Team B", storage_path,
    source_memory_ids: [], version: 1, status: "active", creation_kind: "authored", review_status: "unconfirmed",
    created_at: "", last_compiled: "", last_modified: "",
  });
  const teamShares = (...targets: string[]) => targets.map((target) => ({ kind: "space", target, host: "https://team.example.com", team: { id: "t1", name: "Acme" }, read_only: false }) as never);
  // Opens page-two in the central group and page-one in the right one, then starts a New page from each.
  const newPagesFromBothGroups = async (initialView: RenderMainProps["initialView"], access?: TeamAccess) => {
    const { user } = renderMain({ initialView }, access);
    await user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
    const central = document.querySelector<HTMLElement>('[data-note-tab-group="primary"]')!;
    await user.pointer({ keys: "[MouseRight]", target: within(central).getAllByRole("tab")[0]! });
    await user.click(screen.getByRole("menuitem", { name: "Move to right group" }));
    const right = await screen.findByRole("region", { name: "Right pages" });
    await waitFor(() => expect(within(central).getByRole("button", { name: "New page" })).toBeEnabled());
    await user.click(within(right).getByRole("button", { name: "New page" }));
    const fromRight = await within(right).findByTestId("draft-editor");
    await user.click(within(central).getByRole("button", { name: "New page" }));
    await waitFor(() => expect(screen.getAllByTestId("draft-editor")).toHaveLength(2));
    const fromCentral = screen.getAllByTestId("draft-editor").find((editor) => !right.contains(editor))!;
    return { fromRight, fromCentral };
  };

  it("on a team's side, the right group's New page opens in the team's writable Space", async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team Space"));
    try {
      const { user } = renderMain({ initialPageId: "page-one" });
      const right = await moveToRightGroup(user);
      await waitFor(() => expect(within(right).getByRole("button", { name: "New page" })).toBeEnabled());
      await user.click(within(right).getByRole("button", { name: "New page" }));
      expect(await within(right).findByTestId("draft-editor")).toHaveAttribute("data-space", "Team Space");
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it.each([["on a team's side", false, "Acme/Team B/Docs"], ["in the team browser", true, "Team B/Docs"]])("%s, the right group's New page opens in the central one's Space at its root, not in the folder open", async (_name, browser, folder) => {
    if (!browser) localStorage.setItem("wenlan-scope", "team:t1");
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(browser ? [] : teamShares("Team A", "Team B"));
    const access = browser ? teamAccessFor({ member_id: "m", name: "Ari", spaces: [{ space: "Team A", access: "write" }, { space: "Team B", access: "write" }] }) : undefined;
    vi.mocked(listPages).mockImplementation(async (status) => status === "active" ? [listed("page-one", "Notes/page-one.md"), listed("page-two", `${folder}/page-two.md`)] as never : []);
    try {
      const { fromRight, fromCentral } = await newPagesFromBothGroups({ kind: "page", pageId: "page-one" }, access);
      expect(fromRight).toHaveAttribute("data-space", "Team A");
      expect(fromRight).toHaveAttribute("data-folder", "");
      expect(fromCentral.dataset.space).toBe("Team A");
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("in the team browser, the central New page takes the open folder as before, while the right one starts at the root", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listPages).mockImplementation(async (status) => status === "active" ? [listed("page-one", "page-one.md"), listed("page-two", "page-two.md")] as never : []);
    const access = teamAccessFor({ member_id: "m", name: "Ari", spaces: [{ space: "Team A", access: "write" }, { space: "Team B", access: "write" }] });
    try {
      const { fromRight, fromCentral } = await newPagesFromBothGroups({ kind: "page", pageId: "page-one", inventoryScope: "folder:Team B/Docs" }, access);
      expect(fromCentral).toHaveAttribute("data-space", "Team A");
      expect(fromCentral).toHaveAttribute("data-folder", "Team B/Docs");
      expect(fromRight).toHaveAttribute("data-space", "Team A");
      expect(fromRight).toHaveAttribute("data-folder", "");
    } finally { localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("in the team browser, New page from a Beta draft opened while browsing Alpha/Docs starts in Alpha, as before", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    const access = teamAccessFor({ member_id: "m", name: "Ari", spaces: [{ space: "Alpha", access: "write" }, { space: "Beta", access: "write" }] });
    try {
      const { user } = renderMain({ initialView: { kind: "page-draft", draftId: "draft-beta", space: "Beta", inventoryScope: "folder:Alpha/Docs" } }, access);
      expect(await screen.findByTestId("draft-editor")).toHaveAttribute("data-space", "Beta");
      const create = within(document.querySelector<HTMLElement>('[data-note-tab-group="primary"]')!).getByRole("button", { name: "New page" });
      await waitFor(() => expect(create).toBeEnabled());
      await user.click(create);
      await waitFor(() => expect(screen.getByTestId("draft-editor")).toHaveAttribute("data-space", "Alpha"));
      expect(screen.getByTestId("draft-editor")).toHaveAttribute("data-folder", "Alpha/Docs");
    } finally { localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("a restored blank Private draft opened on a team's side is reopened, not copied into a second tab", async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    try {
      const { user } = renderMain({ initialView: { kind: "page-draft", space: null, folderPath: "Personal/Docs" } });
      const central = document.querySelector<HTMLElement>('[data-note-tab-group="primary"]')!;
      await waitFor(() => expect(within(central).getByRole("button", { name: "New page" })).toBeEnabled());
      expect(within(central).getAllByRole("tab")).toHaveLength(1);
      await user.click(within(central).getAllByRole("tab")[0]!);
      expect(within(central).getAllByRole("tab")).toHaveLength(1);
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  const pickSide = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
    await user.click(await screen.findByRole("button", { name: /^Showing .*Switch$/ }));
    await user.click(screen.getByRole("menuitemradio", { name: new RegExp(`${name}$`) }));
  };

  it("UX-ACT-6 each side keeps its own tabs, in both groups, opens a new team on Activity, and gives them back on return", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    try {
      const { user } = renderMain({ initialPageId: "page-one" });
      await user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
      await moveToRightGroup(user);
      expect(screen.getAllByTestId("page-detail")).toHaveLength(2);
      await pickSide(user, "Acme");
      await waitFor(() => expect(screen.queryByTestId("page-detail")).toBeNull());
      expect(screen.queryByRole("region", { name: "Right pages" })).toBeNull();
      expect(screen.queryByRole("tab", { name: /page/i })).toBeNull();
      // A team shown for the first time in this window opens on its Activity.
      expect(await screen.findByTestId("activity-feed")).toBeInTheDocument();
      const shell = document.querySelector<HTMLElement>(".memory-shell")!;
      expect(shell.dataset.side).toBe("team");
      await user.click(screen.getByRole("button", { name: "Sidebar Wiki" }));
      await waitFor(() => expect(screen.queryByTestId("activity-feed")).toBeNull());
      await pickSide(user, "Private");
      await screen.findByRole("region", { name: "Right pages" });
      expect(screen.getAllByTestId("page-detail")).toHaveLength(2);
      expect(screen.queryByTestId("activity-feed")).toBeNull();
      expect(shell.dataset.side).toBeUndefined();
      // Shown before in this window: the team goes back to what it showed.
      await pickSide(user, "Acme");
      await waitFor(() => expect(screen.queryAllByTestId("page-detail")).toHaveLength(0));
      expect(screen.queryByTestId("activity-feed")).toBeNull();
      expect(shell.dataset.side).toBe("team");
      await pickSide(user, "Private");
      expect(await screen.findAllByTestId("page-detail")).toHaveLength(2);
      // The review list holds Private's items: opened from the menu bar panel
      // on a team's side, the window goes to Private first, and Back returns
      // to what Private showed.
      await pickSide(user, "Acme");
      await waitFor(() => expect(shell.dataset.side).toBe("team"));
      act(() => eventListeners.get("tray-panel-navigate")?.({ payload: { kind: "review" } }));
      expect(await screen.findByRole("button", { name: "Review's Activity link" })).toBeInTheDocument();
      expect(shell.dataset.side).toBeUndefined();
      await screen.findByRole("button", { name: /^Showing Private/ });
      await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
      expect(await screen.findAllByTestId("page-detail")).toHaveLength(2);
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  }, 15_000);

  const openReviewFromTray = () => act(() => eventListeners.get("tray-panel-navigate")?.({ payload: { kind: "review" } }));
  const reviewShown = () => screen.findByRole("button", { name: "Review's Activity link" });

  const teamsLater = () => {
    let answer!: (shares: never) => void;
    vi.mocked(listShares).mockReturnValueOnce(new Promise((resolve) => { answer = resolve; }));
    return () => act(async () => answer(teamShares("Team A") as never));
  };

  it("the review list showing when the teams arrive ends on Private, with the team's tabs kept", () => sideTest(async () => {
    const first = renderMain({ initialPageId: "page-one" });
    await pickSide(first.user, "Acme");
    await screen.findByTestId("activity-feed");
    await first.user.click(screen.getByRole("button", { name: "Sidebar Wiki" }));
    await first.user.click(await screen.findByRole("button", { name: "Wiki directory second page" }));
    await screen.findByRole("heading", { name: "Second page" });
    first.unmount();
    const teamsArrive = teamsLater();
    const user = userEvent.setup();
    renderMain({});
    await waitFor(() => expect(eventListeners.has("tray-panel-navigate")).toBe(true));
    openReviewFromTray();
    await teamsArrive();
    expect(await reviewShown()).toBeInTheDocument();
    await screen.findByRole("button", { name: /^Showing Private/ });
    expect(screen.queryByTestId("activity-feed")).toBeNull();
    await pickSide(user, "Acme");
    expect(await screen.findByRole("heading", { name: "Second page" })).toBeInTheDocument();
  }));

  it("a person who moved on before the teams arrive stays where they are", () => sideTest(async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    const teamsArrive = teamsLater();
    renderMain({});
    await waitFor(() => expect(eventListeners.has("tray-panel-navigate")).toBe(true));
    openReviewFromTray();
    act(() => eventListeners.get("tray-panel-navigate")?.({ payload: { kind: "page", pageId: "page-one" } }));
    await teamsArrive();
    await waitFor(() => expect(document.querySelector<HTMLElement>(".memory-shell")!.dataset.side).toBe("team"));
    expect(await screen.findByTestId("page-detail")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Review's Activity link" })).toBeNull();
  }));

  it("See why opens Private also when the teams arrive after it", () => sideTest(async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    const teamsArrive = teamsLater();
    renderMain({});
    await waitFor(() => expect(eventListeners.has("tray-panel-navigate")).toBe(true));
    act(() => eventListeners.get("tray-panel-navigate")?.({ payload: { kind: "activity" } }));
    await teamsArrive();
    await waitFor(() => expect(screen.getByTestId("activity-feed").dataset).toMatchObject({ private: "true", openBackground: "true" }));
  }));

  it.each(["already there", "arrives later"])("UX-CHAT-25 a link to a waiting rule change opens it on Private when the team's side %s", (when) => sideTest(async () => {
    webTest.web = true;
    webTest.openChanges = [];
    localStorage.setItem("wenlan-scope", "team:t1");
    let view: ReturnType<typeof renderMain>;
    try {
      const follow = () => { window.history.replaceState(null, "", "#/rule-change/ab12"); window.dispatchEvent(new HashChangeEvent("hashchange")); };
      if (when === "already there") {
        view = renderMain({});
        await waitFor(() => expect(document.querySelector<HTMLElement>(".memory-shell")!.dataset.side).toBe("team"));
        act(follow);
      } else {
        const teamsArrive = teamsLater();
        follow();
        view = renderMain({});
        await teamsArrive();
      }
      await screen.findByRole("button", { name: /^Showing Private/ });
      expect(await screen.findByRole("heading", { name: "Rules" })).toBeInTheDocument();
      expect(webTest.openChanges).toContain("ab12");
      // The list never loads here, so the change is still unopened: going to the
      // team and back must not open it then, and the team keeps its own screen.
      expect(webTest.openChanges[webTest.openChanges.length - 1]).toBe("ab12");
      const { user } = view;
      await pickSide(user, "Acme");
      await waitFor(() => expect(document.querySelector<HTMLElement>(".memory-shell")!.dataset.side).toBe("team"));
      expect(screen.queryByRole("heading", { name: "Rules" })).toBeNull();
      await pickSide(user, "Private");
      expect(await screen.findByRole("heading", { name: "Rules" })).toBeInTheDocument();
      expect(webTest.openChanges[webTest.openChanges.length - 1]).toBeUndefined();
    } finally { webTest.web = false; }
  }));

  it("the panel's See why opens the background work on Private", () => sideTest(async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    const { user } = renderMain({ initialView: { kind: "activity" } });
    await waitFor(() => expect(document.querySelector<HTMLElement>(".memory-shell")!.dataset.side).toBe("team"));
    act(() => eventListeners.get("tray-panel-navigate")?.({ payload: { kind: "activity" } }));
    await waitFor(() => expect(screen.getByTestId("activity-feed").dataset).toMatchObject({ private: "true", openBackground: "true" }));
    // The team still shows the Activity it was on.
    await pickSide(user, "Acme");
    await waitFor(() => expect(document.querySelector<HTMLElement>(".memory-shell")!.dataset.side).toBe("team"));
    expect(screen.getByTestId("activity-feed").dataset).toMatchObject({ private: "false", openBackground: "false" });
  }));

  it("Back leaves the review list at once when Private already showed it", () => sideTest(async () => {
    const { user } = renderMain({ initialView: { kind: "distill-review" } });
    await reviewShown();
    await user.click(screen.getByRole("button", { name: "Review's Activity link" }));
    await screen.findByTestId("activity-feed");
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    await reviewShown();
    await pickSide(user, "Acme");
    await waitFor(() => expect(document.querySelector<HTMLElement>(".memory-shell")!.dataset.side).toBe("team"));
    openReviewFromTray();
    await screen.findByRole("button", { name: /^Showing Private/ });
    await reviewShown();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Review's Activity link" })).toBeNull());
    // From Settings on a team, too: Private showed the list when it was left.
    openReviewFromTray();
    await reviewShown();
    await pickSide(user, "Acme");
    await user.click(screen.getByRole("button", { name: "Sidebar Settings" }));
    await screen.findByTestId("settings-page");
    openReviewFromTray();
    await screen.findByRole("button", { name: /^Showing Private/ });
    await reviewShown();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Review's Activity link" })).toBeNull());
  }));

  it("a refresh on a team's side gives Private back its own tabs and the one it showed, and shows none of them on the team", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    try {
      const first = renderMain({ initialPageId: "page-one" });
      await first.user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
      expect(await screen.findByRole("heading", { name: "Second page" })).toBeInTheDocument();
      await pickSide(first.user, "Acme");
      await waitFor(() => expect(screen.queryByTestId("page-detail")).toBeNull());
      first.unmount();
      const user = userEvent.setup();
      renderMain({});
      await screen.findByRole("button", { name: /^Showing Acme/ });
      expect(screen.queryByTestId("page-detail")).toBeNull();
      expect(screen.queryByRole("tab", { name: /page/i })).toBeNull();
      await pickSide(user, "Private");
      expect(await screen.findByRole("heading", { name: "Second page" })).toBeInTheDocument();
      const tabs = within(document.querySelector<HTMLElement>('[data-note-tab-group="primary"]')!).getAllByRole("tab");
      expect(tabs).toHaveLength(2);
      expect(tabs.map((tab) => tab.getAttribute("aria-selected"))).toEqual(["false", "true"]);
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  const sideTest = async (body: () => Promise<void>) => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    try { await body(); } finally { setExampleWikiActive(false); localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  };
  const primaryTabs = () => within(document.querySelector<HTMLElement>('[data-note-tab-group="primary"]')!).getAllByRole("tab");
  /** Private with two page tabs, the team with one, and the window back on Private. */
  const tabsOnBothSides = async () => {
    const first = renderMain({ initialPageId: "page-one" });
    await first.user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
    expect(await screen.findByRole("heading", { name: "Second page" })).toBeInTheDocument();
    await pickSide(first.user, "Acme");
    await screen.findByTestId("activity-feed");
    await first.user.click(screen.getByRole("button", { name: "Sidebar Wiki" }));
    await first.user.click(await screen.findByRole("button", { name: "Wiki directory second page" }));
    await screen.findByRole("heading", { name: "Second page" });
    await pickSide(first.user, "Private");
    await waitFor(() => expect(primaryTabs()).toHaveLength(2));
    return first;
  };

  it("UX-HOME-8: a refresh with nothing touched stays on Private with its page, though another window chose a team since", () => sideTest(async () => {
    const first = renderMain({ initialPageId: "page-two" });
    expect(await screen.findByRole("heading", { name: "Second page" })).toBeInTheDocument();
    await screen.findByRole("button", { name: /^Showing Private/ });
    first.unmount();
    localStorage.setItem("wenlan-scope", "team:t1");
    renderMain({});
    await screen.findByRole("button", { name: /^Showing Private/ });
    expect(await screen.findByRole("heading", { name: "Second page" })).toBeInTheDocument();
  }));

  it("UX-HOME-8: a refresh gives this window its own side back, not the team another window chose since", () => sideTest(async () => {
    (await tabsOnBothSides()).unmount();
    localStorage.setItem("wenlan-scope", "team:t1");
    renderMain({});
    await screen.findByRole("button", { name: /^Showing Private/ });
    expect(await screen.findByRole("heading", { name: "Second page" })).toBeInTheDocument();
    expect(primaryTabs()).toHaveLength(2);
    expect(screen.queryByTestId("activity-feed")).toBeNull();
  }));

  it("UX-YOU-4 a refreshed team window never shows About you, though another window chose Private since", () => sideTest(async () => {
    const first = renderMain({ initialPageId: "page-one" });
    await pickSide(first.user, "Acme");
    await screen.findByRole("button", { name: /^Showing Acme/ });
    first.unmount();
    localStorage.setItem("wenlan-scope", "private");
    let answer!: (shares: ReturnType<typeof teamShares>) => void;
    vi.mocked(listShares).mockReturnValue(new Promise((resolve) => { answer = resolve; }) as never);
    renderMain({ initialView: { kind: "settings", section: "about-you" } as never });
    const list = await screen.findByTestId("settings-list");
    expect(list).toBeEmptyDOMElement();
    await act(async () => { answer(teamShares("Team A")); });
    await waitFor(() => expect(localStorage.getItem("wenlan-scope")).toBe("team:t1"));
    expect(screen.getByTestId("settings-list")).toBeEmptyDOMElement();
  }));

  it("UX-YOU-4 a refreshed Private window keeps About you while the teams load", () => sideTest(async () => {
    localStorage.setItem("wenlan-scope", "private");
    vi.mocked(listShares).mockReturnValue(new Promise(() => {}) as never);
    renderMain({ initialView: { kind: "settings", section: "about-you" } as never });
    expect(await screen.findByTestId("settings-list")).toHaveTextContent("About you");
  }));

  it("a page deleted since a refresh leaves no tab on the side set aside", () => sideTest(async () => {
    const first = await tabsOnBothSides();
    await pickSide(first.user, "Acme");
    await screen.findByRole("button", { name: /^Showing Acme/ });
    first.unmount();
    vi.mocked(listPages).mockResolvedValue([{ ...listed("page-one", "one.md"), space: null }] as never);
    const { user } = renderMain({});
    await pickSide(user, "Private");
    await waitFor(() => expect(primaryTabs()).toHaveLength(1));
  }));

  it("UX-HOME-8: one press of Back moves to another screen after a refresh when the page between was deleted", async () => {
    // Activity, then Home, then a page deleted since, and Home showing again:
    // dropping that page must not leave Home as the nearest screen behind Home.
    rememberCurrentView({ kind: "home" });
    rememberBack([{ kind: "activity" }, { kind: "home" }, { kind: "page", pageId: "page-two" }]);
    vi.mocked(listPages).mockResolvedValue([{ ...listed("page-one", "one.md"), space: null }] as never);
    const { user } = renderMain({});
    await waitFor(() => expect(sessionStorage.getItem(BACK_STORAGE_KEY)).not.toContain("page-two"));
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(await screen.findByTestId("activity-feed")).toBeInTheDocument();
  });

  it("a team gone since a refresh keeps no tabs, and shows none on Private", () => sideTest(async () => {
    const first = await tabsOnBothSides();
    await pickSide(first.user, "Acme");
    await screen.findByRole("button", { name: /^Showing Acme/ });
    first.unmount();
    vi.mocked(listShares).mockResolvedValue([]);
    renderMain({});
    expect(await screen.findByRole("heading", { name: "Second page" })).toBeInTheDocument();
    await waitFor(() => expect(primaryTabs()).toHaveLength(2));
    expect(screen.queryByRole("button", { name: /^Showing Acme/ })).toBeNull();
  }));

  it("a team set aside that is gone after a refresh can't be opened, and Private keeps its own tabs", () => sideTest(async () => {
    (await tabsOnBothSides()).unmount();
    vi.mocked(listShares).mockResolvedValue([]);
    renderMain({});
    expect(await screen.findByRole("heading", { name: "Second page" })).toBeInTheDocument();
    await waitFor(() => expect(primaryTabs()).toHaveLength(2));
    expect(screen.queryByRole("button", { name: /^Showing Acme/ })).toBeNull();
    expect(screen.queryByRole("menuitemradio", { name: /Acme$/ })).toBeNull();
  }));

  it("with the new sidebar turned off, no side is kept, so a team chosen in the old sidebar stays after a refresh", () => sideTest(async () => {
    (await tabsOnBothSides()).unmount();
    // The switch shows after a reload.
    localStorage.setItem("wenlan-experiment-new-sidebar", "off");
    forgetLoadedExperiments();
    const old = renderMain({});
    await screen.findByRole("heading", { name: "Second page" });
    await waitFor(() => expect(sessionStorage.getItem(PARKED_SIDES_STORAGE_KEY)).toBeNull());
    old.unmount();
    // A team chosen in the old sidebar, then the new one turned on again.
    localStorage.setItem("wenlan-scope", "team:t1");
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    forgetLoadedExperiments();
    renderMain({});
    expect(await screen.findByRole("button", { name: /^Showing Acme/ })).toBeInTheDocument();
    await act(() => new Promise(resolve => setTimeout(resolve, 50)));
    expect(screen.getByRole("button", { name: /^Showing Acme/ })).toBeInTheDocument();
  }));

  it("the example's empty team list drops no team's tabs", () => sideTest(async () => {
    // Every answer is a new object, as from the daemon.
    vi.mocked(teamStatus).mockImplementation(async () => ({ members: [], spaces: [] }) as never);
    const { user, client } = await tabsOnBothSides();
    // As the example's switch does: every read is reset on the way in and out.
    // The example has no teams; on the way out the person's own come a moment later.
    vi.mocked(listShares).mockResolvedValue([]);
    act(() => { setExampleWikiActive(true); void client.resetQueries(); });
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Showing/ })).toBeNull());
    let teamsBack!: () => void;
    vi.mocked(listShares).mockReturnValue(new Promise(resolve => { teamsBack = () => resolve(teamShares("Team A")); }));
    act(() => { setExampleWikiActive(false); void client.resetQueries(); });
    await act(() => new Promise(resolve => setTimeout(resolve, 50)));
    act(() => teamsBack());
    await pickSide(user, "Acme");
    expect(await screen.findByRole("heading", { name: "Second page" })).toBeInTheDocument();
    expect(screen.queryByTestId("activity-feed")).toBeNull();
  }));

  it("Back on Private after a visit to a team ends where it did, not on the team's Activity", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    flushHarness.enabled = true;
    flushHarness.flush.mockResolvedValue(true);
    try {
      const { user } = renderMain({ initialPageId: "page-one" });
      await screen.findByTestId("page-detail");
      await pickSide(user, "Acme");
      expect(await screen.findByTestId("activity-feed")).toBeInTheDocument();
      await pickSide(user, "Private");
      await screen.findByTestId("page-detail");
      await user.click(screen.getByRole("button", { name: "PageDetail back" }));
      await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)); });
      expect(screen.queryByTestId("activity-feed")).toBeNull();
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it.each([
    ["Private shown before", true],
    ["an app start on the team", false],
  ])("leaving a team through Settings (%s), Back opens Private's own screen, not Activity", async (_, privateFirst) => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    if (!privateFirst) localStorage.setItem("wenlan-scope", "team:t1");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    try {
      const { user, client } = renderMain(privateFirst ? { initialPageId: "page-one" } : {});
      if (privateFirst) {
        await screen.findByTestId("page-detail");
        await pickSide(user, "Acme");
      }
      expect(await screen.findByTestId("activity-feed")).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Sidebar Settings" }));
      await screen.findByTestId("settings-page");
      // Leaving the team in Settings puts the person back on Private.
      vi.mocked(listShares).mockResolvedValue([]);
      await act(async () => { await client.invalidateQueries(); });
      // Written once the tabs have followed to Private; Settings itself shows no side to wait for.
      await waitFor(() => expect(localStorage.getItem("wenlan-scope")).toBe("private"));
      fireEvent.click(screen.getByRole("button", { name: "Settings back" }));
      await waitFor(() => expect(screen.queryByTestId("settings-page")).toBeNull());
      if (privateFirst) expect(screen.getByTestId("page-detail")).toBeInTheDocument();
      expect(screen.queryByTestId("activity-feed")).toBeNull();
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("an app start on a team opens its Activity, while a link or Private opens as before", async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    try {
      const { unmount } = renderMain({});
      expect(await screen.findByTestId("activity-feed")).toBeInTheDocument();
      unmount();
      const link = renderMain({ initialPageId: "page-one" });
      expect(await screen.findByTestId("page-detail")).toBeInTheDocument();
      expect(screen.queryByTestId("activity-feed")).toBeNull();
      // A refresh of this browser tab keeps what it showed (UX-HOME-8).
      link.unmount();
      const refreshed = renderMain({});
      expect(await screen.findByTestId("page-detail")).toBeInTheDocument();
      expect(screen.queryByTestId("activity-feed")).toBeNull();
      // Also when what it showed was the team's home.
      refreshed.unmount();
      rememberCurrentView({ kind: "home" });
      renderMain({});
      await screen.findByRole("button", { name: /^Showing Acme/ });
      await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)); });
      expect(screen.queryByTestId("activity-feed")).toBeNull();
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("with the new sidebar off, an app start on a team opens as before and wears no team tint", async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    try {
      renderMain({});
      await screen.findByRole("button", { name: /^Showing Acme/ });
      await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)); });
      expect(screen.queryByTestId("activity-feed")).toBeNull();
      expect(document.querySelector<HTMLElement>(".memory-shell")!.dataset.side).toBeUndefined();
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("a new page in the right group comes back with the draft its save made", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    flushHarness.enabled = true;
    flushHarness.flush.mockResolvedValue(true);
    try {
      const { user } = renderMain({ initialPageId: "page-one" });
      const right = await moveToRightGroup(user);
      await waitFor(() => expect(within(right).getByRole("button", { name: "New page" })).toBeEnabled());
      await user.click(within(right).getByRole("button", { name: "New page" }));
      await within(right).findByTestId("draft-editor");
      flushHarness.draftIdentity = { draftId: "draft-right", version: 1 };
      await pickSide(user, "Acme");
      await waitFor(() => expect(screen.queryByTestId("draft-editor")).toBeNull());
      await pickSide(user, "Private");
      expect(await screen.findByTestId("draft-editor")).toHaveTextContent("Unhydrated draft");
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("a page deleted while its side was set aside does not come back with it", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    try {
      const { user } = renderMain({ initialPageId: "page-one" });
      await user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
      await pickSide(user, "Acme");
      await waitFor(() => expect(screen.queryByTestId("page-detail")).toBeNull());
      await user.click(screen.getByRole("button", { name: "Sidebar Wiki" }));
      await user.click(await screen.findByRole("button", { name: "Delete second page from directory" }));
      await pickSide(user, "Private");
      expect(await screen.findByTestId("page-detail")).toHaveTextContent("Pending page");
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("a team that becomes the shown side by itself does not take the tabs when their save is refused", async () => {
    // Chosen last time, but not loaded yet: it joins the window late.
    localStorage.setItem("wenlan-scope", "team:t1");
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue([]);
    flushHarness.enabled = true;
    flushHarness.flush.mockResolvedValue(false);
    try {
      const { client } = renderMain({ initialPageId: "page-one" });
      const central = document.querySelector<HTMLElement>('[data-note-tab-group="primary"]')!;
      await waitFor(() => expect(within(central).getByRole("button", { name: "New page" })).toBeEnabled());
      vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
      await act(async () => { await client.invalidateQueries(); });
      await waitFor(() => expect(flushHarness.flush).toHaveBeenCalled());
      expect(await screen.findByRole("button", { name: "Showing Private. Switch" })).toBeInTheDocument();
      expect(screen.getByTestId("page-detail")).toBeInTheDocument();
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("a team that starts while Settings is open leaves Settings open", async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue([]);
    try {
      const { client } = renderMain({ initialView: { kind: "settings", section: "team" } as never });
      const settings = await screen.findByTestId("settings-page");
      await waitFor(() => expect(client.isFetching()).toBe(0));
      localStorage.removeItem("wenlan-scope");
      vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
      await act(async () => { await client.invalidateQueries(); });
      // Written again once the tabs have followed to the team.
      await waitFor(() => expect(localStorage.getItem("wenlan-scope")).toBe("team:t1"));
      expect(settings).toBeInTheDocument();
      // Settings keeps its own untinted sidebar, so the strip above it stays untinted too.
      expect(document.querySelector<HTMLElement>(".memory-shell")!.dataset.side).toBeUndefined();
      // Back from Settings opens the new team's Activity, not Private's last screen.
      fireEvent.click(screen.getByRole("button", { name: "Settings back" }));
      expect(await screen.findByTestId("activity-feed")).toBeInTheDocument();
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("a refused save keeps the person on the side they are on", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    flushHarness.enabled = true;
    flushHarness.flush.mockResolvedValue(false);
    try {
      const { user } = renderMain({ initialPageId: "page-one" });
      await pickSide(user, "Acme");
      await waitFor(() => expect(flushHarness.flush).toHaveBeenCalled());
      expect(screen.getByTestId("page-detail")).toBeInTheDocument();
      expect(localStorage.getItem("wenlan-scope")).not.toBe("team:t1");
    } finally { localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("the right group's New page starts at the root, while the central one takes the browsed folder", async () => {
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listPages).mockImplementation(async (status) => status === "active" ? [listed("page-one", "page-one.md"), listed("page-two", "page-two.md")] as never : []);
    try {
      const { fromRight, fromCentral } = await newPagesFromBothGroups({ kind: "page", pageId: "page-one", inventoryScope: "folder:Browsed" });
      expect(fromCentral).toHaveAttribute("data-folder", "Browsed");
      expect(fromRight).toHaveAttribute("data-folder", "");
    } finally { localStorage.removeItem("wenlan-experiment-new-sidebar"); }
  });

  it("on a team's side with no Space this person may write in, neither group's New page starts a Private draft", async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockResolvedValue([{ kind: "space", target: "Team A", host: "https://team.example.com", team: { id: "t1", name: "Acme" }, read_only: true }] as never);
    const error = vi.spyOn(toast, "error");
    try {
      const { user } = renderMain({ initialPageId: "page-one" });
      const right = await moveToRightGroup(user);
      const central = document.querySelector<HTMLElement>('[data-note-tab-group="primary"]')!;
      await waitFor(() => expect(within(central).getByRole("button", { name: "New page" })).toBeEnabled());
      await user.click(within(right).getByRole("button", { name: "New page" }));
      await user.click(within(central).getByRole("button", { name: "New page" }));
      expect(screen.queryByTestId("draft-editor")).toBeNull();
      expect(error).toHaveBeenCalledTimes(2);
      expect(error).toHaveBeenCalledWith("You can’t create pages in this team.", { id: "team-new-page" });
    } finally {
      error.mockRestore();
      localStorage.removeItem("wenlan-scope"); localStorage.removeItem("wenlan-experiment-new-sidebar");
    }
  });

  it("with the new sidebar off, the right group's New page starts a draft with no Space and no folder, as before", async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    vi.mocked(listShares).mockResolvedValue(teamShares("Team A"));
    vi.mocked(listPages).mockImplementation(async (status) => status === "active" ? [listed("page-one", "Notes/page-one.md"), listed("page-two", "Docs/page-two.md")] as never : []);
    try {
      const { fromRight, fromCentral } = await newPagesFromBothGroups({ kind: "page", pageId: "page-one", inventoryScope: "folder:Browsed" });
      expect(fromCentral).toHaveAttribute("data-space", "Team A");
      expect(fromRight).toHaveAttribute("data-space", "");
      expect(fromRight).toHaveAttribute("data-folder", "");
    } finally { localStorage.removeItem("wenlan-scope"); }
  });

  it("moves focus into the central group's content when its Home is gone and New page waits for the teams", async () => {
    homeHarness.retired = true;
    localStorage.setItem("wenlan-experiment-new-sidebar", "on");
    vi.mocked(listShares).mockImplementation(() => new Promise(() => undefined));
    const content = document.createElement("div");
    content.id = "wiki-note-content";
    document.body.append(content);
    try {
      const { user } = renderMain({ initialPageId: "page-one" });
      await user.pointer({ keys: "[MouseRight]", target: document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')! });
      await user.click(screen.getByRole("menuitem", { name: "Move to right group" }));
      const right = await screen.findByRole("region", { name: "Right pages" });
      await user.click(within(right).getByRole("button", { name: /^Close / }));
      await waitFor(() => expect(screen.queryByRole("region", { name: "Right pages" })).toBeNull());
      const primary = document.querySelector('[data-note-tab-group="primary"]')!;
      expect(within(primary as HTMLElement).queryByRole("button", { name: "Home" })).toBeNull();
      expect(within(primary as HTMLElement).getByRole("button", { name: "New page" })).toBeDisabled();
      expect(document.body).not.toHaveFocus();
      expect(content).toHaveFocus();
    } finally {
      content.remove();
      localStorage.removeItem("wenlan-experiment-new-sidebar");
    }
  });

  it("routes a newly saved draft identity to its current owner without mounting a second editor", async () => {
    const { user } = renderMain({
      initialView: { kind: "page-draft", space: null, sessionKey: 81 },
    });
    await user.click(screen.getByRole("button", { name: "Report draft X identity" }));
    await user.pointer({ keys: "[MouseRight]", target: document.querySelector<HTMLElement>('[data-note-tab-group="primary"] [role="tab"][aria-selected="true"]')! });
    await user.click(screen.getByRole("menuitem", { name: "Move to right group" }));
    const right = await screen.findByRole("region", { name: "Right pages" });
    const ownerEditor = within(right).getByTestId("draft-editor");

    await user.click(screen.getByRole("button", { name: "Open draft X" }));
    expect(screen.getAllByTestId("draft-editor")).toHaveLength(1);
    expect(within(right).getByTestId("draft-editor")).toBe(ownerEditor);
  });

  it("records a guarded root exit from an initial Page and restores it with Forward", async () => {
    flushHarness.enabled = true;
    let settle!: (saved: boolean) => void;
    flushHarness.flush.mockImplementation(() => new Promise((resolve) => { settle = resolve; }));
    const { user } = renderMain();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
    await act(async () => settle(true));
    expect(screen.getByTestId("pages-overview")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(screen.getByText("Pending page")).toBeInTheDocument();
  });

  it("keeps Back and Forward stacks intact when a published Page cannot save", async () => {
    flushHarness.enabled = true;
    flushHarness.flush.mockResolvedValue(false);
    const { user } = renderMain();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
    flushHarness.flush.mockResolvedValue(true);
    await user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    flushHarness.flush.mockResolvedValue(false);
    await user.click(screen.getByRole("button", { name: i18n.t("main.forward") }));
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeEnabled();
  });

  it("lets the latest destination supersede global Back while a Page save waits", async () => {
    flushHarness.enabled = true;
    let settle!: (saved: boolean) => void;
    const saving = new Promise<boolean>((resolve) => { settle = resolve; });
    flushHarness.flush.mockReturnValue(saving);
    const { user } = renderMain();
    await user.click(screen.getByRole("button", { name: i18n.t("main.back") }));
    await user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    await act(async () => settle(true));
    expect(screen.getByText("Second page")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: i18n.t("main.forward") })).toBeDisabled();
  });

  it("waits for automatic saving before sidebar navigation without a discard prompt", async () => {
    flushHarness.enabled = true;
    let settle!: (saved: boolean) => void;
    flushHarness.flush.mockImplementation(() => new Promise((resolve) => { settle = resolve; }));
    const confirmSpy = vi.spyOn(window, "confirm");
    const { user } = renderMain();
    await user.click(screen.getByRole("button", { name: "Make page dirty" }));
    await user.click(screen.getByRole("button", { name: "Start page save" }));
    await user.click(screen.getByRole("button", { name: "Sidebar Home" }));
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    expect(flushHarness.flush).toHaveBeenCalledOnce();
    await act(async () => settle(true));
    expect(await screen.findByTestId("pages-overview")).toBeInTheDocument();
    expect(confirmSpy).not.toHaveBeenCalled();
  });

  it("lets the latest sidebar intent supersede repeated Back while saving", async () => {
    flushHarness.enabled = true;
    let settle!: (saved: boolean) => void;
    const saving = new Promise<boolean>((resolve) => { settle = resolve; });
    flushHarness.flush.mockReturnValue(saving);
    const confirmSpy = vi.spyOn(window, "confirm");
    const { user } = renderMain();
    await user.click(screen.getByRole("button", { name: "Start page save" }));
    await user.click(screen.getByRole("button", { name: "PageDetail back" }));
    await user.click(screen.getByRole("button", { name: "PageDetail back" }));
    await user.click(screen.getByRole("button", { name: "Wiki directory second page" }));
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    expect(flushHarness.flush).toHaveBeenCalledTimes(3);
    await act(async () => settle(true));
    expect(await screen.findByText("Second page")).toBeInTheDocument();
    expect(screen.queryByTestId("pages-overview")).toBeNull();
    expect(confirmSpy).not.toHaveBeenCalled();
  });

  it("keeps the current page when automatic saving fails and prevents quit", async () => {
    flushHarness.enabled = true;
    flushHarness.flush.mockResolvedValue(false);
    let quitGuard: (() => Promise<boolean>) | null = null;
    const { user } = renderMain({ initialPageId: "page-one", onRegisterQuitGuard: (guard) => { quitGuard = guard; } });
    await user.click(screen.getByRole("button", { name: "Make page dirty" }));
    await user.click(screen.getByRole("button", { name: "Sidebar Home" }));
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    await expect(quitGuard!()).resolves.toBe(false);
  });

  it("flushes the first search query and keeps the mounted editor and latest input", async () => {
    flushHarness.enabled = true;
    let settle!: (saved: boolean) => void;
    const saving = new Promise<boolean>((resolve) => { settle = resolve; });
    flushHarness.flush.mockReturnValue(saving);
    const { user } = renderMain();
    await user.click(screen.getByRole("button", { name: "Make page dirty" }));
    await user.click(screen.getByRole("button", { name: "Search" }));
    const search = screen.getByPlaceholderText("Search pages, memories, sources...");
    fireEvent.change(search, { target: { value: "first" } });
    fireEvent.change(search, { target: { value: "latest" } });
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    await act(async () => settle(true));
    expect(search).toHaveValue("latest");
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    expect(flushHarness.flush).toHaveBeenCalledTimes(2);
  });

  it("shows the pairing dialog over a page that is saving or has unsaved edits, without navigating or asking", async () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    const { user } = renderMain();
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Make page dirty" }));
    await user.click(screen.getByRole("button", { name: "Start page save" }));
    act(() => setPendingPairingCode("a".repeat(64)));
    expect(screen.getByTestId("pairing-dialog")).toBeVisible();
    // The page stays open, and nothing asked to discard its edits.
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    expect(confirmSpy).not.toHaveBeenCalled();
  });

  it("blocks sidebar, search focus, and quit while a page save is pending", async () => {
    let quitGuard: (() => Promise<boolean>) | null = null;
    const { user } = renderMain({
      initialPageId: "page-one",
      onRegisterQuitGuard: (guard) => {
        quitGuard = guard;
      },
    });
    expect(await screen.findByText("Pending page")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Start page save" }));
    const searchAction = screen.getByRole("button", { name: "Search" });
    expect(searchAction).toBeDisabled();
    expect(screen.queryByRole("dialog", { name: "Search" })).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Sidebar Home" }));
    expect(screen.getByText("Pending page")).toBeInTheDocument();

    eventListeners.get("focus-search")?.();
    expect(screen.queryByRole("dialog", { name: "Search" })).not.toBeInTheDocument();
    expect(quitGuard).not.toBeNull();
    await expect(quitGuard!()).resolves.toBe(false);

    await user.click(screen.getByRole("button", { name: "Finish page save" }));
    await waitFor(() => expect(searchAction).toBeEnabled());
    await expect(quitGuard!()).resolves.toBe(true);
    eventListeners.get("focus-search")?.();
    expect(await screen.findByRole("dialog", { name: "Search" })).toBeInTheDocument();
    expect(screen.getByPlaceholderText("Search pages, memories, sources...")).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Make page dirty" }));
    await expect(quitGuard!()).resolves.toBe(false);
  });

  it("defers an external page replacement until the pending save settles", async () => {
    const { user, rerenderMain } = renderMain();
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Start page save" }));

    rerenderMain({ initialPageId: "page-two" });
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    expect(screen.queryByText("Second page")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Finish page save" }));
    expect(await screen.findByText("Second page")).toBeInTheDocument();
  });

  it("does not replay the consumed initial page after internal navigation", async () => {
    const { user } = renderMain();
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Sidebar Home" }));
    await user.click(screen.getByRole("button", { name: "Open second page" }));
    expect(await screen.findByText("Second page")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Start page save" }));
    await user.click(screen.getByRole("button", { name: "Finish page save" }));

    expect(screen.getByText("Second page")).toBeInTheDocument();
    expect(screen.queryByText("Pending page")).toBeNull();
  });

  it("keeps a dirty draft guarded when the active page is reselected", async () => {
    let quitGuard: (() => Promise<boolean>) | null = null;
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(true);
    const { user } = renderMain({
      initialPageId: "page-one",
      onRegisterQuitGuard: (guard) => {
        quitGuard = guard;
      },
    });
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Make page dirty" }));

    await user.click(
      screen.getByRole("button", { name: "Reselect current page" }),
    );

    expect(confirmSpy).not.toHaveBeenCalled();
    expect(screen.getByText("Pending page")).toBeInTheDocument();
    expect(quitGuard).not.toBeNull();
    await expect(quitGuard!()).resolves.toBe(false);
  });

  it("leaves slash and Escape to editor input, textarea, select, and contenteditable targets", async () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    const { user } = renderMain();
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Make page dirty" }));

    await user.click(screen.getByRole("button", { name: "Search" }));
    const search = screen.getByPlaceholderText(
      "Search pages, memories, sources...",
    );
    const editor = screen.getByRole("textbox", { name: "Page editor" });
    const textarea = screen.getByRole("textbox", { name: "Page pages" });
    const select = screen.getByRole("combobox", { name: "Block style" });
    fireEvent.keyDown(editor, { key: "/" });
    fireEvent.keyDown(editor, { key: "Escape" });
    fireEvent.keyDown(textarea, { key: "Escape" });
    fireEvent.keyDown(select, { key: "Escape" });
    fireEvent.keyDown(search, { key: "Escape" });

    expect(search).not.toHaveFocus();
    expect(confirmSpy).not.toHaveBeenCalled();
    expect(screen.getByText("Pending page")).toBeInTheDocument();
  });

  it("ignores default-prevented and composing global shortcuts", async () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    renderMain();
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Make page dirty" }));

    const preventedEscape = new KeyboardEvent("keydown", {
      bubbles: true,
      cancelable: true,
      key: "Escape",
    });
    preventedEscape.preventDefault();
    act(() => window.dispatchEvent(preventedEscape));
    fireEvent.keyDown(window, { isComposing: true, key: "Escape" });

    expect(confirmSpy).not.toHaveBeenCalled();
    expect(screen.getByText("Pending page")).toBeInTheDocument();
  });

  it("confirms dirty global Escape but avoids a second confirmation for PageDetail Back", async () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    const { user } = renderMain();
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Make page dirty" }));

    const sidebarToggle = screen.getByRole("button", { name: "Toggle sidebar" });
    sidebarToggle.focus();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(confirmSpy).toHaveBeenCalledOnce();
    expect(screen.getByText("Pending page")).toBeInTheDocument();

    confirmSpy.mockReturnValue(true);
    await user.click(screen.getByRole("button", { name: "PageDetail back" }));
    expect(confirmSpy).toHaveBeenCalledTimes(2);
    expect(screen.getByTestId("pages-overview")).toBeInTheDocument();
  });

  it("confirms before dirty header search and sidebar navigation", async () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    const { user } = renderMain();
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Make page dirty" }));

    await user.click(screen.getByRole("button", { name: "Search" }));
    const search = screen.getByPlaceholderText(
      "Search pages, memories, sources...",
    );
    fireEvent.change(search, { target: { value: "blocked" } });
    expect(search).toHaveValue("");
    expect(confirmSpy).toHaveBeenCalledOnce();

    await user.click(screen.getByRole("button", { name: "Sidebar Home" }));
    expect(confirmSpy).toHaveBeenCalledTimes(2);
    expect(screen.getByText("Pending page")).toBeInTheDocument();

    confirmSpy.mockReturnValue(true);
    fireEvent.change(search, { target: { value: "accepted" } });
    await waitFor(() => expect(search).toHaveValue("accepted"));
    expect(confirmSpy).toHaveBeenCalledTimes(3);
  });

  it("guards prop-driven page and memory replacements while dirty", async () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    const { user, rerenderMain } = renderMain();
    expect(await screen.findByText("Pending page")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Make page dirty" }));

    rerenderMain({ initialPageId: "page-two" });
    await waitFor(() => expect(confirmSpy).toHaveBeenCalledOnce());
    expect(screen.getByText("Pending page")).toBeInTheDocument();

    rerenderMain({
      initialMemoryId: "memory-one",
      initialPageId: "page-one",
    });
    await waitFor(() => expect(confirmSpy).toHaveBeenCalledTimes(2));
    expect(screen.getByText("Pending page")).toBeInTheDocument();

    confirmSpy.mockReturnValue(true);
    rerenderMain({ initialPageId: "page-two" });
    expect(await screen.findByText("Second page")).toBeInTheDocument();
  });
});

