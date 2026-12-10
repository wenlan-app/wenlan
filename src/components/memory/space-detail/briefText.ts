// SPDX-License-Identifier: AGPL-3.0-only

// A sentence ends at . ! ? followed by space, except after "e.g." and "i.e.".
// CJK marks need no space after them.
const SENTENCE_END = /(?<!\b(?:e\.g\.|i\.e\.))(?<=[.!?])\s+|(?<=[。！？])\s*|\n/i;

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
    // Only names that look like ids: the name after "on branch" or "in
    // worktree", a branch name holding "/", one in backticks, or a
    // "(session name-42)" note. A plain or hyphenated word
    // ("branch up-to-date", "session time-out") stays.
    .replace(/\s*\((?:on\s+)?(?:branch|worktree|session)[:\s]+[^)\s]+\)/gi, "")
    .replace(/\s*\b(?:on\s+)?(?:branch|worktree|session)[:\s]+`[^`]+`/gi, "")
    .replace(/\s*\b(?:on\s+branch|in\s+worktree)\s+(?=[\w./@-]*[\d/_-])[\w./@-]*[\w@-]/gi, "")
    .replace(/\s*\b(?:branch|worktree)[:\s]+[\w.@-]*\/[\w./@-]*[\w@-]/gi, "")
    // Only absolute paths shorten; URLs and relative paths stay as written.
    .replace(/(^|[\s(])((?:~|[A-Za-z]:)?(?:[\\/][^\s\\/,;:)\]]+){2,}[\\/]?)/g, (all, lead: string, path: string) =>
      /^(?:~|[A-Za-z]:[\\/]|\/)/.test(path) && !path.includes("://") ? lead + shortPath(path) : all)
    .replace(/\s{2,}/g, " ")
    .replace(/\s+([,.;:])/g, "$1")
    .trim();
}
