// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, it, expect, vi, beforeAll, beforeEach, afterEach } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { isPagePinned, pinPage } from "./navigation/pinnedPages";
import PageDetail from "./PageDetail";
import { i18n } from "../../i18n";
import { setExperiment } from "../../lib/experiments";
import { markPageShown, pageLastShown } from "../../lib/lastLooked";
import { WorkspaceNoteGroupContext } from "./navigation/WorkspacePaneHost";
import { ScopeProvider, type ScopeState } from "./team/scope";
import type { TeamGroup } from "./team/TeamPage";
import {
  editorViewFromTextbox,
  installCodeMirrorDomPolyfills,
  pressKey,
  replaceDocument,
} from "./editor/editorTestUtils";

// Map rendering is exercised in PageDetail.tabs.test.tsx; these tests exercise
// the real editor and its autosave boundary when changing views.
vi.mock("./PageCanvas", () => ({
  default: ({ pageTitle }: { pageTitle: string }) => (
    <section aria-label={`Canvas for ${pageTitle}`} />
  ),
}));

const toast = vi.hoisted(() => vi.fn());
vi.mock("sonner", () => ({ toast }));

vi.mock("../../lib/tauri", () => ({
  RULE_REMOVED_IN_APP: "wenlan-app",
  getKnowledgeGraph: vi.fn().mockResolvedValue({entities:[],relations:[],memories:[],memory_links:[],pages:[],page_links:[]}),
  // Fails closed, which is what an older or unreachable daemon looks like:
  // the review action stays disabled unless a test opts in.
  pageReviewSupported: vi.fn().mockResolvedValue("daemon_unsupported"),
  reviewPage: vi.fn(),
  agentDisplayName: (slug: string | null) => slug,
  getPage: vi.fn().mockResolvedValue({
    id: "concept_abc",
    title: "libSQL Architecture",
    summary: "Core database layer for Origin",
    content: "libSQL is the core database layer powering Origin's memory system, chosen for its vector support and SQLite compatibility.\n\nOrigin stores 768-dimensional embeddings in F32_BLOB columns with DiskANN indexing for fast approximate nearest neighbor search. The database also hosts the knowledge graph ([[Entity Graph]]) and full-text search via FTS5 triggers. This architecture enables hybrid retrieval combining vector similarity with keyword matching through [[Reciprocal Rank Fusion]].\n\n## Open Questions\n- Performance at scale beyond 10k memories?\n\n## Sources\n- mem_1 (2026-04-01)\n- mem_2 (2026-04-01)",
    entity_id: "entity_libsql",
    domain: "architecture",
    source_memory_ids: ["mem_1", "mem_2"],
    version: 3,
    status: "active",
    created_at: "2026-04-01T00:00:00+00:00",
    last_compiled: "2026-04-07T12:00:00+00:00",
    last_modified: "2026-04-07T12:00:00+00:00",
  }),
  getPageSources: vi.fn().mockResolvedValue([
    {
      source: { page_id: "page_abc", memory_source_id: "mem_1", linked_at: 1712000000, link_reason: "page_growth" },
      memory: {
        source_id: "mem_1",
        title: "libSQL stores vectors",
        content: "libSQL stores vectors in F32_BLOB columns",
        summary: null,
        memory_type: "fact",
        domain: "architecture",
        source_agent: "claude",
        confidence: 0.9,
        confirmed: false,
        last_modified: 1712000000,
      },
    },
    {
      source: { page_id: "page_abc", memory_source_id: "mem_2", linked_at: 1712100000, link_reason: "page_growth" },
      memory: {
        source_id: "mem_2",
        title: "DiskANN indexing strategy",
        content: "DiskANN provides fast approximate nearest neighbor search",
        summary: null,
        memory_type: "fact",
        domain: "architecture",
        source_agent: "claude-code",
        confidence: 0.85,
        confirmed: true,
        last_modified: 1712100000,
      },
    },
  ]),
  clipboardWrite: vi.fn().mockResolvedValue(undefined),
  exportPagesToObsidian: vi.fn().mockResolvedValue({ exported: 1, skipped: 0, failed: 0 }),
  exportPageToObsidian: vi.fn().mockResolvedValue({ path: "/path/to/file.md" }),
  listRegisteredSources: vi.fn().mockResolvedValue([
    { id: "obsidian-vault", source_type: "obsidian", path: "/Users/test/vault", status: "Active", last_sync: null, file_count: 10, memory_count: 20 },
  ]),
  getPageLinks: vi.fn().mockResolvedValue({ outbound: [], inbound: [] }),
  getPageRevisions: vi.fn().mockResolvedValue({
    page_id: "concept_abc",
    current_version: 3,
    user_edited: false,
    stale_reason: null,
    entries: [],
  }),
  listOrphanLinks: vi.fn().mockResolvedValue({ min_count: 2, orphan_labels: [] }),
  listPages: vi.fn().mockResolvedValue([]),
  redistillPage: vi.fn().mockResolvedValue({ status: "ok", updated: true }),
  updatePage: vi.fn().mockResolvedValue({ outcome: "saved" }),
  renamePage: vi.fn(),
  getDaemonVersion: vi.fn().mockResolvedValue("0.14.1"),
  getSystemInfo: vi.fn().mockResolvedValue({ os: "macos" }),
  daemonMeetsFloor: vi.fn().mockReturnValue(true),
  recordPageEditorDiagnostic: vi.fn().mockResolvedValue(undefined),
  deletePage: vi.fn().mockResolvedValue(undefined),
  // None of this file's delete-rejection scenarios carry an entity_id body;
  // the guard-parsing path itself is covered by PageDetail.entityGuard.test.tsx.
  parseEntityGuardError: vi.fn().mockReturnValue(null),
  FACET_COLORS: {},
  STABILITY_TIERS: {},
  getPendingRevision: vi.fn().mockResolvedValue(null),
  acceptPendingRevision: vi.fn(),
  dismissPendingRevision: vi.fn(),
  getTruthStatus: vi.fn().mockResolvedValue(null),
}));

function renderWithQuery(
  ui: React.ReactElement,
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } }),
) {
  return {
    user: userEvent.setup(),
    ...render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>),
  };
}

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, reject, resolve };
}

beforeAll(() => {
  installCodeMirrorDomPolyfills();
});

async function openPageInfo(user = userEvent.setup()) {
  await user.click(await screen.findByRole("button", { name: i18n.t("pageInspector.info") }));
  return screen.getByRole("dialog", { name: i18n.t("pageInspector.label") });
}

async function selectInspectorTab(user: ReturnType<typeof userEvent.setup>, name: string) {
  const info = screen.getByRole("button", { name: i18n.t("pageInspector.info") });
  if (info.getAttribute("aria-expanded") !== "true") await user.click(info);
  await user.click(await screen.findByRole("button", { name }));
}

/** "Update from sources" lives in Info, with the sources it rebuilds from. */
async function clickUpdateFromSources(user: ReturnType<typeof userEvent.setup>) {
  const info = screen.getByRole("button", { name: i18n.t("pageInspector.info") });
  if (info.getAttribute("aria-expanded") !== "true") await user.click(info);
  await user.click(await screen.findByRole("button", { name: "Update from sources" }));
}

async function makeNextPageResolvable() {
  const { getPage } = await import("../../lib/tauri");
  const getPageMock = getPage as ReturnType<typeof vi.fn>;
  const currentPage = await getPage("concept_abc");
  getPageMock.mockImplementation(async (id: string) => {
    if (id !== "concept_next") return currentPage;
    return {
      id: "concept_next",
      title: "Next Page",
      summary: null,
      content: "Next page content.",
      entity_id: null,
      domain: null,
      source_memory_ids: [],
      version: 1,
      status: "active",
      created_at: "2026-04-09T00:00:00+00:00",
      last_compiled: "2026-04-09T12:00:00+00:00",
      last_modified: "2026-04-09T12:00:00+00:00",
    };
  });
  getPageMock.mockClear();
}

