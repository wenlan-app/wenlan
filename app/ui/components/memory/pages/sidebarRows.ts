// SPDX-License-Identifier: AGPL-3.0-only
// The sidebar's one list of Spaces and top-level folders (UX-FIND-4): which
// rows it shows, in what order, and which wait under More.
import type { KnowledgeFolder, SidebarOrder, Space } from "../../../lib/tauri";
import { compareNames } from "./useKnowledgeFolders";

/** A Space with its own folder is one row, not two. */
export type SidebarRow = {
  readonly key: string;
  readonly name: string;
  readonly folder: KnowledgeFolder | null;
  readonly space: Space | null;
};

export const NO_SIDEBAR_ORDER: SidebarOrder = { shown: null, more: [], inside: {} };

/** Every Space and top-level folder once, A to Z. A team's Spaces keep their
 *  folders inside the team's: that one has a row only for what else it holds.
 *  Rules and Skills have their own rows above, so their folders get none here. */
export function sidebarRows(spaces: readonly Space[], folders: readonly KnowledgeFolder[], holdsPages: (path: string) => boolean): SidebarRow[] {
  const own = new Map(folders.filter(folder => folder.kept_by === "space").map(folder => [folder.kept_name ?? folder.name, folder]));
  const rows: SidebarRow[] = spaces.map(space => ({ key: `space:${space.id}`, name: space.name, folder: own.get(space.name) ?? null, space }));
  const taken = new Set(rows.map(row => row.folder?.path));
  const wraps = (path: string) => {
    const inside = folders.filter(folder => folder.parent_path === path);
    return inside.length > 0 && inside.every(folder => taken.has(folder.path)) && !holdsPages(path);
  };
  for (const folder of folders) if (folder.parent_path === "" && folder.kept_by !== "section" && !taken.has(folder.path) && !wraps(folder.path)) rows.push({ key: `folder:${folder.path}`, name: folder.name, folder, space: null });
  return rows.sort((left, right) => compareNames(left.name, right.name));
}

/** The Spaces with no folder of their own, by name: every Space, where Spaces keep no folders. */
export function folderlessSpaces(rows: readonly SidebarRow[]): Map<string, SidebarRow> {
  return new Map(rows.flatMap(row => row.space && !row.folder ? [[row.space.name, row] as const] : []));
}

/** The row whose folder holds `path`, the innermost when a Space's lies in a team's. */
export function rowHolding(rows: readonly SidebarRow[], path: string | null): SidebarRow | undefined {
  if (!path) return undefined;
  return rows.filter(row => row.folder && (path === row.folder.path || path.startsWith(`${row.folder.path}/`)))
    .sort((left, right) => right.folder!.path.length - left.folder!.path.length)[0];
}

/** Row keys, most used first: starred Spaces, then what was opened most, then what holds most. */
export function rankRows(rows: readonly SidebarRow[], opened: (row: SidebarRow) => number, held: (row: SidebarRow) => number): string[] {
  const score = new Map(rows.map(row => [row.key, [Number(!!row.space?.starred), opened(row), held(row)] as const]));
  return [...rows].sort((left, right) => {
    const [a, b] = [score.get(left.key)!, score.get(right.key)!];
    return b[0] - a[0] || b[1] - a[1] || b[2] - a[2];
  }).map(row => row.key);
}

export type ArrangedRows = {
  readonly shown: readonly SidebarRow[];
  /** Under More, A to Z. */
  readonly hidden: readonly SidebarRow[];
  /** The keys the list would show in a window tall enough. */
  readonly listed: readonly string[];
};

/** Until the person moves one of these rows, the most used that fit, A to Z.
 *  From then on their own order, with rows it doesn't know yet at the end. */
