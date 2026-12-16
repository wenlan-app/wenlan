// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { undoAiMemoryTool } from "../../../lib/tauri";
import { InlineConfirm } from "../remoteAccessParts";
import { aiToolName } from "./aiMemoryFollowed";

export type AiMemoryUndoResult = { tool: string; count: number };

/** Shared undo state for the dialog and memory tile surfaces. */
export function useAiMemoryUndo({
  onMutate,
  onSuccess,
  onError,
}: {
  onMutate?: () => void;
  onSuccess?: (result: AiMemoryUndoResult) => void;
  onError?: (error: unknown, tool: string) => void;
} = {}) {
  const queryClient = useQueryClient();
  const [asking, setAsking] = useState<string | null>(null);
  const [tookBack, setTookBack] = useState<AiMemoryUndoResult | null>(null);
  const mutation = useMutation({
    mutationKey: ["undoAiMemoryTool"],
    mutationFn: (tool: string) => undoAiMemoryTool(tool),
    onMutate: () => { setTookBack(null); onMutate?.(); },
    onSuccess: (result) => {
      // With nothing taken back the row saying "not followed" is the whole answer.
      if (result.taken_back > 0) setTookBack({ tool: result.tool, count: result.taken_back });
      void queryClient.invalidateQueries({ queryKey: ["aiMemoryImport"] });
      void queryClient.invalidateQueries({ queryKey: ["memories"] });
      onSuccess?.({ tool: result.tool, count: result.taken_back });
    },
    onError: (error, tool) => onError?.(error, tool),
  });
  return {
    asking,
    tookBack,
    isPending: mutation.isPending,
    clear: () => setTookBack(null),
    ask: (tool: string) => { setTookBack(null); setAsking(tool); },
    cancel: () => setAsking(null),
    undo: (tool: string) => mutation.mutate(tool),
    confirm: (tool: string) => { setAsking(null); mutation.mutate(tool); },
  };
}

/** The per-tool confirmation and action shared by AI memory surfaces. */
export function AiMemoryUndoControl({
  tool,
  memories,
  reading = false,
  busy = false,
  asking,
  onAsk,
  onConfirm,
  onCancel,
  onDirectUndo,
}: {
  tool: string;
  memories: number;
  reading?: boolean;
  busy?: boolean;
  asking: boolean;
  onAsk: () => void;
  onConfirm: () => void;
  onCancel: () => void;
  onDirectUndo: () => void;
}) {
  const { t } = useTranslation();
  const name = aiToolName(tool);
  return <>
    {memories > 0 && !asking && <button type="button" className="page-editor-action" disabled={busy} data-focus-key={`undo:${tool}`} aria-label={t("sourceAccess.aiMemoryUndoToolLabel", { tool: name })} onClick={onAsk}>{t("sourceAccess.aiMemoryUndoTool")}</button>}
    {memories === 0 && !reading && <button type="button" className="page-editor-action" disabled={busy} data-focus-key={`undo:${tool}`} aria-label={t("sourceAccess.aiMemoryStopToolLabel", { tool: name })} onClick={onDirectUndo}>{t("sourceAccess.aiMemoryStopTool")}</button>}
    {asking && <div className="basis-full"><InlineConfirm message={t("sourceAccess.aiMemoryUndoToolConfirm", { tool: name })} confirmLabel={t("sourceAccess.aiMemoryUndoTool")} busy={busy} onConfirm={onConfirm} onCancel={onCancel} /></div>}
  </>;
}

export function AiMemoryTookBackMessage({ result }: { result: AiMemoryUndoResult | null }) {
  const { t } = useTranslation();
  return result ? <p role="status" tabIndex={-1} data-focus-key="took-back" data-testid="ai-memory-took-back">{t("sourceAccess.aiMemoryTookBack", { tool: aiToolName(result.tool), count: result.count })}</p> : null;
}
