// SPDX-License-Identifier: AGPL-3.0-only
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { i18n } from "../../../i18n";
import ActivityNow from "./ActivityNow";
import type { ActivityResponse } from "../../../lib/tauri";

const getActivityMock = vi.hoisted(() => vi.fn());
vi.mock("../../../lib/tauri", () => ({ getActivity: getActivityMock }));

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

function renderNow(data?: ActivityResponse | Promise<ActivityResponse>, onOpenIntelligence?: () => void) {
  if (data !== undefined) getActivityMock.mockReturnValue(data);
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <ActivityNow onOpenIntelligence={onOpenIntelligence} />
    </QueryClientProvider>,
  );
}

beforeEach(async () => {
  getActivityMock.mockReset();
  await i18n.changeLanguage("en");
});

describe("ActivityNow", () => {
  it("says how long pages stood still and what waits, beside what holds the work", async () => {
    const since = new Date(2026, 11, 24, 12).getTime() / 1000;
    renderNow(activity({ state: "waiting_for_idle", pages_stalled: { since, waiting: 82 } }));
    expect(await screen.findByTestId("activity-now-stalled"))
      .toHaveTextContent("No page has changed since Dec 24. 82 saved items are waiting for one.");
    expect(screen.getByTestId("activity-now-waiting")).toHaveTextContent("Waiting for your computer to be idle.");
  });

  it("names why pages stand still when no other line does", async () => {
    const since = new Date(2026, 11, 24, 12).getTime() / 1000;
    const everyday = { job: "everyday", lane: "on_device", model: "m", mode: "pinned", available: true } as const;
    const stalled = { everyday, pages_stalled: { since, waiting: 2 } };
    const writer = (mode: string, available: boolean) => ({ ...everyday, job: "synthesis", mode, available }) as ActivityResponse["synthesis"];
    for (const [synthesis, why] of [
      [writer("pinned", true), "Wenlan can work now and keeps trying."],
      [writer("pinned_unavailable", false), "Page updates are paused because their model is unavailable."],
      [writer("unconfigured", false), "Pages update when your AI tools write them"],
    ] as const) {
      const { unmount } = renderNow(activity({ ...stalled, synthesis }));
      expect(await screen.findByTestId("activity-now-stalled")).toHaveTextContent(why);
      unmount();
    }
    // A writer that failed on everything has nothing left to try.
    const failed = renderNow(activity({ ...stalled, pages_stalled: { since, waiting: 0, failed: 9 }, synthesis: writer("pinned", true) }));
    expect(await screen.findByTestId("activity-now-stalled"))
      .toHaveTextContent("9 saved items are waiting for one. Wenlan tried to write pages, but it failed each time.");
    failed.unmount();
    // Waiting for idle would never help without a writer.
    const waiting = renderNow(activity({ ...stalled, state: "waiting_for_idle", synthesis: writer("pinned_unavailable", false) }));
    expect(await screen.findByTestId("activity-now-stalled")).toHaveTextContent("Page updates are paused");
    waiting.unmount();
    // Blocked says why itself, and Wenlan may not be able to work now.
    renderNow(activity({ ...stalled, state: "blocked", everyday: { ...everyday, mode: "pinned_unavailable", available: false }, synthesis: writer("pinned", true) }));
    expect(await screen.findByTestId("activity-now-stalled")).not.toHaveTextContent("can work now");
  });

  it("does not call an unconfigured blocked system idle", async () => {
    renderNow(activity({
      state: "blocked",
      everyday: { job: "everyday", lane: "none", model: null, mode: "unconfigured", available: false },
      synthesis: { job: "synthesis", lane: "none", model: null, mode: "unconfigured", available: false },
    }));

    const line = await screen.findByTestId("activity-now-blocked");
    expect(line).toHaveTextContent(/Pages wait for an AI model/);
    expect(line).toHaveTextContent(/Settings → Intelligence/);
    expect(line).toHaveTextContent("wenlan models install");
    expect(line).not.toHaveTextContent("`");
    expect([...line.querySelectorAll("code")].map((node) => node.textContent)).toEqual(["wenlan models install", "wenlan keys set anthropic"]);
    expect(screen.queryByText(/no model is set up|no writing model/i)).toBeNull();
    expect(screen.queryByText("Blocked")).toBeNull();
    expect(screen.queryByTestId("activity-now-idle")).toBeNull();
  });

  it("says no model quietly when steeping is waiting or up to date, and not when on demand", async () => {
    const { unmount } = renderNow(activity({ state: "up_to_date" }));
    const line = await screen.findByTestId("activity-now-no-model");
    expect(line.querySelectorAll("code")).toHaveLength(2);
    unmount();
    const waiting = renderNow(activity({ state: "waiting_for_idle" }));
    expect(await screen.findByTestId("activity-now-no-model")).toBeInTheDocument();
    waiting.unmount();
    renderNow(activity({ state: "off" }));
    await screen.findByTestId("activity-now-off");
    expect(screen.queryByTestId("activity-now-no-model")).toBeNull();
  });

  it("shows no no-model line when a model works", async () => {
    renderNow(activity({ state: "up_to_date", everyday: { job: "everyday", lane: "on_device", model: "m", mode: "default", available: true } }));
    await screen.findByTestId("activity-now-idle");
    expect(screen.queryByTestId("activity-now-no-model")).toBeNull();
  });

  it("renders the commands as code in every language", () => {
    for (const lng of ["zh-Hans", "zh-Hant"] as const) {
      const copy = i18n.getFixedT(lng)("activityStatus.nowNoModel");
      expect(copy).toContain("<cmd>wenlan models install</cmd>");
      expect(copy).toContain("<key>wenlan keys set anthropic</key>");
      expect(copy).not.toContain("`");
    }
  });

  it("shows only real running steps", async () => {
    renderNow(activity({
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

    expect(await screen.findByTestId("activity-now-running")).toHaveTextContent("Steeping is running.");
    expect(screen.getByText("Summarize")).toBeInTheDocument();
    expect(screen.getByTestId("activity-now-running-step")).toHaveTextContent("Running");
    expect(screen.queryByTestId("activity-now-idle")).toBeNull();
  });

  it("keeps a known organizing state while per-step detail has not arrived", async () => {
    renderNow(activity({ state: "organizing" }));
    expect(await screen.findByTestId("activity-now-running")).toBeInTheDocument();
    expect(screen.queryByTestId("activity-now-running-step")).toBeNull();
    expect(screen.queryByTestId("activity-now-unknown")).toBeNull();
  });

  it("keeps provider details in Settings instead of the Activity overview", async () => {
    renderNow(activity({ everyday: { job: "everyday", lane: "anthropic", model: "selected-model", mode: "pinned", available: true } }));
    await screen.findByTestId("activity-now-idle");
    expect(screen.queryByText("Models and privacy")).toBeNull();
    expect(screen.queryByText(/selected-model/)).toBeNull();
  });

  it("offers Intelligence settings immediately when background work is blocked", async () => {
    const open = vi.fn();
    renderNow(activity({ state: "blocked" }), open);
    const button = await screen.findByRole("button", { name: "Open settings" });
    expect(button.closest("details")).toBeNull();
    await userEvent.click(button);
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("leaves given-up items to the calm row sentence, with no separate failure line", async () => {
    renderNow(activity({
      state: "blocked",
      assets: [{
        kind: "pages",
        state: "blocked",
        done: 0,
        total: 5,
        blocked: 5,
        steps: [{ name: "write", state: "blocked", done: 0, total: 5, failed: 2, job: "synthesis" }],
      }],
    }));

    expect(await screen.findByText("5 pages marked out of date")).toBeInTheDocument();
    expect(screen.queryByTestId("activity-now-failed")).toBeNull();
    expect(screen.queryByText(/could not be/i)).toBeNull();
    expect(screen.queryByTestId("activity-now-idle")).toBeNull();
  });

  it("keeps Detect counts in memories and Confirm counts in entities", async () => {
    renderNow(activity({
      state: "organizing",
      assets: [{
        kind: "entities", state: "running", done: 0, total: 4, blocked: 0,
        steps: [
          { name: "detect", state: "running", done: 1, total: 4, failed: 0, job: "everyday" },
          { name: "confirm", state: "idle", done: 2, total: 2, failed: 0, job: null },
        ],
      }],
      everyday: { job: "everyday", lane: "on_device", model: "local", mode: "pinned", available: true },
    }));

    expect(await screen.findByText("Detect")).toBeInTheDocument();
    expect(screen.getByText("1 / 4 memories")).toBeInTheDocument();
    expect(screen.getByText("Confirm")).toBeInTheDocument();
    expect(screen.getByText("2 / 2 entities")).toBeInTheDocument();
  });

  it.each([
    { language: "en", notes: "All active pages", idle: "Idle" },
    { language: "zh-Hans", notes: "所有使用中的页面", idle: "待机" },
    { language: "zh-Hant", notes: "所有使用中的頁面", idle: "待機" },
  ])("localizes the always-visible Pages row in $language", async ({ language, notes, idle }) => {
    await i18n.changeLanguage(language);
    renderNow(activity({
      assets: [{
        kind: "pages", state: "idle", done: 0, total: 0, blocked: 0,
        steps: [{ name: "write", state: "idle", done: 0, total: 0, failed: 0, job: "synthesis" }],
      }],
    }));

    expect(await screen.findByRole("heading", { name: notes })).toBeInTheDocument();
    expect(screen.getAllByText(idle)).toHaveLength(2);
  });

  it("says waiting for an idle computer without claiming work is running", async () => {
    renderNow(activity({ state: "waiting_for_idle" }));
    expect(await screen.findByTestId("activity-now-waiting")).toHaveTextContent(
      "Waiting for your computer to be idle.",
    );
    expect(screen.queryByTestId("activity-now-running")).toBeNull();
  });

  it("uses neutral paused wording for a selected but unavailable model", async () => {
    renderNow(activity({
      state: "blocked",
      everyday: { job: "everyday", lane: "external", model: "chosen", mode: "pinned_unavailable", available: false },
    }));
    expect(await screen.findByTestId("activity-now-blocked")).toHaveTextContent(/the AI model you chose is available again/i);
    expect(screen.queryByText(/its model is unavailable/i)).toBeNull();
    expect(screen.queryByText(/no .* model|choose a model|turn on/i)).toBeNull();
  });

  it("shows compact labeled asset and step rows while keeping long asset detail optional", async () => {
    renderNow(activity({
      state: "organizing",
      assets: [
        {
          kind: "memories", state: "running", done: 1, total: 2, blocked: 1,
          steps: [
            { name: "summarize", state: "running", done: 1, total: 2, failed: 0, job: "everyday" },
            { name: "link", state: "blocked", done: 1, total: 2, failed: 1, job: "everyday" },
          ],
        },
      ],
      everyday: { job: "everyday", lane: "on_device", model: "local", mode: "pinned", available: true },
    }));

    expect(await screen.findByTestId("activity-now-running")).toBeInTheDocument();
    expect(screen.queryByTestId("activity-now-failed")).toBeNull();
    expect(screen.getByRole("heading", { name: "Memories" })).toBeInTheDocument();
    expect(screen.getByText("Summarize")).toBeInTheDocument();
    expect(screen.getByText("Link")).toBeInTheDocument();
    expect(screen.getAllByText("1 / 2 memories")).toHaveLength(2);
    expect(screen.queryByText("Details")).toBeNull();
    expect(screen.getByText(/searchable/i)).toBeVisible();
  });

  it("distinguishes the turned-off state from idle", async () => {
    renderNow(activity({ state: "off" }));
    expect(await screen.findByTestId("activity-now-off")).toHaveTextContent("Steeping runs on demand.");
    expect(screen.queryByTestId("activity-now-idle")).toBeNull();
  });

  it("shows Prepare as running in On demand mode, not waiting", async () => {
    renderNow(activity({
      state: "off",
      assets: [{
        kind: "memories",
        state: "running",
        done: 40,
        total: 40,
        blocked: 0,
        steps: [
          { name: "store", state: "idle", done: 40, total: 40, failed: 0, job: null },
          { name: "embed", state: "running", done: 700, total: 1000, failed: 0, job: null },
          { name: "summarize", state: "idle", done: 40, total: 40, failed: 0, job: "everyday" },
        ],
      }],
    }));

    expect(await screen.findByTestId("activity-now-off")).toBeInTheDocument();
    const memories = screen.getByRole("region", { name: "Memories" });
    const step = within(memories).getByTestId("activity-now-running-step");
    expect(step).toHaveTextContent("Prepare");
    expect(step).toHaveTextContent("Running");
    expect(step).toHaveTextContent("700 / 1000 passages");
    expect(within(memories).queryByText("Waiting")).toBeNull();
  });

  it("keeps AI steps waiting On demand while Prepare runs beside them", async () => {
    renderNow(activity({
      state: "off",
      assets: [{
        kind: "memories",
        state: "running",
        done: 0,
        total: 8,
        blocked: 0,
        steps: [
          { name: "embed", state: "running", done: 1, total: 4, failed: 0, job: null },
          { name: "summarize", state: "running", done: 0, total: 8, failed: 0, job: "everyday" },
        ],
      }],
    }));

    await screen.findByTestId("activity-now-off");
    const running = screen.getAllByTestId("activity-now-running-step");
    expect(running).toHaveLength(1);
    expect(running[0]).toHaveTextContent("Prepare");
    expect(screen.getByText("Summarize").closest(".mem-activity-step")).toHaveTextContent("Waiting");
  });

  it("leaves out an idle Prepare step with nothing to prepare", async () => {
    renderNow(activity({
      assets: [{
        kind: "memories",
        state: "idle",
        done: 2,
        total: 2,
        blocked: 0,
        steps: [
          { name: "store", state: "idle", done: 2, total: 2, failed: 0, job: null },
          { name: "embed", state: "idle", done: 0, total: 0, failed: 0, job: null },
        ],
      }],
    }));

    expect(await screen.findByText("Store")).toBeInTheDocument();
    expect(screen.queryByText("Prepare")).toBeNull();
    expect(screen.queryByTestId("activity-now-unknown")).toBeNull();
  });

  it.each([
    { kind: "unknown state", payload: activity({ state: "unknown" }) },
    { kind: "unknown asset", payload: activity({ assets: [{ kind: "unknown", state: "idle", done: 0, total: 0, blocked: 0, steps: [] }] }) },
    { kind: "unknown step state", payload: activity({ assets: [{ kind: "memories", state: "unknown", done: 0, total: 0, blocked: 0, steps: [] }] }) },
    { kind: "unknown step", payload: activity({ assets: [{ kind: "memories", state: "idle", done: 0, total: 0, blocked: 0, steps: [{ name: "unknown", state: "idle", done: 0, total: 0, failed: 0, job: null }] }] }) },
  ])("does not call $kind payload idle", async ({ payload }) => {
    renderNow(payload);
    expect(await screen.findByTestId("activity-now-unknown")).toBeInTheDocument();
    expect(screen.queryByTestId("activity-now-idle")).toBeNull();
  });

  it("shows read errors and offers a real reread", async () => {
    getActivityMock.mockRejectedValueOnce(new Error("read failed"));
    getActivityMock.mockResolvedValueOnce(activity());
    renderNow();

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not read current work.");
    await userEvent.click(screen.getByRole("button", { name: "Read again" }));
    expect(await screen.findByTestId("activity-now-idle")).toBeInTheDocument();
  });
});
