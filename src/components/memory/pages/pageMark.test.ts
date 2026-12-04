// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import type { Page } from "../../../lib/tauri";
import { foldersWithFailedPages, pageFailed } from "./PageInventoryPanel";

const page = (id: string, overrides: Partial<Page> = {}): Page => ({ id, title: id, summary: null, content: "", entity_id: null, domain: null, source_memory_ids: [], version: 1, status: "active", created_at: "2026-07-16", last_modified: "2026-07-16T00:00:00Z", last_compiled: "2026-07-16T00:00:00Z", ...overrides });

describe("Docs folder tree amber dot (UX-FIND-4)", () => {
  it("marks a page whose update failed, but not one that only rests on other pages, nor a draft", () => {
    expect(pageFailed(page("a", { refresh_blocked_reason: "missing_source" }))).toBe(true);
    expect(pageFailed(page("b", { refresh_blocked_reason: "has_basis" }))).toBe(false);
    expect(pageFailed(page("c"))).toBe(false);
    expect(pageFailed(page("d", { status: "draft", refresh_blocked_reason: "missing_source" }))).toBe(false);
  });
  it("marks every folder above a failed page, and no other", () => {
    const folders = foldersWithFailedPages([
      page("a", { storage_path: "Work/Research/a.md", refresh_blocked_reason: "missing_source" }),
      page("b", { storage_path: "Reading/b.md" }),
      page("c", { storage_path: "loose.md", refresh_blocked_reason: "missing_source" }),
    ]);
    expect([...folders].sort()).toEqual(["Work", "Work/Research"]);
  });
});
