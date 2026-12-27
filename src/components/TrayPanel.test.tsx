// SPDX-License-Identifier: AGPL-3.0-only
import { invoke } from "@tauri-apps/api/core";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import TrayPanel, { notesWithPendingEdits, pagesWithPendingEdits, recentPages } from "./TrayPanel";
import type { Page } from "../lib/tauri";

const mockedInvoke = vi.mocked(invoke);

function page(id: string, title: string, lastModified: string, creationKind: string | null = null): Page {
  return {
    id,
    title,
    summary: null,
    content: "",
    entity_id: null,
    domain: null,
    source_memory_ids: [],
    version: 1,
    status: "active",
    creation_kind: creationKind,
    created_at: lastModified,
    last_compiled: lastModified,
    last_modified: lastModified,
  };
}

type Replies = Record<string, unknown>;

function serve(replies: Replies) {
  mockedInvoke.mockImplementation(async (command: string) => {
    if (command in replies) return replies[command];
    return undefined;
  });
}

function renderPanel() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <TrayPanel />
    </QueryClientProvider>,
  );
}

const now = new Date();
const today = new Date(now.getTime() - 5 * 60_000 - 1_000).toISOString();
const older = "2026-01-02T08:00:00Z";

const quietDay: Replies = {
  tray_panel_daemon_state: "up",
  list_pages: [
    page("p-old", "Old page", older),
    page("p-new", "Launch checklist", today),
    page("e-1", "Shadow entity", today, "entity"),
  ],
  list_pending_revisions: [],
  list_note_proposals: [],
  get_open_in: null,
};

beforeEach(() => {
  mockedInvoke.mockReset();
});

describe("recentPages", () => {
  it("leaves out entity pages and puts the newest first", () => {
    const pages = [page("a", "A", older), page("b", "B", today), page("e", "E", today, "entity")];
    expect(recentPages(pages).map((p) => p.id)).toEqual(["b", "a"]);
  });
});

describe("pagesWithPendingEdits", () => {
  it("counts each page once and skips memory revisions", () => {
    expect(
      pagesWithPendingEdits([
        { target_kind: "page", target_source_id: "p1" },
        { target_kind: "page", target_source_id: "p1" },
        { target_kind: "page", target_source_id: "p2" },
        { target_kind: "memory", target_source_id: "m1" },
      ]),
    ).toBe(2);
  });
});

describe("notesWithPendingEdits", () => {
  it("counts each vault note once", () => {
    expect(
      notesWithPendingEdits([
        { source_id: "v1", path: "Plans.md" },
        { source_id: "v1", path: "Plans.md" },
        { source_id: "v1", path: "Ideas/Plans.md" },
        { source_id: "v2", path: "Plans.md" },
      ]),
    ).toBe(3);
  });
});

