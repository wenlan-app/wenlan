// SPDX-License-Identifier: AGPL-3.0-only
import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, within, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { PageCitation } from "../../lib/tauri";
import PageDetail from "./PageDetail";
import { clearPageSection, pendingPageSection } from "../../lib/pageSection";
import { i18n } from "../../i18n";

const tauriMocks = vi.hoisted(() => ({
  getPage: vi.fn(),
  getPageSources: vi.fn(),
  listRegisteredSources: vi.fn(),
  getPageLinks: vi.fn(),
  getPageRevisions: vi.fn(),
  redistillPage: vi.fn(),
  updatePage: vi.fn(),
  deletePage: vi.fn(),
  clipboardWrite: vi.fn(),
  exportPageToObsidian: vi.fn(),
  getTruthStatus: vi.fn(),
}));

vi.mock("../../lib/tauri", () => ({
  getKnowledgeGraph: vi.fn().mockResolvedValue({entities:[],relations:[],memories:[],memory_links:[],pages:[],page_links:[]}),
  // Fails closed, which is what an older or unreachable daemon looks like:
  // the review action stays disabled unless a test opts in.
  pageReviewSupported: vi.fn().mockResolvedValue("daemon_unsupported"),
  reviewPage: vi.fn(),
  agentDisplayName: (slug: string | null) => slug,
  ...tauriMocks,
  FACET_COLORS: {},
  STABILITY_TIERS: {},
}));

const cite = (
  occurrence: number,
  marker: number,
  over: Partial<PageCitation> = {},
): PageCitation => ({
  occurrence,
  marker,
  source_kind: "memory",
  locator: `mem-${marker}`,
  score: 0.9,
  status: "verified",
  scope: "sentence",
  ...over,
});

const BASE_PAGE = {
  id: "page-1",
  title: "Cited Page",
  summary: null,
  content:
    "# Cited Page\n\nIntro sentence stands alone. The daemon is local-first.[1] It uses libSQL.[2]",
  entity_id: null,
  domain: "testing",
  source_memory_ids: ["mem-1", "mem-2"],
  version: 1,
  status: "active",
  created_at: "2026-06-26T00:00:00+00:00",
  last_compiled: "2026-06-26T00:00:00+00:00",
  last_modified: "2026-06-26T00:00:00+00:00",
  citations: [cite(1, 1), cite(2, 2, { status: "unverified" })],
};

const SOURCES = [
  {
    source: { page_id: "page-1", memory_source_id: "mem-1", linked_at: 0 },
    memory: {
      source_id: "mem-1",
      title: "Local-first decision",
      content: "We keep the daemon local-first.",
      summary: null,
      memory_type: "memory",
      domain: null,
      source_agent: "claude-code",
      confidence: null,
      confirmed: true,
      pinned: false,
      supersedes: null,
      last_modified: 1_700_000_000,
      chunk_count: 1,
    },
  },
];

function renderPage() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  // The history is fetched once the page is in; start with it, so a late result does not re-render under a click.
  client.setQueryData(["page-revisions", "page-1", BASE_PAGE.version], { page_id: "page-1", current_version: 1, user_edited: false, stale_reason: null, entries: [] });
  const props = {
    pageId: "page-1",
    onBack: vi.fn(),
    onMemoryClick: vi.fn(),
    onPageClick: vi.fn(),
  };
  render(
    <QueryClientProvider client={client}>
      <PageDetail {...props} />
    </QueryClientProvider>,
  );
  return { props, user: userEvent.setup() };
}

beforeEach(() => {
  vi.clearAllMocks();
  tauriMocks.getPage.mockResolvedValue(BASE_PAGE);
  tauriMocks.getPageSources.mockResolvedValue(SOURCES);
  tauriMocks.listRegisteredSources.mockResolvedValue([]);
  tauriMocks.getPageLinks.mockResolvedValue({ outbound: [], inbound: [] });
  tauriMocks.getPageRevisions.mockResolvedValue({
    page_id: "page-1",
    current_version: 1,
    user_edited: false,
    stale_reason: null,
    entries: [],
  });
  tauriMocks.redistillPage.mockResolvedValue({ status: "ok", updated: true });
  tauriMocks.getTruthStatus.mockResolvedValue(null);
});

async function openPageInfo(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole("button", { name: i18n.t("pageInspector.info") }));
  return screen.getByRole("dialog", { name: i18n.t("pageInspector.label") });
}

function textWithoutCitationChips(element: Element): string {
  const copy = element.cloneNode(true) as Element;
  copy.querySelectorAll(".citation-chip").forEach((chip) => chip.remove());
  return copy.textContent ?? "";
}

