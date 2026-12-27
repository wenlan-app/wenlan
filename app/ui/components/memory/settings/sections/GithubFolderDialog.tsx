// SPDX-License-Identifier: AGPL-3.0-only
// Connecting a notes folder to its GitHub repository: say yes, type the short
// code once, pick the repository on GitHub. Each step is one thing to do.
import { useCallback, useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import {
  clipboardWrite,
  connectFolderToGithub,
  daemonErrorMessage,
  githubSignIn,
  githubSignInCheck,
  githubSignInStart,
  syncFolderWithGithub,
  type FolderOnGithub,
  type GithubSignIn,
} from "../../../../lib/tauri";
import { LINKED_VAULTS_QUERY_KEY } from "../../sources/LinkedVaultAsk";
import { GithubMark } from "./GithubMark";
import "./githubFolders.css";

export const GITHUB_SIGN_IN_KEY = ["github-sign-in"] as const;

/** Where a person picks the repositories Wenlan may use. */
const ALLOW_PAGE = "https://github.com/apps/wenlan-app/installations/new";
/** How often to look whether the repository was picked there. */
const LOOK_EVERY_MS = 5_000;
/** A look that takes longer is a transfer, no longer a question to GitHub. */
const TRANSFERS_AFTER_MS = 3_000;

/** The daemon's `GithubError::TryLater`: only trying again can help. */
const unreachable = (said: string) => said.startsWith("GitHub did not answer");

/** What to say when a step failed; the daemon says best what is wrong here. */
function words(error: unknown, t: TFunction): string {
  const said = daemonErrorMessage(error);
  // One word joined by lines is a code of the daemon's, not a sentence.
  if (said === null || /^[a-z_]+$/.test(said)) return t("githubFolder.failed");
  return unreachable(said) ? t("githubFolder.unreachable") : said;
}

type Step = "ask" | "code" | "allow";

export interface GithubFolderDialogProps {
  /** The folder this is about; none when only signing in again. */
  readonly folder: (FolderOnGithub & { readonly name: string }) | null;
  readonly start: "ask" | "signIn" | "allow";
  /** `signedIn` is true when this ended with a new sign-in and no folder. */
  readonly onClose: (signedIn: boolean) => void;
}

export function GithubFolderDialog({ folder, start, onClose }: GithubFolderDialogProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [step, setStep] = useState<Step>(start === "signIn" ? "code" : start);
  const [signIn, setSignIn] = useState<GithubSignIn | null>(null);
  const [opened, setOpened] = useState(false);
  /** A page the browser did not open, kept up while its step lasts. */
  const [blocked, setBlocked] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  /** The folder's files are on their way. */
  const [syncing, setSyncing] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  // Closed while GitHub was being asked: nothing more happens here.
  const live = useRef(true);
  // Kept aside, so a new one from the page never starts the waiting again.
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    live.current = true;
    const dialog = dialogRef.current;
    if (dialog && !dialog.open) dialog.showModal();
    return () => {
      live.current = false;
      dialog?.close();
    };
  }, []);

  const connect = useCallback(async (onlyLooking = false) => {
    if (!folder) {
      close.current(true);
      return;
    }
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
    else close.current(false);
  }, [folder, queryClient, t]);

  const newCode = useCallback(async () => {
    setPending(true);
    setFailed(null);
    setBlocked(null);
    setOpened(false);
    try {
      const now = await githubSignIn();
      const next = now.state === "signed_in" || (now.state === "waiting" && !now.problem)
        ? now
        : await githubSignInStart();
      if (!live.current) return;
      if (next.state === "signed_in") {
        await connect();
        return;
      }
      setSignIn(next);
      setStep("code");
      setPending(false);
    } catch (error) {
      if (!live.current) return;
      setPending(false);
      setFailed(words(error, t));
    }
  }, [connect, t]);

  const begun = useRef(false);
  useEffect(() => {
    if (start !== "signIn" || begun.current) return;
    begun.current = true;
    void newCode();
  }, [newCode, start]);

  // Whether the code was typed yet. A look that fails is tried again.
  const waiting = step === "code" && signIn?.state === "waiting" && !signIn.problem;
  const every = Math.max(signIn?.check_every ?? 5, 1) * 1000;
  useEffect(() => {
    if (!waiting) return;
    const timer = window.setInterval(() => {
      githubSignInCheck()
        .then((next) => {
          if (!live.current) return;
          setSignIn(next);
          if (next.state !== "signed_in") return;
          window.clearInterval(timer);
          queryClient.setQueryData(GITHUB_SIGN_IN_KEY, next);
          // Opened for the code; the next page is not open yet.
          setOpened(false);
          setBlocked(null);
          void connect();
        })
        .catch((error) => {
          // Not GitHub's doing, such as a disk that takes no sign-in.
          const said = daemonErrorMessage(error);
          if (live.current && said !== null && !unreachable(said)) setFailed(said);
        });
    }, every);
    return () => window.clearInterval(timer);
  }, [connect, every, queryClient, waiting]);

  // Whether the repository was picked on GitHub yet.
  const picking = step === "allow" && opened && !pending;
  useEffect(() => {
    if (!picking) return;
    const timer = window.setTimeout(() => void connect(true), LOOK_EVERY_MS);
    return () => window.clearTimeout(timer);
  }, [connect, picking]);

  const openPage = (page: string) => {
    setOpened(true);
    setFailed(null);
    setBlocked(null);
    Promise.resolve(openExternal(page)).catch(() => {
      if (live.current) setBlocked(page.replace("https://", ""));
    });
  };
  const copyAndOpen = async () => {
    if (!signIn?.code || !signIn.open) return;
    // The code stays on the screen when it cannot be copied.
    await clipboardWrite(signIn.code).catch(() => undefined);
    openPage(signIn.open);
  };

  // No code to wait for and no reason: Wenlan restarted, or signed out
  // elsewhere, and the code went with that.
  const lapsed = signIn !== null && signIn.state !== "waiting" ? "code_expired" as const : undefined;
  const problem = step === "code" ? signIn?.problem ?? lapsed : undefined;
  const title = step === "ask" && folder
    ? t("githubFolder.title", { name: folder.name })
    : step === "allow" ? t("githubFolder.allowTitle")
      : problem ? t(`githubFolder.${problem}`) : t("githubFolder.codeTitle");
  const status = failed
    ?? (step === "allow" && syncing ? t("githubFolder.syncing")
      : blocked && !problem ? t("githubFolder.openYourself", { page: blocked })
      : opened && step !== "ask" && !problem ? t("githubFolder.waiting") : null);
  return (
    <dialog
      ref={dialogRef}
      className="share-dialog github-dialog"
      aria-labelledby="github-dialog-title"
      onCancel={(event) => { event.preventDefault(); onClose(false); }}
    >
      <button type="button" className="github-dialog-close" aria-label={t("githubFolder.close")} onClick={() => onClose(false)}>
        <svg aria-hidden="true" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4"><path d="M3 3l10 10M13 3L3 13" /></svg>
      </button>
      {step === "ask" ? (
        <div className="github-dialog-pair" aria-hidden="true">
          <span className="github-dialog-tile">
            <svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5"><path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4.2l2 2h8.8A1.5 1.5 0 0 1 21 9.5v8A1.5 1.5 0 0 1 19.5 19h-15A1.5 1.5 0 0 1 3 17.5z" /></svg>
          </span>
          <span className="github-dialog-dots" />
          <span className="github-dialog-tile"><GithubMark size={32} /></span>
        </div>
      ) : <div className="github-dialog-pair"><GithubMark size={40} /></div>}
      <h2 id="github-dialog-title">{title}</h2>
      {folder && step !== "code" && (
        <p className="github-dialog-repository">
          <span>{folder.repository}</span>
        </p>
      )}
      {step === "ask" && <p className="github-dialog-line">{t("githubFolder.sends")}</p>}
      {step === "allow" && <p className="github-dialog-line">{t("githubFolder.allowHint")}</p>}
      {step === "code" && !problem && <p className="github-dialog-code">{signIn?.code ?? "\u00a0"}</p>}
      {step === "ask" && (
        <button type="button" className="share-primary" disabled={pending} onClick={() => void newCode()}>
          {t(syncing ? "githubFolder.syncing" : "githubFolder.continue")}
        </button>
      )}
      {step === "code" && (problem || (failed && !signIn) ? (
        <button type="button" className="share-primary" disabled={pending} onClick={() => void newCode()}>
          {t(problem ? "githubFolder.newCode" : "githubFolder.tryAgain")}
        </button>
      ) : (
        <button type="button" className="share-primary" disabled={pending || !signIn?.code} onClick={() => void copyAndOpen()}>
          {t("githubFolder.copyAndOpen")}
        </button>
      ))}
      {step === "allow" && (
        <button type="button" className="share-primary" onClick={() => openPage(ALLOW_PAGE)}>{t("githubFolder.openGithub")}</button>
      )}
      <p className="github-dialog-wait" role="status">
        {status}
      </p>
    </dialog>
  );
}
