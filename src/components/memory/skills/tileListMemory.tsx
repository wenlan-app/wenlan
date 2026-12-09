// SPDX-License-Identifier: AGPL-3.0-only
// A Skills or Rules list keeps its tool filter, place filter and search text
// while a tile of it is open as a tab, so Back finds the list as it was left.
// The shell holds one memory for its life; a list outside a shell keeps its own.
import { createContext, useContext, useEffect, useRef, useState } from "react";
import { ALL_PLACES, type WhereFilter } from "./ToolFilterChips";

export type TileListState = { readonly filter: string | null; readonly place: WhereFilter; readonly query: string };
export type TileListMemory = Map<"skills" | "rules", TileListState>;
const FRESH: TileListState = { filter: null, place: ALL_PLACES, query: "" };

export const TileListMemoryContext = createContext<TileListMemory | null>(null);

export function useTileListState(section: "skills" | "rules") {
  const memory = useContext(TileListMemoryContext);
  const [state, setState] = useState<TileListState>(() => memory?.get(section) ?? FRESH);
  const latest = useRef(state);
  const update = (patch: Partial<TileListState>) => {
    const next = { ...latest.current, ...patch };
    latest.current = next;
    memory?.set(section, next);
    setState(next);
    if (patch.query !== undefined) window.dispatchEvent(new CustomEvent(QUERY_EVENT, { detail: { section, query: next.query } }));
  };
  return {
    filter: state.filter, place: state.place, query: state.query,
    setFilter: (filter: string | null) => update({ filter }),
    setPlace: (place: WhereFilter) => update({ place }),
    setQuery: (query: string) => update({ query }),
  };
}

const QUERY_EVENT = "wenlan:tile-query";

/** The search text a list's box holds right now, for the cards above the list
 *  (Skills' "need you" cards), so one search narrows the whole page. */
export function useTileListQuery(section: "skills" | "rules"): string {
  const memory = useContext(TileListMemoryContext);
  const [query, setQuery] = useState(() => memory?.get(section)?.query ?? "");
  useEffect(() => {
    const onQuery = (event: Event) => {
      const detail = (event as CustomEvent<{ section: string; query: string }>).detail;
      if (detail.section === section) setQuery(detail.query);
    };
    window.addEventListener(QUERY_EVENT, onQuery);
    return () => window.removeEventListener(QUERY_EVENT, onQuery);
  }, [section]);
  return query;
}
