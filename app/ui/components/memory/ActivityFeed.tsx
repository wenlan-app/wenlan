// SPDX-License-Identifier: AGPL-3.0-only
import { lazy, Suspense, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { ArrowRight, NotePencil, ShieldCheck } from "@phosphor-icons/react";
import type { TFunction } from "i18next";
import {
  deleteSpace,
  listSpaces,
  listHeldSkills,
  listAgentActivity,
  listAgents,
  listRecentVersionChanges,
  getPageRevisions,
  type AgentActivityItem,
  type PageHistoryItem,
  type PageVersionChange,
  type SharedStatus,
} from "../../lib/tauri";
import { isThePerson, isUnnamedAgent, resolveAgentActionName, resolveAgentDisplayName, SESSION_ID_TAIL, teammateKey, teammateLabel, toolFamilyOf } from "../../lib/agents";
import { activityVisitStart, forgetActivitySeenAbove, isNewSave, markPageShown, markSavesShown, moveActivityVisit, pageLastShown, READS_SEEN } from "../../lib/lastLooked";
import { relativeTime } from "../../lib/relativeTime";
import { displayTitle } from "../../lib/displayTitle";
import ActivityNow, { useActivityLine } from "./activity/ActivityNow";
import ActivityDiscoveries from "./activity/ActivityDiscoveries";
import ActivitySetAside from "./activity/ActivitySetAside";
import "./activity/activityVisual.css";
import "./activity/KnowledgeCheck.css";
import { Select } from "./settings/primitives";
import { HELD_SKILLS_KEY } from "./skills/FindSkillsView";
import { HistoryChangeDialog } from "./page/HistoryChangeDialog";
import { resolveWriter } from "./sharing/writer";
import { useScope } from "./team/scope";
import { shownJoinedTeamPages, shownTeamsDown, teamName, useJoinedTeamLibrary, type ShownTeamPage } from "./team/joinedLibrary";

const KnowledgeCheck = lazy(() => import("./activity/KnowledgeCheck"));

interface ActivityFeedProps {
  onNavigateMemory: (sourceId: string) => void;
  onOpenReview?: (reviewId?: string) => void;
  onOpenPage?: (id: string) => void;
  /** Opens the team's copy of a page published to it. */
  onOpenTeamPage?: (teamId: string, pageId: string) => void;
  onOpenSkill?: (name: string) => void;
  onOpenRules?: () => void;
  /** Navigates to Settings, Intelligence from the Now section's models line. */
  onOpenIntelligence?: () => void;
  /** What home held, where there is no home (UX-HOME-8). */
  lead?: ReactNode;
  /** The person's own side under the new sidebar: new and earlier, and who did each. */
  privateActivity?: boolean;
  /** A team's side: only events in these Spaces. Undefined lists the whole library. */
  spaces?: readonly string[];
  /** A team's side whose team failed to load: the list's load error, with this as its retry. */
  spacesRetry?: () => void;
  /** A team's side whose team is still loading: the list's loading state. */
  spacesLoading?: boolean;
  /** The shown team's own shares: on its side the list goes by person, named
   *  only from this team's member list. */
  teamShares?: readonly SharedStatus[];
  /** Reached by a link that promises the background work: its fold opens. A new object is a new arrival. */
  openBackground?: true | object;
  /** Reached by the sidebar's Activity row: the person's own side starts a new visit. */
  newVisit?: true;
}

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

/** A page published to the team: read from the team's library, not logged here. */
const TEAM_PUBLISH = "team_publish";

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
    case TEAM_PUBLISH:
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
      // memory_titles is empty here; `detail` names the memory, unless it was
      // deleted for good (see handle_delete_memory).
      return t("activity.natural.forget");
    case "page_grow":
      // Page title carried in `detail` (pages aren't in the memories table,
      // so the title lookup in list_agent_activity won't find them).
      return t("activity.natural.pageGrow");
    case "page_update":
      return t("activity.natural.pageUpdate");
    case "page_revision_card":
      return pageTitle
        ? t("activity.natural.pageRevisionCard", { title: truncate(displayTitle(pageTitle), 40) })
        : t("activity.natural.pageRevisionCardUntitled");
    case "page_revision_replaced":
      return t("activity.natural.pageRevisionReplaced");
    case "page_create":
      return count > 0
        ? t("activity.natural.pageCreateWithMemories", { count })
        : t("activity.natural.pageCreate");
    case TEAM_PUBLISH:
      return item.detail ? t("activity.natural.teamPublishSpace", { space: item.detail }) : t("activity.natural.teamPublish");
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
    case "space_made":
      return t("activity.natural.spaceMade", { space: truncate(stringField(detail, "space") ?? "", 40) });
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
    case "page_update":
      return t("activity.actions.pageUpdate");
    case "page_revision_card":
    case "page_revision_replaced":
      return t("activity.actions.waitingChange");
    case TEAM_PUBLISH:
      return t("activity.actions.teamPublish");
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
    case "space_made":
      return t("activity.actions.spaceMade");
    case "skill_reported":
      return t("activity.actions.skillReported");
    default:
      // An action kind this build does not know is never shown as its key.
      return t("activity.actions.other");
  }
}

function groupActivities<T extends AgentActivityItem>(items: T[]): [TimeGroup, T[]][] {
  const groups = new Map<TimeGroup, T[]>();
  const order: TimeGroup[] = ["today", "yesterday", "thisWeek", "older"];

  for (const item of items) {
    const group = getTimeGroup(item.timestamp);
    if (!groups.has(group)) groups.set(group, []);
    groups.get(group)!.push(item);
  }

  return order.filter((g) => groups.has(g)).map((g) => [g, groups.get(g)!]);
}

// What a tool only read. The person's side lists the rest, and these behind Action.
const readActions = new Set(["search", "read", "page_read", "skill_read", "personal_rules_read", "held_skill_read"]);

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

