// SPDX-License-Identifier: Apache-2.0
// While the device is away, a grant that has seen an online handshake gets a
// relay-held session instead of a failed `initialize` (which AI tools show
// as "reconnect"). All fixtures synthetic.
import assert from 'node:assert/strict';
import test from 'node:test';
import { forwardSessionQuery, type SessionIdentity, type SessionRecord } from '../src/sessions.ts';
import { MUSE_READONLY_SURFACE, MUSE_READWRITE_SURFACE, TOOL_UNAVAILABLE_TEXT, type ConnectorRoute, type QueryGrant } from '../src/proxy.ts';
import { OFFLINE_INSTRUCTIONS_TEXT, readSnapshot, snapshotKey, type OfflineSnapshot } from '../src/offline-sessions.ts';
import { hashSecret } from '../src/secrets.ts';
import { MemoryStore } from './fixtures/memory-store.ts';

const publicOrigin = 'https://relay.example';
const identity: SessionIdentity = { grantId: 'grant-a', clientId: 'client-a' };
const grant: QueryGrant = { subject: 'alice', connectorId: 'alice-device', space: 'shared',
  generation: 1, scopes: ['wenlan:query'], expiresAt: Date.now() + 60_000 };
const route: ConnectorRoute = { id: 'alice-device', subject: 'alice', space: 'shared', generation: 1,
  enabled: true, expiresAt: Date.now() + 120_000,
  tunnelOrigin: 'https://alice.trycloudflare.com', backendToken: 'a'.repeat(43) };
const INIT_RESULT = { protocolVersion: '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'wenlan-mcp', version: '1' } };
const TOOLS_RESULT = { tools: [{ name: 'recall', description: 'Search', inputSchema: { type: 'object' } }] };

const post = (body: unknown, session?: string) => new Request(`${publicOrigin}/mcp`, { method: 'POST',
  headers: { 'content-type': 'application/json', ...(session ? { 'mcp-session-id': session } : {}) },
  body: JSON.stringify(body) });
const initRpc = (id: number, protocolVersion = '2025-06-18') =>
  ({ jsonrpc: '2.0', id, method: 'initialize', params: { protocolVersion, capabilities: {}, clientInfo: { name: 'c', version: '1' } } });
/** Snapshot saves are not awaited by the reply; let them land. */
const settle = async (store: MemoryStore, until?: () => boolean) => {
  for (let i = 0; i < 200; i++) {
    await new Promise(resolve => setTimeout(resolve, 5));
    await store.queue;
    if (!until || until()) return;
  }
};
const offlineFetch = (async () => { throw new Error('connect ECONNREFUSED'); }) as typeof fetch;

/** Online backend: SSE for initialize (as wenlan-mcp serve answers), JSON for the rest. */
const onlineFetch = (async (_url: unknown, init?: RequestInit) => {
  const rpc = JSON.parse(new TextDecoder().decode(init!.body as Uint8Array));
  if (rpc.method === 'initialize') {
    return new Response(`: keepalive\n\nevent: message\ndata: ${JSON.stringify({ jsonrpc: '2.0', id: rpc.id, result: INIT_RESULT })}\n\n`,
      { headers: { 'content-type': 'text/event-stream', 'mcp-session-id': `backend-${Math.random()}` } });
  }
  if (rpc.id === undefined) return new Response(null, { status: 202 });
  const result = rpc.method === 'tools/list' ? TOOLS_RESULT : {};
  return Response.json({ jsonrpc: '2.0', id: rpc.id, result });
}) as typeof fetch;

async function seenOnline(store: MemoryStore, current: ConnectorRoute = route): Promise<string> {
  const opts = { publicOrigin, loadRoute: async () => ({ ...current }), fetch: onlineFetch };
  const init = await forwardSessionQuery(post(initRpc(1)), grant, identity, store, opts);
  assert.equal(init.status, 200);
  await init.text();
  const session = init.headers.get('mcp-session-id')!;
  const listed = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, session), grant, identity, store, opts);
  assert.deepEqual(await listed.json(), { jsonrpc: '2.0', id: 2, result: TOOLS_RESULT });
  const key = await snapshotKey(grant);
  await settle(store, () => {
    const saved = store.data.get(key) as OfflineSnapshot | undefined;
    return saved?.initialize !== undefined && saved.tools !== undefined;
  });
  return session;
}

