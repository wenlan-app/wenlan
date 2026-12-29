// SPDX-License-Identifier: Apache-2.0
// Opt-in daemon-only reverse relay lane. Never part of the default test suite.
import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';
import { createRequire } from 'node:module';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { createServer as createNetServer } from 'node:net';
import { mkdtemp, mkdir, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';
import { prepareNewDeviceSampleAccount } from '../src/sample-account.ts';

const binDir = process.env.WENLAN_NATIVE_BIN_DIR;
const toolchain = process.env.WENLAN_RELAY_TOOLCHAIN;
assert.equal(process.env.WENLAN_RUN_DAEMON_RELAY_LIVE, '1', 'set the explicit opt-in WENLAN_RUN_DAEMON_RELAY_LIVE=1');
assert.equal(process.env.WENLAN_NO_AUTOSTART, '1', 'WENLAN_NO_AUTOSTART=1 is required');
assert(binDir && resolve(binDir) === binDir, 'WENLAN_NATIVE_BIN_DIR must be an absolute path');
assert(toolchain && resolve(toolchain) === toolchain, 'WENLAN_RELAY_TOOLCHAIN must be an absolute path');
assert.notEqual(process.platform, 'win32', 'this process and SIGTERM lane is POSIX-only');
const requireTool = createRequire(join(toolchain, 'package.json'));
const { Miniflare } = requireTool('miniflare');
const { build } = requireTool('esbuild');
const { WebSocketServer } = requireTool('ws');

const publicOrigin = 'https://relay.wenlan.app';
const profileDirName = 'relay-v1';
const workerEntry = fileURLToPath(new URL('../src/worker.ts', import.meta.url));

async function freePort() {
  const server = createNetServer();
  await new Promise((resolveListen, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolveListen));
  const port = server.address().port;
  await new Promise(resolveClose => server.close(resolveClose));
  return port;
}

function start(binary, args, env, cwd) {
  const child = spawn(binary, args, { env, cwd, stdio: ['ignore', 'pipe', 'pipe'] });
  let tail = '';
  let spawnError;
  for (const stream of [child.stdout, child.stderr]) stream.on('data', bytes => { tail = (tail + bytes).slice(-16_000); });
  const exited = new Promise(resolveExit => {
    child.once('error', error => { spawnError = error; resolveExit({ error }); });
    child.once('exit', (code, signal) => resolveExit({ code, signal }));
  });
  return { child, exited, tail: () => tail, error: () => spawnError };
}

async function stop(task) {
  if (!task) return;
  if (task.child.exitCode === null && task.child.signalCode === null) task.child.kill('SIGTERM');
  const result = await Promise.race([task.exited, delay(10_000, null, { ref: false })]);
  if (!result) {
    task.child.kill('SIGKILL');
    await task.exited;
    throw new Error('owned daemon required forced termination');
  }
  assert.deepEqual(result, { code: 0, signal: null }, `owned process did not exit cleanly: ${task.tail()}`);
}

async function waitForGone(pid) {
  const deadline = Date.now() + 5000;
  while (Date.now() < deadline) {
    try { process.kill(pid, 0); }
    catch (error) { if (error.code === 'ESRCH') return; throw error; }
    await delay(50);
  }
  assert.fail(`owned child process ${pid} remained alive`);
}

async function waitForPort(url, task) {
  const deadline = Date.now() + 30_000;
  while (Date.now() < deadline) {
    assert.equal(task.error(), undefined, `owned process failed to start: ${task.tail()}`);
    assert.equal(task.child.exitCode, null, `owned process exited early: ${task.tail()}`);
    assert.equal(task.child.signalCode, null, `owned process was signalled early: ${task.tail()}`);
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(800) });
      if (response.ok) { await response.arrayBuffer(); return; }
      await response.body?.cancel();
    } catch { /* listener is still starting */ }
    await delay(100);
  }
  assert.fail(`readiness deadline for ${url}: ${task.tail()}`);
}

