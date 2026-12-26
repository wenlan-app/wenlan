// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { howIWorkPageTitle } from "./memory/skills/howIWorkModel";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  getBackgroundAiEnabled,
  getOpenIn,
  getPageRevisions,
  globalShortcutStatus,
  listNewMaterial,
  listNoteProposals,
  listPendingRevisions,
  listShares,
  listSetAsideMaterial,
  restartDaemon,
  type Page,
  type PageHistoryItem,
  type SetAsideList,
  type SharedStatus,
} from "../lib/tauri";
import { acceleratorLabel } from "../lib/windowChrome";
import { useAskAiCommand } from "./memory/askAi/AskAiHint";
import { historyItemLabel, isTextChange } from "./memory/page/historyItems";
import { sharedWriter } from "./memory/sharing/sharing";
import { isKnowledgePage, listAllActivePages } from "./memory/pages/listAllPages";
import "./TrayPanel.css";

/** Sent by the native side each time the panel opens. */
export const TRAY_PANEL_OPENED_EVENT = "tray-panel-opened";
const TRAY_STATE_EVENT = "tray-state-changed";
const RECENT_LIMIT = 3;
const REVISION_LIMIT = 50;
/** How many pages' histories are read, at most, to find the recent ones. */
const HISTORY_READS = 24;

export type TrayDaemonState = "starting" | "up" | "down";

/** Where the main window goes; mirrors `tray_panel::TrayPanelTarget`. */
export type TrayPanelTarget =
  | { kind: "home" }
  | { kind: "page"; pageId: string }
  | { kind: "review" }
  | { kind: "search" };

const TRAY_STATE_BY_CODE: Record<number, TrayDaemonState> = { 0: "starting", 1: "up", 2: "down" };

function openMain(target: TrayPanelTarget) {
  return invoke("tray_panel_open_main", { target });
}

function useDaemonState(): TrayDaemonState {
  const [state, setState] = useState<TrayDaemonState>("starting");
  useEffect(() => {
    let alive = true;
    invoke<TrayDaemonState>("tray_panel_daemon_state")
      .then((value) => { if (alive) setState(value); })
      .catch(() => {});
    const unlisten = listen<number>(TRAY_STATE_EVENT, ({ payload }) => {
      setState(TRAY_STATE_BY_CODE[payload] ?? "starting");
    });
    return () => {
      alive = false;
      unlisten.then((f) => f());
    };
  }, []);
  return state;
}

/** "10:42" today, "Yesterday", or a short date. */
function whenLabel(ms: number, now: Date, locale: string, yesterday: string): string {
  const at = new Date(ms);
  if (Number.isNaN(at.getTime())) return "";
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  if (at.getTime() >= startOfToday) {
    return at.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit", hour12: false });
  }
  if (at.getTime() >= startOfToday - 86_400_000) return yesterday;
  return at.toLocaleDateString(locale, { month: "numeric", day: "numeric" });
}

export interface RecentPage {
  page: Page;
  /** The change that last wrote the text; absent when history has none. */
  change?: PageHistoryItem;
  /** When, in ms. */
  at: number;
}

/** The newest history entry that wrote the page's text: not a link rewrite,
 *  a move, or a new version of a source. The first version always counts. */
export function lastWritten(history: readonly PageHistoryItem[]): PageHistoryItem | undefined {
  const own = history
    .filter((item) => item.kind !== "source_update")
    .sort((a, b) => b.at - a.at || (b.version ?? 0) - (a.version ?? 0));
  return own.find((item) => item.kind === "restored" || item.restored_from != null || isTextChange(item)) ?? own[own.length - 1];
}

/** The pages whose text a person, an AI tool or Wenlan wrote last. Upkeep,
 *  such as a refreshed summary, moves `last_modified` too, so each page's own
 *  history says when it was written. It is never later than `last_modified`,
 *  so reading stops once no unread page could still be newer. */
