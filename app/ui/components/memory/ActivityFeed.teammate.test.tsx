// SPDX-License-Identifier: AGPL-3.0-only
// Wording fix: a teammate's change reads as "a teammate" in Activity, and the
// Chinese words say 活动 and 活動.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../i18n";
import ActivityFeed from "./ActivityFeed";
import { toolFamilyOf } from "../../lib/agents";
import type { AgentActivityItem, AgentConnection } from "../../lib/tauri";

const activityMock = vi.hoisted(() => vi.fn());
const getActivityMock = vi.hoisted(() => vi.fn());
const agentsMock = vi.hoisted(() => vi.fn());

vi.mock("../../lib/tauri", () => ({
  getActivity: getActivityMock,
  listHeldSkills: vi.fn().mockResolvedValue([]),
  distillReview: vi.fn().mockResolvedValue({ pending: [], orphan_topics: [] }),
  listRefinements: vi.fn().mockResolvedValue({ proposals: [] }),
  listAgentActivity: activityMock,
  listAgents: agentsMock,
  listSetAsideMaterial: vi.fn().mockResolvedValue({ groups: [] }),
  getRulesSetupReview: vi.fn().mockResolvedValue({ items: [], review_tools: {} }),
  releaseSetAsideMaterial: vi.fn().mockResolvedValue({ released: 0 }),
}));

const agent = (name: string, displayName: string, agentType = "mcp"): AgentConnection => ({
  id: name,
  name,
  display_name: displayName,
  agent_type: agentType,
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
  timestamp: Math.floor(Date.now() / 1000) - (item.id ?? 1) * 10,
  agent_name: item.agent_name ?? "codex",
  action: item.action ?? "store",
  memory_ids: item.memory_ids ?? null,
  query: item.query ?? null,
  detail: item.detail ?? null,
  memory_titles: item.memory_titles ?? [],
  opens: item.opens,
});

function renderActivityFeed() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={queryClient}>
      <ActivityFeed onNavigateMemory={vi.fn()} />
    </QueryClientProvider>,
  );
  return queryClient;
}

