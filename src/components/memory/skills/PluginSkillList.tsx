// SPDX-License-Identifier: AGPL-3.0-only
import { GithubLogo, GoogleDriveLogo, NotionLogo, SlackLogo } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import type { PluginSkills } from "../../../lib/tauri";
import { targetAgentId, targetDisplayName, ToolMark } from "./RulesToolsHeader";
import { matchesQuery } from "./TileSearch";
import wenlanIcon from "../../../assets/icon.png";
import "./pluginDirectory.css";

type Connector = { readonly tool: string; readonly name: string };
type Plugin = { plugin: string; displayName?: string; iconPng?: string; sources: Map<string, string[]>; settings: Map<string, boolean>; skillIcons: Map<string, Map<string, string>> };

// Only identical plugin identifiers are grouped. Marketplace suffixes distinguish sources.
function pluginsById(rows: readonly PluginSkills[]): Plugin[] {
  const plugins = new Map<string, Plugin>();
  for (const row of rows) {
    const plugin: Plugin = plugins.get(row.plugin) ?? { plugin: row.plugin, sources: new Map(), settings: new Map(), skillIcons: new Map() };
    plugin.displayName ??= row.displayName;
    plugin.iconPng ??= row.iconPng;
    if (row.skillIcons) plugin.skillIcons.set(row.tool, new Map(Object.entries(row.skillIcons)));
    if (row.configuredEnabled !== undefined) plugin.settings.set(row.tool, row.configuredEnabled);
    const names = plugin.sources.get(row.tool) ?? [];
    for (const name of row.names) if (!names.includes(name)) names.push(name);
    plugin.sources.set(row.tool, names);
    plugins.set(row.plugin, plugin);
  }
  return [...plugins.values()].sort((a, b) => (a.displayName ?? a.plugin).localeCompare(b.displayName ?? b.plugin));
}

const titles: Record<string, string> = {
  wenlan: "Wenlan", github: "GitHub", notion: "Notion", "google-drive": "Google Drive", gmail: "Gmail",
  vercel: "Vercel", supabase: "Supabase", codex: "Codex", slack: "Slack", context7: "Context7",
};

const displayName = (name: string) => Object.prototype.hasOwnProperty.call(titles, name) ? titles[name] : name;

function pluginLabel({ plugin: id, displayName: title }: Plugin, names: readonly string[], includes: (name: string | undefined) => string): string {
  const [name, ...market] = id.split("@");
  const label = title ?? (/^(app|dev)-[0-9a-f]{24,}$/i.test(name)
    ? names.length ? includes(names[0]) : `${includes(undefined)} · ${name.slice(-6)}`
    : displayName(name));
  return market.length ? `${label} (${market.join("@")})` : label;
}

function filteredNames(plugin: Plugin, query: string, tool: string | null) {
  return [...plugin.sources].flatMap(([id, names]) => {
    const label = targetDisplayName(id);
    if (tool && label !== tool) return [];
    return names.filter((name) => matchesQuery(query, plugin.plugin, plugin.displayName, displayName(plugin.plugin.split("@")[0]), label, name)).map((name) => ({ id, label, name }));
  });
}

/** A skill in two apps is counted once within the same package. */
export function bundledCount(rows: readonly PluginSkills[], query = "", tool: string | null = null): number {
  return pluginsById(rows).reduce((total, plugin) =>
    total + new Set(filteredNames(plugin, query, tool).map(item => item.name)).size, 0);
}

const marks = new Map([["notion", NotionLogo], ["github", GithubLogo], ["google-drive", GoogleDriveLogo], ["slack", SlackLogo]]);

export function DirectoryMark({ name, iconPng, skill = false }: {
  readonly name: string; readonly iconPng?: string; readonly skill?: boolean;
}) {
  const id = name.toLowerCase().replace(/\s+/g, "-");
  const letter = name.trim()[0]?.toUpperCase() ?? "?";
  const Mark = marks.get(id);
  // Known marks are reused; unrecognised names get a quiet monogram.
  const tone = [...name].reduce((sum, character) => sum + character.charCodeAt(0), 0) % 3;
  return <span className="plugin-directory-mark" data-tone={tone} aria-hidden="true">
    {iconPng ? <img src={`data:image/png;base64,${iconPng}`} alt="" />
      : skill ? <span className="rules-tools-badge">{letter}</span>
      : id === "wenlan" ? <img src={wenlanIcon} alt="" />
      : Mark ? <Mark size={36} aria-hidden /> : <ToolMark id={targetAgentId(id)} badge={letter} />}
  </span>;
}

