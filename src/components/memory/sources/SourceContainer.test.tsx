// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { getChunks, getKnowledgePath, getKnowledgePathInfo, getNoteAiChanges, listIndexedFiles, listNoteProposals, listRegisteredSources, listUnreadableFiles, readSourceDir, readSourceText, removeSource, setSourceFollowChanges, syncRegisteredSource, type RegisteredSource } from "../../../lib/tauri";
import SourceLibrary, { type SourceLibraryState } from "./SourceLibrary";
import { useState } from "react";

vi.mock("../../../lib/tauri", () => ({
  uploadsFolder: vi.fn().mockResolvedValue("/Users/me/.wenlan/sources"),
  deleteUploadedFile: vi.fn(),
  getActiveImportBatches: vi.fn().mockResolvedValue({ batches: [] }),
  listIndexedFiles: vi.fn(),
  listRegisteredSources: vi.fn(),
  listUnreadableFiles: vi.fn(),
  PAGE_WAITS_FOR_MODEL: "page_waits_for_model",
  readSourceDir: vi.fn(),
  getChunks: vi.fn(),
  readSourceText: vi.fn(),
  removeSource: vi.fn(),
  syncRegisteredSource: vi.fn(),
  setSourceFollowChanges: vi.fn(),
  sourceFollowsChanges: (s: { status: unknown }) => s.status !== "Paused",
  openFile: vi.fn(),
  getKnowledgePathInfo: vi.fn(),
  setKnowledgePath: vi.fn(),
  restartDaemonToMovePages: vi.fn(),
  getKnowledgePath: vi.fn(),
  getNoteAiChanges: vi.fn(),
  setNoteAiChanges: vi.fn(),
  listNoteProposals: vi.fn(),
  getNoteProposal: vi.fn(),
  acceptNoteProposal: vi.fn(),
  dismissNoteProposal: vi.fn(),
}));

vi.mock("../../../web/runtime", () => ({ isWebBuild: vi.fn(() => false) }));
import { isWebBuild } from "../../../web/runtime";

const source: RegisteredSource = {
  id: "vault-1", source_type: "obsidian", path: "/notes/Vault", status: "Active",
  last_sync: 1_728_000_000, file_count: 12, memory_count: 8,
};
const originalMatchMedia = Object.getOwnPropertyDescriptor(window, "matchMedia");

function TestLibrary({ initial = { search: "", filter: "all" } }: { initial?: SourceLibraryState }) {
  const [state, setState] = useState<SourceLibraryState>(initial);
  return <SourceLibrary onAdd={vi.fn()} onOpenDocument={vi.fn()} state={state} onStateChange={setState} />;
}

function renderLibrary(initial?: SourceLibraryState) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><TestLibrary initial={initial} /></QueryClientProvider>);
}

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(listRegisteredSources).mockResolvedValue([source]);
  vi.mocked(listIndexedFiles).mockResolvedValue([]);
  vi.mocked(listUnreadableFiles).mockResolvedValue([]);
  vi.mocked(getKnowledgePathInfo).mockResolvedValue({ path: "/home/me/.wenlan/pages" });
  vi.mocked(readSourceDir).mockResolvedValue([]);
  vi.mocked(readSourceText).mockResolvedValue("");
  vi.mocked(syncRegisteredSource).mockResolvedValue({ files_found: 0, ingested: 0, skipped: 0, errors: 0 });
  vi.mocked(getKnowledgePath).mockResolvedValue("/home/me/.wenlan/pages");
  vi.mocked(getNoteAiChanges).mockImplementation(async (_id, path) => ({ path, value: "never", from: "default" }));
  vi.mocked(listNoteProposals).mockResolvedValue([]);
  Object.defineProperty(window, "matchMedia", { configurable: true, value: vi.fn().mockReturnValue({
    matches: true, media: "(min-width: 1100px)", addEventListener: vi.fn(), removeEventListener: vi.fn(),
  }) });
});

