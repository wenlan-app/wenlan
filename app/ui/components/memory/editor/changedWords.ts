// SPDX-License-Identifier: AGPL-3.0-only
import { diffWords } from "../../../lib/wordDiff";

interface Edit { from: number; to: number; insert: string }

/** Words, the spaces between them and marks; Chinese, Japanese and Korean go by the character. */
const pieces = (text: string) =>
  text.match(/\s+|[\u3000-\ud7ff\p{P}\p{S}]|[^\s\u3000-\ud7ff\p{P}\p{S}]+/gu) ?? [];

/**
 * The edits that turn `before`, which starts at `at`, into `after`, one for each
 * run of changed words, so a caret between two of them stays where it is.
 */
export function changedWords(before: string, after: string, at: number): Edit[] {
  // The editor's own line ends, as it would make them itself.
  after = after.replace(/\r\n?/g, "\n");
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
