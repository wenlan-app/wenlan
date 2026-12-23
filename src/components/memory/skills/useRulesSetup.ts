// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useState } from "react";
import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { getRulesSetupStatus, getRulesSetupReview, getRulesSkillUpdates, type RulesReviewItem, type RulesReviewList, type RulesSetupStatus } from "../../../lib/tauri";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { usePersonReadRefused } from "../../../web/NotConnectedNote";
import { useScope } from "../team/scope";
import { HELD_SKILLS_KEY, LOCAL_SKILLS_KEY } from "./FindSkillsView";

const STATUS = ["rules-setup-status"] as const;
export const RULES_REVIEW_QUERY_KEY = ["rules-setup-review"] as const;
const REVIEW = RULES_REVIEW_QUERY_KEY;
const SKILL_UPDATES = ["rules-setup-skill-updates"] as const;
export const RULES_DELIVERY_QUERY_KEY = ["rules-delivery"] as const;
export const RULES_OVERVIEW_QUERY_KEY = ["rules-setup", "personal-overview"] as const;

/** The daemon refused a rules read or step because another rules step held
 *  the rules (409, "Wenlan is busy…"). Nothing was read or changed. */
export function isRulesBusy(error: unknown): boolean {
  const text = error instanceof Error ? error.message : String(error ?? "");
  return /Wenlan is busy/iu.test(text) || (/\b409\b/u.test(text) && /busy/iu.test(text));
}

/** The daemon refused a skill answer because what it showed changed since
 *  (a token from an older preview, or a newer saved skill). */
export function isSkillReviewStale(error: unknown): boolean {
  const text = error instanceof Error ? error.message : String(error ?? "");
  return /changed or hasn't been previewed|Review (?:it|this proposal|this skill) again/iu.test(text);
}

/** The daemon can't take this proposal any more: it was made from an older
 *  version of the skill, so checking again gives the same answer. */
export function isSkillOutdated(error: unknown): boolean {
  const text = error instanceof Error ? error.message : String(error ?? "");
  return /saved skill changed after this proposal/iu.test(text);
}

/** The query key of a skill proposal's delivery preview, by proposal and scope. */
export const SKILL_PREVIEW_KEY = ["rules-skill-preview"] as const;

/** How many times a busy read is tried again: 2 s, 4 s, 8 s, 16 s, then 30 s
 *  each, about two minutes in all. Then the page says Wenlan is still busy and
 *  offers Try again. */
const BUSY_TRIES = 7;

/** A busy read is tried again, waiting longer each time, for about two
 *  minutes; any other failure is not. The last answer stays on screen meanwhile. */
export const BUSY_RETRY = {
  retry: (count: number, error: unknown) => isRulesBusy(error) && count < BUSY_TRIES,
  retryDelay: (attempt: number) => Math.min(2000 * 2 ** attempt, 30_000),
} as const;

/** Where a rules read stands for the page:
 *  - `ok`: it has an answer, or a busy refresh keeps the last one;
 *  - `busy`: no answer yet, and it is trying again;
 *  - `stillBusy`: still busy after about two minutes; Try again asks once more;
 *  - `failed`: it failed for another reason. Its last answer, if any, is out
 *    of date and must not be acted on. */
export type ReadHealth = "ok" | "busy" | "stillBusy" | "failed";

interface ReadQuery {
  readonly data: unknown;
  readonly error: unknown;
  readonly failureReason: unknown;
  readonly isError: boolean;
  readonly isFetching: boolean;
}

export function readHealth(query: ReadQuery): ReadHealth {
  if (query.isError && !query.isFetching) return isRulesBusy(query.error) ? (query.data === undefined ? "stillBusy" : "ok") : "failed";
  if (query.data === undefined && (query.isFetching || query.isError) && isRulesBusy(query.failureReason ?? query.error)) return "busy";
  return "ok";
}

/** Whether a read has no answer yet because the daemon keeps answering busy. */
export function waitsOnBusy(query: ReadQuery): boolean {
  return readHealth(query) === "busy";
}

/** quiet: read the status once and share its answer, without the 15 s poll or
 *  the refetch on focus. For places on every screen (Recent in the sidebar), so the
 *  status, which takes the rules lock, is polled only while a rules screen is open. */
type StatusReadOptions = { quiet?: boolean };

function useStatusQuery(enabled: boolean, { quiet = false }: StatusReadOptions = {}) {
  const example = useExampleWikiActive();
  const { team } = useScope();
  const on = enabled && !__WENLAN_REVIEW__ && !example && !team;
  const status = useQuery({
    queryKey: STATUS,
    queryFn: () => getRulesSetupStatus(),
    enabled: on,
    staleTime: 15_000,
    refetchInterval: quiet ? false : ({ state: { data } }) => data?.enabled && data.adopted ? 15_000 : false,
    refetchOnWindowFocus: quiet ? false : "always",
    ...BUSY_RETRY,
  });
  return { on, status, refused: usePersonReadRefused(status.error) };
}

export function useRulesSetup(enabled = true, options?: StatusReadOptions): RulesSetupStatus | undefined {
  const { on, status, refused } = useStatusQuery(enabled, options);
  // Keep the last answer on a failed refresh unless this tab lost access.
  if (!on || refused || status.data === undefined) return undefined;
  return status.data.enabled ? status.data : undefined;
}

/** The setup as it stands before the first Bring in with tool sync still off:
 *  nothing to show but the way to start. Approving the preview turns it on. */
export function useRulesSetupOffer(enabled = true): RulesSetupStatus | undefined {
  const { on, status, refused } = useStatusQuery(enabled);
  return on && !refused && status.data && !status.data.enabled && status.data.can_adopt ? status.data : undefined;
}

