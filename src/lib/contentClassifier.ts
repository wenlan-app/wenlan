// SPDX-License-Identifier: AGPL-3.0-only

export type ContentShape =
  | "structured"
  | "key-value"
  | "list"
  | "mixed"
  | "prose"
  | "single-fact";

const KV_PATTERN = /^\s*[\w][\w\s]{0,30}:\s+\S/;
const PIPE_KV_PATTERN = /^\s*[\w][\w\s]{0,30}\s*\|\s*\S/;
const LIST_PATTERN = /^\s*(?:[-*]|\d+\.)\s+\S/;

function isKvLine(line: string): boolean {
  if (line.trimStart().startsWith("**")) return false;
  return KV_PATTERN.test(line) || PIPE_KV_PATTERN.test(line);
}

function isListLine(line: string): boolean {
  return LIST_PATTERN.test(line);
}

/** Keep real GFM table blocks together while normalizing legacy pipe fields. */
function gfmTableRows(lines: string[]): Set<number> {
  const cells = (line: string): string[] | null => {
    const trimmed = line.trim();
    if (!trimmed.includes("|")) return null;
    const inner = trimmed.replace(/^\|/, "").replace(/\|$/, "");
    const columns = inner.split("|").map((column) => column.trim());
    return columns.length >= 2 ? columns : null;
  };
  const protectedRows = new Set<number>();
  for (let index = 1; index < lines.length; index += 1) {
    const header = cells(lines[index - 1]);
    const separator = cells(lines[index]);
    if (!header || !separator || header.length !== separator.length ||
        !separator.every((column) => /^:?-{3,}:?$/.test(column))) continue;
    protectedRows.add(index - 1);
    protectedRows.add(index);
    let row = index + 1;
    while (row < lines.length && lines[row].trim() && cells(lines[row])) {
      protectedRows.add(row);
      row += 1;
    }
    index = row - 1;
  }
  return protectedRows;
}

/**
 * Pre-normalize single-line content into multi-line text so the classifier
 * can detect structure. Handles three patterns common in agent-generated memories:
 * pipe-delimited fields, inline numbering, and long unbroken prose.
 */
export function normalizeContent(text: string): string {
  // Normalize each line independently, then rejoin.
  // get_memory_detail concatenates chunks with \n, so each line may be
  // a long single-line chunk that needs its own normalization.
  if (text.includes("\n")) {
    const lines = text.split("\n");
    const tableRows = gfmTableRows(lines);
    return lines.map((line, index) => tableRows.has(index) ? line : normalizeLine(line)).join("\n");
  }
  return normalizeLine(text);
}

/** The items as list lines, or null unless the markers count 1, 2, 3…: text
 *  like "(Dec 11) … (v 12)" is prose, and splitting it cuts its preview. */
function splitNumbered(text: string, marker: RegExp): string | null {
  const [prefix, ...rest] = text.split(marker);
  if (rest.length < 4) return null;
  const lines = prefix.trim() ? [prefix.replace(/,\s*$/, "").trim()] : [];
  for (let i = 0; i < rest.length; i += 2) {
    if (Number(rest[i]) !== i / 2 + 1) return null;
    const item = rest[i + 1].replace(/,\s*$/, "").trim();
    if (item) lines.push("- " + item);
  }
  return lines.join("\n");
}

function normalizeLine(text: string): string {
  if (!text.trim()) return text;

  // Pipe-delimited: "key: val | key: val" or "key | val | key | val"
  // Require >=2 pipe characters to avoid splitting prose with a single |
  const pipeCount = (text.match(/\|/g) || []).length;
  if (pipeCount >= 2) {
    return text.split("|").map((s) => s.trim()).join("\n");
  }

  // Inline numbering: "(1) item, (2) item", then "1) item, 2) item".
  // The bare form excludes a ")" that closes an open "(": "(was Dec 1)", or a
  // rewritten citation link such as "[1](#citation:1)".
  const numbered = splitNumbered(text, /\((\d+)\)\s*/)
    ?? splitNumbered(text, /\b(\d+)\)(?<!\([^()]*\))\s*/);
  if (numbered) return numbered;

  // Long prose: >200 chars with no structure — insert paragraph breaks
  if (text.length > 200) {
    // Split on period + space + uppercase (sentence boundary), keeping the period
    const rawSentences = text.split(/(?<=\.)\s+(?=[A-Z])/);
    if (rawSentences.length >= 3) {
      const paragraphs: string[] = [];
      let current: string[] = [];
      for (const sentence of rawSentences) {
        current.push(sentence);
        if (current.join(" ").length > 100 && current.length >= 2) {
          paragraphs.push(current.join(" "));
          current = [];
        }
      }
      if (current.length > 0) {
        paragraphs.push(current.join(" "));
      }
      if (paragraphs.length > 1) {
        return paragraphs.join("\n\n");
      }
    }
  }

  return text;
}

