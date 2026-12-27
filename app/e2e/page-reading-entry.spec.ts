// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Locator, type Page } from "@playwright/test";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";
import { openWikiNote } from "./helpers/wikiWorkspace";
import type { Page as Note } from "../../src/lib/tauri";

import type { AppLocale } from "../../src/i18n/locales";
import { createSpacesNavigationFixture } from "./fixtures/spacesNavigation";

const TITLE = "Reading page";
const SECOND = "Another page";
const INTRO = `# ${TITLE}\n\n> This quoted passage stays readable.\n\n## Context\n\nA **bold phrase** and [guide](https://example.com/guide).\n\n\`\`\`js\nconst kept = 1;\nconst wide = [${"0, ".repeat(90)}];\nconst final = 3;\n\`\`\`\n\n| Name | Count |\n| --- | --- |\n| Apples | 3 |\n\n`;
const SOURCE = INTRO + Array.from({ length: 80 }, (_, i) => `Paragraph ${i + 1}: Keep the reading position when returning to this page.\n`).join("\n");
function note(id: string, title: string, content: string): Note {
  return { id, title, content, summary: null, entity_id: null, domain: "Wenlan", source_memory_ids: [], version: 7, status: "active", creation_kind: "authored", review_status: "confirmed", created_at: "2026-10-07T12:00:00Z", last_compiled: "2026-10-07T12:00:00Z", last_modified: "2026-10-07T12:00:00Z" };
}
async function start(page: Page, locale: AppLocale = "en", theme = "light", width = 1440) {
  await page.setViewportSize({ width, height: 900 });
  const errors = collectBrowserErrors(page);
  const runtime = await installTauriMock(page, { locale, rawActions: [], fixture: { ...createSpacesNavigationFixture(), pages: [note("reading-entry", TITLE, SOURCE), note("reading-other", SECOND, `# ${SECOND}\n\nA second reading surface.`)] }, localStorage: { "wenlan-theme": theme } });
  await page.goto("/");
  await openWikiNote(page, TITLE);
  const editor = page.locator(".cm-content");
  await expect(editor).toContainText("This quoted passage stays readable.");
  await expect(editor).toBeEditable();
  return { editor, runtime, errors };
}
async function source(editor: Locator) {
  return editor.evaluate(el => (el as HTMLElement & { cmTile: { root: { view: { state: { doc: { toString(): string } } } } } }).cmTile.root.view.state.doc.toString());
}
async function expectReading(editor: Locator) {
  await expect(editor).not.toBeFocused();
  await expect(editor.locator(".cm-writing-heading-1")).toHaveText(TITLE);
  await expect(editor.locator(".cm-writing-blockquote")).toHaveText("This quoted passage stays readable.");
  await expect(editor.locator(".cm-writing-link")).toHaveText("guide");
  await expect(editor.locator(".cm-writing-strong")).toHaveText("bold phrase");
}
// Use actual glyph coordinates, not editor.focus()/programmatic selection:
// a first click must land at the visually clicked character.
async function glyph(editor: Locator, word: string) {
  return editor.evaluate((el, word) => {
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    let text: Node | null;
    while ((text = walker.nextNode())) {
      const i = text.textContent!.indexOf(word);
      if (i < 0) continue;
      const range = document.createRange(); range.setStart(text, i); range.setEnd(text, i + 1);
      const { left, top, height } = range.getBoundingClientRect();
      return { left, top, height };
    }
    throw new Error(`Expected visible ${word}`);
  }, word);
}
async function clickWord(page: Page, editor: Locator, word: string) {
  const { left, top, height } = await glyph(editor, word);
  await page.mouse.click(left + 1, top + height / 2);
}
const clickQuotedWord = (page: Page, editor: Locator) => clickWord(page, editor, "stays readable");

test("existing page opens and hovers without focus, syntax reveal, or writes", async ({ page }) => {
  const { editor, runtime, errors } = await start(page);
  await expectReading(editor);
  await editor.locator(".cm-writing-blockquote").hover();
  await editor.locator(".cm-writing-link").hover();
  await expectReading(editor);
  await page.waitForTimeout(800); // A read/hover must remain quiet beyond the 650ms autosave debounce.
  expect(await source(editor)).toBe(SOURCE);
  expect(runtime.calls().filter(c => c.command === "update_page")).toHaveLength(0);
  expect(errors.pageErrors).toEqual([]); expect(errors.consoleErrors).toEqual([]);
});

