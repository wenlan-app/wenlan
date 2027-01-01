// SPDX-License-Identifier: AGPL-3.0-only
import { isTeamMemberMode } from "../../../web/team";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import { toast } from "sonner";
import { ScopeProvider } from "../team/scope";
import { getSpaceFolders, teamJoinedLibrary, knowledgeFolderCreate, knowledgeFoldersList, listSpaceRulesSuggestions, skillsFromLibraryEnabled, type Page, type PersonalRulesOverview, type RulesSetupStatus } from "../../../lib/tauri";
import { readPinnedPages } from "../navigation/pinnedPages";
import { readRecentPlaces } from "../../../lib/recentPlaces";
import { RuleTabView } from "../skills/TileTabView";
import { TileListMemoryContext, type TileListMemory } from "../skills/tileListMemory";
import { storeRuleTiles } from "../skills/RulesStoreList";
import { SkillsList } from "../skills/SkillsList";
import { SectionListPage, type SectionListPageProps } from "./SectionListPage";
import { listAllArchivedPagesExplicitBrowse } from "./listAllPages";
import { WebFrame } from "../../../web/NotConnectedNote";
import { TeamAccessProvider, teamAccessFor } from "../../../web/teamAccess";

/** Rules the visible tiles hold: each tile's count, a rules page counting as one. */
function tileRuleSum(store: HTMLElement): number {
  return [...store.querySelectorAll<HTMLElement>(".skills-list-tiles > .skills-list-tile")].reduce((sum, tile) =>
    sum + (tile.hasAttribute("data-page-id") ? 1 : Number(/^(\d+)/.exec(tile.querySelector(".rules-tile-count")?.textContent ?? "")?.[1] ?? 0)), 0);
}

const { active, drafts } = vi.hoisted(() => ({ active: vi.fn(), drafts: vi.fn() }));
vi.mock("./listAllPages", () => ({ EXPLICIT_BROWSE_QUERY_POLICY: {}, listAllActivePages: active, listAllDraftPages: drafts, listAllActivePagesExplicitBrowse: active, listAllDraftPagesExplicitBrowse: drafts, ARCHIVED_PAGES_QUERY_KEY: ["archived-pages"], listAllArchivedPagesExplicitBrowse: vi.fn().mockResolvedValue([]), isKnowledgePage: () => true }));
vi.mock("sonner", () => ({ toast: vi.fn() }));
vi.mock("../../../web/team", async (original) => ({ ...await original<typeof import("../../../web/team")>(), isTeamMemberMode: vi.fn(() => false) }));
vi.mock("../../../lib/tauri", async (original) => ({
  ...await original<typeof import("../../../lib/tauri")>(),
  knowledgeFoldersList: vi.fn(),
  knowledgeFolderCreate: vi.fn(),
  getSpaceFolders: vi.fn().mockResolvedValue(false),
  skillsFromLibraryEnabled: vi.fn(),
  listSpaceRulesSuggestions: vi.fn(),
  listShares: vi.fn().mockResolvedValue([]),
  teamJoinedLibrary: vi.fn(),
}));

const DAY = 86_400_000;
// One time for every page, so pages that change "at the same moment" sort by
// title and never by which millisecond the fixture happened to be built in.
const AT = new Date(Date.now() - DAY - 60_000).toISOString();
const page = (id: string, overrides: Partial<Page> = {}): Page => {
  const at = AT;
  return { id, title: id, summary: null, content: "", entity_id: null, domain: null, source_memory_ids: [], version: 1, status: "active", created_at: at, last_modified: at, last_compiled: at, ...overrides };
};

function setup(props: Partial<SectionListPageProps> = {}) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn(), onFindSkills: vi.fn(), onOpenRule: vi.fn() };
  render(<QueryClientProvider client={client}><SectionListPage section="docs" {...handlers} {...props} /></QueryClientProvider>);
  return handlers;
}

beforeEach(async () => {
  vi.mocked(invoke).mockReset();
  localStorage.clear();
  await i18n.changeLanguage("en");
  active.mockReset().mockResolvedValue([
    page("Pricing", { storage_path: "pricing.md" }),
    page("Plan", { storage_path: "Work/plan.md" }),
    page("Deep", { storage_path: "Work/Research/deep.md" }),
    page("Git rules", { storage_path: "Rules/git.md" }),
    page("How I work — Wenlan", { space: "Wenlan" }),
    page("Release notes", { storage_path: "Skills/release-notes.md" }),
  ]);
  drafts.mockReset().mockResolvedValue([]);
  vi.mocked(knowledgeFoldersList).mockReset().mockResolvedValue({ folders: [
    { path: "Work", name: "Work", parent_path: "" }, { path: "Work/Research", name: "Research", parent_path: "Work" },
    { path: "Empty", name: "Empty", parent_path: "" }, { path: "Rules", name: "Rules", parent_path: "" }, { path: "Skills", name: "Skills", parent_path: "" },
  ], truncated: false });
  vi.mocked(knowledgeFolderCreate).mockReset();
  vi.mocked(getSpaceFolders).mockReset().mockResolvedValue(false);
  vi.mocked(toast).mockReset();
  vi.mocked(skillsFromLibraryEnabled).mockReset().mockResolvedValue(false);
  vi.mocked(listSpaceRulesSuggestions).mockReset().mockResolvedValue([]);
});

/** The tool chips and "Last check" sit behind the status line; open it. */
async function openToolsLine() {
  const toggle = await waitFor(() => {
    const found = document.querySelector<HTMLButtonElement>(".rules-setup-line-toggle");
    if (!found) throw new Error("status line not shown yet");
    return found;
  });
  if (toggle.getAttribute("aria-expanded") !== "true") await userEvent.click(toggle);
  return screen.findByTestId("rules-tools");
}

/** Waits until the page has asked the daemon for this. */
function calledWith(command: string) {
  return waitFor(() => expect(vi.mocked(invoke).mock.calls.some(([name]) => name === command)).toBe(true));
}

async function rulesTileSection(readySelector = ".skills-list-tile:not([data-page-id]) .rules-tile-count") {
  const list = await screen.findByTestId("section-list");
  return waitFor(() => {
    const section = list.querySelector<HTMLElement>(".rules-tiles");
    if (!section?.querySelector(readySelector)) throw new Error("Rules tiles are not loaded yet");
    return section;
  });
}

