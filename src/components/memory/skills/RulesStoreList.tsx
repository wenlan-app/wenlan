// SPDX-License-Identifier: AGPL-3.0-only
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { getPersonalRulesOverview, type PersonalRulesOverview, type Page } from "../../../lib/tauri";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { useScope } from "../team/scope";
import { targetAgentId, targetDisplayName, toolDisplayName } from "./RulesToolsHeader";
import { toolList } from "./rulesSetupText";
import { isHowIWorkPage, parseHowIWorkLines } from "./howIWorkModel";
import { BUSY_RETRY, RULES_OVERVIEW_QUERY_KEY, readHealth } from "./useRulesSetup";
import { ALL_PLACES, inPlace, reachOf, ToolFilterChips } from "./ToolFilterChips";
import { matchesQuery, TileSearch } from "./TileSearch";
import { WhereChip, type Where } from "./WhereChip";
import { ToolMarks } from "./ToolMarks";
import { useTileListState } from "./tileListMemory";
import "./findSkills.css";
import { RulesReadState } from "./RulesReadState";
import "./rulesSetup.css";


export interface RuleGroup { readonly heading: string | null; readonly body: string; readonly rules: number }

/** Splits rule text at its `##` headings. Generated comments and the file's
 *  own `#` title are not rules, so they are left out. */
export function ruleGroups(text: string): RuleGroup[] {
  const lines = text.replace(/\r\n?/g, "\n").replace(/<!--[\s\S]*?(?:-->|$)/g, "").split("\n");
  const groups: { heading: string | null; lines: string[]; rules: number }[] = [{ heading: null, lines: [], rules: 0 }];
  let fence: string | null = null;
  for (const line of lines) {
    const current = groups[groups.length - 1];
    // Inside a fenced code block every line is text: no headings, no rules.
    const marker = /^\s*(`{3,}|~{3,})/.exec(line)?.[1];
    if (fence) {
      if (marker && marker[0] === fence[0] && marker.length >= fence.length) fence = null;
      current.lines.push(line);
      continue;
    }
    if (marker) { fence = marker; current.lines.push(line); continue; }
    if (/^#\s/.test(line)) continue;
    const heading = /^##\s+(.*)$/.exec(line);
    if (heading) { groups.push({ heading: heading[1].trim(), lines: [], rules: 0 }); continue; }
    current.lines.push(line);
    // A rule is a list item: "-", "*" or "+" bullets, or numbered "1." / "1)".
    if (/^\s*(?:[-*+]|\d+[.)])\s+\S/.test(line)) current.rules += 1;
  }
  const filled = groups
    .map(({ heading, lines: body, rules }) => ({ heading, body: body.join("\n").trim(), rules }))
    .filter((group) => group.body.length > 0);
  // A bare label ("PR proof") is no tile: it joins the group after it, or the one before it
  // when it is last; a text of nothing else keeps its groups as they are.
  const merged: RuleGroup[] = [];
  let carried = "";
  for (const group of filled) {
    if (isBareLabel(group)) { carried += `${carried ? "\n\n" : ""}${group.heading ? `### ${group.heading}\n\n` : ""}${group.body}`; continue; }
    merged.push(carried ? { ...group, body: `${carried}\n\n${group.body}` } : group);
    carried = "";
  }
  if (carried && merged.length > 0) merged[merged.length - 1] = { ...merged[merged.length - 1], body: `${merged[merged.length - 1].body}\n\n${carried}` };
  // A text that is nothing but short lines still shows: a one-line rule ("Use pnpm") is never lost.
  return merged.length > 0 ? merged : filled;
}

/** A group with no rule whose whole text is one short line of a few words, with
 *  no sentence in it: a label, not something to read. */
function isBareLabel(group: RuleGroup): boolean {
  if (group.rules > 0 || group.body.includes("\n") || /^\s*(?:`{3,}|~{3,})/.test(group.body)) return false;
  // Chinese and Japanese have no spaces between words: there a label is a few characters.
  if (/[\u3040-\u30ff\u3400-\u9fff\uf900-\ufaff]/u.test(group.body)) return group.body.length <= 8 && !/[。！？：]$/.test(group.body);
  return group.body.split(/\s+/).length <= 4 && group.body.length <= 32 && !/[.!?:。！？：]$/.test(group.body);
}

