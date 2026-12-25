// SPDX-License-Identifier: AGPL-3.0-only
import { type ChangeSpec, EditorSelection, type EditorState, type TransactionSpec } from "@codemirror/state";
import { syntaxTree } from "@codemirror/language";
import { lineTextStart } from "./inlineFormat";
import { findTables } from "./tableModel";

/** What a line is, as "Turn into" offers it. */
export const blockKinds = ["text", "heading1", "heading2", "heading3", "bulletList", "numberedList", "taskList", "blockquote"] as const;
export type BlockKind = typeof blockKinds[number];

interface BlockLine { readonly from: number; readonly textFrom: number; readonly quote: string; readonly indent: string; readonly mark: string }

/** The selected lines that hold text of the page's own: no blank lines, code, tables or properties. */
function blockLines(state: EditorState): BlockLine[] {
  const lines: BlockLine[] = [];
  const tables = findTables(state);
  for (const range of state.selection.ranges) {
    const last = state.doc.lineAt(range.to);
    for (let number = state.doc.lineAt(range.from).number; number <= last.number; number++) {
      const line = state.doc.line(number);
      const textFrom = lineTextStart(state, line);
      if (textFrom === null || !line.text.trim()) continue;
      if (number > 1 && line.from === range.to && !range.empty) continue;
      // An underlined heading keeps its underline, so it stays what it is.
      if (syntaxTree(state).resolveInner(textFrom, 1).parent?.name.startsWith("Setext") || syntaxTree(state).resolveInner(textFrom, 1).name.startsWith("Setext")) continue;
      if (tables.some((table) => table.from <= line.from && line.to <= table.to)) continue;
      const [, quote, indent, mark] = /^((?:[ \t]*>[ \t]?)*)([ \t]*)([\s\S]*)$/.exec(state.sliceDoc(line.from, textFrom))!;
      if (/^\[[!^]/.test(mark) || lines.some((other) => other.from === line.from)) continue;
      lines.push({ from: line.from, textFrom, quote, indent, mark });
    }
  }
  return lines;
}

function kindOf({ quote, mark }: BlockLine): BlockKind {
  if (/^#/.test(mark)) return mark.startsWith("# ") ? "heading1" : mark.startsWith("## ") ? "heading2" : "heading3";
  if (/\[[ xX]\]/.test(mark)) return "taskList";
  if (/^\d/.test(mark)) return "numberedList";
  if (mark) return "bulletList";
  return quote ? "blockquote" : "text";
}

/** What the selected lines are: one kind, "mixed", or null when none can be turned into something else. */
export function blockKind(state: EditorState): BlockKind | "mixed" | null {
  const kinds = new Set(blockLines(state).map(kindOf));
  return kinds.size > 1 ? "mixed" : [...kinds][0] ?? null;
}

export function turnInto(state: EditorState, kind: BlockKind): TransactionSpec | null {
  const lines = blockLines(state);
  if (kind === "numberedList") return change(state, numbered(state, lines));
  const changes: ChangeSpec[] = [];
  lines.forEach((line) => {
    const { quote, indent, mark } = line;
    if (kindOf(line) === kind) return;
    const isList = /^([-+*]|\d)/.test(mark);
    const list = { bulletList: "- ", taskList: "- [ ] " }[kind as string];
    let insert: string;
    if (kind === "blockquote") insert = `> ${quote}${indent}${mark}`;
    else if (kind === "text") insert = mark ? quote : "";
    else if (list) insert = quote + (isList ? indent : "") + list;
    else insert = `${quote}${"#".repeat(Number(kind.slice(-1)))} `;
    changes.push({ from: line.from, to: line.textFrom, insert });
  });
  return change(state, changes);
}

/**
 * Numbers for the lines, counted for each level of a list. "1." is wider than
 * "-", so what is nested under a line moves along, selected or not.
 */
function numbered(state: EditorState, lines: readonly BlockLine[]): ChangeSpec[] {
  const changes: ChangeSpec[] = [];
  const byStart = new Map(lines.map((line) => [line.from, line]));
  const levels: { indent: number; count: number; shift: number }[] = [];
  const first = lines.length ? state.doc.lineAt(lines[0].from).number : state.doc.lines + 1;
  const last = lines.length ? lines[lines.length - 1].from : 0;
  let depth = 0;
  // Right after a numbered list the first line takes that list's next number,
  // and so does each list around it that the selection goes on to.
  const start = lines[0];
  if (start && (!start.indent || /^([-+*]|\d)/.test(start.mark))) {
    const width = (space: string) => space.replace(/\t/g, "    ").length;
    depth = start.quote.split(">").length;
    let limit = width(start.indent);
    for (let number = first - 1; number > 0 && limit >= 0; number--) {
      const { from, text } = state.doc.line(number);
      const [before, quote, space] = /^((?:>[ \t]?)*)([ \t]*)/.exec(text)!;
      const sameQuote = quote.split(">").length === depth;
      if (!text.trim() || (sameQuote && (before === text || width(space) > limit))) continue;
      // Prose and code can start with "2024." too; only a real item counts.
      if (!sameQuote || syntaxTree(state).resolveInner(from + before.length, 1).name !== "ListMark") break;
      const above = /^(\d+)[.)][ \t]/.exec(text.slice(before.length));
      if (above) levels.unshift({ indent: width(space), count: Number(above[1]), shift: 0 });
      limit = width(space) - 1;
    }
  }
  // What stands under a line that was no item is indented for "1." at least.
  const held = (number: number, most: number) => {
    while (++number <= state.doc.lines) {
      const below = state.doc.line(number).text.replace(/^(?:>[ \t]?)*/, "");
      if (below.trim()) return Math.max(3, Math.min(most, below.search(/\S/)));
    }
    return most;
  };
  for (let number = first; number <= state.doc.lines; number++) {
    const { from, text } = state.doc.line(number);
    if (!text.trim()) continue;
    const [before, quote, space] = /^((?:>[ \t]?)*)([ \t]*)/.exec(text)!;
    const indent = space.replace(/\t/g, "    ").length;
    if (quote.split(">").length !== depth) levels.length = 0;
    depth = quote.split(">").length;
    const picked = byStart.get(from);
    const isItem = !!picked && /^([-+*]|\d)/.test(picked.mark);
    // A paragraph or a quote inside an item belongs to it, and only moves along.
    const line = picked && picked.quote === quote && (isItem || !indent || !levels.length) ? picked : undefined;
    const top = () => levels[levels.length - 1];
    while (levels.length && (top().indent > indent || (!line && top().indent === indent))) levels.pop();
    const same = top()?.indent === indent ? levels.pop() : undefined;
    const shift = top()?.shift ?? 0;
    if (!line) {
      if (!levels.length && from > last) break;
      if (shift > 0) changes.push({ from: from + before.length, insert: " ".repeat(shift) });
      continue;
    }
    const count = (same?.count ?? 0) + 1;
    const mark = `${count}. `;
    const old = /^(?:[-+*]|\d+[.)])[ \t]+/.exec(line.mark)?.[0].length ?? held(number, mark.length);
    levels.push({ indent: isItem ? indent : 0, count, shift: Math.max(0, shift + mark.length - old) });
    changes.push({ from, to: line.textFrom, insert: `${quote}${isItem ? space : ""}${" ".repeat(shift)}${mark}` });
  }
  return changes;
}

function change(state: EditorState, changes: readonly ChangeSpec[]): TransactionSpec | null {
  if (!changes.length) return null;
  const set = state.changes(changes);
  if (set.apply(state.doc).eq(state.doc)) return null;
  const selection = EditorSelection.create(state.selection.ranges.map((range) => {
    const from = set.mapPos(range.from, 1);
    const to = Math.max(from, set.mapPos(range.to, 1));
    return range.anchor <= range.head ? EditorSelection.range(from, to) : EditorSelection.range(to, from);
  }), state.selection.mainIndex);
  return { changes: set, selection };
}
