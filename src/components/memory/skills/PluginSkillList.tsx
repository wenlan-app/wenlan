// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useTranslation } from "react-i18next";
import type { PluginSkills } from "../../../lib/tauri";
import { targetAgentId, targetDisplayName, ToolMark } from "./RulesToolsHeader";
import { matchesQuery } from "./TileSearch";

// Keep plugin files outside the list of actionable skills, even on a name collision.
export function pluginGroups(rows: readonly PluginSkills[], query: string, tool: string | null) {
  const groups = new Map<string, PluginSkills[]>();
  for (const row of rows) {
    const label = targetDisplayName(row.tool);
    if (tool && label !== tool) continue;
    const names = row.names.filter((name) => matchesQuery(query, label, row.plugin, name));
    if (!names.length) continue;
    const plugins = groups.get(label) ?? [];
    plugins.push({ ...row, names });
    groups.set(label, plugins);
  }
  return groups;
}

function PluginTool({ tool, plugins, searching }: {
  tool: string; plugins: PluginSkills[]; searching: boolean;
}) {
  const { t } = useTranslation();
  const [choice, setChoice] = useState("");
  const count = plugins.reduce((sum, row) => sum + row.names.length, 0);
  const selected = plugins.find((row) => row.plugin === choice) ?? (searching ? plugins[0] : undefined);
  return (
    <section className="plugin-tool">
      <h3><ToolMark id={targetAgentId(plugins[0].tool)} badge={tool[0]} />{tool}</h3>
      <p>{t("rulesSetup.skillList.pluginTotal", { count: plugins.length })} · {t("rulesSetup.skillList.fileTotal", { count })}</p>
      <select aria-label={t("rulesSetup.skillList.pluginPicker", { tool })} value={selected?.plugin ?? ""}
        onChange={(event) => setChoice(event.target.value)}>
        {!searching && <option value="">{t("rulesSetup.skillList.browsePlugins")}</option>}
        {plugins.map(({ plugin, names }) => {
          const [name, market] = plugin.split("@");
          const label = /^(app|dev)-[0-9a-f]{24,}$/i.test(name)
            ? t("rulesSetup.skillList.pluginIncludes", { name: names[0] }) : name;
          return <option key={plugin} value={plugin}>{market ? `${label} (${market})` : label} · {names.length}</option>;
        })}
      </select>
      {selected && <ul>{selected.names.map((name) => <li key={name}>{name}</li>)}</ul>}
    </section>
  );
}

export function PluginSkillList({ groups, searching }: { groups: Map<string, PluginSkills[]>; searching: boolean }) {
  const { t } = useTranslation();
  const count = [...groups.values()].flat().reduce((n, item) => n + item.names.length, 0);
  return (
    <details className="plugin-skills" open={searching}>
      <summary><span>{t("rulesSetup.skillList.fromPlugins")}</span> <span className="plugin-skills-count">{t("rulesSetup.skillList.fileTotal", { count })}</span></summary>
      <p>{t("rulesSetup.skillList.pluginEvidence")}</p>
      <div className="plugin-tools">
        {[...groups].map(([tool, plugins]) => (
          <PluginTool key={tool} tool={tool} plugins={plugins} searching={searching} />
        ))}
      </div>
    </details>
  );
}
