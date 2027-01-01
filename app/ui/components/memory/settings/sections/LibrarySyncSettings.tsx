// SPDX-License-Identifier: AGPL-3.0-only
// Settings › Account › Your library: keep the whole library the same on this
// person's other computers through a cloud folder.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import {
  listShares,
  lookInSharedFolder,
  revealSharedFolder,
  shareLibrary,
  stopSharingLibrary,
  suggestLibraryFolder,
  type SharedFolder,
  type SharedStatus,
} from "../../../../lib/tauri";
import { ConfirmDialog } from "../../../ConfirmDialog";
import { relativeMs } from "../../page/format";
import { FolderIcon } from "../../sharing/ShareDialog";
import { SHARES_KEY, cloudName, notRead, shareFailure, shortFolder, useShares } from "../../sharing/sharing";
import { SettingsGroup } from "../SettingsView";
import { Button, SettingRow } from "../primitives";
import { pickFolder } from "../../../../lib/pickFolder";
import { useSyncSectionName } from "./accountQueries";
import { NotSyncedLines } from "./NotSynced";
import { LibrariesHold } from "./TwoLibraries";
import { isWebBuild } from "../../../../web/runtime";
import "../../sharing/sharing.css";
import "./librarySync.css";

/** Google Drive for desktop, for a computer that has no Google Drive yet. */
const GOOGLE_DRIVE_DOWNLOAD = "https://www.google.com/drive/download/";

/** Files of a library are there and its list is not. */
const stillArriving = (error: unknown) => String(error).includes("still arriving");

function failureText(t: TFunction, error: unknown): string {
  if (stillArriving(error)) return t("twoLibraries.wait");
  return shareFailure(t, error, (message) => t("librarySync.failed", { message }));
}

function libraryShare(shares: readonly SharedStatus[] | undefined): SharedStatus | undefined {
  return shares?.find((share) => share.kind === "library");
}

/** The line under the row's title once syncing is on. */
function syncLine(share: SharedStatus, t: TFunction, locale: string): string {
  const cloudLabel = cloudName(share.folder, t) ?? shortFolder(share.folder, t);
  if (share.progress && share.progress.total > 0) {
    return `${cloudLabel} · ${t("librarySync.progress", { done: share.progress.done, total: share.progress.total })}`;
  }
  const last = share.last;
  if (!last) return t("sharing.syncing");
  if (last.paused) return t(last.paused.includes("another library") ? "githubFolder.why.two_libraries" : "sharing.paused");
  if (last.counts.skipped > 0) return t("sharing.waiting", { count: last.counts.skipped });
  if (last.counts.waiting) return `${cloudLabel} · ${t("sharing.syncing")}`;
  const when = relativeMs(Date.parse(last.at), locale);
  return `${cloudLabel} · ${t("librarySync.synced", { when })}`;
}

