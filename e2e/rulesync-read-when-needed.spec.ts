// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from "@playwright/test";
import { resources } from "../src/i18n/resources";
import type { AppLocale } from "../src/i18n/locales";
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
    const store = directory.locator("section.rules-store");
    const section = store.getByRole("group", { name: t.rulesSetup.store.readWhenNeeded });
    await expect(section).toContainText(t.rulesSetup.store.readWhenNeededHint);
    await expect(section.locator("details")).toHaveCount(2);
    await expect(section).toContainText("Before opening a pull request");
    await expect(section).toContainText("Cursor");
    await expect(section).not.toContainText("/Users/preview");
    if (shots) await store.screenshot({ path: `${shots}/rules-list-${locale}-collapsed.png` });
    await section.locator("details").first().locator("summary").click();
    await expect(section).toContainText("Say what was not checked.");
    if (shots) {
      await page.screenshot({ path: `${shots}/rules-page-${locale}-expanded.png` });
      if (locale === "en") {
        await page.setViewportSize({ width: 390, height: 844 });
        await page.screenshot({ path: `${shots}/rules-page-en-390.png`, fullPage: true });
        await page.setViewportSize({ width: 1280, height: 720 });
      }
    }

    const banner = directory.getByRole("region", { name: t.rulesSetup.reviewAction });
    await banner.getByRole("button", { name: t.rulesSetup.banner.review }).click();
    const cards = directory.getByRole("article");
    await expect(cards).toHaveCount(3);
    await expect(cards.nth(0).getByRole("heading", { level: 2 })).toContainText("Before opening a pull request");
    await expect(cards.nth(1).getByRole("button", { name: t.rulesSetup.removeRule })).toBeVisible();
    await expect(cards.nth(2).getByRole("heading", { level: 2 })).toContainText("Before writing release notes");
    await expect(cards.nth(2)).toContainText(t.rulesSetup.readWhenNeededAllTools);
    await expect(cards.nth(0)).not.toContainText("Only:");
    await expect(cards.nth(0)).not.toContainText("codexcli");
    await expect(cards.nth(0).locator(".rules-setup-diff > div").filter({ hasText: /^[+−] $/u })).toHaveCount(0);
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
