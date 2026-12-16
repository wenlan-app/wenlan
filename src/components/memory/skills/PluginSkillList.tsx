// SPDX-License-Identifier: AGPL-3.0-only
import { Airplane, Browser, ChartLineUp, Code, Desktop, FileText, GithubLogo, GoogleDriveLogo, MagnifyingGlass, NotionLogo, Palette, Plug, PuzzlePiece, Scroll, SlackLogo, TerminalWindow, VideoCamera } from "@phosphor-icons/react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { PluginSkills } from "../../../lib/tauri";
import { hasToolLogo, targetAgentId, targetDisplayName, ToolMark } from "./RulesToolsHeader";
import { matchesQuery } from "./TileSearch";
import { ALL_PLACES, ToolFilterChips } from "./ToolFilterChips";
import { ToolMarks } from "./ToolMarks";
import wenlanIcon from "../../../../app/icons/128x128.png";
import "./pluginDirectory.css";

type Connector = { readonly tool: string; readonly name: string };
type Plugin = { plugin: string; displayName?: string; iconPng?: string; sources: Map<string, string[]>; settings: Map<string, boolean | undefined>; skillIcons: Map<string, Map<string, string>>; description?: string; skillDescriptions: Map<string, string>; connectors: Set<string> };

// Only identical plugin identifiers are grouped. Marketplace suffixes distinguish sources.
function pluginsById(rows: readonly PluginSkills[]): Plugin[] {
  const plugins = new Map<string, Plugin>();
  for (const row of rows) {
    const plugin: Plugin = plugins.get(row.plugin) ?? { plugin: row.plugin, sources: new Map(), settings: new Map(), skillIcons: new Map(), skillDescriptions: new Map(), connectors: new Set() };
    plugin.displayName ??= row.displayName;
    plugin.iconPng ??= row.iconPng;
    plugin.description ??= row.description;
    for (const [name, description] of Object.entries(row.skillDescriptions ?? {})) if (!plugin.skillDescriptions.has(name.toLowerCase())) plugin.skillDescriptions.set(name.toLowerCase(), description);
    for (const connector of row.connectors ?? []) plugin.connectors.add(connector);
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
  sdk: "SDK", cdn: "CDN", cicd: "CI/CD", ui: "UI", ux: "UX", ci: "CI", url: "URL", html: "HTML", sql: "SQL", llm: "LLM",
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

const stateKey = (enabled: boolean | undefined) => enabled === undefined ? "rulesSetup.skillList.pluginStateCached" : enabled ? "rulesSetup.skillList.pluginStateOn" : "rulesSetup.skillList.pluginStateOff";
const statusKey = (enabled: boolean | undefined) => enabled === undefined ? "rulesSetup.skillList.pluginCached" : enabled ? "rulesSetup.skillList.pluginOn" : "rulesSetup.skillList.pluginOff";

export function PluginDirectory({ rows, connectors, query, kind, onOpen }: {
  readonly rows: readonly PluginSkills[]; readonly connectors: readonly Connector[]; readonly query: string; readonly kind: "plugins" | "connectors";
  readonly onOpen?: (key: string, skill?: string) => void;
}) {
  const { t } = useTranslation();
  // The tool whose entries show, by name; null for every tool. The same chips as the Skills tab.
  const [tool, setTool] = useState<string | null>(null);
  const includes: Includes = (name) => name ? t("rulesSetup.skillList.pluginIncludes", { name }) : t("rulesSetup.skillList.unnamedPlugin");
  const grouped = pluginGroups(rows, includes);
  const listedIn = (tools: string) => t("rulesSetup.skillList.configuredIn", { tool: tools });
  // The Skills tab's own filter: "All · N" and Tools, which opens one chip per tool.
  const chips = (all: number, toolsOf: readonly (readonly string[])[]) => {
    const counts = new Map<string, { id: string; count: number }>();
    for (const ids of toolsOf) for (const [name, id] of new Map(ids.map(id => [targetDisplayName(id), id]))) counts.set(name, { id, count: (counts.get(name)?.count ?? 0) + 1 });
    // A chosen tool narrows the list only while there is another tool to choose.
    const shownTool = tool !== null && counts.size > 1 && counts.has(tool) ? tool : null;
    // "All" is the pressed chip only while no tool narrows the list; one tool alone needs no Tools chip.
    return { shownTool, row: all > 0 && <ToolFilterChips all={all} everywhere={0} some={0} spaces={[]} place={shownTool === null ? ALL_PLACES : { kind: "some" }} onPlace={() => setTool(null)}
      tools={counts.size > 1 ? [...counts].sort(([a], [b]) => a.localeCompare(b)).map(([name, { id, count }]) => ({ name, id, count })) : []}
      active={shownTool} onChange={setTool} label={t("rulesSetup.where.placeLabel")} toolsLabel={t("rulesSetup.skillList.filterLabel")} /> };
  };
  if (kind === "plugins") {
    const { shownTool, row } = chips(grouped.length, grouped.map(({ packages }) => packages.flatMap(plugin => [...plugin.sources.keys()])));
    const shown = grouped.filter(({ label, packages }) =>
      (shownTool === null || packages.some(plugin => [...plugin.sources.keys()].some(id => targetDisplayName(id) === shownTool)))
      && (matchesQuery(query, label) || packages.some(plugin => [...plugin.sources].some(([id, names]) =>
        matchesQuery(query, label, plugin.plugin, plugin.displayName, targetDisplayName(id), ...names, ...names.map(directoryName))))));
    if (!shown.length) return <>{row}<p className="plugin-directory-empty">{t(grouped.length ? "rulesSetup.skillList.directoryNoMatches" : "rulesSetup.skillList.directoryEmptyPlugins")}</p></>;
    return <>{row}<div className="plugin-directory">{shown.map((group) => {
      const { key, label, packages } = group;
      const sources = packages.flatMap(plugin => [...plugin.sources].map(([id]) => ({ id, enabled: plugin.settings.get(id) })));
      const tools = [...new Set(sources.map(source => targetDisplayName(source.id)))];
      const first = packages[0];
      // Match the Skills tab: a skill held by several tools or catalogs counts once.
      const count = groupSkills(group).length;
      return <button type="button" className="plugin-directory-entry plugin-directory-button" key={key} onClick={() => onOpen?.(key)}>
        <DirectoryMark name={first.displayName ?? first.plugin.split("@")[0]} iconPng={packages.find(p => p.iconPng)?.iconPng} />
        <span className="plugin-directory-copy"><strong>{label}</strong>
          <span className="plugin-directory-line">
            {[sources.length === 1 && t(stateKey(sources[0].enabled)), sources.length > tools.length && t("review.sources", { count: sources.length }), count > 0 && t("rulesSetup.where.skillsN", { count })]
              .filter(Boolean).map(text => <span key={String(text)}>{text}</span>)}
            <ToolMarks tools={sources.map(source => ({ id: source.id, name: targetDisplayName(source.id) }))} label={listedIn} /></span></span>
      </button>;
    })}</div></>;
  }
  const connectorGroups = new Map<string, Set<string>>();
  for (const connector of connectors) {
    const tools = connectorGroups.get(connector.name) ?? new Set<string>();
    tools.add(connector.tool);
    connectorGroups.set(connector.name, tools);
  }
  const { shownTool, row } = chips(connectorGroups.size, [...connectorGroups.values()].map(tools => [...tools]));
  const shown = [...connectorGroups].sort(([a], [b]) => a.localeCompare(b))
    .filter(([, tools]) => shownTool === null || [...tools].some(id => targetDisplayName(id) === shownTool))
    .filter(([name, tools]) => [...tools].some((tool) => matchesQuery(query, name, directoryName(name), targetDisplayName(tool))));
  if (!shown.length) return <>{row}<p className="plugin-directory-empty">{t(connectorGroups.size ? "rulesSetup.skillList.directoryNoMatches" : "rulesSetup.skillList.directoryEmptyConnectors")}</p></>;
  return <>
    {row}
    <div className="plugin-directory">{shown.map(([name, tools]) => {
      const group = soleDeclarer(grouped, name, tools);
      // The same item carries the same mark on both tabs: its declaring plugin's, else, when no plugin declares it, that of the one same-named plugin in a tool that lists it.
      const twin = group ?? (declarers(grouped, name, tools).length ? undefined : sameNamed(grouped, name, tools));
      const content = <><DirectoryMark name={name} connector iconPng={twin?.packages.find(plugin => plugin.iconPng)?.iconPng} /><span className="plugin-directory-copy">
        <strong title={name}>{directoryName(name)}</strong>
        <span className="plugin-directory-line"><span>{group ? t("rulesSetup.skillList.fromPlugin", { name: group.label }) : t("rulesSetup.skillList.fromSettings")}</span>
          <ToolMarks tools={[...tools].map(id => ({ id, name: targetDisplayName(id) }))} label={listedIn} /></span>
      </span></>;
      return group ? <button type="button" className="plugin-directory-entry plugin-directory-button" key={name} onClick={() => onOpen?.(group.key)}>{content}</button>
        : <div className="plugin-directory-entry plugin-directory-connector" key={name}>{content}</div>;
    })}</div>
    <p className="plugin-directory-scope">{t("rulesSetup.skillList.connectorScope")}</p></>;
}

// The one plugin of a configuring tool that declares this connector name, or none when several do: a shared name can mean another service.
function declarers<G extends ReturnType<typeof pluginGroups>[number]>(groups: readonly G[], name: string, tools: ReadonlySet<string>): G[] {
  return groups.filter(item => item.packages.some(plugin => [...plugin.sources.keys()].some(id => tools.has(id))
    && [...plugin.connectors].some(connector => connector.toLowerCase() === name.toLowerCase())));
}

function soleDeclarer<G extends ReturnType<typeof pluginGroups>[number]>(groups: readonly G[], name: string, tools: ReadonlySet<string>): G | undefined {
  const declaring = declarers(groups, name, tools);
  return declaring.length === 1 ? declaring[0] : undefined;
}

const plain = (name: string) => name.toLowerCase().replace(/[^a-z0-9]/g, "");

// The one plugin with this connector's own name in a tool that lists the connector. It lends its mark only, never a link.
function sameNamed<G extends ReturnType<typeof pluginGroups>[number]>(groups: readonly G[], name: string, tools: ReadonlySet<string>): G | undefined {
  const named = groups.filter(item => item.packages.some(plugin => [...plugin.sources.keys()].some(id => tools.has(id))
    && [plugin.plugin.split("@")[0], plugin.displayName].some(own => own !== undefined && plain(own) === plain(name) && plain(name) !== "")));
  return named.length === 1 ? named[0] : undefined;
}

export function PluginView({ rows, groupKey, highlight, connectors = [] }: { readonly rows: readonly PluginSkills[]; readonly groupKey: string; readonly highlight?: string; readonly connectors?: readonly { readonly tool: string; readonly name: string }[] }) {
  const { t } = useTranslation();
  const selected = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!highlight) return;
    selected.current?.scrollIntoView?.({ block: "center" });
    selected.current?.focus({ preventScroll: true });
  }, [highlight]);
  const includes: Includes = (name) => name ? t("rulesSetup.skillList.pluginIncludes", { name }) : t("rulesSetup.skillList.unnamedPlugin");
  const groups = pluginGroups(rows, includes);
  const group = groups.find(item => item.key === groupKey);
  if (!group) return null;
  const { packages, label } = group;
  const first = packages[0];
  const sources = packages.flatMap(plugin => [...plugin.sources].map(([id]) => ({ id, plugin: plugin.plugin, market: rows.find(row => row.tool === id && row.plugin === plugin.plugin)?.market, enabled: plugin.settings.get(id) })));
  const tools = [...new Set(sources.map(source => targetDisplayName(source.id)))];
  const summary = sources.every(source => source.enabled === sources[0].enabled) ? t(statusKey(sources[0].enabled), { tool: tools.join(", ") }) : tools.join(", ");
  const skills = groupSkills(group);
  // Name a skill's tools only when they are not every tool this plugin's skills come from.
  const skillTools = (skill: (typeof skills)[number]) => [...new Set(skill.sources.map(source => source.label))];
  const allTools = new Set(skills.flatMap(skillTools));
  const declared = [...new Map(packages.flatMap(plugin => [...plugin.connectors]).map(name => [name.toLowerCase(), name])).values()];
  const description = packages.find(plugin => plugin.description)?.description;
  const icon = packages.find(p => p.iconPng)?.iconPng;
  // Same rule as the Connectors tab; a name no tool configures is judged by this plugin's own tools.
  const ownTools = new Set(packages.flatMap(plugin => [...plugin.sources.keys()]));
  const declaredOnlyHere = (name: string) => {
    const configured = new Set(connectors.filter(item => item.name.toLowerCase() === name.toLowerCase()).map(item => item.tool));
    return soleDeclarer(groups, name, configured.size ? configured : ownTools)?.key === group.key;
  };
  return <div className="plugin-view">
    <div className="plugin-view-heading"><DirectoryMark name={first.displayName ?? first.plugin.split("@")[0]} iconPng={icon} />
      <div><h1>{label}</h1><p>{summary}</p>{description && <p>{description}</p>}</div></div>
    {skills.length > 0 && <section><h2>{t("sidebar.skills")}</h2><div className="plugin-directory">{skills.map(skill => {
      const isSelected = skill.name.toLowerCase() === highlight?.toLowerCase();
      const detail = skill.sources.map(source => source.plugin.skillDescriptions.get(source.name.toLowerCase())).find(Boolean);
      return <div ref={isSelected ? selected : undefined} tabIndex={isSelected ? -1 : undefined} data-highlighted={isSelected || undefined} className="plugin-view-tile" key={skill.name.toLowerCase()}>
        <span className="plugin-view-name"><strong>{readableName(skill.name)}</strong>
          {skillTools(skill).length < allTools.size && <small>{t("rulesSetup.skillList.tagOnly", { name: skillTools(skill).join(", ") })}</small>}</span>
        {detail && <span>{detail}</span>}
      </div>;
    })}</div></section>}
    {declared.length > 0 && <section><h2>{t("sections.connectors")}</h2><div className="plugin-directory">{declared.map(name => <div className="plugin-directory-entry plugin-directory-connector" key={name.toLowerCase()}>
      <DirectoryMark name={name} connector iconPng={declaredOnlyHere(name) ? icon : undefined} /><span className="plugin-directory-copy"><strong title={name}>{directoryName(name)}</strong></span></div>)}</div></section>}
    {sources.length > 0 && <section><h2>{t("rulesSetup.skillList.pluginSources")}</h2>{sources.length > 1 && <p className="plugin-view-description">{t("rulesSetup.skillList.pluginEvidence")}</p>}
      <div className="plugin-directory">{sources.map(({ plugin, id, market, enabled }) => <div className="plugin-directory-entry plugin-directory-connector" key={JSON.stringify([plugin, id])}>
        <DirectoryMark name={id} /><span className="plugin-directory-copy"><strong>{t(statusKey(enabled), { tool: targetDisplayName(id) })}</strong>{market && <span>{directoryName(market)}</span>}</span>
      </div>)}</div></section>}
  </div>;
}