function foldReadEvents<T extends AgentActivityItem>(
  items: T[],
  sameTool: (a: string, b: string) => boolean,
): T[] {
  const folded: T[] = [];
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

// The filter values for your own rows and the app's: no stored tool name has a space.
const YOU = "the person";
const APP = "the app";
// `wenlan-cli` is a tool at the terminal, not the app, as `wenlan activity` names it.
const isTerminal = (name: string) => name.replace(SESSION_ID_TAIL, "") === "wenlan-cli";
// The app and its workers, by the same family rule the filter folds names with.
const isAppActor = (name: string) => !isTerminal(name) && toolFamilyOf({ name, agent_type: "" }) === "wenlan";
// A writer private Activity cannot place: no tool name, or "person:<id>", which is not you.
const isUnplaced = (name: string) =>
  isUnnamedAgent(name) || (!isThePerson(name) && isThePerson(name.replace(SESSION_ID_TAIL, "")));

// The name a row shows after "by"; private Activity's Who filter offers the same.
/** The one Who entry every member's tool through the team goes under: the
 *  teammates' AI entry, so `shared_ai:amy` and `codex@team-amy` share it. */
const MEMBER_TOOLS = teammateKey("shared_ai:")!;

/** A tool through the team, stored as `codex@team-zed`: "own" with the bare
 *  tool for yours, "member" for anyone else's, null for no team ending. */
function teamTool(name: string, ownTeamIds: readonly string[] | null): { own: string } | "member" | null {
  const team = /@team-([a-z0-9-]+)$/.exec(name);
  if (!team || !ownTeamIds) return null;
  const canonical = (id: string) => id.toLowerCase().replace(/[\s_.-]+/g, "-").replace(/^-|-$/g, "");
  return ownTeamIds.some((id) => canonical(id) === team[1]) ? { own: name.slice(0, team.index) } : "member";
}

/** Yours reads as the tool, a member's as "a teammate's AI tool", never by its stored name. */
function teamToolText(
  name: string,
  ownTeamIds: readonly string[] | null,
  connectedAgents: import("../../lib/tauri").AgentConnection[],
  t: TFunction,
): string | null {
  const tool = teamTool(name, ownTeamIds);
  return tool === null ? null : tool === "member" ? t("activity.teammateAi") : resolveAgentDisplayName(tool.own, connectedAgents);
}

function writerText(
  name: string,
  connectedAgents: import("../../lib/tauri").AgentConnection[],
  privateActivity: boolean,
  t: TFunction,
  ownTeamIds: readonly string[] | null = null,
): string {
  // No tool name: the bare `wenlan` command, a hook or a script alike; the
  // daemon cannot tell them apart.
  return isThePerson(name)
    ? t("activity.you")
    : isUnnamedAgent(name) || (privateActivity && isUnplaced(name))
    ? t("activity.unnamedTool")
    : privateActivity && isAppActor(name)
    ? t("team.changes.wenlan")
    : teamToolText(name, ownTeamIds, connectedAgents, t) ?? resolveAgentDisplayName(name, connectedAgents);
}

// ── Your own saves ────────────────────────────────────────────────────
// The person's side takes them from the list of stored versions, one each, so
// a later AI edit of a page does not hide the save before it.

type ActivityRow = AgentActivityItem & { save?: PageVersionChange; published?: ShownTeamPage };

type PersonCard = { key: string; name: string | null };
type TeamContext = { shares: readonly SharedStatus[]; memberId?: string; connectedTools: Parameters<typeof resolveWriter>[1]["connectedTools"]; t: Parameters<typeof resolveWriter>[1]["t"] };

/** Whose card an event goes in on a team's side, as page history reads its
 *  writer: a member this team's list names gets their card, any other member
 *  shares "a teammate", you and your own tools are "you". Null for Wenlan and
 *  writers with no name. */
function personCard({ agent_name: name, published }: ActivityRow, context: TeamContext): PersonCard | null {
  // The team's own library names who published.
  if (published && !isThePerson(name)) {
    const by = published.page.published_by;
    return by?.name.trim() ? { key: `person:${by.id}`, name: by.name.trim() } : { key: "teammate", name: null };
  }
  // A member's change is stored as page history stores it (`shared_person:<id>`), so it is read the same way.
  const writer = resolveWriter(teammateKey(name) ? { edited_by: name } : { agent_name: name }, context);
  const member = writer.kind === "teammate" ? writer.id
    : writer.kind === "tool" && writer.id?.startsWith("shared_ai:") ? writer.id.slice("shared_ai:".length) : null;
  if (member !== null && member !== context.memberId) {
    const listed = context.shares.flatMap((share) => share.members ?? []).find((m) => m.id === member);
    return listed ? { key: `person:${member}`, name: listed.name } : { key: "teammate", name: null };
  }
  // A tool with a team ending is some member's, even one this list does not name
  // or one this computer has listed as a connected tool: never yours.
  if (member === null && /@team-[a-z0-9-]+$/.test(name)) return { key: "teammate", name: null };
  return writer.kind === "you" || writer.kind === "tool" ? { key: "you", name: null } : null;
}

/** One card per person, in the order each first appears (the list is newest first). */
function byPerson(items: readonly ActivityRow[], context: TeamContext) {
  const cards = new Map<string, { card: PersonCard | null; items: ActivityRow[] }>();
  for (const item of items) {
    const card = personCard(item, context);
    const key = card?.key ?? "other";
    const entry = cards.get(key) ?? { card, items: [] };
    entry.items.push(item);
    cards.set(key, entry);
  }
  return [...cards.values()];
}

/** A page published to the team, as a row: its writer stored as a member's is,
 *  and as you for your own (`memberId`, or the owner of a team you own). */
function publishedRow(published: ShownTeamPage, owned: boolean, memberId: string | undefined): ActivityRow {
  const { page, space } = published;
  const by = page.published_by;
  return {
    id: 0,
    timestamp: Math.floor((Date.parse(page.published_at ?? "") || 0) / 1000),
    agent_name: by && ((owned && by.owner) || by.id === memberId) ? "person" : `shared_person:${by?.id ?? ""}`,
    action: TEAM_PUBLISH,
    memory_ids: null,
    query: null,
    detail: space,
    memory_titles: [],
    opens: [{ kind: "page", id: page.id, title: page.title }],
    published,
  };
}

const saveId = (save: PageVersionChange) => `${save.page_id}:${save.version}`;

function saveRow(save: PageVersionChange): ActivityRow {
  return {
    id: 0,
    timestamp: save.at,
    agent_name: "person",
    // Publishing a draft is how the page comes to be, whatever its version.
    action: save.version === 1 || save.edited_by === "publish" ? "page_create" : "page_update",
    memory_ids: null,
    query: null,
    detail: null,
    memory_titles: [],
    opens: [{ kind: "page", id: save.page_id, title: save.title }],
    save,
  };
}

// An event that may stand for this save: your change to that page within a
// minute of it. Another writer's event, or one with no name, keeps its row.
// Growth is Wenlan's writing, never your save, so it keeps its row.
const isSameSave = (item: AgentActivityItem, save: PageVersionChange) =>
  ["page_create", "page_update"].includes(item.action)
  && isThePerson(item.agent_name)
  && Math.abs(item.timestamp - save.at) <= 60
  && !!item.opens?.some((open) => open.kind === "page" && open.id === save.page_id);

// Creating a page in the app logs an event with no writer name beside the first
// version, stored as `person_create`. A page is created once, so no time window.
// The save it stands for, if any.
const namelessCreateSave = (item: AgentActivityItem, saves: PageVersionChange[]) =>
  item.action === "page_create" && isUnnamedAgent(item.agent_name)
    ? saves.find((save) => save.version === 1 && save.edited_by === "person_create"
      && !!item.opens?.some((open) => open.kind === "page" && open.id === save.page_id))
    : undefined;

// The events the save rows stand for, each with its save: those creates, and at
// most one more a save, the closest in time. Events carry no version to match by;
// the version's row is the one kept. A run of saves is one row, so it also stands
// for your edits of its page from a minute before its first save to its last.
function savedEvents(events: AgentActivityItem[], saves: PageVersionChange[]): Map<AgentActivityItem, PageVersionChange> {
  const taken = new Map<AgentActivityItem, PageVersionChange>();
  for (const item of events) {
    const first = namelessCreateSave(item, saves);
    if (first) taken.set(item, first);
  }
  for (const save of saves) {
    const apart = (item: AgentActivityItem) => Math.abs(item.timestamp - save.at);
    const [closest] = events
      .filter((item) => !taken.has(item) && isSameSave(item, save))
      .sort((a, b) => apart(a) - apart(b));
    if (closest) taken.set(closest, save);
    if (save.first_at === undefined) continue;
    for (const item of events) {
      if (!taken.has(item) && isSameSave({ ...item, timestamp: save.at }, save)
        && item.timestamp >= save.first_at - 60 && item.timestamp <= save.at + 60) taken.set(item, save);
    }
  }
  return taken;
}

// The change "See what changed" opens: one version of one page.
type SeenChange = { pageId: string; item: PageHistoryItem; pageTitle?: string };

const changedPage = (item: AgentActivityItem) => item.action === "page_update" || item.action === "page_grow"
  ? item.opens?.find((target) => target.kind === "page")?.id
  : undefined;

// An event carries no version. Its change is the one edit by its writer logged
// in the minute up to it, past version 1. A match is one to one: not with two, or
// another row that could be after it. Growth names no writer: any two could.
function changeOfEvent(history: readonly PageHistoryItem[], event: AgentActivityItem, feed: AgentActivityItem[]) {
  // As the daemon spells a writer in Activity (canonicalize_agent_id).
  const spelled = (name: string) => name.trim().toLowerCase().replace(/[ _.-]+/g, "-").replace(/^-|-$/g, "");
  const found = history.filter((entry) =>
    entry.kind === "ai_edit"
    && (event.action === "page_grow"
      ? entry.edited_by === "page_growth"
      // A name that places no tool is no match, even for itself.
      : !isUnplaced(event.agent_name) && spelled(entry.agent ?? "") === event.agent_name)
    && (entry.version ?? 0) > 1
    && entry.at <= event.timestamp && event.timestamp - entry.at <= 60);
  return found.length === 1 && !feed.some((other) => other.id !== event.id && changedPage(other) === changedPage(event)
    && (other.agent_name === event.agent_name || (other.action === "page_grow" && event.action === "page_grow"))
    && Math.abs(other.timestamp - event.timestamp) <= 60) ? found[0] : undefined;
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
}: {
  label: string;
  items: string[];
  selected: string | null;
  renderLabel?: (item: string) => string;
  onSelect: (value: string | null) => void;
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
        <option value="">{label}</option>
        {items.map((a) => (
          <option key={a} value={a}>
            {display(a)}
          </option>
        ))}
      </Select>
    </div>
  );
}

