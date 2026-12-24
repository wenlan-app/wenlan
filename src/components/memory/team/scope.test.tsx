// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import { listShares, teamMemberships, teamStatus, type Page, type SharedStatus } from "../../../lib/tauri";
import { ScopeBlockedNotice, ScopeProvider, scopeBlocked, useScope, useScopeState, useShownScope } from "./scope";
import { isWebBuild } from "../../../web/runtime";
import { ScopeSwitcher } from "./ScopeSwitcher";
import { scopedFolders } from "../pages/PageInventoryPanel";
import { setExperiment } from "../../../lib/experiments";

vi.mock("../../../web/runtime", async () => {
  const actual = await vi.importActual<typeof import("../../../web/runtime")>("../../../web/runtime");
  return { ...actual, isWebBuild: vi.fn(() => false) };
});

vi.mock("../../../lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../../lib/tauri")>("../../../lib/tauri");
  return { ...actual, listShares: vi.fn(), teamStatus: vi.fn(), teamMemberships: vi.fn().mockResolvedValue([]), listSpaces: vi.fn().mockResolvedValue([]) };
});

const counts = { exported: 0, applied: 0, conflicts: 0, skipped: 0 };
const share = (target: string, extra: Partial<SharedStatus>): SharedStatus => ({
  kind: "space", target, folder: "/x", member_id: "me", member_name: "Dee",
  members: [{ id: "me", name: "Dee" }], last: { at: "2026-11-11T00:00:00Z", counts }, ...extra,
});
const acme = { id: "t1", name: "Acme" };

function Probe() {
  const scope = useScope();
  return (
    <>
      <p data-testid="blocked">{String(scopeBlocked(scope))}</p>
      <p data-testid="probe">{["Wedding", "Product", null].map((space) => `${space ?? "none"}:${scope.inScope(space)}`).join(" ")}</p>
      <p data-testid="writable">{scope.teamWritable.join(",")}</p>
      <p data-testid="pending">{String(!!scope.teamPending)}</p>
      <p data-testid="error">{String(!!scope.teamData?.error)}</p>
      <button type="button" onClick={scope.teamData?.retry}>Probe retry</button>
    </>
  );
}

function Shell({ onSwitched = () => undefined }: { readonly onSwitched?: () => void }) {
  const scope = useScopeState();
  return (
    <ScopeProvider value={scope}>
      <ScopeSwitcher onSwitched={onSwitched} onJoined={() => undefined} />
      <Probe />
    </ScopeProvider>
  );
}

function wrap(node: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}>{node}</QueryClientProvider>);
}

beforeEach(async () => {
  await i18n.changeLanguage("en");
  vi.mocked(teamStatus).mockRejectedValue(new Error("off"));
  vi.mocked(teamMemberships).mockResolvedValue([]);
  localStorage.clear();
});
afterEach(() => vi.clearAllMocks());

