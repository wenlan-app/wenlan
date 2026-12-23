// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../i18n";
import type { ShownTeamPage } from "./team/joinedLibrary";
import { SearchResults, matchingThings, mentionsAnyWord, readable } from "./SearchResults";
import type { ActivityResponse, ActivityStep, ConversationHit, EntitySearchResult, Page, SearchResult, ThingSummary } from "../../lib/tauri";

const getActivityMock = vi.hoisted(() => vi.fn());
const getConversationLinesMock = vi.hoisted(() => vi.fn());
const getSessionDetailMock = vi.hoisted(() => vi.fn());
const clipboardWriteMock = vi.hoisted(() => vi.fn());
vi.mock("../../lib/tauri", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../lib/tauri")>(),
  getActivity: getActivityMock,
  getConversationLines: getConversationLinesMock,
  getSessionDetail: getSessionDetailMock,
  clipboardWrite: clipboardWriteMock,
}));

function activity(embed?: ActivityStep): ActivityResponse {
  return {
    state: "off",
    last_activity_at: null,
    assets: [{
      kind: "memories",
      state: embed?.state ?? "idle",
      done: 3,
      total: 3,
      blocked: 0,
      steps: [
        { name: "store", state: "idle", done: 3, total: 3, failed: 0, job: null },
        ...(embed ? [embed] : []),
      ],
    }],
    everyday: { job: "everyday", lane: "none", model: null, mode: "unconfigured", available: false },
    synthesis: { job: "synthesis", lane: "none", model: null, mode: "unconfigured", available: false },
    refinement: { ready_for_review: 0, not_ready: 0, found_not_applied: 0, groups: [] },
  };
}

const embed = (state: ActivityStep["state"], done: number, total: number): ActivityStep =>
  ({ name: "embed", state, done, total, failed: 0, job: null });

const result = { id: "m1", content: "delta grid checklist" } as SearchResult;

type Groups = {
  thingResults?: ThingSummary[];
  conceptResults?: Page[];
  archivedResults?: Page[];
  conversationHits?: ConversationHit[];
  sourceResults?: SearchResult[];
  entityResults?: EntitySearchResult[];
  conversationsLoading?: boolean;
  joinedResults?: ShownTeamPage[];
  joinedUnavailable?: boolean;
  onRetryJoined?: () => void;
};

function renderResults(data: ActivityResponse, sourceResults: SearchResult[] = [result], groups: Groups = {}, query = "delta") {
  getActivityMock.mockResolvedValue(data);
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const onOpenThing = vi.fn();
  render(
    <QueryClientProvider client={queryClient}>
      <SearchResults
        query={query}
        thingResults={groups.thingResults ?? []}
        conceptResults={groups.conceptResults ?? []}
        joinedResults={groups.joinedResults}
        joinedUnavailable={groups.joinedUnavailable}
        onRetryJoined={groups.onRetryJoined}
        archivedResults={groups.archivedResults}
        conversationHits={groups.conversationHits ?? []}
        sourceResults={groups.sourceResults ?? sourceResults}
        entityResults={groups.entityResults ?? []}
        conversationsLoading={groups.conversationsLoading}
        loading={false}
        error={false}
        ready
        onOpenThing={onOpenThing}
        onOpenResult={() => {}}
        onOpenPage={() => {}}
        onOpenEntity={() => {}}
      />
    </QueryClientProvider>,
  );
  return { onOpenThing };
}

beforeEach(async () => {
  getActivityMock.mockReset();
  getConversationLinesMock.mockReset();
  getSessionDetailMock.mockReset();
  getSessionDetailMock.mockResolvedValue(null);
  clipboardWriteMock.mockReset();
  await i18n.changeLanguage("en");
});

