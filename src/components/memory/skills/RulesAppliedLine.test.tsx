// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppliedChangeLine } from "../../../lib/tauri";

const api = vi.hoisted(() => ({ undo: vi.fn(), refresh: vi.fn() }));

vi.mock("../../../lib/tauri", () => ({
  undoRulesApplied: api.undo,
  daemonErrorMessage: () => null,
}));
vi.mock("./useRulesSetup", () => ({
  isRulesBusy: () => false,
  refreshRulesSetup: api.refresh,
}));

import { RulesAppliedLine, showRulesAppliedAgain } from "./RulesAppliedLine";

const added: AppliedChangeLine = { id: "c1", kind: "added", count: 3, at: 1 };
const out: AppliedChangeLine = { id: "c2", kind: "taken_out", count: 1, at: 2 };

function renderLine(lines: AppliedChangeLine[]) {
  const client = new QueryClient();
  return render(<QueryClientProvider client={client}><RulesAppliedLine lines={lines} /></QueryClientProvider>);
}

/** UX-SKILL-51: a quiet line, not a row, with plain words and no ids or paths. */
describe("rules applied line", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    localStorage.clear();
    api.undo.mockResolvedValue({ id: "c1", kind: "added", count: 3 });
    api.refresh.mockResolvedValue(undefined);
  });

  it("says what Wenlan did in plain words, with Undo, and shows nothing when nothing happened", () => {
    const { container, unmount } = renderLine([added, out]);
    expect(screen.getByText("3 rules added from your pages")).toBeTruthy();
    expect(screen.getByText("Wenlan stopped sending 1 rule that wasn't your own words")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Undo" })).toHaveLength(2);
    expect(container.textContent).not.toMatch(/c1|c2|\//u);
    expect(container.querySelector("li, [role='row']")).toBeNull();
    unmount();
    expect(renderLine([]).container.textContent).toBe("");
  });

  it("everything Wenlan stopped sending is one line, and its Undo undoes each change", async () => {
    renderLine([{ ...out, count: 8, texts: ["A."] }, { id: "c4", kind: "taken_out", count: 25, at: 3, texts: ["B."] }]);
    expect(screen.getByText("Wenlan stopped sending 33 rules that weren't your own words")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Undo" })).toHaveLength(1);
    api.undo.mockResolvedValueOnce({ id: "c2", kind: "taken_out", count: 8 }).mockResolvedValueOnce({ id: "c4", kind: "taken_out", count: 25 });
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(api.undo).toHaveBeenCalledTimes(2));
    expect(api.undo).toHaveBeenNthCalledWith(1, "c2");
    expect(api.undo).toHaveBeenNthCalledWith(2, "c4");
  });

  it("a line gone from its page says so, on its own line, not that the words weren't theirs", () => {
    renderLine([out, { id: "c5", kind: "taken_out", from: "page_dropped", count: 2, at: 4 }]);
    expect(screen.getByText("Wenlan stopped sending 2 rules no longer on your pages")).toBeTruthy();
    expect(screen.getByText("Wenlan stopped sending 1 rule that wasn't your own words")).toBeTruthy();
  });

  it("is told once: gone on the next visit, back with its Undo from a tile's not-sent tag", async () => {
    renderLine([out]).unmount();
    const { container } = renderLine([out]);
    expect(container.textContent).toBe("");
    showRulesAppliedAgain();
    expect(await screen.findByText("Wenlan stopped sending 1 rule that wasn't your own words")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
  });

  it("the sentence opens and closes the list of rules Wenlan stopped sending, and Undo stays", () => {
    renderLine([{ ...out, count: 2, texts: ["Cite the source.", "Keep it short."] }]);
    expect(screen.queryByText("Cite the source.")).toBeNull();
    const sentence = screen.getByRole("button", { name: "Wenlan stopped sending 2 rules that weren't your own words" });
    fireEvent.click(sentence);
    expect(sentence).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Cite the source.")).toBeTruthy();
    expect(screen.getByText("Keep it short.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
    fireEvent.click(sentence);
    expect(screen.queryByText("Cite the source.")).toBeNull();
  });

  it("UX-SKILL-54 says what the weekly pass did in plain words with no number, and still offers Undo", () => {
    const { container } = renderLine([
      { id: "w1", kind: "added", from: "weekly_preferences", count: 4, at: 3 },
      { id: "w2", kind: "added", from: "weekly_lessons", count: 2, at: 4 },
    ]);
    expect(screen.getByText("Added to your rules: what you told your tools more than once")).toBeTruthy();
    expect(screen.getByText("Saved as a rule to read when needed: what went wrong more than once")).toBeTruthy();
    expect(container.textContent).not.toMatch(/\d/u);
    expect(screen.getAllByRole("button", { name: "Undo" })).toHaveLength(2);
  });

  it("UX-SKILL-36 names the AI app that changed the rules, and Undo says they are back as they were", async () => {
    api.undo.mockResolvedValueOnce({ id: "a1", kind: "changed", count: 1 });
    renderLine([{ id: "a1", kind: "changed", by: "Muse", count: 1, at: 5, texts: ["Reply in plain words."] }]);
    expect(screen.getByText("Muse changed your rules")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(api.undo).toHaveBeenCalledWith("a1"));
    expect(await screen.findByText("Put your rules back as they were.")).toBeTruthy();
  });

  it("folds changes by the same tool and undoes only the chosen change", async () => {
    renderLine([1, 2, 3, 4, 5].map((at) => ({ id: `c${at}`, kind: "changed", by: "Codex", count: 2, at })));
    fireEvent.click(screen.getByRole("button", { name: "Codex changed your rules 5 times" }));
    const buttons = screen.getAllByRole("button", { name: /^Undo / });
    fireEvent.click(buttons[2]);
    await screen.findByRole("status");
    expect({ buttons: buttons.length, calls: api.undo.mock.calls }).toEqual({ buttons: 5, calls: [["c3"]] });
  });

  it("Undo sends the change's id once and says it will not be done again", async () => {
    renderLine([added]);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(api.undo).toHaveBeenCalledWith("c1"));
    expect(api.undo).toHaveBeenCalledTimes(1);
    expect(await screen.findByText("Took 3 rules out of your tools. Wenlan won't add them again.")).toBeTruthy();
    expect(api.refresh).toHaveBeenCalled();
  });

  it("Undo of a change that still waits says it will not be sent, not that rules were taken out", async () => {
    api.undo.mockResolvedValueOnce({ id: "c3", kind: "added", count: 3, waiting: true });
    const onUndone = vi.fn();
    const client = new QueryClient();
    render(<QueryClientProvider client={client}><RulesAppliedLine lines={[{ ...added, id: "c3", waiting: true }]} onUndone={onUndone} /></QueryClientProvider>);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Wenlan won't send these 3 rules.")).toBeTruthy();
    expect(screen.queryByText(/Took/u)).toBeNull();
    expect(onUndone).toHaveBeenCalled();
  });

  it("Undo of a taken-out change says in the past tense that the rules were put back", async () => {
    api.undo.mockResolvedValueOnce({ id: "c2", kind: "taken_out", count: 1 });
    renderLine([out]);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Put 1 rule back in your tools. Wenlan won't take it out again.")).toBeTruthy();
  });

  it("Undo says some lines stayed, or that nothing was taken out when all stayed", async () => {
    api.undo.mockResolvedValueOnce({ id: "c1", kind: "added", count: 2, kept: 1 });
    const first = renderLine([added]);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Took 2 rules out of your tools. Wenlan won't add them again. 1 rule stayed because it is yours now.")).toBeTruthy();
    first.unmount();
    localStorage.clear();
    api.undo.mockResolvedValueOnce({ id: "c1", kind: "added", count: 0, kept: 3 });
    const second = renderLine([added]);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText("3 rules stayed because they are yours now.")).toBeTruthy();
    expect(second.container.textContent).not.toMatch(/Took/u);
  });

  it("UX-SKILL-55: a change held for a tool's file review shows Undo too", () => {
    renderLine([{ ...added, waiting: true }]);
    expect(screen.getByText("3 rules wait: a tool's rule file needs your review first")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
  });
});
