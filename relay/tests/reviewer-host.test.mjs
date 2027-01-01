// SPDX-License-Identifier: Apache-2.0
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { constants, createDecipheriv, createHash, generateKeyPairSync, privateDecrypt } from 'node:crypto';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { connect, ensureLibrary, installRelease, MEMORIES, RESTORE_AFTER_MS, RULE, seal } from '../reviewer/host.mjs';

test('only the private key opens the sealed login', () => {
  const { publicKey, privateKey } = generateKeyPairSync('rsa', { modulusLength: 2048,
    publicKeyEncoding: { type: 'spki', format: 'pem' }, privateKeyEncoding: { type: 'pkcs8', format: 'pem' } });
  const sealed = seal(publicKey, 'reviewer password');
  assert(!sealed.includes('reviewer password'));
  const [wrapped, iv, tag, body] = sealed.split('.').map(part => Buffer.from(part, 'base64'));
  const key = privateDecrypt({ key: privateKey, padding: constants.RSA_PKCS1_OAEP_PADDING, oaepHash: 'sha256' }, wrapped);
  const decipher = createDecipheriv('aes-256-gcm', key, iv).setAuthTag(tag);
  assert.equal(Buffer.concat([decipher.update(body), decipher.final()]).toString('utf8'), 'reviewer password');
});

test('the sample library is filled once and gets back only what was removed', async () => {
  const details = new Map();
  const calls = [];
  const rules = [];
  let spaces = [];
  const api = async (method, path, body) => {
    calls.push(`${method} ${path}`);
    if (path === '/api/spaces') { if (method === 'POST') spaces = [body]; return { spaces }; }
    if (path === '/api/memory/store') {
      const id = `mem_${details.size}`;
      details.set(id, { ...body, supersede_mode: 'archive' });
      return { source_id: id };
    }
    if (path.endsWith('/detail')) return { memory: details.get(path.split('/')[3]) };
    if (path.startsWith('/api/memory/restore/')) { details.get(path.split('/')[4]).supersede_mode = 'archive'; return {}; }
    return { id: 'page_1' };
  };
  const addRule = async text => { rules.push(text); };
  const state = await ensureLibrary({}, { api, addRule });
  assert.deepEqual(rules, [RULE]);
  assert.equal(details.size, MEMORIES.length);

  // A tester who just deleted it and reads it back must still find it gone:
  // nothing is put back on the check that first notices, or the next one.
  let at = 1_000_000;
  const now = () => at;
  details.get('mem_1').supersede_mode = 'evicted';
  for (const wait of [0, RESTORE_AFTER_MS - 1]) {
    at = 1_000_000 + wait;
    calls.length = 0;
    await ensureLibrary(state, { api, addRule, now });
    assert.deepEqual(calls.filter(call => call.includes('restore') || call.includes('/store')), [], `after ${wait}ms`);
    assert.equal(details.get('mem_1').supersede_mode, 'evicted');
  }
  // Gone long enough that no round is still reading it: the library heals.
  at = 1_000_000 + RESTORE_AFTER_MS;
  calls.length = 0;
  await ensureLibrary(state, { api, addRule, now });
  assert.deepEqual(calls.filter(call => call.includes('restore')), ['POST /api/memory/restore/mem_1']);
  assert.deepEqual(rules, [RULE]);
  // And a deletion after that starts its own wait, not the old one.
  details.get('mem_1').supersede_mode = 'evicted';
  at += 60_000;
  calls.length = 0;
  await ensureLibrary(state, { api, addRule, now });
  assert.deepEqual(calls.filter(call => call.includes('restore')), []);
});

test('a completed Brief item comes back after the same wait, beside what testers added', async () => {
  const calls = [];
  let brief = { active: [{ text: 'A tester wrote this' }], backlog: [{ text: 'Document offline fallback' }] };
  const api = async (method, path, body) => {
    calls.push([method, path, body]);
    if (path === '/api/spaces') return { spaces: [{ name: 'atlas-review' }] };
    if (path === '/api/brief' && method === 'POST') return { brief };
    if (path === '/api/brief') {
      for (const mutation of body.mutations) brief[mutation.state].push({ text: mutation.text });
      return {};
    }
    if (path.endsWith('/detail')) return { memory: { supersede_mode: 'archive' } };
    return { id: 'page_1' };
  };
  const state = { brief: true, rule: true, page: 'page_1',
    memories: { [MEMORIES[0].title]: 'mem_0', [MEMORIES[1].title]: 'mem_1' } };
  let at = 5_000_000;
  await ensureLibrary(state, { api, addRule: async () => {}, now: () => at });
  assert.deepEqual(calls.filter(([method]) => method === 'PATCH'), [], 'not during the round');
  at += RESTORE_AFTER_MS;
  await ensureLibrary(state, { api, addRule: async () => {}, now: () => at });
  const patches = calls.filter(([method]) => method === 'PATCH');
  assert.equal(patches.length, 1);
  // Only the seeded item that is gone, no summary, nothing removed.
  assert.deepEqual(patches[0][2].mutations, [{ kind: 'add', text: 'Use signed requests', state: 'active' }]);
  assert.equal(patches[0][2].summary, undefined);
  assert.deepEqual(brief.active.map(item => item.text), ['A tester wrote this', 'Use signed requests']);
  // Present again: later checks add no second copy.
  at += RESTORE_AFTER_MS * 4;
  await ensureLibrary(state, { api, addRule: async () => {}, now: () => at });
  assert.equal(calls.filter(([method]) => method === 'PATCH').length, 1);
  assert.deepEqual(calls.filter(([method]) => method === 'DELETE'), [], 'the host never deletes');
});

