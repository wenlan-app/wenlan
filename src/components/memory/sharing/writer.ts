// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import { isThePerson, isUnnamedAgent, KNOWN_CLIENT_NAMES, resolveAgentDisplayName, SESSION_ID_TAIL, WENLAN_WORKER_IDS } from "../../../lib/agents";
import { RULE_REMOVED_IN_APP, type AgentConnection, type SharedStatus } from "../../../lib/tauri";
import { isToolId, SHARED_WRITER } from "./teamPeople";

export type Writer =
  | { kind: "you"; via: "app" | "file" | "unknown" }
  | { kind: "teammate"; id: string; name: string }
  | { kind: "tool"; id: string; name: string }
  | { kind: "wenlan" }
  | { kind: "unnamed" };

export interface WriterContext {
  shares?: readonly SharedStatus[];
  memberId?: string | null;
  ownerId?: string | null;
  connectedTools?: readonly AgentConnection[];
  t: TFunction;
}

type EditWriter = { edited_by?: string | null; agent?: string | null };
type ActivityWriter = { agent_name: string };
type RawWriter = EditWriter | ActivityWriter;

// `restore` is not here: it is Wenlan putting an entity back, not the person.
const PERSON_WRITERS = new Set([
  "manual_edit", "fs_edit", "human", "own_device", "person_create",
  "revision_accept", "publish", "person",
]);
const WENLAN_WRITERS = new Set([
  "distill", "re_distill", "page_growth", "refinery_merge", "citation_backfill",
  "link_rename", "create", "wenlan-skills",
]);
const PERSON_ID = /^person:.+$/;

// Any `wenlan-*` name is Wenlan's own job, whichever one it is. A team address never is: it is a member's AI tool.
function isWenlanWriter(id: string): boolean {
  if (/@team[.-][A-Za-z0-9_-]+$/.test(id)) return false;
  return WENLAN_WRITERS.has(id) || (WENLAN_WORKER_IDS as readonly string[]).includes(id)
    || id.startsWith("origin-") || (id.startsWith("wenlan-") && id !== TERMINAL_ID);
}

// The `wenlan` command: a tool named as Activity names it, never Wenlan.
const TERMINAL_ID = "wenlan-cli";

function members(context: WriterContext) {
  const result = new Map<string, { id: string; name: string }>();
  // Ids are per team: callers pass one row's own list (sharesForRow), so two teams' ids never meet here.
  for (const share of context.shares ?? []) for (const person of share.members) if (!result.has(person.id)) result.set(person.id, person);
  return result;
}

function isSelf(id: string, context: WriterContext): boolean {
  if (id === context.memberId) return true;
  const shares = context.shares ?? [];
  // The same id can be another person in another share: then it is not clearly you.
  return shares.some((share) => share.member_id === id)
    && !shares.some((share) => share.member_id !== id && share.members.some((person) => person.id === id));
}

function personWriter(id: string, context: WriterContext, via: "app" | "file" | "unknown" = "unknown"): Writer {
  if (isSelf(id, context)) return { kind: "you", via };
  const person = members(context).get(id);
  // Before the member list loads a person is still a person, never a tool.
  return { kind: "teammate", id, name: person?.name ?? context.t("sharing.aTeammate") };
}

// `unknown: false` leaves a tool Wenlan doesn't know unnamed, for a Wenlan job run for it and for Activity's names.
function toolWriter(rawId: string, context: WriterContext, unknown = true): Writer {
  const id = rawId.trim();
  // A bare `terminal` is a command run with no tool name, often the person (UX-SKILL-14): nobody is named.
  const base = id.replace(SESSION_ID_TAIL, "").trim();
  if (!id || isUnnamedAgent(id) || /^terminal$/i.test(base)) return { kind: "unnamed" };
  const key = id.toLowerCase();
  const known = Object.prototype.hasOwnProperty.call(KNOWN_CLIENT_NAMES, key)
    || (context.connectedTools ?? []).some((tool) => tool.name.trim().toLowerCase() === key);
  if (known || id === TERMINAL_ID) return { kind: "tool", id, name: resolveAgentDisplayName(id, [...(context.connectedTools ?? [])]) };
  if (!unknown) return { kind: "unnamed" };
  // An AI tool Wenlan doesn't know is named as page history names it; "you", "terminal", a person's id or a bare id is not a name to print.
  const printable = !/^you$/i.test(base) && !PERSON_ID.test(base) && !isThePerson(base) && !isToolId(id) && !isToolId(base);
  return { kind: "tool", id, name: printable ? resolveAgentDisplayName(id, [...(context.connectedTools ?? [])]) : context.t("sharing.anAiTool") };
}

