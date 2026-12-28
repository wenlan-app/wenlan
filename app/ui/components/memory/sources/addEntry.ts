// SPDX-License-Identifier: AGPL-3.0-only

/** One thing typed, pasted or dropped as text into "Add to Wenlan". */
export type AddEntry = { kind: "link"; url: string } | { kind: "path"; path: string };

const BARE_SITE = /^([a-z0-9-]+\.)+[a-z]{2,}(:\d+)?([/?#]\S*)?$/i;
/** A file's own name looks like a site: `plan.md`, `report.pdf`. */
const FILE_NAME = /^[^/?#]+\.(pdf|docx?|md|markdown|txt|zip|png|jpe?g|csv|xlsx?|pptx?)$/i;
const FULL_PATH = /^(\/|~(?:[\\/]|$)|[a-z]:[\\/]|\\\\)/i;

/** Read one entry, or null when it is neither a web link nor a full path. */
export function readAddEntry(raw: string): AddEntry | null {
  // Finder's and Explorer's "copy as path" may put quotes around it.
  const text = raw.trim().replace(/^(["'])(.*)\1$/, "$2").trim();
  if (!text) return null;
  if (/^https?:\/\//i.test(text)) {
    try {
      const url = new URL(text);
      if (/\s/.test(text) || url.username || url.password) return null;
      return { kind: "link", url: text };
    } catch {
      return null;
    }
  }
  if (/^file:\/\//i.test(text)) {
    try {
      const path = decodeURIComponent(new URL(text).pathname).replace(/^\/([a-z]:)/i, "$1");
      return path.length > 1 ? { kind: "path", path } : null;
    } catch {
      return null;
    }
  }
  if (FULL_PATH.test(text)) return { kind: "path", path: text };
  if (BARE_SITE.test(text) && !FILE_NAME.test(text)) return { kind: "link", url: `https://${text}` };
  return null;
}

/** Read several, one a line; null when any line is something else, so a
 *  pasted paragraph is never half taken. */
export function readAddEntries(raw: string): AddEntry[] | null {
  const lines = raw.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);
  const entries = lines.map(readAddEntry);
  return entries.length > 0 && entries.every((entry) => entry !== null) ? entries : null;
}
