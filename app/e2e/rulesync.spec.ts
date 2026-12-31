// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, type Page } from "@playwright/test";
import type { RulesSetupState } from "../../tooling/preview/rulesSetupFixture";
import { openSection, sectionList } from "./helpers/wikiWorkspace";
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
  await expect(dialog.getByText("Edits you made since then stay where they are.")).toBeVisible();
  await dialog.getByRole("button", { name: "Restore" }).click();
  await expect(setup.getByRole("button", { name: "Bring in" })).toBeVisible();
  await expect(setup.getByText("Let Wenlan manage rules and skills")).toBeVisible();
  expect(errors.pageErrors).toEqual([]);
});

async function openSkills(page: Page) {
  const directory = await openSection(page, "skills");
  return directory.getByRole("region", { name: "Rules and skills setup" });
}

test("UX-SKILL-25, UX-SKILL-42 the shared queue splits: Rules lists the rule rows, Skills the skill rows, the pill only on Rules", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  const setup = await openSetup(page, "merged");
  const list = setup.getByRole("region", { name: "To review" });
  const rows = list.locator(".rules-need-row");
  // The rule card and the settings change; a tool's edit of a command is on Skills.
  await expect(rows).toHaveCount(2);
  await expect(setup.locator(".rules-setup-line-toggle")).toContainText("2 need you");
  // The status line and the one list, with no banner beside them.
  await expect(setup.locator(":scope > *")).toHaveCount(2);
  await expect(setup.locator(".rules-setup-problems")).toHaveCount(0);
  await expect(list).not.toContainText(/skill|new version|command/i);
  // Each row opens its own card in place, one at a time.
  for (let index = 0; index < 2; index += 1) {
    await rows.nth(index).getByRole("button", { name: /^(Review|See changes)$/u }).click();
    await expect(setup.getByRole("article")).toHaveCount(1);
    await expect(rows.nth(index).getByRole("article")).toHaveCount(1);
  }
  await expect(list).toContainText("MCP servers, hooks and permissions");
  await rows.nth(1).getByRole("button", { name: "Hide" }).click();
  await expect(setup.getByRole("article")).toHaveCount(0);
  // The tool chip, behind the status line, opens that tool's row.
  await setup.locator(".rules-setup-line-toggle").click();
  await setup.getByRole("button", { name: "Cursor needs review" }).click();
  await expect(setup.getByRole("article")).toHaveCount(1);
  const diffView = setup.getByRole("group", { name: "How to show changes" });
  await expect(diffView.getByRole("button", { name: "Plain" })).toHaveAttribute("aria-pressed", "true");
  await expect(setup.locator('[data-change="changed"]').first()).toBeVisible();
  await expect(setup).not.toContainText(/AGENTS\.md|SKILL\.md|config\.toml/);
  await diffView.getByRole("button", { name: "Exact" }).click();
  await expect(diffView.getByRole("button", { name: "Exact" })).toHaveAttribute("aria-pressed", "true");
  await expect(setup.locator('[data-change="removed"]').first()).toBeVisible();
  await expect(setup.locator('[data-change="added"]').first()).toBeVisible();
  await expect(setup.locator(".rules-setup-hidden-path")).toHaveCount(0);
  // Exact names the tool and the file, never a home path.
  await expect(setup).toContainText("Cursor · wenlan.mdc");
  await expect(setup).not.toContainText(/~\/|\/Users\//);
  await diffView.getByRole("button", { name: "Plain" }).click();

  // Skills: the tool's edit of a command, the new skill, the new version and the skills on this computer, with no banner.
  const skills = await openSkills(page);
  const skillRows = skills.getByRole("region", { name: "To review" }).locator(".rules-need-row");
  await expect(skillRows.locator(".rules-need-title")).toHaveText([
    "Cursor changed the command Release", "New skill: Summarize", "1 skill has a new version",
  ]);
  // The tab starts at its filters and tiles, like Plugins and Connectors: no tools line and no pill.
  await expect(skills.locator(".rules-setup-line-toggle")).toHaveCount(0);
  // The list is all that shows, with no banner beside it.
  await expect(skills.locator(":scope > *:visible")).toHaveCount(1);
  // No on a tool's change asks first, then Restore puts the shared text back and the row leaves.
  const release = skillRows.filter({ hasText: "Cursor changed the command Release" });
  await release.getByRole("button", { name: "Review" }).click();
  await release.getByRole("article").getByRole("button", { name: "No", exact: true }).click();
  const dialog = page.getByRole("alertdialog");
  await expect(dialog.getByRole("button", { name: "Restore" })).toBeVisible();
  await dialog.getByRole("button", { name: "Restore" }).click();
  await expect(skillRows).toHaveCount(2);
  expect(errors.pageErrors).toEqual([]);
});

