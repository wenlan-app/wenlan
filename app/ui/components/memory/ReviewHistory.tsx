// SPDX-License-Identifier: AGPL-3.0-only
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  getMemoryRevisions,
  getPageRevisions,
  listRecentChanges,
  type MemoryRevisionEntry,
  type PageChange,
  type PageChangeKind,
  type PageChangelogEntry,
} from "../../lib/tauri";
import { truncateReviewText } from "./ReviewDialog";
import { relativeMs, revisionSummary, revisionWriterLabel } from "./page/format";
import { isListedVersion } from "./page/historyItems";

const secondaryTextStyle: React.CSSProperties = {
  fontFamily: "var(--mem-font-body)",
  color: "var(--mem-text-secondary)",
};

/** Mirrors DistillReviewPanel's section-label recipe (not exported there). */
const sectionTitleStyle: React.CSSProperties = {
  margin: "0 0 10px",
  fontFamily: "var(--mem-font-body)",
  fontSize: "var(--mem-text-meta)",
  fontWeight: 600,
  letterSpacing: "0.08em",
  textTransform: "uppercase",
  color: "var(--mem-text-tertiary)",
  display: "flex",
  alignItems: "baseline",
  gap: 8,
};

/** Mirrors ReviewDialog's pane-label recipe (not exported there). */
const paneLabelStyle: React.CSSProperties = {
  fontFamily: "var(--mem-font-body)",
  fontSize: "var(--mem-text-meta)",
  letterSpacing: "0.08em",
  textTransform: "uppercase",
  color: "var(--mem-text-tertiary)",
  margin: "0 0 7px",
};

const itemSurfaceStyle: React.CSSProperties = {
  border: "1px solid var(--mem-border)",
  borderRadius: "var(--mem-r-8)",
  backgroundColor: "var(--mem-surface)",
};

/** Read-only rows navigate on click; hover feedback only, never a hint of action. */
const rowInteractiveClassName =
  "text-left transition-colors duration-150 hover:bg-[var(--mem-hover)] focus-visible:outline-2 focus-visible:outline-[var(--mem-accent-indigo)] focus-visible:outline-offset-2";

function ShimmerRow({ height = 38 }: { height?: number }) {
  return (
    <div
      aria-hidden="true"
      className="spine-indexing"
      style={{
        ...itemSurfaceStyle,
        backgroundColor: "var(--mem-detail-surface-raised)",
        height,
      }}
    />
  );
}

const CHANGE_GLYPH: Record<PageChangeKind, string> = {
  revised: "✎",
  merged: "⇄",
  created: "+",
  archived: "⌫",
  restored: "↺",
};

const CHANGE_TONE: Record<PageChangeKind, { color: string; background: string }> = {
  revised: {
    color: "var(--mem-accent-indigo)",
    background: "var(--mem-indigo-bg)",
  },
  merged: {
    color: "var(--mem-accent-warm)",
    background: "color-mix(in srgb, var(--mem-accent-warm) 15%, transparent)",
  },
  created: {
    color: "var(--mem-accent-sage)",
    background: "color-mix(in srgb, var(--mem-accent-sage) 15%, transparent)",
  },
  archived: {
    color: "var(--mem-text-secondary)",
    background: "color-mix(in srgb, var(--mem-text-secondary) 12%, transparent)",
  },
  restored: {
    color: "var(--mem-accent-sage)",
    background: "color-mix(in srgb, var(--mem-accent-sage) 15%, transparent)",
  },
};

function changeLabel(t: TFunction, kind: PageChangeKind): string {
  const keys = {
    revised: "review.changeRevised",
    merged: "review.changeMerged",
    created: "review.changeCreated",
    archived: "review.changeArchived",
    restored: "review.changeRestored",
  } as const;
  return t(keys[kind]);
}

