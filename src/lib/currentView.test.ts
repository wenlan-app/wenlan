// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { CURRENT_VIEW_STORAGE_KEY, forgetCurrentView, readCurrentView, readOpenTabs, rememberCurrentView, pruneStalePages, rememberOpenTabs } from "./currentView";

function memoryStore() {
  const data = new Map<string, string>();
  return {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => { data.set(key, value); },
    removeItem: (key: string) => { data.delete(key); },
  };
}

describe("UX-HOME-8: a refresh opens the screen and tabs the browser tab showed", () => {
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
    [{ kind: "pages", inventoryScope: "folder:Work" }],
    [{ kind: "pages", section: "skills", directoryTab: "connectors" }],
    [{ kind: "pages", section: "skills", directoryTab: "plugins" }],
    [{ kind: "page-draft", space: null, draftId: "d1", folderPath: "Work" }],
    [{ kind: "page-draft", space: "Research" }],
    [{ kind: "distill-review" }],
    [{ kind: "entity", entityId: "e1" }],
    [{ kind: "memory", sourceId: "m1" }],
    [{ kind: "thing", thingId: "t1" }],
    [{ kind: "team-page", teamId: "team", pageId: "p1" }],
    [{ kind: "activity" }],
    [{ kind: "home" }],
  ] as const)("UX-HOME-8: %j comes back after a refresh", (view) => {
    const store = memoryStore();
    rememberCurrentView(view, store);
    expect(readCurrentView(store)).toEqual(view);
  });

  it("UX-HOME-8: a source keeps its identity and name, not its summary", () => {
    const store = memoryStore();
    const file = { source: "file", source_id: "f1", title: "Notes", chunk_count: 2, last_modified: 5, space: "Work", url: "https://x.test/a", summary: "long text", confirmed: true };
    rememberCurrentView({ kind: "source-document", file }, store);
    const { summary: _s, confirmed: _c, ...kept } = file;
    expect(readCurrentView(store)).toEqual({ kind: "source-document", file: kept });
    store.setItem(CURRENT_VIEW_STORAGE_KEY, JSON.stringify({ kind: "source-document", file }));
    expect(readCurrentView(store)).toEqual({ kind: "source-document", file: kept });
  });

  it("UX-HOME-8: restored page tabs the page list no longer holds are dropped; the screen falls back to Docs", () => {
    const tabs = [{ view: { kind: "page", pageId: "a" } }, { view: { kind: "page", pageId: "gone" } }, { view: { kind: "skill-tile", name: "s" } }, { view: { kind: "page", pageId: "new" } }] as const;
    const out = pruneStalePages(tabs, { kind: "page", pageId: "gone" }, new Set(["a", "gone"]), new Set(["a"]));
    expect(out.tabs.map((t) => t.view)).toEqual([{ kind: "page", pageId: "a" }, { kind: "skill-tile", name: "s" }, { kind: "page", pageId: "new" }]);
    expect(out.view).toEqual({ kind: "pages" });
    const kept = pruneStalePages(tabs, { kind: "page", pageId: "a" }, new Set(["a", "gone"]), new Set(["a"]));
    expect(kept.view).toEqual({ kind: "page", pageId: "a" });
  });

  it("UX-HOME-8: passing state (edit mode, a replay, a create form) is not kept", () => {
    const store = memoryStore();
    rememberCurrentView({ kind: "page", pageId: "p1", mode: "edit", inventoryScope: "all" }, store);
    expect(readCurrentView(store)).toEqual({ kind: "page", pageId: "p1" });
    rememberCurrentView({ kind: "graph", replay: 3 }, store);
    expect(readCurrentView(store)).toEqual({ kind: "graph" });
    rememberCurrentView({ kind: "spaces", create: true }, store);
    expect(readCurrentView(store)).toEqual({ kind: "spaces" });
  });

  it("UX-HOME-8: a new page keeps the saved identity it got after it opened", () => {
    const store = memoryStore();
    rememberCurrentView({ kind: "page-draft", space: null, sessionKey: 4 }, store, "d9");
    expect(readCurrentView(store)).toEqual({ kind: "page-draft", space: null, draftId: "d9" });
  });

  it("UX-HOME-8: the open tabs come back in order, with their names; an unsaved new page has none to keep", () => {
    const store = memoryStore();
    rememberOpenTabs([
      { view: { kind: "page", pageId: "p1", mode: "edit" }, title: "One" },
      { view: { kind: "page-draft", space: null, sessionKey: 2 }, title: "" },
      { view: { kind: "skill-tile", name: "forget" }, title: "forget", preview: false },
      { view: { kind: "page", pageId: "p2" }, title: "Two", preview: true },
    ], store);
    expect(readOpenTabs(store)).toEqual([
      { view: { kind: "page", pageId: "p1" }, title: "One" },
      { view: { kind: "skill-tile", name: "forget" }, title: "forget" },
      { view: { kind: "page", pageId: "p2" }, title: "Two", preview: true },
    ]);
  });

  it("UX-HOME-8: a broken or unknown entry reads as nothing", () => {
    const store = memoryStore();
    for (const raw of ["not json", JSON.stringify({ kind: "pages", section: "nope" }), JSON.stringify({ kind: "page" }), JSON.stringify({ kind: "settings", section: "x" }), JSON.stringify({ kind: "entity" }), JSON.stringify({ kind: "nope" })]) {
      store.setItem(CURRENT_VIEW_STORAGE_KEY, raw);
      expect(readCurrentView(store)).toBeNull();
    }
  });

  it("UX-HOME-8: signing out forgets the screen, so the next person does not open on it", () => {
    const store = memoryStore();
    rememberCurrentView({ kind: "rule-tile", key: "tool-codex", title: "Codex" }, store);
    rememberOpenTabs([{ view: { kind: "page", pageId: "p1" }, title: "One" }], store);
    forgetCurrentView(store);
    expect(readCurrentView(store)).toBeNull();
    expect(readOpenTabs(store)).toEqual([]);
  });
});
