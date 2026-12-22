// SPDX-License-Identifier: AGPL-3.0-only
import { fireEvent, render, screen, within } from "@testing-library/react";
import { focusManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { getSpace, getSpaceBrief, listEntities, listIndexedFiles, listMemoriesRich, listPages, skillsFromLibraryEnabled, type Page, type Space } from "../../../lib/tauri";
import SpaceDetail from "../SpaceDetail";
import { SPACE_DETAIL_TEST_COPY } from "./testTranslation";

vi.mock("../../../lib/tauri", () => ({ getSpace: vi.fn(), getSpaceBrief: vi.fn(), listPages: vi.fn(), listIndexedFiles: vi.fn(), listEntities: vi.fn(), listMemoriesRich: vi.fn(), updateSpace: vi.fn(), deleteSpace: vi.fn(), confirmSpace: vi.fn(), skillsFromLibraryEnabled: vi.fn().mockResolvedValue(false), listSpaceRulesSuggestions: vi.fn().mockResolvedValue([]) }));
const a: Space = { id: "stable-a", name: "讀書會", description: "Reading together", suggested: false, starred: false, sort_order: 0, memory_count: 12, entity_count: 6, created_at: 1, updated_at: 1 };
function workspace() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0, refetchOnWindowFocus: false } } });
  const onSelectPage = vi.fn(); const onCreatePage = vi.fn(); const onReviewAll = vi.fn();
  const result = render(<QueryClientProvider client={client}><SpaceDetail copy={SPACE_DETAIL_TEST_COPY} spaceName={a.name} onBack={() => {}} onSelectPage={onSelectPage} onCreatePage={onCreatePage} onReviewAll={onReviewAll} /></QueryClientProvider>);
  return { ...result, onSelectPage, onCreatePage, onReviewAll };
}
const page = (id: string, patch: Partial<Page> = {}): Page => ({ id, title: id, summary: null, space: a.name, last_modified: new Date(0).toISOString(), ...patch } as Page);
beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(getSpace).mockResolvedValue(a);
  vi.mocked(listPages).mockResolvedValue([]);
  vi.mocked(getSpaceBrief).mockResolvedValue(null);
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
        { id: "d", line: "Search fixes DONE 12-20: all checks pass.", raw: true, filled_by_wenlan: false },
        { id: "e", line: "Export NOT DONE: waits for the lead.", raw: true, filled_by_wenlan: false },
      ],
    });
    workspace();
    const brief = await screen.findByRole("region", { name: "Where this stands" });
    expect(within(brief).getByText(/^Worked in wenlan/)).toBeInTheDocument();
    // A line that says it is DONE is not listed as in progress.
    expect(within(brief).getAllByRole("listitem").map((li) => li.textContent)).toEqual(["Finish the review in docs.", "Export NOT DONE: waits for the lead."]);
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
    const result = workspace();
    await screen.findByRole("button", { name: "New page" });
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
    expect(listIndexedFiles).not.toHaveBeenCalled();
    expect(listEntities).not.toHaveBeenCalled(); expect(listMemoriesRich).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "New page" }));
    expect(result.onCreatePage).toHaveBeenCalledExactlyOnceWith(a.name);
  });

  it("UX-SPACE-3 marks a page the AI changed in the last day, not one the person edited", async () => {
    const recent = new Date(Date.now() - 3_600_000).toISOString();
    vi.mocked(listPages).mockResolvedValue([
      page("By AI", { last_modified: recent }),
      page("By me", { last_modified: recent, human_edited_at: Math.floor(Date.now() / 1000) - 3600 }),
      page("Old", { last_modified: new Date(Date.now() - 3 * 86_400_000).toISOString() }),
    ]);
    workspace();
    const ai = (await screen.findByText("By AI")).closest("button")!;
    expect(within(ai).getByText("Updated by AI")).toBeInTheDocument();
    expect(within(screen.getByText("By me").closest("button")!).queryByText("Updated by AI")).not.toBeInTheDocument();
    expect(within(screen.getByText("Old").closest("button")!).queryByText("Updated by AI")).not.toBeInTheDocument();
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
