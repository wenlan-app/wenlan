// SPDX-License-Identifier: AGPL-3.0-only
import type { View } from "../components/memory/navigation/viewState";
import { PAGE_SECTIONS, type PageSection } from "../components/memory/pages/pageSections";
import type { SettingsSection } from "../components/memory/settings/SettingsSidebar";

// A Record, so a new Settings section that is not listed here fails the type check.
const SETTINGS_SECTION_SET: Record<SettingsSection, true> = {
  sources: true, agents: true, intelligence: true, diagnostics: true, general: true,
  appearance: true, sync: true, team: true, experiments: true,
};
const SETTINGS_SECTIONS = Object.keys(SETTINGS_SECTION_SET) as SettingsSection[];

/** The screen this browser tab shows, so a refresh opens it again instead of
 *  Docs ("refresh, taking me back to docs page, which is wrong", 2026-12-09).
 *  Kept per tab (sessionStorage): a new window still opens where UX-HOME-8 says. */
export const CURRENT_VIEW_STORAGE_KEY = "wenlan:current-view:v1";

type Store = Pick<Storage, "getItem" | "setItem" | "removeItem">;

function sessionStore(): Store | null {
  try {
    return globalThis.sessionStorage ?? null;
  } catch {
    return null;
  }
}

const isText = (value: unknown): value is string => typeof value === "string" && value.length > 0;

/** The part of a view worth reopening; null for screens a refresh should not land on
 *  (a half-written draft, a one-off review, home). */
export function storableView(view: View): View | null {
  switch (view.kind) {
    case "pages":
      return view.section ? { kind: "pages", section: view.section } : { kind: "pages" };
    case "page":
      return { kind: "page", pageId: view.pageId };
    case "skill-tile":
      return { kind: "skill-tile", name: view.name };
    case "rule-tile":
      return { kind: "rule-tile", key: view.key, title: view.title };
    case "space":
      return { kind: "space", spaceId: view.spaceId, spaceName: view.spaceName };
    case "settings":
      return view.section ? { kind: "settings", section: view.section } : { kind: "settings" };
    case "spaces":
    case "graph":
    case "activity":
    case "entities":
    case "sources":
    case "skills":
      return { kind: view.kind };
    default:
      return null;
  }
}

function parse(raw: unknown): View | null {
  if (typeof raw !== "object" || raw === null) return null;
  const value = raw as Record<string, unknown>;
  switch (value.kind) {
    case "pages":
      if (value.section === undefined) return { kind: "pages" };
      return (PAGE_SECTIONS as readonly unknown[]).includes(value.section) ? { kind: "pages", section: value.section as PageSection } : null;
    case "page":
      return isText(value.pageId) ? { kind: "page", pageId: value.pageId } : null;
    case "skill-tile":
      return isText(value.name) ? { kind: "skill-tile", name: value.name } : null;
    case "rule-tile":
      return isText(value.key) && isText(value.title) ? { kind: "rule-tile", key: value.key, title: value.title } : null;
    case "space":
      return isText(value.spaceName) && (value.spaceId === null || isText(value.spaceId))
        ? { kind: "space", spaceId: value.spaceId as string | null, spaceName: value.spaceName } : null;
    case "settings":
      return value.section === undefined ? { kind: "settings" }
        : (SETTINGS_SECTIONS as readonly unknown[]).includes(value.section) ? { kind: "settings", section: value.section as SettingsSection } : null;
    case "spaces":
    case "graph":
    case "activity":
    case "entities":
    case "sources":
    case "skills":
      return { kind: value.kind } as View;
    default:
      return null;
  }
}

export function rememberCurrentView(view: View, store: Store | null = sessionStore()): void {
  if (!store) return;
  const stored = storableView(view);
  try {
    if (stored) store.setItem(CURRENT_VIEW_STORAGE_KEY, JSON.stringify(stored));
    else store.removeItem(CURRENT_VIEW_STORAGE_KEY);
  } catch {
    // Without storage a refresh opens where a new start would.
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

/** Forgets the kept screen, e.g. when the person in this tab signs out. */
export function forgetCurrentView(store: Store | null = sessionStore()): void {
  try {
    store?.removeItem(CURRENT_VIEW_STORAGE_KEY);
  } catch {
    // Nothing kept.
  }
}