function escapedToolWriter(rawName: string, context: WriterContext): Writer {
  const name = rawName.trim();
  if (!name) return { kind: "unnamed" };
  // A team ending wins over the name, so a member's id is never printed as a tool's name.
  const teamTool = teamToolWriter(name, context);
  if (teamTool) return teamTool;
  if (isToolId(name)) return { kind: "tool", id: name, name: context.t("sharing.anAiTool") };
  // `tool:<name>` is a tool that called itself that, even "you" or "the terminal": an AI tool, name in quotes (UX-SKILL-14).
  return { kind: "tool", id: name, name: context.t("sharing.selfNamedAi", { name }) };
}

function memberAiWriter(id: string, context: WriterContext): Writer {
  if (isSelf(id, context)) {
    return { kind: "tool", id: `shared_ai:${id}`, name: context.t("team.changes.yourAi") };
  }
  const person = members(context).get(id);
  // An id no list names is still another member's tool.
  const name = person ? context.t("sharing.memberAi", { name: person.name }) : context.t("sharing.aTeammatesAi");
  return { kind: "tool", id: `shared_ai:${id}`, name };
}

function teamToolWriter(rawId: string, context: WriterContext): Writer | null {
  const team = /@team\.([A-Za-z0-9_-]+)$/.exec(rawId.trim());
  if (!team) return null;
  return memberAiWriter(team[1], context);
}

function ownerAiWriter(context: WriterContext): Writer | null {
  return context.ownerId ? memberAiWriter(context.ownerId, context) : null;
}

function aiToolWriter(rawId: string, context: WriterContext): Writer {
  const id = rawId.trim();
  if (id.startsWith("tool:")) return escapedToolWriter(id.slice(5), context);
  const teamWriter = teamToolWriter(id, context);
  if (teamWriter) return teamWriter;
  if (isWenlanWriter(id)) return { kind: "wenlan" };
  const ownerWriter = ownerAiWriter(context);
  if (ownerWriter) return ownerWriter;
  if (PERSON_ID.test(id)) return { kind: "unnamed" };
  return toolWriter(id, context);
}

/** Activity stores agent names canonicalized (db.rs canonicalize_agent_id):
 *  `tool@team.ben_2` arrives as `tool@team-ben-2`. Match the member the same way. */
function storedTeamToolWriter(agent: string, context: WriterContext): Writer | null {
  const team = /@team-([a-z0-9-]+)$/.exec(agent);
  if (!team) return null;
  const id = storedMemberId(team[1], context);
  return id ? memberAiWriter(id, context) : null;
}

/** The member id a canonicalized one stands for, from this context's lists only. */
function storedMemberId(stored: string, context: WriterContext): string | null {
  const canonical = (id: string) => id.toLowerCase().replace(/[\s_.-]+/g, "-").replace(/^-|-$/g, "");
  const ids = [context.memberId, ...(context.shares ?? []).map((share) => share.member_id), ...members(context).keys()];
  return ids.find((candidate) => candidate && canonical(candidate) === canonical(stored)) ?? null;
}

/** A teammate's own change in Activity, `shared_person:<id>` or `shared-person:<id>`
 *  (`shared_ai:` for their AI tool), stored canonicalized. An id no list names
 *  is still a teammate, never a tool, and is never printed. */
function storedTeammateWriter(agent: string, context: WriterContext): Writer | null {
  const shared = /^shared[_-](person|ai):([A-Za-z0-9_-]+)$/.exec(agent);
  if (!shared) return null;
  const id = storedMemberId(shared[2], context);
  if (shared[1] === "ai") return id ? memberAiWriter(id, context) : { kind: "tool", id: SHARED_UNNAMED_AI, name: context.t("sharing.aTeammatesAi") };
  return id ? personWriter(id, context) : { kind: "teammate", id: "", name: context.t("sharing.aTeammate") };
}

const SHARED_UNNAMED_AI = "shared_ai:";

export type PersonCard = { key: string; id: string | null };

const YOU_CARD: PersonCard = { key: "you", id: null };

