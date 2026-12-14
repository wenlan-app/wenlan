// SPDX-License-Identifier: AGPL-3.0-only
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import "../../../i18n";

const api = vi.hoisted(() => ({ enabled: vi.fn(), set: vi.fn() }));
vi.mock("../../../lib/tauri", () => ({
  weeklyRulesEnabled: api.enabled,
  setWeeklyRulesEnabled: api.set,
}));

import { WeeklyRulesSetting } from "./WeeklyRulesSetting";

const NAME = "Learn from the week";

function renderSetting() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <WeeklyRulesSetting />
    </QueryClientProvider>,
  );
}

describe("Learn from the week setting", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    let value = false;
    api.enabled.mockImplementation(async () => value);
    api.set.mockImplementation(async (on: boolean) => { value = on; });
  });

  it("UX-SKILL-54 is off until the person turns it on, and says what it does in one quiet line", async () => {
    renderSetting();
    const toggle = await screen.findByRole("button", { name: NAME });
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByText("Once a week, at night, what you ask for again becomes a rule. You can undo it.")).toBeInTheDocument();
    fireEvent.click(toggle);
    await waitFor(() => expect(screen.getByRole("button", { name: NAME })).toHaveAttribute("aria-pressed", "true"));
    expect(api.set).toHaveBeenLastCalledWith(true);
    fireEvent.click(screen.getByRole("button", { name: NAME }));
    await waitFor(() => expect(screen.getByRole("button", { name: NAME })).toHaveAttribute("aria-pressed", "false"));
    expect(api.set).toHaveBeenLastCalledWith(false);
  });

  it("UX-SKILL-54 keeps the old position and says so when saving fails", async () => {
    api.set.mockRejectedValue(new Error("no"));
    renderSetting();
    fireEvent.click(await screen.findByRole("button", { name: NAME }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t change this. Try again.");
    expect(screen.getByRole("button", { name: NAME })).toHaveAttribute("aria-pressed", "false");
  });
});
