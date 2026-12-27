// SPDX-License-Identifier: AGPL-3.0-only
// The Activity row in the sidebar, and what Activity says when no AI is set
// or pages kept their last version.
import { expect, test, type Page } from "@playwright/test";
import type { ActivityResponse } from "../../src/lib/tauri";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";
import { openActivity, openBackground, openPrimaryDestination } from "./helpers/primaryNavigation";

const WIDTHS = [1280, 375] as const;
const VIEWS = ["Docs", "Topics", "Spaces", "Graph"] as const;

const ACTIVITY_FIXTURE: ActivityResponse = {
  state: "organizing",
  last_activity_at: 1_783_728_000,
  assets: [
    {
      kind: "memories",
      state: "running",
      done: 7,
      total: 12,
      blocked: 0,
      steps: [
        { name: "store", state: "idle", done: 12, total: 12, failed: 0, job: null },
        {
          name: "summarize",
          state: "running",
          done: 7,
          total: 12,
          failed: 0,
          job: "everyday",
        },
        { name: "link", state: "idle", done: 7, total: 12, failed: 0, job: "everyday" },
      ],
    },
    {
      kind: "entities",
      state: "idle",
      done: 9,
      total: 21,
      blocked: 0,
      steps: [
        { name: "detect", state: "idle", done: 12, total: 12, failed: 0, job: "everyday" },
        { name: "confirm", state: "idle", done: 9, total: 21, failed: 0, job: null },
      ],
    },
    {
      kind: "pages",
      state: "idle",
      done: 3,
      total: 3,
      blocked: 0,
      steps: [
        { name: "write", state: "idle", done: 3, total: 3, failed: 0, job: "synthesis" },
      ],
    },
  ],
  everyday: {
    job: "everyday",
    lane: "on_device",
    model: "Qwen3 4B",
    mode: "auto",
    available: true,
  },
  synthesis: {
    job: "synthesis",
    lane: "anthropic",
    model: "Claude Sonnet",
    mode: "pinned",
    available: true,
  },
  refinement: { ready_for_review: 0, not_ready: 0, found_not_applied: 0, groups: [] },
};

async function installActivityFixture(page: Page): Promise<void> {
  await page.addInitScript((fixture) => {
    const internals = window.__TAURI_INTERNALS__;
    if (!internals) return;
    const orig = internals.invoke.bind(internals);
    internals.invoke = (async (command: string, args?: unknown) => {
      if (command === "get_activity") return fixture;
      return orig(command, args);
    }) as typeof internals.invoke;
  }, ACTIVITY_FIXTURE);
}

async function openSidebar(page: Page): Promise<void> {
  const aside = page.locator("aside").first();
  await expect(aside).toBeAttached();
  if ((await aside.getAttribute("aria-hidden")) === "true") {
    await page.locator('[data-sidebar-toggle="true"]').click();
    await expect(aside).toHaveAttribute("aria-hidden", "false");
  }
}

for (const width of WIDTHS) {
  test(`the Activity row remains reachable across views at ${width}px`, async ({ page }) => {
    const errors = collectBrowserErrors(page);
    await page.setViewportSize({ width, height: 900 });
    await installTauriMock(page, { locale: "en", rawActions: [], memories: [] });
    await installActivityFixture(page);
    await page.goto("/");
    const navigation = page.getByRole("navigation", { name: "Primary navigation" });
    const row = navigation.getByRole("button", { name: "Activity", exact: true });

    for (const view of VIEWS) {
      await openSidebar(page);
      await openPrimaryDestination(page, view);
      // Navigation closes the overlay drawer at narrow widths; reopen it to
      // verify the row a phone shows rather than a hidden node.
      await openSidebar(page);
      await expect(row).toBeInViewport({ ratio: 1 });
      const documentOverflow = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      );
      expect(documentOverflow, `document overflow on ${view}`).toBeLessThanOrEqual(1);
    }

    await row.focus();
    await page.keyboard.press("Enter");
    await openBackground(page);
    await expect(page.getByTestId("activity-now")).toBeVisible();
    await openSidebar(page);
    await expect(row).toHaveAttribute("aria-current", "page");
    await expect(navigation.locator('[aria-current="page"]')).toHaveCount(1);
    expect(errors.pageErrors).toEqual([]);
    expect(errors.consoleErrors).toEqual([]);
  });
}

const IDLE_ACTIVITY: ActivityResponse = {
  state: "blocked",
  last_activity_at: null,
  assets: [],
  everyday: { job: "everyday", lane: "none", model: null, mode: "unconfigured", available: false },
  synthesis: { job: "synthesis", lane: "none", model: null, mode: "unconfigured", available: false },
  refinement: { ready_for_review: 0, not_ready: 0, found_not_applied: 0, groups: [] },
};

async function installPr4ActivityFixture(page: Page, activity: ActivityResponse): Promise<void> {
  await page.addInitScript((fixture) => {
    const internals = window.__TAURI_INTERNALS__;
    if (!internals) return;
    const orig = internals.invoke.bind(internals);
    internals.invoke = (async (command: string, args?: unknown) => {
      if (command === "get_activity") return fixture;
      return orig(command, args);
    }) as typeof internals.invoke;
  }, activity);
}

test("Activity status stays neutral without configured AI and keeps Activity sections visible", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page, { locale: "en", rawActions: [], memories: [] });
  await installPr4ActivityFixture(page, IDLE_ACTIVITY);
  await page.goto("/");

  await openActivity(page);
  await openBackground(page);

  await expect(page.getByRole("heading", { name: "Activity", level: 1 })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Steeping", level: 2 })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Suggestions", level: 2 })).toBeVisible();
  await expect(page.getByTestId("activity-now-blocked")).toBeVisible();
  await expect(page.getByTestId("activity-now-idle")).toHaveCount(0);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByText(/turn on model|choose a model|configure a model/i)).toHaveCount(0);
  expect(errors.pageErrors).toEqual([]);
  expect(errors.consoleErrors).toEqual([]);
});

test("pages that kept their last version raise no warning on Activity", async ({ page }) => {
  await installTauriMock(page, { locale: "en", rawActions: [], memories: [] });
  await installPr4ActivityFixture(page, {
    ...IDLE_ACTIVITY,
    state: "up_to_date",
    synthesis: { job: "synthesis", lane: "on_device", model: "qwen3.5-9b", mode: "pinned", available: true },
    assets: [{
      kind: "pages",
      state: "idle",
      done: 0,
      total: 2,
      blocked: 2,
      steps: [{ name: "write", state: "idle", done: 0, total: 2, failed: 2, job: "synthesis" }],
    }],
  });
  await page.goto("/");

  await openActivity(page);
  await openBackground(page);
  await expect(page.getByTestId("activity-now")).toBeVisible();
  await expect(page.getByTestId("activity-now-failed")).toHaveCount(0);
});
