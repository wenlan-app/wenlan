// SPDX-License-Identifier: AGPL-3.0-only
import { fireEvent, render, screen, within } from "@testing-library/react";
import { focusManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { getSpace, getSpaceBrief, listEntities, listIndexedFiles, listMemoriesRich, listPages, listShares, skillsFromLibraryEnabled, type MemoryItem, type Page, type SharedStatus, type Space } from "../../../lib/tauri";
import SpaceDetail from "../SpaceDetail";
import { SPACE_DETAIL_TEST_COPY } from "./testTranslation";

vi.mock("../../../lib/tauri", () => ({ getSpace: vi.fn(), getSpaceBrief: vi.fn(), listPages: vi.fn(), listIndexedFiles: vi.fn(), listEntities: vi.fn(), listMemoriesRich: vi.fn(), listShares: vi.fn(), updateSpace: vi.fn(), deleteSpace: vi.fn(), confirmSpace: vi.fn(), skillsFromLibraryEnabled: vi.fn().mockResolvedValue(false), listSpaceRulesSuggestions: vi.fn().mockResolvedValue([]) }));
const a: Space = { id: "stable-a", name: "讀書會", description: "Reading together", suggested: false, starred: false, sort_order: 0, memory_count: 12, entity_count: 6, created_at: 1, updated_at: 1 };
function workspace() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0, refetchOnWindowFocus: false } } });
  const onSelectPage = vi.fn(); const onCreatePage = vi.fn(); const onReviewAll = vi.fn(); const onOpenMemory = vi.fn();
  const result = render(<QueryClientProvider client={client}><SpaceDetail copy={SPACE_DETAIL_TEST_COPY} spaceName={a.name} onBack={() => {}} onSelectPage={onSelectPage} onCreatePage={onCreatePage} onReviewAll={onReviewAll} onOpenMemory={onOpenMemory} /></QueryClientProvider>);
  return { ...result, onSelectPage, onCreatePage, onReviewAll, onOpenMemory };
}
const page = (id: string, patch: Partial<Page> = {}): Page => ({ id, title: id, summary: null, space: a.name, last_modified: new Date(0).toISOString(), ...patch } as Page);
beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(getSpace).mockResolvedValue(a);
  vi.mocked(listPages).mockResolvedValue([]);
  vi.mocked(getSpaceBrief).mockResolvedValue(null);
  vi.mocked(listMemoriesRich).mockResolvedValue([]);
  vi.mocked(listShares).mockResolvedValue([]);
  vi.mocked(skillsFromLibraryEnabled).mockResolvedValue(false);
});
describe("A Space's page", () => {
  it("UX-SPACE-1 UX-HAND-3 opens with the Brief and labels Wenlan's unconfirmed fill", async () => {
    vi.mocked(getSpaceBrief).mockResolvedValue({
      summary: "可信度修正都合併了。",
      handed_off_at: Math.floor(Date.now() / 1000) - 7200,
      active: ["一", "二", "三", "四", "五"].map((line, i) => ({ id: `i${i}`, line, raw: false, filled_by_wenlan: i === 0 })),
    });
    workspace();
    const brief = await screen.findByRole("region", { name: "Where this stands" });
    expect(within(brief).getByText("可信度修正都合併了。")).toBeInTheDocument();
    expect(within(brief).getByText(/^Last handoff /)).toBeInTheDocument();
    expect(within(brief).getAllByRole("listitem").map((li) => li.textContent)).toEqual(["一Filled in by Wenlan · not confirmed", "二", "三"]);
    expect(within(brief).getByText("Filled in by Wenlan · not confirmed")).toBeInTheDocument();
    fireEvent.click(within(brief).getByRole("button", { name: "2 more" }));
    expect(within(brief).getAllByRole("listitem")).toHaveLength(5);
    fireEvent.click(within(brief).getByRole("button", { name: "Show less" }));
    expect(within(brief).getAllByRole("listitem")).toHaveLength(3);
    expect(getSpaceBrief).toHaveBeenCalledWith(a.name);
  });

  it("UX-SPACE-1 shows the lines as the daemon cleaned them, each once", async () => {
    vi.mocked(getSpaceBrief).mockResolvedValue({
      summary: "Worked in wenlan. Skills page as tiles with tool filters.",
      handed_off_at: Math.floor(Date.now() / 1000) - 60,
      active: [
        { id: "a", line: "Finish the review in docs.", raw: true, filled_by_wenlan: false },
        { id: "b", line: "Skills page as tiles with tool filters", raw: false, filled_by_wenlan: false },
        { id: "c", line: "Finish the review in docs.", raw: true, filled_by_wenlan: false },
      ],
    });
    workspace();
    const brief = await screen.findByRole("region", { name: "Where this stands" });
    expect(within(brief).getByText(/^Worked in wenlan/)).toBeInTheDocument();
    expect(within(brief).getAllByRole("listitem").map((li) => li.textContent)).toEqual(["Finish the review in docs."]);
  });

  it("UX-SPACE-1 says when an AI tool last handed off, also without a summary", async () => {
    vi.mocked(getSpaceBrief).mockResolvedValue({
      summary: null,
      handed_off_at: Math.floor(Date.now() / 1000) - 7200,
      active: [{ id: "a", line: "Finish the review", raw: true, filled_by_wenlan: false }],
    });
    workspace();
    const brief = await screen.findByRole("region", { name: "Where this stands" });
    expect(within(brief).getByText(/^Last handoff /)).toBeInTheDocument();
    expect(within(brief).getAllByRole("listitem")).toHaveLength(1);
  });

  it("UX-SPACE-1 a Space with no Brief is its pages alone", async () => {
    vi.mocked(listPages).mockResolvedValue([page("Reading list")]);
    workspace();
    expect(await screen.findByText("Reading list")).toBeInTheDocument();
    expect(screen.queryByTestId("space-brief")).not.toBeInTheDocument();
  });

  it("UX-SPACE-1 refreshes the Brief while its Space page stays open", async () => {
    vi.mocked(getSpaceBrief)
      .mockResolvedValueOnce({ summary: "Before handoff", handed_off_at: 10, active: [] })
      .mockResolvedValue({ summary: "After handoff", handed_off_at: 20, active: [] });
    workspace();
    expect(await screen.findByText("Before handoff")).toBeInTheDocument();

    focusManager.setFocused(false);
    focusManager.setFocused(true);
    try {
      expect(await screen.findByText("After handoff")).toBeInTheDocument();
      expect(getSpaceBrief).toHaveBeenCalledTimes(2);
    } finally {
      focusManager.setFocused(undefined);
    }
  });

  it("UX-SPACE-3 has no Pages/Sources tabs and never loads sources, memories or topics", async () => {
    vi.mocked(listPages).mockResolvedValue([page("Reading list")]);
    const result = workspace();
    await screen.findByText("Reading list");
    await screen.findByRole("button", { name: "New page" });
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
    expect(listIndexedFiles).not.toHaveBeenCalled();
    expect(listEntities).not.toHaveBeenCalled(); expect(listMemoriesRich).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "New page" }));
    expect(result.onCreatePage).toHaveBeenCalledExactlyOnceWith(a.name);
  });

  it("UX-SPACE-3 marks a page the AI changed in the last day, not one the person edited or moved", async () => {
    const recent = new Date(Date.now() - 3_600_000).toISOString();
    vi.mocked(listPages).mockResolvedValue([
      page("By AI", { last_modified: recent }),
      page("By me", { last_modified: recent, human_edited_at: Math.floor(Date.now() / 1000) - 3600 }),
      page("Old", { last_modified: new Date(Date.now() - 3 * 86_400_000).toISOString() }),
      page("Moved", { last_modified: recent, last_edited_by: "space_move" }),
    ]);
    workspace();
    const ai = (await screen.findByText("By AI")).closest("button")!;
    expect(within(ai).getByText("Updated by AI")).toBeInTheDocument();
    expect(within(screen.getByText("By me").closest("button")!).queryByText("Updated by AI")).not.toBeInTheDocument();
    expect(within(screen.getByText("Old").closest("button")!).queryByText("Updated by AI")).not.toBeInTheDocument();
    expect(within(screen.getByText("Moved").closest("button")!).queryByText("Updated by AI")).not.toBeInTheDocument();
  });

  it("keeps review only in the overflow menu", async () => {
    const result = workspace();
    const more = await screen.findByRole("button", { name: `Actions for ${a.name}` });
    more.focus(); fireEvent.keyDown(more, { key: "ArrowDown" });
    expect(await screen.findByRole("menuitem", { name: "Review page changes" })).toHaveFocus();
    fireEvent.click(screen.getByRole("menuitem", { name: "Review page changes" }));
    expect(result.onReviewAll).toHaveBeenCalledExactlyOnceWith();
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });
});

