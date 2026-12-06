// SPDX-License-Identifier: AGPL-3.0-only
// The filter chips above the Skills and Rules tiles: "All · N" and one chip
// per tool with its logo and count. One chip is active at a time; the page
// keeps which, and nothing remembers it.
import { useTranslation } from "react-i18next";
import { targetAgentId, ToolMark } from "./RulesToolsHeader";
import "./findSkills.css";

export interface ToolChip {
  /** The tool's shown name; also what the page filters by. */
  readonly name: string;
  /** The tool's target id, for its logo. */
  readonly id: string;
  /** How many tiles the chip shows. */
  readonly count: number;
}

export function ToolFilterChips({ all, tools, active, onChange, label }: {
  /** How many tiles "All" shows. */
  readonly all: number;
  readonly tools: readonly ToolChip[];
  /** The active tool's name, or null for All. */
  readonly active: string | null;
  readonly onChange: (tool: string | null) => void;
  /** What the chips filter, for screen readers. */
  readonly label: string;
}) {
  const { t } = useTranslation();
  return (
    <div className="skills-list-filters" role="group" aria-label={label}>
      <button type="button" aria-pressed={active === null} onClick={() => onChange(null)}>{t("rulesSetup.skillList.all", { count: all })}</button>
      {tools.map((tool) => <button key={tool.name} type="button" aria-pressed={active === tool.name} onClick={() => onChange(tool.name)}>
        <ToolMark id={targetAgentId(tool.id)} badge={tool.name.slice(0, 1)} />{t("rulesSetup.skillList.toolChip", { name: tool.name, count: tool.count })}
      </button>)}
    </div>
  );
}
