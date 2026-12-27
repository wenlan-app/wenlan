// SPDX-License-Identifier: Apache-2.0
// The Wenlan account: who the person is, how they sign in, where they keep
// their library, and which computers they use. It never gets a page, a memory
// or a rule. The GitHub token it asks about once could open the repositories
// the person allowed, so it is neither kept nor logged. It is a Worker of its
// own: it can read nothing of the relay's and the relay nothing here.
import { boundedRequest, failure, HttpFailure, jsonObject } from '../requests.ts';
import { validSecret } from '../secrets.ts';
import { githubIdentity, type GithubApp, type Identity } from './github.ts';
import { Accounts, type Here } from './store.ts';

export interface AccountEnv extends GithubApp {
  ACCOUNTS: D1Database;
  CALLS: Limit;
  /** For the calls that ask GitHub, which counts them all as Wenlan's. */
  SIGN_INS: Limit;
}
interface Limit { limit(options: { key: string }): Promise<{ success: boolean }> }

const BODY_LIMIT = 8 * 1024;
const NO_STORE = { headers: { 'cache-control': 'no-store' } };
const done = () => new Response(null, { status: 204, ...NO_STORE });

export default {
  async fetch(request: Request, env: AccountEnv): Promise<Response> {
    try {
      const from = network(request.headers.get('cf-connecting-ip') ?? 'unknown');
      const asksGithub = request.method === 'POST' && /^\/v1\/(sign-in|identities)$/.test(new URL(request.url).pathname);
      for (const limit of asksGithub ? [env.CALLS, env.SIGN_INS] : [env.CALLS]) {
        if (!(await limit.limit({ key: from })).success) return failure(429, 'too_many');
      }
      return await handle(await boundedRequest(request, BODY_LIMIT), env);
    } catch (error) {
      if (error instanceof HttpFailure) return failure(error.status, error.message);
      // Its kind only: a message could hold what was sent.
      console.error('account request failed', error instanceof Error ? error.name : 'unknown');
      return failure(503, 'away');
    }
  },
};

/** Where a call comes from. One IPv6 line has 2^64 addresses to call from, so
 * the line counts and not the address. */
function network(address: string): string {
  if (!address.includes(':')) return address;
  const [left, right] = address.split('::');
  const start = left ? left.split(':') : [];
  const end = right ? right.split(':') : [];
  const groups = right === undefined ? start
    : [...start, ...Array(Math.max(0, 8 - start.length - end.length)).fill('0'), ...end];
  return groups.slice(0, 4).map(group => group.replace(/^0+(?=.)/, '')).join(':');
}

async function handle(request: Request, env: AccountEnv): Promise<Response> {
  // Wenlan on a computer calls this, never a web page.
  if (request.headers.has('origin') || request.headers.has('cookie')) throw new HttpFailure(403, 'not_from_a_page');
  const accounts = new Accounts(env.ACCOUNTS);
  const { method } = request;
  const { pathname } = new URL(request.url);
  const call = `${method} ${pathname}`;

  if (call === 'POST /v1/sign-in') {
    const body = await jsonObject(request);
    const device = { id: secret(body.device_id), name: deviceName(body.device_name) };
    const { session, here } = await accounts.signIn(await identity(env, body), device);
    return Response.json({ session, account: await accounts.view(here) }, NO_STORE);
  }

  const here = await signedIn(request, accounts);
  const account = async () => Response.json(await accounts.view(here), NO_STORE);
  switch (call) {
    case 'GET /v1/account':
      return account();
    case 'DELETE /v1/account':
      await accounts.remove(here);
      return done();
    case 'POST /v1/sign-out':
      await accounts.signOut(here);
      return done();
    case 'PUT /v1/library':
      await accounts.setLibrary(here, library((await jsonObject(request)).library));
      return account();
    case 'POST /v1/identities':
      if (!await accounts.addIdentity(here, await identity(env, await jsonObject(request)))) {
        throw new HttpFailure(409, 'in_use');
      }
      return account();
  }
  const [, kind, name] = /^\/v1\/(identities|devices)\/([A-Za-z0-9_-]{1,128})$/.exec(pathname) ?? [];
  if (method !== 'DELETE' || !kind) throw new HttpFailure(404, 'not_found');
  if (kind === 'devices') {
    if (!await accounts.removeDevice(here, name)) throw new HttpFailure(404, 'not_found');
  } else if (!await accounts.removeIdentity(here, name)) {
    throw new HttpFailure(409, 'last_sign_in');
  }
  return name === here.device ? done() : account();
}

async function signedIn(request: Request, accounts: Accounts): Promise<Here> {
  const [, session] = /^Bearer (.+)$/.exec(request.headers.get('authorization') ?? '') ?? [];
  const here = validSecret(session) ? await accounts.whoIs(session) : 'signed_out';
  if (typeof here === 'string') throw new HttpFailure(401, here);
  return here;
}

async function identity(env: AccountEnv, body: Record<string, unknown>): Promise<Identity> {
  const { provider, token } = body;
  if (provider !== 'github' || typeof token !== 'string' || !/^ghu_[A-Za-z0-9_]{1,1020}$/.test(token)) {
    throw new HttpFailure(400, 'invalid');
  }
  return githubIdentity(env, token);
}

function secret(value: unknown): string {
  if (typeof value !== 'string' || !validSecret(value)) throw new HttpFailure(400, 'invalid');
  return value;
}

function deviceName(value: unknown): string {
  const name = typeof value === 'string' ? value.replace(/\p{C}/gu, '').trim() : '';
  if (!name) throw new HttpFailure(400, 'invalid');
  return Array.from(name).slice(0, 100).join('');
}

function library(value: unknown): string | null {
  if (value === null) return null;
  if (typeof value !== 'string' || !/^github:[A-Za-z0-9_-]{1,100}\/[A-Za-z0-9._-]{1,100}$/.test(value)) {
    throw new HttpFailure(400, 'invalid');
  }
  return value;
}
