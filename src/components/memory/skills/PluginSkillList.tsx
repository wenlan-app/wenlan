// SPDX-License-Identifier: AGPL-3.0-only
import { Airplane, Browser, ChartLineUp, Code, Desktop, FileText, GithubLogo, GoogleDriveLogo, MagnifyingGlass, NotionLogo, Palette, Plug, PuzzlePiece, Scroll, SlackLogo, TerminalWindow, VideoCamera } from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { PluginSkills } from "../../../lib/tauri";
import { hasToolLogo, targetAgentId, targetDisplayName, ToolMark } from "./RulesToolsHeader";
import { matchesQuery } from "./TileSearch";
import wenlanIcon from "../../../../app/icons/128x128.png";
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
  browsermcp: "Browser MCP", keywordtool: "Keyword Tool", browser: "Browser", chrome: "Chrome", exa: "Exa", openseo: "OpenSEO", openai: "OpenAI", openaiDeveloperDocs: "OpenAI Developer Docs",
  pr: "PR", gpt: "GPT", eli5: "ELI5", acpx: "ACPX", cli: "CLI", api: "API", ai: "AI", seo: "SEO", mcp: "MCP", css: "CSS", pdf: "PDF", repl: "REPL",
  wenlan: "Wenlan", github: "GitHub", notion: "Notion", "google-drive": "Google Drive", gmail: "Gmail",
  vercel: "Vercel", supabase: "Supabase", codex: "Codex", slack: "Slack", context7: "Context7",
};

function word(name: string): string | undefined {
  return Object.prototype.hasOwnProperty.call(titles, name) ? titles[name] : undefined;
}

export function directoryName(name: string) {
  const known = word(name);
  if (known) return known;
  const words = name.replace(/([a-z])([A-Z])/g, "$1 $2").split(/[-_]+| +/).filter(Boolean);
  if (words.length < 2) return name;
  return words.map(part => word(part) ?? part[0].toUpperCase() + part.slice(1)).join(" ");
}

// These catalog names only control presentation. Other marketplaces retain
// their own heading, and no shared name confers trust or an enabled setting.
const groupedCatalogs = new Set(["openai-curated", "openai-curated-remote", "openai-bundled", "claude-plugins-official"]);
const opaqueId = /^(app|dev)-[0-9a-f]{24,}$/i;

function pluginLabel({ plugin: id, displayName: title }: Plugin, names: readonly string[], includes: (name: string | undefined) => string, showMarket = true): string {
  const [name, ...market] = id.split("@");
  const label = title ?? (opaqueId.test(name)
    ? names.length ? includes(names[0]) : includes(undefined)
    : directoryName(name));
  return showMarket && market.length ? `${label} (${market.join("@")})` : label;
}

