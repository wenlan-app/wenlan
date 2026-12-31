// SPDX-License-Identifier: Apache-2.0
import assert from 'node:assert/strict';
import test from 'node:test';
import { createHash, randomBytes } from 'node:crypto';
import { createSampleRuntime, beginSampleAuthorization, sampleOrigin as origin, museSampleOrigin as muse } from './fixtures/sample-runtime.mjs';
import { prepareNewDeviceSampleAccount } from '../src/sample-account.ts';

const READS = ['brief', 'recall', 'get_page_sources', 'read_space_rules', 'list_pages', 'read_page'];
const WRITES = ['report_space_rule_use', 'capture', 'write_page', 'rename_page', 'forget',
  'delete_page', 'update_brief', 'handoff'];
// The owner's personal rules, skills and "About you" page, and the card.
const OWNER = ['about_you', 'read_personal_rules', 'propose_personal_rules', 'read_skill',
  'save_skill', 'withdraw_skill', 'ask_to_sync_rules', 'answer_rule_plan', 'card_click', 'card_undo'];
const MUSE_CALLBACK = 'https://agent.meta.ai/api/hatch/oauth/callback';

/** One Worker, one device, both hosts. A login is configured only for the
 * hosts a test names, and every request the device was sent is recorded. */
async function runtime({ access = 'write', doors = ['muse'], surfaces = ['muse-directory-readonly-v1', 'muse-directory-readwrite-v1'], bindings } = {}) {
  const sent = [];
  const logins = {};
  let sessions = 0;
  const f = await createSampleRuntime(async (account, device) => {
    const configured = {};
    const shaped = issued => access === 'write' ? { ...issued.account, access } : issued.account;
    if (doors.includes('owner')) {
      logins.owner = { username: account.username, password: null };
      configured.SAMPLE_ACCOUNT = JSON.stringify(shaped({ account }));
    }
    if (doors.includes('muse')) {
      const issued = await prepareNewDeviceSampleAccount(device,
        { username: 'muse-reviewer', resource: `${muse}/mcp`, space: account.space });
      assert.ok(issued);
      logins.muse = { username: issued.account.username, password: issued.password };
      configured.MUSE_SAMPLE_ACCOUNT = JSON.stringify(shaped(issued));
    }
    return configured;
  }, async (request, candidate) => {
    const url = new URL(request.url);
    if (!request.headers.has('authorization')) return new Response(null, { status: 401 });
    if (url.pathname === '/connector-info') return Response.json({ contract_version: 1,
      server: 'wenlan-mcp', tool_profile: 'query-only', authentication: 'bearer', space: candidate.space,
      ...(surfaces ? { surfaces } : {}) });
    sent.push({ app: request.headers.get('x-wenlan-app'), access: request.headers.get('x-wenlan-access'),
      surface: request.headers.get('x-wenlan-surface') });
    // A fresh backend session per handshake: the relay rightly refuses a
    // second grant joining the first one's local session.
    const fresh = request.headers.get('mcp-session-id') ? {} : { 'mcp-session-id': `synthetic-session-${++sessions}` };
    return Response.json({ jsonrpc: '2.0', id: 1, result: { synthetic: true } }, { headers: fresh });
  }, { space: '*', muse: true, bindings });
  if (logins.owner) logins.owner.password = f.issued.password;
  return { f, sent, logins };
}

/** Starts an authorization on one host for a client registered anywhere. */
async function start(f, door, client, redirectUri = MUSE_CALLBACK) {
  const verifier = randomBytes(32).toString('base64url');
  const query = new URLSearchParams({ response_type: 'code', client_id: client.client_id,
    redirect_uri: redirectUri, resource: `${door}/mcp`, scope: 'wenlan:query',
    code_challenge_method: 'S256', code_challenge: createHash('sha256').update(verifier).digest('base64url') });
  const authorization = await f.at(door).request(`/authorize?${query}`);
  assert.equal(authorization.status, 303, await authorization.clone().text());
  return { client, verifier, redirectUri, cookie: authorization.headers.get('set-cookie').split(';')[0] };
}

