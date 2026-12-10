// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { i18n } from "../../i18n";
import { getPage, getPageSources } from "../../lib/tauri";
import ReviewDialog from "./ReviewDialog";
import { reviewItemId, type ReviewItem } from "./useReviewQueue";

vi.mock("../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/tauri")>()),
  getPage: vi.fn(),
  getPageSources: vi.fn(),
}));

const validCleanupItem: ReviewItem = {
  kind: "refinement",
  id: "cleanup-valid",
  action: "page_keep_or_archive",
  sourceIds: ["page-thin"],
  payload: {
    action: "page_keep_or_archive",
    page_id: "page-thin",
    source_count: 1,
  },
  confidence: 1,
  timestampMs: 0,
};

function ReviewHarness({
  item,
  items = [item],
  onResolve,
  decidedOnNote,
}: {
  readonly item: ReviewItem;
  readonly items?: ReviewItem[];
  readonly onResolve: (args: { item: ReviewItem; approve: boolean }) => Promise<unknown>;
  readonly decidedOnNote?: number;
}) {
  const [openId, setOpenId] = useState<string | null>(null);
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <QueryClientProvider client={queryClient}>
      <button type="button" onClick={() => setOpenId(reviewItemId(item))}>Open review</button>
      <ReviewDialog
        items={items}
        openId={openId}
        onOpenChange={setOpenId}
        onResolve={onResolve}
        isResolving={false}
        decidedOnNote={decidedOnNote}
      />
    </QueryClientProvider>
  );
}

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, reject, resolve };
}

