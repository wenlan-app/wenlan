// SPDX-License-Identifier: AGPL-3.0-only
// Settings › Account, below the library: each linked notes folder that belongs
// to a GitHub repository, with one button.
import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import {
  connectFolderToGithub,
  listFoldersOnGithub,
  listLinkedVaults,
  syncFolderWithGithub,
} from "../../../../lib/tauri";
import { LINKED_VAULTS_QUERY_KEY } from "../../sources/LinkedVaultAsk";
import { SettingsGroup } from "../SettingsView";
import { Button } from "../primitives";
import { GithubFolderDialog, type GithubFolderDialogProps } from "./GithubFolderDialog";
import { GithubMark } from "./GithubMark";
import { GithubRow } from "./GithubRow";

export default function GithubFolders({ paused }: {
  /** The person must sign in first, which is asked for once, above. */
  readonly paused: boolean;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const onGithub = useQuery({ queryKey: ["folders-on-github"], queryFn: listFoldersOnGithub, retry: false });
  const vaults = useQuery({ queryKey: LINKED_VAULTS_QUERY_KEY, queryFn: listLinkedVaults, retry: false, refetchInterval: 10_000 });
  const [dialog, setDialog] = useState<Omit<GithubFolderDialogProps, "onClose"> | null>(null);

  const rows = (vaults.data?.vaults ?? []).flatMap((vault) => {
    const repository = vault.github?.repository
      ?? onGithub.data?.find((folder) => folder.path === vault.path)?.repository;
    return repository ? [{ path: vault.path, name: vault.folder, repository, status: vault.github }] : [];
  });
  if (rows.length === 0) return null;
  const refresh = () => queryClient.invalidateQueries({ queryKey: LINKED_VAULTS_QUERY_KEY });
  return (
    <SettingsGroup heading={t("account.folders")} className="mem-fade-up">
      {rows.map((row) => (
        <GithubRow
          key={row.path}
          title={row.name}
          description={row.repository}
          name={row.name}
          status={row.status}
          paused={paused}
          connect={(
            <Button variant="secondary" size="sm" onClick={() => setDialog({ folder: row, start: "ask" })} aria-label={t("githubFolder.connectName", { name: row.name })}>
              <GithubMark size={14} />
              {t("githubFolder.connect")}
            </Button>
          )}
          onAllow={() => setDialog({ folder: row, start: "allow" })}
          sync={async (mayDelete) => {
            try {
              const answer = await syncFolderWithGithub(row.path, mayDelete);
              return answer.vaults.find((vault) => vault.path === row.path)?.github;
            } finally {
              await refresh();
            }
          }}
          stop={() => connectFolderToGithub(row.path, false).finally(refresh)}
        />
      ))}
      {dialog && <GithubFolderDialog {...dialog} onClose={() => { setDialog(null); void refresh(); }} />}
    </SettingsGroup>
  );
}