describe("PageDetail", () => {
  const defaultProps = {
    pageId: "concept_abc",
    onBack: vi.fn(),
    onMemoryClick: vi.fn(),
    onPageClick: vi.fn(),
  };

  beforeEach(async () => {
    vi.clearAllMocks();
    await i18n.changeLanguage("en");
  });

  it("reads an authored page as written: its own Sources, a distinct H1 and literal code", async () => {
    const { getPage } = await import("../../lib/tauri");
    const baseline = await getPage("concept_abc");
    const fence = "`".repeat(3);
    vi.mocked(getPage).mockResolvedValueOnce({
      ...baseline!,
      title: "My title",
      creation_kind: "authored",
      summary: null,
      citations: [],
      content: [
        "# A different heading",
        "",
        "## Sources",
        "My own bibliography",
        "",
        `${fence}md`,
        "[[Missing]]. Array [1].",
        "a | b | c",
        fence,
      ].join("\n"),
    });
    renderWithQuery(<PageDetail {...defaultProps} initialMode="read" />);
    expect(await screen.findByRole("heading", { name: "A different heading" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Sources", level: 2 })).toBeInTheDocument();
    const reading = screen.getByTestId("page-document-reading");
    expect(reading).toHaveTextContent("My own bibliography");
    expect(reading.querySelector("pre code")?.textContent).toBe("[[Missing]]. Array [1].\na | b | c\n");
  });

  it("renders page title", async () => {
    renderWithQuery(<PageDetail {...defaultProps} />);
    expect(await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Rename page" })).toHaveTextContent("libSQL Architecture");
    expect(screen.getAllByRole("heading", { level: 1 })).toHaveLength(1);
  });

  it("opens rename from the page title and cancels without changing it", async () => {
    const { getPage, renamePage, updatePage } = await import("../../lib/tauri");
    const { user } = renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />);

    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    const currentPage = await getPage("concept_abc");
    if (!currentPage) throw new Error("Missing page fixture");
    const savedPage = {
      ...currentPage,
      content: "Body saved before renaming",
      version: 4,
    };
    await vi.mocked(getPage).withImplementation(async () => savedPage, async () => {
      act(() => replaceDocument(editorViewFromTextbox(editor), "Body saved before renaming"));
      await user.click(screen.getByRole("button", { name: "Rename page" }));
      expect(await screen.findByRole("textbox", { name: "Page title" })).toHaveValue("libSQL Architecture");
      expect(updatePage).toHaveBeenCalledWith(expect.objectContaining({
        id: "concept_abc",
        content: "Body saved before renaming",
        expectedVersion: 3,
      }));

      expect(renamePage).not.toHaveBeenCalled();
      await user.click(screen.getByRole("button", { name: "Cancel rename" }));
      expect(await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" })).toBeInTheDocument();
      expect(screen.getByText("Body saved before renaming")).toBeInTheDocument();
    });
  });

  it("renames a page with its current version and keeps its content", async () => {
    const { getPage, renamePage } = await import("../../lib/tauri");
    (renamePage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      id: "concept_abc",
      title: "Renamed architecture",
      version: 4,
    });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(["page-links", "referencing-note"], {
      outbound: [{ label: "libSQL Architecture", target_page_id: "concept_abc", target_title: "libSQL Architecture" }],
      inbound: [],
    });
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />, client);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    const currentPage = await getPage("concept_abc");
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      ...currentPage,
      title: "Renamed architecture",
      version: 4,
    });
    await user.click(screen.getByRole("button", { name: "Rename page" }));
    const titleInput = screen.getByRole("textbox", { name: "Page title" });
    await user.clear(titleInput);
    await user.type(titleInput, "Renamed architecture");
    await user.click(screen.getByRole("button", { name: "Save title" }));

    expect(renamePage).toHaveBeenCalledWith("concept_abc", "Renamed architecture", 3);
    expect(await screen.findByRole("heading", { level: 1, name: "Renamed architecture" })).toBeInTheDocument();
    expect(client.getQueryState(["page-links", "referencing-note"])?.isInvalidated).toBe(true);
    expect(screen.getByText(/libSQL is the core database layer powering Origin/)).toBeInTheDocument();
  });

  it("tells the person how many other pages had their links updated", async () => {
    const { getPage, renamePage } = await import("../../lib/tauri");
    toast.mockClear();
    (renamePage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      id: "concept_abc",
      title: "Renamed architecture",
      version: 4,
      links_updated: 2,
      links_pending_review: 0,
      links_not_updated: 0,
    });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(["page", "referencing-note"], { id: "referencing-note", version: 5 });
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />, client);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    const currentPage = await getPage("concept_abc");
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ ...currentPage, title: "Renamed architecture", version: 4 });
    await user.click(screen.getByRole("button", { name: "Rename page" }));
    const titleInput = screen.getByRole("textbox", { name: "Page title" });
    await user.clear(titleInput);
    await user.type(titleInput, "Renamed architecture");
    await user.click(screen.getByRole("button", { name: "Save title" }));

    await waitFor(() => expect(toast).toHaveBeenCalledWith("Updated links in 2 pages."));
    expect(client.getQueryState(["page", "referencing-note"])?.isInvalidated).toBe(true);
  });

  it("lets the IME own Enter and Escape while the rename field composes", async () => {
    const { renamePage } = await import("../../lib/tauri");
    (renamePage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ id: "concept_abc", title: "架構筆記", version: 4 });
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    await user.click(screen.getByRole("button", { name: "Rename page" }));
    const titleInput = screen.getByRole("textbox", { name: "Page title" });
    fireEvent.compositionStart(titleInput);
    fireEvent.change(titleInput, { target: { value: "架構筆記" } });
    // Ready to save, so only the composition can be what holds it back.
    await waitFor(() => expect(screen.getByRole("button", { name: "Save title" })).toBeEnabled());
    // Enter picks the candidate; Escape drops the preedit. Neither leaves rename.
    expect(fireEvent.keyDown(titleInput, { key: "Enter" })).toBe(false);
    fireEvent.submit(titleInput.closest("form")!);
    fireEvent.keyDown(titleInput, { key: "Escape" });
    expect(renamePage).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Page title" })).toHaveValue("架構筆記");

    fireEvent.compositionEnd(titleInput, { data: "架構筆記" });
    await user.click(screen.getByRole("button", { name: "Save title" }));
    expect(renamePage).toHaveBeenCalledWith("concept_abc", "架構筆記", 3);
  });

  it("cancels a page rename without changing the title", async () => {
    const { renamePage } = await import("../../lib/tauri");
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    await user.click(screen.getByRole("button", { name: "Rename page" }));
    await user.click(screen.getByRole("button", { name: "Cancel rename" }));

    expect(renamePage).not.toHaveBeenCalled();
    expect(screen.getByRole("heading", { level: 1, name: "libSQL Architecture" })).toBeInTheDocument();
  });

  it("UX-SAVE-3 keeps the caret in the title after a refused rename, so Escape only cancels it", async () => {
    const { renamePage } = await import("../../lib/tauri");
    (renamePage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("page title already exists"));
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    await user.click(screen.getByRole("button", { name: "Rename page" }));
    await user.type(screen.getByRole("textbox", { name: "Page title" }), " two{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("Another page already has this title.");
    expect(screen.getByRole("textbox", { name: "Page title" })).toHaveFocus();
    expect(screen.getByRole("textbox", { name: "Page title" })).toHaveValue("libSQL Architecture two");
    await user.keyboard("{Escape}");
    expect(screen.getByRole("heading", { level: 1, name: "libSQL Architecture" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Rename page" })).toHaveFocus();
    expect(defaultProps.onBack).not.toHaveBeenCalled();
  });

  it("puts the caret back in the title when Save title was clicked and the name was refused", async () => {
    const { renamePage } = await import("../../lib/tauri");
    (renamePage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("page title already exists"));
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    await user.click(screen.getByRole("button", { name: "Rename page" }));
    await user.type(screen.getByRole("textbox", { name: "Page title" }), " two");
    await user.click(screen.getByRole("button", { name: "Save title" }));

    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Page title" })).toHaveFocus();
  });

  it("keeps a failed page rename retryable with the proposed title", async () => {
    const { renamePage } = await import("../../lib/tauri");
    (renamePage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("daemon offline"));
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    await user.click(screen.getByRole("button", { name: "Rename page" }));
    await user.clear(screen.getByRole("textbox", { name: "Page title" }));
    await user.type(screen.getByRole("textbox", { name: "Page title" }), "Changed title");
    await user.click(screen.getByRole("button", { name: "Save title" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not rename this page. Reload and try again.");
    expect(screen.getByRole("textbox", { name: "Page title" })).toHaveValue("Changed title");

    await user.click(screen.getByRole("button", { name: "Reload page" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.getByRole("textbox", { name: "Page title" })).toHaveValue("Changed title");
    expect(screen.getByRole("textbox", { name: "Page title" })).toHaveFocus();
  });

  it.each([
    ["page title already exists", "Another page already has this title. Choose a different title."],
  ])("says why a rename was refused and retains the original page title: %s", async (reason, says) => {
    const { renamePage } = await import("../../lib/tauri");
    (renamePage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error(reason));
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    await user.click(screen.getByRole("button", { name: "Rename page" }));
    await user.clear(screen.getByRole("textbox", { name: "Page title" }));
    await user.type(screen.getByRole("textbox", { name: "Page title" }), "Proposed title");
    await user.click(screen.getByRole("button", { name: "Save title" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(says);
    expect(screen.getByRole("textbox", { name: "Page title" })).toHaveValue("Proposed title");
    expect(screen.queryByRole("button", { name: "Reload page" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Cancel rename" }));
    expect(screen.getByRole("heading", { level: 1, name: "libSQL Architecture" })).toBeInTheDocument();
  });

  it("ignores a stale rename reload after navigating to another page", async () => {
    const { getPage, renamePage } = await import("../../lib/tauri");
    const originalPage = (await getPage("concept_abc"))!;
    (renamePage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("version conflict"));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { user, rerender } = renderWithQuery(<PageDetail {...defaultProps} />, queryClient);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    await user.click(screen.getByRole("button", { name: "Rename page" }));
    await user.clear(screen.getByRole("textbox", { name: "Page title" }));
    await user.type(screen.getByRole("textbox", { name: "Page title" }), "Old page proposal");
    await user.click(screen.getByRole("button", { name: "Save title" }));
    await screen.findByRole("alert");

    const staleReload = deferred<Awaited<ReturnType<typeof getPage>>>();
    (getPage as ReturnType<typeof vi.fn>).mockImplementationOnce(() => staleReload.promise);
    await user.click(screen.getByRole("button", { name: "Reload page" }));
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      ...originalPage,
      id: "concept_next",
      title: "Next page",
      version: 8,
    });
    rerender(
      <QueryClientProvider client={queryClient}>
        <PageDetail {...defaultProps} pageId="concept_next" />
      </QueryClientProvider>,
    );
    await screen.findByRole("heading", { level: 1, name: "Next page" });

    await user.click(screen.getByRole("button", { name: "Rename page" }));
    await user.clear(screen.getByRole("textbox", { name: "Page title" }));
    await user.type(screen.getByRole("textbox", { name: "Page title" }), "Renamed next page");
    await act(async () => staleReload.resolve({ ...originalPage, version: 99 }));
    await user.click(screen.getByRole("button", { name: "Save title" }));
    expect(renamePage).toHaveBeenLastCalledWith("concept_next", "Renamed next page", 8);
  });

  it.each(["entity", "source", "imported"] as const)(
    "does not offer rename for autogenerated %s pages",
    async (creationKind) => {
      const { getPage } = await import("../../lib/tauri");
      (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
        id: "concept_abc",
        title: "Generated page",
        summary: null,
        content: "Generated page body.",
        entity_id: creationKind === "entity" ? "entity_abc" : null,
        domain: null,
        source_memory_ids: [],
        version: 1,
        status: "active",
        creation_kind: creationKind,
        created_at: "2026-07-17T11:00:00+00:00",
        last_compiled: "2026-07-17T11:55:00+00:00",
        last_modified: "2026-07-17T11:59:00+00:00",
      });
      const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

      await screen.findByRole("heading", { level: 1, name: "Generated page" });
      await user.click(screen.getByRole("button", { name: "Page actions" }));
      expect(screen.queryByRole("menuitem", { name: "Rename page" })).toBeNull();
    },
  );

  it("fetches the page with the explicit-browse intent, not the automatic default", async () => {
    const { getPage } = await import("../../lib/tauri");
    renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });

    expect(getPage).toHaveBeenCalledWith("concept_abc", "explicit");
  });

  it("opens an active page through the editor gate without stealing focus", async () => {
    const { getDaemonVersion, updatePage } = await import("../../lib/tauri");
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />, client);

    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    expect(editor).not.toHaveFocus();
    expect(getDaemonVersion).toHaveBeenCalledTimes(1);
    expect(updatePage).not.toHaveBeenCalled();

    // A background page refresh must not reinitialize the live editor.
    await act(async () => {
      await client.invalidateQueries({ queryKey: ["page", "concept_abc"] });
    });
    expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(editor);
    expect(getDaemonVersion).toHaveBeenCalledTimes(1);
  });

  it("keeps a review-origin page in reading mode", async () => {
    const { getDaemonVersion, updatePage } = await import("../../lib/tauri");
    renderWithQuery(<PageDetail {...defaultProps} initialMode="read" />);

    expect(await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" })).toBeVisible();
    expect(screen.queryByRole("textbox", { name: "Page editor" })).toBeNull();
    expect(getDaemonVersion).not.toHaveBeenCalled();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("saves a writing draft before opening the map and resumes writing on return", async () => {
    const { getPage, updatePage } = await import("../../lib/tauri");
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { user } = renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />, client);
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    const baseline = client.getQueryData(["page", "concept_abc"]);
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ ...baseline as object, content: "Draft for the map", version: 4 });
    act(() => replaceDocument(editorViewFromTextbox(editor), "Draft for the map"));
    await selectInspectorTab(user, i18n.t("pageCanvas.tabCanvas"));

    await screen.findByRole("region", { name: "Canvas for libSQL Architecture" });
    expect(updatePage).toHaveBeenCalledWith(expect.objectContaining({ content: "Draft for the map", expectedVersion: 3 }));
    expect(screen.queryByRole("textbox", { name: "Page editor" })).toBeNull();
    await user.click(screen.getByRole("button", { name: i18n.t("common.close") }));
    const resumed = await screen.findByRole("textbox", { name: "Page editor" });
    expect(editorViewFromTextbox(resumed).state.doc.toString()).toBe("Draft for the map");
    act(() => replaceDocument(editorViewFromTextbox(resumed), "Continue writing"));
    expect(editorViewFromTextbox(resumed).state.doc.toString()).toBe("Continue writing");
  });

  it("dismisses the title menu with Escape without leaving or saving the active draft", async () => {
    const { updatePage } = await import("../../lib/tauri");
    const { user } = renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />);
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    const trigger = screen.getByRole("button", { name: "Page actions" });
    trigger.focus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("menuitem", { name: "Export…" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Page actions" })).toBeNull();
    expect(trigger).toHaveFocus();
    act(() => replaceDocument(editorViewFromTextbox(editor), "Menu Escape draft"));
    expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(editor);
    expect(editorViewFromTextbox(editor).state.doc.toString()).toBe("Menu Escape draft");
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("closes page information on Escape while preserving the editor and unsaved draft", async () => {
    const { updatePage } = await import("../../lib/tauri");
    renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />);
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    const trigger = screen.getByRole("button", { name: i18n.t("pageInspector.info") });
    // Control the 650 ms debounce so CI wall-clock load cannot save the draft
    // mid-test. Testing Library's async helpers wait on a setTimeout(0) these
    // fake timers never run, so the pane is driven with synchronous events.
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      act(() => replaceDocument(editorViewFromTextbox(editor), "Keep writing after information"));
      trigger.focus();
      act(() => { fireEvent.click(trigger); });
      expect(screen.getByRole("dialog", { name: i18n.t("pageInspector.label") })).toBeInTheDocument();
      const close = screen.getByRole("button", { name: "Close" });
      expect(close).toHaveFocus();
      act(() => { pressKey(close, "Escape"); });
      expect(screen.queryByRole("dialog", { name: i18n.t("pageInspector.label") })).toBeNull();
      expect(trigger).toHaveFocus();
      expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(editor);
      expect(editorViewFromTextbox(editor).state.doc.toString()).toBe("Keep writing after information");
      expect(updatePage).not.toHaveBeenCalled();

      // The draft is still pending: its own debounce saves it once the delay elapses.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(650);
      });
      expect(updatePage).toHaveBeenCalledWith(
        expect.objectContaining({ content: "Keep writing after information" }),
      );
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps a failed map-switch draft in the same editor", async () => {
    const { updatePage } = await import("../../lib/tauri");
    (updatePage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("write failed"));
    const { user } = renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />);
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    act(() => replaceDocument(editorViewFromTextbox(editor), "Keep this draft"));
    await selectInspectorTab(user, i18n.t("pageCanvas.tabCanvas"));
    await screen.findByRole("alert");
    expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(editor);
    expect(editorViewFromTextbox(editor).state.doc.toString()).toBe("Keep this draft");
    expect(screen.getByRole("button", { name: i18n.t("pageInspector.info") })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: i18n.t("pageCanvas.tabCanvas") })).toHaveAttribute("aria-pressed", "false");
    expect(screen.queryByRole("region", { name: "Canvas for libSQL Architecture" })).toBeNull();
  });

  it("keeps an active composition in the editor when the map is requested", async () => {
    const { updatePage } = await import("../../lib/tauri");
    const { user } = renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />);
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    act(() => replaceDocument(editorViewFromTextbox(editor), "Composing draft"));
    fireEvent.compositionStart(editor);
    await selectInspectorTab(user, i18n.t("pageCanvas.tabCanvas"));
    expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(editor);
    expect(editorViewFromTextbox(editor).state.doc.toString()).toBe("Composing draft");
    expect(updatePage).not.toHaveBeenCalled();
    expect(screen.queryByRole("region", { name: "Canvas for libSQL Architecture" })).toBeNull();
    expect(screen.getByRole("button", { name: i18n.t("pageInspector.info") })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: i18n.t("pageCanvas.tabCanvas") })).toHaveAttribute("aria-pressed", "false");
    fireEvent.compositionEnd(editor);
  });

  it("keeps a conflicting map-switch draft in the editor", async () => {
    const { getPage, updatePage } = await import("../../lib/tauri");
    const original = await getPage("concept_abc");
    const { user } = renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />);
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    (updatePage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ outcome: "conflict", message: "Remote edit" });
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ ...original, content: "Remote document", version: 4 });
    act(() => replaceDocument(editorViewFromTextbox(editor), "Local conflicting draft"));
    await selectInspectorTab(user, i18n.t("pageCanvas.tabCanvas"));
    await screen.findByText("Latest source (version 4)");
    expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(editor);
    expect(editorViewFromTextbox(editor).state.doc.toString()).toBe("Local conflicting draft");
    expect(screen.queryByRole("region", { name: "Canvas for libSQL Architecture" })).toBeNull();
    expect(screen.getByRole("button", { name: i18n.t("pageInspector.info") })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: i18n.t("pageCanvas.tabCanvas") })).toHaveAttribute("aria-pressed", "false");
  });

  it("disables a pending map switch and ignores its save after navigating away", async () => {
    const { getPage, updatePage } = await import("../../lib/tauri");
    const original = await getPage("concept_abc");
    const pending = deferred<{ outcome: "saved" }>();
    (updatePage as ReturnType<typeof vi.fn>).mockReturnValueOnce(pending.promise);
    await makeNextPageResolvable();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { rerender, user } = renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />, client);
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    act(() => replaceDocument(editorViewFromTextbox(editor), "Pending map draft"));
    await selectInspectorTab(user, i18n.t("pageCanvas.tabCanvas"));
    const pendingMap = screen.getByRole("button", { name: i18n.t("pageCanvas.tabCanvas") });
    expect(pendingMap).toBeDisabled();
    expect(pendingMap).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("button", { name: i18n.t("common.close") })).toHaveFocus();
    expect(screen.queryByRole("region", { name: "Canvas for libSQL Architecture" })).toBeNull();
    expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(editor);
    await user.click(pendingMap);
    expect(updatePage).toHaveBeenCalledTimes(1);
    rerender(<QueryClientProvider client={client}><PageDetail {...defaultProps} pageId="concept_next" initialMode="edit" /></QueryClientProvider>);
    const nextEditor = await screen.findByRole("textbox", { name: "Page editor" });
    await waitFor(() => expect(editorViewFromTextbox(nextEditor).state.doc.toString()).toBe("Next page content."));
    await act(async () => pending.resolve({ outcome: "saved" }));
    expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(nextEditor);
    expect(screen.queryByRole("region", { name: "Canvas for Next Page" })).toBeNull();
    expect(screen.getByRole("button", { name: i18n.t("pageInspector.info") })).toHaveAttribute("aria-expanded", "false");
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValue(original);
  });

  it("keeps the same editor after a confirmed save and background refetch", async () => {
    const { getDaemonVersion, getPage, updatePage } = await import("../../lib/tauri");
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />, client);
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    const baseline = client.getQueryData(["page", "concept_abc"]);
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ ...baseline as object, content: "Revised Page body", version: 4 });
    act(() => {
      replaceDocument(editorViewFromTextbox(editor), "Revised Page body");
      pressKey(editor, "s", { ctrlKey: true });
    });

    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Saved"));
    expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(editor);
    expect(updatePage).toHaveBeenCalledWith(expect.objectContaining({
      id: "concept_abc",
      content: "Revised Page body",
      expectedVersion: 3,
    }));
    await act(async () => {
      await client.invalidateQueries({ queryKey: ["page", "concept_abc"] });
    });
    expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(editor);
    expect(getDaemonVersion).toHaveBeenCalledTimes(1);
  });

  it("keeps source text readable when the automatic editor gate cannot reach the daemon", async () => {
    const { getDaemonVersion, updatePage } = await import("../../lib/tauri");
    (getDaemonVersion as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("offline"));
    renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />);

    expect(await screen.findByText(/Page editing requires stable Wenlan daemon/)).toBeVisible();
    expect(screen.getByText(/libSQL is the core database layer/)).toBeVisible();
    expect(screen.queryByRole("textbox", { name: "Page editor" })).toBeNull();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("keeps source text readable when automatic editing needs normalization", async () => {
    const { getPage, updatePage } = await import("../../lib/tauri");
    const source = await getPage("concept_abc");
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      ...source,
      content: "First line\r\nSecond line\nThird line",
    });
    renderWithQuery(<PageDetail {...defaultProps} initialMode="edit" />);

    expect(await screen.findByText(/Line-ending normalization required/)).toBeVisible();
    expect(screen.getByText(/First line/)).toBeVisible();
    expect(screen.queryByRole("textbox", { name: "Page editor" })).toBeNull();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("names and dismisses the destination Page when authored content attaches to it", async () => {
    const onDismissAttachedPageNotice = vi.fn();
    const { user } = renderWithQuery(
      <PageDetail
        {...defaultProps}
        onDismissAttachedPageNotice={onDismissAttachedPageNotice}
        showAttachedPageNotice
      />,
    );

    const notice = await screen.findByRole("status", { name: "Added to “libSQL Architecture”" });
    expect(notice).toHaveTextContent("Added to “libSQL Architecture”");
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(onDismissAttachedPageNotice).toHaveBeenCalledOnce();
  });

  it("reports the loaded Page once so visit history records real opens", async () => {
    const onPageLoaded = vi.fn();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    setExperiment("new-sidebar", true);
    try {
      renderWithQuery(<PageDetail {...defaultProps} onPageLoaded={onPageLoaded} />, client);

      await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
      await waitFor(() => expect(onPageLoaded).toHaveBeenCalledWith({
        id: "concept_abc",
        status: "active",
        title: "libSQL Architecture",
      }));
      expect(onPageLoaded).toHaveBeenCalledTimes(1);
      act(() => { client.setQueryData(["page", "concept_abc"], (page: object) => ({ ...page, version: 4 })); });
      await waitFor(() => expect(onPageLoaded).toHaveBeenCalledTimes(2));
    } finally {
      setExperiment("new-sidebar", false);
    }
  });

  it("renders meta line with distilled time", async () => {
    renderWithQuery(<PageDetail {...defaultProps} />);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByText(/Last organized/)).toBeNull();
    const info = await openPageInfo();
    expect(await screen.findByText(/Last organized/)).toBeTruthy();
    expect(await screen.findByText(/from 2 memories/)).toBeTruthy();

    const dateline = info.querySelector(".note-info-dateline");
    const items = dateline?.querySelectorAll(".page-detail-dateline-item");
    expect(items).toHaveLength(2);
    expect(Array.from(items ?? []).map((item) => item.textContent)).toEqual([
      expect.stringMatching(/^Last organized \S+(?: \S+)?$/),
      "from 2 memories",
    ]);
    expect(dateline?.querySelector(".page-detail-dateline-separator")).toBeNull();

    const css = readFileSync(resolve("app/ui/index.css"), "utf8");
    expect(css).toMatch(
      /\.page-detail-dateline-item\s*\{[^}]*white-space:\s*nowrap;/s,
    );
    expect(css).toMatch(
      /@media \(max-width:\s*599px\)\s*\{[\s\S]*?\.page-detail-dateline-item\s*\+\s*\.page-detail-dateline-item::before\s*\{[^}]*display:\s*none;/,
    );
  });

  it("renders last distilled info", async () => {
    renderWithQuery(<PageDetail {...defaultProps} />);
    await openPageInfo();
    expect(await screen.findByText(/Last organized/)).toBeTruthy();
  });

  it("renders source memory count", async () => {
    renderWithQuery(<PageDetail {...defaultProps} />);
    await openPageInfo();
    expect(await screen.findByText(/from 2 memories/)).toBeTruthy();
  });

  it("removes copy as context and per-page export from the title menu", async () => {
    const { user, container } = renderWithQuery(<PageDetail {...defaultProps} />);
    await screen.findByText("libSQL Architecture");
    expect(container.querySelector(".page-detail-header-actions")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Page actions" }));
    expect(screen.queryByRole("menuitem", { name: "Copy as context" })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "Export to Obsidian" })).toBeNull();
  });

  it("offers one keyboard-safe title menu for all page tools", async () => {
    const { deletePage } = await import("../../lib/tauri");
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    const { user, container } = renderWithQuery(<PageDetail {...defaultProps} />);
    await screen.findByText("libSQL Architecture");

    expect(container.querySelector(".page-detail-primary-action")).toBeNull();
    expect(container.querySelector('button[title="Delete page"]')).toBeNull();

    const trigger = screen.getByRole("button", { name: "Page actions" });
    await user.click(trigger);
    const menu = screen.getByRole("menu", { name: "Page actions" });
    // Five items at most: rename is the title, the summary switch and
    // "Update from sources" live in Info.
    expect(within(menu).queryByRole("menuitem", { name: "Update from sources" })).toBeNull();
    expect(within(menu).queryByRole("menuitem", { name: "Rename page" })).toBeNull();
    expect(within(menu).queryByRole("menuitemcheckbox", { name: "Summary view" })).toBeNull();
    expect(within(menu).getByRole("menuitem", { name: "Share with people…" })).toBeInTheDocument();
    expect(within(menu).queryByRole("menuitem", { name: "Copy as context" })).toBeNull();
    expect(within(menu).getByRole("menuitem", { name: "Delete page" })).toBeInTheDocument();

    expect(within(menu).queryByRole("menuitem", { name: "Mind map" })).toBeNull();
    expect(within(menu).queryByRole("menuitem", { name: i18n.t("pageInspector.info") })).toBeNull();
    expect(within(menu).queryByRole("menuitem", { name: "Edit page" })).toBeNull();
    // The first enabled page action receives focus.
    expect(within(menu).getByRole("menuitem", { name: "Export…" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Page actions" })).toBeNull();
    expect(trigger).toHaveFocus();

    await user.click(trigger);
    fireEvent.mouseDown(document.body);
    expect(screen.queryByRole("menu", { name: "Page actions" })).toBeNull();

    await user.click(trigger);
    await user.click(screen.getByRole("menuitem", { name: "Delete page" }));
    expect(confirmSpy).toHaveBeenCalledWith("Permanently delete this page? This cannot be undone.");
    expect(deletePage).not.toHaveBeenCalled();

    confirmSpy.mockReturnValue(true);
    pinPage({ id: "concept_abc", title: "libSQL Architecture" });
    await user.click(trigger);
    await user.click(screen.getByRole("menuitem", { name: "Delete page" }));
    await waitFor(() => expect(deletePage).toHaveBeenCalledWith("concept_abc"));
    // A page that is gone leaves no row under Pinned.
    await waitFor(() => expect(isPagePinned("concept_abc")).toBe(false));

    const css = readFileSync(resolve("app/ui/index.css"), "utf8");
    expect(css).toMatch(
      /@media \(max-width:\s*599px\)\s*\{[\s\S]*?\.page-detail-icon-actions\s*\{[^}]*display:\s*none;[\s\S]*?\.page-detail-primary-action\s*\{[^}]*display:\s*inline-flex;/,
    );
    confirmSpy.mockRestore();
  });

  it("returns to the Wiki inventory and invalidates Page queries after deletion", async () => {
    const { deletePage } = await import("../../lib/tauri");
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(true);
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />, queryClient);

    try {
      await screen.findByText("libSQL Architecture");
      await user.click(screen.getByRole("button", { name: "Page actions" }));
      await user.click(screen.getByRole("menuitem", { name: "Delete page" }));

      await waitFor(() => expect(deletePage).toHaveBeenCalledWith("concept_abc"));
      await waitFor(() => expect(defaultProps.onBack).toHaveBeenCalledOnce());
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["pages"] });
    } finally {
      confirmSpy.mockRestore();
    }
  });

  it("surfaces deletion failures without navigating away and remains retryable", async () => {
    const { deletePage } = await import("../../lib/tauri");
    (deletePage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("daemon offline"));
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(true);
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    try {
      await screen.findByText("libSQL Architecture");
      await user.click(screen.getByRole("button", { name: "Page actions" }));
      await user.click(screen.getByRole("menuitem", { name: "Delete page" }));

      expect(await screen.findByRole("alert")).toHaveTextContent(
        "Could not delete this page. Try again.",
      );
      expect(defaultProps.onBack).not.toHaveBeenCalled();

      await user.click(screen.getByRole("button", { name: "Page actions" }));
      const retry = screen.getByRole("menuitem", { name: "Delete page" });
      expect(retry).toBeEnabled();
      await user.click(retry);

      await waitFor(() => expect(deletePage).toHaveBeenCalledTimes(2));
      await waitFor(() => expect(defaultProps.onBack).toHaveBeenCalledOnce());
    } finally {
      confirmSpy.mockRestore();
    }
  });

  it("does not navigate away from a newer Page when an older deletion finishes", async () => {
    const { deletePage } = await import("../../lib/tauri");
    const pending = deferred<void>();
    (deletePage as ReturnType<typeof vi.fn>).mockReturnValueOnce(pending.promise);
    await makeNextPageResolvable();
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(true);
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { rerender, user } = renderWithQuery(
      <PageDetail {...defaultProps} />,
      queryClient,
    );

    try {
      await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
      await user.click(screen.getByRole("button", { name: "Page actions" }));
      await user.click(screen.getByRole("menuitem", { name: "Delete page" }));
      await waitFor(() => expect(deletePage).toHaveBeenCalledWith("concept_abc"));

      rerender(
        <QueryClientProvider client={queryClient}>
          <PageDetail {...defaultProps} pageId="concept_next" />
        </QueryClientProvider>,
      );
      await screen.findByRole("heading", { level: 1, name: "Next Page" });

      await act(async () => pending.resolve());
      expect(defaultProps.onBack).not.toHaveBeenCalled();
      expect(screen.getByRole("heading", { level: 1, name: "Next Page" })).toBeVisible();
    } finally {
      confirmSpy.mockRestore();
    }
  });

  it("does not show an older Page save failure on a newer Page", async () => {
    const { updatePage } = await import("../../lib/tauri");
    const pending = deferred<void>();
    (updatePage as ReturnType<typeof vi.fn>).mockReturnValueOnce(pending.promise);
    await makeNextPageResolvable();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { rerender, user } = renderWithQuery(
      <PageDetail {...defaultProps} />,
      queryClient,
    );

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    await user.click(screen.getByTestId("page-document-reading"));
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    await waitFor(() => expect(editor).toHaveFocus());
    act(() => replaceDocument(editorViewFromTextbox(editor), "Revised Page body"));
    act(() => pressKey(editor, "s", { ctrlKey: true }));
    await waitFor(() =>
      expect(updatePage).toHaveBeenCalledWith(
        expect.objectContaining({
          id: "concept_abc",
          content: "Revised Page body",
          expectedVersion: 3,
          callerId: "wenlan-app",
          operationId: expect.any(String),
        }),
      ),
    );

    rerender(
      <QueryClientProvider client={queryClient}>
        <PageDetail {...defaultProps} pageId="concept_next" />
      </QueryClientProvider>,
    );
    await screen.findByRole("heading", { level: 1, name: "Next Page" });

    await act(async () => {
      pending.reject(new Error("late write failure"));
      await pending.promise.catch(() => undefined);
    });
    expect(screen.queryByText("Could not save this page. Try again.")).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("does not open an older Page editor when its readiness check finishes after navigating away and back", async () => {
    const { daemonMeetsFloor, getDaemonVersion, updatePage } =
      await import("../../lib/tauri");
    const pendingVersion = deferred<string>();
    (getDaemonVersion as ReturnType<typeof vi.fn>).mockReturnValueOnce(
      pendingVersion.promise,
    );
    await makeNextPageResolvable();
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const { rerender, user } = renderWithQuery(
      <PageDetail {...defaultProps} />,
      queryClient,
    );

    await screen.findByRole("heading", {
      level: 1,
      name: "libSQL Architecture",
    });
    await user.click(screen.getByTestId("page-document-reading"));

    rerender(
      <QueryClientProvider client={queryClient}>
        <PageDetail {...defaultProps} pageId="concept_next" />
      </QueryClientProvider>,
    );
    await screen.findByRole("heading", { level: 1, name: "Next Page" });

    rerender(
      <QueryClientProvider client={queryClient}>
        <PageDetail {...defaultProps} />
      </QueryClientProvider>,
    );
    await screen.findByRole("heading", {
      level: 1,
      name: "libSQL Architecture",
    });

    await act(async () => {
      pendingVersion.resolve("0.14.1");
      await pendingVersion.promise;
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(daemonMeetsFloor).not.toHaveBeenCalled();
    expect(
      screen.queryByRole("textbox", { name: "Page editor" }),
    ).toBeNull();
    await user.click(screen.getByRole("button", { name: "Page actions" }));
    expect(screen.getByTestId("page-document-reading")).toBeVisible();
    expect(
      screen.getByRole("heading", {
        level: 1,
        name: "libSQL Architecture",
      }),
    ).toBeVisible();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("shows the editor at once, and Escape stays inside the page, while the daemon is still being checked", async () => {
    const { daemonMeetsFloor, getDaemonVersion } =
      await import("../../lib/tauri");
    const pendingVersion = deferred<string>();
    (getDaemonVersion as ReturnType<typeof vi.fn>).mockReturnValueOnce(
      pendingVersion.promise,
    );
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByRole("heading", {
      level: 1,
      name: "libSQL Architecture",
    });
    await user.click(screen.getByTestId("page-document-reading"));
    expect(await screen.findByRole("textbox", { name: "Page editor" })).toBeVisible();
    expect(screen.queryByText(/^Checking/)).toBeNull();

    // Escape never leaves the page and never cancels writing.
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(defaultProps.onBack).not.toHaveBeenCalled();

    await act(async () => {
      pendingVersion.resolve("0.14.1");
      await pendingVersion.promise;
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(daemonMeetsFloor).toHaveBeenCalled();
    expect(
      await screen.findByRole("textbox", { name: "Page editor" }),
    ).toBeInTheDocument();
  });

  it("serializes repeated save shortcuts so an older body cannot finish last", async () => {
    const { updatePage } = await import("../../lib/tauri");
    const pending = deferred<{ outcome: "saved" }>();
    (updatePage as ReturnType<typeof vi.fn>).mockReturnValueOnce(pending.promise);
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    await user.click(screen.getByTestId("page-document-reading"));
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    await waitFor(() => expect(editor).toHaveFocus());
    act(() => replaceDocument(editorViewFromTextbox(editor), "One serialized Page body"));

    try {
      act(() => {
        pressKey(editor, "s", { ctrlKey: true });
        pressKey(editor, "s", { ctrlKey: true });
      });

      await waitFor(() =>
        expect(updatePage).toHaveBeenCalledWith(
          expect.objectContaining({
            id: "concept_abc",
            content: "One serialized Page body",
            expectedVersion: 3,
            callerId: "wenlan-app",
            operationId: expect.any(String),
          }),
        ),
      );
      expect(updatePage).toHaveBeenCalledTimes(1);
      expect(editor).toHaveAttribute("contenteditable", "true");
    } finally {
      await act(async () => pending.resolve({ outcome: "saved" }));
    }
  });

  it("does not show an older re-distill result on a newer Page", async () => {
    const { redistillPage } = await import("../../lib/tauri");
    const pending = deferred<{ status: "ok"; updated: true }>();
    (redistillPage as ReturnType<typeof vi.fn>).mockReturnValueOnce(pending.promise);
    await makeNextPageResolvable();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { rerender, user } = renderWithQuery(
      <PageDetail {...defaultProps} />,
      queryClient,
    );

    await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" });
    await clickUpdateFromSources(user);
    await waitFor(() => expect(redistillPage).toHaveBeenCalledWith("concept_abc"));

    // While the re-distill promise is still unresolved the button is busy.
    expect(screen.getByRole("button", { name: "Updating from sources" })).toBeDisabled();

    rerender(
      <QueryClientProvider client={queryClient}>
        <PageDetail {...defaultProps} pageId="concept_next" />
      </QueryClientProvider>,
    );
    await screen.findByRole("heading", { level: 1, name: "Next Page" });

    await act(async () => pending.resolve({ status: "ok", updated: true }));
    expect(screen.queryByText("Page updated from its sources.")).toBeNull();
  });

  it("distinguishes a Page load failure from not found and retries in place", async () => {
    const { getPage } = await import("../../lib/tauri");
    (getPage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("daemon offline"));
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Could not load this page.",
    );
    expect(screen.queryByText("Page not found")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" })).toBeVisible();
  });

  it("keeps cached Page content visible when a background refetch fails", async () => {
    const { getPage } = await import("../../lib/tauri");
    const getPageMock = getPage as ReturnType<typeof vi.fn>;
    const cachedPage = await getPage("concept_abc");
    getPageMock.mockClear();
    getPageMock.mockRejectedValueOnce(new Error("background refresh failed"));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(["page", "concept_abc"], cachedPage);

    renderWithQuery(<PageDetail {...defaultProps} />, queryClient);

    expect(
      await screen.findByRole("heading", { level: 1, name: "libSQL Architecture" }),
    ).toBeVisible();
    await waitFor(() =>
      expect(
        queryClient.getQueryState(["page", "concept_abc"])?.error,
      ).toEqual(expect.any(Error)),
    );
    expect(
      screen.getByRole("heading", { level: 1, name: "libSQL Architecture" }),
    ).toBeVisible();
    expect(screen.queryByText("Could not load this page.")).toBeNull();
  });

  it("keeps the editor open and retryable when saving fails", async () => {
    const { getPage, updatePage } = await import("../../lib/tauri");
    const original = await getPage("concept_abc");
    (updatePage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("write failed"));
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByText("libSQL Architecture");
    await user.click(screen.getByTestId("page-document-reading"));
    const editor = await screen.findByRole("textbox", { name: "Page editor" });
    await waitFor(() => expect(editor).toHaveFocus());
    act(() => replaceDocument(editorViewFromTextbox(editor), "Revised Page body"));
    act(() => pressKey(editor, "s", { ctrlKey: true }));

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Not saved yet: Wenlan is not answering. Your text stays here and saves by itself once Wenlan is back.",
    );
    expect(editor).toBeVisible();

    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ ...original, content: "Revised Page body", version: 4 });
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(updatePage).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Saved"));
    expect(screen.getByRole("textbox", { name: "Page editor" })).toBe(editor);
  });

  it("keeps Page action menu keyboard events out of Main history and manages item focus", async () => {
    const windowEscapeObserver = vi.fn();
    window.addEventListener("keydown", windowEscapeObserver);

    try {
      const { user } = renderWithQuery(<PageDetail {...defaultProps} />);
      await screen.findByText("libSQL Architecture");

      const trigger = screen.getByRole("button", { name: "Page actions" });
      await user.click(trigger);
      const menu = screen.getByRole("menu", { name: "Page actions" });
      const items = within(menu).getAllByRole("menuitem").filter((item) => !item.hasAttribute("disabled"));

      expect(items[0]).toHaveFocus();
      await user.keyboard("{ArrowDown}");
      expect(items[1]).toHaveFocus();
      await user.keyboard("{End}");
      expect(items[items.length - 1]).toHaveFocus();
      await user.keyboard("{ArrowDown}");
      expect(items[0]).toHaveFocus();
      await user.keyboard("{ArrowUp}");
      expect(items[items.length - 1]).toHaveFocus();
      await user.keyboard("{Home}");
      expect(items[0]).toHaveFocus();

      await user.keyboard("{Escape}");
      expect(screen.queryByRole("menu", { name: "Page actions" })).toBeNull();
      expect(trigger).toHaveFocus();
      expect(windowEscapeObserver).not.toHaveBeenCalled();
    } finally {
      window.removeEventListener("keydown", windowEscapeObserver);
    }
  });

  it("opens Page actions from its trigger with ArrowDown or ArrowUp at the matching boundary", async () => {
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);
    await screen.findByText("libSQL Architecture");

    const trigger = screen.getByRole("button", { name: "Page actions" });
    trigger.focus();
    await user.keyboard("{ArrowDown}");
    let menu = screen.getByRole("menu", { name: "Page actions" });
    let items = within(menu).getAllByRole("menuitem").filter((item) => !item.hasAttribute("disabled"));
    expect(items[0]).toHaveFocus();

    await user.keyboard("{Escape}");
    await user.keyboard("{ArrowUp}");
    menu = screen.getByRole("menu", { name: "Page actions" });
    items = within(menu).getAllByRole("menuitem").filter((item) => !item.hasAttribute("disabled"));
    expect(items[items.length - 1]).toHaveFocus();
  });

  it("focuses the first rendered Page action instead of a CSS-hidden mobile item", async () => {
    const rectsSpy = vi
      .spyOn(HTMLElement.prototype, "getClientRects")
      .mockImplementation(function (this: HTMLElement) {
        return (
          this.classList.contains("page-detail-mobile-menu-item")
            ? []
            : [{}]
        ) as unknown as DOMRectList;
      });

    try {
      const { user } = renderWithQuery(<PageDetail {...defaultProps} />);
      await screen.findByText("libSQL Architecture");

      await user.click(screen.getByRole("button", { name: "Page actions" }));
      expect(screen.getByRole("menuitem", { name: "Export…" })).toHaveFocus();
    } finally {
      rectsSpy.mockRestore();
    }
  });

  it.each([
    ["en", "Last organized 5m ago", "from 2 memories", "needs review"],
    ["zh-Hans", "上次整理：5 分钟前", "来自 2 条记忆", "需要审核"],
    ["zh-Hant", "上次整理：5 分鐘前", "來自 2 則記憶", "需要審核"],
  ] as const)(
    "localizes the full Page dateline in %s",
    async (locale, distilled, sources, stale) => {
      const { getPage } = await import("../../lib/tauri");
      (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
        id: "concept_abc",
        title: "Localized Page",
        summary: null,
        content: "Localized page content.",
        entity_id: null,
        domain: null,
        source_memory_ids: ["mem_1", "mem_2"],
        version: 1,
        status: "active",
        created_at: "2026-07-17T11:00:00+00:00",
        last_compiled: "2026-07-17T11:55:00+00:00",
        last_modified: "2026-07-17T11:55:00+00:00",
        stale_reason: "source_conflict",
      });
      const nowSpy = vi.spyOn(Date, "now").mockReturnValue(
        new Date("2026-07-17T12:00:00+00:00").getTime(),
      );
      await i18n.changeLanguage(locale);

      try {
        renderWithQuery(<PageDetail {...defaultProps} />);

        await openPageInfo();
        expect(await screen.findByText(distilled)).toBeInTheDocument();
        expect(screen.getByText(sources)).toBeInTheDocument();
        expect(screen.getByText(stale)).toBeInTheDocument();
        if (locale !== "en") {
          expect(screen.queryByText("Last organized 5m ago")).toBeNull();
          expect(screen.queryByText("from 2 memories")).toBeNull();
          expect(screen.queryByText("needs review")).toBeNull();
        }
      } finally {
        nowSpy.mockRestore();
      }
    },
  );

  it.each([
    ["source", false, "Last updated 5m ago"],
    ["imported", false, "Last updated 5m ago"],
    ["authored", false, "Last updated 5m ago"],
    ["distilled", true, "Last updated 5m ago"],
  ] as const)(
    "shows a neutral updated dateline from last_modified for %s pages (user_edited=%s)",
    async (creationKind, userEdited, dateline) => {
      const { getPage } = await import("../../lib/tauri");
      (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
        id: "concept_abc",
        title: "Source Page",
        summary: null,
        content: "Imported raw Markdown source.",
        entity_id: null,
        domain: null,
        source_memory_ids: [],
        version: 1,
        status: "active",
        creation_kind: creationKind,
        user_edited: userEdited,
        created_at: "2026-07-17T11:00:00+00:00",
        // last_compiled is deliberately older: these pages must read
        // last_modified so the dateline never claims a distillation.
        last_compiled: "2026-07-17T10:00:00+00:00",
        last_modified: "2026-07-17T11:55:00+00:00",
      });
      const nowSpy = vi.spyOn(Date, "now").mockReturnValue(
        new Date("2026-07-17T12:00:00+00:00").getTime(),
      );

      try {
        renderWithQuery(<PageDetail {...defaultProps} />);

        await openPageInfo();
        expect(await screen.findByText(dateline)).toBeInTheDocument();
        expect(screen.queryByText(/Last organized/)).toBeNull();
      } finally {
        nowSpy.mockRestore();
      }
    },
  );

  it.each([
    ["en", "Last updated 5m ago"],
    ["zh-Hans", "上次更新：5 分钟前"],
    ["zh-Hant", "上次更新：5 分鐘前"],
  ] as const)(
    "localizes the source-page updated dateline in %s",
    async (locale, dateline) => {
      const { getPage } = await import("../../lib/tauri");
      (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
        id: "concept_abc",
        title: "Source Page",
        summary: null,
        content: "Imported raw Markdown source.",
        entity_id: null,
        domain: null,
        source_memory_ids: [],
        version: 1,
        status: "active",
        creation_kind: "source",
        created_at: "2026-07-17T11:00:00+00:00",
        last_compiled: "2026-07-17T10:00:00+00:00",
        last_modified: "2026-07-17T11:55:00+00:00",
      });
      const nowSpy = vi.spyOn(Date, "now").mockReturnValue(
        new Date("2026-07-17T12:00:00+00:00").getTime(),
      );
      await i18n.changeLanguage(locale);

      try {
        renderWithQuery(<PageDetail {...defaultProps} />);

        await openPageInfo();
        expect(await screen.findByText(dateline)).toBeInTheDocument();
      } finally {
        nowSpy.mockRestore();
      }
    },
  );

  it.each([
    ["hides a heading that repeats the title", "Compost", false],
    ["keeps any other first heading", "Soil structure", true],
  ] as const)("a page made from a file %s", async (_name, heading, shown) => {
    const { getPage } = await import("../../lib/tauri");
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      id: "concept_abc", title: "Compost (section_h1)", summary: null,
      content: `# ${heading}\n\nTurn it weekly. Keep it damp.`,
      entity_id: null, domain: null, source_memory_ids: [], version: 1, status: "active",
      creation_kind: "source", created_at: "2026-07-17T11:00:00+00:00",
      last_compiled: "2026-07-17T10:00:00+00:00", last_modified: "2026-07-17T11:55:00+00:00",
    });
    renderWithQuery(<PageDetail {...defaultProps} />);
    const text = await screen.findByText(/Turn it weekly/);
    const own = screen.queryByRole("heading", { name: heading });
    expect(own !== null).toBe(shown);
    // The person's heading stays above the text it heads.
    if (own) expect(own.compareDocumentPosition(text) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("keeps Last organized for organized pages", async () => {
    const { getPage } = await import("../../lib/tauri");
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      id: "concept_abc",
      title: "Distilled Page",
      summary: null,
      content: "Distilled page content.",
      entity_id: null,
      domain: null,
      source_memory_ids: [],
      version: 1,
      status: "active",
      creation_kind: "distilled",
      created_at: "2026-07-17T11:00:00+00:00",
      last_compiled: "2026-07-17T11:55:00+00:00",
      last_modified: "2026-07-17T11:59:00+00:00",
    });
    const nowSpy = vi.spyOn(Date, "now").mockReturnValue(
      new Date("2026-07-17T12:00:00+00:00").getTime(),
    );

    try {
      renderWithQuery(<PageDetail {...defaultProps} />);

      await openPageInfo();
      expect(await screen.findByText("Last organized 5m ago")).toBeInTheDocument();
      expect(screen.queryByText(/Last updated/)).toBeNull();
    } finally {
      nowSpy.mockRestore();
    }
  });

  it("re-distills the current page and keeps skipped daemon hints visible", async () => {
    const { redistillPage } = await import("../../lib/tauri");
    const hint = "page re-distill needs an LLM in the daemon";
    (redistillPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      status: "skipped",
      updated: false,
      hint,
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />, queryClient);

    await screen.findByText("libSQL Architecture");
    await clickUpdateFromSources(user);

    expect(redistillPage).toHaveBeenCalledWith("concept_abc");
    expect(await screen.findByText(hint)).toBeTruthy();
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["page", "concept_abc"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["page-revisions", "concept_abc"] });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["page-sources", "concept_abc"] });
    expect(defaultProps.onBack).not.toHaveBeenCalled();
  });

  it("surfaces the daemon's discard reason when a re-distill was blocked, not 'already up to date'", async () => {
    const { redistillPage } = await import("../../lib/tauri");
    (redistillPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      status: "ok",
      updated: false,
      reason: "citation verification failed (8 verified, 13 unverified, 0 stripped)",
    });
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByText("libSQL Architecture");
    await clickUpdateFromSources(user);

    expect(
      await screen.findByText(
        "Page not updated: citation verification failed (8 verified, 13 unverified, 0 stripped)",
      ),
    ).toBeTruthy();
    expect(screen.queryByText("Page already up to date.")).toBeNull();
  });

  it("shows 'update blocked' instead of 'updating...' when the citation gate discarded the refresh", async () => {
    const { getPage } = await import("../../lib/tauri");
    const basePage = await getPage("concept_abc");
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      ...basePage,
      stale_reason: "source_updated",
      refresh_blocked_reason:
        "citation verification failed (8 verified, 13 unverified, 0 stripped)",
    });
    renderWithQuery(<PageDetail {...defaultProps} />);

    await openPageInfo();
    expect(
      await screen.findByText("update blocked: citations couldn't be verified"),
    ).toBeTruthy();
    expect(screen.queryByText("updating...")).toBeNull();
  });

  it("shows selection loss in Info without calling it a citation failure", async () => {
    const { getPage } = await import("../../lib/tauri");
    const basePage = await getPage("concept_abc");
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ ...basePage, stale_reason: "source_updated", refresh_blocked_reason: "zotero_selection_changed", selection_impacts: [{ reason: "selection_removed", titles: ["RAGChecker"], unavailable: false }] });
    renderWithQuery(<PageDetail {...defaultProps} />);
    await openPageInfo();
    expect(await screen.findByText("RAGChecker")).toBeInTheDocument();
    expect(screen.queryByText("update blocked: citations couldn't be verified")).not.toBeInTheDocument();
  });

  it("UX-HAND-12: updates a page the person edited without asking, and says when only an AI tool can", async () => {
    const { getPage, redistillPage } = await import("../../lib/tauri");
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      id: "concept_abc",
      title: "Edited Page",
      summary: null,
      content: "Edited page prose.",
      entity_id: null,
      domain: null,
      source_memory_ids: [],
      version: 4,
      status: "active",
      created_at: "2026-04-01T00:00:00+00:00",
      last_compiled: "2026-04-07T12:00:00+00:00",
      last_modified: "2026-04-08T12:00:00+00:00",
      user_edited: true,
    });
    (redistillPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      status: "ok",
      updated: false,
      reason: "waits_for_ai_tool",
    });
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByText("Edited Page");
    await clickUpdateFromSources(user);

    // It only adds and corrects, so there is nothing to be asked about.
    expect(confirmSpy).not.toHaveBeenCalled();
    expect(redistillPage).toHaveBeenCalled();
    expect(await screen.findByText(i18n.t("noteReview.waitsForAiTool"))).toBeTruthy();
    confirmSpy.mockRestore();
  });

  it.each(["source_removed", "some sentences are not checked yet"])(
    "UX-ASK-10: names no AI tool when an update changed nothing because of %s", async (reason) => {
      const { redistillPage } = await import("../../lib/tauri");
      (redistillPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ status: "ok", updated: false, reason });
      const { user } = renderWithQuery(<PageDetail {...defaultProps} />);
      await screen.findByText("libSQL Architecture");
      await clickUpdateFromSources(user);
      expect(await screen.findByText("The page was not changed. It may still be out of date.")).toBeTruthy();
    },
  );

  it("says a suggestion waits when an update only disagrees with the person's own sentence", async () => {
    const { redistillPage } = await import("../../lib/tauri");
    (redistillPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ status: "ok", updated: false, suggested: 1 });
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

    await screen.findByText("libSQL Architecture");
    await clickUpdateFromSources(user);
    expect(await screen.findByText("1 suggestion waiting")).toBeTruthy();
  });

  it("clears re-distill notices when navigating between pages", async () => {
    const { getPage, redistillPage } = await import("../../lib/tauri");
    const hint = "page re-distill needs an LLM in the daemon";
    (redistillPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      status: "skipped",
      updated: false,
      hint,
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const { user, rerender } = renderWithQuery(<PageDetail {...defaultProps} />, queryClient);

    await screen.findByText("libSQL Architecture");
    await clickUpdateFromSources(user);
    expect(await screen.findByText(hint)).toBeTruthy();

    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      id: "concept_next",
      title: "Next Page",
      summary: null,
      content: "Next page content.",
      entity_id: null,
      domain: null,
      source_memory_ids: [],
      version: 1,
      status: "active",
      created_at: "2026-04-09T00:00:00+00:00",
      last_compiled: "2026-04-09T12:00:00+00:00",
      last_modified: "2026-04-09T12:00:00+00:00",
    });
    rerender(
      <QueryClientProvider client={queryClient}>
        <PageDetail {...defaultProps} pageId="concept_next" />
      </QueryClientProvider>,
    );

    await waitFor(() => expect(screen.queryByText(hint)).toBeNull());
  });

  it("gives the icon-only back button a localized accessible name", async () => {
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);
    await screen.findByText("libSQL Architecture");
    const backButton = screen.getByRole("button", { name: "Back" });
    expect(backButton.querySelector("svg")).toBeTruthy();

    await user.click(backButton);
    expect(defaultProps.onBack).toHaveBeenCalledOnce();
  });

  it("renders source memories section with count", async () => {
    renderWithQuery(<PageDetail {...defaultProps} />);
    await screen.findByText("libSQL Architecture");
    await openPageInfo();
    const info = screen.getByRole("dialog", { name: i18n.t("pageInspector.label") });
    expect(within(info).getByText(/from 2 memories/)).toBeInTheDocument();
    expect(within(info).getAllByTestId("page-info-source-row")).toHaveLength(2);
  });

  it("uses the page-detail grammar class (matches MemoryDetail's dossier pattern)", async () => {
    const { container } = renderWithQuery(<PageDetail {...defaultProps} />);
    await screen.findByText("libSQL Architecture");
    const topDiv = container.firstElementChild as HTMLElement;
    expect(topDiv.className).toContain("page-detail");
    expect(topDiv.className).not.toContain("h-screen");
  });

  it("shows Page Links from daemon page links without listPages inference", async () => {
    const { getPageLinks, listPages: mockList } = await import("../../lib/tauri");
    (getPageLinks as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      outbound: [{ label: "Entity Graph", target_page_id: "concept_eg" }],
      inbound: [],
    });
    renderWithQuery(<PageDetail {...defaultProps} />);
    await openPageInfo();
    expect(await screen.findByLabelText(i18n.t("knowledgeContext.linkedPages"))).toBeTruthy();
    const entityEls = await screen.findAllByText("Entity Graph");
    const cardSpan = entityEls.find((el) => el.tagName === "SPAN");
    expect(cardSpan).toBeTruthy();
    expect(mockList).not.toHaveBeenCalled();
  });

  it("hides Page Links when the daemon returns no links", async () => {
    const { listPages: mockList } = await import("../../lib/tauri");
    renderWithQuery(<PageDetail {...defaultProps} />);
    await screen.findByText("libSQL Architecture");
    await openPageInfo();
    expect(screen.queryByLabelText(i18n.t("knowledgeContext.linkedPages"))).toBeNull();
    expect(screen.getByRole("dialog", { name: i18n.t("pageInspector.label") })).toBeInTheDocument();
    expect(mockList).not.toHaveBeenCalled();
  });

  it("hides Page Links section when no daemon links in content", async () => {
    const { getPage } = await import("../../lib/tauri");
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      id: "concept_abc",
      title: "Simple Page",
      summary: "No links here",
      content: "A simple page with no wikilinks.\n\n## Open Questions\n- None",
      entity_id: null,
      domain: null,
      source_memory_ids: [],
      version: 1,
      status: "active",
      created_at: "2026-04-01T00:00:00+00:00",
      last_compiled: "2026-04-07T12:00:00+00:00",
      last_modified: "2026-04-07T12:00:00+00:00",
    });
    renderWithQuery(<PageDetail {...defaultProps} />);
    await screen.findByText("Simple Page");
    await openPageInfo();
    expect(screen.queryByLabelText(i18n.t("knowledgeContext.linkedPages"))).toBeNull();
    expect(screen.getByRole("dialog", { name: i18n.t("pageInspector.label") })).toBeInTheDocument();
  });

  it("renders one evidence card per source memory after fetch", async () => {
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);
    await screen.findByText("libSQL Architecture");
    await openPageInfo(user);
    expect(screen.getAllByTestId("page-info-source-row")).toHaveLength(2);
  });

  it("clicking an evidence card calls onMemoryClick with the right source_id", async () => {
    const { user } = renderWithQuery(<PageDetail {...defaultProps} />);
    await screen.findByText("libSQL Architecture");
    await openPageInfo(user);
    const row = screen
      .getByText("libSQL stores vectors")
      .closest('[data-testid="page-info-source-row"]')!;
    await user.click(within(row as HTMLElement).getByRole("button"));
    expect(defaultProps.onMemoryClick).toHaveBeenCalledWith("mem_1");
  });

  it("uses getPageSources (join table) not listMemoriesByIds", async () => {
    const { getPageSources } = await import("../../lib/tauri");
    renderWithQuery(<PageDetail {...defaultProps} />);
    await openPageInfo();
    await screen.findByText("libSQL stores vectors");
    expect(getPageSources).toHaveBeenCalledTimes(1);
    expect(getPageSources).toHaveBeenCalledWith("concept_abc");
  });

  describe("marking a page reviewed", () => {
    async function openPageActions(user: ReturnType<typeof userEvent.setup>) {
      await screen.findByText("libSQL Architecture");
      await openPageInfo(user);
      return screen.getByRole("button", { name: "Mark page reviewed" });
    }

    it("stays disabled while the daemon cannot record reviews", async () => {
      // The gate fails closed: `pageReviewSupported` resolves false in the
      // module mock, which is what a pre-cutover or unreachable daemon looks
      // like. Marking a page reviewed there records something no surface can
      // show, so the action explains itself rather than pretending to work.
      const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

      const action = await openPageActions(user);

      expect(action).toBeDisabled();
      expect(action).toHaveAttribute(
        "title",
        "This version of Wenlan cannot record page reviews yet.",
      );
    });

    it("blames the platform, not the daemon, when this build cannot mint", async () => {
      // Upgrading the daemon cannot fix a platform that has no owner-only
      // secret protection, so the daemon copy would send the reader after the
      // wrong thing entirely.
      const { pageReviewSupported } = await import("../../lib/tauri");
      (pageReviewSupported as ReturnType<typeof vi.fn>).mockResolvedValue(
        "platform_unsupported",
      );
      const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

      const action = await openPageActions(user);

      expect(action).toBeDisabled();
      await waitFor(() =>
        expect(action).toHaveAttribute(
          "title",
          "Marking pages reviewed is not available on this platform yet.",
        ),
      );
    });

    it("keeps the stale warning up when the reload itself fails", async () => {
      // The bad state this prevents: warning gone, same stale text on screen,
      // and a Review action that looks ready to approve content the daemon has
      // already refused once.
      const { pageReviewSupported, reviewPage, getPage } = await import("../../lib/tauri");
      (pageReviewSupported as ReturnType<typeof vi.fn>).mockResolvedValue("ready");
      (reviewPage as ReturnType<typeof vi.fn>).mockResolvedValue({ kind: "stale" });
      const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

      const action = await openPageActions(user);
      await waitFor(() => expect(action).toBeEnabled());
      await user.click(action);
      await screen.findByText(/This page changed after you opened it/);

      // Once, not permanently: `clearAllMocks` between tests resets calls but
      // keeps implementations, so a lasting rejection here would fail every
      // test that runs after this one.
      (getPage as ReturnType<typeof vi.fn>).mockRejectedValueOnce(
        new Error("daemon unreachable"),
      );
      await user.click(screen.getByRole("button", { name: "Reload" }));

      await screen.findByText(/Could not reload this page/);
      // Still offered, because trying again is the whole point.
      expect(screen.getByRole("button", { name: "Reload" })).toBeInTheDocument();
    });

    it("sends the content on screen, not just the page id", async () => {
      // The mark is bound to the exact text the reader had in front of them.
      // Passing anything else either fails as stale or, worse, attributes
      // their approval to content they never saw.
      const { pageReviewSupported, reviewPage, getPage } = await import("../../lib/tauri");
      (pageReviewSupported as ReturnType<typeof vi.fn>).mockResolvedValue("ready");
      (reviewPage as ReturnType<typeof vi.fn>).mockResolvedValue({
        kind: "applied",
        reviewed_page_version: 4,
      });
      const rendered = await getPage("concept_abc");
      const content = rendered?.content;
      const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

      const action = await openPageActions(user);
      await waitFor(() => expect(action).toBeEnabled());
      await user.click(action);

      await screen.findByText("Marked as reviewed.");
      expect(reviewPage).toHaveBeenCalledWith("concept_abc", content);
    });

    it("offers a reload when the page moved on under the reader", async () => {
      const { pageReviewSupported, reviewPage, getPage } = await import("../../lib/tauri");
      (pageReviewSupported as ReturnType<typeof vi.fn>).mockResolvedValue("ready");
      (reviewPage as ReturnType<typeof vi.fn>).mockResolvedValue({ kind: "stale" });
      const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

      const action = await openPageActions(user);
      await waitFor(() => expect(action).toBeEnabled());
      await user.click(action);

      await screen.findByText(/This page changed after you opened it/);
      const fetchesBefore = (getPage as ReturnType<typeof vi.fn>).mock.calls.length;
      await user.click(screen.getByRole("button", { name: "Reload" }));

      // The reload has to actually re-read the page; a notice that only
      // dismisses itself would leave the reader looking at the same stale text
      // and clicking review again forever.
      await waitFor(() =>
        expect((getPage as ReturnType<typeof vi.fn>).mock.calls.length).toBeGreaterThan(
          fetchesBefore,
        ),
      );
      expect(screen.queryByText(/This page changed after you opened it/)).toBeNull();
    });

    it("reads an already-recorded review as done rather than as a failure", async () => {
      const { pageReviewSupported, reviewPage } = await import("../../lib/tauri");
      (pageReviewSupported as ReturnType<typeof vi.fn>).mockResolvedValue("ready");
      (reviewPage as ReturnType<typeof vi.fn>).mockResolvedValue({ kind: "replayed" });
      const { user } = renderWithQuery(<PageDetail {...defaultProps} />);

      const action = await openPageActions(user);
      await waitFor(() => expect(action).toBeEnabled());
      await user.click(action);

      await screen.findByText("This page was already marked as reviewed.");
      expect(screen.queryByRole("button", { name: "Reload" })).toBeNull();
    });
  });
});

