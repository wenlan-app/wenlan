// SPDX-License-Identifier: AGPL-3.0-only
import { Fragment, lazy, Suspense, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { ArrowRight, NotePencil, ShieldCheck } from "@phosphor-icons/react";
import type { TFunction } from "i18next";
import {
  listHeldSkills,
  listAgentActivity,
  listAgents,
  listRecentChanges,
  type PageChange,
  type AgentActivityItem,
} from "../../lib/tauri";
import { resolveAgentActionName, resolveAgentDisplayName, toolFamilyOf } from "../../lib/agents";
import { relativeTime } from "../../lib/relativeTime";
import { displayTitle } from "../../lib/displayTitle";
import { ChangeDialog, PERSON } from "./space-detail/SpaceRecentChanges";
import ActivityNow from "./activity/ActivityNow";
import ActivityDiscoveries from "./activity/ActivityDiscoveries";
import ActivitySetAside from "./activity/ActivitySetAside";
import "./activity/activityVisual.css";
import "./activity/KnowledgeCheck.css";
import { Select } from "./settings/primitives";
import { HELD_SKILLS_KEY } from "./skills/FindSkillsView";

const KnowledgeCheck = lazy(() => import("./activity/KnowledgeCheck"));

interface ActivityFeedProps {
  onNavigateMemory: (sourceId: string) => void;
  onOpenReview?: (reviewId?: string) => void;
  onOpenPage?: (id: string) => void;
  onOpenSkill?: (name: string) => void;
  onOpenRules?: () => void;
  /** Navigates to Settings, Intelligence from the Now section's models line. */
  onOpenIntelligence?: () => void;
  /** What home held, where there is no home (UX-HOME-8). */
  lead?: ReactNode;
  privateActivity?: boolean;
  needsYou?: boolean;
}

const PRIVATE_VISIT_KEY = "wenlan-activity-visit:private";

type TimeGroup = "today" | "yesterday" | "thisWeek" | "older";

function getTimeGroup(ts: number): TimeGroup {
  const now = new Date();
  const todayStart = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime() / 1000;
  const yesterdayStart = todayStart - 86400;
  const weekStart = todayStart - 6 * 86400;

  if (ts >= todayStart) return "today";
  if (ts >= yesterdayStart) return "yesterday";
  if (ts >= weekStart) return "thisWeek";
  return "older";
}

function accentColor(action: string): string {
  // Distinct accent per MCP tool / backend action type
  switch (action) {
    case "store":
      return "var(--mem-accent-indigo)"; // remember
    case "search":
      return "var(--mem-accent-glow)"; // recall
    case "read":
      return "var(--mem-accent-sage)"; // context
    case "refine":
      return "var(--mem-accent-amber)"; // refinement / merge
    case "forget":
      return "var(--mem-accent-warm)"; // destructive
    case "page_create":
    case "page_grow":
    case "page_update":
    case "page_attach":
      return "var(--mem-accent-page)"; // knowledge compilation
    case "steep":
      return "var(--mem-accent-amber)"; // steeping — background consolidation
    default:
      return "var(--mem-accent-indigo)";
  }
}

function jsonRecord(value: string | null): Record<string, unknown> | null {
  if (!value) return null;
  try {
    const parsed = JSON.parse(value);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? parsed as Record<string, unknown>
      : null;
  } catch {
    return null;
  }
}

function stringField(record: Record<string, unknown> | null, field: string): string | null {
  const value = record?.[field];
  return typeof value === "string" ? value : null;
}

function refinementActionLabel(action: string | null, t: TFunction): string {
  switch (action) {
    case "entity_merge":
      return t("activity.refinementActions.entityMerge");
    case "relation_conflict":
      return t("activity.refinementActions.relationConflict");
    case "detect_contradiction":
      return t("activity.refinementActions.detectContradiction");
    case "suggest_entity":
      return t("activity.refinementActions.suggestEntity");
    case "dedup_merge":
      return t("activity.refinementActions.dedupMerge");
    default:
      return t("activity.refinementActions.unknown");
  }
}

function refinementStatusLabel(status: string | null, t: TFunction): string {
  switch (status) {
    case "dismissed":
      return t("activity.refinementStatuses.dismissed");
    case "resolved":
      return t("activity.refinementStatuses.resolved");
    case "awaiting_review":
      return t("activity.refinementStatuses.awaitingReview");
    case "auto_applied":
      return t("activity.refinementStatuses.autoApplied");
    default:
      return t("activity.refinementStatuses.updated");
  }
}

function localizedSteepHeadline(detail: string, t: TFunction, language: string): string {
  let match = detail.match(/^Wenlan resolved a memory contradiction$/);
  if (match) return t("activity.natural.steepResolvedContradictions", { count: 1 });

  match = detail.match(/^Wenlan resolved (\d+) memory contradictions$/);
  if (match) {
    return t("activity.natural.steepResolvedContradictions", {
      count: Number(match[1]),
    });
  }

  match = detail.match(/^Wenlan refreshed a page with new information$/);
  if (match) return t("activity.natural.steepRefreshPage");

  const legacyPageUnit = "con" + "cept";

  match = detail.match(
    new RegExp(`^Wenlan refreshed (\\d+) ${legacyPageUnit}s with new information$`),
  );
  if (match) {
    return t("activity.natural.steepRefreshPages", {
      count: Number(match[1]),
    });
  }

  match = detail.match(/^Wenlan steeped your memories into a new page$/);
  if (match) return t("activity.natural.steepNewPage");

  match = detail.match(
    new RegExp(`^Wenlan steeped your memories into (\\d+) new ${legacyPageUnit}s$`),
  );
  if (match) {
    return t("activity.natural.steepNewPages", {
      count: Number(match[1]),
    });
  }

  match = detail.match(/^Wenlan steeped a recent activity burst into a recap$/);
  if (match) return t("activity.natural.steepRecap", { count: 1 });

  match = detail.match(/^Wenlan steeped (\d+) recent activity bursts into recaps$/);
  if (match) return t("activity.natural.steepRecap", { count: Number(match[1]) });

  return language.startsWith("en") ? detail : t("activity.natural.steep");
}

function naturalLanguage(item: AgentActivityItem, t: TFunction, language: string): string {
  const count = item.memory_titles.length;
  const pageTitle = item.opens?.find((target) => target.kind === "page")?.title;
  const detail = jsonRecord(item.detail);

  switch (item.action) {
    case "read":
      if (count > 0) {
        return t("activity.natural.readWithMemories", { count });
      }
      return t("activity.natural.read");
    case "search":
      if (item.query) {
        return count > 0
          ? t("activity.natural.searchWithMemories", { count })
          : t("activity.natural.search");
      }
      return t("activity.natural.search");
    case "store":
      if (count > 0) {
        return t("activity.natural.storeWithMemories", { count });
      }
      return t("activity.natural.store");
    case "refine":
      if (count > 0) {
        const subject = item.memory_titles[0]
          ? `"${truncate(displayTitle(item.memory_titles[0]), 40)}"`
          : t("activity.memory", { count: 1 });
        return t("activity.natural.refineTitle", { title: subject });
      }
      return t("activity.natural.refine");
    case "forget":
      // Memory is gone after delete, so memory_titles will be empty —
      // title is carried in `detail` instead (see handle_delete_memory).
      return t("activity.natural.forget");
    case "own_edit":
      return t("activity.natural.ownEdit");
    case "page_grow":
      // Page title carried in `detail` (pages aren't in the memories table,
      // so the title lookup in list_agent_activity won't find them).
      return t("activity.natural.pageGrow");
    case "page_update":
      return t("activity.natural.pageUpdate");
    case "page_create":
      return count > 0
        ? t("activity.natural.pageCreateWithMemories", { count })
        : t("activity.natural.pageCreate");
    case "page_attach":
      return t("activity.natural.pageAttach");
    case "page_skip_user_edited":
      return t("activity.natural.pageSkipUserEdited");
    case "entity_create":
      return t("activity.natural.entityCreate");
    case "relation_create":
      return t("activity.natural.relationCreate");
    case "relation_supersede_auto":
      return t("activity.natural.relationSupersedeAuto");
    case "observation_add":
      return t("activity.natural.observationAdd");
    case "steep":
      // The backend headline IS the natural language text for steep events.
      // Written by classify_* functions in refinery.rs.
      return item.detail
        ? localizedSteepHeadline(item.detail, t, language)
        : t("activity.natural.steep");
    case "refinement_resolve": {
      const payload = jsonRecord(item.detail);
      return t("activity.natural.refinementResolveWithStatus", {
        action: refinementActionLabel(stringField(payload, "action"), t),
        status: refinementStatusLabel(stringField(payload, "new_status"), t),
      });
    }
    case "refinement_apply": {
      const payload = jsonRecord(item.detail);
      return t("activity.natural.refinementApply", {
        action: refinementActionLabel(stringField(payload, "action"), t),
      });
    }
    case "revision_accept":
      return t("activity.natural.revisionAccept");
    case "revision_dismiss":
      return t("activity.natural.revisionDismiss");
    case "contradiction_dismiss":
      return t("activity.natural.contradictionDismiss");
    case "skill_read":
    case "skill_reported": {
      const title = pageTitle ?? stringField(detail, "page_title");
      const key = item.action === "skill_read" ? "skillRead" : "skillReported";
      return title
        ? t(`activity.natural.${key}`, { title: truncate(title, 40) })
        : t(`activity.natural.${key}Untitled`);
    }
    case "page_read":
      return pageTitle || stringField(detail, "page_title")
        ? t("activity.natural.pageRead", { title: truncate(pageTitle ?? stringField(detail, "page_title")!, 40) })
        : t("activity.natural.pageReadUntitled");
    case "held_skill_read": {
      const name = stringField(detail, "skill_name");
      return name
        ? t("activity.natural.heldSkillRead", { name: truncate(name, 40) })
        : t("activity.natural.heldSkillReadUntitled");
    }
    case "personal_rules_read":
      return t("activity.natural.personalRulesRead");
    default:
      // A detail written as JSON is for the program, never for a person.
      return language.startsWith("en") && item.detail && !jsonRecord(item.detail)
        ? item.detail
        : t("activity.natural.fallback");
  }
}

function truncate(s: string, max: number): string {
  if (s.length <= max) return s;
  return s.slice(0, max).trimEnd() + "…";
}

function capitalize(s: string): string {
  if (!s) return s;
  return s.charAt(0).toUpperCase() + s.slice(1);
}

function sentenceCaseForLocale(s: string, language: string): string {
  return language.startsWith("en") ? capitalize(s) : s;
}

/// Extract the page title out of the activity `detail` field. Page
/// events carry their title quoted inside `detail` because page titles
/// don't live in the `memories` table and can't be resolved by the activity
/// lister's title lookup. Format:
///   `grew "React Hooks"`
///   `created "React Hooks" from 5 memories`
function extractPageTitle(detail: string | null): string | null {
  if (!detail) return null;
  const m = detail.match(/"([^"]+)"/);
  if (m) return m[1];
  return detail.match(/^title=(.+), sources=\d+$/)?.[1] ?? null;
}

