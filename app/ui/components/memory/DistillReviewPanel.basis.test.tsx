// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { BasisPendingEntry, CodeBasisPendingEntry, DistillReviewResponse } from "../../lib/tauri";

vi.mock("../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/tauri")>()),
  distillReview: vi.fn(),
  listPendingRevisions: vi.fn(),
  listRefinements: vi.fn(),
  listUnconfirmedMemories: vi.fn(),
  listRecentChanges: vi.fn(),
  listBasisPending: vi.fn(),
  listCodeBasisPending: vi.fn(),
  // A daemon without the routing endpoint: no background check, so every changed row is a person's.
  getResolvedRouting: vi.fn().mockResolvedValue(null),
}));

import {
  distillReview,
  listBasisPending,
  listCodeBasisPending,
  listPendingRevisions,
  listRecentChanges,
  listRefinements,
  listUnconfirmedMemories,
} from "../../lib/tauri";
import DistillReviewPanel from "./DistillReviewPanel";
import { BASIS_UPDATES_REVIEW_ID } from "./page/useBasisActions";

const empty: DistillReviewResponse = {
  pages_created: 0,
  scoped: false,
  created_ids: [],
  pending: [],
  stale_pages: [],
  stale_truncated: false,
  orphan_topics: [],
};

const pricing: BasisPendingEntry = {
  basis_page_id: "pricing",
  title: "Pricing",
  state: "pending",
  changed_version: 4,
  citers: [{ page_id: "note-1", title: "Launch plan", minor_only: false }],
};

const codeNote = (pageId: string): CodeBasisPendingEntry => ({
  page_id: pageId,
  title: `Note ${pageId}`,
  pending: [{
    repo_root: "/repo", path: "src/auth.rs", line_start: 10, line_end: 20, state: "pending",
  }],
});

function renderPanel(initialReviewItemId?: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  render(<QueryClientProvider client={client}>
    <DistillReviewPanel
      initialReviewItemId={initialReviewItemId}
      onBack={vi.fn()}
      onPageClick={vi.fn()}
      onMemoryClick={vi.fn()}
      onOpenActivity={vi.fn()}
    />
  </QueryClientProvider>);
}

beforeEach(() => {
  localStorage.clear();
  vi.mocked(distillReview).mockResolvedValue(empty);
  vi.mocked(listPendingRevisions).mockResolvedValue([]);
  vi.mocked(listRefinements).mockResolvedValue({ proposals: [] });
  vi.mocked(listUnconfirmedMemories).mockResolvedValue([]);
  vi.mocked(listRecentChanges).mockResolvedValue([]);
  vi.mocked(listCodeBasisPending).mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
  vi.mocked(listBasisPending).mockReset();
  vi.mocked(listCodeBasisPending).mockReset();
});

