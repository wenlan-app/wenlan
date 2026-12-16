// SPDX-License-Identifier: AGPL-3.0-only
// The tools that hold a tile, as their logos. A tool with no logo is named in
// words, as a letter means nothing to a person. The row carries the whole
// sentence ("Only in Codex and Cursor") as its name and on hover.
import { useTranslation } from "react-i18next";
import { hasToolLogo, targetAgentId, ToolMark } from "./RulesToolsHeader";
import { toolList } from "./rulesSetupText";

export function ToolMarks({ tools: given, label: says }: {
  readonly tools: readonly { readonly id: string; readonly name: string }[];
  /** The sentence for a row that is not "only in": a plugin or connector is listed in its tools. */
  readonly label?: (tools: string) => string;
}) {
  const { t, i18n } = useTranslation();
  // One mark per tool, however many of its ids the tile lists.
  const tools = [...new Map(given.map((tool) => [tool.name, tool])).values()];
  if (tools.length === 0) return null;
  const names = tools.map((tool) => tool.name);
  const label = says ? says(toolList(i18n.resolvedLanguage, names)) : tools.length === 1 ? t("rulesSetup.skillList.tagOnly", { name: names[0] }) : t("rulesSetup.where.onlyIn", { tools: toolList(i18n.resolvedLanguage, names) });
  return <span className="skills-tile-marks" role="img" aria-label={label} title={label}>
    {tools.map((tool) => hasToolLogo(targetAgentId(tool.id))
      ? <ToolMark key={tool.id} id={targetAgentId(tool.id)} badge="" />
      : <span key={tool.id} className="skills-tile-tag skills-tile-mark-name" aria-hidden="true">{tool.name}</span>)}
  </span>;
}
