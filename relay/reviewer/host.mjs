#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
// Runs one made-up Wenlan library, always on, for directory reviewers.
// Container use only: it downloads the newest public release, keeps its state
// under --root, connects to the relay as its own new device, and never opens a
// port to the network. Run it nowhere near a real library or real AI tools.
import { spawn } from 'node:child_process';
import { constants, createCipheriv, createHash, publicEncrypt, randomBytes } from 'node:crypto';
import { access, mkdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { isAbsolute, join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { prepareNewDeviceSampleAccount } from '../src/sample-account.ts';

const LATEST = 'https://api.github.com/repos/wenlan-app/wenlan/releases/latest';
const ASSET = 'wenlan-linux-x64.tar.gz';
const RELAY = 'https://relay.wenlan.app';
const PORT = 17931;
const DAEMON = `http://127.0.0.1:${PORT}`;
const SPACE = 'atlas-review';
const CHECK_MS = 60 * 60 * 1000;

export const RULE = 'Answer in at most three bullet points.';
export const MEMORIES = [
  { title: 'Atlas authentication decision',
    content: 'Atlas authentication decision: use signed requests to authenticate relay traffic.' },
  { title: 'Atlas password login (old)',
    content: 'Old Atlas password login: people signed in to Atlas with a shared password. Replaced by signed requests.' },
];
const PAGE = { title: 'Atlas authentication', content: 'Atlas uses signed requests to authenticate relay traffic.' };
const BRIEF = { summary: 'Atlas uses signed requests.',
  items: [['Use signed requests', 'active'], ['Document offline fallback', 'backlog']] };

const exists = path => access(path).then(() => true, () => false);
/** Whole or not at all: a restart never reads half a file. */
async function secretFile(path, value) {
  await writeFile(`${path}.partial`, value, { mode: 0o600 });
  await rename(`${path}.partial`, path);
}

/** Seal the login so only the holder of the private key can read it from the log. */
export function seal(publicKeyPem, text) {
  const key = randomBytes(32);
  const iv = randomBytes(12);
  const cipher = createCipheriv('aes-256-gcm', key, iv);
  const body = Buffer.concat([cipher.update(text, 'utf8'), cipher.final()]);
  const wrapped = publicEncrypt({ key: publicKeyPem, padding: constants.RSA_PKCS1_OAEP_PADDING, oaepHash: 'sha256' }, key);
  return [wrapped, iv, cipher.getAuthTag(), body].map(part => part.toString('base64')).join('.');
}

/** The newest release, checked on every start, so reviewers never meet an old
 * Wenlan. One that can't be read or checked leaves the installed one running.
 */
export async function installRelease(root, fetcher = fetch) {
  const bin = join(root, 'bin');
  try {
    const get = async url => {
      const response = await fetcher(url);
      if (!response.ok) throw new Error(`release download failed: ${response.status}`);
      return response;
    };
    const release = await (await get(LATEST)).json();
    const asset = release.assets.find(({ name }) => name === ASSET);
    if (!asset?.digest?.startsWith('sha256:')) throw new Error(`${release.tag_name} has no ${ASSET} with a checksum`);
    const marker = join(bin, 'release');
    if (await exists(marker) && await readFile(marker, 'utf8') === release.tag_name) return bin;
    const archive = Buffer.from(await (await get(asset.browser_download_url)).arrayBuffer());
    if (`sha256:${createHash('sha256').update(archive).digest('hex')}` !== asset.digest) throw new Error('release checksum mismatch');
    const partial = `${bin}.partial`;
    await rm(partial, { recursive: true, force: true });
    await mkdir(partial, { recursive: true });
    const file = join(root, 'release.tar.gz');
    await writeFile(file, archive);
    await run('tar', ['-xzf', file, '-C', partial]);
    await rm(file);
    await writeFile(join(partial, 'release'), release.tag_name);
    await rm(bin, { recursive: true, force: true });
    await rename(partial, bin);
  } catch (error) {
    if (!await exists(join(bin, 'wenlan-server'))) throw error;
    console.log(`kept the installed release: ${error.message}`);
  }
  return bin;
}

function run(command, args, env = process.env) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { env, stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '';
    child.stdout.on('data', chunk => { out += chunk; });
    child.stderr.on('data', chunk => { out += chunk; });
    child.once('error', reject);
    child.once('exit', code => (code === 0 ? resolve(out) : reject(new Error(`${command} exited ${code}: ${out.slice(-400)}`))));
  });
}

