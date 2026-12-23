// SPDX-License-Identifier: AGPL-3.0-only
import { syntaxTree } from "@codemirror/language";
import { Annotation, EditorSelection, EditorState, Prec, Range, type RangeSet, StateEffect, StateField, Transaction, type Extension } from "@codemirror/state";
import { BlockWrapper, type Command, Decoration, type DecorationSet, EditorView, keymap, ViewPlugin, type ViewUpdate, WidgetType } from "@codemirror/view";

/**
 * Tables and code blocks read as a table and a block of code, not as their
 * Markdown. A table shows its rows and columns; a code block keeps its lines
 * as written and scrolls sideways instead of wrapping, so a text diagram
 * stays drawn. With the caret in it, a table shows its Markdown; a code
 * block's lines are the same ones for reading and for editing.
 */

const focusChanged = StateEffect.define<boolean>();

const editorFocused = StateField.define<boolean>({
  create: () => false,
  update(value, transaction) {
    for (const effect of transaction.effects) if (effect.is(focusChanged)) value = effect.value;
    return value;
  },
});

type Align = "left" | "center" | "right" | null;

export interface TableBlock {
  kind: "table";
  from: number;
  to: number;
  header: string[];
  align: Align[];
  rows: string[][];
}

export interface CodeBlock {
  kind: "code";
  from: number;
  to: number;
}

export type MarkdownBlock = TableBlock | CodeBlock;

function cellsOf(state: EditorState, row: { from: number; to: number }): string[] {
  const line = state.sliceDoc(row.from, row.to).trim();
  return splitRow(line.replace(/^\|/, "").replace(/(?<!\\)\|$/, "")).map((cell) => cell.trim());
}

/** Splits a row on `|` outside inline code, keeping escaped `\|`. */
function splitRow(row: string): string[] {
  const cells: string[] = [];
  let current = "";
  let inCode = false;
  for (let i = 0; i < row.length; i++) {
    const ch = row[i];
    if (ch === "\\" && row[i + 1] === "|") {
      current += "|";
      i++;
      continue;
    }
    if (ch === "`") inCode = !inCode;
    if (ch === "|" && !inCode) {
      cells.push(current);
      current = "";
      continue;
    }
    current += ch;
  }
  cells.push(current);
  return cells;
}

function alignments(delimiter: string): Align[] {
  const inner = delimiter.trim().replace(/^\|/, "").replace(/\|$/, "");
  return inner.split("|").map((cell) => {
    const spec = cell.trim();
    const left = spec.startsWith(":");
    const right = spec.endsWith(":");
    if (left && right) return "center";
    if (right) return "right";
    if (left) return "left";
    return null;
  });
}