/** Read-only view of the rules every tool gets and each tool's own lines.
 *  Changing a rule stays a plan the person applies in To review. */
export function useRulesOverview(enabled = true) {
  const example = useExampleWikiActive();
  const { team } = useScope();
  return useQuery<PersonalRulesOverview>({
    queryKey: RULES_OVERVIEW_QUERY_KEY,
    queryFn: getPersonalRulesOverview,
    staleTime: 30_000,
    ...BUSY_RETRY,
    // Personal rules live on this computer: the Review fixture, the example
    // wiki and a team's library have none to show.
    enabled: enabled && !__WENLAN_REVIEW__ && !example && !team,
  });
}

/** A shared rule tile is known by its heading, so it keeps its key when
 *  groups above it come or go; one without a heading, or a repeated one,
 *  by its place. */
function sharedRuleKeys(groups: readonly RuleGroup[]): string[] {
  const seen = new Set<string>();
  return groups.map((group, index) => {
    const key = group.heading && !seen.has(group.heading) ? `shared-h:${group.heading}` : `shared-i:${index}`;
    if (group.heading) seen.add(group.heading);
    return key;
  });
}

/** The rule tiles the shared store makes, by key, each with its heading
 *  (null for the general group), so Recent can tell whether a rule it lists
 *  is still there and name it in the current language. */
export function storeRuleTiles(overview: PersonalRulesOverview | undefined): ReadonlyMap<string, string | null> {
  const tiles = new Map<string, string | null>();
  if (!overview) return tiles;
  const shared = ruleGroups(overview.shared);
  sharedRuleKeys(shared).forEach((key, index) => tiles.set(key, shared[index].heading));
  for (const tool of overview.tools) if (ruleGroups(tool.text).length > 0) tiles.set(`tool-${tool.tool}`, toolDisplayName(tool.tool));
  for (const item of overview.read_when_needed ?? []) tiles.set(`read-${item.name}`, item.when);
  return tiles;
}

/** How many rules the shared store hands out, counting each tool's own lines. */
export function storeRuleCount(overview: PersonalRulesOverview | undefined): number {
  if (!overview) return 0;
  return [overview.shared, ...overview.tools.map((tool) => tool.text)]
    .flatMap(ruleGroups).reduce((sum, group) => sum + group.rules, 0) + (overview.read_when_needed?.length ?? 0);
}

/** True once the overview has loaded and holds at least one readable rule. */
export function overviewHasRules(overview: PersonalRulesOverview | undefined): boolean {
  if (!overview) return false;
  if (overview.read_when_needed?.length) return true;
  return ruleGroups(overview.shared).length > 0 || overview.tools.some((tool) => ruleGroups(tool.text).length > 0);
}

/** Page links written as [[target]] or [[target|label]] read as their words. */
export function plainWikiLinks(text: string): string {
  return text.replace(/\[\[([^\]|]+)(?:\|([^\]]+))?\]\]/g, (_, target: string, label?: string) => (label ?? target).trim());
}

