// SPDX-License-Identifier: AGPL-3.0-only
import { Airplane, Browser, ChartLineUp, Code, Desktop, FileText, GithubLogo, GoogleDriveLogo, MagnifyingGlass, NotionLogo, Palette, Plug, PuzzlePiece, Scroll, SlackLogo, TerminalWindow, VideoCamera } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { PluginSkills } from "../../../lib/tauri";
import { hasToolLogo, targetAgentId, targetDisplayName, ToolMark } from "./RulesToolsHeader";
import { matchesQuery } from "./TileSearch";
import wenlanIcon from "../../../assets/icon.png";
import "./pluginDirectory.css";

type Connector = { readonly tool: string; readonly name: string };
type Plugin = { plugin: string; displayName?: string; iconPng?: string; sources: Map<string, string[]>; settings: Map<string, boolean | undefined>; skillIcons: Map<string, Map<string, string>> };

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
    ? names.length ? includes(names[0]) : includes(undefined)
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

const symbols = { plugin: PuzzlePiece, connector: Plug, skill: Scroll, video: VideoCamera,
  design: Palette, docs: FileText, code: Code, search: MagnifyingGlass, browser: Browser,
  terminal: TerminalWindow, analytics: ChartLineUp, computer: Desktop, travel: Airplane };

function symbolFor(name: string, kind: "skill" | "connector" | "plugin"): keyof typeof symbols {
  const title = name.toLowerCase();
  if (/video|movie|film|clip/.test(title)) return "video";
  if (/design|colou?r|illustrat|brand|(?:^|[-_])art(?:$|[-_])/.test(title)) return "design";
  if (/browser/.test(title)) return "browser";
  if (/computer|desktop/.test(title)) return "computer";
  if (/terminal|repl|shell|[-_]cli/.test(title)) return "terminal";
  if (/docs?|write|read|note|page/.test(title)) return "docs";
  if (/analytics|metrics|seo/.test(title)) return "analytics";
  if (/search|find|query|keyword/.test(title)) return "search";
  if (/travel|flight/.test(title)) return "travel";
  if (/code|dev|program/.test(title)) return "code";
  return kind;
}

function LocalImage({ src, children }: { readonly src: string; readonly children: ReactNode }) {
  const [failed, setFailed] = useState(false);
  return failed ? children : <img src={src} alt="" onError={() => setFailed(true)} />;
}

export function DirectoryMark({ name, iconPng, skill = false, connector = false, fallbackFor }: {
  readonly name: string; readonly iconPng?: string; readonly skill?: boolean; readonly connector?: boolean; readonly fallbackFor?: string;
}) {
  const id = name.toLowerCase().replace(/\s+/g, "-");
  const Mark = marks.get(id);
  const tool = targetAgentId(id);
  const fallbackKind = symbolFor(fallbackFor ?? name, skill ? "skill" : connector ? "connector" : "plugin");
  const Fallback = symbols[fallbackKind];
  const symbol = <Fallback className="plugin-directory-fallback" data-fallback={fallbackKind} size={30} />;
  // A standalone skill named after a tool need not be published by that tool.
  const branded = !skill || !!fallbackFor;
  const known = branded && Mark ? <Mark size={36} />
    : branded && typeof tool === "string" && hasToolLogo(tool) ? <ToolMark id={tool} badge="" /> : symbol;
  const src = iconPng ? `data:image/png;base64,${iconPng}` : branded && id === "wenlan" ? wenlanIcon : undefined;
  const tone = [...name].reduce((sum, character) => sum + character.charCodeAt(0), 0) % 3;
  return <span className="plugin-directory-mark" data-tone={tone} aria-hidden="true">
    {src ? <LocalImage key={src} src={src}>{known}</LocalImage> : known}
  </span>;
}

export function PluginDirectory({ rows, connectors, query, kind }: {
  readonly rows: readonly PluginSkills[]; readonly connectors: readonly Connector[]; readonly query: string; readonly kind: "plugins" | "connectors";
}) {
  const { t } = useTranslation();
  if (kind === "plugins") {
    const grouped = new Map<string, Plugin>();
    for (const plugin of pluginsById(rows)) {
      const allNames = [...new Set([...plugin.sources.values()].flat())];
      const label = pluginLabel(plugin, allNames, (name) => name ? t("rulesSetup.skillList.pluginIncludes", { name }) : t("rulesSetup.skillList.unnamedPlugin"));
      const key = label.toLocaleLowerCase();
      const existing = grouped.get(key);
      if (!existing) {
        grouped.set(key, plugin);
        continue;
      }
      existing.iconPng ??= plugin.iconPng;
      for (const [tool, names] of plugin.sources) {
        if (existing.sources.has(tool) && existing.settings.get(tool) !== plugin.settings.get(tool)) {
          existing.settings.set(tool, undefined);
        } else if (!existing.sources.has(tool) && plugin.settings.has(tool)) {
          existing.settings.set(tool, plugin.settings.get(tool));
        }
        existing.sources.set(tool, [...new Set([...(existing.sources.get(tool) ?? []), ...names])]);
      }
      for (const [tool, icons] of plugin.skillIcons) {
        existing.skillIcons.set(tool, new Map([...(existing.skillIcons.get(tool) ?? []), ...icons]));
      }
    }
    const all = [...grouped.values()];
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
      <DirectoryMark name={name} connector />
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
        <DirectoryMark name={plugin.displayName ?? plugin.plugin.split("@")[0]} iconPng={artwork ?? plugin.iconPng} skill fallbackFor={name} />
        <span className="plugin-directory-copy">
          <strong>{name}</strong>
          <span>{t("rulesSetup.skillList.bundledSource", { plugin: label, tool: sources.join(", ") })}</span>
        </span>
      </div>;
    });
  })}</div>;
}
