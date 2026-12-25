// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { ArrowLeft } from "@phosphor-icons/react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { sortMemoryTopics, type AiMemoryGroup, type AiMemoryProject, type AiMemorySources, type AiMemoryTopic, type MemoryProject, type MemoryTopic, type MemoryTopicProblem } from "../../lib/tauri";
import { ConfirmDialog } from "../ConfirmDialog";
import { ToolMark } from "./assets/toolMarks";

/** Fewer memories give thin topics; the daemon refuses them too. */
const MIN_TO_SORT = 20;

export const projectKey = (project: MemoryProject) => JSON.stringify(project);

/** The page's counts, for one project or topic. */
export const sourcesIn = (sources: AiMemorySources, project: AiMemoryGroup): AiMemorySources => ({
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

function useTopicName() {
  const { t } = useTranslation();
  return (topic: MemoryTopic) => typeof topic === "object" ? topic.named : t("sourceAccess.aiMemoryTopicNone");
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

/** The project or topic being read, and the way back to where it was chosen. */
export function MemoryProjectHeading({ project, topic, topicsWait, codexRefused, heldFolders, onBack, onOpenSettings }: { project: AiMemoryProject; topic?: AiMemoryTopic; topicsWait?: MemoryTopicProblem | null; codexRefused?: boolean; heldFolders?: string[]; onBack: () => void; onOpenSettings: () => void }) {
  const { t } = useTranslation();
  const name = useProjectName();
  const topicName = useTopicName();
  return <div className="memory-project-heading">
    <button type="button" className="collection-control" onClick={onBack}><ArrowLeft size={16} aria-hidden="true" />{topic ? t("sourceAccess.aiMemoryTopicsBack", { project: name(project.project) }) : t("sourceAccess.aiMemoryProjectsBack")}</button>
    <h2>{topic ? topicName(topic.topic) : name(project.project)}</h2>
    <span>{t("sourceAccess.aiMemoryProjectCount", { count: (topic ?? project).count })}</span>
    {!topic && <ProjectTopics key={projectKey(project.project)} project={project} wait={topicsWait} codexRefused={codexRefused} heldFolders={heldFolders} onOpenSettings={onOpenSettings} />}
  </div>;
}

const PROBLEMS = { no_model: "NoModel", no_answer: "NoAnswer", not_saved: "NotSaved", on_demand: "OnDemand", too_few: "TooFew" } as const;

/** How the daemon's refusal for a held-back folder begins (`handle_sort_topics`). */
const FOLDER_REFUSAL = "Wenlan got no answer from ";

/** Where a project's topics stand: on their way, being sorted, or why not. */
function ProjectTopics({ project, wait, codexRefused, heldFolders = [], onOpenSettings }: { project: AiMemoryProject; wait?: MemoryTopicProblem | null; codexRefused?: boolean; heldFolders?: string[]; onOpenSettings: () => void }) {
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const [asking, setAsking] = useState(false);
  const start = useMutation({
    mutationFn: () => sortMemoryTopics(project.project),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["memories", "sources"] }),
  });
  const sort = project.sort;
  if (sort && !sort.problem) return <p role="status" className="memory-topics-note">
    {sort.done === 0 ? t("sourceAccess.aiMemoryTopicsChoosing") : t("sourceAccess.aiMemoryTopicsSorting", { done: sort.done, total: sort.total })} {t("sourceAccess.aiMemoryTopicsLeave")}
  </p>;
  if (project.count < MIN_TO_SORT) return null;
  const sorted = !!project.topics?.length;
  const last = start.data?.problem ?? sort?.problem;
  // Without an AI nothing is tried again, whatever the last sort said.
  const stopped = !sorted && wait === "no_model" && last !== "too_few" ? wait : last;
  const failed = start.isError || stopped === "no_answer" || stopped === "not_saved";
  // A sorted project does not wait for its first sort.
  const reason = stopped ?? (sorted ? null : wait);
  // Only On demand leaves a first sort to the person.
  const byHand = !sorted && wait === "on_demand" && stopped !== "too_few";
  // Trying again does not help while the system holds a folder back.
  const refusedForFolder = start.isError && heldFolders.length > 0 && String(start.error).includes(FOLDER_REFUSAL);
  const note = start.isError ? refusedForFolder ? "FolderHeld" : "NotStarted" : reason ? PROBLEMS[reason] : sorted ? null : "OnTheWay";
  const then = !failed || start.isError ? null : sorted || byHand ? "TryAgain" : wait ? null : "TriesAgain";
  return <>
    {(sorted || byHand) && <button type="button" className="collection-control memory-topics-sort" disabled={start.isPending} onClick={() => sorted ? setAsking(true) : start.mutate()}>{t(sorted ? "sourceAccess.aiMemoryTopicsAgain" : "sourceAccess.aiMemoryTopicsSort")}</button>}
    {note && <p role={failed ? "alert" : "status"} className="memory-topics-note">
      {t(`sourceAccess.aiMemoryTopics${note}`, { folders: new Intl.ListFormat(i18n.language).format(heldFolders) })}{then && <> {t(`sourceAccess.aiMemoryTopics${then}`)}</>}
      {!start.isError && reason === "no_model" && codexRefused && <> {t("sourceAccess.codexRefused")}</>}
      {!start.isError && (reason === "no_model" || reason === "on_demand") && <> <button type="button" className="page-editor-action" onClick={onOpenSettings}>{t("sourceAccess.aiMemoryTopicsOpenSettings")}</button></>}
    </p>}
    {asking && <ConfirmDialog tone="neutral" message={t("sourceAccess.aiMemoryTopicsAgainAsk")} details={t("sourceAccess.aiMemoryTopicsAgainDetails")} confirmLabel={t("sourceAccess.aiMemoryTopicsAgain")} cancelLabel={t("sharing.cancel")} onAnswer={(yes) => { setAsking(false); if (yes) start.mutate(); }} />}
  </>;
}

type TileFilter = { sources: AiMemorySources; filter: string };

// What the chosen tool filter (`all`, `several`, `held` or `only:<tool>`)
// leaves in a group.
function shownIn({ sources, filter }: TileFilter, group: AiMemoryGroup) {
  const only = filter.startsWith("only:") ? filter.slice(5) : null;
  const matches = (memory: AiMemoryGroup["newest"][number]) => {
    const tools = sources.memories[memory.source_id] ?? [];
    return filter === "several" ? tools.length > 1 : filter === "held" ? memory.held : only ? tools.length === 1 && tools[0] === only : true;
  };
  return {
    shown: filter === "several" ? group.both : filter === "held" ? group.held : only ? group.only[only] ?? 0 : group.count,
    lines: group.newest.filter(matches).slice(0, 2),
  };
}

function Tile({ name, shown, tools = [], lines, sources, onOpen }: { name: string; shown: number; tools?: string[]; lines: AiMemoryGroup["newest"]; sources: AiMemorySources; onOpen: () => void }) {
  const { t } = useTranslation();
  return <li><button type="button" className="memory-project-tile" onClick={onOpen}>
    <span className="memory-project-name">{name}</span>
    <span className="memory-project-facts">
      <span>{t("sourceAccess.aiMemoryProjectCount", { count: shown })}</span>
      {tools.map((tool) => <span key={tool} className="memory-summary-tool"><ToolMark tool={tool} /> {sources.tools.find((item) => item.tool === tool)?.tool_name ?? tool}</span>)}
    </span>
    {lines.map((memory) => <span key={memory.source_id} className="memory-project-line">{plain(memory.line)}</span>)}
  </button></li>;
}

/** One tile per project. */
export function MemoryProjectTiles({ sources, filter, search, onClearSearch, onOpen }: TileFilter & {
  search: string; onClearSearch: () => void; onOpen: (project: MemoryProject) => void;
}) {
  const { t, i18n } = useTranslation();
  const name = useProjectName();
  const needle = search.toLocaleLowerCase(i18n.language);
  const held = sources.held_folders ?? [];
  const tiles = (sources.projects ?? [])
    .map((project) => ({ ...project, ...shownIn({ sources, filter }, project), name: name(project.project) }))
    .filter((project) => project.shown > 0 && project.name.toLocaleLowerCase(i18n.language).includes(needle))
    .sort((a, b) => b.shown - a.shown);
  if (tiles.length === 0) return <div className="memory-list-empty">
    <span>{t("sourceAccess.aiMemoryProjectsNoMatch")}</span>
    {needle && <button type="button" className="collection-control" onClick={onClearSearch}>{t("memoryList.clearFilter")}</button>}
  </div>;
  return <>
    {held.length > 0
      ? <p role="status" className="memory-topics-note">{t("sourceAccess.aiMemoryProjectsFolderHeld", { folders: new Intl.ListFormat(i18n.language).format(held) })}</p>
      : sources.folders_unread && <p role="status" className="memory-topics-note">{t("sourceAccess.aiMemoryProjectsFoldersUnread")}</p>}
    <ul className="memory-project-tiles">
      {tiles.map((project) => <Tile key={projectKey(project.project)} {...project} sources={sources} onOpen={() => onOpen(project.project)} />)}
    </ul>
  </>;
}

/** One tile per topic of a sorted project, "Not filed yet" last (UX-MEM-12). */
export function MemoryTopicTiles({ sources, filter, topics, onOpen }: TileFilter & { topics: AiMemoryTopic[]; onOpen: (topic: MemoryTopic) => void }) {
  const name = useTopicName();
  const last = (topic: MemoryTopic) => Number(topic === "not_filed_yet");
  const tiles = topics
    .map((topic) => ({ ...topic, ...shownIn({ sources, filter }, topic) }))
    .filter((topic) => topic.shown > 0)
    .sort((a, b) => last(a.topic) - last(b.topic) || b.shown - a.shown);
  return <ul className="memory-project-tiles">
    {tiles.map((topic) => <Tile key={JSON.stringify(topic.topic)} name={name(topic.topic)} shown={topic.shown} lines={topic.lines} sources={sources} onOpen={() => onOpen(topic.topic)} />)}
  </ul>;
}
