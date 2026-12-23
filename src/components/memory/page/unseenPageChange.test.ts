// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { i18n } from "../../../i18n";
import type { PageChangelogEntry, PageHistoryItem, SharedStatus } from "../../../lib/tauri";
import { unseenPageChange } from "./unseenPageChange";

const t = i18n.t.bind(i18n);
const edit = (version: number, over: Partial<PageHistoryItem> = {}): PageHistoryItem => ({
  kind: "ai_edit", at: 1000 + version * 10, version, edited_by: "agent_refresh", agent: "claude-code", changed_sentences: 2, ...over,
});
const revisions = (history: PageHistoryItem[], entries: PageChangelogEntry[] = []) => (
  { page_id: "p", current_version: 9, user_edited: false, entries, history }
);

describe("unseenPageChange", () => {
  it("is not raised by a citation run at the version it annotated, and still names that version's writer", () => {
    const run = edit(3, { at: 2000, edited_by: "citation_backfill", agent: null });
    expect(unseenPageChange(2, revisions([run, edit(3)]), t, undefined, 3)).toMatchObject({ item: { edited_by: "agent_refresh" }, name: "Claude Code" });
    // Over the person's own save it must not hide that the person saved.
    expect(unseenPageChange(2, revisions([run, edit(3, { kind: "person_edit", edited_by: "manual_edit", agent: null })]), t, undefined, 3)).toBeNull();
    // Alone at its version, a citation run is no change at all.
    expect(unseenPageChange(2, revisions([run]), t, undefined, 3)).toBeNull();
  });

  it("is not raised by a refresh that left the page text as it was, but is by one that changed it", () => {
    const same = revisions([edit(3, { changed_sentences: 0 }), edit(2)]);
    expect(unseenPageChange(1, same, t, undefined, 3)).toMatchObject({ item: { version: 2 } });
    expect(unseenPageChange(2, same, t, undefined, 3)).toBeNull();
    expect(unseenPageChange(2, revisions([edit(3, { changed_sentences: 1 })]), t, undefined, 3)).toMatchObject({ item: { version: 3 } });
    // Whoever wrote it: an AI tool, one nobody knows, or nobody.
    for (const agent of ["codex", "someone-new", null]) {
      expect(unseenPageChange(2, revisions([edit(3, { changed_sentences: 0, agent })]), t, undefined, 3), String(agent)).toBeNull();
    }
    // Not knowing how much changed is not nothing; nor is a rename, which no writer is named for.
    expect(unseenPageChange(2, revisions([edit(3, { changed_sentences: null })]), t, undefined, 3)).toMatchObject({ item: { version: 3 } });
    expect(unseenPageChange(2, revisions([edit(3, { changed_sentences: 0, edited_by: "title_rename", agent: null })]), t, undefined, 3))
      .toMatchObject({ item: { version: 3 }, name: null });
  });

  it("takes the writer of a history seed from its version's changelog entry, else names nobody", () => {
    const seed = edit(1, { edited_by: "migration_87", agent: null });
    const entry = { version: 1, at: 1010, edited_by: "agent_refresh", agent: "codex" };
    expect(unseenPageChange(0, revisions([seed], [entry]), t)).toMatchObject({ name: "ChatGPT / Codex" });
    expect(unseenPageChange(0, revisions([seed], [{ ...entry, version: 2 }]), t)).toMatchObject({ name: null });
    expect(unseenPageChange(0, revisions([seed], [{ ...entry, edited_by: "migration_78", agent: undefined }]), t)).toMatchObject({ name: null });
  });

  it("names a teammate's version as a teammate, by no name, in every spelling and language, and raises nothing for your own", () => {
    const shares = [{ kind: "space", target: "Work", folder: "", member_id: "me", member_name: "Dee",
      members: [{ id: "me", name: "Dee" }, { id: "ben", name: "Ben" }] }] as unknown as SharedStatus[];
    const named = (edited_by: string, lng = "en", kind: PageHistoryItem["kind"] = "person_edit") =>
      unseenPageChange(2, revisions([edit(3, { kind, edited_by, agent: null })]), i18n.getFixedT(lng), shares, 3)?.name;
    for (const actor of ["shared_person:ben", "shared-person:ben"]) {
      expect(named(actor), actor).toBe("a teammate");
      expect(named(actor, "zh-Hans"), actor).toBe("一位队友");
      expect(named(actor, "zh-Hant"), actor).toBe("一位隊友");
    }
    for (const actor of ["shared_ai:ben", "shared-ai:ben"]) {
      expect(named(actor, "en", "ai_edit"), actor).toBe("a teammate's AI tool");
      expect(named(actor, "zh-Hant", "ai_edit"), actor).toBe("一位隊友的 AI 工具");
    }
    expect(named("shared_person:me")).toBeUndefined();
  });
});