describe("ActivityFeed teammate wording", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    activityMock.mockReset();
    agentsMock.mockResolvedValue([]);
    getActivityMock.mockResolvedValue({
      state: "up_to_date",
      last_activity_at: null,
      assets: [],
      everyday: { job: "everyday", lane: "none", model: null, mode: "unconfigured", available: false },
      synthesis: { job: "synthesis", lane: "none", model: null, mode: "unconfigured", available: false },
      refinement: { ready_for_review: 0, not_ready: 0, found_not_applied: 0, groups: [] },
    });
  });

  afterEach(async () => {
    await i18n.changeLanguage("en");
  });

  it.each([
    ["en", "by a teammate", "by a teammate’s AI tool", "forgotten on another computer"],
    ["zh-Hans", "由 一位队友", "由 一位队友的 AI 工具", "已在另一台电脑上遗忘"],
    ["zh-Hant", "由 一位隊友", "由 一位隊友的 AI 工具", "已在另一台電腦上遺忘"],
  ])("%s: names a teammate and the AI form, in both spellings", async (language, person, ai, forgotten) => {
    await i18n.changeLanguage(language);
    activityMock.mockResolvedValue([
      activity({ id: 1, agent_name: "shared_person:m_amy", memory_titles: ["One"] }),
      activity({ id: 2, agent_name: "shared-person:m-amy", memory_titles: ["Two"] }),
      activity({ id: 3, agent_name: "shared_ai:m_amy", memory_titles: ["Three"] }),
      activity({ id: 4, agent_name: "shared-ai:m-amy", memory_titles: ["Four"] }),
      activity({ id: 5, agent_name: "library_sync", action: "forget", detail: "forgotten on another computer" }),
    ]);

    renderActivityFeed();

    expect(await screen.findAllByText(person)).toHaveLength(2);
    expect(screen.getAllByText(ai)).toHaveLength(2);
    expect(screen.getByText(forgotten)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/Shared Person|Shared Ai|m_amy|m-amy/i);
  });

  it("keeps the label when a registered name or a session-shaped id would take it", async () => {
    const uuid = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
    agentsMock.mockResolvedValue([agent("shared_ai:amy", "Amy", "claude_code"), agent("shared-person:amy", "Amy")]);
    activityMock.mockResolvedValue([
      activity({ id: 1, agent_name: "shared_ai:amy", memory_titles: ["One"] }),
      activity({ id: 2, agent_name: "shared-person:amy", memory_titles: ["Two"] }),
      activity({ id: 3, agent_name: `shared_ai:${uuid}`, memory_titles: ["Three"] }),
      activity({ id: 4, agent_name: `shared-person:${uuid}`, memory_titles: ["Four"] }),
    ]);

    renderActivityFeed();

    expect(await screen.findAllByText("by a teammate’s AI tool")).toHaveLength(2);
    expect(screen.getAllByText("by a teammate")).toHaveLength(2);
    const options = within(screen.getByRole("combobox", { name: "Agent" }))
      .getAllByRole("option")
      .map((option) => option.textContent);
    expect([...options].sort()).toEqual(["Agent", "a teammate", "a teammate’s AI tool"]);
    expect(document.body.textContent).not.toMatch(/Amy|Shared AI|Shared Person|0190a1b2/);
  });

  it("leaves a tool named shared-ai or shared-person alone, and tool groups as they were", async () => {
    agentsMock.mockResolvedValue([agent("shared-ai", "My Tool")]);
    activityMock.mockResolvedValue([
      activity({ id: 1, agent_name: "shared-ai", memory_titles: ["One"] }),
      activity({ id: 2, agent_name: "shared-person", memory_titles: ["Two"] }),
      activity({ id: 3, agent_name: "shared-ai:local:dev", memory_titles: ["Three"] }),
      activity({ id: 4, agent_name: "shared-person:", memory_titles: ["Four"] }),
    ]);

    renderActivityFeed();

    expect(await screen.findByText("by My Tool")).toBeInTheDocument();
    expect(screen.getByText("by Shared Person")).toBeInTheDocument();
    expect(screen.getByText(/^by Shared Ai/)).toBeInTheDocument();
    expect(screen.getByText("by Shared Person:")).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/teammate/);
    const family = (name: string) => toolFamilyOf({ name, agent_type: "claude_code" });
    expect(family("shared_ai:amy")).toBe("claude-code");
    expect(toolFamilyOf({ name: "shared_ai:amy", agent_type: "" })).not.toBe(
      toolFamilyOf({ name: "shared_ai:bob", agent_type: "" }),
    );
  });

  it("does not make a teammate of a session id stripped off a tool name", async () => {
    const uuid = (tail: string) => `0123abcd-0123-4abc-8abc-0123456789${tail}`;
    activityMock.mockResolvedValue([
      activity({ id: 1, agent_name: `shared-ai:local:${uuid("ab")}`, memory_titles: ["One"] }),
      activity({ id: 2, agent_name: `shared-ai:local:${uuid("cd")}`, memory_titles: ["Two"] }),
      activity({ id: 3, agent_name: "shared-ai:local", memory_titles: ["Three"] }),
    ]);

    renderActivityFeed();

    const filter = await screen.findByRole("combobox", { name: "Agent" });
    expect(within(filter).getAllByRole("option").map((option) => option.textContent).sort()).toEqual([
      "Agent",
      "Shared Ai:local",
      "a teammate’s AI tool",
    ]);
    expect(screen.getAllByText("by Shared Ai:local")).toHaveLength(2);
    await userEvent.selectOptions(filter, "Shared Ai:local");
    expect(screen.getByText("Two")).toBeInTheDocument();
    expect(screen.queryByText("Three")).not.toBeInTheDocument();
    await userEvent.selectOptions(filter, "a teammate’s AI tool");
    expect(screen.getByText("Three")).toBeInTheDocument();
    expect(screen.queryByText("One")).not.toBeInTheDocument();
  });

  it("does not let a tool named like the label, or the key, join the teammate filter", async () => {
    agentsMock.mockResolvedValue([agent("tool-x", "shared_person:")]);
    activityMock.mockResolvedValue([
      activity({ id: 1, agent_name: "shared_person:m_amy", memory_titles: ["One"] }),
      activity({ id: 2, agent_name: "a-teammate", memory_titles: ["Two"] }),
      activity({ id: 3, agent_name: "tool-x", memory_titles: ["Three"] }),
    ]);

    renderActivityFeed();

    const filter = await screen.findByRole("combobox", { name: "Agent" });
    expect(within(filter).getAllByRole("option").map((option) => option.textContent).sort()).toEqual([
      "A Teammate",
      "Agent",
      "a teammate",
      "shared_person:",
    ]);
    await userEvent.selectOptions(filter, "a teammate");
    expect(screen.getByText("by a teammate")).toBeInTheDocument();
    expect(screen.queryByText("by A Teammate")).not.toBeInTheDocument();
    expect(screen.queryByText("by shared_person:")).not.toBeInTheDocument();
  });

  it("keeps the teammate filter selected when another teammate stands for it after a refresh", async () => {
    const byAmy = (id: number) => activity({ id, agent_name: "shared_person:m_amy", memory_titles: [`Amy ${id}`] });
    const byBob = (id: number) => activity({ id, agent_name: "shared_person:m_bob", memory_titles: [`Bob ${id}`] });
    const other = activity({ id: 9, agent_name: "my-tool", memory_titles: ["Other"] });
    activityMock.mockResolvedValue([byAmy(1), byAmy(2), byBob(3), other]);

    const queryClient = renderActivityFeed();

    const filter = await screen.findByRole("combobox", { name: "Agent" });
    await userEvent.selectOptions(filter, "a teammate");
    expect(screen.queryByText("by My Tool")).not.toBeInTheDocument();

    activityMock.mockResolvedValue([byBob(4), byBob(5), other]);
    await act(() => queryClient.invalidateQueries());

    expect(await screen.findByText("Bob 4")).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Agent" })).toHaveValue("shared_person:");
    expect(screen.queryByText("by My Tool")).not.toBeInTheDocument();
  });

  it("shows your own rows again when a refresh leaves the teammate filter with no choice", async () => {
    const byAmy = activity({ id: 1, agent_name: "shared_person:m_amy", memory_titles: ["Amy 1"] });
    const byBob = activity({ id: 2, agent_name: "shared_person:m_bob", memory_titles: ["Bob 2"] });
    const mine = activity({ id: 3, agent_name: "person", memory_titles: ["Mine 3"] });
    const other = activity({ id: 4, agent_name: "my-tool", memory_titles: ["Other 4"] });
    activityMock.mockResolvedValue([byAmy, byBob, mine, other]);

    const queryClient = renderActivityFeed();

    await userEvent.selectOptions(await screen.findByRole("combobox", { name: "Agent" }), "a teammate");
    expect(screen.queryByText("Mine 3")).not.toBeInTheDocument();

    activityMock.mockResolvedValue([byBob, mine]);
    await act(() => queryClient.invalidateQueries());

    expect(await screen.findByText("Mine 3")).toBeInTheDocument();
    expect(screen.getByText("Bob 2")).toBeInTheDocument();
    expect(screen.queryByRole("combobox", { name: "Agent" })).not.toBeInTheDocument();
  });

  it("shows your own rows again when a refresh drops the tool the filter was on", async () => {
    const byBob = activity({ id: 1, agent_name: "shared_person:m_bob", memory_titles: ["Bob 1"] });
    const mine = activity({ id: 2, agent_name: "person", memory_titles: ["Mine 2"] });
    const gone = activity({ id: 3, agent_name: "my-tool", memory_titles: ["Gone 3"] });
    const stays = activity({ id: 4, agent_name: "other-tool", memory_titles: ["Stays 4"] });
    activityMock.mockResolvedValue([byBob, mine, gone, stays]);

    const queryClient = renderActivityFeed();

    const filter = await screen.findByRole("combobox", { name: "Agent" });
    await userEvent.selectOptions(filter, "my-tool");
    expect(screen.queryByText("Mine 2")).not.toBeInTheDocument();

    activityMock.mockResolvedValue([byBob, mine, stays]);
    await act(() => queryClient.invalidateQueries());

    expect(await screen.findByText("Mine 2")).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Agent" })).toHaveValue("");
  });

  it("keeps two teammates' reads of one page apart, and folds one teammate's own", async () => {
    const read = (id: number, agent_name: string) =>
      activity({ id, agent_name, action: "page_read", detail: JSON.stringify({ page_title: "Harbour lamp rota" }) });
    activityMock.mockResolvedValue([
      read(1, "shared_ai:m_amy"),
      read(2, "shared_ai:m_amy"),
      read(3, "shared_ai:m_bob"),
      read(4, "shared-ai:m-bob"),
    ]);

    renderActivityFeed();

    expect(await screen.findAllByText("by a teammate’s AI tool")).toHaveLength(3);
  });

  it.each([
    ["en", "A change to “Tea” is waiting"],
    ["zh-Hans", "「Tea」有一处改动待确认"],
    ["zh-Hant", "「Tea」有一處改動待確認"],
  ])("a waiting change to a page reads in plain words in %s", async (language, sentence) => {
    await i18n.changeLanguage(language);
    activityMock.mockResolvedValue([
      activity({
        id: 1,
        agent_name: "codex",
        action: "page_revision_card",
        memory_titles: ["Revision: Tea"],
        opens: [{ kind: "page", id: "page-tea", title: "Tea" }],
      }),
    ]);

    renderActivityFeed();

    expect(await screen.findByText(sentence)).toBeInTheDocument();
    expect(screen.queryByText(/Revision:/)).not.toBeInTheDocument();
  });

  it("a waiting change shows the page's display title, without a commit-like id", async () => {
    activityMock.mockResolvedValue([
      activity({
        id: 1,
        agent_name: "codex",
        action: "page_revision_card",
        opens: [{ kind: "page", id: "page-tea", title: "Tea notes 16e25880" }],
      }),
    ]);

    renderActivityFeed();

    expect(await screen.findByText("A change to “Tea notes” is waiting")).toBeInTheDocument();
    expect(screen.queryByText(/16e25880/)).not.toBeInTheDocument();
  });

  it.each([
    ["en", "A newer change replaced one that was waiting."],
    ["zh-Hans", "一处较新的改动取代了原本待确认的改动。"],
    ["zh-Hant", "一處較新的改動取代了原本待確認的改動。"],
  ])("a replaced waiting change reads in plain words, with no chips, in %s", async (language, sentence) => {
    await i18n.changeLanguage(language);
    activityMock.mockResolvedValue([
      activity({
        id: 1,
        agent_name: "codex",
        action: "page_revision_replaced",
        memory_titles: ["Revision: Tea", "Revision: Tea"],
        opens: [],
      }),
    ]);

    renderActivityFeed();

    expect(await screen.findByText(sentence)).toBeInTheDocument();
    expect(screen.queryByText(/Revision:/)).not.toBeInTheDocument();
  });

  it.each([
    ["en", "Waiting change", "Other activity"],
    ["zh-Hans", "待确认的改动", "其他动态"],
    ["zh-Hant", "待確認的改動", "其他動態"],
  ])("waiting changes carry their own label in %s", async (language, label, otherLabel) => {
    await i18n.changeLanguage(language);
    activityMock.mockResolvedValue([
      activity({
        id: 1,
        agent_name: "codex",
        action: "page_revision_card",
        opens: [{ kind: "page", id: "page-tea", title: "Tea" }],
      }),
      activity({ id: 2, agent_name: "codex", action: "page_revision_replaced" }),
    ]);

    renderActivityFeed();

    expect((await screen.findAllByText(label)).length).toBeGreaterThanOrEqual(2);
    expect(screen.queryByText(otherLabel)).not.toBeInTheDocument();
  });

  it("zh-Hans says 活动 where the feed could not be read", async () => {
    await i18n.changeLanguage("zh-Hans");
    activityMock.mockRejectedValue(new Error("activity read failed"));

    renderActivityFeed();

    expect(await screen.findByRole("alert")).toHaveTextContent("无法加载最近活动。");
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent(/^活动$/);
  });
});
