// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, describe, expect, it, vi } from "vitest";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import type { PageChangelogEntry, PageHistoryItem } from "../../../lib/tauri";

vi.mock("../../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../../lib/tauri")>()),
  getPageRevisions: vi.fn(() => new Promise(() => {})),
  getPageVersion: vi.fn(async (_page: string, version: number) => ({
    3: "Bread at eight.\n\nAsk Tomas about the oven.",
    4: "Bread at eight.\n\nAsk Tomas about the oven.\n\nSummary by an AI tool.",
    6: "Bread at nine.",
  })[version]),
}));

import PageInfo from "./PageInfo";
import { entryForItem } from "./historyItems";

const entry = (version: number): PageChangelogEntry => ({ version, at: 100 + version, edited_by: "manual_edit", char_delta: 10 });

// Versions 2–4 are one burst of saves; the daemon lists them once.
const history: PageHistoryItem[] = [
  { kind: "person_edit", at: 104, version: 4, first_version: 2, edited_by: "manual_edit" },
  { kind: "ai_edit", at: 101, version: 1, edited_by: "create" },
];

function setup(openVersion?: number, listed: PageHistoryItem[] | undefined = history, revisions = [entry(1), entry(2), entry(3), entry(4)]) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  const onOpenedVersion = vi.fn();
  render(<QueryClientProvider client={client}><PageInfo
    sourceCount={0}
    sources={[]}
    inbound={[]}
    revisions={revisions}
    history={listed}
    citations={undefined}
    citationState="none"
    onMemoryClick={vi.fn()}
    currentPageId="page-1"
    openVersion={openVersion}
    onOpenedVersion={onOpenedVersion}
  /></QueryClientProvider>);
  return { onOpenedVersion };
}

afterEach(cleanup);

describe("PageInfo history", () => {
  it("UX-HIST-1: a rename and a move to another Space are not listed, the page's own or a source's", () => {
    const shown = () => screen.getAllByRole("listitem").map((row) => row.textContent);
    const unlisted = ["title_rename", "space_move"];
    setup(undefined, [
      ...unlisted.map((edited_by, i): PageHistoryItem => ({ kind: "ai_edit", at: 300 + i, version: 5 + i, edited_by })),
      ...unlisted.map((edited_by, i): PageHistoryItem => ({
        kind: "source_update", at: 200 + i, version: 4, edited_by,
        source: { page_id: "page-src", title: "Lisbon trams", version: 2 + i, relied_on_version: 1, pending: false },
      })),
      ...history,
    ]);
    expect(shown()).toEqual([expect.stringContaining("v2–v4"), expect.stringContaining("v1")]);
    expect(screen.getByText(/2 revisions/)).toBeInTheDocument();
    cleanup();

    // An older service sends only the changelog.
    setup(undefined, [], [entry(1), entry(2), ...unlisted.map((edited_by, i) => ({ ...entry(3 + i), edited_by }))]);
    expect(shown()).toEqual([expect.stringContaining("v2"), expect.stringContaining("v1")]);
    expect(screen.getByText(/2 revisions/)).toBeInTheDocument();
  });

  it("UX-HIST-1: a rename asked for by its number still opens", () => {
    const rename: PageHistoryItem = { kind: "ai_edit", at: 300, version: 5, edited_by: "title_rename" };
    const { onOpenedVersion } = setup(5, [...history, rename], [entry(1), entry(2), entry(3), entry(4), { ...entry(5), edited_by: "title_rename" }]);
    expect(onOpenedVersion).toHaveBeenCalled();
  });

  it("UX-HIST-3: a burst of saves counts as one revision", () => {
    setup();
    expect(screen.getByText(/2 revisions/)).toBeInTheDocument();
    expect(screen.getByText("v2–v4")).toBeInTheDocument();
  });

  it("UX-HIST-3: a version inside a folded run still opens its change", () => {
    const { onOpenedVersion } = setup(3);
    expect(onOpenedVersion).toHaveBeenCalled();
  });

  it("ux_sign_9 shows all that only this computer's version has, also what was typed before an AI tool's edit", async () => {
    setup(4, [
      { kind: "person_edit", at: 106, version: 6, edited_by: "own_device" },
      { kind: "ai_edit", at: 104, version: 4, edited_by: "agent_refresh" },
      { kind: "person_edit", at: 103, version: 3, edited_by: "manual_edit" },
    ], [entry(3), entry(4), { ...entry(6), edited_by: "own_device", concurrent_with: 4 }]);
    expect(await screen.findByRole("dialog", { name: "This computer's version" })).toBeVisible();
    const text = await screen.findByTestId("history-change-text");
    const sideOf = (words: RegExp) => within(text).getByText(words).closest("[data-page-change]")?.querySelector("p")?.textContent;
    expect(sideOf(/Ask Tomas about the oven/)).toBe("Only in this computer's version");
    expect(sideOf(/Summary by an AI tool/)).toBe("Only in this computer's version");
    expect(sideOf(/Bread at nine/)).toBe("Only on the page now");
  });

  it("UX-HIST-3: a folded run's summary adds up every save in it", () => {
    const byVersion = new Map([1, 2, 3, 4].map((v) => [v, entry(v)] as const));
    expect(entryForItem(history[0], byVersion)?.char_delta).toBe(30);
    expect(entryForItem(history[1], byVersion)?.char_delta).toBe(10);
  });
});
