// SPDX-License-Identifier: AGPL-3.0-only
// "Sign in to Wenlan": choose how, type the short code once, and keep the
// library in a private repository of one's own. On the second computer the
// library is there already, and one button brings it here.
import { useCallback, useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Books, Laptop } from "@phosphor-icons/react";
import { keepLibraryOnGithub, libraryOnGithub, type TwoLibraries } from "../../../../lib/tauri";
import { SHARES_KEY } from "../../sharing/sharing";
import {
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
import { GithubMark } from "./GithubMark";
import { why } from "./GithubRow";
import { LibrariesHold } from "./TwoLibraries";
import { ACCOUNT_KEY, LIBRARY_ON_GITHUB_KEY, nameOf, useAccount, useGithubSignIn, useLibraryOnGithub } from "./accountQueries";

/** How long the library step waits for the account to say whether another
 *  computer has the library. */
const ACCOUNT_ANSWERS_IN_MS = 6_000;

export type SignInStart = "choose" | "code" | "library" | "allow";

export interface SignInDialogProps {
  readonly start: SignInStart;
  readonly onClose: () => void;
}

export function SignInDialog({ start, onClose }: SignInDialogProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const live = useLive();
  const page = useGithubPage();
  const { forget } = page;
  const [step, setStep] = useState<SignInStart | "make" | "together">(start);
  /** The library here and the one there, while the person is asked. */
  const [two, setTwo] = useState<TwoLibraries | null>(null);
  const [pending, setPending] = useState(false);
  /** The library is on its way, which can take minutes. */
  const [syncing, setSyncing] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const signIn = useGithubSignIn();
  // Signing in to the account follows a moment later, and says then whether
  // another computer has the library already.
  const account = useAccount(step === "library" ? 2_000 : undefined);
  const library = useLibraryOnGithub(step === "library" ? 2_000 : undefined);
  const kept = library.data?.library?.repository;
  const repository = kept ?? library.data?.suggested;
  /** The repository is there: this computer or another one uses it. */
  const waiting = kept !== undefined || account.data?.library !== undefined;
  // The account can take a moment to say that, and no answer ends the wait.
  const [patient, setPatient] = useState(true);
  useEffect(() => {
    if (step !== "library") return;
    const timer = window.setTimeout(() => setPatient(false), ACCOUNT_ANSWERS_IN_MS);
    return () => window.clearTimeout(timer);
  }, [step]);
  const asking = patient && (account.isPending || account.data?.state === "signed_out" || account.data?.state === "removed_elsewhere");
  const close = useRef(onClose);
  close.current = onClose;

  const signedIn = useCallback(async () => {
    setPending(true);
    try {
      // Kept through another folder, here already, or on its way back to
      // where it was before signing out: nothing left to ask.
      const now = await libraryOnGithub();
      if (!live.current) return;
      queryClient.setQueryData(LIBRARY_ON_GITHUB_KEY, now);
      if (now.library || now.other_folder || now.starting) close.current();
      else setStep("library");
    } catch {
      // Signed in all the same; Settings says how the library stands.
      if (live.current) close.current();
    }
    if (live.current) setPending(false);
  }, [live, queryClient]);
  const code = useGithubCode({ active: step === "code", page, onSignedIn: () => void signedIn() });
  const { start: newCode } = code;
  const begin = useCallback(() => void newCode().then((typed) => { if (typed) setStep("code"); }), [newCode]);
  const begun = useRef(false);
  useEffect(() => {
    if (start !== "code" || begun.current) return;
    begun.current = true;
    begin();
  }, [begin, start]);

  const connect = useCallback(async (together: string | null = null) => {
    if (!repository) return;
    setPending(true);
    const transfers = window.setTimeout(() => { if (live.current) setSyncing(true); }, TRANSFERS_AFTER_MS);
    try {
      const answer = await keepLibraryOnGithub(repository, together);
      queryClient.setQueryData(LIBRARY_ON_GITHUB_KEY, answer);
      await queryClient.invalidateQueries({ queryKey: SHARES_KEY });
      await queryClient.invalidateQueries({ queryKey: ACCOUNT_KEY });
      if (!live.current) return;
      setFailed(null);
      if (!answer.problem) close.current();
      // GitHub ended the sign-in, and this was the first use to notice.
      else if (answer.problem.why === "sign_in_again") begin();
      else if (answer.problem.library && answer.problem.here && answer.problem.there) {
        setTwo({ library: answer.problem.library, here: answer.problem.here, there: answer.problem.there });
        setStep("together");
      }
      else if (answer.problem.why !== "not_allowed") {
        setFailed(why(answer.problem, t, true));
        setStep((now) => now === "together" ? now : "library");
      }
      // GitHub says the same of a repository that is not there. One the
      // account knows is there.
      else setStep((now) => now === "library" && !waiting ? "make" : "allow");
    } catch (error) {
      // The first time can take longer than anyone waits for one answer; it
      // goes on, and Settings says how it stands.
      const now = await libraryOnGithub().catch(() => null);
      if (now) queryClient.setQueryData(LIBRARY_ON_GITHUB_KEY, now);
      if (live.current && (now?.starting || now?.library)) close.current();
      else if (live.current) setFailed(words(error, t));
    }
    window.clearTimeout(transfers);
    if (!live.current) return;
    setPending(false);
    setSyncing(false);
  }, [begin, live, queryClient, repository, t, waiting]);

  // Whether the repository was picked on GitHub yet.
  const picking = step === "allow" && page.opened && !pending;
  useEffect(() => {
    if (!picking) return;
    const timer = window.setTimeout(() => void connect(), LOOK_EVERY_MS);
    return () => window.clearTimeout(timer);
  }, [connect, picking]);
  useEffect(() => { forget(); }, [forget, step]);

  const openMake = () => { if (library.data) page.show(library.data.create); };
  /** GitHub's page opened, so the repository can be made by now. */
  const made = page.opened && page.blocked === null;
  const goTo = (next: "make" | "allow") => { setFailed(null); setStep(next); };
  const steps: Record<typeof step, () => GithubStep> = {
    choose: () => ({
      title: t("account.signInTitle"),
      picture: null,
      line: t("account.promise"),
      status: code.failed,
      children: (
        <button type="button" className="sign-in-way" disabled={pending || code.pending} onClick={begin}>
          <GithubMark size={18} />
          {t("account.withGithub")}
        </button>
      ),
    }),
    code: () => codeStep(code, page, t),
    library: () => ({
      title: waiting ? t("account.welcomeBack", { name: nameOf(signIn.data) }) : t("account.libraryTitle"),
      picture: waiting ? <Laptop size={32} weight="light" /> : <Books size={32} weight="light" />,
      repository,
      lock: true,
      line: t(waiting ? "account.isWaiting" : "account.sends"),
      status: failed ?? code.failed ?? (syncing ? t("account.canClose") : null),
      children: (
        <button type="button" className="share-primary" disabled={pending || code.pending || asking || !repository} onClick={() => { setFailed(null); void connect(); }}>
          {t(pending ? "githubFolder.syncing" : waiting ? "account.bringHere" : "githubFolder.continue")}
        </button>
      ),
    }),
    together: () => ({
      title: t("twoLibraries.title"),
      picture: <Laptop size={32} weight="light" />,
      repository,
      lock: true,
      line: t("twoLibraries.line"),
      status: failed ?? (syncing ? t("account.canClose") : null),
      children: (
        <>
          {two && <LibrariesHold two={two} place={t("githubFolder.account")} />}
          <button type="button" className="share-primary" disabled={pending} onClick={() => { setFailed(null); void connect(two?.library); }}>
            {t(pending ? "githubFolder.syncing" : "twoLibraries.yes")}
          </button>
          <button type="button" className="share-link sign-in-other" disabled={pending} onClick={onClose}>{t("twoLibraries.no")}</button>
        </>
      ),
    }),
    make: () => ({
      title: t("account.makeTitle"),
      repository,
      lock: true,
      line: t("account.makeHint"),
      status: page.blocked ? pageLine(page, t) : null,
      children: (
        <>
          <button
            type="button"
            className="share-primary"
            onClick={() => made ? goTo("allow") : openMake()}
          >
            {t(made ? "account.madeIt" : "githubFolder.openGithub")}
          </button>
          <button type="button" className="share-link sign-in-other" onClick={() => made ? openMake() : goTo("allow")}>
            {t(made ? "account.openAgain" : "account.haveIt")}
          </button>
        </>
      ),
    }),
    allow: () => ({
      title: t("githubFolder.allowTitle"),
      repository,
      lock: true,
      line: t("githubFolder.allowHint"),
      status: failed ?? code.failed ?? (syncing ? t("account.canClose") : pageLine(page, t)),
      children: (
        <>
          <button
            type="button"
            className="share-primary"
            onClick={() => { setFailed(null); if (library.data) page.show(library.data.allow); }}
          >
            {t("githubFolder.openGithub")}
          </button>
          {!waiting && (
            <button type="button" className="share-link sign-in-other" onClick={() => goTo("make")}>{t("account.makeFirst")}</button>
          )}
        </>
      ),
    }),
  };
  return <GithubDialog step={steps[step]()} onClose={onClose} />;
}
