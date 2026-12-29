// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { i18n } from "../../../i18n";
import { hasUpdatedLine, SkillUpdatedLine } from "./SkillUpdatedLine";
import type { DoneLine } from "./SkillsNeedYou";

const undo = vi.hoisted(() => vi.fn());
vi.mock("../../../lib/tauri", async (original) => ({ ...await original<typeof import("../../../lib/tauri")>(), undoRulesSkillUpdate: undo }));

const line: DoneLine = {
  id: "sent:skill:one", name: "eli5", tool: "Claude Code", at: Math.floor(Date.now() / 1000), left_out: [],
  changes: { count: 3 }, all_changes: [{ old: "Use one drawing", new: "Use two drawings" }, { new: "Keep it short" }], other_files: ["notes.md"],
};

function show(over: Partial<DoneLine> = {}) {
  const note = vi.fn();
  render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
    <SkillUpdatedLine line={{ ...line, ...over }} onAnswer={note} /></QueryClientProvider>);
  return note;
}

beforeEach(async () => { undo.mockReset(); await i18n.changeLanguage("en"); });

it("UX-SKILL-53: a skill given to every tool says so; See what changed shows the old and the new words", async () => {
  show();
  expect(document.body).toHaveTextContent("eli5 is now the same in all your tools.");
  expect(screen.getByText("Use one drawing")).not.toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "See what changed in eli5" }));
  for (const words of ["Use one drawing", "Use two drawings", "Keep it short", "and 1 more change", "Also changed: notes.md"]) expect(screen.getByText(words)).toBeVisible();
});

it("UX-SKILL-53: names a tool that keeps another version, and never says all when a tool lacks the skill", () => {
  show({ left_out: [{ tool: "Cursor", why: "own_version" }, { tool: "Muse", why: "not_there" }] });
  expect(document.body).toHaveTextContent("eli5 is now the same everywhere else you have it. Cursor keeps its own version.");
  show({ left_out: [{ tool: "Muse", why: "not_there" }] });
  expect(document.body).toHaveTextContent("eli5 is now the same in every tool that has it.");
  cleanup();
  // Sent before Wenlan noted who was left out: it does not claim all.
  show({ left_out: undefined });
  expect(document.body).toHaveTextContent("eli5 is now the same in every tool that has it.");
});

it("UX-SKILL-53: an earlier change whose own tool moved on never says all are the same", () => {
  show({ earlier: true, tools: ["Codex", "Cursor"] });
  expect(document.body).toHaveTextContent("An earlier change to eli5 is still in Codex and Cursor.");
  expect(document.body).not.toHaveTextContent("the same");
});

it("UX-SKILL-53: Undo takes that update back and the line says so", async () => {
  undo.mockResolvedValue({});
  const undone = show();
  await userEvent.click(screen.getByRole("button", { name: /undo/i }));
  expect(await screen.findByRole("status")).toHaveTextContent("eli5");
  expect(document.body).not.toHaveTextContent("now the same");
  expect(undone).toHaveBeenCalledWith(line);
  expect(undo).toHaveBeenCalledWith("sent:skill:one");
  expect(screen.queryByRole("button", { name: /undo/i })).toBeNull();
});

it("UX-SKILL-53: when the skill changed since, the line says why", async () => {
  undo.mockRejectedValue(new Error("The skill changed since, so this change can no longer be undone"));
  show();
  await userEvent.click(screen.getByRole("button", { name: /undo/i }));
  expect(await screen.findByRole("alert")).toBeVisible();
});

it("UX-SKILL-53: only today's own edits with words get the line", () => {
  expect(hasUpdatedLine(line)).toBe(true);
  expect(hasUpdatedLine({ ...line, at: line.at - 2 * 86400 })).toBe(false);
  expect(hasUpdatedLine({ ...line, from_ai_tool: true })).toBe(false);
  expect(hasUpdatedLine({ ...line, changes: undefined, other_files: [] })).toBe(false);
});

it("UX-SKILL-53: once the change is gone, a failed Undo leaves only the reason", async () => {
  undo.mockRejectedValue(new Error("The skill changed since"));
  render(<QueryClientProvider client={new QueryClient()}><SkillUpdatedLine line={line} gone onAnswer={vi.fn()} /></QueryClientProvider>);
  await userEvent.click(screen.getByRole("button", { name: /undo/i }));
  expect(await screen.findByRole("alert")).toBeVisible();
  expect(document.body).not.toHaveTextContent("now the same");
});