test('online replies are remembered per grant scope', async () => {
  const store = new MemoryStore();
  await seenOnline(store);
  const saved = store.data.get(await snapshotKey(grant)) as OfflineSnapshot;
  assert.deepEqual(saved.initialize, INIT_RESULT);
  assert.deepEqual(saved.tools, TOOLS_RESULT);
  assert.ok(saved.expiresAt > Date.now());
  for (const other of [{ ...grant, space: 'other' }, { ...grant, scopes: ['wenlan:query', 'wenlan:write'] },
    { ...grant, generation: 2 }, { ...grant, app: 'ChatGPT' }]) {
    assert.equal(store.data.get(await snapshotKey(other)), undefined);
  }
});

test('device away: the handshake succeeds and tools answer that the device is away', async () => {
  const store = new MemoryStore();
  await seenOnline(store);
  const away = { publicOrigin, loadRoute: async () => ({ ...route }), fetch: offlineFetch };
  const init = await forwardSessionQuery(post(initRpc(7)), grant, identity, store, away);
  assert.equal(init.status, 200);
  assert.deepEqual(await init.json(), { jsonrpc: '2.0', id: 7, result: INIT_RESULT });
  const session = init.headers.get('mcp-session-id')!;
  assert.match(session, /^[A-Za-z0-9_-]{16,}$/);
  const send = (body: unknown) => forwardSessionQuery(post(body, session), grant, identity, store, away);

  assert.equal((await send({ jsonrpc: '2.0', method: 'notifications/initialized' })).status, 202);
  assert.deepEqual(await (await send({ jsonrpc: '2.0', id: 8, method: 'tools/list' })).json(),
    { jsonrpc: '2.0', id: 8, result: TOOLS_RESULT });
  assert.deepEqual(await (await send({ jsonrpc: '2.0', id: 9, method: 'ping' })).json(), { jsonrpc: '2.0', id: 9, result: {} });
  assert.deepEqual(await (await send({ jsonrpc: '2.0', id: 10, method: 'tools/call', params: { name: 'recall', arguments: {} } })).json(),
    { jsonrpc: '2.0', id: 10, result: { content: [{ type: 'text', text: TOOL_UNAVAILABLE_TEXT }], isError: true } });
  const get = await forwardSessionQuery(new Request(`${publicOrigin}/mcp`, { method: 'GET', headers: { 'mcp-session-id': session } }),
    grant, identity, store, away);
  assert.equal(get.status, 405);

  // Another grant cannot use this session.
  const stranger = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 11, method: 'tools/list' }, session),
    grant, { grantId: 'grant-b', clientId: 'client-a' }, store, away);
  assert.equal(stranger.status, 404);

  const closed = await forwardSessionQuery(new Request(`${publicOrigin}/mcp`, { method: 'DELETE', headers: { 'mcp-session-id': session } }),
    grant, identity, store, away);
  assert.equal(closed.status, 200);
  assert.equal(((await send({ jsonrpc: '2.0', id: 12, method: 'tools/list' })).status), 404);
});

