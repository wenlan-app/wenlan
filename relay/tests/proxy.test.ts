// SPDX-License-Identifier: Apache-2.0
import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';
import { APP_HEADER, CARD_BUTTON_TOOL, forwardQuery, grantAppName, isWriteGrant, isWriteToolCall, MUSE_READ_TOOLS, MUSE_READONLY_SURFACE, MUSE_READWRITE_SURFACE, MUSE_UPDATE_TEXT, MUSE_WRITE_TOOLS, museSurface, OWNER_ANSWER_TOOLS, OWNER_TOOLS, QUERY_TOOLS, SURFACE_HEADER, MUSE_SURFACE_VALUE, routeDenial, TOOL_UNAVAILABLE_TEXT, tunnelOrigin, UPDATED_CARD_URI, WEB_WRITE_TOOLS, WHOLE_LIBRARY_SPACE, type QueryGrant, type ConnectorRoute } from '../src/proxy.ts';

const QUERY = ['brief', 'recall', 'get_page_sources', 'read_space_rules'];
const publicOrigin = 'https://relay.example';
const now = 1_000;
const grant: QueryGrant = {
  subject: 'alice', connectorId: 'alice-device', space: 'shared',
  generation: 1, scopes: ['wenlan:query'], expiresAt: 2_000,
};
const route: ConnectorRoute = {
  id: 'alice-device', subject: 'alice', space: 'shared', generation: 1,
  enabled: true, expiresAt: 2_000, tunnelOrigin: 'https://alice.trycloudflare.com',
  backendToken: 'a'.repeat(43),
};
function request(method = 'tools/call', args: object = { query: 'decision' }, name = 'recall') {
  return new Request(`${publicOrigin}/mcp`, {
    method: 'POST', headers: { 'content-type': 'application/json', authorization: 'Bearer PRIVATE_OAUTH',
      cookie: 'PRIVATE_COOKIE', 'x-wenlan-space': 'personal', 'x-origin-space': 'personal',
      'mcp-session-id': 'session-1', 'mcp-protocol-version': '2025-03-26' },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params: { name, arguments: args } }),
  });
}
function setup(selected: ConnectorRoute | null = route) {
  const calls: Array<{ url: string; init: RequestInit }> = [];
  let loads = 0;
  return {
    calls, get loads() { return loads; },
    options: {
      publicOrigin, now: () => now,
      loadRoute: async (id: string) => { loads++; assert.equal(id, 'alice-device'); return selected; },
      fetch: (async (url, init) => {
        calls.push({ url: String(url), init: init! });
        return new Response('{"jsonrpc":"2.0","id":1,"result":{}}', { headers: {
          'content-type': 'application/json', 'mcp-session-id': 'session-1', 'set-cookie': 'PRIVATE_BACKEND',
          'x-private-debug': 'PRIVATE_DEBUG',
        } });
      }) as typeof fetch,
    },
  };
}

test('strict tunnel origins reject substring spoofing and URL components', () => {
  assert.equal(tunnelOrigin('https://alice.trycloudflare.com/'), 'https://alice.trycloudflare.com');
  for (const value of ['https://evil.example/?x=.trycloudflare.com', 'https://alice.trycloudflare.com.evil.example',
    'https://trycloudflare.com', 'https://a.b.trycloudflare.com', 'http://alice.trycloudflare.com',
    'https://user:pass@alice.trycloudflare.com', 'https://alice.trycloudflare.com:444',
    'https://alice.trycloudflare.com/private', 'https://alice.trycloudflare.com/#secret', 'not a url']) {
    assert.equal(tunnelOrigin(value), null, value);
  }
});

test('missing, expired or insufficient grants cannot even look up a route', async () => {
  for (const bad of [null, { ...grant, expiresAt: now }, { ...grant, scopes: [] }, { ...grant, space: '' },
    { ...grant, space: undefined }, { ...grant, scopes: undefined }] as Array<QueryGrant | null>) {
    const state = setup();
    assert.equal((await forwardQuery(request(), bad, state.options)).status, 401);
    assert.equal(state.loads, 0);
    assert.equal(state.calls.length, 0);
  }
});

test('cancelling a request interrupts a stalled body before any forwarding', async () => {
  const controller = new AbortController();
  let cancelled = false;
  const body = new ReadableStream({ cancel() { cancelled = true; } });
  const req = new Request(`${publicOrigin}/mcp`, { method: 'POST',
    headers: { 'content-type': 'application/json' }, body, signal: controller.signal,
    duplex: 'half',
  } as RequestInit);
  const state = setup();
  const result = forwardQuery(req, grant, state.options);
  setTimeout(() => controller.abort(), 5);
  assert.equal((await result).status, 413);
  assert.equal(cancelled, true);
  assert.equal(state.calls.length, 0);
});

const CHALLENGE = `Bearer resource_metadata="${publicOrigin}/.well-known/oauth-protected-resource/mcp", error="invalid_token", scope="wenlan:query"`;

test('cross-user, scope, device, generation and revoked routes fail closed with an OAuth challenge', async () => {
  for (const bad of [null, { ...route, subject: 'bob' }, { ...route, space: 'personal' },
    { ...route, id: 'bob-device' }, { ...route, generation: 2 }, { ...route, enabled: false }]) {
    const state = setup(bad);
    const response = await forwardQuery(request(), grant, state.options);
    assert.equal(response.status, 401);
    // A dead grant sends the client back through OAuth, which lands in pairing.
    assert.equal(response.headers.get('www-authenticate'), CHALLENGE);
    assert.equal(state.calls.length, 0);
  }
});

test('an expired route lease with a current grant is the friendly offline 503, not a reauthorization', async () => {
  const state = setup({ ...route, expiresAt: now });
  const offline = await forwardQuery(request(), grant, { ...state.options, grantActive: async () => true });
  assert.equal(offline.status, 503);
  assert.equal(offline.headers.get('www-authenticate'), null);
  assert.deepEqual(await offline.json(), { error: TOOL_UNAVAILABLE_TEXT });
  // Without a grant check (no OAuth context) the lease alone decides: offline.
  assert.equal((await forwardQuery(request(), grant, setup({ ...route, expiresAt: now }).options)).status, 503);
  // Lapsed lease AND a dead grant (consent gone, device expired): reauthorize.
  const dead = await forwardQuery(request(), grant, { ...state.options, grantActive: async () => false });
  assert.equal(dead.status, 401);
  assert.equal(dead.headers.get('www-authenticate'), CHALLENGE);
  // A storage failure while checking stays a sanitized 503, never a 401.
  const failing = await forwardQuery(request(), grant, { ...state.options,
    grantActive: async () => { throw new Error('PRIVATE_DB'); } });
  assert.equal(failing.status, 503);
  assert.equal(await failing.text(), '{"error":"Connector unavailable"}');
  assert.equal(state.calls.length, 0);
});

