// SPDX-License-Identifier: AGPL-3.0-only
// UX-FIND-4: every screen, opened with a team chosen. A team's side kept
// showing nothing, or the person's own things, one screen at a time (#1915,
// #1944, #1971, #2002, #2306), so this one table covers all of them. A new
// screen does not compile until it says here what a team sees on it.
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { invoke } from "@tauri-apps/api/core";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createOwnerRulesFixture, OWNER_SKILLS } from "../../../../tooling/preview/rulesOwnerFixture";
import { i18n } from "../../i18n";
import { recentTeamPageId, recordRecentPageVisit } from "../../lib/recentPages";
import { recordRecentSpaceVisit } from "../../lib/recentSpaces";
import { pinPage, unpinPage } from "./navigation/pinnedPages";
import type { View } from "./navigation/viewState";

// jsdom has neither; the theme reads the first at import, the map needs WebGL.
vi.hoisted(() => {
  window.matchMedia = ((media: string) => ({ matches: false, media, addEventListener: () => {}, removeEventListener: () => {} })) as unknown as typeof window.matchMedia;
});
vi.mock("./AtlasView", () => ({ default: () => <div /> }));
import Main from "./Main";

type Screen = {
  readonly view: View;
  /** What the team has there, by its words. */
  readonly shows: readonly string[];
  /** The tile to open from the list, and what its tab then shows. */
  readonly tile?: { readonly name: RegExp; readonly shows: string };
};
/** A screen no team's side has: whose it is instead. */
type NotATeams = { readonly notATeams: string };

const SCREENS: Record<View["kind"], readonly Screen[] | NotATeams> = {
  home: [{ view: { kind: "home" }, shows: ["Crew plan", "Crew published"] }],
  activity: [{ view: { kind: "activity" }, shows: ["Crew wrote", "Crew published"] }],
  pages: [
    { view: { kind: "pages" }, shows: ["Crew plan", "Crew published"] },
    { view: { kind: "pages", section: "rules" }, shows: ["Crew rule"], tile: { name: /^Crew rule/, shows: "Crew rule line." } },
    { view: { kind: "pages", section: "skills" }, shows: ["Code Review"], tile: { name: /^Open code-review/, shows: "code-review" } },
  ],
  "rule-tile": { notATeams: "opened from Rules, above" },
  "skill-tile": { notATeams: "opened from Skills, above" },
  spaces: [{ view: { kind: "spaces" }, shows: ["Harbour", "Crew published"] }],
  space: [{ view: { kind: "space", spaceId: null, spaceName: "Harbour" }, shows: ["Harbour", "Crew plan"] }],
  page: [{ view: { kind: "page", pageId: "p-team" }, shows: ["Crew plan"] }],
  "team-page": [{ view: { kind: "team-page", teamId: "crew", pageId: "t1" }, shows: ["Crew published", "Crew words."] }],
  "page-draft": [{ view: { kind: "page-draft", space: "Harbour" }, shows: ["New page"] }],
  "about-you": { notATeams: "the person's own page, never shared with a team (UX-YOU-4)" },
  graph: { notATeams: "the whole library's map; the team's sidebar leaves it out" },
  entities: { notATeams: "the whole library's topics; the team's sidebar leaves them out" },
  entity: { notATeams: "one topic of the whole library" },
  thing: { notATeams: "one thing of the whole library" },
  memory: { notATeams: "one of the person's own memories" },
  sources: { notATeams: "this computer's folders and files" },
  "source-document": { notATeams: "one of this computer's files" },
  "distill-review": { notATeams: "what waits for the person; the window goes to Private for it" },
  skills: { notATeams: "other people's skills, from skills.sh" },
  settings: { notATeams: "this computer's settings" },
  "connect-agent": { notATeams: "this computer's AI tools" },
  import: { notATeams: "the person's own chats" },
  "first-use": { notATeams: "the first steps of a new library" },
};

