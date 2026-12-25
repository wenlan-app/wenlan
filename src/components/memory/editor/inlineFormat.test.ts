// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { ensureSyntaxTree } from "@codemirror/language";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorSelection, EditorState } from "@codemirror/state";
import { hasFormat, type InlineFormat, linkAddress, linkSpot, setLink, toggleCode, toggleFormat } from "./inlineFormat";

/** `‹` and `›` stand for the ends of the selection. */
function make(marked: string) {
  const from = marked.indexOf("‹");
  const to = marked.indexOf("›") - 1;
  const doc = marked.replace(/[‹›]/g, "");
  const state = EditorState.create({ doc, selection: EditorSelection.range(from, to), extensions: markdown({ base: markdownLanguage }) });
  ensureSyntaxTree(state, doc.length, 1000);
  return state;
}
const shown = (state: EditorState) => {
  const { from, to } = state.selection.main;
  return `${state.sliceDoc(0, from)}‹${state.sliceDoc(from, to)}›${state.sliceDoc(to)}`;
};
function toggled(marked: string, format: InlineFormat = "bold") {
  const state = make(marked);
  const spec = toggleFormat(state, format);
  return spec && state.update(spec).state;
}
const result = (marked: string, format?: InlineFormat) => {
  const next = toggled(marked, format);
  return next && shown(next);
};

describe("formats on selected text", () => {
  it.each([
    ["a word", "a ‹word› b", "a **‹word›** b"],
    ["spaces picked with it", "a‹ word ›b", "a **‹word›** b"],
    ["part of a word", "un‹do›able", "un**‹do›**able"],
    ["text that is half bold", "a ‹b **c› d**", "a **‹b c› d**"],
    ["bold in the middle", "‹a **b** c›", "**‹a b c›**"],
    ["several lines", "# ‹Top\n\n- one\n- [ ] two\n> three›", "# **‹Top**\n\n- **one**\n- [ ] **two**\n> **three›**"],
    ["a link picked in half", "see [the ‹page](x.md) now›", "see [the **‹page**](x.md) **now›**"],
    ["a whole wiki link", "see ‹[[A page]]› now", "see **‹[[A page]]›** now"],
    ["part of a wiki link", "see [[A ‹page› x]] now", "see **[[A ‹page› x]]** now"],
    ["Chinese in quote marks", "他说‹“你好”›吧", "他说“**‹你好›**”吧"],
    ["a Chinese sentence with its stop", "‹今天下雨。›明天晴", "**‹今天下雨›**。明天晴"],
    ["a link right after a letter", "字‹[link](u)›字", "字[**‹link›**](u)字"],
  ])("puts bold on %s", (_name, before, after) => {
    const next = result(before);
    expect(next?.replace(/[‹›]/g, "")).toBe(after.replace(/[‹›]/g, ""));
    expect(hasFormat(toggled(before)!, "bold")).toBe(true);
  });

  it.each([
    ["a word", "a **‹word›** b", "a ‹word› b"],
    ["its marks picked too", "a ‹**word**› b", "a ‹word› b"],
    ["the middle of it", "**one ‹two› three**", "**one** ‹two› **three**"],
    ["part of a word", "**un‹do›able**", "**un**‹do›**able**"],
    ["several lines", "- **‹one**\n- **two›**", "- ‹one\n- two›"],
    ["Chinese with its stop outside", "‹**今天下雨**。›明天", "‹今天下雨。›明天"],
  ])("takes bold off %s", (_name, before, after) => {
    expect(result(before)).toBe(after);
  });

  it("keeps other formats", () => {
    expect(result("*a ‹b c*›", "strikethrough")).toBe("*a ~~‹b c~~*›");
    expect(result("**‹a›**", "italic")).toBe("***‹a›***");
    expect(result("***‹a›***", "bold")).toBe("*‹a›*");
    expect(result("***‹a›***", "italic")).toBe("**‹a›**");
    expect(result("‹a `co›de` b", "italic")?.replace(/[‹›]/g, "")).toBe("*a `code`* b");
  });

  it("does nothing to code, blank lines or a rule", () => {
    for (const text of ["```\n‹code›\n```", "a‹   ›b", "a\n\n‹---›\n"]) expect(result(text)).toBeNull();
  });

  it("never loses a letter or leaves stray marks, and undoes itself", () => {
    const pieces = ["ab", " ", "**c d**", "*e*", "~~f g~~", "`h`", "[i j](u)", "[[K l]]", "。", "“好”", "m", "***n***", "\n", "- "];
    let seed = 7;
    const random = (max: number) => (seed = (seed * 1103515245 + 12345) % 2147483648) % max;
    const letters = (text: string) => text.replace(/[*~]/g, "");
    let done = 0;
    for (let round = 0; round < 1500; round++) {
      const doc = Array.from({ length: 2 + random(6) }, () => pieces[random(pieces.length)]).join("");
      const from = random(doc.length);
      const to = from + 1 + random(doc.length - from);
      const format = (["bold", "italic", "strikethrough"] as const)[random(3)];
      const state = make(`${doc.slice(0, from)}‹${doc.slice(from, to)}›${doc.slice(to)}`);
      const had = hasFormat(state, format);
      const spec = toggleFormat(state, format);
      if (!spec) continue;
      done++;
      const next = state.update(spec).state;
      expect(letters(next.doc.toString()), doc).toBe(letters(doc));
      expect(hasFormat(next, format), `${format}: ${shown(state)} -> ${shown(next)}`).toBe(!had);
    }
    expect(done).toBeGreaterThan(700);
  });
});

