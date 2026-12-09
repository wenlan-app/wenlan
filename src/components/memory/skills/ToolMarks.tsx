// SPDX-License-Identifier: AGPL-3.0-only
// The tools that hold a tile, as their logos. A tool with no logo is named in
// words, as a letter means nothing to a person. The row carries the whole
// sentence ("Only in Codex and Cursor") as its name and on hover.
import { useTranslation } from "react-i18next";
import { hasToolLogo, targetAgentId, ToolMark } from "./RulesToolsHeader";
import { toolList } from "./rulesSetupText";

/** Logos shown before the rest fold into "+N". */
const SHOWN = 4;

export function ToolMarks({ tools }: { readonly tools: readonly { readonly id: string; readonly name: string }[] }) {
  const { t, i18n } = useTranslation();
  if (tools.length === 0) return null;
  const names = tools.map((tool) => tool.name);
  const label = tools.length === 1 ? t("rulesSetup.skillList.tagOnly", { name: names[0] }) : t("rulesSetup.where.onlyIn", { tools: toolList(i18n.resolvedLanguage, names) });
  const shown = tools.slice(0, SHOWN);
  const more = tools.length - shown.length;
  return <span className="skills-tile-marks" role="img" aria-label={label} title={label}>
    {shown.map((tool) => hasToolLogo(targetAgentId(tool.id))
      ? <ToolMark key={tool.id} id={targetAgentId(tool.id)} badge="" />
      : <span key={tool.id} className="skills-tile-tag skills-tile-mark-name" aria-hidden="true">{tool.name}</span>)}
    {more > 0 && <span className="skills-tile-mark-more" aria-hidden="true">+{more}</span>}
  </span>;
}
