// SPDX-License-Identifier: AGPL-3.0-only
import { syntaxTree } from "@codemirror/language";
import { Annotation, EditorSelection, EditorState, Prec, type RangeSet, StateEffect, StateField, Transaction, type Extension } from "@codemirror/state";
import { BlockWrapper, type Command, Decoration, type DecorationSet, EditorView, keymap, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import { tableDecoration, tableEditing, type TableEditingOptions } from "./tableEditing";
import { cellAtSelection, findTables, type TableModel } from "./tableModel";

/**
 * Tables and code blocks read as a table and a block of code, not as their
 * Markdown. A table shows its rows and columns, and is typed in cell by cell
 * (tableEditing); a code block keeps its lines as written and scrolls sideways
 * instead of wrapping, so a text diagram stays drawn. A code block's lines are
 * the same ones for reading and for editing.
 */

const focusChanged = StateEffect.define<boolean>();

export const editorFocused = StateField.define<boolean>({
  create: () => false,
  update(value, transaction) {
    for (const effect of transaction.effects) if (effect.is(focusChanged)) value = effect.value;
    return value;
  },
});

export interface CodeBlock {
  from: number;
  to: number;
}

/** Every closed code block in the document, in order. */
export function findCodeBlocks(state: EditorState): CodeBlock[] {
  const blocks: CodeBlock[] = [];
  syntaxTree(state).iterate({
    enter(node) {
      if (node.name === "FencedCode") {
        const marks = node.node.getChildren("CodeMark");
        const closed = marks.length >= 2;
        const firstLine = state.doc.lineAt(node.from);
        const lastLine = state.doc.lineAt(Math.max(node.from, node.to - 1));
        // An unclosed fence runs to the end of the page while it is typed.
        if (!closed || lastLine.number === firstLine.number) return false;
        blocks.push({
          from: firstLine.from,
          to: lastLine.to,
        });
        return false;
      }
      return undefined;
    },
  });
  return blocks;
}

function tableIsRevealed(state: EditorState, table: TableModel): boolean {
  if (!state.field(editorFocused) || cellAtSelection(state)) return false;
  // Selecting across the table, or the whole page, leaves it drawn. An end of
  // the selection in it opens it: beside a drawn block, the browser cannot
  // place that end, and the first letter typed over the selection gets lost.
  // So does the caret on its `|---|` line, which is still being typed.
  const holds = (pos: number) => pos >= table.from && pos <= table.to;
  return state.selection.ranges.some((range) => holds(range.from) || holds(range.to));
}

function buildBlocks(state: EditorState): DecorationSet {
  return Decoration.set(findTables(state)
    .filter((table) => !tableIsRevealed(state, table))
    .map((table) => tableDecoration(state, table)));
}

const drawnTables = StateField.define<DecorationSet>({
  create: (state) => buildBlocks(state),
  update(value, transaction) {
    const focusChange = transaction.effects.some((effect) => effect.is(focusChanged));
    if (
      transaction.docChanged
      || transaction.selection
      || focusChange
      || transaction.reconfigured
      || syntaxTree(transaction.state) !== syntaxTree(transaction.startState)
    ) {
      return buildBlocks(transaction.state);
    }
    return value;
  },
  provide: (field) => EditorView.decorations.from(field),
});

const codeBox = BlockWrapper.create({ tagName: "div", attributes: { class: "cm-md-code" } });

/** A closed code block's own lines, with or without the caret, share one box. */
const codeBoxes = StateField.define<RangeSet<BlockWrapper>>({
  create: (state) => buildCodeBoxes(state),
  update: (value, transaction) =>
    transaction.docChanged || syntaxTree(transaction.state) !== syntaxTree(transaction.startState)
      ? buildCodeBoxes(transaction.state)
      : value,
  provide: (field) => EditorView.blockWrappers.from(field),
});

function buildCodeBoxes(state: EditorState): RangeSet<BlockWrapper> {
  return BlockWrapper.set(findCodeBlocks(state)
    .map((block) => codeBox.range(block.from, block.to)));
}

/** Set on the update that only redraws the caret after a sideways scroll. */
const scrolledSideways = Annotation.define<boolean>();

/** Keeps the caret in view in a code block wider than its box. */
const codeBoxScrolling = ViewPlugin.define((view) => {
  // CodeMirror draws the caret and the selection itself, and does not hear
  // this box scroll.
  const redraw = (event: Event) => {
    if (!(event.target instanceof HTMLElement) || !event.target.classList.contains("cm-md-code") || view.composing) return;
    view.dispatch({ selection: view.state.selection, annotations: [scrolledSideways.of(true), Transaction.addToHistory.of(false)] });
  };
  view.contentDOM.addEventListener("scroll", redraw, true);
  return {
    update(update: ViewUpdate) {
      if (!(update.docChanged || update.selectionSet) || !update.view.hasFocus) return;
      if (update.transactions.some((transaction) => transaction.annotation(scrolledSideways))) return;
      update.view.requestMeasure({
        key: "code-box-scrolling",
        read(current) {
          const { head } = current.state.selection.main;
          const node = current.domAtPos(head).node;
          const box = (node instanceof Element ? node : node.parentElement)?.closest(".cm-md-code");
          const caret = box && current.coordsAtPos(head);
          if (!box || !caret) return null;
          const edges = box.getBoundingClientRect();
          // Out of view, it comes back in by the box's own padding.
          if (caret.left < edges.left + 1) return { box, by: caret.left - edges.left - 13 };
          return caret.left > edges.right - 2 ? { box, by: caret.left - edges.right + 13 } : null;
        },
        write(scroll) {
          if (scroll) scroll.box.scrollLeft += scroll.by;
        },
      });
    },
    destroy() {
      view.contentDOM.removeEventListener("scroll", redraw, true);
    },
  };
});

/** Home and End reach the ends of a code line, not the edges of its box. */
function toLineEnd(forward: boolean, extend: boolean): Command {
  return (view) => {
    const { main } = view.state.selection;
    const boxes = view.state.field(codeBoxes);
    let inBox = false;
    boxes.between(main.head, main.head, () => { inBox = true; });
    if (!inBox) return false;
    let { head } = view.moveToLineBoundary(main, forward, false);
    const line = view.state.doc.lineAt(head);
    const text = line.from + /^\s*/.exec(line.text)![0].length;
    // As elsewhere, Home stops at the indented text first.
    if (!forward && head === line.from && main.head !== text) head = text;
    view.dispatch({
      selection: EditorSelection.single(extend ? main.anchor : head, head),
      scrollIntoView: true,
      userEvent: "select",
    });
    return true;
  };
}

const codeLineKeys = Prec.high(keymap.of([
  { key: "Home", mac: "Cmd-ArrowLeft", run: toLineEnd(false, false), shift: toLineEnd(false, true) },
  { key: "End", mac: "Cmd-ArrowRight", run: toLineEnd(true, false), shift: toLineEnd(true, true) },
]));

const markdownBlockTheme = EditorView.theme({
  // Always show the sideways scrollbar, so a wide table or code block shows
  // there is more to the right even where scrollbars only appear on scroll.
  ".cm-md-table-wrap::-webkit-scrollbar, .cm-md-code::-webkit-scrollbar": {
    height: "8px",
  },
  ".cm-md-table-wrap::-webkit-scrollbar-track, .cm-md-code::-webkit-scrollbar-track": {
    background: "transparent",
  },
  ".cm-md-table-wrap::-webkit-scrollbar-thumb, .cm-md-code::-webkit-scrollbar-thumb": {
    border: "2px solid transparent",
    borderRadius: "999px",
    backgroundColor: "color-mix(in srgb, var(--mem-text-secondary) 28%, transparent)",
    backgroundClip: "padding-box",
  },
  ".cm-md-table-wrap::-webkit-scrollbar-thumb:hover, .cm-md-code::-webkit-scrollbar-thumb:hover": {
    backgroundColor: "color-mix(in srgb, var(--mem-text-secondary) 48%, transparent)",
  },
  // The transparent borders are the space around the box, there only while its
  // first or last line is drawn: scrolled deep into a long block it has neither.
  // The radius makes up for their width.
  ".cm-md-code:has(> .cm-writing-fenced-code-first)": {
    "--code-space-above": "5px",
    borderTop: "var(--code-space-above) solid transparent",
    borderTopLeftRadius: "var(--mem-radius-sm) calc(var(--mem-radius-sm) + var(--code-space-above))",
    borderTopRightRadius: "var(--mem-radius-sm) calc(var(--mem-radius-sm) + var(--code-space-above))",
  },
  ".cm-md-code:has(> .cm-writing-fenced-code-last)": {
    "--code-space-below": "9px",
    borderBottom: "var(--code-space-below) solid transparent",
    borderBottomLeftRadius: "var(--mem-radius-sm) calc(var(--mem-radius-sm) + var(--code-space-below))",
    borderBottomRightRadius: "var(--mem-radius-sm) calc(var(--mem-radius-sm) + var(--code-space-below))",
  },
  // A wide code line scrolls inside its own box; its width must not widen the
  // page, so its natural width is kept out of the layout.
  ".cm-md-code": {
    width: "100%",
    contain: "inline-size",
    fontFamily: "var(--mem-font-mono)",
    boxSizing: "border-box",
    backgroundClip: "padding-box",
    overflowX: "auto",
    overflowY: "hidden",
    backgroundColor: "var(--mem-hover)",
  },
  ".cm-md-code .cm-line": {
    width: "max-content",
    minWidth: "100%",
    whiteSpace: "pre",
    backgroundColor: "transparent",
  },
  // A caret scrolled out of a code box's side is not drawn beside the page.
  ".cm-cursorLayer, .cm-selectionLayer": {
    width: "100%",
    clipPath: "inset(-1000000px -2px)",
  },
});

export function markdownBlocks(tables?: TableEditingOptions): Extension {
  return [
    tableEditing(tables),
    editorFocused,
    drawnTables,
    codeBoxes,
    codeBoxScrolling,
    codeLineKeys,
    // Follow the DOM's focus and blur, not focusChangeEffect: CodeMirror drops
    // that transaction when another edit lands first (a click that focuses
    // and moves the caret), and the caret's place in a table is then missed.
    EditorView.domEventHandlers({
      focus: (_event, view) => { view.dispatch({ effects: focusChanged.of(true) }); },
      blur: (_event, view) => { view.dispatch({ effects: focusChanged.of(false) }); },
    }),
    markdownBlockTheme,
  ];
}