describe("the Private / team switch", () => {
  it("is not there for someone on no team, who sees the whole library", async () => {
    vi.mocked(listShares).mockResolvedValue([share("Wedding", { host: null })]);
    wrap(<Shell />);
    await waitFor(() => expect(listShares).toHaveBeenCalled());
    expect(screen.queryByRole("button", { name: /Switch/ })).not.toBeInTheDocument();
    expect(screen.queryByText(/team/i)).not.toBeInTheDocument();
    expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:true none:true");
  });

  it("shows one side at a time: Private leaves the team's Spaces out, the team shows only them", async () => {
    vi.mocked(listShares).mockResolvedValue([share("Product", { host: "https://team.example.com", team: acme })]);
    const onSwitched = vi.fn();
    wrap(<Shell onSwitched={onSwitched} />);
    const button = await screen.findByRole("button", { name: "Showing Private. Switch" });
    expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:false none:true");

    await userEvent.click(button);
    await userEvent.click(screen.getByRole("menuitemradio", { name: "Acme" }));
    expect(onSwitched).toHaveBeenCalled();
    expect(await screen.findByRole("button", { name: "Showing Acme. Switch" })).toBeInTheDocument();
    expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:false Product:true none:false");
    // A page started here goes in a Space of the team the person can edit.
    expect(screen.getByTestId("writable")).toHaveTextContent("Product");
    // The side is remembered for the next start.
    expect(localStorage.getItem("wenlan-scope")).toBe("team:t1");
  });

  it("says a remembered team is still on its way until its data comes", async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    let answer!: (shares: SharedStatus[]) => void;
    vi.mocked(listShares).mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    let status!: (value: never) => void;
    vi.mocked(teamStatus).mockReturnValue(new Promise((resolve) => { status = resolve; }));
    wrap(<Shell />);
    expect(screen.getByTestId("pending")).toHaveTextContent("true");
    await act(async () => answer([share("Product", { host: "https://team.example.com", team: acme })]));
    expect(await screen.findByRole("button", { name: "Showing Acme. Switch" })).toBeInTheDocument();
    // Found from the shares, the team still waits for the hosted Spaces.
    expect(screen.getByTestId("pending")).toHaveTextContent("true");
    await act(async () => status({ members: [], spaces: [] } as never));
    await waitFor(() => expect(screen.getByTestId("pending")).toHaveTextContent("false"));
  });

  it("keeps a found team waiting, with Retry, while another team answer fails, and reads a retry as loading", async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    vi.mocked(listShares).mockResolvedValue([share("Product", { host: "https://team.example.com", team: acme })]);
    vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] } as never);
    vi.mocked(teamMemberships).mockRejectedValue(new Error("down"));
    wrap(<Shell />);
    expect(await screen.findByRole("button", { name: "Showing Acme. Switch" })).toBeInTheDocument();
    await waitFor(() => expect(screen.getByTestId("error")).toHaveTextContent("true"));
    expect(screen.getByTestId("pending")).toHaveTextContent("true");

    let answer!: (value: never[]) => void;
    vi.mocked(teamMemberships).mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    await userEvent.click(screen.getByRole("button", { name: "Probe retry" }));
    expect(screen.getByTestId("error")).toHaveTextContent("false");
    expect(screen.getByTestId("pending")).toHaveTextContent("true");
    await act(async () => answer([]));
    await waitFor(() => expect(screen.getByTestId("pending")).toHaveTextContent("false"));
  });

  it("keeps the error up through a quiet poll, and through overlapping retries reads as loading until the last ends", async () => {
    localStorage.setItem("wenlan-scope", "team:t1");
    vi.mocked(listShares).mockRejectedValue(new Error("down"));
    vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] } as never);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><Shell /></QueryClientProvider>);
    await waitFor(() => expect(screen.getByTestId("error")).toHaveTextContent("true"));

    // A quiet poll: the shares are asked again, and the answer has not come.
    let poll!: (error: Error) => void;
    vi.mocked(listShares).mockReturnValueOnce(new Promise((_resolve, reject) => { poll = reject; }));
    const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });
    await act(async () => { void client.refetchQueries({ queryKey: ["shares"] }); });
    await settle();
    expect(listShares).toHaveBeenCalledTimes(2);
    expect(screen.getByTestId("error")).toHaveTextContent("true");
    await act(async () => poll(new Error("still down")));
    await settle();

    // Two retries: the first's shares fail at once and the second asks them
    // afresh; both wait on one status answer. Once it comes, the first retry
    // has ended, the second has not.
    let status!: (value: never) => void;
    let shares!: (error: Error) => void;
    vi.mocked(teamStatus).mockReturnValueOnce(new Promise((resolve) => { status = resolve; }));
    vi.mocked(listShares).mockRejectedValueOnce(new Error("down"))
      .mockReturnValueOnce(new Promise((_resolve, reject) => { shares = reject; }));
    await userEvent.click(screen.getByRole("button", { name: "Probe retry" }));
    await settle();
    await userEvent.click(screen.getByRole("button", { name: "Probe retry" }));
    await settle();
    expect(listShares).toHaveBeenCalledTimes(4);
    await act(async () => status({ members: [], spaces: [] } as never));
    await settle();
    expect(screen.getByTestId("error")).toHaveTextContent("false");
    await act(async () => shares(new Error("still down")));
    await waitFor(() => expect(screen.getByTestId("error")).toHaveTextContent("true"));
  });

  it("falls back to Private when the remembered team is gone", async () => {
    localStorage.setItem("wenlan-scope", "team:gone");
    vi.mocked(listShares).mockResolvedValue([share("Product", { host: "https://team.example.com", team: acme })]);
    wrap(<Shell />);
    expect(await screen.findByRole("button", { name: "Showing Private. Switch" })).toBeInTheDocument();
  });
});

