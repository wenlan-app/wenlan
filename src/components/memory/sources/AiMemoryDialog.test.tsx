// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { emit } from "@tauri-apps/api/event";
import * as tauri from "../../../lib/tauri";
import AiMemoryDialog from "./AiMemoryDialog";

vi.mock("../../../lib/tauri");

const counts = { read: 0, sensitive: 0, not_knowledge: 0, already: 0, added: 0, conflicts: 0, undecided: 0, updated: 0, removed: 0, waiting: 0 };

function following(brought_in: { tool: string; memories: number }[], stopped: string[] = [], reading = false): tauri.AiMemoryStatus {
  return {
    found: [{ tool: "claude-code", memories: 120 }, { tool: "codex", memories: 40 }],
    ready: true,
    // The last read covered every followed tool it found.
    import: { at: 1, last_at: 2, counts, by_tool: [{ tool: "claude-code", memories: 120 }, { tool: "codex", memories: 40 }].filter((b) => !stopped.includes(b.tool)), brought_in, stopped },
    ...(reading ? { reading } : {}),
  };
}

function renderDialog(onClose = vi.fn()) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={client}><AiMemoryDialog onClose={onClose} /></QueryClientProvider>);
}

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(tauri.getAiMemorySources).mockResolvedValue({ tools: [], memories: {}, both: 0, held: 0, left_out: [] });
});

const UNDO_QUESTION = "Take back the 3 memories Codex brought in? Wenlan also stops reading what Codex remembers. Memories you edited stay, and your other AI tools are still read.";

/** The question Undo asks, inside the dialog (not a second modal on top). */
function question() {
  return screen.getByRole("group", { name: UNDO_QUESTION });
}