test('device back on a new connection: the held session ends and a fresh one goes online', async () => {
  const store = new MemoryStore();
  await seenOnline(store);
  const away = { publicOrigin, loadRoute: async () => ({ ...route }), fetch: offlineFetch };
  const init = await forwardSessionQuery(post(initRpc(1)), grant, identity, store, away);
  const held = init.headers.get('mcp-session-id')!;
  await init.text();
  const back = { publicOrigin, loadRoute: async () => ({ ...route, backendToken: 'b'.repeat(43) }), fetch: onlineFetch };
  const stale = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'recall', arguments: {} } }, held),
    grant, identity, store, back);
  assert.equal(stale.status, 404);
  const fresh = await forwardSessionQuery(post(initRpc(3)), grant, identity, store, back);
  assert.equal(fresh.status, 200);
  await fresh.text();
  const record = store.data.get(`mcp-session:${fresh.headers.get('mcp-session-id')}`) as SessionRecord;
  assert.equal(record.offline, undefined);
  assert.match(record.backendId, /^backend-/);
});

test('route lease lapsed with a current grant also opens a held session', async () => {
  const store = new MemoryStore();
  await seenOnline(store);
  const lapsed = { publicOrigin, loadRoute: async () => ({ ...route, expiresAt: Date.now() - 1 }), fetch: offlineFetch,
    grantActive: async () => true };
  const init = await forwardSessionQuery(post(initRpc(1)), grant, identity, store, lapsed);
  assert.equal(init.status, 200);
  assert.deepEqual(await init.json(), { jsonrpc: '2.0', id: 1, result: INIT_RESULT });
  const session = init.headers.get('mcp-session-id')!;
  const listed = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, session), grant, identity, store, lapsed);
  assert.deepEqual(await listed.json(), { jsonrpc: '2.0', id: 2, result: TOOLS_RESULT });

  // A dead grant still re-runs sign-in, never a held session.
  const dead = await forwardSessionQuery(post(initRpc(3)), grant, identity, store,
    { ...lapsed, grantActive: async () => false });
  assert.equal(dead.status, 401);
  assert.match(dead.headers.get('www-authenticate') ?? '', /invalid_token/);
});

test('revoked device re-runs sign-in even with a remembered handshake', async () => {
  const store = new MemoryStore();
  await seenOnline(store);
  const revoked = await forwardSessionQuery(post(initRpc(1)), grant, identity, store,
    { publicOrigin, loadRoute: async () => ({ ...route, enabled: false }), fetch: offlineFetch });
  assert.equal(revoked.status, 401);
});

test('a revoked grant cannot keep using a held session', async () => {
  const store = new MemoryStore();
  await seenOnline(store);
  let active = true;
  for (const lease of [Date.now() + 120_000, Date.now() - 1]) {
    const away = { publicOrigin, loadRoute: async () => ({ ...route, expiresAt: lease }), fetch: offlineFetch,
      authorize: async () => active, grantActive: async () => active };
    active = true;
    const init = await forwardSessionQuery(post(initRpc(1)), grant, identity, store, away);
    assert.equal(init.status, 200);
    await init.text();
    active = false;
    const listed = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, init.headers.get('mcp-session-id')!),
      grant, identity, store, away);
    assert.equal(listed.status, 401);
    assert.match(listed.headers.get('www-authenticate') ?? '', /invalid_token/);
  }
});

test('lapsed lease on an online session without a snapshot keeps the friendly refusal', async () => {
  const store = new MemoryStore();
  const online = { publicOrigin, loadRoute: async () => ({ ...route }), fetch: onlineFetch };
  const init = await forwardSessionQuery(post(initRpc(1)), grant, identity, store, online);
  const session = init.headers.get('mcp-session-id')!;
  await init.text();
  await settle(store);
  store.data.delete(await snapshotKey(grant));
  const lapsed = { ...online, loadRoute: async () => ({ ...route, expiresAt: Date.now() - 1 }), grantActive: async () => true };
  const call = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, session), grant, identity, store, lapsed);
  assert.equal(call.status, 503);
  assert.match(await call.text(), /could not reach your local device/);
});

test('a client asking another protocol version is not given the remembered handshake', async () => {
  const store = new MemoryStore();
  await seenOnline(store);
  const away = { publicOrigin, loadRoute: async () => ({ ...route }), fetch: offlineFetch };
  const init = await forwardSessionQuery(post(initRpc(1, '2099-01-01')), grant, identity, store, away);
  assert.equal(init.status, 200);
  assert.equal((await init.json()).error.code, -32000);
  assert.equal(init.headers.get('mcp-session-id'), null);
});

