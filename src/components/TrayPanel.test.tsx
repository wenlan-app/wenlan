// SPDX-License-Identifier: AGPL-3.0-only
import { invoke } from "@tauri-apps/api/core";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

import TrayPanel, { notesWithPendingEdits, pagesWithPendingEdits, recentPages } from "./TrayPanel";
import type { Page, PageHistoryItem } from "../lib/tauri";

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
const today = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 0, 30).toISOString();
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
  get_background_ai_enabled: true,
  list_new_material: { items: [], total: 0 },
  list_set_aside_material: { groups: [] },
  list_agents: [],
  list_shares: { shares: [] },
  get_open_in: null,
};

beforeEach(() => {
  mockedInvoke.mockReset();
});

const secs = (iso: string) => Date.parse(iso) / 1000;
type Item = Partial<PageHistoryItem>;
const edit = (at: string, item: Item): PageHistoryItem => ({ kind: "ai_edit", at: secs(at), version: 2, ...item });

describe("recentPages", () => {
  const ids = async (pages: Page[], history: Record<string, PageHistoryItem[]> = {}) =>
    (await recentPages(pages, async (id) => history[id] ?? [])).map((r) => r.page.id);

  it("leaves out entity pages and puts the newest first", async () => {
    expect(await ids([page("a", "A", older), page("b", "B", today), page("e", "E", today, "entity")])).toEqual(["b", "a"]);
  });

  it("goes by when the text was written, not by upkeep, link rewrites or moves", async () => {
    const touched = ["t1", "t2", "t3"].map((id) => page(id, id, today));
    const written = page("w", "Written", "2026-01-03T08:00:00Z");
    const history = {
      t1: [edit(older, { edited_by: "agent_refresh", changed_sentences: 2 })],
      t2: [edit(older, { edited_by: "agent_refresh", changed_sentences: 2 }), edit(today, { version: 3, edited_by: "link_rename", changed_sentences: 1 })],
      t3: [edit(older, { version: 1, edited_by: "agent_create" }), edit(today, { edited_by: "space_move", changed_sentences: 0 })],
      w: [edit("2026-01-03T08:00:00Z", { edited_by: "manual_edit", changed_sentences: 1 })],
    };
    expect((await ids([...touched, written], history))[0]).toBe("w");
  });

  it("reads no more histories than it needs", async () => {
    const pages = ["a", "b", "c", "d", "e"].map((id) => page(id, id, id < "d" ? today : older));
    const read = vi.fn(async () => [edit(today, { edited_by: "agent_refresh", changed_sentences: 1 })]);
    await recentPages(pages, read);
    expect(read).toHaveBeenCalledTimes(3);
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
  it("shows recent pages and stays quiet when nothing needs the user", async () => {
    serve(quietDay);
    renderPanel();

    expect(await screen.findByText("Launch checklist")).toBeTruthy();
    expect(screen.getByText("Old page")).toBeTruthy();
    expect(screen.queryByText("Shadow entity")).toBeNull();
    expect(screen.queryByTestId("tray-panel-needs-you")).toBeNull();
    expect(screen.getByTestId("tray-panel-status").textContent).toBe("Running");
    expect((await screen.findByTestId("tray-panel-steep")).textContent).toBe(
      "All caught up",
    );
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

  it("tells an On demand user what to type when material is waiting", async () => {
    serve({
      ...quietDay,
      get_background_ai_enabled: false,
      list_new_material: { items: [], total: 5, held: 1 },
    });
    renderPanel();

    expect((await screen.findByTestId("tray-panel-steep")).textContent).toBe(
      "4 saved items to go through. To do it now, type /wenlan write my pages",
    );
  });

  it("words the On demand command for Codex when Codex is the tool in use", async () => {
    serve({
      ...quietDay,
      get_background_ai_enabled: false,
      list_new_material: { items: [], total: 5, held: 1 },
      list_agents: [{ name: "codex", agent_type: "codex", created_at: 1, last_seen_at: 2 }],
    });
    renderPanel();

    expect((await screen.findByTestId("tray-panel-steep")).textContent).toBe(
      "4 saved items to go through. To do it now, type $wenlan write my pages",
    );
  });

  it("UX-QUIET-2 counts only what Automatic will still go through", async () => {
    const group = (...ids: string[]) => ({
      name: "Group", reason: "too_short", set_aside_at: 0,
      items: ids.map((item_id) => ({ item_id, title: item_id, kind: "capture" })),
    });
    serve({
      ...quietDay,
      list_new_material: { items: [], total: 6, held: 1 },
      list_set_aside_material: { groups: [group("a", "b"), group("b", "c")] },
    });
    renderPanel();

    expect((await screen.findByTestId("tray-panel-steep")).textContent).toBe(
      "Wenlan has 2 saved items left to go through",
    );
  });

  it("says all caught up when everything left was set aside", async () => {
    serve({
      ...quietDay,
      list_new_material: { items: [], total: 1 },
      list_set_aside_material: {
        groups: [{ name: "A", reason: "other", set_aside_at: 0, items: [{ item_id: "a", title: "A", kind: "capture" }] }],
      },
    });
    renderPanel();

    expect((await screen.findByTestId("tray-panel-steep")).textContent).toBe("All caught up");
  });

  it("names the main button Open, since the panel is already titled Wenlan", async () => {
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

  /** Serves `quietDay` with each page's own history. */
  function serveHistory(history: Record<string, PageHistoryItem[]>, replies: Replies = {}) {
    const all: Replies = { ...quietDay, ...replies };
    mockedInvoke.mockImplementation(async (command: string, args?: unknown) =>
      command === "get_page_revisions"
        ? { entries: [], history: history[(args as { pageId: string }).pageId] ?? [] }
        : all[command]);
  }

  it("UX-ACT-7 says who changed each recent page, and leaves the line out when nobody was recorded", async () => {
    serveHistory({
      "p-new": [edit(today, { edited_by: "agent_refresh", agent: "codex", changed_sentences: 1 })],
      "p-old": [edit(older, { edited_by: "migration_87", version: 1 })],
    });
    renderPanel();

    const row = await screen.findByRole("button", { name: "Open Launch checklist" });
    expect(row).toHaveAccessibleDescription("Updated by ChatGPT / Codex · 1 sentence");
    expect(screen.getByRole("button", { name: "Open Old page" })).not.toHaveAccessibleDescription();
  });

  it("names who restored a page, and never calls a teammate you", async () => {
    serveHistory({
      "p-new": [edit(today, { kind: "restored", edited_by: "human" })],
      "p-old": [edit(older, { kind: "restored", edited_by: "shared_person:amy" })],
    }, { list_shares: { shares: [] } });
    const { unmount } = renderPanel();
    expect(await screen.findByRole("button", { name: "Open Launch checklist" })).toHaveAccessibleDescription("You restored this page");
    expect(screen.getByRole("button", { name: "Open Old page" })).toHaveAccessibleDescription("This page was restored");
    unmount();

    serveHistory(
      { "p-old": [edit(older, { kind: "restored", edited_by: "shared_person:amy" })] },
      { list_shares: { shares: [{ members: [{ id: "amy", name: "Amy" }] }] } },
    );
    renderPanel();
    const row = await screen.findByRole("button", { name: "Open Old page" });
    await waitFor(() => expect(row).toHaveAccessibleDescription("Amy restored this page"));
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
