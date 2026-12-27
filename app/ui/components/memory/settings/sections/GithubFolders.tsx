// SPDX-License-Identifier: AGPL-3.0-only
// Settings › Sync, below the library: each linked notes folder that belongs to
// a GitHub repository, with one button, and who is signed in.
import { useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  connectFolderToGithub,
  githubSignIn,
  githubSignOut,
  listFoldersOnGithub,
  listLinkedVaults,
  syncFolderWithGithub,
  type FolderOnGithub,
  type GithubFolderProblem,
  type GithubFolderStatus,
  type LinkedVaults,
  type MayDelete,
} from "../../../../lib/tauri";
import { ConfirmDialog } from "../../../ConfirmDialog";
import { LINKED_VAULTS_QUERY_KEY } from "../../sources/LinkedVaultAsk";
import { SettingsGroup } from "../SettingsView";
import { Button, SettingRow } from "../primitives";
import { GITHUB_SIGN_IN_KEY, GithubFolderDialog, type GithubFolderDialogProps } from "./GithubFolderDialog";
import { GithubMark } from "./GithubMark";
import "../../sharing/sharing.css";
import "./githubFolders.css";

const listed = (files: readonly string[], t: TFunction) => files.join(t("githubFolder.listJoin"));

/** Git's and GitHub's own words can run on; the start says it. */
const start = (said: string) => {
  const line = said.trim().split("\n", 1)[0];
  return line.length > 120 ? `${line.slice(0, 119).trimEnd()}…` : line;
};

/** The daemon's reasons (`FolderSyncProblem`) that have words of their own. */
const REASONS = [
  "no_git", "not_a_repository", "nothing_saved_yet", "points_elsewhere", "not_private", "not_allowed", "moved",
  "merge_open", "no_branch", "staged_changes", "obsidian_git", "other_branch", "taken_back_on_github",
  "not_supported", "both_changed", "same_name", "too_large", "send_refused", "keeps_changing", "keeps_failing",
] as const;

/** Why the folder waits, in one line. */
function why(problem: GithubFolderProblem, t: TFunction): string {
  const reason = problem.why === "many_gone"
    ? problem.on_github ? "many_goneOnGithub" : "many_goneHere"
    : REASONS.find((known) => known === problem.why) ?? "other";
  return t(`githubFolder.why.${reason}`, {
    count: problem.count ?? 0,
    files: listed(problem.files ?? (problem.file ? [problem.file] : []), t),
    said: start(problem.said ?? ""),
  });
}

interface Row extends FolderOnGithub {
  readonly name: string;
  readonly status: GithubFolderStatus | undefined;
}