describe("TrayPanel", () => {
  it("UX-ACT-7 shows recent pages, one line each, and stays quiet when nothing needs the user", async () => {
    serve(quietDay);
    renderPanel();

    expect(await screen.findByText("Launch checklist")).toBeTruthy();
    expect(screen.getByText("Old page")).toBeTruthy();
    expect(screen.queryByText("Shadow entity")).toBeNull();
    expect(screen.getByRole("button", { name: "Open Launch checklist" }).textContent).toBe("Launch checklist5 min. ago");
    expect(screen.queryByTestId("tray-panel-needs-you")).toBeNull();
    expect(screen.getByTestId("tray-panel-status").textContent).toBe("Running");
  });

  it("asks for the user only when an AI edit waits on one of their pages", async () => {
    serve({
      ...quietDay,
      list_pending_revisions: [
        { target_kind: "page", target_source_id: "p1", revision_source_id: "r1", revision_content: "", source_agent: null, last_modified: 0 },
        { target_kind: "page", target_source_id: "p2", revision_source_id: "r2", revision_content: "", source_agent: null, last_modified: 0 },
      ],
    });
    renderPanel();

    const need = await screen.findByTestId("tray-panel-needs-you");
    expect(need.textContent).toContain("AI wants to edit 2 pages");
    fireEvent.click(screen.getByRole("button", { name: "Review" }));
    expect(mockedInvoke).toHaveBeenCalledWith("tray_panel_open_main", { target: { kind: "review" } });
  });

  it("counts vault notes an AI wants to change and opens the home that lists them", async () => {
    serve({
      ...quietDay,
      list_note_proposals: [
        { id: "n1", source_id: "v1", path: "Plans.md", content: "", reason: "", agent: "claude-code", created_at: 0, base_hash: "" },
      ],
    });
    renderPanel();

    const need = await screen.findByTestId("tray-panel-note-suggestions");
    expect(need.textContent).toContain("AI wants to change 1 note in your vault");
    expect(screen.queryByTestId("tray-panel-needs-you")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Review" }));
    expect(mockedInvoke).toHaveBeenCalledWith("tray_panel_open_main", { target: { kind: "home" } });
  });

  it("UX-QUIET-2 names the main button Open, since the panel is already titled Wenlan", async () => {
    serve(quietDay);
    renderPanel();

    fireEvent.click(await screen.findByRole("button", { name: "Open" }));
    expect(mockedInvoke).toHaveBeenCalledWith("tray_panel_open_main", { target: { kind: "home" } });
  });

  it("shows the keys the OS granted beside Search and Quick capture", async () => {
    serve({
      ...quietDay,
      global_shortcut_status: {
        active: [{ id: "quick-capture", accelerator: "CmdOrCtrl+Shift+N" }],
        unavailable: [{ id: "toggle-search", accelerator: "CmdOrCtrl+K", error: "taken" }],
      },
    });
    renderPanel();

    const capture = await screen.findByRole("button", { name: /Quick capture/ });
    await waitFor(() => expect(capture.querySelector("kbd")?.textContent).toMatch(/N$/));
    expect(screen.getByRole("button", { name: "Search" }).querySelector("kbd")).toBeNull();
    fireEvent.click(capture);
    await waitFor(() =>
      expect(mockedInvoke).toHaveBeenCalledWith("open_quick_capture", { placement: "bottom-right" }),
    );
  });

  it("shows no search keys when Search opens the browser", async () => {
    const shortcuts = { active: [{ id: "toggle-search", accelerator: "CmdOrCtrl+K" }, { id: "quick-capture", accelerator: "CmdOrCtrl+Shift+N" }], unavailable: [] };
    serve({ ...quietDay, global_shortcut_status: shortcuts, get_open_in: "web" });
    const { unmount } = renderPanel();
    const capture = await screen.findByRole("button", { name: /Quick capture/ });
    await waitFor(() => expect(capture.querySelector("kbd")).not.toBeNull());
    expect(screen.getByRole("button", { name: "Search" }).querySelector("kbd")).toBeNull();
    unmount();

    serve({ ...quietDay, global_shortcut_status: shortcuts, get_open_in: null });
    renderPanel();
    const search = await screen.findByRole("button", { name: /Search/ });
    await waitFor(() => expect(search.querySelector("kbd")).not.toBeNull());
  });

  it("opens Memories from the count of what was saved today, and has no row for none", async () => {
    serve({ ...quietDay, get_memory_stats_cmd: { saved_today: 1, new_today: 9 } });
    const { unmount } = renderPanel();
    fireEvent.click(await screen.findByRole("button", { name: "1 memory saved today" }));
    expect(mockedInvoke).toHaveBeenCalledWith("tray_panel_open_main", { target: { kind: "memories" } });
    unmount();

    // An older daemon has no honest count, so the panel says nothing.
    serve({ ...quietDay, get_memory_stats_cmd: { new_today: 9 } });
    renderPanel();
    await screen.findByText("Launch checklist");
    await waitFor(() => expect(mockedInvoke).toHaveBeenCalledWith("get_memory_stats_cmd"));
    expect(screen.queryByText(/saved today/)).toBeNull();
  });

  it("says when no page changed for a day while saved items wait, with the way to see why", async () => {
    const since = Date.now() / 1000 - 5 * 86_400;
    serve({ ...quietDay, get_activity: { pages_stalled: { since, waiting: 82 } } });
    const { unmount } = renderPanel();
    expect((await screen.findByTestId("tray-panel-stalled")).textContent).toMatch(/^No page changes since \w+ \d+/);
    fireEvent.click(screen.getByRole("button", { name: "See why" }));
    expect(mockedInvoke).toHaveBeenCalledWith("tray_panel_open_main", { target: { kind: "activity" } });
    unmount();

    serve({ ...quietDay, get_activity: {} });
    renderPanel();
    await screen.findByText("Launch checklist");
    expect(screen.queryByTestId("tray-panel-stalled")).toBeNull();
  });

  it("opens a recent page in the main window", async () => {
    serve(quietDay);
    renderPanel();

    fireEvent.click(await screen.findByRole("button", { name: "Open Launch checklist" }));
    expect(mockedInvoke).toHaveBeenCalledWith("tray_panel_open_main", { target: { kind: "page", pageId: "p-new" } });
  });

  it("says plainly when Wenlan has stopped and offers a restart", async () => {
    serve({ ...quietDay, tray_panel_daemon_state: "down" });
    renderPanel();

    expect(await screen.findByTestId("tray-panel-daemon-down")).toBeTruthy();
    expect(screen.getByTestId("tray-panel-status").textContent).toBe("Stopped");
    expect(screen.queryByText("Launch checklist")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Restart" }));
    await waitFor(() => expect(mockedInvoke).toHaveBeenCalledWith("restart_daemon"));
  });

  it("has one Quit", async () => {
    serve(quietDay);
    renderPanel();

    await screen.findByText("Launch checklist");
    const quits = screen.getAllByRole("button").filter((button) => /quit/i.test(button.textContent ?? ""));
    expect(quits).toHaveLength(1);
    fireEvent.click(quits[0]);
    expect(mockedInvoke).toHaveBeenCalledWith("tray_panel_quit");
  });
});
