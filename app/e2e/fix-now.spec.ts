// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page } from "@playwright/test";
import type { Page as WenlanPage } from "../ui/lib/tauri";
import { createSpacesNavigationFixture } from "./fixtures/spacesNavigation";
import { openActivity, openPrimaryDestination } from "./helpers/primaryNavigation";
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

    // Selecting moves nothing: only the bar floats at the selection.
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

test("UX-WHO-18: a refused fix says why and changes nothing", async ({ page }) => {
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
  // Other words: what was written waits there too, until a fix succeeds.
  const laptop = page.locator(".cm-line", { hasText: "Bring a laptop" });
  await laptop.click({ position: { x: 2, y: 4 } });
  await page.keyboard.press("Home");
  await page.keyboard.press("Shift+End");
  await page.getByTestId("fix-now-open").click();
  await expect(page.getByTestId("fix-now-note")).toHaveValue("Tuesday");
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

/** What each fix request asked to rewrite. */
function fixRequests(mock: Awaited<ReturnType<typeof installTauriMock>>) {
  return mock.calls().filter((call) => call.command === "fix_page_range")
    .map((call) => (call.args as { request: { text: string } }).request.text);
}

async function changeFromElsewhere(page: Page, content: string, expectedVersion: number) {
  await page.evaluate(async ({ content, expectedVersion }) => {
    await (window as unknown as { __wenlanTauriInvoke: (c: string, a: unknown) => Promise<unknown> })
      .__wenlanTauriInvoke("update_page", { id: "fix-now-e2e", content, expectedVersion, callerId: "wenlan-app", operationId: `e2e-elsewhere-${expectedVersion}` });
  }, { content, expectedVersion });
}

test("a change from elsewhere drops the box, fixes nothing, and a new selection fixes the right words", async ({ page }) => {
  const mock = await openFixturePage(page, [fixture()]);
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  // Another tool adds a line above the selection; the editor has not seen it.
  await changeFromElsewhere(page, SOURCE.replace("We meet once", "A new first line.\n\nWe meet once"), 3);
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByText("The page changed, so nothing was fixed. Select the text again.")).toBeVisible();
  await expect(page.getByTestId("fix-now-box")).toHaveCount(0);
  // The old selection would cover other words now, so it is gone too.
  await expect(page.getByTestId("fix-now-open")).toHaveCount(0);
  // Pressing Enter again changes nothing either.
  await page.keyboard.press("Enter");
  expect(fixRequests(mock)).toEqual([]);
  // Selecting again keeps what was written and fixes exactly the selected line.
  await expect(page.locator(".cm-line", { hasText: "A new first line." })).toBeVisible();
  await openBox(page);
  await expect(page.getByTestId("fix-now-note")).toHaveValue("Tuesday");
  await page.keyboard.press("Enter");
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
  expect(fixRequests(mock)).toEqual([LINE]);
});

test("a lost connection drops the box and says to check the page", async ({ page }) => {
  const mock = await openFixturePage(page, [fixture()]);
  mock.failNext("fix_page_range", "HTTP POST /api/pages/fix-now-e2e/fix: error sending request");
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.keyboard.press("Enter");
  await expect(page.getByText("The connection dropped. Check the page before you try again.")).toBeVisible();
  await expect(page.getByTestId("fix-now-box")).toHaveCount(0);
  await page.keyboard.press("Enter");
  expect(fixRequests(mock)).toEqual([LINE]);
});

test("Undo after a change from elsewhere puts nothing back and leaves no box", async ({ page }) => {
  const mock = await openFixturePage(page, [fixture()]);
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("fix-now-undo")).toBeVisible();
  const saves = mock.calls().filter((call) => call.command === "update_page").length;
  await changeFromElsewhere(page, SOURCE.replace(LINE, REPLY).replace("Bring a laptop", "Bring a laptop and a pen"), 4);
  await page.getByTestId("fix-now-undo").click();
  await expect(page.getByText("The page changed after the fix, so Undo would lose newer text.", { exact: false })).toBeVisible();
  await expect(page.getByTestId("fix-now-before")).toHaveCount(0);
  await expect(page.getByTestId("fix-now-box")).toHaveCount(0);
  // Only the change from elsewhere was saved; Undo wrote nothing.
  expect(mock.calls().filter((call) => call.command === "update_page").length).toBe(saves + 1);
});

