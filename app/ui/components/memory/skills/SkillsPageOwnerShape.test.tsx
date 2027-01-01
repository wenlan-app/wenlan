// SPDX-License-Identifier: AGPL-3.0-only
// The Skills page on a setup shaped like a real one (tooling/preview/rulesOwnerFixture.ts):
// 37 skills, three new versions (orca-cli and orchestration can update, acpx
// from npm can only be skipped), a new skill (ship), a tool's edit of
// harness-retro, and two skills on the computer Wenlan doesn't hold yet.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { focusManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import { SectionListPage } from "../pages/SectionListPage";
import { RuleTabView, SkillTabView } from "./TileTabView";
import { readRecentPlaces } from "../../../lib/recentPlaces";
import { createOwnerRulesFixture } from "../../../../../tooling/preview/rulesOwnerFixture";
import { shortVersion, TileUpdate } from "./SkillsNeedYou";
import { reviewItemTitles } from "./RulesSetupReviews";
import { targetDisplayName } from "./RulesToolsHeader";
import type { PullbackCard, RulesReviewItem, RulesReviewList } from "../../../lib/tauri";

vi.mock("../IdentityCard", () => ({ default: () => null }));
vi.mock("../../../lib/confirmAction", () => ({ confirmAction: vi.fn(() => Promise.resolve(true)) }));

const mock = vi.mocked(invoke);
type Fixture = ReturnType<typeof createOwnerRulesFixture>;
const CONFLICT = 'HTTP POST /api/rules/setup/review/take-update returned 409 Conflict: {"error":"Claude Code changed its copy of this skill. Answer that first; nothing was updated."}';

function mount(fixture: Fixture = createOwnerRulesFixture(), section: "skills" | "rules" = "skills") {
  mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn(), onOpenSkills: vi.fn(), onOpenSkill: vi.fn() };
  render(<QueryClientProvider client={client}><SectionListPage section={section} {...handlers} /></QueryClientProvider>);
  return handlers;
}

/** A skill opened as a tab, on the same setup. */
function mountTab(name: string, fixture: Fixture = createOwnerRulesFixture()) {
  mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const onBackToList = vi.fn();
  render(<QueryClientProvider client={client}><SkillTabView name={name} onBackToList={onBackToList} /></QueryClientProvider>);
  return { onBackToList };
}

const titles = (list: HTMLElement) => [...list.querySelectorAll(".rules-need-title")].map((title) => title.textContent);
const calls = (command: string) => mock.mock.calls.filter(([name]) => name === command);
const skillTiles = () => within(screen.getByRole("region", { name: "Skills" }));
const openSkill = (name: string) => skillTiles().getByRole("button", { name: `Open ${name}` });

async function needList() {
  const list = await screen.findByRole("region", { name: i18n.t("rulesSetup.reviewAction") });
  await waitFor(() => expect(list.querySelector('[data-row="updates"]')).not.toBeNull());
  return list;
}

const rowOf = (list: HTMLElement, key: string) => {
  const found = list.querySelector<HTMLElement>(`[data-row="${key}"]`);
  if (!found) throw new Error(`no row ${key}`);
  return found;
};

/** The updates row, opened. */
async function updates() {
  const row = rowOf(await needList(), "updates");
  await userEvent.click(within(row).getByRole("button", { name: i18n.t("rulesSetup.banner.review") }));
  return row;
}
const line = (row: HTMLElement, name: string) => row.querySelector<HTMLElement>(`[data-update="${name}"]`);

beforeEach(async () => {
  mock.mockReset();
  localStorage.clear();
  await i18n.changeLanguage("en");
});

