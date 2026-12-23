// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { TFunction } from "i18next";
import { i18n } from "../../../i18n";
import type { SharedStatus } from "../../../lib/tauri";
import { setExperiment } from "../../../lib/experiments";
import { historyItemLabel, historyItemQuote, historyRows } from "./historyItems";

const tFor = (lng: "en" | "zh-Hans" | "zh-Hant") => i18n.getFixedT(lng) as unknown as TFunction;

afterEach(() => setExperiment("new-sidebar", false));

describe("UX-WHO-2 a change the person asked for shows who made it and their words", () => {
  const item = {
    kind: "ai_edit" as const,
    at: 1_700_000_000,
    version: 5,
    edited_by: "person_asked",
    agent: "claude-code",
    person_asked: "Remove the sentence about January.",
  };

  it("labels it as made at the person's request, in every language", () => {
    expect(historyItemLabel(tFor("en"), item)).toBe("Claude Code changed it at your request");
    expect(historyItemLabel(tFor("zh-Hans"), item)).toBe("Claude Code 应你的要求修改");
    expect(historyItemLabel(tFor("zh-Hant"), item)).toBe("Claude Code 應你的要求修改");
  });

  it("quotes the person's words", () => {
    expect(tFor("en")("pageHistory.yourWords", { quote: item.person_asked })).toBe(
      "You asked: “Remove the sentence about January.”",
    );
    expect(tFor("zh-Hant")("pageHistory.yourWords", { quote: "刪掉一月那句" })).toBe("你說：「刪掉一月那句」");
  });

  it("keeps the quote when only the changelog is served", () => {
    const rows = historyRows(undefined, [
      { version: 5, at: 1, edited_by: "person_asked", agent: "claude-code", person_asked: "Remove it." },
    ]);
    expect(rows[0].kind).toBe("ai_edit");
    expect(rows[0].person_asked).toBe("Remove it.");
  });
});

describe("UX-HIST-1 putting an earlier version back is listed as restored version N", () => {
  it("names the version it restored", () => {
    const item = { kind: "ai_edit" as const, at: 1, version: 7, edited_by: "agent_refresh", restored_from: 3 };
    expect(historyItemLabel(tFor("en"), item)).toBe("Restored version 3");
    expect(historyItemLabel(tFor("zh-Hans"), item)).toBe("还原成第 3 版");
    expect(historyItemLabel(tFor("zh-Hant"), item)).toBe("還原成第 3 版");
  });
});

describe("an archive or a restore says who did it, or reads whole without a name", () => {
  const shares = [{
    kind: "space", target: "Product", folder: "", host: "https://team.example.com", read_only: false, hosted: true,
    members: [{ id: "amy", name: "Amy" }],
  }] as unknown as SharedStatus[];
  const row = (kind: "archived" | "restored", edited_by: string | null) =>
    ({ kind, at: 1_700_000_000, version: 3, edited_by });

  it("names a member, you, or an AI tool, with the new sidebar off as on main", () => {
    expect(historyItemLabel(tFor("en"), row("archived", "shared_person:amy"), shares)).toBe("Amy archived this page");
    expect(historyItemLabel(tFor("en"), row("restored", "manual_edit"), shares)).toBe("You restored this page");
    expect(historyItemLabel(tFor("zh-Hant"), row("archived", "manual_edit"), shares)).toBe("你封存了這個頁面");
    expect(historyItemLabel(tFor("zh-Hans"), row("restored", "shared_person:amy"), shares)).toBe("Amy恢复了这个页面");
    expect(historyItemLabel(tFor("en"), row("archived", "ai:claude-code"))).toBe("Claude Code archived this page");
  });

  it("says a teammate, you, or an AI tool with the new sidebar on", () => {
    setExperiment("new-sidebar", true);
    expect(historyItemLabel(tFor("en"), row("archived", "shared_person:amy"), shares)).toBe("a teammate archived this page");
    expect(historyItemLabel(tFor("en"), row("restored", "manual_edit"), shares)).toBe("You restored this page");
    expect(historyItemLabel(tFor("zh-Hant"), row("archived", "manual_edit"), shares)).toBe("你封存了這個頁面");
    expect(historyItemLabel(tFor("zh-Hans"), row("restored", "shared_person:amy"), shares)).toBe("一位队友恢复了这个页面");
    expect(historyItemLabel(tFor("en"), row("archived", "ai:claude-code"))).toBe("Claude Code archived this page");
  });

  it("an old row with nobody recorded is a full sentence with no blank", () => {
    expect(historyItemLabel(tFor("en"), row("archived", null))).toBe("This page was archived");
    expect(historyItemLabel(tFor("en"), row("restored", null))).toBe("This page was restored");
    expect(historyItemLabel(tFor("zh-Hant"), row("archived", null))).toBe("這個頁面已封存");
    expect(historyItemLabel(tFor("zh-Hant"), row("restored", null))).toBe("這個頁面已還原");
    expect(historyItemLabel(tFor("zh-Hans"), row("archived", null))).toBe("这个页面已归档");
  });
});

