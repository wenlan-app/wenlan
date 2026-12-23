// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { i18n } from "../../../i18n";
import {
  clipboardWrite,
  getBackgroundAiEnabled,
  listAgents,
  listNewMaterial,
  listOnboardingMilestones,
  listPagesExplicitBrowse,
  listRegisteredSources,
  openToolWithPrompt,
  type AgentConnection,
  type MilestoneRecord,
  type Page,
  type RegisteredSource,
} from "../../../lib/tauri";
import type { WritePagesState } from "../../memory/askAi/WritePages";
import { GettingStarted } from "../GettingStarted";
import { OrganizeActionsContext } from "../../memory/askAi/TurnIntoPages";
import { forgetAddedFolder, rememberAddedFolder } from "../../memory/sources/FolderImportOrganize";
import {
  ESTABLISHED_LIBRARY_PAGES,
  gettingStartedProgress,
  useGettingStartedState,
} from "../useGettingStartedState";

vi.mock("../../../lib/tauri", () => ({
  clipboardWrite: vi.fn(),
  getBackgroundAiEnabled: vi.fn(),
  getOnDeviceModel: vi.fn(),
  getResolvedRouting: vi.fn(async () => null),
  listAgents: vi.fn(),
  listNewMaterial: vi.fn(async () => ({ items: [], total: 0 })),
  listOnboardingMilestones: vi.fn(),
  listPagesExplicitBrowse: vi.fn(),
  listRegisteredSources: vi.fn(),
  openToolWithPrompt: vi.fn(),
  PROMPT_LINK_FAMILIES: ["claude-desktop", "claude-code", "codex", "cursor"],
}));

function page(overrides: Partial<Page> = {}): Page {
  return {
    id: "page-1",
    title: "Trip plan",
    summary: null,
    content: "",
    entity_id: null,
    domain: null,
    space: null,
    source_memory_ids: [],
    version: 1,
    status: "active",
    created_at: "2026-10-01T00:00:00Z",
    last_compiled: "2026-10-01T00:00:00Z",
    last_modified: "2026-10-01T00:00:00Z",
    creation_kind: "authored",
    ...overrides,
  } as Page;
}

function agent(name: string, overrides: Partial<AgentConnection> = {}): AgentConnection {
  return {
    id: `agent-${name}`,
    name,
    display_name: null,
    agent_type: "",
    description: null,
    enabled: true,
    trust_level: "full",
    last_seen_at: 1_790_000_000,
    memory_count: 0,
    created_at: 1_790_000_000,
    updated_at: 1_790_000_000,
    ...overrides,
  };
}

const folder = { id: "src-1", source_type: "directory", path: "/notes" } as RegisteredSource;
const written = page({ id: "page-w", title: "Bread proofing", creation_kind: "distilled", source_memory_ids: ["m1", "m2"] });
const recall = { id: "first-recall", first_triggered_at: 1, acknowledged_at: null, payload: null } as MilestoneRecord;

/** The library the card reads through the shared inventory: active pages and
 *  drafts come from separate lists, as the daemon serves them. */
function mockLibrary(pages: Page[]) {
  vi.mocked(listPagesExplicitBrowse).mockImplementation(async (status) =>
    pages.filter((p) => (status === "draft") === (p.status === "draft")));
}

function renderCard(
  pages: Page[] = [],
  handlers: Partial<Record<"onWriteNote" | "onConnectTool" | "onAddSources" | "onSeeExample" | "onTurnOnSteeping", () => void>> = {},
  writePages: WritePagesState | null = null,
) {
  const props = {
    onWriteNote: vi.fn(),
    onConnectTool: vi.fn(),
    onAddSources: vi.fn(),
    onSeeExample: vi.fn(),
    ...handlers,
    writePages,
  };
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  mockLibrary(pages);
  render(
    <QueryClientProvider client={client}>
      <GettingStarted {...props} />
    </QueryClientProvider>,
  );
  return props;
}

const title = () => i18n.t("firstUse.checklist.title");

