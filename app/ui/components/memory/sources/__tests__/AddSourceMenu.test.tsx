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
  removeSource: vi.fn(),
  syncRegisteredSource: vi.fn(),
  listZoteroCollections: vi.fn(),
  uploadDroppedFile: vi.fn(),
  takeBackUploads: vi.fn(),
  checkFolder: vi.fn(),
  fetchWebpage: vi.fn(),
  ingestWebpage: vi.fn(),
  deleteFileChunks: vi.fn(),
  listSpaces: vi.fn(),
  detectObsidianVaults: vi.fn(),
  linkObsidianVault: vi.fn(),
  web: { on: false },
}));
vi.mock("../../../../web/runtime", () => ({ isWebBuild: () => mocks.web.on }));

vi.mock("../../../../lib/tauri", () => ({
  getDaemonVersion: mocks.getDaemonVersion,
  daemonMeetsFloor: (v: string) => v.split(".").map(Number)[1] >= 10,
  uploadSourceFiles: mocks.uploadSourceFiles,
  openFile: mocks.openFile,
  addSource: mocks.addSource,
  removeSource: mocks.removeSource,
  syncRegisteredSource: mocks.syncRegisteredSource,
  listZoteroCollections: mocks.listZoteroCollections,
  uploadDroppedFile: mocks.uploadDroppedFile,
  takeBackUploads: mocks.takeBackUploads,
  checkFolder: mocks.checkFolder,
  fetchWebpage: mocks.fetchWebpage,
  ingestWebpage: mocks.ingestWebpage,
  deleteFileChunks: mocks.deleteFileChunks,
  listSpaces: mocks.listSpaces,
  detectObsidianVaults: mocks.detectObsidianVaults,
  linkObsidianVault: mocks.linkObsidianVault,
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: mocks.openDialog }));
vi.mock("sonner", () => ({ toast: vi.fn() }));

const nothing = { added: [], already: [], skipped: [], chatExports: [], paths: [] };
function folder(path: string, more = {}) {
  return { path, exists: true, is_dir: true, readable: true, ...more };
}
const box = () => screen.getByTestId("source-add-input");
function paste(text: string) {
  fireEvent.paste(box(), { clipboardData: { getData: () => text } });
}
function drop(data: object) {
  fireEvent.drop(document, { dataTransfer: { getData: () => "", items: [], files: [], ...data } });
}

function wrap(ui: React.ReactNode) {
  return <QueryClientProvider client={new QueryClient()}>{ui}</QueryClientProvider>;
}

