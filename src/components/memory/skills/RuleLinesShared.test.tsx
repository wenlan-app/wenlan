// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import type { RuleLinesSharedLine } from "../../../lib/tauri";
import { RuleLinesShared } from "./RuleLinesShared";

const undo = vi.hoisted(() => vi.fn());
vi.mock("../../../lib/tauri", async (original) => ({ ...(await original<typeof import("../../../lib/tauri")>()), undoRulesSkillUpdate: undo }));
vi.mock("./useRulesSetup", async (original) => ({ ...(await original<typeof import("./useRulesSetup")>()), refreshRulesSetup: vi.fn(async () => undefined) }));

const line: RuleLinesSharedLine = { id: "sent:rule:abc", tool: "Claude Code", tools: ["Codex", "Cursor"], lines: ["- Use pnpm, not npm."], at: 0 };
const mount = (lines: readonly RuleLinesSharedLine[]) => render(<QueryClientProvider client={new QueryClient()}><RuleLinesShared lines={lines} /></QueryClientProvider>);

beforeEach(() => { undo.mockReset(); undo.mockResolvedValue({ name: "Use pnpm, not npm.", to: "Claude Code", tools: ["Codex", "Cursor"] }); });
afterEach(cleanup);

it.each([
  ["en", "Claude Code added “Use pnpm, not npm.”, and Wenlan shared it with", "Took “Use pnpm, not npm.” out of every tool."],
  ["zh-Hant", "Claude Code 新增了「Use pnpm, not npm.」，Wenlan 已同步到", "已從所有工具移除「Use pnpm, not npm.」。"],
])("UX-SKILL-10: a rule line shared by itself is said after, with one-step Undo, in %s", async (locale, said, undone) => {
  await i18n.changeLanguage(locale);
  mount([line]);
  const notice = screen.getByRole("status");
  expect(notice).toHaveTextContent(said, { normalizeWhitespace: true });
  expect(notice).toHaveTextContent(/Codex.*Cursor/u);
  expect(notice).not.toHaveTextContent(/sent:rule|verified/u);
  // One click, no typed confirmation.
  await userEvent.click(screen.getByRole("button", { name: /Use pnpm, not npm\./u }));
  await waitFor(() => expect(undo).toHaveBeenCalledWith("sent:rule:abc"));
  expect(await screen.findByText(undone)).toBeInTheDocument();
});

it("UX-SKILL-10: nothing shared means no notice", () => {
  const { container } = mount([]);
  expect(container).toBeEmptyDOMElement();
});
