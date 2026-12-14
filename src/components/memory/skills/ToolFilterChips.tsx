// SPDX-License-Identifier: AGPL-3.0-only
// The filter chips above the Skills and Rules tiles. The first row says where
// things apply: "All · N", "Shared · N", "Only some tools · N" and one chip per Space, and "Pages · N" for rules pages in no Space. A last
// chip, "Tools", opens a second row with one chip per tool, with its logo and
// count. One chip per row is active; the page keeps which, and nothing
// remembers it.
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { targetAgentId, ToolMark } from "./RulesToolsHeader";
import "./findSkills.css";

export interface ToolChip {
  /** The tool's shown name; also what the page filters by. */
  readonly name: string;
  /** The tool's target id, for its logo. */
  readonly id: string;
  /** Tile count, omitted when this tool only has plugin files. */
  readonly count: number | null;
}

/** What the first row filters by: everything, what is shared (every Space, every tool),
 *  what is only in some tools, one Space, or a rules page in no Space. */
export type WhereFilter = { readonly kind: "all" } | { readonly kind: "everywhere" } | { readonly kind: "some" } | { readonly kind: "pages" } | { readonly kind: "space"; readonly name: string };
export const ALL_PLACES: WhereFilter = { kind: "all" };

/** Whether a tile shows under the chosen place. `where` is the tile's chip:
 *  null for Shared, a Space's name, or undefined for a tile with no chip,
 *  which shows only under All. `some` is whether the tile is in some tools only. */
export function inPlace(filter: WhereFilter, where: string | null | undefined, some: boolean): boolean {
  if (filter.kind === "all") return true;
  if (filter.kind === "everywhere") return where === null;
  if (filter.kind === "some") return some;
  if (filter.kind === "pages") return where === undefined && !some;
  return where === filter.name;
}

/** What a tile is to the filter, for tests and styling: shared, a Space's, or only in some tools. */
export function reachOf(where: string | null | undefined, some: boolean): "shared" | "space" | "some" | undefined {
  return where === null ? "shared" : typeof where === "string" ? "space" : some ? "some" : undefined;
}

export function ToolFilterChips({ all, everywhere, some, pages = 0, spaces, place, onPlace, tools, active, onChange, label, toolsLabel }: {
  /** How many "All" shows. */
  readonly all: number | null;
  /** How many are shared: every Space, every tool. */
  readonly everywhere: number;
  /** How many are only in some tools. */
  readonly some: number;
  /** How many are rules pages in no Space: in All and in no other chip until this one. */
  readonly pages?: number;
  /** Each Space that has something, with how many. */
  readonly spaces: readonly { readonly name: string; readonly count: number }[];
  readonly place: WhereFilter;
  readonly onPlace: (place: WhereFilter) => void;
  readonly tools: readonly ToolChip[];
  /** The active tool's name, or null for every tool. */
  readonly active: string | null;
  readonly onChange: (tool: string | null) => void;
  /** What the first row filters, for screen readers. */
  readonly label: string;
  /** What the tools row filters, for screen readers. */
  readonly toolsLabel: string;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  // A chosen tool keeps its row showing, so the person sees what narrows the tiles.
  // Pressing the chip then clears the tool and closes the row.
  const showTools = open || active !== null;
  return (
    <>
      <div className="skills-list-filters" role="group" aria-label={label}>
        {all !== null && <button type="button" aria-pressed={place.kind === "all"} onClick={() => onPlace(ALL_PLACES)}>{t("rulesSetup.skillList.all", { count: all })}</button>}
        {everywhere > 0 && <button type="button" aria-pressed={place.kind === "everywhere"} onClick={() => onPlace({ kind: "everywhere" })}>
          {t("rulesSetup.skillList.toolChip", { name: t("rulesSetup.where.everywhere"), count: everywhere })}</button>}
        {some > 0 && <button type="button" aria-pressed={place.kind === "some"} onClick={() => onPlace({ kind: "some" })}>
          {t("rulesSetup.skillList.toolChip", { name: t("rulesSetup.where.some"), count: some })}</button>}
        {pages > 0 && <button type="button" aria-pressed={place.kind === "pages"} onClick={() => onPlace({ kind: "pages" })}>
          {t("rulesSetup.skillList.toolChip", { name: t("rulesSetup.where.pages"), count: pages })}</button>}
        {spaces.map((space) => <button key={space.name} type="button" aria-pressed={place.kind === "space" && place.name === space.name} onClick={() => onPlace({ kind: "space", name: space.name })}>
          {t("rulesSetup.skillList.toolChip", { name: space.name, count: space.count })}</button>)}
        {tools.length > 0 && <button type="button" className="skills-list-tools-toggle" aria-expanded={showTools}
          onClick={() => { if (active !== null) { onChange(null); setOpen(false); } else setOpen(!open); }}>{active ?? t("rulesSetup.where.tools")}<span aria-hidden="true">▾</span></button>}
      </div>
      {showTools && tools.length > 0 && <div className="skills-list-filters skills-list-tools" role="group" aria-label={toolsLabel}>
        <button type="button" aria-pressed={active === null} onClick={() => onChange(null)}>{t("rulesSetup.where.allTools")}</button>
        {tools.map((tool) => <button key={tool.name} type="button" aria-pressed={active === tool.name} onClick={() => onChange(tool.name)}>
          <ToolMark id={targetAgentId(tool.id)} badge={tool.name.slice(0, 1)} />{tool.count === null ? tool.name : t("rulesSetup.skillList.toolChip", { name: tool.name, count: tool.count })}
        </button>)}
      </div>}
    </>
  );
}