/** How many events the list asks for; when it is full, the end says so. */
const NEWEST_EVENTS = 100;

export default function ActivityFeed({
  onNavigateMemory,
  onOpenReview,
  onOpenPage,
  onOpenTeamPage,
  onOpenSkill,
  onOpenRules,
  onOpenIntelligence,
  lead,
  privateActivity = false,
  spaces,
  spacesRetry,
  spacesLoading,
  teamShares,
  openBackground,
  newVisit,
}: ActivityFeedProps) {
  const { t, i18n } = useTranslation();
  const [knowledgeOpen, setKnowledgeOpen] = useState(false);
  // The fold that holds steeping opens by itself only for a link that promises
  // it. Otherwise it is as the person leaves it, until they leave Activity.
  const steeping = useActivityLine();
  const [foldOpen, setFoldOpen] = useState<boolean>(!!openBackground);
  useEffect(() => {
    if (!openBackground) return;
    setFoldOpen(true);
    // Knowledge check stands where the fold is.
    setKnowledgeOpen(false);
  }, [openBackground]);
  // Events after the visit's start are new. Ids only grow. An object, so a new
  // visit that starts at the same event still renders: save rows ask again.
  // Reads have a start of their own: neither counts the other as seen.
  const [visit, setVisit] = useState(() => ({ start: activityVisitStart(), reads: activityVisitStart(true) }));
  // The row's new visit starts once, as soon as this is known to be the
  // person's side, and before what is shown counts as seen.
  const visitAsked = useRef(newVisit);
  useLayoutEffect(() => {
    if (!visitAsked.current || !privateActivity) return;
    visitAsked.current = undefined;
    setVisit({ start: moveActivityVisit(), reads: activityVisitStart(true) });
  }, [privateActivity]);
  const [agentFilter, setAgentFilter] = useState<string | null>(null);
  const [actionFilter, setActionFilter] = useState<string | null>(null);
  const readsLabel = t("activity.filters.reads");
  // The person's side lists changes; Action's read entry lists what tools read.
  const readView = privateActivity && actionFilter === readsLabel;
  // Above the seen mark, or with no mark: another tab saw the library reset.
  const changesStart = visit.start !== undefined && visit.start <= (pageLastShown("private", "activity-id") ?? -1) ? visit.start : undefined;
  const visitStart = readView ? visit.reads : changesStart;
  // Asks for a list of changes or of everything, and tells from it whether the
  // seen mark is another library's: ids only grow. The mark is read before
  // asking, since another tab may move it while the list is on its way.
  const listChecked = async (only?: "changes") => {
    const seen = pageLastShown("private", "activity-id") ?? 0;
    const items = await listAgentActivity(NEWEST_EVENTS, undefined, undefined, only, spaces);
    // Only the person's side: a team's list holds part of the ids.
    if (privateActivity && items.length > 0 && forgetActivitySeenAbove(Math.max(...items.map((item) => item.id)), seen)) {
      setVisit((current) => ({ ...current, start: undefined }));
    }
    return items;
  };
  // Changes alone, so newer reads cannot push one past the newest 100.
  const changesQuery = useQuery({
    queryKey: ["agentActivity", "changes", spaces ?? null],
    queryFn: () => listChecked("changes"),
    enabled: privateActivity,
    refetchInterval: 15000,
    staleTime: 30000,
  });
  // Reads alone, for Action's Read entry: the newest 100 of them.
  const readsQuery = useQuery({
    queryKey: ["agentActivity", "reads", spaces ?? null],
    queryFn: () => listAgentActivity(NEWEST_EVENTS, undefined, undefined, "reads", spaces),
    enabled: privateActivity,
    refetchInterval: 15000,
    staleTime: 30000,
  });
  // Every event: a team's side, and the person's while changes alone fail.
  const activityQuery = useQuery({
    queryKey: ["agentActivity", "all", spaces ?? null],
    queryFn: () => listChecked(),
    enabled: !privateActivity || changesQuery.isError,
    refetchInterval: 15000,
    staleTime: 30000,
  });
  const listQuery = !privateActivity ? activityQuery : readView ? readsQuery : changesQuery;
  const savesQuery = useQuery({
    queryKey: ["recentPageVersions"],
    queryFn: () => listRecentVersionChanges(NEWEST_EVENTS),
    enabled: privateActivity,
    refetchInterval: 15000,
    staleTime: 30000,
    // A save or an archive made since the last visit shows on return.
    refetchOnMount: "always",
  });
  const saves = privateActivity ? savesQuery.data ?? [] : [];
  // Changes alone could not be read: the full list, less its reads, stands in.
  const events = (!privateActivity ? activityQuery.data
    : changesQuery.isError && activityQuery.data ? activityQuery.data.filter((item) => !readActions.has(item.action))
    : changesQuery.data) ?? [];
  // Filtered here too, in case a daemon does not know `reads_only` yet.
  const reads = privateActivity ? (readsQuery.data ?? []).filter((item) => readActions.has(item.action)) : [];
  const stoodFor = savedEvents(events, saves);
  // Pages published to the team live in its library and log no event here.
  const { team: scopeTeam } = useScope();
  const side = spaces && !privateActivity ? scopeTeam : null;
  const library = useJoinedTeamLibrary({ enabled: side !== null, refetchInterval: 60_000 });
  const libraryFailed = side !== null && library.isError && library.data === undefined;
  const published = shownJoinedTeamPages(library.data, side).filter(({ page }) => page.published_at)
    .map((page) => publishedRow(page, !!side?.owner, teamShares?.[0]?.member_id));
  const sideRows: ActivityRow[] = published.length === 0 ? events
    : [...events, ...published].sort((a, b) => b.timestamp - a.timestamp).slice(0, NEWEST_EVENTS);
  const changeRows: ActivityRow[] = !privateActivity ? sideRows : [
    ...events.filter((item) => !stoodFor.has(item)),
    ...saves.map(saveRow),
  ].sort((a, b) => b.timestamp - a.timestamp).slice(0, NEWEST_EVENTS);
  const activities: ActivityRow[] = readView ? reads : changeRows;
  const [change, setChange] = useState<SeenChange | null>(null);
  // What this visit puts on screen counts as seen: the newest change shown, or
  // with Action's read entry the newest read, each in its own record. What is
  // not shown, or hidden by a filter, stays new next time. A visit that showed
  // nothing is recorded too (0).
  const unfiltered = privateActivity && !knowledgeOpen && !agentFilter;
  // The list is up once its events are read, or could not be; for changes on
  // the person's side, once this visit's read of the saves has answered or failed too.
  const listPending = (listQuery.isLoading && listQuery.data === undefined)
    || (privateActivity && !readView && !savesQuery.isFetchedAfterMount);
  // Only the events on screen, your own saves can push older ones off the list;
  // an event a save on screen stands for was shown as that save.
  const savesShown = new Set(changeRows.flatMap((row) => (row.save ? [row.save] : [])));
  const shown = unfiltered && !actionFilter && !listPending && changesQuery.data
    ? [...changeRows.filter((row) => !row.save), ...[...stoodFor].flatMap(([event, save]) => (savesShown.has(save) ? [event] : []))]
    : undefined;
  const newestShownId = shown && Math.max(0, ...shown.map((item) => item.id));
  useEffect(() => {
    if (newestShownId !== undefined) markPageShown("private", "activity-id", newestShownId);
  // Each read marks again: a reset forgets the mark without changing what is newest here.
  }, [newestShownId, changesQuery.dataUpdatedAt, activityQuery.dataUpdatedAt]);
  const readsShown = unfiltered && readView && !listPending && readsQuery.data ? reads : undefined;
  const newestReadId = readsShown && Math.max(0, ...readsShown.map((item) => item.id));
  useEffect(() => {
    if (newestReadId !== undefined) markPageShown("private", READS_SEEN, newestReadId);
  }, [newestReadId]);
  const hasHeldSkillReads = activities.some((item) => item.action === "held_skill_read");
  const { data: heldSkills = [] } = useQuery({
    queryKey: HELD_SKILLS_KEY,
    queryFn: listHeldSkills,
    enabled: hasHeldSkillReads,
    retry: false,
  });

  // Connected Agents — used to resolve friendly display names. User overrides
  // here always beat the built-in KNOWN_CLIENTS registry.
  // Only a team's side reads team endings; null leaves every other side as it was.
  const ownTeamIds = spaces && !privateActivity ? (teamShares ?? []).map((share) => share.member_id).filter(Boolean) : null;
  const { data: connectedAgents = [] } = useQuery({
    queryKey: ["agents"],
    queryFn: listAgents,
    staleTime: 60000,
  });

  // Derive unique agent + action lists from what's actually in the feed —
  // ordered by activity count (descending) so the most-active pills sit leftmost.
  // Diagnostic fallback names written by the daemon when no real agent could
  // be resolved. They're not user-facing agents — hide them from the filter.
  // See `extract_agent_name` in `crates/origin-server/src/memory_routes.rs`.
  // `person` and the like mark the person's own deletes and archives in the app; they
  // are not an agent either.
  const isFallbackAgent = (name: string) => isUnnamedAgent(name) || isThePerson(name);

  // A tool's spellings ("codex", "codex-mcp-client"; "chatgpt", "chatgpt-mcp")
  // share one filter entry: same tool family, or the same name to a person.
  const toolFamily = (name: string) => {
    const teammate = teammateKey(name);
    if (teammate) return teammate;
    // Decided on the stored name, before a team ending is dropped below.
    // Yours goes on as its plain tool; a member's all go under one entry.
    const team = teamTool(name, ownTeamIds);
    if (team === "member") return MEMBER_TOOLS;
    if (team) return toolFamily(team.own);
    if (privateActivity && isTerminal(name)) return name;
    const connection = connectedAgents.find((agent) => agent.name === name);
    const family = toolFamilyOf({ name, agent_type: connection?.agent_type ?? "" });
    // A session id stripped off a name must not leave a teammate's id behind.
    return teammateKey(family) ? name : family;
  };
  // A teammate's key comes from the raw id alone, and a tool's from its label
  // under `tool:`, so no label or name can land on a teammate's.
  const toolKey = (name: string) =>
    teammateKey(name) ??
    (toolFamily(name) === MEMBER_TOOLS ? MEMBER_TOOLS
      : `tool:${resolveAgentActionName(toolFamily(name), connectedAgents).trim().toLowerCase()}`);

  // The filter entry a writer goes under, or null for none. Private Activity's
  // Who goes by what the row shows; two stored writers that read the same keep
  // an entry each, a tool's built-in spellings counting as one writer.
  const entryKey = (name: string) => {
    if (!privateActivity) return isFallbackAgent(name) ? null : toolKey(name);
    if (isUnplaced(name)) return null; // no name to pick
    const text = writerText(name, connectedAgents, true, t);
    if (text.toLowerCase() === t("activity.you").toLowerCase()) return YOU;
    return isAppActor(name) ? APP : `${resolveAgentActionName(toolFamily(name)).toLowerCase()}\n${text}`;
  };

  // Value to label.
  const agents = useMemo(() => {
    const counts = new Map<string, number>();
    // Seed from observed activity (the 100-event window).
    for (const a of activities) {
      if (entryKey(a.agent_name) === null) continue;
      counts.set(a.agent_name, (counts.get(a.agent_name) ?? 0) + 1);
      // Reads "by Wenlan, from Codex": under Wenlan as well as the tool.
      if (privateActivity && a.action === "page_grow" && entryKey(a.agent_name) !== APP) {
        counts.set("wenlan", (counts.get("wenlan") ?? 0) + 1);
      }
    }
    // Union with registered agents — ensures agents you've explicitly set up
    // appear in the filter even when they haven't written anything within the
    // last 100 events (e.g. Cursor with 2 events from three weeks ago used to
    // disappear from the dropdown because pagination clipped it out).
    // A team's side names only the tools in its own events.
    for (const c of spaces ? [] : connectedAgents) {
      const key = entryKey(c.name);
      // You and the app have an entry only when a row reads so.
      if (key === null || key === YOU || key === APP) continue;
      if (!counts.has(c.name)) counts.set(c.name, 0);
    }
    // One chip per tool: identities that read the same to a person
    // ("codex", "codex-mcp-client") share one entry and add their counts.
    const byTool = new Map<string, { name: string; count: number; best: number }>();
    for (const [name, count] of counts) {
      const key = entryKey(name)!;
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
    const rank = (key: string) => (key === YOU ? 0 : key === APP ? 2 : 1);
    const entries = [...byTool].sort(([aKey, a], [bKey, b]) => {
      // You first and the app last. Agents with real activity sort first (by
      // count desc), then zero-count registered agents alphabetically.
      if (rank(aKey) !== rank(bKey)) return rank(aKey) - rank(bKey);
      if (b.count !== a.count) return b.count - a.count;
      return a.name.localeCompare(b.name);
    });
    if (!privateActivity) {
      return new Map(entries.map(([, { name }]) => {
        const id = toolFamily(name);
        return [id, teammateLabel(id) ?? resolveAgentActionName(id, connectedAgents)];
      }));
    }
    const others = entries.filter(([key]) => rank(key) === 1);
    const labels = new Map(others.map(([key, { name }]) => [key, writerText(name, connectedAgents, true, t)]));
    const short = (name: string) => name.replace(SESSION_ID_TAIL, "");
    // A tool's label that reads like a fixed one or another entry adds its
    // stored name, until none does. The name added is no other tool's.
    for (let clashed = true; clashed; ) {
      clashed = false;
      const taken = [t("activityStatus.who"), t("activityStatus.you"), t("team.changes.wenlan"), ...labels.values()]
        .map((label) => label.toLowerCase());
      for (const [key, { name }] of others) {
        const label = labels.get(key)!;
        const lower = label.toLowerCase();
        if (teammateKey(name) || taken.indexOf(lower) === taken.lastIndexOf(lower)) continue;
        const shared = others.filter(([, other]) => short(other.name) === short(name)).length > 1;
        labels.set(key, `${label} (${shared ? name : short(name)})`);
        clashed = true;
      }
    }
    return new Map(entries.map(([key]) => [
      key,
      key === YOU ? t("activityStatus.you") : key === APP ? t("team.changes.wenlan") : labels.get(key)!,
    ]));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activities, connectedAgents, privateActivity, spaces, t, ownTeamIds?.join("\n")]);

  const actions = useMemo(() => {
    const counts = new Map<string, number>();
    for (const a of changeRows) {
      const label = actionLabel(a.action, t);
      counts.set(label, (counts.get(label) ?? 0) + 1);
    }
    const labels = [...counts.entries()]
      .sort((a, b) => b[1] - a[1])
      .map(([label]) => label);
    return reads.length > 0 ? [...labels, readsLabel] : labels;
  }, [changeRows, reads.length, readsLabel, t]);

  // Reset filters if their selected value no longer appears in the feed
  // (e.g., paginated out after a refetch). The agent filter also clears once
  // its dropdown is hidden for want of a second choice: it could not be undone.
  useEffect(() => {
    if (agentFilter !== null && (agents.size < 2 || !agents.has(agentFilter))) {
      setAgentFilter(null);
    }
  }, [agentFilter, agents]);
  useEffect(() => {
    if (actionFilter !== null && !actions.includes(actionFilter)) {
      setActionFilter(null);
    }
  }, [actionFilter, actions]);

  const sameTool = (a: string, b: string) => a === b || toolKey(a) === toolKey(b);
  // One label can cover several teammates: only the same actor folds. Private
  // Activity folds only reads that share a Who entry.
  const foldKey = privateActivity ? (name: string) => entryKey(name) ?? name : toolKey;
  // Members' tools share a Who entry but are not one actor.
  const sameActor = (a: string, b: string) =>
    a === b || (!teammateKey(a) && !teammateKey(b) && foldKey(a) !== MEMBER_TOOLS && foldKey(a) === foldKey(b));

  const byWriter = (name: string, who: string) =>
    privateActivity ? entryKey(name) === who : sameTool(name, who);

  const visibleActivities = activities.filter((a) => {
    if (agentFilter && !byWriter(a.agent_name, agentFilter)
      && !(privateActivity && agentFilter === APP && a.action === "page_grow")) return false;
    if (actionFilter && !readView && actionLabel(a.action, t) !== actionFilter) return false;
    return true;
  });
  // Every save row on screen counts as seen, whatever is filtered.
  const shownSaves = privateActivity && !readView && !knowledgeOpen && !listPending && savesQuery.data
    ? visibleActivities.flatMap((item) => (item.save ? [saveId(item.save)] : [])).join("\n")
    : undefined;
  useEffect(() => {
    if (shownSaves !== undefined) markSavesShown(shownSaves.split("\n").filter(Boolean));
  }, [shownSaves]);
  const isNew = (item: ActivityRow) =>
    visitStart !== undefined && (item.save ? isNewSave(saveId(item.save)) : item.id > visitStart);
  // A team's side goes by person: one card each, newest first, with what they
  // and their AI tools changed. Names come only from this team's own list.
  const teamContext: TeamContext | null = teamShares && spaces !== undefined && !privateActivity
    ? { shares: teamShares, memberId: teamShares[0]?.member_id, connectedTools: connectedAgents, t } : null;
  // New and earlier fold apart, so a read from before the last visit keeps its row.
  const foldedActivities = privateActivity
    ? [true, false].flatMap((fresh) => foldReadEvents(visibleActivities.filter((item) => isNew(item) === fresh), sameActor))
    : foldReadEvents(visibleActivities, sameActor);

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
  // Both read the whole library: a team's side leaves them out.
  const pageReview = onOpenReview && !spaces ? (
    <button type="button" className="mem-activity-review-link" onClick={() => onOpenReview()}>
      <NotePencil aria-hidden="true" size={18} />
      <span>{t("home.reviewPageChanges")}</span>
      <ArrowRight aria-hidden="true" size={16} />
    </button>
  ) : null;
  const knowledgeEntry = spaces ? null : (
    <button type="button" className="mem-activity-knowledge-link" onClick={() => setKnowledgeOpen(true)}>
      <ShieldCheck aria-hidden="true" size={18} />
      <span>{t("knowledgeCheck.title")}</span>
      <ArrowRight aria-hidden="true" size={16} />
    </button>
  );
  const pageHeader = <><header className="mem-activity-page-header">{pageTitle}<div className="mem-activity-page-actions">{pageReview}{knowledgeEntry}</div></header>{lead}</>;
  // The background work is the whole library's: a team's side leaves it out.
  const background = spaces ? null : <div className="mem-activity-background"><ActivityNow onOpenIntelligence={onOpenIntelligence} /><ActivitySetAside /><ActivityDiscoveries /></div>;
  // The heading parts the list from the background work; with none above it, the list follows Activity as on Private.
  const recentTitle = background ? <h2 className="mem-activity-section-title mem-activity-recent-title">{t("activityDiscoveries.recent")}</h2> : null;
  // A failed read of either list says so; the rows that did load stay.
  // On the person's side, a failed read of what tools read says so too.
  const readFailed = spacesRetry !== undefined
    || (privateActivity ? readsQuery.isError : activityQuery.isError || libraryFailed)
    || (privateActivity && !readView && (changesQuery.isError || savesQuery.isError));
  const eventsError = readFailed ? (
    <div role="alert" className="flex flex-col items-start gap-3">
      <p>{t("activityStatus.eventsError")}</p>
      <button
        type="button"
        onClick={() => {
          if (spacesRetry) {
            spacesRetry();
            return;
          }
          void (privateActivity ? readsQuery : activityQuery).refetch();
          if (libraryFailed) void library.refetch();
          if (privateActivity && changesQuery.isError) void activityQuery.refetch();
          if (privateActivity && !readView) {
            void changesQuery.refetch();
            void savesQuery.refetch();
          }
        }}
      >
        {t("activityStatus.readAgain")}
      </button>
    </div>
  ) : null;
  const eventsLoading = <p role="status">{t("activityStatus.eventsLoading")}</p>;
  // Its server out of reach, or the link ended: said, never read as no activity.
  const ended = shownTeamsDown("link_ended", library.data, side);
  const away = shownTeamsDown("away", library.data, side).length > 0;
  const teamDown = ended.length > 0 ? (
    <p className="team-library-unreachable" role="status">{t("team.joinedLinkEnded", { team: teamName(ended[0].team, t("team.unnamed")) })}</p>
  ) : away ? (
    <div className="team-library-unreachable" role="status">
      <span>{t("team.joinedUnreachable")}</span>
      <button type="button" className="spaces-quiet-action" onClick={() => void library.refetch()}>{t("team.joinedRetry")}</button>
    </div>
  ) : null;
  const noHistory = teamDown || libraryFailed ? null : (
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
  );

  // Knowledge check reads the whole library: never on a team's side, even left open.
  if (knowledgeOpen && !spaces) {
    return <Suspense fallback={<p role="status">{t("activityStatus.eventsLoading")}</p>}>
      <KnowledgeCheck
        onBack={() => setKnowledgeOpen(false)}
        onOpenReview={onOpenReview}
        onOpenPage={onOpenPage}
        onNavigateMemory={onNavigateMemory}
      />
    </Suspense>;
  }

  // Private Activity keeps one layout through loading, failure and no events.
  if (!spacesRetry && (spacesLoading || (!privateActivity && activityQuery.isLoading && activityQuery.data === undefined)
    || (side !== null && activities.length === 0 && library.isPending))) {
    return (
      <div className="mem-activity-page flex flex-col">
        {pageHeader}
        {background}
        {recentTitle}
        {eventsLoading}
      </div>
    );
  }

  if (spacesRetry || (!privateActivity && activityQuery.isError && activityQuery.data === undefined)) {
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
        {teamDown}
        {noHistory}
      </div>
    );
  }

  const grouped = groupActivities(foldedActivities);

  // A team's side names the entry as its Who filter does; other sides as before.
  const agentLabelForMessage = !agentFilter
    ? null
    : privateActivity || ownTeamIds
    ? agents.get(agentFilter)
    : (teammateLabel(agentFilter) ?? resolveAgentDisplayName(agentFilter, connectedAgents));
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

  // Reads stay one choice away even when nothing has changed.
  const hasActionFilter = actions.length > 1 || (privateActivity && reads.length > 0);
  const hasAgentFilter = agents.size > 1;
  const showToolbar = hasActionFilter || hasAgentFilter;

  // Each card folds its own reads, so one person's read never joins another's.
  const personCards = teamContext
    ? byPerson(visibleActivities, teamContext).map(({ card, items }) => ({ card, items: foldReadEvents(items, sameActor) }))
    : null;
  const personTitle = (card: PersonCard | null) =>
    !card ? t("activity.byPersonOther")
    : card.key === "you" ? t("activity.byPersonYou")
    : card.name ?? t("activity.byPersonTeammate");

  const timeSections = (groups: ReturnType<typeof groupActivities<ActivityRow>>) => (
    <div className="flex flex-col gap-8">
      {groups.map(([group, items]) => (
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
            {items.map((item, i) => (
              <ActivityEntry
                key={item.save ? saveId(item.save) : item.published ? `team:${item.published.page.id}` : item.id}
                item={item}
                index={i}
                privateActivity={privateActivity}
                ownTeamIds={ownTeamIds}
                connectedAgents={connectedAgents}
                onNavigateMemory={onNavigateMemory}
                onOpenPage={onOpenPage}
                onOpenTeamPage={onOpenTeamPage}
                onOpenSkill={onOpenSkill}
                onOpenRules={onOpenRules}
                heldSkillNames={heldSkills.map((skill) => skill.name)}
                feed={listQuery}
                onSeeChange={setChange}
              />
            ))}
          </div>
        </section>
      ))}
    </div>
  );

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
              label={t(privateActivity || spaces ? "activityStatus.who" : "activity.filters.agent")}
              items={[...agents.keys()]}
              selected={agentFilter}
              renderLabel={(id) => agents.get(id) ?? id}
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
      ) : grouped.length === 0 ? noHistory : null}
      {privateActivity && visitStart !== undefined ? (
        <div className="flex flex-col gap-8">
          {([
            ["activityStatus.sinceVisit", foldedActivities.filter(isNew)],
            ["activityStatus.earlier", foldedActivities.filter((item) => !isNew(item))],
          ] as const).map(([title, items]) => items.length > 0 && (
            <section key={title}>
              <h2 className="mem-activity-section-title">{t(title)}</h2>
              {timeSections(groupActivities(items))}
            </section>
          ))}
        </div>
      ) : personCards ? (
        <div className="flex flex-col gap-8">
          {personCards.map(({ card, items }) => (
            <section key={card?.key ?? "other"} className="mem-activity-person">
              <h2 className="mem-activity-section-title">{personTitle(card)}</h2>
              {timeSections(groupActivities(items))}
            </section>
          ))}
        </div>
      ) : timeSections(grouped)}
      {grouped.length > 0 && activities.length >= NEWEST_EVENTS && (
        <p style={{ fontFamily: "var(--mem-font-body)", fontSize: "13px", color: "var(--mem-text-tertiary)", margin: "28px 0 0" }}>
          {t("activity.newestOnly", { events: NEWEST_EVENTS })}
        </p>
      )}
    </div>
  );

  if (privateActivity) {
    return (
      <div className="mem-activity-page mem-activity-private flex flex-col">
        {change && <HistoryChangeDialog {...change} exact onClose={() => setChange(null)} />}
        {pageHeader}
        {eventsError}
        {listPending ? eventsLoading
          : activities.length > 0 || reads.length > 0 ? feed
          : readFailed ? null : noHistory}
        <details className="mem-activity-background-details" open={foldOpen}
          onToggle={(event) => setFoldOpen(event.currentTarget.open)}>
          <summary>
            {t("activityStatus.background")}
            {steeping && <span className="mem-activity-background-state">{steeping}</span>}
          </summary>
          {background}
        </details>
      </div>
    );
  }

  return (
    <div className="mem-activity-page flex flex-col">
      {pageHeader}
      {background}
        {recentTitle}
      {eventsError}
      {teamDown}
      {feed}
    </div>
  );
}

