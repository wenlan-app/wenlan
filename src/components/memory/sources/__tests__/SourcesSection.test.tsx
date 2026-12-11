import { describe, it, expect, vi, beforeEach } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import SourcesSection from "../SourcesSection";
import * as tauri from "../../../../lib/tauri";
import { i18n } from "../../../../i18n";

vi.mock("../../../../lib/tauri");

function wrapper({ children }: { children: React.ReactNode }) {
  const qc = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return <QueryClientProvider client={qc}>{children}</QueryClientProvider>;
}

describe("SourcesSection", () => {
  beforeEach(() => {
    vi.mocked(tauri.getKnowledgePath).mockResolvedValue(
      "/Users/test/Wenlan/knowledge",
    );
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue({ found: [], ready: true, import: null });
  });

  it("shows a single-file source as File with a singular count", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([
      { id: "directory-plan", source_type: "directory", path: "/x/.wenlan/specs/plan.md", is_file: true, status: "Active", last_sync: 1712700000, file_count: 1, memory_count: 2 },
      { id: "d1", source_type: "directory", path: "/docs/notes", status: "Active", last_sync: 1712700000, file_count: 1, memory_count: 2 },
    ]);
    vi.mocked(tauri.listIndexedFiles).mockResolvedValue([
      { source: "memory", source_agent: "folder", source_id: "directory-plan::/other/place/plan.md", title: "Plan", chunk_count: 1, last_modified: 1 },
    ]);
    render(<SourcesSection />, { wrapper });
    expect(await screen.findByText(/^File · 1 file · 2 memories/)).toBeInTheDocument();
    expect(screen.getByText(/^Folder · 1 file · 2 memories/)).toBeInTheDocument();
    expect(screen.queryByText(/1 files/)).not.toBeInTheDocument();
  });

  it("keeps the whole row in the chosen language", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([
      { id: "v1", source_type: "obsidian", path: "/notes/Vault", status: "Active", last_sync: 1712700000, file_count: 3, memory_count: 2 },
    ]);
    vi.mocked(tauri.listIndexedFiles).mockResolvedValue([]);
    await i18n.changeLanguage("zh-Hant");
    try {
      render(<SourcesSection />, { wrapper });
      const row = await screen.findByText(/^Obsidian 庫 · 3 個檔案 · 2 則記憶/);
      expect(row.textContent).not.toMatch(/memories|files|Syncing/);
    } finally {
      await i18n.changeLanguage("en");
    }
  });

  it("renders empty state when no obsidian sources", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([]);

    render(<SourcesSection />, { wrapper });

    await waitFor(() => {
      expect(screen.getByText("No sources yet")).toBeInTheDocument();
    });
    expect(
      screen.getByRole("button", { name: /add your first source/i }),
    ).toBeInTheDocument();
  });

  it("renders source rows when obsidian sources exist", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([
      {
        id: "obsidian-second-brain",
        source_type: "obsidian",
        path: "/Users/test/second-brain",
        status: "Active",
        last_sync: 1712700000,
        file_count: 2146,
        memory_count: 3118,
      },
    ]);

    render(<SourcesSection />, { wrapper });

    await waitFor(() => {
      expect(screen.getByText("second-brain")).toBeInTheDocument();
    });
    expect(screen.getByText(/2,146 files/)).toBeInTheDocument();
    expect(screen.getByText(/3,118 memories/)).toBeInTheDocument();
  });

  it("shows directory sources alongside obsidian vaults", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([
      {
        id: "obsidian-vault",
        source_type: "obsidian",
        path: "/Users/test/vault",
        status: "Active",
        last_sync: null,
        file_count: 10,
        memory_count: 20,
      },
      {
        id: "directory-papers",
        source_type: "directory",
        path: "/Users/test/papers",
        status: "Active",
        last_sync: null,
        file_count: 5,
        memory_count: 5,
      },
    ]);

    render(<SourcesSection />, { wrapper });

    await waitFor(() => {
      expect(screen.getByText("vault")).toBeInTheDocument();
    });
    expect(screen.getByText("papers")).toBeInTheDocument();
    expect(screen.getByText(/Obsidian vault ·/)).toBeInTheDocument();
    expect(screen.getByText(/Folder ·/)).toBeInTheDocument();
  });

  it("keeps page storage location out of the Sources list", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([]);

    render(<SourcesSection />, { wrapper });

    await waitFor(() => {
      expect(screen.getByText("No sources yet")).toBeInTheDocument();
    });
    expect(screen.queryByText("Knowledge Directory")).not.toBeInTheDocument();
    expect(screen.queryByText(/Wenlan\/knowledge/)).not.toBeInTheDocument();
    expect(tauri.getKnowledgePath).not.toHaveBeenCalled();
  });

  it("offers Zotero from settings and keeps its virtual path away from Finder actions", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([{
      id: "zotero-source", source_type: "zotero", path: "zotero-local/instance/users/0/collections/ABCD", status: "Active", last_sync: null, file_count: 2, memory_count: 2,
    }]);
    render(<SourcesSection />, { wrapper });
    expect(await screen.findByText("Zotero Collection")).toBeInTheDocument();
    expect(screen.queryByText("ABCD")).not.toBeInTheDocument();
    // Zotero is one choice of the single add-source menu, not a separate link.
    expect(screen.queryByRole("button", { name: "Connect Zotero" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Add source…" }));
    expect(await screen.findByRole("button", { name: /Zotero/ })).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByRole("button", { name: "Sync" })).toBeEnabled();
    fireEvent.click(screen.getByRole("button", { name: "More" }));
    expect(screen.queryByRole("menuitem", { name: "Reveal in Finder" })).not.toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Remove source" })).toBeInTheDocument();
  });

  it("shows a trimmed Zotero collection name without changing folder names", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([
      { id: "zotero", source_type: "zotero", path: "zotero-local/instance/users/0/collections/ABCD", display_name: "  RAG20-research-acceptance  ", status: "Active", last_sync: null, file_count: 21, memory_count: 21 },
      { id: "folder", source_type: "directory", path: "/tmp/papers", display_name: "Ignored name", status: "Active", last_sync: null, file_count: 1, memory_count: 1 },
      { id: "legacy", source_type: "zotero", path: "zotero-local/instance/users/0/collections/LEGACY", display_name: "  ", status: "Active", last_sync: null, file_count: 0, memory_count: 0 },
    ]);
    render(<SourcesSection />, { wrapper });
    expect(await screen.findByText("RAG20-research-acceptance")).toBeInTheDocument();
    expect(screen.getByText("papers")).toBeInTheDocument();
    expect(screen.getByText("Zotero Collection")).toBeInTheDocument();
    expect(screen.queryByText("Ignored name")).not.toBeInTheDocument();
    expect(screen.queryByText("LEGACY")).not.toBeInTheDocument();
  });

  it("offers interrupted Zotero disconnection without pretending to know file counts", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([{ id:"pending",source_type:"zotero",path:"zotero/private-locator",space:"Research",status:"Active",last_sync:null,file_count:0,memory_count:0,last_sync_error_detail:"zotero_disconnect_pending" }]);
    vi.mocked(tauri.getZoteroDisconnectPreview).mockResolvedValue({identity:{registration_id:"pending",locator:"zotero/private-locator",server_id:"server",space_id:"space"},identity_digest:"digest",space_name:"Research",revision:1,canonical_item_ids:[],affected_page_ids:[],impact_scope_known:false,pending_disconnect:true,disconnected:false});
    render(<SourcesSection />, {wrapper});
    expect(await screen.findByText("Zotero · Research")).toBeInTheDocument();
    expect(screen.queryByText(/0 files/)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", {name:"Sync"})).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button",{name:"Finish disconnect"}));
    expect(await screen.findByText(/previous disconnect was interrupted/)).toBeInTheDocument();
    expect(tauri.getZoteroDisconnectPreview).toHaveBeenCalledWith("pending");
  });

  describe("What AI remembers row", () => {
    const counts = { read: 0, sensitive: 0, not_knowledge: 0, already: 0, added: 0, conflicts: 0, undecided: 0, updated: 0, removed: 0, waiting: 0 };
    function status(over: { brought_in?: { tool: string; memories: number }[]; stopped?: string[]; reading?: boolean; on?: boolean } = {}): tauri.AiMemoryStatus {
      const { brought_in = [{ tool: "claude-code", memories: 12 }, { tool: "codex", memories: 2 }], stopped = [], reading, on = true } = over;
      return {
        found: [{ tool: "claude-code", memories: 120 }, { tool: "codex", memories: 40 }],
        ready: true,
        import: on ? { at: 1, last_at: 2, counts, by_tool: [{ tool: "claude-code", memories: 120 }, { tool: "codex", memories: 40 }], brought_in, stopped } : null,
        ...(reading ? { reading } : {}),
      };
    }
    const folder: tauri.RegisteredSource = { id: "d1", source_type: "directory", path: "/docs/notes", status: "Active", last_sync: 1712700000, file_count: 1, memory_count: 2 };

    it("UX-MEM-9 shows a row for What AI remembers while following, naming the tools and what came in", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status());
      render(<SourcesSection />, { wrapper });
      const row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("What AI remembers");
      expect(row).toHaveTextContent("Claude Code, Codex · 14 memories brought in");
      expect(screen.getByText("notes")).toBeInTheDocument();
      // "Add source…" still offers it as before.
      expect(screen.getByRole("button", { name: "Add source…" })).toBeInTheDocument();
    });

    it("UX-MEM-9 the row says reading… while a read runs, and leaves out a stopped tool and its count", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValueOnce(status({ reading: true }))
        .mockResolvedValue(status({ brought_in: [{ tool: "claude-code", memories: 1 }], stopped: ["codex"] }));
      const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      render(<QueryClientProvider client={qc}><SourcesSection /></QueryClientProvider>);
      expect(await screen.findByText("Claude Code, Codex · reading…")).toBeInTheDocument();
      await qc.invalidateQueries({ queryKey: ["aiMemoryImport"] });
      expect(await screen.findByText("Claude Code · 1 memory brought in")).toBeInTheDocument();
      expect(screen.getByTestId("sources-ai-memory-row")).not.toHaveTextContent("Codex");
    });

    it("UX-MEM-9 shows no row when following is off or every tool is stopped", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockClear().mockResolvedValue(status({ on: false }));
      const { unmount } = render(<SourcesSection />, { wrapper });
      expect(await screen.findByText("notes")).toBeInTheDocument();
      await waitFor(() => expect(tauri.getAiMemoryImport).toHaveBeenCalled());
      await act(() => new Promise((done) => setTimeout(done, 20)));
      expect(screen.queryByTestId("sources-ai-memory-row")).not.toBeInTheDocument();
      unmount();

      vi.mocked(tauri.getAiMemoryImport).mockClear().mockResolvedValue(status({ brought_in: [], stopped: ["claude-code", "codex"] }));
      render(<SourcesSection />, { wrapper });
      expect(await screen.findByText("notes")).toBeInTheDocument();
      await waitFor(() => expect(tauri.getAiMemoryImport).toHaveBeenCalled());
      await act(() => new Promise((done) => setTimeout(done, 20)));
      expect(screen.queryByTestId("sources-ai-memory-row")).not.toBeInTheDocument();
    });

    it("UX-MEM-9 with only AI tools followed, the row replaces the empty state", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status());
      render(<SourcesSection />, { wrapper });
      expect(await screen.findByTestId("sources-ai-memory-row")).toBeInTheDocument();
      expect(screen.queryByText("No sources yet")).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Add source…" })).toBeInTheDocument();
    });

    it("UX-MEM-9 its one button opens the What AI remembers dialog, whose counts match the row", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status());
      render(<SourcesSection />, { wrapper });
      const row = await screen.findByTestId("sources-ai-memory-row");
      // The row holds one control; Undo, Follow again and Stop live in the dialog.
      expect(within(row).getAllByRole("button")).toHaveLength(1);
      expect(within(row).queryByRole("button", { name: /Undo|Follow again|Stop/ })).not.toBeInTheDocument();
      fireEvent.click(within(row).getByRole("button", { name: "Open What AI remembers" }));
      const dialog = await screen.findByRole("dialog");
      expect(within(dialog).getByText("Claude Code: 12 brought in")).toBeInTheDocument();
      expect(within(dialog).getByText("Codex: 2 brought in")).toBeInTheDocument();
      expect(within(dialog).getByRole("button", { name: "Undo and stop following Codex" })).toBeInTheDocument();
    });
  });
});
