// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { act, fireEvent, render, screen, within, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../i18n";
import ActivityFeed from "./ActivityFeed";
import { ActivityAsks } from "./activity/ActivityAsks";
import { activityVisitStart, markPageShown, moveActivityVisit, pageLastShown, READS_SEEN } from "../../lib/lastLooked";
import type { AgentActivityItem, AgentConnection, JoinedTeamLibraries } from "../../lib/tauri";
import { ScopeProvider } from "./team/scope";

const activityMock = vi.hoisted(() => vi.fn());
const agentsMock = vi.hoisted(() => vi.fn());
// The Now section mounts inside the feed and reads get_activity. Mock plumbing
// only: no assertion in this file changes.
const getActivityMock = vi.hoisted(() => vi.fn());
const spacesMock = vi.hoisted(() => vi.fn().mockResolvedValue([]));
const deleteSpaceMock = vi.hoisted(() => vi.fn().mockResolvedValue(undefined));
const heldSkillsMock = vi.hoisted(() => vi.fn());
// Your own saves, from the page version list, and one version's text.
const versionsMock = vi.hoisted(() => vi.fn().mockResolvedValue([]));
const versionTextMock = vi.hoisted(() => vi.fn());
// One page's history, for the rows that carry no version.
const revisionsMock = vi.hoisted(() => vi.fn());
const joinedLibraryMock = vi.hoisted(() => vi.fn().mockResolvedValue({ teams: [] }));

vi.mock("../../lib/tauri", () => ({
  agentDisplayName: () => null,
  getActivity: getActivityMock,
  listHeldSkills: heldSkillsMock,
  distillReview: vi.fn().mockResolvedValue({ pending: [], orphan_topics: [] }),
  listRefinements: vi.fn().mockResolvedValue({ proposals: [] }),
  // Like the daemon: asked for changes, or reads, only, it leaves the other side out.
  listAgentActivity: (...args: unknown[]) => Promise.resolve(activityMock(...args)).then((rows) =>
    args[3] && Array.isArray(rows)
      ? rows.filter((row: AgentActivityItem) => (args[3] === "reads") === ["search", "read", "page_read", "skill_read", "personal_rules_read", "held_skill_read"].includes(row.action))
      : rows),
  listAgents: agentsMock,
  listSpaces: spacesMock,
  deleteSpace: deleteSpaceMock,
  listRecentVersionChanges: versionsMock,
  getPageVersion: versionTextMock,
  getPageRevisions: revisionsMock,
  teamJoinedLibrary: joinedLibraryMock,
  listSetAsideMaterial: vi.fn().mockResolvedValue({ groups: [] }),
  releaseSetAsideMaterial: vi.fn().mockResolvedValue({ released: 0 }),
}));

// What ActivityAsks holds, for the one test that puts it above private Activity.
vi.mock("./pages/useLibraryInventory", () => ({ useLibraryInventory: () => ({ pages: [] }) }));
vi.mock("./askAi/WritePages", () => ({ useWritePages: () => null, WritePagesLine: () => null }));
vi.mock("./pages/HomeNightLines", () => ({ HomeNightLines: () => null }));
vi.mock("./sources/LinkedVaultAsk", () => ({ LinkedVaultAsk: () => <p>Vault question</p> }));
vi.mock("./sources/LinkedVaultKept", () => ({ LinkedVaultKept: () => <p>Vault kept</p> }));
vi.mock("./activity/KnowledgeCheck", () => ({ default: (props: { onBack: () => void }) => <button type="button" onClick={props.onBack}>Check back</button> }));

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

function renderActivityFeed(
  onOpenReview?: () => void,
  props: Partial<React.ComponentProps<typeof ActivityFeed>> = {},
  queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } }),
) {
  return {
    ...render(
      <QueryClientProvider client={queryClient}>
        <ActivityFeed onNavigateMemory={vi.fn()} onOpenReview={onOpenReview} {...props} />
      </QueryClientProvider>,
    ),
    queryClient,
  };
}