test("UX-SKILL-19, UX-SKILL-25 a real-shape setup: one list, the plan's Apply takes its steps, the Spaces are one row and no skills show", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  const setup = await openSetup(page, "owner");
  const list = setup.getByRole("region", { name: "To review" });
  const rows = list.locator(".rules-need-row");
  await expect(rows).toHaveCount(4);
  await expect(setup.getByRole("button", { name: "Used by 8 tools · 4 need you" })).toBeVisible();
  const plan = rows.filter({ hasText: "An AI tool suggests rule changes" });
  await expect(plan).toContainText("Puts back Codex’s missing rules file");
  await expect(plan).toContainText("Shared rules: 3 updated");
  // The plan and the move both skip Muse Code: said once, on the row that ends it.
  const muse = rows.filter({ hasText: "Put back Muse Code’s missing rules file" });
  await expect(muse).toContainText("Rule changes skip Muse Code until you answer this.");
  await expect(muse.getByRole("button")).toHaveText(["Put it back", "Leave it"]);
  await expect(plan).not.toContainText(/Skips/);
  const move = rows.filter({ hasText: "Move 2 rules from pages to every tool" });
  await expect(move).not.toContainText(/Skips/);
  await expect(move.getByRole("button")).toHaveText(["Move them", "Keep as is"]);
  await expect(list).not.toContainText(/skill|Ship/);
  // Every tool that can take the rules has them: the stuck ones don't show Sync now.
  await expect(setup.getByRole("button", { name: "Sync now" })).toHaveCount(0);
  await expect(plan.getByRole("button")).toHaveText(["Apply", "See changes", "No"]);
  // One plain card that names the Spaces (UX-SKILL-55).
  const spaces = rows.filter({ hasText: "New rules from your pages" });
  await expect(spaces).toContainText("writing, Wenlan and 18 more have 83 new rules.");
  await expect(spaces.getByRole("button", { name: "Accept all" })).toBeVisible();
  await spaces.getByRole("button", { name: "Go through them" }).click();
  const spaceTiles = spaces.locator(".skills-list-tiles > .skills-list-tile");
  await expect(spaceTiles).toHaveCount(20);
  await expect(spaceTiles.filter({ hasText: "writing" })).toContainText("18 rules from 2 pages");
  // Each Space shows its rules in view, with Accept and Skip only.
  await expect(spaceTiles.filter({ hasText: "writing" })).toContainText("Read it aloud once.");
  await expect(spaceTiles.filter({ hasText: "writing" }).getByRole("button")).toHaveText(["Accept", "Skip"]);
  const directory = page.getByTestId("section-list");
  const ruleTiles = directory.locator(".rules-tiles");
  await expect(ruleTiles.locator(".skills-list-tiles > .skills-list-tile")).toHaveCount(15);
  // The All chip carries the total when filter chips are shown; the title stays plain.
  const allRules = ruleTiles.getByRole("button", { name: /^All · \d+$/ });
  await expect(allRules).toHaveText("All · 88");
  await expect(directory.getByRole("heading", { level: 1 })).toHaveText("Rules");
  await expect(ruleTiles.locator("li", { has: page.getByRole("button", { name: /^Working together/ }) })).toHaveAttribute("data-reach", "shared");
  await expect(directory).not.toContainText("orca-cli");
  await plan.getByRole("button", { name: "Apply" }).click();
  await expect(rows).toHaveCount(3);
  expect(errors.pageErrors).toEqual([]);
});

