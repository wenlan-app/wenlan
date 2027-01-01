// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { i18n } from "../../../i18n";
import type { JoinedTeamLibraries } from "../../../lib/tauri";
import { JoinedTeamLibraryGroups, JoinedTeamPages, shownJoinedTeamPages, useShownJoinedPageCount } from "./joinedLibrary";
import { ScopeProvider, type ScopeState } from "./scope";
import type { TeamGroup } from "./TeamPage";
import { isWebBuild } from "../../../web/runtime";
import { setExperiment } from "../../../lib/experiments";

vi.mock("../../../web/runtime", async (original) => ({ ...await original<typeof import("../../../web/runtime")>(), isWebBuild: vi.fn(() => false) }));

const api = vi.hoisted(() => ({ teamJoinedLibrary: vi.fn() }));
vi.mock("../../../lib/tauri", async (original) => ({
  ...await original<typeof import("../../../lib/tauri")>(),
  teamJoinedLibrary: api.teamJoinedLibrary,
}));

const acme: TeamGroup = { key: "team:team-1", team: { id: "team-1", name: "Acme" }, hosted: false, owner: false, host: "http://100.70.1.2:7879", shares: [] };
const hosted: TeamGroup = { key: "hosted", team: { id: "team-9", name: "Mine" }, hosted: true, owner: true, host: null, shares: [] };

const library: JoinedTeamLibraries = {
  teams: [{
    team: { id: "team-1", name: "Acme" },
    library: {
      state: "ready",
      team_pages: [{ id: "p-whole", title: "Release checklist", space: null, published_by: { id: "m1", name: "Qi", owner: false }, published_at: "2026-11-30T10:00:00Z" }],
      spaces: [{
        space: { id: "s1", name: "Product", restricted: false },
        pages: [{ id: "p-space", title: "Pricing notes", space: "s1", published_by: null, published_at: "2026-11-30T12:00:00Z" }],
      }],
    },
  }],
};

function scopeFor(team: TeamGroup | null): ScopeState {
  return { teams: team ? [team] : [], team, setScope: () => {}, teamSpaces: new Set(), inScope: () => true, teamWritable: [] };
}

function wrap(team: TeamGroup | null, node: ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><ScopeProvider value={scopeFor(team)}>{node}</ScopeProvider></QueryClientProvider>);
}

beforeEach(async () => {
  await i18n.changeLanguage("en");
  localStorage.clear();
  vi.mocked(isWebBuild).mockReturnValue(false);
  api.teamJoinedLibrary.mockReset().mockResolvedValue(library);
});