describe("PageDetail citations", () => {
  it("renders one chip per citation and no raw markers in the body", async () => {
    renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    const chip1 = await screen.findByRole("button", { name: /^Citation 1: Memory/ });
    const chip2 = screen.getByRole("button", { name: /^Citation 2: Memory/ });
    expect(chip1).toHaveAccessibleName("Citation 1: Memory: Local-first decision");
    expect(chip2).toHaveAccessibleName("Citation 2: Memory, not confirmed by its source");
    expect(chip1).toHaveAttribute("data-status", "verified");
    expect(chip2).toHaveAttribute("data-status", "unverified");
    expect(chip1).toHaveTextContent("[1]");
    expect(chip2).toHaveTextContent("[2?]");
    expect(textWithoutCitationChips(screen.getByTestId("page-document-reading"))).not.toMatch(/\[\d+\]/);
  });

  it("gives a source cited again the number of its first citation", async () => {
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      content:
        "# Cited Page\n\nIntro sentence stands alone. The daemon is local-first.[1] It uses libSQL.[2] Recall stays on the machine.[1]",
      citations: [cite(1, 1), cite(2, 2), cite(3, 1)],
    });
    renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    const chips = await screen.findAllByRole("button", { name: /^Citation \d+: Memory/ });
    expect(chips.map((chip) => chip.textContent)).toEqual(["[1]", "[2]", "[1]"]);
    expect(screen.queryByRole("button", { name: /^Citation 3: Memory/ })).toBeNull();
  });

  it("resolves the popover from page-sources and opens the memory", async () => {
    const { props, user } = renderPage();
    const chip = await screen.findByRole("button", { name: /^Citation 1: Memory/ });
    fireEvent.focus(chip);
    // Keep the citation provenance assertion scoped to its popover rather
    // than the separate information dialog's source list.
    const popover = await screen.findByRole("tooltip");
    expect(within(popover).getByText("Local-first decision")).toBeInTheDocument();
    await user.click(within(popover).getByRole("button", { name: /^Open →$/ }));
    expect(props.onMemoryClick).toHaveBeenCalledWith("mem-1");
  });

  it.each(["local", "outside"] as const)("opens a %s historical memory without treating it as a file or re-verifying it", async (kind) => {
    if (kind === "outside") {
      tauriMocks.getPageSources.mockResolvedValue([
        { source: SOURCES[0].source, memory: null, reference: { title: "Earlier decision" } },
      ]);
    }
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      source_memory_ids: ["mem-1"],
      detached_memory_ids: ["mem-2"],
      citations: [cite(1, 1, { historical: true, status: "unevaluated" }), cite(2, 2, { historical: true, status: "unevaluated" })],
    });
    const { props, user } = renderPage();
    const chip = await screen.findByRole("button", { name: /^Citation 1: Memory/ });
    expect(chip).toHaveAttribute("data-status", "unevaluated");
    await user.click(chip);
    expect(props.onMemoryClick).toHaveBeenCalledWith("mem-1");
    await user.click(screen.getByRole("button", { name: /^Citation 2: Memory/ }));
    expect(props.onMemoryClick).toHaveBeenCalledWith("mem-2");
  });

  it("waits for the pending source list when opening a historical link", async () => {
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      citations: [cite(1, 1, { historical: true, status: "unevaluated" }), cite(2, 2)],
    });
    let release!: () => void;
    const pending = new Promise<void>((resolve) => { release = resolve; });
    tauriMocks.getPageSources.mockReturnValue(pending.then(() => [
      { source: SOURCES[0].source, memory: null, reference: { title: "Earlier decision" } },
    ]));
    const { props, user } = renderPage();
    await user.click(await screen.findByRole("button", { name: /^Citation 1: Memory/ }));
    expect(props.onMemoryClick).not.toHaveBeenCalled();
    release();
    await waitFor(() => expect(props.onMemoryClick).toHaveBeenCalledWith("mem-1"));
    expect(tauriMocks.getPageSources).toHaveBeenCalledTimes(1);
  });

  it("explains a locator missing from page-sources", async () => {
    renderPage();
    const chip = await screen.findByRole("button", { name: /^Citation 2: Memory/ });
    fireEvent.focus(chip);
    expect(await screen.findByText("Source removed")).toBeInTheDocument();
  });

  it("display-strips markers when citations were cleared by an edit", async () => {
    tauriMocks.getPage.mockResolvedValue({ ...BASE_PAGE, citations: undefined });
    const { user } = renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    expect(screen.getByText(/It uses libSQL\./)).toBeInTheDocument();
    expect(screen.queryByText(/\[2\]/)).toBeNull();
    expect(screen.queryByRole("button", { name: /^Citation 1: Memory/ })).toBeNull();
    await openPageInfo(user);
    expect(
      screen.getByText("Citations cleared by edit. Rebuild to restore"),
    ).toBeInTheDocument();
  });

  it("falls back to strip-all on count mismatch and reports it", async () => {
    tauriMocks.getPage.mockResolvedValue({ ...BASE_PAGE, citations: [cite(1, 1)] });
    const { user } = renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Citation 1: Memory/ })).toBeNull();
    expect(screen.queryByText(/\[1\]/)).toBeNull();
    await openPageInfo(user);
    expect(
      screen.getByText("Citation data mismatched. Rebuild to repair"),
    ).toBeInTheDocument();
  });

  it("keeps the TLDR pull-quote free of markers and citation links", async () => {
    // First `.\s` sentence boundary lands AFTER marker [1], so the extracted
    // pull-quote contains a rewritten citation link that must be stripped.
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      content:
        "# Cited Page\n\nThe daemon is local-first.[1] It stays fast under load. Second paragraph here.[2]",
    });
    renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    const quote = screen.getByText(/It stays fast under load\./);
    expect(textWithoutCitationChips(quote)).not.toMatch(/\[\d+\]/);
    expect(quote.textContent).not.toContain("#citation");
    // The first-sentence citation renders as a chip inside the pull quote;
    // the second citation still renders in the body.
    const lede = document.querySelector(".page-detail-lede") as HTMLElement;
    expect(within(lede).getByRole("button", { name: /^Citation 1: Memory/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Citation 2: Memory/ })).toBeInTheDocument();
  });

  it("keeps the first sentence and its chip in the body when the summary is the lede", async () => {
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      summary: "One-line summary of the page.",
      content:
        "# Cited Page\n\nThe daemon is local-first.[1] It stays fast under load. Second paragraph here.[2]",
    });
    renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    expect(screen.getByText("One-line summary of the page.")).toBeInTheDocument();
    expect(screen.getByText(/The daemon is local-first\./)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Citation 1: Memory/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Citation 2: Memory/ })).toBeInTheDocument();
  });

  it("does not repeat the first sentence when the summary is that sentence", async () => {
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      summary: "The daemon is local-first. It stays fast under load.",
      content:
        "# Cited Page\n\nThe daemon is local-first.[1] It stays fast under load. Second paragraph here.[2]",
    });
    renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    expect(screen.getAllByText(/It stays fast under load\./)).toHaveLength(1);
    // The sentence moved up into the lede and took its chip with it.
    const lede = document.querySelector(".page-detail-lede") as HTMLElement;
    expect(within(lede).getByRole("button", { name: /^Citation 1: Memory/ })).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: /^Citation 1: Memory/ })).toHaveLength(1);
    expect(screen.getByRole("button", { name: /^Citation 2: Memory/ })).toBeInTheDocument();
  });

  it("keeps the chips in the lede when the distiller put the markers before the period", async () => {
    // The daemon's summary is the first sentence with its markers stripped;
    // the body keeps "setup [1][2]." with a space before the markers.
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      summary: "Tally stores all data in one SQLite file next to the app.",
      content:
        "# Cited Page\n\nTally stores all data in one SQLite file next to the app [1][2]. The app process is the only writer.",
      citations: [cite(1, 1), cite(2, 2)],
    });
    renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    const lede = document.querySelector(".page-detail-lede") as HTMLElement;
    expect(within(lede).getByText(/Tally stores all data in one SQLite file/)).toBeInTheDocument();
    expect(within(lede).getByRole("button", { name: /^Citation 1: Memory/ })).toBeInTheDocument();
    expect(within(lede).getByRole("button", { name: /^Citation 2: Memory/ })).toBeInTheDocument();
    expect(screen.getAllByText(/Tally stores all data in one SQLite file/)).toHaveLength(1);
    expect(screen.getByText(/The app process is the only writer\./)).toBeInTheDocument();
    // The pull quote is italic; the popover that opens from its chip is not.
    fireEvent.focus(within(lede).getByRole("button", { name: /^Citation 1: Memory/ }));
    const popover = await screen.findByRole("tooltip");
    expect(popover.style.fontStyle).toBe("normal");
  });

  it("keeps a long first sentence in the lede when its citation links are what pushed it past the cap", async () => {
    const sentence =
      "Tally stores all data in one SQLite file next to the application, with automated nightly backups to iCloud Drive and manual restoration procedures, magic link authentication for the single user, fourteen day payment terms with overdue reminders at days seven and fourteen, and no Kubernetes or Postgres anywhere in the stack because the requirements stay deliberately minimal [1][2].";
    // The regression: the cap was measured after the markers became links, so
    // a sentence a reader sees as 376 characters counted as 409 and lost its
    // place in the quote.
    expect(sentence.replace(/ ?\[\d+\]/g, "").length).toBeLessThan(400);
    expect(sentence.replace(/\[(\d+)\]/g, "[$1](#citation:$1)").length).toBeGreaterThan(400);
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      summary: null,
      content: `# Cited Page\n\n${sentence} The app process is the only writer.`,
      citations: [cite(1, 1), cite(2, 2)],
    });
    renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    const lede = document.querySelector(".page-detail-lede") as HTMLElement;
    expect(within(lede).getByRole("button", { name: /^Citation 1: Memory/ })).toBeInTheDocument();
    expect(within(lede).getByRole("button", { name: /^Citation 2: Memory/ })).toBeInTheDocument();
    expect(screen.getAllByText(/deliberately minimal/)).toHaveLength(1);
  });

  it("drops a TLDR label the model wrote, in the quote and in the body", async () => {
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      // What a daemon without the matching core fix stored.
      summary: "TLDR: Tally stores all data in one SQLite file next to the app.",
      content:
        "# Cited Page\n\nTLDR: Tally stores all data in one SQLite file next to the app [1][2]. The app process is the only writer.",
      citations: [cite(1, 1), cite(2, 2)],
    });
    renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    const lede = document.querySelector(".page-detail-lede") as HTMLElement;
    expect(lede.textContent).not.toContain("TLDR");
    expect(within(lede).getByRole("button", { name: /^Citation 1: Memory/ })).toBeInTheDocument();
    // The sentence moved up into the quote instead of being repeated below it.
    expect(screen.getAllByText(/Tally stores all data in one SQLite file/)).toHaveLength(1);
  });

  it("renders a hand-set summary plain and keeps the first sentence in the body", async () => {
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      summary: "A claim an agent chose.",
      content:
        "# Cited Page\n\nThe daemon is local-first.[1] Second paragraph here.[2]",
    });
    renderPage();
    expect(await screen.findByText("Cited Page")).toBeInTheDocument();
    const lede = document.querySelector(".page-detail-lede") as HTMLElement;
    expect(within(lede).getByText("A claim an agent chose.")).toBeInTheDocument();
    expect(within(lede).queryByRole("button")).toBeNull();
    expect(screen.getByRole("button", { name: /^Citation 1: Memory/ })).toBeInTheDocument();
  });
});