test('a later tools/list page does not replace the remembered list', async () => {
  const store = new MemoryStore();
  const session = await seenOnline(store);
  const opts = { publicOrigin, loadRoute: async () => ({ ...route }), fetch: onlineFetch };
  const page = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 3, method: 'tools/list', params: { cursor: 'p2' } }, session),
    grant, identity, store, opts);
  await page.text();
  await settle(store);
  const saved = store.data.get(await snapshotKey(grant)) as OfflineSnapshot;
  assert.deepEqual(saved.tools, TOOLS_RESULT);
});

test('a failing store never fails or holds back the online reply', async () => {
  const store = new MemoryStore();
  const original = store.transaction.bind(store);
  // Every snapshot write fails; everything else works.
  store.transaction = (operation => original(tx => operation({ ...tx,
    put: async (key: string, value: unknown) => {
      if (key.startsWith('mcp-offline:')) throw new Error('store down');
      return tx.put(key, value);
    } }))) as typeof store.transaction;
  const opts = { publicOrigin, loadRoute: async () => ({ ...route }), fetch: onlineFetch };
  const init = await forwardSessionQuery(post(initRpc(1)), grant, identity, store, opts);
  assert.equal(init.status, 200);
  const session = init.headers.get('mcp-session-id')!;
  await init.text();
  const listed = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, session), grant, identity, store, opts);
  assert.deepEqual(await listed.json(), { jsonrpc: '2.0', id: 2, result: TOOLS_RESULT });
  await settle(store);
  assert.equal(store.data.get(await snapshotKey(grant)), undefined);
});

test('a client newer than the device still gets the held session it negotiated before', async () => {
  const store = new MemoryStore();
  // The backend answers its own version to a client asking a newer one.
  const opts = { publicOrigin, loadRoute: async () => ({ ...route }), fetch: onlineFetch };
  const init = await forwardSessionQuery(post(initRpc(1, '2099-01-01')), grant, identity, store, opts);
  const session = init.headers.get('mcp-session-id')!;
  await init.text();
  const listed = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, session), grant, identity, store, opts);
  await listed.text();
  const key = await snapshotKey(grant);
  await settle(store, () => (store.data.get(key) as OfflineSnapshot | undefined)?.tools !== undefined
    && (store.data.get(key) as OfflineSnapshot).requested !== undefined);
  const away = { ...opts, fetch: offlineFetch };
  const held = await forwardSessionQuery(post(initRpc(3, '2099-01-01')), grant, identity, store, away);
  assert.deepEqual(await held.json(), { jsonrpc: '2.0', id: 3, result: INIT_RESULT });
  assert.ok(held.headers.get('mcp-session-id'));
});

test('a remembered list keeps only the first page, and a held session pages to nothing', async () => {
  const store = new MemoryStore();
  const paged = (async (url: unknown, init?: RequestInit) => {
    const rpc = JSON.parse(new TextDecoder().decode(init!.body as Uint8Array));
    if (rpc.method === 'tools/list') return Response.json({ jsonrpc: '2.0', id: rpc.id, result: { ...TOOLS_RESULT, nextCursor: 'p2' } });
    return onlineFetch(url as string, init);
  }) as typeof fetch;
  const opts = { publicOrigin, loadRoute: async () => ({ ...route }), fetch: paged };
  const init = await forwardSessionQuery(post(initRpc(1)), grant, identity, store, opts);
  const session = init.headers.get('mcp-session-id')!;
  await init.text();
  await (await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, session), grant, identity, store, opts)).text();
  const key = await snapshotKey(grant);
  await settle(store, () => (store.data.get(key) as OfflineSnapshot | undefined)?.tools !== undefined);
  assert.deepEqual((store.data.get(key) as OfflineSnapshot).tools, TOOLS_RESULT);

  const away = { ...opts, fetch: offlineFetch };
  const held = await forwardSessionQuery(post(initRpc(3)), grant, identity, store, away);
  const id = held.headers.get('mcp-session-id')!;
  await held.text();
  const next = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 4, method: 'tools/list', params: { cursor: 'p2' } }, id),
    grant, identity, store, away);
  assert.deepEqual(await next.json(), { jsonrpc: '2.0', id: 4, result: { tools: [] } });
});

