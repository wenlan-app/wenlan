import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterAll, afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setExperiment } from "../../../lib/experiments";
import {
  distillReview,
  listAgents,
  listPagesExplicitBrowse,
  listRefinements,
  listRegisteredSources,
  listLinkedVaults,
  listNoteProposals,
  listWorkingOn,
  listSpaces,
  listRecentChanges,
  listThings,
  listSetAsideMaterial,
  type Space,
  type ThingSummary,
  type DistillReviewResponse,
  type Page,
} from "../../../lib/tauri";
import { PagesOverview } from "./PagesOverview";
import { teamJoinedLibrary } from "../../../lib/tauri";
import { ScopeProvider, type ScopeState } from "../team/scope";
import { TeamAccessProvider, teamAccessFor } from "../../../web/teamAccess";
import { setStartIntent, takeStartIntent } from "../../onboarding/startIntent";
import { setExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { setDaemonStartupPhase } from "../../../lib/daemonStartup";
import { DISTILL_REVIEW_SESSION_QUERY_KEY } from "./pageReviewSignals";
import type { WikiInventoryScope } from "./pageInventory";

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  distillReview: vi.fn(),
  listPagesExplicitBrowse: vi.fn(),
  listRefinements: vi.fn(),
  listOnboardingMilestones: vi.fn().mockResolvedValue([]),
  listAgents: vi.fn().mockResolvedValue([]),
  listRegisteredSources: vi.fn().mockResolvedValue([]),
  listLinkedVaults: vi.fn().mockResolvedValue({ vaults: [] }),
  listNoteProposals: vi.fn().mockResolvedValue([]),
  getTruthStatus: vi.fn().mockResolvedValue(null),
  listWorkingOn: vi.fn().mockResolvedValue([]),
  listSpaces: vi.fn().mockResolvedValue([]),
  listRecentChanges: vi.fn().mockResolvedValue([]),
  listThings: vi.fn().mockResolvedValue([]),
  listSetAsideMaterial: vi.fn().mockResolvedValue({ groups: [] }),
  setUiLanguage: vi.fn().mockResolvedValue(undefined),
  teamJoinedLibrary: vi.fn().mockResolvedValue({ teams: [] }),
}));

function page(overrides: Partial<Page> = {}): Page {
  return {
    id: "page-1",
    title: "Independent research page",
    summary: "A page can stand on its own.",
    content: "",
    entity_id: null,
    domain: null,
    space: null,
    source_memory_ids: [],
    version: 1,
    status: "active",
    created_at: "2026-07-01T00:00:00Z",
    last_compiled: "2026-07-01T00:00:00Z",
    last_modified: "2026-07-10T00:00:00Z",
    ...overrides,
  };
}

function renderOverview({
  onCreatePage = vi.fn(),
  onSelectDraft = vi.fn(),
  onSelectPage = vi.fn(),
  onSelectSpace = vi.fn(),
  onBrowseAll = undefined as (() => void) | undefined,
  onBrowseArchived = undefined as (() => void) | undefined,
  inventoryScope = "all" as WikiInventoryScope,
  checklist = false,
  onSeeExample = undefined as (() => void) | undefined,
  onConnectTool = undefined as (() => void) | undefined,
  onReplayNight = vi.fn(),
  onOpenNoteSuggestion = undefined as (() => void) | undefined,
  queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } }),
  scope = undefined as ScopeState | undefined,
  memberAccess = undefined as ReturnType<typeof teamAccessFor> | undefined,
} = {}) {
  const home = (
      <PagesOverview
        inventoryScope={inventoryScope}
        onBrowseAll={onBrowseAll}
        onBrowseArchived={onBrowseArchived}
        onCreatePage={onCreatePage}
        onSelectDraft={onSelectDraft}
        onSelectPage={onSelectPage}
        onSelectSpace={onSelectSpace}
        onReplayNight={onReplayNight}
        onOpenNoteSuggestion={onOpenNoteSuggestion}
        onConnectTool={onConnectTool ?? (checklist ? vi.fn() : undefined)}
        onSeeExample={onSeeExample ?? (checklist ? vi.fn() : undefined)}
      />
  );
  const overview = (
    <QueryClientProvider client={queryClient}>
      {memberAccess ? <TeamAccessProvider value={memberAccess}>{home}</TeamAccessProvider> : scope ? <ScopeProvider value={scope}>{home}</ScopeProvider> : home}
    </QueryClientProvider>
  );
  return {
    queryClient,
    onCreatePage,
    onSelectDraft,
    onSelectPage,
    onSelectSpace,
    onReplayNight,
    ...render(overview),
  };
}

// One fixed midday clock: these tests seed "last night" with now - 60 and the
// app asks whether that was today. With the real clock, a run in the first
// minute after midnight saw the fixtures' night as yesterday.
vi.useFakeTimers({ toFake: ["Date"] });
vi.setSystemTime(new Date(2026, 10, 9, 12, 0, 0));
afterAll(() => vi.useRealTimers());

