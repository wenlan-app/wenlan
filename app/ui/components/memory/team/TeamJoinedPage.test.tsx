// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import { TeamJoinedPage } from "./TeamJoinedPage";
import { teamJoinedLibrary, teamJoinedPage } from "../../../lib/tauri";

vi.mock("../../../lib/tauri", async () => ({
  ...(await vi.importActual<typeof import("../../../lib/tauri")>("../../../lib/tauri")),
  teamJoinedPage: vi.fn(),
  teamJoinedLibrary: vi.fn(),
}));

function renderPage() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return { client, ...render(<QueryClientProvider client={client}><TeamJoinedPage teamId="t1" pageId="p1" onBack={vi.fn()} /></QueryClientProvider>) };
}

beforeEach(async () => {
  await i18n.changeLanguage("en");
  vi.mocked(teamJoinedPage).mockReset();
});

describe("TeamJoinedPage", () => {
  it("UX-TEAM-MEMBER-2: shows the publisher line, read-only label and redacts private citation text", async () => {
    vi.mocked(teamJoinedPage).mockResolvedValue({
      state: "ready",
      page: { id: "p1", title: "Launch plan", body: "The plan is ready.", space: "Roadmap", published_by: { id: "person-1", name: "Qi-Xuan", owner: false }, published_at: "2026-11-26T12:00:00Z", read_only: true },
      sources: { page_id: "p1", sources: [
        // More than the type allows: a server that sends private text by mistake must not show it.
        { kind: "private_source", label: "private source", title: "secret words", body: "secret words" } as never,
        { kind: "memory", memory: { team_id: "t1", item_id: "m1", kind: "memory", revision: 1, space_id: "s1", title: "Shared memory", body: "shared words", contributor: null, authorship: "human", publisher: null, last_editor: null, published_at: null } },
      ] },
    });
    renderPage();
    expect(await screen.findByRole("heading", { name: "Launch plan" })).toBeInTheDocument();
    expect(screen.getByText(/Qi-Xuan published/)).toBeInTheDocument();
    expect(screen.getByText(/read only/)).toBeInTheDocument();
    expect(screen.getByText("private source")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Citations" })).toBeInTheDocument();
    expect(document.body).not.toHaveTextContent("secret words");
  });

  it("UX-VIEW-3: keeps a teammate's details for AI in one closed section", async () => {
    vi.mocked(teamJoinedPage).mockResolvedValue({
      state: "ready",
      page: { id: "p1", title: "How we release", body: "Tag, then release.\n\n## Details for AI\n\nRun scripts/tag.sh first.", space: null, published_by: { id: "person-1", name: "Alex", owner: true }, published_at: "2026-11-26T12:00:00Z", read_only: true },
      sources: { page_id: "p1", sources: [] },
    });
    renderPage();
    expect(await screen.findByText("Tag, then release.")).toBeVisible();
    expect(screen.getByText("Run scripts/tag.sh first.")).not.toBeVisible();
    await userEvent.click(screen.getByText("Details for AI"));
    expect(screen.getByText("Run scripts/tag.sh first.")).toBeVisible();
  });

  it("UX-TEAM-MEMBER-5: hides the Citations heading when the page cites nothing", async () => {
    vi.mocked(teamJoinedPage).mockResolvedValue({
      state: "ready",
      page: { id: "p1", title: "How we release", body: "Tag, then release.", space: null, published_by: { id: "person-1", name: "Alex", owner: true }, published_at: "2026-11-26T12:00:00Z", read_only: true },
      sources: { page_id: "p1", sources: [] },
    });
    renderPage();
    expect(await screen.findByRole("heading", { name: "How we release" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Citations" })).not.toBeInTheDocument();
  });

  it("UX-TEAM-MEMBER-3: uses the plain unreachable state and retry without exposing transport details", async () => {
    vi.mocked(teamJoinedPage).mockResolvedValue({ state: "unreachable", reason: "can't reach the team server: https://secret.example/api/t1" });
    renderPage();
    expect(await screen.findByText("Can't reach the team server right now.")).toBeInTheDocument();
    expect(screen.queryByText(/secret\.example|api\/t1|https/)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(teamJoinedPage).toHaveBeenCalledTimes(2);
  });

  it("UX-TEAM-MEMBER-8: an ended link says so and asks for a new one, without Retry", async () => {
    vi.mocked(teamJoinedPage).mockResolvedValue({ state: "unreachable", reason: "link_ended" });
    vi.mocked(teamJoinedLibrary).mockResolvedValue({ teams: [{ team: { id: "t1", name: "Acme" }, library: { state: "unreachable", reason: "link_ended" } }] });
    renderPage();
    expect(await screen.findByText("Your link to Acme stopped working. Ask the team's owner for a new one.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
    expect(screen.queryByText("This page is no longer shared with you.")).not.toBeInTheDocument();
  });

  it("UX-TEAM-MEMBER-3: a page that was withdrawn says so, without Retry", async () => {
    vi.mocked(teamJoinedPage).mockResolvedValue({ state: "not_shared" });
    renderPage();
    expect(await screen.findByText("This page is no longer shared with you.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
  });
});
