// SPDX-License-Identifier: AGPL-3.0-only
// Remove for every skill (UX-SKILL-42): a skill only one tool has opens as a
// tab like any other, and every kind of skill can be removed from its tab,
// after a question in the words of its kind, with Undo on the list the tab
// closes onto.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import { confirmAction } from "../../../lib/confirmAction";
import type { HeldSkill, LocalSkill } from "../../../lib/tauri";
import { readRecentPlaces } from "../../../lib/recentPlaces";
import { SectionListPage } from "../pages/SectionListPage";
import { SkillTabView } from "./TileTabView";
import { SkillsList } from "./SkillsList";
import { HELD_SKILLS_KEY, LOCAL_SKILLS_KEY } from "./FindSkillsView";
import { REMOVED_NOTE_KEY } from "./SkillsNeedYou";
import { refreshRulesSetup } from "./useRulesSetup";
import { createOwnerRulesFixture } from "../../../../../tooling/preview/rulesOwnerFixture";

vi.mock("../IdentityCard", () => ({ default: () => null }));
vi.mock("../../../lib/confirmAction", () => ({ confirmAction: vi.fn(() => Promise.resolve(true)) }));

const mock = vi.mocked(invoke);
const ask = vi.mocked(confirmAction);
type Answer = (command: string, args: Record<string, unknown> | undefined, clear: boolean) => unknown;
const UNDO_ID = "removed:skill:one";
const calls = (command: string) => mock.mock.calls.filter(([name]) => name === command);

/** The owner setup, plus what the daemon does for Remove: the skill leaves the scan and the review list keeps a line to Undo. */
function world(removal: { kept?: string[]; undoId?: string | null; alsoInCodex?: boolean } = {}) {
  const owner = createOwnerRulesFixture();
  const state = { removed: false, undone: false };
  const gone = () => state.removed && !state.undone;
  const answer: Answer = async (command, args, clear) => {
    switch (command) {
      case "skills_remove_preview":
        return args?.name === "last30days" && args.tool === "claudecode"
          ? { folders: ["~/.claude/skills/last30days"], shared: false }
          : { folders: [], shared: false };
      case "skills_remove":
        state.removed = true;
        state.undone = false;
        return { removed: args?.name, ...(removal.undoId === null ? {} : { undoId: removal.undoId ?? UNDO_ID }), ...(removal.kept ? { kept: removal.kept } : {}) };
      case "skills_scan_local": {
        const scan = await owner(command, args, clear) as { name: string; tool?: string }[];
        // The same skill in a second tool: only Claude Code's copy is removed.
        const codex = removal.alsoInCodex ? [{ name: "last30days", path: "~/.agents/skills/last30days", tool: "codexcli", description: "Summarizes what changed in the last 30 days." }] : [];
        return [...gone() ? scan.filter((skill) => skill.name !== "last30days") : scan, ...codex];
      }
      case "rules_setup_review_list": {
        const list = await owner(command, args, clear) as object;
        return gone() && removal.undoId !== null
          ? { ...list, removed: [{ id: removal.undoId ?? UNDO_ID, name: "last30days", tools: ["Claude Code"], at: Math.floor(Date.now() / 1000) }] }
          : list;
      }
      case "rules_setup_undo_update":
        if (args?.id === (removal.undoId ?? UNDO_ID)) { state.undone = true; return { name: "last30days", to: "", tools: ["Claude Code"] }; }
        return owner(command, args, clear);
      default:
        return owner(command, args, clear);
    }
  };
  return { answer, owner };
}

function newClient() {
  return new QueryClient({ defaultOptions: { queries: { retry: false } } });
}

function mountTab(name: string, answer: Answer = createOwnerRulesFixture(), client = newClient()) {
  mock.mockImplementation(async (command, args) => answer(command, args as Record<string, unknown> | undefined, false));
  const onBackToList = vi.fn();
  render(<QueryClientProvider client={client}><SkillTabView name={name} onBackToList={onBackToList} /></QueryClientProvider>);
  return { onBackToList, client };
}

function mountList(answer: Answer, client: QueryClient) {
  mock.mockImplementation(async (command, args) => answer(command, args as Record<string, unknown> | undefined, false));
  const onOpenSkill = vi.fn();
  render(<QueryClientProvider client={client}><SectionListPage section="skills" onBrowseFolder={vi.fn()} onCreatePage={vi.fn()} onOpenDraft={vi.fn()} onOpenPage={vi.fn()} onOpenPageId={vi.fn()} onOpenSkills={vi.fn()} onOpenSkill={onOpenSkill} /></QueryClientProvider>);
  return { onOpenSkill };
}

const tabOf = async (name: string) => (await screen.findByRole("heading", { level: 1, name })).closest(".tile-tab") as HTMLElement;
const removedLine = (name: string) => document.querySelector<HTMLElement>(`[data-removed="${name}"]`);

beforeEach(async () => {
  mock.mockReset();
  ask.mockReset();
  ask.mockImplementation(() => Promise.resolve(true));
  localStorage.clear();
  await i18n.changeLanguage("en");
});

