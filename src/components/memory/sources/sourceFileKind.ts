// SPDX-License-Identifier: AGPL-3.0-only
import type { IndexedFileInfo } from "../../../lib/tauri";
import { displayTitle } from "../../../lib/displayTitle";
import { isNoteApp } from "./sourcePresentation";

/** One spelling for a path: `/` separators, no trailing slash (Windows paths use `\`). */
export function normalizeSourcePath(path: string) { return path.replace(/\\/g, "/").replace(/\/+$/, ""); }

/** The key an indexed file is looked up by: `{source id}::{path}`, spelled one way. */
export function indexedFileKey(sourceId: string, path: string) { return normalizeSourcePath(`${sourceId}::${path}`); }

/** Folds a note-app note stored in sections (`<vault>::<path>::<n>`) into one
 *  entry per file: the id loses `::<n>` (the stored ids stay in `section_ids`
 *  so the reader can fetch every section), chunk counts add up, the label goes. */
export function foldNoteSections(files: readonly IndexedFileInfo[]): IndexedFileInfo[] {
  const folded = new Map<string, IndexedFileInfo>();
  for (const file of files) {
    const isNote = file.source === "obsidian" || isNoteApp(file.source_agent);
    const id = isNote ? file.source_id.replace(/::\d+$/, "") : file.source_id;
    const key = `${file.source}:${normalizeSourcePath(id)}`;
    const prior = folded.get(key);
    const sectionIds = isNote ? [...(prior?.section_ids ?? []), file.source_id] : undefined;
    if (sectionIds) sectionIds.sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
    folded.set(key, prior
      ? { ...prior, section_ids: sectionIds, chunk_count: prior.chunk_count + file.chunk_count, last_modified: Math.max(prior.last_modified, file.last_modified) }
      : { ...file, source_id: id, section_ids: sectionIds, title: isNote ? displayTitle(file.title) : file.title });
  }
  return [...folded.values()];
}
