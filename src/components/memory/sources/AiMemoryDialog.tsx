// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { followAiMemoryTool, getAiMemoryImport, startAiMemoryImport, stopAiMemoryImport, undoAiMemoryTool } from "../../../lib/tauri";
import { confirmAction } from "../../../lib/confirmAction";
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
  const status = useQuery({ queryKey: ["aiMemoryImport"], queryFn: getAiMemoryImport });
  const refresh = () => qc.invalidateQueries({ queryKey: ["aiMemoryImport"] });
  const start = useMutation({ mutationFn: startAiMemoryImport, onMutate: begin, onSuccess: refresh, onError: fail });
  const stop = useMutation({ mutationFn: stopAiMemoryImport, onMutate: begin, onSuccess: refresh, onError: fail });
  // Undo for one tool takes back what came in from it and stops following
  // it; the other tools are still followed (UX-MEM-9).
  const undoTool = useMutation({
    mutationFn: (tool: string) => undoAiMemoryTool(tool),
    onMutate: begin,
    onSuccess: (undone) => { setTookBack({ tool: undone.tool, count: undone.taken_back }); void refresh(); },
    onError: fail,
  });
  const followTool = useMutation({ mutationFn: (tool: string) => followAiMemoryTool(tool), onMutate: begin, onSuccess: refresh, onError: fail });
  const askUndoTool = async (tool: string) => {
    const name = toolName(tool);
    if (!await confirmAction(t("sourceAccess.aiMemoryUndoToolConfirm", { tool: name }), { confirm: t("sourceAccess.aiMemoryUndoTool"), cancel: t("common.cancel") })) return;
    undoTool.mutate(tool);
  };

  const found = status.data?.found ?? [];
  const following = status.data?.import != null;
  const busy = start.isPending || stop.isPending || undoTool.isPending || followTool.isPending;
  const broughtIn = status.data?.import?.brought_in ?? [];
  const stopped = status.data?.import?.stopped ?? [];
  return <SourceDialog title={t("sourceAccess.aiMemory")} onClose={onClose}>
    <section className="source-ai-memory" data-testid="ai-memory-here">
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
        {following && broughtIn.filter((b) => b.memories > 0 && !stopped.includes(b.tool)).map((b) => <div key={b.tool} className="source-ai-memory-row" data-testid="ai-memory-brought-in">
          <span>{t("sourceAccess.aiMemoryBroughtIn", { tool: toolName(b.tool), count: b.memories })}</span>
          <button type="button" className="page-editor-action" disabled={busy} aria-label={t("sourceAccess.aiMemoryUndoToolLabel", { tool: toolName(b.tool) })} onClick={() => void askUndoTool(b.tool)}>{t("sourceAccess.aiMemoryUndoTool")}</button>
        </div>)}
        {following && stopped.map((tool) => <div key={tool} className="source-ai-memory-row" data-testid="ai-memory-stopped">
          <span>{t("sourceAccess.aiMemoryToolStopped", { tool: toolName(tool) })}</span>
          <button type="button" className="page-editor-action" disabled={busy} aria-label={t("sourceAccess.aiMemoryFollowAgainLabel", { tool: toolName(tool) })} onClick={() => followTool.mutate(tool)}>{t("sourceAccess.aiMemoryFollowAgain")}</button>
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
