// SPDX-License-Identifier: Apache-2.0
import icon from '../../app/icons/128x128.png';
import { DurableObject } from 'cloudflare:workers';
import { boundedRequest, configuredSampleAccounts, deviceCredential, failure, handlePublicRequest, HttpFailure, pairingCSS, pairingJS, type PublicEnv } from './http.ts';
import { createOAuthProvider, forwardOAuthQuery, LIMIT_HEADER } from './oauth.ts';
import { connectorKey } from './pairing.ts';
import { ACCESS_HEADER, APP_HEADER, SURFACE_HEADER, type ConnectorRoute, type QueryGrant, type ReverseQueryRequest } from './proxy.ts';
import { sampleWriteGrant } from './sample-account.ts';
import { hashSecret, validSecret } from './secrets.ts';
import { maintainAuthority } from './cleanup.ts';
import { boundedStore } from './bounded-store.ts';
import { domainVerification, museChallenge } from './domain-verification.ts';
import { ReverseChannelUnavailable, ReverseConnections } from './reverse-connections.ts';
import { authenticateReverseDevice, beginReverseActivation, commitReverseActivation, reverseConnectionCurrent, reverseEnrollmentStatus, type OwnedState } from './reverse-devices.ts';
import { probeConnectorContract } from './connector-check.ts';
import { oauthStore } from './oauth-store.ts';
import { knownClientName } from './client-identity.ts';

interface Env extends PublicEnv {
  PUBLIC_ORIGIN: string;
  AUTHORITY: DurableObjectNamespace<RelayAuthority>;
  DOMAIN_VERIFICATION_TOKEN?: string;
  /** `<64-hex token>:<expiresAt epoch ms>` for one Muse submission; see domain-verification.ts. */
  MUSE_CHALLENGE?: string;
}

const RATE_WINDOW_CAP = 4096;
/** Authorized /mcp requests per OAuth grant per minute, after the global
 * limit. Bounds one connected client regardless of its IPs.
 */
const GRANT_REQUESTS_PER_MINUTE = 120;
/** Write tool calls (tools/call that can change the library) per write grant per
 * hour, on top of the per-minute grant limit. Bounds a runaway or misled agent.
 */
const GRANT_WRITES_PER_HOUR = 60;
/** The same budget inside a made-up reviewer library. A directory tests a
 * listing for as long as it stays listed, and one round that saves, renames,
 * deletes, hands off and tries again after a failure is a dozen writes; at
 * sixty an hour a few rounds, or two testers at once, would be refused for
 * doing what the account is for. Only a grant still pinned by a live write
 * login to that made-up device gets it (sample-account.ts sampleWriteGrant),
 * the per-minute grant limit still bounds it, and the library holds nothing
 * real. A person's device never does.
 */
const SAMPLE_GRANT_WRITES_PER_HOUR = 300;
/** Requests per paired device per minute on the device API. */
const DEVICE_REQUESTS_PER_MINUTE = 120;
/** Requests that present a credential skip the per-address window, because
 * AI apps call from shared servers. Each one counts here while unverified and
 * is refunded once the relay accepts it, so only rejected credentials stay
 * counted and guessing them from one address stays bounded, even when the
 * guesses arrive concurrently.
 */
const REJECTED_CREDENTIALS_PER_MINUTE = 60;
/** Client registrations per address per hour. AI apps register from their
 * own shared servers, so an allowlisted redirect host gets a larger budget.
 * The redirect host is only a claim here; the daily cap still bounds both.
 */
const REGISTRATIONS_PER_HOUR = { known: 60, other: 20 };
/** Web access enrollments (turning it on, reconnecting) per address per hour. */
const ENROLLMENTS_PER_HOUR = 10;
interface RateWindow { key: string; max: number; expires: number; name: string }
interface Admission { retryAfter: number; limit?: string; refund?: string }

/** What a request presents before the relay has checked it. */
type Claim = { kind: 'anonymous' } | { kind: 'grant' } | { kind: 'device'; id: string };

