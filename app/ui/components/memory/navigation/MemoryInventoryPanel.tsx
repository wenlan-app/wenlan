// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Funnel } from "@phosphor-icons/react";
import { getMemoryDetail, listMemoriesRich } from "../../../lib/tauri";
import { holdReasonText } from "../../../lib/heldResults";

/** A row's first line as a person reads it: without the list, heading,
 *  code and ** bold marks a tool's own note may carry (not __, which names
 *  like __init__ use). The memory itself keeps them; the detail renders
 *  them. */
function shownLine(text: string): string {
  return text.replace(/^\s*(?:(?:[-*+>#]+|\d+[.)])\s+)+/u, "").replace(/`/gu, "")
    .replace(/\*\*(?=\S)([\s\S]*?\S)\*\*/gu, "$1").trim();
}

/** A row's words as a reader compares them: what the row shows, without
 *  closing punctuation, one space between words, one case. */
function plainWords(text: string, language: string): string {
  // A title cut mid-bold keeps an unpaired "**": it is not a word either.
  return shownLine(text).replace(/\*\*/gu, "").replace(/\s+/gu, " ")
    .replace(/[\s.。…:：;；!！?？,，]+$/u, "").trim().toLocaleLowerCase(language);
}

/** How long a followed memory's title, its own first line, may be. */
const CUT_TITLE_CHARS = 80;

/** A title says nothing the row's first line does not already say: the
 *  same words, the first words of it ending where a word ends, or the line
 *  cut short at the length a followed memory's title is cut to. "Car" over
 *  "Cargo config…" says something else, so it stays. */
function titleRepeats(title: string, line: string, language: string): boolean {
  // Measured on the raw title: the cut is made on the raw first line.
  const said = plainWords(line, language);
  const titled = plainWords(title, language);
  if (titled === said) return true;
  if (titled.length === 0 || !said.startsWith(titled)) return false;
  const next = said.slice(titled.length);
  return !/^[\p{L}\p{N}]/u.test(next) || [...title.trim()].length >= CUT_TITLE_CHARS;
}

type MemoryInventoryPanelProps = {
  readonly currentMemoryId?: string | null;
  readonly onOpenMemory?: (sourceId: string) => void;
};

export function MemoryInventoryPanel({
  currentMemoryId = null,
  onOpenMemory,
}: MemoryInventoryPanelProps) {
  const { i18n, t } = useTranslation();
  const [filter, setFilter] = useState("");
  // Share Main's bounded recent-memory cache. This panel is not a full inventory.
  const recentMemories = useQuery({
    queryKey: ["memories"],
    queryFn: () => listMemoriesRich(undefined, undefined, undefined, 200),
  });
  const currentIsRecent = recentMemories.data?.some((memory) => memory.source_id === currentMemoryId) ?? false;
  const needsCurrentMemory = !!currentMemoryId && recentMemories.isSuccess && !currentIsRecent;
  const currentMemory = useQuery({
    queryKey: ["memoryDetail", currentMemoryId],
    queryFn: () => getMemoryDetail(currentMemoryId!),
    enabled: needsCurrentMemory,
  });
  const memories = needsCurrentMemory && currentMemory.data
    ? [currentMemory.data, ...(recentMemories.data ?? [])]
    : recentMemories.data ?? [];
  const normalizedFilter = filter.trim().toLocaleLowerCase(i18n.language);
  const visibleMemories = normalizedFilter
    ? memories.filter((memory) => `${memory.title}\n${memory.content}`.toLocaleLowerCase(i18n.language).includes(normalizedFilter))
    : memories;

  return (
    <section aria-label={t("knowledgeContext.memoryList")} className="notes-list-panel">
      <div className="notes-list-header">
        <h2>{t("knowledgeContext.recentMemories")}</h2>
      </div>
      <p className="notes-memory-hint">{t("knowledgeContext.memoryHint")}</p>
      <label className="notes-list-filter">
        <span className="sr-only">{t("knowledgeContext.filterMemories")}</span>
        <Funnel size={18} aria-hidden="true" />
        <input
          aria-label={t("knowledgeContext.filterMemories")}
          onChange={(event) => setFilter(event.target.value)}
          placeholder={t("knowledgeContext.filterMemories")}
          type="search"
          value={filter}
        />
      </label>
      <div className="notes-list-scroll">
        {recentMemories.isPending ? (
          <p className="notes-list-state" role="status">{t("knowledgeContext.loadingMemories")}</p>
        ) : recentMemories.isError ? (
          <div className="notes-list-state" role="alert">
            <p>{t("knowledgeContext.memoryLoadError")}</p>
            <button onClick={() => { void recentMemories.refetch(); }} type="button">{t("pageDetail.retry")}</button>
          </div>
        ) : (
          <>
            {needsCurrentMemory && currentMemory.isPending && (
              <p className="notes-list-state" role="status">{t("knowledgeContext.loadingMemories")}</p>
            )}
            {needsCurrentMemory && currentMemory.isError && (
              <div className="notes-list-state" role="alert">
                <p>{t("knowledgeContext.memoryLoadError")}</p>
                <button onClick={() => { void currentMemory.refetch(); }} type="button">{t("pageDetail.retry")}</button>
              </div>
            )}
            {needsCurrentMemory && currentMemory.isSuccess && !currentMemory.data && (
              <p className="notes-list-state" role="status">{t("memoryDetail.notFoundTitle")}</p>
            )}
            {visibleMemories.length === 0 && !(needsCurrentMemory && currentMemory.isPending) ? (
              <p className="notes-list-state">{normalizedFilter ? t("knowledgeContext.noMatches") : t("knowledgeContext.noMemories")}</p>
            ) : (
              <ul className="notes-page-list">
                {visibleMemories.map((memory) => {
                  const firstLine = memory.content.trim().split(/\r?\n/)[0] ?? "";
                  const content = shownLine(firstLine);
                  const title = shownLine(memory.title);
                  const preview = content || title || t("memoryDetail.untitledMemory");
                  const active = currentMemoryId === memory.source_id;
                  return (
                    <li key={memory.source_id}>
                      <button
                        aria-current={active ? "page" : undefined}
                        aria-label={t("knowledgeContext.openMemory", { title: title || preview })}
                        className="notes-page-button notes-memory-button"
                        data-active={active ? "true" : undefined}
                        disabled={!onOpenMemory}
                        onClick={() => onOpenMemory?.(memory.source_id)}
                        type="button"
                      >
                        <span className="notes-memory-preview">{preview}</span>
                        {content && title && !titleRepeats(memory.title, firstLine, i18n.language) && <span className="notes-memory-title">{title}</span>}
                        {memory.on_hold && <span className="notes-memory-title" title={t("memoryDetail.onHold", { reason: holdReasonText(t, memory.on_hold) })}>{t("memoryList.onHold")}</span>}
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </>
        )}
      </div>
    </section>
  );
}