it("renders summary wikilinks as readable internal references, preserving aliases and plain self references", async () => {
  tauriMocks.getPage.mockResolvedValue({ ...BASE_PAGE,
    summary: "[[Cited Page]] connects to [[Related Page#Details|the related note]] and [[Missing Page]].",
  });
  tauriMocks.getPageLinks.mockResolvedValue({ outbound: [
    {label:"Cited Page",target_page_id:"page-1"},
    {label:"Related Page",target_page_id:"page-2"},
  ], inbound: [] });
  const { props, user } = renderPage();
  const link = await screen.findByRole("link", {name:"the related note"});
  const lede = document.querySelector(".page-detail-lede")!;
  expect(lede.textContent).toBe("Cited Page connects to the related note and Missing Page.");
  expect(link).not.toHaveAttribute("target", "_blank");
  await user.click(link);
  expect(props.onPageClick).toHaveBeenCalledWith("page-2");
  // The page it opens is told to show that section.
  expect(pendingPageSection("page-2")).toBe("Details");
  clearPageSection("page-2");
});

describe("PageDetail reading mode by page kind", () => {
  const fence = "`".repeat(3);
  const body = (title: string) => [
    `# ${title}`,
    "",
    "First sentence stays put. See [[Related Page]] and [[Missing Page]] for more.",
    "",
    "| Name | Value |",
    "| --- | --- |",
    "| alpha | beta |",
    "",
    `${fence}md`,
    "[[Related Page]] and a | b | c",
    fence,
    "",
    "## Sources",
    "My own bibliography, item [1].",
  ].join("\n");
  const links = { outbound: [{ label: "Related Page", target_page_id: "page-2" }], inbound: [] };

  it("renders an authored page as written, with a title H1 dropped and unresolved links as labels", async () => {
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE, creation_kind: "authored", citations: [], content: body("Cited Page"),
    });
    tauriMocks.getPageLinks.mockResolvedValue(links);
    const { props, user } = renderPage();
    const link = await screen.findByRole("link", { name: "Related Page" });
    const reading = screen.getByTestId("page-document-reading");

    // No pull quote: the first sentence reads in the body, where it was written.
    expect(reading.querySelector(".page-detail-lede")).toBeNull();
    expect(reading).toHaveTextContent("First sentence stays put.");
    // The H1 repeating the title is the page heading; it is not shown twice.
    expect(within(reading).queryByRole("heading", { name: "Cited Page" })).toBeNull();
    // Tables, code and the writer's own Sources section stay as written.
    expect(within(reading).getByRole("table")).toHaveTextContent("alphabeta");
    expect(reading.querySelector("pre code")?.textContent).toBe("[[Related Page]] and a | b | c\n");
    expect(within(reading).getByRole("heading", { name: "Sources", level: 2 })).toBeInTheDocument();
    expect(reading).toHaveTextContent("My own bibliography, item [1].");
    // An unresolved link reads as its label: no brackets, no link.
    expect(reading).toHaveTextContent("See Related Page and Missing Page for more.");
    expect(reading.textContent).not.toContain("[[Missing Page]]");
    expect(within(reading).getAllByRole("link")).toHaveLength(1);
    await user.click(link);
    expect(props.onPageClick).toHaveBeenCalledWith("page-2");
  });

  it("keeps an authored first H1 that differs from the title", async () => {
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE, creation_kind: "authored", citations: [], content: body("Another heading"),
    });
    renderPage();
    expect(await screen.findByRole("heading", { name: "Another heading", level: 1 })).toBeInTheDocument();
  });

  it("keeps the distilled reading: lede, chips, no H1, no Sources section, flattened pipes", async () => {
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      creation_kind: "distilled",
      content: [
        "# Cited Page",
        "",
        "The daemon is local-first.[1] It uses libSQL.[2] See [[Missing Page]].",
        "",
        "| Name | Value |",
        "",
        "## Sources",
        "- generated list",
      ].join("\n"),
    });
    tauriMocks.getPageLinks.mockResolvedValue(links);
    renderPage();
    const lede = await waitForLede();
    expect(lede).toHaveTextContent("The daemon is local-first.");
    expect(within(lede).getByRole("button", { name: /^Citation 1: Memory/ })).toBeInTheDocument();
    const reading = screen.getByTestId("page-document-reading");
    expect(screen.getByRole("button", { name: /^Citation 2: Memory/ })).toBeInTheDocument();
    expect(reading).toHaveTextContent("See Missing Page.");
    expect(within(reading).queryByRole("heading", { name: "Cited Page" })).toBeNull();
    expect(within(reading).queryByRole("heading", { name: "Sources" })).toBeNull();
    expect(reading).not.toHaveTextContent("generated list");
    expect(within(reading).queryByRole("table")).toBeNull();
  });

  it("renders the saved evaluation table as a table with citation chips in distilled reading mode", async () => {
    tauriMocks.getPage.mockResolvedValue({
      ...BASE_PAGE,
      title: "What answer evaluation measures",
      summary: "The five papers have different evaluation targets.",
      creation_kind: "distilled",
      content: [
        "# What answer evaluation measures",
        "",
        "These five selected papers do not measure one interchangeable notion of trustworthiness.",
        "",
        "| Paper | Evaluation target and required evidence | Boundary to retain |",
        "| --- | --- | --- |",
        "| **ARES** [1] | Three judges assess context relevance, answer faithfulness, and answer relevance. | Evaluated datasets are English. |",
        "| **ALCE** [2] | Scores fluency, correctness, and citation quality separately. | Attaching a citation does not itself establish support. |",
      ].join("\n"),
      citations: [cite(1, 1), cite(2, 2)],
    });
    renderPage();
    const reading = await screen.findByTestId("page-document-reading");
    const table = within(reading).getByRole("table");
    expect(within(table).getAllByRole("columnheader")).toHaveLength(3);
    expect(within(table).getAllByRole("row")).toHaveLength(3);
    expect(within(table).getByRole("button", { name: /^Citation 1: Memory/ })).toBeInTheDocument();
    expect(within(table).getByRole("button", { name: /^Citation 2: Memory/ })).toBeInTheDocument();
    expect(within(reading).queryByRole("separator")).toBeNull();
  });

  async function waitForLede() {
    await screen.findByRole("button", { name: /^Citation 1: Memory/ });
    return document.querySelector(".page-detail-lede") as HTMLElement;
  }
});
