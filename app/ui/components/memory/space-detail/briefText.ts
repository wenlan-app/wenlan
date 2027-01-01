// SPDX-License-Identifier: AGPL-3.0-only

// A sentence ends at . ! ? followed by space, except after "e.g." and "i.e.".
// CJK marks need no space after them.
const SENTENCE_END = /(?<!\b(?:e\.g\.|i\.e\.))(?<=[.!?])\s+|(?<=[。！？])\s*|\n/i;

const CJK = /[぀-ヿ㐀-䶿一-鿿가-힯]/;

// The cleaner removes a reference (PR number, commit id, branch, worktree or
// session name) together with the small lead-in that only points at it, then
// tidies the punctuation. A sentence the cleaning would leave with a hole is
// kept as written: a visible id beats a broken sentence.
// Keep in step with crates/wenlan-core/src/brief_text.rs; both are tested
// against briefText.fixtures.json.

/** A path to its last folder or file name: /Users/me/Repos/wenlan -> wenlan. */
function shortPath(path: string): string {
  const parts = path.replace(/[\\/]+$/, "").split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

/** Only absolute paths shorten; URLs and relative paths stay as written. */
function shortenPaths(text: string): string {
  return text.replace(/(^|[\s(])((?:~|[A-Za-z]:)?(?:[\\/][^\s\\/,;:)\]]+){2,}[\\/]?)/g, (all, lead: string, path: string) =>
    /^(?:~|[A-Za-z]:[\\/]|\/)/.test(path) && !path.includes("://") ? lead + shortPath(path) : all,
  );
}

