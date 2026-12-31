// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { flagPageSentence, recheckPageSentence, type PageSentence, type SentenceCitation } from "../../../lib/tauri";
import { ThisSentence, sentenceDisplayText } from "./ThisSentence";

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  flagPageSentence: vi.fn(),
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

/** A source the AI can read now. */
const READABLE: SentenceCitation = {
  occurrence: 1, marker: 1, source_kind: "memory", locator: "mem-1", status: "unverified", cited_version: 1, current_version: 2, stale: true,
};

function renderIt(value: PageSentence | null, onFixMyself = vi.fn(), onFixNow?: (text: string) => boolean) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <ThisSentence pageId="page-1" sentence={value} onFixMyself={onFixMyself} onFixNow={onFixNow} disabled={false} />
    </QueryClientProvider>,
  );
  return { onFixMyself };
}

describe("ThisSentence", () => {
  beforeEach(() => {
    vi.mocked(flagPageSentence).mockReset().mockResolvedValue({ page_id: "page-1", version: 2, sentence_hash: "h3", seq: 1 });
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
    expect((await screen.findByRole("alert")).textContent).toBe("Can't recheck: this page can no longer use its source. Press Not right to fix the sentence.");
  });

  it("UX-WHO-3: 「不對」 lets the person fix it themselves", () => {
    const { onFixMyself } = renderIt(sentence());
    fireEvent.click(screen.getByRole("button", { name: "Not right" }));
    fireEvent.click(screen.getByRole("button", { name: "I’ll fix it" }));
    expect(onFixMyself).toHaveBeenCalledWith("Tram 28 runs all night.");
    expect(flagPageSentence).not.toHaveBeenCalled();
  });

  it("UX-WHO-3: 「不對」 asks the AI, whose fix is still a proposal", async () => {
    vi.mocked(flagPageSentence).mockResolvedValue({ page_id: "page-1", version: 2, sentence_hash: "h3", seq: 1, ai_fix_queued: true });
    renderIt(sentence({ citations: [READABLE] }));
    fireEvent.click(screen.getByRole("button", { name: "Not right" }));
    fireEvent.click(screen.getByRole("button", { name: "Let AI fix it" }));
    await waitFor(() => expect(flagPageSentence).toHaveBeenCalledWith("page-1", "h3", true));
    expect(await screen.findByText(/Nothing changes until you accept/)).toBeTruthy();
  });

  it("UX-WHO-3: says so when no AI model can fix it", async () => {
    renderIt(sentence({ citations: [READABLE] }));
    fireEvent.click(screen.getByRole("button", { name: "Not right" }));
    fireEvent.click(screen.getByRole("button", { name: "Let AI fix it" }));
    expect(await screen.findByText("No AI model is set up to fix it. You can fix it yourself.")).toBeTruthy();
  });

  it("UX-WHO-3: without a source the AI can read, Let AI fix it opens Fix now on the sentence and promises nothing", () => {
    const onFixNow = vi.fn(() => true);
    renderIt(sentence({ author: "person", protected: true, evidence: "none", weak: [], citations: [{ ...READABLE, current_version: undefined }] }), vi.fn(), onFixNow);
    fireEvent.click(screen.getByRole("button", { name: "Not right" }));
    expect(screen.queryByRole("textbox")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Let AI fix it" }));
    expect(onFixNow).toHaveBeenCalledWith("Tram 28 runs all night.");
    expect(flagPageSentence).not.toHaveBeenCalled();
    expect(screen.queryByText(/Nothing changes until you accept/)).toBeNull();
    expect(screen.getByRole("button", { name: "Not right" })).toBeEnabled();
  });

  it("UX-WHO-3: without a source and where Fix now cannot open, says so and leaves fixing it yourself", () => {
    renderIt(sentence({ evidence: "none", weak: [], citations: [] }), vi.fn(), vi.fn(() => false));
    fireEvent.click(screen.getByRole("button", { name: "Not right" }));
    fireEvent.click(screen.getByRole("button", { name: "Let AI fix it" }));
    expect(screen.getByText(/^AI has no source to check this sentence against/)).toBeTruthy();
    expect(flagPageSentence).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "I’ll fix it" })).toBeEnabled();
  });

  it("UX-WHO-3: when no fix comes, says so and lets the person ask again", async () => {
    vi.useFakeTimers();
    try {
      vi.mocked(flagPageSentence).mockResolvedValue({ page_id: "page-1", version: 2, sentence_hash: "h3", seq: 1, ai_fix_queued: true });
      renderIt(sentence({ citations: [READABLE] }));
      fireEvent.click(screen.getByRole("button", { name: "Not right" }));
      fireEvent.click(screen.getByRole("button", { name: "Let AI fix it" }));
      await act(() => vi.advanceTimersByTimeAsync(4_000));
      expect(screen.getByText(/^AI is looking for a fix/)).toBeTruthy();
      expect(screen.queryByRole("button", { name: "Not right" })).toBeNull();
      await act(() => vi.advanceTimersByTimeAsync(60_000));
      expect(screen.getByText(/^AI has not proposed a fix/)).toBeTruthy();
      expect(screen.getByRole("button", { name: "Not right" })).toBeEnabled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("UX-WHO-3: an imported sentence has 「不對」 too, for the person to fix", () => {
    renderIt(sentence({ author: "original", protected: true, evidence: "none", weak: [] }));
    expect(screen.getByText("Original text")).toBeTruthy();
    expect(screen.queryByText("no source")).toBeNull();
    expect(screen.queryByText(/let AI propose a fix/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Not right" }));
    expect(screen.getByRole("button", { name: "I’ll fix it" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Let AI fix it" })).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
  });
});
