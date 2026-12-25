// SPDX-License-Identifier: AGPL-3.0-only
import { syntaxTree } from "@codemirror/language";
import { Annotation, type ChangeSpec, type EditorState, StateField, type TransactionSpec } from "@codemirror/state";

/**
 * A Markdown table as rows and cells with their places in the text, and the
 * changes that edit it. A change touches only the cell, row or column it is
 * about, so the rest of the table stays as the person or the AI wrote it.
 */
export type Align = "left" | "center" | "right" | null;

export interface TableCell {
  /** The cell's own text, without the spaces around it. */
  readonly from: number;
  readonly to: number;
  /** Everything between its two pipes. */
  readonly start: number;
  readonly end: number;
  readonly raw: string;
}

export interface TableRow {
  readonly from: number;
  readonly to: number;
  /** What stands before the row on its line: an indent or a quote's mark. */
  readonly prefix: string;
  readonly cells: readonly TableCell[];
}

export interface TableModel {
  readonly from: number;
  readonly to: number;
  readonly columns: number;
  readonly align: readonly Align[];
  readonly delimiter: TableRow;
  /** The header first, then the body. */
  readonly rows: readonly TableRow[];
}

/** One cell the selection is in, with the selection as offsets in its shown text. */
export interface CellSpot {
  readonly table: TableModel;
  readonly row: number;
  readonly column: number;
  readonly anchor: number;
  readonly head: number;
}

/** On what an open cell put on the page: that cell already answered the typing. */
export const typedInCell = Annotation.define<boolean>();

const BLANK_CELL = "  ";

/** Only these are padding: a wide or fixed space in a cell is text. */
const trimPadding = (text: string) => text.replace(/^[ \t]+|[ \t]+$/g, "");

/** The pieces between a row's pipes; `\|` is text, not a pipe. */
function splitCells(text: string, base: number, pipesInCode: boolean): TableCell[] {
  const cells: TableCell[] = [];
  const last = text.replace(/[ \t]+$/, "").length;
  let start = /^[ \t]*\|/.exec(text)?.[0].length ?? 0;
  const push = (end: number) => {
    const inner = text.slice(start, end);
    const raw = trimPadding(inner);
    const lead = raw ? inner.indexOf(raw) : Math.min(1, inner.length);
    const from = base + start + lead;
    cells.push({ from, to: from + raw.length, start: base + start, end: base + end, raw });
    start = end + 1;
  };
  let inCode = false;
  for (let i = start; i < last; i++) {
    const ch = text[i];
    if (ch === "\\") i++;
    else if (ch === "`" && pipesInCode) inCode = !inCode;
    else if (ch === "|" && !inCode) push(i);
  }
  if (start < last || cells.length === 0) push(last);
  return cells;
}

function readCells(text: string, base: number, columns?: number): TableCell[] {
  const cells = splitCells(text, base, false);
  // An AI often leaves the pipe in `a | b` unescaped; it means one cell.
  if (columns !== undefined && cells.length > columns && text.includes("`")) {
    const whole = splitCells(text, base, true);
    if (whole.length >= columns) return whole;
  }
  return cells;
}

function readRow(state: EditorState, node: { from: number; to: number }, columns?: number): TableRow {
  const line = state.doc.lineAt(node.from);
  const cells = readCells(state.sliceDoc(node.from, line.to), node.from, columns);
  return { from: line.from, to: line.to, prefix: state.sliceDoc(line.from, node.from), cells };
}

function alignOf(spec: string): Align {
  const left = spec.startsWith(":");
  const right = spec.endsWith(":");
  return left && right ? "center" : right ? "right" : left ? "left" : null;
}

function readTables(state: EditorState): TableModel[] {
  const tables: TableModel[] = [];
  syntaxTree(state).iterate({
    enter({ name, node }) {
      if (name !== "Table") return undefined;
      const header = node.getChild("TableHeader");
      const delimiter = node.getChild("TableDelimiter");
      if (!header || !delimiter) return false;
      const first = readRow(state, header);
      const rule = readRow(state, delimiter);
      const rows = [first, ...node.getChildren("TableRow").map((row) => readRow(state, row, first.cells.length))];
      // Text right under a table is a row to Markdown, but nobody means it as one.
      while (rows.length > 1 && !state.sliceDoc(rows[rows.length - 1].from, rows[rows.length - 1].to).includes("|")) rows.pop();
      tables.push({
        from: first.from,
        to: rows.length > 1 ? rows[rows.length - 1].to : rule.to,
        columns: Math.max(...rows.map((row) => row.cells.length)),
        align: rule.cells.map((cell) => alignOf(cell.raw)),
        delimiter: rule,
        rows,
      });
      return false;
    },
  });
  return tables;
}

/** Every table on the page, in order. */
export const tablesField = StateField.define<readonly TableModel[]>({
  create: readTables,
  update: (value, transaction) =>
    transaction.docChanged || syntaxTree(transaction.state) !== syntaxTree(transaction.startState)
      ? readTables(transaction.state)
      : value,
});

