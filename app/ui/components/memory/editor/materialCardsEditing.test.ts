// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, describe, expect, it, vi } from "vitest";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { markdownBlocks } from "./markdownBlocks";
import { findMaterialCards, materialCardsEditing, pastedPath } from "./materialCardsEditing";

const doc = [
  "Footage.",
  "",
  "> [!material] A",
  "> `/f/a`",
  "",
  "> [!material] B",
  "> `/f/b`",
  "",
  "> [!material] C",
  "",
  "Words between.",
  "",
  "```",
  "> [!material] Not one",
  "```",
  "",
  "> [!note] Nor this",
].join("\n");

let view: EditorView | null = null;
afterEach(() => { view?.destroy(); view = null; });

function open(text = doc) {
  const host = { show: vi.fn(), hide: vi.fn() };
  view = new EditorView({
    parent: document.body,
    state: EditorState.create({ doc: text, extensions: [markdownBlocks(), materialCardsEditing(host)] }),
  });
  const drawn = () => [...view!.dom.querySelectorAll(".cm-material-cards")].map((box) =>
    host.show.mock.calls.filter(([one]) => one === box).pop()![1] as string);
  return { host, drawn, view };
}

describe("material cards in the open editor", () => {
  it("finds neighbouring cards as one group and nothing inside code", () => {
    const groups = findMaterialCards(EditorState.create({ doc }));
    expect(groups.map((group) => group.map(({ from, to }) => doc.slice(from, to).split("\n")[0]))).toEqual([
      ["> [!material] A", "> [!material] B", "> [!material] C"],
    ]);
  });

  it("UX-MATERIAL-1 draws the cards while the page is open for writing and opens only the one with the caret", () => {
    const { drawn, view, host } = open();
    expect(drawn()).toHaveLength(1);
    view.focus();
    view.contentDOM.dispatchEvent(new FocusEvent("focus"));
    expect(drawn()).toHaveLength(1);
    view.dispatch({ selection: { anchor: doc.indexOf("] B") } });
    expect(drawn().map((text) => text.split("\n")[0])).toEqual(["> [!material] A", "> [!material] C"]);
    expect(view.contentDOM.textContent).toContain("[!material] B");
    view.dispatch({ selection: { anchor: 0, head: doc.length } });
    expect(drawn()).toHaveLength(1);
    expect(host.hide).toHaveBeenCalled();
    expect(view.state.doc.toString()).toBe(doc);
  });

  it("keeps a page that starts with a card drawn until the caret is moved", () => {
    const { drawn, view } = open("> [!material] A\n> `/f/a`\n");
    view.contentDOM.dispatchEvent(new FocusEvent("focus"));
    expect(drawn()).toHaveLength(1);
  });

  it("takes a path as Windows copies it, only between backticks", () => {
    const at = (anchor: number) => EditorState.create({ doc: "> ``", selection: { anchor } });
    expect(pastedPath('"C:\\clips\\a.mp4"', at(3))).toBe("C:\\clips\\a.mp4");
    expect(pastedPath('"C:\\clips\\a.mp4"', at(2))).toBe('"C:\\clips\\a.mp4"');
    expect(pastedPath('"quoted words"', at(3))).toBe('"quoted words"');
  });
});
