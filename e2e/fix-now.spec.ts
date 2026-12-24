// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page } from "@playwright/test";
import type { Page as WenlanPage } from "../src/lib/tauri";
import { createSpacesNavigationFixture } from "./fixtures/spacesNavigation";
import { openPrimaryDestination } from "./helpers/primaryNavigation";
import { openWikiNote } from "./helpers/wikiWorkspace";
import { installTauriMock } from "./tauriMock";

const TITLE = "Team offsite plan";
const LINE = "The offsite is on Monday in the north building.";
const SOURCE = `# ${TITLE}\n\nWe meet once a quarter to plan the next three months.\n\n${LINE} Lunch is at noon.\n\nBring a laptop and the notes from last time.\n`;
const REPLY = "The offsite is on Tuesday in the south building.";
const SHOTS = process.env.FIX_NOW_SHOTS;

function fixture(): WenlanPage {
  return {
    id: "fix-now-e2e", title: TITLE, summary: null, content: SOURCE, entity_id: null,
    domain: "Wenlan", space: "Wenlan", source_memory_ids: [], version: 3, status: "active",
    creation_kind: "authored", review_status: "confirmed", created_at: "2026-12-20T12:00:00.000Z",
    last_compiled: "2026-12-20T12:00:00.000Z", last_modified: "2026-12-20T12:00:00.000Z", user_edited: false,
  };
}

async function selectLine(page: Page) {
  const line = page.locator(".cm-line", { hasText: LINE });
  await line.click({ position: { x: 2, y: 4 } });
  await page.keyboard.press("Home");
  for (let i = 0; i < LINE.length; i += 1) await page.keyboard.press("Shift+ArrowRight");
}

/** Select the line, then open the box from the floating button. */
async function openBox(page: Page) {
  await selectLine(page);
  await page.getByTestId("fix-now-open").click();
  await expect(page.getByTestId("fix-now-note")).toBeFocused();
}

