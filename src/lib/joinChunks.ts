// SPDX-License-Identifier: AGPL-3.0-only

/** Longest overlap looked for between two neighbouring passages. */
const MAX_OVERLAP = 600;
/** Shorter repeats are as likely to be real text as an overlap. */
const MIN_OVERLAP = 12;
/** A cut can leave the tail of a word at the start of the next passage. */
const MAX_FRAGMENT = 12;

function overlapLength(previous: string, next: string): number {
  const most = Math.min(MAX_OVERLAP, previous.length, next.length);
  for (let length = most; length >= MIN_OVERLAP; length -= 1) {
    if (previous.endsWith(next.slice(0, length))) return length;
  }
  return 0;
}

/**
 * Passages of one document in order, as one text. The chunker lets neighbours
 * overlap, so the repeated stretch is kept once: the longest end of the
 * previous passage that starts the next. A cut can also leave a word's tail
 * (a stray "nt") ahead of the repeat, which goes with it. Passages that do not
 * overlap are separated by a blank line.
 */
export function joinChunks(chunks: string[]): string {
  let text = "";
  for (const raw of chunks) {
    if (!text) { text = raw; continue; }
    const previous = text.trimEnd();
    let joined: string | null = null;
    // Offsets to try: the passage as it is, then past a leading word fragment.
    const starts = [0];
    const fragment = /^\S{1,12}(?:\s+)/.exec(raw);
    if (fragment && fragment[0].trimEnd().length <= MAX_FRAGMENT) starts.push(fragment[0].length);
    for (const start of starts) {
      const next = raw.slice(start);
      const length = overlapLength(previous, next);
      if (length > 0) { joined = previous + next.slice(length); break; }
    }
    text = joined ?? `${text}\n\n${raw}`;
  }
  return text;
}