/// Short, human-readable label for the action — used in filter pills and as
/// a prominent tag on each entry. Keep aligned with `naturalLanguage()` above.
function actionLabel(action: string, t: TFunction): string {
  switch (action) {
    case "store":
      return t("activity.actions.store");
    case "search":
      return t("activity.actions.search");
    case "read":
      return t("activity.actions.read");
    case "refine":
      return t("activity.actions.refine");
    case "forget":
      return t("activity.actions.forget");
    case "page_create":
      return t("activity.actions.pageCreate");
    case "page_grow":
      return t("activity.actions.pageGrow");
    case "own_edit":
    case "page_update":
      return t("activity.actions.pageUpdate");
    case "page_attach":
      return t("activity.actions.pageAttach");
    case "page_skip_user_edited":
      return t("activity.actions.pageSkipUserEdited");
    case "entity_create":
      return t("activity.actions.entityCreate");
    case "relation_create":
      return t("activity.actions.relationCreate");
    case "relation_supersede_auto":
      return t("activity.actions.relationSupersedeAuto");
    case "observation_add":
      return t("activity.actions.observationAdd");
    case "steep":
      return t("activity.actions.steep");
    case "refinement_resolve":
      return t("activity.actions.refinementResolve");
    case "refinement_apply":
      return t("activity.actions.refinementApply");
    case "revision_accept":
      return t("activity.actions.revisionAccept");
    case "revision_dismiss":
      return t("activity.actions.revisionDismiss");
    case "contradiction_dismiss":
      return t("activity.actions.contradictionDismiss");
    case "skill_read":
    case "personal_rules_read":
      return t("activity.actions.rulesRead");
    case "held_skill_read":
      return t("activity.actions.heldSkillRead");
    case "page_read":
      return t("activity.actions.pageRead");
    case "skill_reported":
      return t("activity.actions.skillReported");
    default:
      // An action kind this build does not know is never shown as its key.
      return t("activity.actions.other");
  }
}

