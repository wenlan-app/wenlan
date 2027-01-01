// SPDX-License-Identifier: AGPL-3.0-only
import type { View } from "../components/memory/navigation/viewState";
import { PAGE_SECTIONS, type PageSection } from "../components/memory/pages/pageSections";
import type { SettingsSection } from "../components/memory/settings/SettingsSidebar";
import type { WikiInventoryScope } from "../components/memory/pages/pageInventory";
import type { NoteView, TabView } from "../components/memory/pages/noteTabState";
import { exampleWikiActive } from "./exampleWiki/mode";
import type { IndexedFileInfo, MemoryProject, MemoryTopic } from "./tauri";

// A Record, so a new Settings section that is not listed here fails the type check.
const SETTINGS_SECTION_SET: Record<SettingsSection, true> = {
  sources: true, memories: true, agents: true, intelligence: true, diagnostics: true, general: true,
  appearance: true, account: true, "about-you": true, team: true, experiments: true,
};
const SETTINGS_SECTIONS = Object.keys(SETTINGS_SECTION_SET) as SettingsSection[];

/** The screen this browser tab shows, and the tabs open in it, so a refresh
 *  opens exactly that again instead of Docs or the page read last ("refresh,
 *  taking me back to docs page, which is wrong", 2026-12-09). Kept per tab
 *  (sessionStorage): a new window still opens where UX-HOME-8 says. */
export const CURRENT_VIEW_STORAGE_KEY = "wenlan:current-view:v1";
export const OPEN_TABS_STORAGE_KEY = "wenlan:open-tabs:v1";
/** The right-hand group's tabs, and which of them is showing. */
export const RIGHT_GROUP_STORAGE_KEY = "wenlan:right-group:v1";
/** With the new sidebar each side keeps its own tabs: the sides set aside, and
 *  which side the open tabs belong to, so a refresh gives every side its own. */
export const PARKED_SIDES_STORAGE_KEY = "wenlan:parked-sides:v1";

/** Where Back goes from the screen shown. */
export const BACK_STORAGE_KEY = "wenlan:back:v1";
const BACK_KEPT = 30;

type Store = Pick<Storage, "getItem" | "setItem" | "removeItem">;

function sessionStore(): Store | null {
  try {
    return globalThis.sessionStorage ?? null;
  } catch {
    return null;
  }
}

const isText = (value: unknown): value is string => typeof value === "string" && value.length > 0;
const isOptionalText = (value: unknown): value is string | undefined => value === undefined || isText(value);
const isInventoryScope = (value: unknown): value is WikiInventoryScope => value === "all" || (typeof value === "string" && value.startsWith("folder:") && value.length > "folder:".length);

/** What reopens a screen; only passing state (edit mode, a replay, a create
 *  form, which page a list came from) is left out. Every screen is kept: one
 *  left out would make the next refresh count as a new window and open the
 *  page read last (UX-HOME-8) instead of the screen this tab showed.
 *  `draftId`: the saved identity of a new page whose view does not carry it yet. */