// As long as an Undo is kept elsewhere (UX-SKILL-51).
const SPACE_UNDO_SECONDS = 7 * 24 * 60 * 60;

/** Under "Made the Space …": how many earlier saves moved in, and Undo for a
 *  week while that Space is there. Undo removes the Space; the saves stay. */
function SpaceMade({ detail, at }: { detail: Record<string, unknown> | null; at: number }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const id = stringField(detail, "id");
  const joined = Number(detail?.joined) || 0;
  const { data: spaces } = useQuery({ queryKey: ["spaces"], queryFn: listSpaces });
  // By id: it may have a new name, or its name a new Space.
  const made = spaces?.find((space) => space.id === id);
  const undo = useMutation({
    mutationFn: (name: string) => deleteSpace(name),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["spaces"] }),
  });
  const said = undo.isSuccess ? t("activity.natural.spaceMadeUndone")
    : undo.isError ? t("activity.natural.spaceMadeUndoFailed")
    : joined > 0 ? t("activity.natural.spaceMadeJoined", { count: joined })
    : null;
  const canUndo = made && !undo.isSuccess && Date.now() / 1000 - at < SPACE_UNDO_SECONDS;
  if (!said && !canUndo) return null;
  return (
    <span className="mem-activity-space-made" role={undo.isSuccess || undo.isError ? "status" : undefined}>
      {said}
      {canUndo && (
        <button type="button" className="mem-activity-open-text" disabled={undo.isPending} onClick={() => undo.mutate(made.name)}>
          {t("atlas.undo")}
        </button>
      )}
    </span>
  );
}

