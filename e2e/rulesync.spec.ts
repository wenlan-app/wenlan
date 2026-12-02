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
  // Brought in: OpenCode is still not managed, but that is no row on Rules; the
  // "⋯" menu holds Bring in and Restore. Nothing waits, so no list, no pill and
  // no Sync now. The line counts only the managed tools.
  await expect(setup.locator(".rules-setup-line-toggle")).toHaveText("Used by 4 tools");
  await expect(setup.getByRole("region", { name: "To review" })).toHaveCount(0);
  await expect(setup.locator(".rules-setup-problems")).toHaveCount(0);
  await expect(setup.getByRole("button", { name: "Sync now" })).toHaveCount(0);
  // The "⋯" sits in the page header, beside New.
  await page.getByRole("button", { name: "More rules actions" }).click();
  await expect(page.getByRole("menuitem", { name: "Bring in" })).toBeVisible();
  await page.getByRole("menuitem", { name: "Restore" }).click();
  await expect(dialog.getByText("Edits you made since then stay where they are for review.")).toBeVisible();
  await dialog.getByRole("button", { name: "Restore" }).click();
  await expect(setup.getByRole("button", { name: "Bring in" })).toBeVisible();
  await expect(setup.getByText("Let Wenlan manage rules and skills")).toBeVisible();
  expect(errors.pageErrors).toEqual([]);
});

test("UX-SKILL-25 one list holds every kind in the shared queue, its pill counts the rows, and a tool chip opens its row", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  const setup = await openSetup(page, "merged");
  const list = setup.getByRole("region", { name: "To review" });
  const rows = list.locator(".rules-need-row");
  await expect(rows).toHaveCount(5);
  await expect(setup.locator(".rules-setup-line-toggle")).toContainText("5 need you");
  await expect(setup).not.toContainText(/changes are waiting/);
  await expect(setup.locator(".rules-setup-problems")).toHaveCount(0);
  // Each row opens its own card in place, one at a time.
  for (let index = 0; index < 5; index += 1) {
    await rows.nth(index).getByRole("button", { name: /^(Review|See changes)$/u }).click();
    await expect(setup.getByRole("article")).toHaveCount(1);
    await expect(rows.nth(index).getByRole("article")).toHaveCount(1);
  }
  await expect(list).toContainText("New skill: Summarize");
  await expect(list).toContainText("New version of release-notes");
  await expect(list).toContainText("MCP servers, hooks and permissions");
  await rows.nth(4).getByRole("button", { name: "Hide" }).click();
  await expect(setup.getByRole("article")).toHaveCount(0);
  // The tool chip, behind the status line, opens that tool's row.
  await setup.locator(".rules-setup-line-toggle").click();
  await setup.getByRole("button", { name: "Cursor needs review" }).click();
  await expect(setup.getByRole("article")).toHaveCount(1);
  await expect(setup.locator('[data-change="removed"]').first()).toBeVisible();
  await expect(setup.locator('[data-change="added"]').first()).toBeVisible();
  await expect(setup).not.toContainText(/AGENTS\.md|SKILL\.md|config\.toml/);

  // No on a tool's change asks first, then Restore puts the shared text back and the row leaves.
  const release = rows.filter({ hasText: "Cursor changed the command Release" });
  await release.getByRole("button", { name: "Review" }).click();
  await release.getByRole("article").getByRole("button", { name: "No", exact: true }).click();
  const dialog = page.getByRole("alertdialog");
  await expect(dialog.getByRole("button", { name: "Restore" })).toBeVisible();
  await dialog.getByRole("button", { name: "Restore" }).click();
  await expect(rows).toHaveCount(4);
  await expect(setup.locator(".rules-setup-line-toggle")).toContainText("4 need you");
  expect(errors.pageErrors).toEqual([]);
});

test("UX-SKILL-19, UX-SKILL-25 a real-shape setup: one list, the plan's Apply takes its steps, the Spaces are one row and no skills show", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  const setup = await openSetup(page, "owner");
  const list = setup.getByRole("region", { name: "To review" });
  const rows = list.locator(".rules-need-row");
  await expect(rows).toHaveCount(6);
  await expect(setup.getByRole("button", { name: "Used by 8 tools · 6 need you" })).toBeVisible();
  const plan = rows.filter({ hasText: "Claude Code proposes new rules" });
  await expect(plan).toContainText("Puts back Codex’s deleted rules file");
  // The plan and the move both skip Muse Code, which needs review first, and say so the same way.
  await expect(plan).toContainText("Skips Muse Code until its review is answered.");
  const move = rows.filter({ hasText: "Move 2 rules from pages to every tool" });
  await expect(move).toContainText("Skips Muse Code until its review is answered.");
  await expect(move.getByRole("button")).toHaveText(["Move them", "Keep as is"]);
  // A deleted rules file answers on its row; a new skill shows what it does and its answers.
  await expect(rows.filter({ hasText: "Muse Code’s rules file was deleted outside Wenlan" }).getByRole("button")).toHaveText(["Put it back", "Leave it"]);
  const skill = rows.filter({ hasText: "New skill: Ship" });
  await expect(skill).toContainText("Checks the branch, runs the tests, opens the PR.");
  await expect(skill).toContainText("Replaces Cursor’s own version of Ship");
  await expect(skill.getByRole("button", { name: "Use in all tools" })).toBeEnabled();
  // Every tool that can take the rules has them: the stuck ones don't show Sync now.
  await expect(setup.getByRole("button", { name: "Sync now" })).toHaveCount(0);
  await expect(plan.getByRole("button")).toHaveText(["See changes", "Apply", "No"]);
  const spaces = rows.filter({ hasText: "20 Spaces have rules from your pages" });
  await expect(spaces.getByRole("button", { name: "Accept all" })).toHaveCount(0);
  await spaces.getByRole("button", { name: "Review" }).click();
  await expect(spaces.getByRole("button", { name: "Accept all" })).toBeVisible();
  const directory = page.getByTestId("section-list");
  await expect(directory.getByRole("region", { name: "Rules every tool gets · 55" })).toBeVisible();
  await expect(directory).not.toContainText("owner-skill-");
  await plan.getByRole("button", { name: "Apply" }).click();
  await expect(rows).toHaveCount(5);
  expect(errors.pageErrors).toEqual([]);
});

test("UX-SKILL-19 setup stays hidden with the feature off", async ({ page }) => {
  const setup = await openSetup(page, "off");
  await expect(setup).toHaveCount(0);
});
