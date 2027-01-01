// SPDX-License-Identifier: AGPL-3.0-only
// The way back from one change in a page's history, saved as the person's own
// new version through the same save as typing it; the old versions stay in the
// history. The change that made the page's current version puts back the text
// from before it. An older one restores the page as that change left it.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { getPageRevisions, undoFixPageSource, updatePage, type PageHistoryItem } from "../../../lib/tauri";
import { Button } from "../settings/primitives";
import { fixSourceUndoProblem } from "./fixSource";
import { historyTexts } from "./HistoryChangeDialog";

interface Props {
  readonly pageId: string;
  readonly item: PageHistoryItem;
  readonly onDone: () => void;
}

export function PutBackButton({ pageId, item, onDone }: Props) {
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const revisions = useQuery({
    queryKey: ["page-revisions-text", pageId],
    queryFn: () => getPageRevisions(pageId, true),
    staleTime: 30_000,
    retry: false,
  });
  const history = revisions.data?.history ?? [];
  const texts = historyTexts(history, item);
  // The newest change to the text: only archiving, unarchiving or saves that kept
  // its text, such as a rename, came after it.
  const current = history.every((entry) =>
    entry.kind === "source_update" || entry.kind === "archived" || entry.kind === "restored" || (entry.version ?? 0) <= (item.version ?? 0) || entry.text === texts.after);
  // The page's own text now: a version that reads the same has nothing to restore.
  const now = history.find((entry) => entry.kind !== "source_update" && entry.version === revisions.data?.current_version)?.text;
  const earlier = current ? texts.before : texts.after;
  const text = item.kind === "source_update" || !revisions.data || earlier === now ? null : earlier;
  const from = current ? (item.first_version ?? item.version ?? 0) - 1 : item.version;
  // Why Wenlan refused, in its own words; a page that moved on has its own line.
  const [refused, setRefused] = useState<string | null>(null);
  const revert = useMutation({
    mutationFn: async () => {
      if (text == null || !revisions.data) throw new Error("nothing to put back");
      setRefused(null);
      const outcome = await updatePage({
        id: pageId,
        content: text,
        expectedVersion: revisions.data.current_version,
        callerId: "wenlan-app",
        operationId: crypto.randomUUID(),
        restoredFrom: from ?? undefined,
      });
      if (outcome.outcome === "failure") setRefused(outcome.message);
      if (outcome.outcome !== "saved") throw new Error(outcome.outcome);
    },
    onSuccess: () => {
      for (const queryKey of [["page-revisions-text", pageId], ["page-revisions", pageId], ["page", pageId], ["page-sentences", pageId]]) {
        void queryClient.invalidateQueries({ queryKey });
      }
      onDone();
      // A Fix now may have corrected where the words came from: back too, as
      // its own Undo does. Nothing to put back for any other change.
      if (current && item.kind === "ai_edit" && item.version != null) {
        void undoFixPageSource(pageId, item.version).then(({ left }) => {
          const problem = fixSourceUndoProblem(left, t, i18n.language);
          if (problem) toast.error(problem);
        }).catch(() => undefined);
      }
    },
    // Opened again, the change compares with the page as it is by then.
    onError: () => void queryClient.invalidateQueries({ queryKey: ["page-revisions-text", pageId], refetchType: "none" }),
  });
  if (text == null) return null;
  return <>
    {revert.isError && <p className="space-recent-changes-error" role="alert">{refused ?? t("pageHistory.putBackFailed")}</p>}
    <Button variant="secondary" disabled={revert.isPending} onClick={() => revert.mutate()}>{t(current ? "team.changes.revert" : "pageHistory.restoreVersion")}</Button>
  </>;
}