function ActivityEntry({
  item,
  index,
  connectedAgents,
  onNavigateMemory,
  onOpenPage,
  onOpenTeamPage,
  onOpenSkill,
  onOpenRules,
  heldSkillNames,
  privateActivity,
  ownTeamIds,
  feed,
  onSeeChange,
}: {
  item: ActivityRow;
  index: number;
  connectedAgents: import("../../lib/tauri").AgentConnection[];
  onNavigateMemory: (sourceId: string) => void;
  onOpenPage?: (id: string) => void;
  onOpenTeamPage?: (teamId: string, pageId: string) => void;
  onOpenSkill?: (name: string) => void;
  onOpenRules?: () => void;
  heldSkillNames: string[];
  privateActivity: boolean;
  ownTeamIds: readonly string[] | null;
  feed: { data?: AgentActivityItem[]; dataUpdatedAt: number };
  onSeeChange: (change: SeenChange) => void;
}) {
  const { t, i18n } = useTranslation();
  const color = accentColor(item.action);
  const isPageEvent = ["page_create", "page_grow", "page_update", TEAM_PUBLISH].includes(item.action);
  const pageTarget = item.opens?.find((target) => target.kind === "page");
  const pageTitle = isPageEvent ? (pageTarget?.title ?? extractPageTitle(item.detail)) : null;
  const detail = jsonRecord(item.detail);
  const sentencePageTarget = isPageEvent ? undefined : pageTarget;
  const skillName = item.action === "held_skill_read" ? stringField(detail, "skill_name") : null;
  const heldSkillIsAvailable = !!skillName && heldSkillNames.includes(skillName);
  const memoryOpens = item.opens?.filter((target) => target.kind === "memory") ?? [];
  // A waiting change says it in the sentence; the memory it rests on is the
  // card itself, whose title is not for a person to read.
  const isWaitingChange = item.action === "page_revision_card" || item.action === "page_revision_replaced";
  const memoryEntries: { title: string; id?: string }[] = isWaitingChange ? [] : [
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
  const { published } = item;
  const openPage = published ? onOpenTeamPage && (() => onOpenTeamPage(published.teamId, published.page.id))
    : pageTarget && onOpenPage ? () => onOpenPage(pageTarget.id) : undefined;
  const PageTag = openPage ? "button" : "span";
  const changedPageId = privateActivity ? changedPage(item) : undefined;
  // A save row knows its version. An event's is in the page's history, as
  // answered over 2 s after it: an earlier answer may not list its change. That
  // one is asked for again on a later render, once: the query stays marked.
  const readsHistory = !!changedPageId && !item.save;
  const revisions = useQuery({
    queryKey: ["page-revisions", changedPageId],
    queryFn: () => getPageRevisions(changedPageId!),
    enabled: readsHistory,
    staleTime: 30_000,
    retry: false,
  });
  const answeredAt = revisions.dataUpdatedAt;
  const countsFrom = (item.timestamp + 2) * 1000;
  const queryClient = useQueryClient();
  useEffect(() => {
    if (!readsHistory || !answeredAt || answeredAt > countsFrom || Date.now() <= countsFrom) return;
    const history = { queryKey: ["page-revisions", changedPageId], exact: true };
    if (!queryClient.getQueryState(history.queryKey)?.isInvalidated) void queryClient.invalidateQueries(history);
  }, [feed.dataUpdatedAt, readsHistory, changedPageId, answeredAt, countsFrom, queryClient]);
  const changed: PageHistoryItem | undefined = !changedPageId ? undefined
    : item.save ? {
      kind: "person_edit", at: item.save.at, version: item.save.version,
      edited_by: item.save.edited_by, first_version: item.save.first_version,
    }
    : answeredAt > countsFrom && !revisions.isFetching ? changeOfEvent(revisions.data?.history ?? [], item, feed.data ?? [])
    : undefined;
  const agentDisplay = (!isThePerson(item.agent_name) && published?.page.published_by?.name.trim())
    || writerText(item.agent_name, connectedAgents, privateActivity, t, ownTeamIds);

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

        {item.action === "space_made" && <SpaceMade detail={detail} at={item.timestamp} />}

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
          {item.action === "page_grow" ? t("activity.byWenlanFrom", { agent: agentDisplay }) : t("activity.byAgent", { agent: agentDisplay })}
        </span>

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
          <div className="flex flex-wrap items-center gap-1.5" style={{ marginTop: 4 }}>
            <PageTag
              className="inline-flex items-center gap-2 rounded-full"
              {...(openPage ? { type: "button", onClick: openPage } : {})}
              style={{
                padding: "5px 12px 5px 10px",
                backgroundColor: "var(--mem-distilled-bg)",
                border: "1px solid var(--mem-accent-page)",
                boxShadow: "0 0 12px var(--mem-shimmer-color)",
                ...(openPage ? { cursor: "pointer" } : {}),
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
            {changed && (
              <button
                type="button"
                className="mem-activity-open-text"
                onClick={() => onSeeChange({ pageId: changedPageId!, item: changed, pageTitle: pageTitle ? displayTitle(pageTitle) : undefined })}
                style={{ fontFamily: "var(--mem-font-body)", fontSize: "12px", color: "var(--mem-accent-indigo)" }}
              >
                {t("sidebar.seeChange")}
              </button>
            )}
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
            - forget: names the memory, unless it was deleted for good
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
              {item.detail === "forgotten on another computer"
                ? t("activity.forgottenElsewhere")
                : item.detail}
            </span>
          )}
      </div>
    </div>
  );
}
