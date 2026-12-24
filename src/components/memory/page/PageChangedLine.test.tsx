// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { markPageShown, pageLastShown } from "../../../lib/lastLooked";
import type { PageHistoryItem, SharedStatus } from "../../../lib/tauri";
import { getPageRevisions, updatePage } from "../../../lib/tauri";
import { PageChangedLine } from "./PageChangedLine";

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  getPageRevisions: vi.fn(async () => ({ page_id: "p", current_version: 2, user_edited: false, entries: [], history: [] })),
  updatePage: vi.fn(async () => ({ outcome: "saved" })),
}));

// Midday, so "today" never crosses midnight; only Date is faked, so RTL's timers stay real.
vi.useFakeTimers({ toFake: ["Date"] });
vi.setSystemTime(new Date(2026, 5, 15, 12, 0, 0));
const NOW = Math.floor(Date.now() / 1000);
const aiEdit = (version: number, over: Partial<PageHistoryItem> = {}): PageHistoryItem => ({ kind: "ai_edit", at: NOW - 100 + version, version, edited_by: "agent_refresh", agent: "codex", changed_sentences: 1, ...over });
const ownEdit: PageHistoryItem = { kind: "person_edit", at: NOW - 97, version: 3, edited_by: "manual_edit", agent: "", changed_sentences: 1 };
const revisions = (history: PageHistoryItem[]) => ({ page_id: "p", current_version: history[0].version ?? 0, user_edited: false, entries: [], history });
let client: QueryClient;
const line = (history: PageHistoryItem[], version = history[0].version ?? 0, since?: number, shares?: readonly SharedStatus[], canPutBack = true) => (
  <QueryClientProvider client={client}>
    <PageChangedLine pageId="p" revisions={revisions(history)} version={version} since={since} shares={shares} canPutBack={canPutBack} />
  </QueryClientProvider>
);

