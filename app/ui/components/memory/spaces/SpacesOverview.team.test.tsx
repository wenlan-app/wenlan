// SPDX-License-Identifier: AGPL-3.0-only
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { i18n } from "../../../i18n";
import { makeSpace, renderOverview, labels, createQueryClient } from "./SpacesOverview.testUtils";
import { ScopeProvider, type ScopeState } from "../team/scope";
import { QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import { SpacesOverview } from "./SpacesOverview";

const api = vi.hoisted(() => ({
  listSpaces: vi.fn(),
  listPages: vi.fn(),
  listShares: vi.fn(),
  createSpace: vi.fn(),
  teamLibraryCreateSpace: vi.fn(),
  teamLibrarySpaces: vi.fn(),
  teamJoinedLibrary: vi.fn(),
}));
vi.mock("../../../lib/tauri", () => api);

const share = (target: string, extra: object) => ({
  kind: "space", target, folder: "", member_id: "me", member_name: "Me", members: [], ...extra,
});

beforeEach(async () => {
  vi.clearAllMocks();
  await i18n.changeLanguage("en");
  api.listPages.mockResolvedValue([]);
  api.teamJoinedLibrary.mockResolvedValue({ teams: [] });
  api.teamLibraryCreateSpace.mockResolvedValue({ result: "space", space: { id: "team-space", name: "Docs", restricted: false } });
  api.teamLibrarySpaces.mockResolvedValue([]);
  api.listSpaces.mockResolvedValue([
    makeSpace({ id: "a", name: "Reading", sort_order: 0 }),
    makeSpace({ id: "b", name: "Product", sort_order: 1 }),
  ]);
});

const acmeSide: ScopeState = {
  teams: [],
  team: { key: "team:t1", team: { id: "t1", name: "Acme" }, hosted: false, owner: false, host: "https://team.example.com", shares: [] },
  setScope: () => undefined,
  teamSpaces: new Set(),
  inScope: () => true,
  teamWritable: [],
};
const renderAcmeSide = (open: () => void) => render(
  <QueryClientProvider client={createQueryClient()}>
    <ScopeProvider value={acmeSide}>
      <SpacesOverview labels={labels} onSelectSpace={() => undefined} onOpenTeamPage={open} />
    </ScopeProvider>
  </QueryClientProvider>,
);

describe("SpacesOverview team groups", () => {
  it("UX-SHARE-5 lists the hosted team's Spaces with their pages, and opens those", async () => {
    api.listShares.mockResolvedValue([]);
    api.listSpaces.mockResolvedValue([]);
    api.teamJoinedLibrary.mockResolvedValue({
      teams: [{
        team: { id: "t1", name: "Acme" },
        library: {
          state: "ready",
          team_pages: [],
          spaces: [{
            space: { id: "library-space", name: "Roadmap", restricted: false },
            pages: [{ id: "page-1", title: "Launch plan", space: "library-space", published_by: null, published_at: null }],
          }],
        },
      }],
    });
    // Until the team's library answers, nothing says there are no Spaces.
    const ready = await api.teamJoinedLibrary();
    let answer = () => {};
    api.teamJoinedLibrary.mockReturnValue(new Promise((resolve) => { answer = () => resolve(ready); }));
    const open = vi.fn();
    const select = vi.fn();
    const teamScope: ScopeState = {
      teams: [],
      team: { key: "hosted", team: { id: "t1", name: "Acme" }, hosted: true, owner: true, host: null, shares: [] },
      setScope: () => undefined,
      teamSpaces: new Set(),
      inScope: () => true,
      teamWritable: [],
    };
    const queryClient = createQueryClient();
    render(
      <QueryClientProvider client={queryClient}>
        <ScopeProvider value={teamScope}>
          <SpacesOverview labels={labels} onSelectSpace={select} onOpenTeamPage={open} />
        </ScopeProvider>
      </QueryClientProvider>,
    );
    await waitFor(() => expect(queryClient.getQueryState(["spaces"])?.status).toBe("success"));
    expect(screen.getByText(labels.loading)).toBeInTheDocument();
    expect(screen.queryByText("No confirmed spaces")).not.toBeInTheDocument();
    answer();
    expect(await screen.findByRole("heading", { name: "Roadmap" })).toBeInTheDocument();
    expect(screen.queryByText("No confirmed spaces")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Launch plan" }));
    expect(open).toHaveBeenCalledWith("t1", "page-1");
    expect(select).not.toHaveBeenCalled();
    // The side already says which team: no second title, and none says Private.
    expect(screen.queryByRole("heading", { name: "Private" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: /Acme/ })).not.toBeInTheDocument();
  });

  it("UX-SHARE-5 adds nothing below the hosted team's Spaces while its library is empty", async () => {
    api.listShares.mockResolvedValue([]);
    api.teamJoinedLibrary.mockResolvedValue({
      teams: [{ team: { id: "t1", name: "Acme" }, library: { state: "ready", team_pages: [], spaces: [] } }],
    });
    const scope: ScopeState = {
      teams: [],
      team: { key: "hosted", team: { id: "t1", name: "Acme" }, hosted: true, owner: true, host: null, shares: [] },
      setScope: () => undefined,
      teamSpaces: new Set(["Product"]),
      inScope: (name) => name === "Product",
      teamWritable: [],
    };
    render(
      <QueryClientProvider client={createQueryClient()}>
        <ScopeProvider value={scope}><SpacesOverview labels={labels} onSelectSpace={() => undefined} /></ScopeProvider>
      </QueryClientProvider>,
    );
    await screen.findByText("Product");
    await waitFor(() => expect(api.teamJoinedLibrary).toHaveBeenCalled());
    expect(screen.queryByRole("heading", { name: "Private" })).not.toBeInTheDocument();
    expect(screen.queryByTestId("team-joined-library")).not.toBeInTheDocument();
  });

  it("titles the person's own Spaces only when a team group exists", async () => {
    api.listShares.mockResolvedValue([share("Product", { host: "https://team.example.com", team: { id: "t1", name: "Acme" } })]);
    renderOverview();
    expect(await screen.findByRole("heading", { name: "Acme" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Private" })).toBeInTheDocument();
  });

  it("shows no title when nothing is shared with a team", async () => {
    api.listShares.mockResolvedValue([]);
    renderOverview();
    await screen.findByText("Reading");
    expect(screen.queryByRole("heading", { name: "Private" })).not.toBeInTheDocument();
  });

  it("UX-TEAM-MEMBER-1: renders live team Spaces and published pages without Space actions", async () => {
    const open = vi.fn();
    api.listShares.mockResolvedValue([share("Product", { host: "https://team.example.com", team: { id: "t1", name: "Acme" } })]);
    api.teamJoinedLibrary.mockResolvedValue({
      teams: [{
        team: { id: "t1", name: "Acme" },
        library: {
          state: "ready",
          spaces: [{
            space: { id: "library-roadmap", name: "Roadmap", restricted: false },
            pages: [{ id: "page-1", title: "Launch plan", space: "Roadmap", published_by: null, published_at: null }],
          }],
        },
      }],
    });
    renderAcmeSide(open);
    const group = await screen.findByTestId("team-joined-library");
    expect(within(group).getByRole("heading", { name: "Team · Acme" })).toBeInTheDocument();
    expect(within(group).getByRole("heading", { name: "Roadmap" })).toBeInTheDocument();
    fireEvent.click(within(group).getByRole("button", { name: "Launch plan" }));
    expect(open).toHaveBeenCalledWith("t1", "page-1");
    expect(within(group).queryByRole("button", { name: /Actions for|Rename|Delete|New/ })).not.toBeInTheDocument();
  });

  it("UX-TEAM-MEMBER-1: renders whole-team pages above team Spaces", async () => {
    const open = vi.fn();
    api.listShares.mockResolvedValue([]);
    api.teamJoinedLibrary.mockResolvedValue({
      teams: [{
        team: { id: "t1", name: "Acme" },
        library: {
          state: "ready",
          team_pages: [{ id: "team-page", title: "Team announcement", space: null, published_by: null, published_at: null }],
          spaces: [],
        },
      }],
    });
    renderAcmeSide(open);
    const group = await screen.findByTestId("team-joined-library");
    expect(within(group).getByRole("heading", { name: "Whole team" })).toBeInTheDocument();
    fireEvent.click(within(group).getByRole("button", { name: "Team announcement" }));
    expect(open).toHaveBeenCalledWith("t1", "team-page");
  });

  it("UX-TEAM-MEMBER-1 shows nothing of a joined team beneath Private", async () => {
    api.listShares.mockResolvedValue([]);
    api.teamJoinedLibrary.mockResolvedValue({
      teams: [{ team: { id: "t1", name: "Acme" }, library: { state: "ready", team_pages: [{ id: "team-page", title: "Team announcement", space: null, published_by: null, published_at: null }], spaces: [] } }],
    });
    renderOverview();
    await waitFor(() => expect(api.teamJoinedLibrary).toHaveBeenCalled());
    expect(await screen.findByText("Reading")).toBeInTheDocument();
    expect(screen.queryByTestId("team-joined-library")).not.toBeInTheDocument();
    expect(screen.queryByText("Team announcement")).not.toBeInTheDocument();
  });

  it("UX-SHARE-4 creates a team-side Space with CreateSpace and does not create a private one", async () => {
    const teamScope: ScopeState = {
      teams: [],
      team: { key: "team:t1", team: { id: "t1", name: "Acme" }, hosted: false, owner: true, host: "https://team.example.com", shares: [] },
      setScope: () => undefined,
      teamSpaces: new Set(),
      inScope: () => true,
      teamWritable: [],
    };
    api.listSpaces.mockResolvedValue([]);
    const queryClient = createQueryClient();
    render(
      <QueryClientProvider client={queryClient}>
        <ScopeProvider value={teamScope}>
          <SpacesOverview labels={labels} onSelectSpace={() => undefined} />
        </ScopeProvider>
      </QueryClientProvider>,
    );
    await screen.findByText("No confirmed spaces");
    fireEvent.click(screen.getByRole("button", { name: labels.newSpace }));
    fireEvent.change(screen.getByLabelText(labels.nameLabel), { target: { value: "Docs" } });
    fireEvent.submit(screen.getByLabelText(labels.nameLabel).closest("form")!);
    await waitFor(() => expect(api.teamLibraryCreateSpace).toHaveBeenCalledWith("Docs", false));
    // The form closes once everything is done, so a private Space made after the team one shows too.
    await waitFor(() => expect(screen.queryByLabelText(labels.nameLabel)).toBeNull());
    expect(api.createSpace).not.toHaveBeenCalled();
  });

  it("UX-SHARE-4 leaves no private Space behind when CreateSpace fails", async () => {
    const teamScope: ScopeState = {
      teams: [],
      team: { key: "team:t1", team: { id: "t1", name: "Acme" }, hosted: false, owner: true, host: "https://team.example.com", shares: [] },
      setScope: () => undefined,
      teamSpaces: new Set(),
      inScope: () => true,
      teamWritable: [],
    };
    api.listSpaces.mockResolvedValue([]);
    api.teamLibraryCreateSpace.mockRejectedValue(new Error("team unavailable"));
    const queryClient = createQueryClient();
    render(
      <QueryClientProvider client={queryClient}>
        <ScopeProvider value={teamScope}>
          <SpacesOverview labels={labels} onSelectSpace={() => undefined} />
        </ScopeProvider>
      </QueryClientProvider>,
    );
    await screen.findByText("No confirmed spaces");
    fireEvent.click(screen.getByRole("button", { name: labels.newSpace }));
    const nameInput = screen.getByLabelText(labels.nameLabel);
    fireEvent.change(nameInput, { target: { value: "Docs" } });
    fireEvent.submit(nameInput.closest("form")!);

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent(labels.mutationError));
    expect(api.createSpace).not.toHaveBeenCalled();
  });
});