export default function GithubFolders() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const onGithub = useQuery({ queryKey: ["folders-on-github"], queryFn: listFoldersOnGithub, retry: false });
  const vaults = useQuery({ queryKey: LINKED_VAULTS_QUERY_KEY, queryFn: listLinkedVaults, retry: false, refetchInterval: 10_000 });
  const signIn = useQuery({ queryKey: GITHUB_SIGN_IN_KEY, queryFn: githubSignIn, retry: false, refetchInterval: 10_000 });
  const [dialog, setDialog] = useState<Omit<GithubFolderDialogProps, "onClose"> | null>(null);
  const [deleting, setDeleting] = useState<Row | null>(null);
  /** The folder a button here is working on. */
  const [busy, setBusy] = useState<string | null>(null);
  /** Where the last button did not work: a folder, or "" for the sign-in. */
  const [failed, setFailed] = useState<string | null>(null);
  /** Yeses given so far, while the other side still asks for its own. */
  const agreed = useRef(new Map<string, MayDelete>());

  const refresh = async () => {
    await queryClient.invalidateQueries({ queryKey: LINKED_VAULTS_QUERY_KEY });
    await queryClient.invalidateQueries({ queryKey: GITHUB_SIGN_IN_KEY });
  };
  const act = async (path: string, action: () => Promise<unknown>) => {
    setBusy(path);
    setFailed((now) => now === path ? null : now);
    try {
      await action();
    } catch {
      setFailed(path);
    }
    await refresh();
    setBusy(null);
  };

  const rows: Row[] = (vaults.data?.vaults ?? []).flatMap((vault) => {
    const repository = vault.github?.repository
      ?? onGithub.data?.find((folder) => folder.path === vault.path)?.repository;
    return repository ? [{ path: vault.path, name: vault.folder, repository, status: vault.github }] : [];
  });
  const connected = rows.filter((row) => row.status);
  const signedIn = signIn.data?.state === "signed_in";
  // Asked for once, here, and not again on each folder.
  const signInAgain = signIn.data !== undefined && !signedIn && connected.length > 0;
  if (rows.length === 0 && !signedIn) return null;

  const closed = (again: boolean) => {
    setDialog(null);
    void refresh();
    if (!again) return;
    void (async () => {
      for (const row of connected) await act(row.path, () => syncFolderWithGithub(row.path));
    })();
  };
  const control = (row: Row) => {
    const status = row.status;
    if (!status) {
      return (
        <Button variant="secondary" size="sm" onClick={() => setDialog({ folder: row, start: "ask" })} aria-label={t("githubFolder.connectName", { name: row.name })}>
          <GithubMark size={14} />
          {t("githubFolder.connect")}
        </Button>
      );
    }
    const problem = signInAgain ? undefined : status.problem;
    const waits = problem?.why === "sign_in_again" || (!problem && status.state === "stopped");
    return (
      <div className="github-folder-control">
        {!problem || waits ? (
          <span className="github-folder-state" data-state={status.state === "synced" && !signInAgain ? "synced" : "waiting"}>
            {t(signInAgain ? "githubFolder.paused" : status.state === "synced" ? "githubFolder.synced" : status.state === "later" ? "githubFolder.later" : "githubFolder.checking")}
          </span>
        ) : problem.why === "not_allowed" ? (
          <Button variant="secondary" size="sm" onClick={() => setDialog({ folder: row, start: "allow" })}>{t("githubFolder.allow")}</Button>
        ) : problem.why === "many_gone" ? (
          <Button variant="secondary" size="sm" loading={busy === row.path} onClick={() => setDeleting(row)}>
            {t(problem.on_github ? "githubFolder.deleteHere" : "githubFolder.deleteOnGithub")}
          </Button>
        ) : (
          <Button variant="secondary" size="sm" loading={busy === row.path} onClick={() => void act(row.path, () => syncFolderWithGithub(row.path))}>
            {t("githubFolder.tryAgain")}
          </Button>
        )}
        <Button variant="ghost" size="sm" aria-label={t("githubFolder.stopName", { name: row.name })} onClick={() => void act(row.path, () => connectFolderToGithub(row.path, false))}>
          {t("githubFolder.stop")}
        </Button>
      </div>
    );
  };
  const deleteToo = async ({ path, status }: Row) => {
    const { on_github: here, count } = status?.problem ?? {};
    const yes = { ...agreed.current.get(path), [here ? "in_folder" : "on_github"]: count };
    // Kept only while the other side is asked about next.
    agreed.current.delete(path);
    const answer: LinkedVaults = await syncFolderWithGithub(path, yes);
    const problem = answer.vaults.find((vault) => vault.path === path)?.github?.problem;
    if (problem?.why === "many_gone") agreed.current.set(path, yes);
  };
  const kept = (row: Row) => row.status?.kept_both?.length
    ? <p className="github-folder-kept">{t("githubFolder.keptBoth", { files: listed(row.status.kept_both, t) })}</p>
    : undefined;
  const warning = (row: Row) => {
    const problem = signInAgain ? undefined : row.status?.problem;
    return problem && problem.why !== "sign_in_again" ? why(problem, t) : null;
  };
  const deletingHere = deleting?.status?.problem?.on_github === true;
  return (
    <SettingsGroup className="mem-fade-up" style={{ animationDelay: "15ms" }}>
      {rows.map((row) => (
        <SettingRow
          key={row.path}
          title={row.name}
          description={row.repository}
          controlLayout="inline"
          control={control(row)}
          statusLine={kept(row)}
          warning={warning(row)}
          error={failed === row.path ? t("githubFolder.failed") : null}
        />
      ))}
      {(signedIn || signInAgain) && (
        <SettingRow
          title={t("githubFolder.account")}
          description={signedIn
            ? t("githubFolder.signedIn", { name: signIn.data?.login ?? "" })
            : t("githubFolder.signedOut")}
          controlLayout="inline"
          control={signedIn ? (
            <Button variant="ghost" size="sm" onClick={() => void act("", githubSignOut)}>{t("githubFolder.signOut")}</Button>
          ) : (
            <Button variant="secondary" size="sm" onClick={() => setDialog({ folder: null, start: "signIn" })}>{t("githubFolder.signInAgain")}</Button>
          )}
          error={failed === "" ? t("githubFolder.failed") : null}
        />
      )}
      {dialog && <GithubFolderDialog {...dialog} onClose={closed} />}
      {deleting && (
        <ConfirmDialog
          message={t(deletingHere ? "githubFolder.confirmHere" : "githubFolder.confirmOnGithub", { count: deleting.status?.problem?.count ?? 0 })}
          confirmLabel={t("githubFolder.confirmDelete")}
          cancelLabel={t("sharing.cancel")}
          onAnswer={(yes) => {
            const row = deleting;
            setDeleting(null);
            if (yes) void act(row.path, () => deleteToo(row));
            else agreed.current.delete(row.path);
          }}
        />
      )}
    </SettingsGroup>
  );
}
