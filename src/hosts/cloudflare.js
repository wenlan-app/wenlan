// Host: Cloudflare. The only file that names it. A try on a made-up library:
// the address itself is the key. The real one goes through Wenlan's door.
import { DurableObject } from 'cloudflare:workers';
import engine from '../core.wasm';
import madeUp from '../made-up.bin';
import { Library } from '../library.js';
import { http } from '../mcp.js';
import { github } from '../places/github.js';
import { packed } from '../places/packed.js';

export class Reader extends DurableObject {
  constructor(state, env) {
    super(state, env);
    const place = env.GITHUB_KEY ? github({ repository: env.REPOSITORY, key: env.GITHUB_KEY }) : packed('made-up', madeUp);
    this.library = new Library({ place, engine, now: Date.now });
  }
  fetch(request) {
    return http(request, { ask: q => this.library.ask(q), spaces: null, log: e => console.log(JSON.stringify({ event: 'try_error', name: e.name, message: String(e.message).slice(0, 200) })) });
  }
}

async function same(a, b) {
  const hash = s => crypto.subtle.digest('SHA-256', new TextEncoder().encode(s));
  return crypto.subtle.timingSafeEqual(await hash(a), await hash(b));
}

export default {
  async fetch(request, env) {
    const [, key, end, more] = new URL(request.url).pathname.split('/');
    if (!env.TRY_KEY || end !== 'mcp' || more !== undefined || !await same(key, env.TRY_KEY)) return new Response(null, { status: 404 });
    return env.READER.get(env.READER.idFromName('made-up')).fetch(new Request('http://reader/mcp', request)); // without the key in the address
  },
};
