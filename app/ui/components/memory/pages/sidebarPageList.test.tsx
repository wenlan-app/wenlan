// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import { getPage, getSidebarOrder, knowledgeFoldersList, renamePage, setSidebarOrder, type Page, type SidebarOrder, type Space } from "../../../lib/tauri";
import { ScopeProvider, type ScopeState } from "../team/scope";
import { PageInventoryPanel, clearTreePlaces, type SidebarList } from "./PageInventoryPanel";
import { clearSidebarRankings } from "./useSidebarRows";

const { active, archived } = vi.hoisted(() => ({ active: vi.fn(), archived: vi.fn() }));
vi.mock("./listAllPages", async original => ({ ...await original<typeof import("./listAllPages")>(), listAllActivePages: active, listAllActivePagesExplicitBrowse: active, listAllDraftPages: vi.fn().mockResolvedValue([]), listAllDraftPagesExplicitBrowse: vi.fn().mockResolvedValue([]), listAllArchivedPagesExplicitBrowse: archived }));
vi.mock("../../../lib/tauri", async original => ({
  ...await original<typeof import("../../../lib/tauri")>(),
  getSpaceFolders: vi.fn().mockResolvedValue(null), listSpaces: vi.fn().mockResolvedValue([]),
  knowledgeFoldersList: vi.fn(), getSidebarOrder: vi.fn(), setSidebarOrder: vi.fn(), renamePage: vi.fn(), getPage: vi.fn(),
}));

const page = (id: string, storage_path: string, more: Partial<Page> = {}) => ({ id, title: id, summary: null, content: "", entity_id: null, domain: null, source_memory_ids: [], version: 1, status: "active", created_at: "2026-07-16", last_modified: "2026-07-16", last_compiled: "2026-07-16", storage_path, ...more }) as Page;
const space = (name: string) => ({ id: `id-${name}`, name }) as Space;
const folder = (path: string, kept?: string) => ({ path, name: path.split("/").pop()!, parent_path: path.split("/").slice(0, -1).join("/"), ...(kept ? { kept_by: "space" as const, kept_name: kept } : {}) });
const sidebar = (): SidebarList => ({ spaces: [space("Travel"), space("Empty")], ready: true, onOpenSpace: vi.fn(), onOpenAllSpaces: vi.fn(), onOpenArchived: vi.fn(), onPageRenamed: vi.fn() });
const shell = (props: Partial<React.ComponentProps<typeof PageInventoryPanel>>) => (
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    <PageInventoryPanel fileTree onOpenPage={vi.fn()} onBrowse={vi.fn()} onOpenDraft={vi.fn()} onCreatePage={vi.fn()} {...props} />
  </QueryClientProvider>
);
const rows = () => [...document.querySelectorAll("[data-row]")].map(row => row.getAttribute("data-row"));
const more = () => document.querySelector<HTMLElement>(".notes-inventory-more")!;
const LIST = ["space:id-Empty", "folder:Notes", "space:id-Travel"];

