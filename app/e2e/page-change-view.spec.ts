// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page } from "@playwright/test";
import { openWikiNote } from "./helpers/wikiWorkspace";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";
import { createSpacesNavigationFixture } from "./fixtures/spacesNavigation";

const paragraphs = (topic: string, count: number) =>
  Array.from({ length: count }, (_, i) => `${topic} note ${i + 1}: the tram stops near the river, and the walk up the hill takes about ten minutes.`);

const BEFORE = [
  "# Lisbon trip",
  ...paragraphs("Arrival", 4),
  "## Getting around",
  ...paragraphs("Transit", 2),
  "| Line | Last tram |\n| --- | --- |\n| 28 | 10 pm |\n| 15 | 11 pm |",
  ...paragraphs("Evening", 2),
  "- Pastéis de Belém\n- Time Out Market",
  ...paragraphs("Closing", 3),
].join("\n\n");

const AFTER = [
  "# Lisbon trip",
  ...paragraphs("Arrival", 4),
  "## Getting around the city",
  ...paragraphs("Transit", 2),
  "| Line  | Last tram |\n| --- | --- |\n| 28 | 11 pm |\n| 15 | 11 pm |",
  ...paragraphs("Evening", 2),
  "- Pastéis de Belém\n- Time Out Market\n- **A Cevicheria**, book ahead",
  "Trams are busiest *before nine*, so start early.",
  ...paragraphs("Closing", 3),
].join("\n\n");