async function readJson(url, headers = {}, method = 'GET') {
  const response = await fetch(url, { headers, method, ...(method === 'POST' ? { body: '{}' } : {}), signal: AbortSignal.timeout(2000) });
  const body = await response.text();
  assert.equal(response.status, 200, `${url} returned ${response.status}: ${body}`);
  return JSON.parse(body);
}

async function waitConnected(daemonUrl, personHeaders, daemon) {
  const deadline = Date.now() + 60_000;
  let last;
  while (Date.now() < deadline) {
    assert.equal(daemon.child.exitCode, null, `daemon exited while connecting: ${daemon.tail()}`);
    assert.equal(daemon.child.signalCode, null, `daemon was signalled while connecting: ${daemon.tail()}`);
    try {
      last = await readJson(`${daemonUrl}/api/remote-link/status`, personHeaders);
      if (last.status === 'connected' || Object.hasOwn(last, 'Connected') || last === 'Connected') return last;
      if (last.kind === 'connected') return last;
    } catch { /* daemon may be restarting */ }
    await delay(250);
  }
  assert.fail(`remote-link did not reconnect; last status=${JSON.stringify(last)}; ${daemon.tail()}`);
}

async function waitRetrying(daemonUrl, personHeaders, daemon) {
  const deadline = Date.now() + 15_000;
  let last;
  while (Date.now() < deadline) {
    assert.equal(daemon.child.exitCode, null, `daemon exited during relay outage: ${daemon.tail()}`);
    try {
      last = await readJson(`${daemonUrl}/api/remote-link/status`, personHeaders);
      if (last.status === 'retrying') return last;
    } catch { /* status remains local to the daemon */ }
    await delay(200);
  }
  assert.fail(`relay outage never produced retrying status: ${JSON.stringify(last)}`);
}

function mcpHeaders(token, session) {
  return { authorization: `Bearer ${token}`, accept: 'application/json, text/event-stream',
    'content-type': 'application/json', 'mcp-protocol-version': '2025-06-18',
    ...(session ? { 'mcp-session-id': session } : {}) };
}

async function mcpResult(response, id) {
  const text = await response.text();
  assert.equal(response.status, 200, `MCP HTTP ${response.status}: ${text}`);
  const messages = response.headers.get('content-type')?.startsWith('text/event-stream')
    ? text.split('\n').filter(line => line.startsWith('data:')).map(line => line.slice(5).trim())
      .filter(Boolean).map(line => JSON.parse(line))
    : [JSON.parse(text)];
  const message = messages.find(item => item.id === id);
  assert(message, `MCP JSON-RPC response ${id} missing`);
  assert.equal(message.error, undefined, JSON.stringify(message.error));
  return message.result;
}

async function relayToolsList(runtime, accessToken) {
  const url = `${publicOrigin}/mcp`;
  const request = (body, session) => runtime.dispatchFetch(url, { method: 'POST', credentials: 'omit', redirect: 'manual',
    headers: mcpHeaders(accessToken, session), body: JSON.stringify(body), signal: AbortSignal.timeout(10_000) });
  const initialized = await request({ jsonrpc: '2.0', id: 1, method: 'initialize', params: {
      protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'daemon-relay-live', version: '1' },
    } });
  const init = await mcpResult(initialized, 1);
  assert(init.serverInfo?.name, 'protected MCP backend answered initialize');
  const session = initialized.headers.get('mcp-session-id');
  assert(session, 'protected MCP backend returned a session');
  const notice = await request({ jsonrpc: '2.0', method: 'notifications/initialized' }, session);
  assert.equal(notice.status, 202, await notice.text());
  const tools = await request({ jsonrpc: '2.0', id: 2, method: 'tools/list' }, session);
  const listed = await mcpResult(tools, 2);
  assert(Array.isArray(listed.tools) && listed.tools.length > 0, 'query-only MCP tool list is non-empty');
  return listed.tools.map(tool => tool.name).sort();
}

