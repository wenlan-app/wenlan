// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import type { RuleLinesSharedLine } from "../../../lib/tauri";
import { RuleLinesShared } from "./RuleLinesShared";

const undo = vi.hoisted(() => vi.fn());
const keep = vi.hoisted(() => vi.fn());
vi.mock("../../../lib/tauri", async (original) => ({ ...(await original<typeof import("../../../lib/tauri")>()), undoRulesSkillUpdate: undo, dismissRulesSkillUpdate: keep }));
vi.mock("./useRulesSetup", async (original) => ({ ...(await original<typeof import("./useRulesSetup")>()), refreshRulesSetup: vi.fn(async () => undefined) }));

const line: RuleLinesSharedLine = { id: "sent:rule:abc", tool: "Claude Code", tools: ["Codex", "Cursor"], lines: ["- Use pnpm, not npm."], at: 0 };
const mount = (lines: readonly RuleLinesSharedLine[]) => render(<QueryClientProvider client={new QueryClient()}><RuleLinesShared lines={lines} /></QueryClientProvider>);

beforeEach(() => { keep.mockReset(); keep.mockResolvedValue(undefined); undo.mockReset(); undo.mockResolvedValue({ name: "Use pnpm, not npm.", to: "Claude Code", tools: ["Codex", "Cursor"] }); });
afterEach(cleanup);

it.each([
  ["en", "Claude Code added a rule: “Use pnpm, not npm.” Wenlan shared it with", "Took “Use pnpm, not npm.” out of every tool."],
  ["zh-Hans", "Claude Code 添加了规则：“Use pnpm, not npm.” Wenlan 已同步到", "已从所有工具中移除“Use pnpm, not npm.”。"],
  ["zh-Hant", "Claude Code 新增了規則：「Use pnpm, not npm.」 Wenlan 已同步到", "已從所有工具移除「Use pnpm, not npm.」。"],
])("UX-SKILL-10: a rule line shared by itself is said after, with one-step Undo, in %s", async (locale, said, undone) => {
  await i18n.changeLanguage(locale);
  mount([line]);
  const notice = screen.getByRole("status");
  expect(notice).toHaveTextContent(said, { normalizeWhitespace: true });
  expect(notice).toHaveTextContent(/Codex.*Cursor/u);
  expect(notice).not.toHaveTextContent(/sent:rule|verified/u);
  // One click, no typed confirmation.
  await userEvent.click(screen.getByRole("button", { name: /Undo sharing|撤销把|復原把/u }));
  await waitFor(() => expect(undo).toHaveBeenCalledWith("sent:rule:abc"));
  expect(await screen.findByText(undone)).toBeInTheDocument();
});

it("UX-SKILL-10: nothing shared means no notice", () => {
  const { container } = mount([]);
  expect(container).toBeEmptyDOMElement();
});

const more = (id: string, rule: string): RuleLinesSharedLine => ({ ...line, id, lines: [`- ${rule}`] });

it.each([
  ["en", "2 more shared", "Show fewer"],
  ["zh-Hans", "另外 2 条已同步", "收起"],
  ["zh-Hant", "另外 2 條已同步", "收合"],
])("UX-SKILL-10: the newest shared line shows and the rest fold into one line in %s", async (locale, label, less) => {
  await i18n.changeLanguage(locale);
  mount([line, more("sent:rule:two", "Review every diff."), more("sent:rule:three", "Run the tests.")]);
  expect(screen.getAllByRole("status")).toHaveLength(1);
  expect(screen.queryByText(/Review every diff/u)).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: label }));
  expect(screen.getAllByRole("status")).toHaveLength(3);
  expect(screen.getByText(/Review every diff/u)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: less }));
  expect(screen.queryByText(/Run the tests/u)).not.toBeInTheDocument();
});

it("UX-SKILL-10: several lines added together read in the plural", async () => {
  await i18n.changeLanguage("en");
  mount([{ ...line, lines: ["- Use pnpm.", "- Run the tests."] }]);
  expect(screen.getByRole("status")).toHaveTextContent("Claude Code added rules: “Use pnpm.” “Run the tests.” Wenlan shared them with Codex and Cursor.");
});

it("UX-SKILL-10: the person can hide a notice and keep the rule", async () => {
  await i18n.changeLanguage("en");
  mount([line]);
  await userEvent.click(screen.getByRole("button", { name: "Keep Use pnpm, not npm. and hide this notice" }));
  await waitFor(() => expect(keep).toHaveBeenCalledWith("sent:rule:abc"));
  expect(undo).not.toHaveBeenCalled();
});

