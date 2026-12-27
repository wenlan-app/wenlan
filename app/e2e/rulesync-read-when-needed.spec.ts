// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from "@playwright/test";
import { resources } from "../../src/i18n/resources";
import type { AppLocale } from "../../src/i18n/locales";
import { openSection } from "./helpers/wikiWorkspace";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";

test.use({ screenshot: "off", trace: "off" });

// Set RWN_SHOTS to a folder to also save the screens this walks.
const shots = process.env.RWN_SHOTS;
const locales: readonly AppLocale[] = ["en", "zh-Hant", "zh-Hans"];

for (const locale of locales) {
  test(`UX-SKILL-29 Rules page lists read-when-needed rules and To review names their changes in ${locale}`, async ({ page }) => {
    const t = resources[locale].translation;
    const errors = collectBrowserErrors(page);
    await installTauriMock(page, { locale, rawActions: [], rulesSetup: "readwhenneeded" });
    await page.goto("/");
    const directory = await openSection(page, "rules");
    const store = directory.locator("section.rules-tiles");
    // Each read-when-needed rule is a tile tagged so; the tag names the tools it is only for.
    const section = store.locator(".skills-list-tile").filter({ hasText: t.rulesSetup.store.readWhenNeeded });
    await expect(section).toHaveCount(2);
    await expect(store).toContainText("Before opening a pull request");
    await expect(section.filter({ has: page.getByRole("img", { name: /Cursor/ }) })).toHaveCount(1);
    await expect(store).not.toContainText("/Users/preview");
    if (shots) await store.screenshot({ path: `${shots}/rules-list-${locale}-collapsed.png` });
    // It opens as a tab, as a doc does; Back returns to the list.
    await section.first().getByRole("button").click();
    await expect(page.locator(".tile-tab")).toContainText("Say what was not checked.");
    if (shots) {
      await page.screenshot({ path: `${shots}/rules-page-${locale}-expanded.png` });
      if (locale === "en") {
        await page.setViewportSize({ width: 390, height: 844 });
        await page.screenshot({ path: `${shots}/rules-page-en-390.png`, fullPage: true });
        await page.setViewportSize({ width: 1280, height: 720 });
      }
    }
    await page.locator(".workspace-history-navigation").getByRole("button").first().click();
    await expect(store).toBeVisible();

    // One row per change, opening in place.
    const list = directory.getByRole("region", { name: t.rulesSetup.reviewAction });
    const cards = list.locator(".rules-need-row");
    await expect(cards).toHaveCount(3);
    await expect(cards.nth(0).locator(".rules-need-title")).toContainText("Before opening a pull request");
    await expect(cards.nth(1).getByRole("button", { name: t.rulesSetup.removeRule })).toBeVisible();
    await expect(cards.nth(2).locator(".rules-need-title")).toContainText("Before writing release notes");
    await cards.nth(0).getByRole("button", { name: t.rulesSetup.need.seeChanges }).click();
    await expect(cards.nth(0)).not.toContainText("Only:");
    await expect(cards.nth(0)).not.toContainText("codexcli");
    await expect(cards.nth(0).locator(".rules-setup-diff > div").filter({ hasText: /^[+−] $/u })).toHaveCount(0);
    await cards.nth(2).getByRole("button", { name: t.rulesSetup.banner.review }).click();
    await expect(cards.nth(2).getByRole("article")).toContainText(t.rulesSetup.readWhenNeededAllTools);
    if (shots) {
      for (const [index, name] of ["add", "remove", "hand-edit"].entries()) {
        await cards.nth(index).screenshot({ path: `${shots}/review-card-${name}-${locale}.png` });
      }
      if (locale === "en") {
        await page.setViewportSize({ width: 390, height: 844 });
        await cards.nth(2).screenshot({ path: `${shots}/review-card-hand-edit-en-390.png` });
      }
    }
    expect(errors.pageErrors).toEqual([]);
  });
}
