// SPDX-License-Identifier: Apache-2.0
import assert from 'node:assert/strict';
import { constants, createDecipheriv, generateKeyPairSync, privateDecrypt } from 'node:crypto';
import test from 'node:test';
import { ensureLibrary, MEMORIES, RULE, seal } from '../reviewer/host.mjs';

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
