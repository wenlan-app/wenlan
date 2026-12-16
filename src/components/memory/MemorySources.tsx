// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { AiMemorySources, AiMemoryStatus } from "../../lib/tauri";
import { ToolMark } from "./assets/toolMarks";
import AiMemoryRow from "./sources/AiMemoryRow";
import { AiMemoryUndoControl, AiMemoryTookBackMessage, useAiMemoryUndo } from "./sources/AiMemoryUndo";
import { aiToolName, followedAiTools } from "./sources/aiMemoryFollowed";
import { NotePathAction } from "./NotePathAction";
import "./memorySources.css";

export default function MemorySources({ status, sources, onDecide }: {
  status: AiMemoryStatus | undefined; sources: AiMemorySources | undefined; onDecide: () => void;
}) {
  const { t } = useTranslation();
  const [error, setError] = useState<string | null>(null);
  const [focusOn, setFocusOn] = useState<string | null>(null);
  const here = useRef<HTMLDivElement>(null);
  const undo = useAiMemoryUndo({ onMutate: () => setError(null), onSuccess: () => setFocusOn("took-back"), onError: (err) => setError(err instanceof Error ? err.message : String(err)) });
  useEffect(() => {
    if (!focusOn) return;
    const target = here.current?.querySelector<HTMLElement>(`[data-focus-key="${focusOn}"]`);
    if (target) { target.focus(); setFocusOn(null); }
  });
  if (!status) return null;
  const tools = followedAiTools(status).filter((tool) => tool.memories > 0);
  if (!status.import || tools.length === 0) return <div className="memory-sources" ref={here}><AiMemoryRow /><AiMemoryTookBackMessage result={undo.tookBack} />{error && <p role="alert">{t("sourceAccess.aiMemoryFailed")} {error}</p>}</div>;
  return <div className="memory-sources" ref={here}><div className="memory-sources-grid">
    {tools.map(({ tool, memories }) => {
      const folder = sources?.tools.find((item) => item.tool === tool)?.folder;
      return <section className="memory-collection-card memory-source-card" key={tool}>
        <h3><ToolMark tool={tool} /> {aiToolName(tool)}</h3>
        <p>{t("sourceAccess.aiMemorySourceBroughtIn", { count: memories })}</p>
        <div className="memory-source-actions">
          {folder && <NotePathAction path={folder} desktopLabel={t("sourceAccess.aiMemoryOpenNotes")} />}
          <AiMemoryUndoControl tool={tool} memories={memories} busy={undo.isPending} asking={undo.asking === tool} onAsk={() => undo.ask(tool)} onConfirm={() => undo.confirm(tool)} onCancel={() => { undo.cancel(); setFocusOn(`undo:${tool}`); }} onDirectUndo={() => undo.undo(tool)} />
        </div>
      </section>;
    })}
    <section className="memory-collection-card memory-source-card">
      <h3>{t("sourceAccess.aiMemoryWenlanCopy")}</h3>
      <p>{t("sourceAccess.aiMemoryEachOnce")}</p>
      {!!sources?.both && <p>{t("sourceAccess.aiMemoryBothKept", { count: sources.both })}</p>}
      {!!sources?.held && <><p>{t("sourceAccess.aiMemoryHeld", { count: sources.held })}</p><button className="page-editor-action" type="button" onClick={onDecide}>{t("sourceAccess.aiMemoryDecideCount", { count: sources.held })}</button></>}
    </section>
  </div><AiMemoryTookBackMessage result={undo.tookBack} />{error && <p role="alert">{t("sourceAccess.aiMemoryFailed")} {error}</p>}</div>;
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