export function storableView(view: View, draftId?: string): View {
  switch (view.kind) {
    case "pages":
      return {
        kind: "pages",
        ...(view.section ? { section: view.section } : {}),
        ...(view.section === "skills" && view.directoryTab ? { directoryTab: view.directoryTab } : {}),
        ...(view.inventoryScope && view.inventoryScope !== "all" ? { inventoryScope: view.inventoryScope } : {}),
      };
    case "page":
      return { kind: "page", pageId: view.pageId };
    case "page-draft": {
      // A draft not saved yet reopens as the same new page in the same place.
      const id = view.draftId ?? draftId;
      return {
        kind: "page-draft",
        space: view.space ?? null,
        ...(id ? { draftId: id } : {}),
        ...(view.folderPath ? { folderPath: view.folderPath } : {}),
      };
    }
    case "skill-tile":
      return { kind: "skill-tile", name: view.name };
    case "rule-tile":
      return { kind: "rule-tile", key: view.key, title: view.title };
    case "about-you":
      return { kind: "about-you", title: view.title };
    case "space":
      return { kind: "space", spaceId: view.spaceId ?? null, spaceName: view.spaceName };
    case "settings":
      return { kind: "settings", ...(view.section ? { section: view.section } : {}), ...(view.byProject ? { byProject: view.byProject } : {}) };
    case "graph":
      return {
        kind: "graph",
        ...(view.focusPageId ? { focusPageId: view.focusPageId } : {}),
        ...(view.focusThingId ? { focusThingId: view.focusThingId } : {}),
        ...(view.focusSpace ? { focusSpace: view.focusSpace } : {}),
      };
    case "distill-review":
      return view.reviewItemId ? { kind: "distill-review", reviewItemId: view.reviewItemId } : { kind: "distill-review" };
    case "entity":
      return { kind: "entity", entityId: view.entityId };
    case "memory":
      return { kind: "memory", sourceId: view.sourceId };
    case "thing":
      return { kind: "thing", thingId: view.thingId };
    case "team-page":
      return { kind: "team-page", teamId: view.teamId, pageId: view.pageId };
    case "source-document":
      return { kind: "source-document", file: storableFile(view.file) };
    case "first-use":
      return {
        kind: "first-use",
        ...(view.showKnowledge ? { showKnowledge: true } : {}),
        ...(view.batchId ? { batchId: view.batchId } : {}),
      };
    case "import":
      return {
        kind: "import",
        ...(view.fromFirstUse ? { fromFirstUse: true } : {}),
        ...(view.fromHome ? { fromHome: true } : {}),
      };
    case "spaces":
    case "activity":
    case "entities":
    case "sources":
    case "skills":
    case "home":
    case "connect-agent":
      return { kind: view.kind };
  }
}

/** What reopens a source: the row's identity and name, without its summary.
 *  `space`, `section_ids`, `source_agent` and `url` stay because the reader
 *  scopes its reads by space, reads a note's stored sections by id, tells a
 *  Zotero item by its agent, and opens the original from the url. */
function storableFile(file: IndexedFileInfo): IndexedFileInfo {
  return {
    source: file.source, source_id: file.source_id, title: file.title, chunk_count: file.chunk_count, last_modified: file.last_modified,
    ...(file.space != null ? { space: file.space } : {}),
    ...(file.section_ids?.length ? { section_ids: file.section_ids } : {}),
    ...(file.source_agent != null ? { source_agent: file.source_agent } : {}),
    ...(file.url != null ? { url: file.url } : {}),
  };
}

function parseFile(raw: unknown): IndexedFileInfo | null {
  if (typeof raw !== "object" || raw === null) return null;
  const file = raw as IndexedFileInfo;
  return isText(file.source) && isText(file.source_id) && typeof file.title === "string"
    && typeof file.chunk_count === "number" && typeof file.last_modified === "number"
    ? storableFile(file) : null;
}

/** `{ named }`, or one of the daemon's own groups. One it no longer has opens the list of projects. */
const isGroup = (value: unknown): boolean => isText(value) || (typeof value === "object" && value !== null && isText((value as { named?: unknown }).named));

function parseByProject(raw: unknown): Pick<Extract<View, { kind: "settings" }>, "byProject"> {
  if (typeof raw !== "object" || raw === null) return {};
  const { project, topic } = raw as { project?: unknown; topic?: unknown };
  if (!isGroup(project)) return { byProject: {} };
  return { byProject: { project: project as MemoryProject, ...(isGroup(topic) ? { topic: topic as MemoryTopic } : {}) } };
}

