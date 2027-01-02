// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useState, type ReactNode } from "react";
import { PageIcon } from "../assets/PageIcon";
import { useTranslation } from "react-i18next";
import type {
  BasisRef,
  CodeBasisRef,
  MemoryItem,
  PageChangelogEntry,
  PageCitation,
  PageHistoryItem,
  PageLinkInbound,
  PageSourceWithMemory,
  SharedStatus,
} from "../../../lib/tauri";
import type { CitationState } from "../../../lib/pageCitations";
import { basisCountLabel, prettyAgent, relativeMs, revisionSummary } from "./format";
import { sourceLocatorLabel } from "../sources/sourcePresentation";
import PageInfoCode from "./PageInfoCode";
import PageInfoNotes from "./PageInfoNotes";
import { HistoryChangeDialog } from "./HistoryChangeDialog";
import { PutBackButton } from "./PutBackButton";
import { useTeamAccess } from "../../../web/teamAccess";
import { entryForItem, historyItemLabel, historyItemQuote, historyRows } from "./historyItems";
import "./NoteInfo.css";

interface PageInfoProps {
  /** Render inside PageDetail's single expandable information section. */
  embedded?: boolean;
  sourceCount: number;
  selectionImpacts?: { reason: "selection_removed" | "disconnected" | "unknown"; titles: string[]; unavailable: boolean }[];
  sources: PageSourceWithMemory[] | undefined;
  inbound: PageLinkInbound[];
  revisions: PageChangelogEntry[];
  /** The page's one history (UX-HIST-1): edits plus new versions of the pages it relies on. */
  history?: PageHistoryItem[];
  revisionsLoading?: boolean;
  revisionsError?: boolean;
  onRetryRevisions?: () => void;
  citations: PageCitation[] | undefined;
  citationState: CitationState;
  onMemoryClick: (sourceId: string) => void;
  onPageClick?: (pageId: string) => void;
  /** Notes this note relies on. With the handlers below, the group can be edited. */
  currentPageId?: string;
  currentSpace?: string | null;
  /** An archived page takes no save, so its history offers no way back. */
  archived?: boolean;
  basis?: readonly BasisRef[];
  onMarkBasis?: (pageId: string) => Promise<boolean>;
  onUnmarkBasis?: (pageId: string) => void;
  /** The lines of code this note relies on, and a way to stop relying on one. */
  codeBasis?: readonly CodeBasisRef[];
  onUnmarkCodeBasis?: (row: CodeBasisRef) => void;
  /** "Update from sources", shown with the sources it rebuilds the page from. */
  sourcesAction?: ReactNode;
  /** Names the member behind each change taken from a shared folder. */
  shares?: readonly SharedStatus[];
  /** Opens this version's change once it is in the history ("See mine"). */
  openVersion?: number | null;
  onOpenedVersion?: () => void;
}

// Content chips already carry per-claim provenance; inside this panel the
// long lists stay capped so the unique sections read without scrolling.
const SOURCES_SHOWN = 5;
const REVISIONS_SHOWN = 3;

const showAllStyle = {
  fontFamily: "var(--mem-font-mono)",
  fontSize: "10px",
  color: "var(--mem-text-secondary)",
  cursor: "pointer",
  padding: "4px 2px",
  background: "none",
  border: "none",
  textAlign: "left",
} as const;

const groupHeading = {
  fontFamily: "var(--mem-font-mono)",
  fontSize: "10px",
  fontWeight: 600,
  letterSpacing: "0.05em",
  textTransform: "uppercase",
  color: "var(--mem-text-tertiary)",
} as const;

// Known memory_type values get a localized label; anything else is data and
// passes through untouched.
const KNOWN_SOURCE_KINDS = new Set(["memory", "chat", "file", "obsidian", "web"]);

/** Cited rows first (by first occurrence), then uncited by recency. */
function sortSourceRows(
  rows: PageSourceWithMemory[],
  citations: PageCitation[] | undefined,
): PageSourceWithMemory[] {
  const firstOccurrence = new Map<string, number>();
  for (const c of [...(citations ?? [])].sort((a, b) => a.occurrence - b.occurrence)) {
    if (c.source_kind === "memory" && !firstOccurrence.has(c.locator)) {
      firstOccurrence.set(c.locator, c.occurrence);
    }
  }
  return [...rows].sort((a, b) => {
    const ao = firstOccurrence.get(a.source.memory_source_id);
    const bo = firstOccurrence.get(b.source.memory_source_id);
    if (ao != null && bo != null) return ao - bo;
    if (ao != null) return -1;
    if (bo != null) return 1;
    return (b.memory?.last_modified ?? 0) - (a.memory?.last_modified ?? 0);
  });
}

