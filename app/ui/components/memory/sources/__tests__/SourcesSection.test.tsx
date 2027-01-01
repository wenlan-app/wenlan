import { describe, it, expect, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import SourcesSection from "../SourcesSection";
import * as tauri from "../../../../lib/tauri";
import { i18n } from "../../../../i18n";

vi.mock("../../../../lib/tauri");
const toast = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast }));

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

  it("shows the source menu, removal and unread files in Traditional Chinese", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([
      { id: "d1", source_type: "directory", path: "/docs/notes", status: "Active", last_sync: null, file_count: 1, memory_count: 2, last_sync_errors: 1, last_sync_error_detail: "google_drive_offline" },
      { id: "d2", source_type: "directory", path: "/docs/other", status: "Active", last_sync: null, file_count: 2, memory_count: 1, last_sync_errors: 2 },
    ]);
    vi.mocked(tauri.listIndexedFiles).mockResolvedValue([]);
    await i18n.changeLanguage("zh-Hant");
    try {
      const { container } = render(<SourcesSection />, { wrapper });
      expect(await screen.findByText("有 1 個檔案讀不到")).toBeInTheDocument();
      expect(screen.getByText("有 2 個檔案讀不到")).toBeInTheDocument();
      expect(screen.getByText(/這些檔案存放在 Google 雲端硬碟上/)).toBeInTheDocument();
      expect(screen.getByText(/文瀾打不開這些檔案/)).toBeInTheDocument();
      expect(screen.getAllByRole("button", { name: "重試同步" })).toHaveLength(2);
      fireEvent.click(screen.getAllByRole("button", { name: "更多" })[0]);
      expect(screen.getByRole("menuitem", { name: "在資料夾中顯示" })).toBeInTheDocument();
      fireEvent.click(screen.getByRole("menuitem", { name: "移除來源" }));
      expect(screen.getByText("移除「notes」？")).toBeInTheDocument();
      expect(screen.getByText("這裡有 1 個檔案。2 則已匯入的記憶會留在文瀾資料庫中，但不再更新。")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "取消" })).toBeInTheDocument();
      expect(container.textContent).not.toMatch(/Remove source|Removing|Remove “|Cancel|couldn't be read|Retry sync|Reveal in Finder|Show in folder|These files are stored|Wenlan couldn't open/);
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

  it("says the sources could not be loaded instead of saying there are none", async () => {
    vi.mocked(tauri.listRegisteredSources).mockRejectedValueOnce(new Error("offline"));
    render(<SourcesSection />, { wrapper });
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't load your sources.");
    expect(screen.queryByText("No sources yet")).not.toBeInTheDocument();
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([]);
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("No sources yet")).toBeInTheDocument();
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

  it("names under its row the files a sync left out", async () => {
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([
      { id: "d1", source_type: "directory", path: "C:\\docs\\notes", status: "Active", last_sync: 1712700000, file_count: 1, memory_count: 2 },
    ]);
    vi.mocked(tauri.syncRegisteredSource).mockResolvedValue({
      files_found: 1, ingested: 0, skipped: 1, errors: 0, left_out: 1,
      skipped_files: [{ path: "C:\\docs\\notes\\trip\\photo.png", reason: "unsupported" }],
    });
    // Refused by an earlier sync, so this one does not name it again.
    vi.mocked(tauri.listUnreadableFiles).mockResolvedValue([{ path: "C:\\docs\\notes\\scan.docx", reason: "no text found" }]);
    render(<SourcesSection />, { wrapper });
    fireEvent.click(await screen.findByRole("button", { name: "Sync" }));
    const button = await screen.findByRole("button", { name: "Not read in your last sync: 2" });
    expect(screen.queryByText("trip/photo.png")).not.toBeInTheDocument();
    fireEvent.click(button);
    expect(screen.getByText("trip/photo.png")).toBeInTheDocument();
    expect(screen.getByText("scan.docx").closest("div")).toHaveTextContent("Couldn’t be read: no text found");

    // The scan is fixed: the next sync drops it.
    vi.mocked(tauri.listUnreadableFiles).mockResolvedValue([]);
    fireEvent.click(await screen.findByRole("button", { name: "Sync" }, { timeout: 4000 }));
    expect(await screen.findByRole("button", { name: "Not read in your last sync: 1" })).toBeInTheDocument();
    expect(screen.queryByText("scan.docx")).not.toBeInTheDocument();
  });

  it("UX-ADD-8 a folder that is gone is not shown as synced", async () => {
    const row = { id: "d1", source_type: "directory" as const, path: "/docs/notes", last_sync: 1712700000, file_count: 1, memory_count: 2 };
    vi.mocked(tauri.listRegisteredSources).mockResolvedValueOnce([{ ...row, status: "Active" }]);
    vi.mocked(tauri.listRegisteredSources).mockResolvedValue([{ ...row, status: { Unavailable: "it is missing or can't be read" } }]);
    vi.mocked(tauri.syncRegisteredSource).mockRejectedValueOnce(new Error("/docs/notes was not synced"));
    render(<SourcesSection />, { wrapper });
    fireEvent.click(await screen.findByRole("button", { name: "Sync" }));
    expect(await screen.findByText(/Couldn't be synced/)).toBeInTheDocument();
    // One that was imported once keeps its row, so this is all it gets.
    expect(toast).toHaveBeenCalledWith("Could not refresh this source.");
    expect(screen.getByRole("button", { name: "Sync" })).toBeEnabled();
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
    expect(screen.queryByRole("menuitem", { name: "Show in folder" })).not.toBeInTheDocument();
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

  describe("What your AI tools remember row", () => {
    const counts = { read: 0, sensitive: 0, not_knowledge: 0, already: 0, added: 0, conflicts: 0, undecided: 0, updated: 0, removed: 0, waiting: 0 };
    /** `on: false` is the person having turned it off; with `undecided`
     *  nobody decided and it is on by itself, before its first read. */
    function status(over: { brought_in?: { tool: string; memories: number }[]; stopped?: string[]; reading?: boolean; on?: boolean; undecided?: boolean; found?: boolean; ready?: boolean } = {}): tauri.AiMemoryStatus {
      const { brought_in = [{ tool: "claude-code", memories: 12 }, { tool: "codex", memories: 2 }], stopped = [], reading, undecided = false, found = true, ready = true } = over;
      const on = undecided ? false : over.on ?? true;
      return {
        found: found ? [{ tool: "claude-code", memories: 120 }, { tool: "codex", memories: 40 }] : [],
        ready,
        import: on ? { at: 1, last_at: 2, counts, by_tool: [{ tool: "claude-code", memories: 120 }, { tool: "codex", memories: 40 }], brought_in, stopped } : null,
        ...(reading ? { reading } : {}),
        ...(!on && !undecided ? { off: true } : {}),
      };
    }
    const folder: tauri.RegisteredSource = { id: "d1", source_type: "directory", path: "/docs/notes", status: "Active", last_sync: 1712700000, file_count: 1, memory_count: 2 };

    it("UX-MEM-9 shows the row while on, naming the tools and what came in", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status());
      render(<SourcesSection />, { wrapper });
      const row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("What your AI tools remember");
      expect(row).toHaveTextContent("On · Claude Code, Codex · 14 brought in");
      expect(screen.getByText("notes")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Add source…" })).toBeInTheDocument();
    });

    it("UX-MEM-9 the row says reading… while a read runs, and leaves out a stopped tool and its count", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValueOnce(status({ reading: true }))
        .mockResolvedValue(status({ brought_in: [{ tool: "claude-code", memories: 1 }], stopped: ["codex"] }));
      const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      render(<QueryClientProvider client={qc}><SourcesSection /></QueryClientProvider>);
      expect(await screen.findByText("On · Claude Code, Codex · reading…")).toBeInTheDocument();
      await qc.invalidateQueries({ queryKey: ["aiMemoryImport"] });
      expect(await screen.findByText("On · Claude Code · 1 brought in")).toBeInTheDocument();
      expect(screen.getByTestId("sources-ai-memory-row")).not.toHaveTextContent("Codex");
    });

    it("UX-MEM-9 is on by itself with no Start step: before the first read the row says so and offers Open, never Turn on", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status({ undecided: true }));
      const { unmount } = render(<SourcesSection />, { wrapper });
      let row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("On · Claude Code, Codex · not read yet");
      expect(within(row).getAllByRole("button")).toHaveLength(1);
      expect(within(row).getByRole("button", { name: "Open What your AI tools remember" })).toBeInTheDocument();
      expect(within(row).queryByRole("button", { name: /Turn on|Start/ })).not.toBeInTheDocument();
      // Turn off is in the dialog, also before anything was read.
      fireEvent.click(within(row).getByRole("button", { name: "Open What your AI tools remember" }));
      const dialog = await screen.findByRole("dialog", { name: "What your AI tools remember" });
      expect(await within(dialog).findByText("On · not read yet. Reading starts by itself.")).toBeInTheDocument();
      expect(within(dialog).queryByRole("button", { name: /Turn on|Start/ })).not.toBeInTheDocument();
      vi.mocked(tauri.stopAiMemoryImport).mockResolvedValue({ undone: null });
      fireEvent.click(within(dialog).getByRole("button", { name: "Turn off" }));
      await waitFor(() => expect(tauri.stopAiMemoryImport).toHaveBeenCalledTimes(1));
      unmount();

      // No background AI: a conversation reads them.
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status({ undecided: true, ready: false }));
      const second = render(<SourcesSection />, { wrapper });
      row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("On · your next Claude Code or Codex conversation reads them");
      expect(within(row).queryByRole("button", { name: /Turn on|Start/ })).not.toBeInTheDocument();
      second.unmount();

      // Turned on again by hand: the same line until something is brought in.
      const again = status({ brought_in: [], ready: false });
      again.import!.last_at = 0;
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(again);
      const third = render(<SourcesSection />, { wrapper });
      row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("On · your next Claude Code or Codex conversation reads them");
      third.unmount();

      // A conversation read them and kept nothing: nobody is said to read them.
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status({ brought_in: [], ready: false }));
      const fourth = render(<SourcesSection />, { wrapper });
      row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("On · Claude Code, Codex · 0 brought in");
      fourth.unmount();

      // No AI tool keeps notes here yet.
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status({ undecided: true, found: false }));
      render(<SourcesSection />, { wrapper });
      row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("On · no AI tool keeps memories on this computer yet");
    });

    it("UX-MEM-9 shows the row when the person turned it off, and Turn on turns it on again", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValueOnce(status({ on: false }))
        .mockResolvedValue(status({ brought_in: [], reading: true }));
      vi.mocked(tauri.startAiMemoryImport).mockResolvedValue(status().import!);
      render(<SourcesSection />, { wrapper });
      const row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("What your AI tools remember");
      expect(row).toHaveTextContent("Off · nothing is read");
      expect(within(row).getAllByRole("button")).toHaveLength(1);
      fireEvent.click(within(row).getByRole("button", { name: "Turn on What your AI tools remember" }));
      await waitFor(() => expect(tauri.startAiMemoryImport).toHaveBeenCalledTimes(1));
      expect(await within(row).findByText("On · Claude Code, Codex · reading…")).toBeInTheDocument();
      expect(within(row).getByRole("button", { name: "Open What your AI tools remember" })).toBeInTheDocument();
    });

    it("UX-MEM-9 turned off, the row offers Turn on without background AI too, but not with nothing to read", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status({ on: false, found: false }));
      const { unmount } = render(<SourcesSection />, { wrapper });
      let row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("Off · no AI tool keeps memories on this computer");
      expect(within(row).queryByRole("button")).not.toBeInTheDocument();
      unmount();

      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status({ on: false, ready: false }));
      render(<SourcesSection />, { wrapper });
      row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("Off · nothing is read");
      expect(within(row).getByRole("button", { name: "Turn on What your AI tools remember" })).toBeInTheDocument();
    });

    it("UX-MEM-9 still shows the row, and Open, when every tool is stopped", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status({ brought_in: [], stopped: ["claude-code", "codex"] }));
      render(<SourcesSection />, { wrapper });
      const row = await screen.findByTestId("sources-ai-memory-row");
      expect(row).toHaveTextContent("On · no AI tool is followed");
      expect(within(row).getByRole("button", { name: "Open What your AI tools remember" })).toBeInTheDocument();
    });

    it("UX-MEM-9 with only AI tools on, the row replaces the empty state; when off it sits under it", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status());
      const { unmount } = render(<SourcesSection />, { wrapper });
      expect(await screen.findByTestId("sources-ai-memory-row")).toBeInTheDocument();
      expect(screen.queryByText("No sources yet")).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Add source…" })).toBeInTheDocument();
      unmount();

      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status({ on: false }));
      render(<SourcesSection />, { wrapper });
      expect(await screen.findByTestId("sources-ai-memory-row")).toHaveTextContent("Off · nothing is read");
      expect(screen.getByText("No sources yet")).toBeInTheDocument();
    });

    it("UX-MEM-9 its one button opens the dialog by the same name, whose counts match the row", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status());
      render(<SourcesSection />, { wrapper });
      const row = await screen.findByTestId("sources-ai-memory-row");
      // The row holds one control; Take back, Follow again and Turn off live in the dialog.
      expect(within(row).getAllByRole("button")).toHaveLength(1);
      expect(within(row).queryByRole("button", { name: /Take back|Follow again|Turn off/ })).not.toBeInTheDocument();
      fireEvent.click(within(row).getByRole("button", { name: "Open What your AI tools remember" }));
      const dialog = await screen.findByRole("dialog", { name: "What your AI tools remember" });
      expect(within(dialog).getByRole("button", { name: "Take back from Claude Code" })).toBeInTheDocument();
      expect(within(dialog).getByRole("button", { name: "Take back from Codex" })).toBeInTheDocument();
    });

    it("UX-MEM-9 says the row in Chinese in the same voice", async () => {
      vi.mocked(tauri.listRegisteredSources).mockResolvedValue([folder]);
      vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(status({ on: false }));
      await i18n.changeLanguage("zh-Hans");
      try {
        render(<SourcesSection />, { wrapper });
        const row = await screen.findByTestId("sources-ai-memory-row");
        expect(row).toHaveTextContent("你的 AI 工具记得的事");
        expect(row).toHaveTextContent("关着 · 什么都不读");
        expect(within(row).getByRole("button", { name: "开启「你的 AI 工具记得的事」" })).toHaveTextContent("开启");
      } finally {
        await i18n.changeLanguage("en");
      }
    });
  });
});