/** Signs a sample login in on one host, through the production Worker. */
async function connect(f, door, login, access = 'write', client = null) {
  const at = f.at(door);
  const a = client ? await start(f, door, client) : await beginSampleAuthorization(f, MUSE_CALLBACK, door);
  // The sign-in page says what this host gives: the directory names the
  // fourteen's reach and the owner layer it never opens.
  const page = await (await at.request('/pairing/sample', { headers: { cookie: a.cookie } })).text();
  if (door === muse && access === 'write') {
    assert.match(page, /save, change and delete memories, pages and Briefs in it/);
    assert.match(page, /Muse connections cannot read or change personal rules and skills/);
  }
  if (door !== muse) assert.doesNotMatch(page, /Muse connections cannot/);
  const completed = await at.post('/pairing/sample', { username: login.username,
    password: login.password, approved: true, clientId: a.client.client_id,
    resource: `${door}/mcp`, space: f.candidate.space, access },
  { cookie: a.cookie, origin: door, 'sec-fetch-site': 'same-origin' });
  assert.equal(completed.status, 200, await completed.clone().text());
  const callback = new URL((await completed.json()).redirectTo);
  const exchanged = await at.request('/oauth/token', { method: 'POST',
    headers: { 'content-type': 'application/x-www-form-urlencoded' },
    body: new URLSearchParams({ grant_type: 'authorization_code', code: callback.searchParams.get('code'),
      code_verifier: a.verifier, client_id: a.client.client_id, redirect_uri: a.redirectUri,
      resource: `${door}/mcp` }).toString() });
  assert.equal(exchanged.status, 200, await exchanged.clone().text());
  const tokens = await exchanged.json();
  const auth = { authorization: `Bearer ${tokens.access_token}` };
  const initialized = await at.post('/mcp', { jsonrpc: '2.0', id: 1, method: 'initialize' }, auth);
  if (initialized.status !== 200) return { tokens, client: a.client, initialized, auth };
  await initialized.arrayBuffer();
  const session = { ...auth, 'mcp-session-id': initialized.headers.get('mcp-session-id') };
  const call = (name, args = {}) => at.post('/mcp', { jsonrpc: '2.0', id: 2, method: 'tools/call',
    params: { name, arguments: args } }, session);
  return { tokens, client: a.client, call, auth };
}

test('the directory host gets the fourteen on a whole library, and nothing of the owner\'s', { timeout: 60_000 }, async () => {
  const challenge = 'c3'.repeat(32);
  const { f, sent, logins } = await runtime({
    bindings: { MUSE_CHALLENGE: `${challenge}:${Date.now() + 24 * 60 * 60 * 1000}` } });
  try {
    // Its own discovery, naming itself; the relay host still names itself.
    for (const door of [muse, origin]) {
      const metadata = await (await f.at(door).request('/.well-known/oauth-protected-resource/mcp')).json();
      assert.equal(metadata.resource, `${door}/mcp`, door);
      assert.deepEqual(metadata.authorization_servers, [door], door);
      const server = await (await f.at(door).request('/.well-known/oauth-authorization-server')).json();
      assert.equal(server.issuer, door, door);
      assert.equal(server.registration_endpoint, `${door}/oauth/register`, door);
    }
    // The desktop API does not exist on the directory host, and Muse's
    // ownership challenge is answered there and nowhere else.
    for (const path of ['/devices', '/devices/reverse/connect', '/grants', '/pairings/lookup', '/devices/extend-sample']) {
      assert.equal((await f.at(muse).request(path)).status, 404, path);
    }
    const answered = await f.at(muse).request(`/.well-known/muse-challenge/${challenge}`);
    assert.equal(answered.status, 200);
    assert.equal(await answered.text(), `muse-challenge=${challenge}`);
    assert.equal((await f.request(`/.well-known/muse-challenge/${challenge}`)).status, 404, 'not the relay host');
    // A directory login is no login on the relay host.
    assert.equal((await f.request('/pairing/sample')).status, 404);

    const { tokens, call } = await connect(f, muse, logins.muse);
    assert.equal(tokens.scope, 'wenlan:query wenlan:write');
    for (const name of [...READS, ...WRITES]) {
      assert.equal((await call(name)).status, 200, name);
    }
    // The person chose the whole library in the app, so a Space may be
    // named; the tools are what is capped, not the Space.
    assert.equal((await call('recall', { space: 'personal' })).status, 200);
    // Every forwarded request carried the directory surface and the
    // consented write access, and named no app.
    assert.ok(sent.length >= 15);
    assert.deepEqual([...new Set(sent.map(entry => JSON.stringify(entry)))],
      [JSON.stringify({ app: null, access: 'write', surface: 'muse-directory' })]);
    const calls = f.backendCalls();
    for (const name of OWNER) {
      assert.equal((await call(name)).status, 403, name);
    }
    assert.equal(f.backendCalls(), calls, 'a refused call never reaches the device');
    // A directory testing every tool, again and again, is not stopped at a
    // person's sixty writes an hour inside a made-up library.
    for (let n = 0; n < 65; n++) {
      const response = await call(n % 2 ? 'capture' : 'forget');
      assert.equal(response.status, 200, `sample write ${n + 1}`);
      await response.arrayBuffer();
    }
    assert.equal((await call('read_page')).status, 200);
  } finally { await f.runtime.dispose(); }
});