describe("DistillReviewPanel source updates", () => {
  it("shows a group for notes whose source note changed, and is not 'all caught up'", async () => {
    vi.mocked(listBasisPending).mockResolvedValue([pricing]);
    renderPanel();

    expect(await screen.findByRole("region", { name: "Source updates" })).toBeInTheDocument();
    expect(screen.getByText("“Pricing” changed. 1 page follows it")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "All caught up" })).toBeNull();
  });

  it("shows no group, and stays 'all caught up', when no note is waiting", async () => {
    vi.mocked(listBasisPending).mockResolvedValue([]);
    renderPanel();

    expect(await screen.findByRole("heading", { name: "All caught up" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Source updates" })).toBeNull();
  });

  it("re-reads the group when the person presses Refresh", async () => {
    vi.mocked(listBasisPending).mockResolvedValue([]);
    renderPanel();
    await screen.findByRole("heading", { name: "All caught up" });

    vi.mocked(listBasisPending).mockResolvedValue([pricing]);
    fireEvent.click(screen.getAllByRole("button", { name: "Refresh" })[0]);

    expect(await screen.findByRole("region", { name: "Source updates" })).toBeInTheDocument();
  });

  it("scrolls to the group when Home sent the person here for it", async () => {
    vi.mocked(listBasisPending).mockResolvedValue([pricing]);
    const scroll = vi.fn();
    const original = HTMLElement.prototype.scrollIntoView;
    HTMLElement.prototype.scrollIntoView = scroll;
    try {
      renderPanel(BASIS_UPDATES_REVIEW_ID);
      await screen.findByRole("region", { name: "Source updates" });
      await waitFor(() => expect(scroll).toHaveBeenCalled());
      // The group id is not a queue item, so the queue is not asked for one.
      expect(screen.queryByText(/could not be found/i)).toBeNull();
    } finally {
      HTMLElement.prototype.scrollIntoView = original;
    }
  });

  it("counts the notes whose code changed under the All chip, like the group listing them", async () => {
    vi.mocked(listBasisPending).mockResolvedValue([]);
    vi.mocked(listCodeBasisPending).mockResolvedValue([codeNote("a"), codeNote("b"), codeNote("c")]);
    renderPanel();

    const group = await screen.findByRole("region", { name: "Code changed" });
    expect(group).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^All\s*3$/ })).toBeInTheDocument();
  });

  it("adds the source-update and code-change notes together under the All chip", async () => {
    vi.mocked(listBasisPending).mockResolvedValue([pricing]);
    vi.mocked(listCodeBasisPending).mockResolvedValue([codeNote("a"), codeNote("b")]);
    renderPanel();

    await screen.findByRole("region", { name: "Code changed" });
    expect(screen.getByRole("button", { name: /^All\s*3$/ })).toBeInTheDocument();
    // The header says the same number as the chip.
    expect(screen.getByText("3 to decide")).toBeInTheDocument();
  });

  it("shows one consistent set of numbers for a real-shaped library", async () => {
    const refinement = (id: string, action: string, source_ids: string[], payload: object) => ({
      id, action, source_ids, payload: { action, ...payload }, confidence: 0.8, created_at: "2026-12-01T00:00:00Z",
    });
    vi.mocked(listRefinements).mockResolvedValue({
      proposals: [
        refinement("contra", "detect_contradiction", ["mem-new", "mem-old"], {}),
        ...Array.from({ length: 44 }, (_, i) =>
          refinement(`merge-${i}`, "page_merge", [`l${i}`, `r${i}`], { left_page_id: `l${i}`, right_page_id: `r${i}` })),
      ],
    } as never);
    vi.mocked(listPendingRevisions).mockResolvedValue([{
      target_source_id: "mem_t", revision_source_id: "mem_t_rev", revision_content: "New text",
      source_agent: "claude-code", last_modified: 1_760_000_000, target_kind: "memory",
    }] as never);
    vi.mocked(distillReview).mockResolvedValue({
      ...empty,
      stale_pages: Array.from({ length: 10 }, (_, i) => ({
        page_id: `stale-${i}`, title: `Stale ${i}`, summary: null, source_memory_ids: [],
        sources_updated_count: 1, stale_reason: "source_updated", user_edited: false,
      })),
      stale_truncated: true,
      stale_total: 49,
    });
    vi.mocked(listBasisPending).mockResolvedValue(
      Array.from({ length: 8 }, (_, i) => ({ ...pricing, basis_page_id: `b${i}`, title: `Basis ${i}` })),
    );
    renderPanel();
    await screen.findByRole("region", { name: "Source updates" });

    // 1 revision + 1 contradiction + (44 decisions + 8 source updates) pages.
    // The 49 pages that are only out of date count nowhere (UX-REVIEW-2).
    await waitFor(() => expect(screen.getByText(/to decide$/).textContent).toBe("54 to decide"));
    const chip = (name: string) => {
      const el = screen.getByRole("button", { name: new RegExp(`^${name}\\s*\\d+\\+?$`) });
      return el.textContent!.replace(name, "").trim();
    };
    const chipNumbers = ["Revisions", "Conflicts", "Pages"].map((n) => Number(chip(n)));
    expect(chipNumbers).toEqual([1, 1, 52]);
    expect(chip("All")).toBe("54");
    expect(chipNumbers.reduce((a, b) => a + b, 0)).toBe(54);

    // Each heading counts its own rows, and the Pages chip is their sum.
    // The count span is aria-hidden, so the heading's name is its title alone.
    const heading = (name: string) => {
      const el = screen.getByRole("heading", { name });
      return Number(el.textContent!.replace(name, "").trim());
    };
    expect(screen.getAllByRole("button", { name: "Review Page merge" })).toHaveLength(44);
    expect(heading("Pages")).toBe(44);
    expect(heading("Source updates")).toBe(8);
    expect(44 + 8).toBe(chipNumbers[2]);
    // No heading for the out-of-date pages: one quiet line with the true total.
    expect(screen.queryByRole("heading", { name: "Pages with new sources" })).toBeNull();
    expect(screen.getByText("49 pages may be out of date.")).toBeInTheDocument();
    // No "+" anywhere: the daemon reported the true total.
    expect(screen.queryByText(/\d+\+/)).toBeNull();
  });

  it("does not claim all caught up when the source-updates request fails, and offers retry", async () => {
    vi.mocked(listBasisPending).mockRejectedValue(new Error("HTTP GET returned 500"));
    renderPanel();

    // Nothing at all is listed, so this is the load-failed block, the same
    // one a failed queue gets — not "All caught up".
    expect(
      await screen.findByRole("heading", { name: "Couldn't load review items." }),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "All caught up" })).toBeNull();
  });

  it("does not say review complete in the dialog when the count could not load", async () => {
    vi.mocked(listBasisPending).mockRejectedValue(new Error("HTTP GET returned 500"));
    vi.mocked(distillReview).mockResolvedValue({
      ...empty,
      stale_pages: [{
        page_id: "stale-0", title: "Old page", summary: null, source_memory_ids: [],
        sources_updated_count: 1, stale_reason: "source_updated", user_edited: false,
      }],
    });
    renderPanel();

    // The panel already says the count is unknown; hiding the one page it
    // could list must not turn that unknown into zero in the dialog.
    expect(
      await screen.findByRole("heading", { name: "Couldn't load review items." }),
    ).toBeInTheDocument();
    fireEvent.click(await screen.findByRole("button", { name: "Show" }));
    fireEvent.click(screen.getByRole("button", { name: "Review Old page" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Hide" }));

    expect(
      await within(dialog).findByRole("heading", { name: "Couldn't load review items." }),
    ).toBeInTheDocument();
    expect(within(dialog).queryByText("Review complete")).toBeNull();
  });
});
