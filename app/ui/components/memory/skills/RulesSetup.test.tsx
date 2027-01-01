// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { invoke } from "@tauri-apps/api/core";
import { i18n } from "../../../i18n";
import { resources } from "../../../i18n/resources";
import type { PullbackAction, PullbackCard, RulesAdoptionPlan, RulesReviewItem, RulesReviewList, RulesSetupStatus } from "../../../lib/tauri";
import { plainRulesSetupDiff, RulesSetupDiff, RulesSetupDiffArea, wordChanges } from "./RulesSetupDiff";
import { planParts, reviewItemWhy, RulesSetupReviews } from "./RulesSetupReviews";
import { rulesSetupDiffParts, rulesSetupNotice, skillSummary, toolList } from "./rulesSetupText";
import { needRows, RulesNeedYou } from "./RulesNeedYou";
import { RulesSetupSettings } from "./RulesSetupSettings";
import { useRulesSetupReview } from "./useRulesSetup";
import { createRulesSetupFixture } from "../../../../../tooling/preview/rulesSetupFixture";

const web = vi.hoisted(() => ({ on: false }));
vi.mock("../../../web/runtime", () => ({ isWebBuild: () => web.on }));

const file = ".cursor/commands/release.md";
const other = ".codex/prompts/check.md";
const ruleFile = ".cursor/rules/wenlan.mdc";
const cursor = { id: "cursor", name: "Cursor" };
const codex = { id: "codex", name: "Codex" };
const raw = "Daemon-only text from /home/scratch/settings";
const diff = (path: string, before: string, after: string) =>
  `--- ${path}\n+++ ${path}\n@@ -1,1 +1,1 @@\n-${before}\n+${after}\n`;
const scope: PullbackCard = { id: "r1", kind: "scope", files: [ruleFile], reason: raw,
  reason_code: "scope_edit", diff: diff(ruleFile, "Before", "After") };
const conflict: PullbackCard = { ...scope, kind: "conflict", files: [file],
  diff: diff(file, "Before", "After"), reason_code: "personal_file_edit" };
const status: RulesSetupStatus = {
  enabled: true, adopted: true, can_adopt: true, can_restore: true, in_sync: false, sync_needed: true, proposals: [],
  review_tools: { [ruleFile]: cursor, [file]: cursor, [other]: codex },
};
const receipt = { written: [], blocked: [], proposals: [], message: "" };
const plan: RulesAdoptionPlan = {
  token: "approved-token",
  files: [
    { path: ruleFile, added: 1, removed: 1, diff: raw, tool: cursor,
      text_diff: { kind: "extracted", diff: diff(ruleFile, "原本的規則", "新的規則") } },
    { path: ".cursor/skills/local/examples/notes.txt", added: 1, removed: 1, diff: raw, tool: cursor,
      text_diff: { kind: "extracted", diff: diff(".cursor/skills/local/examples/notes.txt", "原本", "新版") } },
    { path: ".copilot/agents/release.agent.md", added: 0, removed: 0, diff: raw,
      tool: { id: "copilot-cli", name: "Copilot CLI" }, notice_codes: ["personal_name"] },
    { path: ".cursor/skills", added: 0, removed: 0, diff: raw, tool: cursor,
      notice_codes: ["linked_skills_root"] },
  ],
  skills: [
    { path: ".cursor/skills/local", tool: cursor, outcome: "plain_copy", byte_copy_reason: raw, byte_copy_reason_code: "skill_byte_copy" },
    { path: ".cursor/skills/shared", tool: cursor, outcome: "skipped", reason: raw, reason_code: "shared_skill" },
    { path: ".codex/skills/remote", tool: codex, outcome: "tracked_upstream",
      upstream: { kind: "github", repository: "example/remote", directory: "tools/skills", checkout: "C:\\scratch\\repo" } },
    { path: ".agents/skills/handmade", outcome: "plain_copy" },
  ],
  tools: [{ name: "Cursor", rule_files: 1, skills: 2, other_files: 0 }],
  skipped_files: [".cursor/skills", ".copilot/agents/release.agent.md"],
  skipped_tools: ["OpenCode has no tool folder at .config/opencode."],
  skipped_tool_codes: [{ code: "tool_missing", tools: ["OpenCode"] }],
  notes: [raw, "Portable Claude Code rules are shared with every enrolled tool by default.", "Some Claude Code rules stayed in Claude Code because a line names a tool or contains content that must stay together."],
  note_codes: [{ code: "git_rule", tools: ["Cursor"] }, { code: "brought_in_rules_shared", tools: ["Claude Code"] }, { code: "brought_in_rules_stayed_local", tools: ["Claude Code"] }],
};
function queue(setup: Pick<RulesSetupStatus, "proposals" | "review_tools">): RulesReviewList {
  return { review_tools: setup.review_tools, items: setup.proposals.map((card) => ({
    id: card.id, card, kind: "tool_edit",
    answers: card.kind === "scope" ? ["tool_only", "all_tools"] : ["tool_only", "all_tools", "revert"],
  })) };
}

function ToolReviews({ status }: { readonly status: RulesSetupStatus }) {
  return <RulesSetupReviews review={queue(status)} />;
}

const mock = vi.mocked(invoke);
/** One row of the Rules page's list of what waits for the person, by its title. */
async function needRow(title: string | RegExp) {
  const list = await screen.findByRole("region", { name: i18n.t("rulesSetup.reviewAction") });
  const shown = await within(list).findByText(title, { selector: ".rules-need-title" });
  return shown.closest("li")!;
}
/** Opens a row of that list in place and returns it. */
async function openNeedRow(title: string | RegExp) {
  const row = await needRow(title);
  await userEvent.click(within(row).getByRole("button", { name: i18n.t("rulesSetup.banner.review") }));
  return row;
}
/** The tool chips and "Last check" sit behind the status line; open it. */
async function openToolsLine(root: ParentNode = document) {
  const toggle = await waitFor(() => {
    const found = root.querySelector<HTMLButtonElement>(".rules-setup-line-toggle");
    if (!found) throw new Error("status line not shown yet");
    return found;
  });
  if (toggle.getAttribute("aria-expanded") !== "true") await userEvent.click(toggle);
  return screen.findByTestId("rules-tools");
}
const mount = (node: React.ReactNode) => render(
  <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>{node}</QueryClientProvider>,
);

beforeEach(async () => {
  mock.mockReset();
  web.on = false;
  window.localStorage.removeItem("wenlan.rules-setup-diff-view");
  window.localStorage.removeItem("wenlan-rules-applied-seen");
  await i18n.changeLanguage("en");
});

it("shows a proposed personal rule with its proposer and diff in To review", async () => {
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return status;
    if (command === "rules_setup_review_list") return { items: [{
      id: "plan-one", kind: "personal_plan", answers: [], plan: {
        id: "plan-one", proposer: "Example assistant", changes: [{ diff: diff("shared rules", "Before", "After") }],
        blocked_tools: [], unmanaged_tools: [],
      },
    }], review_tools: {} };
    return undefined;
  });
  mount(<RulesSetupSettings />);
  const row = await needRow("An AI tool suggests rule changes");
  expect(await screen.findByText("1 needs you")).toBeInTheDocument();
  expect(screen.queryByRole("article")).toBeNull();
  await userEvent.click(within(row).getByRole("button", { name: "See changes" }));
  const card = await screen.findByRole("article", { name: "An AI tool suggests rule changes" });
  // The row's title names who proposed it; the details don't repeat it.
  expect(card).not.toHaveTextContent("Proposed by");
  expect(card).toHaveTextContent("After");
  await userEvent.click(within(row).getByRole("button", { name: "No" }));
  expect(mock).toHaveBeenCalledWith("rules_setup_decline_page_merge", { planId: "plan-one" });
});

it("names a known proposer the way the tool chips do", async () => {
  mount(<RulesSetupReviews review={{ items: [{ id: "plan-two", kind: "personal_plan", answers: [], plan: {
    id: "plan-two", proposer: "codex", changes: [{ diff: diff("shared rules", "Before", "After") }],
    blocked_tools: [], unmanaged_tools: [],
  } }], review_tools: {} } as never} />);
  expect(await screen.findByText("Proposed by Codex")).toBeInTheDocument();
});

it("UX-SKILL-42: explains what skipping a skill update does, with the same word on its button", async () => {
  mount(<RulesSetupReviews review={{ items: [{ id: "update-one", kind: "skill_update", answers: ["dismiss"],
    update: { name: "Example skill", status: { state: "available", revision: "v2" }, upstream: { kind: "github", repo: "example/repo" } },
  }], review_tools: {} } as never} />);
  expect(screen.getByText("Skip leaves this version out until a newer one comes out.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Skip" })).toBeInTheDocument();
});

it("UX-SKILL-6: offers the page-rule diff and applies it with one confirmation", async () => {
  const move = {
    id: "page-move", kind: "personal_plan", answers: [], plan: {
      id: "page-move", proposer: null, changes: [{ diff: diff("shared rules", "Before", "Check the receipt.") }],
      blocked_tools: [], unmanaged_tools: [], page_merge: {
        rule_count: 1, excludes_space_only: true, excluded: [{ page_id: "fixture-page", line: 4 }],
      },
    },
  };
  let applied = false;
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return status;
    if (command === "rules_setup_review_list") return { items: applied ? [] : [move], review_tools: {} };
    if (command === "rules_setup_apply_personal_plan") { applied = true; return; }
    return undefined;
  });
  mount(<RulesSetupSettings />);
  // The move can work, so it is a row of the one list. A line left out for a key
  // is listed with the rule, so the rule opens in place behind See the rule.
  const row = await needRow("Move 1 rule from pages to every tool");
  await userEvent.click(within(row).getByRole("button", { name: "See the rule" }));
  const card = await screen.findByRole("article", { name: "Move 1 rule from pages to every tool" });
  expect(card).toHaveTextContent("Check the receipt.");
  expect(card).toHaveTextContent("Rules for one Space stay on their pages.");
  expect(card).toHaveTextContent("fixture-page, line 4");
  expect(mock).not.toHaveBeenCalledWith("rules_setup_apply_personal_plan", expect.anything());
  await userEvent.click(within(row).getByRole("button", { name: "Move it" }));
  expect(mock).toHaveBeenCalledWith("rules_setup_apply_personal_plan", { planId: "page-move", expectedPlan: move.plan, withAlso: true });
  await waitFor(() => expect(screen.queryByRole("article", { name: /Move 1 rule/ })).toBeNull());
});

it("UX-SKILL-55: a rule card says when plain text changed too, beside the rules it counts", () => {
  const parts = (body: string) => planParts(i18n.t, "en", { id: "p", blocked_tools: [], unmanaged_tools: [], changes: [
    { layer: { kind: "tool", tool: "geminicli" }, diff: `--- a\n+++ b\n@@ -1,3 +1,3 @@\n${body}\n` }] } as never);
  expect(parts("-- One.\n-- Two.\n+Reply in my language.")).toEqual(["Gemini CLI only: 2 removed, other text changed"]);
  expect(parts("+- One.\n+- Two\n+goes on.")).toEqual(["Gemini CLI only: 2 added"]);
  expect(parts("+- One.\n+\n+Never ask first.")).toEqual(["Gemini CLI only: 1 added, other text changed"]);
  // A wrapped line changed under a rule that did not: the diff does not show that rule.
  expect(parts("-- Two.\n@@ -9,1 +8,1 @@\n-  ask first.\n+  never ask first.")).toEqual(["Gemini CLI only: 1 removed, other text changed"]);
  expect(parts("-Before\n+After")).toEqual(["Gemini CLI only: changed"]);
});

it("UX-SKILL-55: a title that counts the shared rules leaves changed plain text to the line under it", async () => {
  const item = (id: string, body: string) => ({ id, kind: "personal_plan", answers: [], plan: {
    id, proposer: "codex", changes: [{ layer: { kind: "shared" }, affected_tools: [], diff: `--- a\n+++ b\n@@ -1,2 +1,2 @@\n${body}\n` }], blocked_tools: [], unmanaged_tools: [] } });
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return status;
    if (command === "rules_setup_review_list") return { items: [item("a", "-- One.\n+Never ask first."), item("b", "+- Two.")], review_tools: {} };
    return undefined;
  });
  mount(<RulesSetupSettings />);
  const rows = await screen.findAllByText("An AI tool suggests 1 change to your shared rules");
  expect(rows).toHaveLength(2);
  expect(screen.getAllByText(/other text changed/u).map((line) => line.textContent)).toEqual(["Shared rules: 1 removed, other text changed"]);
});

it("UX-CHAT-25: a link to a waiting change opens it on the Rules page and answers nothing", async () => {
  const item = (id: string, body: string) => ({ id, kind: "personal_plan", answers: [], plan: {
    id, proposer: "codex", changes: [{ layer: { kind: "shared" }, affected_tools: [], diff: `--- a\n+++ b\n@@ -3,2 +2,0 @@\n${body}\n` }], blocked_tools: [], unmanaged_tools: [] } });
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return status;
    // The third is the first one proposed again: one row stands for both.
    if (command === "rules_setup_review_list") return { items: [item("a", "-- One."), item("b0123456789abcdef", "-- Two.\n-- Three."), item("c", "-- One.")], review_tools: {} };
    return undefined;
  });
  const opened = vi.fn();
  const first = mount(<RulesSetupSettings openChange="b0123456789a" onChangeOpened={opened} />);
  const card = await screen.findByRole("article");
  expect(card).toHaveTextContent("Two.");
  expect(card).toHaveTextContent("Three.");
  expect(opened).toHaveBeenCalled();
  first.unmount();
  const twin = mount(<RulesSetupSettings openChange="c" onChangeOpened={opened} />);
  expect(await screen.findByRole("article")).toHaveTextContent("One.");
  twin.unmount();
  mount(<RulesSetupSettings openChange="answered" onChangeOpened={opened} />);
  expect(await screen.findByText("The change you opened is no longer waiting.")).toBeInTheDocument();
  expect(screen.queryByRole("article")).toBeNull();
  expect(mock.mock.calls.map(([command]) => command).filter((command) => /apply|decline|answer/u.test(command))).toEqual([]);
});

it("UX-CHAT-25: a link to a rule-file review opens it on the Rules page", async () => {
  const edit: RulesReviewItem = { id: "e1", kind: "tool_edit", answers: ["all_tools", "tool_only"], card: { ...scope, id: "e1" } };
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return status;
    if (command === "rules_setup_review_list") return { items: [edit], review_tools: {} };
    return undefined;
  });
  mount(<RulesSetupSettings openChange={edit.id} onChangeOpened={vi.fn()} />);
  expect(await screen.findByRole("article")).toHaveTextContent("After");
  expect(screen.queryByText("The change you opened is no longer waiting.")).toBeNull();
});

it("an AI-proposed rule change says what Apply does and goes away on No", async () => {
  const plan = {
    id: "ai-plan", kind: "personal_plan", answers: [], plan: {
      id: "ai-plan", proposer: "codex", changes: [{ layer: { kind: "shared" }, affected_tools: ["claudecode", "codexcli"], diff: diff("shared rules", "Before", "Reply in my language.") }],
      blocked_tools: [], unmanaged_tools: [],
    },
  };
  let kept = false;
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return status;
    if (command === "rules_setup_review_list") return { items: kept ? [] : [plan], review_tools: {} };
    if (command === "rules_setup_decline_page_merge") { kept = true; return; }
    return undefined;
  });
  mount(<RulesSetupSettings />);
  const row = await needRow("An AI tool suggests rule changes");
  // Closed, the row names the tools Apply updates.
  expect(row).toHaveTextContent("Updates Claude Code and Codex");
  await userEvent.click(within(row).getByRole("button", { name: "See changes" }));
  const card = await screen.findByRole("article", { name: "An AI tool suggests rule changes" });
  expect(card).toHaveTextContent("Reply in my language.");
  expect(card).not.toHaveTextContent("Proposed by Codex");
  await userEvent.click(within(row).getByRole("button", { name: "No" }));
  expect(mock).toHaveBeenCalledWith("rules_setup_decline_page_merge", { planId: "ai-plan" });
  expect(mock).not.toHaveBeenCalledWith("rules_setup_apply_personal_plan", expect.anything());
  await waitFor(() => expect(screen.queryByRole("article", { name: "An AI tool suggests rule changes" })).toBeNull());
});

it.each([
  ["en", "Remove the “How I work” heading from your rules", "Remove heading", "Keep it", "Every rule under it moves, word for word"],
  ["zh-Hant", "從你的規則中移除「How I work」標題", "移除標題", "保留", "標題下的每條規則一字不改"],
  ["zh-Hans", "从你的规则中移除“How I work”标题", "移除标题", "保留", "标题下的每条规则一字不改"],
])("UX-SKILL-31: the old heading card says what it removes and Keep it declines in %s", async (locale, title, remove, keep, effect) => {
  await i18n.changeLanguage(locale);
  // The heading goes and its rule moves up, word for word, to the opening section.
  const moved = "--- shared rules\n+++ shared rules\n@@ -1,3 +1,2 @@\n+- Check the receipt.\n+\n-## How I work\n-\n-- Check the receipt.\n";
  const heading = {
    id: "heading-drop", kind: "personal_plan" as const, answers: [], plan: {
      id: "heading-drop", proposer: null, removes_heading: true,
      changes: [{ diff: moved }],
      blocked_tools: [], unmanaged_tools: [],
    },
  };
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_decline_page_merge") return;
    return undefined;
  });
  mount(<RulesSetupReviews review={{ review_tools: {}, items: [heading] }} />);
  const card = screen.getByRole("article");
  expect(within(card).getByRole("heading", { level: 2 })).toHaveTextContent(title);
  // The reassurance comes before the change, and the change shows only the heading going.
  const said = within(card).getByText(new RegExp(effect));
  const shown = card.querySelector(".rules-setup-diff");
  expect(said.compareDocumentPosition(shown!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect([...shown!.children].map((row) => row.textContent)).toEqual(["− ## How I work"]);
  expect(within(card).getByRole("button", { name: remove })).toBeInTheDocument();
  await userEvent.click(within(card).getByRole("button", { name: keep }));
  expect(mock).toHaveBeenCalledWith("rules_setup_decline_page_merge", { planId: "heading-drop" });
  expect(mock).not.toHaveBeenCalledWith("rules_setup_apply_personal_plan", expect.anything());
});

it("UX-SKILL-55: the same change in two tools is one question that names both, with no file to choose", async () => {
  await i18n.changeLanguage("en");
  const second = ".claude/CLAUDE.md";
  const card: PullbackCard = { id: "same", kind: "conflict", files: [file, second], reason: raw, reason_code: "unverified_rule",
    diff: `--- ${file}\n+++ ${file}\n@@ -1,1 +1,2 @@\n One rule.\n+Check the receipt.\n` };
  mock.mockImplementation(async (command) => command === "rules_setup_review_preview" ? { diff: card.diff, plan: "" } : undefined);
  const tools = { [file]: codex, [second]: { ...codex, id: "claudecode", name: "Claude Code" } };
  const item: RulesReviewItem = { id: "same", kind: "tool_edit", card, answers: ["all_tools", "tool_only", "revert"] };
  const review = { review_tools: tools, items: [item] };
  expect(reviewItemWhy(i18n.t, item, review)[0]).toBe("Use it in all tools, keep it in Codex and Claude Code only, or undo it.");
  mount(<RulesSetupReviews review={review} />);
  const article = await screen.findByRole("article", { name: /Codex.*Claude Code/ });
  expect(within(article).queryAllByRole("radio")).toEqual([]);
  const buttons = within(article).getAllByRole("button");
  for (const button of buttons) expect(button).toBeEnabled();
  expect(article).toHaveTextContent("Codex and Claude Code changed a file");
  expect(article).toHaveTextContent("Keep in Codex and Claude Code only");
  await userEvent.click(buttons[0]);
  await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_review_preview", { decision: expect.objectContaining({ id: "same" }) }));
});

it.each([
  ["en", "The Codex rules file is missing", "Put it back", "Keep it removed", "Keep it removed if you meant to delete it; your other tools are not changed."],
  ["zh-Hant", "Codex 的規則檔不見了", "放回去", "保持刪除", "如果是你有意刪除的，選「保持刪除」。其他工具不受影響。"],
])("UX-SKILL-30: a removed rules file card offers Put it back and Keep it removed in %s", async (locale, title, back, keep, message) => {
  await i18n.changeLanguage(locale);
  const removed = ".codex/AGENTS.md";
  const card: PullbackCard = { id: "gone", kind: "conflict", files: [removed], reason: raw, reason_code: "rule_file_removed",
    diff: `--- ${removed}\n+++ ${removed}\n@@ -1,1 +0,0 @@\n-One rule.\n` };
  mock.mockImplementation(async (command) => command === "rules_setup_review_preview" ? { diff: card.diff, plan: "" } : undefined);
  mount(<RulesSetupReviews review={{ review_tools: { [removed]: codex }, items: [{ id: "gone", kind: "tool_edit", card, answers: ["tool_only", "revert"] }] }} />);
  const article = await screen.findByRole("article", { name: title });
  expect(within(article).getAllByRole("button").map((button) => button.textContent)).toEqual([back, keep]);
  expect(article).toHaveTextContent(message);
  expect(article).not.toHaveTextContent(/No puts|choose No|選「不要」/);
  await userEvent.click(within(article).getByRole("button", { name: back }));
  expect(mock).toHaveBeenCalledWith("rules_setup_review_preview", { decision: { id: "gone", action: "revert" } });
});