describe("lines that are not text", () => {
  const bold = (doc: string) => {
    const state = make(`‹${doc}›`);
    const spec = toggleFormat(state, "bold");
    return spec && state.update(spec).state.doc.toString();
  };
  it("leaves properties, bare marks and heading underlines alone", () => {
    expect(bold("---\ntitle: x\n---\nbody")).toBe("---\ntitle: x\n---\n**body**");
    expect(bold("> - a\n>   - b")).toBe("> - **a**\n>   - **b**");
    expect(bold("- a\n-\n- b")).toBe("- **a**\n-\n- **b**");
    expect(bold("- [ ]\n- [ ] b")).toBe("- [ ]\n- [ ] **b**");
    expect(bold("[^1]: a foot note")).toBe("[^1]: **a foot note**");
    expect(bold("- > a")).toBeNull();
    expect(bold("Title\n===\n\na")).toBe("**Title**\n===\n\n**a**");
  });

  it("formats a long page at once", () => {
    const started = performance.now();
    expect(bold(`---\n${"- a *b* [c](u) d\n".repeat(6000)}`)).toContain("- **a *b* [c](u) d**");
    expect(performance.now() - started).toBeLessThan(4000);
  });
});

describe("code and links on selected text", () => {
  const code = (marked: string) => {
    const state = make(marked);
    const spec = toggleCode(state);
    return spec && shown(state.update(spec).state);
  };
  it("makes code, and plain text again", () => {
    expect(code("a ‹word› b")).toBe("a `‹word›` b");
    expect(code("a ‹b **c› d** e")).toBe("a `‹b c d›` e");
    expect(code("a `‹wo›rd` b")).toBe("a ‹word› b");
    expect(code("‹a [b](u)›")).toBeNull();
    expect(code("‹a\nb›")).toBeNull();
  });

  const linked = (marked: string, to: Parameters<typeof setLink>[1]) => {
    const state = make(marked);
    const spec = setLink(state, to);
    return spec && state.update(spec).state.doc.toString();
  };
  it("links text to an address or a page, changes a link and takes it off", () => {
    const address = "https://a.co/x_(y)";
    expect(linked("see ‹the **site**› now", { address })).toBe("see [the **site**](https://a.co/x_%28y%29) now");
    expect(linked("see ‹that› now", { page: "A page" })).toBe("see [[A page|that]] now");
    expect(linked("see ‹A page› now", { page: "A page" })).toBe("see [[A page]] now");
    expect(linked("see [th‹at›](https://b.co) now", { address: "https://c.co" })).toBe("see [that](https://c.co) now");
    expect(linked("see [th‹at›](https://b.co) now", null)).toBe("see that now");
    expect(linked("see ‹[[A page|that]]› now", null)).toBe("see that now");
    expect(linked("see ‹[[A page]]› now", { address: "https://c.co" })).toBe("see [A page](https://c.co) now");
    expect(linkSpot(make("see [th‹at›](https://b.co) now"))?.target).toBe("https://b.co");
    expect(linked("see [th‹at›](b.md \"T\") now", { address: "https://c.co" })).toBe("see [that](https://c.co \"T\") now");
    expect(linked("[‹a›](https://x/A_(b_(c)))", { address: "https://c.co" })).toBe("[a](https://c.co)");
    expect(linked("[‹a›]()", { address: "https://c.co" })).toBe("[a](https://c.co)");
    expect(linked("see ‹`code`› now", { page: "New" })).toBe("see [[New|code]] now");
    for (const text of ["a!‹b›", "[‹`x]y`›](x)", "[![i](p.png)‹ a›](x)", "‹a\nb›", "‹a [b](u) c›", "‹a [b] c›"]) expect(linkSpot(make(text)), text).toBeNull();
  });

  it.each([
    ["https://a.co", "https://a.co"], ["a.co/x?y=1", "https://a.co/x?y=1"], ["me@a.co", "mailto:me@a.co"],
    ["例子.中国", "https://例子.中国"], ["javascript:alert(1)", null], ["A page", null], ["page", null], ["", null],
  ])("reads %j as the address %j", (typed, address) => {
    expect(linkAddress(typed)).toBe(address);
  });
});
