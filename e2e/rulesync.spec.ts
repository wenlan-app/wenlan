// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page } from "@playwright/test";
import type { RulesSetupState } from "../preview/rulesSetupFixture";
import { openSection } from "./helpers/wikiWorkspace";
import { collectBrowserErrors, installTauriMock } from "./tauriMock";

test.use({ screenshot: "off", trace: "off" });

async function openSetup(page: Page, rulesSetup: RulesSetupState) {
  await installTauriMock(page, { locale: "en", rawActions: [], rulesSetup });
  await page.goto("/");
  const directory = await openSection(page, "rules");
  return directory.getByRole("region", { name: "Rules and skills setup" });
}

test("UX-SKILL-25 Bring in shows settings in the same confirmation, then the status line and Restore", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  const setup = await openSetup(page, "adopt");
  // Before Bring in: a callout with one primary action, a status line, no tabs and no problem rows.
  await expect(setup.getByText("Let Wenlan manage rules and skills")).toBeVisible();
  await expect(setup.locator(".rules-setup-line-toggle")).toContainText(/AI tools? found/);
  await expect(setup.getByRole("button", { name: "Status" })).toHaveCount(0);
  await expect(setup.locator(".rules-setup-problems")).toHaveCount(0);
  await setup.getByRole("button", { name: "Bring in" }).click();
  const dialog = page.getByRole("alertdialog");
  await expect(dialog.getByText("Wenlan imports ~/notes/team-rules.md once and leaves the file in place.")).toBeVisible();
  await expect(dialog.getByText("MCP servers, hooks and permissions")).toBeVisible();
  await expect(dialog.getByText("+ [mcp_servers.calendar]")).toBeVisible();
  await expect(dialog).not.toContainText("config.toml");
  await dialog.getByRole("button", { name: "Bring in" }).click();
  // Brought in: OpenCode is still not managed, so its row says so and offers
  // Bring in; the "⋯" menu holds Bring in and Restore. Everything is current,
  // so no Sync now. The line counts only the managed tools.
  await expect(setup.locator(".rules-setup-line-toggle")).toContainText("Used by 4 tools · 1 tool needs attention");
  const opencode = setup.locator(".rules-setup-problems").getByRole("listitem").filter({ hasText: "OpenCode" });
  await expect(opencode).toContainText("Not managed · Bring in");
  await expect(opencode.getByRole("button", { name: "Bring in" })).toBeVisible();
  await expect(setup.locator(".rules-setup-problems").getByRole("listitem").filter({ hasText: "Claude Code" })).toHaveCount(0);
  await expect(setup.getByRole("button", { name: "Sync now" })).toHaveCount(0);
  await setup.getByRole("button", { name: "More rules actions" }).click();
  await expect(setup.getByRole("menuitem", { name: "Bring in" })).toBeVisible();
  await setup.getByRole("menuitem", { name: "Restore" }).click();
  await expect(dialog.getByText("Edits you made since then stay where they are for review.")).toBeVisible();
  await dialog.getByRole("button", { name: "Restore" }).click();
  await expect(setup.getByRole("button", { name: "Bring in" })).toBeVisible();
  await expect(setup.getByText("Let Wenlan manage rules and skills")).toBeVisible();
  expect(errors.pageErrors).toEqual([]);
});

test("UX-SKILL-25 the review banner and a tool chip open every kind in the shared queue", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  const setup = await openSetup(page, "merged");
  const banner = setup.getByRole("region", { name: "To review" });
  await expect(banner).toContainText("5 changes are waiting for you");
  // Each tool that needs review offers Review on its own row, which opens the same list.
  const cursorRow = setup.locator(".rules-setup-problems li").filter({ hasText: "Cursor" });
  await expect(cursorRow).toContainText("Needs review · Review");
  await cursorRow.getByRole("button", { name: "Review" }).click();
  await expect(setup.getByRole("article")).toHaveCount(5);
  await banner.getByRole("button", { name: "Hide" }).click();
  await expect(setup.getByRole("article")).toHaveCount(0);
  await banner.getByRole("button", { name: "Review" }).click();
  await expect(setup.getByRole("article")).toHaveCount(5);
  await banner.getByRole("button", { name: "Hide" }).click();
  await expect(setup.getByRole("article")).toHaveCount(0);
  // The tool chip, behind the status line, opens the same list.
  await setup.locator(".rules-setup-line-toggle").click();
  await setup.getByRole("button", { name: "Cursor needs review" }).click();
  await expect(setup.getByRole("article")).toHaveCount(5);
  await expect(setup.getByRole("heading", { name: "Skill proposal for summarize" })).toBeVisible();
  await expect(setup.getByRole("heading", { name: "New version of release-notes" })).toBeVisible();
  await expect(setup.getByRole("heading", { name: "MCP servers, hooks and permissions" })).toBeVisible();
  await expect(setup.locator('[data-change="removed"]').first()).toBeVisible();
  await expect(setup.locator('[data-change="added"]').first()).toBeVisible();
  await expect(setup).not.toContainText(/AGENTS\.md|SKILL\.md|config\.toml/);

  await setup.getByRole("button", { name: "No", exact: true }).click();
  const dialog = page.getByRole("alertdialog");
  await expect(dialog.getByRole("button", { name: "Restore" })).toBeVisible();
  await dialog.getByRole("button", { name: "Restore" }).click();
  await expect(setup.getByRole("article")).toHaveCount(4);
  expect(errors.pageErrors).toEqual([]);
});

test("UX-SKILL-19 setup stays hidden with the feature off", async ({ page }) => {
  const setup = await openSetup(page, "off");
  await expect(setup).toHaveCount(0);
});
