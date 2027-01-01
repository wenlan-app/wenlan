// SPDX-License-Identifier: AGPL-3.0-only
import { describe, it, expect, vi, beforeEach } from "vitest";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import DistillReviewPanel from "./DistillReviewPanel";
import { DISTILL_REVIEW_SESSION_QUERY_KEY } from "./pages/pageReviewSignals";
import {
  EXAMPLE_REVIEW_ITEMS,
  exampleReviewLabel,
  isExampleReviewItem,
  seedReviewExampleCaches,
} from "./reviewExamples";
import type {
  DistillReviewResponse,
  MemoryItem,
  PendingRevisionItem,
} from "../../lib/tauri";

vi.mock("../../lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../lib/tauri")>("../../lib/tauri");
  return {
    ...actual,
    distillReview: vi.fn(),
    listPendingRevisions: vi.fn(),
    acceptPendingRevision: vi.fn(),
    dismissPendingRevision: vi.fn(),
    listRefinements: vi.fn(),
    acceptRefinement: vi.fn(),
    rejectRefinement: vi.fn(),
    listUnconfirmedMemories: vi.fn(),
    confirmMemory: vi.fn(),
    deleteMemory: vi.fn(),
    getMemoryDetail: vi.fn(),
    getEntityDetail: vi.fn(),
    getPage: vi.fn(),
    getPageSources: vi.fn(),
    search: vi.fn(),
    redistillPage: vi.fn(),
    listRecentChanges: vi.fn(),
    clipboardWrite: vi.fn(),
    listAgents: vi.fn(),
    // The panel now gates "All caught up" on these too, so they must settle
    // empty here rather than reach a daemon that is not there. Their own
    // rows and failures are covered in DistillReviewPanel.basis.test.tsx.
    listBasisPending: vi.fn().mockResolvedValue([]),
    listCodeBasisPending: vi.fn().mockResolvedValue([]),
    getResolvedRouting: vi.fn().mockResolvedValue(null),
  };
});

import {
  listBasisPending,
  listAgents,
  distillReview,
  listPendingRevisions,
  acceptPendingRevision,
  dismissPendingRevision,
  listRefinements,
  acceptRefinement,
  rejectRefinement,
  listUnconfirmedMemories,
  confirmMemory,
  deleteMemory,
  getMemoryDetail,
  getEntityDetail,
  getPage,
  getPageSources,
  search,
  redistillPage,
  clipboardWrite,
  listRecentChanges,
} from "../../lib/tauri";

function renderPanel(props: Partial<React.ComponentProps<typeof DistillReviewPanel>> = {}) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  const onBack = props.onBack ?? vi.fn();
  const onPageClick = props.onPageClick ?? vi.fn();
  const onMemoryClick = props.onMemoryClick ?? vi.fn();
  const onOpenActivity = props.onOpenActivity ?? vi.fn();
  const user = userEvent.setup();
  render(
    <QueryClientProvider client={client}>
      <DistillReviewPanel initialReviewItemId={props.initialReviewItemId} onBack={onBack} onPageClick={onPageClick} onMemoryClick={onMemoryClick} onOpenActivity={onOpenActivity} />
    </QueryClientProvider>,
  );
  return { user, client, onBack, onPageClick, onMemoryClick, onOpenActivity };
}

function truncateForTest(value: string, max: number): string {
  if (max <= 0) return "";
  if (value.length <= max) return value;
  if (max <= 3) return ".".repeat(max);
  return `${value.slice(0, max - 3).trimEnd()}...`;
}

function memory(overrides: Partial<MemoryItem> & Pick<MemoryItem, "source_id" | "title" | "content">): MemoryItem {
  return {
    summary: null,
    memory_type: null,
    domain: null,
    source_agent: null,
    confidence: null,
    confirmed: true,
    pinned: false,
    supersedes: null,
    last_modified: 1_760_000_000,
    chunk_count: 1,
    ...overrides,
  };
}

function revision(
  overrides: Partial<PendingRevisionItem> & Pick<PendingRevisionItem, "target_source_id" | "revision_content">,
): PendingRevisionItem {
  return {
    revision_source_id: `${overrides.target_source_id}_rev`,
    source_agent: "claude-code",
    last_modified: 1_760_000_000,
    target_kind: "memory",
    ...overrides,
  };
}

const fallbackSource =
  "Fallback content label should appear when no title or entity exists, and this preview detail must stay visible in the review panel source list even when it becomes the cluster title.";
const fallbackSecondSource =
  "A second fallback source confirms the preview keeps the first two contents.";

const reviewPayload: DistillReviewResponse = {
  pages_created: 0,
  scoped: false,
  created_ids: [],
  pending: [
    {
      source_ids: ["mem_1", "mem_2"],
      contents: [
        "This is a detailed source memory about temporal page refresh behavior.",
        "A second source memory adds routing context for the distill review panel.",
      ],
      entity_id: "entity_temporal",
      entity_name: "Temporal refresh",
      space: "Engineering",
      estimated_tokens: 180,
      centroid_embedding: [0.1, 0.2],
      existing_page_id: "page_temporal",
      existing_page_title: "Temporal page refresh",
      new_memory_count: 1,
    },
    {
      source_ids: ["mem_3"],
      contents: [fallbackSource, fallbackSecondSource],
      estimated_tokens: 80,
    },
  ],
  stale_pages: [
    {
      page_id: "page_stale",
      title: "Retrieval Pipeline",
      summary: "Source memories changed after the page compiled.",
      source_memory_ids: ["mem_old"],
      sources_updated_count: 3,
      stale_reason: "source_updated",
      user_edited: false,
    },
  ],
  stale_truncated: true,
  orphan_topics: [{ label: "Vector clocks", count: 4 }],
};

beforeEach(async () => {
  const actual = await vi.importActual<typeof import("../../lib/tauri")>("../../lib/tauri");
  vi.mocked(getPage).mockImplementation(actual.getPage);
  vi.mocked(getPageSources).mockImplementation(actual.getPageSources);
  localStorage.clear();
  vi.clearAllMocks();
  vi.mocked(listAgents).mockResolvedValue([]);
  vi.mocked(distillReview).mockResolvedValue(reviewPayload);
  vi.mocked(listRecentChanges).mockResolvedValue([]);
  vi.mocked(listBasisPending).mockResolvedValue([]);
  vi.mocked(listPendingRevisions).mockResolvedValue([]);
  vi.mocked(listRefinements).mockResolvedValue({ proposals: [] });
  vi.mocked(listUnconfirmedMemories).mockResolvedValue([]);
  vi.mocked(confirmMemory).mockResolvedValue(undefined);
  vi.mocked(deleteMemory).mockResolvedValue(undefined);
  vi.mocked(acceptPendingRevision).mockResolvedValue({
    target_source_id: "mem_target",
    revision_source_id: "mem_target_rev",
    wrote: true,
  });
  vi.mocked(dismissPendingRevision).mockResolvedValue({
    target_source_id: "mem_target",
    wrote: true,
  });
  vi.mocked(acceptRefinement).mockResolvedValue({ id: "prop_1", action_applied: "entity_merge" });
  vi.mocked(rejectRefinement).mockResolvedValue({ id: "prop_1" });
  vi.mocked(getMemoryDetail).mockResolvedValue(
    memory({ source_id: "mem_target", title: "Target memory", content: "Prefers npm for installs" }),
  );
  vi.mocked(search).mockResolvedValue([]);
  vi.mocked(redistillPage).mockResolvedValue({
    status: "ok",
    updated: true,
    hint: null,
  } as any);
  vi.mocked(getEntityDetail).mockResolvedValue({
    entity: {
      id: "ent_1",
      name: "Visual Studio Code",
      entity_type: "tool",
      domain: null,
      source_agent: null,
      confidence: null,
      confirmed: true,
      created_at: 0,
      updated_at: 0,
      memory_count: 1,
      status: "established",
      established_by: "manual",
    },
    observations: [],
    relations: [],
  });
});

