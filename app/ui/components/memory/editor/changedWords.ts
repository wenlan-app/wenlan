// SPDX-License-Identifier: AGPL-3.0-only
import { diffWords } from "../../../lib/wordDiff";

interface Edit { from: number; to: number; insert: string }

/** Words and the spaces between them; Chinese, Japanese and Korean go by the character. */
const pieces = (text: string) => text.match(/\s+|[^\s\u3000-\ud7ff]+|[\u3000-\ud7ff]/g) ?? [];

/**
 * The edits that turn `before`, which starts at `at`, into `after`, one for each
 * run of changed words, so a caret between two of them stays where it is.
 */
export function changedWords(before: string, after: string, at: number): Edit[] {
  const shorter = Math.min(before.length, after.length);
  let start = 0;
  while (start < shorter && before[start] === after[start]) start += 1;
  let end = 0;
  while (end < shorter - start && before[before.length - 1 - end] === after[after.length - 1 - end]) end += 1;
  const edits: Edit[] = [];
  let from = at + start;
  let last: Edit | null = null;
  for (const { kind, text } of diffWords(
    before.slice(start, before.length - end), after.slice(start, after.length - end), pieces, (piece) => piece,
  )) {
    if (kind === "same") { from += text.length; last = null; continue; }
    if (!last) edits.push(last = { from, to: from, insert: "" });
    if (kind === "del") { from += text.length; last.to = from; } else last.insert += text;
  }
  return edits;
}
