// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page } from "@playwright/test";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";
import { createSpacesNavigationFixture } from "./fixtures/spacesNavigation";
import { docsTree, findWikiNote, openMore, openSection, openWikiNote } from "./helpers/wikiWorkspace";

const BANNER = "This page is archived. Restore it to edit.";

/** A page archived earlier whose title an active page has taken since. */
function fixtureWithArchivedTwin() {
  const fixture = createSpacesNavigationFixture();
  const recap = fixture.pages.find(note => note.id === "page-keyboard")!;
  return {
    ...fixture,
    pages: [...fixture.pages, {
      ...recap, id: "page-recap-2025", version: 3, status: "archived",
      content: "# Weekly fixture recap\n\nLast year's recap, put away.",
      last_modified: "2025-12-01T12:00:00Z",
    }],
  };
}

async function openForWriting(page: Page, title: string): Promise<void> {
  await openWikiNote(page, title);
  await expect(page.getByRole("textbox", { name: "Page editor", exact: true })).toBeVisible();
}

/** Whether a page is listed under Docs, Rules or Skills; leaves its list on screen. */
async function listed(page: Page, title: string): Promise<boolean> {
  return (await findWikiNote(page, title)) !== null;
}

async function confirm(page: Page, action: string): Promise<void> {
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: action, exact: true }).click();
  await expect(dialog).toHaveCount(0);
}

async function stored(page: Page, id: string) {
  return page.evaluate(async pageId => window.__TAURI_INTERNALS__!.invoke("get_page", { id: pageId }), id) as Promise<{ status: string; title: string; version: number; content: string }>;
}

test("archive keeps the tab read only; Archived pages restores, through a title conflict", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  await installTauriMock(page, { locale: "en", rawActions: [], fixture: fixtureWithArchivedTwin() });
  await page.goto("/");

  // Archive from the page's own menu: the tab stays, read only, with Restore.
  await openForWriting(page, "CJK layout");
  await openForWriting(page, "History semantics");
  await page.getByRole("button", { name: "Page actions" }).click();
  await page.getByRole("menuitem", { name: "Archive page" }).click();
  await expect(page.getByRole("alertdialog")).toContainText("Archive this page? You can restore it from Archived pages.");
  await confirm(page, "Archive page");
  await expect(page.getByText(BANNER)).toBeVisible();
  await expect(page.getByRole("heading", { level: 1, name: "History semantics" })).toBeVisible();
  await expect(page.locator('[data-note-tab-group="primary"] [role="tab"]', { hasText: "History semantics" })).toHaveCount(1);
  expect(await stored(page, "page-history")).toMatchObject({ status: "archived", version: 2 });
  await page.getByRole("button", { name: "Page actions" }).click();
  await expect(page.getByRole("button", { name: "Edit page" })).toHaveCount(0);
  await expect(page.getByRole("menuitem", { name: "Archive page" })).toHaveCount(0);
  await page.keyboard.press("Escape");

  // Recent never offers the page just archived.
  await openSection(page, "rules");
  await expect(page.locator(".notes-recent-pages").getByRole("button", { name: "History semantics", exact: true })).toHaveCount(0);

  // The page left the Docs list, which has no browse menu (UX-FIND-4).
  const directory = page.locator(".wiki-sidebar-directory");
  expect(await listed(page, "History semantics")).toBe(false);
  await expect(docsTree(page).getByRole("combobox")).toHaveCount(0);

  // Search finds archived pages, in their own group.
  await page.locator(".notes-workspace-sidebar").getByRole("button", { name: "Search", exact: true }).click();
  const search = page.getByRole("dialog", { name: "Search", exact: true });
  await search.getByRole("textbox").fill("weekly recap");
  const found = search.getByRole("region", { name: "Archived pages" });
  await expect(found.getByRole("button")).toHaveText([/^Weekly fixture recap/]);
  await found.getByRole("button").click();
  await expect(search).toHaveCount(0);
  await expect(page.getByText(BANNER)).toBeVisible();

  // Restoring under a title another active page took is refused by its typed code.
  await page.getByRole("button", { name: "Restore page" }).click();
  const dialog = page.getByRole("dialog", { name: "Restore page" });
  await dialog.getByRole("button", { name: "Restore page" }).click();
  await expect(dialog.getByRole("alert")).toHaveText("Another page already has this title. Choose a different title.");
  expect(await stored(page, "page-recap-2025")).toMatchObject({ status: "archived", version: 3 });
  await dialog.getByRole("textbox", { name: "Page title" }).fill("Weekly fixture recap 2025");
  await dialog.getByRole("button", { name: "Restore page" }).click();
  await expect(dialog).toHaveCount(0);
  expect(await stored(page, "page-recap-2025")).toMatchObject({
    status: "active", title: "Weekly fixture recap 2025", version: 4,
    content: "# Weekly fixture recap\n\nLast year's recap, put away.",
  });

  // The home's Archived pages list holds what is left, and restores from it.
  await page.locator(".note-tab-home").click();
  await page.locator(".wiki-archive-entry").click();
  const archived = directory.getByRole("region", { name: "Archived pages" });
  await expect(archived.locator(".wiki-archived-open")).toHaveText([/^History semantics/]);
  await archived.getByRole("button", { name: /^Restore History semantics/ }).click();
  await page.getByRole("dialog", { name: "Restore page" }).getByRole("button", { name: "Restore page" }).click();
  expect(await stored(page, "page-history")).toMatchObject({ status: "active", title: "History semantics", version: 3 });
  await expect(archived).toContainText("No archived pages.");
  // Back to folders: the restored page is listed under Docs again.
  await directory.getByRole("button", { name: "Back to folders" }).click();
  expect(await listed(page, "History semantics")).toBe(true);

  expect(errors.pageErrors).toEqual([]);
  expect(errors.consoleErrors).toEqual([]);
});