/** Whose card an Activity event goes in on a team's side: yours (you and the
 *  tools on this computer), a member this team's list names, or one shared
 *  "a teammate" card for anyone it does not. Null for Wenlan's own jobs and
 *  tools with no name. Names come only from `context`, never from the event. */
export function activityPerson(agentName: string, context: WriterContext): PersonCard | null {
  const agent = agentName.trim();
  const writer = storedTeammateWriter(agent, context) ?? resolveWriter({ agent_name: agent }, context);
  if (writer.kind === "wenlan") return null;
  if (writer.kind === "unnamed") return isUnnamedAgent(agent) || PERSON_ID.test(agent) ? null : YOU_CARD;
  if (writer.kind === "you") return YOU_CARD;
  const id = writer.kind === "teammate" ? writer.id : SHARED_WRITER.exec(writer.id)?.[2] ?? (writer.id === SHARED_UNNAMED_AI ? "" : null);
  // Any other tool is one on this computer: the person's own.
  if (id === null || (id && isSelf(id, context))) return YOU_CARD;
  return id && members(context).has(id) ? { key: `person:${id}`, id } : { key: "teammate", id: null };
}

/** A member's name from this context's lists, for a card `personOf` keyed by them. */
export function memberName(id: string, context: WriterContext): string | null {
  return members(context).get(id)?.name ?? null;
}

/** Resolve raw author fields before a caller groups, filters, or formats them. */
export function resolveWriter(raw: RawWriter, context: WriterContext): Writer {
  if ("agent_name" in raw) {
    const agent = raw.agent_name?.trim() ?? "";
    if (isThePerson(agent)) return { kind: "you", via: "unknown" };
    if (isUnnamedAgent(agent) || PERSON_ID.test(agent)) return { kind: "unnamed" };
    if (isWenlanWriter(agent)) return { kind: "wenlan" };
    if (agent.startsWith("tool:")) return escapedToolWriter(agent.slice(5), context);
    if (agent.startsWith("ai:")) return aiToolWriter(agent.slice(3), context);
    return teamToolWriter(agent, context) ?? storedTeamToolWriter(agent, context) ?? toolWriter(agent, context, false);
  }

  const editedBy = raw.edited_by?.trim() ?? "";
  const agent = raw.agent?.trim() ?? "";
  if (!editedBy) return { kind: "unnamed" };
  // A team ending on the agent wins over the kind of change, a Wenlan job's included: it is that member's AI tool.
  const teamTool = teamToolWriter(agent, context);
  if (teamTool) return teamTool;
  if (PERSON_WRITERS.has(editedBy)) {
    const via = editedBy === "fs_edit" ? "file" :
      ["manual_edit", "person_create", "revision_accept", "publish"].includes(editedBy) ? "app" : "unknown";
    if (context.ownerId) return personWriter(context.ownerId, context, via);
    return { kind: "you", via };
  }
  const shared = SHARED_WRITER.exec(editedBy);
  if (shared) {
    return shared[1] === "person" ? personWriter(shared[2], context) : memberAiWriter(shared[2], context);
  }
  if (isWenlanWriter(editedBy)) {
    // A Wenlan job run for a tool that is named (re_distill by codex) reads as that tool.
    const forTool = agent && agent !== TERMINAL_ID && !isWenlanWriter(agent) ? toolWriter(agent, context, false) : null;
    return forTool?.kind === "tool" ? forTool : { kind: "wenlan" };
  }
  if (editedBy.startsWith("tool:")) return escapedToolWriter(editedBy.slice(5), context);
  if (editedBy.startsWith("ai:")) return aiToolWriter(editedBy.slice(3), context);
  if (editedBy === "rule_save" && agent === RULE_REMOVED_IN_APP) return { kind: "you", via: "app" };
  if (editedBy === "agent_refresh" || editedBy === "agent_create" || editedBy === "person_asked"
      || editedBy === "own_device_ai" || editedBy === "rule_save") {
    if (!agent) return { kind: "unnamed" };
    if (agent.startsWith("tool:")) return escapedToolWriter(agent.slice(5), context);
    if (isWenlanWriter(agent)) return { kind: "wenlan" };
    const ownerTool = ownerAiWriter(context);
    if (ownerTool) return ownerTool;
    return toolWriter(agent, context);
  }
  return { kind: "unnamed" };
}