describe("ActivityFeed i18n", () => {
  beforeEach(async () => {
    vi.clearAllMocks();
    activityMock.mockReset();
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

  it("UX-CLI-5 says which Space a first save made, and undoes it", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([
      activity({ action: "space_made", detail: JSON.stringify({ space: "acme-api", id: "s1", joined: 2 }), timestamp: Date.now() / 1000 }),
    ]);
    spacesMock.mockResolvedValue([{ id: "s1", name: "API" }]);

    renderActivityFeed();

    expect(await screen.findByText("Made the Space acme-api")).toBeInTheDocument();
    expect(screen.getByText("Your 2 earlier saves from there moved in")).toBeInTheDocument();
    spacesMock.mockResolvedValue([]);
    await userEvent.click(await screen.findByRole("button", { name: "Undo" }));
    expect(deleteSpaceMock).toHaveBeenCalledWith("API");
    expect(await screen.findByText("Undone. The saves stay.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it.each([
    ["another Space with its name", "s2", 0],
    ["a Space made more than a week ago", "s1", 8 * 24 * 60 * 60],
  ])("UX-CLI-5 offers no Undo for %s", async (_what, id, age) => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([
      activity({ action: "space_made", detail: JSON.stringify({ space: "acme-api", id: "s1", joined: 2 }), timestamp: Date.now() / 1000 - age }),
    ]);
    spacesMock.mockResolvedValue([{ id, name: "acme-api" }]);

    renderActivityFeed();

    expect(await screen.findByText("Your 2 earlier saves from there moved in")).toBeInTheDocument();
    await waitFor(() => expect(spacesMock).toHaveBeenCalled());
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it("localizes the empty activity state", async () => {
    activityMock.mockResolvedValue([]);

    renderActivityFeed();

    expect(await screen.findByRole("heading", { level: 1, name: "活動" })).toBeInTheDocument();
    expect(
      await screen.findByText("你的 AI 工具與記憶互動時，會出現在這裡。"),
    ).toBeInTheDocument();
  });

  it("UX-ACT-5 asks a team's side for its Spaces only", async () => {
    activityMock.mockResolvedValue([
      activity({ id: 2, agent_name: "codex", action: "page_read" }),
      activity({ id: 1, agent_name: "cursor", action: "page_read" }),
    ]);

    renderActivityFeed(vi.fn(), { spaces: ["alpha", "beta"] });

    await waitFor(() => expect(activityMock).toHaveBeenCalled());
    for (const call of activityMock.mock.calls) expect(call[4]).toEqual(["alpha", "beta"]);
    // The background work is the whole library's.
    expect(screen.queryByTestId("activity-now")).toBeNull();
    // Tools that wrote nothing here, and the whole-library check and review, stay off.
    expect(await screen.findByRole("option", { name: "Codex" })).toBeInTheDocument();
    expect(screen.queryByRole("option", { name: "Claude Code" })).toBeNull();
    expect(screen.queryByRole("button", { name: i18n.t("knowledgeCheck.title") })).toBeNull();
    expect(screen.queryByRole("button", { name: i18n.t("home.reviewPageChanges") })).toBeNull();
  });

  it("says a team's side failed to load, with a retry, rather than no activity", async () => {
    activityMock.mockResolvedValue([]);
    const retry = vi.fn();

    renderActivityFeed(undefined, { spaces: [], spacesRetry: retry });

    expect(await screen.findByText(i18n.t("activityStatus.eventsError"))).toBeInTheDocument();
    expect(screen.queryByText(i18n.t("activity.empty.noActivity"))).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: i18n.t("activityStatus.readAgain") }));
    expect(retry).toHaveBeenCalledTimes(1);
  });

  it("shows a team's side as loading while its team loads, never as no activity", async () => {
    activityMock.mockResolvedValue([]);

    renderActivityFeed(vi.fn(), { spaces: [], spacesLoading: true });

    // Once the (empty) event answer is in, the side still reads as loading.
    await waitFor(() => expect(activityMock).toHaveBeenCalled());
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });
    expect(screen.getByText(i18n.t("activityStatus.eventsLoading"))).toBeInTheDocument();
    expect(screen.queryByText(i18n.t("activity.empty.noActivity"))).toBeNull();
    expect(screen.queryByRole("button", { name: i18n.t("home.reviewPageChanges") })).toBeNull();
  });

  it("UX-ACT-5 never puts a teammate's tool under You, even one this computer lists as connected", async () => {
    const now = Math.floor(Date.now() / 1000);
    agentsMock.mockResolvedValue([agent("claude-code", "Claude Code"), agent("codex@team-zed", "Codex")]);
    activityMock.mockResolvedValue([
      activity({ id: 1, timestamp: now - 10, agent_name: "claude-code", action: "store", memory_titles: ["Mine wrote"] }),
      activity({ id: 2, timestamp: now - 20, agent_name: "codex@team-zed", action: "store", memory_titles: ["Zed's tool wrote"] }),
      activity({ id: 3, timestamp: now - 30, agent_name: "codex@team-me", action: "store", memory_titles: ["My team tool wrote"] }),
      activity({ id: 4, timestamp: now - 40, agent_name: "claude-code@team-zed", action: "store", memory_titles: ["Zed's Claude wrote"] }),
      activity({ id: 5, timestamp: now - 50, agent_name: "codex-mcp-client@team-amy", action: "store", memory_titles: ["Amy's Codex wrote"] }),
      activity({ id: 6, timestamp: now - 60, agent_name: "codex", action: "forget", memory_titles: ["Mine forgot"] }),
      activity({ id: 7, timestamp: now - 70, agent_name: "shared_ai:zed", action: "store", memory_titles: ["Zed's AI wrote"] }),
    ]);
    const teamShares = [{
      kind: "space", target: "Work", folder: "", member_id: "me", member_name: "Me",
      members: [{ id: "me", name: "Me" }],
    }] as unknown as NonNullable<React.ComponentProps<typeof ActivityFeed>["teamShares"]>;

    const { unmount } = renderActivityFeed(undefined, { spaces: ["Work"], teamShares });

    const teammate = (await screen.findByRole("heading", { level: 2, name: i18n.t("activity.byPersonTeammate") })).closest("section")!;
    expect(within(teammate).getByText(/Zed's tool wrote/)).toBeInTheDocument();
    // Its row names it in words, never by the stored name.
    expect(within(teammate).getAllByText(new RegExp(i18n.t("activity.teammateAi")))).toHaveLength(4);
    const you = screen.getByRole("heading", { level: 2, name: i18n.t("activity.byPersonYou") }).closest("section")!;
    expect(within(you).getAllByText(/wrote/).map((node) => node.textContent)).toEqual(["Mine wrote", "My team tool wrote"]);
    // Your own tool through the team reads as the tool, and no stored team name shows anywhere.
    expect(within(you).getAllByText(/Codex/).length).toBeGreaterThan(0);
    expect(document.body.textContent).not.toMatch(/@team/i);

    // In the filter, members' tools are one entry of their own: never yours, never "Claude".
    const who = screen.getByRole("combobox", { name: i18n.t("activityStatus.who") });
    await userEvent.selectOptions(who, i18n.t("activity.teammateAi"));
    expect(screen.getByText(/Zed's tool wrote/)).toBeInTheDocument();
    expect(screen.getByText(/Zed's Claude wrote/)).toBeInTheDocument();
    expect(screen.getByText(/Amy's Codex wrote/)).toBeInTheDocument();
    expect(screen.getByText(/Zed's AI wrote/)).toBeInTheDocument();
    expect(within(who).getAllByRole("option", { name: i18n.t("activity.teammateAi") })).toHaveLength(1);
    expect(screen.queryByText(/Mine wrote|My team tool wrote|Mine forgot/)).toBeNull();
    await userEvent.selectOptions(who, "Codex");
    expect(screen.getByText(/My team tool wrote/)).toBeInTheDocument();
    expect(screen.queryByText(/Amy's Codex wrote|Zed's tool wrote/)).toBeNull();
    // No rows for that pick: the message names the entry, not a stored name.
    await userEvent.selectOptions(who, i18n.t("activity.teammateAi"));
    const forgot = i18n.t("activity.actions.forget");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: i18n.t("activity.filters.action") }), forgot);
    expect(screen.getByText(i18n.t("activity.empty.noActionFrom", {
      action: forgot.toLocaleLowerCase(i18n.language), agent: i18n.t("activity.teammateAi"),
    }))).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/@team|shared_/i);

    // Any side that is not a team's reads a team-ended tool by its own name, as before.
    unmount();
    renderActivityFeed();
    const entry = (title: RegExp) => screen.getByText(title).closest(".flex.gap-3")!.textContent;
    expect(await screen.findByText(/Zed's tool wrote/)).toBeInTheDocument();
    expect(entry(/Zed's tool wrote/)).toContain("Codex");
    expect(entry(/Zed's tool wrote/)).not.toContain(i18n.t("activity.teammateAi"));
  });

  it("UX-ACT-5 groups a team's side by person, named only from that team's own member list", async () => {
    const now = Math.floor(Date.now() / 1000);
    activityMock.mockResolvedValue([
      activity({ id: 1, timestamp: now - 10, agent_name: "shared_person:amy", action: "store", memory_titles: ["Amy wrote"] }),
      activity({ id: 2, timestamp: now - 20, agent_name: "claude-code", action: "store", memory_titles: ["Mine wrote"] }),
      activity({ id: 3, timestamp: now - 30, agent_name: "shared_ai:amy", action: "store", memory_titles: ["Amy's AI wrote"] }),
      activity({ id: 4, timestamp: now - 40, agent_name: "shared_person:zed", action: "store", memory_titles: ["Zed wrote"] }),
      activity({ id: 5, timestamp: now - 50, agent_name: "shared_person:bob", action: "store", memory_titles: ["Bob wrote"] }),
      activity({ id: 6, timestamp: now - 60, agent_name: "citation_backfill", action: "store", memory_titles: ["Job wrote"] }),
      activity({ id: 7, timestamp: now - 70, agent_name: "shared_person:me", action: "store", memory_titles: ["Me in the team wrote"] }),
      // Two people's AI tools read one page a second apart: each keeps the read.
      activity({ id: 8, timestamp: now - 80, agent_name: "claude-code@team-amy", action: "page_read", detail: JSON.stringify({ page_title: "Shared plan" }) }),
      activity({ id: 9, timestamp: now - 81, agent_name: "claude-code@team-zed", action: "page_read", detail: JSON.stringify({ page_title: "Shared plan" }) }),
    ]);
    // Bob is named only by another team, which this side never reads.
    const teamShares = [{
      kind: "space", target: "Work", folder: "", member_id: "me", member_name: "Me",
      members: [{ id: "me", name: "Me" }, { id: "amy", name: "Amy" }],
    }] as unknown as NonNullable<React.ComponentProps<typeof ActivityFeed>["teamShares"]>;

    renderActivityFeed(undefined, { spaces: ["Work"], teamShares });

    const amy = (await screen.findByRole("heading", { level: 2, name: "Amy" })).closest("section")!;
    for (const text of [/Amy wrote/, /Amy's AI wrote/, /Shared plan/]) expect(within(amy).getByText(text)).toBeInTheDocument();
    const you = screen.getByRole("heading", { level: 2, name: i18n.t("activity.byPersonYou") }).closest("section")!;
    expect(within(you).getAllByText(/wrote/).map((node) => node.textContent)).toEqual(["Mine wrote", "Me in the team wrote"]);
    // Everyone this team's list does not name shares one card.
    const teammate = screen.getByRole("heading", { level: 2, name: i18n.t("activity.byPersonTeammate") }).closest("section")!;
    for (const text of [/Zed wrote/, /Bob wrote/, /Shared plan/]) expect(within(teammate).getByText(text)).toBeInTheDocument();
    const other = screen.getByRole("heading", { level: 2, name: i18n.t("activity.byPersonOther") }).closest("section")!;
    expect(within(other).getByText(/Job wrote/)).toBeInTheDocument();
    // Newest first, and no name from outside this team's list.
    expect([...document.querySelectorAll(".mem-activity-person > h2")].map((heading) => heading.textContent))
      .toEqual(["Amy", i18n.t("activity.byPersonYou"), i18n.t("activity.byPersonTeammate"), i18n.t("activity.byPersonOther")]);
  });

  /** A team's side, with that team's library as its server answered. */
  const teamSide = (library: JoinedTeamLibraries["teams"][number]["library"], owner: boolean, props: Partial<React.ComponentProps<typeof ActivityFeed>> = {}) => {
    joinedLibraryMock.mockResolvedValue({ teams: [{ team: { id: "team-1", name: "Harbour crew" }, library }] });
    const team = { key: owner ? "hosted" : "team:team-1", team: { id: "team-1", name: "Harbour crew" }, hosted: owner, owner, host: owner ? null : "http://team", shares: [] };
    render(
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <ScopeProvider value={{ teams: [team], team, setScope: () => {}, teamSpaces: new Set(), inScope: () => false, teamWritable: [] }}>
          <ActivityFeed onNavigateMemory={vi.fn()} spaces={[]} teamShares={[]} {...props} />
        </ScopeProvider>
      </QueryClientProvider>,
    );
  };
  const sent = (id: string, title: string, minutes: number, by: { id: string; name: string; owner: boolean } | null) =>
    ({ id, title, space: null, published_by: by, published_at: new Date(Date.now() - minutes * 60_000).toISOString() });
  const ana = { id: "ana", name: "Ana", owner: true };
  const ben = { id: "ben", name: "Ben", owner: false };
  const library = () => ({ state: "ready" as const, team_pages: [sent("p2", "Ferry times", 9, ben)],
    spaces: [{ space: { id: "s1", name: "Trips", restricted: false }, pages: [sent("p1", "Harbour trip", 5, ana)] }] });

  it.each([[true, "you"], [false, "Ana"]])("UX-ACT-5 lists the pages published to the team, by who published them (its owner: %s)", async (owner, first) => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([]);
    const onOpenTeamPage = vi.fn();
    teamSide(library(), owner, { onOpenTeamPage });

    const card = (await screen.findByRole("heading", { level: 2, name: owner ? i18n.t("activity.byPersonYou") : "Ana" })).closest("section")!;
    expect(within(card).getByText("Published a page in Trips")).toBeInTheDocument();
    expect(within(card).getByText(`by ${first}`)).toBeInTheDocument();
    const theirs = screen.getByRole("heading", { level: 2, name: "Ben" }).closest("section")!;
    expect(within(theirs).getByText("Published a page to the whole team")).toBeInTheDocument();
    expect(within(theirs).getByText("by Ben")).toBeInTheDocument();
    expect(screen.queryByText(i18n.t("activity.empty.noActivity"))).toBeNull();
    // It opens the team's copy, not a page of this library.
    await userEvent.click(within(card).getByRole("button", { name: /Harbour trip/ }));
    expect(onOpenTeamPage).toHaveBeenCalledWith("team-1", "p1");
  });

  it("UX-ACT-5 a member's own published page is theirs, in the card and in its line", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([]);
    teamSide(library(), false, { teamShares: [{ kind: "space", target: "Work", folder: "", member_id: "ben", members: [] }] as unknown as React.ComponentProps<typeof ActivityFeed>["teamShares"] });
    const you = (await screen.findByRole("heading", { level: 2, name: i18n.t("activity.byPersonYou") })).closest("section")!;
    expect(within(you).getByText("Ferry times")).toBeInTheDocument();
    expect(within(you).getByText("by you")).toBeInTheDocument();
    expect(screen.queryByText("by Ben")).toBeNull();
  });

  it("UX-ACT-5 puts published pages among the team's other events, newest first", async () => {
    await i18n.changeLanguage("en");
    const now = Math.floor(Date.now() / 1000);
    activityMock.mockResolvedValue([
      activity({ id: 2, timestamp: now - 60, agent_name: "claude-code", action: "store", memory_titles: ["Newest save"] }),
      activity({ id: 1, timestamp: now - 3000, agent_name: "claude-code", action: "store", memory_titles: ["Oldest save"] }),
    ]);
    teamSide(library(), true);
    const card = (await screen.findByText("Harbour trip")).closest("section.mem-activity-person")!;
    expect(card.textContent).toMatch(/Newest save.*Harbour trip.*Oldest save/);
  });

  it("UX-ACT-5 says the team's server is out of reach, never that there is no activity", async () => {
    await i18n.changeLanguage("en");
    activityMock.mockResolvedValue([]);
    teamSide({ state: "unreachable", reason: "refused" }, false);
    expect(await screen.findByText("Can't reach the team server right now.")).toBeInTheDocument();
    expect(screen.queryByText(i18n.t("activity.empty.noActivity"))).toBeNull();
    joinedLibraryMock.mockResolvedValue({ teams: [{ team: { id: "team-1", name: "Harbour crew" }, library: library() }] });
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Harbour trip")).toBeInTheDocument();
  });

  it("keeps the private side as one list, with no person cards", async () => {
    activityMock.mockResolvedValue([activity({ id: 1, agent_name: "claude-code", action: "store", memory_titles: ["Mine"] })]);

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findByText(/Mine/);
    expect(screen.queryByRole("heading", { level: 2, name: i18n.t("activity.byPersonYou") })).toBeNull();
  });

  it("lays a team's side out as Private: no heading over the list, and the filter asks Who", async () => {
    activityMock.mockResolvedValue([
      activity({ id: 1, agent_name: "shared_person:amy", action: "store", memory_titles: ["Amy wrote"] }),
      activity({ id: 2, agent_name: "claude-code", action: "store", memory_titles: ["Mine wrote"] }),
    ]);

    renderActivityFeed(undefined, { spaces: ["Work"] });

    await screen.findByText(/Mine wrote/);
    expect(screen.queryByRole("heading", { level: 2, name: i18n.t("activityDiscoveries.recent") })).toBeNull();
    expect(screen.getByText(i18n.t("activityStatus.who"))).toBeInTheDocument();
    expect(screen.queryByText(i18n.t("activity.filters.agent"))).toBeNull();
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
      // The daemon's other names for the same: never "API" or "System".
      activity({
        id: 4,
        timestamp: now - 300,
        agent_name: "api",
        action: "page_read",
        detail: JSON.stringify({ page_title: "Script page" }),
      }),
      activity({
        id: 5,
        timestamp: now - 400,
        agent_name: "person",
        action: "page_read",
        detail: JSON.stringify({ page_title: "My page" }),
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
    expect(screen.getAllByText("由 未署名的工具")).toHaveLength(2);
    expect(screen.queryByText("由 API")).toBeNull();
    expect(screen.getByText("由 你")).toBeInTheDocument();
    expect(screen.getByText("剛剛")).toBeInTheDocument();
  });

  it("ux_cli_20_the_list_says_where_it_stops, only when it is full", async () => {
    await i18n.changeLanguage("en");
    const events = (count: number) => Array.from({ length: count }, (_, i) =>
      activity({ id: i + 1, action: "page_read", detail: JSON.stringify({ page_title: `Page ${i}` }) }));
    activityMock.mockResolvedValue(events(99));
    const { unmount } = renderActivityFeed();
    expect(await screen.findByText(/Page 0\b/)).toBeInTheDocument();
    expect(screen.queryByText(/only the newest/)).toBeNull();
    unmount();
    activityMock.mockResolvedValue(events(100));
    renderActivityFeed();
    expect(await screen.findByText("This list covers only the newest 100 events.")).toBeInTheDocument();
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

describe("private Activity", () => {
  const now = Math.floor(Date.now() / 1000);
  const read = (id: number, ago: number, title: string, agent_name = "codex") =>
    activity({ id, timestamp: now - ago, agent_name, action: "page_read", detail: JSON.stringify({ page_title: title }) });
  // A change, which the person's side lists first: it reads `reported on a rule from "title"`.
  const changed = (id: number, ago: number, title: string, agent_name = "codex") =>
    activity({ id, timestamp: now - ago, agent_name, action: "skill_reported", detail: JSON.stringify({ page_title: title }) });
  const readView = async () => userEvent.selectOptions(await screen.findByRole("combobox", { name: "Action" }), "Read");
  const options = (select: HTMLElement) => Array.from(select.querySelectorAll("option")).map((o) => o.textContent);

  beforeEach(async () => {
    vi.clearAllMocks();
    localStorage.clear();
    sessionStorage.clear();
    heldSkillsMock.mockResolvedValue([]);
    revisionsMock.mockResolvedValue({ history: [] });
    versionsMock.mockResolvedValue([]);
    getActivityMock.mockReturnValue(new Promise(() => {}));
    agentsMock.mockResolvedValue([agent("codex", "Codex")]);
    await i18n.changeLanguage("en");
  });

  it("UX-ACT-1 shows what waits, then what is new since the last visit, then earlier, newest first", async () => {
    // A visit in an earlier session saw one event.
    activityMock.mockResolvedValue([changed(1, 200, "Seen")]);
    const before = renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByText(/"Seen"/);
    before.unmount();
    sessionStorage.clear();
    activityMock.mockResolvedValue([changed(3, 10, "Newest"), changed(2, 50, "Also new"), changed(1, 200, "Seen")]);
    const lead = <ActivityAsks waitingTitle="Waiting for you" onOpenPage={vi.fn()} />;

    const { unmount, container } = renderActivityFeed(undefined, { privateActivity: true, lead });

    await screen.findByText(/Newest/);
    const fold = container.querySelector("details")!;
    const inOrder = [
      screen.getByRole("heading", { name: "Waiting for you" }),
      screen.getByText("Vault question"),
      screen.getByText("Vault kept"),
      screen.getByRole("heading", { name: "New since you were last here" }),
      screen.getByText(/Newest/),
      screen.getByText(/Also new/),
      screen.getByRole("heading", { name: "Earlier" }),
      screen.getByText(/"Seen"/),
      fold,
    ];
    inOrder.slice(1).forEach((node, i) =>
      expect(inOrder[i].compareDocumentPosition(node) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy());
    // Only what waits is under "Waiting for you".
    expect(screen.getByText("Vault kept").closest("section")).toBeNull();
    expect(fold).not.toHaveAttribute("open");
    expect(pageLastShown("private", "activity-id")).toBe(3);

    // Back or a refresh shows the same things as new.
    unmount();
    const again = renderActivityFeed(undefined, { privateActivity: true });
    expect(await screen.findByRole("heading", { name: "New since you were last here" })).toBeInTheDocument();

    // The sidebar row asks for the next visit, which has seen all of it.
    again.unmount();
    renderActivityFeed(undefined, { privateActivity: true, newVisit: true });
    expect(await screen.findByRole("heading", { name: "Earlier" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "New since you were last here" })).toBeNull();
  });

  it("starts the visit the row asked for once this is known to be the person's side", async () => {
    // This tab's visit saw one event; the next was seen later in it.
    markPageShown("private", "activity-id", 1);
    moveActivityVisit();
    markPageShown("private", "activity-id", 2);
    activityMock.mockResolvedValue([changed(2, 10, "Later"), changed(1, 50, "Seen")]);
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const feed = (privateActivity: boolean) => (
      <QueryClientProvider client={queryClient}>
        <ActivityFeed onNavigateMemory={vi.fn()} privateActivity={privateActivity} newVisit />
      </QueryClientProvider>
    );

    // Teams still loading, or a team's side: the row's ask moves nothing.
    const { rerender } = render(feed(false));
    await screen.findByText(/"Later"/);
    expect(activityVisitStart()).toBe(1);

    rerender(feed(true));

    expect(await screen.findByRole("heading", { name: "Earlier" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "New since you were last here" })).toBeNull();
    expect(activityVisitStart()).toBe(2);
  });

  it("forgets the seen mark and the visit once a list just read shows the library was reset or swapped", async () => {
    // The mark and this tab's visit are another library's, far ahead of this one.
    markPageShown("private", "activity-id", 100);
    moveActivityVisit();
    let answer!: (items: AgentActivityItem[]) => void;
    activityMock.mockReturnValue(new Promise<AgentActivityItem[]>((resolve) => { answer = resolve; }));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(["agentActivity", "changes", null], [changed(2, 50, "Kept")], { updatedAt: 0 });
    render(<QueryClientProvider client={queryClient}><ActivityFeed onNavigateMemory={vi.fn()} privateActivity /></QueryClientProvider>);

    // A list kept from before says nothing yet.
    await screen.findByText(/"Kept"/);
    expect(pageLastShown("private", "activity-id")).toBe(100);

    await act(async () => answer([changed(3, 10, "Fresh"), changed(2, 50, "Kept")]));

    await waitFor(() => expect(pageLastShown("private", "activity-id")).toBe(3));
    expect(screen.queryByRole("heading", { name: /Earlier|New since/ })).toBeNull();
    expect(activityVisitStart()).toBe(3);
  });

  it.each(["while this tab's list is on its way", "after this tab read its list"] as const)("keeps the mark another tab moves on %s", async (when) => {
    markPageShown("private", "activity-id", 5);
    let answer!: (items: AgentActivityItem[]) => void;
    activityMock.mockReturnValue(new Promise<AgentActivityItem[]>((resolve) => { answer = resolve; }));
    renderActivityFeed(undefined, { privateActivity: true });

    if (when === "while this tab's list is on its way") markPageShown("private", "activity-id", 8);
    await act(async () => answer([changed(5, 10, "Mine", "person"), changed(4, 50, "Tool's")]));
    const who = await screen.findByRole("combobox", { name: "Who" });
    if (when === "after this tab read its list") markPageShown("private", "activity-id", 8);
    // A filter shows the list already held, not one just read.
    await userEvent.selectOptions(who, "Codex");
    await userEvent.selectOptions(who, "Who");

    expect(pageLastShown("private", "activity-id")).toBe(8);
  });

  it("drops this tab's visit start once another tab's reset left the seen mark below it", async () => {
    markPageShown("private", "activity-id", 100);
    moveActivityVisit();
    activityMock.mockResolvedValue([changed(100, 200, "Old")]);
    const { queryClient } = renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByRole("heading", { name: "Earlier" });

    // Another tab read the swapped library: it forgot the mark and wrote its own.
    localStorage.clear();
    markPageShown("private", "activity-id", 3);
    activityMock.mockResolvedValue([changed(4, 10, "Fresh"), changed(3, 50, "Kept")]);
    await act(() => queryClient.invalidateQueries({ queryKey: ["agentActivity"] }));

    await screen.findByText(/"Fresh"/);
    expect(screen.queryByRole("heading", { name: /Earlier|New since/ })).toBeNull();
  });

  it("splits nothing into new and earlier before any visit was recorded", async () => {
    activityMock.mockResolvedValue([changed(1, 10, "Plan")]);

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findByText(/"Plan"/);
    expect(screen.queryByRole("heading", { name: /Earlier|New since/ })).toBeNull();
  });

  const steeping = (state: string, available: boolean) => {
    const route = { lane: "on_device", model: available ? "m" : null, mode: available ? "default" : "unconfigured", available };
    return {
      state, last_activity_at: null, assets: [],
      everyday: { job: "everyday", ...route }, synthesis: { job: "synthesis", ...route },
      refinement: { ready_for_review: 0, not_ready: 0, found_not_applied: 0, groups: [] },
    };
  };

  it.each([
    ["organizing", true, "Running"],
    ["blocked", true, "Blocked"],
    ["up_to_date", true, "Up to date"],
    ["waiting_for_idle", false, "Page updates paused. No AI model is chosen."],
  ] as const)("says on the fold's line how %s steeping is", async (state, model, words) => {
    getActivityMock.mockResolvedValue(steeping(state, model));
    activityMock.mockResolvedValue([]);

    renderActivityFeed(undefined, { privateActivity: true });

    const line = await screen.findByText(words, { selector: "summary *" });
    expect(line.closest("summary")).toHaveTextContent("Steeping and suggestions");
  });

  it("UX-ACT-4 opens the fold for a link, never for a status", async () => {
    getActivityMock.mockResolvedValue(steeping("organizing", true));
    activityMock.mockResolvedValue([]);
    const { queryClient, container, unmount } = renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByText("Running", { selector: "summary *" });
    expect(container.querySelector("details")!.open).toBe(false);

    getActivityMock.mockResolvedValue(steeping("blocked", true));
    await act(() => queryClient.invalidateQueries({ queryKey: ["activity"] }));
    await screen.findByText("Blocked", { selector: "summary *" });
    expect(container.querySelector("details")!.open).toBe(false);
    unmount();

    renderActivityFeed(undefined, { privateActivity: true, openBackground: true });
    expect((await screen.findByText("Steeping and suggestions")).closest("details")!.open).toBe(true);
  });

  it("opens the fold again for another link while Activity is open", async () => {
    activityMock.mockResolvedValue([]);
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const feed = (openBackground?: object) => (
      <QueryClientProvider client={queryClient}><ActivityFeed onNavigateMemory={vi.fn()} privateActivity openBackground={openBackground} /></QueryClientProvider>
    );
    const { rerender, container } = render(feed());
    const fold = () => container.querySelector("details")!;
    await screen.findByText("Steeping and suggestions");

    rerender(feed({}));
    expect(fold().open).toBe(true);

    fold().open = false;
    fireEvent(fold(), new Event("toggle"));
    rerender(feed({}));
    expect(fold().open).toBe(true);

    // Knowledge check stands in the fold's place: the link closes it.
    fireEvent.click(screen.getByRole("button", { name: i18n.t("knowledgeCheck.title") }));
    await screen.findByRole("button", { name: "Check back" });
    rerender(feed({}));
    expect(screen.queryByRole("button", { name: "Check back" })).toBeNull();
    expect(fold().open).toBe(true);
  });

  it("says running on the fold's line and in the section for an import with no AI model", async () => {
    getActivityMock.mockResolvedValue(steeping("organizing", false));
    activityMock.mockResolvedValue([]);

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findByText("Running", { selector: "summary *" });
    expect(screen.getByTestId("activity-now-running")).toBeInTheDocument();
  });

  it("says who did each row and never calls a writer it cannot place You", async () => {
    const writers = ["person", "codex", "daemon", "wenlan-cli", "shared_person:amy", "person:01a10ab0-1111-4222-8333-444455556666", "unknown"];
    activityMock.mockResolvedValue(writers.map((name, i) => changed(i + 1, i + 1, `Page ${i}`, name)));

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findByText(/Page 0/);
    expect(screen.getAllByText(/^by /).map((node) => node.textContent)).toEqual([
      "by you", "by Codex", "by Wenlan", "by Wenlan CLI", "by a teammate", "by a tool with no name", "by a tool with no name",
    ]);
  });

  it("filters by Who in place of Agent, on the private side only", async () => {
    activityMock.mockResolvedValue([changed(1, 10, "Mine", "person"), changed(2, 20, "Tool's"), changed(3, 30, "Worker's", "daemon")]);

    const { unmount } = renderActivityFeed(undefined, { privateActivity: true });

    const who = await screen.findByRole("combobox", { name: "Who" });
    expect(screen.queryByRole("combobox", { name: "Agent" })).toBeNull();
    expect(options(who)).toEqual(["Who", "You", "Codex", "Wenlan"]);
    await userEvent.selectOptions(who, "You");
    expect(screen.getByText(/Mine/)).toBeInTheDocument();
    expect(screen.queryByText(/Tool's|Worker's/)).toBeNull();
    await userEvent.selectOptions(who, "Wenlan");
    expect(screen.getByText(/Worker's/)).toBeInTheDocument();
    expect(screen.queryByText(/Mine|Tool's/)).toBeNull();

    // A team's side keeps today's screen.
    unmount();
    renderActivityFeed();
    expect(await screen.findByRole("combobox", { name: "Agent" })).toBeInTheDocument();
    expect(screen.queryByRole("combobox", { name: "Who" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Earlier" })).toBeNull();
    expect(screen.queryByText("Steeping and suggestions")).toBeNull();
  });

  it("does not count as seen what a filter hides", async () => {
    activityMock.mockResolvedValue([changed(1, 100, "Tool's"), changed(2, 200, "Mine", "person")]);
    const { queryClient } = renderActivityFeed(undefined, { privateActivity: true });
    await userEvent.selectOptions(await screen.findByRole("combobox", { name: "Who" }), "Codex");

    activityMock.mockResolvedValue([changed(3, 10, "Hidden", "person"), changed(4, 50, "Fresh"), changed(1, 100, "Tool's"), changed(2, 200, "Mine", "person")]);
    await act(() => queryClient.invalidateQueries({ queryKey: ["agentActivity"] }));
    await screen.findByText(/"Fresh"/);

    expect(pageLastShown("private", "activity-id")).toBe(2);
  });

  it("UX-ACT-2 offers in Who the writers as the rows read, and shows exactly those rows", async () => {
    agentsMock.mockResolvedValue([agent("codex", "You"), agent("bot-w", "Who"), agent("bot-n", "Wenlan"), agent("bot-a", "Helper"), agent("bot-b", "Helper"), agent("bot-z", "Who (bot-w)"), agent("tool@team-zed", "Tool")]);
    // The stored writer, how its row reads, and the Who option that shows it.
    const writers = [
      ["manual_edit", "by you", "You"],
      ["codex", "by You", "You"],
      ["daemon", "by Wenlan", "Wenlan"],
      ["bot-n", "by Wenlan", "Wenlan (bot-n)"],
      ["bot-w", "by Who", "Who (bot-w) (bot-w)"],
      ["bot-z", "by Who (bot-w)", "Who (bot-w) (bot-z)"],
      ["bot-a", "by Helper", "Helper (bot-a)"],
      ["bot-b:01a10ab0-1111-4222-8333-444455556666", "by Helper", "Helper (bot-b)"],
      // A team ending changes nothing here: the tool reads by its own name.
      ["tool@team-zed", "by Tool", "Tool"],
    ] as const;
    activityMock.mockResolvedValue(writers.map(([name], i) => changed(i + 1, i + 1, `Page ${i}`, name)));

    renderActivityFeed(undefined, { privateActivity: true });

    const who = await screen.findByRole("combobox", { name: "Who" });
    await waitFor(() => expect(options(who)).toEqual(
      ["Who", "You", "Helper (bot-a)", "Helper (bot-b)", "Wenlan (bot-n)", "Who (bot-w) (bot-w)", "Who (bot-w) (bot-z)", "Tool", "Wenlan"]));
    expect(screen.getAllByText(/^by /).map((node) => node.textContent)).toEqual(writers.map(([, row]) => row));
    for (const [, , option] of writers) {
      await userEvent.selectOptions(who, option);
      expect(writers.flatMap((_, i) => (screen.queryByText(new RegExp(`"Page ${i}"`)) ? [i] : [])), option)
        .toEqual(writers.flatMap(([, , other], i) => (other === option ? [i] : [])));
    }
  });

  it("UX-ACT-2 shows a page Wenlan added to under Wenlan as well as under the tool it came from", async () => {
    agentsMock.mockResolvedValue([]);
    activityMock.mockResolvedValue([
      { ...changed(1, 1, "Grown", "codex"), action: "page_grow" },
      changed(2, 2, "Written", "codex"),
    ]);
    renderActivityFeed(undefined, { privateActivity: true });
    const who = await screen.findByRole("combobox", { name: "Who" });
    await waitFor(() => expect(options(who)).toEqual(["Who", "ChatGPT / Codex", "Wenlan"]));
    await userEvent.selectOptions(who, "Wenlan");
    expect(screen.getByText("by Wenlan, from ChatGPT / Codex")).toBeInTheDocument();
    expect(screen.queryByText("by ChatGPT / Codex")).not.toBeInTheDocument();
    await userEvent.selectOptions(who, "ChatGPT / Codex");
    expect(screen.getByText("by Wenlan, from ChatGPT / Codex")).toBeInTheDocument();
    expect(screen.getByText("by ChatGPT / Codex")).toBeInTheDocument();
  });

  it("UX-ACT-2 offers Wenlan for a page it added to when no tool is named", async () => {
    agentsMock.mockResolvedValue([]);
    activityMock.mockResolvedValue([
      { ...changed(1, 1, "Grown", "system"), action: "page_grow" },
      changed(2, 2, "Written", "codex"),
    ]);
    renderActivityFeed(undefined, { privateActivity: true });
    const who = await screen.findByRole("combobox", { name: "Who" });
    await waitFor(() => expect(options(who)).toEqual(["Who", "ChatGPT / Codex", "Wenlan"]));
    await userEvent.selectOptions(who, "Wenlan");
    expect(screen.getByText(/^by Wenlan/)).toBeInTheDocument();
    expect(screen.queryByText("by ChatGPT / Codex")).not.toBeInTheDocument();
  });

  it("records a visit that showed nothing, so what comes later is new", async () => {
    activityMock.mockResolvedValue([]);
    const { unmount } = renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByText("Your AI tools will appear here as they interact with your memory.");
    unmount();
    sessionStorage.clear();

    activityMock.mockResolvedValue([changed(1, 10, "Later")]);
    renderActivityFeed(undefined, { privateActivity: true });

    expect(await screen.findByRole("heading", { name: "New since you were last here" })).toBeInTheDocument();
  });

  it("keeps a read from before the last visit apart from the same read after it", async () => {
    markPageShown("private", READS_SEEN, 1);
    activityMock.mockResolvedValue([read(2, 10, "Plan"), read(1, 50, "Plan")]);

    renderActivityFeed(undefined, { privateActivity: true });
    await readView();

    await screen.findByRole("heading", { name: "New since you were last here" });
    expect(screen.getByRole("heading", { name: "Earlier" })).toBeInTheDocument();
    expect(screen.getAllByText(/“Plan”/)).toHaveLength(2);
  });

  it("keeps apart the reads of two tools that share a display name", async () => {
    agentsMock.mockResolvedValue([agent("bot-a", "Helper"), agent("bot-b", "Helper")]);
    activityMock.mockResolvedValue([read(1, 10, "Plan", "bot-a"), read(2, 20, "Plan", "bot-b")]);

    renderActivityFeed(undefined, { privateActivity: true });
    await readView();

    await screen.findAllByText("by Helper");
    expect(screen.getAllByText("by Helper")).toHaveLength(2);
  });

  it("folds only the reads that share a Who entry", async () => {
    // One tool's two spellings, which read differently and so have an entry each.
    activityMock.mockResolvedValue([read(1, 10, "Plan"), read(2, 20, "Plan", "codex-mcp-client")]);

    renderActivityFeed(undefined, { privateActivity: true });
    await readView();

    await screen.findByText("by Codex");
    expect(screen.getByText("by Codex MCP Client")).toBeInTheDocument();
  });

  it("decides what is new by the event id alone, whatever the clock says", async () => {
    activityMock.mockResolvedValue([changed(1, 10, "Seen")]);
    const { unmount } = renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByText(/"Seen"/);
    unmount();
    sessionStorage.clear();

    // Written later, with an older timestamp.
    activityMock.mockResolvedValue([changed(1, 10, "Seen"), changed(2, 500, "Late")]);
    renderActivityFeed(undefined, { privateActivity: true });

    const fresh = (await screen.findByRole("heading", { name: "New since you were last here" })).closest("section")!;
    expect(within(fresh).getByText(/"Late"/)).toBeInTheDocument();
    expect(within(fresh).queryByText(/"Seen"/)).toBeNull();
  });

  it("asks for changes only on the person's side, so reads never push a change out", async () => {
    const reads = Array.from({ length: 100 }, (_, i) => read(i + 2, i + 1, `Read ${i}`));
    activityMock.mockResolvedValue([...reads, changed(1, 500, "Plan")]);

    const { unmount } = renderActivityFeed(undefined, { privateActivity: true });

    expect(await screen.findByText(/"Plan"/)).toBeInTheDocument();
    expect(activityMock).toHaveBeenCalledWith(100, undefined, undefined, "changes", undefined);
    expect(screen.queryByText(/“Read 0”/)).toBeNull();

    // A team's side asks as before, with no flag.
    unmount();
    activityMock.mockClear();
    renderActivityFeed();
    await screen.findByText(/“Read 0”/);
    expect(activityMock.mock.calls.every((call) => call[3] === undefined)).toBe(true);
  });

  it("lists what tools read under Action's Read entry, and only that", async () => {
    activityMock.mockResolvedValue([read(3, 10, "Notes"), changed(2, 20, "Plan"), read(1, 30, "Notes", "claude-code")]);

    renderActivityFeed(undefined, { privateActivity: true });

    const action = await screen.findByRole("combobox", { name: "Action" });
    expect(options(action)).toEqual(["Action", "Rules reported", "Read"]);
    expect(screen.queryByText(/“Notes”/)).toBeNull();
    await readView();
    expect(screen.getAllByText(/“Notes”/)).toHaveLength(2);
    expect(screen.queryByText(/"Plan"/)).toBeNull();
  });

  it("offers and fills Read when the newest 100 events hold no read", async () => {
    const changes = Array.from({ length: 100 }, (_, i) => changed(i + 2, i + 1, `Change ${i}`));
    activityMock.mockImplementation(async (...args: unknown[]) =>
      args[3] === "reads" ? [read(1, 500, "Notes")] : changes);

    renderActivityFeed(undefined, { privateActivity: true });

    const action = await screen.findByRole("combobox", { name: "Action" });
    await waitFor(() => expect(options(action)).toContain("Read"));
    await readView();
    expect(await screen.findByText(/“Notes”/)).toBeInTheDocument();
    expect(activityMock).toHaveBeenCalledWith(100, undefined, undefined, "reads", undefined);
  });

  it("does not count reads as seen while only changes are on screen", async () => {
    markPageShown("private", "activity-id", 0);
    markPageShown("private", READS_SEEN, 0);
    activityMock.mockResolvedValue([read(3, 10, "Notes"), changed(2, 20, "Plan"), read(1, 30, "Draft")]);
    const { unmount } = renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByText(/"Plan"/);
    await waitFor(() => expect(pageLastShown("private", "activity-id")).toBe(2));
    expect(pageLastShown("private", READS_SEEN)).toBe(0);
    unmount();

    // The next visit has seen the change, and none of the reads.
    renderActivityFeed(undefined, { privateActivity: true, newVisit: true });
    await readView();
    const fresh = (await screen.findByRole("heading", { name: "New since you were last here" })).closest("section")!;
    expect(within(fresh).getByText(/“Notes”/)).toBeInTheDocument();
    expect(within(fresh).getByText(/“Draft”/)).toBeInTheDocument();
  });

  it("does not count changes as seen while only reads are on screen", async () => {
    activityMock.mockResolvedValue([read(2, 10, "Notes"), changed(1, 20, "Plan")]);
    const { queryClient, unmount } = renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByText(/"Plan"/);
    await readView();
    await screen.findByText(/“Notes”/);

    // A change and a read arrive while reads are on screen.
    activityMock.mockResolvedValue([read(4, 5, "Later"), changed(3, 8, "New plan"), read(2, 10, "Notes"), changed(1, 20, "Plan")]);
    await act(() => queryClient.invalidateQueries({ queryKey: ["agentActivity"] }));
    await screen.findByText(/“Later”/);
    await waitFor(() => expect(pageLastShown("private", READS_SEEN)).toBe(4));
    expect(pageLastShown("private", "activity-id")).toBe(1);
    unmount();

    renderActivityFeed(undefined, { privateActivity: true, newVisit: true });
    const fresh = (await screen.findByRole("heading", { name: "New since you were last here" })).closest("section")!;
    expect(within(fresh).getByText(/"New plan"/)).toBeInTheDocument();
    expect(within(fresh).queryByText(/"Plan"/)).toBeNull();
  });

  it("does not count as seen a change that your own saves pushed off the list", async () => {
    activityMock.mockResolvedValue([changed(1, 500, "Plan")]);
    versionsMock.mockResolvedValue(Array.from({ length: 100 }, (_, i) => save(`p${i}`, 2, i + 1)));

    renderActivityFeed(undefined, { privateActivity: true });

    await waitFor(() => expect(pageLastShown("private", "activity-saves")).toBeDefined());
    expect(screen.queryByText(/"Plan"/)).toBeNull();
    expect(pageLastShown("private", "activity-id")).toBe(0);
  });

  it("says so when what tools read could not be read, and keeps the changes", async () => {
    activityMock.mockImplementation(async (...args: unknown[]) => {
      if (args[3] === "reads") throw new Error("reads failed");
      return [changed(1, 10, "Plan")];
    });

    renderActivityFeed(undefined, { privateActivity: true });

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load recent activity.");
    expect(screen.getByText(/"Plan"/)).toBeInTheDocument();
  });

  it("splits no reads into new and earlier before reads were ever on screen", async () => {
    activityMock.mockResolvedValue([read(2, 10, "Notes"), read(1, 50, "Draft")]);

    renderActivityFeed(undefined, { privateActivity: true });
    await readView();

    await screen.findByText(/“Notes”/);
    expect(screen.queryByRole("heading", { name: /Earlier|New since/ })).toBeNull();
  });

  it("reads a team row as before: the word says who, and one display name folds reads", async () => {
    agentsMock.mockResolvedValue([agent("person", null), agent("bot-a", "Helper"), agent("bot-b", "Helper")]);
    activityMock.mockResolvedValue([read(1, 10, "A", "person"), read(2, 20, "Plan", "bot-a"), read(3, 30, "Plan", "bot-b")]);

    renderActivityFeed();

    await screen.findAllByText("by Helper");
    expect(screen.getAllByText(/^by /).map((node) => node.textContent)).toEqual(["by you", "by Helper"]);
  });

  const save = (page_id: string, version: number, ago: number, edited_by = "manual_edit") =>
    ({ page_id, title: `Page ${page_id}`, version, at: now - ago, edited_by });
  const change = (id: number, ago: number, agent_name: string, page = "p1") => activity({
    id, timestamp: now - ago, agent_name, action: "page_update",
    opens: [{ kind: "page", id: page, title: `Page ${page}` }],
  });
  const writers = () => screen.getAllByText(/^by /).map((node) => node.textContent);

  it("shows your own saves as rows by you, after a later AI edit of the page too", async () => {
    activityMock.mockResolvedValue([change(1, 10, "codex")]);
    // A page's first version, when you created it, is stored as `person_create`.
    versionsMock.mockResolvedValue([save("p1", 2, 100), save("p1", 1, 200, "person_create")]);

    renderActivityFeed(undefined, { privateActivity: true });

    expect(await screen.findAllByText("by you")).toHaveLength(2);
    // The AI tool's later edit is an event, and hides neither save.
    expect(writers()).toEqual(["by Codex", "by you", "by you"]);
    expect(versionsMock).toHaveBeenCalledWith(100);
  });

  it("shows a page you published from a draft as one you created", async () => {
    versionsMock.mockResolvedValue([save("p1", 2, 100, "publish")]);

    renderActivityFeed(undefined, { privateActivity: true });

    expect(await screen.findAllByText("by you")).toHaveLength(1);
    expect(screen.getByText(/created a new page/i)).toBeInTheDocument();
  });

  it("shows one row for a save and its event, and never hides an unnamed edit or another writer's event", async () => {
    activityMock.mockResolvedValue([change(4, 9, "codex"), change(3, 10, "person"), change(2, 30, "unknown", "p3"), change(1, 500, "person")]);
    versionsMock.mockResolvedValue([save("p1", 2, 12), save("p3", 1, 30, "person_create")]);

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findAllByRole("button", { name: "See what changed" });
    // Only your event within a minute of the save is that save.
    expect(writers()).toEqual(["by Codex", "by you", "by a tool with no name", "by you", "by you"]);
    expect(screen.getAllByRole("button", { name: "See what changed" })).toHaveLength(1);
  });

  it("shows a page you created once: its nameless create event is the first save, however far apart", async () => {
    const created = (id: number, ago: number, agent_name: string, page: string) =>
      ({ ...change(id, ago, agent_name, page), action: "page_create" });
    // p1's first version is your creation, p2's is not, and p3 has no save listed.
    activityMock.mockResolvedValue([
      created(4, 10, "codex", "p1"), created(3, 20, "unknown", "p2"),
      created(2, 30, "unknown", "p3"), created(1, 900, "unknown", "p1"),
    ]);
    versionsMock.mockResolvedValue([save("p1", 1, 100, "person_create"), save("p2", 1, 200, "fs_edit")]);

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findAllByText("by you");
    expect(writers()).toEqual(["by Codex", "by a tool with no name", "by a tool with no name", "by you", "by you"]);
  });

  it("counts as seen an event your own save stood for, so it is not new once the save is gone", async () => {
    const created = { ...change(2, 100, "unknown", "p1"), action: "page_create" };
    activityMock.mockResolvedValue([created, changed(1, 500, "Plan")]);
    versionsMock.mockResolvedValue([save("p1", 1, 100, "person_create")]);
    const { unmount } = renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByText("by you");
    await waitFor(() => expect(pageLastShown("private", "activity-id")).toBe(2));
    unmount();

    // The page was archived: its save is no longer listed, and its event shows.
    versionsMock.mockResolvedValue([]);
    renderActivityFeed(undefined, { privateActivity: true, newVisit: true });
    expect(await screen.findByRole("heading", { name: "Earlier" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "New since you were last here" })).toBeNull();
  });

  it("lists the changes from the full list, less its reads, when changes alone could not be read", async () => {
    activityMock.mockImplementation(async (...args: unknown[]) => {
      if (args[3] === "changes") throw new Error("changes failed");
      return [read(2, 10, "Notes"), changed(1, 20, "Plan")];
    });

    renderActivityFeed(undefined, { privateActivity: true });

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load recent activity.");
    expect(await screen.findByText(/"Plan"/)).toBeInTheDocument();
    expect(screen.queryByText(/“Notes”/)).toBeNull();
  });

  it("lists the newer changes from the full list when a refresh of changes alone fails", async () => {
    let fail = false;
    activityMock.mockImplementation(async (...args: unknown[]) => {
      if (args[3] === "changes") { if (fail) throw new Error("changes failed"); return []; }
      return fail ? [read(2, 10, "Notes"), changed(1, 20, "Plan")] : [];
    });

    const { queryClient } = renderActivityFeed(undefined, { privateActivity: true });
    await waitFor(() => expect(activityMock).toHaveBeenCalledWith(100, undefined, undefined, "changes", undefined));
    fail = true;
    await act(() => queryClient.refetchQueries({ queryKey: ["agentActivity"] }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load recent activity.");
    expect(await screen.findByText(/"Plan"/)).toBeInTheDocument();
  });

  it("merges saves with events by time, newest first, and keeps the newest 100", async () => {
    activityMock.mockResolvedValue(Array.from({ length: 100 }, (_, i) =>
      activity({ id: 100 - i, timestamp: now - 10 - i, action: "store" })));
    versionsMock.mockResolvedValue([save("p1", 2, 5), save("p2", 2, 1000)]);

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findByText("by you");
    expect(writers()).toHaveLength(100);
    expect(writers()[0]).toBe("by you");
    expect(screen.queryByText("Page p2")).toBeNull();
    expect(screen.getByText("This list covers only the newest 100 events.")).toBeInTheDocument();
  });

  const edit = (version: number, ago: number, agent = "codex") =>
    ({ kind: "ai_edit", at: now - ago, version, edited_by: "agent_refresh", agent });
  const yourEdit = (version: number, ago: number) => ({ kind: "person_edit", at: now - ago, version, edited_by: "manual_edit" });
  const growth = (version: number, ago: number) => ({ kind: "ai_edit", at: now - ago, version, edited_by: "page_growth" });
  // The link sits beside the row's page tag.
  const linkOf = (title: string) =>
    within(screen.getByText(title).parentElement!.parentElement!).queryByRole("button", { name: "See what changed" });

  it("shows See what changed on updated and grown pages and your own saves, never on a created page", async () => {
    activityMock.mockResolvedValue([
      change(3, 10, "codex", "p1"),
      { ...change(2, 20, "cursor", "p2"), action: "page_grow" },
      { ...change(1, 30, "codex", "p3"), action: "page_create" },
    ]);
    versionsMock.mockResolvedValue([save("p4", 2, 40), save("p5", 1, 50, "person_create")]);
    revisionsMock.mockImplementation(async (page: string) => ({ history: [page === "p2" ? growth(2, 35) : edit(2, 35)] }));

    renderActivityFeed(undefined, { privateActivity: true });

    await waitFor(() => expect(screen.getAllByRole("button", { name: "See what changed" })).toHaveLength(3));
    expect(["p1", "p2", "p3", "p4", "p5"].map((page) => !!linkOf(`Page ${page}`)))
      .toEqual([true, true, false, true, false]);
    // A created page and a save need no history.
    expect(revisionsMock.mock.calls).toEqual([["p1"], ["p2"]]);
    // Wenlan wrote the growth; the tool only saved what started it.
    // Rows newest first: p1 by the tool, p2 grown by Wenlan from its memory, p3.
    expect(screen.getAllByText(/^by /).map((node) => node.textContent))
      .toEqual(["by Codex", "by Wenlan, from Cursor", "by Codex", "by you", "by you"]);
  });

  it("See what changed on a save compares the version it carries with the one before", async () => {
    activityMock.mockResolvedValue([]);
    // A brought-in file's part label is not part of the name shown.
    versionsMock.mockResolvedValue([{ ...save("p1", 3, 10), title: "Page p1 (section_h1)" }]);
    versionTextMock.mockImplementation(async (_page: string, version: number) => (version === 3 ? "kept new" : "kept old"));

    renderActivityFeed(undefined, { privateActivity: true });

    await userEvent.click(await screen.findByRole("button", { name: "See what changed" }));
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByTestId("history-change-text");
    // Opened away from the page, it names the page as the row does.
    expect(within(dialog).getByText(/^Page p1 · /)).toBeInTheDocument();
    expect(dialog).not.toHaveTextContent("section_h1");
    expect(dialog.querySelector("del")).toHaveTextContent("old");
    expect(dialog.querySelector("ins")).toHaveTextContent("new");
    expect(versionTextMock.mock.calls).toEqual([["p1", 2], ["p1", 3]]);
    expect(revisionsMock).not.toHaveBeenCalled();
  });

  it("See what changed on an event opens the newest change at or before its time", async () => {
    activityMock.mockResolvedValue([change(1, 100, "codex")]);
    revisionsMock.mockResolvedValue({ history: [
      edit(4, 5),
      { kind: "source_update", at: now - 100, version: 3, source: { page_id: "p9", version: 2 } },
      edit(3, 101),
      edit(2, 170),
    ] });
    versionTextMock.mockImplementation(async (_page: string, version: number) => `text ${version}`);

    renderActivityFeed(undefined, { privateActivity: true });

    await userEvent.click(await screen.findByRole("button", { name: "See what changed" }));
    await within(await screen.findByRole("dialog")).findByTestId("history-change-text");
    expect(versionTextMock.mock.calls).toEqual([["p1", 2], ["p1", 3]]);
  });

  it("shows no See what changed on an event whose change is not certain", async () => {
    const histories: Record<string, unknown[]> = {
      control: [edit(2, 101)],
      spelled: [edit(2, 101, "Codex")],
      later: [edit(2, 50)],
      stale: [edit(2, 161)],
      born: [edit(1, 101)],
      yours: [yourEdit(2, 101), edit(1, 110)],
      another: [edit(2, 101, "claude-code")],
      together: [edit(3, 101), edit(2, 101)],
      twice: [edit(3, 101), edit(2, 130)],
      updated: [growth(2, 101)],
      grown: [edit(2, 101)],
      unnamed: [edit(2, 101, "unknown")],
    };
    const pages = [...Object.keys(histories), "unread"];
    activityMock.mockResolvedValue(pages.map((page, i) => ({
      ...change(20 - i, 100, page === "unnamed" ? "unknown" : "codex", page),
      ...(page === "grown" ? { action: "page_grow" } : {}),
    })));
    revisionsMock.mockImplementation(async (page: string) => {
      if (page === "unread") throw new Error("history read failed");
      return { history: histories[page] };
    });

    const { queryClient } = renderActivityFeed(undefined, { privateActivity: true });

    await screen.findAllByRole("button", { name: "See what changed" });
    await waitFor(() => expect(queryClient.isFetching({ queryKey: ["page-revisions"] })).toBe(0));
    expect(pages.filter((page) => linkOf(`Page ${page}`))).toEqual(["control", "spelled"]);
  });

  it("See what changed on an event never opens another writer's edit of the same second", async () => {
    activityMock.mockResolvedValue([change(1, 100, "codex")]);
    revisionsMock.mockResolvedValue({ history: [edit(3, 101, "claude-code"), edit(2, 101)] });
    versionTextMock.mockImplementation(async (_page: string, version: number) => `text ${version}`);

    renderActivityFeed(undefined, { privateActivity: true });

    await userEvent.click(await screen.findByRole("button", { name: "See what changed" }));
    await within(await screen.findByRole("dialog")).findByTestId("history-change-text");
    expect(versionTextMock.mock.calls).toEqual([["p1", 1], ["p1", 2]]);
  });

  // Stops the clock at `now`, so "over 2 s after the event" is exact.
  const stopClock = () => {
    const clock = vi.spyOn(Date, "now").mockReturnValue(now * 1000);
    onTestFinished(() => clock.mockRestore());
    return clock;
  };

  it("does not take an event's change from an answer within 2 s of it, and reads once more", async () => {
    const clock = stopClock();
    activityMock.mockResolvedValue([change(1, 1.9, "codex")]);
    let answer!: (history: { history: unknown[] }) => void;
    revisionsMock.mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    versionTextMock.mockImplementation(async (_page: string, version: number) => `text ${version}`);
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    // Answered in the very millisecond the row appears.
    queryClient.setQueryData(["page-revisions", "p1"], { history: [edit(2, 30)] });

    renderActivityFeed(undefined, { privateActivity: true }, queryClient);

    await screen.findByText("Page p1");
    expect(screen.queryByRole("button", { name: "See what changed" })).toBeNull();
    expect(revisionsMock).not.toHaveBeenCalled();
    // The feed's next refresh finds it old enough.
    clock.mockReturnValue((now + 1) * 1000);
    await act(() => queryClient.invalidateQueries({ queryKey: ["agentActivity"] }));
    await waitFor(() => expect(revisionsMock).toHaveBeenCalledTimes(1));
    await act(async () => answer({ history: [edit(3, 2), edit(2, 100)] }));
    await userEvent.click(await screen.findByRole("button", { name: "See what changed" }));
    await within(await screen.findByRole("dialog")).findByTestId("history-change-text");
    expect(versionTextMock.mock.calls).toEqual([["p1", 2], ["p1", 3]]);
  });

  it("does not take an event's change from a read still out when the event happened", async () => {
    const clock = stopClock();
    activityMock.mockResolvedValue([change(1, 130, "codex")]);
    const answers: ((read: { history: unknown[] }) => void)[] = [];
    revisionsMock.mockImplementation(() => new Promise((resolve) => { answers.push(resolve); }));
    const { queryClient } = renderActivityFeed(undefined, { privateActivity: true });
    await waitFor(() => expect(answers).toHaveLength(1));

    // The page changes again while that read is still out.
    activityMock.mockResolvedValue([change(2, 1.5, "codex"), change(1, 130, "codex")]);
    await act(() => queryClient.invalidateQueries({ queryKey: ["agentActivity"] }));
    await waitFor(() => expect(screen.getAllByText("Page p1")).toHaveLength(2));
    await act(async () => answers[0]({ history: [edit(2, 130)] }));

    // Only the first change's row may take it: it cannot list the second.
    await waitFor(() => expect(screen.getAllByRole("button", { name: "See what changed" })).toHaveLength(1));
    clock.mockReturnValue((now + 1) * 1000);
    await act(() => queryClient.invalidateQueries({ queryKey: ["agentActivity"] }));
    await waitFor(() => expect(answers).toHaveLength(2));
    await act(async () => answers[1]({ history: [edit(3, 2), edit(2, 130)] }));
    await waitFor(() => expect(screen.getAllByRole("button", { name: "See what changed" })).toHaveLength(2));
    expect(answers).toHaveLength(2);
  });

  it("reads no history again on a return visit with a fresh answer", async () => {
    activityMock.mockResolvedValue([change(1, 100, "codex")]);
    revisionsMock.mockResolvedValue({ history: [edit(2, 101)] });
    const first = renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByRole("button", { name: "See what changed" });
    first.unmount();

    renderActivityFeed(undefined, { privateActivity: true }, first.queryClient);

    await screen.findByRole("button", { name: "See what changed" });
    expect(revisionsMock).toHaveBeenCalledTimes(1);
  });

  it("shows no See what changed on two rows that could be after the same change", async () => {
    const grown = (id: number, writer: string) => ({ ...change(id, 100, writer, "p3"), action: "page_grow" });
    activityMock.mockResolvedValue([
      change(5, 100, "codex", "p2"), change(4, 100, "codex"), change(3, 130, "codex"),
      grown(2, "codex"), grown(1, "claude-code"),
    ]);
    revisionsMock.mockImplementation(async (page: string) => ({ history: [page === "p3" ? growth(2, 101) : edit(2, 131)] }));

    const { queryClient } = renderActivityFeed(undefined, { privateActivity: true });

    await screen.findAllByRole("button", { name: "See what changed" });
    await waitFor(() => expect(queryClient.isFetching({ queryKey: ["page-revisions"] })).toBe(0));
    expect(screen.getAllByRole("button", { name: "See what changed" })).toHaveLength(1);
    expect(linkOf("Page p2")).not.toBeNull();
  });

  it("does not keep reading history for an event dated ahead", async () => {
    activityMock.mockResolvedValue([change(1, -30 * 86_400, "codex")]);
    revisionsMock.mockResolvedValue({ history: [edit(2, 101)] });

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findByText("Page p1");
    await act(() => new Promise<void>((resolve) => { setTimeout(resolve, 100); }));
    expect(revisionsMock).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", { name: "See what changed" })).toBeNull();
  });

  it("reads a page's history once for two of its rows", async () => {
    activityMock.mockResolvedValue([change(2, 20, "codex"), change(1, 100, "codex")]);
    revisionsMock.mockResolvedValue({ history: [edit(3, 21), edit(2, 101)] });

    renderActivityFeed(undefined, { privateActivity: true });

    await waitFor(() => expect(screen.getAllByRole("button", { name: "See what changed" })).toHaveLength(2));
    expect(revisionsMock.mock.calls).toEqual([["p1"]]);
  });

  it("UX-ACT-3 See what changed on a run of saves compares from before its first save to its last", async () => {
    activityMock.mockResolvedValue([]);
    versionsMock.mockResolvedValue([{ ...save("p1", 5, 10), first_version: 3 }]);
    versionTextMock.mockImplementation(async (_page: string, version: number) => (version === 5 ? "kept new" : "kept old"));

    renderActivityFeed(undefined, { privateActivity: true });

    await userEvent.click(await screen.findByRole("button", { name: "See what changed" }));
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByTestId("history-change-text");
    expect(versionTextMock.mock.calls).toEqual([["p1", 2], ["p1", 5]]);
  });

  it("never lets a save stand for growth, even when it is the closest event", async () => {
    activityMock.mockResolvedValue([
      activity({ id: 3, timestamp: now - 100, agent_name: "person", action: "page_grow", opens: [{ kind: "page", id: "p1", title: "Page p1" }] }),
    ]);
    versionsMock.mockResolvedValue([save("p1", 2, 101)]);

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findByRole("button", { name: "See what changed" });
    expect(screen.getByText("Grew a page")).toBeInTheDocument();
  });

  it("lets a run of saves stand for your edits of its page across the run", async () => {
    activityMock.mockResolvedValue([
      change(1, 10, "person"), change(2, 210, "person"), change(3, 700, "person"), change(4, 300, "codex"),
      // Archiving the page is no save: it keeps its row.
      { ...change(5, 100, "person"), action: "page_archive" },
    ]);
    versionsMock.mockResolvedValue([{ ...save("p1", 5, 10), first_version: 3, first_at: now - 250 }]);

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findByRole("button", { name: "See what changed" });
    // The run's row, an edit from before the run, and the tool's edit.
    expect(writers()).toEqual(["by you", "by you", "by Codex", "by you"]);
  });

  it("counts a save as new until it was shown on an earlier visit, by page and version", async () => {
    activityMock.mockResolvedValue([read(1, 200, "Seen")]);
    versionsMock.mockResolvedValue([save("p1", 2, 100)]);
    const before = renderActivityFeed(undefined, { privateActivity: true });
    await waitFor(() => expect(pageLastShown("private", "p1:2")).toBeDefined());
    before.unmount();

    // Saved since, in the same second as the one shown.
    versionsMock.mockResolvedValue([save("p1", 3, 100), save("p1", 2, 100)]);
    const next = renderActivityFeed(undefined, { privateActivity: true, newVisit: true });
    const fresh = (await screen.findByRole("heading", { name: "New since you were last here" })).closest("section")!;
    expect(within(fresh).getAllByText("by you")).toHaveLength(1);
    await waitFor(() => expect(pageLastShown("private", "p1:3")).toBeDefined());
    next.unmount();

    // Back or a refresh shows it as new still; the next visit does not.
    const again = renderActivityFeed(undefined, { privateActivity: true });
    expect(await screen.findByRole("heading", { name: "New since you were last here" })).toBeInTheDocument();
    again.unmount();
    renderActivityFeed(undefined, { privateActivity: true, newVisit: true });
    expect(await screen.findByRole("heading", { name: "Earlier" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "New since you were last here" })).toBeNull();
  });

  it("does not call every save new the first time saves are listed", async () => {
    markPageShown("private", "activity-id", 1);
    activityMock.mockResolvedValue([read(1, 200, "Seen")]);
    versionsMock.mockResolvedValue([save("p1", 2, 100)]);

    renderActivityFeed(undefined, { privateActivity: true });

    await waitFor(() => expect(pageLastShown("private", "p1:2")).toBeDefined());
    expect(screen.getByRole("heading", { name: "Earlier" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "New since you were last here" })).toBeNull();
  });

  it("lets a save stand for one event at most, the closest in time on its page", async () => {
    // Your growth of the page, then your own edit half a minute before it was logged.
    activityMock.mockResolvedValue([
      activity({ id: 2, timestamp: now - 70, agent_name: "person", action: "page_grow", opens: [{ kind: "page", id: "p1", title: "Page p1" }] }),
      change(1, 100, "person"),
    ]);
    versionsMock.mockResolvedValue([save("p1", 2, 101)]);

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findByRole("button", { name: "See what changed" });
    expect(screen.getByText("Grew a page")).toBeInTheDocument();

    expect(screen.getAllByText("Updated a page")).toHaveLength(1);
  });

  it("marks a save seen when it arrives while Who shows You", async () => {
    activityMock.mockResolvedValue([read(1, 100, "Tool's")]);
    versionsMock.mockResolvedValue([save("p1", 2, 50)]);
    const { queryClient } = renderActivityFeed(undefined, { privateActivity: true });
    await userEvent.selectOptions(await screen.findByRole("combobox", { name: "Who" }), "You");

    versionsMock.mockResolvedValue([save("p1", 3, 10), save("p1", 2, 50)]);
    await act(() => queryClient.invalidateQueries({ queryKey: ["recentPageVersions"] }));
    await waitFor(() => expect(writers()).toEqual(["by you", "by you"]));

    await waitFor(() => expect(pageLastShown("private", "p1:3")).toBeDefined());
  });

  it("marks the saves it shows as seen when the events could not be read", async () => {
    activityMock.mockRejectedValue(new Error("activity read failed"));
    versionsMock.mockResolvedValue([save("p1", 2, 100)]);

    renderActivityFeed(undefined, { privateActivity: true });

    await screen.findByText("by you");
    await waitFor(() => expect(pageLastShown("private", "p1:2")).toBeDefined());
  });

  it("says so when the saves could not be read, and reads them again", async () => {
    activityMock.mockResolvedValue([]);
    versionsMock.mockRejectedValueOnce(new Error("versions read failed")).mockResolvedValue([save("p1", 2, 100)]);

    renderActivityFeed(undefined, { privateActivity: true });

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load recent activity.");
    expect(screen.queryByText("Your AI tools will appear here as they interact with your memory.")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Read again" }));
    expect(await screen.findByText("by you")).toBeInTheDocument();
  });

  it("reads your saves again when you come back to Activity", async () => {
    activityMock.mockResolvedValue([]);
    versionsMock.mockResolvedValue([save("p1", 2, 100)]);
    const { queryClient, unmount } = renderActivityFeed(undefined, { privateActivity: true });
    await screen.findByText("Page p1");
    unmount();

    // Since then p1 was archived and p2 created.
    versionsMock.mockResolvedValue([save("p2", 1, 5, "person_create")]);
    render(
      <QueryClientProvider client={queryClient}>
        <ActivityFeed onNavigateMemory={vi.fn()} privateActivity />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("Page p2")).toBeInTheDocument();
    expect(screen.queryByText("Page p1")).toBeNull();
  });

  it("waits for the reread on a return visit before showing or marking cached saves", async () => {
    activityMock.mockResolvedValue([]);
    let answer!: (saves: ReturnType<typeof save>[]) => void;
    versionsMock.mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    // The list as the last visit left it; p1 has been archived since.
    queryClient.setQueryData(["recentPageVersions"], [save("p1", 2, 100)]);
    render(
      <QueryClientProvider client={queryClient}>
        <ActivityFeed onNavigateMemory={vi.fn()} privateActivity />
      </QueryClientProvider>,
    );
    await waitFor(() => expect(queryClient.getQueryState(["agentActivity", "changes", null])?.status).toBe("success"));
    await act(() => new Promise((resolve) => setTimeout(resolve, 20)));

    expect(screen.getByText("Loading recent activity\u2026")).toBeInTheDocument();
    expect(screen.queryByText("Page p1")).toBeNull();
    expect(pageLastShown("private", "p1:2")).toBeUndefined();

    await act(async () => answer([save("p2", 1, 5, "person_create")]));
    expect(await screen.findByText("Page p2")).toBeInTheDocument();
    await waitFor(() => expect(pageLastShown("private", "p2:1")).toBeDefined());
    expect(pageLastShown("private", "p1:2")).toBeUndefined();
  });

  it("shows loading, not an empty history, until your saves have answered", async () => {
    activityMock.mockResolvedValue([]);
    let answer!: (saves: never[]) => void;
    versionsMock.mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    const { queryClient } = renderActivityFeed(undefined, { privateActivity: true });
    await waitFor(() => expect(queryClient.getQueryState(["agentActivity", "changes", null])?.status).toBe("success"));
    await act(() => new Promise((resolve) => setTimeout(resolve, 20)));

    expect(screen.getByText("Loading recent activity…")).toBeInTheDocument();
    expect(screen.queryByText("Your AI tools will appear here as they interact with your memory.")).toBeNull();
    expect(pageLastShown("private", "activity-id")).toBeUndefined();

    await act(async () => answer([]));
    expect(await screen.findByText("Your AI tools will appear here as they interact with your memory.")).toBeInTheDocument();
  });

  it("asks for no saves off the private side", async () => {
    activityMock.mockResolvedValue([change(1, 10, "codex")]);
    versionsMock.mockResolvedValue([save("p2", 2, 5)]);

    renderActivityFeed();

    await screen.findByText("by Codex");
    expect(writers()).toEqual(["by Codex"]);
    expect(versionsMock).not.toHaveBeenCalled();
  });
});
