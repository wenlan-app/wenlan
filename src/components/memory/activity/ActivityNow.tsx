// SPDX-License-Identifier: AGPL-3.0-only
import type { TFunction } from "i18next";
import { Trans, useTranslation } from "react-i18next";
import { Brain, Shapes, Check, Clock, WarningCircle, CircleNotch } from "@phosphor-icons/react";
import { PageIcon } from "../assets/PageIcon";
import { Button } from "../settings/primitives";
import {
  assetSentence,
  blockedCauses,
  knownAssets,
  knownState,
  onDemandPagesWaiting,
  runsInEveryMode,
  STEP_UNIT,
  type KnownActivityAsset,
  type KnownActivityStep,
} from "../../../lib/activitySentence";
import type { ActivityResponse } from "../../../lib/tauri";
import { useActivity } from "../../../lib/useActivity";

import { ACTIVITY_ASSET_ORDER } from "./activityPresentation";

const ROUTES = ["everyday", "synthesis"] as const;
const ASSET_ICONS = { memories: Brain, entities: Shapes, pages: PageIcon };
const displayState = (state: string, onDemand: boolean) =>
  // On demand runs nothing in the background: pending work waits for the
  // user's AI tool, so it is neither running nor blocked.
  onDemand && (state === "running" || state === "blocked")
    ? "waiting"
    : state === "idle" || state === "running" || state === "blocked" ? state : "unknown";
// A step that runs in every mode (Embed, on the built-in embedder) keeps its
// own state On demand: it really is running, not waiting for the AI tool.
const stepDisplayState = (step: KnownActivityStep, onDemand: boolean) =>
  displayState(step.state, onDemand && !runsInEveryMode(step.name));
// On demand, an asset waits only on steps that need the user's AI tool. With
// none of those pending, a running every-mode step makes it read as running.
const assetDisplayState = (asset: KnownActivityAsset, onDemand: boolean) => {
  if (!onDemand) return displayState(asset.state, false);
  const waiting = asset.steps.some((step) =>
    !runsInEveryMode(step.name) && (step.state === "running" || step.state === "blocked"));
  if (!waiting && asset.steps.some((step) => runsInEveryMode(step.name) && step.state === "running")) {
    return "running";
  }
  return displayState(asset.state, true);
};
// Embed exists only while a big import is being prepared; idle at 0 of 0 it
// has nothing to say, so its row is left out.
const shownStep = (step: KnownActivityStep) =>
  !(step.name === "embed" && step.state === "idle" && step.total === 0);

/** One quiet line for "no AI model is usable": Activity and the toolbar popover share it. */
export function NoModelText({ down }: { readonly down: boolean }) {
  const { t } = useTranslation();
  return down
    ? <>{t("activityStatus.nowModelDown")}</>
    : <Trans i18nKey="activityStatus.nowNoModel" components={{ cmd: <code />, key: <code /> }} />;
}

export function NoModelLine({ down, testId, className = "mem-activity-no-model" }: { readonly down: boolean; readonly testId?: string; readonly className?: string }) {
  return <p className={className} data-testid={testId}><NoModelText down={down} /></p>;
}

/** No usable model while Wenlan would write pages itself (any steep mode but on demand). */
export function noModelUsable(activity: ActivityResponse): "none" | "down" | "unset" {
  if (activity.state === "off" || knownState(activity) === undefined) return "none";
  if (!ROUTES.every((job) => !activity[job].available)) return "none";
  return ROUTES.some((job) => activity[job].mode === "pinned_unavailable") ? "down" : "unset";
}

/** The one state the section reports. */
function activitySummary(activity: ActivityResponse): "unknown" | "off" | "waiting" | "running" | "blocked" | "idle" {
  const state = knownState(activity);
  const unknown = state === undefined || activity.assets.some((asset) =>
    asset.kind === "unknown" || asset.state === "unknown" || asset.steps.some((step) =>
      step.name === "unknown" || step.state === "unknown",
    ),
  );

  if (unknown) return "unknown";
  if (state === "off") return "off";
  if (state === "waiting_for_idle") return "waiting";
  if (state === "organizing") return "running";
  return state === "blocked" ? "blocked" : "idle";
}

const STATE_WORDS = {
  unknown: "activityStatus.stepState.unknown",
  off: "activityStatus.state.off",
  waiting: "activityStatus.state.waiting_for_idle",
  running: "activityStatus.stepState.running",
  blocked: "activityStatus.state.blocked",
  idle: "activityStatus.state.up_to_date",
} as const;

