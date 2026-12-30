// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { deleteCharBackward, deleteCharForward } from "@codemirror/commands";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { forceParsing } from "@codemirror/language";
import { EditorSelection, EditorState, type RangeSet } from "@codemirror/state";
import { Decoration, EditorView } from "@codemirror/view";
import { installCodeMirrorDomPolyfills } from "./editorTestUtils";
import { prepareMarkdownSource, serializeMarkdownSource } from "./markdownSourceContract";
import {
  filePathName,
  orderedMarkerEm,
  setWritingCompositionActive,
  writingPresentation,
} from "./writingPresentation";
import { markdownBlocks } from "./markdownBlocks";
import { resetAttachmentsDirForTest } from "../../../lib/pageAttachments";

beforeAll(() => installCodeMirrorDomPolyfills());

const liveViews: EditorView[] = [];

afterEach(() => {
  for (const view of liveViews.splice(0)) view.destroy();
  document.body.replaceChildren();
});

function makeView(
  doc: string,
  options: {
    selection?: EditorSelection;
    language?: boolean;
    focused?: boolean;
    onDocumentUpdate?: () => void;
  } = {},
): EditorView {
  const parent = document.createElement("div");
  document.body.append(parent);
  const extensions = [
    ...(options.language === false
      ? []
      : [
          markdown({
            base: markdownLanguage,
            addKeymap: false,
            pasteURLAsLink: false,
            completeHTMLTags: false,
          }),
        ]),
    writingPresentation(),
    ...(options.onDocumentUpdate
      ? [
          EditorView.updateListener.of((update) => {
            if (update.docChanged) options.onDocumentUpdate?.();
          }),
        ]
      : []),
  ];
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc,
      selection: options.selection,
      extensions,
    }),
  });
  if (options.focused !== false) view.focus();
  liveViews.push(view);
  return view;
}

function settleFocusChange(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 15));
}

interface PresentationRange {
  from: number;
  to: number;
}

function rangesFromSet(set: RangeSet<Decoration>, docLength: number): PresentationRange[] {
  const ranges: PresentationRange[] = [];
  set.between(0, docLength, (from, to, value) => {
    if (
      value instanceof Decoration &&
      (value.spec as { writingConceal?: boolean }).writingConceal
    ) {
      ranges.push({ from, to });
    }
  });
  return ranges.sort((left, right) => left.from - right.from || left.to - right.to);
}

function concealedDecorationRanges(view: EditorView): PresentationRange[] {
  const ranges: PresentationRange[] = [];
  for (const source of view.state.facet(EditorView.decorations)) {
    const set = typeof source === "function" ? source(view) : source;
    ranges.push(...rangesFromSet(set, view.state.doc.length));
  }
  return ranges.sort((left, right) => left.from - right.from || left.to - right.to);
}

function concealedAtomicRanges(view: EditorView): PresentationRange[] {
  const ranges: PresentationRange[] = [];
  for (const source of view.state.facet(EditorView.atomicRanges)) {
    ranges.push(...rangesFromSet(source(view), view.state.doc.length));
  }
  return ranges.sort((left, right) => left.from - right.from || left.to - right.to);
}

function rangeFor(source: string, text: string, offset = 0): PresentationRange {
  const from = source.indexOf(text, offset);
  if (from < 0) throw new Error(`Expected ${JSON.stringify(text)} in source`);
  return { from, to: from + text.length };
}

