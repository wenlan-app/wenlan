// SPDX-License-Identifier: AGPL-3.0-only
import type { Nodes } from "mdast";
import remarkGfm from "remark-gfm";
import remarkParse from "remark-parse";
import { unified } from "unified";
import { lcsPairs } from "./markdownDiff";

/**
 * A page change cut into the page's own top-level blocks, in reading order.
 *
 * Blocks are matched on their exact source. Between two matches, the blocks
 * that left come first and the blocks that arrived follow, each in its own
 * version's order; nothing guesses which old block became which new one. A
 * changed block says whether it is safe to show formatted (`rendered`) or
 * should show its word diff instead (`fallback`).
 */

/** An unchanged run this long or longer is worth folding behind a click. */
export const MIN_FOLDED_UNCHANGED_BLOCKS = 3;

/** Past this many before-by-after block pairs, match only the blocks that
 * occur once on each side, so a long page does not build a huge table. */
const FULL_MATCH_LIMIT = 250_000;

/** How many times a gap between unique matches is matched again on its own.
 * Each round can uncover only a few new unique blocks on a crafted page, so
 * past this the gap stays removed and added instead of recursing on. */
const MAX_GAP_DEPTH = 32;

export type BlockDisplay = "rendered" | "fallback";

export interface ChangedBlock {
  source: string;
  display: BlockDisplay;
}

export type PageChangeSegment =
  | { kind: "unchanged"; blocks: string[]; count: number }
  | { kind: "removed"; block: ChangedBlock }
  | { kind: "added"; block: ChangedBlock };

const parser = unified().use(remarkParse).use(remarkGfm);

/** Only plain prose shows formatted: headings, paragraphs, lists without
 * checkboxes and quotes, holding text, emphasis, bold, strikethrough, inline
 * code and line breaks. Anything else (links, tables, code, HTML, images,
 * definitions, unknown syntax) falls back. */
function renders(node: Nodes): boolean {
  if (!node.position) return false;
  switch (node.type) {
    case "text":
    case "inlineCode":
    case "break":
      return true;
    case "listItem":
      if (node.checked != null) return false;
      return node.children.every(renders);
    case "heading":
    case "paragraph":
    case "blockquote":
    case "list":
    case "emphasis":
    case "strong":
    case "delete":
      return node.children.every(renders);
    default:
      return false;
  }
}

// The parser drops leading BOMs, which would shift every slice.
function normalize(markdown: string): string {
  return markdown.replace(/^\uFEFF+/, "").replace(/\r\n?/g, "\n");
}

function splitPage(markdown: string): ChangedBlock[] {
  const text = normalize(markdown);
  const whole: ChangedBlock[] = text.trim() ? [{ source: text, display: "fallback" }] : [];
  const blocks: ChangedBlock[] = [];
  let previousEnd = 0;
  try {
    for (const node of parser.parse(text).children) {
      const start = node.position?.start.offset;
      const end = node.position?.end.offset;
      if (start == null || end == null) return whole;
      // From the start of its line, so a change to its indentation still counts.
      const from = text.lastIndexOf("\n", start - 1) + 1;
      // Blocks that overlap can't be told apart cleanly.
      if (from < previousEnd) return whole;
      previousEnd = end;
      blocks.push({ source: text.slice(from, end), display: renders(node) ? "rendered" : "fallback" });
    }
  } catch {
    // Very deep nesting can overflow the parser; show the whole page as text.
    return whole;
  }
  return blocks;
}

/** Blocks found exactly once on each side, kept to the longest run that is in
 * order on both sides. */
function uniqueOrderedMatches(a: string[], b: string[]): [number, number][] {
  const seen = new Map<string, { inA: number; inB: number; at: number }>();
  for (const x of a) {
    const entry = seen.get(x) ?? { inA: 0, inB: 0, at: -1 };
    entry.inA++;
    seen.set(x, entry);
  }
  b.forEach((y, j) => {
    const entry = seen.get(y);
    if (entry) {
      entry.inB++;
      entry.at = j;
    }
  });
  const candidates: [number, number][] = [];
  a.forEach((x, i) => {
    const entry = seen.get(x)!;
    if (entry.inA === 1 && entry.inB === 1) candidates.push([i, entry.at]);
  });
  // Longest increasing run of `b` positions (patience sorting).
  const tails: number[] = [];
  const previous: number[] = [];
  candidates.forEach(([, j], k) => {
    let lo = 0;
    let hi = tails.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (candidates[tails[mid]][1] < j) lo = mid + 1;
      else hi = mid;
    }
    previous[k] = lo > 0 ? tails[lo - 1] : -1;
    tails[lo] = k;
  });
  const out: [number, number][] = [];
  for (let k = tails.length ? tails[tails.length - 1] : -1; k >= 0; k = previous[k]) out.push(candidates[k]);
  return out.reverse();
}

function matchBlocks(a: string[], b: string[], depth = 0): [number, number][] {
  if (a.length * b.length <= FULL_MATCH_LIMIT) return lcsPairs(a, b, (x, y) => x === y);
  if (depth >= MAX_GAP_DEPTH) return [];
  const anchors = uniqueOrderedMatches(a, b);
  if (!anchors.length) return [];
  const pairs: [number, number][] = [];
  let i = 0;
  let j = 0;
  const gap = (iEnd: number, jEnd: number) => {
    for (const [x, y] of matchBlocks(a.slice(i, iEnd), b.slice(j, jEnd), depth + 1)) pairs.push([i + x, j + y]);
  };
  for (const [ai, bj] of anchors) {
    gap(ai, bj);
    pairs.push([ai, bj]);
    i = ai + 1;
    j = bj + 1;
  }
  gap(a.length, b.length);
  return pairs;
}

/** The change from `before` to `after`, as unchanged runs, removed blocks and
 * added blocks in reading order. */
export function pageChangeSegments(before: string, after: string): PageChangeSegment[] {
  const segments = blockSegments(before, after);
  // Any edit the blocks missed, such as an extra blank line, shows as the whole page.
  if (normalize(before) !== normalize(after) && segments.every((s) => s.kind === "unchanged")) {
    const whole = (text: string): ChangedBlock => ({ source: normalize(text), display: "fallback" });
    return [
      { kind: "removed", block: whole(before) },
      { kind: "added", block: whole(after) },
    ];
  }
  return segments;
}

function blockSegments(before: string, after: string): PageChangeSegment[] {
  const a = splitPage(before);
  const b = splitPage(after);
  let head = 0;
  while (head < a.length && head < b.length && a[head].source === b[head].source) head++;
  let tail = 0;
  while (
    tail < a.length - head &&
    tail < b.length - head &&
    a[a.length - 1 - tail].source === b[b.length - 1 - tail].source
  )
    tail++;
  const source = (block: ChangedBlock) => block.source;
  const middle = matchBlocks(a.slice(head, a.length - tail).map(source), b.slice(head, b.length - tail).map(source));
  const pairs: [number, number][] = [];
  for (let k = 0; k < head; k++) pairs.push([k, k]);
  for (const [x, y] of middle) pairs.push([head + x, head + y]);
  for (let k = tail; k > 0; k--) pairs.push([a.length - k, b.length - k]);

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
