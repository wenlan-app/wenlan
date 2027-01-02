// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { pagesKeepUp, SHELL_PAGES_QUERY_KEY } from "./pagesKeepUp";
import type { Page } from "./tauri";

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

const page = (id: string, version = 1, status = "active") =>
  ({ id, version, status, last_modified: `${id}-${version}` }) as Page;

async function open(pages: Page[], startDrafts: Page[] = []) {
  const wenlan = { pages, archived: [] as Page[], reads: 0, looks: 0, openPageReads: 0, asked: 0, broken: false, awayFromRead: false, drafts: startDrafts, during: () => {} };
  let away = false;
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const list = new QueryObserver(client, {
    queryKey: SHELL_PAGES_QUERY_KEY,
    queryFn: async () => { wenlan.reads += 1; if (wenlan.awayFromRead) wenlan.broken = away = true; if (wenlan.broken) throw new Error("busy"); const read = [...wenlan.pages]; wenlan.during(); return read; },
  });
  const openPage = new QueryObserver(client, {
    queryKey: ["page", "soup"],
    queryFn: async () => { wenlan.openPageReads += 1; return page("soup"); },
  });
  const pagesList = new QueryObserver(client, {
    queryKey: ["pages", "active"],
    queryFn: async () => { wenlan.asked += 1; return [...wenlan.pages]; },
  });
  const drafts = new QueryObserver(client, { queryKey: ["pages", "draft"], queryFn: async () => [...wenlan.drafts] });
  const leave = [drafts.subscribe(() => {}), pagesList.subscribe(() => {}), list.subscribe(() => {}), openPage.subscribe(() => {})];
  const stop = pagesKeepUp(client, async (status) => {
    wenlan.looks += 1;
    if (away && wenlan.broken) throw new Error("away");
    return (status === "active" ? wenlan.pages : wenlan.archived)[0];
  });
  await vi.advanceTimersByTimeAsync(0);
  const shown = () => list.getCurrentResult().data?.map((item) => item.id);
  const inPages = () => pagesList.getCurrentResult().data?.map((item) => item.id).sort();
  const inDrafts = () => drafts.getCurrentResult().data?.map((item) => item.id);
  return { client, wenlan, shown, inPages, inDrafts, end: () => { stop(); leave.forEach((go) => go()); client.clear(); } };
}

it("UX-SAVE-4 the first page arriving elsewhere fills an empty Pages list", async () => {
  const { wenlan, inPages, end } = await open([]);
  expect(inPages()).toEqual([]);
  wenlan.pages = [page("soup")];
  await vi.advanceTimersByTimeAsync(5_000);
  expect(inPages()).toEqual(["soup"]);
  expect(wenlan.asked).toBe(1);
  end();
});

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

it("UX-SAVE-4 a list is read again when Wenlan was away for the read and the look after it", async () => {
  const { wenlan, shown, end } = await open([page("soup")]);
  wenlan.pages = [page("stew"), page("soup")];
  wenlan.awayFromRead = true;
  await vi.advanceTimersByTimeAsync(5_000);
  expect(shown()).toEqual(["soup"]);

  wenlan.awayFromRead = wenlan.broken = false;
  await vi.advanceTimersByTimeAsync(20_000);
  expect(shown()).toEqual(["stew", "soup"]);
  end();
});

it("UX-SAVE-4 pages that change while the list is read are read once more", async () => {
  const { wenlan, shown, inPages, end } = await open([page("soup"), page("tart")]);
  wenlan.pages = [page("stew"), page("soup"), page("tart")];
  wenlan.during = () => {
    // Another page goes while this read is on, so what was read is already old.
    wenlan.during = () => {};
    wenlan.archived = [page("tart", 2, "archived")];
    wenlan.pages = [page("stew"), page("soup")];
  };
  await vi.advanceTimersByTimeAsync(5_000);
  await vi.advanceTimersByTimeAsync(20_000);
  expect(shown()).toEqual(["stew", "soup"]);
  expect(inPages()).toEqual(["soup", "stew"]);
  end();
});

