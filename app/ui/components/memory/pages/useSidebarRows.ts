// SPDX-License-Identifier: AGPL-3.0-only
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { getSidebarOrder, setSidebarOrder, type KnowledgeFolder, type Page, type SidebarOrder, type Space } from "../../../lib/tauri";
import { readRecentPageHistory } from "../../../lib/recentPages";
import { readRecentSpaceHistory } from "../../../lib/recentSpaces";
import { pageFolderPath } from "./pageInventory";
import { folderlessSpaces, arrangeInside, arrangeRows, followFolderInOrder, moveInside, moveRow, NO_SIDEBAR_ORDER, rankRows, rowHolding, sidebarRows, type RowTarget, type SidebarRow } from "./sidebarRows";

export const SIDEBAR_ORDER_QUERY_KEY = ["sidebar-order"] as const;
/** How often an open window looks for a move made on another computer. */
const ORDER_EVERY_MS = 15_000;
/** Even a short window lists a few rows; the sidebar then scrolls. */
const FEWEST_ROWS = 3;

const FOLDED = Number.POSITIVE_INFINITY;
/** How many rows Starred and Recent take, their headings included. Folding or unfolding them is no reason to measure again. */
function rowsAbove(sidebar: HTMLElement): number {
  const sections = [...sidebar.querySelectorAll(".notes-pinned-pages, .notes-recent-pages")];
  if (sections.some(section => section.querySelector('[aria-expanded="false"]'))) return FOLDED;
  return sections.reduce((count, section) => count + section.querySelectorAll(".notes-primary-link").length, sections.length);
}

// Which rows are the most used is decided once per side while the app is
// open, so the list never changes under the person's hand.
const rankings = new Map<string, readonly string[]>();
/** For tests: decide again. */
export function clearSidebarRankings() { rankings.clear(); }

// One save at a time, each made on what the library holds by then: another
// window, or a folder renamed by an AI tool, may have changed it.
let saving: Promise<unknown> = Promise.resolve();
let unsaved = 0;
/** What the library holds once every move made here is in it. */
const readOrder = async () => { await saving; return getSidebarOrder(); };

function rank(rows: readonly SidebarRow[], pages: readonly Page[]): readonly string[] {
  const count = (keys: Iterable<string | undefined>) => { const counts = new Map<string, number>(); for (const key of keys) if (key) counts.set(key, (counts.get(key) ?? 0) + 1); return counts; };
  const bare = folderlessSpaces(rows);
  const rowOf = new Map(pages.map(page => [page.id, (rowHolding(rows, pageFolderPath(page)) ?? bare.get(page.space ?? ""))?.key]));
  const opened = count(readRecentPageHistory().entries.map(entry => rowOf.get(entry.id)));
  const visited = new Set(readRecentSpaceHistory().entries.map(entry => entry.id));
  const held = count(rowOf.values());
  return rankRows(rows, row => (opened.get(row.key) ?? 0) + Number(!!row.space && visited.has(row.space.id)), row => held.get(row.key) ?? 0);
}

