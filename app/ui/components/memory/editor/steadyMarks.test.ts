// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { defaultKeymap } from "@codemirror/commands";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { forceParsing } from "@codemirror/language";
import { EditorSelection, EditorState } from "@codemirror/state";
import { EditorView, keymap, runScopeHandlers } from "@codemirror/view";
import { installCodeMirrorDomPolyfills, typeText as type } from "./editorTestUtils";
import { markdownBlocks } from "./markdownBlocks";
import { markdownBrackets } from "./markdownTyping";
import { writingPresentation } from "./writingPresentation";

beforeAll(() => installCodeMirrorDomPolyfills());
const views: EditorView[] = [];
afterEach(() => { for (const view of views.splice(0)) view.destroy(); document.body.replaceChildren(); });

/** `|` marks the caret, or both ends of a selection. */
function edit(marked: string): EditorView {
  const [before, middle, after] = marked.split("|");
  const doc = marked.replaceAll("|", "");
  const view = new EditorView({
    parent: document.body.appendChild(document.createElement("div")),
    state: EditorState.create({
      doc,
      selection: EditorSelection.single(before.length, after === undefined ? before.length : before.length + middle.length),
      extensions: [markdown({ base: markdownLanguage }), writingPresentation(), markdownBlocks(), markdownBrackets(), keymap.of(defaultKeymap)],
    }),
  });
  views.push(view);
  forceParsing(view, doc.length, 1000);
  view.focus();
  return view;
}

function show(view: EditorView): string {
  const { from, to, empty } = view.state.selection.main;
  const doc = view.state.doc.toString();
  return empty ? `${doc.slice(0, from)}|${doc.slice(from)}` : `${doc.slice(0, from)}|${doc.slice(from, to)}|${doc.slice(to)}`;
}

function press(view: EditorView, key: string): void {
  runScopeHandlers(view, new KeyboardEvent("keydown", { key }), "editor");
}

function click(view: EditorView, at: number): void {
  view.dispatch({ selection: { anchor: at }, userEvent: "select.pointer" });
}

