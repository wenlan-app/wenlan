// SPDX-License-Identifier: AGPL-3.0-only
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { PanelMarkdown, TileDetailPanel } from "./TileDetailPanel";

describe("TileDetailPanel", () => {
  it("UX-SKILL-42: Escape closes the panel, but not while typing in its text box", async () => {
    const onClose = vi.fn();
    render(<TileDetailPanel id="p" name="ship" onClose={onClose}><textarea aria-label="Additions" /></TileDetailPanel>);
    expect(screen.getByRole("heading", { level: 2, name: "ship" })).toHaveFocus();
    await userEvent.type(screen.getByRole("textbox", { name: "Additions" }), "keep this{Escape}");
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Additions" })).toHaveValue("keep this");
    screen.getByRole("heading", { level: 2, name: "ship" }).focus();
    await userEvent.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("UX-SKILL-42: skill text reads as Markdown, runs no HTML, loads nothing, and says its name once", () => {
    const { container } = render(<PanelMarkdown name="ship" text={"# ship\n\n## Steps\n\n1. **Check** the branch.\n\n<script>alert(1)</script>\n\n![logo](https://example.com/x.png) [docs](https://example.com)"} />);
    expect(screen.queryByRole("heading", { name: "ship" })).toBeNull();
    expect(screen.getByRole("heading", { name: "Steps" })).toBeInTheDocument();
    expect(screen.getByRole("listitem")).toHaveTextContent("Check the branch.");
    expect(container.querySelector("script, img, a")).toBeNull();
    expect(container).toHaveTextContent("logo docs");
  });
});