/** The sidebar's Spaces and top-level folders, in the person's order. */
export function useSidebarRows({ enabled, side, spaces, folders, pages, loose, ready, listRef }: {
  /** Off where there is no such list, or nothing in it is the person's. */
  readonly enabled: boolean;
  readonly side: string;
  readonly spaces: readonly Space[];
  /** The folders this side shows, at any depth. */
  readonly folders: readonly KnowledgeFolder[];
  readonly pages: readonly Page[];
  /** The pages that lie in no folder. */
  readonly loose: readonly Page[];
  /** Everything the list and the sections above it are made of has answered. */
  readonly ready: boolean;
  readonly listRef: RefObject<HTMLElement | null>;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const saved = useQuery({ queryKey: SIDEBAR_ORDER_QUERY_KEY, queryFn: readOrder, enabled, retry: 3, staleTime: 5_000, refetchOnWindowFocus: true, refetchInterval: ORDER_EVERY_MS });
  const order = saved.data ?? NO_SIDEBAR_ORDER;
  // While the first read is being retried, the list shows as if never arranged.
  const settled = ready && !(enabled && saved.isPending && saved.failureCount === 0);
  const rows = useMemo(() => {
    const direct = new Set(pages.map(pageFolderPath));
    return sidebarRows(spaces, folders, path => direct.has(path));
  }, [spaces, folders, pages]);
  const bareSpaces = useMemo(() => folderlessSpaces(rows), [rows]);
  const rowFolders = useMemo(() => new Set(rows.flatMap(row => row.folder?.path ?? [])), [rows]);
  const ranking = useMemo(() => {
    if (!settled) return [];
    const kept = rankings.get(side) ?? rank(rows, pages);
    rankings.set(side, kept);
    return kept;
  }, [settled, side, rows, pages]);

  // How many rows fit is measured once, and again when the window's height
  // changes or Starred or Recent lists more than it did: opening a folder or
  // folding Recent moves nothing in or out.
  const [room, setRoom] = useState(Number.POSITIVE_INFINITY);
  const measured = useRef({ windowHeight: 0, above: 0 });
  const measure = useCallback(() => {
    const list = listRef.current;
    const sidebar = list?.closest<HTMLElement>(".notes-rail-nav");
    const height = sidebar?.clientHeight;
    if (!list || !sidebar || !height) return;
    const last = measured.current;
    const above = rowsAbove(sidebar);
    if (window.innerHeight === last.windowHeight && (above <= last.above || above === FOLDED)) return;
    measured.current = { windowHeight: window.innerHeight, above };
    const row = list.querySelector(".notes-inventory-collection-row")?.getBoundingClientRect().height || 30;
    // From where the rows start: "About you" stands above them in the list. So
    // may the form for a new folder, which is gone again soon and takes no room.
    const start = list.querySelector(":scope > .notes-folder-create, :scope > .notes-inventory-collections") ?? list;
    const top = start.getBoundingClientRect().top - sidebar.getBoundingClientRect().top + sidebar.scrollTop;
    const foot = parseFloat(getComputedStyle(sidebar).paddingBottom) || 0;
    setRoom(Math.max(FEWEST_ROWS, Math.floor((height - top - foot) / (row + 1)) - 1));
  }, [listRef]);
  useLayoutEffect(() => { if (settled) measure(); });
  useLayoutEffect(() => {
    const sidebar = listRef.current?.closest<HTMLElement>(".notes-rail-nav");
    if (!settled || !sidebar || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(sidebar);
    return () => observer.disconnect();
  }, [settled, listRef, measure]);

  const arranged = useMemo(() => arrangeRows(rows, order, ranking, room), [rows, order, ranking, room]);
  // Pages in no folder wait under More, unless all of it fits or there is nothing else to list.
  const looseShown = rows.length === 0 || rows.length + loose.filter(page => !bareSpaces.has(page.space ?? "")).length <= room;

  const spaceNames = spaces.map(space => space.name).join("\n");
  const knownNames = useRef(spaceNames);
  useEffect(() => {
    // The daemon follows a renamed Space's folder in the saved order.
    if (knownNames.current !== spaceNames) void queryClient.invalidateQueries({ queryKey: SIDEBAR_ORDER_QUERY_KEY });
    knownNames.current = spaceNames;
  }, [spaceNames, queryClient]);

  const save = (change: (order: SidebarOrder) => SidebarOrder) => {
    void queryClient.cancelQueries({ queryKey: SIDEBAR_ORDER_QUERY_KEY });
    queryClient.setQueryData<SidebarOrder>(SIDEBAR_ORDER_QUERY_KEY, change(order));
    unsaved += 1;
    saving = saving.then(async () => {
      const next = change(await getSidebarOrder());
      await setSidebarOrder(next);
      if (unsaved === 1) queryClient.setQueryData<SidebarOrder>(SIDEBAR_ORDER_QUERY_KEY, next);
    }).catch(() => {
      toast.error(t("pages.folders.orderError"));
      void queryClient.invalidateQueries({ queryKey: SIDEBAR_ORDER_QUERY_KEY });
    }).finally(() => { unsaved -= 1; });
  };
  return {
    settled,
    all: rows,
    ...arranged,
    /** A folder with a row of its own in the list is not listed inside another. */
    hasRow: (path: string) => rowFolders.has(path),
    rowHolding: (path: string | null) => rowHolding(rows, path),
    /** The Space with no folder of its own a page in no folder belongs to: it stands in that row. */
    bareSpaceOf: (page: Page) => bareSpaces.get(page.space ?? ""),
    looseShown,
    /** False while the saved order could not be read: a move would overwrite it. */
    canArrange: enabled && saved.isSuccess,
    move: (key: string, target: RowTarget) => save(now => moveRow(now, arrangeRows(rows, now, ranking, room), room, key, target)),
    inside: <T extends { readonly name: string }>(parent: string, list: readonly T[]) => arrangeInside(order, parent, list),
    moveInside: (parent: string, list: readonly { readonly name: string }[], name: string, target: Exclude<RowTarget, "more">) =>
      save(now => moveInside(now, parent, arrangeInside(now, parent, list).map(item => item.name), name, target)),
    /** The daemon follows a renamed or deleted folder; the list does so at once. */
    follow: (from: string, to: string | null) => {
      if (to !== null) queryClient.setQueryData<SidebarOrder>(SIDEBAR_ORDER_QUERY_KEY, current => current && followFolderInOrder(current, from, to));
      void queryClient.invalidateQueries({ queryKey: SIDEBAR_ORDER_QUERY_KEY });
    },
  };
}
