// SPDX-License-Identifier: AGPL-3.0-only
import type { CSSProperties, Ref } from "react";
import { ArrowRight } from "@phosphor-icons/react";
import "./activitySummary.css";
import { useTranslation } from "react-i18next";
import type { ActivityResponse, RegisteredSource } from "../../../lib/tauri";
import { relativeTime } from "../../../lib/relativeTime";
import { assetCount, assetProgress, assetSentence, knownAssets, knownState, onDemandPagesWaiting, type KnownActivityAsset, type KnownActivityAssetKind } from "../../../lib/activitySentence";

import { ACTIVITY_SUMMARY_ASSETS } from "./activityPresentation";
import { AskAiCopyButton, useAskAiCommand } from "../askAi/AskAiHint";
import { useOrganizeActions } from "../askAi/TurnIntoPages";
/** Pages are written by the synthesis job alone, so only it decides whether updates are paused. */
function pagesPaused(activity: ActivityResponse): "none" | "down" | "unset" {
  if (activity.state === "off" || knownState(activity) === undefined || activity.synthesis.available) return "none";
  return activity.synthesis.mode === "pinned_unavailable" ? "down" : "unset";
}

const ASSET_COLOR: Record<KnownActivityAssetKind, string> = {
  memories: "var(--mem-accent-indigo)",
  entities: "var(--mem-accent-sage)",
  pages: "var(--mem-accent-warm)",
};

function AssetRow({ activity, asset }: { readonly activity: ActivityResponse; readonly asset: KnownActivityAsset }) {
  const { t } = useTranslation();
  const phrase = assetSentence(activity, asset);
  const fraction = assetProgress(asset);
  const summaryKey = phrase.key === "activityStatus.assetDone.pages"
    ? "activityStatus.summary.pagesCurrent"
    : phrase.key === "activityStatus.assetBlockedNoModel.memories"
      ? "activityStatus.summary.memoriesWaiting"
      : phrase.key === "activityStatus.assetBlockedNoModel.entities"
        ? "activityStatus.summary.entitiesWaiting"
        : phrase.key;

  return (
    <div className="mem-activity-summary-row" data-testid={`activity-asset-${asset.kind}`}
      style={{ "--activity-asset-color": ASSET_COLOR[asset.kind] } as CSSProperties}>
      <div className="mem-activity-summary-heading">
        <span className="mem-activity-summary-dot" aria-hidden="true" />
        <span className="mem-activity-summary-name">{t(`activityStatus.asset.${asset.kind}`)}</span>
        <span className="mem-activity-summary-count" data-testid={`activity-asset-count-${asset.kind}`}>{assetCount(asset)}</span>
      </div>
      <p className="mem-activity-summary-description">{t(summaryKey, phrase.params)}</p>
      {activity.state !== "off" && (
        <div className="mem-activity-summary-track" aria-hidden="true">
          <div data-testid={`activity-asset-bar-${asset.kind}`} data-fraction={fraction}
            style={{ width: `${Math.round(fraction * 100)}%` }} />
        </div>
      )}
    </div>
  );
}

interface Props {
  readonly id: string;
  readonly activity?: ActivityResponse;
  readonly isError: boolean;
  readonly firstActionRef: Ref<HTMLButtonElement>;
  /** Sources Wenlan cannot reach, said first because they need the person. */
  readonly brokenSources?: readonly RegisteredSource[];
  readonly onOpenSource?: (source: RegisteredSource | null) => void;
  readonly onReadAgain: () => void;
  readonly onClose: () => void;
  readonly onOpenActivity: () => void;
}

