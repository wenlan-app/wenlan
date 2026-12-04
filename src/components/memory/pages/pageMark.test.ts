// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import type { Page } from "../../../lib/tauri";
import { folderMarks, pageMark } from "./PageInventoryPanel";

const now = Date.parse("2026-12-04T12:00:00Z");
const page = (id: string, overrides: Partial<Page> = {}): Page => ({ id, title: id, summary: null, content: "", entity_id: null, domain: null, source_memory_ids: [], version: 1, status: "active", created_at: "2026-07-16", last_modified: "2026-07-16T00:00:00Z", last_compiled: "2026-07-16T00:00:00Z", ...overrides });

describe("Docs folder tree marks (UX-FIND-4)", () => {
  it("marks a page changed in the past seven days, and an older one not at all", () => {
    expect(pageMark(page("a", { last_modified: "2026-12-01T00:00:00Z" }), now)).toBe("changed");
    expect(pageMark(page("b", { last_compiled: "2026-12-03T00:00:00Z" }), now)).toBe("changed");
    expect(pageMark(page("c", { last_modified: "2026-11-20T00:00:00Z" }), now)).toBeNull();
  });
  it("marks a page whose update failed, but not one that only rests on other pages", () => {
    expect(pageMark(page("a", { refresh_blocked_reason: "missing_source", last_modified: "2026-12-03T00:00:00Z" }), now)).toBe("failed");
    expect(pageMark(page("b", { refresh_blocked_reason: "has_basis" }), now)).toBeNull();
    expect(pageMark(page("c", { status: "draft", refresh_blocked_reason: "missing_source" }), now)).toBeNull();
  });
  it("gives a folder the strongest mark anywhere under it, failed first", () => {
    const marks = folderMarks([
      page("a", { storage_path: "Work/Research/a.md", last_modified: "2026-12-02T00:00:00Z" }),
      page("b", { storage_path: "Work/b.md", refresh_blocked_reason: "missing_source" }),
      page("c", { storage_path: "Reading/c.md" }),
      page("d", { storage_path: "Notes/Old/d.md", last_modified: "2026-12-03T00:00:00Z" }),
    ], now);
    expect(marks.get("Work")).toBe("failed");
    expect(marks.get("Work/Research")).toBe("changed");
    expect(marks.get("Notes")).toBe("changed");
    expect(marks.has("Reading")).toBe(false);
  });
});