describe("PagesOverview reading workspace", () => {
  afterEach(() => setExperiment("things", false));
  beforeEach(() => {
    vi.mocked(listPagesExplicitBrowse).mockReset();
    vi.mocked(listRefinements).mockReset();
    vi.mocked(distillReview).mockReset();
    vi.mocked(listPagesExplicitBrowse).mockResolvedValue([]);
  });

  it("shows localized reading guidance while creation lives beside the tabs", async () => {
    vi.mocked(listPagesExplicitBrowse).mockImplementation(async status => status === "draft"
      ? [page({ id: "draft", title: "Cached draft name", status: "draft" })]
      : [page({ id: "active", title: "Cached active name", creation_kind: "source" })]);
    const discovery: DistillReviewResponse = {
      pages_created: 0,
      scoped: false,
      created_ids: [],
      pending: [{ source_ids: ["source"], contents: ["candidate content"], entity_name: "Passive candidate name", estimated_tokens: 20 }],
      stale_pages: [],
      stale_truncated: false,
      orphan_topics: [],
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(DISTILL_REVIEW_SESSION_QUERY_KEY, discovery);
    const { container } = renderOverview({ queryClient });

    expect(await screen.findByRole("heading", { level: 1, name: "Open a page" })).toBeInTheDocument();
    expect(screen.getByText("Use Search to find a page, or select + to start writing.")).toBeInTheDocument();
    expect(screen.queryByTestId("wiki-create-options")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "New" })).not.toBeInTheDocument();
    expect(listPagesExplicitBrowse).toHaveBeenCalledWith("active", undefined, 500, 0);
    expect(listPagesExplicitBrowse).toHaveBeenCalledWith("draft", undefined, 500, 0);
    for (const hiddenName of ["Cached active name", "Cached draft name", "Passive candidate name", "candidate content"]) {
      expect(screen.queryByText(hiddenName)).not.toBeInTheDocument();
    }
    expect(container.querySelector("table")).toBeNull();
    expect(container.querySelector(".asset-cards, [data-testid='wiki-cards'], [data-testid='pages-library']")).toBeNull();
    expect(screen.queryByRole("list")).not.toBeInTheDocument();
    expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
    expect(distillReview).not.toHaveBeenCalled();
    expect(listRefinements).not.toHaveBeenCalled();
  });

  it("shows read-only guidance for a team browser reader", async () => {
    const memberAccess = { ...teamAccessFor({ member_id: "m", name: "A", spaces: [] }), canWriteAnywhere: false, teamLibrary: true };
    renderOverview({ memberAccess });
    expect(await screen.findByText("Use Search to find a page.")).toBeInTheDocument();
    expect(screen.queryByText("Use Search to find a page, or select + to start writing.")).toBeNull();
  });

  it("shows read-only guidance when a library writer has no create control", async () => {
    const memberAccess = teamAccessFor({ member_id: "w", name: "W", spaces: [], library_access: "write", library_spaces: [{ space: "Product", access: "write" }] });
    renderOverview({ memberAccess });
    expect(await screen.findByText("Use Search to find a page.")).toBeInTheDocument();
  });

  it.each(["read", "write"] as const)("does not ask for recent changes for a library Space member with %s access", async access => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    window.history.pushState({}, "", "/app");
    vi.mocked(listRecentChanges).mockClear();
    vi.mocked(listPagesExplicitBrowse).mockResolvedValue([page({ space: "Product" })]);
    const memberAccess = { ...teamAccessFor({ member_id: "b", name: "B", spaces: [{ space: "Product", access }] }), teamLibrary: true };
    try {
      const { queryClient } = renderOverview({ memberAccess });
      await waitFor(() => expect(queryClient.getQueryState(["pages", "active"])?.status).toBe("success"));
      await act(async () => {});
      expect(listRecentChanges).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
      window.history.pushState({}, "", "/");
    }
  });

  it("asks for neither note suggestions nor linked vaults in a team member's browser", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    window.history.pushState({}, "", "/app");
    vi.mocked(listNoteProposals).mockClear();
    vi.mocked(listLinkedVaults).mockClear();
    try {
      const { queryClient } = renderOverview({ memberAccess: teamAccessFor({ member_id: "b", name: "B", spaces: [] }), onOpenNoteSuggestion: vi.fn() });
      await waitFor(() => expect(queryClient.getQueryState(["pages", "active"])?.status).toBe("success"));
      await act(async () => {});
      expect(listNoteProposals).not.toHaveBeenCalled();
      expect(listLinkedVaults).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
      window.history.pushState({}, "", "/");
    }
  });

  it("still asks for recent changes for a hosted team Space", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    window.history.pushState({}, "", "/app");
    vi.mocked(listRecentChanges).mockClear();
    vi.mocked(listPagesExplicitBrowse).mockResolvedValue([page({ space: "Product" })]);
    try {
      renderOverview({ memberAccess: teamAccessFor({ member_id: "b", name: "B", spaces: [{ space: "Product", access: "write" }] }) });
      await waitFor(() => expect(listRecentChanges).toHaveBeenCalledWith(5, "Product"));
    } finally {
      vi.unstubAllGlobals();
      window.history.pushState({}, "", "/");
    }
  });

  it("says in place why pages cannot load when the service never answers", async () => {
    setDaemonStartupPhase("failed");
    try {
      renderOverview({});
      const panel = await screen.findByTestId("pages-unavailable");
      expect(panel).toHaveTextContent("Pages can’t load yet");
      expect(panel).toHaveTextContent("Restart it at the bottom left.");
      // Not the reading start panel's advice, which cannot be followed yet.
      expect(screen.queryByRole("heading", { level: 1, name: "Open a page" })).not.toBeInTheDocument();
    } finally {
      setDaemonStartupPhase("ready");
    }
  });

  it("shows neither panel while the service is still starting", () => {
    setDaemonStartupPhase("starting");
    try {
      renderOverview({});
      expect(screen.queryByTestId("pages-unavailable")).not.toBeInTheDocument();
      expect(screen.queryByRole("heading", { level: 1, name: "Open a page" })).not.toBeInTheDocument();
    } finally {
      setDaemonStartupPhase("ready");
    }
  });

  it("marks the start section empty only once both lists loaded with no pages", async () => {
    const { container } = renderOverview();
    const section = container.querySelector(".wiki-reading-start");
    expect(section).not.toHaveAttribute("data-library-empty");
    await waitFor(() => expect(section).toHaveAttribute("data-library-empty", "true"));
    expect(screen.getByRole("heading", { level: 1, name: "Open a page" })).toBeInTheDocument();
  });

  it.each(["active", "draft"] as const)("does not mark the library empty when a %s page exists", async status => {
    vi.mocked(listPagesExplicitBrowse).mockImplementation(async requested => requested === status
      ? [page({ id: `${status}-1`, status })]
      : []);
    const { container } = renderOverview();
    await waitFor(() => expect(listPagesExplicitBrowse).toHaveBeenCalledTimes(2));
    await screen.findByRole("heading", { level: 1, name: "Open a page" });
    expect(container.querySelector(".wiki-reading-start")).not.toHaveAttribute("data-library-empty");
  });

  it("lists the newest pages written from material or by the user, one click each", async () => {
    vi.mocked(listPagesExplicitBrowse).mockImplementation(async status => status === "draft"
      ? [page({ id: "draft", title: "Unfinished draft", status: "draft" })]
      : [
        page({ id: "copy", title: "ISP Outage Runbook (section_h1)", creation_kind: "source" }),
        page({ id: "old", title: "Older launch notes", creation_kind: "distilled", created_at: "2026-07-01T00:00:00Z", source_memory_ids: ["a", "b", "c"] }),
        page({ id: "new", title: "v2 launch plan", creation_kind: "distilled", created_at: "2026-07-02T00:00:00Z", source_memory_ids: ["a", "b"] }),
      ]);
    const onBrowseAll = vi.fn();
    const { onSelectPage } = renderOverview({ onBrowseAll });

    const list = await screen.findByTestId("wiki-new-pages");
    expect(screen.getByRole("heading", { level: 2, name: "Recently edited" })).toBeInTheDocument();
    const titles = [...list.querySelectorAll(".wiki-new-pages-title")].map(node => node.textContent);
    expect(titles).toEqual(["v2 launch plan", "Older launch notes"]);
    expect(screen.queryByText("ISP Outage Runbook (section_h1)")).not.toBeInTheDocument();
    expect(screen.queryByText("Unfinished draft")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /v2 launch plan/ }));
    expect(onSelectPage).toHaveBeenCalledWith("new");
    fireEvent.click(screen.getByRole("button", { name: "All pages" }));
    expect(onBrowseAll).toHaveBeenCalled();
  });

  describe("with what you're working on off", () => {
    const now = Math.floor(Date.now() / 1000);
    const space = (id: string, name: string, extra: Partial<Space> = {}): Space => ({
      id, name, description: null, suggested: false, starred: false, sort_order: 0,
      memory_count: 0, entity_count: 0, created_at: now, updated_at: now, ...extra,
    });

    it("UX-HOME-1 leads with your Spaces, starred first, and names last night's steeping without cards for things", async () => {
      vi.mocked(listSpaces).mockResolvedValueOnce([
        space("s1", "wenlan-site", { sort_order: 0, description: "Launch site" }),
        space("s2", "wenlan", { sort_order: 1, starred: true }),
        space("s3", "maybe", { suggested: true }),
      ]);
      vi.mocked(listThings).mockResolvedValueOnce([
        { id: "t1", title: "Home redesign", title_by: "ai", status_line: null, spaces: [], last_activity_at: now, quiet: false, dreamed_at: now - 60 } as ThingSummary,
      ]);
      const { container, onSelectSpace, onReplayNight } = renderOverview();
      const section = await screen.findByTestId("home-spaces");
      // The night's line opens home, above the Spaces: it spans all of them.
      const night = await screen.findByTestId("home-night");
      const columns = container.querySelector(".wiki-overview .home-columns");
      expect(columns?.firstElementChild).toBe(night);
      expect(night.nextElementSibling).toBe(section);
      expect(screen.getByTestId("home-steeped")).toHaveTextContent("Home redesign");
      fireEvent.click(screen.getByRole("button", { name: "Replay" }));
      expect(onReplayNight).toHaveBeenCalled();
      expect(screen.getByRole("heading", { level: 2, name: "Recent Spaces" })).toBeInTheDocument();
      // The first Space leads, set large; the rest follow in columns.
      const cards = [...section.querySelectorAll(".home-space-card")];
      expect(cards[0]).toHaveClass("home-space-lead");
      expect(cards.map((card) => card.querySelector(".home-space-title")?.textContent)).toEqual(["wenlan", "wenlan-site"]);
      expect(screen.queryByTestId("wiki-working-on")).toBeNull();
      fireEvent.click(cards[1]);
      expect(onSelectSpace).toHaveBeenCalledWith("wenlan-site");
    });
    it("UX-HOME-1 leads with the Space used last, then starred Spaces, then the rest, each used-last first", async () => {
      vi.mocked(listSpaces).mockResolvedValueOnce([
        space("s1", "wenlan", { sort_order: 0, starred: true }),
        space("s2", "travel", { sort_order: 1 }),
        space("s3", "house", { sort_order: 2 }),
        space("s4", "reading", { sort_order: 3, starred: true }),
      ]);
      vi.mocked(listPagesExplicitBrowse).mockResolvedValue([
        page({ id: "a", title: "Release plan", space: "wenlan", last_modified: "2026-07-01T00:00:00Z" }),
        page({ id: "b", title: "Kyoto days", space: "travel", last_modified: "2026-07-09T00:00:00Z" }),
        page({ id: "c", title: "Quotes", space: "house", last_modified: "2026-07-05T00:00:00Z" }),
        page({ id: "d", title: "Book list", space: "reading", last_modified: "2026-07-03T00:00:00Z" }),
      ]);
      renderOverview();
      await waitFor(() => {
        const cards = [...screen.getByTestId("home-spaces").querySelectorAll(".home-space-card")];
        expect(cards.map((card) => card.querySelector(".home-space-title")?.textContent)).toEqual(["travel", "reading", "wenlan", "house"]);
      });
    });
  });

  describe("what you're working on", () => {
    const now = Math.floor(Date.now() / 1000);
    // An experiment (UX-HOME-1): these cards show only while it is on.
    beforeEach(() => setExperiment("things", true));
    afterEach(() => setExperiment("things", false));

    it("UX-HOME-1 leads the home with one card per active Brief item, opening its Space", async () => {
      vi.mocked(listWorkingOn).mockResolvedValueOnce([
        { space: "wenlan", id: "b1", text: "Storage: files become the source of truth", added_at: now },
        { space: "wenlan-site", id: "b2", text: "Launch page: drop the PH badge", added_at: now - 3 * 86_400 },
      ]);
      const { container, onSelectSpace } = renderOverview();

      const section = await screen.findByTestId("wiki-working-on");
      expect(screen.getByRole("heading", { level: 2, name: "What you're working on" })).toBeInTheDocument();
      expect(container.querySelector(".wiki-overview .home-columns")?.firstElementChild).toBe(section);
      const cards = [...section.querySelectorAll(".wiki-working-on-card")];
      expect(cards.map((card) => card.querySelector(".wiki-working-on-title")?.textContent)).toEqual([
        "Storage: files become the source of truth",
        "Launch page: drop the PH badge",
      ]);
      expect(cards.map((card) => [card.querySelector(".wiki-working-on-meta")?.textContent, card.querySelector(".wiki-working-on-when")?.textContent])).toEqual([
        ["wenlan", "today"],
        ["wenlan-site", "3 days ago"],
      ]);

      fireEvent.click(cards[1]);
      expect(onSelectSpace).toHaveBeenCalledWith("wenlan-site");
    });

    it("UX-HOME-7 shows no not-written-yet line above it, leaving the steeped line to its own header", async () => {
      vi.mocked(listWorkingOn).mockResolvedValueOnce([
        { space: "wenlan", id: "b1", text: "Storage: files become the source of truth", added_at: now },
      ]);
      vi.mocked(listSetAsideMaterial).mockResolvedValue({
        groups: [{ name: "Driftwood", reason: "too_short", items: [{ item_id: "itm_1", title: "Driftwood", kind: "note" }], set_aside_at: now }],
      });
      const { container } = renderOverview();
      const section = await screen.findByTestId("wiki-working-on");
      expect(container.querySelector(".wiki-overview .home-columns")?.firstElementChild).toBe(section);
      expect(screen.queryByTestId("home-night")).toBeNull();
      expect(container).not.toHaveTextContent("Driftwood");
      expect(screen.queryByTestId("home-steeped")).toBeNull();
    });

    it("UX-HOME-1 shows nothing when no Space has active work", async () => {
      vi.mocked(listWorkingOn).mockResolvedValueOnce([]);
      renderOverview();
      await waitFor(() => expect(listWorkingOn).toHaveBeenCalled());
      expect(screen.queryByTestId("wiki-working-on")).toBeNull();
    });

    it("UX-HOME-3 lists pages you edited and pages the AI newly wrote, not the AI's small edits", async () => {
      vi.mocked(listPagesExplicitBrowse).mockImplementation(async status => status === "draft"
        ? []
        : [
          page({ id: "touched", title: "Old AI page, touched up", creation_kind: "distilled", created_at: "2026-06-01T00:00:00Z", last_modified: "2026-10-31T09:00:00Z" }),
          page({ id: "mine", title: "New tagline", creation_kind: "distilled", user_edited: true, created_at: "2026-06-02T00:00:00Z", last_modified: "2026-10-31T08:00:00Z" }),
          page({ id: "fresh", title: "Competitor OpenWiki", creation_kind: "distilled", created_at: "2026-10-30T00:00:00Z", last_modified: "2026-10-30T00:00:00Z" }),
        ]);
      renderOverview();
      const list = await screen.findByTestId("wiki-new-pages");
      const rows = [...list.querySelectorAll(".wiki-new-pages-row")];
      expect(rows.map((row) => row.querySelector(".wiki-new-pages-title")?.textContent)).toEqual([
        "New tagline",
        "Competitor OpenWiki",
        "Old AI page, touched up",
      ]);
      expect(rows[0]).not.toHaveTextContent("AI wrote");
      expect(rows[1]).toHaveTextContent("AI wrote");
    });

    it("UX-HOME-2 lists new pages without counting their sources", async () => {
      vi.mocked(listPagesExplicitBrowse).mockImplementation(async status => status === "draft"
        ? []
        : [page({ id: "new", title: "v2 launch plan", creation_kind: "distilled", source_memory_ids: ["a", "b"] })]);
      renderOverview();
      const list = await screen.findByTestId("wiki-new-pages");
      expect(list).toHaveTextContent("v2 launch plan");
      expect(list).not.toHaveTextContent(/source/i);
      expect(list.querySelector(".wiki-new-pages-meta")).toBeNull();
    });
  });

  describe("getting started", () => {
    beforeEach(() => {
      localStorage.clear();
      vi.mocked(listAgents).mockResolvedValue([]);
      vi.mocked(listRegisteredSources).mockResolvedValue([]);
    });

    it("compacts the start panel while the checklist is open and restores it when hidden", async () => {
      const { container } = renderOverview({ checklist: true });
      const section = container.querySelector(".wiki-reading-start");
      expect(section).not.toHaveAttribute("data-onboarding");
      await screen.findByTestId("getting-started");
      expect(section).toHaveAttribute("data-onboarding", "true");
      // The landmark heading stays for navigation and the e2e helpers.
      expect(screen.getByRole("heading", { level: 1, name: "Open a page" })).toBeInTheDocument();

      fireEvent.click(screen.getByRole("button", { name: "Hide getting started" }));
      expect(section).not.toHaveAttribute("data-onboarding");
      expect(screen.getByRole("button", { name: "Show getting started" })).toBeInTheDocument();
    });

    it("shows no Spaces above the getting-started card while it is open", async () => {
      vi.mocked(listSpaces).mockResolvedValue([{ id: "s1", name: "Reading", description: null, suggested: false, starred: false, sort_order: 0, memory_count: 0, entity_count: 0, created_at: 1, updated_at: 1 }]);
      renderOverview({ checklist: true });
      await screen.findByTestId("getting-started");
      expect(screen.queryByTestId("home-spaces")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Hide getting started" }));
      expect(await screen.findByTestId("home-spaces")).toBeInTheDocument();
      vi.mocked(listSpaces).mockResolvedValue([]);
    });

    it("is the same home on a team's side: that team's Spaces, and none of the person's own getting started", async () => {
      const space = (id: string, name: string) => ({ id, name, description: null, suggested: false, starred: false, sort_order: 0, memory_count: 0, entity_count: 0, created_at: 1, updated_at: 1 });
      vi.mocked(listSpaces).mockResolvedValue([space("s1", "Reading"), space("s2", "Product")]);
      const group = { key: "team:t1", team: { id: "t1", name: "Acme" }, hosted: false, owner: false, host: "https://team.example.com", shares: [] };
      const scope: ScopeState = {
        teams: [group], team: group, setScope: () => undefined, teamSpaces: new Set(["Product"]),
        inScope: (name) => name === "Product", teamWritable: ["Product"],
      };
      renderOverview({ checklist: true, scope });
      const spaces = await screen.findByTestId("home-spaces");
      expect(spaces).toHaveTextContent("Product");
      expect(spaces).not.toHaveTextContent("Reading");
      expect(screen.queryByTestId("getting-started")).not.toBeInTheDocument();
      vi.mocked(listSpaces).mockResolvedValue([]);
    });

    it("does not point a reader to + on a team side where they write in no Space", async () => {
      const group = { key: "team:t1", team: { id: "t1", name: "Acme" }, hosted: false, owner: false, host: "https://team.example.com", shares: [] };
      const scope: ScopeState = {
        teams: [group], team: group, setScope: () => undefined, teamSpaces: new Set(["Product"]),
        inScope: (name) => name === "Product", teamWritable: [],
      };
      renderOverview({ scope });
      expect(await screen.findByText("Use Search to find a page.")).toBeInTheDocument();
      expect(screen.queryByText("Use Search to find a page, or select + to start writing.")).toBeNull();
    });

    it("UX-TEAM-MEMBER-6 lists a joined team's pages on its home in place of the open-a-page panel", async () => {
      vi.mocked(teamJoinedLibrary).mockResolvedValueOnce({ teams: [{
        team: { id: "t1", name: "Acme" },
        library: { state: "ready", team_pages: [{ id: "p1", title: "Release process", space: null, published_by: null, published_at: null }], spaces: [] },
      }] });
      const group = { key: "team:t1", team: { id: "t1", name: "Acme" }, hosted: false, owner: false, host: "https://team.example.com", shares: [] };
      const scope: ScopeState = {
        teams: [group], team: group, setScope: () => undefined, teamSpaces: new Set(["Product"]),
        inScope: (name) => name === "Product", teamWritable: [],
      };
      const { container } = renderOverview({ scope });
      expect(await screen.findByText("Release process")).toBeInTheDocument();
      await waitFor(() => expect(container.querySelector(".wiki-reading-start")).toHaveAttribute("data-lists-pages", "true"));
    });

    it("leaves the panel alone when the checklist is not wired", async () => {
      const { container } = renderOverview();
      await waitFor(() => expect(listAgents).toHaveBeenCalled());
      await new Promise(resolve => setTimeout(resolve, 0));
      expect(container.querySelector(".wiki-reading-start")).not.toHaveAttribute("data-onboarding");
      expect(screen.queryByTestId("getting-started")).not.toBeInTheDocument();
    });

    it("leaves out the connect line while what you're working on is off", async () => {
      renderOverview({ onConnectTool: vi.fn() });
      await waitFor(() => expect(listAgents).toHaveBeenCalled());
      await new Promise(resolve => setTimeout(resolve, 0));
      expect(screen.queryByText("Connect an AI tool, and what you work on with it shows up here.")).toBeNull();
    });

    it("says what connecting an AI tool adds while none is connected", async () => {
      setExperiment("things", true);
      const onConnectTool = vi.fn();
      renderOverview({ onConnectTool });
      fireEvent.click(await screen.findByRole("button", { name: "Connect" }));
      expect(onConnectTool).toHaveBeenCalledTimes(1);
      expect(screen.getByText("Connect an AI tool, and what you work on with it shows up here.")).toBeInTheDocument();
    });

    it("drops the connect line once a tool is connected", async () => {
      setExperiment("things", true);
      vi.mocked(listAgents).mockResolvedValue([{ id: "agent-claude-code", name: "claude-code", display_name: null, agent_type: "", description: null, enabled: true, trust_level: "full", last_seen_at: 1_790_000_000, memory_count: 0, created_at: 1_790_000_000, updated_at: 1_790_000_000 } as never]);
      renderOverview({ onConnectTool: vi.fn() });
      await waitFor(() => expect(listAgents).toHaveBeenCalled());
      await new Promise(resolve => setTimeout(resolve, 0));
      expect(screen.queryByRole("button", { name: "Connect" })).toBeNull();
    });

    it("opens the add-source dialog in place instead of leaving the Wiki", async () => {
      // With a tool connected, the card's one step is writing pages.
      vi.mocked(listAgents).mockResolvedValue([{ id: "agent-claude-code", name: "claude-code", display_name: null, agent_type: "", description: null, enabled: true, trust_level: "full", last_seen_at: 1_790_000_000, memory_count: 0, created_at: 1_790_000_000, updated_at: 1_790_000_000 } as never]);
      renderOverview({ checklist: true });
      fireEvent.click(await screen.findByRole("button", { name: /Add your material/ }));
      expect(await screen.findByRole("dialog")).toBeInTheDocument();
      expect(screen.getByRole("heading", { level: 1, name: "Open a page" })).toBeInTheDocument();
    });

    it("keeps past AI chats inside the one material choice", async () => {
      // With a tool connected, the card's one step is writing pages.
      vi.mocked(listAgents).mockResolvedValue([{ id: "agent-claude-code", name: "claude-code", display_name: null, agent_type: "", description: null, enabled: true, trust_level: "full", last_seen_at: 1_790_000_000, memory_count: 0, created_at: 1_790_000_000, updated_at: 1_790_000_000 } as never]);
      renderOverview({ checklist: true });
      expect(screen.queryByTestId("getting-started-pages-chats")).toBeNull();
      fireEvent.click(await screen.findByRole("button", { name: /Add your material/ }));
      fireEvent.click(await screen.findByRole("button", { name: /Past AI chats/ }));
      expect(await screen.findByRole("dialog", { name: "Past AI chats" })).toBeInTheDocument();
    });
  });
  it("offers Archived pages on the home only while at least one page is archived", async () => {
    const onBrowseArchived = vi.fn();
    const { container } = renderOverview({ onBrowseArchived });
    await waitFor(() => expect(listPagesExplicitBrowse).toHaveBeenCalledWith("archived", undefined, 500, 0));
    await waitFor(() => expect(container.querySelector(".wiki-overview")).toHaveAttribute("data-library-empty", "true"));
    expect(screen.queryByRole("button", { name: /Archived pages/ })).toBeNull();
  });

  it("keeps the way back to archived pages when no active pages or drafts remain", async () => {
    vi.mocked(listPagesExplicitBrowse).mockImplementation(async status => status === "archived"
      ? [{ id: "gone", title: "Put away", status: "archived", creation_kind: "authored" } as Page]
      : []);
    const onBrowseArchived = vi.fn();
    const { container } = renderOverview({ onBrowseArchived });
    await waitFor(() => expect(container.querySelector(".wiki-overview")).toHaveAttribute("data-library-empty", "true"));
    const entry = await screen.findByRole("button", { name: "Archived pages" });
    // UX-HOME-2: the way back carries no count.
    expect(entry).toHaveTextContent(/^Archived pages$/);
    fireEvent.click(entry);
    expect(onBrowseArchived).toHaveBeenCalledOnce();
  });

});

