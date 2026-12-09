// SPDX-License-Identifier: AGPL-3.0-only
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import "../../../i18n";
import { ToolMarks } from "./ToolMarks";

describe("UX-SKILL-42: the tools that hold a tile show as logos", () => {
  it("UX-SKILL-42: one tool with a logo is an image named in words, with no visible words", () => {
    const { container } = render(<ToolMarks tools={[{ id: "codex", name: "Codex" }]} />);
    const marks = screen.getByRole("img", { name: "Only in Codex" });
    expect(marks).toHaveAttribute("title", "Only in Codex");
    expect(marks.querySelectorAll("svg")).toHaveLength(1);
    expect(container).not.toHaveTextContent(/\S/);
  });

  it("UX-SKILL-42: a tool with no logo is named in words, not by a letter", () => {
    render(<ToolMarks tools={[{ id: "mystery-tool", name: "Mystery Tool" }]} />);
    const marks = screen.getByRole("img", { name: "Only in Mystery Tool" });
    expect(marks).toHaveTextContent("Mystery Tool");
    expect(marks.querySelector(".rules-tools-badge")).toBeNull();
  });

  it("UX-SKILL-42: six tools show six logos, and the name lists all six", () => {
    const tools = ["claude-code", "codex", "cursor", "opencode", "antigravity", "gemini-cli"].map((id) => ({ id, name: id }));
    render(<ToolMarks tools={tools} />);
    const marks = screen.getByRole("img", { name: "Only in claude-code, codex, cursor, opencode, antigravity, and gemini-cli" });
    expect(marks.querySelectorAll("svg")).toHaveLength(6);
  });

  it("UX-SKILL-42: a tool listed twice shows one logo and is named once", () => {
    render(<ToolMarks tools={[{ id: "codex", name: "Codex" }, { id: "codex", name: "Codex" }]} />);
    expect(screen.getByRole("img", { name: "Only in Codex" }).querySelectorAll("svg")).toHaveLength(1);
  });
});
