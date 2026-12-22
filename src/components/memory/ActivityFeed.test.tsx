// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../i18n";
import ActivityFeed from "./ActivityFeed";
import { activityNeedsYou } from "./activity/ActivityAsks";
import type { AgentActivityItem, AgentConnection } from "../../lib/tauri";

const changesMock = vi.hoisted(() => vi.fn());
const revisionsMock = vi.hoisted(() => vi.fn());
const activityMock = vi.hoisted(() => vi.fn());
const agentsMock = vi.hoisted(() => vi.fn());
// The Now section mounts inside the feed and reads get_activity. Mock plumbing
// only: no assertion in this file changes.
const getActivityMock = vi.hoisted(() => vi.fn());
const heldSkillsMock = vi.hoisted(() => vi.fn());

vi.mock("../../lib/tauri", () => ({
  getActivity: getActivityMock,
  listRecentChanges: changesMock,
  getPageRevisions: revisionsMock,
  listHeldSkills: heldSkillsMock,
  distillReview: vi.fn().mockResolvedValue({ pending: [], orphan_topics: [] }),
  listRefinements: vi.fn().mockResolvedValue({ proposals: [] }),
  listAgentActivity: activityMock,
  listAgents: agentsMock,
  listSetAsideMaterial: vi.fn().mockResolvedValue({ groups: [] }),
  releaseSetAsideMaterial: vi.fn().mockResolvedValue({ released: 0 }),
}));

const agent = (name: string, displayName: string | null): AgentConnection => ({
  id: name,
  name,
  display_name: displayName,
  agent_type: "mcp",
  description: null,
  enabled: true,
  trust_level: "full",
  last_seen_at: null,
  memory_count: 0,
  created_at: 0,
  updated_at: 0,
});

const activity = (item: Partial<AgentActivityItem>): AgentActivityItem => ({
  id: item.id ?? 1,
  timestamp: item.timestamp ?? Math.floor(Date.now() / 1000),
  agent_name: item.agent_name ?? "codex",
  action: item.action ?? "store",
  memory_ids: item.memory_ids ?? null,
  query: item.query ?? null,
  detail: item.detail ?? null,
  memory_titles: item.memory_titles ?? [],
  opens: item.opens,
});

function renderActivityFeed(onOpenReview?: () => void, props: Partial<React.ComponentProps<typeof ActivityFeed>> = {}) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return { ...render(
    <QueryClientProvider client={queryClient}>
      <ActivityFeed onNavigateMemory={vi.fn()} onOpenReview={onOpenReview} {...props} />
    </QueryClientProvider>,
  ), queryClient };
}

