// SPDX-License-Identifier: AGPL-3.0-only

// A sentence ends at . ! ? followed by space, except after "e.g." and "i.e.".
// CJK marks need no space after them.
const SENTENCE_END = /(?<!\b(?:e\.g\.|i\.e\.))(?<=[.!?])\s+|(?<=[。！？])\s*|\n/i;

const CJK = /[\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uac00-\ud7af]/;

/**
 * Whether the nearest non-space character on either side of a match is CJK. A
 * reference inside CJK text is left as written: taking it out would leave
 * "在里修好了" and no rule of ours can mend that sentence.
 */
function touchesCjk(text: string, start: number, end: number): boolean {
  const before = text.slice(0, start).trimEnd().slice(-1);
  const after = text.slice(end).trimStart().slice(0, 1);
  return (before !== "" && CJK.test(before)) || (after !== "" && CJK.test(after));
}

/** `re`'s matches (a global regex) replaced by `replace`, except those touching CJK text. */
function replaceUnlessCjk(text: string, re: RegExp, replace: (m: RegExpMatchArray) => string = () => ""): string {
  let out = "";
  let last = 0;
  for (const m of text.matchAll(re)) {
    const start = m.index ?? 0;
    const end = start + m[0].length;
    out += text.slice(last, start) + (touchesCjk(text, start, end) ? m[0] : replace(m));
    last = end;
  }
  return out + text.slice(last);
}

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

const ARCHES = new Set([
  "x86_64", "x86-64", "x86", "aarch64", "arm64", "amd64", "i386", "i686", "armv7", "armv8", "ppc64le", "s390x", "riscv64", "wasm32",
]);
/** Branch prefixes people and tools use; a name after one is a branch. */
const BRANCH_PREFIXES = new Set([
  "claude", "codex", "fix", "feat", "feature", "chore", "ux", "hotfix", "bugfix", "refactor",
  "docs", "test", "tests", "release", "dependabot", "renovate",
]);

/** A hyphenated plain word: "client-side", "server-side". */
function isHyphenatedWord(segment: string): boolean {
  return segment.includes("-") && segment.split("-").every((w) => /^[A-Za-z]+$/.test(w));
}

/** "owner/name" that is a reference, not a pair of words ("macOS/Windows", "read/write", "and/or"). */
function looksLikeSlashRef(part: string): boolean {
  if (!SLASH_PART.test(part)) return false;
  const segments = part.split("/");
  if (segments.length > 2) return true;
  if (segments.every((s) => /^\d*$/.test(s))) return false;
  // "client-side/server-side" and "x86_64/aarch64" are pairs of words.
  if (segments.every(isHyphenatedWord) || segments.some((s) => ARCHES.has(s.toLowerCase()))) return false;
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
  const withoutHex = text
    .replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, "")
    .replace(/\(([^()]*)\)/g, (_all, inner: string) => {
      const kept = inner.split(",").filter((part) => part.trim() && !isIdPart(part.trim()) && !HEX_ID.test(part.trim()));
      return kept.length ? `(${kept.join(",").trim()})` : "";
    })
    // "worktree ~/dir/name" and "branch C:\\dir": the keyword and its path go together.
    .replace(/(^|[\s(])(?:(?:on|in)\s+)?(?:the\s+)?(?:branch|worktree|session)[:\s]+(?:~|[A-Za-z]:)?(?:[\\/][^\s,;)\]]+)+/gi, "$1")
    .replace(/\b(?:(?:at|in|on|to)\s+)?(?:(?:head|commit)\s+)?[0-9a-f]{7,40}\b/gi, (m) => (HEX_ID.test(m.split(/\s+/).pop() ?? "") ? "" : m));
  return replaceUnlessCjk(withoutHex, PR_NUMBER_RE)
    .replace(/\(\s*[,;:]*\s*\)/g, "")
    .replace(/\(\s*[,;]\s*/g, "(")
    .replace(/\s*[,;]\s*\)/g, ")")
    .replace(/([,;])(?:\s*[,;])+/g, "$1")
    .replace(/^[\s,;:.-]+/, "");
}

