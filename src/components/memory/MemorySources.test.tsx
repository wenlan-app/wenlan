// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import type { AiMemorySources, AiMemoryStatus } from "../../lib/tauri";
import MemorySources, { MemoryLeftOut, MemorySourceFilters } from "./MemorySources";

vi.mock("./assets/toolMarks", () => ({ ToolMark: () => null }));
vi.mock("./sources/AiMemoryDialog", () => ({ default: () => <div>Memory dialog</div> }));

const status = { found: [{ tool: "codex", memories: 4 }], ready: true, import: { brought_in: [{ tool: "codex", memories: 4 }], stopped: [] } } as unknown as AiMemoryStatus;
const sources: AiMemorySources = { tools: [{ tool: "codex", tool_name: "Codex", folder: "/notes", only: 3 }], memories: { a: ["codex"], b: ["codex"], c: ["codex"], d: ["codex"] }, both: 2, held: 1, left_out: [{ reason: "sensitive", notes: 4 }] };

describe("UX-MEM-10 memory sources", () => {
  it("shows each tool's memory count and the Sources wording when off", () => {
    const data = { ...sources, tools: [...sources.tools, { tool: "claude", tool_name: "Claude Code", folder: "/claude", only: 0 }], memories: { a: ["codex", "claude"], b: ["codex", "claude"], c: ["codex"] } };
    const { rerender, container } = render(<MemorySources status={status} sources={data} />);
    expect(container.querySelector(".memory-summary")).toHaveTextContent("Codex 3· Claude Code 2·2 kept once·1 on hold");
    rerender(<MemorySources status={status} sources={{ ...data, both: 0, held: 0 }} />);
    expect(container.querySelector(".memory-summary")).not.toHaveTextContent(/kept once|on hold/);
    rerender(<MemorySources status={status} sources={undefined} />);
    expect(screen.getByText("On · Codex · 4 brought in")).toBeInTheDocument();
    rerender(<MemorySources status={{ ...status, import: null, off: true, held: 1 }} sources={data} />);
    expect(screen.getByText("Off · nothing is read · 1 on hold")).toBeInTheDocument();
  });
  it("opens the dialog with Manage", () => {
    render(<MemorySources status={status} sources={sources} />);
    fireEvent.click(screen.getByRole("button", { name: "Manage" }));
    expect(screen.getByText("Memory dialog")).toBeInTheDocument();
  });
  it("shows filter counts and treats a selected zero filter as All", () => {
    const onChange = vi.fn();
    const { rerender } = render(<MemorySourceFilters sources={sources} filter="all" onChange={onChange} />);
    for (const [label, filter] of [["From more than one tool (2)", "several"], ["Only from Codex (3)", "only:codex"], ["On hold (1)", "held"], ["All", "all"]]) {
      fireEvent.click(screen.getByRole("button", { name: label }));
      expect(onChange).toHaveBeenLastCalledWith(filter);
    }
    rerender(<MemorySourceFilters sources={{ ...sources, both: 0 }} filter="several" onChange={onChange} />);
    expect(screen.queryByRole("button", { name: "From more than one tool (0)" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "false");
  });
  it("shows only counts for what was left out", () => {
    render(<MemoryLeftOut sources={sources} />);
    fireEvent.click(screen.getByRole("button", { name: "See what was left out" }));
    expect(screen.getByText("Looks like a secret: 4")).toBeInTheDocument();
  });
});