it("UX-SKILL-50: an AI-added skill says added and offers Undo", () => {
  const client = new QueryClient();
  const line = { id: "sent:new", name: "Example", at: 1, from_ai_tool: true, added: true };
  render(<QueryClientProvider client={client}><TileUpdate line={line} onNote={vi.fn()} /></QueryClientProvider>);
  expect(screen.getByText(/Example added/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Undo the AI tool adding Example" })).toBeVisible();
});

it.each([
  ["accepted", "Example updated"],
  ["dismissed", "Left Example out"],
] as const)("UX-SKILL-55: an answered skill offers Undo and waits again (%s)", async (answer, text) => {
  mock.mockResolvedValue({});
  const note = vi.fn();
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><TileUpdate line={{ id: "sent:skill:answer:one", name: "Example", at: 1, from_ai_tool: true, answer }} onNote={note} /></QueryClientProvider>);
  expect(screen.getByText(/Example/)).toHaveTextContent(text);
  await userEvent.click(screen.getByRole("button", { name: /undo/i }));
  await waitFor(() => expect(note).toHaveBeenCalledWith({ failed: false, message: "Example is waiting again.", waitingSkill: "Example" }));
});

it("UX-SKILL-55: recent and older dismissed cards each show Undo once", async () => {
  const owner = createOwnerRulesFixture();
  const now = Math.floor(Date.now() / 1000);
  mount(async (command, args, clear) => {
    const result = await owner(command, args, clear);
    if (command !== "rules_setup_review_list") return result;
    const list = result as RulesReviewList;
    return { ...list, sent: [...list.sent ?? [],
      { id: "sent:skill:answer:fresh", name: "fresh", tool: "", tools: [], from_ai_tool: true, answer: "dismissed", at: now + 1 },
      { id: "sent:skill:answer:added", name: "newthing", tool: "", tools: [], from_ai_tool: true, answer: "added", at: now + 1 },
      { id: "sent:skill:answer:accepted", name: "orca-cli", tool: "", tools: [], from_ai_tool: true, answer: "accepted", at: now + 1 },
      { id: "sent:skill:answer:old-accepted", name: "brainstorming", tool: "", tools: [], from_ai_tool: true, answer: "accepted", at: now - 86400 },
      { id: "sent:skill:answer:older", name: "older", tool: "", tools: [], from_ai_tool: true, answer: "dismissed", at: now - 86400 },
    ] };
  });
  const recent = await screen.findByRole("button", { name: "Undo leaving Fresh out" });
  expect(skillTiles().getByRole("button", { name: "Undo leaving Fresh out" })).toBe(recent);
  expect(skillTiles().getByRole("button", { name: "Undo adding Newthing" })).toBeVisible();
  expect(skillTiles().getByRole("button", { name: "Undo the update of Orca CLI" })).toBeVisible();
  expect(within(skillTiles().getByRole("button", { name: "Open brainstorming" }).closest("li")!).getByRole("button", { name: "Undo the update of Brainstorming" })).toBeVisible();
  const older = screen.getByRole("list", { name: "Other updates" });
  expect(within(older).getByRole("button", { name: "Undo leaving Older out" })).toBeVisible();
  expect(screen.getAllByRole("button", { name: /Undo leaving (Fresh|Older) out/ })).toHaveLength(2);
});

describe("UX-SKILL-42: the Skills page", () => {
  it("ux_skill_42_kimi_targets_have_person_facing_names", () => {
    expect(targetDisplayName("kimi_code")).toBe("Kimi Code");
    expect(targetDisplayName("kimi_desktop")).toBe("Kimi Desktop");
    expect(targetDisplayName("kimi-code")).toBe("Kimi Code");
    expect(targetDisplayName("kimi-desktop")).toBe("Kimi Desktop");
  });

  it.each([
    ["zh-Hans", "现在每个工具都有了。", "文澜没有送到每个工具。", "撤销"],
    ["zh-Hant", "現在每個工具都有了。", "文瀾沒有送到每個工具。", "復原"],
  ] as const)("UX-SKILL-42: skill sharing copy uses the right Chinese script in %s", async (locale, everyTool, incomplete, undo) => {
    await i18n.changeLanguage(locale);
    expect(i18n.t("rulesSetup.skillList.nowInEveryTool", { name: "example" })).toBe(everyTool.replace("{{name}}", "example"));
    expect(i18n.t("rulesSetup.skillList.incompleteDelivery")).toBe(incomplete);
    expect(i18n.t("rulesSetup.skillList.undoShare")).toBe(undo);
  });

  it("ux_skill_42_one_directory_tab_at_a_time_keeps_plugin_files_separate_from_shared_skills", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      return { ...(answer as object), connectors: [{tool: "codexcli", name: "daylight"}], pluginSkills: [
        { tool: "codexcli", plugin: "app-0123456789abcdef0123456789abcdef", names: ["tides", "outlook"] },
        { tool: "claudecode", plugin: "daytrip@local", names: ["tides"] },
      ] };
    });
    const user = userEvent.setup();
    const tabs = within(await screen.findByRole("tablist"));
    expect(tabs.getAllByRole("tab").map(tab => tab.getAttribute("aria-label"))).toEqual(["Plugins", "Skills", "Connectors"]);
    await user.click(tabs.getByRole("tab", { name: "Plugins" }));
    expect(await screen.findByText(/daytrip/i)).toBeVisible();
    expect(screen.queryByText(/daylight/i)).toBeNull();
    expect(screen.queryByRole("button", { name: "New" })).toBeNull();
    await user.keyboard("{End}");
    expect(tabs.getByRole("tab", { name: "Connectors", selected: true })).toHaveFocus();
    expect(screen.getByText(/daylight/i)).toBeVisible();
    expect(screen.queryByText(/daytrip/i)).toBeNull();
    await user.click(tabs.getByRole("tab", { name: "Skills" }));
    expect(skillTiles().getByRole("button", { name: "Personal · 39" })).toBeVisible();
    const fromPlugins = skillTiles().getByRole("button", { name: "From plugins · 3" });
    await user.click(fromPlugins);
    expect(skillTiles().queryByRole("button", { name: "Open hooks-setup" })).toBeNull();
    expect(skillTiles().getAllByText("Tides")).toHaveLength(2);
    expect(skillTiles().getByText("Outlook")).toBeVisible();
    await user.click(fromPlugins);
    expect(openSkill("hooks-setup")).toBeVisible();
    await user.type(screen.getByPlaceholderText("Search skills"), "codex tides");
    expect(skillTiles().getByText("Tides")).toBeVisible();
    expect(skillTiles().queryByText("Outlook")).toBeNull();
    expect(skillTiles().queryByRole("button", { name: "Open tides" })).toBeNull();
    expect(screen.queryByText(/No skill matches/)).toBeNull();
  });

  it("ux_skill_42_plugin_view_back_escape_and_search", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      return command === "rules_setup_held_skills" ? { ...(answer as object), pluginSkills: [
        { tool: "codexcli", plugin: "weather", names: ["forecast"] },
      ] } : answer;
    });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("tab", { name: "Plugins" }));
    const search = await screen.findByPlaceholderText("Search plugins");
    await user.type(search, "weather");
    const scroll = screen.getByTestId("section-list").parentElement!;
    scroll.style.overflowY = "auto";
    scroll.scrollTop = 180;
    const plugin = screen.getByRole("button", { name: /weather/i });
    await user.click(plugin);
    expect(screen.getByRole("button", { name: "← Plugins" })).toHaveFocus();
    expect(screen.getByRole("heading", { name: "weather" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Skills" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Sources" })).toBeVisible();
    expect(screen.queryByRole("heading", { name: "Connectors" })).toBeNull();
    expect(screen.queryByRole("tablist")).toBeNull();
    expect(screen.getByPlaceholderText("Search plugins")).not.toBeVisible();
    await user.click(screen.getByRole("button", { name: "← Plugins" }));
    expect(screen.getByPlaceholderText("Search plugins")).toHaveValue("weather");
    expect(scroll.scrollTop).toBe(180);
    expect(plugin).toHaveFocus();
    await user.click(screen.getByRole("button", { name: /weather/i }));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.getByPlaceholderText("Search plugins")).toHaveValue("weather");
  });

  it("ux_skill_42_bundled_skill_and_declared_connector_open_the_plugin", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      return command === "rules_setup_held_skills" ? { ...(answer as object), connectors: [
        { tool: "codexcli", name: "daylight" }, { tool: "codexcli", name: "other" },
      ], pluginSkills: [{ tool: "codexcli", plugin: "weather", names: ["forecast"], connectors: ["Daylight"] }] } : answer;
    });
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: /Forecast.*Weather/ }));
    expect(screen.getByText("Forecast", { selector: ".plugin-view-tile strong" }).closest(".plugin-view-tile")).toHaveAttribute("data-highlighted", "true");
    await user.click(screen.getByRole("button", { name: "← Skills" }));
    expect(screen.getByRole("tab", { name: "Skills", selected: true })).toBeVisible();
    await user.click(screen.getByRole("tab", { name: "Connectors" }));
    expect(screen.getByText("other").closest("button")).toBeNull();
    await user.click(screen.getByRole("button", { name: /daylight.*From weather/i }));
    expect(screen.getByRole("heading", { name: "weather" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Connectors" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "← Connectors" }));
    expect(screen.getByRole("tab", { name: "Connectors", selected: true })).toBeVisible();
  });

  it("offers the tool filter when only cached plugin skills exist", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      if (command === "skills_installed" || command === "skills_scan_local") return [];
      if (command === "rules_setup_held_skills") return { skills: [], pluginSkills: [
        { tool: "codexcli", plugin: "weather", names: ["tides"] },
        { tool: "claudecode", plugin: "travel", names: ["rail"] },
      ] };
      return owner(command, args, clear);
    });
    await screen.findByText("Tides");
    const list = skillTiles();
    expect(list.getByText("Rail")).toBeInTheDocument();
    await userEvent.click(list.getByRole("button", { name: "Tools" }));
    await userEvent.click(list.getByRole("button", { name: "Codex" }));
    expect(list.getByText("Tides")).toBeInTheDocument();
    expect(list.queryByText("Rail")).toBeNull();
    expect(list.queryByText("All · 0")).toBeNull();
  });

  it("ux_skill_42_tool_managed_wenlan_copies_do_not_offer_personal_redistribution", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      if (command !== "rules_setup_held_skills") return owner(command, args, clear);
      return { skills: [{ name: "brief", store: "personal", shared: false, onlyToolId: "musecode",
        scope: { kind: "tools", tools: ["musecode"] }, setBy: { kind: "wenlan" } }] };
    });
    const tile = (await screen.findByRole("button", { name: "Open brief" })).closest("li")!;
    expect(within(tile).queryByRole("button", { name: /Use brief in all tools/ })).toBeNull();
    expect(within(tile).queryByText(/Kept in/)).toBeNull();
  });

  it("ux_skill_42_builtin_skill_origin_names_wenlan", async () => {
    const owner = createOwnerRulesFixture();
    mountTab("hooks-setup", async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string; store?: string }[] };
      return {
        ...held,
        skills: held.skills.map((skill) => skill.name === "hooks-setup" ? { ...skill, store: "builtin" } : skill),
      };
    });
    expect(await screen.findByText("Installed from Wenlan.")).toBeInTheDocument();
    expect(screen.getByText("Wenlan adds this skill to each AI tool you connect.")).toBeInTheDocument();
  });

  it("ux_skill_42_wenlans_own_skill_tile_says_so_once_with_no_paragraph_or_sharing_controls", async () => {
    const owner = createOwnerRulesFixture();
    const reason = "This is one of Wenlan's own skills. Wenlan adds it to an AI tool when you connect that tool to Wenlan, so it is not copied like your own skills.";
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[] };
      return {
        ...held,
        skills: held.skills.map((skill) => skill.name === "hooks-setup" ? {
          ...skill, store: "personal", delivered: ["claudecode"], shared: false, reason, setBy: { kind: "wenlan" }, onlyToolId: "claudecode", onlyTool: "Claude Code",
        } : skill),
      };
    });
    await screen.findByRole("button", { name: "All · 39" });
    const tile = openSkill("hooks-setup").closest("li") as HTMLElement;
    expect(tile).toHaveTextContent("Wenlan’s own skill");
    expect(tile).not.toHaveTextContent(/one of Wenlan's own skills|Kept in/);
    expect(within(tile).getAllByRole("button")).toHaveLength(1);
  });

  it("ux_skill_42_shared_count_matches_the_filtered_tiles_and_nonshared_tiles_name_the_reason", async () => {
    const owner = createOwnerRulesFixture();
    const reason = "Kept in Claude Code because the person chose to keep this tool's copy.";
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[]; tools?: string[] };
      return {
        ...held,
        sharedCount: 27,
        skills: held.skills.map((skill) => skill.name === "hooks-setup" ? { ...skill, shared: false, reason } : skill.name === "orca-cli" ? { ...skill, store: "personal", shared: false, oldCopy: true, reason: "old reason", setBy: { kind: "wenlan" }, onlyToolId: "claudecode", onlyTool: "Claude Code", delivered: ["claudecode"] } : skill.name === "orchestration" ? { ...skill, store: "builtin", shared: false } : skill),
      };
    });
    await screen.findByRole("button", { name: "All · 39" });
    const shared = skillTiles().getByRole("button", { name: "Shared · 27" });
    await userEvent.click(shared);
    expect(skillTiles().getAllByRole("button", { name: /^Open / })).toHaveLength(27);
    await userEvent.click(skillTiles().getByRole("button", { name: "All · 39" }));
    expect(within(openSkill("hooks-setup").closest("li") as HTMLElement).getByText(reason)).toBeInTheDocument();
    const old = within(openSkill("orca-cli").closest("li") as HTMLElement);
    expect(old.getByText("An old copy from an earlier Wenlan. Open it to remove it if you don't need it.")).toBeInTheDocument();
    expect(old.queryByText(/Wenlan.s own skill|Kept in|Use in all tools/)).toBeNull();
    const builtin = within(openSkill("orchestration").closest("li") as HTMLElement);
    expect(builtin.queryByText(/This is one of Wenlan's own skills/)).toBeNull();
    cleanup();
    mountTab("orca-cli", async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[] };
      return { ...held, skills: held.skills.map((skill) => skill.name === "orca-cli" ? { ...skill, store: "personal", shared: false, oldCopy: true, reason: "old reason", onlyToolId: "claudecode", delivered: ["claudecode"] } : skill) };
    });
    expect(await screen.findByText("An old copy from an earlier Wenlan. Remove it if you don't need it.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Use .* in all tools/ })).toBeNull();
    expect(screen.queryByText(/Wenlan.s own skill/)).toBeNull();
    expect(screen.getByRole("button", { name: /Remove/ })).toBeInTheDocument();
  });

  it("ux_skill_42_daemon_shared_flag_wins_over_a_non_delivery_tool_filter", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      if (command === "skills_installed") return [];
      if (command === "skills_scan_local") return [];
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      return {
        ...(answer as object),
        tools: ["claudecode", "kimi-desktop"],
        sharedCount: 1,
        skills: [
          { name: "custom-shared", description: "Shared everywhere.", store: "personal", scope: { kind: "every" }, shared: true, delivered: ["claudecode"] },
          { name: "custom-kept", description: "Kept in one tool.", store: "personal", scope: { kind: "every" }, shared: false, reason: "Kept in Claude Code.", delivered: ["claudecode"] },
        ],
      };
    });

    await screen.findByRole("button", { name: "All · 2" });
    await userEvent.click(skillTiles().getByRole("button", { name: "Shared · 1" }));
    expect(skillTiles().getAllByRole("button", { name: /^Open / })).toHaveLength(1);
    expect(openSkill("custom-shared")).toBeInTheDocument();
    expect(skillTiles().queryByRole("button", { name: "Open custom-kept" })).toBeNull();

    await userEvent.click(skillTiles().getByRole("button", { name: "All · 2" }));
    expect(skillTiles().getByRole("button", { name: "Only some tools · 1" })).toBeInTheDocument();
  });

  it("ux_skill_42_auto_shared_line_offers_one_step_undo_and_remembers_keep_only", async () => {
    const owner = createOwnerRulesFixture();
    let undone = false;
    mount(async (command, args, clear) => {
      if (command === "rules_setup_undo_share_skill") {
        undone = true;
        return { name: "hooks-setup", keptOnlyToolId: "claudecode", keptOnlyTool: "Claude Code" };
      }
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[]; tools?: string[] };
      return {
        ...held,
        autoShared: undone ? [] : [{ name: "hooks-setup", tools: ["Claude Code", "Codex"], onlyToolId: "claudecode", onlyTool: "Claude Code", complete: true }],
        skills: held.skills.map((skill) => skill.name === "hooks-setup" && undone ? {
          ...skill, shared: false, reason: "Kept in Claude Code by your choice.", onlyTool: "Claude Code",
        } : skill),
      };
    });
    await screen.findByText("Now in every tool.");
    const tile = openSkill("hooks-setup").closest("li") as HTMLElement;
    const notice = within(tile).getByRole("status");
    expect(notice).toHaveTextContent("Now in every tool. Undo Dismiss");
    expect(notice).not.toHaveTextContent("Claude Code");
    expect(within(tile).queryByRole("button", { name: "Keep in Claude Code only" })).toBeNull();
    await userEvent.click(within(tile).getByRole("button", { name: "Undo: hooks-setup" }));
    expect(await within(tile).findByRole("status")).toHaveTextContent("Kept in Claude Code only.");
    expect(mock).toHaveBeenCalledWith("rules_setup_undo_share_skill", { name: "hooks-setup" });
  });

  it("ux_skill_42_open_skill_keeps_the_full_auto_share_receipt", async () => {
    const owner = createOwnerRulesFixture();
    mountTab("hooks-setup", async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      return { ...answer as object, autoShared: [{ name: "hooks-setup", tools: ["Claude Code", "Codex"], onlyToolId: "claudecode", onlyTool: "Claude Code", complete: true }] };
    });
    expect(await screen.findByText("Now in every tool.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Undo: hooks-setup" })).toHaveTextContent("Undo");
  });

  it("ux_skill_42_partial_auto_share_names_verified_tools_and_reason_but_keeps_undo", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[]; tools?: string[] };
      return {
        ...held,
        autoShared: [{ name: "hooks-setup", tools: ["Claude Code"], onlyToolId: "claudecode", onlyTool: "Claude Code", complete: false, reason: "Codex’s folder could not be updated." }],
      };
    });
    await screen.findByRole("button", { name: "All · 39" });
    const tile = openSkill("hooks-setup").closest("li") as HTMLElement;
    expect(await within(tile).findByRole("status")).toHaveTextContent("hooks-setup is in Claude Code. Codex’s folder could not be updated.");
    expect(within(tile).queryByText("Now in every tool.")).toBeNull();
    expect(within(tile).getByRole("button", { name: "Undo: hooks-setup" })).toBeEnabled();
  });

  it("ux_skill_42_auto_share_notice_can_be_dismissed_without_undo", async () => {
    const owner = createOwnerRulesFixture();
    let dismissed = false;
    mount(async (command, args, clear) => {
      if (command === "rules_setup_dismiss_share_skill") { dismissed = true; return null; }
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      return { ...answer as object, autoShared: dismissed ? [] : [{ name: "hooks-setup", tools: ["Claude Code", "Codex"], onlyToolId: "claudecode", onlyTool: "Claude Code", complete: true }] };
    });
    await screen.findByText("Now in every tool.");
    const tile = openSkill("hooks-setup").closest("li") as HTMLElement;
    await userEvent.click(within(tile).getByRole("button", { name: "Dismiss: hooks-setup" }));
    await waitFor(() => expect(within(tile).queryByText("Now in every tool.")).toBeNull());
    expect(mock).toHaveBeenCalledWith("rules_setup_dismiss_share_skill", { name: "hooks-setup" });
    expect(mock).not.toHaveBeenCalledWith("rules_setup_undo_share_skill", expect.anything());
  });

  it("UX-SKILL-46: a shared skill removed by hand from one tool says so on its tile and tab, with Use in all tools over the old share notice", async () => {
    const owner = createOwnerRulesFixture();
    let putBack = false;
    const fixture: Fixture = async (command, args, clear) => {
      if (command === "rules_setup_share_skill") { putBack = true; return { name: "hooks-setup", tools: ["codexcli", "claudecode"] }; }
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[]; tools?: string[] };
      return {
        ...held,
        // The receipt of the share before the person removed the copy is stale.
        autoShared: [{ name: "hooks-setup", tools: ["Claude Code", "Codex"], onlyToolId: "claudecode", onlyTool: "Claude Code", complete: true }],
        skills: held.skills.map((skill) => skill.name === "hooks-setup" && !putBack ? {
          ...skill, scope: { kind: "every" }, delivered: ["claudecode"], shared: false,
          reason: "Not in Codex because you removed it there.", leftOut: ["codexcli"],
        } : skill),
      };
    };
    mount(fixture);
    const tile = (await waitFor(() => openSkill("hooks-setup"))).closest("li") as HTMLElement;
    expect(await within(tile).findByText("Not in Codex because you removed it there.")).toBeVisible();
    expect(within(tile).queryByText("Now in every tool.")).toBeNull();
    expect(within(tile).queryByRole("button", { name: /^Undo/u })).toBeNull();
    await userEvent.click(within(tile).getByRole("button", { name: "Use hooks-setup in all tools" }));
    expect(mock).toHaveBeenCalledWith("rules_setup_share_skill", { name: "hooks-setup" });
    cleanup();
    putBack = false;
    mountTab("hooks-setup", fixture);
    expect(await screen.findByText("Not in Codex because you removed it there.")).toBeVisible();
    expect(screen.queryByText("Now in every tool.")).toBeNull();
    expect(screen.getByRole("button", { name: "Use hooks-setup in all tools" })).toBeEnabled();
  });

  it("UX-SKILL-12: an installed skill whose check did not pass says Wenlan does not update it, never that no tool has it", async () => {
    const owner = createOwnerRulesFixture();
    const reason = "Its safety check did not pass, so Wenlan does not update it in your tools. Remove it, or install it again once its check passes.";
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[]; tools?: string[] };
      return { ...held, skills: [...held.skills, { name: "eli5", description: null, store: "registry", scope: { kind: "tools", tools: [] }, files: [], shared: false, withheld: true, reason }] };
    });
    const tile = (await waitFor(() => openSkill("eli5"))).closest("li") as HTMLElement;
    expect(within(tile).getByText("Not updated by Wenlan")).toBeVisible();
    expect(within(tile).queryByText("Not in any tool’s folder")).toBeNull();
    expect(within(tile).getByText(reason)).toBeVisible();
  });

  it("ux_skill_42_unshared_one_tool_skill_can_be_kept_only_without_sharing_first", async () => {
    const owner = createOwnerRulesFixture();
    let kept = false;
    mount(async (command, args, clear) => {
      if (command === "rules_setup_share_skill") { kept = false; return { name: "hooks-setup", tools: ["codexcli", "claudecode"] }; }
      if (command === "rules_setup_undo_share_skill") {
        kept = true;
        return { name: "hooks-setup", keptOnlyToolId: "claudecode", keptOnlyTool: "Claude Code" };
      }
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[]; tools?: string[] };
      return {
        ...held,
        skills: held.skills.map((skill) => skill.name === "hooks-setup" ? {
          ...skill, delivered: ["claudecode"], shared: false,
          reason: kept ? "Kept in Claude Code by your choice." : "This skill stays in Claude Code unless you choose to share it.",
          onlyToolId: kept ? "claudecode" : undefined, onlyTool: "Claude Code",
        } : skill),
      };
    });
    await screen.findByRole("button", { name: "All · 39" });
    const tile = openSkill("hooks-setup").closest("li") as HTMLElement;
    await userEvent.click(within(tile).getByRole("button", { name: "Keep in Claude Code only" }));
    // Said once, by the reason: no second "Kept in Claude Code only." line beside it.
    expect(await within(tile).findByText("Kept in Claude Code by your choice.")).toBeVisible();
    expect(within(tile).queryByText("Kept in Claude Code only.")).toBeNull();
    const useEverywhere = within(tile).getByRole("button", { name: "Use hooks-setup in all tools" });
    expect(useEverywhere).toBeVisible();
    await userEvent.click(useEverywhere);
    expect(mock).toHaveBeenCalledWith("rules_setup_share_skill", { name: "hooks-setup" });
    expect(mock).toHaveBeenCalledWith("rules_setup_undo_share_skill", { name: "hooks-setup" });
    cleanup();
    mountTab("hooks-setup", async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[] };
      return { ...held, skills: held.skills.map((skill) => skill.name === "hooks-setup" ? {
        ...skill, delivered: ["claudecode"], shared: false, reason: "You chose to keep this skill only in Claude Code.",
        onlyToolId: "claudecode", onlyTool: "Claude Code",
      } : skill) };
    });
    expect(await screen.findByText("Kept in Claude Code only.")).toBeInTheDocument();
    expect(screen.queryByText("You chose to keep this skill only in Claude Code.")).toBeNull();
  });

  it("UX-SKILL-42: All counts every skill while the pill counts only the review rows", async () => {
    mount();
    const list = await needList();
    expect(titles(list)).toEqual([
      "Claude Code changed the skill Harness retro", "The command Standup is missing from Claude Code", "New skill: Ship", "3 skills have new versions",
    ]);
    // Two skills only Claude Code has are counted and listed, and ask nothing.
    expect(await screen.findByRole("button", { name: "All · 39", pressed: true })).toBeInTheDocument();
    // Like Plugins and Connectors, the tab starts at its filters: no tools line and no pill.
    expect(screen.queryByText(/Used by|needs? you$/)).toBeNull();
    // Nothing from Rules: no plan, no Spaces, no deleted rules file, no tool rows.
    expect(list).not.toHaveTextContent(/proposes new rules|Spaces|rules file|Needs review/);
    expect(screen.queryByText(/changes are waiting for you/)).toBeNull();
    expect(screen.getByRole("heading", { level: 1, name: "Skills" })).toBeInTheDocument();
    expect(skillTiles().getAllByRole("listitem")).toHaveLength(39);
    expect(skillTiles().queryByRole("heading", { name: /Every AI tool|Only in one tool|In some tools/ })).toBeNull();
    // Installed-only entries without delivery evidence stay in All, outside Shared.
    const chips = within(skillTiles().getByRole("group", { name: "Filter by where it applies" })).getAllByRole("button")
      .filter((chip) => /· \d+$/.test(chip.textContent ?? "") && !/^All ·/.test(chip.textContent ?? ""));
    expect(chips.map((chip) => chip.textContent)).toEqual(["Shared · 27", "Only some tools · 10"]);
    expect(chips.reduce((sum, chip) => sum + Number(/(\d+)$/.exec(chip.textContent ?? "")![1]), 0)).toBe(37);
    // The tags reflect where the skills reached on disk.
    expect(openSkill("acpx").querySelector(".skills-tile-where")).toBeNull();
    expect(openSkill("acpx").closest("li")).toHaveAttribute("data-reach", "shared");
    expect(openSkill("acpx").querySelector(".skills-tile-tag")).toBeNull();
    expect(within(openSkill("harness-retro")).getByRole("img", { name: "Only in Claude Code" })).toBeInTheDocument();
    expect(within(openSkill("orca-cli")).getByRole("img", { name: "Only in Claude Code and Codex" })).toBeInTheDocument();
    expect(within(openSkill("orchestration")).getByRole("img", { name: "Only in Codex" })).toBeInTheDocument();
    // A skill that also has a page is listed once and counted once.
    expect(screen.getAllByText("handoff")).toHaveLength(1);
  });

  it("UX-SKILL-42: choosing a tool shows its local, shared and delivered skills without changing the total", async () => {
    mount();
    const all = await screen.findByRole("button", { name: "All · 39", pressed: true });
    await userEvent.click(skillTiles().getByRole("button", { name: "Tools" }));
    const codex = skillTiles().getByRole("button", { name: /^Codex · \d+$/, pressed: false });
    await userEvent.click(codex);
    expect(codex).toHaveAttribute("aria-pressed", "true");
    // A tool narrows the tiles; the first row still says All places.
    const allTools = skillTiles().getByRole("button", { name: "All tools" });
    expect(allTools).toHaveAttribute("aria-pressed", "false");
    expect(all).toHaveAttribute("aria-pressed", "true");
    for (const name of ["acpx", "orca-cli", "orchestration"]) {
      expect(openSkill(name)).toBeVisible();
    }
    expect(skillTiles().queryByRole("button", { name: "Open harness-retro" })).toBeNull();
    expect(skillTiles().queryByText("last30days")).toBeNull();
    const claude = skillTiles().getByRole("button", { name: /^Claude Code · \d+$/, pressed: false });
    await userEvent.click(claude);
    expect(codex).toHaveAttribute("aria-pressed", "false");
    expect(claude).toHaveAttribute("aria-pressed", "true");
    expect(openSkill("orca-cli")).toBeVisible();
    expect(skillTiles().getByText("last30days")).toBeVisible();
    expect(skillTiles().queryByRole("button", { name: "Open orchestration" })).toBeNull();
    expect(all).toHaveAccessibleName("All · 39");
    await userEvent.click(allTools);
    expect(allTools).toHaveAttribute("aria-pressed", "true");
    expect(skillTiles().getAllByRole("listitem")).toHaveLength(39);
    // Shared leaves out what Wenlan does not hold yet, what no tool's folder has and what only some tools have.
    const everywhere = skillTiles().getByRole("button", { name: /^Shared · \d+$/ });
    await userEvent.click(everywhere);
    expect(everywhere).toHaveAttribute("aria-pressed", "true");
    expect(all).toHaveAttribute("aria-pressed", "false");
    const shown = skillTiles().getAllByRole("listitem");
    expect(shown).toHaveLength(Number(/(\d+)$/.exec(everywhere.textContent ?? "")![1]));
    expect(shown.every((tile) => tile.getAttribute("data-reach") === "shared")).toBe(true);
    expect(skillTiles().queryByText("last30days")).toBeNull();
    // Only some tools shows the tiles that carry tool logos, a local skill among them.
    const some = skillTiles().getByRole("button", { name: /^Only some tools · \d+$/ });
    await userEvent.click(some);
    expect(some).toHaveAttribute("aria-pressed", "true");
    const limited = skillTiles().getAllByRole("listitem");
    const count = (chip: HTMLElement) => Number(/(\d+)$/.exec(chip.textContent ?? "")![1]);
    expect(limited).toHaveLength(count(some));
    expect(limited.every((tile) => tile.getAttribute("data-reach") === "some" && !tile.querySelector(".skills-tile-where"))).toBe(true);
    expect(skillTiles().getByText("last30days")).toBeVisible();
    // The chips together never count more than All.
    const spaces = within(skillTiles().getByRole("group", { name: "Filter by where it applies" })).getAllByRole("button")
      .filter((chip) => !/^(All|Shared|Only some tools|Tools)\b/.test(chip.textContent ?? "")).reduce((sum, chip) => sum + count(chip), 0);
    expect(count(everywhere) + count(some) + spaces).toBeLessThanOrEqual(39);
    await userEvent.click(all);
    expect(skillTiles().getAllByRole("listitem")).toHaveLength(39);
  });

  it("UX-SKILL-42: the search narrows the tiles by name and description as you type, with the chosen tool, and Escape clears it", async () => {
    mount();
    await screen.findByRole("button", { name: "All · 39" });
    const box = screen.getByRole("searchbox", { name: "Search skills" });
    expect(box.closest(".directory-header")).toBeTruthy();
    await userEvent.type(box, "ORCA");
    expect(skillTiles().getAllByRole("listitem")).toHaveLength(1);
    expect(openSkill("orca-cli")).toBeVisible();
    // The chips still count all the skills the person has.
    expect(skillTiles().getByRole("button", { name: "All · 39" })).toBeVisible();
    await userEvent.clear(box);
    // A description matches too, and every word must be there.
    await userEvent.type(box, "production web");
    expect(openSkill("frontend-design")).toBeVisible();
    expect(skillTiles().getAllByRole("listitem")).toHaveLength(1);
    await userEvent.clear(box);
    await userEvent.type(box, "zzz");
    expect(skillTiles().queryAllByRole("listitem")).toHaveLength(0);
    expect(skillTiles().getByRole("status")).toHaveTextContent("No skill matches “zzz”.");
    await userEvent.keyboard("{Escape}");
    expect(box).toHaveValue("");
    expect(skillTiles().getAllByRole("listitem")).toHaveLength(39);
    await userEvent.type(box, "harness-retro");
    expect(openSkill("harness-retro")).toBeVisible();
    await userEvent.clear(box);
    // With a tool chosen, the search stays inside that tool's skills.
    await userEvent.click(skillTiles().getByRole("button", { name: "Tools" }));
    await userEvent.click(skillTiles().getByRole("button", { name: /^Codex · \d+$/ }));
    await userEvent.type(box, "harness-retro");
    expect(skillTiles().queryByRole("button", { name: "Open harness-retro" })).toBeNull();
  });

  it("UX-SKILL-42: the search narrows the cards that need you too, and a search with no match offers Clear search", async () => {
    mount();
    await needList();
    const allTitles = () => [...document.querySelectorAll(".rules-need-title")].map((title) => title.textContent);
    const before = allTitles();
    expect(before).toContain("New skill: Ship");
    const box = screen.getByRole("searchbox", { name: "Search skills" });
    expect(box.closest(".directory-header")).toBeTruthy();
    await userEvent.type(box, "ship");
    await waitFor(() => expect(allTitles()).toEqual(["New skill: Ship"]));
    // A new skill has no tile yet, so its card is the match: no "No skill matches" line.
    expect(skillTiles().queryByText(/No skill matches/)).toBeNull();
    // A tile the search keeps keeps its card, so "Needs your answer" still opens it.
    await userEvent.clear(box);
    await userEvent.type(box, "harness-retro");
    await waitFor(() => expect(allTitles()).toEqual(["Claude Code changed the skill Harness retro"]));
    expect(openSkill("harness-retro")).toBeVisible();
    await userEvent.clear(box);
    await userEvent.type(box, "zzz");
    await waitFor(() => expect(allTitles()).toEqual([]));
    const none = skillTiles().getByRole("status");
    expect(none).toHaveTextContent("No skill matches “zzz”.");
    await userEvent.click(within(none).getByRole("button", { name: "Clear search" }));
    expect(box).toHaveValue("");
    expect(skillTiles().getAllByRole("listitem")).toHaveLength(39);
    await waitFor(() => expect(allTitles()).toEqual(before));
  });

  it("UX-SKILL-42: a command the tool deleted says so, and its answers are remove or put back", async () => {
    mount();
    const list = await needList();
    const row = rowOf(list, "item:owner-standup");
    expect(row).toHaveTextContent("Remove it from all tools, from Claude Code only, or put it back.");
    await userEvent.click(within(row).getByRole("button", { name: "Review" }));
    const card = await within(row).findByRole("article");
    expect(card).toHaveTextContent("This file is missing from Claude Code. Your other tools still have it.");
    expect(card).not.toHaveTextContent(/A command or agent changed|No puts/);
    expect(within(card).getAllByRole("button").filter((button) => !["Plain", "Exact"].includes(button.textContent ?? "")).map((button) => button.textContent))
      .toEqual(["Remove from all tools", "Remove from Claude Code only", "Put it back"]);
  });

  it("UX-SKILL-44: a command only its tool had is reported, with keep removed or put back and no push", async () => {
    // The real shape: harness-retro, which only Claude Code ever had, deleted by a harness sync.
    const fixture = createOwnerRulesFixture();
    mount(async (command, args, web) => {
      const result = await fixture(command, args, web);
      if (command !== "rules_setup_review_list") return result;
      const list = result as RulesReviewList;
      return { ...list, items: list.items.map((item) => item.id !== "owner-standup" || item.kind !== "tool_edit" ? item
        : { ...item, answers: ["tool_only", "revert"], card: { ...item.card, only_in_its_tool: item.card.files } }) };
    });
    const list = await needList();
    const row = rowOf(list, "item:owner-standup");
    expect(row).toHaveTextContent("The command Standup is missing from Claude Code");
    expect(row).toHaveTextContent("Only Claude Code had it. Keep it removed, or put it back.");
    await userEvent.click(within(row).getByRole("button", { name: "Review" }));
    const card = await within(row).findByRole("article");
    expect(card).toHaveTextContent("This file is missing from Claude Code. No other tool had it. Wenlan kept a copy, so you can put it back.");
    expect(card).not.toHaveTextContent("Your other tools still have it");
    const buttons = within(card).getAllByRole("button").filter((button) => !["Plain", "Exact"].includes(button.textContent ?? ""));
    expect(buttons.map((button) => button.textContent)).toEqual(["Keep it removed", "Put it back"]);
    // Neither answer is pushed as the main one.
    expect(buttons.some((button) => button.className.includes("primary"))).toBe(false);
  });

  it("UX-SKILL-42: a cut of a file's first lines is a change, not a deletion: only the daemon's flag says deleted", () => {
    const file = ".claude/commands/standup.md";
    const review: RulesReviewList = { items: [], review_tools: { [file]: { id: "claude-code", name: "Claude Code" } } } as unknown as RulesReviewList;
    // The daemon's diffs carry no context lines, so a cut of the first three lines looks like this.
    const card: PullbackCard = { id: "cut", kind: "conflict", files: [file], reason: "", reason_code: "personal_file_edit",
      diff: "--- standup.md\n+++ standup.md\n@@ -1,3 +0,0 @@\n-# Standup\n-\n-Say what changed.\n" };
    const item = (edit: PullbackCard): RulesReviewItem => ({ id: edit.id, kind: "tool_edit", answers: ["tool_only", "all_tools", "revert"], card: edit });
    expect(reviewItemTitles(i18n.t, item(card), review)[0]).toBe("Claude Code changed the command Standup");
    expect(reviewItemTitles(i18n.t, item({ ...card, removed: [file] }), review)[0]).toBe("The command Standup is missing from Claude Code");
  });

  it("UX-SKILL-42: Rules keeps its own pill and none of the skill rows", async () => {
    mount(createOwnerRulesFixture(), "rules");
    const list = await screen.findByRole("region", { name: "To review" });
    await waitFor(() => expect(list.querySelector('[data-row="spaces"]')).not.toBeNull());
    // A tool's edit of a command (Claude Code deleted Standup) is answered on Skills too.
    expect(list).not.toHaveTextContent(/skill|Ship|new version|aren’t in Wenlan|Standup|command/);
    expect(screen.getByRole("button", { name: "Used by 8 tools · 4 need you" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: the list is sorted by name and never reorders after an answer", async () => {
    mount();
    await needList();
    await screen.findByRole("button", { name: "All · 39", pressed: true });
    const names = () => skillTiles().getAllByRole("listitem").map((item) => item.getAttribute("data-skill"));
    const before = names();
    expect(before.slice(0, 4)).toEqual(["acpx", "brainstorming", "changelog", "code-review"]);
    expect(before).toEqual([...before].sort((a, b) => (a ?? "").localeCompare(b ?? "")));
    const row = await updates();
    await userEvent.click(within(row).getByRole("button", { name: "Skip this version of acpx" }));
    await waitFor(() => expect(line(row, "acpx")).toBeNull());
    expect(names()).toEqual(before);
  });
});

describe("UX-SKILL-42, UX-SKILL-41: new versions on the Skills page", () => {
  it("UX-SKILL-42: one line per skill; only a skill Wenlan can download offers See changes and Update, and nothing downloads before a press", async () => {
    mount();
    const row = await updates();
    expect(line(row, "orca-cli")).toHaveTextContent("orca-cliv1.6.0");
    // A commit id is never shown: the line is the name alone.
    expect(line(row, "orchestration")).not.toHaveTextContent("9c41e07");
    expect(shortVersion("9c41e07d2b5a8f31")).toBe("9c41e07");
    expect(within(line(row, "acpx")!).getAllByRole("button").map((button) => button.textContent)).toEqual(["Skip"]);
    // Update all says how many it covers: acpx is not one of them.
    expect(within(line(row, "orca-cli")!).getAllByRole("button").map((button) => button.textContent)).toEqual(["See changes", "Update", "Skip"]);
    expect(within(row).getByRole("button", { name: "Update both" })).toBeInTheDocument();
    expect(calls("rules_setup_update_plan")).toHaveLength(0);
  });

  it("UX-SKILL-43: an automatic update is on its tile and Undo restores it", async () => {
    const fixture = createOwnerRulesFixture();
    mount(async (command, args, web) => {
      const result = await fixture(command, args, web);
      if (command !== "rules_setup_review_list") return result;
      const list = result as RulesReviewList;
      return { ...list, updated: (list.updated ?? []).map((line) => ({ ...line, name: line.name === "verify-agent-harness" ? "brainstorming" : "changelog", at: Date.now() / 1000 })), sent: (list.sent ?? []).map((line) => ({ ...line, at: Date.now() / 1000 })) };
    });
    await needList();
    const tile = await waitFor(() => {
      const found = document.querySelector<HTMLElement>('[data-updated="brainstorming"]');
      if (!found) throw new Error("no updated tile");
      return found;
    });
    expect(tile).toHaveTextContent("Updated today");
    await userEvent.click(within(tile).getByRole("button", { name: "Undo the update of brainstorming" }));
    await waitFor(() => expect(calls("rules_setup_undo_update")).toEqual([["rules_setup_undo_update", { id: "owner-updated-verify" }]]));
    expect(await screen.findByText("Put brainstorming back. This version is skipped.")).toBeInTheDocument();
  });

  it("UX-SKILL-44: a sent edit can be undone from its tile", async () => {
    mount();
    await needList();
    const tile = await waitFor(() => {
      const found = document.querySelector<HTMLElement>('[data-updated="weekly-report"]');
      if (!found) throw new Error("no sent tile");
      return found;
    });
    await userEvent.click(within(tile).getByRole("button", { name: "Undo sending weekly-report to the other tools" }));
    await waitFor(() => expect(calls("rules_setup_undo_update")).toEqual([["rules_setup_undo_update", { id: "sent:owner-review" }]]));
    expect(await screen.findByText("The other tools have the earlier weekly-report again. Your change stays in Codex.")).toBeInTheDocument();
  });

  it("UX-SKILL-50: an AI tool's save sent on by itself is on its tile and Undo restores it", async () => {
    const fixture = createOwnerRulesFixture();
    mount(async (command, args, web) => {
      const result = await fixture(command, args, web);
      if (command !== "rules_setup_review_list") return result;
      const list = result as RulesReviewList;
      return { ...list, sent: (list.sent ?? []).map((line) => ({ ...line, tool: "", from_ai_tool: true, at: Date.now() / 1000 })) };
    });
    await needList();
    const tile = await waitFor(() => {
      const found = document.querySelector<HTMLElement>('[data-updated="weekly-report"]');
      if (!found) throw new Error("no sent tile");
      return found;
    });
    // The same display name as its card, never the slug (UX-SKILL-50).
    expect(tile).toHaveTextContent("Weekly report updated");
    expect(tile).not.toHaveTextContent("weekly-report");
    await userEvent.click(within(tile).getByRole("button", { name: "Undo the AI tool's change to Weekly report" }));
    await waitFor(() => expect(calls("rules_setup_undo_update")).toEqual([["rules_setup_undo_update", { id: "sent:owner-review" }]]));
    expect(await screen.findByText("The earlier Weekly report is back in your tools. If an AI tool saves this text again, Wenlan will ask you first.")).toBeInTheDocument();
  });

  it.each([true, false])("UX-SKILL-42: a permission change for every listed tool is explicit only when the lists match (%s)", async all => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      const value = await owner(command, args, clear);
      if (command !== "rules_setup_skill_review") return value;
      return { status: "review_preview", delivery: { token: "preview", blocked: [], files: [
        { path: ".cursor/skills/ship/SKILL.md", before: { permissions: "755" }, after: { permissions: "644" } },
        { path: ".copilot/skills/ship/SKILL.md", before: { permissions: all ? "755" : "644" }, after: { permissions: "644" } },
      ] } };
    });
    const row = (await screen.findByText("New skill: Ship")).closest("li")!;
    expect(await within(row).findByText(all ? "Changes file permissions in each listed tool" : "Changes file permissions in Cursor")).toBeVisible();
    expect(row).toHaveTextContent("GitHub Copilot");
    if (all) expect(row.textContent?.match(/Cursor/g)).toHaveLength(1);
  });

  it("UX-SKILL-42: a conflicting copy names the source once and identifies the older share", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      const value = await owner(command, args, clear);
      if (command === "rules_setup_held_skills") return { ...value as object, autoShared: [
        { name: "hooks-setup", tools: ["Claude Code", "Codex"], onlyTool: "Claude Code", complete: true },
      ] };
      if (command !== "rules_setup_review_list") return value;
      const list = value as RulesReviewList;
      return { ...list, items: list.items.map(item => item.id === "owner-ship" && item.kind === "skill_proposal"
        ? { ...item, proposal: { ...item.proposal, name: "hooks-setup", changes: { removed: [] } } } : item) };
    });
    const row = (await screen.findByText(/Claude Code’s copy differs/)).closest("li")!;
    expect(within(row).queryByText("From Claude Code.")).toBeNull();
    const tile = openSkill("hooks-setup").closest("li")!;
    expect(within(tile).getByRole("status")).toHaveTextContent("Shared earlier");
    expect(within(tile).getByRole("button", { name: "Undo: hooks-setup" })).toBeEnabled();
  });

  it("UX-SKILL-42: a waiting tile opens and focuses its review row", async () => {
    mount();
    const list = await needList();
    const button = await screen.findByRole("button", { name: "orca-cli needs your answer" });
    await userEvent.click(button);
    const row = rowOf(list, "updates");
    expect(row).toHaveFocus();
    expect(line(row, "orca-cli")).toBeVisible();
  });

  it("UX-SKILL-44: a sent command keeps Undo even when a skill has the same name", async () => {
    const fixture = createOwnerRulesFixture();
    mount(async (command, args, web) => {
      const result = await fixture(command, args, web);
      if (command !== "rules_setup_review_list") return result;
      const list = result as RulesReviewList;
      return { ...list, updated: [], sent: (list.sent ?? []).map((entry) => ({ ...entry, name: "brainstorming", at: Date.now() / 1000 - 86400 * 2, changes: { count: 1 } })) };
    });
    await needList();
    const tile = await screen.findByRole("button", { name: "Undo sending brainstorming to the other tools" });
    expect(tile.parentElement).toHaveTextContent("Updated 2 days ago");
    // The line over the tiles is for the day of the edit only.
    expect(document.querySelector(".skills-updated")).toBeNull();
    await userEvent.click(tile);
    await waitFor(() => expect(calls("rules_setup_undo_update")).toEqual([["rules_setup_undo_update", { id: "sent:owner-review" }]]));
  });

  it("UX-SKILL-42: Update first asks the plan's one question with what can run, and only the next press takes it with its token", async () => {
    mount();
    const row = await updates();
    const orca = line(row, "orca-cli")!;
    await userEvent.click(within(orca).getByRole("button", { name: "Update orca-cli" }));
    expect(await within(orca).findByText("Update orca-cli from v1.4.0 to v1.6.0 in 8 tools?")).toBeInTheDocument();
    expect(orca).toHaveTextContent("orca-batch.sh can run on your computer.");
    expect(calls("rules_setup_update_plan")).toEqual([["rules_setup_update_plan", { id: "owner-update-orca" }]]);
    expect(calls("rules_setup_take_update")).toHaveLength(0);
    await userEvent.click(within(orca).getByRole("button", { name: "Update orca-cli" }));
    await waitFor(() => expect(calls("rules_setup_take_update")).toEqual([["rules_setup_take_update", { id: "owner-update-orca", token: "owner-update-orca-token" }]]));
    // The answered line goes at once and the row counts what is left.
    await waitFor(() => expect(line(row, "orca-cli")).toBeNull());
    expect(await screen.findByText("Updated orca-cli to v1.6.0.")).toBeInTheDocument();
    expect(row).toHaveTextContent("2 skills have new versions");
  });

  it("UX-SKILL-42: a version that is a commit id reads Update name to its newest version, never the id, and See changes names each file and what can run", async () => {
    mount();
    const row = await updates();
    const orchestration = line(row, "orchestration")!;
    await userEvent.click(within(orchestration).getByRole("button", { name: "See changes in orchestration" }));
    expect(await within(orchestration).findByText("Update orchestration to its newest version in 8 tools?")).toBeInTheDocument();
    expect(orchestration).not.toHaveTextContent("9c41e07");
    expect(within(orchestration).getAllByRole("heading", { level: 3 }).map((heading) => heading.textContent?.trim()))
      .toEqual(["Changes", "Adds"]);
    const view = within(orchestration).getByRole("group", { name: "How to show changes" });
    await userEvent.click(within(view).getByRole("button", { name: "Exact" }));
    expect(within(orchestration).getAllByRole("heading", { level: 3 }).map((heading) => heading.textContent?.trim()))
      .toEqual(["Changes SKILL.md", "Adds patterns.md"]);
    expect(orchestration).toHaveTextContent("Nothing in it can run.");
    expect(orchestration).toHaveTextContent("Split the work into steps a helper can finish alone.");
    const orca = line(row, "orca-cli")!;
    await userEvent.click(within(orca).getByRole("button", { name: "See changes in orca-cli" }));
    expect(await within(orca).findByRole("heading", { level: 3, name: "Adds orca-batch.sh · can run" })).toBeInTheDocument();
    expect(calls("rules_setup_take_update")).toHaveLength(0);
  });

  it("UX-SKILL-42: a refused update says the daemon's sentence and keeps its line", async () => {
    const owner = createOwnerRulesFixture();
    mount((command, args, clear) => {
      if (command === "rules_setup_take_update") throw new Error(CONFLICT);
      return owner(command, args, clear);
    });
    const row = await updates();
    const orca = line(row, "orca-cli")!;
    await userEvent.click(within(orca).getByRole("button", { name: "Update orca-cli" }));
    await within(orca).findByText("Update orca-cli from v1.4.0 to v1.6.0 in 8 tools?");
    await userEvent.click(within(orca).getByRole("button", { name: "Update orca-cli" }));
    expect(await within(orca).findByRole("alert")).toHaveTextContent("Claude Code changed its copy of this skill. Answer that first; nothing was updated.");
    expect(line(row, "orca-cli")).not.toBeNull();
    expect(row).toHaveTextContent("3 skills have new versions");
  });

  it("UX-SKILL-42: Skip leaves that version out, and the row goes when no line is left", async () => {
    mount();
    const row = await updates();
    const list = screen.getByRole("region", { name: "To review" });
    for (const name of ["acpx", "orca-cli", "orchestration"]) {
      await userEvent.click(within(line(row, name)!).getByRole("button", { name: `Skip this version of ${name}` }));
      await waitFor(() => expect(list.querySelector(`[data-update="${name}"]`)).toBeNull());
    }
    expect(calls("rules_setup_dismiss_update").map(([, args]) => args)).toEqual([
      { id: "owner-update-acpx" }, { id: "owner-update-orca" }, { id: "owner-update-orchestration" },
    ]);
    await waitFor(() => expect(list.querySelector('[data-row="updates"]')).toBeNull());
    expect(calls("rules_setup_update_plan")).toHaveLength(0);
  });

  it.each([
    ["zh-Hant", "略過", "略過 acpx 這個版本"],
    ["zh-Hans", "略过", "略过 acpx 这个版本"],
  ] as const)("UX-SKILL-42: Skip reads %s as %s, never 忽略, on its button and its explanation", async (locale, word, label) => {
    await i18n.changeLanguage(locale);
    mount();
    const row = await updates();
    const skip = within(line(row, "acpx")!).getByRole("button", { name: label });
    expect(skip).toHaveTextContent(word);
    expect(i18n.t("rulesSetup.dismissUpdateExplanation")).toContain(word);
    expect(row).not.toHaveTextContent("忽略");
  });

  it("UX-SKILL-42: Update all first asks one question with each skill's versions and what can run, and takes nothing before its yes", async () => {
    mount();
    const row = await updates();
    await userEvent.click(within(row).getByRole("button", { name: "Update both" }));
    const asked = await within(row).findByRole("group", { name: "Update all" });
    expect(within(asked).getByText("Update 2 skills in 8 tools?")).toBeInTheDocument();
    expect([...asked.querySelectorAll(".rules-need-update-line")].map((item) => item.textContent)).toEqual([
      "Update 2 skills in 8 tools?", "orca-cli · v1.4.0 → v1.6.0", "orchestration → newest version",
    ]);
    expect(asked).toHaveTextContent("orca-batch.sh can run on your computer.");
    expect(calls("rules_setup_update_plan").map(([, args]) => args)).toEqual([{ id: "owner-update-orca" }, { id: "owner-update-orchestration" }]);
    expect(calls("rules_setup_take_update")).toHaveLength(0);
    // Each skill's files are behind its See changes.
    expect(asked.querySelector(".rules-need-update-files")).toBeNull();
    await userEvent.click(within(asked).getByRole("button", { name: "See changes in orca-cli" }));
    expect(within(asked).getByRole("heading", { level: 3, name: "Adds · can run" })).toBeInTheDocument();
    const view = within(asked).getByRole("group", { name: "How to show changes" });
    await userEvent.click(within(view).getByRole("button", { name: "Exact" }));
    expect(within(asked).getByRole("heading", { level: 3, name: "Adds orca-batch.sh · can run" })).toBeInTheDocument();
    // The yes takes exactly the plans shown, with their tokens.
    await userEvent.click(within(asked).getByRole("button", { name: "Update both" }));
    await waitFor(() => expect(calls("rules_setup_take_update").map(([, args]) => args)).toEqual([
      { id: "owner-update-orca", token: "owner-update-orca-token" }, { id: "owner-update-orchestration", token: "owner-update-orchestration-token" },
    ]));
    expect(await screen.findByText("Updated 2 skills.")).toBeInTheDocument();
    expect(calls("rules_setup_update_plan")).toHaveLength(2);
  });

  it("UX-SKILL-42: Cancel leaves Update all's question with nothing taken", async () => {
    mount();
    const row = await updates();
    await userEvent.click(within(row).getByRole("button", { name: "Update both" }));
    const asked = await within(row).findByRole("group", { name: "Update all" });
    await userEvent.click(within(asked).getByRole("button", { name: "Cancel" }));
    expect(within(row).queryByRole("group", { name: "Update all" })).toBeNull();
    expect(within(row).getByRole("button", { name: "Update both" })).toBeInTheDocument();
    expect(calls("rules_setup_take_update")).toHaveLength(0);
  });

  it("UX-SKILL-42: a version that can't be fetched is left out of Update all and named", async () => {
    const owner = createOwnerRulesFixture();
    mount((command, args, clear) => {
      if (command === "rules_setup_update_plan" && args?.id === "owner-update-orchestration") throw new Error("network down");
      return owner(command, args, clear);
    });
    const row = await updates();
    await userEvent.click(within(row).getByRole("button", { name: "Update both" }));
    const asked = await within(row).findByRole("group", { name: "Update all" });
    expect(within(asked).getByText("Update 1 skill in 8 tools?")).toBeInTheDocument();
    expect(within(asked).getByRole("alert")).toHaveTextContent("Couldn’t get orchestration’s new version, so it’s left out.");
    await userEvent.click(within(asked).getByRole("button", { name: "Update 1" }));
    await waitFor(() => expect(calls("rules_setup_take_update").map(([, args]) => args)).toEqual([{ id: "owner-update-orca", token: "owner-update-orca-token" }]));
  });

  it("UX-SKILL-42: Update all leaves a line busy with its own Update to it, so no skill is sent twice", async () => {
    const owner = createOwnerRulesFixture();
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => { release = resolve; });
    mount(owner);
    mock.mockImplementation(async (command, args) => {
      const request = args as Record<string, unknown> | undefined;
      if (command === "rules_setup_update_plan" && request?.id === "owner-update-orca") await gate;
      return owner(command, request, false);
    });
    const row = await updates();
    await userEvent.click(within(line(row, "orca-cli")!).getByRole("button", { name: "Update orca-cli" }));
    await within(line(row, "orca-cli")!).findByText("Getting the new version…");
    // orca-cli is busy getting its own plan: Update all covers only orchestration.
    await userEvent.click(within(row).getByRole("button", { name: "Update 1" }));
    const asked = await within(row).findByRole("group", { name: "Update all" });
    expect(within(asked).getByText("Update 1 skill in 8 tools?")).toBeInTheDocument();
    expect(asked).not.toHaveTextContent("orca-cli");
    release();
    await within(line(row, "orca-cli")!).findByText("Update orca-cli from v1.4.0 to v1.6.0 in 8 tools?");
    await userEvent.click(within(asked).getByRole("button", { name: "Update 1" }));
    await waitFor(() => expect(calls("rules_setup_take_update").map(([, args]) => args)).toEqual([{ id: "owner-update-orchestration", token: "owner-update-orchestration-token" }]));
  });

  it("UX-SKILL-42: Update all takes one at a time, says which it is on, and a partial run keeps the lines that failed until they are answered", async () => {
    const owner = createOwnerRulesFixture();
    let release: () => void = () => {};
    const gate = new Promise<void>((resolve) => { release = resolve; });
    mount(owner);
    mock.mockImplementation(async (command, args) => {
      const request = args as Record<string, unknown> | undefined;
      if (command === "rules_setup_take_update" && request?.id === "owner-update-orca") await gate;
      if (command === "rules_setup_take_update" && request?.id === "owner-update-orchestration") throw new Error(CONFLICT);
      return owner(command, request, false);
    });
    const row = await updates();
    await userEvent.click(within(row).getByRole("button", { name: "Update both" }));
    const asked = await within(row).findByRole("group", { name: "Update all" });
    await userEvent.click(within(asked).getByRole("button", { name: "Update both" }));
    expect(await within(row).findByText("Updating 1 of 2…")).toBeInTheDocument();
    release();
    expect(await within(row).findByText("Updated 1 of 2 skills.")).toBeInTheDocument();
    await waitFor(() => expect(line(row, "orca-cli")).toBeNull());
    expect(line(row, "orchestration")).toHaveTextContent("Claude Code changed its copy of this skill.");
    expect(line(row, "acpx")).not.toBeNull();
    expect(calls("rules_setup_take_update")).toHaveLength(2);
    // Answering the line that failed by hand takes the note away.
    await userEvent.click(within(line(row, "orchestration")!).getByRole("button", { name: "Skip this version of orchestration" }));
    await waitFor(() => expect(within(row).queryByText("Updated 1 of 2 skills.")).toBeNull());
  });
});