describe("PageChangedLine", () => {
  beforeEach(() => {
    localStorage.clear();
    client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  });

  it("states who changed the page last and when, today or days ago", () => {
    const { unmount } = render(line([aiEdit(2)]));
    expect(screen.getByText(/^Changed today by ChatGPT \/ Codex/)).toBeVisible();
    expect(screen.getByRole("button", { name: "See what changed" })).toBeVisible();
    unmount();
    render(line([aiEdit(2, { at: NOW - 3 * 86400 })]));
    expect(screen.getByText(/^Changed 3d ago by ChatGPT \/ Codex/)).toBeVisible();
  });

  it("says only what changed since the version last shown, and records nothing itself", () => {
    markPageShown("private", "p", 1);
    const { unmount } = render(line([aiEdit(2)], 2, 1));
    expect(screen.getByText(/^Changed today by/)).toBeVisible();
    expect(pageLastShown("private", "p")).toBe(1);
    unmount();
    render(line([aiEdit(2)], 2, 2));
    expect(screen.queryByText(/^Changed/)).toBeNull();
  });

  it("is the latest change up to the version on screen, not a newer row of the history", () => {
    render(line([aiEdit(3, { agent: "claude-code" }), aiEdit(2)], 2));
    expect(screen.getByText(/^Changed today by ChatGPT \/ Codex/)).toBeVisible();
  });

  it("is not there when your own edit is the latest, or when it is not clear who made the change", () => {
    for (const history of [[ownEdit, aiEdit(2)], [aiEdit(2, { agent: "" })], [aiEdit(2, { edited_by: "title_rename", agent: "" })]]) {
      const { unmount } = render(line(history));
      expect(screen.queryByText(/^Changed/), JSON.stringify(history[0])).toBeNull();
      unmount();
    }
  });

  it("puts the earlier text back from the change itself, and only for someone who may edit the page", async () => {
    const texts = [aiEdit(2, { text: "Two." }), { ...ownEdit, version: 1, text: "One." }];
    vi.mocked(getPageRevisions).mockResolvedValue(revisions(texts));
    const user = userEvent.setup();
    const { rerender } = render(line(texts, 2, undefined, undefined, false));
    await user.click(screen.getByRole("button", { name: "See what changed" }));
    await screen.findByTestId("history-change-text");
    expect(screen.queryByRole("button", { name: "Put back the earlier text" })).toBeNull();
    rerender(line(texts));
    await user.click(await screen.findByRole("button", { name: "Put back the earlier text" }));
    expect(updatePage).toHaveBeenCalledWith(expect.objectContaining({ id: "p", content: "One.", expectedVersion: 2 }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("names the same writer, an AI tool Wenlan doesn't know included, on the line and in the dialog's title", async () => {
    const shares = [{ kind: "space", target: "Work", folder: "", member_id: "me", member_name: "Dee",
      members: [{ id: "me", name: "Dee" }, { id: "ben", name: "Ben" }] }] as unknown as SharedStatus[];
    const cases: [PageHistoryItem, string][] = [
      [aiEdit(2), "ChatGPT / Codex"],
      [aiEdit(2, { agent: "Web AI" }), "Web AI"],
      [aiEdit(2, { kind: "person_edit", edited_by: "shared_person:ben", agent: null }), "Ben"],
      [aiEdit(2, { edited_by: "distill", agent: null }), "Wenlan"],
    ];
    for (const [item, name] of cases) {
      const { unmount } = render(line([item], 2, undefined, shares));
      expect(screen.getByText(`Changed today by ${name}`)).toBeVisible();
      await userEvent.setup().click(screen.getByRole("button", { name: "See what changed" }));
      expect(await screen.findByRole("heading", { name: `Changed by ${name}` })).toBeVisible();
      unmount();
    }
  });

  it("does not reopen the dialog of version 2 when version 4 arrives after your own version 3", async () => {
    const { rerender } = render(line([aiEdit(2)]));
    await userEvent.setup().click(screen.getByRole("button", { name: "See what changed" }));
    expect(await screen.findByRole("dialog")).toBeVisible();

    rerender(line([ownEdit, aiEdit(2)]));
    expect(screen.queryByRole("dialog")).toBeNull();
    rerender(line([aiEdit(4), ownEdit, aiEdit(2)]));
    expect(await screen.findByRole("button", { name: "See what changed" })).toBeVisible();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("compares with the version just before the change, though the clock that wrote it is behind", async () => {
    const { getPageRevisions } = await import("../../../lib/tauri");
    // Version 4 carries a time days earlier than the versions before it.
    const behind = { at: NOW - 3 * 86400 };
    const texts = [aiEdit(3, { text: "One. Two. Three." }), aiEdit(2, { text: "One. Two." }), aiEdit(4, { ...behind, text: "One. Two. Three. Four." })];
    vi.mocked(getPageRevisions).mockResolvedValueOnce({ page_id: "p", current_version: 4, user_edited: false, entries: [], history: texts });
    render(line([aiEdit(4, behind), aiEdit(3), aiEdit(2)], 4, 3));
    await userEvent.setup().click(screen.getByRole("button", { name: "See what changed" }));
    const text = await screen.findByTestId("history-change-text");
    expect(text.querySelector('[data-page-change="changed"]')?.textContent).toBe("ChangedOne. Two. Three.Added:  Four.");
  });

  it("compares the change with the version just before it", async () => {
    const { getPageRevisions } = await import("../../../lib/tauri");
    const texts = [aiEdit(4, { text: "One. Two. Three. Four." }), aiEdit(3, { text: "One. Two. Three." }), aiEdit(2, { text: "One. Two." })];
    vi.mocked(getPageRevisions).mockResolvedValueOnce({ page_id: "p", current_version: 4, user_edited: false, entries: [], history: texts });
    render(line([aiEdit(4), aiEdit(3), aiEdit(2)]));
    await userEvent.setup().click(screen.getByRole("button", { name: "See what changed" }));
    const text = await screen.findByTestId("history-change-text");
    // Against version 3, not version 2: the text it replaced already ended at Three.
    // Against version 3, not version 1: only "Four." arrived.
    expect(text.querySelector('[data-page-change="changed"]')?.textContent).toBe("ChangedOne. Two. Three.Added:  Four.");
  });
});
