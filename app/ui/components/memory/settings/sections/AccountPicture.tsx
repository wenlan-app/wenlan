// SPDX-License-Identifier: AGPL-3.0-only
import type { GithubSignIn } from "../../../../lib/tauri";
import ProfileAvatar from "../../ProfileAvatar";
import { nameOf } from "./accountQueries";
import "./account.css";

/** The person's picture, or the first letters of their name. */
export function AccountPicture({ signIn, size }: { readonly signIn: GithubSignIn; readonly size: number }) {
  if (signIn.picture) return <img className="account-picture" src={signIn.picture} alt="" width={size} height={size} />;
  return <ProfileAvatar displayName={nameOf(signIn)} size={size} fontSize={Math.round(size * 0.4)} tone="muted" />;
}
