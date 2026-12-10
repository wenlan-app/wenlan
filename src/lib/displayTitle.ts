// SPDX-License-Identifier: AGPL-3.0-only
/** A title as a person reads it: a copy of a brought-in file can carry the
 *  chunker's label ("Runbook (section_h1)"), which is never shown. Display only. */
export function displayTitle(title: string): string;
export function displayTitle(title: string | null | undefined): string | null;
export function displayTitle(title: string | null | undefined): string | null {
  if (title == null) return null;
  return title.replace(/\s*\(section_h\d+(?:_part\d+)?\)\s*$/i, "");
}
