// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../../lib/tauri", async (original) => ({
  ...(await original<typeof import("../../../lib/tauri")>()),
  listRecentChanges: vi.fn(),
  getPageRevisions: vi.fn(),
  updatePage: vi.fn(),
}));

import { getPageRevisions, listRecentChanges, updatePage, type SharedStatus } from "../../../lib/tauri";
import { i18n } from "../../../i18n";
import { SpaceRecentChanges, changeWho } from "./SpaceRecentChanges";
import { TeamAccessProvider, teamAccessFor } from "../../../web/teamAccess";
import { setExperiment } from "../../../lib/experiments";

const shares = [{
  kind: "space", target: "Product", folder: "", host: "https://team.example.com", read_only: false, hosted: false,
  member_id: "me", member_name: "Lucian",
  members: [{ id: "me", name: "Lucian" }, { id: "amy", name: "Amy" }, { id: "bo", name: "Bo" }],
}] as unknown as SharedStatus[];

const onOpenPage = vi.fn();

function renderChanges(member?: "read" | "write") {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const changes = <QueryClientProvider client={client}><SpaceRecentChanges space="Product" shares={shares} onOpenPage={onOpenPage} /></QueryClientProvider>;
  if (!member) return render(changes);
  const access = teamAccessFor({ member_id: "amy", name: "Amy", spaces: [{ space: "Product", access: member }] });
  return render(<TeamAccessProvider value={access}>{changes}</TeamAccessProvider>);
}

beforeEach(async () => {
  // Members are read by name, as with the old sidebar; the last block turns the new one on.
  setExperiment("new-sidebar", false);
  await i18n.changeLanguage("en");
  onOpenPage.mockReset();
  vi.mocked(listRecentChanges).mockReset().mockResolvedValue([
    { page_id: "p1", title: "Roadmap", change_kind: "revised", changed_at_ms: Date.now() - 60_000, edited_by: "shared_person:amy", changed_sentences: 3 },
    { page_id: "p2", title: "Pricing", change_kind: "created", changed_at_ms: Date.now() - 3_600_000, edited_by: "shared_ai:bo" },
    { page_id: "p3", title: "Notes", change_kind: "revised", changed_at_ms: Date.now() - 7_200_000, edited_by: "manual_edit", changed_sentences: 1 },
  ]);
  vi.mocked(getPageRevisions).mockReset().mockResolvedValue({
    page_id: "p1", current_version: 4, user_edited: false, entries: [],
    history: [
      { kind: "person_edit", at: 1_700_000_100, version: 4, edited_by: "shared_person:amy", text: "Ship in May. Hire two." },
      { kind: "person_edit", at: 1_700_000_000, version: 3, edited_by: "manual_edit", text: "Ship in June." },
    ],
  });
  vi.mocked(updatePage).mockReset().mockResolvedValue({ outcome: "saved" });
});

