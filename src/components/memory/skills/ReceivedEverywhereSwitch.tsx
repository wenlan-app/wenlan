// SPDX-License-Identifier: AGPL-3.0-only
// On a teammate's computer, in the tab of a team rule it received for
// Everywhere: the one switch that keeps that team's Everywhere rules in this
// computer's AI tools or out of them (UX-RULE-SHARE-3). The person's own
// step, sent as the person; the next sync applies it.
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { daemonErrorMessage, syncRulesSetup, teamRulesEverywhere, type TeamRulesReceived, type TeamRulesReceivedTeam } from "../../../lib/tauri";
import { CommandText } from "../../../web/CommandText";
import { lockedEverywhereCount, receivedNameClashes, sentenceGap, TEAM_RULES_RECEIVED_QUERY_KEY } from "./RulesStoreList";
import { refreshRulesSetup } from "./useRulesSetup";

type After = { kind: "changed"; on: boolean; syncOff: boolean } | { kind: "refused"; message: string; on: boolean };

/** The terminal command that syncs now (`wenlan_types::rulesync::SYNC_COMMAND`). */
const SYNC_COMMAND = "wenlan rules status --sync";

/** The terminal command that does the same, naming the team: by its name,
 *  or by its address when it has none or another team has the same name
 *  (the CLI refuses a name two teams share). */
function everywhereCommand(team: TeamRulesReceivedTeam, received: TeamRulesReceived | undefined, on: boolean): string {
  const name = team.team?.trim();
  const which = name && !receivedNameClashes(received, team) ? `"${name.replace(/"/g, '\\"')}"` : team.url;
  return `wenlan team rules everywhere ${on ? "on" : "off"} --team ${which}`;
}

export function ReceivedEverywhereSwitch({ team, received }: { readonly team: TeamRulesReceivedTeam; readonly received: TeamRulesReceived | undefined }) {
  const { t, i18n } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [after, setAfter] = useState<After | null>(null);
  const [synced, setSynced] = useState<"done" | "blocked" | "failed" | null>(null);
  const name = team.team?.trim() || t("rulesSetup.store.teamReceived.theTeam");
  const on = !team.everywhere_off;
  // The rules the team locked stay on whatever this switch says (UX-RULE-SHARE-9).
  // With tool sync off nothing is in the tools' files: the page says so,
  // and the switch makes no claim about them.
  const locked = received?.tool_sync_off ? 0 : lockedEverywhereCount(team);
  const change = async (next: boolean) => {
    setBusy(true);
    setAfter(null);
    setSynced(null);
    try {
      const answer = await teamRulesEverywhere(team.url, next);
      await client.invalidateQueries({ queryKey: TEAM_RULES_RECEIVED_QUERY_KEY });
      setAfter({ kind: "changed", on: answer.on, syncOff: !!answer.tool_sync_off });
    } catch (error) {
      setAfter({ kind: "refused", message: daemonErrorMessage(error) ?? (error instanceof Error ? error.message : String(error)), on: next });
    } finally {
      setBusy(false);
    }
  };
  const syncNow = async () => {
    setBusy(true);
    try {
      // As the page's own Sync now: files still held back are said, not "checked".
      const report = await syncRulesSetup();
      setSynced(report.blocked.length ? "blocked" : "done");
    } catch {
      setSynced("failed");
    } finally {
      await refreshRulesSetup(client);
      setBusy(false);
    }
  };
  return <div className="rules-received-switch">
    <label className="rules-received-toggle">
      <input type="checkbox" checked={on} disabled={busy} onChange={(event) => void change(event.target.checked)} />
      <span>{t("rulesSetup.store.teamReceived.use")}</span>
    </label>
    <p className="rules-received-hint">{t("rulesSetup.store.teamReceived.useHint", { team: name })}{locked > 0 && `${sentenceGap(i18n.resolvedLanguage)}${t("rulesSetup.store.teamReceived.useHintLocked", { team: name, count: locked })}`}</p>
    {after?.kind === "changed" && <div className="rules-share-notice">
      {/* Only the change: the tab's own line already says tool sync is off. */}
      <p role="status">{after.syncOff ? t(after.on ? "rulesSetup.store.teamReceived.onSyncOff" : "rulesSetup.store.teamReceived.offSyncOff")
        : synced === "done" ? t("rulesSetup.syncDone")
        : synced === "blocked" ? t("rulesSetup.setupRemaining")
        : t(after.on ? "rulesSetup.store.teamReceived.onNext" : locked > 0 ? "rulesSetup.store.teamReceived.offNextLocked" : "rulesSetup.store.teamReceived.offNext", { team: name, count: locked })}</p>
      {!after.syncOff && synced !== "done" && synced !== "blocked" && <button type="button" className="find-skills-link-button" disabled={busy} onClick={() => void syncNow()}>{t("rulesSetup.sync")}</button>}
      {synced === "failed" && <div className="find-skills-note" role="alert">
        <p>{t("rulesSetup.changeFailed")}</p>
        <CommandText i18nKey="rulesSetup.store.teamReceived.refusedCommand" command={SYNC_COMMAND} />
      </div>}
    </div>}
    {after?.kind === "refused" && <div className="find-skills-note" role="alert">
      <p>{t("rulesSetup.store.teamReceived.refused", { message: after.message })}</p>
      <CommandText i18nKey="rulesSetup.store.teamReceived.refusedCommand" command={everywhereCommand(team, received, after.on)} />
    </div>}
  </div>;
}
