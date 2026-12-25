// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { forceParsing } from "@codemirror/language";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { findCodeBlocks, markdownBlocks } from "./markdownBlocks";
import { decodeCell, findTables } from "./tableModel";
import { installCodeMirrorDomPolyfills, selectRange } from "./editorTestUtils";

beforeAll(installCodeMirrorDomPolyfills);
const views: EditorView[] = [];
afterEach(() => { views.splice(0).forEach((view) => { const parent = view.dom.parentElement; view.destroy(); parent?.remove(); }); });

function make(source: string) {
  const parent = document.body.appendChild(document.createElement("div"));
  const view = new EditorView({
    parent,
    state: EditorState.create({ doc: source, extensions: [markdown({ base: markdownLanguage }), markdownBlocks()] }),
  });
  views.push(view);
  expect(forceParsing(view, source.length, 1000)).toBe(true);
  view.dispatch({});
  return view;
}

const TABLE = ["Intro", "", "| Rank | Note |", "|---|:---:|", "| 1 | **full** weight |", "| 3 | `a \\| b` |", "", "After"].join("\n");
const CODE = ["Intro", "", "```", "INTENT → WIREFRAME", "  brief    sketch", "```", "", "After"].join("\n");

describe("markdown blocks", () => {
  it("reads a table's header, alignment and rows, keeping a pipe inside code", () => {
    const view = make(TABLE);
    const [table] = findTables(view.state);
    expect(table.align).toEqual([null, "center"]);
    expect(table.rows.map((row) => row.cells.map((cell) => decodeCell(cell.raw).text)))
      .toEqual([["Rank", "Note"], ["1", "**full** weight"], ["3", "`a | b`"]]);
  });

  it("shows a table as a table and a code block as its lines in one box", () => {
    const view = make(`${TABLE}\n\n${CODE}`);
    const table = view.dom.querySelector("table.cm-md-table");
    expect(table?.querySelectorAll("th")).toHaveLength(2);
    expect(table?.querySelectorAll("td")).toHaveLength(4);
    expect(view.contentDOM.textContent).not.toContain("|---|");
    const lines = view.dom.querySelectorAll(".cm-md-code > .cm-line");
    expect([...lines].map((line) => line.textContent)).toEqual(["```", "INTENT → WIREFRAME", "  brief    sketch", "```"]);
  });

  it("shows the Markdown while the caret is on the line that makes the table", async () => {
    // A click focuses the editor and moves the caret in one go. CodeMirror
    // drops its focus-change transaction when another edit lands first, so
    // the table must not depend on that transaction to know the caret is in it.
    const view = make(TABLE);
    view.contentDOM.focus();
    view.dispatch({});
    selectRange(view, TABLE.indexOf("|---") + 3);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(view.dom.querySelector("table.cm-md-table")).toBeNull();
    expect(view.contentDOM.textContent).toContain("|---|:---:|");
    selectRange(view, TABLE.indexOf("| 1"));
    expect(view.dom.querySelector("table.cm-md-table")).not.toBeNull();
  });

  it("leaves an unclosed code fence as text while it is typed", () => {
    const view = make("```\nstill typing");
    expect(findCodeBlocks(view.state)).toEqual([]);
  });
});