function parse(raw: unknown): View | null {
  if (typeof raw !== "object" || raw === null) return null;
  const value = raw as Record<string, unknown>;
  switch (value.kind) {
    case "pages": {
      if (value.section !== undefined && !(PAGE_SECTIONS as readonly unknown[]).includes(value.section)) return null;
      if (value.inventoryScope !== undefined && !isInventoryScope(value.inventoryScope)) return null;
      return {
        kind: "pages",
        ...(value.section !== undefined ? { section: value.section as PageSection } : {}),
        ...(value.section === "skills" && (value.directoryTab === "plugins" || value.directoryTab === "connectors")
          ? { directoryTab: value.directoryTab } : {}),
        ...(value.inventoryScope !== undefined ? { inventoryScope: value.inventoryScope as WikiInventoryScope } : {}),
      };
    }
    case "page":
      return isText(value.pageId) ? { kind: "page", pageId: value.pageId } : null;
    case "page-draft":
      return (value.space === null || isText(value.space)) && isOptionalText(value.draftId) && isOptionalText(value.folderPath)
        ? {
          kind: "page-draft",
          space: value.space as string | null,
          ...(value.draftId !== undefined ? { draftId: value.draftId as string } : {}),
          ...(value.folderPath !== undefined ? { folderPath: value.folderPath as string } : {}),
        }
        : null;
    case "skill-tile":
      return isText(value.name) ? { kind: "skill-tile", name: value.name } : null;
    case "rule-tile":
      // A tile's title may still be empty while its rule loads; the tab names itself once it has.
      return isText(value.key) && typeof value.title === "string" ? { kind: "rule-tile", key: value.key, title: value.title } : null;
    case "about-you":
      return typeof value.title === "string" ? { kind: "about-you", title: value.title } : null;
    case "space":
      return isText(value.spaceName) && (value.spaceId === null || isText(value.spaceId))
        ? { kind: "space", spaceId: value.spaceId as string | null, spaceName: value.spaceName } : null;
    case "settings":
      return value.section === undefined ? { kind: "settings" }
        : (SETTINGS_SECTIONS as readonly unknown[]).includes(value.section)
          ? { kind: "settings", section: value.section as SettingsSection, ...(value.section === "memories" ? parseByProject(value.byProject) : {}) } : null;
    case "graph":
      return isOptionalText(value.focusPageId) && isOptionalText(value.focusThingId) && isOptionalText(value.focusSpace)
        ? {
          kind: "graph",
          ...(value.focusPageId !== undefined ? { focusPageId: value.focusPageId as string } : {}),
          ...(value.focusThingId !== undefined ? { focusThingId: value.focusThingId as string } : {}),
          ...(value.focusSpace !== undefined ? { focusSpace: value.focusSpace as string } : {}),
        }
        : null;
    case "distill-review":
      return value.reviewItemId === undefined ? { kind: "distill-review" }
        : isText(value.reviewItemId) ? { kind: "distill-review", reviewItemId: value.reviewItemId } : null;
    case "entity":
      return isText(value.entityId) ? { kind: "entity", entityId: value.entityId } : null;
    case "memory":
      return isText(value.sourceId) ? { kind: "memory", sourceId: value.sourceId } : null;
    case "thing":
      return isText(value.thingId) ? { kind: "thing", thingId: value.thingId } : null;
    case "team-page":
      return isText(value.teamId) && isText(value.pageId) ? { kind: "team-page", teamId: value.teamId, pageId: value.pageId } : null;
    case "source-document": {
      const file = parseFile(value.file);
      return file ? { kind: "source-document", file } : null;
    }
    case "first-use":
      return isOptionalText(value.batchId)
        ? {
          kind: "first-use",
          ...(value.showKnowledge === true ? { showKnowledge: true } : {}),
          ...(value.batchId !== undefined ? { batchId: value.batchId as string } : {}),
        }
        : null;
    case "import":
      return {
        kind: "import",
        ...(value.fromFirstUse === true ? { fromFirstUse: true } : {}),
        ...(value.fromHome === true ? { fromHome: true } : {}),
      };
    case "spaces":
    case "activity":
    case "entities":
    case "sources":
    case "skills":
    case "home":
    case "connect-agent":
      return { kind: value.kind } as View;
    default:
      return null;
  }
}

