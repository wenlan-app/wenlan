// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { undoFixPageSource, updatePage, type PageHistoryItem } from "../../../lib/tauri";
import { HistoryChangeDialog, historyTexts } from "./HistoryChangeDialog";
import { PutBackButton } from "./PutBackButton";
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

/** Texts the page still has stored but its history no longer lists. */
const stored: Record<string, string> = {};
const getPageVersion = vi.fn(async (pageId: string, version: number) => {
  const text = stored[`${pageId}@${version}`];
  if (text == null) throw new Error("HTTP GET /api/pages/x/revisions returned 404 Not Found");
  return text;
});

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  getPageRevisions: (...args: unknown[]) => getPageRevisions(...(args as [])),
  getPageVersion: (pageId: string, version: number) => getPageVersion(pageId, version),
  updatePage: vi.fn(async () => ({ outcome: "conflict", message: "version moved" })),
  undoFixPageSource: vi.fn(async () => ({ left: [] })),
}));

function renderInfo(archived = false) {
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
        archived={archived}
      />
    </QueryClientProvider>,
  );
  return userEvent.setup();
}

const PUT_BACK = "Put back the earlier text";
const saved = (version: number, text: string, first_version?: number): PageHistoryItem =>
  ({ kind: "person_edit", at: NOW - 100 + version, version, first_version, edited_by: "manual_edit", text });

/** One change opened as page history opens it, with its way back. */
function openWithPutBack(item: PageHistoryItem, loaded: PageHistoryItem[]) {
  getPageRevisions.mockResolvedValueOnce({ page_id: "page-1", current_version: 3, user_edited: true, entries: [], history: loaded });
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <HistoryChangeDialog pageId="page-1" item={item} onClose={vi.fn()} action={<PutBackButton pageId="page-1" item={item} onDone={vi.fn()} />} />
    </QueryClientProvider>,
  );
  return screen.findByRole("dialog");
}

