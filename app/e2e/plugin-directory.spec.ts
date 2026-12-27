// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from "@playwright/test";
import { installTauriMock } from "./tauriMock";
import { resources } from "../../src/i18n/resources";

for (const locale of ["en", "zh-Hant", "zh-Hans"] as const) {
  test(`UX-SKILL-42: one directory tab at a time, including after refresh (${locale})`, async ({ page }) => {
    await installTauriMock(page, {
      locale,
      rawActions: [],
      skillDirectory: {
        skills: [{ name: "plain-language", description: null, store: "personal", scope: { kind: "every" }, shared: true }],
        pluginSkills: [
          { tool: "codexcli", plugin: "wenlan", names: ["brief", "capture", "recall"] },
          { tool: "claudecode", plugin: "wenlan", names: ["brief"] },
          { tool: "claudecode", plugin: "daytrip", names: ["tides"] },
        ],
        connectors: [{ tool: "codexcli", name: "calendar" }],
      },
    });
    await page.setViewportSize({ width: 1280, height: 860 });
    await page.goto("/");
    const t = resources[locale].translation;
    await page.locator(".notes-rail-nav").getByRole("button", { name: t.sidebar.skills, exact: true }).click();
    const tabs = page.getByRole("tablist");
    const panel = page.getByRole("tabpanel");
    await expect(tabs.getByRole("tab")).toHaveCount(3);
    await tabs.getByRole("tab", { name: t.sections.plugins, exact: true }).click();
    const cards = panel.locator("button.plugin-directory-entry");
    await expect(cards).toHaveCount(2);
    const wenlan = cards.filter({ hasText: /wenlan/i });
    const logo = wenlan.locator(".plugin-directory-mark img");
    await expect(logo).toHaveCSS("width", "36px");
    await expect.poll(() => logo.evaluate((img: HTMLImageElement) => img.naturalWidth >= 2 * img.clientWidth)).toBe(true);
    await wenlan.click();
    // The plugin opens in place of the grid, each skill once, and Escape goes back.
    await expect(tabs).toHaveCount(0);
    await expect(page.locator(".plugin-view").getByText("Brief", { exact: true })).toHaveCount(1);
    await page.keyboard.press("Escape");
    await expect(cards).toHaveCount(2);
    await tabs.getByRole("tab", { name: t.sidebar.skills }).click();
    await expect(page.locator(".directory-header").getByRole("searchbox")).toBeVisible();
    await expect(panel.locator("li[data-skill] .plugin-directory-mark")).toHaveCSS("width", "36px");
    await expect(panel.locator(".bundled-skill .plugin-directory-mark").first()).toHaveCSS("width", "36px");
    await expect(panel.getByText("Plain Language", { exact: true }).first()).toHaveAttribute("title", "plain-language");
    await expect(panel.getByText("Brief", { exact: true })).toHaveCount(1);
    await tabs.getByRole("tab", { name: t.sections.connectors }).click();
    await expect(panel.getByText("calendar", { exact: true })).toBeVisible();
    await expect(panel.getByText("Brief", { exact: true })).toHaveCount(0);
    await expect(panel.locator(".plugin-directory-mark")).toHaveCSS("width", "36px");
    await page.reload();
    await expect(tabs.getByRole("tab", { selected: true })).toHaveAccessibleName(t.sections.connectors);
    await page.setViewportSize({ width: 360, height: 800 });
    await expect(panel.getByText("calendar", { exact: true })).toBeVisible();
    await expect.poll(() => tabs.evaluate(node => node.getBoundingClientRect().right <= innerWidth)).toBe(true);
  });
}