async function call(method, path, body, headers = {}) {
  const response = await fetch(`${DAEMON}${path}`, { method, signal: AbortSignal.timeout(30_000),
    headers: { 'content-type': 'application/json', ...headers }, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await response.text();
  if (!response.ok) {
    throw Object.assign(new Error(`${method} ${path} returned ${response.status}: ${text.slice(0, 300)}`), { status: response.status });
  }
  return JSON.parse(text);
}

/** Null only when the library says it is not there; any other failure stops the round. */
async function lookUp(api, path) {
  try { return await api('GET', path); }
  catch (error) { if (error.status === 404) return null; throw error; }
}

/** How long a seeded thing stays gone before it is put back. A directory
 * tests a listing for as long as it stays listed, and a round may delete a
 * memory, complete a Brief item or remove a page and then read it back to
 * see it gone; restoring on the next hourly check would fail that round for
 * working. Two hours is far longer than a round and far shorter than a
 * listing, so the library heals between testers and never during one.
 */
export const RESTORE_AFTER_MS = 2 * 60 * 60 * 1000;

/** Put back whatever a reviewer removed, once it has been gone a while;
 * leave everything they added, and leave a changed summary changed. Nothing
 * here deletes, prunes or resets the library: additions accumulate, and
 * clearing them needs a way to list them by age that the daemon does not
 * offer this host. Seeding a new library is immediate.
 */
export async function ensureLibrary(state, { api = call, addRule, now = Date.now }) {
  const spaces = await api('GET', '/api/spaces');
  const names = (Array.isArray(spaces) ? spaces : spaces.spaces).map(space => space.name ?? space);
  if (!names.includes(SPACE)) await api('POST', '/api/spaces', { name: SPACE });
  state.missing ??= {};
  // First seen gone is remembered; present again forgets it.
  const due = key => {
    state.missing[key] ??= now();
    return now() - state.missing[key] >= RESTORE_AFTER_MS;
  };
  const present = key => { delete state.missing[key]; };
  if (!state.brief) {
    await api('PATCH', '/api/brief', { space: SPACE, caller_id: 'reviewer-host', operation_id: 'reviewer-host-seed',
      summary: { text: BRIEF.summary, expected_version: 0 },
      mutations: BRIEF.items.map(([text, status]) => ({ kind: 'add', text, state: status })) });
    state.brief = true;
  } else {
    // A tester may complete or rewrite a seeded item. Put the seeded wording
    // back beside whatever they left, after the same wait; a Brief that is
    // not there at all is not something these tools can do, so it is left.
    const brief = (await api('POST', '/api/brief', { space: SPACE }))?.brief;
    if (brief) {
      const texts = new Set([...(brief.active ?? []), ...(brief.backlog ?? [])].map(item => item.text));
      const mutations = [];
      for (const [text, status] of BRIEF.items) {
        if (texts.has(text)) present(`brief:${text}`);
        else if (due(`brief:${text}`)) mutations.push({ kind: 'add', text, state: status });
      }
      if (mutations.length) {
        await api('PATCH', '/api/brief', { space: SPACE, caller_id: 'reviewer-host',
          operation_id: `reviewer-host-restore-${now()}`, mutations });
        for (const { text } of mutations) present(`brief:${text}`);
      }
    }
  }
  state.memories ??= {};
  for (const memory of MEMORIES) {
    const id = state.memories[memory.title];
    if (id) {
      const found = (await lookUp(api, `/api/memory/${encodeURIComponent(id)}/detail`))?.memory;
      if (found && found.supersede_mode !== 'evicted') { present(`memory:${memory.title}`); continue; }
      if (!due(`memory:${memory.title}`)) continue;
      present(`memory:${memory.title}`);
      if (found) { await api('POST', `/api/memory/restore/${encodeURIComponent(id)}`, {}); continue; }
    }
    const saved = await api('POST', '/api/memory/store', { ...memory, memory_type: 'decision', space: SPACE, source_agent: 'reviewer-host' });
    state.memories[memory.title] = saved.source_id;
    if (memory === MEMORIES[0]) delete state.page;
  }
  if (state.page && await lookUp(api, `/api/pages/${encodeURIComponent(state.page)}`)) present('page');
  else if (!state.page || due('page')) {
    present('page');
    const page = await api('POST', '/api/pages', { ...PAGE, space: SPACE, workspace: SPACE, creation_kind: 'authored',
      source_memory_ids: [state.memories[MEMORIES[0].title]] });
    state.page = page.id ?? page.attached_to;
  }
  if (!state.rule) { await addRule(RULE); state.rule = true; }
  return state;
}

/** Enroll this library as its own new device, once ever, and prepare the login for
 * it. A failed try is never repeated: enrollments share the relay's daily limit
 * with everyone, so a restart loop must not use them up.
 */
export async function connect(root, link, publicKey, fetcher = fetch) {
  if (await exists(join(link, 'connection.dat'))) return;
  const tried = join(root, 'enrollment-tried');
  if (await exists(tried)) throw new Error('an earlier enrollment did not finish; start again with an empty volume');
  seal(publicKey, 'check');
  await secretFile(tried, new Date().toISOString());
  const backendToken = randomBytes(32).toString('hex');
  const response = await fetcher(`${RELAY}/devices/reverse`, { method: 'POST', redirect: 'error',
    headers: { 'content-type': 'application/json' }, body: JSON.stringify({ backendToken, space: '*' }) });
  if (response.status !== 201) throw new Error(`enrollment refused: ${response.status}`);
  const { id, managementToken, expiresAt } = await response.json();
  const device = { id, managementToken, expiresAt };
  const prepared = await prepareNewDeviceSampleAccount(device,
    { username: 'reviewer', resource: `${RELAY}/mcp`, space: '*', access: 'write' });
  if (!prepared) throw new Error('could not prepare the sample login');
  await secretFile(join(root, 'login.sealed'), seal(publicKey, JSON.stringify({ ...prepared, device })));
  await secretFile(join(link, 'connection.dat'), JSON.stringify({ version: 1, revision: randomBytes(32).toString('hex'),
    relay_origin: RELAY, space: '*', backend_token: backendToken, enabled: true, device, write_enabled: true }));
}

async function main() {
  const root = process.env.REVIEWER_ROOT ?? '';
  const publicKey = process.env.REVIEWER_LOGIN_PUBLIC_KEY ?? '';
  if (!isAbsolute(root) || process.env.REVIEWER_SYNTHETIC_LIBRARY !== '1') {
    throw new Error('set REVIEWER_ROOT to an absolute folder of its own and REVIEWER_SYNTHETIC_LIBRARY=1');
  }
  const offline = process.env.REVIEWER_OFFLINE === '1';
  if (!offline && !publicKey.includes('BEGIN PUBLIC KEY')) throw new Error('REVIEWER_LOGIN_PUBLIC_KEY is required');
  const [home, library, link] = ['ai-tools/home', 'library', 'link'].map(name => join(root, name));
  for (const folder of [home, library, join(library, 'pages'), link]) await mkdir(folder, { recursive: true, mode: 0o700 });
  const bin = await installRelease(root);
  const config = join(library, 'config.json');
  if (!await exists(config)) {
    await secretFile(config, JSON.stringify({ knowledge_path: join(library, 'pages'), setup_completed: true, reranker_mode: 'off' }));
  }
  const statePath = join(root, 'seeded.json');
  const state = await exists(statePath) ? JSON.parse(await readFile(statePath, 'utf8')) : {};
  if (!offline) await connect(root, link, publicKey);

  const env = { PATH: `${bin}:${process.env.PATH}`, LANG: 'C.UTF-8', HOME: home, WENLAN_NO_AUTOSTART: '1',
    WENLAN_DATA_DIR: library, WENLAN_DEV_STATE_DIR: root, WENLAN_REMOTE_LINK_DIR: link, WENLAN_PORT: String(PORT), WENLAN_BIND_ADDR: `127.0.0.1:${PORT}`,
    WENLAN_HOST: DAEMON, WENLAN_RERANKER_MODE: 'off', WENLAN_TELEMETRY_DISABLED: '1',
    // An empty HF_HOME makes the daemon refuse the embedding model (about 400 MB of
    // memory). Keyword search is enough for this handful of items.
    HF_HOME: '' };
  const daemon = spawn(join(bin, 'wenlan-server'), [], { env, cwd: root, stdio: ['ignore', 'inherit', 'inherit'] });
  daemon.once('exit', code => { console.log(`library stopped (${code})`); process.exit(code || 1); });
  for (const signal of ['SIGTERM', 'SIGINT']) process.once(signal, () => daemon.kill('SIGTERM'));
  const deadline = Date.now() + 120_000;
  while (!await fetch(`${DAEMON}/api/health`).then(response => response.ok, () => false)) {
    if (Date.now() > deadline) throw new Error('library did not start');
    await delay(500);
  }

  // The made-up person's own rules file, brought into this library the ordinary way.
  const wenlan = (...args) => run(join(bin, 'wenlan'), args, env);
  const addRule = async text => {
    await mkdir(join(home, '.claude'), { recursive: true });
    await writeFile(join(home, '.claude', 'CLAUDE.md'), `- ${text}\n`);
    await wenlan('rules', 'on');
    const { plan_id: plan } = JSON.parse(await wenlan('rules', 'adopt', '--dry-run', '--format', 'json'));
    await wenlan('rules', 'adopt', '--confirm', plan);
  };
  const person = { 'x-wenlan-caller': 'person', 'x-wenlan-person-key': (await readFile(join(library, 'person.key'), 'utf8')).trim() };
  if (await exists(join(root, 'login.sealed'))) console.log(`sealed-login ${await readFile(join(root, 'login.sealed'), 'utf8')}`);
  for (;;) {
    try {
      await ensureLibrary(state, { addRule });
      console.log('library ready');
      if (!offline) console.log(`relay ${JSON.stringify(await call('GET', '/api/remote-link/status', undefined, person))}`);
    } catch (error) { console.log(`check failed: ${error.message}`); }
    await secretFile(statePath, JSON.stringify(state));
    await delay(CHECK_MS);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) await main();
