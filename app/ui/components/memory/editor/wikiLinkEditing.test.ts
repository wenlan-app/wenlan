// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { ensureSyntaxTree, forceParsing, syntaxTree, syntaxTreeAvailable } from "@codemirror/language";
import { markdown } from "@codemirror/lang-markdown";
import { EditorState, StateEffect } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { setWritingCompositionActive, writingPresentation } from "./writingPresentation";
import { createWikiLinkEditing, parseMemoryIdReferences, parseResolvedWikiLinks, setResolvedWikiLinkTargets, setEditorReferenceContext, type EditorReferenceContext } from "./wikiLinkEditing";
import { steadyMarks } from "./steadyMarks";
import { installCodeMirrorDomPolyfills } from "./editorTestUtils";

beforeAll(installCodeMirrorDomPolyfills);
const views: EditorView[] = [];
afterEach(() => { views.splice(0).forEach((view) => { const parent = view.dom.parentElement; view.destroy(); parent?.remove(); }); });

const targets = new Map([["target", "page-target"], ["city walk", "page-city"]]);

function make(source: string, initialTargets: ReadonlyMap<string, string> = targets, context: EditorReferenceContext = {}) {
  const onReferenceActivate = vi.fn();
  const onReferencePreview = vi.fn();
  const onActivate = vi.fn();
  const onPreview = vi.fn();
  const onPreviewLeave = vi.fn();
  const parent = document.body.appendChild(document.createElement("div"));
  const view = new EditorView({
    parent,
    state: EditorState.create({ doc: source, extensions: [markdown(), steadyMarks(), createWikiLinkEditing(initialTargets, { onActivate, onPreview, onPreviewLeave, onReferenceActivate, onReferencePreview }, context)] }),
  });
  views.push(view);
  expect(forceParsing(view, source.length, 1000)).toBe(true);
  return { view, onActivate, onPreview, onPreviewLeave, onReferenceActivate, onReferencePreview };
}