describe("UX-SKILL-42: a skill only one tool has opens as a tab", () => {
  it("UX-SKILL-42: its tile opens the tab, which shows what the scan knows with Use in all tools and Remove", async () => {
    const { answer } = world();
    const { onOpenSkill } = mountList(answer, newClient());
    await userEvent.click(await screen.findByRole("button", { name: "Open last30days" }));
    expect(onOpenSkill).toHaveBeenCalledExactlyOnceWith("last30days");
    // The press on the tile is still its own button.
    expect(screen.getByRole("button", { name: "Use last30days in all tools" })).toBeInTheDocument();
    cleanup();
    mountTab("last30days", answer);
    const tab = await tabOf("last30days");
    expect(tab).toHaveTextContent("Summarizes what changed in the last 30 days.");
    expect(tab).toHaveTextContent("Only in Claude Code");
    expect(tab).toHaveTextContent("Folder: ~/.claude/skills/last30days");
    expect(within(tab).getByRole("button", { name: "Use last30days in all tools" })).toBeInTheDocument();
    expect(within(tab).getByRole("button", { name: "Remove" })).toBeInTheDocument();
    // Nothing of a held skill: no text to read, and the way back is not offered as if it were gone.
    expect(calls("rules_setup_read_held_skill")).toEqual([]);
    expect(screen.queryByText("This skill is no longer here.")).toBeNull();
    // Only Wenlan's skills are recent places.
    expect(readRecentPlaces()).toEqual([]);
  });

  it("UX-SKILL-42: a skill Wenlan holds is not read as one only a tool has while its list is still loading", async () => {
    const owner = createOwnerRulesFixture();
    mountTab("orca-cli", async (command, args, clear) => {
      if (command === "rules_setup_held_skills") await new Promise((resolve) => setTimeout(resolve, 30));
      return owner(command, args, clear);
    });
    // Held skills listed in a tool's folder are in the scan too; the tab waits for Wenlan's list first.
    expect(await screen.findByText("Opening…")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Remove" })).toBeNull();
    expect(await screen.findByRole("heading", { level: 1, name: "orca-cli" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: a skill too long to show says why and which file to open; another failure stays short", async () => {
    const owner = createOwnerRulesFixture();
    const failing = (reason: string): Answer => async (command, args, clear) => {
      if (command === "rules_setup_read_held_skill") throw new Error(reason);
      return owner(command, args, clear);
    };
    const tooLong = "held_skill_file_too_long: That file is over 1 MB, too long to show here.";
    // As the desktop app and as the browser get the daemon's words.
    for (const reason of [`${tooLong} To read it, open SKILL.md in ~/.claude/skills/orca.cli.`, JSON.stringify({ error: `${tooLong} To read it, open SKILL.md in ~/.claude/skills/orca.cli.` })]) {
      mountTab("orca-cli", failing(reason));
      const said = await screen.findByText(/too long to show here/);
      expect(said).toHaveTextContent("This skill is over 1 MB, too long to show here. Your AI tools still have it. To read it, open SKILL.md in ~/.claude/skills/orca.cli.");
      cleanup();
    }
    mountTab("orca-cli", failing(`${tooLong} Open its SKILL.md on this computer to read it.`));
    expect(await screen.findByText(/Open its SKILL\.md on this computer to read it\./)).toBeInTheDocument();
    cleanup();
    mountTab("orca-cli", failing("Wenlan could not read the held skills."));
    expect(await screen.findByText("Couldn’t open this skill.")).toBeInTheDocument();
  });

  it("UX-SKILL-42: Remove for a skill of any size, none for one with no known tool", async () => {
    const owner = createOwnerRulesFixture();
    mountTab("last30days", async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      return command === "skills_scan_local" ? (answer as { name: string }[]).map((skill) => skill.name === "last30days" ? { ...skill, tooLarge: true } : skill) : answer;
    });
    const large = await tabOf("last30days");
    expect(large).toHaveTextContent("Only in Claude Code · too large");
    expect(within(large).getByRole("button", { name: "Remove" })).toBeInTheDocument();
    cleanup();
    mountTab("remotion-best-practices", async (command, args, clear) => {
      const answer = await owner(command, args, clear);
      return command === "skills_scan_local" ? (answer as { name: string }[]).map((skill) => skill.name === "remotion-best-practices" ? { ...skill, tool: null } : skill) : answer;
    });
    const unknown = await tabOf("remotion-best-practices");
    expect(unknown).toHaveTextContent("Not in any tool’s folder");
    expect(within(unknown).queryByRole("button", { name: "Remove" })).toBeNull();
  });
});

describe("UX-SKILL-42: Remove asks first, in the words of the skill's kind", () => {
  it("UX-SKILL-42: removing a shared-root skill names the shared folder and what loses access, then sends shared=true", async () => {
    const owner = createOwnerRulesFixture();
    const { onBackToList, client } = mountTab("last30days", async (command, args, clear) => {
      if (command === "skills_remove_preview") return { folders: ["~/.agents/skills/last30days", "~/.codex/skills/last30days"], shared: true };
      if (command === "skills_scan_local") return [
        { name: "last30days", path: "~/.agents/skills/last30days", tool: "codexcli", description: "Shared" },
        { name: "last30days", path: "~/.codex/skills/last30days", tool: "codexcli", description: "Legacy Codex copy" },
        { name: "last30days", path: "~/.claude/skills/last30days", tool: "claudecode", description: "Claude copy" },
      ];
      if (command === "skills_remove") return { removed: "last30days", undoId: UNDO_ID, folders: ["~/.agents/skills/last30days", "~/.codex/skills/last30days"] };
      if (command === "rules_setup_review_list") {
        const list = await owner(command, args, clear) as object;
        return { ...list, removed: [{ id: UNDO_ID, name: "last30days", tools: ["Codex"], folders: ["~/.agents/skills/last30days", "~/.codex/skills/last30days"], at: Math.floor(Date.now() / 1000) }] };
      }
      return owner(command, args, clear);
    });
    await userEvent.click(await screen.findByRole("button", { name: "Remove" }));
    await waitFor(() => expect(ask).toHaveBeenCalledOnce());
    expect(String(ask.mock.calls[0]?.[0])).toContain("~/.agents/skills/last30days");
    expect(String(ask.mock.calls[0]?.[0])).toContain("AI tools that read it will lose this skill. You can undo this.");
    expect(String(ask.mock.calls[0]?.[0])).toContain("~/.codex/skills/last30days");
    expect(String(ask.mock.calls[0]?.[0])).not.toContain("~/.claude/skills/last30days");
    expect(calls("skills_remove")).toEqual([["skills_remove", { name: "last30days", tool: "codexcli", shared: true, expectedFolders: ["~/.agents/skills/last30days", "~/.codex/skills/last30days"] }]]);
    await waitFor(() => expect(onBackToList).toHaveBeenCalled());
    expect(client.getQueryData<Array<{ undoId?: string; folders?: string[] }>>(REMOVED_NOTE_KEY)?.find((note) => note.undoId === UNDO_ID)?.folders).toEqual(["~/.agents/skills/last30days", "~/.codex/skills/last30days"]);
  });

  it("UX-SKILL-42: the removed line keeps every folder path beside Undo", async () => {
    const client = newClient();
    mountList(createOwnerRulesFixture(), client);
    await screen.findByRole("heading", { level: 1, name: /Skills/ });
    client.setQueryData(REMOVED_NOTE_KEY, [{ name: "last30days", undoId: UNDO_ID, kept: [], tool: "codexcli", folders: ["~/.agents/skills/last30days", "~/.codex/skills/last30days"] }]);
    await waitFor(() => expect(removedLine("last30days")).toHaveTextContent("Removed from: ~/.agents/skills/last30days, ~/.codex/skills/last30days"));
  });

  it("UX-SKILL-46: a skill deleted by hand in one tool is told, with one press to put it back", async () => {
    const owner = createOwnerRulesFixture();
    const answer: Answer = async (command, args, clear) => command === "rules_setup_review_list"
      ? { items: [], review_tools: {}, removed: [{ id: "removed:by-hand:1", name: "last30days", tools: ["Codex"], folders: [".codex/skills/last30days"], at: 1, by_hand: true }] }
      : owner(command, args, clear);
    mountList(answer, newClient());
    await waitFor(() => expect(removedLine("last30days")).toHaveTextContent("You deleted last30days in Codex, so Wenlan leaves it out there."));
    expect(removedLine("last30days")).not.toHaveTextContent(".codex/skills");
    await userEvent.click(screen.getByRole("button", { name: "Put last30days back" }));
    await waitFor(() => expect(mock).toHaveBeenCalledWith("rules_setup_undo_update", expect.objectContaining({ id: "removed:by-hand:1" })));
  });

  it("UX-SKILL-42: an installed copy takes precedence over a same-name personal skill and skips preflight", async () => {
    const owner = createOwnerRulesFixture();
    const answer: Answer = async (command, args, clear) => {
      if (command === "skills_remove_preview") throw new Error("Managed registry removal has no folder preview.");
      if (command === "skills_installed") {
        const rows = await owner(command, args, clear) as Array<Record<string, unknown>>;
        return [...rows, { name: "orca-cli", source: "example/skills", skillId: "orca-cli", repoPath: "skills/orca-cli", commit: "1", hash: "h", verdict: "pass", scope: { kind: "all" }, description: "CLI helper", installedAt: 1, updatedAt: 1, additions: "" }];
      }
      return owner(command, args, clear);
    };
    const { onBackToList, client } = mountTab("orca-cli", answer);
    await userEvent.click(within(await tabOf("orca-cli")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(calls("skills_remove")).toEqual([["skills_remove", { name: "orca-cli", shared: false }]]));
    expect(calls("skills_remove_preview")).toEqual([]);
    expect(ask.mock.calls[0]?.[0]).toBe("Remove orca-cli from Wenlan and your AI tools?");
    expect(ask.mock.calls[0]?.[1]).toEqual({ confirm: "Remove", cancel: "Cancel" });
    expect(client.getQueryData<Array<{ name: string }>>(HELD_SKILLS_KEY)?.some((item) => item.name === "orca-cli")).toBe(true);
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    mountList(answer, client);
    expect(await screen.findByRole("button", { name: "Open orca-cli" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: removing a saved-only skill removes its tile without preview or Undo", async () => {
    const owner = createOwnerRulesFixture();
    let removed = false;
    const answer: Answer = async (command, args, clear) => {
      if (command === "skills_remove_preview") throw new Error("Saved-skill removal does not use a folder preview.");
      if (command === "skills_remove") { removed = true; return { removed: "hooks-setup" }; }
      if (command === "skills_installed") {
        const rows = await owner(command, args, clear) as Array<Record<string, unknown>>;
        return removed ? rows : [...rows, { name: "hooks-setup", source: "example/skills", skillId: "hooks-setup", repoPath: "skills/hooks-setup", commit: "1", hash: "h", verdict: "pass", scope: { kind: "all" }, description: "Hooks guide", installedAt: 1, updatedAt: 1, additions: "" }];
      }
      if (command === "skills_scan_local") return (await owner(command, args, clear) as LocalSkill[]).filter((skill) => skill.name !== "hooks-setup");
      if (command === "rules_setup_held_skills") {
        const list = await owner(command, args, clear) as { skills: Array<Record<string, unknown>>; tools: string[] };
        return { ...list, skills: list.skills.filter((skill) => !removed || skill.name !== "hooks-setup").map((skill) => skill.name === "hooks-setup" ? { ...skill, store: "saved" } : skill) };
      }
      return owner(command, args, clear);
    };
    const { onBackToList, client } = mountTab("hooks-setup", answer);
    await userEvent.click(within(await tabOf("hooks-setup")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(calls("skills_remove")).toEqual([["skills_remove", { name: "hooks-setup", shared: false }]]));
    expect(calls("skills_remove_preview")).toEqual([]);
    expect(ask.mock.calls[0]?.[1]).toEqual({ confirm: "Remove", cancel: "Cancel" });
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    await waitFor(() => expect(client.getQueryData<HeldSkill[]>(HELD_SKILLS_KEY)?.some((skill) => skill.name === "hooks-setup")).toBe(false));
    cleanup();
    mountList(answer, client);
    await screen.findByRole("heading", { level: 1, name: /Skills/ });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Open hooks-setup" })).toBeNull());
  });

  it("UX-SKILL-42: a skill only one tool has asks to delete that tool's folder and removes it from that tool only", async () => {
    const { answer } = world();
    const { onBackToList } = mountTab("last30days", answer);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(ask).toHaveBeenCalledOnce());
    expect(ask).toHaveBeenCalledWith("Remove last30days from Claude Code? Its folder is deleted. You can undo this.\n\n~/.claude/skills/last30days",
      { confirm: "Remove", cancel: "Cancel", tone: "neutral" });
    await waitFor(() => expect(calls("skills_remove")).toEqual([["skills_remove", { name: "last30days", tool: "claudecode", shared: false, expectedFolders: ["~/.claude/skills/last30days"] }]]));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
  });

  it("UX-SKILL-13: a Remove refused because the web is not connected as the person says what to do, with no code", async () => {
    const base = world().answer;
    const answer: Answer = (command, args, clear) => {
      if (command === "skills_remove_preview") throw new Error("skills_need_the_person: only the person can install, take in or remove a skill. Ask them");
      return base(command, args, clear);
    };
    mountTab("orca-cli", answer);
    const tab = await tabOf("orca-cli");
    await userEvent.click(await within(tab).findByRole("button", { name: "Remove" }));
    const note = await within(tab).findByRole("alert");
    expect(note).toHaveTextContent("Only you can install, take in or remove skills. Open Wenlan with wenlan open on this computer, then try again.");
    expect(note.textContent).not.toMatch(/skills_need|Ask them|Couldn't check/);
    expect(ask).not.toHaveBeenCalled();
  });

  it("UX-SKILL-42: a skill Wenlan took in asks about every tool it copied it to and is removed by name", async () => {
    const base = world().answer;
    const folders = ["~/.claude/skills/orca-cli", "~/.codex/skills/orca-cli"];
    const answer: Answer = (command, args, clear) => command === "skills_remove_preview"
      ? { folders, shared: false } : base(command, args, clear);
    const { onBackToList } = mountTab("orca-cli", answer);
    const tab = await tabOf("orca-cli");
    expect(readRecentPlaces().map(({ kind, id }) => `${kind}:${id}`)).toEqual(["skill:orca-cli"]);
    await userEvent.click(await within(tab).findByRole("button", { name: "Remove" }));
    await waitFor(() => expect(ask).toHaveBeenCalledOnce());
    expect(ask).toHaveBeenCalledWith(`Remove orca-cli from Wenlan and from every tool Wenlan copied it to? You can undo this.\n\n${folders.join("\n")}`,
      { confirm: "Remove", cancel: "Cancel", tone: "neutral" });
    // No tool is named, so Wenlan takes it from every tool; a name in two tools never needs the "which tool" answer.
    await waitFor(() => expect(calls("skills_remove")).toEqual([["skills_remove", { name: "orca-cli", shared: false, expectedFolders: folders }]]));
    expect(Object.keys(calls("skills_remove")[0][1] as object)).toEqual(["name", "shared", "expectedFolders"]);
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    // Recent no longer lists it.
    expect(readRecentPlaces()).toEqual([]);
  });

  it("UX-SKILL-42: a skill Wenlan installed keeps its own question, red, and has no Undo", async () => {
    const { answer } = world({ undoId: null });
    const { onBackToList, client } = mountTab("frontend-design", answer);
    await userEvent.click(await within(await tabOf("frontend-design")).findByRole("button", { name: "Remove" }));
    await waitFor(() => expect(ask).toHaveBeenCalledOnce());
    expect(ask).toHaveBeenCalledWith("Remove frontend-design from Wenlan and your AI tools?", { confirm: "Remove", cancel: "Cancel" });
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    expect(client.getQueryData(["skills", "removed-note"])).toEqual([expect.objectContaining({ name: "frontend-design", undoId: undefined, kept: [] })]);
  });

  it("UX-SKILL-42: a no answers nothing, and a refused removal says why and keeps the tab", async () => {
    const { answer, owner } = world();
    ask.mockImplementation(() => Promise.resolve(false));
    const first = mountTab("last30days", answer);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(ask).toHaveBeenCalledOnce());
    expect(calls("skills_remove")).toEqual([]);
    expect(first.onBackToList).not.toHaveBeenCalled();
    cleanup();
    ask.mockImplementation(() => Promise.resolve(true));
    const second = mountTab("last30days", (command, args, clear) => {
      if (command === "skills_remove") throw new Error("Wenlan cannot set last30days aside for Undo, so it won't remove it.");
      return owner(command, args, clear);
    });
    const tab = await tabOf("last30days");
    await userEvent.click(within(tab).getByRole("button", { name: "Remove" }));
    expect(await within(tab).findByRole("alert")).toHaveTextContent("Couldn't remove: Wenlan cannot set last30days aside for Undo, so it won't remove it.");
    expect(second.onBackToList).not.toHaveBeenCalled();
  });
});

describe("UX-SKILL-42: after Remove the list says what went, with Undo", () => {
  async function twoRemovals() {
    const owner = createOwnerRulesFixture();
    const removed = new Set<string>();
    const answer: Answer = async (command, args, clear) => {
      if (command === "rules_setup_status") return { enabled: false };
      if (command === "skills_remove") { const name = String(args?.name); removed.add(name); return { undoId: `id:${name}` }; }
      if (command === "rules_setup_undo_update") { removed.delete(String(args?.id).slice(3)); return {}; }
      if (command === "rules_setup_review_list") return { items: [], review_tools: {}, removed: [...removed].map((name) => ({ id: `id:${name}`, name, tools: ["Claude Code"], at: 1 })) };
      const value = await owner(command, args, clear);
      if (command === "skills_scan_local") return (value as { name: string }[]).filter((item) => !removed.has(item.name));
      return value;
    };
    const client = newClient();
    for (const name of ["last30days", "remotion-best-practices"]) {
      const { onBackToList } = mountTab(name, answer, client);
      await userEvent.click(within(await tabOf(name)).getByRole("button", { name: "Remove" }));
      await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
      cleanup();
    }
    mock.mockImplementation(async (command, args) => answer(command, args as Record<string, unknown> | undefined, false));
    render(<QueryClientProvider client={client}><SkillsList onOpen={vi.fn()} held={[]} local={[]} reviewEnabled={false} /></QueryClientProvider>);
    return client;
  }

  it("UX-SKILL-42: two removals keep both lines with disabled uncached review", async () => {
    await twoRemovals();
    expect(removedLine("last30days")).toBeInTheDocument();
    expect(removedLine("remotion-best-practices")).toBeInTheDocument();
  });

  it("UX-SKILL-42: undoing the first removal keeps the second", async () => {
    await twoRemovals();
    await userEvent.click(screen.getByRole("button", { name: "Undo removing last30days" }));
    await waitFor(() => expect(removedLine("last30days")).toBeNull());
    expect(removedLine("remotion-best-practices")).toBeInTheDocument();
  });

  it("UX-SKILL-42: Remove fetches review when disabled and uncached", async () => {
    const owner = createOwnerRulesFixture();
    const answer: Answer = (command, args, clear) => command === "rules_setup_status" ? { enabled: false } : owner(command, args, clear);
    const { onBackToList } = mountTab("last30days", answer);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    await waitFor(() => expect(calls("rules_setup_review_list").length).toBeGreaterThan(0));
  });

  it("UX-SKILL-42: a normal review response removes expired local undo notes", async () => {
    const client = newClient();
    const owner = createOwnerRulesFixture();
    client.setQueryData(["skills", "removed-note"], [{ name: "expired", undoId: "expired-id", kept: [], createdAt: 1 }]);
    mock.mockImplementation(async (command, args) => command === "rules_setup_review_list"
      ? { items: [], review_tools: {}, removed: [] } : owner(command, args as Record<string, unknown> | undefined, false));
    render(<QueryClientProvider client={client}><SkillsList onOpen={vi.fn()} held={[]} reviewEnabled /></QueryClientProvider>);
    await waitFor(() => expect(calls("rules_setup_review_list").length).toBeGreaterThan(0));
    await waitFor(() => expect(removedLine("expired")).toBeNull());
    expect(client.getQueryData(["skills", "removed-note"])).toEqual([]);
  });

  it("UX-SKILL-42: a review started before a removal cannot prune its note", async () => {
    const client = newClient();
    let resolveReview!: (value: unknown) => void;
    mock.mockImplementation(async (command) => command === "rules_setup_review_list"
      ? new Promise((resolve) => { resolveReview = resolve; }) : []);
    render(<QueryClientProvider client={client}><SkillsList onOpen={vi.fn()} held={[]} reviewEnabled /></QueryClientProvider>);
    await waitFor(() => expect(calls("rules_setup_review_list")).toHaveLength(1));
    client.setQueryData(["skills", "removed-note"], [{ name: "new", undoId: "new-id", kept: [], createdAt: Date.now() }]);
    resolveReview({ items: [], review_tools: {}, removed: [] });
    await waitFor(() => expect(removedLine("new")).toBeInTheDocument());
  });

  it("UX-SKILL-42: a failed review keeps undo notes", async () => {
    const client = newClient();
    client.setQueryData(["skills", "removed-note"], [{ name: "kept", undoId: "kept-id", kept: [], createdAt: 1 }]);
    mock.mockImplementation(async () => { throw new Error("offline"); });
    render(<QueryClientProvider client={client}><SkillsList onOpen={vi.fn()} held={[]} reviewEnabled /></QueryClientProvider>);
    await waitFor(() => expect(calls("rules_setup_review_list")).toHaveLength(1));
    expect(removedLine("kept")).toBeInTheDocument();
  });

  it("UX-SKILL-42: repeated non-undoable removals replace the same note", async () => {
    const client = newClient();
    const { answer } = world({ undoId: null });
    for (let i = 0; i < 2; i++) {
      const { onBackToList } = mountTab("frontend-design", answer, client);
      await userEvent.click(await within(await tabOf("frontend-design")).findByRole("button", { name: "Remove" }));
      await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
      cleanup();
    }
    expect(client.getQueryData<unknown[]>(["skills", "removed-note"])).toHaveLength(1);
  });

  it("UX-SKILL-42: Remove refreshes inactive review and skill-list queries", async () => {
    const client = newClient();
    const reads = { review: 0, held: 0, local: 0 };
    await Promise.all([
      client.prefetchQuery({ queryKey: ["rules-setup-review"], queryFn: async () => { reads.review += 1; return { items: [], review_tools: {}, removed: [] }; } }),
      client.prefetchQuery({ queryKey: HELD_SKILLS_KEY, queryFn: async () => { reads.held += 1; return []; } }),
      client.prefetchQuery({ queryKey: LOCAL_SKILLS_KEY, queryFn: async () => { reads.local += 1; return []; } }),
    ]);
    await refreshRulesSetup(client, true);
    expect(reads).toEqual({ review: 2, held: 2, local: 2 });
  });

  it("UX-SKILL-42: a new Remove keeps an earlier removal's Undo line", async () => {
    const { answer: base } = world();
    const earlier = { id: "removed:earlier", name: "older-skill", tools: ["Codex"], at: Math.floor(Date.now() / 1000) };
    const answer: Answer = async (command, args, clear) => {
      const value = await base(command, args, clear);
      if (command !== "rules_setup_review_list") return value;
      const review = value as { removed?: typeof earlier[] };
      return { ...review, removed: [earlier, ...(review.removed ?? [])] };
    };
    const client = newClient();
    client.setQueryData(["rules-setup-review"], { items: [], review_tools: {}, removed: [earlier] });
    const { onBackToList } = mountTab("last30days", answer, client);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    mountList(answer, client);
    expect(await screen.findByRole("button", { name: "Undo removing older-skill" })).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Undo removing last30days" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: the tile leaves the list and the line reads Removed forget with Undo, which puts the skill back", async () => {
    const { answer } = world();
    const client = newClient();
    const { onBackToList } = mountTab("last30days", answer, client);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    // The tab closed onto the list, which is the same cache: the tile is gone at once.
    mountList(answer, client);
    expect(await screen.findByRole("button", { name: "Open remotion-best-practices" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open last30days" })).toBeNull();
    await waitFor(() => expect(removedLine("last30days")).toHaveTextContent(/^Removed last30days · Undo$/));
    // Once the review list is read again its own line is the same one, shown once.
    await waitFor(() => expect(calls("rules_setup_review_list").length).toBeGreaterThan(1));
    expect(document.querySelectorAll('[data-removed="last30days"]')).toHaveLength(1);
    const readsBeforeUndo = ["rules_setup_review_list", "rules_setup_held_skills", "skills_scan_local"].map((command) => calls(command).length);
    await userEvent.click(within(removedLine("last30days")!).getByRole("button", { name: "Undo removing last30days" }));
    await waitFor(() => expect(calls("rules_setup_undo_update")).toEqual([["rules_setup_undo_update", { id: UNDO_ID }]]));
    await waitFor(() => {
      expect(["rules_setup_review_list", "rules_setup_held_skills", "skills_scan_local"].map((command) => calls(command).length))
        .toEqual(readsBeforeUndo.map((count) => count + 1));
    });
    expect(await screen.findByRole("button", { name: "Open last30days" })).toBeInTheDocument();
    await waitFor(() => expect(removedLine("last30days")).toBeNull());
    expect(await screen.findByText("Put last30days back.")).toBeInTheDocument();
  });

  it("UX-SKILL-42: a changed copy that stayed is named on the line", async () => {
    const { answer } = world({ kept: ["Claude Code", "Codex"] });
    const client = newClient();
    const { onBackToList } = mountTab("last30days", answer, client);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    mountList(answer, client);
    await waitFor(() => expect(removedLine("last30days")).toHaveTextContent(/^Removed last30days\. Your own copy stays in Claude Code and Codex\. · Undo$/));
  });

  it("UX-SKILL-42: a skill removed from one tool keeps its Undo line while another tool still has it", async () => {
    const { answer } = world({ alsoInCodex: true });
    const client = newClient();
    mountList(answer, client);
    await userEvent.click((await screen.findAllByRole("button", { name: "Open last30days" }))[0]!);
    cleanup();
    const { onBackToList } = mountTab("last30days", answer, client);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(calls("skills_remove")).toHaveLength(1));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    mountList(answer, client);
    // Codex's copy stays as its own tile, and the line about Claude Code's copy stays with it.
    expect(await screen.findByRole("button", { name: "Open last30days" })).toBeInTheDocument();
    await waitFor(() => expect(removedLine("last30days")).toHaveTextContent(/^Removed last30days · Undo$/));
    client.setQueryData(["skills", "removed-note"], null);
    await waitFor(() => expect(calls("rules_setup_review_list").length).toBeGreaterThan(1));
    expect(removedLine("last30days")).toHaveTextContent(/^Removed last30days · Undo$/);
    await userEvent.click(within(removedLine("last30days")!).getByRole("button", { name: "Undo removing last30days" }));
    await waitFor(() => expect(calls("rules_setup_undo_update")).toHaveLength(1));
    const copies = client.getQueryData<{ name: string; tool?: string }[]>(LOCAL_SKILLS_KEY) ?? [];
    expect(copies.filter((skill) => skill.name === "last30days").map((skill) => skill.tool).sort()).toEqual(["claudecode", "codexcli"]);
  });

  it("UX-SKILL-42: a taken-in removal keeps its Undo line beside a same-name tool copy", async () => {
    const client = newClient();
    const owner = createOwnerRulesFixture();
    const answer: Answer = async (command, args, clear) => {
      if (command === "rules_setup_held_skills") return [];
      if (command === "skills_scan_local") return [{ name: "orca-cli", path: "~/.agents/skills/orca-cli", tool: "codexcli" }];
      if (command === "rules_setup_review_list") return { items: [], review_tools: {}, removed: [] };
      return owner(command, args, clear);
    };
    client.setQueryData(["skills", "removed-note"], [{ name: "orca-cli", undoId: UNDO_ID, kept: ["Claude Code", "Codex"] }]);
    client.setQueryData(HELD_SKILLS_KEY, []);
    client.setQueryData(LOCAL_SKILLS_KEY, [{ name: "orca-cli", path: "~/.agents/skills/orca-cli", tool: "codexcli" }]);
    client.setQueryData(["rules-setup-review"], { items: [], review_tools: {}, removed: [] });
    mountList(answer, client);
    expect(await screen.findByRole("button", { name: "Undo removing orca-cli" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: the review list's own line carries the removal when nothing else remembers it", async () => {
    const { answer } = world();
    const client = newClient();
    const { onBackToList } = mountTab("last30days", answer, client);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    // A later visit with nothing in the cache: the review list's own line carries it.
    client.setQueryData(["skills", "removed-note"], null);
    mountList(answer, client);
    await waitFor(() => expect(removedLine("last30days")).toHaveTextContent("Removed last30days · Undo"));
  });

  it("UX-SKILL-42: unfinished recovery stays visible beside the original skill", async () => {
    const client = newClient();
    const owner = createOwnerRulesFixture();
    const answer: Answer = async (command, args, clear) => {
      if (command === "rules_setup_held_skills") return [];
      if (command === "skills_scan_local") return [{ name: "last30days", path: "~/.claude/skills/last30days", tool: "claudecode" }];
      if (command === "rules_setup_review_list") return {
        items: [], review_tools: {}, removed: [
          { id: UNDO_ID, name: "last30days", tools: ["Claude Code"], at: 1, recovery_pending: true },
        ],
      };
      return owner(command, args, clear);
    };
    mountList(answer, client);
    expect(await screen.findByRole("alert")).toHaveTextContent("Wenlan couldn't finish removing last30days. Use Undo to restore what it can.");
    expect(screen.getByRole("button", { name: "Undo removing last30days" })).toBeInTheDocument();
  });

  it("UX-SKILL-42: Undo that Wenlan refuses says so on the page and keeps the line", async () => {
    const { answer } = world();
    const client = newClient();
    const { onBackToList } = mountTab("last30days", answer, client);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    mountList((command, args, clear) => {
      if (command === "rules_setup_undo_update") throw new Error("last30days can no longer be undone because its tool folder and recovery copy are missing at ~/.claude/skills/last30days. Refresh the skills list.");
      return answer(command, args, clear);
    }, client);
    await userEvent.click(await screen.findByRole("button", { name: "Undo removing last30days" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Nothing left to restore for last30days.");
    expect(removedLine("last30days")).toHaveTextContent("Removed last30days");
    expect(screen.queryByRole("button", { name: "Undo removing last30days" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Clear the removed last30days line" }));
    expect(removedLine("last30days")).toBeNull();
  });

  it("UX-SKILL-42: any Undo the daemon says can no longer happen offers Clear instead of a dead Undo", async () => {
    const { answer } = world();
    const client = newClient();
    const { onBackToList } = mountTab("last30days", answer, client);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    mountList((command, args, clear) => {
      if (command === "rules_setup_undo_update") throw new Error("This removal can no longer be undone. Reinstall or import the skill again.");
      return answer(command, args, clear);
    }, client);
    await userEvent.click(await screen.findByRole("button", { name: "Undo removing last30days" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Nothing left to restore for last30days.");
    expect(screen.queryByRole("button", { name: "Undo removing last30days" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Clear the removed last30days line" }));
    expect(removedLine("last30days")).toBeNull();
  });

  it("UX-SKILL-42: a folder collision explains how to retry and keeps Undo available", async () => {
    const { answer } = world();
    let collision = true;
    const collisionAnswer: Answer = (command, args, clear) => {
      if (command === "rules_setup_undo_update" && collision) {
        collision = false;
        return Promise.reject(new Error("Something is already at ~/.claude/skills/last30days. Move or rename that folder, then try Undo again."));
      }
      return answer(command, args, clear);
    };
    const { onBackToList } = mountTab("last30days", collisionAnswer);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    mountList(collisionAnswer, newClient());
    await userEvent.click(await screen.findByRole("button", { name: "Undo removing last30days" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Something is already at ~/.claude/skills/last30days. Move or rename that folder, then try Undo again.");
    expect(screen.getByRole("button", { name: "Undo removing last30days" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Undo removing last30days" }));
    await waitFor(() => expect(removedLine("last30days")).toBeNull());
  });

  it("UX-SKILL-42: a partial restore explains where files went and refreshes the skill lists", async () => {
    const { answer } = world();
    const partialAnswer: Answer = (command, args, clear) => {
      if (command === "rules_setup_undo_update") {
        return Promise.reject(new Error("Recovery copy missing for last30days. Tool folder: `~/.claude/skills/last30days`. Partial files restored there; inspect it, then try Undo again."));
      }
      return answer(command, args, clear);
    };
    const client = newClient();
    const { onBackToList } = mountTab("last30days", partialAnswer, client);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    mountList(partialAnswer, client);
    await userEvent.click(await screen.findByRole("button", { name: "Undo removing last30days" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Some files were restored to ~/.claude/skills/last30days. Inspect that folder, then try Undo again.");
    expect(screen.getByRole("button", { name: "Undo removing last30days" })).toBeInTheDocument();
    await waitFor(() => {
      expect(calls("rules_setup_review_list").length).toBeGreaterThan(1);
      expect(calls("rules_setup_held_skills").length).toBeGreaterThan(1);
      expect(calls("skills_scan_local").length).toBeGreaterThan(1);
    });
  });

  it("UX-SKILL-42: a multi-copy partial restore explains the missing folders and refreshes the skill lists", async () => {
    const { answer } = world({ alsoInCodex: true });
    const partialAnswer: Answer = (command, args, clear) => {
      if (command === "rules_setup_undo_update") {
        return Promise.reject(new Error("Recovery copy missing for last30days. Tool folder: `~/.claude/skills/last30days`. 2 tool folder(s) could not be restored; restore the missing skill manually, then retry Undo to clear this item."));
      }
      return answer(command, args, clear);
    };
    const client = newClient();
    const { onBackToList } = mountTab("last30days", partialAnswer, client);
    await userEvent.click(within(await tabOf("last30days")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(onBackToList).toHaveBeenCalledOnce());
    cleanup();
    mountList(partialAnswer, client);
    await userEvent.click(await screen.findByRole("button", { name: "Undo removing last30days" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("2 tool folders could not be restored. Restore the missing skill manually, then press Undo again to clear this line. Folder: ~/.claude/skills/last30days.");
    expect(screen.getByRole("button", { name: "Undo removing last30days" })).toBeInTheDocument();
    await waitFor(() => {
      expect(calls("rules_setup_review_list").length).toBeGreaterThan(1);
      expect(calls("rules_setup_held_skills").length).toBeGreaterThan(1);
      expect(calls("skills_scan_local").length).toBeGreaterThan(1);
    });
  });
});