export async function recentPages(
  pages: Page[],
  historyOf: (pageId: string) => Promise<readonly PageHistoryItem[]>,
  limit = RECENT_LIMIT,
): Promise<RecentPage[]> {
  const candidates = pages
    .filter(isKnowledgePage)
    .sort((a, b) => Date.parse(b.last_modified) - Date.parse(a.last_modified))
    .slice(0, HISTORY_READS);
  let found: RecentPage[] = [];
  for (let next = 0; next < candidates.length; next += limit) {
    const oldestShown = found[limit - 1]?.at ?? -Infinity;
    if (oldestShown >= Date.parse(candidates[next].last_modified)) break;
    const read = await Promise.all(candidates.slice(next, next + limit).map(async (page) => {
      const touched = Date.parse(page.last_modified);
      const change = lastWritten(await historyOf(page.id).catch(() => []));
      return { page, change, at: change ? Math.min(change.at * 1000, touched) : touched };
    }));
    found = [...found, ...read].sort((a, b) => b.at - a.at).slice(0, limit);
  }
  return found;
}

/** Who changed a page and how much, in the words page history uses. Null when
 *  nobody was recorded, so the row never guesses. */
export function changeLine(change: PageHistoryItem | undefined, t: TFunction, shares?: readonly SharedStatus[]): string | null {
  if (!change) return null;
  const unnamedMember = /^shared_(person|ai):/.test(change.edited_by ?? "") && !sharedWriter(change.edited_by, shares, t);
  if (change.kind === "restored" && unnamedMember) return t("pageHistory.restoredUnnamed");
  const who = historyItemLabel(t, change, shares);
  if (who === t("revisionLabel.writer.other")) return null;
  return isTextChange(change) ? `${who} · ${t("trayPanel.sentences", { count: change.changed_sentences ?? 0 })}` : who;
}

/** Pages with an AI edit waiting for the user's yes or no. */
export function pagesWithPendingEdits(
  revisions: { target_kind: string; target_source_id: string }[],
): number {
  return new Set(
    revisions.filter((item) => item.target_kind === "page").map((item) => item.target_source_id),
  ).size;
}

/** Vault notes with an AI change waiting for the user's yes or no. */
export function notesWithPendingEdits(proposals: { source_id: string; path: string }[]): number {
  return new Set(proposals.map((item) => `${item.source_id}\n${item.path}`)).size;
}

/** Items Automatic tried and set aside. It leaves them alone until they change
 *  or something new sits beside them, so nothing is due on them now. */
export function setAsideCount(list: SetAsideList | undefined): number {
  return new Set((list?.groups ?? []).flatMap((group) => group.items.map((item) => item.item_id))).size;
}

function PageIcon() {
  return (
    <svg className="tray-panel-icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" aria-hidden="true">
      <path d="M4 2h5l3 3v9H4z" />
      <path d="M9 2v3h3" />
    </svg>
  );
}

function SearchIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
      <circle cx="7" cy="7" r="4.8" />
      <path d="M10.6 10.6 14 14" />
    </svg>
  );
}

function CaptureIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinejoin="round" aria-hidden="true">
      <path d="M3 13l.7-3L10.8 2.9a1.4 1.4 0 0 1 2 0l.3.3a1.4 1.4 0 0 1 0 2L6 12.3z" />
    </svg>
  );
}

