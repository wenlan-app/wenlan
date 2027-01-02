// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page } from "@playwright/test";
import type { FixSourceReport, Page as WenlanPage } from "../ui/lib/tauri";
import { createSpacesNavigationFixture } from "./fixtures/spacesNavigation";
import { openPrimaryDestination } from "./helpers/primaryNavigation";
import { openWikiNote } from "./helpers/wikiWorkspace";
import { installTauriMock } from "./tauriMock";

const TITLE = "Team offsite plan";
const LINE = "The offsite is on Monday in the north building.";
const SOURCE = `# ${TITLE}\n\nWe meet once a quarter.\n\n${LINE} Lunch is at noon.\n\nBring a laptop.\n`;
const REPLY = "The offsite is on Tuesday in the south building.";
const SHOTS = process.env.FIX_NOW_SHOTS;
const MEMORY = { kind: "memory", id: "mem-1", title: "Offsite is Monday, north building." } as const;
const OLD_CHAT = { kind: "memory", id: "mem-2", title: "Chat about the offsite, October", why: "original" } as const;
const REPORT: FixSourceReport = {
  corrected: [MEMORY],
  left: [OLD_CHAT, { kind: "memory", id: "mem-3", title: "Lunch order", why: "never_said_it" }],
  pages_to_check: [{ kind: "page", id: "p-2", title: "October calendar" }],
};

function fixture(sources: string[], basis?: WenlanPage["basis"]): WenlanPage {
  return {
    id: "fix-source-e2e", title: TITLE, summary: null, content: SOURCE, entity_id: null,
    domain: "Wenlan", space: "Wenlan", source_memory_ids: sources, version: 3, status: "active",
    creation_kind: "authored", review_status: "confirmed", created_at: "2026-12-20T12:00:00.000Z",
    last_compiled: "2026-12-20T12:00:00.000Z", last_modified: "2026-12-20T12:00:00.000Z", user_edited: false, basis,
  };
}

async function fixLine(page: Page, options: {
  sources?: string[]; basis?: WenlanPage["basis"]; undoLeft?: FixSourceReport["left"]; delay?: number; report?: FixSourceReport; fail?: boolean;
} = {}) {
  const mock = await installTauriMock(page, {
    locale: "en", rawActions: [], fixture: { ...createSpacesNavigationFixture(), pages: [fixture(options.sources ?? ["mem-1"], options.basis)] },
    pageScenario: { fixNowReply: REPLY, fixSource: options.report ?? REPORT, undoFixSourceLeft: options.undoLeft },
    ...(options.delay ? { delays: { fix_page_source: options.delay } } : {}),
  });
  if (options.fail) mock.failNext("fix_page_source", "HTTP POST /api/pages/x/fix/source returned 500");
  await page.goto("/");
  await openPrimaryDestination(page, "Docs");
  await openWikiNote(page, TITLE);
  const line = page.locator(".cm-line", { hasText: LINE });
  await line.click({ position: { x: 2, y: 4 } });
  await page.keyboard.press("Home");
  for (let i = 0; i < LINE.length; i += 1) await page.keyboard.press("Shift+ArrowRight");
  await page.getByTestId("fix-now-open").click();
  await page.getByTestId("fix-now-note").fill("It moved to Tuesday, south building");
  await page.getByTestId("fix-now-button").click();
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
  return mock;
}

const called = (mock: Awaited<ReturnType<typeof fixLine>>, command: string) =>
  mock.calls().filter((call) => call.command === command);