function stalledText(stalled: NonNullable<ActivityResponse["pages_stalled"]>, t: TFunction, locale: string): string {
  return t("activityStatus.nowStalled", {
    count: stalled.waiting + (stalled.failed ?? 0),
    date: new Date(stalled.since * 1000).toLocaleDateString(locale, { month: "short", day: "numeric" }),
  });
}

/** The same state in a few words, for a closed fold's line. */
export function useActivityLine(): string | undefined {
  const { t } = useTranslation();
  const { data, isError } = useActivity();
  if (isError) return t("activityStatus.nowError");
  if (data === undefined) return undefined;
  const summary = activitySummary(data);
  // Like the section, running work is said to run: an import's first steps need no model.
  const noModel = summary === "running" ? "none" : noModelUsable(data);
  return t(noModel === "down" ? "activityStatus.summary.modelDown" : noModel === "unset" ? "activityStatus.summary.noModel" : STATE_WORDS[summary]);
}

export default function ActivityNow({ onOpenIntelligence }: { readonly onOpenIntelligence?: () => void }) {
  const { t, i18n } = useTranslation();
  const query = useActivity();

  if (query.isPending && query.data === undefined) {
    return (
      <section data-testid="activity-now" className="mem-activity-now-surface">
        <h2 className="mem-activity-section-title">{t("activityStatus.nowTitle")}</h2>
        <p>{t("activityStatus.nowLoading")}</p>
      </section>
    );
  }

  if (query.isError) {
    return (
      <section data-testid="activity-now" className="mem-activity-now-surface">
        <h2 className="mem-activity-section-title">{t("activityStatus.nowTitle")}</h2>
        <p role="alert">{t("activityStatus.nowError")}</p>
        <button type="button" onClick={() => void query.refetch()}>
          {t("activityStatus.readAgain")}
        </button>
      </section>
    );
  }

  const activity = query.data;
  if (activity === undefined) return null;

  const byKind = new Map(knownAssets(activity).map(asset => [asset.kind, asset]));
  const assets = ACTIVITY_ASSET_ORDER.flatMap(kind => {
    const asset = byKind.get(kind);
    return asset ? [asset] : [];
  });
  const summary = activitySummary(activity);

  // blockedCauses names the configured/unavailable route behind blocked asset
  // counts. When there are no asset rows yet, still describe the route state
  // rather than implying the system is idle.
  const causes = blockedCauses(activity);
  if (summary === "blocked" && causes.length === 0) {
    const unavailableJobs = ROUTES.filter((job) => activity[job].mode === "pinned_unavailable");
    const jobs = unavailableJobs.length > 0
      ? unavailableJobs
      : ROUTES.filter((job) => activity[job].mode === "unconfigured");
    for (const job of jobs) {
      const route = activity[job];
      if (route.mode === "unconfigured") {
        causes.push({ key: `activityStatus.blockedCause.${job}` });
      } else if (route.mode === "pinned_unavailable") {
        causes.push({ key: `activityStatus.blockedCauseUnavailable.${job}` });
      }
    }
  }

  // No AI model is usable at all: say it once, with the next step, instead of
  // a Blocked label and a paused line per item.
  const noModel = summary === "blocked" && ROUTES.every((job) => !activity[job].available);
  const primaryCause = summary === "blocked" && !noModel ? causes[0] : undefined;
  // Blocked already says it in its main line; every other steep mode gets the quiet line.
  const quietNoModel = noModelUsable(activity);
  // Why pages stand still, unless a line here says it already.
  const writer = activity.synthesis;
  const stalledWhy = !activity.pages_stalled || noModel || quietNoModel !== "none"
    || causes.some((cause) => cause.key.endsWith(".synthesis")) ? undefined
    : writer.available && activity.pages_stalled.failed ? "activityStatus.nowStalledFailed"
    : writer.available ? (summary === "idle" ? "activityStatus.nowStalledTrying" : undefined)
    : writer.mode === "pinned_unavailable" ? "activityStatus.blockedCauseUnavailable.synthesis" : "activityStatus.blockedCause.synthesis";
  const additionalCauses = noModel ? [] : primaryCause ? causes.slice(1) : causes;
  const shown = <S extends string>(state: S): S | "waiting" => (noModel && state === "blocked" ? "waiting" : state);

  return (
    <section data-testid="activity-now" className="mem-activity-now-surface">
        <h2 className="mem-activity-section-title">{t("activityStatus.nowTitle")}</h2>
      <div className="mem-activity-now-content">
        <p className="mem-activity-now-summary" data-testid={`activity-now-${summary}`}>
          {noModel ? <NoModelText down={ROUTES.some((job) => activity[job].mode === "pinned_unavailable")} /> : primaryCause ? t(primaryCause.key, primaryCause.params) : t(({
            unknown: "activityStatus.nowUnknown",
            off: "activityStatus.nowOff",
            waiting: "activityStatus.nowWaiting",
            running: "activityStatus.nowRunning",
            blocked: "activityStatus.nowBlocked",
            idle: "activityStatus.nowIdle",
          } as const)[summary])}
        </p>

        {activity.pages_stalled && (
          <p data-testid="activity-now-stalled">
            {stalledText(activity.pages_stalled, t, i18n.language)}
            {stalledWhy && ` ${t(stalledWhy)}`}
          </p>
        )}
        {summary === "off" && onDemandPagesWaiting(activity) > 0 && (
          <p data-testid="activity-now-on-demand">{t("activityStatus.onDemandFinish")}</p>
        )}
        {summary !== "blocked" && summary !== "off" && summary !== "unknown" && quietNoModel !== "none" && (
          <NoModelLine down={quietNoModel === "down"} testId="activity-now-no-model" />
        )}
        {additionalCauses.map((cause, index) => (
          <p key={`${cause.key}-${index}`}>{t(cause.key, cause.params)}</p>
        ))}
        {summary === "blocked" && onOpenIntelligence && (
          <Button type="button" variant="secondary" size="sm" className="mem-activity-settings-action" onClick={onOpenIntelligence}>
            {t("activityStatus.openSettings")}
          </Button>
        )}
        {assets.length > 0 && (
          <div className="mem-activity-asset-list">
            {assets.map((asset) => {
              const sentence = assetSentence(activity, asset);
              const assetState = shown(assetDisplayState(asset, summary === "off"));
              const AssetIcon = ASSET_ICONS[asset.kind];
              return (
                <section key={asset.kind} className="mem-activity-asset-row" aria-label={t(`activityStatus.asset.${asset.kind}`)}>
                  <div className="mem-activity-asset-heading">
                    <h3><AssetIcon size={17} aria-hidden="true" />{t(`activityStatus.rowAsset.${asset.kind}`)}</h3>
                    <span className={`mem-activity-state mem-activity-state-${assetState}`}>
                      {t(`activityStatus.stepState.${assetState}`)}
                    </span>
                  </div>
                  <div className="mem-activity-step-list">
                    {asset.steps.filter(shownStep).map((step) => {
                      const count = { key: `activityStatus.compactStepCount.${STEP_UNIT[step.name]}` as const, params: { count: step.total, done: step.done } };
                      const state = shown(stepDisplayState(step, summary === "off"));

                      const measurable = Number.isFinite(step.total) && step.total > 0 && Number.isFinite(step.done) && step.done >= 0;
                      const completed = measurable && step.done >= step.total;
                      const stateLabel = state === "idle" && completed ? t("activityStatus.stepComplete") : t(`activityStatus.stepState.${state}`);
                      const StatusIcon = state === "running" ? CircleNotch : state === "blocked" ? WarningCircle : state === "idle" && completed ? Check : Clock;
                      return (
                        <div key={step.name} className={`mem-activity-step mem-activity-state-${state}`} data-testid={state === "running" ? "activity-now-running-step" : undefined}>
                          <span className="mem-activity-step-label">{t(`activityStatus.step.${step.name}`)}</span>
                          <span className="mem-activity-step-progress">
                            {measurable
                              ? <span className="mem-activity-step-track" aria-hidden="true"><span style={{ width: `${Math.min(100, step.done / step.total * 100)}%` }} /></span>
                              : <span aria-hidden="true">—</span>}
                          </span>
                          <span className="mem-activity-step-state"><StatusIcon size={13} aria-hidden="true" />{stateLabel}</span>
                          <span className="mem-activity-step-count">{t(count.key, count.params)}</span>
                        </div>
                      );
                    })}
                  </div>
                  <p className="mem-activity-asset-context">{t(sentence.key, sentence.params)}</p>
                </section>
              );
            })}
          </div>
        )}
      </div>
    </section>
  );
}