async function openChange(page: Page, theme: "light" | "dark", width: number, texts = { before: BEFORE, after: AFTER }) {
  await page.setViewportSize({ width, height: width < 600 ? 812 : 900 });
  const errors = collectBrowserErrors(page);
  const fixture = createSpacesNavigationFixture();
  const at = Math.floor(Date.now() / 1000) - 600;
  await installTauriMock(page, {
    locale: "en",
    rawActions: [],
    // The page line belongs to the new sidebar, an experiment the app reads once, as it loads.
    localStorage: { "wenlan-theme": theme, "wenlan-experiment-new-sidebar": "on" },
    fixture: { ...fixture, pages: fixture.pages.map((p) => p.id === "page-history" ? { ...p, content: texts.after, version: 2 } : p) },
  });
  await page.addInitScript(({ before, after, at }) => {
    const invoke = window.__TAURI_INTERNALS__!.invoke;
    window.__TAURI_INTERNALS__!.invoke = async (command, args) => {
      // The new sidebar waits for the team lists; this app is in no team.
      if (command === "list_shares") return { shares: [] };
      if (command === "team_status") return { members: [], spaces: [] };
      if (command === "team_memberships") return [];
      if (command === "get_page_revisions" && (args as { pageId?: string } | undefined)?.pageId === "page-history") {
        return {
          page_id: "page-history", current_version: 2, user_edited: false, entries: [],
          history: [
            { kind: "ai_edit", at, version: 2, edited_by: "agent_refresh", agent: "codex", changed_sentences: 4, text: after },
            { kind: "person_edit", at: at - 3600, version: 1, edited_by: "manual_edit", agent: "", changed_sentences: 1, text: before },
          ],
        };
      }
      return invoke(command, args);
    };
  }, { ...texts, at });
  await page.goto("/");
  // Home leads to every page: listed in the sidebar, or in the main area while the sidebar is away.
  await page.getByRole("button", { name: "All pages", exact: true }).click();
  await openWikiNote(page, "History semantics");
  await page.getByRole("button", { name: "See what changed", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
  return { dialog, errors };
}

test.use({ deviceScaleFactor: 2 });

test("the page line opens a long change formatted, folded and marked in words", async ({ page }, testInfo) => {
  const { dialog, errors } = await openChange(page, "light", 1280);
  const text = dialog.getByTestId("history-change-text");

  // The renamed heading reads as one change in the page's own text, only its new words marked, the mark named in words.
  const heading = text.locator('[data-page-change="changed"]').first();
  await expect(heading.locator(".page-change__words")).toHaveText("## Getting aroundAdded:  the city");
  await expect(heading.locator("ins")).toHaveText("Added:  the city");
  await expect(heading.locator("del")).toHaveCount(0);
  // Added words carry an underline, not only a green tint.
  expect(await heading.locator("ins").evaluate((el) => getComputedStyle(el).textDecorationLine)).toBe("underline");
  // A long change opens with its first change in view; the unchanged start folds above it.
  const [box, first] = [await text.boundingBox(), await heading.boundingBox()];
  expect(first!.y).toBeGreaterThanOrEqual(box!.y);
  expect(first!.y + first!.height).toBeLessThanOrEqual(box!.y + box!.height);

  // The table's one cell change reads as a word diff too.
  const changed = text.locator('[data-page-change="changed"]').nth(1);
  await expect(changed.locator("del", { hasText: "10" })).toHaveText(/10/);
  await expect(changed.locator("ins", { hasText: "11" })).toHaveText(/11/);
  // A space added on its own shows as a symbol, named for a screen reader.
  const blank = changed.locator("ins").first();
  await expect(blank.locator(".page-change__blank")).toHaveText("··");
  await expect(blank.locator(".sr-only")).toHaveText("Added: 2 spaces");
  await expect(text.locator("table")).toHaveCount(0);

  // The five unchanged blocks above the first change fold; the two between changes show in full.
  await expect(text.getByRole("button", { name: "Show 5 unchanged parts" })).toHaveAttribute("aria-expanded", "false");
  // The first fold, found by place: its name changes once it opens.
  const fold = text.getByRole("button").first();
  await expect(text.getByText(/^Transit note 1:/)).toBeVisible();
  await page.screenshot({ path: testInfo.outputPath("cv2f-1280-light.png"), animations: "disabled" });
  // Further down: a list grew an item, and a new paragraph followed it, each whole as the page's own text.
  const added = text.locator('[data-page-change="added"] ins');
  await expect(added.filter({ hasText: "**A Cevicheria**" })).toHaveCount(1);
  await expect(added.filter({ hasText: "*before nine*" })).toHaveCount(1);
  await expect(text.locator('[data-page-change] strong, [data-page-change] em')).toHaveCount(0);
  await text.evaluate((el) => { el.scrollTop = el.scrollHeight; });
  await page.screenshot({ path: testInfo.outputPath("cv2f-1280-light-end.png"), animations: "disabled" });

  await fold.focus();
  await page.keyboard.press("Enter");
  await expect(fold).toHaveAttribute("aria-expanded", "true");
  await expect(fold).toHaveText("Hide unchanged parts");
  await expect(text.getByText(/^Arrival note 1:/)).toBeVisible();
  await page.screenshot({ path: testInfo.outputPath("cv2f-1280-light-unfolded.png"), animations: "disabled" });
  expect(errors.pageErrors).toEqual([]);
});

for (const [theme, width] of [["dark", 1280], ["light", 375], ["dark", 375]] as const) {
  test(`the change reads at ${width} in ${theme}`, async ({ page }, testInfo) => {
    const { dialog, errors } = await openChange(page, theme, width);
    const table = dialog.locator('[data-page-change="changed"]').nth(1);
    await expect(table.locator("ins", { hasText: "11" })).toHaveText(/11/);
    await expect(table.locator(".page-change__blank").last()).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath(`cv2f-${width}-${theme}.png`), animations: "disabled" });
    expect(errors.pageErrors).toEqual([]);
  });
}

test("at 390, a change far down one long paragraph opens with its name in view", async ({ page }, testInfo) => {
  const long = (end: string) => `${Array.from({ length: 14 }, (_, i) => `Sentence ${i + 1} of the long paragraph says what to check.`).join(" ")} ${end}`;
  const { dialog, errors } = await openChange(page, "light", 390, { before: `# Lisbon trip\n\n${long("The end.")}`, after: `# Lisbon trip\n\n${long("The very end, with one more check.")}` });
  const text = dialog.getByTestId("history-change-text");
  const block = text.locator('[data-page-change="changed"]');
  await expect(block.locator("ins")).toBeVisible();
  const [box, label] = [await text.boundingBox(), await block.locator(".page-change__label").boundingBox()];
  expect(label!.y).toBeGreaterThanOrEqual(box!.y);
  expect(label!.y + label!.height).toBeLessThanOrEqual(box!.y + box!.height);
  await page.screenshot({ path: testInfo.outputPath("cv2f-390-long-paragraph.png"), animations: "disabled" });
  expect(errors.pageErrors).toEqual([]);
});