function groupActivities(items: AgentActivityItem[]): [TimeGroup, AgentActivityItem[]][] {
  const groups = new Map<TimeGroup, AgentActivityItem[]>();
  const order: TimeGroup[] = ["today", "yesterday", "thisWeek", "older"];

  for (const item of items) {
    const group = getTimeGroup(item.timestamp);
    if (!groups.has(group)) groups.set(group, []);
    groups.get(group)!.push(item);
  }

  return order.filter((g) => groups.has(g)).map((g) => [g, groups.get(g)!]);
}

const foldableReadActions = new Set([
  "skill_read",
  "page_read",
  "held_skill_read",
  "personal_rules_read",
]);

function readItemKey(item: AgentActivityItem): string | null {
  const target = item.opens?.find((open) => open.kind === "page");
  if (target) return `page:${target.id}`;
  const detail = jsonRecord(item.detail);
  const title = stringField(detail, "page_title");
  if (title) return `page-title:${title}`;
  const skill = stringField(detail, "skill_name");
  if (skill) return `skill:${skill}`;
  return item.action === "personal_rules_read" ? "rules" : null;
}

function foldReadEvents(
  items: AgentActivityItem[],
  sameTool: (a: string, b: string) => boolean,
): AgentActivityItem[] {
  const folded: AgentActivityItem[] = [];
  for (const item of items) {
    const previous = folded[folded.length - 1];
    const key = readItemKey(item);
    if (
      previous &&
      foldableReadActions.has(item.action) &&
      previous.action === item.action &&
      key !== null &&
      readItemKey(previous) === key &&
      sameTool(previous.agent_name, item.agent_name) &&
      Math.abs(previous.timestamp - item.timestamp) <= 60
    ) continue;
    folded.push(item);
  }
  return folded;
}

// Same rule the filter uses to fold names into one tool, so "wenlan-skills"
// counts as the Wenlan app too.
const isAppActor = (name: string) => !!name.trim() && toolFamilyOf({ name, agent_type: "" }) === "wenlan";
// "system" is also the fallback when the writer is unknown, so it stays unnamed.
const unnamedNames = new Set(["", "api", "unknown", "system", "test-agent", "smoke-test"]);
// Only the exact "person" is the person; "person:<id>" and the like stay unnamed.
const unnamedActors = { has: (name: string) => unnamedNames.has(name)
  || (name !== "person" && toolFamilyOf({ name, agent_type: "" }) === "person") };

function sameActivityItem(a: AgentActivityItem, b: AgentActivityItem): boolean {
  const targets = (item: AgentActivityItem) => {
    const pages = item.opens?.filter((target) => target.kind === "page") ?? [];
    return pages.length ? pages : item.opens?.filter((target) => target.kind === "memory") ?? [];
  };
  const left = targets(a);
  const right = targets(b);
  // The listed ids are what the event touched; links leave out anything no
  // longer there, so they decide only when neither event lists ids.
  if (a.memory_ids || b.memory_ids) return a.memory_ids === b.memory_ids;
  return (left.length === 1 && right.length === 1
    && left[0].kind === right[0].kind && left[0].id === right[0].id);
}

function groupPrivateEvents(items: AgentActivityItem[], sameWho: (a: string, b: string) => boolean): AgentActivityItem[][] {
  const groups: AgentActivityItem[][] = [];
  for (const item of items) {
    const group = groups[groups.length - 1];
    const first = group?.[0];
    if (first && first.action !== "own_edit" && item.action !== "own_edit" && !unnamedActors.has(first.agent_name) && !unnamedActors.has(item.agent_name)
      && sameActivityItem(first, item) && sameWho(first.agent_name, item.agent_name)
      && first.timestamp - item.timestamp >= 0 && first.timestamp - item.timestamp <= 600) group.push(item);
    else groups.push([item]);
  }
  return groups;
}

// ── Filter dropdown ───────────────────────────────────────────────────
// Uses the shared `Select` primitive. `w-fit` wrapper is required: Select's
// wrapper span and inner <select> are both `w-full`, so it needs a `w-fit`
// ancestor to avoid stretching to fill this flex-end toolbar row.

function FilterSelect({
  label,
  items,
  selected,
  renderLabel,
  onSelect,
  allLabel,
}: {
  label: string;
  items: string[];
  selected: string | null;
  renderLabel?: (item: string) => string;
  onSelect: (value: string | null) => void;
  allLabel?: string;
}) {
  const display = renderLabel ?? ((s: string) => s);
  return (
    <div className="w-fit shrink-0">
      <Select
        size="sm"
        value={selected ?? ""}
        onChange={(e) => onSelect(e.target.value || null)}
        aria-label={label}
      >
        <option value="">{allLabel ?? label}</option>
        {items.map((a) => (
          <option key={a} value={a}>
            {display(a)}
          </option>
        ))}
      </Select>
    </div>
  );
}

