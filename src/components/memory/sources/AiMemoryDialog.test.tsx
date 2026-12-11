// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import * as tauri from "../../../lib/tauri";
import { confirmAction } from "../../../lib/confirmAction";
import AiMemoryDialog from "./AiMemoryDialog";

vi.mock("../../../lib/tauri");
vi.mock("../../../lib/confirmAction", () => ({ confirmAction: vi.fn() }));

const counts = { read: 0, sensitive: 0, not_knowledge: 0, already: 0, added: 0, conflicts: 0, undecided: 0, updated: 0, removed: 0, waiting: 0 };

function following(brought_in: { tool: string; memories: number }[], stopped: string[] = []): tauri.AiMemoryStatus {
  return {
    found: [{ tool: "claude-code", memories: 120 }, { tool: "codex", memories: 40 }],
    ready: true,
    import: { at: 1, last_at: 2, counts, by_tool: [], brought_in, stopped },
  };
}

function renderDialog() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<QueryClientProvider client={client}><AiMemoryDialog onClose={vi.fn()} /></QueryClientProvider>);
}

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(confirmAction).mockResolvedValue(true);
});

describe("AiMemoryDialog", () => {
  it("UX-MEM-9 tells what came in from each tool, asks once, takes back one tool only and says how many", async () => {
    vi.mocked(tauri.getAiMemoryImport)
      .mockResolvedValueOnce(following([{ tool: "claude-code", memories: 12 }, { tool: "codex", memories: 3 }]))
      .mockResolvedValue(following([{ tool: "claude-code", memories: 12 }], ["codex"]));
    vi.mocked(tauri.undoAiMemoryTool).mockResolvedValue({ tool: "codex", taken_back: 3, import: null });
    renderDialog();
    expect(await screen.findByText("Claude Code: 12 brought in")).toBeInTheDocument();
    expect(screen.getByText("Codex: 3 brought in")).toBeInTheDocument();

    const undo = screen.getByRole("button", { name: "Take back what came in from Codex and stop following it" });
    expect(undo).toHaveTextContent("Undo and stop following");
    fireEvent.click(undo);
    await vi.waitFor(() => expect(tauri.undoAiMemoryTool).toHaveBeenCalledExactlyOnceWith("codex"));
    expect(confirmAction).toHaveBeenCalledExactlyOnceWith(
      "Take back what came in from Codex, and stop following Codex? Memories you edited stay, and your other AI tools are still followed.",
      { confirm: "Undo and stop following", cancel: "Cancel" },
    );
    expect(await screen.findByText("Codex: not followed")).toBeInTheDocument();
    expect(screen.getByTestId("ai-memory-took-back")).toHaveTextContent("Took back 3 from Codex.");
    expect(screen.queryByText("Codex: 3 brought in")).not.toBeInTheDocument();
    expect(screen.getByText("Claude Code: 12 brought in")).toBeInTheDocument();
    expect(tauri.stopAiMemoryImport).not.toHaveBeenCalled();
  });

  it("takes nothing back when the person says no", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(following([{ tool: "codex", memories: 3 }]));
    vi.mocked(confirmAction).mockResolvedValue(false);
    renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Take back what came in from Codex and stop following it" }));
    await vi.waitFor(() => expect(confirmAction).toHaveBeenCalledOnce());
    expect(tauri.undoAiMemoryTool).not.toHaveBeenCalled();
    expect(screen.queryByTestId("ai-memory-took-back")).not.toBeInTheDocument();
  });

  it("follows a stopped tool again", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(following([], ["codex"]));
    vi.mocked(tauri.followAiMemoryTool).mockResolvedValue(following([]).import!);
    renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Follow Codex again" }));
    await vi.waitFor(() => expect(tauri.followAiMemoryTool).toHaveBeenCalledExactlyOnceWith("codex"));
  });

  it("says why a tool could not be taken back", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(following([{ tool: "codex", memories: 1 }]));
    vi.mocked(tauri.undoAiMemoryTool).mockRejectedValue(new Error("Following AI tools' memory is off."));
    renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Take back what came in from Codex and stop following it" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Following AI tools' memory is off.");
  });
});