describe("writingPresentation", () => {
  it("names a file path by its file and leaves other code alone", () => {
    expect(filePathName("~/.wenlan/specs/wenlan/2026-09-04-launch-day-runbook.md")).toBe("2026-09-04-launch-day-runbook.md");
    expect(filePathName("/Users/me/notes.txt")).toBe("notes.txt");
    expect(filePathName("docs/plan.md")).toBe("plan.md");
    expect(filePathName("specs/wenlan/archive/")).toBe("archive/");
    expect(filePathName("DESIGN.md")).toBe("DESIGN.md");
    expect(filePathName("/f/water glints 1.mp4")).toBe("water glints 1.mp4");
    expect(filePathName("C:\\f\\boat.mov")).toBe("boat.mov");
    for (const code of ["main", "a/b", "and/or", "https://x.y/a.md", "npm run build", "a//b.md", "Arc<dyn LlmProvider>", ".html", "lib.rs", "v1.2"]) {
      expect(filePathName(code)).toBeNull();
    }
  });

  it("gives a followed file, and no other, a place for its state that goes with it", () => {
    const states = { show: vi.fn(), hide: vi.fn() };
    const view = new EditorView({
      parent: document.body.appendChild(document.createElement("div")),
      state: EditorState.create({ doc: "Glints `/f/glints.mp4` and `~/code/main.rs`.", extensions: [markdown(), writingPresentation(states)] }),
    });
    expect(states.show.mock.calls.map(([, path]) => path)).toEqual(["/f/glints.mp4"]);
    const [place] = states.show.mock.calls[0];
    expect(place.previousElementSibling?.textContent).toBe("glints.mp4");
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: "None" } });
    expect(states.hide).toHaveBeenCalledWith(place);
    view.destroy();
  });

  it("gives a file named in a table cell its state too", () => {
    const states = { show: vi.fn(), hide: vi.fn() };
    const table = "| Shot | File |\n| --- | --- |\n| Boat | `/f/boat.mov` |\n| Boat again | Also `/f/boat.mov` |";
    const view = new EditorView({
      parent: document.body.appendChild(document.createElement("div")),
      state: EditorState.create({
        doc: `Shots\n\n${table}`,
        extensions: [
          markdown({ base: markdownLanguage }),
          writingPresentation(states),
          markdownBlocks({ labels: () => ({}) as never, cellExtensions: () => writingPresentation(states) }),
        ],
      }),
    });
    const places = [...view.dom.querySelectorAll<HTMLElement>("td [data-file-state]")];
    expect(places).toHaveLength(2);
    for (const place of places) expect(states.show).toHaveBeenCalledWith(place, "/f/boat.mov");
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: "None" } });
    for (const place of places) expect(states.hide).toHaveBeenCalledWith(place);
    view.destroy();
  });

  it("shows an inline file path as its file name, with the whole path on hover, until the arrow keys reach it", () => {
    const source = "The runbook is `~/.wenlan/specs/run.md` here and `code` stays.";
    const view = makeView(source, { selection: EditorSelection.single(0), focused: true });
    const chip = view.contentDOM.querySelector(".cm-writing-file-path");
    expect(chip?.textContent).toBe("run.md");
    expect(chip?.getAttribute("title")).toBe("~/.wenlan/specs/run.md");
    expect(view.contentDOM.textContent).not.toContain("~/.wenlan");
    expect(view.contentDOM.querySelector(".cm-writing-inline-code")?.textContent).toContain("code");

    view.dispatch({ selection: EditorSelection.single(source.indexOf("`~")), userEvent: "select.pointer" });
    expect(view.contentDOM.querySelector(".cm-writing-file-path")).not.toBeNull();
    view.dispatch({ selection: EditorSelection.single(source.indexOf("`~")), userEvent: "select" });
    expect(view.contentDOM.querySelector(".cm-writing-file-path")).toBeNull();
    expect(view.contentDOM.textContent).toContain("~/.wenlan/specs/run.md");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("renders common parsed Markdown as live preview and keeps unknown syntax literal", () => {
    const source = [
      "# Heading #   ",
      "",
      "**bold** and *italic* and `code`",
      "- bullet",
      "1. ordered",
      "- [ ] task",
      "",
      "> quote",
      "",
      "[link](target)",
      "",
      "---",
      "",
      "~~strike~~",
      "",
      "[[Wiki]] ![[embed]]",
      "::: malformed ** marker",
      "away",
    ].join("\n");
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
    });

    const bold = source.indexOf("**bold**");
    const italic = source.indexOf("*italic*");
    const code = source.indexOf("`code`");
    const bullet = source.indexOf("- bullet");
    const ordered = source.indexOf("1. ordered");
    const task = source.indexOf("- [ ] task");
    const quote = source.indexOf("> quote");
    const link = source.indexOf("[link](target)");
    const horizontalRule = source.indexOf("---");
    const strike = source.indexOf("~~strike~~");
    const expected = [
      { from: 0, to: 2 },
      rangeFor(source, "#", source.indexOf("Heading") + "Heading".length),
      { from: bold, to: bold + 2 },
      { from: bold + 6, to: bold + 8 },
      { from: italic, to: italic + 1 },
      { from: italic + 7, to: italic + 8 },
      { from: code, to: code + 1 },
      { from: code + 5, to: code + 6 },
      { from: bullet, to: bullet + 2 },
      { from: ordered, to: ordered + 3 },
      { from: task, to: task + 2 },
      { from: task + 2, to: task + 5 },
      { from: quote, to: quote + 2 },
      { from: link, to: link + 1 },
      { from: link + 5, to: link + "[link](target)".length },
      { from: horizontalRule, to: horizontalRule + 3 },
      { from: strike, to: strike + 2 },
      { from: strike + 8, to: strike + 10 },
    ];

    expect(view.dom).toHaveAttribute("data-editor-presentation-mode", "writing");
    expect(concealedDecorationRanges(view)).toEqual(expected);
    expect(concealedAtomicRanges(view)).toEqual(expected);
    expect(view.state.doc.toString()).toBe(source);
    expect(view.contentDOM.textContent).toContain("Heading    ");
    expect(view.contentDOM.textContent).toContain("bold and italic and code");
    expect(view.contentDOM.textContent).toContain("[[Wiki]] ![[embed]]");
    expect(view.contentDOM.textContent).toContain("::: malformed ** marker");
    expect(view.contentDOM.textContent).not.toContain("[link](target)");
    expect(view.contentDOM.textContent).not.toContain("> quote");
    expect(view.contentDOM.querySelector('[data-writing-list-marker="bullet"]'))
      .toHaveTextContent("•");
    expect(view.contentDOM.querySelector('[data-writing-list-marker="ordered"]'))
      .toHaveTextContent("1.");
    expect(view.contentDOM.querySelector(".cm-writing-task-checkbox"))
      .toHaveAttribute("type", "checkbox");
    expect(view.contentDOM.querySelector(".cm-writing-blockquote")).not.toBeNull();
    expect(view.contentDOM.querySelector(".cm-writing-link")).toHaveTextContent("link");
    expect(view.contentDOM.querySelector(".cm-writing-horizontal-rule")).not.toBeNull();
    expect(view.contentDOM.querySelector(".cm-writing-strikethrough"))
      .toHaveTextContent("strike");
  });

  it("widens a nested list item's leading spaces without changing the source", () => {
    const source = "- top\n  - nested\n\t1. tabbed\n> - quoted";
    const view = makeView(source, { selection: EditorSelection.single(0) });

    const indents = [...view.contentDOM.querySelectorAll(".cm-writing-list-indent")];
    expect(indents.map((node) => node.textContent)).toEqual(["  ", "\t"]);
    expect(view.state.doc.toString()).toBe(source);
  });

  it("lines an item's own continuation line up under its text, not a nested item", () => {
    const source = "- clip.mp4\n  SHA-256: abc\n  - nested\n    more\n- next";
    const view = makeView(source, { selection: EditorSelection.single(source.length) });

    const continuations = [...view.contentDOM.querySelectorAll(".cm-writing-list-continuation")];
    expect(continuations.map((node) => node.textContent)).toEqual(["  ", "  "]);
    expect(continuations[0].closest(".cm-line")).toHaveTextContent("SHA-256: abc");
    expect(continuations[1].closest(".cm-line")).toHaveTextContent("more");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("reads a bracket with no link behind it as text, not a link", () => {
    const source = "Claim [VERIFIED] and [docs](https://wenlan.app) cite [1] and [ref] [SEEN https://wenlan.app/docs].\n\n[ref]: https://wenlan.app";
    const view = makeView(source, { selection: EditorSelection.single(source.length) });

    const plain = [...view.contentDOM.querySelectorAll(".cm-writing-plain-brackets")];
    expect(plain.map((node) => node.textContent)).toEqual(["[VERIFIED]", "[SEEN wenlan.app/docs]"]);
    // The address inside stays a link to open.
    expect(plain[1].querySelector(".cm-writing-link-external")).toHaveTextContent("wenlan.app/docs");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("wraps a long list item back to its text, not under the bullet", () => {
    const source = "- top\n  - nested\n1. first";
    const view = makeView(source, { selection: EditorSelection.single(source.length) });

    const lines = [...view.contentDOM.querySelectorAll<HTMLElement>(".cm-writing-list-item")];
    expect(lines.map((line) => line.style.paddingLeft)).toEqual([
      "calc(1.35em)",
      "calc(2.75em)",
      "calc(1.64em)",
    ]);
    expect(lines[0].style.textIndent).toMatch(/^calc\(-/);
  });

  it("keeps an ordered marker on one line, wide enough for a monospace font", () => {
    const view = makeView("1. Tag the version\n2. Watch the deploy", { selection: EditorSelection.single(0) });
    const markers = [...view.contentDOM.querySelectorAll<HTMLElement>('[data-writing-list-marker="ordered"]')];
    expect(markers.map((marker) => marker.textContent)).toEqual(["1.", "2."]);
    // Two characters at a monospace 0.6em are 1.2em; the box leaves room for the gap too.
    expect(parseFloat(markers[0].style.width)).toBeGreaterThanOrEqual(1.2 + 0.35);
    expect(orderedMarkerEm(3)).toBeGreaterThanOrEqual(1.8 + 0.35);
  });

  it("spaces a heading the same with or without blank source lines around it", () => {
    const source = "Intro\n## Tight\nBody\n\n## Loose\n\nBody\n## Last";
    const view = makeView(source, { selection: EditorSelection.single(0) });

    const headings = [...view.contentDOM.querySelectorAll(".cm-writing-heading")];
    expect(headings.map((line) => [
      line.textContent,
      line.classList.contains("cm-writing-heading-space-above"),
      line.classList.contains("cm-writing-heading-space-below"),
    ])).toEqual([
      ["Tight", true, true],
      ["Loose", false, false],
      ["Last", true, false],
    ]);
    // The blank line under "Loose" is narrowed to the same half-line gap.
    const gaps = [...view.contentDOM.querySelectorAll(".cm-writing-heading-gap")];
    expect(gaps).toHaveLength(1);
    expect(gaps[0].previousElementSibling).toHaveTextContent("Loose");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("marks only browser-bound links, labelled or bare, as external", () => {
    const source = [
      "See [docs](https://wenlan.app/docs) and [[Wiki]].",
      "",
      "Bare https://github.com/wenlan-app/wenlan/ here.",
      "",
      "[local](#concept:p-1)",
    ].join("\n");
    const view = makeView(source, { selection: EditorSelection.single(source.length) });

    const external = [...view.contentDOM.querySelectorAll(".cm-writing-link-external")];
    expect(external.map((node) => node.textContent)).toEqual([
      "docs",
      "github.com/wenlan-app/wenlan",
    ]);
    expect(view.contentDOM.textContent).not.toContain("https://");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("keeps marks hidden for a click, a selection and a caret mid-word", async () => {
    const source = "# Heading\n\n> quoted\n\n**bold** and *italic* [link](https://example.com)\naway";
    const onDocumentUpdate = vi.fn();
    const view = makeView(source, { selection: EditorSelection.single(source.length), onDocumentUpdate });
    await settleFocusChange();
    const initial = concealedDecorationRanges(view);
    expect(initial).toHaveLength(8);

    for (const text of ["Heading", "quoted", "bold", "italic", "link"]) {
      const at = source.indexOf(text);
      for (const userEvent of ["select.pointer", "select"]) {
        view.dispatch({ selection: EditorSelection.single(at + 2), userEvent });
        expect(concealedDecorationRanges(view)).toEqual(initial);
      }
    }
    view.dispatch({ selection: EditorSelection.single(0, source.length), userEvent: "select" });
    expect(concealedDecorationRanges(view)).toEqual(initial);
    expect(view.state.doc.toString()).toBe(source);
    expect(onDocumentUpdate).not.toHaveBeenCalled();
  });

  it("shows only the marks of the element the arrow keys walk up to, while focused", async () => {
    const source = "**bold** and *italic*\naway";
    const view = makeView(source, { selection: EditorSelection.single(source.length) });
    await settleFocusChange();
    const initial = concealedDecorationRanges(view);

    view.dispatch({ selection: EditorSelection.single(8), userEvent: "select" });
    expect(view.contentDOM.querySelector(".cm-line")?.textContent).toBe("**bold** and italic");
    view.dispatch({ selection: EditorSelection.single(4), userEvent: "select" });
    expect(view.contentDOM.querySelector(".cm-line")?.textContent).toBe("**bold** and italic");
    view.dispatch({ selection: EditorSelection.single(10), userEvent: "select" });
    expect(concealedDecorationRanges(view)).toEqual(initial);

    view.dispatch({ selection: EditorSelection.single(8), userEvent: "select" });
    view.contentDOM.blur();
    await settleFocusChange();
    expect(concealedDecorationRanges(view)).toEqual(initial);
  });

  it("keeps the bullet, number and checkbox on the line being typed, as Obsidian does", async () => {
    const source = "- typing a list item\n1. numbered\n- [ ] task";
    const numbered = source.indexOf("1. numbered");
    const task = source.indexOf("- [ ] task");
    for (const caret of [source.indexOf("item") + 4, numbered + "1. numbered".length, source.length]) {
      const view = makeView(source, { selection: EditorSelection.single(caret) });
      await settleFocusChange();
      expect(concealedDecorationRanges(view)).toEqual([
        { from: 0, to: 2 },
        { from: numbered, to: numbered + 3 },
        { from: task, to: task + 2 },
        { from: task + 2, to: task + 5 },
      ]);
      view.destroy();
    }
  });

  it("presents every line of a multi-line blockquote", () => {
    const source = "> first\n> second\n\naway";
    const secondQuote = source.indexOf("> second");
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
    });

    expect(concealedDecorationRanges(view)).toEqual([
      { from: 0, to: 2 },
      { from: secondQuote, to: secondQuote + 2 },
    ]);
    expect(view.contentDOM.querySelectorAll(".cm-writing-blockquote")).toHaveLength(2);
    expect(view.state.doc.toString()).toBe(source);
  });

  it("keeps every mark hidden during composition without changing document or selection", () => {
    const source = "**bold**\naway";
    const view = makeView(source, { selection: EditorSelection.single(source.length) });
    const selection = view.state.selection;
    const beforeRanges = concealedDecorationRanges(view);

    view.dispatch({ effects: setWritingCompositionActive.of(true) });

    expect(concealedDecorationRanges(view)).toEqual(beforeRanges);
    expect(view.contentDOM.textContent).toContain("bold");
    expect(view.state.doc.toString()).toBe(source);
    expect(view.state.selection.eq(selection)).toBe(true);

    view.dispatch({ effects: setWritingCompositionActive.of(false) });

    expect(concealedDecorationRanges(view)).toEqual(beforeRanges);
    expect(view.state.doc.toString()).toBe(source);
    expect(view.state.selection.eq(selection)).toBe(true);
  });

  it("toggles a rendered task checkbox through one source update and restores keyboard focus", () => {
    const source = "- [ ] verify exact source\naway";
    const onDocumentUpdate = vi.fn();
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
      onDocumentUpdate,
    });
    const selection = view.state.selection;
    const checkbox = view.contentDOM.querySelector<HTMLInputElement>(
      ".cm-writing-task-checkbox",
    );

    expect(checkbox).not.toBeNull();
    expect(checkbox).not.toBeChecked();
    expect(checkbox).toHaveProperty("tabIndex", 0);
    expect(checkbox).toHaveAccessibleName("verify exact source");
    checkbox?.focus();
    expect(checkbox).toHaveFocus();
    checkbox?.click();

    expect(view.state.doc.toString()).toBe("- [x] verify exact source\naway");
    expect(view.state.selection.eq(selection)).toBe(true);
    expect(onDocumentUpdate).toHaveBeenCalledTimes(1);
    expect(
      view.contentDOM.querySelector(".cm-writing-task-checkbox"),
    ).toHaveFocus();
  });

  it("uses readable task text for the rendered checkbox name", () => {
    const source =
      "- [ ] **verify** [exact source](https://wenlan.app) with `tests`\naway";
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
    });

    expect(view.contentDOM.querySelector(".cm-writing-task-checkbox"))
      .toHaveAccessibleName("verify exact source with tests");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("renders a safe CommonMark image without changing its source", () => {
    const source = "![Wenlan graph](https://wenlan.app/graph.png)\naway";
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
    });
    const image = view.contentDOM.querySelector<HTMLImageElement>(
      ".cm-writing-image",
    );

    expect(image).not.toBeNull();
    expect(image).toHaveAttribute("src", "https://wenlan.app/graph.png");
    expect(image).toHaveAttribute("alt", "Wenlan graph");
    expect(image).toHaveAttribute("loading", "lazy");
    expect(view.contentDOM.textContent).not.toContain("![Wenlan graph]");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("says so where a file of the pages folder is not on this computer", () => {
    resetAttachmentsDirForTest("/pages/_attachments");
    const source = "![Home](_attachments/home-1.png)\n\n![](_attachments/lake-side-3f2a9c1b0d.mp3)\n\n![Web](https://wenlan.app/a.png)\naway";
    const view = makeView(source, { selection: EditorSelection.single(source.length) });
    for (const media of view.contentDOM.querySelectorAll("img, audio")) media.dispatchEvent(new Event("error"));

    const notes = [...view.contentDOM.querySelectorAll(".page-attachment-unshown")].map((note) => note.textContent);
    expect(notes).toEqual(["Home can't be shown on this computer", "lake side can't be shown on this computer"]);
    expect(view.contentDOM.querySelector("img.cm-writing-image")).toHaveAttribute("alt", "Web");
    expect(view.state.doc.toString()).toBe(source);

    // A click opens its Markdown and tries once more; it may have arrived.
    view.contentDOM.querySelector(".page-attachment-unshown")!
      .dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0, detail: 1 }));
    expect(view.contentDOM.textContent).toContain("![Home](_attachments/home-1.png)");
    const again = view.contentDOM.querySelector("img.cm-writing-image-open")!;
    expect(again).toHaveAttribute("alt", "Home");
    again.dispatchEvent(new Event("error"));
    expect(view.contentDOM.querySelector("img.cm-writing-image-open")).toBeNull();
    expect(view.contentDOM.textContent).toContain("![Home](_attachments/home-1.png)");
    resetAttachmentsDirForTest(null);
  });

  it("shows page images and videos from the pages folder once it is known", () => {
    resetAttachmentsDirForTest(null);
    const source = "![Home](_attachments/home-3f2a9c1b0d.png)\n\n![Film](_attachments/film-0a1b2c3d4e.mp4)\naway";
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
    });
    expect(view.contentDOM.querySelector(".cm-writing-image")).toBeNull();

    resetAttachmentsDirForTest("/Users/me/.wenlan/pages/_attachments");
    const image = view.contentDOM.querySelector<HTMLImageElement>("img.cm-writing-image");
    const video = view.contentDOM.querySelector<HTMLVideoElement>("video.cm-writing-video");
    expect(image).toHaveAttribute("src", "asset://localhost//Users/me/.wenlan/pages/_attachments/home-3f2a9c1b0d.png");
    expect(image).toHaveAttribute("alt", "Home");
    expect(video).toHaveAttribute("src", "asset://localhost//Users/me/.wenlan/pages/_attachments/film-0a1b2c3d4e.mp4#t=0.1");
    expect(video?.controls).toBe(true);
    expect(view.state.doc.toString()).toBe(source);
    resetAttachmentsDirForTest(null);
  });

  it("shows a sound as a player that keeps its own clicks", () => {
    resetAttachmentsDirForTest("/pages/_attachments");
    const source = "![Lake](_attachments/lake-1.mp3)\naway";
    const view = makeView(source, { selection: EditorSelection.single(source.length) });
    const sound = view.contentDOM.querySelector<HTMLAudioElement>(".page-attachment-audio audio")!;
    expect(sound).toHaveAttribute("src", "asset://localhost//pages/_attachments/lake-1.mp3");
    expect(sound).toHaveAttribute("aria-label", "Lake");
    expect(sound.controls).toBe(true);
    sound.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 }));
    sound.click();
    expect(view.state.selection.main.head).toBe(source.length);
    expect(view.contentDOM.querySelector(".cm-writing-media-source")).toBeNull();
    expect(view.state.doc.toString()).toBe(source);
    resetAttachmentsDirForTest(null);
  });

  it("shows an Obsidian image embed as the image, outside code only", () => {
    resetAttachmentsDirForTest("/vault/_attachments");
    const source = "Look ![[shot.png|240]] here.\n\n`![[code.png]]`\naway";
    const view = makeView(source, { selection: EditorSelection.single(source.length) });
    const images = view.contentDOM.querySelectorAll<HTMLImageElement>("img.cm-writing-image");
    expect(images).toHaveLength(1);
    expect(images[0]).toHaveAttribute("src", "asset://localhost//vault/_attachments/shot.png");
    expect(images[0].style.width).toBe("240px");
    expect(view.contentDOM.textContent).not.toContain("![[shot.png");
    expect(view.state.doc.toString()).toBe(source);
    resetAttachmentsDirForTest(null);
  });

  it("keeps an image shown while the caret touches it, so one key removes it whole", async () => {
    const image = "![Wenlan graph](https://wenlan.app/graph.png)";
    const source = `before\n${image}\nafter`;
    const { from, to } = rangeFor(source, image);
    const view = makeView(source, { selection: EditorSelection.single(to) });
    await settleFocusChange();

    expect(view.contentDOM.querySelector(".cm-writing-image")).not.toBeNull();
    expect(deleteCharBackward(view)).toBe(true);
    expect(view.state.doc.toString()).toBe("before\n\nafter");

    view.dispatch({
      changes: { from, insert: image },
      selection: EditorSelection.single(from),
    });
    expect(view.contentDOM.querySelector(".cm-writing-image")).not.toBeNull();
    expect(deleteCharForward(view)).toBe(true);
    expect(view.state.doc.toString()).toBe("before\n\nafter");
  });

  it("keeps a clicked image in view above its editable source", async () => {
    const image = "![Wenlan graph](https://wenlan.app/graph.png)";
    const source = `${image}\naway`;
    const view = makeView(source, { selection: EditorSelection.single(source.length) });
    await settleFocusChange();

    const rendered = view.contentDOM.querySelector<HTMLImageElement>("img.cm-writing-image");
    expect(rendered).not.toBeNull();
    rendered!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0, detail: 1 }));

    expect(view.state.selection.main.head).toBe(2);
    expect(view.contentDOM.querySelector("img.cm-writing-image-open")).toHaveAttribute("src", "https://wenlan.app/graph.png");
    expect(view.contentDOM.querySelector(".cm-writing-media-source")?.textContent).toBe(image);
    expect(concealedAtomicRanges(view)).toEqual([]);
    expect(view.state.doc.toString()).toBe(source);
  });

  it("removes an image and the empty line under it with one Backspace", async () => {
    const image = "![Wenlan graph](https://wenlan.app/graph.png)";
    const source = `before\n${image}\n\nafter`;
    const view = makeView(source, { selection: EditorSelection.single(source.indexOf("\nafter")) });
    await settleFocusChange();

    expect(view.contentDOM.querySelector(".cm-writing-image")).not.toBeNull();
    view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key: "Backspace", keyCode: 8, bubbles: true, cancelable: true }));

    expect(view.state.doc.toString()).toBe("before\nafter");
    expect(view.state.selection.main.head).toBe("before".length);
  });

  it("keeps Backspace ordinary under text or an unrendered image", async () => {
    for (const above of ["plain words", "![local](./attachment.png)"]) {
      const source = `${above}\n\nafter`;
      const view = makeView(source, { selection: EditorSelection.single(above.length + 1) });
      await settleFocusChange();
      view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key: "Backspace", keyCode: 8, bubbles: true, cancelable: true }));
      expect(view.state.doc.toString()).toBe(source);
    }
  });

  it("keeps unsafe or unresolved image destinations as editable source", () => {
    const source = [
      "![local](./attachment.png)",
      "![unsafe](javascript:alert(1))",
      "away",
    ].join("\n");
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
    });

    expect(view.contentDOM.querySelector(".cm-writing-image")).toBeNull();
    expect(view.contentDOM.textContent).toContain("![local](./attachment.png)");
    expect(view.contentDOM.textContent).toContain("![unsafe](javascript:alert(1))");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("presents an Obsidian callout while preserving its Markdown", () => {
    const source = "> [!NOTE] Exact source\n> Body stays editable\n\naway";
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
    });

    expect(view.contentDOM.querySelectorAll(".cm-writing-callout")).toHaveLength(2);
    expect(view.contentDOM.querySelector(".cm-writing-callout-badge"))
      .toHaveTextContent("Note");
    expect(view.contentDOM.textContent).not.toContain("[!NOTE]");
    expect(view.contentDOM.textContent).not.toContain("> Body");
    expect(view.contentDOM.textContent).toContain("Body stays editable");
    expect(view.state.doc.toString()).toBe(source);
  });

  it("reuses the horizontal-rule widget when unrelated selection state changes", () => {
    const source = "---\n\nfirst\nsecond";
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
    });
    const initialRule = view.contentDOM.querySelector(".cm-writing-horizontal-rule");

    view.dispatch({ selection: EditorSelection.single(source.indexOf("first")) });

    expect(initialRule).not.toBeNull();
    expect(view.contentDOM.querySelector(".cm-writing-horizontal-rule")).toBe(initialRule);
  });

  it("presents a parsed fenced code block without changing its source", () => {
    const source = "```ts\nconst value = 1;\n```\naway";
    const closingFence = source.indexOf("```", 3);
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
    });

    expect(concealedDecorationRanges(view)).toEqual([
      { from: 0, to: "```ts".length },
      { from: closingFence, to: closingFence + 3 },
    ]);
    expect(view.contentDOM.textContent).not.toContain("```ts");
    expect(view.contentDOM.querySelectorAll(".cm-writing-fenced-code")).toHaveLength(3);
    expect(view.state.doc.toString()).toBe(source);
  });

  it("keeps unsupported and unparsed source visible and losslessly serializable", () => {
    const rawSource = [
      "\uFEFF---",
      "key: value",
      "---",
      "<div>html</div>",
      "$$ math $$",
      "![[embed]] [[wiki]]",
      "```md",
      "# literal",
      "```",
      "::: malformed ** marker  ",
      "",
    ].join("\r\n");
    const prepared = prepareMarkdownSource(rawSource);
    const parsed = makeView(prepared.editorDocument, {
      selection: EditorSelection.single(prepared.editorDocument.length),
    });
    const unparsedSource = "# Heading and **bold**";
    const unparsed = makeView(unparsedSource, {
      language: false,
      selection: EditorSelection.single(unparsedSource.length),
    });

    expect(concealedDecorationRanges(parsed)).toEqual([]);
    expect(
      serializeMarkdownSource(parsed.state.doc.toString(), prepared.profile),
    ).toBe(rawSource);
    expect(parsed.contentDOM.textContent).toContain("![[embed]] [[wiki]]");
    expect(parsed.contentDOM.textContent).toContain("```md");
    expect(concealedDecorationRanges(unparsed)).toEqual([]);
    expect(unparsed.contentDOM.textContent).toContain("# Heading and **bold**");
    expect(unparsed.state.doc.toString()).toBe(unparsedSource);
  });

  it("builds concealment only for currently visible ranges in a large document", () => {
    const source = Array.from({ length: 10_000 }, (_, index) => `**line ${index}**`).join("\n");
    const view = makeView(source, {
      selection: EditorSelection.single(0),
    });
    expect(forceParsing(view, view.visibleRanges[0]?.to, 100)).toBe(true);
    const concealed = concealedDecorationRanges(view);

    expect(concealed.length).toBeGreaterThan(0);
    expect(concealed.length).toBeLessThan(20_000);
    expect(
      concealed.every((range) =>
        view.visibleRanges.some(
          (visible) => range.from < visible.to && range.to > visible.from,
        ),
      ),
    ).toBe(true);
  });

  it("presents parsed syntax on the first paint of a very long visible line", () => {
    const source = `**${"visible".repeat(2_000)}**\n\naway`;
    const view = makeView(source, {
      selection: EditorSelection.single(source.length),
    });

    expect(view.contentDOM.querySelector(".cm-writing-strong")).not.toBeNull();
    expect(view.contentDOM.textContent).not.toContain("**visible");
    expect(view.state.doc.toString()).toBe(source);
  });
});
