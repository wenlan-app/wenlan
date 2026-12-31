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
  it.each(["claude", "claude-link", "chatgpt", "other", "work"] as const)("ux_cloud_11_every_app_gets_the_same_short_steps: %s", (guide) => {
    render(<GuideHarness initial={guide} />);
    const list = within(screen.getByRole("dialog")).getByRole("list");
    expect(list.tagName).toBe("OL");
    const steps = within(list).getAllByRole("listitem");
    const expected = {
      claude: ["Open Wenlan in Claude", "Press", "Press", "Press Allow in Wenlan"],
      "claude-link": ["Open Claude", "Press", "Press", "Press", "Press Allow in Wenlan"],
      chatgpt: ["Open ChatGPT", "Press", "Press", "Enter Wenlan as the name", "Paste your link as the server URL", "Press", "Press", "Press Allow in Wenlan"],
      other: ["In the app’s settings", "Press", "Paste your link", "Press Allow in Wenlan"],
      work: ["Ask the Owner of your Claude organization", "When it is added, connect in Claude", "Press", "Press Allow in Wenlan"],
    };
    expect(steps.map((step) => step.querySelector("strong")?.textContent)).toEqual(expected[guide]);
    for (const step of steps) {
      expect(step.querySelector("strong")).not.toBeNull();
      expect(step.querySelectorAll("kbd").length).toBeLessThanOrEqual(1);
      expect(within(step).queryAllByRole("button").length).toBeLessThanOrEqual(1);
    }
  });

  it("offers the link steps without a choice control", () => {
    render(<GuideHarness initial="claude" />);
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).queryByRole("radio")).not.toBeInTheDocument();
    expect(within(dialog).queryByRole("combobox")).not.toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Can’t find it?" }));
    expect(within(dialog).getByText("The name and link are already filled in.")).toBeInTheDocument();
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