describe("UX-SKILL-42: skills on this computer and a skill opened in place", () => {
  const localLine = async (name: string) => {
    await needList();
    return await waitFor(() => {
      const found = document.querySelector<HTMLElement>(`li[data-local][data-skill="${name}"]`);
      if (!found) throw new Error(`no line ${name}`);
      return found;
    });
  };

  it("UX-SKILL-42: a local skill names its tool, asks nothing, and one press gives it to every tool", async () => {
    mount();
    const row = await localLine("last30days");
    // Wenlan does not hold it yet, so its tile does not say where it applies.
    expect(row.querySelector(".skills-tile-where")).toBeNull();
    expect(within(row).getByRole("img", { name: "Only in Claude Code" })).toBeInTheDocument();
    expect(await needList()).not.toHaveTextContent(/last30days/i);
    expect(within(row).queryByRole("button", { name: "last30days needs your answer" })).toBeNull();
    await userEvent.click(within(row).getByRole("button", { name: "Use last30days in all tools" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("skills_import_local", { names: ["last30days"] }));
    // It says what the press did, and the skill moves to where it now is.
    expect(await screen.findByText("last30days is now in every AI tool.")).toBeInTheDocument();
    expect(document.querySelector('li[data-local][data-skill="last30days"]')).toBeNull();
    expect(openSkill("last30days").querySelector(".skills-tile-tag")).toBeNull();
    expect(skillTiles().getByRole("button", { name: "All · 39", pressed: true })).toBeInTheDocument();
  });

  it("UX-SKILL-42: a held skill only one tool has offers the same press, and one waiting for an answer does not", async () => {
    mount();
    await localLine("last30days");
    const tile = (name: string) => openSkill(name).closest("li") as HTMLElement;
    // Kept in Codex only (a real setup: 32 of 38 skills sit in one tool).
    expect(within(openSkill("codex-review")).getByRole("img", { name: "Only in Codex" })).toBeInTheDocument();
    // A skill in every tool, in two tools, or with a card waiting has no press.
    for (const name of ["verify-agent-handoffs", "harness-retro", "changelog"]) {
      expect(within(tile(name)).queryByRole("button", { name: `Use ${name} in all tools` })).toBeNull();
    }
    await userEvent.click(within(tile("codex-review")).getByRole("button", { name: "Use codex-review in all tools" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("skills_import_local", { names: ["codex-review"] }));
    expect(await screen.findByText("codex-review is now in every AI tool.")).toBeInTheDocument();
    await waitFor(() => expect(openSkill("codex-review").querySelector(".skills-tile-tag")).toBeNull());
    expect(within(tile("codex-review")).queryByRole("button", { name: "Use codex-review in all tools" })).toBeNull();
    // Still one tile, still counted once.
    expect(skillTiles().getByRole("button", { name: "All · 39" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: when a held skill cannot be copied, its tile says Wenlan's reason and keeps the press", async () => {
    const owner = createOwnerRulesFixture();
    const reason = "codex-review stays where it is: it changed since the last sync. Run `wenlan rules status --sync` first";
    mount(async (command, args, clear) => command === "skills_import_local" ? { imported: [], failed: [["codex-review", reason]] } : owner(command, args, clear));
    await localLine("last30days");
    const tile = openSkill("codex-review").closest("li") as HTMLElement;
    await userEvent.click(within(tile).getByRole("button", { name: "Use codex-review in all tools" }));
    expect(await within(tile).findByRole("alert")).toHaveTextContent(reason);
    expect(within(tile).getByRole("button", { name: "Use codex-review in all tools" })).toBeEnabled();
    expect(within(openSkill("codex-review")).getByRole("img", { name: "Only in Codex" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: a skill saved for one tool has no Use in all tools on its tile", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[] };
      return { ...held, skills: held.skills.map((skill) => skill.name === "hooks-setup" ? { ...skill, store: "saved" } : skill) };
    });
    await localLine("last30days");
    expect(within(openSkill("hooks-setup")).getByRole("img", { name: "Only in Claude Code" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Use hooks-setup in all tools" })).toBeNull();
    expect(screen.getByRole("button", { name: "Use subagent-design in all tools" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: the press says which tools got the skill when not every tool did, and is not offered while Wenlan can't deliver", async () => {
    const owner = createOwnerRulesFixture();
    let taken = false;
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command === "skills_import_local") taken = true;
      if (command === "rules_setup_held_skills" && taken) {
        const held = answer as { skills: object[] };
        return { ...held, skills: held.skills.map((skill) => (skill as { name: string }).name === "last30days" ? { ...skill, delivered: ["claudecode", "codexcli"] } : skill) };
      }
      return answer;
    });
    const row = await localLine("last30days");
    await userEvent.click(within(row).getByRole("button", { name: "Use last30days in all tools" }));
    expect(await screen.findByText("last30days is now in Claude Code and Codex.")).toBeInTheDocument();
    cleanup();
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      return command === "rules_setup_status" ? { ...(answer as object), adopted: false } : answer;
    });
    const quiet = await waitFor(() => {
      const found = document.querySelector<HTMLElement>('li[data-local][data-skill="remotion-best-practices"]');
      if (!found) throw new Error("no line");
      return found;
    });
    // The tile still opens as a tab; only the press is not offered.
    expect(within(quiet).queryByRole("button", { name: /^Use .* in all tools$/ })).toBeNull();
    expect(within(quiet).getByRole("button", { name: "Open remotion-best-practices" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: when Wenlan cannot see the tools' folders, the press says only that the skill is in Wenlan", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      return command === "rules_setup_held_skills" ? { ...(answer as object), tools: [] } : answer;
    });
    const row = await localLine("last30days");
    await userEvent.click(within(row).getByRole("button", { name: "Use last30days in all tools" }));
    expect(await screen.findByText("last30days is in Wenlan now.")).toBeInTheDocument();
    expect(screen.queryByText(/now in every AI tool/)).toBeNull();
  });

  it("UX-SKILL-12, UX-SKILL-42: a skill the scan says is too large has no button and says so on its line", async () => {
    const owner = createOwnerRulesFixture();
    mount(async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      return command === "skills_scan_local" ? (answer as { name: string }[]).map((skill) => skill.name === "last30days" ? { ...skill, tooLarge: true } : skill) : answer;
    });
    const row = await localLine("last30days");
    expect(row).toHaveTextContent(/Only in Claude Code · too large|Too large for Wenlan/);
    expect(within(row).queryByRole("button", { name: /^Use .* in all tools$/ })).toBeNull();
    expect(within(await localLine("remotion-best-practices")).getByRole("button", { name: "Use remotion-best-practices in all tools" })).toBeInTheDocument();
  });

  it("UX-SKILL-12, UX-SKILL-42: a skill refused for size says why and is not offered again; another refusal is named", async () => {
    const owner = createOwnerRulesFixture();
    mount((command, args, clear) => command === "skills_import_local" ? { imported: [], failed: [
      (args as { names: string[] }).names[0] === "last30days"
        ? ["last30days", "SKILL.md is too long to show in full (65536 characters at most), so Wenlan refuses this skill"]
        : ["remotion-best-practices", "something else went wrong"],
    ] } : owner(command, args, clear));
    const large = await localLine("last30days");
    await userEvent.click(within(large).getByRole("button", { name: "Use last30days in all tools" }));
    expect(await within(large).findByText("last30days is too large for Wenlan, so it stays only in this tool.")).toBeInTheDocument();
    expect(large).not.toHaveTextContent("65536");
    expect(within(large).queryByRole("button", { name: /^Use .* in all tools$/ })).toBeNull();
    const other = await localLine("remotion-best-practices");
    await userEvent.click(within(other).getByRole("button", { name: "Use remotion-best-practices in all tools" }));
    expect(await within(other).findByText("Couldn’t add remotion-best-practices to your other tools.")).toBeInTheDocument();
    expect(within(other).getByRole("button", { name: "Use remotion-best-practices in all tools" })).toBeInTheDocument();
  });

  it("UX-SKILL-13, UX-SKILL-42: a refused press says why in plain words", async () => {
    const owner = createOwnerRulesFixture();
    mount((command, args, clear) => {
      if (command === "skills_import_local") throw new Error("skills_need_the_person: only the person can install, take in or remove a skill. Ask them");
      return owner(command, args, clear);
    });
    const row = await localLine("last30days");
    await userEvent.click(within(row).getByRole("button", { name: "Use last30days in all tools" }));
    expect(await within(row).findByRole("alert")).toHaveTextContent("Couldn’t add it: Only you can install, take in or remove skills. Open Wenlan with wenlan open on this computer, then try again.");
  });

  it("UX-SKILL-42: pressing a skill tile asks to open it as a tab; the list opens no panel and no row", async () => {
    const handlers = mount();
    await needList();
    const tile = await screen.findByRole("button", { name: "Open orca-cli" });
    await userEvent.click(tile);
    expect(handlers.onOpenSkill).toHaveBeenCalledExactlyOnceWith("orca-cli");
    // Nothing opens beside or inside the list: no panel, no open state on the tile.
    expect(screen.queryByRole("region", { name: "orca-cli" })).toBeNull();
    expect(tile).not.toHaveAttribute("aria-expanded");
    expect(tile.closest("li")).not.toHaveAttribute("data-open");
    expect(document.querySelector(".skills-list-tiles .skills-list-expanded, .tile-panel")).toBeNull();
    expect(calls("rules_setup_read_held_skill")).toEqual([]);
  });

  it("UX-SKILL-50: the opened skill shows dated set-aside suggestions and read-only changes", async () => {
    const owner = createOwnerRulesFixture();
    mountTab("orca-cli", async (command, args, clear) => {
      const result = await owner(command, args, clear);
      if (command !== "rules_setup_read_held_skill") return result;
      return { ...(result as object), set_aside: { count: 2, at: 1797033600, newest: {
        id: "aside", name: "orca-cli", origin: { kind: "agent", agent: "Example" }, scope: { kind: "shared" },
        files: [{ path: "SKILL.md", text: "New suggestion", diff: "--- SKILL.md\n+++ SKILL.md\n@@ -1,1 +1,1 @@\n-old\n+New suggestion\n" }],
      } } };
    });
    expect(await screen.findByText(/2 suggestions were set aside on/)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "See changes" }));
    expect(screen.getByText(/New suggestion/)).toBeVisible();
    expect(screen.getByText("Would have been added")).toBeVisible();
    expect(screen.getByText("Would have been removed")).toBeVisible();
    expect(screen.queryByRole("button", { name: /accept|leave it out/i })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Hide changes" }));
    expect(screen.queryByText(/New suggestion/)).toBeNull();
    cleanup();
    mountTab("orca-cli", async (command, args, clear) => {
      const result = await owner(command, args, clear);
      return command === "rules_setup_read_held_skill" ? { ...(result as object), set_aside: { count: 1, at: 1797033600 } } : result;
    });
    expect(await screen.findByText(/tool’s suggestion was set aside on/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "See changes" })).toBeNull();
  });

  it("UX-SKILL-42: a skill opened as a tab shows what it does, where it applies and its text read as Markdown, laid out as a doc page", async () => {
    mountTab("orca-cli");
    const title = await screen.findByRole("heading", { level: 1, name: "orca-cli" });
    const tab = title.closest(".tile-tab") as HTMLElement;
    expect(title).toHaveClass("page-detail-title");
    expect(tab.querySelector(".reading-document-frame")).not.toBeNull();
    expect(tab).toHaveTextContent("Claude Code and Codex");
    expect(tab).toHaveTextContent("Use when the work calls for orca cli.");
    expect(tab).toHaveTextContent("Taken in from your AI tools.");
    // The text is Markdown read as elements, not a block of source.
    expect((await within(tab).findAllByRole("listitem"))[0]).toHaveTextContent("Read what the person asked.");
    // A first heading that only repeats the name is left out: the title says it once.
    expect(within(tab).getAllByRole("heading", { name: "orca-cli" })).toHaveLength(1);
    expect(tab.querySelector("pre")).toBeNull();
    expect(tab).not.toHaveTextContent(/^---|name: orca-cli|# orca-cli|\*\*/m);
    expect(tab).toHaveTextContent("It has 1 more file.");
    // A skill taken in from the tools has Remove too (UX-SKILL-42); nothing was downloaded to show it.
    expect(within(tab).getByRole("button", { name: "Remove" })).toBeInTheDocument();
    expect(calls("rules_setup_read_held_skill")).toEqual([["rules_setup_read_held_skill", { name: "orca-cli" }]]);
    // No panel: nothing to close. Opening it puts it under Recent (UX-FIND-4).
    expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
    expect(readRecentPlaces().map(({ kind, id }) => `${kind}:${id}`)).toEqual(["skill:orca-cli"]);
  });

  it("UX-SKILL-42: a skill opened as a tab that is no longer held says so once and offers the way back to the list", async () => {
    const { onBackToList } = mountTab("renamed-away");
    expect(await screen.findByText("This skill is no longer here.")).toBeInTheDocument();
    expect(calls("rules_setup_read_held_skill")).toEqual([]);
    await userEvent.click(screen.getByRole("button", { name: "Back to Skills" }));
    expect(onBackToList).toHaveBeenCalledOnce();
  });

  it("UX-FIND-8: a skill's address whose folder scan fails says it could not load, not that the skill is gone", async () => {
    const fixture = createOwnerRulesFixture();
    mountTab("renamed-away", (command, args, clear) => {
      if (command === "skills_scan_local") throw new Error("daemon unreachable");
      return fixture(command, args, clear);
    });
    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(screen.queryByText("This skill is no longer here.")).toBeNull();
  });

  it("UX-SKILL-42: an installed skill opens with the person's additions and Remove, which asks first", async () => {
    const owner = createOwnerRulesFixture();
    mountTab("frontend-design", (command, args, clear) => {
      if (command === "skills_remove_preview") throw new Error("This managed registry skill does not use a folder preflight.");
      return owner(command, args, clear);
    });
    const detail = (await screen.findByRole("heading", { level: 1, name: "frontend-design" })).closest(".tile-tab") as HTMLElement;
    expect(await within(detail).findByText("Installed from anthropics/skills.")).toBeInTheDocument();
    expect(within(detail).getByRole("textbox")).toBeInTheDocument();
    await userEvent.click(within(detail).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("skills_remove", { name: "frontend-design", shared: false }));
    expect(mock.mock.calls.some(([command]) => command === "skills_remove_preview")).toBe(false);
    expect(mock.mock.calls.some(([command]) => command === "skills_remove_preview")).toBe(false);
  });

  it("UX-SKILL-42: a taken-in skill's tab shows its additions box and Remove once, also after the actions above them change", async () => {
    const owner = createOwnerRulesFixture();
    let leftOut = false;
    mountTab("changelog", async (command, args, clear) => {
      const rows = await owner(command, args, clear);
      if (command === "skills_installed") return [...rows as unknown[], { name: "changelog", source: "local", skillId: "changelog", repoPath: "changelog", commit: "1", hash: "h", verdict: "pass", scope: { kind: "all" }, description: "", installedAt: 1, updatedAt: 1, additions: "" }];
      if (command === "rules_setup_held_skills" && leftOut) {
        const list = rows as { skills: { name: string }[] };
        return { ...list, skills: list.skills.map((skill) => skill.name === "changelog" ? { ...skill, shared: false, leftOut: ["codexcli"] } : skill) };
      }
      return rows;
    });
    const detail = (await screen.findByRole("heading", { level: 1, name: "changelog" })).closest(".tile-tab") as HTMLElement;
    await within(detail).findByRole("textbox");
    // Use in all tools appears above the additions, as when the person removes a copy by hand.
    leftOut = true;
    focusManager.setFocused(false);
    focusManager.setFocused(true);
    await within(detail).findByRole("button", { name: /in all tools/i });
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(within(detail).getAllByText("My additions")).toHaveLength(1);
    expect(within(detail).getAllByRole("button", { name: "Remove" })).toHaveLength(1);
  });

  it("UX-SKILL-13, UX-SKILL-42: a refused removal says why, and a reason Wenlan has no words for comes through as it is", async () => {
    const owner = createOwnerRulesFixture();
    mountTab("webapp-testing", (command, args, clear) => {
      if (command === "skills_remove") throw new Error("no skill by that name");
      return owner(command, args, clear);
    });
    const detail = (await screen.findByRole("heading", { level: 1, name: "webapp-testing" })).closest(".tile-tab") as HTMLElement;
    await userEvent.click(await within(detail).findByRole("button", { name: "Remove" }));
    expect(await within(detail).findByRole("alert")).toHaveTextContent("Couldn't remove: no skill by that name");
  });
});

describe("UX-SKILL-42: Rules waits on a skill answer", () => {
  it("UX-SKILL-42: when a new skill holds back the rules plan, Rules says so once and opens Skills", async () => {
    const handlers = mount(createOwnerRulesFixture({ skillWait: true }), "rules");
    const status = await screen.findByText("Waiting on 1 skill answer");
    const line = status.closest("p")!;
    // The plan doesn't repeat it as a skip line, and no skill row is on Rules.
    expect(screen.queryByText(/Skips Claude Code|skip Claude Code/)).toBeNull();
    expect(screen.queryByText("New skill: Ship")).toBeNull();
    await userEvent.click(within(line).getByRole("button", { name: "Open Skills" }));
    expect(handlers.onOpenSkills).toHaveBeenCalledOnce();
  });

  it("UX-SKILL-42: the waiting line sits under the list", async () => {
    mount(createOwnerRulesFixture({ skillWait: true }), "rules");
    const status = await screen.findByText("Waiting on 1 skill answer");
    const list = screen.getByRole("region", { name: "To review" });
    expect(list.compareDocumentPosition(status) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("UX-SKILL-42: on Rules, a tool chip whose only waiting items are skills opens Skills", async () => {
    const handlers = mount(createOwnerRulesFixture(), "rules");
    const list = await screen.findByRole("region", { name: "To review" });
    await waitFor(() => expect(list.querySelector('[data-row="spaces"]')).not.toBeNull());
    await userEvent.click(document.querySelector<HTMLButtonElement>(".rules-setup-line-toggle")!);
    const chip = await screen.findByRole("button", { name: "Claude Code waits on a skill answer. Open Skills" });
    // Its card agrees with the chip's warning mark and says where to answer.
    const card = document.getElementById(chip.getAttribute("aria-describedby")!)!;
    expect(card).toHaveTextContent("connected, waiting for your answer");
    expect(card).toHaveTextContent("Answer it on Skills.");
    expect(card).not.toHaveTextContent("rules delivered");
    await userEvent.click(chip);
    expect(handlers.onOpenSkills).toHaveBeenCalledOnce();
    // A tool with a rule change waiting still opens its row on Rules.
    expect(screen.getByRole("button", { name: "Muse Code needs review" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: with no skill answer holding anything back, the line is not there", async () => {
    mount(createOwnerRulesFixture(), "rules");
    const list = await screen.findByRole("region", { name: "To review" });
    await waitFor(() => expect(list.querySelector('[data-row="spaces"]')).not.toBeNull());
    expect(screen.queryByText(/Waiting on \d+ skill/)).toBeNull();
  });
});

describe("Each item shows its layer and who set it", () => {
  // Dec 9 this year at noon where the test runs, so every time zone reads "Dec 9".
  const DEC_9 = new Date(new Date().getFullYear(), 11, 9, 12).getTime() / 1000;
  const person = { author: "person", proposer: null, confirmer: "person", time: DEC_9 };
  const byClaude = { author: "person", proposer: "claude-code", confirmer: "person", time: DEC_9 };
  const inFiles = [["Evidence and verification", "Codex, My-Team.md rules file"], ["Integration and autonomy", "Claude Code hand edit"]].map(([heading, proposer]) =>
    ({ heading, origin: { author: null, proposer, confirmer: null, time: DEC_9 } }));
  function withSetBy(): Fixture {
    const owner = createOwnerRulesFixture();
    return async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      if (command === "rules_setup_personal_overview") {
        const overview = answer as { tools: { tool: string }[] };
        return { ...overview, shared_origins: [{ heading: "Working together", origin: person }, ...inFiles],
          tools: overview.tools.map((tool) => tool.tool === "claude-code" ? { ...tool, origin: byClaude } : tool) };
      }
      if (command !== "rules_setup_held_skills") return answer;
      const held = answer as { skills: { name: string }[] };
      return { ...held, skills: held.skills.map((skill) => skill.name === "hooks-setup" ? { ...skill, setBy: { kind: "person_in_tool", tool: "claudecode" } }
        : skill.name === "orchestration" ? { ...skill, setBy: { kind: "person_in_tool", tool: "claudecode", also: ["codexcli"] } }
        : skill.name === "orca-cli" ? { ...skill, setBy: { kind: "saved", by: "codex-mcp-client" } } : skill) };
    };
  }

  it("a tile says who set it under its title, and an unknown one says nothing", async () => {
    mount(withSetBy(), "rules");
    const tile = (await screen.findByText("Working together", { selector: ".skills-tile-title" })).closest("li")!;
    expect(within(tile).getByText("Set by you · Dec 9")).toBeVisible();
    const claude = screen.getByText("Claude Code", { selector: ".skills-tile-title" }).closest("li")!;
    expect(within(claude).getByText("Added by Claude Code · you said yes · Dec 9")).toBeVisible();
    for (const [heading, said] of [["Evidence and verification", "Brought in from Codex and My-Team.md · Dec 9"], ["Integration and autonomy", "Changed in Claude Code · Dec 9"]]) {
      const inFile = screen.getByText(heading, { selector: ".skills-tile-title" }).closest("li")!;
      expect(within(inFile).getByText(said)).toBeVisible();
    }
    const unknown = screen.getByText("Delegation", { selector: ".skills-tile-title" }).closest("li")!;
    expect(unknown.querySelector(".skills-tile-set-by")).toBeNull();
    cleanup();
    mount(withSetBy());
    const skill = (await waitFor(() => openSkill("hooks-setup"))).closest("li")!;
    expect(within(skill).getByText("Added by you in Claude Code")).toBeVisible();
    const inBoth = (await waitFor(() => openSkill("orchestration"))).closest("li")!;
    expect(within(inBoth).getByText("Added by you in Claude Code and Codex")).toBeVisible();
    const byTool = (await waitFor(() => openSkill("orca-cli"))).closest("li")!;
    expect(within(byTool).getByText("Saved by Codex")).toBeVisible();
  });

  it("a tab names the layer in words with who set it on one line", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const fixture = withSetBy();
    mock.mockImplementation(async (command, args) => fixture(command, args as Record<string, unknown> | undefined, false));
    render(<QueryClientProvider client={client}><RuleTabView tileKey="tool-claude-code" title="Claude Code" onBackToList={vi.fn()} /></QueryClientProvider>);
    expect(await screen.findByText("Your rules · Added by Claude Code · you said yes · Dec 9")).toBeVisible();
    cleanup();
    mountTab("hooks-setup", fixture);
    expect(await screen.findByText("Added by you in Claude Code")).toBeVisible();
  });
});
