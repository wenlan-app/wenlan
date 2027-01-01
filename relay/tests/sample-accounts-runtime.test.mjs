// SPDX-License-Identifier: Apache-2.0
import assert from 'node:assert/strict';
import test from 'node:test';
import { createSampleRuntime, beginSampleAuthorization, sampleOrigin as origin } from './fixtures/sample-runtime.mjs';
import { prepareNewDeviceSampleAccount } from '../src/sample-account.ts';

/** Two directories, two logins, through the production Worker: each password
 * opens only its own account, an expired login takes nobody else down, and
 * the relay host's page says what a login prepared to write gets there,
 * whoever is asking: the directory's narrower wording lives on its own
 * host (muse-surface-runtime). */
test('each reviewer login opens only its own account', { timeout: 30_000 }, async () => {
  let second;
  const f = await createSampleRuntime(async (account, device) => {
    second = await prepareNewDeviceSampleAccount(device,
      { username: 'muse-review', resource: `${origin}/mcp`, space: account.space, access: 'write' });
    assert.ok(second);
    return JSON.stringify([{ ...account, username: 'old-review', access: 'write', expiresAt: 1 },
      { ...account, access: 'write' }, second.account]);
  });
  try {
    const a = await beginSampleAuthorization(f, 'https://agent.meta.ai/api/hatch/oauth/callback');
    const headers = { cookie: a.cookie, origin, 'sec-fetch-site': 'same-origin' };
    const page = await f.request('/pairing/sample', { headers: { cookie: a.cookie } });
    assert.equal(page.status, 200, 'an expired login does not hide the live ones');
    const html = await page.text();
    assert.match(html, /save, change and delete things in it/);
    assert.doesNotMatch(html, /Muse connections cannot/);
    for (const secret of [f.issued.password, second.password, second.account.passwordHash]) {
      assert(!html.includes(secret));
    }
    const login = (username, password) => ({ username, password, approved: true,
      clientId: a.client.client_id, resource: `${origin}/mcp`, space: f.candidate.space, access: 'write' });
    let peer = 1;
    for (const [username, password] of [['muse-review', f.issued.password],
      ['reviewer', second.password], ['old-review', f.issued.password],
      ['nobody', second.password]]) {
      const response = await f.post('/pairing/sample', login(username, password),
        { ...headers, 'cf-connecting-ip': `192.0.2.${peer++}` });
      assert.equal(response.status, 401, username);
      assert.deepEqual(await response.json(), { error: 'Sample account sign-in rejected' });
    }
    const completed = await f.post('/pairing/sample', login('muse-review', second.password), headers);
    assert.equal(completed.status, 200, await completed.clone().text());
    assert.equal(new URL((await completed.json()).redirectTo).origin, 'https://agent.meta.ai');
  } finally { await f.runtime.dispose(); }
});
