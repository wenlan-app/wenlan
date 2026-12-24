// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Locator, type Page } from "@playwright/test";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";
import { openWikiNote } from "./helpers/wikiWorkspace";
import { createSpacesNavigationFixture } from "./fixtures/spacesNavigation";

const TITLE = "Tables page";
const BEFORE = `# ${TITLE}\n\nWords above the table.\n\n`;
const TABLE = ["| Fruit | Count | Where it is kept |", "|---|:---:|---|", "| Apples | 3 | A **cold shelf** near [[Another page]] and `a \\| b` |", "| Pears |  | Kitchen |"].join("\n");
const AFTER = `\n\nWords below the table.\n\n${Array.from({ length: 40 }, (_, i) => `Paragraph ${i + 1} fills the page.\n`).join("\n")}`;

function note(id: string, title: string, content: string) {
  return { id, title, content, summary: null, entity_id: null, domain: "Wenlan", source_memory_ids: [], version: 7, status: "active" as const, creation_kind: "authored" as const, review_status: "confirmed" as const, created_at: "2026-10-07T12:00:00Z", last_compiled: "2026-10-07T12:00:00Z", last_modified: "2026-10-07T12:00:00Z" };
}
async function start(page: Page, content = BEFORE + TABLE + AFTER) {
  await page.setViewportSize({ width: 1280, height: 900 });
  const errors = collectBrowserErrors(page);
  const runtime = await installTauriMock(page, { locale: "en", rawActions: [], fixture: { ...createSpacesNavigationFixture(), pages: [note("tables", TITLE, content), note("other", "Another page", "# Another page\n\nA second page.")] }, localStorage: { "wenlan-theme": "light" } });
  await page.addInitScript(() => {
    const api = window.__TAURI_INTERNALS__!;
    const invoke = api.invoke.bind(api);
    api.invoke = async (command, args, options) => command === "get_page_links"
      ? { outbound: [{ label: "Another page", target_page_id: "other" }], inbound: [] }
      : invoke(command, args, options);
  });
  await page.goto("/");
  await openWikiNote(page, TITLE);
  const editor = page.locator(".page-document-editor .cm-content").first();
  await expect(editor).toBeEditable();
  return { editor, runtime, errors, cell: (row: number, column: number) => editor.locator(".cm-md-table tr").nth(row).locator("th, td").nth(column) };
}
const source = (editor: Locator) => editor.evaluate((el) =>
  (el as HTMLElement & { cmTile: { root: { view: { state: { doc: { toString(): string } } } } } }).cmTile.root.view.state.doc.toString());
const open = (page: Page) => page.locator(".cm-md-cell-editor .cm-content");
/** Every cell's and the text below's place on screen. */
const places = (editor: Locator) => editor.evaluate((el) => [...el.querySelectorAll("th, td, .cm-line:not(.cm-md-cell-editor *)")].slice(0, 24)
  .map((node) => { const { left, top, width, height } = node.getBoundingClientRect(); return [left, top, width, height].map(Math.round); }));

test("a click types in the cell, and nothing on the page moves", async ({ page }) => {
  const { editor, runtime, errors, cell } = await start(page);
  const before = await places(editor);
  for (const [row, column] of [[0, 0], [2, 0], [1, 2], [2, 1], [1, 1]]) {
    await cell(row, column).click({ position: { x: 20, y: 16 } });
    await expect(open(page)).toBeFocused();
    await expect(open(page)).toHaveCount(1);
    expect(await places(editor), `cell ${row},${column}`).toEqual(before);
  }
  expect(await source(editor)).toBe(BEFORE + TABLE + AFTER);
  // The letter lands where the click did.
  const word = await cell(1, 0).boundingBox();
  await page.mouse.click(word!.x + 14, word!.y + word!.height / 2);
  await page.keyboard.type("Red ");
  // Only that cell's text changed on the page.
  await expect.poll(() => source(editor)).toBe((BEFORE + TABLE + AFTER).replace("| Apples ", "| Red Apples "));
  await page.keyboard.press("End");
  await page.keyboard.type(" | big");
  await expect.poll(() => source(editor)).toContain("| Red Apples \\| big | 3 |");
  await expect.poll(() => runtime.calls().filter((call) => call.command === "update_page").length).toBeGreaterThan(0);
  await page.keyboard.press("ControlOrMeta+z");
  await page.keyboard.press("ControlOrMeta+z");
  await expect.poll(() => source(editor)).toBe(BEFORE + TABLE + AFTER);
  await expect(open(page)).toBeFocused();
  await editor.getByText("Words below the table.").click();
  await expect(open(page)).toHaveCount(0);
  expect(await places(editor)).toEqual(before);
  expect(errors.pageErrors).toEqual([]); expect(errors.consoleErrors).toEqual([]);
});