export default function ActivitySummaryPopover({ id, activity, isError, firstActionRef, brokenSources = [], onOpenSource, onReadAgain, onClose, onOpenActivity }: Props) {
  const { t, i18n } = useTranslation();
  const actions = useOrganizeActions();
  const pauseReason = activity ? pagesPaused(activity) : "none";
  const onOpenIntelligence = pauseReason !== "none" ? actions?.onOpenIntelligence : undefined;
  const sourceFirst = brokenSources.length > 0 && onOpenSource !== undefined;
  // Like every list that needs the person: three, then how many more.
  const shownSources = brokenSources.slice(0, 3);
  const moreSources = brokenSources.length - shownSources.length;
  const byKind = new Map(activity ? knownAssets(activity).map((asset) => [asset.kind, asset]) : []);
  const waiting = byKind.get("pages")?.blocked ?? 0;
  return (
    <div id={id} className="mem-popover-surface mem-activity-popover" data-testid="activity-summary" role="dialog" aria-label={t("activityStatus.statusLabel")}>
      <h2 className="mem-activity-summary-title">{t("main.activity")}</h2>
      {sourceFirst && (
        <ul className="mem-activity-summary-sources" data-testid="activity-summary-sources">
          {shownSources.map((source, index) => (
            <li key={source.id} className="mem-activity-summary-source">
              <span className="mem-activity-summary-source-name">{sourceName(source.path)}</span>
              <span className="mem-activity-summary-description">
                {typeof source.status === "object" && "Unavailable" in source.status
                  ? t("activityStatus.sourceUnavailable")
                  : t("activityStatus.sourceError")}
              </span>
              <button ref={index === 0 ? firstActionRef : undefined} type="button" className="mem-activity-popover-action" onClick={() => onOpenSource(source)}>
                {t("activityStatus.sourceOpen")}
              </button>
            </li>
          ))}
          {moreSources > 0 && (
            <li>
              <button type="button" className="mem-activity-popover-action mem-activity-summary-link mem-activity-summary-more" data-testid="activity-summary-sources-more" onClick={() => onOpenSource(null)}>
                {t("activityStatus.sourcesMore", { count: moreSources })}<ArrowRight size={14} aria-hidden="true" />
              </button>
            </li>
          )}
        </ul>
      )}
      {isError ? (
        <div>
          <p role="alert">{t("activityStatus.nowError")}</p>
          <button ref={sourceFirst ? undefined : firstActionRef} type="button" className="mem-activity-popover-action" onClick={onReadAgain}>{t("activityStatus.readAgain")}</button>
        </div>
      ) : activity === undefined ? (
        <p role="status">{t("activityStatus.nowLoading")}</p>
      ) : pauseReason !== "none" ? (
        <div className="mem-activity-summary-source">
          <p className="mem-activity-summary-name" data-testid="activity-summary-no-model">
            {t(pauseReason === "down" ? "activityStatus.summary.modelDown" : "activityStatus.summary.noModel")}
          </p>
          {onOpenIntelligence && (
            <button ref={sourceFirst ? undefined : firstActionRef} type="button" className="mem-activity-popover-action"
              onClick={() => { onOpenIntelligence(); onClose(); }}>
              {t("activityStatus.summary.checkModelSettings")}
            </button>
          )}
          {waiting > 0 && (
            <p className="mem-activity-summary-description">{t("activityStatus.assetBlockedNoModel.pages", { count: waiting })}</p>
          )}
        </div>
      ) : (
        <>
          {activity.state === "off" && (
            <p className="mem-activity-summary-mode" data-testid="activity-summary-on-demand">
              <span className="mem-activity-summary-mode-name">{t("activityStatus.state.off")}</span>
              {onDemandPagesWaiting(activity) > 0 && <SteepFinishLine />}
            </p>
          )}
          <div className="mem-activity-summary-list">
            {ACTIVITY_SUMMARY_ASSETS.map((kind) => {
              const asset = byKind.get(kind);
              return asset ? <AssetRow key={kind} activity={activity} asset={asset} /> : null;
            })}
          </div>
        </>
      )}
      <footer className="mem-activity-summary-footer">
        {!isError && activity !== undefined && (
          <span className="mem-activity-summary-last" data-testid="activity-summary-last">
            {activity.last_activity_at === null ? t("activityStatus.neverActive") : t("activityStatus.lastActivity", { time: relativeTime(activity.last_activity_at, t, i18n.language) })}
          </span>
        )}
        <button ref={isError || sourceFirst || onOpenIntelligence ? undefined : firstActionRef} type="button" className="mem-activity-popover-action mem-activity-summary-link" data-testid="activity-summary-open" onClick={onOpenActivity}>
          {t("activityStatus.openActivity")}<ArrowRight size={14} aria-hidden="true" />
        </button>
      </footer>
    </div>
  );
}

function sourceName(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, "");
  return trimmed.split(/[\\/]/).pop() || path;
}

/** On demand, the user's AI tool steeps waiting pages; this names the command
 *  to finish them all at once, in the user's own tool, with a copy button. */
function SteepFinishLine() {
  const { t } = useTranslation();
  const command = useAskAiCommand("steep");
  return (
    <span className="mem-activity-summary-finish" data-testid="activity-summary-steep">
      {t("activityStatus.onDemandFinish")}{" "}
      {command !== null && (
        <>
          <code>{command}</code>
          <AskAiCopyButton text={command} />
        </>
      )}
    </span>
  );
}