describe("gettingStartedProgress", () => {
  it("reads every step from the library as it stands", () => {
    expect(gettingStartedProgress({ pages: [], agents: [], milestones: [] }))
      .toEqual({ tool: false, pages: false, recall: false });
    expect(gettingStartedProgress({
      pages: [page(), written],
      agents: [agent("claude-code")],
     
      milestones: [recall],
    })).toEqual({ tool: true, pages: true, recall: true });
  });

  it("does not count Wenlan's own identities", () => {
    const progress = gettingStartedProgress({
      pages: [],
      agents: [
        agent("wenlan-app"),
        agent("wenlan-setup"),
        agent("wenlan-cli"),
        agent("manual"),
      ],
     
      milestones: [],
    });
    expect(progress.tool).toBe(false);
  });

  it("counts a tool the app registered before it ever called", () => {
    // Connecting from the app registers the tool with the daemon; the user
    // did the step, so it is done even though the tool has not called yet.
    const progress = gettingStartedProgress({
      pages: [],
      agents: [agent("codex", { last_seen_at: null, memory_count: 0 })],
     
      milestones: [],
    });
    expect(progress.tool).toBe(true);
  });

  it("does not count a draft as a saved note, because recall cannot see it yet", () => {
    expect(gettingStartedProgress({
      pages: [page({ status: "draft" })], agents: [], milestones: [],
    }).pages).toBe(false);
  });

  it("counts a page the user wrote as the pages step", () => {
    expect(gettingStartedProgress({
      pages: [page()], agents: [], milestones: [],
    })).toMatchObject({ pages: true, recall: false });
  });

  it("does not count copies of brought-in files as a page the user wrote or one written from material", () => {
    for (const kind of ["imported", "source"]) {
      const progress = gettingStartedProgress({
        pages: [page({ creation_kind: kind })], agents: [], milestones: [],
      });
      expect(progress).toMatchObject({ pages: false });
    }
  });

  it("counts a page written from material as that step, not as asking", () => {
    expect(gettingStartedProgress({
      pages: [written], agents: [], milestones: [],
    })).toMatchObject({ pages: true, recall: false });
  });
});

