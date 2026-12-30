// SPDX-License-Identifier: AGPL-3.0-only
import { type EditorState, type Extension, Facet, type Range, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, WidgetType } from "@codemirror/view";
import { searchPanelOpen } from "@codemirror/search";
import { isFullPath, typedPath } from "../../../lib/materialCards";
import { editorFocused } from "./markdownBlocks";

/**
 * Material cards stay drawn while the page is open for writing, side by side
 * as in the reading view. A card opens into its Markdown when the caret goes
 * into it (a click on its words, an arrow key, find); the others stay drawn.
 */
export interface MaterialGrids {
  /** A grid is on screen with these cards; called again when their text changes. */
  show(container: HTMLElement, markdown: string): void;
  hide(container: HTMLElement): void;
}

interface Card { readonly from: number; readonly to: number }

/** Every material card outside a code block, with the cards right after it in the same group. */
export function findMaterialCards(state: EditorState): Card[][] {
  const groups: Card[][] = [];
  const { doc } = state;
  let fence: string | null = null;
  let card: { from: number; to: number } | null = null;
  let group: Card[] = [];
  const endCard = () => { if (card) group.push(card); card = null; };
  const endGroup = () => { endCard(); if (group.length) groups.push(group); group = []; };
  for (let n = 1; n <= doc.lines; n++) {
    const line = doc.line(n);
    const mark = /^ {0,3}(`{3,}|~{3,})/.exec(line.text)?.[1];
    if (fence !== null) {
      if (mark && mark[0] === fence[0] && mark.length >= fence.length) fence = null;
      continue;
    }
    if (mark) {
      endGroup();
      fence = mark;
    } else if (/^ {0,3}>/.test(line.text)) {
      if (card) card.to = line.to;
      // Only a quote's first line names what the quote is.
      else if (/^ {0,3}>\s*\[!material\]/i.test(line.text) && (n === 1 || !doc.line(n - 1).text.trim())) card = { from: line.from, to: line.to };
      else endGroup();
    } else if (line.text.trim()) {
      endGroup();
    } else {
      endCard();
    }
  }
  endGroup();
  return groups;
}

const grids = Facet.define<MaterialGrids, MaterialGrids | null>({ combine: (values) => values[0] ?? null });

class GridWidget extends WidgetType {
  constructor(readonly markdown: string, private readonly host: MaterialGrids | null) {
    super();
  }

  eq(other: GridWidget): boolean {
    return other.markdown === this.markdown;
  }

  toDOM(view: EditorView): HTMLElement {
    const box = document.createElement("div");
    box.className = "cm-material-cards";
    // A press here keeps the caret where it is; a click on a card's words opens it.
    box.addEventListener("mousedown", (event) => {
      if (!(event.target as HTMLElement).closest("button, a, video, audio")) event.preventDefault();
    });
    box.addEventListener("click", (event) => {
      const target = event.target as HTMLElement;
      const shown = target.closest(".material-card__body")?.closest(".material-card");
      if (!shown || target.closest("button, a") || view.state.readOnly || !view.state.facet(EditorView.editable)) return;
      const at = view.posAtDOM(box);
      const cards = findMaterialCards(view.state).flat().filter((card) => card.from >= at);
      const card = cards[[...box.querySelectorAll(".material-card")].indexOf(shown)];
      if (!card) return;
      view.focus();
      view.dispatch({ selection: { anchor: view.state.doc.lineAt(card.from).to }, scrollIntoView: true, userEvent: "select.pointer" });
    });
    this.host?.show(box, this.markdown);
    return box;
  }

  updateDOM(box: HTMLElement): boolean {
    this.host?.show(box, this.markdown);
    return true;
  }

  destroy(box: HTMLElement): void {
    this.host?.hide(box);
  }

  get estimatedHeight(): number {
    return 260;
  }

  ignoreEvent(): boolean {
    return true;
  }
}

interface Drawn { readonly entered: boolean; readonly decorations: DecorationSet }

function draw(state: EditorState, entered: boolean): Drawn {
  const host = state.facet(grids);
  // Until the person moves the caret, a page that starts with a card stays drawn.
  const active = entered && (state.field(editorFocused) || searchPanelOpen(state));
  const open = (card: Card) => active
    && state.selection.ranges.some((range) => range.from >= card.from && range.to <= card.to);
  const ranges: Range<Decoration>[] = [];
  for (const group of findMaterialCards(state)) {
    let run: Card[] = [];
    const close = () => {
      if (!run.length) return;
      const from = run[0].from;
      const to = run[run.length - 1].to;
      const widget = new GridWidget(state.sliceDoc(from, to), host);
      ranges.push(Decoration.replace({ widget, block: true }).range(from, to));
      run = [];
    };
    for (const card of group) {
      if (open(card)) close();
      else run.push(card);
    }
    close();
  }
  return { entered, decorations: Decoration.set(ranges) };
}

const drawnCards = StateField.define<Drawn>({
  create: (state) => draw(state, false),
  update(value, transaction) {
    const focused = transaction.state.field(editorFocused);
    const focusChange = focused !== transaction.startState.field(editorFocused);
    if (!transaction.docChanged && !transaction.selection && !focusChange && !transaction.effects.length) return value;
    const entered = transaction.selection || transaction.docChanged ? true : focusChange && !focused ? false : value.entered;
    return draw(transaction.state, entered);
  },
  provide: (field) => EditorView.decorations.from(field, (value) => value.decorations),
});

/** Windows copies a path in quotes, and a path in quotes between backticks is not followed. */
export function pastedPath(text: string, state: EditorState): string {
  const { from, to } = state.selection.main;
  const path = typedPath(text);
  return isFullPath(path) && state.sliceDoc(Math.max(0, from - 1), from) === "`" && state.sliceDoc(to, to + 1) === "`" ? path : text;
}

export function materialCardsEditing(host: MaterialGrids | null | undefined): Extension {
  return host ? [
    grids.of(host),
    drawnCards,
    EditorView.clipboardInputFilter.of(pastedPath),
    EditorView.theme({
      // Padding, not margin, which CodeMirror does not count.
      ".cm-material-cards": { padding: "6px 0 14px", whiteSpace: "normal", cursor: "default" },
      ".cm-material-cards .material-grid": { margin: "0" },
      ".cm-material-cards .material-card__body": { cursor: "text" },
    }),
  ] : [];
}
