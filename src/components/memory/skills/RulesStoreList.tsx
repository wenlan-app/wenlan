// SPDX-License-Identifier: AGPL-3.0-only
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { getPersonalRulesOverview, type PersonalRulesOverview } from "../../../lib/tauri";
import { useExampleWikiActive } from "../../../lib/exampleWiki/mode";
import { useScope } from "../team/scope";
import { targetDisplayName, toolDisplayName } from "./RulesToolsHeader";
import { toolList } from "./rulesSetupText";
import { BUSY_RETRY, RULES_OVERVIEW_QUERY_KEY, readHealth } from "./useRulesSetup";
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
  return groups
    .map(({ heading, lines: body, rules }) => ({ heading, body: body.join("\n").trim(), rules }))
    .filter((group) => group.body.length > 0);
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

export function RulesStoreList() {
  const { t, i18n } = useTranslation();
  const overview = useRulesOverview();
  // Busy is never empty: say so while it tries again; a busy refresh keeps the
  // last list. A read that failed otherwise shows its error, not an old list.
  const health = readHealth(overview);
  // The first read is on its way: a quiet line, never an empty list.
  if (health === "ok" && overview.data === undefined && !overview.isError) return <p className="section-list-state" role="status">{t("rulesSetup.loadingRules")}</p>;
  if (health !== "ok" || overview.data === undefined) return <RulesReadState health={health} retry={() => void overview.refetch()}
    className="section-list-state" failed={t("rulesSetup.store.loadFailed")} />;
  // A group with no text at all (an empty General) is not listed; one with
  // prose and no list item still is, so no written rule goes unseen.
  const shared = ruleGroups(overview.data.shared);
  const tools = overview.data.tools
    .map((tool) => ({ name: toolDisplayName(tool.tool), groups: ruleGroups(tool.text) }))
    .map((tool) => ({ ...tool, rules: tool.groups.reduce((sum, group) => sum + group.rules, 0) }))
    .filter((tool) => tool.groups.length > 0);
  const readWhenNeeded = overview.data.read_when_needed ?? [];
  if (shared.length + tools.length + readWhenNeeded.length === 0) return null;
  // Each heading carries its total; with the page's "Only for one Space" and
  // "Rules on pages" counts they add up to the sidebar's Rules count.
  const sharedTotal = shared.reduce((sum, group) => sum + group.rules, 0);
  const toolTotal = tools.reduce((sum, tool) => sum + tool.rules, 0);
  return (
    <section className="rules-store" aria-labelledby={shared.length ? "rules-store-title" : tools.length ? "rules-store-one-tool" : "rules-store-read-when-needed"}>
      {shared.length > 0 && <>
        <h2 className="section-list-label" id="rules-store-title">{t("rulesSetup.store.everyTool", { count: sharedTotal })}</h2>
        <p className="rules-store-hint">{t("rulesSetup.store.hint")}</p>
        {shared.map((group, index) => <RuleGroupView key={`shared-${index}`} group={group} label={group.heading ?? t("rulesSetup.store.general")} />)}
      </>}
      {tools.length > 0 && (
        <div className="rules-store-section" role="group" aria-labelledby="rules-store-one-tool">
          <h2 className="section-list-label rules-store-subhead" id="rules-store-one-tool">{t("rulesSetup.store.oneTool", { count: toolTotal })}</h2>
          {tools.map((tool) => (
            <RuleGroupView key={tool.name} label={tool.name}
              group={{ heading: null, body: tool.groups.map((group) => group.heading ? `### ${group.heading}\n\n${group.body}` : group.body).join("\n\n"), rules: tool.rules }} />
          ))}
        </div>
      )}
      {readWhenNeeded.length > 0 && (
        <div className="rules-store-section" role="group" aria-labelledby="rules-store-read-when-needed">
          <h2 className="section-list-label rules-store-subhead" id="rules-store-read-when-needed">{t("rulesSetup.store.readWhenNeededCount", { count: readWhenNeeded.length })}</h2>
          <p className="rules-store-hint">{t("rulesSetup.store.readWhenNeededHint")}</p>
          {readWhenNeeded.map((item) => (
            <RuleGroupView key={item.name} label={item.when} group={{ heading: null, body: item.body, rules: 0 }}
              note={item.only.length ? t("rulesSetup.store.onlyFor", { tool: toolList(i18n.resolvedLanguage, item.only.map(targetDisplayName)) }) : undefined} />
          ))}
        </div>
      )}
    </section>
  );
}

function RuleGroupView({ group, label, note }: { readonly group: RuleGroup; readonly label: string; readonly note?: string }) {
  const { t } = useTranslation();
  return (
    <details className="rules-store-group">
      <summary>
        <span className="rules-store-group-title">{label}</span>
        {note ? <span className="rules-store-group-count rules-store-group-note">{note}</span>
          : group.rules > 0 && <span className="rules-store-group-count">{t("rulesSetup.store.count", { count: group.rules })}</span>}
      </summary>
      <div className="rules-store-body">
        {/* Read-only text: links show where they point but never navigate the app. */}
        <ReactMarkdown remarkPlugins={[remarkGfm]} components={{ a: ({ children, href }) => <span className="rules-store-link" title={href}>{children}</span> }}>
          {group.body}
        </ReactMarkdown>
      </div>
    </details>
  );
}
