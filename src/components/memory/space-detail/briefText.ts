// SPDX-License-Identifier: AGPL-3.0-only

// A sentence ends at . ! ? followed by space, except after "e.g." and "i.e.".
// CJK marks need no space after them.
const SENTENCE_END = /(?<!\b(?:e\.g\.|i\.e\.))(?<=[.!?])\s+|(?<=[。！？])\s*|\n/i;

/** A path to its last folder or file name: /Users/me/Repos/wenlan -> wenlan. */
function shortPath(path: string): string {
  const parts = path.replace(/[\\/]+$/, "").split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

const HEX_ID = /^(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{7,40}$/i;
const KEYWORD_PART = /^(?:(?:on|in)\s+)?(?:branch|worktree|session|head|commit)[:\s]+(\S+)/i;
const SLASH_PART = /^[\w.@-]+\/[\w./@-]+$/;

/** A name after "branch" or "session" that is a reference, not a word or a bare number. */
function looksLikeRefName(name: string): boolean {
  return !/^\d+$/.test(name) && /[\d/_-]/.test(name);
}

/** "owner/name" that is a reference, not a pair of words ("macOS/Windows", "read/write", "and/or"). */
function looksLikeSlashRef(part: string): boolean {
  if (!SLASH_PART.test(part)) return false;
  const segments = part.split("/");
  if (segments.length > 2) return true;
  if (segments.every((s) => /^\d*$/.test(s))) return false;
  return segments.some((s) => /[\d_-]/.test(s));
}

function isIdPart(part: string): boolean {
  const keyword = KEYWORD_PART.exec(part);
  return (keyword !== null && looksLikeRefName(keyword[1] ?? "")) || looksLikeSlashRef(part) || part.startsWith("#");
}

const VERBS = "built|pushed|shipped|merged|opened|landed|committed|deployed|released|based|rebased|branched|created";
const VERB_REF = new RegExp(`\\s*\\b(?:${VERBS})\\s+(?:on|in|to|from)\\s+([\\w.@-]+/[\\w./@-]*[\\w@-])(?:\\s+/)?`, "gi");
const VERB_DANGLING = new RegExp(`\\s*\\b(?:${VERBS})(?:\\s+(?:at|in|on|to)\\s*[\\u2013\\u2014-]|:\\s*(?:(?:at|in|on|to)\\b)?)\\s*([,;.)])`, "gi");

/** "built on claude/tile-states" and its leftovers ("shipped in –,", "pushed at on main"). */
function dropVerbRefs(text: string): string {
  return text.replace(VERB_REF, (all, name: string) =>
    /^claude\//i.test(name) || looksLikeSlashRef(name) ? "" : all,
  );
}

function dropDanglingVerbs(text: string): string {
  return text.replace(VERB_DANGLING, "$1");
}

/** PR and issue numbers, commit ids, session ids, and the branch, worktree and path lists an AI tool put in brackets. */
function dropIds(text: string): string {
  return text
    .replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, "")
    .replace(/\(([^()]*)\)/g, (_all, inner: string) => {
      const kept = inner.split(",").filter((part) => part.trim() && !isIdPart(part.trim()) && !HEX_ID.test(part.trim()));
      return kept.length ? `(${kept.join(",").trim()})` : "";
    })
    // "worktree ~/dir/name" and "branch C:\\dir": the keyword and its path go together.
    .replace(/(^|[\s(])(?:(?:on|in)\s+)?(?:the\s+)?(?:branch|worktree|session)[:\s]+(?:~|[A-Za-z]:)?(?:[\\/][^\s,;)\]]+)+/gi, "$1")
    .replace(/\b(?:(?:at|in|on|to)\s+)?(?:(?:head|commit)\s+)?[0-9a-f]{7,40}\b/gi, (m) => (HEX_ID.test(m.split(/\s+/).pop() ?? "") ? "" : m))
    .replace(/\b(?:PRs?|pull\s+requests?|issues?)\s*#\d+|#\d{2,}\b/gi, "")
    .replace(/\(\s*[,;:]*\s*\)/g, "")
    .replace(/\(\s*[,;]\s*/g, "(")
    .replace(/\s*[,;]\s*\)/g, ")")
    .replace(/([,;])(?:\s*[,;])+/g, "$1")
    .replace(/^[\s,;:.-]+/, "");
}

/**
 * A Brief line as a person reads it: local paths shrink to their last folder
 * name, and branch and session names an AI tool wrote into its hand-off are
 * dropped. Display only; the Brief text itself is never changed (UX-SPACE-2).
 * With `firstSentenceOnly`, an item the night has not rewritten yet keeps just
 * its first sentence, the way UX-SPACE-2 says it shows.
 */
export function readableBriefText(text: string, firstSentenceOnly = false): string {
  // Clean first, then take the first sentence: an id is never half kept.
  const cleaned = dropDanglingVerbs(dropIds(dropVerbRefs(text))).replace(/^[\s,;:.-]+/, "");
  const first = firstSentenceOnly ? (cleaned.trim().split(SENTENCE_END)[0] ?? cleaned) : cleaned;
  return first
    // Only names that look like ids: the name after "on branch" or "in
    // worktree", a branch name holding "/", one in backticks, or a
    // "(session name-42)" note. A plain or hyphenated word
    // ("branch up-to-date", "session time-out") stays.
    .replace(/\s*\((?:on\s+)?(?:branch|worktree|session)[:\s]+([^)\s]+)\)/gi, (all, name: string) =>
      looksLikeRefName(name) ? "" : all,
    )
    .replace(/\s*\b(?:on\s+)?(?:branch|worktree|session)[:\s]+`[^`]+`/gi, "")
    .replace(/\s*\b(?:on\s+branch|in\s+worktree)\s+(?=[\w./@-]*[\d/_-])[\w./@-]*[\w@-]/gi, "")
    .replace(/\s*\b(?:branch|worktree)[:\s]+[\w.@-]*\/[\w./@-]*[\w@-]/gi, "")
    // Only absolute paths shorten; URLs and relative paths stay as written.
    .replace(/(^|[\s(])((?:~|[A-Za-z]:)?(?:[\\/][^\s\\/,;:)\]]+){2,}[\\/]?)/g, (all, lead: string, path: string) =>
      /^(?:~|[A-Za-z]:[\\/]|\/)/.test(path) && !path.includes("://") ? lead + shortPath(path) : all)
    .replace(/\s{2,}/g, " ")
    .replace(/\s+([,.;:])/g, "$1")
    .replace(/[,;]+([.!?])/g, "$1")
    .trim();
}