export function findTables(state: EditorState): readonly TableModel[] {
  return state.field(tablesField, false) ?? readTables(state);
}

/** A cell's text as shown: `\|` is a pipe and `<br>` a line break. `at` maps each offset back. */
export function decodeCell(raw: string): { text: string; at: number[] } {
  let text = "";
  const at: number[] = [];
  const token = /`[^`]*`|\\\||&#124;|<br\s*\/?>|[\s\S]/gi;
  const read = (piece: string, base: number) => {
    const shown = /^(\\\||&#124;)$/.test(piece) ? "|" : /^<br/i.test(piece) ? "\n" : piece;
    if (shown.length > 1) {
      // Code keeps everything but its escaped pipes as written.
      for (const part of piece.matchAll(/\\\||&#124;|[\s\S]/g)) {
        // `encodeCell` writes the entity after a backslash; anywhere else in code it is text.
        const ours = part[0].length < 3 || piece[part.index - 1] === "\\";
        for (const [index, ch] of ours ? [[0, part[0]] as const] : [...part[0]].entries()) read(ch, base + part.index + index);
      }
      return;
    }
    at.push(base);
    text += shown;
  };
  for (const match of raw.matchAll(token)) read(match[0], match.index);
  at.push(raw.length);
  return { text, at };
}

export function encodeCell(text: string): string {
  return text.replace(/\n/g, "<br>").replace(/(\\?)\|/g, (_, slash: string) => slash ? "\\&#124;" : "\\|");
}

/** The cell that holds the whole selection, or null. */
export function cellAtSelection(state: EditorState): CellSpot | null {
  if (state.selection.ranges.length !== 1) return null;
  const { anchor, head, from, to } = state.selection.main;
  const table = findTables(state).find((candidate) => candidate.from <= from && to <= candidate.to);
  if (!table) return null;
  const row = table.rows.findIndex((candidate) => candidate.from <= from && to <= candidate.to);
  if (row < 0) return null;
  const { cells } = table.rows[row];
  const holding = cells.findIndex((cell) => from <= cell.end);
  const column = holding < 0 ? cells.length - 1 : holding;
  const cell = cells[column];
  // A selection over several cells is not in one of them.
  if (from !== to && (from < cell.start || to > cell.end)) return null;
  const { at } = decodeCell(cell.raw);
  const offset = (pos: number) => {
    const target = Math.max(0, Math.min(pos, cell.to) - cell.from);
    const index = at.findIndex((value) => value >= target);
    return index < 0 ? at.length - 1 : index;
  };
  return { table, row, column, anchor: offset(anchor), head: offset(head) };
}

/** Where offset `at` of a cell's shown text is on the page. */
export function cellPosition(cell: TableCell, at: number): number {
  const offsets = decodeCell(cell.raw).at;
  return cell.from + offsets[Math.max(0, Math.min(at, offsets.length - 1))];
}

/** Writes `text` into the cell, with the selection at the given offsets of it. */
export function writeCell(state: EditorState, { cells }: TableRow, column: number, text: string, anchor: number, head: number): TransactionSpec {
  const cell = cells[column];
  // Spaces at the ends are not part of a cell; line breaks are.
  const lead = /^[ \t]*/.exec(text)![0].length;
  const kept = text.slice(lead).replace(/[ \t]+$/, "");
  const offset = (at: number) => Math.max(0, Math.min(at - lead, kept.length));
  if (decodeCell(cell.raw).text === kept) {
    return { selection: { anchor: cellPosition(cell, offset(anchor)), head: cellPosition(cell, offset(head)) } };
  }
  const next = encodeCell(kept);
  const before = cell.from > cell.start ? "" : " ";
  const after = cell.to < cell.end ? "" : " ";
  let same = 0;
  let sameEnd = 0;
  if (!before && !after) {
    const most = Math.min(cell.raw.length, next.length);
    while (same < most && cell.raw[same] === next[same]) same++;
    while (sameEnd < most - same && cell.raw[cell.raw.length - 1 - sameEnd] === next[next.length - 1 - sameEnd]) sameEnd++;
  }
  // A row without its outer pipes gets them: an empty cell at its edge would be no cell.
  const first = cells[0];
  const last = cells[cells.length - 1];
  const open = state.sliceDoc(first.start - 1, first.start) === "|" ? "" : first.from > first.start || (cell === first && before) ? "|" : "| ";
  const close = state.sliceDoc(last.end, last.end + 1) === "|" ? "" : last.to < last.end || (cell === last && after) ? "|" : " |";
  const at = (value: number) => open.length + cell.from + before.length + encodeCell(kept.slice(0, offset(value))).length;
  return {
    changes: [
      { from: first.start, insert: open },
      {
        from: cell.from + same,
        to: cell.to - sameEnd,
        insert: before + next.slice(same, next.length - sameEnd) + after,
      },
      { from: last.end, insert: close },
    ].filter((change) => change.insert || change.to),
    selection: { anchor: at(anchor), head: at(head) },
  };
}

const innerText = (state: EditorState, cell: TableCell) => state.sliceDoc(cell.start, cell.end);
const joinRow = (prefix: string, inner: readonly string[]) => `${prefix}|${inner.join("|")}|`;
/** A new row's own prefix: a list's mark stays on the first line only. */
const continued = (prefix: string) => prefix.replace(/[^>\s]/g, " ");

/** The start of a cell, given the table's lines after a change. */
function caretIn(state: EditorState, changes: ChangeSpec, headerLine: number, row: number, column: number): TransactionSpec {
  const doc = state.changes(changes).apply(state.doc);
  const cellsOn = (number: number, columns?: number) => {
    const line = doc.line(number);
    const prefix = /^[>\s]*(?:[-*+]|\d+[.)])?\s*(?=\|)/.exec(line.text)?.[0].length ?? 0;
    return readCells(line.text.slice(prefix), line.from + prefix, columns);
  };
  const cells = cellsOn(headerLine + (row === 0 ? 0 : row + 1), cellsOn(headerLine).length);
  const cell = cells[Math.min(column, cells.length - 1)];
  return { changes, selection: { anchor: cell.from }, userEvent: "input" };
}

const lineOf = (state: EditorState, table: TableModel) => state.doc.lineAt(table.from).number;

/** A new blank row that becomes row `at` (1 is the first under the header). */
export function insertRow(state: EditorState, table: TableModel, at: number, column = 0): TransactionSpec {
  const above = at === 1 ? table.delimiter : table.rows[at - 1];
  const insert = state.lineBreak + joinRow(continued(above.prefix), Array<string>(table.columns).fill(BLANK_CELL));
  return caretIn(state, { from: above.to, insert }, lineOf(state, table), at, column);
}

export function deleteRow(state: EditorState, table: TableModel, row: number, column = 0): TransactionSpec {
  const { from, to } = table.rows[row];
  return caretIn(state, { from: from - 1, to }, lineOf(state, table), row < table.rows.length - 1 ? row : row === 1 ? 0 : row - 1, column);
}

/** Swaps a body row with the one above (-1) or below (1) it. */
export function moveRow(state: EditorState, table: TableModel, row: number, by: -1 | 1, column = 0): TransactionSpec | null {
  if (row < 1 || row + by < 1 || row + by >= table.rows.length) return null;
  const upper = table.rows[Math.min(row, row + by)];
  const lower = table.rows[Math.max(row, row + by)];
  return caretIn(state, [
    { from: upper.from, to: upper.to, insert: state.sliceDoc(lower.from, lower.to) },
    { from: lower.from, to: lower.to, insert: state.sliceDoc(upper.from, upper.to) },
  ], lineOf(state, table), row + by, column);
}

function changeColumns(
  state: EditorState, table: TableModel, row: number, column: number,
  edit: (inner: string[], blank: string) => void,
): TransactionSpec {
  const changes = [table.rows[0], table.delimiter, ...table.rows.slice(1)].map((line) => {
    const inner = line.cells.map((cell) => innerText(state, cell));
    const blank = line === table.delimiter ? " --- " : BLANK_CELL;
    // A row shorter than the table gets its missing cells first.
    while (inner.length < table.columns) inner.push(blank);
    edit(inner, blank);
    return { from: line.from, to: line.to, insert: joinRow(line.prefix, inner) };
  });
  return caretIn(state, changes, lineOf(state, table), row, column);
}

export function insertColumn(state: EditorState, table: TableModel, at: number, row = 0): TransactionSpec {
  return changeColumns(state, table, row, at, (inner, blank) => { inner.splice(at, 0, blank); });
}

export function deleteColumn(state: EditorState, table: TableModel, column: number, row = 0): TransactionSpec | null {
  if (table.columns < 2) return null;
  return changeColumns(state, table, row, Math.min(column, table.columns - 2), (inner) => { inner.splice(column, 1); });
}

export function moveColumn(state: EditorState, table: TableModel, column: number, by: -1 | 1, row = 0): TransactionSpec | null {
  if (column + by < 0 || column + by >= table.columns) return null;
  return changeColumns(state, table, row, column + by, (inner) => { inner.splice(column + by, 0, ...inner.splice(column, 1)); });
}

/** Gives a row shorter than the table its missing cells, so each can be typed in. */
export function fillRow(state: EditorState, table: TableModel, row: number, column: number): TransactionSpec {
  const line = table.rows[row];
  const inner = line.cells.map((cell) => innerText(state, cell));
  while (inner.length < table.columns) inner.push(BLANK_CELL);
  return caretIn(state, { from: line.from, to: line.to, insert: joinRow(line.prefix, inner) }, lineOf(state, table), row, column);
}

export function deleteTable(state: EditorState, table: TableModel): TransactionSpec {
  const to = Math.min(state.doc.length, table.to + 1);
  return { changes: { from: table.from, to }, selection: { anchor: table.from }, userEvent: "delete" };
}
