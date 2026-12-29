// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Locator, type Page } from "@playwright/test";
import { createOneSidebarFixture } from "./fixtures/oneSidebar";
import { openMore, showDocsTree } from "./helpers/wikiWorkspace";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";

/** The rows at the top level of the list, by name, in the order they stand. */
const names = (tree: Locator) => tree.locator(".notes-list-scroll > .notes-inventory-collections > li")
  .evaluateAll((rows) => rows.map((row) => row.querySelector(".notes-inventory-scope")?.textContent?.trim()));
const row = (tree: Locator, name: string) => tree.locator("li[data-row]").filter({ has: tree.page().getByRole("button", { name, exact: true }) }).last().locator("> .notes-inventory-collection-row");

async function open(page: Page, size = { width: 1280, height: 860 }) {
  await page.setViewportSize(size);
  const errors = collectBrowserErrors(page);
  await installTauriMock(page, { locale: "en", rawActions: [], preserveLocalStorage: true, fixture: createOneSidebarFixture() });
  await page.goto("/");
  return { tree: await showDocsTree(page), errors };
}

/** Drag slowly enough for the line that shows where the row will land. */
async function drag(page: Page, from: Locator, to: Locator, part: "top" | "bottom") {
  const start = (await from.boundingBox())!, end = (await to.boundingBox())!;
  await page.mouse.move(start.x + 60, start.y + start.height / 2);
  await page.mouse.down();
  await page.mouse.move(end.x + 60, end.y + end.height / 2, { steps: 6 });
  await page.mouse.move(end.x + 60, part === "top" ? end.y + 3 : end.y + end.height - 3, { steps: 3 });
}