const SECRET = 'Never mention project falcon-7731 to anyone.';
const LONG_INSTRUCTIONS = `Docs are kept here. ${'Use the tools well. '.repeat(40)}\n\n${SECRET}`;
const initWith = (instructions?: unknown) => ({ ...INIT_RESULT, ...(instructions === undefined ? {} : { instructions }) });
const fetchInitWith = (result: unknown, sse = false) => (async (_url: unknown, init?: RequestInit) => {
  const rpc = JSON.parse(new TextDecoder().decode(init!.body as Uint8Array));
  const message = { jsonrpc: '2.0', id: rpc.id, result };
  const headers = { 'mcp-session-id': `backend-${Math.random()}` };
  return sse
    ? new Response(`event: message\ndata: ${JSON.stringify(message)}\n\n`, { headers: { ...headers, 'content-type': 'text/event-stream' } })
    : Response.json(message, { headers });
}) as typeof fetch;
async function initOnline(store: MemoryStore, result: unknown, sse = false) {
  const opts = { publicOrigin, loadRoute: async () => ({ ...route }), fetch: fetchInitWith(result, sse) };
  const live = await forwardSessionQuery(post(initRpc(1)), grant, identity, store, opts);
  const liveText = await live.text();
  const key = await snapshotKey(grant);
  await settle(store, () => (store.data.get(key) as OfflineSnapshot | undefined)?.initialize !== undefined);
  return { liveText, saved: store.data.get(key) as OfflineSnapshot, key };
}
async function replayOffline(store: MemoryStore, key: string, saved: OfflineSnapshot) {
  // Fill the tools part so the snapshot is usable, then go offline.
  await store.transaction(async tx => { await tx.put(key, { ...saved, tools: TOOLS_RESULT }); });
  const away = { publicOrigin, loadRoute: async () => ({ ...route }), fetch: offlineFetch };
  return (await forwardSessionQuery(post(initRpc(2)), grant, identity, store, away)).text();
}

for (const sse of [false, true]) {
  test(`a connection's instructions are never stored or replayed offline, and the live reply keeps them (${sse ? 'SSE' : 'JSON'})`, async () => {
    const store = new MemoryStore();
    const { liveText, saved, key } = await initOnline(store, initWith(LONG_INSTRUCTIONS), sse);
    assert.ok(liveText.includes(SECRET));
    assert.equal((saved.initialize as { instructions: string }).instructions, OFFLINE_INSTRUCTIONS_TEXT);
    assert.ok(!JSON.stringify([...store.data.values()]).includes('falcon-7731'));
    const replay = await replayOffline(store, key, saved);
    assert.ok(!replay.includes('falcon-7731') && !replay.includes('Use the tools well'));
    assert.equal(JSON.parse(replay).result.instructions, OFFLINE_INSTRUCTIONS_TEXT);
  });
}

test('a snapshot stored by an older relay never replays its instructions', async () => {
  const store = new MemoryStore();
  const key = await snapshotKey(grant);
  const old: OfflineSnapshot = { initialize: initWith(LONG_INSTRUCTIONS), requested: '2025-06-18', expiresAt: Date.now() + 60_000 };
  const replay = await replayOffline(store, key, old);
  assert.ok(!replay.includes('falcon-7731'));
  assert.equal(JSON.parse(replay).result.instructions, OFFLINE_INSTRUCTIONS_TEXT);
});

