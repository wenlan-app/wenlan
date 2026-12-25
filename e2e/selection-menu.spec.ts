// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page } from "@playwright/test";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";
import { openWikiNote } from "./helpers/wikiWorkspace";
import { createSpacesNavigationFixture } from "./fixtures/spacesNavigation";

function note(id: string, title: string, content: string) {
  return { id, title, content, summary: null, entity_id: null, domain: "Wenlan", space: "Wenlan", source_memory_ids: [], version: 7, status: "active" as const, creation_kind: "authored" as const, review_status: "confirmed" as const, created_at: "2026-10-07T12:00:00Z", last_compiled: "2026-10-07T12:00:00Z", last_modified: "2026-10-07T12:00:00Z" };
}
const source = (page: Page) => page.locator(".page-document-editor .cm-content").first()
  .evaluate((element) => (element as unknown as { cmTile: { root: { view: { state: { doc: object } } } } }).cmTile.root.view.state.doc.toString());
const layout = (page: Page) => page.evaluate(() => [...document.querySelectorAll(".page-document-editor .cm-line, .page-document-editor td")]
  .filter((line) => !line.closest(".cm-md-cell-editor")).map((line) => { const box = line.getBoundingClientRect(); return [box.x, box.y, box.width, box.height].map(Math.round).join(); }));

/** Double-clicks a word where it is drawn. */
async function pick(page: Page, word: string) {
  const at = await page.locator(".page-document-editor .cm-content").first().evaluate((content, text) => {
    const walker = document.createTreeWalker(content, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const from = node.textContent!.indexOf(text);
      if (from < 0) continue;
      const range = document.createRange();
      range.setStart(node, from);
      range.setEnd(node, from + text.length);
      const box = range.getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    }
    throw new Error(`${text} is not on the page`);
  }, word);
  await page.mouse.dblclick(at.x, at.y);
}

test("the bar over selected text formats, turns and links it while the page stays still", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const errors = collectBrowserErrors(page);
  await installTauriMock(page, { locale: "en", rawActions: [], fixture: { ...createSpacesNavigationFixture(), pages: [
    note("menu", "Menu page", "# Menu page\n\nWe agreed the plan in October.\n\nBring the shelf list.\n\n| Fruit | Where |\n|---|---|\n| Apples | cold room |\n\nLast line.\n"),
    note("shelf", "Shelf list", "# Shelf list\n\nx"),
  ] }, localStorage: { "wenlan-theme": "light" } });
  await page.goto("/");
  await openWikiNote(page, "Menu page");
  const bar = page.getByRole("toolbar", { name: "Format text" });
  await page.locator(".page-document-editor .cm-line").nth(2).click();
  const before = await layout(page);

  await pick(page, "plan");
  await expect(bar).toBeVisible();
  const place = await bar.boundingBox();
  await bar.getByRole("button", { name: "Bold" }).click();
  await expect(bar.getByRole("button", { name: "Bold" })).toHaveAttribute("aria-pressed", "true");
  expect(await source(page)).toContain("We agreed the **plan** in October.");
  expect(await bar.boundingBox()).toEqual(place);
  // A fix is of text as it was selected, so it waits for a new selection.
  await expect(bar.getByRole("button", { name: "Fix now" })).toBeDisabled();
  expect((await layout(page)).map((line) => line.split(",")[1])).toEqual(before.map((line) => line.split(",")[1]));

  await bar.getByRole("button", { name: "Turn into: Text" }).click();
  await page.getByRole("menuitemradio", { name: "Heading 2" }).click();
  expect(await source(page)).toContain("## We agreed the **plan** in October.");
  await page.keyboard.press("Escape");
  await expect(bar).toHaveCount(0);

  await pick(page, "shelf");
  await expect(bar).toBeVisible();
  await bar.getByRole("button", { name: "Link" }).click();
  await expect(page.getByRole("option", { name: "Shelf list" })).toBeVisible();
  await page.keyboard.press("Enter");
  expect(await source(page)).toContain("Bring the [[Shelf list|shelf]] list.");
  await expect(bar).toHaveCount(0);

  // A table cell has the same bar, without the kinds of line.
  await pick(page, "cold");
  await expect(bar).toBeVisible();
  await expect(bar.getByRole("button", { name: /Turn into/ })).toHaveCount(0);
  await bar.getByRole("button", { name: "Link" }).click();
  await page.keyboard.type("example.com/a");
  await page.keyboard.press("Enter");
  expect(await source(page)).toContain("| Apples | [cold](https://example.com/a) room |");

  // The arrows walk the bar once the keyboard is in it.
  await pick(page, "Last");
  await expect(bar).toBeVisible();
  await page.keyboard.press("Alt+F10");
  await expect(bar.getByRole("button", { name: "Fix now" })).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  expect(await source(page)).toContain("*Last* line.");
  await page.keyboard.type("First");
  expect(await source(page)).toContain("*First* line.");
  await expect(bar).toHaveCount(0);
  expect(errors).toEqual({ pageErrors: [], consoleErrors: [] });
});