describe("personal rules setup in the section lists", () => {
  const synced: RulesSetupStatus = {
    enabled: true, adopted: true, can_adopt: true, can_restore: true, in_sync: true, proposals: [], review_tools: {},
  };

  /** A skill whose author published a new version: it waits for an answer on Skills only. */
  const newVersion = { id: "u1", kind: "skill_update", answers: ["dismiss"],
    update: { name: "Release notes", upstream: { kind: "npm", package: "release-notes", version: "1", directory: "" }, status: { state: "available", revision: "2" } } };
  const setupSection = () => screen.getByRole("region", { name: "Rules and skills setup" });

  it.each(["rules"] as const)("summarizes only delivered tools in %s status", async (section) => {
    const counts = { rules: 2, skills: 0, commands: 0, subagents: 0, mcp: 0 };
    const status = { ...synced, last_checked_at: 1700000000, tools: [
      { id: "cursor", name: "Cursor", state: "up_to_date" as const, counts },
      { id: "codex", name: "Codex", state: "up_to_date" as const, counts },
      { id: "muse-code", name: "Muse Code", state: "not_managed" as const, counts },
    ] };
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return status;
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      if (command === "rules_setup_skill_updates") return [];
      if (command === "get_rules_delivery") return { tools: ["cursor", "codex"].map((id) => ({ id, display_name: id, connected: true, method: "file", state: "delivered", rule_count: 2 })) };
      return undefined;
    });
    setup({ section });
    // The line says only who uses them; Muse Code, not managed yet, is no row there (Bring in is in "⋯").
    const line = await screen.findByRole("button", { name: "Used by 2 tools" });
    expect(screen.queryByRole("region", { name: "To review" })).toBeNull();
    expect(line).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText(/Last check/)).toBeNull();
    await userEvent.click(line);
    expect(screen.getByText(/Last check/)).toBeInTheDocument();
    expect(within(screen.getByTestId("rules-tools")).getByRole("button", { name: "Codex" })).toBeInTheDocument();
    // Everything is current, so there is nothing to sync.
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
    expect(screen.queryByText(/0 skills|0 commands|0 subagents|0 MCP/)).toBeNull();
  });

  it("an empty library says what to do first, in every language, with one button to Add source", async () => {
    active.mockResolvedValue([]);
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [], truncated: false });
    const onAddSource = vi.fn();
    setup({ onAddSource });
    expect(await screen.findByText("No pages yet")).toBeInTheDocument();
    expect(screen.getByText(/written from your files and past AI chats/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Add files or chats" }));
    expect(onAddSource).toHaveBeenCalledTimes(1);
    for (const [lng, line] of [["zh-Hans", "你的文件"], ["zh-Hant", "你的檔案"]] as const) {
      expect(i18n.getFixedT(lng)("sections.firstStep")).toContain(line);
    }
  });

  it("shows no first step when the only pages are archived", async () => {
    active.mockResolvedValue([]);
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [], truncated: false });
    vi.mocked(listAllArchivedPagesExplicitBrowse).mockResolvedValueOnce([page("Old", { status: "archived" })]);
    setup({ onAddSource: vi.fn(), onBrowseArchived: vi.fn() });
    expect(await screen.findByRole("button", { name: "Archived pages" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Add files or chats" })).toBeNull();
  });

  it("shows no first step when the only pages are archived and Docs has no way to browse them (Home on)", async () => {
    active.mockResolvedValue([]);
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [], truncated: false });
    vi.mocked(listAllArchivedPagesExplicitBrowse).mockResolvedValueOnce([page("Old", { status: "archived" })]);
    setup({ onAddSource: vi.fn() });
    await screen.findByText("No pages yet");
    await waitFor(() => expect(listAllArchivedPagesExplicitBrowse).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.queryByRole("button", { name: "Add files or chats" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Archived pages" })).toBeNull();
  });

  it("the first-step action is a button like New", async () => {
    active.mockResolvedValue([]);
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [], truncated: false });
    setup({ onAddSource: vi.fn() });
    expect(await screen.findByRole("button", { name: "Add files or chats" })).toHaveClass("section-list-new-button");
  });

  it("never says every tool is up to date while shared rules wait for a sync", async () => {
    const counts = { rules: 2, skills: 0, commands: 0, subagents: 0, mcp: 0 };
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return { ...synced, in_sync: false, sync_needed: true, tools: [
        { id: "cursor", name: "Cursor", state: "up_to_date", counts },
      ] };
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      if (command === "rules_setup_skill_updates") return [];
      if (command === "get_rules_delivery") return { tools: [{ id: "cursor", display_name: "Cursor", connected: true, method: "file", state: "delivered", rule_count: 2 }] };
      return undefined;
    });
    setup({ section: "rules" });
    expect(await screen.findByRole("button", { name: "Sync now" })).toBeInTheDocument();
    expect(screen.queryByText(/is up to date|are up to date/)).toBeNull();
  });

  it("UX-SKILL-42: the Skills tab shows no tools line or pill above its tiles", async () => {
    const counts = { rules: 2, skills: 0, commands: 0, subagents: 0, mcp: 0 };
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return { ...synced, tools: [
        { id: "cursor", name: "Cursor", state: "up_to_date", counts },
        { id: "codex", name: "Codex", state: "needs_review", counts },
      ] };
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      return undefined;
    });
    setup({ section: "skills" });
    await screen.findByRole("button", { name: "More skills actions" });
    await calledWith("rules_setup_review_list");
    expect(document.querySelector(".rules-setup-line-toggle")).toBeNull();
    expect(screen.queryByText(/Used by|need you|needs you/)).toBeNull();
  });

  it.each(["rules"] as const)("lists only problem tools in %s status", async (section) => {
    const counts = { rules: 2, skills: 0, commands: 0, subagents: 0, mcp: 0 };
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return { ...synced, tools: [
        { id: "cursor", name: "Cursor", state: "up_to_date", counts },
        { id: "codex", name: "Codex", state: "needs_review", counts },
      ] };
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      if (command === "rules_setup_skill_updates") return [];
      if (command === "get_rules_delivery") return { tools: ["cursor", "codex"].map((id) => ({ id, display_name: id, connected: true, method: "file", state: "delivered", rule_count: 2 })) };
      return undefined;
    });
    setup({ section });
    // Each page lists only what there is to answer: a tool with no card is no row and no pill.
    expect(await screen.findByRole("button", { name: "Used by 2 tools" })).toBeInTheDocument();
    expect(screen.queryByText("Needs review · Nothing to answer yet")).toBeNull();
    expect(screen.queryByRole("region", { name: "To review" })).toBeNull();
    expect(screen.queryByText(/0 skills|0 commands|0 subagents|0 MCP/)).toBeNull();
  });

  it.each(["rules"] as const)("shows managed tools and only real other connections on %s", async (section) => {
    const row = (id: string, display_name = id) => ({ id, display_name, connected: true, method: "mcp", state: "on_request", rule_count: 0 });
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return synced;
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      if (command === "rules_setup_skill_updates") return [];
      if (command === "get_rules_delivery") return { tools: [row("codex", "Codex"), row("example-client", "Example Client"),
        ...["wenlan", "web-ai", "wenlan-setup", "wenlan-cli", "remote-mcp", "codex-mcp-client", "codex-ulw-loop", "codex:01a10ab0-f674-7092-b309-71f62926e293"].map((id) => row(id))] };
      return undefined;
    });
    setup({ section });
    const header = await openToolsLine();
    const link = await within(header).findByRole("button", { name: "+1 other connection" });
    expect(within(header).getByRole("button", { name: "Codex" })).toBeInTheDocument();
    expect(header).not.toHaveTextContent("Used in");
    await userEvent.click(link);
    expect(header).toHaveTextContent("Example Client");
    const others = header.querySelector(".rules-tools-other-list");
    expect(others).toHaveTextContent(/^Example Client$/);
    expect(header.querySelector(".rules-tools-list")).not.toHaveTextContent(/wenlan|web-ai|remote-mcp|codex-ulw|01a10ab0/i);
  });

  it.each(["rules"] as const)("hides the other connections link when %s has only internal clients", async (section) => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return synced;
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      if (command === "rules_setup_skill_updates") return [];
      if (command === "get_rules_delivery") return { tools: ["codex", "wenlan-cli"].map((id) => ({ id, display_name: id, connected: true, method: "mcp", state: "on_request", rule_count: 0 })) };
      return undefined;
    });
    setup({ section });
    const header = await openToolsLine();
    await within(header).findByRole("button", { name: "Codex" });
    expect(within(header).queryByRole("button", { name: /other connection/ })).toBeNull();
  });

  it("UX-SKILL-19: keeps a quiet synced line and checks status without running sync", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => command === "rules_setup_status" ? synced : command === "rules_setup_review_list" ? { items: [], review_tools: {} } : undefined);
    setup({ section: "rules" });
    await openToolsLine();
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
    expect(screen.queryByRole("article")).not.toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith("rules_setup_sync");
  });

  it("UX-SKILL-19: puts pending cards only on Rules and marks their tool chip", async () => {
    const file = ".cursor/rules/wenlan.mdc";
    const pending: RulesSetupStatus = {
      ...synced, in_sync: false,
      proposals: [{ id: "1", kind: "scope", files: [file], reason: "Kept for this tool. Share across tools?", diff: "-Old\n+New" }],
      review_tools: { [file]: { id: "cursor", name: "Cursor" } },
    };
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return pending;
      if (command === "rules_setup_review_list") return {
        items: [{ id: "1", kind: "tool_edit", card: pending.proposals[0], answers: ["tool_only", "all_tools"] }, newVersion],
        review_tools: pending.review_tools,
      };
      if (command === "rules_setup_skill_updates") return [];
      if (command === "get_rules_delivery") return { tools: [
        { id: "cursor", display_name: "Cursor", connected: true, method: "file", state: "delivered", rule_count: 1 },
        { id: "codex", display_name: "Codex", connected: true, method: "file", state: "delivered", rule_count: 1 },
      ] };
      return undefined;
    });
    setup({ section: "rules" });
    const user = userEvent.setup();
    await openToolsLine();
    const chip = await screen.findByRole("button", { name: "Cursor needs review" });
    expect(chip.querySelector('[data-dot="problem"]')).toBeVisible();
    expect(screen.queryByRole("article")).not.toBeInTheDocument();
    await user.click(chip);
    // The chip opens that tool's row in the one list, in place; no banner counts it again.
    const list = screen.getByRole("region", { name: "To review" });
    expect(await within(list).findByRole("article", { name: "Cursor changed a rule" })).toBeInTheDocument();
    expect(setupSection().children).toHaveLength(3); // status line, opened tools, the one list
    expect(within(list).getByRole("button", { name: "Hide" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: / · 1 needs you$/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Codex" }).querySelector('.rules-tools-dot')).toBeNull();
    cleanup();
    setup({ section: "skills" });
    await screen.findByRole("button", { name: "More skills actions" });
    const skillList = await screen.findByRole("region", { name: "To review" });
    expect([...skillList.querySelectorAll(".rules-need-title")].map((title) => title.textContent)).toEqual(["1 skill has a new version"]);
    expect(screen.queryByRole("article")).not.toBeInTheDocument();
  });

  it("UX-SKILL-19: hides setup when the daemon reports it off", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => command === "rules_setup_status" ? { ...synced, enabled: false } : command === "rules_setup_review_list" ? { items: [newVersion], review_tools: {} } : undefined);
    setup({ section: "skills" });
    expect(await screen.findByRole("button", { name: "Open Release notes" })).toBeInTheDocument();
    await calledWith("rules_setup_status");
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.queryByTestId("rules-tools")).not.toBeInTheDocument();
    expect(screen.queryByRole("article")).not.toBeInTheDocument();
    // What waits is neither read nor shown.
    expect(screen.queryByRole("region", { name: "To review" })).toBeNull();
    expect(vi.mocked(invoke).mock.calls.map(([name]) => name)).not.toContain("rules_setup_review_list");
  });

  it("UX-SKILL-21, UX-SKILL-42: a new version is one row of what needs you on Skills, never a badge on the skill's line", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return synced;
      if (command === "rules_setup_review_list") return { items: [newVersion], review_tools: {} };
      if (command === "rules_setup_held_skills") return { skills: [{ name: "Release notes", description: null, store: "personal", scope: { kind: "every" } }], tools: ["claudecode"] };
      return undefined;
    });
    setup({ section: "skills" });
    const list = await screen.findByRole("region", { name: "To review" });
    expect(await within(list).findByText("1 skill has a new version")).toBeInTheDocument();
    const tiles = within(await screen.findByRole("region", { name: "Skills" }));
    // The whole line of the skill, not only its Open button: a state badge sits beside the button.
    const line = (await tiles.findByRole("button", { name: "Open Release notes" })).closest("li");
    expect(line).not.toBeNull();
    expect(line).not.toHaveTextContent(/version|update/i);
    // The old list of updates is not read: the review list carries them.
    expect(invoke).not.toHaveBeenCalledWith("rules_setup_skill_updates");
  });

  it("UX-SKILL-42: pressing a skill tile asks to open it as a tab, and the list keeps its search for when Back returns to it", async () => {
    active.mockResolvedValue([]);
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return synced;
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      if (command === "rules_setup_held_skills") return { skills: [
        { name: "acpx", description: null, store: "personal", scope: { kind: "every" } },
        { name: "pr-review", description: "How I review.", store: "personal", scope: { kind: "every" } },
      ], tools: ["claudecode"] };
      if (command === "skills_installed" || command === "skills_scan_local") return [];
      return undefined;
    });
    const memory: TileListMemory = new Map();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const onOpenSkill = vi.fn();
    const list = () => <QueryClientProvider client={client}><TileListMemoryContext.Provider value={memory}>
      <SectionListPage section="skills" onBrowseFolder={vi.fn()} onCreatePage={vi.fn()} onOpenDraft={vi.fn()} onOpenPage={vi.fn()} onOpenPageId={vi.fn()} onOpenSkill={onOpenSkill} />
    </TileListMemoryContext.Provider></QueryClientProvider>;
    const first = render(list());
    await userEvent.type(await screen.findByRole("searchbox"), "review");
    expect(screen.queryByRole("button", { name: /acpx/ })).toBeNull();
    const tile = screen.getByRole("button", { name: /pr-review/ });
    await userEvent.click(tile);
    expect(onOpenSkill).toHaveBeenCalledExactlyOnceWith("pr-review");
    expect(tile).not.toHaveAttribute("aria-expanded");
    // The list is left for the tab and comes back as it was: same search, same tiles.
    first.unmount();
    render(list());
    expect(await screen.findByRole("searchbox")).toHaveValue("review");
    expect(screen.queryByRole("button", { name: /acpx/ })).toBeNull();
    expect(screen.getByRole("button", { name: /pr-review/ })).toBeInTheDocument();
  });

  it("UX-SKILL-12, UX-SKILL-42: the Skills tiles count held and local skills, while standalone pages keep their own slot", async () => {
    active.mockResolvedValue([
      page("Release notes", { storage_path: "Skills/release-notes.md" }),
      page("pr-review", { storage_path: "Skills/pr-review.md" }),
    ]);
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return synced;
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      if (command === "rules_setup_held_skills") return { skills: [
        { name: "acpx", description: null, store: "personal", scope: { kind: "every" } },
        { name: "pr-review", description: "How I review.", store: "personal", scope: { kind: "every" } },
        { name: "codex-only", description: null, store: "personal", scope: { kind: "tools", tools: ["codex"] } },
        { name: "draft-guide", description: null, store: "personal", scope: { kind: "space", name: "Writing" } },
        { name: "undelivered", description: null, store: "personal", scope: { kind: "every" }, delivered: [] },
        { name: "three-tools", description: null, store: "personal", scope: { kind: "tools", tools: ["claudecode", "codexcli", "cursor"] } },
      ], tools: ["claudecode", "codexcli"] };
      // Taken in, but its safety check said "warn": the held list leaves it out.
      if (command === "skills_installed") return [
        { name: "pr-review", source: "s", skillId: "pr-review", repoPath: "", commit: "c", hash: "h", verdict: "pass", scope: { kind: "all" }, description: null, installedAt: 1, updatedAt: 1, additions: "" },
        { name: "warned-skill", source: "s", skillId: "warned-skill", repoPath: "", commit: "c", hash: "h", verdict: "warn", scope: { kind: "all" }, description: null, installedAt: 1, updatedAt: 1, additions: "" },
      ];
      if (command === "skills_scan_local") return [
        { name: "pr-review", path: "/h/.claude/skills/pr-review", description: null },
        { name: "warned-skill", path: "/h/.claude/skills/warned-skill", description: null },
        { name: "deploy-notes", path: "/h/.codex/skills/deploy-notes", description: null, tool: "codexcli", tooLarge: true },
        { name: "lint-notes", path: "/h/.codex/skills/lint-notes", description: null, tool: "codexcli" },
        // Two tools have the same skill Wenlan does not hold yet: one skill.
        { name: "lint-notes", path: "/h/.claude/skills/lint-notes", description: null, tool: "claudecode" },
      ];
      return undefined;
    });
    setup({ section: "skills" });
    expect(await screen.findByText("PR Review")).toHaveAttribute("title", "pr-review");
    expect(screen.getByRole("heading", { level: 1, name: "Skills" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open Release notes" })).toBeVisible();
    expect(screen.getAllByRole("button", { name: "Open pr-review" })).toHaveLength(1);
    const tiles = within(screen.getByRole("region", { name: "Skills" }));
    expect(await tiles.findByRole("button", { name: "All · 9", pressed: true })).toBeInTheDocument();
    expect(tiles.getAllByRole("listitem")).toHaveLength(9);
    // Tools that hold a skill show as logos; the name and the hover say which.
    const three = tiles.getByRole("button", { name: "Open three-tools" });
    expect(within(three).getByRole("img", { name: "Only in Claude Code, Codex, and Cursor" })).toHaveAttribute("title", "Only in Claude Code, Codex, and Cursor");
    expect(tiles.getByRole("button", { name: "Open draft-guide" }).querySelector(".skills-tile-where")).toHaveTextContent(/^Writing$/);
    // A skill in three tools is not Shared: no chip, only its tag.
    expect(tiles.getByRole("button", { name: "Open three-tools" }).querySelector(".skills-tile-where")).toBeNull();
    // A Space with a skill has its own chip, and choosing it shows only that Space's skills.
    await userEvent.click(tiles.getByRole("button", { name: "Writing · 1" }));
    expect(tiles.getAllByRole("listitem")).toHaveLength(1);
    expect(tiles.getByRole("button", { name: "Open draft-guide" })).toBeVisible();
    await userEvent.click(tiles.getByRole("button", { name: /^All · \d+$/ }));
    expect(tiles.getByRole("button", { name: "Open undelivered" })).toHaveTextContent(/Not in any tool['’]s folder/);
    expect(tiles.getByText("Deploy Notes").closest("li")).toHaveTextContent(/Only in Codex · too large|Too large for Wenlan/);
    expect(screen.getAllByText("Warned Skill")).toHaveLength(1);
    expect(screen.getAllByText("ACPX")).toHaveLength(1);
    expect(tiles.getByRole("button", { name: "Use lint-notes in all tools" })).toBeInTheDocument();
    // A skill two tools have names both tools, not only the first one found.
    expect(within(tiles.getByRole("button", { name: "Open lint-notes" })).getByRole("img", { name: "Only in Codex and Claude Code" })).toBeInTheDocument();
    expect(tiles.queryByRole("button", { name: "Use deploy-notes in all tools" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Use pr-review in all tools" })).toBeNull();
    expect(screen.queryByText(/isn’t in Wenlan/)).toBeNull();
    expect(screen.queryByText("No skills yet")).not.toBeInTheDocument();
    await userEvent.click(tiles.getByRole("button", { name: "Tools" }));
    await userEvent.click(tiles.getByRole("button", { name: /^Codex · \d+$/ }));
    // Each tool chip counts the tiles it shows.
    expect(tiles.getByRole("button", { pressed: true, name: /^Codex/ })).toHaveAccessibleName(`Codex · ${tiles.getAllByRole("listitem").length}`);
    expect(tiles.queryByText("Draft Guide")).toBeNull();
    expect(tiles.queryByText("undelivered")).toBeNull();
    expect(tiles.getByText("Deploy Notes")).toBeVisible();
    expect(tiles.getByText("Three Tools")).toBeVisible();
    await userEvent.click(tiles.getByRole("button", { name: /^Cursor · \d+$/ }));
    expect(tiles.getByRole("button", { pressed: true, name: /^Cursor/ })).toHaveAccessibleName(`Cursor · ${tiles.getAllByRole("listitem").length}`);
    expect(tiles.queryByText("Lint Notes")).toBeNull();
    expect(tiles.getByText("Three Tools")).toBeVisible();
  });
});

describe("section list page", () => {
  it("UX-FIND-4: Docs shows folders as cards with their page counts, then the pages in no folder with when each last changed", async () => {
    const handlers = setup();
    const user = userEvent.setup();
    expect(await screen.findByRole("heading", { level: 1, name: "Pages" })).toBeInTheDocument();
    const folders = await screen.findByRole("list", { name: "Folders" });
    // Rules and Skills are sections of their own, never folders under Docs.
    expect(within(folders).getAllByRole("button").map((card) => card.textContent)).toEqual(["Empty0", "Work2"]);
    const pages = screen.getByRole("list", { name: "Pages" });
    expect(within(pages).getAllByRole("button").map((row) => row.getAttribute("aria-label"))).toEqual(["Open Pricing"]);
    expect(within(pages).getByText("yesterday")).toBeInTheDocument();
    await user.click(within(folders).getByRole("button", { name: "Work" }));
    expect(handlers.onBrowseFolder).toHaveBeenCalledWith("Work");
    await user.click(screen.getByRole("button", { name: "Open Pricing" }));
    expect(handlers.onOpenPage).toHaveBeenCalledWith(expect.objectContaining({ id: "Pricing" }));
  });

  it("keeps the name of the old sidebar's row in a team member's browser, which has no new sidebar", async () => {
    vi.mocked(isTeamMemberMode).mockReturnValue(true);
    setup();
    expect(await screen.findByRole("heading", { level: 1, name: "Docs" })).toBeInTheDocument();
    vi.mocked(isTeamMemberMode).mockReturnValue(false);
  });

  it("UX-FIND-4: a folder lists its own folders and pages and leads back to Docs", async () => {
    const handlers = setup({ folderPath: "Work" });
    const user = userEvent.setup();
    expect(await screen.findByRole("heading", { level: 1, name: "Work" })).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Research" })).toHaveTextContent("Research1");
    expect(screen.getByRole("button", { name: "Open Plan" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open Deep" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Pages" }));
    expect(handlers.onBrowseFolder).toHaveBeenCalledWith(null);
  });

  it("UX-FIND-4: Skills and Rules list their pages wherever the file is, with no folder cards", async () => {
    setup({ section: "rules" });
    expect(await screen.findByRole("heading", { level: 1, name: "Rules" })).toBeInTheDocument();
    const rules = await rulesTileSection('[data-page-id="How I work — Wenlan"]');
    expect(rules.querySelector('[data-page-id="How I work — Wenlan"] .skills-tile-where')).toHaveTextContent(/^Wenlan$/);
    expect(rules.querySelector('[data-page-id="Git rules"] .skills-tile-where')).toBeNull();
    expect(rules.querySelector('[data-page-id="Git rules"]')).toHaveTextContent("Page");
    expect(screen.queryByRole("list", { name: "Folders" })).not.toBeInTheDocument();
  });

  it("UX-SKILL-12: the All chip counts each skill name once and the Skills heading omits the count", async () => {
    active.mockResolvedValue([]);
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      // The daemon's list names an installed skill whose check said "warn" too.
      if (command === "rules_setup_held_skills") return { skills: [
        { name: "cite", description: null, store: "personal", scope: { kind: "every" } },
        { name: "eli5", description: null, store: "registry", scope: { kind: "every" } },
      ], tools: ["claudecode", "codexcli"] };
      if (command === "skills_installed") return [
        { name: "eli5", source: "s", skillId: "eli5", repoPath: "", commit: "c", hash: "h", verdict: "warn", scope: { kind: "all" }, description: null, installedAt: 1, updatedAt: 1, additions: "" },
      ];
      if (command === "skills_scan_local") return [
        { name: "eli5", path: "/h/.claude/skills/eli5", description: null, tool: "claudecode" },
        { name: "huge", path: "/h/.claude/skills/huge", description: null, tool: "claudecode", tooLarge: true },
        { name: "huge", path: "/h/.codex/skills/huge", description: null, tool: "codexcli", tooLarge: true },
      ];
      return undefined;
    });
    setup({ section: "skills" });
    expect(await screen.findByRole("button", { name: "All · 3" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 1, name: "Skills" })).toBeInTheDocument();
    expect(screen.getAllByText("ELI5")).toHaveLength(1);
  });

  it("UX-SKILL-42: a skill tile shows its name and one line, and keeps its description for screen readers only", () => {
    const description = "Sorts moonstones. Groups them by colour.";
    render(<QueryClientProvider client={new QueryClient()}>
      <SkillsList reviewEnabled={false} onOpen={vi.fn()} held={[
        { name: "moonstone-sorter", description, store: "personal", scope: { kind: "tools", tools: ["codexcli"] }, setBy: { kind: "person_in_tool", tool: "codexcli" } },
      ]} />
    </QueryClientProvider>);
    const tile = screen.getByRole("button", { name: "Open moonstone-sorter" });
    expect(tile).toHaveAccessibleDescription(expect.stringContaining(description));
    expect(screen.getByText(description)).toHaveClass("sr-only");
    expect(tile.querySelector(".skills-tile-description")).toBeNull();
    expect(tile.querySelector(".skills-tile-line")).toHaveTextContent("Added by you in Codex");
  });

  it("UX-SKILL-42: ready skills appear while the library pages are still loading", async () => {
    active.mockReturnValue(new Promise(() => {}));
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_held_skills") return { skills: [
        { name: "pr-review", description: null, store: "personal", scope: { kind: "every" } },
      ] };
      return undefined;
    });
    setup({ section: "skills" });
    expect(await screen.findByText("PR Review")).toBeVisible();
    expect(screen.queryByText("Loading skills…")).toBeNull();
  });

  it("UX-SKILL-42: the Skills page says it is loading skills, not pages", async () => {
    active.mockReturnValue(new Promise(() => {}));
    setup({ section: "skills" });
    expect(await screen.findByText("Loading skills…")).toBeInTheDocument();
    expect(screen.queryByText("Loading pages…")).toBeNull();
  });

  it("UX-FIND-4: a section with nothing in it keeps its page and says so briefly", async () => {
    active.mockResolvedValue([page("Pricing", { storage_path: "pricing.md" })]);
    setup({ section: "skills" });
    expect(await screen.findByText("No skills yet")).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 1, name: "Skills" })).toBeInTheDocument();
  });

  it("UX-TEAM-MEMBER-6: a joined team's Docs lists the pages on its server instead of saying there are none", async () => {
    vi.mocked(teamJoinedLibrary).mockResolvedValue({ teams: [{
      team: { id: "team-1", name: "Acme" },
      library: { state: "ready", spaces: [{ space: { id: "s1", name: "Product", restricted: false }, pages: [{ id: "p1", title: "Pricing notes", space: "s1", published_by: null, published_at: "2026-11-30T12:00:00Z" }] }] },
    }] });
    const team = { key: "team:team-1", team: { id: "team-1", name: "Acme" }, hosted: false, owner: false, host: "http://100.70.1.2:7879", shares: [] };
    const onOpenTeamPage = vi.fn();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn() };
    render(
      <QueryClientProvider client={client}>
        <ScopeProvider value={{ teams: [team], team, setScope: () => {}, teamSpaces: new Set(["Product"]), inScope: (space) => space === "Product", teamWritable: [] }}>
          <SectionListPage section="docs" {...handlers} onOpenTeamPage={onOpenTeamPage} />
        </ScopeProvider>
      </QueryClientProvider>,
    );
    await userEvent.click(await screen.findByRole("button", { name: /Pricing notes/ }));
    expect(onOpenTeamPage).toHaveBeenCalledWith("team-1", "p1");
    expect(screen.queryByText("No pages yet")).not.toBeInTheDocument();
  });

  it("UX-TEAM-MEMBER-6: a joined team's Docs says the server is out of reach, not that there are no pages", async () => {
    vi.mocked(teamJoinedLibrary).mockResolvedValue({ teams: [{ team: { id: "team-1", name: "Acme" }, library: { state: "unreachable", reason: "refused" } }] });
    const team = { key: "team:team-1", team: { id: "team-1", name: "Acme" }, hosted: false, owner: false, host: "http://100.70.1.2:7879", shares: [] };
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn() };
    render(
      <QueryClientProvider client={client}>
        <ScopeProvider value={{ teams: [team], team, setScope: () => {}, teamSpaces: new Set(["Product"]), inScope: () => false, teamWritable: [] }}>
          <SectionListPage section="docs" {...handlers} />
        </ScopeProvider>
      </QueryClientProvider>,
    );
    expect(await screen.findByText("Can't reach the team server right now.")).toBeInTheDocument();
    expect(screen.queryByText("No pages yet")).not.toBeInTheDocument();
  });

  it("New offers a page or a folder under Docs, and the folder is made where the list is", async () => {
    vi.mocked(knowledgeFolderCreate).mockResolvedValue({ path: "Work/Notes" });
    const handlers = setup({ folderPath: "Work" });
    const user = userEvent.setup();
    await screen.findByRole("button", { name: "Open Plan" });
    await user.click(screen.getByRole("button", { name: "New" }));
    await user.click(screen.getByRole("menuitem", { name: "New page" }));
    expect(handlers.onCreatePage).toHaveBeenCalledWith("Work");
    await user.click(screen.getByRole("button", { name: "New" }));
    await user.click(screen.getByRole("menuitem", { name: "New folder" }));
    await user.type(screen.getByRole("textbox", { name: "Folder name" }), "Notes");
    await user.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() => expect(knowledgeFolderCreate).toHaveBeenCalledWith("Work", "Notes"));
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Folder name" })).not.toBeInTheDocument());
  });

  it("a new rules page lands in the Rules folder, which is made when the library has none", async () => {
    const handlers = setup({ section: "rules" });
    const user = userEvent.setup();
    expect((await rulesTileSection('[data-page-id="Git rules"]')).querySelector('[data-page-id="Git rules"]')).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "New" }));
    expect(handlers.onCreatePage).toHaveBeenCalledWith("Rules");
    expect(knowledgeFolderCreate).not.toHaveBeenCalled();
  });

  it("a new skills page makes the Skills folder first when there is none", async () => {
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [], truncated: false });
    vi.mocked(knowledgeFolderCreate).mockResolvedValue({ path: "Skills" });
    const handlers = setup({ section: "skills", onFindSkills: undefined });
    const user = userEvent.setup();
    await screen.findByRole("button", { name: "Open Release notes" });
    await waitFor(() => expect(knowledgeFoldersList).toHaveBeenCalled());
    await user.click(screen.getByRole("button", { name: "New" }));
    await waitFor(() => expect(knowledgeFolderCreate).toHaveBeenCalledWith("", "Skills"));
    await waitFor(() => expect(handlers.onCreatePage).toHaveBeenCalledWith("Skills"));
  });

  it("UX-SKILL-12: the Skills list offers Find skills to the person, and not to a team member who is given the same way in", async () => {
    const user = userEvent.setup();
    const handlers = setup({ section: "skills" });
    await screen.findByRole("button", { name: "Open Release notes" });
    await user.click(screen.getByRole("button", { name: "New" }));
    await user.click(within(screen.getByRole("menu", { name: "New" })).getByRole("menuitem", { name: "Find skills" }));
    expect(handlers.onFindSkills).toHaveBeenCalledTimes(1);
    cleanup();

    // A team member who may write: New makes a page, and no menu offers skills.
    const member = teamAccessFor({ member_id: "m", name: "Amy", spaces: [{ space: "Field Notes", access: "write" }] });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const asMember = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn(), onFindSkills: vi.fn() };
    render(<QueryClientProvider client={client}><TeamAccessProvider value={member}><SectionListPage section="skills" {...asMember} /></TeamAccessProvider></QueryClientProvider>);
    await screen.findByRole("button", { name: "Open Release notes" });
    const create = screen.getByRole("button", { name: "New" });
    expect(create).not.toHaveAttribute("aria-haspopup");
    await user.click(create);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(screen.queryByRole("menuitem", { name: "Find skills" })).not.toBeInTheDocument();
    expect(asMember.onFindSkills).not.toHaveBeenCalled();
  });

  it("a new rules page never lands in a Space's own Rules folder: the top one is made instead", async () => {
    vi.mocked(getSpaceFolders).mockResolvedValue(true);
    active.mockResolvedValue([page("Team git", { space: "Work", storage_path: "Work/Rules/git.md" })]);
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [{ path: "Work", name: "Work", parent_path: "" }, { path: "Work/Rules", name: "Rules", parent_path: "Work" }], truncated: false });
    vi.mocked(knowledgeFolderCreate).mockResolvedValue({ path: "Rules" });
    const handlers = setup({ section: "rules" });
    const user = userEvent.setup();
    expect((await rulesTileSection('[data-page-id="Team git"]')).querySelector('[data-page-id="Team git"]')).toBeInTheDocument();
    await waitFor(() => expect(getSpaceFolders).toHaveBeenCalled());
    await user.click(screen.getByRole("button", { name: "New" }));
    await waitFor(() => expect(knowledgeFolderCreate).toHaveBeenCalledWith("", "Rules"));
    await waitFor(() => expect(handlers.onCreatePage).toHaveBeenCalledWith("Rules"));
    expect(handlers.onCreatePage).toHaveBeenCalledTimes(1);
  });

  it("a new rules page is not made anywhere else when its folder cannot be: it says so", async () => {
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [], truncated: false });
    vi.mocked(knowledgeFolderCreate).mockRejectedValue(new Error("read-only"));
    const handlers = setup({ section: "rules" });
    const user = userEvent.setup();
    expect((await rulesTileSection('[data-page-id="Git rules"]')).querySelector('[data-page-id="Git rules"]')).toBeInTheDocument();
    await waitFor(() => expect(knowledgeFoldersList).toHaveBeenCalled());
    await user.click(await screen.findByRole("button", { name: "New" }));
    await waitFor(() => expect(toast).toHaveBeenCalledWith("Couldn’t make the Rules folder."));
    expect(handlers.onCreatePage).not.toHaveBeenCalled();
  });

  it("a new rules page is not made when a Space already owns the top folder called Rules", async () => {
    vi.mocked(getSpaceFolders).mockResolvedValue(true);
    active.mockResolvedValue([page("Plan", { space: "Rules", storage_path: "Rules/plan.md" }), page("How I work — Wenlan", { space: "Wenlan" })]);
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [{ path: "Rules", name: "Rules", parent_path: "" }], truncated: false });
    const handlers = setup({ section: "rules" });
    const user = userEvent.setup();
    expect((await rulesTileSection('[data-page-id="How I work — Wenlan"]')).querySelector('[data-page-id="How I work — Wenlan"]')).toBeInTheDocument();
    // The Space's page is a Docs page, so it is not listed under Rules.
    await waitFor(() => expect(screen.queryByRole("button", { name: "Open Plan" })).not.toBeInTheDocument());
    await user.click(screen.getByRole("button", { name: "New" }));
    await waitFor(() => expect(toast).toHaveBeenCalledWith("Couldn’t make the Rules folder."));
    expect(knowledgeFolderCreate).not.toHaveBeenCalled();
    expect(handlers.onCreatePage).not.toHaveBeenCalled();
  });

  it("UX-FIND-4: a Space called Rules or Skills keeps its pages under Docs, in its own folder card, never counted and unlisted", async () => {
    vi.mocked(getSpaceFolders).mockResolvedValue(true);
    active.mockResolvedValue([
      page("Plan", { space: "Rules", storage_path: "Rules/plan.md" }),
      page("Deep", { space: "Rules", storage_path: "Rules/Skills/deep.md" }),
      page("Notes", { space: "Skills", storage_path: "Skills/notes.md" }),
      page("Git rules", { space: "Rules", storage_path: "Rules/Rules/git.md" }),
    ]);
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [
      { path: "Rules", name: "Rules", parent_path: "" }, { path: "Rules/Rules", name: "Rules", parent_path: "Rules" },
      { path: "Rules/Skills", name: "Skills", parent_path: "Rules" }, { path: "Skills", name: "Skills", parent_path: "" },
    ], truncated: false });
    setup();
    const folders = await screen.findByRole("list", { name: "Folders" });
    await waitFor(() => expect(within(folders).getAllByRole("button").map((card) => card.textContent)).toEqual(["Rules1", "Skills1"]));
  });

  it("UX-FIND-4: inside a Space called Rules, its Docs pages are listed and its own Rules folder is not a card", async () => {
    vi.mocked(getSpaceFolders).mockResolvedValue(true);
    active.mockResolvedValue([page("Plan", { space: "Rules", storage_path: "Rules/plan.md" }), page("Git rules", { space: "Rules", storage_path: "Rules/Rules/git.md" })]);
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [{ path: "Rules", name: "Rules", parent_path: "" }, { path: "Rules/Rules", name: "Rules", parent_path: "Rules" }], truncated: false });
    setup({ folderPath: "Rules" });
    expect(await screen.findByRole("button", { name: "Open Plan" })).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "Folders" })).not.toBeInTheDocument();
    expect(screen.getByTestId("section-list").querySelector('.rules-tiles [data-page-id="Git rules"]')).toBeNull();
  });

  it("UX-FIND-6: right-clicking a page in the list pins it, and again unpins it", async () => {
    setup();
    const user = userEvent.setup();
    const row = await screen.findByRole("button", { name: "Open Pricing" });
    await user.pointer({ keys: "[MouseRight]", target: row });
    await user.click(screen.getByRole("menuitem", { name: "Star" }));
    expect(readPinnedPages()).toEqual([{ id: "Pricing", title: "Pricing" }]);
    await user.pointer({ keys: "[MouseRight]", target: row });
    await user.click(screen.getByRole("menuitem", { name: "Unstar" }));
    expect(readPinnedPages()).toEqual([]);
  });

  it("UX-SKILL-11, UX-SKILL-1, UX-SKILL-25: rules from pages have one decision and a per-Space tile review", async () => {
    vi.mocked(skillsFromLibraryEnabled).mockResolvedValue(true);
    vi.mocked(listSpaceRulesSuggestions).mockResolvedValue([{ space_id: "s1", space_name: "Wenlan", lines: [{ id: "l1", kind: "rule", text: "Thank the customer first", source_page_id: "src", source_page_title: "Replies", source_revision: 1, source_revision_at: 1, source_quote: "Thank the customer first" }] }]);
    const handlers = setup({ section: "rules" });
    const user = userEvent.setup();
    const list = await screen.findByRole("region", { name: "To review" });
    const row = (await within(list).findByText("New rules from your pages")).closest("li")!;
    expect(within(row).getByText("Wenlan has 1 new rule.")).toBeInTheDocument();
    expect(within(row).getByText("Rules apply only in their own Space.")).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: "Accept all" })).toBeInTheDocument();
    await user.click(within(row).getByRole("button", { name: "Go through them" }));
    const tile = within(row).getByText("Wenlan", { selector: ".skills-tile-title" }).closest("li")!;
    expect(tile).toHaveTextContent("1 rule from 1 page");
    expect(tile).toHaveTextContent("Thank the customer first");
    expect(within(tile).getByRole("button", { name: "Accept the rules for Wenlan" })).toBeInTheDocument();
    expect(within(tile).getByRole("button", { name: "No to the rules for Wenlan" })).toHaveTextContent("Skip");
    // The rule shows once, in full, with no See rules step.
    expect(within(tile).getAllByText("Thank the customer first")).toHaveLength(1);
    expect(handlers.onOpenPageId).not.toHaveBeenCalled();
  });

  it("UX-SKILL-11, UX-SKILL-1, UX-SKILL-25: Accept all answers every Space for itself", async () => {
    vi.mocked(skillsFromLibraryEnabled).mockResolvedValue(true);
    const line = (id: string, text: string) => ({ id, kind: "rule" as const, text, source_page_id: "src", source_page_title: "Replies", source_revision: 1, source_revision_at: 1, source_quote: text });
    vi.mocked(listSpaceRulesSuggestions).mockResolvedValue([
      { space_id: "s1", space_name: "Wenlan", lines: [line("l1", "Thank the customer first")] },
      { space_id: "s2", space_name: "Support", lines: [line("l2", "Answer within a day"), line("l3", "Never promise a date")] },
    ]);
    vi.mocked(invoke).mockImplementation(async () => undefined);
    setup({ section: "rules" });
    const user = userEvent.setup();
    const list = await screen.findByRole("region", { name: "To review" });
    const row = (await within(list).findByText("New rules from your pages")).closest("li")!;
    await user.click(within(row).getByRole("button", { name: "Accept all" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("accept_space_rules", { spaceId: "s2", thisSpaceOnly: false }));
    // Each Space shown is the person's own yes for itself; the last gives the library's.
    expect(invoke).toHaveBeenCalledWith("accept_space_rules", { spaceId: "s1", thisSpaceOnly: true });
  });

});

