// SPDX-License-Identifier: AGPL-3.0-only
// What every GitHub box shares: its frame, the page it opens in the browser,
// and the short code a person types there once.
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { LockSimple } from "@phosphor-icons/react";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import {
  clipboardWrite,
  daemonErrorMessage,
  githubSignIn,
  githubSignInCheck,
  githubSignInStart,
  type GithubSignIn,
} from "../../../../lib/tauri";
import { GithubMark } from "./GithubMark";
import "../../sharing/sharing.css";
import "./githubFolders.css";

export const GITHUB_SIGN_IN_KEY = ["github-sign-in"] as const;

/** Where a person picks the repositories Wenlan may use. */
export const ALLOW_PAGE = "https://github.com/apps/wenlan-app/installations/new";
/** How often to look whether the repository was picked there. */
export const LOOK_EVERY_MS = 5_000;
/** A look that takes longer is a transfer, no longer a question to GitHub. */
export const TRANSFERS_AFTER_MS = 3_000;

/** The daemon's `GithubError::TryLater`: only trying again can help. */
export const unreachable = (said: string) => said.startsWith("GitHub did not answer");

/** What to say when a step failed; the daemon says best what is wrong here. */
export function words(error: unknown, t: TFunction): string {
  const said = daemonErrorMessage(error);
  // One word joined by lines is a code of the daemon's, not a sentence, and
  // what Git says is for no one here.
  if (said === null || /^([a-z_]+$|git )/.test(said)) return t("githubFolder.failed");
  return unreachable(said) ? t("githubFolder.unreachable") : said;
}

/** Whether the box is still up: closed while GitHub was asked, nothing more
 *  happens in it. */
export function useLive() {
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => { live.current = false; };
  }, []);
  return live;
}

/** The page a step opens in the browser. */
export function useGithubPage() {
  const live = useLive();
  const [opened, setOpened] = useState(false);
  /** A page the browser did not open, kept up while its step lasts. */
  const [blocked, setBlocked] = useState<string | null>(null);
  const show = useCallback((page: string) => {
    setOpened(true);
    setBlocked(null);
    Promise.resolve(openExternal(page)).catch(() => {
      if (live.current) setBlocked(page.replace("https://", ""));
    });
  }, [live]);
  /** The next page is not open yet. */
  const forget = useCallback(() => {
    setOpened(false);
    setBlocked(null);
  }, []);
  return { opened, blocked, show, forget };
}

export type GithubPage = ReturnType<typeof useGithubPage>;

/** The short code: asked for, shown, and looked at until it was typed. */
export function useGithubCode({ active, page, onSignedIn }: {
  /** The box shows this step now. */
  readonly active: boolean;
  readonly page: GithubPage;
  readonly onSignedIn: () => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const live = useLive();
  const [signIn, setSignIn] = useState<GithubSignIn | null>(null);
  const [pending, setPending] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  // Kept aside, so a new one from the box never starts the waiting again.
  const done = useRef(onSignedIn);
  done.current = onSignedIn;
  const { show, forget } = page;

  /** Whether there is a code to type now. A person already signed in goes on
   *  at once. */
  const start = useCallback(async (): Promise<boolean> => {
    setPending(true);
    setFailed(null);
    forget();
    try {
      const now = await githubSignIn();
      const next = now.state === "signed_in" || (now.state === "waiting" && !now.problem)
        ? now
        : await githubSignInStart();
      if (!live.current) return false;
      setPending(false);
      if (next.state !== "signed_in") {
        setSignIn(next);
        return true;
      }
      done.current();
    } catch (error) {
      if (!live.current) return false;
      setPending(false);
      setFailed(words(error, t));
    }
    return false;
  }, [forget, live, t]);

  // Whether the code was typed yet. A look that fails is tried again.
  const waiting = active && signIn?.state === "waiting" && !signIn.problem;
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
          forget();
          done.current();
        })
        .catch((error) => {
          // Not GitHub's doing, such as a disk that takes no sign-in.
          const said = daemonErrorMessage(error);
          if (live.current && said !== null && !unreachable(said)) setFailed(said);
        });
    }, every);
    return () => window.clearInterval(timer);
  }, [every, forget, live, queryClient, waiting]);

  const copyAndOpen = async () => {
    if (!signIn?.code || !signIn.open) return;
    // The code stays on the screen when it cannot be copied.
    await clipboardWrite(signIn.code).catch(() => undefined);
    show(signIn.open);
  };
  // No code to wait for and no reason: Wenlan restarted, or signed out
  // elsewhere, and the code went with that.
  const lapsed = signIn !== null && signIn.state !== "waiting" ? "code_expired" as const : undefined;
  return { signIn, problem: signIn?.problem ?? lapsed, pending, failed, start, copyAndOpen };
}

