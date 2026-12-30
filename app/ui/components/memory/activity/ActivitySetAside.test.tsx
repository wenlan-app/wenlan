// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { i18n } from "../../../i18n";
import { listSetAsideMaterial, releaseSetAsideMaterial, type SetAsideGroup } from "../../../lib/tauri";
import ActivitySetAside from "./ActivitySetAside";

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  listSetAsideMaterial: vi.fn(),
  releaseSetAsideMaterial: vi.fn(),
  setUiLanguage: vi.fn(() => Promise.resolve()),
}));
const activityMock = vi.hoisted(() => ({ value: undefined as unknown }));
vi.mock("../../../lib/useActivity", () => ({ useActivity: () => ({ data: activityMock.value }), ACTIVITY_QUERY_KEY: ["activity"] }));

const now = Math.floor(Date.now() / 1000);

function group(name: string, ids: string[], reason = "too_short", from_before = false): SetAsideGroup {
  return { from_before, name, reason, items: ids.map((id) => ({ item_id: id, title: `${name} ${id}`, kind: "note" })), set_aside_at: now - 60 };
}

function renderSection() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <ActivitySetAside />
    </QueryClientProvider>,
  );
}

describe("ActivitySetAside", () => {
  beforeEach(async () => {
    vi.mocked(listSetAsideMaterial).mockReset().mockResolvedValue({ groups: [] });
    vi.mocked(releaseSetAsideMaterial).mockReset().mockResolvedValue({ released: 2 });
    activityMock.value = {};
    await i18n.changeLanguage("en");
  });
  afterEach(async () => {
    await i18n.changeLanguage("en");
  });

  it("UX-HOME-7 is absent when nothing is set aside", async () => {
    renderSection();
    await waitFor(() => expect(listSetAsideMaterial).toHaveBeenCalled());
    expect(screen.queryByTestId("activity-set-aside")).toBeNull();
  });

  it("UX-HOME-7 lists each set-aside group by name with why it was set aside", async () => {
    vi.mocked(listSetAsideMaterial).mockResolvedValue({
      groups: [group("Driftwood", ["a"]), group("Kyoto", ["b"], "sources_did_not_match"), group("Notes", ["c"], "something_new"), group("Oslo", ["d"], "page_exists")],
    });
    renderSection();
    const rows = await screen.findAllByTestId("activity-set-aside-row");
    expect(screen.getByTestId("activity-set-aside")).toHaveTextContent("Not written yet");
    expect(rows.map((row) => row.querySelector("h4")?.textContent)).toEqual(["Driftwood", "Kyoto", "Notes", "Oslo"]);
    const sections = screen.getAllByTestId("activity-set-aside-reason");
    expect(sections[0]).toHaveTextContent("Too little to write a page from");
    expect(sections[1]).toHaveTextContent("The page did not match its sources");
    expect(sections[2]).toHaveTextContent("Writing stopped before the page was done");
    // Trying again cannot help, and nothing is asked of the person.
    expect(sections[3]).toHaveTextContent("A page on this already exists. It waits here for now");
    expect(within(sections[3]).queryByRole("button")).toBeNull();
  });

  it("UX-HOME-7 Try again gives back only that group's items and reads the list again", async () => {
    vi.mocked(listSetAsideMaterial)
      .mockResolvedValueOnce({ groups: [group("Driftwood", ["itm_1", "itm_2"]), group("Kyoto", ["itm_3"])] })
      .mockResolvedValue({ groups: [] });
    renderSection();
    const rows = await screen.findAllByTestId("activity-set-aside-row");
    fireEvent.click(within(rows[0]).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(releaseSetAsideMaterial).toHaveBeenCalledWith(["itm_1", "itm_2"]));
    await waitFor(() => expect(screen.queryByTestId("activity-set-aside")).toBeNull());
  });

  it("UX-HOME-7 speaks Traditional Chinese", async () => {
    await i18n.changeLanguage("zh-Hant");
    vi.mocked(listSetAsideMaterial).mockResolvedValue({ groups: [group("設計的心理學", ["a"])] });
    renderSection();
    const row = await screen.findByTestId("activity-set-aside-row");
    expect(screen.getByTestId("activity-set-aside")).toHaveTextContent("還沒寫成頁");
    expect(screen.getByTestId("activity-set-aside")).toHaveTextContent("材料太少，寫不成一頁");
    expect(within(row).getByRole("button")).toHaveTextContent("再試一次");
  });

  const realShape = () => ({
    groups: [
      ...Array.from({ length: 70 }, (_, i) => group(`Mismatch ${i}`, [`m${i}`], "sources_did_not_match")),
      ...Array.from({ length: 51 }, (_, i) => group(`Short ${i}`, [`s${i}`], "too_short")),
      ...Array.from({ length: 62 }, (_, i) => group(`Old note ${i}`, [`l${i}`], "other", true)),
    ],
  });

  it("folds 183 groups into three reasons, five rows each until Show all, legacy as one line", async () => {
    vi.mocked(listSetAsideMaterial).mockResolvedValue(realShape());
    renderSection();
    await screen.findAllByTestId("activity-set-aside-row");
    const sections = screen.getAllByTestId("activity-set-aside-reason");
    expect(sections).toHaveLength(3);
    expect(sections[0]).toHaveTextContent("70");
    expect(sections[1]).toHaveTextContent("51");
    expect(sections[2]).toHaveTextContent("From before");
    expect(sections[2]).toHaveTextContent("62");
    expect(within(sections[0]).getAllByTestId("activity-set-aside-row")).toHaveLength(5);
    expect(within(sections[1]).getAllByTestId("activity-set-aside-row")).toHaveLength(5);
    expect(within(sections[2]).queryAllByTestId("activity-set-aside-row")).toHaveLength(0);
    expect(within(sections[2]).queryByRole("button", { name: "Try again" })).toBeNull();
    fireEvent.click(within(sections[0]).getByRole("button", { name: "Show all 70" }));
    expect(within(sections[0]).getAllByTestId("activity-set-aside-row")).toHaveLength(70);
  });

  it("Try all again gives back every item of that reason", async () => {
    vi.mocked(listSetAsideMaterial).mockResolvedValue(realShape());
    renderSection();
    await screen.findAllByTestId("activity-set-aside-row");
    const sections = screen.getAllByTestId("activity-set-aside-reason");
    fireEvent.click(within(sections[1]).getByRole("button", { name: "Try all again" }));
    await waitFor(() => expect(releaseSetAsideMaterial).toHaveBeenCalled());
    const ids = vi.mocked(releaseSetAsideMaterial).mock.calls[0][0];
    expect(ids).toHaveLength(51);
    expect(ids[0]).toBe("s0");
  });

  it("a pending Try again disables only its own row", async () => {
    vi.mocked(listSetAsideMaterial).mockResolvedValue({ groups: [group("A", ["a"]), group("B", ["b"])] });
    vi.mocked(releaseSetAsideMaterial).mockReturnValue(new Promise(() => {}));
    renderSection();
    const rows = await screen.findAllByTestId("activity-set-aside-row");
    fireEvent.click(within(rows[0]).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(within(rows[0]).getByRole("button", { name: "Try again" })).toBeDisabled());
    expect(within(rows[1]).getByRole("button", { name: "Try again" })).toBeEnabled();
  });

  it("hides Try again, and says nothing more, when no model can write pages", async () => {
    activityMock.value = { state: "up_to_date", synthesis: { available: false }, everyday: { available: true } };
    vi.mocked(listSetAsideMaterial).mockResolvedValue(realShape());
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><ActivitySetAside /></QueryClientProvider>);
    await screen.findAllByTestId("activity-set-aside-row");
    expect(screen.queryByRole("button", { name: /Try/ })).toBeNull();
    expect(screen.queryByTestId("activity-set-aside-no-model")).toBeNull();
    expect(screen.queryByRole("button", { name: "Open settings" })).toBeNull();
  });

  it("keeps Try again when the page writer is ready even if everyday is not", async () => {
    activityMock.value = { state: "up_to_date", synthesis: { available: true }, everyday: { available: false } };
    vi.mocked(listSetAsideMaterial).mockResolvedValue(realShape());
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><ActivitySetAside /></QueryClientProvider>);
    await screen.findAllByTestId("activity-set-aside-row");
    expect(screen.getAllByRole("button", { name: "Try again" }).length).toBeGreaterThan(0);
  });
});
