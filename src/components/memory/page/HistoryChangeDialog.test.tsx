// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { PageHistoryItem } from "../../../lib/tauri";
import { HistoryChangeDialog, historyTexts } from "./HistoryChangeDialog";
import PageInfo from "./PageInfo";

const NOW = Math.floor(Date.now() / 1000);

const history: PageHistoryItem[] = [
  { kind: "ai_edit", at: NOW - 10, version: 3, edited_by: "agent_refresh", agent: "codex", text: "Tram 28 runs late. Book Sintra early." },
  {
    kind: "source_update",
    at: NOW - 20,
    version: 2,
    source: { page_id: "page-src", title: "Lisbon trams", version: 5, relied_on_version: 4, pending: true, text: "Tram 28 runs until 11 pm." },
  },
  { kind: "person_edit", at: NOW - 30, version: 2, edited_by: "manual_edit", text: "Tram 28 runs late." },
  {
    kind: "source_update",
    at: NOW - 40,
    version: 1,
    source: { page_id: "page-src", title: "Lisbon trams", version: 4, relied_on_version: 4, pending: false, text: "Tram 28 runs until 10 pm." },
  },
];

const getPageRevisions = vi.fn(async () => ({
  page_id: "page-1",
  current_version: 3,
  user_edited: true,
  entries: [],
  history,
}));

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  getPageRevisions: (...args: unknown[]) => getPageRevisions(...(args as [])),
}));

function renderInfo() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <PageInfo
        embedded
        sourceCount={0}
        sources={[]}
        inbound={[]}
        revisions={[]}
        history={history.map(({ text, source, ...rest }) => ({ ...rest, source: source ? { ...source, text: null } : null }))}
        citations={undefined}
        citationState="none"
        onMemoryClick={vi.fn()}
        currentPageId="page-1"
      />
    </QueryClientProvider>,
  );
  return userEvent.setup();
}

describe("page history", () => {
  it("UX-HIST-2: an edit compares with the edit before it, a source with its own earlier version", () => {
    expect(historyTexts(history, history[0])).toEqual({ before: "Tram 28 runs late.", after: "Tram 28 runs late. Book Sintra early." });
    expect(historyTexts(history, history[1])).toEqual({ before: "Tram 28 runs until 10 pm.", after: "Tram 28 runs until 11 pm." });
    expect(historyTexts(history, history[2])).toEqual({ before: null, after: "Tram 28 runs late." });
  });

  it("an edit compares with the version just before it, a rename or a link rewrite included", () => {
    const row = (version: number, edited_by: string, text: string): PageHistoryItem => ({ kind: "ai_edit", at: NOW - 100 + version, version, edited_by, text });
    const rows = [row(3, "agent_refresh", "See [[New]]. One more sentence."), row(2, "link_rename", "See [[New]]."), row(1, "person_create", "See [[Old]].")];
    expect(historyTexts(rows, rows[0])).toEqual({ before: "See [[New]].", after: "See [[New]]. One more sentence." });
  });

  it("UX-HIST-1: a source's new version is in the same list as the edits", () => {
    renderInfo();
    const list = screen.getByRole("list", { name: "Revision history" });
    const rows = within(list).getAllByRole("button");
    expect(rows.map((row) => row.textContent)).toEqual([
      expect.stringContaining("v3"),
      expect.stringContaining("“Lisbon trams” has a new version"),
      expect.stringContaining("v2"),
    ]);
    expect(rows[1].textContent).toContain("Not checked against this page yet");
  });

  it("UX-HIST-2: opening an entry shows what that change did to the text", async () => {
    const user = renderInfo();
    await user.click(screen.getByRole("button", { name: /See what changed: .*Lisbon trams/ }));
    const dialog = await screen.findByRole("dialog");
    const text = await within(dialog).findByTestId("history-change-text");
    expect(text.querySelector("del")?.textContent).toContain("10");
    expect(text.querySelector("ins")?.textContent).toContain("11");
    expect(getPageRevisions).toHaveBeenCalledWith("page-1", true);
    await user.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("UX-HIST-2: the first edit compares with the page as it was created, which is listed as its birth", async () => {
    const birth: PageHistoryItem = { kind: "person_edit", at: NOW - 60, version: 1, edited_by: "person_create", text: "Tram 28." };
    const firstEdit: PageHistoryItem = { kind: "ai_edit", at: NOW - 50, version: 2, edited_by: "distill", text: "Tram 28 runs late." };
    const withBirth = [firstEdit, birth];
    expect(historyTexts(withBirth, firstEdit)).toEqual({ before: "Tram 28.", after: "Tram 28 runs late." });
    expect(historyTexts(withBirth, birth)).toEqual({ before: null, after: "Tram 28." });

    getPageRevisions.mockResolvedValueOnce({ page_id: "page-1", current_version: 2, user_edited: true, entries: [], history: withBirth });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <HistoryChangeDialog pageId="page-1" item={birth} onClose={vi.fn()} />
      </QueryClientProvider>,
    );
    const dialog = await screen.findByRole("dialog", { name: "You created this page" });
    expect(await within(dialog).findByText("The page as it was first written.")).toBeTruthy();
    expect(within(dialog).getByTestId("history-change-text").textContent).toBe("Tram 28.");
  });

  it.each([
    { text: null, message: "The text for this version is unavailable." },
    { text: "Shared revision.", message: "Earlier text is unavailable. Here is this version’s full text." },
  ])("UX-HIST-2: describes unavailable text when a revision body was withheld ($text)", async ({ text, message }) => {
    const withheld: PageHistoryItem = { kind: "ai_edit", at: NOW - 5, version: 4, edited_by: "agent_refresh", text: null };
    const current = { ...withheld, text };
    const earlier = { ...withheld, at: NOW - 7, version: 3 };
    getPageRevisions.mockResolvedValueOnce({ page_id: "page-1", current_version: 4, user_edited: true, entries: [], history: [current, earlier] });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <HistoryChangeDialog pageId="page-1" item={current} onClose={vi.fn()} />
      </QueryClientProvider>,
    );
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText(message)).toBeTruthy();
    if (text != null) {
      expect(within(dialog).getByTestId("history-change-text").textContent).toBe(text);
    }
  });
});

