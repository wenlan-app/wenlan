// SPDX-License-Identifier: Apache-2.0
// The account's real Worker and database, with a stand-in for GitHub.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join, resolve } from 'node:path';
import { after, before, beforeEach, test } from 'node:test';
import { fileURLToPath } from 'node:url';

if (!process.env.WENLAN_RELAY_TOOLCHAIN) throw new Error('WENLAN_RELAY_TOOLCHAIN required');
const requireTool = createRequire(join(resolve(process.env.WENLAN_RELAY_TOOLCHAIN), 'package.json'));
const { Miniflare } = requireTool('miniflare');
const { build } = requireTool('esbuild');
const at = path => fileURLToPath(new URL(`../${path}`, import.meta.url));

const APP = 'Iv1.synthetic';
const APP_SECRET = 'synthetic-app-secret';
const ALEX = { id: 1, login: 'alex' };
const SAM = { id: 2, login: 'sam' };
const ALEX_TOKEN = 'ghu_alex';
const LAPTOP = 'a'.repeat(32);
const DESKTOP = 'b'.repeat(32);

let runtime;
let database;
/** What the stand-in answers for each token; one of another app has no line. */
let github;
let asked;

before(async () => {
  const bundle = await build({ entryPoints: [at('src/account/worker.ts')], bundle: true, write: false,
    format: 'esm', platform: 'browser', target: 'es2022' });
  assert(!bundle.outputFiles[0].text.includes('RelayAuthority'), 'the relay is not part of it');
  runtime = new Miniflare({ modules: true, script: bundle.outputFiles[0].text,
    compatibilityDate: '2026-09-08', compatibilityFlags: ['enable_request_signal'],
    host: '127.0.0.1', port: 0, d1Databases: ['ACCOUNTS'],
    ratelimits: { CALLS: { namespace_id: '1001', simple: { limit: 60, period: 60 } },
      SIGN_INS: { namespace_id: '1002', simple: { limit: 10, period: 60 } } },
    bindings: { GITHUB_CLIENT_ID: APP, GITHUB_CLIENT_SECRET: APP_SECRET },
    outboundService: async request => {
      asked.push(request.url);
      assert.equal(request.url, `https://api.github.com/applications/${APP}/token`);
      assert.equal(request.headers.get('authorization'), `Basic ${btoa(`${APP}:${APP_SECRET}`)}`);
      const { access_token: token } = await request.json();
      const answer = github[token];
      if (typeof answer === 'number') return new Response('{}', { status: answer });
      return answer ? Response.json(answer) : new Response('{}', { status: 404 });
    } });
  database = await runtime.getD1Database('ACCOUNTS');
  for (const file of readdirSync(at('migrations/account')).sort()) {
    const sql = readFileSync(at(`migrations/account/${file}`), 'utf8').replace(/--.*$/gm, '');
    for (const statement of sql.split(';').filter(part => part.trim())) await database.prepare(statement).run();
  }
});
after(() => runtime?.dispose());
beforeEach(async () => {
  await database.prepare('DELETE FROM accounts').run();
  await database.prepare('DELETE FROM ended').run();
  asked = [];
  github = { [ALEX_TOKEN]: { app: { client_id: APP }, user: ALEX }, ghu_sam: { app: { client_id: APP }, user: SAM } };
});

let calls = 0;
async function call(method, path, { session, body, headers = {}, from } = {}) {
  const response = await runtime.dispatchFetch(`https://account.example/v1/${path}`, { method,
    // An address of its own, so that no test reaches the limit by accident.
    headers: { 'cf-connecting-ip': from ?? `test-${calls++}`,
      ...(session ? { authorization: `Bearer ${session}` } : {}),
      ...(body ? { 'content-type': 'application/json' } : {}), ...headers },
    ...(body ? { body: JSON.stringify(body) } : {}) });
  assert.equal(response.headers.get('cache-control'), 'no-store');
  const text = await response.text();
  return { status: response.status, ...(text ? JSON.parse(text) : {}) };
}
const signIn = (token = ALEX_TOKEN, device_id = LAPTOP, device_name = 'MacBook') =>
  call('POST', 'sign-in', { body: { provider: 'github', token, device_id, device_name } });
const names = account => account.computers.map(computer => computer.name);

