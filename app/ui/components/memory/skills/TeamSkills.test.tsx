// SPDX-License-Identifier: AGPL-3.0-only
// Team skills on the web Skills page (UX-SKILL-SHARE-3): the owner's share,
// update and stop on the computer that hosts a team, and the read-only team
// tiles on a teammate's computer, on the preview harness's fixture states.
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import { SectionListPage } from "../pages/SectionListPage";
import { SkillTabView } from "./TileTabView";
import { teamSkillRefusal } from "./TeamSkills";
import { RECEIVED_RECHECK_MS, receivedRecheckMs } from "./RulesStoreList";
import { createRulesSetupFixture } from "../../../../../tooling/preview/rulesSetupFixture";
import { TeamRulesShareError } from "../../../lib/tauri";
import { ScopeProvider, type ScopeState } from "../team/scope";

vi.mock("../IdentityCard", () => ({ default: () => null }));
vi.mock("../../../lib/confirmAction", () => ({ confirmAction: vi.fn(() => Promise.resolve(true)) }));

const mock = vi.mocked(invoke);
type Answer = (command: string, args: Record<string, unknown> | undefined, next: () => unknown) => unknown;

function SkillsWithTabs() {
  const [open, setOpen] = useState<string | null>(null);
  const handlers = { onBrowseFolder: vi.fn(), onCreatePage: vi.fn(), onOpenDraft: vi.fn(), onOpenPage: vi.fn(), onOpenPageId: vi.fn(), onOpenSkills: vi.fn() };
  return open
    ? <SkillTabView name={open} onBackToList={() => setOpen(null)} />
    : <SectionListPage section="skills" {...handlers} onOpenSkill={setOpen} />;
}

