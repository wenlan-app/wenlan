// The same questions on both hosts and two places. Needs tests/made-up (seed.py).
import test from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { execFileSync } from 'node:child_process';
import { readFileSync, cpSync, mkdtempSync, writeFileSync, readdirSync, mkdirSync, rmSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { gzipSync, gunzipSync } from 'node:zlib';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { serve } from '../src/hosts/node.js';
import { folder } from '../src/places/folder.js';
import { packed } from '../src/places/packed.js';
import { github } from '../src/places/github.js';
import { answer } from '../src/mcp.js';
import { Library } from '../src/library.js';
const here = dirname(fileURLToPath(import.meta.url)), src = join(here, '../src'), made = join(here, 'made-up');
const TOOLCHAIN = process.env.TOOLCHAIN ?? '/tmp/online/relay/';
const archive = readFileSync(join(src, 'made-up.bin'));
const engine = await WebAssembly.compile(readFileSync(join(src, 'core.wasm')));

/** question words -> what the right first result must say */
export const TEN = [
  ['Who supplies the flour for Harbor Bakery?', 'Millstone Farm'],
  ['How much is a sourdough loaf from December?', '7.50'],
  ['Who has the oven keys at the bakery?', 'Rosa'],
  ['Who do we call for oven repair?', 'Tomas'],
  ['What must happen before the bakery website goes live?', 'allergen'],
  ['Which hotel are we staying at in Porto?', 'Casa do Cedro'],
  ['Where is dinner on March 16?', 'Taberna Lua'],
  ['Where is the spare house key?', 'Ines'],
  ['備份硬碟放在哪裡？', '書房第二層抽屜'],
  ['When is the boiler service due?', 'April'],
];

async function cloudflare(now = '2026-12-29T00:00:00Z') {
  const { Miniflare } = createRequire(TOOLCHAIN)('miniflare');
  const { buildSync } = createRequire(TOOLCHAIN)('esbuild');
  const out = mkdtempSync(join(tmpdir(), 'reader-'));
  buildSync({ entryPoints: [join(src, 'hosts/cloudflare.js')], outfile: join(out, 'w.js'), bundle: true, format: 'esm', external: ['cloudflare:workers', '*.wasm', '*.bin'] });
  mkdirSync(join(out, 'a'));
  const main = join(out, 'a/w.js'); cpSync(join(out, 'w.js'), main); cpSync(join(src, 'core.wasm'), join(out, 'core.wasm')); cpSync(join(src, 'made-up.bin'), join(out, 'made-up.bin'));
  const m = new Miniflare({ modulesRoot: out, modules: [{ type: 'ESModule', path: main }, { type: 'CompiledWasm', path: join(out, 'core.wasm') }, { type: 'Data', path: join(out, 'made-up.bin') }],
    compatibilityDate: '2026-09-08', bindings: { NOW: Date.parse(now) }, durableObjects: { READER: { className: 'Reader', useSQLite: true } } });
  return { send: (body, path = '/made-up/mcp', method = 'POST') => m.dispatchFetch(`http://x${path}`, { method, body: method === 'POST' ? body : undefined }), close: () => m.dispose() };
}
async function node() {
  const s = await serve({ place: folder(made) });
  return { send: body => fetch(s.url, { method: 'POST', body }), close: s.close };
}
const call = async (host, name, args = {}) => {
  const r = await (await host.send(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } }))).json();
  return JSON.parse(r.result.content[0].text);
};

for (const [name, open] of [['Cloudflare', cloudflare], ['Node', node]]) test(`${name}: the same answers`, async t => {
  const host = await open(); t.after(() => host.close());
  const hello = await (await host.send(JSON.stringify({ jsonrpc: '2.0', id: 0, method: 'initialize', params: { protocolVersion: '2025-06-18' } }))).json();
  assert.equal(hello.result.protocolVersion, '2025-06-18');
  assert.equal((await host.send(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }))).status, 202);
  const list = await (await host.send(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list' }))).json();
  assert.ok(list.result.tools.every(tool => tool.annotations.readOnlyHint));
  for (const [q, says] of TEN) {
    const { results } = await call(host, 'search', { query: q });
    assert.ok(results[0]?.text.includes(says), `${q} -> ${JSON.stringify(results.slice(0, 2))}`);
  }
  const plan = (await call(host, 'list_pages')).items.find(p => p.title === 'Bakery opening plan');
  const page = await call(host, 'read', { id: plan.id });
  assert.match(page.text, /closed on Sundays/);
  assert.ok(page.sources.some(s => s.text?.includes('18 percent')), JSON.stringify(page.sources));
  assert.match((await call(host, 'read_rules')).rules[0].text, /two decimals/);
  assert.equal((await call(host, 'search', { query: 'weekly flour order sacks' })).results[0].kind, 'skill');
  assert.equal((await call(host, 'read', { id: 'mem_none' })).error, 'Nothing with that id.');
  assert.ok((await (await host.send(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'constructor' } }))).json()).error);
  for (const bad of ['{', '[]', 'null', '7']) assert.equal((await host.send(bad)).status, 400, bad);
  assert.ok((await (await host.send('{"jsonrpc":"2.0","id":1,"method":"tools/call","params":null}')).json()).error);
});

