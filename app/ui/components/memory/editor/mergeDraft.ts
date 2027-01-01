// SPDX-License-Identifier: AGPL-3.0-only
// A page can change elsewhere (an AI tool, another tab) while someone types in
// it here. When the two changed different paragraphs there is nothing to
// choose between: this finds the edits that bring the other change into the
// draft. Changes that meet are left to the person.
import { diffTokens, MAX_DIFF_CELLS } from "../../../lib/wordDiff";
import type { TextEdit } from "../pages/renameLinkRewrite";

/** Lines `from` to `to` of the starting text became `lines`. */
interface Hunk {
  readonly from: number;
  readonly to: number;
  readonly lines: readonly string[];
}

/** Lines with their line break, so joining them gives the text back. */
const linesOf = (text: string): string[] => text.match(/[^\n]*\n|[^\n]+$/g) ?? [];

function hunks(before: readonly string[], after: readonly string[]): Hunk[] | null {
  let start = 0;
  while (start < before.length && start < after.length && before[start] === after[start]) start += 1;
  let end = 0;
  while (
    end < before.length - start && end < after.length - start &&
    before[before.length - 1 - end] === after[after.length - 1 - end]
  ) end += 1;
  const a = before.slice(start, before.length - end);
  const b = after.slice(start, after.length - end);
  if (a.length * b.length > MAX_DIFF_CELLS) return null;
  const found: Hunk[] = [];
  let at = start;
  let open: { from: number; lines: string[] } | null = null;
  const close = () => {
    if (open) found.push({ from: open.from, to: at, lines: open.lines });
    open = null;
  };
  for (const { kind, token } of diffTokens(a, b, (line) => line)) {
    if (kind === "same") { close(); at += 1; continue; }
    open ??= { from: at, lines: [] };
    if (kind === "del") at += 1;
    else open.lines.push(token);
  }
  close();
  return found;
}

/** Where each line with words of the starting text went, or that it is gone. */
function keptLines(before: readonly string[], change: readonly Hunk[]): string {
  const kept: number[] = [];
  let at = 0;
  let shift = 0;
  const keep = (to: number) => { for (; at < to; at += 1) if (before[at].trim()) kept.push(at, at + shift); };
  for (const { from, to, lines } of change) {
    keep(from);
    at = to;
    shift += lines.length - (to - from);
  }
  keep(before.length);
  return kept.join();
}

/**
 * The change from `before` to `after`, and when a line with words appears twice
 * and could have moved otherwise, also as read from the end.
 */
function readings(before: readonly string[], after: readonly string[]): Hunk[][] | null {
  const first = hunks(before, after);
  const reversed = first && hunks([...before].reverse(), [...after].reverse());
  if (!reversed) return null;
  const other = reversed.reverse().map(({ from, to, lines }) =>
    ({ from: before.length - to, to: before.length - from, lines: [...lines].reverse() }));
  return keptLines(before, first) === keptLines(before, other) ? [first] : [first, other];
}

/**
 * Whether a paragraph, list item or heading ends before each line, so a change
 * to one side of it leaves the other side's sentence whole. A code block is one
 * piece, blank lines and all, whether fenced or indented.
 */
