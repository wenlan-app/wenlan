// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { getAiMemoryImport, startAiMemoryImport, type AiMemoryStatus } from "../../../lib/tauri";
import AiMemoryDialog from "./AiMemoryDialog";
import { aiToolName, followedAiTools } from "./aiMemoryFollowed";

/** Where following stands, in one line; Sources and Memories both say it. */
export function aiMemoryLine(status: AiMemoryStatus | undefined, t: TFunction, starting = false) {
  const followed = followedAiTools(status);
  const tools = followed.map((b) => aiToolName(b.tool)).join(t("sourceAccess.aiMemoryListJoin"));
  const broughtIn = followed.reduce((sum, b) => sum + b.memories, 0);
  const on = status?.import != null;
  const found = (status?.found ?? []).length > 0;
  // Nothing read yet, or the last read left some of a followed tool's notes.
  const unread = !status?.import?.last_at || (status.import.waiting_by_tool ?? []).some((w) => w.memories > 0 && followed.some((b) => b.tool === w.tool));
  const off = !on && status?.off === true;
  const foundTools = (status?.found ?? []).map((f) => aiToolName(f.tool)).join(t("sourceAccess.aiMemoryListJoin"));
  return on
    ? followed.length === 0 ? t("sourceAccess.aiMemoryRowNoTool")
      : status?.reading ? t("sourceAccess.aiMemoryRowReading", { tools })
      : broughtIn === 0 && found && !status?.ready && unread ? t("sourceAccess.aiMemoryRowWaitingModel")
      : t("sourceAccess.aiMemoryRowBroughtIn", { tools, count: broughtIn })
    : off
      ? !found ? t("sourceAccess.aiMemoryRowNone")
        : starting ? t("sourceAccess.aiMemoryReading")
        : t("sourceAccess.aiMemoryRowOff")
      : !found ? t("sourceAccess.aiMemoryRowNothingYet")
      : !status?.ready ? t("sourceAccess.aiMemoryRowWaitingModel")
      : t("sourceAccess.aiMemoryRowNotRead", { tools: foundTools });
}

/** The shared entry row for reviewing what AI tools remember. */
export default function AiMemoryRow({ onPaste }: { onPaste?: () => void }) {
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
  const held = aiMemory.data?.held ?? 0;
  const found = (aiMemory.data?.found ?? []).length > 0;
  const off = aiMemory.data?.import == null && aiMemory.data?.off === true;
  const start = useMutation({
    mutationFn: startAiMemoryImport,
    onMutate: () => setFailure(null),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["aiMemoryImport"] }),
    onError: (error) => setFailure(error instanceof Error ? error.message : String(error)),
  });
  const line = aiMemoryLine(aiMemory.data, t, start.isPending);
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
          {!off ? <button type="button" onClick={() => setOpen(true)} aria-label={t("sourceAccess.aiMemoryOpenLabel")} className={buttonClass}>{t("sourceAccess.aiMemoryOpen")}</button>
            : found ? <button type="button" onClick={() => start.mutate()} disabled={start.isPending} aria-label={t("sourceAccess.aiMemoryTurnOnLabel")} className={buttonClass}>{t("sourceAccess.aiMemoryStart")}</button>
            : null}
        </div>
      </div>
      {failure && <div role="alert" className="px-4 pb-3 text-xs text-[var(--mem-status-danger-text)]">{t("sourceAccess.aiMemoryFailed")} {failure}</div>}
    </div>}
    {open && <AiMemoryDialog onPaste={onPaste} onClose={() => setOpen(false)} />}
  </>;
}
