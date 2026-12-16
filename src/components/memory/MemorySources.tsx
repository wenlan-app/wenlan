// SPDX-License-Identifier: AGPL-3.0-only
import { Fragment, useState } from "react";
import { useTranslation } from "react-i18next";
import type { AiMemorySources, AiMemoryStatus } from "../../lib/tauri";
import { ToolMark } from "./assets/toolMarks";
import AiMemoryDialog from "./sources/AiMemoryDialog";
import { memoriesFrom } from "./sources/aiMemoryFollowed";
import { aiMemoryLine } from "./sources/AiMemoryRow";
import "./memorySources.css";

export default function MemorySources({ status, sources, loading = false }: {
  status: AiMemoryStatus | undefined; sources: AiMemorySources | undefined; loading?: boolean;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  if (!status) return null;
  const tools = sources?.tools.map((tool) => ({ ...tool, count: memoriesFrom(sources, tool.tool) })).filter((tool) => tool.count > 0) ?? [];
  const parts = !status.import || (!loading && tools.length === 0) ? [<span>{aiMemoryLine(status, t)}{!!status.held && t("sourceAccess.aiMemoryRowHeld", { count: status.held })}</span>] : [
    ...tools.map((tool) => <span className="memory-summary-tool"><ToolMark tool={tool.tool} /> {tool.tool_name} {tool.count.toLocaleString()}</span>),
    !!sources?.both && <span>{t("sourceAccess.aiMemorySummaryKeptOnce", { count: sources.both })}</span>,
    !!sources?.held && <span>{t("sourceAccess.aiMemorySummaryHeld", { count: sources.held })}</span>,
  ].filter(Boolean);
  return <div className="memory-summary">
    <span className="memory-summary-parts">{parts.map((part, index) => <Fragment key={index}>{index > 0 && <span aria-hidden="true">·</span>}{part}</Fragment>)}</span>
    <button type="button" className="page-editor-action" onClick={() => setOpen(true)}>{t("sourceAccess.aiMemoryManage")}</button>
    {open && <AiMemoryDialog onClose={() => setOpen(false)} />}
  </div>;
}

export function MemorySourceFilters({ sources, filter, onChange }: { sources: AiMemorySources; filter: string; onChange: (filter: string) => void }) {
  const { t } = useTranslation();
  const chips = [
    { key: "all", label: t("sourceAccess.aiMemoryFilterAll"), count: null },
    { key: "several", label: t("sourceAccess.aiMemoryFilterBoth", { count: sources.both }), count: sources.both },
    ...sources.tools.map((tool) => ({ key: `only:${tool.tool}`, label: t("sourceAccess.aiMemoryFilterOnly", { tool: tool.tool_name, count: tool.only }), count: tool.only })),
    { key: "held", label: t("sourceAccess.aiMemoryFilterHeld", { count: sources.held }), count: sources.held },
  ].filter((chip) => chip.count === null || chip.count > 0);
  if (chips.length === 1) return null;
  return <div className="collection-filter-row"><div className="entities-chip-group" role="group" aria-label={t("sourceAccess.memoryNotes")}>
    {chips.map((chip) => <button type="button" key={chip.key} className="entities-chip collection-control" aria-pressed={filter === chip.key} onClick={() => onChange(chip.key)}>{chip.label}</button>)}
  </div></div>;
}

export function MemoryLeftOut({ sources }: { sources: AiMemorySources }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const reasons: Record<string, "aiMemoryLeftNotKnowledge" | "aiMemoryLeftSensitive" | "aiMemoryLeftAlready" | "aiMemoryLeftEcho" | "aiMemoryLeftRefused"> = { not_knowledge: "aiMemoryLeftNotKnowledge", sensitive: "aiMemoryLeftSensitive", already: "aiMemoryLeftAlready", echo: "aiMemoryLeftEcho", refused: "aiMemoryLeftRefused" };
  return <section className="memory-left-out">
    <p>{t("sourceAccess.aiMemoryLeftOut")}</p>
    {sources.left_out.length > 0 && <button type="button" className="page-editor-action" aria-expanded={open} onClick={() => setOpen(!open)}>{t("sourceAccess.aiMemorySeeLeftOut")}</button>}
    {open && <ul>{sources.left_out.map(({ reason, notes }) => reasons[reason] && <li key={reason}>{t(`sourceAccess.${reasons[reason]}`)}: {notes.toLocaleString()}</li>)}</ul>}
  </section>;
}