test('a directory search-only login reads six tools and writes none', { timeout: 60_000 }, async () => {
  const { f, sent, logins } = await runtime({ access: 'query' });
  try {
    const { tokens, call } = await connect(f, muse, logins.muse, 'query');
    assert.equal(tokens.scope, 'wenlan:query');
    for (const name of READS) {
      assert.equal((await call(name)).status, 200, name);
    }
    assert.deepEqual([...new Set(sent.map(entry => JSON.stringify(entry)))],
      [JSON.stringify({ app: null, access: null, surface: 'muse-directory' })]);
    const calls = f.backendCalls();
    for (const name of [...WRITES, ...OWNER]) {
      assert.equal((await call(name)).status, 403, name);
    }
    assert.equal(f.backendCalls(), calls, 'a refused call never reaches the device');
  } finally { await f.runtime.dispose(); }
});

test('an older desktop naming no directory surface never gets that handshake, and still serves its owner', { timeout: 60_000 }, async () => {
  // No surfaces field at all, as every build before the directory answers
  // /connector-info. Sign-in still works; the first directory request is
  // refused before the device can list the owner's tools or instructions.
  const { f, sent, logins } = await runtime({ doors: ['muse', 'owner'], surfaces: null });
  try {
    const { initialized } = await connect(f, muse, logins.muse);
    assert.equal(initialized.status, 503);
    assert.match((await initialized.json()).error, /too old to serve Muse/);
    assert.deepEqual(sent, [], 'nothing was forwarded to the device');
    const own = await connect(f, origin, logins.owner);
    assert.equal((await own.call('read_personal_rules')).status, 200, 'no version floor for the relay host');
  } finally { await f.runtime.dispose(); }
});

