// SPDX-License-Identifier: AGPL-3.0-only
import remarkGfm from "remark-gfm";
import remarkParse from "remark-parse";
import { unified } from "unified";

/**
 * A page change cut into the page's own top-level blocks, in reading order.
 *
 * Blocks are matched on their exact source. Between two matches, the blocks
 * that left come first and the blocks that arrived follow, each in its own
 * version's order; nothing guesses which old block became which new one. A
 * block that left or arrived holding only whitespace is spacing, like blank
 * lines between blocks: it is not diffed.
 */

/** An unchanged run this long or longer is worth folding behind a click. */
export const MIN_FOLDED_UNCHANGED_BLOCKS = 3;

/** One character that can't be seen: whitespace, any Unicode space, or a format character
 * such as a zero-width space, a joiner, a byte order mark or a bidi mark. */
const INVISIBLE = String.raw`[\p{Cf}\p{Z}\s]`;

/** Runs that would hide in marked text: two or more plain spaces, or invisible characters
 * other than a single plain space or line break. */
const UNUSUAL_RUNS = new RegExp(String.raw`( {2,}|(?:(?![ \n])${INVISIBLE})+)`, "u");

// A joiner between two pictographs (the first may carry a variation selector or skin tone)
// is part of an emoji. Checked in code: a lookbehind breaks on WebKit before Safari 16.4.
const PICTOGRAPH_END = /\p{Extended_Pictographic}[\uFE0F\u{1F3FB}-\u{1F3FF}]?$/u;
const PICTOGRAPH_START = /^\p{Extended_Pictographic}/u;

/** Text cut around its unusual runs: even parts show as written, odd parts are the runs.
 * A joiner inside an emoji stays in the text, so the emoji stays whole. */
export function unusualRuns(text: string): string[] {
  const parts = text.split(UNUSUAL_RUNS);
  const out = [parts[0]];
  for (let i = 1; i < parts.length; i += 2) {
    const [run, next] = [parts[i], parts[i + 1]];
    // Test the text part just before the run, not the merged tail, so a long row of emoji stays linear.
    if (run === "\u200D" && PICTOGRAPH_END.test(parts[i - 1].slice(-4)) && PICTOGRAPH_START.test(next)) out[out.length - 1] += run + next;
    else out.push(run, next);
  }
  return out;
}

/** Text made only of characters that can't be seen. */
const ONLY_INVISIBLE = new RegExp(String.raw`^${INVISIBLE}*$`, "u");
export const spacingOnly = (text: string) => ONLY_INVISIBLE.test(text);

/** Past this many removed plus added blocks, the change shows as the whole
 * page, which keeps the search bounded on a page rewritten end to end. */
const MAX_EDITS = 2000;

export interface ChangedBlock {
  source: string;
  /** The Markdown kind of block, such as `paragraph` or `table`; `page` for the whole page shown as one. */
  type: string;
}

export type PageChangeSegment =
  | { kind: "unchanged"; blocks: string[]; count: number }
  | { kind: "removed"; block: ChangedBlock }
  | { kind: "added"; block: ChangedBlock }
  /** The text changed, but only in spacing no block holds, such as blank lines between blocks. */
  | { kind: "spacing" };

const parser = unified().use(remarkParse).use(remarkGfm);

// The parser drops leading BOMs, which would shift every slice.
function normalize(markdown: string): string {
  return markdown.replace(/^\uFEFF+/, "").replace(/\r\n?/g, "\n");
}

/** The page's top-level blocks, or null when it can't be split cleanly. */
function splitPage(markdown: string): ChangedBlock[] | null {
  const text = normalize(markdown);
  const blocks: ChangedBlock[] = [];
  let previousEnd = 0;
  try {
    for (const node of parser.parse(text).children) {
      const start = node.position?.start.offset;
      const end = node.position?.end.offset;
      if (start == null || end == null) return null;
      // From the start of its line, so a change to its indentation still counts.
      // Blank lines between blocks belong to none.
      const from = text.lastIndexOf("\n", start - 1) + 1;
      // Blocks that overlap can't be told apart cleanly.
      if (from < previousEnd) return null;
      previousEnd = end;
      blocks.push({ source: text.slice(from, end), type: node.type });
    }
  } catch {
    // Very deep nesting can overflow the parser; show the whole page as text.
    return null;
  }
  return blocks;
}

