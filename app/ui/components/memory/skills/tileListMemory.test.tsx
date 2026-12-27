// SPDX-License-Identifier: AGPL-3.0-only
import { act, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { sideTileListMemory, TileListMemoryContext, useTileListState, type TileListMemory } from "./tileListMemory";

let setQuery: (query: string) => void = () => {};
function Probe() {
  const list = useTileListState("skills");
  setQuery = list.setQuery;
  return <p data-testid="query">{list.query}</p>;
}

describe("tile list memory", () => {
  it("keeps a search per side, so one set on Private never carries to a team's side", () => {
    const all = new Map<string, TileListMemory>();
    const at = (side: string) => <TileListMemoryContext.Provider value={sideTileListMemory(all, side)}><Probe /></TileListMemoryContext.Provider>;
    const { rerender } = render(at("private"));
    act(() => setQuery("deploy"));
    expect(screen.getByTestId("query")).toHaveTextContent("deploy");
    rerender(at("team:t1"));
    expect(screen.getByTestId("query")).toHaveTextContent("");
    rerender(at("private"));
    expect(screen.getByTestId("query")).toHaveTextContent("deploy");
  });
});