describe("GettingStarted", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    vi.mocked(listPagesExplicitBrowse).mockResolvedValue([]);
    vi.mocked(listAgents).mockResolvedValue([]);
    vi.mocked(listRegisteredSources).mockResolvedValue([]);
    vi.mocked(listOnboardingMilestones).mockResolvedValue([]);
  });

  it("starts with connecting a tool, the one step there is to do", async () => {
    const props = renderCard();
    expect(await screen.findByRole("region", { name: title() })).toBeInTheDocument();
    expect(screen.getByTestId("getting-started-step-of")).toHaveTextContent(i18n.t("firstUse.checklist.stepOf", { n: 1, total: 3 }));
    expect(screen.queryByTestId("getting-started-pages")).toBeNull();
    expect(screen.queryByTestId("getting-started-recall")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: i18n.t("firstUse.checklist.steps.tool.action") }));
    expect(props.onConnectTool).toHaveBeenCalledOnce();
  });

  it("shows only the next step, numbered, with what the one before it achieved", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code")]);
    const props = renderCard();

    expect(await screen.findByRole("region", { name: title() })).toBeInTheDocument();
    expect(screen.getByTestId("getting-started-step-of")).toHaveTextContent(i18n.t("firstUse.checklist.stepOf", { n: 2, total: 3 }));
    expect(screen.getByTestId("getting-started-done-line")).toHaveTextContent(i18n.t("firstUse.checklist.doneLine.tool", { tool: "Claude Code" }));
    // Done steps are not listed again, and the next one waits its turn.
    expect(screen.queryByTestId("getting-started-tool")).toBeNull();
    expect(screen.queryByTestId("getting-started-recall")).toBeNull();

    fireEvent.click(screen.getByTestId("getting-started-pages-write"));
    expect(screen.getByTestId("getting-started-pages-write")).toHaveTextContent(i18n.t("firstUse.checklist.steps.pages.writeOwn"));
    // Material of any kind behind one choice, the sample beside it.
    expect(screen.queryByTestId("getting-started-pages-chats")).toBeNull();
    fireEvent.click(screen.getByTestId("getting-started-pages-material"));
    fireEvent.click(screen.getByTestId("getting-started-pages-sample"));
    expect(props.onWriteNote).toHaveBeenCalledOnce();
    expect(props.onAddSources).toHaveBeenCalledOnce();
    expect(props.onSeeExample).toHaveBeenCalledOnce();
    expect(props.onConnectTool).not.toHaveBeenCalled();
  });

  it("keeps to its steps, with nothing extra underneath", async () => {
    renderCard();
    expect(await screen.findByRole("region", { name: title() })).toBeInTheDocument();
    // What to ask the AI tool comes once the steps are done, as its own overlay.
    expect(screen.queryByTestId("getting-started-extra")).toBeNull();
  });

  it("stays away when a read fails rather than claim a step is undone", async () => {
    vi.mocked(listAgents).mockRejectedValue(new Error("daemon down"));
    renderCard();
    await vi.waitFor(() => expect(listAgents).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByTestId("getting-started")).toBeNull();
  });

  it("does not appear for an established library or once every step is done", async () => {
    const many = Array.from({ length: ESTABLISHED_LIBRARY_PAGES }, (_, i) => page({ id: `p${i}` }));
    renderCard(many);
    await vi.waitFor(() => expect(listOnboardingMilestones).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByTestId("getting-started")).toBeNull();
  });

  it("stays for a new library whose pages are mostly copies of brought-in files", async () => {
    const copies = Array.from({ length: ESTABLISHED_LIBRARY_PAGES * 2 }, (_, i) =>
      page({ id: `c${i}`, creation_kind: i % 2 ? "source" : "imported" }),
    );
    renderCard([...copies, written]);
    expect(await screen.findByTestId("getting-started")).toBeTruthy();
  });

  it("hides when every step is done", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("codex")]);
    vi.mocked(listRegisteredSources).mockResolvedValue([folder]);
    vi.mocked(listOnboardingMilestones).mockResolvedValue([recall]);
    renderCard([page(), written]);
    await vi.waitFor(() => expect(listOnboardingMilestones).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByTestId("getting-started")).toBeNull();
  });

  it("UX-HOME-9 asks for the restart until the tool has reached Wenlan, as Settings does", async () => {
    const waiting = agent("codex", { last_seen_at: null });
    vi.mocked(listAgents).mockResolvedValue([waiting]);
    renderCard([]);
    const line = await screen.findByTestId("getting-started-restart-line");
    expect(line.textContent).toBe("Restart ChatGPT or Codex to finish");
    expect(screen.queryByTestId("getting-started-done-line")).toBeNull();
    // The next step stays open meanwhile.
    expect(screen.getByTestId("getting-started").getAttribute("data-step")).toBe("pages");
  });

  it("asks for no restart while the tool is writing pages", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("codex", { last_seen_at: null })]);
    const working = { kind: "working", written: [], writing: true, stuck: false };
    const state = {
      view: working, stepView: working, cardView: working, waitingTotal: 3, onDemand: true, loaded: true, run: null,
      tool: { family: "codex", name: "Codex" }, tools: [{ family: "codex", name: "Codex" }], chooseTool: vi.fn(),
      toolName: "Codex", opensTool: true, command: "$wenlan steep", copied: false, waiting: null,
      start: vi.fn(), copyCommand: vi.fn(), close: vi.fn(),
    } as unknown as WritePagesState;
    renderCard([], {}, state);
    expect(await screen.findByTestId("getting-started-done-line")).toBeTruthy();
    expect(screen.queryByTestId("getting-started-restart-line")).toBeNull();
  });

  it("asks for the restart on the asking step too", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("codex", { last_seen_at: null })]);
    renderCard([written]);
    expect(await screen.findByTestId("getting-started-restart-line")).toBeTruthy();
    expect(screen.getByTestId("getting-started").getAttribute("data-step")).toBe("recall");
  });

  it("says the tool is connected once it has reached Wenlan", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("codex")]);
    renderCard([]);
    expect((await screen.findByTestId("getting-started-done-line")).textContent).toContain("is connected");
    expect(screen.queryByTestId("getting-started-restart-line")).toBeNull();
  });

  it("asks about a page the user wrote once a tool is connected", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("codex")]);
    renderCard([page({ title: "Garden plan" })]);
    await screen.findByRole("region", { name: title() });
    expect(screen.getByTestId("getting-started-step-of")).toHaveTextContent(i18n.t("firstUse.checklist.stepOf", { n: 3, total: 3 }));
    expect(screen.getByTestId("getting-started-done-line")).toHaveTextContent(i18n.t("firstUse.checklist.doneLine.pages", { count: 1 }));
    expect(screen.queryByTestId("getting-started-pages")).toBeNull();
    expect(screen.getByTestId("getting-started-recall")).not.toHaveAttribute("data-later");
  });

  it("tells a user whose only note is a draft to leave the editor so AI can find it", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code")]);
    renderCard([page({ status: "draft" })]);
    await screen.findByRole("region", { name: title() });
    expect(screen.getByTestId("getting-started-pages")).toHaveAttribute("data-done", "false");
    expect(screen.getByText(i18n.t("firstUse.checklist.steps.pages.draftBody"))).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: i18n.t("firstUse.checklist.steps.recall.copy") })).toBeNull();
  });

  it("does not mistake copies of brought-in files for a draft or a page to ask about", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code")]);
    renderCard([page({ id: "src", title: "ISP Outage Runbook (section_h1)", creation_kind: "source" })]);
    await screen.findByRole("region", { name: title() });
    expect(screen.getByTestId("getting-started-pages")).toHaveAttribute("data-done", "false");
    expect(screen.queryByText(i18n.t("firstUse.checklist.steps.pages.draftBody"))).toBeNull();
    expect(screen.queryByText(/ISP Outage Runbook/)).toBeNull();
  });

  it("asks about a page written from material before anything else", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code")]);
    renderCard([page({ id: "src", title: "ISP Outage Runbook (section_h1)", creation_kind: "source" }), written]);
    await screen.findByRole("region", { name: title() });
    expect(screen.queryByTestId("getting-started-pages")).toBeNull();
    expect(screen.getByText(i18n.t("firstUse.checklist.steps.recall.question", { title: "Bread proofing" }))).toBeInTheDocument();
  });

  it("keeps the pages step open, and the question back, while the tool is still writing", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code")]);
    const working = {
      view: { kind: "working", written: [written], writing: true, stuck: false },
      stepView: { kind: "working", written: [written], writing: true, stuck: false },
      cardView: { kind: "working", written: [written], writing: true, stuck: false },
      waitingTotal: 0,
      onDemand: true,
      loaded: true,
      run: null,
      tool: { family: "claude-code", name: "Claude Code" },
      tools: [{ family: "claude-code", name: "Claude Code" }],
      chooseTool: vi.fn(),
      toolName: "Claude Code",
      opensTool: true,
      command: "/wenlan steep",
      copied: false,
      waiting: null,
      start: vi.fn(),
      copyCommand: vi.fn(),
      close: vi.fn(),
    } as unknown as WritePagesState;
    renderCard([written], {}, working);
    await screen.findByRole("region", { name: title() });
    expect(screen.getByTestId("getting-started-pages")).toHaveAttribute("data-done", "false");
    expect(screen.getByTestId("getting-started-step-of")).toHaveTextContent(i18n.t("firstUse.checklist.stepOf", { n: 2, total: 3 }));
    expect(screen.queryByText(i18n.t("firstUse.checklist.steps.recall.question", { title: "Bread proofing" }))).toBeNull();
  });

  it("after a folder import, its finish card is the pages step and the step's own offer steps aside", async () => {
    const now = Math.floor(Date.now() / 1000);
    vi.mocked(listAgents).mockResolvedValue([agent("codex", { display_name: "Codex", last_seen_at: now })]);
    vi.mocked(getBackgroundAiEnabled).mockResolvedValue(false);
    vi.mocked(listRegisteredSources).mockResolvedValue([{ ...folder, status: "Active", last_sync: now, file_count: 12, memory_count: 12 }]);
    vi.mocked(listNewMaterial).mockResolvedValue({ items: [], total: 12, kinds: { file: 12 } });
    const ready = {
      view: { kind: "ready", list: { items: [], total: 12 } },
      stepView: { kind: "ready", list: { items: [], total: 12 } },
      cardView: { kind: "ready", list: { items: [], total: 12 } },
      waitingTotal: 12,
      onDemand: true,
      loaded: true,
      run: null,
      tool: { family: "codex", name: "Codex" },
      tools: [{ family: "codex", name: "Codex" }],
      chooseTool: vi.fn(),
      toolName: "Codex",
      opensTool: true,
      command: "$wenlan steep",
      copied: false,
      waiting: "12 files",
      start: vi.fn(),
      copyCommand: vi.fn(),
      close: vi.fn(),
    } as unknown as WritePagesState;
    rememberAddedFolder(folder);
    try {
      mockLibrary([]);
      const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      render(
        <QueryClientProvider client={client}>
          <OrganizeActionsContext.Provider value={{ onConnectTool: vi.fn(), onOpenIntelligence: vi.fn(), onOpenActivity: vi.fn(), onSelectPage: vi.fn() }}>
            <GettingStarted onWriteNote={vi.fn()} onConnectTool={vi.fn()} onAddSources={vi.fn()} onSeeExample={vi.fn()} writePages={ready} />
          </OrganizeActionsContext.Provider>
        </QueryClientProvider>,
      );
      await screen.findByRole("region", { name: title() });
      await waitFor(() => expect(screen.getByTestId("getting-started-pages")).toHaveAttribute("data-finish", "folder"));
      const step = screen.getByTestId("getting-started-pages");
      expect(step).toHaveTextContent("12 files imported.");
      expect(await screen.findByRole("button", { name: "Write pages with Codex" })).toBeInTheDocument();
      // The checklist's own "Ask in Codex" offer is not shown beside it.
      expect(screen.queryByRole("button", { name: i18n.t("askAi.writePages.askIn", { tool: "Codex" }) })).toBeNull();
      // "Later" puts the card away and the step's own offer comes back.
      fireEvent.click(screen.getByRole("button", { name: "Later" }));
      await waitFor(() => expect(screen.getByTestId("getting-started-pages")).not.toHaveAttribute("data-finish"));
      expect(screen.getByRole("button", { name: i18n.t("askAi.writePages.askIn", { tool: "Codex" }) })).toBeInTheDocument();
    } finally {
      forgetAddedFolder();
    }
  });

  it("keeps the pages step to two choices and writing one yourself, with no skip link", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code")]);
    renderCard();
    await screen.findByRole("region", { name: title() });
    expect(screen.getByTestId("getting-started-pages").querySelectorAll(".source-add-option")).toHaveLength(2);
    expect(screen.queryByRole("button", { name: "Skip for now" })).toBeNull();
  });

  it("says what the pages step will do before there is anything to hand over", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code")]);
    renderCard();
    await screen.findByRole("region", { name: title() });
    expect(screen.getByTestId("getting-started-pages")).toHaveTextContent(i18n.t("firstUse.checklist.steps.pages.body"));
  });

  type AskKey = "prompt" | "question" | "askLine" | "askIn" | "waiting" | "action" | "copy" | "copied";
  const ask = (key: AskKey, options: { tool?: string; title?: string } = {}) =>
    i18n.t(`firstUse.checklist.steps.recall.${key}` as const, options);

  function renderAskStep() {
    renderCard([
      page({ id: "newest", title: "Kyoto itinerary", last_modified: "2026-10-02T00:00:00Z" }),
      page({ id: "older", title: "Older note" }),
    ]);
  }

  it("opens the connected tool with the question about the newest note typed in", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code")]);
    vi.mocked(clipboardWrite).mockResolvedValue(undefined);
    vi.mocked(openToolWithPrompt).mockResolvedValue(undefined);
    renderAskStep();
    await screen.findByRole("region", { name: title() });

    // Claude Code takes it through the plugin's front door.
    const prompt = `/wenlan ${ask("prompt", { title: "Kyoto itinerary" })}`;
    expect(screen.getByText(ask("question", { title: "Kyoto itinerary" }))).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: ask("askIn", { tool: "Claude Code" }) }));
    await vi.waitFor(() => expect(openToolWithPrompt).toHaveBeenCalledWith("claude-code", prompt));
    expect(clipboardWrite).toHaveBeenCalledWith(prompt);
    expect(await screen.findByText(ask("waiting", { tool: "Claude Code" }))).toBeInTheDocument();
  });

  it.each(["en", "zh-Hans", "zh-Hant"] as const)(
    "keeps the Codex CLI action name when the tool cannot be opened in %s",
    async (locale) => {
      await i18n.changeLanguage(locale);
      vi.mocked(listAgents).mockResolvedValue([agent("codex")]);
      vi.mocked(clipboardWrite).mockResolvedValue(undefined);
      vi.mocked(openToolWithPrompt).mockRejectedValue(new Error("not installed"));
      renderAskStep();
      await screen.findByRole("region", { name: title() });

      fireEvent.click(screen.getByRole("button", { name: ask("askIn", { tool: "Codex" }) }));
      expect(await screen.findByRole("button", { name: ask("copied") })).toBeInTheDocument();
      expect(clipboardWrite).toHaveBeenCalledWith(`$wenlan ${ask("prompt", { title: "Kyoto itinerary" })}`);
      expect(screen.getByText(ask("askLine", { tool: "Codex", title: "Kyoto itinerary" }))).toBeInTheDocument();
    },
  );

  it("asks in the tool picked under Use another tool when several are connected", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code"), agent("codex")]);
    vi.mocked(clipboardWrite).mockResolvedValue(undefined);
    vi.mocked(openToolWithPrompt).mockResolvedValue(undefined);
    const chooseTool = vi.fn();
    const tools = [{ family: "claude-code", name: "Claude Code" }, { family: "codex", name: "Codex" }];
    const done = { kind: "hidden" };
    const state = {
      view: done, stepView: done, cardView: done, waitingTotal: 0, onDemand: true, loaded: true, run: null,
      tool: tools[1], tools, chooseTool, toolName: "Codex", opensTool: true, command: "$wenlan steep",
      copied: false, waiting: null, start: vi.fn(), copyCommand: vi.fn(), close: vi.fn(),
    } as unknown as WritePagesState;
    renderCard([page({ id: "newest", title: "Kyoto itinerary", last_modified: "2026-10-02T00:00:00Z" })], {}, state);
    await screen.findByRole("region", { name: title() });

    fireEvent.click(screen.getByRole("button", { name: ask("askIn", { tool: "Codex" }) }));
    await vi.waitFor(() =>
      expect(openToolWithPrompt).toHaveBeenCalledWith("codex", `$wenlan ${ask("prompt", { title: "Kyoto itinerary" })}`));

    fireEvent.click(screen.getByRole("button", { name: i18n.t("askAi.writePages.importCard.useAnother") }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Claude Code" }));
    expect(chooseTool).toHaveBeenCalledWith("claude-code");
  });

  it("offers no other tool when only one is connected", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code")]);
    renderAskStep();
    await screen.findByRole("region", { name: title() });
    expect(screen.queryByRole("button", { name: i18n.t("askAi.writePages.importCard.useAnother") })).toBeNull();
  });

  it("only copies the question for a tool no link can open", async () => {
    vi.mocked(listAgents).mockResolvedValue([agent("gemini-cli")]);
    vi.mocked(clipboardWrite).mockResolvedValue(undefined);
    renderAskStep();
    await screen.findByRole("region", { name: title() });

    fireEvent.click(screen.getByRole("button", { name: ask("copy") }));
    expect(await screen.findByRole("button", { name: ask("copied") })).toBeInTheDocument();
    // No plugin there, so the question goes as plain words.
    expect(clipboardWrite).toHaveBeenCalledWith(ask("prompt", { title: "Kyoto itinerary" }));
    expect(openToolWithPrompt).not.toHaveBeenCalled();
  });

  it("keeps the local model out from under the steps", async () => {
    vi.mocked(getBackgroundAiEnabled).mockResolvedValue(false);
    renderCard([], { onTurnOnSteeping: vi.fn() });
    await screen.findByRole("region", { name: title() });
    expect(screen.queryByTestId("getting-started-steep")).toBeNull();
  });

  it("keeps the prompt away until a tool has actually connected", async () => {
    renderCard([page()]);
    await screen.findByRole("region", { name: title() });
    expect(screen.queryByRole("button", { name: i18n.t("firstUse.checklist.steps.recall.copy") })).toBeNull();
  });

  it("can be hidden, remembers that, and can be shown again", async () => {
    renderCard();
    fireEvent.click(await screen.findByRole("button", { name: i18n.t("firstUse.checklist.hide") }));
    expect(screen.queryByTestId("getting-started")).toBeNull();
    expect(localStorage.getItem("onboarding:gettingStartedDismissed")).toBe("1");

    fireEvent.click(screen.getByRole("button", { name: i18n.t("firstUse.checklist.reopen") }));
    expect(screen.getByRole("region", { name: title() })).toBeInTheDocument();
    expect(localStorage.getItem("onboarding:gettingStartedDismissed")).toBeNull();
  });
});

