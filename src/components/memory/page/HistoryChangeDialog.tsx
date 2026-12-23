// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { getPageRevisions, type PageChangelogEntry, type PageHistoryItem, type SharedStatus } from "../../../lib/tauri";
import { diffWords } from "../../../lib/wordDiff";
import ContentRenderer from "../ContentRenderer";
import MarkdownDiff from "../MarkdownDiff";
import { DEL_STYLE, INS_STYLE } from "../ReviewDialog";
import { Button } from "../settings/primitives";
import { historyItemLabel, historyItemQuote, isTextChange } from "./historyItems";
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
  /** The version last opened: the change compares with that text, when it is kept. */
  since?: number;
}

function sameItem(a: PageHistoryItem, b: PageHistoryItem): boolean {
  return a.kind === b.kind
    && a.at === b.at
    && (a.version ?? null) === (b.version ?? null)
    && (a.source?.page_id ?? null) === (b.source?.page_id ?? null)
    && (a.source?.version ?? null) === (b.source?.version ?? null);
}

/**
 * The text before and after one change. An edit compares with the edit just
 * before it; a source's new version compares with that source's version
 * before it in the same history; with `since`, an edit compares with the
 * text at that version (from the changelog when the history groups it into
 * one row), else with the nearest earlier edit. `before` is null when no
 * earlier text is kept.
 */
export function historyTexts(
  history: readonly PageHistoryItem[],
  item: PageHistoryItem,
  since?: number,
  entries: readonly PageChangelogEntry[] = [],
): { before: string | null; after: string | null } {
  const index = history.findIndex((candidate) => sameItem(candidate, item));
  const found = index >= 0 ? history[index] : item;
  // Newest first, so what came before sits later in the list.
  const older = index >= 0 ? history.slice(index + 1) : [];
  if (found.kind === "source_update") {
    const previous = older.find((candidate) =>
      candidate.kind === "source_update" && candidate.source?.page_id === found.source?.page_id);
    return { before: previous?.source?.text ?? null, after: found.source?.text ?? null };
  }
  // The text at the version last opened, when it is kept (grouped saves are one row, but the changelog keeps the text of each version);
  // else the nearest earlier version that changed the text and is kept. Never one at or after the change: a version is not compared with itself.
  const opened = since != null && found.version != null && since < found.version
    ? [...entries, ...history.filter((candidate) => candidate.kind !== "source_update")]
      .find((candidate) => candidate.version === since && candidate.text != null)
    : undefined;
  const previous = opened ?? history
    .filter((candidate) => candidate.kind !== "source_update" && candidate.text != null && candidate.version != null
      && candidate.version < (found.version ?? Infinity) && isTextChange(candidate))
    .sort((a, b) => (b.version ?? 0) - (a.version ?? 0))[0];
  return { before: previous?.text ?? null, after: found.text ?? null };
}

/** What one entry of the page's history changed (docs/ux/spec.md, UX-HIST-2). */
export function HistoryChangeDialog({ pageId, item, onClose, shares, action, since }: HistoryChangeDialogProps) {
  const { t, i18n } = useTranslation();
  const titleId = useId();
  const panelRef = useRef<HTMLDivElement>(null);
  const textRef = useRef<HTMLDivElement>(null);
  const [showAll, setShowAll] = useState(false);
  const [shown, setShown] = useState(0);
  const [changeCount, setChangeCount] = useState(0);
  const textsQuery = useQuery({
    queryKey: ["page-revisions-text", pageId],
    queryFn: () => getPageRevisions(pageId, true),
    staleTime: 30_000,
    retry: false,
  });

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    panelRef.current?.focus();
    return () => previous?.focus?.();
  }, []);

  const texts = useMemo(
    () => (textsQuery.data ? historyTexts(textsQuery.data.history ?? [], item, since, textsQuery.data.entries) : null),
    [textsQuery.data, item, since],
  );
  const segments = useMemo(
    () => (texts?.after != null && texts.before != null ? diffWords(texts.before, texts.after) : []),
    [texts],
  );

  // The first changed mark of each changed block, in reading order: the places "Next change" goes to. A long block, such as code, is
  // reached at its first change, not at its middle.
  const changeMarks = () => {
    const seen = new Set<Element>();
    return Array.from(textRef.current?.querySelectorAll("ins[data-diff], del[data-diff]") ?? []).filter((mark) => {
      const block = mark.closest("p, li, h1, h2, h3, h4, h5, h6, pre, tr") ?? mark;
      if (seen.has(block)) return false;
      seen.add(block);
      return true;
    });
  };
  // A long page opens at its first change, not at its top.
  useEffect(() => {
    const marks = changeMarks();
    setChangeCount(marks.length);
    setShown(0);
    marks[0]?.scrollIntoView?.({ block: "center" });
  }, [texts]);
  const fold = useMemo(
    () => (showAll ? undefined : { label: t("pageHistory.unchangedFold"), onShow: () => setShowAll(true) }),
    [showAll, t],
  );

  let body;
  if (textsQuery.isPending) {
    body = <p className="basis-diff__status" role="status">{t("pageHistory.loading")}</p>;
  } else if (textsQuery.isError) {
    body = <p className="basis-diff__status" role="alert">{t("pageHistory.error")}</p>;
  } else if (texts?.after == null) {
    body = <p className="basis-diff__status" role="status">{t("pageHistory.notKept")}</p>;
  } else if (texts.before == null) {
    body = <>
      <p className="basis-diff__status">{t(item.version === 1 ? "pageHistory.firstVersion" : "pageHistory.noEarlier")}</p>
      <div className="basis-diff__text" data-testid="history-change-text" style={{ whiteSpace: "normal" }}>
        <ContentRenderer content={texts.after} variant="detail" />
      </div>
    </>;
  } else {
    const changed = segments.some((segment) => segment.kind !== "same");
    body = <div className="basis-diff__text" data-testid="history-change-text" ref={textRef} style={{ whiteSpace: "normal" }}>
      {changed
        ? <MarkdownDiff before={texts.before} after={texts.after} side="unified" insStyle={INS_STYLE} delStyle={DEL_STYLE} fold={fold} />
        : t("pageHistory.noTextChange")}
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
        }}
      >
        <h2 id={titleId} className="basis-diff__title">{historyItemLabel(t, item, shares)}</h2>
        <p className="basis-diff__versions">{when}</p>
        {historyItemQuote(item) && (
          <p className="basis-diff__versions">{t("pageHistory.yourWords", { quote: historyItemQuote(item) })}</p>
        )}
        {body}
        <div className="basis-diff__actions">
          {changeCount > 1 && <>
            <span className="basis-diff__versions" style={{ alignSelf: "center" }}>{t("pageHistory.changeCount", { current: shown + 1, total: changeCount })}</span>
            <Button variant="secondary" onClick={() => {
              const next = (shown + 1) % changeCount;
              setShown(next);
              changeMarks()[next]?.scrollIntoView?.({ block: "center" });
            }}>{t("pageHistory.nextChange")}</Button>
          </>}
          {action}
          <Button variant="secondary" onClick={onClose}>{t("pageHistory.close")}</Button>
        </div>
      </div>
    </div>,
    document.body,
  );
}

export default HistoryChangeDialog;