describe("UX-SKILL-14 a saved rule's history says where the ask came from", () => {
  const saved = { kind: "ai_edit" as const, at: 1_700_000_000, version: 2, edited_by: "rule_save", agent: "cursor", delta_summary: "+27 chars", person_asked: "save this as a rule: release on Tuesdays" };

  it("labels a save and a removal by the tool or the terminal, from the entry or the daemon's summary", () => {
    expect(historyItemLabel(tFor("en"), saved)).toBe("Rule saved from Cursor");
    expect(historyItemLabel(tFor("en"), { ...saved, delta_summary: "-27 chars" })).toBe("Rule removed in Cursor");
    // The changelog entry's number wins over the summary's text.
    expect(historyItemLabel(tFor("en"), { ...saved, delta_summary: null }, undefined, { char_delta: -27 })).toBe("Rule removed in Cursor");
    expect(historyItemLabel(tFor("zh-Hant"), { ...saved, agent: "terminal" })).toBe("從終端機存的規則");
    expect(historyItemQuote(saved)).toBe("save this as a rule: release on Tuesdays");
  });

  it("shows the Remove pressed in the app as the person's, with no quote: they said nothing", () => {
    const pressed = { ...saved, agent: "wenlan-app", delta_summary: "-27 chars", person_asked: "Remove, pressed in the Wenlan app" };
    expect(historyItemLabel(tFor("en"), pressed)).toBe("You removed a rule");
    expect(historyItemLabel(tFor("zh-Hans"), pressed)).toBe("你移除了一条规则");
    expect(historyItemQuote(pressed)).toBeNull();
    // Any other change keeps its quote.
    expect(historyItemQuote({ edited_by: "person_asked", agent: "wenlan-app", person_asked: "Remove it." })).toBe("Remove it.");
    expect(historyItemQuote({ edited_by: "manual_edit", agent: null, person_asked: " " })).toBeNull();
  });
});

describe("with the new sidebar on, a teammate's version in the history rows reads as a teammate", () => {
  beforeEach(() => setExperiment("new-sidebar", true));
  const shares = [{
    kind: "space", target: "Product", folder: "", member_id: "me", member_name: "Lu",
    members: [{ id: "me", name: "Lu" }, { id: "amy", name: "Amy" }],
  }] as unknown as SharedStatus[];

  it("never names the member, in each spelling and each language", () => {
    for (const edited_by of ["shared_person:amy", "shared-person:amy"]) {
      const item = { kind: "person_edit" as const, at: 1, version: 3, edited_by };
      expect(historyItemLabel(tFor("en"), item, shares), edited_by).toBe("a teammate");
      expect(historyItemLabel(tFor("zh-Hans"), item, shares), edited_by).toBe("一位队友");
      expect(historyItemLabel(tFor("zh-Hant"), item, shares), edited_by).toBe("一位隊友");
    }
    for (const edited_by of ["shared_ai:amy", "shared-ai:amy"]) {
      const item = { kind: "ai_edit" as const, at: 1, version: 3, edited_by };
      expect(historyItemLabel(tFor("en"), item, shares), edited_by).toBe("a teammate's AI tool");
      expect(historyItemLabel(tFor("zh-Hans"), item, shares), edited_by).toBe("一位队友的 AI 工具");
      expect(historyItemLabel(tFor("zh-Hant"), item, shares), edited_by).toBe("一位隊友的 AI 工具");
    }
  });

  it("never says you restored or archived what a member's id no list explains did", () => {
    for (const edited_by of ["shared_ai:gone", "shared-person:gone"]) {
      expect(historyItemLabel(tFor("en"), { kind: "restored", at: 1, version: 3, edited_by }, shares), edited_by).toMatch(/^a teammate/);
      expect(historyItemLabel(tFor("en"), { kind: "restored", at: 1, version: 3, edited_by }), edited_by).toBe("This page was restored");
      expect(historyItemLabel(tFor("en"), { kind: "archived", at: 1, version: 3, edited_by }), edited_by).toBe("This page was archived");
    }
  });

  it("never reads another member's AI tool as yours, even one that calls itself you", () => {
    for (const kind of ["archived", "restored"] as const) {
      const label = historyItemLabel(tFor("en"), { kind, at: 1, version: 3, edited_by: "ai:you@team.amy" }, shares);
      expect(label).toBe(`a teammate's AI tool ${kind} this page`);
    }
    // Your own tool through the team server is still yours.
    expect(historyItemLabel(tFor("en"), { kind: "archived", at: 1, version: 3, edited_by: "ai:claude-code@team.me" }, shares)).toBe("Your AI tool archived this page");
  });

  it("never prints a raw id for an archive or restore by a tool nothing names", () => {
    for (const edited_by of ["ai:123456", "ai:123456@team.gone"]) {
      const label = historyItemLabel(tFor("en"), { kind: "archived", at: 1, version: 3, edited_by }, shares);
      expect(label, edited_by).not.toContain("123456");
      expect(label, edited_by).not.toContain("gone");
    }
  });

  it("says a teammate archived or restored a page, and not who, in each spelling", () => {
    for (const actor of ["shared_person:amy", "shared-person:amy"]) {
      expect(historyItemLabel(tFor("en"), { kind: "archived", at: 1, version: 3, edited_by: actor }, shares), actor).toBe("a teammate archived this page");
      expect(historyItemLabel(tFor("en"), { kind: "restored", at: 1, version: 3, edited_by: actor }, shares), actor).toBe("a teammate restored this page");
    }
  });
});
