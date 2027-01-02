// SPDX-License-Identifier: AGPL-3.0-only
// The Rules page on a setup shaped like a real one (tooling/preview/rulesOwnerFixture.ts):
// what waits is one list whose pill counts its rows, the plan is one row whose
// Apply takes its "Also does" steps, the twenty Spaces are one closed row, and
// the skills and everything waiting on them stay off the page (they are on Skills).
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import { setConfirmPresenter } from "../../../lib/confirmAction";
import { SectionListPage } from "../pages/SectionListPage";
import { HELD_SKILLS_KEY } from "./FindSkillsView";
import { RulesReadState } from "./RulesReadState";
import { offersTouching, ruleSetByText, RulesStoreList, storeRuleCount, storeRuleEntries, storeRuleTiles, teamRuleEntries } from "./RulesStoreList";
import { RuleTabView } from "./TileTabView";
import { setExampleWikiActive } from "../../../lib/exampleWiki/mode";
import type { Page } from "../../../lib/tauri";
import { BUSY_RETRY, readHealth } from "./useRulesSetup";
import { createOwnerRulesFixture, HOSTED_TEAM_STATUS, hostedTeamRules, OWNER_PLAN, OWNER_SKILLS, ownerOffers, ownerOwnChange, teammateReceivedRules } from "../../../../../tooling/preview/rulesOwnerFixture";
import type { TeamRuleReplace, TeamRulesHostProposal } from "../../../lib/tauri";
import type { TFunction } from "i18next";
import { ScopeProvider } from "../team/scope";

/** Rules the visible tiles hold: each tile's own count, pages included (UX-SKILL-55). */
function tileRuleSum(store: HTMLElement): number {
  return [...store.querySelectorAll<HTMLElement>(".skills-list-tiles > .skills-list-tile")].reduce((sum, tile) =>
    sum + Number(/^(\d+)/.exec(tile.querySelector(".rules-tile-count")?.textContent ?? "")?.[1] ?? 0), 0);
}

const mock = vi.mocked(invoke);
type Fixture = ReturnType<typeof createOwnerRulesFixture>;

function mount(clear = false, fixture: Fixture = createOwnerRulesFixture(), section: "rules" | "skills" = "rules") {
  mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, clear));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  // The sidebar always loads the held skills; Rules must not list them from that cache.
  client.setQueryData(HELD_SKILLS_KEY, OWNER_SKILLS);
  const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn(), onOpenRule: vi.fn() };
  render(<QueryClientProvider client={client}>
    <SectionListPage section={section} {...handlers} />
  </QueryClientProvider>);
  return { ...handlers, client };
}

/** A Rules tile opened as a tab, on the same setup. */
function mountRuleTab(key: string, title: string, fixture: Fixture = createOwnerRulesFixture(), onTitle?: (title: string) => void) {
  mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const onBackToList = vi.fn();
  render(<QueryClientProvider client={client}><RuleTabView tileKey={key} title={title} onBackToList={onBackToList} onTitle={onTitle} /></QueryClientProvider>);
  return { onBackToList };
}

const BUSY = 'HTTP POST /api/rules/personal/apply returned 409 Conflict: {"error":"Wenlan is busy and could not prepare this in time. Try again in a minute; nothing changed."}';
const rowTitles = (list: HTMLElement) => [...list.querySelectorAll(".rules-need-title")].map((title) => title.textContent);

async function needList() {
  const list = await screen.findByRole("region", { name: "To review" });
  await waitFor(() => expect(list.querySelector('[data-row="spaces"]')).not.toBeNull());
  return list;
}

/** The Skills page's list, once the new skill's row is on it. */
async function skillList() {
  const list = await screen.findByRole("region", { name: "To review" });
  await waitFor(() => expect(rowTitles(list)).toContain("New skill: Ship"));
  return list;
}

async function rulesTileSection() {
  const list = await screen.findByTestId("section-list");
  return waitFor(() => {
    const section = list.querySelector<HTMLElement>(".rules-tiles");
    if (!section?.querySelector(".skills-list-tile:not([data-page-id]) .rules-tile-count")) throw new Error("Rules tiles are not loaded yet");
    return section;
  });
}

const row = (list: HTMLElement, title: string) => {
  const found = [...list.querySelectorAll<HTMLElement>(".rules-need-title")].find((element) => element.textContent === title);
  if (!found) throw new Error(`no row "${title}"`);
  return found.closest("li")!;
};

beforeEach(async () => {
  mock.mockReset();
  localStorage.clear();
  setExampleWikiActive(false);
  await i18n.changeLanguage("en");
});

describe("UX-SKILL-19, UX-SKILL-25: the Rules page on a real-shape setup", () => {
  it("UX-SKILL-19: a Space's rules tile names the Space the page is for, also when the page stores none", () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const page = { id: "p1", title: "How I work — research", content: "- Cite the source.", space: null } as unknown as Page;
    render(<QueryClientProvider client={client}><RulesStoreList onOpen={() => {}} showStore={false} spacePages={[{ page, label: "research", space: "research" }]} pages={[]} openPage={() => {}} openMenu={() => {}} /></QueryClientProvider>);
    const chip = document.querySelector('[data-page-id="p1"] .skills-tile-where');
    expect(chip).toHaveTextContent(/^research$/);
    expect(chip).toHaveAttribute("data-where", "space");
  });
  it("UX-SKILL-19: a tile found by a rule further down shows that rule, and its first one again without a search", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const page = { id: "p1", title: "How I work — garden", content: "- Water in the morning.\n- Label every tray.\n- Never use peat, whatever the bag says about it.", space: null } as unknown as Page;
    render(<QueryClientProvider client={client}><RulesStoreList onOpen={() => {}} showStore={false} spacePages={[{ page, label: "garden", space: "garden" }]} pages={[]} openPage={() => {}} openMenu={() => {}} /></QueryClientProvider>);
    const line = () => document.querySelector('[data-page-id="p1"] .skills-tile-description')?.textContent;
    expect(line()).toBe("Water in the morning.");
    await userEvent.type(screen.getByRole("searchbox"), "PEAT");
    expect(line()).toBe("Never use peat, whatever the bag says about it.");
    await userEvent.clear(screen.getByRole("searchbox"));
    await userEvent.type(screen.getByRole("searchbox"), "garden");
    expect(line()).toBe("Water in the morning.");
  });
  it("UX-SKILL-19: a chosen Space that no longer has rules falls back to All", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const page = (id: string, content: string) => ({ id, title: `How I work — ${id}`, content, space: null }) as unknown as Page;
    const list = (research: string) => <QueryClientProvider client={client}><RulesStoreList onOpen={() => {}} showStore={false} pages={[]} openPage={() => {}} openMenu={() => {}}
      spacePages={["research", "writing"].map((space) => ({ page: page(space, space === "research" ? research : "- Keep it short."), label: space, space }))} /></QueryClientProvider>;
    const view = render(list("- Cite the source."));
    await userEvent.click(screen.getByRole("button", { name: "research · 1" }));
    expect(document.querySelectorAll(".skills-list-tiles > .skills-list-tile")).toHaveLength(1);
    view.rerender(list(""));
    expect(screen.queryByRole("button", { name: "research · 0" })).toBeNull();
    expect(screen.getByRole("button", { name: "All · 1" })).toHaveAttribute("aria-pressed", "true");
    expect(document.querySelector('[data-page-id="writing"]')).not.toBeNull();
  });
  it("UX-SKILL-19: the search narrows the rule tiles by title and by the rules inside, and says when nothing matches", async () => {
    mount();
    const section = await rulesTileSection();
    const tiles = () => [...section.querySelectorAll<HTMLElement>(".skills-list-tiles > .skills-list-tile")];
    const total = tiles().length;
    const box = within(section).getByRole("searchbox", { name: "Search rules" });
    await userEvent.type(box, "delegation");
    expect(tiles().map((tile) => tile.querySelector(".skills-tile-title")?.textContent)).toEqual(["Delegation"]);
    await userEvent.clear(box);
    // Words inside a rule match too, not only the tile's title.
    await userEvent.type(box, "rebase merging");
    expect(tiles().map((tile) => tile.querySelector(".skills-tile-title")?.textContent)).toEqual(["Git rules"]);
    await userEvent.clear(box);
    await userEvent.type(box, "zzz");
    expect(tiles()).toHaveLength(0);
    expect(within(section).getByRole("status")).toHaveTextContent("No rule matches “zzz”.");
    await userEvent.keyboard("{Escape}");
    expect(tiles()).toHaveLength(total);
    // With nothing found, the line itself offers the way back.
    await userEvent.type(within(section).getByRole("searchbox"), "zzz");
    await userEvent.click(within(within(section).getByRole("status")).getByRole("button", { name: "Clear search" }));
    expect(tiles()).toHaveLength(total);
  });
  it("UX-SKILL-19: the pill counts exactly the rows of the one list, and no banner or tool rows repeat them", async () => {
    mount();
    const list = await needList();
    const rows = [...list.querySelectorAll(".rules-need-row")];
    // The plan (with the Codex file folded in), the Muse Code file, the Spaces,
    // and the move of page rules. The skill answers (harness-retro, ship) are on Skills.
    expect(rows.map((item) => item.querySelector(".rules-need-title")?.textContent)).toEqual([
      "An AI tool suggests rule changes", "Put back Muse Code’s missing rules file",
      "New rules from your pages", "Move 2 rules from pages to every tool",
    ]);
    expect(screen.getByRole("button", { name: `Used by 8 tools · ${rows.length} need you` })).toBeInTheDocument();
    // The setup section is the status line and the list, with no banner between or after them.
    const setup = screen.getByRole("region", { name: "Rules and skills setup" });
    expect(setup.children).toHaveLength(2);
    // The plan and the move both skip Muse Code as the daemon does: that is said
    // once, on the row that ends it.
    expect(row(list, "Put back Muse Code’s missing rules file")).toHaveTextContent("Rule changes skip Muse Code until you answer this.");
    expect(row(list, "Move 2 rules from pages to every tool")).not.toHaveTextContent(/skip/i);
    expect(row(list, "An AI tool suggests rule changes")).not.toHaveTextContent(/skip/i);
    expect(list).not.toHaveTextContent(/skill|Ship/);
    expect(screen.queryByText(/Waiting on \d+ skill/)).toBeNull();
    expect(document.querySelector(".rules-setup-problems")).toBeNull();
    // Only held files keep it out of sync: they have their own rows, so the
    // daemon's "not in sync" alone never shows Sync now.
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
  });

  it.each([
    ["en", [
      ["An AI tool suggests rule changes", "Updates Claude Code, Codex, GitHub Copilot CLI, Cursor, Gemini CLI, Antigravity, and OpenCode"],
      ["Put back Muse Code’s missing rules file", "If you leave it, Muse Code gets no rules."],
      ["New rules from your pages", "writing, Wenlan and 18 more have 83 new rules."],
      ["Move 2 rules from pages to every tool", "From your pages and accepted Space rules."],
    ]],
    ["zh-Hans", [
      ["有个 AI 工具建议修改规则", "会更新 Claude Code、Codex、GitHub Copilot CLI、Cursor、Gemini CLI、Antigravity 和 OpenCode"],
      ["放回 Muse Code 里缺少的规则文件", "不放回的话，Muse Code 就收不到规则。"],
      ["你的页面有新规则", "writing、Wenlan 和另外 18 个共有 83 条新规则。"],
      ["把页面上的 2 条规则移到每个工具都会收到的规则", "来自你的页面和已接受的空间规则。"],
    ]],
    ["zh-Hant", [
      ["有個 AI 工具建議修改規則", "會更新 Claude Code、Codex、GitHub Copilot CLI、Cursor、Gemini CLI、Antigravity 和 OpenCode"],
      ["放回 Muse Code 裡缺少的規則檔", "不放回的話，Muse Code 就收不到規則。"],
      ["你的頁面有新規則", "writing、Wenlan 和另外 18 個共有 83 條新規則。"],
      ["把頁面上的 2 條規則移到每個工具都會收到的規則", "來自你的頁面和已接受的空間規則。"],
    ]],
  ] as const)("UX-SKILL-25: every closed row says what yes does and, in one line, its outcome or where it came from, in %s", async (locale, expected) => {
    await i18n.changeLanguage(locale);
    mount();
    const list = await screen.findByRole("region", { name: i18n.t("rulesSetup.reviewAction") });
    await waitFor(() => expect(list.querySelector('[data-row="spaces"]')).not.toBeNull());
    for (const [title, why] of expected) {
      const found = row(list, title);
      expect(found.querySelector(".rules-need-why")?.textContent, title).toBe(why);
      // Nothing is open: the exact text stays behind the row's button.
      expect(found.querySelector(".rules-setup-diff, [data-change]"), title).toBeNull();
    }
  });

  it("UX-SKILL-19: Sync now shows once the daemon says a sync is needed beside the held files", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      const answer = owner(command, args, clear);
      return command === "rules_setup_status" ? { ...(answer as object), sync_needed: true } : answer;
    };
    mount(false, fixture);
    expect(await screen.findByRole("button", { name: "Sync now" })).toBeInTheDocument();
  });

  it("UX-SKILL-25: Also does folds in only the removed file it puts back; another of that tool keeps its row", async () => {
    const owner = createOwnerRulesFixture();
    const second = ".codex/prompts/review.md";
    const fixture: Fixture = (command, args, clear) => {
      const answer = owner(command, args, clear);
      if (command === "rules_setup_status") {
        const status = answer as { review_tools: Record<string, unknown> };
        return { ...status, review_tools: { ...status.review_tools, [second]: { id: "codex", name: "Codex" } } };
      }
      if (command !== "rules_setup_review_list") return answer;
      const list = answer as { items: unknown[]; review_tools: Record<string, unknown> };
      return { review_tools: { ...list.review_tools, [second]: { id: "codex", name: "Codex" } }, items: [...list.items,
        { id: "owner-codex-gone-2", kind: "tool_edit", answers: ["tool_only", "revert"], card: {
          id: "owner-codex-gone-2", kind: "conflict", files: [second], reason_code: "rule_file_removed",
          reason: "This file was removed outside Wenlan.", diff: `--- ${second}\n+++ ${second}\n@@ -1,1 +0,0 @@\n-- Review first.\n` } }] };
    };
    mount(false, fixture);
    const list = await needList();
    // The plan puts back .codex/AGENTS.md only: that card folds in, the other stays.
    await waitFor(() => expect(list.querySelector('[data-row="item:owner-codex-gone-2"]')).not.toBeNull());
    expect(list.querySelector('[data-row="item:owner-codex-gone"]')).toBeNull();
  });

  it("UX-SKILL-25: on Windows the Also does line names the file with backslashes and still folds in its card", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      const answer = owner(command, args, clear);
      if (command !== "rules_setup_review_list") return answer;
      const list = answer as { items: { id: string; plan?: typeof OWNER_PLAN }[] };
      return { ...list, items: list.items.map((item) => item.id !== OWNER_PLAN.id ? item : { ...item, plan: { ...OWNER_PLAN,
        also_does: [{ ...OWNER_PLAN.also_does![0], line: "Codex: puts back .codex\\AGENTS.md (it was removed outside Wenlan)" }] } }) };
    };
    mount(false, fixture);
    const list = await needList();
    expect(row(list, "An AI tool suggests rule changes")).toHaveTextContent("Puts back Codex’s missing rules file");
    expect(list.querySelector('[data-row="item:owner-codex-gone"]')).toBeNull();
  });

  it("UX-SKILL-25: a line naming a longer file by the same start folds nothing", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      const answer = owner(command, args, clear);
      if (command !== "rules_setup_review_list") return answer;
      const list = answer as { items: { id: string; plan?: typeof OWNER_PLAN }[] };
      return { ...list, items: list.items.map((item) => item.id !== OWNER_PLAN.id ? item : { ...item, plan: { ...OWNER_PLAN,
        also_does: [{ ...OWNER_PLAN.also_does![0], line: "Codex: puts back .codex/AGENTS.md.old (it was removed outside Wenlan)" }] } }) };
    };
    mount(false, fixture);
    const list = await needList();
    expect(await within(list).findByText("Put back Codex’s missing rules file")).toBeInTheDocument();
  });

  it("UX-SKILL-25, UX-SKILL-40: the plan row lists its parts and its Also does line, and folds in the Codex card", async () => {
    mount();
    const list = await needList();
    const plan = row(list, "An AI tool suggests rule changes");
    expect([...plan.querySelectorAll(".rules-need-parts li")].map((item) => item.textContent)).toEqual([
      "Shared rules: 3 updated", "Claude Code and Codex only: 2 updated", "Read when needed: 4 added",
      "Puts back Codex’s missing rules file",
    ]);
    expect(within(list).queryByText("Put back Codex’s missing rules file")).toBeNull();
    // A plan that needs its steps has one yes: Apply. There is no "without these".
    expect(within(plan).getAllByRole("button").map((button) => button.textContent)).toEqual(["Apply", "See changes", "No"]);
  });

  it("UX-SKILL-55: the same proposal made twice is one row, and No leaves both out", async () => {
    const owner = createOwnerRulesFixture();
    const pnpm = (id: string) => ({ id, kind: "personal_plan" as const, answers: [], plan: { id, proposer: "claude-code", blocked_tools: [], skipped_tools: [],
      changes: [{ layer: { kind: "shared" as const }, diff: "--- shared\n+++ shared\n@@ -1,0 +1,1 @@\n+- Use pnpm.\n" }] } });
    const fixture: Fixture = (command, args, clear) => {
      const answer = owner(command, args, clear);
      if (command !== "rules_setup_review_list") return answer;
      const list = answer as { items: unknown[] };
      return { ...list, items: [pnpm("pnpm-1"), pnpm("pnpm-2")] };
    };
    mount(false, fixture);
    const user = userEvent.setup();
    const list = await screen.findByRole("region", { name: "To review" });
    // Names no tool, and says the one change in words.
    const plan = await within(list).findByText("An AI tool suggests 1 change to your shared rules");
    expect(within(list).getAllByText("An AI tool suggests 1 change to your shared rules")).toHaveLength(1);
    expect(list.textContent).not.toMatch(/proposes|Claude/);
    await user.click(within(plan.closest("li")!).getByRole("button", { name: "No" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_decline_page_merge", { planId: "pnpm-1" }));
    expect(mock).toHaveBeenCalledWith("rules_setup_decline_page_merge", { planId: "pnpm-2" });
  });

  it("UX-SKILL-55: No on the Spaces card leaves every Space's new rules out", async () => {
    mount();
    const user = userEvent.setup();
    const spaces = row(await needList(), "New rules from your pages");
    await user.click(within(spaces).getByRole("button", { name: "No" }));
    await waitFor(() => expect(mock.mock.calls.filter(([command]) => command === "decline_space_rules")).toHaveLength(20));
    expect(mock).toHaveBeenCalledWith("decline_space_rules", { spaceId: "space-writing", thisSpaceOnly: true });
    expect(mock.mock.calls.some(([command]) => command === "accept_space_rules")).toBe(false);
  });

  it("UX-SKILL-55: a per-Space answer is for that Space only; the library's yes needs every Space answered and one Accept", async () => {
    mount();
    const user = userEvent.setup();
    const spaces = row(await needList(), "New rules from your pages");
    await user.click(within(spaces).getByRole("button", { name: "Go through them" }));
    const accepts = () => mock.mock.calls.filter(([command]) => command === "accept_space_rules").map(([, args]) => args as { spaceId: string; thisSpaceOnly: boolean });
    await user.click(within(spaces).getByRole("button", { name: "Accept the rules for writing" }));
    await waitFor(() => expect(accepts()).toHaveLength(1));
    expect(accepts()[0]).toEqual({ spaceId: "space-writing", thisSpaceOnly: true });
    // Skip every other Space: none of those says anything for the library.
    for (let left = 19; left > 1; left -= 1) {
      await user.click(within(spaces).getAllByRole("button", { name: /^No to the rules for / })[0]);
      await waitFor(() => expect(within(spaces).getAllByRole("listitem")).toHaveLength(left - 1));
    }
    expect(accepts()).toHaveLength(1);
    // The last answer is a Skip: the earlier Accept now gives the library's yes.
    await user.click(within(spaces).getAllByRole("button", { name: /^No to the rules for / })[0]);
    await waitFor(() => expect(accepts()).toHaveLength(2));
    expect(accepts()[1]).toEqual({ spaceId: "space-writing", thisSpaceOnly: false });
  }, 60_000);

  it("UX-SKILL-55: the same proposal from two tools is one row", async () => {
    const owner = createOwnerRulesFixture();
    const pnpm = (id: string, proposer: string) => ({ id, kind: "personal_plan" as const, answers: [], plan: { id, proposer, blocked_tools: [], skipped_tools: [],
      changes: [{ layer: { kind: "shared" as const }, diff: "--- shared\n+++ shared\n@@ -1,0 +1,1 @@\n+- Use pnpm.\n" }] } });
    const fixture: Fixture = (command, args, clear) => {
      const answer = owner(command, args, clear);
      if (command !== "rules_setup_review_list") return answer;
      return { ...(answer as { items: unknown[] }), items: [pnpm("pnpm-1", "claude-code"), pnpm("pnpm-2", "codex")] };
    };
    mount(false, fixture);
    const list = await screen.findByRole("region", { name: "To review" });
    expect(await within(list).findAllByText("An AI tool suggests 1 change to your shared rules")).toHaveLength(1);
  });

  /** The To review list with one AI tool's edit of the "deploys" rule, opened. */
  async function openedEdit(before: string, after: string, diff: string) {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      const answer = owner(command, args, clear);
      if (command !== "rules_setup_review_list") return answer;
      return { ...(answer as { items: unknown[] }), items: [{ id: "wider", kind: "personal_plan" as const, answers: [], plan: { id: "wider", proposer: "codex", blocked_tools: [], skipped_tools: [],
        changes: [{ layer: { kind: "read_when_needed" as const, name: "deploys" }, before, after, affected_tools: ["claudecode", "codexcli"], diff: `--- a\n+++ b\n@@ -1,2 +1,2 @@\n${diff}` }] } }] };
    };
    mount(false, fixture);
    const list = await screen.findByRole("region", { name: "To review" });
    // Apply is on the closed row, so the row says it before it is opened.
    expect(list).toHaveTextContent("Deploys · All your tools (was: Only for Codex)");
    await userEvent.setup().click(within(list).getByRole("button", { name: "See changes" }));
    expect(within(list).getByRole("heading", { level: 4 })).toHaveTextContent("Change “Deploys” · All your tools (was: Only for Codex)");
    return list;
  }

  it("UX-CHAT-19: a change of which tools a read-when-needed rule is for says both", async () => {
    const list = await openedEdit("When: deploying.\nOnly: codexcli\n\nAsk.\n", "When: deploying.\n\nAsk.\n", "-Only: codexcli\n");
    expect(list).not.toHaveTextContent("The details are unavailable.");
    expect(list).not.toHaveTextContent("codexcli");
  });

  it("UX-CHAT-19: an Only: line moved into the rule's text limits nothing, and Exact shows it", async () => {
    const list = await openedEdit("When: deploying.\nOnly: codexcli\n\nAsk.\n", "When: deploying.\n\nOnly: codexcli\nAsk.\n", "-Only: codexcli\n+\n+Only: codexcli\n");
    await userEvent.setup().click(within(list).getByRole("button", { name: "Exact" }));
    expect(list).toHaveTextContent("Only: codexcli");
  });

  it("UX-CHAT-19: a new When: beside a change of tools shows the old one too", async () => {
    const list = await openedEdit("When: deploying.\nOnly: codexcli\n\nAsk.\n", "When: any task.\n\nAsk.\n", "-When: deploying.\n-Only: codexcli\n+When: any task.\n");
    expect(list).toHaveTextContent("When: deploying.");
    expect(list).not.toHaveTextContent("codexcli");
  });

  it("UX-SKILL-55: on a phone the filter chips wrap, so none is cut off without a hint", () => {
    const css = readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), "findSkills.css"), "utf8");
    expect(css).not.toMatch(/\.skills-list-filters\s*\{[^}]*nowrap/u);
    expect(css).toMatch(/\.skills-list-filters\s*\{[^}]*flex-wrap:\s*wrap/u);
  });

  it("UX-SKILL-42: every line under a held tile (its reason, a share's notice) has the tile's inset, never against the card edge", () => {
    const css = readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), "findSkills.css"), "utf8");
    expect(css).toMatch(/\.skills-list-tile > p\s*\{[^}]*padding:\s*0 16px 16px/u);
    expect(css).toMatch(/\.skills-list-tile > \.find-skills-link-button:not\(\.skills-list-use\)\s*\{[^}]*margin:\s*0 16px 16px/u);
  });

  it("UX-SKILL-25: See changes labels each part by where it goes, and each read-when-needed rule once", async () => {
    mount();
    const user = userEvent.setup();
    const plan = row(await needList(), "An AI tool suggests rule changes");
    await user.click(within(plan).getByRole("button", { name: "See changes" }));
    expect(await within(plan).findByText(/Finish what you were asked to do\./)).toBeInTheDocument();
    expect(within(plan).getAllByRole("heading", { level: 3 }).map((heading) => heading.textContent)).toEqual([
      "Shared rules", "Claude Code only", "Codex only", "Read when needed",
    ]);
    // Each read-when-needed rule: its title once, then its text; no "All your tools" for every tool.
    expect(within(plan).getAllByRole("heading", { level: 4 }).map((heading) => heading.textContent)).toEqual([
      "Add “PR proof”", "Add “Release notes”", "Add “UI verification”", "Add “Data copy”",
    ]);
    expect(within(plan).queryByText("All your tools")).toBeNull();
    expect(within(plan).getAllByText(/Before you say a PR works/)).toHaveLength(1);
    // The title already names who proposed it, and the closed line the tools it updates.
    expect(plan).not.toHaveTextContent("Proposed by");
    expect(plan).not.toHaveTextContent(/every AI tool|Reaches /);
    expect(within(plan).getByRole("button", { name: "Hide changes" })).toBeInTheDocument();
  });

  it("UX-SKILL-25: Apply sends the plan with its steps and the Codex card goes with it", async () => {
    mount();
    const user = userEvent.setup();
    const list = await needList();
    await user.click(within(row(list, "An AI tool suggests rule changes")).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_apply_personal_plan",
      { planId: OWNER_PLAN.id, expectedPlan: OWNER_PLAN, withAlso: true }));
    await waitFor(() => expect(within(list).queryByText("An AI tool suggests rule changes")).toBeNull());
    expect(within(list).queryByText("Put back Codex’s missing rules file")).toBeNull();
  });

  it("UX-SKILL-25: after No the Codex file is still gone, so its card comes back as its own row", async () => {
    mount();
    const user = userEvent.setup();
    const list = await needList();
    await user.click(within(row(list, "An AI tool suggests rule changes")).getByRole("button", { name: "No" }));
    await waitFor(() => expect(within(list).queryByText("An AI tool suggests rule changes")).toBeNull());
    expect(await within(list).findByText("Put back Codex’s missing rules file")).toBeInTheDocument();
    expect(mock).not.toHaveBeenCalledWith("rules_setup_apply_personal_plan", expect.anything());
  });

  it("UX-SKILL-1, UX-SKILL-25: a closed Space review gives one Accept all or Go through them decision", async () => {
    mount();
    const user = userEvent.setup();
    const spaces = row(await needList(), "New rules from your pages");
    // One plain card: it names the Spaces and says where the rules apply, then the same three answers as every ask.
    expect(within(spaces).getByText("writing, Wenlan and 18 more have 83 new rules.")).toBeInTheDocument();
    expect(within(spaces).getByText("Rules apply only in their own Space unless tagged Every Space.")).toBeInTheDocument();
    expect(within(spaces).getAllByRole("button").map((button) => button.textContent)).toEqual(["Accept all", "Go through them", "No"]);
    expect(within(spaces).queryByRole("list")).toBeNull();
    await user.click(within(spaces).getByRole("button", { name: "Go through them" }));
    const tiles = within(spaces).getAllByRole("listitem");
    expect(tiles).toHaveLength(20);
    const writing = tiles.find((tile) => within(tile).queryByText("writing"))!;
    expect(writing).toHaveTextContent("18 rules from 2 pages");
    expect(writing).toHaveTextContent("Keep each answer short and plain.");
    // Each Space gets Accept and Skip only, with its rules in view.
    expect([...writing.querySelectorAll("button")].map((button) => button.textContent)).toEqual(["Accept", "Skip"]);
    expect(within(writing).getByText("Read it aloud once.")).toBeInTheDocument();
    await user.click(within(writing).getByRole("button", { name: "Accept the rules for writing" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("accept_space_rules", { spaceId: "space-writing", thisSpaceOnly: true }));
    await user.click(within(spaces).getByRole("button", { name: "Accept all" }));
    await waitFor(() => expect(mock.mock.calls.filter(([command]) => command === "accept_space_rules")).toHaveLength(20));
    // Each shown Space is answered as itself; only the last gives the library's yes.
    const calls = mock.mock.calls.filter(([command]) => command === "accept_space_rules").map(([, args]) => (args as { thisSpaceOnly: boolean }).thisSpaceOnly);
    expect(calls.slice(1, -1).every((only) => only)).toBe(true);
    expect(calls[calls.length - 1]).toBe(false);
  });

  it("UX-SKILL-19: a shared rules tile opened as a tab shows its name, where it applies and its rules read as Markdown, laid out as a doc page", async () => {
    mountRuleTab("shared-h:Working together", "Working together");
    const title = await screen.findByRole("heading", { level: 1, name: "Working together" });
    const tab = title.closest(".tile-tab") as HTMLElement;
    expect(title).toHaveClass("page-detail-title");
    expect(tab.querySelector(".reading-document-frame")).not.toBeNull();
    expect(tab).toHaveTextContent("Shared");
    expect(tab).toHaveTextContent("Working together: rule 2.");
    expect(within(tab).getAllByRole("listitem").length).toBeGreaterThan(0);
    expect(tab).not.toHaveTextContent(/\*\*/u);
    expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
  });

  it("UX-SKILL-19: a rules tile opened as a tab that is no longer there says so once and offers the way back to the list", async () => {
    const owner = createOwnerRulesFixture();
    const { onBackToList } = mountRuleTab("shared-h:Removed long ago", "Removed long ago", (command, args, clear) =>
      command === "team_status" ? { team: null, listening: null, spaces: [], people: [], joined: [] } : owner(command, args, clear));
    expect(await screen.findByText("This rule is no longer here.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Back to Rules" }));
    expect(onBackToList).toHaveBeenCalledOnce();
  });

  it("UX-SKILL-42: a rules tab tells its tab strip the live title once the rules have loaded", async () => {
    const onTitle = vi.fn();
    mountRuleTab("shared-h:Working together", "stale title", createOwnerRulesFixture(), onTitle);
    await screen.findByRole("heading", { level: 1, name: "Working together" });
    expect(onTitle).toHaveBeenLastCalledWith("Working together");
  });

  it("UX-SKILL-42: a rules tab whose rules cannot load here (the example wiki) says it is no longer here, not Loading rules", async () => {
    setExampleWikiActive(true);
    try {
      const { onBackToList } = mountRuleTab("shared-h:Working together", "Working together");
      expect(await screen.findByText("This rule is no longer here.")).toBeInTheDocument();
      expect(screen.queryByText(/Loading rules/u)).toBeNull();
      await userEvent.click(screen.getByRole("button", { name: "Back to Rules" }));
      expect(onBackToList).toHaveBeenCalledOnce();
    } finally { setExampleWikiActive(false); }
  });

  it("UX-SKILL-1: Accept all that stops partway says how many Spaces were accepted", async () => {
    const owner = createOwnerRulesFixture();
    let accepted = 0;
    const fixture: Fixture = (command, args, clear) => {
      if (command === "accept_space_rules" && ++accepted > 3) throw new Error("disk full");
      return owner(command, args, clear);
    };
    mount(false, fixture);
    const user = userEvent.setup();
    const spaces = row(await needList(), "New rules from your pages");
    await user.click(within(spaces).getByRole("button", { name: "Accept all" }));
    expect(await within(spaces).findByRole("alert")).toHaveTextContent("Accepted 3 of 20 Spaces. Couldn’t save the rest.");
  });

  it("UX-SKILL-19: lists shared and tool-only rules as tagged tiles, one line per Space, and no skills", async () => {
    const owner = createOwnerRulesFixture();
    const handlers = mount(false, (command, args, clear) => {
      const answer = owner(command, args, clear);
      if (command !== "list_pages" && command !== "list_pages_explicit_browse") return answer;
      return (answer as Page[]).map((page) => page.id === "owner-how-research" ? { ...page, content: "- Cite the source." } : page);
    });
    const store = await rulesTileSection();
    const all = within(store).getByRole("button", { name: /^All · \d+$/ });
    expect(all).toHaveAttribute("aria-pressed", "true");
    const allCount = Number(/(\d+)$/.exec(all.textContent ?? "")![1]);
    expect(tileRuleSum(store)).toBe(allCount);
    // General has no text, so it has no tile. A shared tile shows its count,
    // a short excerpt and where the rules go; pressing it opens and closes them.
    const working = within(store).getByRole("button", { name: /^Working together/ });
    expect(working).toHaveTextContent("6 rules");
    // Shared is the normal case: no chip on the tile.
    expect(working.querySelector(".skills-tile-where")).toBeNull();
    expect(working.closest("li")).toHaveAttribute("data-reach", "shared");
    expect(working.querySelector(".skills-tile-tag")).toBeNull();
    expect(working).toHaveTextContent("Working together: rule 1.");
    // Pressing it asks to open it as a tab; nothing opens beside or inside the list.
    await userEvent.click(working);
    expect(handlers.onOpenRule).toHaveBeenCalledExactlyOnceWith("shared-h:Working together", "Working together");
    expect(working).not.toHaveAttribute("aria-expanded");
    expect(working.closest("li")).not.toHaveAttribute("data-open");
    expect(store.querySelector(".skills-list-expanded, .tile-panel")).toBeNull();
    expect(within(store).queryByRole("region", { name: "Working together" })).toBeNull();

    await userEvent.click(within(store).getByRole("button", { name: "Tools" }));
    const claude = within(store).getByRole("button", { name: /^Claude Code · \d+$/ });
    const claudeCount = Number(/(\d+)$/.exec(claude.textContent ?? "")![1]);
    await userEvent.click(claude);
    expect(claude).toHaveAttribute("aria-pressed", "true");
    expect(tileRuleSum(store)).toBe(claudeCount);
    expect(within(within(store).getByRole("button", { name: /^Claude Code\d+ rules/ })).getByRole("img", { name: "Only in Claude Code" })).toBeInTheDocument();
    expect(within(store).queryByRole("button", { name: /^Codex\d+ rules/ })).toBeNull();
    await userEvent.click(within(store).getByRole("button", { name: "All tools" }));
    expect(tileRuleSum(store)).toBe(allCount);
    // The first row filters by where the rules apply: Shared, only some tools, or one Space.
    const shared = within(store).getByRole("button", { name: /^Shared · \d+$/ });
    const some = within(store).getByRole("button", { name: /^Only some tools · \d+$/ });
    const count = (chip: HTMLElement) => Number(/(\d+)$/.exec(chip.textContent ?? "")![1]);
    // The chips add up to All: every tile is under exactly one of them.
    const firstRow = within(within(store).getByRole("group", { name: "Filter by where it applies" })).getAllByRole("button")
      .filter((chip) => /· \d+$/.test(chip.textContent ?? "") && !/^All ·/.test(chip.textContent ?? ""));
    expect(firstRow.map((chip) => chip.textContent)).toContain("Pages · 1");
    expect(firstRow.reduce((sum, chip) => sum + count(chip), 0)).toBe(allCount);
    await userEvent.click(some);
    const limited = [...store.querySelectorAll(".skills-list-tiles > .skills-list-tile")];
    expect(limited.length).toBeGreaterThan(0);
    expect(limited.every((tile) => tile.getAttribute("data-reach") === "some" && !tile.querySelector(".skills-tile-where"))).toBe(true);
    expect(within(store).getByRole("button", { name: /^Claude Code\d+ rules/ })).toBeVisible();
    await userEvent.click(shared);
    expect(store.querySelectorAll(".skills-list-tiles > .skills-list-tile")).not.toHaveLength(0);
    expect([...store.querySelectorAll(".skills-list-tiles > .skills-list-tile")].every((tile) => tile.getAttribute("data-reach") === "shared")).toBe(true);
    expect(store.querySelectorAll('.skills-tile-where[data-where="space"]')).toHaveLength(0);
    expect(store.querySelector('[data-page-id="owner-how-research"]')).toBeNull();
    await userEvent.click(within(store).getByRole("button", { name: "research · 1" }));
    expect([...store.querySelectorAll(".skills-list-tiles > .skills-list-tile")].map((tile) => tile.getAttribute("data-page-id"))).toEqual(["owner-how-research"]);
    // A Space and a tool that share nothing say so, and the chip naming the tool clears it.
    await userEvent.click(within(store).getByRole("button", { name: /^Claude Code · \d+$/ }));
    expect(store.querySelectorAll(".skills-list-tiles > .skills-list-tile")).toHaveLength(0);
    expect(within(store).getByRole("status")).toHaveTextContent("Nothing matches these filters.");
    await userEvent.click(within(store).getByRole("button", { name: /^Claude Code$/ }));
    expect(within(store).queryByRole("button", { name: "All tools" })).toBeNull();
    expect(store.querySelector('[data-page-id="owner-how-research"]')).not.toBeNull();
    await userEvent.click(all);
    expect(tileRuleSum(store)).toBe(allCount);

    const research = store.querySelector<HTMLElement>('[data-page-id="owner-how-research"]')!;
    expect(research.querySelector(".skills-tile-where")).toHaveTextContent(/^research$/);
    await userEvent.click(within(research).getByRole("button", { name: /Cite the source\./ }));
    expect(handlers.onOpenPage).toHaveBeenCalledWith(expect.objectContaining({ id: "owner-how-research" }));
    // The 37 skills belong on Skills.
    expect(screen.queryByText("orca-cli")).toBeNull();
    expect(screen.queryByText("harness-retro")).toBeNull();
  });

  it("UX-SKILL-19: a rules page in no Space has its own Pages chip, so the chips add up to All", async () => {
    mount();
    const store = await rulesTileSection();
    await userEvent.click(within(store).getByRole("button", { name: "Pages · 1" }));
    const tiles = [...store.querySelectorAll(".skills-list-tiles > .skills-list-tile")];
    expect(tiles).toHaveLength(1);
    expect(tiles[0].querySelector(".skills-tile-tag")).toHaveTextContent("Page");
    expect(tiles[0].querySelector(".skills-tile-where")).toBeNull();
  });

  it("UX-SKILL-19: the Rules tiles preserve shared and tool-only rule totals", async () => {
    mount(true);
    const tiles = await rulesTileSection();
    expect(tiles.querySelectorAll(".skills-list-tiles > .skills-list-tile")).toHaveLength(15);
    expect(within(tiles).getByRole("button", { name: `All · ${tileRuleSum(tiles)}`, pressed: true })).toBeInTheDocument();
    const shared = [...tiles.querySelectorAll<HTMLElement>(".skills-list-tile")]
      .filter((tile) => tile.dataset.reach === "shared" && !tile.dataset.pageId);
    const sharedRules = shared.reduce((sum, tile) => sum + Number(/^(\d+)/.exec(tile.querySelector(".rules-tile-count")?.textContent ?? "")?.[1] ?? 0), 0);
    expect(sharedRules).toBe(55);
    const toolTiles = [...tiles.querySelectorAll<HTMLElement>(".skills-list-tile")]
      .filter((tile) => tile.dataset.reach === "some");
    const toolRules = toolTiles.reduce((sum, tile) => sum + Number(/^(\d+)/.exec(tile.querySelector(".rules-tile-count")?.textContent ?? "")?.[1] ?? 0), 0);
    expect(toolRules).toBe(32);
    const pageTiles = [...tiles.querySelectorAll<HTMLElement>(".skills-list-tile[data-page-id]")];
    const spacePageCount = pageTiles.filter((tile) => tile.querySelector(".skills-tile-where")?.getAttribute("data-where") === "space").length;
    const pageTileCount = pageTiles.length;
    const tileRuleTotal = tileRuleSum(tiles);
    expect(spacePageCount).toBe(3);
    expect(pageTileCount).toBe(4);
    // The other page holds one prose rule; the Space pages hold none of their own.
    expect(tileRuleTotal).toBe(55 + 32 + 1);
    expect(within(tiles).getByRole("button", { name: "All · 88" })).toBeInTheDocument();
    // Once: the chip has the total, so the header does not repeat it.
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent(/^Rules$/);
  });

  it("UX-SKILL-32: with the saved rules unreadable, the Spaces waiting from pages still show as a row", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      if (command === "rules_setup_status") return { ...(owner(command, args, clear) as object), adopted: false, in_sync: false, tools: [],
        notice_codes: [{ code: "saved_rules_unreadable", path: "/data/wenlan/rulesync" }] };
      if (command === "rules_setup_review_list" || command === "rules_setup_personal_overview") throw new Error("unreadable");
      return owner(command, args, clear);
    };
    mount(false, fixture);
    expect(await screen.findByRole("alert")).toHaveTextContent("/data/wenlan/rulesync");
    const list = await needList();
    expect([...list.querySelectorAll(".rules-need-title")].map((title) => title.textContent)).toEqual(["New rules from your pages"]);
  });

  it("UX-SKILL-19: with nothing waiting the list and the pill are gone and the line names who uses the rules", async () => {
    mount(true);
    expect(await screen.findByRole("button", { name: "Used by 8 tools" })).toBeInTheDocument();
    await rulesTileSection();
    expect(screen.queryByRole("region", { name: "To review" })).toBeNull();
    expect(screen.queryByText(/need you|needs you/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
  });
});

