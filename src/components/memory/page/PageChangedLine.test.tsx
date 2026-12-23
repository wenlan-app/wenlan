// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { markPageShown, readLastLooked } from "../../../lib/lastLooked";
import type { PageHistoryItem } from "../../../lib/tauri";
import { PageChangedLine } from "./PageChangedLine";

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  getPageRevisions: vi.fn(async () => ({ page_id: "p", current_version: 2, user_edited: false, entries: [], history: [] })),
}));

const NOW = Math.floor(Date.now() / 1000);
const aiEdit = (version: number, over: Partial<PageHistoryItem> = {}): PageHistoryItem => ({ kind: "ai_edit", at: NOW - 100 + version, version, edited_by: "agent_refresh", agent: "codex", ...over });
const ownEdit: PageHistoryItem = { kind: "person_edit", at: NOW - 97, version: 3, edited_by: "manual_edit", agent: "" };
const revisions = (history: PageHistoryItem[]) => ({ page_id: "p", current_version: history[0].version ?? 0, user_edited: false, entries: [], history });
let client: QueryClient;
const line = (history: PageHistoryItem[], since?: number) => (
  <QueryClientProvider client={client}>
    <PageChangedLine pageId="p" revisions={revisions(history)} version={history[0].version ?? 0} since={since} />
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

  it("is a fact about the page: showing it records nothing, and recording the page as opened does not clear it", () => {
    markPageShown("private", "p", 1);
    const { rerender } = render(line([aiEdit(2)]));
    expect(readLastLooked("private").pages).toEqual([["p", 1]]);
    markPageShown("private", "p", 2);
    rerender(line([aiEdit(2)]));
    expect(screen.getByText(/^Changed today by/)).toBeVisible();
  });

  it("is not there when your own edit is the latest, or when it is not clear who made the change", () => {
    for (const history of [[ownEdit, aiEdit(2)], [aiEdit(2, { agent: "you" })], [aiEdit(2, { edited_by: "title_rename", agent: "" })]]) {
      const { unmount } = render(line(history));
      expect(screen.queryByText(/^Changed/), JSON.stringify(history[0])).toBeNull();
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

  it("compares the change with the version last opened", async () => {
    const { getPageRevisions } = await import("../../../lib/tauri");
    const texts = [aiEdit(4, { text: "Four." }), aiEdit(3, { text: "Three." }), aiEdit(2, { text: "Two." })];
    for (const [since, before] of [[2, "Two."], [undefined, "Three."]] as const) {
      vi.mocked(getPageRevisions).mockResolvedValueOnce({ page_id: "p", current_version: 4, user_edited: false, entries: [], history: texts });
      const { unmount } = render(line([aiEdit(4), aiEdit(3), aiEdit(2)], since));
      await userEvent.setup().click(screen.getByRole("button", { name: "See what changed" }));
      expect((await screen.findByTestId("history-change-text")).textContent, String(since)).toContain(before);
      unmount();
    }
  });
});
