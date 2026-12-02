// SPDX-License-Identifier: AGPL-3.0-only
// The Rules page on a setup shaped like a real one (preview/rulesOwnerFixture.ts):
// what waits is one list whose pill counts its rows, the plan is one row whose
// Apply takes its "Also does" steps, the twenty Spaces are one closed row, and
// the 37 skills stay off the page.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import { SectionListPage } from "../pages/SectionListPage";
import { HELD_SKILLS_KEY } from "./FindSkillsView";
import { storeRuleCount } from "./RulesStoreList";
import { createOwnerRulesFixture, OWNER_GROUPS, OWNER_PAGES, OWNER_PLAN, OWNER_SKILLS, OWNER_TOOL_RULES } from "../../../../preview/rulesOwnerFixture";

const mock = vi.mocked(invoke);

function mount(clear = false, fixture = createOwnerRulesFixture()) {
  mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, clear));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  // The sidebar always loads the held skills; Rules must not list them from that cache.
  client.setQueryData(HELD_SKILLS_KEY, OWNER_SKILLS);
  const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn() };
  render(<QueryClientProvider client={client}><SectionListPage section="rules" {...handlers} /></QueryClientProvider>);
  return handlers;
}

async function needList() {
  const list = await screen.findByRole("region", { name: "To review" });
  await waitFor(() => expect(list.querySelector('[data-row="spaces"]')).not.toBeNull());
  return list;
}

const row = (list: HTMLElement, title: string) => {
  const found = [...list.querySelectorAll<HTMLElement>(".rules-need-title")].find((element) => element.textContent === title);
  if (!found) throw new Error(`no row "${title}"`);
  return found.closest("li")!;
};

beforeEach(async () => {
  mock.mockReset();
  localStorage.clear();
  await i18n.changeLanguage("en");
});