const at = "2026-12-30T10:00:00Z";
const TEAM = { id: "crew", name: "Harbour crew" };
const page = (id: string, title: string, space: string | null) => ({
  id, title, summary: null, content: `${title} text.`, entity_id: null, domain: space, space, source_memory_ids: [], version: 1,
  status: "active", created_at: at, last_compiled: at, last_modified: at, storage_path: `${title}.md`,
});
const PAGES = [page("p-team", "Crew plan", "Harbour"), page("p-mine", "Secret diary", "Secret Home"), page("p-loose", "Secret note", null)];
/** Opened lately and not starred, so they stand under Recent. */
const OPENED = [page("p-team-2", "Crew list", "Harbour"), page("p-mine-2", "Secret list", null)];
const ALL = [...PAGES, ...OPENED];
const SPACES = ["Harbour", "Secret Home"].map((name) => ({
  id: `s-${name}`, name, description: null, suggested: false, starred: false, sort_order: 0, memory_count: 1, entity_count: 0, created_at: 1, updated_at: 1,
}));
const wrote = (id: number, title: string) => ({
  id, timestamp: Math.floor(Date.now() / 1000) - 60, agent_name: "claude-code", action: "store", memory_ids: null, query: null, detail: null, memory_titles: [title],
});
const SHARED_SKILL = "code-review";
/** The person's own things: none of them on a team's side. Their skills, rules
 *  and Spaces that ask about rules come from the fixture, the rest is called Secret. */
const OWN = {
  secret: /Secret/,
  askedRules: /New rules from your pages/,
  askedFolders: /Organize pages by Space/,
  rules: /Working together/,
  skills: new RegExp(OWNER_SKILLS.map((skill) => skill.name.replaceAll("-", " ")).filter((name) => name !== "code review" && name.includes(" ")).join("|"), "i"),
};
/** What a screen says when it has lost the thing, or never found it. */
const EMPTY = /No (rules|skills|pages|activity) yet|is no longer here/;

/** A library with the person's own things and one team's, which this computer hosts or joined. */
function library(hosted: boolean, setUp = true) {
  const own = createOwnerRulesFixture();
  const person = { id: "ana", name: "Ana", owner: hosted };
  const published = { id: "t1", title: "Crew published", space: null, published_by: person, published_at: at };
  const share = { kind: "space", target: "Harbour", folder: "", team: TEAM, member_id: "me", member_name: "Me", members: [], ...hosted ? { hosted: true } : { host: "http://crew.test" } };
  const place = { kind: "everywhere" };
  const markdown = "## Crew rule\n\n- Crew rule line.\n";
  return async (command: string, raw?: unknown) => {
    const args = raw as Record<string, unknown> | undefined;
    switch (command) {
      case "team_status": return { team: hosted ? TEAM : null, members: [], spaces: hosted ? ["Harbour"] : [], everyone: [], listening: hosted ? "127.0.0.1:7879" : null, url: null, suggested_urls: [], remote: null };
      case "team_memberships": return hosted ? [] : [{ url: "http://crew.test", team: TEAM }];
      case "list_shares": return { shares: [share] };
      case "list_spaces": return SPACES;
      case "get_space": return SPACES.find((space) => space.name === args?.name) ?? null;
      case "list_pages":
      case "list_pages_explicit_browse":
        return args?.offset || (args?.status ?? "active") !== "active" ? [] : ALL.filter((one) => !args?.domain || one.space === args.domain);
      case "get_page":
      case "get_page_explicit_browse": return ALL.find((one) => one.id === args?.id) ?? null;
      case "list_agent_activity": {
        const spaces = args?.spaces as string[] | null;
        return [["Harbour", wrote(1, "Crew wrote")] as const, ["Secret Home", wrote(2, "Secret wrote")] as const].filter(([space]) => !spaces || spaces.includes(space)).map(([, row]) => row);
      }
      case "rules_setup_status": return setUp ? own(command, args, false) : { enabled: false, adopted: false, can_adopt: false, can_restore: false, in_sync: false, sync_needed: false, proposals: [], tools: [] };
      case "list_agents": return [];
      case "get_space_folders": return null;
      case "get_activity": return { state: "idle", last_activity_at: null, assets: [], everyday: { state: "ready" }, synthesis: { state: "ready" } };
      case "list_recent_changes":
      case "list_registered_sources":
      case "list_indexed_files": return [];
      case "team_joined_library": return { teams: [{ team: TEAM, library: { state: "ready", team_pages: [published], spaces: [] } }] };
      case "team_joined_page": return { state: "ready", page: { ...published, body: "Crew words.", read_only: true }, sources: { page_id: "t1", sources: [] } };
      case "team_rules_shared": return { team: TEAM.name, scopes: [{ space: "everyone", head: "h", markdown }] };
      case "team_skills_shared": return { team: TEAM.name, skills: [{ name: SHARED_SKILL, space: "everyone", revision: "r1" }] };
      case "team_rules_received": return { teams: hosted ? [] : [{ team: TEAM.name, url: "http://crew.test", fetched_at: at, reachable: true, scopes: [{ place, approved_at: at, markdown }],
        skills: [{ name: SHARED_SKILL, place, approved_at: at, description: "Reviews a change.", text: `---\nname: ${SHARED_SKILL}\ndescription: Reviews a change.\n---\n\nRead it all.\n` }] }] };
      default: return own(command, args, false);
    }
  };
}

