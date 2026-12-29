// Place: a plain folder on the server the reader runs on.
import { readFile, readdir, stat } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { gzipSync } from 'node:zlib';
import { join } from 'node:path';
async function files(root, at = '') {
  const out = [];
  for (const e of await readdir(join(root, at), { withFileTypes: true })) {
    if (e.name.startsWith('.')) continue;
    const path = at ? `${at}/${e.name}` : e.name;
    if (e.isDirectory()) out.push(...await files(root, path)); else if (e.isFile()) out.push(path);
  }
  return out.sort();
}
function entry(name, body, type = '0') {
  const h = Buffer.alloc(512);
  h.write(name.slice(0, 100)); h.write('0000644\0', 100); h.write(body.length.toString(8).padStart(11, '0'), 124); h.write(type, 156); h.write('ustar\x0000', 257);
  return [h, body, Buffer.alloc((512 - body.length % 512) % 512)];
}
function pax(path) {
  const rest = Buffer.byteLength(` path=${path}\n`);
  let n = rest; while (String(n).length + rest !== n) n = String(n).length + rest;
  return entry('pax', Buffer.from(`${n} path=${path}\n`), 'x');
}
export const folder = root => ({
  async latest() {
    const h = createHash('sha256');
    for (const f of await files(root)) { const s = await stat(join(root, f)); h.update(`${f}\0${s.size}\0${s.mtimeMs}\n`); }
    return h.digest('hex');
  },
  async snapshot() {
    const parts = [];
    for (const f of await files(root)) parts.push(...pax(f), ...entry('file', await readFile(join(root, f))));
    return new Response(gzipSync(Buffer.concat([...parts, Buffer.alloc(1024)]))).body;
  },
});
