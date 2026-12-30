// SPDX-License-Identifier: AGPL-3.0-only
import type { View } from "../navigation/viewState";
export type NoteView = Extract<View, { kind: "page" | "page-draft" }>;
/** A skill, a Rules tile or About you opened as a tab: not a page, so it has no editor, no save and no second group. */
export type TileView = Extract<View, { kind: "skill-tile" | "rule-tile" | "about-you" }>;
/** What a tab can hold: a page or draft, or a skill or Rules tile. */
export type TabView = NoteView | TileView;
/** `preview`: opened by a single click; the next such click replaces it until it is edited, double-clicked or kept some other way. */
export type NoteTab<V extends TabView = TabView> = { readonly key: string; readonly view: V; readonly title: string; readonly preview?: boolean };
/** A tab of a page or draft: the only kind the second group can hold. */
export type PageTab = NoteTab<NoteView>;
export function isTileView(view: View): view is TileView { return view.kind === "skill-tile" || view.kind === "rule-tile" || view.kind === "about-you"; }
/** Any view a tab can show. */
export function isTabView(view: View): view is TabView { return isNoteView(view) || isTileView(view); }
export function tileTabKey(view: TileView): string { return view.kind === "about-you" ? "about-you" : view.kind === "skill-tile" ? `skill:${view.name}` : `rule:${view.key}`; }
export function tileTitle(view: TileView): string { return view.kind === "skill-tile" ? view.name : view.title; }
export function isNoteView(view: View): view is NoteView { return view.kind === "page" || view.kind === "page-draft"; }
export function noteId(view: TabView): string | undefined { return view.kind === "page" ? view.pageId : view.kind === "page-draft" ? view.draftId : undefined; }
export function matchesNote(tab: NoteTab, view: TabView): boolean {
  if (isTileView(view)) return isTileView(tab.view) && tileTabKey(tab.view) === tileTabKey(view);
  if (isTileView(tab.view)) return false;
  const id = noteId(view);
  if (id && noteId(tab.view) === id) return true;
  return tab.view.kind === "page-draft" && view.kind === "page-draft"
    && tab.view.sessionKey === view.sessionKey && (view.sessionKey != null || (!id && !noteId(tab.view)));
}
export function upsertNoteTab(tabs: readonly NoteTab[], view: TabView): NoteTab[] {
  const existing = tabs.find(tab => matchesNote(tab, view));
  if (existing) return tabs.map(tab => tab === existing ? { ...tab, view } : tab);
  if (isTileView(view)) return [...tabs, { key: tileTabKey(view), view, title: tileTitle(view) }];
  return [...tabs, { key: noteId(view) ? `note:${noteId(view)}` : `draft:${view.kind === "page-draft" ? view.sessionKey ?? "initial" : "initial"}`, view, title: "" }];
}
/** Open a page as a preview tab: it takes the place of the current preview tab, if there is one; an open tab stays as it is. */
export function openPreviewNoteTab(tabs: readonly NoteTab[], view: NoteView, title = ""): NoteTab[] {
  if (view.kind !== "page" || tabs.some(tab => matchesNote(tab, view))) return upsertNoteTab(tabs, view);
  const fresh: NoteTab = { key: `note:${view.pageId}`, view, title, preview: true };
  const index = tabs.findIndex(tab => tab.preview);
  return index < 0 ? [...tabs, fresh] : tabs.map((tab, at) => at === index ? fresh : tab);
}
/** The tab stops being a preview: it stays until closed. */
export function keepNoteTab(tabs: readonly NoteTab[], key: string): NoteTab[] {
  return tabs.some(tab => tab.key === key && tab.preview) ? tabs.map(tab => tab.key === key ? { ...tab, preview: false } : tab) : [...tabs];
}
// Publish promotes the current draft in place, including before its first
// saved identity has reached Main. An existing canonical tab is deduplicated.
export function promoteNoteTab(tabs: readonly NoteTab[], source: NoteView, next: NoteView): NoteTab[] {
  const previous = tabs.find(tab => matchesNote(tab, source));
  if (!previous) return upsertNoteTab(tabs, next);
  return tabs.filter(tab => tab === previous || !matchesNote(tab, next))
    .map(tab => tab === previous ? { ...tab, view: next } : tab);
}

/** A drop inserts before a stable tab identity, never a stale numeric index. */
export function reorderNoteTab<T extends NoteTab>(tabs: readonly T[], key: string, beforeKey: string | null): T[] {
  const moving = tabs.find(tab => tab.key === key);
  if (!moving || beforeKey === key || (beforeKey !== null && !tabs.some(tab => tab.key === beforeKey))) return [...tabs];
  const remaining = tabs.filter(tab => tab.key !== key);
  const index = beforeKey === null ? remaining.length : remaining.findIndex(tab => tab.key === beforeKey);
  return [...remaining.slice(0, index), moving, ...remaining.slice(index)];
}

export function noteReadingKey(view: NoteView): string {
  return view.kind === "page" ? `page:${view.pageId}` : `page-draft:${view.sessionKey ?? view.draftId ?? "new"}`;
}

const readingSessions = new WeakMap<object, Map<string, number>>();
/** Share scroll state within one workspace, never across windows or users. */
export function noteReadingPositionsFor(owner: object): Map<string, number> {
  let positions = readingSessions.get(owner);
  if (!positions) { positions = new Map(); readingSessions.set(owner, positions); }
  return positions;
}
