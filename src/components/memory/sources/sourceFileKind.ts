// SPDX-License-Identifier: AGPL-3.0-only
import type { IndexedFileInfo, RegisteredSource } from "../../../lib/tauri";

/** One spelling for a path: `/` separators, no trailing slash (Windows paths use `\`). */
export function normalizeSourcePath(path: string) { return path.replace(/\\/g, "/").replace(/\/+$/, ""); }

/** The key an indexed file is looked up by: `{source id}::{path}`, spelled one way. */
export function indexedFileKey(sourceId: string, path: string) { return normalizeSourcePath(`${sourceId}::${path}`); }

/** A source that is one file, not a folder: that file is itself in the indexed list. */
export function isFileSource(source: Pick<RegisteredSource, "id" | "path">, files: readonly Pick<IndexedFileInfo, "source_id">[]) {
  const key = indexedFileKey(source.id, source.path);
  return files.some((file) => normalizeSourcePath(file.source_id).replace(/::\d+$/, "") === key || normalizeSourcePath(file.source_id) === key);
}
