// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import ActivityStatus from "./ActivityStatus";
import type { ActivityResponse, RegisteredSource } from "../../../lib/tauri";

const getActivityMock = vi.hoisted(() => vi.fn());
const listRegisteredSourcesMock = vi.hoisted(() => vi.fn());

vi.mock("../../../lib/tauri", () => ({ getActivity: getActivityMock, listRegisteredSources: listRegisteredSourcesMock }));

function source(fields: Partial<RegisteredSource>): RegisteredSource {
  return { id: "s1", source_type: "directory", path: "/Users/me/Notes", status: "Active", last_sync: 1, file_count: 3, memory_count: 0, ...fields };
}

function activity(fields: Partial<ActivityResponse> = {}): ActivityResponse {
  return {
    state: "up_to_date",
    last_activity_at: null,
    assets: [],
    everyday: { job: "everyday", lane: "none", model: null, mode: "unconfigured", available: false },
    synthesis: { job: "synthesis", lane: "none", model: null, mode: "unconfigured", available: false },
    refinement: { ready_for_review: 0, not_ready: 0, found_not_applied: 0, groups: [] },
    ...fields,
  };
}

function renderStatus(data: ActivityResponse, onOpenActivity = vi.fn()) {
  getActivityMock.mockResolvedValue(data);
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return {
    onOpenActivity,
    ...render(
      <QueryClientProvider client={queryClient}>
        <>
          <ActivityStatus onOpenActivity={onOpenActivity} />
          <button>Outside</button>
        </>
      </QueryClientProvider>,
    ),
  };
}

beforeEach(() => { getActivityMock.mockReset(); listRegisteredSourcesMock.mockReset(); });

