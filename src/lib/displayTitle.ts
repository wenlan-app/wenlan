// SPDX-License-Identifier: AGPL-3.0-only
const COMMIT_ID = /(?:\s*\(\s*|\s+|^)(?:(?:commit|head)\s+)?(?!\d{4})(?![a-f]+\d{4,}\b)(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{7,40}\b\)?/gi;

/** A title without the label a longer file's first part puts on it. */
export function withoutSectionLabel(title: string): string {
  return title.replace(/\s*\(section_h\d+(?:_part\d+)?\)\s*$/i, "");
}

/** A title as a person reads it: a copy of a brought-in file can carry the
 *  chunker's label ("Runbook (section_h1)"), and a suggested title can carry a
 *  commit id ("Fix 16e25880"); neither is shown. Display only. */
export function displayTitle(title: string): string;
export function displayTitle(title: string | null | undefined): string | null;
export function displayTitle(title: string | null | undefined): string | null {
  if (title == null) return null;
  const plain = withoutSectionLabel(title);
  const noId = plain.replace(COMMIT_ID, "").replace(/\s{2,}/g, " ").replace(/\(\s*\)/g, "").trim();
  return noId || plain;
}