describe("the sidebar's list of Spaces, folders and pages (UX-FIND-4)", () => {
  beforeEach(async () => {
    localStorage.clear(); clearTreePlaces(); clearSidebarRankings();
    await i18n.changeLanguage("en");
    active.mockReset().mockResolvedValue([page("Trip", "Travel/Trip.md", { space: "Travel" }), page("Plan", "Notes/Plan.md"), page("Loose", "Loose.md")]);
    archived.mockReset().mockResolvedValue([]);
    vi.mocked(knowledgeFoldersList).mockReset().mockResolvedValue({ folders: [folder("Travel", "Travel"), folder("Notes"), folder("Notes/B"), folder("Notes/A")], truncated: false });
    // The library, in short: what was saved last is what is read next.
    let kept: SidebarOrder = { shown: null, more: [], inside: {} };
    vi.mocked(getSidebarOrder).mockReset().mockImplementation(async () => kept);
    vi.mocked(setSidebarOrder).mockReset().mockImplementation(async order => kept = order);
  });

  it("lists a Space and its folder as one row, folders in no Space beside them, A to Z", async () => {
    const list = sidebar();
    const { container } = render(shell({ sidebar: list }));
    await waitFor(() => expect(rows()).toEqual(LIST));
    // The Space's name opens its page; the arrow opens the row.
    await userEvent.click(within(container.querySelector<HTMLElement>('[data-row="space:id-Travel"]')!).getByRole("button", { name: "Travel" }));
    expect(list.onOpenSpace).toHaveBeenCalledExactlyOnceWith("id-Travel", "Travel");
    expect(screen.getByRole("button", { name: "Open Trip" })).toBeVisible();
    // A Space with no folder and no pages has nothing to open.
    expect(screen.queryByRole("button", { name: "Expand Empty" })).toBeNull();
  });

  it("ux_you_4 puts About you first in the person's own list, and nowhere on a team's side", async () => {
    const onOpenAboutYou = vi.fn();
    const view = render(shell({ sidebar: { ...sidebar(), onOpenAboutYou } }));
    await userEvent.click(await screen.findByRole("button", { name: "About you" }));
    expect(onOpenAboutYou).toHaveBeenCalledOnce();
    expect(document.querySelector(".notes-list-scroll button")).toHaveTextContent("About you");
    view.unmount();
    render(shell({ sidebar: sidebar() }));
    await waitFor(() => expect(rows()).toEqual(LIST));
    expect(screen.queryByRole("button", { name: "About you" })).toBeNull();
  });

  it("remembers the folders the person opened after a reload", async () => {
    const first = render(shell({ sidebar: sidebar() }));
    await userEvent.click(await screen.findByRole("button", { name: "Expand Notes" }));
    first.unmount(); clearTreePlaces();
    render(shell({ sidebar: sidebar() }));
    expect(await screen.findByRole("button", { name: "Open Plan" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Open Trip" })).toBeNull();
  });

  it("moves a row with Option+Up, keeps it in focus and saves the order", async () => {
    render(shell({ sidebar: sidebar() }));
    const name = await screen.findByRole("button", { name: "Notes" });
    act(() => name.focus());
    fireEvent.keyDown(name, { key: "ArrowUp", altKey: true });
    await waitFor(() => expect(rows()).toEqual([LIST[1], LIST[0], LIST[2]]));
    expect(screen.getByRole("button", { name: "Notes" })).toHaveFocus();
    expect(setSidebarOrder).toHaveBeenCalledExactlyOnceWith({ shown: [LIST[1], LIST[0], LIST[2]], more: [], inside: {} });
  });

  it("puts a row away under More and brings it back from there", async () => {
    render(shell({ sidebar: sidebar() }));
    await userEvent.click(await screen.findByRole("button", { name: "More actions for Notes" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Move to More" }));
    await waitFor(() => expect(rows()).toEqual([LIST[0], LIST[2]]));
    expect(more()).toHaveTextContent("More (1)");
    await userEvent.click(more());
    await userEvent.click(screen.getByRole("button", { name: "More actions for Notes" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Move out of More" }));
    expect(vi.mocked(setSidebarOrder).mock.lastCall?.[0]).toEqual({ shown: [LIST[0], LIST[2], LIST[1]], more: [], inside: {} });
  });

  it("keeps the list it had while Wenlan is away, and says so", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><PageInventoryPanel fileTree onOpenPage={vi.fn()} onBrowse={vi.fn()} onOpenDraft={vi.fn()} onCreatePage={vi.fn()} sidebar={sidebar()}/></QueryClientProvider>);
    await waitFor(() => expect(rows()).toEqual(LIST));
    active.mockRejectedValue(new Error("offline"));
    vi.mocked(knowledgeFoldersList).mockRejectedValueOnce(new Error("offline"));
    await act(() => client.invalidateQueries());
    expect(await screen.findByRole("alert")).toHaveTextContent("Pages couldn't be loaded.");
    expect(screen.queryByText(/Folder browsing is unavailable/)).toBeNull();
    expect(rows()).toEqual(LIST);
    active.mockResolvedValue([page("Trip", "Travel/Trip.md", { space: "Travel" })]);
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });

  it("does not offer moves while the saved order could not be read, so it is never overwritten", async () => {
    vi.mocked(getSidebarOrder).mockRejectedValue(new Error("offline"));
    render(shell({ sidebar: sidebar() }));
    const name = await screen.findByRole("button", { name: "Notes" });
    fireEvent.keyDown(name, { key: "ArrowUp", altKey: true });
    await userEvent.click(screen.getByRole("button", { name: "More actions for Notes" }));
    expect(screen.queryByRole("menuitem", { name: "Move to More" })).toBeNull();
    expect(setSidebarOrder).not.toHaveBeenCalled();
  });

  it("offers a new page on a row, in that folder", async () => {
    const onCreatePage = vi.fn();
    render(shell({ sidebar: sidebar(), onCreatePage }));
    await userEvent.click(await screen.findByRole("button", { name: "New page in Notes" }));
    expect(onCreatePage).toHaveBeenLastCalledWith("Notes", undefined);
    await userEvent.click(screen.getByRole("button", { name: "New page in Travel" }));
    expect(onCreatePage).toHaveBeenLastCalledWith("Travel", "Travel");
  });

  it("renames a page where it stands", async () => {
    const list = sidebar();
    vi.mocked(getPage).mockResolvedValue(page("Plan", "Notes/Plan.md"));
    vi.mocked(renamePage).mockResolvedValue({ ...page("Plan", "Notes/Better plan.md"), title: "Better plan" } as never);
    render(shell({ sidebar: list }));
    await userEvent.click(await screen.findByRole("button", { name: "Expand Notes" }));
    await userEvent.click(screen.getByRole("button", { name: "More actions for Plan" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Rename" }));
    const field = screen.getByRole("textbox");
    expect(field).toHaveValue("Plan");
    await userEvent.clear(field); await userEvent.type(field, "Better plan{Enter}");
    await waitFor(() => expect(list.onPageRenamed).toHaveBeenCalledWith("Plan", "Better plan"));
  });

  it("keeps the way to every Space, and to archived pages when there are any, under More", async () => {
    const list = sidebar();
    archived.mockResolvedValue([page("Old", "Old.md", { status: "archived" })]);
    render(shell({ sidebar: list }));
    await screen.findByRole("button", { name: "Notes" });
    await userEvent.click(more());
    await userEvent.click(await screen.findByRole("button", { name: "Archived pages" }));
    await userEvent.click(screen.getByRole("button", { name: "All Spaces" }));
    expect(list.onOpenArchived).toHaveBeenCalledOnce();
    expect(list.onOpenAllSpaces).toHaveBeenCalledOnce();
  });

  it("says on a closed folder that a page inside didn't update", async () => {
    active.mockResolvedValue([page("Plan", "Notes/Plan.md", { refresh_blocked_reason: "source_unreadable" })]);
    render(shell({ sidebar: sidebar() }));
    expect(await screen.findByRole("img", { name: "A page here didn't update" })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Expand Notes" }));
    expect(screen.queryByRole("img", { name: "A page here didn't update" })).toBeNull();
  });

  it("makes each move on what the library holds by then, not on what this window read", async () => {
    render(shell({ sidebar: sidebar() }));
    const name = await screen.findByRole("button", { name: "Notes" });
    // Meanwhile another window put Travel first.
    vi.mocked(getSidebarOrder).mockResolvedValue({ shown: [LIST[2], LIST[0], LIST[1]], more: [], inside: { Notes: ["B", "A"] } });
    fireEvent.keyDown(name, { key: "ArrowUp", altKey: true });
    await waitFor(() => expect(setSidebarOrder).toHaveBeenCalledExactlyOnceWith({ shown: [LIST[2], LIST[1], LIST[0]], more: [], inside: { Notes: ["B", "A"] } }));
    await waitFor(() => expect(rows()).toEqual([LIST[2], LIST[1], LIST[0]]));
  });

  it("UX-SIGN-16 shows a move made on another computer while the window stays open", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      render(shell({ sidebar: sidebar() }));
      await screen.findByRole("button", { name: "Notes" });
      const moved = [LIST[2], LIST[0], LIST[1]];
      vi.mocked(getSidebarOrder).mockResolvedValue({ shown: moved, more: [], inside: {} });
      await act(async () => { await vi.advanceTimersByTimeAsync(15_000); });
      await waitFor(() => expect(rows()).toEqual(moved));
    } finally {
      vi.useRealTimers();
    }
  });

  it("drags a row between two others, onto More, and a folder only among those beside it, there too", async () => {
    render(shell({ sidebar: sidebar() }));
    await userEvent.click(await screen.findByRole("button", { name: "Expand Notes" }));
    const at = (id: string) => document.querySelector<HTMLElement>(`[data-row="${id}"] > .notes-inventory-collection-row`)!;
    const dataTransfer = { setData: vi.fn(), getData: () => "", types: ["application/x-wenlan-row"], effectAllowed: "", dropEffect: "" };
    const drag = (from: string, over: HTMLElement) => {
      fireEvent.dragStart(at(from), { dataTransfer });
      fireEvent.dragOver(over, { dataTransfer });
      const line = document.querySelector("[data-drop-line]")?.getAttribute("data-row") ?? null;
      fireEvent.drop(over, { dataTransfer });
      return line;
    };
    // jsdom has no layout: every drop is on a row's lower half, so after it.
    expect(drag(LIST[0], at(LIST[2]))).toBe(LIST[2]);
    await waitFor(() => expect(rows().filter(row => row?.includes(":"))).toEqual([LIST[1], LIST[2], LIST[0]]));
    // Never inside another row, whatever it is dropped on.
    expect(drag(LIST[2], at("A"))).toBe(LIST[1]);
    expect(drag("A", at(LIST[2]))).toBeNull();
    drag(LIST[1], more());
    await waitFor(() => expect(more()).toHaveTextContent("More (1)"));
    await userEvent.click(more());
    expect(drag("A", at("B"))).toBe("B");
    await waitFor(() => expect(vi.mocked(setSidebarOrder).mock.lastCall?.[0]).toMatchObject({ more: [LIST[1]], inside: { Notes: ["B", "A"] } }));
  });

  it("on a team's side lists its Spaces once, each with its own folder, and offers writing only where the person may", async () => {
    active.mockResolvedValue([page("Brief", "Acme/design/Brief.md", { space: "design" }), page("Log", "Acme/ops/Log.md", { space: "ops" })]);
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [{ path: "Acme", name: "Acme", parent_path: "", kept_by: "team", kept_name: "Acme" }, folder("Acme/design", "design"), folder("Acme/ops", "ops"), folder("Acme/ops/New", "New")], truncated: false });
    const team = { key: "team:t1", name: "Acme" };
    const scope = { teams: [team], team, setScope: () => {}, teamSpaces: new Set(["design", "ops"]), inScope: () => true, teamWritable: ["design"], blocked: false, teamData: { ready: true, error: false, retry: vi.fn(), shares: { shares: [] } } } as unknown as ScopeState;
    render(<ScopeProvider value={scope}>{shell({ sidebar: { ...sidebar(), spaces: [space("design"), space("ops")] } })}</ScopeProvider>);
    await waitFor(() => expect(rows()).toEqual(["space:id-design", "space:id-ops"]));
    await userEvent.click(screen.getByRole("button", { name: "Expand design" }));
    expect(screen.getByRole("button", { name: "Open Brief" })).toBeVisible();
    expect(screen.getByRole("button", { name: "New page in design" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "New page in ops" })).toBeNull();
    // A folder with no page yet shows inside its Space.
    await userEvent.click(screen.getByRole("button", { name: "Expand ops" }));
    expect(screen.getByRole("button", { name: "New" })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "More actions for ops" }));
    expect(screen.getAllByRole("menuitem").map(item => item.textContent)).toEqual(["Move to More"]);
  });

  it("drops a page on a folder or among the pages in none, never on More or its other rows", async () => {
    render(shell({ sidebar: sidebar() }));
    await userEvent.click(await screen.findByRole("button", { name: "Expand Notes" }));
    const dataTransfer = { setData: vi.fn(), getData: () => "", types: ["application/x-wenlan-page"], effectAllowed: "", dropEffect: "" };
    await userEvent.click(more());
    fireEvent.dragStart(screen.getByRole("button", { name: "Open Plan" }), { dataTransfer });
    const takes = (over: Element) => !fireEvent.dragOver(over, { dataTransfer });
    expect(takes(more())).toBe(false);
    expect(takes(screen.getByRole("button", { name: "All Spaces" }))).toBe(false);
    expect(takes(screen.getByRole("button", { name: "Open Loose" }))).toBe(true);
  });

  it("gives the folders of Rules and Skills no second row, and keeps the keyboard on a row moved from its menu", async () => {
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [{ ...folder("Rules"), kept_by: "section" }, folder("Notes"), folder("Notes/A", "A"), folder("Notes/B", "B")], truncated: false });
    render(shell({ sidebar: sidebar() }));
    await waitFor(() => expect(rows()).toEqual(LIST));
    await userEvent.click(screen.getByRole("button", { name: "More actions for Notes" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Move to More" }));
    await waitFor(() => expect(more()).toHaveFocus());
    await userEvent.click(more());
    await userEvent.click(screen.getByRole("button", { name: "More actions for Notes" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Move out of More" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Notes" })).toHaveFocus());
  });

  it("opens a Space to its pages where Spaces keep no folders, and lists those nowhere else", async () => {
    active.mockResolvedValue([page("Trip", "trip.md", { space: "Travel" }), page("Loose", "loose.md"), page("Plan", "Notes/Plan.md", { space: "Travel" })]);
    vi.mocked(knowledgeFoldersList).mockResolvedValue({ folders: [folder("Notes")], truncated: false });
    const list = sidebar();
    const { container, rerender } = render(shell({ sidebar: list }));
    await waitFor(() => expect(rows()).toEqual(LIST));
    expect(screen.queryByRole("button", { name: "Open Trip" })).toBeNull();
    expect(screen.getByRole("button", { name: "Open Loose" })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Travel" }));
    expect(list.onOpenSpace).toHaveBeenCalledExactlyOnceWith("id-Travel", "Travel");
    const travel = within(container.querySelector<HTMLElement>('[data-row="space:id-Travel"]')!);
    expect(travel.getByRole("button", { name: "Open Trip" })).toBeVisible();
    // A page the person put in a folder stays in that folder.
    expect(travel.queryByRole("button", { name: "Open Plan" })).toBeNull();
    await userEvent.click(travel.getByRole("button", { name: "Collapse Travel" }));
    await userEvent.click(more());
    await userEvent.type(screen.getByRole("searchbox"), "trip");
    await waitFor(() => expect(rows()).toEqual(["space:id-Travel"]));
    expect(screen.getByRole("button", { name: "Open Trip" })).toBeVisible();
    // Opened from elsewhere, the page shows where it stands.
    await userEvent.clear(screen.getByRole("searchbox"));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Open Trip" })).toBeNull());
    rerender(shell({ sidebar: list, currentPageId: "Trip" }));
    expect(await screen.findByRole("button", { name: "Open Trip" })).toHaveAttribute("aria-current", "page");
  });

  it("looks through the whole list with the filter under More, also what stands above it", async () => {
    render(shell({ sidebar: sidebar() }));
    await waitFor(() => expect(rows()).toEqual(LIST));
    await userEvent.click(more());
    await userEvent.type(screen.getByRole("searchbox"), "plan");
    await waitFor(() => expect(rows()).toEqual(["folder:Notes"]));
    expect(screen.getByRole("button", { name: "Open Plan" })).toBeVisible();
    await userEvent.clear(screen.getByRole("searchbox"));
    await waitFor(() => expect(rows()).toEqual(LIST));
  });
});