describe("UX-SKILL-19: busy is never empty", () => {
  it("UX-SKILL-19: a busy first load says it tries again, never reads as no rules, then shows the list", async () => {
    const owner = createOwnerRulesFixture();
    const busyOnce = new Set(["rules_setup_status", "rules_setup_review_list", "list_space_rules_suggestions", "rules_setup_personal_overview"]);
    const fixture: Fixture = (command, args, clear) => {
      if (busyOnce.delete(command)) throw new Error(BUSY);
      return owner(command, args, clear);
    };
    mount(false, fixture);
    expect(await screen.findByText("Wenlan is busy. Trying again…")).toBeInTheDocument();
    expect(screen.queryByText("No rules yet")).toBeNull();
    expect(screen.queryByRole("region", { name: "To review" })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Used by/ })).toBeNull();
    const list = await screen.findByRole("region", { name: "To review" }, { timeout: 10_000 });
    // Each read tries again on its own clock; the Spaces row loads in place until its read answers.
    await waitFor(() => expect(rowTitles(list)).toContain("New rules from your pages"), { timeout: 10_000 });
    expect(rowTitles(list)).toHaveLength(4);
    expect(screen.getByRole("button", { name: "Used by 8 tools · 4 need you" })).toBeInTheDocument();
    expect(screen.queryByText("Wenlan is busy. Trying again…")).toBeNull();
    expect(screen.queryByText("No rules yet")).toBeNull();
  }, 20_000);

  it("UX-SKILL-19: a busy refresh keeps the list already on screen", async () => {
    const owner = createOwnerRulesFixture();
    let busy = false;
    const fixture: Fixture = (command, args, clear) => {
      if (busy && (command.startsWith("rules_setup_") || command === "list_space_rules_suggestions")) throw new Error(BUSY);
      return owner(command, args, clear);
    };
    const { client } = mount(false, fixture);
    const list = await needList();
    const before = rowTitles(list);
    expect(before).toHaveLength(4);
    busy = true;
    const calls = mock.mock.calls.length;
    // Busy keeps retrying, so the refetch never settles here; the list must stay meanwhile.
    void client.invalidateQueries();
    await waitFor(() => expect(mock.mock.calls.slice(calls).some(([command]) => command === "rules_setup_review_list")).toBe(true));
    expect(rowTitles(screen.getByRole("region", { name: "To review" }))).toEqual(before);
    expect(screen.getByRole("button", { name: "Used by 8 tools · 4 need you" })).toBeInTheDocument();
    expect(await rulesTileSection()).toBeInTheDocument();
    expect(screen.queryByText("No rules yet")).toBeNull();
    expect(screen.queryByText("Wenlan is busy. Trying again…")).toBeNull();
  });

  it("UX-SKILL-19: a busy answer says nothing changed and leaves the row in place", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      if (command === "rules_setup_apply_personal_plan") throw new Error(BUSY);
      return owner(command, args, clear);
    };
    mount(false, fixture);
    const user = userEvent.setup();
    const list = await needList();
    await user.click(within(row(list, "An AI tool suggests rule changes")).getByRole("button", { name: "Apply" }));
    expect(await screen.findByText("Wenlan is busy, so nothing changed. Try again in a minute.")).toBeInTheDocument();
    expect(row(list, "An AI tool suggests rule changes")).toBeInTheDocument();
    expect(rowTitles(list)).toHaveLength(4);
  });
});

