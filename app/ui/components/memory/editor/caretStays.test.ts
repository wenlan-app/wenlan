// SPDX-License-Identifier: AGPL-3.0-only
import { StateEffect, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, ViewPlugin } from "@codemirror/view";
import { afterEach, expect, it } from "vitest";
import { caretStays } from "./caretStays";

const mark = StateEffect.define<null>();
const marks = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update: (set, tr) => tr.effects.some((effect) => effect.is(mark))
    ? Decoration.set([Decoration.mark({ class: "said" }).range(0, tr.newDoc.length)]) : set,
  provide: (field) => EditorView.decorations.from(field),
});
/** What Chromium does when the text the caret is in is wrapped. jsdom does not. */
const browserMovesCaret = ViewPlugin.define(() => ({
  docViewUpdate: (view) => document.getSelection()!.collapse(view.contentDOM.firstChild, 0),
}));
let view: EditorView;
afterEach(() => view.destroy());

const caretAfterMarks = (head: number, before = () => {}) => {
  view = new EditorView({
    parent: document.body, doc: "Sow peas", selection: { anchor: head }, extensions: [marks, browserMovesCaret, caretStays],
  });
  view.focus();
  before();
  view.dispatch({ effects: mark.of(null) });
  const shown = document.getSelection()!;
  return view.posAtDOM(shown.focusNode!, shown.focusOffset);
};

it("UX-SAVE-5 the caret stays where it was when marks are drawn just after the text takes the focus", () => {
  expect(caretAfterMarks(8)).toBe(8);
});

it("UX-SAVE-5 a caret at the start stays at the start", () => {
  expect(caretAfterMarks(0)).toBe(0);
});

it("UX-SAVE-5 the caret is left alone from the first moment a word is being composed", () => {
  expect(caretAfterMarks(8, () => view.contentDOM.dispatchEvent(new CompositionEvent("compositionstart")))).toBe(0);
});