afterEach(() => {
  if (originalMatchMedia) Object.defineProperty(window, "matchMedia", originalMatchMedia);
  else Reflect.deleteProperty(window, "matchMedia");
});

describe("Sources containers", () => {
  it("switches a synced source to import-once from its Info panel", async () => {
    vi.mocked(setSourceFollowChanges).mockResolvedValue({ ...source, status: "Paused" });
    renderLibrary();
    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*(Vault|vault-1)/i }));
    const toggle = await screen.findByRole("button", { name: "Keep in sync" });
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByText(/Checked for changes about every 30 seconds/)).toBeInTheDocument();
    fireEvent.click(toggle);
    await waitFor(() => expect(setSourceFollowChanges).toHaveBeenCalledWith("vault-1", false));
  });

  it("shows an import-once source as imported once with Refresh still available", async () => {
    vi.mocked(listRegisteredSources).mockResolvedValue([{ ...source, status: "Paused" }]);
    renderLibrary();
    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*(Vault|vault-1)/i }));
    expect(await screen.findByRole("button", { name: "Keep in sync" })).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByText("Imported once")).toBeInTheDocument();
    expect(screen.getByText(/Later changes wait until you Refresh/)).toBeInTheDocument();
    expect(screen.queryByText(/about every 30 seconds/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /^Refresh$/ }));
    await waitFor(() => expect(syncRegisteredSource).toHaveBeenCalledWith("vault-1"));
  });

  it("opens a Vault, enters a nested folder, and returns through its breadcrumb", async () => {
    vi.mocked(readSourceDir).mockImplementation(async (path) => path === source.path
      ? [{ name: "Projects", isDirectory: true }, { name: "root.md", isDirectory: false }]
      : [{ name: "Nested", isDirectory: true }]);
    renderLibrary();

    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*(Vault|vault-1)/i }));
    expect(await screen.findByText("Projects")).toBeInTheDocument();
    const info = await screen.findByText(/Wenlan changes your notes only when you accept/);
    expect(info).toBeInTheDocument();
    expect(screen.getByText("12")).toBeInTheDocument();
    expect(screen.getByText("8")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Refresh|refresh/ }));
    await waitFor(() => expect(syncRegisteredSource).toHaveBeenCalledWith(source.id));
    fireEvent.click(screen.getByRole("button", { name: /Close/ }));
    expect(screen.queryByText(/Wenlan reads your notes here/)).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /memoryPanel|Information|info/i }));
    expect(await screen.findByText(/Wenlan changes your notes only when you accept/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Projects/ }));
    expect(await screen.findByText("Nested")).toBeInTheDocument();
    await waitFor(() => expect(readSourceDir).toHaveBeenCalledWith("/notes/Vault/Projects"));

    const breadcrumbs = screen.getByRole("navigation", { name: /sourceContainer\.breadcrumb|Breadcrumb/ });
    fireEvent.click(within(breadcrumbs).getAllByRole("button")[1]);
    expect(await screen.findByText("root.md")).toBeInTheDocument();
    await waitFor(() => expect(readSourceDir).toHaveBeenCalledWith(source.path));
  });

  it("keeps folder read errors visible and retries the same directory", async () => {
    vi.mocked(readSourceDir).mockRejectedValueOnce(new Error("unreadable")).mockResolvedValue([{ name: "Recovered", isDirectory: true }]);
    vi.mocked(readSourceText).mockRejectedValue(new Error("is a directory"));
    renderLibrary();
    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*(Vault|vault-1)/i }));

    expect(await screen.findByRole("alert")).toHaveTextContent(/Could not read this folder|sourceContainer\.folderReadError/);
    fireEvent.click(screen.getByRole("button", { name: /Try again|retryFolder/ }));
    expect(await screen.findByText("Recovered")).toBeInTheDocument();
    expect(readSourceDir).toHaveBeenCalledTimes(2);
  });

  it("opens a single file added as a source as a file, with Remove and no folder error", async () => {
    vi.mocked(listRegisteredSources).mockResolvedValue([{ ...source, id: "file-1", source_type: "directory", path: "/docs/Plan.md", is_file: true }]);
    vi.mocked(listIndexedFiles).mockResolvedValue([{ source: "file", source_agent: "directory", source_id: "file-1::/docs/Plan.md", title: "Plan", chunk_count: 1, last_modified: 10 }]);
    vi.mocked(readSourceText).mockResolvedValue("# Plan\n\nBody.");
    vi.mocked(removeSource).mockResolvedValue(undefined);
    renderLibrary();
    fireEvent.click((await screen.findAllByRole("button", { name: /Plan/ }))[0]);

    expect(await screen.findByText("Body.")).toBeInTheDocument();
    expect(screen.queryByText(/Could not read this folder|folderReadError/)).not.toBeInTheDocument();
    expect(screen.getByText("File")).toBeInTheDocument();
    expect(screen.getByText("Keep in sync")).toBeInTheDocument();
    expect(readSourceText).toHaveBeenCalledWith("/docs/Plan.md");
    expect(screen.getByRole("button", { name: "Remove" })).toBeInTheDocument();
  });

  it("keeps a dotted folder whose read fails as a folder with its error, Retry and Remove", async () => {
    vi.mocked(listRegisteredSources).mockResolvedValue([{ ...source, id: "dir-1", source_type: "directory", path: "/work/notes.v2" }]);
    vi.mocked(readSourceDir).mockRejectedValue(new Error("native only"));
    vi.mocked(readSourceText).mockRejectedValue(new Error("is a directory"));
    renderLibrary();
    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*notes\.v2/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Could not read this folder|folderReadError/);
    expect(screen.getByRole("button", { name: /Try again|retryFolder/ })).toBeInTheDocument();
  });

  it("labels a one-file source File in the library, whatever its indexed rows look like", async () => {
    vi.mocked(listRegisteredSources).mockResolvedValue([{ ...source, id: "directory-plan", source_type: "directory", path: "/x/.wenlan/specs/plan.md", file_count: 1, is_file: true }]);
    renderLibrary();
    expect(await screen.findByText(/^File · /)).toBeInTheDocument();
    expect(screen.queryByText(/^Folder · /)).not.toBeInTheDocument();
  });

  it("in the web build, opens a one-file source from its indexed passages, never reading the computer", async () => {
    vi.mocked(isWebBuild).mockReturnValue(true);
    vi.mocked(listRegisteredSources).mockResolvedValue([{ ...source, id: "directory-plan", source_type: "directory", path: "/x/.wenlan/specs/plan.md", file_count: 1, is_file: true }]);
    const id = "directory-plan::/x/.wenlan/specs/plan.md";
    vi.mocked(listIndexedFiles).mockResolvedValue([{ source: "memory", source_agent: "folder", source_id: id, title: "Plan", chunk_count: 2, last_modified: 10 }]);
    vi.mocked(getChunks).mockResolvedValue([
      { id: "c2", content: "Second passage.", chunk_index: 1, chunk_type: null, language: null },
      { id: "c1", content: "# Plan\n\nFirst passage.", chunk_index: 0, chunk_type: null, language: null },
    ]);
    renderLibrary();
    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*File · \/x\// }));
    expect(await screen.findByText("First passage.")).toBeInTheDocument();
    expect(screen.getByText("Second passage.")).toBeInTheDocument();
    expect(getChunks).toHaveBeenCalledWith("memory", id);
    expect(screen.queryByText(/Could not read this folder|folderReadError/)).not.toBeInTheDocument();
    expect(readSourceDir).not.toHaveBeenCalled();
    expect(readSourceText).not.toHaveBeenCalled();
    vi.mocked(isWebBuild).mockReturnValue(false);
  });

  it("in the app, opens a one-file source that is not indexed yet by reading the file", async () => {
    vi.mocked(listRegisteredSources).mockResolvedValue([{ ...source, id: "file-2", source_type: "directory", path: "/docs/New.md", is_file: true }]);
    vi.mocked(readSourceText).mockResolvedValue("# New\n\nFresh body.");
    renderLibrary();
    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*New\.md/ }));
    expect(await screen.findByText("Fresh body.")).toBeInTheDocument();
    expect(screen.queryByText(/Could not read this folder|folderReadError/)).not.toBeInTheDocument();
    expect(readSourceDir).not.toHaveBeenCalled();
  });

  it("keeps a folder with indexed files as a folder when its read fails, without reading it as text", async () => {
    vi.mocked(listRegisteredSources).mockResolvedValue([{ ...source, id: "dir-3", source_type: "directory", path: "/docs/Research" }]);
    vi.mocked(listIndexedFiles).mockResolvedValue([{ source: "file", source_agent: "directory", source_id: "dir-3::/docs/Research/Outline.txt", title: "Outline", chunk_count: 1, last_modified: 10 }]);
    vi.mocked(readSourceDir).mockRejectedValue(new Error("temporarily unavailable"));
    vi.mocked(readSourceText).mockResolvedValue("not a folder?");
    renderLibrary();
    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*Research/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Could not read this folder|folderReadError/);
    expect(readSourceText).not.toHaveBeenCalled();
  });

  it("in the web build, lists a folder source's indexed files and subfolders instead of reading the folder", async () => {
    vi.mocked(isWebBuild).mockReturnValue(true);
    vi.mocked(listRegisteredSources).mockResolvedValue([{ ...source, id: "directory-docs", source_type: "directory", path: "/docs" }]);
    vi.mocked(listIndexedFiles).mockResolvedValue([
      { source: "memory", source_agent: "folder", source_id: "directory-docs::/docs/Overview.md", title: "Overview", chunk_count: 1, last_modified: 10 },
      { source: "memory", source_agent: "folder", source_id: "directory-docs::/docs/Research/Outline.md", title: "Outline", chunk_count: 1, last_modified: 10 },
      { source: "memory", source_agent: "folder", source_id: "other-source::/docs/Stray.md", title: "Stray", chunk_count: 1, last_modified: 10 },
    ]);
    renderLibrary();
    fireEvent.click((await screen.findAllByRole("button", { name: /^(?!More for).*docs/ }))[0]);
    expect(await screen.findByRole("button", { name: /Overview\.md/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Research/ }));
    expect(await screen.findByRole("button", { name: /Outline\.md/ })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Stray/ })).not.toBeInTheDocument();
    expect(screen.queryByText(/Could not read this folder|folderReadError/)).not.toBeInTheDocument();
    expect(readSourceDir).not.toHaveBeenCalled();
    vi.mocked(isWebBuild).mockReturnValue(false);
  });

  it("offers Remove on the source root only, not for a file inside a folder", async () => {
    vi.mocked(readSourceDir).mockResolvedValue([{ name: "notes.md", isDirectory: false }]);
    vi.mocked(readSourceText).mockResolvedValue("Body text");
    renderLibrary();
    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for)(?:.*Vault|.*vault-1)/i }));
    await screen.findByRole("button", { name: /notes\.md/ });
    expect(screen.getByRole("button", { name: "Remove" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /notes\.md/ }));
    expect(await screen.findByText("Body text")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Remove" })).not.toBeInTheDocument();
  });

  it("reads the complete local Markdown file through the shared document layout", async () => {
    vi.mocked(readSourceDir).mockResolvedValue([{ name: "notes.md", isDirectory: false }]);
    vi.mocked(readSourceText).mockResolvedValue("# Notes\n\nFirst paragraph.\n\nEntire local file, including later paragraphs.");
    vi.mocked(listIndexedFiles).mockResolvedValue([
      { source: "memory", source_agent: "obsidian", source_id: "vault-1::/notes/Vault/notes.md::0", title: "Notes", chunk_count: 1, last_modified: 10 },
      { source: "memory", source_agent: "obsidian", source_id: "vault-1::/notes/Vault/notes.md::1", title: "Notes", chunk_count: 2, last_modified: 10 },
    ]);
    renderLibrary();

    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*(Vault|vault-1)/i }));
    fireEvent.click(await screen.findByRole("button", { name: /notes\.md/ }));
    expect(await screen.findByText("Entire local file, including later paragraphs.")).toBeInTheDocument();
    expect(readSourceText).toHaveBeenCalledWith("/notes/Vault/notes.md");
    expect(document.querySelector(".reading-document-frame")).toBeInTheDocument();
    expect(await screen.findByText("In your library")).toBeInTheDocument();
    expect(screen.getByText("3 passages")).toBeInTheDocument();
  });

  it("says a file Wenlan could not read is unreadable instead of still indexing", async () => {
    vi.mocked(readSourceDir).mockResolvedValue([{ name: "scan.pdf", isDirectory: false }, { name: "blank.txt", isDirectory: false }, { name: "waiting.txt", isDirectory: false }, { name: "read.md", isDirectory: false }]);
    vi.mocked(listUnreadableFiles).mockResolvedValue([
      { path: "/notes/Vault/scan.pdf", reason: "no text" },
      { path: "/notes/Vault/blank.txt", reason: "empty" },
      { path: "/notes/Vault/read.md", reason: "page_waits_for_model" },
    ]);
    renderLibrary();

    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*(Vault|vault-1)/i }));
    expect(await screen.findByRole("button", { name: /scan\.pdf/ })).toHaveTextContent("Couldn’t read this file");
    expect(screen.getByRole("button", { name: /read\.md/ })).toHaveTextContent("No page yet. It is made when an AI model is ready.");
    expect(listUnreadableFiles).toHaveBeenCalledWith("vault-1");

    fireEvent.click(screen.getByRole("button", { name: /blank\.txt/ }));
    expect(await screen.findByText("Couldn’t read this file")).toBeInTheDocument();
    expect(screen.queryByText("Indexing…")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Back to folder|backToFolder/ }));
    fireEvent.click(await screen.findByRole("button", { name: /waiting\.txt/ }));
    expect(await screen.findByText("Indexing…")).toBeInTheDocument();
  });

  it("names the files a refresh left out, and why", async () => {
    vi.mocked(syncRegisteredSource).mockResolvedValue({
      files_found: 2, ingested: 0, skipped: 2, errors: 0, left_out: 4,
      skipped_files: [
        { path: "/notes/Vault/Work/log.md", reason: "too_large" },
        { path: "/notes/Vault/pic.png", reason: "unsupported" },
        { path: "/notes/Vault/read.md", reason: "page_waits_for_model" },
      ],
    });
    renderLibrary();
    fireEvent.click(await screen.findByRole("button", { name: /^(?!More for).*(Vault|vault-1)/i }));
    fireEvent.click(await screen.findByRole("button", { name: /^Refresh$/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Not read in your last sync: 4" }));
    expect(screen.getByText("Work/log.md").closest("div")).toHaveTextContent("Too large. Wenlan reads .md and .txt up to 1 MB");
    expect(screen.getByText("pic.png").closest("div")).toHaveTextContent("Wenlan doesn’t read this kind of file.");
    expect(screen.getByText("and 2 more")).toBeInTheDocument();
    expect(screen.queryByText("read.md")).not.toBeInTheDocument();
  });

  it("opens straight to a note when the home points at one", async () => {
    vi.mocked(readSourceDir).mockResolvedValue([{ name: "plan.md", isDirectory: false }]);
    vi.mocked(readSourceText).mockResolvedValue("Launch in October.");
    renderLibrary({ search: "", filter: "all", container: { sourceId: "vault-1", path: "/notes/Vault/Work", file: "plan.md" } });

    expect(await screen.findByText("Launch in October.")).toBeInTheDocument();
    expect(readSourceText).toHaveBeenCalledWith("/notes/Vault/Work/plan.md");
  });
});