describe("UX-SKILL-25: one tap answers on the Rules and Skills pages", () => {
  it("UX-SKILL-16, UX-SKILL-25: a new skill says what Use in all tools changes before its buttons, then answers in one tap", async () => {
    const owner = createOwnerRulesFixture();
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => { release = resolve; });
    const fixture: Fixture = (command, args, clear) => owner(command, args, clear);
    mount(false, fixture, "skills");
    mock.mockImplementation(async (command, args) => {
      const request = (args as { request?: { action: string } } | undefined)?.request;
      if (command === "rules_setup_skill_review" && request?.action === "preview") await gate;
      return fixture(command, args as Record<string, unknown> | undefined, false);
    });
    const user = userEvent.setup();
    const skill = row(await skillList(), "New skill: Ship");
    // What it does, from its description, and where it came from.
    expect(skill).toHaveTextContent("Checks the branch, runs the tests, opens the PR.");
    expect(skill).not.toHaveTextContent("Stops if a test fails.");
    // Until what Use in all tools changes is known, no answer can be given.
    expect(within(skill).getByText("Checking what this changes…")).toBeInTheDocument();
    for (const name of ["Use in all tools", "Claude Code only", "Leave it out"]) expect(within(skill).getByRole("button", { name })).toBeDisabled();
    release();
    // Cursor keeps its own version of the skill: the shared one replaces it, and the row says so first.
    const replaces = await within(skill).findByText("Replaces Cursor’s own version of Ship");
    expect(within(skill).getByText(/^Use in all tools reaches Codex, GitHub Copilot CLI, Cursor, Gemini CLI, Antigravity, OpenCode, and Muse Code$/)).toBeInTheDocument();
    const all = within(skill).getByRole("button", { name: "Use in all tools" });
    expect(replaces.compareDocumentPosition(all) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // See changes shows the skill's own text, readable, with no diff marks or front matter.
    await user.click(within(skill).getByRole("button", { name: "See changes" }));
    const text = skill.querySelector(".rules-setup-plain-text")!;
    expect(text).toHaveTextContent("Check the branch is up to date.");
    expect(text).not.toHaveTextContent("1. Check the branch is up to date.");
    expect(text.textContent).not.toMatch(/^\+|---|description:/m);
    await user.click(all);
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_skill_review",
      { request: { id: "owner-ship", action: "accept", scope: { kind: "shared" }, token: "owner-ship-shared" } }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("UX-SKILL-16: with what Use in all tools changes unknown, it stays off and the other answers work", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      const request = (args as { request?: { action: string; scope?: { kind: string } } } | undefined)?.request;
      if (command === "rules_setup_skill_review" && request?.action === "preview" && request.scope?.kind === "shared") throw new Error("disk full");
      return owner(command, args, clear);
    };
    mount(false, fixture, "skills");
    const user = userEvent.setup();
    const skill = row(await skillList(), "New skill: Ship");
    expect(await within(skill).findByText("Couldn’t check what Use in all tools changes.")).toBeInTheDocument();
    expect(within(skill).getByRole("button", { name: "Use in all tools" })).toBeDisabled();
    // Kept in Claude Code it writes nothing, so it answers in one tap.
    await user.click(within(skill).getByRole("button", { name: "Claude Code only" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_skill_review",
      { request: { id: "owner-ship", action: "accept", scope: { kind: "tool", tool: "claude-code" }, token: "owner-ship-tool" } }));
  });

  it("UX-SKILL-16: Claude Code only that writes files lists them and asks once more before it saves", async () => {
    mount(false, createOwnerRulesFixture({ keepWrites: true }), "skills");
    const user = userEvent.setup();
    const skill = row(await skillList(), "New skill: Ship");
    await within(skill).findByText("Replaces Cursor’s own version of Ship");
    await user.click(within(skill).getByRole("button", { name: "Claude Code only" }));
    // What it writes shows first, and nothing is saved yet.
    const keep = await within(skill).findByRole("group", { name: "Claude Code only" });
    expect(keep).toHaveTextContent("This also changes:");
    expect(keep).toHaveTextContent("Claude Code: Update the copy. · 755 → 644");
    expect(mock).not.toHaveBeenCalledWith("rules_setup_skill_review", { request: expect.objectContaining({ action: "accept" }) });
    expect(within(skill).queryByRole("button", { name: "Use in all tools" })).toBeNull();
    // Cancel goes back to the answers; asking again and confirming saves it with that preview.
    await user.click(within(skill).getByRole("button", { name: "Cancel" }));
    expect(within(skill).queryByRole("group", { name: "Claude Code only" })).toBeNull();
    await user.click(within(skill).getByRole("button", { name: "Claude Code only" }));
    await within(skill).findByRole("group", { name: "Claude Code only" });
    await user.click(within(skill).getByRole("button", { name: "Claude Code only" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_skill_review",
      { request: { id: "owner-ship", action: "accept", scope: { kind: "tool", tool: "claude-code" }, token: "owner-ship-tool" } }));
  });

  it("UX-SKILL-16: a destination Wenlan can't write turns Use in all tools off and names the tool", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      const answer = owner(command, args, clear) as { status?: string; delivery?: object };
      const request = (args as { request?: { action: string; scope?: { kind: string } } } | undefined)?.request;
      if (command === "rules_setup_skill_review" && request?.action === "preview" && request.scope?.kind === "shared") {
        return { ...answer, delivery: { ...answer.delivery, blocked: [".cursor/skills/ship"] } };
      }
      return answer;
    };
    mount(false, fixture, "skills");
    const skill = row(await skillList(), "New skill: Ship");
    expect(await within(skill).findByText("Use in all tools is off: Wenlan can’t write to Cursor’s skills folder.")).toBeInTheDocument();
    expect(within(skill).queryByText(/Couldn’t check/)).toBeNull();
    expect(within(skill).getByRole("button", { name: "Use in all tools" })).toBeDisabled();
    expect(within(skill).getByRole("button", { name: "Claude Code only" })).toBeEnabled();
  });

  it("UX-SKILL-53: a tool keeping its own, different copy says so and what is left to do", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      const answer = owner(command, args, clear) as { status?: string; delivery?: object };
      const request = (args as { request?: { action: string; scope?: { kind: string } } } | undefined)?.request;
      if (command === "rules_setup_skill_review" && request?.action === "preview" && request.scope?.kind === "shared") {
        return { ...answer, delivery: { ...answer.delivery, blocked: [".cursor/skills/ship"], blocked_own_copy: [".cursor/skills/ship"] } };
      }
      return answer;
    };
    mount(false, fixture, "skills");
    const skill = row(await skillList(), "New skill: Ship");
    expect(await within(skill).findByText("Use in all tools is off: Cursor keeps its own, different Ship. Keep this one where it is, or leave it out.")).toBeInTheDocument();
    expect(within(skill).getByRole("button", { name: "Claude Code only" })).toBeEnabled();
  });

  it("UX-SKILL-16: an answer refused because the skill changed says so and checks again", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      const request = (args as { request?: { action: string } } | undefined)?.request;
      if (command === "rules_setup_skill_review" && request?.action === "accept") {
        throw new Error(`HTTP POST /api/rules/setup/skills/review returned 409 Conflict: ${JSON.stringify({ error: "The skill delivery changed or hasn't been previewed. Review it again before accepting." })}`);
      }
      return owner(command, args, clear);
    };
    mount(false, fixture, "skills");
    const user = userEvent.setup();
    const skill = row(await skillList(), "New skill: Ship");
    await within(skill).findByText("Replaces Cursor’s own version of Ship");
    const previews = () => mock.mock.calls.filter(([command, args]) => command === "rules_setup_skill_review"
      && (args as { request: { action: string; scope?: { kind: string } } }).request.scope?.kind === "shared"
      && (args as { request: { action: string } }).request.action === "preview").length;
    const before = previews();
    await user.click(within(skill).getByRole("button", { name: "Use in all tools" }));
    expect(await within(skill).findByRole("alert")).toHaveTextContent("This changed. Check it again.");
    await waitFor(() => expect(previews()).toBeGreaterThan(before));
  });

  it("UX-SKILL-16: answering another row checks again what Use in all tools changes", async () => {
    mount(false, createOwnerRulesFixture(), "skills");
    const user = userEvent.setup();
    const list = await skillList();
    const skill = row(list, "New skill: Ship");
    await within(skill).findByText("Replaces Cursor’s own version of Ship");
    const previews = () => mock.mock.calls.filter(([command, args]) => command === "rules_setup_skill_review"
      && (args as { request: { action: string } }).request.action === "preview").length;
    const before = previews();
    const updates = row(list, "3 skills have new versions");
    await user.click(within(updates).getByRole("button", { name: "Review" }));
    await user.click(within(updates).getByRole("button", { name: "Skip this version of acpx" }));
    await waitFor(() => expect(previews()).toBeGreaterThan(before));
  });

  it("UX-SKILL-30, UX-SKILL-25: a deleted rules file is put back or left in one tap on its row", async () => {
    mount();
    const user = userEvent.setup();
    const list = await needList();
    const removed = row(list, "Put back Muse Code’s missing rules file");
    expect(removed).toHaveTextContent("If you leave it, Muse Code gets no rules.");
    await user.click(within(removed).getByRole("button", { name: "Put it back" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_review", { decision: { id: "owner-muse-gone", action: "revert" } }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await waitFor(() => expect(list.querySelector('[data-row="item:owner-muse-gone"]')).toBeNull());
  });

  it("UX-SKILL-25: a move of up to three rules names them on its row and moves them in one tap", async () => {
    mount();
    const user = userEvent.setup();
    const move = row(await needList(), "Move 2 rules from pages to every tool");
    expect([...move.querySelectorAll(".rules-need-rules li")].map((item) => item.textContent)).toEqual(["Page rule one.", "Page rule two."]);
    expect(within(move).queryByRole("button", { name: /See the/ })).toBeNull();
    await user.click(within(move).getByRole("button", { name: "Move them" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_apply_personal_plan", expect.objectContaining({ planId: "owner-move" })));
  });

  it("UX-SKILL-1: each Space tile shows its rules, rendered as Markdown", async () => {
    const owner = createOwnerRulesFixture();
    mount(false, (command, args, clear) => {
      const answer = owner(command, args, clear);
      if (command !== "list_space_rules_suggestions") return answer;
      return (answer as import("../../../lib/tauri").SpaceRulesSuggestion[]).map((space) => space.space_name === "writing"
        ? { ...space, lines: space.lines.map((line, index) => index === 0 ? { ...line, text: "Keep **each answer** short and plain." } : line) } : space);
    });
    const user = userEvent.setup();
    const spaces = row(await needList(), "New rules from your pages");
    await user.click(within(spaces).getByRole("button", { name: "Go through them" }));
    const writing = within(spaces).getByText("writing", { selector: ".skills-tile-title" }).closest("li")!;
    expect(writing).toHaveTextContent("18 rules from 2 pages");
    expect(writing).toHaveTextContent("Keep each answer short and plain.");
    expect(within(writing).getAllByText("Every Space").length).toBeGreaterThan(0);
    expect(within(writing).getByText("Read it aloud once.")).toBeInTheDocument();
    expect(within(writing).getByText("each answer").tagName).toBe("STRONG");
    expect(writing).not.toHaveTextContent("**");
  });

  it("UX-SKILL-1: after one Space's Accept the Spaces are read again, and only that Space's card goes", async () => {
    const owner = createOwnerRulesFixture();
    let accepted = false;
    mount(false, (command, args, clear) => {
      if (command === "accept_space_rules") accepted = true;
      const answer = owner(command, args, clear);
      if (command === "list_space_rules_suggestions" && accepted) return (answer as { space_id: string }[]).filter((space) => space.space_id !== "space-writing");
      return answer;
    });
    const user = userEvent.setup();
    const list = await needList();
    const spaces = row(list, "New rules from your pages");
    await user.click(within(spaces).getByRole("button", { name: "Go through them" }));
    const writing = within(spaces).getByText("writing", { selector: ".skills-tile-title" }).closest("li")!;
    await user.click(within(writing).getByRole("button", { name: "Accept the rules for writing" }));
    await waitFor(() => expect(within(spaces).queryByText("writing", { selector: ".skills-tile-title" })).toBeNull());
    expect(within(list).getAllByText(/New rules from your pages/).length).toBeGreaterThan(0);
    expect(within(spaces).getAllByRole("listitem")).toHaveLength(19);
  });


  it("UX-SKILL-52: a rule tile whose rules Wenlan took out of the tools says so, and stays listed and counted", async () => {
    const owner = createOwnerRulesFixture();
    mount(false, (command, args, clear) => {
      const answer = owner(command, args, clear);
      if (command !== "rules_setup_review_list") return answer;
      return { ...(answer as object), applied: [{ id: "c1", kind: "taken_out", count: 1, at: 1, texts: [1, 2, 3, 4, 5, 6].map((n) => (n === 2 ? "working together: RULE 2" : `Working together: rule ${n}.`)) }] };
    });
    const store = await screen.findByRole("region", { name: /rules/i }).catch(() => document.body);
    const tile = (await within(store).findByText("Working together", { selector: ".skills-tile-title" })).closest("li")!;
    await waitFor(() => expect(within(tile).getByText("Not sent to your tools")).toBeInTheDocument());
    expect(tile).toHaveTextContent("6 rules");
    // Only a tile all of whose rules were taken out is marked.
    expect(screen.getAllByTestId("rule-not-sent")).toHaveLength(1);
  });

  it("UX-SKILL-52: a Space tile says which of its rules were taken out of the tools (all, some, none, undone)", () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const page = (id: string, content: string) => ({ id, title: `How I work — ${id}`, content, space: null }) as unknown as Page;
    const applied = [
      { id: "c1", kind: "taken_out", count: 3, at: 1, texts: ["Cite the source.", "Keep it short", "Plain words."] },
      { id: "c2", kind: "taken_out", count: 1, at: 2, waiting: true, texts: ["Never sent: held back."] },
    ];
    const spaces = [
      ["research", "- Cite the source.\n- Keep it short!"],
      ["writing", "- Plain words.\n- Use active voice."],
      ["design", "- Use a grid."],
      ["held", "- Never sent: held back."],
    ] as const;
    render(<QueryClientProvider client={client}><RulesStoreList onOpen={() => {}} showStore={false} pages={[]} applied={applied as never}
      spacePages={spaces.map(([space, body]) => ({ page: page(space, body), label: space, space }))} openPage={() => {}} openMenu={() => {}} /></QueryClientProvider>);
    const tile = (id: string) => document.querySelector<HTMLElement>(`[data-page-id="${id}"]`)!;
    expect(within(tile("research")).getByText("Not sent to your tools")).toBeInTheDocument();
    expect(within(tile("writing")).getByText("1 not sent to your tools")).toBeInTheDocument();
    expect(within(tile("design")).queryByText(/not sent/i)).toBeNull();
    expect(within(tile("held")).queryByText(/not sent/i)).toBeNull();
  });

  it("UX-SKILL-51: rules still held back after 7 days keep the tile's mark, which brings back their Undo", async () => {
    const owner = createOwnerRulesFixture();
    let undone = false;
    mount(false, (command, args, clear) => {
      if (command === "rules_applied_undo") {
        undone = true;
        return { id: args?.id, kind: "taken_out", count: 6 };
      }
      const answer = owner(command, args, clear);
      if (command !== "rules_setup_review_list" || undone) return answer;
      return { ...(answer as object), held_back: [{ id: "old", kind: "taken_out", count: 6, at: 1, texts: [1, 2, 3, 4, 5, 6].map((n) => `Working together: rule ${n}.`) }] };
    });
    const user = userEvent.setup();
    const mark = await screen.findByRole("button", { name: "Not sent to your tools" });
    const sentence = "Wenlan stopped sending 6 rules that weren't your own words";
    // It was news once: the line stays away until the mark is pressed.
    expect(screen.queryByText(sentence)).toBeNull();
    await user.click(mark);
    await user.click(within((await screen.findByText(sentence)).closest("p")!).getByRole("button", { name: "Undo" }));
    expect(mock).toHaveBeenCalledWith("rules_applied_undo", { id: "old" });
    await waitFor(() => expect(screen.queryByTestId("rule-not-sent")).toBeNull());
    expect(screen.queryByText(sentence)).toBeNull();
  });

  it("UX-SKILL-1: Accept all says which Space it is on while it runs", async () => {
    const owner = createOwnerRulesFixture();
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => { release = resolve; });
    mount(false, owner);
    mock.mockImplementation(async (command, args) => {
      if (command === "accept_space_rules") await gate;
      return owner(command, args as Record<string, unknown> | undefined, false);
    });
    const user = userEvent.setup();
    const spaces = row(await needList(), "New rules from your pages");
    await user.click(within(spaces).getByRole("button", { name: "Accept all" }));
    expect(await within(spaces).findByText("Accepting 1 of 20…")).toBeInTheDocument();
    release();
    await waitFor(() => expect(within(spaces).queryByText(/^Accepting /)).toBeNull());
  });
});

describe("UX-SKILL-19: a read that is busy or failed", () => {
  it("UX-SKILL-19: a busy Spaces read marks only the Spaces row; the rest of the list shows", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      if (command === "list_space_rules_suggestions") throw new Error(BUSY);
      return owner(command, args, clear);
    };
    mount(false, fixture);
    const list = await screen.findByRole("region", { name: "To review" });
    await waitFor(() => expect(rowTitles(list)).toContain("Spaces with rules from your pages"));
    expect(rowTitles(list)).toEqual(["An AI tool suggests rule changes", "Put back Muse Code’s missing rules file",
      "Spaces with rules from your pages", "Move 2 rules from pages to every tool"]);
    expect(row(list, "Spaces with rules from your pages")).toHaveTextContent("Wenlan is busy. Trying again…");
    // The pill counts what waits for an answer; the Spaces aren't known yet.
    expect(screen.getByRole("button", { name: "Used by 8 tools · 3 need you" })).toBeInTheDocument();
  });

  it("UX-SKILL-19: a status refresh that fails says so, and the pill and Sync now don't act on it", async () => {
    const owner = createOwnerRulesFixture();
    let broken = false;
    const fixture: Fixture = (command, args, clear) => {
      if (broken && command === "rules_setup_status") throw new Error("connection refused");
      const answer = owner(command, args, clear);
      return command === "rules_setup_status" ? { ...(answer as object), sync_needed: true } : answer;
    };
    const { client } = mount(false, fixture);
    await needList();
    expect(await screen.findByRole("button", { name: "Sync now" })).toBeInTheDocument();
    expect(screen.getByText("4 need you")).toBeInTheDocument();
    broken = true;
    await client.invalidateQueries({ queryKey: ["rules-setup-status"] });
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t refresh. This may be out of date.");
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
    expect(screen.queryByText("4 need you")).toBeNull();
    // Try again reads it once more.
    broken = false;
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("button", { name: "Sync now" })).toBeInTheDocument();
  });

  it("UX-SKILL-19: a review list refresh that fails shows its error, not the old rows", async () => {
    const owner = createOwnerRulesFixture();
    let broken = false;
    const fixture: Fixture = (command, args, clear) => {
      if (broken && command === "rules_setup_review_list") throw new Error("connection refused");
      return owner(command, args, clear);
    };
    const { client } = mount(false, fixture);
    const list = await needList();
    expect(rowTitles(list)).toHaveLength(4);
    broken = true;
    await client.invalidateQueries({ queryKey: ["rules-setup-review"] });
    expect(await screen.findByText("Could not load changes to review.")).toBeInTheDocument();
    // What doesn't come from that list still shows.
    expect(rowTitles(screen.getByRole("region", { name: "To review" }))).toEqual(["New rules from your pages"]);
  });

  it("UX-SKILL-19: busy retries stop after about two minutes", () => {
    const busy = new Error(BUSY);
    let waited = 0;
    let tries = 0;
    while (BUSY_RETRY.retry(tries, busy)) waited += BUSY_RETRY.retryDelay(tries++);
    expect(waited).toBe(120_000);
    expect(BUSY_RETRY.retry(0, new Error("disk full"))).toBe(false);
    expect(readHealth({ data: undefined, error: busy, failureReason: busy, isError: true, isFetching: false })).toBe("stillBusy");
    expect(readHealth({ data: {}, error: busy, failureReason: busy, isError: true, isFetching: false })).toBe("ok");
    expect(readHealth({ data: {}, error: new Error("x"), failureReason: null, isError: true, isFetching: false })).toBe("failed");
    expect(readHealth({ data: undefined, error: null, failureReason: busy, isError: false, isFetching: true })).toBe("busy");
  });

  it("UX-SKILL-19: still busy after that says so and offers Try again", async () => {
    const retry = vi.fn();
    render(<RulesReadState health="stillBusy" retry={retry} failed="" />);
    expect(screen.getByRole("status")).toHaveTextContent("Wenlan is still busy. Try again in a minute.");
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(retry).toHaveBeenCalledOnce();
  });

  it("UX-SKILL-1: Accept all that meets busy partway says so in its words", async () => {
    const owner = createOwnerRulesFixture();
    let accepted = 0;
    const fixture: Fixture = (command, args, clear) => {
      if (command === "accept_space_rules" && ++accepted > 3) throw new Error(BUSY);
      return owner(command, args, clear);
    };
    mount(false, fixture);
    const user = userEvent.setup();
    const spaces = row(await needList(), "New rules from your pages");
    await user.click(within(spaces).getByRole("button", { name: "Accept all" }));
    expect(await within(spaces).findByRole("alert")).toHaveTextContent("Accepted 3 of 20. Wenlan got busy; try the rest in a minute.");
  });
});