describe("AiMemoryDialog", () => {
  it("UX-MEM-9 tells what came in from each tool, asks once, takes back one tool only and says how many", async () => {
    vi.mocked(tauri.getAiMemoryImport)
      .mockResolvedValueOnce(following([{ tool: "claude-code", memories: 12 }, { tool: "codex", memories: 3 }]))
      .mockResolvedValue({ ...following([{ tool: "claude-code", memories: 12 }], ["codex"]), held: 1 });
    vi.mocked(tauri.undoAiMemoryTool).mockResolvedValue({ tool: "codex", taken_back: 3, import: null });
    const onClose = vi.fn();
    renderDialog(onClose);
    expect(await screen.findByRole("button", { name: "Take back from Claude Code" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Take back from Codex" })).toBeInTheDocument();

    const undo = screen.getByRole("button", { name: "Take back from Codex" });
    expect(undo).toHaveTextContent(/^Take back$/);
    fireEvent.click(undo);
    expect(tauri.undoAiMemoryTool).not.toHaveBeenCalled();
    fireEvent.click(within(question()).getByRole("button", { name: "Take back" }));
    await vi.waitFor(() => expect(tauri.undoAiMemoryTool).toHaveBeenCalledExactlyOnceWith("codex"));
    expect(await screen.findByText("Codex: not followed")).toBeInTheDocument();
    expect(screen.getByTestId("ai-memory-took-back")).toHaveTextContent("Took back 3 memories from Codex.");
    expect(screen.queryByRole("button", { name: "Take back from Codex" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Take back from Claude Code" })).toBeInTheDocument();
    expect(tauri.stopAiMemoryImport).not.toHaveBeenCalled();
    expect(screen.getByText("1 on hold: two versions disagree")).toBeVisible();
    vi.mocked(tauri.listMemoriesRich).mockResolvedValue([{ source_id: "mem-1", title: "", content: "Release policy\nMore detail" } as tauri.MemoryItem]);
    fireEvent.click(screen.getByRole("button", { name: "Decide" }));
    fireEvent.click(await screen.findByRole("button", { name: "Release policy" }));
    expect(tauri.listMemoriesRich).toHaveBeenCalledWith(undefined, undefined, undefined, 50, true);
    expect(emit).toHaveBeenCalledWith("navigate-to-memory", { sourceId: "mem-1" });
    await vi.waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  });

  it("shows the source count and explains memories that stay", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(following([{ tool: "claude-code", memories: 5 }]));
    vi.mocked(tauri.getAiMemorySources).mockResolvedValue({ tools: [], memories: Object.fromEntries(Array.from({ length: 6 }, (_, i) => [String(i), ["claude-code"]])), both: 0, held: 0, left_out: [] });
    renderDialog();
    expect(await screen.findByText("Claude Code · 6 memories")).toBeInTheDocument();
    const button = screen.getByRole("button", { name: "Take back from Claude Code" });
    expect(button).toHaveTextContent(/^Take back$/);
    expect(screen.queryByText(/keeps \d/)).not.toBeInTheDocument();
    fireEvent.click(button);
    expect(screen.getByRole("group", { name: /Take back the 5 memories Claude Code brought in.*Memories already in Wenlan from elsewhere stay too\./ })).toBeInTheDocument();
  });

  it("takes nothing back when the person says no", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(following([{ tool: "codex", memories: 3 }]));
    renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Take back from Codex" }));
    fireEvent.click(within(question()).getByRole("button", { name: "Cancel" }));
    expect(tauri.undoAiMemoryTool).not.toHaveBeenCalled();
    expect(screen.queryByTestId("ai-memory-took-back")).not.toBeInTheDocument();
  });

  it("follows a stopped tool again", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(following([], ["codex"]));
    vi.mocked(tauri.followAiMemoryTool).mockResolvedValue(following([]).import!);
    renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Follow again: Codex" }));
    await vi.waitFor(() => expect(tauri.followAiMemoryTool).toHaveBeenCalledExactlyOnceWith("codex"));
  });

  it("says why a tool could not be taken back", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(following([{ tool: "codex", memories: 1 }]));
    vi.mocked(tauri.undoAiMemoryTool).mockRejectedValue(new Error("What your AI tools remember is off."));
    renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Take back from Codex" }));
    fireEvent.click(within(screen.getByRole("group", { name: /Take back the 1 memory Codex brought in/ })).getByRole("button", { name: "Take back" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("What your AI tools remember is off.");
  });

  it("UX-MEM-9 asks inside the dialog: Cancel and Undo never fight over focus, and focus comes back", async () => {
    const errors: unknown[] = [];
    const onError = (event: ErrorEvent) => { errors.push(event.error); };
    window.addEventListener("error", onError);
    const consoleError = vi.spyOn(console, "error").mockImplementation((...args: unknown[]) => { errors.push(args[0]); });
    try {
      vi.mocked(tauri.getAiMemoryImport)
        .mockResolvedValueOnce(following([{ tool: "codex", memories: 3 }]))
        .mockResolvedValue(following([], ["codex"]));
      vi.mocked(tauri.undoAiMemoryTool).mockResolvedValue({ tool: "codex", taken_back: 3, import: null });
      renderDialog();
      const undo = await screen.findByRole("button", { name: "Take back from Codex" });
      undo.focus();
      fireEvent.click(undo);
      expect(screen.getAllByRole("dialog")).toHaveLength(1);
      expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
      expect(within(question()).getByRole("button", { name: "Take back" })).toHaveFocus();
      fireEvent.click(within(question()).getByRole("button", { name: "Cancel" }));
      expect(screen.queryByRole("group", { name: UNDO_QUESTION })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Take back from Codex" })).toHaveFocus();

      fireEvent.click(screen.getByRole("button", { name: "Take back from Codex" }));
      fireEvent.click(within(question()).getByRole("button", { name: "Take back" }));
      await vi.waitFor(() => expect(tauri.undoAiMemoryTool).toHaveBeenCalledExactlyOnceWith("codex"));
      expect(await screen.findByTestId("ai-memory-took-back")).toHaveTextContent("Took back 3 memories from Codex.");
      await vi.waitFor(() => expect(screen.getByRole("button", { name: "Follow again: Codex" })).toHaveFocus());
      // React's act() reminders are not errors of the page.
      expect(errors.filter((error) => !String(error).includes("not wrapped in act("))).toEqual([]);
    } finally {
      window.removeEventListener("error", onError);
      consoleError.mockRestore();
    }
  });

  it("UX-MEM-9 keeps a tool's row after Follow again: reading, then what came in, never nothing", async () => {
    vi.mocked(tauri.getAiMemoryImport)
      .mockResolvedValueOnce(following([{ tool: "claude-code", memories: 12 }], ["codex"]))
      .mockResolvedValueOnce(following([{ tool: "claude-code", memories: 12 }], [], true))
      .mockResolvedValue(following([{ tool: "claude-code", memories: 12 }, { tool: "codex", memories: 1 }]));
    const sources = { tools: [], memories: {}, both: 0, held: 0, left_out: [] };
    vi.mocked(tauri.getAiMemorySources).mockResolvedValueOnce(sources).mockResolvedValue({ ...sources, memories: { one: ["codex"] } });
    vi.mocked(tauri.followAiMemoryTool).mockResolvedValue(following([{ tool: "claude-code", memories: 12 }]).import!);
    renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Follow again: Codex" }));
    expect(await screen.findByText("Codex: reading…")).toBeInTheDocument();
    expect(screen.queryByText("Codex: not followed")).not.toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Take back from Codex" }, { timeout: 5000 })).toBeInTheDocument();
    expect(await screen.findByText("Codex · 1 memory", {}, { timeout: 8000 })).toBeInTheDocument();
  }, 15000);

  it("UX-MEM-9 a followed tool with nothing in says the truth: not read yet, reading, or nothing kept", async () => {
    const notReadYet = following([{ tool: "claude-code", memories: 12 }]);
    notReadYet.import!.last_at = 0;
    vi.mocked(tauri.getAiMemoryImport)
      .mockResolvedValueOnce(notReadYet)
      .mockResolvedValue(following([{ tool: "claude-code", memories: 12 }]));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><AiMemoryDialog onClose={vi.fn()} /></QueryClientProvider>);
    expect(await screen.findByText("Codex: not read yet")).toBeInTheDocument();
    await client.invalidateQueries({ queryKey: ["aiMemoryImport"] });
    expect(await screen.findByText("Codex: read, nothing kept")).toBeInTheDocument();
    expect(screen.queryByText(/nothing brought in yet/)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Take back from Codex" })).not.toBeInTheDocument();
    expect(screen.getAllByTestId("ai-memory-brought-in")).toHaveLength(2);
  });

  it("UX-MEM-9 a tool whose memories wait for background AI is not called read, and says how to set one up", async () => {
    const waiting = following([{ tool: "claude-code", memories: 12 }]);
    waiting.ready = false;
    waiting.import!.counts = { ...counts, read: 12, waiting: 12 };
    waiting.import!.waiting_by_tool = [{ tool: "codex", memories: 12 }];
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(waiting);
    renderDialog();
    expect(await screen.findByText("Codex: 12 waiting for background AI")).toBeInTheDocument();
    expect(screen.queryByText("Codex: read, nothing kept")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Take back from Claude Code" })).toBeInTheDocument();
    expect(screen.getByTestId("ai-memory-no-model")).toHaveTextContent("To read the 12 waiting memories, turn on background AI and add or update Claude Code, or choose Anthropic as the synthesis model in Settings.");
    expect(screen.getByRole("button", { name: "Stop following Codex" })).toBeInTheDocument();
  });

  it("UX-MEM-9 a tool with some memories brought in and some waiting says both", async () => {
    const both = following([{ tool: "claude-code", memories: 12 }, { tool: "codex", memories: 2 }]);
    both.import!.waiting_by_tool = [{ tool: "codex", memories: 5 }];
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(both);
    vi.mocked(tauri.getAiMemorySources).mockResolvedValue({ tools: [], memories: { one: ["codex"], two: ["codex"] }, both: 0, held: 0, left_out: [] });
    renderDialog();
    expect(await screen.findByText("Codex: 5 waiting for background AI")).toBeInTheDocument();
    expect(await screen.findByText("Codex · 2 memories")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Take back from Claude Code" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Take back from Codex" })).toBeInTheDocument();
  });

  it("UX-MEM-9 names what the counts on this computer count, so they do not read against what came in", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue({ ...following([{ tool: "codex", memories: 2 }]), import: null, found: [{ tool: "claude-code", memories: 4 }, { tool: "codex", memories: 1 }] });
    renderDialog();
    expect(await screen.findByText("Claude Code keeps 4 memories, Codex keeps 1 memory")).toBeInTheDocument();
  });

  it("UX-MEM-9 writes large counts the way the person reads numbers", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue({ ...following([{ tool: "codex", memories: 1234 }]), import: null, found: [{ tool: "claude-code", memories: 1665 }, { tool: "codex", memories: 2482 }] });
    renderDialog();
    expect(await screen.findByText("Claude Code keeps 1,665 memories, Codex keeps 2,482 memories")).toBeInTheDocument();
  });

  it("UX-MEM-9 with a model set up, waiting memories still keep their tool from looking read, with no setup step", async () => {
    const waiting = following([]);
    waiting.import!.waiting_by_tool = [{ tool: "codex", memories: 1 }];
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(waiting);
    renderDialog();
    expect(await screen.findByText("Codex: 1 waiting for background AI")).toBeInTheDocument();
    expect(screen.getByText("Claude Code: read, nothing kept")).toBeInTheDocument();
    expect(screen.queryByTestId("ai-memory-no-model")).not.toBeInTheDocument();
  });

  it("UX-MEM-9 a tool the last read did not cover is not called read, and cannot be stopped mid-read", async () => {
    const notCovered = following([{ tool: "claude-code", memories: 12 }]);
    notCovered.import!.by_tool = [{ tool: "claude-code", memories: 120 }];
    vi.mocked(tauri.getAiMemoryImport)
      .mockResolvedValueOnce(notCovered)
      .mockResolvedValue(following([{ tool: "claude-code", memories: 12 }], [], true));
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><AiMemoryDialog onClose={vi.fn()} /></QueryClientProvider>);
    expect(await screen.findByText("Codex: not read yet")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Stop following Codex" })).toBeInTheDocument();
    await client.invalidateQueries({ queryKey: ["aiMemoryImport"] });
    expect(await screen.findByText("Codex: reading…")).toBeInTheDocument();
    // A read may have brought something in since the last look: no take-back without a question.
    expect(screen.queryByRole("button", { name: "Stop following Codex" })).not.toBeInTheDocument();
  });

  it("UX-MEM-9 a followed tool with nothing to take back stops being followed from its row, without a question", async () => {
    vi.mocked(tauri.getAiMemoryImport)
      .mockResolvedValueOnce(following([{ tool: "claude-code", memories: 12 }]))
      .mockResolvedValue(following([{ tool: "claude-code", memories: 12 }], ["codex"]));
    vi.mocked(tauri.undoAiMemoryTool).mockResolvedValue({ tool: "codex", taken_back: 0, import: null });
    renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Stop following Codex" }));
    await vi.waitFor(() => expect(tauri.undoAiMemoryTool).toHaveBeenCalledExactlyOnceWith("codex"));
    expect(screen.queryByRole("group")).not.toBeInTheDocument();
    expect(await screen.findByText("Codex: not followed")).toBeInTheDocument();
    expect(screen.queryByTestId("ai-memory-took-back")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Stop following Claude Code" })).not.toBeInTheDocument();
    expect(tauri.stopAiMemoryImport).not.toHaveBeenCalled();
  });

  it("UX-MEM-9 Escape in the Undo question cancels the question, not the dialog", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(following([{ tool: "codex", memories: 3 }]));
    const onClose = vi.fn();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={client}><AiMemoryDialog onClose={onClose} /></QueryClientProvider>);
    fireEvent.click(await screen.findByRole("button", { name: "Take back from Codex" }));
    fireEvent.keyDown(within(question()).getByRole("button", { name: "Take back" }), { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.queryByRole("group", { name: UNDO_QUESTION })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Take back from Codex" })).toHaveFocus();
    expect(tauri.undoAiMemoryTool).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole("button", { name: "Take back from Codex" }), { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
  });
  it("UX-MEM-9 has no Start step: on by itself it offers Turn off; only after the person turned it off does it offer Turn on", async () => {
    const found = [{ tool: "claude-code", memories: 120 }, { tool: "codex", memories: 40 }];
    // Nobody decided, background AI ready: on, not read yet.
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue({ found, ready: true, import: null });
    const first = renderDialog();
    expect(await screen.findByText("On · not read yet. Reading starts by itself.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Turn off" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Turn on|Start/ })).not.toBeInTheDocument();
    first.unmount();

    // Nobody decided, no background AI: it waits.
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue({ found, ready: false, import: null });
    const second = renderDialog();
    expect(await screen.findByText("Waiting for background AI. Turn it on and add or update Claude Code, or choose Anthropic as the synthesis model in Settings.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Turn off" })).toBeInTheDocument();
    second.unmount();

    // The person turned it off: Off, with Turn on.
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue({ found, ready: true, import: null, off: true });
    vi.mocked(tauri.startAiMemoryImport).mockResolvedValue(following([]).import!);
    renderDialog();
    expect(await screen.findByText("Off")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Turn off" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Turn on" }));
    await vi.waitFor(() => expect(tauri.startAiMemoryImport).toHaveBeenCalledTimes(1));
  });

  it("UX-MEM-9 goes by one name, says On with Turn off, and every tool's Take back sits at the same edge", async () => {
    vi.mocked(tauri.getAiMemoryImport).mockResolvedValue(following([{ tool: "claude-code", memories: 12 }, { tool: "codex", memories: 3 }]));
    renderDialog();
    expect(await screen.findByRole("dialog", { name: "What your AI tools remember" })).toBeInTheDocument();
    expect(await screen.findByText("On")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Turn off" })).toBeInTheDocument();
    expect(screen.queryByText(/Following|Stop following$|What AI remembers/)).not.toBeInTheDocument();
    // Each tool's block spans the dialog (a block that shrank to its words
    // left the buttons staggered), so the buttons line up at its right edge.
    const blocks = screen.getAllByTestId("ai-memory-brought-in");
    expect(blocks).toHaveLength(2);
    for (const block of blocks) {
      expect(block).toHaveClass("source-ai-memory-tool");
      expect(within(block).getByRole("button")).toHaveTextContent(/^Take back$/);
    }
  });
});
