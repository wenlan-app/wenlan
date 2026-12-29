// SPDX-License-Identifier: AGPL-3.0-only
import { useRef, useState, type DragEvent } from "react";
import type { RowTarget } from "./sidebarRows";

const sameTarget = (a: RowTarget, b: RowTarget) => a === b || a !== "more" && b !== "more" && a.key === b.key && a.side === b.side;

/** Dragging a Space or folder in the sidebar to put it in the person's own
 *  order. It only lands between rows of its own list ("" is the top one, else
 *  the folder they are in), never inside another row; a top row dropped on
 *  More waits there. `target` is where a drop would put it now. */
export function useRowDrag({ enabled, onMove }: {
  readonly enabled: boolean;
  readonly onMove: (parent: string, id: string, target: RowTarget) => void;
}) {
  const dragged = useRef<{ parent: string; id: string } | null>(null);
  const [dragging, setDragging] = useState<string | null>(null);
  const [target, setTarget] = useState<{ parent: string; to: RowTarget } | null>(null);
  const targetOf = (event: DragEvent): RowTarget | null => {
    const row = dragged.current;
    if (!row || !(event.target instanceof Element)) return null;
    if (row.parent === "" && event.target.closest("[data-sidebar-more]")) return "more";
    const over = event.target.closest<HTMLElement>(`[data-row-parent="${CSS.escape(row.parent)}"]`);
    const key = over?.dataset.row;
    if (!over || key === undefined || key === row.id) return null;
    const bounds = (over.querySelector(".notes-inventory-collection-row") ?? over).getBoundingClientRect();
    return { key, side: event.clientY < bounds.top + bounds.height / 2 ? "before" : "after" };
  };
  const end = () => { dragged.current = null; setDragging(null); setTarget(null); };
  return {
    /** A row, not a page, is being dragged. */
    active: () => dragged.current !== null,
    dragging,
    target,
    headProps: (parent: string, id: string) => !enabled ? undefined : {
      draggable: true,
      onDragStart: (event: DragEvent) => {
        dragged.current = { parent, id };
        setDragging(`${parent}\n${id}`);
        event.dataTransfer.effectAllowed = "move";
        // A type of our own, so a drop on the open page types nothing into it.
        event.dataTransfer.setData("application/x-wenlan-row", id);
      },
      onDragEnd: end,
    },
    onDragOver: (event: DragEvent) => {
      const to = targetOf(event);
      const parent = dragged.current?.parent ?? "";
      // This runs many times a second: only a new place draws the list again.
      setTarget(now => !to ? null : now?.parent === parent && sameTarget(now.to, to) ? now : { parent, to });
      if (to) { event.preventDefault(); event.dataTransfer.dropEffect = "move"; }
    },
    onDragLeave: (event: DragEvent<HTMLElement>) => {
      if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) setTarget(null);
    },
    onDrop: (event: DragEvent) => {
      const to = targetOf(event);
      const row = dragged.current;
      end();
      if (!to || !row) return;
      event.preventDefault();
      onMove(row.parent, row.id, to);
    },
  };
}
