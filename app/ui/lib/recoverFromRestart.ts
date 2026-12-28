// SPDX-License-Identifier: AGPL-3.0-only
import type { QueryClient } from "@tanstack/react-query";

const PROBE_EVERY_MS = 2_000;
/** Wenlan can answer a moment before its library does, so what still fails is read again. */
const READ_AGAIN_AFTER_MS = [0, 2_000, 5_000];

const wait = (ms: number) => new Promise<void>((resolve) => { setTimeout(resolve, ms); });

/** Wenlan restarts while its window stays open: an update, a sleep, a crash.
 *  Every list read meanwhile says it could not load, and stayed that way until
 *  the person pressed Try again in each place. When a read fails and Wenlan
 *  itself does not answer, this waits for it to come back and reads those
 *  again. A read that fails while Wenlan answers keeps its own error. */
export function recoverFromRestart(client: QueryClient, probe: () => Promise<unknown>): () => void {
  let watching = false;
  let stopped = false;
  const answers = () => probe().then(() => true, () => false);

  const watch = async (error: unknown) => {
    let up = await answers();
    // `fetch` throws a TypeError when nothing answered: Wenlan was away, even
    // if it is back by now.
    if (up && !(error instanceof TypeError)) return;
    do {
      while (!up) {
        await wait(PROBE_EVERY_MS);
        if (stopped) return;
        up = await answers();
      }
      for (const ms of READ_AGAIN_AFTER_MS) {
        if (ms) await wait(ms);
        if (stopped) return;
        await client.invalidateQueries({ predicate: (query) => query.state.status === "error" });
      }
      up = await answers();
    } while (!up);
  };

  const unsubscribe = client.getQueryCache().subscribe((event) => {
    if (watching || stopped || event.type !== "updated" || event.action.type !== "error") return;
    watching = true;
    void watch(event.action.error).finally(() => { watching = false; });
  });
  return () => { stopped = true; unsubscribe(); };
}