describe("UX-SKILL-19, UX-SKILL-25: loading and answered rows", () => {
  /** A fixture whose `command` answers only after `release()`. */
  function gated(command: string, base: Fixture = createOwnerRulesFixture(), change: (answer: unknown) => unknown = (answer) => answer) {
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => { release = resolve; });
    const fixture: Fixture = (name, args, clear) => {
      const answer = base(name, args, clear);
      return name === command ? gate.then(() => change(answer)) : answer;
    };
    return { fixture, release: () => release() };
  }

  it("UX-SKILL-19: a slow first load shows a quiet line and never No rules yet before the rules arrive", async () => {
    const { fixture, release } = gated("rules_setup_status");
    mount(false, fixture);
    expect(await screen.findByText("Loading rules…")).toBeInTheDocument();
    // Pages have loaded by now; the rules have not, so nothing claims there are none.
    await waitFor(() => expect(mock).toHaveBeenCalledWith("list_pages_explicit_browse", expect.anything()));
    expect(screen.queryByText("No rules yet")).toBeNull();
    expect(screen.queryByRole("button", { name: /^Used by/ })).toBeNull();
    release();
    await needList();
    expect(await rulesTileSection()).toBeInTheDocument();
    expect(screen.queryByText("Loading rules…")).toBeNull();
    expect(screen.queryByText("No rules yet")).toBeNull();
  });

  it("UX-SKILL-19: the rules list waits for its own read with the same quiet line", async () => {
    const { fixture, release } = gated("rules_setup_personal_overview");
    mount(false, fixture);
    await needList();
    expect(screen.getByText("Loading rules…")).toBeInTheDocument();
    expect(screen.queryByText("No rules yet")).toBeNull();
    release();
    expect(await rulesTileSection()).toBeInTheDocument();
  });

  it("UX-SKILL-19: No rules yet shows only once the read has answered with nothing", async () => {
    const owner = createOwnerRulesFixture();
    const empty: Fixture = (command, args, clear) => {
      if (command === "list_pages" || command === "list_pages_explicit_browse" || command === "list_space_rules_suggestions") return [];
      if (command === "get_skills_from_library_enabled") return false;
      return owner(command, args, clear);
    };
    const { fixture, release } = gated("rules_setup_status", empty, (answer) => ({ ...(answer as object), enabled: false }));
    mount(false, fixture);
    expect(await screen.findByText("Loading rules…")).toBeInTheDocument();
    expect(screen.queryByText("No rules yet")).toBeNull();
    release();
    expect(await screen.findByText("No rules yet")).toBeInTheDocument();
    expect(screen.queryByText("Loading rules…")).toBeNull();
  });

  it("UX-SKILL-25: Apply takes its row and the card it puts back off the list at once, before the list is read again", async () => {
    const owner = createOwnerRulesFixture();
    let hold: Promise<void> | null = null;
    const fixture: Fixture = (command, args, clear) => {
      const answer = owner(command, args, clear);
      // After the answer, the next read of the list is slow.
      return command === "rules_setup_review_list" && hold ? hold.then(() => answer) : answer;
    };
    mount(false, fixture);
    const user = userEvent.setup();
    const list = await needList();
    expect(rowTitles(list)).toHaveLength(4);
    let release: () => void = () => {};
    hold = new Promise<void>((resolve) => { release = resolve; });
    await user.click(within(row(list, "An AI tool suggests rule changes")).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(rowTitles(list)).not.toContain("An AI tool suggests rule changes"));
    expect(list.querySelector('[data-row="item:owner-codex-gone"]')).toBeNull();
    expect(screen.getByRole("button", { name: "Used by 8 tools · 3 need you" })).toBeInTheDocument();
    release();
    // Move them leaves at once too.
    hold = new Promise<void>((resolve) => { release = resolve; });
    await user.click(within(row(list, "Move 2 rules from pages to every tool")).getByRole("button", { name: "Move them" }));
    await waitFor(() => expect(rowTitles(list)).not.toContain("Move 2 rules from pages to every tool"));
    release();
  });

  it("UX-SKILL-16: a saved skill's row leaves at once and checks the old proposal no more", async () => {
    const owner = createOwnerRulesFixture();
    let saved = false;
    const fixture: Fixture = (command, args, clear) => {
      const request = (args as { request?: { action: string } } | undefined)?.request;
      // The daemon no longer knows an answered proposal.
      if (command === "rules_setup_skill_review" && saved && request?.action === "preview") throw new Error("no such proposal");
      const answer = owner(command, args, clear);
      if (command === "rules_setup_skill_review" && request?.action === "accept") saved = true;
      return answer;
    };
    mount(false, fixture, "skills");
    const user = userEvent.setup();
    const list = await skillList();
    const skill = row(list, "New skill: Ship");
    await within(skill).findByText("Replaces Cursor’s own version of Ship");
    await user.click(within(skill).getByRole("button", { name: "Use in all tools" }));
    expect(await within(list).findByText("Saved the skill Ship.")).toBeInTheDocument();
    expect(rowTitles(list)).not.toContain("New skill: Ship");
    const previews = () => mock.mock.calls.filter(([command, args]) => command === "rules_setup_skill_review"
      && (args as { request: { action: string } }).request.action === "preview").length;
    const after = previews();
    // Another answer refreshes the page; the answered proposal is not checked again, and no error shows.
    const updates = row(list, "3 skills have new versions");
    await user.click(within(updates).getByRole("button", { name: "Review" }));
    await user.click(within(updates).getByRole("button", { name: "Skip this version of acpx" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_dismiss_update", { id: "owner-update-acpx" }));
    await waitFor(() => expect(mock.mock.calls.filter(([command]) => command === "rules_setup_review_list").length).toBeGreaterThan(1));
    expect(previews()).toBe(after);
    expect(screen.queryByText(/Couldn’t check/u)).toBeNull();
  });
});

describe("UX-RULE-SHARE-1, UX-RULE-SHARE-2: the team owner shares a rule from its tile", () => {
  const HOST = { team: { id: "t", name: "Fixture team" }, members: [], spaces: ["Roadmap"], listening: "127.0.0.1:7879" };
  const TEAM_TEXT = "## Shared practice\n\n- Review changes.\n";
  /** The personal Delegation group as its tile shows it, shared as is. */
  const DELEGATION_TEXT = Array.from({ length: 8 }, (_, index) => `- Delegation: rule ${index + 1}.`).join("\n");
  const DELEGATION = `## Delegation\n\n${DELEGATION_TEXT}\n`;
  /** The owner's own Delegation tile, and the team's tile of that name. */
  const OWN_DELEGATION = /^Delegation(?!.*Team:)/;
  const TEAM_DELEGATION = /^Delegation.*Fixture team/;
  const hosting = (pages: { space: string; markdown: string; head?: string; unreadable?: boolean; replacing?: TeamRuleReplace[] }[], answer: (command: string, args?: Record<string, unknown>) => unknown = () => undefined, status: object = HOST): Fixture => {
    const owner = createOwnerRulesFixture();
    const scopes = pages.map((scope) => ({ ...scope, head: scope.head ?? null }));
    return (command, args, clear) => {
      if (command === "team_status") return status;
      if (command === "team_rules_shared") return { team: "Fixture team", scopes };
      const answered = answer(command, args);
      if (answered !== undefined) return answered;
      if (command === "team_rules_share" || command === "team_rules_unshare") return { space: args?.space, accepted: true };
      return owner(command, args, clear);
    };
  };
  const refusal = (code: string, error: string) => {
    throw new Error(`HTTP POST /api/team/rules/share returned 409: ${JSON.stringify({ error, code })}`);
  };

  /** The Rules list, and a rule tile opened as a tab in its place, as the
   *  app's tab strip does; "Back" returns to the list. */
  function RulesWithTabs() {
    const [open, setOpen] = useState<{ key: string; title: string } | null>(null);
    const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn() };
    return open
      ? <><button type="button" onClick={() => setOpen(null)}>Back</button><RuleTabView tileKey={open.key} title={open.title} onBackToList={() => setOpen(null)} /></>
      : <SectionListPage section="rules" {...handlers} onOpenRule={(key, title) => setOpen({ key, title })} />;
  }
  const mountTabs = (fixture: Fixture) => {
    mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(HELD_SKILLS_KEY, OWNER_SKILLS);
    render(<QueryClientProvider client={client}><RulesWithTabs /></QueryClientProvider>);
    return client;
  };
  /** Opens a tile as its tab and returns the tab, once its rule shows. */
  const openTile = async (section: HTMLElement, name: string | RegExp) => {
    await userEvent.click(await within(section).findByRole("button", { name }));
    const title = await screen.findByRole("heading", { level: 1 });
    return title.closest<HTMLElement>(".tile-tab")!;
  };
  /** Back from a tab to the list, once its tiles show. */
  const backToList = async () => {
    await userEvent.click(screen.getByRole("button", { name: "Back" }));
    return rulesTileSection();
  };
  const tileTags = (section: HTMLElement) => [...section.querySelectorAll(".skills-tile-tag")].map((tag) => tag.textContent);

  beforeEach(() => setConfirmPresenter(async () => true));
  afterEach(() => setConfirmPresenter());

  /** The host's team page with `Shared practice`, whose lock the fixture keeps as the daemon would. */
  const lockable = (refuse?: (command: string) => void) => {
    let locked: { heading: string; reason: "safety" | "permissions"; by: string; at: string }[] = [];
    let head = 1;
    const base = hosting([]);
    const fixture: Fixture = (command, args, clear) => {
      if (command === "team_rules_shared") return { team: "Fixture team", scopes: [{ space: "everyone", markdown: TEAM_TEXT, head: `head-${head}`, locked }] };
      if (command === "team_rules_lock" || command === "team_rules_unlock") refuse?.(command);
      if (command === "team_rules_lock") {
        locked = [{ heading: String(args?.heading), reason: args?.reason as "safety" | "permissions", by: "Sam", at: "2026-12-11T09:00:00Z" }];
        return { space: args?.space, heading: args?.heading, locked: true, reason: args?.reason, at: "2026-12-11T09:00:00Z",
          ...(args?.reason === "permissions" ? { note: "Older Wenlan versions receive it as an ordinary rule." } : {}) };
      }
      if (command === "team_rules_unlock") {
        const was = locked[0]?.reason;
        locked = [];
        return { space: args?.space, heading: args?.heading, locked: false, was };
      }
      return base(command, args, clear);
    };
    return { fixture, bump: () => { head += 1; } };
  };

  it("UX-RULE-SHARE-8: the owner locks a team rule for a reason from its tab, the tile says Locked, and Undo, or Unlock once the notice is closed, takes it off", async () => {
    mountTabs(lockable().fixture);
    const section = await rulesTileSection();
    await within(section).findByRole("button", { name: /^Shared practice/ });
    const tab = await openTile(section, /^Shared practice/);
    expect(within(tab).getByRole("button", { name: "Remove from team" })).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("button", { name: "Lock…" }));
    const dialog = screen.getByRole("dialog", { name: "Lock “Shared practice” for Fixture team" });
    expect(dialog).toHaveTextContent("A locked rule stays on for every teammate and wins over their own rules.");
    // The question shows the text the lock covers.
    expect(within(dialog).getByRole("group", { name: "The rule to lock" })).toHaveTextContent("Review changes.");
    // The reason is the person's choice: Lock waits for it.
    expect(within(dialog).getByRole("button", { name: "Lock" })).toBeDisabled();
    await userEvent.click(within(dialog).getByRole("radio", { name: "For safety" }));
    await userEvent.click(within(dialog).getByRole("button", { name: "Lock" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_lock", { space: "everyone", heading: "Shared practice", reason: "safety", head: "head-1", team: null, undo: "" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await within(tab).findByText("Locked “Shared practice” for safety. Teammates get it at their next sync.")).toHaveAttribute("role", "status");
    await waitFor(() => expect(tileTags(tab)).toContain("Locked · safety"));
    expect(within(tab).getByText(/^Sam locked this rule for Fixture team on Dec 11, 2026, for safety\. It stays on for every teammate, even with the team’s rules off, and wins over their own rules\./)).toBeInTheDocument();
    // A locked rule is not taken off the team from here: it is unlocked first.
    expect(within(tab).queryByRole("button", { name: "Remove from team" })).toBeNull();
    // Right after the lock, Undo is the one control that takes it off: Unlock would do the same.
    expect(within(tab).queryByRole("button", { name: "Unlock" })).toBeNull();
    await userEvent.click(within(tab).getByRole("button", { name: "Undo locking “Shared practice”" }));
    // Undo names the lock it set, so the team server refuses it if someone changed the lock since.
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unlock", { space: "everyone", heading: "Shared practice", team: null, undo: "2026-12-11T09:00:00Z", copies: [] }));
    expect(await within(tab).findByRole("button", { name: "Lock…" })).toBeInTheDocument();
    expect(tileTags(tab)).not.toContain("Locked · safety");
    // Locked again for permissions, then Unlock: it says so, and its Undo locks it again as it was.
    await userEvent.click(within(tab).getByRole("button", { name: "Lock…" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("radio", { name: "For permissions" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Lock" }));
    // The team server's note on older versions stays in what the tab says.
    expect(await within(tab).findByText(/Teammates get it at their next sync\. Older Wenlan versions receive it as an ordinary rule\.$/)).toHaveAttribute("role", "status");
    // With the notice closed, Unlock is back.
    await userEvent.click(within(tab).getByRole("button", { name: "Close this message" }));
    await userEvent.click(await within(tab).findByRole("button", { name: "Unlock" }));
    expect(await within(tab).findByText("Unlocked “Shared practice”. It stays a team rule, and each teammate’s own rules win over it again.")).toHaveAttribute("role", "status");
    mock.mockClear();
    await userEvent.click(within(tab).getByRole("button", { name: "Undo unlocking “Shared practice”" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_lock", { space: "everyone", heading: "Shared practice", reason: "permissions", head: "head-1", team: null, undo: "" }));
    const list = await backToList();
    const tile = await within(list).findByRole("button", { name: /^Shared practice/ });
    expect(tileTags(tile)).toEqual(["Team: Fixture team", "Locked · permissions"]);
  });

  /** A short one-line rule just before another: two headings, so two tiles on a team's page. */
  const SAFETY = "## Safety\n\nNever force push\n\n";
  const lockOf = (heading: string, reason: "safety" | "permissions", by = "Sam") => ({ heading, reason, by, at: "2026-12-11T09:00:00Z" });
  /** The host's team-wide page as given, with whatever locks it lists. */
  const teamPage = (scope: { markdown: string; locked?: object[]; inactive?: object[] }): Fixture => {
    const base = hosting([]);
    return (command, args, clear) => {
      if (command === "team_rules_shared") return { team: "Fixture team", scopes: [{ space: "everyone", head: "head-1", ...scope }] };
      if (command === "team_rules_unlock") return { space: args?.space, heading: args?.heading, locked: false };
      return base(command, args, clear);
    };
  };
  const OWN_SAFETY = /^Safety(?!.*Team:)/;
  const TEAM_SAFETY = /^Safety.*Fixture team/;
  /** The owner's own rules with that short Safety just before Delegation. */
  const withOwnSafety = (fixture: (command: string, args: Record<string, unknown> | undefined, clear: boolean) => unknown): Fixture => (async (command: string, args: Record<string, unknown> | undefined, clear: boolean) => {
    const value = await fixture(command, args, clear);
    if (command !== "rules_setup_personal_overview") return value;
    const overview = value as { shared: string };
    return { ...overview, shared: overview.shared.replace("## Delegation\n", `${SAFETY}## Delegation\n`) };
  }) as unknown as Fixture;

  it("UX-RULE-SHARE-8: a short one-line rule and the rule after it are two team tiles, each with its own text, Locked tag and Lock or Unlock", async () => {
    mountTabs(teamPage({ markdown: `${SAFETY}# Ask first\n<!-- checked by Amy -->\n\n${TEAM_TEXT}\n# Also require two reviewers\n<!-- sent to every tool -->\n`, locked: [lockOf("Safety", "safety")] }));
    let section = await rulesTileSection();
    const safetyTile = await within(section).findByRole("button", { name: TEAM_SAFETY });
    const practiceTile = within(section).getByRole("button", { name: /^Shared practice/ });
    expect(tileTags(safetyTile)).toEqual(["Team: Fixture team", "Locked · safety"]);
    expect(tileTags(practiceTile)).toEqual(["Team: Fixture team"]);
    expect(practiceTile).not.toHaveTextContent("Never force push");
    // The unlocked rule's tab: only its own text, its own Lock and Remove, and nothing of the lock beside it.
    let tab = await openTile(section, /^Shared practice/);
    expect(tab).toHaveTextContent("Review changes.");
    expect(tab).not.toHaveTextContent("Never force push");
    expect(tab).not.toHaveTextContent("locked this rule");
    expect(tileTags(tab)).toEqual(["Team: Fixture team"]);
    expect(within(tab).getByRole("button", { name: "Remove from team" })).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("button", { name: "Lock…" }));
    const dialog = screen.getByRole("dialog", { name: "Lock “Shared practice” for Fixture team" });
    const text = within(dialog).getByRole("group", { name: "The rule to lock" });
    expect(text).toHaveTextContent("Review changes.");
    // Everything the lock covers is shown, a `#` line the tile leaves out included.
    expect(text).toHaveTextContent("Also require two reviewers");
    // A comment teammates receive in their tools' files is shown as its plain text.
    expect(text).toHaveTextContent("<!-- sent to every tool -->");
    expect(text).not.toHaveTextContent("Never force push");
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    // The locked one's tab: its one line, who locked it, Unlock, and no Remove until then.
    section = await backToList();
    tab = await openTile(section, TEAM_SAFETY);
    expect(tab).toHaveTextContent("Never force push");
    // Under the lock the tab shows all the lock covers, as the question would.
    expect(tab).toHaveTextContent("Ask first");
    expect(tab).toHaveTextContent("<!-- checked by Amy -->");
    expect(tab).not.toHaveTextContent("Review changes.");
    expect(tileTags(tab)).toEqual(["Team: Fixture team", "Locked · safety"]);
    expect(within(tab).getByText(/^Sam locked this rule for Fixture team on Dec 11, 2026, for safety\./)).toBeInTheDocument();
    expect(within(tab).queryByRole("button", { name: "Remove from team" })).toBeNull();
    expect(within(tab).queryByRole("button", { name: "Lock…" })).toBeNull();
    await userEvent.click(within(tab).getByRole("button", { name: "Unlock" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unlock", { space: "everyone", heading: "Safety", team: null, undo: "2026-12-11T09:00:00Z", copies: [] }));
  });

  it("UX-RULE-SHARE-8: two neighbours locked for different reasons each say their own, and text under no heading has no lock", async () => {
    mountTabs(teamPage({ markdown: `- Lead line.\n\n${SAFETY}${TEAM_TEXT}`, locked: [lockOf("Safety", "safety"), lockOf("Shared practice", "permissions", "Bo")] }));
    let section = await rulesTileSection();
    expect(tileTags(await within(section).findByRole("button", { name: TEAM_SAFETY }))).toEqual(["Team: Fixture team", "Locked · safety"]);
    expect(tileTags(within(section).getByRole("button", { name: /^Shared practice/ }))).toEqual(["Team: Fixture team", "Locked · permissions"]);
    let tab = await openTile(section, /^Shared practice/);
    expect(within(tab).getByText(/^Bo locked this rule for Fixture team on Dec 11, 2026, for permissions\./)).toBeInTheDocument();
    expect(tab).not.toHaveTextContent("for safety");
    // The text before the first heading is its own tile, with nothing to lock or remove.
    section = await backToList();
    const general = within(section).getByRole("button", { name: /^General.*Fixture team/ });
    expect(tileTags(general)).toEqual(["Team: Fixture team"]);
    tab = await openTile(section, /^General.*Fixture team/);
    expect(tab).toHaveTextContent("Lead line.");
    expect(tab).not.toHaveTextContent("Never force push");
    await waitFor(() => expect(mock.mock.calls.some(([command]) => command === "rules_setup_personal_overview")).toBe(true));
    expect(within(tab).queryByRole("button", { name: "Lock…" })).toBeNull();
    expect(within(tab).queryByRole("button", { name: "Unlock" })).toBeNull();
  });

  it("UX-RULE-SHARE-8: a lock that does not hold says Lock inactive with what to fix, shows no Locked tag, and can still be unlocked", async () => {
    mountTabs(teamPage({ markdown: `${SAFETY}${TEAM_TEXT}`, inactive: [lockOf("Safety", "safety")] }));
    let section = await rulesTileSection();
    expect(tileTags(await within(section).findByRole("button", { name: TEAM_SAFETY }))).toEqual(["Team: Fixture team", "Lock inactive"]);
    let tab = await openTile(section, TEAM_SAFETY);
    expect(within(tab).getByText("Lock inactive. Teammates receive this as an ordinary rule. Fix the headings or close the open code block.")).toBeInTheDocument();
    expect(tileTags(tab)).toEqual(["Team: Fixture team", "Lock inactive"]);
    expect(tab).not.toHaveTextContent("locked this rule");
    expect(within(tab).queryByRole("button", { name: "Lock…" })).toBeNull();
    // Taking it off the team would be refused while the lock is kept: only Unlock is offered, with no Undo after.
    await waitFor(() => expect(mock.mock.calls.some(([command]) => command === "rules_setup_personal_overview")).toBe(true));
    expect(within(tab).queryByRole("button", { name: "Remove from team" })).toBeNull();
    await userEvent.click(within(tab).getByRole("button", { name: "Unlock" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unlock", { space: "everyone", heading: "Safety", team: null, undo: "2026-12-11T09:00:00Z", copies: [] }));
    expect(await within(tab).findByText(/^Unlocked “Safety”\./)).toBeInTheDocument();
    expect(within(tab).queryByRole("button", { name: /^Undo/ })).toBeNull();
    // Its neighbour says nothing of it.
    section = await backToList();
    tab = await openTile(section, /^Shared practice/);
    expect(tab).not.toHaveTextContent("Lock inactive");
    expect(within(tab).getByRole("button", { name: "Lock…" })).toBeInTheDocument();
    for (const language of ["zh-Hans", "zh-Hant"]) expect(i18n.getResource(language, "translation", "rulesSetup.store.teamLock.inactive")).toMatch(/。$/);
    // A lock whose answer never came may have gone through: the refusal does not say nothing changed.
    expect(i18n.getResource("en", "translation", "rulesSetup.store.teamLock.refused.unreachable")).toBe("The team’s computer could not be reached. Check this rule’s lock before trying again.");
  });

  it("UX-RULE-SHARE-8: a rule the team's list of locks holds twice is unlocked on the host with every copy it showed", async () => {
    const copies = [lockOf("Safety", "safety"), { ...lockOf("Safety", "permissions", "Bo"), at: "2026-12-12T09:00:00Z" }];
    mountTabs(teamPage({ markdown: `${SAFETY}${TEAM_TEXT}`, locked: copies }));
    const section = await rulesTileSection();
    // Neither copy's reason is the tile's: it reads as locked twice, on the list and in the tab.
    expect(tileTags(await within(section).findByRole("button", { name: TEAM_SAFETY }))).toEqual(["Team: Fixture team", "Locked twice"]);
    const tab = await openTile(section, TEAM_SAFETY);
    expect(tileTags(tab)).toEqual(["Team: Fixture team", "Locked twice"]);
    expect(within(tab).getByText("The team’s list of locks holds this rule twice or more. Unlock takes every copy off.")).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("button", { name: "Unlock" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unlock", { space: "everyone", heading: "Safety", team: null, undo: "2026-12-11T09:00:00Z", copies: ["2026-12-11T09:00:00Z", "2026-12-12T09:00:00Z"] }));
    // The repair has no Undo: no one step puts the copies back.
    expect(await within(tab).findByText(/^Unlocked “Safety”\./)).toBeInTheDocument();
    expect(within(tab).queryByRole("button", { name: /^Undo/ })).toBeNull();
  });

  it("UX-RULE-SHARE-8: a heading two rules share offers no Lock and says to rename one; with only one rule under it, Lock shows that rule's text", async () => {
    mountTabs(teamPage({ markdown: "## Safety\n\n- Ask first.\n\n## Safety\n\n- Require approval.\n" }));
    let tab = await openTile(await rulesTileSection(), /^Safety.*Require approval.*Fixture team/);
    expect(await within(tab).findByText("“Safety” appears more than once in the team’s rules, so Wenlan can’t tell which one to lock. Give each its own heading first.")).toBeInTheDocument();
    expect(within(tab).queryByRole("button", { name: "Lock…" })).toBeNull();
    // The team server refuses any change to a repeated heading: no way to take it off is offered either.
    await waitFor(() => expect(mock.mock.calls.some(([command]) => command === "rules_setup_personal_overview")).toBe(true));
    expect(within(tab).queryByRole("button", { name: /^(Remove from team|Stop sharing)$/ })).toBeNull();
    // The first Safety has no rule under it: the team server locks the second, and the question shows its text.
    document.body.innerHTML = "";
    mountTabs(teamPage({ markdown: "## Safety\n## Safety\n- Require approval.\n" }));
    tab = await openTile(await rulesTileSection(), TEAM_SAFETY);
    await userEvent.click(await within(tab).findByRole("button", { name: "Lock…" }));
    expect(within(screen.getByRole("dialog")).getByRole("group", { name: "The rule to lock" })).toHaveTextContent("Require approval.");
    expect(tab).not.toHaveTextContent("appears more than once");
  });

  it("UX-RULE-SHARE-1: with a short rule just before it, the owner's rule is still the team's: Already shared, and Stop sharing with its Undo send that rule's own text", async () => {
    mountTabs(withOwnSafety(living([{ space: "everyone", markdown: `${SAFETY}${DELEGATION}` }])));
    const section = await rulesTileSection();
    // On the team's host each heading is its own tile, on the person's side too.
    expect(tileTags(await within(section).findByRole("button", { name: OWN_SAFETY }))).toContain("Also in team rules");
    expect(tileTags(within(section).getByRole("button", { name: OWN_DELEGATION }))).toContain("Also in team rules");
    expect(within(section).getByRole("button", { name: TEAM_SAFETY })).toBeInTheDocument();
    const tab = await openTile(section, OWN_DELEGATION);
    expect(tab).not.toHaveTextContent("Never force push");
    expect(within(tab).getByText("Shared with the team: Everywhere")).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    expect(within(screen.getByRole("dialog")).getByText("Already shared")).toBeInTheDocument();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
    await userEvent.click(within(tab).getByRole("button", { name: "Stop sharing everywhere" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unshare", { space: "everyone", heading: "Delegation", head: "everyone-0" }));
    await userEvent.click(await within(tab).findByRole("button", { name: "Undo stopping sharing “Delegation”" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_share", { space: "everyone", heading: "Delegation", head: "everyone-1", text: DELEGATION_TEXT }));
    expect(await within(tab).findByText("Shared “Delegation” with the team everywhere.")).toHaveAttribute("role", "status");
  });

  it("UX-RULE-SHARE-2: with a short rule just before it, sharing the owner's rule again reads the replacement and sends that rule's own text; a heading with no text there still counts", async () => {
    const replacing: TeamRuleReplace[] = [{ heading: "Delegation", text: DELEGATION_TEXT, diff: `--- shared\n+++ shared\n@@ -1,1 +1,1 @@\n-- Cite every source.\n+- Delegation: rule 1.\n` }];
    mountTabs(withOwnSafety(hosting([{ space: "everyone", markdown: `${SAFETY}## Delegation\n\n- Cite every source.\n`, head: "h1", replacing }, { space: "Roadmap", markdown: "## Delegation\n", head: "h2" }],
      (command) => command === "team_rules_share" ? { space: "everyone", accepted: true, replaced: true } : undefined)));
    const tab = await openTile(await rulesTileSection(), OWN_DELEGATION);
    expect(within(tab).queryByText(/^Shared with the team:/)).toBeNull();
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText("Replaces the team’s version")).toBeInTheDocument();
    expect(await within(dialog).findByText("What changes in the team’s copy")).toBeInTheDocument();
    // Roadmap has the heading with nothing under it: sharing there would replace it too.
    await userEvent.click(within(dialog).getByRole("radio", { name: /One project/ }));
    expect(within(dialog).getByRole("option", { name: "Roadmap (replaces the team’s version)" })).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("radio", { name: /^Everywhere/ }));
    await userEvent.click(within(dialog).getByRole("button", { name: "Replace" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_share", { space: "everyone", heading: "Delegation", head: "h1", text: DELEGATION_TEXT }));
    expect(await screen.findByText("Updated “Delegation” for the team.")).toHaveAttribute("role", "status");
  });

  it("UX-SKILL-19, UX-RULE-SHARE-1: on a team's host each of the person's headings is its own tile, and the rule count and the keys Recent knows stay the same", () => {
    const t = ((key: string) => key) as unknown as TFunction;
    const overview = { shared: `- Lead line.\n\n${SAFETY}## Reviews\n\n- Read twice.\n- Ask a second reader.\n`, tools: [] };
    const alone = storeRuleEntries(overview, t, "en");
    expect(alone.map((entry) => entry.title)).toEqual(["rulesSetup.store.general", "Reviews"]);
    const hosted = storeRuleEntries(overview, t, "en", undefined, { team: "Fixture team", scopes: [{ space: "everyone", head: "h", markdown: "## Reviews\n\n- Read twice.\n- Ask a second reader.\n" }] });
    expect(hosted.map((entry) => [entry.title, entry.body, entry.sharedIn?.has("everyone") ?? false])).toEqual([
      ["rulesSetup.store.general", "- Lead line.", false], ["Safety", "Never force push", false], ["Reviews", "- Read twice.\n- Ask a second reader.", true]]);
    const sum = (entries: typeof hosted) => entries.reduce((total, entry) => total + (entry.rules ?? 0), 0);
    expect(sum(hosted)).toBe(storeRuleCount(overview));
    expect(sum(alone)).toBe(storeRuleCount(overview));
    const known = storeRuleTiles(overview);
    for (const entry of [...alone, ...hosted]) expect(known.has(entry.key), entry.key).toBe(true);
  });

  // Out of date either way: the page's text moved on, or another admin locked the rule in between.
  it.each([
    ["stale", "The team’s rules changed since this page read them, so nothing changed. Look at “Shared practice” again, then try once more."],
    ["changed_since", "Someone else locked or unlocked “Shared practice” since this page read it, so nothing changed. Look at it again to see how it is now."],
  ])("UX-RULE-SHARE-8: a refused lock shows in the dialog in the person's language, and an out-of-date one (%s) reads the rules again", async (code, sentence) => {
    const { fixture } = lockable((command) => {
      if (command === "team_rules_lock") throw new Error(`HTTP POST /api/team/rules/locks returned 409: ${JSON.stringify({ error: "The team's rules changed since you read them, so nothing was locked.", code })}`);
    });
    mountTabs(fixture);
    const tab = await openTile(await rulesTileSection(), /^Shared practice/);
    await userEvent.click(within(tab).getByRole("button", { name: "Lock…" }));
    const dialog = screen.getByRole("dialog");
    await userEvent.click(within(dialog).getByRole("radio", { name: "For permissions" }));
    const reads = mock.mock.calls.filter(([command]) => command === "team_rules_shared").length;
    await userEvent.click(within(dialog).getByRole("button", { name: "Lock" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(sentence);
    expect(within(dialog).getByRole("button", { name: "Lock" })).toBeDisabled();
    await waitFor(() => expect(mock.mock.calls.filter(([command]) => command === "team_rules_shared").length).toBeGreaterThan(reads));
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("UX-RULE-SHARE-8: a lock the team already had says nothing changed, with no Undo", async () => {
    const { fixture } = lockable();
    mountTabs((command, args, clear) => command === "team_rules_lock"
      ? { space: args?.space, heading: args?.heading, locked: true, reason: args?.reason, unchanged: true }
      : fixture(command, args, clear));
    const tab = await openTile(await rulesTileSection(), /^Shared practice/);
    await userEvent.click(within(tab).getByRole("button", { name: "Lock…" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("radio", { name: "For safety" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Lock" }));
    expect(await within(tab).findByText("“Shared practice” is already locked for safety. Nothing changed.")).toHaveAttribute("role", "status");
    expect(within(tab).queryByRole("button", { name: /^Undo/ })).toBeNull();
  });

  it("UX-RULE-SHARE-1: without a team hosted here the tiles and tabs are as they were", async () => {
    for (const status of [undefined, { ...HOST, remote: "https://team.example.test" }]) {
      mock.mockReset();
      const owner = createOwnerRulesFixture();
      mountTabs((command, args, clear) => command === "team_status" ? status : owner(command, args, clear));
      const section = await rulesTileSection();
      expect(section.querySelector("[data-team]")).toBeNull();
      const tab = await openTile(section, /^Delegation/);
      expect(within(tab).getByRole("heading", { level: 1, name: "Delegation" })).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Share with team" })).toBeNull();
      expect(mock.mock.calls.some(([command]) => command === "team_rules_shared")).toBe(false);
      document.body.innerHTML = "";
    }
  });

  it("UX-RULE-SHARE-1: team tiles add nothing to the counts of the person's own rules", async () => {
    const counts = (section: HTMLElement) => within(section).getAllByRole("button", { name: / · \d+$/ }).map((chip) => chip.textContent);
    mount(false, hosting([]));
    const alone = counts(await rulesTileSection());
    document.body.innerHTML = "";
    mock.mockReset();
    mount(false, hosting([{ space: "everyone", markdown: TEAM_TEXT }]));
    const section = await rulesTileSection();
    await within(section).findByRole("button", { name: /^Shared practice/ });
    expect(counts(section)).toEqual(alone);
    expect(alone.length).toBeGreaterThan(1);
  });

  it("UX-RULE-SHARE-1: the team's rules sit in the same list with the team chip, and open as a tab like any rule", async () => {
    const { onOpenRule } = mount(false, hosting([{ space: "everyone", markdown: TEAM_TEXT }, { space: "Roadmap", markdown: "## Roadmap rule\n\n- Ship small.\n" }]));
    const section = await rulesTileSection();
    const practice = await within(section).findByRole("button", { name: /^Shared practice/ });
    // A team tile is an exception worth marking: its chip, no where chip, no tool marks.
    expect(practice.closest("li")).toHaveAttribute("data-team");
    expect(practice.querySelector(".skills-tile-where, .skills-tile-marks")).toBeNull();
    expect(within(practice).getByText("Team: Fixture team")).toHaveClass("skills-tile-tag");
    await userEvent.click(practice);
    expect(onOpenRule).toHaveBeenCalledExactlyOnceWith("team-everyone-h:Shared practice", "Shared practice");
    // Shared and a Space show the person's own rules only; All shows the team's too.
    await userEvent.click(within(section).getByRole("button", { name: /^Shared · \d+$/ }));
    expect(section.querySelector("[data-team]")).toBeNull();
  });

  it("UX-RULE-SHARE-1: the team's rules carry the team chip and a personal rule shares everywhere on one yes, from its tab", async () => {
    mountTabs(hosting([{ space: "everyone", markdown: TEAM_TEXT, head: "head-everyone" }, { space: "Roadmap", markdown: "## Roadmap rule\n\n- Ship small.\n" }]));
    const section = await rulesTileSection();
    await within(section).findByRole("button", { name: /^Shared practice/ });
    expect(tileTags(section)).toEqual(expect.arrayContaining(["Team: Fixture team", "Team: Fixture team · Roadmap"]));
    const tab = await openTile(section, /^Delegation/);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog", { name: "Share “Delegation” with Fixture team" });
    expect(dialog).toHaveTextContent("This rule goes into the team’s rules right away, with no review step. Your own rule stays as it is.");
    expect(within(dialog).getByRole("radio", { name: "Everywhere" })).toBeChecked();
    expect(within(dialog).getByRole("radio", { name: "Everywhere" })).toHaveFocus();
    await userEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    // The share names the version of the page the dialog was read from,
    // and the rule's text as its tile showed it: the yes covers that text.
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_share", { space: "everyone", heading: "Delegation", head: "head-everyone", text: DELEGATION_TEXT }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await within(tab).findByText("Shared “Delegation” with the team everywhere.")).toHaveAttribute("role", "status");
  });

  it("UX-RULE-SHARE-1: one project goes to the Space picked", async () => {
    mountTabs(hosting([{ space: "everyone", markdown: "" }, { space: "Roadmap", markdown: "" }, { space: "Website", markdown: "" }]));
    const tab = await openTile(await rulesTileSection(), /^Delegation/);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog");
    await userEvent.click(within(dialog).getByRole("radio", { name: "One project" }));
    await userEvent.selectOptions(within(dialog).getByRole("combobox", { name: "Project" }), "Website");
    await userEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_share", { space: "Website", heading: "Delegation", head: null, text: DELEGATION_TEXT }));
  });

  it("UX-RULE-SHARE-2: a page not on this computer yet is offered as such, and a rule changed since is said plainly", async () => {
    const answer = (command: string) => command === "team_rules_share"
      ? refusal("rule_changed", "English only.") : undefined;
    mountTabs(hosting([{ space: "everyone", markdown: "", unreadable: true }, { space: "Roadmap", markdown: "" }, { space: "Website", markdown: "", unreadable: true }], answer));
    const tab = await openTile(await rulesTileSection(), /^Delegation/);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole("radio", { name: /Everywhere/ })).toBeDisabled();
    expect(within(dialog).getByText("Not on this computer yet")).toBeInTheDocument();
    expect(within(dialog).getByRole("radio", { name: /One project/ })).toBeChecked();
    expect(within(dialog).getByRole<HTMLOptionElement>("option", { name: "Website (not on this computer yet)" }).disabled).toBe(true);
    expect(within(dialog).getByRole("combobox", { name: "Project" })).toHaveValue("Roadmap");
    await userEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "Your rule “Delegation” changed since you opened this, so nothing was shared. Close this, look at your rule again, then share it once more.");
  });

  it("UX-RULE-SHARE-2: a rule already shared says so and its place is offered as already shared", async () => {
    mountTabs(hosting([{ space: "everyone", markdown: DELEGATION }, { space: "Roadmap", markdown: DELEGATION }, { space: "Website", markdown: "" }]));
    const section = await rulesTileSection();
    await waitFor(() => expect(tileTags(section)).toContain("Also in team rules"));
    const tab = await openTile(section, OWN_DELEGATION);
    expect(within(tab).queryByText("Also in team rules")).toBeNull();
    expect(within(tab).getByText("Shared with the team: Everywhere and Roadmap")).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole("radio", { name: /Everywhere/ })).toBeDisabled();
    expect(within(dialog).getByText("Already shared")).toBeInTheDocument();
    expect(within(dialog).getByRole("radio", { name: /One project/ })).toBeChecked();
    expect(within(dialog).getByRole<HTMLOptionElement>("option", { name: "Roadmap (already shared)" }).disabled).toBe(true);
    expect(within(dialog).getByRole("combobox", { name: "Project" })).toHaveValue("Website");
  });

  it("UX-RULE-SHARE-2: with no team project, one project is off and says why", async () => {
    mountTabs(hosting([{ space: "everyone", markdown: "" }]));
    const tab = await openTile(await rulesTileSection(), /^Delegation/);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole("radio", { name: /One project/ })).toBeDisabled();
    expect(within(dialog).getByText("No team project yet")).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(within(tab).getByRole("button", { name: "Share with team" })).toHaveFocus();
    expect(mock.mock.calls.some(([command]) => command === "team_rules_share")).toBe(false);
  });

  it("UX-RULE-SHARE-2: a refusal shows in the dialog in the person's language", async () => {
    const answer = (command: string) => command === "team_rules_share"
      ? refusal("decide_first", "A change to the team's Rules is waiting. Decide the waiting change first.") : undefined;
    mountTabs(hosting([{ space: "everyone", markdown: "" }], answer));
    const tab = await openTile(await rulesTileSection(), /^Delegation/);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Share" }));
    expect(await within(screen.getByRole("dialog")).findByRole("alert")).toHaveTextContent(
      "A change to the team’s rules everywhere is waiting. Decide the waiting change first.");
    await i18n.changeLanguage("zh-Hant");
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "分享" }));
    await waitFor(() => expect(within(screen.getByRole("dialog")).getByRole("alert")).toHaveTextContent("團隊所有專案的規則有一項變更在等待。請先決定那項變更。"));
  });

  it("UX-RULE-SHARE-2: an unknown refusal shows the daemon's own words", async () => {
    const answer = (command: string) => command === "team_rules_share" ? refusal("something_new", "Something new went wrong.") : undefined;
    mountTabs(hosting([{ space: "everyone", markdown: "" }], answer));
    const tab = await openTile(await rulesTileSection(), /^Delegation/);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Share" }));
    expect(await within(screen.getByRole("dialog")).findByRole("alert")).toHaveTextContent("Something new went wrong.");
  });

  it("UX-RULE-SHARE-1: stop sharing asks once and a refusal shows on the page", async () => {
    let refuse = false;
    const asked: string[] = [];
    setConfirmPresenter(async (message) => { asked.push(message); return true; });
    const answer = (command: string) => command === "team_rules_unshare" && refuse
      ? refusal("not_shared", "\"Delegation\" is not shared with the team everywhere.") : undefined;
    mountTabs(hosting([{ space: "everyone", markdown: DELEGATION, head: "head-everyone" }], answer));
    const tab = await openTile(await rulesTileSection(), TEAM_DELEGATION);
    expect(within(tab).getByText("Team: Fixture team")).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("button", { name: "Stop sharing" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unshare", { space: "everyone", heading: "Delegation", head: "head-everyone" }));
    expect(asked).toEqual(["Stop sharing “Delegation” with the team everywhere?"]);
    expect(await screen.findByText("Stopped sharing “Delegation” everywhere.")).toHaveAttribute("role", "status");
    refuse = true;
    await userEvent.click(within(tab).getByRole("button", { name: "Stop sharing" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("“Delegation” is not shared with the team everywhere.");
  });

  it("UX-RULE-SHARE-1: a team rule that is none of the owner's own reads Remove from team, with the same one yes", async () => {
    const asked: string[] = [];
    setConfirmPresenter(async (message) => { asked.push(message); return true; });
    mountTabs(hosting([{ space: "everyone", markdown: `${TEAM_TEXT}\n## Delegation\n\n- Cite every source.\n`, head: "head-everyone" }]));
    const tab = await openTile(await rulesTileSection(), /^Shared practice/);
    expect(within(tab).queryByRole("button", { name: "Stop sharing" })).toBeNull();
    await userEvent.click(within(tab).getByRole("button", { name: "Remove from team" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unshare", { space: "everyone", heading: "Shared practice", head: "head-everyone" }));
    expect(asked).toEqual(["Remove “Shared practice” from the team’s rules everywhere?"]);
    expect(await screen.findByText("Removed “Shared practice” from the team’s rules everywhere.")).toHaveAttribute("role", "status");
    // A rule that is not the owner's cannot be shared back from here: no Undo.
    expect(screen.queryByRole("button", { name: /^Undo/ })).toBeNull();
    // Same heading as one of the owner's rules, other text: not theirs either.
    const other = await openTile(await backToList(), TEAM_DELEGATION);
    expect(within(other).getByRole("button", { name: "Remove from team" })).toBeInTheDocument();
    expect(within(other).queryByRole("button", { name: "Stop sharing" })).toBeNull();
  });

  it("UX-RULE-SHARE-1: a team rule removed from its tab says so with the way back, and the list still says what happened", async () => {
    mountTabs(living([{ space: "everyone", markdown: TEAM_TEXT }]));
    const tab = await openTile(await rulesTileSection(), /^Shared practice/);
    await userEvent.click(within(tab).getByRole("button", { name: "Remove from team" }));
    expect(await screen.findByText("This rule is no longer here.")).toBeInTheDocument();
    expect(screen.getByText("Removed “Shared practice” from the team’s rules everywhere.")).toHaveAttribute("role", "status");
    await userEvent.click(screen.getByRole("button", { name: "Back to Rules" }));
    const section = await rulesTileSection();
    const notice = screen.getByText("Removed “Shared practice” from the team’s rules everywhere.");
    // The notice is the page's: it sits above the tiles, not in them.
    expect(section.contains(notice)).toBe(false);
    expect(within(section).queryByRole("button", { name: /^Shared practice/ })).toBeNull();
  });

  it("UX-RULE-SHARE-1, UX-RULE-SHARE-2: a team rule with the same heading but other text is not marked shared, and sharing again asks to replace it and updates it with no Undo", async () => {
    const answer = (command: string) => command === "team_rules_share"
      ? { space: "everyone", accepted: true, replaced: true } : undefined;
    const replacing: TeamRuleReplace[] = [{ heading: "Delegation", text: DELEGATION_TEXT,
      diff: `--- shared\n+++ shared\n@@ -1,1 +1,8 @@\n-- Cite every source.\n${DELEGATION_TEXT.split("\n").map((line) => `+${line}\n`).join("")}`,
      undoes: [{ author_name: "Amy", accepted_at: "2025-12-09T12:00:00Z" }] }];
    mountTabs(hosting([{ space: "everyone", markdown: "## Delegation\n\n- Cite every source.\n", replacing }], answer));
    const section = await rulesTileSection();
    await within(section).findByRole("button", { name: TEAM_DELEGATION });
    expect(tileTags(section)).not.toContain("Also in team rules");
    const tab = await openTile(section, OWN_DELEGATION);
    expect(within(tab).queryByText(/^Shared with the team:/)).toBeNull();
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole("radio", { name: /^Everywhere/ })).toBeEnabled();
    expect(within(dialog).getByText("Replaces the team’s version")).toBeInTheDocument();
    expect(within(dialog).queryByText("Already shared")).toBeNull();
    // Before anything changes, the dialog says it replaces the team's
    // version and the button says Replace, as the terminal asks "Replace …?".
    expect(within(dialog).getByText("The team’s rules everywhere already have a rule called “Delegation” that says something else. Replace it with your text? This can’t be undone.")).toBeInTheDocument();
    // It shows what goes from the team's copy and what comes in, and names
    // the teammate whose accepted change the owner's text drops.
    expect(within(dialog).getByText(/^This undoes Amy’s change you accepted on Dec (9|10), 2025\.$/u)).toBeInTheDocument();
    expect(within(dialog).getByText("What changes in the team’s copy")).toBeInTheDocument();
    expect(within(dialog).getByRole("group", { name: "How to show changes" })).toBeInTheDocument();
    expect(dialog.querySelector(".rules-setup-diff")).toHaveTextContent("Cite every source.");
    expect(dialog.querySelector(".rules-setup-diff")).toHaveTextContent("Delegation: rule 8.");
    expect(within(dialog).queryByRole("button", { name: "Share" })).toBeNull();
    expect(mock).not.toHaveBeenCalledWith("team_rules_share", expect.anything());
    await userEvent.click(within(dialog).getByRole("button", { name: "Replace" }));
    expect(await screen.findByText("Updated “Delegation” for the team.")).toHaveAttribute("role", "status");
    expect(screen.queryByRole("dialog")).toBeNull();
    // Taking it back would not bring the team's earlier text back.
    expect(screen.queryByRole("button", { name: /^Undo/ })).toBeNull();
  });

  it("UX-RULE-SHARE-1, UX-RULE-SHARE-2: a replace with no accepted change names no one, and one with no read of its change is not offered", async () => {
    const replacing: TeamRuleReplace[] = [{ heading: "Delegation", text: DELEGATION_TEXT, diff: "--- shared\n+++ shared\n@@ -1,1 +1,1 @@\n-- Cite every source.\n+- Delegation: rule 1.\n" }];
    mountTabs(hosting([{ space: "everyone", markdown: "## Delegation\n\n- Cite every source.\n", replacing }]));
    let tab = await openTile(await rulesTileSection(), OWN_DELEGATION);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    let dialog = screen.getByRole("dialog");
    expect(dialog.querySelector(".rules-setup-diff")).toHaveTextContent("Cite every source.");
    expect(within(dialog).queryByText(/^This undoes/)).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Replace" })).toBeEnabled();
    cleanup();
    mock.mockReset();
    // The read was made with other text than the tile's: Replace waits.
    mountTabs(hosting([{ space: "everyone", markdown: "## Delegation\n\n- Cite every source.\n", replacing: [{ ...replacing[0], text: "- Older." }] }]));
    tab = await openTile(await rulesTileSection(), OWN_DELEGATION);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Your rule or the team’s copy changed since this opened. Close this and share again to see what changes.");
    expect(within(dialog).getByRole("button", { name: "Replace" })).toBeDisabled();
  });

  it("UX-RULE-SHARE-1: a change applied in Wenlan says what it did to the team's copy", async () => {
    const said = ["Updated “Delegation” for the team.", "The team’s “Review” everywhere reads differently from your earlier text, so your change did not replace it. Share it again to replace it."];
    mountTabs(hosting([{ space: "everyone", markdown: DELEGATION }],
      (command) => command === "rules_setup_apply_personal_plan" ? { team: said } : undefined));
    const list = await needList();
    await userEvent.click(within(row(list, "An AI tool suggests rule changes")).getByRole("button", { name: "Apply" }));
    expect(await screen.findByText(said.join(" "))).toHaveAttribute("role", "status");
  });

  it("UX-RULE-SHARE-2: a page changed since it was read, and sync turned off, are said in the person's language", async () => {
    let code = "sync_off";
    const answer = (command: string) => command === "team_rules_share" ? refusal(code, "English only.") : undefined;
    mountTabs(hosting([{ space: "everyone", markdown: "" }], answer));
    const tab = await openTile(await rulesTileSection(), /^Delegation/);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog");
    await i18n.changeLanguage("zh-Hant");
    await userEvent.click(within(dialog).getByRole("button", { name: "分享" }));
    await waitFor(() => expect(within(dialog).getByRole("alert")).toHaveTextContent("把規則傳送到你的 AI 工具這項功能已關閉，所以沒有做任何改動。請重新打開，再試一次。"));
    code = "changed";
    await i18n.changeLanguage("en");
    await userEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    await waitFor(() => expect(within(dialog).getByRole("alert")).toHaveTextContent("The team’s rules everywhere changed since you opened this, so nothing changed. Look again, then try once more."));
    // The page it was read from is out of date: a second try would be refused the same way.
    expect(within(dialog).getByRole("button", { name: "Share" })).toBeDisabled();
  });

  /** The team's Rules as the host keeps them: a share or take-back changes
   *  the page and its version, as the daemon does. */
  const living = (pages: { space: string; markdown: string }[], answer: (command: string, args?: Record<string, unknown>) => unknown = () => undefined) => {
    const scopes = pages.map((scope) => ({ ...scope, head: `${scope.space}-0` as string | null }));
    let version = 0;
    const fixture = hosting([], (command, args) => {
      const answered = answer(command, args);
      if (answered !== undefined) return answered;
      const scope = scopes.find((item) => item.space === args?.space);
      if (!scope) return undefined;
      if (command === "team_rules_share") scope.markdown = `${scope.markdown.replace(/\n*$/, "\n\n")}## ${String(args?.heading)}\n\n${String(args?.text)}\n`;
      else if (command === "team_rules_unshare") scope.markdown = scope.markdown.split(/(?=^## )/m).filter((part) => !part.startsWith(`## ${String(args?.heading)}\n`)).join("");
      else return undefined;
      scope.head = `${scope.space}-${++version}`;
      return { space: scope.space, accepted: true };
    });
    return (command: string, args?: Record<string, unknown>, clear?: boolean) =>
      command === "team_rules_shared" ? { team: "Fixture team", scopes: scopes.map((scope) => ({ ...scope })) } : fixture(command, args, clear ?? false);
  };

  it("UX-RULE-SHARE-1: after a share the page says so with Undo, which stops sharing at the version the share made", async () => {
    mountTabs(living([{ space: "everyone", markdown: TEAM_TEXT }]));
    const tab = await openTile(await rulesTileSection(), OWN_DELEGATION);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Share" }));
    await within(tab).findByText("Shared “Delegation” with the team everywhere.");
    await within(tab).findByText("Shared with the team: Everywhere");
    // The notice is the page's, not the tile's: back on the list it sits above the tiles, once.
    const section = await backToList();
    const done = screen.getByText("Shared “Delegation” with the team everywhere.");
    expect(section.contains(done)).toBe(false);
    expect(screen.getAllByText(/^Shared “Delegation”/)).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Undo sharing “Delegation”" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unshare", { space: "everyone", heading: "Delegation", head: "everyone-1" }));
    expect(await screen.findByText("Stopped sharing “Delegation” everywhere.")).toHaveAttribute("role", "status");
    expect(screen.queryByRole("button", { name: /^Undo/ })).toBeNull();
  });

  it("UX-RULE-SHARE-1: after stop sharing the page says so with Undo, which shares the same text there again", async () => {
    const asked: string[] = [];
    setConfirmPresenter(async (message) => { asked.push(message); return true; });
    mountTabs(living([{ space: "everyone", markdown: DELEGATION }]));
    // The owner's own tile takes it back too, naming the place.
    const tab = await openTile(await rulesTileSection(), OWN_DELEGATION);
    expect(within(tab).getByText("Shared with the team: Everywhere")).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("button", { name: "Stop sharing everywhere" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unshare", { space: "everyone", heading: "Delegation", head: "everyone-0" }));
    expect(asked).toEqual(["Stop sharing “Delegation” with the team everywhere?"]);
    expect(await within(tab).findByText("Stopped sharing “Delegation” everywhere.")).toHaveAttribute("role", "status");
    await waitFor(() => expect(within(tab).queryByText(/^Shared with the team:/)).toBeNull());
    // The team tile is gone; the page still says what happened.
    const section = await backToList();
    expect(within(section).queryByRole("button", { name: TEAM_DELEGATION })).toBeNull();
    expect(screen.getByText("Stopped sharing “Delegation” everywhere.")).toHaveAttribute("role", "status");
    await userEvent.click(screen.getByRole("button", { name: "Undo stopping sharing “Delegation”" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_share", { space: "everyone", heading: "Delegation", head: "everyone-1", text: DELEGATION_TEXT }));
    expect(await screen.findByText("Shared “Delegation” with the team everywhere.")).toHaveAttribute("role", "status");
    expect(await within(section).findByRole("button", { name: TEAM_DELEGATION })).toBeInTheDocument();
  });

  /** Shares Delegation everywhere from its own tab and waits for the page to say so; returns the tab. */
  const shareDelegation = async (section: HTMLElement) => {
    const tab = await openTile(section, OWN_DELEGATION);
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Share" }));
    await screen.findByText("Shared “Delegation” with the team everywhere.");
    return tab;
  };

  it("UX-RULE-SHARE-1: the page's notice sits in the page, closes, and goes on a search, a filter or another tile action", async () => {
    const css = readFileSync(resolve(dirname(fileURLToPath(import.meta.url)), "findSkills.css"), "utf8");
    expect(/\.rules-share-notice\s*\{[^}]*sticky/.test(css)).toBe(false);
    mountTabs(living([{ space: "everyone", markdown: TEAM_TEXT }]));
    await shareDelegation(await rulesTileSection());
    let section = await backToList();
    await userEvent.type(within(section).getByRole("searchbox", { name: "Search rules" }), "d");
    expect(screen.queryByText(/^Shared “Delegation”/)).toBeNull();
    await userEvent.clear(within(section).getByRole("searchbox", { name: "Search rules" }));
    const tab = await openTile(section, OWN_DELEGATION);
    await userEvent.click(within(tab).getByRole("button", { name: "Stop sharing everywhere" }));
    await screen.findByText("Stopped sharing “Delegation” everywhere.");
    section = await backToList();
    expect(screen.getByText("Stopped sharing “Delegation” everywhere.")).toBeInTheDocument();
    await userEvent.click(within(within(section).getByRole("group")).getAllByRole("button")[0]);
    expect(screen.queryByText(/^Stopped sharing/)).toBeNull();
    await shareDelegation(section);
    await userEvent.click(screen.getByRole("button", { name: "Close this message" }));
    expect(screen.queryByText(/^Shared “Delegation”/)).toBeNull();
    await backToList();
    expect(screen.queryByText(/^Shared “Delegation”/)).toBeNull();
    await i18n.changeLanguage("zh-Hans");
    expect(i18n.t("rulesSetup.store.teamShare.closeNotice")).toBe("关闭这条消息");
    await i18n.changeLanguage("zh-Hant");
    expect(i18n.t("rulesSetup.store.teamShare.closeNotice")).toBe("關閉這則訊息");
  });

  it("UX-RULE-SHARE-1: a list that opens before its setup is read keeps the page's notice", async () => {
    const fixture = living([{ space: "everyone", markdown: DELEGATION }]);
    mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const tab = render(<QueryClientProvider client={client}><RuleTabView tileKey="shared-h:Delegation" title="Delegation" onBackToList={vi.fn()} /></QueryClientProvider>);
    await userEvent.click(await screen.findByRole("button", { name: "Stop sharing everywhere" }));
    await screen.findByText("Stopped sharing “Delegation” everywhere.");
    tab.unmount();
    const props = { spacePages: [], pages: [], openPage: vi.fn(), openMenu: vi.fn(), onOpen: vi.fn() };
    const { rerender } = render(<QueryClientProvider client={client}><RulesStoreList showStore={false} {...props} /></QueryClientProvider>);
    rerender(<QueryClientProvider client={client}><RulesStoreList showStore {...props} /></QueryClientProvider>);
    expect(await screen.findByText("Stopped sharing “Delegation” everywhere.")).toBeInTheDocument();
  });

  it("UX-RULE-SHARE-1: Undo of a share refused because the team's rules changed says so for the page", async () => {
    const fixture = living([{ space: "everyone", markdown: TEAM_TEXT }]);
    mountTabs((command, args, clear) => command === "team_rules_unshare" ? refusal("changed", "English only.") : fixture(command, args, clear));
    await shareDelegation(await rulesTileSection());
    await userEvent.click(screen.getByRole("button", { name: "Undo sharing “Delegation”" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The team’s rules everywhere changed since you shared “Delegation”, so it was not taken back. Stop sharing it from its tile.");
  });

  it("UX-RULE-SHARE-1: no Undo after a share when the heading is there twice by then", async () => {
    let shared = false;
    const fixture = hosting([{ space: "everyone", markdown: TEAM_TEXT, head: "everyone-0" }]);
    mountTabs((command, args, clear) => {
      if (command === "team_rules_shared" && shared) return { team: "Fixture team", scopes: [{ space: "everyone", markdown: `${TEAM_TEXT}\n${DELEGATION}\n${DELEGATION}`, head: "everyone-1" }] };
      if (command === "team_rules_share") shared = true;
      return fixture(command, args, clear);
    });
    await shareDelegation(await rulesTileSection());
    expect(screen.queryByRole("button", { name: /^Undo/ })).toBeNull();
  });

  it("UX-RULE-SHARE-1: Undo of a stop refused because the rule changed says so for the page", async () => {
    const fixture = living([{ space: "everyone", markdown: DELEGATION }]);
    mountTabs((command, args, clear) => command === "team_rules_share" ? refusal("rule_changed", "English only.") : fixture(command, args, clear));
    const tab = await openTile(await rulesTileSection(), OWN_DELEGATION);
    await userEvent.click(within(tab).getByRole("button", { name: "Stop sharing everywhere" }));
    await userEvent.click(await screen.findByRole("button", { name: "Undo stopping sharing “Delegation”" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Your rule “Delegation” changed since you stopped sharing it, so it was not shared again. Share it again from its tile.");
    await i18n.changeLanguage("zh-Hant");
    expect(i18n.t("rulesSetup.store.teamShare.pageRefused.undoStopRuleChanged", { name: "D" })).not.toMatch(/打開|關掉這裡/);
  });

  it("UX-RULE-SHARE-1: while an Undo runs, the page's other share and stop controls wait, in the tab and on the list", async () => {
    let release = () => {};
    const fixture = living([{ space: "everyone", markdown: TEAM_TEXT }]);
    mountTabs((command, args, clear) => command === "team_rules_unshare"
      ? new Promise((resolve) => { release = () => resolve(fixture(command, args, clear)); }) : fixture(command, args, clear));
    const tab = await shareDelegation(await rulesTileSection());
    await waitFor(() => expect(within(tab).getByRole("button", { name: "Stop sharing everywhere" })).toBeEnabled());
    await userEvent.click(screen.getByRole("button", { name: "Undo sharing “Delegation”" }));
    await waitFor(() => expect(within(tab).getByRole("button", { name: "Stop sharing everywhere" })).toBeDisabled());
    expect(within(tab).getByRole("button", { name: "Share with team" })).toBeDisabled();
    // The busy guard is the page's: the list's Undo waits as well.
    await backToList();
    expect(screen.getByRole("button", { name: "Undo sharing “Delegation”" })).toBeDisabled();
    release();
    expect(await screen.findByText("Stopped sharing “Delegation” everywhere.")).toBeInTheDocument();
    const again = await openTile(await rulesTileSection(), OWN_DELEGATION);
    await waitFor(() => expect(within(again).getByRole("button", { name: "Share with team" })).toBeEnabled());
  });

  it("UX-RULE-SHARE-1: the page's notice shows on the list and in the tab it came from, not in another rule's tab", async () => {
    mountTabs(living([{ space: "everyone", markdown: TEAM_TEXT }]));
    const evidence = await openTile(await rulesTileSection(), /^Evidence and verification/);
    await userEvent.click(within(evidence).getByRole("button", { name: "Share with team" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Share" }));
    expect(await within(evidence).findByText("Shared “Evidence and verification” with the team everywhere.")).toBeInTheDocument();
    const section = await backToList();
    expect(screen.getByText("Shared “Evidence and verification” with the team everywhere.")).toBeInTheDocument();
    const other = await openTile(section, OWN_DELEGATION);
    expect(within(other).getByRole("button", { name: "Share with team" })).toBeInTheDocument();
    expect(screen.queryByText(/^Shared “Evidence/)).toBeNull();
    expect(screen.queryByRole("button", { name: /^Undo/ })).toBeNull();
  });

  it("UX-RULE-SHARE-1: with the saved rules unreadable, a rule's tab offers no share, as the list shows none", async () => {
    const fixture = living([{ space: "everyone", markdown: TEAM_TEXT }]);
    mock.mockImplementation(async (command, args) => command === "rules_setup_status"
      ? { ...(fixture(command, args as Record<string, unknown> | undefined, false) as object), notice_codes: [{ code: "saved_rules_unreadable", path: "/data/wenlan/rulesync" }] }
      : fixture(command, args as Record<string, unknown> | undefined, false));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><RuleTabView tileKey="shared-h:Delegation" title="Delegation" onBackToList={vi.fn()} /></QueryClientProvider>);
    await screen.findByRole("heading", { level: 1, name: "Delegation" });
    // Give the team's Rules time to be read, as a tab that offers Share would.
    await act(async () => { await new Promise((done) => setTimeout(done, 100)); });
    expect(screen.queryByRole("button", { name: "Share with team" })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Stop sharing/ })).toBeNull();
  });

  it.each([false, true])("UX-RULE-SHARE-1: a team rule's tab reports an unreadable setup or saved rules (%s)", async (savedUnreadable) => {
    const fixture = living([{ space: "everyone", markdown: TEAM_TEXT }]);
    mock.mockImplementation(async (command, args) => {
      if (command === "rules_setup_status") {
        if (!savedUnreadable) throw new Error("daemon unreachable");
        return { ...(fixture(command, args as Record<string, unknown> | undefined, false) as object), notice_codes: [{ code: "saved_rules_unreadable" }] };
      }
      return fixture(command, args as Record<string, unknown> | undefined, false);
    });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const onBack = vi.fn();
    render(<QueryClientProvider client={client}><RuleTabView tileKey="team-everyone-h:Shared practice" title="Shared practice" onBackToList={onBack} /></QueryClientProvider>);
    expect(await screen.findByRole("alert")).toHaveTextContent(savedUnreadable ? "This tab can't read your rules, so it can't show this one." : "Couldn't load the rules every tool gets.");
    expect(screen.queryByText("This rule is no longer here.")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Back to Rules" }));
    expect(onBack).toHaveBeenCalledOnce();
  });

  // A hosted team's Rules change how the person's rules split: a repeated heading's key, and a short rule's own tile.
  const placedRule = (tileKey: string, shared: () => unknown) => {
    const fixture = hosting([]);
    const onGone = vi.fn();
    mock.mockImplementation(async (command, args) => command === "rules_setup_personal_overview" ? { shared: "## Style\n\n- One.\n\n## Style\n\n- Two.\n\n## PR proof\n\nscreenshots\n", tools: [] }
      : command === "team_rules_shared" ? shared() : fixture(command, args as Record<string, unknown> | undefined, false));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><RuleTabView tileKey={tileKey} title="" onBackToList={vi.fn()} onGone={onGone} /></QueryClientProvider>);
    return onGone;
  };

  it.each([["shared-o:1", "Style"], ["shared-h:PR proof", "PR proof"]])("UX-FIND-8: a rule's address waits for the hosted team's Rules before it can be called gone (%s)", async (key, name) => {
    const onGone = placedRule(key, async () => { await new Promise((done) => setTimeout(done, 150)); return { team: "Fixture team", scopes: [{ space: "everyone", markdown: TEAM_TEXT, head: null }] }; });
    expect(await screen.findByRole("heading", { level: 1, name })).toBeInTheDocument();
    expect(onGone).not.toHaveBeenCalled();
  });

  it("UX-FIND-8: a rule's address whose team Rules cannot be read says it could not load, not that the rule is gone", async () => {
    const onGone = placedRule("shared-h:PR proof", () => { throw new Error("daemon unreachable"); });
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't load the rules every tool gets.");
    expect(onGone).not.toHaveBeenCalled();
  });

  it("UX-RULE-SHARE-1: a host with team rules and none of its own shows the team tiles with no empty filter chips", async () => {
    const fixture = hosting([{ space: "everyone", markdown: TEAM_TEXT }]);
    mount(false, (command, args, clear) => command === "rules_setup_personal_overview" ? { shared: "", tools: [] }
      : command === "list_pages" || command === "list_pages_explicit_browse" ? [] : fixture(command, args, clear));
    const list = await screen.findByTestId("section-list");
    expect(await within(list).findByRole("button", { name: /^Shared practice/ })).toBeInTheDocument();
    expect(within(list).queryByRole("button", { name: /^All · / })).toBeNull();
    expect(within(list).queryByRole("group")).toBeNull();
  });

  it("UX-RULE-SHARE-2: after a rule changed since, the dialog does not send the old text again and the rules are read again", async () => {
    const answer = (command: string) => command === "team_rules_share" ? refusal("rule_changed", "English only.") : undefined;
    mountTabs(hosting([{ space: "everyone", markdown: "" }], answer));
    const tab = await openTile(await rulesTileSection(), /^Delegation/);
    const reads = () => mock.mock.calls.filter(([command]) => command === "rules_setup_personal_overview").length;
    const before = reads();
    await userEvent.click(within(tab).getByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Close this, look at your rule again");
    expect(within(dialog).getByRole("button", { name: "Share" })).toBeDisabled();
    await waitFor(() => expect(reads()).toBeGreaterThan(before));
    expect(mock.mock.calls.filter(([command]) => command === "team_rules_share")).toHaveLength(1);
  });

  it("UX-RULE-SHARE-1: while the person's own rules are not read, a team tile's tab offers no action", async () => {
    const fixture = hosting([{ space: "everyone", markdown: DELEGATION }]);
    mountTabs((command, args, clear) => command === "rules_setup_personal_overview" ? new Promise(() => {}) : fixture(command, args, clear));
    const tile = await screen.findByRole("button", { name: TEAM_DELEGATION }, { timeout: 10_000 });
    await userEvent.click(tile);
    expect(await screen.findByRole("heading", { level: 1, name: "Delegation" }, { timeout: 10_000 })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Remove from team" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Stop sharing" })).toBeNull();
  });

  it("UX-RULE-SHARE-1: the team chip and the question read naturally in zh-Hant", async () => {
    await i18n.changeLanguage("zh-Hant");
    mountTabs(hosting([{ space: "everyone", markdown: TEAM_TEXT }, { space: "Roadmap", markdown: "## Roadmap rule\n\n- Ship small.\n" }]));
    const section = await rulesTileSection();
    await within(section).findByRole("button", { name: /^Shared practice/ });
    expect(tileTags(section)).toEqual(expect.arrayContaining(["團隊：Fixture team", "團隊：Fixture team · Roadmap"]));
    const tab = await openTile(section, /^Delegation/);
    await userEvent.click(within(tab).getByRole("button", { name: "分享給團隊" }));
    expect(screen.getByRole("dialog", { name: "把「Delegation」分享給 Fixture team" })).toBeInTheDocument();
  });

  it("UX-RULE-SHARE-1: with the store not shown, no team tile or Stop sharing comes from an earlier read", async () => {
    const fixture = hosting([{ space: "everyone", markdown: TEAM_TEXT }]);
    mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const props = { spacePages: [], pages: [], openPage: vi.fn(), openMenu: vi.fn(), onOpen: vi.fn() };
    const { rerender } = render(<QueryClientProvider client={client}><RulesStoreList showStore {...props} /></QueryClientProvider>);
    expect(await screen.findByRole("button", { name: /^Shared practice/ })).toBeInTheDocument();
    // A joined team's view: the queries stop, their answers stay cached.
    rerender(<QueryClientProvider client={client}><RulesStoreList showStore={false} {...props} /></QueryClientProvider>);
    expect(screen.queryByRole("button", { name: /^Shared practice/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Stop sharing" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Remove from team" })).toBeNull();
    expect(screen.queryByText(/Fixture team/)).toBeNull();
  });

  it("UX-RULE-SHARE-1: a team rule's tab on a joined team's side is not here, even from an earlier read", async () => {
    const fixture = hosting([{ space: "everyone", markdown: TEAM_TEXT }]);
    mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
    setExampleWikiActive(true);
    try {
      const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      client.setQueryData(["team-rules-shared"], { team: "Fixture team", scopes: [{ space: "everyone", markdown: TEAM_TEXT, head: null }] });
      render(<QueryClientProvider client={client}><RuleTabView tileKey="team-everyone-h:Shared practice" title="Shared practice" onBackToList={vi.fn()} /></QueryClientProvider>);
      expect(await screen.findByText("This rule is no longer here.")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Remove from team" })).toBeNull();
    } finally { setExampleWikiActive(false); }
  });

  it("UX-RULE-SHARE-1: the page's notice goes once the store is not shown, and does not come back", async () => {
    const fixture = living([{ space: "everyone", markdown: DELEGATION }]);
    mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const tab = render(<QueryClientProvider client={client}><RuleTabView tileKey="shared-h:Delegation" title="Delegation" onBackToList={vi.fn()} /></QueryClientProvider>);
    await userEvent.click(await screen.findByRole("button", { name: "Stop sharing everywhere" }));
    await screen.findByText("Stopped sharing “Delegation” everywhere.");
    // Back on the list, which a view without this computer's rules (here the example wiki) then hides.
    tab.unmount();
    const props = { spacePages: [], pages: [], openPage: vi.fn(), openMenu: vi.fn(), onOpen: vi.fn() };
    setExampleWikiActive(true);
    const { rerender } = render(<QueryClientProvider client={client}><RulesStoreList showStore={false} {...props} /></QueryClientProvider>);
    expect(screen.queryByText(/^Stopped sharing/)).toBeNull();
    act(() => setExampleWikiActive(false));
    rerender(<QueryClientProvider client={client}><RulesStoreList showStore {...props} /></QueryClientProvider>);
    await screen.findByRole("button", { name: OWN_DELEGATION });
    expect(screen.queryByText(/^Stopped sharing/)).toBeNull();
  });
});

describe("UX-FIND-4: a team's own side lists that team's rules", () => {
  type Tab = { key: string; title: string };
  const HOSTED = { key: "hosted", hosted: true, host: null, name: "Fixture team" };
  const TEAM_TEXT = "## Delegation\n\n- Give each worker one task.\n";
  const teamStatus = { team: { id: "t", name: "Fixture team" }, members: [], spaces: [], listening: "127.0.0.1:7879" };
  /** The Rules page, and a rule opened as its tab, on `team`'s side. No tool setup is read there. */
  const mountSide = (team: { key: string; hosted: boolean; host: string | null; name: string }, answer: (command: string) => unknown) => {
    const owner = createOwnerRulesFixture();
    mock.mockImplementation(async (command, args) => {
      const answered = answer(command);
      return answered !== undefined ? answered : owner(command, args as Record<string, unknown> | undefined, false);
    });
    const group = { key: team.key, team: { id: team.key, name: team.name }, hosted: team.hosted, owner: team.hosted, host: team.host, shares: [] };
    const scope = { teams: [group], team: group, setScope: vi.fn(), teamSpaces: new Set<string>(), inScope: () => false, teamWritable: [], teamPending: false };
    function Side() {
      const [open, setOpen] = useState<Tab | null>(null);
      const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn() };
      return open ? <RuleTabView tileKey={open.key} title={open.title} onBackToList={() => setOpen(null)} />
        : <SectionListPage section="rules" {...handlers} onOpenRule={(key, title) => setOpen({ key, title })} />;
    }
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><ScopeProvider value={scope}><Side /></ScopeProvider></QueryClientProvider>);
  };
  const titles = (section: HTMLElement) => [...section.querySelectorAll(".skills-tile-title")].map((title) => title.textContent);
  const hosting = (scopes: object[]) => (command: string) =>
    command === "team_status" ? teamStatus : command === "team_rules_shared" ? { team: "Fixture team", scopes } : undefined;

  it("UX-FIND-4: the hosted team's side lists the rules shared with it, none of the owner's others, and opens them", async () => {
    mountSide(HOSTED, hosting([{ space: "everyone", markdown: TEAM_TEXT, head: "h1" }]));
    const section = await rulesTileSection();
    expect(titles(section)).toEqual(["Delegation"]);
    expect(within(section).queryByRole("button", { name: /^All/ })).toBeNull();
    expect(screen.queryByText("No rules yet")).toBeNull();
    await userEvent.click(within(section).getByRole("button", { name: /^Delegation/ }));
    expect(await screen.findByText("Give each worker one task.")).toBeInTheDocument();
    // Taken back from here too, as from Private.
    expect(await screen.findByRole("button", { name: /^(Stop sharing|Remove from team)$/ })).toBeInTheDocument();
  });

  it("UX-FIND-4: a joined team's side lists the rules its server sent, matched by address, and opens them", async () => {
    const received = teammateReceivedRules();
    const [team] = received.teams;
    const other = { ...team, team: "Other", url: "https://other.example.test", scopes: [{ place: { kind: "everywhere" as const }, markdown: "## Elsewhere\n\n- Not this team's.\n" }] };
    mountSide({ key: "team:a", hosted: false, host: `${team.url}/`, name: "Acme" }, (command) =>
      command === "team_rules_received" ? { ...received, teams: [other, team] } : hosting([{ space: "everyone", markdown: TEAM_TEXT, head: "h1" }])(command));
    const section = await rulesTileSection();
    const reviews = await within(section).findByRole("button", { name: /^Reviews/ });
    expect([...section.querySelectorAll(".skills-list-tile")].every((tile) => tile.hasAttribute("data-received"))).toBe(true);
    expect(titles(section)).not.toContain("Elsewhere");
    await userEvent.click(reviews);
    expect((await screen.findByRole("heading", { level: 1, name: "Reviews" })).closest(".tile-tab")).not.toBeNull();
    expect(screen.queryByText("This rule is no longer here.")).toBeNull();
  });

  it("UX-FIND-4: a team with no rules says how one gets there", async () => {
    mountSide(HOSTED, hosting([{ space: "everyone", markdown: "", head: null }]));
    expect(await screen.findByText("No rules yet")).toBeInTheDocument();
    expect(screen.getByText(/^To share one of your rules with the team/)).toBeInTheDocument();
  });

  it("UX-FIND-4: a team whose rules can't be read says so, with Try again, never No rules yet", async () => {
    let fail = true;
    mountSide(HOSTED, (command) => {
      if (command === "team_rules_shared" && fail) throw new Error("read failed");
      return hosting([{ space: "everyone", markdown: TEAM_TEXT, head: "h1" }])(command);
    });
    const alert = (await screen.findByText("Couldn’t read this team’s rules.")).closest<HTMLElement>("[role=alert]")!;
    expect(screen.queryByText("No rules yet")).toBeNull();
    fail = false;
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(titles(await rulesTileSection())).toEqual(["Delegation"]);
  });

  it("UX-FIND-4: a team's rules held back because tool sync is off say that, and how to turn it on", async () => {
    mountSide(HOSTED, (command) => {
      if (command === "team_rules_shared") throw new Error('409: {"error":"Tool sync is off.","code":"sync_off"}');
      if (command === "team_rules_proposals") throw new Error("read failed");
      return hosting([])(command);
    });
    const alert = (await screen.findByText(/^Tool sync is off, so this team’s rules can’t be shown/)).closest<HTMLElement>("[role=alert]")!;
    expect(within(alert).getByText("wenlan rules on")).toBeInTheDocument();
    expect(screen.queryByText(/wenlan team rules proposals/)).toBeNull();
    expect(screen.queryByText("Couldn’t read this team’s rules.")).toBeNull();
  });

  it("UX-FIND-4: a team side whose offered changes can't be listed doesn't claim there are none", async () => {
    mountSide(HOSTED, (command) => {
      if (command === "team_rules_proposals") throw new Error("read failed");
      return hosting([{ space: "everyone", markdown: "", head: null }])(command);
    });
    expect(await screen.findByText(/wenlan team rules proposals/)).toBeInTheDocument();
    expect(screen.queryByText("No rules yet")).toBeNull();
  });

  it("UX-FIND-4: a team side says its rules are loading until they are read", async () => {
    mountSide(HOSTED, (command) => command === "team_rules_shared" ? new Promise(() => {}) : hosting([])(command));
    expect(await screen.findByText("Loading rules…")).toBeInTheDocument();
    expect(screen.queryByText("No rules yet")).toBeNull();
  });

  it("UX-FIND-4: a joined team's server not reached, with nothing stored from it, says so", async () => {
    mountSide({ key: "team:a", hosted: false, host: "https://acme.example.test", name: "Acme" }, (command) =>
      command === "team_rules_received" ? { teams: [{ team: "Acme", url: "https://acme.example.test", reachable: false, scopes: [] }] } : undefined);
    expect(await screen.findByText(/no rules from it are stored here yet/)).toBeInTheDocument();
    expect(screen.queryByText("No rules yet")).toBeNull();
  });
});

describe("UX-RULE-SHARE-3: on a teammate's computer the team rules it received show as tiles", () => {
  type Received = ReturnType<typeof teammateReceivedRules>;
  /** A teammate's computer: the owner-shaped setup of their own rules, on no
   *  team of its own, with the team rules it received. */
  const teammate = (received: Received | (() => Received), answer: (command: string, args?: Record<string, unknown>) => unknown = () => undefined): Fixture => {
    const owner = createOwnerRulesFixture();
    return (command, args, clear) => {
      const answered = answer(command, args);
      if (answered !== undefined) return answered;
      if (command === "team_rules_received") return typeof received === "function" ? received() : received;
      if (command === "rules_setup_sync") return { blocked: [] };
      return owner(command, args, clear);
    };
  };
  function RulesWithTabs() {
    const [open, setOpen] = useState<{ key: string; title: string } | null>(null);
    const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn() };
    return open
      ? <RuleTabView tileKey={open.key} title={open.title} onBackToList={() => setOpen(null)} />
      : <SectionListPage section="rules" {...handlers} onOpenRule={(key, title) => setOpen({ key, title })} />;
  }
  const mountTabs = (fixture: Fixture) => {
    mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(HELD_SKILLS_KEY, OWNER_SKILLS);
    render(<QueryClientProvider client={client}><RulesWithTabs /></QueryClientProvider>);
  };
  const openTile = async (section: HTMLElement, name: RegExp) => {
    await userEvent.click(await within(section).findByRole("button", { name }));
    const title = await screen.findByRole("heading", { level: 1 });
    return title.closest<HTMLElement>(".tile-tab")!;
  };
  const tagsOf = (tile: HTMLElement) => [...tile.querySelectorAll(".skills-tile-tag")].map((tag) => tag.textContent);
  const SYNC_OFF = "Tool sync is off, so team rules you received don’t reach your AI tools yet. To turn it on, run wenlan rules on in a terminal.";
  /** The plain lines over received rules (sync off, a server not reached). */
  const linesIn = (root: HTMLElement) => [...root.querySelectorAll(".rules-received-line")].map((line) => line.textContent);
  /** Two teams that are both named "Acme", each with an Everywhere "Reviews". */
  const twoAcmes = (): Received => {
    const received = teammateReceivedRules();
    return { ...received, teams: [received.teams[0], { team: "Acme", url: "https://acme-two.example.test", fetched_at: received.teams[0].fetched_at, reachable: true, everywhere_off: true,
      scopes: [{ place: { kind: "everywhere" }, approved_at: received.teams[0].fetched_at, markdown: "## Reviews\n\n- Review from the second Acme.\n" }] }] };
  };
  /** A switch answer that keeps the fixture's copy in step. */
  const switching = (get: () => Received, set: (next: Received) => void, syncOff = false) => (command: string, args?: Record<string, unknown>) => {
    if (command !== "team_rules_everywhere") return undefined;
    const current = get();
    set({ ...current, teams: current.teams.map((team) => team.url === args?.team ? { ...team, everywhere_off: !args?.on } : team) });
    return { team: current.teams.find((team) => team.url === args?.team)?.team ?? null, url: args?.team, on: args?.on, tool_sync_off: syncOff || undefined };
  };

  it("UX-RULE-SHARE-3: received tiles carry the team chip, where they apply, and only the tags that are true", async () => {
    mount(false, teammate(teammateReceivedRules()));
    const section = await rulesTileSection();
    const reviews = await within(section).findByRole("button", { name: /^Reviews/ });
    expect(reviews.closest("li")).toHaveAttribute("data-received");
    expect(reviews.querySelector(".skills-tile-where, .skills-tile-marks")).toBeNull();
    // At most two tags on a tile: "Last updated" is said in the tab only.
    expect(tagsOf(reviews)).toEqual(["Team: Acme · Everywhere"]);
    const roadmap = within(section).getByRole("button", { name: /^Roadmap releases/ });
    expect(tagsOf(roadmap)).toEqual(["Team: Acme · Roadmap only", "No copy of this repository here"]);
    const writing = within(section).getByRole("button", { name: /^Writing/ });
    expect(tagsOf(writing)).toEqual(["Team: Fixture team · Everywhere", "Off on this computer"]);
    // They come after the person's own tiles and pages, not among them.
    const tiles = [...section.querySelectorAll(".skills-list-tile")];
    const firstReceived = tiles.findIndex((tile) => tile.hasAttribute("data-received"));
    expect(firstReceived).toBeGreaterThan(0);
    expect(tiles.slice(firstReceived).every((tile) => tile.hasAttribute("data-received"))).toBe(true);
    // With tool sync on and every server reached there is no line over them.
    expect(linesIn(section)).toEqual([]);
    // Like the owner's team tiles: under All only, and nothing added to the counts.
    await userEvent.click(within(section).getByRole("button", { name: /^Shared · \d+$/ }));
    expect(section.querySelector("[data-received]")).toBeNull();
  });

  it("UX-RULE-SHARE-3: received tiles add nothing to the counts of the person's own rules", async () => {
    const counts = (section: HTMLElement) => within(section).getAllByRole("button", { name: / · \d+$/ }).map((chip) => chip.textContent);
    mount(false, teammate({ teams: [] }));
    const alone = counts(await rulesTileSection());
    document.body.innerHTML = "";
    mock.mockReset();
    mount(false, teammate(teammateReceivedRules()));
    const section = await rulesTileSection();
    await within(section).findByRole("button", { name: /^Reviews/ });
    expect(counts(section)).toEqual(alone);
  });

  it("UX-RULE-SHARE-3: with tool sync off one plain line says the received rules don't reach the AI tools yet with the command as text, and nothing turns sync on", async () => {
    let received = teammateReceivedRules({ toolSyncOff: true });
    mountTabs(teammate(() => received, switching(() => received, (next) => { received = next; }, true)));
    const section = await rulesTileSection();
    await within(section).findByRole("button", { name: /^Reviews/ });
    expect(linesIn(section)).toEqual([SYNC_OFF]);
    expect(section.querySelector(".rules-received-line code")).toHaveTextContent("wenlan rules on");
    expect(within(section).queryByRole("button", { name: /turn.*on|sync/i })).toBeNull();
    const tab = await openTile(section, /^Writing/);
    expect(linesIn(tab)).toEqual([SYNC_OFF]);
    expect(mock.mock.calls.some(([command]) => command === "rules_setup_sync" || command === "team_rules_everywhere")).toBe(false);
    // Switching only confirms the change: the sync-off sentence stays said once.
    await userEvent.click(within(tab).getByRole("checkbox", { name: "Use these on this computer" }));
    expect(await within(tab).findByText("Turned on. Nothing reaches your AI tools while tool sync is off.")).toHaveAttribute("role", "status");
    expect(linesIn(tab)).toEqual([SYNC_OFF]);
    expect(tab.textContent!.split("Tool sync is off").length - 1).toBe(1);
    expect(within(tab).queryByRole("button", { name: "Sync now" })).toBeNull();
    expect(mock.mock.calls.some(([command]) => command === "rules_setup_sync")).toBe(false);
  });

  it("UX-RULE-SHARE-3: a team server not reached says so once over its tiles and in its tabs, with how old the rules are", async () => {
    mountTabs(teammate(teammateReceivedRules({ unreachable: true })));
    const section = await rulesTileSection();
    await within(section).findByRole("button", { name: /^Reviews/ });
    expect(linesIn(section)).toEqual(["Couldn’t reach Acme’s server. Showing the rules received 2d ago."]);
    const tab = await openTile(section, /^Roadmap releases/);
    expect(linesIn(tab)).toEqual(["Couldn’t reach Acme’s server. Showing the rules received 2d ago."]);
    document.body.innerHTML = "";
    mountTabs(teammate(teammateReceivedRules({ unreachable: true })));
    // The other team's tab says nothing of Acme's server.
    const writing = await openTile(await rulesTileSection(), /^Writing/);
    expect(linesIn(writing)).toEqual([]);
  });

  it("UX-RULE-SHARE-3: a time that cannot be read shows no Last updated in the tab, never NaN", async () => {
    const received = teammateReceivedRules();
    received.teams[0].scopes[0].approved_at = "not a date";
    received.teams[0].fetched_at = null;
    received.teams[1].scopes[0].approved_at = undefined;
    received.teams[1].fetched_at = "";
    mountTabs(teammate(received));
    const tab = await openTile(await rulesTileSection(), /^Reviews/);
    expect(tagsOf(tab)).toEqual(["Team: Acme · Everywhere"]);
    expect(tab.textContent).not.toMatch(/NaN|Invalid Date/);
    document.body.innerHTML = "";
    mountTabs(teammate(received));
    const writing = await openTile(await rulesTileSection(), /^Writing/);
    expect(tagsOf(writing)).toEqual(["Team: Fixture team · Everywhere", "Off on this computer"]);
    expect(writing.textContent).not.toMatch(/NaN|Invalid Date/);
  });

  it("UX-RULE-SHARE-3: a received rule's tab is read only, and an Everywhere one holds the team's switch, sent as the person", async () => {
    let received = teammateReceivedRules();
    mountTabs(teammate(() => received, (command, args) => {
      if (command !== "team_rules_everywhere") return undefined;
      received = { ...received, teams: received.teams.map((team) => team.url === args?.team ? { ...team, everywhere_off: !args?.on } : team) };
      return { team: "Fixture team", url: args?.team, on: args?.on };
    }));
    const section = await rulesTileSection();
    const project = await openTile(section, /^Roadmap releases/);
    // A project rule: no switch (it covers Everywhere rules), and nothing to edit, share or remove.
    expect(within(project).queryByRole("checkbox")).toBeNull();
    expect(within(project).queryAllByRole("button")).toHaveLength(0);
    expect(tagsOf(project)).toEqual(["Team: Acme · Roadmap only", "No copy of this repository here", "Last updated 1d ago"]);
    document.body.innerHTML = "";
    mountTabs(teammate(() => received, (command, args) => {
      if (command !== "team_rules_everywhere") return undefined;
      received = { ...received, teams: received.teams.map((team) => team.url === args?.team ? { ...team, everywhere_off: !args?.on } : team) };
      return { team: "Fixture team", url: args?.team, on: args?.on };
    }));
    const tab = await openTile(await rulesTileSection(), /^Writing/);
    expect(within(tab).queryByRole("button", { name: /Share|Stop sharing|Remove|Edit|Delete/ })).toBeNull();
    const use = within(tab).getByRole("checkbox", { name: "Use these on this computer" });
    expect(use).not.toBeChecked();
    expect(tagsOf(tab)).toEqual(["Team: Fixture team · Everywhere", "Off on this computer", "Last updated 5d ago"]);
    expect(within(tab).getByText("This turns all of Fixture team’s rules and skills for every project on or off on this computer.")).toBeInTheDocument();
    await userEvent.click(use);
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_everywhere", { team: "https://fixture.example.test", on: true }));
    expect(await within(tab).findByText("Turned on. Your AI tools here get Fixture team’s Everywhere rules and skills at the next sync.")).toHaveAttribute("role", "status");
    await waitFor(() => expect(within(tab).getByRole("checkbox", { name: "Use these on this computer" })).toBeChecked());
    expect(within(tab).queryByText("Off on this computer")).toBeNull();
    // Sync now is the page's own sync, from here.
    await userEvent.click(within(tab).getByRole("button", { name: "Sync now" }));
    await waitFor(() => expect(mock.mock.calls.some(([command]) => command === "rules_setup_sync")).toBe(true));
    expect(await within(tab).findByText("Tools checked for changes.")).toBeInTheDocument();
  });

  it("UX-RULE-SHARE-9: a locked rule's tile says locked and why in place of Off, its tab names who locked it, and the switch says locked rules stay on", async () => {
    let received = teammateReceivedRules({ locked: true });
    const answer = switching(() => received, (next) => { received = next; });
    mountTabs(teammate(() => received, (command, args) => {
      const answered = answer(command, args) as Record<string, unknown> | undefined;
      return answered && { ...answered, locked_stay: 1 };
    }));
    const section = await rulesTileSection();
    const locked = await within(section).findByRole("button", { name: /^Never push to main/ });
    expect(tagsOf(locked)).toEqual(["Team: Fixture team · Everywhere", "Locked · safety"]);
    // The team's other rule is still off here.
    expect(tagsOf(within(section).getByRole("button", { name: /^Writing/ }))).toEqual(["Team: Fixture team · Everywhere", "Off on this computer"]);
    // One tag at most: with no copy of its repository here, that is said, and the tab says locked.
    expect(tagsOf(within(section).getByRole("button", { name: /^Release keys/ }))).toEqual(["Team: Acme · Roadmap only", "No copy of this repository here"]);
    const tab = await openTile(section, /^Never push to main/);
    expect(linesIn(tab)).toEqual(["Amy locked this rule for Fixture team on Dec 11, 2026, for safety. It stays in your AI tools even when Fixture team’s rules are off here, and wins over your own rules. To change it, offer a change."]);
    // No control removes it: only the team's switch, which says it stays.
    expect(within(tab).queryByRole("button", { name: /Remove|Hide|Delete|Stop sharing/ })).toBeNull();
    expect(within(tab).getByText(/This turns all of Fixture team’s rules and skills for every project on or off on this computer\. Its 1 locked rule stays on either way\./)).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("checkbox", { name: "Use these on this computer" }));
    await userEvent.click(within(tab).getByRole("checkbox", { name: "Use these on this computer" }));
    expect(await within(tab).findByText("Turned off. The next sync takes Fixture team’s other Everywhere rules and skills out of your AI tools here. Its 1 locked rule stays on.")).toHaveAttribute("role", "status");
    // Switched on, the locked tile still says locked, never Off.
    expect(tagsOf(tab)).toContain("Locked · safety");
    document.body.innerHTML = "";
    mountTabs(teammate(teammateReceivedRules({ locked: true })));
    const project = await openTile(await rulesTileSection(), /^Release keys/);
    expect(linesIn(project)).toEqual(["Acme locked this rule on Dec 10, 2026, for permissions. It wins over your own rules in this project. To change it, offer a change."]);
    expect(within(project).queryAllByRole("button")).toHaveLength(0);
    // With tool sync off nothing is in the tools' files: the tab and the
    // switch say so instead of claiming the rule is there.
    document.body.innerHTML = "";
    mountTabs(teammate({ ...teammateReceivedRules({ locked: true }), tool_sync_off: true }));
    const syncOff = await openTile(await rulesTileSection(), /^Never push to main/);
    expect(linesIn(syncOff)).toContain("Amy locked this rule for Fixture team on Dec 11, 2026, for safety. Once tool sync is on, it stays in your AI tools even when Fixture team’s rules are off here, and wins over your own rules. To change it, offer a change.");
    expect(within(syncOff).queryByText(/locked rule stays on either way/)).toBeNull();
  });

  it("UX-RULE-SHARE-8: an admin locks and unlocks a team rule from its received tile; a team they do not govern offers neither", async () => {
    const base = teammateReceivedRules();
    let locked: { heading: string; reason: "safety" | "permissions"; by: string; at: string }[] = [];
    const received = (): Received => ({ ...base, teams: base.teams.map((team) => team.url !== "https://fixture.example.test" ? team
      : { ...team, scopes: team.scopes.map((scope) => ({ ...scope, revision: "rev-fixture", locked })) }) });
    mountTabs(teammate(received, (command, args) => {
      if (command === "team_memberships") return [{ url: "https://fixture.example.test", team: { id: "fx", name: "Fixture team" }, admin: true }, { url: "https://acme.example.test", team: { id: "acme", name: "Acme" } }];
      if (command === "team_rules_lock") {
        locked = [{ heading: String(args?.heading), reason: args?.reason as "safety" | "permissions", by: "Bo", at: "2026-12-11T09:00:00Z" }];
        return { space: args?.space, heading: args?.heading, locked: true, reason: args?.reason, team: "Fixture team" };
      }
      if (command === "team_rules_unlock") { locked = []; return { space: args?.space, heading: args?.heading, locked: false, team: "Fixture team" }; }
      return undefined;
    }));
    const section = await rulesTileSection();
    // Acme is not theirs to govern: its rule's tab has no Lock.
    const acme = await openTile(section, /^Reviews/);
    await waitFor(() => expect(mock.mock.calls.some(([command]) => command === "team_memberships")).toBe(true));
    expect(within(acme).queryByRole("button", { name: "Lock…" })).toBeNull();
    document.body.innerHTML = "";
    mountTabs(teammate(received, (command, args) => {
      if (command === "team_memberships") return [{ url: "https://fixture.example.test", team: { id: "fx", name: "Fixture team" }, admin: true }];
      if (command === "team_rules_lock") {
        locked = [{ heading: String(args?.heading), reason: args?.reason as "safety" | "permissions", by: "Bo", at: "2026-12-11T09:00:00Z" }];
        return { space: args?.space, heading: args?.heading, locked: true, reason: args?.reason, team: "Fixture team" };
      }
      if (command === "team_rules_unlock") { locked = []; return { space: args?.space, heading: args?.heading, locked: false, team: "Fixture team" }; }
      return undefined;
    }));
    const tab = await openTile(await rulesTileSection(), /^Writing/);
    await userEvent.click(await within(tab).findByRole("button", { name: "Lock…" }));
    const dialog = screen.getByRole("dialog", { name: "Lock “Writing” for Fixture team" });
    await userEvent.click(within(dialog).getByRole("radio", { name: "For permissions" }));
    await userEvent.click(within(dialog).getByRole("button", { name: "Lock" }));
    // It goes out as the person, to that one team by its address, on the version received.
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_lock", { space: "everyone", heading: "Writing", reason: "permissions", head: "rev-fixture", team: "https://fixture.example.test", undo: "" }));
    expect(await within(tab).findByText("Locked “Writing” for permissions. Teammates get it at their next sync.")).toHaveAttribute("role", "status");
    await waitFor(() => expect(tagsOf(tab)).toContain("Locked · permissions"));
    await userEvent.click(within(tab).getByRole("button", { name: "Close this message" }));
    await userEvent.click(within(tab).getByRole("button", { name: "Unlock" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unlock", { space: "everyone", heading: "Writing", team: "https://fixture.example.test", undo: "2026-12-11T09:00:00Z", copies: [] }));
    expect(await within(tab).findByText(/^Unlocked “Writing”\./)).toHaveAttribute("role", "status");
    expect(within(tab).getByRole("button", { name: "Undo unlocking “Writing”" })).toBeInTheDocument();
  });

  it("UX-RULE-SHARE-8, UX-RULE-SHARE-9: a received short rule and the rule after it are two tiles; an admin unlocks the locked one by its own heading", async () => {
    const base = teammateReceivedRules();
    const received: Received = { ...base, teams: base.teams.filter((team) => team.url === "https://fixture.example.test").map((team) => ({ ...team, everywhere_off: false,
      scopes: team.scopes.map((scope) => ({ ...scope, revision: "rev-fixture", markdown: `## Safety\n\nNever force push\n# Ask first\n\n${scope.markdown}`,
        locked: [{ heading: "Safety", reason: "safety" as const, by: "Bo", at: "2026-12-11T09:00:00Z" }] })) })) };
    mountTabs(teammate(received, (command, args) => {
      if (command === "team_memberships") return [{ url: "https://fixture.example.test", team: { id: "fx", name: "Fixture team" }, admin: true }];
      if (command === "team_rules_unlock") return { space: args?.space, heading: args?.heading, locked: false, team: "Fixture team", was: "safety" };
      return undefined;
    }));
    const section = await rulesTileSection();
    const writing = await within(section).findByRole("button", { name: /^Writing/ });
    expect(tagsOf(writing)).toEqual(["Team: Fixture team · Everywhere"]);
    expect(writing).not.toHaveTextContent("Never force push");
    expect(tagsOf(within(section).getByRole("button", { name: /^Safety/ }))).toEqual(["Team: Fixture team · Everywhere", "Locked · safety"]);
    const tab = await openTile(section, /^Safety/);
    expect(tab).toHaveTextContent("Never force push");
    // All the lock covers shows, a `#` line the tile leaves out included.
    expect(tab).toHaveTextContent("Ask first");
    expect(tab).not.toHaveTextContent("Say the main point first.");
    expect(linesIn(tab).filter((line) => line?.startsWith("Bo locked this rule for Fixture team"))).toHaveLength(1);
    await userEvent.click(await within(tab).findByRole("button", { name: "Unlock" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unlock", { space: "everyone", heading: "Safety", team: "https://fixture.example.test", undo: "2026-12-11T09:00:00Z", copies: [] }));
    expect(await within(tab).findByText(/^Unlocked “Safety”\./)).toHaveAttribute("role", "status");
  });

  it("UX-RULE-SHARE-8: an admin away from the team's host sees a lock that does not hold as inactive, with Unlock and no Undo", async () => {
    const base = teammateReceivedRules();
    const received: Received = { ...base, teams: base.teams.filter((team) => team.url === "https://fixture.example.test").map((team) => ({ ...team, everywhere_off: false,
      scopes: team.scopes.map((scope) => ({ ...scope, revision: "rev-fixture", markdown: `## Safety\n\nNever force push\n\n${scope.markdown}`,
        inactive: [{ heading: "Safety", reason: "safety" as const, by: "Bo", at: "2026-12-11T09:00:00Z" }] })) })) };
    mountTabs(teammate(received, (command, args) => {
      if (command === "team_memberships") return [{ url: "https://fixture.example.test", team: { id: "fx", name: "Fixture team" }, admin: true }];
      if (command === "team_rules_unlock") return { space: args?.space, heading: args?.heading, locked: false, team: "Fixture team", was: "safety" };
      return undefined;
    }));
    const section = await rulesTileSection();
    expect(tagsOf(await within(section).findByRole("button", { name: /^Safety/ }))).toEqual(["Team: Fixture team · Everywhere", "Lock inactive"]);
    const tab = await openTile(section, /^Safety/);
    expect(within(tab).getByText("Lock inactive. Teammates receive this as an ordinary rule. Fix the headings or close the open code block.")).toBeInTheDocument();
    expect(within(tab).queryByRole("button", { name: "Lock…" })).toBeNull();
    await userEvent.click(await within(tab).findByRole("button", { name: "Unlock" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_unlock", { space: "everyone", heading: "Safety", team: "https://fixture.example.test", undo: "2026-12-11T09:00:00Z", copies: [] }));
    expect(await within(tab).findByText(/^Unlocked “Safety”\./)).toBeInTheDocument();
    expect(within(tab).queryByRole("button", { name: /^Undo/ })).toBeNull();
  });

  it("UX-RULE-SHARE-3: a refused switch shows the daemon's reason and the terminal command", async () => {
    mountTabs(teammate(teammateReceivedRules(), (command) => {
      if (command === "team_rules_everywhere") throw new Error(`HTTP PUT /api/team/rules/everywhere returned 422: ${JSON.stringify({ error: "only the person using the daemon on this computer can switch a team's Everywhere rules" })}`);
      return undefined;
    }));
    const tab = await openTile(await rulesTileSection(), /^Reviews/);
    const use = within(tab).getByRole("checkbox", { name: "Use these on this computer" });
    expect(use).toBeChecked();
    await userEvent.click(use);
    const alert = await within(tab).findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t change this: only the person using the daemon on this computer can switch a team's Everywhere rules");
    expect(alert.querySelector("code")).toHaveTextContent('wenlan team rules everywhere off --team "Acme"');
    expect(within(tab).getByRole("checkbox", { name: "Use these on this computer" })).toBeChecked();
  });

  it("UX-RULE-SHARE-3: Sync now after the switch says when files still need attention, and a failed sync gives the terminal command", async () => {
    let received = teammateReceivedRules();
    let sync: () => unknown = () => ({ blocked: ["~/.cursor/rules/wenlan.mdc"] });
    const answer = switching(() => received, (next) => { received = next; });
    mountTabs(teammate(() => received, (command, args) => command === "rules_setup_sync" ? sync() : answer(command, args)));
    const tab = await openTile(await rulesTileSection(), /^Reviews/);
    await userEvent.click(within(tab).getByRole("checkbox", { name: "Use these on this computer" }));
    await userEvent.click(await within(tab).findByRole("button", { name: "Sync now" }));
    expect(await within(tab).findByText("Some files still need attention.")).toHaveAttribute("role", "status");
    expect(within(tab).queryByText("Tools checked for changes.")).toBeNull();
    document.body.innerHTML = "";
    sync = () => { throw new Error("HTTP POST /api/rules/setup/sync returned 500"); };
    mountTabs(teammate(() => received, (command, args) => command === "rules_setup_sync" ? sync() : answer(command, args)));
    const again = await openTile(await rulesTileSection(), /^Reviews/);
    await userEvent.click(within(again).getByRole("checkbox", { name: "Use these on this computer" }));
    await userEvent.click(await within(again).findByRole("button", { name: "Sync now" }));
    const alert = await within(again).findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t finish the change.");
    expect(alert.querySelector("code")).toHaveTextContent("wenlan rules status --sync");
  });

  it("UX-RULE-SHARE-3: two teams with the same name keep their own tiles, and each tab's switch and command name its team by address", async () => {
    let received = twoAcmes();
    const sent: unknown[] = [];
    const answer = switching(() => received, (next) => { received = next; });
    mountTabs(teammate(() => received, (command, args) => {
      if (command !== "team_rules_everywhere") return undefined;
      sent.push(args);
      if (args?.on === false) throw new Error(`HTTP PUT /api/team/rules/everywhere returned 422: ${JSON.stringify({ error: "the settings file could not be written" })}`);
      return answer(command, args);
    }));
    const section = await rulesTileSection();
    await within(section).findAllByRole("button", { name: /^Reviews/ });
    const reviews = within(section).getAllByRole("button", { name: /^Reviews/ });
    expect(reviews).toHaveLength(2);
    expect(reviews.map((tile) => tile.closest("li")!.getAttribute("data-rule-key"))).toEqual([
      expect.stringContaining("https://acme.example.test"), expect.stringContaining("https://acme-two.example.test")]);
    // The second Acme's tab: its switch sends its own address.
    await userEvent.click(reviews[1]);
    const tab = (await screen.findByRole("heading", { level: 1 })).closest<HTMLElement>(".tile-tab")!;
    expect(within(tab).getByText("- Review from the second Acme.".slice(2))).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("checkbox", { name: "Use these on this computer" }));
    await waitFor(() => expect(sent).toEqual([{ team: "https://acme-two.example.test", on: true }]));
    // A refusal names the team by its address, since a name two teams share is refused.
    await waitFor(() => expect(within(tab).getByRole("checkbox", { name: "Use these on this computer" })).toBeChecked());
    await userEvent.click(within(tab).getByRole("checkbox", { name: "Use these on this computer" }));
    const alert = await within(tab).findByRole("alert");
    expect(sent[sent.length - 1]).toEqual({ team: "https://acme-two.example.test", on: false });
    expect(alert.querySelector("code")).toHaveTextContent(/^wenlan team rules everywhere off --team https:\/\/acme-two\.example\.test$/);
  });
});

describe("UX-RULE-SHARE-4: on the team owner's computer each open offer is a tile with Accept and Not now", () => {
  /** The owner's computer hosting Acme, with these open offers; a decision
   *  takes the offer off the list unless `answer` answers it first. */
  let acceptNote: string | null = null;
  beforeEach(() => { acceptNote = null; });
  const owning = (start: TeamRulesHostProposal[] = ownerOffers(), answer: (command: string, args?: Record<string, unknown>) => unknown = () => undefined): Fixture => {
    const owner = createOwnerRulesFixture();
    let offers = start;
    return (command, args, clear) => {
      const answered = answer(command, args);
      if (answered !== undefined) return answered;
      if (command === "team_status") return HOSTED_TEAM_STATUS;
      if (command === "team_rules_shared") return hostedTeamRules();
      if (command === "team_rules_proposals") return offers;
      if (command === "team_rules_decide") {
        offers = offers.filter((offer) => offer.id !== args?.id);
        return { space: "everyone", accepted: !!args?.accept, note: acceptNote };
      }
      return owner(command, args, clear);
    };
  };
  function RulesWithTabs() {
    const [open, setOpen] = useState<{ key: string; title: string } | null>(null);
    const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn() };
    return open
      ? <><button type="button" onClick={() => setOpen(null)}>Back</button>
        <RuleTabView key={open.key} tileKey={open.key} title={open.title} onBackToList={() => setOpen(null)} onOpenTile={(key, title) => setOpen({ key, title })} /></>
      : <SectionListPage section="rules" {...handlers} onOpenRule={(key, title) => setOpen({ key, title })} />;
  }
  const mountTabs = (fixture: Fixture) => {
    mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(HELD_SKILLS_KEY, OWNER_SKILLS);
    render(<QueryClientProvider client={client}><RulesWithTabs /></QueryClientProvider>);
  };
  const offerTiles = async (section: HTMLElement) => {
    await waitFor(() => expect(section.querySelectorAll("[data-offer]").length).toBeGreaterThan(0));
    return [...section.querySelectorAll<HTMLElement>("[data-offer]")];
  };
  const tagsOf = (element: HTMLElement) => [...element.querySelectorAll(".skills-tile-tag")].map((tag) => tag.textContent);
  const openTile = async (section: HTMLElement, name: RegExp) => {
    await userEvent.click(await within(section).findByRole("button", { name }));
    return (await screen.findByRole("heading", { level: 1 })).closest<HTMLElement>(".tile-tab")!;
  };

  it("UX-RULE-SHARE-4: each open offer is one tile among the team tiles, under All only, with where it applies and who offers it", async () => {
    const { onOpenRule } = mount(false, owning());
    const section = await rulesTileSection();
    const tiles = await offerTiles(section);
    expect(tiles.map((tile) => tile.querySelector(".skills-tile-title")?.textContent)).toEqual(["Change to Reviews", "Change to Release notes", "Change to Writing"]);
    expect(tiles.map(tagsOf)).toEqual([
      ["Team: Acme", "Offered by Amy"],
      ["Team: Acme · Roadmap", "Offered by Amy’s AI tool"],
      ["Team: Acme", "Offered by Amy"],
    ]);
    // Among the team tiles: after the hosted team's own rules, marked as team tiles.
    const all = [...section.querySelectorAll<HTMLElement>(".skills-list-tiles > .skills-list-tile")];
    expect(all.indexOf(tiles[0])).toBeGreaterThan(all.findIndex((tile) => tile.textContent?.includes("Roadmap releases")));
    expect(tiles.every((tile) => tile.hasAttribute("data-team"))).toBe(true);
    await userEvent.click(within(tiles[0]).getByRole("button"));
    expect(onOpenRule).toHaveBeenCalledExactlyOnceWith("offer-offer-amy-reviews", "Change to Reviews");
    await userEvent.click(within(section).getByRole("button", { name: /^Shared · \d+$/ }));
    expect(section.querySelector("[data-offer]")).toBeNull();
  });

  it("UX-RULE-SHARE-7: on an admin's own computer the same offer tiles show, named by their team, and Accept goes out as the person", async () => {
    const owner = createOwnerRulesFixture();
    let offers = ownerOffers().map((offer) => ({ ...offer, team: "Acme" }));
    const admin: Fixture = (command, args, clear) => {
      // This computer hosts no team; its person is an admin of Acme.
      if (command === "team_status") return { spaces: [], members: [] };
      if (command === "team_memberships") return [{ url: "https://acme.example.test", team: { id: "acme", name: "Acme" }, admin: true }];
      if (command === "team_rules_shared") throw new Error("team_rules_shared is the host's only");
      if (command === "team_rules_proposals") return offers;
      if (command === "team_rules_decide") {
        offers = offers.filter((offer) => offer.id !== args?.id);
        // A note here is about this computer's tool files, not a repository the team lacks.
        return { space: "everyone", accepted: !!args?.accept, note: "accepted; some tool files were not updated" };
      }
      return owner(command, args, clear);
    };
    mountTabs(admin);
    const section = await rulesTileSection();
    const tiles = await offerTiles(section);
    expect(tiles.map(tagsOf)).toEqual([
      ["Team: Acme", "Offered by Amy"],
      ["Team: Acme · Roadmap", "Offered by Amy’s AI tool"],
      ["Team: Acme", "Offered by Amy"],
    ]);
    expect(mock.mock.calls.some(([command]) => command === "team_rules_shared")).toBe(false);
    const tab = await openTile(section, /^Change to Reviews/);
    const received = mock.mock.calls.filter(([command]) => command === "team_rules_received").length;
    await userEvent.click(within(tab).getByRole("button", { name: "Accept" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_decide", { id: "offer-amy-reviews", accept: true }));
    // The note is about this computer's own tool files, never a repository the team lacks.
    expect(await screen.findByText(/^Accepted\. Teammates get it at their next sync; your own AI tools here were not updated yet/)).toBeInTheDocument();
    expect(screen.queryByText(/once a repository is linked/)).toBeNull();
    // The accepted text comes back to this computer as the team's received
    // rules, so they are read again.
    await waitFor(() => expect(mock.mock.calls.filter(([command]) => command === "team_rules_received").length).toBeGreaterThan(received));
  });

  it("UX-RULE-SHARE-7: when the offers cannot be read, the Rules list says so with the terminal command", async () => {
    const owner = createOwnerRulesFixture();
    mount(false, (command, args, clear) => {
      if (command === "team_status") return { spaces: [], members: [] };
      if (command === "team_memberships") return [{ url: "https://acme.example.test", team: { id: "acme", name: "Acme" }, admin: true }];
      if (command === "team_rules_proposals") throw new Error("The team server could not be reached.");
      return owner(command, args, clear);
    });
    expect(await screen.findByText(/The changes teammates offered could not be read\./)).toBeInTheDocument();
    expect(screen.getByText("wenlan team rules proposals")).toBeInTheDocument();
  });

  it("UX-RULE-SHARE-7: a teammate who is not an admin is not asked for offers", async () => {
    const owner = createOwnerRulesFixture();
    mount(false, (command, args, clear) => {
      if (command === "team_status") return { spaces: [], members: [] };
      if (command === "team_memberships") return [{ url: "https://acme.example.test", team: { id: "acme", name: "Acme" } }];
      return owner(command, args, clear);
    });
    await rulesTileSection();
    await waitFor(() => expect(mock.mock.calls.some(([command]) => command === "team_memberships")).toBe(true));
    expect(mock.mock.calls.some(([command]) => command === "team_rules_proposals")).toBe(false);
  });

  it("UX-RULE-SHARE-4: an offer with no name recorded says a teammate, or a teammate's AI tool", async () => {
    const [person, ai] = ownerOffers();
    mount(false, owning([{ ...person, author_name: null }, { ...ai, author_name: null }]));
    const tiles = await offerTiles(await rulesTileSection());
    expect(tiles.map(tagsOf)).toEqual([["Team: Acme", "Offered by a teammate"], ["Team: Acme · Roadmap", "Offered by a teammate’s AI tool"]]);
  });

  it("UX-RULE-SHARE-4: the offer's tab shows each changed group now and after, and Accept sends the decision as the person", async () => {
    mountTabs(owning());
    const tab = await openTile(await rulesTileSection(), /^Change to Reviews/);
    expect(within(tab).getByRole("heading", { level: 1, name: "Change to Reviews" })).toBeInTheDocument();
    expect(tagsOf(tab)).toEqual(["Team: Acme", "Offered by Amy"]);
    const change = tab.querySelector<HTMLElement>(".rules-offer-change")!;
    expect(within(change).getByRole("heading", { level: 2, name: "Reviews" })).toBeInTheDocument();
    const [now, after] = [...change.querySelectorAll<HTMLElement>(".rules-offer-side")];
    expect(now).toHaveTextContent(/^Now ?Ask for a second review on schema changes\.$/);
    expect(after).toHaveTextContent(/^After ?Ask for a second review on schema changes\. ?Keep pull requests small\.$/);
    await userEvent.click(within(tab).getByRole("button", { name: "Accept" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_decide", { id: "offer-amy-reviews", accept: true }));
    // Read again, the offer is gone; the tab says what the answer did, with the way back.
    expect(await screen.findByText("Accepted. Teammates get it at their next sync.")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("button", { name: "Accept" })).toBeNull());
    await userEvent.click(screen.getByRole("button", { name: "Back" }));
    const tiles = await offerTiles(await rulesTileSection());
    expect(tiles.map((tile) => tile.querySelector(".skills-tile-title")?.textContent)).toEqual(["Change to Release notes", "Change to Writing"]);
  });

  it("UX-RULE-SHARE-4: a change to lines a tile hides shows them as written, and an Everywhere accept with a note never speaks of a repository", async () => {
    const hidden = "- Never force-push.\n# Ask Amy first\n<!-- Ben agreed -->";
    mountTabs(owning([{ ...ownerOffers()[0], changes: [{ heading: "Pushing", before: "- Never force-push.", after: hidden }] }]));
    const tab = await openTile(await rulesTileSection(), /^Change to Pushing/);
    const [now, after] = [...tab.querySelectorAll<HTMLElement>(".rules-offer-side")];
    expect(now).toHaveTextContent(/^Now ?Never force-push\.$/);
    expect(after.querySelector(".lock-covered-text")?.textContent).toBe(hidden);
    acceptNote = "accepted; some tool files were not updated and need your attention: see `wenlan rules status`";
    await userEvent.click(within(tab).getByRole("button", { name: "Accept" }));
    expect(await screen.findByText("Accepted. Teammates get it at their next sync; your own AI tools here were not updated yet, and the Rules page says why.")).toBeInTheDocument();
  });

  it("UX-RULE-SHARE-4: Not now sets the offer aside, and a new group shows only what it adds", async () => {
    mountTabs(owning());
    const tab = await openTile(await rulesTileSection(), /^Change to Release notes/);
    const sides = [...tab.querySelectorAll<HTMLElement>(".rules-offer-side")];
    expect(sides).toHaveLength(1);
    expect(sides[0]).toHaveTextContent(/^New ?Write one line per change, in plain words\.$/);
    await userEvent.click(within(tab).getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_decide", { id: "offer-amy-ai-roadmap", accept: false }));
    expect(await screen.findByText("Set aside. The team’s rules stay as they were.")).toBeInTheDocument();
  });

  it("UX-RULE-SHARE-4: a stale offer shows only Not now, with the reason", async () => {
    mountTabs(owning());
    const tab = await openTile(await rulesTileSection(), /^Change to Writing/);
    expect(within(tab).queryByRole("button", { name: "Accept" })).toBeNull();
    expect(within(tab).getAllByRole("button").map((button) => button.textContent)).toEqual(["Not now"]);
    expect(tab).toHaveTextContent("The team’s rules changed after this was offered. Choose Not now and ask Amy to offer again.");
  });

  it("UX-RULE-SHARE-4: a team rule an offer changes says so in its tab, and the line opens the offer", async () => {
    mountTabs(owning());
    const section = await rulesTileSection();
    await offerTiles(section);
    const tab = await openTile(section, /^Reviews.*Team: Acme/);
    const line = await within(tab).findByRole("button", { name: "Amy offers a change to this rule" });
    // Only the offer that changes this group: not the one on Writing.
    expect(within(tab).getAllByRole("button", { name: /offers a change/ })).toHaveLength(1);
    await userEvent.click(line);
    expect(await screen.findByRole("heading", { level: 1, name: "Change to Reviews" })).toBeInTheDocument();
  });

  it("UX-RULE-SHARE-4: a refused answer shows the daemon's message and the terminal command", async () => {
    mountTabs(owning(ownerOffers(), (command) => {
      if (command === "team_rules_decide") throw new Error(`HTTP POST /api/team/rules/proposals/offer-amy-reviews/decision returned 409: ${JSON.stringify({ error: "this change was offered on an older version of the Rules page" })}`);
      return undefined;
    }));
    const tab = await openTile(await rulesTileSection(), /^Change to Reviews/);
    await userEvent.click(within(tab).getByRole("button", { name: "Accept" }));
    const alert = await within(tab).findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t answer this: this change was offered on an older version of the Rules page");
    expect(alert.querySelector("code")).toHaveTextContent(/^wenlan team rules proposals decide offer-amy-reviews --accept$/);
    await userEvent.click(within(tab).getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(within(tab).getByRole("alert").querySelector("code")).toHaveTextContent(/--not-now$/));
  });

  it("UX-RULE-SHARE-4: an offer's tile previews the first line it adds, or the first it takes out", async () => {
    const [person, ai] = ownerOffers();
    const takeOut = { ...person, id: "offer-amy-takeout", changes: [{ heading: "Reviews", before: "- Ask for a second review on schema changes.\n- Keep pull requests small.", after: "- Keep pull requests small." }] };
    mount(false, owning([person, ai, takeOut]));
    const tiles = await offerTiles(await rulesTileSection());
    // Not the group's first line (unchanged), but the one the offer adds.
    expect(tiles.map((tile) => tile.querySelector(".skills-tile-description")?.textContent)).toEqual([
      "Keep pull requests small.", "Write one line per change, in plain words.", "Taken out: Ask for a second review on schema changes."]);
  });

  it("UX-RULE-SHARE-4: the owner's own waiting change reads Your change, keeps Accept and Not now, and its rule says it waits", async () => {
    mountTabs(owning([...ownerOffers(), ownerOwnChange()]));
    const section = await rulesTileSection();
    const tiles = await offerTiles(section);
    const own = tiles.find((tile) => tile.querySelector(".skills-tile-title")?.textContent === "Change to Roadmap releases")!;
    expect(tagsOf(own)).toEqual(["Team: Acme · Roadmap", "Your change"]);
    expect(section).not.toHaveTextContent("Offered by Sam");
    const rule = await openTile(section, /^Roadmap releases.*Team: Acme/);
    const line = await within(rule).findByRole("button", { name: "You have a change waiting for this rule" });
    await userEvent.click(line);
    const tab = (await screen.findByRole("heading", { level: 1, name: "Change to Roadmap releases" })).closest<HTMLElement>(".tile-tab")!;
    expect(tagsOf(tab)).toEqual(["Team: Acme · Roadmap", "Your change"]);
    expect(within(tab).getAllByRole("button").map((button) => button.textContent)).toEqual(["Accept", "Not now"]);
    // A Space with no repository linked: teammates' AI tools get it only once
    // one is linked; the daemon's English note is not shown as is.
    acceptNote = "accepted; not in any repository's tool files yet — bind a repository to this Space";
    await userEvent.click(within(tab).getByRole("button", { name: "Accept" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("team_rules_decide", { id: "change-owner-roadmap", accept: true }));
    expect(await screen.findByText("Accepted. Teammates’ AI tools get it once a repository is linked to this Space.")).toBeInTheDocument();
    expect(screen.queryByText(/bind a repository/)).not.toBeInTheDocument();
  });

  it("UX-RULE-SHARE-4: a stale change of the owner's own asks the owner to make it again", async () => {
    mountTabs(owning([{ ...ownerOwnChange(), stale: true }]));
    const tab = await openTile(await rulesTileSection(), /^Change to Roadmap releases/);
    expect(tab).toHaveTextContent("The team’s rules changed after you made this change. Choose Not now and make it again.");
  });

  it("UX-RULE-SHARE-4: a whole-text change reaches the general rule only when it is the page's only rule", () => {
    const t = ((key: string) => key) as unknown as TFunction;
    const whole = (space: string, markdown: string): TeamRulesHostProposal => ({ ...ownerOffers()[0], id: `whole-${space}`, space, markdown,
      changes: [{ heading: null, before: "x", after: markdown }] });
    const general = (space: string, markdown: string) => teamRuleEntries({ team: "Acme", scopes: [{ space, head: "h", markdown }] }, undefined, t)
      .find((entry) => entry.shareHeading === undefined)!;
    const mixed = "- Lead line.\n\n## Reviews\n\n- Read twice.\n";
    const lone = "- Lead line.\n";
    const team = { team: "Acme", scopes: [{ space: "everyone", head: "h", markdown: mixed }, { space: "Roadmap", head: "h", markdown: lone }] };
    const offers = [whole("everyone", "## Writing\n```\nopen"), whole("Roadmap", "- Lead line, changed.\n```")];
    expect(offersTouching(offers, general("everyone", mixed), team)).toEqual([]);
    expect(offersTouching(offers, general("Roadmap", lone), team).map((offer) => offer.id)).toEqual(["whole-Roadmap"]);
    // An offer on a rule reaches that rule's tile only, also with a short one-line rule just before it.
    const short = "## Safety\n\nNever force push\n\n## Reviews\n\n- Read twice.\n";
    const tiles = teamRuleEntries({ team: "Fixture team", scopes: [{ space: "everyone", head: "h", markdown: short }] }, undefined, t);
    expect(tiles.map((entry) => [entry.shareHeading, entry.body])).toEqual([["Safety", "Never force push"], ["Reviews", "- Read twice."]]);
    const onReviews = { ...offers[0], id: "reviews", changes: [{ heading: "Reviews", before: "- Read twice.", after: "- Read it twice." }] };
    const shortTeam = { team: "Fixture team", scopes: [{ space: "everyone", head: "h", markdown: short }] };
    expect(tiles.map((entry) => offersTouching([onReviews], entry, shortTeam).length)).toEqual([0, 1]);
    // A change to the general group itself still reaches its tile.
    const lead = { ...offers[0], id: "lead", changes: [{ heading: null, before: "- Lead line.", after: "- Lead line, changed." }] };
    expect(offersTouching([lead], general("everyone", mixed), team).map((offer) => offer.id)).toEqual(["lead"]);    // UX-RULE-SHARE-7: an offer to a team hosted elsewhere never marks a
    // tile hosted here, even on a Space of the same name.
    expect(offersTouching([{ ...lead, team: "Other" }], general("everyone", mixed), team)).toEqual([]);
  });
});

describe("ruleSetByText", () => {
  it("keeps the date together when the line wraps", () => {
    const t = i18n.getFixedT("en");
    const time = Math.floor(new Date(new Date().getFullYear(), 11, 22).getTime() / 1000);
    const text = ruleSetByText(t, "en", { author: null, proposer: "Codex rules file", confirmer: null, pages: [], time } as never);
    expect(text).toBe("Brought in from Codex ·\u00a0Dec\u00a022");
  });
});