export function classifyContent(
  text: string,
  structuredFields?: string | null
): ContentShape {
  if (structuredFields && structuredFields !== "{}") {
    try {
      const parsed = JSON.parse(structuredFields);
      if (typeof parsed === "object" && parsed !== null && Object.keys(parsed).length > 0) {
        return "structured";
      }
    } catch {
      // Not valid JSON, fall through
    }
  }

  const trimmed = text.trim();
  const lines = trimmed.split("\n").filter((l) => l.trim().length > 0);

  if (lines.length === 0) return "single-fact";

  const kvCount = lines.filter(isKvLine).length;
  const listCount = lines.filter(isListLine).length;
  const structuredCount = kvCount + listCount;
  const nonStructuredCount = lines.length - structuredCount;

  // Mixed: has structured lines (list/kv) AND unstructured prose lines
  if (structuredCount >= 2 && nonStructuredCount >= 1) return "mixed";

  if (kvCount >= 2 && kvCount / lines.length > 0.5) return "key-value";
  if (listCount >= 2 && listCount / lines.length > 0.5) return "list";

  if (trimmed.includes("\n\n") || trimmed.length > 200) return "prose";

  return "single-fact";
}

export function prepareForRender(
  text: string,
  shape: ContentShape
): string {
  if (shape === "structured" || shape === "list" || shape === "prose" || shape === "single-fact") {
    return text;
  }

  const lines = text.split("\n");
  const tableRows = gfmTableRows(lines);
  return lines
    .map((line, index) => {
      if (tableRows.has(index)) return line;
      if (line.trimStart().startsWith("**")) return line;

      const pipeMatch = line.match(/^\s*([\w][\w\s]{0,30}?)\s*\|\s*(.+)$/);
      if (pipeMatch) {
        return `**${pipeMatch[1].trim()}:** ${pipeMatch[2].trim()}`;
      }

      const colonMatch = line.match(/^\s*([\w][\w\s]{0,30}?):\s+(.+)$/);
      if (colonMatch) {
        return `**${colonMatch[1].trim()}:** ${colonMatch[2].trim()}`;
      }

      return line;
    })
    .join("\n");
}

export type PreviewResult =
  | string
  | { key: string; value: string }
  | null;

export function extractPreview(
  text: string,
  shape: ContentShape
): PreviewResult {
  const trimmed = text.trim();

  switch (shape) {
    case "structured":
      return null;

    case "single-fact":
      return trimmed;

    case "key-value": {
      const lines = trimmed.split("\n");
      for (const line of lines) {
        const pipeMatch = line.match(/^\s*([\w][\w\s]{0,30}?)\s*\|\s*(.+)$/);
        if (pipeMatch) return { key: pipeMatch[1].trim(), value: pipeMatch[2].trim() };
        const colonMatch = line.match(/^\s*([\w][\w\s]{0,30}?):\s+(.+)$/);
        if (colonMatch) return { key: colonMatch[1].trim(), value: colonMatch[2].trim() };
      }
      return trimmed.split("\n")[0] ?? trimmed;
    }

    case "list": {
      const firstItem = trimmed.split("\n").find((l) => isListLine(l));
      if (!firstItem) return trimmed.split("\n")[0] ?? trimmed;
      return firstItem.replace(/^\s*(?:[-*]|\d+\.)\s+/, "");
    }

    case "prose": {
      const sentenceEnd = trimmed.indexOf(". ");
      if (sentenceEnd > 0 && sentenceEnd <= 120) {
        return trimmed.slice(0, sentenceEnd + 1);
      }
      if (trimmed.length <= 120) return trimmed;
      return trimmed.slice(0, 120) + " …";
    }

    case "mixed": {
      const firstLine = trimmed.split("\n").find((l) => l.trim().length > 0);
      return firstLine?.trim() ?? trimmed;
    }
  }
}
