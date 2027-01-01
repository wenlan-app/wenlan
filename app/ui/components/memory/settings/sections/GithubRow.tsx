// SPDX-License-Identifier: AGPL-3.0-only
// One thing kept the same as its GitHub repository, a notes folder or the
// library: how it stands, and the one button for what it waits for.
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import type { GithubFolderProblem, GithubFolderStatus, MayDelete, NotSynced } from "../../../../lib/tauri";
import { ConfirmDialog } from "../../../ConfirmDialog";
import { Button, SettingRow } from "../primitives";
import { NotSyncedLines } from "./NotSynced";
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
  "holds_other_files", "holds_library", "two_libraries", "merge_open", "no_branch", "staged_changes", "obsidian_git", "other_branch",
  "taken_back_on_github", "not_supported", "both_changed", "same_name", "too_large", "send_refused",
  "keeps_changing", "keeps_failing",
] as const;

/** Why it waits, in one line. The library's folder is Wenlan's own, so its
 *  words never send the person there. */
export function why(problem: GithubFolderProblem, t: TFunction, library = false): string {
  const known = REASONS.find((reason) => reason === problem.why) ?? "other";
  const reason = problem.why === "many_gone"
    ? problem.on_github ? "many_goneOnGithub" : "many_goneHere"
    : library && (known === "moved" || known === "taken_back_on_github" || known === "other") ? `${known}Library` as const : known;
  return t(`githubFolder.why.${reason}`, {
    count: problem.count ?? 0,
    files: listed(problem.files ?? (problem.file ? [problem.file] : []), t),
    said: start(problem.said ?? ""),
  });
}

export function GithubRow({ title, description, name, library = false, status, notSynced, paused, connect, onAllow, sync, stop }: {
  readonly title: string;
  readonly description: string;
  /** What the buttons call it. */
  readonly name: string;
  readonly library?: boolean;
  /** None while it is not connected. */
  readonly status: GithubFolderStatus | undefined;
  /** What does not come along with the library. */
  readonly notSynced?: readonly NotSynced[];
  /** The person must sign in first, which is asked for once, elsewhere. */
  readonly paused: boolean;
  /** The button that connects it. */
  readonly connect: React.ReactNode;
  /** Take the person to where they let Wenlan use the repository. */
  readonly onAllow: () => void;
  /** Look now, and how it stands then. */
  readonly sync: (mayDelete: MayDelete) => Promise<GithubFolderStatus | undefined>;
  readonly stop: () => Promise<unknown>;
}) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const [deleting, setDeleting] = useState<GithubFolderProblem | null>(null);
  /** Yeses given so far, while the other side still asks for its own. */
  const agreed = useRef<MayDelete>({});

  const act = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setFailed(false);
    try {
      await action();
    } catch {
      setFailed(true);
    }
    setBusy(false);
  };
  const deleteToo = async ({ on_github: here, count }: GithubFolderProblem) => {
    const yes = { ...agreed.current, [here ? "in_folder" : "on_github"]: count };
    // Kept only while the other side is asked about next.
    agreed.current = {};
    const now = await sync(yes);
    if (now?.problem?.why === "many_gone") agreed.current = yes;
  };

  const problem = paused ? undefined : status?.problem;
  const waits = problem?.why === "sign_in_again" || (!problem && status?.state === "stopped");
  const control = !status ? connect : (
    <div className="github-folder-control">
      {!problem || waits ? (
        <GithubState synced={status.state === "synced" && !paused}>
          {t(paused ? "githubFolder.paused" : status.state === "synced" ? "githubFolder.synced" : status.state === "later" ? "githubFolder.later" : "githubFolder.checking")}
        </GithubState>
      ) : problem.why === "not_allowed" ? (
        <Button variant="secondary" size="sm" onClick={onAllow}>{t("githubFolder.allow")}</Button>
      ) : problem.why === "many_gone" ? (
        <Button variant="secondary" size="sm" loading={busy} onClick={() => setDeleting(problem)}>
          {t(problem.on_github ? "githubFolder.deleteHere" : "githubFolder.deleteOnGithub")}
        </Button>
      ) : (
        <Button variant="secondary" size="sm" loading={busy} onClick={() => void act(() => sync({}))}>
          {t("githubFolder.tryAgain")}
        </Button>
      )}
      <Button variant="ghost" size="sm" aria-label={t("githubFolder.stopName", { name })} onClick={() => void act(stop)}>
        {t("githubFolder.stop")}
      </Button>
    </div>
  );
  return (
    <>
      <SettingRow
        title={title}
        description={description}
        controlLayout="inline"
        control={control}
        statusLine={status?.kept_both?.length
          ? <p className="github-folder-kept">{t("githubFolder.keptBoth", { files: listed(status.kept_both, t) })}</p>
          : notSynced?.length ? <NotSyncedLines items={notSynced} /> : undefined}
        warning={problem && !waits ? why(problem, t, library) : null}
        error={failed ? t("githubFolder.failed") : null}
      />
      {deleting && (
        <ConfirmDialog
          message={t(deleting.on_github ? library ? "githubFolder.confirmLibrary" : "githubFolder.confirmHere" : "githubFolder.confirmOnGithub", { count: deleting.count ?? 0 })}
          confirmLabel={t("githubFolder.confirmDelete")}
          cancelLabel={t("sharing.cancel")}
          onAnswer={(yes) => {
            setDeleting(null);
            if (yes) void act(() => deleteToo(deleting));
            else agreed.current = {};
          }}
        />
      )}
    </>
  );
}

/** How it stands, beside a dot that is green once both sides are the same. */
export function GithubState({ synced = false, children }: { readonly synced?: boolean; readonly children: React.ReactNode }) {
  return <span className="github-folder-state" data-state={synced ? "synced" : "waiting"}>{children}</span>;
}
