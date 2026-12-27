// SPDX-License-Identifier: AGPL-3.0-only
// Settings › Account: who is signed in, where the library is kept, and the
// computers that have it.
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Check } from "@phosphor-icons/react";
import {
  daemonErrorMessage,
  deleteAccount,
  githubSignOut,
  listLinkedVaults,
  stopSharingLibrary,
  syncFolderWithGithub,
  syncLibraryWithGithub,
  type GithubSignIn,
} from "../../../../lib/tauri";
import { ConfirmDialog } from "../../../ConfirmDialog";
import ProfileAvatar from "../../ProfileAvatar";
import { LINKED_VAULTS_QUERY_KEY } from "../../sources/LinkedVaultAsk";
import { SHARES_KEY, useShares } from "../../sharing/sharing";
import { SettingsGroup } from "../SettingsView";
import { Button, SettingRow } from "../primitives";
import { Computers } from "./Computers";
import { GITHUB_SIGN_IN_KEY } from "./githubDialog";
import GithubFolders from "./GithubFolders";
import { GithubMark } from "./GithubMark";
import { GithubRow, GithubState } from "./GithubRow";
import LibrarySyncSettings from "./LibrarySyncSettings";
import { SignInDialog, type SignInStart } from "./SignInDialog";
import { ACCOUNT_KEY, LIBRARY_ON_GITHUB_KEY, nameOf, useAccount, useGithubSignIn, useLibraryOnGithub } from "./accountQueries";
import "../../sharing/sharing.css";
import "./account.css";

export function AccountPicture({ signIn, size }: { readonly signIn: GithubSignIn; readonly size: number }) {
  if (signIn.picture) return <img className="account-picture" src={signIn.picture} alt="" width={size} height={size} />;
  return <ProfileAvatar displayName={nameOf(signIn)} size={size} fontSize={Math.round(size * 0.4)} tone="muted" />;
}

export default function AccountSection() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const signIn = useGithubSignIn();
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
  const again = who?.state === "sign_in_again";
  const kept = library.data?.library;
  const starting = library.data?.starting === true && !kept;
  const paused = who !== undefined && !signedIn;

  const closed = async () => {
    const wasPaused = paused;
    setBox(null);
    await refresh();
    if (!wasPaused || queryClient.getQueryData<GithubSignIn>(GITHUB_SIGN_IN_KEY)?.state !== "signed_in") return;
    // Signed in again: what waited for it goes on without another press.
    if (kept) await syncLibraryWithGithub().catch(() => null);
    const vaults = await listLinkedVaults().catch(() => null);
    for (const vault of vaults?.vaults ?? []) {
      if (vault.github) await syncFolderWithGithub(vault.path).catch(() => null);
    }
    await refresh();
  };

  return (
    <>
      <div className="account-head">
        {(signedIn || again) && <AccountPicture signIn={who} size={56} />}
        <div className="account-head-copy">
          <h2>{signedIn || again ? nameOf(who) : t("account.signInTitle")}</h2>
          <p>
            {again ? t("account.signedOutThere")
              : signedIn ? who.name ? who.login : null
                : t(account.data?.state === "removed_elsewhere" ? "account.removedHere" : "account.promise")}
          </p>
        </div>
        {who && (signedIn ? (
          <Button variant="secondary" size="sm" onClick={() => void act(githubSignOut)}>{t("githubFolder.signOut")}</Button>
        ) : (
          <Button variant="primary" onClick={() => setBox(again ? "code" : "choose")}>{t(again ? "githubFolder.signInAgain" : "account.signIn")}</Button>
        ))}
      </div>
      {(failed ?? (signIn.isError ? t("account.unavailable") : null)) && (
        <p className="account-failed" role="alert">{failed ?? t("account.unavailable")}</p>
      )}
      {(signedIn || again) && (
        <SettingsGroup heading={t("account.signInWith")} className="mem-fade-up">
          <div className="settings-row account-row">
            <GithubMark size={20} />
            <div className="account-row-copy"><span>{t("githubFolder.account")}</span></div>
            {signedIn && <Check size={18} role="img" aria-label={t("account.signedInWith")} />}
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
            paused={paused}
            connect={null}
            onAllow={() => setBox("allow")}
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
                <GithubState>{t("githubFolder.syncing")}</GithubState>
                <Button variant="ghost" size="sm" onClick={() => void act(stopSharingLibrary)}>{t("githubFolder.stop")}</Button>
              </div>
            )}
          />
        </SettingsGroup>
      ) : (
        <LibrarySyncSettings
          heading={t("account.library")}
          first={signedIn && library.data && !library.data.other_folder && (
            <SettingRow
              title={t("account.keepInGithub")}
              description={library.data.suggested ?? ""}
              controlLayout="inline"
              control={(
                <Button variant="secondary" size="sm" onClick={() => setBox("library")} aria-label={t("account.keepInGithub")}>
                  <GithubMark size={14} />
                  {t("githubFolder.connect")}
                </Button>
              )}
            />
          )}
        />
      )}
      <GithubFolders paused={paused} />
      <Computers account={account.data?.computers ?? []} library={shares.data?.find((share) => share.kind === "library")} />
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
