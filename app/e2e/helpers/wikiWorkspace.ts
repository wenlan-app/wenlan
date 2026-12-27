// SPDX-License-Identifier: AGPL-3.0-only
import { expect, type Locator, type Page } from "@playwright/test";
import { resources } from "../../../src/i18n/resources";

const SECTION_LABELS = {
  docs: Object.values(resources).map(({ translation: t }) => t.sidebar.notes),
  skills: Object.values(resources).map(({ translation: t }) => t.sidebar.skills),
  rules: Object.values(resources).map(({ translation: t }) => t.sidebar.rules),
} as const;

const LOADING_LABEL = labelPattern(Object.values(resources).map(({ translation: t }) => t.pages.overview.loading));

export type SidebarSection = keyof typeof SECTION_LABELS;

function labelPattern(labels: readonly string[]): RegExp {
  return new RegExp(`^(${[...new Set(labels)].join("|")})$`, "u");
}

/** The list page of a section, once its pages and folders have loaded. */
export function sectionList(page: Page, section?: SidebarSection): Locator {
  return page.locator(`.section-list[aria-busy="false"]${section ? `[data-section="${section}"]` : ""}`);
}

/** The folder tree beside the pages: the one list of Docs folders and pages (UX-FIND-4). */
export function docsTree(page: Page): Locator {
  return page.locator(".notes-inventory-panel--file-tree");
}

/**
 * Click a section's row in the sidebar, in any app language. Skills and Rules
 * open a list page in the main area. Docs opens the page read last, or a start
 * when there is none, beside the folder tree; this returns the tree, opened
 * from its button in a narrow window.
 */
export async function openSection(page: Page, section: SidebarSection = "docs") {
  await expect(page.locator(".wiki-workspace, .notes-rail-nav").first()).toBeAttached();
  const row = page.locator(".notes-rail-nav").getByRole("button", { name: labelPattern(SECTION_LABELS[section]) });
  // A narrow window, or a hidden sidebar, keeps the rail closed until asked.
  const toggle = page.locator("[data-sidebar-toggle]");
  await expect.poll(async () => await row.isVisible() || await toggle.first().isVisible()).toBe(true);
  if (!(await row.isVisible())) await toggle.first().click();
  await row.click();
  if (section === "docs") return showDocsTree(page);
  const list = sectionList(page, section);
  await expect(list).toBeVisible();
  if (section === "skills") {
    const tab = list.locator('[role="tab"][data-directory="skills"]');
    if (await tab.count()) await tab.click();
  }
  return list;
}

async function showDocsTree(page: Page): Promise<Locator> {
  const tree = docsTree(page);
  await expect(tree).toBeAttached();
  const button = page.locator(".wiki-workspace-folders-toggle");
  if (!(await tree.isVisible()) && await button.getAttribute("aria-expanded") === "false") await button.click();
  await expect(tree).toBeVisible();
  await expect(tree.getByText(LOADING_LABEL)).toHaveCount(0);
  return tree;
}

/** A journey that browses pages from Home goes to Docs first. */
export async function leaveHomeForWiki(page: Page) {
  await openSection(page, "docs");
}

/** Show the Docs folder tree. */
export async function showWikiFolders(page: Page) {
  return openSection(page, "docs");
}

async function expandFolder(folder: Locator) {
  const disclosure = folder.locator("> .notes-inventory-collection-row > .notes-inventory-disclosure");
  if (await disclosure.count() && await disclosure.getAttribute("aria-expanded") === "false") await disclosure.click();
}

/** Open the folder at `path` ("Work/Projects") in the Docs tree, one folder at a time. Returns its row and what is in it. */
export async function openDocsFolder(page: Page, path: string) {
  const tree = await openSection(page, "docs");
  let current = "";
  let folder = tree;
  for (const name of path.split("/")) {
    current = current ? `${current}/${name}` : name;
    folder = tree.locator(`li[data-folder-path="${current}"]:not([data-page-id])`);
    await expect(folder).toBeVisible();
    await expandFolder(folder);
  }
  return folder;
}

async function findTreePage(page: Page, title: string): Promise<Locator | null> {
  const tree = docsTree(page);
  const closed = tree.locator('.notes-inventory-disclosure[aria-expanded="false"]');
  while (await closed.count()) await closed.first().click();
  const note = tree.locator(".notes-page-title").getByText(title, { exact: true });
  return await note.count() ? note.first() : null;
}

async function findListedNote(page: Page, title: string): Promise<Locator | null> {
  const list = sectionList(page);
  await expect(list).toBeVisible();
  const note = list.locator(".section-list-page-title").getByText(title, { exact: true });
  return await note.count() ? note.first() : null;
}

/**
 * Find a page's row, looking through the Docs tree as a person would, then
 * Rules and Skills. The list that holds it stays on screen; null when no
 * list has it.
 */
export async function findWikiNote(page: Page, title: string): Promise<Locator | null> {
  for (const section of ["docs", "rules", "skills"] as const) {
    await openSection(page, section);
    const found = section === "docs" ? await findTreePage(page, title) : await findListedNote(page, title);
    if (found) return found;
  }
  return null;
}

/**
 * Open a page from its section's list. One click only previews: the next one replaces
 * that tab. Journeys that need several open tabs keep each page (double-click on its
 * tab), as this does by default; pass `{ preview: true }` to leave it as one click does.
 */
export async function openWikiNote(page: Page, title: string, options: { preview?: boolean } = {}) {
  const note = await findWikiNote(page, title);
  if (!note) throw new Error(`No page titled "${title}" is listed under Docs, Rules or Skills`);
  await note.click();
  if (options.preview) return;
  // The click selected this page's tab. Keep exactly that tab, and only when it is a preview: never another tab with the same title.
  const selected = page.locator(".note-tab").filter({ has: page.getByRole("tab", { name: title, exact: true, selected: true }) });
  await selected.first().waitFor({ state: "visible", timeout: 3000 }).catch(() => {
    throw new Error(`No selected tab titled "${title}" after opening it`);
  });
  const preview = selected.and(page.locator('[data-preview="true"]'));
  if (await preview.count() > 0) await preview.first().getByRole("tab").dblclick();
}

/** Open the page titled `title` from the Docs folder at `folder` (null: the top of Docs). */
export async function openDocsPage(page: Page, folder: string | null, title: string) {
  const list = folder === null ? await openSection(page, "docs") : await openDocsFolder(page, folder);
  await list.locator(".notes-page-title").getByText(title, { exact: true }).click();
}
