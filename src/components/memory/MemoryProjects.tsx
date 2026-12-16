// SPDX-License-Identifier: AGPL-3.0-only
import { ArrowLeft } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import type { AiMemoryProject, AiMemorySources, MemoryProject } from "../../lib/tauri";
import { ToolMark } from "./assets/toolMarks";

export const projectKey = (project: MemoryProject) => JSON.stringify(project);

/** The page's counts, for one project. */
export const sourcesIn = (sources: AiMemorySources, project: AiMemoryProject): AiMemorySources => ({
  ...sources,
  both: project.both,
  held: project.held,
  tools: sources.tools.map((tool) => ({ ...tool, only: project.only[tool.tool] ?? 0 })),
});

function useProjectName() {
  const { t } = useTranslation();
  return (project: MemoryProject) => typeof project === "object" ? project.named
    : t(project === "codex_chats" ? "sourceAccess.aiMemoryProjectCodexChats" : "sourceAccess.aiMemoryProjectNone");
}

// A note's first line without its Markdown marks.
const plain = (line: string) => line.replace(/^[\s#>*-]+/, "").replace(/\*\*|`/g, "");

export function MemoryViewSwitch({ byProject, onChange }: { byProject: boolean; onChange: (byProject: boolean) => void }) {
  const { t } = useTranslation();
  return <div className="memory-view-switch" role="group" aria-label={t("sourceAccess.aiMemoryViewLabel")}>
    <button type="button" aria-pressed={!byProject} onClick={() => onChange(false)}>{t("sourceAccess.aiMemoryViewAll")}</button>
    <button type="button" aria-pressed={byProject} onClick={() => onChange(true)}>{t("sourceAccess.aiMemoryViewProjects")}</button>
  </div>;
}

/** The project being read, and the way back to all of them. */
export function MemoryProjectHeading({ project, onBack }: { project: AiMemoryProject; onBack: () => void }) {
  const { t } = useTranslation();
  const name = useProjectName();
  return <div className="memory-project-heading">
    <button type="button" className="collection-control" onClick={onBack}><ArrowLeft size={16} aria-hidden="true" />{t("sourceAccess.aiMemoryProjectsBack")}</button>
    <h2>{name(project.project)}</h2>
    <span>{t("sourceAccess.aiMemoryProjectCount", { count: project.count })}</span>
  </div>;
}

/** One tile per project, counting what the chosen tool filter (`all`,
 * `several`, `held` or `only:<tool>`) leaves in it. */
export function MemoryProjectTiles({ sources, filter, search, onClearSearch, onOpen }: {
  sources: AiMemorySources; filter: string; search: string; onClearSearch: () => void; onOpen: (project: MemoryProject) => void;
}) {
  const { t, i18n } = useTranslation();
  const name = useProjectName();
  const only = filter.startsWith("only:") ? filter.slice(5) : null;
  const countOf = (project: AiMemoryProject) => filter === "several" ? project.both : filter === "held" ? project.held : only ? project.only[only] ?? 0 : project.count;
  const matches = (memory: AiMemoryProject["newest"][number]) => {
    const tools = sources.memories[memory.source_id] ?? [];
    return filter === "several" ? tools.length > 1 : filter === "held" ? memory.held : only ? tools.length === 1 && tools[0] === only : true;
  };
  const needle = search.toLocaleLowerCase(i18n.language);
  const tiles = (sources.projects ?? [])
    .map((project) => ({ ...project, name: name(project.project), shown: countOf(project) }))
    .filter((project) => project.shown > 0 && project.name.toLocaleLowerCase(i18n.language).includes(needle))
    .sort((a, b) => b.shown - a.shown);
  if (tiles.length === 0) return <div className="memory-list-empty">
    <span>{t("sourceAccess.aiMemoryProjectsNoMatch")}</span>
    {needle && <button type="button" className="collection-control" onClick={onClearSearch}>{t("memoryList.clearFilter")}</button>}
  </div>;
  return <ul className="memory-project-tiles">
    {tiles.map((project) => <li key={projectKey(project.project)}><button type="button" className="memory-project-tile" onClick={() => onOpen(project.project)}>
      <span className="memory-project-name">{project.name}</span>
      <span className="memory-project-facts">
        <span>{t("sourceAccess.aiMemoryProjectCount", { count: project.shown })}</span>
        {project.tools.map((tool) => <span key={tool} className="memory-summary-tool"><ToolMark tool={tool} /> {sources.tools.find((item) => item.tool === tool)?.tool_name ?? tool}</span>)}
      </span>
      {project.newest.filter(matches).slice(0, 2).map((memory) => <span key={memory.source_id} className="memory-project-line">{plain(memory.line)}</span>)}
    </button></li>)}
  </ul>;
}