export default function ActivityFeed({
  onNavigateMemory,
  onOpenReview,
  onOpenPage,
  onOpenSkill,
  onOpenRules,
  onOpenIntelligence,
  lead,
  privateActivity = false,
  needsYou = false,
}: ActivityFeedProps) {
  const { t, i18n } = useTranslation();
  const [knowledgeOpen, setKnowledgeOpen] = useState(false);
  // The person's last visit to Private Activity: read once when the screen
  // opens, and moved on only after this visit has fresh events to show.
  const [lastVisit, setLastVisit] = useState<number | null>(null);
  const visitOpenedAt = useRef<number | null>(null);
  useEffect(() => {
    if (!privateActivity || visitOpenedAt.current !== null) return;
    visitOpenedAt.current = Date.now();
    try {
      const stored = localStorage.getItem(PRIVATE_VISIT_KEY);
      const previous = stored === null ? NaN : Number(stored);
      setLastVisit(Number.isFinite(previous) && previous > 0 ? previous : null);
    } catch { setLastVisit(null); }
  }, [privateActivity]);
  const activityQuery = useQuery({
    queryKey: ["agentActivity"],
    queryFn: () => listAgentActivity(100),
    refetchInterval: 15000,
    staleTime: 30000,
  });
  const { data: recentChanges = [], isError: changesError } = useQuery({
    // Its own key: a Space may be named anything, so ["recent-changes", <space>] could be a team's.
    queryKey: ["activity-own-edits"],
    queryFn: () => listRecentChanges(100),
    enabled: privateActivity,
    staleTime: 15_000,
    refetchInterval: 15_000,
    retry: false,
  });
  const queryClient = useQueryClient();
  const [openChange, setOpenChange] = useState<PageChange | null>(null);
  const ownEdits = useMemo(() => {
    if (!privateActivity || changesError) return [];
    const newest = new Map<string, PageChange>();
    for (const change of recentChanges) {
      // An archive or a restore is not an edit, and Activity shows those itself.
      if (!change.edited_by || !PERSON.has(change.edited_by) || (change.change_kind !== "revised" && change.change_kind !== "created")) continue;
      const day = new Date(change.changed_at_ms).toDateString();
      const key = JSON.stringify([change.page_id, day]);
      if (!newest.has(key) || newest.get(key)!.changed_at_ms < change.changed_at_ms) newest.set(key, change);
    }
    return [...newest.values()];
  }, [privateActivity, changesError, recentChanges]);
  const activities = useMemo(() => [...(activityQuery.data ?? []), ...ownEdits.map((change, index): AgentActivityItem => ({
    id: -index - 1, timestamp: change.changed_at_ms / 1000, agent_name: "person", action: "own_edit",
    memory_ids: null, query: null, detail: null, memory_titles: [],
    opens: [{ kind: "page", id: change.page_id, title: change.title }],
  }))].sort((a, b) => b.timestamp - a.timestamp).slice(0, 100), [activityQuery.data, ownEdits]);
  const hasHeldSkillReads = activities.some((item) => item.action === "held_skill_read");
  const { data: heldSkills = [] } = useQuery({
    queryKey: HELD_SKILLS_KEY,
    queryFn: listHeldSkills,
    enabled: hasHeldSkillReads,
    retry: false,
  });

  // Connected Agents — used to resolve friendly display names. User overrides
  // here always beat the built-in KNOWN_CLIENTS registry.
  const { data: connectedAgents = [] } = useQuery({
    queryKey: ["agents"],
    queryFn: listAgents,
    staleTime: 60000,
  });

  const [agentFilter, setAgentFilter] = useState<string | null>(null);
  const [actionFilter, setActionFilter] = useState<string | null>(null);

  // Derive unique agent + action lists from what's actually in the feed —
  // ordered by activity count (descending) so the most-active pills sit leftmost.
  // Diagnostic fallback names written by the daemon when no real agent could
  // be resolved. They're not user-facing agents — hide them from the filter.
  // See `extract_agent_name` in `crates/origin-server/src/memory_routes.rs`.
  // `person` marks the person's own deletes and archives in the app; they
  // are not an agent either.
  const FALLBACK_AGENT_NAMES = new Set([
    "api",
    "unknown",
    "person",
    "system",
    "test-agent",
    "smoke-test",
  ]);

  // A tool's spellings ("codex", "codex-mcp-client"; "chatgpt", "chatgpt-mcp")
  // share one filter entry: same tool family, or the same name to a person.
  const toolFamily = (name: string) => {
    const connection = connectedAgents.find((agent) => agent.name === name);
    return toolFamilyOf({ name, agent_type: connection?.agent_type ?? "" });
  };
  const toolKey = (name: string) =>
    resolveAgentActionName(toolFamily(name), connectedAgents).trim().toLowerCase();

  const agents = useMemo(() => {
    const counts = new Map<string, number>();
    // Seed from observed activity (the 100-event window).
    for (const a of activities) {
      if (FALLBACK_AGENT_NAMES.has(a.agent_name) || (privateActivity && (isAppActor(a.agent_name) || unnamedActors.has(a.agent_name)))) continue;
      counts.set(a.agent_name, (counts.get(a.agent_name) ?? 0) + 1);
    }
    // Union with registered agents — ensures agents you've explicitly set up
    // appear in the filter even when they haven't written anything within the
    // last 100 events (e.g. Cursor with 2 events from three weeks ago used to
    // disappear from the dropdown because pagination clipped it out).
    for (const c of connectedAgents) {
      if (FALLBACK_AGENT_NAMES.has(c.name) || (privateActivity && (isAppActor(c.name) || unnamedActors.has(c.name)))) continue;
      if (!counts.has(c.name)) counts.set(c.name, 0);
    }
    // One chip per tool: identities that read the same to a person
    // ("codex", "codex-mcp-client") share one entry and add their counts.
    const byTool = new Map<string, { name: string; count: number; best: number }>();
    for (const [name, count] of counts) {
      const key = toolKey(name);
      const seen = byTool.get(key);
      if (!seen) byTool.set(key, { name, count, best: count });
      else {
        seen.count += count;
        if (count > seen.best) {
          seen.name = name;
          seen.best = count;
        }
      }
    }
    return [...byTool.values()]
      .sort((a, b) => {
        // Agents with real activity sort first (by count desc), then zero-count
        // registered agents alphabetically.
        if (b.count !== a.count) return b.count - a.count;
        return a.name.localeCompare(b.name);
      })
      .map(({ name }) => toolFamily(name));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activities, connectedAgents, privateActivity]);

  const whoOptions = privateActivity
    ? [...(activities.some((a) => a.agent_name === "person") ? ["person"] : []), ...agents,
      ...(activities.some((a) => isAppActor(a.agent_name)) ? ["wenlan"] : [])]
    : agents;
  const whoLabel = (id: string) => id === "person" ? t("activityStatus.you")
    : id === "wenlan" ? t("activityStatus.wenlanApp") : resolveAgentActionName(id, connectedAgents);

  const actions = useMemo(() => {
    const counts = new Map<string, number>();
    for (const a of activities) {
      const label = actionLabel(a.action, t);
      counts.set(label, (counts.get(label) ?? 0) + 1);
    }
    return [...counts.entries()]
      .sort((a, b) => b[1] - a[1])
      .map(([label]) => label);
  }, [activities, t]);

  // Reset filters if their selected value no longer appears in the feed
  // (e.g., paginated out after a refetch).
  useEffect(() => {
    if (agentFilter !== null && !whoOptions.includes(agentFilter)) {
      setAgentFilter(null);
    }
  }, [agentFilter, agents, privateActivity, activities]);
  useEffect(() => { setAgentFilter(null); }, [privateActivity]);
  useEffect(() => {
    if (actionFilter !== null && !actions.includes(actionFilter)) {
      setActionFilter(null);
    }
  }, [actionFilter, actions]);

  const sameTool = (a: string, b: string) => a === b || toolKey(a) === toolKey(b);
  const sameWho = (a: string, b: string) => {
    if (isAppActor(a) || isAppActor(b)) return isAppActor(a) && isAppActor(b);
    if (a === "person" || b === "person" || unnamedActors.has(a) || unnamedActors.has(b)) return a === b;
    return sameTool(a, b);
  };

  // What this visit has put on screen counts as seen: the newest event shown,
  // never the clock, so an event that was not shown stays new next time.
  // Only once the AI tools' events have loaded: an own edit alone must not pass over events not yet shown.
  const newestShown = privateActivity && !knowledgeOpen && visitOpenedAt.current !== null && activityQuery.isSuccess
    ? Math.max(0, ...activities.map((item) => item.timestamp * 1000))
    : 0;
  useEffect(() => {
    if (newestShown <= 0) return;
    try {
      const stored = Number(localStorage.getItem(PRIVATE_VISIT_KEY));
      if (!(Number.isFinite(stored) && stored >= newestShown)) localStorage.setItem(PRIVATE_VISIT_KEY, String(newestShown));
    } catch { /* a convenience only */ }
  }, [newestShown]);
  const visibleActivities = activities.filter((a) => {
    if (agentFilter && !(privateActivity ? sameWho(a.agent_name, agentFilter) : sameTool(a.agent_name, agentFilter))) return false;
    if (actionFilter && actionLabel(a.action, t) !== actionFilter) return false;
    return true;
  });
  const foldedActivities = foldReadEvents(visibleActivities, sameTool);

  const pageTitle = (
    <h1
      style={{
        color: "var(--mem-text)",
        fontFamily: "var(--mem-font-body)",
        fontSize: "24px",
        fontWeight: 600,
        margin: 0,
      }}
    >
      {t("activityStatus.title")}
    </h1>
  );
  const pageReview = onOpenReview ? (
    <button type="button" className="mem-activity-review-link" onClick={() => onOpenReview()}>
      <NotePencil aria-hidden="true" size={18} />
      <span>{t("home.reviewPageChanges")}</span>
      <ArrowRight aria-hidden="true" size={16} />
    </button>
  ) : null;
  const knowledgeEntry = (
    <button type="button" className="mem-activity-knowledge-link" onClick={() => setKnowledgeOpen(true)}>
      <ShieldCheck aria-hidden="true" size={18} />
      <span>{t("knowledgeCheck.title")}</span>
      <ArrowRight aria-hidden="true" size={16} />
    </button>
  );
  const pageHeader = <><header className="mem-activity-page-header">{pageTitle}<div className="mem-activity-page-actions">{pageReview}{knowledgeEntry}</div></header>{privateActivity && needsYou && lead ? <section><h2 className="mem-activity-section-title">{t("activityStatus.waitingForYou")}</h2>{lead}</section> : lead}</>;
  const background = <div className="mem-activity-background"><ActivityNow onOpenIntelligence={onOpenIntelligence} /><ActivitySetAside /><ActivityDiscoveries /></div>;
  const recentTitle = <h2 className="mem-activity-section-title mem-activity-recent-title">{t("activityDiscoveries.recent")}</h2>;
  const eventsError = activityQuery.isError ? (
    <div role="alert" className="flex flex-col items-start gap-3">
      <p>{t("activityStatus.eventsError")}</p>
      <button type="button" onClick={() => void activityQuery.refetch()}>
        {t("activityStatus.readAgain")}
      </button>
    </div>
  ) : null;

  if (knowledgeOpen) {
    return <Suspense fallback={<p role="status">{t("activityStatus.eventsLoading")}</p>}>
      <KnowledgeCheck
        onBack={() => setKnowledgeOpen(false)}
        onOpenReview={onOpenReview}
        onOpenPage={onOpenPage}
        onNavigateMemory={onNavigateMemory}
      />
    </Suspense>;
  }

  if (!privateActivity && activityQuery.isLoading && activityQuery.data === undefined) {
    return (
      <div className="mem-activity-page flex flex-col">
        {pageHeader}
        {background}
        {recentTitle}
        <p role="status">{t("activityStatus.eventsLoading")}</p>
      </div>
    );
  }

  if (!privateActivity && activityQuery.isError && activityQuery.data === undefined) {
    return (
      <div className="mem-activity-page flex flex-col">
        {pageHeader}
        {background}
        {recentTitle}
        {eventsError}
      </div>
    );
  }

  // No agent has read from the library yet — but background work still has
  // something to say, and this is the page a new user lands on to find out
  // what Wenlan is doing. Returning the bare empty state here hid the Now
  // section exactly when it was the only thing worth reading.
  if (!privateActivity && activities.length === 0) {
    return (
      <div className="mem-activity-page flex flex-col">
        {pageHeader}
        {background}
        {recentTitle}
        {eventsError}
        <div
          className="mem-activity-empty-history"
        >
          <p
            style={{
              fontFamily: "var(--mem-font-body)",
              fontSize: "14px",
              color: "var(--mem-text-tertiary)",
              textAlign: "start",
              lineHeight: 1.6,
            }}
          >
            {t("activity.empty.noActivity")}
          </p>
        </div>
      </div>
    );
  }

  const grouped = groupActivities(foldedActivities);

  const agentLabelForMessage = agentFilter
    ? privateActivity ? whoLabel(agentFilter) : resolveAgentDisplayName(agentFilter, connectedAgents)
    : null;
  const emptyReason = actionFilter
    ? agentLabelForMessage
      ? t("activity.empty.noActionFrom", {
          action: actionFilter.toLocaleLowerCase(i18n.language),
          agent: agentLabelForMessage,
        })
      : t("activity.empty.noAction", {
          action: actionFilter.toLocaleLowerCase(i18n.language),
        })
    : agentLabelForMessage
      ? t("activity.empty.noAgent", { agent: agentLabelForMessage })
      : null;

  const hasActionFilter = actions.length > 1;
  const hasAgentFilter = privateActivity ? whoOptions.length > 0 : agents.length > 1;
  const showToolbar = hasActionFilter || hasAgentFilter;

  const renderGroups = (groups: ReturnType<typeof groupActivities>) => {
    const runs = privateActivity ? groupPrivateEvents(groups.flatMap(([, items]) => items), sameWho) : [];
    const headings = privateActivity ? [...new Set(runs.map(([item]) => getTimeGroup(item.timestamp)))].map((group) =>
      [group, runs.filter(([item]) => getTimeGroup(item.timestamp) === group)] as const)
      : groups.map(([group, items]) => [group, items.map((item) => [item])] as const);
    return (
    <div className="flex flex-col gap-8">
      {headings.map(([group, items]) => (
        <section key={group}>
          <h3
            style={{
              fontFamily: "var(--mem-font-mono)",
              fontSize: "10px",
              fontWeight: 600,
              letterSpacing: "0.05em",
              textTransform: "uppercase",
              color: "var(--mem-text-tertiary)",
              marginBottom: 16,
            }}
          >
            {t(`activity.groups.${group}`)}
          </h3>

          <div className="flex flex-col" style={{ gap: 28 }}>
            {items.map(([item, ...more], i) => (
              <Fragment key={item.id}>
              <ActivityEntry
                item={item}
                index={i}
                privateActivity={privateActivity}
                connectedAgents={connectedAgents}
                onNavigateMemory={onNavigateMemory}
                onOpenPage={onOpenPage}
                onOpenSkill={onOpenSkill}
                onOpenRules={onOpenRules}
                heldSkillNames={heldSkills.map((skill) => skill.name)}
                onSeeChange={item.action === "own_edit" ? () => {
                  const change = ownEdits[-item.id - 1];
                  // Fresh history: a cached one may miss a newer change and offer to put back the wrong text.
                  queryClient.removeQueries({ queryKey: ["page-revisions-text", change.page_id] });
                  setOpenChange(change);
                } : undefined}
              />
              {more.length > 0 && <details><summary>{t("activityStatus.andMore", { count: more.length })}</summary>
                {more.map((extra) => <ActivityEntry key={extra.id} item={extra} index={0} privateActivity
                  connectedAgents={connectedAgents} onNavigateMemory={onNavigateMemory} onOpenPage={onOpenPage}
                  onOpenSkill={onOpenSkill} onOpenRules={onOpenRules} heldSkillNames={heldSkills.map((skill) => skill.name)} />)}
              </details>}
              </Fragment>
            ))}
          </div>
        </section>
      ))}
      </div>
    );
  };

  const feed = (
    <div className="flex flex-col">
      {/* Toolbar — right-aligned dropdowns, same pattern as MemoryStream. */}
      {showToolbar && (
        <div
          style={{
            display: "flex",
            justifyContent: "flex-end",
            alignItems: "center",
            gap: 8,
            marginBottom: 20,
          }}
        >
          {hasActionFilter && (
            <FilterSelect
              label={t("activity.filters.action")}
              items={actions}
              selected={actionFilter}
              renderLabel={(label) => label}
              onSelect={setActionFilter}
            />
          )}
          {hasAgentFilter && (
            <FilterSelect
              label={t(privateActivity ? "activityStatus.who" : "activity.filters.agent")}
              allLabel={privateActivity ? t("activityStatus.all") : undefined}
              items={whoOptions}
              selected={agentFilter}
              renderLabel={(id) => privateActivity ? whoLabel(id) : resolveAgentActionName(id, connectedAgents)}
              onSelect={setAgentFilter}
            />
          )}
        </div>
      )}
      {grouped.length === 0 && emptyReason ? (
        <div
          className="px-4 py-8 text-center rounded-lg flex flex-col items-center gap-3"
          style={{
            fontFamily: "var(--mem-font-body)",
            fontSize: "13px",
            color: "var(--mem-text-tertiary)",
            border: "1px solid var(--mem-border)",
          }}
        >
          <span>{emptyReason}</span>
          <button
            onClick={() => {
              setActionFilter(null);
              setAgentFilter(null);
            }}
            style={{
              fontFamily: "var(--mem-font-body)",
              fontSize: "12px",
              fontWeight: 500,
              color: "var(--mem-accent-indigo)",
              background: "transparent",
              border: "1px solid var(--mem-accent-indigo)",
              borderRadius: "var(--mem-r-6)",
              padding: "5px 12px",
              cursor: "pointer",
            }}
          >
            {t("activity.filters.clear")}
          </button>
        </div>
      ) : null}
      {privateActivity ? (
        <div className="flex flex-col gap-8">
          {lastVisit !== null && foldedActivities.some((item) => item.timestamp * 1000 > lastVisit) ? <section>
            <h2 className="mem-activity-section-title">{t("activityStatus.sinceVisit")}</h2>
            {renderGroups(groupActivities(foldedActivities.filter((item) => item.timestamp * 1000 > lastVisit)))}
          </section> : null}
          {foldedActivities.some((item) => lastVisit === null || item.timestamp * 1000 <= lastVisit) ? <section>
            <h2 className="mem-activity-section-title">{t("activityStatus.earlier")}</h2>
            {renderGroups(groupActivities(foldedActivities.filter((item) => lastVisit === null || item.timestamp * 1000 <= lastVisit)))}
          </section> : null}
        </div>
      ) : renderGroups(grouped)}
    </div>
  );

  if (privateActivity) return (
    <div className="mem-activity-page mem-activity-private flex flex-col">
      {pageHeader}
      {eventsError}
      {activityQuery.isLoading && activityQuery.data === undefined && activities.length === 0 ? <p role="status">{t("activityStatus.eventsLoading")}</p>
        : activities.length === 0 ? (activityQuery.isError ? null : <p className="mem-activity-empty-history">{t("activity.empty.noActivity")}</p>) : feed}
      {openChange && <ChangeDialog change={openChange} space="activity-own-edits" exact onClose={() => setOpenChange(null)} />}
      <details className="mem-activity-background-details"><summary>{t("activityStatus.background")}</summary>{background}</details>
      <p className="mem-activity-limit">{t("activityStatus.recentLimit")}</p>
    </div>
  );

  return (
    <div className="mem-activity-page flex flex-col">
      {pageHeader}
      {background}
        {recentTitle}
      {eventsError}
      {feed}
    </div>
  );
}