describe("steady marks", () => {
  it.each([
    ["heading", "one\n## |Two", "Backspace", "one\n|Two"],
    ["quote", "> |Two", "Backspace", "|Two"],
    ["callout", "> [!note] |Two", "Backspace", "> |Two"],
    ["Enter before a heading's text", "## |Two", "Enter", "\n## |Two"],
    ["Left from a heading's text", "one\n## |Two", "ArrowLeft", "one|\n## Two"],
    ["last letter of bold", "a **bo**| b", "Backspace", "a **b|** b"],
    ["only letter of bold", "a **b**| c", "Backspace", "a | c"],
    ["first letter of a link", "a |[bc](x.md) d", "Delete", "a [|c](x.md) d"],
    ["nested marks", "a ***bo***| c", "Backspace", "a ***b|*** c"],
    ["heading joined to the line above", "one|\n## two", "Delete", "one|two"],
    ["line under a code block", "```\na\n```\n|b", "Backspace", "```\na|\n```\nb"],
    ["quoted line above a quoted code block", "> qa|\n> ```js\n> ab\n> ```", "Delete", "> qa|\n> ```js\n> ab\n> ```"],
    ["empty quoted line above a quoted code block", "> a\n> |\n> ```\n> cd\n> ```", "Delete", "> a\n> ```\n> |cd\n> ```"],
    ["untitled callout above a code block", "> [!note]|\n> ```\n> cd\n> ```", "Delete", "> [!note]|\n> ```\n> cd\n> ```"],
    ["end of a code block", "```\na|\n```\nb", "Delete", "```\na|\n```\nb"],
    ["an empty code block in a list", "- ```js\n|\n  ```", "Backspace", "- |"],
    ["start of a quoted line of code", "> ```js\n> x\n> |y\n> ```", "Backspace", "> ```js\n> x|y\n> ```"],
    ["heading-like comment in page properties", "---\n# |a\n---", "Backspace", "---\n#|a\n---"],
    ["start of an empty code block", "x\n```js\n|\n```\ny", "Backspace", "x\n|\ny"],
  ])("%s", (_name, before, key, after) => {
    const view = edit(before);
    press(view, key);
    expect(show(view)).toBe(after);
  });

  it.each([
    ["end of a bold", "**bo|ld** te|xt", "**bo|**xt"],
    ["start of a bold", "te|xt **bo|ld**", "te|**ld**"],
    ["space left at the mark", "**one t|wo** x|y", "**one t|**y"],
    ["space left against the mark", "**one |two** x|y", "**one|** y"],
    ["all of a bold's text", "a **|bold|** b", "a | b"],
    ["part of a link", "[la|bel](x.md) te|xt", "[la|](x.md)xt"],
    ["up to an opening fence", "tex|t\n|```js\na\n```\nend", "tex|\n```js\na\n```\nend"],
    ["up to a closing fence", "```\na\nb|c\n|```\nend", "```\na\nb|\n```\nend"],
    ["up to a quoted opening fence", "> q|a\n|> ```js\n> ab\n> ```", "> q|\n> ```js\n> ab\n> ```"],
    ["from a closing fence down", "```\na\n|```\nen|d", "```\na\n```\n|d"],
    ["from above a code block to its closing fence", "te|xt\n```js\na\n|```\nend", "te|\nend"],
    ["last letter of nested marks", "***|a|*** b", "| b"],
    ["last letter of a link inside bold", "a **[|b|](x.md)** c", "a | c"],
    ["first word of a bold", "a **|one| two** b", "a | **two** b"],
    ["from one bold into another", "**a|b** x **c|d**", "**a|d**"],
    ["into a code block", "a|b\n```js\nx\n|y\n```\nz", "a|y\nz"],
    ["out of a code block", "a\n```js\nx|\ny\n```\nb|z", "a\nx|z"],
  ])("deleting a selection keeps marks paired: %s", (_name, before, after) => {
    const view = edit(before);
    press(view, "Backspace");
    expect(show(view)).toBe(after);
  });

  it.each([
    ["wiki link", "|", "[[Page]] x", "[[Page]] x|"],
    ["link", "|", "[la](x.md) y", "[la](x.md) y|"],
    ["code", "|", "a `b` y", "a `b` y|"],
    ["bold", "|", "a **b** y", "a **b** y|"],
    ["callout", "|", "> [!note] hi", "> [!note] hi|"],
    ["title on a callout without one", "> [!note]|\n> body", "T", "> [!note] T|\n> body"],
    ["over a picked paragraph above a heading", "|one\n|## Two", "x", "x|\n## Two"],
    ["brackets as a callout title", "> [!note]|", "(a) b", "> [!note] (a) b|"],
    ["a wiki link as a callout title", "> [!note]|", "[[P]]", "> [!note] [[P]]|"],
    ["over the first word of a bold", "a| **one| two** b", "x", "ax| **two** b"],
    ["over a picked last line of code", "```\nab\n|cd\n|```\nz", "X", "```\nab\nX|\n```\nz"],
    ["over a picked line of quoted code", "> ```\n> ab\n|> cd\n|> ```\ny", "X", "> ```\n> ab\n> X|\n> ```\ny"],
    ["over a picked line of listed code", "- a\n\n  ```\n|  b\n|  c\n  ```", "X", "- a\n\n  ```\n  X|\n  c\n  ```"],
    ["over quoted code and its closing fence", "> qa\n> ```\n|> ab\n> cd\n> ```\n|> y", "X", "> qa\n> X|\n> y"],
    ["over a hidden closing fence", "```\na\n|```|\nb", "x", "```\nax|\n```\nb"],
    ["over everything", "|# T\n\nbody\n|", "x", "x|"],
    ["over part of a bold", "**bo|ld** te|xt", "x", "**box|**xt"],
  ])("typing: %s", (_name, before, text, after) => {
    const view = edit(before);
    type(view, text);
    expect(show(view)).toBe(after);
  });

  it.each([
    ["**bo|ld** and te|xt", "**bo**\n|xt"],
    ["te|xt **bo|ld** end", "te\n|**ld** end"],
    ["[la|bel](x.md) te|xt", "[la](x.md)\n|xt"],
    ["**bo|ld** and| text", "**bo**\n|text"],
    ["ab **cd |ef|** gh", "ab **cd**\n| gh"],
    ["z\na|b\n|```\ncd\n```", "z\na\n|\n```\ncd\n```"],
    ["> ```\n> a|b\n> cd\n|> ```\ny", "> ```\n> a\n> |\n> ```\ny"],
  ])("Enter over a selection keeps marks paired: %s", (before, after) => {
    const view = edit(before);
    press(view, "Enter");
    expect(show(view)).toBe(after);
  });

  it.each([
    ["[[Page|a", ["[[Page|]]", "[[Page]]", "[[Pag]]"]],
    ["[[Page |", ["[[Page ]]", "[[Page]]"]],
    ["[[Page#H", ["[[Page#]]", "[[Page]]"]],
  ])("UX-SAVE-6 Backspace takes back %s one letter at a time and keeps the link", (typed, steps) => {
    const view = edit("|");
    for (const letter of typed) type(view, letter);
    expect(view.state.doc.toString()).toBe(`${typed}]]`);
    for (const step of steps) {
      press(view, "Backspace");
      expect(view.state.doc.toString()).toBe(step);
    }
  });

  it("puts two pasted lines in place of a whole bold", () => {
    const view = edit("ab |**cd ef**| gh");
    view.dispatch(view.state.update(view.state.replaceSelection("pq\nrs"), { userEvent: "input.paste" }));
    expect(show(view)).toBe("ab pq\nrs| gh");
    const inside = edit("ab **|cd ef**| gh");
    inside.dispatch(inside.state.update(inside.state.replaceSelection("pq\nrs"), { userEvent: "input.paste" }));
    expect(show(inside)).toBe("ab pq\nrs| gh");
    const part = edit("a **b |c**| d");
    part.dispatch(part.state.update(part.state.replaceSelection("X\nY"), { userEvent: "input.paste" }));
    expect(show(part)).toBe("a **b** X\nY| d");
  });

  it.each([
    ["one line", "a\nbcd\ne", 2, 6, "select.pointer", "bcd"],
    ["a line of quoted code", "> ```\n> ab\n> cd\n> ```", 6, 11, "select.pointer", "ab"],
    ["a line of listed code", "- a\n\n  ```\n  b\n  c\n  ```", 11, 15, "select.pointer", "b"],
    ["two lines of quoted code", "> ```\n> ab\n> cd\n> ef\n> ```", 6, 16, "select.pointer", "> ab\n> cd\n"],
    ["an empty line of quoted code", "> ```\n> ab\n> \n> cd\n> ```", 11, 14, "select.pointer", "> \n"],
    ["an empty heading", "a\n## \nnext", 2, 6, "select.pointer", "## "],
    ["listed code by keyboard", "- a\n\n  ```\n  b\n  c\n  ```", 14, 11, "select", "  b"],
  ])("picks %s", (_name, doc, anchor, head, userEvent, picked) => {
    const { state } = edit(`|${doc}`);
    const { from, to } = state.update({ selection: { anchor, head }, userEvent }).newSelection.main;
    expect(state.sliceDoc(from, to)).toBe(picked);
  });

  it("selects on past a heading's hidden mark with Shift+Left", () => {
    const view = edit("one\n## T|wo");
    for (let i = 0; i < 3; i += 1) runScopeHandlers(view, new KeyboardEvent("keydown", { key: "ArrowLeft", shiftKey: true }), "editor");
    expect(view.state.selection.main.head).toBeLessThan(4);
  });

  it("keeps a pasted line off the fence below it, so typing on is safe", () => {
    const view = edit("z\na|b\n|```\ncd\n```");
    view.dispatch(view.state.update(view.state.replaceSelection("P\n"), { userEvent: "input.paste" }));
    type(view, "x");
    expect(show(view)).toBe("z\naPx|\n```\ncd\n```");
  });

  it("shows a link's address and a callout's mark while they are typed", () => {
    const view = edit("|");
    type(view, "[la](x.m");
    expect(view.contentDOM.textContent).toBe("[la](x.m)");
    const callout = edit("|");
    type(callout, "> [!no");
    expect(callout.contentDOM.textContent).toBe("[!no]");
    const path = edit("|");
    type(path, "`~/a/b.md");
    expect(path.contentDOM.textContent).toBe("~/a/b.md");
    type(path, "` x");
    expect(path.contentDOM.textContent).toBe("b.md x");
  });

  it("changes only the letters Replace names, inside a hidden address too", () => {
    const view = edit("see [label](old.md) z|");
    view.dispatch({ changes: { from: 12, to: 15, insert: "new" }, userEvent: "input.replace" });
    expect(view.state.doc.toString()).toBe("see [label](new.md) z");
  });

  it("keeps marks paired when an input method writes over a selection", () => {
    const view = edit("**bo|ld** te|xt");
    view.contentDOM.dispatchEvent(new CompositionEvent("compositionstart"));
    expect(show(view)).toBe("**bo|**xt");
    const line = edit("z\n|ab\n|```\ncd\n```");
    line.contentDOM.dispatchEvent(new CompositionEvent("compositionstart"));
    expect(show(line)).toBe("z\n|\n```\ncd\n```");
    const quoted = edit("> ```\n> ab\n|> cd\n|> ```\ny");
    quoted.contentDOM.dispatchEvent(new CompositionEvent("compositionstart"));
    expect(show(quoted)).toBe("> ```\n> ab\n> |\n> ```\ny");
  });

  it("leaves a quoted code block whole when its fence line is joined to the text above", () => {
    const view = edit("abc\n> ```js\n> |x\n> ```\nz");
    press(view, "Backspace");
    view.dispatch({ changes: { from: 3, to: 6 }, userEvent: "delete.backward" });
    expect(view.state.doc.toString()).toBe("abc\n> ```js\n> x\n> ```\nz");
  });

  it("rests on the code when a quoted code block's hidden fence is clicked", () => {
    const view = edit("> ```js\n> xy\n> ```\n\nz|");
    click(view, 4);
    expect(show(view)).toBe("> ```js\n> |xy\n> ```\n\nz");
    view.dispatch({ selection: { anchor: 0 }, userEvent: "select" });
    expect(show(view)).toBe("> ```js\n> |xy\n> ```\n\nz");
    const above = edit("ab|\n\n> ```js\n> xy\n> ```");
    above.dispatch({ selection: { anchor: 4 }, userEvent: "select" });
    expect(show(above)).toBe("ab\n\n> ```js\n> |xy\n> ```");
  });

  it("types plain text after a click at either end of an element", () => {
    const view = edit("a **bold** b|");
    click(view, 8);
    expect(show(view)).toBe("a **bold**| b");
    click(view, 4);
    expect(show(view)).toBe("a |**bold** b");
  });

  it("never rests before a hidden mark, so typing keeps the heading", () => {
    const view = edit("one|\n## Two");
    click(view, 4);
    type(view, "x");
    expect(show(view)).toBe("one\n## x|Two");
    view.dispatch({ selection: EditorSelection.single(4, 11), userEvent: "select" });
    type(view, "New");
    expect(show(view)).toBe("one\n## New|");
  });

  it("turns typed Markdown into its look only once a mark is complete", () => {
    const view = edit("|");
    type(view, "#");
    expect(view.contentDOM.textContent).toBe("#");
    expect(view.contentDOM.querySelector(".cm-writing-heading")).toBeNull();
    type(view, "# A **b c**");
    expect(view.contentDOM.textContent).toBe("A b c");
    expect(show(view)).toBe("## A **b c**|");
  });

  it("keeps bold drawn as bold through the space between its words", () => {
    const view = edit("**one|**");
    type(view, " ");
    expect(view.contentDOM.textContent).toBe("one ");
    expect(view.contentDOM.querySelector(".cm-writing-strong")?.textContent).toBe("one ");
  });

  it("deletes a mark on its own once the arrow keys show it", () => {
    const view = edit("a **b** c|");
    view.dispatch({ selection: { anchor: 7 }, userEvent: "select" });
    expect(view.contentDOM.textContent).toBe("a **b** c");
    press(view, "Backspace");
    expect(show(view)).toBe("a **b*| c");
  });

  it("opens a code block's fence with Backspace, and never by passing through", () => {
    const view = edit("a\n```js\n|x\n```\nb");
    view.dispatch({ selection: { anchor: 7 }, userEvent: "select" });
    expect(show(view)).toBe("a|\n```js\nx\n```\nb");
    click(view, 8);
    press(view, "Backspace");
    expect(show(view)).toBe("a\n```js|\nx\n```\nb");
    expect(view.contentDOM.textContent).toContain("```js");
    type(view, "x");
    expect(show(view)).toBe("a\n```jsx|\nx\n```\nb");
  });

  it("adds a line below a code block that ends the page", () => {
    const view = edit("```\nx|\n```");
    press(view, "ArrowDown");
    expect(show(view)).toBe("```\nx\n```\n|");
  });
});
