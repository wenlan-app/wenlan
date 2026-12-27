// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider, focusManager } from "@tanstack/react-query";
import type { ComponentProps } from "react";
import { useState } from "react";
import { i18n } from "../../i18n";
import { setExperiment } from "../../lib/experiments";
import { setServiceFallback } from "../../lib/serviceNotices";
import { ScopeProvider, useShownScope } from "./team/scope";
import Sidebar, { shouldShowNewSidebar, SidebarToggleButton } from "./Sidebar";
import { markPageShown } from "../../lib/lastLooked";
import { pinPage } from "./navigation/pinnedPages";
import { invoke } from "@tauri-apps/api/core";
import { RECENT_PAGES_STORAGE_KEY } from "../../lib/recentPages";
import { RECENT_SPACES_STORAGE_KEY } from "../../lib/recentSpaces";
import { RECENT_PLACES_STORAGE_KEY, recordRecentPlace } from "../../lib/recentPlaces";
import type { Page, Space } from "../../lib/tauri";

const { activePages } = vi.hoisted(() => ({ activePages: vi.fn() }));
vi.mock("./pages/listAllPages", () => ({ EXPLICIT_BROWSE_QUERY_POLICY: {}, listAllActivePages: activePages, listAllDraftPages: vi.fn().mockResolvedValue([]), listAllActivePagesExplicitBrowse: activePages, listAllDraftPagesExplicitBrowse: vi.fn().mockResolvedValue([]) }));
vi.mock("./IdentityCard", () => ({
  default: ({ onOpenAbout, onOpenDetail, onOpenSettings }: {
    readonly onOpenAbout?: () => void;
    readonly onOpenDetail: (entityId: string) => void;
    readonly onOpenSettings?: () => void;
  }) => {
    const [open, setOpen] = useState(false);
    return <div data-testid="identity-card">
      <button aria-label="Account menu" onClick={() => setOpen((value) => !value)} type="button">Account</button>
      {open && <div role="menu">
        <button role="menuitem" onClick={onOpenSettings} type="button">Settings</button>
        <button role="menuitem" onClick={() => onOpenDetail("person-1")} type="button">Open identity detail</button>
        <button role="menuitem" onClick={onOpenAbout} type="button">Open identity about</button>
      </div>}
    </div>;
  },
}));

function renderSidebar(extraProps: Partial<ComponentProps<typeof Sidebar>> = {}) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <Sidebar
        hidden={false}
        mode="labels"
        onEntityClick={() => {}}
        onNavigateGraph={() => {}}
        onNavigatePages={() => {}}
        onNavigateSkills={() => {}}
        onNavigateRules={() => {}}
        onNavigateSpaces={() => {}}
        {...extraProps}
      />
    </QueryClientProvider>,
  );
}

const SYNCED_SETUP = { enabled: true, adopted: true, can_adopt: true, can_restore: true, in_sync: true, proposals: [], review_tools: {} };