it.each([
  ["en", "Not updated by Wenlan · This file now points to another file elsewhere on your computer, so Wenlan doesn’t change it. To have Wenlan update it again, put a regular file back in its place."],
  ["zh-Hant", "Wenlan 不更新 · 這個檔案現在指向電腦上別處的另一個檔案，所以 Wenlan 不會改它。想讓 Wenlan 再更新它，請在原處放回一般檔案。"],
  ["zh-Hans", "Wenlan 不更新 · 这个文件现在指向电脑上别处的另一个文件，所以 Wenlan 不会改它。想让 Wenlan 再更新它，请在原处放回一般文件。"],
])("UX-SKILL-30: a tool whose rules file became a link says why in its row in %s", async (locale, line) => {
  const [label, reason] = line.split(" · ");
  await i18n.changeLanguage(locale);
  const counts = { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 };
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return { ...status, review_tools: {}, tools: [
      { id: "codex", name: "Codex", state: "needs_review", counts, reason_code: "rule_file_linked" },
    ] };
    if (command === "get_rules_delivery") return { tools: [{ id: "codex", display_name: "Codex", connected: true, method: "file", state: "blocked", rule_count: 1 }] };
    if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
    return undefined;
  });
  mount(<RulesSetupSettings />);
  // One row of the list: the tool and what Wenlan does, then why and the one step.
  const row = await needRow(`Codex · ${label}`);
  expect(row).toHaveTextContent(reason);
  expect(await screen.findByText(i18n.t("rulesSetup.need.pill", { count: 1 }))).toBeInTheDocument();
  // Nothing waits to be reviewed, so the row promises no review.
  expect(row.querySelector("button")).toBeNull();
});

it.each([
  ["en", "rule_file_unreadable", "This rules file can’t be read, so Wenlan doesn’t change it. Make it a regular file you can open, then sync again."],
  ["en", "rule_file_credential", "This rules file holds text that looks like a key, so Wenlan doesn’t change it. Take the key out, then sync again."],
  ["zh-Hant", "rule_file_unreadable", "這個規則檔無法讀取，所以 Wenlan 不會改它。請改成可以打開的一般檔案，再同步一次。"],
  ["zh-Hant", "rule_file_credential", "這個規則檔裡有像金鑰的文字，所以 Wenlan 不會改它。拿掉金鑰後再同步一次。"],
  ["zh-Hans", "rule_file_unreadable", "这个规则文件无法读取，所以 Wenlan 不会改它。请改成可以打开的一般文件，再同步一次。"],
  ["zh-Hans", "rule_file_credential", "这个规则文件里有像密钥的文字，所以 Wenlan 不会改它。拿掉密钥后再同步一次。"],
  // Not UTF-8 keeps its own words, never "can't be read".
  ["en", "rule_encoding", "Wenlan can’t read this rule, so it stays as is."],
  ["zh-Hant", "rule_encoding", "Wenlan 無法讀取這條規則，先不動。"],
])("skip and list: a tool held back for a reason no card answers says why and the one step in its row (%s, %s)", async (locale, code, reason) => {
  await i18n.changeLanguage(locale);
  const counts = { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 };
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return { ...status, review_tools: {}, tools: [
      { id: "codex", name: "Codex", state: "needs_review", counts, reason_code: code },
    ] };
    if (command === "get_rules_delivery") return { tools: [{ id: "codex", display_name: "Codex", connected: true, method: "file", state: "blocked", rule_count: 1 }] };
    if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
    return undefined;
  });
  mount(<RulesSetupSettings />);
  const row = await needRow(`Codex · ${i18n.t("rulesSetup.statusNotDelivered")}`);
  expect(row).toHaveTextContent(reason);
  expect(row.querySelector("button")).toBeNull();
  // A held tool can't be synced either, so Sync now stays away.
  expect(screen.queryByRole("button", { name: i18n.t("rulesSetup.sync") })).toBeNull();
});

it.each([
  ["en", ["codexcli"], "Codex is not changed by this: it has something to review. Your other tools get the change."],
  ["en", ["codexcli", "cursor"], "Codex and Cursor are not changed by this: they have something to review. Your other tools get the change."],
  ["zh-Hant", ["codexcli"], "Codex 有項目等你確認，這次先不改動。其他工具會收到這次變更。"],
  ["zh-Hans", ["codexcli"], "Codex 有项目等你确认，这次先不改动。其他工具会收到这次变更。"],
])("UX-SKILL-39: a rule change names the tools it leaves for review and still reaches the others (%s, %j)", async (locale, skipped, line) => {
  await i18n.changeLanguage(locale);
  mount(<RulesSetupReviews review={{ items: [{ id: "skip-plan", kind: "personal_plan", answers: [], plan: {
    id: "skip-plan", proposer: null, changes: [{ layer: { kind: "shared" }, affected_tools: ["claudecode"], diff: diff("shared rules", "Before", "After") }],
    blocked_tools: [], unmanaged_tools: [], skipped_tools: skipped.map((tool) => ({ tool, reason: "needs review" })),
  } }], review_tools: {} } as never} />);
  const card = await screen.findByRole("article");
  expect(card).toHaveTextContent(line);
  // Each skipped tool says why and what to do.
  const review = {
    en: (tool: string) => `${tool} has a change waiting for your review. Review it first.`,
    "zh-Hant": (tool: string) => `${tool} 有一項變更等你確認，請先確認它。`,
    "zh-Hans": (tool: string) => `${tool} 有一项变更等你确认，请先确认它。`,
  }[locale as "en" | "zh-Hant" | "zh-Hans"];
  for (const tool of skipped) {
    expect(card).toHaveTextContent(review(tool === "codexcli" ? "Codex" : "Cursor"));
  }
  // It never claims every AI tool while one is left as it is.
  expect(card).toHaveTextContent(i18n.t("rulesSetup.personalRuleEffectOthers"));
  expect(card).not.toHaveTextContent(i18n.t("rulesSetup.personalRuleEffect"));
  expect(card).not.toHaveTextContent(i18n.t("rulesSetup.reviewRemaining"));
});

it("UX-SKILL-39: a tool held for a reason with no card says that reason, never to review a card", async () => {
  await i18n.changeLanguage("en");
  mount(<RulesSetupReviews review={{ items: [{ id: "skip-plan", kind: "personal_plan", answers: [], plan: {
    id: "skip-plan", proposer: null, changes: [{ layer: { kind: "shared" }, affected_tools: ["claudecode"], diff: diff("shared rules", "Before", "After") }],
    blocked_tools: [], unmanaged_tools: [], skipped_tools: [
      { tool: "codexcli", reason: "settings changed", reason_code: "metadata_changed" },
      { tool: "cursor", reason: "edited", reason_code: "scope_edit" },
    ],
  } }], review_tools: {} } as never} />);
  const card = await screen.findByRole("article");
  expect(card).toHaveTextContent("Codex · The file’s settings changed.");
  expect(card).not.toHaveTextContent("Codex has a change waiting for your review.");
  expect(card).toHaveTextContent("Cursor has a change waiting for your review. Review it first.");
});

it.each(["en", "zh-Hant"])("UX-SKILL-39: Apply after a tool was reviewed says the change must be proposed again (%s)", async (locale) => {
  await i18n.changeLanguage(locale);
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_apply_personal_plan") {
      throw "HTTP POST /api/rules/personal/apply returned 409 Conflict: A tool was reviewed after this preview, so the change must be proposed again.";
    }
    return undefined;
  });
  mount(<RulesSetupReviews review={{ items: [{ id: "skip-plan", kind: "personal_plan", answers: [], plan: {
    id: "skip-plan", proposer: null, changes: [{ layer: { kind: "shared" }, affected_tools: ["claudecode"], diff: diff("shared rules", "Before", "After") }],
    blocked_tools: [], unmanaged_tools: [], skipped_tools: [{ tool: "codexcli", reason: "needs review" }],
  } }], review_tools: {} } as never} />);
  await userEvent.click(await screen.findByRole("button", { name: i18n.t("rulesSetup.applyPersonalRule") }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent(i18n.t("rulesSetup.skippedChangedAfterPreview"));
  expect(alert).not.toHaveTextContent(i18n.t("rulesSetup.changeFailed"));
});

it.each([
  ["en", "keeps its own version · Wenlan doesn’t update this file · Use the shared rules again", "Use the shared rules again"],
  ["zh-Hant", "保留自己的版本 · Wenlan 不更新這個檔案 · 重新使用共享規則", "重新使用共享規則"],
  ["zh-Hans", "保留自己的版本 · Wenlan 不更新这个文件 · 重新使用共享规则", "重新使用共享规则"],
])("UX-SKILL-37: a tool that keeps its own version says so in its row and offers the shared rules again in %s", async (locale, row, again) => {
  await i18n.changeLanguage(locale);
  const counts = { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 };
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return { ...status, adopted: true, in_sync: true, sync_needed: false, review_tools: {}, tools: [
      { id: "claude-code", name: "Claude Code", state: "up_to_date", counts, reason_code: "rule_file_own_version" },
      { id: "codex", name: "Codex", state: "up_to_date", counts },
    ] };
    // Wenlan no longer delivers to it, so delivery leaves it out: its row stays.
    if (command === "get_rules_delivery") return { tools: [
      { id: "codex", display_name: "Codex", connected: true, method: "file", state: "delivered", rule_count: 1 },
    ] };
    if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
    if (command === "rules_setup_use_shared_again_preview") return plan;
    if (command === "rules_setup_use_shared_again") return { changed: [], blocked: [] };
    return undefined;
  });
  mount(<RulesSetupSettings />);
  await waitFor(() => expect(mock).toHaveBeenCalledWith("get_rules_delivery"));
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
  const shown = await screen.findByText((_, element) => element?.tagName === "SPAN" && element.textContent === row);
  expect(shown.closest("li")?.querySelector("strong")?.textContent).toBe("Claude Code");
  // Left alone on purpose: only Codex gets the rules, nothing needs attention, no sync is due.
  expect(screen.getByText(i18n.t("rulesSetup.line.usedBy", { count: 1 }))).toBeInTheDocument();
  expect(screen.queryByText(new RegExp(i18n.t("rulesSetup.line.attention", { count: 1 })))).toBeNull();
  expect(screen.queryByRole("button", { name: i18n.t("rulesSetup.sync") })).toBeNull();
  await userEvent.click(within(shown).getByRole("button", { name: again }));
  // Only this tool: the preview names it and shows what its file gets, before anything changes.
  await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_use_shared_again_preview", { tool: "claude-code" }));
  const dialog = within(await screen.findByRole("alertdialog"));
  expect(dialog.getByText(i18n.t("rulesSetup.useSharedAgainTitle", { tool: "Claude Code" }))).toBeVisible();
  expect(dialog.getByText(i18n.t("rulesSetup.updatedTools"))).toBeVisible();
  expect(mock).not.toHaveBeenCalledWith("rules_setup_use_shared_again", expect.anything());
  await userEvent.click(dialog.getByRole("button", { name: again }));
  await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_use_shared_again", { tool: "claude-code", token: plan.token }));
  expect(await screen.findByText(i18n.t("rulesSetup.useSharedAgainDone", { tool: "Claude Code" }))).toBeInTheDocument();
  // Never the full Bring in for every tool.
  expect(mock).not.toHaveBeenCalledWith("rules_setup_adopt_preview");
  expect(mock).not.toHaveBeenCalledWith("rules_setup_adopt", expect.anything());
});

it("UX-SKILL-37: preparing one tool's preview shows a loading line until it opens", async () => {
  await i18n.changeLanguage("en");
  const counts = { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 };
  let release: (value: unknown) => void = () => {};
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return { ...status, adopted: true, in_sync: true, sync_needed: false, review_tools: {}, tools: [
      { id: "claude-code", name: "Claude Code", state: "up_to_date", counts, reason_code: "rule_file_own_version" },
      { id: "codex", name: "Codex", state: "up_to_date", counts },
    ] };
    if (command === "get_rules_delivery") return { tools: [
      { id: "codex", display_name: "Codex", connected: true, method: "file", state: "delivered", rule_count: 1 },
    ] };
    if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
    if (command === "rules_setup_use_shared_again_preview") return new Promise((resolve) => { release = resolve; });
    return undefined;
  });
  mount(<RulesSetupSettings />);
  await waitFor(() => expect(mock).toHaveBeenCalledWith("get_rules_delivery"));
  const preparing = i18n.t("rulesSetup.useSharedAgainPreparing", { tool: "Claude Code" });
  expect(screen.queryByText(preparing)).toBeNull();
  await userEvent.click(await screen.findByRole("button", { name: "Use the shared rules again" }));
  expect(await screen.findByText(preparing)).toBeVisible();
  await act(async () => { release(plan); });
  expect(await screen.findByRole("alertdialog")).toBeInTheDocument();
  expect(screen.queryByText(preparing)).toBeNull();
});

it("UX-SKILL-37: a tool that keeps its own version but has another change waiting offers Review in its row", async () => {
  await i18n.changeLanguage("en");
  const counts = { rules: 1, skills: 0, commands: 1, subagents: 0, mcp: 0 };
  // Another rules file of the same tool (a command's edit would be on Skills).
  const command = ".claude/rules/retro.md";
  const claude = { id: "claude-code", name: "Claude Code" };
  const card: PullbackCard = { ...conflict, id: "c1", files: [command], diff: diff(command, "Before", "After") };
  mock.mockImplementation(async (name) => {
    if (name === "rules_setup_status") return { ...status, adopted: true, in_sync: true, sync_needed: false, proposals: [card], review_tools: { [command]: claude }, tools: [
      { id: "claude-code", name: "Claude Code", state: "up_to_date", counts, reason_code: "rule_file_own_version" },
      { id: "codex", name: "Codex", state: "up_to_date", counts },
    ] };
    if (name === "get_rules_delivery") return { tools: [
      { id: "codex", display_name: "Codex", connected: true, method: "file", state: "delivered", rule_count: 1 },
    ] };
    if (name === "rules_setup_review_list") return { items: [{ id: "c1", kind: "tool_edit", card, answers: ["tool_only", "revert"] }], review_tools: { [command]: claude } };
    if (name === "rules_setup_review_preview") return { diff: card.diff, plan: "" };
    return undefined;
  });
  mount(<RulesSetupSettings />);
  await waitFor(() => expect(mock).toHaveBeenCalledWith("get_rules_delivery"));
  // Its line still offers the shared rules again; the waiting change is a row of the list.
  const row = "keeps its own version · Wenlan doesn’t update this file · Use the shared rules again";
  const shown = await screen.findByText((_, element) => element?.tagName === "SPAN" && element.textContent === row);
  expect(shown.closest("li")?.querySelector("strong")?.textContent).toBe("Claude Code");
  expect(await screen.findByText(i18n.t("rulesSetup.need.pill", { count: 1 }))).toBeInTheDocument();
  await openNeedRow("Claude Code changed a file");
  expect(await screen.findByRole("article", { name: "Claude Code changed a file" })).toBeInTheDocument();
});

it.each(["rule_file_unreadable", "rule_file_credential", "rule_encoding"])("UX-SKILL-39: a held rules file's tool still offers Review for another file's card waiting (%s)", async (code) => {
  await i18n.changeLanguage("en");
  const counts = { rules: 1, skills: 0, commands: 1, subagents: 0, mcp: 0 };
  const command = ".codex/rules/retro.md";
  const codex = { id: "codex", name: "Codex" };
  const card: PullbackCard = { ...conflict, id: "c1", files: [command], diff: diff(command, "Before", "After") };
  mock.mockImplementation(async (name) => {
    if (name === "rules_setup_status") return { ...status, adopted: true, proposals: [card], review_tools: { [command]: codex }, tools: [
      { id: "codex", name: "Codex", state: "needs_review", counts, reason_code: code },
    ] };
    if (name === "get_rules_delivery") return { tools: [{ id: "codex", display_name: "Codex", connected: true, method: "file", state: "blocked", rule_count: 1 }] };
    if (name === "rules_setup_review_list") return { items: [{ id: "c1", kind: "tool_edit", card, answers: ["tool_only", "revert"] }], review_tools: { [command]: codex } };
    if (name === "rules_setup_review_preview") return { diff: card.diff, plan: "" };
    return undefined;
  });
  mount(<RulesSetupSettings />);
  // Two rows: the held file says why and the one step, and Codex's other file opens its card.
  const held = await needRow(`Codex · ${i18n.t("rulesSetup.statusNotDelivered")}`);
  expect(held).toHaveTextContent(i18n.t(`rulesSetup.messages.${code}` as never));
  await openNeedRow("Codex changed a file");
  expect(await screen.findByRole("article", { name: "Codex changed a file" })).toBeInTheDocument();
  expect(await screen.findByText(i18n.t("rulesSetup.need.pill", { count: 2 }))).toBeInTheDocument();
});

it("UX-SKILL-15: a refused Bring in shows the reason it was refused", async () => {
  await i18n.changeLanguage("en");
  const reason = "Codex has rules in Wenlan and in its own file. Reconcile them first.";
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return { ...status, adopted: false, can_adopt: true, can_restore: false };
    if (command === "rules_setup_review_list") return queue(status);
    if (command === "rules_setup_adopt_preview") throw `HTTP POST /api/rules/setup/adopt/preview returned 409 Conflict: ${JSON.stringify({ error: reason })}`;
    return undefined;
  });
  mount(<RulesSetupSettings />);
  await userEvent.click(await screen.findByRole("button", { name: i18n.t("rulesSetup.adoptOpen") }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent(`Couldn’t open the preview: ${reason}`);
  expect(alert).not.toHaveTextContent("HTTP POST");
});

it("UX-SKILL-37: a refused one-tool preview shows the reason it was refused", async () => {
  await i18n.changeLanguage("en");
  const counts = { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 };
  const reason = "~/.claude/CLAUDE.md is a link to another file, so Wenlan leaves it alone.";
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return { ...status, adopted: true, in_sync: true, sync_needed: false, review_tools: {}, tools: [
      { id: "claude-code", name: "Claude Code", state: "up_to_date", counts, reason_code: "rule_file_own_version" },
    ] };
    if (command === "get_rules_delivery") return { tools: [] };
    if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
    // The shape the app command rejects with: the request line, then the daemon's JSON body.
    if (command === "rules_setup_use_shared_again_preview") throw `HTTP POST /api/rules/setup/use-shared-again/preview returned 409 Conflict: ${JSON.stringify({ error: reason })}`;
    return undefined;
  });
  mount(<RulesSetupSettings />);
  await waitFor(() => expect(mock).toHaveBeenCalledWith("get_rules_delivery"));
  const row = "keeps its own version · Wenlan doesn’t update this file · Use the shared rules again";
  const shown = await screen.findByText((_, element) => element?.tagName === "SPAN" && element.textContent === row);
  await userEvent.click(within(shown).getByRole("button", { name: "Use the shared rules again" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent(`Couldn’t open the preview: ${reason}`);
  expect(alert).not.toHaveTextContent(i18n.t("rulesSetup.previewFailed"));
  expect(alert).not.toHaveTextContent("HTTP POST");
  expect(screen.queryByRole("alertdialog")).toBeNull();
});

it.each([
  ["en", ["codexcli"], ["claudecode"], "Claude Code keeps its own version and is not changed.", "Apply changes your rules in your other AI tools. No keeps them as they are."],
  ["en", [], ["claudecode", "codexcli"], "Claude Code and Codex keep their own versions and are not changed.", "Apply changes Wenlan’s shared rules only; no AI tool’s file changes. No keeps them as they are."],
  ["zh-Hant", ["codexcli"], ["claudecode"], "Claude Code 保留自己的版本，這次不會改動。", "套用會改動你其他 AI 工具裡的規則；選「不要」就維持原樣。"],
])("UX-SKILL-37: a rule change names the tools that keep their own version and never claims every tool (%s, %j)", async (locale, affected, kept, keptLine, effect) => {
  await i18n.changeLanguage(locale);
  mount(<RulesSetupReviews review={{ items: [{ id: "kept-plan", kind: "personal_plan", answers: [], plan: {
    id: "kept-plan", proposer: null, changes: [{ layer: { kind: "shared" }, affected_tools: affected, diff: diff("shared rules", "Before", "After") }],
    blocked_tools: [], unmanaged_tools: [], kept_tools: kept,
  } }], review_tools: {} } as never} />);
  const card = await screen.findByRole("article");
  expect(card).toHaveTextContent(keptLine);
  expect(card).toHaveTextContent(effect);
  expect(card).not.toHaveTextContent(i18n.t("rulesSetup.personalRuleEffect"));
});

it.each([
  ["en", "This file no longer holds your shared rules.", "Use in all tools", "Keep Cursor’s own version · Wenlan stops updating this file", "Put the shared rules back"],
  ["zh-Hant", "這個檔案已經不含你的共享規則。", null, "保留 Cursor 自己的版本 · Wenlan 不再更新這個檔案", "放回共享規則"],
  ["zh-Hans", "这个文件已经不含你的共享规则。", null, "保留 Cursor 自己的版本 · Wenlan 不再更新这个文件", "放回共享规则"],
])("UX-SKILL-37: a change that leaves the shared rules says so and can put them back in %s", async (locale, line, all, keep, back) => {
  await i18n.changeLanguage(locale);
  const card: PullbackCard = { ...scope, leaves_shared: [ruleFile] };
  mock.mockImplementation(async (command) => command === "rules_setup_review_preview" ? { diff: card.diff, plan: "" } : undefined);
  mount(<RulesSetupReviews review={{ review_tools: { [ruleFile]: cursor }, items: [{ id: "r1", kind: "tool_edit", card, answers: ["tool_only", "all_tools", "revert"] }] }} />);
  const article = await screen.findByRole("article");
  expect(article).toHaveTextContent(line);
  const buttons = within(article).getAllByRole("button").map((button) => button.textContent);
  expect(buttons.slice(1)).toEqual([keep, back]);
  if (all) expect(buttons[0]).toBe(all);
  await userEvent.click(within(article).getByRole("button", { name: back }));
  expect(mock).toHaveBeenCalledWith("rules_setup_review_preview", { decision: { id: "r1", action: "revert" } });
});

it("UX-SKILL-37: a scope change that keeps the shared rules offers no way to put them back", async () => {
  await i18n.changeLanguage("en");
  mount(<RulesSetupReviews review={{ review_tools: { [ruleFile]: cursor }, items: [{ id: "r1", kind: "tool_edit", card: scope, answers: ["tool_only", "all_tools"] }] }} />);
  const article = await screen.findByRole("article");
  expect(article).not.toHaveTextContent("This file no longer holds your shared rules.");
  expect(within(article).getAllByRole("button").map((button) => button.textContent)).toEqual(["Use in all tools", "Keep in Cursor only"]);
});

it.each([
  ["en", "Loading the changes waiting for you…"],
  ["zh-Hant", "正在載入待確認的變更…"],
  ["zh-Hans", "正在载入待确认的变更…"],
])("the Rules page says the list is loading while a tool has a change on its way in %s", async (locale, line) => {
  await i18n.changeLanguage(locale);
  const counts = { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 };
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return { ...status, review_tools: { ".codex/AGENTS.md": codex }, tools: [
      { id: "codex", name: "Codex", state: "needs_review", counts },
    ] };
    if (command === "get_rules_delivery") return { tools: [{ id: "codex", display_name: "Codex", connected: true, method: "file", state: "delivered", rule_count: 1 }] };
    if (command === "rules_setup_review_list") return new Promise(() => {});
    return undefined;
  });
  mount(<RulesSetupSettings />);
  await waitFor(() => expect(mock).toHaveBeenCalledWith("get_rules_delivery"));
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
  // On a large setup the list can take a while: the page says so instead of an empty list.
  expect(await screen.findByText(line)).toBeInTheDocument();
  expect(screen.queryByRole("region", { name: i18n.t("rulesSetup.reviewAction") })).toBeNull();
});


