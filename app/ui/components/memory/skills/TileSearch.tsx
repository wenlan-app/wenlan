// SPDX-License-Identifier: AGPL-3.0-only
// The search box above the Skills and Rules tiles. It narrows the tiles the
// person already has as they type; the page keeps the words, and nothing
// remembers them.
import { MagnifyingGlass } from "@phosphor-icons/react";
import "./findSkills.css";

/** True when every word of the query appears somewhere in the texts, in any
 *  order and any letter case. An empty query matches everything. */
export function matchesQuery(query: string, ...texts: readonly (string | null | undefined)[]): boolean {
  const words = query.toLocaleLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const hay = texts.filter(Boolean).join("\n").toLocaleLowerCase();
  return words.every((word) => hay.includes(word));
}

export function TileSearch({ value, onChange, label }: {
  readonly value: string;
  readonly onChange: (value: string) => void;
  /** What the box searches; shown as its placeholder and read by screen readers. */
  readonly label: string;
}) {
  return (
    <label className="skills-list-search" data-sidebar-escape-scope={value ? "true" : undefined}>
      <MagnifyingGlass size={16} aria-hidden="true" />
      <input type="search" value={value} aria-label={label} placeholder={label} onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => { if (event.key === "Escape" && value && !event.nativeEvent.isComposing) { event.preventDefault(); event.stopPropagation(); onChange(""); } }} />
    </label>
  );
}
