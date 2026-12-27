// SPDX-License-Identifier: AGPL-3.0-only
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { TileMarkdown } from "./TileMarkdown";

describe("TileMarkdown", () => {
  it("UX-SKILL-42: skill text reads as Markdown, runs no HTML, loads nothing, and says its name once", () => {
    const { container } = render(<TileMarkdown name="ship" text={"# ship\n\n## Steps\n\n1. **Check** the branch.\n\n<script>alert(1)</script>\n\n![logo](https://example.com/x.png) [docs](https://example.com)"} />);
    expect(screen.queryByRole("heading", { name: "ship" })).toBeNull();
    expect(screen.getByRole("heading", { name: "Steps" })).toBeInTheDocument();
    expect(screen.getByRole("listitem")).toHaveTextContent("Check the branch.");
    expect(container.querySelector("script, img, a")).toBeNull();
    expect(container).toHaveTextContent("logo docs");
  });
});
