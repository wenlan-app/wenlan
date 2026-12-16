// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { getAiMemoryImport, startAiMemoryImport } from "../../../lib/tauri";
import AiMemoryDialog from "./AiMemoryDialog";
import { aiToolName, followedAiTools } from "./aiMemoryFollowed";

/** The shared entry row for reviewing what AI tools remember. */
export default function AiMemoryRow({ onPaste, onOpenMemories }: { onPaste?: () => void; onOpenMemories?: () => void }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const aiMemory = useQuery({
    queryKey: ["aiMemoryImport"],
    queryFn: getAiMemoryImport,
    retry: false,
    refetchInterval: (query) => query.state.data?.reading ? 2000 : false,
  });
  const followed = followedAiTools(aiMemory.data);
  const tools = followed.map((b) => aiToolName(b.tool)).join(t("sourceAccess.aiMemoryListJoin"));
  const broughtIn = followed.reduce((sum, b) => sum + b.memories, 0);
  const on = aiMemory.data?.import != null;
  const held = aiMemory.data?.held ?? 0;
  const found = (aiMemory.data?.found ?? []).length > 0;
  const off = !on && aiMemory.data?.off === true;
  const foundTools = (aiMemory.data?.found ?? []).map((f) => aiToolName(f.tool)).join(t("sourceAccess.aiMemoryListJoin"));
  const start = useMutation({
    mutationFn: startAiMemoryImport,
    onMutate: () => setFailure(null),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["aiMemoryImport"] }),
    onError: (error) => setFailure(error instanceof Error ? error.message : String(error)),
  });
  const line = on
    ? followed.length === 0 ? t("sourceAccess.aiMemoryRowNoTool")
      : aiMemory.data?.reading ? t("sourceAccess.aiMemoryRowReading", { tools })
      : t("sourceAccess.aiMemoryRowBroughtIn", { tools, count: broughtIn })
    : off
      ? !found ? t("sourceAccess.aiMemoryRowNone")
        : !aiMemory.data?.ready ? t("sourceAccess.aiMemoryRowNoModel")
        : start.isPending ? t("sourceAccess.aiMemoryReading")
        : t("sourceAccess.aiMemoryRowOff")
      : !found ? t("sourceAccess.aiMemoryRowNothingYet")
      : !aiMemory.data?.ready ? t("sourceAccess.aiMemoryRowWaitingModel")
      : t("sourceAccess.aiMemoryRowNotRead", { tools: foundTools });
  const buttonClass = "inline-flex items-center gap-1.5 rounded-[var(--mem-radius-sm)] px-3 py-1.5 text-xs font-medium transition-colors border border-[var(--mem-border)] text-[var(--mem-text-secondary)] hover:border-[var(--mem-accent-indigo)] hover:text-[var(--mem-accent-indigo)]";
  return <>
    {aiMemory.data && <div className="rounded-[var(--mem-radius-lg)] border border-[var(--mem-border)] bg-[var(--mem-surface)]" data-testid="sources-ai-memory-row">
      <div className="flex items-center justify-between px-4 py-3">
        <div className="flex-1 min-w-0">
          <span className="block text-sm font-medium text-[var(--mem-text)] truncate">{t("sourceAccess.aiMemory")}</span>
          <p className="mt-0.5" role="status" style={{ fontFamily: "var(--mem-font-mono)", fontSize: "var(--mem-text-2xs)", color: "var(--mem-text-tertiary)" }}>
            {line}{held > 0 && t("sourceAccess.aiMemoryRowHeld", { count: held })}
          </p>
        </div>
        <div className="flex items-center gap-2 ml-3">
          {onOpenMemories && broughtIn > 0 && <button type="button" onClick={onOpenMemories} className={buttonClass}>{t("sourceAccess.aiMemorySeeMemories")}</button>}
          {!off ? <button type="button" onClick={() => setOpen(true)} aria-label={t("sourceAccess.aiMemoryOpenLabel")} className={buttonClass}>{t("sourceAccess.aiMemoryOpen")}</button>
            : found && aiMemory.data?.ready ? <button type="button" onClick={() => start.mutate()} disabled={start.isPending} aria-label={t("sourceAccess.aiMemoryTurnOnLabel")} className={buttonClass}>{t("sourceAccess.aiMemoryStart")}</button>
            : null}
        </div>
      </div>
      {failure && <div role="alert" className="px-4 pb-3 text-xs text-[var(--mem-status-danger-text)]">{t("sourceAccess.aiMemoryFailed")} {failure}</div>}
    </div>}
    {open && <AiMemoryDialog onPaste={onPaste} onClose={() => setOpen(false)} />}
  </>;
}
