// SPDX-License-Identifier: AGPL-3.0-only
import { describe, it, expect, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type {
  MemoryItem,
  PageChangelogEntry,
  PageCitation,
  PageSourceWithMemory,
} from "../../../lib/tauri";
import PageInfo from "./PageInfo";

const memory = (id: string, over: Partial<MemoryItem> = {}): MemoryItem => ({
  source_id: id,
  title: `Title ${id}`,
  content: `Content of ${id}.`,
  summary: null,
  memory_type: "memory",
  domain: null,
  source_agent: "claude-code",
  confidence: null,
  confirmed: true,
  pinned: false,
  supersedes: null,
  last_modified: 1_700_000_000,
  chunk_count: 1,
  ...over,
});

const source = (id: string, over: Partial<MemoryItem> = {}): PageSourceWithMemory => ({
  source: { page_id: "page-1", memory_source_id: id, linked_at: 0 },
  memory: memory(id, over),
});

const cite = (
  occurrence: number,
  marker: number,
  locator: string,
  over: Partial<PageCitation> = {},
): PageCitation => ({
  occurrence,
  marker,
  source_kind: "memory",
  locator,
  score: 0.9,
  status: "verified",
  scope: "sentence",
  ...over,
});

const revision = (over: Partial<PageChangelogEntry> = {}): PageChangelogEntry => ({
  version: 2,
  at: Math.floor(Date.now() / 1000),
  edited_by: "distill",
  delta_summary: "Added backlinks",
  incoming_source_ids: ["mem-1"],
  ...over,
});

function renderInfo(over: Partial<React.ComponentProps<typeof PageInfo>> = {}) {
  const onMemoryClick = vi.fn();
  const onPageClick = vi.fn();
  const utils = render(
    <PageInfo
      sourceCount={0}
      sources={[]}
      inbound={[]}
      revisions={[]}
      citations={undefined}
      citationState="none"
      onMemoryClick={onMemoryClick}
      onPageClick={onPageClick}
      {...over}
    />,
  );
  return { onMemoryClick, onPageClick, user: userEvent.setup(), ...utils };
}

describe("PageInfo", () => {
  it("shows scoped selection impacts and an unavailable fallback", () => {
    renderInfo({ embedded: true, selectionImpacts: [{ reason: "selection_removed", titles: ["RAGChecker"], unavailable: true }, { reason: "disconnected", titles: [], unavailable: true }] });
    expect(screen.getByRole("heading", { name: "Zotero change details" })).toBeInTheDocument();
    expect(screen.getByText("RAGChecker")).toBeInTheDocument();
    expect(screen.getByText("No longer in the synchronized Zotero selection.")).toBeInTheDocument();
    expect(screen.getByText("The Zotero connection was disconnected.")).toBeInTheDocument();
    expect(screen.getAllByText("Some affected sources are unavailable.")).toHaveLength(2);
  });
  it("always renders, with zero counts in the summary line", () => {
    renderInfo();
    expect(
      screen.getByText("0 backlinks · 0 revisions · 0 sources"),
    ).toBeInTheDocument();
  });

  it("orders sections backlinks, revisions, sources — unique info first", async () => {
    const { user } = renderInfo({
      sourceCount: 1,
      sources: [source("mem-a")],
      inbound: [{ source_page_id: "page-uuid-42", label: "Inbound Mention" }],
      revisions: [revision()],
    });
    await user.click(screen.getByText(/Page info/i));
    const headings = screen.getAllByRole("heading", { level: 4 });
    expect(headings.map((h) => h.textContent)).toEqual([
      "Backlinks",
      "Revision history",
      "Sources",
    ]);
  });

  it("caps sources at 5 with a show-all expander", async () => {
    const ids = ["mem-1", "mem-2", "mem-3", "mem-4", "mem-5", "mem-6", "mem-7"];
    const { user } = renderInfo({
      sourceCount: ids.length,
      sources: ids.map((id) => source(id)),
    });
    await user.click(screen.getByText(/Page info/i));
    expect(screen.getAllByTestId("page-info-source-row")).toHaveLength(5);
    await user.click(screen.getByRole("button", { name: "Show all 7 sources" }));
    expect(screen.getAllByTestId("page-info-source-row")).toHaveLength(7);
    expect(screen.queryByRole("button", { name: /Show all/ })).toBeNull();
  });

  it("UX-ADD-4 labels an imported chat turn as a chat transcript, never as the person's fact", async () => {
    const { user } = renderInfo({
      sourceCount: 2,
      sources: [
        source("import_claude_c1", { memory_type: "fact", conversation_text: true }),
        source("mem-own", { memory_type: "decision" }),
      ],
    });
    await user.click(screen.getByText(/Page info/i));
    const [turn, own] = screen.getAllByTestId("page-info-source-row");
    expect(within(turn).getByText("Conversation")).toBeInTheDocument();
    expect(within(turn).queryByText("fact")).toBeNull();
    expect(within(own).getByText("decision")).toBeInTheDocument();
  });

  it("caps revisions at 3 newest-first regardless of daemon order", async () => {
    // Daemon returns ascending; the cap must keep the newest.
    const { user } = renderInfo({
      revisions: [1, 2, 3, 4, 5].map((v) =>
        revision({ version: v, delta_summary: `Delta v${v}` }),
      ),
    });
    await user.click(screen.getByText(/Page info/i));
    expect(screen.getByText("Delta v5")).toBeInTheDocument();
    expect(screen.getByText("Delta v3")).toBeInTheDocument();
    expect(screen.queryByText("Delta v2")).toBeNull();
    await user.click(
      screen.getByRole("button", { name: "Show all 5 revisions" }),
    );
    expect(screen.getByText("Delta v1")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Show latest 3" }));
    expect(screen.queryByText("Delta v1")).not.toBeInTheDocument();
    expect(screen.getByText("Delta v5")).toBeInTheDocument();
  });

  it("is collapsed by default and expands on summary click", async () => {
    const { user } = renderInfo({
      sourceCount: 1,
      sources: [source("mem-1")],
    });
    expect(screen.getByText("Title mem-1")).not.toBeVisible();
    await user.click(screen.getByText(/Page info/i));
    expect(screen.getByText("Title mem-1")).toBeVisible();
  });

  it("orders sources by first citation occurrence, then uncited by recency", async () => {
    const { user } = renderInfo({
      sourceCount: 3,
      sources: [
        source("mem-a", { last_modified: 300 }),
        source("mem-b", { last_modified: 100 }),
        source("mem-c", { last_modified: 200 }),
      ],
      citations: [cite(1, 1, "mem-b"), cite(2, 2, "mem-a")],
      citationState: "cited",
    });
    await user.click(screen.getByText(/Page info/i));
    const rows = screen.getAllByTestId("page-info-source-row");
    expect(within(rows[0]).getByText("Title mem-b")).toBeInTheDocument();
    expect(within(rows[1]).getByText("Title mem-a")).toBeInTheDocument();
    expect(within(rows[2]).getByText("Title mem-c")).toBeInTheDocument();
  });

  it("shows a replacement for an unavailable cited source without transferring its citation state", async () => {
    const replaced = (
      locator: string,
      title: string,
      replacementId = `replacement-${locator}`,
    ): PageSourceWithMemory => ({
      source: { page_id: "page-1", memory_source_id: locator, linked_at: 0 },
      memory: null,
      replacement: { source_id: replacementId, title },
    });
    const { user, onMemoryClick } = renderInfo({
      sourceCount: 6,
      sources: [
        replaced("old-b", "mem_abc123", "shared"),
        replaced("old-c", "Duplicate replacement", "shared"),
        { source: { page_id: "page-1", memory_source_id: "gone", linked_at: 0 }, memory: null },
        replaced("old-a", "Restored A"),
        replaced("old-d", "mem_opaque123"),
        source("shared"),
      ],
      citations: [
        cite(1, 1, "old-a", { status: "unverified" }),
        cite(2, 2, "old-b"),
        cite(3, 3, "old-c"),
        cite(4, 4, "old-d"),
        cite(5, 5, "shared"),
      ],
      citationState: "cited",
    });

    await user.click(screen.getByText(/Page info/i));

    const rows = screen.getAllByTestId("page-info-source-row");
    expect(rows).toHaveLength(3);
    expect(screen.getByText("1 source unavailable")).toBeInTheDocument();
    expect(rows[0]).toHaveTextContent("Source replaced · Restored A");
    expect(rows[1]).toHaveTextContent("Open replacement");
    expect(rows[2]).toHaveTextContent("Title shared");
    expect(rows[2]).toHaveTextContent("Also replaces 2 earlier sources");
    expect(screen.queryByText(/replacement-old-|old-[abcd]|gone|mem_abc123|mem_opaque123|Duplicate replacement/)).toBeNull();
    expect(within(rows[0]).queryByText("not confirmed by its source")).toBeNull();

    await user.click(within(rows[0]).getByRole("button"));
    expect(onMemoryClick).toHaveBeenCalledWith("replacement-old-a");
  });

  it.each([
    ["A private memory", "Outside this Space · A private memory"],
    ["mem_private123", "Link outside this Space"],
  ])("opens an outside source with the label %s without showing its id or evidence", async (title, label) => {
    const originalId = "mem_private123";
    const { user, onMemoryClick } = renderInfo({
      sourceCount: 2,
      sources: [
        {
          source: { page_id: "page-1", memory_source_id: originalId, linked_at: 0 },
          memory: null,
          reference: { title },
        },
        {
          source: { page_id: "page-1", memory_source_id: "old-source", linked_at: 0 },
          memory: null,
          replacement: { source_id: originalId, title: "Duplicate title" },
        },
      ],
      citations: [cite(1, 1, originalId, { status: "unverified" })],
      citationState: "cited",
    });

    await user.click(screen.getByText(/Page info/i));
    const rows = screen.getAllByTestId("page-info-source-row");
    expect(rows).toHaveLength(1);
    const link = within(rows[0]).getByRole("button", {
      name: label,
    });
    expect(rows[0]).toHaveTextContent("Also replaces 1 earlier source");
    expect(
      within(rows[0]).queryByText(/not confirmed by its source|Duplicate title|old-source/),
    ).toBeNull();
    expect(screen.queryByText(originalId)).toBeNull();
    expect(screen.queryByText("1 source unavailable")).toBeNull();

    await user.click(link);
    expect(onMemoryClick).toHaveBeenCalledWith(originalId);
  });

  it("tags sources that carry unverified citations and opens memories on click", async () => {
    const { user, onMemoryClick } = renderInfo({
      sourceCount: 1,
      sources: [source("mem-a")],
      citations: [cite(1, 1, "mem-a", { status: "unverified" })],
      citationState: "cited",
    });
    await user.click(screen.getByText(/Page info/i));
    const row = screen.getByTestId("page-info-source-row");
    expect(within(row).getByText("not confirmed by its source")).toBeInTheDocument();
    await user.click(within(row).getByRole("button"));
    expect(onMemoryClick).toHaveBeenCalledWith("mem-a");
  });

  it("counts unchecked citations separately from unsupported ones", async () => {
    const { user } = renderInfo({
      sourceCount: 1,
      sources: [source("mem-a")],
      citations: [cite(1, 1, "mem-a", { status: "unevaluated" })],
      citationState: "cited",
    });
    await user.click(screen.getByText(/Page info/i));
    expect(screen.getByText("Citations: 1 (0 unverified, 1 not checked yet)")).toBeInTheDocument();
  });

  it("shows backlinks by label without raw page ids", async () => {
    const { user, onPageClick } = renderInfo({
      inbound: [{ source_page_id: "page-uuid-42", label: "Inbound Mention" }],
    });
    await user.click(screen.getByText(/Page info/i));
    await user.click(screen.getByRole("button", { name: "Inbound Mention" }));
    expect(onPageClick).toHaveBeenCalledWith("page-uuid-42");
    expect(screen.queryByText(/page-uuid-42/)).toBeNull();
  });

  it("renders revisions with a citations_summary chip", async () => {
    const { user } = renderInfo({
      revisions: [revision({ citations_summary: "3 verified, 1 unverified" })],
    });
    await user.click(screen.getByText(/Page info/i));
    expect(screen.getByText("v2")).toBeInTheDocument();
    expect(screen.getByText("Added backlinks")).toBeInTheDocument();
    expect(screen.getByText("3 verified, 1 unverified")).toBeInTheDocument();
  });

  it("shows a compact loading line while history has no entries yet", async () => {
    const { user } = renderInfo({ revisionsLoading: true });
    expect(screen.getByRole("heading", { name: "Revision history" })).toBeInTheDocument();
    expect(screen.getByText("Loading revision history…")).toBeInTheDocument();
    await user.click(screen.getByText("Page info"));
    expect(screen.getByText("Loading revision history…")).toBeVisible();
  });

  it("keeps stale revisions readable and retries a failed history load", async () => {
    const onRetryRevisions = vi.fn();
    const { user } = renderInfo({
      revisions: [revision({ delta_summary: "Previously loaded change" })],
      revisionsError: true,
      onRetryRevisions,
    });

    await user.click(screen.getByText("Page info"));
    expect(screen.getByText("Previously loaded change")).toBeVisible();
    expect(screen.getByRole("alert")).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Could not load revision history.",
    );
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(onRetryRevisions).toHaveBeenCalledOnce();
  });

  it("shows a failed empty history as an error section, while successful empty history stays quiet", () => {
    const { rerender } = renderInfo({ revisionsError: true });
    expect(screen.getByRole("heading", { name: "Revision history" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();

    rerender(
      <PageInfo
        sourceCount={0}
        sources={[]}
        inbound={[]}
        revisions={[]}
        citations={undefined}
        citationState="none"
        onMemoryClick={vi.fn()}
      />,
    );
    expect(screen.queryByRole("heading", { name: "Revision history" })).toBeNull();
  });

  it("shows the citation count diagnosability line", async () => {
    const { user } = renderInfo({
      citations: [cite(1, 1, "mem-a"), cite(2, 2, "mem-b", { status: "unverified" })],
      citationState: "cited",
    });
    await user.click(screen.getByText(/Page info/i));
    expect(screen.getByText("Citations: 2 (1 unverified, 0 not checked yet)")).toBeInTheDocument();
  });

  it("explains stripped states", async () => {
    const { user } = renderInfo({ citationState: "stripped-empty" });
    await user.click(screen.getByText(/Page info/i));
    expect(
      screen.getByText("Citations cleared by edit. Rebuild to restore"),
    ).toBeInTheDocument();
  });

  it("explains mismatch fallback", async () => {
    const { user } = renderInfo({ citationState: "stripped-mismatch" });
    await user.click(screen.getByText(/Page info/i));
    expect(
      screen.getByText("Citation data mismatched. Rebuild to repair"),
    ).toBeInTheDocument();
  });

  it("omits the diagnosability line when there are no citations and no markers", async () => {
    const { user } = renderInfo({ citationState: "none" });
    await user.click(screen.getByText(/Page info/i));
    expect(screen.queryByText(/Citations/)).toBeNull();
  });
});