test('a refused authorize is 401 only when the grant itself is dead; otherwise 403', async () => {
  const state = setup();
  const dead = await forwardQuery(request(), grant, { ...state.options,
    authorize: async () => false, grantActive: async () => false });
  assert.equal(dead.status, 401);
  assert.equal(dead.headers.get('www-authenticate'), CHALLENGE);
  const scoped = await forwardQuery(request(), grant, { ...state.options,
    authorize: async () => false, grantActive: async () => true });
  assert.equal(scoped.status, 403);
  assert.equal(await scoped.text(), '{"error":"Connection is not authorized"}');
  assert.equal((await forwardQuery(request(), grant, { ...state.options, authorize: async () => false })).status, 403);
  assert.equal(state.calls.length, 0);
});

test('routeDenial separates an offline lease from a changed binding', () => {
  assert.equal(routeDenial(route, grant, now), null);
  assert.equal(routeDenial({ ...route, expiresAt: now }, grant, now), 'offline');
  assert.equal(routeDenial({ ...route, expiresAt: Number.NaN }, grant, now), 'offline');
  for (const bad of [null, undefined, { ...route, enabled: false }, { ...route, generation: 2 },
    { ...route, space: 'personal' }, { ...route, subject: 'bob' }, { ...route, id: 'bob-device' },
    { ...route, generation: 2, expiresAt: now }]) {
    assert.equal(routeDenial(bad, grant, now), 'revoked');
  }
});

test('allowed query uses only bound tunnel, replaces OAuth bearer and strips private headers', async () => {
  const state = setup();
  const response = await forwardQuery(request(), grant, state.options);
  assert.equal(response.status, 200);
  assert.equal(state.calls[0].url, 'https://alice.trycloudflare.com/mcp');
  const forwarded = new Headers(state.calls[0].init.headers);
  assert.equal(forwarded.get('authorization'), `Bearer ${route.backendToken}`);
  assert.equal(forwarded.get('mcp-session-id'), 'session-1');
  for (const name of ['cookie', 'x-wenlan-space', 'x-origin-space']) assert.equal(forwarded.get(name), null);
  assert.equal(state.calls[0].init.redirect, 'manual');
  assert.equal(response.headers.get('set-cookie'), null);
  assert.equal(response.headers.get('x-private-debug'), null);
  assert.equal(response.headers.get('cache-control'), 'no-store');
});

test('only query tools and authorized Space are accepted', async () => {
  for (const req of [request('tools/call', {}, 'capture'), request('tools/call', {}, 'forget'),
    request('resources/read'), request('tools/call', { space: 'personal' }),
    request('tools/call', { domain: 'personal' }), request('tools/call', { space: null })]) {
    const state = setup();
    assert.equal((await forwardQuery(req, grant, state.options)).status, 403);
    assert.equal(state.calls.length, 0);
  }
  for (const name of QUERY) {
    assert.equal((await forwardQuery(request('tools/call', { space: 'shared' }, name), grant, setup().options)).status, 200);
  }
});

test('a whole-library grant lets the model name any Space, a named grant keeps strict equality', async () => {
  assert.equal(WHOLE_LIBRARY_SPACE, '*');
  const whole = { grant: { ...grant, space: WHOLE_LIBRARY_SPACE }, route: { ...route, space: WHOLE_LIBRARY_SPACE } };
  const named = { grant: { ...grant, space: 'work' }, route: { ...route, space: 'work' } };
  const status = async (args: object, scope: typeof whole, name = 'recall') => {
    const state = setup(scope.route);
    const response = await forwardQuery(request('tools/call', args, name), scope.grant, state.options);
    return { status: response.status, forwarded: state.calls.length };
  };
  for (const args of [{ query: 'decision' }, {}, { space: 'work' }, { space: 'other' }, { domain: 'x' },
    { space: 'work', domain: 'x' }, { space: '' }, { space: '*' }, { space: null }, { query: 'decision', space: 'Uncategorized' }]) {
    for (const name of QUERY) {
      assert.deepEqual(await status(args, whole, name), { status: 200, forwarded: 1 }, JSON.stringify(args));
    }
  }
  for (const args of [{ space: 5 }, { domain: 5 }, { space: ['work'] }, { space: { name: 'work' } },
    { domain: false }, { space: 'work', domain: 5 }, { space: 5, domain: 'x' }]) {
    assert.deepEqual(await status(args, whole), { status: 403, forwarded: 0 }, JSON.stringify(args));
  }
  assert.deepEqual(await status({}, whole, 'capture'), { status: 403, forwarded: 0 }, 'write tools stay denied');
  assert.deepEqual(await status({ query: 'decision' }, named), { status: 200, forwarded: 1 });
  assert.deepEqual(await status({ space: 'work' }, named), { status: 200, forwarded: 1 });
  for (const args of [{ space: 'other' }, { domain: 'other' }, { space: '*' }, { space: '' }, { space: 5 }, { space: null }]) {
    assert.deepEqual(await status(args, named), { status: 403, forwarded: 0 }, JSON.stringify(args));
  }
  // The reserved value is still an ordinary string for route matching.
  assert.equal(routeDenial(whole.route, whole.grant, now), null);
  assert.equal(routeDenial(route, whole.grant, now), 'revoked');
  assert.equal(routeDenial(whole.route, grant, now), 'revoked');
});

test('arbitrary proxy paths and query-string route selection are rejected', async () => {
  for (const suffix of ['/alice-device/mcp', '/health', '/mcp?user_id=bob', '/mcp/anything']) {
    const state = setup();
    assert.equal((await forwardQuery(new Request(publicOrigin + suffix), grant, state.options)).status, 404);
    assert.equal(state.loads, 0);
  }
});