/** The Muse directory's own host, or null while there is none. Two hosts,
 * one Worker, one authority: the relay host is the person's own connection
 * exactly as it always was, desktop API included, and the directory host
 * is the fourteen tools a listing may reach, whoever asks. Which host a
 * request arrived on is the whole boundary, so it is read from the exact
 * configured origins and nothing else; a value that is not a canonical
 * https origin of its own disables the directory rather than guessing,
 * and never touches the relay host.
 */
export function directoryOrigin(env: Pick<Env, 'PUBLIC_ORIGIN' | 'MUSE_ORIGIN'>): string | null {
  const value = env.MUSE_ORIGIN;
  if (typeof value !== 'string' || value === env.PUBLIC_ORIGIN) return null;
  try {
    const url = new URL(value);
    return url.protocol === 'https:' && url.origin === value && !url.username && !url.password
      ? value : null;
  } catch { return null; }
}

/** Everything the directory host serves: its MCP endpoint, its own OAuth
 * (discovery, registration, authorize, token) and the browser pairing
 * pages. The desktop API is not here; a device connects, approves and is
 * reached through the relay host alone, and a directory request reaches
 * it only as a forwarded, capped MCP call. The ownership challenge is
 * answered before storage, in the outer fetch.
 */
const DIRECTORY_PATHS = new Set(['/mcp', '/authorize', '/oauth/token', '/oauth/register',
  '/.well-known/oauth-authorization-server', '/.well-known/oauth-protected-resource/mcp',
  '/pairing', '/pairing/status', '/pairing/sample', '/pairing/complete', '/pairing/cancel',
  '/icon.png', '/pairing.css', '/pairing.js']);

const DEVICE_PATH = /^\/(?:devices\/(?:refresh|renew|rotate|revoke|extend-sample|reverse\/(?:connect|status|enrollment))|grants(?:\/[A-Za-z0-9_-]{16,128}\/revoke)?|pairings\/lookup|pairings\/[A-Za-z0-9_-]{32,128}(?:\/approve|\/deny)?)$/;

function claimOf(request: Request, path: string): Claim {
  const bearer = request.headers.get('authorization') ?? '';
  if (!bearer.startsWith('Bearer ')) return { kind: 'anonymous' };
  if (path === '/mcp') return { kind: 'grant' };
  const id = request.headers.get('x-wenlan-device-id') ?? '';
  return DEVICE_PATH.test(path) && validSecret(id) && validSecret(bearer.slice(7))
    ? { kind: 'device', id } : { kind: 'anonymous' };
}

/** True when the relay accepted the credential the request presented. A 429
 * here comes from a per-grant or per-device limit, after verification.
 */
function credentialAccepted(kind: Claim['kind'], status: number): boolean {
  if (kind === 'grant') return status !== 401;
  return status === 101 || status === 429 || (status >= 200 && status < 300);
}

/** One line per request for Workers Logs. Never request or response bodies,
 * tokens, addresses or Space names: only the route, outcome, which limit
 * fired, and short hashes that tell devices apart.
 */
interface RequestLog {
  route: string;
  method: string;
  status?: number;
  ms?: number;
  who: Claim['kind'];
  device?: string;
  app?: string;
  limit?: string;
  error?: string;
  host?: string;
}