describe("new sidebar page change line", () => {
  const props = { pageId: "concept_abc", onBack: vi.fn(), onMemoryClick: vi.fn(), onPageClick: vi.fn() };
  const editedAt = Math.floor(Date.now() / 1000) - 60;
  const revisions = {
    page_id: "concept_abc", current_version: 3, user_edited: false, entries: [],
    history: [{ kind: "ai_edit" as const, at: editedAt, version: 3, edited_by: "agent_refresh", agent: "Codex", changed_sentences: 1 }],
  };
  // The one key the sidebar reads the same history under.
  const REVISIONS_KEY = ["page-revisions", "concept_abc"];
  const opened = () => markPageShown("private", "concept_abc", 2);
  const scope = (team: TeamGroup | null, state?: "loading" | "failed" | "ready"): ScopeState => ({
    teams: [], team, setScope: () => {}, teamSpaces: new Set(), inScope: () => true, teamWritable: [],
    ...(state === undefined ? {} : { teamData: { ready: state === "ready", error: state === "failed", retry: () => {}, shares: undefined } }),
  });
  const setup = (data: Awaited<ReturnType<typeof import("../../lib/tauri").getPageRevisions>> = revisions) => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(REVISIONS_KEY, data);
    return renderWithQuery(<PageDetail {...props} />, client);
  };
  beforeEach(async () => {
    localStorage.clear();
    setExperiment("new-sidebar", true);
    await i18n.changeLanguage("en");
  });
  afterEach(() => {
    localStorage.clear();
    setExperiment("new-sidebar", false);
  });

  it("states who changed the page last, on a first visit too, and opens the change", async () => {
    const { user } = setup();
    expect(await screen.findByText(/Changed .*by ChatGPT \/ Codex/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "See what changed" }));
    expect(await screen.findByRole("dialog", { name: /Codex/ })).toBeVisible();
  });

  it("leaves the same-time edit notice naming the member as before", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(REVISIONS_KEY, { ...revisions, entries: [{ version: 3, at: editedAt, edited_by: "shared_person:ben", concurrent_with: 2 }] });
    client.setQueryData(["shares"], [{ kind: "page", target: "concept_abc", folder: "", member_id: "me", member_name: "Dee", members: [{ id: "me", name: "Dee" }, { id: "ben", name: "Ben" }] }]);
    renderWithQuery(<PageDetail {...props} />, client);
    expect(await screen.findByText(/You and Ben edited this page at the same time/)).toBeVisible();
  });

  it("ux_sign_9 says once that another of the person's computers won, and opens what was here", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(REVISIONS_KEY, { ...revisions, entries: [
      // The other computer moved the page too, which is an entry of its own.
      { version: 3, at: editedAt, edited_by: "space_move", concurrent_with: 1 },
      { version: 2, at: editedAt, edited_by: "own_device" },
      { version: 1, at: editedAt, edited_by: "agent_refresh" },
    ] });
    renderWithQuery(<PageDetail {...props} />, client);
    const line = /Edited on two of your computers at once/;
    expect(await screen.findByText(line)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "See this computer's" }));
    expect(await screen.findByRole("dialog")).toBeVisible();
    expect(screen.queryByText(line)).not.toBeInTheDocument();
  });

  it.each(["shared_person:gone", "shared_ai:ben", "shared_unknown:ben", "archive", "manual_edit"])("never calls an edit by %s one of the person's own computers", async (edited_by) => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(REVISIONS_KEY, { ...revisions, entries: [
      { version: 3, at: editedAt, edited_by, concurrent_with: 2 },
      { version: 2, at: editedAt, edited_by: "own_device" },
    ] });
    renderWithQuery(<PageDetail {...props} />, client);
    expect(await screen.findByText(/Changed /)).toBeVisible();
    expect(screen.queryByText(/Edited on two of your computers/)).not.toBeInTheDocument();
  });

  it("keeps stating it after the page is recorded as opened and the view rerenders", async () => {
    opened();
    const { rerender } = setup();
    expect(await screen.findByText(/Changed .*by ChatGPT \/ Codex/)).toBeVisible();
    expect(pageLastShown("private", "concept_abc")).toBe(3);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(REVISIONS_KEY, revisions);
    rerender(<QueryClientProvider client={client}><PageDetail {...props} /></QueryClientProvider>);
    expect(screen.getByText(/Changed .*by ChatGPT \/ Codex/)).toBeVisible();
  });

  it("reads the mark again after another page that failed to load", async () => {
    opened();
    const { getPage } = await import("../../lib/tauri");
    const base = await vi.mocked(getPage)("concept_abc");
    vi.mocked(getPage).mockImplementation(async (id) => {
      if (id === "concept_gone") throw new Error("offline");
      return base;
    });
    try {
      const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      client.setQueryData(REVISIONS_KEY, revisions);
      const view = (pageId: string) => <QueryClientProvider client={client}><PageDetail {...props} pageId={pageId} /></QueryClientProvider>;
      const { rerender } = render(view("concept_abc"));
      expect(await screen.findByText(/Changed .*by ChatGPT \/ Codex/)).toBeVisible();
      rerender(view("concept_gone"));
      await waitFor(() => expect(client.getQueryState(["page", "concept_gone"])?.status).toBe("error"));
      rerender(view("concept_abc"));
      await waitFor(() => expect(client.isFetching()).toBe(0));
      expect(await screen.findByText("libSQL Architecture")).toBeVisible();
      expect(screen.queryByText(/Changed .*by/)).toBeNull();
    } finally {
      vi.mocked(getPage).mockResolvedValue(base);
    }
  });

  it("keeps stating it when a reload fails and is tried again: still the same visit", async () => {
    opened();
    const { getPage } = await import("../../lib/tauri");
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(REVISIONS_KEY, revisions);
    render(<QueryClientProvider client={client}><PageDetail {...props} /></QueryClientProvider>);
    expect(await screen.findByText(/Changed .*by ChatGPT \/ Codex/)).toBeVisible();
    vi.mocked(getPage).mockRejectedValueOnce(new Error("offline"));
    await act(async () => { await client.refetchQueries({ queryKey: ["page", "concept_abc"] }); });
    await waitFor(() => expect(client.getQueryState(["page", "concept_abc"])?.status).toBe("error"));
    await act(async () => { await client.refetchQueries({ queryKey: ["page", "concept_abc"] }); });
    await waitFor(() => expect(client.getQueryState(["page", "concept_abc"])?.status).toBe("success"));
    await act(async () => {});
    expect(screen.getByText(/Changed .*by ChatGPT \/ Codex/)).toBeVisible();
  });

  it("says nothing on a later visit with no change since the one before", async () => {
    const first = setup();
    expect(await screen.findByText(/Changed .*by ChatGPT \/ Codex/)).toBeVisible();
    await waitFor(() => expect(pageLastShown("private", "concept_abc")).toBe(3));
    first.unmount();
    setup();
    await screen.findByRole("heading", { name: "libSQL Architecture" });
    await act(async () => {});
    expect(screen.queryByText(/Changed .*by/)).toBeNull();
  });

  it("hides if the person's edit is the latest", async () => {
    setup({ ...revisions, history: [{ kind: "person_edit" as const, at: editedAt + 1, version: 3, edited_by: "manual_edit", agent: "", changed_sentences: 1 }, { ...revisions.history[0], version: 2 }] });
    await screen.findByRole("heading", { name: "libSQL Architecture" });
    expect(screen.queryByText(/Changed .*by/)).toBeNull();
  });

  it("hides when the person removed a saved rule in the app", async () => {
    setup({ ...revisions, history: [{ kind: "ai_edit" as const, at: editedAt, version: 3, edited_by: "rule_save", agent: "wenlan-app", changed_sentences: 1 }] });
    await screen.findByRole("heading", { name: "libSQL Architecture" });
    expect(screen.queryByText(/Changed .*by/)).toBeNull();
  });

  it("hides while the history is behind the page", async () => {
    setup({ ...revisions, current_version: 2, history: [{ ...revisions.history[0], version: 2 }] });
    await screen.findByRole("heading", { name: "libSQL Architecture" });
    expect(screen.queryByText(/Changed .*by/)).toBeNull();
  });

  it("hides, and records nothing, when the experiment is off", async () => {
    setExperiment("new-sidebar", false);
    setup();
    await screen.findByRole("heading", { name: "libSQL Architecture" });
    expect(screen.queryByText(/Changed .*by/)).toBeNull();
    expect(pageLastShown("private", "concept_abc")).toBeUndefined();
  });

  it("hides while the page title is being renamed", async () => {
    const { user } = setup();
    expect(await screen.findByText(/Changed .*by ChatGPT \/ Codex/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Rename page" }));
    expect(await screen.findByRole("textbox", { name: "Page title" })).toBeVisible();
    expect(screen.queryByText(/Changed .*by/)).toBeNull();
  });

  it("underlines See what changed", async () => {
    setup();
    expect(await screen.findByRole("button", { name: "See what changed" })).toHaveStyle({ textDecoration: "underline" });
  });

  it("is neither shown nor recorded in the right-hand pane, only in the main page view", async () => {
    opened();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(REVISIONS_KEY, revisions);
    const inGroup = (id: string) => (
      <QueryClientProvider client={client}>
        <WorkspaceNoteGroupContext.Provider value={{ id, element: null }}><PageDetail {...props} /></WorkspaceNoteGroupContext.Provider>
      </QueryClientProvider>
    );
    const secondary = render(inGroup("secondary"));
    await screen.findByRole("heading", { name: "libSQL Architecture" });
    expect(screen.queryByText(/Changed .*by/)).toBeNull();
    expect(pageLastShown("private", "concept_abc")).toBe(2);
    secondary.unmount();
    render(inGroup("primary"));
    expect(await screen.findByText(/Changed .*by ChatGPT \/ Codex/)).toBeVisible();
    // The copy kept from the pane is on screen at once; the open is recorded when the page has loaded.
    await waitFor(() => expect(pageLastShown("private", "concept_abc")).toBe(3));
  });

  it("records the version shown once, at open: a later change moves the line, not the record", async () => {
    opened();
    const { getPage } = await import("../../lib/tauri");
    const base = await vi.mocked(getPage)("concept_abc");
    try {
      const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      client.setQueryData(REVISIONS_KEY, revisions);
      render(<QueryClientProvider client={client}><PageDetail {...props} /></QueryClientProvider>);
      expect(await screen.findByText(/Changed .*by ChatGPT \/ Codex/)).toBeVisible();
      expect(pageLastShown("private", "concept_abc")).toBe(3);
      // Another tool changes the page while it is open.
      const newer = { kind: "ai_edit" as const, at: editedAt + 5, version: 4, edited_by: "agent_refresh", agent: "cursor", changed_sentences: 1 };
      vi.mocked(getPage).mockResolvedValue({ ...base!, version: 4 });
      client.setQueryData(REVISIONS_KEY, { ...revisions, current_version: 4, history: [newer, ...revisions.history] });
      await act(async () => { await client.refetchQueries({ queryKey: ["page", "concept_abc"] }); });
      expect(await screen.findByText(/Changed .*by Cursor/)).toBeVisible();
      expect(pageLastShown("private", "concept_abc")).toBe(3);
    } finally {
      vi.mocked(getPage).mockResolvedValue(base);
    }
  });

  it("records a restored team page only once its team is known, and never when the team lookup fails", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(REVISIONS_KEY, revisions);
    const view = (team: TeamGroup | null, state: "loading" | "failed" | "ready") => (
      <QueryClientProvider client={client}><ScopeProvider value={scope(team, state)}><PageDetail {...props} /></ScopeProvider></QueryClientProvider>
    );
    const { rerender } = render(view(null, "loading"));
    await screen.findByRole("heading", { name: "libSQL Architecture" });
    rerender(view(null, "failed"));
    expect(pageLastShown("private", "concept_abc")).toBeUndefined();
    expect(pageLastShown("team-a", "concept_abc")).toBeUndefined();
    rerender(view({ key: "team-a" } as TeamGroup, "ready"));
    await waitFor(() => expect(pageLastShown("team-a", "concept_abc")).toBe(3));
    expect(pageLastShown("private", "concept_abc")).toBeUndefined();
  });

  it("records the open even when the history fails, and then states nothing", async () => {
    opened();
    const { getPageRevisions } = await import("../../lib/tauri");
    (getPageRevisions as ReturnType<typeof vi.fn>).mockRejectedValueOnce(new Error("history unavailable"));
    renderWithQuery(<PageDetail {...props} />, new QueryClient({ defaultOptions: { queries: { retry: false } } }));
    await waitFor(() => expect(getPageRevisions).toHaveBeenCalled());
    await screen.findByRole("heading", { name: "libSQL Architecture" });
    await waitFor(() => expect(pageLastShown("private", "concept_abc")).toBe(3));
    expect(screen.queryByText(/Changed /)).toBeNull();
  });

  it("reads the history under the key the sidebar reads, so both share one fetch", async () => {
    const { getPageRevisions } = await import("../../lib/tauri");
    const revisionsMock = getPageRevisions as ReturnType<typeof vi.fn>;
    revisionsMock.mockClear();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    renderWithQuery(<PageDetail {...props} />, client);
    await waitFor(() => expect(client.getQueryData(REVISIONS_KEY)).toBeDefined());
    expect(revisionsMock).toHaveBeenCalledTimes(1);
  });

  it("compares the change with the version just before it", async () => {
    const { getPageRevisions } = await import("../../lib/tauri");
    const row = (version: number, text: string) => ({ kind: "ai_edit" as const, at: editedAt + version, version, edited_by: "agent_refresh", agent: "Codex", changed_sentences: 1, text });
    const history = [row(3, "One. Two. Three."), row(2, "One. Two."), row(1, "One.")];
    (getPageRevisions as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ ...revisions, history });
    const { user } = setup({ ...revisions, history: history.map(({ text: _text, ...rest }) => rest) });
    await user.click(await screen.findByRole("button", { name: "See what changed" }));
    const text = await screen.findByTestId("history-change-text");
    // Against version 2, not version 1: the text it replaced already ended at Two.
    expect(text.querySelector('[data-page-change="changed"]')?.textContent).toBe("ChangedOne. Two.Added:  Three.");
  });

  it("records the version it loaded, not an older copy kept from an earlier visit", async () => {
    const { getPage } = await import("../../lib/tauri");
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(["page", "concept_abc"], { ...(await getPage("concept_abc", "explicit")), version: 1 });
    client.setQueryData(REVISIONS_KEY, revisions);
    renderWithQuery(<PageDetail {...props} />, client);
    await waitFor(() => expect(pageLastShown("private", "concept_abc")).toBe(3));
  });

  it("records nothing for a load that failed, and the version it loads when it is tried again", async () => {
    const { getPage } = await import("../../lib/tauri");
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    client.setQueryData(["page", "concept_abc"], { ...(await getPage("concept_abc", "explicit")), version: 1 });
    client.setQueryData(REVISIONS_KEY, revisions);
    vi.mocked(getPage).mockRejectedValueOnce(new Error("offline"));
    renderWithQuery(<PageDetail {...props} />, client);
    await waitFor(() => expect(client.getQueryState(["page", "concept_abc"])?.status).toBe("error"));
    expect(pageLastShown("private", "concept_abc")).toBeUndefined();
    await act(async () => { await client.refetchQueries({ queryKey: ["page", "concept_abc"] }); });
    await waitFor(() => expect(pageLastShown("private", "concept_abc")).toBe(3));
  });
});