test('oversized bodies and JSON-RPC batches are rejected before forwarding', async () => {
  const tooLarge = new Request(`${publicOrigin}/mcp`, { method: 'POST',
    headers: { 'content-type': 'application/json' }, body: 'x'.repeat(65 * 1024) });
  const state = setup();
  assert.equal((await forwardQuery(tooLarge, grant, state.options)).status, 413);
  const batch = new Request(`${publicOrigin}/mcp`, { method: 'POST',
    headers: { 'content-type': 'application/json' }, body: '[]' });
  assert.equal((await forwardQuery(batch, grant, state.options)).status, 403);
  assert.equal(state.calls.length, 0);
});

test('redirects, storage errors and offline backends return sanitized failures', async () => {
  const state = setup();
  for (const fetcher of [async () => Response.redirect('https://evil.example'),
    async () => new Response('PRIVATE_BACKEND', { status: 401 })]) {
    const response = await forwardQuery(request(), grant, { ...state.options, fetch: fetcher as typeof fetch });
    assert.equal(response.status, 502);
    assert.equal(await response.text(), '{"error":"Connector unavailable"}');
  }
  const offline = await forwardQuery(request(), grant, { ...state.options,
    fetch: (async () => { throw new Error('PRIVATE_TOKEN secret upstream'); }) as typeof fetch });
  assert.equal(offline.status, 200);
  assert.deepEqual(await offline.json(), { jsonrpc: '2.0', id: 1, result: { content: [{ type: 'text',
    text: 'Wenlan could not reach your local device. Make sure Wenlan is running and the device is online, then try again. This does not mean your authorization was revoked.' }],
    isError: true } });
  const response = await forwardQuery(request(), grant, { ...state.options, loadRoute: async () => { throw new Error('PRIVATE_DB'); } });
  assert.equal(response.status, 503);
  assert.equal(await response.text(), '{"error":"Connector unavailable"}');
});

test('every request reloads revocation state, including session GET and DELETE', async () => {
  let enabled = true;
  const state = setup();
  const options = { ...state.options, loadRoute: async () => ({ ...route, enabled }) };
  assert.equal((await forwardQuery(request(), grant, options)).status, 200);
  enabled = false;
  for (const method of ['GET', 'DELETE']) {
    const req = new Request(`${publicOrigin}/mcp`, { method, headers: { 'mcp-session-id': 'session-1' } });
    assert.equal((await forwardQuery(req, grant, options)).status, 401);
  }
  assert.equal(state.calls.length, 1);
});

test('expiry and revocation during body upload are rechecked before dispatch', async () => {
  for (const change of ['expiry', 'revocation']) {
    let clock = now;
    let enabled = true;
    const state = setup();
    const body = new ReadableStream({ start(controller) {
      setTimeout(() => {
        if (change === 'expiry') clock = grant.expiresAt;
        else enabled = false;
        controller.enqueue(new TextEncoder().encode('{"jsonrpc":"2.0","id":1,"method":"ping"}'));
        controller.close();
      }, 5);
    } });
    const req = new Request(`${publicOrigin}/mcp`, { method: 'POST', body, duplex: 'half',
      headers: { 'content-type': 'application/json' } } as RequestInit);
    const response = await forwardQuery(req, grant, { ...state.options,
      now: () => clock, loadRoute: async () => ({ ...route, enabled }) });
    assert.equal(response.status, 401);
    if (change === 'revocation') assert.equal(response.headers.get('www-authenticate'), CHALLENGE);
    assert.equal(state.calls.length, 0);
  }
});

test('authorization-store latency cannot dispatch a credential that expired while waiting', async () => {
  const state = setup();
  let clock = now;
  const response = await forwardQuery(request(), grant, { ...state.options, now: () => clock,
    authorize: async () => { clock = grant.expiresAt; return true; } });
  assert.equal(response.status, 401);
  assert.equal(state.calls.length, 0);
});

const writeGrant: QueryGrant = { ...grant, scopes: ['wenlan:query', 'wenlan:write'] };
const WRITE_TOOLS = ['report_space_rule_use', 'read_page', 'list_pages', 'capture', 'write_page', 'rename_page', 'forget', 'delete_page', 'update_brief', 'handoff'];

test('a write grant is one that also carries wenlan:write, and still needs wenlan:query', async () => {
  assert.deepEqual([...WEB_WRITE_TOOLS].sort(), [...WRITE_TOOLS].sort());
  assert.equal(isWriteGrant(grant), false);
  assert.equal(isWriteGrant(writeGrant), true);
  // Write alone is not a grant: the query scope is always required.
  const state = setup();
  assert.equal((await forwardQuery(request(), { ...grant, scopes: ['wenlan:write'] }, state.options)).status, 401);
  assert.equal(state.loads, 0);
});

