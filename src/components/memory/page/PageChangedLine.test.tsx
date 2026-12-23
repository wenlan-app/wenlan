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
const aiEdit = (version: number): PageHistoryItem => ({ kind: "ai_edit", at: NOW - 100 + version, version, edited_by: "agent_refresh", agent: "codex" });
const ownEdit: PageHistoryItem = { kind: "person_edit", at: NOW - 97, version: 3, edited_by: "manual_edit", agent: "" };
const revisions = (history: PageHistoryItem[]) => ({ page_id: "p", current_version: history[0].version ?? 0, user_edited: false, entries: [], history });

describe("PageChangedLine", () => {
  beforeEach(() => {
    localStorage.clear();
    markPageShown("private", "p", 1);
  });

  it("says when, and not by whom, if it is not clear who made the change", () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    for (const edit of [{ edited_by: "title_rename", agent: "" }, { edited_by: "agent_refresh", agent: "you" }]) {
      localStorage.clear();
      markPageShown("private", "p", 1);
      const { unmount } = render(
        <QueryClientProvider client={client}>
          <PageChangedLine pageId="p" side="private" revisions={revisions([{ ...aiEdit(2), ...edit }])} version={2} />
        </QueryClientProvider>,
      );
      expect(screen.getByText(/^Changed today/).textContent).toMatch(/^Changed today ·/);
      unmount();
    }
  });

  it("does not reopen the dialog of version 2 when version 4 arrives after your own version 3", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const view = (history: PageHistoryItem[]) => (
      <QueryClientProvider client={client}><PageChangedLine pageId="p" side="private" revisions={revisions(history)} version={history[0].version ?? 0} /></QueryClientProvider>
    );
    const { rerender } = render(view([aiEdit(2)]));
    await userEvent.setup().click(screen.getByRole("button", { name: "See what changed" }));
    expect(await screen.findByRole("dialog")).toBeVisible();

    rerender(view([ownEdit, aiEdit(2)]));
    expect(screen.queryByRole("dialog")).toBeNull();
    rerender(view([aiEdit(4), ownEdit, aiEdit(2)]));
    expect(await screen.findByRole("button", { name: "See what changed" })).toBeVisible();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("marks the page shown once the line is up, keeps what it showed for the stay, and waits for the history", () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const view = (history: ReturnType<typeof revisions> | undefined) => (
      <QueryClientProvider client={client}><PageChangedLine pageId="p" side="private" revisions={history} version={2} /></QueryClientProvider>
    );
    const { rerender } = render(view(undefined));
    expect(readLastLooked("private").pages).toEqual([["p", 1]]);
    rerender(view(revisions([aiEdit(2)])));
    expect(screen.getByText(/^Changed today/)).toBeVisible();
    expect(readLastLooked("private").pages).toEqual([["p", 2]]);
    // The line stays for this stay even though the page is now marked shown.
    rerender(view(revisions([aiEdit(2)])));
    expect(screen.getByText(/^Changed today/)).toBeVisible();
  });

  it("marks the page shown when there is nothing to show", () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><PageChangedLine pageId="p" side="private" revisions={revisions([ownEdit])} version={3} /></QueryClientProvider>);
    expect(screen.queryByText(/^Changed/)).toBeNull();
    expect(readLastLooked("private").pages).toEqual([["p", 3]]);
  });
});