/** A tab as kept: what it shows, its name and whether it is still a preview. */
export type KeptTab = { readonly view: TabView; readonly title: string; readonly preview?: boolean };

function isTab(view: View | null): view is TabView {
  return view?.kind === "page" || view?.kind === "page-draft" || view?.kind === "skill-tile" || view?.kind === "rule-tile" || view?.kind === "about-you";
}

export function rememberCurrentView(view: View, store: Store | null = sessionStore(), draftId?: string): void {
  if (!store) return;
  try {
    store.setItem(CURRENT_VIEW_STORAGE_KEY, JSON.stringify(storableView(view, draftId)));
  } catch {
    // A full store keeps nothing rather than tabs under the wrong side.
    forgetCurrentView(store);
  }
}

/** The screen this tab showed before a refresh, or null. */
export function readCurrentView(store: Store | null = sessionStore()): View | null {
  if (!store) return null;
  try {
    const raw = store.getItem(CURRENT_VIEW_STORAGE_KEY);
    return raw ? parse(JSON.parse(raw)) : null;
  } catch {
    return null;
  }
}

/** Keeps the screens behind the one shown, so Back after a refresh still goes there. */
export function rememberBack(past: readonly View[], store: Store | null = sessionStore()): void {
  if (!store) return;
  // A new page not saved yet has nothing to reopen it by.
  const kept = past.map(view => storableView(view)).filter(view => view.kind !== "page-draft" || view.draftId);
  try {
    store.setItem(BACK_STORAGE_KEY, JSON.stringify(kept.slice(-BACK_KEPT)));
  } catch {
    forgetCurrentView(store);
  }
}

export function readBack(store: Store | null = sessionStore()): View[] {
  if (!store) return [];
  try {
    const list: unknown = JSON.parse(store.getItem(BACK_STORAGE_KEY) ?? "[]");
    return Array.isArray(list) ? list.flatMap(entry => parse(entry) ?? []) : [];
  } catch {
    return [];
  }
}

/** Keeps the tabs open in this browser tab, in order. A new page not saved yet
 *  has nothing to reopen it by, so only the one on screen comes back (as the
 *  screen itself). */
function keptTabs(tabs: readonly KeptTab[]): KeptTab[] {
  return tabs.flatMap((tab) => {
    const view = storableView(tab.view);
    if (!isTab(view) || (view.kind === "page-draft" && !view.draftId)) return [];
    return [{ view, title: tab.title, ...(tab.preview ? { preview: true } : {}) }];
  });
}

function parseTabs(list: unknown): KeptTab[] {
  if (!Array.isArray(list)) return [];
  return list.flatMap((entry: unknown) => {
    if (typeof entry !== "object" || entry === null) return [];
    const value = entry as Record<string, unknown>;
    const view = parse(value.view);
    if (!isTab(view) || typeof value.title !== "string") return [];
    return [{ view, title: value.title, ...(value.preview === true ? { preview: true } : {}) }];
  });
}

export function rememberOpenTabs(tabs: readonly KeptTab[], store: Store | null = sessionStore()): void {
  if (!store) return;
  const kept = keptTabs(tabs);
  try {
    store.setItem(OPEN_TABS_STORAGE_KEY, JSON.stringify(kept));
  } catch {
    // A full store keeps nothing rather than tabs under the wrong side.
    forgetCurrentView(store);
  }
}

/** The tabs this browser tab had open before a refresh; empty for a new window. */
export function readOpenTabs(store: Store | null = sessionStore()): KeptTab[] {
  if (!store) return [];
  try {
    const raw = store.getItem(OPEN_TABS_STORAGE_KEY);
    return parseTabs(raw ? JSON.parse(raw) : []);
  } catch {
    return [];
  }
}