test("an Undo that Wenlan refuses gives its own reason, not a lost connection", async ({ page }) => {
  await openFixturePage(page, [fixture()]);
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("fix-now-undo")).toBeVisible();
  await page.evaluate(() => {
    const bridge = window as unknown as { __wenlanTauriInvoke: (c: string, a: unknown) => Promise<unknown> };
    const invoke = bridge.__wenlanTauriInvoke;
    bridge.__wenlanTauriInvoke = async (command, args) => command === "update_page"
      ? { outcome: "failure", kind: "validation", status: 422, message: "This page is locked." }
      : invoke(command, args);
  });
  await page.getByTestId("fix-now-undo").click();
  await expect(page.getByText("This page is locked.")).toBeVisible();
  await expect(page.getByTestId("fix-now-before")).toHaveCount(0);
});

test("leaving for Activity while Claude Code answers and coming back shows the fix with Undo", async ({ page }) => {
  await openFixturePage(page, [fixture()], {}, { fix_page_range: 1500 });
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByTestId("fix-now-box")).toContainText("You can type again when it answers.");
  await openActivity(page);
  await page.waitForTimeout(1800);
  await openPrimaryDestination(page, "Docs");
  await openWikiNote(page, TITLE);
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
  await expect(page.getByTestId("fix-now-undo")).toBeEnabled();
  // The person's first own change puts the strip away at once.
  await page.locator(".cm-line", { hasText: "Bring a laptop" }).click();
  await page.keyboard.type("typing works ");
  await expect(page.locator(".cm-content")).toContainText("typing works");
  await expect(page.getByTestId("fix-now-before")).toHaveCount(0);
});

test("typing and every undo wait while Claude Code answers", async ({ page }) => {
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
  await laptop.click();
  await page.keyboard.type("typed while waiting ");
  await page.keyboard.press("ControlOrMeta+z");
  // The browser's own undo (Edit menu, gestures) comes as beforeinput.
  await page.locator(".cm-content").evaluate((node) => {
    for (const inputType of ["historyUndo", "historyUndo"]) {
      node.dispatchEvent(new InputEvent("beforeinput", { inputType, bubbles: true, cancelable: true }));
    }
  });
  // Checked while it still answers: the fixed version redraws the page after.
  await expect(page.getByTestId("fix-now-box")).toContainText("You can type again when it answers.");
  await expect(page.locator(".cm-content")).toContainText("Extra words.");
  await expect(page.locator(".cm-content")).not.toContainText("typed while waiting");
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
  await expect(page.locator(".cm-content")).toContainText("Extra words.");
  await expect(page.locator(".cm-content")).not.toContainText("typed while waiting");
});

test("a table cell waits too while Claude Code answers", async ({ page }) => {
  const mock = await openFixturePage(page, [{ ...fixture(), content: `${SOURCE}\n| Fruit | Where |\n|---|---|\n| Apples | Kitchen |\n| Pears |\n` }], {}, { fix_page_range: 3000 });
  await page.locator(".cm-line", { hasText: "Bring a laptop" }).dblclick({ position: { x: 12, y: 8 } });
  await page.getByTestId("fix-now-open").click();
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByTestId("fix-now-box")).toContainText("You can type again when it answers.");
  const cell = page.locator(".cm-md-table td", { hasText: "Kitchen" });
  await cell.click();
  await page.keyboard.type("Upstairs ");
  await page.keyboard.press("Backspace");
  // Nor does a click write the cell this row is missing.
  await page.locator(".cm-md-table tr").last().locator("td").nth(1).click();
  await expect(page.getByTestId("fix-now-box")).toContainText("You can type again when it answers.");
  await expect(cell).toHaveText("Kitchen");
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
  // Then the cell takes typing, and the page keeps it.
  await cell.click();
  await page.keyboard.press("End");
  await page.keyboard.type(" shelf");
  await expect.poll(() => mock.calls().filter((call) => call.command === "update_page")
    .some((call) => (call.args as { content: string }).content.includes("| Apples | Kitchen shelf |"))).toBe(true);
  // Text in a cell can be fixed too: the box comes under its table.
  await cell.dblclick({ position: { x: 30, y: 16 } });
  await page.getByTestId("fix-now-open").click();
  await expect(page.getByTestId("fix-now-note")).toBeFocused();
  const [table, box] = [await page.locator(".cm-md-table").boundingBox(), await page.getByTestId("fix-now-box").boundingBox()];
  expect(box!.y).toBeGreaterThanOrEqual(table!.y + table!.height);
  await page.keyboard.type("Tuesday");
  await page.keyboard.press("Enter");
  await expect.poll(() => fixRequests(mock).at(-1)).toBe("Kitchen");
  await expect(page.getByTestId("fix-now-undo")).toBeFocused();
  const [strip, fixed] = [await page.getByTestId("fix-now-before").boundingBox(), await page.locator(".cm-md-table").boundingBox()];
  expect(strip!.y + strip!.height).toBeLessThanOrEqual(fixed!.y + 1);
});

