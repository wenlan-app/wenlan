// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import type { KnowledgeFolder, Space } from "../../../lib/tauri";
import { arrangeInside, arrangeRows, followFolderInOrder, moveInside, moveRow, NO_SIDEBAR_ORDER, rankRows, sidebarRows } from "./sidebarRows";

const space = (name: string, starred = false) => ({ id: name, name, starred } as Space);
const folder = (path: string, extra: Partial<KnowledgeFolder> = {}): KnowledgeFolder => ({ path, parent_path: "", name: path, ...extra });
const names = (rows: readonly { name: string }[]) => rows.map(row => row.name).join(" ");
const rows = sidebarRows([space("work"), space("Home", true)], [folder("work", { kept_by: "space", kept_name: "work" }), folder("Notes"), folder("Archive")], () => false);
const ranking = rankRows(rows, row => row.name === "Notes" ? 2 : 0, row => row.name === "work" ? 9 : 0);

describe("the sidebar's one list", () => {
  it("shows a Space and its own folder as one row, A to Z", () => {
    expect(names(rows)).toBe("Archive Home Notes work");
    expect(rows.find(row => row.name === "work")?.folder?.path).toBe("work");
  });

  it("shows the most used that fit, A to Z, and the rest under More", () => {
    const { shown, hidden } = arrangeRows(rows, NO_SIDEBAR_ORDER, ranking, 2);
    expect([names(shown), names(hidden)]).toEqual(["Home Notes", "Archive work"]);
  });

  it("keeps the person's order from the first move, new rows at the end", () => {
    const start = arrangeRows(rows, NO_SIDEBAR_ORDER, ranking, 3);
    const order = moveRow(NO_SIDEBAR_ORDER, start, 3, "folder:Notes", { key: "space:Home", side: "before" });
    expect(order.shown).toEqual(["folder:Notes", "space:Home", "space:work"]);
    expect(order.more).toEqual(["folder:Archive"]);
    const later = sidebarRows([space("work"), space("Home", true)], [folder("Alpha"), ...rows.flatMap(row => row.folder ?? [])], () => false);
    expect(names(arrangeRows(later, order, ranking, 9).shown)).toBe("Notes Home work Alpha");
    // Too short a window: the bottom rows wait under More.
    expect(names(arrangeRows(later, order, ranking, 2).hidden)).toBe("Alpha Archive work");
  });

  it("puts a row under More, and pulls one out where the last row makes room", () => {
    const start = arrangeRows(rows, NO_SIDEBAR_ORDER, ranking, 3);
    const away = moveRow(NO_SIDEBAR_ORDER, start, 3, "space:work", "more");
    expect([away.shown, away.more]).toEqual([["space:Home", "folder:Notes"], ["folder:Archive", "space:work"]]);
    const out = moveRow(NO_SIDEBAR_ORDER, start, 3, "folder:Archive", { key: "space:work", side: "after" });
    expect(names(arrangeRows(rows, out, ranking, 3).shown)).toBe("Home Notes Archive");
  });

  it("leaves another side's rows as they were saved", () => {
    const saved = { shown: ["space:team"], more: ["folder:Theirs"], inside: {} };
    const start = arrangeRows(rows, saved, ranking, 2);
    expect(names(start.shown)).toBe("Home Notes");
    const order = moveRow(saved, start, 2, "folder:Notes", { key: "space:Home", side: "before" });
    expect([order.shown, order.more]).toEqual([["space:team", "folder:Notes", "space:Home"], ["folder:Theirs", "folder:Archive", "space:work"]]);
  });

  it("orders the folders inside a folder, and follows a rename", () => {
    const order = moveInside(NO_SIDEBAR_ORDER, "Notes", ["a", "b", "c"], "c", { key: "a", side: "before" });
    expect(names(arrangeInside(order, "Notes", [{ name: "a" }, { name: "b" }, { name: "c" }, { name: "d" }]))).toBe("c a b d");
    const renamed = followFolderInOrder({ ...order, shown: ["folder:Notes", "folder:Notes 2"] }, "Notes", "Log");
    expect(renamed).toEqual({ shown: ["folder:Log", "folder:Notes 2"], more: [], inside: { Log: ["c", "a", "b"] } });
    expect(followFolderInOrder(renamed, "Log/a", "Log/z").inside).toEqual({ Log: ["c", "z", "b"] });
  });

  it("keeps the place of a folder another side holds while its siblings move", () => {
    const order = { ...NO_SIDEBAR_ORDER, inside: { Work: ["A", "Theirs", "B"] } };
    expect(moveInside(order, "Work", ["A", "B"], "B", { key: "A", side: "before" }).inside.Work).toEqual(["B", "A", "Theirs"]);
  });
});