describe("AddSourceMenu", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    mocks.web.on = false;
    mocks.getDaemonVersion.mockResolvedValue("0.11.0");
    mocks.checkFolder.mockImplementation(async (path: string) => folder(path));
    mocks.listZoteroCollections.mockRejectedValue(new Error("not running"));
    mocks.fetchWebpage.mockResolvedValue({ title: "Acme pricing", content: "Team is $12.", url: "https://acme.com/pricing" });
    mocks.ingestWebpage.mockResolvedValue({ chunks_created: 1, document_id: "x" });
    mocks.deleteFileChunks.mockResolvedValue(undefined);
    mocks.takeBackUploads.mockResolvedValue(undefined);
    mocks.addSource.mockResolvedValue({ id: "connected", path: "/Users/me/research", source_type: "directory" });
    mocks.syncRegisteredSource.mockResolvedValue({ files_found: 1, ingested: 1, skipped: 0, errors: 0 });
    mocks.detectObsidianVaults.mockResolvedValue([]);
    mocks.linkObsidianVault.mockResolvedValue({ vaults: [{ path: "/Users/me/vault", folder: "vault" }], notes_added: 2 });
  });

  it("UX-ADD-2 asks for no kind: one box, the picker links and two quiet links", async () => {
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    expect(await screen.findByRole("dialog", { name: "Add to Wenlan" })).toBeInTheDocument();
    expect(box()).toHaveFocus();
    expect(await screen.findByTestId("source-add-zotero")).toHaveTextContent("Import from Zotero");
    expect(screen.getAllByRole("button").map((button) => button.textContent).filter(Boolean)).toEqual(
      ["files", "a folder", "Get your past ChatGPT or Claude chats", "Import from Zotero"]);
  });

  it("UX-ADD-2 a pasted link is saved at once with its page's text, and Undo takes it back", async () => {
    const onClose = vi.fn();
    render(wrap(<AddSourceMenu onClose={onClose} />));
    paste("https://acme.com/pricing");
    const row = await screen.findByText("acme.com. Saved with its text.");
    expect(row.closest("li")).toHaveTextContent("Acme pricing");
    expect(mocks.ingestWebpage).toHaveBeenCalledWith({ url: "https://acme.com/pricing", title: "Acme pricing", content: "Team is $12.", create_only: true });
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(mocks.deleteFileChunks).toHaveBeenCalledWith("webpage", "https://acme.com/pricing"));
    await waitFor(() => expect(screen.queryByTestId("source-added-row")).toBeNull());
  });

  it("a page behind a sign-in is kept as a link, and says so; its text can be written by hand", async () => {
    mocks.fetchWebpage.mockResolvedValue({ title: "Sign in", content: "Email", url: "https://acme.com/login", sign_in: true });
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    paste("https://acme.com/board");
    expect(await screen.findByText("Link only. The page needs a sign-in.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Add its text" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Text to keep" }), { target: { value: "What the board says." } });
    fireEvent.click(screen.getByRole("button", { name: "Save text" }));
    await screen.findByText("Saved with your text.");
    expect(mocks.ingestWebpage).toHaveBeenLastCalledWith({ url: "https://acme.com/board", title: "acme.com/board", content: "What the board says." });
  });

  it("a link saved before is left as it is, with nothing to undo or overwrite", async () => {
    mocks.ingestWebpage.mockRejectedValue(new Error("WEBPAGE_ALREADY_EXISTS"));
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    paste("https://acme.com/pricing");
    expect(await screen.findByText("Already in Wenlan")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
    expect(screen.queryByRole("button", { name: /text/ })).toBeNull();
  });

  it("text that is no link or path stays in the box with a plain answer", async () => {
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.change(box(), { target: { value: "my notes" } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Paste a web link, or a full path such as ~/Documents/Research.");
    expect(box()).toHaveValue("my notes");
  });

  it("a path that leads nowhere stays in the box to be corrected", async () => {
    mocks.checkFolder.mockResolvedValue({ exists: false, is_dir: false, readable: false });
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    paste("~/Reserch");
    expect(await screen.findByRole("alert")).toHaveTextContent("Nothing is at ~/Reserch. Check the path.");
    expect(box()).toHaveValue("~/Reserch");
    expect(mocks.addSource).not.toHaveBeenCalled();
  });

  it("UX-ADD-2 dropped files come in wherever they land, and Undo takes only those back", async () => {
    mocks.uploadDroppedFile.mockImplementation(async (file: File) => ({ ...nothing, added: [file.name], paths: [file.name] }));
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    drop({ files: [new File(["a"], "a.pdf"), new File(["b"], "b.md")] });
    expect(await screen.findByText("Added 2 files")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(mocks.takeBackUploads).toHaveBeenCalledWith(["a.pdf", "b.md"]));
  });

  it("UX-ADD-2 a dropped folder is named and asked for by path, since a window is not told where it is", async () => {
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    drop({ items: [{ kind: "file", webkitGetAsEntry: () => ({ isDirectory: true }), getAsFile: () => new File([], "Research") }] });
    expect(await screen.findByRole("alert")).toHaveTextContent("Research is a folder. Paste its path so Wenlan can keep up with it.");
    expect(mocks.uploadDroppedFile).not.toHaveBeenCalled();
  });

  it("UX-ADD-2 a dropped chat export opens the chat import with that file", async () => {
    mocks.uploadDroppedFile.mockResolvedValue({ ...nothing, chatExports: ["chatgpt.zip"] });
    render(wrap(<AddSourceMenu onQuickChats={vi.fn()} onClose={() => {}} />));
    drop({ files: [new File(["z"], "chatgpt.zip")] });
    expect(await screen.findByRole("dialog", { name: "Past AI chats" })).toBeInTheDocument();
    expect(screen.queryByTestId("source-chats-quick")).toBeNull();
  });

  it("UX-ADD-2 closing the chat import goes back to what else was dropped with it", async () => {
    mocks.uploadDroppedFile.mockImplementation(async (file: File) => (file.name === "chatgpt.zip"
      ? { ...nothing, chatExports: [file.name] }
      : file.name === "photo.png" ? { ...nothing, skipped: [{ name: file.name, reason: "format" }] }
      : { ...nothing, added: [file.name], paths: [file.name] }));
    const onClose = vi.fn();
    render(wrap(<AddSourceMenu onClose={onClose} />));
    drop({ files: [new File(["z"], "chatgpt.zip"), new File(["n"], "notes.md"), new File(["p"], "photo.png")] });
    await screen.findByRole("dialog", { name: "Past AI chats" });
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    const row = await screen.findByTestId("source-added-row");
    expect(row).toHaveTextContent("notes.md");
    expect(row).toHaveTextContent("photo.png");
    expect(screen.getByRole("button", { name: "Undo" })).toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("an Undo that fails says so and can be tried again", async () => {
    mocks.uploadDroppedFile.mockResolvedValue({ ...nothing, added: ["a.pdf"], paths: ["a.pdf"] });
    mocks.takeBackUploads.mockRejectedValueOnce(new Error("offline"));
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    drop({ files: [new File(["a"], "a.pdf")] });
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Couldn’t undo all of it. Try again.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(screen.queryByTestId("source-added-row")).toBeNull());
  });

  it("files copied in a file manager can be pasted", async () => {
    mocks.uploadDroppedFile.mockResolvedValue({ ...nothing, added: ["a.pdf"], paths: ["a.pdf"] });
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.paste(box(), { clipboardData: { getData: () => "a.pdf", files: [new File(["a"], "a.pdf")] } });
    expect(await screen.findByText("a.pdf")).toBeInTheDocument();
    expect(mocks.ingestWebpage).not.toHaveBeenCalled();
  });

  it("in the browser a pasted folder path is followed too, with files chosen from this computer", async () => {
    mocks.web.on = true;
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    expect(await screen.findByTestId("source-add-files")).toHaveTextContent("choose from this computer");
    expect(screen.queryByTestId("source-add-folder")).toBeNull();
    paste("/Users/me/research");
    expect(await screen.findByText("Connected. Changes come in by themselves.")).toBeInTheDocument();
    expect(mocks.addSource).toHaveBeenCalledWith("directory", "/Users/me/research", true);
    expect(mocks.openDialog).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Disconnect" }));
    expect(await screen.findByText("Disconnected. What was read stays.")).toBeInTheDocument();
    expect(mocks.removeSource).toHaveBeenCalledWith("connected");
  });

  it("offers a Zotero found on this computer as a row and opens its import in place", async () => {
    mocks.listZoteroCollections.mockResolvedValue({ server_id: "local", collections: [{ key: "A1", name: "Articles", item_count: 2 }] });
    mocks.listSpaces.mockResolvedValue([]);
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    expect(await screen.findByText("Found on this computer.")).toBeInTheDocument();
    expect(screen.queryByTestId("source-add-zotero")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Zotero/ }));
    expect(await screen.findByRole("dialog", { name: "Import from Zotero" })).toBeInTheDocument();
    expect(await screen.findByText("Connected to local Zotero")).toBeInTheDocument();
  });

  it("offers past AI chats and opens the chat export import in place", async () => {
    render(wrap(<AddSourceMenu onQuickChats={vi.fn()} onClose={() => {}} />));
    fireEvent.click(await screen.findByTestId("source-add-chats"));
    expect(await screen.findByRole("dialog", { name: "Past AI chats" })).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("source-chats-full"));
    expect(screen.getByTestId("chat-import-drop-zone")).toBeInTheDocument();
  });

  it("puts the quick paste first, with the full export (which can take a day) as a link under it", async () => {
    const onClose = vi.fn();
    const onQuickChats = vi.fn();
    render(wrap(<AddSourceMenu start="chats" onQuickChats={onQuickChats} onClose={onClose} />));
    expect(await screen.findByRole("dialog", { name: "Past AI chats" })).toBeInTheDocument();
    expect(screen.getByTestId("source-chats-quick")).toHaveTextContent("Paste what your AI remembers about you");
    expect(screen.queryByTestId("chat-import-drop-zone")).toBeNull();
    fireEvent.click(screen.getByTestId("source-chats-quick"));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onQuickChats).toHaveBeenCalledTimes(1);
  });

  it("UX-MEM-9 does not offer what your AI tools remember: it has its own row on Settings → Sources", async () => {
    render(wrap(<AddSourceMenu start="chats" onQuickChats={vi.fn()} onClose={() => {}} />));
    expect(await screen.findByRole("dialog", { name: "Past AI chats" })).toBeInTheDocument();
    expect(screen.queryByText(/What AI remembers|What your AI tools remember/)).toBeNull();
    expect(screen.queryByTestId("ai-memory-here")).toBeNull();
    fireEvent.click(screen.getByTestId("source-chats-full"));
    expect(screen.getByTestId("chat-import-drop-zone")).toBeInTheDocument();
    expect(screen.queryByTestId("source-chats-quick")).toBeNull();
  });

  it("opens past AI chats straight at the export where there is no quick paste", async () => {
    render(wrap(<AddSourceMenu start="chats" onClose={() => {}} />));
    expect(await screen.findByRole("dialog", { name: "Past AI chats" })).toBeInTheDocument();
    expect(screen.getByTestId("chat-import-drop-zone")).toBeInTheDocument();
    expect(screen.queryByTestId("source-chats-quick")).toBeNull();
  });

  it("shows the update-daemon notice on an old daemon", async () => {
    mocks.getDaemonVersion.mockResolvedValue("0.9.5");
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    await screen.findByText("Your daemon needs an update to index files.");
  });

  it("picks several files at once, Word and zip included, and says it once", async () => {
    mocks.getDaemonVersion.mockResolvedValue("0.11.0");
    mocks.openDialog.mockResolvedValue(["/Users/me/a.pdf", "/Users/me/b.docx", "/Users/me/notes.zip"]);
    mocks.uploadSourceFiles.mockResolvedValue({ added: ["a.pdf", "b.docx", "notes.zip/x.md"], already: [], skipped: [], chatExports: [], paths: ["new"] });
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.click(await screen.findByTestId("source-add-files"));
    await waitFor(() => expect(mocks.uploadSourceFiles).toHaveBeenCalledWith(["/Users/me/a.pdf", "/Users/me/b.docx", "/Users/me/notes.zip"]));
    expect(mocks.openDialog).toHaveBeenCalledWith(expect.objectContaining({ multiple: true, filters: [expect.objectContaining({ extensions: ["pdf", "docx", "md", "txt", "zip"] })] }));
    expect(await screen.findByText("Added 3 files")).toBeInTheDocument();
    expect(screen.getAllByTestId("source-added-row")).toHaveLength(1);
  });

  it("names each file that did not come in, and why, instead of losing it", async () => {
    const onClose = vi.fn();
    mocks.getDaemonVersion.mockResolvedValue("0.11.0");
    mocks.openDialog.mockResolvedValue(["/Users/me/a.pdf", "/Users/me/scan.pdf", "/Users/me/huge.pdf"]);
    mocks.uploadSourceFiles.mockResolvedValue({ added: ["a.pdf"], already: [], skipped: [{ name: "scan.pdf", reason: "noText" }, { name: "huge.pdf", reason: "tooBig" }], chatExports: [], paths: ["new"] });
    render(wrap(<AddSourceMenu onClose={onClose} />));
    fireEvent.click(await screen.findByTestId("source-add-files"));
    const report = await screen.findByTestId("source-added-row");
    await waitFor(() => expect(report).toHaveTextContent("a.pdf"));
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
    expect(await screen.findByTestId("source-add-chats")).toBeInTheDocument();
  });

  it("opens the system folder picker directly and keeps the folder in sync without asking", async () => {
    mocks.openDialog.mockResolvedValue("/Users/me/research");
    const close = vi.fn();
    render(wrap(<AddSourceMenu onClose={close} />));
    fireEvent.click(await screen.findByTestId("source-add-folder"));
    expect(screen.queryByRole("dialog", { name: "Sync or import once?" })).toBeNull();
    await waitFor(() => expect(mocks.addSource).toHaveBeenCalledWith("directory", "/Users/me/research", true));
    expect(mocks.openDialog).toHaveBeenCalledWith({ title: "Folder", directory: true, multiple: false });
    expect(await screen.findByText("Connected. Changes come in by themselves.")).toBeInTheDocument();
    expect(close).not.toHaveBeenCalled();
    expect(mocks.syncRegisteredSource).toHaveBeenCalledWith("connected");
  });

  it("does not register a source when the native folder picker is cancelled", async () => {
    mocks.openDialog.mockResolvedValue(null);
    const close = vi.fn();
    render(wrap(<AddSourceMenu onClose={close} />));
    fireEvent.click(await screen.findByTestId("source-add-folder"));
    await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
    expect(mocks.checkFolder).not.toHaveBeenCalled();
    expect(mocks.addSource).not.toHaveBeenCalled();
    expect(close).not.toHaveBeenCalled();
  });

  it("a vault picked from the folder entry is linked into the Wiki, with that vault already chosen (UX-ADD-3)", async () => {
    mocks.openDialog.mockResolvedValue("/Users/me/vault");
    mocks.checkFolder.mockResolvedValue(folder("/Users/me/vault", { notes_app: "obsidian" }));
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.click(await screen.findByTestId("source-add-folder"));
    expect(await screen.findByRole("dialog", { name: "Link an Obsidian vault" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Link" }));
    await waitFor(() => expect(mocks.linkObsidianVault).toHaveBeenCalledWith("/Users/me/vault"));
    expect(mocks.addSource).not.toHaveBeenCalled();
  });

  it("recognises a Logseq graph picked from the folder entry and connects it with its own source type", async () => {
    mocks.openDialog.mockResolvedValue("/Users/me/graph");
    mocks.checkFolder.mockResolvedValue(folder("/Users/me/graph", { notes_app: "logseq" }));
    mocks.addSource.mockResolvedValue({ id: "logseq-graph", path: "/Users/me/graph", source_type: "logseq" });
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.click(await screen.findByTestId("source-add-folder"));
    await waitFor(() => expect(mocks.addSource).toHaveBeenCalledWith("logseq", "/Users/me/graph", true));
    await waitFor(() => expect(mocks.syncRegisteredSource).toHaveBeenCalledWith("logseq-graph"));
  });

  it("keeps the connection when the first read fails and reports where to retry", async () => {
    mocks.openDialog.mockResolvedValue("/Users/me/research");
    mocks.syncRegisteredSource.mockRejectedValue(new Error("offline"));
    render(wrap(<AddSourceMenu onClose={() => {}} />));
    fireEvent.click(await screen.findByTestId("source-add-folder"));
    expect(await screen.findByText("First update failed. Try Refresh in Info.")).toBeInTheDocument();
    expect(mocks.addSource).toHaveBeenCalledTimes(1);
  });

});