for (const width of [390, 1280]) {
  test(`at ${width}, a paragraph with a long run of new words opens with its first changed line below its name`, async ({ page }, testInfo) => {
    const start = Array.from({ length: 10 }, (_, i) => `Sentence ${i + 1} of the long paragraph says what to check.`).join(" ");
    const { dialog, errors } = await openChange(page, "light", width, {
      // One run of new words, longer than the box is tall.
      before: `# Lisbon trip\n\n${start} The end.`,
      after: `# Lisbon trip\n\n${start} ${"Quokka ".repeat(200).trim()} The end.`,
    });
    const text = dialog.getByTestId("history-change-text");
    const block = text.locator('[data-page-change="changed"]');
    const first = block.locator("ins").first();
    await expect(first).toBeVisible();
    const [box, label, line] = [await text.boundingBox(), await block.locator(".page-change__label").boundingBox(), await first.boundingBox()];
    // The run is taller than the box, so it opens at its start.
    expect(line!.height).toBeGreaterThan(box!.height);
    expect(label!.y).toBeGreaterThanOrEqual(box!.y);
    expect(line!.y).toBeGreaterThanOrEqual(label!.y + label!.height);
    expect(line!.y).toBeLessThan(box!.y + box!.height);
    await page.screenshot({ path: testInfo.outputPath(`cv2f-${width}-long-rewrite.png`), animations: "disabled" });
    expect(errors.pageErrors).toEqual([]);
  });
}

for (const theme of ["light", "dark"] as const) {
  test(`Space recent changes keep their time at 390 in ${theme}, with a long title cut short`, async ({ page }, testInfo) => {
    await page.setViewportSize({ width: 390, height: 844 });
    const errors = collectBrowserErrors(page);
    const at = Date.now() - 3_600_000;
    await installTauriMock(page, {
      locale: "en",
      rawActions: [],
      localStorage: { "wenlan-theme": theme, "wenlan-experiment-new-sidebar": "on" },
      fixture: createSpacesNavigationFixture(),
      pageScenario: {
        recentChanges: [
          { page_id: "page-history", title: "Quarterly planning review for the Europe launch, partner onboarding and support", change_kind: "revised", changed_at_ms: at, edited_by: "shared_ai:bo", changed_sentences: 1 },
          { page_id: "page-architecture", title: "Launch checklist", change_kind: "revised", changed_at_ms: at - 1000, edited_by: "shared_person:amy", changed_sentences: 2 },
        ],
      },
    });
    await page.addInitScript(() => {
      const invoke = window.__TAURI_INTERNALS__!.invoke;
      window.__TAURI_INTERNALS__!.invoke = async (command, args) => {
        if (command === "list_shares") return { shares: [{ kind: "space", target: "Wenlan", folder: "/tmp/s", member_id: "me", member_name: "Qi", members: [{ id: "me", name: "Qi" }, { id: "bo", name: "Bo" }, { id: "amy", name: "Amy" }] }] };
        if (command === "team_status") return { members: [], spaces: [] };
        if (command === "team_memberships") return [];
        return invoke(command, args);
      };
    });
    await page.goto("/");
    await page.getByRole("region", { name: "Recent Spaces" }).getByRole("button", { name: /^Wenlan/ }).click();
    const changes = page.locator(".space-recent-changes");
    await expect(changes.getByRole("button")).toHaveCount(2);
    // Each row's count and time stay on screen; the long title is the part cut short.
    for (const meta of await changes.locator(".space-recent-changes-meta").all()) {
      const box = await meta.boundingBox();
      expect(box!.x + box!.width).toBeLessThanOrEqual(390);
    }
    const long = changes.locator(".space-recent-changes-what").first();
    expect(await long.evaluate((el) => el.scrollWidth > el.clientWidth && el.getBoundingClientRect().right <= 390)).toBe(true);
    await changes.screenshot({ path: testInfo.outputPath(`space-recent-changes-390-${theme}.png`), animations: "disabled" });
    await page.screenshot({ path: testInfo.outputPath(`space-recent-changes-390-${theme}-page.png`), animations: "disabled" });
    expect(errors.pageErrors).toEqual([]);
  });
}