function routeOf(path: string): string {
  return path.replace(/^\/\.well-known\/muse-challenge\/[^/]+/, '/.well-known/muse-challenge/:token')
    .replace(/^\/pairings\/[A-Za-z0-9_-]{32,128}/, '/pairings/:id')
    .replace(/^\/grants\/[A-Za-z0-9_-]{16,128}\//, '/grants/:id/').slice(0, 64);
}

function errorName(error: unknown): string {
  return error instanceof Error ? error.constructor.name.slice(0, 64) : 'unknown';
}

function logRequest(entry: RequestLog): void {
  console.log(JSON.stringify({ event: 'relay_request', ...entry }));
}

function limited(retryAfter: number): Response {
  const response = failure(429, 'Request limit reached');
  response.headers.set('retry-after', String(retryAfter));
  return response;
}

function windowOf(key: string, name: string, max: number, expires: number): RateWindow {
  return { key, name, max, expires };
}

/** One v1 authorization authority: device state and consent share a transaction
 * domain. Do not shard these independently or bind to the legacy route service.
 * Limits below are conservative initial limits, not a production capacity SLA.
 */
export class RelayAuthority extends DurableObject<Env> {
  private provider: ReturnType<typeof createOAuthProvider<Env>>;
  private directory: { origin: string; provider: ReturnType<typeof createOAuthProvider<Env>>; env?: Env } | null;
  private store: ReturnType<typeof boundedStore>;
  private authorizationMutationActive = false;
  private connections: ReverseConnections;
  private central: boolean;
  private oauthEnv?: Env;
  private oauthStorage?: ReturnType<typeof oauthStore>;
  constructor(private state: DurableObjectState, env: Env) {
    super(state, env);
    this.central = state.id.equals(env.AUTHORITY.idFromName('wenlan-v1'));
    this.oauthStorage = this.central ? oauthStore(state.storage.sql, env.OAUTH_KV) : undefined;
    this.oauthEnv = this.oauthStorage ? { ...env, OAUTH_KV: this.oauthStorage } : undefined;
    state.storage.sql.exec('CREATE TABLE IF NOT EXISTS rate_window (key TEXT PRIMARY KEY, count INTEGER NOT NULL, expires INTEGER NOT NULL)');
    state.storage.sql.exec('CREATE INDEX IF NOT EXISTS rate_expiry ON rate_window(expires)');
    this.store = boundedStore(state.storage);
    this.connections = new ReverseConnections(state, {
      authenticate: (id, token) => this.authority().reverseAuthenticate(id, token),
      current: (id, connection, generation) => this.authority().reverseCurrent(id, connection, generation),
      activate: async (id, token, connection, probe, connected) => {
        const before = await this.authority().reverseBegin(id, token);
        if (!before || !connected()) return null;
        const surfaces = await probeConnectorContract(before.contract, probe);
        if (surfaces === null || !connected()) return null;
        return this.authority().reverseCommit(id, token, connection, before, surfaces);
      },
    }, id => !this.central && state.id.equals(env.AUTHORITY.idFromName(`wenlan-device:${id}`)));
    const loadRoute = async (id: string) => await state.storage.get<ConnectorRoute>(connectorKey(id)) ?? null;
    // One provider per host over the same authority: devices, pairings and
    // routes are shared, so a desktop that connected once can be approved
    // for either host, while each provider issues and checks tokens for
    // its own resource exactly and claims grants against its own consent.
    const makeProvider = (origin: string, muse: boolean) => createOAuthProvider<Env>(origin, {
      fetch: (request, env) => handlePublicRequest(request, env, this.store, origin,
        (grantId, subject) => this.provider.revokeStoredGrant(env, grantId, subject), muse),
    }, {
      fetch: (request, env) => forwardOAuthQuery(request, env.OAUTH_PROVIDER, origin, loadRoute, this.store,
        undefined, (id, request, deviceId) => this.reverseFetch(deviceId, id, request),
        { limitGrant: grantId => this.limitGrant(grantId),
          limitWrite: (grantId, grant) => this.limitGrantWrite(grantId, grant, origin, muse) }, muse),
    }, loadRoute, this.store, muse);
    this.provider = makeProvider(env.PUBLIC_ORIGIN, false);
    const directory = directoryOrigin(env);
    // Its own env object, too: the OAuth library caches its helpers on
    // the env it is first handed, so one shared object would leave the
    // directory parsing authorizations with the relay host's provider.
    // The storage inside is the same.
    this.directory = directory ? { origin: directory, provider: makeProvider(directory, true),
      env: this.oauthEnv ? { ...this.oauthEnv, OAUTH_PROVIDER: undefined as never } : undefined } : null;
  }

  private authority() { return this.env.AUTHORITY.get(this.env.AUTHORITY.idFromName('wenlan-v1')); }
  private shard(id: string) {
    if (!validSecret(id)) throw new Error('Invalid device');
    return this.env.AUTHORITY.get(this.env.AUTHORITY.idFromName(`wenlan-device:${id}`));
  }

  // Binding-only RPC. The public HTTP entrypoint always addresses the central
  // authority; it cannot call these methods or select a device object.
  async reverseAuthenticate(id: string, token: string): Promise<boolean> {
    return this.central && authenticateReverseDevice(this.store, id, token);
  }
  async reverseBegin(id: string, token: string): Promise<OwnedState | null> {
    return this.central ? beginReverseActivation(this.store, id, token) : null;
  }
  async reverseCommit(id: string, token: string, connection: string, before: OwnedState, surfaces: string[]): Promise<ConnectorRoute | null> {
    return this.central ? commitReverseActivation(this.store, id, token, connection, before,
      { connected: () => true, surfaces }) : null;
  }
  async reverseCurrent(id: string, connection: string, generation: number): Promise<boolean> {
    return this.central && reverseConnectionCurrent(this.store, id, connection, generation);
  }
  async closeReverseDevice(id: string): Promise<void> {
    if (this.central || !this.state.id.equals(this.env.AUTHORITY.idFromName(`wenlan-device:${id}`))) return;
    this.connections.closeDevice(id);
  }

  private async reverseFetch(deviceId: string, connectionId: string, request: ReverseQueryRequest): Promise<Response> {
    const headers = new Headers(request.headers);
    // A caller must never mint the internal upstream marker; only the device
    // object may attach it after a missing-channel rejection.
    headers.delete('x-wenlan-upstream-unavailable');
    headers.set('x-wenlan-device-id', deviceId);
    headers.set('x-wenlan-connection-id', connectionId);
    const response = await this.shard(deviceId).fetch(new Request(`${this.env.PUBLIC_ORIGIN}/mcp`, {
      method: request.method, headers, body: request.body?.byteLength ? request.body : undefined, signal: request.signal,
    }));
    if (response.status === 503 && response.headers.get('x-wenlan-upstream-unavailable') === '1') {
      await response.body?.cancel().catch(() => {});
      throw new Error('Upstream unavailable');
    }
    return response;
  }

  private async channelFetch(request: Request): Promise<Response> {
    const id = request.headers.get('x-wenlan-device-id') ?? '';
    if (!validSecret(id) || !this.state.id.equals(this.env.AUTHORITY.idFromName(`wenlan-device:${id}`))) {
      return failure(403, 'Device is not authorized');
    }
    const path = new URL(request.url).pathname;
    if (path === '/devices/reverse/connect' && request.method === 'GET') {
      await this.state.storage.setAlarm(Date.now() + 60_000);
      return this.connections.open(request);
    }
    if (path === '/devices/reverse/status' && request.method === 'GET') return this.connections.status(request);
    if (path === '/mcp' && ['GET', 'POST', 'DELETE'].includes(request.method)) {
      const buffered = await boundedRequest(request, 64 * 1024);
      const headers = new Headers();
      // x-wenlan-access, x-wenlan-app and x-wenlan-surface are set only by forwardQuery from a verified grant.
      for (const name of ['authorization', 'accept', 'content-type', 'mcp-session-id', 'mcp-protocol-version', 'last-event-id', ACCESS_HEADER, APP_HEADER, SURFACE_HEADER]) {
        const value = request.headers.get(name);
        if (value !== null) headers.set(name, value);
      }
      const body = new Uint8Array(await buffered.arrayBuffer());
      try {
        return await this.connections.fetch(request.headers.get('x-wenlan-connection-id') ?? '', {
          method: request.method, headers, body, signal: request.signal,
        });
      } catch (error) {
        // Internal marker only for the typed missing-channel / dispatch
        // rejection. Authority exceptions rethrow into the outer sanitized
        // failure path and are never blanket-normalized here.
        if (!(error instanceof ReverseChannelUnavailable)) throw error;
        const unavailable = failure(503, 'Wenlan connection unavailable');
        unavailable.headers.set('x-wenlan-upstream-unavailable', '1');
        return unavailable;
      }
    }
    return failure(404, 'Not found');
  }

  private async peer(request: Request): Promise<string> {
    return hashSecret((request.headers.get('cf-connecting-ip') ?? 'unknown').slice(0, 128));
  }

  /** Runs before the body is read. Anonymous requests are keyed by address;
   * credentialed ones by their device, with rejected credentials counted per
   * address. Client registration is limited separately once its body is read.
   */
  private async limit(request: Request, claim: Claim, muse = false): Promise<Admission> {
    // Each host spends its own windows: a directory under test, or under
    // attack, must not use up the relay host's minute, or the reverse.
    const door = muse ? 'muse:' : '';
    const requestedPath = new URL(request.url).pathname;
    const path = requestedPath === '/devices/reverse' ? '/devices' : requestedPath;
    const peer = await this.peer(request);
    const now = Date.now();
    const minute = Math.floor(now / 60_000);
    const hour = Math.floor(now / 3_600_000);
    const nextMinute = (minute + 1) * 60_000;
    const windows: RateWindow[] = [windowOf(`global:${minute}`, 'global-minute', 600, nextMinute)];
    if (claim.kind === 'anonymous') {
      windows.push(windowOf(`peer:${peer}:${minute}`, 'address-minute', 120, nextMinute));
    } else {
      windows.push(windowOf(`rejected:${peer}:${minute}`, 'rejected-credentials-minute',
        REJECTED_CREDENTIALS_PER_MINUTE, nextMinute));
      if (claim.kind === 'device') windows.push(windowOf(`device:${await hashSecret(claim.id)}:${minute}`,
        'device-minute', DEVICE_REQUESTS_PER_MINUTE, nextMinute));
    }
    if (path === '/devices') windows.push(windowOf(`${path}:${peer}:${hour}`, 'enroll-address-hour',
      ENROLLMENTS_PER_HOUR, (hour + 1) * 3_600_000));
    if (path === '/pairing/sample' && request.method === 'POST') windows.push(
      windowOf(`sample-peer:${peer}:${minute}`, 'sample-address-minute', 10, nextMinute),
      windowOf(`sample-global:${minute}`, 'sample-global-minute', 60, nextMinute),
    );
    if (request.method === 'POST' && path === '/devices') {
      const day = Math.floor(now / 86_400_000);
      windows.push(windowOf(`path-global:${path}:day:${day}`, 'enroll-day', 100, (day + 1) * 86_400_000));
    }
    const admission = await this.consume(windows.map(window => ({ ...window, key: door + window.key })), now);
    return claim.kind === 'anonymous' || admission.retryAfter ? admission : { ...admission, refund: `${door}rejected:${peer}:${minute}` };
  }

  /** Client registration (DCR) limits, applied once the bounded body is read
   * so the redirect host can pick the budget. All of its windows are checked
   * together, so a request over its hourly budget never spends the daily one.
   */
  private async limitRegistration(request: Request, buffered: Request, muse = false): Promise<Admission & { app: string }> {
    let app: string | null = null;
    if (request.method === 'POST') {
      try {
        const uris = (await buffered.clone().json() as { redirect_uris?: unknown }).redirect_uris;
        const names = Array.isArray(uris) && uris.length ? uris.map(uri => knownClientName(uri)) : [null];
        app = names.every(name => name !== null && name === names[0]) ? names[0] : null;
      } catch { app = null; }
    }
    const path = '/oauth/register';
    const peer = await this.peer(request);
    const now = Date.now();
    const hour = Math.floor(now / 3_600_000);
    const windows: RateWindow[] = [app
      ? windowOf(`${path}:${app}:${peer}:${hour}`, 'register-address-hour', REGISTRATIONS_PER_HOUR.known, (hour + 1) * 3_600_000)
      : windowOf(`${path}:${peer}:${hour}`, 'register-address-hour', REGISTRATIONS_PER_HOUR.other, (hour + 1) * 3_600_000)];
    if (request.method === 'POST') {
      const day = Math.floor(now / 86_400_000);
      windows.push(windowOf(`path-global:${path}:day:${day}`, 'register-day', 250, (day + 1) * 86_400_000));
    }
    return { ...await this.consume(windows.map(window => ({ ...window, key: (muse ? 'muse:' : '') + window.key })), now), app: app ?? 'other' };
  }

  /** Returns an accepted credential's provisional count to its address. */
  private refund(key: string): void {
    this.state.storage.sql.exec('UPDATE rate_window SET count = count - 1 WHERE key = ? AND count > 0', key);
  }

  /** Runs only after the bearer token was verified, keyed by its grant. */
  private async limitGrant(grantId: string): Promise<number> {
    const now = Date.now();
    const minute = Math.floor(now / 60_000);
    const grant = await hashSecret(grantId.slice(0, 256));
    return (await this.consume([windowOf(`grant:${grant}:${minute}`, 'grant-minute', GRANT_REQUESTS_PER_MINUTE,
      (minute + 1) * 60_000)], now)).retryAfter;
  }

  /** Write tool calls of a write grant, after the token is verified. One
   * window per grant whatever its size, so a login that lapses or is removed
   * mid-hour does not hand the grant a second budget; a sample check that
   * cannot be read is a person's budget, never the larger one.
   */
  private async limitGrantWrite(grantId: string, grant: QueryGrant, origin: string, muse: boolean): Promise<number> {
    const now = Date.now();
    const hour = Math.floor(now / 3_600_000);
    const hashed = await hashSecret(grantId.slice(0, 256));
    // Only this host's own logins: a made-up library pinned for the
    // directory buys no room on the relay host, or the reverse.
    const accounts = configuredSampleAccounts(this.env, origin, muse);
    const sample = accounts !== null
      && await sampleWriteGrant(this.store, accounts, grant).catch(() => false);
    return (await this.consume([windowOf(`grant-write:${hashed}:${hour}`, 'grant-write-hour',
      sample ? SAMPLE_GRANT_WRITES_PER_HOUR : GRANT_WRITES_PER_HOUR,
      (hour + 1) * 3_600_000)], now)).retryAfter;
  }

  /** Admits only when every window has room, then counts the request in each.
   * Returns the first window that is full.
   */
  private async consume(windows: RateWindow[], now: number): Promise<Admission> {
    const admission = this.state.storage.transactionSync((): Admission => {
      const rows = windows.map(window => ({
        window,
        row: this.state.storage.sql.exec<{ count: number }>('SELECT count FROM rate_window WHERE key = ?', window.key).toArray()[0],
      }));
      for (const { window, row } of rows) {
        if (row && row.count >= window.max) {
          return { retryAfter: Math.max(1, Math.ceil((window.expires - now) / 1000)), limit: window.name };
        }
      }

      let missing = rows.filter(item => !item.row).length;
      let rowCount = this.state.storage.sql.exec<{ count: number }>('SELECT COUNT(*) AS count FROM rate_window').one().count;
      if (rowCount + missing > RATE_WINDOW_CAP) {
        this.state.storage.sql.exec(
          'DELETE FROM rate_window WHERE key IN (SELECT key FROM rate_window WHERE expires <= ? LIMIT 256)', now);
        rowCount = this.state.storage.sql.exec<{ count: number }>('SELECT COUNT(*) AS count FROM rate_window').one().count;
        missing = windows.filter(window => !this.state.storage.sql.exec(
          'SELECT key FROM rate_window WHERE key = ?', window.key).toArray()[0]).length;
        if (rowCount + missing > RATE_WINDOW_CAP) return { retryAfter: 60, limit: 'table-full' };
      }

      for (const window of windows) this.state.storage.sql.exec(
        'INSERT INTO rate_window (key,count,expires) VALUES (?,1,?) ON CONFLICT(key) DO UPDATE SET count=count+1',
        window.key, window.expires);
      return { retryAfter: 0 };
    });
    const nextAlarm = await this.state.storage.getAlarm();
    if (nextAlarm === null || nextAlarm > now + 60_000) await this.state.storage.setAlarm(now + 60_000);
    return admission;
  }

  async alarm(): Promise<void> {
    const now = Date.now();
    // Set the recovery alarm first: an exception or eviction must not abandon
    // pending retention work when no new client requests arrive.
    await this.state.storage.setAlarm(now + 60_000);
    if (!this.central) {
      await this.connections.sweep();
      if (this.state.getWebSockets().length === 0) await this.state.storage.deleteAlarm();
      return;
    }
    const maintenance = await maintainAuthority(this.store,
      (grantId, subject) => this.provider.revokeStoredGrant(this.oauthEnv!, grantId, subject), now);
    await this.connections.sweep();
    this.state.storage.sql.exec('DELETE FROM rate_window WHERE key IN (SELECT key FROM rate_window WHERE expires <= ? LIMIT 256)', now);
    const next = this.state.storage.sql.exec<{ expires: number | null }>('SELECT MIN(expires) AS expires FROM rate_window').one().expires;
    const oauthMore = this.oauthStorage!.sweep();
    if (!maintenance.more && !oauthMore && next === null) await this.state.storage.deleteAlarm();
  }

  async fetch(request: Request): Promise<Response> {
    if (!this.central) return this.respond(request);
    const started = Date.now();
    const entry: RequestLog = { route: routeOf(new URL(request.url).pathname), method: request.method.slice(0, 8), who: 'anonymous' };
    const admitted: { refund?: string } = {};
    const response = await this.respond(request, entry, admitted);
    entry.status = response.status;
    entry.ms = Date.now() - started;
    if (admitted.refund && credentialAccepted(entry.who, response.status)) {
      try { this.refund(admitted.refund); } catch { /* The window may already be reclaimed. */ }
    }
    logRequest(entry);
    return response;
  }

  private async respond(request: Request, entry?: RequestLog, admitted?: { refund?: string }): Promise<Response> {
    try {
      const url = new URL(request.url);
      // The host is the boundary, matched exactly against the two
      // configured origins. Anything else, a directory host that was
      // never configured included, is not a request target at all.
      const muse = this.directory !== null && url.origin === this.directory.origin;
      if ((!muse && url.origin !== this.env.PUBLIC_ORIGIN) || url.href.length > 8192) return failure(400, 'Invalid request target');
      if (entry && muse) entry.host = 'muse';
      // Device objects only ever hear the relay host, from inside.
      if (!this.central) return muse ? failure(400, 'Invalid request target') : await this.channelFetch(request);
      if (muse && !DIRECTORY_PATHS.has(url.pathname)) return failure(404, 'Not found');
      if (url.pathname === '/mcp' && request.headers.has('origin') && request.headers.get('origin') !== url.origin) {
        return failure(403, 'MCP origin is not authorized');
      }
      if (!['GET', 'POST', 'DELETE'].includes(request.method)) return failure(405, 'Method not allowed');
      if ((request.headers.get('authorization')?.length ?? 0) > 4096 || (request.headers.get('cookie')?.length ?? 0) > 4096) {
        return failure(431, 'Request headers too large');
      }
      const claim = claimOf(request, url.pathname);
      if (entry) {
        entry.who = claim.kind;
        if (claim.kind === 'device') entry.device = (await hashSecret(claim.id)).slice(0, 12);
        if (url.pathname === '/authorize') entry.app = knownClientName(url.searchParams.get('redirect_uri')) ?? 'other';
      }
      const admission = await this.limit(request, claim, muse);
      if (entry) entry.limit = admission.limit;
      if (admitted) admitted.refund = admission.refund;
      if (admission.retryAfter) return limited(admission.retryAfter);
      if (url.pathname.startsWith('/devices/reverse') && (url.search || (request.method === 'GET' && request.body))) {
        return failure(400, 'Invalid connection request');
      }
      if (['/devices/reverse/connect', '/devices/reverse/status'].includes(url.pathname) && request.method === 'GET') {
        const { id, token } = deviceCredential(request);
        if (!await authenticateReverseDevice(this.store, id, token)) return failure(401, 'Device authentication failed');
        return await this.shard(id).fetch(request);
      }
      if (url.pathname === '/devices/reverse/enrollment' && request.method === 'GET') {
        const { id, token } = deviceCredential(request);
        const status = await reverseEnrollmentStatus(this.store, id, token);
        return status
          ? Response.json({ status }, { headers: { 'cache-control': 'no-store' } })
          : failure(401, 'Device authentication failed');
      }
      if (request.method === 'GET') {
        if (url.pathname === '/icon.png') return new Response(icon, { headers: { 'content-type': 'image/png' } });
        if (url.pathname === '/pairing.css') return new Response(pairingCSS, { headers: { 'content-type': 'text/css; charset=utf-8' } });
        if (url.pathname === '/pairing.js') return new Response(pairingJS, { headers: { 'content-type': 'text/javascript; charset=utf-8' } });
      }
      const buffered = await boundedRequest(request, url.pathname === '/mcp' ? 64 * 1024 : 16 * 1024);
      if (url.pathname === '/oauth/register') {
        const registration = await this.limitRegistration(request, buffered, muse);
        if (entry) { entry.app = registration.app; entry.limit = registration.limit; }
        if (registration.retryAfter) return limited(registration.retryAfter);
      }
      const ctx = { waitUntil: (promise: Promise<unknown>) => this.state.waitUntil(promise),
        passThroughOnException() {}, props: {} } as ExecutionContext;
      const exchanging = url.pathname === '/oauth/token' && request.method === 'POST';
      const completing = ['/pairing/complete', '/pairing/sample'].includes(url.pathname) && request.method === 'POST';
      const mutating = exchanging || completing;
      // Issuance and reauthorization share this authority. Do not interleave
      // the provider's read/modify/write flows, or hold this guard while
      // buffering an untrusted body or streaming an MCP response.
      if (mutating && this.authorizationMutationActive) {
        const response = failure(503, exchanging ? 'temporarily_unavailable' : 'Authorization temporarily unavailable');
        response.headers.set('retry-after', '1');
        return response;
      }
      if (mutating) this.authorizationMutationActive = true;
      try {
        const response = muse
          ? await this.directory!.provider.fetch(buffered, this.directory!.env!, ctx)
          : await this.provider.fetch(buffered, this.oauthEnv!, ctx);
        if (response.ok && request.method === 'POST'
          && ['/devices/revoke', '/devices/rotate', '/devices/refresh', '/devices/renew'].includes(url.pathname)) {
          const id = request.headers.get('x-wenlan-device-id') ?? '';
          await this.shard(id).closeReverseDevice(id);
        }
        // The write limiter names its window here; the client never sees it.
        const refused = response.headers.get(LIMIT_HEADER);
        if (refused !== null) { response.headers.delete(LIMIT_HEADER); if (entry) entry.limit = refused.slice(0, 64); }
        response.headers.set('x-content-type-options', 'nosniff');
        response.headers.set('referrer-policy', 'no-referrer');
        return response;
      } finally { if (mutating) this.authorizationMutationActive = false; }
    } catch (error) {
      if (error instanceof HttpFailure) return failure(error.status, error.message);
      if (entry) entry.error = errorName(error);
      return failure(503, 'Wenlan connection unavailable');
    }
  }

  webSocketMessage(socket: WebSocket, message: string | ArrayBuffer): void { this.connections.message(socket, message); }
  webSocketClose(socket: WebSocket): void { this.connections.disconnect(socket); }
  webSocketError(socket: WebSocket): void { this.connections.disconnect(socket); }
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    try {
      const origin = new URL(env.PUBLIC_ORIGIN);
      const directory = directoryOrigin(env);
      const requested = new URL(request.url).origin;
      if (origin.protocol !== 'https:' || origin.origin !== env.PUBLIC_ORIGIN
        || (requested !== origin.origin && requested !== directory)) return failure(400, 'Invalid request target');
      // Each directory proves control of its own host and no other:
      // OpenAI's challenge is the relay host's, Muse's the directory's.
      const verification = requested === directory
        ? museChallenge(request, env.MUSE_CHALLENGE) ?? domainVerification(request, undefined)
        : domainVerification(request, env.DOMAIN_VERIFICATION_TOKEN) ?? museChallenge(request, undefined);
      if (verification) return verification;
      return await env.AUTHORITY.get(env.AUTHORITY.idFromName('wenlan-v1')).fetch(request);
    } catch (error) {
      logRequest({ route: routeOf(new URL(request.url).pathname), method: request.method.slice(0, 8),
        who: 'anonymous', status: 503, error: errorName(error) });
      return failure(503, 'Wenlan connection unavailable');
    }
  },
};
