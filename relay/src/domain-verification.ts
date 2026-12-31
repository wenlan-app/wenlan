// SPDX-License-Identifier: Apache-2.0
import { sameHash } from './secrets.ts';

const CHALLENGE_PATH = '/.well-known/openai-apps-challenge';

function validToken(token: unknown): token is string {
  if (typeof token !== 'string' || token.length < 1 || token.length > 4096) return false;
  for (let index = 0; index < token.length; index++) {
    const code = token.charCodeAt(index);
    if (code < 0x21 || code > 0x7e) return false;
  }
  return true;
}

export function domainVerification(request: Request, token: unknown): Response | null {
  let pathname: string;
  try {
    pathname = new URL(request.url).pathname;
  } catch {
    return null;
  }

  if (pathname !== CHALLENGE_PATH) return null;
  if (request.method !== 'GET') return new Response(null, { status: 405, headers: { allow: 'GET' } });
  if (!validToken(token)) return new Response(null, { status: 404 });

  return new Response(token, { headers: {
    'content-type': 'text/plain;charset=utf-8',
    'cache-control': 'no-store',
    'x-content-type-options': 'nosniff',
  } });
}

const MUSE_CHALLENGE_PATH = /^\/\.well-known\/muse-challenge\/([0-9a-fA-F]{64})$/;
/** A configured challenge may look at most this far ahead. The portal's own
 * challenge lives about a day, so a value set for longer is a mistake or a
 * stale secret, and is refused rather than served.
 */
const MUSE_CHALLENGE_MAX_MS = 48 * 60 * 60 * 1000;

/** Muse's server-ownership challenge: the portal issues a 64-hex token and
 * fetches `/.well-known/muse-challenge/<token>` on the MCP host, expecting
 * the plain text `muse-challenge=<token>`, no login and no redirect. The
 * operator configures `MUSE_CHALLENGE` as `<token>:<expiresAt in epoch ms>`
 * for the submission at hand and removes it after; nothing is built in, an
 * expired or over-long value serves nothing, and only the exact configured
 * token is ever answered, so this route cannot be used to reflect a caller's
 * value or to prove control of a host the operator did not configure.
 */
export function museChallenge(request: Request, configured: unknown, clock = Date.now): Response | null {
  let pathname: string;
  try {
    pathname = new URL(request.url).pathname;
  } catch {
    return null;
  }
  const match = MUSE_CHALLENGE_PATH.exec(pathname);
  if (!match) return null;
  if (request.method !== 'GET') return new Response(null, { status: 405, headers: { allow: 'GET' } });
  const value = typeof configured === 'string'
    ? /^([0-9a-fA-F]{64}):([0-9]{1,16})$/.exec(configured) : null;
  const now = clock();
  const expiresAt = value ? Number(value[2]) : 0;
  if (!value || !Number.isSafeInteger(now) || expiresAt <= now || expiresAt > now + MUSE_CHALLENGE_MAX_MS
    || !sameHash(match[1], value[1])) return new Response(null, { status: 404 });
  return new Response(`muse-challenge=${value[1]}`, { headers: {
    'content-type': 'text/plain;charset=utf-8',
    'cache-control': 'no-store',
    'x-content-type-options': 'nosniff',
  } });
}
