// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { i18n } from "../../../i18n";
import type { PageChangelogEntry, PageHistoryItem, SharedStatus } from "../../../lib/tauri";
import { latestPageChange } from "./latestPageChange";

const t = i18n.t.bind(i18n);
const edit = (version: number, over: Partial<PageHistoryItem> = {}): PageHistoryItem => ({
  kind: "ai_edit", at: 1000 + version * 10, version, edited_by: "agent_refresh", agent: "claude-code", changed_sentences: 2, ...over,
});
const own = (version: number, over: Partial<PageHistoryItem> = {}) => edit(version, { kind: "person_edit", edited_by: "manual_edit", agent: null, ...over });
const revisions = (history: PageHistoryItem[], entries: PageChangelogEntry[] = [], current_version = 9) => (
  { page_id: "p", current_version, user_edited: false, entries, history }
);

describe("latestPageChange", () => {
  it("is nothing on a page whose only text change is its first version, a migration seed's included", () => {
    const page = (history: PageHistoryItem[]) => ({ page_id: "p", current_version: 1, user_edited: false, entries: [], history });
    expect(latestPageChange(page([edit(1, { edited_by: "create", agent: null })]), t)).toBeNull();
    expect(latestPageChange(page([edit(1)]), t)).toBeNull();
    // A history seed is a first version whatever its number, even with a changelog entry naming a writer.
    const seeded = { page_id: "p", current_version: 4, user_edited: false, history: [edit(4, { edited_by: "migration_87", agent: null })],
      entries: [{ version: 4, edited_by: "agent_refresh", agent: "codex" }] as unknown as PageChangelogEntry[] };
    expect(latestPageChange(seeded, t)).toBeNull();
    expect(latestPageChange(page([edit(2), edit(1, { edited_by: "create", agent: null })]), t)).toMatchObject({ item: { version: 2 }, name: "Claude Code" });
    // A page older than its history: a lone later version is a change.
    expect(latestPageChange({ ...page([edit(6)]), current_version: 6 }, t)).toMatchObject({ item: { version: 6 }, name: "Claude Code" });
  });

  it("is the latest version that changed the text, and nothing once your own edit is the latest", () => {
    expect(latestPageChange(revisions([edit(3), own(2), edit(1)]), t)).toMatchObject({ item: { version: 3 }, name: "Claude Code" });
    expect(latestPageChange(revisions([own(3), edit(2)]), t)).toBeNull();
    expect(latestPageChange(undefined, t)).toBeNull();
  });

  it("passes over an edit of the page's file made outside Wenlan: it is not a look, so it hides no change before it", () => {
    const outside = own(3, { edited_by: "fs_edit" });
    const shares = [{ kind: "space", target: "Work", folder: "", member_id: "me", member_name: "Dee", members: [{ id: "me", name: "Dee" }] }] as unknown as SharedStatus[];
    expect(latestPageChange(revisions([outside, edit(2)]), t)).toMatchObject({ item: { version: 2 }, name: "Claude Code" });
    expect(latestPageChange(revisions([outside, own(2, { edited_by: "shared_person:ben" })]), t, shares)).toMatchObject({ item: { version: 2 }, name: "a teammate" });
    // Your own save in Wenlan before it still counts as a look.
    expect(latestPageChange(revisions([outside, own(2), edit(1)]), t)).toBeNull();
  });

  it("takes the latest change by version, not by time: two computers' clocks can disagree", () => {
    const before = edit(2, { at: 2000 });
    expect(latestPageChange(revisions([before, own(3, { at: 1000 })], [], 3), t)).toBeNull();
    expect(latestPageChange(revisions([before, edit(3, { at: 1000, agent: "codex" })], [], 3), t)).toMatchObject({ item: { version: 3 } });
  });

  it("counts only a writer known to write text: a rename, a link rewrite, a citation run, an unknown writer and a refresh that left the text as it was are skipped", () => {
    const skipped = [
      edit(7, { edited_by: "title_rename", agent: null }),
      edit(6, { edited_by: "link_rename", agent: null }),
      edit(5, { edited_by: "mystery_writer", agent: null }),
      edit(4, { edited_by: "citation_backfill", agent: null }),
      edit(3, { changed_sentences: 0 }),
    ];
    expect(latestPageChange(revisions([...skipped, edit(2)]), t)).toMatchObject({ item: { version: 2 } });
    // A skipped version is not a change by whoever wrote it, and does not hide that you were the last to change the text.
    expect(latestPageChange(revisions([...skipped, own(2), edit(1)]), t)).toBeNull();
    // A count that is not known is not a text change.
    for (const changed_sentences of [null, undefined]) expect(latestPageChange(revisions([edit(3, { changed_sentences })]), t), String(changed_sentences)).toBeNull();
  });

  it("names no teammate, and not you as one, before the member list is known", () => {
    const mine = edit(3, { kind: "person_edit", edited_by: "shared_person:me", agent: null });
    const shares = [{ kind: "space", target: "Work", folder: "", member_id: "me", member_name: "Dee", members: [{ id: "me", name: "Dee" }] }] as unknown as SharedStatus[];
    expect(latestPageChange(revisions([mine]), t, undefined)).toBeNull();
    expect(latestPageChange(revisions([edit(3, { edited_by: "shared_ai:ben", agent: null })]), t, undefined)).toBeNull();
    expect(latestPageChange(revisions([edit(3, { edited_by: "shared_ai:ben", agent: null })]), t, shares)).toMatchObject({ name: "a teammate's AI tool" });
    // A tool or Wenlan does not depend on the member list.
    expect(latestPageChange(revisions([edit(3)]), t, undefined)).toMatchObject({ name: "Claude Code" });
  });

  it("names nobody it cannot be sure of, and then shows nothing", () => {
    for (const over of [{ edited_by: "restore", agent: null }, { edited_by: "agent_refresh", agent: null }]) {
      expect(latestPageChange(revisions([edit(3, over)]), t), JSON.stringify(over)).toBeNull();
    }
  });

  it("never credits Wenlan or a tool for a row filed as a person's edit", () => {
    // An old `create` (Wenlan's own writer) filed as a person's edit: unclear, so no line.
    expect(latestPageChange(revisions([own(3, { edited_by: "create" })]), t)).toBeNull();
    expect(latestPageChange(revisions([own(3, { edited_by: "distill" }), edit(2)]), t)).toBeNull();
    expect(latestPageChange(revisions([edit(3, { edited_by: "distill", agent: null })]), t)).toMatchObject({ name: "Wenlan" });
  });

  it("waits while the history is behind the page", () => {
    expect(latestPageChange(revisions([edit(3)], [], 3), t, undefined, 3)).toMatchObject({ item: { version: 3 } });
    expect(latestPageChange(revisions([edit(2)], [], 2), t, undefined, 3)).toBeNull();
  });

  it("is the latest change up to the version on screen: one the history has beyond it is not on screen yet", () => {
    const codex = edit(2, { agent: "codex" });
    expect(latestPageChange(revisions([edit(3), codex, edit(1)], [], 3), t, undefined, 2)).toMatchObject({ item: { version: 2 }, name: "ChatGPT / Codex" });
    expect(latestPageChange(revisions([own(3), codex], [], 3), t, undefined, 2)).toMatchObject({ item: { version: 2 } });
    expect(latestPageChange(revisions([edit(3), codex], [], 3), t, undefined, 3)).toMatchObject({ item: { version: 3 }, name: "Claude Code" });
  });

  it("counts your saves listed as one row from the first version it covers, so a page showing one of them is not credited to the tool before them", () => {
    const history = [own(4, { first_version: 3 }), edit(2, { agent: "codex" })];
    expect(latestPageChange(revisions(history, [], 4), t, undefined, 3)).toBeNull();
    expect(latestPageChange(revisions(history, [], 4), t, undefined, 2)).toMatchObject({ item: { version: 2 }, name: "ChatGPT / Codex" });
  });

  it("ends at your own save even when it changed no sentence: an undo is still the latest change", () => {
    const undone = [own(4, { first_version: 3, changed_sentences: 0 }), edit(2, { agent: "codex" })];
    expect(latestPageChange(revisions(undone, [], 4), t, undefined, 3)).toBeNull();
    expect(latestPageChange(revisions(undone, [], 4), t, undefined, 2)).toMatchObject({ item: { version: 2 }, name: "ChatGPT / Codex" });
  });

  it("ends at a teammate's save too, even one that changed no sentence: their undo is credited, not the tool before it", () => {
    const shares = [{ kind: "space", target: "Work", folder: "", member_id: "me", member_name: "Dee",
      members: [{ id: "me", name: "Dee" }, { id: "ben", name: "Ben" }] }] as unknown as SharedStatus[];
    const teammate = (version: number, over: Partial<PageHistoryItem> = {}) => edit(version, { kind: "person_edit", edited_by: "shared_person:ben", agent: null, ...over });
    const history = [teammate(4, { changed_sentences: 0 }), teammate(3), edit(2, { agent: "codex" })];
    expect(latestPageChange(revisions(history, [], 4), t, shares, 4)).toMatchObject({ item: { version: 4 }, name: "a teammate" });
    expect(latestPageChange(revisions(history, [], 4), t, shares, 2)).toMatchObject({ item: { version: 2 }, name: "ChatGPT / Codex" });
    expect(latestPageChange(revisions(history, [], 4), t, undefined, 4)).toBeNull();
  });

  it("shows nothing for a history seed: it is the page's first recorded version, whoever its changelog entry names", () => {
    const seed = edit(1, { edited_by: "migration_87", agent: null });
    const entry = { version: 1, at: 1010, edited_by: "agent_refresh", agent: "codex" };
    expect(latestPageChange(revisions([seed], [entry]), t)).toBeNull();
    expect(latestPageChange(revisions([{ ...seed, version: 5 }], [{ ...entry, version: 5 }]), t)).toBeNull();
    expect(latestPageChange(revisions([seed], [{ ...entry, version: 2 }]), t)).toBeNull();
    expect(latestPageChange(revisions([seed], [{ ...entry, edited_by: "migration_78", agent: undefined }]), t)).toBeNull();
  });

  it("names a teammate's version as a teammate, by no name, in every spelling and language, and none of yours", () => {
    const shares = [{ kind: "space", target: "Work", folder: "", member_id: "me", member_name: "Dee",
      members: [{ id: "me", name: "Dee" }, { id: "ben", name: "Ben" }] }] as unknown as SharedStatus[];
    const named = (edited_by: string, lng = "en", kind: PageHistoryItem["kind"] = "person_edit") =>
      latestPageChange(revisions([edit(3, { kind, edited_by, agent: null })]), i18n.getFixedT(lng), shares)?.name;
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