const HEX_ID = /^(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{7,40}$/i;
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

/** A branch name: "claude/x", "fix/x", or "owner/name" with a digit and a "-" or "_"; never a file path or a URL. */
function looksLikeBranch(token: string): boolean {
  if (/^claude\//i.test(token)) return true;
  const segments = token.split("/");
  if (segments.length !== 2 || /\.[A-Za-z]{1,5}$/.test(token) || !SLASH_PART.test(token)) return false;
  return (
    BRANCH_PREFIXES.has((segments[0] as string).toLowerCase()) ||
    (looksLikeSlashRef(token) && /\d/.test(token) && /[-_]/.test(token))
  );
}

// ---- Finding references ------------------------------------------------------

/** Words that only point at the reference after them, taken out with it. */
const LEAD_WORDS = "[Bb]uilt\\s+on|[Ss]ee|[Aa]t|[Ii]n|[Oo]n|[Tt]o|[Vv]ia";
const LEAD = `(?:\\b(?:${LEAD_WORDS})\\s+)?`;

/**
 * A label always carries its number or letter: "PR #12", "PR 12", "PR B",
 * "issue #5", "#42". A bare "PR" is a word. "PRs 12, 13 and 14" and "PR A
 * and PR B" are each one run.
 */
const NUM_TAIL = "(?:\\s*[\\u2013\\u2014-]\\s*|\\s+to\\s+)#?\\d+";
const LABEL_ITEM =
  `(?:\\bPRs?\\s*#?\\d+(?:${NUM_TAIL})?(?:(?:\\s*,\\s*(?:and\\s+)?|\\s+and\\s+|\\s*&\\s*)#?\\d+(?:${NUM_TAIL})?)*\\b|\\bPR\\s+[A-Z]\\b|\\b(?:[Ii]ssues?|[Pp]ull\\s+[Rr]equests?)\\s*#\\d+|#\\d{2,}(?:${NUM_TAIL})?\\b)`;
/** A run is joined by ",", "and", "&" or "+". "PR #798 and more" is one run: "and more" only points at further references. */
const LABEL_SEP = "(?:\\s*,\\s*(?:and\\s+)?|\\s+and\\s+|\\s*[&+]\\s*)";
const LABEL_RUN = `${LABEL_ITEM}(?:${LABEL_SEP}${LABEL_ITEM})*(?:\\s+and\\s+(?:more|others)\\b)?`;
/** "Release PR #12" goes whole: a bare "Release" would be left behind. */
const LABEL_RE = new RegExp(`${LEAD}(?:\\b[Rr]elease\\s+)?${LABEL_RUN}`, "g");
const LABEL_RUN_RE = new RegExp(LABEL_RUN, "g");
const KEYWORD_RE = new RegExp(
  "(?:\\b(?:[Bb]uilt\\s+on|[Ss]ee|[Aa]t|[Tt]o|[Vv]ia)\\s+)?(?:\\b((?:on|in)\\s+))?(?:the\\s+)?\\b(branch|worktree|session|head|commit)[:\\s]+(`[^`]+`|\\S+)",
  "gi",
);
const HEX_RE = new RegExp(`${LEAD}\\b([0-9a-f]{7,40})\\b`, "gi");
const SLASH_RE = new RegExp(`${LEAD}([\\w.@-]+/[\\w./@-]*[\\w@-])`, "g");
const TRAILING_PUNCT = /[,;:.!?)\]"']+$/;

/** "on branch x-1", "branch owner/x", "session abc-12", "head 1a2b3c4"; not "branch protection", "session 2" or "head of line". */
function keywordIsRef(prefixed: boolean, keyword: string, rawName: string): boolean {
  const word = keyword.toLowerCase();
  if (rawName.startsWith("`")) return word !== "head" && word !== "commit";
  const name = rawName.replace(TRAILING_PUNCT, "");
  switch (word) {
    case "branch":
    case "worktree":
      return prefixed ? /[\d/\\_@-]/.test(name) : /[/\\]/.test(name);
    case "session":
      return looksLikeRefName(name) && /\d/.test(name) && !name.startsWith("#");
    default:
      return HEX_ID.test(name);
  }
}

/** A reference right after one of these is the subject of a clause: "after PR #12 merges" must not become "after merges". */
const SUBORDINATOR = /\b(?:after|before|when|whenever|once|since|until|till|unless|if|because|while|whether|that|which|than|as)\s*$/i;

/**
 * `text` with the matches of `re` replaced by what `refText` gives (null: not a
 * reference, left alone). A reference right after a word like "after" or
 * "until" is the subject of its clause, and stays.
 */
function replaceRefs(text: string, re: RegExp, refText: (m: RegExpMatchArray) => string | null): string {
  let out = "";
  let last = 0;
  for (const m of text.matchAll(re)) {
    const start = m.index ?? 0;
    const replacement = SUBORDINATOR.test(text.slice(0, start)) ? null : refText(m);
    out += text.slice(last, start) + (replacement ?? m[0]);
    last = start + m[0].length;
  }
  return out + text.slice(last);
}

/** The text with every reference and its lead-in taken out. Punctuation is tidied later. */
function removeRefs(text: string): string {
  let out = replaceRefs(text, KEYWORD_RE, (m) =>
    keywordIsRef(m[1] !== undefined, m[2] as string, m[3] as string)
      ? (m[3] as string).startsWith("`") ? "" : (TRAILING_PUNCT.exec(m[3] as string)?.[0] ?? "")
      : null,
  );
  out = replaceRefs(out, LABEL_RE, () => "");
  out = replaceRefs(out, HEX_RE, (m) => (HEX_ID.test(m[1] as string) ? "" : null));
  const before = out;
  return replaceRefs(before, SLASH_RE, (m) => {
    const token = m[1] as string;
    const prev = before[(m.index ?? 0) + m[0].length - token.length - 1] ?? "";
    return looksLikeBranch(token) && !(prev !== "" && "/\\~".includes(prev)) ? "" : null;
  });
}

// ---- Tidying ----------------------------------------------------------------

/** Words that carry nothing alone: a clause of only these goes. */
const FUNCTION_WORDS = new Set([
  "is", "was", "are", "were", "be", "been", "on", "in", "at", "to", "not", "no", "which", "that",
  "of", "the", "a", "an", "and", "or", "but", "for", "with", "by", "from", "as", "into", "see",
  "also", "then", "so", "if", "via", "than", "it", "its", "this", "there",
]);

function trimWord(word: string): string {
  return word.replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "");
}