test('Cloudflare: a wrong address, too many questions or a late one gets nothing', async t => {
  const host = await cloudflare(); t.after(() => host.close());
  for (const path of ['/', '/x/mcp', '/made-up', '/made-up/mcp/more', '//mcp']) assert.equal((await host.send('{}', path)).status, 404, path);
  assert.equal((await host.send('', '/made-up/mcp', 'GET')).status, 405);
  for (let i = 1; i < 300; i++) await host.send('{}').then(r => r.text());
  assert.equal((await host.send('{}')).status, 429);
  const late = await cloudflare('2027-01-01T00:00:00Z'); t.after(() => late.close());
  assert.equal((await late.send('{}')).status, 404);
});

const library = (place, more) => new Library({ place, engine, now: Date.now, checkAfter: 0, ...more });
const tool = async (lib, name, args, spaces = null) => JSON.parse((await answer({ id: 1, method: 'tools/call', params: { name, arguments: args } }, { ask: q => lib.ask(q), spaces })).result.content[0].text);

test('a connection for one Space sees that Space only', async () => {
  const lib = library(packed('a', archive));
  const all = ['Harbor Bakery'];
  assert.deepEqual(await tool(lib, 'read_rules', {}, all), { rules: [] });
  assert.equal((await tool(lib, 'search', { query: 'Porto hotel Casa' }, all)).results.length, 0);
  assert.ok((await tool(lib, 'search', { query: 'flour' }, all)).results.every(r => r.space === 'Harbor Bakery' && r.kind !== 'skill'));
  const porto = (await tool(lib, 'list_pages', {})).items.find(p => p.title === 'Porto trip').id;
  assert.equal((await tool(lib, 'read', { id: porto }, all)).error, 'Nothing with that id.');
  assert.deepEqual((await tool(lib, 'list_pages', {}, 'broken')).items, []);
});

function changed(edit) {
  const dir = mkdtempSync(join(tmpdir(), 'made-up-')); cpSync(made, dir, { recursive: true });
  const member = execFileSync('find', [dir, '-maxdepth', '3', '-mindepth', '3', '-path', '*members*']).toString().trim();
  edit(member); return dir;
}
const rule = (member, text, parents, at) => {
  const raw = JSON.stringify({ parents, text, at, from: 'b' }), sha = createHash('sha256').update(raw).digest('hex');
  writeFileSync(join(member, 'rules/shared', `${sha}.wlv`), raw); return sha;
};
test('a change made elsewhere is in the next answer, a damaged file never is', async () => {
  let member; const dir = changed(m => { member = m; });
  const lib = library(folder(dir));
  const old = readdirSync(join(member, 'rules/shared'))[0].replace('.wlv', '');
  const read = async () => (await tool(lib, 'read_rules', {})).rules[0]?.text;
  assert.match(await read(), /two decimals/);
  const next = rule(member, 'newer rule', [old], '2026-12-21T09:00:00Z');
  assert.equal(await read(), 'newer rule');
  const broken = join(member, 'rules/shared', `${'0'.repeat(64)}.wlv`);
  writeFileSync(broken, JSON.stringify({ parents: [next], text: 'planted', at: '2027-01-01T00:00:00Z' }));
  assert.equal(await read(), undefined); // left out, not answered from an older version
  rmSync(broken);
  rule(member, '', [next], '2026-12-22T09:00:00Z');
  assert.equal(await read(), undefined);
});

test('GitHub: asks for one repository, says plainly when access ended, never answers from an old copy', async () => {
  let status = 200; const asked = [];
  const place = github({ repository: 'made/up', key: 'K', get: async (url, { headers }) => {
    asked.push(url); assert.equal(headers.authorization, 'Bearer K');
    return url.includes('/commits/') ? new Response('abc\n', { status }) : new Response(archive, { status });
  } });
  const lib = library(place);
  assert.equal((await tool(lib, 'search', { query: 'flour' })).results.length > 0, true);
  await tool(lib, 'search', { query: 'flour' });
  assert.deepEqual(asked.map(u => u.split('/made/up/')[1]), ['commits/main', 'tarball/abc', 'commits/main']);
  status = 404; assert.match((await tool(lib, 'search', { query: 'flour' })).error, /no longer lets/);
  status = 500; assert.match((await tool(lib, 'search', { query: 'flour' })).error, /could not be reached/);
});

test('an archive cut short is refused', async () => {
  const cut = gzipSync(gunzipSync(archive).subarray(0, 9000));
  assert.match((await tool(library(packed('a', cut)), 'search', { query: 'flour' })).error, /did not arrive whole/);
  await assert.rejects(answer({ id: 1, method: 'ping' }, {}), /spaces must be given/);
});

test('a library above the limit is refused, not half read', async () => {
  assert.match((await tool(library(packed('a', archive), { most: 5000 }), 'search', { query: 'flour' })).error, /too large/);
});

test('only the host file names Cloudflare', () => {
  for (const f of ['library.js', 'mcp.js', 'places/github.js', 'places/folder.js', 'places/packed.js', 'hosts/node.js']) assert.doesNotMatch(readFileSync(join(src, f), 'utf8'), /cloudflare/i, f);
});
