// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { howIWorkPageTitle } from "./memory/skills/howIWorkModel";
import { Brain } from "@phosphor-icons/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  getActivity,
  getMemoryStats,
  getOpenIn,
  globalShortcutStatus,
  listNoteProposals,
  listPendingRevisions,
  restartDaemon,
  type Page,
} from "../lib/tauri";
import { acceleratorLabel } from "../lib/windowChrome";
import { relativeMs } from "./memory/page/format";
import { isKnowledgePage, listAllActivePages } from "./memory/pages/listAllPages";
import "./TrayPanel.css";

/** Sent by the native side each time the panel opens. */
export const TRAY_PANEL_OPENED_EVENT = "tray-panel-opened";
const TRAY_STATE_EVENT = "tray-state-changed";
const RECENT_LIMIT = 3;
const REVISION_LIMIT = 50;
export type TrayDaemonState = "starting" | "up" | "down";

/** Where the main window goes; mirrors `tray_panel::TrayPanelTarget`. */
export type TrayPanelTarget =
  | { kind: "home" }
  | { kind: "page"; pageId: string }
  | { kind: "review" }
  | { kind: "search" }
  | { kind: "memories" }
  | { kind: "activity" };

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

/** When a page last changed, said so it explains itself: "5 min. ago" for
 *  today or the last hour, "Yesterday", or a short date. */
function whenLabel(iso: string, now: Date, locale: string, yesterday: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return "";
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  if (at.getTime() >= Math.min(startOfToday, now.getTime() - 3_600_000)) return relativeMs(at.getTime(), locale);
  if (at.getTime() >= startOfToday - 86_400_000) return yesterday;
  return at.toLocaleDateString(locale, { month: "numeric", day: "numeric" });
}

/** "No page changes since yesterday", or since a date. */
function stalledLabel(since: number, now: Date, locale: string, t: TFunction): string {
  const at = new Date(since * 1000);
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  return at.getTime() >= startOfToday - 86_400_000
    ? t("trayPanel.stalledSinceYesterday")
    : t("trayPanel.stalledSince", { date: at.toLocaleDateString(locale, { month: "short", day: "numeric" }) });
}

/** The most recently changed pages a person or Wenlan wrote. */
export function recentPages(pages: Page[], limit = RECENT_LIMIT): Page[] {
  return pages
    .filter(isKnowledgePage)
    .sort((a, b) => Date.parse(b.last_modified) - Date.parse(a.last_modified))
    .slice(0, limit);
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

  const pages = useQuery({ queryKey: ["tray-panel", "pages"], queryFn: listAllActivePages, enabled: up });
  const memories = useQuery({ queryKey: ["tray-panel", "memories"], queryFn: getMemoryStats, enabled: up });
  const activity = useQuery({ queryKey: ["tray-panel", "activity"], queryFn: getActivity, enabled: up });
  const revisions = useQuery({
    queryKey: ["tray-panel", "revisions"],
    queryFn: () => listPendingRevisions(REVISION_LIMIT),
    enabled: up,
  });
  const noteProposals = useQuery({ queryKey: ["tray-panel", "note-proposals"], queryFn: () => listNoteProposals(), enabled: up });

  // Only the app holds global shortcuts, so under the background helper's
  // icon the panel shows no keys.
  const shortcuts = useQuery({ queryKey: ["tray-panel", "shortcuts"], queryFn: globalShortcutStatus });
  const openIn = useQuery({ queryKey: ["tray-panel", "open-in"], queryFn: getOpenIn, enabled: up });
  const keysFor = (id: string) => {
    const shortcut = shortcuts.data?.active?.find((item) => item.id === id);
    return shortcut ? acceleratorLabel(shortcut.accelerator) : null;
  };
  // The search keys open the app's search; the row may open the browser.
  const searchKeys = openIn.isSuccess && openIn.data !== "web" ? keysFor("toggle-search") : null;
  const captureKeys = keysFor("quick-capture");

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

  const recent = useMemo(() => recentPages(pages.data ?? []), [pages.data]);
  const stalled = activity.data?.pages_stalled;
  const savedToday = memories.data?.saved_today ?? 0;
  const pendingEdits = pagesWithPendingEdits(revisions.data ?? []);
  const noteEdits = notesWithPendingEdits(noteProposals.data ?? []);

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
              {searchKeys && <kbd className="tray-panel-keys">{searchKeys}</kbd>}
            </button>
            <button
              type="button"
              className="tray-panel-capture"
              title={t("trayPanel.quickCapture")}
              aria-label={[t("trayPanel.quickCapture"), captureKeys].filter(Boolean).join(" ")}
              onClick={() => {
                void invoke("tray_panel_hide")
                  .then(() => invoke("open_quick_capture", { placement: "bottom-right" }))
                  .catch(() => {});
              }}
            >
              <CaptureIcon />
              {/* Without its keys the pencil alone would not say what it does. */}
              {captureKeys ? <kbd className="tray-panel-keys">{captureKeys}</kbd> : t("trayPanel.quickCapture")}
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

          {up && stalled && (
            <div className="tray-panel-need" data-testid="tray-panel-stalled">
              <span className="tray-panel-need-text">
                {stalledLabel(stalled.since, now, i18n.language, t)}
              </span>
              <button type="button" className="tray-panel-need-action" onClick={() => void openMain({ kind: "activity" })}>
                {t("trayPanel.seeWhy")}
              </button>
            </div>
          )}

          {up && pages.isSuccess && (
            <div className="tray-panel-group">
              <div className="tray-panel-label">{t("trayPanel.recent")}</div>
              {recent.length === 0 ? (
                <p className="tray-panel-quiet">{t("trayPanel.noPages")}</p>
              ) : (
                recent.map((page) => (
                  <button
                    key={page.id}
                    type="button"
                    className="tray-panel-row"
                    aria-label={t("trayPanel.openPage", { title: howIWorkPageTitle(page, t) })}
                    onClick={() => void openMain({ kind: "page", pageId: page.id })}
                  >
                    <PageIcon />
                    <span className="tray-panel-row-title">{howIWorkPageTitle(page, t)}</span>
                    <span className="tray-panel-row-meta">
                      {whenLabel(page.last_modified, now, i18n.language, t("trayPanel.yesterday"))}
                    </span>
                  </button>
                ))
              )}
              {savedToday > 0 && (
                <button type="button" className="tray-panel-row" onClick={() => void openMain({ kind: "memories" })}>
                  <Brain className="tray-panel-icon" aria-hidden="true" />
                  <span className="tray-panel-row-title">{t("trayPanel.memoriesToday", { count: savedToday })}</span>
                </button>
              )}
            </div>
          )}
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