export function PluginDirectory({ rows, connectors, query, kind }: {
  readonly rows: readonly PluginSkills[]; readonly connectors: readonly Connector[]; readonly query: string; readonly kind: "plugins" | "connectors";
}) {
  const { t } = useTranslation();
  if (kind === "plugins") {
    const all = pluginsById(rows);
    const shown = all.map((plugin) => ({ plugin, names: filteredNames(plugin, query, null) })).filter(({ plugin, names }) =>
      names.length > 0 || matchesQuery(query, plugin.plugin, plugin.displayName, displayName(plugin.plugin.split("@")[0]), ...[...plugin.sources.keys()].map(targetDisplayName)));
    if (!shown.length) return <p className="plugin-directory-empty">{t(all.length ? "rulesSetup.skillList.directoryNoMatches" : "rulesSetup.skillList.directoryEmptyPlugins")}</p>;
    return <div className="plugin-directory">{shown.map(({ plugin, names }) => {
      const allNames = [...new Set([...plugin.sources.values()].flat())];
      const label = pluginLabel(plugin, allNames, (name) => name ? t("rulesSetup.skillList.pluginIncludes", { name }) : t("rulesSetup.skillList.unnamedPlugin"));
      const count = allNames.length ? t("rulesSetup.where.skillsN", { count: allNames.length }) : "";
      return <details className="plugin-directory-entry" key={plugin.plugin}>
        <summary>
          <DirectoryMark name={plugin.displayName ?? plugin.plugin.split("@")[0]} iconPng={plugin.iconPng} />
          <span className="plugin-directory-copy">
            <strong>{label}</strong>
            {[...plugin.sources.keys()].map(id => {
              const enabled = plugin.settings.get(id);
              const status = t(enabled === undefined ? "rulesSetup.skillList.pluginCached"
                : enabled ? "rulesSetup.skillList.pluginOn" : "rulesSetup.skillList.pluginOff", { tool: targetDisplayName(id) });
              return <span key={id}>{status}{plugin.sources.size === 1 && count ? " · " + count : ""}</span>;
            })}
            {plugin.sources.size > 1 && count && <span>{count}</span>}
          </span>
        </summary>
        <div className="plugin-directory-detail">
          <p>{t("rulesSetup.skillList.pluginEvidence")}</p>
          {[...plugin.sources.keys()].filter((id) => !allNames.length || names.some((item) => item.id === id)).map((id) => (
            <div key={id}>
              <span className="plugin-directory-source">{targetDisplayName(id)}</span>
              <ul>{names.filter((item) => item.id === id).map((item) => <li key={item.name}>{item.name}</li>)}</ul>
            </div>
          ))}
        </div>
      </details>;
    })}</div>;
  }
  const grouped = new Map<string, Set<string>>();
  for (const connector of connectors) {
    const tools = grouped.get(connector.name) ?? new Set<string>();
    tools.add(connector.tool);
    grouped.set(connector.name, tools);
  }
  const shown = [...grouped].sort(([a], [b]) => a.localeCompare(b))
    .filter(([name, tools]) => [...tools].some((tool) => matchesQuery(query, name, displayName(name), targetDisplayName(tool))));
  if (!shown.length) return <p className="plugin-directory-empty">{t(grouped.size ? "rulesSetup.skillList.directoryNoMatches" : "rulesSetup.skillList.directoryEmptyConnectors")}</p>;
  return <>
    <p className="plugin-directory-scope">{t("rulesSetup.skillList.connectorScope")}</p>
    <div className="plugin-directory">{shown.map(([name, tools]) => (
      <div className="plugin-directory-entry plugin-directory-connector" key={name}>
      <DirectoryMark name={name} />
      <span className="plugin-directory-copy">
        <strong>{displayName(name)}</strong>
        <span>{t("rulesSetup.skillList.configuredIn", { tool: [...tools].map(targetDisplayName).join(", ") })}</span>
      </span>
    </div>
  ))}</div></>;
}

export function BundledSkills({ rows, query, tool }: {
  readonly rows: readonly PluginSkills[]; readonly query: string; readonly tool: string | null;
}) {
  const { t } = useTranslation();
  return <div className="bundled-skills">{pluginsById(rows).flatMap((plugin) => {
    const names = filteredNames(plugin, query, tool);
    const allNames = [...new Set([...plugin.sources.values()].flat())];
    const label = pluginLabel(plugin, allNames, (name) => name ? t("rulesSetup.skillList.pluginIncludes", { name }) : t("rulesSetup.skillList.unnamedPlugin"));
    return [...new Set(names.map((item) => item.name))].map((name) => {
      const matches = names.filter((item) => item.name === name);
      const sources = [...new Set(matches.map((item) => item.label))];
      const artwork = matches.map(({ id }) => plugin.skillIcons.get(id)?.get(name)).find(Boolean);
      return <div className="bundled-skill" key={JSON.stringify([plugin.plugin, name])}>
        <DirectoryMark name={plugin.displayName ?? plugin.plugin.split("@")[0]} iconPng={artwork ?? plugin.iconPng} />
        <span className="plugin-directory-copy">
          <strong>{name}</strong>
          <span>{t("rulesSetup.skillList.bundledSource", { plugin: label, tool: sources.join(", ") })}</span>
        </span>
      </div>;
    });
  })}</div>;
}
