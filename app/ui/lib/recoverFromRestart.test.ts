// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { recoverFromRestart } from "./recoverFromRestart";

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

function library(ready = true) {
  const state = { up: true, ready, reads: 0 };
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const probe = vi.fn(async () => { if (!state.up) throw new Error("refused"); });
  const stop = recoverFromRestart(client, probe);
  const pages = new QueryObserver(client, {
    queryKey: ["pages"],
    queryFn: async () => { state.reads += 1; if (!state.up) throw new TypeError("Failed to fetch"); if (!state.ready) throw new Error("failed"); return ["Oslo"]; },
  });
  const leave = pages.subscribe(() => {});
  return { state, client, probe, pages, end: () => { leave(); stop(); client.clear(); } };
}

it("UX-SAVE-2 reads what failed again once Wenlan is back, also when its library opens a little later", async () => {
  const { state, client, pages, probe, end } = library();
  await vi.advanceTimersByTimeAsync(0);
  expect(pages.getCurrentResult().data).toEqual(["Oslo"]);

  state.up = false;
  void client.invalidateQueries({ queryKey: ["pages"] });
  await vi.advanceTimersByTimeAsync(20_000);
  expect(pages.getCurrentResult().isError).toBe(true);
  expect(state.reads).toBe(2);

  state.up = true;
  state.ready = false;
  await vi.advanceTimersByTimeAsync(2_000);
  expect(state.reads).toBe(3);
  state.ready = true;
  await vi.advanceTimersByTimeAsync(2_000);
  expect(pages.getCurrentResult().isSuccess).toBe(true);

  await vi.advanceTimersByTimeAsync(60_000);
  const quiet = probe.mock.calls.length;
  await vi.advanceTimersByTimeAsync(60_000);
  expect(probe).toHaveBeenCalledTimes(quiet);
  end();
});

it("leaves a read alone that fails while Wenlan answers", async () => {
  const { state, pages, probe, end } = library(false);
  await vi.advanceTimersByTimeAsync(60_000);
  expect(pages.getCurrentResult().isError).toBe(true);
  expect(state.reads).toBe(1);
  expect(probe).toHaveBeenCalledTimes(1);
  end();
});

it("waits again when Wenlan stops a second time while things are being read again", async () => {
  const { state, client, pages, end } = library();
  await vi.advanceTimersByTimeAsync(0);
  state.up = false;
  void client.invalidateQueries({ queryKey: ["pages"] });
  await vi.advanceTimersByTimeAsync(4_000);
  state.up = true;
  state.ready = false;
  await vi.advanceTimersByTimeAsync(2_000);
  state.up = false;
  await vi.advanceTimersByTimeAsync(30_000);
  expect(pages.getCurrentResult().isError).toBe(true);
  state.up = true;
  state.ready = true;
  await vi.advanceTimersByTimeAsync(3_000);
  expect(pages.getCurrentResult().isSuccess).toBe(true);
  end();
});

it("reads again after a stop so short that Wenlan already answers", async () => {
  const { state, client, pages, probe, end } = library();
  await vi.advanceTimersByTimeAsync(0);
  probe.mockImplementationOnce(async () => { state.up = true; });
  state.up = false;
  void client.invalidateQueries({ queryKey: ["pages"] });
  await vi.advanceTimersByTimeAsync(0);
  expect(pages.getCurrentResult().isSuccess).toBe(true);
  end();
});