export default function LibrarySyncSettings({ heading, first, orSignIn = false, unread }: {
  readonly heading?: string;
  /** Another place to keep the library, offered before this one. */
  readonly first?: ReactNode;
  /** Signing in, just above, is the other way to have the library everywhere. */
  readonly orSignIn?: boolean;
  /** Set while it is not known whether the library is on GitHub. */
  readonly unread?: "loading" | "unavailable";
}) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const queryClient = useQueryClient();
  const shares = useShares();
  // Not read is not the same as off: nothing is offered and nothing is said
  // to be syncing until it is known. An older "off" does not count once reads
  // fail: it may have been turned on in another window since.
  const unknown = unread ?? notRead(shares) ?? (shares.isError && !libraryShare(shares.data) ? "unavailable" : undefined);
  const share = unknown ? undefined : libraryShare(shares.data);
  const or = !share && !unknown && (Boolean(first) || orSignIn);
  const [dialog, setDialog] = useState(false);
  const [confirmingStop, setConfirmingStop] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = () => queryClient.invalidateQueries({ queryKey: SHARES_KEY });
  const stop = async (confirmed: boolean) => {
    setConfirmingStop(false);
    if (!confirmed) return;
    try {
      await stopSharingLibrary();
      await refresh();
    } catch (caught) {
      setError(failureText(t, caught));
    }
  };

  const last = share?.last;
  const problem = error ?? (last?.error ? failureText(t, last.error) : null);
  const warning = last?.held_back ? t("librarySync.heldBack") : null;
  // A browser cannot show the folder in Finder or Explorer; the owner's web
  // build still starts and moves syncing, choosing the folder by its path.
  const web = isWebBuild();
  return (
    <SettingsGroup heading={heading} className="mem-fade-up" style={{ animationDelay: "0ms" }}>
      {!share && !unknown && first}
      <SettingRow
        title={t(or ? "librarySync.titleOr" : "librarySync.title")}
        description={unknown === "unavailable" ? t("librarySync.unread") : share ? syncLine(share, t, locale) : t(or ? "librarySync.hintOr" : "librarySync.hint")}
        enabled={Boolean(share)}
        valueUnknown={unknown !== undefined}
        unknownState={unknown}
        onToggle={() => {
          if (share) setConfirmingStop(true);
          else setDialog(true);
        }}
        statusLine={share?.not_synced?.length ? <NotSyncedLines items={share.not_synced} /> : undefined}
        warning={warning}
        error={problem}
      />
      {share && <NextSteps share={share} t={t} />}
      {share && (
        <SettingRow
          title={t("librarySync.folder")}
          description={shortFolder(share.folder, t)}
          controlLayout="inline"
          control={(
            <div className="library-sync-buttons">
              {!web && (
                <Button variant="secondary" size="sm" onClick={() => void revealSharedFolder(share.folder).catch(() => undefined)}>
                  {t("librarySync.open")}
                </Button>
              )}
              <Button variant="secondary" size="sm" onClick={() => setDialog(true)}>
                {t("librarySync.change")}
              </Button>
            </div>
          )}
        />
      )}
      {dialog && <LibrarySyncDialog onClose={() => setDialog(false)} />}
      {confirmingStop && (
        <ConfirmDialog
          message={t("librarySync.stopConfirm")}
          confirmLabel={t("librarySync.stop")}
          cancelLabel={t("sharing.cancel")}
          onAnswer={(confirmed) => void stop(confirmed)}
        />
      )}
    </SettingsGroup>
  );
}

const NEXT_DONE_KEY = "wenlan-sync-next-done";

/** Closed for this folder: syncing to another folder later lists the steps
 *  again. */
function readNextDone(folder: string): boolean {
  try {
    return localStorage.getItem(NEXT_DONE_KEY) === folder;
  } catch {
    return false;
  }
}

/** What is left to do once syncing is on: the other computer (ticked by
 *  itself once it joins) and the phone's AI (Wenlan cannot see that one, so
 *  the person closes the row). */
function NextSteps({ share, t }: { readonly share: SharedStatus; readonly t: TFunction }) {
  const [doneFor, setDoneFor] = useState<string | null>(null);
  const section = useSyncSectionName();
  const done = doneFor === share.folder || readNextDone(share.folder);
  const [howTo, setHowTo] = useState(false);
  if (done) return null;
  const other = (share.devices ?? []).find((device) => device.id !== share.this_device);
  const phoneOk = cloudName(share.folder, t) === "Google Drive";
  const folderName = share.folder.split(/[\\/]+/).filter(Boolean).pop() ?? share.folder;
  const close = () => {
    try {
      localStorage.setItem(NEXT_DONE_KEY, share.folder);
    } catch {
      // Shown again next time; nothing is lost.
    }
    setDoneFor(share.folder);
  };
  return (
    <div className="settings-row px-5 py-4">
      <div className="library-sync-next">
        <div className="library-sync-next-copy">
          <div className="library-sync-next-title">{t("librarySync.next")}</div>
          <ul className="library-sync-steps">
            <li>
              <span className="library-sync-dot" data-done={Boolean(other)} aria-hidden="true" />
              <span className="library-sync-who">{t("librarySync.nextOther")}</span>
              <span>{other ? t("librarySync.nextOtherDone", { name: other.name }) : t("librarySync.nextOtherTodo", { section })}</span>
            </li>
            <li>
              <span className="library-sync-dot" aria-hidden="true" />
              <span className="library-sync-who">{t("librarySync.nextPhone")}</span>
              {phoneOk ? (
                <span>
                  {t("librarySync.nextPhoneTodo")}
                  {" · "}
                  <button type="button" className="share-link" onClick={() => setHowTo(true)}>{t("librarySync.howTo")}</button>
                </span>
              ) : (
                <span>{t("librarySync.phoneAiNeedsDrive")}</span>
              )}
            </li>
          </ul>
        </div>
        <Button variant="secondary" size="sm" onClick={close}>{t("librarySync.nextDone")}</Button>
      </div>
      {howTo && <PhoneHowTo folder={folderName} t={t} onClose={() => setHowTo(false)} />}
    </div>
  );
}