describe("UX-SKILL-19, UX-SKILL-25: the Rules page on a real-shape setup", () => {
  it("UX-SKILL-19: the pill counts exactly the rows of the one list, and no banner or tool rows repeat them", async () => {
    mount();
    const list = await needList();
    const rows = [...list.querySelectorAll(".rules-need-row")];
    // The plan (with the Codex file folded in), harness-retro, the Muse Code file,
    // the skill proposal and the Spaces. The held move of page rules is no row.
    expect(rows.map((item) => item.querySelector(".rules-need-title")?.textContent)).toEqual([
      "Claude Code proposes new rules", "Claude Code changed harness-retro", "Muse Code rules file was removed",
      "Skill proposal: ship", "20 Spaces have rules from your pages",
    ]);
    expect(screen.getByRole("button", { name: `Used by 8 tools · ${rows.length} need you` })).toBeInTheDocument();
    expect(screen.queryByText(/is waiting for you|are waiting for you/)).toBeNull();
    expect(screen.queryByText(/Move 2 rules/)).toBeNull();
    expect(document.querySelector(".rules-setup-problems")).toBeNull();
    // Sync can't fix the stuck tools, so it is not offered.
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
  });

  it("UX-SKILL-25, UX-SKILL-40: the plan row lists its parts and its Also does line, and folds in the Codex card", async () => {
    mount();
    const list = await needList();
    const plan = row(list, "Claude Code proposes new rules");
    expect([...plan.querySelectorAll(".rules-need-parts li")].map((item) => item.textContent)).toEqual([
      "Shared rules: 3 sections rewritten", "Claude Code and Codex: own lines updated", "4 rules to read when needed",
      "Puts back the Codex rules file",
    ]);
    expect(within(list).queryByText("Codex rules file was removed")).toBeNull();
    // A plan that needs its steps has one yes: Apply. There is no "without these".
    expect(within(plan).getAllByRole("button").map((button) => button.textContent)).toEqual(["See changes", "Apply", "No"]);
    expect(within(plan).queryByRole("button", { name: /without/i })).toBeNull();
  });

  it("UX-SKILL-25: See changes shows the exact text, and Apply sends the plan with its steps", async () => {
    mount();
    const user = userEvent.setup();
    const list = await needList();
    const plan = row(list, "Claude Code proposes new rules");
    await user.click(within(plan).getByRole("button", { name: "See changes" }));
    expect(await within(plan).findByText(/Act on a clear request and carry it through to the end\./)).toBeInTheDocument();
    expect(within(plan).getByRole("button", { name: "Hide changes" })).toBeInTheDocument();
    await user.click(within(plan).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_apply_personal_plan",
      { planId: OWNER_PLAN.id, expectedPlan: OWNER_PLAN, withAlso: true }));
    // The plan and the Codex card it answered leave the list together.
    await waitFor(() => expect(within(list).queryByText("Claude Code proposes new rules")).toBeNull());
    expect(within(list).queryByText(/Codex rules file/)).toBeNull();
  });

  it("UX-SKILL-1, UX-SKILL-25: the Spaces row starts closed; opened it lists each Space and only then offers Accept all", async () => {
    mount();
    const user = userEvent.setup();
    const list = await needList();
    const spaces = row(list, "20 Spaces have rules from your pages");
    expect(within(spaces).queryByRole("button", { name: "Accept all" })).toBeNull();
    expect(within(spaces).queryByText("writing")).toBeNull();
    await user.click(within(spaces).getByRole("button", { name: "Review" }));
    const writing = within(spaces).getByRole("button", { name: "writing · 18 rules" });
    expect(within(spaces).getAllByRole("button", { name: /^Accept the rules for / })).toHaveLength(20);
    // Accept all sits after the Spaces.
    const acceptAll = within(spaces).getByRole("button", { name: "Accept all" });
    expect(writing.compareDocumentPosition(acceptAll) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // A Space's rules show on press.
    await user.click(writing);
    expect(within(spaces).getByText("writing: keep rule 18 short and plain.")).toBeInTheDocument();
    // Accept all is the per-Space accept, once per Space, for that Space only.
    await user.click(acceptAll);
    await waitFor(() => expect(mock.mock.calls.filter(([command]) => command === "accept_space_rules")).toHaveLength(20));
    expect(mock).toHaveBeenCalledWith("accept_space_rules", { spaceId: "space-writing", thisSpaceOnly: true });
  });

  it("UX-SKILL-19: lists the 55 shared rules in closed groups, 32 for one tool, one line per Space, and no skills", async () => {
    const handlers = mount();
    const store = await screen.findByRole("region", { name: "Rules every tool gets · 55" });
    const groups = [...store.querySelectorAll<HTMLDetailsElement>(":scope > details")];
    // General holds no rule, so it is not listed; every group starts closed.
    expect(groups.map((group) => group.querySelector("summary")?.textContent)).toEqual(OWNER_GROUPS.map(([name, count]) => `${name}${count} rules`));
    expect(groups.every((group) => !group.open)).toBe(true);
    const oneTool = within(store).getByRole("group", { name: "Only for one tool · 32" });
    expect([...oneTool.querySelectorAll("summary")].map((summary) => summary.textContent)).toEqual(["Claude Code12 rules", "Codex5 rules", "Gemini CLI9 rules", "Muse Code6 rules"]);
    const spaces = await screen.findByRole("list", { name: "Only for one Space" });
    expect(within(spaces).getAllByRole("button").map((button) => button.textContent).sort()).toEqual(["Wenlan", "research", "teaching"]);
    await userEvent.click(within(spaces).getByRole("button", { name: "Open research" }));
    expect(handlers.onOpenPage).toHaveBeenCalledWith(expect.objectContaining({ id: "owner-how-research" }));
    // The 37 skills belong on Skills.
    expect(screen.queryByText(/owner-skill-/)).toBeNull();
    // The page's totals add up to the sidebar's Rules count: pages plus the store's rules.
    const overview = await (mock.getMockImplementation()!("rules_setup_personal_overview") as Promise<Parameters<typeof storeRuleCount>[0]>);
    expect(storeRuleCount(overview)).toBe(55 + OWNER_TOOL_RULES.reduce((sum, [, count]) => sum + count, 0));
    const rulesPages = OWNER_PAGES.filter((page) => !page.storage_path?.startsWith("Skills/")).length;
    expect(document.querySelectorAll(".section-list-pages li")).toHaveLength(rulesPages);
  });

  it("UX-SKILL-19: with nothing waiting the list and the pill are gone and the line names who uses the rules", async () => {
    mount(true);
    expect(await screen.findByRole("button", { name: "Used by 8 tools" })).toBeInTheDocument();
    await screen.findByRole("region", { name: "Rules every tool gets · 55" });
    expect(screen.queryByRole("region", { name: "To review" })).toBeNull();
    expect(screen.queryByText(/need you|needs you/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
  });
});
