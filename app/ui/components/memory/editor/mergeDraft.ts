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

/**
 * Whether a paragraph, list item or heading ends before each line, so a change
 * to one side of it leaves the other side's sentence whole. A code block is one
 * piece, blank lines and all.
 */
function boundaries(lines: readonly string[]): boolean[] {
  const blank = (line: string | undefined) => line === undefined || line.trim() === "";
  const between = [true];
  let fence: string | null = null;
  lines.forEach((line, index) => {
    const mark = /^\s*(`{3,}|~{3,})/.exec(line)?.[1] ?? null;
    if (fence !== null) {
      if (mark?.startsWith(fence) && line.trim() === mark) fence = null;
      else { between.push(false); return; }
    } else if (mark !== null) {
      fence = mark;
      between.push(false);
      return;
    }
    const next = lines[index + 1];
    between.push(blank(line) || blank(next) || /^\s*([-*+]|\d+[.)]|#{1,6})\s/.test(next) || /^#{1,6}\s/.test(line));
  });
  between[lines.length] = true;
  return between;
}

/**
 * The edits that carry the change from `base` to `theirs` into `mine`, or null
 * when both changed the same or neighbouring pieces, so that no paragraph is
 * ever put together from two people's words.
 */
export function mergeEdits(base: string, theirs: string, mine: string): TextEdit[] | null {
  if (mine === theirs) return [];
  const baseLines = linesOf(base);
  const mineLines = linesOf(mine);
  const theirLines = linesOf(theirs);
  const their = hunks(baseLines, theirLines);
  const own = hunks(baseLines, mineLines);
  if (!their || !own) return null;
  const between = boundaries(baseLines);
  const whole = (changes: Hunk[], changed: string[]) => {
    const edges = boundaries(changed);
    let shift = 0;
    return changes.map(({ from, to, lines }) => {
      const at = from + shift;
      shift += lines.length - (to - from);
      // An insertion can join a paragraph across a former boundary.
      if (from === to) {
        if (!edges[at]) from -= 1;
        if (!edges[at + lines.length]) to += 1;
      }
      while (!between[from]) from -= 1;
      while (!between[to]) to += 1;
      return { from, to };
    });
  };
  const ownWhole = whole(own, mineLines);
  const theirWhole = whole(their, theirLines);
  const offsets = [0];
  for (const line of mineLines) offsets.push(offsets[offsets.length - 1] + line.length);
  const edits: TextEdit[] = [];
  for (const [index, hunk] of their.entries()) {
    const piece = theirWhole[index];
    if (ownWhole.some((other) => other.from <= piece.to && piece.from <= other.to)) return null;
    const shift = own.reduce((sum, other) =>
      other.to < hunk.from ? sum + other.lines.length - (other.to - other.from) : sum, 0);
    edits.push({ from: offsets[hunk.from + shift], to: offsets[hunk.to + shift], insert: hunk.lines.join("") });
  }
  return edits;
}
