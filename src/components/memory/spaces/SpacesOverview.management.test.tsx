import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { i18n } from "../../../i18n";
import { createSpacesOverviewLabels } from "../navigation/copy";
import { labels, makeSpace, renderOverview } from "./SpacesOverview.testUtils";

const api = vi.hoisted(() => ({
  listSpaces: vi.fn(),
  listPages: vi.fn(),
  teamLibrarySpaces: vi.fn(),
  createSpace: vi.fn(),
  updateSpace: vi.fn(),
  deleteSpace: vi.fn(),
  confirmSpace: vi.fn(),
  reorderSpace: vi.fn(),
  toggleSpaceStarred: vi.fn(),
  teamJoinedLibrary: vi.fn(),
  listShares: vi.fn(),
}));

vi.mock("../../../lib/tauri", () => api);

const work = makeSpace({ id: "work", name: "Work", sort_order: 0 });
const personal = makeSpace({ id: "personal", name: "Personal", sort_order: 1 });
const starred = makeSpace({ id: "starred", name: "Starred", starred: true, sort_order: 0 });
const suggested = makeSpace({
  id: "suggested",
  name: "Suggested",
  description: "Suggested description",
  suggested: true,
});

describe("SpacesOverview management", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    api.listSpaces.mockResolvedValue([work, personal, starred, suggested]);
    api.listPages.mockResolvedValue([]);
    api.updateSpace.mockResolvedValue(work);
    api.confirmSpace.mockResolvedValue(undefined);
    api.deleteSpace.mockResolvedValue(undefined);
    api.listShares.mockResolvedValue([]);
    api.reorderSpace.mockResolvedValue(undefined);
    api.toggleSpaceStarred.mockResolvedValue(true);
  });

  it.each(["rows", "cards"] as const)("keeps read-only member %s navigable without management controls", async (lens) => {
    const onSelectSpace = vi.fn();
    renderOverview({ onSelectSpace }, undefined, {
      lens,
      teamAccess: { member: true, canEdit: () => false, writable: [], canWriteAnywhere: false, teamLibrary: false },
    });
    const item = await screen.findByTestId(`space-${lens === "rows" ? "row" : "card"}-work`);
    expect(within(item).queryByRole("button", { name: labels.actionsFor("Work") })).not.toBeInTheDocument();
    expect(within(item).queryByRole("button", { name: labels.dragSpace("Work") })).not.toBeInTheDocument();
    fireEvent.click(within(item).getByRole("button", { name: lens === "rows" ? "Work" : /Open Work/ }));
    expect(onSelectSpace).toHaveBeenCalledWith("Work");
  });

  it("does not offer suggestion mutations to a read-only member", async () => {
    renderOverview({}, undefined, {
      teamAccess: { member: true, canEdit: () => false, writable: [], canWriteAnywhere: false, teamLibrary: false },
    });
    const row = await screen.findByTestId("space-row-suggested");
    expect(within(row).queryByRole("button", { name: labels.keep, hidden: true })).not.toBeInTheDocument();
    expect(within(row).queryByRole("button", { name: labels.discard, hidden: true })).not.toBeInTheDocument();
  });

  it("opens row detail and maps Suggested Keep and Discard directly", async () => {
    // Given a mixed inventory
    const onSelectSpace = vi.fn();
    renderOverview({ onSelectSpace });
    await screen.findByTestId("space-row-suggested");

    // When the row and its decision actions are used
    fireEvent.click(screen.getByRole("button", { name: "Work" }));
    const suggestedRow = screen.getByTestId("space-row-suggested");
    fireEvent.click(within(suggestedRow).getByRole("button", { name: labels.keep }));
    await waitFor(() => expect(api.confirmSpace).toHaveBeenCalledWith("Suggested"));
    await waitFor(() => expect(within(suggestedRow).getByRole("button", { name: labels.discard })).toBeEnabled());
    fireEvent.click(within(suggestedRow).getByRole("button", { name: labels.discard }));

    // Then navigation and direct command mapping are preserved without confirmation
    expect(onSelectSpace).toHaveBeenCalledWith("Work");
    await waitFor(() => expect(api.deleteSpace).toHaveBeenCalledWith("Suggested"));
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("keeps suggestions in the header above a long confirmed inventory", async () => {
    vi.setSystemTime(new Date("2026-07-10T12:00:00Z"));
    api.listSpaces.mockResolvedValue([
      { ...work, memory_count: 44, updated_at: 1_720_569_600 },
      ...Array.from({ length: 79 }, (_, index) => ({ ...work, id: `confirmed-${index}`, name: `Project ${index}` })),
      suggested,
    ]);
    api.listPages.mockResolvedValue([
      { id: "page-1", title: "One", space: "Work", domain: null },
      { id: "page-2", title: "Two", space: null, domain: "Work" },
      { id: "page-3", title: "Legacy", domain: "Work" },
    ]);

    renderOverview();
    const summary = await screen.findByText(`${labels.suggestedHeading} (1)`);
    const suggestedSection = summary.closest("details")!;
    expect(suggestedSection).not.toHaveAttribute("open");
    const inventorySection = screen.getByRole("region", { name: labels.confirmedHeading });
    const workRow = screen.getByTestId("space-row-work");

    expect(
      suggestedSection.compareDocumentPosition(inventorySection) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(within(suggestedSection).getByText("Suggested description")).toBeInTheDocument();
    fireEvent.click(summary);
    expect(suggestedSection).toHaveAttribute("open");
    fireEvent.keyDown(summary, { key: "Escape" });
    expect(suggestedSection).not.toHaveAttribute("open");
    expect(summary).toHaveFocus();
    fireEvent.click(summary);
    fireEvent.pointerDown(inventorySection);
    expect(suggestedSection).not.toHaveAttribute("open");
    expect(within(inventorySection).queryByRole("heading", { name: labels.confirmedHeading })).not.toBeInTheDocument();
    expect(within(document.querySelector(".spaces-overview-header") as HTMLElement).getByLabelText(labels.filterLabel)).toBeInTheDocument();
    expect(within(inventorySection).queryByRole("columnheader")).not.toBeInTheDocument();
    expect(within(workRow).getByTestId("space-pages")).toHaveTextContent(/2 pages?/i);
    expect(within(workRow).queryByTestId("space-memories")).not.toBeInTheDocument();
    expect(within(workRow).queryByTestId("space-updated")).not.toBeInTheDocument();
  });

  it("omits the Suggested section when no suggestions match", async () => {
    api.listSpaces.mockResolvedValue([work]);

    renderOverview();

    await screen.findByTestId("space-row-work");
    expect(screen.queryByRole("region", { name: /Suggested/ })).not.toBeInTheDocument();
    expect(screen.queryByText(labels.noSuggestions)).not.toBeInTheDocument();
  });

  it.each(["en", "zh-Hans", "zh-Hant"] as const)(
    "renders one localized self-labelled page count in %s",
    async (locale) => {
      // Given one confirmed space and labels built from the selected locale
      api.listSpaces.mockResolvedValue([work]);
      await i18n.changeLanguage(locale);
      const localizedLabels = createSpacesOverviewLabels(i18n.getFixedT(locale));

      // When the overview renders its responsive row metadata
      renderOverview({ labels: localizedLabels });
      const inventory = await screen.findByRole("region", {
        name: localizedLabels.confirmedHeading,
      });
      const row = screen.getByTestId("space-row-work");

      // Then the single responsive count uses the localized note count and no table header remains
      const count = i18n.getFixedT(locale)("spaces.overview.card.pages", { count: 0 });
      expect(within(inventory).queryByRole("columnheader")).not.toBeInTheDocument();
      expect(within(row).getByTestId("space-pages")).toHaveTextContent(count);
      expect(within(row).queryByTestId("space-mobile-pages")).not.toBeInTheDocument();
      expect(within(row).queryByTestId("space-mobile-memories")).not.toBeInTheDocument();
      expect(within(row).queryByTestId("space-mobile-updated")).not.toBeInTheDocument();
    },
  );

  it("says teammates lose access when the Space is hosted for a team", async () => {
    api.listShares.mockResolvedValue([{ kind: "space", target: "Work", folder: "/tmp/f", hosted: true, member_id: "m", member_name: "Me", members: [] }]);
    renderOverview({}, undefined, { lens: "rows" });
    await screen.findByRole("button", { name: labels.actionsFor("Work") });
    await waitFor(() => expect(api.listShares).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 20));
    fireEvent.click(screen.getByRole("button", { name: labels.actionsFor("Work") }));
    fireEvent.click(screen.getByRole("menuitem", { name: labels.delete }));
    expect(await within(screen.getByRole("alertdialog")).findByText(`${labels.deleteQuestion("Work")} ${labels.deleteHostedNote}`)).toBeInTheDocument();
    fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: labels.cancel }));
    // A Space nobody else uses keeps the short question.
    fireEvent.click(await screen.findByRole("button", { name: labels.actionsFor("Personal") }));
    fireEvent.click(screen.getByRole("menuitem", { name: labels.delete }));
    expect(within(screen.getByRole("alertdialog")).getByText(labels.deleteQuestion("Personal"))).toBeInTheDocument();
  });

  it("supports star, rename Enter/Escape, and explicit confirmed delete", async () => {
    // Given a confirmed row menu
    renderOverview();
    await screen.findByText("Work");
    const actions = screen.getByRole("button", { name: labels.actionsFor("Work") });

    // When Star is selected
    fireEvent.click(actions);
    fireEvent.click(screen.getByRole("menuitem", { name: labels.star }));
    await waitFor(() => expect(api.toggleSpaceStarred).toHaveBeenCalledWith("Work"));
    await waitFor(() => expect(actions).toBeEnabled());

    // When rename is cancelled and then submitted
    fireEvent.click(actions);
    fireEvent.click(screen.getByRole("menuitem", { name: labels.rename }));
    const renameInput = screen.getByLabelText(labels.nameLabel);
    fireEvent.change(renameInput, { target: { value: "Ignored" } });
    fireEvent.keyDown(renameInput, { key: "Escape" });
    expect(api.updateSpace).not.toHaveBeenCalled();
    const actionsAfterCancel = screen.getByRole("button", { name: labels.actionsFor("Work") });
    fireEvent.click(actionsAfterCancel);
    fireEvent.click(screen.getByRole("menuitem", { name: labels.rename }));
    fireEvent.change(screen.getByLabelText(labels.nameLabel), { target: { value: "  Studio  " } });
    fireEvent.keyDown(screen.getByLabelText(labels.nameLabel), { key: "Enter" });
    await waitFor(() => expect(api.updateSpace).toHaveBeenCalledWith("Work", "Studio", "Projects and planning"));

    // When Delete is selected, the API waits for explicit confirmation
    // updateSpace having been *called* is not the row being back: the editor stays
    // mounted and disabled until the mutation settles, so querying the trigger
    // straight after the waitFor above raced the pending state.
    await waitFor(() =>
      expect(screen.getByRole("button", { name: labels.actionsFor("Work") })).toBeEnabled(),
    );
    fireEvent.click(screen.getByRole("button", { name: labels.actionsFor("Work") }));
    fireEvent.click(screen.getByRole("menuitem", { name: labels.delete }));
    expect(api.deleteSpace).not.toHaveBeenCalled();
    fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: labels.delete }));
    await waitFor(() => expect(api.deleteSpace).toHaveBeenCalledWith("Work"));
  });

  it("restores focus to the menu trigger when Escape closes the menu", async () => {
    // Given an open row menu
    renderOverview();
    await screen.findByText("Work");
    const trigger = screen.getByRole("button", { name: labels.actionsFor("Work") });
    fireEvent.click(trigger);
    expect(screen.getByRole("menu")).toBeInTheDocument();

    // When Escape is pressed inside the menu
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });

    // Then the menu closes and focus returns to its trigger
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it("routes keyboard and pointer moves through the same within-group reorder command", async () => {
    // Given ordered starred and unstarred groups
    renderOverview();
    await screen.findByText("Work");

    // When moving Personal up from its drag handle's keyboard
    fireEvent.keyDown(screen.getByRole("button", { name: labels.dragSpace("Personal") }), { key: "ArrowUp" });
    await waitFor(() => expect(api.reorderSpace).toHaveBeenCalledWith("Personal", 0));
    await waitFor(() => expect(screen.getByRole("button", { name: labels.actionsFor("Personal") })).toBeEnabled());

    // When dragging Work onto Personal
    const workRow = screen.getByTestId("space-row-work");
    const personalRow = screen.getByTestId("space-row-personal");
    const workWrap = workRow.parentElement!;
    const personalWrap = personalRow.parentElement!;
    const rowRect = (top: number) => ({ x: 0, y: top, top, left: 0, right: 400, bottom: top + 64, width: 400, height: 64, toJSON: () => ({}) }) as DOMRect;
    vi.spyOn(workWrap, "getBoundingClientRect").mockReturnValue(rowRect(0));
    vi.spyOn(personalWrap, "getBoundingClientRect").mockReturnValue(rowRect(70));
    vi.spyOn(workWrap.parentElement!, "getBoundingClientRect").mockReturnValue({ ...rowRect(0), bottom: 134, height: 134 });
    fireEvent.pointerDown(within(workRow).getByRole("button", { name: labels.dragSpace("Work") }), { pointerId: 22, pointerType: "mouse", button: 0, isPrimary: true, clientY: 20 });
    fireEvent.pointerMove(window, { pointerId: 22, clientX: 10, clientY: 30 });
    fireEvent.pointerUp(window, { pointerId: 22, clientX: 10, clientY: 100 });

    // Then the same API path receives the target order, while group boundary moves stay disabled
    await waitFor(() => expect(api.reorderSpace).toHaveBeenLastCalledWith("Work", 1));
    // Same race as above: the reorder call lands before the row leaves its
    // pending state, and a click on a disabled trigger opens no menu.
    await waitFor(() =>
      expect(screen.getByRole("button", { name: labels.actionsFor("Work") })).toBeEnabled(),
    );
    fireEvent.click(screen.getByRole("button", { name: labels.actionsFor("Work") }));
    // Reordering is drag only: the menu carries no move up / move down.
    expect((await screen.findAllByRole("menuitem")).map((item) => item.textContent)).toEqual([labels.star, labels.rename, labels.delete]);
  });

  it("isolates pending and error state to the affected row and invalidates dependent data", async () => {
    // Given a Keep request that remains pending while another row exists
    let resolveKeep: () => void = () => undefined;
    api.confirmSpace.mockReturnValue(new Promise<void>((resolve) => { resolveKeep = resolve; }));
    const { queryClient } = renderOverview();
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");
    await screen.findByTestId("space-row-suggested");
    const suggestedRow = screen.getByTestId("space-row-suggested");

    // When Keep is double-submitted
    const keep = within(suggestedRow).getByRole("button", { name: labels.keep });
    fireEvent.click(keep);
    fireEvent.click(keep);

    // Then only one request starts and other rows remain actionable
    await waitFor(() => expect(api.confirmSpace).toHaveBeenCalledTimes(1));
    expect(screen.getByRole("button", { name: labels.actionsFor("Work") })).toBeEnabled();

    // Given a later failed star mutation
    resolveKeep();
    await waitFor(() => expect(keep).toBeEnabled());
    api.toggleSpaceStarred.mockRejectedValue(new Error("offline"));
    fireEvent.click(screen.getByRole("button", { name: labels.actionsFor("Work") }));
    fireEvent.click(screen.getByRole("menuitem", { name: labels.star }));

    // Then last-good rows remain with an inline error
    expect(await screen.findByRole("alert")).toHaveTextContent(labels.mutationError);
    expect(screen.getByRole("button", { name: "Work" })).toBeEnabled();

    // When a successful delete completes
    api.toggleSpaceStarred.mockResolvedValue(true);
    fireEvent.click(screen.getByRole("button", { name: labels.actionsFor("Personal") }));
    fireEvent.click(screen.getByRole("menuitem", { name: labels.delete }));
    fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: labels.delete }));
    await waitFor(() => expect(api.deleteSpace).toHaveBeenCalledWith("Personal"));

    // Then spaces and dependent page/cache families are invalidated
    await waitFor(() => {
      const keys = invalidate.mock.calls.map(([filters]) => filters?.queryKey?.[0]);
      expect(keys).toEqual(expect.arrayContaining(["spaces", "pages", "space-pages", "memories"]));
    });
  });
});
