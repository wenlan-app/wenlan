// SPDX-License-Identifier: AGPL-3.0-only
// UX-SKILL-54: every count on the Rules page counts rules, and a rule shows once.
import { describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { invoke } from "@tauri-apps/api/core";
import type { Page, PersonalRulesOverview } from "../../../lib/tauri";
import { RULES_OVERVIEW_QUERY_KEY } from "./useRulesSetup";
import { pageRules, RulesStoreList, rulesTotal, storeRuleKeys } from "./RulesStoreList";

vi.mock("../IdentityCard", () => ({ default: () => null }));

const spacePage = (id: string, space: string, lines: string[]) => ({
  id, title: `How I work — ${space}`, space, status: "active",
  content: `# How I work — ${space}\n\nThese are this Space's approved working rules.\n\n${lines.map((line) => `- ${line}`).join("\n")}\n`,
}) as unknown as Page;
const overview: PersonalRulesOverview = {
  shared: "## General\n\n- Reply in plain English.\n- Keep answers short.\n\n## Habits\n\n- Use pnpm.\n", tools: [{ tool: "codex", text: "- Prefer small patches.\n" }], read_when_needed: [],
} as unknown as PersonalRulesOverview;

describe("UX-SKILL-54: rule counts and de-duplication", () => {
  it("UX-SKILL-54: a Space rule already in the shared rules is counted and shown once", () => {
    const store = storeRuleKeys(overview);
    const design = spacePage("d", "Design", ["Use pnpm.", "Show the real screen before calling a design done."]);
    expect(pageRules(design, store)).toEqual({ rules: ["Show the real screen before calling a design done."], count: 1 });
    // Shared 3 + Codex 1, and the Space adds its one own rule: 5.
    expect(rulesTotal(overview, [design])).toBe(5);
  });
  it("UX-SKILL-54: a Space rule that matches one tool's own text is still the Space's own", () => {
    const design = spacePage("d", "Design", ["Prefer small patches."]);
    expect(storeRuleKeys(overview).has("prefersmallpatches")).toBe(false);
    expect(pageRules(design, storeRuleKeys(overview)).count).toBe(1);
  });
  it("UX-SKILL-54: a Space whose rules are all shared has no tile and adds nothing", () => {
    const reading = spacePage("r", "Reading", ["Keep answers short.", "Use pnpm."]);
    expect(pageRules(reading, storeRuleKeys(overview)).count).toBe(0);
    expect(rulesTotal(overview, [reading])).toBe(4);
  });
  it("UX-SKILL-54: a rules page counts its list items, one prose rule counts one, an empty page none", () => {
    const none = new Set<string>();
    expect(pageRules({ id: "a", title: "Rules", content: "- one\n- two\n- three\n" } as Page, none).count).toBe(3);
    expect(pageRules({ id: "b", title: "Rules", content: "Always be brief." } as Page, none).count).toBe(1);
    expect(pageRules({ id: "c", title: "Rules", content: "" } as Page, none).count).toBe(0);
  });
  it("UX-SKILL-54: chips, tiles and the header number agree, and no rule shows in two tiles", () => {
    vi.mocked(invoke).mockImplementation(async (command) => command === "get_personal_rules_overview" ? overview : undefined);
    const pages = [spacePage("h", "Habits", ["Use pnpm.", "Wash hands.", "Eat well."]), spacePage("d", "Design", ["Use pnpm.", "Ship small."])];
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(["rules-overview"], overview);
    render(<QueryClientProvider client={client}>
      <RulesStoreList showStore={false} onOpen={() => {}} spacePages={pages.map((page) => ({ page, label: page.space!, space: page.space! }))} pages={[]} openPage={() => {}} openMenu={() => {}} />
    </QueryClientProvider>);
    // With the store hidden only the pages show: Habits 3 and Design 2 (nothing is shared here).
    const chips = screen.getByRole("group", { name: /Filter by where/ });
    expect(within(chips).getByRole("button", { name: "All · 5" })).toBeInTheDocument();
    expect(within(chips).getByRole("button", { name: "Habits · 3" })).toBeInTheDocument();
    expect(within(chips).getByRole("button", { name: "Design · 2" })).toBeInTheDocument();
  });
  it("UX-SKILL-54: with the shared rules in view a Space tile holds only its own rules and the chips add up", () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(RULES_OVERVIEW_QUERY_KEY, overview);
    const pages = [spacePage("h", "Habits", ["Use pnpm.", "Wash hands.", "Eat well."]), spacePage("r", "Reading", ["Keep answers short."])];
    render(<QueryClientProvider client={client}>
      <RulesStoreList showStore onOpen={() => {}} spacePages={pages.map((page) => ({ page, label: page.space!, space: page.space! }))} pages={[]} openPage={() => {}} openMenu={() => {}} />
    </QueryClientProvider>);
    const chips = screen.getByRole("group", { name: /Filter by where/ });
    // Shared 3 + Codex 1 + Habits' two own rules = 6; Reading has none of its own, so no tile and no chip.
    expect(within(chips).getByRole("button", { name: "All · 6" })).toBeInTheDocument();
    expect(within(chips).getByRole("button", { name: "Shared · 3" })).toBeInTheDocument();
    expect(within(chips).getByRole("button", { name: "Habits · 2" })).toBeInTheDocument();
    expect(within(chips).queryByRole("button", { name: /^Reading/ })).toBeNull();
    const habits = document.querySelector('[data-page-id="h"]')!;
    expect(habits).toHaveTextContent("2 rules");
    expect(habits).not.toHaveTextContent("Use pnpm");
    expect(document.body.textContent?.match(/Use pnpm/g)).toHaveLength(1);
  });
  it("UX-SKILL-54: a tool-only rule written as one plain sentence counts once, so the chips add up to All", () => {
    const prose = {
      shared: "## General\n\n- Reply in plain English.\n", read_when_needed: [],
      tools: [{ tool: "claude-code", text: "Claude Code only: use plan mode for risky changes.\n" }, { tool: "codex", text: "Codex only: prefer small patches.\n" }],
    } as unknown as PersonalRulesOverview;
    expect(rulesTotal(prose, [])).toBe(3);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(RULES_OVERVIEW_QUERY_KEY, prose);
    render(<QueryClientProvider client={client}>
      <RulesStoreList showStore onOpen={() => {}} spacePages={[]} pages={[]} openPage={() => {}} openMenu={() => {}} />
    </QueryClientProvider>);
    const chips = screen.getByRole("group", { name: /Filter by where/ });
    expect(within(chips).getByRole("button", { name: "All · 3" })).toBeInTheDocument();
    expect(within(chips).getByRole("button", { name: "Shared · 1" })).toBeInTheDocument();
    expect(within(chips).getByRole("button", { name: "Only some tools · 2" })).toBeInTheDocument();
    expect(document.querySelectorAll(".rules-tile-count")).toHaveLength(3);
  });
});