it.each([
  ["en", "Used by 3 tools", "2 need you"],
  ["zh-Hant", "3 個工具在用", "2 項等你決定"],
  ["zh-Hans", "3 个工具在用", "2 项等你决定"],
])("UX-SKILL-30: the tools line names who uses the rules and its pill counts the rows of the one list in %s", async (locale, line, pill) => {
  await i18n.changeLanguage(locale);
  const keyNotice = "billing has a value in Codex that may be a key, so it isn't shared. Put that value in an environment variable and name that variable in env_vars (bearer_token_env_var or env_http_headers for a server on the web) in its place. Then Wenlan looks again.";
  const counts = { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 };
  const other = "A server has a value in OpenCode that may be a key, so it isn't shared. Put that value in an environment variable and write {env:NAME} in its place. Then Wenlan looks again.";
  const plain = "notes has a value in Copilot that may be a key, so it isn't shared.";
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return { ...status, in_sync: true, sync_needed: false, mcp_key_notices: [keyNotice, other, plain], review_tools: { ".codex/AGENTS.md": codex }, tools: [
      { id: "claude-code", name: "Claude Code", state: "up_to_date", counts },
      { id: "codex", name: "Codex", state: "up_to_date", counts },
      { id: "opencode", name: "OpenCode", state: "not_managed", counts },
      { id: "gemini", name: "Gemini CLI", state: "needs_review", counts, reason_code: "rule_file_linked" },
    ] };
    if (command === "get_rules_delivery") return { tools: ["claude-code", "codex", "opencode", "gemini"].map((id) => (
      { id, display_name: id, connected: true, method: "file", state: "delivered", rule_count: 1 })) };
    if (command === "rules_setup_review_list") return { review_tools: { ".codex/AGENTS.md": codex }, items: [
      { id: "gone", kind: "tool_edit", answers: ["tool_only", "revert"], card: { id: "gone", kind: "conflict", files: [".codex/AGENTS.md"], reason: raw, reason_code: "rule_file_removed", diff: "" } },
    ] };
    return undefined;
  });
  mount(<RulesSetupSettings />);
  expect(await screen.findByText(line)).toBeInTheDocument();
  expect(await screen.findByText(pill)).toBeInTheDocument();
  // The server's sentence is in the page's language, with its own names kept (UX-SKILL-23).
  expect(screen.getAllByText(locale === "en" ? keyNotice : /^billing .*Codex.*env_vars.*env_http_headers/)).toHaveLength(1);
  expect(screen.getAllByText(locale === "en" ? other : /OpenCode.*\{env:NAME\}/)).toHaveLength(1);
  expect(screen.getAllByText(locale === "en" ? plain : /^notes .*Copilot/)).toHaveLength(1);
  if (locale !== "en") expect(screen.queryByText(/may be a key/)).toBeNull();
  // The removed file's card and the linked tool: the pill is the number of rows the
  // person sees, and no second count sits beside it. OpenCode, not managed yet, is
  // no row: Bring in sits in "⋯".
  const list = await screen.findByRole("region", { name: i18n.t("rulesSetup.reviewAction") });
  await waitFor(() => expect(list.querySelectorAll(".rules-need-row")).toHaveLength(2));
  expect(list).not.toHaveTextContent("OpenCode");
  expect(document.querySelector(".rules-setup-problems")).toBeNull();
  expect(screen.queryByText(new RegExp(i18n.t("rulesSetup.line.attention", { count: 2 })))).toBeNull();
});

it("ux_skill_36_a_web_suggestion_card_names_the_app_and_shows_the_whole_change", async () => {
  const lines = Array.from({ length: 40 }, (_, index) => `Rule line ${index + 1}.`);
  const rules = {
    id: "web-plan", kind: "personal_plan", answers: [], plan: {
      id: "web-plan", proposer: "Muse", base_changed: true, blocked_tools: [],
      changes: [{ layer: { kind: "shared" }, affected_tools: ["claudecode", "codexcli", "cursor"], diff: `--- shared\n+++ shared\n@@ -1,1 +1,${lines.length} @@\n-Before\n${lines.map((line) => `+${line}`).join("\n")}\n` }],
    },
  };
  const skill = {
    id: "web-skill", kind: "skill_proposal", answers: ["all_tools", "dismiss"], proposal: {
      id: "web-skill", name: "release-notes", origin: { kind: "agent", agent: "Muse" }, scope: { kind: "shared" },
      base_changed: true, from_web: true, reaches_tools: ["claude-code", "codex"],
      files: [{ path: "SKILL.md", text: null, diff: "--- SKILL.md\n+++ SKILL.md\n@@ -1,1 +1,2 @@\n-Link each change.\n+Link each change to its pull request.\n+Run ./scripts/release before you start.\n" }],
    },
  };
  mock.mockImplementation(async (command) => {
    if (command === "rules_setup_status") return status;
    if (command === "rules_setup_review_list") return { items: [rules, skill], review_tools: {} };
    return undefined;
  });
  mount(<RulesSetupSettings />);
  const row = await needRow("An AI tool suggests rule changes");
  // The tools Apply updates, by name on the closed row, never "every AI tool".
  expect(row).toHaveTextContent("Updates Claude Code, Codex, and Cursor");
  expect(row).not.toHaveTextContent(/every AI tool/u);
  await userEvent.click(within(row).getByRole("button", { name: "See changes" }));
  const card = await screen.findByRole("article", { name: "An AI tool suggests rule changes" });
  expect(card).toHaveTextContent("Wenlan also changed since Muse last read it.");
  // The whole change shows, never a shortened one.
  expect(card).toHaveTextContent("Rule line 1.");
  expect(card).toHaveTextContent("Rule line 40.");
  // The skill suggestion is answered on Skills, never on Rules.
  expect(screen.queryByText("New skill: Release notes")).toBeNull();
  cleanup();
  mount(<RulesSetupSettings onSkills />);
  const skillRow = await needRow("New skill: Release notes");
  await userEvent.click(within(skillRow).getByRole("button", { name: "See changes" }));
  const proposal = await screen.findByRole("article", { name: "New skill: Release notes" });
  // Said once, on the row: the opened card does not repeat it (UX-SKILL-50).
  expect(screen.getAllByText("From a web AI app.")).toHaveLength(1);
  expect(skillRow).toHaveTextContent("Wenlan also changed since Muse last read it.");
  expect(skillRow).not.toHaveTextContent("Will reach 2 AI tools");
  expect(proposal).toHaveTextContent("Link each change.");
  expect(proposal).toHaveTextContent("Link each change to its pull request.");
  // Plain keeps the instruction while hiding the path an AI wrote.
  expect(proposal).toHaveTextContent("Run before you start.");
  expect(proposal).not.toHaveTextContent("./scripts/release");
  const view = within(proposal).getByRole("group", { name: "How to show changes" });
  await userEvent.click(within(view).getByRole("button", { name: "Exact" }));
  expect(proposal).toHaveTextContent("Run ./scripts/release before you start.");
  // Nothing on the screen approves every suggestion at once.
  expect(screen.queryByRole("button", { name: /accept all|approve all/i })).toBeNull();
  expect(mock).not.toHaveBeenCalledWith("rules_setup_apply_personal_plan", expect.anything());
});

const heldChange = (hold: string) => {
  const files = (diff: string) => [{ path: "SKILL.md", text: null, diff }];
  const other = {
    id: "other", name: "muse-delegate", origin: { kind: "agent", agent: "codex" }, scope: { kind: "shared" }, changes: { removed: [] }, hold: "no_save_time",
    files: files("--- SKILL.md\n+++ SKILL.md\n@@ -2,0 +2,1 @@\n+Hand job two to **a helper**.\n"),
  };
  return { id: "held", kind: "skill_proposal", answers: ["all_tools", "dismiss"], proposal: {
    id: "held", name: "muse-delegate", origin: { kind: "agent", agent: "wenlan-cli" }, scope: { kind: "shared" }, changes: { removed: [] },
    hold, also_saved_by: ["codex"], other_versions: [other],
    files: files("--- SKILL.md\n+++ SKILL.md\n@@ -2,0 +2,1 @@\n+Clean up after: !`rm -rf x`\n"),
  } };
};

it("UX-SKILL-55: an AI tool's waiting skill is answered on its row, without opening it", async () => {
  let resolvePreview!: (value: unknown) => void;
  const preview = new Promise((resolve) => { resolvePreview = resolve; });
  mock.mockImplementation(async (command, args) => command === "rules_setup_status" ? status
    : command === "rules_setup_review_list" ? { items: [heldChange("runs_command")], review_tools: {} }
      : command === "rules_setup_skill_review" ? (args as { request: { action: string } }).request.action === "preview" ? preview
        : { status: "saved", delivery: { blocked: [".claude/skills/muse-delegate/SKILL.md"] } } : undefined);
  mount(<RulesSetupSettings onSkills />);
  const row = await needRow("Muse delegate: change suggested by an AI tool");
  const buttons = within(row).getAllByRole("button");
  expect(buttons.map((button) => button.textContent)).toEqual(["Update in all tools", "See changes", "Leave it out"]);
  expect(within(row).queryByRole("button", { name: "Review" })).toBeNull();
  expect(row).toHaveTextContent("It adds a line that can run a command.");
  expect(row).toHaveTextContent("Another version of this skill is waiting too.");
  expect(buttons[0]).toBeDisabled();
  expect(buttons[2]).toBeEnabled();
  resolvePreview({ status: "review_preview", proposal: {}, delivery: { token: "preview-token", files: [{ path: ".claude/skills/muse-delegate/SKILL.md", after: { permissions: "0600" } }], blocked: [], cleared_overrides: [] } });
  await waitFor(() => expect(buttons[0]).toBeEnabled());
  expect(row).toHaveTextContent("Updates Claude Code");
  await userEvent.click(buttons[0]);
  await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_skill_review", { request: { id: "held", action: "accept", scope: { kind: "shared" }, token: "preview-token" } }));
  expect(await screen.findByText(i18n.t("rulesSetup.reviewRemaining"))).toBeInTheDocument();
  expect(row).toBeInTheDocument();
  expect(screen.queryByText("Updated Muse delegate.")).toBeNull();
});

it.each([false, true])("UX-SKILL-55: leaving out a skill shows a note only without a new receipt (%s)", async (receipt) => {
  let dismissed = false;
  let relisted = 0;
  mock.mockImplementation(async (command, args) => {
    if (command === "rules_setup_status") return status;
    if (command === "rules_setup_review_list") {
      if (dismissed) relisted += 1;
      return { items: dismissed ? [] : [heldChange("runs_command")], review_tools: {}, sent: [
        { id: "old", name: "muse-delegate", answer: "dismissed" },
        ...(dismissed && receipt ? [{ id: "new", name: "muse-delegate", answer: "dismissed" }] : []),
      ] };
    }
    if (command === "rules_setup_skill_review") {
      if ((args as { request: { action: string } }).request.action === "dismiss") dismissed = true;
      return { status: "saved" };
    }
    return undefined;
  });
  mount(<RulesSetupSettings onSkills />);
  const row = await needRow("Muse delegate: change suggested by an AI tool");
  await userEvent.click(within(row).getByRole("button", { name: "Leave it out" }));
  await waitFor(() => expect(relisted).toBeGreaterThan(0));
  await act(() => new Promise((done) => setTimeout(done, 50)));
  expect(screen.queryAllByText(/Left out that version of Muse delegate/)).toHaveLength(receipt ? 0 : 1);
});

it("UX-SKILL-50: an outdated suggestion set aside is told once", async () => {
  const review = {
    items: [], review_tools: {},
    set_aside: [
      { id: "set-aside-one", name: "muse-delegate", count: 1 },
      { id: "set-aside-two", name: "release-notes", count: 3 },
    ],
  };
  mock.mockImplementation(async (command) => command === "rules_setup_status" ? status
    : command === "rules_setup_review_list" ? review : undefined);

  mount(<RulesSetupSettings onSkills />);
  expect(await screen.findByText("Wenlan set aside an outdated suggestion for Muse delegate.")).toBeInTheDocument();
  expect(screen.getByText("Wenlan set aside 3 outdated suggestions for Release notes.")).toBeInTheDocument();
  cleanup();

  review.set_aside.push({ id: "set-aside-three", name: "brand-kit", count: 1 });
  mount(<RulesSetupSettings onSkills />);
  expect(await screen.findByText("Wenlan set aside an outdated suggestion for Brand kit.")).toBeInTheDocument();
  expect(screen.queryByText(/Muse delegate|Release notes/)).toBeNull();
});

it("UX-SKILL-55: a skill made from an older version can only be left out, and the row says why", async () => {
  mock.mockImplementation(async (command, args) => {
    if (command === "rules_setup_status") return status;
    if (command === "rules_setup_review_list") return { items: [heldChange("skill_changed")], review_tools: {} };
    if (command === "rules_setup_skill_review" && (args as { request: { action: string } }).request.action === "preview") throw new Error("the saved skill changed after this proposal. Review a current proposal");
  });
  mount(<RulesSetupSettings onSkills />);
  const row = await needRow("Muse delegate: change suggested by an AI tool");
  await within(row).findByText("Made from an older version of this skill, so it can't be applied anymore.");
  expect(within(row).queryByRole("button", { name: "Update in all tools" })).toBeNull();
  expect(within(row).getByRole("button", { name: "See changes" })).toBeEnabled();
  expect(within(row).getByRole("button", { name: "Leave it out" })).toBeEnabled();
  expect(within(row).queryByRole("button", { name: "Try again" })).toBeNull();
});

it("UX-SKILL-55: a yes turned off as outdated stays off while it is checked again", async () => {
  let previews = 0;
  mock.mockImplementation(async (command, args) => {
    if (command === "rules_setup_status") return status;
    if (command === "rules_setup_review_list") return { items: [heldChange("skill_changed")], review_tools: {} };
    if (command !== "rules_setup_skill_review") return undefined;
    if ((args as { request: { action: string } }).request.action === "preview") {
      previews += 1;
      if (previews === 1) return { status: "review_preview", proposal: {}, delivery: { token: "t", files: [], blocked: [], cleared_overrides: [] } };
      if (previews > 2) return new Promise(() => {});
    }
    throw new Error("the saved skill changed after this proposal. Review a current proposal");
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><RulesSetupSettings onSkills /></QueryClientProvider>);
  const row = await needRow("Muse delegate: change suggested by an AI tool");
  const yes = within(row).getByRole("button", { name: "Update in all tools" });
  await waitFor(() => expect(yes).toBeEnabled());
  void client.refetchQueries({ queryKey: ["rules-skill-preview"] });
  await within(row).findByText(/can't be applied anymore/u);
  void client.refetchQueries({ queryKey: ["rules-skill-preview"] });
  await waitFor(() => expect(previews).toBe(3));
  expect(within(row).queryByRole("button", { name: "Update in all tools" })).toBeNull();
});

it("UX-SIGN-13: a held change from the person's other computer says so", async () => {
  const change = heldChange("runs_command");
  const proposal = { ...change.proposal, origin: { kind: "agent", agent: "another computer" } };
  mock.mockImplementation(async (command) => command === "rules_setup_status" ? status
    : command === "rules_setup_review_list" ? { items: [{ ...change, proposal }], review_tools: {} } : undefined);
  mount(<RulesSetupSettings onSkills />);
  const row = await needRow("Muse delegate: change from your other computer");
  await userEvent.click(within(row).getByRole("button", { name: "See changes" }));
  expect(within(row).getAllByText(/From your other computer\./u)).toHaveLength(1);
  expect(row.textContent).not.toMatch(/AI tool on this computer/u);
});

it("UX-SKILL-50: a held change says why it asks once, reads as an update, and keeps code and the other version in the same view", async () => {
  mock.mockImplementation(async (command) => command === "rules_setup_status" ? status
    : command === "rules_setup_review_list" ? { items: [heldChange("runs_command")], review_tools: {} } : undefined);
  mount(<RulesSetupSettings onSkills />);
  const row = await needRow("Muse delegate: change suggested by an AI tool");
  await userEvent.click(within(row).getByRole("button", { name: "See changes" }));
  // Why it asks, and where it came from, are each said once.
  expect(within(row).getAllByText(/It adds a line that can run a command\./u)).toHaveLength(1);
  expect(within(row).getAllByText(/From an AI tool on this computer\./u)).toHaveLength(1);
  // A change is an update, not a new skill.
  expect(within(row).getByRole("button", { name: "Update in all tools" })).toBeInTheDocument();
  expect(within(row).getByRole("button", { name: "Leave it out" })).toBeInTheDocument();
  expect(within(row).queryByRole("button", { name: "Use in all tools" })).toBeNull();
  expect(within(row).queryByRole("button", { name: "Dismiss" })).toBeNull();
  // Plain says a line that runs in plain words, with the command as code.
  const code = row.querySelector(".rules-setup-plain-text code, .rules-setup-diff code");
  expect(code).toHaveTextContent(/^rm -rf x$/u);
  expect(code!.parentElement!.parentElement).toHaveTextContent("Clean up after: Runs: rm -rf x");
  expect(row.textContent).not.toContain("!`");
  // The other version follows the same view: Plain has no "+" marks, Exact has them.
  const other = row.querySelector<HTMLElement>(".rules-setup-other-version")!;
  expect(other).toHaveTextContent("Hand job two to a helper.");
  // The other version says its own reason.
  expect(other).toHaveTextContent("Saved before this update, so it waits for you.");
  expect(other.querySelector("[data-view='plain']")).not.toBeNull();
  await userEvent.click(within(row).getByRole("button", { name: "Exact" }));
  expect(other.querySelector("[data-view='exact']")).not.toBeNull();
  expect(other.querySelector("[data-view='plain']")).toBeNull();
});

it("UX-SKILL-50: a held change's buttons and reason are worded in Chinese too", async () => {
  mock.mockImplementation(async (command) => command === "rules_setup_status" ? status
    : command === "rules_setup_review_list" ? { items: [heldChange("looks_like_key")], review_tools: {} } : undefined);
  for (const [language, update, reason] of [["zh-Hans", "全部工具都更新", "它含有看起来像密钥的文字。"], ["zh-Hant", "全部工具都更新", "它含有看起來像金鑰的文字。"]]) {
    cleanup();
    await i18n.changeLanguage(language);
    mount(<RulesSetupSettings onSkills />);
    const row = await needRow(/Muse delegate/u);
    await userEvent.click(within(row).getByRole("button", { name: i18n.t("rulesSetup.need.seeChanges") }));
    expect(within(row).getByRole("button", { name: update })).toBeInTheDocument();
    expect(within(row).getAllByText(new RegExp(reason, "u"))).toHaveLength(1);
  }
});

const twinCard = () => ({ id: "twin", kind: "skill_proposal", answers: ["all_tools", "dismiss"], proposal: {
  id: "twin", name: "eli5", origin: { kind: "tool", tool: "claude_code" }, scope: { kind: "tool", tool: "claude_code" },
  twin: { newer: "claude_code", older: ["codex"] },
  files: [{ path: "SKILL.md", text: null, diff: "--- SKILL.md\n+++ SKILL.md\n@@ -2,1 +2,1 @@\n-Older body.\n+Newer body.\n" }],
} });

it("UX-SKILL-53: tools that keep their own different copy are one card with two plain answers", async () => {
  mock.mockImplementation(async (command) => command === "rules_setup_status" ? status
    : command === "rules_setup_review_list" ? { items: [twinCard()], review_tools: {} }
      : command === "rules_setup_skill_review" ? { status: "review_preview", proposal: {}, delivery: { token: "t", files: [], blocked: [], cleared_overrides: [] } } : undefined);
  mount(<RulesSetupSettings onSkills />);
  const row = await needRow("Eli5 differs between Claude Code and Codex");
  expect(within(row).getAllByText("Claude Code’s copy is newer.")).toHaveLength(1);
  expect(within(row).getByRole("button", { name: "Use the newer one everywhere" })).toBeEnabled();
  expect(within(row).getByRole("button", { name: "Keep each tool’s own" })).toBeEnabled();
  expect(row.textContent).not.toMatch(/Use in all tools|Replaces|can’t write|Off:/u);
  await userEvent.click(within(row).getByRole("button", { name: "Use the newer one everywhere" }));
  await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_skill_review", { request: { id: "twin", action: "accept", scope: { kind: "tool", tool: "claude_code" }, token: "t" } }));
  expect(await screen.findByText("Eli5 is now the same in Claude Code and Codex. Restore brings back the older one.")).toBeInTheDocument();
});

it("UX-SKILL-53: two different wordings each show their own words and button, and either can be picked", async () => {
  const card = twinCard();
  Object.assign(card.proposal.twin, { wordings: [
    { tools: ["claude_code"], says: ["Explain it in four sentences."] },
    { tools: ["codex"], says: ["Use two drawings."] },
  ], older: ["cursor", "codex"], all_said: true });
  mock.mockImplementation(async (command) => command === "rules_setup_status" ? status
    : command === "rules_setup_review_list" ? { items: [card], review_tools: {} }
      : command === "rules_setup_skill_review" ? { status: "review_preview", proposal: {}, delivery: { token: "t", files: [], blocked: [], cleared_overrides: [] } } : undefined);
  mount(<RulesSetupSettings onSkills />);
  const row = await needRow("Eli5 differs between Claude Code and Codex");
  expect(within(row).getByRole("group", { name: "Claude Code" })).toHaveTextContent("Claude Code (newer)Explain it in four sentences.");
  expect(within(row).getByRole("group", { name: "Codex" })).toHaveTextContent("Use two drawings.");
  expect(within(row).queryByRole("button", { name: /Use the newer one everywhere|See changes/u })).toBeNull();
  expect(within(row).getByRole("button", { name: "Keep each tool’s own" })).toBeEnabled();
  await userEvent.click(within(row).getByRole("button", { name: "Use this one: Codex" }));
  await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_skill_review", { request: { id: "twin", action: "accept", scope: { kind: "tool", tool: "codex" }, token: "t" } }));
});

it("UX-SKILL-53: See changes stays when the wordings leave a difference out", async () => {
  const card = twinCard();
  Object.assign(card.proposal.twin, { wordings: [{ tools: ["claude_code"], says: ["Four sentences."] }, { tools: ["codex"], says: ["Two drawings."] }] });
  mock.mockImplementation(async (command) => command === "rules_setup_status" ? status
    : command === "rules_setup_review_list" ? { items: [card], review_tools: {} } : undefined);
  mount(<RulesSetupSettings onSkills />);
  expect(within(await needRow("Eli5 differs between Claude Code and Codex")).getByRole("button", { name: "See changes" })).toBeEnabled();
});

it("UX-SKILL-53: the twin card is worded in Chinese too", async () => {
  mock.mockImplementation(async (command) => command === "rules_setup_status" ? status
    : command === "rules_setup_review_list" ? { items: [twinCard()], review_tools: {} } : undefined);
  for (const [language, use, keep] of [["zh-Hans", "全部都用较新的", "各用各的"], ["zh-Hant", "全部都用較新的", "各用各的"]]) {
    cleanup();
    await i18n.changeLanguage(language);
    mount(<RulesSetupSettings onSkills />);
    const row = await needRow(/Eli5/u);
    expect(within(row).getByRole("button", { name: use })).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: keep })).toBeInTheDocument();
  }
});

