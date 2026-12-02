// SPDX-License-Identifier: AGPL-3.0-only
import { useQuery, type QueryClient } from "@tanstack/react-query";
import { getRulesSetupStatus, getRulesSetupReview, getRulesSkillUpdates, type RulesSetupStatus } from "../../../lib/tauri";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { useScope } from "../team/scope";
import { HELD_SKILLS_KEY, LOCAL_SKILLS_KEY } from "./FindSkillsView";

const STATUS = ["rules-setup-status"] as const;
const REVIEW = ["rules-setup-review"] as const;
const SKILL_UPDATES = ["rules-setup-skill-updates"] as const;
export const RULES_DELIVERY_QUERY_KEY = ["rules-delivery"] as const;
export const RULES_OVERVIEW_QUERY_KEY = ["rules-setup", "personal-overview"] as const;

/** The daemon refused a rules read or step because another rules step held
 *  the rules (409, "Wenlan is busy…"). Nothing was read or changed. */
export function isRulesBusy(error: unknown): boolean {
  const text = error instanceof Error ? error.message : String(error ?? "");
  return /Wenlan is busy/iu.test(text) || (/\b409\b/u.test(text) && /busy/iu.test(text));
}

/** A busy read is tried again, waiting longer each time (2 s, 4 s, … 30 s);
 *  any other failure is not. The last answer stays on screen meanwhile. */
export const BUSY_RETRY = {
  retry: (_count: number, error: unknown) => isRulesBusy(error),
  retryDelay: (attempt: number) => Math.min(2000 * 2 ** attempt, 30_000),
} as const;

/** Whether a read has no answer yet because the daemon keeps answering busy. */
export function waitsOnBusy(query: { data: unknown; error: unknown; failureReason: unknown }): boolean {
  return query.data === undefined && isRulesBusy(query.failureReason ?? query.error);
}

function useStatusQuery(enabled: boolean) {
  const example = useExampleWikiActive();
  const { team } = useScope();
  const on = enabled && !__WENLAN_REVIEW__ && !example && !team;
  const status = useQuery({
    queryKey: STATUS,
    queryFn: () => getRulesSetupStatus(),
    enabled: on,
    staleTime: 15_000,
    refetchInterval: ({ state: { data } }) => data?.enabled && data.adopted ? 15_000 : false,
    refetchOnWindowFocus: "always",
    ...BUSY_RETRY,
  });
  return { on, status };
}

export function useRulesSetup(enabled = true): RulesSetupStatus | undefined {
  const { on, status } = useStatusQuery(enabled);
  // A busy or failed refresh keeps the last answer: it never reads as no setup.
  if (!on || status.data === undefined) return undefined;
  return status.data.enabled ? status.data : undefined;
}

/** No setup status yet because Wenlan is busy: the page says so and tries again. */
export function useRulesSetupBusy(enabled = true): boolean {
  const { on, status } = useStatusQuery(enabled);
  return on && waitsOnBusy(status);
}

export function useRulesSetupReview(enabled: boolean) {
  return useQuery({
    queryKey: REVIEW,
    queryFn: () => getRulesSetupReview(),
    enabled,
    staleTime: 15_000,
    refetchInterval: enabled ? 15_000 : false,
    ...BUSY_RETRY,
  });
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

export async function refreshRulesSetup(client: QueryClient, refreshSkills = false) {
  await Promise.all([
    client.invalidateQueries({ queryKey: STATUS }),
    client.invalidateQueries({ queryKey: REVIEW }),
    client.invalidateQueries({ queryKey: RULES_DELIVERY_QUERY_KEY }),
    client.invalidateQueries({ queryKey: RULES_OVERVIEW_QUERY_KEY }),
    // Adopting, restoring or reviewing a saved skill changes what Wenlan holds.
    client.invalidateQueries({ queryKey: HELD_SKILLS_KEY }),
    client.invalidateQueries({ queryKey: LOCAL_SKILLS_KEY }),
    ...(refreshSkills ? [client.invalidateQueries({ queryKey: SKILL_UPDATES })] : []),
  ]);
}
