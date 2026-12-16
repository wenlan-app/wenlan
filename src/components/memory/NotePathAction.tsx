// SPDX-License-Identifier: AGPL-3.0-only
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { clipboardWrite, openFile } from "../../lib/tauri";
import { isWebBuild } from "../../web/runtime";

/** Where a tool keeps its notes: opens it in the app, shows the path with Copy on the web. */
export function NotePathAction({ path, desktopLabel }: { readonly path: string; readonly desktopLabel: string }) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  const [failed, setFailed] = useState(false);
  const [revealed, setRevealed] = useState(false);
  const web = isWebBuild();

  const copyPath = async () => {
    setFailed(false);
    try {
      await clipboardWrite(path);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2_000);
    } catch {
      setCopied(false);
      setFailed(true);
    }
  };

  const openPath = async () => {
    setFailed(false);
    try {
      await openFile(path);
    } catch {
      setFailed(true);
    }
  };

  return (
    <div className="memory-note-path-action">
      {web ? (
        <>
          <button type="button" className="page-editor-action" aria-expanded={revealed} onClick={() => setRevealed((value) => !value)}>
            {t("sourceAccess.notePathReveal")}
          </button>
          {revealed && <><span className="memory-note-path">{path}</span><button type="button" className="page-editor-action" onClick={() => void copyPath()}>{t(copied ? "sourceAccess.notePathCopied" : "sourceAccess.notePathCopy")}</button></>}
        </>
      ) : (
        <button type="button" className="page-editor-action" onClick={() => void openPath()}>{desktopLabel}</button>
      )}
      {failed && <span role="alert">{t(web ? "sourceAccess.notePathCopyFailed" : "sourceAccess.openFileFailed")}</span>}
    </div>
  );
}