/** Every table and fenced code block in the document, in order. */
export function findMarkdownBlocks(state: EditorState): MarkdownBlock[] {
  const blocks: MarkdownBlock[] = [];
  syntaxTree(state).iterate({
    enter(node) {
      if (node.name === "Table") {
        const header = node.node.getChild("TableHeader");
        const delimiter = node.node.getChild("TableDelimiter");
        if (!header || !delimiter) return false;
        const rows = node.node.getChildren("TableRow").map((row) => cellsOf(state, row));
        blocks.push({
          kind: "table",
          from: state.doc.lineAt(node.from).from,
          to: state.doc.lineAt(Math.max(node.from, node.to - 1)).to,
          header: cellsOf(state, header),
          align: alignments(state.sliceDoc(delimiter.from, delimiter.to)),
          rows,
        });
        return false;
      }
      if (node.name === "FencedCode") {
        const marks = node.node.getChildren("CodeMark");
        const closed = marks.length >= 2;
        const firstLine = state.doc.lineAt(node.from);
        const lastLine = state.doc.lineAt(Math.max(node.from, node.to - 1));
        // An unclosed fence runs to the end of the page while it is typed.
        if (!closed || lastLine.number === firstLine.number) return false;
        blocks.push({
          kind: "code",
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

function escapeHtml(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

/** A table cell's inline Markdown as reading text: code, bold, italic, links. */
export function renderCellHtml(source: string): string {
  const codes: string[] = [];
  let text = source.replace(/`([^`]+)`/g, (_, code: string) => {
    codes.push(`<code>${escapeHtml(code)}</code>`);
    return `\u0000${codes.length - 1}\u0000`;
  });
  text = escapeHtml(text)
    .replace(/&lt;br\s*\/?&gt;/gi, "<br>")
    .replace(/\[\[([^\]|\n]+)\|([^\]\n]+)\]\]/g, (_, _target: string, label: string) => `<span class="cm-md-table-link">${label.trim()}</span>`)
    .replace(/\[\[([^\]\n]+)\]\]/g, (_, target: string) => `<span class="cm-md-table-link">${target.trim()}</span>`)
    .replace(/\[([^\]\n]+)\]\(([^)\s]+)\)/g, (_, label: string) => `<span class="cm-md-table-link">${label}</span>`)
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/__([^_]+)__/g, "<strong>$1</strong>")
    .replace(/(^|[^*\w])\*([^*\s][^*]*?)\*(?!\w)/g, "$1<em>$2</em>")
    .replace(/~~([^~]+)~~/g, "<s>$1</s>");
  return text.replace(/\u0000(\d+)\u0000/g, (_, index: string) => codes[Number(index)] ?? "");
}

class TableWidget extends WidgetType {
  constructor(readonly block: TableBlock) {
    super();
  }

  eq(other: TableWidget): boolean {
    return JSON.stringify(other.block) === JSON.stringify(this.block);
  }

  toDOM(view: EditorView): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "cm-md-table-wrap";
    const table = document.createElement("table");
    table.className = "cm-md-table";
    const columns = Math.max(this.block.header.length, ...this.block.rows.map((row) => row.length));
    const fill = (row: HTMLTableRowElement, cells: string[], tag: "th" | "td") => {
      for (let i = 0; i < columns; i++) {
        const cell = document.createElement(tag);
        const align = this.block.align[i];
        if (align) cell.style.textAlign = align;
        cell.innerHTML = renderCellHtml(cells[i] ?? "");
        row.appendChild(cell);
      }
    };
    const head = table.createTHead();
    fill(head.insertRow(), this.block.header, "th");
    const body = table.createTBody();
    for (const row of this.block.rows) fill(body.insertRow(), row, "td");
    wrap.appendChild(table);
    wrap.addEventListener("click", (event) => revealBlock(view, wrap, event));
    return wrap;
  }

  ignoreEvent(): boolean {
    return true;
  }
}

/** Moves the caret into the block, which shows its Markdown to edit. */
function revealBlock(view: EditorView, dom: HTMLElement, event: MouseEvent): void {
  if (event.button !== 0) return;
  // Selecting text in the block to copy it is not a request to edit.
  const selection = dom.ownerDocument.getSelection();
  if (selection && !selection.isCollapsed && dom.contains(selection.anchorNode)) return;
  const pos = view.posAtDOM(dom);
  const line = view.state.doc.lineAt(Math.min(pos, view.state.doc.length));
  view.dispatch({ selection: { anchor: line.from } });
  view.focus();
}

function tableIsRevealed(state: EditorState, block: TableBlock): boolean {
  if (!state.field(editorFocused)) return false;
  // Selecting across the block, or the whole page, leaves it drawn. An end of
  // the selection in it opens it: beside a drawn block, the browser cannot
  // place that end, and the first letter typed over the selection gets lost.
  const holds = (pos: number) => pos >= block.from && pos <= block.to;
  return state.selection.ranges.some((range) => holds(range.from) || holds(range.to));
}

function buildBlocks(state: EditorState): DecorationSet {
  const ranges: Range<Decoration>[] = [];
  for (const block of findMarkdownBlocks(state)) {
    if (block.kind !== "table" || tableIsRevealed(state, block)) continue;
    ranges.push(Decoration.replace({ widget: new TableWidget(block), block: true }).range(block.from, block.to));
  }
  return Decoration.set(ranges, true);
}

const markdownBlockDecorations = StateField.define<DecorationSet>({
  create: (state) => buildBlocks(state),
  update(value, transaction) {
    const focusChange = transaction.effects.some((effect) => effect.is(focusChanged));
    if (
      transaction.docChanged
      || transaction.selection
      || focusChange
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
  return BlockWrapper.set(findMarkdownBlocks(state)
    .filter((block) => block.kind === "code")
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
  // A wide table or code line scrolls inside its own box; its width must not
  // widen the page, so its natural width is kept out of the layout.
  ".cm-md-table-wrap, .cm-md-code": {
    width: "100%",
    contain: "inline-size",
  },
  ".cm-md-table-wrap": {
    overflowX: "auto",
    // Space around it as borders: CodeMirror does not count margins, and a
    // click below the table would land a row too low.
    borderTop: "6px solid transparent",
    borderBottom: "10px solid transparent",
    cursor: "text",
  },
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
  ".cm-md-table": {
    borderCollapse: "collapse",
    fontSize: "0.94em",
    lineHeight: "1.55",
    minWidth: "60%",
  },
  ".cm-md-table th, .cm-md-table td": {
    padding: "0.4rem 0.75rem",
    textAlign: "left",
    verticalAlign: "top",
    borderBottom: "1px solid var(--mem-border)",
    // Wrap between words only. A column too narrow for its longest word
    // widens the table, which then scrolls in its own box, instead of
    // breaking "Stars" into "St / ars".
    overflowWrap: "normal",
    wordBreak: "normal",
  },
  ".cm-md-table th": {
    fontWeight: "600",
    color: "var(--mem-text)",
    borderBottomColor: "var(--mem-text-tertiary)",
  },
  ".cm-md-table tr:last-child td": {
    borderBottom: "none",
  },
  ".cm-md-table code, .cm-md-code": {
    fontFamily: "var(--mem-font-mono)",
  },
  ".cm-md-table code": {
    padding: "0.08em 0.3em",
    borderRadius: "var(--mem-r-3)",
    backgroundColor: "var(--mem-hover)",
    color: "var(--mem-accent-warm)",
  },
  ".cm-md-table-link": {
    color: "var(--mem-link)",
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
  ".cm-md-code": {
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

export function markdownBlocks(): Extension {
  return [
    editorFocused,
    markdownBlockDecorations,
    codeBoxes,
    codeBoxScrolling,
    codeLineKeys,
    // Follow the DOM's focus and blur, not focusChangeEffect: CodeMirror drops
    // that transaction when another edit lands first (a click that focuses
    // and moves the caret), and a table then stays drawn while it is typed.
    EditorView.domEventHandlers({
      focus: (_event, view) => { view.dispatch({ effects: focusChanged.of(true) }); },
      blur: (_event, view) => { view.dispatch({ effects: focusChanged.of(false) }); },
    }),
    markdownBlockTheme,
  ];
}
