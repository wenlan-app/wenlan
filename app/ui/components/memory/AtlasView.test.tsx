// SPDX-License-Identifier: AGPL-3.0-only
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { i18n } from "../../i18n";

vi.mock("../../lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../lib/tauri")>("../../lib/tauri");
  return {
    ...actual,
    getKnowledgeGraph: vi.fn(),
    listThingNightPoints: vi.fn(),
    undoNights: vi.fn(),
    getOldMemoryPass: vi.fn(),
    undoOldMemoryPass: vi.fn(),
    listCommunities: vi.fn(),
    listCommunityMembers: vi.fn(),
    listSpaces: vi.fn(),
  };
});

// jsdom has no WebGL context — a real Sigma would throw trying to acquire
// one. Mocked at module level per repo convention for canvas/WebGL surfaces;
// the drawn graph itself is verified live in preview. This test only proves
// the three states, retry, mount/teardown, and the click handoff.
const capturedSigmaInstances = vi.hoisted(() => [] as any[]);
const rendererLifecycle = vi.hoisted(() => [] as string[]);
vi.mock("sigma/rendering", () => ({
  // WebGL programs are exercised by the real browser graph checks.
  EdgeRectangleProgram: class { setUniforms() {} },
}));
/** The mock viewport. Tests that watch the names of a far component widen
 *  it (see graphToViewport below). */
let mockDimensions = { width: 400, height: 600 };
/** Pins a test to the R1 layout, whose regions are the cartography
 *  communities (R2, the default, names its own). */
function useR1Layout() {
  window.localStorage.setItem("atlas.exp.layout", "r1");
}

vi.mock("sigma", () => {
  class MouseCaptorMock {
    handlers = new Map<string, (payload: any) => void>();
    on(event: string, handler: (payload: any) => void) {
      this.handlers.set(event, handler);
      return this;
    }
  }
  class SigmaMock {
    handlers = new Map<string, (payload: any) => void>();
    mouseCaptor = new MouseCaptorMock();
    customBBox: unknown = null;
    constructor(
      public graph: any,
      public container: any,
      public settings: any,
    ) {
      rendererLifecycle.push("construct");
      capturedSigmaInstances.push(this);
    }
    kill = vi.fn(() => { rendererLifecycle.push("kill"); });
    on(event: string, handler: (payload: any) => void) {
      this.handlers.set(event, handler);
      return this;
    }
    getMouseCaptor() {
      return this.mouseCaptor;
    }
    getGraph() {
      return this.graph;
    }
    // 100-unit graph span in a 400px-min-dim container: the fill-aware
    // default density is 0.6 * 400 / 100 = 2.4 px/unit (inside the [1.5, 3]
    // clamp), so the mount zoom-out must be exactly 6 / 2.4 = 2.5.
    getBBox() {
      return { x: [-50, 50], y: [-40, 40] };
    }
    getDimensions() {
      return mockDimensions;
    }
    getCustomBBox() {
      return this.customBBox;
    }
    setCustomBBox(bbox: unknown) {
      this.customBBox = bbox;
    }
    viewportToGraph(coords: { x: number; y: number }) {
      return coords;
    }
    // Fake fit density: 6 px per graph unit, so the density cap (target 1.5)
    // must zoom out by exactly 4x. Centred on the middle of the mock
    // viewport, as the real projection is, so a node near the graph origin
    // lands ON screen — the place-name pass culls names whose box falls
    // outside the viewport. At 6 px/unit a wing component (60+ graph units
    // out) projects past the default 400x600; tests that watch its name
    // widen mockDimensions instead, the way a real fit keeps the whole map
    // in view.
    graphToViewport(coords: { x: number; y: number }) {
      return {
        x: mockDimensions.width / 2 + coords.x * 6,
        y: mockDimensions.height / 2 + coords.y * 6,
      };
    }
    // Identity, except when asked where a viewport point lands under a given
    // camera (frameAtlasView's inset shift): then the real linear map, one
    // framed unit across the viewport's shorter side, screen y running down.
    viewportToFramedGraph(coords: { x: number; y: number }, override?: { cameraState?: { x: number; y: number; ratio: number } }) {
      const state = override?.cameraState;
      if (!state) return coords;
      const unit = Math.min(mockDimensions.width, mockDimensions.height);
      return {
        x: state.x + (coords.x - mockDimensions.width / 2) * state.ratio / unit,
        y: state.y - (coords.y - mockDimensions.height / 2) * state.ratio / unit,
      };
    }
    camera = {
      x: 0.5, y: 0.5, angle: 0,
      ratio: 1,
      setState: vi.fn(),
      animate: vi.fn(),
      isAnimated: vi.fn(() => false),
      getBoundedRatio: (r: number) => r,
      // The zoom level-of-detail listener (AtlasView mount) subscribes here.
      on: vi.fn(),
      off: vi.fn(),
    };
    scaleSize(size: number) { return size; }
    // The label guard projects display data; the mock's display spots carry
    // no size, so they add no discs to it.
    framedGraphToViewport(coords: { x: number; y: number }) { return coords; }
    getCamera() {
      return this.camera;
    }
    // Fixed display coords — enough for the search-fly tests to pin that the
    // camera target comes from getNodeDisplayData, not raw graph coords.
    // Like real sigma, a setSetting re-indexes the nodes at once but only
    // renders (and so normalizes) on the next frame: until a refresh, display
    // data holds the raw layout coordinates, far outside the camera's range.
    stale = false;
    getNodeDisplayData(_node: string) {
      return this.stale ? { x: -62.9, y: 50.6 } : { x: 0.42, y: 0.24 };
    }
    getViewportZoomedState = vi.fn((pos: { x: number; y: number }, ratio: number) => ({
      x: pos.x,
      y: pos.y,
      ratio,
    }));
    // Real sigma renders synchronously on refresh() and fires afterRender at
    // the end of the frame. The overlay repaint hangs off that event, so a
    // no-op here would silently pass any "it repainted" assertion.
    refresh() {
      this.stale = false;
      this.handlers.get("afterRender")?.({});
    }
    setSetting(_key: string, _value: unknown) { this.stale = true; }
  }
  return { default: SigmaMock };
});

import { getKnowledgeGraph, getOldMemoryPass, listCommunities, listCommunityMembers, listSpaces, listThingNightPoints, undoNights, undoOldMemoryPass } from "../../lib/tauri";
import { entitySpace } from "../../lib/graph/model";
import type {
  Entity,
  EntityDetail,
  GraphMemoryLink,
  GraphMemoryNode,
  GraphPageLink,
  GraphPageNode,
  GraphRelation,
  KnowledgeGraph,
  ThingNightPoints,
} from "../../lib/tauri";
import AtlasView, { keptMissingAllowance, WORKING_STORAGE_KEY } from "./AtlasView";
import { THINGS_APART_STORAGE_KEY } from "../../lib/graph/positions";
import { ATLAS_CONTROL_INSETS } from "../../lib/graph/viewpoint";

const mockGetKnowledgeGraph = vi.mocked(getKnowledgeGraph);
const mockListCommunities = vi.mocked(listCommunities);
const mockListCommunityMembers = vi.mocked(listCommunityMembers);

// The view makes ONE bulk read now. These two stand-ins keep the fixtures in
// the entities-plus-details shape the per-entity routes used to serve, and
// fold them into that single response — so a test still declares a graph
// shape rather than a wire payload, and the fold enforces the bulk read's own
// contract (a relation whose other endpoint is out of scope never ships).
let entitiesSource: () => Promise<Entity[]>;
let detailSource: (id: string) => Promise<EntityDetail>;
let memorySource: { memories: GraphMemoryNode[]; memory_links: GraphMemoryLink[] };
let pageSource: { pages: GraphPageNode[]; page_links: GraphPageLink[] };

const mockListEntities = {
  mockResolvedValue(entities: Entity[]) {
    entitiesSource = async () => entities;
  },
  mockReturnValue(promise: Promise<Entity[]>) {
    entitiesSource = () => promise;
  },
  mockResolvedValueOnce(entities: Entity[]) {
    const previous = entitiesSource;
    let used = false;
    entitiesSource = async () => {
      if (used) return previous();
      used = true;
      return entities;
    };
  },
  mockRejectedValueOnce(error: Error) {
    const previous = entitiesSource;
    let used = false;
    entitiesSource = async () => {
      if (used) return previous();
      used = true;
      throw error;
    };
  },
};

const mockGetEntityDetail = {
  mockResolvedValue(detail: EntityDetail) {
    detailSource = async () => detail;
  },
  mockImplementation(provider: (id: string) => Promise<EntityDetail>) {
    detailSource = provider;
  },
};

/** Memory nodes and their entity links for the next bulk read. */
function mockMemories(memories: GraphMemoryNode[], links: GraphMemoryLink[]) {
  memorySource = { memories, memory_links: links };
}

/** Wiki-page nodes and their typed links for the next bulk read. */
function mockPages(pages: GraphPageNode[], links: GraphPageLink[]) {
  pageSource = { pages, page_links: links };
}

function makePage(overrides: Partial<GraphPageNode> = {}): GraphPageNode {
  return {
    id: overrides.id ?? "p1",
    title: overrides.title ?? "Page",
    space: overrides.space ?? null,
    creation_kind: overrides.creation_kind ?? "distilled",
    entity_id: overrides.entity_id ?? null,
    last_modified: overrides.last_modified ?? "2026-08-15T00:00:00Z",
  };
}

/** Turn the memory layer on before the first render. Memories ship OFF by
 *  default, so a case that is about memory nodes has to ask for them. */
function withMemoryLayerOn() {
  window.localStorage.setItem(
    "atlas.layers",
    JSON.stringify({ page: true, entity: true, memory: true }),
  );
}

function makeMemory(overrides: Partial<GraphMemoryNode> = {}): GraphMemoryNode {
  return {
    source_id: overrides.source_id ?? "m1",
    title: overrides.title ?? "Memory",
    memory_type: overrides.memory_type ?? "fact",
    space: overrides.space ?? null,
    confirmed: overrides.confirmed ?? true,
    last_modified: overrides.last_modified ?? Math.floor(Date.now() / 1000),
  };
}

function foldGraph(entities: Entity[], details: EntityDetail[]): KnowledgeGraph {
  const known = new Set(entities.map((entity) => entity.id));
  const relations = new Map<string, GraphRelation>();
  for (const detail of details) {
    const home = detail.entity.id;
    if (!known.has(home)) continue;
    for (const relation of detail.relations) {
      // Both endpoints in scope or the relation does not exist — the daemon
      // never ships a dangling one, so neither does this fixture.
      if (!known.has(relation.entity_id)) continue;
      const incoming = relation.direction === "incoming";
      const from = incoming ? relation.entity_id : home;
      const to = incoming ? home : relation.entity_id;
      const id = relation.id || `${from}:${relation.relation_type}:${to}`;
      if (relations.has(id)) continue;
      relations.set(id, {
        id,
        from_entity: from,
        to_entity: to,
        relation_type: relation.relation_type,
        source_agent: relation.source_agent,
        created_at: relation.created_at,
      });
    }
  }
  return {
    entities,
    relations: Array.from(relations.values()),
    memories: memorySource.memories,
    memory_links: memorySource.memory_links,
    pages: pageSource.pages,
    page_links: pageSource.page_links,
  };
}

function openDisplayControls() {
  const trigger = document.querySelector<HTMLButtonElement>(".atlas-display-trigger");
  if (!trigger) throw new Error("Display controls trigger was not rendered");
  if (trigger.getAttribute("aria-expanded") !== "true") fireEvent.click(trigger);
}
function displayControl(name: string) {
  openDisplayControls();
  return screen.getByRole("button", { name });
}

function renderWithQuery(ui: React.ReactElement) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return { ...render(<QueryClientProvider client={qc}>{ui}</QueryClientProvider>), qc };
}

function makeEntity(overrides: Partial<import("../../lib/tauri").Entity> = {}): import("../../lib/tauri").Entity {
  return {
    id: overrides.id ?? "e1",
    name: overrides.name ?? "Entity",
    entity_type: overrides.entity_type ?? "concept",
    domain: overrides.domain ?? null,
    // Kept distinct from domain: an entity can carry space: null or the empty
    // string while domain says nothing, and all of those mean "unscoped".
    space: overrides.space ?? null,
    source_agent: overrides.source_agent ?? null,
    confidence: overrides.confidence ?? null,
    confirmed: overrides.confirmed ?? false,
    created_at: overrides.created_at ?? Math.floor(Date.now() / 1000),
    updated_at: overrides.updated_at ?? Date.now(),
    memory_count: overrides.memory_count ?? 0,
    status: overrides.status ?? "detected",
    established_by: overrides.established_by ?? null,
  };
}