function PhoneHowTo({ folder, t, onClose }: { readonly folder: string; readonly t: TFunction; readonly onClose: () => void }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = dialogRef.current;
    if (dialog && !dialog.open) dialog.showModal();
    return () => dialog?.close();
  }, []);
  return (
    <dialog
      ref={dialogRef}
      className="share-dialog"
      aria-labelledby="library-sync-phone-title"
      onCancel={(event) => { event.preventDefault(); onClose(); }}
    >
      <form method="dialog" onSubmit={(event) => { event.preventDefault(); onClose(); }}>
        <h2 id="library-sync-phone-title">{t("librarySync.phoneTitle")}</h2>
        <ol className="library-sync-howto">
          <li>{t("librarySync.phoneStep1")}</li>
          <li>{t("librarySync.phoneStep2", { folder })}</li>
        </ol>
        <p className="share-hint">{t("librarySync.phoneInbox")}</p>
        <div className="share-actions">
          <button type="submit" className="share-primary">{t("librarySync.gotIt")}</button>
        </div>
      </form>
    </dialog>
  );
}

/** Turn syncing on (or move it to another folder): choose the folder, then
 *  start, or merge when the folder already holds this person's library. */
export function LibrarySyncDialog({ onClose }: { readonly onClose: () => void }) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [folder, setFolder] = useState<string | null>(null);
  const [found, setFound] = useState<SharedFolder | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Where the folder came from: found by itself in this computer's cloud
  // drive, or none found (then the person is told how to get Google Drive).
  const [picked, setPicked] = useState<"google_drive" | "icloud" | "none" | null>(null);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  useEffect(() => {
    const dialog = dialogRef.current;
    if (dialog && !dialog.open) dialog.showModal();
    return () => dialog?.close();
  }, []);

  // The folder whose contents were looked at, so Start waits until it is
  // known whether the other computer's library is there (then it merges).
  // Only the latest look counts: one for a folder chosen since is dropped.
  const [lookedAt, setLookedAt] = useState<string | null>(null);
  const looks = useRef(0);
  const lookIn = async (chosen: string) => {
    const look = ++looks.current;
    setFolder(chosen);
    setFound(null);
    setLookedAt(null);
    setError(null);
    let there: SharedFolder | null = null;
    let wait = false;
    try {
      there = await lookInSharedFolder(chosen);
    } catch (caught) {
      // A folder that cannot be read is reported when syncing starts.
      wait = stillArriving(caught);
    }
    if (look !== looks.current) return;
    if (wait) setError(t("twoLibraries.wait"));
    setFound(there);
    setLookedAt(chosen);
  };
  const chosenByHand = useRef(false);
  useEffect(() => {
    // A browser cannot look for this computer's cloud drive; the folder hint
    // shows instead of a "no Google Drive" that may not be true.
    if (isWebBuild()) return;
    let live = true;
    suggestLibraryFolder()
      .then(async (suggested) => {
        if (!live || chosenByHand.current) return;
        if (!suggested.folder || !suggested.cloud) {
          setPicked("none");
          return;
        }
        setPicked(suggested.cloud);
        await lookIn(suggested.folder);
      })
      .catch(() => {
        if (live && !chosenByHand.current) setPicked("none");
      });
    return () => {
      live = false;
    };
  }, []);
  // A first sync of a big library takes a while: show how far it is.
  useEffect(() => {
    if (!pending) {
      setProgress(null);
      return;
    }
    const timer = window.setInterval(() => {
      listShares()
        .then((shares) => setProgress(libraryShare(shares)?.progress ?? null))
        .catch(() => undefined);
    }, 1000);
    return () => window.clearInterval(timer);
  }, [pending]);

  const choose = async () => {
    const chosen = await pickFolder();
    if (chosen === null) return;
    chosenByHand.current = true;
    setPicked(null);
    await lookIn(chosen);
  };
  const merging = found?.kind === "library";
  /** The two never met: the person sees what each holds. */
  const two = found?.two_libraries;
  // A Space or a page share keeps its folder to itself.
  const taken = found !== null && !merging;
  const start = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!folder || taken || pending || lookedAt !== folder) return;
    setPending(true);
    setError(null);
    try {
      // One person, one member: the other computer's member is this one's.
      await shareLibrary(folder, merging ? found.members[0]?.id : null, two?.library ?? null);
      await queryClient.invalidateQueries({ queryKey: SHARES_KEY });
      onClose();
    } catch (caught) {
      // Another library can have taken its place since: the person sees that
      // one before they answer again.
      if (merging || String(caught).includes("another library")) await lookIn(folder);
      setError(failureText(t, caught));
    } finally {
      setPending(false);
    }
  };
  const outsideCloud = folder !== null && cloudName(folder, t) === null;
  // Phone AI tools reach the folder through a Google Drive connector only.
  const phoneNeedsDrive = folder !== null && !outsideCloud && cloudName(folder, t) !== "Google Drive";
  return (
    <dialog
      ref={dialogRef}
      className="share-dialog"
      aria-labelledby="library-sync-title"
      onCancel={(event) => { event.preventDefault(); if (!pending) onClose(); }}
    >
      <form onSubmit={start}>
        {merging ? (
          <>
            <h2 id="library-sync-title">{t(two ? "twoLibraries.title" : "librarySync.mergeTitle")}</h2>
            <p className="library-sync-text">{t(two ? "twoLibraries.line" : "librarySync.mergeText")}</p>
            {folder && (two
              ? <LibrariesHold two={two} place={shortFolder(folder, t)} />
              : <p className="share-hint">{shortFolder(folder, t)}</p>)}
          </>
        ) : (
          <>
            <h2 id="library-sync-title">{t("librarySync.title")}</h2>
            <div className="share-field">
              <div className="share-folder-row">
                <span className="share-folder" data-empty={folder === null}>
                  <FolderIcon />
                  <span>{folder ? shortFolder(folder, t) : t("sharing.noFolder")}</span>
                </span>
                <button type="button" className="share-secondary" onClick={() => void choose()} disabled={pending}>{t(folder ? "librarySync.chooseOther" : "sharing.choose")}</button>
              </div>
              {picked === "google_drive" && <p className="share-hint">{t("librarySync.picked")}</p>}
              {picked === "icloud" && <p className="share-hint">{t("librarySync.pickedIcloud")}</p>}
              {picked === "none" && folder === null && (
                <p className="share-warning">
                  {t("librarySync.noDrive")}{" "}
                  <button type="button" className="share-link" onClick={() => { void Promise.resolve(openExternal(GOOGLE_DRIVE_DOWNLOAD)).catch(() => undefined); }}>{t("librarySync.getDrive")}</button>
                </p>
              )}
              {picked === null && <p className="share-hint">{t("librarySync.folderHint")}</p>}
              {taken && <p className="share-warning" role="alert">{t("sharing.alreadyShared")}</p>}
              {!taken && outsideCloud && <p className="share-warning">{t("sharing.notCloud")}</p>}
            </div>
            <dl className="library-sync-what">
              <dt>{t("librarySync.willSync")}</dt><dd>{t("librarySync.willSyncValue")}</dd>
              <dt>{t("librarySync.phoneAi")}</dt><dd>{t(phoneNeedsDrive ? "librarySync.phoneAiNeedsDrive" : "librarySync.phoneAiValue")}</dd>
              <dt>{t("librarySync.wontSync")}</dt><dd>{t("librarySync.wontSyncValue")}</dd>
            </dl>
          </>
        )}
        {pending && progress && progress.total > 0 && (
          <p className="share-hint" role="status">{t("librarySync.progress", { done: progress.done, total: progress.total })}</p>
        )}
        {error && <p className="share-warning" role="alert">{error}</p>}
        <div className="share-actions">
          <button type="button" className="share-secondary" onClick={onClose} disabled={pending}>{t(two ? "twoLibraries.no" : "sharing.cancel")}</button>
          <button type="submit" className="share-primary" disabled={!folder || taken || pending || lookedAt !== folder}>
            {merging
              ? t(pending ? "librarySync.merging" : two ? "twoLibraries.yes" : "librarySync.merge")
              : t(pending ? "librarySync.starting" : "librarySync.start")}
          </button>
        </div>
      </form>
    </dialog>
  );
}