test('signing in on a second computer finds the same account and its library', async () => {
  const laptop = await signIn();
  assert.equal(laptop.status, 200);
  assert.deepEqual(laptop.account.sign_ins, [{ provider: 'github', login: 'alex' }]);
  assert.equal(laptop.account.library, null);
  const put = await call('PUT', 'library', { session: laptop.session, body: { library: 'github:alex/wenlan' } });
  assert.equal(put.library, 'github:alex/wenlan');

  // Another name on GitHub since then is still the same person.
  github.ghu_alex.user = { ...ALEX, login: 'alexandra' };
  const desktop = await signIn(ALEX_TOKEN, DESKTOP, 'Windows PC');
  assert.equal(desktop.account.library, 'github:alex/wenlan');
  assert.deepEqual(desktop.account.sign_ins, [{ provider: 'github', login: 'alexandra' }]);
  assert.deepEqual(desktop.account.computers.map(({ name, here }) => [name, here]),
    [['MacBook', false], ['Windows PC', true]]);
  const other = await signIn('ghu_sam');
  assert.equal(other.account.library, null);
  assert.deepEqual(names(other.account), ['MacBook']);
});

test('a longer kind of GitHub token signs in too', async () => {
  // GitHub made its server tokens a dotted one in 2026, and names these next.
  const token = `ghu_1_${'a'.repeat(300)}.${'b-c'.repeat(100)}.d`;
  github[token] = github[ALEX_TOKEN];
  assert.equal((await signIn(token)).status, 200);
});

test('two computers signing in at once make one account', async () => {
  await Promise.all(['c', 'd', 'e'].map(letter => signIn(ALEX_TOKEN, letter.repeat(32), letter)));
  const { account } = await signIn();
  assert.deepEqual(names(account), ['MacBook', 'c', 'd', 'e']);
  assert.equal((await database.prepare('SELECT COUNT(*) AS n FROM accounts').first()).n, 1);
});

test('the same computer signing in again is one computer, and its old session ends', async () => {
  const first = await signIn();
  const second = await signIn();
  assert.deepEqual(names(second.account), ['MacBook']);
  assert.deepEqual(await call('GET', 'account', { session: first.session }), { status: 401, error: 'signed_out' });
  assert.equal((await call('GET', 'account', { session: second.session })).status, 200);
});

test('a token GitHub does not know as made for Wenlan opens nothing', async () => {
  assert.deepEqual(await signIn('ghu_of_another_app'), { status: 401, error: 'not_accepted' });
  github.ghu_wrong = { app: { client_id: 'Iv1.other' }, user: ALEX };
  github.ghu_nobody = { app: { client_id: APP }, user: null };
  github.ghu_down = 502;
  for (const token of ['ghu_wrong', 'ghu_nobody', 'ghu_down']) {
    assert.deepEqual(await signIn(token), { status: 503, error: 'provider_away' }, token);
  }
  assert.equal((await database.prepare('SELECT COUNT(*) AS n FROM accounts').first()).n, 0);
});

test('neither the session nor the token is kept', async () => {
  const { session } = await signIn();
  await signIn(ALEX_TOKEN, DESKTOP);
  await call('DELETE', `devices/${DESKTOP}`, { session });
  const kept = [];
  for (const table of ['accounts', 'identities', 'devices', 'ended']) {
    kept.push(...(await database.prepare(`SELECT * FROM ${table}`).all()).results);
  }
  assert.equal(kept.length, 4);
  assert(!JSON.stringify(kept).includes(session));
  assert(!JSON.stringify(kept).includes(ALEX_TOKEN));
});

test('a removed computer is told so, and nobody removes another person\'s', async () => {
  const laptop = await signIn();
  const desktop = await signIn(ALEX_TOKEN, DESKTOP, 'Windows PC');
  const sam = await signIn('ghu_sam', 'f'.repeat(32));
  assert.equal((await call('DELETE', `devices/${DESKTOP}`, { session: sam.session })).status, 404);
  const left = await call('DELETE', `devices/${DESKTOP}`, { session: laptop.session });
  assert.deepEqual(names(left), ['MacBook']);
  assert.deepEqual(await call('GET', 'account', { session: desktop.session }), { status: 401, error: 'removed' });
  await database.prepare('UPDATE ended SET at = ?').bind(Date.now() - 181 * 86_400_000).run();
  assert.equal((await signIn(ALEX_TOKEN, DESKTOP, 'Windows PC')).status, 200, 'and may sign in again');
  assert.equal((await database.prepare('SELECT COUNT(*) AS n FROM ended').first()).n, 0);
  assert.equal((await call('POST', 'sign-out', { session: laptop.session })).status, 204);
  assert.deepEqual(await call('GET', 'account', { session: laptop.session }), { status: 401, error: 'signed_out' });
  assert.equal((await call('GET', 'account', { session: sam.session })).status, 200);
});

test('a session ends after 180 days without use, and use keeps it', async () => {
  const { session } = await signIn();
  const seen = days => database.prepare('UPDATE devices SET seen_at = ?').bind(Date.now() - days * 86_400_000).run();
  await seen(179);
  assert.equal((await call('GET', 'account', { session })).status, 200);
  const { seen_at } = await database.prepare('SELECT seen_at FROM devices').first();
  assert(seen_at > Date.now() - 60_000);
  await seen(181);
  assert.deepEqual(await call('GET', 'account', { session }), { status: 401, error: 'signed_out' });
  assert.deepEqual(names((await signIn(ALEX_TOKEN, DESKTOP, 'Windows PC')).account), ['Windows PC']);
});

