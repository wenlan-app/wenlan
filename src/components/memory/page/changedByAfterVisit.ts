// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import { RULE_REMOVED_IN_APP, type getPageRevisions, type SharedStatus } from "../../../lib/tauri";
import { historyRows } from "./historyItems";
import { toolFamilyOf } from "../../../lib/agents";
import { sharedWriter } from "../sharing/sharing";
import { WENLAN_WRITERS, writerAgentName } from "../sharing/teamPeople";

const PERSON_EDITORS = new Set(["manual_edit", "fs_edit", "human", "own_device", "person_create", "revision_accept", "publish", "restore"]);

export function changedByAfterVisit(
  visitedAt: number, revisions: Awaited<ReturnType<typeof getPageRevisions>> | undefined,
  t: TFunction, shares?: readonly SharedStatus[],
): string | undefined {
  if (!revisions) return undefined;
  for (const change of historyRows(revisions.history, revisions.entries)) {
    if ((change.kind !== "person_edit" && change.kind !== "ai_edit") || change.at * 1000 <= visitedAt) continue;
    const actor = change.edited_by ?? "";
    if (shares?.some(share => actor === `shared_person:${share.member_id}`)) continue;
    const member = sharedWriter(actor, shares, t);
    if (member) return member;
    if (actor.startsWith("shared_person:")) return undefined;
    // A saved rule the person removed in the app is their own change.
    if (change.kind === "person_edit" || PERSON_EDITORS.has(actor)
      || (actor === "rule_save" && change.agent === RULE_REMOVED_IN_APP)) continue;
    if (WENLAN_WRITERS.has(actor) || toolFamilyOf({ name: change.agent ?? "", agent_type: "" }) === "wenlan") return t("team.changes.wenlan");
    return writerAgentName(t, change.agent) ?? undefined;
  }
  return undefined;
}