/** A short, path-free plain-text excerpt for a tile. */
export function rulePreview(text: string): string {
  const lines = text.replace(/<!--[\s\S]*?(?:-->|$)/g, "").split(/\r?\n/);
  const prose: string[] = [];
  let fence: string | null = null;
  for (const line of lines) {
    const marker = /^\s*(`{3,}|~{3,})/.exec(line)?.[1];
    if (fence) {
      if (marker && marker[0] === fence[0] && marker.length >= fence.length) fence = null;
      continue;
    }
    if (marker) { fence = marker; continue; }
    prose.push(line);
  }
  let start = prose.findIndex((item) => /^\s*(?:[-*+]|\d+[.)])\s+\S/.test(item));
  if (start < 0) start = prose.findIndex((item) => item.trim());
  // A hard-wrapped rule goes on in the next lines until a blank line or the next item.
  let line = start < 0 ? "" : prose[start];
  for (let next = start + 1; start >= 0 && next < prose.length; next++) {
    const item = prose[next];
    if (!item.trim() || /^\s*(?:[-*+]|\d+[.)]|#{1,6}|>|\|)\s/.test(item)) break;
    line += ` ${item.trim()}`;
  }
  return plainWikiLinks(line).replace(/!?\[([^\]]*)\]\([^)]*\)/g, (_, label: string) => /[\\/]/.test(label) ? "" : label)
    .replace(/!?\[([^\]]+)\]\[[^\]]*\]/g, "$1")
    .replace(/<(?:(?:https?:\/\/|mailto:)[^>]*|[^>\s]+@[^>\s]+)>/gi, "")
    .replace(/<\/?[A-Za-z][^>]*>/g, "")
    .replace(/\b(?:https?:\/\/|www\.)[^\s<>]+/gi, "")
    .replace(/`([^`]*)`/g, (_, code: string) => /[\\/]/.test(code) ? "" : code)
    .replace(/(?:[A-Za-z]:|~|\.{1,2})?[\\/][^\s)\]]+|\b[^\s/\\]+(?:[\\/][^\s/\\]+)+/g, "")
    .replace(/^\s*(?:#{1,6}\s+|[-*+]\s+|\d+[.)]\s+)/, "")
    .replace(/^\[[ xX]\]\s*/, "")
    .replace(/^\s*(?:>\s*)+/, "")
    .replace(/\s*\|\s*/g, " ")
    // Emphasis marks go; underscores inside names like spawn_agent stay.
    .replace(/(\*\*|__|~~)(\S(?:.*?\S)?)\1/g, "$2")
    .replace(/(^|[^\w*])[*_](\S(?:.*?\S)?)[*_](?![\w*])/g, "$1$2")
    .replace(/[*`]/g, "").replace(/\s+/g, " ").trim();
}

/** A tile's excerpt for a page: a How I work page reads as its first rule, without the
 *  stored line's tag, its "Source" tail or its hidden marker. */
export function pageRulePreview(page: Pick<Page, "id" | "title" | "content">): string {
  const first = isHowIWorkPage(page) ? parseHowIWorkLines(page.content ?? "", page)[0] : undefined;
  return rulePreview(first ? first.text : page.content ?? "");
}

export type RuleTile = { key: string; title: string; body: string; where: Where | undefined; tag: string | null; tools: string[] | null; toolIds?: string[]; rules?: number; page?: Page; waitingReviewKey?: string; waitingSpaceId?: string };

/** The tiles the shared rules store makes: the shared groups, each tool's own lines and what is read when needed. */
export function storeRuleEntries(data: PersonalRulesOverview, t: TFunction, language: string | undefined, waitingReviewKeys: ReadonlyMap<string, string> = new Map()): RuleTile[] {
  const entries: RuleTile[] = [];
  const shared = ruleGroups(data.shared);
  const sharedKeys = sharedRuleKeys(shared);
  for (const [index, group] of shared.entries()) entries.push({ key: sharedKeys[index], title: group.heading ?? t("rulesSetup.store.general"), body: group.body, where: null, tag: null, tools: null, rules: group.rules });
  for (const tool of data.tools) {
    const name = toolDisplayName(tool.tool);
    const groups = ruleGroups(tool.text);
    if (!groups.length) continue;
    const waitingReviewKey = waitingReviewKeys.get(targetAgentId(tool.tool));
    entries.push({ key: `tool-${tool.tool}`, title: name, body: groups.map((group) => group.heading ? `### ${group.heading}\n\n${group.body}` : group.body).join("\n\n"), where: undefined, tag: t("rulesSetup.store.tileOnly", { name }), tools: [name], toolIds: [tool.tool], rules: groups.reduce((sum, group) => sum + group.rules, 0), waitingReviewKey });
  }
  for (const item of data.read_when_needed ?? []) {
    const names = item.only.map(targetDisplayName);
    entries.push({ key: `read-${item.name}`, title: item.when, body: item.body, where: names.length ? undefined : null, tag: names.length ? `${t("rulesSetup.store.readWhenNeeded")} · ${toolList(language, names)}` : t("rulesSetup.store.readWhenNeeded"), tools: names.length ? names : null, toolIds: names.length ? [...item.only] : undefined, rules: 1 });
  }
  return entries;
}

export function RulesStoreList({ showStore, spacePages, pages, toolIds = [], waitingReviewKeys = new Map(), waitingSpaceIds = new Map(), onOpen, openPage, openMenu }: {
  /** Open a rules tile that is not a page as a tab. */
  readonly onOpen: (key: string, title: string) => void;
  readonly showStore: boolean;
  /** A Space's rules page, with the Space it is for (read from the page, as the page list does). */
  readonly spacePages: readonly { page: Page; label: string; space: string }[];
  readonly pages: readonly { page: Page; label: string }[]; readonly toolIds?: readonly string[];
  readonly waitingReviewKeys?: ReadonlyMap<string, string>;
  readonly waitingSpaceIds?: ReadonlyMap<string, string>;
  readonly openPage: (page: Page) => void;
  readonly openMenu: (page: Page, invoker: HTMLElement, x: number, y: number) => void;
}) {
  const { t, i18n } = useTranslation();
  const overview = useRulesOverview(showStore);
  const { filter, setFilter, place, setPlace, query, setQuery } = useTileListState("rules");
  const health = readHealth(overview);
  const data = showStore && health !== "failed" ? overview.data : undefined;
  const entries: RuleTile[] = data ? storeRuleEntries(data, t, i18n.resolvedLanguage, waitingReviewKeys) : [];
  const tools = new Map<string, string>();
  for (const id of toolIds) tools.set(targetDisplayName(id), id);
  for (const { page, label, space } of spacePages) {
    const waitingSpaceId = page.space ? waitingSpaceIds.get(page.space) : undefined;
    entries.push({ key: `page-${page.id}`, title: label, body: page.content, where: space, tag: null, tools: [], page, waitingSpaceId });
  }
  for (const { page, label } of pages) entries.push({ key: `page-${page.id}`, title: label, body: page.content, where: page.space || undefined, tag: page.space ? null : t("rulesSetup.store.tilePage"), tools: [], page });
  // A rules page with no Space is only known to be a page: it carries no where chip.
  const matches = (entry: RuleTile, name: string) => entry.tools === null || entry.tools.includes(name);
  // Chips count rules, as the title and the sidebar do; a rules page counts as one.
  const ruleTotal = (list: readonly RuleTile[]) => list.reduce((sum, entry) => sum + (entry.rules ?? 1), 0);
  // Only in some tools: a tool's own rules, or a read-when-needed item for some tools.
  const isSome = isSomeTools;
  // The search reads a tile's title, its tag and every rule in it.
  const spaceNames = [...new Set(entries.flatMap((entry) => typeof entry.where === "string" ? [entry.where] : []))].sort((a, b) => a.localeCompare(b));
  // A chosen chip (a Space, Pages, Shared, Only some tools) that no longer has anything falls back to All, so the page is never left blank with no chip pressed.
  // The same number that shows or hides the chip decides it.
  const placeCount = place.kind === "space" ? (spaceNames.includes(place.name) ? 1 : 0)
    : place.kind === "pages" ? ruleTotal(entries.filter(isPageOnly))
    : place.kind === "everywhere" ? ruleTotal(entries.filter((entry) => entry.where === null))
    : place.kind === "some" ? ruleTotal(entries.filter(isSome)) : 1;
  const shownPlace = placeCount === 0 ? ALL_PLACES : place;
  // The same for a chosen tool that no longer has a chip.
  const shownFilter = filter !== null && tools.has(filter) ? filter : null;
  const visible = (shownFilter ? entries.filter((entry) => matches(entry, shownFilter)) : entries)
    .filter((entry) => inPlace(shownPlace, entry.where, isSome(entry)))
    .filter((entry) => matchesQuery(query, entry.title, entry.where === null ? t("rulesSetup.where.everywhere") : entry.where, entry.tag, entry.body));
  const status = showStore && health === "ok" && overview.data === undefined && !overview.isError
    ? <p className="section-list-state" role="status">{t("rulesSetup.loadingRules")}</p>
    : showStore && (health !== "ok" || overview.data === undefined)
      ? <RulesReadState health={health} retry={() => void overview.refetch()} className="section-list-state" failed={t("rulesSetup.store.loadFailed")} /> : null;
  return <>
    {status}
    {entries.length > 0 && <section className="skills-list rules-tiles" aria-label={t("sidebar.rules")}>
      <TileSearch value={query} onChange={setQuery} label={t("rulesSetup.store.search")} />
      <ToolFilterChips all={ruleTotal(entries)} active={shownFilter} onChange={setFilter} label={t("rulesSetup.where.placeLabel")} toolsLabel={t("rulesSetup.store.filterLabel")}
        everywhere={ruleTotal(entries.filter((entry) => entry.where === null))} some={ruleTotal(entries.filter(isSome))} pages={ruleTotal(entries.filter(isPageOnly))} place={shownPlace} onPlace={setPlace}
        spaces={spaceNames.map((name) => ({ name, count: ruleTotal(entries.filter((entry) => entry.where === name)) }))}
        tools={[...tools].sort(([a], [b]) => a.localeCompare(b)).map(([name, id]) => ({ name, id, count: ruleTotal(entries.filter((entry) => matches(entry, name))) }))} />
      <ul className="skills-list-tiles">
        {visible.map((entry) => {
          const preview = entry.page ? pageRulePreview(entry.page) : rulePreview(entry.body);
          const title = rulePreview(entry.title);
          return <FragmentTile key={entry.key} entry={entry} title={title} preview={preview}
            open={() => onOpen(entry.key, title)} openPage={openPage} openMenu={openMenu} />;
        })}
      </ul>
      {visible.length === 0 && <p className="skills-list-none" role="status">{query.trim() ? t("rulesSetup.store.searchNone", { query: query.trim() }) : t("rulesSetup.where.none")}{query.trim() && <> <button type="button" className="rules-need-link" onClick={() => setQuery("")}>{t("rulesSetup.where.clearSearch")}</button></>}</p>}
    </section>}
  </>;
}

const isSomeTools = (entry: RuleTile) => entry.tools !== null && entry.tools.length > 0;
/** A rules page in no Space: not shared, not a tool's, not a Space's. */
const isPageOnly = (entry: RuleTile) => entry.where === undefined && !isSomeTools(entry);

/** A tile's tag. Where tools hold it the logos say so; a read-when-needed
 *  tile keeps its words and shows them beside it. The tab says it all in words. */
function RuleTileTag({ entry }: { readonly entry: RuleTile }) {
  const { t } = useTranslation();
  const marks = entry.toolIds && entry.tools ? <ToolMarks tools={entry.toolIds.map((id, index) => ({ id, name: entry.tools![index] }))} /> : null;
  if (!marks) return entry.tag ? <span className="skills-tile-tag">{entry.tag}</span> : null;
  return entry.key.startsWith("read-") ? <><span className="skills-tile-tag">{t("rulesSetup.store.readWhenNeeded")}</span>{marks}</> : marks;
}

function FragmentTile({ entry, title, preview, open, openPage, openMenu }: {
  entry: RuleTile; title: string; preview: string; open: () => void;
  openPage: (page: Page) => void; openMenu: (page: Page, invoker: HTMLElement, x: number, y: number) => void;
}) {
  const { t } = useTranslation();
  return <>
    <li className="skills-list-tile" data-reach={reachOf(entry.where, isSomeTools(entry))} data-page-id={entry.page?.id} data-rule-key={entry.page ? undefined : entry.key}>
      <button type="button" className="skills-tile-button"
        onClick={() => entry.page ? openPage(entry.page) : open()}
        onContextMenu={(event) => { if (!entry.page) return; event.preventDefault(); openMenu(entry.page, event.currentTarget, event.clientX, event.clientY); }}
        onKeyDown={(event) => { if (!entry.page || (event.key !== "ContextMenu" && !(event.key === "F10" && event.shiftKey))) return; event.preventDefault(); const bounds = event.currentTarget.getBoundingClientRect(); openMenu(entry.page, event.currentTarget, bounds.left, bounds.bottom); }}>
        <span className="rules-tile-heading"><span className="skills-tile-title">{title}</span>
          {entry.rules !== undefined && entry.rules > 0 && <span className="rules-tile-count">{t("rulesSetup.store.count", { count: entry.rules })}</span>}</span>
        {preview && <span className="skills-tile-description">{preview}</span>}
        <span className="skills-tile-tags">{entry.where !== undefined && <WhereChip where={entry.where} />}<RuleTileTag entry={entry} /></span>
      </button>
      {(entry.waitingReviewKey || entry.waitingSpaceId) && <button type="button" className="skills-tile-state skills-tile-attention" aria-label={t("rulesSetup.skillList.needsAnswerNamed", { name: title })}
        onClick={() => window.dispatchEvent(new CustomEvent("wenlan:open-review-row", { detail: entry.waitingSpaceId ? "spaces" : entry.waitingReviewKey }))}>{t("rulesSetup.skillList.needsAnswer")}</button>}
    </li>
  </>;
}