async function pairSampleAccount(runtime, account, password) {
  const call = (path, init = {}) => runtime.dispatchFetch(`${publicOrigin}${path}`, {
    credentials: 'omit', redirect: 'manual', ...init });
  const post = (path, body, headers = {}) => call(path, { method: 'POST',
    headers: { 'content-type': 'application/json', ...headers }, body: JSON.stringify(body) });
  const redirectUri = 'https://client.example/callback';
  const registered = await post('/oauth/register', { client_name: 'Daemon relay live fixture',
    redirect_uris: [redirectUri], grant_types: ['authorization_code', 'refresh_token'],
    response_types: ['code'], token_endpoint_auth_method: 'none' });
  assert.equal(registered.status, 201, await registered.clone().text());
  const client = await registered.json();
  const verifier = randomBytes(32).toString('base64url');
  const challenge = createHash('sha256').update(verifier).digest('base64url');
  const query = new URLSearchParams({ response_type: 'code', client_id: client.client_id,
    redirect_uri: redirectUri, resource: `${publicOrigin}/mcp`, scope: 'wenlan:query',
    code_challenge_method: 'S256', code_challenge: challenge });
  const authorization = await call(`/authorize?${query}`);
  assert.equal(authorization.status, 303, await authorization.clone().text());
  const cookie = authorization.headers.get('set-cookie')?.split(';')[0];
  assert(cookie, 'Worker creates a pending browser pairing');
  const paired = await post('/pairing/sample', { username: account.username, password,
    approved: true, clientId: client.client_id, resource: `${publicOrigin}/mcp`, space: account.space, access: account.access ?? 'query' },
  { cookie, origin: publicOrigin, 'sec-fetch-site': 'same-origin' });
  assert.equal(paired.status, 200, await paired.clone().text());
  const callback = new URL((await paired.json()).redirectTo);
  assert.equal(callback.origin, 'https://client.example');
  const exchanged = await call('/oauth/token', { method: 'POST', headers: { 'content-type': 'application/x-www-form-urlencoded' },
    body: new URLSearchParams({ grant_type: 'authorization_code', code: callback.searchParams.get('code'),
      code_verifier: verifier, redirect_uri: redirectUri, client_id: client.client_id,
      resource: `${publicOrigin}/mcp` }).toString() });
  assert.equal(exchanged.status, 200, await exchanged.clone().text());
  const tokens = await exchanged.json();
  assert(typeof tokens.access_token === 'string' && tokens.access_token.length > 20, 'sample pairing issues an access token');
  return tokens.access_token;
}

