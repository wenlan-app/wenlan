// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { CURRENT_VIEW_STORAGE_KEY, forgetCurrentView, readCurrentView, rememberCurrentView } from "./currentView";

function memoryStore() {
  const data = new Map<string, string>();
  return {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => { data.set(key, value); },
    removeItem: (key: string) => { data.delete(key); },
  };
}

describe("UX-HOME-8: a refresh opens the screen the tab showed", () => {
  it.each([
    [{ kind: "pages", section: "rules" }],
    [{ kind: "pages", section: "skills" }],
    [{ kind: "pages" }],
    [{ kind: "page", pageId: "p1" }],
    [{ kind: "skill-tile", name: "forget" }],
    [{ kind: "rule-tile", key: "tool-codex", title: "Codex" }],
    [{ kind: "space", spaceId: "s1", spaceName: "Wenlan" }],
    [{ kind: "settings", section: "agents" }],
    [{ kind: "graph" }],
  ] as const)("UX-HOME-8: %j comes back after a refresh", (view) => {
    const store = memoryStore();
    rememberCurrentView(view, store);
    expect(readCurrentView(store)).toEqual(view);
  });

  it("UX-HOME-8: a draft or home is not reopened, and clears what was kept", () => {
    const store = memoryStore();
    rememberCurrentView({ kind: "pages", section: "rules" }, store);
    rememberCurrentView({ kind: "page-draft", space: null }, store);
    expect(readCurrentView(store)).toBeNull();
    rememberCurrentView({ kind: "home" }, store);
    expect(readCurrentView(store)).toBeNull();
  });

  it("UX-HOME-8: a page's passing state (edit mode, folder scope) is not kept", () => {
    const store = memoryStore();
    rememberCurrentView({ kind: "page", pageId: "p1", mode: "edit", inventoryScope: "all" }, store);
    expect(readCurrentView(store)).toEqual({ kind: "page", pageId: "p1" });
  });

  it("UX-HOME-8: a broken or unknown entry reads as nothing", () => {
    const store = memoryStore();
    for (const raw of ["not json", JSON.stringify({ kind: "pages", section: "nope" }), JSON.stringify({ kind: "page" }), JSON.stringify({ kind: "settings", section: "x" }), JSON.stringify({ kind: "home" })]) {
      store.setItem(CURRENT_VIEW_STORAGE_KEY, raw);
      expect(readCurrentView(store)).toBeNull();
    }
  });

  it("UX-HOME-8: signing out forgets the screen, so the next person does not open on it", () => {
    const store = memoryStore();
    rememberCurrentView({ kind: "rule-tile", key: "tool-codex", title: "Codex" }, store);
    forgetCurrentView(store);
    expect(readCurrentView(store)).toBeNull();
  });
});