describe("ActivityStatus", () => {
  it("keeps a neutral Pulse for idle and unconfigured activity, and opens the summary before Activity", async () => {
    const onOpenActivity = vi.fn();
    renderStatus(activity({ state: "blocked" }), onOpenActivity);

    const button = await screen.findByRole("button", { name: "Activity" });
    expect(button).not.toHaveAttribute("data-state");
    expect(screen.getByTestId("activity-status-icon")).toHaveAttribute("data-icon-kind", "pulse");
    await userEvent.click(button);
    expect(screen.getByRole("dialog")).toBeVisible();
    expect(onOpenActivity).not.toHaveBeenCalled();
    await userEvent.click(screen.getByTestId("activity-summary-open"));
    expect(onOpenActivity).toHaveBeenCalledOnce();
  });

  it("uses the light pulse only when a real step is running", async () => {
    renderStatus(activity({
      state: "organizing",
      assets: [{
        kind: "memories",
        state: "running",
        done: 1,
        total: 2,
        blocked: 0,
        steps: [{ name: "summarize", state: "running", done: 1, total: 2, failed: 0, job: "everyday" }],
      }],
    }));

    const button = await screen.findByRole("button", { name: "Activity, Steeping" });
    expect(button).toHaveAttribute("data-state", "organizing");
    expect(screen.getByTestId("activity-status-icon")).toHaveClass("mem-activity-pulse-running");
    expect(screen.getByTestId("activity-status-icon")).toHaveAttribute("data-icon-kind", "pulse");
  });

  it("never says Steeping in On demand, even with steps waiting", async () => {
    renderStatus(activity({
      state: "off",
      everyday: { job: "everyday", lane: "on_device", model: "a-model", mode: "pinned", available: true },
      assets: [{
        kind: "memories",
        state: "running",
        done: 1,
        total: 2,
        blocked: 0,
        steps: [{ name: "summarize", state: "running", done: 1, total: 2, failed: 0, job: "everyday" }],
      }],
    }));

    const button = await screen.findByRole("button", { name: "Activity" });
    expect(button).not.toHaveAttribute("data-state");
    expect(screen.getByTestId("activity-status-icon")).not.toHaveClass("mem-activity-pulse-running");
  });

  it("keeps the calm icon when pages only kept their last version", async () => {
    const onOpenActivity = vi.fn();
    renderStatus(activity({
      state: "up_to_date",
      synthesis: { job: "synthesis", lane: "on_device", model: "qwen3.5-9b", mode: "pinned", available: true },
      assets: [{
        kind: "pages",
        state: "idle",
        done: 289,
        total: 327,
        blocked: 38,
        steps: [{ name: "write", state: "idle", done: 289, total: 327, failed: 38, job: "synthesis" }],
      }],
    }), onOpenActivity);

    const button = await screen.findByRole("button", { name: "Activity" });
    expect(button).not.toHaveAttribute("data-state");
    expect(screen.getByTestId("activity-status-icon")).toHaveAttribute("data-icon-kind", "pulse");
    await userEvent.click(button);
    expect(screen.getByRole("dialog")).toBeVisible();
    expect(screen.getByTestId("activity-asset-pages")).toHaveTextContent("289 current · 38 kept their last version");
    expect(screen.getByTestId("activity-asset-pages")).not.toHaveTextContent(/blocked|failed/i);
    expect(onOpenActivity).not.toHaveBeenCalled();
    await userEvent.click(screen.getByTestId("activity-summary-open"));
    expect(onOpenActivity).toHaveBeenCalledOnce();
  });

  it("stays calm when no model is set up, because AI tools still do the work", async () => {
    renderStatus(activity({ state: "blocked" }));
    const button = await screen.findByRole("button", { name: "Activity" });
    expect(button).not.toHaveAttribute("data-state");
    expect(screen.getByTestId("activity-status-icon")).toHaveAttribute("data-icon-kind", "pulse");
  });

  it("hands forward Tab from the open trigger to the summary action, but leaves Shift+Tab alone", async () => {
    renderStatus(activity({ state: "blocked" }));
    const trigger = await screen.findByRole("button", { name: "Activity" });
    await userEvent.click(trigger);
    await screen.findByRole("dialog");
    expect(trigger).toHaveFocus();

    expect(fireEvent.keyDown(trigger, { key: "Tab", shiftKey: true })).toBe(true);
    expect(trigger).toHaveFocus();
    expect(fireEvent.keyDown(trigger, { key: "Tab" })).toBe(false);
    expect(screen.getByTestId("activity-summary-open")).toHaveFocus();

    await userEvent.tab();
    expect(screen.getByRole("button", { name: "Outside" })).toHaveFocus();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("hands forward Tab to the retry action when activity loading failed", async () => {
    getActivityMock.mockRejectedValueOnce(new Error("offline"));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={queryClient}><ActivityStatus onOpenActivity={vi.fn()} /></QueryClientProvider>);

    const trigger = await screen.findByTestId("activity-status");
    await userEvent.click(trigger);
    await screen.findByRole("alert");
    const retry = screen.getByRole("button", { name: "Read again" });
    expect(fireEvent.keyDown(trigger, { key: "Tab" })).toBe(false);
    expect(retry).toHaveFocus();
  });

  it("says a source that cannot be reached in Activity's place and opens it", async () => {
    getActivityMock.mockResolvedValue(activity());
    listRegisteredSourcesMock.mockResolvedValue([
      source({ id: "gone", path: "/Volumes/Backup/Research/", status: { Unavailable: "missing" } }),
      source({ id: "paused", path: "/Users/me/Paused", status: "Paused" }),
      source({ id: "fine", path: "/Users/me/Notes" }),
    ]);
    const onOpenSource = vi.fn();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={queryClient}><ActivityStatus onOpenActivity={vi.fn()} onOpenSource={onOpenSource} /></QueryClientProvider>);

    const trigger = await screen.findByRole("button", { name: "1 source can't be reached" });
    expect(trigger).toHaveAttribute("data-state", "source");
    expect(screen.getByTestId("activity-status-icon")).toHaveAttribute("data-icon-kind", "attention");
    await userEvent.click(trigger);
    const list = screen.getByTestId("activity-summary-sources");
    expect(list).toHaveTextContent("Research");
    expect(list).toHaveTextContent("Wenlan can't find this folder.");
    expect(list).not.toHaveTextContent("Paused");
    expect(fireEvent.keyDown(trigger, { key: "Tab" })).toBe(false);
    const open = screen.getByRole("button", { name: "Take a look" });
    expect(open).toHaveFocus();
    await userEvent.click(open);
    expect(onOpenSource).toHaveBeenCalledWith(expect.objectContaining({ id: "gone" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("lists three sources that cannot be reached, then how many more, which opens the list", async () => {
    getActivityMock.mockResolvedValue(activity());
    listRegisteredSourcesMock.mockResolvedValue(["A", "B", "C", "D", "E"].map((name) =>
      source({ id: name, path: `/Volumes/Old/${name}`, status: { Error: "read failed" } })));
    const onOpenSource = vi.fn();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(<QueryClientProvider client={queryClient}><ActivityStatus onOpenActivity={vi.fn()} onOpenSource={onOpenSource} /></QueryClientProvider>);

    await userEvent.click(await screen.findByRole("button", { name: "5 sources can't be reached" }));
    expect(screen.getAllByRole("button", { name: "Take a look" })).toHaveLength(3);
    expect(screen.getByTestId("activity-summary-sources")).toHaveTextContent("Wenlan couldn't read it the last time it checked.");
    await userEvent.click(screen.getByRole("button", { name: "2 more" }));
    expect(onOpenSource).toHaveBeenCalledWith(null);
  });

  it("does not check sources without a way to open them", async () => {
    renderStatus(activity());
    await screen.findByRole("button", { name: "Activity" });
    expect(listRegisteredSourcesMock).not.toHaveBeenCalled();
  });


  it("UX-HOME-8 shows a small dot and says so when something on Activity needs the person", async () => {
    getActivityMock.mockResolvedValue(activity());
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const onOpenActivity = vi.fn();
    render(<QueryClientProvider client={queryClient}><ActivityStatus onOpenActivity={onOpenActivity} needsYou /></QueryClientProvider>);
    const row = await screen.findByRole("button", { name: "Activity: something needs you" });
    expect(screen.getByTestId("activity-needs-you")).toBeInTheDocument();
    // It goes straight to the view where the thing waits, not to the summary card.
    fireEvent.click(row);
    expect(onOpenActivity).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
});