function ActivityEntry({
  item,
  index,
  connectedAgents,
  onNavigateMemory,
  onOpenPage,
  onOpenSkill,
  onOpenRules,
  heldSkillNames,
  onSeeChange,
  privateActivity = false,
}: {
  item: AgentActivityItem;
  index: number;
  connectedAgents: import("../../lib/tauri").AgentConnection[];
  onNavigateMemory: (sourceId: string) => void;
  onOpenPage?: (id: string) => void;
  onOpenSkill?: (name: string) => void;
  onOpenRules?: () => void;
  heldSkillNames: string[];
  onSeeChange?: () => void;
  privateActivity?: boolean;
}) {
  const { t, i18n } = useTranslation();
  const color = accentColor(item.action);
  const isPageEvent = ["page_create", "page_grow", "page_update", "own_edit"].includes(item.action);
  const pageTarget = item.opens?.find((target) => target.kind === "page");
  const pageTitle = isPageEvent ? (pageTarget?.title ?? extractPageTitle(item.detail)) : null;
  const detail = jsonRecord(item.detail);
  const sentencePageTarget = isPageEvent ? undefined : pageTarget;
  const skillName = item.action === "held_skill_read" ? stringField(detail, "skill_name") : null;
  const heldSkillIsAvailable = !!skillName && heldSkillNames.includes(skillName);
  const memoryOpens = item.opens?.filter((target) => target.kind === "memory") ?? [];
  const memoryEntries: { title: string; id?: string }[] = [
    ...memoryOpens,
    ...item.memory_titles
      .filter((title) => !memoryOpens.some((target) => target.title === title))
      .map((title) => ({ title })),
  ];
  const openRead = item.action === "personal_rules_read"
    ? onOpenRules
    : item.action === "held_skill_read" && heldSkillIsAvailable && onOpenSkill
      ? () => onOpenSkill(skillName!)
      : sentencePageTarget && onOpenPage
        ? () => onOpenPage(sentencePageTarget.id)
        : undefined;
  const PageTag = pageTarget && onOpenPage ? "button" : "span";
  // No tool name: the bare `wenlan` command, a hook or a script alike; the
  // daemon cannot tell them apart.
  const agentDisplay = privateActivity && item.agent_name === "person" ? t("activityStatus.you")
    : privateActivity && isAppActor(item.agent_name) ? t("activityStatus.wenlanApp")
    : privateActivity && unnamedActors.has(item.agent_name) ? t("activity.unnamedTool")
    : item.agent_name === "unknown"
    ? t("activity.unnamedTool")
    : privateActivity ? resolveAgentActionName(toolFamilyOf({ name: item.agent_name, agent_type: connectedAgents.find((agent) => agent.name === item.agent_name)?.agent_type ?? "" }), connectedAgents) : resolveAgentDisplayName(item.agent_name, connectedAgents);

  return (
    <div
      className="flex gap-3"
      style={{
        animation: `mem-fade-up 0.3s ease-out ${index * 0.03}s both`,
      }}
    >
      {/* Colored dot */}
      <div className="flex flex-col items-center pt-1.5">
        <span
          className="w-2 h-2 rounded-full shrink-0"
          style={{ backgroundColor: color }}
        />
      </div>

      {/* Content */}
      <div className="flex flex-col gap-1 min-w-0 flex-1">
        {/* Action label (prominent) + timestamp.
            Action is the primary axis — this is what the user cares about. */}
        <div className="flex items-baseline gap-2">
          <span
            style={{
              fontFamily: "var(--mem-font-mono)",
              fontSize: "10px",
              fontWeight: 600,
              letterSpacing: "0.05em",
              textTransform: "uppercase",
              color: color,
            }}
          >
            {actionLabel(item.action, t)}
          </span>
          <span
            style={{
              fontFamily: "var(--mem-font-mono)",
              fontSize: "10px",
              color: "var(--mem-text-tertiary)",
              marginLeft: "auto",
              whiteSpace: "nowrap",
            }}
          >
            {relativeTime(item.timestamp, t, i18n.language)}
          </span>
        </div>

        {/* Action phrase — the sentence the user reads first. */}
        {openRead ? <button
          type="button"
          className="mem-activity-open-text"
          onClick={openRead}
          style={{
            fontFamily: "var(--mem-font-body)",
            fontSize: "14px",
            fontWeight: 500,
            color: "var(--mem-text)",
            lineHeight: 1.4,
          }}
        >
          {sentenceCaseForLocale(naturalLanguage(item, t, i18n.language), i18n.language)}
        </button> : <span
          style={{
            fontFamily: "var(--mem-font-body)",
            fontSize: "14px",
            fontWeight: 500,
            color: "var(--mem-text)",
            lineHeight: 1.4,
          }}
        >
          {sentenceCaseForLocale(naturalLanguage(item, t, i18n.language), i18n.language)}
        </span>}

        {/* Agent attribution — secondary. Shows the friendly display name
            (e.g. "Claude Code") while the filter still matches the canonical
            technical ID (e.g. "claude-code"). */}
        <span
          style={{
            fontFamily: "var(--mem-font-mono)",
            fontSize: "11px",
            color: "var(--mem-text-tertiary)",
          }}
        >
          {t("activity.byAgent", { agent: agentDisplay })}
        </span>

        {onSeeChange && <button type="button" className="mem-activity-open-text" onClick={onSeeChange}>
          {t("activity.seeWhatChanged")}
        </button>}

        {/* Search query */}
        {item.action === "search" && item.query && (
          <span
            style={{
              fontFamily: "var(--mem-font-body)",
              fontSize: "12px",
              fontStyle: "italic",
              color: "var(--mem-text-tertiary)",
            }}
          >
            &ldquo;{item.query}&rdquo;
          </span>
        )}

        {/* Page tag — highlighted, distinct from memory pills.
            Page events carry their title in `detail` (pages don't live
            in the `memories` table so the title lookup can't resolve them).
            We render a pill with the page accent border and a subtle
            distilled-bg so it's unmistakable amongst the grey memory pills. */}
        {pageTitle && (
          <div className="flex flex-wrap gap-1.5" style={{ marginTop: 4 }}>
            <PageTag
              className="inline-flex items-center gap-2 rounded-full"
              {...(pageTarget && onOpenPage ? { type: "button", onClick: () => onOpenPage(pageTarget.id) } : {})}
              style={{
                padding: "5px 12px 5px 10px",
                backgroundColor: "var(--mem-distilled-bg)",
                border: "1px solid var(--mem-accent-page)",
                boxShadow: "0 0 12px var(--mem-shimmer-color)",
                ...(pageTarget && onOpenPage ? { cursor: "pointer" } : {}),
              }}
            >
              <span
                className="w-1.5 h-1.5 rounded-full shrink-0"
                style={{ backgroundColor: "var(--mem-accent-page)" }}
              />
              <span
                style={{
                  fontFamily: "var(--mem-font-mono)",
                  fontSize: "9px",
                  fontWeight: 600,
                  letterSpacing: "0.08em",
                  textTransform: "uppercase",
                  color: "var(--mem-accent-page)",
                }}
              >
                {t("activity.pageTag")}
              </span>
              <span
                style={{
                  fontFamily: "var(--mem-font-body)",
                  fontSize: "12px",
                  fontWeight: 500,
                  color: "var(--mem-text)",
                }}
              >
                {truncate(displayTitle(pageTitle), 48)}
              </span>
            </PageTag>
          </div>
        )}

        {/* Memory title pills — the source memories that drove the action.
            For page events these are the seed memories. */}
        {memoryEntries.length > 0 && (
          <div className="flex flex-wrap gap-1.5" style={{ marginTop: 2 }}>
            {memoryEntries.map(({ title, id: memId }, ti) => {
              const MemoryTitle = memId ? "button" : "span";
              return (
                <MemoryTitle
                  key={ti}
                  {...(memId ? { type: "button", onClick: () => onNavigateMemory(memId) } : {})}
                  className={memId ? "rounded-full px-2.5 py-0.5 transition-colors duration-150 cursor-pointer" : "rounded-full px-2.5 py-0.5"}
                  style={{
                    fontFamily: "var(--mem-font-body)",
                    fontSize: "11px",
                    color: "var(--mem-text-secondary)",
                    backgroundColor: "var(--mem-surface)",
                    border: "1px solid var(--mem-border)",
                  }}
                  onMouseEnter={(e) => {
                    if (memId) {
                      (e.target as HTMLElement).style.borderColor = color;
                      (e.target as HTMLElement).style.color = "var(--mem-text)";
                    }
                  }}
                  onMouseLeave={(e) => {
                    (e.target as HTMLElement).style.borderColor = "var(--mem-border)";
                    (e.target as HTMLElement).style.color = "var(--mem-text-secondary)";
                  }}
                >
                  {truncate(displayTitle(title), 50)}
                </MemoryTitle>
              );
            })}
          </div>
        )}

        {/* Detail text for non-page actions that carry their subject in
            `detail` (rather than via memory_titles lookup).
            - refine: legacy refine detail
            - forget: memory row deleted, title preserved in detail
            Page events get the highlighted page tag above instead. */}
        {(item.action === "refine" || item.action === "forget") &&
          item.detail && (
            <span
              style={{
                fontFamily: "var(--mem-font-body)",
                fontSize: "11px",
                color: "var(--mem-text-tertiary)",
              }}
            >
              {item.detail}
            </span>
          )}
      </div>
    </div>
  );
}