describe("See what changed", () => {
  const scrollIntoView = vi.fn();
  beforeEach(() => {
    scrollIntoView.mockClear();
    Element.prototype.scrollIntoView = scrollIntoView;
  });
  afterEach(() => {
    Reflect.deleteProperty(Element.prototype, "scrollIntoView");
  });

  const lines = (reworded: Record<number, string> = {}) =>
    Array.from({ length: 10 }, (_, i) => reworded[i + 1] ?? `Line ${i + 1} stays as it was.`).join("\n");

  async function open(before: string, after: string) {
    const current: PageHistoryItem = { kind: "ai_edit", at: NOW - 5, version: 2, edited_by: "agent_refresh", text: after };
    const earlier: PageHistoryItem = { kind: "person_edit", at: NOW - 9, version: 1, edited_by: "manual_edit", text: before };
    getPageRevisions.mockResolvedValueOnce({ page_id: "page-1", current_version: 2, user_edited: true, entries: [], history: [current, earlier] });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <HistoryChangeDialog pageId="page-1" item={current} onClose={vi.fn()} />
      </QueryClientProvider>,
    );
    return within(await screen.findByRole("dialog")).findByTestId("history-change-text");
  }

  it("opens at the first change, not at the top of the page", async () => {
    const text = await open(lines(), lines({ 6: "Line 6 stays as it was, and now says more." }));
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
    expect(scrollIntoView.mock.contexts[0]).toBe(text.querySelector("ins, del"));
    expect(screen.queryByRole("button", { name: "Next change" })).toBeNull();
  });

  it("with several changes, Next change goes to the first mark of each changed line in turn and back to the first", async () => {
    const text = await open(
      lines(),
      lines({ 3: "Line 3 stays as it was, and now says more, and more.", 9: "Line 9 stays as it was, and now says more." }),
    );
    // Each changed line is a struck word and its replacement: four marks, two changes.
    const marks = Array.from(text.querySelectorAll("ins, del"));
    expect(marks.map((mark) => mark.tagName)).toEqual(["DEL", "INS", "DEL", "INS"]);
    const scrolledTo = () => scrollIntoView.mock.contexts[scrollIntoView.mock.contexts.length - 1];
    expect(screen.getByText("Change 1 of 2")).toBeTruthy();
    const next = screen.getByRole("button", { name: "Next change" });
    await userEvent.click(next);
    expect(screen.getByText("Change 2 of 2")).toBeTruthy();
    expect(scrolledTo()).toBe(marks[2]);
    await userEvent.click(next);
    expect(screen.getByText("Change 1 of 2")).toBeTruthy();
    expect(scrolledTo()).toBe(marks[0]);
  });

  it("two edits at opposite ends of a long text are two changes, each reached at its first mark", async () => {
    const code = (changed: number[]) => Array.from({ length: 40 }, (_, i) => changed.includes(i) ? `line ${i} changed` : `line ${i}`).join("\n");
    const text = await open(code([]), code([1, 38]));
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
    expect(screen.getByText("Change 1 of 2")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Next change" }));
    const marks = Array.from(text.querySelectorAll("ins, del"));
    expect(scrollIntoView.mock.contexts[0]).toBe(marks[0]);
    expect(scrollIntoView.mock.contexts[scrollIntoView.mock.contexts.length - 1]).toBe(marks[marks.length - 1]);
  });
});
