// SPDX-License-Identifier: AGPL-3.0-only
// Who is signed in on this computer, what the account knows, and where the
// library is kept: read by Settings › Account and the sign-in box.
import { useQuery } from "@tanstack/react-query";
import { githubSignIn, libraryOnGithub, wenlanAccount, type GithubSignIn } from "../../../../lib/tauri";
import { GITHUB_SIGN_IN_KEY } from "./githubDialog";

export const ACCOUNT_KEY = ["account"] as const;
export const LIBRARY_ON_GITHUB_KEY = ["library-on-github"] as const;

export function useGithubSignIn(refetchInterval = 10_000) {
  return useQuery({ queryKey: GITHUB_SIGN_IN_KEY, queryFn: githubSignIn, retry: false, refetchInterval });
}

export function useAccount(refetchInterval = 10_000) {
  return useQuery({ queryKey: ACCOUNT_KEY, queryFn: wenlanAccount, retry: false, refetchInterval });
}

export function useLibraryOnGithub(refetchInterval = 10_000) {
  return useQuery({ queryKey: LIBRARY_ON_GITHUB_KEY, queryFn: libraryOnGithub, retry: false, refetchInterval });
}

/** What to call the person: their name, or the one they sign in with. */
export function nameOf(signIn: GithubSignIn | undefined): string {
  return signIn?.name ?? signIn?.login ?? "";
}