describe("page history", () => {
  it("the earlier text is the version exactly before the change, a run of saves counted from its first, or none", async () => {
    const saves = saved(5, "Three saves.", 3);
    expect(historyTexts([saves, saved(2, "Before the saves.")], saves).before).toBe("Before the saves.");
    expect(historyTexts([saves, saved(1, "Long ago.")], saves).before).toBeNull();

    // Version 2 is missing: version 1 is not what came before version 3.
    const latest = saved(3, "Three.");
    const dialog = await openWithPutBack(latest, [latest, saved(1, "One.")]);
    expect(await within(dialog).findByText("Earlier text is unavailable. Here is this version’s full text.")).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: PUT_BACK })).toBeNull();
  });

  it("an older change restores the page as that change left it, and never offers to put back what came before", async () => {
    const older = saved(2, "Two.");
    const dialog = await openWithPutBack(older, [saved(3, "Three."), older, saved(1, "One.")]);
    await userEvent.click(await within(dialog).findByRole("button", { name: "Restore this version" }));
    expect(updatePage).toHaveBeenLastCalledWith(expect.objectContaining({ content: "Two.", expectedVersion: 3, restoredFrom: 2 }));
    expect(within(dialog).queryByRole("button", { name: PUT_BACK })).toBeNull();
  });

  it.each([
    ["reads the same as the page now", saved(2, "Three.")],
    ["has no text kept", { ...saved(2, ""), text: null }],
  ])("an older change offers no restore when it %s", async (_, older) => {
    const dialog = await openWithPutBack(older, [saved(3, "Three."), older, saved(1, "One.")]);
    await waitFor(() => expect(within(dialog).queryByText("Loading this change…")).toBeNull());
    expect(within(dialog).queryByRole("button", { name: "Restore this version" })).toBeNull();
  });

  it("a rename after the newest change does not hide its way back", async () => {
    const newest = saved(2, "Two.");
    const dialog = await openWithPutBack(newest, [saved(3, "Two."), newest, saved(1, "One.")]);
    await userEvent.click(await within(dialog).findByRole("button", { name: PUT_BACK }));
    expect(updatePage).toHaveBeenLastCalledWith(expect.objectContaining({ content: "One.", restoredFrom: 1, expectedVersion: 3 }));
  });

  it("archiving and unarchiving after the newest change does not hide its way back", async () => {
    const newest = saved(2, "Two.");
    const moved = (kind: "archived" | "restored", version: number): PageHistoryItem => ({ ...saved(version, ""), kind, text: null });
    const dialog = await openWithPutBack(newest, [moved("restored", 4), moved("archived", 3), newest, saved(1, "One.")]);
    await userEvent.click(await within(dialog).findByRole("button", { name: PUT_BACK }));
    expect(updatePage).toHaveBeenLastCalledWith(expect.objectContaining({ content: "One.", restoredFrom: 1 }));
  });

  it("putting back a run of saves names the version before its first", async () => {
    const run = saved(3, "Three.", 2);
    const dialog = await openWithPutBack(run, [run, saved(1, "One.")]);
    await userEvent.click(await within(dialog).findByRole("button", { name: PUT_BACK }));
    expect(updatePage).toHaveBeenLastCalledWith(expect.objectContaining({ content: "One.", restoredFrom: 1 }));
  });

  it("ux_who_19_putting_back_an_ai_change_puts_its_source_back_too", async () => {
    vi.mocked(updatePage).mockResolvedValueOnce({ outcome: "saved" } as Awaited<ReturnType<typeof updatePage>>);
    const dialog = await openWithPutBack(history[0]!, history);
    await userEvent.click(await within(dialog).findByRole("button", { name: PUT_BACK }));
    await waitFor(() => expect(undoFixPageSource).toHaveBeenCalledWith("page-1", 3));
  });

  it("says so when the page changed again before the text could go back", async () => {
    const latest = saved(3, "Three.");
    const dialog = await openWithPutBack(latest, [latest, saved(2, "Two.")]);
    await userEvent.click(await within(dialog).findByRole("button", { name: PUT_BACK }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Couldn't put this text back");
  });

  it("gives Wenlan's own reason when it refuses to put the text back", async () => {
    vi.mocked(updatePage).mockResolvedValueOnce({ outcome: "failure", kind: "validation", status: 422, message: "This page is locked." });
    const latest = saved(3, "Three.");
    const dialog = await openWithPutBack(latest, [latest, saved(2, "Two.")]);
    await userEvent.click(await within(dialog).findByRole("button", { name: PUT_BACK }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("This page is locked.");
  });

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

  it("what came before goes by version, not by the list's time order: clocks can disagree", () => {
    const row = (version: number, text: string): PageHistoryItem => ({ kind: "ai_edit", at: NOW, version, edited_by: "agent_refresh", text });
    // Version 1 lists between 3 and 2: a clock was ahead when it was saved.
    const rows = [row(3, "One. Two. Three."), row(1, "One."), row(2, "One. Two.")];
    expect(historyTexts(rows, rows[0]).before).toBe("One. Two.");
    expect(historyTexts(rows, rows[2]).before).toBe("One.");
    expect(historyTexts(rows, rows[1]).before).toBeNull();
    const from = (version: number, text: string): PageHistoryItem => ({
      kind: "source_update", at: NOW, version: 1,
      source: { page_id: "page-src", title: "Lisbon trams", version, relied_on_version: 1, pending: true, text },
    });
    const sources = [from(6, "Until midnight."), from(4, "Until 10 pm."), from(5, "Until 11 pm.")];
    expect(historyTexts(sources, sources[0]).before).toBe("Until 11 pm.");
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

  it("an archived page's history offers no way back", async () => {
    const user = renderInfo(true);
    await user.click(screen.getByRole("button", { name: /See what changed: Updated by ChatGPT/ }));
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByTestId("history-change-text");
    expect(within(dialog).queryByRole("button", { name: /Put back|Restore/ })).toBeNull();
  });

  it("UX-HIST-2: opening an entry shows what that change did to the text", async () => {
    const user = renderInfo();
    await user.click(screen.getByRole("button", { name: /See what changed: .*Lisbon trams/ }));
    const dialog = await screen.findByRole("dialog");
    const text = await within(dialog).findByTestId("history-change-text");
    // A one-sentence edit shows as the sentence with only its changed words marked.
    const changed = text.querySelector('[data-page-change="changed"]');
    expect(changed?.textContent).toBe("ChangedTram 28 runs until Removed: 10Added: 11 pm.");
    expect(text.querySelector('[data-page-change="removed"], [data-page-change="added"]')).toBeNull();
    expect(getPageRevisions).toHaveBeenCalledWith("page-1", true);
    await user.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it.each([["fails again", false], ["works", true]])("a change that could not load can be asked for again, and Escape still closes it when the retry %s", async (_name, works) => {
    const current: PageHistoryItem = { kind: "ai_edit", at: NOW - 5, version: 2, edited_by: "agent_refresh", text: "kept new" };
    const earlier: PageHistoryItem = { kind: "person_edit", at: NOW - 9, version: 1, edited_by: "manual_edit", text: "kept old" };
    const asked = getPageRevisions.mock.calls.length;
    getPageRevisions.mockRejectedValueOnce(new Error("read failed"));
    // A slow second read, so the answer comes after the click.
    getPageRevisions.mockImplementationOnce(() => new Promise((resolve, reject) => setTimeout(() => works
      ? resolve({ page_id: "page-1", current_version: 2, user_edited: true, entries: [], history: [current, earlier] })
      : reject(new Error("read failed")), 30)) as never);
    const onClose = vi.fn();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <HistoryChangeDialog pageId="page-1" item={current} onClose={onClose} />
      </QueryClientProvider>,
    );
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Couldn’t load this change.");
    await userEvent.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(getPageRevisions.mock.calls.length - asked).toBe(2));
    if (works) expect((await within(dialog).findByTestId("history-change-text")).querySelector("ins")).toHaveTextContent("new");
    else await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(dialog.contains(document.activeElement)).toBe(true);
    await userEvent.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledOnce();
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
    ["an edit", "page-1@4", saved(5, "kept new")],
    ["a run of saves", "page-1@2", saved(5, "kept new", 3)],
    ["a source's new version", "page-src@5", { ...history[1], source: { ...history[1].source!, version: 6, text: "kept new" } }],
  ])("UX-HIST-2: %s whose earlier version the list dropped still shows what changed, from the stored version", async (_, before, item) => {
    stored[before] = "kept old";
    try {
      const dialog = await openWithPutBack(item, [saved(9, "Nine."), item, saved(1, "One.")]);
      const text = await within(dialog).findByTestId("history-change-text");
      expect(text.querySelector("del")).toHaveTextContent("old");
      expect(text.querySelector("ins")).toHaveTextContent("new");
      expect(within(dialog).queryByText(/Earlier text is unavailable/)).toBeNull();
    } finally {
      delete stored[before];
    }
  });

  it.each([
    ["the web's 404", Object.assign(new Error('{"error":"page not found"}'), { status: 404 })],
    ["a team server's words", new Error('{"error":"page not found"}')],
  ])("UX-HIST-2: a team member whose server no longer gives the earlier version still sees the version's text (%s)", async (_, error) => {
    getPageVersion.mockRejectedValueOnce(error);
    const dialog = await openWithPutBack(saved(5, "kept new"), [saved(5, "kept new"), saved(1, "One.")]);
    expect(await within(dialog).findByText(/Earlier text is unavailable/)).toBeInTheDocument();
    expect(within(dialog).queryByRole("alert")).toBeNull();
  });

  it("UX-HIST-2: a stored version that could not be read can be asked for again", async () => {
    getPageVersion.mockRejectedValueOnce(new Error("connection refused")).mockResolvedValueOnce("kept old");
    const dialog = await openWithPutBack(saved(5, "kept new"), [saved(5, "kept new"), saved(1, "One.")]);
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Couldn’t load this change.");
    await userEvent.click(within(dialog).getByRole("button", { name: "Try again" }));
    expect((await within(dialog).findByTestId("history-change-text")).querySelector("del")).toHaveTextContent("old");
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
    Array.from({ length: 10 }, (_, i) => reworded[i + 1] ?? `Line ${i + 1} stays as it was.`).join("\n\n");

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
    const block = text.querySelector("[data-page-change]");
    expect(block?.getAttribute("data-page-change")).toBe("changed");
    expect(scrollIntoView.mock.contexts[0]).toBe(block);
    // At the start of the change, so one taller than the view does not open with its first lines above it.
    expect(scrollIntoView.mock.calls[0]).toEqual([{ block: "start" }]);
    // Then its first changed word, which moves nothing when it already shows.
    const first = block?.querySelector("ins, del");
    expect(first?.textContent).toBe("Removed: was.");
    expect(scrollIntoView.mock.contexts[1]).toBe(first);
    expect(scrollIntoView.mock.calls[1]).toEqual([{ block: "nearest" }]);
  });

  it("opens at the first changed word of a long block, not at the block's top", async () => {
    // One paragraph of many lines, changed only in its last line.
    const paragraph = (last: string) => [...Array.from({ length: 40 }, (_, i) => `Line ${i + 1} of the paragraph.`), last].join("\n");
    const text = await open(paragraph("The end."), paragraph("The very end."));
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
    const last = scrollIntoView.mock.contexts[scrollIntoView.mock.contexts.length - 1] as Element;
    expect(last).toBe(text.querySelector("ins, del"));
    expect(last.textContent).toBe("Added: very ");
  });

  it("opens at the first change's own words, not at struck-through text the change left alone", async () => {
    // Two unchanged blocks show unfolded, the first with ~~struck~~ Markdown, which also reads as a <del>.
    const page = (third: string) => ["~~Old plan~~ stays as it was.", "Line 2 stays as it was.", third].join("\n\n");
    const text = await open(page("Line 3 was short."), page("Line 3 was short, and now says more."));
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
    expect(text.querySelector("del")?.textContent).toBe("Old plan");
    const block = text.querySelector("[data-page-change]");
    const last = scrollIntoView.mock.contexts[scrollIntoView.mock.contexts.length - 1] as Element;
    expect(last).toBe(block?.querySelector("ins, del"));
  });

  it("keeps the reader's place when the page around the dialog draws again", async () => {
    const after = lines({ 6: "Line 6 stays as it was, and now says more." });
    const current: PageHistoryItem = { kind: "ai_edit", at: NOW - 5, version: 2, edited_by: "agent_refresh", text: after };
    const earlier: PageHistoryItem = { kind: "person_edit", at: NOW - 9, version: 1, edited_by: "manual_edit", text: lines() };
    getPageRevisions.mockResolvedValueOnce({ page_id: "page-1", current_version: 2, user_edited: true, entries: [], history: [current, earlier] });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const dialog = (item: PageHistoryItem) => (
      <QueryClientProvider client={client}>
        <HistoryChangeDialog pageId="page-1" item={item} onClose={vi.fn()} />
      </QueryClientProvider>
    );
    const { rerender } = render(dialog(current));
    await within(await screen.findByRole("dialog")).findByTestId("history-change-text");
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
    const calls = scrollIntoView.mock.calls.length;
    // The opener builds the same change again as a new object on each draw.
    rerender(dialog({ ...current }));
    expect(scrollIntoView.mock.calls.length).toBe(calls);
  });

  it("keeps Tab and Shift+Tab inside the dialog, so Escape still closes it", async () => {
    const onClose = vi.fn();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <button type="button">Behind</button>
        <HistoryChangeDialog pageId="page-1" item={history[0]} action={<button type="button">Act</button>} onClose={onClose} />
      </QueryClientProvider>,
    );
    const user = userEvent.setup();
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByTestId("history-change-text");
    const close = within(dialog).getByRole("button", { name: "Close" });
    expect(document.activeElement).toBe(dialog);
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(close);
    await user.tab();
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Act" }));
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(close);
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledOnce();
  });
});
