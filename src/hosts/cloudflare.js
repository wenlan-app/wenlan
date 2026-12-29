// Host: Cloudflare. The only file that names it. A try on a made-up library and
// nothing else. The real one goes through Wenlan's door, with a sign-in.
import { DurableObject } from 'cloudflare:workers';
import engine from '../core.wasm';
import madeUp from '../made-up.bin';
import { Library } from '../library.js';
import { http } from '../mcp.js';
import { packed } from '../places/packed.js';

export class Reader extends DurableObject {
  constructor(state, env) {
    super(state, env);
    this.library = new Library({ place: packed('made-up', madeUp), engine, now: Date.now });
  }
  async fetch(request) {
    const asked = (await this.ctx.storage.get('asked') ?? 0) + 1;
    if (asked > 300) return new Response(null, { status: 429 });
    await this.ctx.storage.put('asked', asked);
    return http(request, { ask: q => this.library.ask(q), spaces: null, log: e => console.log(JSON.stringify({ event: 'try_error', name: e.name, message: String(e.message).slice(0, 200) })) });
  }
}

// The library here is made up, so the address is no secret. Read only, at most
// 300 questions, and closed for good after the date below.
const CLOSES = Date.parse('2026-12-31T00:00:00Z');

export default {
  async fetch(request, env) {
    if (new URL(request.url).pathname !== '/made-up/mcp' || (env.NOW ?? Date.now()) > CLOSES) return new Response(null, { status: 404 });
    return env.READER.get(env.READER.idFromName('made-up')).fetch(request);
  },
};