describe("rules every tool gets on the Rules page", () => {
  const synced: RulesSetupStatus = {
    enabled: true, adopted: true, can_adopt: true, can_restore: true, in_sync: true, proposals: [], review_tools: {},
    tools: [{ id: "codex", name: "Codex", state: "up_to_date", counts: { rules: 4, skills: 0, commands: 0, subagents: 0, mcp: 0 } }],
  };
  const overview = {
    shared: "<!-- Generated from AGENTS.md -->\n# AGENTS.md\n\n## Working together\n\n- Act on a clear request.\n- Ask only when it matters, see [the guide](https://example.com).\n\n## Evidence\n\n- Read the source first.\n",
    tools: [{ tool: "claude-code", text: "\n- Keep replies short.\n" }, { tool: "cursor", text: "<!-- generated -->\n" }],
  };
  function mockRules(store: unknown = overview, delivery: unknown[] = [], status: RulesSetupStatus = synced) {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return status;
      if (command === "rules_setup_personal_overview" && store instanceof Error) throw store;
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      if (command === "rules_setup_skill_updates") return [];
      if (command === "rules_setup_personal_overview") return store;
      if (command === "get_rules_delivery") return { tools: delivery };
      return undefined;
    });
  }

  it("UX-SKILL-42 lists shared and tool-only rules as tagged tiles with previews that open as a tab", async () => {
    active.mockResolvedValue([]);
    const knownTools = synced.tools ?? [];
    mockRules(overview, [], { ...synced, tools: [...knownTools, { ...(knownTools[0] ?? {}), id: "claude-code", name: "Claude Code" }] });
    const handlers = setup({ section: "rules" });
    const store = await rulesTileSection();
    const all = within(store).getByRole("button", { name: /^All · \d+$/, pressed: true });
    expect(store.querySelectorAll(".skills-list-tiles > .skills-list-tile")).toHaveLength(3);
    expect(all).toHaveTextContent(`All · ${tileRuleSum(store)}`);
    const working = within(store).getByRole("button", { name: /^Working together/ });
    expect(working).toHaveTextContent("2 rules");
    // Shared is the normal case: no chip on the tile.
    expect(working.querySelector(".skills-tile-where")).toBeNull();
    expect(working.closest("li")).toHaveAttribute("data-reach", "shared");
    expect(working.querySelector(".skills-tile-tag")).toBeNull();
    expect(working).toHaveTextContent("Act on a clear request.");
    expect(store).not.toHaveTextContent(/Generated|AGENTS\.md|Cursor|https:\/\/example\.com/);
    // Pressing it asks to open it as a tab, as a doc opens; nothing opens in the list.
    await userEvent.click(working);
    expect(handlers.onOpenRule).toHaveBeenCalledExactlyOnceWith("shared-h:Working together", "Working together");
    expect(working).not.toHaveAttribute("aria-expanded");
    expect(within(store).queryByRole("region", { name: "Working together" })).toBeNull();

    await userEvent.click(within(store).getByRole("button", { name: "Tools" }));
    const claude = within(store).getByRole("button", { name: /^Claude Code · \d+$/ });
    await userEvent.click(claude);
    expect(claude).toHaveAttribute("aria-pressed", "true");
    expect(store.querySelectorAll(".skills-list-tiles > .skills-list-tile")).toHaveLength(3);
    expect(within(within(store).getByRole("button", { name: /^Claude Code1 rule/ })).getByRole("img", { name: "Only in Claude Code" })).toBeInTheDocument();
    await userEvent.click(all);
    expect(store.querySelectorAll(".skills-list-tiles > .skills-list-tile")).toHaveLength(3);
    expect(screen.queryByText("No rules yet")).toBeNull();
    expect(store.querySelector("[data-page-id]")).toBeNull();
  });

  it("UX-FIND-4: a rules tile opened as a tab goes under Recent, under the name the tile has now", async () => {
    active.mockResolvedValue([]);
    mockRules(overview, [], synced);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><RuleTabView tileKey="shared-h:Working together" title="old name" onBackToList={vi.fn()} /></QueryClientProvider>);
    expect(await screen.findByRole("heading", { level: 1, name: "Working together" })).toBeInTheDocument();
    expect(readRecentPlaces().map(({ kind, id, title }) => `${kind}:${id}:${title}`)).toEqual(["rule:shared-h:Working together:Working together"]);
    expect(storeRuleTiles(overview as PersonalRulesOverview).get("shared-h:Working together")).toBe("Working together");
  });

  it("marks a waiting tool tile and its Space tile, and opens the matching review rows", async () => {
    active.mockResolvedValue([page("How I work — Wenlan", { space: "Wenlan" })]);
    const card = { id: "r1", kind: "tool_edit" as const, files: [".cursor/rules/wenlan.mdc"], reason_code: "rule_changed", diff: "-Old\n+New" };
    vi.mocked(skillsFromLibraryEnabled).mockResolvedValue(true);
    vi.mocked(listSpaceRulesSuggestions).mockResolvedValue([{ space_id: "s1", space_name: "Wenlan", lines: [{ id: "l1", kind: "rule", text: "Thank the customer first", source_page_id: "source-page", source_page_title: "Replies", source_revision: 1, source_revision_at: 1, source_quote: "Thank the customer first" }] }]);
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "rules_setup_status") return { ...synced, tools: [{ id: "cursor", name: "Cursor", state: "needs_review", counts: { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 } }] };
      if (command === "rules_setup_review_list") return { items: [{ id: "r1", kind: "tool_edit", card, answers: ["tool_only", "all_tools"] }], review_tools: { ".cursor/rules/wenlan.mdc": { id: "cursor", name: "Cursor" } } };
      if (command === "rules_setup_personal_overview") return { shared: "# Rules\n\n- Shared rule.", tools: [{ tool: "cursor", text: "- Cursor rule." }] };
      if (command === "rules_setup_skill_updates") return [];
      return undefined;
    });
    const opened = vi.fn();
    window.addEventListener("wenlan:open-review-row", opened);
    const handlers = setup({ section: "rules" });
    const store = await rulesTileSection();
    const cursor = within(store).getByRole("button", { name: /^Cursor1 rule/ });
    await userEvent.click(cursor);
    expect(handlers.onOpenRule).toHaveBeenCalledExactlyOnceWith("tool-cursor", "Cursor");
    await userEvent.click(within(store).getByRole("button", { name: "Cursor needs your answer" }));
    expect(opened).toHaveBeenLastCalledWith(expect.objectContaining({ detail: "item:r1" }));

    const space = within(store).getByRole("button", { name: "Wenlan needs your answer" });
    expect(space).toHaveClass("skills-tile-attention");
    await userEvent.click(space);
    expect(opened).toHaveBeenLastCalledWith(expect.objectContaining({ detail: "spaces" }));
    window.removeEventListener("wenlan:open-review-row", opened);
  });

  const readWhenNeeded = [
    { name: "pr-proof", when: "Before opening a pull request", only: [], path: "/home/test/.wenlan/rules/pr-proof.md", body: "Show the evidence.\n\n- Link the test run.\n" },
    { name: "codex-notes", when: "Before editing Codex config", only: ["codexcli", "cursor"], path: "/home/test/.wenlan/rules/codex-notes.md", body: "Keep the config small.\n" },
  ];

  it("UX-SKILL-29: read-when-needed rules are tagged tiles, filtered by tool and opened in place", async () => {
    active.mockResolvedValue([
      page("Git rules", { storage_path: "Rules/git.md", content: "# Git\n\n- Use the merge queue.\n" }),
      page("How I work — Wenlan", { space: "Wenlan", content: "# How I work — Wenlan\n\n- Keep answers plain.\n" }),
    ]);
    const knownTools = synced.tools ?? [];
    mockRules({ ...overview, read_when_needed: readWhenNeeded }, [], {
      ...synced, tools: [...knownTools, { ...(knownTools[0] ?? {}), id: "claude-code", name: "Claude Code" }],
    });
    const handlers = setup({ section: "rules" });
    const store = await rulesTileSection();
    const prProof = within(store).getByRole("button", { name: /^Before opening a pull request/ });
    expect(prProof).toHaveTextContent("Read when needed");
    expect(prProof).toHaveTextContent("Link the test run.");
    await userEvent.click(prProof);
    expect(handlers.onOpenRule).toHaveBeenCalledExactlyOnceWith("read-pr-proof", "Before opening a pull request");
    expect(store.querySelector('[data-page-id="Git rules"]')).not.toBeNull();
    expect(store.querySelector('[data-page-id="How I work — Wenlan"]')).not.toBeNull();
    await userEvent.click(within(store).getByRole("button", { name: "Tools" }));
    const claude = within(store).getByRole("button", { name: /^Claude Code · \d+$/ });
    const claudeCount = Number(/(\d+)$/.exec(claude.textContent ?? "")![1]);
    await userEvent.click(claude);
    expect(claude).toHaveAttribute("aria-pressed", "true");
    expect(tileRuleSum(store)).toBe(claudeCount);
    // Unrestricted rules stay visible; Codex and Cursor rules and page tiles do not.
    expect(within(store).getByRole("button", { name: /^Before opening a pull request/ })).toHaveTextContent("Read when needed");
    expect(within(store).queryByRole("button", { name: /^Before editing Codex config/ })).toBeNull();
    expect(store.querySelector("[data-page-id]")).toBeNull();
    expect(within(store).queryByRole("link")).toBeNull();
    expect(within(store).queryByRole("textbox")).toBeNull();
    expect(store).not.toHaveTextContent("/home/test");
  });

  it("UX-FIND-6: a Rules page tile opens its context menu by right-click and both keyboard context-menu keys", async () => {
    active.mockResolvedValue([page("How I work — Wenlan", { space: "Wenlan", content: "# How I work — Wenlan\n\n- Keep answers plain.\n" })]);
    mockRules();
    const handlers = setup({ section: "rules" });
    const user = userEvent.setup();
    const rules = await rulesTileSection('[data-page-id="How I work — Wenlan"]');
    const tile = rules.querySelector<HTMLElement>('[data-page-id="How I work — Wenlan"]')!;
    const button = within(tile).getByRole("button");
    const menu = () => screen.getByRole("menu");

    await user.pointer({ keys: "[MouseRight]", target: button });
    expect(await within(menu()).findByRole("menuitem", { name: "Open" })).toBeInTheDocument();
    await user.keyboard("{Escape}");

    button.focus();
    await user.keyboard("{Shift>}{F10}{/Shift}");
    expect(await within(menu()).findByRole("menuitem", { name: "Open" })).toBeInTheDocument();
    await user.keyboard("{Escape}");

    button.focus();
    await user.keyboard("{ContextMenu}");
    expect(await within(menu()).findByRole("menuitem", { name: "Open" })).toBeInTheDocument();
    await user.click(within(menu()).getByRole("menuitem", { name: "Open" }));
    expect(handlers.onOpenPage).toHaveBeenCalledWith(expect.objectContaining({ title: "How I work — Wenlan" }));
  });

  it("UX-SKILL-29: read-when-needed rules alone are enough to show the list, and an older daemon without them is unchanged", async () => {
    active.mockResolvedValue([]);
    mockRules({ shared: "<!-- generated -->\n", tools: [], read_when_needed: readWhenNeeded.slice(0, 1) });
    setup({ section: "rules" });
    // No shared rule: the list is named by the section it has.
    const store = await rulesTileSection();
    expect(within(store).queryByRole("button", { name: /^Working together/ })).toBeNull();
    expect(within(store).getAllByRole("listitem")).toHaveLength(1);
    expect(within(store).getByRole("button", { name: /^Before opening a pull request/ })).toHaveTextContent("Read when needed");
    expect(screen.queryByText("No rules yet")).toBeNull();
  });

  it("UX-SKILL-29: does not show the generated pointer section as a rule group", async () => {
    active.mockResolvedValue([]);
    mockRules({ ...overview, read_when_needed: readWhenNeeded.slice(0, 1) });
    setup({ section: "rules" });
    const store = await rulesTileSection();
    expect(store).not.toHaveTextContent(/read .*pr-proof\.md|\/home\/test/);
  });

  it("UX-SKILL-19: lists a Space's accepted rules under Only in one Space and other rules pages under their own label", async () => {
    mockRules();
    const handlers = setup({ section: "rules" });
    const store = await rulesTileSection();
    // Accepted Space and ordinary Rules pages are tiles with their source tag.
    const wenlan = store.querySelector<HTMLElement>('[data-page-id="How I work — Wenlan"]')!;
    expect(wenlan.querySelector(".skills-tile-where")).toHaveTextContent(/^Wenlan$/);
    await userEvent.click(within(wenlan).getByRole("button"));
    expect(handlers.onOpenPage).toHaveBeenCalledWith(expect.objectContaining({ title: "How I work — Wenlan" }));
    const git = store.querySelector<HTMLElement>('[data-page-id="Git rules"]')!;
    // A rules page with no Space says only that it is a page.
    expect(git.querySelector(".skills-tile-where")).toBeNull();
    expect(git).toHaveTextContent("Page");
    await userEvent.click(within(git).getByRole("button"));
    expect(handlers.onOpenPage).toHaveBeenCalledWith(expect.objectContaining({ title: "Git rules" }));
  });

  it("UX-SKILL-19: hides only a group with no text, and counts numbered and + rules too", async () => {
    active.mockResolvedValue([]);
    const { storeRuleCount } = await import("../skills/RulesStoreList");
    const store = { ...overview, shared: `${overview.shared}\n## General\n\n## Git\n\n1. Rebase before merging.\n2) Squash fixups.\n\n## Notes\n\n+ Keep a changelog.\n\n## Tone\n\nWrite the way you talk.\n` };
    mockRules(store);
    setup({ section: "rules" });
    // 3 dashed rules, 2 numbered, 1 "+" bullet.
    const list = await rulesTileSection();
    // The empty General is not listed; prose with no list item still gets a tile, counted as one rule.
    expect(within(list).getAllByRole("listitem")).toHaveLength(6);
    expect(within(list).getByRole("button", { name: /^Git2 rules/ })).toHaveTextContent("Rebase before merging.");
    expect(within(list).getByRole("button", { name: /^Tone/ })).toHaveTextContent("Write the way you talk.");
    // A plain sentence is one rule, as the server counts it (UX-SKILL-55).
    expect(within(list).getByRole("button", { name: /^Tone/ })).toHaveTextContent("1 rule");
    // The plain sentence under Tone is one rule, as the server counts it (UX-SKILL-55).
    expect(storeRuleCount(store)).toBe(8);
    await userEvent.click(within(list).getByRole("button", { name: "Tools" }));
    expect(within(list).getByRole("button", { name: /^Codex · \d+$/ })).toBeInTheDocument();
  });

  it("still says No rules yet when the store is empty", async () => {
    active.mockResolvedValue([]);
    mockRules({ shared: "<!-- generated -->\n", tools: [] });
    setup({ section: "rules" });
    expect(await screen.findByText("No rules yet")).toBeInTheDocument();
    expect(screen.getByTestId("section-list").querySelector(".rules-tiles")).toBeNull();
  });

  it("UX-RULE-SHARE-1: a team host with team rules and none of its own lists them without No rules yet", async () => {
    active.mockResolvedValue([]);
    mockRules({ shared: "<!-- generated -->\n", tools: [] });
    const base = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "team_status") return { team: { id: "t", name: "Fixture team" }, members: [], spaces: [], listening: "127.0.0.1:7879" };
      if (command === "team_rules_shared") return { team: "Fixture team", scopes: [{ space: "everyone", markdown: "## Shared practice\n\n- Review changes.\n", head: "h1" }] };
      return base(command, args);
    });
    setup({ section: "rules" });
    const store = await rulesTileSection();
    expect(within(store).getByRole("button", { name: /^Shared practice/ })).toBeInTheDocument();
    expect(screen.queryByText("No rules yet")).toBeNull();
  });

  it("keeps listing stored rules after a restore turns delivery off", async () => {
    active.mockResolvedValue([]);
    mockRules(overview, [], { ...synced, adopted: false, in_sync: false });
    setup({ section: "rules" });
    expect(await rulesTileSection()).toHaveTextContent("Act on a clear request.");
    expect(screen.queryByText("No rules yet")).toBeNull();
  });

  it("never says No rules yet on a failed read and shows only the connection notice for a disconnected tab", async () => {
    active.mockResolvedValue([]);
    mockRules(new Error("offline"));
    const handlers = setup({ section: "rules" });
    expect(await screen.findByText("Couldn't load the rules every tool gets.")).toBeInTheDocument();
    expect(screen.queryByText("No rules yet")).toBeNull();
    cleanup();

    vi.stubGlobal("__WENLAN_WEB__", true);
    vi.stubGlobal("fetch", async () => Response.json({ person: false }));
    try {
      vi.mocked(invoke).mockImplementation(async (command) => {
        if (command === "rules_setup_status" || command === "rules_setup_review_list") {
          throw Object.assign(new Error("only the person using Wenlan on this computer can see the tool setup"), { status: 422 });
        }
        if (command === "rules_setup_personal_overview") return overview;
      });
      vi.mocked(skillsFromLibraryEnabled).mockResolvedValue(true);
      vi.mocked(listSpaceRulesSuggestions).mockRejectedValue(Object.assign(new Error("card_needs_the_person"), { status: 422 }));
      for (const cached of [false, true]) {
        const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
        if (cached) client.setQueryData(["rules-setup-status"], synced, { updatedAt: 1 });
        const { unmount } = render(<WebFrame><QueryClientProvider client={client}><SectionListPage section="rules" {...handlers} /></QueryClientProvider></WebFrame>);
        await waitFor(() => expect(client.getQueryState(["space-rules-suggestions"])?.status).toBe("error"));
        expect(await screen.findByTestId("web-not-connected")).toHaveTextContent("wenlan open");
        expect(screen.queryByRole("alert")).toBeNull();
        expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
        expect(screen.queryByText("No rules yet")).toBeNull();
        unmount();
      }
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("UX-SKILL-32: unreadable saved rules show one alert, with no store list or second load error", async () => {
    active.mockResolvedValue([]);
    mockRules(new Error("unreadable"), [], {
      ...synced, adopted: false, in_sync: false, tools: [],
      notice_codes: [{ code: "saved_rules_unreadable", path: "/data/wenlan/rulesync" }],
    });
    setup({ section: "rules" });
    expect(await screen.findByText("/data/wenlan/rulesync")).toBeInTheDocument();
    expect(screen.queryByText("Couldn't load the rules every tool gets.")).toBeNull();
    expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "rules_setup_personal_overview")).toBe(false);
  });

  it("does not show the store list on Skills", async () => {
    mockRules();
    setup({ section: "skills" });
    await screen.findByRole("button", { name: "More skills actions" });
    expect(screen.getByTestId("section-list").querySelector(".rules-tiles")).toBeNull();
    expect(vi.mocked(invoke).mock.calls.some(([command]) => command === "rules_setup_personal_overview")).toBe(false);
  });

  it("names other connections by their display names and shows no Sync now when all is current", async () => {
    const row = (id: string, display_name = id) => ({ id, display_name, connected: true, method: "mcp", state: "on_request", rule_count: 0 });
    mockRules(overview, [{ ...row("codex", "Codex"), method: "file", state: "delivered", rule_count: 4 }, row("kimi"), row("cursor-vscode")]);
    setup({ section: "rules" });
    const header = await openToolsLine();
    await userEvent.click(await within(header).findByRole("button", { name: "+2 other connections" }));
    const others = header.querySelector(".rules-tools-other-list");
    expect(others).toHaveTextContent("Kimi");
    expect(others).toHaveTextContent("Cursor (VS Code)");
    expect(others).not.toHaveTextContent(/kimi|cursor-vscode/);
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
  });
});

