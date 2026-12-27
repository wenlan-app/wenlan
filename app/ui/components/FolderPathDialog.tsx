// SPDX-License-Identifier: AGPL-3.0-only
// Choosing a folder on the owner's web build: a browser cannot open this
// computer's folder dialog, so the person types the path and the daemon says,
// as they type, whether a folder is there. `pickFolder` (app/ui/lib) opens it.
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { checkFolder, type FolderCheck } from "../lib/tauri";
import "./memory/sharing/sharing.css";

type Status =
  | { kind: "empty" }
  | { kind: "checking" }
  | { kind: "found"; path: string }
  | { kind: "missing" }
  | { kind: "file" }
  | { kind: "unreadable" }
  | { kind: "notFull" }
  | { kind: "failed" };

/** How long typing pauses before the path is checked. */
export const CHECK_DELAY_MS = 250;

function statusOf(check: FolderCheck): Status {
  if (!check.exists || !check.path) return { kind: "missing" };
  if (!check.is_dir) return { kind: "file" };
  if (!check.readable) return { kind: "unreadable" };
  return { kind: "found", path: check.path };
}

/** A full path: from the top of the disk, the home folder, a drive or a
 *  network share. Anything else is answered here, in the person's language. */
export function isFullPath(typed: string): boolean {
  return typed.startsWith("/") || /^~([\\/]|$)/.test(typed) || /^[A-Za-z]:[\\/]/.test(typed) || typed.startsWith("\\\\");
}

export function FolderPathDialog({ title, defaultPath, onDone }: {
  readonly title?: string;
  readonly defaultPath?: string;
  readonly onDone: (path: string | null) => void;
}) {
  const { t } = useTranslation();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [value, setValue] = useState(defaultPath ?? "");
  const [status, setStatus] = useState<Status>({ kind: defaultPath?.trim() ? "checking" : "empty" });
  // Only the answer for the latest typed path counts.
  const checks = useRef(0);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (dialog && !dialog.open && typeof dialog.showModal === "function") dialog.showModal();
    return () => dialog?.close();
  }, []);

  useEffect(() => {
    const typed = value.trim();
    const check = ++checks.current;
    if (!typed) {
      setStatus({ kind: "empty" });
      return;
    }
    if (!isFullPath(typed)) {
      setStatus({ kind: "notFull" });
      return;
    }
    setStatus({ kind: "checking" });
    const timer = window.setTimeout(() => {
      checkFolder(typed).then(
        (answer) => { if (check === checks.current) setStatus(statusOf(answer)); },
        () => { if (check === checks.current) setStatus({ kind: "failed" }); },
      );
    }, CHECK_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [value]);

  const choose = (event: React.FormEvent) => {
    event.preventDefault();
    if (status.kind === "found") onDone(status.path);
  };
  const line = (() => {
    switch (status.kind) {
      case "empty": return <p className="share-hint">{t("folderPicker.hint")}</p>;
      case "checking": return <p className="share-hint" role="status">{t("folderPicker.checking")}</p>;
      case "found": return <p className="share-hint" role="status">{t("folderPicker.found")} · {status.path}</p>;
      case "missing": return <p className="share-warning" role="alert">{t("folderPicker.missing")}</p>;
      case "file": return <p className="share-warning" role="alert">{t("folderPicker.file")}</p>;
      case "unreadable": return <p className="share-warning" role="alert">{t("folderPicker.unreadable")}</p>;
      case "notFull": return <p className="share-warning" role="alert">{t("folderPicker.notFull")}</p>;
      case "failed": return <p className="share-warning" role="alert">{t("folderPicker.failed")}</p>;
    }
  })();
  return (
    <dialog
      ref={dialogRef}
      className="share-dialog"
      aria-labelledby="folder-path-title"
      onCancel={(event) => { event.preventDefault(); onDone(null); }}
    >
      <form onSubmit={choose}>
        <h2 id="folder-path-title">{title ?? t("folderPicker.title")}</h2>
        <div className="share-field">
          <label className="share-label" htmlFor="folder-path-input">{t("folderPicker.label")}</label>
          <input
            id="folder-path-input"
            className="share-input"
            value={value}
            onChange={(event) => setValue(event.currentTarget.value)}
            autoFocus
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            autoComplete="off"
          />
          {line}
        </div>
        <div className="share-actions">
          <button type="button" className="share-secondary" onClick={() => onDone(null)}>{t("folderPicker.cancel")}</button>
          <button type="submit" className="share-primary" disabled={status.kind !== "found"}>{t("folderPicker.choose")}</button>
        </div>
      </form>
    </dialog>
  );
}
