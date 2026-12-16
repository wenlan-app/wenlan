// SPDX-License-Identifier: AGPL-3.0-only
import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { MemoryNote } from "../../lib/tauri";
import { MemoryNotes } from "./MemoryNotes";

describe("UX-MEM-10 MemoryNotes", () => {
  it("shows faithful state and text per tool, preserves line breaks, and leaves refused or gone files unopened", () => {
    const notes: MemoryNote[] = [
      { tool: "codex", tool_name: "Codex", file: "/notes/codex.md", copied: true, state: { state: "whole", text: "A copied start" } },
      { tool: "claude-code", tool_name: "Claude Code", file: "/notes/claude.md", copied: true, state: { state: "whole", text: "First line\nSecond line" } },
      { tool: "claude-code", tool_name: "Claude Code", file: "/notes/start.md", copied: true, state: { state: "whole", text: "A copied startmid-word, as Chinese text is cut" } },
      { tool: "cursor", tool_name: "Cursor", file: "/notes/cursor.md", copied: false, state: { state: "whole", text: "Other content" } },
      { tool: "gemini-cli", tool_name: "Gemini CLI", file: "/notes/changed.md", copied: true, state: { state: "changed" } },
      { tool: "opencode", tool_name: "OpenCode", file: "/notes/gone.md", copied: true, state: { state: "gone" } },
      { tool: "muse-code", tool_name: "Muse Code", file: "/notes/refused.md", copied: true, state: { state: "refused" } },
    ];

    render(<MemoryNotes memoryContent="A copied start" notes={notes} isPending={false} error={null} />);
    expect(screen.getByText("Same as Wenlan's copy")).toBeInTheDocument();
    expect(screen.getAllByText("Unchanged since Wenlan copied it")).not.toHaveLength(0);
    expect(screen.getByText("Wenlan kept the start of this note.")).toBeInTheDocument();
    expect(screen.getByText("Says the same")).toBeInTheDocument();
    expect(screen.getByText("Changed since Wenlan copied it")).toBeInTheDocument();
    expect(screen.getByText("The note is gone")).toBeInTheDocument();
    expect(screen.getByText("This note is not shown here: it may hold a secret, or Wenlan cannot read it safely.")).toBeInTheDocument();
    expect(screen.getByText(/First line/).textContent).toBe("First line\nSecond line");
    const gone = screen.getByText("The note is gone").parentElement!;
    expect(within(gone).queryByRole("button")).not.toBeInTheDocument();
  });
});
