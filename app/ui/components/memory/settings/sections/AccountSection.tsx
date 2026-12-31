// SPDX-License-Identifier: AGPL-3.0-only
// Settings › Account: who is signed in, where the library is kept, and the
// computers that have it.
import { useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Check } from "@phosphor-icons/react";
import {
  daemonErrorMessage,
  deleteAccount,
  githubSignOut,
  listLinkedVaults,
  signInToAccount,
  stopSharingLibrary,
  syncFolderWithGithub,
  syncLibraryWithGithub,
  type GithubSignIn,
} from "../../../../lib/tauri";
import { ConfirmDialog } from "../../../ConfirmDialog";
import { LINKED_VAULTS_QUERY_KEY } from "../../sources/LinkedVaultAsk";
import { notRead, SHARES_KEY, useShares } from "../../sharing/sharing";
import { SettingsGroup } from "../SettingsView";
import { Button, SettingRow } from "../primitives";
import { AccountPicture } from "./AccountPicture";
import { Computers } from "./Computers";
import { GITHUB_SIGN_IN_KEY, unreachable } from "./githubDialog";
import GithubFolders from "./GithubFolders";
import { GithubMark } from "./GithubMark";
import { GithubRow, GithubState, why } from "./GithubRow";
import LibrarySyncSettings from "./LibrarySyncSettings";
import { SignInDialog, type SignInStart } from "./SignInDialog";
import { ACCOUNT_KEY, LIBRARY_ON_GITHUB_KEY, isKnown, nameOf, useAccount, useCodeTypedLater, useGithubSignIn, useLibraryOnGithub, useSignInOpen } from "./accountQueries";
import "../../sharing/sharing.css";
import "./account.css";

