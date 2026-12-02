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
import Sidebar from "../Sidebar";
import { SectionListPage } from "../pages/SectionListPage";
import { HELD_SKILLS_KEY } from "./FindSkillsView";
import { createOwnerRulesFixture, OWNER_GROUPS, OWNER_PLAN, OWNER_SKILLS, OWNER_SPACES } from "../../../../preview/rulesOwnerFixture";

vi.mock("../IdentityCard", () => ({ default: () => null }));

const mock = vi.mocked(invoke);
type Fixture = ReturnType<typeof createOwnerRulesFixture>;

function mount(clear = false, fixture: Fixture = createOwnerRulesFixture(), withSidebar = false) {
  mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, clear));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  // The sidebar always loads the held skills; Rules must not list them from that cache.
  client.setQueryData(HELD_SKILLS_KEY, OWNER_SKILLS);
  const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn() };
  render(<QueryClientProvider client={client}>
    {withSidebar && <Sidebar hidden={false} mode="labels" onEntityClick={() => {}} onNavigateGraph={() => {}} onNavigatePages={() => {}}
      onNavigateSkills={() => {}} onNavigateRules={() => {}} onNavigateSpaces={() => {}} />}
    <SectionListPage section="rules" {...handlers} />
  </QueryClientProvider>);
  return { ...handlers, client };
}