/** A clause (text between , ; : marks) left with only function words after a removal is dropped. */
function dropEmptyClauses(text: string): string {
  const chars = Array.from(text);
  let out = "";
  let clause = "";
  const flush = () => {
    const words = clause.split(/\s+/).map(trimWord).filter(Boolean);
    out += words.length > 0 && words.every((w) => FUNCTION_WORDS.has(w.toLowerCase())) ? "" : clause;
    clause = "";
  };
  chars.forEach((c, i) => {
    const next = chars[i + 1];
    if (",;:".includes(c) && (next === undefined || /\s/.test(next))) {
      flush();
      out += c;
    } else {
      clause += c;
    }
  });
  flush();
  return out;
}

/** Spacing and punctuation a removal left behind: no double spaces, " ,", "( )", doubled marks, or marks at the ends. */
function tidy(text: string): string {
  return text
    .replace(/\s*[(（][\s,;:/–—+&|-]*[)）]/g, "")
    .replace(/\(\s*[,;:]\s*/g, "(")
    .replace(/\s*[,;:]\s*\)/g, ")")
    .replace(/\s{2,}/g, " ")
    .replace(/\s+([,.;:!?)])/g, "$1")
    .replace(/\(\s+/g, "(")
    .replace(/[,;:](?:\s*[,;:])+/g, (run) => (run.includes(";") ? ";" : (run[0] as string)))
    // "Remaining: PR 1, PR 2, and the docs" leaves "Remaining: , and the docs".
    .replace(/([:(]\s*)(?:and|or|but)\s+/gi, "$1")
    .replace(/^[\s,;:]+|[\s,;:]+$/g, "")
    // "… —." and "… —": a dash left right before the final mark or at the end.
    .replace(/\s*[–—-]+\s*([.!?。！？]*)$/, "$1");
}

// ---- Holes ------------------------------------------------------------------

const PREPOSITIONS = ["on", "in", "at", "to", "for", "with", "from", "by", "of", "into", "onto", "via", "about", "out",
  "against", "between", "through", "across", "upon", "under", "over", "during", "within", "without"];
const ARTICLES = ["the", "a", "an"];
const COPULAS = ["is", "was", "are", "were"];
const CONJUNCTIONS = ["and", "or", "but"];
const CLAUSE_STARTERS = ["which", "that", "before", "after", "because", "when", "while", "if", "so", "then"];
/** Verbs that need an object; "opened and" with nothing between is a hole. */
const OBJECT_VERBS = [
  "built", "pushed", "shipped", "merged", "opened", "landed", "committed", "deployed", "released",
  "based", "rebased", "branched", "created", "closed", "fixed", "checked",
];

/**
 * How many places in `text` read as a word that needs an object followed by
 * something that cannot be one ("on and", "the is", "for before", "is;"), or
 * a sentence or clause that starts on a word that needs something before it
 * ("is waiting", "and tests pass", "; for details"). Compared before and after cleaning: only new
 * holes count.
 */
function holeCount(text: string): number {
  const words = text.split(/\s+/).filter(Boolean);
  let holes = 0;
  words.forEach((raw, i) => {
    const w = trimWord(raw).toLowerCase();
    const punctAfter = /[,;:)]$/.test(raw);
    const nextWord = words[i + 1];
    const next = nextWord === undefined ? null : trimWord(nextWord).toLowerCase();
    const nextIs = (list: string[]) => next !== null && list.includes(next);
    const needsObject = PREPOSITIONS.includes(w) || ARTICLES.includes(w);
    if (
      (needsObject &&
        (punctAfter || next === null || nextIs(PREPOSITIONS) || nextIs(CONJUNCTIONS) || nextIs(CLAUSE_STARTERS) || nextIs(COPULAS))) ||
      (COPULAS.includes(w) && (i === 0 || punctAfter || next === null || nextIs(CONJUNCTIONS))) ||
      ((i === 0 || /;$/.test(words[i - 1] as string)) &&
        (PREPOSITIONS.includes(w) || CONJUNCTIONS.includes(w) || w === "which" || w === "that")) ||
      (OBJECT_VERBS.includes(w) && (nextIs(CONJUNCTIONS) || nextIs(["for"])))
    ) {
      holes += 1;
    }
  });
  return holes;
}

