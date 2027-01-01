// SPDX-License-Identifier: AGPL-3.0-only
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, waitFor, cleanup, fireEvent } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { PageMap, PageMapNode, PageOutlineNode } from "../../lib/tauri";
import PageCanvas, { strokeCenterY, strokeStartX, treeEnds, withLineStroke } from "./PageCanvas";
import { DIMMED_OPACITY, underlineInk } from "./canvas/CanvasNode";
import { clearTrail, hopBack, takePendingJump } from "../../lib/pageMap/doorTrail";

// React Flow measures its container, and jsdom reports 0x0 — it would render
// no nodes at all. The module is faked down to "render each node through the
// registered node type", which keeps the real CanvasNode (and therefore the
// real accept/dismiss/navigate wiring) under test. Geometry is covered
// separately and without a renderer in app/ui/lib/pageMap/tree.test.ts.
//
// The stub deliberately does NOT simulate dragging. Whether a drag tracks the
// cursor depends on React Flow's own controlled-flow contract, which a stub
// cannot re-prove — that one is verified by dragging in the running app.
// Selection is simulated, because the keyboard shortcuts are meaningless
// without it.
const { fitViewSpy } = vi.hoisted(() => ({ fitViewSpy: vi.fn() }));

vi.mock("@xyflow/react", async () => {
  const React = await import("react");
  return {
    ReactFlow: ({
      nodes,
      edges,
      nodeTypes,
      nodesDraggable,
      onNodesChange,
      onNodeDragStop,
      onNodeDoubleClick,
      onNodeContextMenu,
      onPaneContextMenu,
      onConnectEnd,
      selectionOnDrag,
      zoomOnDoubleClick,
      panOnScroll,
    }: any) => (
      <div
        data-testid="react-flow"
        data-edge-ids={edges.map((e: any) => e.id).join(",")}
        data-edge-dashed={edges.filter((e: any) => e.style?.strokeDasharray).map((e: any) => e.id).join(",")}
        data-edge-outer={JSON.stringify(edges.filter((e: any) => e.data?.outer).map((e: any) => e.data.outer))}
        data-nodes-draggable={String(nodesDraggable)}
        // The pointer model is a set of props, so the props are what a test can
        // check. Whether the rubber band actually draws is React Flow's job.
        data-selection-on-drag={String(!!selectionOnDrag)}
        data-zoom-on-double-click={String(!!zoomOnDoubleClick)}
        data-pan-on-scroll={String(!!panOnScroll)}
      >
        <button
          aria-label="pane contextmenu"
          onClick={() =>
            onPaneContextMenu?.({
              preventDefault() {},
              clientX: 40,
              clientY: 50,
            })
          }
        />
        {nodes.map((n: any) => {
          const NodeComponent = nodeTypes[n.type];
          return (
            <div
              key={n.id}
              // The real class name, because PageCanvas's own double-click
              // handler uses `closest(".react-flow__node")` to tell a box from
              // the empty canvas behind it.
              className="react-flow__node"
              data-testid="rf-node"
              data-node-id={n.id}
              data-x={n.position?.x}
              data-y={n.position?.y}
              data-w={n.data?.width}
              data-h={n.data?.height}
            >
              <button
                aria-label={`contextmenu ${n.id}`}
                onClick={() =>
                  onNodeContextMenu?.(
                    { preventDefault() {}, clientX: 10, clientY: 20 },
                    n,
                  )
                }
              />
              <button
                aria-label={`doubleclick ${n.id}`}
                onClick={() => onNodeDoubleClick?.({}, n)}
              />
              {/* Releasing a connector: once over empty canvas (React Flow
                  reports the attempt as invalid), once onto another box. */}
              <button
                aria-label={`connectend empty ${n.id}`}
                onClick={() =>
                  onConnectEnd?.(
                    { clientX: 300, clientY: 400 },
                    { isValid: false, fromNode: { id: n.id } },
                  )
                }
              />
              <button
                aria-label={`connectend onto box ${n.id}`}
                onClick={() =>
                  onConnectEnd?.(
                    { clientX: 300, clientY: 400 },
                    { isValid: true, fromNode: { id: n.id } },
                  )
                }
              />
              <button
                aria-label={`drag ${n.id}`}
                onClick={() => {
                  // What a real drop does: React Flow commits the position
                  // through onNodesChange, then reports the drag ended.
                  const moved = { ...n, position: { x: 999, y: 999 } };
                  onNodesChange?.([
                    { id: n.id, type: "position", position: moved.position },
                  ]);
                  onNodeDragStop?.({}, moved);
                }}
              />
              <button
                aria-label={`drop at ${n.id}`}
                onClick={() => {
                  // Dropped with the pointer where the test put it.
                  const at = (globalThis as any).__dropAt ?? { x: 0, y: 0 };
                  onNodeDragStop?.({ clientX: at.x, clientY: at.y }, n);
                }}
              />
              <button
                aria-label={`select ${n.id}`}
                onClick={() =>
                  // Real React Flow emits a change for every node on a single
                  // click, deselecting the others. Emitting only the new
                  // selection would leave two boxes selected at once, which is
                  // a state the app never actually sees.
                  onNodesChange?.(
                    nodes.map((m: any) => ({
                      id: m.id,
                      type: "select",
                      selected: m.id === n.id,
                    })),
                  )
                }
              />
              <NodeComponent id={n.id} data={n.data} selected={n.selected} />
            </div>
          );
        })}
      </div>
    ),
    ReactFlowProvider: ({ children }: any) => <>{children}</>,
    Background: () => null,
    Controls: ({ children }: any) => <>{children}</>,
    ControlButton: ({ children, ...props }: any) => <button type="button" {...props}>{children}</button>,
    Handle: () => null,
    Position: { Top: "top", Bottom: "bottom", Left: "left", Right: "right" },
    useReactFlow: () => ({
      getViewport: () => ({ x: 0, y: 0, zoom: 1 }),
      // Identity is the right stub: the mapping is React Flow's, and the code
      // under test only cares that the click point comes back as flow coords.
      screenToFlowPosition: (p: { x: number; y: number }) => p,
      fitView: fitViewSpy,
      setCenter: vi.fn(),
      getZoom: () => 1,
    }),
    useNodesState: (initial: any) => {
      const [ns, setNs] = React.useState(initial);
      const onNodesChange = React.useCallback((changes: any[]) => {
        setNs((cur: any[]) =>
          cur.map((n) => {
            const c = changes.find((ch) => ch.id === n.id);
            if (!c) return n;
            if (c.type === "select") return { ...n, selected: c.selected };
            if (c.type === "position" && c.position) return { ...n, position: c.position };
            return n;
          }),
        );
      }, []);
      return [ns, setNs, onNodesChange];
    },
  };
});

vi.mock("../../lib/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/tauri")>()),
  getPageMap: vi.fn(),
  patchPageMapNode: vi.fn(),
  putPageMapLayout: vi.fn(),
  createPageMapNode: vi.fn(),
  improvePageMap: vi.fn(),
  deletePageMapNode: vi.fn(),
  getPage: vi.fn(),
  updatePage: vi.fn(),
}));

class ResizeObserverStub {
  observe() {}
  unobserve() {}
  disconnect() {}
}
vi.stubGlobal("ResizeObserver", ResizeObserverStub);

function node(o: Partial<PageMapNode> & { id: string }): PageMapNode {
  return {
    id: o.id,
    parent_id: o.parent_id ?? null,
    rank: o.rank ?? 0,
    ref_kind: o.ref_kind ?? "memory",
    ref_id: o.ref_id ?? o.id,
    label: o.label ?? null,
    status: o.status ?? "active",
    pinned: false,
    placed: false,
    collapsed: false,
    x: null,
    y: null,
    width: null,
    height: null,
    ref_state: o.ref_state ?? "live",
  };
}

function makeMap(o: Partial<PageMap> = {}): PageMap {
  return {
    page_id: "p1",
    revision: 7,
    map_schema: 1,
    viewport: null,
    nodes: [
      node({ id: "n_root", ref_kind: "page", ref_id: "p1" }),
      node({ id: "n_mem", parent_id: "n_root", rank: 0, ref_kind: "memory", ref_id: "mem_1" }),
      node({ id: "n_sug", parent_id: "n_root", rank: 1, ref_kind: "entity", ref_id: "ent_1", status: "suggested" }),
      node({ id: "n_sec", parent_id: "n_root", rank: 2, ref_kind: "section", ref_id: "sec_1", label: "Open questions" }),
      node({ id: "n_dead", parent_id: "n_root", rank: 3, ref_kind: "memory", ref_id: "mem_gone", ref_state: "dangling" }),
    ],
    edges: [
      { id: "edge_cross", from_node: "n_mem", to_node: "n_sug", kind: "link", label: null, status: "active" },
      { id: "edge_ghost", from_node: "n_mem", to_node: "n_absent", kind: "link", label: null, status: "active" },
    ],
    ...o,
  };
}

const overrides = new Map([
  ["page:p1", "Page One"],
  ["memory:mem_1", "Memory one"],
  ["entity:ent_1", "Entity one"],
  ["memory:mem_gone", "Gone memory"],
]);

const handlers = {
  onMemoryClick: vi.fn(),
  onPageClick: vi.fn(),
  onEntityClick: vi.fn(),
};

function renderCanvas() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return {
    user: userEvent.setup(),
    ...render(
      <QueryClientProvider client={client}>
        <PageCanvas
          pageId="p1"
          pageTitle="Page One"
          labelOverrides={overrides}
          {...handlers}
        />
      </QueryClientProvider>,
    ),
  };
}

async function tauri() {
  return await import("../../lib/tauri");
}

const surface = () => screen.getByRole("region", { name: "Canvas for Page One" });

// Suggestions start hidden, so a page opens on what the user actually put
// there. Anything testing one has to reveal them the way a user does.
async function revealSuggestions(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: "Add related memories" }));
}

beforeEach(() => {
  vi.clearAllMocks();
  clearTrail();
  try {
    localStorage.clear();
  } catch {
    // storage is only a convenience
  }
  if (typeof HTMLDialogElement !== "undefined") {
    if (!HTMLDialogElement.prototype.showModal) {
      HTMLDialogElement.prototype.showModal = function () { this.setAttribute("open", ""); };
    }
    if (!HTMLDialogElement.prototype.close) {
      HTMLDialogElement.prototype.close = function () { this.removeAttribute("open"); };
    }
  }
});
afterEach(() => cleanup());