/** Out-of-date pages start as one quiet line; Show opens their cards. */
async function showStalePages(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: "Show" }));
}

describe("DistillReviewPanel", () => {
  it("leaves housekeeping out of Review: duplicate merges, new terms and source repair are found on Activity", async () => {
    vi.mocked(listRefinements).mockResolvedValue({ proposals: [
      { id: "vocab", action: "vocab_promote", source_ids: ["ent_1"], payload: { action: "vocab_promote", kind: "entity", old_value: "research-method" }, confidence: 0.9, created_at: "2026-09-13T10:00:00Z" },
      { id: "merge", action: "entity_merge", source_ids: ["ent_2", "ent_1"], payload: { action: "entity_merge", existing_id: "ent_1", new_id: "ent_2", similarity: 0.9 }, confidence: 0.9, created_at: "2026-11-06T00:00:00Z" },
    ] } as unknown as Awaited<ReturnType<typeof listRefinements>>);
    renderPanel();
    expect(await screen.findByRole("heading", { name: "Review" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Review research-method" })).toBeNull();
    expect(screen.queryByRole("button", { name: /look like the same entity/ })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Merges & suggestions" })).toBeNull();
  });
  it("keeps the Source repair review a pending repair is bound to in Review, so an interrupted repair can finish", async () => {
    vi.mocked(listRefinements).mockResolvedValue({ proposals: [
      { id: "lint_review_1", action: "lint_repair_review", source_ids: ["mem-1"], payload: { action: "lint_repair_review", check_id: "check-1", occurrence_digest: "d".repeat(64), owner_binding_digest: "o".repeat(64), issue: "A quote no longer matches.", choices: ["Keep"], suggested_research_queries: [] }, confidence: 1, created_at: "2026-11-06T00:00:00Z" },
    ] } as unknown as Awaited<ReturnType<typeof listRefinements>>);
    renderPanel();
    expect(await screen.findByRole("heading", { name: "Source repair" })).toBeInTheDocument();
    expect(await screen.findByText(/\d\+? to decide/)).toBeInTheDocument();
  });
  it("loads the page review once on mount", async () => {
    const { client } = renderPanel();

    await waitFor(() => {
      expect(distillReview).toHaveBeenCalledTimes(1);
    });
    expect(client.getQueryData(DISTILL_REVIEW_SESSION_QUERY_KEY)).toEqual(reviewPayload);
    expect(client.getQueryDefaults(DISTILL_REVIEW_SESSION_QUERY_KEY)).toMatchObject({
      gcTime: Infinity,
      staleTime: Infinity,
    });
    expect(await screen.findByRole("heading", { name: "Review" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^refresh$/i })).toBeInTheDocument();
  });

  it("keeps background discovery out of decisions and offers Activity as its destination", async () => {
    const { user, onOpenActivity } = renderPanel();

    // One listed page, the list cut and no total from the daemon: the line
    // itself carries the "+", with no heading and no card while closed.
    expect(await screen.findByText("1+ pages may be out of date.")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Pages with new sources" })).toBeNull();
    expect(screen.queryByText("Retrieval Pipeline")).toBeNull();
    expect(screen.queryByText(/not all out-of-date pages are listed/i)).toBeNull();
    expect(screen.getByRole("button", { name: "Show" })).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByText(/Background discoveries are available in Activity/)).toBeInTheDocument();
    expect(screen.queryByText("Vector clocks")).toBeNull();
    expect(screen.queryByRole("heading", { name: "New page candidates" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "New topics" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Review Temporal page refresh" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Review Vector clocks" })).toBeNull();
    const filters = screen.getByRole("group", { name: "Filter reviews" });
    expect(within(filters).getByRole("button", { name: /^All0$/ })).toBeInTheDocument();
    expect(within(filters).queryByRole("button", { name: /^Pages/ })).toBeNull();
    expect(within(filters).queryByRole("button", { name: /^Candidates/ })).toBeNull();
    expect(within(filters).queryByRole("button", { name: /^Topics/ })).toBeNull();
    expect(screen.queryByText("Coffee routine")).toBeNull();
    await showStalePages(user);
    expect(screen.getByText("Retrieval Pipeline")).toBeInTheDocument();
    expect(screen.getByText(/not all out-of-date pages are listed/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Hide" })).toHaveAttribute("aria-expanded", "true");
    await user.click(screen.getByRole("button", { name: "Open Activity" }));
    expect(onOpenActivity).toHaveBeenCalledTimes(1);
    expect(distillReview).toHaveBeenCalledTimes(1);
    expect(acceptRefinement).not.toHaveBeenCalled();
  });

  it("keeps candidate source previews out of review cards", async () => {
    renderPanel();
    expect(await screen.findByText("1+ pages may be out of date.")).toBeInTheDocument();
    expect(screen.queryByText(truncateForTest(fallbackSource, 72))).toBeNull();
    expect(screen.queryByText(truncateForTest(fallbackSource, 140))).toBeNull();
    expect(screen.queryByText(fallbackSecondSource)).toBeNull();
  });

  it("opens a stale page card and refreshes it through redistill", async () => {
    const { user, onPageClick } = renderPanel();

    await showStalePages(user);
    await user.click(
      await screen.findByRole("button", { name: /Review Retrieval Pipeline/ }),
    );

    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("Page refresh")).toBeInTheDocument();
    expect(within(dialog).getByText("3 sources updated")).toBeInTheDocument();
    // No dismiss verb exists for stale pages, so the dialog never offers one.
    expect(within(dialog).queryByRole("button", { name: "Dismiss" })).toBeNull();

    await user.click(within(dialog).getByRole("button", { name: "Open page" }));
    expect(onPageClick).toHaveBeenCalledWith("page_stale");

    await user.click(within(dialog).getByRole("button", { name: "Refresh page" }));
    await waitFor(() => {
      expect(redistillPage).toHaveBeenCalledWith("page_stale");
    });
  });

  it("keeps a stale page card when the daemon has no model to rebuild it", async () => {
    vi.mocked(redistillPage).mockResolvedValue({ status: "skipped", updated: false, hint: "needs an LLM" });
    vi.mocked(clipboardWrite).mockResolvedValue(undefined);
    const { user } = renderPanel();

    await showStalePages(user);
    await user.click(
      await screen.findByRole("button", { name: /Review Retrieval Pipeline/ }),
    );
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Refresh page" }));

    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Copy command" })).toBeInTheDocument());
    expect(within(dialog).queryByRole("button", { name: "Refresh page" })).toBeNull();
    expect(within(dialog).getByText("Page refresh")).toBeInTheDocument();
    expect(within(dialog).getByText(/To update now, type \/wenlan write my pages/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Copy command" }));
    expect(clipboardWrite).toHaveBeenCalledWith("/wenlan write my pages");
  });

  it("says one source updated, and does not promise the AI tool updates the page on its next use", async () => {
    vi.mocked(distillReview).mockResolvedValue({
      ...reviewPayload,
      stale_pages: [{ ...reviewPayload.stale_pages[0], sources_updated_count: 1 }],
      stale_truncated: false,
    });
    vi.mocked(redistillPage).mockResolvedValue({ status: "skipped", updated: false, hint: "needs an LLM" });
    const { user } = renderPanel();

    await showStalePages(user);
    expect(screen.getByText("1 source updated")).toBeInTheDocument();
    await user.click(
      await screen.findByRole("button", { name: /Review Retrieval Pipeline/ }),
    );
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Refresh page" }));

    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Copy command" })).toBeInTheDocument());
    expect(within(dialog).getByText(/It stays as it is until you or your AI tool updates it/)).toBeInTheDocument();
    expect(within(dialog).queryByText(/next time it uses this page/)).toBeNull();
  });

  it("copies the Codex wording of the update command for a Codex user", async () => {
    vi.mocked(listAgents).mockResolvedValue([
      { name: "codex", agent_type: "codex", created_at: 1, last_seen_at: 2 } as Awaited<ReturnType<typeof listAgents>>[number],
    ]);
    vi.mocked(redistillPage).mockResolvedValue({ status: "skipped", updated: false, hint: "needs an LLM" });
    vi.mocked(clipboardWrite).mockResolvedValue(undefined);
    const { user } = renderPanel();

    await showStalePages(user);
    await user.click(
      await screen.findByRole("button", { name: /Review Retrieval Pipeline/ }),
    );
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Refresh page" }));
    await user.click(await within(dialog).findByRole("button", { name: "Copy command" }));
    expect(clipboardWrite).toHaveBeenCalledWith("$wenlan write my pages");
  });

  it("keeps the last successful result visible after refresh failure", async () => {
    vi.mocked(distillReview)
      .mockResolvedValueOnce(reviewPayload)
      .mockRejectedValueOnce(new Error("HTTP POST /api/distill returned 500"));
    const { user } = renderPanel();

    await showStalePages(user);
    expect(screen.getByText("Retrieval Pipeline")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /^refresh$/i }));

    expect(await screen.findByText(/HTTP POST \/api\/distill returned 500/)).toBeInTheDocument();
    expect(screen.getByText("Retrieval Pipeline")).toBeInTheDocument();
  });

  it("keeps manual refresh available after the initial load", async () => {
    const { user } = renderPanel();

    await screen.findByText("1+ pages may be out of date.");
    await user.click(screen.getByRole("button", { name: /^refresh$/i }));

    expect(distillReview).toHaveBeenCalledTimes(2);
  });
});

describe("DistillReviewPanel review queue", () => {
  it("shows all-caught-up only when the queue and discovery are both empty", async () => {
    vi.mocked(distillReview).mockResolvedValue({
      pages_created: 0,
      scoped: false,
      created_ids: [],
      pending: [],
      stale_pages: [],
      stale_truncated: false,
      orphan_topics: [],
    });
    renderPanel();

    expect(await screen.findByRole("heading", { name: "All caught up" })).toBeInTheDocument();
  });

  it("puts the + on the out-of-date line, never on the decision count, when stale pages are truncated with no total", async () => {
    vi.mocked(distillReview).mockResolvedValue({ ...reviewPayload, stale_truncated: true });
    vi.mocked(listPendingRevisions).mockResolvedValue([
      revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
    ]);
    renderPanel();
    expect(await screen.findByText("1+ pages may be out of date.")).toBeInTheDocument();
    expect(screen.getByText("1 to decide")).toBeInTheDocument();
    expect(screen.queryByText(/^\d+\+ to decide$/)).toBeNull();
  });

  it("shows the plain pending count and a singular out-of-date line when nothing is truncated", async () => {
    vi.mocked(distillReview).mockResolvedValue({ ...reviewPayload, stale_truncated: false });
    vi.mocked(listPendingRevisions).mockResolvedValue([
      revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
    ]);
    renderPanel();
    expect(await screen.findByText("1 page may be out of date.")).toBeInTheDocument();
    expect(screen.getByText(/^1 to decide$/)).toBeInTheDocument();
  });

  it("shows no decisions waiting when only background discoveries remain", async () => {
    vi.mocked(distillReview).mockResolvedValue({ ...reviewPayload, stale_pages: [], stale_truncated: false });
    renderPanel();

    expect(await screen.findByRole("heading", { name: "No decisions waiting" })).toBeInTheDocument();
    expect(screen.getByText(/Background discoveries are available in Activity/)).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "All caught up" })).toBeNull();
  });

  it("does not claim all-caught-up when the review queue fails to load, and retry reuses the existing refresh", async () => {
    vi.mocked(distillReview).mockResolvedValue({
      pages_created: 0,
      scoped: false,
      created_ids: [],
      pending: [],
      stale_pages: [],
      stale_truncated: false,
      orphan_topics: [],
    });
    vi.mocked(listRefinements).mockRejectedValue(
      new Error("HTTP GET /api/refinery/queue returned 500"),
    );

    const { user } = renderPanel();

    expect(
      await screen.findByRole("heading", { name: "Couldn't load review items." }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "All caught up" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(listRefinements).toHaveBeenCalledTimes(2);
    expect(distillReview).toHaveBeenCalledTimes(2);
  });

  it("shows an incomplete notice when the decision sources are capped with no actionable items", async () => {
    vi.mocked(distillReview).mockResolvedValue({
      pages_created: 0, scoped: false, created_ids: [], pending: [], stale_pages: [],
      stale_truncated: false, orphan_topics: [],
    });
    vi.mocked(listRefinements).mockResolvedValue({ proposals: Array.from({ length: 50 }, (_, index) => ({
      id: `unsupported-${index}`, action: "suggest_entity" as const, source_ids: ["a", "b"],
      payload: { action: "suggest_entity" as const, name_hint: `Entity ${index}` },
      confidence: 0.8, created_at: "2026-10-08 00:00:00",
    })) });
    renderPanel();

    expect(await screen.findByText("Too many review items to show at once. Some are left out.")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "All caught up" })).toBeNull();
    expect(screen.queryByRole("button", { name: /to decide/ })).toBeNull();
  });

  it("hides stale pages locally and restores them without making a daemon decision", async () => {
    const { user } = renderPanel();
    await showStalePages(user);
    await user.click(await screen.findByRole("button", { name: /Review Retrieval Pipeline/ }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Hide" }));

    expect(await screen.findByRole("button", { name: /1 hidden/ })).toBeInTheDocument();
    expect(redistillPage).not.toHaveBeenCalled();
    expect(rejectRefinement).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: /1 hidden/ }));
    await user.click(screen.getByRole("button", { name: "Restore" }));
    expect(await screen.findByRole("button", { name: /Review Retrieval Pipeline/ })).toBeInTheDocument();
  });

  it("shows the queue plus a quiet partial-load notice, no retry button, when items exist alongside a queue error", async () => {
    vi.mocked(distillReview).mockResolvedValue({
      pages_created: 0,
      scoped: false,
      created_ids: [],
      pending: [],
      stale_pages: [],
      stale_truncated: false,
      orphan_topics: [],
    });
    vi.mocked(listRefinements).mockRejectedValue(
      new Error("HTTP GET /api/refinery/queue returned 500"),
    );
    vi.mocked(listPendingRevisions).mockResolvedValue([
      revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
    ]);

    renderPanel();

    expect(await screen.findByRole("heading", { name: "Memory revisions" })).toBeInTheDocument();
    expect(
      await screen.findByText(/Some review items couldn't load/),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Couldn't load review items." })).toBeNull();
  });

  it("renders revision cards with a pending count", async () => {
    vi.mocked(listPendingRevisions).mockResolvedValue([
      revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
    ]);
    renderPanel();

    expect(await screen.findByRole("heading", { name: "Memory revisions" })).toBeInTheDocument();
    expect(screen.getByText("1 to decide")).toBeInTheDocument();
    // The card titles itself with the target memory's real name once fetched.
    expect(await screen.findByRole("button", { name: /Review Target memory/ })).toBeInTheDocument();
  });

  it("opens the diff dialog from a card and shows stripped and added words", async () => {
    vi.mocked(listPendingRevisions).mockResolvedValue([
      revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
    ]);
    const { user } = renderPanel();

    await user.click(await screen.findByRole("button", { name: /Review Target memory/ }));

    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByRole("heading", { name: "Target memory" })).toBeInTheDocument();
    await waitFor(() => {
      const dels = dialog.querySelectorAll("del");
      const inss = dialog.querySelectorAll("ins");
      expect([...dels].some((el) => el.textContent?.includes("npm"))).toBe(true);
      expect([...inss].some((el) => el.textContent?.includes("pnpm"))).toBe(true);
    });
    // Opened from a decision, the dialog walks only decisions.
    expect(within(dialog).getByText("1 of 1")).toBeInTheDocument();
  });

  it.each([false, true])("refreshes after page approval and does not advance into the out-of-date list (refresh fails: %s)", async (refreshFails) => {
    const samePage = { ...reviewPayload.stale_pages[0], page_id: "page_stale", title: "Approved page" };
    const otherPage = { ...samePage, page_id: "page_other", title: "Other stale page" };
    vi.mocked(distillReview).mockResolvedValueOnce({ ...reviewPayload, stale_pages: [samePage, otherPage], stale_truncated: false });
    if (refreshFails) vi.mocked(distillReview).mockRejectedValue(new Error("refresh offline"));
    else vi.mocked(distillReview).mockResolvedValue({ ...reviewPayload, stale_pages: [otherPage], stale_truncated: false });
    vi.mocked(listPendingRevisions).mockResolvedValueOnce([revision({ target_source_id: "page_stale", target_kind: "page", revision_content: "Updated page content" })]).mockResolvedValue([]);
    vi.mocked(getPage).mockImplementation(async (id: string) => ({ id, title: id === "page_stale" ? "Approved page" : "Other stale page", content: "Previous page content", summary: null, entity_id: null, domain: null, source_memory_ids: [], version: 1, status: "active", created_at: "2026-07-09T00:00:00Z", last_compiled: "2026-07-09T00:00:00Z", last_modified: "2026-07-09T00:00:00Z" }));
    const { user } = renderPanel();
    await showStalePages(user);
    await waitFor(() => expect(screen.getAllByRole("button", { name: /Review Approved page/ })).toHaveLength(2));
    await user.click(screen.getAllByRole("button", { name: /Review Approved page/ })[0]);
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(distillReview).toHaveBeenCalledTimes(2));
    // The dialog walks only decisions, so it finishes instead of advancing
    // to a stale card; the out-of-date list stays open behind it.
    expect(await within(dialog).findByRole("heading", { name: "Review complete" })).toBeInTheDocument();
    expect(within(dialog).queryByText("Other stale page")).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: /close/i }));
    if (refreshFails) expect(screen.getByRole("button", { name: /Review Approved page/ })).toBeInTheDocument();
    else expect(screen.queryByRole("button", { name: /Review Approved page/ })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Review Other stale page/ })).toBeInTheDocument();
    await waitFor(() => expect(listRecentChanges).toHaveBeenCalledTimes(2));
  });

  it("approves the last revision and shows the caught-up pane when nothing else is queued", async () => {
    vi.mocked(distillReview).mockResolvedValue({
      pages_created: 0,
      scoped: false,
      created_ids: [],
      pending: [],
      stale_pages: [],
      stale_truncated: false,
      orphan_topics: [],
    });
    vi.mocked(listPendingRevisions)
      .mockResolvedValueOnce([
        revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
      ])
      .mockResolvedValue([]);
    const { user } = renderPanel();

    await user.click(await screen.findByRole("button", { name: /Review Target memory/ }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Approve" }));

    await waitFor(() => {
      expect(acceptPendingRevision).toHaveBeenCalledWith("mem_target_rev");
    });
    expect(await within(dialog).findByRole("heading", { name: "Review complete" })).toBeInTheDocument();
    expect(within(dialog).getByText("You can close this review.")).toBeInTheDocument();
  });

  it("finishes after the last decision without advancing into unsupported or background items", async () => {
    vi.mocked(distillReview).mockResolvedValue({ ...reviewPayload, stale_pages: [], stale_truncated: false });
    vi.mocked(listPendingRevisions)
      .mockResolvedValueOnce([
        revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
      ])
      .mockResolvedValue([]);
    vi.mocked(listRefinements).mockResolvedValueOnce({
      proposals: [{
        id: "cross-space",
        action: "cross_space_discovery",
        source_ids: ["mem_target"],
        payload: { action: "cross_space_discovery", memory_count: 1, spaces: ["Other"] },
        confidence: 0.8,
        created_at: "2026-09-13T10:00:00Z",
      }],
    }).mockResolvedValue({ proposals: [] });
    const { user } = renderPanel();

    await user.click(await screen.findByRole("button", { name: /Review Target memory/ }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Approve" }));

    await waitFor(() => {
      expect(acceptPendingRevision).toHaveBeenCalledWith("mem_target_rev");
    });
    expect(await within(dialog).findByRole("heading", { name: "Review complete" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("heading", { name: "Vector clocks" })).toBeNull();
    expect(within(dialog).queryByRole("heading", { name: "Temporal page refresh" })).toBeNull();
    expect(acceptRefinement).not.toHaveBeenCalled();
  });

  it("dismisses a revision through the dialog", async () => {
    vi.mocked(listPendingRevisions)
      .mockResolvedValueOnce([
        revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
      ])
      .mockResolvedValue([]);
    const { user } = renderPanel();

    await user.click(await screen.findByRole("button", { name: /Review Target memory/ }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Dismiss" }));

    await waitFor(() => {
      expect(dismissPendingRevision).toHaveBeenCalledWith("mem_target_rev");
    });
  });

  it("advances to the next item after approving", async () => {
    const first = revision({ target_source_id: "mem_a", revision_content: "First revision content" });
    const second = revision({ target_source_id: "mem_b", revision_content: "Second revision content" });
    vi.mocked(listPendingRevisions)
      .mockResolvedValueOnce([first, second])
      .mockResolvedValue([second]);
    vi.mocked(getMemoryDetail).mockImplementation(async (sourceId: string) =>
      memory({ source_id: sourceId, title: `Title ${sourceId}`, content: "old content" }),
    );
    const { user } = renderPanel();

    await user.click(await screen.findByRole("button", { name: /Review Title mem_a/ }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByRole("heading", { name: "Title mem_a" })).toBeInTheDocument();
    // Two revisions; the out-of-date page is not in this dialog's list.
    expect(within(dialog).getByText("1 of 2")).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "Approve" }));

    expect(await within(dialog).findByRole("heading", { name: "Title mem_b" })).toBeInTheDocument();
    await waitFor(() => {
      expect(acceptPendingRevision).toHaveBeenCalledWith("mem_a_rev");
    });
  });

  it("opens the contradiction dialog with before/after panes and resolves it", async () => {
    vi.mocked(listRefinements).mockResolvedValue({
      proposals: [
        {
          id: "ref-contra",
          action: "detect_contradiction",
          source_ids: ["mem-new", "mem-old"],
          payload: { action: "detect_contradiction" },
          confidence: 0.78,
          created_at: "2026-07-09T00:00:00Z",
        },
      ],
    });
    vi.mocked(getMemoryDetail).mockImplementation(async (sourceId: string) =>
      memory({
        source_id: sourceId,
        title: sourceId === "mem-new" ? "New memory" : "Old memory",
        content: sourceId === "mem-new"
          ? "The project stores data in redb."
          : "The project stores data in SQLite.",
      }),
    );
    const { user } = renderPanel();

    await user.click(await screen.findByRole("button", { name: /contradicts/ }));

    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("Existing memory")).toBeInTheDocument();
    expect(within(dialog).getByText("Newer memory")).toBeInTheDocument();
    await within(dialog).findByText(/SQLite/);
    await within(dialog).findByText(/redb/);
    expect(within(dialog).getByRole("button", { name: "Keep both" })).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "Resolve" }));
    await waitFor(() => expect(acceptRefinement).toHaveBeenCalledWith("ref-contra"));
    expect(rejectRefinement).not.toHaveBeenCalled();
  });

  it("opens the page-merge strip-off dossier and merges it", async () => {
    vi.mocked(listRefinements).mockResolvedValue({
      proposals: [
        {
          id: "ref-page-merge",
          action: "page_merge",
          source_ids: ["page-keep", "page-absorb"],
          payload: {
            action: "page_merge",
            left_page_id: "page-keep",
            right_page_id: "page-absorb",
            source_overlap: 5,
            source_overlap_ratio: 1.0,
          },
          confidence: 1.0,
          created_at: "2026-07-09T00:00:00Z",
        },
      ],
    });
    vi.mocked(getPage).mockImplementation(async (id: string) => ({
      id,
      title: id === "page-keep" ? "Surviving page" : "Absorbed page",
      content: "Page body",
      summary: null,
      entity_id: null,
      domain: null,
      source_memory_ids: [],
      version: 1,
      status: "active",
      created_at: "2026-07-09T00:00:00Z",
      last_compiled: "2026-07-09T00:00:00Z",
      last_modified: "2026-07-09T00:00:00Z",
    }) as any);
    // The retiring page's 5 sources are a strict subset of the kept page's 6,
    // so the dossier ledger yields no unique retiring sources: safe verdict.
    vi.mocked(getPageSources).mockImplementation(async (id: string) => {
      const ids = id === "page-keep" ? ["m1", "m2", "m3", "m4", "m5", "m6"] : ["m1", "m2", "m3", "m4", "m5"];
      return ids.map((m) => ({
        source: { page_id: id, memory_source_id: m, linked_at: 0 },
        memory: { source_id: m, title: `Source ${m}`, content: `Evidence ${m}` },
      })) as any;
    });
    const { user } = renderPanel();

    await user.click(
      await screen.findByRole("button", { name: /“Surviving page” absorbs “Absorbed page”/ }),
    );

    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByText(/Nothing unique is lost/i);
    expect(within(dialog).getByText("Kept page")).toBeInTheDocument();
    expect(within(dialog).getByText("Retiring page")).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: /Merge pages/i }));
    await waitFor(() => expect(acceptRefinement).toHaveBeenCalledWith("ref-page-merge"));
  });

  it("shows a before/after relation pair for relation conflicts and approves", async () => {
    vi.mocked(listRefinements).mockResolvedValue({
      proposals: [
        {
          id: "ref-relation",
          action: "relation_conflict",
          source_ids: ["rel-new", "rel-old"],
          payload: {
            action: "relation_conflict",
            existing_id: "rel-old",
            new_id: "rel-new",
            from: "Lucian",
            to: "Zed",
            old_type: "EVALUATES",
            new_type: "USES_DAILY",
          },
          confidence: 0.82,
          created_at: "2026-07-09T00:00:00Z",
        },
      ],
    });
    const { user } = renderPanel();

    await user.click(await screen.findByRole("button", { name: /Lucian → Zed/ }));

    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("Current relation")).toBeInTheDocument();
    expect(within(dialog).getByText("Proposed relation")).toBeInTheDocument();
    expect(within(dialog).getByText(/EVALUATES/)).toBeInTheDocument();
    expect(within(dialog).getByText(/USES_DAILY/)).toBeInTheDocument();
    // The relation ids must never be fetched as memories.
    expect(getMemoryDetail).not.toHaveBeenCalledWith("rel-new");

    await user.click(within(dialog).getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(acceptRefinement).toHaveBeenCalledWith("ref-relation"));
  });

  it("walks the review queue revisions first, then conflicts, then page items", async () => {
    vi.mocked(distillReview).mockResolvedValue({
      ...reviewPayload,
      pending: [],
      stale_pages: [],
      stale_truncated: false,
      orphan_topics: [],
    });
    vi.mocked(listPendingRevisions).mockResolvedValue([
      revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
    ]);
    vi.mocked(listRefinements).mockResolvedValue({
      proposals: [
        {
          id: "ref-page-merge",
          action: "page_merge",
          source_ids: ["page-keep", "page-absorb"],
          payload: null,
          confidence: 1.0,
          created_at: "2026-07-09T00:00:00Z",
        },
        {
          id: "ref-contra",
          action: "detect_contradiction",
          source_ids: ["mem-new", "mem-old"],
          payload: { action: "detect_contradiction" },
          confidence: 0.78,
          created_at: "2026-07-09T00:00:00Z",
        },
      ],
    });
    const { user } = renderPanel();

    // The dialog walks one ranked list, so each item's position is its rank.
    const expected: Array<[RegExp, string]> = [
      [/Review Target memory/, "1 of 3"],
      [/contradicts/, "2 of 3"],
      [/Page merge/, "3 of 3"],
    ];
    for (const [card, position] of expected) {
      await user.click(await screen.findByRole("button", { name: card }));
      const dialog = await screen.findByRole("dialog");
      expect(within(dialog).getByText(position)).toBeInTheDocument();
      await user.keyboard("{Escape}");
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    }
  });

  it("keeps new-memory captures off the review page", async () => {
    vi.mocked(listUnconfirmedMemories).mockResolvedValue([
      {
        kind: "memory",
        id: "mem-capture",
        title: "User prefers pnpm over npm",
        snippet: "Stated while setting up the monorepo.",
        timestamp_ms: 1_782_365_080_000,
        badge: { kind: "needs_review" },
      },
    ]);
    renderPanel();

    expect(await screen.findByText(/Background discoveries are available in Activity/)).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "New memories" })).toBeNull();
    expect(screen.queryByText("User prefers pnpm over npm")).toBeNull();
    expect(confirmMemory).not.toHaveBeenCalled();
    expect(deleteMemory).not.toHaveBeenCalled();
  });

  it("keeps unsupported proposals out of cards and opens Activity without resolving them", async () => {
    vi.mocked(listRefinements)
      .mockResolvedValueOnce({
        proposals: [
          {
            id: "prop_entity",
            action: "suggest_entity",
            source_ids: ["mem_x", "mem_y"],
            payload: { action: "suggest_entity", name_hint: "Tauri" },
            confidence: 0.8,
            created_at: "2026-07-09T00:00:00Z",
          },
        ],
      })
      .mockResolvedValue({ proposals: [] });
    const { user, onOpenActivity } = renderPanel();

    expect(await screen.findByText(/Background discoveries are available in Activity/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Review Tauri" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Open Activity" }));
    expect(onOpenActivity).toHaveBeenCalledTimes(1);
    expect(acceptRefinement).not.toHaveBeenCalled();
    expect(rejectRefinement).not.toHaveBeenCalled();
  });

  it("keeps discovery hides out of Review's hidden footer", async () => {
    localStorage.setItem(
      "wenlan.review.hidden.v1",
      JSON.stringify([
        { key: "topic:Vector clocks", label: "Vector clocks", kind: "topic", at: Date.now() },
      ]),
    );
    renderPanel();
    await screen.findByText("1+ pages may be out of date.");
    expect(screen.queryByRole("button", { name: /1 hidden/ })).toBeNull();
    expect(JSON.parse(localStorage.getItem("wenlan.review.hidden.v1") ?? "[]")).toHaveLength(1);
  });

  it("renders the revisions section's empty state when nothing is pending", async () => {
    renderPanel();

    await screen.findByRole("heading", { name: "Memory revisions" });
    expect(screen.getByText("Nothing waiting for approval.")).toBeInTheDocument();
    expect(screen.queryByText("Coffee routine")).toBeNull();
    expect(
      screen.getByText(/before\/after diff lands here first/),
    ).toBeInTheDocument();
  });

  it("renders the Recent revisions section from listRecentChanges", async () => {
    vi.mocked(listRecentChanges).mockResolvedValue([
      {
        page_id: "page_recent",
        title: "Threads Metrics And Postmortem Schema",
        change_kind: "revised",
        changed_at_ms: Date.now() - 2 * 60 * 60 * 1000,
      },
    ]);
    const { user, onPageClick } = renderPanel();

    await screen.findByRole("heading", { name: "Recent revisions" });
    const row = await screen.findByRole("button", {
      name: /Threads Metrics And Postmortem Schema/,
    });
    await user.click(row);
    expect(onPageClick).toHaveBeenCalledWith("page_recent");
  });
});