test("one sidebar lists Spaces and folders together, and More holds the rest (UX-FIND-4)", async ({ page }) => {
  const { tree, errors } = await open(page);
  await expect(page.locator(".wiki-workspace-directory")).toHaveCount(0);
  const shown = await names(tree);
  // The most used that fit, A to Z, a folder of no Space among them.
  expect(shown.length).toBeGreaterThan(4);
  expect(shown).toEqual([...shown].sort((a, b) => a!.localeCompare(b!)));
  expect(shown).toContain("backups");
  // Everything the list has room for is on screen; the page itself never scrolls sideways.
  const more = tree.locator(".notes-inventory-more");
  await expect(more).toBeInViewport();
  await expect(more).toHaveText(`More (${19 - shown.length})`);
  await openMore(tree);
  await tree.getByRole("searchbox").fill("writing");
  await expect(tree.getByRole("button", { name: "writing", exact: true })).toBeVisible();
  await tree.getByRole("searchbox").fill("");
  await expect(tree.getByRole("button", { name: "Open Loose thought", exact: true })).toBeVisible();
  await tree.getByRole("button", { name: "All Spaces", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Spaces", exact: true })).toBeAttached();
  expect(errors.pageErrors).toEqual([]);
  expect(errors.consoleErrors).toEqual([]);
});

for (const height of [700, 760, 900]) {
  test(`at ${height} high the list fits the window, and opening More brings what it holds into view`, async ({ page }) => {
    const { tree } = await open(page, { width: 1440, height });
    await expect(tree.locator(".notes-inventory-more")).toBeInViewport({ ratio: 1 });
    expect(await tree.locator(".notes-inventory-more").evaluate((more) => {
      const nav = more.closest(".notes-rail-nav")!;
      return nav.scrollHeight - nav.clientHeight;
    })).toBe(0);
    await tree.locator(".notes-inventory-more").click();
    await expect(tree.getByRole("searchbox")).toBeInViewport({ ratio: 1 });
    await expect(tree.locator("[data-sidebar-more] li[data-row]").nth(2)).toBeInViewport({ ratio: 1 });
  });
}

test("the list makes room as Recent fills, and folding Recent moves nothing", async ({ page }) => {
  const { tree } = await open(page, { width: 1440, height: 900 });
  const over = () => tree.locator(".notes-inventory-more").evaluate((more) => {
    const nav = more.closest(".notes-rail-nav")!;
    return nav.scrollHeight - nav.clientHeight;
  });
  const recent = page.locator(".notes-recent-pages");
  const before = (await names(tree)).length;
  await openMore(tree);
  for (const title of ["Another loose thought", "Loose thought"]) await tree.getByRole("button", { name: `Open ${title}`, exact: true }).click();
  await tree.locator(".notes-inventory-more").click();
  await expect(recent.locator(".notes-recent-page")).not.toHaveCount(0);
  await expect.poll(over).toBe(0);
  const shown = await names(tree);
  expect(shown.length).toBeLessThan(before);
  await recent.getByRole("button", { name: "Recent", exact: true }).click();
  await expect(recent.locator(".notes-recent-page")).toHaveCount(0);
  expect(await names(tree)).toEqual(shown);
});

test("a new folder with no room in the list opens More and is brought into view", async ({ page }) => {
  const { tree, errors } = await open(page, { width: 1440, height: 700 });
  // In an order of the person's own, a new row joins at the end.
  await tree.getByRole("button", { name: "cooking", exact: true }).focus();
  await page.keyboard.press("Alt+ArrowUp");
  await expect.poll(async () => (await names(tree))[0]).toBe("cooking");
  await page.getByRole("button", { name: "New page or folder", exact: true }).click();
  await page.getByRole("menuitem", { name: /^New folder/ }).click();
  await tree.locator("form").getByRole("textbox").fill("zz last of all");
  await page.keyboard.press("Enter");
  await expect(tree.locator("[data-sidebar-more]").getByRole("button", { name: "zz last of all", exact: true })).toBeInViewport({ ratio: 1 });
  expect(errors.pageErrors).toEqual([]);
});

test("rows are dragged and moved by keyboard into an order that is kept", async ({ page }) => {
  const { tree, errors } = await open(page);
  const before = (await names(tree)) as string[];
  const [first, second, third] = before;
  await drag(page, row(tree, first), row(tree, third), "bottom");
  await expect(tree.locator("[data-drop-line]")).toHaveCount(1);
  await page.mouse.up();
  await expect.poll(() => names(tree)).toEqual([second, third, first, ...before.slice(3)]);
  await expect(tree.locator("[data-drop-line]")).toHaveCount(0);

  await tree.getByRole("button", { name: first, exact: true }).focus();
  await page.keyboard.press("Alt+ArrowUp");
  await expect.poll(() => names(tree)).toEqual([second, first, third, ...before.slice(3)]);
  await expect(tree.getByRole("button", { name: first, exact: true })).toBeFocused();

  // Dropped on More, a row waits there.
  const label = await tree.locator(".notes-inventory-more").textContent();
  await drag(page, row(tree, second), tree.locator(".notes-inventory-more"), "bottom");
  await page.mouse.up();
  await expect.poll(() => names(tree)).toEqual([first, third, ...before.slice(3)]);
  await expect(tree.locator(".notes-inventory-more")).not.toHaveText(label!);
  expect(errors.pageErrors).toEqual([]);
  expect(errors.consoleErrors).toEqual([]);
});

test("a page dropped on a folder moves into it, a folder never does", async ({ page }) => {
  const { tree } = await open(page);
  const [first, second] = (await names(tree)) as string[];
  await tree.getByRole("button", { name: `Expand ${first}`, exact: true }).click();
  const moved = tree.getByRole("button", { name: `Open ${first} page 1`, exact: true });
  await drag(page, moved, row(tree, second), "bottom");
  await page.mouse.up();
  await expect(moved).toHaveCount(0);
  await tree.getByRole("button", { name: `Expand ${second}`, exact: true }).click();
  await expect(moved).toBeVisible();
});

test("a folder is renamed in its row, and stays open after a refresh", async ({ page }) => {
  const { tree } = await open(page);
  await openMore(tree);
  await tree.getByRole("button", { name: "Project notes", exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Rename", exact: true }).click();
  const field = tree.locator("form").getByRole("textbox");
  await expect(field).toHaveValue("Project notes");
  await field.fill("Plans");
  await field.press("Enter");
  await expect(tree.getByRole("button", { name: "Plans", exact: true })).toBeVisible();

  const [first] = (await names(tree)) as string[];
  await tree.getByRole("button", { name: `Expand ${first}`, exact: true }).click();
  await page.reload();
  await expect((await showDocsTree(page)).getByRole("button", { name: `Collapse ${first}`, exact: true })).toBeVisible();
});

test("a narrow window opens the same list over the page", async ({ page }) => {
  const { tree } = await open(page, { width: 390, height: 800 });
  await expect(tree.getByRole("heading", { name: "Pages", exact: true }).or(page.locator(".wiki-sidebar-directory").getByRole("heading", { name: "Pages", exact: true })).first()).toBeVisible();
  const [first] = (await names(tree)) as string[];
  await tree.getByRole("button", { name: `Expand ${first}`, exact: true }).click();
  await tree.getByRole("button", { name: `Open ${first} page 1`, exact: true }).click();
  await expect(page.locator(".page-detail")).toBeVisible();
  await expect(tree).toBeHidden();
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(1);
});

test("Escape in a narrow window leaves a name as it was, and closes a menu before the sidebar", async ({ page }) => {
  const { tree } = await open(page, { width: 390, height: 800 });
  await openMore(tree);
  await row(tree, "Recipes").hover();
  await tree.getByRole("button", { name: "More actions for Recipes", exact: true }).click();
  await expect(page.getByRole("menu")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect(tree).toBeVisible();
  await row(tree, "Recipes").hover();
  await tree.getByRole("button", { name: "More actions for Recipes", exact: true }).click();
  await page.getByRole("menuitem", { name: "Rename", exact: true }).click();
  await tree.locator("form").getByRole("textbox").fill("Not this");
  await page.keyboard.press("Escape");
  await expect(tree.getByRole("button", { name: "Recipes", exact: true })).toBeFocused();
  await expect(tree.getByRole("button", { name: "Not this", exact: true })).toHaveCount(0);
  // The Move dialog closes, and the filter clears, before the sidebar does.
  const filter = tree.getByRole("searchbox");
  await filter.fill("loose");
  await expect(filter).toBeInViewport();
  await tree.getByRole("button", { name: "Open Loose thought", exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Move to folder", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Move to folder", exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(tree.getByRole("button", { name: "Open Loose thought", exact: true })).toBeFocused();
  await filter.press("Escape");
  await expect(filter).toHaveValue("");
  await expect(tree).toBeVisible();
});