/** Matched block pairs of a shortest edit script (Myers' O(ND) diff), or null
 * when it needs more than MAX_EDITS removed and added blocks. */
function matchBlocks(a: string[], b: string[]): [number, number][] | null {
  const n = a.length;
  const m = b.length;
  const max = Math.min(n + m, MAX_EDITS);
  const offset = max + 1;
  const v = new Int32Array(2 * max + 3);
  // trace[d] holds diagonals -d..d as they stood before round d.
  const trace: Int32Array[] = [];
  for (let d = 0; d <= max; d++) {
    trace.push(v.slice(offset - d, offset + d + 1));
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && v[offset + k - 1] < v[offset + k + 1]) ? v[offset + k + 1] : v[offset + k - 1] + 1;
      let y = x - k;
      while (x < n && y < m && a[x] === b[y]) {
        x++;
        y++;
      }
      v[offset + k] = x;
      if (x >= n && y >= m) return backtrack(trace, n, m);
    }
  }
  return null;
}

function backtrack(trace: Int32Array[], n: number, m: number): [number, number][] {
  const pairs: [number, number][] = [];
  let x = n;
  let y = m;
  for (let d = trace.length - 1; d >= 0; d--) {
    const v = (k: number) => trace[d][k + d];
    const k = x - y;
    const prevK = k === -d || (k !== d && v(k - 1) < v(k + 1)) ? k + 1 : k - 1;
    const prevX = d > 0 ? v(prevK) : 0;
    const prevY = d > 0 ? prevX - prevK : 0;
    while (x > prevX && y > prevY) pairs.push([--x, --y]);
    x = prevX;
    y = prevY;
  }
  return pairs.reverse();
}

/** The change from `before` to `after`, as unchanged runs, removed blocks and
 * added blocks in reading order. */
export function pageChangeSegments(before: string, after: string): PageChangeSegment[] {
  // Blocks of only whitespace are spacing: left out before matching, so moving one changes nothing else.
  const a = splitPage(before)?.filter((block) => !spacingOnly(block.source));
  const b = splitPage(after)?.filter((block) => !spacingOnly(block.source));
  const pairs = a && b ? matchBlocks(a.map((block) => block.source), b.map((block) => block.source)) : null;
  const segments = a && b && pairs ? blockSegments(a, b, pairs) : null;
  // A page that can't be split, or a change past MAX_EDITS, shows as the whole page on both sides.
  const whole = (kind: "removed" | "added", text: string): PageChangeSegment[] =>
    spacingOnly(text) ? [] : [{ kind, block: { source: normalize(text), type: "page" } }];
  const shown = segments ?? [...whole("removed", before), ...whole("added", after)];
  // Spacing isn't diffed: when nothing else changed, the change says only that spacing did.
  if (normalize(before) !== normalize(after) && shown.every((s) => s.kind === "unchanged")) return [{ kind: "spacing" }];
  return shown;
}


function blockSegments(a: ChangedBlock[], b: ChangedBlock[], pairs: [number, number][]): PageChangeSegment[] {
  const segments: PageChangeSegment[] = [];
  let i = 0;
  let j = 0;
  const changes = (iEnd: number, jEnd: number) => {
    while (i < iEnd) segments.push({ kind: "removed", block: a[i++] });
    while (j < jEnd) segments.push({ kind: "added", block: b[j++] });
  };
  for (const [ai, bj] of pairs) {
    changes(ai, bj);
    const last = segments[segments.length - 1];
    if (last?.kind === "unchanged") {
      last.blocks.push(b[bj].source);
      last.count++;
    } else segments.push({ kind: "unchanged", blocks: [b[bj].source], count: 1 });
    i = ai + 1;
    j = bj + 1;
  }
  changes(a.length, b.length);
  return segments;
}
