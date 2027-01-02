// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useMemo, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { getPageRevisions, getPageVersion, type PageHistoryItem, type SharedStatus } from "../../../lib/tauri";
import { Button } from "../settings/primitives";
import { historyItemLabel, historyItemQuote } from "./historyItems";
import { PageChangeView } from "./PageChangeView";
import "./BasisDiffDialog.css";

interface HistoryChangeDialogProps {
  pageId: string;
  /** The history entry the person opened. Matched by kind, version and source. */
  item: PageHistoryItem;
  onClose: () => void;
  /** Names the member behind a change taken from a shared folder. */
  shares?: readonly SharedStatus[];
  /** Shown beside Close, such as a way back to the text before the change. */
  action?: ReactNode;
  /** Read only the versions before `item.first_version` (else `item.version`) and `item.version`, for an entry with no history beside it. */
  exact?: boolean;
  /** The title, when the opener already names who made the change: the page line's writer. */
  title?: string;
  /** The page's name, when the dialog opens away from the page, as from Activity. */
  pageTitle?: string;
  /** The page's version now. The entry's text is then shown against the page as it is, not against what came before it. */
  againstNow?: number;
}

function sameItem(a: PageHistoryItem, b: PageHistoryItem): boolean {
  return a.kind === b.kind
    && a.at === b.at
    && (a.version ?? null) === (b.version ?? null)
    && (a.source?.page_id ?? null) === (b.source?.page_id ?? null)
    && (a.source?.version ?? null) === (b.source?.version ?? null);
}

/**
 * The text before and after one change. An edit compares with the version
 * exactly before it, saves listed as one change counting from their first; a
 * source's new version compares with that source's version before it in the
 * same history. `before` is null when no earlier text is kept.
 */
export function historyTexts(
  history: readonly PageHistoryItem[],
  item: PageHistoryItem,
): { before: string | null; after: string | null } {
  const index = history.findIndex((candidate) => sameItem(candidate, item));
  const found = index >= 0 ? history[index] : item;
  // What came before goes by version, highest first: the list is in time order, and computers' clocks can disagree.
  const versionOf = (entry: PageHistoryItem) => (entry.kind === "source_update" ? entry.source?.version : entry.version) ?? 0;
  const older = index >= 0
    ? history.filter((entry) => versionOf(entry) < versionOf(found)).sort((a, b) => versionOf(b) - versionOf(a))
    : [];
  if (found.kind === "source_update") {
    const previous = older.find((candidate) =>
      candidate.kind === "source_update" && candidate.source?.page_id === found.source?.page_id);
    return { before: previous?.source?.text ?? null, after: found.source?.text ?? null };
  }
  // A history with a gap has no earlier text: an older version is never stood in for the missing one.
  const wanted = (found.first_version ?? found.version ?? 0) - 1;
  const previous = older.find((candidate) => candidate.kind !== "source_update" && candidate.version === wanted);
  return { before: previous?.text ?? null, after: found.text ?? null };
}

