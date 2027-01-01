// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { CURRENT_VIEW_STORAGE_KEY, forgetCurrentView, readBack, readCurrentView, rememberBack, readOpenTabs, readParkedSides, readRightGroup, rememberCurrentView, pruneStalePages, pruneStaleRightGroup, rememberOpenTabs, rememberParkedSides, rememberRightGroup, RIGHT_GROUP_STORAGE_KEY } from "./currentView";
import { setExampleWikiActive } from "./exampleWiki/mode";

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

  it("UX-HOME-8: where Back goes is kept, the newest thirty, without a new page nobody saved", () => {
    const store = memoryStore();
    rememberBack([...Array.from({ length: 40 }, (_, at) => ({ kind: "page", pageId: `p${at}` }) as const), { kind: "page-draft", space: null }, { kind: "settings", section: "memories", byProject: { project: { named: "shop" }, topic: "not_filed_yet" } }], store);
    const back = readBack(store);
    expect(back[back.length - 1]).toEqual({ kind: "settings", section: "memories", byProject: { project: { named: "shop" }, topic: "not_filed_yet" } });
    expect(back).toHaveLength(30);
    expect(back.some((view) => view.kind === "page-draft")).toBe(false);
    forgetCurrentView(store);
    expect(readBack(store)).toEqual([]);
  });

  it("UX-HOME-8: signing out forgets the screen, so the next person does not open on it", () => {
    const store = memoryStore();
    rememberCurrentView({ kind: "rule-tile", key: "tool-codex", title: "Codex" }, store);
    rememberOpenTabs([{ view: { kind: "page", pageId: "p1" }, title: "One" }], store);
    rememberParkedSides("team:t1", new Map([["private", { view: { kind: "page", pageId: "p1" }, tabs: [{ view: { kind: "page", pageId: "p1" }, title: "One" }], tab: "home" }]]), store);
    forgetCurrentView(store);
    expect(readCurrentView(store)).toBeNull();
    expect(readOpenTabs(store)).toEqual([]);
    expect(readParkedSides(store)).toEqual({ shown: null, sides: new Map() });
  });

  it("UX-HOME-8: each side set aside comes back with its screen and tabs; an unsaved new page opens its first tab", () => {
    const store = memoryStore();
    rememberParkedSides("team:t1", new Map([
      ["private", { view: { kind: "page", pageId: "p2", mode: "edit" }, tabs: [{ view: { kind: "page", pageId: "p1" }, title: "One" }, { view: { kind: "page", pageId: "p2" }, title: "Two" }], tab: "pages" }],
      ["team:t2", { view: { kind: "page-draft", space: "Roadmap" }, tabs: [{ view: { kind: "page-draft", space: "Roadmap" }, title: "" }, { view: { kind: "page", pageId: "p3" }, title: "Three" }], tab: "activity" }],
    ]), store);
    expect(readParkedSides(store)).toEqual({ shown: "team:t1", sides: new Map([
      ["private", { view: { kind: "page", pageId: "p2" }, tabs: [{ view: { kind: "page", pageId: "p1" }, title: "One" }, { view: { kind: "page", pageId: "p2" }, title: "Two" }], tab: "pages" }],
      ["team:t2", { view: { kind: "page", pageId: "p3" }, tabs: [{ view: { kind: "page", pageId: "p3" }, title: "Three" }], tab: "activity" }],
    ]) });
    store.setItem("wenlan:parked-sides:v1", "not json");
    expect(readParkedSides(store)).toEqual({ shown: null, sides: new Map() });
  });

  it("UX-HOME-8: a full store keeps no tabs under the side they no longer belong to", () => {
    const store = memoryStore();
    rememberOpenTabs([{ view: { kind: "page", pageId: "p1" }, title: "One" }], store);
    rememberParkedSides("private", new Map(), store);
    const full = { ...store, setItem: (key: string, value: string) => { if (key === "wenlan:parked-sides:v1") throw new Error("full"); store.setItem(key, value); } };
    rememberOpenTabs([{ view: { kind: "page", pageId: "p2" }, title: "Two" }], full);
    rememberParkedSides("team:t1", new Map([["private", { view: { kind: "page", pageId: "p1" }, tabs: [], tab: "home" }]]), full);
    expect(readOpenTabs(store)).toEqual([]);
    expect(readParkedSides(store)).toEqual({ shown: null, sides: new Map() });
  });

  it("UX-HOME-8: the right-hand group's tabs come back in order, with the same one showing, on the side shown and on a side set aside", () => {
    const store = memoryStore();
    rememberRightGroup({
      tabs: [
        { view: { kind: "page", pageId: "p1", mode: "edit" }, title: "One" },
        { view: { kind: "page-draft", space: null, sessionKey: 2 }, title: "" },
        { view: { kind: "page", pageId: "p2" }, title: "Two", preview: true },
      ],
      view: { kind: "page", pageId: "p2" },
    }, store);
    expect(readRightGroup(store)).toEqual({
      tabs: [{ view: { kind: "page", pageId: "p1" }, title: "One" }, { view: { kind: "page", pageId: "p2" }, title: "Two", preview: true }],
      view: { kind: "page", pageId: "p2" },
    });
    rememberParkedSides("private", new Map([["team:t1", {
      view: { kind: "page", pageId: "p1" }, tabs: [{ view: { kind: "page", pageId: "p1" }, title: "One" }],
      right: { tabs: [{ view: { kind: "page", pageId: "p3" }, title: "Three" }, { view: { kind: "page", pageId: "p4" }, title: "Four" }], view: { kind: "page", pageId: "p3" } },
      tab: "home",
    }]]), store);
    expect(readParkedSides(store).sides.get("team:t1")?.right).toEqual({
      tabs: [{ view: { kind: "page", pageId: "p3" }, title: "Three" }, { view: { kind: "page", pageId: "p4" }, title: "Four" }],
      view: { kind: "page", pageId: "p3" },
    });
    forgetCurrentView(store);
    expect(readRightGroup(store)).toEqual({ tabs: [], view: null });
  });

  it("UX-HOME-8: a right-hand page the page list no longer holds is dropped; the tab that took its place shows", () => {
    const tabs = [
      { view: { kind: "page", pageId: "a" }, title: "A" },
      { view: { kind: "page", pageId: "gone" }, title: "Gone" },
      { view: { kind: "page", pageId: "b" }, title: "B" },
      { view: { kind: "page", pageId: "new" }, title: "New" },
    ] as const;
    const out = pruneStaleRightGroup(tabs, { kind: "page", pageId: "gone" }, new Set(["a", "gone", "b"]), new Set(["a", "b"]));
    expect(out.tabs.map((t) => t.view)).toEqual([{ kind: "page", pageId: "a" }, { kind: "page", pageId: "b" }, { kind: "page", pageId: "new" }]);
    expect(out.view).toEqual({ kind: "page", pageId: "b" });
    expect(pruneStaleRightGroup(tabs, { kind: "page", pageId: "a" }, new Set(["a", "gone", "b"]), new Set(["a", "b"])).view).toEqual({ kind: "page", pageId: "a" });
    expect(pruneStaleRightGroup([tabs[1]], { kind: "page", pageId: "gone" }, new Set(["gone"]), new Set())).toEqual({ tabs: [], view: null });
  });

  it("UX-HOME-8: with the example wiki open nothing of the right-hand group is kept, and the person's own stays", () => {
    const store = memoryStore();
    const own = { tabs: [{ view: { kind: "page" as const, pageId: "p1" }, title: "One" }], view: { kind: "page" as const, pageId: "p1" } };
    rememberRightGroup(own, store);
    const fresh = memoryStore();
    setExampleWikiActive(true);
    try {
      rememberRightGroup({ tabs: [{ view: { kind: "page", pageId: "example" }, title: "Example" }], view: { kind: "page", pageId: "example" } }, store);
      rememberRightGroup({ tabs: [{ view: { kind: "page", pageId: "example" }, title: "Example" }], view: { kind: "page", pageId: "example" } }, fresh);
    } finally {
      setExampleWikiActive(false);
    }
    expect(readRightGroup(store)).toEqual(own);
    expect(fresh.getItem(RIGHT_GROUP_STORAGE_KEY)).toBeNull();
  });
});
