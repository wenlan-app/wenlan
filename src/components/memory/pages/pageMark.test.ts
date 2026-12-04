// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import type { Page } from "../../../lib/tauri";
import { pageMark, strongestMark } from "./PageInventoryPanel";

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
  it("gives a folder the strongest mark under it, failed first", () => {
    expect(strongestMark([page("a"), page("b", { last_modified: "2026-12-02T00:00:00Z" })], now)).toBe("changed");
    expect(strongestMark([page("b", { last_modified: "2026-12-02T00:00:00Z" }), page("c", { refresh_blocked_reason: "x" })], now)).toBe("failed");
    expect(strongestMark([page("a")], now)).toBeNull();
  });
});