test("UX-WHO-18: keyboard only: select, open the box, fix", async ({ page }) => {
  await openFixturePage(page, [fixture()], {}, { fix_page_range: 1200 });
  const lines = await page.locator(".cm-line").count();
  await selectLine(page);
  await expect(page.getByTestId("fix-now-open")).toHaveAttribute("aria-keyshortcuts", /\+Shift\+Enter$/);
  // Typed at once, with no wait for the box: every key goes to the note.
  await page.keyboard.press("ControlOrMeta+Shift+Enter");
  await page.keyboard.type("Tuesday, south building");
  await expect(page.getByTestId("fix-now-note")).toHaveValue("Tuesday, south building");
  await page.keyboard.press("Enter");
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
  // Undo takes the keys; Tab reaches the close, and back.
  await expect(page.getByTestId("fix-now-undo")).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByTestId("fix-now-close")).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  // Enter held down undoes once and writes no blank lines. (A key press in
  // the first half second after the strip appears counts for nothing.)
  await page.waitForTimeout(600);
  await page.keyboard.down("Enter");
  await page.keyboard.down("Enter");
  await page.keyboard.down("Enter");
  await page.keyboard.up("Enter");
  await expect(page.locator(".cm-line", { hasText: LINE })).toBeVisible();
  await expect(page.getByTestId("fix-now-before")).toHaveCount(0);
  await expect(page.locator(".cm-content")).toBeFocused();
  await expect(page.locator(".cm-line")).toHaveCount(lines);

  // Typing in Find while a fix runs: Undo does not take the keys when it lands.
  await selectLine(page);
  await page.keyboard.press("ControlOrMeta+Shift+Enter");
  await page.keyboard.type("Tuesday");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("fix-now-button")).toBeDisabled();
  await page.locator(".cm-line", { hasText: "Bring a laptop" }).click();
  await page.keyboard.press("ControlOrMeta+f");
  const find = page.locator(".cm-panel input[name=search]");
  await expect(find).toBeFocused();
  await page.keyboard.type("noon");
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
  await expect(page.getByTestId("fix-now-before")).toBeVisible();
  await expect(page.getByTestId("fix-now-undo")).not.toBeFocused();
  await page.keyboard.press("Space");
  await expect(page.getByTestId("fix-now-before")).toBeVisible();
  await expect(page.locator(".cm-fix-now-new")).toHaveText(REPLY);
});

test("UX-WHO-18: after a short fix, Fix now waits for a new selection, which sends exactly its words", async ({ page }) => {
  const mock = await openFixturePage(page, [fixture()], { fixNowReply: "Offsite: Tuesday." });
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByTestId("fix-now-before")).toBeVisible();
  // The old selection would reach past the shorter text: nothing is offered on it.
  await expect(page.getByTestId("fix-now-open")).toHaveCount(0);
  await page.keyboard.press("ControlOrMeta+Shift+Enter");
  await expect(page.getByTestId("fix-now-box")).toHaveCount(0);
  const laptop = page.locator(".cm-line", { hasText: "Bring a laptop" });
  await laptop.click({ position: { x: 2, y: 4 } });
  await page.keyboard.press("Home");
  await page.keyboard.press("Shift+End");
  await expect(page.getByTestId("fix-now-open")).toBeVisible();
  await page.getByTestId("fix-now-open").click();
  await expect(page.getByTestId("fix-now-note")).toBeFocused();
  await expect(page.getByTestId("fix-now-before")).toHaveCount(0);
  await expect(page.getByRole("alert")).toHaveCount(0);
  await page.getByTestId("fix-now-note").fill("Bring snacks too");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("fix-now-before")).toBeVisible();
  expect(fixRequests(mock)).toEqual([LINE, "Bring a laptop and the notes from last time."]);
});