function boundaries(lines: readonly string[]): boolean[] {
  const blank = (line: string | undefined) => line === undefined || line.trim() === "";
  const rule = /^\s*([-*_])(\s*\1){2,}\s*$/;
  const item = (line: string) => /^\s*([-*+]|\d+[.)])\s/.test(line) && !rule.test(line);
  // Indented code starts after anything but a line of a paragraph.
  const opensCode = (line: string | undefined) =>
    line === undefined || blank(line) || rule.test(line) || /^(#{1,6}\s|\s*(`{3,}|~{3,}))/.test(line);
  const indented = (line: string | undefined) => line !== undefined && /^( {4}|\t)/.test(line) && !blank(line);
  const nextWords: (string | undefined)[] = [];
  for (let index = lines.length - 1, words: string | undefined; index >= 0; index -= 1) {
    nextWords[index] = words;
    if (!blank(lines[index])) words = lines[index];
  }
  const between = [true];
  let fence: string | null = null;
  let inList = false;
  let inCode = false;
  lines.forEach((line, index) => {
    if (item(line) && !inCode) inList = true;
    else if (!blank(line) && !/^\s/.test(line)) inList = false;
    if (!blank(line)) inCode = indented(line) && !inList && (inCode || opensCode(lines[index - 1]));
    const mark = /^\s*(`{3,}|~{3,})/.exec(line)?.[1] ?? null;
    if (fence !== null) {
      if (mark?.startsWith(fence) && line.trim() === mark) fence = null;
      else { between.push(false); return; }
    } else if (mark !== null) {
      fence = mark;
      between.push(false);
      return;
    }
    if (inCode && indented(nextWords[index])) { between.push(false); return; }
    const next = lines[index + 1];
    between.push(blank(line) || blank(next) || /^\s*([-*+]|\d+[.)]|#{1,6})\s/.test(next) || /^#{1,6}\s/.test(line));
  });
  between[lines.length] = true;
  return between;
}

/**
 * The edits that carry the change from `base` to `theirs` into `mine`, or null
 * when both changed the same or neighbouring pieces, so that no paragraph is
 * ever put together from two people's words. Null too when a line that appears
 * twice leaves open where a change belongs and the places give different text.
 */
export function mergeEdits(base: string, theirs: string, mine: string): TextEdit[] | null {
  if (mine === theirs) return [];
  const baseLines = linesOf(base);
  const mineLines = linesOf(mine);
  const own = readings(baseLines, mineLines);
  const their = readings(baseLines, linesOf(theirs));
  if (!own || !their) return null;
  const joins = their.flatMap((one) => own.map((other) => join(baseLines, mineLines, one, other)));
  const [first] = joins;
  return first && joins.every((one) => one?.text === first.text) ? first.edits : null;
}

function join(
  baseLines: readonly string[], mineLines: readonly string[], their: readonly Hunk[], own: readonly Hunk[],
): { edits: TextEdit[]; text: string } | null {
  const between = boundaries(baseLines);
  const whole = ({ from, to }: Hunk) => {
    while (!between[from]) from -= 1;
    while (!between[to]) to += 1;
    return { from, to };
  };
  const ownWhole = own.map(whole);
  const offsets = [0];
  for (const line of mineLines) offsets.push(offsets[offsets.length - 1] + line.length);
  const edits: TextEdit[] = [];
  for (const hunk of their) {
    const piece = whole(hunk);
    if (ownWhole.some((other) => other.from <= piece.to && piece.from <= other.to)) return null;
    const shift = own.reduce((sum, other) =>
      other.to < hunk.from ? sum + other.lines.length - (other.to - other.from) : sum, 0);
    edits.push({ from: offsets[hunk.from + shift], to: offsets[hunk.to + shift], insert: hunk.lines.join("") });
  }
  const changes = [...own.map(hunk => ({ ...hunk, mine: true })), ...their.map(hunk => ({ ...hunk, mine: false }))]
    .sort((a, b) => a.from - b.from || a.to - b.to);
  const joined: string[] = [];
  const gaps: [number, number][] = [];
  let at = 0;
  // The last change that left words, past any that only took some away.
  let last: { mine: boolean; end: number } | null = null;
  for (const hunk of changes) {
    while (at < hunk.from) joined.push(baseLines[at++]);
    const wrote = hunk.lines.some(line => line.trim());
    if (wrote && last && last.mine !== hunk.mine) gaps.push([last.end, joined.length]);
    joined.push(...hunk.lines);
    if (wrote) last = { mine: hunk.mine, end: joined.length };
    at = hunk.to;
  }
  while (at < baseLines.length) joined.push(baseLines[at++]);
  const after = boundaries(joined);
  if (gaps.some(([from, to]) => !after.slice(from, to + 1).includes(true))) return null;
  return { edits, text: joined.join("") };
}