/** The right-hand group as kept: page tabs only, and a group with tabs shows one. */
export type KeptRightTab = { readonly view: NoteView; readonly title: string; readonly preview?: boolean };
export type KeptRightGroup = { readonly tabs: KeptRightTab[]; readonly view: NoteView | null };

function isNote(view: View | null): view is NoteView {
  return view?.kind === "page" || view?.kind === "page-draft";
}

/** A kept note's identity; a new page not saved yet has none to reopen it by. */
function noteKey(view: NoteView): string | null {
  return view.kind === "page" ? `page:${view.pageId}` : view.draftId ? `draft:${view.draftId}` : null;
}

function sameNote(a: NoteView, b: NoteView): boolean {
  const key = noteKey(a);
  return key !== null && key === noteKey(b);
}

/** A new page not saved yet is left out, as in the main group; had it been
 * showing, the first kept tab shows instead. */
function storableRightGroup(group: KeptRightGroup): KeptRightGroup {
  const tabs = keptTabs(group.tabs).filter((tab): tab is KeptRightTab => isNote(tab.view));
  const showing = group.view ? storableView(group.view) : null;
  const view = isNote(showing) ? tabs.find((tab) => sameNote(tab.view, showing))?.view : undefined;
  return { tabs, view: view ?? tabs[0]?.view ?? null };
}

function parseRightGroup(raw: unknown): KeptRightGroup {
  if (typeof raw !== "object" || raw === null) return { tabs: [], view: null };
  const value = raw as Record<string, unknown>;
  const tabs = parseTabs(value.tabs).filter((tab): tab is KeptRightTab => isNote(tab.view));
  const showing = parse(value.view);
  const view = isNote(showing) ? tabs.find((tab) => sameNote(tab.view, showing))?.view : undefined;
  return { tabs, view: view ?? tabs[0]?.view ?? null };
}

/** Keeps the right-hand group. The example wiki keeps nothing, and what the
 * person's own library kept stays. */
export function rememberRightGroup(group: KeptRightGroup, store: Store | null = sessionStore()): void {
  if (!store || exampleWikiActive()) return;
  try {
    store.setItem(RIGHT_GROUP_STORAGE_KEY, JSON.stringify(storableRightGroup(group)));
  } catch {
    // A full store keeps nothing rather than tabs under the wrong side.
    forgetCurrentView(store);
  }
}

/** The right-hand group this browser tab had open before a refresh; empty for a new window. */
export function readRightGroup(store: Store | null = sessionStore()): KeptRightGroup {
  if (!store) return { tabs: [], view: null };
  try {
    const raw = store.getItem(RIGHT_GROUP_STORAGE_KEY);
    return parseRightGroup(raw ? JSON.parse(raw) : null);
  } catch {
    return { tabs: [], view: null };
  }
}

/** A side set aside in this browser tab: the screen it showed, its tabs, its
 * right-hand group, and where Back ends on it. History is not kept. */
export type KeptSide = { readonly view: View; readonly tabs: KeptTab[]; readonly right?: KeptRightGroup; readonly tab: "home" | "pages" | "activity" };
export type KeptSides = { readonly shown: string | null; readonly sides: ReadonlyMap<string, KeptSide> };
export const NO_KEPT_SIDES: KeptSides = { shown: null, sides: new Map() };

/** Keeps which side the open tabs belong to and every side set aside. */
export function rememberParkedSides(shown: string | null, sides: ReadonlyMap<string, KeptSide>, store: Store | null = sessionStore()): void {
  if (!store) return;
  const kept = Object.fromEntries([...sides].map(([key, side]) => {
    const right = side.right ? storableRightGroup(side.right) : undefined;
    return [key, { view: storableView(side.view), tabs: keptTabs(side.tabs), ...(right?.tabs.length ? { right } : {}), tab: side.tab }];
  }));
  try {
    store.setItem(PARKED_SIDES_STORAGE_KEY, JSON.stringify({ shown, sides: kept }));
  } catch {
    // A full store keeps nothing rather than tabs under the wrong side.
    forgetCurrentView(store);
  }
}

