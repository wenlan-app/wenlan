// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider, focusManager } from "@tanstack/react-query";
import type { ComponentProps } from "react";
import { useState } from "react";
import { i18n } from "../../i18n";
import Sidebar, { SidebarToggleButton } from "./Sidebar";
import { pinPage } from "./navigation/pinnedPages";
import { invoke } from "@tauri-apps/api/core";
import { RECENT_PAGES_STORAGE_KEY } from "../../lib/recentPages";
import { RECENT_SPACES_STORAGE_KEY } from "../../lib/recentSpaces";
import { RECENT_PLACES_STORAGE_KEY } from "../../lib/recentPlaces";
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

  it("UX-FIND-4: Recent merges pages, Spaces, skills and rules by when each was opened, leaving out what is gone", async () => {
    const user = userEvent.setup();
    const now = Date.now();
    const at = new Date(now - 86_400_000).toISOString();
    const page = (id: string, title: string): Page => ({ id, title, summary: null, content: "", entity_id: null, domain: null, source_memory_ids: [], version: 1, status: "active", created_at: at, last_modified: at, last_compiled: at, storage_path: `${id}.md` });
    const space = (id: string, name: string): Space => ({ id, name, description: null, suggested: false, starred: false, sort_order: 0, memory_count: 0, entity_count: 0, created_at: 0, updated_at: 0 });
    activePages.mockResolvedValue([page("p1", "Pricing")]);
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "list_spaces") return [space("s1", "Wenlan renamed")];
      if (command === "rules_setup_held_skills") return { skills: [{ name: "release", description: null, store: "personal", scope: { kind: "every" } }], tools: [] };
      if (command === "skills_installed" || command === "skills_scan_local") return [];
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
      .toEqual(["Wenlan renamedSpaces", "releaseSkills", "PricingDocs", "GitRules"]));
    await user.click(screen.getByRole("button", { name: "release" }));
    // A skill in Recent opens as a tab, as a page does.
    expect(onOpenSkill).toHaveBeenCalledExactlyOnceWith("release");
    await user.click(screen.getByRole("button", { name: "Git" }));
    expect(onOpenRule).toHaveBeenCalledExactlyOnceWith("shared-h:Git", "Git");
    await user.click(screen.getByRole("button", { name: "Wenlan renamed" }));
    expect(onOpenSpace).toHaveBeenCalledWith("s1", "Wenlan renamed");
  });

  it("shows no Rules count while the rules load, then the final one once", async () => {
    let answer: (overview: unknown) => void = () => {};
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return SYNCED_SETUP;
      if (command === "rules_setup_personal_overview") return new Promise((resolve) => { answer = resolve; });
      if (command === "get_space_rules") return { space_id: "", space_name: "", rules_page_id: null, lines: [], saved_rules_page_ids: [] };
      return undefined;
    });
    renderSidebar();
    const rules = await screen.findByRole("button", { name: /Rules/ });
    const docs = screen.getByRole("button", { name: /Docs/ });
    // Docs has its number once its own lists answer; Rules waits for its rules.
    await vi.waitFor(() => expect(docs.querySelector(".notes-primary-count")?.textContent).toBe("0"));
    expect(rules.querySelector(".notes-primary-count")).toBeNull();
    const shown: string[] = [];
    const watch = new MutationObserver(() => shown.push(rules.querySelector(".notes-primary-count")?.textContent ?? ""));
    watch.observe(rules, { childList: true, subtree: true, characterData: true });
    answer({ shared: "## Git\n\n- Small commits.\n- Clear titles.\n", tools: [], read_when_needed: [] });
    await vi.waitFor(() => expect(rules.querySelector(".notes-primary-count")?.textContent).toBe("2"));
    await new Promise((resolve) => setTimeout(resolve, 50));
    watch.disconnect();
    expect(shown.filter(Boolean)).toEqual(["2"]);
  });

  it("UX-SKILL-55: when the rules setup cannot be read, the count leaves out the saved rules the Rules page cannot show", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") throw new Error("HTTP 422: card_needs_the_person");
      if (command === "rules_setup_personal_overview") return { shared: "## Git\n\n- Small commits.\n", tools: [], read_when_needed: [] };
      if (command === "get_space_rules") return { space_id: "", space_name: "", rules_page_id: null, lines: [], saved_rules_page_ids: [] };
      return undefined;
    });
    renderSidebar();
    const rules = await screen.findByRole("button", { name: /Rules/ });
    await vi.waitFor(() => expect(rules.querySelector(".notes-primary-count")?.textContent).toBe("0"));
  });

  it("shows no Rules count when the saved rules refuse this tab, as the Rules header does", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return SYNCED_SETUP;
      if (command === "rules_setup_personal_overview") throw new Error("HTTP 403: person only");
      if (command === "get_space_rules") return { space_id: "", space_name: "", rules_page_id: null, lines: [], saved_rules_page_ids: [] };
      return undefined;
    });
    renderSidebar();
    const rules = await screen.findByRole("button", { name: /Rules/ });
    const docs = screen.getByRole("button", { name: /Docs/ });
    await vi.waitFor(() => expect(docs.querySelector(".notes-primary-count")?.textContent).toBe("0"));
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(rules.querySelector(".notes-primary-count")).toBeNull();
  });

  it("reads the rules setup status without refetching it when the window regains focus", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return SYNCED_SETUP;
      if (command === "rules_setup_personal_overview") return { shared: "## Git\n\n- Small commits.\n", tools: [], read_when_needed: [] };
      if (command === "get_space_rules") return { space_id: "", space_name: "", rules_page_id: null, lines: [], saved_rules_page_ids: [] };
      return undefined;
    });
    renderSidebar();
    const rules = await screen.findByRole("button", { name: /Rules/ });
    await vi.waitFor(() => expect(rules.querySelector(".notes-primary-count")?.textContent).toBeTruthy());
    const statusReads = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === "rules_setup_status").length;
    const before = statusReads();
    focusManager.setFocused(false);
    focusManager.setFocused(true);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(statusReads()).toBe(before);
    focusManager.setFocused(undefined);
  });

  it("shows no Rules count while the saved rules load", async () => {
    let answer: (rules: unknown) => void = () => {};
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return SYNCED_SETUP;
      if (command === "rules_setup_personal_overview") return { shared: "## Git\n\n- Small commits.\n", tools: [], read_when_needed: [] };
      if (command === "get_space_rules") return new Promise((resolve) => { answer = resolve; });
      return undefined;
    });
    renderSidebar();
    const rules = await screen.findByRole("button", { name: /Rules/ });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(rules.querySelector(".notes-primary-count")).toBeNull();
    answer({ space_id: "", space_name: "", rules_page_id: null, lines: [], saved_rules_page_ids: [] });
    await vi.waitFor(() => expect(rules.querySelector(".notes-primary-count")?.textContent).toBe("1"));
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
    for (const name of ["Docs", "Skills", "Rules"]) expect(screen.getByRole("button", { name })).toBeInTheDocument();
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
    for (const name of ["Spaces", "Docs", "Skills", "Rules", "Graph"]) expect(screen.getByRole("button", { name })).toBeInTheDocument();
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
