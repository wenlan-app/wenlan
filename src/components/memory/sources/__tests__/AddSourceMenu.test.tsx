import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { vi, describe, it, expect, beforeEach } from "vitest";
import AddSourceMenu from "../AddSourceMenu";

const mocks = vi.hoisted(() => ({
  getDaemonVersion: vi.fn(),
  uploadSourceFiles: vi.fn(),
  openFile: vi.fn(),
  openDialog: vi.fn(),
  addSource: vi.fn(),
  syncRegisteredSource: vi.fn(),
  detectVault: vi.fn(),
  listZoteroCollections: vi.fn(),
  listSpaces: vi.fn(),
  detectObsidianVaults: vi.fn(),
  linkObsidianVault: vi.fn(),
  getAiMemoryImport: vi.fn(),
  startAiMemoryImport: vi.fn(),
  stopAiMemoryImport: vi.fn(),
  web: { on: false },
}));
vi.mock("../../../../web/runtime", () => ({ isWebBuild: () => mocks.web.on }));

vi.mock("../../../../lib/tauri", () => ({
  getDaemonVersion: mocks.getDaemonVersion,
  daemonMeetsFloor: (v: string) => v.split(".").map(Number)[1] >= 10,
  uploadSourceFiles: mocks.uploadSourceFiles,
  openFile: mocks.openFile,
  addSource: mocks.addSource,
  syncRegisteredSource: mocks.syncRegisteredSource,
  listZoteroCollections: mocks.listZoteroCollections,
  listSpaces: mocks.listSpaces,
  detectObsidianVaults: mocks.detectObsidianVaults,
  linkObsidianVault: mocks.linkObsidianVault,
  getAiMemoryImport: mocks.getAiMemoryImport,
  startAiMemoryImport: mocks.startAiMemoryImport,
  stopAiMemoryImport: mocks.stopAiMemoryImport,
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: mocks.openDialog }));
vi.mock("sonner", () => ({ toast: vi.fn() }));
vi.mock("../../../../lib/vaultDetection", () => ({ detectVault: mocks.detectVault }));

function wrap(ui: React.ReactNode) {
  return <QueryClientProvider client={new QueryClient()}>{ui}</QueryClientProvider>;
}