test('a failed lookup never saves a second copy', async () => {
  const state = { brief: true, rule: true, page: 'page_1', memories: { [MEMORIES[0].title]: 'mem_0', [MEMORIES[1].title]: 'mem_1' } };
  const calls = [];
  const api = async (method, path) => {
    calls.push(`${method} ${path}`);
    if (path === '/api/spaces') return { spaces: [{ name: 'atlas-review' }] };
    if (path === '/api/brief') return { brief: null };
    throw Object.assign(new Error('busy'), { status: 503 });
  };
  await assert.rejects(ensureLibrary(state, { api, addRule: async () => {} }), /busy/);
  assert.ok(calls.some(call => call.startsWith('GET /api/memory/')), 'the lookup itself failed');
  assert.deepEqual(calls.filter(call => /store|restore|PATCH|pages$/.test(call)), []);
});

test('enrollment is tried once, and not at all with an unusable key', async () => {
  const root = await mkdtemp(join(tmpdir(), 'wenlan-reviewer-host-'));
  try {
    const { publicKey } = generateKeyPairSync('rsa', { modulusLength: 2048,
      publicKeyEncoding: { type: 'spki', format: 'pem' }, privateKeyEncoding: { type: 'pkcs8', format: 'pem' } });
    let asked = 0;
    const refuse = async () => { asked++; return new Response(null, { status: 429 }); };
    await assert.rejects(connect(root, root, 'BEGIN PUBLIC KEY', refuse));
    assert.equal(asked, 0);
    await assert.rejects(connect(root, root, publicKey, refuse), /refused: 429/);
    await assert.rejects(connect(root, root, publicKey, refuse), /empty volume/);
    assert.equal(asked, 1);
    await rm(join(root, 'enrollment-tried'));
    const accept = async () => Response.json({ id: 'a'.repeat(64), managementToken: 'b'.repeat(64),
      expiresAt: Date.now() + 86_400_000, pendingUntil: 1 }, { status: 201 });
    await connect(root, root, publicKey, accept);
    const saved = JSON.parse(await readFile(join(root, 'connection.dat'), 'utf8'));
    assert.equal(saved.space, '*');
    assert.equal(saved.write_enabled, true);
    assert(!(await readFile(join(root, 'login.sealed'), 'utf8')).includes('password'));
  } finally { await rm(root, { recursive: true, force: true }); }
});

test('every start takes the newest release and a bad one leaves the old one running', async () => {
  const root = await mkdtemp(join(tmpdir(), 'reviewer-release-'));
  try {
    const release = async (tag, digest) => {
      await writeFile(join(root, 'wenlan-server'), tag);
      const archive = execFileSync('tar', ['-czf', '-', '-C', root, 'wenlan-server']);
      digest ??= `sha256:${createHash('sha256').update(archive).digest('hex')}`;
      const asset = { name: 'wenlan-linux-x64.tar.gz', digest, browser_download_url: 'https://example.test/archive' };
      const fetcher = async url => {
        fetcher.calls.push(url);
        return url === asset.browser_download_url ? new Response(archive) : Response.json({ tag_name: tag, assets: [asset] });
      };
      fetcher.calls = [];
      return fetcher;
    };
    const running = () => readFile(join(root, 'bin', 'wenlan-server'), 'utf8');

    await assert.rejects(installRelease(root, await release('v1', 'sha256:wrong')), /checksum mismatch/);
    const first = await release('v1');
    await installRelease(root, first);
    await installRelease(root, first);
    assert.equal(first.calls.filter(url => url.endsWith('/archive')).length, 1);
    await installRelease(root, await release('v2'));
    assert.equal(await running(), 'v2');
    await installRelease(root, await release('v3', 'sha256:wrong'));
    await installRelease(root, async () => new Response('', { status: 503 }));
    assert.equal(await running(), 'v2');
  } finally { await rm(root, { recursive: true, force: true }); }
});