const PR_NUMBER_RE = /\b(?:PRs?|pull\s+requests?|issues?)\s*#\d+|#\d{2,}\b/gi;

// ---- Clause level cleaning --------------------------------------------------
// Keep in step with `clauses` in crates/wenlan-core/src/brief_text.rs; both are
// tested against briefText.fixtures.json.

const PR_LABEL = "\\bPR\\b(?:\\s*#?(?:\\d+|[A-Z]\\b))?|\\bPRs\\s*#?\\d+\\b";
const PR_LABEL_RE = new RegExp(PR_LABEL, "g");
const NUMBER_LABEL_RE = /\b(?:issues?|pull\s+requests?)\s*#\d+|#\d{2,}\b/gi;
const BARE_NUMBER_RE = /#\d+\b/g;
const KEYWORD_REF_SOURCE = "\\b((?:on\\s+|in\\s+)?)(branch|worktree|session|head|commit)[:\\s]+(?:(`)[^`]+`|(\\S+))";
const SLASH_TOKEN = /[\w.@-]+\/[\w./@-]*[\w@-]/g;
const LOOSE_PUNCT = /^[,;:.!?()]+|[,;:.!?()]+$/g;

/** Words a sentence cannot end on, and a clause made only of them says nothing. */
const DANGLING = new Set([
  "is", "was", "are", "were", "be", "been", "on", "in", "at", "to", "not", "no", "which", "that",
  "of", "the", "a", "an", "and", "or", "but", "for", "with", "by", "from", "as", "into", "see",
  "also", "then", "so", "if", "via", "than", "it", "its", "this", "there",
]);
const LEADING_FILLER = new Set(["and", "or", "but", "so"]);

function trimWord(word: string): string {
  return word.replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "");
}

function isDanglingWord(word: string): boolean {
  const w = trimWord(word).toLowerCase();
  return w !== "" && DANGLING.has(w);
}

function isHexName(name: string): boolean {
  return HEX_ID.test(name);
}

/** "on branch x-1", "branch owner/x", "session abc-12", "head 1a2b3c4"; not "branch protection", "session 2" or "head of line". */
function keywordIsRef(match: RegExpMatchArray): boolean {
  const keyword = (match[2] ?? "").toLowerCase();
  if (match[3] !== undefined) return keyword !== "head" && keyword !== "commit";
  const name = (match[4] ?? "").replace(LOOSE_PUNCT, "");
  switch (keyword) {
    case "branch":
    case "worktree":
      return (match[1] ?? "") === "" ? name.includes("/") : /[\d/_@-]/.test(name);
    case "session":
      return looksLikeRefName(name) && /\d/.test(name) && !name.startsWith("#");
    default:
      return isHexName(name);
  }
}