describe("ActivityFeed i18n", () => {
  beforeEach(async () => {
    vi.clearAllMocks();
    activityMock.mockReset();
    changesMock.mockReset().mockResolvedValue([]);
    revisionsMock.mockReset();
    heldSkillsMock.mockReset();
    heldSkillsMock.mockResolvedValue([]);
    getActivityMock.mockResolvedValue({
      state: "up_to_date",
      last_activity_at: null,
      assets: [],
      everyday: { job: "everyday", lane: "none", model: null, mode: "unconfigured", available: false },
      synthesis: { job: "synthesis", lane: "none", model: null, mode: "unconfigured", available: false },
      refinement: { ready_for_review: 0, not_ready: 0, found_not_applied: 0, groups: [] },
    });
    await i18n.changeLanguage("zh-Hant");
    agentsMock.mockResolvedValue([
      agent("codex", "Codex"),
      agent("claude-code", "Claude Code"),
    ]);
  });

  it("attributes private activity without calling unnamed tools You", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue(["person", "unknown", "api", "system", "wenlan", "origin", "daemon", "refinery", "origin-worker"].map((name, i) => activity({ id: i + 1, agent_name: name })));
    renderActivityFeed(undefined, { privateActivity: true });
    expect(await screen.findByText("by You")).toBeInTheDocument();
    expect(screen.getAllByText("by a tool with no name")).toHaveLength(3);
    expect(screen.getAllByText("by Wenlan app")).toHaveLength(5);
  });

  it("filters both private sections by who and includes You only when present", async () => {
    await i18n.changeLanguage("en");
    const visit = Date.now() - 100_000;
    localStorage.setItem("wenlan-activity-visit:private", String(visit));
    activityMock.mockResolvedValue([
      activity({ id: 1, timestamp: (visit + 20_000) / 1000, agent_name: "codex", memory_titles: ["New Codex"] }),
      activity({ id: 2, timestamp: (visit + 10_000) / 1000, agent_name: "person", memory_titles: ["New person"] }),
      activity({ id: 3, timestamp: (visit - 10_000) / 1000, agent_name: "codex", memory_titles: ["Old Codex"] }),
      activity({ id: 4, timestamp: (visit - 20_000) / 1000, agent_name: "claude-code", memory_titles: ["Old Claude"] }),
    ]);
    renderActivityFeed(undefined, { privateActivity: true });
    const select = await screen.findByRole("combobox", { name: "Who" });
    expect(within(select).getByRole("option", { name: "You" })).toBeInTheDocument();
    await userEvent.selectOptions(select, "codex");
    expect(screen.getByText("New Codex")).toBeInTheDocument();
    expect(screen.getByText("Old Codex")).toBeInTheDocument();
    expect(screen.queryByText("New person")).toBeNull();
    expect(screen.queryByText("Old Claude")).toBeNull();
  });

  it("does not offer You without a person row", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([activity({ agent_name: "api" })]);
    renderActivityFeed(undefined, { privateActivity: true });
    expect(within(await screen.findByRole("combobox", { name: "Who" })).queryByRole("option", { name: "You" })).toBeNull();
  });

  it("groups nearby private edits of a page and expands the other rows", async () => {
    await i18n.changeLanguage("en");
    localStorage.removeItem("wenlan-activity-visit:private");
    const now = Math.floor(Date.now() / 1000);
    activityMock.mockResolvedValue([0, 60, 120].map((age, i) => activity({
      id: i + 1, timestamp: now - age, action: "page_update", opens: [{ kind: "page", id: "page-1", title: "Grouped page" }],
    })));
    const onOpenPage = vi.fn();
    renderActivityFeed(undefined, { privateActivity: true, onOpenPage });
    const more = await screen.findByText("and 2 more");
    expect(more.closest("details")).not.toHaveAttribute("open");
    await userEvent.click(more);
    expect(more.closest("details")).toHaveAttribute("open");
    expect(screen.getAllByRole("button", { name: /Grouped page/ })).toHaveLength(3);
    await userEvent.click(screen.getAllByRole("button", { name: /Grouped page/ })[1]);
    expect(onOpenPage).toHaveBeenCalledWith("page-1");
  });

  it("does not group different tools or across the visit boundary", async () => {
    await i18n.changeLanguage("en");
    const visit = Date.now() - 100_000;
    localStorage.setItem("wenlan-activity-visit:private", String(visit));
    activityMock.mockResolvedValue([
      activity({ id: 1, timestamp: (visit + 20_000) / 1000, agent_name: "codex", action: "page_update", opens: [{ kind: "page", id: "page-1", title: "Split page" }] }),
      activity({ id: 2, timestamp: (visit + 10_000) / 1000, agent_name: "claude-code", action: "page_update", opens: [{ kind: "page", id: "page-1", title: "Split page" }] }),
      activity({ id: 3, timestamp: (visit - 10_000) / 1000, agent_name: "claude-code", action: "page_update", opens: [{ kind: "page", id: "page-1", title: "Split page" }] }),
    ]);
    renderActivityFeed(undefined, { privateActivity: true, onOpenPage: vi.fn() });
    expect(await screen.findAllByRole("button", { name: /Split page/ })).toHaveLength(3);
    expect(screen.queryByText(/and \d+ more/)).toBeNull();
  });

  it("uses matching memory ids even with different opens, and keeps unnamed actors separate", async () => {
    await i18n.changeLanguage("en");
    localStorage.removeItem("wenlan-activity-visit:private");
    const now = Math.floor(Date.now() / 1000);
    activityMock.mockResolvedValue([
      activity({ id: 1, timestamp: now, memory_ids: "mem-1", opens: [{ kind: "page", id: "page-1", title: "First" }] }),
      activity({ id: 2, timestamp: now - 10, memory_ids: "mem-1", opens: [{ kind: "page", id: "page-2", title: "Second" }] }),
      activity({ id: 3, timestamp: now - 20, agent_name: "unknown", memory_ids: "mem-1" }),
      activity({ id: 4, timestamp: now - 30, agent_name: "unknown", memory_ids: "mem-1" }),
    ]);
    renderActivityFeed(undefined, { privateActivity: true });
    expect(await screen.findAllByText("and 1 more")).toHaveLength(1);
    expect(screen.getAllByText("by a tool with no name")).toHaveLength(2);
  });

  it("does not group searches whose ids differ even when their links match", async () => {
    await i18n.changeLanguage("en");
    localStorage.removeItem("wenlan-activity-visit:private");
    const now = Math.floor(Date.now() / 1000);
    const opens = [{ kind: "memory" as const, id: "A", title: "A" }];
    activityMock.mockResolvedValue([
      activity({ id: 1, timestamp: now, memory_ids: "A,B", opens }),
      activity({ id: 2, timestamp: now - 10, memory_ids: "A,C", opens }),
    ]);
    renderActivityFeed(undefined, { privateActivity: true });
    await screen.findAllByText(/by /);
    expect(screen.queryByText(/and \d+ more/)).toBeNull();
  });

  it("shows no empty Earlier heading when a who filter matches nothing", async () => {
    await i18n.changeLanguage("en");
    localStorage.removeItem("wenlan-activity-visit:private");
    activityMock.mockResolvedValue([
      activity({ id: 1, agent_name: "codex" }),
      activity({ id: 2, agent_name: "person" }),
    ]);
    renderActivityFeed(undefined, { privateActivity: true });
    const who = await screen.findByRole("combobox", { name: "Who" });
    fireEvent.change(who, { target: { value: "person" } });
    expect(await screen.findByText("by You")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Earlier" })).toBeInTheDocument();
    fireEvent.change(who, { target: { value: "codex" } });
    await waitFor(() => expect(screen.queryByText("by You")).toBeNull());
  });

  it("never calls a tool named person:<id> You", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([activity({ id: 1, agent_name: "person:0f1e2d3c-aaaa-bbbb-cccc-111122223333" })]);
    renderActivityFeed(undefined, { privateActivity: true });
    expect(await screen.findByText("by a tool with no name")).toBeInTheDocument();
    expect(screen.queryByText("by You")).toBeNull();
    expect(screen.queryByRole("option", { name: "You" })).toBeNull();
  });

  it("counts a Wenlan worker such as wenlan-skills as the Wenlan app", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([activity({ id: 1, agent_name: "wenlan-skills" })]);
    renderActivityFeed(undefined, { privateActivity: true });
    expect(await screen.findByText("by Wenlan app")).toBeInTheDocument();
  });

  it("does not group searches with different sets of results", async () => {
    await i18n.changeLanguage("en");
    localStorage.removeItem("wenlan-activity-visit:private");
    const now = Math.floor(Date.now() / 1000);
    activityMock.mockResolvedValue(["mem-2", "mem-3"].map((id, i) => activity({
      id: i + 1, timestamp: now - i * 10, action: "search", query: `query ${i}`,
      memory_ids: `mem-1,${id}`, opens: [{ kind: "memory", id: "mem-1", title: "Shared" }, { kind: "memory", id, title: "Other" }],
    })));
    renderActivityFeed(undefined, { privateActivity: true });
    expect(await screen.findByText("“query 0”")).toBeInTheDocument();
    expect(screen.getByText("“query 1”")).toBeInTheDocument();
    expect(screen.queryByText("and 1 more")).toBeNull();
  });

  it("keeps the existing Agent filter and attribution outside the experiment", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([activity({ id: 1, agent_name: "person" }), activity({ id: 2, agent_name: "api" })]);
    renderActivityFeed(undefined, { privateActivity: false });
    expect(await screen.findByRole("combobox", { name: "Agent" })).toBeInTheDocument();
    expect(screen.queryByRole("combobox", { name: "Who" })).toBeNull();
    expect(screen.queryByText("by You")).toBeNull();
  });

  it("orders the private experiment sections and keeps background folded", async () => {
    await i18n.changeLanguage("en");
    const visit = Date.now() - 100_000;
    localStorage.setItem("wenlan-activity-visit:private", String(visit));
    activityMock.mockResolvedValue([
      activity({ id: 1, timestamp: (visit + 10_000) / 1000, memory_titles: ["New item"] }),
      activity({ id: 2, timestamp: (visit - 10_000) / 1000, memory_titles: ["Old item"] }),
      activity({ id: 3, timestamp: (visit - 20_000) / 1000, agent_name: "unknown" }),
    ]);
    const view = renderActivityFeed(undefined, { privateActivity: true, needsYou: true, lead: <p>Waiting item</p> });
    const waiting = screen.getByRole("heading", { name: "Waiting for you" });
    const since = await screen.findByRole("heading", { name: "Since you were last here" });
    const earlier = screen.getByRole("heading", { name: "Earlier" });
    const background = screen.getByText("Background");
    const limit = screen.getByText("Showing recent activity, up to 100 events.");
    for (const [a, b] of [[waiting, since], [since, earlier], [earlier, background], [background, limit]]) {
      expect(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }
    expect(background.closest("details")).not.toHaveAttribute("open");
    expect(screen.getByText("New item").compareDocumentPosition(earlier) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByText("Old item").compareDocumentPosition(earlier) & Node.DOCUMENT_POSITION_PRECEDING).toBeTruthy();
    expect(screen.getByText("by a tool with no name")).toBeInTheDocument();
    const writtenVisit = localStorage.getItem("wenlan-activity-visit:private");
    activityMock.mockResolvedValue([activity({ timestamp: (visit + 10_000) / 1000, memory_titles: ["Refetched item"] })]);
    await act(async () => { await view.queryClient.invalidateQueries({ queryKey: ["agentActivity"] }); });
    const refetched = await screen.findByText("Refetched item");
    expect(screen.getByRole("heading", { name: "Since you were last here" }).compareDocumentPosition(refetched) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Earlier" })).toBeNull();
    expect(localStorage.getItem("wenlan-activity-visit:private")).toBe(writtenVisit);
  });

  it("keeps the visit split stable on rerender and places a first visit under Earlier", async () => {
    await i18n.changeLanguage("en");
    localStorage.removeItem("wenlan-activity-visit:private");
    activityMock.mockResolvedValue([activity({ memory_titles: ["First item"] })]);
    const view = renderActivityFeed(undefined, { privateActivity: true });
    expect(await screen.findByRole("heading", { name: "Earlier" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Since you were last here" })).toBeNull();
    const saved = localStorage.getItem("wenlan-activity-visit:private");
    view.rerender(<QueryClientProvider client={new QueryClient()}><ActivityFeed onNavigateMemory={vi.fn()} privateActivity /></QueryClientProvider>);
    expect(localStorage.getItem("wenlan-activity-visit:private")).toBe(saved);
    expect(screen.queryByRole("heading", { name: "Since you were last here" })).toBeNull();
  });

  it.each(["team side", "experiment off"])("keeps today's layout for %s", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([activity({})]);
    renderActivityFeed(undefined, { privateActivity: false });
    await screen.findByTestId("activity-now");
    expect(screen.queryByRole("heading", { name: "Earlier" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Since you were last here" })).toBeNull();
  });

  it("uses the dot's waiting condition for the heading", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([]);
    expect(activityNeedsYou(true, false, 0, false)).toBe(false);
    expect(activityNeedsYou(true, false, 1, false)).toBe(true);
    expect(activityNeedsYou(true, false, 0, true)).toBe(true);
    expect(activityNeedsYou(true, true, 1, true)).toBe(false);
    expect(activityNeedsYou(false, false, 1, true)).toBe(false);
    renderActivityFeed(undefined, { privateActivity: true, needsYou: activityNeedsYou(true, false, 0, false), lead: <p>Lead</p> });
    expect(screen.queryByRole("heading", { name: "Waiting for you" })).toBeNull();
    expect(screen.getByText("Lead")).toBeInTheDocument();
  });

  it("remembers the newest event shown, not the clock", async () => {
    await i18n.changeLanguage("en");
    localStorage.removeItem("wenlan-activity-visit:private");
    activityMock.mockResolvedValue([activity({ timestamp: 1_700_000_000, memory_titles: ["Shown item"] })]);
    renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByText("Shown item");
    await waitFor(() => expect(localStorage.getItem("wenlan-activity-visit:private")).toBe(String(1_700_000_000_000)));
  });

  it("keeps the last visit when this visit could not read its events", async () => {
    await i18n.changeLanguage("en");
    localStorage.setItem("wenlan-activity-visit:private", "1000");
    activityMock.mockRejectedValue(new Error("offline"));
    renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByText(i18n.t("activityStatus.eventsError"));
    expect(localStorage.getItem("wenlan-activity-visit:private")).toBe("1000");
  });

  it("says there is no activity yet on the private side instead of an empty Earlier", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([]);
    renderActivityFeed(undefined, { privateActivity: true });
    expect(await screen.findByText(i18n.t("activity.empty.noActivity"))).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Earlier" })).toBeNull();
  });

  it("localizes the empty activity state", async () => {
    activityMock.mockResolvedValue([]);

    renderActivityFeed();

    expect(await screen.findByRole("heading", { level: 1, name: "活動" })).toBeInTheDocument();
    expect(
      await screen.findByText("你的 AI 工具與記憶互動時，會出現在這裡。"),
    ).toBeInTheDocument();
  });

  it("puts Review page changes directly under Activity and keeps its callback", async () => {
    activityMock.mockResolvedValue([]);
    const onOpenReview = vi.fn();

    renderActivityFeed(onOpenReview);

    const title = await screen.findByRole("heading", { level: 1, name: "活動" });
    const review = screen.getByRole("button", { name: /審閱頁面變更/ });
    const background = screen.getByTestId("activity-now");
    expect(title.compareDocumentPosition(review) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(review.compareDocumentPosition(background) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await userEvent.click(review);
    expect(onOpenReview).toHaveBeenCalledOnce();
  });

  it("shows loading instead of treating an unread event query as an empty feed", async () => {
    activityMock.mockReturnValue(new Promise(() => {}));

    renderActivityFeed();

    expect(await screen.findByRole("status")).toHaveTextContent("正在載入最近活動…");
    expect(screen.queryByText("你的 AI 工具與記憶互動時，會出現在這裡。")).toBeNull();
  });

  it("shows the read error and only offers a real reread", async () => {
    activityMock.mockRejectedValueOnce(new Error("activity read failed"));
    activityMock.mockResolvedValueOnce([]);

    renderActivityFeed();

    expect(await screen.findByRole("alert")).toHaveTextContent("無法載入最近活動。");
    expect(screen.queryByText("你的 AI 工具與記憶互動時，會出現在這裡。")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "重新讀取" }));
    expect(await screen.findByText("你的 AI 工具與記憶互動時，會出現在這裡。")).toBeInTheDocument();
  });

  it("shows a note's name without the chunker's section label", async () => {
    activityMock.mockResolvedValue([
      activity({ id: 7, action: "store", memory_ids: "memory-1", memory_titles: ["Weekly notes (section_h2_part2)"] }),
    ]);
    renderActivityFeed();
    expect(await screen.findAllByText(/Weekly notes/)).not.toHaveLength(0);
    expect(document.body.textContent).not.toContain("section_h");
  });

  it("localizes visible activity chrome and event copy", async () => {
    const now = Math.floor(Date.now() / 1000);
    activityMock.mockResolvedValue([
      activity({
        id: 1,
        timestamp: now - 30,
        agent_name: "codex",
        action: "store",
        memory_ids: "memory-1",
        memory_titles: ["Goal command context"],
      }),
      activity({
        id: 2,
        timestamp: now - 120,
        agent_name: "claude-code",
        action: "search",
        query: "i18n",
        memory_titles: [],
      }),
      // No tool name: the bare `wenlan` command, a hook or a script.
      activity({
        id: 3,
        timestamp: now - 200,
        agent_name: "unknown",
        action: "page_read",
        detail: JSON.stringify({ page_title: "Terminal page" }),
      }),
    ]);

    renderActivityFeed();

    expect(await screen.findByText("今天")).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "動作" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "代理" })).toBeInTheDocument();
    expect(screen.getAllByText("記住").length).toBeGreaterThan(0);
    expect(screen.getAllByText("回憶").length).toBeGreaterThan(0);
    expect(screen.getByText("記住了 1 則記憶")).toBeInTheDocument();
    expect(screen.getByText("搜尋了你的記憶")).toBeInTheDocument();
    expect(screen.getByText("由 Codex")).toBeInTheDocument();
    expect(screen.getByText("由 未署名的工具")).toBeInTheDocument();
    expect(screen.getByText("剛剛")).toBeInTheDocument();
  });

  it("localizes backend refinement and steep activity details", async () => {
    const now = Math.floor(Date.now() / 1000);
    activityMock.mockResolvedValue([
      activity({
        id: 1,
        timestamp: now - 30,
        agent_name: "origin",
        action: "steep",
        detail: "Wenlan resolved 10 memory contradictions",
      }),
      activity({
        id: 2,
        timestamp: now - 90,
        agent_name: "daemon",
        action: "refinement_resolve",
        detail: JSON.stringify({
          action: "detect_contradiction",
          new_status: "dismissed",
          source_ids: ["mem_a", "mem_b"],
        }),
      }),
    ]);

    renderActivityFeed();

    expect(await screen.findByText("文瀾解決了 10 個記憶矛盾")).toBeInTheDocument();
    expect(screen.getAllByText("解決精煉").length).toBeGreaterThan(0);
    expect(screen.getByText("將記憶矛盾標記為已忽略")).toBeInTheDocument();
    expect(screen.queryByText("REFINEMENT_RESOLVE")).not.toBeInTheDocument();
    expect(screen.queryByText(/detect_contradiction/)).not.toBeInTheDocument();
  });

  it("shows a rule borrow in plain words, never the JSON it is stored as", async () => {
    const detail = JSON.stringify({
      space_id: "spc_0f4c2b7e-1111-2222-3333-444455556666",
      rule_id: "rule_1",
      page_title: "How I work",
      self_report: null,
    });
    activityMock.mockResolvedValue([
      activity({ id: 1, action: "skill_read", detail }),
      activity({ id: 2, action: "unknown_kind", detail: "{\"a\":1}" }),
    ]);

    renderActivityFeed();

    expect(await screen.findByText("讀取了「How I work」中的規則")).toBeInTheDocument();
    expect(screen.queryByText(/spc_|rule_id|skill_read|\{/)).not.toBeInTheDocument();
  });

  it("UX-FIND-9 opens only daemon-addressed memories, pages and Rules", async () => {
    await i18n.changeLanguage("en");
    const onNavigateMemory = vi.fn();
    const onOpenPage = vi.fn();
    const onOpenRules = vi.fn();
    activityMock.mockResolvedValue([
      activity({ id: 1, action: "store", memory_ids: "legacy-memory", memory_titles: ["Open note"], opens: [{ kind: "memory", id: "mem-1", title: "Open note" }] }),
      activity({ id: 2, action: "page_create", detail: 'created "New page" from 1 memory', opens: [{ kind: "page", id: "page-1", title: "New page" }] }),
      activity({ id: 3, action: "page_read", detail: JSON.stringify({ page_title: "Read page" }), opens: [{ kind: "page", id: "page-2", title: "Read page" }] }),
      activity({ id: 4, action: "skill_read", detail: JSON.stringify({ page_title: "Read rules" }), opens: [{ kind: "page", id: "page-3", title: "Read rules" }] }),
      activity({ id: 5, action: "skill_reported", detail: JSON.stringify({ page_title: "Reported rules" }), opens: [{ kind: "page", id: "page-4", title: "Reported rules" }] }),
      activity({ id: 6, action: "personal_rules_read", detail: JSON.stringify({ layer: "personal" }) }),
      activity({ id: 7, action: "page_attach", opens: [{ kind: "page", id: "page-5", title: "Attached page" }] }),
    ]);

    renderActivityFeed(undefined, { onNavigateMemory, onOpenPage, onOpenRules });

    await userEvent.click(await screen.findByRole("button", { name: "Open note" }));
    await userEvent.click(screen.getByRole("button", { name: /New page/ }));
    await userEvent.click(screen.getByRole("button", { name: /read “Read page”/i }));
    await userEvent.click(screen.getByRole("button", { name: /read rules from “Read rules”/i }));
    await userEvent.click(screen.getByRole("button", { name: /Reported rules/ }));
    await userEvent.click(screen.getByRole("button", { name: /read your rules/i }));
    await userEvent.click(screen.getByRole("button", { name: /added to an existing page/i }));

    expect(onNavigateMemory).toHaveBeenCalledExactlyOnceWith("mem-1");
    expect(onOpenPage.mock.calls).toEqual([["page-1"], ["page-2"], ["page-3"], ["page-4"], ["page-5"]]);
    expect(onOpenRules).toHaveBeenCalledOnce();
    expect(screen.getAllByRole("button", { name: "Open note" })).toHaveLength(1);
  });

  it("UX-FIND-9 keeps separate memory opens when their titles match", async () => {
    const onNavigateMemory = vi.fn();
    activityMock.mockResolvedValue([
      activity({
        id: 1,
        action: "store",
        memory_titles: ["Same title", "Same title", "No address"],
        opens: [
          { kind: "memory", id: "mem-1", title: "Same title" },
          { kind: "memory", id: "mem-2", title: "Same title" },
        ],
      }),
    ]);

    renderActivityFeed(undefined, { onNavigateMemory });

    const chips = await screen.findAllByRole("button", { name: "Same title" });
    expect(chips).toHaveLength(2);
    expect(screen.getByText("No address").closest("button")).toBeNull();
    await userEvent.click(chips[0]);
    await userEvent.click(chips[1]);
    expect(onNavigateMemory.mock.calls).toEqual([["mem-1"], ["mem-2"]]);
  });

  it("UX-FIND-9 keeps unavailable addresses plain", async () => {
    await i18n.changeLanguage("en");
    const onOpenSkill = vi.fn();
    const onOpenPage = vi.fn();
    activityMock.mockResolvedValue([
      activity({ id: 1, action: "store", memory_titles: ["No address"] }),
      activity({ id: 2, action: "page_grow", detail: 'grew "Gone page"', opens: [{ kind: "memory", id: "mem-old", title: "Old source" }] }),
      activity({ id: 4, action: "page_update", detail: "title=Fallback page, sources=2" }),
      activity({ id: 3, action: "held_skill_read", detail: JSON.stringify({ skill_name: "orca-cli" }) }),
    ]);

    renderActivityFeed(undefined, { onOpenSkill, onOpenPage });

    const skillText = await screen.findByText(/the skill “orca-cli”/i);
    expect(skillText.closest("button")).toBeNull();
    expect(screen.getByText("No address").closest("button")).toBeNull();
    expect(screen.queryByRole("button", { name: /Gone page/ })).toBeNull();
    expect(screen.getByText(/grew a page/i).closest("button")).toBeNull();
    expect(screen.getByText("Fallback page").closest("button")).toBeNull();
    expect(heldSkillsMock).toHaveBeenCalledOnce();
    expect(onOpenSkill).not.toHaveBeenCalled();
  });

  it("UX-FIND-9 opens a held skill only while it is held", async () => {
    await i18n.changeLanguage("en");
    const onOpenSkill = vi.fn();
    heldSkillsMock.mockResolvedValue([{ name: "orca-cli" }]);
    activityMock.mockResolvedValue([
      activity({ id: 1, action: "held_skill_read", detail: JSON.stringify({ skill_name: "orca-cli" }) }),
    ]);

    renderActivityFeed(undefined, { onOpenSkill });

    await userEvent.click(await screen.findByRole("button", { name: /the skill “orca-cli”/i }));
    expect(onOpenSkill).toHaveBeenCalledExactlyOnceWith("orca-cli");
  });

  it("UX-FIND-9 folds adjacent reads by the same tool", async () => {
    await i18n.changeLanguage("en");
    const now = Math.floor(Date.now() / 1000);
    activityMock.mockResolvedValue([
      activity({ id: 1, timestamp: now - 30, action: "page_read", agent_name: "codex", detail: JSON.stringify({ page_title: "Same page" }), opens: [{ kind: "page", id: "page-1", title: "Same page" }] }),
      activity({ id: 2, timestamp: now - 10, action: "page_read", agent_name: "codex", detail: JSON.stringify({ page_title: "Same page" }), opens: [{ kind: "page", id: "page-1", title: "Same page" }] }),
      activity({ id: 3, timestamp: now - 5, action: "page_read", agent_name: "claude-code", detail: JSON.stringify({ page_title: "Same page" }), opens: [{ kind: "page", id: "page-1", title: "Same page" }] }),
    ]);

    renderActivityFeed();

    expect(await screen.findAllByText(/read “Same page”/i)).toHaveLength(2);
  });

  it("UX-FIND-9 folds back-to-back reads of the personal rules", async () => {
    await i18n.changeLanguage("en");
    const now = Math.floor(Date.now() / 1000);
    activityMock.mockResolvedValue([
      activity({ id: 1, timestamp: now - 30, action: "personal_rules_read", detail: JSON.stringify({ layer: { kind: "shared" } }) }),
      activity({ id: 2, timestamp: now - 20, action: "personal_rules_read", detail: JSON.stringify({ layer: { kind: "shared" } }) }),
      activity({ id: 3, timestamp: now - 10, action: "personal_rules_read", detail: JSON.stringify({ layer: { kind: "tool", tool: "codex" } }) }),
    ]);

    renderActivityFeed(undefined, { onOpenRules: vi.fn() });

    expect(await screen.findAllByRole("button", { name: "Read your rules" })).toHaveLength(1);
  });

  it.each([
    { language: "en", label: "Rules read", sentence: "Read rules from “A rule page”" },
    { language: "zh-Hans", label: "读取规则", sentence: "读取了「A rule page」中的规则" },
    { language: "zh-Hant", label: "讀取規則", sentence: "讀取了「A rule page」中的規則" },
  ])("UX-FIND-9 uses localized plain words for a rules read in $language", async ({ language, label, sentence }) => {
    await i18n.changeLanguage(language);
    const onOpenPage = vi.fn();
    activityMock.mockResolvedValue([
      activity({ id: 1, action: "skill_read", detail: JSON.stringify({ page_title: "A rule page" }), opens: [{ kind: "page", id: "page-1", title: "A rule page" }] }),
      activity({ id: 2, action: "personal_rules_read" }),
      activity({ id: 3, action: "store" }),
    ]);

    renderActivityFeed(undefined, { onOpenPage });

    expect(await screen.findAllByRole("option", { name: label })).toHaveLength(1);
    expect(screen.getByRole("button", { name: sentence })).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/skill_read|rule_id|"layer"|\{/);
  });

  it("lists one tool once in the agent filter, whatever session id its name carries", async () => {
    activityMock.mockResolvedValue([
      activity({ id: 1, action: "store", agent_name: "codex" }),
      activity({ id: 2, action: "search", agent_name: "codex:01a10ab0-1111-4222-8333-444455556666" }),
      activity({ id: 3, action: "store", agent_name: "claude-code" }),
    ]);

    renderActivityFeed();

    const select = await screen.findByRole("combobox", { name: "代理" });
    const labels = Array.from(select.querySelectorAll("option")).map((o) => o.textContent);
    expect(labels.filter((l) => l === "Codex")).toHaveLength(1);
  });

  it("deduplicates agent filter entries by tool family and filters every family row", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([
      activity({ id: 1, agent_name: "codex", action: "store" }),
      activity({ id: 2, agent_name: "codex-mcp-client", action: "search" }),
      activity({ id: 3, agent_name: "chatgpt", action: "read" }),
      activity({ id: 4, agent_name: "openai-mcp", action: "forget" }),
      activity({ id: 5, agent_name: "cursor", action: "page_create" }),
      activity({ id: 6, agent_name: "cursor-vscode", action: "page_grow" }),
    ]);

    renderActivityFeed();

    const select = await screen.findByRole("combobox", { name: "Agent" });
    const labels = Array.from(select.querySelectorAll("option")).map((o) => o.textContent);
    expect(labels.filter((label) => ["Codex", "ChatGPT", "Cursor", "ChatGPT / Codex", "Codex MCP Client", "Cursor VS Code"].includes(label ?? "")).sort())
      .toEqual(["ChatGPT", "Codex", "Cursor"]);
    await userEvent.selectOptions(select, "codex");
    expect(await screen.findByText(/stored a memory/i)).toBeInTheDocument();
    expect(screen.getByText(/searched your memory/i)).toBeInTheDocument();
    expect(screen.queryByText(/read your memory/i)).not.toBeInTheDocument();
  });

  it("names a page attach and any unknown kind in plain words, never the raw key", async () => {
    activityMock.mockResolvedValue([
      activity({ id: 1, action: "page_attach" }),
      activity({ id: 2, action: "some_future_kind" }),
    ]);

    renderActivityFeed();

    expect((await screen.findAllByText("加入頁面")).length).toBeGreaterThan(0);
    expect(screen.getAllByText("其他動態").length).toBeGreaterThan(0);
    expect(screen.queryByText(/page_attach|some_future_kind/i)).not.toBeInTheDocument();
  });

  it.each([
    {
      language: "zh-Hant",
      actionFilter: "動作",
      labels: ["略過頁面更新", "新增觀察", "新增實體", "新增關聯", "自動取代關聯"],
    },
    {
      language: "zh-Hans",
      actionFilter: "动作",
      labels: ["跳过页面更新", "新增观察", "新增实体", "新增关系", "自动替换关系"],
    },
  ])("localizes backend action ids in the $language action filter", async ({ language, actionFilter, labels }) => {
    await i18n.changeLanguage(language);
    const now = Math.floor(Date.now() / 1000);
    const rawActions = [
      "page_skip_user_edited",
      "observation_add",
      "entity_create",
      "relation_create",
      "relation_supersede_auto",
    ];

    activityMock.mockResolvedValue(
      rawActions.map((action, index) =>
        activity({
          id: index + 1,
          timestamp: now - index * 30,
          action,
        }),
      ),
    );

    renderActivityFeed();

    expect(await screen.findByRole("combobox", { name: actionFilter })).toBeInTheDocument();
    for (const label of labels) {
      expect(screen.getAllByText(label).length).toBeGreaterThan(0);
    }
    for (const rawAction of rawActions) {
      expect(screen.queryByText(rawAction)).not.toBeInTheDocument();
    }
  });

  it("maps legacy backend steep wording to current English page copy", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([
      activity({
        action: "steep",
        detail: "Wenlan refreshed 2 concepts with new information",
      }),
    ]);

    renderActivityFeed();

    expect(
      await screen.findByText("Wenlan refreshed 2 pages with new information"),
    ).toBeInTheDocument();
    expect(screen.queryByText(/concept/i)).not.toBeInTheDocument();
  });
});