describe("DistillReviewPanel out-of-date pages", () => {
  const stalePage = (i: number) => ({
    page_id: `stale-${i}`,
    title: `Out of date ${i}`,
    summary: null,
    source_memory_ids: [],
    sources_updated_count: 1,
    stale_reason: "source_updated",
    user_edited: false,
  });
  const clean: DistillReviewResponse = {
    pages_created: 0,
    scoped: false,
    created_ids: [],
    pending: [],
    stale_pages: [],
    stale_truncated: false,
    orphan_topics: [],
  };

  it("ux_review_2_pages_only_out_of_date_are_one_line_and_not_counted", async () => {
    vi.mocked(distillReview).mockResolvedValue({
      ...clean,
      stale_pages: Array.from({ length: 10 }, (_, i) => stalePage(i)),
      stale_truncated: true,
      stale_total: 54,
    });
    // One page decision, so the Pages chip exists and must not carry the 54.
    vi.mocked(listRefinements).mockResolvedValue({ proposals: [
      { id: "merge", action: "page_merge", source_ids: ["page-keep", "page-absorb"], payload: null, confidence: 0.9, created_at: "2026-11-06T00:00:00Z" },
    ] } as unknown as Awaited<ReturnType<typeof listRefinements>>);
    const { user } = renderPanel();

    expect(await screen.findByText("54 pages may be out of date.")).toBeInTheDocument();
    expect(screen.getByText("1 to decide")).toBeInTheDocument();
    const filters = screen.getByRole("group", { name: "Filter reviews" });
    expect(within(filters).getByRole("button", { name: /^All1$/ })).toBeInTheDocument();
    expect(within(filters).getByRole("button", { name: /^Pages1$/ })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Pages with new sources" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Review Out of date/ })).toBeNull();

    await showStalePages(user);
    expect(screen.getAllByRole("button", { name: /Review Out of date/ })).toHaveLength(10);
    expect(screen.getByText("Not all out-of-date pages are listed.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Review Out of date 0" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("Page refresh")).toBeInTheDocument();
    // Opened from the out-of-date list, the dialog walks only that list.
    expect(within(dialog).getByText("1 of 10")).toBeInTheDocument();
  });

  it("reads as all caught up when only out-of-date pages remain", async () => {
    vi.mocked(distillReview).mockResolvedValue({
      ...clean,
      stale_pages: Array.from({ length: 3 }, (_, i) => stalePage(i)),
    });
    renderPanel();

    expect(await screen.findByRole("heading", { name: "All caught up" })).toBeInTheDocument();
    expect(screen.getByText("3 pages may be out of date.")).toBeInTheDocument();
    expect(screen.queryByText(/to decide$/)).toBeNull();
  });

  it("does not say review complete in the dialog while a revision still waits", async () => {
    vi.mocked(distillReview).mockResolvedValue({ ...clean, stale_pages: [stalePage(0)] });
    vi.mocked(listPendingRevisions).mockResolvedValue([
      revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
    ]);
    const { user } = renderPanel();

    expect(await screen.findByText("1 to decide")).toBeInTheDocument();
    await showStalePages(user);
    await user.click(screen.getByRole("button", { name: "Review Out of date 0" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Refresh page" }));

    // The out-of-date list is done; Review is not, and the dialog says the
    // same number as the header behind it, without the complete hint.
    expect(
      await within(dialog).findByRole("heading", { name: "1 to decide" }),
    ).toBeInTheDocument();
    expect(within(dialog).queryByText("Review complete")).toBeNull();
    expect(within(dialog).queryByText("You can close this review.")).toBeNull();
  });

  it("does not say review complete after the last decision when another request failed", async () => {
    vi.mocked(distillReview).mockResolvedValue(clean);
    vi.mocked(listBasisPending).mockRejectedValue(new Error("HTTP GET returned 500"));
    vi.mocked(listPendingRevisions)
      .mockResolvedValueOnce([
        revision({ target_source_id: "mem_target", revision_content: "Prefers pnpm for installs" }),
      ])
      .mockResolvedValue([]);
    const { user } = renderPanel();

    await user.click(await screen.findByRole("button", { name: /Review Target memory/ }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Approve" }));

    expect(
      await within(dialog).findByRole("heading", { name: "Couldn't load review items." }),
    ).toBeInTheDocument();
    expect(within(dialog).queryByText("Review complete")).toBeNull();
  });

  it("still says review complete when no decision waits, then reads all caught up", async () => {
    vi.mocked(distillReview).mockResolvedValue({ ...clean, stale_pages: [stalePage(0)] });
    const { user } = renderPanel();

    await showStalePages(user);
    await user.click(screen.getByRole("button", { name: "Review Out of date 0" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Refresh page" }));

    expect(
      await within(dialog).findByRole("heading", { name: "Review complete" }),
    ).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await screen.findByRole("heading", { name: "All caught up" })).toBeInTheDocument();
  });

  it("keeps the Pages chip, still pressed, after its last merge resolves while a page is out of date", async () => {
    vi.mocked(distillReview).mockResolvedValue({ ...clean, stale_pages: [stalePage(0)] });
    vi.mocked(listRefinements)
      .mockResolvedValueOnce({ proposals: [
        { id: "merge", action: "page_merge", source_ids: ["page-keep", "page-absorb"], payload: null, confidence: 0.9, created_at: "2026-11-06T00:00:00Z" },
      ] } as unknown as Awaited<ReturnType<typeof listRefinements>>)
      .mockResolvedValue({ proposals: [] });
    const { user } = renderPanel();

    const filters = await screen.findByRole("group", { name: "Filter reviews" });
    await user.click(await within(filters).findByRole("button", { name: /^Pages1$/ }));
    await user.click(await screen.findByRole("button", { name: /Page merge/ }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Dismiss" }));

    // Pages counts 0 now — the out-of-date page counts nowhere — but it is
    // the filter in use, so its chip stays and stays pressed.
    const chip = await within(filters).findByRole("button", { name: /^Pages0$/ });
    expect(chip).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByText("1 page may be out of date.")).toBeInTheDocument();
  });
});

describe("DistillReviewPanel review filter", () => {
  const emptyDistill: DistillReviewResponse = {
    pages_created: 0,
    scoped: false,
    created_ids: [],
    pending: [],
    stale_pages: [],
    stale_truncated: false,
    orphan_topics: [],
  };

  it("groups source classifications separately from page merges", async () => {
    vi.mocked(distillReview).mockResolvedValue(emptyDistill);
    vi.mocked(listRefinements).mockResolvedValue({ proposals: [
      { id: "classification", action: "source_classification", source_ids: ["paper"], payload: { action: "source_classification", run_id: "run", space_id: "space", rules_digest: "rules", changes: [{ source: "file", source_id: "paper", title: "Paper", source_content_digest: "digest", expected_decision_revision: 0, before_tags: [], add_tags: ["method"], remove_tags: [], reason: "Methods" }] }, confidence: 1, created_at: "2026-11-06T00:00:00Z" },
      { id: "merge", action: "page_merge", source_ids: ["page-keep", "page-absorb"], payload: null, confidence: 0.9, created_at: "2026-11-06T00:00:00Z" },
    ] } as unknown as Awaited<ReturnType<typeof listRefinements>>);
    const { user } = renderPanel();
    const filters = await screen.findByRole("group", { name: "Filter reviews" });
    const classifications = await within(filters).findByRole("button", { name: /^Classification suggestions/ });
    expect(classifications).toHaveTextContent("1");
    const merges = within(filters).getByRole("button", { name: /^Pages/ });
    expect(merges).toHaveTextContent("1");
    await user.click(classifications);
    expect(screen.getByRole("heading", { name: "Classification suggestions" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Pages" })).not.toBeInTheDocument();
    await user.click(merges);
    expect(screen.getByRole("heading", { name: "Pages" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Classification suggestions" })).not.toBeInTheDocument();
  });

  it("shows only All and Revisions chips when the queue is empty", async () => {
    vi.mocked(distillReview).mockResolvedValue(emptyDistill);
    renderPanel();

    const group = await screen.findByRole("group", { name: "Filter reviews" });
    expect(within(group).getByRole("button", { name: /^All/ })).toBeInTheDocument();
    expect(within(group).getByRole("button", { name: /^Revisions/ })).toBeInTheDocument();
    expect(within(group).queryByRole("button", { name: /^Conflicts/ })).toBeNull();
    expect(within(group).queryByRole("button", { name: /^Pages/ })).toBeNull();
    expect(within(group).queryByRole("button", { name: /^Merges/ })).toBeNull();
    expect(within(group).queryByRole("button", { name: /^Candidates/ })).toBeNull();
    expect(within(group).queryByRole("button", { name: /^Topics/ })).toBeNull();
  });

  it("filters to a single category, hides other sections, and Show all returns to all after the last item resolves", async () => {
    localStorage.setItem(
      "wenlan.review.hidden.v1",
      JSON.stringify([{ key: "topic:Ghost topic", label: "Ghost topic", kind: "topic", at: Date.now() }]),
    );
    vi.mocked(distillReview).mockResolvedValue(emptyDistill);
    let resolveRefinements!: (
      response: Awaited<ReturnType<typeof listRefinements>>,
    ) => void;
    const pendingRefinements = new Promise<Awaited<ReturnType<typeof listRefinements>>>(
      (resolve) => {
        resolveRefinements = resolve;
      },
    );
    vi.mocked(listRefinements)
      .mockReturnValueOnce(pendingRefinements)
      .mockResolvedValue({ proposals: [] });
    const { user } = renderPanel();

    // Recent changes are independent from the review queue; hold proposals to
    // prove the conflict filter appears only when its own query has resolved.
    expect(await screen.findByRole("heading", { name: "Recent revisions" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Conflicts/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /1 hidden/ })).toBeNull();

    await act(async () => {
      resolveRefinements({
        proposals: [
          {
            id: "prop_conflict",
            action: "relation_conflict",
            source_ids: ["ent_b", "ent_a"],
            payload: {
              action: "relation_conflict",
              existing_id: "ent_a",
              new_id: "ent_b",
              from: "Alice",
              to: "Bob",
              old_type: "manages",
              new_type: "reports_to",
            },
            confidence: 0.7,
            created_at: "2026-07-09T00:00:00Z",
          },
        ],
      });
    });

    const group = await screen.findByRole("group", { name: "Filter reviews" });
    await user.click(await within(group).findByRole("button", { name: /^Conflicts/ }));

    expect(screen.getByRole("heading", { name: "Contradictions & conflicts" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Memory revisions" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Recent revisions" })).toBeNull();
    expect(screen.queryByRole("button", { name: /1 hidden/ })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Review Alice → Bob" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Approve" }));

    await waitFor(() => {
      expect(acceptRefinement).toHaveBeenCalledWith("prop_conflict");
    });
    expect(await screen.findByText("Nothing in this category right now.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Show all" }));

    expect(
      within(screen.getByRole("group", { name: "Filter reviews" })).getByRole("button", {
        name: /^All/,
      }),
    ).toHaveAttribute("aria-pressed", "true");
  });
});

// REVIEW_EXAMPLES_ENABLED is false under Vitest (MODE === "test"), so the
// panel never renders these — covered here as plain unit tests of the
// exported pure functions/fixtures instead.
describe("reviewExamples", () => {
  it("flags only example: ids", () => {
    for (const item of EXAMPLE_REVIEW_ITEMS) {
      expect(isExampleReviewItem(item)).toBe(true);
    }
    expect(
      isExampleReviewItem({
        kind: "revision",
        id: "mem_target",
        targetSourceId: "mem_target",
        targetKind: "memory",
        revisionSourceId: "mem_target_rev",
        content: "content",
        agent: null,
        timestampMs: null,
      }),
    ).toBe(false);
  });

  it("ships exactly one revision and one detect_contradiction refinement sample", () => {
    expect(EXAMPLE_REVIEW_ITEMS).toHaveLength(2);
    const [revision, refinement] = EXAMPLE_REVIEW_ITEMS;
    expect(revision.kind).toBe("revision");
    expect(refinement.kind).toBe("refinement");
    expect(refinement.kind === "refinement" && refinement.action).toBe(
      "detect_contradiction",
    );
    for (const item of EXAMPLE_REVIEW_ITEMS) {
      expect(item.id.startsWith("example:")).toBe(true);
    }
  });

  it("labels each sample with its human title", () => {
    const [revision, refinement] = EXAMPLE_REVIEW_ITEMS;
    expect(exampleReviewLabel(revision)).toBe("Coffee routine");
    expect(exampleReviewLabel(refinement)).toBe("Standup schedule (updated)");
  });

  it("seeds every id the two dialogs read, with no stale gcTime/staleTime", () => {
    const client = new QueryClient();
    seedReviewExampleCaches(client);

    const [revision, refinement] = EXAMPLE_REVIEW_ITEMS;
    expect(revision.kind).toBe("revision");
    const coffeeId = revision.kind === "revision" ? revision.targetSourceId : "";
    expect(refinement.kind).toBe("refinement");
    const [standupNewId, standupOldId] =
      refinement.kind === "refinement" ? refinement.sourceIds : ["", ""];

    for (const sourceId of [coffeeId, standupNewId, standupOldId]) {
      const memory = client.getQueryData<MemoryItem>(["memory-detail", sourceId]);
      expect(memory?.source_id).toBe(sourceId);
      expect(memory?.content.length).toBeGreaterThan(0);

      const summary = client.getQueryData<{ name: string; text: string }>([
        "review-summary",
        "memory",
        sourceId,
      ]);
      expect(summary?.name.length).toBeGreaterThan(0);

      const chain = client.getQueryData<{ chain_depth: number; entries: unknown[] }>([
        "memory-revisions",
        sourceId,
      ]);
      expect(chain).toEqual({ current_source_id: sourceId, chain_depth: 0, entries: [] });
    }
  });
});


describe("note-context review entry", () => {
  it("opens the requested item even beyond the default queue cap", async () => {
    vi.mocked(listPendingRevisions).mockImplementation(async limit => Array.from({length: 80}, (_, index) => revision({target_source_id: `mem_${index}`, revision_content: `Proposal ${index}`})).slice(0, limit));
    vi.mocked(getMemoryDetail).mockImplementation(async id => memory({source_id: id, title: `Memory ${id}`, content: "Original text"}));
    renderPanel({initialReviewItemId: "revision:mem_79"});
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByRole("heading", {name: "Memory mem_79"})).toBeInTheDocument();
    expect(listPendingRevisions).toHaveBeenCalledWith(500);
    expect(listRefinements).toHaveBeenCalledWith(500);
    expect(acceptPendingRevision).not.toHaveBeenCalled();
  });
  it("can open a known matching revision when the other queue source fails", async () => {
    vi.mocked(listPendingRevisions).mockResolvedValue([revision({target_source_id: "mem_target", revision_content: "Proposal"})]);
    vi.mocked(listRefinements).mockRejectedValue(new Error("offline"));
    renderPanel({initialReviewItemId: "revision:mem_target"});
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
  });
  it("explains a missing requested item without choosing another", async () => {
    renderPanel({initialReviewItemId: "revision:handled"});
    expect(await screen.findByText(/This item was not found in the loaded queue/)).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
  });
  it("does not focus an unsupported proposal from page context", async () => {
    vi.mocked(listRefinements).mockResolvedValue({
      proposals: [{
        id: "cross-space",
        action: "cross_space_discovery",
        source_ids: ["mem_target"],
        payload: { action: "cross_space_discovery", memory_count: 1, spaces: ["Other"] },
        confidence: 0.8,
        created_at: "2026-09-13T10:00:00Z",
      }],
    });
    renderPanel({ initialReviewItemId: "refinement:cross-space" });

    expect(await screen.findByText(/This item was not found in the loaded queue/)).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
  });
  it.each([true, false])("resolving a revision clears both query scopes and refreshes page data (approve=%s)", async approve => {
    const item = revision({target_source_id: "mem_target", revision_content: "Proposal"});
    vi.mocked(listPendingRevisions).mockResolvedValueOnce([item]).mockResolvedValue([]);
    const {user, client} = renderPanel({initialReviewItemId: "revision:mem_target"});
    client.setQueryData(["pending-revisions"], [item]);
    client.setQueryData(["page", "related-page"], {content: "Original"});
    client.setQueryData(["page-revisions", "related-page"], {entries: []});
    const dialog = await screen.findByRole("dialog");
    const action = within(dialog).getByRole("button", {name: approve ? "Approve" : "Dismiss"});
    await waitFor(() => expect(action).toBeEnabled());
    await user.click(action);
    await waitFor(() => expect(approve ? acceptPendingRevision : dismissPendingRevision).toHaveBeenCalledWith("mem_target_rev"));
    await waitFor(() => expect(client.getQueryData(["pending-revisions", "note-context"])).toEqual([]));
    expect(client.getQueryData(["pending-revisions"])).toEqual([]);
    expect(client.getQueryState(["page", "related-page"])?.isInvalidated).toBe(true);
    expect(client.getQueryState(["page-revisions", "related-page"])?.isInvalidated).toBe(true);
  });
});