describe("a joined team's pages on its Home and Docs", () => {
  it.each([["web", true, true], ["desktop", false, true], ["desktop, old sidebar", false, false]])("UX-TEAM-MEMBER-6 keeps joined pages off Private and counts and opens them on the selected side (%s)", async (_where, web, newSidebar) => {
    vi.mocked(isWebBuild).mockReturnValue(web);
    setExperiment("new-sidebar", newSidebar);
    function Count() { return <span data-testid="count">{useShownJoinedPageCount()}</span>; }
    const open = vi.fn();
    const privateView = wrap(null, <><Count /><JoinedTeamLibraryGroups onOpenPage={open} /></>);
    // Judged once the library is in, or nothing would show either way.
    await vi.waitFor(() => expect(api.teamJoinedLibrary).toHaveBeenCalled());
    await act(async () => { await new Promise((done) => setTimeout(done, 0)); });
    expect(screen.getByTestId("count")).toHaveTextContent("0");
    expect(screen.queryByTestId("team-joined-library")).not.toBeInTheDocument();
    privateView.unmount();
    wrap(acme, <><Count /><JoinedTeamLibraryGroups onOpenPage={open} /></>);
    expect(await screen.findByTestId("team-joined-library")).toBeInTheDocument();
    expect(screen.getByTestId("count")).toHaveTextContent("2");
    await userEvent.click(screen.getByRole("button", { name: "Pricing notes" }));
    expect(open).toHaveBeenCalledWith("team-1", "p-space");
  });
  it("UX-TEAM-MEMBER-6 lists the shown team's whole-team and Space pages, newest send first", () => {
    const rows = shownJoinedTeamPages(library, acme);
    expect(rows.map((row) => [row.page.title, row.space, row.teamId])).toEqual([
      ["Pricing notes", "Product", "team-1"],
      ["Release checklist", null, "team-1"],
    ]);
    // Private lists none, and a team lists only its own.
    expect(shownJoinedTeamPages(library, null)).toEqual([]);
    expect(shownJoinedTeamPages(library, hosted)).toEqual([]);
    // A browser has no side switch: it shows every joined team's pages.
    expect(shownJoinedTeamPages(library, "every").map((row) => row.page.id)).toEqual(["p-space", "p-whole"]);
    expect(shownJoinedTeamPages({ teams: [{ team: { id: "team-1", name: "Acme" }, library: { state: "unreachable", reason: "x" } }] }, acme)).toEqual([]);
  });

  it("UX-TEAM-MEMBER-6 shows the pages published to the hosted team on its side only", async () => {
    const mine: JoinedTeamLibraries = { teams: [
      { team: hosted.team, library: library.teams[0].library },
      // The desktop window also joined this one: it stays off the hosted side.
      { team: acme.team, library: { state: "ready", team_pages: [], spaces: [{ space: { id: "s2", name: "Production", restricted: false }, pages: [] }] } },
    ] };
    expect(shownJoinedTeamPages(mine, hosted).map((row) => row.page.id)).toEqual(["p-space", "p-whole"]);
    api.teamJoinedLibrary.mockResolvedValue(mine);
    const teamSide = wrap(hosted, <JoinedTeamLibraryGroups filter="prod" />);
    expect(await screen.findByRole("heading", { name: "Product" })).toBeInTheDocument();
    expect(screen.queryByText("Release checklist")).not.toBeInTheDocument();
    expect(screen.queryByText("Production")).not.toBeInTheDocument();
    teamSide.unmount();
    // Private shows no team's pages, hosted or joined.
    const client = new QueryClient();
    render(<QueryClientProvider client={client}><ScopeProvider value={{ ...scopeFor(null), teams: [hosted] }}><JoinedTeamLibraryGroups /></ScopeProvider></QueryClientProvider>);
    await vi.waitFor(() => expect(client.isFetching()).toBe(0));
    expect(screen.queryByText("Release checklist")).not.toBeInTheDocument();
    expect(screen.queryByText("Production")).not.toBeInTheDocument();
  });

  it("UX-TEAM-MEMBER-6 shows the pages on the team's Home and opens the team's read-only copy", async () => {
    const open = vi.fn();
    wrap(acme, <JoinedTeamPages variant="home" onOpenPage={open} />);
    const list = await screen.findByTestId("joined-team-pages");
    expect(within(list).getByRole("heading", { name: "Team pages" })).toBeInTheDocument();
    expect(within(list).getByText("Release checklist")).toBeInTheDocument();
    expect(within(list).getByText(/Whole team · Qi/)).toBeInTheDocument();
    await userEvent.click(within(list).getByText("Pricing notes"));
    expect(open).toHaveBeenCalledWith("team-1", "p-space");
  });

  it("UX-TEAM-MEMBER-6 shows the pages in the team's Docs", async () => {
    const open = vi.fn();
    wrap(acme, <JoinedTeamPages variant="docs" onOpenPage={open} />);
    const list = await screen.findByTestId("joined-team-pages");
    await userEvent.click(within(list).getByRole("button", { name: /Release checklist/ }));
    expect(open).toHaveBeenCalledWith("team-1", "p-whole");
  });

  it("UX-TEAM-MEMBER-6 shows nothing on Private and never asks the team server there", async () => {
    wrap(null, <JoinedTeamPages variant="home" onOpenPage={vi.fn()} />);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByTestId("joined-team-pages")).not.toBeInTheDocument();
    expect(api.teamJoinedLibrary).not.toHaveBeenCalled();
  });

  it("UX-TEAM-MEMBER-3 says plainly when the team server is out of reach", async () => {
    api.teamJoinedLibrary.mockResolvedValue({ teams: [{ team: { id: "team-1", name: "Acme" }, library: { state: "unreachable", reason: "connect refused 100.70.1.2" } }] });
    wrap(acme, <JoinedTeamPages variant="docs" onOpenPage={vi.fn()} />);
    const status = await screen.findByRole("status");
    expect(status).toHaveTextContent("Can't reach the team server right now.");
    expect(status).not.toHaveTextContent("100.70");
  });

  it("UX-TEAM-MEMBER-8 says the link stopped working, not that the server is away", async () => {
    api.teamJoinedLibrary.mockResolvedValue({ teams: [{ team: { id: "team-1", name: "Acme" }, library: { state: "unreachable", reason: "link_ended" } }] });
    wrap(acme, <JoinedTeamPages variant="docs" onOpenPage={vi.fn()} />);
    expect(await screen.findByRole("status")).toHaveTextContent("Your link to Acme stopped working. Ask the team's owner for a new one.");
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
  });
});
