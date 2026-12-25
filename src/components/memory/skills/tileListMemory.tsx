// SPDX-License-Identifier: AGPL-3.0-only
// A Skills or Rules list keeps its tool filter, place filter and search text
// while a tile of it is open as a tab, so Back finds the list as it was left.
// The shell holds one memory per side for its life; a list outside a shell keeps its own.
import { createContext, useContext, useRef, useState } from "react";
import { ALL_PLACES, type WhereFilter } from "./ToolFilterChips";

export type TileListState = { readonly filter: string | null; readonly place: WhereFilter; readonly query: string };
export type TileListMemory = Map<"skills" | "rules", TileListState>;
const FRESH: TileListState = { filter: null, place: ALL_PLACES, query: "" };

export const TileListMemoryContext = createContext<TileListMemory | null>(null);

/** Each side (Private, each team) keeps its own lists, so a search set on one never blanks another. */
export function sideTileListMemory(all: Map<string, TileListMemory>, side: string): TileListMemory {
  let memory = all.get(side);
  if (!memory) { memory = new Map(); all.set(side, memory); }
  return memory;
}

export function useTileListState(section: "skills" | "rules") {
  const memory = useContext(TileListMemoryContext);
  const [held, setHeld] = useState(() => ({ memory, state: memory?.get(section) ?? FRESH }));
  const latest = useRef(held.state);
  let state = held.state;
  // Another side was chosen: its list comes back as that side left it.
  if (held.memory !== memory) {
    state = memory?.get(section) ?? FRESH;
    latest.current = state;
    setHeld({ memory, state });
  }
  const update = (patch: Partial<TileListState>) => {
    const next = { ...latest.current, ...patch };
    latest.current = next;
    memory?.set(section, next);
    setHeld({ memory, state: next });
  };
  return {
    filter: state.filter, place: state.place, query: state.query,
    setFilter: (filter: string | null) => update({ filter }),
    setPlace: (place: WhereFilter) => update({ place }),
    setQuery: (query: string) => update({ query }),
  };
}