it("offers no read-only Space of a team for new pages", async () => {
  localStorage.setItem("wenlan-scope", "team:t1");
  vi.mocked(listShares).mockResolvedValue([
    share("Product", { host: "https://team.example.com", team: acme }),
    share("Handbook", { host: "https://team.example.com", team: acme, read_only: true }),
  ]);
  wrap(<Shell />);
  expect(await screen.findByRole("button", { name: "Showing Acme. Switch" })).toBeInTheDocument();
  expect(screen.getByTestId("writable").textContent).toBe("Product");
});

describe("folders on one side", () => {
  const page = (id: string, path: string, space: string | null) =>
    ({ id, status: "active", space, storage_path: path } as unknown as Page);
  const all = [page("1", "Work/a.md", "Wedding"), page("2", "Acme/Product/b.md", "Product")];

  it("shows every folder when there is no team", () => {
    const shown = scopedFolders(all, all, false, false);
    expect(shown("Acme")).toBe(true);
  });

  it("hides a folder holding only the other side's pages", () => {
    const privateSide = scopedFolders(all, [all[0]!], true, false);
    expect(privateSide("Work")).toBe(true);
    expect(privateSide("Acme")).toBe(false);
    expect(privateSide("Empty")).toBe(true);
    const teamSide = scopedFolders(all, [all[1]!], true, true);
    expect(teamSide("Acme")).toBe(true);
    expect(teamSide("Acme/Product")).toBe(true);
    expect(teamSide("Work")).toBe(false);
    expect(teamSide("Empty")).toBe(false);
  });
});