test('query grants keep exactly the query tools; write grants add the web write tools', async () => {
  const statusOf = async (as: QueryGrant, name: string, args: object = {}, selected = route) => {
    const state = setup(selected);
    const response = await forwardQuery(request('tools/call', args, name), as, state.options);
    return { status: response.status, forwarded: state.calls.length };
  };
  for (const name of WRITE_TOOLS) {
    assert.deepEqual(await statusOf(grant, name), { status: 403, forwarded: 0 }, `query grant: ${name}`);
    assert.deepEqual(await statusOf(writeGrant, name), { status: 200, forwarded: 1 }, `write grant: ${name}`);
  }
  for (const name of QUERY) {
    assert.deepEqual(await statusOf(writeGrant, name), { status: 200, forwarded: 1 }, name);
  }
  // Nothing else opens up, including near-miss and admin-looking names.
  for (const name of ['search', 'update_page', 'delete_all', 'set_agent_trust', 'export', 'Capture', 'capture ', '']) {
    assert.deepEqual(await statusOf(writeGrant, name), { status: 403, forwarded: 0 }, `write grant: ${name}`);
  }
  // The same Space and domain rule applies to every allowed tool.
  for (const name of [...WRITE_TOOLS, 'recall']) {
    for (const args of [{ space: 'personal' }, { domain: 'personal' }, { space: null }, { space: 5 }]) {
      assert.deepEqual(await statusOf(writeGrant, name, args), { status: 403, forwarded: 0 }, `${name} ${JSON.stringify(args)}`);
    }
    assert.deepEqual(await statusOf(writeGrant, name, { space: 'shared', domain: 'shared' }), { status: 200, forwarded: 1 });
  }
  // A whole-library write grant may name any Space, as a query grant does.
  const whole = { grant: { ...writeGrant, space: WHOLE_LIBRARY_SPACE }, route: { ...route, space: WHOLE_LIBRARY_SPACE } };
  for (const name of WRITE_TOOLS) {
    assert.deepEqual(await statusOf(whole.grant, name, { space: 'work' }, whole.route), { status: 200, forwarded: 1 });
    assert.deepEqual(await statusOf(whole.grant, name, { space: 5 }, whole.route), { status: 403, forwarded: 0 });
  }
  // Protocol methods outside tools/call stay as they were.
  for (const method of ['resources/read', 'prompts/get', 'tools/call/extra']) {
    const state = setup();
    assert.equal((await forwardQuery(request(method, {}, 'capture'), writeGrant, state.options)).status, 403);
  }
  // The card page alone can be listed and read, on either grant.
  const rpcRequest = (body: unknown) => new Request(`${publicOrigin}/mcp`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  for (const g of [grant, writeGrant]) {
    for (const body of [{ jsonrpc: '2.0', id: 1, method: 'resources/list' },
      { jsonrpc: '2.0', id: 2, method: 'resources/read', params: { uri: UPDATED_CARD_URI } }]) {
      const state = setup();
      assert.equal((await forwardQuery(rpcRequest(body), g, state.options)).status, 200, body.method);
      assert.equal(state.calls.length, 1);
    }
    for (const uri of ['ui://wenlan/other.html', 'file:///etc/passwd', 'ui://wenlan/updated.html ', undefined, 5]) {
      const state = setup();
      const body = { jsonrpc: '2.0', id: 3, method: 'resources/read', params: { uri } };
      assert.equal((await forwardQuery(rpcRequest(body), g, state.options)).status, 403, String(uri));
      assert.equal(state.calls.length, 0);
    }
  }
});

test('write tool calls are told apart from query tools and protocol methods', () => {
  const bytes = (value: unknown) => new TextEncoder().encode(typeof value === 'string' ? value : JSON.stringify(value));
  const call = (name: unknown) => ({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: {} } });
  for (const name of WRITE_TOOLS.filter(name => !['read_page', 'list_pages'].includes(name))) {
    assert.equal(isWriteToolCall(bytes(call(name))), true, name);
  }
  // Reading pages is not writing, even though only a write grant may do it
  // today: it must not spend the hourly write budget.
  for (const name of ['read_page', 'list_pages']) assert.equal(isWriteToolCall(bytes(call(name))), false, name);
  assert.equal(isWriteToolCall(bytes(call('unknown_tool'))), true, 'an unknown name still counts');
  for (const name of QUERY) assert.equal(isWriteToolCall(bytes(call(name))), false, name);
  for (const value of [call(5), call(undefined), { jsonrpc: '2.0', id: 1, method: 'tools/list' },
    { jsonrpc: '2.0', id: 1, method: 'initialize' }, [call('capture')], null, 'not json', '', '\u0000']) {
    assert.equal(isWriteToolCall(bytes(value)), false, JSON.stringify(value));
  }
});

test('only a write grant gets x-wenlan-access, and a client can never supply it', async () => {
  const spoofed = (name = 'brief', value = 'write') => {
    const req = request('tools/call', {}, name);
    req.headers.set('x-wenlan-access', value);
    return req;
  };
  // Write grant: the relay sets it from the verified grant.
  const written = setup();
  assert.equal((await forwardQuery(request('tools/call', {}, 'capture'), writeGrant, written.options)).status, 200);
  assert.equal(new Headers(written.calls[0].init.headers).get('x-wenlan-access'), 'write');
  // A write grant cannot be talked into another value either.
  const overridden = setup();
  await forwardQuery(spoofed('capture', 'admin'), writeGrant, overridden.options);
  assert.equal(new Headers(overridden.calls[0].init.headers).get('x-wenlan-access'), 'write');
  // Query grant: not set, and a client-supplied value is not forwarded.
  for (const value of ['write', 'WRITE', 'query', '']) {
    const state = setup();
    assert.equal((await forwardQuery(spoofed('brief', value), grant, state.options)).status, 200);
    assert.equal(state.calls.length, 1);
    assert.equal(new Headers(state.calls[0].init.headers).has('x-wenlan-access'), false, `spoofed "${value}"`);
  }
  // GET and DELETE for a query grant carry none either.
  for (const method of ['GET', 'DELETE']) {
    const state = setup();
    await forwardQuery(new Request(`${publicOrigin}/mcp`, { method, headers: { 'x-wenlan-access': 'write' } }), grant, state.options);
    assert.equal(state.calls.length, 1);
    assert.equal(new Headers(state.calls[0].init.headers).has('x-wenlan-access'), false, method);
  }
  // A spoof plus a write call on a query grant is refused before anything is forwarded.
  const refused = setup();
  assert.equal((await forwardQuery(spoofed('capture'), grant, refused.options)).status, 403);
  assert.equal(refused.calls.length, 0);
});

// The relay must let through exactly what the MCP server's web profiles list,
// or a tool the AI app sees answers 403 (read_space_rules did, 2026-11-28).
test('relay tool lists match the MCP server profiles', () => {
  const source = readFileSync(new URL('../../crates/wenlan-mcp/src/tools.rs', import.meta.url), 'utf8');
  const list = (name: string) => {
    const body = source.match(new RegExp(`const ${name}: &\\[&str\\] = &\\[([^\\]]*)\\]`))?.[1];
    assert.ok(body, name);
    return [...body.matchAll(/"([a-z_]+)"/g)].map((m) => m[1]).sort();
  };
  assert.deepEqual([...QUERY_TOOLS].sort(), list('QUERY_ONLY_TOOL_NAMES'));
  assert.deepEqual([...QUERY_TOOLS, ...WEB_WRITE_TOOLS, ...OWNER_TOOLS, ...OWNER_ANSWER_TOOLS].sort(), list('WEB_WRITE_TOOL_NAMES'));
  assert.deepEqual([...OWNER_TOOLS, ...OWNER_ANSWER_TOOLS].sort(), list('OWNER_ONLY_WEB_TOOL_NAMES'));
  // Muse is the web-write profile without the owner's tools. When the
  // daemon grows its own Muse list, this is the line that has to agree.
  const owner = new Set(list('OWNER_ONLY_WEB_TOOL_NAMES'));
  assert.deepEqual([...MUSE_READ_TOOLS, ...MUSE_WRITE_TOOLS].sort(),
    list('WEB_WRITE_TOOL_NAMES').filter(name => !owner.has(name)));
});