describe("recent changes on a shared Space", () => {
  it("fails quiet without retries for a migrated hosted-only member", async () => {
    vi.mocked(listRecentChanges).mockRejectedValue(new Error("409"));
    const client = new QueryClient({ defaultOptions: { queries: { retry: 2, retryDelay: 0 } } });
    const access = teamAccessFor({ member_id: "m", name: "M", spaces: [{ space: "Product", access: "read" }] });
    const view = render(<TeamAccessProvider value={access}><QueryClientProvider client={client}><SpaceRecentChanges space="Product" onOpenPage={onOpenPage} /></QueryClientProvider></TeamAccessProvider>);
    await waitFor(() => expect(client.getQueryState(["recent-changes", "Product"])?.status).toBe("error"));
    expect(listRecentChanges).toHaveBeenCalledTimes(1);
    expect(view.container.querySelector("section")).toBeNull();
  });

  it("names who changed which page and how many sentences, newest first", async () => {
    renderChanges();
    expect(await screen.findByText("Amy changed Roadmap")).toBeInTheDocument();
    expect(screen.getByText("Bo's AI tool added Pricing")).toBeInTheDocument();
    expect(screen.getByText("You changed Notes")).toBeInTheDocument();
    expect(screen.getByText(/^3 sentences · /)).toBeInTheDocument();
    expect(screen.getByText(/^New page · /)).toBeInTheDocument();
    expect(listRecentChanges).toHaveBeenCalledWith(5, "Product");
  });

  it("opens the change and puts the earlier text back as this person's edit", async () => {
    renderChanges();
    fireEvent.click(await screen.findByText("Amy changed Roadmap"));
    fireEvent.click(await screen.findByRole("button", { name: "Put back the earlier text" }));
    await waitFor(() => expect(updatePage).toHaveBeenCalledWith(expect.objectContaining({
      id: "p1", content: "Ship in June.", expectedVersion: 4, callerId: "wenlan-app",
    })));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("opens the newest version and puts back the one before it, though the list's time order differs", async () => {
    const row = (version: number, at: number, text: string) => ({ kind: "person_edit" as const, at, version, edited_by: "manual_edit", text });
    // A clock was ahead when version 3 was saved, so it lists above version 4.
    vi.mocked(getPageRevisions).mockResolvedValue({
      page_id: "p1", current_version: 4, user_edited: false, entries: [],
      history: [row(3, 1_700_000_200, "Ship in June."), row(4, 1_700_000_100, "Ship in May. Hire two."), row(2, 1_700_000_000, "Ship in July.")],
    });
    renderChanges();
    fireEvent.click(await screen.findByText("Amy changed Roadmap"));
    fireEvent.click(await screen.findByRole("button", { name: "Put back the earlier text" }));
    await waitFor(() => expect(updatePage).toHaveBeenCalledWith(expect.objectContaining({ content: "Ship in June.", expectedVersion: 4 })));
  });

  it("offers no put back when the page changed after the newest version read, and links to the page", async () => {
    vi.mocked(getPageRevisions).mockResolvedValue({
      page_id: "p1", current_version: 5, user_edited: false, entries: [],
      history: [
        { kind: "person_edit", at: 1_700_000_100, version: 4, edited_by: "shared_person:amy", text: "Ship in May. Hire two." },
        { kind: "person_edit", at: 1_700_000_000, version: 3, edited_by: "manual_edit", text: "Ship in June." },
      ],
    });
    renderChanges();
    fireEvent.click(await screen.findByText("Amy changed Roadmap"));
    expect(await screen.findByText("The page has changed since then.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Put back the earlier text" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Open the page" }));
    expect(onOpenPage).toHaveBeenCalledWith("p1");
  });

  it("says so when the page changed again before the text could go back", async () => {
    vi.mocked(updatePage).mockResolvedValue({ outcome: "conflict", message: "version moved" });
    renderChanges();
    fireEvent.click(await screen.findByText("Amy changed Roadmap"));
    fireEvent.click(await screen.findByRole("button", { name: "Put back the earlier text" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't put it back");
  });

  it("a team member who can edit the Space puts the earlier text back through the same save", async () => {
    renderChanges("write");
    fireEvent.click(await screen.findByText("Amy changed Roadmap"));
    fireEvent.click(await screen.findByRole("button", { name: "Put back the earlier text" }));
    await waitFor(() => expect(updatePage).toHaveBeenCalledWith(expect.objectContaining({
      id: "p1", content: "Ship in June.", expectedVersion: 4,
    })));
  });

  it("a team member who only reads the Space sees the change with no put back", async () => {
    renderChanges("read");
    fireEvent.click(await screen.findByText("Amy changed Roadmap"));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Put back the earlier text" })).toBeNull();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("names a page the person started in the app and published, or restored, as theirs, never their AI tool", () => {
    const t = i18n.getFixedT("en");
    expect(changeWho("publish", [], t)).toBe("You");
    expect(changeWho("restore", [], t)).toBe("You");
    expect(changeWho("agent_create", [], t)).toBe("Your AI tool");
  });

  it("says who archived or restored a page, and reads whole when nobody was recorded", async () => {
    vi.mocked(listRecentChanges).mockResolvedValue([
      { page_id: "p4", title: "Roadmap", change_kind: "archived", changed_at_ms: Date.now() - 60_000, edited_by: "shared_person:amy" },
      { page_id: "p5", title: "Pricing", change_kind: "restored", changed_at_ms: Date.now() - 120_000, edited_by: "manual_edit" },
      { page_id: "p6", title: "Notes", change_kind: "archived", changed_at_ms: Date.now() - 180_000, edited_by: null },
    ]);
    renderChanges();
    expect(await screen.findByText("Amy archived Roadmap")).toBeInTheDocument();
    expect(screen.getByText("You restored Pricing")).toBeInTheDocument();
    expect(screen.getByText("Notes was archived")).toBeInTheDocument();
    expect(screen.queryByText(/New page/)).not.toBeInTheDocument();
  });

  it("shows nothing when the Space has no changes yet", async () => {
    vi.mocked(listRecentChanges).mockResolvedValue([]);
    const { container } = renderChanges();
    await waitFor(() => expect(listRecentChanges).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });
});

describe("recent changes on a shared Space with the new sidebar on", () => {
  beforeEach(() => setExperiment("new-sidebar", true));
  afterEach(() => setExperiment("new-sidebar", false));

  it("says a teammate, and not who, for a member's change", async () => {
    renderChanges();
    expect(await screen.findByText("a teammate changed Roadmap")).toBeInTheDocument();
    expect(screen.getByText("a teammate's AI tool added Pricing")).toBeInTheDocument();
    expect(screen.getByText("You changed Notes")).toBeInTheDocument();
  });

  it("calls a tool yours only when it is, whatever another member's team address says", () => {
    const t = i18n.getFixedT("en");
    for (const editedBy of ["agent_create", "agent_refresh", "person_asked"]) {
      expect(changeWho(editedBy, shares, t, "you@team.ben"), editedBy).toBe("a teammate's AI tool");
    }
    expect(changeWho("ai:codex@team.bo", shares, t)).toBe("a teammate's AI tool");
    expect(changeWho("agent_refresh", shares, t, "you@team.me")).toBe("Your AI tool");
    expect(changeWho("agent_refresh", shares, t, "codex")).toBe("Your AI tool");
    // A member's change is not yours while the member list is still loading.
    expect(changeWho("shared_ai:bo", undefined, t)).toBe("a teammate's AI tool");
    expect(changeWho("shared_person:amy", undefined, t)).toBe("a teammate");
    expect(changeWho("create", shares, t)).toBe("Wenlan");
  });

  it("reads Wenlan's own jobs as Wenlan, never as your AI tool", () => {
    for (const agent of ["wenlan-skills", "wenlan-setup", "wenlan-anything"]) {
      for (const editedBy of ["agent_create", "agent_refresh"]) {
        expect(changeWho(editedBy, shares, i18n.t.bind(i18n), agent), `${editedBy}/${agent}`).toBe("Wenlan");
      }
    }
    expect(changeWho("migration_87", shares, i18n.t.bind(i18n), "wenlan-skills")).toBe("Wenlan");
  });
});