describe("useGettingStartedState", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    vi.mocked(listPagesExplicitBrowse).mockResolvedValue([]);
    vi.mocked(listAgents).mockResolvedValue([]);
    vi.mocked(listRegisteredSources).mockResolvedValue([]);
    vi.mocked(listOnboardingMilestones).mockResolvedValue([]);
  });

  function renderState() {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    return renderHook(() => useGettingStartedState(), { wrapper });
  }

  it("is not visible until every read has loaded", async () => {
    const { result } = renderState();
    expect(result.current.visible).toBe(false);
    await waitFor(() => expect(result.current.visible).toBe(true));
    expect(result.current.doneCount).toBe(0);
    expect(result.current.dismissed).toBe(false);
  });

  it("counts finished steps and stays visible while collapsed", async () => {
    mockLibrary([page()]);
    vi.mocked(listAgents).mockResolvedValue([agent("claude-code")]);
    const { result } = renderState();
    await waitFor(() => expect(result.current.visible).toBe(true));
    expect(result.current.doneCount).toBe(2);
    expect(result.current.progress).toMatchObject({ tool: true, pages: true, recall: false });

    act(() => result.current.setDismissed(true));
    expect(result.current.visible).toBe(true);
    expect(result.current.dismissed).toBe(true);
    expect(localStorage.getItem("onboarding:gettingStartedDismissed")).toBe("1");

    act(() => result.current.setDismissed(false));
    expect(result.current.dismissed).toBe(false);
  });

  it("shares the dismissed choice between two consumers", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
    const { result } = renderHook(() => ({ a: useGettingStartedState(), b: useGettingStartedState() }), { wrapper });
    await waitFor(() => expect(result.current.a.visible).toBe(true));
    act(() => result.current.a.setDismissed(true));
    expect(result.current.b.dismissed).toBe(true);
    act(() => result.current.b.setDismissed(false));
  });

  it("is not visible when a read fails, the library is established, or all steps are done", async () => {
    vi.mocked(listAgents).mockRejectedValue(new Error("daemon down"));
    const failed = renderState();
    await waitFor(() => expect(listAgents).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(failed.result.current.visible).toBe(false);
    failed.unmount();

    vi.mocked(listAgents).mockResolvedValue([]);
    mockLibrary(Array.from({ length: ESTABLISHED_LIBRARY_PAGES }, (_, i) => page({ id: `p${i}` })));
    const established = renderState();
    await waitFor(() => expect(listPagesExplicitBrowse).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(established.result.current.visible).toBe(false);
    established.unmount();

    mockLibrary([page(), written]);
    vi.mocked(listAgents).mockResolvedValue([agent("codex")]);
    vi.mocked(listRegisteredSources).mockResolvedValue([folder]);
    vi.mocked(listOnboardingMilestones).mockResolvedValue([recall]);
    const done = renderState();
    await waitFor(() => expect(listOnboardingMilestones).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(done.result.current.visible).toBe(false);
  });
});