describe("wiki link editing", () => {
  it("keeps the heading a link opens its page at", () => {
    const targets = new Map([["book", "p-book"]]);
    const [withHeading, plain, aliased] = parseResolvedWikiLinks(
      "[[Book#Third chapter]] [[Book]] [[Book# Part two |there]]",
      targets,
    );
    expect(withHeading).toMatchObject({ targetLabel: "Book", displayText: "Book", heading: "Third chapter" });
    expect(plain.heading).toBeUndefined();
    expect(aliased).toMatchObject({ displayText: "there", heading: "Part two" });
  });

  it("waits for a complete Markdown tree before exposing wiki links", () => {
    const codeLinks = Array.from({ length: 400 }, () => "[[Target]]").join("\n");
    const source = ["[[Target]]", "", "```md", codeLinks, "```"].join("\n");
    let now = 0;
    const dateNow = vi.spyOn(Date, "now").mockImplementation(() => {
      now += 100;
      return now;
    });

    let view: EditorView;
    try {
      const parent = document.body.appendChild(document.createElement("div"));
      view = new EditorView({
        parent,
        state: EditorState.create({ doc: source, extensions: [markdown(), createWikiLinkEditing(targets, {
          onActivate: vi.fn(), onPreview: vi.fn(), onPreviewLeave: vi.fn(),
        })] }),
      });
      views.push(view);
    } finally {
      dateNow.mockRestore();
    }

    expect(syntaxTreeAvailable(view!.state, source.length)).toBe(false);
    expect(view!.contentDOM.querySelectorAll("a[data-wiki-page-id]")).toHaveLength(0);

    forceParsing(view!, source.length, 1000);
    expect(syntaxTreeAvailable(view!.state, source.length)).toBe(true);
    expect([...view!.contentDOM.querySelectorAll<HTMLAnchorElement>("a[data-wiki-page-id]")].map((anchor) => anchor.textContent))
      .toEqual(["Target"]);
    expect(view!.state.doc.toString()).toBe(source);
  });

  it("uses the completed parser-context tree when the state snapshot is stale", () => {
    const codeLinks = Array.from({ length: 80 }, () => "[[Target]]").join("\n");
    const source = ["[[Target]]", "", "```md", codeLinks, "```"].join("\n");
    const extension = createWikiLinkEditing(targets, {
      onActivate: vi.fn(), onPreview: vi.fn(), onPreviewLeave: vi.fn(),
    });
    let now = 0;
    const dateNow = vi.spyOn(Date, "now").mockImplementation(() => {
      now += 100;
      return now;
    });

    let state: EditorState;
    try {
      state = EditorState.create({ doc: source, extensions: [markdown(), extension] });
    } finally {
      dateNow.mockRestore();
    }

    const stateTree = syntaxTree(state!);
    expect(syntaxTreeAvailable(state!, source.length)).toBe(false);
    const parsedTree = ensureSyntaxTree(state!, source.length, 1000);
    expect(parsedTree).not.toBeNull();
    expect(syntaxTreeAvailable(state!, source.length)).toBe(true);
    expect(syntaxTree(state!)).toBe(stateTree);
    expect(parsedTree).not.toBe(stateTree);

    const parent = document.body.appendChild(document.createElement("div"));
    const view = new EditorView({ parent, state: state! });
    views.push(view);
    expect([...view.contentDOM.querySelectorAll<HTMLAnchorElement>("a[data-wiki-page-id]")].map((anchor) => anchor.textContent))
      .toEqual(["Target"]);
    expect(view.state.doc.toString()).toBe(source);
  });

  it("parses target, alias and heading while requiring an exact resolved map entry", () => {
    expect(parseResolvedWikiLinks("[[ Target #walk | Read this ]] [[Target]] [[Missing]]", targets)).toEqual([
      { from: 18, to: 27, tokenFrom: 0, tokenTo: 30, targetLabel: "Target", displayText: "Read this", heading: "walk" },
      { from: 33, to: 39, tokenFrom: 31, tokenTo: 41, targetLabel: "Target", displayText: "Target" },
    ]);
  });

  it("keeps markup bytes and exposes only resolved visible text as links outside code, frontmatter, HTML and escapes", () => {
    const source = [
      "---", "title: [[Target]]", "---", "[[Target]]",
      "```md", "[[Target]]", "```", "    [[Target]]",
      "before `[[Target]]` after", "prose <span>[[Target]]</span>",
      "\\[[Target]]", "[[Target|alias]] [[Missing]]",
      "[[Target",
    ].join("\n");
    const { view } = make(source);
    const anchors = [...view.contentDOM.querySelectorAll<HTMLAnchorElement>("a[data-wiki-page-id]")];
    expect(anchors.map((anchor) => anchor.textContent)).toEqual(["Target", "alias"]);
    expect(anchors[0].getAttribute("href")).toBe("#concept:page-target");
    expect(view.contentDOM.textContent).not.toContain("[[Missing]]");
    expect(view.contentDOM.querySelector(".cm-wiki-page-missing")?.textContent).toBe("Missing");
    expect(view.contentDOM.textContent).toContain("[[Target");
    expect(view.contentDOM.textContent).not.toContain("[[Target|alias]]");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("numbers memories cited by id instead of showing the id", () => {
    expect(parseMemoryIdReferences("a [[mem_cf225d66e2a0]] b [mem_379c5ef87c10] c (source: mem_cf225d66e2a0) `mem_00000000aaaa`", 3)
      .map((reference) => [reference.memoryId, reference.number])).toEqual([
      ["mem_cf225d66e2a0", 3], ["mem_379c5ef87c10", 4], ["mem_cf225d66e2a0", 3], ["mem_00000000aaaa", 5],
    ]);
    const source = "Cache per daemon [[mem_cf225d66e2a0]][[mem_379c5ef87c10]]. Again [mem_cf225d66e2a0] and `mem_00000000aaaa`.";
    const { view } = make(source);
    const chips = [...view.contentDOM.querySelectorAll<HTMLAnchorElement>("a.reference-link--memory")];
    expect(chips.map((chip) => [chip.textContent, chip.getAttribute("href")])).toEqual([
      ["1", "#memory:mem_cf225d66e2a0"], ["2", "#memory:mem_379c5ef87c10"], ["1", "#memory:mem_cf225d66e2a0"],
    ]);
    expect(view.contentDOM.textContent).not.toContain("mem_cf225d66e2a0");
    expect(view.contentDOM.textContent).toContain("`mem_00000000aaaa`");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("keeps links working on a line whose code mentions angle brackets", () => {
    const source = "[[Target]] stores `Vec<Source>` at `<db_path>/cache` [[Missing]].";
    const { view } = make(source);
    const anchors = [...view.contentDOM.querySelectorAll<HTMLAnchorElement>("a[data-wiki-page-id]")];
    expect(anchors.map((anchor) => anchor.textContent)).toEqual(["Target"]);
    expect(view.contentDOM.querySelector(".cm-wiki-page-missing")?.textContent).toBe("Missing");
    expect(view.contentDOM.textContent).not.toContain("[[");
  });

  it("shows a link to the page itself as plain text and a page not written yet as a quiet name, brackets hidden", () => {
    const source = "[[Launch]] is the record. See [[Retro|the retro]] and `[[Code]]`.";
    const { view } = make(source, targets, { selfTitle: "launch", labels: { page: "Page", memory: "Memory", source: "Source", authored: "Yours", unverified: "Unverified", missing: "No page yet" } });
    expect(view.contentDOM.textContent).toBe("Launch is the record. See the retro and `[[Code]]`.");
    expect(view.contentDOM.querySelector(".cm-wiki-page-self")?.textContent).toBe("Launch");
    const missing = view.contentDOM.querySelector(".cm-wiki-page-missing")!;
    expect(missing.textContent).toBe("the retro");
    expect(missing.getAttribute("title")).toBe("No page yet");
    expect(view.contentDOM.querySelectorAll("a")).toHaveLength(0);
    expect(view.state.doc.toString()).toBe(source);
  });

  // Hidden text beside the caret would push the next letter out of the link.
  it.each([
    ["a space, page not written yet", "See [[Packing ]]", "See Packing "],
    ["a space, page exists", "See [[Target ]]", "See Target "],
    ["a full-width space", "See [[Packing\u3000]]", "See Packing\u3000"],
    ["the bar before other words", "See [[Target|]]", "See Target|"],
    ["the mark before a heading", "See [[Target#]]", "See Target#"],
    ["a heading half typed", "See [[Target#Th]]", "See Target#Th"],
  ])("UX-SAVE-6 keeps the caret inside a link while it is being typed: %s", (_name, source, shown) => {
    const { view } = make(source);
    view.focus();
    const caret = source.length - 2;
    view.dispatch({ selection: { anchor: caret }, userEvent: "input.type" });
    expect(view.contentDOM.textContent).toBe(shown);
    for (const ranges of view.state.facet(EditorView.atomicRanges)) {
      ranges(view).between(caret, caret, (from) => { expect(from).toBe(caret); });
    }
    view.dispatch({ selection: { anchor: 0 } });
    expect(view.contentDOM.textContent).toBe(/^See \w+/.exec(shown)![0]);
  });

  it("reads a plain link to a renamed page as its new name, leaving aliases and the stored text alone", () => {
    const source = "Read [[Target]] or [[Target|my shorthand]].";
    const { view } = make(source, targets, { pageTitles: new Map([["page-target", "Renamed target"]]) });
    const anchors = [...view.contentDOM.querySelectorAll<HTMLAnchorElement>("a[data-wiki-page-id]")];
    expect(anchors.map((anchor) => anchor.textContent)).toEqual(["Renamed target", "my shorthand"]);
    expect(anchors[0].getAttribute("aria-label")).toBe("Renamed target");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("keeps a page name that holds \" #\" whole instead of cutting it at the heading mark", () => {
    const source = "See [[P0 #1 reranker]] and [[City Walk#day]].";
    const { view } = make(source);
    expect(view.contentDOM.querySelector(".cm-wiki-page-missing")?.textContent).toBe("P0 #1 reranker");
    expect(view.contentDOM.querySelector("a")?.textContent).toBe("City Walk");
  });

  it("conceals resolved syntax until the arrow keys reach it, including CJK aliases and blur", () => {
    const source = "[[Target|alias]] then [[City Walk#day|城市散步]]";
    const { view } = make(source);
    const firstFrom = source.indexOf("[[Target|alias]]");
    const firstTo = firstFrom + "[[Target|alias]]".length;
    view.dispatch({ selection: { anchor: source.length } });
    view.focus();
    expect(view.contentDOM.textContent).toContain("alias then 城市散步");
    expect(view.contentDOM.textContent).not.toContain("[[Target|alias]]");
    expect(view.contentDOM.textContent).not.toContain("[[City Walk#day|城市散步]]");
    expect(view.state.doc.toString()).toBe(source);

    view.dispatch({ selection: { anchor: firstFrom + 10 }, userEvent: "select.pointer" });
    expect(view.contentDOM.textContent).not.toContain("[[Target|alias]]");
    view.dispatch({ selection: { anchor: firstTo }, userEvent: "select" });
    expect(view.contentDOM.textContent).toContain("[[Target|alias]]");
    view.dispatch({ selection: { anchor: firstTo + 2 }, userEvent: "select" });
    expect(view.contentDOM.textContent).not.toContain("[[Target|alias]]");

    view.dispatch({ selection: { anchor: firstTo }, userEvent: "select" });
    view.contentDOM.blur();
    expect(view.contentDOM.textContent).not.toContain("[[Target|alias]]");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("keeps the page drawn as it is during composition, revealed or not", () => {
    const source = "[[Target|alias]]";
    const { view } = make(source);
    view.focus();
    view.dispatch({ effects: setWritingCompositionActive.of(true) });
    expect(view.contentDOM.textContent).toBe("alias");
    view.dispatch({ effects: setWritingCompositionActive.of(false) });
    view.dispatch({ selection: { anchor: source.length }, userEvent: "select" });
    view.dispatch({ effects: setWritingCompositionActive.of(true) });
    expect(view.contentDOM.textContent).toContain(source);
    expect(view.state.doc.toString()).toBe(source);
    view.dispatch({ effects: setWritingCompositionActive.of(false) });
    expect(view.contentDOM.textContent).toContain(source);
    view.dispatch({ selection: { anchor: source.length }, userEvent: "select.search" });
    view.contentDOM.blur();
    expect(view.contentDOM.textContent).toBe("alias");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("updates resolved links without replacing the editor and preserves source during activation", () => {
    const source = "[[City Walk|two days]]";
    const { view, onActivate } = make(source, new Map());
    expect(view.contentDOM.querySelector("a[data-wiki-page-id]")).toBeNull();
    view.dispatch({ effects: setResolvedWikiLinkTargets(targets) });
    const anchor = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-wiki-page-id]")!;
    expect(anchor.dataset.wikiPageId).toBe("page-city");
    anchor.click();
    expect(onActivate).toHaveBeenCalledWith("page-city", anchor);
    expect(view.state.doc.toString()).toBe(source);
  });

  it("keeps the original link target stable through native pointer selection and releases after click", () => {
    const source = "[[Target|alias]]";
    const { view, onActivate } = make(source);
    view.dispatch({ selection: { anchor: source.length } });
    view.focus();
    const anchor = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-wiki-page-id]")!;
    const pointerDown = new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0 });
    anchor.dispatchEvent(pointerDown);
    view.dispatch({ selection: { anchor: 5 } });
    expect(view.contentDOM.querySelector("a[data-wiki-page-id]")).toBe(anchor);
    expect(view.contentDOM.textContent).not.toContain(source);
    expect(view.state.doc.toString()).toBe(source);

    anchor.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, cancelable: true, button: 0 }));
    const click = new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
    anchor.dispatchEvent(click);
    expect(click.defaultPrevented).toBe(true);
    expect(onActivate).toHaveBeenCalledWith("page-target", anchor);
    expect(view.state.doc.toString()).toBe(source);
    expect(view.contentDOM.textContent).toBe("alias");
  });

  it("holds a shortened path still while clicking a citation on the same line", () => {
    const source = "Check `docs/release/notes.md` for the details [1].";
    const citation = { occurrence: 1, marker: 1, source_kind: "memory" as const, locator: "m", score: 0, status: "unevaluated" as const, scope: "sentence" as const, historical: true };
    const { view, onReferenceActivate } = make(source, targets, { citations: [citation] });
    view.dispatch({ effects: StateEffect.appendConfig.of(writingPresentation()) });
    const anchor = view.contentDOM.querySelector<HTMLAnchorElement>("a.cm-citation-link")!;
    const path = () => view.contentDOM.querySelector(".cm-writing-file-path");
    expect(path()).toHaveTextContent("notes.md");
    anchor.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0 }));
    view.focus();
    view.dispatch({ effects: setEditorReferenceContext({ citations: [citation], sourcesLoading: false }) });
    view.dispatch({ selection: { anchor: source.indexOf("[1]") } });
    expect(path()).toHaveTextContent("notes.md");
    anchor.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, button: 0 }));
    anchor.click();
    expect(onReferenceActivate).toHaveBeenCalledOnce();
    expect(path()).toHaveTextContent("notes.md");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("does not follow a reference retargeted during a press", () => {
    const { view, onActivate } = make("See [[Target]]");
    const anchor = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-wiki-page-id]")!;
    anchor.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0 }));
    view.dispatch({ effects: setResolvedWikiLinkTargets(new Map([["target", "other"]])) });
    anchor.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, button: 0 }));
    anchor.click();
    expect(onActivate).not.toHaveBeenCalled();
    expect(view.contentDOM.querySelector("a[data-wiki-page-id]")).toHaveAttribute("data-wiki-page-id", "other");
  });

  it("preserves a drag selection and removes document pointer listeners when the editor is destroyed", () => {
    const source = "[[Target|alias]]";
    const { view, onActivate } = make(source);
    view.dispatch({ selection: { anchor: source.length } });
    view.focus();
    const anchor = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-wiki-page-id]")!;
    const remove = vi.spyOn(document, "removeEventListener");
    anchor.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0 }));
    view.dispatch({ selection: { anchor: 5, head: 9 } });
    document.body.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, button: 0 }));
    expect(view.state.selection.main.from).toBe(5);
    expect(view.state.selection.main.to).toBe(9);
    expect(onActivate).not.toHaveBeenCalled();
    expect(view.contentDOM.textContent).toBe("alias");

    anchor.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0 }));
    view.destroy();
    expect(remove).toHaveBeenCalledWith("pointerup", expect.any(Function), true);
    expect(remove).toHaveBeenCalledWith("pointercancel", expect.any(Function), true);
    remove.mockRestore();
    views.splice(views.indexOf(view), 1);
  });

  it("activates the focused link when CodeMirror retargets Enter to its editing host", () => {
    const source = "[[Target|alias]]";
    const { view, onActivate } = make(source);
    const anchor = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-wiki-page-id]")!;
    anchor.focus();
    expect(document.activeElement).toBe(anchor);

    // Browser editing hosts can become active again before dispatching keyboard input.
    view.contentDOM.tabIndex = 0;
    view.contentDOM.focus();
    expect(document.activeElement).toBe(anchor);
    const enter = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "Enter" });
    (document.activeElement as HTMLElement).dispatchEvent(enter);

    expect(enter.defaultPrevented).toBe(true);
    expect(onActivate).toHaveBeenCalledWith("page-target", anchor);
    expect(view.state.doc.toString()).toBe(source);
  });

  it("leaves modified Enter and reverse Tab to their normal keyboard behavior", () => {
    const { view, onActivate } = make("[[Target|alias]]");
    const anchor = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-wiki-page-id]")!;
    anchor.focus();
    const modifiedEnter = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "Enter", ctrlKey: true });
    anchor.dispatchEvent(modifiedEnter);
    expect(modifiedEnter.defaultPrevented).toBe(false);
    expect(onActivate).not.toHaveBeenCalled();

    anchor.focus();
    const reverseTab = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "Tab", shiftKey: true });
    anchor.dispatchEvent(reverseTab);
    expect(reverseTab.defaultPrevented).toBe(false);
    expect(onActivate).not.toHaveBeenCalled();
  });

  it("does not reuse link focus after another key, selection movement, text input, or pointerdown", () => {
    const scenarios = ["other-key", "selection", "text-input", "pointerdown"] as const;
    for (const scenario of scenarios) {
      const source = "[[Target|alias]]";
      const { view, onActivate } = make(source);
      const anchor = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-wiki-page-id]")!;
      anchor.focus();
      view.contentDOM.tabIndex = 0;
      view.contentDOM.focus();
      expect(document.activeElement).toBe(anchor);

      if (scenario === "other-key") {
        const other = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "x" });
        anchor.dispatchEvent(other);
        expect(other.defaultPrevented).toBe(false);
      } else if (scenario === "selection") {
        view.dispatch({ selection: { anchor: 1 } });
      } else if (scenario === "text-input") {
        view.dispatch({ changes: { from: 0, insert: "x" } });
      } else {
        view.contentDOM.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0 }));
      }

      view.contentDOM.focus();
      const enter = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "Enter" });
      view.contentDOM.dispatchEvent(enter);
      expect(enter.defaultPrevented, scenario).toBe(false);
      expect(onActivate, scenario).not.toHaveBeenCalled();
    }
  });

  it("leaves drag selection and Alt-click in editing, never navigates during IME, and opens on focused Enter", () => {
    const { view, onActivate, onPreview, onPreviewLeave } = make("[[Target]]");
    const anchor = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-wiki-page-id]")!;
    view.dispatch({ selection: { anchor: 0, head: 2 } });
    const dragClick = new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
    anchor.dispatchEvent(dragClick);
    expect(dragClick.defaultPrevented).toBe(true);
    expect(onActivate).not.toHaveBeenCalled();
    view.dispatch({ selection: { anchor: 0 } });
    const altClick = new MouseEvent("click", { bubbles: true, cancelable: true, button: 0, altKey: true });
    anchor.dispatchEvent(altClick);
    expect(altClick.defaultPrevented).toBe(true);
    expect(onActivate).not.toHaveBeenCalled();
    anchor.focus();
    const composingEnter = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "Enter", isComposing: true });
    anchor.dispatchEvent(composingEnter);
    expect(onActivate).not.toHaveBeenCalled();
    expect(composingEnter.defaultPrevented).toBe(false);
    const enter = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, key: "Enter" });
    anchor.dispatchEvent(enter);
    expect(enter.defaultPrevented).toBe(true);
    expect(onActivate).toHaveBeenCalledWith("page-target", anchor);
    expect(view.state.doc.toString()).toBe("[[Target]]");
    expect(onPreview).toHaveBeenCalledWith("page-target", anchor, true);
    anchor.dispatchEvent(new FocusEvent("focusout", { bubbles: true, relatedTarget: document.body }));
    expect(onPreviewLeave).toHaveBeenCalledOnce();
  });
});