describe("AddSourceMenu", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    mocks.web.on = false;
    mocks.getDaemonVersion.mockResolvedValue("0.11.0");
    mocks.detectVault.mockResolvedValue({ isVault: false, sourceType: "directory", unreadable: false });
    mocks.addSource.mockResolvedValue({ id: "connected", path: "/Users/me/research", source_type: "directory" });
    mocks.syncRegisteredSource.mockResolvedValue({ files_found: 1, ingested: 1, skipped: 0, errors: 0 });
    mocks.detectObsidianVaults.mockResolvedValue([]);
    mocks.linkObsidianVault.mockResolvedValue({ vaults: [{ path: "/Users/me/vault", folder: "vault" }], notes_added: 2 });
  });

  it("offers four ways in by what you have, with saving a link as a small link under them", async () => {
    mocks.getDaemonVersion.mockResolvedValue("0.11.0");
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    await screen.findByText("Folder");
    const options = screen.getAllByRole("button").filter((button) => button.classList.contains("source-add-option"));
    expect(options.map((option) => option.querySelector("strong")?.textContent)).toEqual(["Past AI chats", "Folder", "Files", "Zotero"]);
    expect(screen.queryByText("Obsidian vault")).toBeNull();
    expect(screen.queryByText("Logseq graph")).toBeNull();
    fireEvent.click(screen.getByTestId("source-add-link"));
    expect(await screen.findByRole("dialog", { name: "Add a link with text" })).toBeInTheDocument();
    expect(screen.queryByText("Your daemon needs an update to index files.")).toBeNull();
  });

  it("in the browser shows a plain pointer instead of folder and file choices that cannot work", async () => {
    mocks.web.on = true;
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    const pointer = await screen.findByTestId("source-add-web-pointer");
    expect(pointer).toHaveTextContent("Add folders and files from the Wenlan app, or with wenlan sources add in a terminal.");
    expect(pointer.textContent).not.toContain("`");
    expect(pointer.querySelector("code")?.textContent).toBe("wenlan sources add");
    const options = screen.getAllByRole("button").filter((button) => button.classList.contains("source-add-option"));
    expect(options.map((option) => option.querySelector("strong")?.textContent)).toEqual(["Past AI chats", "Zotero"]);
    expect(mocks.openDialog).not.toHaveBeenCalled();
  });

  it("offers Zotero next to the other sources and opens its import in place", async () => {
    mocks.listZoteroCollections.mockResolvedValue({ server_id: "local", collections: [{ key: "A1", name: "Articles", item_count: 2 }] });
    mocks.listSpaces.mockResolvedValue([]);
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.click(await screen.findByText("Zotero"));
    expect(await screen.findByRole("dialog", { name: "Import from Zotero" })).toBeInTheDocument();
    expect(await screen.findByText("Connected to local Zotero")).toBeInTheDocument();
  });

  it("offers past AI chats and opens the chat export import in place", async () => {
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.click(await screen.findByText("Past AI chats"));
    expect(await screen.findByRole("dialog", { name: "Past AI chats" })).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("source-chats-full"));
    expect(screen.getByTestId("chat-import-drop-zone")).toBeInTheDocument();
  });

  it("puts what AI remembers first, with the full export (which can take a day) as a link under it", async () => {
    render(wrap(<AddSourceMenu start="chats" onQuickChats={vi.fn()} onClose={() => {}} />));
    expect(await screen.findByRole("dialog", { name: "Past AI chats" })).toBeInTheDocument();
    expect(screen.getByTestId("source-chats-quick")).toHaveTextContent("What AI remembers");
    expect(screen.queryByTestId("chat-import-drop-zone")).toBeNull();
    fireEvent.click(screen.getByTestId("source-chats-full"));
    expect(screen.getByTestId("chat-import-drop-zone")).toBeInTheDocument();
    expect(screen.queryByTestId("source-chats-quick")).toBeNull();
  });

  it("puts what AI remembers in one place: tools here are followed, cloud ones pasted", async () => {
    mocks.getAiMemoryImport.mockResolvedValue({ found: [{ tool: "claude-code", memories: 212 }, { tool: "codex", memories: 100 }], ready: true, import: null });
    mocks.startAiMemoryImport.mockResolvedValue({ at: 1, last_at: 1, counts: {}, by_tool: [] });
    const onClose = vi.fn();
    const onQuickChats = vi.fn();
    render(wrap(<AddSourceMenu start="chats" onQuickChats={onQuickChats} onClose={onClose} />));
    fireEvent.click(await screen.findByTestId("source-chats-quick"));
    const here = await screen.findByTestId("ai-memory-here");
    await waitFor(() => expect(here).toHaveTextContent("Claude Code keeps 212 memories, Codex keeps 100 memories"));
    fireEvent.click(screen.getByTestId("ai-memory-start"));
    await waitFor(() => expect(mocks.startAiMemoryImport).toHaveBeenCalledTimes(1));
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Paste it in" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onQuickChats).toHaveBeenCalledTimes(1);
  });

  it("offers stopping once following is on", async () => {
    mocks.getAiMemoryImport.mockResolvedValue({ found: [{ tool: "codex", memories: 3 }], ready: true, import: { at: 1, last_at: 1, counts: {}, by_tool: [] } });
    mocks.stopAiMemoryImport.mockResolvedValue({ undone: null });
    render(wrap(<AddSourceMenu start="chats" onQuickChats={() => {}} onClose={() => {}} />));
    fireEvent.click(await screen.findByTestId("source-chats-quick"));
    fireEvent.click(await screen.findByRole("button", { name: "Stop following" }));
    await waitFor(() => expect(mocks.stopAiMemoryImport).toHaveBeenCalledTimes(1));
  });

  it("shows the update-daemon notice on an old daemon", async () => {
    mocks.getDaemonVersion.mockResolvedValue("0.9.5");
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    await screen.findByText("Your daemon needs an update to index files.");
  });

  it("picks several files at once, Word and zip included, and says it once", async () => {
    const { toast } = await import("sonner");
    const onClose = vi.fn();
    mocks.getDaemonVersion.mockResolvedValue("0.11.0");
    mocks.openDialog.mockResolvedValue(["/Users/me/a.pdf", "/Users/me/b.docx", "/Users/me/notes.zip"]);
    mocks.uploadSourceFiles.mockResolvedValue({ added: ["a.pdf", "b.docx", "notes.zip/x.md"], already: [], skipped: [], chatExports: [] });
    render(wrap(<AddSourceMenu onClose={onClose} />));
    fireEvent.click(await screen.findByText("Files"));
    await waitFor(() => expect(mocks.uploadSourceFiles).toHaveBeenCalledWith(["/Users/me/a.pdf", "/Users/me/b.docx", "/Users/me/notes.zip"]));
    expect(mocks.openDialog).toHaveBeenCalledWith(expect.objectContaining({ multiple: true, filters: [expect.objectContaining({ extensions: ["pdf", "docx", "md", "txt", "zip"] })] }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(toast).toHaveBeenCalledTimes(1);
    expect(toast).toHaveBeenCalledWith("Added 3 files", expect.anything());
  });

  it("names each file that did not come in, and why, instead of losing it", async () => {
    const onClose = vi.fn();
    mocks.getDaemonVersion.mockResolvedValue("0.11.0");
    mocks.openDialog.mockResolvedValue(["/Users/me/a.pdf", "/Users/me/scan.pdf", "/Users/me/huge.pdf"]);
    mocks.uploadSourceFiles.mockResolvedValue({ added: ["a.pdf"], already: [], skipped: [{ name: "scan.pdf", reason: "noText" }, { name: "huge.pdf", reason: "tooBig" }], chatExports: [] });
    render(wrap(<AddSourceMenu onClose={onClose} />));
    fireEvent.click(await screen.findByText("Files"));
    const report = await screen.findByTestId("source-upload-report");
    expect(report).toHaveTextContent("2 files not added:");
    expect(report).toHaveTextContent("scan.pdf · no text to read; it may be a scan");
    expect(report).toHaveTextContent("huge.pdf · too big");
    expect(onClose).not.toHaveBeenCalled();
  });

  it("opened from the welcome's folder row, goes straight to the folder picker once", async () => {
    mocks.openDialog.mockResolvedValue("/Users/me/vault");
    render(wrap(<AddSourceMenu start="folder" onClose={() => {}} />));
    await waitFor(() => expect(mocks.addSource).toHaveBeenCalledWith("directory", "/Users/me/vault", true));
    expect(mocks.openDialog).toHaveBeenCalledOnce();
    expect(mocks.openDialog).toHaveBeenCalledWith({ title: "Folder", directory: true, multiple: false });
  });

  it("a cancelled picker from the welcome leaves the menu with every other way in", async () => {
    mocks.openDialog.mockResolvedValue(null);
    render(wrap(<AddSourceMenu start="folder" onClose={() => {}} />));
    await waitFor(() => expect(mocks.openDialog).toHaveBeenCalledOnce());
    expect(await screen.findByText("Past AI chats")).toBeInTheDocument();
  });

  it("opens the system folder picker directly and keeps the folder in sync without asking", async () => {
    mocks.openDialog.mockResolvedValue("/Users/me/research");
    const close = vi.fn();
    render(wrap(<AddSourceMenu onClose={close} />));
    fireEvent.click(await screen.findByText("Folder"));
    expect(screen.queryByRole("dialog", { name: "Sync or import once?" })).toBeNull();
    await waitFor(() => expect(mocks.addSource).toHaveBeenCalledWith("directory", "/Users/me/research", true));
    expect(mocks.openDialog).toHaveBeenCalledWith({ title: "Folder", directory: true, multiple: false });
    expect(mocks.detectVault).toHaveBeenCalledWith("/Users/me/research");
    await waitFor(() => expect(close).toHaveBeenCalledTimes(1));
    expect(mocks.syncRegisteredSource).toHaveBeenCalledWith("connected");
  });

  it("does not register a source when the native folder picker is cancelled", async () => {
    mocks.openDialog.mockResolvedValue(null);
    const close = vi.fn();
    render(wrap(<AddSourceMenu onClose={close} />));
    fireEvent.click(await screen.findByText("Folder"));
    await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
    expect(mocks.detectVault).not.toHaveBeenCalled();
    expect(mocks.addSource).not.toHaveBeenCalled();
    expect(close).not.toHaveBeenCalled();
  });

  it("a vault picked from the folder entry is linked into the Wiki, with that vault already chosen (UX-ADD-3)", async () => {
    mocks.openDialog.mockResolvedValue("/Users/me/vault");
    mocks.detectVault.mockResolvedValue({ isVault: true, sourceType: "obsidian", unreadable: false });
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.click(await screen.findByText("Folder"));
    expect(await screen.findByRole("dialog", { name: "Link an Obsidian vault" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Link" }));
    await waitFor(() => expect(mocks.linkObsidianVault).toHaveBeenCalledWith("/Users/me/vault"));
    expect(mocks.addSource).not.toHaveBeenCalled();
  });

  it("recognises a Logseq graph picked from the folder entry and connects it with its own source type", async () => {
    mocks.openDialog.mockResolvedValue("/Users/me/graph");
    mocks.detectVault.mockResolvedValue({ isVault: false, isLogseqGraph: true, sourceType: "directory", unreadable: false });
    mocks.addSource.mockResolvedValue({ id: "logseq-graph", path: "/Users/me/graph", source_type: "logseq" });
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.click(await screen.findByText("Folder"));
    await waitFor(() => expect(mocks.addSource).toHaveBeenCalledWith("logseq", "/Users/me/graph", true));
    await waitFor(() => expect(mocks.syncRegisteredSource).toHaveBeenCalledWith("logseq-graph"));
  });

  it("links a folder that is both a Logseq graph and an Obsidian vault as the vault", async () => {
    mocks.openDialog.mockResolvedValue("/Users/me/graph");
    mocks.detectVault.mockResolvedValue({ isVault: true, isLogseqGraph: true, sourceType: "obsidian", unreadable: false });
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.click(await screen.findByText("Folder"));
    expect(await screen.findByRole("dialog", { name: "Link an Obsidian vault" })).toBeInTheDocument();
    expect(mocks.addSource).not.toHaveBeenCalled();
  });

  it("keeps the connection when the first read fails and reports where to retry", async () => {
    const { toast } = await import("sonner");
    mocks.openDialog.mockResolvedValue("/Users/me/research");
    mocks.syncRegisteredSource.mockRejectedValue(new Error("offline"));
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.click(await screen.findByText("Folder"));
    await waitFor(() => expect(toast).toHaveBeenLastCalledWith("Source connected", {
      id: expect.stringMatching(/^source-connected-/),
      description: "First update failed. Try Refresh in Info.",
    }));
    expect(mocks.addSource).toHaveBeenCalledTimes(1);
  });

});
