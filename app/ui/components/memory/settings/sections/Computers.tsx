// SPDX-License-Identifier: AGPL-3.0-only
// Settings › Account: the person's computers. One organizes the pages, and
// any other can be signed out from here.
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Laptop } from "@phosphor-icons/react";
import {
  daemonErrorMessage,
  removeAccountComputer,
  setLibraryMainDevice,
  type AccountComputer,
  type SharedStatus,
} from "../../../../lib/tauri";
import { ConfirmDialog } from "../../../ConfirmDialog";
import { SHARES_KEY } from "../../sharing/sharing";
import { SettingsGroup } from "../SettingsView";
import { Button, Select } from "../primitives";
import { ACCOUNT_KEY } from "./accountQueries";
import "./account.css";

interface Computer {
  readonly id: string;
  readonly name: string;
  readonly here: boolean;
  /** Signed in to the account, so it can be signed out from here. */
  readonly signedIn: boolean;
}

/** The account and the library's folder know a computer by the same id. The
 *  folder never forgets one, so once a computer needs the account to sync, the
 *  account alone says which there are. */
export function computersOf(account: readonly AccountComputer[], library: SharedStatus | undefined, onGithub: boolean): Computer[] {
  const accountKnowsAll = onGithub && account.length > 0;
  const signedIn = account.map(({ id, name, here }) => ({ id, name, here, signedIn: true }));
  const others = (library?.devices ?? [])
    .filter((device) => !account.some((computer) => computer.id === device.id))
    // One that is gone and still organizes the pages: the person picks another.
    .filter((device) => !accountKnowsAll || device.id === library?.main_device)
    .map(({ id, name }) => ({ id, name, here: id === library?.this_device, signedIn: false }));
  return [...signedIn, ...others].sort((a, b) => Number(b.here) - Number(a.here));
}

export function Computers({ account, onGithub, library }: {
  readonly account: readonly AccountComputer[];
  /** The library is kept there. */
  readonly onGithub: boolean;
  readonly library: SharedStatus | undefined;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [removing, setRemoving] = useState<Computer | null>(null);
  const [choosing, setChoosing] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const computers = computersOf(account, library, onGithub);
  if (computers.length === 0) return null;
  const devices = (library?.devices ?? []).filter((device) => computers.some((computer) => computer.id === device.id));

  const act = async (action: () => Promise<unknown>) => {
    setFailed(null);
    try {
      await action();
    } catch (error) {
      setFailed(daemonErrorMessage(error) ?? t("githubFolder.failed"));
    }
    await queryClient.invalidateQueries({ queryKey: ACCOUNT_KEY });
    await queryClient.invalidateQueries({ queryKey: SHARES_KEY });
  };
  const choose = (id: string) => {
    setChoosing(false);
    if (id !== library?.main_device) void act(() => setLibraryMainDevice(id));
  };
  return (
    <SettingsGroup heading={t("account.computers")} className="mem-fade-up">
      {computers.map((computer) => (
        <div className="settings-row account-row" key={computer.id}>
          <Laptop size={20} aria-hidden="true" />
          <div className="account-row-copy">
            <span>{computer.name}</span>
            {computer.id === library?.main_device && (
              <p>
                {t("account.organizes")}
                {devices.length > 1 && !choosing && (
                  <button type="button" className="share-link" aria-label={t("librarySync.changeMain")} onClick={() => setChoosing(true)}>{t("librarySync.change")}</button>
                )}
              </p>
            )}
          </div>
          {computer.id === library?.main_device && choosing ? (
            <Select size="sm" autoFocus aria-label={t("librarySync.chooseMain")} value={computer.id} onChange={(event) => choose(event.currentTarget.value)} onBlur={() => setChoosing(false)}>
              {devices.map((device) => <option key={device.id} value={device.id}>{device.name}</option>)}
            </Select>
          ) : computer.here ? <span className="account-row-note">{t("account.thisComputer")}</span>
            : computer.signedIn && (
              <Button variant="secondary" size="sm" aria-label={t("account.removeName", { name: computer.name })} onClick={() => setRemoving(computer)}>
                {t("account.remove")}
              </Button>
            )}
        </div>
      ))}
      {failed && <p className="account-failed" role="alert">{failed}</p>}
      {removing && (
        <ConfirmDialog
          message={t("account.removeConfirm", { name: removing.name })}
          confirmLabel={t("account.remove")}
          cancelLabel={t("sharing.cancel")}
          onAnswer={(yes) => {
            setRemoving(null);
            if (yes) void act(() => removeAccountComputer(removing.id));
          }}
        />
      )}
    </SettingsGroup>
  );
}
