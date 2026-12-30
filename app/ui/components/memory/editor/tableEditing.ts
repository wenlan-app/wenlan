// SPDX-License-Identifier: AGPL-3.0-only
import { isolateHistory, redo, standardKeymap, undo } from "@codemirror/commands";
import { markdownLanguage } from "@codemirror/lang-markdown";
import { defineLanguageFacet, Language } from "@codemirror/language";
import { searchPanelOpen } from "@codemirror/search";
import { Annotation, EditorState, Facet, Prec, Transaction, type Extension, type TransactionSpec } from "@codemirror/state";
import {
  Decoration, drawSelection, EditorView, keymap, runScopeHandlers, ViewPlugin, type Command, type ViewUpdate, WidgetType,
} from "@codemirror/view";
import { runMarkdownCommand } from "./markdownCommands";
import "./tableControls.css";
import type { MarkdownParser } from "@lezer/markdown";
import { hideFileStates, showFileStates } from "./writingPresentation";
import { createTableControls, type TableControls, type TableSpot } from "./tableControls";
import {
  type CellSpot, cellAtSelection, decodeCell, deleteColumn, deleteRow, deleteTable, fillRow, findTables, insertColumn, insertRow,
  moveColumn, moveRow, type TableModel, tablesField, typedInCell, writeCell,
} from "./tableModel";

/**
 * Typing right in a table's cells. The table stays drawn; the cell with the
 * caret holds a small editor of its own, and what is typed there goes straight
 * to that cell's text on the page. The page's selection always names the open
 * cell, so undo, find and saving work as for any other text.
 */
export interface TableLabels {
  cell(row: number, column: number): string;
  addRow: string;
  addColumn: string;
  rowMenu: string;
  columnMenu: string;
  insertAbove: string;
  insertBelow: string;
  moveUp: string;
  moveDown: string;
  deleteRow: string;
  insertLeft: string;
  insertRight: string;
  moveLeft: string;
  moveRight: string;
  deleteColumn: string;
  deleteTable: string;
}

export interface TableEditingOptions {
  labels(): TableLabels;
  /** What else a cell understands: hidden marks, links, the `[[` menu. */
  cellExtensions(page: EditorView): Extension;
  /** The page takes no change for now, so a cell must not show one it would lose. */
  held?(page: EditorView): boolean;
}

const tableOptions = Facet.define<TableEditingOptions, TableEditingOptions | null>({
  combine: (values) => values[0] ?? null,
});

/** On a change that came from the page, so the cell does not send it back. */
const fromPage = Annotation.define<boolean>();

// A cell holds one paragraph's worth of Markdown: "# " or "- " in it is text.
const cellLanguage = new Language(defineLanguageFacet(), (markdownLanguage.parser as MarkdownParser).configure({
  remove: [
    "LinkReference", "IndentedCode", "FencedCode", "Blockquote", "HorizontalRule", "BulletList", "OrderedList",
    "ATXHeading", "HTMLBlock", "SetextHeading", "Table", "TaskList",
  ],
}), [], "markdown-cell");

const editable = (state: EditorState) => !state.readOnly && state.facet(EditorView.editable);
const isHeld = (view: EditorView) => !!view.state.facet(tableOptions)?.held?.(view);
const isActive = (view: EditorView) => view.root.activeElement === view.contentDOM;
const withoutEndSpaces = (text: string) => text.replace(/^[ \t]+|[ \t]+$/g, "");

const drawnTables = new WeakMap<HTMLElement, TableWidget>();
const controlsOf = new WeakMap<HTMLElement, TableControls>();