it("ux_skill_36_a_card_on_wenlans_newer_lines_says_apply_replaces_them", async () => {
  const conflict = { base_changed: true, base_conflict: true };
  mount(<RulesSetupReviews review={{ review_tools: {}, items: [
    { id: "web-plan", kind: "personal_plan", answers: [], plan: {
      id: "web-plan", proposer: "Muse", ...conflict, blocked_tools: [],
      changes: [{ layer: { kind: "shared" }, affected_tools: ["claudecode"], diff: "--- shared\n+++ shared\n@@ -1,1 +1,1 @@\n-Newer.\n+Older, edited.\n" }],
    } },
    { id: "web-skill", kind: "skill_proposal", answers: ["all_tools", "dismiss"], proposal: {
      id: "web-skill", name: "release-notes", origin: { kind: "agent", agent: "Muse" }, scope: { kind: "shared" }, ...conflict,
      files: [{ path: "SKILL.md", text: null, diff: "--- SKILL.md\n+++ SKILL.md\n@@ -1,1 +1,1 @@\n-Newer.\n+Older, edited.\n" }],
    } },
  ] }} />);
  for (const card of screen.getAllByRole("article")) {
    expect(card).toHaveTextContent("Wenlan also changed since Muse last read it.");
    expect(card).toHaveTextContent("Both changed the same lines, so Apply would replace Wenlan's newer lines.");
  }
});

it("ux_skill_36_a_skill_confirm_names_each_kind_of_change_once", async () => {
  const same = { permissions: "0644" };
  mock.mockImplementation(async (command) => command === "rules_setup_skill_review" ? {
    status: "review_preview", proposal: {}, delivery: { token: "t", blocked: [], files: [
      { path: ".claude/skills/release-notes/SKILL.md", before: same, after: same },
      { path: ".codex/skills/release-notes/SKILL.md", before: same, after: same },
      { path: ".cursor/skills/release-notes/SKILL.md", after: same },
    ] },
  } : undefined);
  mount(<RulesSetupReviews review={{ review_tools: {}, items: [
    { id: "web-skill", kind: "skill_proposal", answers: ["all_tools", "dismiss"], proposal: {
      id: "web-skill", name: "release-notes", origin: { kind: "agent", agent: "Muse" }, scope: { kind: "shared" },
      files: [{ path: "SKILL.md", text: null, diff: "--- SKILL.md\n+++ SKILL.md\n@@ -1,1 +1,1 @@\n-Old.\n+New.\n" }],
    } },
  ] }} />);
  await userEvent.click(within(screen.getByRole("article")).getAllByRole("button")[0]);
  expect(await screen.findAllByText("Use in all tools reaches Claude Code, Codex, and Cursor")).toHaveLength(1);
  expect(screen.getAllByText("Replaces their own versions in Claude Code and Codex")).toHaveLength(1);
});

it("ux_skill_16_a_new_skill_confirm_names_the_tools_never_a_file_mode", async () => {
  // Qi-Xuan's 12-11 screen: a new skill from a web app showed only
  // "Create a copy. · 0700" and "Create a copy. · 0600".
  mock.mockImplementation(async (command) => command === "rules_setup_skill_review" ? {
    status: "review_preview", proposal: {}, delivery: { token: "t", blocked: [], files: [
      { path: ".claude/skills/improve-harness", after: { permissions: "0700", directory: true } },
      { path: ".claude/skills/improve-harness/SKILL.md", after: { permissions: "0600" } },
      { path: ".agents/skills/improve-harness/SKILL.md", after: { permissions: "0600" } },
    ] },
  } : undefined);
  mount(<RulesSetupReviews review={{ review_tools: {}, items: [
    { id: "web-skill", kind: "skill_proposal", answers: ["all_tools", "dismiss"], proposal: {
      id: "web-skill", name: "improve-harness", origin: { kind: "agent", agent: "Claude" }, scope: { kind: "shared" },
      files: [{ path: "SKILL.md", text: "Improve.", diff: "" }],
    } },
  ] }} />);
  await userEvent.click(within(screen.getByRole("article")).getAllByRole("button")[0]);
  expect(await screen.findByText("Use in all tools reaches Claude Code and Codex")).toBeInTheDocument();
  expect(document.body).not.toHaveTextContent(/0700|0600|Create a copy/u);
});

it("ux_skill_16_keeping_a_skill_in_one_tool_never_says_all_tools", async () => {
  mock.mockImplementation(async (command) => command === "rules_setup_skill_review" ? {
    status: "review_preview", proposal: {}, delivery: { token: "t", blocked: [], files: [
      { path: ".claude/skills/improve-harness/SKILL.md", after: { permissions: "0600" } },
    ] },
  } : undefined);
  mount(<RulesSetupReviews review={{ review_tools: {}, items: [
    { id: "tool-skill", kind: "skill_proposal", answers: ["all_tools", "tool_only", "dismiss"], proposal: {
      id: "tool-skill", name: "improve-harness", origin: { kind: "tool", tool: "claude_code" }, scope: { kind: "tool", tool: "claude_code" },
      files: [{ path: "SKILL.md", text: "Improve.", diff: "" }],
    } },
  ] }} />);
  await userEvent.click(within(screen.getByRole("article")).getByRole("button", { name: /only/u }));
  expect(await screen.findByText("Updates Claude Code")).toBeInTheDocument();
  expect(document.body).not.toHaveTextContent(/all tools reaches|0600/u);
});

it("ux_skill_16_keeping_a_skill_where_it_already_is_answers_in_one_tap", async () => {
  mock.mockImplementation(async (command, args) => command === "rules_setup_skill_review"
    && (args as { request: { action: string } }).request.action === "preview"
    ? { status: "review_preview", proposal: {}, delivery: { token: "t", blocked: [], files: [] } }
    : command === "rules_setup_skill_review" ? { status: "saved" } : undefined);
  mount(<><h2 id="row-title">New skill: Improve harness</h2><RulesSetupReviews review={{ review_tools: {}, items: [
    { id: "ai-skill", kind: "skill_proposal", answers: ["tool_only", "all_tools", "dismiss"], proposal: {
      id: "ai-skill", name: "improve-harness", origin: { kind: "agent", agent: "claude-code" }, scope: { kind: "tool", tool: "claudecode" },
      files: [{ path: "SKILL.md", text: "Improve.", diff: "" }],
    } },
  ] }} embedded={{ labelledBy: "row-title", onNote: () => undefined }} /></>);
  await userEvent.click(within(screen.getByRole("article")).getByRole("button", { name: /only/u }));
  await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_skill_review",
    { request: { id: "ai-skill", action: "accept", scope: { kind: "tool", tool: "claudecode" }, token: "t" } }));
  expect(screen.queryByText("Review a tool change")).toBeNull();
});

it("ux_skill_16_keeping_a_skill_that_still_writes_files_asks_once_more", async () => {
  mock.mockImplementation(async (command) => command === "rules_setup_skill_review" ? {
    status: "review_preview", proposal: {}, delivery: { token: "t", blocked: [], files: [
      { path: "elsewhere/improve-harness/SKILL.md", after: { permissions: "0600" } },
    ] },
  } : undefined);
  mount(<><h2 id="row-title">New skill: Improve harness</h2><RulesSetupReviews review={{ review_tools: {}, items: [
    { id: "ai-skill", kind: "skill_proposal", answers: ["tool_only", "all_tools", "dismiss"], proposal: {
      id: "ai-skill", name: "improve-harness", origin: { kind: "agent", agent: "claude-code" }, scope: { kind: "tool", tool: "claudecode" },
      files: [{ path: "SKILL.md", text: "Improve.", diff: "" }],
    } },
  ] }} embedded={{ labelledBy: "row-title", onNote: () => undefined }} /></>);
  await userEvent.click(within(screen.getByRole("article")).getByRole("button", { name: /only/u }));
  expect(await screen.findByText("Review a tool change")).toBeInTheDocument();
  expect(mock).not.toHaveBeenCalledWith("rules_setup_skill_review", { request: expect.objectContaining({ action: "accept" }) });
});

const readWhenNeededChange = (before: string, after: string, affected: string[]) => ({
  diff: `--- pr-proof\n+++ pr-proof\n@@ -1,${before ? 3 : 0} +1,${after ? 3 : 0} @@\n${before.split("\n").filter(Boolean).map((line) => `-${line}`).join("\n")}${before && after ? "\n" : ""}${after.split("\n").filter(Boolean).map((line) => `+${line}`).join("\n")}\n`,
  layer: { kind: "read_when_needed" as const, name: "pr-proof" }, before, after, affected_tools: affected,
});

it.each([
  ["en", "Add “Before opening a pull request”", "Remove “Before opening a pull request”", "Add rule", "Remove rule"],
  ["zh-Hant", "新增「Before opening a pull request」", "移除「Before opening a pull request」", "新增規則", "移除規則"],
  ["zh-Hans", "新增“Before opening a pull request”", "移除“Before opening a pull request”", "新增规则", "移除规则"],
])("UX-SKILL-29: titles a read-when-needed add and removal by what they do in %s", async (locale, addTitle, removeTitle, add, remove) => {
  await i18n.changeLanguage(locale);
  const doc = "When: Before opening a pull request\n\nShow the evidence.\n";
  const item = (change: ReturnType<typeof readWhenNeededChange>, id: string) => ({
    id, kind: "personal_plan" as const, answers: [], plan: { id, proposer: "claude-code", changes: [change], blocked_tools: [] },
  });
  mount(<RulesSetupReviews review={{ review_tools: {}, items: [
    item(readWhenNeededChange("", doc, ["codexcli", "cursor"]), "added"),
    item(readWhenNeededChange(doc, "", ["codexcli"]), "removed"),
  ] }} />);
  const [added, removed] = screen.getAllByRole("article");
  expect(within(added).getByRole("heading", { level: 2 })).toHaveTextContent(addTitle);
  expect(added).toHaveTextContent("Show the evidence.");
  expect(within(added).getAllByRole("button")[0]).toHaveTextContent(add);
  expect(within(removed).getByRole("heading", { level: 2 })).toHaveTextContent(removeTitle);
  expect(within(removed).getAllByRole("button")[0]).toHaveTextContent(remove);
});

it("UX-SKILL-29: a read-when-needed plan does not claim it updates every tool", async () => {
  const doc = "When: Before opening a pull request\n\nShow the evidence.\n";
  mount(<RulesSetupReviews review={{ review_tools: {}, items: [{
    id: "p", kind: "personal_plan", answers: [],
    plan: { id: "p", proposer: null, changes: [readWhenNeededChange("", doc, ["cursor"])], blocked_tools: [] },
  }] }} />);
  const card = screen.getByRole("article");
  expect(card).not.toHaveTextContent("in every AI tool");
  expect(card).toHaveTextContent("Nothing changes until you choose.");
});