describe("ReviewDialog interaction safety", () => {
  beforeEach(async () => {
    await i18n.changeLanguage("en");
    vi.mocked(getPageSources).mockResolvedValue([]);
    vi.mocked(getPage).mockReset();
    vi.mocked(getPage).mockResolvedValue({
      id: "page-thin",
      title: "Thin scratch page",
      summary: "One source.",
      content: "",
    } as never);
  });

  it("says once that source updates decided on their note are not walked here", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<ReviewHarness item={validCleanupItem} onResolve={vi.fn()} decidedOnNote={8} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));
    expect(await screen.findByText("1 of 1")).toBeInTheDocument();
    expect(screen.getByText("8 source updates are decided on their pages.")).toBeInTheDocument();
    unmount();
    render(<ReviewHarness item={validCleanupItem} onResolve={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));
    await screen.findByText("1 of 1");
    expect(screen.queryByText(/decided on/)).not.toBeInTheDocument();
  });

  it("omits Skip for a single item and leaves its decision actions available", async () => {
    const user = userEvent.setup();
    render(<ReviewHarness item={validCleanupItem} onResolve={vi.fn().mockResolvedValue(undefined)} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByRole("button", { name: "Skip" })).not.toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: i18n.t("review.keepPage") })).toBeEnabled();
    expect(within(dialog).getByRole("button", { name: "Archive" })).toBeEnabled();
  });

  it("keeps Skip and arrow navigation for multiple items without resolving them", async () => {
    const nextItem: ReviewItem = { ...validCleanupItem, id: "cleanup-next" };
    const onResolve = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<ReviewHarness item={validCleanupItem} items={[validCleanupItem, nextItem]} onResolve={onResolve} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Skip" }));
    expect(screen.getByText("2 of 2")).toBeVisible();
    dialog.querySelector<HTMLElement>('[tabindex="-1"]')?.focus();
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByText("1 of 2")).toBeVisible();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByText("2 of 2")).toBeVisible();
    expect(onResolve).not.toHaveBeenCalled();
  });

  it("lets a focused Keep page button own Enter without also archiving", async () => {
    const onResolve = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<ReviewHarness item={validCleanupItem} onResolve={onResolve} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));

    const dialog = await screen.findByRole("dialog");
    const keep = within(dialog).getByRole("button", { name: "Keep page" });
    keep.focus();
    await user.keyboard("{Enter}");

    await waitFor(() => expect(onResolve).toHaveBeenCalledTimes(1));
    expect(onResolve).toHaveBeenCalledWith({ item: validCleanupItem, approve: false });
  });

  it("keeps a failed cleanup decision visible and retryable", async () => {
    const onResolve = vi.fn()
      .mockRejectedValueOnce(new Error("daemon offline"))
      .mockResolvedValueOnce(undefined);
    const user = userEvent.setup();
    render(<ReviewHarness item={validCleanupItem} onResolve={onResolve} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));

    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Archive" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "The review action could not be saved. Try again.",
    );
    expect(within(dialog).getByRole("button", { name: "Archive" })).toBeEnabled();

    await user.click(within(dialog).getByRole("button", { name: "Archive" }));
    await waitFor(() => expect(onResolve).toHaveBeenCalledTimes(2));
    expect(await within(dialog).findByRole("heading", { name: "Review complete" })).toBeVisible();
    expect(within(dialog).queryByText("Every pending change has been reviewed.")).toBeNull();
  });

  it("does not reopen a review after a pending decision finishes late", async () => {
    const pending = deferred<void>();
    const onResolve = vi.fn().mockReturnValue(pending.promise);
    const user = userEvent.setup();
    render(<ReviewHarness item={validCleanupItem} onResolve={onResolve} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));

    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Archive" }));
    await waitFor(() => expect(onResolve).toHaveBeenCalledOnce());
    await user.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    await act(async () => pending.resolve());
    expect(screen.queryByRole("dialog")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Open review" }));
    expect(
      await screen.findByRole("button", { name: "Archive" }),
    ).toBeVisible();
    expect(screen.queryByRole("heading", { name: "Review complete" })).toBeNull();
  });

  it("does not show an older decision failure on a skipped-to review", async () => {
    const pending = deferred<void>();
    const onResolve = vi.fn().mockReturnValue(pending.promise);
    const nextItem: ReviewItem = {
      ...validCleanupItem,
      id: "cleanup-next",
      sourceIds: ["page-next"],
      payload: {
        action: "page_keep_or_archive",
        page_id: "page-next",
        source_count: 1,
      },
    };
    const user = userEvent.setup();
    render(
      <ReviewHarness
        item={validCleanupItem}
        items={[validCleanupItem, nextItem]}
        onResolve={onResolve}
      />,
    );
    await user.click(screen.getByRole("button", { name: "Open review" }));

    const firstDialog = await screen.findByRole("dialog");
    await user.click(within(firstDialog).getByRole("button", { name: "Archive" }));
    await waitFor(() => expect(onResolve).toHaveBeenCalledOnce());
    await user.click(within(firstDialog).getByRole("button", { name: "Skip" }));
    expect(await screen.findByText("2 of 2")).toBeVisible();

    await act(async () => {
      pending.reject(new Error("late daemon failure"));
      await pending.promise.catch(() => undefined);
    });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("2 of 2")).toBeVisible();
  });

  it("fails closed when a cleanup proposal has no valid Page id", async () => {
    const malformed: ReviewItem = {
      ...validCleanupItem,
      id: "cleanup-malformed",
      payload: null,
    };
    const onResolve = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<ReviewHarness item={malformed} onResolve={onResolve} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));

    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByRole("button", { name: "Archive" })).not.toBeInTheDocument();
    await user.keyboard("{Enter}");
    expect(onResolve).not.toHaveBeenCalled();
  });

  it("traps focus inside the modal and restores the opener on close", async () => {
    const user = userEvent.setup();
    render(<ReviewHarness item={validCleanupItem} onResolve={vi.fn().mockResolvedValue(undefined)} />);
    const opener = screen.getByRole("button", { name: "Open review" });
    await user.click(opener);

    const dialog = await screen.findByRole("dialog");
    const close = within(dialog).getByRole("button", { name: "Close" });
    const archive = within(dialog).getByRole("button", { name: "Archive" });

    archive.focus();
    await user.tab();
    expect(close).toHaveFocus();

    close.focus();
    await user.tab({ shift: true });
    expect(archive).toHaveFocus();

    await user.click(close);
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(opener).toHaveFocus();
  });
});