/** The Skills page on one of the preview harness's states; `answer` goes first. */
function mount(state: "ownerteamskills" | "teammateskills" | "teammateskillssyncoff", answer: Answer = () => undefined, scope?: ScopeState) {
  const fixture = createRulesSetupFixture();
  mock.mockImplementation(async (command, args) => {
    const next = () => fixture(command, args as Record<string, unknown> | undefined, state);
    const given = answer(command, args as Record<string, unknown> | undefined, next);
    return given !== undefined ? given : next();
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const page = <QueryClientProvider client={client}><SkillsWithTabs /></QueryClientProvider>;
  render(scope ? <ScopeProvider value={scope}>{page}</ScopeProvider> : page);
  return client;
}

/** A team's side, as the new sidebar shows it. */
function teamSide(team: { key: string; hosted: boolean; host: string | null; name: string }, pending = false): ScopeState {
  const group = { key: team.key, team: { id: team.key, name: team.name }, hosted: team.hosted, owner: team.hosted, host: team.host, shares: [] };
  return { teams: [group], team: pending ? null : group, setScope: vi.fn(), teamSpaces: new Set(), inScope: () => false, teamWritable: [], teamPending: pending } as unknown as ScopeState;
}

const skillTiles = () => within(screen.getByRole("region", { name: "Skills" }));
const tagsOf = (tile: HTMLElement) => [...tile.querySelectorAll(".skills-tile-tag")].map((tag) => tag.textContent);
const calls = (command: string) => mock.mock.calls.filter(([name]) => name === command).map(([, args]) => args);
async function openTab(button: RegExp | string) {
  await userEvent.click(await skillTiles().findByRole("button", { name: button }));
  return (await screen.findAllByRole("heading", { level: 1 }))[0].closest<HTMLElement>(".tile-tab")!;
}

beforeEach(async () => {
  mock.mockReset();
  localStorage.clear();
  await i18n.changeLanguage("en");
});

describe("UX-SKILL-SHARE-3: a teammate's computer shows the team's skills as tiles", () => {
  it("UX-SKILL-SHARE-3: team tiles come after the person's own, with the team chip and at most one more tag", async () => {
    mount("teammateskills");
    const release = await skillTiles().findByRole("button", { name: "Open release-checklist, Team: Harbor · Everywhere" });
    expect(release.closest("li")).toHaveAttribute("data-received");
    expect(tagsOf(release)).toEqual(["Team: Harbor · Everywhere"]);
    expect(release).toHaveTextContent("Walks through the steps before a release goes out.");
    // A skill held back says why on its tile, in plain words.
    expect(tagsOf(skillTiles().getByRole("button", { name: "Open code-review, Team: Harbor · Everywhere" }))).toEqual(["Team: Harbor · Everywhere", "Yours is used here"]);
    expect(tagsOf(skillTiles().getByRole("button", { name: "Open pr-proof, Team: Harbor · Everywhere" }))).toEqual(["Team: Harbor · Everywhere", "Same name from two teams"]);
    expect(tagsOf(skillTiles().getByRole("button", { name: "Open roadmap-triage, Team: Harbor · Roadmap only" }))).toEqual(["Team: Harbor · Roadmap only", "No copy of this repository here"]);
    expect(tagsOf(skillTiles().getByRole("button", { name: "Open writing-style, Team: Fixture team · Everywhere" }))).toEqual(["Team: Fixture team · Everywhere", "Off on this computer"]);
    // After every one of the person's own tiles.
    const tiles = [...screen.getByRole("region", { name: "Skills" }).querySelectorAll(".skills-list-tile")];
    const first = tiles.findIndex((tile) => tile.hasAttribute("data-team"));
    expect(first).toBeGreaterThan(0);
    expect(tiles.slice(first).every((tile) => tile.hasAttribute("data-team"))).toBe(true);
    // They add nothing to the counts: the person's own 39, as before.
    expect(skillTiles().getByRole("button", { name: "All · 39", pressed: true })).toBeInTheDocument();
    // A skill the computer did not keep is said once, never by name.
    expect(skillTiles().getByText("Harbor shared a skill this computer didn’t keep: it has a line that looks like a password or key. Ask the team’s owner to look at it.")).toBeInTheDocument();
    // Under All only, like team rules.
    await userEvent.click(skillTiles().getByRole("button", { name: /^Shared · \d+$/ }));
    expect(screen.getByRole("region", { name: "Skills" }).querySelector("[data-team]")).toBeNull();
  });

  it("UX-SKILL-SHARE-3: the web lists every skill the daemon's scan returns, even one named like a team skill", async () => {
    // The daemon leaves out the folders it placed for a team; a tool skill it
    // still returns is the person's own (before the first sync, or with tool
    // sync off), so the page keeps it, beside the team's tile.
    mount("teammateskills", (command, _args, next) => command === "skills_scan_local"
      ? [...next() as unknown[], { name: "release-checklist", path: "~/.claude/skills/release-checklist", tool: "claudecode", description: "My own steps." }] : undefined);
    await skillTiles().findByRole("button", { name: /^Open release-checklist, Team/ });
    expect(skillTiles().getAllByRole("button", { name: /^Open release-checklist/ })).toHaveLength(2);
    expect(skillTiles().getByRole("button", { name: "All · 40" })).toBeInTheDocument();
  });

  it("UX-SKILL-SHARE-3: a team skill's tab is read only, says why it is held back, and holds the team's switch", async () => {
    mount("teammateskills");
    const tab = await openTab("Open code-review, Team: Harbor · Everywhere");
    expect(within(tab).getByText("You have your own skill named “code-review”, so yours is used here and Harbor’s is not put beside it.")).toBeInTheDocument();
    expect(within(tab).getByText("Read the whole change before commenting.")).toBeInTheDocument();
    expect(within(tab).getByRole("checkbox", { name: "Use these on this computer" })).toBeChecked();
    expect(within(tab).queryByRole("button", { name: /Share with team|Stop sharing|Remove/ })).toBeNull();
    expect(tagsOf(tab).slice(0, 2)).toEqual(["Team: Harbor · Everywhere", "Yours is used here"]);
    expect(tagsOf(tab)[2]).toMatch(/^Last updated /);
  });

  it("UX-SKILL-SHARE-3: the switch in an Everywhere skill's tab turns the team's rules and skills off together", async () => {
    mount("teammateskills");
    const tab = await openTab("Open release-checklist, Team: Harbor · Everywhere");
    const toggle = within(tab).getByRole("checkbox", { name: "Use these on this computer" });
    expect(within(tab).getByText("This turns all of Harbor’s rules and skills for every project on or off on this computer.")).toBeInTheDocument();
    await userEvent.click(toggle);
    expect(calls("team_rules_everywhere")).toEqual([{ team: "https://harbor.example.test", on: false }]);
    expect(await within(tab).findByText("Turned off. The next sync takes Harbor’s Everywhere rules and skills out of your AI tools here.")).toHaveAttribute("role", "status");
    await waitFor(() => expect(within(tab).getByText("Off on this computer")).toBeInTheDocument());
  });

  it("UX-SKILL-SHARE-3: the other held reasons, and a project skill has no switch", async () => {
    const received = (command: string) => {
      if (command !== "team_rules_received") return undefined;
      return { teams: [{ team: "Harbor", url: "https://harbor.example.test", reachable: true, scopes: [], skills: [
        { name: "pr-proof", place: { kind: "everywhere" }, held: "same_name" },
        { name: "lint", place: { kind: "everywhere" }, held: "folder_unreadable" },
        { name: "triage", place: { kind: "project", space: "Roadmap", repository: "here" } },
      ] }] };
    };
    mount("teammateskills", received);
    let tab = await openTab("Open pr-proof, Team: Harbor · Everywhere");
    expect(within(tab).getByText("Another team, or another of the team’s projects, shares a skill named “pr-proof”, so Wenlan puts neither in your AI tools. Ask the team owners to rename one.")).toBeInTheDocument();
    cleanup();
    mount("teammateskills", received);
    tab = await openTab("Open lint, Team: Harbor · Everywhere");
    expect(tab.querySelector(".rules-received-line")).toHaveTextContent("Wenlan couldn’t read an AI tool’s skills folder where this skill goes, so it put nothing there. To see which folder, run wenlan rules sync in a terminal.");
    expect(tagsOf(tab)).toContain("Couldn’t be read");
    cleanup();
    mount("teammateskills", received);
    tab = await openTab("Open triage, Team: Harbor · Roadmap only");
    expect(within(tab).queryByRole("checkbox")).toBeNull();
  });

  it("UX-SKILL-SHARE-3: with tool sync off a plain line about skills says so over the team tiles", async () => {
    mount("teammateskillssyncoff");
    await skillTiles().findByRole("button", { name: /^Open release-checklist, Team/ });
    const region = screen.getByRole("region", { name: "Skills" });
    const line = [...region.querySelectorAll(".rules-received-line")].find((node) => node.textContent?.startsWith("Tool sync is off"));
    expect(line).toHaveTextContent("Tool sync is off, so team skills you received don’t reach your AI tools yet. To turn it on, run wenlan rules on in a terminal.");
    expect(region).not.toHaveTextContent("team rules you received");
    // Over the tiles, as on Rules.
    expect(line!.compareDocumentPosition(region.querySelector(".skills-list-tiles")!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("UX-SKILL-SHARE-3: a team server not reached is said in skill words over the tiles, in every language", async () => {
    const unreachable = (command: string, _args: unknown, next: () => unknown) => {
      if (command !== "team_rules_received") return undefined;
      const answer = next() as { teams: { reachable: boolean; fetched_at?: string | null }[] };
      return { ...answer, teams: answer.teams.map((team) => ({ ...team, reachable: false, fetched_at: null })) };
    };
    const lines = {
      en: "Couldn’t reach Harbor’s server. Showing the skills received before.",
      "zh-Hans": "连不上 Harbor 的服务器。这里显示的是之前收到的技能。",
      "zh-Hant": "連不上 Harbor 的伺服器。這裡顯示的是之前收到的技能。",
    };
    for (const [language, line] of Object.entries(lines)) {
      await i18n.changeLanguage(language);
      mount("teammateskills", unreachable);
      expect(await screen.findByText(line)).toHaveClass("rules-received-line");
      cleanup();
    }
  });
});

describe("UX-FIND-4: on a team's side Skills shows only that team's skills", () => {
  it("UX-FIND-4: a joined team's side lists the skills its server sent, matched by address, and none of the person's own", async () => {
    // Another scheme and a trailing slash still name the same server.
    mount("teammateskills", undefined, teamSide({ key: "team:harbor", hosted: false, host: "http://Harbor.example.test/", name: "Harbor" }));
    const release = await skillTiles().findByRole("button", { name: "Open release-checklist, Team: Harbor · Everywhere" });
    expect(release).toBeInTheDocument();
    const tiles = [...screen.getByRole("region", { name: "Skills" }).querySelectorAll(".skills-list-tile")];
    expect(tiles.every((tile) => tile.hasAttribute("data-team"))).toBe(true);
    expect(skillTiles().queryByRole("button", { name: /Fixture team/ })).toBeNull();
    expect(skillTiles().queryByRole("button", { name: /^All · / })).toBeNull();
    expect(screen.queryByRole("tab", { name: "Plugins" })).toBeNull();
    // The search reads only these.
    await userEvent.type(screen.getByRole("searchbox"), "release");
    await waitFor(() => expect(screen.getByRole("region", { name: "Skills" }).querySelectorAll(".skills-list-tile")).toHaveLength(1));
  });

  it("UX-FIND-4: on the hosted team's side a failed read of the skills says so, with Retry, not that there are none", async () => {
    let fail = true;
    mount("ownerteamskills", (command, _args, next) => command === "rules_setup_held_skills" ? (fail ? Promise.reject(new Error("read failed")) : next()) : undefined,
      teamSide({ key: "hosted", hosted: true, host: null, name: "Harbor" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t read the skills you share with the team.");
    expect(screen.queryByText("No skills yet")).toBeNull();
    fail = false;
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await skillTiles().findByRole("button", { name: "Open changelog" })).toBeInTheDocument();
  });

  it("UX-FIND-4: the hosted team's side lists the owner's skills shared with it, the offers and the ones no longer held, and no other", async () => {
    mount("ownerteamskills", undefined, teamSide({ key: "hosted", hosted: true, host: null, name: "Harbor" }));
    const changelog = await skillTiles().findByRole("button", { name: "Open changelog" });
    await waitFor(() => expect(tagsOf(changelog)).toEqual(["Team: Harbor · Everywhere", "Changed since shared"]));
    expect(skillTiles().getByRole("button", { name: "Open old-standup, Team: Harbor · Everywhere" })).toBeInTheDocument();
    // Every tile is one the team has.
    const tiles = [...screen.getByRole("region", { name: "Skills" }).querySelectorAll<HTMLElement>(".skills-list-tile")];
    expect(tiles.every((tile) => [...tile.querySelectorAll(".skills-tile-tag")].some((tag) => tag.textContent?.startsWith("Team: Harbor")))).toBe(true);
  });

  it("UX-FIND-4: a failed or unreached team read says so, with Retry, never that there are no skills", async () => {
    const harbor = teamSide({ key: "hosted", hosted: true, host: null, name: "Harbor" });
    let fail = true;
    mount("ownerteamskills", (command, _args, next) => command === "team_skills_shared" && fail ? Promise.reject(new Error("read failed")) : command === "team_skills_shared" ? next() : undefined, harbor);
    const hosted = await screen.findByRole("alert");
    expect(hosted).toHaveTextContent("Couldn’t read the skills you share with the team.");
    expect(screen.queryByText("No skills yet")).toBeNull();
    fail = false;
    await userEvent.click(within(hosted).getByRole("button", { name: "Try again" }));
    expect(await skillTiles().findByRole("button", { name: "Open changelog" })).toBeInTheDocument();
    cleanup();
    const joined = teamSide({ key: "team:harbor", hosted: false, host: "https://harbor.example.test", name: "Harbor" });
    mount("teammateskills", (command) => command === "team_rules_received" ? Promise.reject(new Error("read failed")) : undefined, joined);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t read the skills this team sent.");
    expect(screen.queryByText("No skills yet")).toBeNull();
  });

  it("UX-FIND-4: a joined team's server not reached says Wenlan keeps trying, and its skills show once it answers", async () => {
    const joined = teamSide({ key: "team:harbor", hosted: false, host: "https://harbor.example.test", name: "Harbor" });
    let reached = false;
    const client = mount("teammateskills", (command, _args, next) => command === "team_rules_received" && !reached
      ? { teams: [{ team: "Harbor", url: "https://harbor.example.test", fetched_at: null, reachable: false, scopes: [], skills: [] }] } : command === "team_rules_received" ? next() : undefined, joined);
    const unreached = (await screen.findByText("Couldn’t reach Harbor’s server, and no skills from it are stored here yet. Wenlan keeps trying.")).closest<HTMLElement>("[role=status]")!;
    expect(within(unreached).queryByRole("button")).toBeNull();
    expect(screen.queryByText("No skills yet")).toBeNull();
    // The screen reads again by itself while the server is not reached.
    expect(receivedRecheckMs(client.getQueryData(["team-rules-received"]))).toBe(RECEIVED_RECHECK_MS);
    reached = true;
    // The next background read (stood in for here) shows the skills, with no press.
    await act(() => client.invalidateQueries({ queryKey: ["team-rules-received"] }));
    expect(await skillTiles().findByRole("button", { name: "Open release-checklist, Team: Harbor · Everywhere" })).toBeInTheDocument();
    expect(receivedRecheckMs(client.getQueryData(["team-rules-received"]))).toBe(false);
  });

  it("UX-TEAM-MEMBER-8: a joined team whose link ended says so, with no button", async () => {
    mount("teammateskills", (command) => command === "team_rules_received"
      ? { teams: [{ team: "Harbor", url: "https://harbor.example.test", fetched_at: null, reachable: false, link_ended: true, scopes: [], skills: [] }] } : undefined,
    teamSide({ key: "team:harbor", hosted: false, host: "https://harbor.example.test", name: "Harbor" }));
    const ended = await screen.findByText("Your link to Harbor stopped working. Ask the team's owner for a new one.");
    expect(ended.closest("[role=status]")!.querySelector("button")).toBeNull();
    expect(screen.queryByText(/Couldn’t reach/)).toBeNull();
    expect(screen.queryByText("No skills yet")).toBeNull();
  });

  it("a joined team not asked yet shows as loading and is read again until asked", async () => {
    const client = mount("teammateskills", (command) => command === "team_rules_received"
      ? { teams: [{ team: "Harbor", url: "https://harbor.example.test", fetched_at: null, reachable: false, not_asked: true, scopes: [], skills: [] }] } : undefined,
    teamSide({ key: "team:harbor", hosted: false, host: "https://harbor.example.test", name: "Harbor" }));
    await waitFor(() => expect(client.getQueryData(["team-rules-received"])).toBeDefined());
    await waitFor(() => expect(screen.getByText("Loading skills…")).toBeInTheDocument());
    expect(screen.queryByText(/Couldn’t reach/)).toBeNull();
    expect(screen.queryByText("No skills yet")).toBeNull();
    expect(receivedRecheckMs(client.getQueryData(["team-rules-received"]))).toBe(RECEIVED_RECHECK_MS);
  });

  it("UX-FIND-4: a search with no match on a joined team's side says so, with Clear search", async () => {
    mount("teammateskills", undefined, teamSide({ key: "team:harbor", hosted: false, host: "https://harbor.example.test", name: "Harbor" }));
    await skillTiles().findByRole("button", { name: "Open release-checklist, Team: Harbor · Everywhere" });
    await userEvent.type(screen.getByRole("searchbox"), "zzz");
    expect(await screen.findByText("No skill matches “zzz”.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Clear search" }));
    expect(await skillTiles().findByRole("button", { name: "Open release-checklist, Team: Harbor · Everywhere" })).toBeInTheDocument();
  });

  it("UX-FIND-4: a team's side shows no count chips, which would count only some of its tiles", async () => {
    mount("ownerteamskills", undefined, teamSide({ key: "hosted", hosted: true, host: null, name: "Harbor" }));
    await skillTiles().findByRole("button", { name: "Open old-standup, Team: Harbor · Everywhere" });
    expect(skillTiles().queryByRole("button", { name: /^(All|Shared) · \d+$/ })).toBeNull();
  });

  it("UX-FIND-4: a failed refresh on the hosted team's side keeps the skills it showed", async () => {
    let fail = false;
    const client = mount("ownerteamskills", (command, _args, next) => fail && ["rules_setup_held_skills", "team_status", "team_skills_shared"].includes(command) ? Promise.reject(new Error("read failed")) : next(),
      teamSide({ key: "hosted", hosted: true, host: null, name: "Harbor" }));
    await skillTiles().findByRole("button", { name: "Open changelog" });
    fail = true;
    await act(() => client.refetchQueries());
    await waitFor(() => expect(client.getQueryCache().getAll().filter((query) => query.state.status === "error").length).toBeGreaterThan(0));
    expect(skillTiles().getByRole("button", { name: "Open changelog" })).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("UX-FIND-4: a team's Skills is laid out as Private's, with its title where the tabs are", async () => {
    mount("teammateskills", undefined, teamSide({ key: "team:harbor", hosted: false, host: "https://harbor.example.test", name: "Harbor" }));
    await skillTiles().findByRole("button", { name: "Open release-checklist, Team: Harbor · Everywhere" });
    const title = screen.getByRole("heading", { level: 1 });
    expect(title).not.toHaveClass("sr-only");
    expect(title.closest("header")).toHaveClass("directory-header");
    expect(screen.getByRole("region", { name: "Skills" }).closest(".directory-panel")).not.toBeNull();
    // Each team tile is laid out as Private's: the name with its chips under it, not squeezed into one row.
    const tile = skillTiles().getByRole("button", { name: "Open release-checklist, Team: Harbor · Everywhere" });
    expect(tile.querySelector(".skills-tile-copy > .skills-tile-title")).toHaveTextContent("Release Checklist");
    expect(tile.querySelector(".skills-tile-copy > .skills-tile-tags")).not.toBeNull();
  });

  it("UX-FIND-4: a joined team's side shows no notice of another team's skill", async () => {
    // Harbor's server sent a skill this computer didn't keep; the Fixture team's side doesn't say so.
    mount("teammateskills", undefined, teamSide({ key: "team:fixture", hosted: false, host: "https://fixture.example.test", name: "Fixture team" }));
    await skillTiles().findByRole("button", { name: /^Open writing-style/ });
    expect(screen.queryByText(/shared a skill this computer didn’t keep/)).toBeNull();
    cleanup();
    mount("teammateskills", undefined, teamSide({ key: "team:harbor", hosted: false, host: "https://harbor.example.test", name: "Harbor" }));
    expect(await screen.findByText(/Harbor shared a skill this computer didn’t keep/)).toBeInTheDocument();
  });

  it("UX-FIND-4: a team with no skills says how one gets there; while the team loads, none of the person's own show", async () => {
    mount("teammateskills", undefined, teamSide({ key: "team:other", hosted: false, host: "https://other.example.test", name: "Other" }));
    expect(await screen.findByText("The team’s owner shares skills from the computer that hosts the team. They show here once shared.")).toBeInTheDocument();
    expect(screen.getByText("No skills yet")).toBeInTheDocument();
    cleanup();
    mount("ownerteamskills", undefined, teamSide({ key: "hosted", hosted: true, host: null, name: "Harbor" }, true));
    await waitFor(() => expect(calls("rules_setup_held_skills")).toEqual([]));
    expect(screen.queryByRole("button", { name: "Open changelog" })).toBeNull();
    expect(screen.queryByText("No skills yet")).toBeNull();
  });
});

describe("UX-SKILL-SHARE-3: the owner shares skills from the Skills page", () => {
  it("UX-SKILL-SHARE-3: a shared skill's tile carries the team chip, and Changed since shared when it changed", async () => {
    mount("ownerteamskills");
    const changelog = await skillTiles().findByRole("button", { name: "Open changelog" });
    await waitFor(() => expect(tagsOf(changelog)).toEqual(["Team: Harbor · Everywhere", "Changed since shared"]));
    expect(tagsOf(skillTiles().getByRole("button", { name: "Open code-review" }))).toEqual(["Team: Harbor · Roadmap only"]);
    // A skill shared that the owner no longer holds is a team tile, to take it back from.
    const old = skillTiles().getByRole("button", { name: "Open old-standup, Team: Harbor · Everywhere" });
    expect(tagsOf(old)).toEqual(["Team: Harbor · Everywhere", "Not in your skills"]);
    expect(skillTiles().getByRole("button", { name: "All · 39" })).toBeInTheDocument();
  });

  it("UX-SKILL-SHARE-3: Update the team's copy sends the owner's copy in one press", async () => {
    mount("ownerteamskills");
    const tab = await openTab("Open changelog");
    expect(await within(tab).findByText("Changed since shared: you changed this skill in an AI tool, and the team still has your earlier copy.")).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("button", { name: "Update the team’s copy" }));
    expect(calls("team_skills_share")).toEqual([{ name: "changelog", space: "everyone" }]);
    expect(await within(tab).findByText("Updated the team’s copy of “changelog” everywhere.")).toHaveAttribute("role", "status");
    await waitFor(() => expect(within(tab).queryByText(/^Changed since shared:/)).toBeNull());
  });

  it("UX-SKILL-SHARE-3: a shared skill's tab offers Update and Stop sharing, never Share with team again", async () => {
    mount("ownerteamskills");
    let tab = await openTab("Open changelog");
    await within(tab).findByRole("button", { name: "Update the team’s copy" });
    expect(within(tab).getByRole("button", { name: "Stop sharing" })).toBeInTheDocument();
    expect(within(tab).queryByRole("button", { name: "Share with team" })).toBeNull();
    cleanup();
    // Shared and unchanged: Stop sharing only.
    mount("ownerteamskills");
    tab = await openTab("Open code-review");
    await within(tab).findByRole("button", { name: "Stop sharing" });
    expect(within(tab).queryByRole("button", { name: /Share with team|Update the team’s copy/ })).toBeNull();
  });

  it("UX-SKILL-SHARE-3: a new share goes to one team Space and can be undone", async () => {
    mount("ownerteamskills");
    const tab = await openTab("Open brainstorming");
    await userEvent.click(await within(tab).findByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog", { name: "Share the skill “brainstorming” with Harbor" });
    expect(within(dialog).queryByText("Replaces the team’s version")).toBeNull();
    await userEvent.click(within(dialog).getByRole("radio", { name: /^One project/ }));
    await userEvent.selectOptions(within(dialog).getByRole("combobox"), "Website");
    await userEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    expect(calls("team_skills_share")).toEqual([{ name: "brainstorming", space: "Website" }]);
    expect(await within(tab).findByText("Shared “brainstorming” with the team in “Website”. Teammates get it at their next sync.")).toBeInTheDocument();
    await waitFor(() => expect(within(tab).getByText("Team: Harbor · Website only")).toBeInTheDocument());
    await userEvent.click(within(tab).getByRole("button", { name: "Undo" }));
    expect(calls("team_skills_unshare")).toEqual([{ name: "brainstorming" }]);
    expect(await within(tab).findByText("Stopped sharing “brainstorming” in “Website”. Teammates’ AI tools lose it at their next sync.")).toBeInTheDocument();
  });

  it("UX-SKILL-SHARE-3: a refused share shows its fixed plain sentence in the dialog", async () => {
    mount("ownerteamskills");
    const tab = await openTab("Open verify-agent-handoffs");
    await userEvent.click(await within(tab).findByRole("button", { name: "Share with team" }));
    const dialog = screen.getByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("“verify-agent-handoffs” is kept for one AI tool only, so it was not shared. Use it in all tools first, then share it.");
  });

  it("UX-SKILL-SHARE-3: Stop sharing asks once, then offers Undo", async () => {
    mount("ownerteamskills");
    const tab = await openTab("Open code-review");
    await userEvent.click(await within(tab).findByRole("button", { name: "Stop sharing" }));
    expect(calls("team_skills_unshare")).toEqual([{ name: "code-review" }]);
    expect(await within(tab).findByText("Stopped sharing “code-review” in “Roadmap”. Teammates’ AI tools lose it at their next sync.")).toBeInTheDocument();
    await waitFor(() => expect(within(tab).queryByText("Team: Harbor · Roadmap only")).toBeNull());
    await userEvent.click(within(tab).getByRole("button", { name: "Undo" }));
    expect(calls("team_skills_share")).toEqual([{ name: "code-review", space: "Roadmap" }]);
  });

  it("UX-SKILL-SHARE-3: a skill no longer held offers only Stop sharing, and its tab says it went", async () => {
    mount("ownerteamskills");
    const tab = await openTab("Open old-standup, Team: Harbor · Everywhere");
    expect(within(tab).getByText("This skill is no longer in your skills, so the team keeps the last copy you shared. Stop sharing it to take it back from the team.")).toBeInTheDocument();
    expect(within(tab).queryByRole("button", { name: "Share with team" })).toBeNull();
    await userEvent.click(within(tab).getByRole("button", { name: "Stop sharing" }));
    expect(calls("team_skills_unshare")).toEqual([{ name: "old-standup" }]);
    expect(await screen.findByText("Stopped sharing “old-standup” everywhere. Teammates’ AI tools lose it at their next sync.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
    expect(screen.getByRole("button", { name: "Back to Skills" })).toBeInTheDocument();
  });
});

describe("UX-SKILL-SHARE-4: the owner answers a change offered to a shared skill", () => {
  it("UX-SKILL-SHARE-4: an offered change is a team tile first among them, saying who offers it", async () => {
    mount("ownerteamskills");
    const offer = await skillTiles().findByRole("button", { name: "Open Change to changelog, Team: Harbor · Everywhere" });
    expect(tagsOf(offer)).toEqual(["Team: Harbor · Everywhere", "Offered by Amy’s AI tool"]);
    expect(tagsOf(skillTiles().getByRole("button", { name: "Open Change to code-review, Team: Harbor · Roadmap only" }))).toEqual(["Team: Harbor · Roadmap only", "Offered by Amy"]);
    const tiles = [...screen.getByRole("region", { name: "Skills" }).querySelectorAll(".skills-list-tile[data-team]")];
    expect(tiles.map((tile) => tile.getAttribute("data-skill"))).toEqual(["Change to changelog", "Change to code-review", "old-standup"]);
    // The person's own skills count as before.
    expect(skillTiles().getByRole("button", { name: "All · 39" })).toBeInTheDocument();
  });

  it("UX-SKILL-SHARE-4: its tab shows each file now and after, and Accept makes it the team's copy", async () => {
    mount("ownerteamskills");
    const tab = await openTab("Open Change to changelog, Team: Harbor · Everywhere");
    const files = within(tab).getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent);
    expect(files).toEqual(["SKILL.md", "examples.md"]);
    expect(within(tab).getByText(/List each change, newest first\./)).toBeInTheDocument();
    expect(within(tab).getByText("New")).toBeInTheDocument();
    await userEvent.click(within(tab).getByRole("button", { name: "Accept" }));
    expect(calls("team_skills_decide")).toEqual([{ id: "skill-offer-amy-changelog", accept: true }]);
    expect(await screen.findByText("Accepted. The team’s copy of “changelog” is now the offered one; teammates get it at their next sync.")).toHaveAttribute("role", "status");
    expect(await screen.findByRole("button", { name: "Back to Skills" })).toBeInTheDocument();
  });

  it("UX-SKILL-SHARE-4: an offer on a copy that changed since can only be set aside", async () => {
    mount("ownerteamskills");
    const tab = await openTab("Open Change to code-review, Team: Harbor · Roadmap only");
    expect(within(tab).getByText("The team’s copy changed after this was offered. Choose Not now and ask Amy to offer again.")).toBeInTheDocument();
    expect(within(tab).queryByRole("button", { name: "Accept" })).toBeNull();
    await userEvent.click(within(tab).getByRole("button", { name: "Not now" }));
    expect(calls("team_skills_decide")).toEqual([{ id: "skill-offer-amy-review", accept: false }]);
    expect(await screen.findByText("Set aside. The team’s copy of “code-review” stays as it was.")).toBeInTheDocument();
  });

  it("UX-SKILL-SHARE-4: a refused answer says why and gives the terminal command", async () => {
    mount("ownerteamskills", (command) => {
      if (command === "team_skills_decide") throw new Error("The team's copy changed after this was offered.");
      return undefined;
    });
    const tab = await openTab("Open Change to changelog, Team: Harbor · Everywhere");
    await userEvent.click(within(tab).getByRole("button", { name: "Accept" }));
    const alert = await within(tab).findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t answer this: The team's copy changed after this was offered.");
    expect(alert).toHaveTextContent("wenlan team skills decide skill-offer-amy-changelog --accept");
  });
});

describe("UX-SKILL-SHARE-4: the owner's skill after a teammate's change was accepted", () => {
  /** The owner's list, with the team's copy of code-review holding Amy's accepted change. */
  const withTeammateChange: Answer = (command, _args, next) => command === "team_skills_shared"
    ? Promise.resolve(next() as Promise<{ skills: { name: string }[] }>).then((shared) => ({ ...shared,
      skills: shared.skills.map((row) => row.name === "code-review"
        ? { ...row, teammate_change: { author_name: "Amy", accepted_at: new Date(Date.now() - 2 * 86_400_000).toISOString() } } : row) }))
    : undefined;

  it("UX-SKILL-SHARE-4: the tile and tab say whose change the team's copy has, and Update asks Replace before sending", async () => {
    const { confirmAction } = await import("../../../lib/confirmAction");
    mount("ownerteamskills", withTeammateChange);
    const tile = await skillTiles().findByRole("button", { name: "Open code-review" });
    await waitFor(() => expect(tagsOf(tile)).toEqual(["Team: Harbor · Roadmap only", "Team has a teammate’s change"]));
    const tab = await openTab("Open code-review");
    expect(await within(tab).findByText(/^The team’s copy has Amy’s change, accepted .+, so it differs from your own skill\. Your own skill stays as it is\.$/)).toBeInTheDocument();
    expect(within(tab).queryByText(/team still has your earlier copy/)).toBeNull();
    vi.mocked(confirmAction).mockClear();
    vi.mocked(confirmAction).mockResolvedValueOnce(false);
    await userEvent.click(within(tab).getByRole("button", { name: "Update the team’s copy" }));
    expect(vi.mocked(confirmAction).mock.calls[0]).toEqual([
      "Replace the team’s copy of “code-review” with your own? The team’s copy has a teammate’s change you accepted, and teammates lose it at their next sync. This can’t be undone.",
      expect.objectContaining({ confirm: "Replace" })]);
    expect(calls("team_skills_share")).toEqual([]);
    await userEvent.click(within(tab).getByRole("button", { name: "Update the team’s copy" }));
    expect(calls("team_skills_share")).toEqual([{ name: "code-review", space: "Roadmap", replace: true }]);
  });

  it("UX-SKILL-SHARE-4: an offer on a skill no longer shared says so, lists no files, and can only be set aside", async () => {
    mount("ownerteamskills", (command, _args, next) => command === "team_skills_shared"
      ? Promise.resolve(next() as Promise<{ offers: { name: string }[] }>).then((shared) => ({ ...shared,
        offers: shared.offers.map((offer) => offer.name === "code-review" ? { ...offer, stale: true, not_shared: true, changes: [] } : offer) }))
      : undefined);
    const tab = await openTab("Open Change to code-review, Team: Harbor · Roadmap only");
    expect(within(tab).getByText("“code-review” is no longer shared with the team, so this change can’t be accepted. Choose Not now to clear it.")).toBeInTheDocument();
    expect(within(tab).queryByRole("heading", { level: 2 })).toBeNull();
    expect(within(tab).queryByRole("button", { name: "Accept" })).toBeNull();
    expect(within(tab).getByRole("button", { name: "Not now" })).toBeInTheDocument();
  });
});

describe("UX-SKILL-SHARE-3: refusal sentences", () => {
  it("UX-SKILL-SHARE-3: each refusal code reads as its fixed sentence in every language, and an unknown one as the daemon's", async () => {
    const t = i18n.t.bind(i18n);
    const codes = ["not_your_skill", "one_tool_only", "one_space_only", "bad_name", "no_skill_md", "runnable_file", "not_text", "unsafe_path", "hidden_text",
      "extra_settings", "front_matter", "looks_like_key", "too_large", "not_team_space", "shared_elsewhere", "not_shared", "place_full", "unreadable", "teammate_change", "only_person", "no_team"];
    for (const language of ["en", "zh-Hans", "zh-Hant"]) {
      await i18n.changeLanguage(language);
      for (const code of codes) {
        const said = teamSkillRefusal(t, new TeamRulesShareError("daemon sentence", code), "ship", "everyone");
        expect(said, `${language} ${code}`).not.toBe("daemon sentence");
        expect(said).not.toMatch(/\{\{|wenlan team/);
      }
    }
    await i18n.changeLanguage("en");
    expect(teamSkillRefusal(t, new TeamRulesShareError("Something new.", "brand_new"), "ship", "everyone")).toBe("Something new.");
    expect(teamSkillRefusal(t, new TeamRulesShareError("No code.", null), "ship", "everyone")).toBe("No code.");
  });
});