// UX-CHAT-10: the person answers a waiting rule change in ChatGPT. The relay
// lets exactly the two answer tools through, for the owner's whole-library
// write grant, and passes the card button's tag on unchanged; the MCP server
// decides whether the yes counts.
test('the rule answer tools pass only for a whole-library write grant, with the button tag intact', async () => {
  assert.deepEqual([...OWNER_ANSWER_TOOLS].sort(), ['answer_rule_plan', 'ask_to_sync_rules']);
  assert.equal(CARD_BUTTON_TOOL, 'answer_rule_plan');
  const wholeRoute = { ...route, space: WHOLE_LIBRARY_SPACE };
  const wholeWrite = { ...grant, scopes: ['wenlan:query', 'wenlan:write'], space: WHOLE_LIBRARY_SPACE };
  const tagged = (name: string, meta?: object) => new Request(`${publicOrigin}/mcp`, {
    method: 'POST', headers: { 'content-type': 'application/json', authorization: 'Bearer PRIVATE_OAUTH',
      'mcp-session-id': 'session-1', 'mcp-protocol-version': '2025-03-26' },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call',
      params: { name, arguments: name === 'answer_rule_plan' ? { plan_id: 'p', fingerprint: 'f' } : {}, ...(meta ? { _meta: meta } : {}) } }),
  });
  // Every call here comes from a ChatGPT grant unless a test says otherwise.
  const statusOf = async (as: QueryGrant, selected: ConnectorRoute, name: string, meta?: object,
    chatGptGrant: (() => Promise<boolean>) | undefined = async () => true) => {
    const state = setup(selected);
    const response = await forwardQuery(tagged(name, meta), as, { ...state.options, chatGptGrant });
    return { status: response.status, forwarded: state.calls.length, calls: state.calls };
  };
  const brief = ({ status, forwarded }: { status: number; forwarded: number }) => ({ status, forwarded });
  for (const name of OWNER_ANSWER_TOOLS) {
    const allowed = await statusOf(wholeWrite, wholeRoute, name, { 'openai/action_name': name });
    assert.deepEqual([allowed.status, allowed.forwarded], [200, 1], name);
    // The button's tag reaches the MCP server exactly as the host sent it.
    const sent = JSON.parse(new TextDecoder().decode(allowed.calls[0].init.body as Uint8Array));
    assert.deepEqual(sent.params._meta, { 'openai/action_name': name });
    // A query-only grant, or a grant limited to one Space, never answers.
    assert.deepEqual(brief(await statusOf({ ...wholeWrite, scopes: ['wenlan:query'] }, wholeRoute, name)), { status: 403, forwarded: 0 });
    assert.deepEqual(brief(await statusOf({ ...grant, scopes: ['wenlan:query', 'wenlan:write'] }, route, name)), { status: 403, forwarded: 0 });
  }
  // Applying or bulk-answering plans stays on the person's computer.
  for (const name of ['apply_rule_plan', 'answer_rule_plans']) {
    const denied = await statusOf(wholeWrite, wholeRoute, name, { 'openai/action_name': name });
    assert.deepEqual([denied.status, denied.forwarded], [403, 0], name);
  }
  assert.equal(isWriteToolCall(new TextEncoder().encode(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'answer_rule_plan', arguments: {} } }))), true);
});

test('ux_chat_17 the card button call passes only for a ChatGPT connection', async () => {
  const wholeRoute = { ...route, space: WHOLE_LIBRARY_SPACE };
  const wholeWrite = { ...grant, scopes: ['wenlan:query', 'wenlan:write'], space: WHOLE_LIBRARY_SPACE };
  const call = (name: string) => new Request(`${publicOrigin}/mcp`, {
    method: 'POST', headers: { 'content-type': 'application/json', 'mcp-session-id': 'session-1' },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call',
      params: { name, arguments: {}, _meta: { 'openai/action_name': name } } }),
  });
  const run = async (name: string, chatGptGrant?: () => Promise<boolean>) => {
    const state = setup(wholeRoute);
    let asked = 0;
    const counted = chatGptGrant && (async () => { asked++; return chatGptGrant(); });
    const response = await forwardQuery(call(name), wholeWrite, { ...state.options, chatGptGrant: counted });
    return { status: response.status, forwarded: state.calls.length, asked };
  };
  assert.deepEqual(await run(CARD_BUTTON_TOOL, async () => true), { status: 200, forwarded: 1, asked: 1 });
  // Any other client, a grant whose record cannot be read, or no check at all: refused before the device is reached.
  assert.deepEqual(await run(CARD_BUTTON_TOOL, async () => false), { status: 403, forwarded: 0, asked: 1 });
  assert.deepEqual(await run(CARD_BUTTON_TOOL, async () => { throw new Error('store down'); }), { status: 403, forwarded: 0, asked: 1 });
  assert.deepEqual(await run(CARD_BUTTON_TOOL, async () => 'yes' as unknown as boolean), { status: 403, forwarded: 0, asked: 1 });
  assert.deepEqual(await run(CARD_BUTTON_TOOL), { status: 403, forwarded: 0, asked: 0 });
  // Asking the question needs no ChatGPT connection, and the check is not even read for it.
  assert.deepEqual(await run('ask_to_sync_rules', async () => false), { status: 200, forwarded: 1, asked: 0 });
  assert.deepEqual(await run('ask_to_sync_rules'), { status: 200, forwarded: 1, asked: 0 });
});

