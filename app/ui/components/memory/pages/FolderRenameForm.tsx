// SPDX-License-Identifier: AGPL-3.0-only
import { Folder } from "@phosphor-icons/react";
import { useTranslation } from "react-i18next";
import { daemonErrorCode, knowledgeFolderRename, type KnowledgeFolder } from "../../../lib/tauri";
import { RowNameForm } from "./RowNameForm";

const REFUSALS = ["folder_name_taken", "folder_name_invalid", "folder_name_reserved", "folder_missing", "folder_busy"] as const;

/** The folder's row while its name is typed. */
export function FolderRenameForm({ folder, onRenamed, onClose }: {
  readonly folder: KnowledgeFolder;
  readonly onRenamed: (from: string, to: string) => void;
  /** `refocus`: put the keyboard back on the folder's row. */
  readonly onClose: (refocus: boolean, path: string) => void;
}) {
  const { t } = useTranslation();
  const save = async (wanted: string, refocus: boolean) => {
    try {
      const { path } = await knowledgeFolderRename(folder.path, wanted);
      onRenamed(folder.path, path);
      onClose(refocus, path);
      return null;
    } catch (failure) {
      const code = daemonErrorCode(failure);
      const refusal = REFUSALS.find(known => known === code);
      return refusal ? t(`pages.folders.renameErrors.${refusal}`, { name: wanted }) : t("pages.folders.renameError");
    }
  };
  return <RowNameForm icon={<Folder aria-hidden="true" size={18}/>} name={folder.name} label={t("pages.folders.folderName")} maxLength={100}
    onSave={save} onClose={refocus => onClose(refocus, folder.path)} />;
}
