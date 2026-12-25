// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { ensureSyntaxTree } from "@codemirror/language";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorState } from "@codemirror/state";
import { blockKind, type BlockKind, blockKinds, turnInto } from "./blockKind";

function make(doc: string) {
  const state = EditorState.create({ doc, selection: { anchor: 0, head: doc.length }, extensions: markdown({ base: markdownLanguage }) });
  ensureSyntaxTree(state, doc.length, 1000);
  return state;
}
const turned = (doc: string, kind: BlockKind) => {
  const state = make(doc);
  const spec = turnInto(state, kind);
  return spec && state.update(spec).state.doc.toString();
};

describe("turn into", () => {
  const forms: Record<BlockKind, string> = {
    text: "one", heading1: "# one", heading2: "## one", heading3: "### one", bulletList: "- one", numberedList: "1. one", taskList: "- [ ] one", blockquote: "> one",
  };
  it("turns every kind into every other", () => {
    for (const from of blockKinds) {
      expect(blockKind(make(forms[from]))).toBe(from);
      for (const to of blockKinds) {
        const expected = from === to ? null : to === "blockquote" ? `> ${forms[from]}` : from === "blockquote" && to !== "text" ? `> ${forms[to]}` : forms[to];
        expect(turned(forms[from], to), `${from} to ${to}`).toBe(expected);
      }
    }
  });

  it("numbers lines, keeps a list's nesting and leaves blank lines, code and tables alone", () => {
    expect(turned("a\n\nb\nc", "numberedList")).toBe("1. a\n\n2. b\n3. c");
    expect(blockKind(make("a\n\n# b"))).toBe("mixed");
    expect(turned("- a\n  - b", "taskList")).toBe("- [ ] a\n  - [ ] b");
    expect(turned("> - a\n>   - b", "text")).toBe("> a\n> b");
    expect(turned("> - a\n>   - b", "numberedList")).toBe("> 1. a\n>    1. b");
    expect(turned("- a\n  - b\n  - c\n- d", "numberedList")).toBe("1. a\n   1. b\n   2. c\n2. d");
    const parent = make("- a\n  - b\n\nc").update({ selection: { anchor: 2, head: 3 } }).state;
    expect(parent.update(turnInto(parent, "numberedList")!).state.doc.toString()).toBe("1. a\n   - b\n\nc");
    expect(turned("- a\n  > q\n- b", "numberedList")).toBe("1. a\n   > q\n2. b");
    expect(turned("- a\n\n  para\n\n  ```\n  code\n  ```\n- b", "numberedList")).toBe("1. a\n\n   para\n\n   ```\n   code\n   ```\n2. b");
    expect(turned("- a\n  - b\n\n    para\n  - c\n- d", "numberedList")).toBe("1. a\n   1. b\n\n      para\n   2. c\n2. d");
    expect(turned("- a\n  text\n  - b\n\n> - q", "numberedList")).toBe("1. a\n   text\n   1. b\n\n> 1. q");
    const next = (doc: string, at: string, to = at) => {
      const state = make(doc).update({ selection: { anchor: doc.indexOf(at), head: doc.indexOf(to) } }).state;
      const spec = turnInto(state, "numberedList");
      return spec && state.update(spec).state.doc.toString();
    };
    expect(next("1. a\n## b\n3. c", "b")).toBe("1. a\n2. b\n3. c");
    expect(next("1. a\n   - x\n\nb", "b")).toBe("1. a\n   - x\n\n2. b");
    expect(next("1. a\n   1. x\n   - y", "y")).toBe("1. a\n   1. x\n   2. y");
    expect(next("1. a\n\nwords\n\nb", "b")).toBe("1. a\n\nwords\n\n1. b");
    expect(next("> 1. a\n\nb", "b")).toBe("> 1. a\n\n1. b");
    expect(next("> 1. a\n>\n> b", "b")).toBe("> 1. a\n>\n> 2. b");
    expect(next("It started in\n2024. Then more.\n\nb", "b")).toBe("It started in\n2024. Then more.\n\n1. b");
    expect(next("```\n7. x\n  ```\nb", "b")).toBe("```\n7. x\n  ```\n1. b");
    expect(next("1. a\n   1. x\n   - y\n- b", "y", "b")).toBe("1. a\n   1. x\n   2. y\n2. b");
    expect(next("1. a\n   - y\n- b\n\n   c", "y", "b")).toBe("1. a\n   1. y\n2. b\n\n    c");
    expect(next("9. a\n## b\n   - c\n     - d\ne", "b")).toBe("9. a\n10. b\n    - c\n      - d\ne");
    expect(next("9. a\n## b\n    - c", "b")).toBe("9. a\n10. b\n    - c");
    expect(next("- a\nb", "b")).toBe("- a\n1. b");
    expect(turned("[^1]: a", "heading1")).toBeNull();
    expect(turned("Title\n===", "heading2")).toBeNull();
    expect(turned("- [x] a", "bulletList")).toBe("- a");
    expect(turned("a\n\n```\nb\n```\n\n| c |\n|---|\n| d |", "heading2")).toBe("## a\n\n```\nb\n```\n\n| c |\n|---|\n| d |");
    expect(turned("```\nb\n```", "heading2")).toBeNull();
    expect(turned("---\ntitle: x\n---\na", "heading1")).toBe("---\ntitle: x\n---\n# a");
  });
});
