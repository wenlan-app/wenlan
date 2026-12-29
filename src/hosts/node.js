// Host: an ordinary Node server. `node src/hosts/node.js <folder> [port]`
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { pathToFileURL } from 'node:url';
import { Library } from '../library.js';
import { http } from '../mcp.js';
import { folder } from '../places/folder.js';

export async function serve({ place, port = 0, checkAfter }) {
  const engine = await WebAssembly.compile(await readFile(new URL('../core.wasm', import.meta.url)));
  const library = new Library({ place, engine, now: Date.now, checkAfter });
  const server = createServer(async (req, res) => {
    const body = []; for await (const part of req) body.push(part);
    const r = await http(new Request('http://reader/mcp', { method: req.method, body: req.method === 'POST' ? Buffer.concat(body) : undefined }), { ask: q => library.ask(q), spaces: null, log: console.error }).catch(e => { console.error(e); return new Response(null, { status: 500 }); });
    res.writeHead(r.status, Object.fromEntries(r.headers)); res.end(Buffer.from(await r.arrayBuffer()));
  });
  await new Promise(ok => server.listen(port, '127.0.0.1', ok));
  return { url: `http://127.0.0.1:${server.address().port}`, close: () => server.close() };
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) console.log((await serve({ place: folder(process.argv[2]), port: Number(process.argv[3] ?? 0) })).url);