function hasCodeRef(clause: string): boolean {
  for (const re of [PR_LABEL_RE, NUMBER_LABEL_RE]) {
    for (const m of clause.matchAll(new RegExp(re.source, re.flags.includes("g") ? re.flags : `${re.flags}g`))) {
      const start = m.index ?? 0;
      if (!touchesCjk(clause, start, start + m[0].length)) return true;
    }
  }
  for (const match of clause.matchAll(new RegExp(KEYWORD_REF_SOURCE, "gi"))) {
    const start = match.index ?? 0;
    if (keywordIsRef(match) && !touchesCjk(clause, start, start + match[0].length)) return true;
  }
  return clause.split(/\s+/).some((raw) => {
    const token = raw.replace(/^[,;:.!?()[\]"']+|[,;:.!?()[\]"']+$/g, "");
    return looksLikeBranch(token);
  });
}

/** A branch name: "claude/x", or "owner/name" with a digit, "-" or "_"; never a file path or a URL. */
function looksLikeBranch(token: string): boolean {
  if (/^claude\//i.test(token)) return true;
  const segments = token.split("/");
  if (segments.length !== 2 || /\.[A-Za-z]{1,5}$/.test(token) || !looksLikeSlashRef(token)) return false;
  // Outside the "claude/" prefix and keyword contexts a slash word is a branch
  // only with a stronger signal: a known prefix ("fix/x"), or a digit together
  // with a "-" or "_" ("7xuanlu/low-disk-stop").
  return BRANCH_PREFIXES.has((segments[0] as string).toLowerCase()) || (/\d/.test(token) && /[-_]/.test(token));
}

/** The text with every reference taken out of it, word by word. */
function stripRefs(text: string): string {
  let out = replaceUnlessCjk(baseClean(text), PR_LABEL_RE);
  out = replaceUnlessCjk(out, new RegExp(NUMBER_LABEL_RE.source, "gi"));
  out = replaceUnlessCjk(out, BARE_NUMBER_RE);
  out = replaceUnlessCjk(out, new RegExp(KEYWORD_REF_SOURCE, "gi"), (m) => (keywordIsRef(m) ? "" : m[0]));
  out = out.replace(SLASH_TOKEN, (token) => (looksLikeBranch(token) ? "" : token));
  return baseClean(out);
}

interface Clause {
  /** The delimiters between the clause before and this one. */
  lead: string;
  text: string;
}

/** Sentences as [body, end mark, space after]. */
function sentences(text: string): Array<[string, string, string]> {
  const chars = Array.from(text);
  const out: Array<[string, string, string]> = [];
  let body = "";
  let i = 0;
  while (i < chars.length) {
    const c = chars[i] as string;
    const next = chars[i + 1];
    const lower = body.toLowerCase();
    const abbreviation = lower.endsWith("e.g") || lower.endsWith("i.e");
    const ends =
      "。！？".includes(c) ||
      c === "\n" ||
      (".!?".includes(c) && (next === undefined || /\s/.test(next)) && !(c === "." && abbreviation));
    if (!ends) {
      body += c;
      i += 1;
      continue;
    }
    const term = c === "\n" ? "" : c;
    i += 1;
    let after = "";
    while (i < chars.length && /\s/.test(chars[i] as string)) {
      after += chars[i];
      i += 1;
    }
    out.push([body, term, after]);
    body = "";
  }
  if (body.trim() !== "") out.push([body, "", ""]);
  return out;
}

const LEAD_MARK: Record<string, string> = { "（": "(", "）": ")", "，": ",", "；": ";", "：": ":", "–": ",", "—": "," };

function splitClauses(body: string): Clause[] {
  const chars = Array.from(body);
  const clauses: Clause[] = [];
  let lead = "";
  let text = "";
  chars.forEach((c, i) => {
    const next = chars[i + 1];
    const delimiter =
      "()（），；：–—".includes(c) || (",;:".includes(c) && (next === undefined || /\s/.test(next)));
    if (!delimiter) {
      text += c;
      return;
    }
    if (text.trim() !== "") {
      clauses.push({ lead, text: text.trim() });
      lead = "";
    }
    text = "";
    lead += LEAD_MARK[c] ?? c;
  });
  if (text.trim() !== "") clauses.push({ lead, text: text.trim() });
  return clauses;
}

/**
 * A kept clause for the output. A clause of only dangling words says nothing
 * and goes. With `trimEnd` (the clause sits right before a dropped one, or the
 * text was already changed) it also loses the words it cannot end on;
 * otherwise it is real prose and stays as written.
 */
function trimDangling(clause: string, trimEnd: boolean): string {
  const words = clause.split(/\s+/).filter(Boolean);
  if (words.every(isDanglingWord)) return "";
  while (trimEnd && words.length > 0 && isDanglingWord(words[words.length - 1] as string)) words.pop();
  while (words.length > 1 && LEADING_FILLER.has(trimWord(words[0] as string).toLowerCase())) words.shift();
  return words.join(" ");
}

function renderLead(lead: string, open: { n: number }): string {
  let out = "";
  for (const c of lead) {
    if (c === "(") {
      open.n += 1;
      out += " (";
    } else if (c === ")") {
      if (open.n > 0) {
        open.n -= 1;
        out += ") ";
      }
    } else {
      out += `${c} `;
    }
  }
  return out;
}

/**
 * One sentence's clauses with the ones holding a code reference dropped; null
 * when none does (and `trimAll` is off). `trimAll` is for text `stripRefs`
 * already changed: every kept clause is trimmed, not only the one right before
 * a dropped clause.
 */
function cleanSentence(body: string, trimAll: boolean): string | null {
  const clauses = splitClauses(body);
  const flagged = clauses.map((c) => hasCodeRef(c.text));
  if (!flagged.some(Boolean) && !trimAll) return null;
  let out = "";
  const open = { n: 0 };
  let droppedSince = false;
  let droppedLead = "";
  const keptClauses: number[] = [];
  clauses.forEach((clause, index) => {
    const kept = flagged[index] ? "" : trimDangling(clause.text, trimAll || flagged[index + 1] === true);
    if (kept === "") {
      if (!droppedSince) droppedLead = clause.lead;
      droppedSince = true;
      return;
    }
    if (out === "") {
      out = kept;
      if (clause.lead.includes("(")) {
        open.n += 1;
        out = `(${out}`;
      }
    } else if (!droppedSince) {
      out += renderLead(clause.lead, open) + kept;
    } else {
      if (clause.lead.includes(")") && open.n > 0) {
        open.n -= 1;
        out += ")";
      }
      const plainClose = [...clause.lead].every((c) => c === ")");
      const enclosed = droppedLead.includes("(") && !/[,;:]/.test(droppedLead);
      out += plainClose && enclosed ? " " : ", ";
      out += kept;
    }
    droppedSince = false;
    keptClauses.push(index);
  });
  // "Note: PR #12 merged." must not shrink to a bare label "Note.".
  if (!trimAll && keptClauses.length === 1) {
    const index = keptClauses[0] as number;
    const oneWord = (clauses[index] as Clause).text.split(/\s+/).filter(Boolean).length === 1;
    if (oneWord && clauses[index + 1]?.lead.startsWith(":")) return "";
  }
  out += ")".repeat(open.n);
  return out.split(/\s+/).filter(Boolean).join(" ").replace(/ ,/g, ",");
}

/**
 * A line with every clause that holds a code reference ("PR B", "#1588", a
 * branch name) dropped whole. A sentence with nothing readable left keeps its
 * own words with the references taken out, and never ends on a dangling word.
 */
function clauses(raw: string): string {
  const text = raw.replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, "");
  let out = "";
  for (const [body, term, after] of sentences(text)) {
    let cleaned = cleanSentence(body, false);
    if (cleaned === null) cleaned = body.trim();
    else if (cleaned.trim() === "") cleaned = cleanSentence(stripRefs(body), true) ?? "";
    if (cleaned.trim() === "") continue;
    out += cleaned + term;
    if (after === "" && term !== "" && !"。！？".includes(term)) out += " ";
    out += after;
  }
  return out.trim();
}

/** A suggestion's text without the metadata lines an AI tool wrote into it ("Session: codex:01a15c34-..."). Display only. */
export function withoutMetadataLines(text: string): string {
  return text
    .split("\n")
    .filter((line) => !/^\s*session\s*:\s*\S*\d\S*\s*$/i.test(line))
    .join("\n")
    .trim();
}

/**
 * A Brief line as a person reads it: local paths shrink to their last folder
 * name, and branch and session names an AI tool wrote into its hand-off are
 * dropped. Display only; the Brief text itself is never changed (UX-SPACE-2).
 * With `firstSentenceOnly`, an item the night has not rewritten yet keeps just
 * its first sentence, the way UX-SPACE-2 says it shows.
 */
export function readableBriefText(text: string, firstSentenceOnly = false): string {
  return baseClean(clauses(text), firstSentenceOnly);
}

function baseClean(text: string, firstSentenceOnly = false): string {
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