export function arrangeRows(rows: readonly SidebarRow[], order: SidebarOrder, ranking: readonly string[], capacity: number): ArrangedRows {
  const byKey = new Map(rows.map(row => [row.key, row]));
  const away = new Set(order.more);
  const known = new Set([...(order.shown ?? []), ...order.more]);
  let listed: string[];
  if (rows.some(row => known.has(row.key))) {
    listed = [...(order.shown ?? []).filter(key => byKey.has(key) && !away.has(key)), ...rows.filter(row => !known.has(row.key)).map(row => row.key)];
  } else {
    // A row made while the app is open has no rank yet: it shows at once.
    const ranked = new Set(ranking);
    const first = new Set([...rows.filter(row => !ranked.has(row.key)).map(row => row.key), ...ranking.filter(key => byKey.has(key))].slice(0, capacity));
    listed = rows.filter(row => first.has(row.key)).map(row => row.key);
  }
  const shown = listed.slice(0, capacity).map(key => byKey.get(key)!);
  const visible = new Set(shown.map(row => row.key));
  return { shown, hidden: rows.filter(row => !visible.has(row.key)), listed };
}

/** Where a moved row goes: beside another row, or under More. */
export type RowTarget = { readonly key: string; readonly side: "before" | "after" } | "more";

function placed(keys: readonly string[], key: string, target: { readonly key: string; readonly side: "before" | "after" } | null): string[] {
  const rest = keys.filter(other => other !== key);
  const at = target ? rest.indexOf(target.key) : -1;
  rest.splice(at < 0 ? rest.length : at + Number(target!.side === "after"), 0, key);
  return rest;
}

/** The order after the person moved the row `key`. */
export function moveRow(order: SidebarOrder, arranged: ArrangedRows, capacity: number, key: string, target: RowTarget): SidebarOrder {
  const listed = new Set(arranged.listed);
  // Rows this side does not show (another team's, say) keep what was saved for them.
  const shown = [...(order.shown ?? []), ...arranged.listed.filter(other => !order.shown?.includes(other))];
  const more = [...order.more, ...arranged.hidden.map(row => row.key).filter(other => !listed.has(other) && !order.more.includes(other))];
  if (target === "more") return { ...order, shown: shown.filter(other => other !== key), more: placed(more, key, null) };
  const last = arranged.shown[arranged.shown.length - 1]?.key;
  // Pulled out of More to the end of a full list: the last row makes room, not this one.
  const full = arranged.shown.length >= capacity && arranged.hidden.some(row => row.key === key);
  const to = full && target.side === "after" && target.key === last ? { key: last, side: "before" as const } : target;
  return { ...order, shown: placed(shown, key, to), more: more.filter(other => other !== key) };
}

/** The folders inside one folder, in the person's order, new ones at the end. */
export function arrangeInside<T extends { readonly name: string }>(order: SidebarOrder, parent: string, folders: readonly T[]): T[] {
  const place = new Map((order.inside[parent] ?? []).map((name, index) => [name, index]));
  const at = (folder: T) => place.get(folder.name) ?? place.size;
  return [...folders].sort((left, right) => at(left) - at(right));
}

export function moveInside(order: SidebarOrder, parent: string, names: readonly string[], name: string, target: { readonly key: string; readonly side: "before" | "after" }): SidebarOrder {
  // Folders this side does not show keep the place saved for them.
  const saved = order.inside[parent] ?? [];
  return { ...order, inside: { ...order.inside, [parent]: placed([...saved, ...names.filter(other => !saved.includes(other))], name, target) } };
}

/** The saved order after the folder `from` was renamed to `to`, as the daemon keeps it. */
export function followFolderInOrder(order: SidebarOrder, from: string, to: string): SidebarOrder {
  const follow = (path: string) => path === from ? to : path.startsWith(`${from}/`) ? to + path.slice(from.length) : path;
  const keys = (list: readonly string[]) => list.map(key => key.startsWith("folder:") ? `folder:${follow(key.slice(7))}` : key);
  const [parent, name, named] = [from.split("/").slice(0, -1).join("/"), from.split("/").pop()!, to.split("/").pop()!];
  return {
    shown: order.shown && keys(order.shown),
    more: keys(order.more),
    inside: Object.fromEntries(Object.entries(order.inside).map(([path, names]) => [follow(path), path === parent ? names.map(other => other === name ? named : other) : names])),
  };
}
