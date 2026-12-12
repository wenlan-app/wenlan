// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { SteepMoon } from "../things/ThingSteeped";
import { ranOvernight, steepedToday } from "../../../lib/graph/lastNight";
import { getAiMemoryImport, listThings, stopAiMemoryImport, tellAiMemoryImport, type AiMemoryNotice } from "../../../lib/tauri";
import AiMemoryDialog from "../sources/AiMemoryDialog";
import { THINGS_QUERY_KEY } from "./WorkingOn";

/** Most names a night line writes out; the rest are "and more". */
const STEEPED_NAMED = 2;

/** Names written out, then "and more" when there are others (UX-HOME-2:
 *  names, never a count). */
function namesLine(t: TFunction, names: readonly string[]): string {
  const shown = names.slice(0, STEEPED_NAMED).join(t("pages.overview.steepedSeparator"));
  return names.length > STEEPED_NAMED ? `${shown} ${t("pages.overview.steepedMore")}` : shown;
}

/** The tools' names as one phrase in the person's language ("A and B"). */
function toolsPhrase(tools: readonly string[], language: string): string {
  try {
    return new Intl.ListFormat(language, { style: "long", type: "conjunction" }).format(tools);
  } catch {
    return tools.join(", ");
  }
}

/**
 * Told once (UX-MEM-9): Wenlan began sharing what the AI tools remember and
 * something came in. The daemon gives the notice to one surface only, so it
 * is here only when the person met Home first; it stays for this visit,
 * until they take it back or turn it off. It names the tools, never a count
 * (UX-HOME-2).
 */
function AiMemoryLine({ notice, onDone }: { readonly notice: AiMemoryNotice; readonly onDone: () => void }) {
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const [looking, setLooking] = useState(false);
  const stop = useMutation({
    mutationFn: stopAiMemoryImport,
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: ["aiMemoryImport"] });
      onDone();
    },
  });
  return (
    <p className="home-night-line" data-testid="home-ai-memory">
      <span className="home-night-label home-night-notice">
        {t(notice.more ? "pages.overview.aiMemoryCameInMore" : "pages.overview.aiMemoryCameIn", { tools: toolsPhrase(notice.tools, i18n.language) })}
      </span>
      <button type="button" className="home-night-action" onClick={() => setLooking(true)}>{t("pages.overview.aiMemoryTakeBack")}</button>
      <button type="button" className="home-night-action" disabled={stop.isPending} onClick={() => stop.mutate()}>{t("pages.overview.aiMemoryStop")}</button>
      {looking ? <AiMemoryDialog onClose={() => { setLooking(false); onDone(); }} /> : null}
    </p>
  );
}

/**
 * Home's first lines (UX-HOME-1): what last night steeped, across every Space
 * and the Wiki, so it sits above them rather than beside one heading. It
 * names, never counts (UX-HOME-2), and is absent when it has nothing.
 * Replay is a visible word, not a hidden moon. What Automatic set aside
 * unwritten is on Activity, not here (UX-HOME-7). Other quiet lines about the background belong in this
 * same block, one per line. `steeped={false}` leaves the steeped line to
 * "What you're working on", which carries its own.
 */
export function HomeNightLines({ onReplayNight, steeped: withSteeped = true }: { readonly onReplayNight?: () => void; readonly steeped?: boolean }) {
  const { t } = useTranslation();
  const things = useQuery({ queryKey: THINGS_QUERY_KEY, queryFn: listThings, refetchInterval: 60_000, enabled: withSteeped });
  const steepedAll = withSteeped
    ? (things.data ?? []).filter((thing) => thing.title?.trim() && thing.dreamed_at && steepedToday(thing.dreamed_at))
    : [];
  const aiMemory = useQuery({ queryKey: ["aiMemoryImport"], queryFn: getAiMemoryImport, retry: false });
  // The status says whether there is something the person was not told yet;
  // asking the daemon marks it told, and only the one asker gets it. So this
  // asks once, and shows the notice only when Home is that asker.
  const [notice, setNotice] = useState<AiMemoryNotice | null>(null);
  const asked = useRef(false);
  const untold = aiMemory.data?.notice != null;
  useEffect(() => {
    if (!untold || asked.current) return;
    asked.current = true;
    tellAiMemoryImport().then((told) => setNotice(told.notice ?? null)).catch(() => undefined);
  }, [untold]);
  if (steepedAll.length === 0 && !notice) return null;
  const overnight = ranOvernight(steepedAll.map((thing) => thing.dreamed_at ?? 0));
  return (
    <div className="home-night" data-testid="home-night">
      {steepedAll.length > 0 ? (
        <p className="home-night-line" data-testid="home-steeped">
          <SteepMoon />
          <span className="home-night-label">{t(overnight ? "pages.overview.steepedOvernight" : "pages.overview.steepedToday")}</span>
          <span className="home-night-names">{namesLine(t, steepedAll.map((thing) => thing.title ?? ""))}</span>
          {onReplayNight ? (
            <button type="button" className="home-night-action" title={t("pages.overview.steepedReplay")} onClick={onReplayNight}>
              {t("pages.overview.steepedReplayShort")}
            </button>
          ) : null}
        </p>
      ) : null}
      {notice ? <AiMemoryLine notice={notice} onDone={() => setNotice(null)} /> : null}
    </div>
  );
}