describe("SearchResults close matches", () => {
  const page = (id: string, title: string, content = "") => ({ id, title, summary: null, content, space: null }) as unknown as Page;
  const topic = (id: string, name: string, aliases?: string[]) => ({ entity: { id, name, aliases, entity_type: "concept", domain: null }, distance: 0.4 }) as unknown as EntitySearchResult;

  it("says no close matches for a made-up word and keeps what search by meaning found apart", async () => {
    renderResults(activity(), [], {
      conceptResults: [page("p1", "Release notes", "how we ship")],
      entityResults: [topic("t1", "Release")],
    }, "zorblaxquint");
    expect(await screen.findByText("No close matches for “zorblaxquint”")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Pages" })).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Topics" })).not.toBeInTheDocument();
    const loose = screen.getByRole("region", { name: "Might be related" });
    expect(within(loose).getByText("Release notes")).toBeInTheDocument();
  });

  it("keeps a page that holds a search word, or two CJK characters of one, under Pages", async () => {
    renderResults(activity(), [], {
      conceptResults: [page("p1", "Notes", "the release plan"), page("p2", "品牌筆記"), page("p3", "Unrelated")],
      entityResults: [topic("t1", "Release"), topic("t2", "Kubernetes", ["release"])],
    }, "release 個人品牌");
    const pages = await screen.findByRole("region", { name: "Pages" });
    expect(within(pages).getByText("Notes")).toBeInTheDocument();
    expect(within(pages).getByText("品牌筆記")).toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "Topics" })).getByText("Release")).toBeInTheDocument();
    // A topic's former name counts as its name.
    expect(within(screen.getByRole("region", { name: "Topics" })).getByText("Kubernetes")).toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "Might be related" })).getByText("Unrelated")).toBeInTheDocument();
    expect(screen.queryByText(/No close matches/)).not.toBeInTheDocument();
  });

  it("counts a joined team's title match as close, under Pages", async () => {
    const joined = { page: { id: "tp1", title: "Zorblaxquint plan" }, teamId: "team1", space: "Shared" } as unknown as ShownTeamPage;
    renderResults(activity(), [], {
      joinedResults: [joined],
      conceptResults: [page("p1", "Release notes", "how we ship")],
    }, "zorblaxquint");
    const pages = await screen.findByRole("region", { name: "Pages" });
    expect(within(pages).getByText("Shared")).toBeInTheDocument();
    expect(screen.queryByText(/No close matches/)).not.toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "Might be related" })).getByText("Release notes")).toBeInTheDocument();
  });

  it("does not say no close matches while the joined team is out of reach", async () => {
    renderResults(activity(), [], {
      joinedUnavailable: true,
      conceptResults: [page("p1", "Release notes", "how we ship")],
    }, "zorblaxquint");
    const warning = await screen.findByText(/Can't reach the team server right now/);
    const loose = screen.getByRole("region", { name: "Might be related" });
    expect(warning.compareDocumentPosition(loose) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByText(/No close matches/)).not.toBeInTheDocument();
  });

  it("shows only the warning when the joined team is out of reach and nothing else was found", async () => {
    renderResults(activity(), [], { joinedUnavailable: true }, "zorblaxquint");
    expect(await screen.findByText(/Can't reach the team server right now/)).toBeInTheDocument();
    expect(screen.queryByText(/No close matches/)).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Might be related" })).not.toBeInTheDocument();
  });

  it("reads words without punctuation, skips short ones, and splits CJK from Latin", () => {
    expect(mentionsAnyWord("Tokio runtime", "“tokio?”")).toBe(true);
    expect(mentionsAnyWord("how to ship", "migrate to zorblax")).toBe(false);
    expect(mentionsAnyWord("google drive", "migrate go")).toBe(false);
    expect(mentionsAnyWord("go modules", "go")).toBe(true);
    expect(mentionsAnyWord("rest api", "react组件")).toBe(false);
    expect(mentionsAnyWord("拆成小组件", "react组件")).toBe(true);
    expect(mentionsAnyWord("味噌ラーメンの店", "ラーメン")).toBe(true);
    expect(mentionsAnyWord("เรียนภาษาไทย", "ภาษาไทย")).toBe(true);
    expect(mentionsAnyWord("हिंदी भाषा", "हिंदी")).toBe(true);
  });
});

describe("SearchResults preparing line", () => {
  it("says how many passages are still being prepared while the step runs", async () => {
    renderResults(activity(embed("running", 700, 1000)));
    expect(await screen.findByTestId("search-preparing")).toHaveTextContent(
      "Still preparing 300 passages. Keyword matches are complete.",
    );
    expect(screen.getByTestId("search-preparing")).toHaveClass("search-modal-status");
    // Above the results, so ten results do not push it out of view.
    const line = screen.getByTestId("search-preparing");
    const firstResult = screen.getByRole("button");
    expect(line.compareDocumentPosition(firstResult) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("shows the line under an empty result too", async () => {
    renderResults(activity(embed("running", 0, 1)), []);
    expect(await screen.findByTestId("search-preparing")).toHaveTextContent(
      "Still preparing 1 passage. Keyword matches are complete.",
    );
    expect(screen.getByText("No close matches for “delta”")).toBeInTheDocument();
  });

  it.each([
    { kind: "an idle step", data: activity(embed("idle", 0, 0)) },
    { kind: "a daemon without the step", data: activity() },
  ])("stays hidden with $kind", async ({ data }) => {
    renderResults(data);
    await vi.waitFor(() => expect(getActivityMock).toHaveBeenCalled());
    // Let the query settle before asserting the line never appears.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.getByRole("button")).toHaveTextContent("delta grid checklist");
    expect(screen.queryByTestId("search-preparing")).toBeNull();
  });

  it("uses the Traditional Chinese copy", async () => {
    await i18n.changeLanguage("zh-Hant");
    renderResults(activity(embed("running", 5, 17)));
    expect(await screen.findByTestId("search-preparing")).toHaveTextContent(
      "還有 12 段在準備中，關鍵字搜尋已完整。",
    );
  });
});

const thing: ThingSummary = { id: "thg_1", title: "Gion stay", title_by: "ai", status_line: "Booking the room", spaces: [], last_activity_at: 0 };
const hit: ConversationHit = {
  session_id: "ses_1",
  tool: "codex",
  thing_id: "thg_1",
  thing_title: "Gion stay",
  index: 1,
  before: { speaker: "ai", text: "Quiet, or easy to walk out at night?" },
  line: { speaker: "you", text: "Decided: stay near Gion." },
  after: { speaker: "ai", text: "Noted." },
};

describe("UX-FIND-1 one search box", () => {
  it("keeps local results visible when the team search is unavailable and offers retry", async () => {
    const retry = vi.fn();
    renderResults(activity(), [], {
      joinedUnavailable: true,
      onRetryJoined: retry,
      conceptResults: [{ id: "p1", title: "Gion notes", summary: null, content: "Gion notes body", domain: null } as unknown as Page],
    }, "gion");
    const warning = screen.getByRole("status");
    const page = screen.getByRole("button", { name: /Gion notes/ });
    expect(warning).toHaveTextContent("Can't reach the team server right now.");
    expect(warning.compareDocumentPosition(page) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await userEvent.click(within(warning).getByRole("button", { name: "Retry" }));
    expect(retry).toHaveBeenCalledOnce();
  });
  it("orders groups: working on, pages, what was said, topics", async () => {
    renderResults(activity(), [], {
      thingResults: [thing],
      conceptResults: [{ id: "p1", title: "Gion notes", summary: null, content: "Gion notes body", domain: null } as unknown as Page],
      conversationHits: [hit],
      entityResults: [{ entity: { id: "e1", name: "Gion", entity_type: "place" } } as unknown as EntitySearchResult],
    }, "gion");
    const headings = (await screen.findAllByRole("region")).map((group) => group.getAttribute("aria-label"));
    expect(headings).toEqual(["Working on", "Pages", "Said in conversations", "Topics"]);
    const said = screen.getByRole("region", { name: "Said in conversations" });
    expect(within(said).getByRole("button")).toHaveTextContent("Decided: stay near Gion.");
    expect(within(said).getByRole("button")).toHaveTextContent("You");
  });

  it("finds archived pages, which the folder tree leaves out, right after pages", async () => {
    renderResults(activity(), [], {
      conceptResults: [{ id: "p1", title: "Gion notes", summary: null, content: "Gion notes body", domain: null } as unknown as Page],
      archivedResults: [{ id: "p2", title: "Gion 2024", summary: null, content: "Old trip", domain: null, status: "archived" } as unknown as Page],
    }, "gion");
    const headings = (await screen.findAllByRole("region")).map((group) => group.getAttribute("aria-label"));
    expect(headings).toEqual(["Pages", "Archived pages"]);
    expect(within(screen.getByRole("region", { name: "Archived pages" })).getByRole("button")).toHaveTextContent("Gion 2024");
  });

  it("matches things by every word of their title or status line", () => {
    const other = { ...thing, id: "thg_2", title: "Tagline", status_line: null };
    expect(matchingThings([thing, other], "gion ROOM").map((t) => t.id)).toEqual(["thg_1"]);
    expect(matchingThings([thing, other], "   ")).toEqual([]);
  });

  it("reads Markdown links in a line as their text", () => {
    expect(readable("Saved in Wenlan: [Gion stay](wenlan://thing/thg_1) · done")).toBe("Saved in Wenlan: Gion stay · done");
  });

  it("shows conversation text and its title without formatting marks", () => {
    renderResults(activity(), [], { conversationHits: [{
      ...hit, thing_title: null, title: "Notes (section_h2)",
      line: { speaker: "you", text: "**Run** `delta` now." },
    }] });
    const row = screen.getByRole("button");
    expect(row.querySelector(".search-result-snippet")).toHaveTextContent(/^Run delta now\.$/);
    expect(within(row).getByText("Notes")).toBeInTheDocument();
  });

  it("keeps real chat text such as 2*3*4, [2] and a numbered start", () => {
    renderResults(activity(), [], { conversationHits: [{ ...hit, line: { speaker: "you", text: "1. Compute 2*3*4 from [2]" } }] });
    expect(screen.getByRole("button").querySelector(".search-result-snippet")).toHaveTextContent("1. Compute 2*3*4 from [2]");
  });

  it("shows the source title, Space and a late match in the file", () => {
    renderResults(activity(), [{
      ...result, title: "Runbook (section_h1)", space: "Orbit",
      content: `${"Intro. ".repeat(50)}Check **delta** now.`,
    }]);
    const row = screen.getByRole("button");
    expect(within(row).getByText("Runbook")).toBeInTheDocument();
    expect(within(row).getByText("Orbit")).toBeInTheDocument();
    expect(row).toHaveTextContent("Check delta now.");
  });
});

describe("UX-FIND-1 groups show while conversations are still read", () => {
  it("shows pages at once and says nothing was found only after conversations are read", async () => {
    renderResults(activity(), [], { conversationsLoading: true, conceptResults: [{ id: "p1", title: "Gion notes", summary: null, content: "Gion notes body", domain: null } as unknown as Page] }, "gion");
    expect(await screen.findByRole("region", { name: "Pages" })).toBeInTheDocument();
  });

  it("does not say nothing was found while conversations are still read", async () => {
    renderResults(activity(), [], { conversationsLoading: true }, "gion");
    await waitFor(() => expect(getActivityMock).toHaveBeenCalled());
    expect(screen.queryByText(/0 results/)).toBeNull();
    expect(screen.getByText("Searching…")).toBeInTheDocument();
  });
});

describe("UX-FIND-2 a sentence with what came before and after", () => {
  it("opens the sentence in context, names where it is used, and shows all on request", async () => {
    const user = userEvent.setup();
    getConversationLinesMock.mockResolvedValue({
      session_id: "ses_1",
      tool: "codex",
      lines: [
        { speaker: "you", text: "Where should we stay?" },
        { speaker: "you", text: "Decided: stay near Gion." },
        { speaker: "ai", text: "Noted." },
      ],
    });
    const { onOpenThing } = renderResults(activity(), [], { conversationHits: [hit] }, "gion");
    await user.click(await screen.findByRole("button", { name: /Decided: stay near Gion/ }));
    const quote = screen.getByTestId("conversation-quote");
    expect(quote).toHaveTextContent("Quiet, or easy to walk out at night?");
    expect(quote).toHaveTextContent("Noted.");
    expect(screen.getByRole("button", { name: "← Back to results" })).toHaveFocus();
    expect(getConversationLinesMock).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Show all" }));
    expect(await screen.findByText("Where should we stay?")).toBeInTheDocument();
    expect(getConversationLinesMock).toHaveBeenCalledWith("ses_1");
    expect(screen.queryByRole("button", { name: "Show all" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Gion stay" }));
    expect(onOpenThing).toHaveBeenCalledWith("thg_1");

    await user.click(screen.getByRole("button", { name: "← Back to results" }));
    expect(screen.getByRole("region", { name: "Said in conversations" })).toBeInTheDocument();
  });

  it("UX-FIND-3: offers to open the conversation again in the AI tool it came from", async () => {
    const user = userEvent.setup();
    getSessionDetailMock.mockResolvedValue({
      session: { id: "ses_1", tool: "codex", external_id: "019a-77b", transcript_path: "/home/me/.codex/sessions/x.jsonl" },
      memories: [], pages: [], handoffs: [], transcript_available: true,
    });
    clipboardWriteMock.mockResolvedValue(undefined);
    renderResults(activity(), [], { conversationHits: [hit] }, "gion");
    await user.click(await screen.findByRole("button", { name: /Decided: stay near Gion/ }));
    expect(getSessionDetailMock).toHaveBeenCalledWith("ses_1");
    await user.click(await screen.findByRole("button", { name: "Continue in Codex" }));
    expect(clipboardWriteMock).toHaveBeenCalledWith("codex resume 019a-77b");
    expect(await screen.findByRole("status")).toHaveTextContent("Command copied. Paste it into your terminal.");
  });

  it("offers nothing to reopen when the conversation is gone from this computer", async () => {
    const user = userEvent.setup();
    getSessionDetailMock.mockResolvedValue({
      session: { id: "ses_1", tool: "codex", external_id: "019a-77b", transcript_path: "/home/me/.codex/sessions/x.jsonl" },
      memories: [], pages: [], handoffs: [], transcript_available: false,
    });
    renderResults(activity(), [], { conversationHits: [hit] }, "gion");
    await user.click(await screen.findByRole("button", { name: /Decided: stay near Gion/ }));
    expect(await screen.findByText("The original conversation was cleared by ChatGPT / Codex")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Continue in/ })).toBeNull();
  });

  it("marks the sentence when a long conversation returns only its newest lines", async () => {
    const user = userEvent.setup();
    getConversationLinesMock.mockResolvedValue({
      session_id: "ses_1",
      tool: "codex",
      first_index: 1,
      lines: [
        { speaker: "you", text: "Decided: stay near Gion." },
        { speaker: "ai", text: "Noted." },
      ],
    });
    renderResults(activity(), [], { conversationHits: [hit] }, "gion");
    await user.click(await screen.findByRole("button", { name: /Decided: stay near Gion/ }));
    await user.click(screen.getByRole("button", { name: "Show all" }));
    await screen.findByText("Noted.");
    const marked = screen.getByTestId("conversation-quote").querySelector(".search-quote-line--hit");
    expect(marked).toHaveTextContent("Decided: stay near Gion.");
  });

  it("lays the whole conversation out like the AI tool: your words apart from the AI's", async () => {
    const user = userEvent.setup();
    getConversationLinesMock.mockResolvedValue({
      session_id: "ses_1",
      tool: "claude-code",
      lines: [
        { speaker: "you", text: "Decided: stay near Gion." },
        { speaker: "ai", text: "Noted." },
      ],
    });
    renderResults(activity(), [], { conversationHits: [hit] }, "gion");
    await user.click(await screen.findByRole("button", { name: /Decided: stay near Gion/ }));
    const quote = screen.getByTestId("conversation-quote");
    // The three-line preview stays one left-aligned column with who spoke.
    expect(quote.querySelector(".search-quote-lines--chat")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Show all" }));
    await screen.findByText("Noted.");
    const lines = quote.querySelector(".search-quote-lines--chat");
    expect(lines).not.toBeNull();
    expect(screen.getByText("Decided: stay near Gion.", { selector: ".search-quote-text" }).closest("p")).toHaveAttribute("data-speaker", "you");
    expect(screen.getByText("Noted.").closest("p")).toHaveAttribute("data-speaker", "ai");
    // Who spoke is still read out, though the side shows it on screen.
    expect(lines).toHaveTextContent("You");
  });

  it("says so when the conversation is gone from this computer", async () => {
    const user = userEvent.setup();
    getConversationLinesMock.mockRejectedValue(new Error("not found"));
    renderResults(activity(), [], { conversationHits: [hit] }, "gion");
    await user.click(await screen.findByRole("button", { name: /Decided: stay near Gion/ }));
    await user.click(screen.getByRole("button", { name: "Show all" }));
    expect(await screen.findByText("This conversation is no longer on this computer.")).toBeInTheDocument();
  });
});