test("UX-SKILL-42 the Skills page on a real-shape setup: skill rows, a new version updated in two presses, and the skills taken in", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  await openSetup(page, "ownerskills");
  const setup = await openSkills(page);
  const directory = page.getByTestId("section-list");
  const list = setup.getByRole("region", { name: "To review" });
  const rows = list.locator(".rules-need-row");
  await expect(rows.locator(".rules-need-title")).toHaveText([
    "Claude Code changed the skill Harness retro", "The command Standup is missing from Claude Code", "New skill: Ship", "3 skills have new versions",
  ]);
  await expect(setup.locator(".rules-setup-line-toggle")).toHaveCount(0);
  const ship = rows.filter({ hasText: "New skill: Ship" });
  await expect(ship).toContainText("Replaces Cursor’s own version of Ship");
  await expect(ship.getByRole("button", { name: "Leave it out" })).toBeEnabled();

  const updates = list.locator('[data-row="updates"]');
  await updates.getByRole("button", { name: "Review" }).click();
  const orca = updates.locator('[data-update="orca-cli"]');
  await orca.getByRole("button", { name: "Update orca-cli" }).click();
  await expect(orca).toContainText("Update orca-cli from v1.4.0 to v1.6.0 in 8 tools?");
  await orca.getByRole("button", { name: "Update orca-cli" }).click();
  await expect(updates.locator('[data-update="orca-cli"]')).toHaveCount(0);
  await expect(updates).toContainText("2 skills have new versions");
  await expect(updates.locator('[data-update="acpx"]').getByRole("button")).toHaveText(["Skip"]);

  const tiles = directory.getByRole("region", { name: "Skills" });
  const all = tiles.getByRole("button", { name: "All · 39" });
  await expect(all).toHaveAttribute("aria-pressed", "true");
  await expect(tiles.locator(".skills-list-tiles > .skills-list-tile")).toHaveCount(39);
  // A tile carries where the skill is held and opens as a tab, as a doc does.
  const orchestration = tiles.getByRole("button", { name: "Open orchestration" });
  await expect(orchestration.getByRole("img", { name: "Only in Codex" })).toBeVisible();
  const search = directory.getByRole("searchbox", { name: "Search skills" });
  await search.fill("orchestration");
  await orchestration.click();
  const opened = page.locator(".tile-tab");
  await expect(opened.getByRole("heading", { level: 1, name: "orchestration" })).toBeVisible();
  await expect(page.getByRole("tab", { name: "orchestration" })).toHaveAttribute("aria-selected", "true");
  await expect(opened).toContainText("Use when the work calls for orchestration.");
  await expect(opened).toContainText("Only in Codex");
  await expect(page.locator(".tile-panel, .skills-list-expanded")).toHaveCount(0);
  // Back returns to the list, as it was.
  await page.locator(".workspace-history-navigation").getByRole("button").first().click();
  await expect(orchestration).toBeVisible();
  await expect(orchestration).not.toHaveAttribute("aria-expanded", /.*/);
  // The search is as it was left.
  await expect(search).toHaveValue("orchestration");
  await search.fill("");

  await tiles.getByRole("button", { name: "Tools", exact: true }).click();
  const claude = tiles.getByRole("button", { name: /^Claude Code · \d+$/ });
  const claudeCount = Number((await claude.innerText()).match(/\d+$/)?.[0]);
  expect(claudeCount).toBeGreaterThan(0);
  await claude.click();
  await expect(claude).toHaveAttribute("aria-pressed", "true");
  await expect(tiles.locator(".skills-list-tiles > .skills-list-tile")).toHaveCount(claudeCount);
  await expect(tiles.getByRole("button", { name: "Open orchestration" })).toHaveCount(0);
  // One press gives the local skill to every tool and updates its tile in place.
  for (const name of ["last30days", "remotion-best-practices"]) {
    await tiles.getByRole("button", { name: `Use ${name} in all tools` }).click();
    await expect(directory.getByText(`${name} is now in every AI tool.`)).toBeVisible();
    await expect(tiles.locator("li", { has: page.getByRole("button", { name: `Open ${name}` }) })).toHaveAttribute("data-reach", "shared");
  }
  await tiles.getByRole("button", { name: "All tools", exact: true }).click();
  await expect(all).toHaveAttribute("aria-pressed", "true");
  await expect(tiles.locator(".skills-list-tiles > .skills-list-tile")).toHaveCount(39);
  await expect(tiles.getByRole("button", { name: "Open orca-cli" }).getByRole("img", { name: "Only in Claude Code and Codex" })).toBeVisible();

  await directory.getByRole("button", { name: "Open acpx" }).click();
  const acpx = page.locator(".tile-tab");
  await expect(acpx.getByRole("heading", { name: "acpx" })).toHaveCount(1);
  await expect(acpx.getByRole("listitem").first()).toContainText("Read what the person asked.");
  // Closing its tab shows the tab beside it, as closing a doc does.
  await page.getByRole("button", { name: "Close acpx" }).click();
  await expect(page.getByRole("tab", { name: "acpx" })).toHaveCount(0);
  await expect(acpx.getByRole("heading", { level: 1, name: "orchestration" })).toBeVisible();
  expect(errors.pageErrors).toEqual([]);
});

test("UX-SKILL-42 Rules says once that it waits on a skill answer and opens Skills", async ({ page }) => {
  const setup = await openSetup(page, "ownerwait");
  const line = setup.locator(".rules-need-skills");
  await expect(line).toContainText("Waiting on 1 skill answer");
  await line.getByRole("button", { name: "Open Skills" }).click();
  const tiles = page.getByTestId("section-list").getByRole("region", { name: "Skills" });
  await expect(tiles.getByRole("button", { name: "All · 39" })).toBeVisible();
  await expect(tiles.locator(".skills-list-tiles > .skills-list-tile")).toHaveCount(39);
});

test("UX-SKILL-19, UX-SKILL-22 with tool sync off, Rules offers only Bring in and Skills stays as it is", async ({ page }) => {
  const setup = await openSetup(page, "off");
  await expect(setup.getByRole("button", { name: "Bring in" })).toBeVisible();
  await expect(setup.locator(".rules-setup-line-toggle")).toHaveCount(0);
  await expect((await openSkills(page)).getByRole("button", { name: "Bring in" })).toHaveCount(0);
});

test("UX-HOME-8 a refresh keeps Rules, Skills and an open skill instead of going to Docs", async ({ page }) => {
  const errors = collectBrowserErrors(page);
  await installTauriMock(page, { locale: "en", rawActions: [], rulesSetup: "ownerskills" });
  await page.goto("/");
  await openSection(page, "rules");
  await page.reload();
  await expect(sectionList(page, "rules")).toBeVisible();
  await expect(sectionList(page, "docs")).toHaveCount(0);

  const skills = await openSection(page, "skills");
  await page.reload();
  await expect(sectionList(page, "skills")).toBeVisible();

  const tile = skills.locator(".skills-list-tile[data-skill] .skills-tile-button").first();
  const name = (await tile.locator(".skills-tile-title").innerText()).trim();
  await tile.click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
  await page.reload();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
  expect(errors.pageErrors).toEqual([]);
});
