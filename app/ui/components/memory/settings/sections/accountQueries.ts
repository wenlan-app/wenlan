// SPDX-License-Identifier: AGPL-3.0-only
// Who is signed in on this computer, what the account knows, and where the
// library is kept: read by Settings › Account and the sign-in box.
import { useEffect } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { githubSignIn, githubSignInCheck, libraryOnGithub, wenlanAccount, type GithubSignIn } from "../../../../lib/tauri";
import { notRead } from "../../sharing/sharing";
import { GITHUB_SIGN_IN_KEY } from "./githubDialog";

export const ACCOUNT_KEY = ["account"] as const;
export const LIBRARY_ON_GITHUB_KEY = ["library-on-github"] as const;

/** All three ask Wenlan on this computer, which answers without a network. */
const HERE = { retry: false, networkMode: "always" } as const;

export function useGithubSignIn(refetchInterval = 10_000) {
  return useQuery({ queryKey: GITHUB_SIGN_IN_KEY, queryFn: githubSignIn, ...HERE, refetchInterval });
}

export function useAccount(refetchInterval = 10_000, enabled = true) {
  return useQuery({ queryKey: ACCOUNT_KEY, queryFn: wenlanAccount, ...HERE, refetchInterval, enabled });
}

export function useLibraryOnGithub(refetchInterval = 10_000) {
  return useQuery({ queryKey: LIBRARY_ON_GITHUB_KEY, queryFn: libraryOnGithub, ...HERE, refetchInterval });
}

/** Whether Wenlan knows who this is: signed in, or asked to sign in again,
 *  also while the code for that waits to be typed. */
export function isKnown(signIn: GithubSignIn | undefined): signIn is GithubSignIn {
  return signIn?.login !== undefined && signIn.state !== "signed_out";
}

/** Whether a person can sign in to Wenlan (UX-SIGN-17). Not before the
 *  account's service is live, unless someone is signed in here already.
 *  `undefined` until Wenlan has answered. */
export function useSignInOpen(): boolean | undefined {
  const signIn = useGithubSignIn(60_000);
  const known = isKnown(signIn.data);
  // Asking makes Wenlan look at its service soon, so not while signed in.
  const account = useAccount(60_000, !known);
  if (known) return true;
  // One that failed is asked again and again, and is no reason to show nothing.
  if (notRead(signIn) === "loading" || notRead(account) === "loading") return undefined;
  // Neither says that nobody can sign in.
  if (notRead(signIn) && notRead(account)) return undefined;
  return account.data !== undefined && account.data.state !== "off";
}

/** What Settings calls the section that keeps the library the same. */
export function useSyncSectionName(): string {
  const { t } = useTranslation();
  return t(useSignInOpen() ? "settings.groups.account.label" : "settings.groups.sync.label");
}

/** A code can be typed on GitHub after its box was closed: notice it. */
export function useCodeTypedLater(signIn: GithubSignIn | undefined, boxOpen: boolean) {
  const queryClient = useQueryClient();
  const waiting = signIn?.state === "waiting" && !signIn.problem && !boxOpen;
  const every = Math.max(signIn?.check_every ?? 5, 1) * 1000;
  useEffect(() => {
    if (!waiting) return;
    const timer = window.setInterval(() => {
      githubSignInCheck().then((now) => {
        queryClient.setQueryData(GITHUB_SIGN_IN_KEY, now);
        if (now.state !== "signed_in") return;
        void queryClient.invalidateQueries({ queryKey: ACCOUNT_KEY });
        void queryClient.invalidateQueries({ queryKey: LIBRARY_ON_GITHUB_KEY });
      }).catch(() => undefined);
    }, every);
    return () => window.clearInterval(timer);
  }, [every, queryClient, waiting]);
}

/** What to call the person: their name, or the one they sign in with. */
export function nameOf(signIn: GithubSignIn | undefined): string {
  return signIn?.name ?? signIn?.login ?? "";
}