/** The readable name a skill or package shows, starting with a capital. */
function capitalized(text: string) {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function readableName(name: string) {
  return capitalized(directoryName(name));
}

type Includes = (name: string | undefined) => string;
type PluginGroup = { key: string; label: string; packages: Plugin[] };

// One card per plugin: the same package across tools and the grouped catalogs.
function pluginGroups(rows: readonly PluginSkills[], includes: Includes): PluginGroup[] {
  const grouped = new Map<string, PluginGroup>();
  for (const plugin of pluginsById(rows)) {
    const [name, ...suffix] = plugin.plugin.split("@");
    const market = suffix.join("@");
    const curated = groupedCatalogs.has(market);
    const opaque = opaqueId.test(name);
    const label = pluginLabel(plugin, [...plugin.sources.values()].flat(), includes, !curated);
    const key = market || (opaque && !plugin.displayName)
      ? JSON.stringify([name, curated ? null : market])
      : JSON.stringify([(opaque ? plugin.displayName! : name).toLowerCase()]);
    const group = grouped.get(key) ?? { key, label, packages: [] };
    // A package's own manifest name beats a fallback taken from a sibling catalog.
    if (plugin.displayName && !group.packages.some(other => other.displayName)) group.label = label;
    group.packages.push(plugin);
    grouped.set(key, group);
  }
  return [...grouped.values()];
}

type GroupSkill = { name: string; sources: { plugin: Plugin; id: string; label: string; name: string; matches: boolean }[] };

/** Each skill once per plugin, names compared without case, keeping every tool and catalog that holds it. */
function groupSkills(group: PluginGroup, query = "", tool: string | null = null): GroupSkill[] {
  const skills = new Map<string, GroupSkill>();
  for (const plugin of group.packages) {
    for (const [id, names] of plugin.sources) {
      const label = targetDisplayName(id);
      for (const name of names) {
        const matches = matchesQuery(query, ...group.packages.map(other => other.displayName), plugin.plugin, directoryName(plugin.plugin.split("@")[0]), label, name, directoryName(name));
        const skill = skills.get(name.toLowerCase()) ?? { name, sources: [] };
        skill.sources.push({ plugin, id, label, name, matches });
        skills.set(name.toLowerCase(), skill);
      }
    }
  }
  return [...skills.values()].filter(({ sources }) =>
    sources.some(source => source.matches) && (!tool || sources.some(source => source.label === tool)));
}

const noLabel: Includes = () => "";

/** A skill in two apps or two catalogs is counted once within the same plugin. */
export function bundledCount(rows: readonly PluginSkills[], query = "", tool: string | null = null): number {
  return pluginGroups(rows, noLabel).reduce((total, group) => total + groupSkills(group, query, tool).length, 0);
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
  if (/terminal|repl\b|shell|[-_]cli\b/.test(title)) return "terminal";
  if (/docs?|write|read|note|page/.test(title)) return "docs";
  if (/analytics|metrics|seo\b/.test(title)) return "analytics";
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
  const symbol = <Fallback className="plugin-directory-fallback" data-fallback={fallbackKind} size={21} />;
  // A standalone skill named after a tool need not be published by that tool.
  const branded = !skill || !!fallbackFor;
  const known = branded && Mark ? <Mark size={24} />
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
  const includes: Includes = (name) => name ? t("rulesSetup.skillList.pluginIncludes", { name }) : t("rulesSetup.skillList.unnamedPlugin");
  if (kind === "plugins") {
    // Group for display only. Preserve each tool, package, and setting for inspection.
    const grouped = pluginGroups(rows, includes);
    const shown = grouped.filter(({ label, packages }) =>
      matchesQuery(query, label) || packages.some(plugin => [...plugin.sources].some(([id, names]) =>
        matchesQuery(query, label, plugin.plugin, plugin.displayName, targetDisplayName(id), ...names, ...names.map(directoryName)))));
    if (!shown.length) return <p className="plugin-directory-empty">{t(grouped.length ? "rulesSetup.skillList.directoryNoMatches" : "rulesSetup.skillList.directoryEmptyPlugins")}</p>;
    return <div className="plugin-directory">{shown.map((group) => {
      const { key, label, packages } = group;
      const sources = packages.flatMap(plugin => [...plugin.sources].map(([id, names]) => {
        const enabled = plugin.settings.get(id);
        const tool = targetDisplayName(id);
        const status = t(enabled === undefined ? "rulesSetup.skillList.pluginCached"
          : enabled ? "rulesSetup.skillList.pluginOn" : "rulesSetup.skillList.pluginOff", { tool });
        return { id, names, tool, status, plugin: plugin.plugin };
      }));
      const tools = [...new Set(sources.map(source => source.tool))];
      // Match the Skills tab: a skill held by several tools or catalogs counts once.
      const skills = groupSkills(group);
      const count = skills.length;
      const first = packages[0];
      return <details className="plugin-directory-entry" key={key}>
        <summary>
          <DirectoryMark name={first.displayName ?? first.plugin.split("@")[0]} iconPng={packages.find(p => p.iconPng)?.iconPng} />
          <span className="plugin-directory-copy">
            <strong>{label}</strong>
            <span>{sources.length === 1 ? sources[0].status : tools.join(", ")}
              {sources.length > tools.length && " · " + t("review.sources", { count: sources.length })}
              {count > 0 && " · " + t("rulesSetup.where.skillsN", { count })}</span>
          </span>
        </summary>
        <div className="plugin-directory-detail">
          <p>{t("rulesSetup.skillList.pluginEvidence")}</p>
          {sources.map(({ plugin, id, status, tool }) => {
            const market = plugin.split("@").slice(1).join("@");
            return <div key={JSON.stringify([plugin, id])}>
              <span className="plugin-directory-source">{sources.length > 1 ? status : tool}{market && " · " + market}</span>
            </div>;
          })}
          {skills.length > 0 && <ul>{skills.map(skill => <li key={skill.name.toLowerCase()} title={skill.name}>
            {readableName(skill.name)}{tools.length > 1 && " · " + [...new Set(skill.sources.map(source => source.label))].join(", ")}
          </li>)}</ul>}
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
    .filter(([name, tools]) => [...tools].some((tool) => matchesQuery(query, name, directoryName(name), targetDisplayName(tool))));
  if (!shown.length) return <p className="plugin-directory-empty">{t(grouped.size ? "rulesSetup.skillList.directoryNoMatches" : "rulesSetup.skillList.directoryEmptyConnectors")}</p>;
  return <>
    <p className="plugin-directory-scope">{t("rulesSetup.skillList.connectorScope")}</p>
    <div className="plugin-directory">{shown.map(([name, tools]) => (
      <div className="plugin-directory-entry plugin-directory-connector" key={name}>
      <DirectoryMark name={name} connector />
      <span className="plugin-directory-copy">
        <strong title={name}>{directoryName(name)}</strong>
        <span>{t("rulesSetup.skillList.configuredIn", { tool: [...tools].map(targetDisplayName).join(", ") })}</span>
      </span>
    </div>
  ))}</div></>;
}

export function BundledSkills({ rows, query, tool }: {
  readonly rows: readonly PluginSkills[]; readonly query: string; readonly tool: string | null;
}) {
  const { t } = useTranslation();
  const includes: Includes = (name) => name ? t("rulesSetup.skillList.pluginIncludes", { name }) : t("rulesSetup.skillList.unnamedPlugin");
  return <div className="bundled-skills">{pluginGroups(rows, includes).flatMap((group) => {
    const first = group.packages[0];
    const packageIcon = group.packages.find(plugin => plugin.iconPng)?.iconPng;
    return groupSkills(group, query, tool).map(({ name, sources }) => {
      const tools = [...new Set(sources.map(source => source.label))];
      const artwork = sources.map(source => source.plugin.skillIcons.get(source.id)?.get(source.name)).find(Boolean);
      return <div className="bundled-skill" key={JSON.stringify([group.key, name.toLowerCase()])}>
        <DirectoryMark name={first.displayName ?? first.plugin.split("@")[0]} iconPng={artwork ?? packageIcon} skill fallbackFor={name} />
        <span className="plugin-directory-copy">
          <strong title={name}>{readableName(name)}</strong>
          <span>{t("rulesSetup.skillList.bundledSource", { plugin: capitalized(group.label), tool: tools.join(", ") })}</span>
        </span>
      </div>;
    });
  })}</div>;
}
