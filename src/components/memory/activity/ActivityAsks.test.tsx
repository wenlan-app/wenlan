// SPDX-License-Identifier: AGPL-3.0-only
import { act, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { listLinkedVaults, listNoteProposals, listRegisteredSources, type NoteProposal } from "../../../lib/tauri";
import { ActivityAsks, useActivityNeedsYou } from "./ActivityAsks";

vi.mock("../../../lib/tauri", () => ({ listLinkedVaults: vi.fn(), listNoteProposals: vi.fn(), listRegisteredSources: vi.fn() }));
vi.mock("../pages/useLibraryInventory", () => ({ useLibraryInventory: () => ({ pages: [] }) }));
vi.mock("../askAi/WritePages", () => ({ useWritePages: () => null, WritePagesLine: () => null }));
vi.mock("../pages/HomeNightLines", () => ({ HomeNightLines: () => null }));
vi.mock("../sources/LinkedVaultKept", () => ({ LinkedVaultKept: () => null }));

const suggestion = (id: string, path: string, created_at: number, source_id = "notes"): NoteProposal => ({
  id, source_id, path, created_at, content: "", reason: "", agent: "claude-code", base_hash: "x",
});

// Main's wiring: private Activity's heading counts what is listed, the sidebar's
// dot every waiting suggestion.
function Waiting() {
  const dot = useActivityNeedsYou(true);
  const listed = useActivityNeedsYou(true, true);
  return (
    <>
      <p>{dot ? "dot lit" : "dot dark"}</p>
      <ActivityAsks waitingTitle={listed ? "Waiting for you" : undefined} onOpenNoteSuggestion={vi.fn()} onOpenPage={vi.fn()} />
    </>
  );
}

describe("what waits in private Activity", () => {
  it("is headed only when an ask shows, newest suggestion first, and leaves the dot's count alone", async () => {
    vi.mocked(listLinkedVaults).mockResolvedValue({ vaults: [] });
    vi.mocked(listRegisteredSources).mockResolvedValue([
      { id: "notes", source_type: "obsidian", path: "/Users/me/Notes", status: "Active", last_sync: 1, file_count: 2, memory_count: 2 },
    ]);
    // Its vault is gone, so this one lists nothing.
    vi.mocked(listNoteProposals).mockResolvedValue([suggestion("a", "Gone.md", 1, "removed")]);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><Waiting /></QueryClientProvider>);
    await waitFor(() => expect(client.isFetching()).toBe(0));
    await act(() => new Promise((resolve) => setTimeout(resolve, 20)));
    expect(screen.queryByRole("heading", { name: "Waiting for you" })).toBeNull();
    expect(screen.getByText("dot lit")).toBeInTheDocument();

    // The daemon lists them oldest first.
    vi.mocked(listNoteProposals).mockResolvedValue([suggestion("b", "Older.md", 2), suggestion("c", "Newer.md", 3)]);
    await act(() => client.invalidateQueries({ queryKey: ["noteProposals"] }));

    expect(await screen.findByRole("heading", { name: "Waiting for you" })).toBeInTheDocument();
    const rows = screen.getAllByRole("listitem").map((row) => row.textContent);
    expect(rows).toEqual([expect.stringContaining("Newer"), expect.stringContaining("Older")]);
  });

  it("UX-HOME-8 asks and lights the dot in the web build too", async () => {
    vi.stubGlobal("__WENLAN_WEB__", true);
    vi.mocked(listRegisteredSources).mockResolvedValue([
      { id: "notes", source_type: "obsidian", path: "/Users/me/Notes", status: "Active", last_sync: 1, file_count: 1, memory_count: 1 },
    ]);
    vi.mocked(listLinkedVaults).mockResolvedValue({ vaults: [] });
    vi.mocked(listNoteProposals).mockResolvedValue([suggestion("a", "Older.md", 1)]);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><Waiting /></QueryClientProvider>);
    // A suggestion alone, then the vault question alone.
    expect(await screen.findByText("dot lit")).toBeInTheDocument();
    vi.mocked(listNoteProposals).mockResolvedValue([]);
    vi.mocked(listLinkedVaults).mockResolvedValue({ vaults: [{ folder: "Notes", path: "/Users/me/Notes", linked_at: 1 }] });
    await act(() => client.invalidateQueries());
    expect(await screen.findByRole("group", { name: /Notes/ })).toBeInTheDocument();
    expect(screen.getByText("dot lit")).toBeInTheDocument();
    vi.unstubAllGlobals();
  });
});
