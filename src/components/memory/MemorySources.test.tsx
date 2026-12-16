// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import type { AiMemorySources, AiMemoryStatus } from "../../lib/tauri";
import MemorySources, { MemoryLeftOut, MemorySourceFilters } from "./MemorySources";

vi.mock("./sources/AiMemoryRow", () => ({ default: () => <div>Sources row</div> }));
vi.mock("./sources/AiMemoryUndo", () => ({ AiMemoryUndoControl: () => <button>Take back</button>, AiMemoryTookBackMessage: () => null, useAiMemoryUndo: () => ({ asking: null }) }));
vi.mock("./NotePathAction", () => ({ NotePathAction: () => <button>Open its notes</button> }));

const status = { found: [{ tool: "codex", memories: 4 }], ready: true, import: { brought_in: [{ tool: "codex", memories: 4 }], stopped: [] } } as unknown as AiMemoryStatus;
const sources: AiMemorySources = { tools: [{ tool: "codex", tool_name: "Codex", folder: "/notes", only: 3 }], memories: { a: ["codex"], b: ["codex"], c: ["codex"], d: ["codex"] }, both: 2, held: 1, left_out: [{ reason: "sensitive", notes: 4 }] };

describe("UX-MEM-10 memory sources", () => {
  it("shows source and copy counts and lets the person decide held memories", () => {
    const decide = vi.fn();
    render(<MemorySources status={status} sources={sources} onDecide={decide} />);
    expect(screen.getByText(/4 memories brought in/)).toBeInTheDocument();
    expect(screen.getByText(/2 were in both tools/)).toBeInTheDocument();
    expect(screen.getByText(/1 on hold/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Decide the 1" }));
    expect(decide).toHaveBeenCalledOnce();
  });
  it("hides zero copy counts and shows the Sources row when off", () => {
    const { rerender } = render(<MemorySources status={status} sources={{ ...sources, both: 0, held: 0 }} onDecide={vi.fn()} />);
    expect(screen.queryByText(/were in both tools/)).not.toBeInTheDocument();
    expect(screen.queryByText(/on hold/)).not.toBeInTheDocument();
    rerender(<MemorySources status={{ ...status, import: null, off: true }} sources={sources} onDecide={vi.fn()} />);
    expect(screen.getByText("Sources row")).toBeInTheDocument();
  });
  it("shows filter counts and treats a selected zero filter as All", () => {
    const onChange = vi.fn();
    const { rerender } = render(<MemorySourceFilters sources={sources} filter="all" onChange={onChange} />);
    for (const [label, filter] of [["In both tools (2)", "several"], ["Only Codex (3)", "only:codex"], ["On hold (1)", "held"], ["All", "all"]]) {
      fireEvent.click(screen.getByRole("button", { name: label }));
      expect(onChange).toHaveBeenLastCalledWith(filter);
    }
    rerender(<MemorySourceFilters sources={{ ...sources, both: 0 }} filter="several" onChange={onChange} />);
    expect(screen.queryByRole("button", { name: "In both tools (0)" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "false");
  });
  it("shows only counts for what was left out", () => {
    render(<MemoryLeftOut sources={sources} />);
    fireEvent.click(screen.getByRole("button", { name: "See what was left out" }));
    expect(screen.getByText("Looks like a secret: 4")).toBeInTheDocument();
  });
});
