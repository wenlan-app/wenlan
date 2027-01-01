// SPDX-License-Identifier: AGPL-3.0-only
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";
import { pageLayersEditing } from "./pageLayersEditing";
import {
  leadingWeakReason,
  locateSentences,
  sentenceAt,
  sentenceAuthorship,
  setSentenceAuthorship,
  type SentenceAuthorshipSettings,
} from "./sentenceAuthorship";

const DOC = "We fly on May 12. The flat is a three-minute walk.\n\nTram 28 runs all night. We fly on May 12.";
let view: EditorView | null = null;

function settings(overrides: Partial<SentenceAuthorshipSettings> = {}): SentenceAuthorshipSettings {
  return {
    sentences: [
      { hash: "h1", text: "We fly on May 12.", said: "you", weak: [] },
      { hash: "h2", text: "The flat is a three-minute walk.", said: "ai", weak: [] },
      { hash: "h3", text: "Tram 28 runs all night.", said: "ai", weak: ["stale", "no_citation"] },
      { hash: "h4", text: "We fly on May 12.", said: "ai", weak: [] },
    ],
    ...overrides,
  };
}

function mount(initial: SentenceAuthorshipSettings | null) {
  const parent = document.createElement("div");
  document.body.appendChild(parent);
  view = new EditorView({
    parent,
    state: EditorState.create({ doc: DOC, extensions: [pageLayersEditing(null), sentenceAuthorship(initial)] }),
  });
  return view;
}

/** The same sentences with nothing to say about their sources. */
const withoutWeak = (initial: SentenceAuthorshipSettings): SentenceAuthorshipSettings => ({
  ...initial,
  sentences: initial.sentences.map((sentence) => ({ ...sentence, weak: [] })),
});

/** The page as drawn, marks and labels included. */
function drawn(initial: SentenceAuthorshipSettings) {
  const v = mount(initial);
  const html = v.dom.innerHTML;
  v.destroy();
  return html;
}

const texts = (v: EditorView, selector: string) =>
  Array.from(v.dom.querySelectorAll(selector)).map((el) => el.textContent);

afterEach(() => {
  view?.destroy();
  view = null;
  document.body.innerHTML = "";
});

describe("sentence authorship", () => {
  it("UX-WHO-1: retains human and AI authorship metadata on each sentence occurrence", () => {
    const v = mount(settings());
    expect(texts(v, ".cm-said-you")).toEqual(["We fly on May 12."]);
    expect(texts(v, ".cm-said-ai")).toEqual(["The flat is a three-minute walk.", "Tram 28 runs all night.", "We fly on May 12."]);
    const ranges = locateSentences(DOC, settings().sentences);
    expect(ranges.map((range) => range.from)).toEqual([0, 18, 52, 76]);
  });

  it("UX-WHO-4: keeps source-check text and actions out of ordinary prose", () => {
    // Drawn exactly as if nothing were weak: no mark, label or button of any name.
    expect(drawn(settings())).toBe(drawn(withoutWeak(settings())));
    expect(mount(settings()).state.doc.toString()).toBe(DOC);
  });

  it("UX-WHO-4: also leaves a sentence that only lacks a source unmarked in the text", () => {
    const lacksSource = settings({ sentences: [{ hash: "h9", text: "Tram 28 runs all night.", said: "ai", weak: ["no_citation"] }] });
    expect(drawn(lacksSource)).toBe(drawn(withoutWeak(lacksSource)));
  });

  it("UX-WHO-4: names the most serious reason first", () => {
    expect(leadingWeakReason(["no_citation", "disproven"])).toBe("disproven");
    expect(leadingWeakReason([])).toBeNull();
  });

  it("finds the sentence under the cursor", () => {
    const v = mount(settings());
    expect(sentenceAt(v.state, settings(), 20)).toBe("h2");
    expect(sentenceAt(v.state, settings(), 80)).toBe("h4");
  });

  it("clears every mark when the sentences go away, and never edits the text", () => {
    const v = mount(settings());
    v.dispatch({ effects: setSentenceAuthorship.of(null) });
    expect(texts(v, ".cm-said-you, .cm-said-ai, .cm-sentence-weak")).toEqual([]);
    expect(v.state.doc.toString()).toBe(DOC);
  });
});