/** What one entry of the page's history changed (docs/ux/spec.md, UX-HIST-2). */
export function HistoryChangeDialog({ pageId, item, onClose, shares, action, title, pageTitle, againstNow, exact: exactBefore = false }: HistoryChangeDialogProps) {
  const { t, i18n } = useTranslation();
  const titleId = useId();
  const panelRef = useRef<HTMLDivElement>(null);
  const textRef = useRef<HTMLDivElement>(null);
  const exact = exactBefore || againstNow != null;
  const historyQuery = useQuery({
    queryKey: ["page-revisions-text", pageId],
    queryFn: () => getPageRevisions(pageId, true),
    staleTime: 30_000,
    retry: false,
    enabled: !exact,
  });
  // A run of saves compares from before its first save.
  const firstVersion = item.first_version ?? item.version!;
  const versionsQuery = useQuery({
    queryKey: ["page-version-texts", pageId, againstNow ?? firstVersion - 1, item.version],
    // Version 1 has nothing before it.
    queryFn: async () => ({
      before: againstNow == null && firstVersion === 1 ? "" : await getPageVersion(pageId, againstNow ?? firstVersion - 1),
      after: await getPageVersion(pageId, item.version!),
    }),
    staleTime: 30_000,
    retry: false,
    enabled: exact,
  });
  const textsQuery = exact ? versionsQuery : historyQuery;

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    panelRef.current?.focus();
    return () => previous?.focus?.();
  }, []);

  const listed = useMemo(() => {
    if (exact) return versionsQuery.data ?? null;
    return historyQuery.data ? historyTexts(historyQuery.data.history ?? [], item) : null;
  }, [exact, versionsQuery.data, historyQuery.data, item]);
  // The list drops older entries, but every version is kept: when the one
  // exactly before this change is not listed, its text is read by its number.
  const changedPageId = item.kind === "source_update" ? item.source?.page_id : pageId;
  const versionBefore = (item.kind === "source_update" ? item.source?.version ?? 0 : firstVersion) - 1;
  const unlistedQuery = useQuery({
    queryKey: ["page-version-text", changedPageId, versionBefore],
    queryFn: () => getPageVersion(changedPageId!, versionBefore),
    staleTime: 30_000,
    retry: false,
    // Wenlan is on this computer: no network is needed.
    networkMode: "always",
    enabled: !exact && !!changedPageId && versionBefore > 0 && listed?.after != null && listed.before == null,
  });
  // A version that is gone reads as unavailable; any other failure can be tried again.
  // A team's server answers a member "page not found" for a version it no longer lists.
  const unlistedGone = (unlistedQuery.error as { status?: number } | null)?.status === 404
    || /page (version )?not found|returned 404\b/u.test(String(unlistedQuery.error));
  const unlistedFailed = !exact && listed?.before == null && unlistedQuery.isError && !unlistedGone;
  const texts = listed && { before: listed.before ?? unlistedQuery.data ?? null, after: listed.after };

  // A long page opens at the start of its first change, not at its top; when that change is taller than the view,
  // its first changed word comes into view too. Struck-through text the change left alone is also a <del>, so the
  // word is looked for inside the change. It runs once per change opened: the opener draws the same change again
  // as a new object, and that must not move the reader.
  const before = texts?.before;
  const after = texts?.after;
  useEffect(() => {
    const text = textRef.current;
    const change = text?.querySelector("[data-page-change]");
    (change ?? text)?.scrollIntoView?.({ block: "start" });
    change?.querySelector("ins, del")?.scrollIntoView?.({ block: "nearest" });
  }, [item.version, before, after]);

  let body;
  if (textsQuery.isPending || unlistedQuery.isLoading) {
    body = <p className="basis-diff__status" role="status">{t("pageHistory.loading")}</p>;
  } else if (textsQuery.isError || unlistedFailed) {
    // Asks again: the query runs its reads anew. The dialog keeps the focus,
    // since the button leaves once the change shows, so Escape still closes it.
    body = <p className="basis-diff__status" role="alert">
      {t("pageHistory.error")}{" "}
      <Button variant="secondary" onClick={() => { panelRef.current?.focus(); void (textsQuery.isError ? textsQuery : unlistedQuery).refetch(); }}>{t("pageHistory.retry")}</Button>
    </p>;
  } else if (texts?.after == null) {
    body = <p className="basis-diff__status" role="status">{t("pageHistory.notKept")}</p>;
  } else if (texts.before == null) {
    body = <>
      <p className="basis-diff__status">{t(item.version === 1 ? "pageHistory.firstVersion" : "pageHistory.noEarlier")}</p>
      <div className="basis-diff__text" data-testid="history-change-text">{texts.after}</div>
    </>;
  } else {
    body = <div className="basis-diff__text" data-testid="history-change-text" ref={textRef}>
      <PageChangeView before={texts.before} after={texts.after} beside={againstNow != null} />
    </div>;
  }

  let when = "";
  try {
    when = new Date(item.at * 1000).toLocaleString(i18n.language, { dateStyle: "medium", timeStyle: "short" });
  } catch {
    when = new Date(item.at * 1000).toISOString();
  }

  return createPortal(
    <div
      className="basis-diff-backdrop"
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        ref={panelRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="basis-diff-panel"
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            onClose();
          }
          if (event.key !== "Tab") return;
          // Focus wraps inside the dialog both ways.
          const focusable = event.currentTarget.querySelectorAll<HTMLElement>(
            "button:not(:disabled), input:not(:disabled), [href], select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex='-1'])",
          );
          const first = focusable[0];
          const last = focusable[focusable.length - 1];
          const active = document.activeElement;
          if (event.shiftKey ? active === first || active === event.currentTarget : active === last) {
            event.preventDefault();
            (event.shiftKey ? last : first)?.focus();
          }
        }}
      >
        <h2 id={titleId} className="basis-diff__title">{title ?? historyItemLabel(t, item, shares)}</h2>
        <p className="basis-diff__versions">{pageTitle ? `${pageTitle} · ${when}` : when}</p>
        {againstNow != null && <p className="basis-diff__versions">{t("pageHistory.againstNow")}</p>}
        {historyItemQuote(item) && (
          <p className="basis-diff__versions">{t("pageHistory.yourWords", { quote: historyItemQuote(item) })}</p>
        )}
        {body}
        <div className="basis-diff__actions">
          {action}
          <Button variant="secondary" onClick={onClose}>{t("pageHistory.close")}</Button>
        </div>
      </div>
    </div>,
    document.body,
  );
}

export default HistoryChangeDialog;