test("clicking and composing move nothing, and typing lands at the clicked glyph", async ({ page }, info) => {
  const { editor, runtime, errors } = await start(page);
  await expectReading(editor);
  const words = ["Context", "bold phrase", "guide", "kept", "final", "stays readable", "Paragraph 1:"];
  const places = async () => Promise.all(words.map(word => glyph(editor, word)));
  const before = await places();
  const expectNothingMoved = async () => (await places()).forEach((place, i) => {
    expect(Math.abs(place.left - before[i].left), `${words[i]} sideways`).toBeLessThan(1);
    expect(Math.abs(place.top - before[i].top), `${words[i]} up or down`).toBeLessThan(1);
  });
  for (const word of ["Context", "bold phrase", "guide", "kept", "final", "wide", "stays readable"]) {
    await clickWord(page, editor, word);
    await expect(editor).toBeFocused();
    await expectNothingMoved();
  }
  // The editor knows where its rows are drawn: a margin it does not count, as
  // the table's was, sends clicks below to the wrong row.
  expect(await editor.evaluate(el => {
    const { view } = (el as HTMLElement & { cmTile: { root: { view: import("@codemirror/view").EditorView } } }).cmTile.root;
    const pos = view.state.doc.toString().indexOf("Paragraph 5:");
    const line = view.domAtPos(pos).node.parentElement!.closest(".cm-line")!;
    return Math.abs(line.getBoundingClientRect().top - view.documentTop - view.lineBlockAt(pos).top);
  })).toBeLessThan(1);
  // End reaches the end of a code line wider than its box, and Home comes back.
  const box = editor.locator(".cm-md-code");
  await clickWord(page, editor, "wide");
  await page.keyboard.press("End");
  await expect.poll(() => box.evaluate(el => el.scrollLeft + el.clientWidth - el.scrollWidth)).toBeGreaterThan(-20);
  await page.keyboard.press("Home");
  await expect.poll(() => box.evaluate(el => el.scrollLeft)).toBe(0);
  // Nor does a code block whose top is scrolled out of view.
  await page.mouse.wheel(0, (await glyph(editor, "kept")).top - 30);
  await expect.poll(async () => (await glyph(editor, "kept")).top).toBeLessThan(60);
  const scrolled = (await glyph(editor, "Paragraph 1:")).top;
  for (const word of ["final", "Paragraph 1:", "final"]) {
    await clickWord(page, editor, word);
    expect(Math.abs((await glyph(editor, "Paragraph 1:")).top - scrolled)).toBeLessThan(1);
  }
  await page.mouse.wheel(0, -5000);
  await expect.poll(async () => Math.abs((await places())[0].top - before[0].top)).toBeLessThan(1);
  await clickWord(page, editor, "stays readable");
  // Half-typed Chinese adds its letters and leaves the rest of the page formatted.
  const ime = await page.context().newCDPSession(page);
  await ime.send("Input.imeSetComposition", { text: "wen", selectionStart: 3, selectionEnd: 3 });
  await expect(editor.locator(".cm-writing-blockquote")).toHaveText("This quoted passage wenstays readable.");
  await expect(editor.locator(".cm-writing-heading-1")).toHaveText(TITLE);
  await expect(editor.locator(".cm-writing-strong")).toHaveText("bold phrase");
  await ime.send("Input.imeSetComposition", { text: "", selectionStart: 0, selectionEnd: 0 });
  await expectNothingMoved();
  await page.keyboard.insertText("HERE ");
  const expected = SOURCE.replace("passage stays", "passage HERE stays");
  await expect.poll(() => source(editor)).toBe(expected);
  await expect.poll(() => runtime.calls().filter(c => c.command === "update_page").length).toBe(1);
  await page.locator(".note-tabs-list [role=tab][aria-selected=true]").click();
  await expect(editor).not.toBeFocused();
  await expect(editor.locator(".cm-writing-blockquote")).toHaveText("This quoted passage HERE stays readable.");
  await page.screenshot({ path: info.outputPath("click-and-blur.png") });
  expect(errors.pageErrors).toEqual([]); expect(errors.consoleErrors).toEqual([]);
});

test("typing over a picked code line keeps the code block, and one undo takes it all back", async ({ page }) => {
  const { editor } = await start(page);
  const { left, top, height } = await glyph(editor, "final");
  await page.mouse.click(left + 1, top + height / 2, { clickCount: 3 });
  await page.keyboard.type("typed");
  await expect.poll(() => source(editor)).toBe(SOURCE.replace("const final = 3;", "typed"));
  await clickWord(page, editor, "wide");
  await page.keyboard.press("End");
  await page.keyboard.type("abcdefgh", { delay: 30 });
  await page.keyboard.press("Control+z");
  await expect.poll(() => source(editor)).toBe(SOURCE.replace("const final = 3;", "typed"));
});

test("tab return preserves reading scroll independently of the remembered caret", async ({ page }, info) => {
  const { editor, runtime, errors } = await start(page);
  await clickQuotedWord(page, editor); // Retain a caret near the top, far from the reading position.
  await page.locator(".note-tabs-list [role=tab][aria-selected=true]").click();
  await expect(editor).not.toBeFocused();
  const reading = page.locator(".wiki-workspace-content");
  await reading.evaluate(el => { el.scrollTop = 1400; });
  await expect.poll(() => reading.evaluate(el => el.scrollTop)).toBe(1400);
  await page.waitForTimeout(80); // Deliver the native scroll event before changing the pane.
  const oldPosition = await reading.evaluate(el => el.scrollTop);
  await openWikiNote(page, SECOND);
  await expect(page.locator(".cm-content")).toContainText("A second reading surface.");
  const tab = page.locator(".note-tabs-list").getByRole("tab", { name: TITLE, exact: true });
  await tab.click();
  await expect(page.locator(".cm-content")).not.toBeFocused();
  await expect.poll(() => reading.evaluate(el => el.scrollTop)).toBeCloseTo(oldPosition, 0);
  await page.waitForTimeout(250); // Catch delayed CodeMirror focus/measurement scrolling.
  expect(await reading.evaluate(el => el.scrollTop)).toBeCloseTo(oldPosition, 0);
  await page.screenshot({ path: info.outputPath("tab-return.png") });
  expect(runtime.calls().filter(c => c.command === "update_page")).toHaveLength(0);
  expect(errors.pageErrors).toEqual([]); expect(errors.consoleErrors).toEqual([]);
});

test("a new empty page still focuses its title for immediate input", async ({ page }) => {
  await start(page);
  await page.locator(".note-tab-create").click();
  const title = page.getByRole("textbox", { name: "Title", exact: true });
  await expect(title).toBeFocused();
  await page.keyboard.insertText("Start writing");
  await expect(title).toHaveValue("Start writing");
});