test("Archive from the Docs list, without deleting anything", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  await installTauriMock(page, { locale: "en", rawActions: [] });
  await page.goto("/");
  await openForWriting(page, "Fixture architecture");

  // Docs list: right-click a page that is not on screen.
  expect(await listed(page, "Weekly fixture recap")).toBe(true);
  const recap = docsTree(page).locator(".notes-page-title").getByText("Weekly fixture recap", { exact: true });
  // Scrolling closes a menu, so the row comes into view first.
  await recap.hover();
  await recap.click({ button: "right" });
  const treeMenu = page.getByRole("menu");
  await expect(treeMenu.getByRole("menuitem")).toHaveText(["Open in new tab", "Rename", "Star", "Archive page", "Delete page"]);
  await treeMenu.getByRole("menuitem", { name: "Archive page" }).click();
  await confirm(page, "Archive page");
  await expect(docsTree(page).locator(".notes-page-title").getByText("Weekly fixture recap", { exact: true })).toHaveCount(0);
  expect(await stored(page, "page-keyboard")).toMatchObject({ status: "archived" });

  // The open page archives through its editor.
  expect(await listed(page, "Fixture architecture")).toBe(true);
  await docsTree(page).locator(".notes-page-title").getByText("Fixture architecture", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Archive page" }).click();
  await confirm(page, "Archive page");
  await expect(docsTree(page).locator(".notes-page-title").getByText("Fixture architecture", { exact: true })).toHaveCount(0);
  await page.locator('[data-note-tab-group="primary"] [role="tab"]', { hasText: "Fixture architecture" }).click();
  await expect(page.getByText(BANNER)).toBeVisible();
  expect(errors.pageErrors).toEqual([]);
  expect(errors.consoleErrors).toEqual([]);
});

test("with no Home, More leads to Archived pages (UX-HOME-8)", async ({ page }) => {
  const fixture = fixtureWithArchivedTwin();
  const more = Array.from({ length: 10 }, (_, i) => ({ ...fixture.pages[0], id: `page-more-${i}`, title: `Another page ${i}` }));
  await installTauriMock(page, { locale: "en", rawActions: [], fixture: { ...fixture, pages: [...fixture.pages, ...more] } });
  await page.goto("/");
  const tree = await openSection(page, "docs");
  await expect(page.locator(".note-tab-home")).toHaveCount(0);
  await expect(tree).toBeVisible();
  await openMore(tree);
  await tree.getByRole("button", { name: "Archived pages", exact: true }).click();
  await expect(page.locator(".wiki-sidebar-directory").getByRole("region", { name: "Archived pages" }).locator(".wiki-archived-open")).toHaveText([/^Weekly fixture recap/]);
});

test("a page an AI tool archived meanwhile leaves Recent", async ({ page }) => {
  await installTauriMock(page, { locale: "en", rawActions: [], fixture: fixtureWithArchivedTwin() });
  await page.goto("/");
  await openForWriting(page, "CJK layout");
  await openForWriting(page, "History semantics");
  await openSection(page, "rules");
  // Outside the app: nothing on this screen hears about it.
  await page.evaluate(() => window.__TAURI_INTERNALS__!.invoke("archive_page", { id: "page-history", expectedVersion: 1 }));
  // The page itself says it was archived, and once its tab is closed Recent leaves it out.
  await page.getByRole("tab", { name: "History semantics", exact: true }).click();
  await expect(page.getByText(BANNER)).toBeVisible();
  await page.getByRole("button", { name: "Close History semantics", exact: true }).click();
  await page.getByRole("button", { name: "Close CJK layout", exact: true }).click();
  const recent = page.locator(".notes-recent-pages");
  await expect(recent.getByRole("button", { name: "CJK layout", exact: true })).toBeVisible();
  await expect(recent.getByRole("button", { name: "History semantics", exact: true })).toHaveCount(0);
});