it.each([
  ["en", "An edit is waiting for review in Gemini CLI, so Wenlan does not change that file until it is answered.", "Took “Use pnpm, not npm.” out of Claude Code and Codex. An edit is waiting for review in Gemini CLI, so the line is still there until that edit is answered."],
  ["zh-Hans", "Gemini CLI 有一处修改正等待审核，处理完之前 Wenlan 不会改动那个文件。", "已从 Claude Code和Codex 中移除“Use pnpm, not npm.”。Gemini CLI 有一处修改正等待审核"],
  ["zh-Hant", "Gemini CLI 有一處修改正等待審核，處理完之前 Wenlan 不會改動那個檔案。", "已從 Claude Code和Codex 移除「Use pnpm, not npm.」。Gemini CLI 有一處修改正等待審核"],
])("UX-SKILL-10: a tool with an edit waiting is named as waiting, not as reached, in %s", async (locale, waits, undone) => {
  await i18n.changeLanguage(locale);
  undo.mockResolvedValue({ name: "Use pnpm, not npm.", to: "Claude Code", tools: ["Codex"], waiting: ["Gemini CLI"] });
  mount([{ ...line, tools: ["Codex"], waiting: ["Gemini CLI"] }]);
  const notice = screen.getByRole("status");
  expect(notice).toHaveTextContent(waits);
  expect(notice).not.toHaveTextContent(/Codex.*Gemini CLI.*\.$/u);
  await userEvent.click(screen.getByRole("button", { name: /Undo sharing|撤销把|復原把/u }));
  await waitFor(() => expect(screen.getAllByRole("status").slice(-1)[0]).toHaveTextContent(undone, { normalizeWhitespace: true }));
});

it("UX-SKILL-10: a line that reached no tool says so", async () => {
  await i18n.changeLanguage("en");
  mount([{ ...line, tools: [], waiting: ["Codex"] }]);
  expect(screen.getByRole("status")).toHaveTextContent("Claude Code added a rule: “Use pnpm, not npm.” An edit is waiting for review in Codex, so Wenlan does not change that file until it is answered.");
});

it.each([
  ["zh-Hans", /Codex。Gemini CLI和Cursor 有一处/u],
  ["zh-Hant", /Codex。Gemini CLI和Cursor 有一處/u],
])("UX-SKILL-10: no stray space joins the waiting sentence in %s", async (locale, joined) => {
  await i18n.changeLanguage(locale);
  mount([{ ...line, tools: ["Codex"], waiting: ["Gemini CLI", "Cursor"] }]);
  expect(screen.getByRole("status").textContent).toMatch(joined);
});

it("UX-SKILL-10: two tools waiting read in the plural", async () => {
  await i18n.changeLanguage("en");
  mount([{ ...line, tools: [], waiting: ["Codex", "Cursor"] }]);
  expect(screen.getByRole("status")).toHaveTextContent("Edits are waiting for review in Codex and Cursor, so Wenlan does not change those files until they are answered.");
});

it("UX-SKILL-10: Undo and Keep sit in one unbreakable group", async () => {
  await i18n.changeLanguage("en");
  mount([line]);
  const undoButton = screen.getByRole("button", { name: /Undo sharing/u });
  expect(undoButton.parentElement).toBe(screen.getByRole("button", { name: /Keep Use pnpm/u }).parentElement);
  expect(undoButton.parentElement).toHaveStyle({ whiteSpace: "nowrap" });
});

it.each([
  ["en", "This notice is out of date."],
  ["zh-Hans", "此提示已过期。"],
  ["zh-Hant", "此通知已過期。"],
])("UX-SKILL-10: an out-of-date notice says so in the person's language in %s", async (locale, said) => {
  await i18n.changeLanguage(locale);
  undo.mockRejectedValue(new Error('409 {"error":"This is no longer listed: it was undone or kept, or is older than 14 days. Run `wenlan rules review` to see what is.","code":"rule_line_no_longer_listed"}'));
  mount([line]);
  await userEvent.click(screen.getByRole("button", { name: /Undo sharing|撤销把|復原把/u }));
  expect(await screen.findByRole("alert")).toHaveTextContent(said);
  expect(screen.queryByText(/no longer listed/u)).not.toBeInTheDocument();
});
