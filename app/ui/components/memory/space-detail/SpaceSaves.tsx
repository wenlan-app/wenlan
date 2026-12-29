// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { listMemoriesRich, type MemoryItem } from "../../../lib/tauri";
import { isLinkedFile, isTeammateSave, savedFrom } from "../../../lib/savedFrom";

const FIRST = 5;
const STEP = 20;
const FETCH = 200;

/** Something saved that still stands: not on hold, replaced, an imported chat's raw text, a linked file or a teammate's. */
function isSave(memory: MemoryItem): boolean {
  return !memory.on_hold && !memory.is_archived && !memory.conversation_text && !memory.is_recap
    && !isLinkedFile(memory.source_agent) && !isTeammateSave(memory.source_agent);
}

/** At least the newest `count` saves of a Space, or all of them, reading further back while other rows (a big chat import) fill the list. */
async function newestSaves(spaceName: string, count: number): Promise<{ saves: MemoryItem[]; rowsRead: number }> {
  for (let limit = FETCH; ; limit *= 4) {
    const rows = await listMemoriesRich(spaceName, undefined, undefined, limit);
    const saves = rows.filter(isSave);
    if (saves.length >= count || rows.length < limit) return { saves, rowsRead: limit };
  }
}

/** What was saved in a Space, newest first. Asked only while it has no page to show (UX-SPACE-4). */
export function useSpaceSaves(spaceName: string, enabled: boolean) {
  const [count, setCount] = useState(FIRST);
  // Asked for in steps of FETCH, so "Show more" rarely waits. One over, to know whether there are more.
  const wanted = Math.ceil((count + 1) / FETCH) * FETCH;
  const query = useQuery({
    queryKey: ["space-memories", spaceName, "saves", wanted],
    queryFn: () => newestSaves(spaceName, wanted),
    enabled,
    placeholderData: keepPreviousData,
    // A long read is not repeated by the clock.
    refetchInterval: (current) => ((current.state.data?.rowsRead ?? 0) > FETCH ? false : 10_000),
  });
  const saves = enabled ? query.data?.saves ?? [] : [];
  return {
    shown: saves.slice(0, count),
    pending: enabled && query.isPending,
    failed: enabled && query.isError && !query.data,
    retry: () => void query.refetch(),
    more: saves.length > count || query.isPlaceholderData,
    showMore: () => setCount((current) => current + STEP),
  };
}

export function SpaceSaves({ saves, onOpen }: {
  readonly saves: ReturnType<typeof useSpaceSaves>;
  readonly onOpen: (sourceId: string) => void;
}) {
  const { t } = useTranslation();
  const headingId = useId();
  const list = useRef<HTMLUListElement>(null);
  const firstNew = useRef<number | null>(null);
  const count = saves.shown.length;
  // The button may be gone after a click, so the keyboard goes on at the first new line.
  useEffect(() => {
    if (firstNew.current === null || count <= firstNew.current) return;
    list.current?.querySelectorAll("button")[firstNew.current]?.focus();
    firstNew.current = null;
  }, [count]);
  return <section aria-labelledby={headingId}>
    <div className="space-project-controls collection-toolbar">
      <h2 id={headingId} className="space-project-heading">{t("spaceDetail.savedHere")}</h2>
    </div>
    <ul ref={list} className="space-saves">
      {saves.shown.map((memory) => {
        const from = savedFrom(memory.source_agent);
        return <li key={memory.source_id}>
          <button type="button" onClick={() => onOpen(memory.source_id)}>
            <span className="space-saves-text">{memory.content.trim() || memory.title}</span>{" "}
            {from && <span className="space-saves-from">{from.kind === "web" ? t("howIWork.saved.fromWeb") : t("howIWork.saved.from", { tool: from.name })}</span>}
          </button>
        </li>;
      })}
    </ul>
    {saves.more && <button type="button" className="space-dossier-text-action" onClick={() => { firstNew.current = count; saves.showMore(); }}>{t("spaceDetail.showMore")}</button>}
  </section>;
}
