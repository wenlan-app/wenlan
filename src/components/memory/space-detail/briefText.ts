// SPDX-License-Identifier: AGPL-3.0-only

const SENTENCE_END = /(?<=[.!?。！？])\s+|\n/;

/** A path to its last folder or file name: /Users/me/Repos/wenlan -> wenlan. */
function shortPath(path: string): string {
  const parts = path.replace(/[\\/]+$/, "").split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/**
 * A Brief line as a person reads it: local paths shrink to their last folder
 * name, and branch and session names an AI tool wrote into its hand-off are
 * dropped. Display only; the Brief text itself is never changed (UX-SPACE-2).
 * With `firstSentenceOnly`, an item the night has not rewritten yet keeps just
 * its first sentence, the way UX-SPACE-2 says it shows.
 */
export function readableBriefText(text: string, firstSentenceOnly = false): string {
  const first = firstSentenceOnly ? (text.trim().split(SENTENCE_END)[0] ?? text) : text;
  return first
    .replace(/\s*[(\[]?\b(?:on\s+)?(?:branch|worktree|session)[:\s]+[`'"]?[\w./@#-]+[`'"]?[)\]]?/gi, "")
    .replace(/(?:~|[A-Za-z]:)?(?:[\\/][^\s\\/,;:)\]]+){2,}[\\/]?/g, (match) => shortPath(match))
    .replace(/\s{2,}/g, " ")
    .replace(/\s+([,.;:])/g, "$1")
    .trim();
}
