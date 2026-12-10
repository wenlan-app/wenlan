// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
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
});