// ---- Sentences --------------------------------------------------------------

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

const CJK_PAREN = /\s*[(（]([^()（）]*)[)）]/g;
const CJK_LABEL_START = new RegExp(`^\\s*${LABEL_RUN}\\s*[:：,，]?\\s*`);
const CJK_LABEL_END = new RegExp(`\\s*[:：,，]?\\s*${LABEL_RUN}\\s*$`);

/** In a sentence with CJK text: only a bracket holding nothing but references, and a label run at the very start or end. */
function cleanCjk(body: string): string {
  // Two labels in one sentence ("PR 12和PR 13") leave a join word behind: kept as written.
  const single = (body.match(LABEL_RUN_RE) ?? []).length === 1;
  const out = body
    .replace(CJK_PAREN, (all: string, inner: string) => (/[\p{L}\p{N}]/u.test(removeRefs(inner)) ? all : ""))
    .replace(CJK_LABEL_START, (all) => (single ? "" : all))
    .replace(CJK_LABEL_END, (all) => (single ? "" : all));
  return out === body ? body : tidy(out);
}

/** A label run joined by "and" or "&" to other content: one item of a list, so the sentence stays. */
function labelIsListItem(body: string): boolean {
  for (const m of body.matchAll(LABEL_RUN_RE)) {
    const end = (m.index ?? 0) + m[0].length;
    if (/^\s*(?:,\s*)?(?:and|&|\+)\s+(?![a-z]+ed\b)\S/i.test(body.slice(end))) return true;
    if (/\S\s*(?:,\s*)?(?:and|&|\+)\s+$/i.test(body.slice(0, m.index ?? 0))) return true;
  }
  return false;
}