describe("canonical references share editor behavior", () => {
  it("renders exact page and memory IDs, preserves source, and does not guess external links", () => {
    const source = "[筆記](#concept:p-1) [記憶](#memory:m-1) [網站](https://example.org) ` [code](#memory:m-1)`";
    const { view, onReferenceActivate, onReferencePreview } = make(source);
    const links = [...view.contentDOM.querySelectorAll<HTMLAnchorElement>("a[data-inline-reference-key]")];
    expect(links.map(link => link.textContent)).toEqual(["筆記", "記憶"]);
    expect(links[1].classList.contains("reference-link--memory")).toBe(true);
    links[1].dispatchEvent(new MouseEvent("pointerover", { bubbles: true }));
    expect(onReferencePreview).toHaveBeenCalledWith({ kind: "memory", id: "m-1" }, links[1], false);
    links[1].click();
    expect(onReferenceActivate).toHaveBeenCalledWith({ kind: "memory", id: "m-1" }, links[1]);
    expect(view.state.doc.toString()).toBe(source);
    view.focus();
    view.dispatch({ selection: { anchor: source.indexOf("[記憶") }, userEvent: "select" });
    expect(view.contentDOM.textContent).toContain("[記憶](#memory:m-1)");
    view.contentDOM.blur();
    expect(view.contentDOM.textContent).not.toContain("[記憶](#memory:m-1)");
  });

  it("keeps backend citation ordinals across code and removes stale targets when metadata clears", () => {
    const source = "`[1]` content [2] then [3].";
    const citations = [1, 2, 3].map(marker => ({ occurrence: marker, marker, source_kind: marker === 2 ? "memory" as const : "external_file" as const,
      locator: marker === 2 ? "m-2" : "folder::/tmp/demo.md", score: 1, status: marker === 3 ? "unverified" as const : "verified" as const, scope: "sentence" as const }));
    const { view, onReferencePreview } = make(source, targets, { citations });
    const links = [...view.contentDOM.querySelectorAll<HTMLAnchorElement>("a[data-inline-reference-key]")];
    expect(links.map(link => link.textContent)).toEqual(["2", "3"]);
    expect(links[1]).toHaveClass("reference-link--source", "reference-link--unverified");
    expect(links.every(link => link.classList.contains("cm-citation-link"))).toBe(true);
    expect(links[1]).toHaveAttribute("aria-label", "3, source, Unverified");
    links[1].dispatchEvent(new MouseEvent("pointerover", { bubbles: true }));
    expect(onReferencePreview.mock.calls[0][0]).toMatchObject({ kind: "citation", citation: citations[2] });
    view.dispatch({ effects: setEditorReferenceContext({ citations: [] }) });
    expect(view.contentDOM.querySelector("a[data-inline-reference-key]")).toBeNull();
    expect(view.state.doc.toString()).toBe(source);
  });

  it("UX-WHO-11 gives no unconfirmed mark to a historical citation", () => {
    const source = "content [1].";
    const citations = [{ occurrence: 1, marker: 1, source_kind: "memory" as const, locator: "m-1", score: 0.1, status: "unverified" as const, scope: "sentence" as const, historical: true }];
    const { view } = make(source, targets, { citations });
    const link = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-inline-reference-key]");
    expect(link).not.toBeNull();
    expect(link).not.toHaveClass("reference-link--unverified");
  });

  it("keeps unchecked citation links actionable and labels them as unchecked", () => {
    const citation = { occurrence: 1, marker: 1, source_kind: "external_file" as const, locator: "folder::/tmp/demo.md", score: 1, status: "unevaluated" as const, scope: "sentence" as const };
    const { view, onReferenceActivate } = make("[1]", targets, { citations: [citation], labels: {
      page: "Page", memory: "Memory", source: "Source", authored: "Yours", unverified: "Unverified", unevaluated: "Source not checked yet",
    } });
    const link = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-inline-reference-key]");
    expect(link).toHaveClass("reference-link--source", "reference-link--unevaluated");
    expect(link).toHaveAttribute("aria-label", "1, Source, Source not checked yet");
    expect(link).toHaveAttribute("href", "#citation:1");
    link?.click();
    expect(onReferenceActivate).toHaveBeenCalled();
  });

  it("leaves markers raw when the map mismatches or a marker is escaped, HTML, or frontmatter", () => {
    const citation = { occurrence: 1, marker: 1, source_kind: "memory" as const, locator: "m-1", score: 1, status: "verified" as const, scope: "sentence" as const };
    const { view } = make("[1] [2]", targets, { citations: [citation] });
    expect(view.contentDOM.querySelector("a[data-inline-reference-key]")).toBeNull();
    expect(view.contentDOM.textContent).toContain("[1] [2]");
    for (const source of ["\\[1]", "<span>[1]</span>", "---\nvalue: [1]\n---\nbody"]) {
      const { view: excluded } = make(source, targets, { citations: [citation] });
      expect(excluded.contentDOM.querySelector("a[data-inline-reference-key]")).toBeNull();
    }
  });
});


it("retains touch identity through WebKit's delayed compatibility mouse click", async () => {
  const source = "[memory](#memory:m-1)";
  const { view, onReferenceActivate, onReferencePreview } = make(source);
  const anchor = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-inline-reference-key]")!;
  const down = new MouseEvent("pointerdown", { bubbles: true, button: 0 });
  Object.defineProperty(down, "pointerType", { value: "touch" });
  anchor.dispatchEvent(down);
  anchor.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, button: 0 }));
  view.contentDOM.dispatchEvent(new FocusEvent("blur"));
  await new Promise(resolve => setTimeout(resolve, 10));
  const finalAnchor = view.contentDOM.querySelector<HTMLAnchorElement>("a[data-inline-reference-key]")!;
  finalAnchor.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
  expect(onReferenceActivate).not.toHaveBeenCalled();
  expect(onReferencePreview).toHaveBeenCalledWith({ kind: "memory", id: "m-1" }, finalAnchor, false);
  expect(view.state.doc.toString()).toBe(source);
});