describe("AtlasView", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("keeps graph controls on the full-height canvas and closes the display disclosure on Escape", async () => {
    mockConnectedPair();
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    const canvas = screen.getByTestId("atlas-view");
    expect(canvas).toHaveClass("atlas-canvas");
    expect(canvas.parentElement).toHaveClass("atlas-canvas-shell");
    expect(screen.queryByRole("button", { name: "Regions" })).not.toBeInTheDocument();

    const trigger = screen.getByRole("button", { name: "Display" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("group", { name: "Show in graph" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Regions" })).toBeInTheDocument();

    fireEvent.keyDown(screen.getByRole("button", { name: "Regions" }), { key: "Escape" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).toHaveFocus();
  });

  it("focuses a page in the whole graph while preserving and explicitly updating saved layer preferences", async () => {
    const savedLayers = JSON.stringify({ page: false, entity: true, memory: true });
    window.localStorage.setItem("atlas.layers", savedLayers);
    const center = makePage({ id: "center", title: "Center page" });
    const direct = makePage({ id: "direct", title: "Direct page" });
    const incoming = makePage({ id: "incoming", title: "Incoming page" });
    const secondHop = makePage({ id: "second-hop", title: "Second hop" });
    mockGetKnowledgeGraph.mockResolvedValue({
      entities: [makeEntity({ id: "topic" })],
      relations: [],
      memories: [makeMemory({ source_id: "source" })],
      memory_links: [],
      pages: [center, direct, incoming, secondHop, makePage({ id: "unrelated" })],
      page_links: [
        { from: { kind: "page", id: "center" }, to: { kind: "page", id: "direct" }, link_type: "wikilink" },
        { from: { kind: "page", id: "incoming" }, to: { kind: "page", id: "center" }, link_type: "wikilink" },
        { from: { kind: "page", id: "center" }, to: { kind: "memory", id: "source" }, link_type: "cites" },
        { from: { kind: "page", id: "center" }, to: { kind: "entity", id: "topic" }, link_type: "about" },
        { from: { kind: "page", id: "direct" }, to: { kind: "page", id: "second-hop" }, link_type: "wikilink" },
      ],
    });
    renderWithQuery(<AtlasView focusPageId="center" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    const instance = capturedSigmaInstances[0];
    expect(instance.graph.hasNode("page:center")).toBe(true);
    expect(instance.graph.hasNode("page:direct")).toBe(true);
    expect(instance.graph.hasNode("page:incoming")).toBe(true);
    expect(instance.graph.hasNode("page:second-hop")).toBe(true);
    expect(instance.graph.hasNode("page:unrelated")).toBe(true);
    expect(instance.graph.hasNode("topic")).toBe(true);
    expect(instance.graph.hasNode("mem:source")).toBe(true);
    expect(instance.graph.hasEdge("page:direct", "page:second-hop")).toBe(true);
    expect(instance.camera.setState).toHaveBeenLastCalledWith({ x: 0.42, y: 0.24, ratio: 0.4 });
    expect(instance.camera.animate).not.toHaveBeenCalled();
    expect(screen.queryByText("Show full graph")).not.toBeInTheDocument();
    expect(window.localStorage.getItem("atlas.layers")).toBe(savedLayers);

    openDisplayControls();
    expect(screen.getByRole("button", { name: i18n.t("atlas.layer.page") })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: i18n.t("atlas.layer.entity") })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: i18n.t("atlas.layer.memory") })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: i18n.t("atlas.layer.memory") }));
    expect(JSON.parse(window.localStorage.getItem("atlas.layers")!)).toEqual({ page: false, entity: true, memory: false });

    // The page layer is temporarily on to honor this handoff. Toggling it is
    // an explicit preference change, so the user's choice is persisted.
    const pageLayer = screen.getByRole("button", { name: i18n.t("atlas.layer.page") });
    fireEvent.click(pageLayer);
    expect(pageLayer).toHaveAttribute("aria-pressed", "false");
    expect(JSON.parse(window.localStorage.getItem("atlas.layers")!)).toEqual({ page: false, entity: true, memory: false });
    fireEvent.click(pageLayer);
    expect(pageLayer).toHaveAttribute("aria-pressed", "true");
    expect(JSON.parse(window.localStorage.getItem("atlas.layers")!)).toEqual({ page: true, entity: true, memory: false });
  });

  it("UX-VIEW-9 centres on a handed-off page and picks it, so its name and links show and the Mind map action is offered", async () => {
    const center = makePage({ id: "center", title: "Center page" });
    const direct = makePage({ id: "direct", title: "Direct page" });
    mockGetKnowledgeGraph.mockResolvedValue({
      entities: [],
      relations: [],
      memories: [],
      memory_links: [],
      pages: [center, direct],
      page_links: [{ from: { kind: "page", id: "center" }, to: { kind: "page", id: "direct" }, link_type: "wikilink" }],
    });
    const onOpenMindMap = vi.fn();
    renderWithQuery(<AtlasView focusPageId="center" onOpenMindMap={onOpenMindMap} />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(capturedSigmaInstances[0].camera.setState).toHaveBeenLastCalledWith({ x: 0.42, y: 0.24, ratio: 0.4 });

    // Picked, not merely framed: the inspector is open on it.
    const action = await screen.findByRole("button", { name: new RegExp(i18n.t("atlas.openMindMap")) });
    fireEvent.click(action);
    expect(onOpenMindMap).toHaveBeenCalledWith("center");
  });

  it("UX-VIEW-9 aims the camera at the page's framed position, not the raw layout one a setting change leaves until the next render", async () => {
    mockGetKnowledgeGraph.mockResolvedValue({
      entities: [], relations: [], memories: [], memory_links: [],
      pages: [makePage({ id: "center", title: "Center page" }), makePage({ id: "direct" })],
      page_links: [{ from: { kind: "page", id: "center" }, to: { kind: "page", id: "direct" }, link_type: "wikilink" }],
    });
    renderWithQuery(<AtlasView focusPageId="center" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const aim = vi.mocked(capturedSigmaInstances[0].camera.setState).mock.calls.at(-1)![0] as { x: number; y: number };
    expect(aim.x).toBeGreaterThanOrEqual(0);
    expect(aim.x).toBeLessThanOrEqual(1);
    expect(aim.y).toBeGreaterThanOrEqual(0);
    expect(aim.y).toBeLessThanOrEqual(1);
  });

  it("keeps a temporary page layer onscreen without writing an invalid all-off preference", async () => {
    const savedLayers = JSON.stringify({ page: false, entity: true, memory: false });
    window.localStorage.setItem("atlas.layers", savedLayers);
    mockConnectedPair();
    renderWithQuery(<AtlasView focusPageId="not-in-this-graph" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    openDisplayControls();
    const entityLayer = screen.getByRole("button", { name: i18n.t("atlas.layer.entity") });
    expect(screen.getByRole("button", { name: i18n.t("atlas.layer.page") })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(entityLayer);

    expect(entityLayer).toHaveAttribute("aria-pressed", "false");
    expect(JSON.parse(window.localStorage.getItem("atlas.layers")!)).toEqual({ page: false, entity: true, memory: false });
    expect(JSON.parse(window.localStorage.getItem("atlas.layers")!)).not.toEqual({ page: false, entity: false, memory: false });
  });

  it("keeps the graph available when a handoff page no longer exists", async () => {
    mockConnectedPairWithIsolate();
    renderWithQuery(<AtlasView focusPageId="missing-page" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(latestGraph().hasNode("e1")).toBe(true);
    expect(latestGraph().hasNode("e3")).toBe(true);
    expect(capturedSigmaInstances[0].camera.setState).toHaveBeenCalledTimes(1);
    expect(screen.queryByText("Show full graph")).not.toBeInTheDocument();
  });

  beforeEach(async () => {
    await i18n.changeLanguage("en");
    window.localStorage.removeItem("atlas.exp.layout");
    vi.clearAllMocks();
    vi.mocked(listThingNightPoints).mockReset();
    vi.mocked(getOldMemoryPass).mockReset();
    capturedSigmaInstances.length = 0;
    rendererLifecycle.length = 0;
    mockDimensions = { width: 400, height: 600 };
    entitiesSource = async () => [];
    detailSource = async (id: string) => ({
      entity: makeEntity({ id }),
      observations: [],
      relations: [],
    });
    memorySource = { memories: [], memory_links: [] };
    pageSource = { pages: [], page_links: [] };
    // Every Space an entity names exists unless a test says otherwise.
    vi.mocked(listSpaces).mockImplementation(async () =>
      [...new Set((await entitiesSource()).map(entitySpace).filter((name): name is string => !!name))]
        .map((name, index) => ({
          id: `space-${index}`, name, description: null, suggested: false, starred: false,
          sort_order: index, memory_count: 0, entity_count: 0, created_at: 0, updated_at: 0,
        })));
    window.localStorage.removeItem("atlas.layers");
    for (const key of Object.keys(window.localStorage)) {
      if (key.startsWith("atlas.positions.")) window.localStorage.removeItem(key);
    }
    window.localStorage.removeItem(THINGS_APART_STORAGE_KEY);
    mockGetKnowledgeGraph.mockImplementation(async () => {
      const entities = await entitiesSource();
      const details = await Promise.all(entities.map((entity) => detailSource(entity.id)));
      return foldGraph(entities, details);
    });
    // Ordinary "no durable data published yet" default — most tests carry
    // no space at all (so this never fires), and the ones that do only care
    // about entities/relations, not cartography.
    mockListCommunities.mockResolvedValue({
      schema_version: "community-read-v1",
      communities: [],
      next_cursor: null,
    });
    mockListCommunityMembers.mockResolvedValue({
      schema_version: "community-read-v1",
      members: [],
      next_cursor: null,
    });
  });

  it("shows a distinct loading state while entities are in flight, then resolves to empty", async () => {
    let resolveEntities!: (value: import("../../lib/tauri").Entity[]) => void;
    mockListEntities.mockReturnValue(
      new Promise((resolve) => {
        resolveEntities = resolve;
      }),
    );

    renderWithQuery(<AtlasView />);

    expect(await screen.findByText("Loading your knowledge graph…")).toBeInTheDocument();
    expect(screen.queryByText("The graph shows how your pages and topics connect. It grows with your knowledge.")).not.toBeInTheDocument();
    expect(capturedSigmaInstances).toHaveLength(0);

    resolveEntities([]);

    expect(
      await screen.findByText("The graph shows how your pages and topics connect. It grows with your knowledge."),
    ).toBeInTheDocument();
    expect(screen.queryByText("Loading your knowledge graph…")).not.toBeInTheDocument();
    expect(capturedSigmaInstances).toHaveLength(0);
  });

  it("renders the empty state when there are no entities", async () => {
    mockListEntities.mockResolvedValue([]);

    renderWithQuery(<AtlasView />);

    expect(
      await screen.findByText("The graph shows how your pages and topics connect. It grows with your knowledge."),
    ).toBeInTheDocument();
    expect(capturedSigmaInstances).toHaveLength(0);
  });

  it("shows an error panel with retry on query failure, distinct from empty, and retry recovers", async () => {
    mockListEntities.mockRejectedValueOnce(new Error("daemon unreachable"));

    renderWithQuery(<AtlasView />);

    expect(await screen.findByText("Couldn't load your knowledge graph.")).toBeInTheDocument();
    expect(screen.queryByText("The graph shows how your pages and topics connect. It grows with your knowledge.")).not.toBeInTheDocument();
    expect(capturedSigmaInstances).toHaveLength(0);

    const entities = [makeEntity({ id: "e1", name: "Alice" })];
    mockListEntities.mockResolvedValueOnce(entities);
    mockGetEntityDetail.mockResolvedValue({ entity: entities[0], observations: [], relations: [] });

    screen.getByRole("button", { name: "Retry" }).click();

    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
  });

  it("mounts a sigma renderer once entities and details resolve, and tears it down on unmount", async () => {
    const entities = [makeEntity({ id: "e1", name: "Alice", entity_type: "person" })];
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockResolvedValue({ entity: entities[0], observations: [], relations: [] });

    const { unmount } = renderWithQuery(<AtlasView />);

    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const killSpy = vi.spyOn(capturedSigmaInstances[0], "kill");

    unmount();

    expect(killSpy).toHaveBeenCalledTimes(1);
  });

  it("wires nodeReducer and edgeReducer functions into the sigma constructor settings", async () => {
    // A drawn node needs an edge now that degree-0 nodes are hidden, so this
    // interacts with the connected pair rather than a lone entity.
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    const { settings } = capturedSigmaInstances[0];
    expect(typeof settings.nodeReducer).toBe("function");
    expect(typeof settings.edgeReducer).toBe("function");
    // Sigma's built-in hover renderer hardcodes a #FFF label box that's
    // unreadable under the dark theme's label ink; ours is the same painter
    // the labels layer uses, so a lifted (highlighted) name draws on the
    // hover layer above every other label, and a blank label paints nothing.
    expect(typeof settings.defaultDrawNodeHover).toBe("function");
    expect(settings.defaultDrawNodeHover).toBe(settings.defaultDrawNodeLabel);
    const ctx = { fillText: vi.fn(), strokeText: vi.fn(), measureText: vi.fn(() => ({ width: 0 })) };
    settings.defaultDrawNodeHover(ctx, { key: "e1", label: "", x: 0, y: 0, size: 4 }, {});
    expect(ctx.fillText).not.toHaveBeenCalled();
  });

  it("wires the radial label drawer over the live graph and lowers sigma's edge-thickness floor", async () => {
    // A drawn node needs an edge now that degree-0 nodes are hidden, so this
    // interacts with the connected pair rather than a lone entity.
    mockConnectedPair();
    // jsdom resolves no theme tokens; give the palette a ground colour so the
    // label halo (stroked in --mem-surface) has an ink to stroke with.
    document.documentElement.style.setProperty("--mem-surface", "#11131a");

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    const { settings } = capturedSigmaInstances[0];
    // Edges are 1 CSS px (0.6 shared-source) — sigma's default floor (1.7)
    // would bump them up.
    expect(settings.minEdgeThickness).toBe(0.5);
    expect(settings.itemSizesReference).toBe("positions");
    expect(settings.zoomToSizeRatioFunction(0.25)).toBe(0.25);

    // Drives the real drawRadialNodeLabel through the graph closure: the
    // drawer reads e1's graph position for the sector, so this throws if the
    // wiring doesn't reach the mounted graph.
    const order: string[] = [];
    const ctx = {
      font: "",
      fillStyle: "",
      strokeStyle: "",
      lineWidth: 0,
      lineJoin: "",
      globalAlpha: 1,
      textAlign: "",
      textBaseline: "",
      measureText: (text: string) => ({ width: text.length * 7 }),
      strokeText: vi.fn(() => order.push("stroke")),
      fillText: vi.fn(() => order.push("fill")),
    };
    settings.defaultDrawNodeLabel(
      ctx,
      { key: "e1", label: "Alice", size: 4, x: 10, y: 20 },
      { labelColor: { color: "#123456" } },
    );
    expect(ctx.fillText).toHaveBeenCalledWith("Alice", expect.any(Number), expect.any(Number));
    expect(ctx.font).toBe('12px "Instrument Sans", -apple-system, sans-serif');
    expect(ctx.fillStyle).toBe("#123456");
    // Ground-coloured halo under the name, so labels stay legible over
    // neighbouring nodes: the stroke lands before the fill.
    expect(ctx.strokeText).toHaveBeenCalledWith("Alice", expect.any(Number), expect.any(Number));
    expect(ctx.lineWidth).toBe(3);
    expect(ctx.strokeStyle).toBe("#11131a");
    expect(order).toEqual(["stroke", "fill"]);
    document.documentElement.style.removeProperty("--mem-surface");
  });

  it("renders the content controls and count line over the graph", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    openDisplayControls();
    for (const label of ["Pages", "Topics", "Memories"]) {
      expect(screen.getByRole("button", { name: label })).toBeInTheDocument();
    }
    expect(screen.getByRole("group", { name: "Show in graph" })).toBeInTheDocument();
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
    // Alice, Bob and Carol form one community of three, so the toolbar count
    // line reports the entities and the single region (artifact format).
    expect(screen.getByText("3 topics · 1 region")).toBeInTheDocument();
  });

  it("shows layer and camera explanations on focus without adding chrome", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    openDisplayControls();
    const wikiPages = screen.getByRole("button", { name: "Pages" });
    fireEvent.focus(wikiPages);
    expect(screen.getByRole("tooltip")).toHaveTextContent(
      "Knowledge written from your memories, with links to its sources.",
    );
    expect(wikiPages).toHaveAttribute("aria-describedby");
    fireEvent.keyDown(wikiPages, { key: "Escape" });
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();

    const instance = capturedSigmaInstances[0];
    const zoomIn = screen.getByRole("button", { name: "Zoom in" });
    fireEvent.click(zoomIn);
    expect(instance.camera.animate).toHaveBeenLastCalledWith(
      expect.objectContaining({ ratio: 0.8 }),
      { duration: 180 },
    );
    const zoomOut = screen.getByRole("button", { name: "Zoom out" });
    fireEvent.focus(zoomOut);
    expect(screen.getByRole("tooltip")).toHaveTextContent("Zoom out");
  });

  it("refreshes on enterNode and again on leaveNode", async () => {
    // A drawn node needs an edge now that degree-0 nodes are hidden, so this
    // interacts with the connected pair rather than a lone entity.
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const refreshSpy = vi.spyOn(instance, "refresh");

    instance.handlers.get("enterNode")?.({ node: "e1" });
    expect(refreshSpy).toHaveBeenCalledTimes(1);

    instance.handlers.get("leaveNode")?.({});
    expect(refreshSpy).toHaveBeenCalledTimes(2);
  });

  it("releases fx/fy for every node on mouseup, pinned or not", async () => {
    // Every component is live now (see atlas.ts's groupCenterForce): its own
    // anchor holds it at its shelf slot, so mouseup no longer has to leave a
    // shelved node pinned to keep the shelf out of the core — it always
    // clears fx/fy, the same as a core drag always did.
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const mouseCaptor = instance.getMouseCaptor();
    const sim = (window as any).__ATLAS_SIM;
    const pinned = sim.nodes().find((n: { id: string }) => n.id === "e1");
    pinned.fx = pinned.x;
    pinned.fy = pinned.y;

    instance.handlers.get("downNode")?.({ node: "e1" });
    mouseCaptor.handlers.get("mousemovebody")?.(dragEvent(300, 300));
    mouseCaptor.handlers.get("mouseup")?.({});
    expect(pinned.fx).toBeNull();
    expect(pinned.fy).toBeNull();

    const free = sim.nodes().find((n: { id: string }) => n.id === "e2");
    instance.handlers.get("downNode")?.({ node: "e2" });
    mouseCaptor.handlers.get("mousemovebody")?.(dragEvent(120, 120));
    mouseCaptor.handlers.get("mouseup")?.({});
    expect(free.fx).toBeNull();
    expect(free.fy).toBeNull();
  });

  it("locks hover while a drag is live — enter/leave neither repaint nor flip the cursor until release", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const container = instance.container as HTMLElement;
    const mouseCaptor = instance.getMouseCaptor();

    instance.handlers.get("downNode")?.({ node: "e1" });
    expect(container.style.cursor).toBe("grabbing");

    const refreshSpy = vi.spyOn(instance, "refresh");
    instance.handlers.get("enterNode")?.({ node: "e2" });
    instance.handlers.get("leaveNode")?.({});
    expect(refreshSpy).not.toHaveBeenCalled();
    expect(container.style.cursor).toBe("grabbing");

    mouseCaptor.handlers.get("mouseup")?.({});
    // Hover re-arms the moment the drag ends.
    instance.handlers.get("enterNode")?.({ node: "e2" });
    expect(container.style.cursor).toBe("pointer");
  });

  it("applies every wheel delta directly to the camera — no animated stepped zoom", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const mouseCaptor = instance.getMouseCaptor();
    const preventSigmaDefault = vi.fn();

    // The mount zoom-out already called setState once; count from here.
    instance.camera.setState.mockClear();
    instance.camera.ratio = 1;
    mouseCaptor.handlers.get("wheel")?.({
      x: 100,
      y: 50,
      delta: 1,
      preventSigmaDefault,
      original: { deltaY: -120, deltaMode: 0, ctrlKey: false },
    });

    // Sigma's own eased-lurch handler must be suppressed...
    expect(preventSigmaDefault).toHaveBeenCalled();
    // ...and the camera set synchronously with d3-zoom's delta scale:
    // ratio 1 * 2^(-120 * 0.002) — zoomed toward the cursor.
    expect(instance.getViewportZoomedState).toHaveBeenCalledWith(
      { x: 100, y: 50 },
      Math.pow(2, -120 * 0.002),
    );
    expect(instance.camera.setState).toHaveBeenCalledWith({
      x: 100,
      y: 50,
      ratio: Math.pow(2, -120 * 0.002),
    });
  });

  it("suppresses onNodeClick when clickNode follows a moved drag", async () => {
    // A drawn node needs an edge now that degree-0 nodes are hidden, so this
    // interacts with the connected pair rather than a lone entity.
    mockConnectedPair();
    const onNodeClick = vi.fn();

    renderWithQuery(<AtlasView onNodeClick={onNodeClick} />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const mouseCaptor = instance.getMouseCaptor();

    instance.handlers.get("downNode")?.({ node: "e1" });
    mouseCaptor.handlers.get("mousemovebody")?.({
      x: 10,
      y: 10,
      preventSigmaDefault: () => {},
      original: { preventDefault: () => {}, stopPropagation: () => {} },
    });
    mouseCaptor.handlers.get("mouseup")?.({});
    instance.handlers.get("clickNode")?.({ node: "e1" });

    expect(onNodeClick).not.toHaveBeenCalled();
  });

  it("opens an inspector before navigating through Open details", async () => {
    // A drawn node needs an edge now that degree-0 nodes are hidden, so this
    // interacts with the connected pair rather than a lone entity.
    mockConnectedPair();
    const onNodeClick = vi.fn();

    renderWithQuery(<AtlasView onNodeClick={onNodeClick} />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    act(() => capturedSigmaInstances[0].handlers.get("clickNode")?.({ node: "e1" }));
    expect(onNodeClick).not.toHaveBeenCalled();
    fireEvent.click(await screen.findByRole("button", { name: "Open details" }));

    expect(onNodeClick).toHaveBeenCalledWith({ kind: "entity", id: "e1" });
  });

  it("keeps the Display menu to layers and map switches, without a topic-type filter", async () => {
    mockConnectedPair();
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    openDisplayControls();
    expect(screen.queryByRole("button", { name: "Filter topic types" })).not.toBeInTheDocument();
  });

  it("mounts the map when the things' read lands after the graph's and adds nothing (UX-CHAT-5)", async () => {
    mockConnectedPair();
    let release: (things: ThingNightPoints[]) => void = () => {};
    vi.mocked(listThingNightPoints).mockReturnValue(new Promise((resolve) => { release = resolve; }));
    renderWithQuery(<AtlasView />);
    // The graph is in; the things are not, so the map is still loading.
    await waitFor(() => expect(mockGetKnowledgeGraph).toHaveBeenCalled());
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)); });
    expect(capturedSigmaInstances).toHaveLength(0);
    // No thing has points: the model is unchanged, and the map still mounts.
    await act(async () => { release([]); });
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
  });

  it("picks a thing found by search and offers its three zoom stops (UX-CHAT-5)", async () => {
    mockConnectedPair();
    // n2 is also about Alice, so the thing has a neighbourhood.
    mockMemories([], [{ memory_id: "n2", entity_id: "e1" }]);
    vi.mocked(listThingNightPoints).mockResolvedValue([{
      thing_id: "t1",
      title: "Site redesign",
      spaces: [],
      points: [
        { memory_id: "n1", title: "Tagline settled", decided: true, created_at: 10 },
        { memory_id: "n2", title: "Pricing page open", decided: false, created_at: 20 },
      ],
    }]);
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    expect(screen.queryByRole("group", { name: "Zoom to" })).not.toBeInTheDocument();
    const search = screen.getByRole("combobox", { name: "Filter nodes" });
    fireEvent.focus(search);
    fireEvent.change(search, { target: { value: "Site" } });
    fireEvent.click(screen.getByRole("option", { name: "Site redesign" }));
    const stops = await screen.findByRole("group", { name: "Zoom to" });
    expect(within(stops).getAllByRole("button").map((button) => button.textContent)).toEqual(["This", "Nearby", "All"]);
    expect(within(stops).getByRole("button", { name: "This" })).toHaveAttribute("aria-pressed", "true");
    const moves = instance.camera.setState.mock.calls.length + instance.camera.animate.mock.calls.length;
    fireEvent.click(within(stops).getByRole("button", { name: "Nearby" }));
    expect(within(stops).getByRole("button", { name: "Nearby" })).toHaveAttribute("aria-pressed", "true");
    expect(within(stops).getByRole("button", { name: "This" })).toHaveAttribute("aria-pressed", "false");
    expect(instance.camera.setState.mock.calls.length + instance.camera.animate.mock.calls.length).toBeGreaterThan(moves);
    // Back to the map: the stops go with the selection, and the camera is
    // seen going back while the points fly home (Fable's design).
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("group", { name: "Zoom to" })).not.toBeInTheDocument());
    expect(instance.camera.animate).toHaveBeenLastCalledWith(expect.any(Object), { duration: 450, easing: "quadraticInOut" });
  });

  describe("last night (UX-GRAPH-5, UX-GRAPH-6)", () => {
    const tonight = () => {
      const night = new Date();
      night.setHours(3, 0, 0, 0);
      return Math.floor(night.getTime() / 1000);
    };
    const steeped = () => {
      mockConnectedPair();
      mockMemories([], [{ memory_id: "n1", entity_id: "e1" }]);
      vi.mocked(listThingNightPoints).mockResolvedValue([{
        thing_id: "t1",
        title: "Site redesign",
        spaces: [],
        points: [
          { memory_id: "n1", title: "Tagline settled", decided: true, created_at: 10 },
          { memory_id: "n2", title: "Pricing page open", decided: false, created_at: 20 },
        ],
        last_night: { at: tonight(), written: ["n1", "n2"], linked: [{ memory_id: "n1", entity_id: "e1" }] },
      }]);
    };

    it("says what last night did in one line that plays Replay, then Undo", async () => {
      steeped();
      renderWithQuery(<AtlasView />);
      const line = await screen.findByTestId("atlas-night-line");
      expect(line.querySelector(".atlas-night-line-full")).toHaveTextContent("Last night: 2 points written, 1 connected");
      expect(within(line).getByRole("button", { name: "Replay last night" })).toBeInTheDocument();
      vi.mocked(undoNights).mockResolvedValue({ things: 1, points: 2 });
      fireEvent.click(within(line).getByRole("button", { name: "Undo" }));
      await waitFor(() => expect(undoNights).toHaveBeenCalledTimes(1));
      const midnight = new Date();
      midnight.setHours(0, 0, 0, 0);
      expect(vi.mocked(undoNights).mock.calls[0]![0]).toBe(Math.floor(midnight.getTime() / 1000));
      // Gone at once after Undo.
      await waitFor(() => expect(screen.queryByTestId("atlas-night-line")).not.toBeInTheDocument());
    });

    it("tells of the pass over old memories in the night's place, and Undo takes it all back (UX-GRAPH-7)", async () => {
      mockConnectedPair();
      vi.mocked(listThingNightPoints).mockResolvedValue([]);
      const pass = { at: Math.floor(Date.now() / 1000) - 3_600, merged: 12, updated: 3, expired: 582, confirmed: 137, filed: 73 };
      vi.mocked(getOldMemoryPass).mockResolvedValue(pass);
      renderWithQuery(<AtlasView />);
      const line = await screen.findByTestId("atlas-old-pass-line");
      expect(line.querySelector(".atlas-night-line-full")).toHaveTextContent("Tidied old memories: 12 merged, 3 updated");
      expect(within(line).queryByRole("button", { name: "Replay last night" })).not.toBeInTheDocument();
      vi.mocked(undoOldMemoryPass).mockResolvedValue(pass);
      vi.mocked(getOldMemoryPass).mockResolvedValue(null);
      fireEvent.click(within(line).getByRole("button", { name: "Undo" }));
      await waitFor(() => expect(undoOldMemoryPass).toHaveBeenCalledTimes(1));
      await waitFor(() => expect(screen.queryByTestId("atlas-old-pass-line")).not.toBeInTheDocument());
    });

    it("says nothing of a pass over old memories that ran days ago", async () => {
      mockConnectedPair();
      vi.mocked(listThingNightPoints).mockResolvedValue([]);
      vi.mocked(getOldMemoryPass).mockResolvedValue({ at: Math.floor(Date.now() / 1000) - 3 * 86_400, merged: 12, updated: 3, expired: 0, confirmed: 0, filed: 0 });
      renderWithQuery(<AtlasView />);
      await waitFor(() => expect(getOldMemoryPass).toHaveBeenCalled());
      await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
      expect(screen.queryByTestId("atlas-old-pass-line")).not.toBeInTheDocument();
    });

    it("has no line when the newest night was not today", async () => {
      mockConnectedPair();
      vi.mocked(listThingNightPoints).mockResolvedValue([{
        thing_id: "t1",
        title: "Site redesign",
        spaces: [],
        points: [{ memory_id: "n1", title: "Tagline settled", decided: true, created_at: 10 }],
        last_night: { at: tonight() - 2 * 86_400, written: ["n1"], linked: [] },
      }]);
      renderWithQuery(<AtlasView />);
      await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
      expect(screen.queryByTestId("atlas-night-line")).not.toBeInTheDocument();
    });

    it("plays only on a press, says so, and Skip or Esc ends it with the camera going back", async () => {
      steeped();
      renderWithQuery(<AtlasView />);
      const line = await screen.findByTestId("atlas-night-line");
      const instance = capturedSigmaInstances[0];
      fireEvent.click(within(line).getByRole("button", { name: "Replay last night" }));
      const playing = await screen.findByRole("status");
      expect(playing).toHaveTextContent("Replaying last night");
      // The picked thing's zoom stops stay away while it plays.
      expect(screen.queryByRole("group", { name: "Zoom to" })).not.toBeInTheDocument();
      fireEvent.click(within(playing).getByRole("button", { name: "Skip" }));
      await waitFor(() => expect(screen.getByTestId("atlas-night-line")).toHaveTextContent("Last night"));
      expect(screen.queryByText("Replaying last night")).not.toBeInTheDocument();
      fireEvent.click(within(screen.getByTestId("atlas-night-line")).getByRole("button", { name: "Replay last night" }));
      await screen.findByText("Replaying last night");
      fireEvent.keyDown(window, { key: "Escape" });
      await waitFor(() => expect(screen.queryByText("Replaying last night")).not.toBeInTheDocument());
      expect(instance.camera.animate).toHaveBeenCalled();
    });

    it("starts by itself only for home's Replay press, and once per press", async () => {
      steeped();
      const { unmount } = renderWithQuery(<AtlasView replay={4242} />);
      expect(await screen.findByText("Replaying last night", {}, { timeout: 2_000 })).toBeInTheDocument();
      unmount();
      capturedSigmaInstances.length = 0;
      renderWithQuery(<AtlasView replay={4242} />);
      await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
      await new Promise((resolve) => setTimeout(resolve, 400));
      expect(screen.queryByText("Replaying last night")).not.toBeInTheDocument();
    });
  });

  it("keeps a thing's points off the map until it is picked, and arrives at it from its page (UX-CHAT-5)", async () => {
    mockConnectedPair();
    vi.mocked(listThingNightPoints).mockResolvedValue([{
      thing_id: "t1",
      title: "Site redesign",
      spaces: [],
      points: [{ memory_id: "n1", title: "Tagline settled", decided: true, created_at: 10 }],
    }]);
    const { unmount } = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const rest = capturedSigmaInstances[0];
    const point = rest.graph.nodes().find((id: string) => rest.graph.getNodeAttribute(id, "night") === true);
    expect(point).toBeDefined();
    expect(rest.settings.nodeReducer!(point, rest.graph.getNodeAttributes(point)).hidden).toBe(true);
    unmount();
    // From the thing's page: the map opens on it, at 這件事, its points lit.
    renderWithQuery(<AtlasView focusThingId="t1" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(2));
    const stops = await screen.findByRole("group", { name: "Zoom to" });
    expect(within(stops).getByRole("button", { name: "This" })).toHaveAttribute("aria-pressed", "true");
    const arrived = capturedSigmaInstances[1];
    expect(arrived.settings.nodeReducer!(point, arrived.graph.getNodeAttributes(point)).hidden).not.toBe(true);
  });

  it("shows every active thing's points with the Working on switch, and keeps the choice (UX-CHAT-5)", async () => {
    mockConnectedPair();
    vi.mocked(listThingNightPoints).mockResolvedValue([{
      thing_id: "t1",
      title: "Site redesign",
      spaces: [],
      points: [{ memory_id: "n1", title: "Tagline settled", decided: true, created_at: 10 }],
    }]);
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const { settings, graph } = capturedSigmaInstances[0];
    const point = graph.nodes().find((id: string) => graph.getNodeAttribute(id, "night") === true);
    expect(settings.nodeReducer!(point, graph.getNodeAttributes(point)).hidden).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Display" }));
    const working = await screen.findByRole("button", { name: "Working on" });
    expect(working).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(working);
    expect(working).toHaveAttribute("aria-pressed", "true");
    expect(settings.nodeReducer!(point, graph.getNodeAttributes(point)).hidden).not.toBe(true);
    expect(window.localStorage.getItem(WORKING_STORAGE_KEY)).toBe("true");
    fireEvent.click(working);
    expect(settings.nodeReducer!(point, graph.getNodeAttributes(point)).hidden).toBe(true);
  });

  it("keeps a quiet thing's points with no topic off the open map and out of Working on, and shows them when it is picked (UX-CHAT-5)", async () => {
    mockConnectedPair();
    vi.mocked(listThingNightPoints).mockResolvedValue([{
      thing_id: "t1",
      title: "Site redesign",
      spaces: [],
      quiet: true,
      points: [{ memory_id: "n1", title: "Tagline settled", decided: true, created_at: 10 }],
    }]);
    const { unmount } = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const { settings, graph } = capturedSigmaInstances[0];
    const point = graph.nodes().find((id: string) => graph.getNodeAttribute(id, "night") === true);
    expect(point).toBeDefined();
    expect(settings.nodeReducer!(point, graph.getNodeAttributes(point)).hidden).toBe(true);
    // Only a quiet thing on the map: no switch to offer, and a stored choice
    // to show active things does not show it.
    fireEvent.click(screen.getByRole("button", { name: "Display" }));
    expect(screen.queryByRole("button", { name: "Working on" })).toBeNull();
    unmount();
    window.localStorage.setItem(WORKING_STORAGE_KEY, "true");
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(2));
    const working = capturedSigmaInstances[1];
    expect(working.settings.nodeReducer!(point, working.graph.getNodeAttributes(point)).hidden).toBe(true);
    window.localStorage.removeItem(WORKING_STORAGE_KEY);
    cleanup();
    renderWithQuery(<AtlasView focusThingId="t1" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(3));
    await screen.findByRole("group", { name: "Zoom to" });
    const arrived = capturedSigmaInstances[2];
    expect(arrived.settings.nodeReducer!(point, arrived.graph.getNodeAttributes(point)).hidden).not.toBe(true);
  });

  it.each([
    ["with", true],
    ["from a map kept before the record, without", false],
  ])("moves a thing kept apart next to its topic once, when its points first link, %s a record of things apart (UX-CHAT-5)", async (_name, keepRecord) => {
    mockConnectedPair();
    vi.mocked(listThingNightPoints).mockResolvedValue([{
      thing_id: "t1",
      title: "Site redesign",
      spaces: [],
      points: [{ memory_id: "n1", title: "Tagline settled", decided: true, created_at: 10 }],
    }]);
    const at = (id: string) => [latestGraph().getNodeAttribute(id, "x") as number, latestGraph().getNodeAttribute(id, "y") as number];
    const apart = () => JSON.parse(window.localStorage.getItem(THINGS_APART_STORAGE_KEY) ?? "[]") as string[];
    const fromAlice = () => {
      const [tx, ty] = at("thing:t1");
      const [ax, ay] = at("e1");
      return Math.hypot(tx - ax, ty - ay);
    };

    // Nothing to link to yet: the thing sits apart from the map.
    const first = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const before = fromAlice();
    expect(apart()).toEqual(["thing:t1"]);
    first.unmount();
    cleanup();
    if (!keepRecord) window.localStorage.removeItem(THINGS_APART_STORAGE_KEY);

    // Its point now links to Alice: the thing moves next to her, once.
    mockMemories([], [{ memory_id: "n1", entity_id: "e1" }]);
    const second = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(2));
    const moved = at("thing:t1");
    expect(fromAlice()).toBeLessThan(before / 2);
    expect(apart()).toEqual([]);
    second.unmount();
    cleanup();

    // From then on it keeps that spot.
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(3));
    expect(at("thing:t1")[0]).toBeCloseTo(moved[0], 1);
    expect(at("thing:t1")[1]).toBeCloseTo(moved[1], 1);
  });

  it("flies a picked thing's linked points out beside their topics, and keeps the rest in its frame (UX-CHAT-5)", async () => {
    vi.stubGlobal("matchMedia", vi.fn().mockReturnValue({ matches: true } as MediaQueryList));
    mockConnectedPair();
    mockMemories([], [{ memory_id: "n1", entity_id: "e1" }]);
    vi.mocked(listThingNightPoints).mockResolvedValue([{
      thing_id: "t1",
      title: "Site redesign",
      spaces: [],
      points: [
        { memory_id: "n1", title: "Tagline settled", decided: true, created_at: 10 },
        { memory_id: "n2", title: "Pick a launch week", decided: false, created_at: 11 },
      ],
    }]);
    renderWithQuery(<AtlasView focusThingId="t1" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    await screen.findByRole("group", { name: "Zoom to" });
    const graph = latestGraph();
    const at = (id: string) => [graph.getNodeAttribute(id, "x") as number, graph.getNodeAttribute(id, "y") as number];
    const apart = (a: string, b: string) => Math.hypot(at(a)[0] - at(b)[0], at(a)[1] - at(b)[1]);
    const linked = graph.nodes().find((id: string) => graph.getNodeAttribute(id, "night") === true && graph.hasEdge(id, "e1"))!;
    const loose = graph.nodes().find((id: string) => graph.getNodeAttribute(id, "night") === true && id !== linked)!;
    // The linked point sits right by Alice, nearer her than its thing.
    await waitFor(() => expect(graph.getNodeAttribute(linked, "fly")).toBe(1));
    expect(apart(linked, "e1")).toBeLessThan(apart("thing:t1", "e1") / 2);
    expect(apart(linked, "e1")).toBeLessThan(20);
    // The point with no topic stays in the thing's frame.
    expect(graph.getNodeAttribute(loose, "fly")).toBeUndefined();
    expect(apart(loose, "thing:t1")).toBeLessThan(apart(loose, "e1"));
  });

  it("gives a picked thing's points no forced labels at 全部 (UX-CHAT-5)", async () => {
    mockConnectedPair();
    mockMemories([], [{ memory_id: "n2", entity_id: "e1" }]);
    vi.mocked(listThingNightPoints).mockResolvedValue([{
      thing_id: "t1",
      title: "Site redesign",
      spaces: [],
      points: [
        { memory_id: "n1", title: "Tagline settled after the long review", decided: true, created_at: 10 },
        { memory_id: "n2", title: "Pricing page open", decided: false, created_at: 20 },
      ],
    }]);
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const { settings, graph } = capturedSigmaInstances[0];
    const search = screen.getByRole("combobox", { name: "Filter nodes" });
    fireEvent.focus(search);
    fireEvent.change(search, { target: { value: "Site" } });
    fireEvent.click(screen.getByRole("option", { name: "Site redesign" }));
    const stops = await screen.findByRole("group", { name: "Zoom to" });
    fireEvent.click(within(stops).getByRole("button", { name: "All" }));
    const point = graph.nodes().find((id: string) => graph.getNodeAttribute(id, "night") === true && String(graph.getNodeAttribute(id, "label")).startsWith("Tagline"));
    expect(point).toBeDefined();
    const ctx = {
      font: "", fillStyle: "", strokeStyle: "", lineWidth: 0, lineJoin: "", globalAlpha: 1, textAlign: "", textBaseline: "",
      measureText: (text: string) => ({ width: text.length * 7 }),
      fillText: vi.fn(), strokeText: vi.fn(), save: vi.fn(), restore: vi.fn(),
    };
    settings.defaultDrawNodeLabel(ctx, { key: point, label: graph.getNodeAttribute(point, "label"), x: 10, y: 10, size: 4 }, { labelSize: 12, labelFont: "sans", labelWeight: "normal", labelColor: { color: "#000" } });
    settings.defaultDrawNodeHover(ctx, { key: point, label: graph.getNodeAttribute(point, "label"), x: 10, y: 10, size: 4 }, { labelSize: 12, labelFont: "sans", labelWeight: "normal", labelColor: { color: "#000" } });
    expect(ctx.fillText).not.toHaveBeenCalled();
  });

  it("gives a point a short title zoomed in and none zoomed out; hover or a click shows its sentence instead (UX-CHAT-5)", async () => {
    mockConnectedPair();
    vi.mocked(listThingNightPoints).mockResolvedValue([{
      thing_id: "t1",
      title: "Site redesign",
      spaces: [],
      points: [{ memory_id: "n1", title: "Tagline settled after the long review with the whole team", decided: true, created_at: 10 }],
    }]);
    window.localStorage.setItem(WORKING_STORAGE_KEY, "true");
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const { settings, graph } = instance;
    const point = graph.nodes().find((id: string) => graph.getNodeAttribute(id, "night") === true);
    expect(point).toBeDefined();
    const ctx = {
      font: "", fillStyle: "", strokeStyle: "", lineWidth: 0, lineJoin: "", globalAlpha: 1, textAlign: "", textBaseline: "",
      measureText: (text: string) => ({ width: text.length * 7 }),
      fillText: vi.fn(), strokeText: vi.fn(), save: vi.fn(), restore: vi.fn(),
    };
    const drawLabel = () => {
      // A fresh frame: last frame's label boxes are let go.
      instance.handlers.get("beforeRender")?.({});
      ctx.fillText.mockClear();
      const shown = settings.nodeReducer!(point, graph.getNodeAttributes(point));
      settings.defaultDrawNodeLabel(ctx, { key: point, label: shown.label, x: 10, y: 10, size: 4 }, { labelSize: 12, labelFont: "sans", labelWeight: "normal", labelColor: { color: "#000" } });
      return ctx.fillText.mock.calls.map((call: unknown[]) => String(call[0]));
    };
    // Zoomed out: the point carries no words.
    expect(drawLabel()).toEqual([]);
    // Zoomed in: a short title, offered to every point.
    zoomTo(0.2);
    expect(settings.nodeReducer!(point, graph.getNodeAttributes(point)).forceLabel).toBe(true);
    const [title] = drawLabel();
    expect(title).toMatch(/^Tagline .*…$/u);
    expect(title!.length).toBeLessThan(25);
    // Under the pointer the whole sentence comes up (the overlay paints it).
    instance.handlers.get("enterNode")!({ node: point });
    expect(drawLabel()).toEqual([]);
    instance.handlers.get("leaveNode")!({ node: point });
    expect(drawLabel()).toEqual([title]);
    // A click pins it open, without opening the inspector; again unpins it.
    instance.handlers.get("clickNode")!({ node: point });
    expect(drawLabel()).toEqual([]);
    expect(screen.queryByRole("heading", { name: /Tagline/ })).not.toBeInTheDocument();
    instance.handlers.get("clickNode")!({ node: point });
    expect(drawLabel()).toEqual([title]);
  });

  it("offers no 附近 for a thing whose points link to nothing (UX-CHAT-5)", async () => {
    mockConnectedPair();
    vi.mocked(listThingNightPoints).mockResolvedValue([{
      thing_id: "t1",
      title: "Site redesign",
      spaces: [],
      points: [{ memory_id: "n1", title: "Tagline settled", decided: true, created_at: 10 }],
    }]);
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const search = screen.getByRole("combobox", { name: "Filter nodes" });
    fireEvent.focus(search);
    fireEvent.change(search, { target: { value: "Site" } });
    fireEvent.click(screen.getByRole("option", { name: "Site redesign" }));
    const stops = await screen.findByRole("group", { name: "Zoom to" });
    // Nearby would frame exactly what This does.
    expect(within(stops).getAllByRole("button").map((button) => button.textContent)).toEqual(["This", "All"]);
  });

  it("replaces an in-flight camera animation when returning to the map", async () => {
    mockConnectedPair();
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    act(() => instance.handlers.get("clickNode")?.({ node: "e1" }));
    instance.camera.isAnimated.mockReturnValue(true);
    fireEvent.click(screen.getAllByRole("button", { name: "Return to full map" })[0]);
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Filter nodes" })).toHaveFocus());
    expect(instance.camera.animate).toHaveBeenLastCalledWith(
      { x: instance.camera.x, y: instance.camera.y, ratio: instance.camera.ratio, angle: instance.camera.angle }, { duration: 1 },
    );
  });

  // A hub connected to two neighbors — enough to prove drag-follow moves a
  // neighbor, without pulling in the whole buildGraphModel relation-shape test
  // surface (that's model.test.ts's job). Three nodes, not two, because the
  // map only draws components of at least MIN_COMPONENT_SIZE (model.ts): a
  // bare pair is a crumb and goes behind the hidden chip.
  function mockConnectedPair() {
    const entities = [
      makeEntity({ id: "e1", name: "Alice" }),
      makeEntity({ id: "e2", name: "Bob" }),
      makeEntity({ id: "e3", name: "Carol" }),
    ];
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => {
      if (id === "e1") {
        return {
          entity: entities[0],
          observations: [],
          relations: [
            {
              id: "rel-1",
              relation_type: "knows",
              direction: "outgoing" as const,
              entity_id: "e2",
              entity_name: "Bob",
              entity_type: "person",
              source_agent: null,
              created_at: Math.floor(Date.now() / 1000),
            },
            {
              id: "rel-2",
              relation_type: "knows",
              direction: "outgoing" as const,
              entity_id: "e3",
              entity_name: "Carol",
              entity_type: "person",
              source_agent: null,
              created_at: Math.floor(Date.now() / 1000),
            },
          ],
        };
      }
      return { entity: entities.find((e) => e.id === id)!, observations: [], relations: [] };
    });
    return entities;
  }

  // The connected pair plus one memory linked to Alice — the memory is a
  // drawn node in its own right (id "mem:m1") with an edge to the entity.
  function mockConnectedPairWithMemory() {
    const entities = mockConnectedPair();
    mockMemories(
      [makeMemory({ source_id: "m1", title: "A decision I made", memory_type: "decision" })],
      [{ memory_id: "m1", entity_id: "e1" }],
    );
    return entities;
  }

  // Same connected trio plus a fourth, unrelated entity — degree 0, so it is
  // never drawn and never joins the sim (see atlas.ts's createAtlasSimulation).
  /** A five-node star around Alice plus one unconnected entity. Five is
   *  MIN_COMPONENT_SIZE: the star is a real component the map draws, so the
   *  lone "Isolate" is genuinely small beside it and gets hidden. Names avoid
   *  the letter "e" apart from Alice and Isolate, which the search tests
   *  match on. */
  function mockConnectedPairWithIsolate() {
    const entities = [
      makeEntity({ id: "e1", name: "Alice" }),
      makeEntity({ id: "e2", name: "Bob" }),
      makeEntity({ id: "e3", name: "Carol" }),
      makeEntity({ id: "e4", name: "Isolate" }),
      makeEntity({ id: "e5", name: "Ravi" }),
      makeEntity({ id: "e6", name: "Hugo" }),
    ];
    const spoke = (id: string, target: string, name: string) => ({
      id,
      relation_type: "knows",
      direction: "outgoing" as const,
      entity_id: target,
      entity_name: name,
      entity_type: "person",
      source_agent: null,
      created_at: Math.floor(Date.now() / 1000),
    });
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => {
      if (id === "e1") {
        return {
          entity: entities[0],
          observations: [],
          relations: [
            spoke("rel-1", "e2", "Bob"),
            spoke("rel-2", "e3", "Carol"),
            spoke("rel-3", "e5", "Ravi"),
            spoke("rel-4", "e6", "Hugo"),
          ],
        };
      }
      return { entity: entities.find((e) => e.id === id)!, observations: [], relations: [] };
    });
    return entities;
  }

  const dragEvent = (x: number, y: number) => ({
    x,
    y,
    preventSigmaDefault: () => {},
    original: { preventDefault: () => {}, stopPropagation: () => {} },
  });

  it("frames the opening network and replaces a pending search animation with an explicit fit", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const opening = instance.camera.setState.mock.calls[0][0];
    // Centred on the network, nudged down by half the difference between the
    // toolbar's band at the top and the controls' at the bottom (UX-CHAT-5).
    const unit = Math.min(mockDimensions.width, mockDimensions.height);
    expect(opening.x).toBeCloseTo(0.42, 9);
    expect(opening.y).toBeCloseTo(0.24 + ((ATLAS_CONTROL_INSETS.top - ATLAS_CONTROL_INSETS.bottom) / 2) * opening.ratio / unit, 9);
    instance.camera.setState.mockImplementation((state: Record<string, number>) => Object.assign(instance.camera, state));
    instance.camera.isAnimated.mockReturnValue(true);
    fireEvent.click(screen.getByRole("button", { name: "Fit entire graph" }));
    const fitted = instance.camera.setState.mock.calls.at(-1)[0];
    expect(instance.camera.animate).toHaveBeenLastCalledWith(fitted, { duration: 1 });
    expect(screen.getByRole("button", { name: "Reset view" })).toBeVisible();
  });

  it("paints synchronously on every physics tick — the writeback drives sigma's refresh", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const sim = (window as any).__ATLAS_SIM;

    const refreshSpy = vi.spyOn(instance, "refresh");
    sim.tick(1);
    // One frame late (sigma's own event-scheduled render) is the round-8
    // drag-latency bug — the writeback must paint in the same frame.
    expect(refreshSpy).toHaveBeenCalled();
  });

  it("moves a connected non-dragged node as the reheated sim ticks", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const graph = instance.graph;
    const mouseCaptor = instance.getMouseCaptor();
    // d3-timer's automatic per-frame loop never fires on its own inside a
    // test — drive the DEV-only captured sim ref directly instead.
    // sim.tick() is synchronous and writes back to the graph (see atlas.ts's
    // createAtlasSimulation).
    const sim = (window as any).__ATLAS_SIM;
    const restartSpy = vi.spyOn(sim, "restart");

    const before = { x: graph.getNodeAttribute("e2", "x"), y: graph.getNodeAttribute("e2", "y") };

    instance.handlers.get("downNode")?.({ node: "e1" });

    // downNode pins the pressed node and reheats the sim: alpha JUMPS to 0.3
    // (not just alphaTarget's 3%/tick ramp from the settled 0 — that ramp is
    // the round-7 "drag feels laggy" bug).
    expect(restartSpy).toHaveBeenCalledTimes(1);
    expect(sim.alphaTarget()).toBeCloseTo(0.3);
    expect(sim.alpha()).toBeCloseTo(0.3);

    mouseCaptor.handlers.get("mousemovebody")?.(dragEvent(200, 200));
    sim.tick(30);

    const after = { x: graph.getNodeAttribute("e2", "x"), y: graph.getNodeAttribute("e2", "y") };
    expect(after).not.toEqual(before);
  });

  it("stops the sim (skipping the decay tail) on mouseup under prefers-reduced-motion, without gating the dragged node's own instant response", async () => {
    const matchMediaMock = vi.fn().mockReturnValue({ matches: true } as MediaQueryList);
    vi.stubGlobal("matchMedia", matchMediaMock);
    try {
      mockConnectedPair();

      renderWithQuery(<AtlasView />);
      await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
      const instance = capturedSigmaInstances[0];
      const graph = instance.graph;
      const mouseCaptor = instance.getMouseCaptor();
      const sim = (window as any).__ATLAS_SIM;
      const stopSpy = vi.spyOn(sim, "stop");
      const settleSpy = vi.spyOn(sim, "settleShelf");

      const before = { x: graph.getNodeAttribute("e1", "x"), y: graph.getNodeAttribute("e1", "y") };

      instance.handlers.get("downNode")?.({ node: "e1" });
      mouseCaptor.handlers.get("mousemovebody")?.(dragEvent(200, 200));

      // Drag-follow is direct manipulation, not an animation — the dragged
      // node's own position updates instantly regardless of reduced motion.
      const afterDrag = { x: graph.getNodeAttribute("e1", "x"), y: graph.getNodeAttribute("e1", "y") };
      expect(afterDrag).not.toEqual(before);

      mouseCaptor.handlers.get("mouseup")?.({});

      expect(matchMediaMock).toHaveBeenCalledWith("(prefers-reduced-motion: reduce)");
      expect(stopSpy).toHaveBeenCalledTimes(1);
      // Stopping outright skips the tail that walks a released shelf component
      // back onto its slot, so the same correction has to be applied in one
      // step here or the component stays where the drag left it.
      expect(settleSpy).toHaveBeenCalledTimes(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  /** The node reducer's verdict on one node of the latest renderer. */
  const hiddenNow = (id: string) => {
    const instance = capturedSigmaInstances[capturedSigmaInstances.length - 1];
    return instance.settings.nodeReducer!(id, instance.graph.getNodeAttributes(id)).hidden === true;
  };
  /** Zoom the latest renderer in to `ratio` of the opening view. */
  const zoomTo = (ratio: number) => {
    const instance = capturedSigmaInstances[capturedSigmaInstances.length - 1];
    const onCamera = instance.camera.on.mock.calls.find((call: unknown[]) => call[0] === "updated")?.[1] as (state: { ratio: number }) => void;
    onCamera({ ratio });
  };

  it("lays a degree-0 entity out with the map but keeps it out of sight until zoomed in", async () => {
    mockConnectedPairWithIsolate();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const graph = capturedSigmaInstances[0].graph;

    expect(graph.hasNode("e4")).toBe(true);
    expect(hiddenNow("e4")).toBe(true);
    expect(hiddenNow("e1")).toBe(false);
    // No switch: zooming in is how the small groups come up.
    openDisplayControls();
    expect(screen.queryByRole("button", { name: /small groups/i })).not.toBeInTheDocument();
    zoomTo(0.5);
    expect(hiddenNow("e4")).toBe(false);
  });

  it("keeps a component below MIN_COMPONENT_SIZE out of sight at the opening view", async () => {
    // Round 3, section C, retuned in round 5: a bare pair off on its own is a
    // crumb — it carries no shape a reader can navigate by, and dozens of them
    // are what made the map read as confetti. It waits for the reader to
    // zoom in.
    mockStarWithSmallPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const graph = capturedSigmaInstances[0].graph;

    expect(graph.hasEdge("p1", "p2")).toBe(true);
    expect(hiddenNow("p1")).toBe(true);
    expect(hiddenNow("p2")).toBe(true);
    expect(hiddenNow("e1")).toBe(false);
    zoomTo(0.5);
    expect(hiddenNow("p1")).toBe(false);
    expect(hiddenNow("p2")).toBe(false);
  });

  /** A five-node star (the core) plus a two-node group that MIN_COMPONENT_SIZE
   *  keeps off the map by default. */
  function mockStarWithSmallPair() {
    const entities = [
      makeEntity({ id: "e1", name: "Alice" }),
      makeEntity({ id: "e2", name: "Bob" }),
      makeEntity({ id: "e3", name: "Carol" }),
      makeEntity({ id: "e4", name: "Dan" }),
      makeEntity({ id: "e5", name: "Elle" }),
      makeEntity({ id: "p1", name: "Pat" }),
      makeEntity({ id: "p2", name: "Quinn" }),
    ];
    const relation = (id: string, target: string, name: string) => ({
      id,
      relation_type: "knows",
      direction: "outgoing" as const,
      entity_id: target,
      entity_name: name,
      entity_type: "person",
      source_agent: null,
      created_at: Math.floor(Date.now() / 1000),
    });
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => ({
      entity: entities.find((e) => e.id === id)!,
      observations: [],
      relations:
        id === "e1"
          ? [
              relation("rel-1", "e2", "Bob"),
              relation("rel-2", "e3", "Carol"),
              relation("rel-3", "e4", "Dan"),
              relation("rel-4", "e5", "Elle"),
            ]
          : id === "p1"
            ? [relation("rel-5", "p2", "Quinn")]
            : [],
    }));
    return entities;
  }

  const latestGraph = () => capturedSigmaInstances[capturedSigmaInstances.length - 1].graph;

  it("keeps revealed small-group discs clear of the core without imposing a rectangular boundary", async () => {
    mockStarWithSmallPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const graph = latestGraph();
    expect(graph.hasNode("p1")).toBe(true);

    const x = (id: string) => graph.getNodeAttribute(id, "x") as number;
    const size = (id: string) => graph.getNodeAttribute(id, "size") as number;
    const core = ["e1", "e2", "e3", "e4", "e5"];
    const y = (id: string) => graph.getNodeAttribute(id, "y") as number;
    for (const island of ["p1", "p2"]) {
      for (const node of core) {
        expect(Math.hypot(x(island) - x(node), y(island) - y(node)))
          .toBeGreaterThan(size(island) + size(node));
      }
    }
  });

  /** A five-node star (the core) plus a four-node star that MIN_COMPONENT_SIZE
   *  keeps off the map by default. Unlike the pair above, the small star is
   *  big enough to earn a region of its own once it is drawn (MIN_REGION_SIZE
   *  is 3), and its hub outranks its leaves so the fallback climb gathers all
   *  four under one community instead of splitting them into singletons. */
  function mockStarWithSmallStar() {
    const entities = [
      makeEntity({ id: "e1", name: "Alice" }),
      makeEntity({ id: "e2", name: "Bob" }),
      makeEntity({ id: "e3", name: "Carol" }),
      makeEntity({ id: "e4", name: "Dan" }),
      makeEntity({ id: "e5", name: "Elle" }),
      makeEntity({ id: "s1", name: "Shelf Hub" }),
      makeEntity({ id: "s2", name: "Shelf Two" }),
      makeEntity({ id: "s3", name: "Shelf Three" }),
      makeEntity({ id: "s4", name: "Shelf Four" }),
    ];
    const relation = (id: string, target: string, name: string) => ({
      id,
      relation_type: "knows",
      direction: "outgoing" as const,
      entity_id: target,
      entity_name: name,
      entity_type: "person",
      source_agent: null,
      created_at: Math.floor(Date.now() / 1000),
    });
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => ({
      entity: entities.find((e) => e.id === id)!,
      observations: [],
      relations:
        id === "e1"
          ? [
              relation("rel-1", "e2", "Bob"),
              relation("rel-2", "e3", "Carol"),
              relation("rel-3", "e4", "Dan"),
              relation("rel-4", "e5", "Elle"),
            ]
          : id === "s1"
            ? [
                relation("rel-5", "s2", "Shelf Two"),
                relation("rel-6", "s3", "Shelf Three"),
                relation("rel-7", "s4", "Shelf Four"),
              ]
            : [],
    }));
    return entities;
  }

  it("names an island small group only once the view is zoomed in enough for the islands to come up solid", async () => {
    // Cartography-named regions: the R1 path, still behind the layout switch.
    useR1Layout();
    mockStarWithSmallStar();
    mockDimensions = { width: 2000, height: 1200 }; // the island sits out on the rim; keep it in view

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    fireEvent.click(displayControl("Regions"));

    const painter = recordingOverlayCtx();
    const originalGetContext = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = vi.fn(function (this: HTMLCanvasElement) {
      // This recorder observes name paints only; area geometry has its own tests.
      return this.dataset.testid === "atlas-region-names" ? painter.ctx : null;
    }) as any;
    try {
      // Paint a first frame through the recorder.
      capturedSigmaInstances[0].refresh();

      // At the opening view the island is dim and nameless: only the core's
      // own name is on the map.
      expect(painter.state.regionNames).toContain("Alice");
      expect(painter.state.regionNames).not.toContain("Shelf Hub");

      // Zoom in twice (camera ratio halves): the islands come up solid and
      // the small star earns its name. Its leader is its degree-3 hub.
      zoomTo(0.5);
      expect(painter.state.regionNames).toContain("Shelf Hub");
      expect(painter.state.regionNames).toContain("Alice");
    } finally {
      HTMLCanvasElement.prototype.getContext = originalGetContext;
    }
  });

  it("counts what is on the map at rest: a small group adds no topics or regions", async () => {
    mockStarWithSmallStar();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    // The small star is its own community in the full model, but it is out
    // of sight until zoomed in, so it is not counted.
    expect(screen.getByText("5 topics · 1 region")).toBeInTheDocument();
  });

  it("mounts community areas below sigma and names above it, and removes both on unmount", async () => {
    mockConnectedPair();

    const { unmount } = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    const container = capturedSigmaInstances[0].container as HTMLElement;
    const overlay = document.querySelector('canvas[data-testid="atlas-region-names"]');
    expect(overlay).toBeInTheDocument();
    // Appended AFTER the sigma mock ran, so it stacks above sigma's canvases.
    expect(overlay!.parentElement).toBe(container);
    expect(container.querySelectorAll("canvas")).toHaveLength(2);
    const areas = container.querySelector('canvas[data-testid="atlas-community-areas"]');
    expect(areas).toBe(container.firstChild);
    expect(overlay).toBe(container.lastChild);
    const renderer = capturedSigmaInstances[0];
    const listener = renderer.camera.on.mock.calls.find(([event]: [string]) => event === "updated")[1];
    const kill = vi.spyOn(renderer, "kill").mockImplementation(() => {
      expect(container.isConnected).toBe(true);
      expect(renderer.camera.off).toHaveBeenCalledWith("updated", listener);
    });

    unmount();
    expect(kill).toHaveBeenCalledOnce();
    // Query the DETACHED container, not the document: React unmount removes
    // the whole subtree from the document either way, so a document-level
    // query passes even if the cleanup leaks the canvas (mutation-proven).
    expect(container.querySelector('canvas[data-testid="atlas-region-names"]')).toBeNull();
    expect(container.querySelector('canvas[data-testid="atlas-community-areas"]')).toBeNull();
  });

  it("disposes the current renderer before mounting a replacement graph", async () => {
    mockPairWithPages();
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const current = capturedSigmaInstances[0];
    const kill = vi.spyOn(current, "kill").mockImplementation(() => { rendererLifecycle.push("kill"); });
    rendererLifecycle.length = 0;

    fireEvent.click(displayControl("Memories"));
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(2));

    expect(kill).toHaveBeenCalledOnce();
    expect(rendererLifecycle).toEqual(["kill", "construct"]);
  });

  it("repaints the place-name overlay on every sigma afterRender, names over the nodes", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    fireEvent.click(displayControl("Regions"));
    const instance = capturedSigmaInstances[0];

    const handler = instance.handlers.get("afterRender");
    expect(typeof handler).toBe("function");

    // jsdom's getContext("2d") is null (the mount-time paint no-ops on that);
    // hand the handler a recording ctx and re-fire it like a render would.
    const overlay = document.querySelector(
      'canvas[data-testid="atlas-region-names"]',
    ) as HTMLCanvasElement;
    // The overlay is appended AFTER sigma mounts so it stacks above sigma's
    // canvases — names sit on the map, never under the nodes.
    expect(overlay).toBeInTheDocument();
    const ctx = {
      strokeStyle: "",
      fillStyle: "",
      lineWidth: 0,
      lineJoin: "",
      lineCap: "",
      font: "",
      letterSpacing: "",
      textAlign: "",
      textBaseline: "",
      setTransform: vi.fn(),
      clearRect: vi.fn(),
      save: vi.fn(),
      restore: vi.fn(),
      beginPath: vi.fn(),
      closePath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      bezierCurveTo: vi.fn(),
      arc: vi.fn(),
      setLineDash: vi.fn(),
      stroke: vi.fn(),
      fill: vi.fn(),
      drawImage: vi.fn(),
      strokeText: vi.fn(),
      fillText: vi.fn(),
      measureText: vi.fn((text: string) => ({ width: text.length * 7 })),
    };
    const order: string[] = [];
    const overCtx = {
      ...ctx,
      setTransform: vi.fn(),
      clearRect: vi.fn(),
      arc: vi.fn(),
      fill: vi.fn(),
      strokeText: vi.fn(() => order.push("stroke")),
      fillText: vi.fn(() => order.push("fill")),
    };
    overlay.getContext = vi.fn().mockReturnValue(overCtx) as any;

    handler!({});

    // Sized to sigma's viewport and cleared before painting.
    expect(overlay.width).toBe(400);
    expect(overlay.height).toBe(600);
    expect(overCtx.clearRect).toHaveBeenCalledWith(0, 0, 400, 600);
    // One community of three, so exactly one place name — the label placer
    // keeps it because nothing else competes for the space — and its
    // ground-coloured halo is stroked before the fill. Text is ALL the 2D
    // layer paints: no discs, no washes, no outlines under the nodes.
    expect(overCtx.fillText).toHaveBeenCalledTimes(1);
    expect(overCtx.strokeText).toHaveBeenCalledTimes(1);
    expect(order).toEqual(["stroke", "fill"]);
    expect(overCtx.arc).not.toHaveBeenCalled();
    expect(overCtx.fill).not.toHaveBeenCalled();
    expect(overCtx.stroke).not.toHaveBeenCalled();
    expect(overCtx.drawImage).not.toHaveBeenCalled();
    expect(ctx.clearRect).not.toHaveBeenCalled();
  });

  // Two 3-cliques joined by one bridge (a1–b1). Peak-climbing puts each
  // triangle in its own community (a1/b1 are their own degree peaks — the
  // bridge neighbor ties at 3, never strictly higher), so 2 regions.
  function mockTwoTriangles() {
    const names: Record<string, string> = {
      a1: "Alice",
      a2: "Anna",
      a3: "Ada",
      b1: "Bob",
      b2: "Ben",
      b3: "Bea",
    };
    const entities = Object.entries(names).map(([id, name]) => makeEntity({ id, name }));
    const rel = (id: string, target: string) => ({
      id,
      relation_type: "knows",
      direction: "outgoing" as const,
      entity_id: target,
      entity_name: names[target],
      entity_type: "concept",
      source_agent: null,
      created_at: Math.floor(Date.now() / 1000),
    });
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => {
      const relations =
        id === "a1"
          ? [rel("r1", "a2"), rel("r2", "a3"), rel("rb", "b1")]
          : id === "a2"
            ? [rel("r3", "a3")]
            : id === "b1"
              ? [rel("r4", "b2"), rel("r5", "b3")]
              : id === "b2"
                ? [rel("r6", "b3")]
                : [];
      return { entity: entities.find((e) => e.id === id)!, observations: [], relations };
    });
  }

  it("shows the artifact count line — entities · regions — in the toolbar", async () => {
    // Cartography-named regions: the R1 path, still behind the layout switch.
    useR1Layout();
    mockTwoTriangles();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    expect(screen.getByText("6 topics · 2 regions")).toBeInTheDocument();
  });

  it("shows an isolate found by search, at any zoom", async () => {
    mockConnectedPairWithIsolate();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(hiddenNow("e4")).toBe(true);

    const input = screen.getByPlaceholderText("Filter nodes");
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "isol" } });
    fireEvent.keyDown(input, { key: "Enter" });

    expect(await screen.findByRole("heading", { name: "Isolate" })).toBeInTheDocument();
    expect(hiddenNow("e4")).toBe(false);
  });

  it("leaves Cmd/Ctrl+K to the application search instead of stealing focus", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    const input = screen.getByPlaceholderText("Filter nodes");
    expect(document.activeElement).not.toBe(input);

    for (const modifier of [{ metaKey: true }, { ctrlKey: true }]) {
      const event = new KeyboardEvent("keydown", { key: "k", ...modifier, cancelable: true });
      window.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(false);
      expect(document.activeElement).not.toBe(input);
    }
  });

  it("matches case-insensitively and Enter flies the camera to the match with hover emphasis", async () => {
    mockConnectedPairWithIsolate();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const { settings } = instance;

    // e3 is not in Alice's neighborhood — its reducer output must change
    // once the search emphasis lands (the hover-dim path).
    const attrs = { color: "#abc", size: 4, entityType: "concept", confirmed: false };
    const before = settings.nodeReducer("e3", attrs);

    const input = screen.getByPlaceholderText("Filter nodes");
    fireEvent.focus(input);
    // Lowercase query against "Alice" — pins the case-insensitive match.
    fireEvent.change(input, { target: { value: "ali" } });
    expect(screen.getByRole("option", { name: /Alice/ })).toBeInTheDocument();

    fireEvent.keyDown(input, { key: "Enter" });

    // Camera target comes from getNodeDisplayData (mock: 0.42/0.24); ratio
    // never grows past the current view (mock camera ratio 1).
    expect(instance.camera.animate).toHaveBeenCalledWith(
      { x: 0.42, y: expect.any(Number), ratio: 0.4 },
      { duration: 450 },
    );
    expect(settings.nodeReducer("e3", attrs)).not.toEqual(before);
  });

  it("points aria-activedescendant at the active option and tracks arrow keys", async () => {
    mockConnectedPairWithIsolate();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    const input = screen.getByPlaceholderText("Filter nodes");
    // Closed dropdown → no dangling descendant reference.
    expect(input).not.toHaveAttribute("aria-activedescendant");

    fireEvent.focus(input);
    // "e" hits both Alice and Isolate.
    fireEvent.change(input, { target: { value: "e" } });
    expect(screen.getAllByRole("option")).toHaveLength(2);

    expect(input).toHaveAttribute("aria-activedescendant", "atlas-search-option-0");
    expect(document.getElementById("atlas-search-option-0")).toHaveTextContent("Alice");

    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(input).toHaveAttribute("aria-activedescendant", "atlas-search-option-1");
    expect(document.getElementById("atlas-search-option-1")).toHaveTextContent("Isolate");
  });

  it("Regions starts off and reveals both overlays when enabled", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];

    const chip = displayControl("Regions");
    const overlay = document.querySelector('[data-testid="atlas-region-names"]') as HTMLCanvasElement;
    expect(chip).toHaveAttribute("aria-pressed", "false");
    expect(overlay.style.display).toBe("none");
    expect((document.querySelector('[data-testid="atlas-community-areas"]') as HTMLCanvasElement).style.display).toBe("none");

    // Re-show must refresh: the hidden canvas kept its stale last frame.
    const refreshSpy = vi.spyOn(instance, "refresh");
    fireEvent.click(chip);
    expect(chip).toHaveAttribute("aria-pressed", "true");
    expect(overlay.style.display).not.toBe("none");
    expect((document.querySelector('[data-testid="atlas-community-areas"]') as HTMLCanvasElement).style.display).not.toBe("none");
    expect(refreshSpy).toHaveBeenCalled();
    fireEvent.click(chip);
    expect(chip).toHaveAttribute("aria-pressed", "false");
    expect(overlay.style.display).toBe("none");
    expect((document.querySelector('[data-testid="atlas-community-areas"]') as HTMLCanvasElement).style.display).toBe("none");
  });

  it("Space selector scopes the graph to one space and back", async () => {
    // Five connected entities in one space, because a component smaller than
    // MIN_COMPONENT_SIZE (model.ts) is not drawn at all — plus one isolate in
    // another space, which is what the selector has to scope away.
    const names: Record<string, string> = { e2: "Bob", e3: "Carol", e5: "Ravi", e6: "Hugo" };
    const entities = [
      makeEntity({ id: "e1", name: "Alice", domain: "wenlan-dev" }),
      makeEntity({ id: "e2", name: "Bob", domain: "wenlan-dev" }),
      makeEntity({ id: "e3", name: "Carol", domain: "wenlan-dev" }),
      makeEntity({ id: "e4", name: "Isolate", domain: "personal" }),
      makeEntity({ id: "e5", name: "Ravi", domain: "wenlan-dev" }),
      makeEntity({ id: "e6", name: "Hugo", domain: "wenlan-dev" }),
    ];
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => ({
      entity: entities.find((e) => e.id === id)!,
      observations: [],
      relations:
        id === "e1"
          ? Object.entries(names).map(([target, name], i) => ({
              id: `rel-${i + 1}`,
              relation_type: "knows",
              direction: "outgoing" as const,
              entity_id: target,
              entity_name: name,
              entity_type: "person",
              source_agent: null,
              created_at: Math.floor(Date.now() / 1000),
            }))
          : [],
    }));

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    openDisplayControls();

    const select = screen.getByRole("combobox", { name: "Space" });
    fireEvent.click(select);
    expect(
      screen.getAllByRole("option").map((o) => o.textContent),
    ).toEqual(["All spaces", "personal", "wenlan-dev"]);
    // The isolate is in "personal": scoping to wenlan-dev takes it off the map.
    expect(screen.getByText("5 topics · 1 region")).toBeInTheDocument();
    expect(latestGraph().hasNode("e4")).toBe(true);

    fireEvent.click(screen.getByRole("option", { name: "wenlan-dev" }));
    expect(await screen.findByText("wenlan-dev · 5 topics · 1 region")).toBeInTheDocument();
    expect(latestGraph().hasNode("e4")).toBe(false);

    fireEvent.click(select);
    fireEvent.click(screen.getByRole("option", { name: "All spaces" }));
    await waitFor(() => expect(latestGraph().hasNode("e4")).toBe(true));
  });

  it("opens on one Space with its regions drawn when the Space page hands off", async () => {
    // Same fixture as the selector test: five connected topics in wenlan-dev
    // and one isolate in personal, which the handoff has to leave off.
    const names: Record<string, string> = { e2: "Bob", e3: "Carol", e5: "Ravi", e6: "Hugo" };
    const entities = [
      makeEntity({ id: "e1", name: "Alice", domain: "wenlan-dev" }),
      makeEntity({ id: "e2", name: "Bob", domain: "wenlan-dev" }),
      makeEntity({ id: "e3", name: "Carol", domain: "wenlan-dev" }),
      makeEntity({ id: "e4", name: "Isolate", domain: "personal" }),
      makeEntity({ id: "e5", name: "Ravi", domain: "wenlan-dev" }),
      makeEntity({ id: "e6", name: "Hugo", domain: "wenlan-dev" }),
    ];
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => ({
      entity: entities.find((e) => e.id === id)!,
      observations: [],
      relations:
        id === "e1"
          ? Object.entries(names).map(([target, name], i) => ({
              id: `rel-${i + 1}`,
              relation_type: "knows",
              direction: "outgoing" as const,
              entity_id: target,
              entity_name: name,
              entity_type: "person",
              source_agent: null,
              created_at: Math.floor(Date.now() / 1000),
            }))
          : [],
    }));

    renderWithQuery(<AtlasView focusSpace="wenlan-dev" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    await waitFor(() => expect(latestGraph().hasNode("e1")).toBe(true));
    expect(latestGraph().hasNode("e4")).toBe(false);
    expect(screen.getByText("wenlan-dev · 5 topics · 1 region")).toBeInTheDocument();

    expect(displayControl("Regions")).toHaveAttribute("aria-pressed", "true");
    const overlay = document.querySelector('[data-testid="atlas-region-names"]') as HTMLCanvasElement;
    expect(overlay.style.display).not.toBe("none");
    expect((document.querySelector('[data-testid="atlas-community-areas"]') as HTMLCanvasElement).style.display).not.toBe("none");

    // Both stay the person's to change: All spaces brings the isolate back.
    openDisplayControls();
    const select = screen.getByRole("combobox", { name: "Space" });
    fireEvent.click(select);
    fireEvent.click(screen.getByRole("option", { name: "All spaces" }));
    await waitFor(() => expect(latestGraph().hasNode("e4")).toBe(true));
    expect(screen.queryByTestId("atlas-space-chip")).not.toBeInTheDocument();
  });

  it("names the scoped Space inside the filter, and its cross shows every Space", async () => {
    const entities = [
      makeEntity({ id: "e1", name: "Alice", domain: "wenlan-dev" }),
      makeEntity({ id: "e4", name: "Isolate", domain: "personal" }),
    ];
    mockListEntities.mockResolvedValue(entities);

    renderWithQuery(<AtlasView focusSpace="wenlan-dev" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    await waitFor(() => expect(latestGraph().hasNode("e1")).toBe(true));
    expect(latestGraph().hasNode("e4")).toBe(false);

    const chip = screen.getByTestId("atlas-space-chip");
    expect(chip).toHaveTextContent("wenlan-dev");
    // It sits inside the filter box, so the filter reads as "within this Space".
    expect(chip.closest(".atlas-search-field")).not.toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Show all spaces" }));
    await waitFor(() => expect(latestGraph().hasNode("e4")).toBe(true));
    expect(screen.queryByTestId("atlas-space-chip")).not.toBeInTheDocument();
  });

  it("hides the Space selector when no entity carries a space", async () => {
    mockConnectedPair();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    // Toolbar is provably rendered (Regions chip present) before the absence claim.
    expect(displayControl("Regions")).toBeInTheDocument();
    expect(screen.queryByRole("combobox", { name: "Space" })).not.toBeInTheDocument();
  });

  // A single entity carrying a space — the minimum needed to put the
  // cartography query in flight for the badge tests below.
  function mockOneSpaceEntity(domain = "wenlan-dev") {
    const entity = makeEntity({ id: "e1", domain });
    mockListEntities.mockResolvedValue([entity]);
    mockGetEntityDetail.mockResolvedValue({ entity, observations: [], relations: [] });
    return entity;
  }

  function readyCommunityPages(space: string) {
    return {
      communities: {
        schema_version: "community-read-v1" as const,
        communities: [
          {
            community_id: "c1",
            space,
            display_name: null,
            member_count: 1,
            published_generation: 1,
            algo_version: "v1",
            projection_version: "v1",
          },
        ],
        next_cursor: null,
      },
      members: {
        schema_version: "community-read-v1" as const,
        members: [
          {
            space,
            node_id: "e1",
            node_kind: "entity",
            community_id: "c1",
            published_generation: 1,
            attachment: "core",
          },
        ],
        next_cursor: null,
      },
    };
  }

  it("keeps region readiness out of the primary controls", async () => {
    mockOneSpaceEntity();
    const pages = readyCommunityPages("wenlan-dev");
    mockListCommunities.mockResolvedValue(pages.communities);
    mockListCommunityMembers.mockResolvedValue(pages.members);

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(screen.queryByText("Durable regions")).not.toBeInTheDocument();
    expect(screen.queryByText("Estimated regions")).not.toBeInTheDocument();
    expect(displayControl("Regions")).toBeInTheDocument();
  });

  it("does not label fallback regions as estimated", async () => {
    // "e1" carries a real space and its own community read comes back ready;
    // "ghost" is a real entity with no space at all, drawn on the fallback
    // climb — the aggregate must never read as all-durable while that
    // unreported node is on the map.
    const entity = makeEntity({ id: "e1", domain: "wenlan-dev" });
    const ghost = makeEntity({ id: "ghost", name: "Ghost" });
    mockListEntities.mockResolvedValue([entity, ghost]);
    mockGetEntityDetail.mockImplementation(async (id: string) =>
      id === "e1"
        ? {
            entity,
            observations: [],
            relations: [
              {
                id: "rel-1",
                relation_type: "knows",
                direction: "outgoing" as const,
                entity_id: "ghost",
                entity_name: "Ghost",
                entity_type: "concept",
                source_agent: null,
                created_at: Math.floor(Date.now() / 1000),
              },
            ],
          }
        : { entity: ghost, observations: [], relations: [] },
    );
    const pages = readyCommunityPages("wenlan-dev");
    mockListCommunities.mockResolvedValue(pages.communities);
    mockListCommunityMembers.mockResolvedValue(pages.members);

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(screen.queryByText("Estimated regions")).not.toBeInTheDocument();
    expect(screen.queryByText("Durable regions")).not.toBeInTheDocument();
    expect(displayControl("Regions")).toBeInTheDocument();
  });

  it("does not show an estimated badge while region data is pending", async () => {
    mockOneSpaceEntity();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(screen.queryByText("Estimated regions")).not.toBeInTheDocument();
    expect(screen.queryByText("Durable regions")).not.toBeInTheDocument();
  });

  // An entity's OWN space can be null or empty (model.ts's GraphNode.space) —
  // it does not take a relation-only neighbor to put unscoped nodes on the
  // map. Such a graph renders entirely on the fallback climb, without putting
  // a readiness label into the reader's controls.
  it.each([
    ["null", null],
    ["empty-string", ""],
  ])("keeps readiness labels out of a relation-free graph with a %s space", async (_label, space) => {
    const entity = makeEntity({ id: "e1", name: "Alice", domain: null, space });
    mockListEntities.mockResolvedValue([entity]);
    mockGetEntityDetail.mockResolvedValue({ entity, observations: [], relations: [] });

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    // The Regions action remains available, while both transient and durable
    // status badges stay out of the primary UI.
    expect(displayControl("Regions")).toBeInTheDocument();
    expect(screen.queryByText("Estimated regions")).not.toBeInTheDocument();
    expect(screen.queryByText("Durable regions")).not.toBeInTheDocument();
  });

  // Scoping to a space drops the other space's entities AND every relation
  // that pointed at them. Nothing is synthesized any more: the bulk read
  // already carries every entity, so a half-visible relation is a filtered-out
  // edge, not a node the view has to invent.
  it("drops a cross-space relation under a space filter instead of synthesizing an unscoped neighbor", async () => {
    // A five-node Work star around Alice, with Bob in Personal hanging off
    // her too: unfiltered they are one component, and Work on its own still
    // clears MIN_COMPONENT_SIZE (model.ts) so the scoped graph is drawn.
    const workNames: Record<string, string> = { e3: "Carol", e5: "Ravi", e6: "Hugo", e7: "Wu" };
    const entities = [
      makeEntity({ id: "e1", name: "Alice", domain: "Work" }),
      makeEntity({ id: "e2", name: "Bob", domain: "Personal" }),
      makeEntity({ id: "e3", name: "Carol", domain: "Work" }),
      makeEntity({ id: "e5", name: "Ravi", domain: "Work" }),
      makeEntity({ id: "e6", name: "Hugo", domain: "Work" }),
      makeEntity({ id: "e7", name: "Wu", domain: "Work" }),
    ];
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => ({
      entity: entities.find((e) => e.id === id)!,
      observations: [],
      relations:
        id === "e1"
          ? [["e2", "Bob"] as const, ...Object.entries(workNames)].map(([target, name], i) => ({
              id: `rel-${i + 1}`,
              relation_type: "knows",
              direction: "outgoing" as const,
              entity_id: target,
              entity_name: name,
              entity_type: "person",
              source_agent: null,
              created_at: Math.floor(Date.now() / 1000),
            }))
          : [],
    }));
    // Both spaces publish durable cartography, so nothing about the daemon
    // reads is degraded — only the filtered view is.
    const communityId = (space: string) => (space === "Work" ? "c1" : "c2");
    const nodeIds = (space: string) =>
      space === "Work" ? ["e1", "e3", "e5", "e6", "e7"] : ["e2"];
    mockListCommunities.mockImplementation(async (space: string) => ({
      schema_version: "community-read-v1" as const,
      communities: [
        {
          community_id: communityId(space),
          space,
          display_name: null,
          member_count: nodeIds(space).length,
          published_generation: 1,
          algo_version: "v1",
          projection_version: "v1",
        },
      ],
      next_cursor: null,
    }));
    mockListCommunityMembers.mockImplementation(async (space: string) => ({
      schema_version: "community-read-v1" as const,
      members: nodeIds(space).map((node_id) => ({
        space,
        node_id,
        node_kind: "entity",
        community_id: communityId(space),
        published_generation: 1,
        attachment: "core",
      })),
      next_cursor: null,
    }));

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(capturedSigmaInstances[0].graph.hasEdge("e1", "e2")).toBe(true);

    openDisplayControls();
    fireEvent.click(screen.getByRole("combobox", { name: "Space" }));
    fireEvent.click(screen.getByRole("option", { name: "Work" }));

    // Bob is gone and so is the edge to him — and no space-less node was
    // invented to stand in for him.
    await waitFor(() => expect(capturedSigmaInstances.length).toBeGreaterThan(1));
    const scoped = capturedSigmaInstances[capturedSigmaInstances.length - 1].graph;
    expect(scoped.hasNode("e2")).toBe(false);
    expect(scoped.order).toBe(5);
    expect(scoped.hasEdge("e1", "e2")).toBe(false);
    expect(screen.queryByText("Durable regions")).not.toBeInTheDocument();
    expect(screen.queryByText("Estimated regions")).not.toBeInTheDocument();
  });

  it("badges the toolbar with an alerting sync-issue state when a space's community read fails", async () => {
    mockOneSpaceEntity();
    mockListCommunities.mockRejectedValue(new Error("connection reset"));

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    openDisplayControls();

    const badge = await screen.findByText("Region sync issue");
    expect(badge).toHaveAttribute("role", "alert");
  });

  it("never asks for the map of a Space that no longer exists", async () => {
    mockOneSpaceEntity();
    vi.mocked(listSpaces).mockResolvedValue([]);

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    await waitFor(() => expect(vi.mocked(listSpaces)).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 50));

    expect(mockListCommunities).not.toHaveBeenCalled();
  });

  // Same two-triangles-one-bridge shape as mockTwoTriangles, but every
  // entity carries a space so the cartography query actually fires (a bare
  // mockTwoTriangles never puts the constellation-cartography query in
  // flight — see mockOneSpaceEntity's comment above).
  function mockTwoTrianglesInSpace(domain = "wenlan-dev") {
    const names: Record<string, string> = {
      a1: "Alice",
      a2: "Anna",
      a3: "Ada",
      b1: "Bob",
      b2: "Ben",
      b3: "Bea",
    };
    const entities = Object.entries(names).map(([id, name]) => makeEntity({ id, name, domain }));
    const rel = (id: string, target: string) => ({
      id,
      relation_type: "knows",
      direction: "outgoing" as const,
      entity_id: target,
      entity_name: names[target],
      entity_type: "concept",
      source_agent: null,
      created_at: Math.floor(Date.now() / 1000),
    });
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => {
      const relations =
        id === "a1"
          ? [rel("r1", "a2"), rel("r2", "a3"), rel("rb", "b1")]
          : id === "a2"
            ? [rel("r3", "a3")]
            : id === "b1"
              ? [rel("r4", "b2"), rel("r5", "b3")]
              : id === "b2"
                ? [rel("r6", "b3")]
                : [];
      return { entity: entities.find((e) => e.id === id)!, observations: [], relations };
    });
  }

  // Records what the place-name overlay actually painted. The overlay clears
  // once per paint before drawing, so resetting on clearRect leaves
  // `regionNames` holding the MOST RECENT paint only — immune to however many
  // extra repaints a render happens to trigger — while `paints` counts them.
  function recordingOverlayCtx() {
    const state = { paints: 0, regionNames: [] as string[] };
    const ctx = {
      strokeStyle: "",
      fillStyle: "",
      lineWidth: 0,
      lineJoin: "",
      lineCap: "",
      font: "",
      letterSpacing: "",
      textAlign: "",
      textBaseline: "",
      setTransform: vi.fn(),
      clearRect: vi.fn(() => {
        state.paints += 1;
        state.regionNames.length = 0;
      }),
      save: vi.fn(),
      restore: vi.fn(),
      beginPath: vi.fn(),
      closePath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      bezierCurveTo: vi.fn(),
      arc: vi.fn(),
      setLineDash: vi.fn(),
      stroke: vi.fn(),
      fill: vi.fn(),
      strokeText: vi.fn(),
      drawImage: vi.fn(),
      fillText: vi.fn((text: string) => {
        state.regionNames.push(text);
      }),
      // The region-label placement pass measures every candidate name; jsdom
      // has no text engine, so report a deterministic 7px per character.
      measureText: vi.fn((text: string) => ({ width: text.length * 7 })),
    };
    return { ctx, state };
  }

  it("paints names when Regions is enabled through the refresh path, without a second draw", async () => {
    // Cartography-named regions: the R1 path, still behind the layout switch.
    useR1Layout();
    mockTwoTrianglesInSpace();
    mockDimensions = { width: 2000, height: 1200 }; // both triangles in view, like a real fit
    // The helper canvases only exist once the mount effect has run, so stub
    // the prototype to catch the very first paint.
    const painter = recordingOverlayCtx();
    const originalGetContext = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = vi.fn(function (this: HTMLCanvasElement) {
      // This recorder observes name paints only; area geometry has its own tests.
      return this.dataset.testid === "atlas-region-names" ? painter.ctx : null;
    }) as any;
    try {
      renderWithQuery(<AtlasView />);
      await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    fireEvent.click(displayControl("Regions"));

      // Nothing here fired afterRender by hand: the theme and cartography
      // effects both refresh() right after the mount effect, and that is the
      // whole initial paint path — so the mount effect must not draw as well.
      expect(painter.state.paints).toBeGreaterThan(0);
      expect(painter.state.regionNames).toEqual(["Alice", "Bob"]);
    } finally {
      HTMLCanvasElement.prototype.getContext = originalGetContext;
    }
  });

  it("re-renders the place names when a space's cartography status changes, without a full remount", async () => {
    // Cartography-named regions: the R1 path, still behind the layout switch.
    useR1Layout();
    mockTwoTrianglesInSpace();
    mockDimensions = { width: 2000, height: 1200 }; // both triangles in view, like a real fit
    // Starts on the default (empty) fallback climb: two 3-cliques joined by
    // "rb" — an ordinary edge; nothing is painted as a bridge any more.
    const { qc } = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    fireEvent.click(displayControl("Regions"));
    const instance = capturedSigmaInstances[0];
    const graph = instance.graph;

    expect(graph.getEdgeAttribute("rb", "bridge")).toBeUndefined();

    // Watch the names: on the fallback climb the two triangles are two named
    // regions (leaders a1/b1 — the degree-3 hubs).
    const overlay = document.querySelector(
      'canvas[data-testid="atlas-region-names"]',
    ) as HTMLCanvasElement;
    const painter = recordingOverlayCtx();
    overlay.getContext = vi.fn().mockReturnValue(painter.ctx) as any;
    instance.handlers.get("afterRender")!({});
    expect(painter.state.regionNames).toEqual(["Alice", "Bob"]);
    const paintsBeforeChange = painter.state.paints;

    // Durable arrives: the daemon puts all 6 members in ONE community, so
    // the two regions merge into one.
    const allOneCommunity = {
      communities: {
        schema_version: "community-read-v1" as const,
        communities: [
          {
            community_id: "one",
            space: "wenlan-dev",
            display_name: null,
            member_count: 6,
            published_generation: 1,
            algo_version: "v1",
            projection_version: "v1",
          },
        ],
        next_cursor: null,
      },
      members: {
        schema_version: "community-read-v1" as const,
        members: ["a1", "a2", "a3", "b1", "b2", "b3"].map((node_id) => ({
          space: "wenlan-dev",
          node_id,
          node_kind: "entity",
          community_id: "one",
          published_generation: 1,
          attachment: "core",
        })),
        next_cursor: null,
      },
    };
    mockListCommunities.mockResolvedValue(allOneCommunity.communities);
    mockListCommunityMembers.mockResolvedValue(allOneCommunity.members);
    await qc.invalidateQueries({ queryKey: ["constellation-cartography"] });

    // The names repainted on their OWN — no test-fired afterRender here — and
    // the two regions have become the one merged region the daemon declared.
    await waitFor(() => expect(painter.state.regionNames).toEqual(["Alice"]));
    expect(painter.state.paints).toBeGreaterThan(paintsBeforeChange);
    // Same sigma instance and the same graphology graph — no remount, no
    // layout/camera reset.
    expect(capturedSigmaInstances).toHaveLength(1);
    expect(capturedSigmaInstances[0].graph).toBe(graph);

    // ready -> error: the space's community read starts failing, so the
    // renderer must fall back to the client-side climb again — two names back.
    mockListCommunities.mockRejectedValue(new Error("connection reset"));
    await qc.invalidateQueries({ queryKey: ["constellation-cartography"] });

    await waitFor(() => expect(painter.state.regionNames).toEqual(["Alice", "Bob"]));
    expect(capturedSigmaInstances).toHaveLength(1);
  });

  it("aggregates worst-first across spaces: one failed space taints the badge even though another is ready", async () => {
    const entities = [
      makeEntity({ id: "e1", domain: "wenlan-dev" }),
      makeEntity({ id: "e2", domain: "personal" }),
    ];
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => ({
      entity: entities.find((e) => e.id === id)!,
      observations: [],
      relations: [],
    }));
    const ready = readyCommunityPages("wenlan-dev");
    mockListCommunities.mockImplementation(async (space: string) =>
      space === "wenlan-dev" ? ready.communities : Promise.reject(new Error("connection reset")),
    );
    mockListCommunityMembers.mockImplementation(async (space: string) =>
      space === "wenlan-dev"
        ? ready.members
        : { schema_version: "community-read-v1" as const, members: [], next_cursor: null },
    );

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    openDisplayControls();

    expect(await screen.findByText("Region sync issue")).toBeInTheDocument();
  });

  it("localizes the remaining region-sync alert in zh-Hans and zh-Hant", async () => {
    mockOneSpaceEntity();
    mockListCommunities.mockRejectedValue(new Error("connection reset"));

    await i18n.changeLanguage("zh-Hans");
    const simplified = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    openDisplayControls();
    expect(await screen.findByText("区域同步异常")).toBeInTheDocument();
    simplified.unmount();
    capturedSigmaInstances.length = 0;

    await i18n.changeLanguage("zh-Hant");
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    openDisplayControls();
    expect(await screen.findByText("區域同步異常")).toBeInTheDocument();

    await i18n.changeLanguage("en");
  });

  it("jumps the camera instantly on search select under prefers-reduced-motion", async () => {
    const matchMediaMock = vi.fn().mockReturnValue({ matches: true } as MediaQueryList);
    vi.stubGlobal("matchMedia", matchMediaMock);
    try {
      mockConnectedPair();

      renderWithQuery(<AtlasView />);
      await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
      const instance = capturedSigmaInstances[0];

      const input = screen.getByPlaceholderText("Filter nodes");
      fireEvent.focus(input);
      fireEvent.change(input, { target: { value: "alice" } });
      fireEvent.keyDown(input, { key: "Enter" });

      expect(instance.camera.setState).toHaveBeenCalledWith({ x: 0.42, y: expect.any(Number), ratio: 0.4 });
      expect(instance.camera.animate).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("lands centered on focusEntityId at mount with emphasis, never animating", async () => {
    mockConnectedPairWithIsolate();

    // Baseline: an unfocused mount, for the reducer comparison below.
    const attrs = { color: "#abc", size: 4, entityType: "concept", confirmed: false };
    const { unmount } = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const plain = capturedSigmaInstances[0].settings.nodeReducer("e3", attrs);
    unmount();
    capturedSigmaInstances.length = 0;

    renderWithQuery(<AtlasView focusEntityId="e1" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];

    // First frame, not a transition: setState with the display coords.
    expect(instance.camera.setState).toHaveBeenCalledWith({ x: 0.42, y: 0.24, ratio: 1 });
    expect(instance.camera.animate).not.toHaveBeenCalled();

    // e3 is outside e1's neighborhood — the mounted reducer already dims it.
    expect(instance.settings.nodeReducer("e3", attrs)).not.toEqual(plain);
  });

  it("shows a focusEntityId that sits in a small group, so the focus lands instead of silently vanishing", async () => {
    mockStarWithSmallPair();

    renderWithQuery(<AtlasView focusEntityId="p1" />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    // Its whole group comes up with it, and counts on the map.
    expect(hiddenNow("p1")).toBe(false);
    expect(hiddenNow("p2")).toBe(false);
    expect(screen.getByText("7 topics · 1 region")).toBeInTheDocument();
    expect(instance.camera.setState).toHaveBeenCalledWith({ x: 0.42, y: 0.24, ratio: 1 });
  });

  it("renders a Back toolbar button only when onBack is passed, and clicking it fires the callback", async () => {
    mockConnectedPairWithIsolate();

    const { unmount } = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(screen.queryByRole("button", { name: "Back" })).not.toBeInTheDocument();
    unmount();
    capturedSigmaInstances.length = 0;

    const onBack = vi.fn();
    renderWithQuery(<AtlasView onBack={onBack} />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it("drags a leaf memory by direct manipulation, without reheating the sim", async () => {
    // A memory with exactly one link is a satellite, not a sim member (see
    // nonSimulatedIds in atlas.ts): a single link has one rest position, so
    // simulating it buys nothing. Dragging one still moves it — the
    // mousemovebody handler writes straight onto the graph — but there is no
    // pin to set and nothing to reheat.
    withMemoryLayerOn();
    mockConnectedPairWithMemory();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const graph = instance.graph;
    const mouseCaptor = instance.getMouseCaptor();
    const sim = (window as any).__ATLAS_SIM;
    const restartSpy = vi.spyOn(sim, "restart");

    expect(graph.hasNode("mem:m1")).toBe(true);
    expect(sim.nodes().some((n: { id: string }) => n.id === "mem:m1")).toBe(false);
    const before = {
      x: graph.getNodeAttribute("mem:m1", "x"),
      y: graph.getNodeAttribute("mem:m1", "y"),
    };

    instance.handlers.get("downNode")?.({ node: "mem:m1" });
    expect(restartSpy).not.toHaveBeenCalled();

    mouseCaptor.handlers.get("mousemovebody")?.(dragEvent(500, 500));

    const after = {
      x: graph.getNodeAttribute("mem:m1", "x"),
      y: graph.getNodeAttribute("mem:m1", "y"),
    };
    expect(after).not.toEqual(before);
    expect(after).toEqual({ x: 500, y: 500 });
  });

  it("holds a dragged leaf memory in place while the sim keeps ticking", async () => {
    // The satellite orbit is rewritten on every writeback, so without telling
    // the sim which node the pointer holds, a warm tick would snap the leaf
    // straight back onto its anchor's ring mid-drag.
    withMemoryLayerOn();
    mockConnectedPairWithMemory();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const graph = instance.graph;
    const mouseCaptor = instance.getMouseCaptor();
    const sim = (window as any).__ATLAS_SIM;

    instance.handlers.get("downNode")?.({ node: "mem:m1" });
    mouseCaptor.handlers.get("mousemovebody")?.(dragEvent(500, 500));
    sim.alpha(0.3);
    sim.tick(3);

    expect(graph.getNodeAttribute("mem:m1", "x")).toBe(500);
    expect(graph.getNodeAttribute("mem:m1", "y")).toBe(500);

    // Released, it belongs to its anchor again.
    mouseCaptor.handlers.get("mouseup")?.({});
    sim.tick(1);
    expect(graph.getNodeAttribute("mem:m1", "x")).not.toBe(500);
  });

  it("carries a leaf memory along when its anchor entity is dragged", async () => {
    // The flip side of the satellite rule: the orbit is rewritten on every
    // tick writeback, so a memory follows the entity it hangs off instead of
    // being dragged around on its own.
    withMemoryLayerOn();
    mockConnectedPairWithMemory();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const instance = capturedSigmaInstances[0];
    const graph = instance.graph;
    const mouseCaptor = instance.getMouseCaptor();
    const sim = (window as any).__ATLAS_SIM;

    instance.handlers.get("downNode")?.({ node: "e1" });
    mouseCaptor.handlers.get("mousemovebody")?.(dragEvent(500, 500));
    sim.tick(1);

    const anchorRadius = (graph.getNodeAttribute("e1", "size") as number) + 10;
    const dx = (graph.getNodeAttribute("mem:m1", "x") as number) - 500;
    const dy = (graph.getNodeAttribute("mem:m1", "y") as number) - 500;
    expect(Math.hypot(dx, dy)).toBeCloseTo(anchorRadius, 6);
  });

  it("draws memories as nodes linked to their entities and counts them", async () => {
    withMemoryLayerOn();
    mockConnectedPairWithMemory();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const graph = capturedSigmaInstances[0].graph;

    expect(graph.hasNode("mem:m1")).toBe(true);
    expect(graph.hasEdge("mem:m1", "e1")).toBe(true);
    expect(graph.getNodeAttribute("mem:m1", "label")).toBe("A decision I made");
    // Memories are drawn smaller than the smallest entity.
    expect(graph.getNodeAttribute("mem:m1", "size")).toBeLessThan(
      graph.getNodeAttribute("e1", "size") as number,
    );
    expect(screen.getByText("3 topics · 1 memory · 1 region")).toBeInTheDocument();
    openDisplayControls();
    expect(screen.getByRole("button", { name: "Memories" })).toHaveAttribute("aria-pressed", "true");
  });

  it("routes a click on a memory node to the memory, not to an entity", async () => {
    withMemoryLayerOn();
    mockConnectedPairWithMemory();
    const onNodeClick = vi.fn();

    renderWithQuery(<AtlasView onNodeClick={onNodeClick} />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    act(() => capturedSigmaInstances[0].handlers.get("clickNode")?.({ node: "mem:m1" }));
    expect(onNodeClick).not.toHaveBeenCalled();
    fireEvent.click(await screen.findByRole("button", { name: "Open details" }));

    // The "mem:" prefix keeps memory ids from colliding with entity ids and
    // is stripped here, so the caller gets the memory's own source_id.
    expect(onNodeClick).toHaveBeenCalledWith({ kind: "memory", id: "m1" });
  });

  it("hides a memory whose only entity is filtered out by the space selector", async () => {
    withMemoryLayerOn();
    // Three Work entities, so the scoped map still has a component big enough
    // to draw (MIN_COMPONENT_SIZE in model.ts) once the memory is filtered out.
    const entities = [
      makeEntity({ id: "e1", name: "Alice", domain: "Work" }),
      makeEntity({ id: "e2", name: "Bob", domain: "Work" }),
      makeEntity({ id: "e3", name: "Carol", domain: "Work" }),
    ];
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => ({
      entity: entities.find((entity) => entity.id === id)!,
      observations: [],
      relations:
        id === "e1"
          ? [
              {
                id: "rel-1",
                relation_type: "knows",
                direction: "outgoing" as const,
                entity_id: "e2",
                entity_name: "Bob",
                entity_type: "person",
                source_agent: null,
                created_at: Math.floor(Date.now() / 1000),
              },
              {
                id: "rel-2",
                relation_type: "knows",
                direction: "outgoing" as const,
                entity_id: "e3",
                entity_name: "Carol",
                entity_type: "person",
                source_agent: null,
                created_at: Math.floor(Date.now() / 1000),
              },
            ]
          : [],
    }));
    // The memory itself lives in another space, so a Work-scoped map must not
    // draw it even though the entity it links to is in scope.
    mockMemories(
      [makeMemory({ source_id: "m1", title: "Personal page", space: "Personal" })],
      [{ memory_id: "m1", entity_id: "e1" }],
    );

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(capturedSigmaInstances[0].graph.hasNode("mem:m1")).toBe(true);

    openDisplayControls();
    fireEvent.click(screen.getByRole("combobox", { name: "Space" }));
    fireEvent.click(screen.getByRole("option", { name: "Work" }));

    await waitFor(() => expect(capturedSigmaInstances.length).toBeGreaterThan(1));
    const scoped = capturedSigmaInstances[capturedSigmaInstances.length - 1].graph;
    expect(scoped.hasNode("mem:m1")).toBe(false);
    expect(scoped.hasEdge("e1", "e2")).toBe(true);
  });
  // The connected pair plus two wiki pages: Alpha links to Beta, Alpha is
  // about Alice, and both pages cite the one memory (so the memory-off map
  // can still join them with a synthetic shared-source edge).
  function mockPairWithPages() {
    const entities = mockConnectedPair();
    mockMemories(
      [makeMemory({ source_id: "m1", title: "A decision I made", memory_type: "decision" })],
      [{ memory_id: "m1", entity_id: "e1" }],
    );
    mockPages(
      [makePage({ id: "p1", title: "Alpha" }), makePage({ id: "p2", title: "Beta" })],
      [
        { from: { kind: "page", id: "p1" }, to: { kind: "page", id: "p2" }, link_type: "wikilink" },
        { from: { kind: "page", id: "p1" }, to: { kind: "entity", id: "e1" }, link_type: "about" },
        { from: { kind: "page", id: "p1" }, to: { kind: "memory", id: "m1" }, link_type: "cites" },
        { from: { kind: "page", id: "p2" }, to: { kind: "memory", id: "m1" }, link_type: "cites" },
      ],
    );
    return entities;
  }

  it("draws wiki pages by default and leaves memories out until the chip is lit", async () => {
    mockPairWithPages();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    openDisplayControls();
    const graph = capturedSigmaInstances[0].graph;

    expect(graph.hasNode("page:p1")).toBe(true);
    expect(graph.hasNode("page:p2")).toBe(true);
    expect(graph.getNodeAttribute("page:p1", "label")).toBe("Alpha");
    // Memories are the off-by-default layer, so the cited memory is absent and
    // the two pages that cite it are joined directly instead.
    expect(graph.hasNode("mem:m1")).toBe(false);
    expect(graph.hasEdge("page:p1", "page:p2")).toBe(true);
    expect(screen.getByText("2 pages in the overview · 3 topics · 1 region")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Pages" })).toHaveAttribute("aria-pressed", "true");
  });

  it("gives each layer a chip whose pressed state matches what is drawn", async () => {
    // Cartography-named regions: the R1 path, still behind the layout switch.
    useR1Layout();
    mockPairWithPages();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    const pages = displayControl("Pages");
    const entities = displayControl("Topics");
    const memories = displayControl("Memories");
    expect(pages).toHaveAttribute("aria-pressed", "true");
    expect(entities).toHaveAttribute("aria-pressed", "true");
    expect(memories).toHaveAttribute("aria-pressed", "false");

    const originalGraph = capturedSigmaInstances[0].graph;
    const originalPositions = new Map<string, { x: number; y: number }>(originalGraph.nodes().map((id: string) =>
      [id, { x: originalGraph.getNodeAttribute(id, "x"), y: originalGraph.getNodeAttribute(id, "y") }]));
    fireEvent.click(memories);
    await waitFor(() => expect(capturedSigmaInstances.length).toBeGreaterThan(1));
    const withMemories = capturedSigmaInstances[capturedSigmaInstances.length - 1].graph;
    expect(withMemories.hasNode("mem:m1")).toBe(true);
    for (const [id, position] of originalPositions) {
      expect(withMemories.getNodeAttribute(id, "x")).toBeCloseTo(position.x, 6);
      expect(withMemories.getNodeAttribute(id, "y")).toBeCloseTo(position.y, 6);
    }
    expect(memories).toHaveAttribute("aria-pressed", "true");
    const rebuilt = capturedSigmaInstances[capturedSigmaInstances.length - 1];
    expect(rebuilt.camera.setState.mock.calls.some(([state]: [{ x?: number; y?: number }]) =>
      Number.isFinite(state.x) && Number.isFinite(state.y))).toBe(true);
    expect(screen.getByText("2 pages in the overview · 3 topics · 1 memory · 1 region")).toBeInTheDocument();

    fireEvent.click(displayControl("Topics"));
    await waitFor(() => {
      const graph = capturedSigmaInstances[capturedSigmaInstances.length - 1].graph;
      expect(graph.hasNode("e1")).toBe(false);
    });
    expect(screen.getByText("2 pages in the overview · 1 memory")).toBeInTheDocument();
  });

  it("refuses to turn off the last lit layer", async () => {
    mockPairWithPages();

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    fireEvent.click(displayControl("Topics"));
    const pages = displayControl("Pages");
    // Pages are now the only lit layer: the chip stays pressed and stops
    // taking clicks, because an empty map is not a view.
    expect(pages).toHaveAttribute("aria-pressed", "true");
    expect(pages).toBeDisabled();
    fireEvent.click(pages);
    expect(pages).toHaveAttribute("aria-pressed", "true");
  });

  it("persists the layer choice and ignores a malformed stored value", async () => {
    mockPairWithPages();

    const first = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    fireEvent.click(displayControl("Memories"));
    expect(JSON.parse(window.localStorage.getItem("atlas.layers")!)).toEqual({
      page: true,
      entity: true,
      memory: true,
    });

    first.unmount();
    capturedSigmaInstances.length = 0;
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(capturedSigmaInstances[0].graph.hasNode("mem:m1")).toBe(true);

    window.localStorage.setItem("atlas.layers", "{not json");
    cleanup();
    capturedSigmaInstances.length = 0;
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    // Back to the default: pages and entities, no memories.
    expect(capturedSigmaInstances[0].graph.hasNode("mem:m1")).toBe(false);
    expect(capturedSigmaInstances[0].graph.hasNode("page:p1")).toBe(true);
  });

  it("routes a click on a page node to the page, not to an entity", async () => {
    mockPairWithPages();
    const onNodeClick = vi.fn();

    renderWithQuery(<AtlasView onNodeClick={onNodeClick} />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));

    act(() => capturedSigmaInstances[0].handlers.get("clickNode")?.({ node: "page:p1" }));
    expect(onNodeClick).not.toHaveBeenCalled();
    fireEvent.click(await screen.findByRole("button", { name: "Open details" }));

    expect(onNodeClick).toHaveBeenCalledWith({ kind: "page", id: "p1" });
  });
  it("keeps graph content controls tucked into the Display disclosure", async () => {
    mockConnectedPair();
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const trigger = screen.getByRole("button", { name: "Display" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("button", { name: "Regions" })).not.toBeInTheDocument();
    const regions = displayControl("Regions");
    expect(regions).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(regions);
    expect(regions).toHaveAttribute("aria-pressed", "true");
  });

  it("keeps selection while leaving a node and clears it on return to the map", async () => {
    mockConnectedPair();
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const user = userEvent.setup();
    const instance = capturedSigmaInstances[0];
    act(() => instance.handlers.get("clickNode")?.({ node: "e1" }));
    const aliceDrawer = await screen.findByRole("dialog", { name: "Alice" });
    const returnButton = within(aliceDrawer).getByRole("button", { name: i18n.t("atlas.returnToMap") });
    await waitFor(() => expect(returnButton).toHaveFocus());
    act(() => instance.handlers.get("leaveNode")?.({ node: "e1" }));
    expect(instance.settings.nodeReducer("e1", instance.graph.getNodeAttributes("e1")).highlighted).toBe(true);
    const bobConnection = within(aliceDrawer).getByRole("button", { name: "Bob" });
    await user.tab();
    expect(within(aliceDrawer).getByRole("button", { name: "Archive" })).toHaveFocus();
    await user.tab();
    expect(bobConnection).toHaveFocus();
    await user.keyboard("{Enter}");
    const bobDrawer = await screen.findByRole("dialog", { name: "Bob" });
    const bobReturnButton = within(bobDrawer).getByRole("button", { name: i18n.t("atlas.returnToMap") });
    await waitFor(() => expect(bobReturnButton).toHaveFocus());
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Bob" })).not.toBeInTheDocument();
  });

  it("UX-GRAPH-1: opening the map again does not rearrange it, something new goes next to what it links to, and the map has no Rearrange button", async () => {
    const relation = (id: string, target: string, name: string) => ({
      id,
      relation_type: "knows",
      direction: "outgoing" as const,
      entity_id: target,
      entity_name: name,
      entity_type: "person",
      source_agent: null,
      created_at: Math.floor(Date.now() / 1000),
    });
    const star = (ids: string[]) => {
      const entities = ids.map((id) => makeEntity({ id, name: id.toUpperCase() }));
      mockListEntities.mockResolvedValue(entities);
      mockGetEntityDetail.mockImplementation(async (id: string) => ({
        entity: entities.find((e) => e.id === id)!,
        observations: [],
        relations: id === "e1" ? ids.slice(1).map((other, i) => relation(`rel-${i}`, other, other.toUpperCase())) : [],
      }));
    };
    const at = (id: string) => [latestGraph().getNodeAttribute(id, "x") as number, latestGraph().getNodeAttribute(id, "y") as number];

    star(["e1", "e2", "e3", "e4", "e5"]);
    const first = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    const e3 = at("e3");
    first.unmount();
    cleanup();

    // The kept layout is what the next visit uses: move one point by hand to
    // prove the map reads it rather than laying out again.
    const key = "atlas.positions.*";
    const kept = JSON.parse(window.localStorage.getItem(key)!) as Record<string, [number, number]>;
    expect(Object.keys(kept).sort()).toEqual(["e1", "e2", "e3", "e4", "e5"]);
    kept.e2 = [123, 45];
    window.localStorage.setItem(key, JSON.stringify(kept));

    // A new point joins: the old ones stay, the new one lands beside its link.
    star(["e1", "e2", "e3", "e4", "e5", "e6"]);
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(2));
    expect(at("e2")).toEqual([123, 45]);
    expect(at("e3")[0]).toBeCloseTo(e3[0], 1);
    expect(at("e3")[1]).toBeCloseTo(e3[1], 1);
    const [hubX, hubY] = at("e1");
    const [newX, newY] = at("e6");
    expect(Math.hypot(newX - hubX, newY - hubY)).toBeLessThan(40);

    // Nothing on the map rearranges it by hand: these are all its buttons, so
    // a new one, under any name, is looked at before it is added here.
    fireEvent.click(screen.getByRole("button", { name: "Display" }));
    expect(screen.getAllByRole("button").map((button) => button.getAttribute("aria-label") ?? button.textContent)).toEqual([
      "Display", "Pages", "Topics", "Memories", "Regions", "Zoom out", "Zoom in", "Reset view", "Fit entire graph",
    ]);
  });

  /** A star of `count` entities around e0, linked so every one is drawn. */
  function mockStar(count: number) {
    const ids = Array.from({ length: count }, (_, i) => `e${i}`);
    const entities = ids.map((id) => makeEntity({ id, name: `N${id}` }));
    mockListEntities.mockResolvedValue(entities);
    mockGetEntityDetail.mockImplementation(async (id: string) => ({
      entity: entities.find((e) => e.id === id)!,
      observations: [],
      relations: id === "e0"
        ? ids.slice(1).map((other, i) => ({
          id: `rel-${i}`, relation_type: "knows", direction: "outgoing" as const, entity_id: other,
          entity_name: `N${other}`, entity_type: "person", source_agent: null, created_at: 1,
        }))
        : [],
    }));
    return ids;
  }
  const atlasLayout = () => (window as unknown as { __ATLAS_LAYOUT?: { kept: boolean; regionless: boolean } }).__ATLAS_LAYOUT;

  it("UX-GRAPH-1: the first time the map switches to the new layout, a corner note says so and Put back brings the old one back", async () => {
    mockStar(12);
    const first = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    first.unmount();
    cleanup();
    // A layout kept from before the current layout version, with one point moved by hand.
    const key = "atlas.positions.*";
    const kept = JSON.parse(window.localStorage.getItem(key)!) as Record<string, [number, number]>;
    kept.e3 = [321, -54];
    window.localStorage.setItem(key, JSON.stringify(kept));
    window.localStorage.setItem("atlas.layout.version.*", "1");

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(2));
    const note = await screen.findByRole("status", { name: "Rebalanced" });
    expect(note).toHaveTextContent("The map was rebalanced");
    expect([latestGraph().getNodeAttribute("e3", "x"), latestGraph().getNodeAttribute("e3", "y")]).not.toEqual([321, -54]);

    fireEvent.click(within(note).getByRole("button", { name: "Put back" }));
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(3));
    expect([latestGraph().getNodeAttribute("e3", "x"), latestGraph().getNodeAttribute("e3", "y")]).toEqual([321, -54]);
    expect(atlasLayout()?.kept).toBe(true);
  });

  it("UX-GRAPH-1: a map with a few new points goes straight back to its kept spots, without a fresh layout", async () => {
    const ids = mockStar(40);
    const first = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    expect(atlasLayout()?.kept).toBe(false);
    first.unmount();
    cleanup();
    const kept = JSON.parse(window.localStorage.getItem("atlas.positions.*")!) as Record<string, [number, number]>;

    // Two new points (within the allowance): the kept layout is put back.
    mockStar(42);
    const second = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(2));
    expect(atlasLayout()?.kept).toBe(true);
    expect(latestGraph().hasNode("e41")).toBe(true);
    for (const id of ids) {
      expect([latestGraph().getNodeAttribute(id, "x"), latestGraph().getNodeAttribute(id, "y")], id).toEqual(kept[id]);
    }
    second.unmount();
    cleanup();

    // Many new points at once: laid out again.
    mockStar(42 + keptMissingAllowance(42) + 1);
    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(3));
    expect(atlasLayout()?.kept).toBe(false);
  });

  it("UX-GRAPH-1: Put back to a layout from before regions brings it back without regions", async () => {
    window.localStorage.setItem("atlas.exp.layout", "r2");
    mockStar(12);
    const first = renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(1));
    first.unmount();
    cleanup();
    // A layout kept from before regions and before the current layout version.
    window.localStorage.removeItem("atlas.regions.*");
    window.localStorage.setItem("atlas.layout.version.*", "1");

    renderWithQuery(<AtlasView />);
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(2));
    expect(window.localStorage.getItem("atlas.regions.*")).not.toBeNull();
    // The rebalance kept the region-less layout as the one to put back.
    const done = await screen.findByRole("status", { name: "Rebalanced" });
    fireEvent.click(within(done).getByRole("button", { name: "Put back" }));
    await waitFor(() => expect(capturedSigmaInstances).toHaveLength(3));
    expect(atlasLayout()).toMatchObject({ kept: true, regionless: true });
    expect(latestGraph().getNodeAttribute("e1", "region")).toBeUndefined();
    expect(window.localStorage.getItem("atlas.regions.*")).toBeNull();
  });

  it("UX-GRAPH-1: the laying-out note clears when a worker run is cut short by a smaller map", async () => {
    const posted: unknown[] = [];
    vi.stubGlobal("Worker", class {
      onmessage: unknown = null;
      onerror: unknown = null;
      postMessage(data: unknown) { posted.push(data); }
      terminate() {}
    });
    try {
      withMemoryLayerOn();
      const ids = mockStar(1450);
      mockMemories(
        Array.from({ length: 100 }, (_, i) => makeMemory({ source_id: `m${i}`, title: `Memory ${i}` })),
        Array.from({ length: 100 }, (_, i) => ({ memory_id: `m${i}`, entity_id: ids[i % ids.length]! })),
      );
      renderWithQuery(<AtlasView />);
      await waitFor(() => expect(posted).toHaveLength(1));
      expect(screen.getByText(i18n.t("atlas.layingOut"))).toBeInTheDocument();
      // Memories off: the map falls under the worker size and is laid out here.
      fireEvent.click(displayControl("Memories"));
      await waitFor(() => expect(capturedSigmaInstances.length).toBeGreaterThan(0));
      await waitFor(() => expect(screen.queryByText(i18n.t("atlas.layingOut"))).toBeNull());
      expect(posted).toHaveLength(1);
    } finally {
      vi.unstubAllGlobals();
    }
  }, 30_000);
});