export default function TrayPanel() {
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const daemon = useDaemonState();
  const up = daemon === "up";
  const [restarting, setRestarting] = useState(false);
  const [now, setNow] = useState(() => new Date());
  const rootRef = useRef<HTMLDivElement>(null);

  const recent = useQuery({
    queryKey: ["tray-panel", "recent"],
    queryFn: async () => recentPages(await listAllActivePages(), async (id) => (await getPageRevisions(id)).history ?? []),
    enabled: up,
  });
  const shares = useQuery({ queryKey: ["tray-panel", "shares"], queryFn: listShares, enabled: up });
  const revisions = useQuery({
    queryKey: ["tray-panel", "revisions"],
    queryFn: () => listPendingRevisions(REVISION_LIMIT),
    enabled: up,
  });
  const noteProposals = useQuery({ queryKey: ["tray-panel", "note-proposals"], queryFn: () => listNoteProposals(), enabled: up });
  const automatic = useQuery({ queryKey: ["tray-panel", "steep-mode"], queryFn: () => getBackgroundAiEnabled(), enabled: up });
  const material = useQuery({ queryKey: ["tray-panel", "new-material"], queryFn: listNewMaterial, enabled: up });
  const setAside = useQuery({
    queryKey: ["tray-panel", "set-aside"],
    queryFn: listSetAsideMaterial,
    enabled: up && automatic.data === true,
  });

  // Only the app holds global shortcuts. Under the background helper's icon
  // this read fails, and the panel shows no keys.
  const shortcuts = useQuery({ queryKey: ["tray-panel", "shortcuts"], queryFn: globalShortcutStatus });
  const openIn = useQuery({ queryKey: ["tray-panel", "open-in"], queryFn: getOpenIn, enabled: up });
  const keysFor = (id: string) => {
    const shortcut = shortcuts.data?.active?.find((item) => item.id === id);
    return shortcut ? <kbd className="tray-panel-keys">{acceleratorLabel(shortcut.accelerator)}</kbd> : null;
  };

  // The panel's webview lives on while hidden; reread everything each time
  // it opens, so it never shows what was true an hour ago.
  useEffect(() => {
    const unlisten = listen(TRAY_PANEL_OPENED_EVENT, () => {
      setNow(new Date());
      void queryClient.invalidateQueries({ queryKey: ["tray-panel"] });
    });
    return () => { unlisten.then((f) => f()); };
  }, [queryClient]);

  useEffect(() => {
    if (up) setRestarting(false);
  }, [up]);

  // The window is as tall as its content.
  useEffect(() => {
    const node = rootRef.current;
    if (!node || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      void invoke("tray_panel_set_height", { height: Math.ceil(node.getBoundingClientRect().height) }).catch(() => {});
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") void invoke("tray_panel_hide");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const pendingEdits = pagesWithPendingEdits(revisions.data ?? []);
  const noteEdits = notesWithPendingEdits(noteProposals.data ?? []);
  const waiting = Math.max(0, (material.data?.total ?? 0) - (material.data?.held ?? 0));

  // Worded for the AI tool the user last used; null until the tools are read.
  const steepCommand = useAskAiCommand("steep");
  let steepLine: string | null = null;
  if (automatic.isSuccess && material.isSuccess) {
    if (automatic.data) {
      if (setAside.isSuccess) {
        const open = Math.max(0, waiting - setAsideCount(setAside.data));
        steepLine = open > 0 ? t("trayPanel.steepAutoWaiting", { count: open }) : t("trayPanel.steepAutoDone");
      }
    } else {
      if (waiting === 0) steepLine = t("trayPanel.steepOnDemandDone");
      else if (steepCommand !== null) steepLine = t("trayPanel.steepOnDemandReady", { count: waiting, command: steepCommand });
    }
  }

  const statusLabel = daemon === "up"
    ? t("trayPanel.running")
    : daemon === "down"
      ? t("trayPanel.stopped")
      : t("trayPanel.starting");

  const restart = () => {
    setRestarting(true);
    restartDaemon().catch(() => setRestarting(false));
  };

  return (
    <div ref={rootRef} className="tray-panel" data-testid="tray-panel">
      <div className="tray-panel-top">
        <span className={`tray-panel-dot tray-panel-dot--${daemon}`} aria-hidden="true" />
        <span className="tray-panel-title">{t("trayPanel.title")}</span>
        <span className="tray-panel-meta" data-testid="tray-panel-status">{statusLabel}</span>
      </div>

      {daemon === "down" ? (
        <div className="tray-panel-need tray-panel-need--danger" data-testid="tray-panel-daemon-down">
          <span className="tray-panel-need-text">{t("trayPanel.daemonDown")}</span>
          <button type="button" className="tray-panel-need-action" onClick={restart} disabled={restarting}>
            {restarting ? t("trayPanel.restarting") : t("trayPanel.restart")}
          </button>
        </div>
      ) : (
        <>
          <div className="tray-panel-actions">
            <button type="button" className="tray-panel-action" onClick={() => void openMain({ kind: "search" })}>
              <SearchIcon />
              <span className="tray-panel-action-text">{t("trayPanel.search")}</span>
              {/* The keys open the app's search; this row may open the browser. */}
              {openIn.isSuccess && openIn.data !== "web" && keysFor("toggle-search")}
            </button>
            <button
              type="button"
              className="tray-panel-action"
              onClick={() => {
                void invoke("tray_panel_hide")
                  .then(() => invoke("open_quick_capture", { placement: "bottom-right" }))
                  .catch(() => {});
              }}
            >
              <CaptureIcon />
              <span className="tray-panel-action-text">{t("trayPanel.quickCapture")}</span>
              {keysFor("quick-capture")}
            </button>
          </div>

          {(pendingEdits > 0 || noteEdits > 0) && (
            <div className="tray-panel-group">
              <div className="tray-panel-label">{t("trayPanel.needsYou")}</div>
              {pendingEdits > 0 && <div className="tray-panel-need" data-testid="tray-panel-needs-you">
                <span className="tray-panel-need-text">{t("trayPanel.revisions", { count: pendingEdits })}</span>
                <button type="button" className="tray-panel-need-action" onClick={() => void openMain({ kind: "review" })}>
                  {t("trayPanel.review")}
                </button>
              </div>}
              {/* The home lists each note, with the way to its Accept and Decline. */}
              {noteEdits > 0 && <div className="tray-panel-need" data-testid="tray-panel-note-suggestions">
                <span className="tray-panel-need-text">{t("trayPanel.noteSuggestions", { count: noteEdits })}</span>
                <button type="button" className="tray-panel-need-action" onClick={() => void openMain({ kind: "home" })}>
                  {t("trayPanel.review")}
                </button>
              </div>}
            </div>
          )}

          {up && recent.isSuccess && (
            <div className="tray-panel-group">
              <div className="tray-panel-label">{t("trayPanel.recent")}</div>
              {recent.data.length === 0 ? (
                <p className="tray-panel-quiet">{t("trayPanel.noPages")}</p>
              ) : (
                recent.data.map(({ page, change, at }) => {
                  const line = changeLine(change, t, shares.data);
                  const lineId = `tray-panel-change-${page.id}`;
                  return <button
                    key={page.id}
                    type="button"
                    className="tray-panel-row"
                    aria-label={t("trayPanel.openPage", { title: howIWorkPageTitle(page, t) })}
                    aria-describedby={line ? lineId : undefined}
                    onClick={() => void openMain({ kind: "page", pageId: page.id })}
                  >
                    <PageIcon />
                    <span className="tray-panel-row-text">
                      <span className="tray-panel-row-head">
                        <span className="tray-panel-row-title">{howIWorkPageTitle(page, t)}</span>
                        <span className="tray-panel-row-meta">
                          {whenLabel(at, now, i18n.language, t("trayPanel.yesterday"))}
                        </span>
                      </span>
                      {line && <span id={lineId} className="tray-panel-row-change">{line}</span>}
                    </span>
                  </button>;
                })
              )}
            </div>
          )}

          {steepLine && <p className="tray-panel-quiet tray-panel-steep" data-testid="tray-panel-steep">{steepLine}</p>}
        </>
      )}

      <div className="tray-panel-foot">
        <button type="button" className="tray-panel-btn tray-panel-btn--main" onClick={() => void openMain({ kind: "home" })}>
          {t("trayPanel.open")}
        </button>
        <button type="button" className="tray-panel-btn tray-panel-btn--small" onClick={() => void invoke("tray_panel_quit")}>
          {t("trayPanel.quit")}
        </button>
      </div>
    </div>
  );
}