describe("PageCanvas", () => {
  it.each(["Enter", " ", "Tab"])("leaves %s to a focused page control", async (key) => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    renderCanvas();
    await screen.findByText("Page One");
    render(<button type="button">Back to page</button>);
    const control = screen.getByRole("button", { name: "Back to page" });
    control.focus();

    expect(fireEvent.keyDown(control, { key })).toBe(true);
    expect(document.querySelector(".page-canvas-node-name input")).toBeNull();
  });

  it("leaves selected nodes untouched by neighboring page menus and page shortcuts", async () => {
    const { getPageMap, deletePageMapNode, patchPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    (deletePageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();
    await user.click(await screen.findByRole("button", { name: "select n_sec" }));
    const node = screen.getByTestId("react-flow").querySelector('[data-node-id="n_sec"]')!;
    const position = { x: node.getAttribute("data-x"), y: node.getAttribute("data-y") };
    render(<><div role="menu"><button role="menuitem">Page information</button></div><p tabIndex={0}>Readable center page</p></>);
    const menuItem = screen.getByRole("menuitem", { name: "Page information" });
    menuItem.focus();
    for (const key of ["ArrowDown", "Delete", "Backspace", "F2", "Enter", "Tab", "Escape"]) {
      expect(fireEvent.keyDown(menuItem, { key })).toBe(true);
    }
    const note = screen.getByText("Readable center page");
    note.focus();
    expect(fireEvent.keyDown(note, { key: "a", metaKey: true })).toBe(true);
    expect(fireEvent.keyDown(note, { key: "a", ctrlKey: true })).toBe(true);
    expect(fireEvent.keyDown(document.body, { key: "Delete" })).toBe(true);
    expect(node).toHaveAttribute("data-x", position.x);
    expect(node).toHaveAttribute("data-y", position.y);
    expect(document.querySelector(".page-canvas-node-name input")).toBeNull();
    expect(deletePageMapNode).not.toHaveBeenCalled();
    expect(patchPageMapNode).not.toHaveBeenCalled();

    // Blank map pointer reentry restores surface focus and the same selection.
    fireEvent.pointerDown(screen.getByTestId("react-flow"));
    expect(surface()).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(node).toHaveAttribute("data-x", String(Number(position.x) + 8));
    await user.keyboard("{Delete}");
    await waitFor(() => expect(deletePageMapNode).toHaveBeenCalledWith("p1", "n_sec", { base_revision: 7 }));
  });

  it("preserves native control focus on pointer reentry and ignores composing map keys", async () => {
    const { getPageMap, deletePageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    const { user } = renderCanvas();
    await user.click(await screen.findByRole("button", { name: "select n_sec" }));
    const control = surface();
    control.focus();
    fireEvent.pointerDown(control);
    expect(control).toHaveFocus();
    expect(fireEvent.keyDown(surface(), { key: "Delete", isComposing: true })).toBe(true);
    expect(deletePageMapNode).not.toHaveBeenCalled();
    fireEvent.keyDown(surface(), { key: "F2" });
    const field = await screen.findByRole("textbox", { name: "Section name" });
    field.focus();
    fireEvent.pointerDown(field);
    expect(field).toHaveFocus();
    expect(fireEvent.keyDown(field, { key: "Delete" })).toBe(true);
    expect(deletePageMapNode).not.toHaveBeenCalled();
  });

  it("renders one node per live map node, resolving labels the daemon left null", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    const { user } = renderCanvas();
    await revealSuggestions(user);

    expect(await screen.findByText("Page One")).toBeTruthy();
    expect(screen.getByText("Memory one")).toBeTruthy();
    expect(screen.getByText("Entity one")).toBeTruthy();
    // section nodes carry their own label and must not be overridden
    expect(screen.getByText("Open questions")).toBeTruthy();
    expect(screen.getAllByTestId("rf-node")).toHaveLength(5);
  });

  it("adds a first independent idea without writing the page body", async () => {
    const { getPageMap, createPageMapNode, updatePage } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({
      revision: 0,
      map_schema: 1,
      independent_ideas: true,
      nodes: [],
      edges: [],
    }));
    (createPageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({
      revision: 1,
      node: node({ id: "idea-1", ref_kind: "idea", label: "Question" }),
    });
    const { user } = renderCanvas();

    await screen.findByText("Start a mind map");
    const region = screen.getByRole("region", { name: "Canvas for Page One" });
    expect(region).toHaveAttribute("tabindex", "0");
    fireEvent.pointerDown(region);
    expect(region).toHaveFocus();
    expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull();
    for (const modifiers of [{ ctrlKey: true }, { metaKey: true }, { altKey: true }, { shiftKey: true }, { isComposing: true }]) {
      fireEvent.keyDown(region, { key: "n", ...modifiers });
      expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull();
    }
    fireEvent.keyDown(region, { key: "n" });
    expect(screen.getByRole("textbox", { name: "Node name" })).toHaveFocus();
    expect(screen.queryByRole("button", { name: /new node/i })).toBeNull();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull();
    fireEvent.keyDown(surface(), { key: "n" });
    const input = screen.getByRole("textbox", { name: "Node name" });
    expect(input).toHaveFocus();
    await user.type(input, "Question");
    await user.click(screen.getByRole("button", { name: "Add node" }));

    await waitFor(() => expect(createPageMapNode).toHaveBeenCalledTimes(1));
    const [targetPageId, body] = (createPageMapNode as ReturnType<typeof vi.fn>).mock.calls[0]!;
    expect(targetPageId).toBe("p1");
    expect(body).toEqual({
      base_revision: 0,
      ref_kind: "idea",
      ref_id: expect.any(String),
      label: "Question",
    });
    expect(body).not.toHaveProperty("parent_id");
    expect(updatePage).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull());
  });

  it("opens node entry on demand and dismisses it with Escape or Cancel", async () => {
    const { getPageMap, createPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({
      revision: 0,
      map_schema: 1,
      independent_ideas: true,
      nodes: [],
      edges: [],
    }));
    const { user } = renderCanvas();

    await screen.findByText("Start a mind map");
    expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull();
    fireEvent.keyDown(surface(), { key: "n" });
    const input = screen.getByRole("textbox", { name: "Node name" });
    expect(input).toHaveFocus();
    await user.type(input, "Discard this draft");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull();
    expect(surface()).toHaveFocus();

    fireEvent.keyDown(surface(), { key: "n" });
    await user.type(screen.getByRole("textbox", { name: "Node name" }), "Cancel this draft");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull();
    expect(createPageMapNode).not.toHaveBeenCalled();
  });

  it("reuses an idea draft ref id after an uncertain create response", async () => {
    const { getPageMap, createPageMapNode, patchPageMapNode, updatePage } = await tauri();
    const emptyMap = makeMap({
      revision: 0,
      map_schema: 1,
      independent_ideas: true,
      nodes: [],
      edges: [],
    });
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(emptyMap);
    (createPageMapNode as ReturnType<typeof vi.fn>)
      .mockRejectedValueOnce(new Error("response lost"))
      .mockResolvedValueOnce({ revision: 2, node: node({ id: "idea-1", ref_kind: "idea", ref_id: "placeholder", label: "Question" }) });
    (patchPageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({
      revision: 3,
      node: node({ id: "idea-1", ref_kind: "idea", ref_id: "placeholder", label: "Edited question" }),
    });
    const { user } = renderCanvas();

    await screen.findByText("Start a mind map");
    fireEvent.keyDown(surface(), { key: "n" });
    const input = screen.getByRole("textbox", { name: "Node name" });
    await user.type(input, "Question");
    await user.click(screen.getByRole("button", { name: "Add node" }));
    await screen.findByRole("alert");
    expect(input).toHaveValue("Question");
    const firstRefId = (createPageMapNode as ReturnType<typeof vi.fn>).mock.calls[0]![1].ref_id;
    await user.clear(input);
    await user.type(input, "Edited question");
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({
      revision: 1,
      map_schema: 1,
      independent_ideas: true,
      nodes: [
        node({ id: "n_root", ref_kind: "page", ref_id: "p1" }),
        node({ id: "idea-1", parent_id: "n_root", ref_kind: "idea", ref_id: firstRefId, label: "Question" }),
      ],
      edges: [],
    }));

    await user.click(screen.getByRole("button", { name: "Add node" }));
    await waitFor(() => expect(createPageMapNode).toHaveBeenCalledTimes(2));
    const first = (createPageMapNode as ReturnType<typeof vi.fn>).mock.calls[0]![1];
    const second = (createPageMapNode as ReturnType<typeof vi.fn>).mock.calls[1]![1];
    expect(first.ref_id).toBe(second.ref_id);
    expect(second.label).toBe("Edited question");
    expect(patchPageMapNode).toHaveBeenCalledWith("p1", "idea-1", {
      base_revision: 2,
      label: "Edited question",
    });
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull());
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("preserves an uncertain idea draft and ref id when entry is dismissed", async () => {
    const { getPageMap, createPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({
      revision: 0,
      map_schema: 1,
      independent_ideas: true,
      nodes: [],
      edges: [],
    }));
    (createPageMapNode as ReturnType<typeof vi.fn>)
      .mockRejectedValueOnce(new Error("response lost"))
      .mockResolvedValueOnce({ revision: 2, node: node({ id: "idea-1", ref_kind: "idea", label: "Question" }) });
    const { user } = renderCanvas();

    await screen.findByText("Start a mind map");
    fireEvent.keyDown(surface(), { key: "n" });
    const input = screen.getByRole("textbox", { name: "Node name" });
    await user.type(input, "Question");
    await user.click(screen.getByRole("button", { name: "Add node" }));
    await screen.findByRole("alert");
    const firstRefId = (createPageMapNode as ReturnType<typeof vi.fn>).mock.calls[0]![1].ref_id;

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull();
    expect(surface()).toHaveFocus();
    fireEvent.keyDown(surface(), { key: "n" });
    const reopenedInput = screen.getByRole("textbox", { name: "Node name" });
    expect(reopenedInput).toHaveValue("Question");
    await user.click(screen.getByRole("button", { name: "Add node" }));

    await waitFor(() => expect(createPageMapNode).toHaveBeenCalledTimes(2));
    expect((createPageMapNode as ReturnType<typeof vi.fn>).mock.calls[1]![1].ref_id).toBe(firstRefId);
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull());
  });

  it("explains when the runtime cannot store independent ideas", async () => {
    const { getPageMap, createPageMapNode, updatePage } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({
      revision: 0,
      nodes: [],
      edges: [],
    }));
    renderCanvas();

    await screen.findByText("Start a mind map");
    expect(screen.queryByRole("textbox", { name: "Node name" })).toBeNull();
    fireEvent.keyDown(surface(), { key: "n" });
    expect(await screen.findByText("New nodes require a newer Wenlan runtime.")).toBeTruthy();
    expect(createPageMapNode).not.toHaveBeenCalled();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("derives tree edges under a tree- prefix and drops cross-links with a missing endpoint", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    const { user } = renderCanvas();
    await revealSuggestions(user);

    const flow = await screen.findByTestId("react-flow");
    const ids = (flow.getAttribute("data-edge-ids") ?? "").split(",");
    expect(ids).toContain("tree-n_mem");
    expect(ids).toContain("edge_cross");
    expect(ids).not.toContain("edge_ghost");
  });

  it("shows the daemon-too-old empty state when the endpoint is missing", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockRejectedValue(
      JSON.stringify({ status: 404, error: "no route" }),
    );
    renderCanvas();

    expect(
      await screen.findByText("Canvas needs a newer local runtime"),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("offers a retry on any other load failure", async () => {
    const { getPageMap } = await tauri();
    const mock = getPageMap as ReturnType<typeof vi.fn>;
    mock.mockRejectedValue(new Error("transport died"));
    const { user } = renderCanvas();

    expect(await screen.findByText("Could not load the canvas")).toBeTruthy();
    mock.mockResolvedValue(makeMap());
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Memory one")).toBeTruthy();
  });

  it("keeps an empty map manually startable without persistent actions", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(
      makeMap({ revision: 0, independent_ideas: true, nodes: [], edges: [] }),
    );
    renderCanvas();

    expect(await screen.findByRole("region", { name: "Canvas for Page One" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /new node|generate|improve/i })).toBeNull();
  });

  it("renders a newer map schema read-only, with every mutation control gone", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ map_schema: 3 }));
    renderCanvas();

    expect(await screen.findByText("Read-only")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /new node/i })).toBeNull();
    expect(screen.queryByRole("button", { name: "Accept" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
    // The shortcuts are hidden too: advertising keys that do nothing is worse
    // than showing none.
    expect(screen.queryByRole("button", { name: "Canvas shortcuts" })).toBeNull();
    expect(screen.queryByRole("note", { name: "Canvas shortcuts" })).toBeNull();
    expect(screen.getByTestId("react-flow").getAttribute("data-nodes-draggable")).toBe("false");
  });

  it("UX-VIEW-4 accepts a suggestion against the map's current revision", async () => {
    const { getPageMap, patchPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    (patchPageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();
    await revealSuggestions(user);

    await user.click(await screen.findByRole("button", { name: "Accept" }));
    expect(patchPageMapNode).toHaveBeenCalledWith("p1", "n_sug", {
      base_revision: 7,
      status: "active",
    });
  });

  it("UX-VIEW-4 keeping a guessed box keeps its line too", async () => {
    const { getPageMap } = await tauri();
    const withBox = (status: "suggested" | "active") => makeMap({
      nodes: [
        node({ id: "n_root", ref_kind: "page", ref_id: "p1" }),
        node({ id: "n_mem", parent_id: "n_root", ref_kind: "memory", ref_id: "mem_1" }),
        node({ id: "n_guess", parent_id: "n_root", rank: 1, ref_kind: "page", ref_id: "p9", label: "Linked", status }),
      ],
      edges: [
        { id: "edge_root", from_node: "n_root", to_node: "n_guess", kind: "suggested", label: null, status: "suggested" },
        { id: "edge_side", from_node: "n_mem", to_node: "n_guess", kind: "suggested", label: null, status: "suggested" },
      ],
    });
    const flow = async (name: string) => (await screen.findByTestId("react-flow")).getAttribute(name)?.split(",") ?? [];

    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(withBox("suggested"));
    const first = renderCanvas();
    await revealSuggestions(first.user);
    await waitFor(async () => expect(await flow("data-edge-dashed")).toEqual(["edge_root", "edge_side"]));
    first.unmount();

    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(withBox("active"));
    renderCanvas();
    await waitFor(async () => expect(await flow("data-edge-ids")).toContain("edge_side"));
    expect(await flow("data-edge-dashed")).toEqual([""]);
    // The tree's own line already joins the kept box to its page.
    expect(await flow("data-edge-ids")).not.toContain("edge_root");
  });

  it("dismisses a suggestion without also navigating to it", async () => {
    const { getPageMap, patchPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    (patchPageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();
    await revealSuggestions(user);

    await user.click(await screen.findByRole("button", { name: "Dismiss" }));
    expect(patchPageMapNode).toHaveBeenCalledWith("p1", "n_sug", {
      base_revision: 7,
      status: "dismissed",
    });
    expect(handlers.onEntityClick).not.toHaveBeenCalled();
  });

  it("navigates by ref_kind, and does nothing for a section node", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    const { user } = renderCanvas();
    await revealSuggestions(user);

    await user.click(await screen.findByText("Memory one"));
    expect(handlers.onMemoryClick).toHaveBeenCalledWith("mem_1");
    await user.click(screen.getByText("Entity one"));
    expect(handlers.onEntityClick).toHaveBeenCalledWith("ent_1");
    await user.click(screen.getByText("Page One"));
    expect(handlers.onPageClick).toHaveBeenCalledWith("p1");

    await user.click(screen.getByText("Open questions"));
    expect(handlers.onMemoryClick).toHaveBeenCalledTimes(1);
    expect(handlers.onEntityClick).toHaveBeenCalledTimes(1);
    expect(handlers.onPageClick).toHaveBeenCalledTimes(1);
  });

  it("focuses a heading's branch, dims the rest, and lets go on Escape", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(
      makeMap({
        nodes: [node({ id: "n_root", ref_kind: "page", ref_id: "p1" })],
        edges: [],
        outline: [
          { id: "h:a", parent_id: null, kind: "heading", label: "Alpha", text: "Alpha" },
          { id: "h:a#1", parent_id: "h:a", kind: "item", label: "Alpha item", text: "Alpha item" },
          { id: "h:b", parent_id: null, kind: "heading", label: "Beta", text: "Beta" },
        ],
      }),
    );
    const { user } = renderCanvas();
    // The box is the nearest ancestor of the label that carries an opacity.
    const box = (label: string) => {
      let el: HTMLElement | null = screen.getByText(label);
      while (el && !el.style.opacity) el = el.parentElement;
      return el!;
    };
    await screen.findByText("Alpha");
    expect(box("Beta").style.opacity).toBe("1");

    await user.click(screen.getByText("Alpha"));
    await waitFor(() => expect(box("Beta").style.opacity).toBe("0.28"));
    // Escape has to reach the map even where a click does not focus a button.
    expect(document.activeElement).toBe(surface());
    expect(box("Alpha").style.opacity).toBe("1");
    expect(box("Alpha item").style.opacity).toBe("1");

    fireEvent.keyDown(surface(), { key: "Escape" });
    await waitFor(() => expect(box("Beta").style.opacity).toBe("1"));

    // An Escape with nothing focused still lets go, and stays on the page.
    await user.click(screen.getByText("Alpha"));
    await waitFor(() => expect(box("Beta").style.opacity).toBe("0.28"));
    (document.activeElement as HTMLElement | null)?.blur();
    expect(fireEvent.keyDown(document.body, { key: "Escape" })).toBe(false);
    await waitFor(() => expect(box("Beta").style.opacity).toBe("1"));
  });

  it("walks the page's lines with the arrow keys and shuts a branch from its arrow", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(
      makeMap({
        nodes: [node({ id: "n_root", ref_kind: "page", ref_id: "p1" })],
        edges: [],
        outline: [
          { id: "h:a", parent_id: null, kind: "heading", label: "Alpha", text: "Alpha" },
          { id: "h:a#1", parent_id: "h:a", kind: "item", label: "Alpha item", text: "Alpha item" },
          { id: "h:b", parent_id: null, kind: "heading", label: "Beta", text: "Beta" },
        ],
      }),
    );
    const { user } = renderCanvas();
    await screen.findByText("Alpha");
    const ringed = (label: string) => {
      let el: HTMLElement | null = screen.getByText(label);
      while (el && !el.style.opacity) el = el.parentElement;
      return (el?.style.boxShadow ?? "").includes("2px");
    };

    await user.click(screen.getByLabelText("select outline:h:a"));
    await waitFor(() => expect(ringed("Alpha")).toBe(true));
    fireEvent.keyDown(surface(), { key: "ArrowDown" });
    await waitFor(() => expect(ringed("Beta")).toBe(true));
    expect(ringed("Alpha")).toBe(false);
    fireEvent.keyDown(surface(), { key: "ArrowUp" });
    await waitFor(() => expect(ringed("Alpha")).toBe(true));
    fireEvent.keyDown(surface(), { key: "ArrowRight" });
    await waitFor(() => expect(ringed("Alpha item")).toBe(true));
    fireEvent.keyDown(surface(), { key: "ArrowLeft" });
    await waitFor(() => expect(ringed("Alpha")).toBe(true));
    fireEvent.keyDown(surface(), { key: "ArrowLeft" });
    await waitFor(() => expect(ringed("Page One")).toBe(true));

    await user.click(screen.getByRole("button", { name: "Fold everything under Alpha" }));
    await waitFor(() => expect(screen.queryByText("Alpha item")).toBeNull());
    await user.click(screen.getByRole("button", { name: "Show what is under Alpha" }));
    await screen.findByText("Alpha item");
  });

  it("UX-VIEW-8 writes renames, new lines and deletes from the map into the page, and takes them back", async () => {
    const { getPageMap, getPage, updatePage } = await tauri();
    const body = ["# Alpha", "", "- one", "- two", "", "# Beta", "", "Last."].join("\n");
    let content = body;
    let version = 4;
    (getPageMap as ReturnType<typeof vi.fn>).mockImplementation(async () =>
      makeMap({
        nodes: [node({ id: "n_root", ref_kind: "page", ref_id: "p1" })],
        edges: [],
        page_version: version,
        // Read from the page as it stands, the way the daemon does.
        outline: [
          { id: "h:a", parent_id: null, kind: "heading", label: "Alpha", text: "Alpha", line: 0 },
          { id: "h:a#1", parent_id: "h:a", kind: "item", label: "one", text: "one", line: 2 },
          { id: "h:b", parent_id: null, kind: "heading", label: "Beta", text: "Beta", line: content.split("\n").indexOf("# Beta") },
        ].filter((line) => line.line >= 0) as PageOutlineNode[],
      }),
    );
    (getPage as ReturnType<typeof vi.fn>).mockImplementation(async () => ({ id: "p1", content, version }));
    (updatePage as ReturnType<typeof vi.fn>).mockImplementation(async (input: { content: string; expectedVersion: number }) => {
      expect(input.expectedVersion).toBe(version);
      content = input.content;
      version += 1;
      return { outcome: "saved" };
    });
    const { user } = renderCanvas();
    await screen.findByText("Alpha");

    // F2 renames the line in the page, keeping it a heading.
    await user.click(screen.getByLabelText("select outline:h:a"));
    fireEvent.keyDown(surface(), { key: "F2" });
    const field = await screen.findByDisplayValue("Alpha");
    await user.clear(field);
    await user.type(field, "Alpha two{Enter}");
    await waitFor(() => expect(content.split("\n")[0]).toBe("# Alpha two"));
    expect(await screen.findByRole("button", { name: "Undo" })).toBeTruthy();

    // Enter on an item writes the next item of the same list.
    await user.click(screen.getByLabelText("select outline:h:a#1"));
    fireEvent.keyDown(surface(), { key: "Enter" });
    const added = await screen.findByPlaceholderText("New line");
    await user.type(added, "one and a half{Enter}");
    await waitFor(() => expect(content.split("\n").slice(2, 5)).toEqual(["- one", "- one and a half", "- two"]));

    // Delete takes the whole heading section out of the page.
    await user.click(screen.getByLabelText("select outline:h:b"));
    fireEvent.keyDown(surface(), { key: "Delete" });
    await waitFor(() => expect(content).not.toContain("Beta"));
    expect(content).not.toContain("Last.");

    // Cmd+Z puts each change back, newest first.
    fireEvent.keyDown(surface(), { key: "z", metaKey: true });
    await waitFor(() => expect(content).toContain("# Beta"));
    fireEvent.keyDown(surface(), { key: "z", metaKey: true });
    await waitFor(() => expect(content).not.toContain("one and a half"));
    await user.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(content).toBe(body));
  });

  it("UX-VIEW-8 moves lines of the page with Option-arrow and by dragging onto another line", async () => {
    const { getPageMap, getPage, updatePage } = await tauri();
    let content = ["# Alpha", "", "- one", "- two", "", "# Beta", "", "- three"].join("\n");
    let version = 1;
    // The outline as the daemon reads it from the page: headings, items under them.
    const outlineOf = (body: string) => {
      const out: PageOutlineNode[] = [];
      let heading: string | null = null;
      body.split("\n").forEach((raw, line) => {
        const h = /^# (.*)$/.exec(raw);
        const item = /^- (.*)$/.exec(raw);
        if (h) {
          heading = `h:${h[1]}`;
          out.push({ id: heading, parent_id: null, kind: "heading", label: h[1], text: h[1], line } as PageOutlineNode);
        } else if (item) {
          out.push({ id: `i:${item[1]}`, parent_id: heading, kind: "item", label: item[1], text: item[1], line } as PageOutlineNode);
        }
      });
      return out;
    };
    (getPageMap as ReturnType<typeof vi.fn>).mockImplementation(async () =>
      makeMap({
        nodes: [node({ id: "n_root", ref_kind: "page", ref_id: "p1" })],
        edges: [],
        page_version: version,
        outline: outlineOf(content),
      }),
    );
    (getPage as ReturnType<typeof vi.fn>).mockImplementation(async () => ({ id: "p1", content, version }));
    (updatePage as ReturnType<typeof vi.fn>).mockImplementation(async (input: { content: string }) => {
      content = input.content;
      version += 1;
      return { outcome: "saved" };
    });
    const { user } = renderCanvas();
    await screen.findByText("one");

    await user.click(screen.getByLabelText("select outline:i:one"));
    fireEvent.keyDown(surface(), { key: "ArrowDown", altKey: true });
    await waitFor(() => expect(content.split("\n").slice(2, 4)).toEqual(["- two", "- one"]));

    // Dropped on the middle of a heading: the item goes under it.
    const beta = screen.getAllByTestId("rf-node").find((el) => el.dataset.nodeId === "outline:h:Beta")!;
    (globalThis as any).__dropAt = {
      x: Number(beta.dataset.x) + Number(beta.dataset.w) / 2,
      y: Number(beta.dataset.y) + Number(beta.dataset.h) / 2,
    };
    await user.click(screen.getByLabelText("drop at outline:i:two"));
    await waitFor(() => expect(content).toBe(["# Alpha", "", "- one", "", "# Beta", "", "- three", "- two"].join("\n")));
    (globalThis as any).__dropAt = undefined;

    // Dropped on empty canvas: nothing in the page changes.
    const writes = (updatePage as ReturnType<typeof vi.fn>).mock.calls.length;
    await user.click(screen.getByLabelText("drop at outline:i:one"));
    expect((updatePage as ReturnType<typeof vi.fn>).mock.calls.length).toBe(writes);
  });

  it("UX-VIEW-8 keeps the moved line picked when a link box has the same words", async () => {
    const { getPageMap, getPage, updatePage } = await tauri();
    let content = ["- one", "- two", "- three"].join("\n");
    let version = 1;
    // A link written above the lines is a box of its own with no line (UX-VIEW-4).
    const outlineOf = (body: string): PageOutlineNode[] => [
      { id: "l#1", parent_id: null, kind: "item", label: "one", text: "See one first." } as PageOutlineNode,
      ...body.split("\n").map((raw, line) => ({ id: `i:${raw.slice(2)}`, parent_id: null, kind: "item", label: raw.slice(2), text: raw.slice(2), line }) as PageOutlineNode),
    ];
    (getPageMap as ReturnType<typeof vi.fn>).mockImplementation(async () =>
      makeMap({ nodes: [node({ id: "n_root", ref_kind: "page", ref_id: "p1" })], edges: [], page_version: version, outline: outlineOf(content) }),
    );
    (getPage as ReturnType<typeof vi.fn>).mockImplementation(async () => ({ id: "p1", content, version }));
    (updatePage as ReturnType<typeof vi.fn>).mockImplementation(async (input: { content: string }) => {
      content = input.content;
      version += 1;
      return { outcome: "saved" };
    });
    const { user } = renderCanvas();
    await screen.findByText("two");

    await user.click(screen.getByLabelText("select outline:i:one"));
    fireEvent.keyDown(surface(), { key: "ArrowDown", altKey: true });
    await waitFor(() => expect(content).toBe(["- two", "- one", "- three"].join("\n")));
    await waitFor(() => expect(getPageMap as ReturnType<typeof vi.fn>).toHaveBeenCalledTimes(2));
    await new Promise((done) => setTimeout(done, 50));
    fireEvent.keyDown(surface(), { key: "ArrowDown", altKey: true });
    await waitFor(() => expect(content).toBe(["- two", "- three", "- one"].join("\n")));
  });

  it("shows the map down to a level with Option-digit and finds a line with /", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(
      makeMap({
        nodes: [node({ id: "n_root", ref_kind: "page", ref_id: "p1" })],
        edges: [],
        outline: [
          { id: "h:a", parent_id: null, kind: "heading", label: "Alpha", text: "Alpha" },
          { id: "h:a1", parent_id: "h:a", kind: "heading", label: "Alpha one", text: "Alpha one" },
          { id: "h:a1#1", parent_id: "h:a1", kind: "item", label: "Deep thing", text: "Deep thing" },
          { id: "h:b", parent_id: null, kind: "heading", label: "Beta", text: "Beta" },
        ],
      }),
    );
    renderCanvas();
    await screen.findByText("Deep thing");

    fireEvent.keyDown(surface(), { key: "¡", code: "Digit1", altKey: true });
    await waitFor(() => expect(screen.queryByText("Alpha one")).toBeNull());
    expect(screen.getByText("Beta")).toBeTruthy();
    fireEvent.keyDown(surface(), { key: "™", code: "Digit2", altKey: true });
    await screen.findByText("Alpha one");
    expect(screen.queryByText("Deep thing")).toBeNull();
    fitViewSpy.mockClear();
    fireEvent.keyDown(surface(), { key: "º", code: "Digit0", altKey: true });
    await screen.findByText("Deep thing");
    // The map refits once to the new, larger layout.
    await waitFor(() => expect(fitViewSpy).toHaveBeenCalledTimes(1));
    expect(fitViewSpy).toHaveBeenCalledWith(expect.objectContaining({ maxZoom: 1, padding: 0.15 }));

    // Shut again, then find the deep line: its branch opens and it is picked.
    fireEvent.keyDown(surface(), { key: "¡", code: "Digit1", altKey: true });
    await waitFor(() => expect(screen.queryByText("Deep thing")).toBeNull());
    fireEvent.keyDown(surface(), { key: "/" });
    const field = await screen.findByRole("searchbox", { name: "Find on the map" });
    fireEvent.change(field, { target: { value: "deep" } });
    expect(screen.getByText("1")).toBeTruthy();
    fireEvent.keyDown(field, { key: "Enter" });
    await screen.findByText("Deep thing");
    expect(screen.getByText("1 of 1")).toBeTruthy();
    fireEvent.keyDown(field, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("searchbox")).toBeNull());
  });

  it("UX-VIEW-8 refuses a map edit when the page changed since the map was read", async () => {
    const { getPageMap, getPage, updatePage } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(
      makeMap({
        nodes: [node({ id: "n_root", ref_kind: "page", ref_id: "p1" })],
        edges: [],
        page_version: 2,
        outline: [{ id: "h:a", parent_id: null, kind: "heading", label: "Alpha", text: "Alpha", line: 0 }],
      }),
    );
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValue({ id: "p1", content: "# Alpha", version: 3 });
    const { user } = renderCanvas();
    await screen.findByText("Alpha");
    await user.click(screen.getByLabelText("select outline:h:a"));
    fireEvent.keyDown(surface(), { key: "Delete" });
    expect(await screen.findByText(/page changed a moment ago/i)).toBeTruthy();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("says out loud when the object behind a node is gone", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    renderCanvas();

    expect(
      await screen.findByRole("button", {
        name: "Gone memory — what this node points at is gone",
      }),
    ).toBeTruthy();
  });

  it("recovers from a 409 by refetching and telling the user", async () => {
    const { getPageMap, patchPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    (patchPageMapNode as ReturnType<typeof vi.fn>).mockRejectedValue(
      JSON.stringify({ status: 409, error: "revision moved" }),
    );
    const { user } = renderCanvas();
    await revealSuggestions(user);

    await user.click(await screen.findByRole("button", { name: "Accept" }));
    expect(
      await screen.findByText(
        "This canvas changed somewhere else. Your last move was not saved.",
      ),
    ).toBeTruthy();
    await waitFor(() =>
      expect((getPageMap as ReturnType<typeof vi.fn>).mock.calls.length).toBeGreaterThan(1),
    );
  });

  it("shows the suggestions it is hiding before asking the AI for more", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    const { user } = renderCanvas();

    const chip = await screen.findByRole("button", { name: "Add related memories" });
    expect(screen.queryByText("Entity one")).toBeNull();

    await user.click(chip);
    expect(await screen.findByText("Entity one")).toBeTruthy();
    // Shown suggestions trade the button for keep-all and hide.
    expect(screen.queryByRole("button", { name: "Add related memories" })).toBeNull();
    expect(screen.getByRole("button", { name: "Keep all" })).toBeTruthy();
  });

  it("keeps the cluster clean when the map has nothing suggested", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(
      makeMap({
        nodes: makeMap().nodes.filter((n) => n.status !== "suggested"),
        edges: [],
      }),
    );
    renderCanvas();

    expect(await screen.findByRole("region", { name: "Canvas for Page One" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /suggestion/ })).toBeNull();
  });

  it("tells the user which keys do what, on request", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    const { user } = renderCanvas();

    const toggle = await screen.findByRole("button", { name: "Canvas shortcuts" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("note", { name: "Canvas shortcuts" })).toBeNull();

    await user.click(toggle);
    const hints = await screen.findByRole("note", { name: "Canvas shortcuts" });
    expect(hints.textContent).toContain("Tab");
    expect(hints.textContent).toContain("Add child");
    expect(hints.textContent).toContain("F2");
    expect(hints.textContent).toContain("Rename");
    // The one thing the keys themselves cannot tell you.
    expect(hints.textContent).toContain("Nodes stay in this mind map without changing the page.");
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
  });

  it("closes the shortcut panel on Escape and hands focus back", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    const { user } = renderCanvas();

    const toggle = await screen.findByRole("button", { name: "Canvas shortcuts" });
    await user.click(toggle);
    expect(await screen.findByRole("note", { name: "Canvas shortcuts" })).toBeTruthy();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("note", { name: "Canvas shortcuts" })).toBeNull();
    expect(document.activeElement).toBe(toggle);
  });

  it("opens and closes the shortcut panel on Shift+/", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    renderCanvas();
    await screen.findByText("Page One");
    expect(screen.queryByRole("note", { name: "Canvas shortcuts" })).toBeNull();

    fireEvent.keyDown(surface(), { key: "?", code: "Slash", shiftKey: true });
    expect(await screen.findByRole("note", { name: "Canvas shortcuts" })).toBeTruthy();
    // The panel documents the key that opens it, or the key is undiscoverable.
    expect(
      screen.getByRole("note", { name: "Canvas shortcuts" }).textContent,
    ).toContain("Shift /");

    fireEvent.keyDown(surface(), { key: "?", code: "Slash", shiftKey: true });
    expect(screen.queryByRole("note", { name: "Canvas shortcuts" })).toBeNull();
  });

  // The running app cannot prove these: fitView animates through
  // requestAnimationFrame, which a backgrounded tab suspends outright, so the
  // viewport never moves there no matter who calls it.
  it("frames the whole map on Shift+1", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    renderCanvas();
    await screen.findByText("Page One");
    fitViewSpy.mockClear();

    fireEvent.keyDown(surface(), { key: "!", code: "Digit1", shiftKey: true });
    // No `nodes` key at all — passing it as undefined means "fit exactly these",
    // and an empty list frames nothing.
    //
    // Framed, not bare: the key, the fit button and the menu item are one
    // command, and reaching React Flow's defaults separately made them disagree.
    expect(fitViewSpy).toHaveBeenCalledWith({
      maxZoom: 1,
      padding: 0.15,
      duration: 200,
    });
  });

  it("frames only what is selected on Shift+2", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    const { user } = renderCanvas();
    await screen.findByText("Page One");

    await user.click(await screen.findByRole("button", { name: "select n_sec" }));
    fitViewSpy.mockClear();
    fireEvent.keyDown(surface(), { key: "@", code: "Digit2", shiftKey: true });

    const arg = fitViewSpy.mock.calls[0]?.[0];
    expect(arg.duration).toBe(200);
    expect(arg.nodes.length).toBeGreaterThan(0);
  });

  it("falls back to framing everything when Shift+2 has no selection", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    renderCanvas();
    await screen.findByText("Page One");
    fitViewSpy.mockClear();

    fireEvent.keyDown(surface(), { key: "@", code: "Digit2", shiftKey: true });
    expect(fitViewSpy).toHaveBeenCalledWith({
      maxZoom: 1,
      padding: 0.15,
      duration: 200,
    });
  });

  it.each(["Tab", "Enter"] as const)(
    "creates an independent idea through the %s canvas path without writing the page",
    async (key) => {
    const { getPageMap, createPageMapNode, updatePage } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    (createPageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({ revision: 8, node: node({ id: "new-idea", ref_kind: "idea" }) });
    const { user } = renderCanvas();

    await screen.findByText("Page One");
    if (key === "Tab") {
      fireEvent.keyDown(surface(), { key });
    } else {
      // Enter starts a sibling draft from a selected child, attached to the
      // child's parent (the page root).
      await user.click(screen.getByRole("button", { name: "select n_sec" }));
      fireEvent.keyDown(surface(), { key });
    }
    const field = await screen.findByRole("textbox", { name: "Name this node" });
    await user.type(field, "New thought{Enter}");

    await waitFor(() => expect(createPageMapNode).toHaveBeenCalledTimes(1));
    expect(createPageMapNode).toHaveBeenCalledWith("p1", expect.objectContaining({
      base_revision: 7,
      parent_id: "n_root",
      ref_kind: "idea",
      ref_id: expect.stringMatching(/^[0-9a-f-]{36}$/u),
      label: "New thought",
    }));
    expect(updatePage).not.toHaveBeenCalled();
    },
  );

  it("keeps an empty idea draft local until it has a non-empty name", async () => {
    const { getPageMap, createPageMapNode, updatePage } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    const { user } = renderCanvas();

    await screen.findByText("Page One");
    fireEvent.keyDown(surface(), { key: "Tab" });
    const field = await screen.findByRole("textbox", { name: "Name this node" });
    await user.type(field, "   {Enter}");

    expect(screen.getByRole("textbox", { name: "Name this node" })).toBeTruthy();
    expect(createPageMapNode).not.toHaveBeenCalled();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("reuses a canvas idea draft ref id after a create error", async () => {
    const { getPageMap, createPageMapNode, patchPageMapNode, updatePage } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    (createPageMapNode as ReturnType<typeof vi.fn>)
      .mockRejectedValueOnce(new Error("response lost"))
      .mockResolvedValueOnce({ revision: 8, node: node({ id: "retry-idea", ref_kind: "idea", ref_id: "placeholder", label: "Retry this thought" }) });
    (patchPageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({
      revision: 9,
      node: node({ id: "retry-idea", ref_kind: "idea", ref_id: "placeholder", label: "Edited thought" }),
    });
    const { user } = renderCanvas();

    await screen.findByText("Page One");
    fireEvent.keyDown(surface(), { key: "Tab" });
    const field = await screen.findByRole("textbox", { name: "Name this node" });
    await user.type(field, "Retry this thought{Enter}");
    await screen.findByText("That change could not be saved.");
    const firstRefId = (createPageMapNode as ReturnType<typeof vi.fn>).mock.calls[0]![1].ref_id;
    await user.clear(screen.getByRole("textbox", { name: "Name this node" }));
    await user.type(screen.getByRole("textbox", { name: "Name this node" }), "Edited thought");
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({
      revision: 8,
      independent_ideas: true,
      nodes: [
        node({ id: "n_root", ref_kind: "page", ref_id: "p1" }),
        node({ id: "retry-idea", parent_id: "n_root", ref_kind: "idea", ref_id: firstRefId, label: "Retry this thought" }),
      ],
      edges: [],
    }));

    await user.click(screen.getByRole("button", { name: "Save name" }));
    await waitFor(() => expect(createPageMapNode).toHaveBeenCalledTimes(2));
    expect((createPageMapNode as ReturnType<typeof vi.fn>).mock.calls[1]![1].ref_id).toBe(firstRefId);
    expect((createPageMapNode as ReturnType<typeof vi.fn>).mock.calls[1]![1].label).toBe("Edited thought");
    expect(patchPageMapNode).toHaveBeenCalledWith("p1", "retry-idea", {
      base_revision: 8,
      label: "Edited thought",
    });
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("adds under the selected box, not the root", async () => {
    const { getPageMap, getPage, updatePage, createPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    (createPageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();

    await user.click(await screen.findByRole("button", { name: "select n_sec" }));
    fireEvent.keyDown(surface(), { key: "Tab" });
    await user.type(
      await screen.findByRole("textbox", { name: "Name this node" }),
      "Deeper{Enter}",
    );

    await waitFor(() =>
      expect(createPageMapNode).toHaveBeenCalledWith(
        "p1",
        expect.objectContaining({ parent_id: "n_sec", ref_kind: "idea", ref_id: expect.any(String) }),
      ),
    );
    expect(getPage).not.toHaveBeenCalled();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("renames the selected box on F2 without touching its ref", async () => {
    const { getPageMap, patchPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    (patchPageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();

    await user.click(await screen.findByRole("button", { name: "select n_sec" }));
    fireEvent.keyDown(surface(), { key: "F2" });
    const field = await screen.findByRole("textbox", { name: "Section name" });
    await user.clear(field);
    await user.type(field, "Still open{Enter}");

    expect(patchPageMapNode).toHaveBeenCalledWith("p1", "n_sec", {
      base_revision: 7,
      label: "Still open",
    });
  });

  it("keeps a rename draft on blur and after a failed explicit save", async () => {
    const { getPageMap, patchPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    (patchPageMapNode as ReturnType<typeof vi.fn>).mockRejectedValue(new Error("offline"));
    const { user } = renderCanvas();

    await user.click(await screen.findByRole("button", { name: "select n_sec" }));
    fireEvent.keyDown(surface(), { key: "F2" });
    const field = await screen.findByRole("textbox", { name: "Section name" });
    await user.clear(field);
    await user.type(field, "Still here");
    fireEvent.blur(field);

    expect(patchPageMapNode).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Section name" })).toHaveValue("Still here");

    await user.click(screen.getByRole("button", { name: "Save name" }));
    await waitFor(() => expect(patchPageMapNode).toHaveBeenCalledTimes(1));
    expect(await screen.findByRole("textbox", { name: "Section name" })).toHaveValue("Still here");

    field.focus();
    fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(patchPageMapNode).toHaveBeenCalledTimes(2));
    expect(patchPageMapNode).toHaveBeenLastCalledWith("p1", "n_sec", {
      base_revision: 7,
      label: "Still here",
    });
  });

  it("deletes the selected box, but refuses to delete the page itself", async () => {
    const { getPageMap, deletePageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    (deletePageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();

    await user.click(await screen.findByRole("button", { name: "select n_root" }));
    fireEvent.keyDown(surface(), { key: "Delete" });
    expect(
      await screen.findByText("The center box is the page itself. It can't be deleted."),
    ).toBeTruthy();
    expect(deletePageMapNode).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "select n_sec" }));
    fireEvent.keyDown(surface(), { key: "Delete" });
    await waitFor(() =>
      expect(deletePageMapNode).toHaveBeenCalledWith("p1", "n_sec", { base_revision: 7 }),
    );
  });

  it("says what a delete destroyed, since nothing can bring it back", async () => {
    // Backspace is the delete key on a Mac keyboard, it takes the box's whole
    // subtree, and the daemon's tombstones are terminal — the section cannot be
    // re-added under the same name. This was the quietest keystroke on the
    // surface and the most expensive: the success handler clears the notice
    // area, so a permanent destruction reported nothing at all.
    const { getPageMap, deletePageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    (deletePageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();

    await user.click(await screen.findByRole("button", { name: "select n_sec" }));
    fireEvent.keyDown(surface(), { key: "Backspace" });

    expect(
      await screen.findByText("Deleted “Open questions”. This can't be undone."),
    ).toBeTruthy();
  });

  it("counts the boxes that went with it when a delete takes a subtree", async () => {
    const { getPageMap, deletePageMapNode } = await tauri();
    const base = makeMap();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(
      makeMap({
        nodes: [
          ...base.nodes,
          node({
            id: "n_kid",
            parent_id: "n_sec",
            rank: 0,
            ref_kind: "section",
            ref_id: "sec_2",
            label: "Nested",
          }),
        ],
      }),
    );
    (deletePageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();

    await user.click(await screen.findByRole("button", { name: "select n_sec" }));
    fireEvent.keyDown(surface(), { key: "Delete" });

    // The count is what came with it, not the total — "and the 1 box inside it"
    // is the part a person could not have predicted from what they selected.
    expect(
      await screen.findByText(
        "Deleted “Open questions” and the 1 box inside it. This can't be undone.",
      ),
    ).toBeTruthy();
  });

  it("keeps a drop that lands while the previous save is still in flight", async () => {
    const { getPageMap, putPageMapLayout } = await tauri();
    // The second read is what the daemon returns once the layout PUT landed:
    // n_sec now has a stored position. Returning a byte-identical map instead
    // would prove nothing — TanStack keeps the old object under structural
    // sharing, so no resync would happen at all and both boxes would "pass".
    const stored = makeMap({
      nodes: makeMap().nodes.map((n) =>
        n.id === "n_sec" ? { ...n, placed: true, x: 40, y: 40 } : n,
      ),
    });
    (getPageMap as ReturnType<typeof vi.fn>)
      .mockResolvedValueOnce(makeMap())
      .mockResolvedValue(stored);
    let release: () => void = () => {};
    (putPageMapLayout as ReturnType<typeof vi.fn>).mockImplementation(
      () => new Promise((resolve) => {
        release = () => resolve(stored);
      }),
    );
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    await user.click(screen.getByRole("button", { name: "drag n_sec" }));
    // The debounced PUT goes out and hangs, standing in for a slow daemon.
    await waitFor(() => expect(putPageMapLayout).toHaveBeenCalledTimes(1), {
      timeout: 3000,
    });
    // A second drop lands before that PUT comes back.
    await user.click(screen.getByRole("button", { name: "drag n_mem" }));
    release();

    // The refetch behind the completed save must not undo the second drop.
    // n_sec is the control: its save DID complete, so it goes back to taking
    // the server's (unplaced, radial) position rather than 999.
    await waitFor(() => {
      const flow = screen.getByTestId("react-flow");
      expect(
        flow.querySelector('[data-node-id="n_mem"]')?.getAttribute("data-x"),
      ).toBe("999");
      expect(
        flow.querySelector('[data-node-id="n_sec"]')?.getAttribute("data-x"),
      ).not.toBe("999");
    });
  });

  it("says it is loading rather than showing an empty frame", async () => {
    // A never-resolving fetch is the only way to hold the pending state still:
    // a resolved mock skips straight past it, which is how a canvas that
    // rendered nothing at all while it loaded passed review for so long.
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockReturnValue(
      new Promise(() => {}),
    );
    renderCanvas();

    const status = await screen.findByRole("status");
    expect(status.textContent).toContain("Loading canvas");
  });

  it("keeps the draft box when focus is taken before anything is typed", async () => {
    // Releasing a connector drag mounts the draft and then React Flow takes
    // focus back for the pane, which blurs the name field with nothing in it.
    // That blur is not the user saying "never mind" — dropping the draft here
    // is what made a dragged-out box vanish the instant it appeared.
    const { getPageMap, createPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    renderCanvas();

    await screen.findByText("Page One");
    fireEvent.keyDown(surface(), { key: "Tab" });
    const field = await screen.findByRole("textbox", { name: "Name this node" });
    fireEvent.blur(field, { target: { value: "" } });

    expect(
      screen.queryByRole("textbox", { name: "Name this node" }),
    ).toBeTruthy();
    expect(createPageMapNode).not.toHaveBeenCalled();
  });

  it("keeps a named draft on blur and commits only after explicit confirmation", async () => {
    const { getPageMap, createPageMapNode, updatePage } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    (createPageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();

    await screen.findByText("Page One");
    fireEvent.keyDown(surface(), { key: "Tab" });
    const field = await screen.findByRole("textbox", { name: "Name this node" });
    await user.type(field, "Draft survives");
    fireEvent.blur(field);

    expect(createPageMapNode).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Name this node" })).toHaveValue("Draft survives");

    await user.click(screen.getByRole("button", { name: "Save name" }));
    await waitFor(() => expect(createPageMapNode).toHaveBeenCalledTimes(1));
    expect(createPageMapNode).toHaveBeenCalledWith("p1", expect.objectContaining({ label: "Draft survives" }));
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("drops the draft box on Escape without writing anything", async () => {
    const { getPageMap, createPageMapNode, updatePage } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    const { user } = renderCanvas();

    await screen.findByText("Page One");
    fireEvent.keyDown(surface(), { key: "Tab" });
    const field = await screen.findByRole("textbox", { name: "Name this node" });
    await user.type(field, "Never mind{Escape}");

    await waitFor(() =>
      expect(screen.queryByRole("textbox", { name: "Name this node" })).toBeNull(),
    );
    expect(createPageMapNode).not.toHaveBeenCalled();
    expect(updatePage).not.toHaveBeenCalled();
  });
});

describe("PageCanvas direct manipulation", () => {
  // root -> branch -> leaf, so a delete has something to cascade through.
  function nestedMap(options: Partial<PageMap> = {}): PageMap {
    return makeMap({
      independent_ideas: true,
      nodes: [
        node({ id: "n_root", ref_kind: "page", ref_id: "p1" }),
        node({
          id: "n_branch",
          parent_id: "n_root",
          ref_kind: "section",
          ref_id: "p1#branch",
          label: "Branch",
        }),
        node({
          id: "n_leaf",
          parent_id: "n_branch",
          ref_kind: "section",
          ref_id: "p1#leaf",
          label: "Leaf",
        }),
      ],
      edges: [],
      ...options,
    });
  }

  function menuItems() {
    return screen
      .getAllByRole("menuitem")
      .map((b) => b.textContent);
  }

  it("opens a compact canvas menu from Shift+F10 and starts a node draft without a toolbar", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    const { user } = renderCanvas();
    await screen.findByText("Page One");

    expect(screen.queryByRole("button", { name: /new node|improve|generate/i })).toBeNull();
    fireEvent.keyDown(surface(), { key: "F10", shiftKey: true });
    await screen.findByRole("menu", { name: "Canvas actions" });
    expect(menuItems()).toEqual(["New node", "Add related memories", "Select all"]);
    expect(screen.queryByRole("menuitem", { name: /fit/i })).toBeNull();
    await user.click(screen.getByRole("menuitem", { name: "New node" }));
    expect(await screen.findByRole("textbox", { name: "Name this node" })).toHaveFocus();
  });

  it("moves keyboard focus through the menu and restores it on Escape", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    renderCanvas();
    await screen.findByText("Page One");
    fireEvent.keyDown(surface(), { key: "ContextMenu" });
    await screen.findByRole("menu");
    const items = screen.getAllByRole("menuitem");
    expect(items[0]).toHaveFocus();
    fireEvent.keyDown(items[0]!, { key: "ArrowDown" });
    expect(items[1]).toHaveFocus();
    fireEvent.keyDown(items[1]!, { key: "Home" });
    expect(items[0]).toHaveFocus();
    fireEvent.keyDown(items[0]!, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await waitFor(() => expect(surface()).toHaveFocus());
  });

  it("takes a box's own label away while the map's menu is open, so it can't lie over it", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    const { user } = renderCanvas();
    const box = (await screen.findByText("Page One")).closest("button")!;
    expect(box).toHaveAttribute("title");
    await user.click(screen.getByLabelText("pane contextmenu"));
    await screen.findByRole("menu");
    expect(box).not.toHaveAttribute("title");
  });

  it("offers page-scoped Generate in an empty-map context menu", async () => {
    const { getPageMap, improvePageMap, updatePage } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(
      makeMap({ revision: 0, independent_ideas: true, nodes: [], edges: [] }),
    );
    (improvePageMap as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();
    const region = await screen.findByRole("region", { name: "Canvas for Page One" });
    fireEvent.contextMenu(region, { clientX: 100, clientY: 80 });
    await user.click(await screen.findByRole("menuitem", { name: "Add related memories" }));
    await waitFor(() => expect(improvePageMap).toHaveBeenCalledWith("p1"));
    expect(updatePage).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: /generate|improve/i })).toBeNull();
  });

  it("keeps Generate available from a populated map context menu", async () => {
    const { getPageMap, improvePageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    (improvePageMap as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();
    await screen.findByText("Page One");
    await user.click(screen.getByLabelText("pane contextmenu"));
    await user.click(screen.getByRole("menuitem", { name: "Add related memories" }));
    await waitFor(() => expect(improvePageMap).toHaveBeenCalledWith("p1"));
  });

  it("draws a box where the canvas was double-clicked", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap({ independent_ideas: true }));
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    expect(screen.queryByLabelText("Name this node")).toBeNull();
    await user.dblClick(screen.getByRole("region", { name: /Canvas for/ }));

    // The draft box is local until it is named — nothing has been created yet.
    expect(await screen.findByLabelText("Name this node")).toBeTruthy();
    const { createPageMapNode } = await tauri();
    expect(createPageMapNode).not.toHaveBeenCalled();
  });

  it("renames rather than drawing when the double-click lands on a box", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(nestedMap());
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    await user.click(screen.getByLabelText("doubleclick n_leaf"));
    const field = await screen.findByLabelText("Section name");
    expect((field as HTMLInputElement).value).toBe("Leaf");
  });

  it("offers open/rename/delete on a box and only safe verbs on the canvas", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(nestedMap());
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    await user.click(screen.getByLabelText("contextmenu n_leaf"));
    expect(menuItems()).toEqual(["Add child node", "Rename", "Delete"]);

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());

    await user.click(screen.getByLabelText("pane contextmenu"));
    expect(menuItems()).toEqual(["New node", "Add related memories", "Select all"]);
  });

  it("says so in the menu when deleting takes the boxes underneath too", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(nestedMap({ independent_ideas: undefined }));
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    await user.click(screen.getByLabelText("contextmenu n_branch"));
    expect(menuItems()).toContain("Delete, with everything inside");
  });

  it("never offers to delete the box that is the page itself", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(nestedMap());
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    await user.click(screen.getByLabelText("contextmenu n_root"));
    const items = menuItems();
    expect(items.some((label) => label?.startsWith("Delete"))).toBe(false);
  });

  it("tombstones a subtree leaf-first, so no live box is left without a parent", async () => {
    const { getPageMap, deletePageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(nestedMap());
    (deletePageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue(
      node({ id: "n_leaf", status: "dismissed" }),
    );
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    await user.click(screen.getByLabelText("contextmenu n_branch"));
    await user.click(
      screen.getByRole("menuitem", { name: "Delete, with everything inside" }),
    );

    await waitFor(() =>
      expect(deletePageMapNode).toHaveBeenCalledTimes(2),
    );
    const order = (
      deletePageMapNode as ReturnType<typeof vi.fn>
    ).mock.calls.map((c: unknown[]) => c[1]);
    // The child has to go first: the daemon does not cascade, and a live box
    // whose parent is a tombstone never renders again.
    expect(order).toEqual(["n_leaf", "n_branch"]);
  });

  it("says how many boxes it already destroyed when a subtree delete is cut short", async () => {
    const { getPageMap, deletePageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(nestedMap());
    // The leaf goes; the branch is refused because the canvas moved under us.
    // Tombstones are terminal, so the leaf is gone for good and saying only
    // "conflict" would hide that.
    (deletePageMapNode as ReturnType<typeof vi.fn>)
      .mockResolvedValueOnce(node({ id: "n_leaf", status: "dismissed" }))
      .mockRejectedValue(
        new Error(JSON.stringify({ status: 409, error: "revision mismatch" })),
      );
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    await user.click(screen.getByLabelText("contextmenu n_branch"));
    await user.click(
      screen.getByRole("menuitem", { name: "Delete, with everything inside" }),
    );

    const notice = await screen.findByRole("status");
    expect(notice.textContent).toContain("“Branch”");
    expect(notice.textContent).toContain("1 box was already deleted");
    expect(notice.textContent).toContain("1 left alone");
  });

  it("does not fall back to a page write on runtimes without independent idea support", async () => {
    const { getPageMap, getPage, updatePage, createPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(nestedMap({ independent_ideas: undefined }));
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    await user.click(screen.getByLabelText("connectend empty n_branch"));
    const notice = await screen.findByRole("status");
    expect(notice.textContent).toContain("New nodes require a newer Wenlan runtime.");
    expect(createPageMapNode).not.toHaveBeenCalled();
    expect(updatePage).not.toHaveBeenCalled();
    expect(getPage).not.toHaveBeenCalled();
  });

  it("keeps double-click for drawing and hands panning to scroll", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(makeMap());
    renderCanvas();
    const flow = await screen.findByTestId("react-flow");

    expect(flow.getAttribute("data-selection-on-drag")).toBe("true");
    expect(flow.getAttribute("data-pan-on-scroll")).toBe("true");
    // Otherwise the canvas zooms out from under the box being drawn.
    expect(flow.getAttribute("data-zoom-on-double-click")).toBe("false");
  });


  it("grows a child where the connector was let go on empty canvas", async () => {
    const { getPageMap, getPage, updatePage, createPageMapNode } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(nestedMap());
    (createPageMapNode as ReturnType<typeof vi.fn>).mockResolvedValue({});
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    await user.click(screen.getByLabelText("connectend empty n_branch"));
    const field = await screen.findByRole("textbox", { name: "Name this node" });
    await user.type(field, "Offshoot{Enter}");

    // The box hangs off the one the drag started from, not off the selection
    // and not off the page root.
    await waitFor(() =>
      expect(createPageMapNode).toHaveBeenCalledWith(
        "p1",
        expect.objectContaining({ parent_id: "n_branch", label: "Offshoot", ref_kind: "idea" }),
      ),
    );
    expect(getPage).not.toHaveBeenCalled();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("does nothing when the connector is dropped onto another box", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(nestedMap());
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    // Re-parenting by drag is deliberately not a thing yet, so a landed
    // connection must not quietly draw a box on top of the target either.
    await user.click(screen.getByLabelText("connectend onto box n_branch"));
    expect(screen.queryByRole("textbox", { name: "Name this node" })).toBeNull();
  });

  it("nudges the selected box with the arrow keys", async () => {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockResolvedValue(nestedMap());
    const { user } = renderCanvas();
    await screen.findByTestId("react-flow");

    await user.click(screen.getByLabelText("select n_leaf"));
    const before = Number(
      screen
        .getByTestId("react-flow")
        .querySelector('[data-node-id="n_leaf"]')
        ?.getAttribute("data-x"),
    );

    // Nudging with a menu open has to close it: it is anchored to a box that
    // is about to move out from under it.
    await user.click(screen.getByLabelText("contextmenu n_leaf"));
    expect(screen.getByRole("menu")).toBeTruthy();
    fireEvent.keyDown(screen.getByRole("region", { name: /Canvas for/ }), {
      key: "ArrowRight",
    });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());

    await waitFor(() => {
      const after = Number(
        screen
          .getByTestId("react-flow")
          .querySelector('[data-node-id="n_leaf"]')
          ?.getAttribute("data-x"),
      );
      expect(after).toBe(before + 8);
    });
  });
});

// Links on a page become doors (UX-VIEW-9).
describe("PageCanvas doors", () => {
  const link = (page_id: string | undefined, title: string, extra: object = {}) => ({
    target: title,
    title,
    ...(page_id ? { page_id } : {}),
    ...extra,
  });
  const centre = (): PageMap =>
    makeMap({
      nodes: [node({ id: "n_root", ref_kind: "page", ref_id: "p1" })],
      edges: [],
      outline: [
        { id: "h:m", parent_id: null, kind: "heading", label: "Method", text: "Method" },
        { id: "h:m#1", parent_id: "h:m", kind: "item", label: "Pomodoro", text: "Pomodoro", line: 2, links: [link("p2", "Pomodoro", { whole_line: true, space: "Work" })] },
        { id: "h:m#2", parent_id: "h:m", kind: "item", label: "see Notes and Pomodoro", text: "see Notes and Pomodoro", line: 3, links: [link("p3", "Notes"), link("p2", "Pomodoro")] },
        { id: "h:m#3", parent_id: "h:m", kind: "item", label: "Missing", text: "Missing", line: 4, links: [link(undefined, "Missing", { whole_line: true })] },
        { id: "h:o", parent_id: null, kind: "heading", label: "Other", text: "Other" },
        { id: "h:o#1", parent_id: "h:o", kind: "item", label: "Page One", text: "Page One", line: 7, links: [link("p1", "Page One", { whole_line: true })] },
      ],
    });
  const pomodoro = (): PageMap => ({
    ...makeMap({ page_id: "p2", nodes: [], edges: [] }),
    outline: [
      { id: "h:why", parent_id: null, kind: "heading", label: "Why it works", text: "Why it works", anchor: "why-it-works", line: 0 },
      { id: "h:why#1", parent_id: "h:why", kind: "item", label: "Short bursts", text: "Short bursts", line: 2 },
      { id: "h:how", parent_id: null, kind: "heading", label: "How to start", text: "How to start", line: 4, links: [link("p4", "Focus"), link("p1", "Page One")] },
    ],
  });
  const empty = (id: string): PageMap => ({ ...makeMap({ page_id: id, nodes: [], edges: [] }), outline: [] });

  async function setup(extra: Partial<React.ComponentProps<typeof PageCanvas>> = {}, pageId = "p1", title = "Page One", centreMap?: PageMap) {
    const { getPageMap } = await tauri();
    (getPageMap as ReturnType<typeof vi.fn>).mockImplementation(async (id: string) =>
      id === "p1" ? (centreMap ?? centre()) : id === "p2" ? pomodoro() : empty(id),
    );
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    return {
      user: userEvent.setup(),
      ...render(
        <QueryClientProvider client={client}>
          <PageCanvas pageId={pageId} pageTitle={title} labelOverrides={overrides} {...handlers} {...extra} />
        </QueryClientProvider>,
      ),
    };
  }
  // The page the centre map was read from, so its own lines can be changed here.
  const written = ["## Method", "", "- [[Pomodoro]]", "- see [[Notes]] and [[Pomodoro]]", "- [[Missing]]", "", "## Other", "- [[Page One]]"];
  async function setupEditable() {
    const { getPage, updatePage } = await tauri();
    (getPage as ReturnType<typeof vi.fn>).mockResolvedValue({ id: "p1", version: 1, content: written.join("\n") });
    (updatePage as ReturnType<typeof vi.fn>).mockResolvedValue({ outcome: "saved" });
    return setup({}, "p1", "Page One", { ...centre(), page_version: 1 });
  }
  const ringed = (label: string) => {
    let el: HTMLElement | null = screen.getByText(label);
    while (el && !el.style.opacity) el = el.parentElement;
    return (el?.style.boxShadow ?? "").includes("2px");
  };
  const foreign = "outline:in:h:m#1|";
  const canvasRegion = () => screen.getByRole("region", { name: /Canvas for/ });

  it("UX-VIEW-9 draws a link to a page as a door and leaves an unresolved link as text", async () => {
    await setup();
    await screen.findByRole("button", { name: "Open “Pomodoro” here" });
    // The whole-line door keeps its line, so move and delete still reach it.
    expect(screen.getByTestId("react-flow").querySelector('[data-node-id="outline:h:m#1"]')).not.toBeNull();
    // A link inside other text becomes one more door under its heading.
    expect(screen.getByRole("button", { name: "Open “Notes” here" })).toBeTruthy();
    // A link that reaches no page is the item's plain text.
    expect(screen.getByText("Missing")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Open “Missing” here" })).toBeNull();
    // Hovering a page in another Space says which.
    expect(screen.getByTitle("In Space Work")).toBeTruthy();
  });

  it("UX-VIEW-9 opens a door in place with only the other page's headings, read-only", async () => {
    const { getPageMap, getPage, patchPageMapNode, deletePageMapNode, updatePage } = await tauri();
    const { user } = await setupEditable();
    await user.click(await screen.findByRole("button", { name: "Open “Pomodoro” here" }));
    await screen.findByText("Why it works");
    expect(getPageMap).toHaveBeenCalledWith("p2");
    expect(screen.getByText("How to start")).toBeTruthy();
    // Items wait for one more click on their heading.
    expect(screen.queryByText("Short bursts")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Show what is under Why it works" }));
    await screen.findByText("Short bursts");

    // Nothing there can be renamed, moved or deleted from this map.
    await user.click(screen.getByLabelText(`doubleclick ${foreign}h:why`));
    expect(document.querySelector(".page-canvas-node-name input")).toBeNull();
    // Renaming a line starts by reading the page.
    expect(getPage).not.toHaveBeenCalled();
    await user.click(screen.getByLabelText(`select ${foreign}h:why`));
    fireEvent.keyDown(canvasRegion(), { key: "Delete" });
    // The centre's own line can be deleted, and it is the only one that is.
    await user.click(screen.getByLabelText("select outline:h:m#3"));
    fireEvent.keyDown(canvasRegion(), { key: "Delete" });
    await waitFor(() => expect((updatePage as ReturnType<typeof vi.fn>).mock.calls.map(([input]) => input.content))
      .toEqual([written.filter((line) => line !== "- [[Missing]]").join("\n")]));
    expect(patchPageMapNode).not.toHaveBeenCalled();
    expect(deletePageMapNode).not.toHaveBeenCalled();

    // A heading there opens that page at the heading.
    await user.click(screen.getByText("Why it works"));
    expect(handlers.onPageClick).toHaveBeenCalledWith("p2");
    expect(takePendingJump("p2")).toEqual({ pageId: "p2", text: "Why it works", heading: "Why it works" });
  });

  it("UX-VIEW-9 refuses to rename a door because that would rewrite the link", async () => {
    const { updatePage } = await tauri();
    const { user } = await setupEditable();
    await screen.findByRole("button", { name: "Open “Pomodoro” here" });
    await user.click(screen.getByLabelText("doubleclick outline:h:m#1"));
    expect(await screen.findByText("This line can only be changed in the page.")).toBeTruthy();
    expect(document.querySelector(".page-canvas-node-name input")).toBeNull();
    expect(updatePage).not.toHaveBeenCalled();
  });

  it("UX-VIEW-9 re-roots on a grey link and the bar returns to the page it came from", async () => {
    const onOpenPageMap = vi.fn();
    const { user, unmount } = await setup({ onOpenPageMap });
    await user.click(await screen.findByRole("button", { name: "Open “Pomodoro” here" }));
    await user.click(await screen.findByRole("button", { name: "Focus →" }));
    expect(onOpenPageMap).toHaveBeenCalledWith("p4");
    expect(hopBack("p4")).toEqual({ id: "p1", title: "Page One" });
    expect(hopBack("p1")).toBeNull();

    // The map of the page it led to offers the way back, with the map open.
    unmount();
    await setup({ onOpenPageMap }, "p4", "Focus");
    const back = await screen.findByRole("button", { name: "← Page One" });
    await userEvent.setup().click(back);
    expect(onOpenPageMap).toHaveBeenLastCalledWith("p1");
    expect(hopBack("p4")).toBeNull();
  });

  it("UX-VIEW-9 gives every line grown from another page the same tint, grey links included", async () => {
    const { user } = await setup();
    await user.click(await screen.findByRole("button", { name: "Open “Pomodoro” here" }));
    await user.click(await screen.findByRole("button", { name: "Show what is under Why it works" }));
    await screen.findByText("Short bursts");
    const boxOf = (name: string | RegExp) => (screen.getByRole("button", { name }).parentElement as HTMLElement);
    const item = boxOf("Short bursts");
    const link = boxOf("Focus →");
    expect(item.style.backgroundColor).toBe("var(--mem-linked-band)");
    expect(link.style.backgroundColor).toBe(item.style.backgroundColor);
    expect(link.style.border).toBe(item.style.border);
    // The link keeps its muted, underlined words.
    expect(screen.getByRole("button", { name: "Focus →" }).style.textDecoration).toBe("underline");
    // A link on the centre's own lines stays bare.
    expect(boxOf("Pomodoro ↗").style.backgroundColor).toBe("transparent");
  });

  it("UX-VIEW-9 puts the way back inside the map, not in a row above it that pushes the related-memories action down", async () => {
    const onOpenPageMap = vi.fn();
    const first = await setup({ onOpenPageMap });
    await first.user.click(await screen.findByRole("button", { name: "Open “Pomodoro” here" }));
    await first.user.click(await screen.findByRole("button", { name: "Focus →" }));
    first.unmount();
    await setup({ onOpenPageMap }, "p4", "Focus");
    const back = await screen.findByRole("button", { name: "← Page One" });
    expect(canvasRegion().contains(back)).toBe(true);
    expect(back.closest(".page-canvas-bar")?.parentElement).toBe(canvasRegion());
  });

  it("UX-VIEW-9 selects the root, and does not expand, on a link back to the centre", async () => {
    const { getPageMap } = await tauri();
    const { user } = await setup();
    await screen.findByText("Other");
    const calls = (getPageMap as ReturnType<typeof vi.fn>).mock.calls.length;
    await user.click(screen.getByRole("button", { name: "↩ Back to center" }));
    await waitFor(() => expect(ringed("Page One")).toBe(true));
    expect((getPageMap as ReturnType<typeof vi.fn>).mock.calls.length).toBe(calls);

    // Inside an opened door the same link reads the same way.
    await user.click(screen.getByRole("button", { name: "Open “Pomodoro” here" }));
    await screen.findByText("How to start");
    await user.click(screen.getByLabelText("select outline:h:o#1"));
    const inside = screen
      .getAllByRole("button", { name: "↩ Back to center" })
      .find((b) => b.closest("[data-node-id]")?.getAttribute("data-node-id")?.startsWith(foreign));
    expect(inside).toBeTruthy();
    await user.click(inside!);
    await waitFor(() => expect(ringed("Page One")).toBe(true));
  });

  it("UX-VIEW-9 draws the same page twice as a door and a grey copy, joined by a line only while picked", async () => {
    const { user } = await setup();
    await screen.findByRole("button", { name: "Open “Pomodoro” here" });
    const copy = screen.getByRole("button", { name: "Pomodoro ↗" });
    const edges = () => screen.getByTestId("react-flow").getAttribute("data-edge-ids") ?? "";
    expect(edges()).not.toContain("same-");

    await user.click(screen.getByLabelText("select outline:h:m#1"));
    await waitFor(() => expect(edges()).toContain("same-outline:door:h:m#2:1"));
    await user.click(screen.getByLabelText("select outline:h:o"));
    await waitFor(() => expect(edges()).not.toContain("same-"));
    await user.click(screen.getByLabelText("select outline:door:h:m#2:1"));
    await waitFor(() => expect(edges()).toContain("same-outline:door:h:m#2:1"));

    // Clicking the copy goes to the door and opens it.
    await user.click(copy);
    await screen.findByText("Why it works");
  });

  it("UX-VIEW-9 routes the same-page line outside the tree, past every box between its ends", async () => {
    const { user } = await setup();
    await screen.findByRole("button", { name: "Pomodoro ↗" });
    await user.click(screen.getByLabelText("select outline:h:m#1"));
    const outer = () => JSON.parse(screen.getByTestId("react-flow").getAttribute("data-edge-outer") ?? "[]");
    await waitFor(() => expect(outer()).toHaveLength(1));
    const [{ from, to, x }] = outer();
    const [top, bottom] = [Math.min(from.y, to.y), Math.max(from.y, to.y)];
    const rights = screen
      .getAllByTestId("rf-node")
      .map((el) => ({ right: Number(el.dataset.x) + Number(el.dataset.w), y: Number(el.dataset.y) + Number(el.dataset.h) / 2 }))
      .filter((b) => b.y >= top && b.y <= bottom)
      .map((b) => b.right);
    expect(rights.length).toBeGreaterThan(2);
    expect(x).toBe(Math.max(...rights) + 24);
  });

  it("UX-VIEW-9 makes a line with one link inside its text the door, not a second row", async () => {
    const map = centre();
    map.outline = [
      ...map.outline!,
      { id: "h:o#2", parent_id: "h:o", kind: "item", label: "參考 Focus", text: "參考 Focus", line: 9, links: [link("p4", "Focus")] },
    ];
    await setup({}, "p1", "Page One", map);
    await screen.findByText("參考 Focus");
    const flow = screen.getByTestId("react-flow");
    expect(flow.querySelector('[data-node-id="outline:h:o#2"]')).not.toBeNull();
    expect(screen.getByRole("button", { name: "Open “Focus” here" })).toBeTruthy();
    expect(flow.querySelector('[data-node-id^="outline:door:h:o#2"]')).toBeNull();
  });

  it("UX-VIEW-9 remembers which headings of an opened page were open, per centre page", async () => {
    const first = await setup();
    await first.user.click(await screen.findByRole("button", { name: "Open “Pomodoro” here" }));
    await first.user.click(await screen.findByRole("button", { name: "Show what is under Why it works" }));
    await screen.findByText("Short bursts");
    first.unmount();
    await setup();
    await screen.findByText("Short bursts");
  });

  it("UX-VIEW-9 keeps rendering when storage is blocked", async () => {
    const spy = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    try {
      await setup();
      await screen.findByText("Method");
    } finally {
      spy.mockRestore();
    }
  });

  it("UX-VIEW-9 keeps what a door grew when levels are shown with Option-digit", async () => {
    const { user } = await setup();
    await user.click(await screen.findByRole("button", { name: "Open “Pomodoro” here" }));
    await screen.findByText("How to start");
    fireEvent.keyDown(canvasRegion(), { key: "™", code: "Digit2", altKey: true });
    await waitFor(() => expect(screen.getByText("Method")).toBeTruthy());
    expect(screen.getByText("Why it works")).toBeTruthy();
    // Opening everything does not open the other page's headings either.
    fireEvent.keyDown(canvasRegion(), { key: "º", code: "Digit0", altKey: true });
    expect(screen.getByText("Why it works")).toBeTruthy();
    expect(screen.queryByText("Short bursts")).toBeNull();
    // Showing one level shuts the centre's own heading, and the door with it;
    // opening all again brings the door back as it was left.
    fireEvent.keyDown(canvasRegion(), { key: "¡", code: "Digit1", altKey: true });
    await waitFor(() => expect(screen.queryByText("Why it works")).toBeNull());
    fireEvent.keyDown(canvasRegion(), { key: "º", code: "Digit0", altKey: true });
    await screen.findByText("Why it works");
  });

  it("UX-VIEW-9 offers the big map from the center box", async () => {
    const onShowBigMap = vi.fn();
    const { user } = await setup({ onShowBigMap });
    await screen.findByText("Method");
    await user.click(screen.getByLabelText("contextmenu n_root"));
    await user.click(await screen.findByRole("menuitem", { name: "Show on the big map" }));
    expect(onShowBigMap).toHaveBeenCalled();
  });
});

describe("strokeCenterY", () => {
  // CanvasNode draws a line's underline as `inset 0 -Tpx 0` inside a 1px
  // transparent border, so its center is 1 + T/2 above the box's bottom edge.
  // The narrow map's guide lines must land there, not on the bottom edge.
  it("is the center of the underline, inside the border", () => {
    const box = { y: 100, height: 30 };
    expect(strokeCenterY({ ...box, depth: 2 })).toBe(100 + 15 - 1 - 0.75);
    expect(strokeCenterY({ ...box, depth: 3 })).toBe(100 + 15 - 1 - 0.5);
  });
});

describe("where a connector meets an underline", () => {
  const parent = { node: { id: "outline:h" }, depth: 2, x: 100, y: 0, width: 80, height: 30 };
  const child = { node: { id: "outline:h#1" }, depth: 3, x: 300, y: 50, width: 120, height: 30 };

  it("UX-VIEW-8 ends exactly where the underline starts, one px inside the border", () => {
    // The box's left edge is x 240; its underline is an inset shadow inside a 1px border.
    expect(strokeStartX(child)).toBe(241);
    expect(treeEnds(parent, child).toX).toBe(241);
    // And it leaves the parent where the parent's underline ends.
    expect(treeEnds(parent, child).fromX).toBe(100 + 40 - 1);
  });

  it("UX-VIEW-8 draws the connector in the underline's own ink, as thick and as opaque", () => {
    const surface = "#202430";
    const ink = "#8fb3ea";
    const look = withLineStroke({ style: { stroke: "red", strokeWidth: 1 } }, child, ink, surface, false);
    expect(look.style?.stroke).toBe(underlineInk(ink, surface));
    expect(look.style?.strokeWidth).toBe(1);
    expect(look.style?.opacity).toBeUndefined();
    expect(withLineStroke({}, { depth: 2 }, ink, surface, true).style).toMatchObject({ strokeWidth: 1.5, opacity: DIMMED_OPACITY });
    // A box that is not an underlined line keeps its own look.
    expect(withLineStroke({ style: { stroke: "red" } }, null, ink, surface, false).style?.stroke).toBe("red");
  });
});
