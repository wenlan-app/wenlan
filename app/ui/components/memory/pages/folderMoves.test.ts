// SPDX-License-Identifier: AGPL-3.0-only
import { expect, it } from "vitest";
import { followFolderInView } from "./folderMoves";

it("keeps an open folder list and a new page on a renamed or deleted folder", () => {
  const rename = { from: "Work", to: "Job" };
  const list = { kind: "pages", inventoryScope: "folder:Work/Plans" as const };
  expect(followFolderInView(list, rename)).toEqual({ kind: "pages", inventoryScope: "folder:Job/Plans" });
  expect(followFolderInView(list, { from: "Work", to: null })).toEqual({ kind: "pages", inventoryScope: "all" });
  expect(followFolderInView({ kind: "page-draft", folderPath: "Work" }, rename)).toEqual({ kind: "page-draft", folderPath: "Job" });
  const other = { kind: "pages", inventoryScope: "folder:Workshop" as const };
  expect(followFolderInView(other, rename)).toBe(other);
});
