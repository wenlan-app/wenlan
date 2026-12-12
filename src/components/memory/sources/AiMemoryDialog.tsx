// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { emit } from "@tauri-apps/api/event";
import { useTranslation } from "react-i18next";
import { followAiMemoryTool, getAiMemoryImport, listMemoriesRich, startAiMemoryImport, stopAiMemoryImport, undoAiMemoryTool } from "../../../lib/tauri";
import { InlineConfirm } from "../remoteAccessParts";
import SourceDialog from "./SourceDialog";
import { aiToolName as toolName, followedAiTools } from "./aiMemoryFollowed";

/** What your AI tools remember, in one place: the tools on this computer
 *  are followed one way, by itself, until the person turns it off; tools
 *  whose memory lives in their cloud are pasted in once (the quick way). */
export default function AiMemoryDialog({ onClose, onPaste }: {
  onClose: () => void;
  /** The quick way: copy a prompt into the AI, paste its answer back. */
  onPaste?: () => void;
}) {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const [failure, setFailure] = useState<string | null>(null);
  // What the last Undo for one tool took back, said after it (UX-MEM-9).
  const [tookBack, setTookBack] = useState<{ tool: string; count: number } | null>(null);
  const fail = (error: unknown) => setFailure(error instanceof Error ? error.message : String(error));
  const begin = () => { setFailure(null); setTookBack(null); };
  // While the tools are being read, look again every few seconds, so a
  // tool followed again shows what came in once the read is done.
  const status = useQuery({ queryKey: ["aiMemoryImport"], queryFn: getAiMemoryImport, refetchInterval: (query) => query.state.data?.reading ? 2000 : false });
  const held = status.data?.held ?? 0;
  const [showHeld, setShowHeld] = useState(false);
  const heldMemories = useQuery({
    queryKey: ["memories", "held"],
    queryFn: () => listMemoriesRich(undefined, undefined, undefined, 50, true),
    enabled: showHeld && held > 0,
  });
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
  // Off is only ever the person's; otherwise it is on by itself and may
  // still wait for something to read or an AI to read it (UX-MEM-9).
  const turnedOff = !following && status.data?.off === true;
  const busy = start.isPending || stop.isPending || undoTool.isPending || followTool.isPending;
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
  const followed = followedAiTools(status.data);
  return <SourceDialog title={t("sourceAccess.aiMemory")} onClose={onClose}>
    <section className="source-ai-memory" data-testid="ai-memory-here" ref={here}>
      <h3>{t("sourceAccess.aiMemoryHere")}</h3>
      {status.isPending ? null : <>
        {found.length === 0 ? <p>{t("sourceAccess.aiMemoryNone")}</p> : <>
          <p>{found.map((f) => t("sourceAccess.aiMemoryToolCount", { tool: toolName(f.tool), count: f.memories })).join(t("sourceAccess.aiMemoryListJoin"))}</p>
          <p>{t("sourceAccess.aiMemoryFollows")}</p>
        </>}
        {/* One line for where it stands, with its one switch: Turn off while
            it is on (also before the first read), Turn on once the person
            turned it off and there is something to read with. */}
        {turnedOff
          ? found.length === 0 ? null
            : !status.data?.ready ? <p>{t("sourceAccess.aiMemoryNoModel")}</p>
            : <div className="source-ai-memory-row"><span role="status">{t(start.isPending ? "sourceAccess.aiMemoryReading" : "sourceAccess.aiMemoryOff")}</span>
              <button type="button" className="page-editor-action" data-testid="ai-memory-start" disabled={busy} onClick={() => start.mutate()}>{t("sourceAccess.aiMemoryStart")}</button></div>
          : <div className="source-ai-memory-row" data-testid="ai-memory-state"><span role="status">{t(following ? "sourceAccess.aiMemoryFollowing"
              : found.length === 0 ? "sourceAccess.aiMemoryNothingYet"
              : !status.data?.ready ? "sourceAccess.aiMemoryWaitingModel"
              : "sourceAccess.aiMemoryNotReadYet")}</span>
            <button type="button" className="page-editor-action" disabled={busy} onClick={() => stop.mutate()}>{t("sourceAccess.aiMemoryStop")}</button></div>}
        {/* Each tool's block spans the dialog, so every tool's button sits at
            the same right edge however long its line is. */}
        {following && followed.map((b) => <div key={b.tool} className="source-ai-memory-tool" data-testid="ai-memory-brought-in">
          <div className="source-ai-memory-row">
            <span>{b.memories > 0 ? broughtInLine(b.tool, b.memories) : nothingIn(b.tool)}</span>
            {b.memories > 0 && asking !== b.tool && <button type="button" className="page-editor-action" disabled={busy} data-focus-key={`undo:${b.tool}`} aria-label={t("sourceAccess.aiMemoryUndoToolLabel", { tool: toolName(b.tool) })} onClick={() => { setTookBack(null); setAsking(b.tool); }}>{t("sourceAccess.aiMemoryUndoTool")}</button>}
            {/* Nothing to take back: stopping is the whole Undo, so no question.
                Not while a read runs: it may have brought something in since. */}
            {b.memories === 0 && !reading && <button type="button" className="page-editor-action" disabled={busy} data-focus-key={`undo:${b.tool}`} aria-label={t("sourceAccess.aiMemoryStopToolLabel", { tool: toolName(b.tool) })} onClick={() => undoTool.mutate(b.tool)}>{t("sourceAccess.aiMemoryStopTool")}</button>}
          </div>
          {asking === b.tool && <InlineConfirm message={t("sourceAccess.aiMemoryUndoToolConfirm", { tool: toolName(b.tool) })} confirmLabel={t("sourceAccess.aiMemoryUndoTool")} busy={busy}
            onConfirm={() => { setAsking(null); undoTool.mutate(b.tool); }}
            onCancel={() => { setAsking(null); setFocusOn(`undo:${b.tool}`); }} />}
        </div>)}
        {held > 0 && <>
          <div className="source-ai-memory-row">
            <span>{t("sourceAccess.aiMemoryHeld", { count: held })}</span>
            <button type="button" className="page-editor-action" aria-expanded={showHeld} onClick={() => setShowHeld(!showHeld)}>{t("sourceAccess.aiMemoryDecide")}</button>
          </div>
          {showHeld && heldMemories.isError && <p role="alert">{t("sourceAccess.aiMemoryFailed")}</p>}
          {showHeld && heldMemories.data?.map((memory) => <div key={memory.source_id} className="source-ai-memory-row">
            <button type="button" className="page-info-source-button" onClick={() => { void emit("navigate-to-memory", { sourceId: memory.source_id }); onClose(); }}>
              {memory.title.trim() || memory.content.trimStart().split("\n", 1)[0]}</button>
          </div>)}
        </>}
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
