// SPDX-License-Identifier: AGPL-3.0-only
// Connecting a notes folder to its GitHub repository: say yes, type the short
// code once, pick the repository on GitHub. Each step is one thing to do.
import { useCallback, useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { connectFolderToGithub, syncFolderWithGithub, type FolderOnGithub } from "../../../../lib/tauri";
import { LINKED_VAULTS_QUERY_KEY } from "../../sources/LinkedVaultAsk";
import {
  ALLOW_PAGE,
  GithubDialog,
  LOOK_EVERY_MS,
  TRANSFERS_AFTER_MS,
  codeStep,
  pageLine,
  useGithubCode,
  useGithubPage,
  useLive,
  words,
  type GithubStep,
} from "./githubDialog";

export interface GithubFolderDialogProps {
  readonly folder: FolderOnGithub & { readonly name: string };
  readonly start: "ask" | "allow";
  readonly onClose: () => void;
}

export function GithubFolderDialog({ folder, start, onClose }: GithubFolderDialogProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const live = useLive();
  const page = useGithubPage();
  const { forget } = page;
  const [step, setStep] = useState<"ask" | "code" | "allow">(start);
  const [pending, setPending] = useState(false);
  /** The folder's files are on their way. */
  const [syncing, setSyncing] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const close = useRef(onClose);
  close.current = onClose;

  const connect = useCallback(async (onlyLooking = false) => {
    setPending(true);
    setFailed(null);
    // The code is done with. Picking the repository is not, until GitHub
    // lets Wenlan in.
    setStep((now) => now === "code" ? "ask" : now);
    try {
      await connectFolderToGithub(folder.path, true);
    } catch (error) {
      if (live.current) {
        setPending(false);
        setFailed(words(error, t));
      }
      return;
    }
    const transfers = window.setTimeout(() => { if (live.current) setSyncing(true); }, onlyLooking ? TRANSFERS_AFTER_MS : 0);
    // From here on the folder's row says how it goes, also when the first
    // transfer takes longer than this waits.
    const answer = await syncFolderWithGithub(folder.path).catch(() => null);
    window.clearTimeout(transfers);
    await queryClient.invalidateQueries({ queryKey: LINKED_VAULTS_QUERY_KEY });
    if (!live.current) return;
    setPending(false);
    setSyncing(false);
    const link = answer?.vaults.find((vault) => vault.path === folder.path);
    if (link?.github?.problem?.why === "not_allowed") setStep("allow");
    else close.current();
  }, [folder.path, live, queryClient, t]);

  const code = useGithubCode({ active: step === "code", page, onSignedIn: () => void connect() });

  // Whether the repository was picked on GitHub yet.
  const picking = step === "allow" && page.opened && !pending;
  useEffect(() => {
    if (!picking) return;
    const timer = window.setTimeout(() => void connect(true), LOOK_EVERY_MS);
    return () => window.clearTimeout(timer);
  }, [connect, picking]);
  useEffect(() => { forget(); }, [forget, step]);

  const steps: Record<typeof step, () => GithubStep> = {
    ask: () => ({
      title: t("githubFolder.title", { name: folder.name }),
      picture: <svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5"><path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4.2l2 2h8.8A1.5 1.5 0 0 1 21 9.5v8A1.5 1.5 0 0 1 19.5 19h-15A1.5 1.5 0 0 1 3 17.5z" /></svg>,
      repository: folder.repository,
      line: t("githubFolder.sends"),
      status: failed ?? code.failed,
      children: (
        <button
          type="button"
          className="share-primary"
          disabled={pending || code.pending}
          onClick={() => {
            setFailed(null);
            void code.start().then((typed) => { if (typed) setStep("code"); });
          }}
        >
          {t(syncing ? "githubFolder.syncing" : "githubFolder.continue")}
        </button>
      ),
    }),
    code: () => codeStep(code, page, t),
    allow: () => ({
      title: t("githubFolder.allowTitle"),
      repository: folder.repository,
      line: t("githubFolder.allowHint"),
      status: failed ?? (syncing ? t("githubFolder.syncing") : pageLine(page, t)),
      children: (
        <button type="button" className="share-primary" onClick={() => { setFailed(null); page.show(ALLOW_PAGE); }}>
          {t("githubFolder.openGithub")}
        </button>
      ),
    }),
  };
  return <GithubDialog step={steps[step]()} onClose={onClose} />;
}
