// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../i18n";
import Sidebar from "./Sidebar";
import { ScopeProvider } from "./team/scope";

vi.mock("./IdentityCard", () => ({ default: () => null }));
vi.mock("./pages/listAllPages", () => ({
  EXPLICIT_BROWSE_QUERY_POLICY: {},
  listAllActivePages: vi.fn().mockResolvedValue([]),
  listAllDraftPages: vi.fn().mockResolvedValue([]),
  listAllActivePagesExplicitBrowse: vi.fn().mockResolvedValue([]),
  listAllDraftPagesExplicitBrowse: vi.fn().mockResolvedValue([]),
}));
const joined = vi.hoisted(() => ({ library: vi.fn() }));
vi.mock("../../lib/tauri", async (original) => ({
  ...await original<typeof import("../../lib/tauri")>(),
  getSpaceFolders: vi.fn().mockResolvedValue(false),
  teamJoinedLibrary: joined.library,
}));
const libraryWithOnePage = { teams: [{
  team: { id: "team-1", name: "Acme" },
  library: { state: "ready", team_pages: [{ id: "p1", title: "Release process", space: null, published_by: null, published_at: null }], spaces: [] },
}] };

const team = { key: "team:team-1", team: { id: "team-1", name: "Acme" }, hosted: false, owner: false, host: "http://100.70.1.2:7879", shares: [] };

beforeEach(async () => {
  localStorage.clear();
  joined.library.mockReset().mockResolvedValue(libraryWithOnePage);
  await i18n.changeLanguage("en");
});

describe("Sidebar on a joined team's side", () => {
  it("UX-TEAM-MEMBER-6: Docs counts the team's pages it lists", async () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={queryClient}>
        <ScopeProvider value={{ teams: [team], team, setScope: () => {}, teamSpaces: new Set(), inScope: () => false, teamWritable: [] }}>
          <Sidebar hidden={false} mode="labels" onEntityClick={() => {}} onNavigateGraph={() => {}} onNavigatePages={() => {}} onNavigateSkills={() => {}} onNavigateRules={() => {}} onNavigateSpaces={() => {}} />
        </ScopeProvider>
      </QueryClientProvider>,
    );
    expect(await screen.findByText("1")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Docs/ }).textContent).toContain("1");
  });

  it("UX-TEAM-MEMBER-6: Docs shows no count while the team's library loads, then the final one once", async () => {
    let answer: (library: typeof libraryWithOnePage) => void = () => {};
    joined.library.mockReturnValue(new Promise((resolve) => { answer = resolve; }));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={queryClient}>
        <ScopeProvider value={{ teams: [team], team, setScope: () => {}, teamSpaces: new Set(), inScope: () => false, teamWritable: [] }}>
          <Sidebar hidden={false} mode="labels" onEntityClick={() => {}} onNavigateGraph={() => {}} onNavigatePages={() => {}} onNavigateSkills={() => {}} onNavigateRules={() => {}} onNavigateSpaces={() => {}} />
        </ScopeProvider>
      </QueryClientProvider>,
    );
    const docs = await screen.findByRole("button", { name: /Docs/ });
    const shown: string[] = [];
    const watch = new MutationObserver(() => shown.push(docs.querySelector(".notes-primary-count")?.textContent ?? ""));
    watch.observe(docs, { childList: true, subtree: true, characterData: true });
    // The other lists have answered; only the library is still out.
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(docs.querySelector(".notes-primary-count")).toBeNull();
    answer(libraryWithOnePage);
    await vi.waitFor(() => expect(docs.querySelector(".notes-primary-count")?.textContent).toBe("1"));
    await new Promise((resolve) => setTimeout(resolve, 50));
    watch.disconnect();
    expect(shown.filter(Boolean)).toEqual(["1"]);
  });
});