test('a sign-in belongs to one account, and the last one stays', async () => {
  const alex = await signIn();
  await signIn('ghu_sam', DESKTOP);
  const add = token => call('POST', 'identities', { session: alex.session, body: { provider: 'github', token } });
  assert.deepEqual(await add('ghu_sam'), { status: 409, error: 'in_use' });
  assert.equal((await add(ALEX_TOKEN)).status, 200, 'asking twice is fine');
  github.ghu_alex2 = { app: { client_id: APP }, user: { id: 3, login: 'alex-work' } };
  assert.equal((await add('ghu_alex2')).status, 409, 'one of each kind');
  assert.deepEqual(await call('DELETE', 'identities/github', { session: alex.session }),
    { status: 409, error: 'last_sign_in' });

  // As once Google is there.
  await database.prepare(`INSERT INTO identities SELECT 'google', '9', account_id, 'alex@example.com'
    FROM identities WHERE subject = '1'`).run();
  const left = await call('DELETE', 'identities/github', { session: alex.session });
  assert.deepEqual(left.sign_ins, [{ provider: 'google', login: 'alex@example.com' }]);
});

test('deleting the account leaves nothing, and every computer is told', async () => {
  const alex = await signIn();
  const desktop = await signIn(ALEX_TOKEN, DESKTOP);
  const sam = await signIn('ghu_sam');
  assert.equal((await call('DELETE', 'account', { session: alex.session })).status, 204);
  for (const { session } of [alex, desktop]) {
    assert.deepEqual(await call('GET', 'account', { session }), { status: 401, error: 'removed' });
  }
  for (const table of ['accounts', 'identities', 'devices']) {
    assert.equal((await database.prepare(`SELECT COUNT(*) AS n FROM ${table}`).first()).n, 1, table);
  }
  assert.equal((await call('GET', 'account', { session: sam.session })).status, 200);
});

test('anything else is refused before GitHub is asked', async () => {
  const { session } = await signIn();
  asked = [];
  const body = { provider: 'github', token: ALEX_TOKEN, device_id: LAPTOP, device_name: 'MacBook' };
  for (const wrong of [{ provider: 'gitlab' }, { token: 'ghu_two words' }, { token: 'gho_other' }, { token: `ghu_${'x'.repeat(4097)}` },
    { device_id: 'short' }, { device_name: ' \u0007 ' }, { device_name: 7 }]) {
    assert.equal((await call('POST', 'sign-in', { body: { ...body, ...wrong } })).status, 400, JSON.stringify(wrong));
  }
  assert.equal((await call('POST', 'sign-in', { body: { ...body, token: 'x'.repeat(9000) } })).status, 413);
  for (const headers of [{ origin: 'https://evil.example' }, { cookie: 'a=b' }]) {
    assert.equal((await call('POST', 'sign-in', { body, headers })).status, 403);
    assert.equal((await call('GET', 'account', { session, headers })).status, 403);
  }
  for (const library of ['https://example.com', 'github:alex', 'github:../wenlan/x', 7]) {
    assert.equal((await call('PUT', 'library', { session, body: { library } })).status, 400, String(library));
  }
  for (const wrong of [undefined, 'short', '0'.repeat(64)]) {
    assert.equal((await call('GET', 'account', { session: wrong })).status, 401);
  }
  assert.equal((await call('GET', 'devices/x', { session })).status, 404);
  assert.deepEqual(asked, []);
});

test('one address that asks without end is told to wait', async () => {
  const answers = [];
  for (let i = 0; i < 70; i++) answers.push((await call('GET', 'account', { from: 'one-address' })).status);
  assert(answers.includes(429));
  assert.equal((await call('GET', 'account')).status, 401);
});

test('GitHub is asked only a few times a minute for one line, whatever address it uses', async () => {
  const body = { provider: 'github', token: ALEX_TOKEN, device_id: LAPTOP, device_name: 'MacBook' };
  asked = [];
  const answers = [];
  for (let i = 0; i < 25; i++) {
    const from = i % 2 ? `2001:db8:0:7::${i.toString(16)}` : `2001:0db8:0000:0007:0:0:1:${i.toString(16)}`;
    answers.push((await call('POST', 'sign-in', { body, from })).status);
  }
  assert(answers.includes(429));
  // The limit is counted for a clock minute, which can turn meanwhile.
  assert(asked.length <= 20, `${asked.length}`);
  assert.equal((await call('POST', 'sign-in', { body, from: '2001:db8:0:8::1' })).status, 200);
});