it("UX-SAVE-4 an older read of the Pages list that ends late does not hide the new page", async () => {
  const { client, wenlan, inPages, end } = await open([page("soup")]);
  wenlan.pages = [page("stew"), page("soup")];
  await vi.advanceTimersByTimeAsync(5_000);
  await vi.advanceTimersByTimeAsync(1_000);
  client.setQueryData(["pages", "active"], [page("soup")]);
  await vi.advanceTimersByTimeAsync(20_000);
  expect(inPages()).toEqual(["soup", "stew"]);
  end();
});

it("UX-SAVE-4 a draft published and then deleted in another window does not come back", async () => {
  const { wenlan, inDrafts, end } = await open([page("soup")], [page("stew", 1, "draft"), page("plan", 1, "draft")]);
  expect(inDrafts()).toEqual(["stew", "plan"]);
  wenlan.archived = [page("stew", 3, "archived")];
  await vi.advanceTimersByTimeAsync(5_000);
  expect(inDrafts()).toEqual(["plan"]);
  end();
});

it("UX-SAVE-4 a page put back elsewhere stays in a Pages list read since", async () => {
  const { client, wenlan, shown, inPages, end } = await open([page("soup"), page("stew")]);
  wenlan.pages = [page("soup")];
  wenlan.archived = [page("stew", 2, "archived")];
  await vi.advanceTimersByTimeAsync(5_000);
  expect(inPages()).toEqual(["soup"]);

  wenlan.archived = [];
  wenlan.pages = [page("stew", 3), page("soup")];
  await vi.advanceTimersByTimeAsync(1_000);
  await client.refetchQueries({ queryKey: ["pages", "active"] });
  for (let second = 0; second < 25; second += 1) {
    expect(inPages()).toEqual(["soup", "stew"]);
    await vi.advanceTimersByTimeAsync(1_000);
  }
  expect(shown()).toEqual(["stew", "soup"]);
  const { reads } = wenlan;
  await vi.advanceTimersByTimeAsync(60_000);
  expect(wenlan.reads).toBe(reads);
  end();
});

it("UX-SAVE-4 a deleted page goes too when a page nobody saw was deleted right after it", async () => {
  const { wenlan, shown, inPages, end } = await open([page("soup"), page("stew")]);
  await vi.advanceTimersByTimeAsync(5_000);
  wenlan.pages = [page("soup")];
  wenlan.archived = [page("brief", 2, "archived"), page("stew", 2, "archived")];
  await vi.advanceTimersByTimeAsync(5_000);
  expect(shown()).toEqual(["soup"]);
  expect(inPages()).toEqual(["soup"]);
  end();
});

it("UX-SAVE-4 several pages deleted while another arrives during the read all go", async () => {
  const { wenlan, shown, inPages, end } = await open([page("soup"), page("stew"), page("cake")]);
  await vi.advanceTimersByTimeAsync(5_000);
  wenlan.pages = [page("soup")];
  wenlan.archived = [page("cake", 2, "archived"), page("stew", 2, "archived")];
  wenlan.during = () => { wenlan.pages = [page("curry"), page("soup")]; wenlan.during = () => {}; };
  await vi.advanceTimersByTimeAsync(30_000);
  expect(shown()).toEqual(["curry", "soup"]);
  expect(inPages()).toEqual(["curry", "soup"]);
  const { reads } = wenlan;
  await vi.advanceTimersByTimeAsync(60_000);
  expect(wenlan.reads).toBe(reads);
  end();
});

it("UX-SAVE-4 a page deleted right after the window opened goes too, with another deleted after it", async () => {
  const { wenlan, shown, inPages, end } = await open([page("soup"), page("stew")]);
  const now = new Date().toISOString();
  wenlan.pages = [page("soup")];
  wenlan.archived = [{ ...page("brief", 2, "archived"), last_modified: now }, page("stew", 2, "archived")];
  await vi.advanceTimersByTimeAsync(5_000);
  expect(shown()).toEqual(["soup"]);
  expect(inPages()).toEqual(["soup"]);
  const { reads } = wenlan;
  await vi.advanceTimersByTimeAsync(60_000);
  expect(wenlan.reads).toBe(reads);
  end();
});