/** A clause (sentence start, after ";" or ":", or inside "(") whose first word went and now starts in lowercase has lost its subject. */
function lostSubject(body: string): boolean {
  return body.split(/(?<=[;:])(?=\s)|(?<=\()/).some((clause) => {
    const original = trimWord(clause.trim().split(/\s+/)[0] ?? "");
    const cleaned = tidy(dropEmptyClauses(removeRefs(clause.trim())));
    const first = trimWord(cleaned.split(/\s+/)[0] ?? "");
    const letter = first[0] ?? "";
    return cleaned !== "" && first !== original && letter !== "" && letter !== letter.toUpperCase();
  });
}

function cleanSentence(body: string): string {
  const original = shortenPaths(body.trim());
  if (CJK.test(body)) return shortenPaths(cleanCjk(body.trim())) || original;
  const removed = removeRefs(body.trim());
  if (removed === body.trim()) return original;
  const cleaned = shortenPaths(tidy(dropEmptyClauses(removed)));
  // Cleaning that would leave nothing keeps the line as written.
  if (cleaned.trim() === "") return original;
  // A line that would now open on a bracket has lost what the bracket was about.
  if (cleaned.trimStart().startsWith("(") && !body.trim().startsWith("(")) return original;
  // "merge A first" means nothing once "PR A" is gone: the sentence stays.
  if (/\bPR\s+[A-Z]\b/.test(body) && /\b[A-HJ-Z]\b/.test(body.replace(LABEL_RUN_RE, ""))) return original;
  // A clause that lost its subject, or one item of a list: the sentence stays.
  if (lostSubject(body.trim()) || labelIsListItem(body)) return original;
  // The writer's own holes do not count, and a label like "PR A" is not an article.
  return holeCount(cleaned) > holeCount(body.replace(LABEL_RUN_RE, "REF")) ? original : cleaned;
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
 * name, and the references an AI tool wrote into its hand-off (PR numbers,
 * commit ids, branch, worktree and session names) are taken out with the
 * small lead-in that pointed at them. Display only; the Brief text itself is
 * never changed (UX-SPACE-2). With `firstSentenceOnly`, an item the night has
 * not rewritten yet keeps just its first sentence, the way UX-SPACE-2 says it
 * shows.
 */
export function readableBriefText(text: string, firstSentenceOnly = false): string {
  const out = cleanSentences(text);
  // Clean first, then take the first sentence: an id is never half kept.
  return firstSentenceOnly ? cutAtWord((out.split(SENTENCE_END)[0] ?? out).trim(), FALLBACK_MAX) : out;
}

/** Where the work stands, until the night writes it in plain words (UX-SPACE-1): the first two sentences, cleaned, as `plain_summary` in brief_text.rs. */
export function readableBriefSummary(text: string): string {
  return cleanSentences(text, 2);
}

const HEADING = /^#{1,6}\s+/;
const LIST_MARK = /^(?:[-*•]|[0-9]+[.)])\s+/;

/**
 * AI tools often write a summary as lines or bullets. It is shown as running
 * text, so a line becomes its own sentence; a heading only names what follows
 * and goes. A line that starts in lowercase carries on the one before it (a
 * wrapped line). Keep in step with `join_lines` in brief_text.rs.
 */
function joinLines(text: string): string {
  let lines = text.split("\n").map((line) => line.trim()).filter((line) => line !== "");
  if (lines.length < 2) return text;
  if (lines.some((line) => !HEADING.test(line))) lines = lines.filter((line) => !HEADING.test(line));
  let out = "";
  for (const raw of lines) {
    const line = raw.replace(LIST_MARK, "").replace(HEADING, "");
    const last = Array.from(out.replace(/["')”’]+$/, "")).pop();
    if (last !== undefined) {
      if ("。！？：；，、".includes(last)) out += "";
      else if (".!?:;,".includes(last)) out += " ";
      else if (!LIST_MARK.test(raw) && /^[a-z]/.test(line)) out += " ";
      else out += CJK.test(last) ? "。" : ". ";
    }
    out += line;
  }
  return out;
}

/** The first `count` sentences of `text`, cleaned. */
function cleanSentences(text: string, count = Infinity): string {
  const input = joinLines(text).replace(/[ \t]?\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, "");
  let out = "";
  let kept = 0;
  for (const [body, term, after] of sentences(input)) {
    if (kept === count) break;
    const cleaned = cleanSentence(body);
    if (cleaned.trim() === "") continue;
    kept += 1;
    out += cleaned + term;
    if (after === "" && term !== "" && !"。！？".includes(term)) out += " ";
    out += after;
  }
  return out.trim();
}

/** The longest an unrewritten item shows; keep in step with the 80 the daemon passes to `plain_fallback`. */
export const FALLBACK_MAX = 80;

/** Cut at a word boundary to `max` characters with an ellipsis, as `plain_fallback` does. */
function cutAtWord(sentence: string, max: number): string {
  const chars = Array.from(sentence);
  if (chars.length <= max) return sentence;
  let cut = chars.slice(0, max).join("");
  const at = cut.search(/\s\S*$/);
  if (at > Math.floor(max / 2)) cut = cut.slice(0, at);
  return `${trimDangling(cut)}…`;
}

/** Words a cut line must not end on; keep in step with `DANGLING` in brief_text.rs. */
const DANGLING = new Set("pr prs issue the a an of in on at to for with and or via see from by".split(" "));

/** After a cut: drop trailing punctuation, open brackets and dangling words. */
function trimDangling(cut: string): string {
  let s = cut;
  for (;;) {
    s = s.replace(/[ ,;:.\-(\[{（]+$/, "");
    const m = /\s(\S+)$/.exec(s);
    if (m && DANGLING.has(m[1].toLowerCase())) s = s.slice(0, m.index);
    else return s;
  }
}