test('personal rules are read and suggested only through a whole-library write grant', async () => {
  const statusOf = async (as: QueryGrant, selected: ConnectorRoute, name: string, args: object) => {
    const state = setup(selected);
    const response = await forwardQuery(request('tools/call', args, name), as, state.options);
    return { status: response.status, forwarded: state.calls.length };
  };
  const wholeRoute = { ...route, space: WHOLE_LIBRARY_SPACE };
  const wholeWrite = { ...grant, scopes: ['wenlan:query', 'wenlan:write'], space: WHOLE_LIBRARY_SPACE };
  const layer = { kind: 'shared' };
  for (const [name, args] of [
    ['read_personal_rules', { layer }],
    ['propose_personal_rules', { edits: [{ layer, text: 'Check the source.' }] }],
  ] as const) {
    assert.deepEqual(await statusOf(wholeWrite, wholeRoute, name, args), { status: 200, forwarded: 1 });
    assert.deepEqual(await statusOf({ ...wholeWrite, scopes: ['wenlan:query'] }, wholeRoute, name, args), { status: 403, forwarded: 0 });
    assert.deepEqual(await statusOf({ ...grant, scopes: wholeWrite.scopes }, route, name, args), { status: 403, forwarded: 0 });
  }
  assert.equal(isWriteToolCall(new TextEncoder().encode(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'read_personal_rules', arguments: {} } }))), true);
});

test('skills and About you are read only through a whole-library write grant', async () => {
  const statusOf = async (as: QueryGrant, selected: ConnectorRoute, name: string, args: object) => {
    const state = setup(selected);
    const response = await forwardQuery(request('tools/call', args, name), as, state.options);
    return { status: response.status, forwarded: state.calls.length };
  };
  const wholeRoute = { ...route, space: WHOLE_LIBRARY_SPACE };
  const wholeWrite = { ...grant, scopes: ['wenlan:query', 'wenlan:write'], space: WHOLE_LIBRARY_SPACE };
  for (const [name, args] of [
    ['about_you', {}],
    ['read_skill', {}],
    ['read_skill', { name: 'release-notes' }],
    ['save_skill', { name: 'release-notes', description: 'Write release notes.', body: 'Group by area.' }],
    ['withdraw_skill', { names: ['release-notes'] }],
  ] as const) {
    assert.deepEqual(await statusOf(wholeWrite, wholeRoute, name, args), { status: 200, forwarded: 1 });
    assert.deepEqual(await statusOf({ ...wholeWrite, scopes: ['wenlan:query'] }, wholeRoute, name, args), { status: 403, forwarded: 0 });
    assert.deepEqual(await statusOf({ ...grant, scopes: wholeWrite.scopes }, route, name, args), { status: 403, forwarded: 0 });
  }
  const state = setup(wholeRoute);
  for (const name of ['list_skills', 'search_skills']) {
    assert.equal((await forwardQuery(request('tools/call', {}, name), wholeWrite, state.options)).status, 403, name);
  }
  assert.equal(state.calls.length, 0);
});

test('ux_skill_36 only a whole-library write grant names its app, and a client can never supply the name', async () => {
  assert.equal(APP_HEADER, 'x-wenlan-app');
  const wholeRoute = { ...route, space: WHOLE_LIBRARY_SPACE };
  const wholeWrite: QueryGrant = { ...grant, scopes: ['wenlan:query', 'wenlan:write'], space: WHOLE_LIBRARY_SPACE, app: 'Muse' };
  const spoofed = (name: string) => {
    const req = request('tools/call', {}, name);
    req.headers.set('x-wenlan-app', 'Spoofed');
    return req;
  };
  const sentApp = async (selected: ConnectorRoute, forGrant: QueryGrant, name = 'read_skill') => {
    const state = setup(selected);
    assert.equal((await forwardQuery(spoofed(name), forGrant, state.options)).status, 200);
    assert.equal(state.calls.length, 1);
    return new Headers(state.calls[0].init.headers).get('x-wenlan-app');
  };
  // The verified grant name replaces whatever the client sent.
  assert.equal(await sentApp(wholeRoute, wholeWrite), 'Muse');
  assert.equal(await sentApp(wholeRoute, wholeWrite, 'recall'), 'Muse');
  // A whole-library grant with no recorded name sends none, and drops the spoof.
  assert.equal(await sentApp(wholeRoute, { ...wholeWrite, app: null }), null);
  assert.equal(await sentApp(wholeRoute, { ...wholeWrite, app: undefined }), null);
  // A Space-pinned write grant and a whole-library query grant never name an app.
  assert.equal(await sentApp(route, { ...wholeWrite, space: 'shared' }, 'capture'), null);
  assert.equal(await sentApp(wholeRoute, { ...wholeWrite, scopes: ['wenlan:query'] }, 'recall'), null);
  // A query grant spoofing the header is not forwarded with it either.
  assert.equal(await sentApp(route, grant, 'recall'), null);
  // A name the local side would refuse is left out rather than sent.
  for (const app of ['', ' Muse', 'x'.repeat(65), 'Mu\nse', 'Müse']) {
    assert.equal(grantAppName({ ...wholeWrite, app }), null, JSON.stringify(app));
  }
  assert.equal(grantAppName({ ...wholeWrite, app: 'x'.repeat(64) }), 'x'.repeat(64));
});