export type GithubCode = ReturnType<typeof useGithubCode>;

/** The line under a page's button, while that page is open. */
export function pageLine(page: GithubPage, t: TFunction): string | null {
  if (page.blocked) return t("githubFolder.openYourself", { page: page.blocked });
  return page.opened ? t("githubFolder.waiting") : null;
}

/** What the box shows while a code is typed on GitHub. */
export function codeStep(code: GithubCode, page: GithubPage, t: TFunction): GithubStep {
  const { signIn, problem, pending, failed } = code;
  const again = problem !== undefined || (failed !== null && !signIn);
  return {
    title: t(problem ? `githubFolder.${problem}` : "githubFolder.codeTitle"),
    status: failed ?? (problem ? null : pageLine(page, t)),
    children: (
      <>
        {!problem && <p className="github-dialog-code">{signIn?.code ?? "\u00a0"}</p>}
        <button
          type="button"
          className="share-primary"
          disabled={pending || (!again && !signIn?.code)}
          onClick={() => void (again ? code.start() : code.copyAndOpen())}
        >
          {t(problem ? "githubFolder.newCode" : again ? "githubFolder.tryAgain" : "githubFolder.copyAndOpen")}
        </button>
      </>
    ),
  };
}

/** One step of a box: a picture, a title, what the step needs, and a line that
 *  says how it goes. */
export interface GithubStep {
  readonly title: string;
  /** What is joined with GitHub here; GitHub's mark alone when left out, and
   *  no picture for `null`. */
  readonly picture?: ReactNode | null;
  readonly repository?: string;
  /** Only the person can see that repository. */
  readonly lock?: boolean;
  readonly line?: string;
  readonly status: string | null;
  readonly children: ReactNode;
}

export function GithubDialog({ step, onClose }: { readonly step: GithubStep; readonly onClose: () => void }) {
  const { title, picture, repository, lock, line, status, children } = step;
  const { t } = useTranslation();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  // Before the box leaves the page, so the keyboard goes back to the button
  // that opened it.
  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    const opener = document.activeElement;
    if (dialog && !dialog.open) dialog.showModal();
    return () => {
      dialog?.close();
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  }, []);
  // Each step begins at its title, which a screen reader then says. The button
  // the last step had is gone, and the first one in the box closes it.
  useLayoutEffect(() => { titleRef.current?.focus(); }, [title]);
  return (
    <dialog
      ref={dialogRef}
      className="share-dialog github-dialog"
      aria-labelledby="github-dialog-title"
      onCancel={(event) => { event.preventDefault(); onClose(); }}
      // A key pressed in the box never also closes the sidebar or the screen behind it.
      onKeyDown={(event) => event.stopPropagation()}
      data-sidebar-escape-scope
    >
      <button type="button" className="github-dialog-close" aria-label={t("githubFolder.close")} onClick={onClose}>
        <svg aria-hidden="true" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4"><path d="M3 3l10 10M13 3L3 13" /></svg>
      </button>
      {picture ? (
        <div className="github-dialog-pair" aria-hidden="true">
          <span className="github-dialog-tile">{picture}</span>
          <span className="github-dialog-dots" />
          <span className="github-dialog-tile"><GithubMark size={32} /></span>
        </div>
      ) : picture === undefined && <div className="github-dialog-pair"><GithubMark size={40} /></div>}
      <h2 id="github-dialog-title" ref={titleRef} tabIndex={-1}>{title}</h2>
      {repository && (
        <p className="github-dialog-repository">
          {lock && <LockSimple size={14} weight="fill" aria-hidden="true" />}
          <span>{repository}</span>
        </p>
      )}
      {line && <p className="github-dialog-line">{line}</p>}
      {children}
      <p className="github-dialog-wait" role="status">{status}</p>
    </dialog>
  );
}