const text = () => document.body.textContent ?? "";
const theTeamsAlone = () => {
  for (const own of Object.values(OWN)) expect(text()).not.toMatch(own);
  expect(text()).not.toMatch(EMPTY);
};
/** What stands between the sidebar's headings Starred or Recent and the next one. */
const under = (heading: string) => screen.getByRole("button", { name: heading }).parentElement?.textContent ?? "";
function open(view: View, side: string, hosted: boolean, setUp = true) {
  localStorage.setItem("wenlan-scope", side);
  // Starred and Recent hold both sides' things on this computer.
  for (const one of PAGES) pinPage(one);
  for (const one of ALL) recordRecentPageVisit(one);
  for (const one of SPACES) recordRecentSpaceVisit(one);
  vi.mocked(invoke).mockImplementation(library(hosted, setUp) as typeof invoke);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><Main initialView={view} /></QueryClientProvider>);
  return client;
}

describe("UX-FIND-4: every screen with a team chosen shows that team's things and none of the person's own", () => {
  beforeEach(async () => {
    localStorage.clear();
    for (const one of PAGES) unpinPage(one.id);
    await i18n.changeLanguage("en");
  });

  const screens = Object.entries(SCREENS).flatMap(([kind, on]) => "notATeams" in on ? [] : on.map((one) => [`${kind}${"section" in one.view ? ` ${one.view.section}` : ""}`, one] as const));
  describe.each([["this computer hosts", true, "hosted"], ["joined from here", false, "team:crew"]])("a team %s", (_, hosted, side) => {
    it.each(screens)("%s", async (_name, { view, shows, tile }) => {
      const client = open(view, side, hosted);
      await waitFor(() => { for (const one of shows) expect(document.querySelector("main")).toHaveTextContent(one); }, { timeout: 5000 });
      // Every read has answered, so nothing of theirs is still on its way.
      await waitFor(() => expect(client.isFetching()).toBe(0), { timeout: 5000 });
      theTeamsAlone();
      if (!tile) return;
      await userEvent.click(screen.getByRole("button", { name: tile.name }));
      await waitFor(() => expect(document.querySelector("main")).toHaveTextContent(tile.shows));
      theTeamsAlone();
    }, 20_000);
  });

  it.each([["hosted", true, "Crew", "Secret"], ["team:crew", false, "Crew", "Secret"], ["private", true, "Secret", "Crew"]])("Starred and Recent, on the %s side", async (side, hosted, there, elsewhere) => {
    open({ kind: "activity" }, side, hosted);
    await waitFor(() => { for (const heading of ["Starred", "Recent"]) expect(under(heading)).toContain(there); }, { timeout: 5000 });
    for (const heading of ["Starred", "Recent"]) expect(under(heading)).not.toContain(elsewhere);
  }, 20_000);

  // It lives on the team's server and is in no list of this library, so both left it out.
  it.each([["hosted", true], ["team:crew", false]])("a page published to the team, opened before, is in Recent and in Search on the %s side", async (side, hosted) => {
    const taken = { id: recentTeamPageId("crew", "gone"), title: "Crew taken back", status: "active" as const };
    recordRecentPageVisit(taken);
    recordRecentPageVisit({ ...taken, id: recentTeamPageId("others", "t1"), title: "Secret team page" });
    open({ kind: "team-page", teamId: "crew", pageId: "t1" }, side, hosted);
    await waitFor(() => expect(under("Recent")).toContain("Crew published"), { timeout: 5000 });
    expect(under("Recent")).not.toMatch(/taken back|Secret/);
    // This library keeps no history of it to ask for.
    expect(vi.mocked(invoke).mock.calls.filter(([command, args]) => command === "get_page_revisions" && JSON.stringify(args).includes("team-page"))).toEqual([]);
    await userEvent.click(screen.getByRole("button", { name: "Activity" }));
    await waitFor(() => expect(document.querySelector("main")).not.toHaveTextContent("Crew words."));
    await userEvent.click(within(screen.getByRole("group", { name: "Recent" })).getByRole("button", { name: "Crew published" }));
    await waitFor(() => expect(document.querySelector("main")).toHaveTextContent("Crew words."));
    await userEvent.click(screen.getByRole("button", { name: "Activity" }));
    await userEvent.click(screen.getByRole("button", { name: /^Search/ }));
    const search = await screen.findByRole("region", { name: "Recently opened" });
    await userEvent.click(await within(search).findByRole("button", { name: /Crew published/ }));
    await waitFor(() => expect(document.querySelector("main")).toHaveTextContent("Crew words."));
  }, 20_000);

  it("Recent keeps an unreachable page until the team says it is no longer shared", async () => {
    recordRecentPageVisit({ id: recentTeamPageId("crew", "t1"), title: "Crew published", status: "active" });
    open({ kind: "activity" }, "team:crew", false);
    const answer = library(false);
    let state = "unreachable";
    vi.mocked(invoke).mockImplementation((async (command: string, args?: unknown) =>
      command === "team_joined_page" ? { state } : answer(command, args)) as typeof invoke);
    const recent = within(await screen.findByRole("group", { name: "Recent" }));
    await userEvent.click(await recent.findByRole("button", { name: "Crew published" }));
    await screen.findByText("Can't reach the team server right now.");
    expect(under("Recent")).toContain("Crew published");
    state = "not_shared";
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    await screen.findByText("This page is no longer shared with you.");
    expect(under("Recent")).not.toContain("Crew published");
  }, 20_000);

  it("Recent fills the third row when the team takes back the clicked page", async () => {
    const client = open({ kind: "activity" }, "team:crew", false);
    await waitFor(() => expect(under("Recent")).toContain("Crew list"));
    const team_pages = ["Crew three", "Crew two", "Crew published"].map((title, index) => ({ id: `t${3 - index}`, title }));
    const answer = library(false);
    vi.mocked(invoke).mockImplementation((async (command: string, args?: unknown) =>
      command === "team_joined_page" ? { state: "not_shared" } : answer(command, args)) as typeof invoke);
    act(() => {
      client.setQueryData(["team-joined-library"], { teams: [{ team: TEAM, library: { state: "ready", team_pages, spaces: [] } }] });
      const now = Date.now();
      for (const [index, one] of team_pages.entries()) {
        recordRecentPageVisit({ ...one, id: recentTeamPageId("crew", one.id), status: "active" }, { now: now - 2 + index });
      }
    });
    await waitFor(() => expect(under("Recent")).toBe("RecentCrew publishedCrew twoCrew three"));
    await userEvent.click(within(screen.getByRole("group", { name: "Recent" })).getByRole("button", { name: "Crew published" }));
    await screen.findByText("This page is no longer shared with you.");
    expect(under("Recent")).toBe("RecentCrew twoCrew threeCrew list");
  }, 20_000);

  it("a row clicked in the team's Recent does not empty Private's", async () => {
    recordRecentPageVisit({ id: recentTeamPageId("crew", "t1"), title: "Crew published", status: "active" });
    open({ kind: "activity" }, "hosted", true);
    await userEvent.click(await within(await screen.findByRole("group", { name: "Recent" })).findByRole("button", { name: "Crew published" }));
    await waitFor(() => expect(document.querySelector("main")).toHaveTextContent("Crew words."));
    await userEvent.click(screen.getByRole("button", { name: /Harbour crew/ }));
    await userEvent.click(await screen.findByRole("menuitemradio", { name: /Private/ }));
    await waitFor(() => expect(under("Recent")).toContain("Secret list"), { timeout: 5000 });
  }, 20_000);

  it("a start before the pages are listed opens the last page of the library, not a team's", async () => {
    localStorage.setItem("wenlan-home-retired", "1");
    const answer = library(true);
    vi.mocked(invoke).mockImplementation((async (command: string, args?: unknown) => command.startsWith("list_pages") ? new Promise(() => {}) : answer(command, args)) as typeof invoke);
    localStorage.setItem("wenlan-scope", "private");
    recordRecentPageVisit(OPENED[1], { now: Date.now() - 1000 });
    recordRecentPageVisit({ id: recentTeamPageId("crew", "t1"), title: "Crew published", status: "active" });
    render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Main /></QueryClientProvider>);
    await waitFor(() => expect(document.querySelector("main")).toHaveTextContent("Secret list text."), { timeout: 5000 });
  }, 20_000);

  it("Private does not reopen a synced team page before the pages are listed", async () => {
    localStorage.setItem("wenlan-home-retired", "1");
    localStorage.setItem("wenlan-scope", "private");
    const answer = library(false);
    vi.mocked(invoke).mockImplementation((async (command: string, args?: unknown) =>
      command.startsWith("list_pages") ? new Promise(() => {}) : answer(command, args)) as typeof invoke);
    recordRecentPageVisit(OPENED[0]);
    render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><Main /></QueryClientProvider>);
    const main = document.querySelector("main");
    await waitFor(() => expect(main).toHaveTextContent(/Loading pages…|Crew list text\./), { timeout: 5000 });
    expect(main).not.toHaveTextContent("Crew list text.");
  }, 20_000);

  it("a team's page opened before is not in Recent on Private", async () => {
    recordRecentPageVisit({ id: recentTeamPageId("crew", "t1"), title: "Crew published", status: "active" });
    open({ kind: "activity" }, "private", true);
    await waitFor(() => expect(under("Recent")).toContain("Secret list"), { timeout: 5000 });
    expect(text()).not.toContain("Crew published");
  }, 20_000);

  // Without this, a renamed fixture would make the checks above pass on nothing.
  it.each([
    [{ kind: "pages" }, OWN.secret],
    [{ kind: "pages" }, OWN.askedFolders],
    [{ kind: "activity" }, OWN.secret],
    [{ kind: "pages", section: "rules" }, OWN.askedRules],
    [{ kind: "pages", section: "rules" }, OWN.askedRules, false],
    [{ kind: "pages", section: "rules" }, OWN.rules],
    [{ kind: "pages", section: "skills" }, OWN.skills],
  ] as [View, RegExp, boolean?][])("on Private the person's own things are there: %o", async (view: View, own: RegExp, setUp = true) => {
    open(view, "private", true, setUp);
    await waitFor(() => expect(text()).toMatch(own), { timeout: 5000 });
  }, 20_000);
});
