// SPDX-License-Identifier: AGPL-3.0-only
import { useTranslation } from "react-i18next";
import type { PluginSkills } from "../../../lib/tauri";
import { targetDisplayName } from "./RulesToolsHeader";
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

export function PluginSkillList({ groups, searching }: { groups: Map<string, PluginSkills[]>; searching: boolean }) {
  const { t } = useTranslation();
  const count = [...groups.values()].flat().reduce((n, item) => n + item.names.length, 0);
  return (
    <details className="plugin-skills" open={searching}>
      <summary><span>{t("rulesSetup.skillList.fromPlugins")}</span> <span className="plugin-skills-count">{count}</span></summary>
      <p>{t("rulesSetup.skillList.pluginEvidence")}</p>
      {[...groups].map(([tool, plugins]) => (
        <section key={tool}>
          <h3>{tool}</h3>
          {plugins.map(({ plugin, names }) => {
            const [name, market] = plugin.split("@");
            // Some caches use an opaque app id instead of a plugin name.
            const label = /^(app|dev)-[0-9a-f]{24,}$/i.test(name)
              ? t("rulesSetup.skillList.pluginIncludes", { name: names[0] }) : name;
            return (
              <details key={plugin} open={searching}>
                <summary>{label} {market && <span className="plugin-skills-source">{market}</span>} <span className="plugin-skills-count">{names.length}</span></summary>
                <ul>{names.map((skill) => <li key={skill}>{skill}</li>)}</ul>
              </details>
            );
          })}
        </section>
      ))}
    </details>
  );
}