export function BundledSkills({ rows, query, tool, onOpen }: {
  readonly rows: readonly PluginSkills[]; readonly query: string; readonly tool: string | null; readonly onOpen?: (key: string, skill?: string) => void;
}) {
  const { t } = useTranslation();
  const includes: Includes = (name) => name ? t("rulesSetup.skillList.pluginIncludes", { name }) : t("rulesSetup.skillList.unnamedPlugin");
  return <div className="bundled-skills">{pluginGroups(rows, includes).flatMap((group) => {
    const first = group.packages[0];
    const packageIcon = group.packages.find(plugin => plugin.iconPng)?.iconPng;
    return groupSkills(group, query, tool).map(({ name, sources }) => {
      const artwork = sources.map(source => source.plugin.skillIcons.get(source.id)?.get(source.name)).find(Boolean);
      return <button type="button" className="bundled-skill" key={JSON.stringify([group.key, name.toLowerCase()])} onClick={() => onOpen?.(group.key, name)}>
        <DirectoryMark name={first.displayName ?? first.plugin.split("@")[0]} iconPng={artwork ?? packageIcon} skill fallbackFor={name} />
        <span className="plugin-directory-copy"><strong title={name}>{readableName(name)}</strong>
          <span className="plugin-directory-line"><span>{capitalized(group.label)}</span>
            <ToolMarks tools={sources.map(source => ({ id: source.id, name: source.label }))} label={tools => t("rulesSetup.skillList.bundledSource", { plugin: capitalized(group.label), tool: tools })} /></span></span>
      </button>;
    });
  })}</div>;
}
