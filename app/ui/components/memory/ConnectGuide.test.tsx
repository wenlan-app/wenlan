import { describe, it, expect, vi, afterEach } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { ConnectGuide } from "./ConnectGuide";

vi.mock("../../lib/tauri", () => ({ clipboardWrite: vi.fn(() => Promise.resolve()) }));

type Guide = "claude" | "claude-link" | "chatgpt" | "other" | "work";
function GuideHarness({ initial }: { initial: Guide }) {
  const [guide, setGuide] = useState(initial);
  return <ConnectGuide guide={guide} relayUrl="https://example.test/mcp" onOpen={vi.fn()} onGuide={setGuide} returnFocus={null} onClose={vi.fn()} />;
}
afterEach(cleanup);

describe("connection guides", () => {
  it.each(["claude", "claude-link", "chatgpt", "other", "work"] as const)("ux_cloud_11_every_app_gets_the_same_short_steps: %s", async (guide) => {
    render(<GuideHarness initial={guide} />);
    const list = within(screen.getByRole("dialog")).getByRole("list");
    expect(list.tagName).toBe("OL");
    const steps = within(list).getAllByRole("listitem");
    const expected = {
      claude: ["Open Wenlan in Claude", "Press", "Press Allow in Wenlan"],
      "claude-link": ["Open Claude", "Press", "Press Allow in Wenlan"],
      chatgpt: ["Open ChatGPT", "Press", "Fill in", "Finish", "Press Allow in Wenlan"],
      other: ["In the app's settings", "Paste your link", "Press Allow in Wenlan"],
      work: ["Ask whoever runs Claude at your company", "When they've added it, in Claude", "Press Allow in Wenlan"],
    };
    const paths = {
      claude: [["Add", "Connect"]],
      "claude-link": [["Continue", "Add", "Connect"]],
      chatgpt: [["+", "Add custom MCP server"], ["I understand", "Create as a plugin"]],
      other: [["Connectors", "Add custom connector"]],
      work: [["Connectors", "Connect"]],
    };
    expect(steps.map((step) => step.querySelector("strong")?.textContent)).toEqual(expected[guide]);
    expect(Array.from(list.querySelectorAll(".guide-press")).map((path) => Array.from(path.querySelectorAll("kbd")).map((key) => key.textContent))).toEqual(paths[guide]);
    for (const step of steps) expect(within(step).queryAllByRole("button").length).toBeLessThanOrEqual(1);
    if (guide === "claude") expect(steps[0]).toHaveTextContent("It's in Claude's plugin directory.");
    if (guide === "claude-link") expect(steps[0]).toHaveTextContent("Add Wenlan by its link. The name and link are already filled in.");
    if (guide === "chatgpt") {
      expect(await within(steps[0]).findByText("Your link is copied for you.")).toBeInTheDocument();
      expect(steps[2].querySelector("dl")).toHaveTextContent("NameWenlanServer URLPaste your link");
    }
    expect(within(steps[steps.length - 1]).queryByText("The question opens by itself.") !== null).toBe(guide === "claude");
  });

  it("offers the link steps without a choice control", () => {
    render(<GuideHarness initial="claude" />);
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).queryByRole("radio")).not.toBeInTheDocument();
    expect(within(dialog).queryByRole("combobox")).not.toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Can't find it?" }));
    expect(within(dialog).getByText("Add Wenlan by its link. The name and link are already filled in.")).toBeInTheDocument();
    expect(within(dialog).getByText("Continue")).toBeInTheDocument();
  });

  it("keeps focus in the dialog and closes on Escape", () => {
    const onClose = vi.fn();
    render(<ConnectGuide guide="claude" relayUrl="https://example.test/mcp" onOpen={vi.fn()} onGuide={vi.fn()} returnFocus={null} onClose={onClose} />);
    const dialog = screen.getByRole("dialog");
    const first = within(dialog).getByRole("button", { name: "Open Claude" });
    const last = within(dialog).getByRole("button", { name: "Done" });
    last.focus();
    fireEvent.keyDown(last, { key: "Tab" });
    expect(first).toHaveFocus();
    fireEvent.keyDown(first, { key: "Tab", shiftKey: true });
    expect(last).toHaveFocus();
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
  });
});
