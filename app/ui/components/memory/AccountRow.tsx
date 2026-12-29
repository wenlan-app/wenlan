// SPDX-License-Identifier: AGPL-3.0-only
// The one row at the bottom of the sidebar (UX-SIGN-11). Signed out it says
// Sign in, with a gear for Settings; signed in it is the person's picture and
// name, and all of it opens Settings at their account. While nobody can sign
// in yet (UX-SIGN-17) it is Settings alone.
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { GearSix, User } from "@phosphor-icons/react";
import type { GithubSignIn } from "../../lib/tauri";
import type { SettingsSection } from "./settings/SettingsSidebar";
import { AccountPicture } from "./settings/sections/AccountPicture";
import { SignInDialog } from "./settings/sections/SignInDialog";
import { isKnown, nameOf, useCodeTypedLater, useGithubSignIn, useSignInOpen } from "./settings/sections/accountQueries";
import { GITHUB_SIGN_IN_KEY } from "./settings/sections/githubDialog";
import { UpdateMark, useUpdateLabel } from "./appUpdateMark";
import "./accountRow.css";

export function AccountRow({ compact, onOpenSettings }: {
  readonly compact: boolean;
  readonly onOpenSettings: (section: SettingsSection) => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const signIn = useGithubSignIn(60_000);
  const signInOpen = useSignInOpen();
  const [signingIn, setSigningIn] = useState(false);
  const update = useUpdateLabel();
  const button = compact ? "notes-rail-button" : "notes-primary-link";
  const said = (label: string) => update ? `${label}, ${update}` : label;
  const gear = (
    <span aria-hidden="true" className="notes-navigation-glyph identity-glyph">
      <GearSix data-navigation-icon="settings" />
      <UpdateMark />
    </span>
  );

  const closed = () => {
    setSigningIn(false);
    void queryClient.invalidateQueries({ queryKey: GITHUB_SIGN_IN_KEY });
    void queryClient.invalidateQueries({ queryKey: ["profile"] });
    if (queryClient.getQueryData<GithubSignIn>(GITHUB_SIGN_IN_KEY)?.state === "signed_in") onOpenSettings("account");
  };
  const who = signIn.data;
  useCodeTypedLater(who, signingIn);
  const known = isKnown(who);
  const name = nameOf(who);
  const canSignIn = who !== undefined && signInOpen;
  return (
    <div className={`account-row-pair${compact ? " account-row-pair--compact" : ""}`}>
      {known ? (
        <button
          aria-label={said(t("account.openNamed", { name }))}
          className={`${button} account-row-link`}
          onClick={() => onOpenSettings("account")}
          title={compact ? t("account.openNamed", { name }) : undefined}
          type="button"
        >
          <span aria-hidden="true" className="notes-navigation-glyph identity-glyph">
            <AccountPicture signIn={who} size={compact ? 28 : 22} />
            {/* Compact, the picture is all there is, so it carries the mark. */}
            {compact && <UpdateMark />}
          </span>
          {!compact && <span className="account-row-name">{name}</span>}
          {!compact && gear}
        </button>
      ) : (
        <>
          {/* Until it is known who is signed in, Settings alone, as ever. */}
          {canSignIn && (
            <button
              aria-label={t("account.signIn")}
              className={button}
              onClick={() => setSigningIn(true)}
              title={compact ? t("account.signIn") : undefined}
              type="button"
            >
              <span aria-hidden="true" className="notes-navigation-glyph"><User data-navigation-icon="account" /></span>
              {!compact && <span>{t("account.signIn")}</span>}
            </button>
          )}
          <button
            aria-label={said(t("identityCard.settings"))}
            className={canSignIn ? "notes-rail-button account-row-gear" : button}
            onClick={() => onOpenSettings("general")}
            title={canSignIn || compact ? t("identityCard.settings") : undefined}
            type="button"
          >
            {gear}
            {!canSignIn && !compact && <span>{t("identityCard.settings")}</span>}
          </button>
        </>
      )}
      {/* Up until its last step, also once the row has a name. */}
      {signingIn && <SignInDialog start="choose" onClose={closed} />}
    </div>
  );
}