test('the person\'s own Muse connection is untouched, same client and all, and no token crosses', { timeout: 60_000 }, async () => {
  const { f, sent, logins } = await runtime({ doors: ['muse', 'owner'] });
  try {
    // Muse on the relay host, whole library, write: everything consented
    // to. The card button stays ChatGPT's, as before the directory existed.
    const own = await connect(f, origin, logins.owner);
    for (const name of [...READS, ...WRITES, ...OWNER.slice(0, 7)]) {
      assert.equal((await own.call(name)).status, 200, name);
    }
    assert.equal((await own.call('answer_rule_plan')).status, 403, 'the card button is still ChatGPT\'s');
    assert.deepEqual([...new Set(sent.map(entry => JSON.stringify(entry)))],
      [JSON.stringify({ app: 'Muse', access: 'write', surface: null })],
      'named Muse as always, and no surface note the local side could read as a boundary');

    // The very same registration, approved on the directory host too:
    // approving it replaces neither consent, and it is capped there.
    const directory = await connect(f, muse, logins.muse, 'write', own.client);
    for (const name of [...READS, ...WRITES]) {
      assert.equal((await directory.call(name)).status, 200, name);
    }
    for (const name of OWNER) {
      assert.equal((await directory.call(name)).status, 403, name);
    }
    assert.equal((await own.call('read_skill')).status, 200, 'the own connection survived the directory approval');

    // Tokens are bound to their host's resource exactly, both ways, and a
    // directory refresh token buys nothing on the relay host.
    for (const [door, auth] of [[muse, own.auth], [origin, directory.auth]]) {
      const refused = await f.at(door).post('/mcp', { jsonrpc: '2.0', id: 1, method: 'initialize' }, auth);
      assert.equal(refused.status, 401, door);
      assert.match(refused.headers.get('www-authenticate') ?? '', new RegExp(door.replaceAll('.', '\\.')));
    }
    const refreshed = await f.request('/oauth/token', { method: 'POST',
      headers: { 'content-type': 'application/x-www-form-urlencoded' },
      body: new URLSearchParams({ grant_type: 'refresh_token', refresh_token: directory.tokens.refresh_token,
        client_id: own.client.client_id }).toString() });
    assert.notEqual(refreshed.status, 200, 'a directory refresh token on the relay host');
    // An unconfigured host is not a request target at all.
    assert.equal((await f.runtime.dispatchFetch('https://other.example/mcp')).status, 400);
  } finally { await f.runtime.dispose(); }
});

test('a real desktop approves a directory pairing through the relay host alone', { timeout: 60_000 }, async () => {
  const { f, sent } = await runtime({ doors: [] });
  try {
    const a = await beginSampleAuthorization(f, MUSE_CALLBACK, muse);
    const pairingId = a.cookie.split('=')[1].split('.')[0];
    const native = { authorization: `Bearer ${f.device.managementToken}`, 'x-wenlan-device-id': f.device.id };
    // The app looks the request up and approves it where it always talks,
    // naming the directory resource it was shown.
    const view = await (await f.request(`/pairings/${pairingId}`, { headers: native })).json();
    assert.equal(view.resource, `${muse}/mcp`);
    const approval = await f.post(`/pairings/${pairingId}/approve`,
      { approved: true, clientId: a.client.client_id, resource: `${muse}/mcp`, space: '*', access: 'write' }, native);
    assert.equal(approval.status, 200, await approval.clone().text());
    const at = f.at(muse);
    const completed = await at.post('/pairing/complete', {}, { cookie: a.cookie, origin: muse });
    assert.equal(completed.status, 200, await completed.clone().text());
    const code = new URL((await completed.json()).redirectTo).searchParams.get('code');
    const tokens = await (await at.request('/oauth/token', { method: 'POST',
      headers: { 'content-type': 'application/x-www-form-urlencoded' },
      body: new URLSearchParams({ grant_type: 'authorization_code', code, code_verifier: a.verifier,
        client_id: a.client.client_id, redirect_uri: a.redirectUri, resource: `${muse}/mcp` }).toString() })).json();
    const auth = { authorization: `Bearer ${tokens.access_token}` };
    const initialized = await at.post('/mcp', { jsonrpc: '2.0', id: 1, method: 'initialize' }, auth);
    assert.equal(initialized.status, 200);
    const session = { ...auth, 'mcp-session-id': initialized.headers.get('mcp-session-id') };
    const call = name => at.post('/mcp', { jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name, arguments: {} } }, session);
    assert.equal((await call('capture')).status, 200);
    assert.equal((await call('read_personal_rules')).status, 403);
    assert.deepEqual([...new Set(sent.map(entry => entry.surface))], ['muse-directory']);
    // A person's device keeps the person's write budget, directory or not:
    // sixty an hour, so the sixty-first write is refused.
    let refused = 0;
    for (let n = 0; n < 62; n++) if ((await call('capture')).status === 429) refused++;
    assert.ok(refused > 0, 'no sample login, no larger budget');
  } finally { await f.runtime.dispose(); }
});