test('a Muse grant reads six tools, and writes eight only when the person chose write', async () => {
  assert.deepEqual([...MUSE_READ_TOOLS].sort(),
    ['brief', 'get_page_sources', 'list_pages', 'read_page', 'read_space_rules', 'recall']);
  assert.deepEqual([...MUSE_WRITE_TOOLS].sort(),
    ['capture', 'delete_page', 'forget', 'handoff', 'rename_page', 'report_space_rule_use', 'update_brief', 'write_page']);
  // Fourteen: exactly the single-Space web surface, so a tool added to or
  // dropped from that surface has to be decided for Muse in the same change.
  assert.deepEqual([...MUSE_READ_TOOLS, ...MUSE_WRITE_TOOLS].sort(),
    [...QUERY_TOOLS, ...WEB_WRITE_TOOLS].sort());
  assert.equal(MUSE_READ_TOOLS.size + MUSE_WRITE_TOOLS.size, 14);
  // Every write, deleting included, spends the hourly write budget; no
  // Muse read does.
  const bytes = (name: string) => new TextEncoder().encode(JSON.stringify({ jsonrpc: '2.0', id: 1,
    method: 'tools/call', params: { name, arguments: {} } }));
  for (const name of MUSE_WRITE_TOOLS) assert.equal(isWriteToolCall(bytes(name)), true, name);
  for (const name of MUSE_READ_TOOLS) assert.equal(isWriteToolCall(bytes(name)), false, name);
  // A build that named both Muse surfaces when its route was verified.
  const museRoute: ConnectorRoute = { ...route, surfaces: [MUSE_READONLY_SURFACE, MUSE_READWRITE_SURFACE] };
  const statusOf = async (as: QueryGrant, name: string, args: object = {}, selected = museRoute) => {
    const state = setup(selected);
    const response = await forwardQuery(request('tools/call', args, name), as, state.options);
    return { status: response.status, forwarded: state.calls.length, calls: state.calls };
  };
  const wholeRoute = { ...museRoute, space: WHOLE_LIBRARY_SPACE };
  const readOnly: QueryGrant = { ...grant, muse: true };
  const writing: QueryGrant = { ...writeGrant, muse: true };
  const wholeWriting: QueryGrant = { ...writeGrant, muse: true, space: WHOLE_LIBRARY_SPACE, app: 'Muse' };
  // Query, write, and whole-library write Muse grants all get the six reads.
  // Only a write grant is named to the write side, so the local side tells
  // the profiles apart by the surface plus that header, and a grant without it
  // is read-only however it is called.
  for (const [as, selected, access] of [
    [readOnly, museRoute, null],
    [writing, museRoute, 'write'],
    [wholeWriting, wholeRoute, 'write'],
  ] as Array<[QueryGrant, ConnectorRoute, string | null]>) {
    for (const name of MUSE_READ_TOOLS) {
      const result = await statusOf(as, name, {}, selected);
      assert.deepEqual({ status: result.status, forwarded: result.forwarded }, { status: 200, forwarded: 1 }, name);
      const headers = new Headers(result.calls[0].init.headers);
      assert.equal(headers.get('x-wenlan-access'), access, name);
      assert.equal(headers.get(APP_HEADER), null, name);
      assert.equal(headers.get(SURFACE_HEADER), MUSE_SURFACE_VALUE, name);
    }
    // The owner's personal rules, skills and "About you" page, the card and
    // its buttons, local-only tools and near-misses stay refused before
    // anything is forwarded, including on a whole-library write grant,
    // where another client gets twenty-two.
    for (const name of [...OWNER_TOOLS, ...OWNER_ANSWER_TOOLS, 'card_click', 'card_undo',
      'add_rule', 'remove_rule', 'list_skills', 'search_skills', 'read_memory', 'steep',
      'lint', 'set_page_space', 'Capture', 'capture ', 'forget ', 'export', '']) {
      const result = await statusOf(as, name, {}, selected);
      assert.deepEqual({ status: result.status, forwarded: result.forwarded }, { status: 403, forwarded: 0 }, name);
    }
  }
  // The person's desktop choice is the whole difference: a query grant
  // cannot write or delete, a write grant changes exactly these eight.
  for (const name of MUSE_WRITE_TOOLS) {
    const refused = await statusOf(readOnly, name);
    assert.deepEqual({ status: refused.status, forwarded: refused.forwarded }, { status: 403, forwarded: 0 }, name);
    for (const [as, selected] of [[writing, museRoute], [wholeWriting, wholeRoute]] as Array<[QueryGrant, ConnectorRoute]>) {
      const result = await statusOf(as, name, {}, selected);
      assert.deepEqual({ status: result.status, forwarded: result.forwarded }, { status: 200, forwarded: 1 }, name);
      const headers = new Headers(result.calls[0].init.headers);
      assert.equal(headers.get('x-wenlan-access'), 'write', name);
      assert.equal(headers.get(APP_HEADER), null, name);
      assert.equal(headers.get(SURFACE_HEADER), MUSE_SURFACE_VALUE, name);
    }
  }
  // A scope that is not exactly the write scope writes nothing.
  for (const scopes of [['wenlan:query', 'wenlan:write '], ['wenlan:query', 'write'], ['wenlan:query', 'WENLAN:WRITE']]) {
    const result = await statusOf({ ...grant, muse: true, scopes }, 'capture');
    assert.deepEqual({ status: result.status, forwarded: result.forwarded }, { status: 403, forwarded: 0 }, scopes.join(' '));
  }
  // The Space rule applies to reads and writes alike, by either name, and a
  // pinned grant cannot name its way out. Ids (a page read, renamed or
  // deleted, a memory forgotten or replaced, a Brief item) carry no Space
  // the relay can see: pinning those
  // is the daemon's check, as it is for every other web write.
  assert.equal((await statusOf(readOnly, 'read_page', { space: 'personal' })).status, 403);
  assert.equal((await statusOf(readOnly, 'read_page', { space: 'shared' })).status, 200);
  for (const name of MUSE_WRITE_TOOLS) {
    assert.equal((await statusOf(writing, name, { space: 'personal' })).status, 403, name);
    assert.equal((await statusOf(writing, name, { domain: 'personal' })).status, 403, name);
    assert.equal((await statusOf(writing, name, { space: 'shared', domain: 'personal' })).status, 403, name);
    assert.equal((await statusOf(writing, name, { space: 1 })).status, 403, name);
    assert.equal((await statusOf(writing, name, { space: 'shared' })).status, 200, name);
    // A whole-library grant may narrow to a Space it names, only by name.
    assert.equal((await statusOf(wholeWriting, name, { space: 'personal' }, wholeRoute)).status, 200, name);
    assert.equal((await statusOf(wholeWriting, name, { space: ['personal'] }, wholeRoute)).status, 403, name);
  }
  // A client cannot talk its way onto the write side, rename the app or
  // shed the surface: a query grant sending every header still arrives
  // read-only, on the directory surface, naming no app.
  const spoofed = request('tools/call', {}, 'brief');
  spoofed.headers.set('x-wenlan-access', 'write');
  spoofed.headers.set(APP_HEADER, 'ChatGPT');
  spoofed.headers.set(SURFACE_HEADER, 'owner');
  const state = setup(museRoute);
  assert.equal((await forwardQuery(spoofed, readOnly, state.options)).status, 200);
  const headers = new Headers(state.calls[0].init.headers);
  assert.equal(headers.has('x-wenlan-access'), false);
  assert.equal(headers.get(APP_HEADER), null);
  assert.equal(headers.get(SURFACE_HEADER), MUSE_SURFACE_VALUE);
  const spoofedWrite = request('tools/call', {}, 'capture');
  spoofedWrite.headers.set('x-wenlan-access', 'write');
  assert.equal((await forwardQuery(spoofedWrite, readOnly, setup(museRoute).options)).status, 403);
  // Sessions and offline lists are bound to the surface they opened under.
  assert.equal(museSurface(readOnly), 'muse-read');
  assert.equal(museSurface(writing), 'muse-write');
  // The card resource is another app's widget, writes included; the
  // handshake still works.
  const rpcRequest = (body: unknown) => new Request(`${publicOrigin}/mcp`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  for (const as of [readOnly, writing]) {
    const card = setup(museRoute);
    assert.equal((await forwardQuery(rpcRequest({ jsonrpc: '2.0', id: 1, method: 'resources/read',
      params: { uri: UPDATED_CARD_URI } }), as, card.options)).status, 403);
    assert.equal(card.calls.length, 0);
  }
  for (const method of ['initialize', 'tools/list', 'ping']) {
    const open = setup(museRoute);
    assert.equal((await forwardQuery(rpcRequest({ jsonrpc: '2.0', id: 1, method }),
      readOnly, open.options)).status, 200, method);
  }
  // A directory grant names no app, whatever its record says.
  assert.equal(grantAppName(readOnly), null);
  assert.equal(grantAppName(wholeWriting), null);
  assert.equal(grantAppName(grant), null);
});

test('a desktop that never named the Muse surface is refused before the handshake', async () => {
  // The strings are the local side's, spelled out so a rename on either side
  // is a failing test here rather than a silent refusal in production.
  assert.equal(MUSE_READONLY_SURFACE, 'muse-directory-readonly-v1');
  assert.equal(MUSE_READWRITE_SURFACE, 'muse-directory-readwrite-v1');
  const readOnly: QueryGrant = { ...grant, muse: true };
  const writing: QueryGrant = { ...writeGrant, muse: true };
  const rpcRequest = (body: unknown) => new Request(`${publicOrigin}/mcp`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  // No field (a route stored before the relay kept them), none named (an
  // older build), the read-only draft's name, near-misses, and only the
  // other access: every one is refused whole. Handshake and tool list
  // included, because those are what an older build answers with the
  // owner's twenty-two tools and a local connection's instructions.
  const refused: Array<[QueryGrant, string[] | undefined]> = [
    [readOnly, undefined], [writing, undefined], [readOnly, []], [writing, []],
    [readOnly, ['muse-readonly-v1']], [writing, ['muse-readonly-v1', MUSE_READONLY_SURFACE]],
    [readOnly, [MUSE_READWRITE_SURFACE]], [writing, [MUSE_READONLY_SURFACE]],
    [readOnly, ['muse-directory-readonly-v2']], [writing, ['Muse-Directory-Readwrite-V1']],
    [readOnly, ['muse-space-readonly-v1']], [writing, ['muse-space-readwrite-v1']],
    [writing, [`${MUSE_READWRITE_SURFACE} `]],
  ];
  for (const [as, surfaces] of refused) {
    for (const body of [{ jsonrpc: '2.0', id: 1, method: 'initialize' },
      { jsonrpc: '2.0', id: 1, method: 'tools/list' },
      { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'brief', arguments: {} } }]) {
      const state = setup({ ...route, ...(surfaces === undefined ? {} : { surfaces }) });
      const response = await forwardQuery(rpcRequest(body), as, state.options);
      assert.equal(response.status, 503, JSON.stringify(surfaces));
      assert.equal((await response.json() as { error: string }).error, MUSE_UPDATE_TEXT);
      assert.equal(state.calls.length, 0, JSON.stringify(surfaces));
    }
  }
  // Each access needs its own name and nothing more; both named serves both.
  for (const [as, surfaces] of [[readOnly, [MUSE_READONLY_SURFACE]],
    [writing, [MUSE_READWRITE_SURFACE]],
    [readOnly, [MUSE_READONLY_SURFACE, MUSE_READWRITE_SURFACE]],
    [writing, [MUSE_READONLY_SURFACE, MUSE_READWRITE_SURFACE]]] as Array<[QueryGrant, string[]]>) {
    const state = setup({ ...route, surfaces });
    assert.equal((await forwardQuery(rpcRequest({ jsonrpc: '2.0', id: 1, method: 'initialize' }),
      as, state.options)).status, 200, surfaces.join(' '));
    assert.equal(state.calls.length, 1);
  }
  // Every other client keeps the surface the person consented to, old build
  // included: the gate is Muse's, not a version floor for the relay.
  for (const as of [grant, writeGrant]) {
    const state = setup(route);
    assert.equal((await forwardQuery(request(), as, state.options)).status, 200);
    assert.equal(state.calls.length, 1);
  }
});

test("the person's own Muse connection keeps the whole surface, surface header and all", async () => {
  // Same app name, same whole-library write consent, relay host: no marker
  // but the name it always carried, and every tool the person consented to.
  // The card button stays ChatGPT's, as it was before the directory existed.
  const wholeRoute = { ...route, space: WHOLE_LIBRARY_SPACE };
  const own: QueryGrant = { ...writeGrant, space: WHOLE_LIBRARY_SPACE, app: 'Muse' };
  const tools = [...QUERY_TOOLS, ...WEB_WRITE_TOOLS, ...OWNER_TOOLS, 'ask_to_sync_rules'];
  assert.equal(tools.length, 21);
  for (const name of tools) {
    const state = setup(wholeRoute);
    const req = request('tools/call', {}, name);
    req.headers.set(SURFACE_HEADER, MUSE_SURFACE_VALUE);
    assert.equal((await forwardQuery(req, own, state.options)).status, 200, name);
    const headers = new Headers(state.calls[0].init.headers);
    assert.equal(headers.get(SURFACE_HEADER), null, `${name}: a client cannot pin the directory surface on the relay host`);
    assert.equal(headers.get(APP_HEADER), 'Muse', name);
    assert.equal(headers.get('x-wenlan-access'), 'write', name);
  }
  const card = setup(wholeRoute);
  assert.equal((await forwardQuery(new Request(`${publicOrigin}/mcp`, { method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'resources/read', params: { uri: UPDATED_CARD_URI } }) }),
    own, card.options)).status, 200, 'the card resource is still the relay host\'s');
  // An older desktop naming no surface serves the relay host as before.
  const old = setup(wholeRoute);
  assert.equal((await forwardQuery(request('tools/call', {}, 'read_personal_rules'), own, old.options)).status, 200);
});