const save = (id: string, patch: Partial<MemoryItem> = {}) => ({
  source_id: id, title: id, content: `Saved ${id}`, source_agent: "claude-code", last_modified: 1, ...patch,
}) as MemoryItem;

describe("UX-SPACE-5 a Space with no page yet shows what was saved in it", () => {
  it("shows five in their own words with the tool, the rest on Show more, and opens one", async () => {
    vi.mocked(listMemoriesRich).mockResolvedValue([
      save("a"), save("b", { source_agent: "codex" }), save("c", { source_agent: null }),
      ...Array.from({ length: 30 }, (_, i) => save(`n${i}`)),
    ]);
    const { onOpenMemory } = workspace();
    const region = await screen.findByRole("region", { name: "Saved here" });
    const lines = () => within(region).getAllByRole("listitem").map((line) => line.textContent);
    expect(lines()).toEqual([
      "Saved a saved from Claude Code", "Saved b saved from Codex", "Saved c ", "Saved n0 saved from Claude Code", "Saved n1 saved from Claude Code",
    ]);
    expect(screen.getByRole("heading", { name: "Saved here" })).toBeInTheDocument();
    expect(screen.queryByText("No pages yet")).not.toBeInTheDocument();
    fireEvent.click(within(region).getByRole("button", { name: "Show more" }));
    await vi.waitFor(() => expect(lines()).toHaveLength(25));
    fireEvent.click(within(region).getByRole("button", { name: "Show more" }));
    await vi.waitFor(() => expect(lines()).toHaveLength(33));
    expect(within(region).queryByRole("button", { name: "Show more" })).not.toBeInTheDocument();
    fireEvent.click(within(region).getByRole("button", { name: /^Saved b/ }));
    expect(onOpenMemory).toHaveBeenCalledWith("b");
    expect(vi.mocked(listMemoriesRich).mock.calls[0][0]).toBe(a.name);
  });

  it("leaves out what waits on hold, was replaced, or is raw chat text, and then says there is nothing", async () => {
    vi.mocked(listMemoriesRich).mockResolvedValue([
      save("held", { on_hold: "waiting" }), save("old", { is_archived: true }), save("file", { source_agent: "folder" }), save("vault", { source_agent: "obsidian" }), save("mate", { source_agent: "claude-code@team.mem_1" }),
      save("chat", { conversation_text: true }), save("recap", { is_recap: true }),
    ]);
    workspace();
    expect(await screen.findByText("No pages yet")).toBeInTheDocument();
    expect(await screen.findByRole("heading", { name: "Pages" })).toBeInTheDocument();
    expect(screen.queryByText(/^Saved/)).not.toBeInTheDocument();
  });

  it("shows nothing of it in a Space shared with other people, or before that is known", async () => {
    vi.mocked(listMemoriesRich).mockResolvedValue([save("a")]);
    vi.mocked(listShares).mockResolvedValue([{ kind: "space", target: ` ${a.name}`, name: a.name, members: [] } as unknown as SharedStatus]);
    const shared = workspace();
    expect(await screen.findByText("No pages yet")).toBeInTheDocument();
    await vi.waitFor(() => expect(listShares).toHaveBeenCalled());
    expect(screen.queryByText(/^Saved/)).not.toBeInTheDocument();
    shared.unmount();
    vi.mocked(listShares).mockReturnValue(new Promise(() => {}));
    workspace();
    expect(await screen.findByRole("status")).toBeInTheDocument();
    expect(screen.queryByText("No pages yet")).not.toBeInTheDocument();
    expect(listMemoriesRich).not.toHaveBeenCalled();
  });

  it("reads further back past a big chat import, and Show more always brings more", async () => {
    const rows = [...Array.from({ length: 250 }, (_, i) => save(`turn${i}`, { conversation_text: true })), ...Array.from({ length: 7 }, (_, i) => save(`s${i}`))];
    vi.mocked(listMemoriesRich).mockImplementation(async (_space, _type, _confirmed, limit) => rows.slice(0, limit));
    workspace();
    const region = await screen.findByRole("region", { name: "Saved here" });
    expect(within(region).getAllByRole("listitem")).toHaveLength(5);
    fireEvent.click(within(region).getByRole("button", { name: "Show more" }));
    await vi.waitFor(() => expect(within(region).getAllByRole("listitem")).toHaveLength(7));
    expect(within(region).getAllByRole("button")[5]).toHaveFocus();
    expect(within(region).queryByRole("button", { name: "Show more" })).not.toBeInTheDocument();
  });

  it.each([["the saves", listMemoriesRich], ["who shares it", listShares]] as const)("says it couldn't load %s, with Retry, instead of \"No pages yet\"", async (_what, request) => {
    if (request === listShares) vi.mocked(listMemoriesRich).mockResolvedValue([save("a")]);
    vi.mocked(request).mockRejectedValue(new Error("offline"));
    workspace();
    const alert = await screen.findByRole("alert");
    expect(screen.queryByText("No pages yet")).not.toBeInTheDocument();
    if (request === listShares) vi.mocked(listShares).mockResolvedValue([]); else vi.mocked(listMemoriesRich).mockResolvedValue([save("a")]);
    fireEvent.click(within(alert).getByRole("button"));
    expect(await screen.findByText("Saved a")).toBeInTheDocument();
  });

  it("gives its place to the pages once there is one", async () => {
    vi.mocked(listPages).mockResolvedValue([page("First page")]);
    vi.mocked(listMemoriesRich).mockResolvedValue([save("a")]);
    workspace();
    expect(await screen.findByText("First page")).toBeInTheDocument();
    expect(screen.queryByText(/^Saved/)).not.toBeInTheDocument();
    expect(listMemoriesRich).not.toHaveBeenCalled();
  });
});
