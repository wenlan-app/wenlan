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

    await selectLine(page);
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
  await selectLine(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByRole("alert")).toContainText("move a source number");
  await expect(page.getByTestId("fix-now-note")).toHaveValue("Tuesday");
  await expect(page.locator(".cm-line", { hasText: LINE })).toBeVisible();
  await expect(page.getByTestId("fix-now-before")).toHaveCount(0);
});
