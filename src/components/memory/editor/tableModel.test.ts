// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { ensureSyntaxTree } from "@codemirror/language";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorState, type TransactionSpec } from "@codemirror/state";
import {
  cellAtSelection, decodeCell, deleteColumn, deleteRow, encodeCell, fillRow, findTables, insertColumn, insertRow, moveColumn, moveRow, writeCell,
} from "./tableModel";

function make(doc: string) {
  const state = EditorState.create({ doc, extensions: markdown({ base: markdownLanguage }) });
  ensureSyntaxTree(state, doc.length, 1000);
  return state;
}
const lines = (...rows: string[]) => rows.join("\n");
const after = (state: EditorState, spec: TransactionSpec | null) => state.update(spec!).state;
/** The page after a change, with `^` where the caret is. */
const result = (state: EditorState, spec: TransactionSpec | null) => {
  const next = after(state, spec);
  const { head } = next.selection.main;
  return `${next.sliceDoc(0, head)}^${next.sliceDoc(head)}`;
};

const PLAIN = lines("Top", "", "| A | B |", "|---|:-:|", "| 1 | 2 |", "| 3 | 4 |", "", "End");

describe("table model", () => {
  it.each([
    ["a pipe", "a \\| b", "a | b"],
    ["a pipe in code", "`a \\| b`", "`a | b`"],
    ["line breaks", "one<br>two<br />three", "one\ntwo\nthree"],
    ["a break shown as code", "`<br>`", "`<br>`"],
  ])("shows %s and keeps every offset", (_name, raw, text) => {
    const decoded = decodeCell(raw);
    expect(decoded.text).toBe(text);
    expect(decoded.at).toHaveLength(text.length + 1);
    expect(decoded.at[text.length]).toBe(raw.length);
  });

  it.each(["a | b", "one\ntwo", "C:\\", "back\\|slash", "`a\\|b`", "a\u3000", "漢字 | 😀"])("writes %j so it reads back the same", (text) => {
    expect(decodeCell(encodeCell(text)).text).toBe(text);
    const state = make(PLAIN);
    const next = after(state, writeCell(state, findTables(state)[0].rows[1], 0, text, text.length, text.length));
    const [table] = findTables(make(next.doc.toString()));
    expect(table.rows).toHaveLength(3);
    expect(table.rows[1].cells.map((item) => decodeCell(item.raw).text)).toEqual([text, "2"]);
    expect(cellAtSelection(make(next.doc.toString()).update({ selection: next.selection }).state)).toMatchObject({ row: 1, column: 0, head: text.length });
  });

  it("changes only the cell's own letters, and nothing for spaces at its ends", () => {
    const state = make(lines("|A|B|", "|-|-|", "|one  |   |"));
    const [, row] = findTables(state)[0].rows;
    expect(result(state, writeCell(state, row, 0, "one more", 8, 8))).toBe(lines("|A|B|", "|-|-|", "| one more^  |   |"));
    expect(result(state, writeCell(state, row, 1, "x", 1, 1))).toBe(lines("|A|B|", "|-|-|", "|one  | x^  |"));
    expect(writeCell(state, row, 0, "one ", 4, 4).changes).toBeUndefined();
  });

  it("gives a row its outer pipes, so an emptied edge cell stays one", () => {
    const state = make(lines("A | B", "--- | ---", "1 | 2"));
    const { rows } = findTables(state)[0];
    expect(result(state, writeCell(state, rows[1], 1, "", 0, 0))).toBe(lines("A | B", "--- | ---", "| 1 | ^ |"));
    expect(result(state, writeCell(state, rows[1], 0, "", 0, 0))).toBe(lines("A | B", "--- | ---", "| ^ | 2 |"));
    expect(result(state, writeCell(state, rows[0], 0, "- A", 2, 2))).toBe(lines("| - ^A | B |", "--- | ---", "1 | 2"));
  });

  it("leaves text right under a table out of it", () => {
    expect(findTables(make(lines("| A |", "|---|", "| 1 |", "Some words")))[0].rows).toHaveLength(2);
  });

  it("adds, deletes and moves rows", () => {
    const state = make(PLAIN);
    const [table] = findTables(state);
    expect(result(state, insertRow(state, table, 1))).toContain("|---|:-:|\n| ^ |  |\n| 1 | 2 |");
    expect(result(state, insertRow(state, table, 3, 1))).toContain("| 3 | 4 |\n|  | ^ |\n\nEnd");
    expect(result(state, deleteRow(state, table, 2, 1))).toContain("| 1 | ^2 |\n\nEnd");
    expect(result(state, moveRow(state, table, 2, -1))).toContain("|---|:-:|\n| ^3 | 4 |\n| 1 | 2 |\n\n");
    expect(moveRow(state, table, 1, -1)).toBeNull();
    const only = after(state, deleteRow(state, table, 1));
    const last = make(only.doc.toString());
    expect(result(last, deleteRow(last, findTables(last)[0], 1))).toBe(lines("Top", "", "| ^A | B |", "|---|:-:|", "", "End"));
  });

  it("adds, deletes and moves columns with their alignment", () => {
    const state = make(PLAIN);
    const [table] = findTables(state);
    expect(result(state, insertColumn(state, table, 2, 1))).toContain("| A | B |  |\n|---|:-:| --- |\n| 1 | 2 | ^ |\n| 3 | 4 |  |");
    expect(result(state, deleteColumn(state, table, 0))).toContain("| ^B |\n|:-:|\n| 2 |\n| 4 |");
    expect(result(state, moveColumn(state, table, 1, -1, 2))).toContain("| B | A |\n|:-:|---|\n| 2 | 1 |\n| ^4 | 3 |");
    expect(moveColumn(state, table, 1, 1)).toBeNull();
  });

  it("keeps a quote's marks on new rows, and fills in a short row's missing cells", () => {
    const quoted = make(lines("> A | B", "> --- | ---", "> | 1 |"));
    const [table] = findTables(quoted);
    expect(result(quoted, fillRow(quoted, table, 1, 1))).toContain("> | 1 | ^ |");
    expect(after(quoted, insertRow(quoted, table, 2)).doc.toString()).toBe(lines("> A | B", "> --- | ---", "> | 1 |", "> |  |  |"));
    expect(after(quoted, insertColumn(quoted, table, 1)).doc.toString()).toBe(lines("> |A |  | B|", "> |--- | --- | ---|", "> | 1 |  |  |"));
  });

  it("reads an unescaped pipe in code as text only when the row would not fit", () => {
    const state = make(lines("| A | B |", "|---|---|", "| `x | y` | 2 |", "| `odd | 4 |"));
    expect(findTables(state)[0].rows.map((row) => row.cells.map((cell) => cell.raw))).toEqual([["A", "B"], ["`x | y`", "2"], ["`odd", "4"]]);
  });
});
