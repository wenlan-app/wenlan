// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { pagesKeepUp, SHELL_PAGES_QUERY_KEY } from "./pagesKeepUp";
import type { Page } from "./tauri";

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

const page = (id: string, version = 1, status = "active") =>
  ({ id, version, status, last_modified: `${id}-${version}` }) as Page;

async function open(pages: Page[]) {
  const wenlan = { pages, archived: [] as Page[], reads: 0, looks: 0, openPageReads: 0, asked: 0, broken: false };
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const list = new QueryObserver(client, {
    queryKey: SHELL_PAGES_QUERY_KEY,
    queryFn: async () => { wenlan.reads += 1; if (wenlan.broken) throw new Error("busy"); return [...wenlan.pages]; },
  });
  const openPage = new QueryObserver(client, {
    queryKey: ["page", "soup"],
    queryFn: async () => { wenlan.openPageReads += 1; return page("soup"); },
  });
  const pagesList = new QueryObserver(client, {
    queryKey: ["pages", "active"],
    queryFn: async () => { wenlan.asked += 1; return [...wenlan.pages]; },
  });
  const leave = [pagesList.subscribe(() => {}), list.subscribe(() => {}), openPage.subscribe(() => {})];
  const stop = pagesKeepUp(client, async (status) => {
    wenlan.looks += 1;
    return (status === "active" ? wenlan.pages : wenlan.archived)[0];
  });
  await vi.advanceTimersByTimeAsync(0);
  const shown = () => list.getCurrentResult().data?.map((item) => item.id);
  const inPages = () => pagesList.getCurrentResult().data?.map((item) => item.id).sort();
  return { wenlan, shown, inPages, end: () => { stop(); leave.forEach((go) => go()); client.clear(); } };
}

it("UX-SAVE-4 an open window lists a page that arrived, drops one deleted elsewhere, and leaves the open page alone", async () => {
  const { wenlan, shown, inPages, end } = await open([page("soup")]);
  await vi.advanceTimersByTimeAsync(20_000);
  expect(wenlan.reads).toBe(1);

  wenlan.pages = [page("stew"), page("soup")];
  await vi.advanceTimersByTimeAsync(5_000);
  expect(shown()).toEqual(["stew", "soup"]);
  expect(inPages()).toEqual(["soup", "stew"]);

  wenlan.pages = [page("soup")];
  wenlan.archived = [page("stew", 2, "archived")];
  await vi.advanceTimersByTimeAsync(15_000);
  expect(shown()).toEqual(["soup"]);
  expect(inPages()).toEqual(["soup"]);
  expect(wenlan.openPageReads).toBe(1);
  // Only the person's own opening of the Pages list counts as theirs.
  expect(wenlan.asked).toBe(1);
  end();
});

it("UX-SAVE-4 many pages arriving at once read the lists again at most every 15 seconds", async () => {
  const { wenlan, shown, end } = await open([page("soup")]);
  for (let second = 0; second < 60; second += 1) {
    wenlan.pages = [page(`new-${second}`), ...wenlan.pages];
    await vi.advanceTimersByTimeAsync(1_000);
  }
  expect(wenlan.reads).toBeLessThanOrEqual(6);
  await vi.advanceTimersByTimeAsync(15_000);
  expect(shown()).toHaveLength(61);
  end();
});

it("UX-SAVE-4 a hidden window asks nothing, and looks as soon as it is seen again", async () => {
  const { wenlan, shown, end } = await open([page("soup")]);
  const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  wenlan.pages = [page("stew"), page("soup")];
  await vi.advanceTimersByTimeAsync(60_000);
  expect(wenlan.looks).toBe(0);

  hidden.mockReturnValue(false);
  document.dispatchEvent(new Event("visibilitychange"));
  await vi.advanceTimersByTimeAsync(0);
  expect(shown()).toEqual(["stew", "soup"]);
  end();
});

it("UX-SAVE-4 two reads that never agree do not read the lists again and again", async () => {
  const { wenlan, end } = await open([page("soup")]);
  wenlan.archived = [page("soup", 2, "archived")];
  await vi.advanceTimersByTimeAsync(120_000);
  expect(wenlan.reads).toBe(2);
  end();
});

it("UX-SAVE-4 a list that could not be read is read again", async () => {
  const { wenlan, shown, end } = await open([page("soup")]);
  wenlan.pages = [page("stew"), page("soup")];
  wenlan.broken = true;
  await vi.advanceTimersByTimeAsync(5_000);
  expect(shown()).toEqual(["soup"]);

  wenlan.broken = false;
  await vi.advanceTimersByTimeAsync(15_000);
  expect(shown()).toEqual(["stew", "soup"]);
  end();
});
