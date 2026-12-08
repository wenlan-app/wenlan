// SPDX-License-Identifier: Apache-2.0
// While the device is away, a grant that has seen an online handshake gets a
// relay-held session instead of a failed `initialize` (which AI tools show
// as "reconnect"). All fixtures synthetic.
import assert from 'node:assert/strict';
import test from 'node:test';
import { forwardSessionQuery, type SessionIdentity, type SessionRecord } from '../src/sessions.ts';
import { TOOL_UNAVAILABLE_TEXT, type ConnectorRoute, type QueryGrant } from '../src/proxy.ts';
import { snapshotKey, type OfflineSnapshot } from '../src/offline-sessions.ts';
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

async function seenOnline(store: MemoryStore, current: ConnectorRoute = route) {
  const opts = { publicOrigin, loadRoute: async () => ({ ...current }), fetch: onlineFetch };
  const init = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 1, method: 'initialize' }), grant, identity, store, opts);
  assert.equal(init.status, 200);
  await init.text();
  const session = init.headers.get('mcp-session-id')!;
  const listed = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, session), grant, identity, store, opts);
  assert.deepEqual(await listed.json(), { jsonrpc: '2.0', id: 2, result: TOOLS_RESULT });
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
  const init = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 7, method: 'initialize' }), grant, identity, store, away);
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
  const init = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 1, method: 'initialize' }), grant, identity, store, away);
  const held = init.headers.get('mcp-session-id')!;
  await init.text();
  const back = { publicOrigin, loadRoute: async () => ({ ...route, backendToken: 'b'.repeat(43) }), fetch: onlineFetch };
  const stale = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'recall', arguments: {} } }, held),
    grant, identity, store, back);
  assert.equal(stale.status, 404);
  const fresh = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 3, method: 'initialize' }), grant, identity, store, back);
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
  const init = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 1, method: 'initialize' }), grant, identity, store, lapsed);
  assert.equal(init.status, 200);
  assert.deepEqual(await init.json(), { jsonrpc: '2.0', id: 1, result: INIT_RESULT });
  const session = init.headers.get('mcp-session-id')!;
  const listed = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, session), grant, identity, store, lapsed);
  assert.deepEqual(await listed.json(), { jsonrpc: '2.0', id: 2, result: TOOLS_RESULT });

  // A dead grant still re-runs sign-in, never a held session.
  const dead = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 3, method: 'initialize' }), grant, identity, store,
    { ...lapsed, grantActive: async () => false });
  assert.equal(dead.status, 401);
  assert.match(dead.headers.get('www-authenticate') ?? '', /invalid_token/);
});

test('revoked device re-runs sign-in even with a remembered handshake', async () => {
  const store = new MemoryStore();
  await seenOnline(store);
  const revoked = await forwardSessionQuery(post({ jsonrpc: '2.0', id: 1, method: 'initialize' }), grant, identity, store,
    { publicOrigin, loadRoute: async () => ({ ...route, enabled: false }), fetch: offlineFetch });
  assert.equal(revoked.status, 401);
});
