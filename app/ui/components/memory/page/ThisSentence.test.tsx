// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { recheckPageSentence, type PageSentence } from "../../../lib/tauri";
import { ThisSentence, isYours, sentenceDisplayText } from "./ThisSentence";

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  recheckPageSentence: vi.fn(),
}));

function sentence(overrides: Partial<PageSentence> = {}): PageSentence {
  return {
    idx: 0,
    text: "Tram 28 runs all night.",
    hash: "h3",
    author: "ai",
    protected: false,
    evidence: "unverified",
    weak: ["stale"],
    ...overrides,
  };
}

function renderIt(value: PageSentence | null) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <ThisSentence pageId="page-1" sentence={value} disabled={false} />
    </QueryClientProvider>,
  );
}

describe("ThisSentence", () => {
  beforeEach(() => {
    vi.mocked(recheckPageSentence).mockReset().mockResolvedValue({ page_id: "page-1", version: 2, sentence: sentence({ weak: [] }) });
  });

  it("shows nothing without a sentence under the cursor", () => {
    renderIt(null);
    expect(screen.queryByTestId("this-sentence")).toBeNull();
  });

  it("UX-WHO-1: says who wrote it, counting an accepted sentence as yours", () => {
    renderIt(sentence({ author: "ai", protected: true, accepted: true, weak: [] }));
    expect(screen.getByText("Yours, you accepted it")).toBeTruthy();
  });

  it("UX-WHO-1: a kept sentence nobody knows the writer of is not called yours", () => {
    const unknown = sentence({ author: "unknown", protected: true, weak: [] });
    renderIt(unknown);
    expect(screen.getByText("Not sure who wrote it")).toBeTruthy();
    expect([unknown, sentence({ protected: true }), sentence({ author: "person", protected: true })].map(isYours))
      .toEqual([false, false, true]);
  });

  it("UX-WHO-9: names the AI tool that wrote it, and says only AI without a kept name", () => {
    renderIt(sentence({ writer_tool: "claude-code", evidence: "verified", weak: [] }));
    expect(screen.getByText("Written by Claude Code")).toBeTruthy();
    expect(screen.getByText("source checked")).toBeTruthy();
  });

  it("UX-WHO-9: an AI sentence with no kept tool name says only that an AI wrote it", () => {
    renderIt(sentence({ evidence: "verified", weak: [] }));
    expect(screen.getByText("Written by AI")).toBeTruthy();
  });

  it("UX-WHO-1: shows the sentence as the page reads, not its stored markdown", () => {
    renderIt(sentence({ text: "- Run the **TypeScript** check in `ci` [1].", weak: [] }));
    expect(screen.getByText("Run the TypeScript check in ci [1].")).toBeTruthy();
  });

  it("strips block markers, emphasis and links but keeps citation markers", () => {
    expect(sentenceDisplayText("- Pass the Windows tests [1].")).toBe("Pass the Windows tests [1].");
    expect(sentenceDisplayText("2. [x] Confirm the version [2].")).toBe("Confirm the version [2].");
    expect(sentenceDisplayText("> ## Release *notes* first")).toBe("Release notes first");
    expect(sentenceDisplayText("See [[How we release|the release page]] and [docs](https://x.y) [3].")).toBe("See the release page and docs [3].");
    expect(sentenceDisplayText("Keep snake_case_names and 2*3*4 as they are.")).toBe("Keep snake_case_names and 2*3*4 as they are.");
  });

  it("UX-WHO-4: rechecks only this sentence", async () => {
    renderIt(sentence());
    expect(screen.getByText("Source check: its source changed since")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Ask AI to recheck" }));
    await waitFor(() => expect(recheckPageSentence).toHaveBeenCalledWith("page-1", "h3"));
  });

  it("UX-WHO-4: a sentence nobody has read the source of can be rechecked, and an unread source is never called backed", async () => {
    renderIt(sentence({ evidence: "unevaluated", weak: [] }));
    fireEvent.click(screen.getByRole("button", { name: "Ask AI to recheck" }));
    expect(await screen.findByText(/^Still not checked:/)).toBeTruthy();
    expect(screen.queryByText("Rechecked. Its source backs it.")).toBeNull();
  });

  it("UX-WHO-4: a recheck whose source is gone says so, not to try again", async () => {
    vi.mocked(recheckPageSentence).mockRejectedValue(new Error("source_requires_review: cited source missing"));
    renderIt(sentence());
    fireEvent.click(screen.getByRole("button", { name: "Ask AI to recheck" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Can't recheck: this page can no longer use its source. To fix the sentence, select it and press Fix now.");
  });

  it("UX-WHO-3: offers no second way to fix a sentence, also for one flagged earlier", () => {
    for (const flagged of [undefined, true]) {
      const { unmount } = renderIt(sentence({ evidence: "verified", weak: [], flagged }));
      expect(screen.getByTestId("this-sentence")).toBeTruthy();
      expect(screen.queryAllByRole("button")).toEqual([]);
      unmount();
    }
    // One whose source no longer backs it can still be rechecked, and nothing else.
    renderIt(sentence());
    expect(screen.getAllByRole("button").map((button) => button.textContent)).toEqual(["Ask AI to recheck"]);
  });
});