describe("the window's scope", () => {
  function ShownProbe() {
    const scope = useShownScope();
    return <ScopeProvider value={scope}><Probe /><p data-testid="shown">{["Wedding", "Product"].map((s) => `${s}:${scope.inScope(s)}`).join(" ")}</p></ScopeProvider>;
  }

  it("shows a joined team's Spaces in a browser, which has no switch", async () => {
    setExperiment("new-sidebar", false);
    vi.mocked(isWebBuild).mockReturnValue(true);
    vi.mocked(listShares).mockResolvedValue([share("Product", { host: "https://team.example.com", team: acme })]);
    wrap(<ShownProbe />);
    await waitFor(() => expect(screen.getByTestId("shown")).toHaveTextContent("Wedding:true Product:true"));
  });

  it("keeps the switch's Private side on the desktop", async () => {
    setExperiment("new-sidebar", false);
    vi.mocked(isWebBuild).mockReturnValue(false);
    vi.mocked(listShares).mockResolvedValue([share("Product", { host: "https://team.example.com", team: acme })]);
    wrap(<ShownProbe />);
    await waitFor(() => expect(screen.getByTestId("shown")).toHaveTextContent("Wedding:true Product:false"));
  });

  it("switches and remembers the side in the person's browser when the experiment is on", async () => {
    vi.mocked(isWebBuild).mockReturnValue(true);
    vi.mocked(listShares).mockResolvedValue([share("Product", { host: "https://team.example.com", team: acme })]);
    vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] });
    setExperiment("new-sidebar", true);
    function WebShell() {
      const scope = useShownScope();
      return <ScopeProvider value={scope}><ScopeSwitcher onSwitched={() => undefined} onJoined={() => undefined} /><Probe /></ScopeProvider>;
    }
    const view = wrap(<WebShell />);
    await userEvent.click(await screen.findByRole("button", { name: "Showing Private. Switch" }));
    expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:false");
    await userEvent.click(screen.getByRole("menuitemradio", { name: "Acme" }));
    expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:false Product:true");
    view.unmount();
    wrap(<WebShell />);
    expect(await screen.findByRole("button", { name: "Showing Acme. Switch" })).toBeInTheDocument();
  });

  it("waits for the first team answer on the desktop too when the experiment is on", async () => {
    vi.mocked(isWebBuild).mockReturnValue(false);
    setExperiment("new-sidebar", true);
    localStorage.setItem("wenlan-scope", "team:t1");
    let answer!: (shares: SharedStatus[]) => void;
    vi.mocked(listShares).mockImplementation(() => new Promise((resolve) => { answer = resolve; }));
    vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] });
    wrap(<ShownProbe />);
    expect(screen.getByTestId("blocked")).toHaveTextContent("true");
    expect(screen.getByTestId("shown")).toHaveTextContent("Wedding:false Product:false");
    await act(async () => { answer([share("Product", { host: "https://team.example.com", team: acme })]); });
    await waitFor(() => expect(screen.getByTestId("blocked")).toHaveTextContent("false"));
    expect(screen.getByTestId("shown")).toHaveTextContent("Wedding:false Product:true");
  });

  it("does not wait on the desktop when the experiment is off", () => {
    setExperiment("new-sidebar", false);
    vi.mocked(isWebBuild).mockReturnValue(false);
    vi.mocked(listShares).mockImplementation(() => new Promise(() => undefined));
    wrap(<ShownProbe />);
    expect(screen.getByTestId("blocked")).toHaveTextContent("false");
    expect(screen.getByTestId("shown")).toHaveTextContent("Wedding:true Product:true");
  });

  it("shows a neutral label when the current side is blocked", () => {
    const scope = { teams: [], team: null, setScope: vi.fn(), teamSpaces: new Set<string>(), inScope: () => false, teamWritable: [], blocked: true };
    wrap(<ScopeProvider value={scope}><ScopeSwitcher onSwitched={() => undefined} onJoined={() => undefined} /></ScopeProvider>);
    expect(screen.getByRole("button", { name: /Loading/ })).toBeInTheDocument();
    expect(screen.queryByText("Private")).not.toBeInTheDocument();
  });

  it("names no side when team data fails; the sidebar says it with Retry", () => {
    const scope = { teams: [], team: null, setScope: vi.fn(), teamSpaces: new Set<string>(), inScope: () => false, teamWritable: [], blocked: true, teamData: { ready: false, error: true, retry: vi.fn(), shares: undefined } };
    wrap(<ScopeProvider value={scope}><ScopeSwitcher onSwitched={() => undefined} onJoined={() => undefined} /></ScopeProvider>);
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
    expect(screen.queryByText("Loading your Spaces…")).not.toBeInTheDocument();
  });

  it("blocks the personal web scope until team data loads when the sidebar experiment is on", async () => {
    vi.mocked(isWebBuild).mockReturnValue(true);
    setExperiment("new-sidebar", true);
    vi.mocked(listShares).mockRejectedValue(new Error("offline"));
    wrap(<ShownProbe />);
    await waitFor(() => expect(screen.getByTestId("shown")).toHaveTextContent("Wedding:false Product:false"));
    expect(screen.getByTestId("blocked")).toHaveTextContent("true");
  });

  it("never waits again once team data has loaded, after a reset or a failed refetch", async () => {
    vi.mocked(isWebBuild).mockReturnValue(true);
    setExperiment("new-sidebar", true);
    vi.mocked(listShares).mockResolvedValue([share("Product", { host: "https://team.example.com", team: acme })]);
    vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    function ShownWithNotice() {
      const scope = useShownScope();
      return <ScopeProvider value={scope}><Probe /><ScopeBlockedNotice scope={scope} /></ScopeProvider>;
    }
    render(<QueryClientProvider client={client}><ShownWithNotice /></QueryClientProvider>);
    await waitFor(() => expect(screen.getByTestId("blocked")).toHaveTextContent("false"));
    expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:false");
    let release!: () => void;
    vi.mocked(listShares).mockImplementation(() => new Promise((_resolve, reject) => { release = () => reject(new Error("offline")); }));
    vi.mocked(teamStatus).mockRejectedValue(new Error("offline"));
    await act(async () => { void client.resetQueries(); });
    expect(screen.getByTestId("blocked")).toHaveTextContent("false");
    expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:false");
    await act(async () => { release(); });
    await waitFor(() => expect(vi.mocked(teamStatus).mock.calls.length).toBeGreaterThan(1));
    expect(screen.getByTestId("blocked")).toHaveTextContent("false");
    expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:false");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("keeps the latest good answer of each query, not an older one, across two resets", async () => {
    vi.mocked(isWebBuild).mockReturnValue(true);
    setExperiment("new-sidebar", true);
    vi.mocked(listShares).mockResolvedValue([share("Product", { host: "https://team.example.com", team: acme })]);
    vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    function ShownWithProbe() {
      return <ScopeProvider value={useShownScope()}><Probe /></ScopeProvider>;
    }
    render(<QueryClientProvider client={client}><ShownWithProbe /></QueryClientProvider>);
    await waitFor(() => expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:false"));
    // A partial refresh: the shares answer (the team is gone), the status call fails.
    vi.mocked(listShares).mockResolvedValue([]);
    vi.mocked(teamStatus).mockRejectedValue(new Error("offline"));
    await act(async () => { await client.resetQueries(); });
    await waitFor(() => expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:true"));
    // Another reset while nothing answers must keep that, not bring the team back.
    vi.mocked(listShares).mockImplementation(() => new Promise(() => undefined));
    await act(async () => { void client.resetQueries(); await new Promise((resolve) => setTimeout(resolve, 20)); });
    expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:true");
  });

  it("with the experiment off, a reset forgets the team answer, as before", async () => {
    setExperiment("new-sidebar", false);
    vi.mocked(isWebBuild).mockReturnValue(false);
    vi.mocked(listShares).mockResolvedValue([share("Product", { host: "https://team.example.com", team: acme })]);
    vi.mocked(teamStatus).mockResolvedValue({ members: [], spaces: [] });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    function ShownWithProbe() {
      return <ScopeProvider value={useShownScope()}><Probe /></ScopeProvider>;
    }
    render(<QueryClientProvider client={client}><ShownWithProbe /></QueryClientProvider>);
    await waitFor(() => expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:false"));
    vi.mocked(listShares).mockImplementation(() => new Promise(() => undefined));
    await act(async () => { void client.resetQueries(); await new Promise((resolve) => setTimeout(resolve, 20)); });
    expect(screen.getByTestId("probe")).toHaveTextContent("Wedding:true Product:true");
  });

  it("leaves web scope and desktop behavior unchanged when the experiment is off", async () => {
    vi.mocked(isWebBuild).mockReturnValue(true);
    setExperiment("new-sidebar", false);
    vi.mocked(listShares).mockRejectedValue(new Error("offline"));
    wrap(<ShownProbe />);
    await waitFor(() => expect(screen.getByTestId("shown")).toHaveTextContent("Wedding:true Product:true"));
    expect(screen.getByTestId("blocked")).toHaveTextContent("false");
  });
});