const isBackEnd = (value: unknown): value is KeptSide["tab"] => value === "home" || value === "pages" || value === "activity";

/** What `rememberParkedSides` kept, or nothing for a new window. A side whose
 *  screen was a new page not saved yet opens on its first tab instead. */
export function readParkedSides(store: Store | null = sessionStore()): KeptSides {
  const none = NO_KEPT_SIDES;
  if (!store) return none;
  try {
    const raw = store.getItem(PARKED_SIDES_STORAGE_KEY);
    const value: unknown = raw ? JSON.parse(raw) : null;
    if (typeof value !== "object" || value === null) return none;
    const { shown, sides } = value as Record<string, unknown>;
    const kept = new Map<string, KeptSide>();
    for (const [key, entry] of Object.entries(typeof sides === "object" && sides !== null ? sides : {})) {
      if (typeof entry !== "object" || entry === null) continue;
      const side = entry as Record<string, unknown>;
      const tabs = parseTabs(side.tabs);
      const view = parse(side.view);
      const screen: View = !view || (view.kind === "page-draft" && !view.draftId) ? tabs[0]?.view ?? { kind: "home" } : view;
      const right = parseRightGroup(side.right);
      kept.set(key, { view: screen, tabs, ...(right.tabs.length ? { right } : {}), tab: isBackEnd(side.tab) ? side.tab : "home" });
    }
    return { shown: isText(shown) ? shown : null, sides: kept };
  } catch {
    return none;
  }
}

/** Drops the restored page tabs whose page is not in the loaded page list; the
 *  screen falls back to the Docs list when it was one of them. Call it only
 *  with a list that loaded successfully. */
export function pruneStalePages<T extends { readonly view: View }>(
  tabs: readonly T[], view: View, restoredPageIds: ReadonlySet<string>, livePageIds: ReadonlySet<string>,
): { tabs: T[]; view: View } {
  const stale = (v: View) => v.kind === "page" && restoredPageIds.has(v.pageId) && !livePageIds.has(v.pageId);
  return { tabs: tabs.filter((tab) => !stale(tab.view)), view: stale(view) ? { kind: "pages" } : view };
}

/** The same for the right-hand group: the tab that took a gone page's place
 * shows, and a group with no tabs closes. */
export function pruneStaleRightGroup<T extends { readonly view: NoteView }>(
  tabs: readonly T[], view: NoteView | null, restoredPageIds: ReadonlySet<string>, livePageIds: ReadonlySet<string>,
): { tabs: T[]; view: NoteView | null } {
  const left = pruneStalePages(tabs, view ?? { kind: "pages" }, restoredPageIds, livePageIds);
  if (!view || left.view === view) return { tabs: left.tabs, view };
  const at = Math.max(tabs.findIndex((tab) => sameNote(tab.view, view)), 0);
  return { tabs: left.tabs, view: left.tabs[Math.min(at, left.tabs.length - 1)]?.view ?? null };
}

/** Forgets the sides set aside only: the old sidebar keeps none. */
export function forgetParkedSides(store: Store | null = sessionStore()): void {
  try {
    store?.removeItem(PARKED_SIDES_STORAGE_KEY);
  } catch {
    // Nothing kept.
  }
}

/** Forgets the kept screen and tabs, e.g. when the person in this tab signs out. */
export function forgetCurrentView(store: Store | null = sessionStore()): void {
  try {
    store?.removeItem(CURRENT_VIEW_STORAGE_KEY);
    store?.removeItem(BACK_STORAGE_KEY);
    store?.removeItem(OPEN_TABS_STORAGE_KEY);
    store?.removeItem(RIGHT_GROUP_STORAGE_KEY);
    store?.removeItem(PARKED_SIDES_STORAGE_KEY);
  } catch {
    // Nothing kept.
  }
}
