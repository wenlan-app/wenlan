// SPDX-License-Identifier: AGPL-3.0-only
/** One spelling for a path: `/` separators, no trailing slash (Windows paths use `\`). */
export function normalizeSourcePath(path: string) { return path.replace(/\\/g, "/").replace(/\/+$/, ""); }

/** The key an indexed file is looked up by: `{source id}::{path}`, spelled one way. */
export function indexedFileKey(sourceId: string, path: string) { return normalizeSourcePath(`${sourceId}::${path}`); }