test("a tool named late updates the open box, keeps the note and its keys, and is the one sent", async ({ page }) => {
  const mock = await openFixturePage(page, [fixture()], { fixTool: "codex" }, { get_fix_tool: 4_000 });
  await openBox(page);
  await expect(page.getByTestId("fix-now-box")).toContainText("To your AI tool");
  await page.keyboard.type("Bring snacks");
  await expect(page.getByTestId("fix-now-box")).toContainText("To Codex", { timeout: 8_000 });
  await expect(page.getByTestId("fix-now-note")).toHaveValue("Bring snacks");
  await expect(page.getByTestId("fix-now-note")).toBeFocused();
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/tool-late-codex.png` });
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("fix-now-before")).toBeVisible();
  const sent = mock.calls().find((call) => call.command === "fix_page_range");
  expect(sent?.args).toMatchObject({ tool: "codex" });
});

for (const [tool, said] of [
  ["held-back", "Codex is installed, but Wenlan couldn't make sure it stays out of your files, so it isn't used. Install or sign in to Claude Code to use Fix now."],
  ["none", "Neither Claude Code nor Codex can be used on this computer. Install or sign in to Claude Code, then try again."],
] as const) {
  test(`with no tool to ask the box says why and what to do (${tool})`, async ({ page }) => {
    const mock = await openFixturePage(page, [fixture()], { fixTool: tool });
    for (const width of [1280, 390]) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 800 });
      await selectLine(page);
      await page.getByTestId("fix-now-open").click();
      await expect(page.getByTestId("fix-now-box")).toHaveText(said);
      if (SHOTS) await page.screenshot({ path: `${SHOTS}/tool-${tool}-${width}.png` });
      await page.keyboard.press("Escape");
    }
    expect(mock.calls().filter((call) => call.command === "fix_page_range")).toEqual([]);
  });
}

test("a box with no tool to ask looks again when it is opened, and names the tool found", async ({ page }) => {
  await openFixturePage(page, [fixture()], { fixToolAnswers: ["none", "none", "claude-code"] });
  await selectLine(page);
  await page.getByTestId("fix-now-open").click();
  await expect(page.getByTestId("fix-now-box")).toContainText("Neither Claude Code nor Codex");
  await page.keyboard.press("Escape");
  // Claude Code is signed in meanwhile.
  await selectLine(page);
  await page.getByTestId("fix-now-open").click();
  await expect(page.getByTestId("fix-now-box")).toContainText("To Claude Code");
  // The new note field has the keys: typing lands there, and Escape closes
  // only the box.
  await expect(page.getByTestId("fix-now-note")).toBeFocused();
  await page.keyboard.type("Bring snacks");
  await expect(page.getByTestId("fix-now-note")).toHaveValue("Bring snacks");
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/tool-none-then-claude-code.png` });
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("fix-now-box")).toHaveCount(0);
  await expect(page.locator(".cm-line", { hasText: LINE })).toBeVisible();
});

test("a Codex that is signed out or doesn't answer is said so, not called unsafe", async ({ page }) => {
  const mock = await openFixturePage(page, [fixture()], { fixTool: "codex" });
  mock.failNext("fix_page_range", JSON.stringify({ code: "fix_tool_signed_out", error: "daemon sentence", tool: "codex" }));
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("x");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByRole("alert")).toHaveText("Codex isn't signed in or didn't answer. Open Codex and check, then try again.");
  if (SHOTS) await page.screenshot({ path: `${SHOTS}/tool-codex-signed-out.png` });
});

for (const [tool, name] of [["codex", "Codex"], ["claude-code", "Claude Code"], [null, "your AI tool"]] as const) {
  test(`the box names the tool that will be asked, and so does a refusal (${tool ?? "unknown"})`, async ({ page }) => {
    const mock = await openFixturePage(page, [fixture()], { fixTool: tool });
    mock.failNext("fix_page_range", JSON.stringify({ code: "fix_note_unclear", error: "unclear", ...(tool ? { tool } : {}) }));
    for (const width of [1280, 390]) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 800 });
      await openBox(page);
      await expect(page.getByTestId("fix-now-box")).toContainText(`To ${name}`);
      if (SHOTS) await page.screenshot({ path: `${SHOTS}/tool-${tool ?? "unknown"}-${width}.png` });
      await page.keyboard.press("Escape");
    }
    await openBox(page);
    await page.getByTestId("fix-now-note").fill("x");
    await page.getByTestId("fix-now-button").click();
    await expect(page.getByRole("alert")).toContainText(`${name === "your AI tool" ? "Your AI tool" : name} needs to know what should change`);
    if (SHOTS) await page.screenshot({ path: `${SHOTS}/tool-${tool ?? "unknown"}-error.png` });
    const sent = mock.calls().find((call) => call.command === "fix_page_range");
    expect(sent?.args).toMatchObject({ tool });
  });
}

test("an AI tool's change while Claude Code answers leaves the keys in the text", async ({ page }) => {
  await openFixturePage(page, [fixture()], {}, { fix_page_range: 6000 });
  await openBox(page);
  await page.getByTestId("fix-now-note").fill("Tuesday");
  await page.getByTestId("fix-now-button").click();
  await expect(page.getByTestId("fix-now-box")).toContainText("You can type again when it answers.");
  await page.locator(".cm-line", { hasText: "Bring a laptop" }).click();
  await page.keyboard.press("End");
  await changeFromElsewhere(page, SOURCE.replace("We meet once", "They say we meet once"), 3);
  await expect(page.locator(".cm-content")).toContainText("They say we meet once");
  await page.keyboard.type(" and a pen");
  await expect(page.locator(".cm-line", { hasText: "Bring a laptop" })).toHaveText("Bring a laptop and the notes from last time. and a pen");
});
