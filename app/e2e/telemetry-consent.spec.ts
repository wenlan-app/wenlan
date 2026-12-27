// SPDX-License-Identifier: AGPL-3.0-only
import { test, expect } from "@playwright/test";

for (const locale of ["en", "zh-Hant", "zh-Hans"]) {
  test(`${locale}: explicit opt-in and opt-out render without overflow`, async ({page}, testInfo) => {
    const errors: string[] = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.setViewportSize({width: 1000, height: 850});
    await page.goto(`/tooling/preview/telemetry.html?locale=${locale}`);
    // The General section includes a separate help button whose accessible
    // name also contains the setting label. The persisted consent control is
    // distinguished from its help entry by the toggle state.
    const toggle = page.getByRole('button', { name: /usage stats|使用統計|使用统计/i }).and(page.locator('[aria-pressed]'));
    await expect(toggle).toHaveCount(1);
    await expect(toggle).toBeEnabled();
    await expect(toggle).toHaveAttribute("aria-pressed", "false");
    await page.evaluate(() => document.fonts.ready);
    await page.screenshot({path: testInfo.outputPath(`${locale}-off.png`), fullPage: true, animations: "disabled"});
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-pressed", "true");
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-pressed", "false");
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    expect(errors).toEqual([]);
  });
}
test("known consent can be revoked even when collection is unavailable", async ({page}) => {
  await page.goto("/tooling/preview/telemetry.html?state=unavailable-on");
  const toggle = page.getByRole('button', { name: /usage stats|使用統計|使用统计/i }).and(page.locator('[aria-pressed]'));
  await expect(toggle).toHaveCount(1);
  await expect(toggle).toBeEnabled();
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await toggle.click();
  const status = page.getByRole("status", { name: /usage stats/i });
  await expect(status).toBeVisible();
  await expect(status).toHaveAttribute("data-state", "unavailable");
  await expect(page.getByRole('button', { name: /usage stats|使用統計|使用统计/i }).and(page.locator('[aria-pressed]'))).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as {__telemetryFixtureCalls: string[]}).__telemetryFixtureCalls.filter(c => c === "set_telemetry_enabled").length)).toBe(1);
});
