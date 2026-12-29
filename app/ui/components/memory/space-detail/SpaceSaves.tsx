// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { listMemoriesRich, type MemoryItem } from "../../../lib/tauri";
import { savedFrom } from "../../../lib/savedFrom";

const FIRST = 5;
const STEP = 20;
const FETCH = 200;

/** A save the person would know as theirs: not on hold, replaced, or raw text of an imported chat. */
function isSave(memory: MemoryItem): boolean {
  return !memory.on_hold && !memory.is_archived && !memory.pending_revision && !memory.conversation_text && !memory.is_recap;
}

/** What was saved in a Space, newest first. Asked only while it has no page to show (UX-SPACE-4). */
export function useSpaceSaves(spaceName: string, enabled: boolean) {
  const [shown, setShown] = useState(FIRST);
  const limit = Math.max(FETCH, shown * 2);
  const query = useQuery({
    // Under "space-memories", so whatever changes this Space's memories refreshes it.
    queryKey: ["space-memories", spaceName, "saves", limit],
    queryFn: () => listMemoriesRich(spaceName, undefined, undefined, limit),
    enabled,
    placeholderData: keepPreviousData,
    refetchInterval: 10_000,
  });
  const saves = enabled ? (query.data ?? []).filter(isSave) : [];
  const more = saves.length > shown || (query.data?.length ?? 0) >= limit;
  return { saves: saves.slice(0, shown), pending: enabled && query.isPending, more, showMore: () => setShown((count) => count + STEP) };
}

export function SpaceSaves({ saves, more, onShowMore, onOpen }: {
  readonly saves: readonly MemoryItem[];
  readonly more: boolean;
  readonly onShowMore: () => void;
  readonly onOpen: (sourceId: string) => void;
}) {
  const { t } = useTranslation();
  return <section aria-label={t("spaceDetail.savedHere")}>
    <ul className="space-saves">
      {saves.map((memory) => {
        const from = savedFrom(memory.source_agent);
        return <li key={memory.source_id}>
          <button type="button" onClick={() => onOpen(memory.source_id)}>
            <span className="space-saves-text">{memory.content.trim() || memory.title}</span>{" "}
            {from && <span className="space-saves-from">{from.kind === "web" ? t("howIWork.saved.fromWeb") : t("howIWork.saved.from", { tool: from.name })}</span>}
          </button>
        </li>;
      })}
    </ul>
    {more && <button type="button" className="space-dossier-text-action" onClick={onShowMore}>{t("spaceDetail.showMore")}</button>}
  </section>;
}