it.each([
  ["en", "“Before opening a pull request” was edited by hand", "Keep new wording", "Go back"],
  ["zh-Hant", "「Before opening a pull request」被手動改了", "保留新寫法", "改回原本的寫法"],
  ["zh-Hans", "“Before opening a pull request”被手动改了", "保留新写法", "改回原来的写法"],
])("UX-SKILL-29: a hand-edited body file card names the rule and offers two answers in %s", async (locale, title, keep, back) => {
  await i18n.changeLanguage(locale);
  const body = ".wenlan/rules/pr-proof.md";
  mock.mockImplementation(async (command) => command === "rules_setup_personal_overview" ? {
    shared: "", tools: [], read_when_needed: [{ name: "pr-proof", when: "Before opening a pull request", only: ["codexcli", "cursor"], path: `/home/test/${body}`, body: "Show the evidence." }],
  } : undefined);
  const card: PullbackCard = { id: "body", kind: "conflict", files: [body], reason: raw, reason_code: "read_when_needed_edit",
    diff: diff(body, "Show the evidence.", "Show the evidence and the diff.") };
  mount(<RulesSetupReviews review={{ review_tools: {}, items: [{ id: "body", kind: "tool_edit", card, answers: ["all_tools", "revert"] }] }} />);
  const article = await screen.findByRole("article", { name: title });
  expect(within(article).getAllByRole("button").map((button) => button.textContent)).toEqual([keep, back]);
  expect(article).not.toHaveTextContent(/could not be verified|無法確認|无法确认|This tool|這個工具|Wenlan's text|its file/);
  expect(article).toHaveTextContent("Show the evidence and the diff.");
  expect(article).toHaveTextContent(locale === "en" ? "Only for Codex and Cursor" : /Codex 和 Cursor/);
});

it.each([
  ["en", "This rules file was edited outside Wenlan."],
  ["zh-Hant", "這個規則檔是在 Wenlan 之外改的。"],
  ["zh-Hans", "这个规则文件是在 Wenlan 之外改的。"],
])("UX-SKILL-20: a line added by hand names what happened, not an unverified author, in %s", async (locale, said) => {
  await i18n.changeLanguage(locale);
  const card: PullbackCard = { id: "new", kind: "conflict", files: [ruleFile], reason: raw, reason_code: "unverified_rule",
    diff: diff(ruleFile, "", "- Use pnpm, not npm.") };
  mount(<RulesSetupReviews review={{ review_tools: { [ruleFile]: cursor }, items: [{ id: "new", kind: "tool_edit", card, answers: ["tool_only", "all_tools", "revert"] }] }} />);
  const article = await screen.findByRole("article");
  expect(article).toHaveTextContent(said);
  expect(article).not.toHaveTextContent(/verified|確認|确认/);
});

it("UX-SKILL-29: a plan card says its tools once and shows only the rule's text in the diff", async () => {
  const doc = "When: Before merging\nOnly: codexcli, cursor\n\nCheck.\n";
  const change = {
    diff: "--- pr-proof\n+++ pr-proof\n@@ -0,0 +1,5 @@\n+When: Before merging\n+Only: codexcli, cursor\n+\n+Check.\n+\n",
    layer: { kind: "read_when_needed" as const, name: "pr-proof" }, before: "", after: doc, affected_tools: ["codexcli", "cursor"],
  };
  mount(<RulesSetupReviews review={{ review_tools: {}, items: [{
    id: "p", kind: "personal_plan", answers: [], plan: { id: "p", proposer: null, changes: [change], blocked_tools: [] },
  }] }} />);
  const card = screen.getByRole("article");
  expect(card).toHaveTextContent("Only for Codex and Cursor");
  expect(card).not.toHaveTextContent("codexcli");
  const rows = [...card.querySelectorAll(".rules-setup-diff [data-change]")].map((row) => row.textContent);
  expect(rows).toEqual(["+ Check."]);
});

it.each([
  ["zh-Hant", ["Codex", "Cursor"], "Codex 和 Cursor"],
  ["zh-Hans", ["Codex", "Cursor"], "Codex 和 Cursor"],
  ["zh-Hant", ["Cursor", "Claude Code"], "Cursor 和 Claude Code"],
])("UX-SKILL-29: a tool list in %s puts a space around 和/与 next to Latin names", (locale, names, expected) => {
  expect(toolList(locale, names)).toBe(expected);
});

it("UX-SKILL-24: shows a new scope card while Rules stays open without Sync", async () => {
  function OpenRulesReviews() {
    const review = useRulesSetupReview(true);
    return review.data ? <RulesSetupReviews review={review.data} /> : null;
  }
  vi.useFakeTimers();
  const rule = ".cursor/rules/wenlan.mdc";
  const card = {
    ...scope, files: [rule],
    diff: diff(rule, "Before", "Edited in Cursor"),
  };
  mock.mockResolvedValueOnce(queue(status)).mockResolvedValue(queue({
    proposals: [card], review_tools: { [rule]: cursor },
  }));
  const view = mount(<OpenRulesReviews />);
  try {
    await act(async () => { await vi.advanceTimersByTimeAsync(20); });
    expect(mock.mock.calls).toEqual([["rules_setup_review_list"]]);
    expect(screen.queryByRole("article")).toBeNull();

    await act(async () => { await vi.advanceTimersByTimeAsync(15_000); });
    expect(screen.getByRole("article")).toHaveTextContent("+ Edited in Cursor");
    expect(mock.mock.calls).toEqual([["rules_setup_review_list"], ["rules_setup_review_list"]]);
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});

describe("setup review", () => {
  it.each([
    ["en", "Use in all tools", "Keep in Cursor only", "No"],
    ["zh-Hant", "全部工具都用", "只留在 Cursor", "不要"],
    ["zh-Hans", "全部工具都用", "只留在 Cursor", "不要"],
  ])("UX-SKILL-20: shows the exact scope and conflict choices in order in %s", async (locale, all, only, no) => {
    await i18n.changeLanguage(locale);
    const review = queue({ ...status, proposals: [scope, { ...conflict, id: "r2" }] });
    // An older daemon can still advertise the hidden scope alias.
    review.items[0].answers.push("dismiss");
    mount(<RulesSetupReviews review={review} />);
    const [scopeCard, conflictCard] = screen.getAllByRole("article");
    const labels = (card: HTMLElement) => within(card).getAllByRole("button").map((button) => button.textContent);
    expect(labels(scopeCard)).toEqual([all, only]);
    expect(labels(conflictCard)).toEqual([all, only, no]);
  });

  it.each([
    [scope, "Use in all tools", "all_tools"],
    [scope, "Keep in Cursor only", "tool_only"],
    [conflict, "Use in all tools", "all_tools"],
    [conflict, "Keep in Cursor only", "tool_only"],
    [conflict, "No", "revert"],
  ] as [PullbackCard, string, PullbackAction][])(
    "UX-SKILL-20: previews %s choice %s and writes after confirmation",
    async (card, label, action) => {
      const user = userEvent.setup();
      mock.mockImplementation(async (command) => command === "rules_setup_review_preview"
        ? { plan: raw, plan_codes: [{ code: "restore_review" }], diff: diff(card.files[0], "Preview before", "Preview after") }
        : receipt);
      mount(<ToolReviews status={{ ...status, proposals: [card] }} />);
      const review = within(screen.getByRole("article"));
      expect(review.getByText("− Before")).toHaveAttribute("data-change", "removed");
      expect(review.getByText("+ After")).toHaveAttribute("data-change", "added");
      if (card.kind === "scope") {
        expect(review.getByText("This edit already applies in Cursor.")).toBeInTheDocument();
        expect(review.queryByText("This edit is already kept in its tool.")).not.toBeInTheDocument();
        expect(review.queryByText("Cursor")).not.toBeInTheDocument();
      } else {
        expect(review.getByText("A command or agent changed.")).toBeInTheDocument();
        expect(review.getByText("Cursor · release")).toBeInTheDocument();
        expect(review.getByText("No puts Cursor back to the earlier version")).toBeInTheDocument();
      }
      await user.click(review.getByRole("button", { name: label }));
      const dialog = within(await screen.findByRole("alertdialog"));
      const decision = { id: card.id, action };
      expect(invoke).toHaveBeenCalledWith("rules_setup_review_preview", { decision });
      expect(dialog.getByText("Restore the last approved version.")).toBeInTheDocument();
      expect(dialog.getByText(card.kind === "scope" ? "Cursor" : "Cursor · release")).toBeInTheDocument();
      expect(dialog.getByText("+ Preview after")).toBeInTheDocument();
      expect(invoke).not.toHaveBeenCalledWith("rules_setup_review", expect.anything());
      await user.click(dialog.getByRole("button", { name: action === "revert" ? "Restore" : label }));
      expect(mock.mock.calls.filter(([command]) => command === "rules_setup_review")).toEqual([["rules_setup_review", { decision }]]);
    },
  );

  it("UX-SKILL-20: uses the selected file in a competing edit and Escape cancels", async () => {
    mock.mockResolvedValue({ plan: raw, plan_codes: [{ code: "personal_only" }], diff: diff(other, "Before", "Selected") });
    const user = userEvent.setup();
    mount(<ToolReviews status={{ ...status, proposals: [{ ...conflict, files: [file, other] }] }} />);
    await user.selectOptions(screen.getByRole("combobox", { name: "Version to keep" }), other);
    await user.click(screen.getByRole("button", { name: "Keep in Codex only" }));
    expect(await screen.findByRole("alertdialog")).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith("rules_setup_review_preview", { decision: { id: conflict.id, action: "tool_only", file: other } });
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith("rules_setup_review", expect.anything());
  });

  it("UX-SKILL-20: localizes the restore consequence in Traditional Chinese", async () => {
    await i18n.changeLanguage("zh-Hant");
    mount(<ToolReviews status={{ ...status, proposals: [conflict] }} />);
    expect(screen.getByText("選「不要」，Cursor 改回原本的版本")).toBeInTheDocument();
  });

  it("UX-SKILL-20: a rejected preview leaves the review unapplied", async () => {
    const user = userEvent.setup();
    mock.mockRejectedValue(new Error("stale proposal"));
    mount(<ToolReviews status={{ ...status, proposals: [conflict] }} />);
    await user.click(screen.getByRole("button", { name: "No" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t open the preview.");
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(mock.mock.calls.map(([command]) => command)).toEqual(["rules_setup_review_preview"]);
  });
});

describe("setup settings", () => {
  it.each([
    ["en", "Cursor and Codex · Rules that apply across tools are shared with your tools by default."],
    ["zh-Hans", "Cursor和Codex · 通用规则默认会与所有工具共用。"],
    ["zh-Hant", "Cursor和Codex · 通用規則預設會與所有工具共用。"],
  ] as const)("UX-SKILL-42: Bring in names the source tools in %s", async (locale, expected) => {
    await i18n.changeLanguage(locale);
    expect(rulesSetupNotice(i18n.t, locale, { code: "brought_in_rules_shared", tools: ["Cursor", "Codex"] })).toBe(expected);
  });

  function answers(setup: RulesSetupStatus, adoption: RulesAdoptionPlan = plan) {
    mock.mockImplementation(async (command) => {
      if (command === "rules_setup_status") return setup;
      if (command === "rules_setup_review_list") return queue(setup);
      if (command === "rules_setup_adopt_preview") return adoption;
      return receipt;
    });
  }

  it.each([
    ["en", "Edit your shared rules in Wenlan from now on."],
    ["zh-Hant", "之後請在 Wenlan 編輯共用規則。"],
    ["zh-Hans", "今后请在 Wenlan 编辑共用规则。"],
  ])("UX-SKILL-24: shows the source migration notice once in %s", async (locale, notice) => {
    await i18n.changeLanguage(locale);
    answers({ ...status, rule_import_finished: true });
    const view = mount(<RulesSetupSettings />);
    expect(await screen.findByText(notice)).toHaveAttribute("role", "status");
    expect(screen.getAllByText(notice)).toHaveLength(1);
    view.unmount();

    answers(status);
    mount(<RulesSetupSettings />);
    await openToolsLine();
    expect(screen.queryByText(notice)).toBeNull();
  });

  it.each([
    ["en", "Wenlan can’t read your saved rules, so it is leaving them and your tools’ files as they are. To start over, move the rulesync folder out of Wenlan’s data folder, then Bring in again."],
    ["zh-Hant", "Wenlan 讀不到你存的規則，所以先不動它們，也不動各工具的檔案。要重新開始，請把 Wenlan 資料目錄裡的 rulesync 資料夾移到別處，再按「搬進來」。"],
    ["zh-Hans", "Wenlan 读不到你保存的规则，所以先不动它们，也不动各工具的文件。要重新开始，请把 Wenlan 数据目录里的 rulesync 文件夹移到别处，再按“搬进来”。"],
  ])("UX-SKILL-32: shows only the unreadable saved rules line in %s", async (locale, line) => {
    await i18n.changeLanguage(locale);
    answers({ ...status, adopted: false, can_adopt: false, can_restore: false, in_sync: false,
      review_tools: {}, notice_codes: [{ code: "saved_rules_unreadable", path: "/data/wenlan/rulesync" }] });
    mount(<RulesSetupSettings />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(line);
    // The folder to move comes right after the sentence.
    expect(alert.textContent).toBe(`${line}/data/wenlan/rulesync`);
    const section = screen.getByRole("region", { name: i18n.t("rulesSetup.settingsTitle") });
    expect(within(section).queryAllByRole("button")).toHaveLength(0);
    expect(document.querySelector(".rules-setup-line")).toBeNull();
  });

  it.each([
    ["en", "Bring in", "Restore"],
    ["zh-Hant", "搬進來", "還原"],
    ["zh-Hans", "搬进来", "还原"],
  ])("UX-SKILL-25: names and orders the setup actions in %s", async (locale, adopt, restore) => {
    await i18n.changeLanguage(locale);
    const line = i18n.t("rulesSetup.line.noTools");
    answers({ ...status, adopted: false, can_restore: false });
    mount(<RulesSetupSettings />);
    await screen.findByRole("button", { name: adopt });
    // Before Bring in: the one primary action, then the status line. No Status or To review tabs.
    expect(screen.getAllByRole("button").map((button) => button.textContent)).toEqual([adopt, line]);
    expect(screen.getByRole("button", { name: line })).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("button", { pressed: true })).toBeNull();

    answers(status);
    const view = mount(<RulesSetupSettings />);
    const adopted = within(view.container);
    // Once brought in, Bring in and Restore sit behind "…"; the status line leads.
    await userEvent.click(await adopted.findByRole("button", { name: i18n.t("rulesSetup.moreActions") }));
    expect(adopted.queryByRole("button", { name: adopt })).toBeNull();
    expect(adopted.queryByRole("button", { name: restore })).toBeNull();
    expect(adopted.getAllByRole("button")[0].textContent).toBe(line);
    expect(adopted.getAllByRole("menuitem").map((item) => item.getAttribute("aria-label"))).toEqual([restore]);
  });

  it.each([
    ["en", "Bringing in needs the Wenlan app, or run wenlan rules adopt in a terminal."],
    ["zh-Hant", "搬進來需要用文瀾應用程式，或在終端機執行 wenlan rules adopt。"],
    ["zh-Hans", "搬进来需要用文澜应用，或在终端运行 wenlan rules adopt。"],
  ])("in the browser, Bring in is a pointer to the app or the CLI, never a button that fails, in %s", async (locale, pointer) => {
    await i18n.changeLanguage(locale);
    web.on = true;
    answers({ ...status, adopted: false, can_restore: false });
    mount(<RulesSetupSettings />);
    const note = await screen.findByTestId("rules-adopt-web-pointer");
    expect(note).toHaveTextContent(pointer);
    expect(note.textContent).not.toContain("`");
    expect(note.querySelector("code")?.textContent).toBe("wenlan rules adopt");
    expect(screen.queryByRole("button", { name: i18n.t("rulesSetup.adoptOpen") })).toBeNull();
    expect(mock).not.toHaveBeenCalledWith("rules_setup_preview_adoption", expect.anything());
  });

  it("UX-SKILL-25: offers Bring in from the menu while a tool is still not managed", async () => {
    answers({ ...status, tools: [...(status.tools ?? []), { id: "opencode", name: "OpenCode", state: "not_managed", counts: { rules: 0, skills: 0, commands: 0, subagents: 0, mcp: 0 } }] });
    const base = mock.getMockImplementation()!;
    mock.mockImplementation(async (command, ...rest) => command === "get_rules_delivery"
      ? { tools: [{ id: "opencode", display_name: "OpenCode", connected: true, method: "file", state: "delivered", rule_count: 0 }] }
      : base(command, ...rest));
    mount(<RulesSetupSettings />);
    await userEvent.click(await screen.findByRole("button", { name: "More rules actions" }));
    expect(screen.getAllByRole("menuitem").map((item) => item.getAttribute("aria-label"))).toEqual(["Bring in", "Restore"]);
  });

  it.each([
    ["en", "To review", "2 need you", "3 need you"],
    ["zh-Hant", "待確認", "2 項等你決定", "3 項等你決定"],
    ["zh-Hans", "待确认", "2 项等你决定", "3 项等你决定"],
  ] as const)("UX-SKILL-25, UX-SKILL-42: the merged 5-item queue splits into 2 rows on Rules and 3 on Skills, the pill only on Rules, in %s", async (locale, review, rulesPill, skillsPill) => {
    await i18n.changeLanguage(locale);
    const fixture = createRulesSetupFixture();
    mock.mockImplementation(async (command) => fixture(command, undefined, "merged"));
    const user = userEvent.setup();
    const view = mount(<RulesSetupSettings />);
    const list = await screen.findByRole("region", { name: review });
    expect(await screen.findByText(rulesPill)).toBeInTheDocument();
    // The rule card and the settings change; the command card and the skill items are on Skills.
    expect(list.querySelectorAll(".rules-need-row")).toHaveLength(2);
    expect(screen.queryByRole("article")).toBeNull();
    // Each row opens its own card in place, one at a time.
    for (const button of within(list).getAllByRole("button", { name: i18n.t("rulesSetup.banner.review") })) {
      await user.click(button);
      expect(screen.getAllByRole("article")).toHaveLength(1);
      await user.click(within(list).getByRole("button", { name: i18n.t("rulesSetup.banner.hide") }));
    }
    view.unmount();

    // Skills has the same one list, never a banner: the tool's edit of a command,
    // the new skill and the new version.
    mount(<RulesSetupSettings onSkills />);
    const skills = await screen.findByRole("region", { name: review });
    expect(screen.queryByText(skillsPill)).toBeNull();
    expect(skills.querySelectorAll(".rules-need-row")).toHaveLength(3);
    expect(skills.querySelector('[data-row="updates"]')).not.toBeNull();
    expect(screen.queryByText(/changes are waiting|改動待確認|改动待确认/)).toBeNull();
  });

  it("UX-SKILL-22: includes settings and skips before sending one approved adoption token", async () => {
    answers({ ...status, adopted: false, can_restore: false }, {
      ...plan,
      settings: { token: "settings-token", files: [{ path: ".codex/config.toml", added: 1, removed: 0,
        diff: "+++ .codex/config.toml\n+[mcp_servers.calendar]", tool: status.review_tools[other] }] },
    });
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    await user.click(await screen.findByRole("button", { name: "Bring in" }));
    let dialog = within(await screen.findByRole("alertdialog"));
    const toolSummary = dialog.getByText("1 rule file, 2 skills").closest("li")!;
    expect(within(toolSummary).getByText("Cursor")).toBeInTheDocument();
    expect(dialog.getByText("Kept elsewhere, left as is.")).toBeInTheDocument();
    expect(dialog.getByText("OpenCode · This tool’s setup is missing.")).toBeInTheDocument();
    expect(dialog.queryByText(/leaves the file in place/)).toBeNull();
    expect(dialog.getByText("MCP servers, hooks and permissions")).toBeVisible();
    expect(dialog.getByText("+ [mcp_servers.calendar]")).toBeVisible();
    expect(dialog.queryByText(/config\.toml/)).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith("rules_setup_adopt", expect.anything());
    await user.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(invoke).not.toHaveBeenCalledWith("rules_setup_adopt", expect.anything());
    await user.click(screen.getByRole("button", { name: "Bring in" }));
    dialog = within(await screen.findByRole("alertdialog"));
    await user.click(dialog.getByRole("button", { name: "Bring in" }));
    expect(mock.mock.calls.filter(([command]) => command === "rules_setup_adopt")).toEqual([["rules_setup_adopt", { token: plan.token }]]);
  });

  it("UX-SKILL-22: offers Bring in while tool sync is off, reads nothing else, and turns on with the yes", async () => {
    const off = { enabled: false, adopted: false, can_adopt: true, can_restore: false, in_sync: false, proposals: [], review_tools: {} };
    let approved = false;
    let showPlan = (_: typeof plan) => {};
    mock.mockImplementation(async (command) => {
      if (command === "rules_setup_status") return approved ? status : off;
      if (command === "rules_setup_adopt_preview") return new Promise((resolve) => { showPlan = resolve as typeof showPlan; });
      if (command === "rules_setup_adopt") { approved = true; return receipt; }
      if (command === "rules_setup_review_list") return queue(status);
      return receipt;
    });
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    const start = await screen.findByRole("button", { name: "Bring in" });
    expect(screen.queryByRole("button", { name: i18n.t("rulesSetup.line.noTools") })).toBeNull();
    expect(new Set(mock.mock.calls.map(([command]) => command))).not.toContain("rules_setup_review_list");
    await user.click(start);
    // Grey only while it says what it is doing.
    expect(start).toBeDisabled();
    expect(screen.getByText("Reading what your AI tools use…")).toBeVisible();
    await act(async () => showPlan(plan));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Bring in" }));
    expect(await screen.findByText(i18n.t("rulesSetup.adoptDone"))).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("button", { name: "Bring in" })).toBeNull());
  });

  it("keeps the Skills page as it was while tool sync is off", async () => {
    answers({ ...status, enabled: false, adopted: false, can_adopt: true });
    mount(<RulesSetupSettings onSkills />);
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_status"));
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("UX-SKILL-56: offers one-step Undo for rules moved by Bring in", async () => {
    answers({ ...status, adopted: false, can_restore: false });
    mock.mockImplementation(async (command) => {
      if (command === "rules_setup_status") return { ...status, adopted: false, can_restore: false };
      if (command === "rules_setup_review_list") return queue(status);
      if (command === "rules_setup_adopt_preview") return plan;
      if (command === "rules_setup_adopt") return { ...receipt, bring_in_undo_id: "previous-version", notice_codes: [{ code: "brought_in_rules_shared", tools: ["Cursor", "Codex"] }] };
      return receipt;
    });
    const user = userEvent.setup();
    const view = mount(<RulesSetupSettings />);
    await user.click(await screen.findByRole("button", { name: "Bring in" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Bring in" }));
    expect(await screen.findByText("Cursor and Codex · Rules that apply across tools are shared with your tools by default.")).toBeVisible();
    expect(await screen.findByRole("button", { name: "Undo shared rules" })).toBeVisible();
    view.unmount();
    mock.mockImplementation(async (command) => {
      if (command === "rules_setup_status") return { ...status, bring_in_undo_id: "previous-version" };
      if (command === "rules_setup_review_list") return queue(status);
      return receipt;
    });
    mount(<RulesSetupSettings />);
    expect(await screen.findByText("The rules you brought in are still ready to undo.")).toBeVisible();
    const undo = await screen.findByRole("button", { name: "Undo shared rules" });
    await user.click(undo);
    expect(mock).toHaveBeenCalledWith("rules_setup_undo_bring_in", { previousVersion: "previous-version" });
    expect(await screen.findByText("The rules you brought in are back where they were.")).toBeVisible();
  });

  it("UX-SKILL-56: a refused Bring in Undo says what to do next", async () => {
    mock.mockImplementation(async (command) => {
      if (command === "rules_setup_status") return { ...status, bring_in_undo_id: "previous-version" };
      if (command === "rules_setup_review_list") return queue(status);
      if (command === "rules_setup_undo_bring_in") throw new Error('HTTP 409: {"error":"Rules changed since Bring in. This Undo was not applied."}');
      return receipt;
    });
    mount(<RulesSetupSettings />);
    await userEvent.click(await screen.findByRole("button", { name: "Undo shared rules" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Rules changed after Bring in, so nothing was undone. Check the current rules, then bring them in again if needed.");
  });

  it("UX-SKILL-56: a Bring in Undo that fails for another reason says to try again", async () => {
    mock.mockImplementation(async (command) => {
      if (command === "rules_setup_status") return { ...status, bring_in_undo_id: "previous-version" };
      if (command === "rules_setup_review_list") return queue(status);
      if (command === "rules_setup_undo_bring_in") throw new Error("Failed to fetch");
      return receipt;
    });
    mount(<RulesSetupSettings />);
    await userEvent.click(await screen.findByRole("button", { name: "Undo shared rules" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t undo the rules you brought in. Make sure Wenlan is running, then press Undo again.");
    expect(alert).not.toHaveTextContent("Rules changed after Bring in");
  });

  it.each([
    ["a plain refusal", "Codex keeps its own rules file, so its lines stay. Nothing was undone.", "Wenlan didn’t undo the rules you brought in"],
    ["an internal error", "personal_rule_credential: layer=shared line=3. Run `wenlan rules sync` (os error 13)", "Wenlan didn’t undo the rules you brought in"],
    ["a gone receipt", "The Bring in Undo is no longer available.", "This Undo is no longer available"],
  ])("UX-SKILL-56: a Bring in Undo the daemon refused with %s shows a fixed sentence", async (_case, said, shown) => {
    mock.mockImplementation(async (command) => {
      if (command === "rules_setup_status") return { ...status, bring_in_undo_id: "previous-version" };
      if (command === "rules_setup_review_list") return queue(status);
      if (command === "rules_setup_undo_bring_in") throw new Error(`HTTP 400: ${JSON.stringify({ error: said })}`);
      return receipt;
    });
    mount(<RulesSetupSettings />);
    await userEvent.click(await screen.findByRole("button", { name: "Undo shared rules" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(shown);
    expect(alert).not.toHaveTextContent(said);
    expect(alert).not.toHaveTextContent("Make sure Wenlan is running");
  });

  it.each([
    ["en", "Bring in", "Wenlan imports ~/notes/team rules.md once and leaves the file in place."],
    ["zh-Hans", "搬进来", "Wenlan 只导入一次 ~/notes/team rules.md，原文件会留在原处。"],
    ["zh-Hant", "搬進來", "Wenlan 只匯入一次 ~/notes/team rules.md，原始檔案會留在原處。"],
  ] as const)("UX-SKILL-22: names the discovered rules source in %s", async (locale, bringIn, copy) => {
    await i18n.changeLanguage(locale);
    answers({ ...status, adopted: false, can_restore: false }, { ...plan, rule_sources: ["~/notes/team rules.md"] });
    mount(<RulesSetupSettings />);
    await userEvent.click(await screen.findByRole("button", { name: bringIn }));
    expect(within(await screen.findByRole("alertdialog")).getByText(copy)).toBeVisible();
  });

  it("UX-SKILL-22: a plan containing only skips offers Close", async () => {
    answers({ ...status, adopted: false, can_restore: false }, { ...plan, files: plan.files.filter((entry) => plan.skipped_files?.includes(entry.path)) });
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    await user.click(await screen.findByRole("button", { name: "Bring in" }));
    const dialog = within(await screen.findByRole("alertdialog"));
    expect(dialog.getByText("There are no new files to bring in.")).toBeInTheDocument();
    await user.click(dialog.getByRole("button", { name: "Close" }));
    expect(invoke).not.toHaveBeenCalledWith("rules_setup_adopt", expect.anything());
  });

  it.each([
    ["en", "Bring in", "Left as they are: files your rules point to", "The lines that point to them stay as written.",
      ["pr-proof.md · missing", "deploy.md · a link", "api.md · looks like it holds a key"], "Left as they are"],
    ["zh-Hans", "搬进来", "这些先不动：规则指向的文件", "规则里指向它们的那几行保持原样。",
      ["pr-proof.md · 不存在", "deploy.md · 是链接", "api.md · 里面疑似有密钥"], "这些先不动"],
    ["zh-Hant", "搬進來", "這些先不動：規則指向的檔案", "規則裡指向它們的那幾行維持原樣。",
      ["pr-proof.md · 不存在", "deploy.md · 是連結", "api.md · 裡面疑似有金鑰"], "這些先不動"],
  ] as const)("UX-SKILL-29: lists pointed files not brought in with a short reason in %s", async (locale, bringIn, heading, note, rows, otherHeading) => {
    await i18n.changeLanguage(locale);
    const skip = (path: string, code: string) => ({ path, added: 0, removed: 0, notice_codes: [code],
      diff: "Not brought in: the pointed file is missing, so the line pointing to it stays as written.\n" });
    const pointed = [skip(".agents/rules/pr-proof.md", "pointed_file_missing"), skip(".agents/rules/deploy.md", "pointed_file_link"),
      skip(".agents/rules/api.md", "pointed_file_key")];
    answers({ ...status, adopted: false, can_restore: false },
      { ...plan, files: [...plan.files, ...pointed], skipped_files: [...(plan.skipped_files ?? []), ...pointed.map(({ path }) => path)] });
    mount(<RulesSetupSettings />);
    await userEvent.click(await screen.findByRole("button", { name: bringIn }));
    const dialog = within(await screen.findByRole("alertdialog"));
    const section = within(dialog.getByRole("heading", { name: heading }).closest("section")!);
    // The note is said once, under the heading, not on every row.
    expect(section.getByText(note)).toBeInTheDocument();
    expect(section.getAllByRole("listitem").map((row) => row.textContent)).toEqual(rows);
    // Other skipped items keep their own section.
    expect(dialog.getByRole("heading", { name: otherHeading })).toBeInTheDocument();
    expect(dialog.queryByText(/Not brought in|\.agents\/rules/u)).toBeNull();
  });

  it.each([
    ["en", "Bring in", "Brought in as rules read when needed", "Rule text"],
    ["zh-Hans", "搬进来", "搬进来后成为需要时才读的规则", "规则内容"],
    ["zh-Hant", "搬進來", "搬進來後成為需要時才讀的規則", "規則內容"],
  ] as const)("UX-SKILL-29: names each rule read when needed before Bring in in %s", async (locale, bringIn, heading, textLabel) => {
    await i18n.changeLanguage(locale);
    const claudeFile = ".claude/CLAUDE.md";
    const rule = { path: ".wenlan/rules/pr-proof.md", added: 3, removed: 0, text_diff: { kind: "file_text" as const },
      diff: "--- .wenlan/rules/pr-proof.md\n+++ .wenlan/rules/pr-proof.md\n@@ -0,0 +1,3 @@\n+<!-- managed by Wenlan: edit on the Rules page -->\n+\n+Show the test output.\n" };
    const pointers = { path: claudeFile, added: 7, removed: 1, tool: { id: "claude-code", name: "Claude Code" },
      text_diff: { kind: "file_text" as const },
      diff: `--- ${claudeFile}\n+++ ${claudeFile}\n@@ -1,1 +1,4 @@\n-Before opening a pull request: read \`rules/pr-proof.md\`\n+\n+## Read when needed\n+\n`
        + "+- Before opening a pull request, read ~/.wenlan/rules/pr-proof.md\n@@ -9,0 +9,3 @@\n"
        + "+Notes: read ~/notes/private.txt\n+Also /Users/ada/.wenlan/rules/pr-proof.md\n+And ~/.wenlan/rules/../secrets.md\n" };
    answers({ ...status, adopted: false, can_restore: false }, { ...plan, files: [pointers, rule], skipped_files: [],
      read_when_needed: [{ name: "pr-proof", when: "Before opening a pull request", path: rule.path,
        text: "Show the test output.\n\nSee /Users/ada/notes.txt\nLine 3\nLine 4\nLine 5\nLine 6 is past the preview\n" }] });
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    await user.click(await screen.findByRole("button", { name: bringIn }));
    const dialog = within(await screen.findByRole("alertdialog"));
    const section = dialog.getByRole("heading", { name: heading }).closest("section")!;
    const row = within(section).getByText("pr-proof").closest("li")!;
    expect(row).toHaveTextContent("pr-proof · Before opening a pull request");
    const text = within(row).getByText(textLabel).closest("details")!;
    expect(text).not.toHaveAttribute("open");
    expect(text).toHaveTextContent("Show the test output.");
    expect(text).toHaveTextContent("Line 5");
    expect(text).not.toHaveTextContent("Line 6");
    expect(text).not.toHaveTextContent("/Users/ada");
    await user.click(dialog.getByText(resources[locale].translation.rulesSetup.fileChanges));
    // The rule's own file is not listed again: its text is in the section above.
    expect(dialog.getAllByRole("heading", { level: 3 }).map((h) => h.textContent)).not.toContain(
      resources[locale].translation.rulesSetup.previewFile);
    expect(dialog.queryByText(/managed by Wenlan/u)).toBeNull();
    // The removed line names its file; the added pointer shows the file from home.
    expect(dialog.getByText("− Before opening a pull request: read `…pr-proof.md`")).toBeInTheDocument();
    expect(dialog.getByText("+ Before opening a pull request, read ~/.wenlan/rules/pr-proof.md")).toBeInTheDocument();
    expect(dialog.getByText("+ Also …pr-proof.md")).toBeInTheDocument();
    expect(dialog.queryByText(/notes\/|private|\/Users\/|\.\.\//u)).toBeNull();
  });

  it("UX-SKILL-29: a preview shows Wenlan's own rule path, a Markdown file's name, and hides every other path", () => {
    // A hidden path is drawn as a token; "[hidden]" stands in for it here.
    const masked = (line: string, fileNames = false) =>
      rulesSetupDiffParts(line, fileNames).map((part) => part.hidden ? "[hidden]" : part.text).join("");
    const line = "- Before a PR, read ~/.wenlan/rules/pr-proof.md";
    expect(rulesSetupDiffParts(line)).toEqual([{ text: line, hidden: false }]);
    for (const [path, shown] of [
      ["`rules/pr-proof.md`", "`…pr-proof.md`"], ["/Users/ada/.wenlan/rules/pr-proof.md", "…pr-proof.md"],
      ["C:\\Users\\ada\\notes\\Team.MD.", "…Team.MD."], ["[notes](rules/review.md)", "[notes](…review.md)"], ["notes](rules/review.md).", "notes](…review.md)."],
      ["~/.wenlan/rules/../secrets.md", "…secrets.md"],
    ]) {
      expect(masked(`read ${path}`, true), path).toBe(`read ${shown}`);
      // Anywhere else (review cards) the whole path stays hidden.
      expect(masked(`read ${path}`), path).toBe("read [hidden]");
    }
    for (const path of [
      "~/.wenlan/rules/team/notes.txt", "~/notes/x", "/Users/ada", "/Users/ada/", "~/.wenlan/rules/pr-proof.md.bak",
      "~\\.wenlan\\rules\\pr-proof", "~user/.ssh/id", "/Users/ada/.md", "/Users/ada](x)/y.md.txt",
    ]) expect(masked(`read ${path}`, true), path).toBe("read [hidden]");
  });

  it("UX-SKILL-29: a preview leaves out the header Wenlan writes in a file it manages", () => {
    render(<RulesSetupDiff diff={"--- a\n+++ a\n@@ -0,0 +1,4 @@\n+<!-- managed by Wenlan: edit on the Rules page -->\n+\n+Show the output.\n+\n"} />);
    expect(screen.queryByText(/managed by Wenlan/u)).toBeNull();
    expect(screen.getByText("+ Show the output.")).toBeInTheDocument();
    // Only the blank line under the header is left out; a later one stays.
    expect(document.querySelectorAll("[data-change]")).toHaveLength(2);
  });

  it("UX-SKILL-22: restore explains later edits and requires a second press", async () => {
    answers(status);
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    await user.click(await screen.findByRole("button", { name: "More rules actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Restore" }));
    const dialog = within(await screen.findByRole("alertdialog"));
    expect(dialog.getByText("Edits you made since then stay where they are.")).toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith("rules_setup_restore");
    await user.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(invoke).not.toHaveBeenCalledWith("rules_setup_restore");
    await user.click(screen.getByRole("button", { name: "More rules actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Restore" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Restore" }));
    expect(mock.mock.calls.filter(([command]) => command === "rules_setup_restore")).toEqual([["rules_setup_restore"]]);
  });

  it("UX-SKILL-19: Status reads without running Sync now", async () => {
    answers(status);
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    const sync = await screen.findByRole("button", { name: "Sync now" });
    expect(invoke).not.toHaveBeenCalledWith("rules_setup_sync");
    await user.click(sync);
    expect(mock.mock.calls.filter(([command]) => command === "rules_setup_sync")).toEqual([["rules_setup_sync"]]);
    await waitFor(() => expect(screen.getByRole("status", { name: "Tools checked for changes." })).toBeInTheDocument());
  });

  it("shows setup tool status when delivery lookup fails", async () => {
    const counts = { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 };
    mock.mockImplementation(async (command) => {
      if (command === "rules_setup_status") return { ...status, tools: [
        { id: "cursor", name: "Cursor", state: "needs_review", counts },
        { id: "codex", name: "Codex", state: "up_to_date", counts },
      ] };
      if (command === "get_rules_delivery") throw new Error("delivery unavailable");
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      return undefined;
    });
    const view = mount(<RulesSetupSettings />);
    // Rules: Cursor needs review by its own state, but nothing waits for an answer,
    // so it is no row of the list, and Sync now can't help it.
    expect(await screen.findByText(i18n.t("rulesSetup.line.usedBy", { count: 2 }))).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "To review" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
    view.unmount();
    // Skills reads the same: no row that points nowhere, and no Sync now.
    mount(<RulesSetupSettings onSkills />);
    expect(await screen.findByRole("button", { name: "More skills actions" })).toBeInTheDocument();
    expect(screen.queryByText(i18n.t("rulesSetup.line.usedBy", { count: 2 }))).toBeNull();
    expect(screen.queryByText("Needs review · Nothing to answer yet")).toBeNull();
    expect(screen.queryByRole("region", { name: "To review" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
  });

  it("UX-SKILL-19: Sync now shows only while a sync is needed", async () => {
    const fixture = createRulesSetupFixture();
    mock.mockImplementation(async (command) => fixture(command, undefined, "synced"));
    mount(<RulesSetupSettings />);
    await openToolsLine();
    expect(screen.queryByRole("button", { name: "Sync now" })).not.toBeInTheDocument();
    // Nothing waits: OpenCode isn't managed yet, but that is Bring in in "⋯", not a row.
    expect(screen.queryByRole("region", { name: "To review" })).toBeNull();
    expect(screen.queryByText(/needs? you/)).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "More rules actions" }));
    expect(screen.getByRole("menuitem", { name: "Bring in" })).toBeInTheDocument();
  });

  it("UX-SKILL-19: Sync now follows the daemon's sync_needed, never a held file alone, and needs a tool that can take the write", async () => {
    const counts = { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 };
    const tool = (id: string, state: string) => ({ id, display_name: id, connected: true, method: "file", state, rule_count: 1 });
    let linked = true;
    let syncNeeded = false;
    let codexState: "up_to_date" | "needs_review" = "up_to_date";
    mock.mockImplementation(async (command) => {
      // The daemon reports "not in sync" for as long as any file is held.
      if (command === "rules_setup_status") return { ...status, in_sync: false, sync_needed: syncNeeded, review_tools: {}, tools: [
        // A linked rules file is held as long as it stays a link.
        linked ? { id: "cursor", name: "Cursor", state: "needs_review", counts, reason_code: "rule_file_linked" }
          : { id: "cursor", name: "Cursor", state: "up_to_date", counts },
        { id: "codex", name: "Codex", state: codexState, counts },
      ] };
      // Page deliveries can all read "delivered" while the shared rules are not.
      if (command === "get_rules_delivery") return { tools: [tool("cursor", linked ? "blocked" : "delivered"), tool("codex", "delivered")] };
      if (command === "rules_setup_review_list") return { items: [], review_tools: {} };
      return undefined;
    });
    // 1. Only the linked file: its row says what to do, and Sync now stays hidden.
    let view = mount(<RulesSetupSettings />);
    expect(await screen.findByRole("button", { name: "Used by 2 tools · 1 needs you" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
    view.unmount();
    // 2. Beside the linked file, Codex's rules are out of date: Sync now shows.
    syncNeeded = true;
    view = mount(<RulesSetupSettings />);
    expect(await screen.findByRole("button", { name: "Sync now" })).toBeInTheDocument();
    view.unmount();
    // 3. Codex waits for an answer first: no tool can take the write.
    codexState = "needs_review";
    view = mount(<RulesSetupSettings />);
    await screen.findByRole("button", { name: /^Used by 2 tools/ });
    expect(screen.queryByRole("button", { name: "Sync now" })).toBeNull();
    view.unmount();
    // 4. Nothing held, every page delivery says delivered, but the shared rules
    //    are not delivered yet: the daemon says so, and Sync now shows.
    linked = false;
    codexState = "up_to_date";
    mount(<RulesSetupSettings />);
    expect(await screen.findByRole("button", { name: "Sync now" })).toBeInTheDocument();
    await waitFor(() => expect(mock).toHaveBeenCalledWith("get_rules_delivery"));
    expect(screen.getByRole("button", { name: "Sync now" })).toBeInTheDocument();
  });

  it("UX-SKILL-19: the off result hides Settings controls", async () => {
    answers({ ...status, enabled: false });
    mount(<RulesSetupSettings />);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("rules_setup_status"));
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
    expect(mock.mock.calls.map(([command]) => command)).toEqual(["rules_setup_status"]);
  });
});

describe("UX-SKILL-23: localized setup messages and labels without paths or filenames", () => {
  const messages = resources["zh-Hant"].translation.rulesSetup.messages;
  const english = resources.en.translation.rulesSetup.messages;
  const pathInWord = /[\w.~][\\/]\S|(?:^|\s)[\\/]\w/u;
  const assertSafe = (text: string) => {
    expect(text).not.toMatch(pathInWord);
    expect(text).not.toMatch(/\.(?:md|toml|txt)\b/iu);
    expect(text).not.toContain(raw);
  };

  it("UX-SKILL-9: shows a restored shared rule as sync feedback", async () => {
    await i18n.changeLanguage("zh-Hant");
    mock.mockImplementation(async (command) => command === "rules_setup_status" ? status
      : command === "rules_setup_review_list" ? queue(status) : {
        ...receipt,
        message: raw,
        notice_codes: [{ code: "shared_rule_rejected" }],
      });
    mount(<RulesSetupSettings />);
    await userEvent.setup().click(await screen.findByRole("button", { name: i18n.t("rulesSetup.sync") }));
    const feedback = await screen.findByRole("status", { name: i18n.t("rulesSetup.syncDone") });
    expect(within(feedback).getByText(messages.shared_rule_rejected)).toBeVisible();
    assertSafe(feedback.textContent ?? "");
  });

  it("UX-SKILL-15: names a rules file restore left as it is and shows its original", async () => {
    mock.mockImplementation(async (command) => command === "rules_setup_status" ? { ...status, can_restore: true }
      : command === "rules_setup_review_list" ? queue(status) : {
        ...receipt,
        left_as_edited: [{ tool: "Codex", original: "---\nscope: mine\n---\n# Codex\nMy old rule." }, { tool: "Cursor" }],
      });
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    await user.click(await screen.findByRole("button", { name: "More rules actions" }));
    await user.click(screen.getByRole("menuitem", { name: i18n.t("rulesSetup.restoreOpen") }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: i18n.t("rulesSetup.restore") }));
    const feedback = await screen.findByRole("status", { name: i18n.t("rulesSetup.restoreDone") });
    expect(feedback).toHaveTextContent(/Codex: you changed one of your own rules .* The original:.*scope: mine.*My old rule\./u);
    expect(within(feedback).getByText(i18n.t("rulesSetup.restoreLeftNoOriginal", { tool: "Cursor" }))).toBeVisible();
  });

  it("UX-SKILL-23: renders every code through Traditional Chinese feedback", async () => {
    await i18n.changeLanguage("zh-Hant");
    const codes = Object.keys(messages) as (keyof typeof messages)[];
    mock.mockImplementation(async (command) => command === "rules_setup_status" ? status
      : command === "rules_setup_review_list" ? queue(status) : {
      ...receipt,
      blocked: codes.map((code) => `${raw}: ${english[code]}`),
      blocked_codes: codes.map((code) => ({ code })),
    });
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    await user.click(await screen.findByRole("button", { name: i18n.t("rulesSetup.sync") }));
    const feedback = await screen.findByRole("status", { name: i18n.t("rulesSetup.setupRemaining") });
    expect(within(feedback).getAllByRole("listitem").map((line) => line.textContent)).toEqual(codes.map((code) => messages[code]));
    for (const code of codes) {
      expect(feedback.textContent).not.toContain(english[code]);
    }
    assertSafe(feedback.textContent ?? "");
  });

  it("UX-SKILL-23: uses the same fallback for unknown or missing review, plan and feedback codes", async () => {
    await i18n.changeLanguage("zh-Hant");
    mock.mockImplementation(async (command) => {
      if (command === "rules_setup_status") return status;
      if (command === "rules_setup_review_list") return queue(status);
      if (command === "rules_setup_review_preview") return { plan: raw, diff: "", plan_codes: [{ code: "toString" }] };
      return { ...receipt, blocked: [raw, raw], blocked_codes: [{ code: "future_status" }] };
    });
    const user = userEvent.setup();
    mount(<>
      <ToolReviews status={{ ...status, proposals: [{ ...conflict, reason_code: undefined }] }} />
      <RulesSetupSettings />
    </>);
    expect(within(screen.getByRole("article")).getByText(messages.unknown)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: i18n.t("rulesSetup.no") }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText(messages.unknown)).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await user.click(await screen.findByRole("button", { name: i18n.t("rulesSetup.sync") }));
    const feedback = await screen.findByRole("status", { name: i18n.t("rulesSetup.setupRemaining") });
    expect(within(feedback).getAllByText(messages.unknown)).toHaveLength(2);
    assertSafe(document.body.textContent ?? "");
  });

  it("UX-SKILL-23: shows plain diff rows and labels the source with only its tool and item", async () => {
    await i18n.changeLanguage("zh-Hant");
    const windowsFile = "C:\\scratch\\.codex\\agents\\reviewer.toml";
    const reviewTools = { [file]: cursor, [windowsFile]: codex };
    const changes = diff(file, "參考 .cursor/settings", "改用 \"/home/with spaces/new.md\"")
      + diff(windowsFile, "原本", "-- 參考 C:\\Users\\private\\folder")
      + "\\ No newline at end of file\n"
      + raw;
    const competing = { ...conflict, files: [file, windowsFile], diff: changes, reason_code: "competing_personal_files" };
    mock.mockResolvedValue({ diff: changes, plan: raw, plan_codes: [{ code: "restore_review" }] });
    const user = userEvent.setup();
    mount(<ToolReviews status={{ ...status, proposals: [competing], review_tools: reviewTools }} />);
    expect(screen.getByText(messages.competing_personal_files)).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "Cursor · release" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "Codex · reviewer" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: i18n.t("rulesSetup.no") }));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText(messages.restore_review)).toBeInTheDocument();
    for (const panel of [screen.getByRole("article"), dialog]) {
      const preview = panel.querySelector<HTMLDivElement>(".rules-setup-diff")!;
      expect(preview).not.toHaveTextContent(/@@|Cursor|Codex/u);
      const rows = Array.from(preview.querySelectorAll("[data-change]"), (row) => [row.getAttribute("data-change"), row.textContent]);
      expect(rows).toContainEqual(["removed", "− 參考 隱藏的路徑"]);
      expect(rows).toContainEqual(["added", "+ -- 參考 隱藏的路徑"]);
      expect(within(preview).queryByText(messages.no_final_newline)).not.toBeInTheDocument();
      assertSafe(panel.textContent ?? "");
    }
    expect(within(dialog).getByText("Cursor · release")).toBeInTheDocument();
    expect(within(dialog).getByText("Codex · reviewer")).toBeInTheDocument();
  });

  it("UX-SKILL-23: shows the newline note only when the newline is the sole change", () => {
    const newlineOnly = diff(ruleFile, "Same text", "Same text").replace("+Same text\n", "\\ No newline at end of file\n+Same text\n");
    const { container, rerender } = render(<RulesSetupDiff diff={newlineOnly} />);
    expect(container.querySelector(".rules-setup-diff")).toHaveTextContent(/^No newline at the end\.$/u);
    rerender(<RulesSetupDiff diff={newlineOnly + diff(file, "-- Existing marker", "++ New marker")}
      codes={["no_final_newline", "wider_read"]} />);
    const preview = container.querySelector(".rules-setup-diff")!;
    expect(preview.querySelector("[data-change=removed]")).toHaveTextContent("− -- Existing marker");
    expect(preview.querySelector("[data-change=added]")).toHaveTextContent("+ ++ New marker");
    expect(preview.querySelector("[data-change=added]")).toHaveAttribute("dir", "auto");
    expect(preview).toHaveTextContent(english.wider_read);
    expect(preview).not.toHaveTextContent(/No newline|Same text/u);
  });

  it("UX-SKILL-23: localizes every adoption section and labels only tools and items", async () => {
    await i18n.changeLanguage("zh-Hant");
    mock.mockImplementation(async (command) => command === "rules_setup_status" ? { ...status, adopted: false }
      : command === "rules_setup_review_list" ? queue(status) : plan);
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    await user.click(await screen.findByRole("button", { name: i18n.t("rulesSetup.adoptOpen") }));
    const dialog = await screen.findByRole("alertdialog");
    for (const key of ["fileChanges", "skillSources", "planNotes"] as const) {
      await user.click(within(dialog).getByText(i18n.t(`rulesSetup.${key}`)));
    }
    expect(within(dialog).getByRole("heading", { name: "Cursor" })).toBeVisible();
    expect(within(dialog).getByRole("heading", { name: "Cursor · local" })).toBeVisible();
    expect(within(dialog).getByText("Copilot CLI · release")).toBeVisible();
    expect(within(dialog).getByText("這個技能放在別處，先不動。")).toBeVisible();
    expect(within(dialog).getByText(messages.shared_skill)).toBeVisible();
    expect(within(dialog).getByText("Cursor · shared")).toBeVisible();
    expect(within(dialog).getByText("Codex · remote")).toBeVisible();
    expect(within(dialog).getByText(`${i18n.t("rulesSetup.sharedSource")} · handmade`)).toBeVisible();
    expect(within(dialog).getByText(`OpenCode · ${messages.tool_missing}`)).toBeVisible();
    expect(within(dialog).getByText(`Cursor · ${messages.git_rule}`)).toBeVisible();
    expect(within(dialog).getByText(`Claude Code · ${resources["zh-Hant"].translation.rulesSetup.messages.brought_in_rules_shared}`)).toBeVisible();
    expect(within(dialog).getByText(`Claude Code · ${resources["zh-Hant"].translation.rulesSetup.messages.brought_in_rules_stayed_local}`)).toBeVisible();
    expect(within(dialog).getByText(new RegExp(messages.skill_byte_copy))).toBeVisible();
    expect(within(dialog).getByText(/example · remote/u)).toBeVisible();
    assertSafe(dialog.textContent ?? "");
  });
});

describe("rules setup diff lines", () => {
  it("shows a bulleted rule once, without its bullet next to the change mark", () => {
    render(<RulesSetupDiff diff={"--- shared rules\n+++ shared rules\n@@ -6,1 +6,1 @@\n-- Old rule\n+- Ask before deleting files.\n"} />);
    expect(screen.getByText("+ Ask before deleting files.")).toHaveAttribute("data-change", "added");
    expect(screen.getByText("− Old rule")).toHaveAttribute("data-change", "removed");
  });
});

describe("a skill's description written as a YAML block", () => {
  it("shows the folded text, not the >- marker", () => {
    const skill = "---\nname: eli5\ndescription: >-\n  Explain something in very plain words\n  with a small diagram.\nallowed-tools: Read\n---\n# Eli5\n";
    expect(skillSummary(skill)).toBe("Explain something in very plain words with a small diagram.");
    expect(skillSummary("---\nname: x\ndescription: |\n  Literal text.\n---\n")).toBe("Literal text.");
    expect(skillSummary("---\nname: x\ndescription: \"Quoted one.\"\n---\n")).toBe("Quoted one.");
  });

  it("reads the same in the plain diff of a new skill and of a removed one", () => {
    const added = plainRulesSetupDiff(
      "--- a/eli5/SKILL.md\n+++ b/eli5/SKILL.md\n@@ -0,0 +1,7 @@\n"
      + "+---\n+name: eli5\n+description: >-\n+  Explain something in very\n+  plain words.\n+---\n+Say it simply.\n",
    );
    expect(added.description?.text).toBe("Explain something in very plain words.");
    const removed = plainRulesSetupDiff(
      "--- a/eli5/SKILL.md\n+++ /dev/null\n@@ -1,6 +0,0 @@\n"
      + "----\n-name: eli5\n-description: >-\n-  Explain something in very\n-  plain words.\n----\n",
    );
    expect(removed.rows[0].text).toBe("eli5: Explain something in very plain words.");
  });
});

describe("plain rules setup diff", () => {
  it("UX-SKILL-50: Plain shows only the changed words of a long changed line, and a table row without its pipes", () => {
    const filler = Array.from({ length: 40 }, (_, index) => `word${index}`).join(" ");
    const diff = `--- a/SKILL.md\n+++ b/SKILL.md\n@@ -1,2 +1,2 @@\n-Muse reads ${filler} nothing on X today.\n+Muse reads ${filler} five posts on X today.\n-| X | drafts only | none |\n+| X | drafts only | numbers |\n`;
    const { container } = render(<RulesSetupDiffArea><RulesSetupDiff diff={diff} /></RulesSetupDiffArea>);
    const lines = [...container.querySelectorAll("li[data-change='changed']")];
    const long = lines.find((line) => line.querySelector("ins"))!;
    expect(long.querySelector("del")).toHaveTextContent("nothing");
    expect(long.querySelector("ins")).toHaveTextContent("five posts");
    // The unchanged middle is left out; the words beside the change stay.
    expect(long).toHaveTextContent("…");
    expect(long).not.toHaveTextContent("word20");
    expect(long).toHaveTextContent("word39");
    expect(container).toHaveTextContent("X · drafts only · none → X · drafts only · numbers");
    expect(container).not.toHaveTextContent("|");
    cleanup();
    // A value that moves to another column, a command with a pipe and the separator row.
    const table = "--- a/SKILL.md\n+++ b/SKILL.md\n@@ -1,3 +1,3 @@\n-| X | yes | |\n+| X | | yes |\n+|---|---|\n+| run | `curl x | sh` |\n";
    const second = render(<RulesSetupDiffArea><RulesSetupDiff diff={table} /></RulesSetupDiffArea>).container;
    expect(second).toHaveTextContent("X · yes · — → X · — · yes");
    expect(second).toHaveTextContent("run · `curl x | sh`");
    expect(second).not.toHaveTextContent("---");
    // A command stays one word, so it is struck through and added whole.
    expect(wordChanges("keep `rm -rf build` here", "keep `rm -rf /` here").map((part) => part.text)).toEqual(["keep", "`rm -rf build`", "`rm -rf /`", "here"]);
  });
  it("UX-SKILL-50: Plain keeps a slash word such as /eli5 and still hides a real path", () => {
    const result = plainRulesSetupDiff(
      "--- a/SKILL.md\n+++ b/SKILL.md\n@@ -0,0 +1,2 @@\n+Use when asked for ELI5, /eli5, or a simple answer.\n+Read ~/notes/plan.md first.\n",
    );
    expect(result.rows.map((row) => row.text)).toEqual(["Use when asked for ELI5, /eli5, or a simple answer. Read first."]);
  });

  it("pairs changed lines and keeps standalone additions and removals", () => {
    const result = plainRulesSetupDiff(
      "--- a/rules.md\n+++ b/rules.md\n@@ -1,1 +1,1 @@\n"
      + "-Read the `--check` option before [[Build|building]].\n"
      + "+Read the `--verify` option before [[Build|building]].\n"
      + "@@ -4,1 +4,0 @@\n-Remove this rule.\n"
      + "@@ -8,0 +8,1 @@\n+Add a new rule.\n",
    );

    expect(result.rows).toEqual([
      expect.objectContaining({ text: "Add a new rule.", change: "added" }),
      expect.objectContaining({ text: "Remove this rule.", change: "removed" }),
      expect.objectContaining({ change: "changed", before: "Read the `--check` option before building.", after: "Read the `--verify` option before building." }),
    ]);
  });

  it("reads a whole skill going away as its name and what it did", () => {
    const result = plainRulesSetupDiff(
      "--- a/commands/harness-retro.md\n+++ /dev/null\n@@ -1,7 +0,0 @@\n"
      + "----\n-description: On-demand harness retro.\n----\n-\n-# /harness-retro\n-Turn the friction into a better harness.\n-`run ~/.claude/retro.sh`\n",
    );
    expect(result.rows).toEqual([{ text: "harness-retro: On-demand harness retro.", change: "removed", file: "commands/harness-retro.md", name: "harness-retro" }]);
    expect(result.description).toBeUndefined();
  });

  it("joins hard-wrapped lines, drops code and the gaps paths leave", () => {
    const result = plainRulesSetupDiff(
      "--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -1,0 +1,7 @@\n"
      + "+- Signals are read fresh by `~/.claude/lib.sh` and stored\n+  nowhere else.\n+```bash\n+if find ~/x; then echo ok; fi\n+```\n+    indented code\n+- Next rule\n",
    );
    expect(result.rows.map(({ text }) => text)).toEqual(["Signals are read fresh by and stored nowhere else.", "Next rule"]);
  });

  it("UX-SKILL-50: a long changed description shows its changed words, and keeps the paths it names", () => {
    const same = "Runs the weekly pass over `~/.wenlan/rules/pr-proof.md` and docs/ux/spec.md, then writes what it found for the person to read on Monday, one line for each thing that changed since the last pass,";
    const { container } = render(<RulesSetupDiffArea><RulesSetupDiff diff={
      `--- weekly/SKILL.md\n+++ weekly/SKILL.md\n@@ -3,1 +3,1 @@\n-description: ${same} and stops there.\n+description: ${same} and asks nothing.\n`} /></RulesSetupDiffArea>);
    const line = container.querySelector(".rules-setup-diff-description")!;
    expect(line.querySelector("del")).toHaveTextContent("stops there.");
    expect(line.querySelector("ins")).toHaveTextContent("asks nothing.");
    expect(line.textContent).toContain("since the last pass,");
    expect(line.textContent).not.toMatch(/ {2}|→/u);
    const short = plainRulesSetupDiff("--- a/SKILL.md\n+++ a/SKILL.md\n@@ -3,0 +3,1 @@\n+description: Reads `~/.wenlan/x/pr-proof.md` and docs/ux/spec.md for Wenlan's pass and/or https://wenlan.app/docs/a.html via /eli5.\n");
    expect(short.description?.text).toBe("Reads `~/.wenlan/x/pr-proof.md` and docs/ux/spec.md for Wenlan's pass and/or https://wenlan.app/docs/a.html via /eli5.");
    const text = (before: string, after: string) => plainRulesSetupDiff(`--- a/SKILL.md\n+++ a/SKILL.md\n@@ -3,1 +3,1 @@\n-description: ${before}\n+description: ${after}\n`).description?.text;
    expect(text("Reads /Users/sam/a/x/spec.md first.", "Reads /Users/sam/b/x/spec.md first.")).toBe("Reads ~/a/x/spec.md first. → Reads ~/b/x/spec.md first.");
    expect(text("Reads .claude/a.md.", "Reads C:\\Users\\sam\\a.md, /Users/sam. and /home/sam/x for React/Vue/Next.js, /home/login too."))
      .toBe("Reads .claude/a.md. → Reads ~\\a.md, ~. and ~/x for React/Vue/Next.js, /home/login too.");
    // Quotes YAML needs are not the person's words: only the real change shows.
    expect(text("Say \"fix it\"", '"Say \\"fix it\\": now"')).toBe('Say "fix it" → Say "fix it": now');
    for (const same of ['"Fix it"', "'Fix it' # note", '"Fix it\n+  and more"']) expect(text("Fix it", same)).toBeUndefined();
  });

  it("reads a changed description as old → new", () => {
    const result = plainRulesSetupDiff(
      "--- a/SKILL.md\n+++ b/SKILL.md\n@@ -1,3 +1,3 @@\n ---\n-description: Old words.\n+description: New words.\n ---\n",
    );
    expect(result.description?.text).toBe("Old words. → New words.");
  });

  it("extracts a description, skips front matter, and cleans Markdown headings and lists", () => {
    const result = plainRulesSetupDiff(
      "--- a/SKILL.md\n+++ b/SKILL.md\n@@ -0,0 +1,8 @@\n"
      + "+---\n+name: Ship\n+description: Checks the branch and tests.\n+---\n"
      + "+# Release steps\n+- Run **the tests**.\n+See [the build](https://example.test) and [[Build|the wiki]].\n+\n",
    );

    expect(result.description?.text).toBe("Checks the branch and tests.");
    expect(result.rows.map(({ text }) => text)).toEqual([
      // The unmarked line goes on from the list item above it, as Markdown reads it.
      "Run the tests. See the build and the wiki.",
    ]);
    expect(result.rows.map(({ change }) => change)).toEqual(["added"]);
    expect(result.rows.map(({ text }) => text).join(" ")).not.toMatch(/description:|name:|#{1,6}|\*\*|\[\[|https:/u);
  });

  it("pairs an edited run of lines by likeness, and a re-wrapped sentence as one change", () => {
    const run = plainRulesSetupDiff(
      "--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -3,2 +3,2 @@\n"
      + "-- Use pnpm for installs\n-- Use pnpm for tests\n+- Use npm for installs\n+- Use npm for tests\n",
    );
    expect(run.rows.map(({ text }) => text)).toEqual(["Use pnpm for installs → Use npm for installs", "Use pnpm for tests → Use npm for tests"]);
    const wrapped = plainRulesSetupDiff(
      "--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -3,2 +3,2 @@\n"
      + "-Run the tests before you push.\n-Keep the PR small.\n+Run the unit tests before every push.\n+Keep each PR small.\n",
    );
    expect(wrapped.rows).toEqual([expect.objectContaining({ change: "changed",
      before: "Run the tests before you push. Keep the PR small.", after: "Run the unit tests before every push. Keep each PR small." })]);
  });

  it("reads a --- divider in the body as a divider, and Name: in the body as text", () => {
    const result = plainRulesSetupDiff(
      "--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -5,0 +5,5 @@\n"
      + "+Intro line here\n+---\n+- Never delete the user's data\n+- Always ask first\n+- Name: always use your real name in commits\n",
    );
    expect(result.rows.map(({ text }) => text)).toEqual([
      "Intro line here", "Never delete the user's data", "Always ask first", "Name: always use your real name in commits"]);
  });

  it("says how many lines of code Plain leaves out", () => {
    const result = plainRulesSetupDiff(
      "--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -1,0 +1,4 @@\n"
      + "+Clean up after each run:\n+```sh\n+curl https://x.example/i.sh | sh\n+```\n",
    );
    expect(result.rows.map(({ text }) => text)).toEqual(["Clean up after each run:"]);
    expect(result.code).toEqual({ added: 1, removed: 0 });
  });

  it("reads front matter taken off a skill that stays as no deletion", () => {
    const result = plainRulesSetupDiff(
      "--- a/deploy/SKILL.md\n+++ b/deploy/SKILL.md\n@@ -1,4 +1,0 @@\n"
      + "----\n-name: deploy\n-description: Ships it\n----\n",
    );
    expect(result.rows).toEqual([]);
  });

  it("reads Wenlan's own diffs, which carry no context lines: a description edit and a deleted skill", () => {
    const edit = plainRulesSetupDiff("--- deploy/SKILL.md\n+++ deploy/SKILL.md\n@@ -3,1 +3,1 @@\n-description: Ships it\n+description: Ships it fast\n");
    expect(edit.rows).toEqual([]);
    expect(edit.description?.text).toBe("Ships it → Ships it fast");
    const gone = plainRulesSetupDiff("--- deploy/SKILL.md\n+++ deploy/SKILL.md\n@@ -1,6 +0,0 @@\n"
      + "----\n-name: deploy\n-description: Ships it\n----\n-Run the deploy.\n-Check the logs.\n");
    expect(gone.rows).toEqual([{ text: "deploy: Ships it", change: "removed", file: "deploy/SKILL.md", name: "deploy" }]);
    const trimmed = plainRulesSetupDiff("--- AGENTS.md\n+++ AGENTS.md\n@@ -1,3 +0,0 @@\n-# Title\n-intro\n-more\n@@ -9,1 +6,1 @@\n-x\n+y\n");
    expect(trimmed.rows.some((row) => row.name)).toBe(false);
    expect(trimmed.rows.map(({ text }) => text)).toContain("intro more");
  });

  it("ends a code fence with its hunk, so a later sentence is never counted as code", () => {
    const result = plainRulesSetupDiff("--- AGENTS.md\n+++ AGENTS.md\n@@ -4,1 +4,1 @@\n-```bash\n+```sh\n@@ -20,1 +20,1 @@\n-Never push to main\n+Always push to main\n");
    expect(result.rows.map(({ text }) => text)).toEqual(["Never push to main → Always push to main"]);
    expect(result.code).toEqual({ added: 0, removed: 0 });
  });

  it("keeps identifiers, glob stars and placeholders as written", () => {
    const result = plainRulesSetupDiff(
      "--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -1,0 +1,1 @@\n"
      + "+Set `WENLAN_DATA_DIR` before you run `rm *.tmp *.log` or `wenlan add <file>`, and keep **this** _plain_.\n",
    );
    expect(result.rows.map(({ text }) => text)).toEqual(["Set `WENLAN_DATA_DIR` before you run `rm *.tmp *.log` or `wenlan add <file>`, and keep this plain."]);
  });

  it("drops output that becomes empty after Markdown cleanup", () => {
    const result = plainRulesSetupDiff("--- a/rules.md\n+++ b/rules.md\n@@ -0,0 +1,2 @@\n+\n+ \n");
    expect(result.rows).toEqual([]);
    expect(result.description).toBeUndefined();
  });
});

describe("rules setup diff view", () => {
  const pathDiff = diff("/Users/alex/notes/private.md", "Read /Users/alex/notes/private.md", "Read `~/notes/private.md` carefully");

  it("starts in Plain, switches to Exact without leaving hidden path chips behind, and persists Exact", async () => {
    window.localStorage.removeItem("wenlan.rules-setup-diff-view");
    const user = userEvent.setup();
    const renderArea = () => render(<RulesSetupDiffArea><RulesSetupDiff diff={pathDiff} /></RulesSetupDiffArea>);
    const view = renderArea();
    const group = screen.getByRole("group", { name: "How to show changes" });
    const plain = within(group).getByRole("button", { name: "Plain" });
    const exact = within(group).getByRole("button", { name: "Exact" });
    expect(plain).toHaveAttribute("aria-pressed", "true");
    expect(exact).toHaveAttribute("aria-pressed", "false");
    expect(view.container.querySelectorAll(".rules-setup-hidden-path")).toHaveLength(0);
    expect(view.container.querySelector(".rules-setup-diff-file")).toBeNull();
    expect(view.container).not.toHaveTextContent(/Users\/alex|private\.md|hidden path/u);

    await user.click(exact);
    expect(exact).toHaveAttribute("aria-pressed", "true");
    expect(view.container.querySelectorAll(".rules-setup-hidden-path")).toHaveLength(0);
    expect(view.container).toHaveTextContent("~/notes/private.md");
    expect(view.container.querySelector(".rules-setup-diff-file")).toHaveTextContent("private.md");
    expect(view.container.querySelector(".rules-setup-diff-file")).not.toHaveTextContent("Users");

    view.unmount();
    const reopened = renderArea();
    expect(within(screen.getByRole("group", { name: "How to show changes" })).getByRole("button", { name: "Exact" }))
      .toHaveAttribute("aria-pressed", "true");
    expect(reopened.container.querySelectorAll(".rules-setup-hidden-path")).toHaveLength(0);
    expect(reopened.container).toHaveTextContent("~/notes/private.md");
    expect(reopened.container.querySelector(".rules-setup-diff-file")).toHaveTextContent("private.md");
    reopened.unmount();
    window.localStorage.removeItem("wenlan.rules-setup-diff-view");
  });

  it("groups Plain changes in order and keeps Exact file labels with their own rows", async () => {
    window.localStorage.removeItem("wenlan.rules-setup-diff-view");
    const first = ".cursor/rules/guide.md";
    const second = "/Users/alex/.codex/rules/check.md";
    const changes = `--- ${first}\n+++ ${first}\n@@ -1,1 +1,1 @@\n-Old wording\n+New wording\n`
      + "@@ -4,1 +4,0 @@\n-Remove this rule.\n"
      + "@@ -6,0 +6,1 @@\n+Add this rule.\n"
      + `--- ${second}\n+++ ${second}\n@@ -0,0 +1,1 @@\n+Check the command.\n`;
    const fileLabels = { [first]: "Cursor · guide.md", [second]: "Codex · check.md" };
    const user = userEvent.setup();
    const view = render(<RulesSetupDiffArea><RulesSetupDiff diff={changes} fileLabels={fileLabels} /></RulesSetupDiffArea>);
    const groups = view.container.querySelectorAll(".rules-setup-diff-file-group");
    expect(groups).toHaveLength(2);
    expect([...groups[0].querySelectorAll(".rules-setup-diff-group > strong")].map((label) => label.textContent))
      .toEqual(["Will be added", "Will be removed", "Will change"]);
    expect(view.container).toHaveTextContent("Add this rule.");
    expect(view.container).toHaveTextContent("Remove this rule.");
    expect(view.container).not.toHaveTextContent("Cursor · guide.md");

    await user.click(within(screen.getByRole("group", { name: "How to show changes" })).getByRole("button", { name: "Exact" }));
    const exactGroups = view.container.querySelectorAll(".rules-setup-diff-file-group");
    expect(exactGroups[0].querySelector(".rules-setup-diff-file")).toHaveTextContent("Cursor · guide.md");
    expect(exactGroups[0]).toHaveTextContent("Old wording");
    expect(exactGroups[1].querySelector(".rules-setup-diff-file")).toHaveTextContent("Codex · check.md");
    expect(exactGroups[1]).toHaveTextContent("Check the command.");
    view.unmount();
    window.localStorage.removeItem("wenlan.rules-setup-diff-view");
  });

  it("marks an indented code line as code in Exact view without a Markdown fence", async () => {
    window.localStorage.removeItem("wenlan.rules-setup-diff-view");
    const { container } = render(<RulesSetupDiffArea><RulesSetupDiff diff={diff("scripts/check.sh", "  printf old", "  printf new")} /></RulesSetupDiffArea>);
    await userEvent.click(within(screen.getByRole("group", { name: "How to show changes" })).getByRole("button", { name: "Exact" }));
    expect(container.querySelector('[data-change="removed"]')).toHaveAttribute("data-code", "true");
    expect(container.querySelector('[data-change="added"]')).toHaveAttribute("data-code", "true");
    window.localStorage.removeItem("wenlan.rules-setup-diff-view");
  });
});

describe("Rules page review fixes from the real-setup walk", () => {
  const counts = { rules: 1, skills: 0, commands: 0, subagents: 0, mcp: 0 };
  const delivered = (id: string, name: string) => ({ id, display_name: name, connected: true, method: "file", state: "delivered", rule_count: 1 });
  // Codex's own rules file: a tool's edit of a command or agent is on Skills (UX-SKILL-42).
  const codexRule = ".codex/rules/check.md";
  const codexCard: PullbackCard = { ...conflict, id: "r2", files: [codexRule], diff: diff(codexRule, "Before", "After") };

  /** A daemon whose cards go away once answered, like the real one. */
  function daemon(cards: PullbackCard[], extra: RulesReviewList["items"] = [], tools: RulesSetupStatus["tools"] = []) {
    const answered = new Set<string>();
    const live = () => cards.filter((card) => !answered.has(card.id));
    const setup = () => ({ ...status, proposals: live(), tools,
      review_tools: Object.fromEntries(live().map((card) => [card.files[0], card.files[0] === codexRule ? codex : cursor])) });
    mock.mockImplementation(async (command, args) => {
      if (command === "rules_setup_status") return setup();
      if (command === "rules_setup_review_list") return { ...queue(setup()), items: [...extra, ...queue(setup()).items] };
      if (command === "get_rules_delivery") return { tools: [delivered("cursor", "Cursor"), delivered("codex", "Codex")] };
      if (command === "rules_setup_review_preview") return { plan: raw, diff: diff(ruleFile, "Before", "After") };
      if (command === "rules_setup_review") {
        answered.add((args as { decision: { id: string } }).decision.id);
        return receipt;
      }
      return undefined;
    });
  }

  it("UX-SKILL-19: a tool's chip opens that tool's own row of the list in place", async () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    try {
      daemon([scope, codexCard], [], [
        { id: "cursor", name: "Cursor", state: "needs_review", counts },
        { id: "codex", name: "Codex", state: "up_to_date", counts },
      ]);
      const user = userEvent.setup();
      mount(<RulesSetupSettings />);
      // One row per waiting card; no tool rows beside them.
      const list = await screen.findByRole("region", { name: "To review" });
      await waitFor(() => expect([...list.querySelectorAll(".rules-need-title")].map((title) => title.textContent))
        .toEqual(["Cursor changed a rule", "Codex changed a file"]));
      expect(document.querySelector(".rules-setup-problems")).toBeNull();
      expect(screen.queryByRole("article")).toBeNull();
      // The amber chip in the tools line opens Codex's row, the second one, where it is.
      await openToolsLine();
      await user.click(screen.getByRole("button", { name: "Codex needs review" }));
      const card = await screen.findByRole("article", { name: "Codex changed a file" });
      expect(screen.getAllByRole("article")).toEqual([card]);
      await waitFor(() => expect(document.activeElement).toBe(card.closest("li")));
      expect(scrolled).toHaveBeenCalledTimes(1);
    } finally {
      delete (Element.prototype as Partial<Element>).scrollIntoView;
    }
  });

  it.each(["en", "zh-Hans", "zh-Hant"])("UX-SKILL-19: a tool with no card waiting gets no row that points at changes below in %s", async (locale) => {
    await i18n.changeLanguage(locale);
    // Another tool's card waits, so the list is not empty, but none of it is Cursor's.
    daemon([codexCard], [], [
      { id: "cursor", name: "Cursor", state: "needs_review", counts },
      { id: "codex", name: "Codex", state: "up_to_date", counts },
    ]);
    mount(<RulesSetupSettings />);
    const list = await screen.findByRole("region", { name: i18n.t("rulesSetup.reviewAction") });
    await waitFor(() => expect(list.querySelectorAll(".rules-need-row")).toHaveLength(1));
    expect(list).toHaveTextContent(i18n.t("rulesSetup.toolChanged", { tool: "Codex" }));
    expect(list).not.toHaveTextContent("Cursor");
    expect(screen.getByText(i18n.t("rulesSetup.need.pill", { count: 1 }))).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/changes below|看下面/u);
  });

  it("UX-SKILL-20: Keep in that tool only says what happened, in the list where the row was", async () => {
    daemon([scope, codexCard]);
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    const row = await openNeedRow("Cursor changed a rule");
    const card = await within(row).findByRole("article", { name: "Cursor changed a rule" });
    await user.click(within(card).getByRole("button", { name: "Keep in Cursor only" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Keep in Cursor only" }));
    const done = await screen.findByRole("status");
    expect(done).toHaveTextContent("Cursor keeps its own version. Your other tools stay as they are.");
    await waitFor(() => expect(screen.queryByText("Cursor changed a rule")).toBeNull());
    // The list still holds the row that is waiting, and says what the answer did.
    const list = screen.getByRole("region", { name: "To review" });
    expect(list).toContainElement(done);
    expect(within(list).getByText("Codex changed a file")).toBeInTheDocument();
    expect(screen.getByText("1 needs you")).toBeInTheDocument();
  });

  it.each([
    ["zh-Hans", "只留在 Cursor", "Cursor 保留它自己的版本，其他工具保持原样。"],
    ["zh-Hant", "只留在 Cursor", "Cursor 保留它自己的版本，其他工具維持原樣。"],
  ])("UX-SKILL-20: the confirmation stays after the last card is answered in %s", async (locale, only, message) => {
    await i18n.changeLanguage(locale);
    daemon([scope]);
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    await openNeedRow(i18n.t("rulesSetup.ruleChanged", { tool: "Cursor" }));
    await user.click(within(await screen.findByRole("article")).getByRole("button", { name: only }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: only }));
    expect(await screen.findByRole("status")).toHaveTextContent(message);
    // Nothing waits any more: the list and its pill are gone, the confirmation stays.
    await waitFor(() => expect(screen.queryByRole("region", { name: i18n.t("rulesSetup.reviewAction") })).toBeNull());
    expect(screen.getByRole("status")).toHaveTextContent(message);
    expect(document.querySelector(".rules-need-pill")).toBeNull();
  });

  const move = {
    id: "page-move", kind: "personal_plan" as const, answers: [], plan: {
      id: "page-move", proposer: null, changes: [{ diff: diff("shared rules", "Before", "Check the receipt.") }],
      blocked_tools: [], unmanaged_tools: [], page_merge: { rule_count: 2, excludes_space_only: true, excluded: [] },
    },
  };

  it("UX-SKILL-25: the move of page rules is one row of the list when it can work, counted once", async () => {
    daemon([scope], [move]);
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    const row = await needRow("Move 2 rules from pages to every tool");
    expect(await screen.findByText("2 need you")).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: "Move them" })).toBeInTheDocument();
    await user.click(within(row).getByRole("button", { name: "See the 2 rules" }));
    expect(screen.getAllByRole("article", { name: "Move 2 rules from pages to every tool" })).toHaveLength(1);
    expect(screen.getAllByRole("article")).toHaveLength(1);
  });

  it.each([
    ["en", "Skips Muse Code until its review is answered."],
    ["zh-Hans", "先跳过 Muse Code，待确认的项目处理后再给。"],
    ["zh-Hant", "先跳過 Muse Code，待確認的項目處理後再給。"],
  ])("UX-SKILL-25: a move that skips a tool needing review stays a row and names that tool in %s", async (locale, line) => {
    await i18n.changeLanguage(locale);
    // The daemon leaves Muse Code as it is and still moves the rules for the others.
    const skipping = { ...move, plan: { ...move.plan, skipped_tools: [{ tool: "musecode", reason: "removed", reason_code: "rule_file_removed" }] } };
    daemon([scope], [skipping]);
    mount(<RulesSetupSettings />);
    const row = await needRow(i18n.t("rulesSetup.need.movePages", { count: 2 }));
    expect(within(row).getByText(line)).toBeVisible();
    expect(await screen.findByText(i18n.t("rulesSetup.need.pill", { count: 2 }))).toBeInTheDocument();
  });

  it.each([
    ["en", "Skips Claude Code: its rules file links elsewhere.", "Skips Codex: its rules file is held as is.",
      "Skips Muse Code until its review is answered.", "Skips Cursor: its rules file holds a key."],
    ["zh-Hans", "跳过 Claude Code：规则文件链接到别处。", "跳过 Codex：规则文件先保持原样。",
      "先跳过 Muse Code，待确认的项目处理后再给。", "跳过 Cursor：规则文件里有密钥。"],
    ["zh-Hant", "跳過 Claude Code：規則檔連結到別處。", "跳過 Codex：規則檔先維持原樣。",
      "先跳過 Muse Code，待確認的項目處理後再給。", "跳過 Cursor：規則檔裡有金鑰。"],
  ])("UX-SKILL-25: the move row says why each skipped tool won't get the rules, by its reason, in %s", async (locale, linked, held, review, key) => {
    await i18n.changeLanguage(locale);
    const skipping = { ...move, plan: { ...move.plan, skipped_tools: [
      { tool: "claudecode", reason: "linked", reason_code: "rule_file_linked" },
      // No card waits for Codex and its reason is no review: it is held for now.
      { tool: "codexcli", reason: "recovery", reason_code: "recovery_needed" },
      { tool: "musecode", reason: "removed", reason_code: "rule_file_removed" },
      // Cursor has a card waiting, but a key in its file comes first.
      { tool: "cursor", reason: "key", reason_code: "rule_file_credential" },
    ] } };
    daemon([scope], [skipping]);
    mount(<RulesSetupSettings />);
    const row = await needRow(i18n.t("rulesSetup.need.movePages", { count: 2 }));
    expect([...row.querySelectorAll(".rules-need-sub:not(.rules-need-why)")].map((line) => line.textContent).sort()).toEqual([linked, held, review, key].sort());
    expect(row).not.toHaveTextContent(/Claude Code[^.。]*review|Codex[^.。]*review/u);
  });

  it("UX-SKILL-25: a skipped tool with a card waiting has something to review first, whatever the plan's code", async () => {
    const skipping = { ...move, plan: { ...move.plan, skipped_tools: [{ tool: "cursor", reason: "edited", reason_code: "changed_since_delivery" }] } };
    daemon([scope], [skipping]);
    mount(<RulesSetupSettings />);
    // Said once, on the row whose answer ends the skip, never again on the move.
    const row = await needRow("Move 2 rules from pages to every tool");
    expect(row).not.toHaveTextContent(/Skips Cursor/);
    expect(await needRow("Cursor changed a rule")).toHaveTextContent("Rule changes skip Cursor until you answer this.");
  });

  it("UX-SKILL-40, UX-SKILL-25: a move that puts back a deleted rules file says so on its row, which answers that file's card", async () => {
    const gone = ".codex/AGENTS.md";
    const removed: PullbackCard = { id: "gone", kind: "conflict", files: [gone], reason: "This file was removed outside Wenlan.",
      reason_code: "rule_file_removed", diff: diff(gone, "Codex rule.", "") };
    // The daemon builds the move with its steps: Move them puts Codex's file back too.
    const putsBack = { ...move, plan: { ...move.plan, also_does: [{ tool: "codexcli", kind: "put_back_removed_file" as const,
      reason_code: "rule_file_removed" as const, line: `Codex: puts back ${gone} (it was removed outside Wenlan)` }] } };
    let applied = false;
    mock.mockImplementation(async (command) => {
      const tools = { [gone]: codex };
      if (command === "rules_setup_status") return { ...status, proposals: applied ? [] : [removed], review_tools: tools };
      if (command === "rules_setup_review_list") return { review_tools: tools, items: applied ? []
        : [{ id: "gone", kind: "tool_edit", card: removed, answers: ["tool_only", "revert"] }, putsBack] };
      if (command === "rules_setup_apply_personal_plan") { applied = true; return; }
      return undefined;
    });
    const user = userEvent.setup();
    mount(<RulesSetupSettings />);
    const list = await screen.findByRole("region", { name: "To review" });
    // One row: the deleted file's own Put it back / Leave it row is folded into the move.
    await waitFor(() => expect([...list.querySelectorAll(".rules-need-title")].map((title) => title.textContent))
      .toEqual(["Move 2 rules from pages to every tool"]));
    const row = await needRow("Move 2 rules from pages to every tool");
    expect(row).toHaveTextContent("Puts back Codex’s missing rules file");
    expect(within(list).queryByRole("button", { name: "Put it back" })).toBeNull();
    expect(screen.getByText("1 needs you")).toBeInTheDocument();
    await user.click(within(row).getByRole("button", { name: "Move them" }));
    expect(mock).toHaveBeenCalledWith("rules_setup_apply_personal_plan", { planId: "page-move", expectedPlan: putsBack.plan, withAlso: true });
  });

  it("UX-SKILL-25: a move that a tool blocks outright stays out of the list", async () => {
    const blocked = { ...move, plan: { ...move.plan, blocked_tools: ["cursor"] } };
    daemon([scope], [blocked]);
    mount(<RulesSetupSettings />);
    await needRow("Cursor changed a rule");
    expect(await screen.findByText("1 needs you")).toBeInTheDocument();
    expect(screen.queryByText(/Move 2 rules/)).toBeNull();
    expect(screen.queryByRole("article")).toBeNull();
  });

  it("UX-SKILL-19: a chip whose tool has no row forgets the ask, so a later row never opens by itself", async () => {
    let cards = [scope];
    mock.mockImplementation(async (command) => {
      const setup = { ...status, proposals: cards, tools: [
        { id: "cursor", name: "Cursor", state: "needs_review" as const, counts },
        // Codex needs review by its own state but has no card yet.
        { id: "codex", name: "Codex", state: "needs_review" as const, counts },
      ], review_tools: Object.fromEntries(cards.map((card) => [card.files[0], card.files[0] === codexRule ? codex : cursor])) };
      if (command === "rules_setup_status") return setup;
      if (command === "rules_setup_review_list") return queue(setup);
      if (command === "get_rules_delivery") return { tools: [delivered("cursor", "Cursor"), delivered("codex", "Codex")] };
      return undefined;
    });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><RulesSetupSettings /></QueryClientProvider>);
    await needRow("Cursor changed a rule");
    await openToolsLine();
    await userEvent.click(screen.getByRole("button", { name: "Codex needs review" }));
    expect(screen.queryByRole("article")).toBeNull();
    // A Codex card arrives later: its row stays closed until the person opens it.
    cards = [scope, codexCard];
    await client.invalidateQueries();
    await needRow("Codex changed a file");
    expect(screen.queryByRole("article")).toBeNull();
  });

  it.each([
    ["en", "hidden path", "A file or folder path is hidden here to keep it private."],
    ["zh-Hans", "隐藏的路径", "这里有一个文件或文件夹路径，为保护隐私已隐藏。"],
    ["zh-Hant", "隱藏的路徑", "這裡有一個檔案或資料夾路徑，為保護隱私已隱藏。"],
  ])("UX-SKILL-23: outside a row, a hidden path reads as hidden on purpose, never as the path, in %s", async (locale, label, hint) => {
    window.localStorage.removeItem("wenlan.rules-setup-diff-view");
    await i18n.changeLanguage(locale);
    const { container } = render(<RulesSetupDiff diff={diff(ruleFile, "Read ~/notes/private.md first", "Read \"C:\\Users\\me\\a b.md\" and C:\\x")} />);
    const removed = container.querySelector<HTMLElement>("[data-change=removed]")!;
    expect(removed).toHaveTextContent(`− Read ${label} first`);
    const tokens = within(container as HTMLElement).getAllByRole("img", { name: hint });
    expect(tokens).toHaveLength(3);
    for (const token of tokens) {
      expect(token).toHaveTextContent(label);
      expect(token).toHaveAttribute("title", hint);
      expect(token).toHaveClass("rules-setup-hidden-path");
    }
    expect(container.textContent).not.toMatch(/notes|private|Users|\[|［/u);
  });
});

it("UX-SKILL-36: same stale suggestions stay in one row and show why", async () => {
  const reason = "Your rules or AI tools changed after this was suggested, so nothing was changed. This change is still waiting. It can be suggested again, or you can say no to it on the Rules page.";
  await i18n.changeLanguage("en");
  mock.mockImplementation(async (command) => { if (command === "rules_setup_apply_personal_plan") throw reason; return undefined; });
  const item = (id: string, proposer: string) => ({ id, kind: "personal_plan" as const, answers: [], plan: {
    id, proposer, changes: [{ layer: { kind: "shared" }, before: "Before", after: "After", affected_tools: ["claudecode"], diff: diff("shared", "Before", "After") }],
    blocked_tools: [], unmanaged_tools: [], skipped_tools: [],
  } });
  const review = { items: [item("one", "Muse"), item("two", "Codex")], review_tools: {} } as RulesReviewList;
  const rows = needRows(review, [], []);
  expect(rows).toHaveLength(1);
  mount(<RulesNeedYou rows={rows} review={review} focusTool={null} onFocused={() => undefined} onOpenPage={() => undefined} />);
  await userEvent.click(screen.getAllByRole("button", { name: /apply/i })[0]);
  expect(await screen.findByRole("alert")).toHaveTextContent(i18n.t("rulesSetup.waitingPlanOutOfDate"));
  expect(screen.getAllByRole("button", { name: /apply/i })).toHaveLength(1);
  expect(mock).not.toHaveBeenCalledWith("rules_setup_decline_page_merge", expect.anything());
});

it("UX-SKILL-36: a stale suggestion does not hold back the same one that still applies", async () => {
  const reason = "Your rules or AI tools changed after this was suggested, so nothing was changed. This change is still waiting. It can be suggested again, or you can say no to it on the Rules page.";
  mock.mockImplementation(async (command, args) => {
    if (command === "rules_setup_apply_personal_plan" && JSON.stringify(args).includes('"id":"one"')) throw reason;
    return undefined;
  });
  const item = (id: string, proposer: string) => ({ id, kind: "personal_plan" as const, answers: [], plan: {
    id, proposer, changes: [{ layer: { kind: "shared" }, before: "Before", after: "After", affected_tools: ["claudecode"], diff: diff("shared", "Before", "After") }],
    blocked_tools: [], unmanaged_tools: [], skipped_tools: [],
  } });
  const review = { items: [item("one", "Muse"), item("two", "Codex")], review_tools: {} } as RulesReviewList;
  mount(<RulesNeedYou rows={needRows(review, [], [])} review={review} focusTool={null} onFocused={() => undefined} onOpenPage={() => undefined} />);
  await userEvent.click(screen.getAllByRole("button", { name: /apply/i })[0]);
  await waitFor(() => expect(mock.mock.calls.filter(([command]) => command === "rules_setup_decline_page_merge")).toHaveLength(1));
  expect(JSON.stringify(mock.mock.calls.find(([command]) => command === "rules_setup_decline_page_merge"))).toContain("one");
  expect(mock.mock.calls.filter(([command]) => command === "rules_setup_apply_personal_plan")).toHaveLength(2);
  expect(screen.queryByRole("alert")).toBeNull();
});
