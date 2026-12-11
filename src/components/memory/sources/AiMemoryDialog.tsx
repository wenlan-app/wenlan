// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { followAiMemoryTool, getAiMemoryImport, startAiMemoryImport, stopAiMemoryImport, undoAiMemoryTool } from "../../../lib/tauri";
import { InlineConfirm } from "../remoteAccessParts";
import SourceDialog from "./SourceDialog";

/** How each AI tool is named to the person. */
const TOOL_NAMES: Record<string, string> = { "claude-code": "Claude Code", codex: "Codex" };

/** What AI tools remember, in one place: the tools on this computer are
 *  followed one way once the person turns it on; tools whose memory lives in
 *  their cloud are pasted in once (the quick way). */
export default function AiMemoryDialog({ onClose, onPaste }: {
  onClose: () => void;
  /** The quick way: copy a prompt into the AI, paste its answer back. */
  onPaste?: () => void;
}) {
  const { t } = useTranslation();
  const toolName = (tool: string) => TOOL_NAMES[tool] ?? tool;
  const qc = useQueryClient();
  const [failure, setFailure] = useState<string | null>(null);
  // What the last Undo for one tool took back, said after it (UX-MEM-9).
  const [tookBack, setTookBack] = useState<{ tool: string; count: number } | null>(null);
  const fail = (error: unknown) => setFailure(error instanceof Error ? error.message : String(error));
  const begin = () => { setFailure(null); setTookBack(null); };
  // While the tools are being read, look again every few seconds, so a
  // tool followed again shows what came in once the read is done.
  const status = useQuery({ queryKey: ["aiMemoryImport"], queryFn: getAiMemoryImport, refetchInterval: (query) => query.state.data?.reading ? 2000 : false });
  const refresh = () => qc.invalidateQueries({ queryKey: ["aiMemoryImport"] });
  const start = useMutation({ mutationFn: startAiMemoryImport, onMutate: begin, onSuccess: refresh, onError: fail });
  const stop = useMutation({ mutationFn: stopAiMemoryImport, onMutate: begin, onSuccess: refresh, onError: fail });
  // Undo for one tool takes back what came in from it and stops following
  // it; the other tools are still followed (UX-MEM-9).
  const undoTool = useMutation({
    mutationFn: (tool: string) => undoAiMemoryTool(tool),
    onMutate: begin,
    // With nothing taken back the row saying "not followed" is the whole answer.
    onSuccess: (undone) => { if (undone.taken_back > 0) setTookBack({ tool: undone.tool, count: undone.taken_back }); setFocusOn(`follow:${undone.tool}`); void refresh(); },
    onError: (error, tool) => { fail(error); setFocusOn(`undo:${tool}`); },
  });
  const followTool = useMutation({ mutationFn: (tool: string) => followAiMemoryTool(tool), onMutate: begin, onSuccess: refresh, onError: fail });
  // Undo asks inside this dialog, in the tool's row: a second modal on top
  // would fight this dialog's focus trap.
  const [asking, setAsking] = useState<string | null>(null);
  // The control focus goes back to once the question is answered and the
  // row it belongs to is there (and enabled) again.
  const [focusOn, setFocusOn] = useState<string | null>(null);
  const here = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!focusOn) return;
    const target = here.current?.querySelector<HTMLButtonElement>(`[data-focus-key="${focusOn}"]`);
    if (target && !target.disabled) { target.focus(); setFocusOn(null); }
  });

  const found = status.data?.found ?? [];
  const following = status.data?.import != null;
  const busy = start.isPending || stop.isPending || undoTool.isPending || followTool.isPending;
  const broughtIn = status.data?.import?.brought_in ?? [];
  const stopped = status.data?.import?.stopped ?? [];
  const reading = status.data?.reading === true || start.isPending;
  // A tool counts as read only when the last finished read covered it.
  const readTools = (status.data?.import?.last_at ?? 0) > 0 ? (status.data?.import?.by_tool ?? []).map((b) => b.tool) : [];
  // Memories the last read left for a model to read: their tool is not read.
  const waitingFor = (tool: string) => status.data?.import?.waiting_by_tool?.find((w) => w.tool === tool)?.memories ?? 0;
  const waitingTotal = (status.data?.import?.waiting_by_tool ?? []).reduce((sum, w) => sum + w.memories, 0);
  const waitingForModel = !reading && !status.data?.ready && waitingTotal > 0;
  // Every followed tool keeps its row: what it brought in, or that it is
  // being read, waiting for background AI, not read yet, or read with
  // nothing kept (UX-MEM-9).
  const nothingIn = (tool: string) => reading ? t("sourceAccess.aiMemoryToolReading", { tool: toolName(tool) })
    : waitingFor(tool) > 0 ? t("sourceAccess.aiMemoryToolWaiting", { tool: toolName(tool), count: waitingFor(tool) })
    : t(readTools.includes(tool) ? "sourceAccess.aiMemoryToolNothingKept" : "sourceAccess.aiMemoryToolNotRead", { tool: toolName(tool) });
  // What came in, and beside it what the last read left waiting (not while
  // a read runs: it may read them now).
  const broughtInLine = (tool: string, count: number) => !reading && waitingFor(tool) > 0
    ? t("sourceAccess.aiMemoryBroughtInWaiting", { tool: toolName(tool), count, waiting: waitingFor(tool) })
    : t("sourceAccess.aiMemoryBroughtIn", { tool: toolName(tool), count });
  const followed = [...new Set([...found.map((f) => f.tool), ...broughtIn.map((b) => b.tool)])].filter((tool) => !stopped.includes(tool))
    .map((tool) => ({ tool, memories: broughtIn.find((b) => b.tool === tool)?.memories ?? 0 }));
  return <SourceDialog title={t("sourceAccess.aiMemory")} onClose={onClose}>
    <section className="source-ai-memory" data-testid="ai-memory-here" ref={here}>
      <h3>{t("sourceAccess.aiMemoryHere")}</h3>
      {status.isPending ? null : found.length === 0 ? <p>{t("sourceAccess.aiMemoryNone")}</p> : <>
        <p>{found.map((f) => t("sourceAccess.aiMemoryToolCount", { tool: toolName(f.tool), count: f.memories })).join(t("sourceAccess.aiMemoryListJoin"))}</p>
        <p>{t("sourceAccess.aiMemoryFollows")}</p>
        {following
          ? <div className="source-ai-memory-row"><span role="status">{t(start.isPending ? "sourceAccess.aiMemoryReading" : "sourceAccess.aiMemoryFollowing")}</span>
            <button type="button" className="page-editor-action" disabled={busy} onClick={() => stop.mutate()}>{t("sourceAccess.aiMemoryStop")}</button></div>
          : !status.data?.ready
            ? <p>{t("sourceAccess.aiMemoryNoModel")}</p>
            : <button type="button" className="page-editor-action" data-testid="ai-memory-start" disabled={busy} onClick={() => start.mutate()}>{t(start.isPending ? "sourceAccess.aiMemoryReading" : "sourceAccess.aiMemoryStart")}</button>}
        {following && followed.map((b) => <div key={b.tool} data-testid="ai-memory-brought-in">
          <div className="source-ai-memory-row">
            <span>{b.memories > 0 ? broughtInLine(b.tool, b.memories) : nothingIn(b.tool)}</span>
            {b.memories > 0 && asking !== b.tool && <button type="button" className="page-editor-action" disabled={busy} data-focus-key={`undo:${b.tool}`} aria-label={t("sourceAccess.aiMemoryUndoToolLabel", { tool: toolName(b.tool) })} onClick={() => { setTookBack(null); setAsking(b.tool); }}>{t("sourceAccess.aiMemoryUndoTool")}</button>}
            {/* Nothing to take back: stopping is the whole Undo, so no question.
                Not while a read runs: it may have brought something in since. */}
            {b.memories === 0 && !reading && <button type="button" className="page-editor-action" disabled={busy} data-focus-key={`undo:${b.tool}`} aria-label={t("sourceAccess.aiMemoryStopToolLabel", { tool: toolName(b.tool) })} onClick={() => undoTool.mutate(b.tool)}>{t("sourceAccess.aiMemoryStop")}</button>}
          </div>
          {asking === b.tool && <InlineConfirm message={t("sourceAccess.aiMemoryUndoToolConfirm", { tool: toolName(b.tool) })} confirmLabel={t("sourceAccess.aiMemoryUndoTool")} busy={busy}
            onConfirm={() => { setAsking(null); undoTool.mutate(b.tool); }}
            onCancel={() => { setAsking(null); setFocusOn(`undo:${b.tool}`); }} />}
        </div>)}
        {following && waitingForModel && <p data-testid="ai-memory-no-model">{t("sourceAccess.aiMemoryNoModelWaiting", { count: waitingTotal })}</p>}
        {following && stopped.map((tool) => <div key={tool} className="source-ai-memory-row" data-testid="ai-memory-stopped">
          <span>{t("sourceAccess.aiMemoryToolStopped", { tool: toolName(tool) })}</span>
          <button type="button" className="page-editor-action" disabled={busy} data-focus-key={`follow:${tool}`} aria-label={t("sourceAccess.aiMemoryFollowAgainLabel", { tool: toolName(tool) })} onClick={() => followTool.mutate(tool)}>{t("sourceAccess.aiMemoryFollowAgain")}</button>
        </div>)}
      </>}
      {tookBack && !failure && <p role="status" data-testid="ai-memory-took-back">{t("sourceAccess.aiMemoryTookBack", { tool: toolName(tookBack.tool), count: tookBack.count })}</p>}
      {failure
        ? <div role="alert" className="source-dialog-error">{t("sourceAccess.aiMemoryFailed")}<p>{failure}</p></div>
        : following && status.data?.problem && <div role="alert" className="source-dialog-error"><p>{status.data.problem}</p></div>}
    </section>
    {onPaste && <section className="source-ai-memory" data-testid="ai-memory-cloud">
      <h3>{t("sourceAccess.aiMemoryCloud")}</h3>
      <p>{t("sourceAccess.aiMemoryCloudHint")}</p>
      <button type="button" className="page-editor-action" onClick={() => { onClose(); onPaste(); }}>{t("sourceAccess.aiMemoryPaste")}</button>
    </section>}
  </SourceDialog>;
}