async function main() {
  assert(await readFile(join(binDir, 'wenlan-server')).then(() => true, () => false), 'debug wenlan-server binary missing');
  assert(await readFile(join(binDir, 'wenlan-mcp')).then(() => true, () => false), 'debug wenlan-mcp binary missing');
  const scratch = await realpath(await mkdtemp(join(tmpdir(), 'wenlan-daemon-relay-live-')));
  const dataDir = join(scratch, 'library');
  const home = join(scratch, 'home');
  const pages = join(dataDir, 'pages');
  const profileDir = join(scratch, 'mcp-config', profileDirName);
  const daemonPort = await freePort();
  const bridgePort = await freePort();
  const token = randomBytes(32).toString('hex');
  const profile = { version: 1, revision: randomBytes(32).toString('hex'), relay_origin: publicOrigin,
    space: 'relay-live-review', backend_token: token, enabled: true };
  const env = { PATH: process.env.PATH, LANG: 'en_US.UTF-8', HOME: home, USERPROFILE: home,
    WENLAN_NO_AUTOSTART: '1', WENLAN_DATA_DIR: dataDir, WENLAN_REMOTE_LINK_DIR: profileDir,
    WENLAN_PORT: String(daemonPort), WENLAN_BIND_ADDR: `127.0.0.1:${daemonPort}`,
    WENLAN_SPACE: profile.space, WENLAN_RERANKER_MODE: 'off', WENLAN_MCP_CACHE_DIR: join(profileDir, 'mcp-cache'),
    WENLAN_DEV_RELAY_ORIGIN: `http://127.0.0.1:${bridgePort}`, WENLAN_TELEMETRY_DISABLED: '1',
    ...(process.env.TMPDIR ? { TMPDIR: process.env.TMPDIR } : {}) };
  let runtime;
  let runtimeOptions;
  let bridge;
  let sockets;
  let daemon;
  let unavailable = false;
  const ownedSockets = new Set();
  try {
    await mkdir(pages, { recursive: true, mode: 0o700 });
    await mkdir(home, { recursive: true, mode: 0o700 });
    await mkdir(profileDir, { recursive: true, mode: 0o700 });
    await writeFile(join(dataDir, 'config.json'), JSON.stringify({ knowledge_path: pages,
      setup_completed: true, reranker_mode: 'off' }), { mode: 0o600, flag: 'wx' });
    const bundle = await build({ entryPoints: [workerEntry], bundle: true, write: false,
      format: 'esm', platform: 'browser', target: 'es2022', external: ['cloudflare:workers'],
      loader: { '.png': 'binary' } });
    runtimeOptions = { modules: true, script: bundle.outputFiles[0].text,
      compatibilityDate: '2026-09-08', compatibilityFlags: ['enable_request_signal'],
      host: '127.0.0.1', port: 0, bindings: { PUBLIC_ORIGIN: publicOrigin }, kvNamespaces: ['OAUTH_KV'],
      kvPersist: join(scratch, 'relay-kv'), durableObjectsPersist: join(scratch, 'relay-do'),
      durableObjects: { AUTHORITY: { className: 'RelayAuthority', useSQLite: true } } };
    runtime = new Miniflare(runtimeOptions);
    const enrollmentResponse = await runtime.dispatchFetch(`${publicOrigin}/devices/reverse`, {
      method: 'POST', credentials: 'omit', redirect: 'manual',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ backendToken: token, space: profile.space }),
    });
    assert.equal(enrollmentResponse.status, 201, await enrollmentResponse.clone().text());
    const enrollment = await enrollmentResponse.json();
    const credential = { id: enrollment.id, managementToken: enrollment.managementToken, expiresAt: enrollment.expiresAt };
    const sample = await prepareNewDeviceSampleAccount(credential, {
      username: 'daemon-reviewer', resource: `${publicOrigin}/mcp`, space: profile.space,
    });
    assert(sample, 'synthetic sample account is bound to the fresh reverse device');
    runtimeOptions = { ...runtimeOptions,
      bindings: { PUBLIC_ORIGIN: publicOrigin, SAMPLE_ACCOUNT: JSON.stringify(sample.account) } };
    await runtime.setOptions(runtimeOptions);
    // Unix protection uses the existing private JSON profile format. Save the
    // enrolled device before daemon startup so it reconnects from saved state.
    await writeFile(join(profileDir, 'connection.dat'), JSON.stringify({ ...profile, device: credential }),
      { mode: 0o600, flag: 'wx' });
    sockets = new WebSocketServer({ noServer: true });
    bridge = createServer(async (request, response) => {
      if (unavailable) { response.writeHead(503).end('synthetic relay outage'); return; }
      try {
        const chunks = [];
        let length = 0;
        for await (const chunk of request) {
          length += chunk.length;
          if (length > 64 * 1024) { response.writeHead(413).end(); return; }
          chunks.push(chunk);
        }
        const headers = new Headers();
        for (const [key, value] of Object.entries(request.headers)) {
          if (['host', 'connection', 'content-length', 'transfer-encoding'].includes(key) || value === undefined) continue;
          for (const item of Array.isArray(value) ? value : [value]) headers.append(key, item);
        }
        const result = await runtime.dispatchFetch(`${publicOrigin}${request.url}`, { method: request.method,
          headers, credentials: 'omit', redirect: 'manual', body: length ? Buffer.concat(chunks) : undefined });
        response.writeHead(result.status, Object.fromEntries(result.headers));
        response.end(Buffer.from(await result.arrayBuffer()));
      } catch (error) {
        response.writeHead(503).end('Miniflare bridge failed');
      }
    });
    const upgraded = new WeakMap();
    sockets.on('headers', (headers, request) => {
      const connectionId = upgraded.get(request);
      if (connectionId) headers.push(`x-wenlan-connection-id: ${connectionId}`);
    });
    bridge.on('upgrade', async (request, socket, head) => {
      socket.on('error', () => {});
      console.error(`bridge upgrade attempt: ${new Date().toISOString()} unavailable=${unavailable}`);
      if (unavailable) { socket.end('HTTP/1.1 503 Synthetic relay outage\r\nContent-Length: 0\r\nConnection: close\r\n\r\n'); return; }
      try {
        const headers = new Headers();
        for (const [key, value] of Object.entries(request.headers)) {
          if (key === 'host' || value === undefined) continue;
          for (const item of Array.isArray(value) ? value : [value]) headers.append(key, item);
        }
        const result = await runtime.dispatchFetch(`${publicOrigin}${request.url}`, {
          method: 'GET', headers, credentials: 'omit', redirect: 'manual' });
        console.error(`bridge upgrade result: status=${result.status}`);
        if (result.status !== 101) {
          socket.end(`HTTP/1.1 ${result.status} Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n`);
          await result.body?.cancel(); return;
        }
        upgraded.set(request, result.headers.get('x-wenlan-connection-id'));
        sockets.handleUpgrade(request, socket, head, client => {
          ownedSockets.add(client);
          client.once('close', () => ownedSockets.delete(client));
          const peer = result.webSocket;
          peer.addEventListener('message', event => { if (client.readyState === 1) client.send(event.data); });
          peer.addEventListener('close', event => {
            console.error(`relay peer closed: code=${event.code} reason=${JSON.stringify(event.reason)}`);
            if (client.readyState === 1) {
              if (event.code === 1005 || event.code === 1006 || event.code === 1015) client.close();
              else client.close(event.code, event.reason);
            }
          });
          peer.addEventListener('error', () => client.close(1011));
          client.on('message', (data, binary) => { try { peer.send(binary ? data : data.toString()); } catch { client.close(1011); } });
          client.on('close', (code, reason) => {
            console.error(`daemon bridge socket closed: code=${code} reason=${JSON.stringify(reason.toString())}`);
            try {
              if (code === 1005 || code === 1006 || code === 1015) peer.close();
              else peer.close(code, reason.toString());
            } catch {}
          });
          client.on('error', () => { try { peer.close(1011); } catch {} });
          peer.accept();
        });
      } catch (error) {
        console.error(`bridge upgrade failed: ${error?.name}`);
        socket.destroy();
      }
    });
    await new Promise((resolveListen, reject) => { bridge.once('error', reject); bridge.listen(bridgePort, '127.0.0.1', resolveListen); });

    const startDaemon = async () => {
      const task = start(join(binDir, 'wenlan-server'), [], env, scratch);
      daemon = task;
      await waitForPort(`http://127.0.0.1:${daemonPort}/api/health`, task);
      return task;
    };
    const personKeyPath = join(dataDir, 'person.key');
    await startDaemon();
    const personKey = (await readFile(personKeyPath, 'utf8')).trim();
    const headers = { 'x-wenlan-caller': 'person', 'x-wenlan-person-key': personKey };
    const daemonUrl = `http://127.0.0.1:${daemonPort}`;
    await waitConnected(daemonUrl, headers, daemon);
    const accessToken = await pairSampleAccount(runtime, sample.account, sample.password);
    const linked = await readJson(`${daemonUrl}/api/remote-link/test`, { ...headers, 'content-type': 'application/json' }, 'POST');
    assert.equal(linked.connected, true, JSON.stringify(linked));

    const firstOwner = JSON.parse(await readFile(join(profileDir, 'query-owner.json'), 'utf8'));
    const saved = JSON.parse(await readFile(join(profileDir, 'connection.dat'), 'utf8'));
    assert.equal(saved.enabled, true);
    assert.equal(saved.device?.id, enrollment.id, 'pre-paired reverse device remains in the saved profile');
    assert.equal(saved.device?.managementToken, enrollment.managementToken);
    const names = await relayToolsList(runtime, accessToken);
    console.log(`PASS paired Worker MCP tools/list: ${names.length} tools`);

    // Stop the actual Worker runtime with persistent KV/DO state, observe the
    // daemon's retry status, then restore the same Worker state and reconnect.
    unavailable = true;
    for (const socket of ownedSockets) socket.terminate();
    await runtime.dispose();
    runtime = undefined;
    await waitRetrying(daemonUrl, headers, daemon);
    runtime = new Miniflare(runtimeOptions);
    await runtime.ready;
    unavailable = false;
    const reconnect = await waitConnected(daemonUrl, headers, daemon);
    assert(reconnect, 'relay retry returned to connected');
    const retryCheck = await readJson(`${daemonUrl}/api/remote-link/test`, { ...headers, 'content-type': 'application/json' }, 'POST');
    assert.equal(retryCheck.connected, true, JSON.stringify(retryCheck));
    assert.deepEqual(await relayToolsList(runtime, accessToken), names,
      'same paired MCP grant works after the relay retry');
    console.log('PASS relay outage retry and protected reconnect');

    await stop(daemon);
    await waitForGone(firstOwner.pid);
    daemon = undefined;
    await startDaemon();
    await waitConnected(daemonUrl, headers, daemon);
    const restarted = await readJson(`${daemonUrl}/api/remote-link/status`, headers);
    assert(restarted.status === 'connected' || Object.hasOwn(restarted, 'Connected') || restarted.kind === 'connected');
    const secondOwner = JSON.parse(await readFile(join(profileDir, 'query-owner.json'), 'utf8'));
    assert.notEqual(secondOwner.pid, firstOwner.pid, 'daemon restart owns a fresh MCP sidecar PID');
    const restartCheck = await readJson(`${daemonUrl}/api/remote-link/test`, { ...headers, 'content-type': 'application/json' }, 'POST');
    assert.equal(restartCheck.connected, true, JSON.stringify(restartCheck));
    assert.deepEqual(await relayToolsList(runtime, accessToken), names,
      'same paired MCP grant works after saved-profile daemon restart');
    await stop(daemon);
    await waitForGone(secondOwner.pid);
    daemon = undefined;
    console.log(`PASS saved-profile restart; daemon and MCP child PIDs ${firstOwner.pid}, ${secondOwner.pid} exited on SIGTERM`);
  } finally {
    try {
      if (daemon) {
        const ownerPath = join(profileDir, 'query-owner.json');
        const owner = await readFile(ownerPath, 'utf8').then(JSON.parse, () => null);
        await stop(daemon);
        if (owner?.pid) await waitForGone(owner.pid);
      }
    } finally {
      for (const socket of ownedSockets) socket.terminate();
      if (sockets) await new Promise(resolveClose => sockets.close(resolveClose));
      if (bridge?.listening) { bridge.closeAllConnections(); await new Promise(resolveClose => bridge.close(resolveClose)); }
      await runtime?.dispose();
      if (process.env.WENLAN_LIVE_KEEP_SCRATCH) console.error(`scratch kept: ${scratch}`);
      else await rm(scratch, { recursive: true, force: true });
    }
  }
}

await main();
