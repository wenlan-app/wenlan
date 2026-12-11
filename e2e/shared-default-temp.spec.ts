import { test, expect } from '@playwright/test';
import { installTauriMock } from './tauriMock';
import { openSection } from './helpers/wikiWorkspace';

test('kept skill share, isolated fixture', async ({ page }) => {
  await installTauriMock(page, { locale: 'en', rawActions: [], rulesSetup: 'ownerskills' });
  await page.addInitScript(() => {
    const original = window.__TAURI_INTERNALS__!.invoke;
    let kept = true;
    window.__TAURI_INTERNALS__!.invoke = async (command, args) => {
      if (command === 'rules_setup_share_skill') { kept = false; (window as any).__shared = args; return { name: 'hooks-setup', tools: ['kimi_code', 'codexcli'] }; }
      const value: any = await original(command, args);
      if (command === 'rules_setup_held_skills') return { ...value, skills: value.skills.map((s: any) => s.name === 'hooks-setup' ? { ...s, delivered: kept ? ['kimi_code'] : ['kimi_code', 'codexcli'], shared: !kept, onlyToolId: kept ? 'kimi_code' : undefined, onlyTool: 'Kimi Code', reason: kept ? 'Kept in Kimi Code by your choice.' : undefined } : s) };
      return value;
    };
  });
  await page.goto('/');
  const directory = await openSection(page, 'skills');
  const tile = directory.locator('li[data-skill="hooks-setup"]');
  await expect(tile).toContainText('Kimi Code');
  await expect(tile.getByRole('button', { name: 'Use hooks-setup in all tools' })).toBeVisible();
  await page.screenshot({ path: '/private/tmp/wenlan-kept-before.png', fullPage: true });
  await tile.getByRole('button', { name: 'Use hooks-setup in all tools' }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__shared)).toEqual({ name: 'hooks-setup' });
  await page.screenshot({ path: '/private/tmp/wenlan-kept-after.png', fullPage: true });
});