function RecentRevisionRow({
  change,
  onClick,
}: {
  change: PageChange;
  onClick: (pageId: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const relativeLocale = i18n.language?.startsWith("zh") ? i18n.language : undefined;
  const tone = CHANGE_TONE[change.change_kind];
  return (
    <button
      type="button"
      onClick={() => onClick(change.page_id)}
      className={rowInteractiveClassName}
      style={{
        ...itemSurfaceStyle,
        display: "flex",
        alignItems: "center",
        gap: 8,
        width: "100%",
        padding: "10px 14px",
        cursor: "pointer",
        fontFamily: "var(--mem-font-body)",
      }}
    >
      <span aria-hidden="true" style={{ fontSize: 14, lineHeight: 1, color: tone.color }}>
        {CHANGE_GLYPH[change.change_kind]}
      </span>
      <span
        style={{
          flex: 1,
          minWidth: 0,
          overflow: "hidden",
          textOverflow: "ellipsis",
          whiteSpace: "nowrap",
          fontFamily: "var(--mem-font-heading)",
          fontSize: 14,
          fontWeight: 500,
          color: "var(--mem-text)",
        }}
      >
        {change.title}
      </span>
      <span
        style={{
          fontSize: "var(--mem-text-meta)",
          letterSpacing: "0.04em",
          borderRadius: "var(--mem-r-5)",
          padding: "2px 8px",
          color: tone.color,
          backgroundColor: tone.background,
          whiteSpace: "nowrap",
        }}
      >
        {changeLabel(t, change.change_kind)}
      </span>
      <span
        style={{
          fontFamily: "var(--mem-font-mono)",
          fontVariantNumeric: "tabular-nums",
          fontSize: "var(--mem-text-meta)",
          color: "var(--mem-text-tertiary)",
          whiteSpace: "nowrap",
        }}
      >
        {relativeMs(change.changed_at_ms, relativeLocale)}
      </span>
    </button>
  );
}

/** The wiki's changelog — proof that revisions happen, even while the pending
 * queue is empty. Always renders; read-only, no retry affordance on error
 * (the panel-level Refresh already covers it). */
export function RecentRevisionsSection({
  onPageClick,
}: {
  onPageClick: (pageId: string) => void;
}) {
  const { t } = useTranslation();
  const query = useQuery({
    queryKey: ["recent-changes"],
    queryFn: () => listRecentChanges(8),
    staleTime: 60_000,
  });
  const changes = query.data ?? [];

  return (
    <section>
      <h2 style={sectionTitleStyle}>{t("review.sectionRecentRevisions")}</h2>
      <div className="grid gap-2.5">
        {query.isLoading ? (
          <>
            <ShimmerRow />
            <ShimmerRow />
            <ShimmerRow />
          </>
        ) : query.isError ? (
          <p style={{ ...secondaryTextStyle, margin: 0, fontSize: "var(--mem-text-meta)" }}>
            {t("review.recentRevisionsFailed")}
          </p>
        ) : changes.length === 0 ? (
          <p style={{ ...secondaryTextStyle, margin: 0, fontSize: "var(--mem-text-meta)" }}>
            {t("review.recentRevisionsEmpty")}
          </p>
        ) : (
          changes.map((change) => (
            <RecentRevisionRow
              key={`${change.page_id}-${change.changed_at_ms}`}
              change={change}
              onClick={onPageClick}
            />
          ))
        )}
      </div>
      <p style={{ ...secondaryTextStyle, margin: "8px 0 0", fontSize: "var(--mem-text-meta)" }}>
        {t("review.recentRevisionsHint")}
      </p>
    </section>
  );
}

function MemoryRevisionRow({
  entry,
  onClick,
}: {
  entry: MemoryRevisionEntry;
  onClick: (sourceId: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const relativeLocale = i18n.language?.startsWith("zh") ? i18n.language : undefined;
  // Only the most recent prior version (depth 1) carries a preview line —
  // deeper entries stay single-line so the chain doesn't overwhelm the diff.
  const preview =
    entry.depth === 1 ? truncateReviewText(entry.content_preview, 80) : null;
  return (
    <button
      type="button"
      onClick={() => onClick(entry.source_id)}
      className={rowInteractiveClassName}
      style={{
        ...itemSurfaceStyle,
        display: "grid",
        gap: 4,
        width: "100%",
        padding: "8px 12px",
        cursor: "pointer",
        fontFamily: "var(--mem-font-body)",
      }}
    >
      <span style={{ display: "flex", alignItems: "center", gap: 8 }}>
        <span
          style={{
            flex: 1,
            minWidth: 0,
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
            fontSize: "var(--mem-text-meta)",
            color: "var(--mem-text-secondary)",
          }}
        >
          {entry.title}
        </span>
        {entry.supersede_mode === "protected_revision" && (
          <span
            style={{
              fontSize: "var(--mem-text-meta)",
              letterSpacing: "0.04em",
              borderRadius: "var(--mem-r-5)",
              padding: "1px 7px",
              color: "var(--mem-accent-warm)",
              backgroundColor: "color-mix(in srgb, var(--mem-accent-warm) 15%, transparent)",
              whiteSpace: "nowrap",
            }}
          >
            {t("review.historyProtected")}
          </span>
        )}
        <span
          style={{
            fontFamily: "var(--mem-font-mono)",
            fontVariantNumeric: "tabular-nums",
            fontSize: "var(--mem-text-meta)",
            color: "var(--mem-text-tertiary)",
            whiteSpace: "nowrap",
          }}
        >
          {relativeMs(entry.last_modified * 1000, relativeLocale)}
        </span>
      </span>
      {preview && (
        <span
          style={{
            fontSize: "var(--mem-text-meta)",
            lineHeight: 1.4,
            color: "var(--mem-text-tertiary)",
          }}
        >
          {preview}
        </span>
      )}
    </button>
  );
}

/** One prior version of the page a revision card proposes to rewrite. */
function PageRevisionRow({ entry }: { entry: PageChangelogEntry }) {
  const { t, i18n } = useTranslation();
  const relativeLocale = i18n.language?.startsWith("zh") ? i18n.language : undefined;
  const summary = revisionSummary(t, entry, i18n.language);
  return (
    <div
      style={{
        ...itemSurfaceStyle,
        display: "grid",
        gap: 4,
        width: "100%",
        padding: "8px 12px",
        fontFamily: "var(--mem-font-body)",
      }}
    >
      <span style={{ display: "flex", alignItems: "baseline", gap: 8 }}>
        <span
          style={{
            fontFamily: "var(--mem-font-mono)",
            fontSize: "var(--mem-text-meta)",
            fontWeight: 600,
            color: "var(--mem-accent-page)",
          }}
        >
          {`v${entry.version}`}
        </span>
        <span
          style={{
            flex: 1,
            minWidth: 0,
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
            fontSize: "var(--mem-text-meta)",
            color: "var(--mem-text-secondary)",
          }}
        >
          {revisionWriterLabel(t, entry.edited_by, entry.agent, entry.char_delta)}
        </span>
        <span
          style={{
            fontFamily: "var(--mem-font-mono)",
            fontSize: "var(--mem-text-meta)",
            color: "var(--mem-text-tertiary)",
          }}
        >
          {relativeMs(entry.at * 1000, relativeLocale)}
        </span>
      </span>
      {summary && (
        <span
          style={{
            fontSize: "var(--mem-text-meta)",
            lineHeight: 1.4,
            color: "var(--mem-text-tertiary)",
          }}
        >
          {truncateReviewText(summary, 80)}
        </span>
      )}
    </div>
  );
}

/** The page twin of {@link MemoryRevisionChain}.
 *
 * A page card's target is a page, so the memory revision chain has nothing to
 * walk for it — asking `/api/memory/{id}/revisions` about a page id is a
 * guaranteed 404. This reads the page's own changelog instead, and follows the
 * same garnish rule: nothing on error, nothing on an empty changelog. Rows are
 * not clickable because a page version is not a separate row to open; the
 * version the human is deciding about is the diff above. */
export function PageRevisionChain({ pageId }: { pageId: string | null }) {
  const { t } = useTranslation();
  const query = useQuery({
    queryKey: ["page-revisions", pageId],
    queryFn: () => getPageRevisions(pageId as string),
    enabled: pageId != null,
    staleTime: 60_000,
  });

  if (pageId == null) return null;
  if (query.isError) return null;

  if (query.isLoading) {
    return (
      <div style={{ marginTop: 18 }}>
        <ShimmerRow height={34} />
      </div>
    );
  }

  const entries = (query.data?.entries ?? []).filter(isListedVersion).sort(
    (a, b) => b.version - a.version,
  );
  if (entries.length === 0) return null;

  return (
    <div style={{ marginTop: 18 }}>
      <p style={{ ...paneLabelStyle, fontVariantNumeric: "tabular-nums" }}>
        {t("review.historyLabel", { count: entries.length })}
      </p>
      <div className="grid gap-1.5">
        {entries.map((entry) => (
          <PageRevisionRow key={`${entry.version}-${entry.at}`} entry={entry} />
        ))}
      </div>
    </div>
  );
}

/** Beneath a revision card's diff: proof the memory itself carries history.
 * Garnish, not decision — omits entirely on error or an empty chain rather
 * than compete with the accept/dismiss choice above it. */
export function MemoryRevisionChain({
  sourceId,
  onOpenMemory,
}: {
  sourceId: string | null;
  onOpenMemory: (sourceId: string) => void;
}) {
  const { t } = useTranslation();
  const query = useQuery({
    queryKey: ["memory-revisions", sourceId],
    queryFn: () => getMemoryRevisions(sourceId as string),
    enabled: sourceId != null,
    staleTime: 60_000,
  });

  if (sourceId == null) return null;
  if (query.isError) return null;

  if (query.isLoading) {
    return (
      <div style={{ marginTop: 18 }}>
        <ShimmerRow height={34} />
      </div>
    );
  }

  const entries = query.data?.entries ?? [];
  const chainDepth = query.data?.chain_depth ?? 0;
  if (chainDepth <= 1 && entries.length === 0) return null;

  return (
    <div style={{ marginTop: 18 }}>
      <p style={{ ...paneLabelStyle, fontVariantNumeric: "tabular-nums" }}>
        {t("review.historyLabel", { count: entries.length })}
      </p>
      <div className="grid gap-1.5">
        {entries.map((entry) => (
          <MemoryRevisionRow key={entry.source_id} entry={entry} onClick={onOpenMemory} />
        ))}
      </div>
    </div>
  );
}
