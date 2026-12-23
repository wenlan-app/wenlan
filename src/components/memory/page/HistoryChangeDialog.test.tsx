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

  it("an edit compares with the version last opened when that is older, else with the edit before it", () => {
    const row = (version: number, text: string | null): PageHistoryItem => ({ kind: "ai_edit", at: NOW - 100 + version, version, edited_by: "agent_refresh", text });
    const rows = [row(4, "Four."), row(3, "Three."), row(2, null), row(1, "One.")];
    expect(historyTexts(rows, rows[0], 1).before).toBe("One.");
    // A version whose text is not kept compares with the nearest earlier one that is, not the first.
    expect(historyTexts(rows, rows[0], 2).before).toBe("Three.");
    for (const since of [undefined, 3, 4, 9, 0]) expect(historyTexts(rows, rows[0], since).before, String(since)).toBe("Three.");
  });

  it("a version inside a run of grouped saves is still the one the change compares with", () => {
    // Saves 2 to 4 are listed as one row; the changelog keeps each version's text.
    const rows: PageHistoryItem[] = [
      { kind: "ai_edit", at: NOW - 10, version: 5, edited_by: "agent_refresh", text: "Five." },
      { kind: "person_edit", at: NOW - 20, version: 4, first_version: 2, edited_by: "manual_edit", text: "Four." },
      { kind: "ai_edit", at: NOW - 30, version: 1, edited_by: "agent_refresh", text: "One." },
    ];
    const entries = [3, 2].map((version) => ({ version, at: NOW - 30 + version, edited_by: "manual_edit", text: `Version ${version}.` }));
    expect(historyTexts(rows, rows[0], 3, entries).before).toBe("Version 3.");
    expect(historyTexts(rows, rows[0], 3).before).toBe("Four.");
    // Only an older version is the one to compare with.
    expect(historyTexts(rows, rows[0], 5, [{ ...entries[0], version: 5 }]).before).toBe("Four.");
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

  it("a citation run or a link rewrite is never the text a change compares with, even listed after it in the same second", () => {
    const row = (version: number, edited_by: string, text: string): PageHistoryItem => ({ kind: "ai_edit", at: NOW - 10, version, edited_by, agent: null, text });
    const rows = [row(4, "agent_refresh", "Four."), row(5, "citation_backfill", "Four. [1]"), row(3, "link_rename", "Three. See [[New]]."), row(2, "agent_refresh", "Two.")];
    expect(historyTexts(rows, rows[0]).before).toBe("Two.");
    expect(historyTexts(rows, rows[0], 9).before).toBe("Two.");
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

  const paragraphs = (reworded: Record<number, string> = {}) =>
    Array.from({ length: 10 }, (_, i) => reworded[i + 1] ?? `Paragraph ${i + 1} stays as it was.`).join("\n\n");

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
    const text = await open(paragraphs(), paragraphs({ 6: "Paragraph 6 stays as it was, and now says more." }));
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
    expect(scrollIntoView.mock.contexts[0]).toBe(text.querySelector("ins, del"));
    expect(screen.queryByRole("button", { name: "Next change" })).toBeNull();
  });

  it("with several changes, Next change goes to each in turn and back to the first", async () => {
    const text = await open(
      paragraphs(),
      paragraphs({ 3: "Paragraph 3 stays as it was, and now says more.", 9: "Paragraph 9 stays as it was, and now says more." }),
    );
    const marks = () => Array.from(text.querySelectorAll("p")).flatMap((paragraph) => paragraph.querySelector("ins, del") ?? []);
    const scrolledTo = () => scrollIntoView.mock.contexts[scrollIntoView.mock.contexts.length - 1];
    expect(screen.getByText("Change 1 of 2")).toBeTruthy();
    const next = screen.getByRole("button", { name: "Next change" });
    await userEvent.click(next);
    expect(screen.getByText("Change 2 of 2")).toBeTruthy();
    expect(scrolledTo()).toBe(marks()[1]);
    await userEvent.click(next);
    expect(screen.getByText("Change 1 of 2")).toBeTruthy();
    expect(scrolledTo()).toBe(marks()[0]);
  });

  it("folds the long unchanged parts and opens them on a click", async () => {
    const text = await open(paragraphs(), paragraphs({ 6: "Paragraph 6 stays as it was, and now says more." }));
    expect(within(text).queryByText("Paragraph 2 stays as it was.")).toBeNull();
    expect(within(text).getByText("Paragraph 5 stays as it was.")).toBeTruthy();
    const folds = within(text).getAllByRole("button", { name: "Show unchanged text" });
    expect(folds).toHaveLength(2);
    await userEvent.click(folds[0]);
    expect(within(text).getByText("Paragraph 2 stays as it was.")).toBeTruthy();
    expect(within(text).queryByRole("button", { name: "Show unchanged text" })).toBeNull();
  });

  it("a link of the page's own stays a link, even one that looks like the fold", async () => {
    const text = await open("Go to [Jump](#show-unchanged) and [Skip](#%EE%80%84) now.", "Go to [Jump](#show-unchanged) and [Skip](#%EE%80%84) right now.");
    expect(within(text).queryByRole("button", { name: /Jump|Skip/ })).toBeNull();
    expect(within(text).getByText("Jump").closest("a")?.getAttribute("href")).toBe("#show-unchanged");
    expect(within(text).getByText("Skip").closest("a")?.getAttribute("href")).toBe("#%EE%80%84");
  });

  it("keeps a link that a quoted definition explains, instead of folding the definition away", async () => {
    const blocks = (first: string) => [first, "Block 2.", "Block 3.", "> [foo]: /abc", "Block 5.", "Block 6.", "Block 7.", "Block 8."].join("\n\n");
    const text = await open(blocks("See [foo] here."), blocks("See [foo] here, and there."));
    expect(within(text).getByRole("link", { name: "foo" }).getAttribute("href")).toBe("/abc");
  });

  it("opens a long block of code at its first change, not at the block", async () => {
    const code = (changed: number[]) => "```\n" + Array.from({ length: 40 }, (_, i) => changed.includes(i) ? `line ${i} changed` : `line ${i}`).join("\n") + "\n```";
    const text = await open(code([]), code([1, 38]));
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
    const mark = text.querySelector("ins[data-diff], del[data-diff]");
    expect(mark?.closest("pre")).not.toBeNull();
    expect(scrollIntoView.mock.contexts[0]).toBe(mark);
  });

  it("shows the text as the page shows it, not as Markdown", async () => {
    const text = await open("## Plan\n\nBook the **tram** early.", "## Plan\n\nBook the **tram** very early.");
    expect(text.querySelector("h2")?.textContent).toBe("Plan");
    expect(text.querySelector("strong")?.textContent).toBe("tram");
    expect(text.textContent).not.toMatch(/##|\*\*/);
    expect(text.querySelector("ins")?.textContent).toContain("very");
  });
});