test("Tab, Enter and the arrows walk the cells, and in and out of the table", async ({ page }) => {
  const { editor, cell } = await start(page);
  await editor.getByText("Words above the table.").click();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect(cell(0, 0).locator(".cm-content")).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(editor).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Tab");
  await expect(cell(0, 1).locator(".cm-content")).toBeFocused();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect(cell(2, 1).locator(".cm-content")).toBeFocused();
  await page.keyboard.type("5");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  await expect(cell(3, 0).locator(".cm-content")).toBeFocused();
  await page.keyboard.type("Figs");
  await page.keyboard.press("Shift+Enter");
  await page.keyboard.type("dried");
  await expect.poll(() => source(editor)).toContain("| Pears | 5 | Kitchen |\n| Figs<br>dried |  |  |\n\nWords below");
  await page.keyboard.press("Alt+ArrowUp");
  await expect.poll(() => source(editor)).toContain("| Figs<br>dried |  |  |\n| Pears | 5 | Kitchen |\n\nWords below");
  await expect(cell(2, 0).locator(".cm-content")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect(editor).toBeFocused();
  // Text on the line under a table stays below it, not in it.
  await page.keyboard.type("Below");
  await expect.poll(() => source(editor)).toContain("| Kitchen |\n\nBelow\nWords below");
  await expect(editor.locator(".cm-md-table tr")).toHaveCount(4);
  for (let i = 0; i < 6; i++) await page.keyboard.press("Backspace");
  await expect.poll(() => source(editor)).toContain("| Kitchen |\n\nWords below");
});

test("the grips add, move and delete rows and columns, and /table starts one", async ({ page }) => {
  const { editor, cell } = await start(page, `${BEFORE}${TABLE}`);
  await cell(1, 0).hover();
  await page.getByRole("button", { name: "Column options" }).click();
  await page.getByRole("menuitem", { name: "Add column on the right" }).click();
  await expect(cell(1, 1).locator(".cm-content")).toBeFocused();
  await page.keyboard.type("new");
  await expect.poll(() => source(editor)).toContain("| Fruit |  | Count | Where it is kept |\n|---| --- |:---:|---|\n| Apples | new | 3 |");
  await cell(1, 1).hover();
  await page.getByRole("button", { name: "Column options" }).click();
  await page.getByRole("menuitem", { name: "Delete column" }).click();
  await expect.poll(() => source(editor)).toBe(BEFORE + TABLE);
  await cell(1, 0).hover();
  await page.getByRole("button", { name: "Row options" }).click();
  await page.getByRole("menuitem", { name: "Delete row" }).click();
  await expect.poll(() => source(editor)).not.toContain("Apples");
  await expect(cell(1, 0).locator(".cm-content")).toBeFocused();
  await page.keyboard.press("ControlOrMeta+z");
  await expect.poll(() => source(editor)).toBe(BEFORE + TABLE);
  await page.getByRole("button", { name: "Add a row" }).click();
  await expect(cell(3, 0).locator(".cm-content")).toBeFocused();
  // Undo stays at the table, also when only its buttons were used.
  await page.reload();
  await openWikiNote(page, TITLE);
  await cell(2, 0).hover();
  await page.getByRole("button", { name: "Add a column" }).click();
  await expect(cell(2, 3).locator(".cm-content")).toBeFocused();
  await page.keyboard.press("ControlOrMeta+z");
  await expect(cell(2, 2).locator(".cm-content")).toBeFocused();
  // Under a table that ends the page, a click starts a line.
  const box = (await editor.locator(".cm-md-table-box").boundingBox())!;
  await page.mouse.click(box.x + 40, box.y + box.height + 30);
  await expect(editor).toBeFocused();
  await page.keyboard.press("Enter");
  await page.keyboard.type("/table");
  await page.keyboard.press("Enter");
  await expect(editor.locator(".cm-md-table")).toHaveCount(2);
  await page.keyboard.type("Day");
  await page.keyboard.press("Tab");
  await page.keyboard.type("Plan");
  await expect.poll(() => source(editor)).toMatch(/\n\| Day \| Plan \|\n\| --- \| --- \|\n\|  \|  \|$/);
});

test("Chinese typed with an input method lands in the cell once, and a cell's links work", async ({ page }) => {
  const { editor, cell } = await start(page);
  await cell(2, 1).click();
  const ime = await page.context().newCDPSession(page);
  for (const text of ["s", "sh", "shu", "shui", "shui'guo"]) await ime.send("Input.imeSetComposition", { text, selectionStart: text.length, selectionEnd: text.length });
  await expect(cell(2, 1)).toContainText("shui'guo");
  await ime.send("Input.insertText", { text: "水果" });
  await expect.poll(() => source(editor)).toContain("| Pears | 水果 | Kitchen |");
  await page.keyboard.type("5");
  await expect.poll(() => source(editor)).toContain("| Pears | 水果5 | Kitchen |");
  await expect(open(page)).toBeFocused();
  // A wide space at the end stays where it was typed.
  await ime.send("Input.insertText", { text: "\u3000" });
  await page.keyboard.type("6");
  await expect.poll(() => source(editor)).toContain("| Pears | 水果5\u30006 | Kitchen |");
  await page.keyboard.type(" [[Ano");
  await expect(page.locator(".cm-link-menu")).toHaveCount(1);
  await page.keyboard.press("Escape");
  await expect(open(page)).toBeFocused();
  await editor.locator(".cm-md-table a", { hasText: "Another page" }).click();
  await expect(page.getByRole("tab", { selected: true })).toContainText("Another page");
});

test("Chinese typed right under a table stays below it, and Escape then Tab leaves a cell", async ({ page }) => {
  const { editor, cell } = await start(page);
  await cell(2, 0).click();
  await page.keyboard.press("ArrowDown");
  await expect(editor).toBeFocused();
  const ime = await page.context().newCDPSession(page);
  for (const text of ["s", "sh", "shu"]) await ime.send("Input.imeSetComposition", { text, selectionStart: text.length, selectionEnd: text.length });
  await ime.send("Input.insertText", { text: "水" });
  // Even when the next key follows at once.
  await page.keyboard.press("Enter");
  await expect.poll(() => source(editor)).toContain("| Kitchen |\n\n水\n\nWords below");
  await cell(1, 0).click();
  await page.mouse.move(5, 5);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Row options" })).toBeFocused();
  await expect(open(page)).toHaveCount(1);
  await page.keyboard.press("Shift+Tab");
  await expect(open(page)).toBeFocused();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("menuitem", { name: "Add column on the left" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(cell(1, 0).locator(".cm-content")).toBeFocused();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Shift+Tab");
  await expect(open(page)).toHaveCount(0);
  await expect(editor).not.toBeFocused();
});
