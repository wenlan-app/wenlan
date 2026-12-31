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

const listItem = /^\s*([-*+]|\d+[.)])\s/;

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
    between.push(blank(line) || blank(next) || listItem.test(next) || /^\s*#{1,6}\s/.test(next) || /^#{1,6}\s/.test(line));
  });
  between[lines.length] = true;
  return between;
}

/**
 * The edits that carry the change from `base` to `theirs` into `mine`, or null
 * when both changed the same piece or their lines would meet, so no paragraph is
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
  const before = boundaries(baseLines);
  const whole = (changes: Hunk[], changed: string[], mine: boolean) => {
    const edges = boundaries(changed);
    let shift = 0;
    return changes.map(hunk => {
      const at = hunk.from + shift;
      shift += hunk.lines.length - (hunk.to - hunk.from);
      // Keep the attachment to a neighbour even if the other side deletes it.
      let start = edges[at] ? hunk.from : hunk.from - 1;
      let end = edges[at + hunk.lines.length] ? hunk.to : hunk.to + 1;
      while (!before[start]) start -= 1;
      while (!before[end]) end += 1;
      return { ...hunk, mine, start, end };
    });
  };
  const changes = [...whole(own, mineLines, true), ...whole(their, theirLines, false)]
    .sort((a, b) => a.from - b.from || a.to - b.to);
  const joined: string[] = [];
  const gaps: [number, number][] = [];
  const offsets = [0];
  for (const line of mineLines) offsets.push(offsets[offsets.length - 1] + line.length);
  const edits: TextEdit[] = [];
  let at = 0;
  let shift = 0;
  for (const [index, hunk] of changes.entries()) {
    const previous = changes[index - 1];
    if (hunk.from < at || (previous?.from === hunk.from && previous.to === hunk.to)) return null;
    if (previous && previous.mine !== hunk.mine) {
      if (previous.end > hunk.start) return null;
      // Keep the existing conflict for edits to neighbouring list items.
      if (previous.from < at && at === hunk.from && hunk.to > at &&
          listItem.test(baseLines[at - 1]) && listItem.test(baseLines[at])) return null;
      gaps.push([joined.length, joined.length + hunk.from - at]);
    }
    while (at < hunk.from) joined.push(baseLines[at++]);
    for (const line of hunk.lines) joined.push(line);
    at = hunk.to;
    if (hunk.mine) shift += hunk.lines.length - (hunk.to - hunk.from);
    else edits.push({ from: offsets[hunk.from + shift], to: offsets[hunk.to + shift], insert: hunk.lines.join("") });
  }
  while (at < baseLines.length) joined.push(baseLines[at++]);
  const after = boundaries(joined);
  if (gaps.some(([from, to]) => !after.slice(from, to + 1).includes(true))) return null;
  return edits;
}
