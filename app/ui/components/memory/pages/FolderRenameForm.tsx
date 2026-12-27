// SPDX-License-Identifier: AGPL-3.0-only
import { useEffect, useRef, useState } from "react";
import { Folder } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import { daemonErrorCode, knowledgeFolderRename, type KnowledgeFolder } from "../../../lib/tauri";

const REFUSALS = ["folder_name_taken", "folder_name_invalid", "folder_name_reserved", "folder_missing", "folder_busy"] as const;

/** The folder's row while its name is typed: Enter or a click elsewhere
 *  renames it, Escape leaves it. A refused name stays to be fixed. */
export function FolderRenameForm({ folder, onRenamed, onClose }: {
  readonly folder: KnowledgeFolder;
  readonly onRenamed: (from: string, to: string) => void;
  /** `refocus`: put the keyboard back on the folder's row. */
  readonly onClose: (refocus: boolean, path: string) => void;
}) {
  const { t } = useTranslation();
  const [name, setName] = useState(folder.name);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => { inputRef.current?.focus(); inputRef.current?.select(); }, []);
  const rename = async (refocus: boolean) => {
    if (pending.current) return;
    const wanted = name.trim();
    if (!wanted || wanted === folder.name) { onClose(refocus, folder.path); return; }
    pending.current = true;
    setError(null);
    try {
      const { path } = await knowledgeFolderRename(folder.path, wanted);
      onRenamed(folder.path, path);
      onClose(refocus, path);
    } catch (failure) {
      const code = daemonErrorCode(failure);
      const refusal = REFUSALS.find(known => known === code);
      setError(refusal ? t(`pages.folders.renameErrors.${refusal}`, { name: wanted }) : t("pages.folders.renameError"));
      inputRef.current?.focus();
    } finally { pending.current = false; }
  };
  return <form className="notes-folder-rename" onSubmit={event => { event.preventDefault(); void rename(true); }}>
    <Folder aria-hidden="true" size={18}/>
    <input ref={inputRef} aria-label={t("pages.folders.folderName")} aria-invalid={error ? true : undefined} value={name} maxLength={100}
      onChange={event => { setName(event.target.value); setError(null); }}
      onBlur={() => {
        if (!document.hasFocus()) return; // Another window came forward: still being typed.
        if (error) onClose(false, folder.path); else void rename(false);
      }}
      onKeyDown={event => {
        if (event.key !== "Escape" || event.nativeEvent.isComposing) return;
        event.preventDefault(); event.stopPropagation();
        pending.current = true; // The blur as the row closes must not rename.
        onClose(true, folder.path);
      }} />
    {error && <p role="alert">{error}</p>}
  </form>;
}