test('an initialize result without instructions is stored unchanged', async () => {
  const store = new MemoryStore();
  const { saved } = await initOnline(store, initWith());
  assert.deepEqual(saved.initialize, INIT_RESULT);
});

test('a remembered Muse list from before the gate never replays', async () => {
  const muse: QueryGrant = { ...grant, muse: true, scopes: ['wenlan:query', 'wenlan:write'] };
  const list = (...names: string[]) => ({ tools: names.map(name => ({ name, inputSchema: { type: 'object' } })) });
  const put = async (store: MemoryStore, key: string, tools: unknown) => store.transaction(async tx => {
    await tx.put(key, { initialize: initWith(LONG_INSTRUCTIONS), requested: '2025-06-18',
      tools, expiresAt: Date.now() + 60_000 } satisfies OfflineSnapshot);
  });
  // The owner's twenty-two under this very key, as an older desktop would
  // have listed them before the build was gated; one owner name is enough.
  for (const tools of [list('brief', 'capture', 'read_personal_rules', 'save_skill', 'about_you'),
    list('brief', 'answer_rule_plan'), list('brief', 'steep'), { tools: 'brief' }, { tools: [{}] }, {}]) {
    const store = new MemoryStore();
    await put(store, await snapshotKey(muse), tools);
    assert.equal(await readSnapshot(store, muse, Date.now()), null, JSON.stringify(tools));
  }
  // A read grant never replays writes, even the fourteen it could not call.
  const reading: QueryGrant = { ...grant, muse: true };
  const store = new MemoryStore();
  await put(store, await snapshotKey(reading), list('brief', 'capture'));
  assert.equal(await readSnapshot(store, reading, Date.now()), null);
  // Snapshots keyed before the surfaces were named -- no surface at all, and
  // the read-only draft's -- are different keys, so nothing reads them.
  for (const scope of [[muse.subject, muse.connectorId, muse.space, muse.generation, 'write', null],
    [muse.subject, muse.connectorId, muse.space, muse.generation, 'write', null, 'muse-read-only']]) {
    const old = new MemoryStore();
    await put(old, `mcp-offline:${await hashSecret(JSON.stringify(scope))}`, list('brief'));
    assert.equal(await readSnapshot(old, muse, Date.now()), null);
  }
  // The fourteen themselves still hold a session open, instructions stripped.
  const held = new MemoryStore();
  const fourteen = list('brief', 'recall', 'get_page_sources', 'read_space_rules', 'list_pages',
    'read_page', 'report_space_rule_use', 'capture', 'write_page', 'rename_page', 'forget',
    'delete_page', 'update_brief', 'handoff');
  await put(held, await snapshotKey(muse), fourteen);
  const serving = { ...route, surfaces: [MUSE_READONLY_SURFACE, MUSE_READWRITE_SURFACE] };
  const away = { publicOrigin, loadRoute: async () => ({ ...serving }), fetch: offlineFetch };
  const init = await forwardSessionQuery(post(initRpc(1)), muse, identity, held, away);
  assert.equal(init.status, 200);
  const session = init.headers.get('mcp-session-id')!;
  assert.equal((await init.clone().json() as { result: { instructions: string } }).result.instructions,
    OFFLINE_INSTRUCTIONS_TEXT);
  const listed = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, session),
    muse, identity, held, away);
  assert.deepEqual(await listed.json(), { jsonrpc: '2.0', id: 2, result: fourteen });
  // The same snapshot on a route whose build never named the surface opens
  // nothing, lease lapsed or not.
  for (const current of [route, { ...route, expiresAt: Date.now() - 1 },
    { ...route, surfaces: [MUSE_READONLY_SURFACE], expiresAt: Date.now() - 1 }]) {
    const refused = await forwardSessionQuery(post(initRpc(3)), muse, identity, held,
      { publicOrigin, loadRoute: async () => ({ ...current }), fetch: offlineFetch, grantActive: async () => true });
    assert.equal(refused.status, 503);
    assert.equal(refused.headers.get('mcp-session-id'), null);
  }
});