describe("private activity own edits", () => {
  const change = (page_id: string, changed_at_ms: number, edited_by = "manual_edit") =>
    ({ page_id, title: page_id, changed_at_ms, edited_by, change_kind: "revised" as const });
  beforeEach(async () => {
    vi.clearAllMocks();
    await i18n.changeLanguage("en");
    localStorage.removeItem("wenlan-activity-visit:private");
    changesMock.mockReset().mockResolvedValue([]);
    activityMock.mockReset().mockResolvedValue([]);
    agentsMock.mockResolvedValue([agent("codex", "Codex")]);
    getActivityMock.mockResolvedValue({ state: "up_to_date", assets: [], everyday: {}, synthesis: {}, refinement: {} });
  });

  it("shows only person changes after the last visit, in time order with other activity", async () => {
    const now = Date.now();
    localStorage.setItem("wenlan-activity-visit:private", String(now - 100000));
    changesMock.mockResolvedValue([change("My page", now - 30000), change("AI page", now - 10000, "agent_refresh")]);
    activityMock.mockResolvedValue([activity({ id: 42, timestamp: (now - 20000) / 1000, memory_titles: ["Tool row"] })]);
    renderActivityFeed(undefined, { privateActivity: true, onOpenPage: vi.fn() });
    const heading = await screen.findByRole("heading", { name: "Since you were last here" });
    const section = heading.parentElement!;
    expect(within(section).getByText("Edited a page")).toBeInTheDocument();
    expect(within(section).getByText("by You")).toBeInTheDocument();
    expect(within(section).queryByText("AI page")).toBeNull();
    expect(section.textContent!.indexOf("Tool row")).toBeLessThan(section.textContent!.indexOf("My page"));
    expect(changesMock).toHaveBeenCalledWith(100);
  });

  it("keeps the newest edit per page and local day", async () => {
    const today = new Date(); today.setHours(12, 0, 0, 0);
    const yesterday = new Date(today); yesterday.setDate(today.getDate() - 1);
    changesMock.mockResolvedValue([change("Newest title", today.getTime()),
      { ...change("Newest title", today.getTime() - 1000), title: "Old title" },
      change("Newest title", yesterday.getTime())]);
    renderActivityFeed(undefined, { privateActivity: true, onOpenPage: vi.fn() });
    expect(await screen.findAllByText("Edited a page")).toHaveLength(2);
    expect(screen.queryByText("Old title")).toBeNull();
  });

  it("filters own edits as You and hides them for a tool", async () => {
    changesMock.mockResolvedValue([change("My page", Date.now())]);
    activityMock.mockResolvedValue([activity({ memory_titles: ["Tool row"] })]);
    renderActivityFeed(undefined, { privateActivity: true, onOpenPage: vi.fn() });
    await screen.findByText("My page");
    const who = screen.getByRole("combobox", { name: "Who" });
    await userEvent.selectOptions(who, "person");
    expect(screen.getByText("My page")).toBeInTheDocument();
    expect(screen.queryByText("Tool row")).toBeNull();
    await userEvent.selectOptions(who, "codex");
    expect(screen.queryByText("My page")).toBeNull();
    expect(screen.getByText("Tool row")).toBeInTheDocument();
  });

  it("opens the existing change dialog", async () => {
    changesMock.mockResolvedValue([change("My page", Date.now())]);
    revisionsMock.mockResolvedValue({ history: [{ kind: "person_edit", at: Date.now() / 1000, version: 1, edited_by: "manual_edit", text: "My text" }] });
    renderActivityFeed(undefined, { privateActivity: true });
    await userEvent.click(await screen.findByRole("button", { name: "See what changed" }));
    expect(await screen.findByRole("dialog")).toHaveTextContent("My text");
    expect(revisionsMock).toHaveBeenCalledWith("My page", true);
  });

  it("leaves out archives and restores", async () => {
    changesMock.mockResolvedValue([{ ...change("Gone page", Date.now()), change_kind: "archived" as const },
      { ...change("Back page", Date.now()), change_kind: "restored" as const }]);
    activityMock.mockResolvedValue([activity({ memory_titles: ["Tool row"] })]);
    renderActivityFeed(undefined, { privateActivity: true, onOpenPage: vi.fn() });
    await screen.findByText("Tool row");
    expect(screen.queryByText("Edited a page")).toBeNull();
  });

  it("shows the person's own change, without Put back, when an AI wrote after it", async () => {
    const at = Date.now() - 60000;
    changesMock.mockResolvedValue([change("My page", at)]);
    revisionsMock.mockResolvedValue({ history: [
      { kind: "ai_edit", at: Date.now() / 1000, version: 3, edited_by: "agent_refresh", agent: "codex", text: "AI text" },
      { kind: "person_edit", at: at / 1000, version: 2, edited_by: "manual_edit", text: "My text" },
      { kind: "ai_edit", at: at / 1000 - 600, version: 1, edited_by: "agent_create", agent: "codex", text: "First text" }] });
    renderActivityFeed(undefined, { privateActivity: true });
    await userEvent.click(await screen.findByRole("button", { name: "See what changed" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent("My text");
    expect(dialog).not.toHaveTextContent("AI text");
    expect(within(dialog).queryByRole("button", { name: /put back/i })).toBeNull();
  });

  it("opens an accepted revision, which history lists as an AI edit", async () => {
    const at = Date.now();
    changesMock.mockResolvedValue([change("My page", at, "revision_accept")]);
    revisionsMock.mockResolvedValue({ history: [{ kind: "ai_edit", at: at / 1000, version: 1, edited_by: "revision_accept", text: "Accepted text" }] });
    renderActivityFeed(undefined, { privateActivity: true });
    await userEvent.click(await screen.findByRole("button", { name: "See what changed" }));
    expect(await screen.findByRole("dialog")).toHaveTextContent("Accepted text");
  });

  it("keeps the feed when recent changes fail", async () => {
    changesMock.mockRejectedValue(new Error("offline"));
    activityMock.mockResolvedValue([activity({ memory_titles: ["Tool row"] })]);
    renderActivityFeed(undefined, { privateActivity: true });
    expect(await screen.findByText("Tool row")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("does not request recent changes outside private activity", async () => {
    renderActivityFeed(undefined, { privateActivity: false });
    await waitFor(() => expect(activityMock).toHaveBeenCalled());
    expect(changesMock).not.toHaveBeenCalled();
  });
});
