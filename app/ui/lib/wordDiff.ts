// SPDX-License-Identifier: AGPL-3.0-only

/** One run of a word-level diff. `text` preserves the original whitespace. */
export interface DiffSegment {
  kind: "same" | "del" | "ins";
  text: string;
}

/** Tokens are a word plus its leading whitespace, so joins reproduce the input. */
function tokenize(text: string): string[] {
  return text.match(/\s*\S+/g) ?? [];
}

/** One token of a diff between two token lists. */
export interface TokenEdit<T> {
  kind: DiffSegment["kind"];
  token: T;
}

/**
 * LCS diff between two token lists, matching tokens with equal keys; at a
 * divergence, deletions come first, then insertions. The caller bounds the
 * size: the table is n·m cells.
 */
export function diffTokens<T>(a: T[], b: T[], key: (token: T) => string): TokenEdit<T>[] {
  const n = a.length;
  const m = b.length;
  const lcs: number[][] = Array.from({ length: n + 1 }, () =>
    new Array<number>(m + 1).fill(0),
  );
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      lcs[i][j] =
        key(a[i]) === key(b[j])
          ? lcs[i + 1][j + 1] + 1
          : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
    }
  }

  const out: TokenEdit<T>[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (key(a[i]) === key(b[j])) {
      out.push({ kind: "same", token: a[i] });
      i++;
      j++;
    } else if (lcs[i + 1][j] >= lcs[i][j + 1]) {
      out.push({ kind: "del", token: a[i++] });
    } else {
      out.push({ kind: "ins", token: b[j++] });
    }
  }
  while (i < n) out.push({ kind: "del", token: a[i++] });
  while (j < m) out.push({ kind: "ins", token: b[j++] });
  return out;
}

/** Past this many table cells a diff shows as a whole-string replace. */
export const MAX_DIFF_CELLS = 1_000_000;

/**
 * Word-level LCS diff between two strings. By default whitespace-only changes
 * are treated as equal; segment order at a divergence is deletions first, then
 * insertions. A `key` that keeps whitespace makes every token match exactly.
 */
export function diffWords(
  before: string,
  after: string,
  split: (text: string) => string[] = tokenize,
  key: (token: string) => string = (token) => token.trim(),
): DiffSegment[] {
  const a = split(before);
  const b = split(after);
  const out: DiffSegment[] = [];
  // ponytail: O(n·m) table is fine for memory-sized text; past ~1M cells fall
  // back to whole-string replace rather than allocating a huge matrix.
  if (a.length * b.length > MAX_DIFF_CELLS) {
    if (before) out.push({ kind: "del", text: before });
    if (after) out.push({ kind: "ins", text: after });
    return out;
  }
  for (const { kind, token } of diffTokens(a, b, key)) {
    if (!token) continue;
    const last = out[out.length - 1];
    if (last && last.kind === kind) last.text += token;
    else out.push({ kind, text: token });
  }
  return out;
}

/** Word counts for the added / removed runs of a diff. */
export function diffWordCounts(segments: DiffSegment[]): {
  added: number;
  removed: number;
} {
  let added = 0;
  let removed = 0;
  for (const segment of segments) {
    const words = segment.text.trim().split(/\s+/).filter(Boolean).length;
    if (segment.kind === "ins") added += words;
    if (segment.kind === "del") removed += words;
  }
  return { added, removed };
}
