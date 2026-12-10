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

import { RulesAppliedLine } from "./RulesAppliedLine";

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
    api.undo.mockResolvedValue({ id: "c1", kind: "added", count: 3 });
    api.refresh.mockResolvedValue(undefined);
  });

  it("says what Wenlan did in plain words, with Undo, and shows nothing when nothing happened", () => {
    const { container, unmount } = renderLine([added, out]);
    expect(screen.getByText("3 rules added from your pages")).toBeTruthy();
    expect(screen.getByText("1 rule taken out of your tools: no evidence")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Undo" })).toHaveLength(2);
    expect(container.textContent).not.toMatch(/c1|c2|\//u);
    expect(container.querySelector("li, [role='row']")).toBeNull();
    unmount();
    expect(renderLine([]).container.textContent).toBe("");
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
    api.undo.mockResolvedValueOnce({ id: "c1", kind: "added", count: 0, kept: 3 });
    const second = renderLine([added]);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText("3 rules stayed because they are yours now.")).toBeTruthy();
    expect(second.container.textContent).not.toMatch(/Took/u);
  });

  it("UX-SKILL-54: a change held for a tool's file review shows Undo too", () => {
    renderLine([{ ...added, waiting: true }]);
    expect(screen.getByText("3 rules wait: a tool's rule file needs your review first")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
  });
});