describe("rule count from the shared store", () => {
  it("counts each rule every tool gets, plus each tool's own lines", async () => {
    const { storeRuleCount } = await import("../skills/RulesStoreList");
    expect(storeRuleCount({ shared: "# T\n\n## A\n\n- one\n- two\n\nNot a rule.\n\n## B\n\n* three\n", tools: [{ tool: "codex", text: "<!-- x -->\n- four\n" }] })).toBe(4);
    expect(storeRuleCount({ shared: "<!-- generated -->\n", tools: [] })).toBe(0);
    expect(storeRuleCount(undefined)).toBe(0);
    const { ruleGroups } = await import("../skills/RulesStoreList");
    const fenced = ruleGroups("## Setup\r\n\r\n- Run the script.\r\n\r\n```sh\r\n# install first\r\n## not a heading\r\n- not a rule\r\n```\r\n\r\n## After\r\n\r\n- Check it.\r\n");
    expect(fenced.map((group) => [group.heading, group.rules])).toEqual([["Setup", 1], ["After", 1]]);
    expect(fenced[0].body).toContain("# install first");
    expect(fenced[0].body).toContain("## not a heading");
  });

  it("UX-SKILL-19: a bare label is no tile of its own: it joins the next group, or the one before it", async () => {
    const { ruleGroups } = await import("../skills/RulesStoreList");
    // A label under a heading, with no rule: it leads the next group instead of being a tile.
    const before = ruleGroups("## Proof\n\nPR proof\n\n## Checks\n\n- Run the tests.\n");
    expect(before.map((group) => [group.heading, group.rules])).toEqual([["Checks", 1]]);
    expect(before[0].body).toContain("PR proof");
    expect(before[0].body).toContain("- Run the tests.");
    // A label as the last group joins the group before it.
    const after = ruleGroups("## Checks\n\n- Run the tests.\n\n## Proof\n\nPR proof\n");
    expect(after.map((group) => group.heading)).toEqual(["Checks"]);
    expect(after[0].body).toContain("PR proof");
    // Text of nothing else but a label shows no tile, and a sentence still does.
    // A text of nothing but one short line keeps it: a one-line rule is never lost.
    expect(ruleGroups("Use pnpm\n").map((group) => group.body)).toEqual(["Use pnpm"]);
    // A Chinese rule with no full stop is a rule, not a label.
    expect(ruleGroups("## 測試\n\n提交前必須執行全部測試並截圖給審閱者看\n\n## Checks\n\n- Run the tests.\n").map((group) => group.heading)).toEqual(["測試", "Checks"]);
    expect(ruleGroups("## Proof\n\nShow the screenshots before asking for review.\n").map((group) => group.heading)).toEqual(["Proof"]);
    expect(ruleGroups("## Proof\n\n- PR proof\n").map((group) => group.rules)).toEqual([1]);
    // A heading with nothing under it is skipped.
    expect(ruleGroups("## Empty\n\n## Checks\n\n- Run the tests.\n").map((group) => group.heading)).toEqual(["Checks"]);
  });
});
