// SPDX-License-Identifier: AGPL-3.0-only
import { expect, type Page } from "@playwright/test";
import { openMore, openWikiNote, showDocsTree } from "./wikiWorkspace";
import { resources } from "../../ui/i18n/resources";

const LANGUAGES = Object.values(resources).map(({ translation: t }) => t);

/** Matches one of the labels a control has across the app's languages. */
function anyOf(labels: readonly string[]): RegExp {
  return new RegExp(`^(${[...new Set(labels)].map(escapeRegExp).join("|")})$`, "u");
}

/** Open Activity from its row, in any language and at any width. */
export async function openActivity(page: Page): Promise<void> {
  const row = page.locator(".notes-rail-nav").getByRole("button", { name: anyOf(LANGUAGES.map(t => t.sidebar.activity)) });
  const toggle = page.locator('[data-sidebar-toggle="true"]');
  await expect.poll(async () => await row.isVisible() || await toggle.isVisible()).toBe(true);
  if (!await row.isVisible()) await toggle.click();
  await row.click();
}

/** On Activity, what Wenlan does on its own is folded on the person's side. */
export async function openBackground(page: Page): Promise<void> {
  const fold = page.locator(".mem-activity-background-details");
  if ((await fold.getAttribute("open")) === null) await fold.locator("> summary").click();
}

/** Open a destination the way a person does, whatever the width. "Docs" is the
 *  sidebar's list of pages, which has no row of its own; the graph opens from
 *  beside its heading, the list of topics from the graph, and all Spaces from
 *  the end of the list. */
export async function openPrimaryDestination(page: Page, name: string): Promise<void> {
  const topics = LANGUAGES.find(({ sidebar }) => sidebar.entities === name);
  if (topics) {
    await openPrimaryDestination(page, topics.sidebar.graph);
    await page.getByRole("button", { name: topics.atlas.allTopics, exact: true }).click();
    return;
  }
  const graph = LANGUAGES.find(({ sidebar }) => sidebar.graph === name);
  if (graph) {
    await showDocsTree(page);
    await page.locator(".wiki-workspace-graph").click();
    return;
  }
  await expect(page.getByRole("main").first()).toBeVisible();
  const navigation = page.getByRole("navigation", { name: anyOf(LANGUAGES.map(t => t.sidebar.navigation)) });
  const showSidebar = page.getByRole("button", {
    name: /^(Show sidebar|顯示側邊欄|显示侧边栏)$/,
  });
  await expect.poll(async () => await navigation.isVisible() || await showSidebar.isVisible()).toBe(true);
  if (!await navigation.isVisible()) {
    await showSidebar.click();
    await expect(navigation).toBeVisible();
  }
  const place = LANGUAGES.find(({ sidebar }) => sidebar.pages === name || sidebar.spaces === name);
  if (!place) return navigation.getByRole("button", { name, exact: true }).click();
  const tree = await showDocsTree(page);
  if (place.sidebar.pages === name) return;
  await openMore(tree);
  await tree.getByRole("button", { name: place.sidebar.allSpaces, exact: true }).click();
}

/**
 * Memories have no page in the navigation (UX-FIND-4): a person opens one
 * from the sources of a page that cites it.
 */
export async function openMemoryFromPage(
  page: Page,
  pageTitle: string,
  memoryTitle: string | RegExp,
  labels: { readonly wiki: string; readonly info: string } = { wiki: "Docs", info: "Info" },
) {
  await openPrimaryDestination(page, labels.wiki);
  await openWikiNote(page, pageTitle);
  if (!await page.locator(".page-info-drawer:visible").count()) {
    await page.getByRole("button", { name: labels.info, exact: true }).click();
  }
  await page.locator(".note-info-source-list").getByRole("button", { name: memoryTitle }).click();
}

type SourceLibraryLabels = {
  readonly settings: string;
  readonly sources: string;
  readonly openList: string;
};

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** The words a person follows to the list of added files, in the app's language. */
export function sourceLibraryLabels(locale: keyof typeof resources = "en"): SourceLibraryLabels {
  const t = resources[locale].translation;
  return {
    settings: t.identityCard.settings,
    sources: t.settings.groups.sources.label,
    openList: t.settings.sources.openLibrary,
  };
}

/**
 * Sources have no place in the navigation: a source is what a sentence cites.
 * The list of added files and links opens from Settings → Sources.
 */
export async function openSourceLibrary(page: Page, labels: SourceLibraryLabels = sourceLibraryLabels()) {
  await expect(page.getByRole("main")).toBeVisible();
  const showSidebar = page.getByRole("button", {
    name: /^(Show sidebar|顯示側邊欄|显示侧边栏)$/,
  });
  const settings = page.locator(".memory-sidebar").getByRole("button", { name: labels.settings, exact: true });
  await expect.poll(async () => await settings.isVisible() || await showSidebar.isVisible()).toBe(true);
  if (!await settings.isVisible()) await showSidebar.click();
  // A first-visit hint floats at the foot of the window; close it as a person would.
  const closeHint = page.locator(".tab-intro-close");
  if (await closeHint.isVisible()) await closeHint.click();
  await settings.click();
  // On a narrow window the Settings groups sit behind the sidebar button.
  const settingsGroup = page.locator(".settings-sidebar").getByRole("button", { name: labels.sources, exact: true });
  await expect.poll(async () => await settingsGroup.isVisible() || await showSidebar.isVisible()).toBe(true);
  if (!await settingsGroup.isVisible()) await showSidebar.click();
  await settingsGroup.click();
  await page.getByRole("button", { name: labels.openList, exact: true }).click();
}
