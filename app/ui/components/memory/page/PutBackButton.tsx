// SPDX-License-Identifier: AGPL-3.0-only
// The way back from one change in a page's history, saved as the person's own
// new version through the same save as typing it; the old versions stay in the
// history. The change that made the page's current version puts back the text
// from before it. An older one restores the page as that change left it.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { getPageRevisions, updatePage, type PageHistoryItem } from "../../../lib/tauri";
import { Button } from "../settings/primitives";
import { historyTexts } from "./HistoryChangeDialog";
import { listedVersionAtOrBefore } from "./historyItems";

interface Props {
  readonly pageId: string;
  readonly item: PageHistoryItem;
  readonly onDone: () => void;
}

export function PutBackButton({ pageId, item, onDone }: Props) {
  const { t } = useTranslation();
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
  const fromAny = current ? (item.first_version ?? item.version ?? 0) - 1 : item.version;
  // A rename or a move is in no list, so the new version names the one before it.
  const from = fromAny == null ? fromAny : listedVersionAtOrBefore(history, fromAny);
  const revert = useMutation({
    mutationFn: async () => {
      if (text == null || !revisions.data) throw new Error("nothing to put back");
      const outcome = await updatePage({
        id: pageId,
        content: text,
        expectedVersion: revisions.data.current_version,
        callerId: "wenlan-app",
        operationId: crypto.randomUUID(),
        restoredFrom: from ?? undefined,
      });
      if (outcome.outcome !== "saved") throw new Error(outcome.outcome);
    },
    onSuccess: () => {
      for (const queryKey of [["page-revisions-text", pageId], ["page-revisions", pageId], ["page", pageId], ["page-sentences", pageId]]) {
        void queryClient.invalidateQueries({ queryKey });
      }
      onDone();
    },
    // Opened again, the change compares with the page as it is by then.
    onError: () => void queryClient.invalidateQueries({ queryKey: ["page-revisions-text", pageId], refetchType: "none" }),
  });
  if (text == null) return null;
  return <>
    {revert.isError && <p className="space-recent-changes-error" role="alert">{t("pageHistory.putBackFailed")}</p>}
    <Button variant="secondary" disabled={revert.isPending} onClick={() => revert.mutate()}>{t(current ? "team.changes.revert" : "pageHistory.restoreVersion")}</Button>
  </>;
}