describe("Sidebar workspace", () => {
  afterEach(() => vi.unstubAllGlobals());
  beforeEach(async () => {
    localStorage.clear();
    activePages.mockReset().mockResolvedValue([]);
    await i18n.changeLanguage("en");
  });

  it("shows service trouble above Settings and hides it when healthy", () => {
    renderSidebar({ newSidebar: true, onNavigateSettings: vi.fn() });
    expect(screen.queryByTestId("service-status")).toBeNull();
    act(() => setServiceFallback(true));
    expect(screen.getByTestId("service-status")).toBeVisible();
    expect(screen.getByTestId("service-status").compareDocumentPosition(screen.getByRole("button", { name: "Settings" })) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    act(() => setServiceFallback(false));
    expect(screen.queryByTestId("service-status")).toBeNull();
  });

  it("opens all Spaces when none are confirmed", async () => {
    const open = vi.fn();
    vi.mocked(invoke).mockImplementation(async command => command === "list_spaces" ? [] : undefined);
    renderSidebar({ newSidebar: true, onNavigateSpaces: open });
    await userEvent.click(await screen.findByRole("button", { name: "All Spaces" }));
    expect(open).toHaveBeenCalledWith(false);
  });

  it("uses the passed experiment value without subscribing again", async () => {
    setExperiment("new-sidebar", false);
    vi.mocked(invoke).mockImplementation(async command => command === "list_spaces" ? [] : undefined);
    renderSidebar({ newSidebar: true });
    expect(await screen.findByRole("button", { name: "All Spaces" })).toBeVisible();
  });

  it("disables New page and uses the team-page error copy while personal scope is blocked", async () => {
    const retry = vi.fn();
    const scope = { teams: [], team: null, setScope: () => {}, teamSpaces: new Set<string>(), inScope: () => false, teamWritable: [], blocked: true, teamData: { ready: false, error: true, retry, shares: undefined } } as import("./team/scope").ScopeState;
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { rerender } = render(<QueryClientProvider client={client}><ScopeProvider value={scope}><Sidebar newSidebar mode="labels" hidden={false} onEntityClick={vi.fn()} onCreatePage={vi.fn()} /></ScopeProvider></QueryClientProvider>);

    expect(screen.getByRole("button", { name: "New page" })).toBeDisabled();
    expect(screen.getByRole("alert")).toHaveTextContent("Couldn't load your pages.");
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(retry).toHaveBeenCalledOnce();

    // Said once: not again here when the screen beside it already says it.
    rerender(<QueryClientProvider client={client}><ScopeProvider value={scope}><Sidebar newSidebar scopeNoticeShown mode="labels" hidden={false} onEntityClick={vi.fn()} onCreatePage={vi.fn()} /></ScopeProvider></QueryClientProvider>);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it.each([[true, "team"], [false, undefined]])("with the new sidebar %s, a team's side wears the team tint: %s", (newSidebar, side) => {
    const scope = { teams: [], team: { key: "team:t1", name: "Acme" }, setScope: () => {}, teamSpaces: new Set<string>(), inScope: () => false, teamWritable: [], blocked: false, teamData: { ready: true, error: false, retry: vi.fn(), shares: [] } } as unknown as import("./team/scope").ScopeState;
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><ScopeProvider value={scope}><Sidebar newSidebar={newSidebar} mode="labels" hidden={false} onEntityClick={vi.fn()} /></ScopeProvider></QueryClientProvider>);
    const aside = screen.getByRole("complementary", { hidden: true });
    expect(aside.dataset.side).toBe(side);
    expect(aside.style.backgroundColor.includes("accent-sage")).toBe(!!side);
  });

  it("focuses an enabled drawer control when the switcher is disabled", () => {
    const scope = { teams: [], team: null, setScope: vi.fn(), teamSpaces: new Set<string>(), inScope: () => false, teamWritable: [], blocked: true, teamData: { ready: false, error: true, retry: vi.fn(), shares: undefined } };
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><ScopeProvider value={scope}><Sidebar newSidebar mode="labels" hidden={false} presentation="overlay" open onEntityClick={vi.fn()} switcher={() => <button disabled>Switcher</button>} /></ScopeProvider></QueryClientProvider>);
    expect(screen.getByRole("button", { name: "Retry" })).toHaveFocus();
  });

  it("with the new sidebar off, opening the drawer while Search is disabled leaves focus where it was, as before", () => {
    renderSidebar({ presentation: "overlay", open: true, onOpenSearch: vi.fn(), searchDisabled: true });
    expect(document.body).toHaveFocus();
  });

  it("UX-FIND-4 with the new sidebar, says a source cannot be reached and goes straight to it", async () => {
    const broken = { id: "gone", path: "/Volumes/Backup/Research/", status: { Unavailable: "missing" } };
    vi.mocked(invoke).mockImplementation(async command => command === "list_registered_sources" ? [broken] : command === "list_spaces" ? [] : undefined);
    const openSource = vi.fn();
    renderSidebar({ newSidebar: true, onNavigateActivity: vi.fn(), onOpenSource: openSource });
    await userEvent.click(await screen.findByRole("button", { name: "1 source can't be reached" }));
    await userEvent.click(within(screen.getByTestId("activity-summary-sources")).getByRole("button", { name: "Take a look" }));
    expect(openSource).toHaveBeenCalledWith(broken);
  });

  it("keeps the Activity row's click apart from the other links to Activity", async () => {
    const broken = { id: "gone", path: "/Volumes/Backup/Research/", status: { Unavailable: "missing" } };
    vi.mocked(invoke).mockImplementation(async command => command === "list_registered_sources" ? [broken] : command === "list_spaces" ? [] : undefined);
    const row = vi.fn();
    const link = vi.fn();
    renderSidebar({ newSidebar: true, onActivityRow: row, onNavigateActivity: link, onOpenSource: vi.fn() });
    await userEvent.click(await screen.findByRole("button", { name: "1 source can't be reached" }));
    await userEvent.click(screen.getByTestId("activity-summary-open"));
    expect([row.mock.calls.length, link.mock.calls.length]).toEqual([0, 1]);
    await userEvent.click(screen.getByRole("button", { name: "Activity" }));
    expect([row.mock.calls.length, link.mock.calls.length]).toEqual([1, 1]);
  });

  it("with the new sidebar, shows no Activity row of its own while every source can be reached", async () => {
    vi.mocked(invoke).mockImplementation(async command => command === "list_registered_sources" || command === "list_spaces" ? [] : undefined);
    renderSidebar({ newSidebar: true, onNavigateActivity: vi.fn(), onOpenSource: vi.fn() });
    expect(await screen.findByRole("button", { name: "All Spaces" })).toBeVisible();
    expect(screen.queryByTestId("activity-status")).toBeNull();
  });

  it("shows a retry on missing team data and retains lists after a failed refetch", async () => {
    setExperiment("new-sidebar", false);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
    let fail = true;
    vi.mocked(invoke).mockImplementation(async command => {
      if (["list_shares", "team_status", "team_memberships"].includes(command)) {
        if (fail) throw new Error("offline");
        return command === "team_status" ? { members: [], spaces: [] } : command === "list_shares" ? { shares: [] } : [];
      }
      if (command === "list_spaces") return [];
      return undefined;
    });
    function Shell() {
      const scope = useShownScope();
      return <ScopeProvider value={scope}><Sidebar newSidebar mode="labels" hidden={false} onEntityClick={vi.fn()} /></ScopeProvider>;
    }
    render(<QueryClientProvider client={client}><Shell /></QueryClientProvider>);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load your Spaces.");
    fail = false;
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: "All Spaces" })).toBeVisible();
    fail = true;
    await act(async () => { await client.refetchQueries({ queryKey: ["shares"] }); });
    await waitFor(() => expect(screen.getByRole("button", { name: "All Spaces" })).toBeVisible());
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("names a change in Recent as the shared writer does, for an edit after the page was last shown", async () => {
    setExperiment("new-sidebar", true);
    activePages.mockResolvedValue([{ id: "p1", title: "Pricing", status: "active", storage_path: "Pricing.md" }]);
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({
      version: 1, entries: [{ id: "p1", title: "Pricing", visitedAt: Date.now() - 5000 }],
    }));
    markPageShown("private", "p1", 1);
    vi.mocked(invoke).mockImplementation(async command => command === "get_page_revisions"
      ? { entries: [], history: [{ kind: "ai_edit", at: Math.floor(Date.now() / 1000), version: 2, edited_by: "ai:claude-code", changed_sentences: 1 }] }
      : undefined);
    renderSidebar({ newSidebar: true, onOpenPinnedPage: vi.fn() });
    expect(await within(await screen.findByRole("group", { name: "Recent" })).findByText("Changed by Claude Code")).toBeVisible();
  });

  it("shows a change in Recent only while it is newer than the version last opened, and none when it is not clear who made it", async () => {
    setExperiment("new-sidebar", true);
    activePages.mockResolvedValue([{ id: "p1", title: "Pricing", status: "active", storage_path: "Pricing.md" }]);
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({
      version: 1, entries: [{ id: "p1", title: "Pricing", visitedAt: Date.now() - 5000 }],
    }));
    let agent = "claude-code";
    vi.mocked(invoke).mockImplementation(async command => command === "get_page_revisions"
      ? { entries: [], history: [{ kind: "ai_edit", at: Math.floor(Date.now() / 1000), version: 2, edited_by: "agent_refresh", agent, changed_sentences: 1 }] }
      : undefined);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const view = () => (
      <QueryClientProvider client={client}>
        <Sidebar newSidebar mode="labels" hidden={false} onEntityClick={vi.fn()} onOpenPinnedPage={vi.fn()} />
      </QueryClientProvider>
    );
    render(view());
    const recent = await screen.findByRole("group", { name: "Recent" });
    // A page never opened in the main view has no record to be newer than.
    await waitFor(() => expect(client.getQueryData(["page-revisions", "p1"])).toBeDefined());
    expect(within(recent).queryByText(/Changed/)).toBeNull();
    act(() => markPageShown("private", "p1", 1));
    expect(await within(recent).findByText("Changed by Claude Code")).toBeVisible();
    // The same version by a writer nobody can be sure of is not announced.
    agent = "";
    await act(async () => { await client.invalidateQueries({ queryKey: ["page-revisions", "p1"] }); });
    await waitFor(() => expect(within(recent).queryByText(/Changed/)).toBeNull());
    // A teammate's tool or an id nothing names never prints the id.
    for (const raw of ["123456@team.ben", "123456"]) {
      agent = raw;
      await act(async () => { await client.invalidateQueries({ queryKey: ["page-revisions", "p1"] }); });
      await waitFor(() => expect(client.getQueryData<{ history: { agent: string }[] }>(["page-revisions", "p1"])?.history[0].agent).toBe(raw));
      expect(within(recent).queryByText(/123456/)).toBeNull();
    }
    agent = "claude-code";
    await act(async () => { await client.invalidateQueries({ queryKey: ["page-revisions", "p1"] }); });
    expect(await within(recent).findByText("Changed by Claude Code")).toBeVisible();
    // Opening the page in the main view records that version, and Recent stops announcing it, with no other render.
    act(() => markPageShown("private", "p1", 2));
    expect(within(recent).queryByText(/Changed/)).toBeNull();
  });

  it("ignores the experiment for a team member in the browser", () => {
    expect(shouldShowNewSidebar(true, true)).toBe(false);
    expect(shouldShowNewSidebar(true, false)).toBe(true);
    expect(shouldShowNewSidebar(false, false)).toBe(false);
  });

  it("reads revisions only for visible visits, never in the icon rail, hidden sidebar or closed drawer", async () => {
    setExperiment("new-sidebar", true);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
    const pages = [{ id: "p1", title: "Pricing", status: "active", storage_path: "Pricing.md" },
      { id: "p2", title: "Notes", status: "active", storage_path: "Notes.md" }];
    client.setQueryData(["pages", "inventory", "passive", "active"], pages);
    activePages.mockResolvedValue(pages);
    pinPage({ id: "p1", title: "Pricing" });
    client.setQueryData(["page", "p2"], { id: "p2" });
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({
      version: 1, entries: [{ id: "p1", title: "Pricing", visitedAt: Date.now() - 5000 }, { id: "p2", title: "Notes", visitedAt: Date.now() - 5000 }],
    }));
    markPageShown("private", "p1", 1);
    markPageShown("private", "p2", 1);
    let agent = "cursor";
    const revisions = vi.fn(() => ({ entries: [], history: [{ kind: "ai_edit", at: Math.floor(Date.now() / 1000), version: 2, edited_by: "agent_refresh", agent, changed_sentences: 1 }] }));
    vi.mocked(invoke).mockImplementation(async command => {
      if (command === "get_page_revisions") return revisions();
      if (command === "rules_setup_status") return { enabled: false };
      return undefined;
    });
    const sidebar = (props: Partial<ComponentProps<typeof Sidebar>>) => (
      <QueryClientProvider client={client}>
        <Sidebar newSidebar mode="labels" hidden={false} onEntityClick={vi.fn()} onOpenPinnedPage={vi.fn()} {...props} />
      </QueryClientProvider>
    );
    const { rerender } = render(sidebar({ mode: "icons" }));
    rerender(sidebar({ hidden: true }));
    rerender(sidebar({ presentation: "overlay", open: false }));
    expect(revisions).not.toHaveBeenCalled();
    rerender(sidebar({ presentation: "overlay", open: true }));
    expect(await screen.findByTitle("Notes")).toBeVisible();
    expect(revisions).toHaveBeenCalledOnce();
    expect(await within(screen.getByRole("group", { name: "Recent" })).findByText(/Cursor/)).toBeVisible();
    expect(within(screen.getByRole("group", { name: "Starred" })).queryByText(/Cursor/)).toBeNull();
    agent = "claude-code";
    await act(async () => { await client.invalidateQueries({ queryKey: ["page", "p2"] }); });
    expect(await within(screen.getByRole("group", { name: "Recent" })).findByText(/Claude/)).toBeVisible();
    expect(revisions).toHaveBeenCalledTimes(2);
  });

  it("shows confirmed Spaces with stars first, a remainder count, and Settings last", async ({ onTestFinished }) => {
    setExperiment("new-sidebar", true);
    const bounds = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return new DOMRect(0, 0, 200, this.classList.contains("notes-new-sidebar-space-list") ? 88 : 44);
    });
    onTestFinished(() => bounds.mockRestore());
    const openSpaces = vi.fn();
    const spaces = ["Work", "Writing", "Shared", "Suggested"].map((name, index) => ({
      name, id: name, sort_order: index, starred: name === "Shared", suggested: name === "Suggested",
    }));
    vi.mocked(invoke).mockImplementation(async command => {
      if (command === "list_spaces") return spaces;
      if (command === "rules_setup_status") return { enabled: false };
      return undefined;
    });
    renderSidebar({ newSidebar: true, activeNavigation: "spaces", activeSpaceId: "Shared", onNavigateActivity: vi.fn(), onNavigateSpaces: openSpaces, onNavigateSettings: vi.fn() });
    const more = await screen.findByRole("button", { name: "More (2)" });
    expect(screen.getByTitle("Shared")).toBeVisible();
    expect(screen.getByTitle("Shared")).toHaveAttribute("aria-current", "page");
    expect(screen.getByTitle("Shared")).toHaveAttribute("data-active", "true");
    expect(more).not.toHaveAttribute("aria-current");
    expect(screen.getByRole("button", { name: "Pages" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Skills" })).toBeVisible();
    expect(screen.getAllByRole("button").pop()).toBe(screen.getByRole("button", { name: "Settings" }));
    await userEvent.click(more);
    expect(openSpaces).toHaveBeenCalledWith(false);
  });

  it("uses the only available row for More and skips legacy Recent queries", async () => {
    setExperiment("new-sidebar", true);
    const calls = vi.mocked(invoke).mockClear().mockImplementation(async command => {
      if (command === "list_spaces") return [{ id: "1", name: "First" }, { id: "2", name: "Second" }];
      return undefined;
    });
    // An open Space with no row of its own is marked on the last row.
    renderSidebar({ newSidebar: true, activeNavigation: "spaces", activeSpaceId: "2" });
    expect(await screen.findByRole("button", { name: "More (2)" })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByTitle("First")).toBeNull();
    expect(calls.mock.calls.map(([command]) => command).filter(command =>
      ["rules_setup_status", "rules_setup_personal_overview", "rules_setup_held_skills"].includes(command))).toEqual([]);
  });

  it("waits for memberships before showing cached Starred, Recent or Spaces", async () => {
    setExperiment("new-sidebar", true);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
    const pages = ["Star", "Visit"].map(id => ({ id, title: id, status: "active", storage_path: id + ".md" }));
    client.setQueryData(["pages", "inventory", "passive", "active"], pages);
    client.setQueryData(["spaces"], [{ id: "1", name: "Work" }]);
    client.setQueryData(["team"], { members: [], spaces: [] });
    client.setQueryData(["shares"], []);
    pinPage(pages[0]);
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({
      version: 1, entries: [{ id: "Visit", title: "Visit", visitedAt: Date.now() - 5000 }],
    }));
    let finish!: (memberships: never[]) => void;
    const memberships = new Promise<never[]>(resolve => { finish = resolve; });
    vi.mocked(invoke).mockImplementation(async command => command === "team_memberships" ? memberships : undefined);
    function Shell() {
      const scope = useShownScope();
      return <ScopeProvider value={scope}>
        <Sidebar newSidebar mode="labels" hidden={false} onEntityClick={vi.fn()} onOpenPinnedPage={vi.fn()} />
      </ScopeProvider>;
    }
    render(<QueryClientProvider client={client}><Shell /></QueryClientProvider>);
    expect(screen.queryByText(/^(Starred|Recent|Spaces)$/)).toBeNull();
    finish([]);
    expect(await screen.findByTitle("Star")).toBeVisible();
    expect(screen.getByTitle("Visit")).toBeVisible();
    expect(screen.getByRole("button", { name: "More (1)" })).toBeVisible();
  });

  it("UX-FIND-4: Recent merges pages, Spaces, skills and rules by when each was opened, leaving out what is gone", async () => {
    const user = userEvent.setup();
    const now = Date.now();
    const at = new Date(now - 86_400_000).toISOString();
    const page = (id: string, title: string): Page => ({ id, title, summary: null, content: "", entity_id: null, domain: null, source_memory_ids: [], version: 1, status: "active", created_at: at, last_modified: at, last_compiled: at, storage_path: `${id}.md` });
    const space = (id: string, name: string): Space => ({ id, name, description: null, suggested: false, starred: false, sort_order: 0, memory_count: 0, entity_count: 0, created_at: 0, updated_at: 0 });
    activePages.mockResolvedValue([page("p1", "Pricing")]);
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "list_spaces") return [space("s1", "Wenlan renamed")];
      if (command === "get_space_folders") return false;
      if (command === "rules_setup_held_skills") return { skills: [{ name: "release", description: null, store: "personal", scope: { kind: "every" } }], tools: [] };
      if (command === "rules_setup_status") return SYNCED_SETUP;
      if (command === "rules_setup_personal_overview") return { shared: "## Git\n\n- Small commits.\n", tools: [], read_when_needed: [] };
      return undefined;
    });
    localStorage.setItem(RECENT_PAGES_STORAGE_KEY, JSON.stringify({ version: 1, entries: [{ id: "p1", title: "Pricing", visitedAt: now - 5 }] }));
    localStorage.setItem(RECENT_SPACES_STORAGE_KEY, JSON.stringify({ version: 1, entries: [
      { id: "s1", name: "Wenlan", visitedAt: now - 1 }, { id: "gone", name: "Deleted Space", visitedAt: now - 2 },
    ] }));
    localStorage.setItem(RECENT_PLACES_STORAGE_KEY, JSON.stringify({ version: 1, entries: [
      { kind: "skill", id: "removed", title: "removed", visitedAt: now - 3 },
      { kind: "skill", id: "release", title: "release", visitedAt: now - 4 },
      { kind: "rule", id: "shared-h:Git", title: "Git (old name)", visitedAt: now - 6 },
      { kind: "rule", id: "shared-h:Removed", title: "Removed", visitedAt: now },
    ] }));
    const onOpenSkill = vi.fn();
    const onOpenRule = vi.fn();
    const onOpenSpace = vi.fn();
    renderSidebar({ onOpenPinnedPage: vi.fn(), onOpenSkill, onOpenRule, onOpenSpace });
    const group = await screen.findByRole("group", { name: "Recent" });
    await vi.waitFor(() => expect([...group.querySelectorAll("button")].map((row) => row.textContent))
      .toEqual(["Wenlan renamed", "release", "Pricing", "Git"]));
    const sections = ["Docs", "Plugins", "Rules"];
    expect(sections.map((name) => screen.getByRole("button", { name }).textContent)).toEqual(sections);
    await user.click(screen.getByRole("button", { name: "release" }));
    // A skill in Recent opens as a tab, as a page does.
    expect(onOpenSkill).toHaveBeenCalledExactlyOnceWith("release");
    await user.click(screen.getByRole("button", { name: "Git" }));
    expect(onOpenRule).toHaveBeenCalledExactlyOnceWith("shared-h:Git", "Git");
    await user.click(screen.getByRole("button", { name: "Wenlan renamed" }));
    expect(onOpenSpace).toHaveBeenCalledWith("s1", "Wenlan renamed");
  });

  it("reads the rules setup status without refetching it when the window regains focus", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return SYNCED_SETUP;
      if (command === "rules_setup_personal_overview") return { shared: "## Git\n\n- Small commits.\n", tools: [], read_when_needed: [] };
      if (command === "get_space_rules") return { space_id: "", space_name: "", rules_page_id: null, lines: [], saved_rules_page_ids: [] };
      return undefined;
    });
    recordRecentPlace({ kind: "rule", id: "shared-h:Git", title: "Git" });
    renderSidebar({ onOpenPinnedPage: vi.fn() });
    await screen.findByRole("button", { name: "Git" });
    const statusReads = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === "rules_setup_status").length;
    const before = statusReads();
    focusManager.setFocused(false);
    focusManager.setFocused(true);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(statusReads()).toBe(before);
    focusManager.setFocused(undefined);
  });

  it("UX-SKILL-2: lists each Space's pinned How I work page with its Space, so two are never confused", () => {
    pinPage({ id: "rules-a", title: "How I work — Wenlan" });
    pinPage({ id: "rules-b", title: "How I work — Client" });
    pinPage({ id: "doc", title: "Pricing" });
    renderSidebar({ onOpenPinnedPage: vi.fn() });
    expect(screen.getByText("How I work · Wenlan")).toBeInTheDocument();
    expect(screen.getByText("How I work · Client")).toBeInTheDocument();
    expect(screen.getByText("Pricing")).toBeInTheDocument();
  });

  it("hides native service and account controls but keeps Settings reachable in the production web build", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    const user = userEvent.setup();
    const onNavigateSettings = vi.fn();
    renderSidebar({ onNavigateSettings, onOpenAbout: vi.fn() });
    expect(screen.queryByTestId("identity-card")).not.toBeInTheDocument();
    expect(document.querySelector(".service-status")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(onNavigateSettings).toHaveBeenCalledOnce();
  });

  it("shows the 240px labels navigation without an inventory panel", () => {
    const { container } = renderSidebar();
    const aside = screen.getByRole("complementary", { name: "Primary navigation" });
    expect(aside).toHaveStyle({ width: "var(--workspace-sidebar-width, 240px)" });
    expect(container.querySelector(".notes-icon-rail")).toBeInTheDocument();
    expect(container.querySelector(".notes-workspace-panel")).not.toBeInTheDocument();
    for (const name of ["Docs", "Plugins", "Rules"]) expect(screen.getByRole("button", { name })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Spaces" })).toBeInTheDocument();
    // Every destination is on the left; memories and sources have no page.
    expect(screen.getByRole("button", { name: "Graph" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "More" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Sources" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Memories" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Home" })).not.toBeInTheDocument();
  });

  it("keeps the icon-only navigation operable", async () => {
    const user = userEvent.setup();
    const onNavigatePages = vi.fn();
    renderSidebar({ mode: "icons", onNavigatePages });

    const aside = screen.getByRole("complementary", { name: "Primary navigation" });
    expect(aside).toHaveStyle({ width: "64px" });
    expect(aside).not.toHaveAttribute("aria-hidden", "true");
    expect(screen.queryByRole("region", { name: "Notes" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Docs" }));
    expect(onNavigatePages).toHaveBeenCalledTimes(1);
  });

  it("UX-FIND-4: puts Graph on the left, with no More, Topics, Memories or Sources", () => {
    renderSidebar({ onNavigateEntities: vi.fn() });
    for (const name of ["Spaces", "Docs", "Plugins", "Rules", "Graph"]) expect(screen.getByRole("button", { name })).toBeInTheDocument();
    for (const name of ["More", "Topics", "Memories", "Sources", "Home"]) expect(screen.queryByRole("button", { name })).not.toBeInTheDocument();
  });

  it("keeps page and memory inventory out of global navigation", () => {
    const { container } = renderSidebar();
    expect(container.querySelector(".notes-inventory-panel")).not.toBeInTheDocument();
    expect(container.querySelector(".notes-memory-panel")).not.toBeInTheDocument();
  });

  it("opens the graph from the left, marks it while there, and keeps Settings in the account menu", async () => {
    const user = userEvent.setup();
    const onNavigateGraph = vi.fn();
    const onNavigateSettings = vi.fn();
    renderSidebar({ onNavigateGraph, onNavigateSettings, activeNavigation: "graph" });

    const graph = screen.getByRole("button", { name: "Graph" });
    expect(graph).toHaveAttribute("aria-current", "page");
    await user.click(graph);
    expect(onNavigateGraph).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Account menu" }));
    await user.click(screen.getByRole("menuitem", { name: "Settings" }));
    expect(onNavigateSettings).toHaveBeenCalledTimes(1);
  });

  it("closes the narrow drawer after navigation", async () => {
    const user = userEvent.setup();
    const onRequestClose = vi.fn();
    const onNavigateGraph = vi.fn();
    renderSidebar({
      open: true,
      presentation: "overlay",
      onRequestClose,
      onNavigateGraph,
    });

    await user.click(screen.getByRole("button", { name: "Graph" }));
    expect(onNavigateGraph).toHaveBeenCalledTimes(1);
    expect(onRequestClose).toHaveBeenCalledTimes(1);
  });

  it("keeps the closed narrow drawer out of the accessibility tree", () => {
    renderSidebar({ hidden: true, open: false, presentation: "overlay" });
    expect(screen.queryByRole("button", { name: "Docs" })).not.toBeInTheDocument();
  });

  it("removes hidden desktop navigation from the focusable accessibility surface", () => {
    const { container } = renderSidebar({ hidden: true, mode: "icons" });
    const aside = container.querySelector(".notes-workspace-sidebar");
    expect(aside).toHaveAttribute("aria-hidden", "true");
    expect(aside).toHaveAttribute("inert");
    expect(screen.queryByRole("button", { name: "Docs" })).not.toBeInTheDocument();
  });

  it("keeps account controls in the bottom utilities", async () => {
    const user = userEvent.setup();
    const onOpenAbout = vi.fn();
    renderSidebar({ onOpenAbout, mode: "icons" });
    await user.click(screen.getByRole("button", { name: "Account menu" }));
    await user.click(screen.getByRole("menuitem", { name: "Open identity about" }));
    expect(onOpenAbout).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("identity-card").closest(".notes-rail-utilities")).not.toBeNull();
  });

  it("keeps the shared header toggle named and expanded in both states", () => {
    const { rerender } = render(<SidebarToggleButton collapsed={false} onToggle={() => {}} />);
    expect(screen.getByRole("button", { name: "Hide sidebar" })).toHaveClass("mem-icon-action", "workspace-panel-toggle");
    expect(screen.getByRole("button", { name: "Hide sidebar" })).toHaveAttribute("aria-expanded", "true");
    rerender(<SidebarToggleButton collapsed onToggle={() => {}} />);
    expect(screen.getByRole("button", { name: "Show sidebar" })).toHaveAttribute("data-sidebar-toggle", "true");
    expect(screen.getByRole("button", { name: "Show sidebar" })).toHaveAttribute("aria-expanded", "false");
  });
});