const adjustableRevision: ReviewItem = {
  kind: "revision", id: "target-page", targetSourceId: "target-page", targetKind: "page",
  revisionSourceId: "exact-card", content: "Proposed body.", agent: "agent", timestampMs: 1,
};

describe("ReviewDialog local adjustments", () => {
  beforeEach(async () => {
    await i18n.changeLanguage("en");
    vi.mocked(getPage).mockResolvedValue({ id: "target-page", title: "Research note", content: "Original body." } as never);
    vi.mocked(getPageSources).mockResolvedValue([]);
  });

  it("explains that a source selection change requires review", async () => {
    const user = userEvent.setup();
    render(<ReviewHarness item={{...adjustableRevision, reviewReason:"source_selection_changed"}} onResolve={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));
    expect(await screen.findByText("The source selection changed. Check this update before applying it.")).toBeVisible();
  });

  it("edits locally, cancels back to the proposal, and adopts through the existing action", async () => {
    const user = userEvent.setup();
    const onResolve = vi.fn().mockResolvedValue(undefined);
    render(<ReviewHarness item={adjustableRevision} onResolve={onResolve} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Adjust…" }));
    let editor = screen.getByRole("textbox", { name: "Adjust proposed text" });
    await user.clear(editor);
    expect(screen.getByRole("button", { name: i18n.t("review.approve") })).toBeDisabled();
    await user.type(editor, "Local correction.");
    expect(onResolve).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Cancel adjustment" }));
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Adjust…" }));
    editor = screen.getByRole("textbox", { name: "Adjust proposed text" });
    expect(editor).toHaveValue("Proposed body.");
    await user.clear(editor);
    await user.type(editor, "Human final body.");
    await user.click(screen.getByRole("button", { name: i18n.t("review.approve") }));
    expect(onResolve).toHaveBeenCalledExactlyOnceWith({ item: adjustableRevision, approve: true, edited_content: "Human final body." });
  });

  it("keeps the editor baseline when the queue refreshes the same proposal", async () => {
    const user = userEvent.setup();
    const onResolve = vi.fn().mockResolvedValue(undefined);
    const view = render(<ReviewHarness item={adjustableRevision} onResolve={onResolve} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));
    await user.click(screen.getByRole("button", { name: "Adjust…" }));
    await user.clear(screen.getByRole("textbox"));
    await user.type(screen.getByRole("textbox"), "Human draft from old proposal.");
    view.rerender(<ReviewHarness item={{ ...adjustableRevision, content: "Concurrent replacement proposal." }} onResolve={onResolve} />);
    await user.click(screen.getByRole("button", { name: i18n.t("review.approve") }));
    expect(onResolve).toHaveBeenCalledExactlyOnceWith({
      item: adjustableRevision, approve: true, edited_content: "Human draft from old proposal.",
    });
  });

  it("retains a draft across close and after a conflict instead of discarding the card", async () => {
    const user = userEvent.setup();
    const onResolve = vi.fn().mockRejectedValue(new Error("page_revision_outdated: changed elsewhere"));
    render(<ReviewHarness item={adjustableRevision} onResolve={onResolve} />);
    await user.click(screen.getByRole("button", { name: "Open review" }));
    await user.click(screen.getByRole("button", { name: "Adjust…" }));
    await user.clear(screen.getByRole("textbox"));
    await user.type(screen.getByRole("textbox"), "Keep this draft.");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open review" }));
    expect(screen.getByRole("textbox")).toHaveValue("Keep this draft.");
    await user.click(screen.getByRole("button", { name: i18n.t("review.approve") }));
    await screen.findByRole("alert");
    expect(screen.getByRole("textbox")).toHaveValue("Keep this draft.");
    expect(screen.getByRole("button", { name: i18n.t("review.approve") })).toBeEnabled();
  });
});
