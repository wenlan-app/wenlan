// SPDX-License-Identifier: AGPL-3.0-only
// Wording fix: a teammate's change reads as "a teammate" in Activity, and the
// Chinese words say 活动 and 活動.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../i18n";
import ActivityFeed from "./ActivityFeed";
import type { AgentActivityItem } from "../../lib/tauri";

const activityMock = vi.hoisted(() => vi.fn());
const getActivityMock = vi.hoisted(() => vi.fn());

vi.mock("../../lib/tauri", () => ({
  getActivity: getActivityMock,
  listHeldSkills: vi.fn().mockResolvedValue([]),
  distillReview: vi.fn().mockResolvedValue({ pending: [], orphan_topics: [] }),
  listRefinements: vi.fn().mockResolvedValue({ proposals: [] }),
  listAgentActivity: activityMock,
  listAgents: vi.fn().mockResolvedValue([]),
  listSetAsideMaterial: vi.fn().mockResolvedValue({ groups: [] }),
  releaseSetAsideMaterial: vi.fn().mockResolvedValue({ released: 0 }),
}));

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
  return render(
    <QueryClientProvider client={queryClient}>
      <ActivityFeed onNavigateMemory={vi.fn()} />
    </QueryClientProvider>,
  );
}

describe("ActivityFeed teammate wording", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    activityMock.mockReset();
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

  it("zh-Hans says 活动 where the feed could not be read", async () => {
    await i18n.changeLanguage("zh-Hans");
    activityMock.mockRejectedValue(new Error("activity read failed"));

    renderActivityFeed();

    expect(await screen.findByRole("alert")).toHaveTextContent("无法加载最近活动。");
  });
});
