// SPDX-License-Identifier: AGPL-3.0-only
// On a teammate's computer, in the tab of a team rule it received for
// Everywhere: the one switch that keeps that team's Everywhere rules in this
// computer's AI tools or out of them (UX-RULE-SHARE-3). The person's own
// step, sent as the person; the next sync applies it.
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { daemonErrorMessage, syncRulesSetup, teamRulesEverywhere, type TeamRulesReceivedTeam } from "../../../lib/tauri";
import { CommandText } from "../../../web/CommandText";
import { TEAM_RULES_RECEIVED_QUERY_KEY } from "./RulesStoreList";
import { refreshRulesSetup } from "./useRulesSetup";

type After = { kind: "changed"; on: boolean; syncOff: boolean } | { kind: "refused"; message: string; on: boolean };

/** The terminal command that does the same, naming the team. */
function everywhereCommand(team: TeamRulesReceivedTeam, on: boolean): string {
  const name = team.team?.trim() || team.url;
  return `wenlan team rules everywhere ${on ? "on" : "off"} --team "${name}"`;
}

export function ReceivedEverywhereSwitch({ team }: { readonly team: TeamRulesReceivedTeam }) {
  const { t } = useTranslation();
  const client = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [after, setAfter] = useState<After | null>(null);
  const [synced, setSynced] = useState<"done" | "failed" | null>(null);
  const name = team.team?.trim() || t("rulesSetup.store.teamReceived.theTeam");
  const on = !team.everywhere_off;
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
      await syncRulesSetup();
      setSynced("done");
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
    <p className="rules-received-hint">{t("rulesSetup.store.teamReceived.useHint", { team: name })}</p>
    {after?.kind === "changed" && <div className="rules-share-notice">
      <p role="status">{after.syncOff ? t("rulesSetup.store.teamReceived.syncOff")
        : synced === "done" ? t("rulesSetup.syncDone")
        : t(after.on ? "rulesSetup.store.teamReceived.onNext" : "rulesSetup.store.teamReceived.offNext", { team: name })}</p>
      {!after.syncOff && synced !== "done" && <button type="button" className="find-skills-link-button" disabled={busy} onClick={() => void syncNow()}>{t("rulesSetup.sync")}</button>}
      {synced === "failed" && <p className="find-skills-note" role="alert">{t("rulesSetup.changeFailed")}</p>}
    </div>}
    {after?.kind === "refused" && <div className="find-skills-note" role="alert">
      <p>{t("rulesSetup.store.teamReceived.refused", { message: after.message })}</p>
      <CommandText i18nKey="rulesSetup.store.teamReceived.refusedCommand" command={everywhereCommand(team, after.on)} />
    </div>}
  </div>;
}