for (const width of [390, 1280]) {
  test(`ux_who_19_the_strip_says_what_else_was_fixed_and_one_undo_puts_all_back (${width})`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    const mock = await fixLine(page, { delay: 1500 });
    const source = page.getByTestId("fix-now-source");
    // The page is right at once; its source follows while Undo keeps the keys.
    await expect(source).toHaveText("Checking where this came from…");
    await expect(page.getByTestId("fix-now-undo")).toBeFocused();
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/source-checking-${width}.png` });
    await expect(source).toContainText("Also fixed where it came from: “Offsite is Monday, north building”.");
    await expect(source).toContainText("1 other page that may say the same is checked next.");
    await expect(source).toContainText("Left as is, so it still says the old thing: “Chat about the offsite, October”.");
    await expect(source).not.toContainText("Lunch order");
    await expect(page.getByTestId("fix-now-undo")).toBeFocused();
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/source-fixed-${width}.png` });
    expect(called(mock, "fix_page_source")[0]?.args).toMatchObject({
      id: "fix-source-e2e", request: { version: 4, was: LINE, now: REPLY, note: "It moved to Tuesday, south building" },
    });

    await page.getByTestId("fix-now-undo").click();
    await expect(page.locator(".cm-line", { hasText: LINE })).toBeVisible();
    await expect(page.getByTestId("fix-now-before")).toHaveCount(0);
    await expect.poll(() => called(mock, "update_page").find((call) => (call.args as { restoredFrom?: number }).restoredFrom === 3)?.args).toMatchObject({ restoredFrom: 3, content: SOURCE });
  });
}

test("ux_who_19_undo_before_the_source_answers_still_puts_the_source_back", async ({ page }) => {
  const mock = await fixLine(page, { delay: 2500, undoLeft: [{ ...MEMORY, why: "changed_since" }] });
  await page.getByTestId("fix-now-undo").click();
  await expect(page.locator(".cm-line", { hasText: REPLY })).toBeVisible();
  await expect.poll(() => called(mock, "update_page").filter((call) => (call.args as { restoredFrom?: number }).restoredFrom === 3).length).toBe(1);
  await expect(page.locator(".cm-line", { hasText: LINE })).toBeVisible();
  await expect(page.getByText("this couldn't be put back: “Offsite is Monday, north building”")).toBeVisible();
  await page.waitForTimeout(500);
  await expect(page.getByText("Also fixed where it came from")).toHaveCount(0);
  expect(called(mock, "update_page").filter((call) => (call.args as { restoredFrom?: number }).restoredFrom === 3)).toHaveLength(1);
});

test("ux_who_19_typed_past_before_the_source_answers_it_is_told_once_with_undo", async ({ page }) => {
  const mock = await fixLine(page, { delay: 4000 });
  await page.locator(".cm-line", { hasText: REPLY }).click();
  await page.keyboard.press("End");
  await page.keyboard.type(" More.");
  const told = page.getByText("Also fixed where it came from");
  await expect(told).toBeVisible({ timeout: 8000 });
  await page.getByRole("button", { name: "Undo", exact: true }).last().click();
  await expect(page.getByText("The page changed after the fix, so Undo would lose newer text.")).toBeVisible();
  expect(called(mock, "update_page").filter((call) => (call.args as { restoredFrom?: number }).restoredFrom === 3)).toHaveLength(0);
});

test("ux_who_19_closed_before_the_source_answers_it_is_told_once_with_undo", async ({ page }) => {
  const mock = await fixLine(page, { delay: 2000 });
  await page.getByTestId("fix-now-close").click();
  await expect(page.getByText("Also fixed where it came from")).toBeVisible();
  await page.getByRole("button", { name: "Undo", exact: true }).last().click();
  await expect.poll(() => called(mock, "update_page").filter((call) => (call.args as { restoredFrom?: number }).restoredFrom === 3).length).toBe(1);
  await expect(page.locator(".cm-line", { hasText: LINE })).toBeVisible();
});

test("ux_who_19_a_source_that_could_not_be_corrected_leaves_the_fix_and_says_so", async ({ page }) => {
  await fixLine(page, { fail: true });
  await expect(page.getByTestId("fix-now-source")).toHaveText("Couldn't check where this came from, so it may still say the old thing.");
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
});

test("ux_who_19_a_page_with_no_sources_says_nothing_about_them", async ({ page }) => {
  const mock = await fixLine(page, { sources: [] });
  await expect(page.getByTestId("fix-now-source")).toBeEmpty();
  expect(called(mock, "fix_page_source")).toEqual([]);
});

test("ux_who_19_a_page_it_relies_on_is_checked_too", async ({ page }) => {
  const mock = await fixLine(page, {
    sources: [],
    basis: [{ page_id: "page-facts", title: "Offsite facts", state: "ok", from_version: 1, to_version: 1, minor_only: false }],
  });
  await expect.poll(() => called(mock, "fix_page_source").length).toBe(1);
});
