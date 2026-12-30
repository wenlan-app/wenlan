// SPDX-License-Identifier: AGPL-3.0-only
import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { changedWords } from "./changedWords";

/** `|` is the caret; returns the text after the change with the caret in it. */
function taken(before: string, after: string): string {
  const caret = before.indexOf("|");
  const doc = before.replace("|", "");
  const state = EditorState.create({ doc, selection: { anchor: caret } });
  const next = state.update({ changes: changedWords(doc, after, 0) }).state;
  const text = next.doc.toString();
  return `${text.slice(0, next.selection.main.head)}|${text.slice(next.selection.main.head)}`;
}

describe("changedWords", () => {
  it.each([
    ["Call |Pat on Monday.", "Call Pat on Friday.", "Call |Pat on Friday."],
    ["Pat will |call.\nBring tea.", "Sam will call.\nBring milk.", "Sam will |call.\nBring milk."],
    ["Pat will |call on Monday.", "Sam will call on Friday.", "Sam will |call on Friday."],
    ["\u9031\u4e00\u6211\u5011|\u53bb\u53f0\u5317\u3002", "\u9031\u4e8c\u6211\u5011\u53bb\u53f0\u5357\u3002", "\u9031\u4e8c\u6211\u5011|\u53bb\u53f0\u5357\u3002"],
    ["red\u2014gr|een\u2014blue", "black\u2014green\u2014white", "black\u2014gr|een\u2014white"],
    ["A\nB|", "C\r\nB", "C\nB|"],
    ["One |two.", "One two. New line.", "One |two. New line."],
  ])("%j", (before, after, want) => expect(taken(before, after)).toBe(want));
});