/** Text that reads the same with or without the Markdown rules. */
const PLAIN = /^(?!.*mem_)[^*_~`[\]<>&\\/:@^!\n]*$/;

/**
 * Draws closed cells with the same rules as an open one, so opening a cell
 * changes nothing on screen: one hidden cell editor draws each text, and the
 * drawing is copied into the table.
 */
class CellDrawer {
  private editor: EditorView | null = null;
  private readonly drawn = new Map<string, HTMLElement>();

  constructor(private readonly page: EditorView) {}

  draw(cell: HTMLElement, raw: string): void {
    hideFileStates(cell);
    const { text } = decodeCell(raw);
    const options = this.page.state.facet(tableOptions);
    if (!options || PLAIN.test(text)) {
      cell.textContent = text;
      return;
    }
    let copy = this.drawn.get(raw);
    if (!copy) {
      this.editor ??= new EditorView({
        state: EditorState.create({ extensions: [options.cellExtensions(this.page), cellLanguage, EditorView.lineWrapping] }),
      });
      this.editor.dispatch({ changes: { from: 0, to: this.editor.state.doc.length, insert: text }, selection: { anchor: 0 }, filter: false });
      copy = document.createElement("div");
      this.editor.contentDOM.querySelectorAll(".cm-line").forEach((line, index) => {
        if (index) copy!.append(document.createElement("br"));
        copy!.append(...line.cloneNode(true).childNodes);
      });
      // A picture of the link: the open cell holds the one that works.
      copy.querySelectorAll("a").forEach((link) => { link.removeAttribute("href"); link.removeAttribute("tabindex"); });
      this.drawn.set(raw, copy);
    }
    cell.replaceChildren(...copy.cloneNode(true).childNodes);
    showFileStates(this.page, cell);
  }

  /** Forgets every drawing, after what the links lead to has changed. */
  destroy(): void {
    this.editor?.destroy();
    this.editor = null;
    this.drawn.clear();
  }
}

class TableWidget extends WidgetType {
  constructor(readonly rows: readonly (readonly string[])[], readonly align: TableModel["align"], readonly columns: number, readonly canEdit: boolean) {
    super();
  }

  eq(other: TableWidget): boolean {
    return other.canEdit === this.canEdit && JSON.stringify([other.rows, other.align]) === JSON.stringify([this.rows, this.align]);
  }

  toDOM(view: EditorView): HTMLElement {
    const box = document.createElement("div");
    box.className = "cm-md-table-box";
    const scroller = box.appendChild(document.createElement("div"));
    scroller.className = "cm-md-table-wrap";
    const table = scroller.appendChild(document.createElement("table"));
    table.className = "cm-md-table";
    this.draw(table, view);
    const editing = () => view.plugin(tableEditor);
    controlsOf.set(box, createTableControls(box, {
      labels: () => view.state.facet(tableOptions)?.labels() ?? null,
      size: () => { const shown = drawnTables.get(box); return { rows: shown?.rows.length ?? 0, columns: shown?.columns ?? 0 }; },
      run: (action, spot) => editing()?.runAt(box, action, spot),
      closed: () => editing()?.refocus(),
    }));
    box.addEventListener("mousedown", (event) => editing()?.press(box, event));
    box.addEventListener("click", (event) => editing()?.click(box, event));
    box.addEventListener("keydown", (event) => editing()?.skipPage(event));
    box.addEventListener("focusout", (event) => editing()?.blurred(box, event));
    this.adopt(box);
    return box;
  }

  destroy(box: HTMLElement): void {
    controlsOf.get(box)?.closeMenu();
    hideFileStates(box);
  }

  updateDOM(box: HTMLElement, view: EditorView): boolean {
    const old = drawnTables.get(box);
    const table = box.querySelector("table");
    if (!old || !table) return false;
    if (old.rows.length !== this.rows.length || old.columns !== this.columns || JSON.stringify(old.align) !== JSON.stringify(this.align)) {
      this.draw(table, view);
    } else {
      const drawer = view.plugin(tableEditor)?.drawer ?? new CellDrawer(view);
      this.rows.forEach((row, r) => {
        for (let c = 0; c < this.columns; c++) {
          const cell = table.rows[r].cells[c];
          // The open cell draws itself.
          if (row[c] !== old.rows[r][c] && !cell.querySelector(".cm-md-cell-editor")) drawer.draw(cell, row[c] ?? "");
        }
      });
    }
    controlsOf.get(box)?.closeMenu();
    this.adopt(box);
    return true;
  }

  ignoreEvent(): boolean {
    return true;
  }

  private adopt(box: HTMLElement): void {
    drawnTables.set(box, this);
    box.classList.toggle("is-editable", this.canEdit);
  }

  private draw(table: HTMLTableElement, view: EditorView): void {
    const drawer = view.plugin(tableEditor)?.drawer ?? new CellDrawer(view);
    hideFileStates(table);
    table.replaceChildren();
    const head = table.createTHead();
    const body = table.createTBody();
    this.rows.forEach((cells, r) => {
      const row = (r === 0 ? head : body).insertRow();
      for (let c = 0; c < this.columns; c++) {
        const cell = document.createElement(r === 0 ? "th" : "td");
        const align = this.align[c];
        if (align) cell.style.textAlign = align;
        drawer.draw(cell, cells[c] ?? "");
        row.appendChild(cell);
      }
    });
  }
}

export function tableDecoration(state: EditorState, table: TableModel) {
  const rows = table.rows.map((row) => row.cells.map((cell) => cell.raw));
  return Decoration.replace({
    widget: new TableWidget(rows, table.align, table.columns, state.facet(tableOptions) !== null && editable(state)),
    block: true,
  }).range(table.from, table.to);
}

export type TableAction =
  | "insertAbove" | "insertBelow" | "moveUp" | "moveDown" | "deleteRow"
  | "insertLeft" | "insertRight" | "moveLeft" | "moveRight" | "deleteColumn"
  | "deleteTable";

function changeFor(state: EditorState, table: TableModel, action: TableAction, { row, column }: TableSpot): TransactionSpec | null {
  switch (action) {
    case "insertAbove": return row > 0 ? insertRow(state, table, row, column) : null;
    case "insertBelow": return insertRow(state, table, row + 1, column);
    case "moveUp": return moveRow(state, table, row, -1, column);
    case "moveDown": return moveRow(state, table, row, 1, column);
    case "deleteRow": return row > 0 ? deleteRow(state, table, row, column) : null;
    case "insertLeft": return insertColumn(state, table, column, row);
    case "insertRight": return insertColumn(state, table, column + 1, row);
    case "moveLeft": return moveColumn(state, table, column, -1, row);
    case "moveRight": return moveColumn(state, table, column, 1, row);
    case "deleteColumn": return deleteColumn(state, table, column, row);
    case "deleteTable": return deleteTable(state, table);
  }
}

interface OpenCell { readonly editor: EditorView; readonly element: HTMLTableCellElement; readonly row: number; readonly column: number }

/** The letter under a point: WebKit and Chromium name this one way, the standard another. */
function textAt(doc: Document, { clientX, clientY }: MouseEvent): Range | null {
  if (doc.caretRangeFromPoint) return doc.caretRangeFromPoint(clientX, clientY);
  const at = doc.caretPositionFromPoint?.(clientX, clientY);
  if (!at) return null;
  const range = doc.createRange();
  range.setStart(at.offsetNode, at.offset);
  return range;
}

class TableEditor {
  open: OpenCell | null = null;
  private found: HTMLElement | null = null;
  /** The page's selection as the open cell last set it. */
  private sent: { anchor: number; head: number } | null = null;
  /** The page has the focus for one command. */
  private paused = false;
  private dragged = false;
  private queued = false;
  private gone = false;
  /** Until when Tab leaves the editor, after Escape. */
  private tabLeaves = 0;
  /** The blank line under a table that an input method started to fill. */
  private composedAt: number | null = null;

  readonly drawer: CellDrawer;

  constructor(readonly view: EditorView) {
    this.drawer = new CellDrawer(view);
  }

  update(update: ViewUpdate): void {
    if (this.composedAt !== null) this.composedAt = update.changes.mapPos(this.composedAt, -1);
    if (update.transactions.length || update.focusChanged || update.viewportChanged) this.queue();
  }

  destroy(): void {
    this.gone = true;
    this.drawer.destroy();
    this.open?.editor.destroy();
  }

  /** Pages were added, renamed or read in: the drawn links may read differently. */
  linksChanged(): void {
    this.drawer.destroy();
    for (const box of this.view.contentDOM.querySelectorAll<HTMLElement>(".cm-md-table-box")) {
      const { rows } = drawnTables.get(box)!;
      for (const row of box.querySelector("table")!.rows) {
        for (const cell of row.cells) {
          // Only links can read differently, and the open cell draws itself.
          const raw = rows[row.rowIndex][cell.cellIndex] ?? "";
          if (raw.includes("[") && cell !== this.open?.element) this.drawer.draw(cell, raw);
        }
      }
    }
  }

  /** The focus left the open cell or one of its table's buttons. */
  blurred(box: HTMLElement, event: FocusEvent): void {
    if (!box.contains(event.relatedTarget as Node | null)) this.queue();
  }

  /** Follow the page once its own update is drawn. */
  queue(): void {
    if (this.queued) return;
    this.queued = true;
    queueMicrotask(() => {
      this.queued = false;
      if (!this.gone) this.follow();
    });
  }

  /** Opens, updates or closes the cell so it matches the page's selection. */
  follow(): void {
    if (this.paused) return;
    const { view } = this;
    const spot = editable(view.state) && view.state.facet(tableOptions) ? cellAtSelection(view.state) : null;
    const inCell = !!this.open && isActive(this.open.editor);
    this.showFound(spot);
    // The open cell stays open while Tab walks its table's buttons, or a link is typed for its text.
    const box = this.open?.element.closest(".cm-md-table-box");
    const focused = view.root.activeElement;
    if (spot && !inCell && (box?.contains(focused) || focused?.closest(".cm-selection-menu")) && spot.row === this.open?.row && spot.column === this.open.column) return;
    if (!spot || !(inCell || isActive(view))) {
      if (inCell) view.focus();
      this.close();
      return;
    }
    const element = this.elementOf(spot);
    if (!element) return;
    const { raw } = spot.table.rows[spot.row].cells[spot.column];
    const { text } = decodeCell(raw);
    if (this.open?.element === element && element.contains(this.open.editor.dom)) {
      this.refresh(this.open.editor, text, spot);
    } else {
      const old = this.open;
      hideFileStates(element);
      element.replaceChildren();
      this.open = { editor: this.createEditor(element, text, spot), element, row: spot.row, column: spot.column };
      this.open.editor.focus();
      this.sent = null;
      this.closeCell(old);
      controlsOf.get(element.closest<HTMLElement>(".cm-md-table-box")!)?.show(element);
    }
    if (isActive(view)) this.open.editor.focus();
  }

  private refresh(editor: EditorView, text: string, spot: CellSpot): void {
    if (editor.composing) return;
    const shown = editor.state.doc.toString();
    const { anchor, head } = this.view.state.selection.main;
    const changed = withoutEndSpaces(shown) !== text;
    if (!changed && this.sent?.anchor === anchor && this.sent.head === head) return;
    let from = 0;
    let end = 0;
    if (changed) {
      const most = Math.min(shown.length, text.length);
      while (from < most && shown[from] === text[from]) from++;
      while (end < most - from && shown[shown.length - 1 - end] === text[text.length - 1 - end]) end++;
    }
    editor.dispatch({
      ...(changed ? { changes: { from, to: shown.length - end, insert: text.slice(from, text.length - end) } } : {}),
      selection: { anchor: spot.anchor, head: spot.head },
      annotations: fromPage.of(true),
      filter: false,
      scrollIntoView: true,
    });
    this.sent = { anchor, head };
  }

  /** What was typed or selected in the cell, put on the page. */
  private send(transactions: readonly Transaction[], editor: EditorView): void {
    editor.update(transactions);
    const own = transactions.filter((transaction) => !transaction.annotation(fromPage));
    if (this.open?.editor !== editor || !own.some((transaction) => transaction.docChanged || transaction.selection)) return;
    const { view, open } = this;
    const spot = cellAtSelection(view.state);
    if (!spot || spot.row !== open.row || spot.column !== open.column || !editable(view.state)) {
      this.queue();
      return;
    }
    const { anchor, head } = editor.state.selection.main;
    const edit = own.find((transaction) => transaction.docChanged);
    const spec = writeCell(view.state, spot.table.rows[spot.row], spot.column, editor.state.doc.toString(), anchor, head);
    const isolate = edit?.annotation(isolateHistory);
    const userEvent = edit?.annotation(Transaction.userEvent);
    const before = view.state.selection.main;
    const at = spec.selection as { anchor: number; head: number };
    // A space at the cell's end changes nothing yet, and must not cut an undo step in two.
    // The cell has already kept its marks whole; the page takes it as it is.
    if (spec.changes || at.anchor !== before.anchor || at.head !== before.head) view.dispatch({
      ...spec,
      filter: false,
      ...(spec.changes && userEvent ? { userEvent } : {}),
      annotations: [typedInCell.of(true), ...(isolate ? [isolateHistory.of(isolate)] : [])],
    });
    const { main } = view.state.selection;
    this.sent = { anchor: main.anchor, head: main.head };
  }

  private createEditor(parent: HTMLElement, doc: string, spot: CellSpot): EditorView {
    const { view } = this;
    const options = view.state.facet(tableOptions)!;
    return new EditorView({
      parent,
      dispatchTransactions: (transactions, editor) => this.send(transactions, editor),
      state: EditorState.create({
        doc,
        selection: { anchor: spot.anchor, head: spot.head },
        extensions: [
          Prec.high(keymap.of(this.cellKeys())),
          options.cellExtensions(view),
          EditorState.transactionFilter.of((transaction) =>
            transaction.docChanged && !transaction.annotation(fromPage) && options.held?.(view) ? [] : transaction),
          cellLanguage,
          EditorView.editorAttributes.of({ class: "cm-md-cell-editor" }),
          EditorView.lineWrapping,
          drawSelection(),
          keymap.of(standardKeymap),
          keymap.of([{ any: (_editor, event) => this.toPage(event) }]),
          EditorView.contentAttributes.of({ "aria-label": options.labels().cell(spot.row + 1, spot.column + 1) }),
          EditorView.domEventHandlers({
            beforeinput: (event) => {
              if (options.held?.(view)) {
                event.preventDefault();
                return true;
              }
              if (event.inputType !== "historyUndo" && event.inputType !== "historyRedo") return false;
              event.preventDefault();
              this.onPage(event.inputType === "historyUndo" ? undo : redo);
              return true;
            },
            paste: (event, editor) => this.paste(event, editor),
          }),
          cellTheme,
        ],
      }),
    });
  }

  private closeCell(cell: OpenCell | null): void {
    if (!cell) return;
    cell.editor.destroy();
    const box = cell.element.closest<HTMLElement>(".cm-md-table-box");
    const raw = box && drawnTables.get(box)?.rows[(cell.element.parentElement as HTMLTableRowElement).rowIndex]?.[cell.element.cellIndex];
    this.drawer.draw(cell.element, raw ?? "");
    if (box && !box.contains(this.open?.element ?? null)) controlsOf.get(box)?.show(null);
  }

  private close(): void {
    const { open } = this;
    this.open = null;
    this.closeCell(open);
  }

  /** Find walks through cells while its own field has the focus: ring the match. */
  private showFound(spot: CellSpot | null): void {
    const { state } = this.view;
    const element = spot && spot.anchor !== spot.head && searchPanelOpen(state) ? this.elementOf(spot) : null;
    if (element === this.found) return;
    this.found?.classList.remove("is-found");
    this.found = element;
    element?.classList.add("is-found");
    element?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  private boxOf(table: TableModel): HTMLElement | null {
    return [...this.view.contentDOM.querySelectorAll<HTMLElement>(".cm-md-table-box")]
      .find((box) => this.view.posAtDOM(box) === table.from) ?? null;
  }

  elementOf({ table, row, column }: { table: TableModel; row: number; column: number }): HTMLTableCellElement | null {
    return this.boxOf(table)?.querySelector("table")?.rows[row]?.cells[column] ?? null;
  }

  /** The table a box shows now. */
  private tableOf(box: HTMLElement): TableModel | null {
    const at = this.view.posAtDOM(box);
    return findTables(this.view.state).find((table) => table.from === at) ?? null;
  }

  /** Puts the caret in a cell and opens it. */
  goTo(table: TableModel, row: number, column: number, place: "start" | "end" | { x: number; y?: number }): void {
    const { view } = this;
    if (column >= table.rows[row].cells.length) {
      if (isHeld(this.view)) return;
      this.dispatch(fillRow(view.state, table, row, column));
    } else {
      const cell = table.rows[row].cells[column];
      view.dispatch({ selection: { anchor: place === "end" ? cell.to : cell.from }, filter: false });
    }
    if (!this.open) view.focus();
    this.follow();
    const editor = this.open?.editor;
    if (!editor) return;
    if (typeof place === "object") {
      const line = editor.coordsAtPos(0);
      const at = editor.posAtCoords({ x: place.x, y: place.y ?? ((line?.top ?? 0) + (line?.bottom ?? 0)) / 2 }, false);
      editor.dispatch({ selection: { anchor: at }, userEvent: "select.pointer" });
      if (place.y !== undefined) return;
    }
    this.reveal();
  }

  private reveal(): void {
    this.open?.element.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  private dispatch(spec: TransactionSpec): void {
    this.view.dispatch({ ...spec, filter: false, annotations: isolateHistory.of("full") });
  }

  /** Runs a command on the page itself. A redrawn table must not take the focus with it. */
  onPage(command: (page: EditorView) => unknown): void {
    this.paused = true;
    try {
      this.view.focus();
      command(this.view);
    } finally {
      this.paused = false;
    }
    this.follow();
  }

  refocus(): void {
    if (this.gone) return;
    if (!this.open) this.view.focus();
    else this.open.editor.focus();
  }

  runAt(box: HTMLElement, action: TableAction, spot: TableSpot): void {
    const table = this.tableOf(box);
    if (!table) return;
    const at = this.spot();
    // Undo goes back to where the caret was: that is here, not at the page's start.
    if (editable(this.view.state) && (at?.table.from !== table.from || at.row !== spot.row)) {
      const { cells } = table.rows[spot.row];
      this.view.dispatch({ selection: { anchor: cells[Math.min(spot.column, cells.length - 1)].from }, filter: false });
    }
    this.change(table, action, spot);
  }

  private change(table: TableModel, action: TableAction, spot: TableSpot): boolean {
    const spec = changeFor(this.view.state, table, action, spot);
    if (!spec || !editable(this.view.state) || isHeld(this.view)) return true;
    this.onPage(() => this.dispatch(spec));
    this.reveal();
    return true;
  }

  // --- The mouse ---

  /**
   * A press on a drawn cell. Focus stays where it is until the button is up:
   * a click opens the cell, a drag inside one picks its text to type over, and
   * a drag over several picks their text to copy.
   */
  press(box: HTMLElement, event: MouseEvent): void {
    this.dragged = false;
    const target = event.target as HTMLElement;
    if (event.button !== 0 || this.open?.element.contains(target) || !editable(this.view.state)) return;
    event.preventDefault();
    const { ownerDocument: doc } = box;
    const start = textAt(doc, event);
    const from = target.closest<HTMLTableCellElement>("th, td");
    let last = event;
    const move = (moved: MouseEvent) => {
      last = moved;
      if (!this.dragged && Math.hypot(moved.clientX - event.clientX, moved.clientY - event.clientY) < 4) return;
      if (!this.dragged) {
        this.dragged = true;
        (this.view.root.activeElement as HTMLElement | null)?.blur();
      }
      const end = textAt(doc, moved);
      if (start && end && box.contains(end.startContainer)) {
        doc.getSelection()?.setBaseAndExtent(start.startContainer, start.startOffset, end.startContainer, end.startOffset);
      }
    };
    const release = () => {
      doc.removeEventListener("mousemove", move);
      doc.removeEventListener("mouseup", release, true);
      const picked = doc.getSelection();
      if (!this.dragged || !from || !picked || !from.contains(picked.anchorNode) || !from.contains(picked.focusNode)) return;
      this.openAt(box, event);
      const editor = this.open?.editor;
      const head = editor?.posAtCoords({ x: last.clientX, y: last.clientY }, false);
      if (editor && head !== undefined) editor.dispatch({ selection: { anchor: editor.state.selection.main.anchor, head }, userEvent: "select.pointer" });
    };
    doc.addEventListener("mousemove", move);
    doc.addEventListener("mouseup", release, true);
  }

  click(box: HTMLElement, event: MouseEvent): void {
    const target = event.target as HTMLElement;
    if (event.button !== 0 || this.dragged || this.open?.element.contains(target)) return;
    const onLink = !!target.closest("a");
    this.openAt(box, event);
    if (!onLink) return;
    // The open cell draws the link itself; one click on it is enough.
    const link = box.ownerDocument.elementFromPoint(event.clientX, event.clientY)?.closest("a");
    if (link && this.open?.element.contains(link)) {
      link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, clientX: event.clientX, clientY: event.clientY, ctrlKey: event.ctrlKey, metaKey: event.metaKey, shiftKey: event.shiftKey, altKey: event.altKey }));
    }
  }

  /** Opens the cell at, or nearest to, a point, with the caret there. */
  private openAt(box: HTMLElement, event: MouseEvent): void {
    const table = this.tableOf(box);
    const rows = [...box.querySelector("table")!.rows];
    if (!table || !editable(this.view.state)) return;
    const near = (from: number, to: number, at: number) => Math.max(from - at, at - to, 0);
    const closest = <T extends HTMLElement>(items: T[], distance: (rect: DOMRect) => number) => items
      .map((item, index) => ({ index, by: distance(item.getBoundingClientRect()) }))
      .reduce((best, item) => item.by < best.by ? item : best).index;
    const row = closest(rows, (rect) => near(rect.top, rect.bottom, event.clientY));
    const column = closest([...rows[row].cells], (rect) => near(rect.left, rect.right, event.clientX));
    this.goTo(table, row, column, { x: event.clientX, y: event.clientY });
  }

  // --- The keyboard ---

  private spot(): CellSpot | null {
    return cellAtSelection(this.view.state);
  }

  private cellKeys() {
    const step = (by: -1 | 1): Command => () => {
      const spot = this.spot();
      if (!spot) return false;
      const { table, row, column } = spot;
      const next = row * table.columns + column + by;
      if (next < 0) this.leave(table, -1);
      else if (next >= table.rows.length * table.columns) this.change(table, "insertBelow", { row, column: 0 });
      else this.goTo(table, Math.floor(next / table.columns), next % table.columns, "end");
      return true;
    };
    const across = (by: -1 | 1): Command => (editor) => {
      const { empty, head } = editor.state.selection.main;
      const spot = this.spot();
      if (!spot || !empty || head !== (by < 0 ? 0 : editor.state.doc.length)) return false;
      const { table, row, column } = spot;
      const next = row * table.columns + column + by;
      if (next < 0 || next >= table.rows.length * table.columns) this.leave(table, by);
      else this.goTo(table, Math.floor(next / table.columns), next % table.columns, by < 0 ? "end" : "start");
      return true;
    };
    const vertical = (by: -1 | 1): Command => (editor) => {
      const { empty, head } = editor.state.selection.main;
      const spot = this.spot();
      if (!spot || !empty) return false;
      const caret = editor.coordsAtPos(head);
      const edge = editor.coordsAtPos(by < 0 ? 0 : editor.state.doc.length);
      if (caret && edge && Math.abs(caret.top - edge.top) > 3) return false;
      const { table, row, column } = spot;
      if (row + by < 0 || row + by >= table.rows.length) this.leave(table, by);
      else this.goTo(table, row + by, column, caret ? { x: caret.left } : "end");
      return true;
    };
    const act = (action: TableAction): Command => () => {
      const spot = this.spot();
      return !!spot && this.change(spot.table, action, spot);
    };
    return [
      { key: "Tab", run: step(1), shift: step(-1) },
      {
        key: "Enter",
        run: () => {
          const spot = this.spot();
          if (!spot) return false;
          if (spot.row === spot.table.rows.length - 1) return this.change(spot.table, "insertBelow", spot);
          this.goTo(spot.table, spot.row + 1, spot.column, "end");
          return true;
        },
        shift: (editor: EditorView) => {
          editor.dispatch(editor.state.replaceSelection("\n"), { userEvent: "input", scrollIntoView: true });
          return true;
        },
      },
      { key: "ArrowUp", run: vertical(-1) },
      { key: "ArrowDown", run: vertical(1) },
      { key: "ArrowLeft", run: across(-1) },
      { key: "ArrowRight", run: across(1) },
      { key: "Alt-ArrowUp", run: act("moveUp") },
      { key: "Alt-ArrowDown", run: act("moveDown") },
      { key: "Mod-b", run: (editor: EditorView) => runMarkdownCommand(editor, "bold") || true },
      { key: "Mod-i", run: (editor: EditorView) => runMarkdownCommand(editor, "italic") || true },
      {
        // The cell first; again, or in an empty cell, the whole page.
        key: "Mod-a",
        run: (editor: EditorView) => {
          const { from, to } = editor.state.selection.main;
          const { length } = editor.state.doc;
          if (length > 0 && !(from === 0 && to === length)) return false;
          this.onPage(() => this.view.dispatch({ selection: { anchor: 0, head: this.view.state.doc.length }, userEvent: "select" }));
          return true;
        },
      },
    ];
  }

  /** Undo, save, find and Escape are the page's. */
  private toPage(event: KeyboardEvent): boolean {
    const mod = event.ctrlKey || event.metaKey;
    const forPage = event.key === "Escape" || event.key === "F3" || (mod && !event.altKey && /^([zyfg]|Enter)$/i.test(event.key));
    if (!forPage) return false;
    let handled = false;
    const cell = this.open?.editor;
    this.onPage(() => { handled = runScopeHandlers(this.view, event, "editor"); });
    // As on the page, Escape and then Tab leaves the editor.
    if (event.key === "Escape") {
      cell?.setTabFocusMode(2000);
      this.tabLeaves = Date.now() + 2000;
    }
    return handled;
  }

  /** Shift+Tab after Escape: past the page the cell sits in, which would only open the cell again. */
  skipPage(event: KeyboardEvent): void {
    if (event.key !== "Tab" || !event.shiftKey || Date.now() > this.tabLeaves || !this.open?.editor.dom.contains(event.target as Node)) return;
    const { contentDOM } = this.view;
    const tabIndex = contentDOM.getAttribute("tabindex");
    contentDOM.tabIndex = -1;
    setTimeout(() => {
      if (tabIndex === null) contentDOM.removeAttribute("tabindex");
      else contentDOM.setAttribute("tabindex", tabIndex);
    });
  }

  composeStarts(): void {
    const { state } = this.view;
    const line = state.doc.lineAt(state.selection.main.head);
    if (!line.text.trim() && findTables(state).some((table) => table.to + 1 === line.from)) this.composedAt = line.from;
  }

  composeEnded(): void {
    const at = this.composedAt;
    if (this.gone || at === null || this.view.composing) return;
    this.composedAt = null;
    const { state } = this.view;
    const line = state.doc.lineAt(at);
    if (!line.text.trim() || line.text.includes("|") || !findTables(state).some((table) => table.to + 1 === line.from)) return;
    this.view.dispatch({ changes: { from: line.from, insert: state.lineBreak }, userEvent: "input.type.compose", filter: false });
  }

  /** Moves the caret to the line above or below the table, making one at the page's edge. */
  leave(table: TableModel, by: -1 | 1): void {
    const { doc, lineBreak } = this.view.state;
    const spec: TransactionSpec = by < 0
      ? table.from > 0 ? { selection: { anchor: table.from - 1 } } : { changes: { from: 0, insert: lineBreak }, selection: { anchor: 0 }, userEvent: "input" }
      : table.to < doc.length ? { selection: { anchor: table.to + 1 } } : { changes: { from: table.to, insert: lineBreak }, selection: { anchor: table.to + 1 }, userEvent: "input" };
    this.onPage(() => this.view.dispatch({ ...spec, scrollIntoView: true }));
  }

  private paste(event: ClipboardEvent, editor: EditorView): boolean {
    const data = event.clipboardData;
    if (!data) return false;
    const text = data.getData("text/plain").replace(/\r\n?/g, "\n").replace(/\n+$/, "");
    if (text) {
      event.preventDefault();
      editor.dispatch(editor.state.replaceSelection(text), { userEvent: "input.paste", scrollIntoView: true });
      return true;
    }
    const spot = this.spot();
    if (!spot || data.types.length === 0) return false;
    // A picture has no place in a cell: it goes on the line under the table.
    event.preventDefault();
    this.leave(spot.table, 1);
    this.view.contentDOM.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    return true;
  }

  /** The cell's editor when the caret is in one. */
  get cell(): EditorView | null {
    return this.open?.editor ?? null;
  }
}

const tableEditor = ViewPlugin.fromClass(TableEditor);

/** The open cell's editor, for commands on the text the person is typing. */
export function openCellEditor(view: EditorView): EditorView | null {
  return view.plugin(tableEditor)?.cell ?? null;
}

export function refreshTableLinks(view: EditorView): void {
  view.plugin(tableEditor)?.linksChanged();
}

/** Undo or redo asked for outside the keyboard while the caret is in a cell. */
export function runOnPage(view: EditorView, command: Command): void {
  const editor = view.plugin(tableEditor);
  if (editor?.open) editor.onPage(command);
  else command(view);
}

/** From the text around a table into it, instead of over it. */
const enterTable = (by: -1 | 1, key: "arrow" | "delete"): Command => (view) => {
  const { state } = view;
  const { empty, head } = state.selection.main;
  const editor = view.plugin(tableEditor);
  if (!editor || !empty || state.selection.ranges.length !== 1 || !editable(state)) return false;
  const line = state.doc.lineAt(head);
  const table = findTables(state).find((candidate) => by > 0 ? candidate.from === line.to + 1 : candidate.to + 1 === line.from);
  if (!table) return false;
  const row = by > 0 ? 0 : table.rows.length - 1;
  const edge = by > 0 ? line.to : line.from;
  if (key === "delete") {
    if (head !== edge) return false;
    // An empty line goes, unless it is all that keeps the next text out of the table.
    const next = by < 0 && line.number < state.doc.lines ? state.doc.line(line.number + 1).text : "";
    if (!line.text && !next.trim() && state.doc.lines > 1) {
      const changes = by > 0 ? { from: line.from, to: line.to + 1 } : { from: line.from - 1, to: line.to };
      view.dispatch({ changes, userEvent: "delete" });
      const moved = findTables(view.state).find((candidate) => candidate.from === (by > 0 ? line.from : table.from));
      if (moved) editor.goTo(moved, row, by > 0 ? 0 : moved.columns - 1, by > 0 ? "start" : "end");
      return true;
    }
    editor.goTo(table, row, by > 0 ? 0 : table.columns - 1, by > 0 ? "start" : "end");
    return true;
  }
  const caret = view.coordsAtPos(head);
  const last = view.coordsAtPos(edge);
  if (caret && last && Math.abs(caret.top - last.top) > 3) return false;
  let column = 0;
  for (let c = 1; caret && c < table.columns; c++) {
    const left = editor.elementOf({ table, row, column: c })?.getBoundingClientRect().left;
    if (left !== undefined && left <= caret.left) column = c;
  }
  editor.goTo(table, row, column, caret ? { x: caret.left } : "start");
  return true;
};

const stepInto = (by: -1 | 1): Command => (view) => {
  const { empty, head } = view.state.selection.main;
  const line = view.state.doc.lineAt(head);
  if (!empty || head !== (by > 0 ? line.to : line.from)) return false;
  const table = findTables(view.state).find((candidate) => by > 0 ? candidate.from === line.to + 1 : candidate.to + 1 === line.from);
  if (!table || !editable(view.state)) return false;
  view.plugin(tableEditor)?.goTo(table, by > 0 ? 0 : table.rows.length - 1, by > 0 ? 0 : table.columns - 1, by > 0 ? "start" : "end");
  return true;
};

/** Enter after the `|---|---|` line that makes a table: on to its first row. */
const enterNewTable: Command = (view) => {
  const { empty, head } = view.state.selection.main;
  const table = findTables(view.state).find((candidate) => candidate.delimiter.to === head);
  if (!empty || !table || !editable(view.state)) return false;
  if (isHeld(view)) return true;
  view.dispatch({ ...insertRow(view.state, table, 1), filter: false, annotations: isolateHistory.of("full") });
  return true;
};

/**
 * Markdown takes any text right under a table as one more row. Text typed on
 * the empty line there is meant to be below the table, so it gets a blank
 * line between; while an input method is still composing it, moving it would
 * type it twice, so then the line comes at the end.
 */
const keepTextBelowTables = EditorState.transactionFilter.of((transaction) => {
  if (!transaction.docChanged || transaction.isUserEvent("input.type.compose") || !["input", "delete", "move"].some((event) => transaction.isUserEvent(event))) return transaction;
  const { startState, newDoc } = transaction;
  const below = (doc: typeof newDoc, end: number) => {
    const line = doc.lineAt(end);
    return line.number < doc.lines ? doc.line(line.number + 1) : null;
  };
  const changes = findTables(startState).flatMap((table) => {
    if (below(startState.doc, table.to)?.text.trim() || transaction.changes.touchesRange(table.from, table.to - 1)) return [];
    const next = below(newDoc, transaction.changes.mapPos(table.to, -1));
    return next && next.text.trim() && !next.text.includes("|") ? [{ from: next.from, insert: startState.lineBreak }] : [];
  });
  return changes.length ? [transaction, { changes, sequential: true }] : transaction;
});

/** The space under a table that ends the page: a click there starts a line. */
function clickBelow(event: MouseEvent, view: EditorView): boolean {
  if (event.button !== 0 || !editable(view.state)) return false;
  const table = findTables(view.state).find((candidate) => candidate.to === view.state.doc.length);
  const editor = view.plugin(tableEditor);
  if (!table || !editor || event.clientY <= view.documentTop + view.lineBlockAt(table.from).bottom) return false;
  event.preventDefault();
  editor.leave(table, 1);
  return true;
}

const cellTheme = EditorView.theme({
  // The page's own editor styles reach in here; the extra class outranks them.
  "&.cm-editor.cm-editor": { minHeight: "0", width: "100%", border: "none", borderRadius: "0", backgroundColor: "transparent", fontSize: "inherit", overflow: "visible", outline: "none" },
  "&.cm-editor.cm-editor .cm-scroller": {
    minHeight: "0", fontFamily: "inherit", lineHeight: "inherit",
    // Safari's engine keeps room for a scrollbar when anything in here sticks
    // out for a moment, and the page below jumps. The 2px leave the caret whole.
    overflow: "hidden", margin: "0 -2px", padding: "0 2px",
  },
  "&.cm-editor.cm-editor .cm-content": {
    minHeight: "0", padding: "0", fontSize: "inherit", lineHeight: "inherit",
    // As in the cells around it: wrap between words only.
    whiteSpace: "inherit", overflowWrap: "normal", wordBreak: "normal",
  },
  "&.cm-editor.cm-editor .cm-content > .cm-line.cm-line": { padding: "0 !important", margin: "0", textAlign: "inherit" },
  "&.cm-editor.cm-editor .cm-cursorLayer, &.cm-editor.cm-editor .cm-selectionLayer": { width: "auto", clipPath: "none" },
});

const tableTheme = EditorView.theme({
  ".cm-md-table-box": {
    position: "relative",
    width: "100%",
    boxSizing: "border-box",
    // Padding, not margins: CodeMirror does not count margins, and a click
    // below the table would land a row too low.
    padding: "6px 0 14px",
  },
  // A wide table scrolls inside its own box; its width must not widen the
  // page, so its natural width is kept out of the layout.
  ".cm-md-table-wrap": { position: "relative", width: "100%", contain: "inline-size", overflowX: "auto", overflowY: "hidden", cursor: "text" },
  ".cm-md-table": { borderCollapse: "collapse", fontSize: "0.94em", lineHeight: "1.55", minWidth: "60%" },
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
  // An empty cell keeps a line's height and room for a caret.
  ".cm-md-table :is(th, td):empty::before": { content: '"\\200b"' },
  ".is-editable .cm-md-table :is(th, td)": { minWidth: "4.5em", boxSizing: "border-box" },
  ".cm-md-table th": { fontWeight: "600", color: "var(--mem-text)", borderBottomColor: "var(--mem-text-tertiary)" },
  ".cm-md-table tr:last-child td": { borderBottom: "none" },
  ".cm-md-table :is(th, td):has(> .cm-md-cell-editor), .cm-md-table .is-found": {
    outline: "2px solid var(--mem-focus-ring)",
    outlineOffset: "-2px",
    borderRadius: "var(--mem-r-3)",
  },
  // Clear of the find panel pinned at the top.
  ".cm-md-table .is-found": { scrollMarginTop: "9rem" },
  // The open cell shows its own selection; the page's would paint the whole table.
  ".cm-scroller:has(.cm-md-cell-editor, .is-found) > .cm-selectionLayer": { display: "none" },
});

export function tableEditing(options?: TableEditingOptions): Extension {
  return [
    tablesField,
    tableTheme,
    options ? [
      tableOptions.of(options),
      tableEditor,
      keepTextBelowTables,
      Prec.high(keymap.of([
        { key: "ArrowDown", run: enterTable(1, "arrow") },
        { key: "ArrowUp", run: enterTable(-1, "arrow") },
        { key: "ArrowRight", run: stepInto(1) },
        { key: "ArrowLeft", run: stepInto(-1) },
        { key: "Backspace", run: enterTable(-1, "delete") },
        { key: "Delete", run: enterTable(1, "delete") },
        { key: "Enter", run: enterNewTable },
      ])),
      EditorView.domEventHandlers({ mousedown: clickBelow }),
      EditorView.domEventObservers({
        compositionstart: (_event, view) => view.plugin(tableEditor)?.composeStarts(),
        // Once the editor has read the last of the composed text.
        compositionend: (_event, view) => { setTimeout(() => view.plugin(tableEditor)?.composeEnded(), 60); },
      }),
      // The page can only scroll to a table's edge; the cell knows its place.
      EditorView.scrollHandler.of((view, range) => {
        const spot = cellAtSelection(view.state);
        if (!spot || range.head !== view.state.selection.main.head) return false;
        const element = view.plugin(tableEditor)?.elementOf(spot);
        element?.scrollIntoView({ block: "nearest", inline: "nearest" });
        return !!element;
      }),
    ] : [],
  ];
}