export default function AccountSection() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const signIn = useGithubSignIn();
  const signInOpen = useSignInOpen();
  const account = useAccount();
  const library = useLibraryOnGithub();
  const shares = useShares();
  const [box, setBox] = useState<SignInStart | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);

  const refresh = () => Promise.all([GITHUB_SIGN_IN_KEY, ACCOUNT_KEY, LIBRARY_ON_GITHUB_KEY, SHARES_KEY, LINKED_VAULTS_QUERY_KEY]
    .map((queryKey) => queryClient.invalidateQueries({ queryKey })));
  const act = async (action: () => Promise<unknown>) => {
    setFailed(null);
    try {
      await action();
    } catch (error) {
      setFailed(daemonErrorMessage(error) ?? t("githubFolder.failed"));
    }
    await refresh();
  };

  const who = signIn.data;
  const signedIn = who?.state === "signed_in";
  // Known, but GitHub no longer takes the sign-in.
  const again = isKnown(who) && !signedIn;
  // GitHub takes it and syncing goes on; only the account waits.
  const over = signedIn && account.data?.state === "sign_in_again";
  useCodeTypedLater(who, box !== null);
  const kept = library.data?.library;
  /** Why the last try ended without the library there. It was one try, so
   *  nothing "keeps" failing. */
  const ended = library.data?.problem ?? null;
  const starting = library.data?.starting === true && !kept;
  const paused = who !== undefined && !signedIn;

  /** Whether syncing waited for the sign-in when the box was opened. */
  const wasPaused = useRef(false);
  const open = (start: SignInStart) => {
    wasPaused.current = paused;
    setBox(start);
  };
  const closed = async () => {
    setBox(null);
    await refresh();
    if (!wasPaused.current || queryClient.getQueryData<GithubSignIn>(GITHUB_SIGN_IN_KEY)?.state !== "signed_in") return;
    // Signed in again: what waited for it goes on without another press.
    if (kept) await syncLibraryWithGithub().catch(() => null);
    const vaults = await listLinkedVaults().catch(() => null);
    for (const vault of vaults?.vaults ?? []) {
      if (vault.github) await syncFolderWithGithub(vault.path).catch(() => null);
    }
    await refresh();
  };

  const thisLibrary = shares.data?.find((share) => share.kind === "library");
  if (signInOpen === undefined) return null;
  // Nobody can sign in yet: only what keeps the library in a cloud folder.
  if (!signInOpen && !kept) {
    return (
      <>
        <LibrarySyncSettings />
        <Computers account={[]} onGithub={false} library={thisLibrary} />
      </>
    );
  }

  const problem = failed ?? (signIn.isError ? daemonErrorMessage(signIn.error) ?? t("account.unavailable") : null);

  return (
    <>
      <div className="account-head" hidden={signIn.isError && !who}>
        {(signedIn || again) && <AccountPicture signIn={who} size={56} />}
        <div className="account-head-copy">
          {who && (
            <>
              <h2>{signedIn || again ? nameOf(who) : t("account.signInTitle")}</h2>
              <p>
                {again ? t("account.signedOutThere")
                  : signedIn ? who.name ? who.login : null
                    : t(account.data?.state === "removed_elsewhere" ? "account.removedHere" : "account.promise")}
              </p>
            </>
          )}
        </div>
        {/* Two buttons and not one: the keyboard comes back to where the box was
            opened, and must not find Sign out there. */}
        {who && (signedIn ? (
          <Button key="out" variant="secondary" size="sm" onClick={() => void act(githubSignOut)}>{t("githubFolder.signOut")}</Button>
        ) : (
          <Button key="in" variant="primary" onClick={() => open(again ? "code" : "choose")}>{t(again ? "githubFolder.signInAgain" : "account.signIn")}</Button>
        ))}
      </div>
      {problem && <p className="account-failed" role="alert">{problem}</p>}
      {(signedIn || again) && (
        <SettingsGroup heading={t("account.signInWith")} className="mem-fade-up">
          <div className="settings-row account-row">
            <GithubMark size={20} />
            <div className="account-row-copy">
              <span>{t("githubFolder.account")}</span>
              {over && <p>{t("account.over")}</p>}
            </div>
            {over ? (
              <Button variant="secondary" size="sm" onClick={() => void act(signInToAccount)}>{t("githubFolder.signInAgain")}</Button>
            ) : signedIn && <Check size={18} role="img" aria-label={t("account.signedInWith")} />}
          </div>
        </SettingsGroup>
      )}
      {kept ? (
        <SettingsGroup heading={t("account.library")} className="mem-fade-up">
          <GithubRow
            title={kept.repository}
            description=""
            name={t("account.library")}
            library
            status={kept}
            notSynced={thisLibrary?.not_synced}
            paused={paused}
            connect={null}
            onAllow={() => open("allow")}
            sync={async (mayDelete) => {
              try {
                return (await syncLibraryWithGithub(mayDelete)).library;
              } finally {
                await refresh();
              }
            }}
            stop={() => stopSharingLibrary().finally(refresh)}
          />
        </SettingsGroup>
      ) : starting ? (
        <SettingsGroup heading={t("account.library")} className="mem-fade-up">
          <SettingRow
            title={library.data?.suggested ?? t("account.library")}
            description=""
            controlLayout="inline"
            control={(
              <div className="github-folder-control">
                <GithubState>{t(ended ? "githubFolder.later" : "githubFolder.syncing")}</GithubState>
                <Button variant="ghost" size="sm" onClick={() => void act(stopSharingLibrary)}>{t("githubFolder.stop")}</Button>
              </div>
            )}
          />
        </SettingsGroup>
      ) : (
        <LibrarySyncSettings
          heading={t("account.library")}
          orSignIn={paused}
          unread={notRead(library)}
          first={signedIn && library.data && !library.data.other_folder && (
            <SettingRow
              title={t("account.keepInGithub")}
              description={library.data.suggested ?? ""}
              controlLayout="inline"
              warning={ended && (ended.why !== "keeps_failing" ? why(ended, t, true)
                : t(unreachable(ended.said ?? "") ? "githubFolder.unreachable" : "githubFolder.failed"))}
              control={(
                <Button variant="secondary" size="sm" onClick={() => open("library")} aria-label={t("account.keepInGithub")}>
                  <GithubMark size={14} />
                  {t("githubFolder.connect")}
                </Button>
              )}
            />
          )}
        />
      )}
      <GithubFolders paused={paused} />
      <Computers account={account.data?.computers ?? []} onGithub={kept !== undefined} library={thisLibrary} />
      {account.data?.state === "signed_in" && (
        <button type="button" className="account-delete" onClick={() => setDeleting(true)}>{t("account.delete")}</button>
      )}
      {box && <SignInDialog start={box} onClose={() => void closed()} />}
      {deleting && (
        <ConfirmDialog
          message={t("account.deleteConfirm")}
          confirmLabel={t("account.deleteYes")}
          cancelLabel={t("sharing.cancel")}
          onAnswer={(yes) => {
            setDeleting(false);
            if (yes) void act(deleteAccount);
          }}
        />
      )}
    </>
  );
}