function linkedTitle(replacement: NonNullable<PageSourceWithMemory["replacement"]>): string {
  const title = replacement.title.trim();
  const looksLikeId = /^(?:mem(?:ory)?[_-][a-z0-9_-]+|[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})$/i.test(title);
  return title === replacement.source_id || looksLikeId ? "" : title;
}

export default function PageInfo({
  embedded = false,
  sourceCount,
  selectionImpacts,
  sources,
  inbound,
  revisions,
  history,
  revisionsLoading = false,
  revisionsError = false,
  onRetryRevisions,
  citations,
  citationState,
  onMemoryClick,
  onPageClick,
  currentPageId,
  currentSpace = null,
  archived = false,
  basis,
  onMarkBasis,
  onUnmarkBasis,
  codeBasis,
  onUnmarkCodeBasis,
  sourcesAction,
  shares,
  openVersion = null,
  onOpenedVersion,
}: PageInfoProps) {
  const { t, i18n } = useTranslation();
  const teamAccess = useTeamAccess();
  // English keeps the legacy abbreviated relatives ("1d ago"); Chinese gets
  // a real locale so "1d ago" does not leak into the zh UI.
  const relativeLocale = i18n.language?.startsWith("zh") ? i18n.language : undefined;
  // A correction can already be cited in its own right. Keep that row and
  // its evidence, and show each otherwise uncited replacement only once.
  const linked = sources ?? [];
  const unavailable = linked.filter(
    (row) => !row.memory && !row.replacement && !row.reference,
  ).length;
  const shown = new Set(
    linked.filter((row) => row.memory || row.reference).map((row) => row.source.memory_source_id),
  );
  const alsoReplaces = new Map<string, number>();
  const rows = sortSourceRows(linked, citations).filter((row) => {
    if (row.memory || row.reference) return true;
    const id = row.replacement?.source_id;
    if (!id?.trim()) return false;
    if (shown.has(id)) {
      alsoReplaces.set(id, (alsoReplaces.get(id) ?? 0) + 1);
      return false;
    }
    shown.add(id);
    return true;
  });
  const [showAllSources, setShowAllSources] = useState(false);
  const [showAllRevisions, setShowAllRevisions] = useState(false);
  const visibleRows = showAllSources ? rows : rows.slice(0, SOURCES_SHOWN);
  const [openHistoryItem, setOpenHistoryItem] = useState<PageHistoryItem | null>(null);
  // Set while the window shows the edit that another one replaced.
  const [againstNow, setAgainstNow] = useState<number | undefined>(undefined);
  // Daemon order varies; newest change is what the panel is opened for.
  const historyDesc = historyRows(history, revisions);
  const visibleHistory = showAllRevisions
    ? historyDesc
    : historyDesc.slice(0, REVISIONS_SHOWN);
  const newestVersion = revisions.length > 0 ? Math.max(...revisions.map(({ version }) => version)) : undefined;
  // A version asked for by number opens even when the list leaves it out (a rename).
  const versionToOpen = openVersion == null
    ? undefined
    : [...historyDesc, ...historyRows(history, revisions, () => true)].find((item) => item.kind !== "source_update" && item.version != null
      && (item.first_version ?? item.version) <= openVersion && openVersion <= item.version);
  useEffect(() => {
    if (!versionToOpen) return;
    setOpenHistoryItem(versionToOpen);
    // What only this edit has is what the person looks for, whoever saved it
    // last, so it is shown against the page as it is now.
    setAgainstNow(newestVersion);
    onOpenedVersion?.();
  }, [versionToOpen, newestVersion, onOpenedVersion]);
  // Saves folded into one change count once, as the list shows them.
  const revisionCount = historyDesc.filter((item) => item.kind !== "source_update").length;
  const entryByVersion = new Map(revisions.map((entry) => [entry.version, entry]));
  const seenInboundIds = new Set<string>();
  const uniqueInbound = inbound.filter((link) => {
    if (seenInboundIds.has(link.source_page_id)) return false;
    seenInboundIds.add(link.source_page_id);
    return true;
  });
  const unverifiedLocators = new Set(
    (citations ?? []).filter((c) => c.status === "unverified").map((c) => c.locator),
  );
  const unevaluatedLocators = new Set(
    (citations ?? []).filter((c) => c.status === "unevaluated").map((c) => c.locator),
  );
  const unverifiedCount = (citations ?? []).filter(
    (c) => c.status === "unverified",
  ).length;
  const unevaluatedCount = (citations ?? []).filter(
    (c) => c.status === "unevaluated",
  ).length;
  const sourceKindLabels: Record<string, string> = {
    memory: t("pageInfo.sourceKind.memory"),
    chat: t("pageInfo.sourceKind.chat"),
    file: t("pageInfo.sourceKind.file"),
    obsidian: t("pageInfo.sourceKind.obsidian"),
    web: t("pageInfo.sourceKind.web"),
  };
  const sourceKindLabel = (mem: MemoryItem): string => {
    // An imported chat turn is the conversation's original text, never the
    // person's fact or decision, whatever type it carries (UX-ADD-4).
    if (mem.conversation_text) return t("memoryList.conversationText");
    const key = mem.memory_type?.toLowerCase() ?? "";
    if (!key) return sourceKindLabels.memory;
    return KNOWN_SOURCE_KINDS.has(key) ? sourceKindLabels[key] : mem.memory_type!;
  };
  // A source no AI tool brought in (a file, an import) names no tool,
  // rather than an "unknown agent".
  const agentLabel = (name: string | null | undefined): string | null => {
    const trimmed = name?.trim();
    return trimmed && trimmed.toLowerCase() !== "unknown" ? prettyAgent(trimmed) : null;
  };
  const diagnosability =
    citationState === "cited"
      ? t("pageInfo.citationsLine", {
          total: (citations ?? []).length,
          unverified: unverifiedCount,
          unevaluated: unevaluatedCount,
        })
      : citationState === "stripped-empty"
        ? t("pageInfo.citationsStrippedEmpty")
        : citationState === "stripped-mismatch"
          ? t("pageInfo.citationsStrippedMismatch")
          : null;
  const Wrapper = embedded ? "div" : "details";

  return (
    <Wrapper
      aria-label={embedded ? undefined : t("pageInfo.label")}
      className={embedded ? "note-info-page-groups" : "rounded-lg"}
      style={{ border: embedded ? "none" : "1px solid var(--mem-border)" }}
    >
      {!embedded && <summary
        className="flex items-center gap-2 px-4 py-3 cursor-pointer select-none list-none"
        style={{
          fontFamily: "var(--mem-font-mono)",
          fontSize: "11px",
          fontWeight: 600,
          letterSpacing: "0.05em",
          textTransform: "uppercase",
          color: "var(--mem-text-tertiary)",
        }}
      >
        <span>{t("pageInfo.label")}</span>
        <span style={{ fontWeight: 400, textTransform: "none", letterSpacing: 0 }}>
          {t("pageInfo.backlinks", { count: uniqueInbound.length })} ·{" "}
          {t("pageInfo.revisions", { count: revisionCount })} ·{" "}
          {(basis && basis.length > 0) || (codeBasis && codeBasis.length > 0)
            ? basisCountLabel(t, sourceCount, basis?.length ?? 0, codeBasis?.length ?? 0)
            : t("pageInfo.sources", { count: sourceCount })}
        </span>
      </summary>}
      <div className={embedded ? "flex flex-col gap-4" : "flex flex-col gap-4 px-4 pb-4"}>
      {selectionImpacts && selectionImpacts.length > 0 && <section aria-label={t("noteReview.selectionImpactTitle")}>
        <h3 style={groupHeading}>{t("noteReview.selectionImpactTitle")}</h3>
        {selectionImpacts.map((impact, index) => <div key={index}>
          <p>{t(impact.reason === "selection_removed" ? "noteReview.selectionRemoved" : impact.reason === "disconnected" ? "noteReview.selectionDisconnected" : "noteReview.selectionUnknown")}</p>
          {impact.titles.length > 0 && <ul>{impact.titles.map(title => <li key={title}>{title}</li>)}</ul>}
          {impact.unavailable && <p>{t("noteReview.selectionUnavailable")}</p>}
        </div>)}
      </section>}
        {uniqueInbound.length > 0 && (
          <div>
            <h4 className={embedded ? "note-info-section-heading" : "mb-1"} style={embedded ? undefined : groupHeading}>
              {t("pageInfo.backlinks")}
            </h4>
            <div className={embedded ? "note-info-link-list" : "flex flex-wrap gap-1.5"}>
              {uniqueInbound.map((link) => (
                <button
                  key={link.source_page_id}
                  type="button"
                  onClick={() => onPageClick?.(link.source_page_id)}
                  className={embedded ? "note-info-link-row" : "rounded-md px-2.5 py-1.5 transition-colors duration-150 cursor-pointer hover:bg-[var(--mem-hover)]"}
                  style={embedded ? undefined : {
                    backgroundColor: "var(--mem-surface)",
                    border: "1px solid var(--mem-border)",
                    fontFamily: "var(--mem-font-body)",
                    fontSize: "12px",
                    fontWeight: 500,
                    color: "var(--mem-text)",
                  }}
                >
                  {embedded ? (
                    <span className="note-info-link-copy">
                      <PageIcon />
                      <span className="note-info-link-label">{link.source_title || link.label}</span>
                    </span>
                  ) : link.source_title || link.label}
                </button>
              ))}
            </div>
          </div>
        )}
        {(historyDesc.length > 0 || revisionsLoading || revisionsError) && (
          <div>
            <h4 className={embedded ? "note-info-section-heading" : "mb-1"} style={embedded ? undefined : groupHeading}>
              {t("pageInfo.revisions")}
            </h4>
            <div className="flex flex-col gap-1.5">
              {revisionsError && (
                <div
                  role="alert"
                  className="flex items-center gap-2 flex-wrap"
                  style={{
                    fontFamily: "var(--mem-font-body)",
                    fontSize: "13px",
                    color: "var(--mem-text-secondary)",
                  }}
                >
                  <span>{t("pageInfo.revisionsError")}</span>
                  <button type="button" disabled={revisionsLoading} style={{ ...showAllStyle, fontFamily: "var(--mem-font-body)", fontSize: "13px" }} onClick={onRetryRevisions}>
                    {t("pageInfo.retryRevisions")}
                  </button>
                </div>
              )}
              {!revisionsError && historyDesc.length === 0 && revisionsLoading && (
                <p
                  style={{
                    fontFamily: "var(--mem-font-body)",
                    fontSize: "13px",
                    color: "var(--mem-text-tertiary)",
                  }}
                >
                  {t("pageInfo.revisionsLoading")}
                </p>
              )}
              <ol className="note-revision-list" aria-label={t("pageInfo.revisions")}>
                {visibleHistory.map((item) => {
                  const entry = entryForItem(item, entryByVersion);
                  const incomingCount = entry?.incoming_source_ids?.length ?? 0;
                  const summary = entry ? revisionSummary(t, entry, i18n.language) : null;
                  const label = historyItemLabel(t, item, shares, entry);
                  const quote = historyItemQuote(item);
                  return (
                    <li
                      key={`${item.kind}-${item.version ?? ""}-${item.source?.page_id ?? ""}-${item.source?.version ?? ""}-${item.at}`}
                      className="note-revision-entry"
                    >
                      <button
                        type="button"
                        className="note-revision-open"
                        aria-label={t("pageHistory.open", { change: label })}
                        disabled={!currentPageId}
                        onClick={() => { setAgainstNow(undefined); setOpenHistoryItem(item); }}
                      >
                        <span className="note-revision-meta">
                          {item.kind !== "source_update" && item.version != null && (
                            <span className="note-revision-version">
                              {item.first_version != null && item.first_version < item.version
                                ? `v${item.first_version}–v${item.version}`
                                : `v${item.version}`}
                            </span>
                          )}
                          <span>{label}</span>
                          <span className="note-revision-time">
                            {relativeMs(item.at * 1000, relativeLocale)}
                          </span>
                        </span>
                        {item.kind === "source_update" && item.source?.pending && (
                          <span className="note-revision-summary">{t("pageHistory.notChecked")}</span>
                        )}
                        {quote && (
                          <span className="note-revision-summary">
                            {t("pageHistory.yourWords", { quote })}
                          </span>
                        )}
                        {summary && <span className="note-revision-summary">{summary}</span>}
                        {(incomingCount > 0 || entry?.citations_summary) && (
                          <span className="note-revision-provenance">
                            {incomingCount > 0 && <span>{t("pageInfo.incoming", { count: incomingCount })}</span>}
                            {entry?.citations_summary && <span>{entry.citations_summary}</span>}
                          </span>
                        )}
                      </button>
                    </li>
                  );
                })}
              </ol>
              {historyDesc.length > REVISIONS_SHOWN && (
                <button
                  type="button"
                  className="note-revision-toggle"
                  aria-expanded={showAllRevisions}
                  onClick={() => setShowAllRevisions((shown) => !shown)}
                >
                  {showAllRevisions
                    ? t("pageInfo.showLessRevisions")
                    : t("pageInfo.showAllRevisions", { count: historyDesc.length })}
                </button>
              )}
            </div>
          </div>
        )}
        {(rows.length > 0 || unavailable > 0 || sourcesAction) && (
          <div>
            <h4 className={embedded ? "note-info-section-heading" : "mb-1"} style={embedded ? undefined : groupHeading}>
              {t("pageInfo.sources")}
            </h4>
            <ul className={embedded ? "note-info-source-list" : undefined}>
              {visibleRows.map((row, idx) => {
                const locator = row.source.memory_source_id;
                const rowStyle = {
                  borderBottom:
                    embedded || idx === visibleRows.length - 1
                      ? "none"
                      : "1px solid color-mix(in srgb, var(--mem-border) 60%, transparent)",
                  cursor: "pointer",
                };
                if (row.memory === null) {
                  const target = row.reference
                    ? { source_id: locator, title: row.reference.title }
                    : row.replacement;
                  if (!target) return null;
                  const title = linkedTitle(target);
                  const label = row.reference
                    ? title ? t("pageInfo.outsideSpace", { title }) : t("pageInfo.linkOutsideSpace")
                    : title ? t("pageInfo.sourceReplaced", { title }) : t("pageInfo.replacementSource");
                  const replaces = alsoReplaces.get(target.source_id);
                  return (
                    <li
                      key={target.source_id}
                      data-testid="page-info-source-row"
                      className="py-2 px-2 transition-colors duration-150 hover:bg-[var(--mem-hover)]"
                      style={rowStyle}
                    >
                      <button
                        type="button"
                        className="page-info-source-button"
                        title={label}
                        aria-label={label}
                        onClick={() => onMemoryClick(target.source_id)}
                      >
                        <span className="block whitespace-normal wrap-anywhere">{label}</span>
                        {replaces && (
                          <span className="block text-xs text-[var(--mem-text-secondary)]">
                            {t("pageInfo.alsoReplaces", { count: replaces })}
                          </span>
                        )}
                      </button>
                    </li>
                  );
                }
                const mem = row.memory;
                const replaces = alsoReplaces.get(locator);
                const rowTitle = mem.title || mem.content?.replace(/\s+/g, " ").trim().slice(0, 60) || t("citation.untitledMemory");
                // A note-app source shows its file name; a plain memory ID means nothing to a reader.
                const fileLabel = sourceLocatorLabel(locator);
                return (
                  <li
                    key={locator}
                    data-testid="page-info-source-row"
                    className="py-2 px-2 transition-colors duration-150 hover:bg-[var(--mem-hover)]"
                    style={rowStyle}
                  >
                    <button type="button" className="page-info-source-button" onClick={() => onMemoryClick(locator)}
                      aria-label={t("knowledgeContext.openMemory", { title: mem.title || t("knowledgeContext.untitled") })}>
                    <div className="flex items-center gap-2 flex-wrap">
                      {fileLabel !== locator && <span
                        style={{
                          fontFamily: "var(--mem-font-mono)",
                          fontSize: "10px",
                          color: "var(--mem-text-tertiary)",
                          background: "var(--mem-hover)",
                          padding: "1px 5px",
                          borderRadius: "var(--mem-r-3)",
                          whiteSpace: "nowrap",
                        }}
                      >
                        {fileLabel}
                      </span>}
                      {rowTitle && (
                        <span
                          className="truncate"
                          style={{
                            fontFamily: embedded ? "var(--mem-font-body)" : "var(--mem-font-heading)",
                            fontSize: "13px",
                            fontWeight: 500,
                            color: "var(--mem-text)",
                          }}
                        >
                          {rowTitle}
                        </span>
                      )}
                    </div>
                    {replaces && (
                      <span className="block text-xs text-[var(--mem-text-secondary)]">
                        {t("pageInfo.alsoReplaces", { count: replaces })}
                      </span>
                    )}
                    <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 mt-0.5">
                      {mem.last_modified && (
                        <span
                          style={{
                            fontFamily: "var(--mem-font-body)",
                            fontSize: "11px",
                            color: "var(--mem-text-tertiary)",
                          }}
                        >
                          {relativeMs(mem.last_modified * 1000, relativeLocale)}
                        </span>
                      )}
                      {agentLabel(mem.source_agent) && <span
                        style={{
                          fontFamily: "var(--mem-font-body)",
                          fontSize: "11px",
                          color: "var(--mem-text-secondary)",
                        }}
                      >
                        {agentLabel(mem.source_agent)}
                      </span>}
                      <span
                        style={{
                          fontFamily: "var(--mem-font-mono)",
                          fontSize: "10px",
                          color: "var(--mem-text-tertiary)",
                        }}
                      >
                        {sourceKindLabel(mem)}
                      </span>
                      {mem.version != null && mem.version > 1 && (
                        <span
                          style={{
                            fontFamily: "var(--mem-font-mono)",
                            fontSize: "10px",
                            color: "var(--mem-accent-blue)",
                          }}
                        >
                          v{mem.version}
                        </span>
                      )}
                      {unverifiedLocators.has(locator) && (
                        <span
                          style={{
                            fontFamily: "var(--mem-font-mono)",
                            fontSize: "10px",
                            color: "var(--mem-accent-amber)",
                          }}
                        >
                          {t("citation.unverified")}
                        </span>
                      )}
                      {!unverifiedLocators.has(locator) && unevaluatedLocators.has(locator) && (
                        <span style={{ fontFamily: "var(--mem-font-mono)", fontSize: "10px", color: "var(--mem-text-tertiary)" }}>
                          {t("thisSentence.evidence.unevaluated")}
                        </span>
                      )}
                    </div>
                    </button>
                  </li>
                );
              })}
            </ul>
            {rows.length > SOURCES_SHOWN && !showAllSources && (
              <button
                type="button"
                style={showAllStyle}
                onClick={() => setShowAllSources(true)}
              >
                {t("pageInfo.showAllSources", { count: rows.length })}
              </button>
            )}
            {unavailable > 0 && (
              <p className="px-2 py-1 text-xs text-[var(--mem-text-secondary)]">
                {t("pageInfo.unavailableSources", { count: unavailable })}
              </p>
            )}
            {sourcesAction}
          </div>
        )}
        {onMarkBasis && onUnmarkBasis && currentPageId && (
          <PageInfoNotes
            pageId={currentPageId}
            space={currentSpace}
            basis={basis ?? []}
            onPageClick={onPageClick}
            onMarkBasis={onMarkBasis}
            onUnmarkBasis={onUnmarkBasis}
          />
        )}
        {codeBasis && codeBasis.length > 0 && (
          <PageInfoCode codeBasis={codeBasis} onUnmarkCodeBasis={onUnmarkCodeBasis} />
        )}
        {diagnosability && (
          <p
            style={{
              fontFamily: "var(--mem-font-mono)",
              fontSize: "10px",
              color: "var(--mem-text-tertiary)",
            }}
          >
            {diagnosability}
          </p>
        )}
      </div>
      {openHistoryItem && currentPageId && (
        <HistoryChangeDialog
          pageId={currentPageId}
          item={openHistoryItem}
          againstNow={againstNow}
          title={againstNow == null ? undefined : t("pageHistory.fromHere")}
          shares={shares}
          onClose={() => setOpenHistoryItem(null)}
          // A team member puts text back only in a Space they can edit; a
          // reader sees the change with no way to undo it.
          action={archived || (teamAccess.member && !teamAccess.canEdit(currentSpace)) ? undefined
            : <PutBackButton pageId={currentPageId} item={openHistoryItem} onDone={() => setOpenHistoryItem(null)} />}
        />
      )}
    </Wrapper>
  );
}
