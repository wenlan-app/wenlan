// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { listSetAsideMaterial, releaseSetAsideMaterial, type SetAsideGroup } from "../../../lib/tauri";
import { useActivity } from "../../../lib/useActivity";
import { Button } from "../settings/primitives";
import { NoModelLine, noModelUsable } from "./ActivityNow";
import "./activityDiscoveries.css";

export const SET_ASIDE_QUERY_KEY = ["steep", "setAside"] as const;

const REASON_KEYS = {
  too_short: "activitySetAside.reason.tooShort",
  sources_did_not_match: "activitySetAside.reason.sourcesDidNotMatch",
} as const;

function reasonKey(reason: string) {
  return reason in REASON_KEYS ? REASON_KEYS[reason as keyof typeof REASON_KEYS] : "activitySetAside.reason.other" as const;
}

/** Rows shown per reason before "Show all". */
const ROWS_SHOWN = 5;

function useRelease() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (ids: string[]) => releaseSetAsideMaterial(ids),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: SET_ASIDE_QUERY_KEY });
      void queryClient.invalidateQueries({ queryKey: ["newMaterial"] });
    },
  });
}

const idsOf = (groups: SetAsideGroup[]) => groups.flatMap((group) => group.items.map((item) => item.item_id));

function Row({ group, canRetry }: { group: SetAsideGroup; canRetry: boolean }) {
  const { t } = useTranslation();
  const release = useRelease();
  return (
    <li className="mem-activity-discovery-row" data-testid="activity-set-aside-row">
      <div className="mem-activity-discovery-row-copy"><h4>{group.name}</h4></div>
      {canRetry && (
        <button type="button" className="mem-activity-discovery-action" title={t("activitySetAside.retryTitle")}
          disabled={release.isPending} onClick={() => release.mutate(idsOf([group]))}>
          {t("activitySetAside.retry")}
        </button>
      )}
    </li>
  );
}

function ReasonSection({ reason, groups, legacy, canRetry }: { reason: string; groups: SetAsideGroup[]; legacy: boolean; canRetry: boolean }) {
  const { t } = useTranslation();
  const [all, setAll] = useState(false);
  const release = useRelease();
  const shown = all ? groups : groups.slice(0, ROWS_SHOWN);
  const count = legacy ? groups.reduce((sum, group) => sum + group.items.length, 0) : groups.length;
  return (
    <section className="mem-activity-discovery-group" data-testid="activity-set-aside-reason" data-reason={legacy ? "legacy" : reason}>
      <h3>
        <span>{legacy ? t("activitySetAside.fromBefore") : t(reasonKey(reason))}</span>
        <span className="mem-activity-discovery-group-count" aria-label={`${count}`}>{count}</span>
        {canRetry && (
          <button type="button" className="mem-activity-discovery-action" disabled={release.isPending}
            onClick={() => release.mutate(idsOf(groups))}>
            {t("activitySetAside.retryAll")}
          </button>
        )}
      </h3>
      {!legacy && (
        <>
          <ul>{shown.map((group) => <Row key={`${group.name}-${group.set_aside_at}`} group={group} canRetry={canRetry} />)}</ul>
          {groups.length > ROWS_SHOWN && (
            <button type="button" className="mem-activity-discovery-action" aria-expanded={all} onClick={() => setAll(!all)}>
              {all ? t("activitySetAside.showFewer") : t("activitySetAside.showAll", { count: groups.length })}
            </button>
          )}
        </>
      )}
    </section>
  );
}

/**
 * "Not written yet" (UX-HOME-7): the material Automatic tried to write as a
 * page and set aside, folded by reason with a count. Rows that came from before
 * reasons were kept are one line. Home stays quiet about it; Automatic tries an
 * item again when it changes, and "Try again" gives it back now. Absent when
 * nothing is set aside.
 */
export default function ActivitySetAside({ onOpenIntelligence }: { readonly onOpenIntelligence?: () => void }) {
  const { t } = useTranslation();
  // An older daemon without the route reads as none.
  const setAside = useQuery({ queryKey: SET_ASIDE_QUERY_KEY, queryFn: listSetAsideMaterial, refetchInterval: 60_000, retry: false });
  const activity = useActivity();
  // Same test ActivityNow uses; while it is unknown the buttons stay.
  const canRetry = !activity.data || noModelUsable(activity.data) === "none";
  const down = activity.data ? noModelUsable(activity.data) === "down" : false;
  const all = (setAside.data?.groups ?? []).filter((group) => group.items.length > 0);
  if (all.length === 0) return null;
  const legacy = all.filter((group) => !group.name.trim());
  const reasons = new Map<string, SetAsideGroup[]>();
  for (const group of all.filter((group) => group.name.trim())) {
    reasons.set(group.reason, [...(reasons.get(group.reason) ?? []), group]);
  }
  return (
    <section className="mem-activity-discoveries" aria-labelledby="mem-activity-set-aside-title" data-testid="activity-set-aside">
      <h2 id="mem-activity-set-aside-title" className="mem-activity-section-title">{t("activitySetAside.title")}</h2>
      <div className="mem-activity-discoveries-body">
        <p className="mem-activity-discovery-hint">{t("activitySetAside.hint")}</p>
        {!canRetry && (
          <div data-testid="activity-set-aside-no-model">
            <NoModelLine down={down} />
            {onOpenIntelligence && <Button type="button" variant="secondary" size="sm" onClick={onOpenIntelligence}>{t("activityStatus.openSettings")}</Button>}
          </div>
        )}
        {[...reasons].map(([reason, groups]) => <ReasonSection key={reason} reason={reason} groups={groups} legacy={false} canRetry={canRetry} />)}
        {legacy.length > 0 && <ReasonSection reason="other" groups={legacy} legacy canRetry={canRetry} />}
      </div>
    </section>
  );
}