const BUSY = 'HTTP POST /api/rules/personal/apply returned 409 Conflict: {"error":"Wenlan is busy and could not prepare this in time. Try again in a minute; nothing changed."}';
const rowTitles = (list: HTMLElement) => [...list.querySelectorAll(".rules-need-title")].map((title) => title.textContent);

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
    // the skill proposal, the Spaces, and the move of page rules: it skips Muse
    // Code, which needs review first, and still reaches the other tools.
    expect(rows.map((item) => item.querySelector(".rules-need-title")?.textContent)).toEqual([
      "Claude Code proposes new rules", "Claude Code changed harness-retro", "Muse Code rules file was removed",
      "New skill: ship", "20 Spaces have rules from your pages", "Move 2 rules from pages to every tool",
    ]);
    expect(screen.getByRole("button", { name: `Used by 8 tools · ${rows.length} need you` })).toBeInTheDocument();
    expect(screen.queryByText(/is waiting for you|are waiting for you/)).toBeNull();
    expect(row(list, "Move 2 rules from pages to every tool")).toHaveTextContent("Muse Code won’t get them yet: it has something to review first.");
    expect(document.querySelector(".rules-setup-problems")).toBeNull();
    // Only held files keep it out of sync: they have their own rows, so the
    // daemon's "not in sync" alone never shows Sync now.
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
  });

  it.each([
    ["en", [
      ["Claude Code changed harness-retro", "Edited in Claude Code itself, not in Wenlan."],
      ["Muse Code rules file was removed", "Deleted outside Wenlan. Your other tools are not affected."],
      ["New skill: ship", "Written in Claude Code. Only Claude Code has it so far."],
      ["20 Spaces have rules from your pages", "Drawn from what you wrote in each Space. Each applies only in its own Space."],
      ["Move 2 rules from pages to every tool", "Lines on your pages, including Space rules you accepted, that apply in every Space, not just one."],
    ]],
    ["zh-Hans", [
      ["Claude Code 改了 harness-retro", "在 Claude Code 里直接改的，不是在 Wenlan 改的。"],
      ["Muse Code 的规则文件被删除了", "在 Wenlan 之外被删掉了，其他工具不受影响。"],
      ["新技能：ship", "在 Claude Code 里写的，目前只有 Claude Code 有。"],
      ["20 个空间有来自页面的规则", "从你在各个空间写的内容整理出来，每条只用在自己的空间。"],
      ["把页面上的 2 条规则移到每个工具都会收到的规则", "页面上（包括你接受的空间规则）适用于每个空间、不只一个空间的规则。"],
    ]],
    ["zh-Hant", [
      ["Claude Code 改了 harness-retro", "在 Claude Code 裡直接改的，不是在 Wenlan 改的。"],
      ["Muse Code 的規則檔被刪除了", "在 Wenlan 之外被刪掉了，其他工具不受影響。"],
      ["新技能：ship", "在 Claude Code 裡寫的，目前只有 Claude Code 有。"],
      ["20 個空間有來自頁面的規則", "從你在各個空間寫的內容整理出來，每條只用在自己的空間。"],
      ["把頁面上的 2 條規則移到每個工具都會收到的規則", "頁面上（包括你接受的空間規則）適用於每個空間、不只一個空間的規則。"],
    ]],
  ] as const)("UX-SKILL-25: every closed row says what changes and, in one line, why or where it came from, in %s", async (locale, expected) => {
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
    expect(row(list, "Claude Code proposes new rules")).toHaveTextContent("Puts back the Codex rules file");
    expect(list.querySelector('[data-row="item:owner-codex-gone"]')).toBeNull();
    expect(within(list).queryByText("Codex rules file was removed")).toBeNull();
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
    expect(await within(list).findByText("Codex rules file was removed")).toBeInTheDocument();
  });

  it("UX-SKILL-25, UX-SKILL-40: the plan row lists its parts and its Also does line, and folds in the Codex card", async () => {
    mount();
    const list = await needList();
    const plan = row(list, "Claude Code proposes new rules");
    expect([...plan.querySelectorAll(".rules-need-parts li")].map((item) => item.textContent)).toEqual([
      "Changes 3 groups of the rules every tool gets", "Changes the rules only for Claude Code and Codex", "Changes 4 rules tools read only when needed",
      "Puts back the Codex rules file, which was deleted outside Wenlan",
    ]);
    expect(within(list).queryByText("Codex rules file was removed")).toBeNull();
    // A plan that needs its steps has one yes: Apply. There is no "without these".
    expect(within(plan).getAllByRole("button").map((button) => button.textContent)).toEqual(["See changes", "Apply", "No"]);
    expect(within(plan).queryByRole("button", { name: /without/i })).toBeNull();
  });

  it("UX-SKILL-25: See changes labels each part by where it goes and names the tools it reaches", async () => {
    mount();
    const user = userEvent.setup();
    const plan = row(await needList(), "Claude Code proposes new rules");
    await user.click(within(plan).getByRole("button", { name: "See changes" }));
    expect(await within(plan).findByText(/Act on a clear request and carry it through to the end\./)).toBeInTheDocument();
    expect(within(plan).getAllByRole("heading", { level: 3 }).map((heading) => heading.textContent)).toEqual([
      "Shared rules", "Claude Code only", "Codex only",
      "Read when needed: Add “Before pr proof”", "Read when needed: Add “Before release notes”",
      "Read when needed: Add “Before screen review”", "Read when needed: Add “Before data copy”",
    ]);
    // The title already names who proposed it, and the reach names the real tools.
    expect(plan).not.toHaveTextContent("Proposed by");
    expect(plan).toHaveTextContent("Reaches Claude Code, Codex, Cursor, Gemini CLI, and Muse Code");
    expect(plan).not.toHaveTextContent(/every AI tool/);
    expect(within(plan).getByRole("button", { name: "Hide changes" })).toBeInTheDocument();
  });

  it("UX-SKILL-25: Apply sends the plan with its steps and the Codex card goes with it", async () => {
    mount();
    const user = userEvent.setup();
    const list = await needList();
    await user.click(within(row(list, "Claude Code proposes new rules")).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_apply_personal_plan",
      { planId: OWNER_PLAN.id, expectedPlan: OWNER_PLAN, withAlso: true }));
    await waitFor(() => expect(within(list).queryByText("Claude Code proposes new rules")).toBeNull());
    expect(within(list).queryByText(/Codex rules file/)).toBeNull();
  });

  it("UX-SKILL-25: after No the Codex file is still gone, so its card comes back as its own row", async () => {
    mount();
    const user = userEvent.setup();
    const list = await needList();
    await user.click(within(row(list, "Claude Code proposes new rules")).getByRole("button", { name: "No" }));
    await waitFor(() => expect(within(list).queryByText("Claude Code proposes new rules")).toBeNull());
    expect(await within(list).findByText("Codex rules file was removed")).toBeInTheDocument();
    expect(mock).not.toHaveBeenCalledWith("rules_setup_apply_personal_plan", expect.anything());
  });

  it("UX-SKILL-1, UX-SKILL-25: no Accept is reachable before that Space's rules are on screen, and Accept all comes after all of them", async () => {
    mount();
    const user = userEvent.setup();
    const spaces = row(await needList(), "20 Spaces have rules from your pages");
    // Closed: no Space, no Accept.
    expect(within(spaces).queryAllByRole("button", { name: /^Accept/ })).toHaveLength(0);
    await user.click(within(spaces).getByRole("button", { name: "Review" }));
    const accepts = within(spaces).getAllByRole("button", { name: /^Accept the rules for / });
    expect(accepts).toHaveLength(20);
    for (const accept of accepts) {
      const space = OWNER_SPACES.find(({ space_name }) => accept.getAttribute("aria-label") === `Accept the rules for ${space_name}`)!;
      const item = accept.closest("li")!;
      // Every rule of that Space is rendered beside its Accept.
      for (const line of space.lines) expect(within(item).getByText(line.text)).toBeInTheDocument();
    }
    expect(within(spaces).getByRole("listitem", { name: "writing · 18 rules" })).toBeInTheDocument();
    const acceptAll = within(spaces).getByRole("button", { name: "Accept all" });
    const lastLine = within(spaces).getByText(OWNER_SPACES[OWNER_SPACES.length - 1].lines[OWNER_SPACES[OWNER_SPACES.length - 1].lines.length - 1].text);
    expect(lastLine.compareDocumentPosition(acceptAll) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // Accept all is the per-Space accept, once per Space, for that Space only.
    await user.click(acceptAll);
    await waitFor(() => expect(mock.mock.calls.filter(([command]) => command === "accept_space_rules")).toHaveLength(20));
    expect(mock).toHaveBeenCalledWith("accept_space_rules", { spaceId: "space-writing", thisSpaceOnly: true });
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
    const spaces = row(await needList(), "20 Spaces have rules from your pages");
    await user.click(within(spaces).getByRole("button", { name: "Review" }));
    await user.click(within(spaces).getByRole("button", { name: "Accept all" }));
    expect(await within(spaces).findByRole("alert")).toHaveTextContent("Accepted 3 of 20 Spaces. Couldn’t save the rest.");
  });

  it("UX-SKILL-19: lists the shared rules in closed groups, the tool-only rules, one line per Space, and no skills", async () => {
    const handlers = mount();
    const store = await screen.findByRole("region", { name: "Rules every tool gets · 55" });
    const groups = [...store.querySelectorAll<HTMLDetailsElement>(":scope > details")];
    // General holds no text at all, so it is not listed; every group starts closed.
    expect(groups.map((group) => group.querySelector("summary")?.textContent)).toEqual(OWNER_GROUPS.map(([name, count]) => `${name}${count} rules`));
    expect(groups.every((group) => !group.open)).toBe(true);
    const oneTool = within(store).getByRole("group", { name: "Only for one tool · 32" });
    expect([...oneTool.querySelectorAll("summary")].map((summary) => summary.textContent)).toEqual(["Claude Code12 rules", "Codex5 rules", "Gemini CLI9 rules", "Muse Code6 rules"]);
    const spaces = await screen.findByRole("list", { name: "Only for one Space · 3" });
    expect(within(spaces).getAllByRole("button").map((button) => button.textContent).sort()).toEqual(["Wenlan", "research", "teaching"]);
    await userEvent.click(within(spaces).getByRole("button", { name: "Open research" }));
    expect(handlers.onOpenPage).toHaveBeenCalledWith(expect.objectContaining({ id: "owner-how-research" }));
    // The 37 skills belong on Skills.
    expect(screen.queryByText(/owner-skill-/)).toBeNull();
  });

  it("UX-SKILL-19: the page's section totals add up to the sidebar's Rules count", async () => {
    mount(true, createOwnerRulesFixture(), true);
    const page = await screen.findByTestId("section-list");
    await screen.findByRole("list", { name: /^Rules on pages · / });
    const rulesButton = screen.getByRole("button", { name: "Rules" });
    await waitFor(() => expect(rulesButton.textContent).toMatch(/\d+$/));
    const sidebar = Number(/(\d+)$/.exec(rulesButton.textContent ?? "")![1]);
    const totals = [...page.querySelectorAll("h2.section-list-label")]
      .map((heading) => /· (\d+)$/.exec(heading.textContent ?? "")?.[1]).filter(Boolean).map(Number);
    // Each Space's rules are one page, so "Only for one Space" counts its lines, as the sidebar does.
    expect(totals).toEqual([55, 32, 3, 1]);
    expect(totals.reduce((sum, value) => sum + value, 0)).toBe(sidebar);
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
    expect([...list.querySelectorAll(".rules-need-title")].map((title) => title.textContent)).toEqual(["20 Spaces have rules from your pages"]);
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
    await waitFor(() => expect(rowTitles(list)).toHaveLength(6), { timeout: 10_000 });
    expect(screen.getByRole("button", { name: "Used by 8 tools · 6 need you" })).toBeInTheDocument();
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
    expect(before).toHaveLength(6);
    busy = true;
    const calls = mock.mock.calls.length;
    // Busy keeps retrying, so the refetch never settles here; the list must stay meanwhile.
    void client.invalidateQueries();
    await waitFor(() => expect(mock.mock.calls.slice(calls).some(([command]) => command === "rules_setup_review_list")).toBe(true));
    expect(rowTitles(screen.getByRole("region", { name: "To review" }))).toEqual(before);
    expect(screen.getByRole("button", { name: "Used by 8 tools · 6 need you" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Rules every tool gets · 55" })).toBeInTheDocument();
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
    await user.click(within(row(list, "Claude Code proposes new rules")).getByRole("button", { name: "Apply" }));
    expect(await screen.findByText("Wenlan is busy, so nothing changed. Try again in a minute.")).toBeInTheDocument();
    expect(row(list, "Claude Code proposes new rules")).toBeInTheDocument();
    expect(rowTitles(list)).toHaveLength(6);
  });
});

describe("UX-SKILL-25: one tap answers on the Rules page", () => {
  it("UX-SKILL-25: a skill's answer is the one tap: no second confirm", async () => {
    const owner = createOwnerRulesFixture();
    const fixture: Fixture = (command, args, clear) => {
      if (command !== "rules_setup_skill_review") return owner(command, args, clear);
      const request = (args as { request: { action: string } }).request;
      return request.action === "preview"
        ? { status: "review_preview", proposal: {}, delivery: { token: "t", blocked: [], files: [{ after: { permissions: "0644" } }] } }
        : { status: "saved" };
    };
    mount(false, fixture);
    const user = userEvent.setup();
    const skill = row(await needList(), "New skill: ship");
    await user.click(within(skill).getByRole("button", { name: "Review" }));
    await user.click(within(skill).getByRole("button", { name: i18n.t("rulesSetup.allTools") }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_skill_review",
      { request: { id: "owner-ship", action: "accept", scope: { kind: "shared" }, token: "t" } }));
    expect(screen.queryByRole("dialog")).toBeNull();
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
    const spaces = row(await needList(), "20 Spaces have rules from your pages");
    await user.click(within(spaces).getByRole("button", { name: "Review" }));
    await user.click(within(spaces).getByRole("button", { name: "Accept all" }));
    expect(await within(spaces).findByText("Accepting 1 of 20…")).toBeInTheDocument();
    release();
    await waitFor(() => expect(within(spaces).queryByText(/^Accepting /)).toBeNull());
  });
});