describe("PagesOverview arriving from the welcome", () => {
  beforeEach(() => {
    takeStartIntent();
  });

  it("opens a new page for someone who chose to start empty, once", async () => {
    setStartIntent("empty");
    const { onCreatePage, unmount } = renderOverview();
    await waitFor(() => expect(onCreatePage).toHaveBeenCalledExactlyOnceWith(null));
    unmount();
    const again = renderOverview();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(again.onCreatePage).not.toHaveBeenCalled();
  });

  it("opens past AI chats for someone who chose to bring them in", async () => {
    setStartIntent("chats");
    renderOverview();
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
  });

  it("opens Add your material when the example wiki is left from a home already on screen", async () => {
    renderOverview();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    act(() => setStartIntent("material"));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
  });

  it("opens the dialog again if the home is replaced before it closes, and not after", async () => {
    setStartIntent("material");
    const first = renderOverview();
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
    first.unmount();
    renderOverview();
    const dialog = await screen.findByRole("dialog");
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(takeStartIntent()).toBeNull();
  });
});


describe("UX-HOME-10 browser first open", () => {
  beforeEach(() => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    vi.mocked(listPagesExplicitBrowse).mockReset().mockResolvedValue([]);
    vi.mocked(listRegisteredSources).mockReset().mockResolvedValue([]);
  });
  afterEach(() => { setExampleWikiActive(false); vi.unstubAllGlobals(); window.history.replaceState({}, "", "/"); });

  it("waits for both reads and falls back if either fails", async () => {
    let finishPages!: (value: Page[]) => void;
    let finishSources!: (value: Awaited<ReturnType<typeof listRegisteredSources>>) => void;
    const pagesRead = new Promise<Page[]>((resolve) => { finishPages = resolve; });
    vi.mocked(listPagesExplicitBrowse).mockReturnValue(pagesRead);
    vi.mocked(listRegisteredSources).mockReturnValue(new Promise((resolve) => { finishSources = resolve; }));
    const view = renderOverview({ onSeeExample: vi.fn() });
    expect(screen.queryByText("Open a page")).not.toBeInTheDocument();
    expect(screen.queryByTestId("browser-welcome")).not.toBeInTheDocument();
    await act(async () => finishPages([]));
    expect(screen.queryByText("Open a page")).not.toBeInTheDocument();
    expect(screen.queryByTestId("browser-welcome")).not.toBeInTheDocument();
    await act(async () => finishSources([]));
    expect(await screen.findByTestId("browser-welcome")).toBeInTheDocument();
    view.unmount();

    for (const failure of ["pages", "sources"]) {
      vi.mocked(listPagesExplicitBrowse).mockReset();
      vi.mocked(listRegisteredSources).mockReset();
      if (failure === "pages") {
        vi.mocked(listPagesExplicitBrowse).mockRejectedValue(new Error("failed"));
        vi.mocked(listRegisteredSources).mockReturnValue(new Promise(() => {}));
      } else {
        vi.mocked(listPagesExplicitBrowse).mockReturnValue(new Promise(() => {}));
        vi.mocked(listRegisteredSources).mockRejectedValue(new Error("failed"));
      }
      const failedView = renderOverview({ onSeeExample: vi.fn() });
      expect(await screen.findByText("Open a page")).toBeInTheDocument();
      expect(screen.queryByTestId("browser-welcome")).not.toBeInTheDocument();
      failedView.unmount();
    }
  });

  it("shows the welcome and offers all four ways in", async () => {
    const onCreatePage = vi.fn();
    const onSeeExample = vi.fn();
    renderOverview({ onCreatePage, onSeeExample });
    expect(await screen.findByTestId("browser-welcome")).toBeInTheDocument();
    expect(screen.queryByText("Open a page")).not.toBeInTheDocument();
    expect(screen.queryByTestId("notes-welcome-writer-line")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("notes-welcome-folder"));
    expect(screen.getByText("wenlan sources add <folder>")).toBeInTheDocument();
    const folder = screen.getByTestId("notes-welcome-folder");
    const status = screen.getByRole("status");
    const chats = screen.getByTestId("notes-welcome-chats");
    expect(status).toContainElement(screen.getByText("wenlan sources add <folder>"));
    expect(folder.compareDocumentPosition(status) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(status.compareDocumentPosition(chats) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    fireEvent.click(screen.getByTestId("notes-welcome-empty"));
    expect(onCreatePage).toHaveBeenCalledWith(null);
    fireEvent.click(screen.getByTestId("notes-welcome-example"));
    expect(onSeeExample).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByTestId("notes-welcome-chats"));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
    expect(screen.getByText("Ask for an export")).toBeInTheDocument();
    const pick = vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(() => {});
    fireEvent.click(screen.getByRole("button", { name: "Choose file" }));
    expect(pick).toHaveBeenCalledOnce();
    pick.mockRestore();
  });

  it.each(["source", "page"])("goes away when a %s appears on a later read", async (kind) => {
    vi.useRealTimers();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.setSystemTime(new Date(2026, 10, 9, 12, 0, 0));
    try {
      const view = renderOverview({ onSeeExample: vi.fn() });
      expect(await screen.findByTestId("browser-welcome")).toBeInTheDocument();
      if (kind === "source") vi.mocked(listRegisteredSources).mockResolvedValue([{ id: "source" }] as never);
      else vi.mocked(listPagesExplicitBrowse).mockImplementation(async (status) => status === "active" ? [page()] : []);
      await act(async () => { await vi.advanceTimersByTimeAsync(4900); });
      expect(screen.getByTestId("browser-welcome")).toBeInTheDocument();
      await act(async () => { await vi.advanceTimersByTimeAsync(200); });
      await waitFor(() => expect(screen.queryByTestId("browser-welcome")).not.toBeInTheDocument());
      view.unmount();
    } finally {
      vi.useRealTimers();
      vi.useFakeTimers({ toFake: ["Date"] });
      vi.setSystemTime(new Date(2026, 10, 9, 12, 0, 0));
    }
  });

  it("waits for archived pages, and falls back for archived pages or a failed read", async () => {
    for (const result of ["archived", "failed"]) {
      let finish!: (value: Page[]) => void;
      let fail!: (error: Error) => void;
      vi.mocked(listPagesExplicitBrowse).mockImplementation((status) => status === "archived"
        ? new Promise((resolve, reject) => { finish = resolve; fail = reject; }) : Promise.resolve([]));
      const view = renderOverview({ onSeeExample: vi.fn(), onBrowseArchived: vi.fn() });
      await waitFor(() => expect(view.queryClient.getQueryState(["pages", "active"])?.status).toBe("success"));
      await waitFor(() => expect(view.queryClient.getQueryState(["registeredSources"])?.status).toBe("success"));
      expect(screen.queryByTestId("browser-welcome")).not.toBeInTheDocument();
      expect(screen.queryByText("Open a page")).not.toBeInTheDocument();
      await act(async () => result === "archived" ? finish([page({ status: "archived" })]) : fail(new Error("failed")));
      expect(await screen.findByText("Open a page")).toBeInTheDocument();
      expect(screen.queryByTestId("browser-welcome")).not.toBeInTheDocument();
      view.unmount();
    }
  });

  it("UX-HOME-10 keeps the welcome while pages, drafts and sources refetch", async () => {
    const { queryClient } = renderOverview({ onSeeExample: vi.fn() });
    expect(await screen.findByTestId("browser-welcome")).toBeInTheDocument();
    vi.mocked(listPagesExplicitBrowse).mockReturnValue(new Promise(() => {}));
    vi.mocked(listRegisteredSources).mockReturnValue(new Promise(() => {}));
    await act(async () => {
      void queryClient.refetchQueries({ queryKey: ["pages"] });
      void queryClient.refetchQueries({ queryKey: ["registeredSources"] });
      await new Promise((resolve) => setTimeout(resolve, 30));
    });
    expect(queryClient.getQueryState(["pages", "active"])?.fetchStatus).toBe("fetching");
    expect(queryClient.getQueryState(["pages", "draft"])?.fetchStatus).toBe("fetching");
    expect(queryClient.getQueryState(["registeredSources"])?.fetchStatus).toBe("fetching");
    expect(screen.getByTestId("browser-welcome")).toBeInTheDocument();
  });

  it.each(["page", "source", "example", "team", "member", "member mode", "desktop", "pages loading", "sources loading", "pages failed", "sources failed"])("does not show for %s", async (condition) => {
    if (condition === "example") setExampleWikiActive(true);
    if (condition === "page") vi.mocked(listPagesExplicitBrowse).mockResolvedValue([page()]);
    if (condition === "source") vi.mocked(listRegisteredSources).mockResolvedValue([{ id: "source" }] as never);
    if (condition === "pages loading") vi.mocked(listPagesExplicitBrowse).mockReturnValue(new Promise(() => {}));
    if (condition === "sources loading") vi.mocked(listRegisteredSources).mockReturnValue(new Promise(() => {}));
    if (condition === "pages failed") vi.mocked(listPagesExplicitBrowse).mockRejectedValue(new Error("failed"));
    if (condition === "sources failed") vi.mocked(listRegisteredSources).mockRejectedValue(new Error("failed"));
    if (condition === "desktop") vi.stubGlobal("__WENLAN_WEB__", false);
    if (condition === "member mode") window.history.pushState({}, "", "/app");
    const group = { key: "team:t1", team: { id: "t1", name: "Acme" }, hosted: false, owner: false, host: "https://team.example.com", shares: [] };
    const scope: ScopeState | undefined = condition === "team" ? {
      teams: [group], team: group, setScope: () => undefined, teamSpaces: new Set(),
      teamWritable: [], inScope: () => true,
    } : undefined;
    const memberAccess = condition === "member" ? teamAccessFor({ member_id: "m", name: "A", spaces: [] }) : undefined;
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    if (["team", "member", "member mode", "desktop"].includes(condition)) queryClient.setQueryData(["registeredSources"], []);
    renderOverview({ onSeeExample: vi.fn(), scope, memberAccess, queryClient });
    if (condition !== "pages loading") await waitFor(() => expect(queryClient.getQueryState(["pages", "active"])?.fetchStatus).toBe("idle"));
    if (condition === "source" || condition === "sources failed") await waitFor(() => expect(queryClient.getQueryState(["registeredSources"])?.fetchStatus).toBe("idle"));
    expect(screen.queryByTestId("browser-welcome")).not.toBeInTheDocument();
  });
});