for (const width of [390, 1280]) {
  test(`Fix now rewrites the selected text and puts it back (${width})`, async ({ page }) => {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 800 });
    const defaults = createSpacesNavigationFixture();
    const mock = await installTauriMock(page, {
      locale: "en", rawActions: [], fixture: { ...defaults, pages: [fixture()] },
      pageScenario: { fixNowReply: REPLY },
    });
    await page.goto("/");
    await openPrimaryDestination(page, "Docs");
    await openWikiNote(page, TITLE);
    await expect(page.locator(".cm-line", { hasText: LINE })).toBeVisible();

    // Selecting moves nothing: only a small button floats at the selection.
    const after = page.locator(".cm-line", { hasText: "Bring a laptop" });
    const restingY = (await after.boundingBox())?.y;
    await selectLine(page);
    await expect(page.getByTestId("fix-now-open")).toBeVisible();
    await expect(page.getByTestId("fix-now-box")).toHaveCount(0);
    expect((await after.boundingBox())?.y).toBe(restingY);
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/0-button-${width}.png` });

    // The button opens the box focused; Escape closes it and gives the page focus back.
    await page.getByTestId("fix-now-open").click();
    await expect(page.getByTestId("fix-now-note")).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("fix-now-box")).toHaveCount(0);
    await expect(page.locator(".cm-content")).toBeFocused();

    await openBox(page);
    const box = page.getByTestId("fix-now-box");
    await expect(box).toBeVisible();
    await page.getByTestId("fix-now-note").fill("It moved to Tuesday, south building");
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/1-ask-${width}.png` });
    await page.getByTestId("fix-now-button").click();

    await expect(page.getByTestId("fix-now-before")).toContainText(LINE);
    await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/2-fixed-${width}.png` });

    await page.getByTestId("fix-now-undo").click();
    await expect(page.getByTestId("fix-now-before")).toHaveCount(0);
    await expect(page.locator(".cm-line", { hasText: LINE })).toBeVisible();
    expect(mock.calls().some((call) => call.command === "fix_page_range")).toBe(true);
    const putBack = mock.calls().filter((call) => call.command === "update_page").at(-1);
    expect(putBack?.args).toMatchObject({ content: SOURCE, expectedVersion: 4, restoredFrom: 3 });
  });
}

test("a refused fix says why and changes nothing", async ({ page }) => {
  const defaults = createSpacesNavigationFixture();
  const mock = await installTauriMock(page, {
    locale: "en", rawActions: [], fixture: { ...defaults, pages: [fixture()] },
    pageScenario: { fixNowReply: REPLY },
  });
  mock.failNext("fix_page_range", JSON.stringify({ code: "fix_markers_changed", error: "moved" }));
  await page.goto("/");
  await openPrimaryDestination(page, "Docs");
  await openWikiNote(page, TITLE);
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByRole("alert")).toContainText("move a source number");
  await expect(page.getByTestId("fix-now-note")).toHaveValue("Tuesday");
  await expect(page.locator(".cm-line", { hasText: LINE })).toBeVisible();
  await expect(page.getByTestId("fix-now-before")).toHaveCount(0);
});

test("the page takes no typing while Claude Code answers", async ({ page }) => {
  const defaults = createSpacesNavigationFixture();
  await installTauriMock(page, {
    locale: "en", rawActions: [], fixture: { ...defaults, pages: [fixture()] },
    pageScenario: { fixNowReply: REPLY }, delays: { fix_page_range: 1500 },
  });
  await page.goto("/");
  await openPrimaryDestination(page, "Docs");
  await openWikiNote(page, TITLE);
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByTestId("fix-now-box")).toContainText("You can type again when it answers.");
  await page.locator(".cm-line", { hasText: "Bring a laptop" }).click();
  await page.keyboard.type("typed while waiting ");
  await expect(page.locator(".cm-content")).not.toContainText("typed while waiting");
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
});

async function openFixturePage(page: Page, pages: WenlanPage[], options: Parameters<typeof installTauriMock>[1]["pageScenario"] = {}, delays?: Record<string, number>) {
  const defaults = createSpacesNavigationFixture();
  const mock = await installTauriMock(page, {
    locale: "en", rawActions: [], fixture: { ...defaults, pages },
    pageScenario: { fixNowReply: REPLY, ...options }, ...(delays ? { delays } : {}),
  });
  await page.goto("/");
  await openPrimaryDestination(page, "Docs");
  await openWikiNote(page, TITLE);
  await expect(page.locator(".cm-line", { hasText: LINE })).toBeVisible();
  return mock;
}

test("a change from elsewhere after selecting is refused, never fixed in the wrong place", async ({ page }) => {
  const mock = await openFixturePage(page, [fixture()]);
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  // Another tool adds a line above the selection; the editor has not seen it.
  const changed = SOURCE.replace("We meet once", "A new first line.\n\nWe meet once");
  await page.evaluate(async (content) => {
    await (window as unknown as { __wenlanTauriInvoke: (c: string, a: unknown) => Promise<unknown> })
      .__wenlanTauriInvoke("update_page", { id: "fix-now-e2e", content, expectedVersion: 3, callerId: "wenlan-app", operationId: "e2e-elsewhere" });
  }, changed);
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByRole("alert")).toContainText("The page changed");
  await expect(page.getByTestId("fix-now-note")).toBeFocused();
  expect(mock.calls().some((call) => call.command === "fix_page_range")).toBe(false);
});

test("leaving the page while Claude Code answers and coming back shows the fix with Undo", async ({ page }) => {
  const other = { ...fixture(), id: "fix-now-other", title: "Reading list", content: "# Reading list\n\nTwo books.\n" };
  await openFixturePage(page, [fixture(), other], {}, { fix_page_range: 1500 });
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByTestId("fix-now-box")).toContainText("You can type again when it answers.");
  await openWikiNote(page, "Reading list");
  await expect(page.locator(".cm-line", { hasText: "Two books." })).toBeVisible();
  await page.waitForTimeout(1800);
  await openWikiNote(page, TITLE);
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
  await expect(page.getByTestId("fix-now-undo")).toBeEnabled();
  await page.locator(".cm-line", { hasText: "Bring a laptop" }).click();
  await page.keyboard.type("typing works ");
  await expect(page.locator(".cm-content")).toContainText("typing works");
});

test("undo keys wait while Claude Code answers", async ({ page }) => {
  const mock = await openFixturePage(page, [fixture()], {}, { fix_page_range: 1500 });
  const laptop = page.locator(".cm-line", { hasText: "Bring a laptop" });
  await laptop.click();
  await page.keyboard.press("End");
  await page.keyboard.type(" Extra words.");
  await expect.poll(() => mock.calls().filter((call) => call.command === "update_page").length).toBeGreaterThan(0);
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByTestId("fix-now-box")).toContainText("You can type again when it answers.");
  await page.locator(".cm-content").focus();
  await page.keyboard.press("ControlOrMeta+z");
  await page.keyboard.press("ControlOrMeta+z");
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
  await expect(page.locator(".cm-content")).toContainText("Extra words.");
});

test("after a fix, a new selection offers Fix now and puts the Fixed strip away", async ({ page }) => {
  await openFixturePage(page, [fixture()]);
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByTestId("fix-now-before")).toBeVisible();
  const laptop = page.locator(".cm-line", { hasText: "Bring a laptop" });
  await laptop.click({ position: { x: 2, y: 4 } });
  await page.keyboard.press("Home");
  await page.keyboard.press("Shift+End");
  await expect(page.getByTestId("fix-now-open")).toBeVisible();
  await page.getByTestId("fix-now-open").click();
  await expect(page.getByTestId("fix-now-note")).toBeFocused();
  await expect(page.getByTestId("fix-now-before")).toHaveCount(0);
  await expect(page.getByRole("alert")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("fix-now-box")).toHaveCount(0);
});
