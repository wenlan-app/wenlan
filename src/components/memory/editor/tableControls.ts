// SPDX-License-Identifier: AGPL-3.0-only
import type { TableAction, TableLabels } from "./tableEditing";

/**
 * The handles on a drawn table: a grip on the row and the column under the
 * pointer (or with the caret), each opening a small menu, and a plus along the
 * bottom and right edge. They sit in the table's own padding, so showing them
 * moves nothing.
 */
export interface TableSpot { readonly row: number; readonly column: number }

export interface TableControls {
  /** The cell to show the grips for while the pointer is elsewhere. */
  show(cell: HTMLTableCellElement | null): void;
  /** The table changed or went away: an open menu would act on another row. */
  closeMenu(): void;
}

interface TableControlOptions {
  labels(): TableLabels | null;
  size(): { rows: number; columns: number };
  run(action: TableAction, spot: TableSpot): void;
  /** The menu closed without a choice. */
  closed(): void;
}

const GRIP = "cm-md-table-grip";

export function createTableControls(box: HTMLElement, options: TableControlOptions): TableControls {
  const scroller = box.querySelector<HTMLElement>(".cm-md-table-wrap")!;
  const table = box.querySelector("table")!;
  let resting: HTMLTableCellElement | null = null;
  let near: HTMLTableCellElement | null = null;
  let menuOpen = false;
  let closeMenu: () => void = () => {};

  const button = (className: string, parent: HTMLElement, press: (button: HTMLButtonElement) => void) => {
    const element = parent.appendChild(document.createElement("button"));
    element.type = "button";
    element.className = className;
    // The caret stays where it is until something is chosen.
    element.addEventListener("mousedown", (event) => { event.preventDefault(); event.stopPropagation(); });
    element.addEventListener("click", (event) => { event.preventDefault(); event.stopPropagation(); press(element); });
    return element;
  };
  /** The cell the grips stand at; a redrawn table drops the old one. */
  const shownFor = () => near?.isConnected ? near : resting?.isConnected ? resting : null;
  const spotOf = (cell: HTMLTableCellElement): TableSpot => ({ row: (cell.parentElement as HTMLTableRowElement).rowIndex, column: cell.cellIndex });

  const openMenu = (grip: HTMLButtonElement, kind: "row" | "column") => {
    const cell = shownFor();
    const labels = options.labels();
    if (!cell || !labels) return;
    const spot = spotOf(cell);
    const { rows, columns } = options.size();
    const items: Array<[TableAction, string]> = kind === "row"
      ? [
        ...(spot.row > 0 ? [["insertAbove", labels.insertAbove]] as Array<[TableAction, string]> : []),
        ["insertBelow", labels.insertBelow],
        ...(spot.row > 1 ? [["moveUp", labels.moveUp]] as Array<[TableAction, string]> : []),
        ...(spot.row > 0 && spot.row < rows - 1 ? [["moveDown", labels.moveDown]] as Array<[TableAction, string]> : []),
        ...(spot.row > 0 ? [["deleteRow", labels.deleteRow]] as Array<[TableAction, string]> : []),
        ["deleteTable", labels.deleteTable],
      ]
      : [
        ["insertLeft", labels.insertLeft],
        ["insertRight", labels.insertRight],
        ...(spot.column > 0 ? [["moveLeft", labels.moveLeft]] as Array<[TableAction, string]> : []),
        ...(spot.column < columns - 1 ? [["moveRight", labels.moveRight]] as Array<[TableAction, string]> : []),
        ...(columns > 1 ? [["deleteColumn", labels.deleteColumn]] as Array<[TableAction, string]> : []),
        ["deleteTable", labels.deleteTable],
      ];
    const menu = document.body.appendChild(document.createElement("div"));
    menu.className = "mem-popover-surface cm-md-table-menu";
    menu.setAttribute("role", "menu");
    menu.setAttribute("aria-label", kind === "row" ? labels.rowMenu : labels.columnMenu);
    menuOpen = true;
    grip.setAttribute("aria-expanded", "true");
    const close = (chosen: boolean) => {
      if (!menuOpen) return;
      menuOpen = false;
      grip.setAttribute("aria-expanded", "false");
      document.removeEventListener("pointerdown", outside, true);
      removeEventListener("resize", dismiss);
      removeEventListener("scroll", dismiss, true);
      if (!chosen && menu.contains(document.activeElement)) queueMicrotask(options.closed);
      menu.remove();
      place();
    };
    const dismiss = () => close(false);
    closeMenu = dismiss;
    const outside = (event: Event) => { if (!menu.contains(event.target as Node)) dismiss(); };
    for (const [action, label] of items) {
      const item = menu.appendChild(document.createElement("button"));
      item.type = "button";
      item.setAttribute("role", "menuitem");
      item.textContent = label;
      if (action.startsWith("delete")) item.className = "is-danger";
      item.addEventListener("click", () => { close(true); options.run(action, spot); });
    }
    menu.addEventListener("keydown", (event) => {
      event.stopPropagation();
      const buttons = [...menu.querySelectorAll("button")];
      const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
      const next = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: -1 }[event.key];
      if (event.key === "Escape" || event.key === "Tab") { event.preventDefault(); dismiss(); }
      else if (next !== undefined) { event.preventDefault(); buttons[(next + buttons.length) % buttons.length].focus(); }
    });
    const at = grip.getBoundingClientRect();
    const { width, height } = menu.getBoundingClientRect();
    menu.style.left = `${Math.max(8, Math.min(at.left, innerWidth - width - 8))}px`;
    menu.style.top = `${at.bottom + 4 + height > innerHeight - 8 ? Math.max(8, at.top - height - 4) : at.bottom + 4}px`;
    menu.querySelector("button")!.focus({ preventScroll: true });
    document.addEventListener("pointerdown", outside, true);
    addEventListener("resize", dismiss);
    addEventListener("scroll", dismiss, true);
  };

  const rowGrip = button(`${GRIP} ${GRIP}--row`, scroller, (grip) => openMenu(grip, "row"));
  const columnGrip = button(`${GRIP} ${GRIP}--column`, scroller, (grip) => openMenu(grip, "column"));
  for (const grip of [rowGrip, columnGrip]) grip.setAttribute("aria-haspopup", "menu");
  const addRow = button("cm-md-table-add cm-md-table-add--row", box, () => {
    options.run("insertBelow", { row: options.size().rows - 1, column: 0 });
  });
  const addColumn = button("cm-md-table-add cm-md-table-add--column", box, () => {
    const cell = shownFor();
    options.run("insertRight", { row: cell ? spotOf(cell).row : 0, column: options.size().columns - 1 });
  });

  const place = () => {
    if (menuOpen) return;
    const cell = shownFor();
    const labels = options.labels();
    box.classList.toggle("has-controls", !!cell && !!labels && box.classList.contains("is-editable"));
    if (!cell || !labels) return;
    for (const [element, label] of [[rowGrip, labels.rowMenu], [columnGrip, labels.columnMenu], [addRow, labels.addRow], [addColumn, labels.addColumn]] as const) {
      element.title = label;
      element.setAttribute("aria-label", label);
    }
    const row = cell.parentElement as HTMLTableRowElement;
    rowGrip.style.top = `${row.offsetTop}px`;
    rowGrip.style.height = `${row.offsetHeight}px`;
    rowGrip.style.left = `${scroller.scrollLeft}px`;
    columnGrip.style.left = `${cell.offsetLeft}px`;
    columnGrip.style.width = `${cell.offsetWidth}px`;
    addRow.style.width = `${Math.min(table.offsetWidth, scroller.clientWidth)}px`;
    // Beside a table as wide as the page there is no room; the column's menu adds one.
    addColumn.hidden = scroller.clientWidth - table.offsetWidth < 18;
    addColumn.style.left = `${table.offsetWidth + 2}px`;
    addColumn.style.height = `${table.offsetHeight}px`;
  };
  box.addEventListener("pointermove", (event) => {
    // A change here while text is being picked makes the editor drop the pick.
    if (event.buttons) return;
    const cell = (event.target as HTMLElement).closest<HTMLTableCellElement>(".cm-md-table th, .cm-md-table td");
    if (!cell || cell === near) return;
    near = cell;
    place();
  });
  box.addEventListener("pointerleave", () => { near = null; place(); });
  scroller.addEventListener("scroll", place);
  // Typing makes a cell taller or wider under its grips.
  if (typeof ResizeObserver !== "undefined") new ResizeObserver(place).observe(table);

  return {
    show(cell) {
      resting = cell;
      place();
    },
    closeMenu: () => closeMenu(),
  };
}
