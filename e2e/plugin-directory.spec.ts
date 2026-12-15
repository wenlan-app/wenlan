// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from "@playwright/test";
import { installTauriMock } from "./tauriMock";
import { resources } from "../src/i18n/resources";

for (const locale of ["en", "zh-Hant", "zh-Hans"] as const) {
  test(`UX-SKILL-42: one directory tab at a time, including after refresh (${locale})`, async ({ page }) => {
    await installTauriMock(page, { locale, rawActions: [] });
    await page.addInitScript(() => {
      const api = window.__TAURI_INTERNALS__;
      if (!api) return;
      const invoke = api.invoke.bind(api);
      api.invoke = async (command, args) => {
        if (command === "skills_installed" || command === "skills_scan_local") return [];
        if (command !== "rules_setup_held_skills") return invoke(command, args);
        return {
          skills: [{ name: "plain-language", store: "personal", scope: { kind: "every" }, shared: true }],
          pluginSkills: [
            { tool: "codexcli", plugin: "wenlan", names: ["brief", "capture", "recall"] },
            { tool: "claudecode", plugin: "wenlan", names: ["brief"] },
            { tool: "claudecode", plugin: "daytrip", names: ["tides"] },
          ],
          connectors: [{ tool: "codexcli", name: "calendar" }],
        };
      };
    });
    await page.setViewportSize({ width: 1280, height: 860 });
    await page.goto("/");
    const t = resources[locale].translation;
    await page.locator(".notes-rail-nav").getByRole("button", { name: t.sections.plugins, exact: true }).click();
    const tabs = page.getByRole("tablist");
    const panel = page.getByRole("tabpanel");
    await expect(tabs.getByRole("tab")).toHaveCount(3);
    await expect(panel.getByRole("group")).toHaveCount(2);
    await panel.locator("summary").filter({ hasText: /wenlan/i }).click();
    await expect(panel.getByText("brief", { exact: true })).toHaveCount(2);
    await tabs.getByRole("tab", { name: t.sidebar.skills }).click();
    await expect(page.locator(".directory-header").getByRole("searchbox")).toBeVisible();
    await expect(panel.locator("li[data-skill] .plugin-directory-mark")).toBeVisible();
    await expect(panel.locator(".bundled-skill .plugin-directory-mark").first()).toBeVisible();
    await expect(panel.getByText("plain-language", { exact: true }).first()).toBeVisible();
    await expect(panel.getByText("brief", { exact: true })).toHaveCount(1);
    await tabs.getByRole("tab", { name: t.sections.connectors }).click();
    await expect(panel.getByText("calendar", { exact: true })).toBeVisible();
    await expect(panel.getByText("brief", { exact: true })).toHaveCount(0);
    await page.reload();
    await expect(tabs.getByRole("tab", { selected: true })).toHaveAccessibleName(t.sections.connectors);
    await page.setViewportSize({ width: 360, height: 800 });
    await expect(panel.getByText("calendar", { exact: true })).toBeVisible();
    await expect.poll(() => tabs.evaluate(node => node.getBoundingClientRect().right <= innerWidth)).toBe(true);
  });
}
