// SPDX-License-Identifier: Apache-2.0
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { constants, createDecipheriv, createHash, generateKeyPairSync, privateDecrypt } from 'node:crypto';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { connect, ensureLibrary, installRelease, MEMORIES, RULE, seal } from '../reviewer/host.mjs';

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

  details.get('mem_1').supersede_mode = 'evicted';
  calls.length = 0;
  await ensureLibrary(state, { api, addRule });
  assert.deepEqual(calls.filter(call => !call.startsWith('GET')), ['POST /api/memory/restore/mem_1']);
  assert.deepEqual(rules, [RULE]);
});

test('a failed lookup never saves a second copy', async () => {
  const state = { brief: true, rule: true, page: 'page_1', memories: { [MEMORIES[0].title]: 'mem_0', [MEMORIES[1].title]: 'mem_1' } };
  const calls = [];
  const api = async (method, path) => {
    calls.push(method);
    if (path === '/api/spaces') return { spaces: [{ name: 'atlas-review' }] };
    throw Object.assign(new Error('busy'), { status: 503 });
  };
  await assert.rejects(ensureLibrary(state, { api, addRule: async () => {} }), /busy/);
  assert(!calls.includes('POST'));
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