/** Where the setup status read stands ({@link ReadHealth}), whether any answer
 *  is on screen, and Try again. */
export function useRulesSetupRead(enabled = true, options?: StatusReadOptions): { health: ReadHealth; refused: boolean; hasData: boolean; loading: boolean; retry: () => void } {
  const { on, status, refused } = useStatusQuery(enabled, options);
  return {
    health: on ? readHealth(status) : "ok", refused, hasData: !refused && status.data !== undefined,
    // The first read is still on its way: nothing is known yet, so nothing reads as empty.
    loading: on && status.data === undefined && !status.isError,
    retry: () => void status.refetch(),
  };
}

/** Takes answered items off the review list at once, so a row leaves as soon
 *  as its answer went through; the refetch that follows confirms it. A refetch
 *  already on its way with the old list is cancelled first. With no list on
 *  screen yet there is nothing to take off, and the first read is left
 *  running: cancelling it would leave the list waiting on a read that never
 *  comes back. */
export async function dropAnswered(client: QueryClient, answered: (item: RulesReviewItem, list: RulesReviewList) => boolean) {
  if (client.getQueryData(REVIEW) === undefined) return;
  await client.cancelQueries({ queryKey: REVIEW });
  client.setQueryData<RulesReviewList>(REVIEW, (list) => list && { ...list, items: list.items.filter((item) => !answered(item, list)) });
}

// A response may only reconcile notes that existed before its request began.
async function readReview(client: QueryClient) {
  const key = ["skills", "removed-note"] as const;
  const before = client.getQueryData<readonly { undoId?: string; createdAt?: number }[]>(key) ?? [];
  const started = Date.now();
  const list = await getRulesSetupReview();
  const present = new Set((list.removed ?? []).map((line) => line.id));
  client.setQueryData<typeof before>(key, (notes) => notes?.filter((note) =>
    !note.undoId || !before.includes(note) || (note.createdAt ?? Infinity) > started || present.has(note.undoId)));
  return list;
}

export function useRulesSetupReview(enabled: boolean) {
  const client = useQueryClient();
  return useQuery({
    queryKey: REVIEW,
    queryFn: () => readReview(client),
    enabled,
    staleTime: 15_000,
    refetchInterval: enabled ? 15_000 : false,
    ...BUSY_RETRY,
  });
}

/** How long a first read may run before the page stops saying it is loading
 *  and offers Try again: as long as the busy retries take. */
export const FIRST_READ_CAP_MS = 120_000;

/** Whether the review list's first read ran past {@link FIRST_READ_CAP_MS},
 *  and Try again, which starts the wait over. A first read that stopped
 *  without an answer (cancelled, never restarted) is started again, so the
 *  list never shows an endless spinner. */
export function useReviewReadCap(review: ReturnType<typeof useRulesSetupReview>, reads = true): { over: boolean; retry: () => void } {
  const [started, setStarted] = useState(0);
  const [over, setOver] = useState(false);
  const { fetchStatus, refetch } = review;
  // A list that is not read (tool sync is off) is not waited for either.
  const isPending = reads && review.isPending;
  useEffect(() => {
    if (isPending && fetchStatus === "idle") void refetch();
  }, [isPending, fetchStatus, refetch]);
  useEffect(() => {
    setOver(false);
    if (!isPending) return;
    const timer = window.setTimeout(() => setOver(true), FIRST_READ_CAP_MS);
    return () => window.clearTimeout(timer);
  }, [isPending, started]);
  return { over: isPending && over, retry: () => { setStarted((count) => count + 1); void refetch(); } };
}

export function useRulesSkillUpdates(enabled: boolean): ReadonlySet<string> | undefined {
  const updates = useQuery({
    queryKey: SKILL_UPDATES,
    queryFn: () => getRulesSkillUpdates(),
    enabled,
    staleTime: 5 * 60_000,
    retry: false,
    select: (rows) => new Set(rows.filter((row) => row.status.state === "available").map((row) => row.name)),
  });
  return enabled && updates.isSuccess ? updates.data : undefined;
}

export async function refreshRulesSetup(client: QueryClient, refreshSkills = false, forceReview = false) {
  const refreshCached = async (queryKey: readonly unknown[]) => {
    await client.invalidateQueries({ queryKey, refetchType: "none" });
    const defaultQueryFn = client.getDefaultOptions().queries?.queryFn;
    await client.refetchQueries({
      queryKey,
      type: "all",
      predicate: (query) => typeof query.options.queryFn === "function" || typeof defaultQueryFn === "function",
    });
  };
  await Promise.all([
    client.invalidateQueries({ queryKey: STATUS }),
    forceReview ? (async () => {
      await client.cancelQueries({ queryKey: REVIEW });
      await client.invalidateQueries({ queryKey: REVIEW, refetchType: "none" });
      try {
        await client.fetchQuery({ queryKey: REVIEW, queryFn: () => readReview(client), staleTime: 0, ...BUSY_RETRY });
      } catch {
        // Keep the local lines if the daemon could not confirm the list.
      }
    })() : refreshCached(REVIEW),
    client.invalidateQueries({ queryKey: RULES_DELIVERY_QUERY_KEY }),
    client.invalidateQueries({ queryKey: RULES_OVERVIEW_QUERY_KEY }),
    // Adopting, restoring or reviewing a saved skill changes what Wenlan holds.
    refreshCached(HELD_SKILLS_KEY),
    refreshCached(LOCAL_SKILLS_KEY),
    // Another answer can change what a waiting skill's answers would write.
    client.invalidateQueries({ queryKey: SKILL_PREVIEW_KEY }),
    ...(refreshSkills ? [client.invalidateQueries({ queryKey: SKILL_UPDATES })] : []),
  ]);
}
